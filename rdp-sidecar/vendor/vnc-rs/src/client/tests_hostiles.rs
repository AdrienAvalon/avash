//! Un serveur VNC est une entrée non fiable. Ces tests scénarisent un serveur
//! entier dans un tampon (`tokio::io::duplex`) : le client n'a pas besoin de
//! réponses de sa part, il écrit dans le vide et lit ce qui l'attend. Chaque
//! cas couvre un défaut du code d'origine : une panique (`assert!`,
//! `unimplemented!`), un `transmute` sur une valeur venue du réseau, ou une
//! allocation à la taille que le serveur dicte.

use crate::{PixelFormat, VncConnector, VncEncoding, VncEvent};
use tokio::io::{duplex, AsyncWriteExt, DuplexStream};

const VERSION: &[u8] = b"RFB 003.008\n";

/// Format de pixel « rgba » tel que le serveur l'annonce (16 octets).
const FORMAT: [u8; 16] = [32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0];

/// Écrit d'un bloc tout ce que le serveur dira ; le client est lancé après.
async fn serveur(script: &[u8]) -> DuplexStream {
    let (client, mut serveur) = duplex(1 << 16);
    serveur.write_all(script).await.unwrap();
    // Le côté serveur reste ouvert : l'appelant décide quand fermer.
    std::mem::forget(serveur);
    client
}

/// Même chose, mais le serveur lit `a_lire` octets du client puis raccroche :
/// le client doit avoir pu écrire ses propres messages avant que le tuyau ne
/// casse, et une fin de flux au milieu d'une raison d'échec reste un refus.
fn serveur_qui_raccroche(script: Vec<u8>, a_lire: usize) -> DuplexStream {
    let (client, mut serveur) = duplex(1 << 16);
    tokio::spawn(async move {
        serveur.write_all(&script).await.unwrap();
        let mut poubelle = vec![0u8; a_lire];
        tokio::io::AsyncReadExt::read_exact(&mut serveur, &mut poubelle)
            .await
            .unwrap();
        drop(serveur);
    });
    client
}

/// Un serveur qui, après l'entrée, annonce un cadre `largeur` × `hauteur`
/// sans authentification.
fn script_sans_auth(largeur: u16, hauteur: u16) -> Vec<u8> {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[1, 1]); // un seul type de sécurité : None
    s.extend_from_slice(&0u32.to_be_bytes()); // SecurityResult : ok
    s.extend_from_slice(&largeur.to_be_bytes());
    s.extend_from_slice(&hauteur.to_be_bytes());
    s.extend_from_slice(&FORMAT);
    s.extend_from_slice(&1u32.to_be_bytes());
    s.push(b't');
    s
}

/// Les codages qu'annonce le client d'Avash (vnc.rs).
const CODAGES_D_AVASH: [VncEncoding; 5] = [
    VncEncoding::Zrle,
    VncEncoding::CopyRect,
    VncEncoding::Raw,
    VncEncoding::DesktopSizePseudo,
    VncEncoding::TouchesQemuPseudo,
];

fn connecteur(
    flux: DuplexStream,
) -> crate::client::connector::VncState<
    DuplexStream,
    impl std::future::Future<Output = Result<String, crate::VncError>> + Send + Sync + 'static,
> {
    connecteur_annoncant(flux, &CODAGES_D_AVASH)
}

/// Comme `connecteur`, en annonçant `codages` : un décodeur n'est joignable
/// que si son codage a été annoncé.
fn connecteur_annoncant(
    flux: DuplexStream,
    codages: &[VncEncoding],
) -> crate::client::connector::VncState<
    DuplexStream,
    impl std::future::Future<Output = Result<String, crate::VncError>> + Send + Sync + 'static,
> {
    codages
        .iter()
        .fold(
            VncConnector::new(flux).set_auth_method(async { Ok("secret".to_owned()) }),
            |c, e| c.add_encoding(*e),
        )
        .set_pixel_format(PixelFormat::rgba())
        .build()
        .unwrap()
}

/// Attend la première erreur de la file ; échoue si la file se ferme sans
/// erreur (tâche de décodage tombée sur une panique) ou reste muette.
async fn premiere_erreur(client: crate::VncClient) -> String {
    let mut evenements = client.take_events().await.expect("file des événements");
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(3), evenements.recv()).await {
            Ok(Some(VncEvent::Error(message))) => return message,
            Ok(Some(_)) => {}
            Ok(None) => panic!("la file s'est fermée sans erreur : la tâche de décodage a paniqué"),
            Err(_) => panic!("aucun événement : le décodeur n'a ni abouti ni signalé d'erreur"),
        }
    }
}

/// Comme `connecteur`, mais le serveur est déjà connu sous TLS : une ligne
/// `cle` (`vnc:<hôte>:<port>`) existe, donc TLS est exigé (modèle HSTS).
fn connecteur_exigeant_tls(
    flux: DuplexStream,
    cle: &str,
) -> crate::client::connector::VncState<
    DuplexStream,
    impl std::future::Future<Output = Result<String, crate::VncError>> + Send + Sync + 'static,
> {
    VncConnector::new(flux)
        .set_auth_method(async { Ok("secret".to_owned()) })
        .exiger_tls(Some(cle.to_owned()))
        .add_encoding(VncEncoding::Raw)
        .set_pixel_format(PixelFormat::rgba())
        .build()
        .unwrap()
}

/// Monteur TLS « identité » : sur un `DuplexStream` (tampon en mémoire),
/// « passer sous TLS » ne change pas le flux, ce qui suffit à scénariser
/// `vencrypt()` sans certificat ni pair TLS. Le vrai monteur (vnc.rs) échange le
/// flux clair contre un flux chiffré ; ici le type `S` reste le même, donc
/// l'identité convient.
fn upgrader_identite() -> crate::client::connector::TlsUpgrader<DuplexStream> {
    Box::new(|flux| {
        Box::pin(async move { Ok(flux) })
            as std::pin::Pin<
                Box<
                    dyn std::future::Future<Output = Result<DuplexStream, crate::VncError>>
                        + Send
                        + Sync,
                >,
            >
    })
}

/// Comme `connecteur`, mais l'appelant sait monter TLS : le `tls_upgrader` est
/// posé, donc le client choisit VeNCrypt (type 19) quand le serveur l'offre
/// (comme vnc.rs le pose en production, inconditionnellement).
fn connecteur_avec_tls(
    flux: DuplexStream,
) -> crate::client::connector::VncState<
    DuplexStream,
    impl std::future::Future<Output = Result<String, crate::VncError>> + Send + Sync + 'static,
> {
    VncConnector::new(flux)
        .set_auth_method(async { Ok("secret".to_owned()) })
        .set_tls_upgrader(upgrader_identite())
        .add_encoding(VncEncoding::Raw)
        .set_pixel_format(PixelFormat::rgba())
        .build()
        .unwrap()
}

/// Le `ServerInit` d'un bureau 4×4 sans nom particulier, ce que `VncClient::new`
/// lit une fois l'authentification (VeNCrypt ou VNC) passée.
fn server_init_4x4() -> Vec<u8> {
    let mut s = Vec::new();
    s.extend_from_slice(&4u16.to_be_bytes()); // largeur
    s.extend_from_slice(&4u16.to_be_bytes()); // hauteur
    s.extend_from_slice(&FORMAT);
    s.extend_from_slice(&1u32.to_be_bytes()); // longueur du nom
    s.push(b't');
    s
}

/// Comme `serveur_qui_ecoute`, mais le serveur ne lit QUE `a_lire` octets du
/// client puis ferme le flux : tout `read` du client resté en attente reçoit
/// alors une fin de flux et le client renonce, au lieu d'attendre à jamais une
/// réponse que ce serveur figé ne donnera pas. Sert à prouver le choix du
/// client (les premiers octets) sans risque d'interblocage, quel que soit le
/// chemin qu'il prend.
fn serveur_qui_ecoute_borne(
    script: Vec<u8>,
    a_lire: usize,
) -> (DuplexStream, tokio::task::JoinHandle<Vec<u8>>) {
    let (client, mut serveur) = duplex(1 << 16);
    let handle = tokio::spawn(async move {
        serveur.write_all(&script).await.unwrap();
        let mut recu = vec![0u8; a_lire];
        tokio::io::AsyncReadExt::read_exact(&mut serveur, &mut recu)
            .await
            .unwrap();
        drop(serveur);
        recu
    });
    (client, handle)
}

