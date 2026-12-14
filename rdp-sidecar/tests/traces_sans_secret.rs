//! Les traces de diagnostic ne contiennent pas le mot de passe.
//!
//! `AVASH_RDP_TRACE` écrit dans un fichier la séquence de connexion. Au filtre
//! le plus bavard, ce fichier portait les identifiants délégués par CredSSP,
//! encodés avant chiffrement : le mot de passe en UTF-16, sous la forme d'une
//! liste d'octets et d'une chaîne hexadécimale.
//!
//! Ce test lance le vrai binaire, toutes traces ouvertes, contre un serveur
//! NLA minimal monté ici : négociation X.224, TLS, puis CredSSP (NTLM) jusqu'à
//! la remise des identifiants. Le serveur les déchiffre : le mot de passe a
//! bien traversé le processus. Il ne doit paraître dans le fichier sous aucune
//! forme.

// Les aides déroulent leur décor par `unwrap` et `expect`, que
// `allow-unwrap-in-tests` ne couvre pas hors d'une fonction `#[test]`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ironrdp::connector::sspi::credssp::{
    CredSspServer, CredentialsProxy, ServerMode, ServerState, TsRequest,
};
use ironrdp::connector::sspi::generator::GeneratorState;
use ironrdp::connector::sspi::ntlm::NtlmConfig;
use ironrdp::connector::sspi::{AuthIdentity, Username};
use tokio_rustls::rustls;
use x509_cert::der::Decode as _;

const COMPTE: &str = "essai";
/// Reconnaissable, avec un caractère hors ASCII et un guillemet : l'UTF-8,
/// l'UTF-16 et la forme échappée diffèrent.
const MOT_DE_PASSE: &str = "Zx9!Tracé\"secret#42";
/// Tout, et `sspi` redemandé cible par cible : aucune directive ne doit
/// rouvrir ses traces.
const FILTRE: &str =
    "trace,sspi=trace,sspi::credssp=trace,sspi::credssp::ts_request=trace,sspi::ntlm=trace";

/// Le seul compte du serveur.
struct Comptes(AuthIdentity);

impl CredentialsProxy for Comptes {
    type AuthenticationData = AuthIdentity;

    fn auth_data_by_user(&mut self, username: &Username) -> std::io::Result<AuthIdentity> {
        if username.account_name() != self.0.username.account_name() {
            return Err(std::io::Error::other("compte inconnu"));
        }
        let mut identite = self.0.clone();
        identite.username = username.clone();
        Ok(identite)
    }

    fn auth_data(&mut self) -> std::io::Result<Vec<AuthIdentity>> {
        Ok(vec![self.0.clone()])
    }
}

/// Un message encadré par TPKT (négociation X.224).
fn lire_tpkt(flux: &mut impl Read) -> Vec<u8> {
    let mut entete = [0u8; 4];
    flux.read_exact(&mut entete).expect("en-tête TPKT");
    let longueur = usize::from(u16::from_be_bytes([entete[2], entete[3]]));
    let mut corps = vec![0u8; longueur - 4];
    flux.read_exact(&mut corps).expect("corps TPKT");
    corps
}

fn lire_ts_request(flux: &mut impl Read) -> TsRequest {
    let mut recu = Vec::new();
    let mut morceau = [0u8; 4096];
    loop {
        if let Ok(longueur) = TsRequest::read_length(recu.as_slice()) {
            if recu.len() >= longueur {
                return TsRequest::from_buffer(&recu).expect("TsRequest du client");
            }
        }
        let n = flux.read(&mut morceau).expect("lecture CredSSP");
        assert!(n > 0, "le client a raccroché pendant CredSSP");
        recu.extend_from_slice(&morceau[..n]);
    }
}

