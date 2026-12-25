//! Session VNC (RFB 3.8) : même poste local et même protocole avec l'interface
//! que le RDP, un autre dialogue avec le serveur.
//!
//! Le client `vnc-rs` (copie portée dans `vendor/`) mène la poignée de main,
//! l'authentification VNC classique et le décodage (ZRLE, CopyRect, Raw) ; ce
//! module tient l'image, la zone sale et le cadencement sur accusé de
//! réception, exactement comme `session.rs` pour le RDP. Deux différences
//! visibles de l'interface : le clavier voyage en keysyms X11 (message [14],
//! le caractère tapé plutôt que la touche physique, ce que RFB attend), et le
//! redimensionnement à la demande n'existe pas (le serveur décide de sa
//! taille ; l'interface adapte le canvas).
//!
//! Le RFB classique ne chiffre rien et ne présente rien à vérifier : hors de
//! la boucle locale (le bout d'un tunnel SSH), il est refusé sans l'accord de
//! l'utilisateur (`--vnc-clair`), avant que rien ne parte qui dépende du mot
//! de passe, et la session ouverte ainsi s'annonce à l'interface (`[26]`) ;
//! voir `clair_admis`.
//!
//! Dès qu'une session VeNCrypt a réussi sur un serveur, sa clé publique est
//! épinglée (`vnc:<hôte>:<port>`, voir `vnc_tls`) : les connexions suivantes
//! exigent alors TLS et refusent toute rétrogradation vers le RFB en clair
//! (modèle HSTS), accord ou non, sinon un interposeur retirant VeNCrypt de la
//! liste (échangée en clair) ferait fuiter la réponse DES puis la session
//! entière. Il n'y a donc « aucune empreinte à épingler » que tant qu'aucune
//! session VeNCrypt n'a eu lieu.

use crate::acces_local::{etablir_poste, Poste};
use crate::args::{taille_sure, Args};
use crate::trames::{
    ajouter_rect, nouvelle_taille, TamponTrames, COPIE_TROP_LONGUE, FIN_VOLONTAIRE, VNC_CLAIR,
};
use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use ironrdp::graphics::image_processing::PixelFormat;
use ironrdp::pdu::geometry::InclusiveRectangle;
use ironrdp::session::image::DecodedImage;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use vnc::{ClientKeyEvent, ClientMouseEvent, Rect, VncConnector, VncEncoding, VncEvent, X11Event};

/// Filet anti-gel, comme en RDP : un accusé perdu ne fige pas l'affichage.
const ACK_TIMEOUT: Duration = Duration::from_millis(250);
/// Une connexion (TCP, poignée de main, authentification) doit aboutir ou dire
/// pourquoi ; un serveur muet ne laisse pas un onglet figé.
const DELAI_CONNEXION: Duration = Duration::from_secs(25);

/// Marqueur du refus d'une session en clair : l'application y reconnaît la
/// question à poser (`vnc_clair::MARQUEUR` côté natif).
pub const MARQUEUR_CLAIR: &str = "[AVASH_VNC_CLAIR]";

/// Ligne de la sortie standard qui dit au parent : session ouverte en clair,
/// hors boucle locale. Doit rester identique à celle que l'application attend
/// (`vnc_clair::SESSION_OUVERTE`).
pub const LIGNE_SESSION_CLAIR: &str = "VNC_CLAIR";

/// L'adresse réellement jointe est-elle la boucle locale ? `127.0.0.0/8`,
/// `::1`, et leur forme IPv4 projetée en IPv6. Le nom donné n'entre pas en
/// compte : `localhost` vaut par ce qu'il a résolu, et un nom qui se dit local
/// sans l'être ne gagne rien.
pub(crate) fn boucle_locale(pair: IpAddr) -> bool {
    pair.to_canonical().is_loopback()
}

/// Une session sans chiffrement est-elle admise vers ce pair ? Sur la boucle
/// locale, oui : c'est le bout d'un tunnel SSH, la voie recommandée, et rien
/// n'y circule sur un réseau. Ailleurs, seulement avec l'accord de
/// l'utilisateur.
pub(crate) fn clair_admis(accord: bool, pair_local: bool) -> bool {
    accord || pair_local
}

/// Ce que l'interface envoie sur le canal local, une fois décodé.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Entree {
    Souris {
        x: u16,
        y: u16,
    },
    /// `bouton` est celui du DOM : 0 gauche, 1 milieu, 2 droit.
    Bouton {
        bouton: u8,
        enfonce: bool,
        x: u16,
        y: u16,
    },
    Molette {
        delta: i16,
    },
    Touche {
        keysym: u32,
        enfonce: bool,
        /// La touche physique, si l'interface la connaît.
        scancode: Option<u16>,
    },
}

/// Décode un message d'entrée de l'interface. Les messages qui ne concernent
/// pas le serveur (verrous, redimensionnement) et les messages malformés
/// donnent `None` : un client authentifié reste un client, et un bogue
/// d'interface ne doit pas faire tomber une session.
pub(crate) fn entree(b: &[u8]) -> Option<Entree> {
    let u16le = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    match b.first().copied() {
        Some(1) if b.len() >= 5 => Some(Entree::Souris {
            x: u16le(1),
            y: u16le(3),
        }),
        Some(2) if b.len() >= 7 => Some(Entree::Bouton {
            bouton: b[1],
            enfonce: b[2] != 0,
            x: u16le(3),
            y: u16le(5),
        }),
        Some(3) if b.len() >= 3 => Some(Entree::Molette {
            delta: i16::from_le_bytes([b[1], b[2]]),
        }),
        Some(14) if b.len() >= 6 => Some(Entree::Touche {
            keysym: u32::from_le_bytes([b[1], b[2], b[3], b[4]]),
            enfonce: b[5] != 0,
            scancode: (b.len() >= 8).then(|| u16le(6)).filter(|s| *s != 0),
        }),
        _ => None,
    }
}

/// L'état du pointeur tel que RFB le veut : une position et un masque de
/// boutons envoyés ensemble à chaque événement. Bits : 1 gauche, 2 milieu,
/// 4 droit, 8 molette vers le haut, 16 molette vers le bas.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pointeur {
    x: u16,
    y: u16,
    boutons: u8,
}

impl Pointeur {
    /// Les événements RFB à émettre pour une entrée de l'interface. Une
    /// entrée clavier n'en produit aucun ; un cran de molette en produit deux
    /// (appui puis relâchement du bouton virtuel), à la dernière position.
    pub(crate) fn appliquer(&mut self, e: &Entree) -> Vec<ClientMouseEvent> {
        match *e {
            Entree::Souris { x, y } => {
                self.x = x;
                self.y = y;
                vec![self.etat()]
            }
            Entree::Bouton {
                bouton,
                enfonce,
                x,
                y,
            } => {
                self.x = x;
                self.y = y;
                let bit = match bouton {
                    0 => 1,
                    1 => 2,
                    2 => 4,
                    _ => return vec![self.etat()],
                };
                if enfonce {
                    self.boutons |= bit;
                } else {
                    self.boutons &= !bit;
                }
                vec![self.etat()]
            }
            Entree::Molette { delta: 0 } => Vec::new(),
            Entree::Molette { delta } => {
                let bit = if delta > 0 { 8 } else { 16 };
                let mut appui = self.etat();
                appui.bottons |= bit;
                vec![appui, self.etat()]
            }
            Entree::Touche { .. } => Vec::new(),
        }
    }

    fn etat(&self) -> ClientMouseEvent {
        ClientMouseEvent {
            position_x: self.x,
            position_y: self.y,
            bottons: self.boutons,
        }
    }
}

/// Ce que les CopyRect d'une mise à jour ont déjà fait copier, en pixels. Seize
/// octets en demandent un plein cadre, 65 535 fois par mise à jour.
#[derive(Default)]
struct Copies(usize);

impl Copies {
    /// Au plus seize fois l'aire de l'écran par mise à jour : aucun défilement
    /// n'en approche.
    const PAR_AIRE: usize = 16;

    fn compter(&mut self, image: &DecodedImage, r: Rect) -> anyhow::Result<()> {
        self.0 = self
            .0
            .saturating_add(usize::from(r.width) * usize::from(r.height));
        let ecran = usize::from(image.width()) * usize::from(image.height());
        anyhow::ensure!(
            self.0 <= ecran.saturating_mul(Self::PAR_AIRE),
            "le serveur demande un travail de copie démesuré"
        );
        Ok(())
    }
}