/// Un serveur qui écrit `script`, puis lit tout ce que le client lui envoie
/// jusqu'à la fermeture du flux, rendu par le `JoinHandle`. Sert à prouver ce
/// que le client a, ou n'a pas, envoyé avant de renoncer.
fn serveur_qui_ecoute(script: Vec<u8>) -> (DuplexStream, tokio::task::JoinHandle<Vec<u8>>) {
    let (client, mut serveur) = duplex(1 << 16);
    let handle = tokio::spawn(async move {
        serveur.write_all(&script).await.unwrap();
        let mut recu = Vec::new();
        let _ = tokio::io::AsyncReadExt::read_to_end(&mut serveur, &mut recu).await;
        recu
    });
    (client, handle)
}

/// `assert!(!security_types.is_empty())` à l'origine : un serveur qui
/// n'annonce aucun type de sécurité après en avoir promis faisait tomber le
/// client. (Le cas « zéro types » est déjà une erreur en lecture ; celui-ci
/// vérifie que la voie reste une erreur, jamais une panique.)
#[tokio::test]
async fn un_serveur_sans_type_de_securite_donne_une_erreur() {
    let mut s = VERSION.to_vec();
    s.push(0); // aucun type : suivi d'une raison
    s.extend_from_slice(&4u32.to_be_bytes());
    s.extend_from_slice(b"nope");
    // Le serveur lit la version du client (12 octets) puis raccroche : la
    // raison vaut les quatre octets annoncés, la fermeture n'y change rien.
    let flux = serveur_qui_raccroche(s, 12);
    let Err(e) = connecteur(flux).try_start().await else {
        panic!("un serveur sans type de sécurité a été accepté")
    };
    assert!(e.to_string().contains("nope"), "{e}");
}

/// Le protocole VNC veut que le client saute les types de sécurité qu'il ne
/// connaît pas. Un serveur macOS (ARD 30, 33, 35, 36) ou UltraVNC/RealVNC
/// annonce de tels types À CÔTÉ de VncAuth : la connexion doit aboutir sur
/// VncAuth, sans tomber sur « Unknow VNC security type: 30 ».
#[tokio::test]
async fn un_type_de_securite_inconnu_a_cote_de_vnc_auth_ne_bloque_pas() {
    let mut s = VERSION.to_vec();
    // Trois types : 30 et 33 hors énumération (ARD macOS), 2 = VncAuth.
    s.extend_from_slice(&[3, 30, 33, 2]);
    s.extend_from_slice(&[0x5a; 16]); // défi VncAuth
    s.extend_from_slice(&0u32.to_be_bytes()); // AuthResult : ok
    s.extend_from_slice(&4u16.to_be_bytes()); // largeur
    s.extend_from_slice(&4u16.to_be_bytes()); // hauteur
    s.extend_from_slice(&FORMAT);
    s.extend_from_slice(&1u32.to_be_bytes());
    s.push(b't');
    let flux = serveur(&s).await;
    let issue = connecteur(flux).try_start().await;
    assert!(
        issue.is_ok(),
        "un type inconnu à côté de VncAuth doit laisser la connexion aboutir : {:?}",
        issue.err()
    );
}

/// Une liste qui ne contient QUE des types inconnus doit rendre une erreur
/// explicite nommant les types reçus, jamais une panique ni l'opaque « Unknow
/// VNC security type ».
#[tokio::test]
async fn une_liste_de_types_tous_inconnus_donne_une_erreur_explicite() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[2, 30, 33]); // deux types, tous deux hors énumération
    let flux = serveur(&s).await;
    let Err(e) = connecteur(flux).try_start().await else {
        panic!("une liste de types tous inconnus a été acceptée")
    };
    let msg = e.to_string();
    assert!(
        msg.contains("inconnus") && msg.contains("30") && msg.contains("33"),
        "l'erreur doit nommer les types inconnus reçus : {msg}"
    );
}

/// `AuthResult::from(u32)` transmutait la valeur du serveur vers une
/// énumération à deux variantes : 7 était un comportement indéfini. C'est un
/// échec d'authentification, dit comme tel.
#[tokio::test]
async fn un_resultat_d_authentification_inconnu_est_un_echec() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[1, 2]); // VncAuth
    s.extend_from_slice(&[0x5a; 16]); // défi
    s.extend_from_slice(&7u32.to_be_bytes()); // ni 0 ni 1
    s.extend_from_slice(&3u32.to_be_bytes());
    s.extend_from_slice(b"bad");
    // Version (12), choix du type (1), réponse au défi (16) : puis le serveur
    // raccroche, après une raison qui vaut les trois octets annoncés.
    let flux = serveur_qui_raccroche(s, 12 + 1 + 16);
    let Err(e) = connecteur(flux).try_start().await else {
        panic!("un résultat d'authentification à 7 a été pris pour un succès")
    };
    assert!(
        matches!(e, crate::VncError::WrongPassword),
        "un refus d'authentification doit se présenter comme tel : {e}"
    );
}

/// rustvncserver raccroche juste après le résultat, sans la raison que la
/// 3.8 prévoit : le refus doit rester un mot de passe refusé, et non
/// « unexpected end of file ».
#[tokio::test]
async fn un_refus_sans_raison_reste_un_mot_de_passe_refuse() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[1, 2]);
    s.extend_from_slice(&[0x5a; 16]);
    s.extend_from_slice(&1u32.to_be_bytes()); // refusé, et plus rien
    let flux = serveur_qui_raccroche(s, 12 + 1 + 16);
    let Err(e) = connecteur(flux).try_start().await else {
        panic!("un refus sans raison a été pris pour un succès")
    };
    assert!(matches!(e, crate::VncError::WrongPassword), "{e}");
}

/// Un cadre de 65535 × 65535 fait 17 Gio en RGBA : refusé à l'entrée, avant
/// que quiconque n'alloue.
#[tokio::test]
async fn une_resolution_deraisonnable_est_refusee_avant_toute_allocation() {
    let flux = serveur(&script_sans_auth(65535, 65535)).await;
    let issue = connecteur(flux).try_start().await;
    let Err(e) = issue else {
        panic!("un cadre de 65535x65535 a été accepté")
    };
    assert!(e.to_string().contains("inacceptable"), "{e}");
}

/// Les décodeurs allouent à la taille du rectangle avant de lire : un
/// rectangle qui déborde du cadre est refusé, et un rectangle qui y tient
/// arrive comme image.
#[tokio::test]
async fn un_rectangle_hors_du_cadre_est_refuse_et_un_rectangle_dedans_passe() {
    let mut s = script_sans_auth(4, 4);
    // Une mise à jour d'un rectangle brut 2×2 en (0,0) : accepté.
    s.extend_from_slice(&[0, 0, 0, 1]);
    s.extend_from_slice(&[0, 0, 0, 0, 0, 2, 0, 2, 0, 0, 0, 0]);
    s.extend_from_slice(&[7; 16]);
    // Puis un rectangle 4×4 en (2,2), qui déborde : refusé, sans lire ses
    // 64 octets (qui ne sont d'ailleurs pas là).
    s.extend_from_slice(&[0, 0, 0, 1]);
    s.extend_from_slice(&[0, 2, 0, 2, 0, 4, 0, 4, 0, 0, 0, 0]);
    let flux = serveur(&s).await;
    let client = connecteur(flux)
        .try_start()
        .await
        .unwrap()
        .finish()
        .unwrap();
    let mut evenements = client.take_events().await.expect("file des événements");
    assert!(
        client.take_events().await.is_none(),
        "la file ne se prend qu'une fois"
    );
    let mut image_vue = false;
    loop {
        match evenements.recv().await {
            Some(VncEvent::SetResolution(_) | VncEvent::UpdateDone) => {}
            Some(VncEvent::RawImage(rect, data)) => {
                assert_eq!((rect.x, rect.y, rect.width, rect.height), (0, 0, 2, 2));
                assert_eq!(data, vec![7; 16]);
                image_vue = true;
            }
            Some(VncEvent::Error(message)) => {
                assert!(message.contains("hors du cadre"), "{message}");
                break;
            }
            autre => panic!("événement inattendu : {autre:?}"),
        }
    }
    assert!(image_vue, "le rectangle dans le cadre n'est jamais arrivé");
}

