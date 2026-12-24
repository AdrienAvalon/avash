//! Connexion : configuration IronRDP, négociation (NLA, RDSTLS), redirections, tri des causes de coupure.

use crate::acces_local::valeur_du_jeton;
use crate::args::{split_credentials, Args};
use crate::egfx;
use crate::empreintes::{
    empreinte, empreinte_memorisee, epingle, juger_certificat, memoriser_empreinte,
    server_public_key, Epingle, VerdictCert, PREFIXE_RSA,
};
use crate::presse_papiers::ClipBackend;
use anyhow::{Context, Result};
use ironrdp::cliprdr::CliprdrClient;
use ironrdp::connector::{self, Credentials};
use ironrdp::displaycontrol::client::DisplayControlClient;
use ironrdp::dvc::DrdynvcClient;
use ironrdp::pdu::gcc::KeyboardType;
use ironrdp::pdu::rdp::capability_sets::MajorPlatformType;
use ironrdp::pdu::rdp::client_info::{PerformanceFlags, TimezoneInfo};
use std::time::Duration;
use tokio::net::TcpStream;

/// Drapeau MS-RDPBCGR 2.2.13.1.1 : le mot de passe de la redirection est chiffré
/// par la clé publique du serveur d'arrivée. Il ne sert alors qu'à RDSTLS, qui le
/// transporte tel quel ; CredSSP ne saurait qu'en faire.
const LB_PASSWORD_IS_PK_ENCRYPTED: u32 = 0x0001_0000;

/// Décode de l'UTF-16 petit-boutien (le mot de passe en clair d'une redirection),
/// en s'arrêtant au terminateur nul. Le PDU de redirection porte ses chaînes en
/// UTF-16LE : les décoder en UTF-8 donnerait un mot de passe faux.
fn utf16le_vers_string(o: &[u8]) -> String {
    let mots: Vec<u16> = o
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u16::from_le_bytes(*p))
        .take_while(|c| *c != 0)
        .collect();
    String::from_utf16_lossy(&mots)
}

/// Le `clientBuild` annoncé dans les données de base du client
/// (MS-RDPBCGR 2.2.1.3.2). Au-dessus de 419, seuil sous lequel xrdp ne
/// renégocie pas la définition (voir `build_config`).
const CLIENT_BUILD: u32 = 2600;

fn build_config(
    a: &Args,
    redirection: Option<&ironrdp::session::redirection::Redirection>,
) -> connector::Config {
    let (username, domain) = split_credentials(&a.user, a.domain.as_deref());
    // Identité effective après une éventuelle redirection. Le serveur d'arrivée
    // impose SES nom d'utilisateur et domaine, engendrés pour l'occasion : c'est
    // ainsi que GNOME remet la connexion d'un démon à l'autre.
    //
    // Si le serveur d'arrivée retient HYBRID plutôt que RDSTLS, c'est CredSSP
    // qui part avec ces identifiants. Un mot de passe de redirection chiffré
    // (LB_PASSWORD_IS_PK_ENCRYPTED) ne sert qu'à RDSTLS : on ne le réutilise que
    // s'il est présent et en clair (UTF-16LE), sinon on garde le mot de passe saisi.
    let (username, domain, password) = match redirection {
        Some(r) => (
            r.utilisateur.clone().unwrap_or(username),
            r.domaine.clone().or(domain),
            match (
                r.mot_de_passe.as_deref(),
                r.drapeaux & LB_PASSWORD_IS_PK_ENCRYPTED,
            ) {
                (Some(p), 0) => utf16le_vers_string(p),
                _ => a.pass.to_string(),
            },
        ),
        None => (username, domain, a.pass.to_string()),
    };
    // Le Client Info PDU porte toujours le mot de passe ; sans INFO_AUTOLOGON,
    // un serveur sans NLA (xrdp) l'ignore et redemande les identifiants dans
    // sa propre fenêtre. Le drapeau n'expose rien de plus.
    let autologon = !password.is_empty();
    connector::Config {
        credentials: Credentials::UsernamePassword { username, password },
        domain,
        // `enable_tls` annonce PROTOCOL_SSL, ce qui accepte le repli de NLA vers
        // TLS seul : le mot de passe partirait dans le Client Info PDU, sans
        // authentification mutuelle. N'annoncer que HYBRID fait échouer la
        // négociation face à un serveur incapable de NLA.
        //
        // `--sans-nla` rétablit SSL sur décision explicite de l'utilisateur,
        // pour ce serveur seulement (xrdp sans module PAM, par exemple) : le
        // serveur choisit, NLA reste préféré.
        enable_tls: a.sans_nla,
        enable_credssp: true,
        // Jamais dans l'offre initiale : `connect` ne le pose qu'après que le
        // serveur a retenu la sécurité standard de lui-même, et seulement
        // avec le consentement de l'utilisateur.
        standard_rdp_security: false,
        keyboard_type: KeyboardType::IbmEnhanced,
        keyboard_subtype: 0,
        keyboard_layout: a.layout,
        keyboard_functional_keys_count: 12,
        ime_file_name: String::new(),
        dig_product_id: String::new(),
        desktop_size: connector::DesktopSize {
            width: a.width,
            height: a.height,
        },
        bitmap: None,
        // xrdp tient un client dont le build ne dépasse pas 419 pour incapable
        // de changer de définition (`libxrdp_reset`) : il redimensionne sans
        // Deactivate All ni Demand Active, et l'image reste figée. Voir
        // `CLIENT_BUILD`.
        client_build: CLIENT_BUILD,
        client_name: "avash-rdp".to_owned(),
        client_dir: "C:\\Windows\\System32\\mstscax.dll".to_owned(),
        platform: MajorPlatformType::UNIX,
        enable_server_pointer: false,
        // Le jeton de routage réoriente la connexion vers la bonne session ;
        // sans lui, le serveur nous renverrait à l'accueil, indéfiniment.
        request_data: redirection
            .and_then(|r| r.jeton.as_deref())
            .map(valeur_du_jeton)
            .map(ironrdp::pdu::nego::NegoRequestData::routing_token),
        autologon,
        enable_audio_playback: false,
        compression_type: None,
        pointer_software_rendering: true,
        multitransport_flags: None,
        performance_flags: PerformanceFlags::default(),
        // Échelle DPI annoncée au serveur (`desktopScaleFactor`, MS-RDPBCGR),
        // tirée de `devicePixelRatio` par `--scale` : sans elle, un écran à
        // 200 % recevrait un texte net mais deux fois trop petit. 0 sinon.
        desktop_scale_factor: a.desktop_scale_factor,
        hardware_id: None,
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        alternate_shell: String::new(),
        work_dir: String::new(),
    }
}

/// Marqueur : un hôte épinglé en sécurité RDP standard propose maintenant
/// TLS. L'interface le reconnaît pour le dire dans sa langue.
pub const TLS_APRES_STANDARD: &str = "[AVASH_RDP_TLS_APRES_STANDARD]";

/// Marqueur reconnu par l'interface : le serveur ne sait pas faire de NLA.
///
/// Elle propose alors de se connecter quand même et retient le choix pour ce
/// serveur. Un marqueur stable plutôt qu'un texte d'erreur d'une dépendance.
pub const NLA_INDISPONIBLE: &str = "[AVASH_RDP_SANS_NLA]";

/// Marqueur : le serveur a fermé la session APRÈS nous avoir authentifiés,
/// avant qu'elle ne s'ouvre.
///
/// Seule cette fermeture, sans le moindre dessin, désigne un serveur qui n'a
/// que le canal graphique (GNOME Remote Desktop raccroche ainsi). Les échecs
/// pré-session (mot de passe refusé, certificat changé) ne doivent pas être
/// rejoués : `faut_il_reprendre` ne reprend que sur ce marqueur.
#[derive(Debug)]
pub struct FermeeApresAuthentification(pub String);

impl std::fmt::Display for FermeeApresAuthentification {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FermeeApresAuthentification {}

/// Le serveur a mis fin à une session déjà active, par un *Disconnect Provider
/// Ultimatum* ou en coupant la connexion.
///
/// Après une redirection, GNOME Remote Desktop ne raccroche qu'une fois la
/// session active quand on lui refuse le canal graphique : sans ce marqueur,
/// `faut_il_reprendre` ne verrait qu'une erreur de décodage.
#[derive(Debug)]
pub struct FermeeParLeServeur;

impl std::fmt::Display for FermeeParLeServeur {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "Le serveur a fermé la connexion. Si cela se produit juste après \
             l'ouverture, c'est que la session ne démarre pas de son côté ; son \
             journal le dira.",
        )
    }
}

impl std::error::Error for FermeeParLeServeur {}

/// L'erreur d'une session active, rendue sous `FermeeParLeServeur` quand le
/// serveur l'a fermée (`texte` : l'erreur et toute sa chaîne de causes).
pub(crate) fn erreur_de_session(texte: &str, e: anyhow::Error) -> anyhow::Error {
    if session_close_par_le_serveur(texte) {
        anyhow::Error::new(FermeeParLeServeur)
    } else {
        e
    }
}

/// Le serveur a-t-il mis fin à la session après nous avoir authentifiés ?
///
/// Deux formes pour un même événement, qui reçoivent le même message :
///
/// - le serveur envoie un *Disconnect Provider Ultimatum* ;
/// - il coupe la connexion TCP (« connection reset by peer », `os error 10054`).
pub(crate) fn session_close_par_le_serveur(texte: &str) -> bool {
    texte.contains("disconnect provider ultimatum") || est_coupure(texte)
}

/// La connexion a-t-elle été coupée brutalement, sans réponse ?
///
/// Sous Windows cela remonte en `os error 10054` (WSAECONNRESET), un code brut
/// qui ne dit rien à qui le lit. Sous Unix, `os error 104`. Une fermeture nette
/// en cours de lecture donne, elle, une fin de flux inattendue.
fn coupure_brutale(e: &connector::ConnectorError) -> bool {
    est_coupure(&chaine_des_causes(e))
}

/// Aplatit un message et toute sa chaîne de causes.
///
/// La phrase utile vit rarement dans l'affichage direct : elle est enfouie dans
/// les causes. Sans ce parcours, la détection ne voit rien.
fn chaine_des_causes(e: &(dyn std::error::Error + 'static)) -> String {
    let mut texte = format!("{e} {e:?}");
    let mut source = e.source();
    while let Some(c) = source {
        texte.push(' ');
        texte.push_str(&c.to_string());
        source = c.source();
    }
    texte
}

/// Le pair a-t-il coupé sans rien dire ?
///
/// Windows remonte `os error 10054` (WSAECONNRESET), Linux `os error 104`,
/// macOS `os error 54` : trois codes pour une même coupure du pair. Les
/// reconnaître tous permet, entre autres, de proposer le chemin TLS hérité
/// quand un serveur coupe pendant la poignée TLS.
fn est_coupure(texte: &str) -> bool {
    texte.contains("os error 10054")
        || texte.contains("os error 104")
        || texte.contains("os error 54")
        || texte.contains("connection reset")
        || texte.contains("Connection reset")
        || texte.contains("unexpected end of file")
        || texte.contains("early eof")
        || texte.contains("custom error")
}

/// Le serveur a-t-il retenu un protocole hors de notre offre ?
///
/// IronRDP le dit par une erreur générique, « client advertised …, but server
/// selected … » (ironrdp-connector, `connection.rs`), et non par un échec de
/// négociation : seul le texte permet de le reconnaître.
fn selection_hors_offre(texte: &str) -> bool {
    texte.contains("but server selected")
}

/// Le serveur a-t-il retenu l'ancienne sécurité RDP (ni TLS ni NLA) ?
fn securite_standard_seule(texte: &str) -> bool {
    selection_hors_offre(texte) && texte.contains("server selected STANDARD_RDP_SECURITY")
}

/// Le serveur s'en tient-il à la sécurité RDP standard ?
///
/// Deux façons de le dire. xrdp répond par une sélection vide, qu'IronRDP
/// remonte en erreur générique (`securite_standard_seule`). Un serveur Windows
/// réglé sur la « couche de sécurité RDP » refuse la négociation par
/// `SSL_NOT_ALLOWED_BY_SERVER`, ou `SSL_CERT_NOT_ON_SERVER` s'il n'a pas de
/// certificat (MS-RDPBCGR §2.2.1.2.2). Ce second cas suit la spécification.
fn standard_retenue(e: &connector::ConnectorError) -> bool {
    use ironrdp::pdu::nego::FailureCode;
    if let connector::ConnectorErrorKind::Negotiation(refus) = e.kind() {
        let code = refus.code();
        return code == FailureCode::SSL_NOT_ALLOWED_BY_SERVER
            || code == FailureCode::SSL_CERT_NOT_ON_SERVER;
    }
    securite_standard_seule(&chaine_des_causes(e))
}

/// Version et types de PDU RDSTLS (MS-RDPBCGR 2.2.17).
const RDSTLS_VERSION_1: u16 = 0x0001;

const RDSTLS_TYPE_CAPABILITIES: u16 = 0x0001;

const RDSTLS_TYPE_AUTHREQ: u16 = 0x0002;

const RDSTLS_TYPE_AUTHRSP: u16 = 0x0004;

const RDSTLS_DATA_PASSWORD_CREDS: u16 = 0x0001;

/// Traduit le verdict du serveur d'arrivée.
///
/// Ces identifiants sont engendrés par le serveur lui-même et n'ont qu'un
/// usage : un refus ne vient donc jamais d'une faute de frappe de
/// l'utilisateur, et le message ne doit pas le lui laisser croire.
fn verdict_rdstls(code: u32) -> String {
    let raison = match code {
        0x0000_0005 => "le compte n'a pas le droit d'accéder à ce serveur",
        0x0000_052e => "le serveur d'arrivée ne reconnaît pas les identifiants transmis",
        0x0000_0530 => "le compte est soumis à des plages horaires",
        0x0000_0532 => "le mot de passe du compte a expiré",
        0x0000_0533 => "le compte est désactivé",
        0x0000_0773 => "le mot de passe du compte doit être changé",
        0x0000_0775 => "le compte est verrouillé",
        _ => "raison inconnue",
    };
    format!(
        "Le serveur d'arrivée a refusé la redirection : {raison} (code {code:#010x}). \
         Ces identifiants sont engendrés par le serveur lui-même : ce n'est pas une \
         erreur de saisie, mais un désaccord entre ses deux démons, ou une \
         redirection expirée."
    )
}

/// Authentification RDSTLS (MS-RDPBCGR 2.2.17), après la montée TLS.
///
/// C'est le protocole des connexions **redirigées**. Le serveur d'arrivée
/// n'attend ni CredSSP ni TLS simple : il veut qu'on lui réémette, tels quels,
/// les champs que la redirection nous a remis : identifiant de redirection,
/// nom d'utilisateur, domaine et mot de passe. Ce dernier est chiffré par clé
/// publique ; le client ne le déchiffre pas, il le transporte.
///
/// Sans cet échange, la séquence se poursuit puis le serveur met fin à la
/// session, ce qui ressemble à s'y méprendre à un refus de session.
async fn rdstls_authentifier<S>(
    flux: &mut S,
    r: &ironrdp::session::redirection::Redirection,
) -> Result<()>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    /// Longueur sur 16 bits, puis les octets tels quels.
    fn champ(m: &mut Vec<u8>, v: Option<&Vec<u8>>) {
        let v = v.map_or(&[][..], Vec::as_slice);
        m.extend_from_slice(&u16::try_from(v.len()).unwrap_or(0).to_le_bytes());
        m.extend_from_slice(v);
    }

    // Le serveur parle le premier : il annonce ses capacités. Huit octets :
    // Version, PduType, DataType, VersionsPrises.
    let mut capacites = [0u8; 8];
    flux.read_exact(&mut capacites)
        .await
        .context("capacités RDSTLS")?;
    let type_capacites = u16::from_le_bytes([capacites[2], capacites[3]]);
    anyhow::ensure!(
        type_capacites == RDSTLS_TYPE_CAPABILITIES,
        "Réponse RDSTLS inattendue : type {type_capacites}, capacités attendues."
    );

    let mut m = Vec::with_capacity(256);
    m.extend_from_slice(&RDSTLS_VERSION_1.to_le_bytes());
    m.extend_from_slice(&RDSTLS_TYPE_AUTHREQ.to_le_bytes());
    m.extend_from_slice(&RDSTLS_DATA_PASSWORD_CREDS.to_le_bytes());
    champ(&mut m, r.guid.as_ref());
    champ(&mut m, r.utilisateur_brut.as_ref());
    champ(&mut m, r.domaine_brut.as_ref());
    champ(&mut m, r.mot_de_passe.as_ref());
    flux.write_all(&m).await.context("envoi RDSTLS")?;
    flux.flush().await.ok();

    // Verdict : Version, PduType, DataType, puis le code sur quatre octets.
    let mut rep = [0u8; 10];
    flux.read_exact(&mut rep).await.context("réponse RDSTLS")?;
    let type_reponse = u16::from_le_bytes([rep[2], rep[3]]);
    anyhow::ensure!(
        type_reponse == RDSTLS_TYPE_AUTHRSP,
        "Réponse RDSTLS inattendue : type {type_reponse}, verdict attendu."
    );
    let code = u32::from_le_bytes([rep[6], rep[7], rep[8], rep[9]]);
    anyhow::ensure!(code == 0, "{}", verdict_rdstls(code));
    Ok(())
}