/// Copie un rectangle de l'image vers un autre (codage CopyRect). Un
/// rectangle qui déborde est ignoré : le serveur est une entrée non fiable, et
/// une copie partielle vaudrait moins qu'aucune.
pub(crate) fn copier(image: &mut DecodedImage, dst: Rect, src: Rect) -> bool {
    let (l, h) = (usize::from(image.width()), usize::from(image.height()));
    let (w, ht) = (usize::from(dst.width), usize::from(dst.height));
    let dans = |r: Rect| usize::from(r.x) + w <= l && usize::from(r.y) + ht <= h;
    if w == 0 || ht == 0 || !dans(src) || !dans(dst) {
        return false;
    }
    let mut pixels = Vec::with_capacity(w * ht * 4);
    let data = image.data();
    for y in 0..ht {
        let debut = ((usize::from(src.y) + y) * l + usize::from(src.x)) * 4;
        pixels.extend_from_slice(&data[debut..debut + w * 4]);
    }
    image.peindre_rgba(dst.x, dst.y, dst.width, dst.height, &pixels);
    true
}

/// Rectangle inclusif d'IronRDP pour un rectangle RFB.
fn inclusif(r: Rect) -> InclusiveRectangle {
    InclusiveRectangle {
        left: r.x,
        top: r.y,
        right: r.x.saturating_add(r.width).saturating_sub(1),
        bottom: r.y.saturating_add(r.height).saturating_sub(1),
    }
}

/// Un message d'erreur pour l'utilisateur : le mot de passe refusé se dit tel
/// quel, le reste porte la raison du client.
fn message(e: vnc::VncError) -> anyhow::Error {
    match e {
        vnc::VncError::WrongPassword => anyhow::anyhow!("Mot de passe VNC refusé."),
        vnc::VncError::NoPassword => {
            anyhow::anyhow!("Le serveur VNC demande un mot de passe, et aucun n'a été donné.")
        }
        vnc::VncError::ClairRefuse => anyhow::anyhow!(
            "{MARQUEUR_CLAIR} Ce serveur VNC n'offre pas de chiffrement (pas de VeNCrypt avec \
             certificat) : ni l'image, ni les frappes, ni le presse-papiers ne seraient chiffrés, \
             et le mot de passe ne serait protégé que par un DES faible. Avash ne s'y connecte \
             pas sans accord. Voie recommandée : un tunnel SSH, puis une connexion à 127.0.0.1."
        ),
        vnc::VncError::VeNCryptSansX509 { .. } => anyhow::anyhow!(
            "Le serveur ne propose sous VeNCrypt que du TLS anonyme (sans certificat), que ce \
             client ne parle pas. Autorisez VeNCrypt avec certificat (X.509) ou \
             l'authentification VNC classique, ou passez par un tunnel SSH."
        ),
        vnc::VncError::General(m) if m.contains("has not been implemented") => anyhow::anyhow!(
            "Le serveur n'accepte que des authentifications que ce client ne parle pas \
             (TLS anonyme, RSA-AES). Autorisez VeNCrypt avec certificat (X.509) ou \
             l'authentification VNC classique, ou passez par un tunnel SSH."
        ),
        // Le serveur n'annonce que des types de sécurité hors de ce que le
        // client parle (ARD macOS, MS-Logon UltraVNC, RealVNC…) : on nomme ce
        // qui est accepté.
        vnc::VncError::General(m) if m.contains("types de sécurité inconnus") => anyhow::anyhow!(
            "{m}. Ce client accepte : sans authentification, l'authentification VNC classique, \
             ou VeNCrypt avec certificat (X.509)."
        ),
        // Le serveur a choisi (RFB 3.3) ou n'offre qu'un type de sécurité que
        // ce client ne parle pas : phrase française plutôt que le « Unknown VNC
        // security type » de la bibliothèque.
        vnc::VncError::InvalidSecurityTyep(t) => anyhow::anyhow!(
            "Le serveur impose un type de sécurité VNC que ce client ne parle pas ({t}). \
             Types acceptés : sans authentification, authentification VNC classique, \
             ou VeNCrypt avec certificat (X.509)."
        ),
        // Nos propres messages (VeNCrypt, certificat épinglé) : tels quels,
        // sans le « VNC Error with message » que la bibliothèque colle devant.
        vnc::VncError::General(m) => anyhow::anyhow!("{m}"),
        autre => anyhow::anyhow!("{autre}"),
    }
}

/// Le message `[8]` d'un texte copié par le serveur VNC, ou `None` si le
/// partage est coupé. Un texte qui dépasse le plafond de l'interface (le même
/// qu'en RDP : au-delà, la webview gèle) devient `[27]`, que l'interface dit.
fn message_texte_distant(texte: &str, partage: bool) -> Option<Vec<u8>> {
    if !partage {
        return None;
    }
    if texte.len() > crate::presse_papiers::TEXTE_VERS_INTERFACE_MAX {
        eprintln!(
            "vnc : texte du presse-papiers distant ignoré ({} octets, plus que le plafond de {})",
            texte.len(),
            crate::presse_papiers::TEXTE_VERS_INTERFACE_MAX
        );
        return message_copie_trop_longue(partage);
    }
    let mut m = Vec::with_capacity(1 + texte.len());
    m.push(8u8);
    m.extend_from_slice(texte.as_bytes());
    Some(m)
}

/// Le message `[27]` d'une copie trop longue, relayée ou jetée par le client VNC
/// avant même d'arriver ici, ou `None` si le partage est coupé.
fn message_copie_trop_longue(partage: bool) -> Option<Vec<u8>> {
    partage.then(|| vec![COPIE_TROP_LONGUE])
}

/// Le plus long texte que le poste peut coller dans un bureau VNC : la borne
/// du client porté (`vnc-rs`, 16 Mio), que l'interface vérifie aussi pour le
/// dire à l'utilisateur.
pub(crate) const TEXTE_VERS_SERVEUR_MAX: usize = 16 << 20;

/// Ce que le presse-papiers du poste doit envoyer au serveur VNC pour un message
/// de l'interface. RFB n'a pas de phase de demande : un `ClientCutText` part
/// aussitôt sur le fil, souvent en clair. L'annonce `[8]` ne fait donc que
/// mémoriser le texte ; il ne part qu'au collage explicite `[22]`, partage actif.
fn presse_papiers_vers_serveur(
    memoire: &mut Option<String>,
    b: &[u8],
    partage: bool,
) -> Option<String> {
    match b.first().copied() {
        // [8] ANNONCE : mémoriser sans rien envoyer.
        Some(8) => {
            if let Ok(t) = std::str::from_utf8(&b[1..]) {
                // RFB (7.5.6) ne veut que des LF.
                *memoire = Some(t.replace("\r\n", "\n"));
            }
            None
        }
        // [22] COLLER : le seul moment où le presse-papiers du poste part.
        // Au-delà de la borne du client porté, qui fermerait la session, le
        // collage est écarté et dit dans le journal.
        Some(22) if partage => match memoire.as_deref() {
            Some(t) if t.len() > TEXTE_VERS_SERVEUR_MAX => {
                eprintln!(
                    "vnc : collage écarté ({} octets, plus que le plafond de {})",
                    t.len(),
                    TEXTE_VERS_SERVEUR_MAX
                );
                None
            }
            _ => memoire.clone(),
        },
        _ => None,
    }
}

/// La connexion TCP au serveur, bornée dans le temps.
async fn ouvrir_tcp(args: &Args) -> Result<TcpStream> {
    let tcp = tokio::time::timeout(
        DELAI_CONNEXION,
        TcpStream::connect((args.host.as_str(), args.port)),
    )
    .await
    .map_err(|_| {
        anyhow::anyhow!(
            "Le serveur n'a pas répondu en {} s.",
            DELAI_CONNEXION.as_secs()
        )
    })?
    .with_context(|| format!("connexion à {}:{}", args.host, args.port))?;
    tcp.set_nodelay(true).ok();
    // Les mêmes sondes de vie que la socket du bureau RDP : sans elles, un
    // lien mort (Wi-Fi ou VPN tombé) laisserait l'image figée sans erreur, et
    // les entrées attendraient l'abandon TCP du système (un quart d'heure).
    if let Err(e) = crate::connexion::sondes_de_vie(&tcp) {
        eprintln!("sondes TCP non posées : {e}");
    }
    Ok(tcp)
}