/// Après `take_events`, le client refuse de lire lui-même : les deux voies ne
/// coexistent pas.
#[tokio::test]
async fn apres_take_events_le_client_ne_lit_plus_lui_meme() {
    let flux = serveur(&script_sans_auth(4, 4)).await;
    let client = connecteur(flux)
        .try_start()
        .await
        .unwrap()
        .finish()
        .unwrap();
    let _file = client.take_events().await.expect("file des événements");
    assert!(client.poll_event().await.is_err());
    assert!(client.recv_event().await.is_err());
}

/// Une mise à jour sans le moindre pixel doit tout de même signaler sa fin,
/// sinon le client, qui ne redemande qu'après une image, attendrait à jamais
/// une image que le serveur attend, lui, qu'on redemande : bureau figé.
///
/// À un changement de résolution, TigerVNC/x11vnc/QEMU envoient une
/// `FramebufferUpdate` d'un seul pseudo-rectangle DesktopSize (aucun pixel), et
/// certains serveurs une mise à jour à zéro rectangle.
#[tokio::test]
async fn chaque_mise_a_jour_signale_sa_fin_meme_sans_pixel() {
    let mut s = script_sans_auth(4, 4);
    // Mise à jour 1 : un seul pseudo-rectangle DesktopSize 8×8 (encodage -223),
    // sans un octet de pixel, ce que le serveur envoie au changement de mode.
    s.extend_from_slice(&[0, 0, 0, 1]); // type 0, padding, 1 rectangle
    s.extend_from_slice(&[0, 0, 0, 0, 0, 8, 0, 8, 0xFF, 0xFF, 0xFF, 0x21]);
    // Mise à jour 2 : zéro rectangle.
    s.extend_from_slice(&[0, 0, 0, 0]); // type 0, padding, 0 rectangle
    let flux = serveur(&s).await;
    let client = connecteur(flux)
        .try_start()
        .await
        .unwrap()
        .finish()
        .unwrap();
    let mut evenements = client.take_events().await.expect("file des événements");
    let mut fins = 0u32;
    let mut redimension_vu = false;
    // Chacune des deux mises à jour doit produire un `UpdateDone` ; sans lui, le
    // `recv` resterait bloqué (le serveur ne parle plus, le client n'ose plus
    // redemander) et le délai ci-dessous ferait tomber le test.
    while fins < 2 {
        match tokio::time::timeout(std::time::Duration::from_secs(3), evenements.recv()).await {
            Ok(Some(VncEvent::UpdateDone)) => fins += 1,
            Ok(Some(VncEvent::SetResolution(s))) => {
                if s.width == 8 && s.height == 8 {
                    redimension_vu = true;
                }
            }
            Ok(Some(VncEvent::Error(m))) => panic!("erreur inattendue : {m}"),
            Ok(Some(_)) => {}
            Ok(None) => panic!("le serveur a fermé avant les deux fins de mise à jour"),
            Err(_) => panic!(
                "aucun signal de fin de mise à jour : le bureau resterait figé après un \
                 changement de résolution"
            ),
        }
    }
    assert!(
        redimension_vu,
        "le pseudo-rectangle DesktopSize n'a pas été rapporté comme redimensionnement"
    );
}

/// Un serveur déjà connu sous TLS (une ligne `vnc:<hôte>:<port>` existe, donc
/// l'appelant a posé `exiger_tls`) ne doit pas pouvoir retomber en RFB clair.
/// Le script ci-dessous est celui d'une authentification VNC classique QUI
/// RÉUSSIT : sans la garde, le client choisit VncAuth, répond au défi DES et se
/// connecte en clair. La garde doit refuser AVANT tout envoi du choix de
/// sécurité et de la réponse DES : le serveur ne doit avoir reçu que les douze
/// octets de la version.
///
/// Un interposeur n'a pas à casser TLS : il lui suffit de réécrire, en clair,
/// la liste des types de sécurité pour en retirer VeNCrypt (type 19).
#[tokio::test]
async fn le_serveur_deja_connu_en_tls_refuse_la_retrogradation() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[1, 2]); // un seul type : VncAuth (pas de 19)
    s.extend_from_slice(&[0x5a; 16]); // défi VncAuth
    s.extend_from_slice(&0u32.to_be_bytes()); // AuthResult : ok
    s.extend_from_slice(&4u16.to_be_bytes()); // largeur
    s.extend_from_slice(&4u16.to_be_bytes()); // hauteur
    s.extend_from_slice(&FORMAT);
    s.extend_from_slice(&1u32.to_be_bytes());
    s.push(b't');
    let (flux, ecoute) = serveur_qui_ecoute(s);
    let issue = connecteur_exigeant_tls(flux, "vnc:S:5900")
        .try_start()
        .await;
    let Err(e) = issue else {
        panic!("un serveur connu sous TLS a été accepté en RFB clair")
    };
    let msg = e.to_string();
    assert!(
        msg.contains("TLS") && msg.contains("vnc:S:5900") && msg.contains("rdp_known_hosts"),
        "l'erreur doit nommer l'exigence de TLS et la ligne à retirer : {msg}"
    );
    // La preuve que rien n'a fui : le client n'a envoyé que sa version (12 o),
    // ni l'octet de choix VncAuth, ni la réponse DES de 16 octets.
    let recu = ecoute.await.unwrap();
    assert_eq!(
        recu.len(),
        VERSION.len(),
        "le client a envoyé plus que sa version : le mot de passe a pu fuir ({recu:?})"
    );
}

/// `refuser_clair` : un serveur sans VeNCrypt est refusé avant de choisir le
/// type de sécurité. Les scripts sont ceux de sessions en clair QUI
/// RÉUSSISSENT (VncAuth, puis sans authentification) : sans la garde, le
/// client répondrait au défi DES ou enverrait `ClientInit`. Le serveur ne doit
/// avoir reçu que les douze octets de la version.
#[tokio::test]
async fn le_clair_refuse_s_arrete_avant_le_choix_de_securite() {
    let mut vnc_auth = VERSION.to_vec();
    vnc_auth.extend_from_slice(&[1, 2]); // un seul type : VncAuth
    vnc_auth.extend_from_slice(&[0x5a; 16]); // défi VncAuth
    vnc_auth.extend_from_slice(&0u32.to_be_bytes()); // AuthResult : ok
    vnc_auth.extend_from_slice(&script_sans_auth(4, 4)[VERSION.len() + 2 + 4..]);
    for script in [vnc_auth, script_sans_auth(4, 4)] {
        let (flux, ecoute) = serveur_qui_ecoute(script);
        let issue = VncConnector::new(flux)
            .set_auth_method(async { Ok("secret".to_owned()) })
            .refuser_clair(true)
            .add_encoding(VncEncoding::Raw)
            .set_pixel_format(PixelFormat::rgba())
            .build()
            .unwrap()
            .try_start()
            .await;
        assert!(
            matches!(issue, Err(crate::VncError::ClairRefuse)),
            "une session en clair interdite a été poursuivie"
        );
        let recu = ecoute.await.unwrap();
        assert_eq!(
            recu.len(),
            VERSION.len(),
            "le client a envoyé plus que sa version ({recu:?})"
        );
    }
}

/// RFB 3.3 : le serveur impose le type de sécurité, VeNCrypt n'existe pas.
/// `refuser_clair` y vaut aussi : ni réponse au défi ni `ClientInit`.
#[tokio::test]
async fn le_clair_refuse_vaut_aussi_en_rfb_3_3() {
    let mut s = b"RFB 003.003\n".to_vec();
    s.extend_from_slice(&2u32.to_be_bytes()); // type imposé : VncAuth
    s.extend_from_slice(&[0x5a; 16]); // défi VncAuth
    s.extend_from_slice(&0u32.to_be_bytes()); // AuthResult : ok
    let (flux, ecoute) = serveur_qui_ecoute(s);
    let issue = VncConnector::new(flux)
        .set_auth_method(async { Ok("secret".to_owned()) })
        .set_tls_upgrader(upgrader_identite())
        .refuser_clair(true)
        .add_encoding(VncEncoding::Raw)
        .set_pixel_format(PixelFormat::rgba())
        .build()
        .unwrap()
        .try_start()
        .await;
    assert!(matches!(issue, Err(crate::VncError::ClairRefuse)));
    assert_eq!(ecoute.await.unwrap().len(), VERSION.len());
}