/// TOFU sur le certificat du serveur RDP, AVANT CredSSP : premier contact
/// mémorisé, certificat connu accepté, certificat changé refusé sans que rien ne
/// soit réécrit dans le fichier des empreintes.
///
/// Extrait de `connect` pour être éprouvable sans poignée IronRDP. La clé
/// d'épinglage RDP est « hôte:port » nue, sans préfixe (contrairement à
/// « vnc:hôte:port ») : la préfixer ferait réapprendre en silence toutes les
/// empreintes mémorisées.
fn epingler_certificat(hote: &str, port: u16, pubkey: &[u8]) -> Result<()> {
    let cle = format!("{hote}:{port}");
    let presentee = empreinte(pubkey);
    // Un fichier de confiance illisible (droits, ou UTF-8 invalide) est un refus
    // explicite, pas un « premier contact » : voir `empreinte_memorisee`.
    let memorisee =
        empreinte_memorisee(&cle).context("fichier de confiance illisible, connexion refusée")?;
    // Un hôte épinglé en sécurité RDP standard (« rsa: ») qui présente
    // maintenant un certificat TLS : sa configuration a été modifiée.
    // L'épingle ne se remplace pas seule (ce serait accepter n'importe quel
    // certificat à la place d'une clé connue), mais ce n'est pas « le
    // certificat a changé » : on dit ce qui se passe et comment en sortir
    // L'interface traduit ce marqueur.
    if memorisee
        .as_deref()
        .is_some_and(|m| m.starts_with(PREFIXE_RSA))
    {
        anyhow::bail!(
            "{TLS_APRES_STANDARD} {cle} était joint jusqu'ici en sécurité RDP standard, et sa \
             clé RSA est épinglée. Il propose maintenant TLS : sa configuration a été \
             modifiée. Avash refuse tant que l'ancienne épingle est là. Si ce changement est \
             attendu, retirez la ligne « {cle} rsa:… » du fichier rdp_known_hosts (dans le \
             dossier de configuration d'Avash) puis reconnectez-vous : le certificat TLS sera \
             épinglé à sa place, et l'accord donné pour la sécurité standard ne servira plus. \
             Si vous ne l'attendiez pas, vérifiez d'abord auprès de l'administrateur du \
             serveur."
        );
    }
    match juger_certificat(memorisee.as_deref(), &presentee) {
        VerdictCert::Connu => {}
        VerdictCert::PremierContact => memoriser_empreinte(&cle, &presentee)
            .context("mémorisation de l'empreinte du serveur RDP")?,
        VerdictCert::Change { attendue } => {
            anyhow::bail!(
                "Le certificat de {cle} a changé.\n\nSoit le serveur a été \
                 réinstallé, soit quelqu'un intercepte la connexion.\n\n\
                 Empreinte présentée : {presentee}\nEmpreinte attendue  : {attendue}\n\n\
                 Si le changement est légitime, retirez la ligne « {cle} » de \
                 rdp_known_hosts."
            );
        }
    }
    Ok(())
}

/// Délai propre à la phase TCP, distinct du délai global de la session (25 s).
///
/// Un hôte dont les SYN restent sans réponse n'échoue au niveau du noyau
/// qu'après ~127 s : sous le seul délai global, l'échec TCP serait pris pour un
/// échec NLA et ferait proposer de renoncer à NLA. La phase TCP a donc son
/// délai et un message neutre ; le délai global couvre TLS, TOFU et CredSSP.
const DELAI_TCP: Duration = Duration::from_secs(10);

/// Établit la connexion TCP en la bornant par `delai`. Le futur de connexion est
/// injecté pour que le test puisse exercer le dépassement sans hôte réel. En cas
/// de dépassement, l'erreur est neutre et ne porte PAS le marqueur
/// `NLA_INDISPONIBLE` : une panne TCP pure n'est pas un échec d'authentification.
async fn connecter_tcp(
    host: &str,
    port: u16,
    delai: Duration,
    connexion: impl std::future::Future<Output = std::io::Result<TcpStream>>,
) -> Result<TcpStream> {
    match tokio::time::timeout(delai, connexion).await {
        Ok(r) => r.with_context(|| format!("connexion TCP à {host}:{port}")),
        Err(_) => anyhow::bail!(
            "Le serveur {host}:{port} ne répond pas (aucune réponse TCP en {} s) : \
             vérifiez l'adresse, le réseau et le pare-feu.",
            delai.as_secs()
        ),
    }
}

/// Silence toléré avant la première sonde TCP, puis écart entre deux sondes,
/// puis nombre de sondes sans réponse avant de déclarer le lien mort.
const SONDE_APRES: Duration = Duration::from_secs(30);
const SONDE_ECART: Duration = Duration::from_secs(10);
const SONDES_MAX: u32 = 3;

/// Délai au-delà duquel des octets envoyés et jamais acquittés ferment la
/// connexion (Linux, `TCP_USER_TIMEOUT`) : le même ordre que les sondes.
#[cfg(target_os = "linux")]
const ACQUITTEMENT_MAX: Duration = Duration::from_secs(60);

/// Pose les sondes de vie TCP (`SO_KEEPALIVE`) et, sous Linux, le délai
/// d'acquittement.
///
/// Un bureau immobile n'envoie rien : sans sonde, un lien mort serait
/// indiscernable d'un écran fixe. Les sondes le détectent en une minute
/// environ (30 s de silence, trois sondes à 10 s) ; `TCP_USER_TIMEOUT` couvre
/// les entrées envoyées dans le vide (15 minutes d'abandon TCP sous Linux sinon).
pub(crate) fn sondes_de_vie(tcp: &TcpStream) -> std::io::Result<()> {
    let s = socket2::SockRef::from(tcp);
    s.set_tcp_keepalive(
        &socket2::TcpKeepalive::new()
            .with_time(SONDE_APRES)
            .with_interval(SONDE_ECART)
            .with_retries(SONDES_MAX),
    )?;
    #[cfg(target_os = "linux")]
    s.set_tcp_user_timeout(Some(ACQUITTEMENT_MAX))?;
    Ok(())
}

/// Ouvre la socket du bureau, réglée comme il faut.
async fn ouvrir_tcp(a: &Args) -> Result<TcpStream> {
    let tcp = connecter_tcp(
        &a.host,
        a.port,
        DELAI_TCP,
        TcpStream::connect((a.host.as_str(), a.port)),
    )
    .await?;
    // Nagle OFF : les entrées et les petits rectangles d'écran partent sans délai.
    tcp.set_nodelay(true).ok();
    // Sans elles, un bureau dont le réseau a disparu resterait « connecté »
    // indéfiniment. Un échec ne coûte que la
    // détection : la session part quand même.
    if let Err(e) = sondes_de_vie(&tcp) {
        eprintln!("sondes TCP non posées : {e}");
    }
    Ok(tcp)
}

/// Ce que le serveur répond quand on lui offre TOUT ce qu'Avash sait faire de
/// sûr : TLS seul, NLA, NLA étendu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReponseATls {
    /// Il retient TLS ou NLA : il sait faire mieux que la sécurité standard.
    SaitFaireMieux,
    /// Il s'en tient à la sécurité RDP standard.
    StandardSeule,
}

/// Lit la réponse du serveur à une offre complète.
///
/// Un refus explicite de TLS (`SSL_NOT_ALLOWED_BY_SERVER`,
/// `SSL_CERT_NOT_ON_SERVER`, MS-RDPBCGR §2.2.1.2.2) vaut « standard seule » :
/// c'est ce qu'un serveur Windows réglé sur la sécurité RDP répond. Tout autre
/// refus désigne un serveur qui exige davantage, jamais moins.
pub(crate) fn juger_reponse_a_tls(
    confirmation: &ironrdp::pdu::nego::ConnectionConfirm,
) -> ReponseATls {
    use ironrdp::pdu::nego::{ConnectionConfirm, FailureCode};
    match confirmation {
        ConnectionConfirm::Response { protocol, .. } if protocol.is_standard_rdp_security() => {
            ReponseATls::StandardSeule
        }
        ConnectionConfirm::Response { .. } => ReponseATls::SaitFaireMieux,
        ConnectionConfirm::Failure { code }
            if *code == FailureCode::SSL_NOT_ALLOWED_BY_SERVER
                || *code == FailureCode::SSL_CERT_NOT_ON_SERVER =>
        {
            ReponseATls::StandardSeule
        }
        ConnectionConfirm::Failure { .. } => ReponseATls::SaitFaireMieux,
    }
}

/// Sonde : le serveur retient-il la sécurité standard même quand TLS lui est
/// offert ?
///
/// C'est ce qui interdit l'abaissement silencieux. Un xrdp en
/// `security_layer=negotiate` retient la sécurité standard face à une offre
/// NLA seule, alors qu'il sait faire TLS : celui-là ne doit JAMAIS être
/// rejoint en RC4, consentement mémorisé ou non. La sonde n'échange que la
/// négociation X.224 (aucun identifiant, pas même le nom d'utilisateur) puis
/// raccroche.
async fn sonder_tls(a: &Args) -> Result<ReponseATls> {
    use ironrdp::pdu::nego::{
        ConnectionConfirm, ConnectionRequest, RequestFlags, SecurityProtocol,
    };
    use ironrdp::pdu::x224::X224;
    let tcp = ouvrir_tcp(a).await?;
    let mut framed = ironrdp_tokio::TokioFramed::new(tcp);
    let requete = ironrdp::core::encode_vec(&X224(ConnectionRequest {
        nego_data: None,
        flags: RequestFlags::empty(),
        protocol: SecurityProtocol::SSL | SecurityProtocol::HYBRID | SecurityProtocol::HYBRID_EX,
    }))
    .map_err(|e| anyhow::anyhow!("requête de négociation : {e}"))?;
    {
        use ironrdp_tokio::FramedWrite as _;
        framed
            .write_all(&requete)
            .await
            .context("sonde de négociation")?;
    }
    let reponse = framed
        .read_by_hint(&ironrdp::pdu::X224_HINT)
        .await
        .context("réponse à la sonde de négociation")?;
    let confirmation = ironrdp::core::decode::<X224<ConnectionConfirm>>(&reponse)
        .map_err(|e| anyhow::anyhow!("réponse à la sonde de négociation illisible : {e}"))?;
    Ok(juger_reponse_a_tls(&confirmation.0))
}

/// Ce qu'il faut régler côté serveur, dit à chaque fois que la sécurité
/// standard est en cause : c'est le vrai remède, ce mode n'est qu'un pis-aller.
const REMEDE_SERVEUR: &str = "Le vrai remède est côté serveur. Sur un xrdp, c'est le plus \
     souvent que TLS ne peut pas démarrer : le service ne peut pas lire sa clé privée (son \
     journal, /var/log/xrdp.log, dit « Cannot read private key file /etc/xrdp/key.pem: \
     Permission denied » ; sous Debian et Ubuntu, `adduser xrdp ssl-cert` puis redémarrer \
     xrdp). Sinon, `security_layer=rdp` est posé dans /etc/xrdp/xrdp.ini : le remettre à \
     `negotiate` ou `tls`.";

/// Message du refus par défaut : porte le marqueur que l'interface reconnaît.
pub(crate) fn message_standard_seule() -> String {
    message_standard_seule_pour(None)
}

/// Le même, avec ce que la sonde a lu de la clé du serveur : deux jetons
/// juste après le marqueur, `cle=<bits>` et `empreinte=rsa:<hex>`, que
/// l'application lit pour dire une clé courte et lier l'accord à cette clé.
fn message_standard_seule_pour(cle: Option<&CleSondee>) -> String {
    let jetons = cle.map_or_else(String::new, |c| {
        format!(" cle={} empreinte={}", c.bits, c.empreinte)
    });
    format!(
        "{}{jetons} Ce serveur n'accepte que l'ancienne sécurité RDP, sans TLS ni authentification \
         réseau (NLA) : chiffrement faible (RC4) et serveur non authentifié. Avash ne s'y \
         connecte que si vous l'acceptez. {REMEDE_SERVEUR}",
        crate::securite_standard::MARQUEUR
    )
}

/// Message de la question « sans NLA » quand le serveur a répondu par un
/// protocole hors de notre offre.
fn message_sans_nla_hors_offre() -> String {
    format!(
        "{NLA_INDISPONIBLE} Ce serveur n'accepte pas l'authentification \
         réseau (NLA) : il a répondu par un autre protocole que ceux \
         qu'Avash proposait."
    )
}

/// Ce qu'il faut faire d'un serveur qui vient de retenir la sécurité RDP
/// standard face à notre offre.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Suite {
    /// Ne pas le rejoindre : le message est celui que l'interface recevra,
    /// marqueur compris s'il y a une question à poser.
    Refuser(String),
    /// Le rejoindre en sécurité standard (`connecter_standard`).
    Standard,
}