/// Faut-il retenter sans VeNCrypt ? Oui quand le serveur n'y propose que du
/// TLS anonyme, qu'il offrait aussi un type RFB classique, et qu'aucune
/// session TLS ne l'a épinglé : c'est le serveur que l'on joindrait en clair
/// s'il n'annonçait pas VeNCrypt, et la seconde connexion reste soumise à
/// `clair_admis`. Un serveur épinglé n'est jamais rétrogradé.
fn repli_en_clair(e: &vnc::VncError, exige_tls: bool) -> bool {
    !exige_tls && matches!(e, vnc::VncError::VeNCryptSansX509 { clair_offert: true })
}

/// Ce qui juge l'adresse jointe : `boucle_locale` hors des tests, qui n'ont
/// que la boucle locale pour y poser un faux serveur.
type JugePair = fn(IpAddr) -> bool;

/// Une session VNC établie, et ce que sa poignée de main a constaté.
pub(crate) struct Etablie {
    pub(crate) client: vnc::VncClient,
    /// La session n'est pas chiffrée et sort de la boucle locale : elle n'a pu
    /// s'ouvrir que sous l'accord, et l'interface doit le montrer.
    pub(crate) clair_hors_boucle: bool,
}

/// La poignée de main RFB sur une connexion neuve. `avec_tls` pose le monteur
/// VeNCrypt ; sans lui, le client ne choisit que les types RFB classiques.
///
/// Le clair n'est admis que selon `clair_admis`, jugé sur l'adresse du pair de
/// CETTE connexion : le client refuse sinon avant de choisir un type de
/// sécurité (`VncError::ClairRefuse`).
async fn poignee_de_main(
    args: &Args,
    avec_tls: bool,
    exige_tls: bool,
    pair_local: JugePair,
) -> Result<std::result::Result<Etablie, vnc::VncError>> {
    let tcp = ouvrir_tcp(args).await?;
    let local = pair_local(tcp.peer_addr().context("adresse du serveur joint")?.ip());
    let admis = clair_admis(args.vnc_clair, local);
    let pass = args.pass.clone();
    let cle_tls = crate::vnc_tls::cle_vnc(&args.host, args.port);
    let chiffree = Arc::new(AtomicBool::new(false));
    let mut connecteur = VncConnector::new(crate::vnc_tls::MaybeTls::Clair(tcp));
    if avec_tls {
        // VeNCrypt : si le serveur l'offre, le flux passe sous TLS et le
        // certificat est épinglé (vnc_tls) ; sinon, l'authentification VNC
        // classique, en clair, si elle est admise.
        let monteur = crate::vnc_tls::monteur(&args.host, args.port);
        let temoin = chiffree.clone();
        connecteur = connecteur.set_tls_upgrader(Box::new(move |flux| {
            Box::pin(async move {
                let monte = monteur(flux).await?;
                temoin.store(true, Ordering::Relaxed);
                Ok(monte)
            })
        }));
    }
    let issue = tokio::time::timeout(DELAI_CONNEXION, async move {
        connecteur
            .exiger_tls(exige_tls.then_some(cle_tls))
            .refuser_clair(!admis)
            .set_auth_method(async move { Ok(pass.to_string()) })
            // L'ordre est une préférence annoncée au serveur : ZRLE d'abord
            // (sans perte, compact), CopyRect pour les déplacements, Raw parce
            // que le protocole l'exige, et la taille de bureau pour suivre un
            // serveur qui change de résolution.
            .add_encoding(VncEncoding::Zrle)
            .add_encoding(VncEncoding::CopyRect)
            .add_encoding(VncEncoding::Raw)
            .add_encoding(VncEncoding::DesktopSizePseudo)
            // QEMU et libvirt : la touche physique, que l'invité traduit selon
            // sa disposition. Par le keysym, un « a » AZERTY y devient « q ».
            .add_encoding(VncEncoding::TouchesQemuPseudo)
            .allow_shared(true)
            // Les pixels arrivent [r, g, b, x] : le format de l'image, à
            // l'alpha près.
            .set_pixel_format(vnc::PixelFormat::rgba())
            .build()?
            .try_start()
            .await?
            .finish()
    })
    .await
    .map_err(|_| {
        anyhow::anyhow!(
            "La poignée de main VNC n'a pas abouti en {} s.",
            DELAI_CONNEXION.as_secs()
        )
    })?;
    Ok(issue.map(|client| Etablie {
        client,
        // Dit d'après le transport réellement monté, pas d'après l'accord
        // reçu : un serveur joint sous VeNCrypt ne porte pas la marque.
        clair_hors_boucle: !chiffree.load(Ordering::Relaxed) && !local,
    }))
}

/// Une entrée ou une demande d'image pour le serveur. Quand le moteur du
/// client s'est déjà arrêté (le serveur vient de fermer), l'envoi n'a plus de
/// destinataire : ce n'est pas une erreur de session. Le verdict vient par la
/// file des événements, fin propre ou `VncEvent::Error` ; le rendre ici ferait
/// passer une fermeture propre pour une panne dès qu'une frappe la croise.
async fn envoyer(client: &vnc::VncClient, evenement: X11Event) -> Result<()> {
    match client.input(evenement).await {
        Err(vnc::VncError::ClientNotRunning) => Ok(()),
        Err(vnc::VncError::General(m)) if m == "Channel closed" => Ok(()),
        issue => issue.map_err(message),
    }
}

/// VeNCrypt d'abord ; sur un serveur qui n'y propose que du TLS anonyme, une
/// seconde connexion sans VeNCrypt quand `repli_en_clair` l'admet. Le
/// protocole ne revient pas sur le choix de VeNCrypt : le repli passe par une
/// connexion neuve.
async fn connecter(
    args: &Args,
    exige_tls: bool,
    pair_local: JugePair,
) -> Result<std::result::Result<Etablie, vnc::VncError>> {
    match poignee_de_main(args, true, exige_tls, pair_local).await? {
        Err(e) if repli_en_clair(&e, exige_tls) => {
            poignee_de_main(args, false, false, pair_local).await
        }
        issue => Ok(issue),
    }
}

fn annoncer_session_en_clair(sortie: &mut impl std::io::Write) {
    // Un parent qui ne lit plus ne doit pas faire tomber la session.
    let _ = writeln!(sortie, "{LIGNE_SESSION_CLAIR}");
    let _ = sortie.flush();
}

/// Ce qui suit le `[1] CONNECTED` d'une session : la trame `[26]` quand elle
/// est en clair hors de la boucle locale, rien sinon.
fn trame_de_marque(clair_hors_boucle: bool) -> Option<Vec<u8>> {
    clair_hors_boucle.then(|| vec![VNC_CLAIR])
}

/// Modèle HSTS : si une session VeNCrypt a déjà épinglé ce serveur (une ligne
/// `vnc:<hôte>:<port>` existe), on exige TLS et l'on refuse toute
/// rétrogradation en RFB clair : un interposeur ne peut pas contourner
/// l'épinglage en retirant VeNCrypt de la liste.
///
/// Fichier de confiance illisible : on refuse plutôt que de croire à l'absence
/// d'épinglage (qui rétrograderait vers du RFB clair). Voir `empreinte_memorisee`.
pub(crate) fn exige_tls_pour(args: &Args) -> Result<bool> {
    let cle_tls = crate::vnc_tls::cle_vnc(&args.host, args.port);
    Ok(crate::empreintes::empreinte_memorisee(&cle_tls)
        .context("fichier de confiance illisible, connexion refusée")?
        .is_some())
}

