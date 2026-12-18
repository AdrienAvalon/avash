//! Chemin TLS hérité (`--tls-herite`) : la pile TLS du système (Schannel sous
//! Windows, SecureTransport sous macOS, OpenSSL embarquée sous Linux) pour les
//! serveurs qui n'offrent aucune suite moderne.
//!
//! Certains serveurs n'offrent que des suites TLS anciennes, comme Windows
//! Server 2012 R2 : aucune suite ECDHE_RSA avec AES-GCM (apparues avec
//! Server 2016), et des suites AEAD qui exigent un certificat ECDSA ou un
//! échange de clé RSA. rustls, qui n'offre qu'ECDHE avec AES-GCM ou
//! ChaCha20, n'a rien en commun avec eux ; ces serveurs coupent alors la
//! connexion par un RST juste après le ClientHello.
//!
//! Ce chemin n'est jamais pris en silence : l'interface pose la question, une
//! fois par serveur, et retient le choix. Il ne relâche que le choix des suites
//! (AES-CBC, échange de clé RSA sans confidentialité persistante) : le
//! certificat reste épinglé par sa clé publique, et NLA reste exigé.

use anyhow::{anyhow, Context as _, Result};
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

/// Le canal chiffré vers le serveur, quelle que soit la pile qui l'a monté.
///
/// Les deux flux sont `Unpin` (ils enveloppent un `TcpStream`) : la délégation
/// se fait par `Pin::new`, sans projection. Le flux rustls est boxé : il pèse
/// bien plus lourd que l'autre variante, et clippy le fait remarquer.
pub enum Flux {
    /// rustls, la voie par défaut : TLS 1.2 et 1.3, suites AEAD seulement.
    Moderne(Box<tokio_rustls::client::TlsStream<TcpStream>>),
    /// La pile du système, sur décision explicite de l'utilisateur.
    Herite(Box<tokio_native_tls::TlsStream<TcpStream>>),
    /// Pas de TLS du tout : la sécurité RDP standard (RC4), sur décision
    /// explicite de l'utilisateur et seulement face à un serveur qui ne sait
    /// rien d'autre. Voir `securite_standard`.
    Standard(Box<crate::securite_standard::FluxStandard<TcpStream>>),
}

impl Flux {
    /// Le transport est-il la sécurité RDP standard (RC4, serveur non
    /// authentifié) plutôt qu'un canal TLS ?
    #[must_use]
    pub fn est_standard(&self) -> bool {
        matches!(self, Flux::Standard(_))
    }
}