/// Joue le serveur jusqu'à la fin de CredSSP et rend les identifiants que le
/// client lui a délégués.
fn servir_nla(mut tcp: TcpStream) -> AuthIdentity {
    tcp.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    // Demande de connexion X.224 ; confirmation retenant PROTOCOL_HYBRID
    // (MS-RDPBCGR 2.2.1.2.1) : TLS puis CredSSP.
    let _demande = lire_tpkt(&mut tcp);
    tcp.write_all(&[
        0x03, 0x00, 0x00, 0x13, // TPKT, 19 octets
        0x0e, 0xd0, 0x00, 0x00, 0x12, 0x34, 0x00, // X.224 Connection Confirm
        0x02, 0x00, 0x08, 0x00, 0x02, 0x00, 0x00, 0x00, // RDP_NEG_RSP : HYBRID
    ])
    .unwrap();

    let cle = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let certificat = cle.cert.der().clone();
    // La clé publique que CredSSP lie à la session : celle du certificat,
    // lue comme le client la lit.
    let cle_publique = x509_cert::Certificate::from_der(&certificat)
        .unwrap()
        .tbs_certificate()
        .subject_public_key_info()
        .subject_public_key
        .as_bytes()
        .unwrap()
        .to_vec();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![certificat],
        rustls::pki_types::PrivateKeyDer::Pkcs8(cle.signing_key.serialize_der().into()),
    )
    .unwrap();
    let session = rustls::ServerConnection::new(Arc::new(config)).unwrap();
    let mut tls = rustls::StreamOwned::new(session, tcp);

    let identite = AuthIdentity {
        username: Username::new(COMPTE, None).unwrap(),
        password: MOT_DE_PASSE.to_owned().into(),
    };
    let mut serveur = CredSspServer::new(
        cle_publique,
        Comptes(identite),
        ServerMode::Ntlm(NtlmConfig::new("serveur".to_owned())),
    )
    .unwrap();
    loop {
        let requete = lire_ts_request(&mut tls);
        let etat = match serveur.process(requete).start() {
            GeneratorState::Completed(etat) => etat,
            GeneratorState::Suspended(_) => panic!("NTLM n'attend rien du réseau"),
        };
        match etat {
            Ok(ServerState::ReplyNeeded(reponse)) => {
                let mut octets = Vec::new();
                reponse.encode_ts_request(&mut octets).unwrap();
                tls.write_all(&octets).unwrap();
                tls.flush().unwrap();
            }
            Ok(ServerState::Finished(delegues)) => return delegues,
            Err(e) => panic!("CredSSP refusé côté serveur : {:?}", e.error),
        }
    }
}

fn contient(botte: &[u8], aiguille: &[u8]) -> bool {
    botte.windows(aiguille.len()).any(|f| f == aiguille)
}

/// Les formes sous lesquelles `octets` peut paraître dans une trace, nommées.
fn formes_d_octets(nom: &str, octets: &[u8]) -> Vec<(String, Vec<u8>)> {
    let hexa: Vec<String> = octets.iter().map(|o| format!("{o:02x}")).collect();
    vec![
        (format!("{nom} brut"), octets.to_vec()),
        // `Debug` d'un `Vec<u8>` : `[90, 0, 120, 0, …]`.
        (
            format!("{nom} en liste décimale"),
            octets
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(", ")
                .into_bytes(),
        ),
        (format!("{nom} en hexadécimal"), hexa.concat().into_bytes()),
        (
            format!("{nom} en hexadécimal espacé"),
            hexa.join(" ").into_bytes(),
        ),
        (
            format!("{nom} en liste hexadécimale"),
            hexa.iter()
                .map(|h| format!("0x{h}"))
                .collect::<Vec<_>>()
                .join(", ")
                .into_bytes(),
        ),
    ]
}