/// La longueur du nom du bureau (ServerInit, name-length en u32) doit être
/// bornée AVANT toute allocation, comme le texte du presse-papiers : allouée
/// telle quelle, une annonce de 0xFFFFFFFF réclame 4 Gio avant de lire un octet
/// (abandon du processus sous Windows, attente du délai de lecture sous Linux,
/// où l'allocation à zéro est paresseuse).
#[tokio::test]
async fn un_nom_de_bureau_deraisonnable_est_refuse_avant_toute_allocation() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[1, 1]); // un seul type de sécurité : None
    s.extend_from_slice(&0u32.to_be_bytes()); // SecurityResult : ok
    s.extend_from_slice(&4u16.to_be_bytes()); // largeur
    s.extend_from_slice(&4u16.to_be_bytes()); // hauteur
    s.extend_from_slice(&FORMAT);
    s.extend_from_slice(&u32::MAX.to_be_bytes()); // name-length = 0xFFFFFFFF
                                                  // ...et pas un octet de nom : la borne doit tomber avant toute lecture. Le
                                                  // serveur lit les 14 octets que le client envoie (version 12, choix None 1,
                                                  // drapeau partagé 1) puis raccroche, pour qu'un échec de lecture (ancien
                                                  // code, après une allocation de 4 Gio) se distingue de la borne du codec
                                                  // (code corrigé, aucune allocation).
    let flux = serveur_qui_raccroche(s, VERSION.len() + 1 + 1);
    let Err(e) = connecteur(flux).try_start().await else {
        panic!("un nom de bureau de 0xFFFFFFFF octets a été accepté")
    };
    assert!(
        e.to_string().contains("borne"),
        "le nom doit être refusé par la borne du codec avant toute allocation : {e}"
    );
}

/// Un serveur hostile peut coder une tuile TRLE à palette de 2 couleurs puis y
/// désigner un indice hors palette : l'octet de contrôle du RLE indexé porte
/// `index = control & 0x7f`, jusqu'à 127. `copy_indexed` tranchait alors
/// `palette[start..start + bpp]` hors des bornes, et la panique de la tâche de
/// décodage fermait le canal de sortie, présentée comme une fermeture par le
/// serveur. Un indice hors palette doit devenir une `VncEvent::Error` franche.
///
/// La même faille existe en ZRLE, mais exigerait un flux zlib forgé ; le chemin
/// `copy_indexed` est identique et éprouvé ici en TRLE, non compressé.
#[tokio::test]
async fn un_indice_de_palette_hors_borne_en_trle_est_une_erreur_pas_une_panique() {
    let mut s = script_sans_auth(4, 4);
    // Une mise à jour d'un seul rectangle 4×4 en (0,0), codé TRLE (encodage 15).
    s.extend_from_slice(&[0, 0, 0, 1]);
    s.extend_from_slice(&[0, 0, 0, 0, 0, 4, 0, 4, 0, 0, 0, 15]);
    // Ce portage lit d'abord une longueur u32 (bloc préfixé, ignoré ici avec 0)
    // puis la tuile depuis le flux. Tuile TRLE : octet de contrôle 0x82 (RLE
    // indexé, palette de 2 couleurs), six octets CPIXEL (deux couleurs sur
    // 3 octets chacune), puis 0x05 : indice 5, série de 1. La palette n'a que
    // deux entrées (indices 0 et 1) : l'indice 5 vise palette[20..24] sur
    // 8 octets.
    s.extend_from_slice(&[0, 0, 0, 0]);
    s.extend_from_slice(&[0x82, 1, 2, 3, 4, 5, 6, 0x05]);
    let flux = serveur(&s).await;
    let client = connecteur_annoncant(flux, &[VncEncoding::Trle])
        .try_start()
        .await
        .unwrap()
        .finish()
        .unwrap();
    let mut evenements = client.take_events().await.expect("file des événements");
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(3), evenements.recv()).await {
            Ok(Some(VncEvent::Error(message))) => {
                // Chemin corrigé : une erreur d'image franche, pas une panique.
                assert!(
                    message.contains("decoded"),
                    "l'erreur doit venir d'une donnée d'image invalide : {message}"
                );
                return;
            }
            Ok(Some(_)) => {}
            Ok(None) => panic!(
                "le canal de sortie s'est fermé sans erreur : la tâche de décodage a paniqué \
                 sur l'indice de palette hors borne"
            ),
            Err(_) => panic!("aucun événement : le décodeur n'a ni abouti ni signalé d'erreur"),
        }
    }
}

/// VeNCrypt (type 19) doit être préféré à l'authentification VNC en clair
/// (type 2) quand le serveur offre les deux ET que l'appelant sait monter TLS
/// (TigerVNC avec `SecurityTypes=VeNCrypt,X509Vnc,VncAuth`). Une inversion de
/// la condition de préférence dans `Authenticate` ferait basculer ces serveurs
/// en clair. Le premier octet écrit après la version est le type de sécurité
/// choisi ; il doit valoir 19, pas 2.
#[tokio::test]
async fn vencrypt_est_prefere_a_l_auth_vnc_quand_les_deux_sont_offerts() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[2, 2, 19]); // deux types offerts : VncAuth (2) ET VeNCrypt (19)
    s.extend_from_slice(&[0, 2]); // version VeNCrypt du serveur : 0.2
    s.push(1); // ack de version ≠ 0 : le client renonce ici, après avoir choisi
               // Le serveur lit la version (12 o) et l'octet de choix, puis ferme : que le
               // client ait pris VeNCrypt (il bloquerait ensuite sur l'ack) ou VncAuth (il
               // bloquerait sur le défi), il est débloqué et renonce : pas d'interblocage.
    let (flux, ecoute) = serveur_qui_ecoute_borne(s, VERSION.len() + 1);
    let issue = connecteur_avec_tls(flux).try_start().await;
    assert!(
        issue.is_err(),
        "le serveur a refusé la version VeNCrypt : la connexion ne doit pas aboutir"
    );
    let recu = ecoute.await.unwrap();
    assert_eq!(
        recu[VERSION.len()],
        19,
        "le client a choisi le type {} au lieu de VeNCrypt (19) : il retombe en clair alors \
         que VeNCrypt était offert",
        recu[VERSION.len()]
    );
}

/// VeNCrypt n'accepte que les sous-types X.509 : les sous-types TLS anonymes
/// (Diffie-Hellman sans certificat, 256/257) ne prouvent pas à qui l'on parle.
/// Un serveur qui n'offre qu'eux doit être refusé par une erreur nommant X.509,
/// jamais accepté en silence.
#[tokio::test]
async fn vencrypt_refuse_les_sous_types_tls_anonymes() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[1, 19]); // un seul type : VeNCrypt
    s.extend_from_slice(&[0, 2]); // version VeNCrypt 0.2
    s.push(0); // ack de version : ok
    s.push(2); // deux sous-types
    s.extend_from_slice(&256u32.to_be_bytes()); // TLSNone (anonyme)
    s.extend_from_slice(&257u32.to_be_bytes()); // TLSVnc (anonyme)
    let flux = serveur(&s).await;
    let Err(e) = connecteur_avec_tls(flux).try_start().await else {
        panic!("un serveur VeNCrypt sans sous-type X.509 a été accepté")
    };
    assert!(
        e.to_string().contains("X.509"),
        "l'erreur doit nommer X.509 et le refus des sous-types anonymes : {e}"
    );
    assert!(
        matches!(e, crate::VncError::VeNCryptSansX509 { clair_offert: false }),
        "aucun type RFB classique n'était offert : rien vers quoi se replier ({e:?})"
    );
}