/// Décide de la suite quand le serveur a retenu la sécurité RDP standard.
///
/// Séparée de `connect` pour être éprouvée sans monter une session entière.
pub(crate) async fn devant_un_serveur_standard(a: &Args) -> Result<Suite> {
    if !a.sans_nla {
        // Une sonde qui échoue (coupure, limite de connexions, délai) ne dit
        // rien du serveur : on retombe sur la question « sans NLA », celle
        // et jamais sur la sécurité standard.
        match sonder_tls(a).await {
            Ok(ReponseATls::StandardSeule) => {}
            Ok(ReponseATls::SaitFaireMieux) | Err(_) => {
                return Ok(Suite::Refuser(message_sans_nla_hors_offre()));
            }
        }
    }
    // Le consentement regarde l'épinglage :
    // - un hôte connu en TLS qui se dit soudain « standard seule » est la
    //   signature d'un abaissement par interception : refusé, sans question ;
    // - un accord mémorisé ne vaut que sous une épingle RSA (qui sera
    //   comparée à la clé présentée, voir `epinglage_standard`) : sans elle,
    //   la question est reposée ;
    // - seul un accord donné à l'instant autorise un premier contact.
    let cle = format!("{}:{}", a.host, a.port);
    let epingle = epingle(&cle).context("fichier de confiance illisible, connexion refusée")?;
    let epinglee = match epingle {
        Epingle::Tls(_) => return Ok(Suite::Refuser(message_connu_en_tls(&cle))),
        Epingle::Rsa(_) if a.securite_rdp_standard || a.securite_rdp_standard_memorisee => {
            return Ok(Suite::Standard);
        }
        // Un premier contact demande un accord donné à l'instant ET la clé
        // sur laquelle il porte : sans elle, l'accord épinglerait n'importe
        // quelle clé. On redemande.
        Epingle::Aucune if a.securite_rdp_standard && a.cle_rdp_standard.is_some() => {
            return Ok(Suite::Standard);
        }
        Epingle::Rsa(e) => Some(e),
        Epingle::Aucune => None,
    };
    // Il va falloir poser la question. Avant, on lit la clé du serveur : la
    // boîte dira sa taille si
    // elle est courte, l'accord portera sur elle, et un serveur qu'on
    // refuserait de toute façon (RC4 à 40 bits, clé changée) ne fait pas
    // poser de question.
    Ok(Suite::Refuser(match sonder_cle(a).await {
        Ok(sondee) => match epinglee {
            Some(attendue) if attendue != sondee.empreinte => {
                message_cle_rsa_changee(&cle, &sondee.empreinte, &attendue)
            }
            _ => message_standard_seule_pour(Some(&sondee)),
        },
        Err(refus) => refus,
    }))
}

/// Ce que la sonde a lu de la clé RSA du serveur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CleSondee {
    pub(crate) bits: usize,
    /// « rsa:<hex> », telle qu'elle serait épinglée.
    pub(crate) empreinte: String,
}

fn empreinte_rsa(cle: &crate::securite_standard::CleRsa) -> String {
    format!("{PREFIXE_RSA}{}", empreinte(&cle.octets_epingles()))
}

/// Sonde : lit la clé RSA du serveur sans rien lui confier.
///
/// Une connexion de plus, menée jusqu'à la réponse MCS du serveur (qui porte
/// son aléa et son certificat) puis abandonnée : rien de ce que le client
/// envoie jusque-là ne vient de l'utilisateur (ni nom, ni mot de passe, et
/// aucun canal n'est annoncé). L'échec est rendu sous la forme du message à
/// montrer : un chiffrement refusé (40 bits, aucun, FIPS) le dit lui-même.
async fn sonder_cle(a: &Args) -> std::result::Result<CleSondee, String> {
    use crate::securite_standard::{FluxStandard, Transcodeur};
    const ECHEC: &str = "Ce serveur a retenu l'ancienne sécurité RDP puis n'a pas présenté \
                         sa clé : réessayez, et si cela dure, voyez son journal.";
    let tcp = ouvrir_tcp(a).await.map_err(|e| format!("{e:#}"))?;
    let adresse = tcp.local_addr().map_err(|e| e.to_string())?;
    let mut config = build_config(a, None);
    config.standard_rdp_security = true;
    // Ni le nom de l'utilisateur dans le témoin de la requête, ni rien d'autre.
    config.request_data = Some(ironrdp::pdu::nego::NegoRequestData::cookie(
        "avash".to_owned(),
    ));
    let mut connector = connector::ClientConnector::new(config, adresse);
    let mut framed = ironrdp_tokio::TokioFramed::new(tcp);
    let should_upgrade = ironrdp_tokio::connect_begin(&mut framed, &mut connector)
        .await
        .map_err(|_| ECHEC.to_owned())?;
    let lue = std::sync::Arc::new(std::sync::Mutex::new(None));
    let depot = std::sync::Arc::clone(&lue);
    let transcodeur = Transcodeur::nouveau(
        // Aléa sans usage : la sonde s'arrête avant l'échange de clé.
        [0; crate::securite_standard::TAILLE_ALEA],
        Box::new(move |cle| {
            if let Ok(mut d) = depot.lock() {
                *d = Some(CleSondee {
                    bits: cle.bits(),
                    empreinte: empreinte_rsa(cle),
                });
            }
            // Toujours un refus : la sonde ne va pas plus loin.
            Err(String::new())
        }),
    );
    let flux = crate::tls_herite::Flux::Standard(Box::new(FluxStandard::nouveau(
        framed.into_inner_no_leftover(),
        transcodeur,
    )));
    let upgraded = ironrdp_tokio::mark_as_upgraded(should_upgrade, &mut connector);
    let mut framed = ironrdp_tokio::TokioFramed::new(flux);
    let mut net = ironrdp_tokio::reqwest::ReqwestNetworkClient::new();
    let issue = ironrdp_tokio::connect_finalize(
        upgraded,
        connector,
        &mut framed,
        &mut net,
        a.host.clone().into(),
        Vec::new(),
        None,
    )
    .await;
    if let Some(cle) = lue.lock().ok().and_then(|mut l| l.take()) {
        return Ok(cle);
    }
    match issue {
        Err(e) => Err(refus_standard(&e)
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| ECHEC.to_owned())),
        // Une session ouverte sans que la clé soit passée par l'épinglage :
        // impossible, et dans le doute on ne s'en sert pas.
        Ok(_) => Err(ECHEC.to_owned()),
    }
}

/// Refus d'une clé RSA qui n'est plus celle épinglée.
fn message_cle_rsa_changee(cle: &str, presentee: &str, attendue: &str) -> String {
    format!(
        "La clé RSA de {cle} a changé.\n\nEn sécurité RDP standard, cette clé est \
         tout ce qui distingue le serveur d'un imposteur : soit le serveur a été \
         réinstallé (sur un xrdp, /etc/xrdp/rsakeys.ini régénéré), soit quelqu'un \
         intercepte la connexion.\n\nEmpreinte présentée : {presentee}\nEmpreinte \
         attendue  : {attendue}\n\nVérifiez d'abord auprès de l'administrateur du \
         serveur ; ne touchez à la ligne « {cle} » de rdp_known_hosts qu'une fois le \
         changement confirmé."
    )
}

/// Refus d'un hôte connu en TLS qui prétend ne parler que la sécurité
/// standard. Sans marqueur, à dessein : l'interface ne doit rien proposer.
/// Et le message ne pousse pas à retirer la ligne, ce qui ouvrirait la voie
/// à celui qui intercepte.
fn message_connu_en_tls(cle: &str) -> String {
    format!(
        "Avash connaît {cle} avec un certificat TLS, épinglé lors d'une connexion \
         précédente, et ce serveur prétend maintenant ne parler que l'ancienne sécurité \
         RDP, sans TLS. Deux explications : le serveur a changé (réinstallation, ou TLS \
         cassé : sur un xrdp, une clé privée devenue illisible), ou quelqu'un intercepte \
         la connexion pour vous faire accepter un chiffrement faible. Avash refuse et ne \
         proposera pas de continuer. Vérifiez d'abord le serveur par un autre moyen (son \
         administrateur, son journal /var/log/xrdp.log) ; ne touchez à sa ligne de \
         rdp_known_hosts qu'une fois le changement confirmé de son côté."
    )
}

/// Épingle la clé RSA d'un serveur en sécurité standard, sous « rsa: ».
///
/// `premier_contact` : l'accord vient d'être donné, une clé jamais vue peut
/// être mémorisée. Sous un accord seulement mémorisé, non : la clé doit déjà
/// être épinglée et concorder.
fn epingler_cle_rsa(
    cle: &str,
    presentee: &str,
    premier_contact: bool,
    accordee: Option<&str>,
) -> Result<(), String> {
    let memorisee = epingle(cle)
        .map_err(|e| format!("fichier de confiance illisible, connexion refusée : {e:#}"))?;
    match memorisee {
        Epingle::Tls(_) => Err(message_connu_en_tls(cle)),
        Epingle::Rsa(m) if m == presentee => Ok(()),
        Epingle::Rsa(attendue) => Err(message_cle_rsa_changee(cle, presentee, &attendue)),
        // L'accord vient d'être donné, mais sur une clé que la boîte a
        // montrée : si le serveur en présente une autre maintenant, ce n'est
        // pas à elle que l'utilisateur a consenti.
        // Accord donné sans qu'aucune clé ait été montrée : il ne porte sur
        // rien, on repose la question.
        Epingle::Aucune if premier_contact && accordee.is_none() => Err(message_standard_seule()),
        Epingle::Aucune if premier_contact && accordee.is_some_and(|a| a != presentee) => {
            Err(format!(
                "La clé RSA que {cle} présente n'est pas celle sur laquelle portait votre \
                 accord : elle a changé entre la question et la connexion. Rien n'a été \
                 épinglé. Réessayez ; si cela se reproduit, quelqu'un intercepte \
                 peut-être la connexion."
            ))
        }
        Epingle::Aucune if premier_contact => memoriser_empreinte(cle, presentee)
            .map_err(|e| format!("mémorisation de la clé du serveur RDP : {e:#}")),
        // L'épingle a disparu : l'accord mémorisé ne vaut plus, on redemande.
        Epingle::Aucune => Err(message_standard_seule()),
    }
}

/// L'épinglage de la clé RSA d'un serveur en sécurité standard, tel que le
/// transcodeur l'appelle à la réception de la réponse MCS.
fn epinglage_standard(a: &Args) -> crate::securite_standard::Epinglage {
    let (cle, premier_contact) = (format!("{}:{}", a.host, a.port), a.securite_rdp_standard);
    let accordee = a.cle_rdp_standard.clone();
    Box::new(move |rsa| {
        epingler_cle_rsa(
            &cle,
            &empreinte_rsa(rsa),
            premier_contact,
            accordee.as_deref(),
        )
    })
}

/// Cherche, dans une chaîne de causes, un refus motivé du transcodeur. Il
/// voyage dans une erreur d'entrée-sortie, elle-même enveloppée par IronRDP.
fn refus_standard(e: &(dyn std::error::Error + 'static)) -> Option<String> {
    use crate::securite_standard::Refus;
    let mut courant = Some(e);
    while let Some(c) = courant {
        if let Some(r) = c.downcast_ref::<Refus>() {
            return Some(r.0.clone());
        }
        if let Some(r) = c
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::get_ref)
            .and_then(|i| i.downcast_ref::<Refus>())
        {
            return Some(r.0.clone());
        }
        courant = c.source();
    }
    None
}

/// Message d'une coupure PENDANT l'authentification réseau (NLA).
///
/// Rien ne prouve alors que les identifiants ont été acceptés : un serveur
/// ancien (Windows 7, Server 2008 R2 et 2012, dont CredSSP n'a pas de code
/// d'erreur) coupe ainsi sur un mot de passe faux. Ni reprise, ni mémorisation
/// du canal graphique : rejouer présenterait le même mot de passe une seconde
/// fois, et rapprocherait le compte de son verrouillage.
pub const COUPURE_PENDANT_NLA: &str = "Le serveur a coupé la connexion pendant \
    l'authentification réseau (NLA), sans dire pourquoi. Le plus souvent, le nom \
    d'utilisateur ou le mot de passe est refusé par un serveur ancien, qui coupe \
    au lieu de répondre ; sinon, l'authentification n'a pas pu aboutir de son côté \
    (son journal de sécurité le dira). Vérifiez vos identifiants avant de \
    réessayer.";

/// Étape de la fin de séquence où la connexion a échoué.
#[derive(Debug)]
pub(crate) enum EchecFinal {
    /// Pendant CredSSP : les identifiants n'ont pas été acceptés.
    Credssp(connector::ConnectorError),
    /// Après CredSSP (licence, capacités, activation), ou sans CredSSP.
    Suite(connector::ConnectorError),
}

/// `connect_finalize` d'ironrdp-async, déroulé ici en deux temps pour savoir
/// où l'échec a eu lieu : CredSSP d'abord, s'il est retenu, puis le reste de
/// la séquence. La bibliothèque ne distingue pas les deux, or une coupure
/// pendant CredSSP ne prouve rien des identifiants, et une coupure après, si.
/// Même enchaînement que la version 0.10 de la bibliothèque, sans Kerberos
/// (qu'Avash ne configure pas).
pub(crate) async fn finaliser<S>(
    mut connector: connector::ClientConnector,
    framed: &mut ironrdp_tokio::Framed<S>,
    net: &mut impl ironrdp_tokio::NetworkClient,
    serveur: connector::ServerName,
    cle_publique: Vec<u8>,
) -> std::result::Result<connector::ConnectionResult, EchecFinal>
where
    S: ironrdp_tokio::FramedRead + ironrdp_tokio::FramedWrite,
{
    let mut buf = ironrdp::core::WriteBuf::new();
    if connector.should_perform_credssp() {
        credssp(&mut connector, framed, net, &mut buf, serveur, cle_publique)
            .await
            .map_err(EchecFinal::Credssp)?;
    }
    loop {
        ironrdp_tokio::single_sequence_step(framed, &mut connector, &mut buf)
            .await
            .map_err(EchecFinal::Suite)?;
        if let connector::ClientConnectorState::Connected { result } = connector.state {
            return Ok(result);
        }
    }
}