pub async fn executer(args: &Args) -> Result<()> {
    let exige_tls = exige_tls_pour(args)?;
    let Etablie {
        client,
        clair_hors_boucle,
    } = connecter(args, exige_tls, boucle_locale)
        .await?
        .map_err(message)?;
    let mut evenements = client
        .take_events()
        .await
        .context("file des événements du client VNC")?;

    // Le premier événement est la taille du cadre, envoyée à l'entrée.
    let (w, h) = loop {
        match evenements.recv().await {
            Some(VncEvent::SetResolution(s)) => break taille_sure(s.width, s.height)?,
            Some(VncEvent::Error(m)) => anyhow::bail!("{m}"),
            Some(_) => {}
            None => anyhow::bail!("Le serveur a fermé la connexion avant d'annoncer son cadre."),
        }
    };
    eprintln!("connecté (VNC) : {w}x{h}");
    let mut image = DecodedImage::new(PixelFormat::RgbA32, w, h);

    let mut poste: Option<Poste> = None;
    let Poste { sink, stream, .. } = etablir_poste(&mut poste).await?;
    let mut hello = vec![1u8];
    hello.extend_from_slice(&w.to_le_bytes());
    hello.extend_from_slice(&h.to_le_bytes());
    sink.send(Message::Binary(hello.into())).await?;
    // VNC EN CLAIR [26] : l'interface en marque l'onglet tant que la session
    // vit. Et au parent, sur la sortie standard : c'est sur cette ligne, la
    // session réellement ouverte en clair, qu'il inscrit un accord « toujours
    // pour ce bureau » dans la fiche.
    if let Some(marque) = trame_de_marque(clair_hors_boucle) {
        sink.send(Message::Binary(marque.into())).await?;
        annoncer_session_en_clair(&mut std::io::stdout());
    }

    let mut pointeur = Pointeur::default();
    // Voir `TamponTrames`.
    let mut tampon = TamponTrames::default();
    // Coupé dès le lancement si l'utilisateur l'a coupé, comme en RDP ; `[12]`
    // le change ensuite.
    let mut partage_clip = !args.sans_presse_papiers;
    // Le presse-papiers du poste mémorisé : l'annonce [8] le remplit, le collage
    // explicite [22] le pousse au serveur (voir presse_papiers_vers_serveur).
    let mut memoire_clip: Option<String> = None;
    let mut dirty: Vec<InclusiveRectangle> = Vec::new();
    let mut copies = Copies::default();
    let mut awaiting_ack = false;
    let mut en_pause = false;
    let mut last_send = Instant::now();
    let (mut stat_frames, mut stat_bytes): (u32, u64) = (0, 0);
    let mut lat_ms: f32 = 0.0;
    let mut stat_window = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Le serveur n'envoie que ce qu'on lui demande : après chaque lot d'images
    // on redemande la suite (incrémental), sauf en pause.
    let mut demande_en_vol = true;

    #[allow(clippy::items_after_statements)]
    macro_rules! flush_dirty {
        () => {
            if !awaiting_ack && !en_pause && !dirty.is_empty() {
                let msg = tampon.frames(&image, &dirty);
                dirty.clear();
                stat_bytes += msg.len() as u64;
                stat_frames += 1;
                sink.send(Message::Binary(msg))
                    .await
                    .context("envoi frame")?;
                awaiting_ack = true;
                last_send = Instant::now();
            }
        };
    }
    #[allow(clippy::items_after_statements)]
    macro_rules! demander_la_suite {
        () => {
            if !en_pause && !demande_en_vol {
                envoyer(&client, X11Event::Refresh).await?;
                demande_en_vol = true;
            }
        };
    }

    loop {
        tokio::select! {
            biased;
            msg = stream.next() => {
                match msg {
                    Some(Ok(Message::Binary(b))) if b.first() == Some(&6) => {
                        let rtt = last_send.elapsed().as_secs_f32() * 1000.0;
                        lat_ms = if lat_ms == 0.0 { rtt } else { lat_ms.mul_add(0.8, rtt * 0.2) };
                        awaiting_ack = false;
                        flush_dirty!();
                    }
                    Some(Ok(Message::Binary(b))) if b.first() == Some(&9) => {
                        // REFRESH : l'onglet revient au premier plan, son canvas
                        // peut être vide ; on renvoie l'image entière, puis on
                        // redemande au serveur ce qui a changé pendant la pause.
                        let full = InclusiveRectangle {
                            left: 0,
                            top: 0,
                            right: image.width().saturating_sub(1),
                            bottom: image.height().saturating_sub(1),
                        };
                        let msg = tampon.frame(&image, &full);
                        stat_bytes += msg.len() as u64;
                        stat_frames += 1;
                        sink.send(Message::Binary(msg)).await.context("envoi refresh")?;
                        awaiting_ack = true;
                        last_send = Instant::now();
                        dirty.clear();
                        en_pause = false;
                        demander_la_suite!();
                    }
                    Some(Ok(Message::Binary(b))) if b.first() == Some(&11) && b.len() >= 2 => {
                        en_pause = b[1] != 0;
                        if !en_pause {
                            flush_dirty!();
                            demander_la_suite!();
                        }
                    }
                    Some(Ok(Message::Binary(b))) if b.first() == Some(&12) && b.len() >= 2 => {
                        partage_clip = b[1] != 0;
                    }
                    Some(Ok(Message::Binary(b))) if b.first() == Some(&8) || b.first() == Some(&22) => {
                        if let Some(texte) = presse_papiers_vers_serveur(&mut memoire_clip, &b, partage_clip) {
                            envoyer(&client, X11Event::CopyText(texte)).await?;
                        }
                    }
                    Some(Ok(Message::Binary(b))) => {
                        // [5] RESIZE et [10] LOCKS n'ont pas d'équivalent RFB :
                        // le serveur décide de sa taille, et les verrous sont
                        // des touches comme les autres.
                        if let Some(e) = entree(&b) {
                            if let Entree::Touche { keysym, enfonce, scancode } = e {
                                envoyer(&client, X11Event::KeyEvent(ClientKeyEvent { keycode: keysym, down: enfonce, scancode }))
                                    .await?;
                            } else {
                                for ev in pointeur.appliquer(&e) {
                                    envoyer(&client, X11Event::PointerEvent(ev)).await?;
                                }
                            }
                        }
                    }
                    Some(Err(e)) => {
                        eprintln!("canal local rompu : {e}");
                        break;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                }
            }
            ev = evenements.recv() => {
                let Some(premier) = ev else {
                    // La file se ferme sur une fin de flux propre : la session
                    // distante a pris fin (fermeture de session, arrêt du
                    // serveur VNC). Une erreur de lecture arrive, elle, en
                    // `VncEvent::Error`.
                    eprintln!("Le serveur a fermé la session.");
                    sink.send(Message::Binary(vec![FIN_VOLONTAIRE].into())).await.ok();
                    break;
                };
                // Tout ce qui attend déjà part dans la même trame.
                let mut lot = vec![premier];
                while let Ok(e) = evenements.try_recv() {
                    lot.push(e);
                }
                let mut image_recue = false;
                let mut fin_de_maj = false;
                for e in lot {
                    match e {
                        VncEvent::SetResolution(s) => {
                            let (nl, nh) = taille_sure(s.width, s.height)?;
                            client.set_screen(nl, nh).await;
                            if nouvelle_taille(&mut image, &mut dirty, nl, nh) {
                                // Un accusé laissé en suspens gèlerait la reprise.
                                awaiting_ack = false;
                                let mut msg = vec![1u8];
                                msg.extend_from_slice(&nl.to_le_bytes());
                                msg.extend_from_slice(&nh.to_le_bytes());
                                sink.send(Message::Binary(msg.into())).await.context("annonce taille")?;
                            }
                        }
                        VncEvent::RawImage(rect, mut pixels) => {
                            // Un rectangle vide (largeur ou hauteur nulle, que
                            // certains serveurs émettent à la marge) ne peint
                            // rien et, en x>0/y>0, donnerait une zone sale
                            // dégénérée (right < left) : on l'écarte comme le
                            // fait déjà `copier`.
                            if rect.width == 0 || rect.height == 0 {
                                continue;
                            }
                            // Le quatrième octet est du remplissage côté
                            // serveur (souvent 0) : l'interface peint en RGBA,
                            // un alpha nul ferait un trou.
                            for px in pixels.as_chunks_mut::<4>().0 {
                                px[3] = 255;
                            }
                            image.peindre_rgba(rect.x, rect.y, rect.width, rect.height, &pixels);
                            ajouter_rect(&mut dirty, &inclusif(rect));
                            image_recue = true;
                        }
                        VncEvent::Copy(dst, src) => {
                            copies.compter(&image, dst)?;
                            if copier(&mut image, dst, src) {
                                ajouter_rect(&mut dirty, &inclusif(dst));
                                image_recue = true;
                            }
                        }
                        VncEvent::Text(texte) => {
                            if let Some(m) = message_texte_distant(&texte, partage_clip) {
                                sink.send(Message::Binary(m.into())).await.context("envoi presse-papiers")?;
                            }
                        }
                        VncEvent::TexteTropLong => {
                            if let Some(m) = message_copie_trop_longue(partage_clip) {
                                sink.send(Message::Binary(m.into())).await.context("envoi copie trop longue")?;
                            }
                        }
                        VncEvent::UpdateDone => {
                            copies = Copies::default();
                            fin_de_maj = true;
                        }
                        VncEvent::Error(m) => anyhow::bail!("{m}"),
                        // Curseur et JPEG ne sont pas demandés ; cloche,
                        // format de pixel : sans effet.
                        _ => {}
                    }
                }
                if image_recue {
                    flush_dirty!();
                }
                // La fin d'une mise à jour, même sans un seul pixel (changement
                // de résolution : DesktopSize seul, ou lot à zéro rectangle),
                // honore la demande en vol : on peut redemander. Sinon
                // `demande_en_vol` resterait à `true` et figerait le bureau.
                if fin_de_maj {
                    demande_en_vol = false;
                    demander_la_suite!();
                }
            }
            _ = tick.tick() => {
                if awaiting_ack && last_send.elapsed() > ACK_TIMEOUT {
                    awaiting_ack = false;
                }
                flush_dirty!();
                demander_la_suite!();
                if stat_window.elapsed() >= Duration::from_secs(1) {
                    let secs = stat_window.elapsed().as_secs_f32();
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
                    let fps = (stat_frames as f32 / secs).round() as u16;
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
                    let kbps = ((stat_bytes as f32 / 1024.0) / secs).round() as u32;
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let lat = lat_ms.round() as u16;
                    let mut m = vec![7u8];
                    m.extend_from_slice(&fps.to_le_bytes());
                    m.extend_from_slice(&kbps.to_le_bytes());
                    m.extend_from_slice(&lat.to_le_bytes());
                    sink.send(Message::Binary(m.into())).await.ok();
                    stat_frames = 0;
                    stat_bytes = 0;
                    stat_window = Instant::now();
                }
            }
        }
    }
    client.close().await.ok();
    Ok(())
}

#[cfg(test)]
mod tests_entrees {
    use super::{entree, Entree, Pointeur};

    #[test]
    fn les_quatre_messages_sont_decodes() {
        assert_eq!(
            entree(&[1, 10, 0, 20, 0]),
            Some(Entree::Souris { x: 10, y: 20 })
        );
        assert_eq!(
            entree(&[2, 2, 1, 1, 0, 2, 0]),
            Some(Entree::Bouton {
                bouton: 2,
                enfonce: true,
                x: 1,
                y: 2
            })
        );
        assert_eq!(
            entree(&[3, 0x88, 0xff]),
            Some(Entree::Molette { delta: -120 })
        );
        assert_eq!(
            entree(&[14, 0x0d, 0xff, 0, 0, 1]),
            Some(Entree::Touche {
                keysym: 0xff0d,
                enfonce: true,
                scancode: None
            })
        );
    }

    /// Redimensionnement, verrous, scancodes RDP : rien pour un serveur RFB.
    #[test]
    fn les_messages_sans_equivalent_ne_donnent_rien() {
        assert_eq!(entree(&[5, 0, 4, 0, 3]), None);
        assert_eq!(entree(&[10, 1]), None);
        assert_eq!(entree(&[4, 0x1e, 0, 1]), None);
        assert_eq!(entree(&[]), None);
    }

    /// Même piège qu'en RDP : le message valide coupé trop tôt.
    #[test]
    fn chaque_type_tronque_ne_panique_pas() {
        for type_msg in 0u8..=15 {
            for longueur in 0..12usize {
                let mut b = vec![type_msg];
                b.extend(std::iter::repeat_n(0xa5u8, longueur));
                let _ = entree(&b);
            }
        }
    }

    /// RFB veut l'état complet du pointeur à chaque événement : un clic droit
    /// pendant un glissé gauche garde le bit gauche.
    #[test]
    fn le_masque_des_boutons_suit_les_appuis_et_les_relachements() {
        let mut p = Pointeur::default();
        let e = p.appliquer(&Entree::Bouton {
            bouton: 0,
            enfonce: true,
            x: 5,
            y: 6,
        });
        assert_eq!((e[0].position_x, e[0].position_y, e[0].bottons), (5, 6, 1));
        let e = p.appliquer(&Entree::Bouton {
            bouton: 2,
            enfonce: true,
            x: 7,
            y: 8,
        });
        assert_eq!(e[0].bottons, 1 | 4);
        let e = p.appliquer(&Entree::Souris { x: 9, y: 9 });
        assert_eq!((e[0].position_x, e[0].bottons), (9, 5));
        let e = p.appliquer(&Entree::Bouton {
            bouton: 0,
            enfonce: false,
            x: 9,
            y: 9,
        });
        assert_eq!(e[0].bottons, 4);
        // Un bouton inconnu (X1, X2) ne touche pas au masque.
        let e = p.appliquer(&Entree::Bouton {
            bouton: 4,
            enfonce: true,
            x: 9,
            y: 9,
        });
        assert_eq!(e[0].bottons, 4);
    }

    /// Un cran de molette est un bouton virtuel : appui puis relâchement, à la
    /// dernière position connue, sans perdre les boutons tenus.
    #[test]
    fn un_cran_de_molette_fait_un_appui_et_un_relachement() {
        let mut p = Pointeur::default();
        p.appliquer(&Entree::Bouton {
            bouton: 0,
            enfonce: true,
            x: 3,
            y: 4,
        });
        let e = p.appliquer(&Entree::Molette { delta: 120 });
        assert_eq!(e.len(), 2);
        assert_eq!(
            (e[0].position_x, e[0].position_y, e[0].bottons),
            (3, 4, 1 | 8)
        );
        assert_eq!(e[1].bottons, 1);
        let e = p.appliquer(&Entree::Molette { delta: -120 });
        assert_eq!(e[0].bottons, 1 | 16);
        assert!(p.appliquer(&Entree::Molette { delta: 0 }).is_empty());
        assert!(p
            .appliquer(&Entree::Touche {
                keysym: 97,
                enfonce: true,
                scancode: None
            })
            .is_empty());
    }
}

#[cfg(test)]
mod tests_zone_sale {
    use super::inclusif;
    use crate::trames::ajouter_rect;
    use vnc::Rect;

    fn r(x: u16, y: u16, width: u16, height: u16) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// Un rectangle Raw vide en x>0 / y>0 donne une zone dégénérée
    /// (right < left) : le calcul d'aire de `ajouter_rect` sature au lieu de
    /// déborder.
    #[test]
    fn un_rectangle_raw_de_largeur_nulle_ne_panique_pas() {
        // Une zone déjà peuplée : c'est la comparaison de coûts qui appelle
        // `aire` sur le rectangle ajouté, donc le vide doit y arriver.
        let mut zone = vec![inclusif(r(0, 0, 3, 3))];
        // Rectangle Raw 0×3 en (2,0) : inclusif -> {left:2, right:1}, dégénéré.
        ajouter_rect(&mut zone, &inclusif(r(2, 0, 0, 3)));
        // Hauteur nulle en (0,4) : inclusif -> {top:4, bottom:3}, dégénéré.
        ajouter_rect(&mut zone, &inclusif(r(0, 4, 5, 0)));
        // Aucune panique : une zone dégénérée compte pour une aire nulle.
    }
}

#[cfg(test)]
mod tests_copie {
    use super::copier;
    use ironrdp::graphics::image_processing::PixelFormat;
    use ironrdp::session::image::DecodedImage;
    use vnc::Rect;

    fn image_4x4() -> DecodedImage {
        let mut i = DecodedImage::new(PixelFormat::RgbA32, 4, 4);
        let mut px = Vec::new();
        for n in 0..16u8 {
            px.extend_from_slice(&[n, n, n, 255]);
        }
        i.peindre_rgba(0, 0, 4, 4, &px);
        i
    }
    fn pixel(i: &DecodedImage, x: usize, y: usize) -> u8 {
        i.data()[(y * 4 + x) * 4]
    }
    fn r(x: u16, y: u16, width: u16, height: u16) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn copier_deplace_un_bloc_meme_en_chevauchement() {
        let mut i = image_4x4();
        // Le bloc 2×2 en (0,0) [0,1,4,5] va en (1,1), qui le chevauche.
        assert!(copier(&mut i, r(1, 1, 2, 2), r(0, 0, 2, 2)));
        assert_eq!(pixel(&i, 1, 1), 0);
        assert_eq!(pixel(&i, 2, 1), 1);
        assert_eq!(pixel(&i, 1, 2), 4);
        assert_eq!(pixel(&i, 2, 2), 5);
        // Hors du bloc, rien n'a bougé.
        assert_eq!(pixel(&i, 0, 0), 0);
        assert_eq!(pixel(&i, 3, 3), 15);
    }

    /// Une mise à jour copie seize écrans au plus ; la suivante repart de zéro.
    #[test]
    fn les_copyrect_d_une_mise_a_jour_sont_bornes() {
        let i = image_4x4();
        let mut c = super::Copies::default();
        for _ in 0..16 {
            c.compter(&i, r(0, 0, 4, 4)).unwrap();
        }
        assert!(c.compter(&i, r(0, 0, 1, 1)).is_err());
        assert!(super::Copies::default().compter(&i, r(0, 0, 4, 4)).is_ok());
    }

    /// Le serveur est une entrée non fiable : un rectangle qui déborde est
    /// ignoré plutôt que de faire paniquer l'indexation.
    #[test]
    fn un_rectangle_qui_deborde_est_ignore() {
        let mut i = image_4x4();
        assert!(!copier(&mut i, r(3, 3, 2, 2), r(0, 0, 2, 2)));
        assert!(!copier(&mut i, r(0, 0, 2, 2), r(3, 0, 2, 2)));
        assert!(!copier(&mut i, r(0, 0, 0, 2), r(0, 0, 0, 2)));
        assert!(!copier(&mut i, r(0, 0, 5, 1), r(0, 0, 5, 1)));
        assert_eq!(pixel(&i, 3, 3), 15);
    }
}

#[cfg(test)]
mod tests_presse_papiers {
    use super::{message_texte_distant, presse_papiers_vers_serveur};

    /// Un `ServerCutText` démesuré gèlerait la webview : même plafond qu'en RDP
    /// (8 Mio), tenu avant l'envoi.
    #[test]
    fn un_texte_vnc_demesure_n_est_pas_pousse_au_front() {
        let limite = crate::presse_papiers::TEXTE_VERS_INTERFACE_MAX;
        let m = message_texte_distant(&"a".repeat(limite), true).expect("au plafond, il passe");
        assert_eq!((m[0], m.len()), (8, limite + 1));
        assert_eq!(
            message_texte_distant(&"a".repeat(limite + 1), true),
            Some(vec![27]),
            "au-delà du plafond, le texte ne part pas : l'interface l'apprend"
        );
        assert!(message_texte_distant(&"a".repeat(limite + 1), false).is_none());
        assert_eq!(super::message_copie_trop_longue(true), Some(vec![27]));
        assert_eq!(super::message_copie_trop_longue(false), None);
        assert!(
            message_texte_distant("court", false).is_none(),
            "partage coupé"
        );
    }

    /// L'annonce [8] (ouverture, focus, changement d'onglet) ne fait que
    /// mémoriser : en RFB le texte part vraiment sur le fil, il n'y part qu'au
    /// collage explicite [22], partage actif.
    #[test]
    fn le_presse_papiers_ne_part_qu_au_collage_explicite() {
        let mut memoire = None;
        let mut annonce = vec![8u8];
        annonce.extend_from_slice("hunter2".as_bytes());
        // L'annonce mémorise mais n'envoie rien au serveur.
        assert_eq!(
            presse_papiers_vers_serveur(&mut memoire, &annonce, true),
            None
        );
        assert_eq!(memoire.as_deref(), Some("hunter2"));
        // Répétée (chaque focus, chaque bascule d'onglet), elle ne fuit rien.
        assert_eq!(
            presse_papiers_vers_serveur(&mut memoire, &annonce, true),
            None
        );
        // Le collage explicite [22] pousse enfin le texte mémorisé.
        assert_eq!(
            presse_papiers_vers_serveur(&mut memoire, &[22], true),
            Some("hunter2".to_owned())
        );
        // Partage coupé (Ctrl+K) : même un collage ne pousse rien.
        assert_eq!(
            presse_papiers_vers_serveur(&mut memoire, &[22], false),
            None
        );
    }

    /// Un collage de plus de 16 Mio fermerait la session VNC : le processus
    /// l'écarte et l'écrit dans son journal.
    #[test]
    fn un_collage_demesure_n_est_pas_pousse_au_serveur() {
        let mut memoire = Some("a".repeat(super::TEXTE_VERS_SERVEUR_MAX + 1));
        assert_eq!(presse_papiers_vers_serveur(&mut memoire, &[22], true), None);
        let mut memoire = Some("a".repeat(super::TEXTE_VERS_SERVEUR_MAX));
        assert!(presse_papiers_vers_serveur(&mut memoire, &[22], true).is_some());
    }
}

#[cfg(test)]
mod tests_repli_tls_anonyme {
    use super::{boucle_locale, connecter};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    /// TigerVNC par défaut : VncAuth (2) à côté de VeNCrypt (19), et sous
    /// VeNCrypt le seul TLSVnc (258), anonyme. Le serveur note le type de
    /// sécurité que le client choisit à chaque connexion, refuse le mot de
    /// passe à celle qui prend VncAuth, et rend la liste des choix.
    async fn serveur_tigervnc_par_defaut() -> (String, tokio::task::JoinHandle<Vec<u8>>) {
        let ecoute = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = ecoute.local_addr().unwrap().port().to_string();
        let tache = tokio::spawn(async move {
            let mut choix = Vec::new();
            while let Ok(Ok((mut flux, _))) =
                tokio::time::timeout(std::time::Duration::from_secs(2), ecoute.accept()).await
            {
                let mut version = [0u8; 12];
                flux.write_all(b"RFB 003.008\n").await.unwrap();
                flux.read_exact(&mut version).await.unwrap();
                flux.write_all(&[2, 2, 19]).await.unwrap();
                let pris = flux.read_u8().await.unwrap();
                choix.push(pris);
                if pris == 19 {
                    let mut v = [0u8; 2];
                    flux.write_all(&[0, 2]).await.unwrap();
                    flux.read_exact(&mut v).await.unwrap();
                    flux.write_all(&[0, 1]).await.unwrap();
                    flux.write_all(&258u32.to_be_bytes()).await.unwrap();
                    // Le client raccroche : il ne parle pas le TLS anonyme.
                    let _ = flux.read_u8().await;
                } else {
                    let mut reponse = [0u8; 16];
                    flux.write_all(&[7u8; 16]).await.unwrap();
                    flux.read_exact(&mut reponse).await.unwrap();
                    // Résultat de sécurité : échec, sans raison.
                    flux.write_all(&[0, 0, 0, 1, 0, 0, 0, 0]).await.unwrap();
                }
            }
            choix
        });
        (port, tache)
    }

    fn arguments(port: &str) -> crate::args::Args {
        crate::args::parse_args_de(&["--vnc", "--host", "127.0.0.1", "--port", port], "secret")
            .unwrap()
    }

    /// Le serveur que l'on accepterait en clair s'il n'annonçait pas VeNCrypt
    /// ne doit pas être refusé parce qu'il l'annonce : après le constat du TLS
    /// anonyme, une seconde connexion prend l'authentification VNC classique.
    #[tokio::test]
    async fn un_serveur_a_tls_anonyme_est_repris_par_l_authentification_classique() {
        let (port, tache) = serveur_tigervnc_par_defaut().await;
        let issue = connecter(&arguments(&port), false, boucle_locale)
            .await
            .unwrap();
        assert!(
            matches!(issue, Err(vnc::VncError::WrongPassword)),
            "la seconde connexion doit aller jusqu'au verdict du mot de passe"
        );
        assert_eq!(tache.await.unwrap(), [19, 2]);
    }

    /// Un serveur épinglé sous TLS n'est jamais rétrogradé : pas de seconde
    /// connexion, et l'erreur reste celle du TLS anonyme.
    #[tokio::test]
    async fn un_serveur_epingle_n_est_pas_repris_en_clair() {
        let (port, tache) = serveur_tigervnc_par_defaut().await;
        let issue = connecter(&arguments(&port), true, boucle_locale)
            .await
            .unwrap();
        assert!(matches!(
            issue,
            Err(vnc::VncError::VeNCryptSansX509 { clair_offert: true })
        ));
        assert_eq!(tache.await.unwrap(), [19]);
    }
}

#[cfg(test)]
mod tests_fin_de_session {
    use super::{boucle_locale, connecter, envoyer};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;
    use vnc::X11Event;

    /// Un serveur sans authentification qui mène la poignée de main à son
    /// terme, puis ferme proprement.
    async fn serveur_qui_ferme() -> String {
        let ecoute = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = ecoute.local_addr().unwrap().port().to_string();
        tokio::spawn(async move {
            let (mut flux, _) = ecoute.accept().await.unwrap();
            let mut version = [0u8; 12];
            flux.write_all(b"RFB 003.008\n").await.unwrap();
            flux.read_exact(&mut version).await.unwrap();
            flux.write_all(&[1, 1]).await.unwrap(); // un type : aucun
            flux.read_u8().await.unwrap();
            flux.write_all(&[0, 0, 0, 0]).await.unwrap(); // résultat : accepté
            flux.read_u8().await.unwrap(); // ClientInit
            let mut init = Vec::new();
            init.extend_from_slice(&4u16.to_be_bytes());
            init.extend_from_slice(&4u16.to_be_bytes());
            // 32 bits, profondeur 24, petit-boutiste, vraies couleurs.
            init.extend_from_slice(&[32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0]);
            init.extend_from_slice(&1u32.to_be_bytes());
            init.push(b't');
            flux.write_all(&init).await.unwrap();
            // Le client annonce son format et ses codages : on les lit, pour
            // que la fermeture soit propre et non une réinitialisation.
            let mut tampon = [0u8; 256];
            while let Ok(Ok(n)) = tokio::time::timeout(
                std::time::Duration::from_millis(200),
                flux.read(&mut tampon),
            )
            .await
            {
                if n == 0 {
                    break;
                }
            }
            flux.shutdown().await.unwrap();
        });
        port
    }

    /// Une frappe qui croise la fermeture du serveur ne doit pas faire d'une
    /// fin propre une erreur : l'envoi au moteur arrêté est sans effet, et la
    /// file des événements se ferme sans `VncEvent::Error`.
    #[tokio::test]
    async fn une_entree_apres_la_fermeture_du_serveur_n_est_pas_une_erreur() {
        let port = serveur_qui_ferme().await;
        let args =
            crate::args::parse_args_de(&["--vnc", "--host", "127.0.0.1", "--port", &port], "")
                .unwrap();
        let client = connecter(&args, false, boucle_locale)
            .await
            .unwrap()
            .unwrap()
            .client;
        // La file des événements se ferme sans erreur : fin propre.
        let mut evenements = client.take_events().await.unwrap();
        let fin = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while let Some(e) = evenements.recv().await {
                assert!(!matches!(e, vnc::VncEvent::Error(_)), "fin en erreur");
            }
        })
        .await;
        assert!(fin.is_ok(), "le moteur n'a jamais constaté la fermeture");
        // L'envoi brut au moteur arrêté échoue : c'est ce que `envoyer` absorbe.
        assert!(client.input(X11Event::Refresh).await.is_err());
        envoyer(&client, X11Event::Refresh)
            .await
            .expect("un envoi au moteur arrêté ne doit pas être une erreur de session");
    }
}