/// TigerVNC par défaut : VncAuth à côté de VeNCrypt en TLS anonyme. L'erreur
/// dit qu'un type RFB classique était offert, pour que l'appelant se
/// reconnecte sans VeNCrypt au lieu de refuser un serveur qu'il accepterait
/// s'il ne proposait pas TLS.
#[tokio::test]
async fn vencrypt_anonyme_a_cote_de_vnc_auth_signale_le_repli_possible() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[2, 2, 19]); // VncAuth (2) et VeNCrypt (19)
    s.extend_from_slice(&[0, 2]); // version VeNCrypt 0.2
    s.push(0); // ack de version : ok
    s.push(1); // un sous-type
    s.extend_from_slice(&258u32.to_be_bytes()); // TLSVnc (anonyme)
    let flux = serveur(&s).await;
    let Err(e) = connecteur_avec_tls(flux).try_start().await else {
        panic!("un sous-type TLS anonyme a été accepté")
    };
    assert!(
        matches!(e, crate::VncError::VeNCryptSansX509 { clair_offert: true }),
        "VncAuth était offert : l'erreur doit le dire ({e:?})"
    );
}

/// Sous-type X509Vnc (261) : après le passage TLS, le client répond au défi
/// VNC (DES) comme en authentification VNC classique, puis se connecte.
#[tokio::test]
async fn vencrypt_x509vnc_repond_au_defi_et_se_connecte() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[1, 19]); // VeNCrypt
    s.extend_from_slice(&[0, 2]); // version 0.2
    s.push(0); // ack de version
    s.push(1); // un sous-type
    s.extend_from_slice(&261u32.to_be_bytes()); // X509Vnc
    s.push(1); // ack du sous-type choisi
               // TLS (identité), puis défi VNC de 16 octets et résultat.
    s.extend_from_slice(&[0x5a; 16]); // défi
    s.extend_from_slice(&0u32.to_be_bytes()); // AuthResult : ok
    s.extend_from_slice(&server_init_4x4());
    let flux = serveur(&s).await;
    connecteur_avec_tls(flux)
        .try_start()
        .await
        .expect("VeNCrypt X509Vnc doit aboutir")
        .finish()
        .expect("le client doit être connecté");
}

/// `refuser_clair` n'interdit que le clair : un serveur qui offre VeNCrypt
/// X.509 à côté de l'authentification classique est joint sous TLS, comme
/// sans la garde.
#[tokio::test]
async fn le_clair_refuse_laisse_passer_vencrypt_x509() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[2, 2, 19]); // VncAuth et VeNCrypt
    s.extend_from_slice(&[0, 2]); // version 0.2
    s.push(0); // ack de version
    s.push(1); // un sous-type
    s.extend_from_slice(&261u32.to_be_bytes()); // X509Vnc
    s.push(1); // ack du sous-type choisi
    s.extend_from_slice(&[0x5a; 16]); // défi
    s.extend_from_slice(&0u32.to_be_bytes()); // AuthResult : ok
    s.extend_from_slice(&server_init_4x4());
    let flux = serveur(&s).await;
    VncConnector::new(flux)
        .set_auth_method(async { Ok("secret".to_owned()) })
        .set_tls_upgrader(upgrader_identite())
        .refuser_clair(true)
        .add_encoding(VncEncoding::Raw)
        .set_pixel_format(PixelFormat::rgba())
        .build()
        .unwrap()
        .try_start()
        .await
        .expect("VeNCrypt X.509 doit aboutir malgré le refus du clair")
        .finish()
        .expect("le client doit être connecté");
}

/// Sous-type X509None (260) : après le passage TLS, le serveur n'envoie qu'un
/// résultat de sécurité (pas de défi), et le client se connecte.
#[tokio::test]
async fn vencrypt_x509none_lit_le_seul_resultat_et_se_connecte() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[1, 19]); // VeNCrypt
    s.extend_from_slice(&[0, 2]); // version 0.2
    s.push(0); // ack de version
    s.push(1); // un sous-type
    s.extend_from_slice(&260u32.to_be_bytes()); // X509None
    s.push(1); // ack du sous-type choisi
               // TLS (identité), puis le seul résultat de sécurité.
    s.extend_from_slice(&0u32.to_be_bytes()); // résultat : ok
    s.extend_from_slice(&server_init_4x4());
    let flux = serveur(&s).await;
    connecteur_avec_tls(flux)
        .try_start()
        .await
        .expect("VeNCrypt X509None doit aboutir")
        .finish()
        .expect("le client doit être connecté");
}

/// Le client ne parle que VeNCrypt 0.2 (la seule version qui porte les
/// sous-types sur quatre octets) : une version antérieure annoncée par le
/// serveur doit être refusée par une erreur nommant la version, jamais
/// poursuivie à l'aveugle.
#[tokio::test]
async fn vencrypt_refuse_une_version_anterieure_a_0_2() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[1, 19]); // VeNCrypt
    s.extend_from_slice(&[0, 1]); // version VeNCrypt 0.1 : trop ancienne
    let flux = serveur(&s).await;
    let Err(e) = connecteur_avec_tls(flux).try_start().await else {
        panic!("une version VeNCrypt 0.1 a été acceptée")
    };
    let msg = e.to_string();
    assert!(
        msg.contains("0.1") && msg.contains("non prise en charge"),
        "l'erreur doit nommer la version VeNCrypt refusée : {msg}"
    );
}

/// Un serveur qui refuse le mot de passe puis NE RACCROCHE PAS : la 3.8
/// (§7.1.2) fait suivre le résultat d'une longueur (u32) et d'autant d'octets
/// de raison. Lire jusqu'à la fin du flux tiendrait le sidecar en lecture
/// jusqu'au délai de connexion, en empilant tout ce que le serveur déverse.
/// La raison annoncée doit être lue pour ce qu'elle annonce, rien de plus, et
/// le refus rendu tout de suite.
#[tokio::test]
async fn une_raison_de_refus_ne_se_lit_pas_au_dela_de_la_longueur_annoncee() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[1, 2]); // un seul type : VncAuth
    s.extend_from_slice(&[0x5a; 16]); // défi
    s.extend_from_slice(&1u32.to_be_bytes()); // AuthResult : refusé
    s.extend_from_slice(&3u32.to_be_bytes()); // reason-length
    s.extend_from_slice(b"bad");
    // ...puis le serveur déverse des octets sans jamais fermer : ils ne font
    // pas partie de la raison et ne doivent pas être lus.
    s.extend_from_slice(&[b'Z'; 8192]);
    let flux = serveur(&s).await;
    let issue = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        connecteur(flux).try_start(),
    )
    .await;
    let Ok(issue) = issue else {
        panic!(
            "le client lit encore la raison d'échec : un serveur qui ne raccroche pas le tient \
                jusqu'au délai de connexion"
        )
    };
    let Err(e) = issue else {
        panic!("un mot de passe refusé a été pris pour un succès")
    };
    assert!(
        matches!(e, crate::VncError::WrongPassword),
        "un refus d'authentification doit se présenter comme tel : {e}"
    );
}

/// Même cas sur la voie VeNCrypt (authentification VNC tunnelée sous TLS) : au
/// premier contact TOFU, le serveur d'en face peut refuser le mot de passe puis
/// retenir le sidecar en lecture sans fin.
#[tokio::test]
async fn une_raison_de_refus_vencrypt_ne_se_lit_pas_au_dela_de_la_longueur_annoncee() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[1, 19]); // VeNCrypt
    s.extend_from_slice(&[0, 2]); // version 0.2
    s.push(0); // ack de version
    s.push(1); // un sous-type
    s.extend_from_slice(&261u32.to_be_bytes()); // X509Vnc
    s.push(1); // ack du sous-type choisi
               // TLS (identité), puis défi VNC et refus.
    s.extend_from_slice(&[0x5a; 16]); // défi
    s.extend_from_slice(&1u32.to_be_bytes()); // AuthResult : refusé
    s.extend_from_slice(&5u32.to_be_bytes()); // reason-length
    s.extend_from_slice(b"refus");
    s.extend_from_slice(&[b'Z'; 8192]); // et le flux reste ouvert
    let flux = serveur(&s).await;
    let issue = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        connecteur_avec_tls(flux).try_start(),
    )
    .await;
    let Ok(issue) = issue else {
        panic!("le client lit encore la raison d'échec VeNCrypt jusqu'à la fin du flux")
    };
    let Err(e) = issue else {
        panic!("un mot de passe refusé sous VeNCrypt a été pris pour un succès")
    };
    assert!(
        matches!(e, crate::VncError::WrongPassword),
        "un refus d'authentification doit se présenter comme tel : {e}"
    );
}