#[test]
fn la_trace_la_plus_bavarde_ne_contient_pas_le_mot_de_passe() {
    let bac = std::env::temp_dir().join(format!("avash-traces-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&bac);
    let temporaire = bac.join("tmp");
    std::fs::create_dir_all(&temporaire).unwrap();

    let ecoute = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = ecoute.local_addr().unwrap().port();
    // Un seul client : l'écoute se ferme dès qu'il est pris, pour qu'une
    // nouvelle tentative du processus soit refusée au lieu d'attendre.
    let serveur = std::thread::spawn(move || {
        let (tcp, _) = ecoute.accept().expect("connexion du processus RDP");
        drop(ecoute);
        servir_nla(tcp)
    });

    let mut enfant = Command::new(env!("CARGO_BIN_EXE_avash-rdp"))
        .args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .args(["-u", COMPTE, "--layout", "us", "--sans-son"])
        .args(["--shot", bac.join("ecran.png").to_str().unwrap()])
        // Bac à sable : la configuration, et le répertoire temporaire où le
        // fichier de trace est créé (`TMPDIR` sous Unix, `TMP` sous Windows).
        .env("AVASH_HOME", &bac)
        .env("TMPDIR", &temporaire)
        .env("TMP", &temporaire)
        .env("TEMP", &temporaire)
        .env("AVASH_RDP_TRACE", FILTRE)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("lancement du processus RDP");
    enfant
        .stdin
        .take()
        .unwrap()
        .write_all(format!("{MOT_DE_PASSE}\n").as_bytes())
        .unwrap();

    // Le serveur raccroche après CredSSP : le processus échoue sur la suite
    // et sort. Borné, au cas où il s'attarderait.
    let delegues = serveur.join().expect("le serveur NLA de test a échoué");
    let debut = Instant::now();
    while enfant.try_wait().unwrap().is_none() {
        if debut.elapsed() > Duration::from_secs(40) {
            let _ = enfant.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut erreurs = String::new();
    if let Some(mut e) = enfant.stderr.take() {
        let _ = e.read_to_string(&mut erreurs);
    }
    let _ = enfant.wait();

    let fichiers: Vec<_> = std::fs::read_dir(&temporaire)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("avash-rdp-trace-"))
        })
        .collect();
    let trace = fichiers.first().map(|f| std::fs::read(f).unwrap());
    let _ = std::fs::remove_dir_all(&bac);

    // Le décor a joué : le mot de passe a été délégué au serveur, et la
    // trace raconte l'échange jusqu'à ce message-là.
    assert_eq!(
        delegues.password.as_ref(),
        MOT_DE_PASSE,
        "le serveur n'a pas reçu le mot de passe saisi"
    );
    assert_eq!(fichiers.len(), 1, "un fichier de trace attendu : {erreurs}");
    let trace = trace.unwrap();
    let texte = String::from_utf8_lossy(&trace);
    assert!(
        texte.contains("Send TsRequest") && texte.contains("auth_info_octets="),
        "la trace ne raconte pas la remise des identifiants :\n{erreurs}"
    );

    // Aucune forme du mot de passe. L'hexadécimal se cherche sans la casse.
    let minuscules = trace.to_ascii_lowercase();
    let utf16: Vec<u8> = MOT_DE_PASSE
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut formes = formes_d_octets("UTF-8", MOT_DE_PASSE.as_bytes());
    formes.extend(formes_d_octets("UTF-16LE", &utf16));
    formes.push((
        "chaîne échappée".to_owned(),
        MOT_DE_PASSE.escape_debug().to_string().into_bytes(),
    ));
    for (nom, forme) in formes {
        assert!(
            !contient(&trace, &forme) && !contient(&minuscules, &forme.to_ascii_lowercase()),
            "la trace contient le mot de passe ({nom})"
        );
    }
    // Rien n'a été rattrapé par le filet : aucune source ne l'a écrit.
    assert!(
        !texte.contains(avash_rdp::traces::LIGNE_RETIREE.trim_end()),
        "une ligne portait le mot de passe et n'a été retirée qu'à l'écriture"
    );
    // `sspi` est resté muet malgré le filtre qui le réclamait.
    assert!(
        !texte.contains(" sspi::") && !texte.contains(" sspi:"),
        "des traces de sspi sont passées"
    );
}

/// Les structures qui portent le mot de passe ne le livrent pas à `Debug` :
/// le connecteur trace le Client Info PDU, qui le transporte quand la session
/// s'ouvre sans NLA.
#[test]
fn les_identifiants_se_decrivent_sans_le_mot_de_passe() {
    let du_connecteur = ironrdp::connector::Credentials::UsernamePassword {
        username: COMPTE.to_owned(),
        password: MOT_DE_PASSE.to_owned(),
    };
    let du_pdu = ironrdp::pdu::rdp::client_info::Credentials {
        username: COMPTE.to_owned(),
        password: MOT_DE_PASSE.to_owned(),
        domain: None,
    };
    for dit in [
        format!("{du_connecteur:?}"),
        format!("{du_connecteur:#?}"),
        format!("{du_pdu:?}"),
        format!("{du_pdu:#?}"),
    ] {
        assert!(dit.contains(COMPTE), "{dit}");
        assert!(!dit.contains("Zx9"), "{dit}");
    }
}