impl AsyncRead for Flux {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Flux::Moderne(s) => Pin::new(&mut **s).poll_read(cx, buf),
            Flux::Herite(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
            Flux::Standard(s) => Pin::new(&mut **s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Flux {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Flux::Moderne(s) => Pin::new(&mut **s).poll_write(cx, buf),
            Flux::Herite(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
            Flux::Standard(s) => Pin::new(&mut **s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Flux::Moderne(s) => Pin::new(&mut **s).poll_flush(cx),
            Flux::Herite(s) => Pin::new(s.as_mut()).poll_flush(cx),
            Flux::Standard(s) => Pin::new(&mut **s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Flux::Moderne(s) => Pin::new(&mut **s).poll_shutdown(cx),
            Flux::Herite(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
            Flux::Standard(s) => Pin::new(&mut **s).poll_shutdown(cx),
        }
    }
}

/// Monte le canal chiffré avec la pile du système et rend le certificat que
/// le serveur a présenté, pour l'épinglage.
///
/// Aucune vérification de chaîne ni de nom : c'est l'épinglage de la clé
/// publique (`empreintes`) qui authentifie le serveur, comme sur la voie
/// rustls. Pas de SNI non plus : un serveur RDP n'en attend pas, et une
/// adresse IP n'en porte pas.
///
/// # Errors
///
/// Rend l'erreur de la pile TLS (poignée refusée, connexion coupée) ou un
/// certificat absent ou indéchiffrable.
pub async fn monter(tcp: TcpStream, hote: &str) -> Result<(Flux, x509_cert::Certificate)> {
    use x509_cert::der::Decode as _;

    // TLS 1.2 au moins : sans minimum, native-tls accepterait TLS 1.0 et 1.1
    // là où la pile du système les admet encore, alors que ce chemin ne doit
    // relâcher que le choix des suites (SECURITY.md). Les serveurs visés parlent
    // TLS 1.2 avec des suites RSA et CBC.
    let connecteur = native_tls::TlsConnector::builder()
        .danger_accept_invalid_certs(true)
        .danger_accept_invalid_hostnames(true)
        .use_sni(false)
        .min_protocol_version(Some(native_tls::Protocol::Tlsv12))
        .build()
        .context("pile TLS du système")?;
    let connecteur = tokio_native_tls::TlsConnector::from(connecteur);
    let flux = connecteur
        .connect(hote, tcp)
        .await
        .context("poignée TLS héritée")?;
    let cert = flux
        .get_ref()
        .peer_certificate()
        .context("certificat du serveur")?
        .ok_or_else(|| anyhow!("le serveur n'a présenté aucun certificat"))?;
    let der = cert.to_der().context("certificat du serveur en DER")?;
    let cert = x509_cert::Certificate::from_der(&der).context("certificat du serveur illisible")?;
    Ok((Flux::Herite(Box::new(flux)), cert))
}

/// Marqueur que l'interface reconnaît pour proposer le chemin hérité.
pub const TLS_HERITE_INDISPONIBLE: &str = "[AVASH_RDP_TLS_HERITE]";

/// SecureTransport traduit un reset TCP en `errSSLClosedAbort` (-9806).
/// `native-tls` masque le code et sa cause typée ; son Display peut être
/// traduit et omettre le code. Son Debug conserve celui de security-framework.
/// On ne lit cette représentation que sur une vraie erreur native-tls, après
/// accord pour le chemin hérité, jamais dans un message arbitraire du serveur.
pub(crate) fn coupure_de_la_pile_systeme(erreur: &anyhow::Error) -> bool {
    erreur
        .chain()
        .filter_map(|cause| cause.downcast_ref::<native_tls::Error>())
        .any(|cause| fermeture_secure_transport(&format!("{cause:?}")))
}

fn fermeture_secure_transport(debug: &str) -> bool {
    debug.starts_with("Error { code: -9806,") || debug == "Error { code: -9806 }"
}

/// La phrase à afficher quand le serveur coupe pendant la poignée TLS.
///
/// Sans le chemin hérité, on propose de l'essayer, marqueur en tête : c'est
/// le comportement des serveurs qui n'offrent que des suites anciennes. Avec
/// lui, il n'y a plus de repli à proposer : c'est le serveur qui n'a pas de
/// certificat valide, et le message envoie chercher là.
#[must_use]
pub fn message_coupure(tls_herite: bool) -> String {
    if tls_herite {
        "Ce serveur a rompu la connexion pendant l'établissement du canal chiffré, \
         y compris avec les suites TLS héritées du système. C'est le plus souvent un \
         certificat RDP absent ou abîmé côté serveur, ou une couche de sécurité \
         réglée sur « RDP » au lieu de « SSL ». Renoncer à l'authentification \
         réseau n'y changerait rien : ce repli passe lui aussi par TLS."
            .to_owned()
    } else {
        format!(
            "{TLS_HERITE_INDISPONIBLE} Ce serveur a accepté la négociation puis a rompu \
             la connexion pendant l'établissement du canal chiffré, sans retenir aucune \
             suite TLS moderne (AES-GCM ou ChaCha20 avec ECDHE). C'est le comportement \
             de Windows Server 2012 R2 et des versions antérieures. Un certificat RDP \
             absent ou abîmé côté serveur donne la même chose."
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        coupure_de_la_pile_systeme, fermeture_secure_transport, message_coupure, Flux,
        TLS_HERITE_INDISPONIBLE,
    };
    use crate::empreintes::BacAvashHome;
    use crate::securite_standard::{FluxStandard, Transcodeur, TAILLE_ALEA};
    use std::pin::Pin;
    use std::task::Poll;
    use tokio::io::AsyncWrite as _;

    #[test]
    fn la_coupure_apple_ne_depend_pas_du_message_traduit() {
        for debug in [
            "Error { code: -9806, message: \"connection closed via error\" }",
            "Error { code: -9806, message: \"Connexion fermée à cause d'une erreur\" }",
            "Error { code: -9806 }",
        ] {
            assert!(fermeture_secure_transport(debug), "{debug}");
        }
    }

    #[test]
    fn les_autres_erreurs_apple_ne_sont_pas_des_coupures() {
        for debug in [
            "Error { code: -9807, message: \"bad certificate\" }",
            "Error { code: -9801, message: \"invalid protocol\" }",
            "Error { code: -98060 }",
            "STATUS_LOGON_FAILURE",
        ] {
            assert!(!fermeture_secure_transport(debug), "{debug}");
        }
    }

    #[test]
    fn un_texte_imitant_native_tls_ne_suffit_pas() {
        let erreur = anyhow::anyhow!("Error {{ code: -9806 }}").context("poignée TLS héritée");
        assert!(!coupure_de_la_pile_systeme(&erreur));
    }

    // Exerce le format réel du backend Apple verrouillé, pas seulement ses
    // exemples textuels : une évolution de native-tls doit rougir en CI macOS.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn un_reset_reel_de_secure_transport_est_reconnu() {
        use std::time::Duration;
        // Pile TLS du système : sous le garde, comme tout test qui en initialise
        // une (voir BacAvashHome).
        let _bac = crate::empreintes::BacAvashHome::poser("tls-reset");
        use tokio::net::{TcpListener, TcpStream};

        let ecouteur = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("écouteur local");
        let adresse = ecouteur.local_addr().expect("adresse locale");
        let serveur = tokio::spawn(async move {
            let (flux, _) = ecouteur.accept().await.expect("client local");
            let mut debut = [0_u8; 1];
            assert!(flux.peek(&mut debut).await.expect("ClientHello") > 0);
            // Fermer avec des données reçues mais non lues provoque un RST.
            drop(flux);
        });
        let tcp = TcpStream::connect(adresse).await.expect("connexion locale");
        let resultat =
            tokio::time::timeout(Duration::from_secs(5), super::monter(tcp, "127.0.0.1"))
                .await
                .expect("la poignée doit échouer rapidement");
        serveur.await.expect("serveur terminé");
        let erreur = resultat.err().expect("la coupure doit refuser TLS");
        assert!(coupure_de_la_pile_systeme(&erreur), "{erreur:?}");
    }

    /// Un test qui ne peut pas se jouer sur cette pile TLS le dit, et échoue
    /// si la chaîne exige qu'il se joue (`AVASH_EXIGER_TLS_1_0`, à poser par
    /// les jobs dont la pile sert encore TLS 1.0) : un test vert sans rien
    /// avoir éprouvé ne prouve rien.
    fn test_non_joue(raison: &str) {
        assert!(
            std::env::var_os("AVASH_EXIGER_TLS_1_0").is_none(),
            "{raison}, alors que AVASH_EXIGER_TLS_1_0 est posée : test non joué"
        );
        eprintln!("TEST NON JOUÉ : {raison}");
    }

    /// Le consentement aux suites héritées ne vaut pas pour TLS 1.0. Sous
    /// Linux, l'OpenSSL embarqué refuse déjà TLS 1.0 des deux côtés : la sonde
    /// le constate et le test s'arrête là en le disant. Il mord sous Windows
    /// (SChannel) et macOS (Secure Transport), où la chaîne pose
    /// `AVASH_EXIGER_TLS_1_0` pour qu'un saut ne passe pas pour une réussite.
    #[test]
    fn le_chemin_herite_refuse_un_serveur_limite_a_tls_1_0() {
        // rcgen initialise aws-lc et native-tls l'OpenSSL embarqué, deux
        // lecteurs C de l'environnement : sous le garde (voir BacAvashHome).
        let _bac = crate::empreintes::BacAvashHome::poser("tls-herite");
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(tls_1_0_refuse());
    }

    async fn tls_1_0_refuse() {
        use tokio::net::{TcpListener, TcpStream};
        let cle = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        // Secure Transport refuse ce PEM PKCS#8 (errSecUnknownFormat), là où
        // OpenSSL et Schannel l'acceptent : sans identité de test, rien à
        // prouver. Même repli que pour l'accepteur juste en dessous.
        let Ok(identite) = native_tls::Identity::from_pkcs8(
            cle.cert.pem().as_bytes(),
            cle.signing_key.serialize_pem().as_bytes(),
        ) else {
            test_non_joue("la pile TLS du système ne sait pas importer ce format d'identité");
            return;
        };
        let Ok(accepteur) = native_tls::TlsAcceptor::builder(identite)
            .min_protocol_version(Some(native_tls::Protocol::Tlsv10))
            .max_protocol_version(Some(native_tls::Protocol::Tlsv10))
            .build()
        else {
            test_non_joue("la pile TLS du système ne sert pas TLS 1.0");
            return;
        };
        let accepteur = tokio_native_tls::TlsAcceptor::from(accepteur);
        let ecoute = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let adresse = ecoute.local_addr().unwrap();
        let serveur = tokio::spawn(async move {
            for _ in 0..2 {
                let (tcp, _) = ecoute.accept().await.unwrap();
                let _ = accepteur.accept(tcp).await;
            }
        });
        // Sonde : un client qui admet TLS 1.0 se connecte-t-il ?
        let sonde = tokio_native_tls::TlsConnector::from(
            native_tls::TlsConnector::builder()
                .danger_accept_invalid_certs(true)
                .danger_accept_invalid_hostnames(true)
                .min_protocol_version(Some(native_tls::Protocol::Tlsv10))
                .max_protocol_version(Some(native_tls::Protocol::Tlsv10))
                .build()
                .unwrap(),
        );
        let tcp = TcpStream::connect(adresse).await.unwrap();
        if sonde.connect("127.0.0.1", tcp).await.is_err() {
            serveur.abort();
            test_non_joue("la pile TLS du système refuse elle-même TLS 1.0");
            return;
        }
        let tcp = TcpStream::connect(adresse).await.unwrap();
        assert!(
            super::monter(tcp, "127.0.0.1").await.is_err(),
            "le chemin hérité a accepté un serveur limité à TLS 1.0"
        );
        serveur.abort();
    }

    /// Sans le chemin hérité, le marqueur ouvre la porte au repli ; avec lui,
    /// plus de marqueur : l'interface n'a rien de plus à proposer.
    #[test]
    fn le_marqueur_ne_part_que_si_le_repli_reste_possible() {
        let m = message_coupure(false);
        assert!(m.starts_with(TLS_HERITE_INDISPONIBLE), "{m}");
        assert!(
            m.contains("2012 R2"),
            "la cause la plus probable est nommée : {m}"
        );
        let m = message_coupure(true);
        assert!(!m.contains(TLS_HERITE_INDISPONIBLE), "{m}");
        assert!(
            m.contains("certificat"),
            "reste à chercher côté serveur : {m}"
        );
    }

    /// Une coupure TCP ne doit jamais porter le marqueur NLA : les deux
    /// replis sont distincts et l'interface les traite l'un après l'autre.
    #[test]
    fn le_message_ne_confond_pas_les_deux_replis() {
        assert!(!message_coupure(false).contains("[AVASH_RDP_SANS_NLA]"));
    }

    // ---- le flux : ce que chaque transport doit à la session ----

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// Les deux bouts d'une connexion TCP locale : celui du processus RDP,
    /// puis celui du serveur.
    async fn paire_tcp() -> (tokio::net::TcpStream, tokio::net::TcpStream) {
        let ecoute = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let adresse = ecoute.local_addr().unwrap();
        let appelant = tokio::net::TcpStream::connect(adresse).await.unwrap();
        let (serveur, _) = ecoute.accept().await.unwrap();
        (appelant, serveur)
    }

    /// Les deux piles TLS qu'un `Flux` sait porter.
    #[derive(Clone, Copy)]
    enum Pile {
        Moderne,
        Heritee,
    }

    /// Une session TLS ouverte sur une connexion locale : le flux tel que le
    /// processus RDP le tient, monté par la pile voulue comme `connexion` le
    /// fait, et le bout du serveur (rustls, certificat auto-signé neuf).
    async fn session_tls(
        pile: Pile,
    ) -> (Flux, tokio_rustls::server::TlsStream<tokio::net::TcpStream>) {
        use tokio_rustls::rustls;
        let cle = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        let prive = rustls::pki_types::PrivateKeyDer::Pkcs8(cle.signing_key.serialize_der().into());
        let config = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![cle.cert.der().clone()], prive)
            .unwrap();
        let accepteur = tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(config));
        let (tcp, cote_serveur) = paire_tcp().await;
        let montage = async {
            match pile {
                Pile::Moderne => {
                    let (tls, _) = crate::tls_epingle::monter(tcp, "127.0.0.1").await.unwrap();
                    Flux::Moderne(Box::new(tls))
                }
                Pile::Heritee => super::monter(tcp, "127.0.0.1").await.unwrap().0,
            }
        };
        let (flux, cote_serveur) = tokio::join!(montage, accepteur.accept(cote_serveur));
        (flux, cote_serveur.unwrap())
    }

    /// Le flux de la sécurité RDP standard, posé sur `tcp`. Tant que le
    /// serveur n'a pas répondu, un TPKT écrit part tel quel : ce qui est écrit
    /// est ce que le serveur doit recevoir.
    fn flux_standard(tcp: tokio::net::TcpStream) -> Flux {
        let transcodeur = Transcodeur::nouveau([0; TAILLE_ALEA], Box::new(|_| Ok(())));
        Flux::Standard(Box::new(FluxStandard::nouveau(tcp, transcodeur)))
    }

    /// Un TPKT de `taille` octets, rempli de `octet`.
    fn tpkt(taille: u16, octet: u8) -> Vec<u8> {
        let longueur = taille.to_be_bytes();
        let mut pdu = vec![0x03, 0, longueur[0], longueur[1]];
        pdu.resize(usize::from(taille), octet);
        pdu
    }

    /// Écrit dans `flux` tant que l'écriture aboutit sur-le-champ : la socket
    /// se remplit, puis ce que le flux garde pour lui ; la première écriture
    /// qui devrait attendre arrête la boucle. Rend ce que le flux a pris, dans
    /// l'ordre.
    async fn ecrire_jusqu_a_l_attente(flux: &mut Flux) -> Vec<u8> {
        let mut pris = Vec::new();
        let mut tour = 0usize;
        loop {
            let pdu = tpkt(16 * 1024, u8::try_from(tour % 251).unwrap());
            let issue =
                std::future::poll_fn(|cx| Poll::Ready(Pin::new(&mut *flux).poll_write(cx, &pdu)))
                    .await;
            match issue {
                Poll::Ready(n) => {
                    let n = n.unwrap();
                    assert!(n > 0, "une écriture aboutie n'a rien pris");
                    pris.extend_from_slice(&pdu[..n]);
                }
                Poll::Pending => return pris,
            }
            tour += 1;
            assert!(pris.len() < 64 << 20, "le flux ne fait jamais patienter");
        }
    }

    /// Ferme en écriture la socket qui porte un flux TLS, sans passer par
    /// TLS : ce qui attendrait encore dans les tampons de TLS n'en sort pas,
    /// et le serveur voit la fin du flux au lieu de l'attendre.
    async fn fermer_la_socket(flux: &mut Flux) {
        use tokio::io::AsyncWriteExt as _;
        let tcp = match flux {
            Flux::Moderne(tls) => tls.get_mut().0,
            Flux::Herite(tls) => tls.get_mut().get_mut().get_mut(),
            Flux::Standard(_) => unreachable!("le flux standard ne prête pas sa socket"),
        };
        // Déjà fermée quand TLS vient de le faire : sans conséquence.
        let _ = tcp.shutdown().await;
    }

    /// Écrit un mot d'adieu, ferme le flux, puis rend ce que le serveur a lu
    /// jusqu'à la fin de la session, ou l'erreur que TLS lui rend quand la
    /// session a été coupée sans avis.
    async fn adieu_vu_du_serveur(
        mut flux: Flux,
        mut cote_serveur: tokio_rustls::server::TlsStream<tokio::net::TcpStream>,
    ) -> std::io::Result<Vec<u8>> {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        flux.write_all(b"au revoir").await.unwrap();
        flux.shutdown().await.unwrap();
        fermer_la_socket(&mut flux).await;
        let mut recu = Vec::new();
        cote_serveur.read_to_end(&mut recu).await.map(|_| recu)
    }

    /// La marque « sécurité standard » de l'onglet et l'accord inscrit pour
    /// l'hôte suivent ce que le transport dit de lui-même. Un flux RC4 qui se
    /// dirait TLS cacherait à l'utilisateur que le serveur n'est pas
    /// authentifié ; un flux TLS qui se dirait standard inscrirait un accord
    /// que personne n'a donné.
    #[test]
    fn seul_le_transport_sans_tls_se_dit_standard() {
        let _bac = BacAvashHome::poser("tls-herite-standard");
        runtime().block_on(async {
            let (tcp, _cote_serveur) = paire_tcp().await;
            assert!(
                flux_standard(tcp).est_standard(),
                "la sécurité standard passe pour un canal TLS"
            );
            let (flux, _cote_serveur) = session_tls(Pile::Moderne).await;
            assert!(
                !flux.est_standard(),
                "un canal TLS passe pour la sécurité standard"
            );
        });
    }

    /// Fermer le flux chiffré prévient le serveur que la session finit là
    /// (`close_notify`). Sans cet avis, le serveur ne distingue pas une fin
    /// d'une coupure faite par quelqu'un placé sur le réseau, et rustls la
    /// lui rend comme une erreur.
    #[test]
    fn la_fermeture_du_flux_moderne_previent_le_serveur() {
        let _bac = BacAvashHome::poser("tls-herite-adieu-moderne");
        runtime().block_on(async {
            let (flux, cote_serveur) = session_tls(Pile::Moderne).await;
            let recu = adieu_vu_du_serveur(flux, cote_serveur)
                .await
                .expect("le serveur voit une fin de session, pas une coupure");
            assert_eq!(recu, b"au revoir");
        });
    }

    /// Le même avis de fin de session par la pile du système : le chemin
    /// hérité ne relâche que le choix des suites, pas la tenue de la session.
    /// Un canal monté par cette pile reste un canal TLS : il ne porte pas la
    /// marque de la sécurité standard.
    #[test]
    fn la_fermeture_du_flux_herite_previent_le_serveur() {
        let _bac = BacAvashHome::poser("tls-herite-adieu-herite");
        runtime().block_on(async {
            let (flux, cote_serveur) = session_tls(Pile::Heritee).await;
            assert!(
                !flux.est_standard(),
                "un canal TLS hérité passe pour la sécurité standard"
            );
            let recu = adieu_vu_du_serveur(flux, cote_serveur)
                .await
                .expect("le serveur voit une fin de session, pas une coupure");
            assert_eq!(recu, b"au revoir");
        });
    }

    /// Fermer le flux de la sécurité standard ferme la socket en écriture :
    /// plus rien ne part derrière, et le serveur voit la fin de ce qui a été
    /// écrit au lieu d'attendre une suite qui ne viendra pas.
    #[test]
    fn la_fermeture_du_flux_standard_ferme_la_socket_en_ecriture() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        runtime().block_on(async {
            let (tcp, mut cote_serveur) = paire_tcp().await;
            let mut flux = flux_standard(tcp);
            let pdu = tpkt(12, 0x2A);
            flux.write_all(&pdu).await.unwrap();
            flux.shutdown().await.unwrap();
            assert!(
                flux.write_all(&pdu).await.is_err(),
                "une écriture est partie après la fermeture"
            );
            let mut recu = Vec::new();
            cote_serveur.read_to_end(&mut recu).await.unwrap();
            assert_eq!(recu, pdu);
        });
    }

    /// Vider le flux chiffré pousse vers la socket ce que TLS gardait en
    /// tampon. Quand la socket est pleine, une écriture « aboutie » peut
    /// n'être encore que chez TLS : sans vidage, le serveur ne la verrait
    /// jamais et la session attendrait sans fin la réponse à une requête qui
    /// n'est pas partie.
    #[test]
    fn le_vidage_du_flux_moderne_pousse_ce_que_tls_gardait_en_tampon() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let _bac = BacAvashHome::poser("tls-herite-vidage");
        runtime().block_on(async {
            let (mut flux, mut cote_serveur) = session_tls(Pile::Moderne).await;
            // Le serveur ne lit rien tant que la socket n'est pas pleine.
            let ecrit = ecrire_jusqu_a_l_attente(&mut flux).await;
            let total = ecrit.len();
            let serveur = tokio::spawn(async move {
                let mut recu = vec![0u8; total];
                cote_serveur.read_exact(&mut recu).await.map(|_| recu)
            });
            flux.flush().await.unwrap();
            fermer_la_socket(&mut flux).await;
            let recu = serveur
                .await
                .unwrap()
                .expect("tout ce qui a été écrit avant le vidage arrive au serveur");
            assert!(recu == ecrit, "octets perdus ou déplacés par le vidage");
        });
    }

    /// Vider le flux de la sécurité standard pousse vers la socket les PDU
    /// qu'il gardait en attente face à un serveur qui ne lisait plus : sans
    /// vidage, ils resteraient chez lui et seraient perdus à la fin de la
    /// session.
    #[test]
    fn le_vidage_du_flux_standard_pousse_ce_qui_attendait() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        runtime().block_on(async {
            let (tcp, mut cote_serveur) = paire_tcp().await;
            let mut flux = flux_standard(tcp);
            // Le serveur ne lit rien tant que la socket n'est pas pleine.
            let ecrit = ecrire_jusqu_a_l_attente(&mut flux).await;
            let serveur = tokio::spawn(async move {
                let mut recu = Vec::new();
                cote_serveur.read_to_end(&mut recu).await.map(|_| recu)
            });
            flux.flush().await.unwrap();
            // Vidé : tout est dans la socket, la fin du flux peut suivre.
            drop(flux);
            let recu = serveur.await.unwrap().unwrap();
            assert_eq!(recu.len(), ecrit.len());
            assert!(recu == ecrit, "octets perdus ou déplacés par le vidage");
        });
    }
}