/// La raison d'un refus de connexion (aucun type de sécurité annoncé, §7.1.2)
/// suit la même règle, avant même que le mot de passe soit demandé.
#[tokio::test]
async fn une_raison_de_refus_de_connexion_ne_se_lit_pas_au_dela_de_la_longueur_annoncee() {
    let mut s = VERSION.to_vec();
    s.push(0); // aucun type de sécurité : suivi d'une raison
    s.extend_from_slice(&4u32.to_be_bytes());
    s.extend_from_slice(b"nope");
    s.extend_from_slice(&[b'Z'; 8192]); // et le flux reste ouvert
    let flux = serveur(&s).await;
    let issue = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        connecteur(flux).try_start(),
    )
    .await;
    let Ok(issue) = issue else {
        panic!("le client lit encore la raison du refus de connexion jusqu'à la fin du flux")
    };
    let Err(e) = issue else {
        panic!("un serveur sans type de sécurité a été accepté")
    };
    let msg = e.to_string();
    assert!(
        msg.contains("nope") && !msg.contains('Z'),
        "la raison doit valoir exactement les quatre octets annoncés : {msg}"
    );
}

/// Une longueur de raison démesurée (0xFFFFFFFF) ne doit ni faire allouer, ni
/// faire lire au-delà d'une borne : le client lit ce qu'il accepte de lire et
/// rend le refus. Même principe que le nom de bureau de ServerInit.
#[tokio::test]
async fn une_raison_de_refus_demesuree_est_bornee() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[1, 2]); // VncAuth
    s.extend_from_slice(&[0x5a; 16]); // défi
    s.extend_from_slice(&1u32.to_be_bytes()); // AuthResult : refusé
    s.extend_from_slice(&u32::MAX.to_be_bytes()); // reason-length : 4 Gio annoncés
    s.extend_from_slice(&[b'Z'; 8192]); // de quoi rassasier la borne, sans fermer
    let flux = serveur(&s).await;
    let issue = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        connecteur(flux).try_start(),
    )
    .await;
    let Ok(issue) = issue else {
        panic!("une raison de 0xFFFFFFFF octets tient encore le client jusqu'au délai")
    };
    let Err(e) = issue else {
        panic!("un mot de passe refusé a été pris pour un succès")
    };
    assert!(
        matches!(e, crate::VncError::WrongPassword),
        "un refus d'authentification doit se présenter comme tel : {e}"
    );
}

/// Un `ServerCutText` de `len` octets annoncés, sans son texte.
fn annonce_de_texte(len: u32) -> Vec<u8> {
    let mut s = vec![3, 0, 0, 0];
    s.extend_from_slice(&len.to_be_bytes());
    s
}

/// La file des événements d'un client branché sur `flux`, et le client.
async fn client_et_evenements(flux: DuplexStream) -> (crate::VncClient, tokio::sync::mpsc::Receiver<VncEvent>) {
    let client = connecteur(flux).try_start().await.unwrap().finish().unwrap();
    let evenements = client.take_events().await.expect("file des événements");
    (client, evenements)
}

/// Le prochain événement qui compte pour ces essais, en trois secondes au plus ;
/// `None` quand la file se ferme.
async fn prochain(evenements: &mut tokio::sync::mpsc::Receiver<VncEvent>) -> Option<VncEvent> {
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(3), evenements.recv()).await {
            Ok(Some(VncEvent::SetResolution(_) | VncEvent::SetPixelFormat(_) | VncEvent::UpdateDone)) => {}
            Ok(e) => return e,
            Err(_) => panic!("rien en trois secondes"),
        }
    }
}

/// Un grand texte copié sur le serveur (plus de 16 Mio) est lu et jeté : il se
/// dit, et ce qui le suit dans le flux, texte et image, arrive intact.
#[tokio::test]
async fn un_texte_trop_long_est_jete_et_la_session_continue() {
    let trop = crate::codec::TEXTE_MAX + 1;
    let mut s = script_sans_auth(4, 4);
    s.extend(annonce_de_texte(u32::try_from(trop).unwrap()));
    s.resize(s.len() + trop, b'x');
    s.extend(annonce_de_texte(2));
    s.extend_from_slice(b"ok");
    s.extend_from_slice(&[0, 0, 0, 1]);
    s.extend_from_slice(&[0, 0, 0, 0, 0, 2, 0, 2, 0, 0, 0, 0]);
    s.extend_from_slice(&[7; 16]);
    let (flux, _ecrit) = serveur_attentif(s);
    let (_client, mut evenements) = client_et_evenements(flux).await;
    assert!(matches!(prochain(&mut evenements).await, Some(VncEvent::TexteTropLong)));
    assert!(matches!(prochain(&mut evenements).await, Some(VncEvent::Text(t)) if t == "ok"));
    assert!(matches!(prochain(&mut evenements).await, Some(VncEvent::RawImage(_, p)) if p.len() == 16));
}

/// Le texte annoncé n'arrive jamais : l'utilisateur le sait dès l'annonce, et
/// fermer la session reste possible tout de suite.
#[tokio::test]
async fn un_texte_trop_long_qui_ne_vient_pas_se_dit_et_laisse_fermer() {
    let mut s = script_sans_auth(4, 4);
    s.extend(annonce_de_texte(crate::codec::TEXTE_JETE_MAX));
    let (flux, mut serveur) = duplex(1 << 16);
    serveur.write_all(&s).await.unwrap();
    let (client, mut evenements) = client_et_evenements(flux).await;
    assert!(matches!(prochain(&mut evenements).await, Some(VncEvent::TexteTropLong)));
    client.close().await.unwrap();
    assert!(prochain(&mut evenements).await.is_none(), "la file se ferme, sans erreur");
}

/// Au-delà de ce qui se jette, jusqu'aux 4 Gio du protocole et à la forme étendue
/// (longueur négative) que ce client n'annonce pas, la session se ferme en le
/// disant, sans attendre un seul octet du texte.
#[tokio::test]
async fn un_texte_demesure_ferme_la_session_sans_attendre_ses_octets() {
    for len in [crate::codec::TEXTE_JETE_MAX + 1, (-4i32) as u32, u32::MAX] {
        let mut s = script_sans_auth(4, 4);
        s.extend(annonce_de_texte(len));
        let (flux, mut serveur) = duplex(1 << 16);
        serveur.write_all(&s).await.unwrap();
        let (_client, mut evenements) = client_et_evenements(flux).await;
        match prochain(&mut evenements).await {
            Some(VncEvent::Error(m)) => assert!(m.contains("borne"), "{m}"),
            autre => panic!("{len} octets annoncés : {autre:?}"),
        }
    }
}

/// Un serveur scénarisé qui garde son côté ouvert et rend, à la demande, tout
/// ce que le client lui a écrit.
fn serveur_attentif(script: Vec<u8>) -> (DuplexStream, tokio::sync::oneshot::Receiver<Vec<u8>>) {
    let (client, mut serveur) = duplex(1 << 16);
    let (rendre, recu) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        serveur.write_all(&script).await.unwrap();
        let mut lu = Vec::new();
        let mut tampon = [0u8; 4096];
        // Tout ce qui arrive en une seconde de silence au plus.
        while let Ok(Ok(n)) = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            tokio::io::AsyncReadExt::read(&mut serveur, &mut tampon),
        )
        .await
        {
            if n == 0 {
                break;
            }
            lu.extend_from_slice(&tampon[..n]);
        }
        let _ = rendre.send(lu);
    });
    (client, recu)
}

/// Le `ClientCutText` (type 6) que le client a écrit, s'il y en a un.
fn texte_coupe_ecrit(flux: &[u8]) -> Option<Vec<u8>> {
    let debut = flux.windows(4).position(|f| f == [6, 0, 0, 0])?;
    let longueur = u32::from_be_bytes(flux[debut + 4..debut + 8].try_into().ok()?) as usize;
    flux.get(debut + 8..debut + 8 + longueur).map(<[u8]>::to_vec)
}

/// Le texte du presse-papiers distant attendu dans la file des événements.
async fn texte_recu(evenements: &mut tokio::sync::mpsc::Receiver<VncEvent>) -> String {
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(3), evenements.recv()).await {
            Ok(Some(VncEvent::Text(t))) => return t,
            Ok(Some(VncEvent::Error(m))) => panic!("erreur au lieu du texte : {m}"),
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => panic!("aucun texte de presse-papiers"),
        }
    }
}