/// L'échange CredSSP (NLA), tel qu'ironrdp-async 0.10 le joue.
async fn credssp<S>(
    connector: &mut connector::ClientConnector,
    framed: &mut ironrdp_tokio::Framed<S>,
    net: &mut impl ironrdp_tokio::NetworkClient,
    buf: &mut ironrdp::core::WriteBuf,
    serveur: connector::ServerName,
    cle_publique: Vec<u8>,
) -> connector::ConnectorResult<()>
where
    S: ironrdp_tokio::FramedRead + ironrdp_tokio::FramedWrite,
{
    use connector::credssp::CredsspSequence;
    use connector::sspi::generator::GeneratorState;
    use connector::ConnectorErrorExt as _;
    use ironrdp_tokio::FramedWrite as _;
    let connector::ClientConnectorState::Credssp { selected_protocol } = connector.state else {
        return Err(connector::ConnectorError::general(
            "état du connecteur incompatible avec CredSSP",
        ));
    };
    crate::presse_papiers::PAR_NLA.store(true, std::sync::atomic::Ordering::Relaxed);
    let (mut sequence, mut ts_request) = CredsspSequence::init(
        connector.config.credentials.clone(),
        connector.config.domain.as_deref(),
        selected_protocol,
        serveur,
        cle_publique,
        None,
    )?;
    loop {
        let etat_client = {
            let mut generateur = sequence.process_ts_request(ts_request);
            let mut etat = generateur.start();
            loop {
                match etat {
                    GeneratorState::Suspended(requete) => {
                        let reponse = net.send(&requete).await?;
                        etat = generateur.resume(Ok(reponse));
                    }
                    GeneratorState::Completed(fin) => {
                        break fin.map_err(|e| {
                            connector::ConnectorError::new(
                                "CredSSP",
                                connector::ConnectorErrorKind::Credssp(e),
                            )
                        })?;
                    }
                }
            }
        };
        buf.clear();
        let ecrit = sequence.handle_process_result(etat_client, buf)?;
        if let Some(n) = ecrit.size() {
            framed
                .write_all(&buf[..n])
                .await
                .map_err(|e| connector::ConnectorError::custom("write all", e))?;
        }
        let Some(indice) = sequence.next_pdu_hint() else {
            break;
        };
        let pdu = framed
            .read_by_hint(indice)
            .await
            .map_err(|e| connector::ConnectorError::custom("read frame by hint", e))?;
        match sequence.decode_server_message(&pdu)? {
            Some(suivante) => ts_request = suivante,
            None => break,
        }
    }
    connector.mark_credssp_as_done();
    Ok(())
}

/// L'erreur à rendre pour un échec de la fin de séquence TLS.
///
/// Seule une fermeture APRÈS CredSSP (ou sans CredSSP) devient
/// [`FermeeApresAuthentification`], le marqueur qui fait reprendre avec le
/// canal graphique. Pendant CredSSP, une coupure reçoit un message neutre.
pub(crate) fn erreur_de_finalisation(echec: EchecFinal) -> anyhow::Error {
    let (pendant_credssp, e) = match echec {
        EchecFinal::Credssp(e) => (true, e),
        EchecFinal::Suite(e) => (false, e),
    };
    let texte = chaine_des_causes(&e);
    if pendant_credssp {
        if est_coupure(&texte) {
            anyhow::anyhow!("{COUPURE_PENDANT_NLA}")
        } else {
            anyhow::Error::new(e).context("authentification réseau (NLA)")
        }
    } else if session_close_par_le_serveur(&texte) {
        // Marqueur distinct : c'est le SEUL échec qui justifie de reprendre
        // avec le canal graphique (voir `FermeeApresAuthentification`).
        anyhow::Error::new(FermeeApresAuthentification(
            "Le serveur a accepté vos identifiants puis a mis fin à la session \
             avant de l'ouvrir. L'authentification n'est pas en cause : c'est \
             côté serveur que la session ne démarre pas, et il ne dit pas \
             pourquoi. Sur un hôte Linux, son journal le dira, \
             /var/log/xrdp-sesman.log."
                .to_owned(),
        ))
    } else {
        anyhow::Error::new(e).context("fin de la séquence de connexion")
    }
}

pub(crate) async fn connect(
    a: &Args,
    clip_backend: ClipBackend,
    son: Option<crate::son::SonBackend>,
    disque: Option<crate::disque::DisqueBackend>,
    redirection: Option<&ironrdp::session::redirection::Redirection>,
    graphique: egfx::Politique,
) -> Result<(
    connector::ConnectionResult,
    ironrdp_tokio::TokioFramed<crate::tls_herite::Flux>,
    egfx::CanalPartage,
    egfx::FilePartagee,
)> {
    let tcp = ouvrir_tcp(a).await?;
    let client_addr = tcp.local_addr()?;
    let mut framed = ironrdp_tokio::TokioFramed::new(tcp);
    // Canal Display Control (DVC) : permet le redimensionnement natif du
    // bureau distant (le serveur re-rend à la nouvelle résolution).
    let mut dvc = DrdynvcClient::new()
        .with_dynamic_channel(DisplayControlClient::new(|_caps| Ok(Vec::new())));
    // Le canal graphique n'est offert qu'aux serveurs qui ont montré n'en avoir
    // pas d'autre : l'accepter suffit à faire taire un serveur Windows. Voir
    // `egfx::Politique`. Il passe par un écouteur, pour être rouvert après une
    // fermeture (voir `egfx::Ecouteur`).
    let (canal_egfx, file_egfx) = if graphique == egfx::Politique::Accepter {
        egfx::Egfx::brancher(&mut dvc)
    } else {
        Default::default()
    };
    let mut connector = connector::ClientConnector::new(build_config(a, redirection), client_addr)
        .with_static_channel(dvc)
        // Canal CLIPRDR : presse-papiers partagé poste <-> bureau distant (texte).
        .with_static_channel(CliprdrClient::with_all_config(
            Box::new(clip_backend),
            std::time::Duration::from_secs(60),
            std::time::Duration::from_secs(2 * 60 * 60),
            crate::fichiers::DELAI_MORCEAU,
        ));
    // Canal RDPSND : le son du distant, joué par la webview. Pas annoncé quand
    // l'utilisateur l'a coupé (--sans-son) : un canal absent ne coûte rien au
    // serveur, un canal muet lui ferait encoder pour personne.
    if let Some(son) = son {
        connector =
            connector.with_static_channel(ironrdp::rdpsnd::client::Rdpsnd::new(Box::new(son)));
    }
    // Canal RDPDR : le dossier partagé, servi comme lecteur « Avash ». Un
    // lecteur est un périphérique « après ouverture de session » : le canal
    // l'annonce de lui-même quand le serveur dit l'utilisateur connecté.
    if let Some(disque) = disque {
        connector = connector.with_static_channel(
            ironrdp::rdpdr::Rdpdr::new(Box::new(disque), "avash-rdp".to_owned()).with_drives(Some(
                vec![(
                    crate::disque::LECTEUR_ID,
                    crate::disque::LECTEUR_NOM.to_owned(),
                )],
            )),
        );
    }
    let should_upgrade = match ironrdp_tokio::connect_begin(&mut framed, &mut connector).await {
        Ok(v) => v,
        // Le serveur retient l'ancienne sécurité RDP (chiffrement RC4, aucune
        // authentification du serveur). Trois garde-fous avant de la parler :
        //
        // 1. le serveur doit la retenir même quand TLS lui est offert. Notre
        //    offre ordinaire ne porte que NLA, et un xrdp en `negotiate` y
        //    répond par la sécurité standard alors qu'il sait faire TLS :
        //    celui-là reçoit la question « sans NLA », jamais RC4 ;
        // 2. l'utilisateur doit l'avoir acceptée (`--securite-rdp-standard`) ;
        //    sinon on remonte un marqueur, et l'interface pose la question ;
        // 3. la clé RSA du serveur est épinglée (voir `connecter_standard`).
        Err(e) if standard_retenue(&e) => match devant_un_serveur_standard(a).await? {
            Suite::Refuser(message) => anyhow::bail!("{message}"),
            Suite::Standard => {
                return connecter_standard(a, connector, canal_egfx, file_egfx).await;
            }
        },
        // Le serveur a refusé la négociation alors que nous n'annoncions que
        // NLA : il ne sait pas le faire (un xrdp sans module PAM, par exemple).
        // Le choix revient à l'utilisateur : on remonte un marqueur que
        // l'interface reconnaît pour poser la question.
        Err(e)
            if !a.sans_nla && matches!(e.kind(), connector::ConnectorErrorKind::Negotiation(_)) =>
        {
            anyhow::bail!(
                "{NLA_INDISPONIBLE} Ce serveur n'accepte pas l'authentification \
                 réseau (NLA) et exige un simple canal TLS."
            );
        }
        // Le serveur ne refuse pas la négociation : il choisit un protocole
        // que nous n'avions pas proposé (un xrdp en `security_layer=negotiate`
        // sans NLA, face à une offre sans SSL). IronRDP le remonte en erreur
        // générique, hors de la règle `Negotiation(_)` : même question ici.
        Err(e) if !a.sans_nla && selection_hors_offre(&chaine_des_causes(&e)) => {
            anyhow::bail!(
                "{NLA_INDISPONIBLE} Ce serveur n'accepte pas l'authentification \
                 réseau (NLA) : il a répondu par un autre protocole que ceux \
                 qu'Avash proposait."
            );
        }
        // Coupure brutale pendant la négociation (`os error 10054` sous
        // Windows). Un serveur qui ferme sans répondre ne sait le plus souvent
        // pas faire NLA : même question que pour un refus explicite.
        Err(e) if !a.sans_nla && coupure_brutale(&e) => {
            anyhow::bail!(
                "{NLA_INDISPONIBLE} Ce serveur a fermé la connexion sans répondre \
                 à la négociation. C'est le comportement de serveurs qui n'acceptent \
                 pas l'authentification réseau (NLA), mais un pare-feu ou un service \
                 qui n'est pas du RDP donneraient la même chose."
            );
        }
        Err(e) if coupure_brutale(&e) => {
            anyhow::bail!(
                "Ce serveur a fermé la connexion sans répondre. Vérifiez que le \
                 service RDP écoute bien sur ce port et qu'aucun pare-feu ne s'y \
                 oppose."
            );
        }
        Err(e) => return Err(e).context("début de connexion"),
    };
    let initial = framed.into_inner_no_leftover();
    // Deux piles pour monter le canal chiffré. rustls par défaut ; celle du
    // système sur `--tls-herite`, décision explicite de l'utilisateur pour un
    // serveur qui n'offre que des suites TLS anciennes (voir `tls_herite`).
    // Une rupture pendant TLS, après une négociation acceptée, ne se règle pas
    // en renonçant à NLA (ce repli passe aussi par TLS) : le message dit ce
    // qu'il reste à essayer.
    let (mut upgraded_stream, cert) = if a.tls_herite {
        crate::tls_herite::monter(initial, &a.host)
            .await
            .map_err(|e| {
                if est_coupure(&format!("{e:#}"))
                    || crate::tls_herite::coupure_de_la_pile_systeme(&e)
                {
                    anyhow::anyhow!("{}", crate::tls_herite::message_coupure(true))
                } else {
                    e.context("passage TLS hérité")
                }
            })?
    } else {
        match crate::tls_epingle::monter(initial, &a.host).await {
            Ok((flux, cert)) => (crate::tls_herite::Flux::Moderne(Box::new(flux)), cert),
            Err(e) if est_coupure(&chaine_des_causes(&e)) => {
                anyhow::bail!("{}", crate::tls_herite::message_coupure(false));
            }
            Err(e) => {
                if let Some(dit) = crate::tls_epingle::explication(&e) {
                    anyhow::bail!("{dit}");
                }
                return Err(anyhow::Error::new(e).context("passage TLS"));
            }
        }
    };
    let pubkey = server_public_key(&cert)?;

    // TOFU sur le certificat, AVANT CredSSP : c'est CredSSP qui transmet les
    // identifiants. Vérifier après reviendrait à les avoir déjà livrés.
    epingler_certificat(&a.host, a.port, &pubkey)?;

    // `mark_as_upgraded` ne fait AUCUNE E/S : il ne fait qu'avancer la machine
    // d'états (EnhancedSecurityUpgrade -> Credssp si le serveur a retenu
    // HYBRID|HYBRID_EX, sinon BasicSettings). On le fait donc AVANT de décider de
    // RDSTLS, pour pouvoir interroger `should_perform_credssp()`.
    let upgraded = ironrdp_tokio::mark_as_upgraded(should_upgrade, &mut connector);

    // Connexion redirigée : RDSTLS ne se joue que si le serveur d'arrivée ne
    // réclame pas CredSSP, et APRÈS la vérification du certificat : il transporte
    // des identifiants, les livrer à un serveur non vérifié annulerait la
    // protection qu'on vient d'appliquer.
    //
    // Le connecteur porté annonce RDSTLS en plus de HYBRID|HYBRID_EX et le
    // serveur tranche. S'il retient HYBRID, jouer RDSTLS bloquerait les deux
    // côtés (chacun attend l'autre) : `should_perform_credssp()` reflète ce
    // choix une fois `mark_as_upgraded` passé.
    if let Some(r) = redirection {
        if !connector.should_perform_credssp() {
            rdstls_authentifier(&mut upgraded_stream, r).await?;
        }
    }

    let mut framed = ironrdp_tokio::TokioFramed::new(upgraded_stream);
    let mut net = ironrdp_tokio::reqwest::ReqwestNetworkClient::new();
    // `upgraded` ne porte rien : c'est le jeton de l'étape franchie, que
    // `finaliser` n'exige pas (il vérifie lui-même l'état du connecteur).
    let _ = upgraded;
    let result = finaliser(
        connector,
        &mut framed,
        &mut net,
        a.host.clone().into(),
        pubkey,
    )
    .await
    .map_err(erreur_de_finalisation)?;
    Ok((result, framed, canal_egfx, file_egfx))
}

/// Rejoint un serveur en sécurité RDP standard, sur consentement.
///
/// Nouvelle connexion TCP (la précédente est morte avec la négociation
/// refusée), offre vide (PROTOCOL_RDP), pas de montée TLS : le transcodeur
/// (`securite_standard`) se pose sur la socket et chiffre à la place.
///
/// La clé RSA du serveur est épinglée comme l'est un certificat TLS, sous la
/// même entrée « hôte:port » : au premier contact elle est mémorisée, ensuite
/// une clé différente est refusée. Ce mode n'authentifie pas le serveur ;
/// l'épinglage est tout ce qui sépare la deuxième connexion d'un imposteur.
/// Et un serveur déjà rejoint en TLS porte une empreinte de certificat, que
/// la clé RSA ne peut pas égaler : il est refusé ici, ce qui ferme
/// l'abaissement d'un serveur connu par quelqu'un qui falsifierait sa
/// négociation.
async fn connecter_standard(
    a: &Args,
    mut connector: connector::ClientConnector,
    canal_egfx: egfx::CanalPartage,
    file_egfx: egfx::FilePartagee,
) -> Result<(
    connector::ConnectionResult,
    ironrdp_tokio::TokioFramed<crate::tls_herite::Flux>,
    egfx::CanalPartage,
    egfx::FilePartagee,
)> {
    use crate::securite_standard::{FluxStandard, Transcodeur};
    let tcp = ouvrir_tcp(a).await?;
    connector.config.standard_rdp_security = true;
    connector.state = connector::ClientConnectorState::ConnectionInitiationSendRequest;
    let mut framed = ironrdp_tokio::TokioFramed::new(tcp);
    let should_upgrade = ironrdp_tokio::connect_begin(&mut framed, &mut connector)
        .await
        .map_err(|e| {
            // Le serveur a changé d'avis entre deux connexions : on ne
            // devine pas, on le dit.
            anyhow::anyhow!(
                "Ce serveur n'a pas confirmé la sécurité RDP standard qu'il venait de \
                 retenir : {}",
                chaine_des_causes(&e)
            )
        })?;
    let tcp = framed.into_inner_no_leftover();
    let transcodeur = Transcodeur::nouveau(
        rand::random::<[u8; crate::securite_standard::TAILLE_ALEA]>(),
        epinglage_standard(a),
    );
    let flux = crate::tls_herite::Flux::Standard(Box::new(FluxStandard::nouveau(tcp, transcodeur)));
    let upgraded = ironrdp_tokio::mark_as_upgraded(should_upgrade, &mut connector);
    let mut framed = ironrdp_tokio::TokioFramed::new(flux);
    let mut net = ironrdp_tokio::reqwest::ReqwestNetworkClient::new();
    let result = ironrdp_tokio::connect_finalize(
        upgraded,
        connector,
        &mut framed,
        &mut net,
        a.host.clone().into(),
        // Clé publique du serveur : ne sert qu'à CredSSP, absent de ce mode.
        Vec::new(),
        None,
    )
    .await
    .map_err(|e| {
        if let Some(refus) = refus_standard(&e) {
            return anyhow::anyhow!("{refus}");
        }
        let texte = chaine_des_causes(&e);
        if session_close_par_le_serveur(&texte) {
            // Ici, pas d'authentification préalable : le serveur a coupé
            // pendant l'échange de clé ou à l'ouverture de session.
            anyhow::anyhow!(
                "Le serveur a mis fin à la connexion pendant l'ouverture de la session \
                 en sécurité RDP standard. Son journal dira pourquoi (sur un hôte Linux, \
                 /var/log/xrdp.log et /var/log/xrdp-sesman.log)."
            )
        } else {
            anyhow::Error::new(e).context("fin de la séquence de connexion (sécurité RDP standard)")
        }
    })?;
    // Dit à chaque session, pour le journal de diagnostic de l'interface.
    eprintln!("{SESSION_STANDARD}");
    Ok((result, framed, canal_egfx, file_egfx))
}