#[cfg(test)]
mod tests_clair_sous_accord {
    use super::{
        annoncer_session_en_clair, boucle_locale, clair_admis, connecter, message, trame_de_marque,
        Etablie, LIGNE_SESSION_CLAIR, MARQUEUR_CLAIR,
    };
    use std::net::IpAddr;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::{TcpListener, TcpStream};

    /// Les faux serveurs n'écoutent que sur la boucle locale : pour éprouver
    /// la règle des adresses distantes, le juge du pair est remplacé.
    fn jamais_local(_: IpAddr) -> bool {
        false
    }

    /// Lit ce que le client envoie jusqu'à `n` octets ; moins s'il raccroche.
    async fn lire_au_plus(flux: &mut TcpStream, recu: &mut Vec<u8>, n: usize) -> bool {
        let mut tampon = vec![0u8; n];
        let mut lus = 0;
        while lus < n {
            match flux.read(&mut tampon[lus..]).await {
                Ok(0) | Err(_) => break,
                Ok(k) => lus += k,
            }
        }
        recu.extend_from_slice(&tampon[..lus]);
        lus == n
    }

    /// Une connexion d'un serveur qui annonce `types` : sous VeNCrypt (19) il
    /// n'a que le TLS anonyme (258) ; VncAuth (2) et « aucune » (1) vont
    /// jusqu'à une session ouverte. Rend tout ce que le client a envoyé après
    /// sa version.
    async fn servir(mut flux: TcpStream, types: &[u8]) -> Vec<u8> {
        let mut recu = Vec::new();
        let mut version = [0u8; 12];
        flux.write_all(b"RFB 003.008\n").await.unwrap();
        flux.read_exact(&mut version).await.unwrap();
        let mut annonce = vec![u8::try_from(types.len()).unwrap()];
        annonce.extend_from_slice(types);
        flux.write_all(&annonce).await.unwrap();
        if !lire_au_plus(&mut flux, &mut recu, 1).await {
            return recu;
        }
        match recu[0] {
            19 => {
                flux.write_all(&[0, 2]).await.unwrap();
                lire_au_plus(&mut flux, &mut recu, 2).await;
                flux.write_all(&[0, 1]).await.unwrap();
                flux.write_all(&258u32.to_be_bytes()).await.unwrap();
                lire_au_plus(&mut flux, &mut recu, 64).await;
                return recu;
            }
            2 => {
                flux.write_all(&[7u8; 16]).await.unwrap();
                if !lire_au_plus(&mut flux, &mut recu, 16).await {
                    return recu;
                }
                flux.write_all(&[0, 0, 0, 0]).await.unwrap();
            }
            _ => flux.write_all(&[0, 0, 0, 0]).await.unwrap(),
        }
        // ClientInit, puis le cadre : 4×4, 32 bits, vraies couleurs.
        if !lire_au_plus(&mut flux, &mut recu, 1).await {
            return recu;
        }
        let mut init = Vec::new();
        init.extend_from_slice(&4u16.to_be_bytes());
        init.extend_from_slice(&4u16.to_be_bytes());
        init.extend_from_slice(&[32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0]);
        init.extend_from_slice(&1u32.to_be_bytes());
        init.push(b't');
        flux.write_all(&init).await.unwrap();
        // Le client annonce son format et ses codages : lus sans être
        // comptés, pour qu'il n'écrive pas dans une connexion fermée.
        let mut suite = [0u8; 256];
        while let Ok(Ok(n)) =
            tokio::time::timeout(std::time::Duration::from_millis(200), flux.read(&mut suite)).await
        {
            if n == 0 {
                break;
            }
        }
        recu
    }