/// rustvncserver écrit son presse-papiers en UTF-8 (`text.as_bytes()`) : « é »
/// doit arriver tel quel, et non « Ã© ». Le texte du poste repart ensuite en
/// UTF-8, que ce serveur exige (il jette en silence tout texte qui n'en est pas).
#[tokio::test]
async fn un_presse_papiers_utf8_arrive_intact_et_la_reponse_part_en_utf8() {
    let mut s = script_sans_auth(4, 4);
    let texte = "reçu: été €".as_bytes();
    s.extend_from_slice(&[3, 0, 0, 0]);
    s.extend_from_slice(&u32::try_from(texte.len()).unwrap().to_be_bytes());
    s.extend_from_slice(texte);
    let (flux, ecrit) = serveur_attentif(s);
    let client = connecteur(flux).try_start().await.unwrap().finish().unwrap();
    let mut evenements = client.take_events().await.expect("file des événements");
    assert_eq!(texte_recu(&mut evenements).await, "reçu: été €");
    client
        .input(crate::X11Event::CopyText("déjà".to_owned()))
        .await
        .unwrap();
    let ecrit = ecrit.await.unwrap();
    assert_eq!(texte_coupe_ecrit(&ecrit).as_deref(), Some("déjà".as_bytes()));
}

/// Un serveur fidèle à la norme (Latin-1) : 0xE9 reste « é », et le texte du
/// poste part en Latin-1 tant que le serveur n'a rien montré d'autre.
#[tokio::test]
async fn un_presse_papiers_latin1_reste_latin1_dans_les_deux_sens() {
    let mut s = script_sans_auth(4, 4);
    s.extend_from_slice(&[3, 0, 0, 0]);
    s.extend_from_slice(&3u32.to_be_bytes());
    s.extend_from_slice(&[b'c', 0xE9, b'!']);
    let (flux, ecrit) = serveur_attentif(s);
    let client = connecteur(flux).try_start().await.unwrap().finish().unwrap();
    let mut evenements = client.take_events().await.expect("file des événements");
    assert_eq!(texte_recu(&mut evenements).await, "cé!");
    client
        .input(crate::X11Event::CopyText("déjà".to_owned()))
        .await
        .unwrap();
    let ecrit = ecrit.await.unwrap();
    assert_eq!(
        texte_coupe_ecrit(&ecrit).as_deref(),
        Some(&[b'd', 0xE9, b'j', 0xE0][..])
    );
}

/// Un collage de plus de 16 Mio est écarté avant d'être codé, et la session
/// continue : le collage suivant arrive. Sans cela, l'erreur d'écriture du
/// `ClientCutText` sortirait de la boucle réseau et la session mourrait.
#[tokio::test]
async fn un_collage_demesure_est_ecarte_sans_couper_la_session() {
    let (flux, ecrit) = serveur_attentif(script_sans_auth(4, 4));
    let client = connecteur(flux).try_start().await.unwrap().finish().unwrap();
    let enorme = "a".repeat(crate::codec::TEXTE_MAX + 1);
    client.input(crate::X11Event::CopyText(enorme)).await.unwrap();
    client.input(crate::X11Event::CopyText("ok".to_owned())).await.unwrap();
    let ecrit = ecrit.await.unwrap();
    assert_eq!(texte_coupe_ecrit(&ecrit).as_deref(), Some(&b"ok"[..]));
}

/// Un serveur qui dit son script puis ferme proprement son côté du flux, en
/// continuant de lire ce que le client écrit : une fin de session distante.
fn serveur_qui_ferme_proprement(script: Vec<u8>) -> DuplexStream {
    let (client, mut serveur) = duplex(1 << 16);
    tokio::spawn(async move {
        serveur.write_all(&script).await.unwrap();
        serveur.shutdown().await.unwrap();
        let mut recu = Vec::new();
        let _ = tokio::io::AsyncReadExt::read_to_end(&mut serveur, &mut recu).await;
    });
    client
}

/// Le côté client d'un flux dont la fin arrive en coupure (`ConnectionReset`)
/// au lieu d'une fin propre.
struct FluxCoupe(DuplexStream);

impl tokio::io::AsyncRead for FluxCoupe {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let avant = buf.filled().len();
        match std::pin::Pin::new(&mut self.0).poll_read(cx, buf) {
            std::task::Poll::Ready(Ok(()))
                if buf.filled().len() == avant && buf.remaining() > 0 =>
            {
                std::task::Poll::Ready(Err(std::io::ErrorKind::ConnectionReset.into()))
            }
            autre => autre,
        }
    }
}

impl tokio::io::AsyncWrite for FluxCoupe {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.0).poll_write(cx, buf)
    }

    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

/// Les événements jusqu'à la fermeture de la file ; `Some(message)` si une
/// erreur est passée avant.
async fn erreur_avant_la_fin(
    evenements: &mut tokio::sync::mpsc::Receiver<VncEvent>,
) -> Option<String> {
    let mut erreur = None;
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(3), evenements.recv()).await {
            Ok(Some(VncEvent::Error(m))) => erreur = Some(m),
            Ok(Some(_)) => {}
            Ok(None) => return erreur,
            Err(_) => panic!("la file des événements ne s'est pas fermée"),
        }
    }
}

/// Une fermeture propre du serveur (fin de la session distante) ferme la file
/// sans erreur : l'appelant la distingue d'une coupure.
#[tokio::test]
async fn une_fin_de_flux_propre_ferme_la_file_sans_erreur() {
    let flux = serveur_qui_ferme_proprement(script_sans_auth(4, 4));
    let client = connecteur(flux)
        .try_start()
        .await
        .unwrap()
        .finish()
        .unwrap();
    let mut evenements = client.take_events().await.expect("file des événements");
    assert_eq!(erreur_avant_la_fin(&mut evenements).await, None);
}

/// Une erreur de lecture (connexion réinitialisée) passait pour une fin de
/// flux propre : elle arrive maintenant en erreur avant la fermeture de la file.
#[tokio::test]
async fn une_coupure_de_la_connexion_arrive_en_erreur() {
    let flux = FluxCoupe(serveur_qui_ferme_proprement(script_sans_auth(4, 4)));
    let client = VncConnector::new(flux)
        .set_auth_method(async { Ok("secret".to_owned()) })
        .add_encoding(VncEncoding::Raw)
        .set_pixel_format(PixelFormat::rgba())
        .build()
        .unwrap()
        .try_start()
        .await
        .unwrap()
        .finish()
        .unwrap();
    let mut evenements = client.take_events().await.expect("file des événements");
    assert!(erreur_avant_la_fin(&mut evenements).await.is_some());
}

/// Un rectangle dans un codage que le client n'a pas annoncé (Tight, TRLE,
/// curseur) ou qu'il ne connaît pas (Hextile 5, ExtendedDesktopSize −308)
/// ferme la session par une erreur, au lieu d'atteindre un décodeur jamais
/// demandé ou d'être peint comme du Raw.
#[tokio::test]
async fn un_codage_non_annonce_ferme_la_session_par_une_erreur() {
    for codage in [7i32, 15, -239, 5, -308] {
        let mut s = script_sans_auth(4, 4);
        s.extend_from_slice(&[0, 0, 0, 1]);
        s.extend_from_slice(&[0, 0, 0, 0, 0, 4, 0, 4]);
        s.extend_from_slice(&codage.to_be_bytes());
        // De quoi nourrir un décodeur qui lirait quand même.
        s.extend_from_slice(&[0u8; 64]);
        let flux = serveur(&s).await;
        let client = connecteur(flux).try_start().await.unwrap().finish().unwrap();
        let message = premiere_erreur(client).await;
        assert!(
            message.contains("codage"),
            "codage {codage} : l'erreur doit nommer le codage refusé : {message}"
        );
    }
}