/// Ligne que le processus écrit quand la session ouverte est en sécurité RDP
/// standard. L'interface la cherche pour afficher son avertissement permanent.
pub const SESSION_STANDARD: &str =
    "sécurité RDP standard : session chiffrée en RC4, serveur non authentifié";

/// Nombre de connexions successives tolérées pour une seule ouverture de
/// session. Quatre suffisent au pire cas connu : connexion, redirection, reprise
/// avec le canal graphique, redirection de nouveau. La marge est là pour ne pas
/// transformer un serveur inhabituel en échec ; la borne, pour qu'un serveur qui
/// redirige en rond ne nous y entraîne pas.
pub const TOURS_MAX: usize = 6;

#[cfg(test)]
mod tests_negociation {
    use super::build_config;
    use crate::args::parse_args_de;

    /// Par défaut, seul NLA est annoncé : un serveur qui ne sait pas le faire
    /// doit échouer la négociation, pas obtenir le mot de passe dans un canal
    /// TLS sans s'être authentifié.
    #[test]
    fn par_defaut_seul_nla_est_annonce() {
        let a = parse_args_de(&["--host", "x", "-u", "u"], "p").unwrap();
        let c = build_config(&a, None);
        assert!(
            !c.enable_tls,
            "SSL annoncé : le repli de NLA vers TLS redevient possible"
        );
        assert!(c.enable_credssp);
    }

    /// `--sans-nla` rétablit l'annonce de SSL, sur décision explicite de
    /// l'utilisateur : on annonce les deux, NLA reste préféré.
    #[test]
    fn sans_nla_annonce_les_deux_sans_renoncer_a_nla() {
        let a = parse_args_de(&["--host", "x", "-u", "u", "--sans-nla"], "p").unwrap();
        let c = build_config(&a, None);
        assert!(c.enable_tls);
        assert!(
            c.enable_credssp,
            "NLA doit rester préféré quand le serveur sait le faire"
        );
    }
}

#[cfg(test)]
mod tests_selection_du_serveur {
    use super::{securite_standard_seule, selection_hors_offre};

    /// Message exact d'IronRDP face à un xrdp en `security_layer=negotiate`.
    const XRDP: &str = "début de connexion Caused by: [Initiation] reason: client advertised \
                        HYBRID | HYBRID_EX, but server selected STANDARD_RDP_SECURITY";

    #[test]
    fn un_xrdp_qui_retient_la_securite_standard_est_reconnu() {
        assert!(selection_hors_offre(XRDP));
        assert!(securite_standard_seule(XRDP));
    }

    #[test]
    fn un_autre_protocole_hors_offre_n_est_pas_la_securite_standard() {
        let t = "client advertised HYBRID | HYBRID_EX, but server selected SSL";
        assert!(selection_hors_offre(t));
        assert!(!securite_standard_seule(t));
    }

    #[test]
    fn une_erreur_sans_rapport_n_est_pas_une_selection() {
        assert!(!selection_hors_offre("CredSSP … STATUS_LOGON_FAILURE"));
        assert!(!securite_standard_seule("os error 10054"));
    }
}

#[cfg(test)]
mod tests_securite_standard {
    use super::{
        build_config, devant_un_serveur_standard, epinglage_standard, juger_reponse_a_tls,
        message_standard_seule, refus_standard, sonder_tls, standard_retenue, ReponseATls, Suite,
        NLA_INDISPONIBLE,
    };
    use crate::args::parse_args_de;
    use crate::securite_standard::{Refus, MARQUEUR};
    use ironrdp::connector::{ConnectorError, ConnectorErrorKind, NegotiationFailure};
    use ironrdp::pdu::nego::{ConnectionConfirm, FailureCode, ResponseFlags, SecurityProtocol};

    /// Le message du refus par défaut porte le marqueur, dit ce que le mode
    /// coûte et nomme le vrai remède (clé privée TLS d'xrdp lisible par le
    /// service), sans laisser croire que `negotiate` suffit.
    #[test]
    fn le_refus_par_defaut_explique_et_nomme_le_remede() {
        let m = message_standard_seule();
        assert!(m.starts_with(MARQUEUR), "{m}");
        assert!(!m.contains(NLA_INDISPONIBLE));
        for attendu in [
            "RC4",
            "non authentifié",
            "Cannot read private key file",
            "adduser xrdp ssl-cert",
            "security_layer=rdp",
            "`negotiate` ou `tls`",
        ] {
            assert!(m.contains(attendu), "{attendu:?} absent de {m:?}");
        }
        assert!(!m.contains("qu'Avash refuse"), "l'ancien refus sans issue");
        assert!(
            !m.contains("  "),
            "espaces doubles : continuation de ligne ratée"
        );
    }

    /// L'offre initiale ne porte jamais la sécurité standard, quelles que
    /// soient les options : elle n'est demandée qu'après que le serveur l'a
    /// retenue (`connecter_standard`).
    #[test]
    fn l_offre_initiale_ne_demande_jamais_la_securite_standard() {
        for options in [
            &["--host", "x", "-u", "u", "--securite-rdp-standard"][..],
            &[
                "--host",
                "x",
                "-u",
                "u",
                "--securite-rdp-standard",
                "--sans-nla",
            ][..],
        ] {
            let a = parse_args_de(options, "p").unwrap();
            assert!(a.securite_rdp_standard);
            let c = build_config(&a, None);
            assert!(!c.standard_rdp_security);
            assert!(c.enable_credssp, "NLA reste offert");
        }
        // Et sans le drapeau, rien n'est consenti.
        let a = parse_args_de(
            &["--host", "x", "-u", "u", "--sans-nla", "--tls-herite"],
            "p",
        )
        .unwrap();
        assert!(!a.securite_rdp_standard);
    }

    #[test]
    fn un_serveur_qui_retient_tls_ou_nla_n_est_jamais_abaisse() {
        let reponse = |protocol| ConnectionConfirm::Response {
            flags: ResponseFlags::empty(),
            protocol,
        };
        assert_eq!(
            juger_reponse_a_tls(&reponse(SecurityProtocol::SSL)),
            ReponseATls::SaitFaireMieux
        );
        assert_eq!(
            juger_reponse_a_tls(&reponse(SecurityProtocol::HYBRID)),
            ReponseATls::SaitFaireMieux
        );
        assert_eq!(
            juger_reponse_a_tls(&reponse(SecurityProtocol::empty())),
            ReponseATls::StandardSeule
        );
        // Un refus qui exige davantage n'autorise pas à offrir moins.
        for code in [
            FailureCode::SSL_REQUIRED_BY_SERVER,
            FailureCode::HYBRID_REQUIRED_BY_SERVER,
            FailureCode::INCONSISTENT_FLAGS,
        ] {
            assert_eq!(
                juger_reponse_a_tls(&ConnectionConfirm::Failure { code }),
                ReponseATls::SaitFaireMieux
            );
        }
        for code in [
            FailureCode::SSL_NOT_ALLOWED_BY_SERVER,
            FailureCode::SSL_CERT_NOT_ON_SERVER,
        ] {
            assert_eq!(
                juger_reponse_a_tls(&ConnectionConfirm::Failure { code }),
                ReponseATls::StandardSeule
            );
        }
    }

    #[test]
    fn le_refus_de_tls_d_un_windows_vaut_securite_standard() {
        let refus = |code: FailureCode| {
            ConnectorError::new(
                "negotiation failure",
                ConnectorErrorKind::Negotiation(NegotiationFailure::from(code)),
            )
        };
        assert!(standard_retenue(&refus(
            FailureCode::SSL_NOT_ALLOWED_BY_SERVER
        )));
        assert!(standard_retenue(&refus(
            FailureCode::SSL_CERT_NOT_ON_SERVER
        )));
        assert!(!standard_retenue(&refus(
            FailureCode::HYBRID_REQUIRED_BY_SERVER
        )));
        assert!(!standard_retenue(&refus(
            FailureCode::SSL_REQUIRED_BY_SERVER
        )));
    }

    /// Le refus motivé du transcodeur voyage dans une erreur d'entrée-sortie,
    /// qu'IronRDP enveloppe : on le retrouve pour l'afficher tel quel.
    #[test]
    fn le_refus_du_transcodeur_se_retrouve_dans_la_chaine_de_causes() {
        let io = std::io::Error::other(Refus("chiffrement à 40 bits".to_owned()));
        assert_eq!(
            refus_standard(&io).as_deref(),
            Some("chiffrement à 40 bits")
        );
        let enveloppe = ConnectorError::new("lecture", ConnectorErrorKind::Custom).with_source(io);
        assert_eq!(
            refus_standard(&enveloppe).as_deref(),
            Some("chiffrement à 40 bits")
        );
        let autre = std::io::Error::other("coupure");
        assert_eq!(refus_standard(&autre), None);
    }

    /// Ce qu'un faux serveur fait d'une connexion.
    #[derive(Clone)]
    pub(super) enum Jeu {
        /// Répond à la négociation par cette sélection, puis raccroche.
        Selection(u32),
        /// Raccroche sans répondre.
        Coupure,
        /// Répond à la négociation (sélection vide), puis à la requête MCS
        /// par ces octets.
        Mcs(Vec<u8>),
    }