    /// Un serveur qui annonce `types` à chaque connexion et sert `attendues`
    /// connexions, puis guette un instant une connexion de trop. Rend ce que
    /// le client a envoyé sur chacune, après sa version.
    async fn serveur(
        types: &'static [u8],
        attendues: usize,
    ) -> (String, tokio::task::JoinHandle<Vec<Vec<u8>>>) {
        let ecoute = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = ecoute.local_addr().unwrap().port().to_string();
        let tache = tokio::spawn(async move {
            let mut recus = Vec::new();
            loop {
                let delai = if recus.len() < attendues { 5000 } else { 300 };
                let Ok(Ok((flux, _))) =
                    tokio::time::timeout(std::time::Duration::from_millis(delai), ecoute.accept())
                        .await
                else {
                    break;
                };
                recus.push(servir(flux, types).await);
            }
            recus
        });
        (port, tache)
    }

    /// VncAuth seul : un serveur RFB classique.
    const CLASSIQUE: &[u8] = &[2];
    /// TigerVNC par défaut : VncAuth à côté de VeNCrypt, lui-même anonyme.
    const TLS_ANONYME: &[u8] = &[2, 19];
    /// Ce que le client envoie sous VeNCrypt avant de constater le TLS
    /// anonyme : son choix (19) et sa version (0.2). Rien du mot de passe.
    const CONSTAT_VENCRYPT: &[u8] = &[19, 0, 2];