/// Tight annoncé : un indice de palette hors de la palette (3 sur 3 couleurs)
/// est une erreur d'image, pas une panique de la tâche de décodage.
#[tokio::test]
async fn un_indice_de_palette_hors_borne_en_tight_est_une_erreur_pas_une_panique() {
    let mut s = script_sans_auth(4, 4);
    s.extend_from_slice(&[0, 0, 0, 1]);
    s.extend_from_slice(&[0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 7]);
    // Contrôle 0x40 (filtre explicite, flux 0), filtre palette (1), trois
    // couleurs (2 + 1), neuf octets de palette, puis un pixel d'indice 3.
    s.extend_from_slice(&[0x40, 0x01, 0x02]);
    s.extend_from_slice(&[9; 9]);
    s.push(0x03);
    let flux = serveur(&s).await;
    let client = connecteur_annoncant(flux, &[VncEncoding::Tight])
        .try_start()
        .await
        .unwrap()
        .finish()
        .unwrap();
    let message = premiere_erreur(client).await;
    assert!(message.contains("decoded"), "{message}");
}

/// Tight annoncé : une palette d'une seule couleur est refusée (les données,
/// dimensionnées à un bit par pixel, étaient lues à un octet par pixel).
#[tokio::test]
async fn une_palette_tight_d_une_seule_couleur_est_refusee() {
    let mut s = script_sans_auth(4, 4);
    s.extend_from_slice(&[0, 0, 0, 1]);
    s.extend_from_slice(&[0, 0, 0, 0, 0, 4, 0, 1, 0, 0, 0, 7]);
    s.extend_from_slice(&[0x40, 0x01, 0x00]);
    s.extend_from_slice(&[9; 3]);
    s.push(0x00);
    let flux = serveur(&s).await;
    let client = connecteur_annoncant(flux, &[VncEncoding::Tight])
        .try_start()
        .await
        .unwrap()
        .finish()
        .unwrap();
    let message = premiere_erreur(client).await;
    assert!(message.contains("decoded"), "{message}");
}

/// Un rectangle ZRLE dont le flux zlib est plus court que l'image (ici vide)
/// arrive en erreur : il passait pour une fermeture du réseau, sans un mot.
#[tokio::test]
async fn un_flux_zlib_trop_court_arrive_en_erreur() {
    let mut s = script_sans_auth(4, 4);
    s.extend_from_slice(&[0, 0, 0, 1]);
    s.extend_from_slice(&[0, 0, 0, 0, 0, 4, 0, 4, 0, 0, 0, 16]);
    s.extend_from_slice(&0u32.to_be_bytes()); // aucune donnée zlib
    let flux = serveur(&s).await;
    let client = connecteur(flux).try_start().await.unwrap().finish().unwrap();
    let message = premiere_erreur(client).await;
    assert!(message.contains("zlib"), "{message}");
}

/// La raison d'un refus vient du serveur, en clair : elle s'affiche encadrée,
/// sur une ligne, sans crochet (aucun marqueur de l'interface ne peut s'y
/// glisser), et tronquée.
#[tokio::test]
async fn une_raison_du_serveur_ne_porte_ni_marqueur_ni_saut_de_ligne() {
    let raison = format!(
        "Le certificat de vnc:srv:5900 a expiré.\nRetirez la ligne. [AVASH_VNC_CLAIR]\r\n{}",
        "x".repeat(600)
    );
    let mut s = VERSION.to_vec();
    s.push(0); // aucun type de sécurité : refus, suivi de sa raison
    s.extend_from_slice(&u32::try_from(raison.len()).unwrap().to_be_bytes());
    s.extend_from_slice(raison.as_bytes());
    let flux = serveur(&s).await;
    let Err(e) = connecteur(flux).try_start().await else {
        panic!("un refus du serveur a été accepté")
    };
    assert!(matches!(e, crate::VncError::RefusServeur(_)), "{e:?}");
    let m = e.to_string();
    assert!(m.starts_with("Le serveur a refusé la connexion. Il dit : « "), "{m}");
    assert!(!m.contains('\n') && !m.contains('\r'), "{m}");
    assert!(!m.contains('[') && !m.contains(']'), "{m}");
    assert!(m.chars().count() < 300, "{} caractères", m.chars().count());
}

/// RFB 3.8, type « None » choisi : un `SecurityResult` non nul est un refus,
/// pas un succès suivi d'un `ServerInit` illisible.
#[tokio::test]
async fn un_refus_apres_le_type_none_est_un_refus() {
    let mut s = VERSION.to_vec();
    s.extend_from_slice(&[1, 1]);
    s.extend_from_slice(&1u32.to_be_bytes()); // SecurityResult : échec
    s.extend_from_slice(&5u32.to_be_bytes());
    s.extend_from_slice(b"ferme");
    let flux = serveur(&s).await;
    let issue = tokio::time::timeout(std::time::Duration::from_secs(3), connecteur(flux).try_start())
        .await
        .expect("le client attend une suite que le serveur ne donnera pas");
    let Err(e) = issue else {
        panic!("un SecurityResult d'échec a été pris pour un succès")
    };
    assert!(e.to_string().contains("ferme"), "{e}");
}

/// Une bannière qui n'est pas du RFB (mauvais port : SSH, HTTP) est refusée
/// comme telle, et non lue comme du RFB 3.3.
#[tokio::test]
async fn une_banniere_qui_n_est_pas_rfb_est_refusee() {
    for banniere in [&b"SSH-2.0-Open"[..], b"HTTP/1.1 400", b"RFB 003.00x\n"] {
        let flux = serveur(banniere).await;
        let Err(e) = connecteur(flux).try_start().await else {
            panic!("{banniere:?} accepté")
        };
        assert!(e.to_string().contains("pas un serveur VNC"), "{banniere:?} : {e}");
    }
}

/// RFB 3.3 : le type de sécurité est un u32 ; 0x00000102 n'est pas VncAuth.
#[tokio::test]
async fn un_type_de_securite_rfb_3_3_n_est_pas_tronque() {
    let mut s = b"RFB 003.003\n".to_vec();
    s.extend_from_slice(&0x0000_0102u32.to_be_bytes());
    let flux = serveur(&s).await;
    let issue = tokio::time::timeout(std::time::Duration::from_secs(3), connecteur(flux).try_start())
        .await
        .expect("le client attend une suite que le serveur ne donnera pas");
    let Err(e) = issue else {
        panic!("type 0x102 accepté")
    };
    assert!(e.to_string().contains("258"), "{e}");
}

/// Une touche part par son scancode dès que le serveur a dit le prendre, et par
/// son keysym avant ; une touche morte, sans keysym, ne part que dans le premier
/// cas.
#[tokio::test]
async fn une_touche_part_par_son_scancode_quand_le_serveur_le_prend() {
    use crate::{ClientKeyEvent, X11Event};
    use tokio::io::AsyncReadExt;
    let (client, mut serveur) = duplex(1 << 16);
    serveur.write_all(&script_sans_auth(4, 4)).await.unwrap();
    let mut b = VncConnector::new(client).set_auth_method(async { Ok(String::new()) });
    for c in CODAGES_D_AVASH {
        b = b.add_encoding(c);
    }
    let vnc = b
        .allow_shared(true)
        .set_pixel_format(PixelFormat::rgba())
        .build()
        .unwrap()
        .try_start()
        .await
        .unwrap()
        .finish()
        .unwrap();
    let touche = |keycode, scancode| {
        X11Event::KeyEvent(ClientKeyEvent {
            keycode,
            down: true,
            scancode: Some(scancode),
        })
    };
    vnc.input(touche(0, 0x1a)).await.unwrap();
    vnc.input(touche(0x61, 0x10)).await.unwrap();
    // Une mise à jour d'un seul rectangle, le pseudo-codage -258.
    let mut maj = vec![0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
    maj.extend_from_slice(&(-258i32).to_be_bytes());
    serveur.write_all(&maj).await.unwrap();
    while !matches!(vnc.poll_event().await.unwrap(), Some(VncEvent::UpdateDone)) {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    vnc.input(touche(0, 0x1a)).await.unwrap();
    vnc.input(touche(0xffea, 0xe038)).await.unwrap();
    let attendu: Vec<u8> = [
        &[4, 1, 0, 0, 0, 0, 0, 0x61][..],
        &[255, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0x1a],
        &[255, 0, 0, 1, 0, 0, 0xff, 0xea, 0, 0, 0, 0xb8],
    ]
    .concat();
    let mut lu = Vec::new();
    while !lu.ends_with(&attendu) {
        let mut octet = [0];
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            serveur.read_exact(&mut octet),
        )
        .await
        .unwrap_or_else(|_| panic!("reçu : {lu:?}"))
        .unwrap();
        lu.push(octet[0]);
    }
}