    /// Faux serveur à scénario : la n-ième connexion reçoit le n-ième jeu.
    /// Rend le port et une tâche qui dit combien de connexions sont venues.
    pub(super) async fn serveur_scripte(
        jeux: Vec<Jeu>,
    ) -> (String, tokio::task::JoinHandle<usize>) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        async fn tpkt(s: &mut tokio::net::TcpStream) -> Option<Vec<u8>> {
            let mut entete = [0u8; 4];
            s.read_exact(&mut entete).await.ok()?;
            let mut corps =
                vec![0u8; usize::from(u16::from_be_bytes([entete[2], entete[3]])).checked_sub(4)?];
            s.read_exact(&mut corps).await.ok()?;
            Some(corps)
        }
        fn confirmation(selection: u32) -> Vec<u8> {
            let mut r = vec![0x03, 0, 0, 19, 0x0e, 0xd0, 0, 0, 0x12, 0x34, 0, 2, 0, 8, 0];
            r.extend_from_slice(&selection.to_le_bytes());
            r
        }
        let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = ecoute.local_addr().unwrap().port().to_string();
        let tache = tokio::spawn(async move {
            let mut venues = 0;
            for jeu in jeux {
                // Deux secondes sans visite : le scénario s'arrête là, et le
                // test lit combien de connexions sont réellement venues.
                let Ok(Ok((mut s, _))) =
                    tokio::time::timeout(std::time::Duration::from_secs(2), ecoute.accept()).await
                else {
                    break;
                };
                venues += 1;
                match jeu {
                    Jeu::Coupure => {}
                    Jeu::Selection(selection) => {
                        if tpkt(&mut s).await.is_some() {
                            let _ = s.write_all(&confirmation(selection)).await;
                        }
                    }
                    Jeu::Mcs(reponse) => {
                        if tpkt(&mut s).await.is_some() {
                            let _ = s.write_all(&confirmation(0)).await;
                            if tpkt(&mut s).await.is_some() {
                                let _ = s.write_all(&reponse).await;
                                // Laisse au client le temps de lire avant la fermeture.
                                let _ = tpkt(&mut s).await;
                            }
                        }
                    }
                }
            }
            venues
        });
        (port, tache)
    }

    /// Un accord donné à l'instant, sur la clé que la boîte a montrée.
    fn accord_frais(port: &str, graine: &[u8]) -> crate::args::Args {
        let montree = super::empreinte_rsa(&rsa(graine));
        arguments(
            port,
            &["--securite-rdp-standard", "--cle-rdp-standard", &montree],
        )
    }

    /// Une clé RSA de fantaisie, distincte par sa graine : l'épinglage ne
    /// regarde que son empreinte.
    fn rsa(graine: &[u8]) -> crate::securite_standard::CleRsa {
        crate::securite_standard::CleRsa {
            module: graine.to_vec(),
            exposant: vec![1, 0, 1],
        }
    }

    fn arguments(port: &str, options: &[&str]) -> crate::args::Args {
        let mut v = vec!["--host", "127.0.0.1", "--port", port, "-u", "essai"];
        v.extend_from_slice(options);
        parse_args_de(&v, "p").unwrap()
    }

    /// Le câblage de la sonde. Face à un serveur qui ne
    /// retient la sécurité standard que devant une offre NLA seule, c'est la
    /// question « sans NLA » qui sort, consentement ou non ; face à un serveur
    /// qui la retient même devant TLS, le refus marqué sans consentement, et
    /// la connexion avec.
    #[tokio::test]
    async fn la_sonde_decide_entre_sans_nla_refus_marque_et_connexion() {
        // La décision lit le fichier de confiance : jamais celui du poste.
        let _bac = crate::empreintes::BacAvashHome::poser("rdp-standard-sonde");
        for options in [&[][..], &["--securite-rdp-standard"][..]] {
            let (port, tache) = serveur_scripte(vec![Jeu::Selection(1)]).await;
            let suite = devant_un_serveur_standard(&arguments(&port, options))
                .await
                .unwrap();
            let Suite::Refuser(m) = suite else {
                panic!("un serveur capable de TLS a été promis à RC4");
            };
            assert!(
                m.starts_with(NLA_INDISPONIBLE) && !m.contains(MARQUEUR),
                "{m}"
            );
            assert_eq!(tache.await.unwrap(), 1);
        }
        let (port, _tache) =
            serveur_scripte(vec![Jeu::Selection(0), Jeu::Mcs(reponse_mcs_512())]).await;
        let suite = devant_un_serveur_standard(&arguments(&port, &[]))
            .await
            .unwrap();
        assert!(matches!(suite, Suite::Refuser(m) if m.starts_with(MARQUEUR)));
        // Sous « sans NLA », TLS était déjà dans l'offre : pas de sonde TLS,
        // seulement la lecture de la clé avant la question.
        let (port, tache) = serveur_scripte(vec![Jeu::Mcs(reponse_mcs_512())]).await;
        let suite = devant_un_serveur_standard(&arguments(&port, &["--sans-nla"]))
            .await
            .unwrap();
        assert!(matches!(suite, Suite::Refuser(m) if m.starts_with(MARQUEUR)));
        assert_eq!(
            tache.await.unwrap(),
            1,
            "une seule connexion : la lecture de la clé"
        );
        // Avec l'accord donné à l'instant, plus rien à sonder : on se connecte.
        let (port, tache) = serveur_scripte(vec![Jeu::Selection(0)]).await;
        let frais = accord_frais(&port, b"cle du serveur");
        assert_eq!(
            devant_un_serveur_standard(&frais).await.unwrap(),
            Suite::Standard
        );
        assert_eq!(tache.await.unwrap(), 1);
    }

    /// Un xrdp « negotiate » répond « standard » à l'offre NLA seule. Si la
    /// sonde échoue (coupure, limite de connexions, délai), la question
    /// « sans NLA » sort quand même, jamais la sécurité standard.
    #[tokio::test]
    async fn une_sonde_qui_echoue_laisse_la_question_sans_nla() {
        for options in [&[][..], &["--securite-rdp-standard"][..]] {
            let (port, tache) = serveur_scripte(vec![Jeu::Coupure]).await;
            let suite = devant_un_serveur_standard(&arguments(&port, options))
                .await
                .expect("un échec de sonde n'est pas une erreur brute");
            let Suite::Refuser(m) = suite else {
                panic!("sonde en échec : la sécurité standard ne doit pas être retenue");
            };
            assert!(
                m.starts_with(NLA_INDISPONIBLE) && !m.contains(MARQUEUR),
                "{m}"
            );
            assert_eq!(tache.await.unwrap(), 1);
        }
    }

    /// Une empreinte de certificat TLS, telle que `epingler_certificat`
    /// l'écrit : soixante-quatre chiffres hexadécimaux, sans préfixe.
    const EMPREINTE_TLS: &str = "3f5a9c0d17e2b4a68895c1d2e3f405162738495a6b7c8d9e0f1a2b3c4d5e6f70";

    fn ecrire_confiance(bac: &crate::empreintes::BacAvashHome, contenu: &str) {
        let fichier = bac.fichier_de_confiance();
        std::fs::create_dir_all(fichier.parent().unwrap()).unwrap();
        std::fs::write(fichier, contenu).unwrap();
    }

    /// Un hôte déjà rejoint en TLS qui prétend soudain ne parler que la
    /// sécurité standard signe un abaissement par interception : refus
    /// d'emblée, sans marqueur ni boîte de consentement, quel que soit
    /// l'accord, et sans pousser à retirer la ligne.
    #[tokio::test]
    async fn un_hote_connu_en_tls_qui_se_dit_standard_est_refuse_sans_question() {
        let bac = crate::empreintes::BacAvashHome::poser("rdp-standard-connu-tls");
        for options in [
            &[][..],
            &["--securite-rdp-standard"][..],
            &["--securite-rdp-standard-memorisee"][..],
        ] {
            let (port, tache) = serveur_scripte(vec![Jeu::Selection(0), Jeu::Selection(0)]).await;
            let ligne = format!("127.0.0.1:{port} {EMPREINTE_TLS}\n");
            ecrire_confiance(&bac, &ligne);
            let a = arguments(&port, options);
            let Suite::Refuser(m) = devant_un_serveur_standard(&a).await.unwrap() else {
                panic!("un hôte connu en TLS a été promis à RC4 ({options:?})");
            };
            assert!(
                !m.contains(MARQUEUR),
                "aucune question ne doit être posée : {m}"
            );
            assert!(!m.contains(NLA_INDISPONIBLE), "{m}");
            for attendu in ["TLS", "intercepte", "ne proposera pas", "Vérifiez d'abord"] {
                assert!(m.contains(attendu), "{attendu:?} absent de {m:?}");
            }
            // Seule la sonde est venue : rien d'autre n'a été tenté.
            assert_eq!(tache.await.unwrap(), 1);
            // Et l'épinglage lui-même refuse, sans toucher au fichier.
            let refus = epinglage_standard(&a)(&rsa(b"cle rsa de l'intercepteur")).unwrap_err();
            assert!(
                refus.contains("TLS") && !refus.contains(MARQUEUR),
                "{refus}"
            );
            assert_eq!(
                std::fs::read_to_string(bac.fichier_de_confiance()).unwrap(),
                ligne
            );
        }
    }

    /// Une clé RSA de sécurité standard s'épingle sous un préfixe
    /// « rsa: » : le fichier dit de quelle sorte de confiance il s'agit, et
    /// une empreinte de certificat TLS ne peut pas être prise pour elle.
    #[test]
    fn une_cle_rsa_s_epingle_sous_un_prefixe_qui_la_distingue_de_tls() {
        let bac = crate::empreintes::BacAvashHome::poser("rdp-standard-prefixe");
        let a = accord_frais("3391", b"cle du serveur");
        epinglage_standard(&a)(&rsa(b"cle du serveur")).unwrap();
        let contenu = std::fs::read_to_string(bac.fichier_de_confiance()).unwrap();
        let (hote, empreinte) = contenu.trim_end().split_once(' ').unwrap();
        assert_eq!(hote, "127.0.0.1:3391");
        let hexa = empreinte.strip_prefix("rsa:").unwrap_or_else(|| {
            panic!("empreinte RSA sans préfixe, indiscernable d'un certificat TLS : {empreinte}")
        });
        assert!(hexa.len() == 64 && hexa.chars().all(|c| c.is_ascii_hexdigit()));
        // Et le chemin TLS ne confond pas : cet hôte, rejoint en TLS, n'est
        // pas « connu ».
        assert!(super::epingler_certificat("127.0.0.1", 3391, b"cle du serveur").is_err());
    }

    /// Un accord mémorisé (« toujours pour cet hôte ») ne vaut que si une
    /// épingle RSA existe et que le serveur présente cette clé-là. Sans
    /// épingle, la question est reposée : jamais une clé nouvelle n'est
    /// épinglée sous un accord mémorisé, sans quoi un intercepteur passerait.
    #[tokio::test]
    async fn un_accord_memorise_ne_vaut_que_sous_une_epingle_rsa_qui_concorde() {
        let bac = crate::empreintes::BacAvashHome::poser("rdp-standard-memorise");
        // Pas d'épingle : la question est reposée, rien n'est épinglé.
        let (port, _t) =
            serveur_scripte(vec![Jeu::Selection(0), Jeu::Mcs(reponse_mcs_512())]).await;
        let memorise = arguments(&port, &["--securite-rdp-standard-memorisee"]);
        let suite = devant_un_serveur_standard(&memorise).await.unwrap();
        assert!(
            matches!(&suite, Suite::Refuser(m) if m.starts_with(MARQUEUR)),
            "sans épingle RSA, l'accord mémorisé doit être redemandé : {suite:?}"
        );
        let refus = epinglage_standard(&memorise)(&rsa(b"cle venue d'on ne sait ou")).unwrap_err();
        assert!(refus.contains(MARQUEUR), "{refus}");
        assert!(
            !bac.fichier_de_confiance().exists(),
            "une clé a été épinglée sous un accord mémorisé"
        );
        // Un accord donné à l'instant épingle au premier contact…
        let frais = accord_frais(&port, b"cle du serveur");
        epinglage_standard(&frais)(&rsa(b"cle du serveur")).unwrap();
        let contenu = std::fs::read_to_string(bac.fichier_de_confiance()).unwrap();
        // … et l'accord mémorisé vaut alors, pour cette clé seulement.
        let memorise = arguments(&port, &["--securite-rdp-standard-memorisee"]);
        epinglage_standard(&memorise)(&rsa(b"cle du serveur")).unwrap();
        let refus = epinglage_standard(&memorise)(&rsa(b"une autre cle")).unwrap_err();
        assert!(
            refus.contains("a changé") && !refus.contains(MARQUEUR),
            "{refus}"
        );
        assert_eq!(
            std::fs::read_to_string(bac.fichier_de_confiance()).unwrap(),
            contenu
        );
        // Même un accord frais ne remplace pas une clé épinglée.
        assert!(epinglage_standard(&frais)(&rsa(b"une autre cle")).is_err());
        assert_eq!(
            std::fs::read_to_string(bac.fichier_de_confiance()).unwrap(),
            contenu
        );
    }

    /// Avec une épingle RSA, l'accord mémorisé mène à la
    /// connexion sans question ; sans aucun accord, la question reste posée.
    #[tokio::test]
    async fn sous_une_epingle_rsa_l_accord_memorise_connecte_sans_question() {
        let bac = crate::empreintes::BacAvashHome::poser("rdp-standard-memorise-epingle");
        let (port, _t) = serveur_scripte(vec![
            Jeu::Selection(0),
            Jeu::Selection(0),
            Jeu::Mcs(reponse_mcs_512()),
        ])
        .await;
        // L'épingle est celle de la clé que ce serveur présente.
        let cle = crate::securite_standard::lire_certificat(
            &include_bytes!("../../fuzz/seeds/securite_standard/certificat-proprietaire-512.bin")
                [1..],
        )
        .unwrap();
        ecrire_confiance(
            &bac,
            &format!("127.0.0.1:{port} {}\n", super::empreinte_rsa(&cle)),
        );
        let memorise = arguments(&port, &["--securite-rdp-standard-memorisee"]);
        assert_eq!(
            devant_un_serveur_standard(&memorise).await.unwrap(),
            Suite::Standard
        );
        let sans_accord = arguments(&port, &[]);
        let suite = devant_un_serveur_standard(&sans_accord).await.unwrap();
        assert!(matches!(suite, Suite::Refuser(m) if m.starts_with(MARQUEUR)));
    }

    /// Réponse MCS d'un serveur en sécurité standard, RC4 à 128 bits, clé RSA
    /// de 512 bits (la graine de fuzzing, moins son octet de mode).
    fn reponse_mcs_512() -> Vec<u8> {
        include_bytes!("../../fuzz/seeds/securite_standard/reponse-mcs.bin")[1..].to_vec()
    }

    /// La même, méthode de chiffrement ramenée à 40 bits, niveau « bas ».
    fn reponse_mcs_40_bits() -> Vec<u8> {
        let mut r = reponse_mcs_512();
        // Bloc SC_SECURITY (type 0x0C02) : méthode puis niveau, sur 32 bits.
        let i = r.windows(2).position(|f| f == [0x02, 0x0c]).unwrap();
        r[i + 4..i + 8].copy_from_slice(&1u32.to_le_bytes());
        r[i + 8..i + 12].copy_from_slice(&1u32.to_le_bytes());
        r
    }

    /// Avant de poser la question, le processus lit la clé du serveur
    /// (négociation et requête MCS, rien de l'utilisateur) : le marqueur porte
    /// sa taille, que la boîte dira si elle est courte, et son empreinte, à
    /// laquelle l'accord sera lié.
    #[tokio::test]
    async fn la_question_porte_la_taille_et_l_empreinte_de_la_cle_du_serveur() {
        let _bac = crate::empreintes::BacAvashHome::poser("rdp-standard-cle-sondee");
        let (port, tache) =
            serveur_scripte(vec![Jeu::Selection(0), Jeu::Mcs(reponse_mcs_512())]).await;
        let Suite::Refuser(m) = devant_un_serveur_standard(&arguments(&port, &[]))
            .await
            .unwrap()
        else {
            panic!("sans accord, pas de connexion");
        };
        assert!(m.starts_with(MARQUEUR), "{m}");
        let jetons: Vec<&str> = m.split_whitespace().skip(1).take(2).collect();
        assert_eq!(jetons[0], "cle=512", "{m}");
        let empreinte = jetons[1]
            .strip_prefix("empreinte=rsa:")
            .unwrap_or_else(|| panic!("{m}"));
        assert!(empreinte.len() == 64 && empreinte.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(tache.await.unwrap(), 2, "sonde TLS, puis lecture de la clé");
    }

    /// Un serveur qu'Avash refusera de toute façon (RC4 à 40 bits) ne fait
    /// pas poser la question : le refus et son explication sortent d'emblée.
    #[tokio::test]
    async fn un_serveur_a_40_bits_est_refuse_avant_toute_question() {
        let _bac = crate::empreintes::BacAvashHome::poser("rdp-standard-40-bits");
        let (port, _t) =
            serveur_scripte(vec![Jeu::Selection(0), Jeu::Mcs(reponse_mcs_40_bits())]).await;
        let Suite::Refuser(m) = devant_un_serveur_standard(&arguments(&port, &[]))
            .await
            .unwrap()
        else {
            panic!("un serveur à 40 bits a été promis à la connexion");
        };
        assert!(m.contains("RC4 à 40 bits") && !m.contains(MARQUEUR), "{m}");
    }

    /// Une clé RSA qui n'est plus celle épinglée se voit avant la question :
    /// refus, sans marqueur, sans rien réécrire.
    #[tokio::test]
    async fn une_cle_rsa_changee_est_refusee_avant_toute_question() {
        let bac = crate::empreintes::BacAvashHome::poser("rdp-standard-cle-changee");
        let (port, _t) =
            serveur_scripte(vec![Jeu::Selection(0), Jeu::Mcs(reponse_mcs_512())]).await;
        let ligne = format!("127.0.0.1:{port} rsa:{EMPREINTE_TLS}\n");
        ecrire_confiance(&bac, &ligne);
        let Suite::Refuser(m) = devant_un_serveur_standard(&arguments(&port, &[]))
            .await
            .unwrap()
        else {
            panic!("clé changée : pas de connexion");
        };
        assert!(m.contains("a changé") && !m.contains(MARQUEUR), "{m}");
        assert_eq!(
            std::fs::read_to_string(bac.fichier_de_confiance()).unwrap(),
            ligne
        );
    }

    /// L'accord donné dans la boîte porte sur la clé qu'elle a montrée
    /// (`--cle-rdp-standard`) : une autre clé à la connexion est refusée, et
    /// rien n'est épinglé.
    #[test]
    fn l_accord_ne_vaut_que_pour_la_cle_sur_laquelle_il_a_ete_donne() {
        let bac = crate::empreintes::BacAvashHome::poser("rdp-standard-cle-accordee");
        let attendue = super::empreinte_rsa(&rsa(b"cle du serveur"));
        let a = arguments(
            "3391",
            &["--securite-rdp-standard", "--cle-rdp-standard", &attendue],
        );
        let refus = epinglage_standard(&a)(&rsa(b"cle d'un autre")).unwrap_err();
        assert!(
            refus.contains("n'est pas celle") && !refus.contains(MARQUEUR),
            "{refus}"
        );
        assert!(!bac.fichier_de_confiance().exists());
        epinglage_standard(&a)(&rsa(b"cle du serveur")).unwrap();
        let contenu = std::fs::read_to_string(bac.fichier_de_confiance()).unwrap();
        assert_eq!(contenu, format!("127.0.0.1:3391 {attendue}\n"));
    }

    /// Un accord donné sans qu'aucune clé ait été montrée
    /// (`--securite-rdp-standard` seul) ne porte sur rien : sans
    /// `--cle-rdp-standard`, aucun premier contact, la question est reposée.
    #[tokio::test]
    async fn un_accord_sans_cle_montree_n_autorise_aucun_premier_contact() {
        let bac = crate::empreintes::BacAvashHome::poser("rdp-standard-sans-cle");
        let (port, tache) =
            serveur_scripte(vec![Jeu::Selection(0), Jeu::Mcs(reponse_mcs_512())]).await;
        let a = arguments(&port, &["--securite-rdp-standard"]);
        let suite = devant_un_serveur_standard(&a).await.unwrap();
        assert!(
            matches!(&suite, Suite::Refuser(m) if m.starts_with(MARQUEUR) && m.contains(" cle=512 ")),
            "accord sans clé : la question doit être reposée, clé lue : {suite:?}"
        );
        assert_eq!(tache.await.unwrap(), 2);
        let refus = epinglage_standard(&a)(&rsa(b"cle venue d'on ne sait ou")).unwrap_err();
        assert!(refus.contains(MARQUEUR), "{refus}");
        assert!(
            !bac.fichier_de_confiance().exists(),
            "une clé a été épinglée sans que l'accord porte sur elle"
        );
    }

    /// Un hôte épinglé en sécurité standard (« rsa: ») qui présente
    /// maintenant TLS a vu sa configuration modifiée. Le refus reste, mais le
    /// message dit comment retirer l'ancienne épingle, sous un marqueur que
    /// l'interface traduit, plutôt que d'annoncer une interception.
    #[test]
    fn un_hote_epingle_en_rsa_qui_propose_tls_recoit_un_message_qui_le_dit() {
        let bac = crate::empreintes::BacAvashHome::poser("rdp-standard-puis-tls");
        let ligne = format!("127.0.0.1:3389 rsa:{EMPREINTE_TLS}\n");
        ecrire_confiance(&bac, &ligne);
        let refus = super::epingler_certificat("127.0.0.1", 3389, b"certificat tls tout neuf")
            .expect_err("l'ancienne épingle ne se remplace pas seule");
        let m = format!("{refus:#}");
        assert!(m.starts_with(super::TLS_APRES_STANDARD), "{m}");
        for attendu in [
            "propose maintenant TLS",
            "sa configuration a été modifiée",
            "rdp_known_hosts",
            "127.0.0.1:3389 rsa:",
        ] {
            assert!(m.contains(attendu), "{attendu:?} absent de {m:?}");
        }
        assert!(!m.contains("a changé"), "{m}");
        assert_eq!(
            std::fs::read_to_string(bac.fichier_de_confiance()).unwrap(),
            ligne
        );
    }

    /// La lecture de la clé envoie, AVANT
    /// tout accord, une requête X.224 puis une requête MCS (Connect Initial).
    /// Ce test fixe ce qu'elles portent et ne portent pas, pour que
    /// SECURITY.md puisse le dire : le nom du client (« avash-rdp ») et les
    /// réglages d'affichage et de clavier, oui ; le nom d'utilisateur et le
    /// mot de passe, non, sous aucune forme.
    #[tokio::test]
    async fn la_lecture_de_la_cle_n_envoie_ni_utilisateur_ni_mot_de_passe() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = ecoute.local_addr().unwrap().port().to_string();
        let serveur = tokio::spawn(async move {
            let (mut s, _) = ecoute.accept().await.unwrap();
            let mut vu = Vec::new();
            for reponse in [
                vec![
                    0x03, 0, 0, 19, 0x0e, 0xd0, 0, 0, 0x12, 0x34, 0, 2, 0, 8, 0, 0, 0, 0, 0,
                ],
                reponse_mcs_512(),
            ] {
                let mut entete = [0u8; 4];
                s.read_exact(&mut entete).await.unwrap();
                let mut corps =
                    vec![0u8; usize::from(u16::from_be_bytes([entete[2], entete[3]])) - 4];
                s.read_exact(&mut corps).await.unwrap();
                vu.extend_from_slice(&entete);
                vu.extend_from_slice(&corps);
                s.write_all(&reponse).await.unwrap();
            }
            // Tout ce que le client enverrait encore serait de trop.
            let mut suite = Vec::new();
            let _ = tokio::time::timeout(
                std::time::Duration::from_millis(500),
                s.read_to_end(&mut suite),
            )
            .await;
            (vu, suite)
        });
        let a = parse_args_de(
            &["--host", "127.0.0.1", "--port", &port, "-u", "alice-le-nom"],
            "le-mot-de-passe",
        )
        .unwrap();
        let cle = super::sonder_cle(&a).await.unwrap();
        assert_eq!(cle.bits, 512);
        let (vu, suite) = serveur.await.unwrap();
        assert!(suite.is_empty(), "la sonde a continué après la réponse MCS");
        let utf16 = |t: &str| {
            t.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<u8>>()
        };
        let contient = |motif: &[u8]| vu.windows(motif.len()).any(|f| f == motif);
        for interdit in ["alice-le-nom", "le-mot-de-passe"] {
            assert!(
                !contient(interdit.as_bytes()),
                "{interdit} en clair dans la sonde"
            );
            assert!(
                !contient(&utf16(interdit)),
                "{interdit} en UTF-16 dans la sonde"
            );
        }
        // Ce qui part : le nom du client, constant, et rien de nominatif.
        assert!(contient(&utf16("avash-rdp")));
        assert!(contient(b"mstshash=avash"), "témoin neutre attendu");
    }

    /// Le câblage de l'épinglage : la clé du serveur est mémorisée sous
    /// « hôte:port », reconnue ensuite, et une autre clé est refusée sans
    /// rien réécrire.
    #[test]
    fn l_epinglage_standard_memorise_sous_hote_port_et_refuse_une_autre_cle() {
        let bac = crate::empreintes::BacAvashHome::poser("rdp-standard-epinglage");
        let a = accord_frais("3391", b"cle du serveur");
        let mut epingler = epinglage_standard(&a);
        epingler(&rsa(b"cle du serveur")).unwrap();
        let contenu = std::fs::read_to_string(bac.fichier_de_confiance()).unwrap();
        assert!(contenu.starts_with("127.0.0.1:3391 "), "{contenu:?}");
        epingler(&rsa(b"cle du serveur")).unwrap();
        let refus = epingler(&rsa(b"une autre cle")).unwrap_err();
        assert!(refus.contains("a changé"), "{refus}");
        assert_eq!(
            std::fs::read_to_string(bac.fichier_de_confiance()).unwrap(),
            contenu
        );
    }

    /// Faux serveur : lit la requête X.224 et répond par la sélection voulue.
    async fn faux_serveur(selection: u32) -> (u16, tokio::task::JoinHandle<Vec<u8>>) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = ecoute.local_addr().unwrap().port();
        let tache = tokio::spawn(async move {
            let (mut s, _) = ecoute.accept().await.unwrap();
            let mut entete = [0u8; 4];
            s.read_exact(&mut entete).await.unwrap();
            let mut requete =
                vec![0u8; usize::from(u16::from_be_bytes([entete[2], entete[3]])) - 4];
            s.read_exact(&mut requete).await.unwrap();
            // Connection Confirm avec RDP_NEG_RSP (type 2, longueur 8).
            let mut reponse = vec![0x03, 0, 0, 19, 0x0e, 0xd0, 0, 0, 0x12, 0x34, 0, 2, 0, 8, 0];
            reponse.extend_from_slice(&selection.to_le_bytes());
            s.write_all(&reponse).await.unwrap();
            requete
        });
        (port, tache)
    }

    /// La sonde offre TLS, NLA et NLA étendu, sans identifiant (pas de
    /// témoin `mstshash` portant le nom d'utilisateur), et lit la sélection.
    #[tokio::test]
    async fn la_sonde_offre_tls_sans_livrer_le_nom_d_utilisateur() {
        for (selection, attendu) in [
            (0u32, ReponseATls::StandardSeule),
            (1, ReponseATls::SaitFaireMieux),
            (2, ReponseATls::SaitFaireMieux),
        ] {
            let (port, tache) = faux_serveur(selection).await;
            let port = port.to_string();
            let a = parse_args_de(
                &[
                    "--host",
                    "127.0.0.1",
                    "--port",
                    &port,
                    "-u",
                    "alice-le-secret",
                ],
                "p",
            )
            .unwrap();
            assert_eq!(
                sonder_tls(&a).await.unwrap(),
                attendu,
                "sélection {selection}"
            );
            let requete = tache.await.unwrap();
            // RDP_NEG_REQ en fin de requête : type 1, drapeaux 0, longueur 8,
            // protocoles SSL | HYBRID | HYBRID_EX = 0x0B.
            assert_eq!(&requete[requete.len() - 8..], &[1, 0, 8, 0, 0x0B, 0, 0, 0]);
            assert!(
                !requete.windows(5).any(|f| f == b"alice"),
                "la sonde ne porte pas le nom d'utilisateur"
            );
        }
    }
}