    fn arguments(port: &str, accord: bool) -> crate::args::Args {
        let mut a = vec!["--vnc", "--host", "127.0.0.1", "--port", port];
        if accord {
            a.push("--vnc-clair");
        }
        crate::args::parse_args_de(&a, "secret").unwrap()
    }

    #[test]
    fn seule_l_adresse_jointe_dit_la_boucle_locale() {
        for locale in ["127.0.0.1", "127.8.9.10", "::1", "::ffff:127.0.0.1"] {
            assert!(boucle_locale(locale.parse().unwrap()), "{locale}");
        }
        for distante in [
            "10.0.0.7",
            "192.168.1.20",
            "169.254.1.1",
            "0.0.0.0",
            "126.255.255.255",
            "128.0.0.1",
            "fe80::1",
            "::",
            "::ffff:10.0.0.7",
            "2001:db8::1",
        ] {
            assert!(!boucle_locale(distante.parse().unwrap()), "{distante}");
        }
    }

    #[test]
    fn le_clair_n_est_admis_que_sous_accord_ou_sur_la_boucle_locale() {
        assert!(!clair_admis(false, false), "refus par défaut");
        assert!(clair_admis(true, false));
        assert!(clair_admis(false, true));
        assert!(clair_admis(true, true));
    }

    /// Le marqueur, la ligne et la trame sont des contrats avec l'application
    /// et la page.
    #[test]
    fn le_refus_et_la_marque_ont_une_forme_fixe() {
        assert_eq!(MARQUEUR_CLAIR, "[AVASH_VNC_CLAIR]");
        let refus = message(vnc::VncError::ClairRefuse).to_string();
        assert!(refus.starts_with("[AVASH_VNC_CLAIR] "), "{refus}");
        for attendu in ["presse-papiers", "DES", "tunnel SSH", "127.0.0.1"] {
            assert!(refus.contains(attendu), "{attendu:?} absent de {refus}");
        }
        let mut sortie = Vec::new();
        annoncer_session_en_clair(&mut sortie);
        assert_eq!(sortie, b"VNC_CLAIR\n");
        assert_eq!(LIGNE_SESSION_CLAIR, "VNC_CLAIR");
        assert_eq!(trame_de_marque(true), Some(vec![26]));
        assert_eq!(trame_de_marque(false), None);
    }

    /// Sans accord, un serveur RFB classique hors boucle locale est refusé
    /// avant de choisir le type de sécurité : il ne reçoit ni réponse au défi
    /// ni ClientInit.
    #[tokio::test]
    async fn sans_accord_un_serveur_sans_vencrypt_est_refuse_avant_la_reponse_au_defi() {
        let (port, tache) = serveur(CLASSIQUE, 1).await;
        let issue = connecter(&arguments(&port, false), false, jamais_local)
            .await
            .unwrap();
        let Err(e) = issue else {
            panic!("session en clair ouverte sans accord")
        };
        assert!(matches!(e, vnc::VncError::ClairRefuse), "{e:?}");
        assert!(message(e).to_string().contains(MARQUEUR_CLAIR));
        assert_eq!(tache.await.unwrap(), [Vec::<u8>::new()]);
    }

    /// Même refus pour le repli : après le constat du TLS anonyme, la seconde
    /// connexion s'arrête avant le choix de l'authentification classique.
    #[tokio::test]
    async fn sans_accord_le_repli_apres_un_tls_anonyme_est_refuse_avant_la_reponse_au_defi() {
        let (port, tache) = serveur(TLS_ANONYME, 2).await;
        let issue = connecter(&arguments(&port, false), false, jamais_local)
            .await
            .unwrap();
        assert!(matches!(issue, Err(vnc::VncError::ClairRefuse)));
        assert_eq!(tache.await.unwrap(), [CONSTAT_VENCRYPT.to_vec(), vec![]]);
    }

    /// L'accord ouvre les deux chemins, et la session dit qu'elle est en
    /// clair hors de la boucle locale.
    #[tokio::test]
    async fn avec_l_accord_les_deux_chemins_en_clair_passent_et_portent_la_marque() {
        for (types, connexions) in [(CLASSIQUE, 1), (TLS_ANONYME, 2)] {
            let (port, tache) = serveur(types, connexions).await;
            let Etablie {
                client,
                clair_hors_boucle,
            } = connecter(&arguments(&port, true), false, jamais_local)
                .await
                .unwrap()
                .expect("l'accord doit laisser passer la session en clair");
            assert!(clair_hors_boucle, "session en clair sans marque");
            let recus = tache.await.unwrap();
            let derniere = recus.last().unwrap();
            // Le choix VncAuth, la réponse au défi (16 octets), ClientInit.
            assert_eq!((derniere[0], derniere.len()), (2, 18), "{recus:?}");
            drop(client);
        }
    }

    /// La boucle locale est le bout d'un tunnel SSH : ni refus, ni question,
    /// ni marque, avec ou sans accord.
    #[tokio::test]
    async fn sur_la_boucle_locale_le_clair_passe_sans_accord_et_sans_marque() {
        for accord in [false, true] {
            for (types, connexions) in [(CLASSIQUE, 1), (TLS_ANONYME, 2)] {
                let (port, tache) = serveur(types, connexions).await;
                let etablie = connecter(&arguments(&port, accord), false, boucle_locale)
                    .await
                    .unwrap()
                    .expect("la boucle locale est exemptée");
                assert!(!etablie.clair_hors_boucle, "marque sur la boucle locale");
                assert_eq!(tache.await.unwrap().len(), connexions);
            }
        }
    }

    /// Un serveur épinglé sous TLS n'est jamais rétrogradé, accord ou non,
    /// boucle locale ou non : l'exigence de TLS passe avant, et rien du mot
    /// de passe ne part.
    #[tokio::test]
    async fn un_serveur_epingle_n_est_pas_retrograde_meme_avec_l_accord() {
        for juge in [jamais_local, boucle_locale] {
            let (port, tache) = serveur(CLASSIQUE, 1).await;
            let issue = connecter(&arguments(&port, true), true, juge)
                .await
                .unwrap();
            let Err(vnc::VncError::General(m)) = issue else {
                panic!("un serveur épinglé sous TLS a été joint en clair sous l'accord")
            };
            assert!(m.contains("TLS") && m.contains("rdp_known_hosts"), "{m}");
            assert_eq!(tache.await.unwrap(), [Vec::<u8>::new()]);

            // TLS anonyme : pas de seconde connexion, pas de repli.
            let (port, tache) = serveur(TLS_ANONYME, 1).await;
            let issue = connecter(&arguments(&port, true), true, juge)
                .await
                .unwrap();
            assert!(matches!(
                issue,
                Err(vnc::VncError::VeNCryptSansX509 { clair_offert: true })
            ));
            assert_eq!(tache.await.unwrap(), [CONSTAT_VENCRYPT.to_vec()]);
        }
    }
}

#[cfg(test)]
mod tests_sondes_de_vie {
    /// La socket VNC porte les sondes de vie, comme celle du bureau RDP.
    #[tokio::test]
    async fn la_socket_vnc_porte_des_sondes_de_vie() {
        let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = ecoute.local_addr().unwrap().port().to_string();
        let a = crate::args::parse_args_de(
            &[
                "--host",
                "127.0.0.1",
                "--port",
                &port,
                "-u",
                "essai",
                "--vnc",
            ],
            "",
        )
        .unwrap();
        let tcp = super::ouvrir_tcp(&a).await.unwrap();
        let s = socket2::SockRef::from(&tcp);
        assert!(
            s.keepalive().unwrap(),
            "aucune sonde de vie sur la socket VNC"
        );
        #[cfg(target_os = "linux")]
        assert!(s.tcp_user_timeout().unwrap().is_some());
    }
}