#[cfg(test)]
mod tests_fin_de_session {
    use super::session_close_par_le_serveur;

    #[test]
    fn l_ultimatum_est_reconnu() {
        assert!(session_close_par_le_serveur(
            "decode error other (received disconnect provider ultimatum)"
        ));
    }

    #[test]
    fn la_coupure_tcp_windows_est_reconnue() {
        // 10054 = WSAECONNRESET : le même événement que l'ultimatum, vu par le
        // système.
        assert!(session_close_par_le_serveur(
            "lecture PDU: Une connexion existante a dû être fermée (os error 10054)"
        ));
    }

    #[test]
    fn la_coupure_tcp_unix_est_reconnue() {
        assert!(session_close_par_le_serveur(
            "lecture PDU: Connection reset by peer (os error 104)"
        ));
    }

    #[test]
    fn une_erreur_sans_rapport_ne_l_est_pas() {
        // Sans quoi tout échec porterait un message rassurant et faux.
        assert!(!session_close_par_le_serveur(
            "InvalidToken: CredSSP server returned an error status; status is STATUS_LOGON_FAILURE"
        ));
        assert!(!session_close_par_le_serveur(
            "connexion TCP à 10.0.0.1:3389: timed out"
        ));
    }
}

#[cfg(test)]
mod tests_coupure {
    use super::est_coupure;

    #[test]
    fn le_code_windows_est_reconnu() {
        // 10054 = WSAECONNRESET.
        assert!(est_coupure(
            "début de connexion: Une connexion existante a dû être fermée (os error 10054)"
        ));
    }

    #[test]
    fn le_code_unix_et_la_fin_de_flux_sont_reconnus() {
        assert!(est_coupure("Connection reset by peer (os error 104)"));
        // macOS : errno 54, même événement.
        assert!(est_coupure("Connection reset by peer (os error 54)"));
        assert!(est_coupure("unexpected end of file"));
    }

    #[test]
    fn un_echec_ordinaire_ne_l_est_pas() {
        // Sans quoi un mauvais mot de passe proposerait de renoncer à NLA.
        assert!(!est_coupure("STATUS_LOGON_FAILURE"));
        assert!(!est_coupure("connexion TCP à 10.0.0.1:3389: timed out"));
        assert!(!est_coupure("Le certificat de 10.0.0.1:3389 a changé."));
    }
}

#[cfg(test)]
mod tests_delai_tcp {
    use super::{connecter_tcp, NLA_INDISPONIBLE};
    use std::time::Duration;

    /// Un hôte dont les SYN restent sans réponse ne doit pas faire proposer de
    /// renoncer à NLA. Le futur de connexion est un `pending` qui ne répond
    /// jamais : le dépassement produit un message neutre, sans le marqueur
    /// `NLA_INDISPONIBLE`.
    #[tokio::test]
    async fn un_hote_muet_ne_propose_pas_de_renoncer_a_nla() {
        let erreur = connecter_tcp(
            "10.0.0.9",
            3389,
            Duration::from_millis(50),
            std::future::pending(),
        )
        .await
        .expect_err("un hôte qui ne répond jamais doit dépasser le délai");
        let message = format!("{erreur:#}");
        assert!(
            !message.contains(NLA_INDISPONIBLE),
            "une panne TCP ne doit pas porter le marqueur NLA : {message}"
        );
        assert!(
            message.contains("ne répond pas") && message.contains("10.0.0.9:3389"),
            "le message doit désigner l'hôte injoignable : {message}"
        );
    }

    /// La connexion qui aboutit avant le délai passe telle quelle : le
    /// bornage n'avale pas le succès. On simule un `TcpStream` réel en se
    /// connectant à un écouteur local ouvert pour l'occasion.
    #[tokio::test]
    async fn une_connexion_qui_aboutit_passe() {
        let ecouteur = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("écouteur local");
        let adresse = ecouteur.local_addr().expect("adresse locale");
        let flux = connecter_tcp(
            "127.0.0.1",
            adresse.port(),
            Duration::from_secs(5),
            tokio::net::TcpStream::connect(adresse),
        )
        .await
        .expect("la connexion locale doit aboutir");
        assert_eq!(flux.peer_addr().expect("pair").port(), adresse.port());
    }
}

#[cfg(test)]
mod tests_rdstls {
    use super::verdict_rdstls;

    #[test]
    fn les_codes_connus_sont_traduits() {
        assert!(verdict_rdstls(0x0000_052e).contains("ne reconnaît pas les identifiants"));
        assert!(verdict_rdstls(0x0000_0775).contains("verrouillé"));
    }

    #[test]
    fn un_code_inconnu_reste_lisible() {
        let m = verdict_rdstls(0x0000_dead);
        assert!(m.contains("raison inconnue"));
        assert!(
            m.contains("0x0000dead"),
            "le code brut doit rester consultable : {m}"
        );
    }

    #[test]
    fn le_message_decharge_l_utilisateur() {
        // Ces identifiants sont engendrés par le serveur : accuser une faute de
        // frappe enverrait chercher au mauvais endroit.
        // On exige la négation entière : une simple mention d'« erreur de
        // saisie » resterait vraie pour un message qui accuse l'utilisateur.
        let m = verdict_rdstls(0x0000_052e);
        assert!(m.contains("pas une erreur de saisie"), "{m}");
    }
}

#[cfg(test)]
mod tests_epinglage {
    use super::epingler_certificat;

    /// Clé publique jetable, distincte à chaque appel (certificat auto-signé
    /// neuf) : deux appels donnent deux empreintes, comme un serveur réinstallé.
    /// On passe par `server_public_key`, le même chemin que `connect`.
    fn cle_publique_jetable() -> Vec<u8> {
        use x509_cert::der::Decode as _;
        let cle = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        let der = cle.cert.der().to_vec();
        let cert = x509_cert::Certificate::from_der(&der).unwrap();
        crate::empreintes::server_public_key(&cert).unwrap()
    }

    /// Montage complet du TOFU RDP, pendant de
    /// `vnc_tls::tests::le_montage_epingle_le_certificat_et_refuse_qu_il_change` :
    /// premier contact mémorisé sous « hôte:port » nue, même clé reconnue sans
    /// rien réécrire, clé changée refusée avec les deux empreintes, empreinte
    /// d'origine conservée. Un réapprentissage silencieux, un préfixe ou un
    /// port retiré font rougir ce test.
    #[test]
    fn l_epinglage_memorise_puis_refuse_le_changement() {
        let bac = crate::empreintes::BacAvashHome::poser("rdp-tofu");
        let port = 3389u16;
        let origine = cle_publique_jetable();
        let remplacant = cle_publique_jetable();

        epingler_certificat("127.0.0.1", port, &origine).expect("le premier contact est accepté");
        let contenu = std::fs::read_to_string(bac.fichier_de_confiance()).unwrap();
        assert!(
            contenu.starts_with(&format!("127.0.0.1:{port} ")),
            "l'empreinte est mémorisée sous la clé « hôte:port » NUE : {contenu:?}"
        );
        assert!(
            !contenu.contains("rdp:"),
            "la clé RDP ne porte aucun préfixe, sous peine de tout réapprendre en silence : {contenu:?}"
        );

        epingler_certificat("127.0.0.1", port, &origine).expect("la même clé est reconnue");
        assert_eq!(
            std::fs::read_to_string(bac.fichier_de_confiance()).unwrap(),
            contenu,
            "un serveur connu ne fait rien réécrire"
        );

        let refus = epingler_certificat("127.0.0.1", port, &remplacant)
            .expect_err("une clé changée est refusée");
        let msg = format!("{refus:#}");
        for attendu in [
            "a changé",
            "Empreinte présentée",
            "Empreinte attendue",
            "rdp_known_hosts",
        ] {
            assert!(msg.contains(attendu), "{attendu:?} absent de {msg:?}");
        }
        assert_eq!(
            std::fs::read_to_string(bac.fichier_de_confiance()).unwrap(),
            contenu,
            "le refus ne touche pas à l'empreinte d'origine"
        );
    }
}

#[cfg(test)]
mod tests_configuration {
    use super::{build_config, LB_PASSWORD_IS_PK_ENCRYPTED};
    use crate::args::parse_args_de;
    use ironrdp::connector::Credentials;
    use ironrdp::pdu::nego::NegoRequestData;
    use ironrdp::session::redirection::Redirection;

    /// Encode une chaîne en UTF-16LE avec terminateur nul, comme le fait un PDU
    /// de redirection.
    fn u16le(s: &str) -> Vec<u8> {
        s.encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(u16::to_le_bytes)
            .collect()
    }

    fn redirection() -> Redirection {
        Redirection {
            session_id: 7,
            drapeaux: 0,
            adresse: None,
            jeton: Some(b"Cookie: msts=1234567890\r\n".to_vec()),
            utilisateur: Some("jetable-1234".to_owned()),
            domaine: None,
            // Le PDU porte le mot de passe en UTF-16LE, pas en UTF-8.
            mot_de_passe: Some(u16le("secret")),
            fqdn: None,
            guid: None,
            utilisateur_brut: None,
            domaine_brut: None,
        }
    }

    /// xrdp tient un client dont le `clientBuild` ne dépasse pas 419 pour
    /// incapable de changer de définition (`libxrdp_reset`) : à une demande
    /// Display Control, il redimensionne sans Deactivate All ni Demand
    /// Active, et l'image du client reste figée à l'ancienne taille.
    #[test]
    fn le_build_annonce_laisse_xrdp_changer_de_definition() {
        /// Le seuil de `libxrdp_reset` et de `server_reset` (xrdp 0.9.21).
        const SEUIL_XRDP: u32 = 419;
        let a = parse_args_de(&["--host", "x", "-u", "u"], "p").unwrap();
        let c = build_config(&a, None);
        assert!(
            c.client_build > SEUIL_XRDP,
            "clientBuild annoncé : {} ; xrdp redimensionnerait sans le dire",
            c.client_build
        );
    }

    /// Sans NLA, xrdp n'ouvre la session avec le mot de passe du Client Info
    /// PDU que si INFO_AUTOLOGON est posé ; sinon il affiche sa fenêtre de
    /// connexion, mot de passe vide.
    #[test]
    fn un_mot_de_passe_fourni_ouvre_la_session_sans_redemander() {
        let a = parse_args_de(&["--host", "x", "-u", "u"], "p").unwrap();
        assert!(build_config(&a, None).autologon);
        let vide = parse_args_de(&["--host", "x", "-u", "u"], "").unwrap();
        assert!(!build_config(&vide, None).autologon);
    }

    /// Après une redirection, ce sont les identifiants du serveur, engendrés
    /// pour l'occasion, qui partent, et le jeton de routage est replacé dans
    /// la requête X.224. Sans quoi GNOME Remote Desktop renvoie à l'accueil,
    /// indéfiniment.
    #[test]
    fn une_redirection_impose_ses_identifiants_et_son_jeton() {
        let a = parse_args_de(&["--host", "x", "-u", "alice"], "mdp").unwrap();
        let c = build_config(&a, Some(&redirection()));
        match c.credentials {
            Credentials::UsernamePassword { username, password } => {
                assert_eq!(username, "jetable-1234");
                assert_eq!(password, "secret");
            }
        }
        assert!(
            c.request_data.is_some(),
            "le jeton de routage doit être posé"
        );
    }

    /// Quand le serveur d'arrivée retient HYBRID plutôt que RDSTLS, CredSSP
    /// part avec les identifiants de `build_config`. Une redirection sans mot
    /// de passe (LB_USERNAME + LB_DOMAIN sans LB_PASSWORD) réutilise le mot de
    /// passe saisi et le domaine de la redirection, sans quoi l'ouverture de
    /// session échoue (STATUS_LOGON_FAILURE).
    #[test]
    fn un_repli_hybrid_sans_mot_de_passe_reutilise_le_mot_de_passe_saisi() {
        let mut r = redirection();
        r.utilisateur = Some("svc".to_owned());
        r.domaine = Some("DOMAINE".to_owned());
        r.mot_de_passe = None;
        let a = parse_args_de(&["--host", "x", "-u", "TAPE\\alice"], "mdp").unwrap();
        let c = build_config(&a, Some(&r));
        match c.credentials {
            Credentials::UsernamePassword { username, password } => {
                assert_eq!(username, "svc");
                assert_eq!(
                    password, "mdp",
                    "le mot de passe saisi doit servir à CredSSP"
                );
            }
        }
        assert_eq!(
            c.domain.as_deref(),
            Some("DOMAINE"),
            "le domaine de la redirection l'emporte sur celui tapé"
        );
    }

    /// Le mot de passe d'une redirection chiffré par clé publique
    /// (LB_PASSWORD_IS_PK_ENCRYPTED) ne sert qu'à RDSTLS, qui le transporte tel
    /// quel. Il ne doit jamais atterrir dans les identifiants CredSSP : sur un
    /// repli HYBRID, c'est le mot de passe saisi qui part.
    #[test]
    fn un_mot_de_passe_de_redirection_chiffre_ne_sert_pas_a_credssp() {
        let mut r = redirection();
        r.drapeaux |= LB_PASSWORD_IS_PK_ENCRYPTED;
        r.mot_de_passe = Some(vec![0xDE, 0xAD, 0xBE, 0xEF]);
        let a = parse_args_de(&["--host", "x", "-u", "alice"], "mdp").unwrap();
        let c = build_config(&a, Some(&r));
        match c.credentials {
            Credentials::UsernamePassword { password, .. } => {
                assert_eq!(
                    password, "mdp",
                    "le blob chiffré ne doit pas servir à CredSSP"
                );
            }
        }
    }

    /// Une redirection annonce RDSTLS EN PLUS de HYBRID (enable_credssp reste
    /// vrai) : le serveur peut donc retenir HYBRID. C'est ce qui rend le
    /// garde-fou `should_perform_credssp()` de `connect` nécessaire : sans lui,
    /// RDSTLS serait joué à tort et bloquerait.
    #[test]
    fn une_redirection_annonce_toujours_hybrid() {
        let a = parse_args_de(&["--host", "x", "-u", "alice"], "mdp").unwrap();
        let c = build_config(&a, Some(&redirection()));
        assert!(c.enable_credssp, "HYBRID doit rester annoncé");
        assert!(
            matches!(c.request_data, Some(NegoRequestData::RoutingToken(_))),
            "le jeton de routage annonce aussi RDSTLS : le serveur tranche"
        );
    }

    #[test]
    fn sans_redirection_ce_sont_ceux_de_l_utilisateur() {
        let a = parse_args_de(&["--host", "x", "-u", "TEST\\alice"], "mdp").unwrap();
        let c = build_config(&a, None);
        match c.credentials {
            Credentials::UsernamePassword { username, password } => {
                assert_eq!(username, "alice");
                assert_eq!(password, "mdp");
            }
        }
        assert_eq!(c.domain.as_deref(), Some("TEST"));
        assert!(c.request_data.is_none());
    }
}

#[cfg(test)]
mod tests_sondes_de_vie {
    use super::sondes_de_vie;

    /// La socket du bureau porte `TCP_NODELAY` et les sondes de vie, avec
    /// leurs délais.
    #[tokio::test]
    async fn la_socket_du_bureau_porte_des_sondes_de_vie() {
        let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let adresse = ecoute.local_addr().unwrap();
        let tcp = tokio::net::TcpStream::connect(adresse).await.unwrap();
        let s = socket2::SockRef::from(&tcp);
        assert!(
            !s.keepalive().unwrap(),
            "rien par défaut : le test voit le changement"
        );
        sondes_de_vie(&tcp).unwrap();
        assert!(s.keepalive().unwrap());
        #[cfg(not(windows))]
        assert_eq!(s.tcp_keepalive_time().unwrap(), super::SONDE_APRES);
        #[cfg(target_os = "linux")]
        {
            assert_eq!(s.tcp_keepalive_interval().unwrap(), super::SONDE_ECART);
            assert_eq!(s.tcp_keepalive_retries().unwrap(), super::SONDES_MAX);
            assert_eq!(s.tcp_user_timeout().unwrap(), Some(super::ACQUITTEMENT_MAX));
        }
    }
}

#[cfg(test)]
mod tests_fermee_par_le_serveur {
    use super::{erreur_de_session, FermeeParLeServeur};

    /// La forme relevée face à GNOME Remote Desktop après une redirection :
    /// l'ultimatum arrive en session active et remonte en erreur de décodage.
    #[test]
    fn un_ultimatum_en_session_active_est_une_fermeture_par_le_serveur() {
        let texte = "[decode error] decode error [decode_send_data_indication] other \
                     (received disconnect provider ultimatum)";
        let e = erreur_de_session(texte, anyhow::anyhow!("brute"));
        assert!(e.downcast_ref::<FermeeParLeServeur>().is_some());
    }

    #[test]
    fn une_autre_erreur_passe_telle_quelle() {
        let e = erreur_de_session("[decode error] invalid field", anyhow::anyhow!("brute"));
        assert!(e.downcast_ref::<FermeeParLeServeur>().is_none());
        assert_eq!(e.to_string(), "brute");
    }
}

#[cfg(test)]
mod tests_coupure_pendant_nla {
    use super::{erreur_de_finalisation, finaliser, FermeeApresAuthentification};
    use ironrdp::connector::{self, ClientConnectorState};
    use ironrdp::pdu::nego::SecurityProtocol;
    use tokio::io::AsyncReadExt as _;

    /// Le connecteur tel qu'il est après la montée TLS, quand le serveur a
    /// retenu NLA.
    fn connecteur_en_credssp() -> connector::ClientConnector {
        let a = crate::args::parse_args_de(
            &["--host", "127.0.0.1", "--port", "3389", "-u", "essai"],
            "faux",
        )
        .unwrap();
        let mut c = connector::ClientConnector::new(
            super::build_config(&a, None),
            "127.0.0.1:50000".parse().unwrap(),
        );
        c.state = ClientConnectorState::Credssp {
            selected_protocol: SecurityProtocol::HYBRID,
        };
        c
    }

    /// Un serveur qui coupe à la réception du premier `TSRequest`, comme un
    /// Windows ancien sur un mot de passe faux : ce n'est PAS une session
    /// fermée après authentification, et rien ne doit être rejoué.
    #[tokio::test]
    async fn une_coupure_pendant_credssp_n_est_pas_une_session_fermee_apres_authentification() {
        let (client, mut serveur) = tokio::io::duplex(64 * 1024);
        let coupe = tokio::spawn(async move {
            let mut tampon = [0u8; 4096];
            let lu = serveur.read(&mut tampon).await.unwrap_or(0);
            drop(serveur);
            lu
        });
        let mut framed = ironrdp_tokio::TokioFramed::new(client);
        let mut net = ironrdp_tokio::reqwest::ReqwestNetworkClient::new();
        let echec = finaliser(
            connecteur_en_credssp(),
            &mut framed,
            &mut net,
            "127.0.0.1".to_owned().into(),
            vec![0x30; 270],
        )
        .await
        .expect_err("la connexion a été coupée");
        assert!(coupe.await.unwrap() > 0, "le premier TSRequest est parti");
        let e = erreur_de_finalisation(echec);
        assert!(
            e.downcast_ref::<FermeeApresAuthentification>().is_none(),
            "une coupure pendant NLA rendue comme « identifiants acceptés » : {e:#}"
        );
        let m = format!("{e:#}");
        assert!(!m.contains("accepté vos identifiants"), "{m}");
        assert!(m.contains("pendant l'authentification"), "{m}");
    }

    /// Le serveur qui raccroche après CredSSP, pendant la fin de séquence
    /// (cas de GNOME Remote Desktop), garde le marqueur de reprise.
    #[tokio::test]
    async fn une_coupure_apres_credssp_garde_le_marqueur_de_reprise() {
        let (client, mut serveur) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move {
            let mut tampon = [0u8; 4096];
            let _ = serveur.read(&mut tampon).await;
            drop(serveur);
        });
        let mut c = connecteur_en_credssp();
        c.mark_credssp_as_done();
        let mut framed = ironrdp_tokio::TokioFramed::new(client);
        let mut net = ironrdp_tokio::reqwest::ReqwestNetworkClient::new();
        let echec = finaliser(
            c,
            &mut framed,
            &mut net,
            "127.0.0.1".to_owned().into(),
            Vec::new(),
        )
        .await
        .expect_err("la connexion a été coupée");
        let e = erreur_de_finalisation(echec);
        assert!(
            e.downcast_ref::<FermeeApresAuthentification>().is_some(),
            "{e:#}"
        );
    }
}
