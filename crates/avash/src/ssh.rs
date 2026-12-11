//! Moteur SSH : exécution de commandes et PTY interactif (entrée standard,
//! redimensionnement, vérification stricte de `known_hosts`).

use crate::Verrou as _;
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;

/// Verdict d'une clé d'hôte présentée par un serveur, au regard de `known_hosts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerdictCle {
    /// Rien d'enregistré pour cet hôte : premier contact, la clé est à apprendre.
    PremierContact,
    /// La clé présentée figure parmi celles enregistrées.
    Connue,
    /// Des clés sont enregistrées pour cet hôte, mais aucune ne correspond.
    Changee { ligne: usize },
}

/// Compare la clé présentée à celles enregistrées pour cet hôte.
///
/// **L'algorithme n'entre volontairement pas en compte**, et c'est tout l'objet
/// de cette fonction. `check_known_hosts` de russh répond « hôte inconnu »
/// lorsque l'algorithme diffère :
///
/// ```text
/// match (pubkey.algorithm() == recorded.algorithm(), *pubkey == recorded) {
///     (true, true) => Ok(true), (true, false) => Err(KeyChanged), _ => Ok(false) }
/// ```
///
/// Un intercepteur n'avait donc qu'à annoncer un autre type de clé pour être
/// pris pour un premier contact, appris en silence, puis recevoir le mot de
/// passe. Ici, dès qu'une clé est enregistrée pour l'hôte, **toute clé
/// différente est un changement**, quel qu'en soit l'algorithme.
#[must_use]
pub fn juger_cle_hote(
    enregistrees: &[(usize, russh::keys::PublicKey)],
    presentee: &russh::keys::PublicKey,
) -> VerdictCle {
    let Some((premiere_ligne, _)) = enregistrees.first() else {
        return VerdictCle::PremierContact;
    };
    if enregistrees.iter().any(|(_, k)| k == presentee) {
        VerdictCle::Connue
    } else {
        VerdictCle::Changee {
            ligne: *premiere_ligne,
        }
    }
}

/// `~/.ssh/known_hosts` existe-t-il sans être lisible ?
///
/// russh renvoie une liste vide dès qu'il n'arrive pas à ouvrir le fichier
/// (droits retirés, remplacé par un répertoire, erreur d'E/S), ce que le reste
/// du code prendrait pour « hôte inconnu », et qui ferait accepter n'importe
/// quelle clé. On préfère refuser.
fn known_hosts_illisible() -> Option<String> {
    let chemin = chemin_known_hosts()?; // pas de répertoire personnel : signalé plus loin
    verdict_known_hosts_illisible(&chemin)
}

/// Le verdict à opposer à un `known_hosts` présent mais inexploitable, en
/// nommant la cause : la réparation diffère entre des droits retirés (`chmod`)
/// et un tube nommé, un socket ou un lien vers `/dev/null` (retirer, recréer).
/// `None` pour un fichier absent (premier contact) ou lisible. Seul le `stat`
/// décide : rien n'est ouvert, donc rien ne peut se bloquer.
fn verdict_known_hosts_illisible(chemin: &std::path::Path) -> Option<String> {
    let infos = std::fs::metadata(chemin).ok()?;
    if !infos.is_file() {
        return Some(
            "~/.ssh/known_hosts n'est pas un fichier ordinaire (tube nommé, socket, \
             périphérique ou répertoire) : impossible de vérifier l'identité du \
             serveur. Connexion refusée."
                .into(),
        );
    }
    if fichier_present_mais_illisible(chemin) {
        return Some(
            "~/.ssh/known_hosts existe mais n'est pas lisible (droits du fichier ?) : \
             impossible de vérifier l'identité du serveur. Connexion refusée."
                .into(),
        );
    }
    None
}

/// Le fichier `known_hosts`, résolu une seule fois pour tout le monde.
///
/// russh résout ce chemin avec `std::env::home_dir()`, qui sous Windows lit
/// `USERPROFILE` alors que `dirs::home_dir()` interroge le profil système : les
/// deux peuvent différer, et la vérification porterait sur un autre fichier que
/// celui lu par russh. On lui passe donc le chemin explicitement.
///
/// Public pour que les tests visent le même fichier que le code.
#[must_use]
pub fn chemin_known_hosts() -> Option<std::path::PathBuf> {
    crate::repertoire_personnel().map(|h| h.join(".ssh").join("known_hosts"))
}

/// `chemin` est-il un fichier ORDINAIRE, sur lequel une lecture rend la main ?
///
/// Sous Unix, ouvrir un tube nommé en lecture suspend l'appelant tant qu'aucun
/// écrivain ne se présente. Ces lectures partent de `check_server_key`, un
/// handler async : le fil tokio de la négociation SSH resterait figé sans délai.
///
/// `metadata` (un `stat`) n'ouvre rien. Tout ce qui n'est pas un fichier
/// ordinaire (tube, socket, périphérique, `/dev/null`) est écarté sans être
/// ouvert, et la connexion est refusée plutôt que toute clé acceptée.
fn est_fichier_ordinaire(chemin: &std::path::Path) -> bool {
    std::fs::metadata(chemin).is_ok_and(|infos| infos.is_file())
}

/// L'hôte porte-t-il un marqueur OpenSSH que nous ne savons pas traiter ?
///
/// Rend `None` sur un `known_hosts` qui n'est pas un fichier ordinaire : c'est
/// alors à `known_hosts_illisible` de refuser la connexion en nommant la cause.
/// Lire ici bloquerait sur un tube nommé.
fn marqueur_bloquant(hote: &str, port: u16) -> Option<String> {
    let chemin = chemin_known_hosts()?;
    if !est_fichier_ordinaire(&chemin) {
        return None;
    }
    let contenu = std::fs::read_to_string(chemin).ok()?;
    marqueur_bloquant_dans(&contenu, hote, port)
}

/// Un motif haché de `known_hosts` (`|1|sel|condensat`, écrit par
/// `HashKnownHosts yes` ou `ssh-keygen -H`) vise-t-il `hote`, ou `[hote]:port`
/// (la forme qu'OpenSSH hache pour un port non standard) ?
///
/// Sans cela, une clé `@revoked` hachée (`HashKnownHosts yes` est le défaut de
/// Debian et d'Ubuntu) passerait pour un premier contact. Le condensat est un
/// HMAC-SHA1 du nom, clé = le sel. Un sel ou un condensat illisible est
/// retenu : dans le doute, refuser.
fn motif_hache_vise(motif: &str, hote: &str, port: u16) -> bool {
    use hmac::{KeyInit as _, Mac as _};
    let Some(reste) = motif.strip_prefix("|1|") else {
        return false;
    };
    let mut parties = reste.split('|');
    let decoder = |p: Option<&str>| p.and_then(|p| data_encoding::BASE64.decode(p.as_bytes()).ok());
    let (Some(sel), Some(condensat)) = (decoder(parties.next()), decoder(parties.next())) else {
        return true;
    };
    let avec_port = format!("[{hote}]:{port}");
    let noms = [hote, avec_port.as_str()];
    noms.iter().any(|nom| {
        hmac::Hmac::<sha1::Sha1>::new_from_slice(&sel).is_ok_and(|mac| {
            mac.chain_update(nom.as_bytes())
                .verify_slice(&condensat)
                .is_ok()
        })
    })
}

/// Extrait le nom d'hôte d'un motif de `known_hosts`, en retirant la forme
/// `[hôte]:port` (celle qu'OpenSSH écrit pour un port non standard) et un
/// éventuel `:port` nu.
///
/// Sans la forme crochetée, une clé `@revoked` sur un port non standard ne
/// viserait aucun hôte et serait réapprise. Un IPv6 littéral nu (plusieurs
/// `:`) n'est pas tronqué.
fn hote_de_motif_known_hosts(motif: &str) -> &str {
    let motif = motif.trim();
    if let Some(reste) = motif.strip_prefix('[') {
        if let Some((h, _)) = reste.split_once("]:") {
            return h;
        }
        return reste.strip_suffix(']').unwrap_or(reste);
    }
    match motif.rsplit_once(':') {
        Some((h, port))
            if !h.contains(':') && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) =>
        {
            h
        }
        _ => motif,
    }
}

fn marqueur_bloquant_dans(contenu: &str, hote: &str, port: u16) -> Option<String> {
    for ligne in contenu.lines() {
        let l = ligne.trim();
        if !l.starts_with('@') {
            continue;
        }
        let mut mots = l.split_whitespace();
        let marqueur = mots.next()?;
        if marqueur != "@revoked" && marqueur != "@cert-authority" {
            continue;
        }
        let Some(hotes) = mots.next() else { continue };
        if hotes.split(',').any(|h| {
            if h.starts_with("|1|") {
                motif_hache_vise(h, hote, port)
            } else {
                hote_de_motif_known_hosts(h) == hote
            }
        }) {
            return Some(marqueur.to_owned());
        }
    }
    None
}

/// Le fichier est-il là sans qu'on puisse l'ouvrir ?
///
/// Séparé du chemin pour être exerçable sans toucher au `HOME` du processus,
/// que tous les tests partagent. C'est la différence entre refuser une clé
/// qu'on ne peut pas vérifier et l'apprendre en silence.
fn fichier_present_mais_illisible(chemin: &std::path::Path) -> bool {
    // On tente une vraie LECTURE, pas seulement l'ouverture : sous Unix, ouvrir
    // un répertoire réussit (c'est la lecture qui échoue). Un fichier vide se
    // lit sans erreur et n'est pas signalé : c'est un premier contact.
    if !chemin.exists() {
        return false;
    }
    // Écarté AVANT toute ouverture : un tube nommé sans écrivain bloquerait le
    // `File::open` ci-dessous pour toujours.
    if !est_fichier_ordinaire(chemin) {
        return true;
    }
    std::fs::File::open(chemin)
        .and_then(|mut f| {
            use std::io::Read as _;
            let mut octet = [0u8; 1];
            f.read(&mut octet).map(|_| ())
        })
        .is_err()
}

/// `whoami::username()` est faillible (compte système illisible, environnement
/// minimal). Un client SSH a toujours besoin d'un nom : on retombe sur `$USER`,
/// puis sur "user", plutôt que d'échouer.
#[must_use]
pub fn current_username() -> String {
    whoami::username()
        .ok()
        .or_else(|| std::env::var("USER").ok())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "user".to_string())
}

pub const PASSWORD_REQUIRED: &str = "[AVASH_PASSWORD_REQUIRED]";

/// Marqueur d'un mot de passe essayé puis refusé, quand le serveur en accepte
/// encore un : l'interface redemande alors la saisie en disant le refus, comme
/// OpenSSH, et borne elle-même le nombre d'essais. Distinct de
/// [`PASSWORD_REQUIRED`], qui ne naît que sans mot de passe : un refus ne doit
/// pas se lire comme un simple oubli de saisie.
pub const PASSWORD_REFUSED: &str = "[AVASH_PASSWORD_REFUSED]";

/// Marqueur placé en tête du message quand la clé d'hôte a CHANGÉ. L'interface
/// le reconnaît pour proposer d'oublier l'ancienne clé et réessayer.
pub const HOST_KEY_CHANGED: &str = "[AVASH_HOST_KEY_CHANGED]";

/// Longueur maximale d'un texte venu du réseau dans un message d'erreur.
const TEXTE_DISTANT_MAX: usize = 200;

/// Neutralise un texte fourni par la machine d'en face avant de l'insérer dans
/// un message destiné à l'interface.
///
/// Les marqueurs `[AVASH_…]` sont un canal de commande entre le cœur et
/// l'interface (`[AVASH_HOST_KEY_CHANGED]` propose d'oublier une clé d'hôte) :
/// un serveur hostile ne doit pas pouvoir en écrire un dans une invite
/// `keyboard-interactive`, ni envoyer de séquences ANSI au terminal. On coupe
/// donc à l'entrée : caractères de contrôle, marqueurs internes, longueur.
#[must_use]
pub fn texte_distant_sur(brut: &str) -> String {
    let sans_controle: String = brut
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let sans_marqueur = sans_marqueurs_internes(&sans_controle);
    let propre = sans_marqueur.trim();
    if propre.chars().count() <= TEXTE_DISTANT_MAX {
        return propre.to_string();
    }
    let garde: String = propre.chars().take(TEXTE_DISTANT_MAX).collect();
    format!("{}…", garde.trim_end())
}

/// Retire toute séquence `[AVASH_…]`, y compris mal formée : le préfixe seul
/// suffirait à un futur marqueur, on ne le laisse jamais repasser.
fn sans_marqueurs_internes(texte: &str) -> String {
    const DEBUT: &str = "[AVASH_";
    let mut sortie = String::with_capacity(texte.len());
    let mut reste = texte;
    while let Some(i) = reste.find(DEBUT) {
        sortie.push_str(&reste[..i]);
        let apres = &reste[i + DEBUT.len()..];
        // Un marqueur bien formé se referme sur `]` après des majuscules ; on
        // avale alors le tout. Sinon on n'avale que le préfixe, mais on avance
        // toujours, pour ne jamais boucler.
        reste = match apres.find(']') {
            Some(j)
                if apres[..j]
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c == '_') =>
            {
                &apres[j + 1..]
            }
            _ => apres,
        };
    }
    sortie.push_str(reste);
    sortie
}

#[derive(Clone)]
pub struct ClientAuth {
    pub user: String,
    /// Chemin de la clé privée (OpenSSH). À défaut, l'agent SSH est tenté.
    pub key_path: Option<PathBuf>,
    /// Effacé à sa libération, clones compris : une `String` ordinaire
    /// laisserait le mot de passe dans le tas, donc dans un vidage mémoire ou
    /// sur le swap.
    pub password: Option<zeroize::Zeroizing<String>>,
}

/// Raison d'un refus de clé d'hôte, partagée entre le handler et l'appelant.
///
/// `check_server_key` ne peut renvoyer qu'un `russh::Error` sans message : sans
/// ce canal, l'utilisateur ne verrait qu'un "Unknown key" opaque.
type HostKeyVerdict = Arc<std::sync::Mutex<Option<String>>>;

/// Temps au-delà duquel des octets envoyés et jamais acquittés font abandonner
/// la connexion TCP d'une session.
///
/// russh vide sa file d'envoi hors de sa boucle d'événements, sans délai : une
/// coupure réseau en plein envoi remplit le tampon du noyau, le keepalive ne
/// part plus, et l'onglet reste muet jusqu'à l'abandon de la pile TCP (environ
/// 924 s sous Linux). L'option n'agit que si des octets attendent leur accusé :
/// une session calme reste jugée par le keepalive (30 s, trois essais). 90 s
/// aligne les deux détections. Seul le premier maillon d'un `ProxyJump` est une
/// socket locale : c'est le seul lien TCP réglable ici.
pub const ABANDON_TCP: std::time::Duration = std::time::Duration::from_secs(90);

/// Pose `ABANDON_TCP` sur la socket d'une session : `TCP_USER_TIMEOUT` sous
/// Linux, `TCP_MAXRT` sous Windows (où l'abandon par défaut, cinq
/// retransmissions, est déjà de l'ordre de la demi-minute : l'option l'aligne
/// sur Linux plutôt qu'elle ne le raccourcit). Ailleurs, rien : macOS n'offre
/// pas d'équivalent public par socket.
fn borner_les_acquittements(socket: &tokio::net::TcpStream) -> std::io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        socket2::SockRef::from(socket).set_tcp_user_timeout(Some(ABANDON_TCP))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket as _;
        use windows_sys::Win32::Networking::WinSock::{
            setsockopt, WSAGetLastError, IPPROTO_TCP, SOCKET, SOCKET_ERROR, TCP_MAXRT,
        };
        // `TCP_MAXRT` se donne en secondes, dans un DWORD (4 octets).
        const LONGUEUR_DWORD: i32 = 4;
        let secondes = u32::try_from(ABANDON_TCP.as_secs()).unwrap_or(u32::MAX);
        let valeur = secondes.to_ne_bytes();
        // SAFETY: la socket vient d'un `TcpStream` vivant, emprunté pour toute
        // la durée de l'appel, donc son descripteur est valide ; le tampon
        // `valeur` vit sur la pile jusqu'au retour et sa longueur (4 octets,
        // un DWORD) est celle que `TCP_MAXRT` attend.
        let rc = unsafe {
            setsockopt(
                socket.as_raw_socket() as SOCKET,
                IPPROTO_TCP,
                TCP_MAXRT,
                valeur.as_ptr(),
                LONGUEUR_DWORD,
            )
        };
        if rc == SOCKET_ERROR {
            // SAFETY: lecture de l'erreur du dernier appel Winsock de ce fil,
            // sans argument ni effet de bord.
            let code = unsafe { WSAGetLastError() };
            return Err(std::io::Error::from_raw_os_error(code));
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
    {
        let _ = socket;
        Ok(())
    }
}

/// Compteurs d'un tunnel, partagés entre le relais et l'interface.
///
/// Atomiques : mis à jour depuis des tâches concurrentes, lus à tout moment
/// par un instantané sans verrou.
#[derive(Debug, Default)]
pub struct ForwardCounters {
    /// Connexions en cours.
    pub active: AtomicU64,
    /// Connexions relayées depuis l'ouverture.
    pub total: AtomicU64,
    /// Octets client -> destination.
    pub bytes_up: AtomicU64,
    /// Octets destination -> client.
    pub bytes_down: AtomicU64,
}

/// Octets reçus d'un canal de tunnel et pas encore remis au client local, au
/// delà desquels la connexion est coupée.
///
/// russh remet chaque `CHANNEL_DATA` sur une file de cent messages en attendant
/// dans la boucle de la session, et rouvre la fenêtre SSH à la réception. Un
/// client local qui ne lit plus gèlerait donc toute la connexion (autres canaux,
/// keepalive). Le canal est lu sans arrêt et ce qui attend le client local est
/// tamponné jusqu'à cette borne (quatre fenêtres de canal) ; au-delà, seule
/// cette connexion est coupée.
pub const RETENUE_MAX_TUNNEL: usize = 8 * 1024 * 1024;

/// Comment s'est terminé le relais d'une connexion de tunnel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinRelais {
    /// Fin ordinaire : les deux côtés ont fini, ou l'un a échoué.
    Normale,
    /// Le client local ne lisait plus et `RETENUE_MAX_TUNNEL` octets
    /// l'attendaient : la connexion a été coupée pour ne pas geler le tunnel.
    ClientMuet,
}

impl ForwardCounters {
    /// Relaie une connexion locale et un canal SSH jusqu'à la fin, en comptant.
    ///
    /// Écrit à la main plutôt que via `copy_bidirectional` : celui-ci ne rend
    /// les volumes qu'à la fin, alors qu'un tunnel porte souvent des
    /// connexions longues (base de données, VNC) que l'interface doit voir
    /// progresser.
    ///
    /// Les deux sens vivent à part, et le canal n'attend jamais le client
    /// local (voir `RETENUE_MAX_TUNNEL`) : la lecture du côté local peut, elle,
    /// s'arrêter, la contre-pression TCP ne gênant que cette connexion.
    /// `local_est_client` : vrai en `-L`/`-D` (le client est sur le poste),
    /// faux en `-R` (le client est chez le serveur), pour ranger les octets
    /// en montants (client vers destination) et descendants.
    pub async fn relay<L, C>(
        &self,
        local: &mut L,
        canal: &mut C,
        local_est_client: bool,
    ) -> FinRelais
    where
        L: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + ?Sized,
        C: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + ?Sized,
    {
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        self.active.fetch_add(1, Ordering::Relaxed);
        self.total.fetch_add(1, Ordering::Relaxed);
        let (vers_canal_compte, vers_local_compte) = if local_est_client {
            (&self.bytes_up, &self.bytes_down)
        } else {
            (&self.bytes_down, &self.bytes_up)
        };
        let (mut local_r, mut local_w) = tokio::io::split(local);
        let (mut canal_r, mut canal_w) = tokio::io::split(canal);
        // Un échec d'écriture d'un côté, ou un client local muet, arrête tout.
        let arret = tokio::sync::Notify::new();
        let muet = std::sync::atomic::AtomicBool::new(false);
        let retenus = AtomicUsize::new(0);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();

        let vers_canal = async {
            let mut buf = vec![0u8; 32 * 1024];
            loop {
                match local_r.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if canal_w.write_all(&buf[..n]).await.is_err() {
                            arret.notify_one();
                            return;
                        }
                        vers_canal_compte.fetch_add(n as u64, Ordering::Relaxed);
                    }
                }
            }
            // Fin de lecture d'un côté : on signale la fin d'écriture à
            // l'autre, qui répondra par son EOF.
            let _ = canal_w.shutdown().await;
        };
        let lecture_canal = async {
            let tx = tx;
            let mut buf = vec![0u8; 32 * 1024];
            loop {
                match canal_r.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if retenus.fetch_add(n, Ordering::Relaxed) + n > RETENUE_MAX_TUNNEL {
                            muet.store(true, Ordering::Relaxed);
                            arret.notify_one();
                            return;
                        }
                        if tx.send(buf[..n].to_vec()).is_err() {
                            return;
                        }
                    }
                }
            }
            // `tx` tombe ici : l'écrivain local videra la file puis fermera.
        };
        let vers_local = async {
            while let Some(octets) = rx.recv().await {
                if local_w.write_all(&octets).await.is_err() {
                    arret.notify_one();
                    return;
                }
                retenus.fetch_sub(octets.len(), Ordering::Relaxed);
                vers_local_compte.fetch_add(octets.len() as u64, Ordering::Relaxed);
            }
            let _ = local_w.shutdown().await;
        };
        tokio::select! {
            _ = async { tokio::join!(vers_canal, lecture_canal, vers_local) } => {}
            () = arret.notified() => {}
        }
        self.active.fetch_sub(1, Ordering::Relaxed);
        if muet.load(Ordering::Relaxed) {
            FinRelais::ClientMuet
        } else {
            FinRelais::Normale
        }
    }
}

/// Message d'une connexion de tunnel coupée faute de lecteur local.
pub const MESSAGE_CLIENT_MUET: &str = "Une connexion du tunnel a été coupée : son client local ne \
     lisait plus ce que le serveur envoyait (8 Mio en attente). Les autres connexions continuent.";

/// Destination locale d'une redirection distante (`ssh -R`).
struct RemoteTarget {
    host: String,
    port: u16,
    counters: Arc<ForwardCounters>,
}

/// Redirections distantes actives sur une session : port écouté par le
/// serveur -> destination locale à joindre pour chaque connexion.
///
/// Le serveur ouvre lui-même un canal `forwarded-tcpip` à chaque client qui
/// frappe à ce port ; le handler consulte cette table pour savoir vers quelle
/// adresse locale relayer.
type RemoteForwards = Arc<std::sync::Mutex<HashMap<u32, Arc<RemoteTarget>>>>;

/// Relais d'agent (`copy_bidirectional` canal <-> agent local) lancés pendant un
/// `run_avec_agent`, conservés pour être interrompus à la fin de la commande.
///
/// Sans cette poignée, un canal `auth-agent@openssh.com` ouvert par le serveur
/// pendant la commande et gardé ouvert survivrait à `GardeAgent::drop`, et le
/// serveur pourrait faire signer l'agent local au-delà de la commande.
type RelaisAgent = Arc<std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>>;

/// Ce que la vérification de la clé d'hôte a conclu pour une session établie.
/// Une clé changée, révoquée ou invérifiable n'apparaît pas ici : la connexion
/// est refusée avant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum EtatCleHote {
    /// La clé présentée est celle que `known_hosts` connaissait déjà.
    Connue,
    /// Premier contact : la clé vient d'être apprise, personne ne l'a comparée
    /// à une empreinte de référence. C'est le moment où une interception passe
    /// inaperçue, d'où l'intérêt de le montrer.
    PremierContact,
}

/// Issue d'une conversation `keyboard-interactive` menée avec le mot de passe.
enum IssueClavier {
    Reussie,
    /// Refusée ; porte les méthodes que le serveur accepte encore (vide quand
    /// il ne l'a pas dit).
    Refusee(Vec<&'static str>),
}

/// Le serveur accepte-t-il un mot de passe, directement ou par une invite PAM ?
/// Seule raison de le demander à l'utilisateur.
fn reclame_un_mot_de_passe(methodes: &[&str]) -> bool {
    methodes
        .iter()
        .any(|m| matches!(*m, "password" | "keyboard-interactive"))
}

/// La méthode par laquelle l'authentification a abouti.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MethodeAuth {
    /// Clé privée lue dans un fichier.
    Cle,
    /// Clé détenue par l'agent SSH du poste.
    Agent,
    /// Mot de passe (`password`).
    MotDePasse,
    /// Mot de passe répondu à une invite PAM (`keyboard-interactive`).
    ClavierInteractif,
    /// Aucune : le serveur a ouvert la session sans rien demander (`none`).
    Aucune,
}

/// État de sécurité d'une session SSH établie : ce que le serveur a prouvé, ce
/// qui a réellement été négocié, et comment l'utilisateur s'est authentifié.
/// Rien n'est déduit de la configuration : chaque champ vient de l'échange.
/// Montré dans la barre d'état de la session.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct SecuriteSession {
    /// Verdict de `known_hosts`. `None` tant que la poignée de main n'a pas
    /// atteint la vérification.
    pub cle_hote: Option<EtatCleHote>,
    /// Type de la clé d'hôte présentée (`ssh-ed25519`, `ssh-rsa`…) : celui de
    /// la clé, pas l'algorithme de signature négocié pour elle.
    pub algorithme_cle_hote: String,
    /// Empreinte SHA-256 de la clé d'hôte, au format d'OpenSSH (`SHA256:…`).
    pub empreinte_cle_hote: String,
    /// Échange de clés négocié.
    pub echange_de_cles: String,
    /// Chiffrement négocié.
    pub chiffrement: String,
    /// Code d'authentification des messages, ou `None` quand le chiffrement
    /// l'intègre (AES-GCM, ChaCha20-Poly1305).
    pub integrite: Option<String>,
    /// Méthode d'authentification qui a abouti.
    pub authentification: Option<MethodeAuth>,
    /// Rebonds (`ProxyJump`) dont la clé vient d'être apprise, `hôte:port`. La
    /// cible peut être connue de longue date et le rebond vu pour la première
    /// fois : c'est lui, alors, qui a pu être intercepté, et il a reçu ses
    /// identifiants. Rempli par [`AvashSession::securite`].
    pub rebonds_premier_contact: Vec<String>,
}

/// Clés d'hôte apprises pendant cette exécution et pas encore montrées comme
/// « premier contact » : `(hôte, port, empreinte SHA-256)`.
///
/// La clé s'écrit dans `known_hosts` pendant l'échange de clés, donc AVANT
/// l'authentification : si une tentative échoue ensuite, ou si la clé est
/// apprise par une commande, un tunnel ou un déploiement de clé, la session
/// suivante la trouverait « connue » sans que personne ait vu le premier
/// contact. Une clé reste donc « premier contact » jusqu'à ce qu'une session
/// l'ait rapportée par [`AvashSession::securite`].
///
/// La liste vit aussi sur disque (`premiers-contacts` dans le répertoire de
/// configuration) pour survivre à une fermeture ou à un autre processus. Le
/// fichier ne décide de rien pour la vérification, qui reste celle de
/// `known_hosts` : le perdre ou le falsifier ne fait que rendre un premier
/// contact muet ou en afficher un de trop. Une écriture qui échoue est
/// journalisée et la mémoire du processus fait le reste.
static CLES_A_MONTRER: std::sync::Mutex<Vec<(String, u16, String)>> =
    std::sync::Mutex::new(Vec::new());

/// Au-delà, les entrées les plus anciennes sortent, du fichier comme de la
/// mémoire : la liste se vide d'elle-même à l'usage, cette borne ne sert qu'à
/// ce qu'un fichier abîmé ou gonflé, ou une longue session, ne coûte rien.
const MAX_CLES_A_MONTRER: usize = 512;

fn chemin_cles_a_montrer() -> Option<PathBuf> {
    Some(
        crate::repertoire_configuration()?
            .join("avash")
            .join("premiers-contacts"),
    )
}

/// Une entrée par ligne : hôte, port et empreinte séparés par une tabulation.
/// Les lignes illisibles sont ignorées.
fn lire_cles_a_montrer(chemin: &std::path::Path) -> Vec<(String, u16, String)> {
    let Ok(texte) = std::fs::read_to_string(chemin) else {
        return Vec::new();
    };
    texte
        .lines()
        .filter_map(|ligne| {
            let mut champs = ligne.split('\t');
            let hote = champs.next()?;
            let port = champs.next()?.parse().ok()?;
            let empreinte = champs.next()?;
            (!hote.is_empty() && !empreinte.is_empty())
                .then(|| (hote.to_owned(), port, empreinte.to_owned()))
        })
        .take(MAX_CLES_A_MONTRER)
        .collect()
}

/// Applique `changer` à la liste du disque et la réécrit si elle a changé.
fn changer_cles_a_montrer(changer: impl FnOnce(&mut Vec<(String, u16, String)>)) {
    let Some(chemin) = chemin_cles_a_montrer() else {
        return;
    };
    let avant = lire_cles_a_montrer(&chemin);
    let mut apres = avant.clone();
    changer(&mut apres);
    if apres.len() > MAX_CLES_A_MONTRER {
        apres.drain(..apres.len() - MAX_CLES_A_MONTRER);
    }
    if apres == avant {
        return;
    }
    let mut texte = String::new();
    for (hote, port, empreinte) in &apres {
        use std::fmt::Write as _;
        // Écrire dans une `String` n'échoue pas.
        let _ = writeln!(texte, "{hote}\t{port}\t{empreinte}");
    }
    if let Err(e) = crate::ecrire_atomiquement(&chemin, texte.as_bytes()) {
        tracing::warn!("premiers contacts à montrer non enregistrés : {e:#}");
    }
}

/// Retient qu'une clé vient d'être apprise et reste à montrer.
fn retenir_cle_a_montrer(hote: &str, port: u16, empreinte: &str) {
    let entree = (hote.to_owned(), port, empreinte.to_owned());
    // Le verrou couvre aussi le fichier : deux connexions simultanées ne se
    // marchent pas dessus dans ce processus.
    let mut cles = CLES_A_MONTRER.verrou();
    if !cles.contains(&entree) {
        cles.push(entree.clone());
    }
    // Même borne que le fichier : sans elle, la liste croîtrait sans fin dans un
    // processus de longue durée, et elle est parcourue à chaque connexion.
    if cles.len() > MAX_CLES_A_MONTRER {
        let surplus = cles.len() - MAX_CLES_A_MONTRER;
        cles.drain(..surplus);
    }
    changer_cles_a_montrer(|liste| {
        if !liste.contains(&entree) {
            liste.push(entree);
        }
    });
}

/// Cette clé a-t-elle été apprise sans avoir encore été montrée ?
fn cle_reste_a_montrer(hote: &str, port: u16, empreinte: &str) -> bool {
    let entree = (hote.to_owned(), port, empreinte.to_owned());
    let cles = CLES_A_MONTRER.verrou();
    cles.contains(&entree)
        || chemin_cles_a_montrer().is_some_and(|c| lire_cles_a_montrer(&c).contains(&entree))
}

/// La clé a été rapportée comme « premier contact » : elle redevient une clé
/// connue pour les sessions suivantes.
fn cle_montree(hote: &str, port: u16, empreinte: &str) {
    let entree = (hote.to_owned(), port, empreinte.to_owned());
    let mut cles = CLES_A_MONTRER.verrou();
    cles.retain(|e| *e != entree);
    changer_cles_a_montrer(|liste| liste.retain(|e| *e != entree));
}

type SecuritePartagee = Arc<std::sync::Mutex<SecuriteSession>>;

/// Un chiffrement qui authentifie lui-même les messages : le code négocié à
/// côté n'est alors pas employé, et l'afficher laisserait croire le contraire.
fn chiffrement_authentifie(nom: &str) -> bool {
    nom.contains("gcm") || nom.contains("poly1305")
}

/// Un algorithme négocié pour chaque sens de la connexion (RFC 4253, 7.1), en
/// un seul libellé : le nom seul quand les deux sens s'accordent, ce qui est
/// le cas ordinaire, sinon chaque nom suivi de son sens (`C→S` du client vers
/// le serveur, `S→C` dans l'autre). `None` : rien dans aucun sens.
fn libelle_par_sens(vers_serveur: Option<&str>, vers_client: Option<&str>) -> Option<String> {
    match (vers_serveur, vers_client) {
        (Some(aller), Some(retour)) if aller == retour => Some(aller.to_owned()),
        (Some(aller), Some(retour)) => Some(format!("{aller} (C→S), {retour} (S→C)")),
        (Some(aller), None) => Some(format!("{aller} (C→S)")),
        (None, Some(retour)) => Some(format!("{retour} (S→C)")),
        (None, None) => None,
    }
}

/// Chiffrement et code d'authentification à montrer pour une session, depuis
/// ce qui a été négocié dans chaque sens. Le code d'un sens n'est retenu que
/// si le chiffrement de ce sens n'authentifie pas lui-même les messages.
fn chiffrement_et_integrite(
    chiffrement_vers_serveur: &str,
    chiffrement_vers_client: &str,
    code_vers_serveur: &str,
    code_vers_client: &str,
) -> (String, Option<String>) {
    let chiffrement = libelle_par_sens(
        Some(chiffrement_vers_serveur),
        Some(chiffrement_vers_client),
    )
    .unwrap_or_default();
    let integrite = libelle_par_sens(
        (!chiffrement_authentifie(chiffrement_vers_serveur)).then_some(code_vers_serveur),
        (!chiffrement_authentifie(chiffrement_vers_client)).then_some(code_vers_client),
    );
    (chiffrement, integrite)
}

/// Handler d'auth + vérification `known_hosts`.
struct AvashAuth {
    host: String,
    port: u16,
    verdict: HostKeyVerdict,
    /// Rempli au fil de la poignée de main, relu par [`AvashSession::securite`].
    securite: SecuritePartagee,
    forwards: RemoteForwards,
    /// L'agent SSH du poste est-il redirigé vers ce serveur en ce moment ?
    /// Levé par `run_avec_agent` le temps d'une commande, jamais autrement :
    /// un serveur qui ouvrirait un canal d'agent hors de ce moment est refusé.
    agent_redirige: Arc<std::sync::atomic::AtomicBool>,
    /// Relais d'agent lancés pour cette session, interrompus à la fin de chaque
    /// commande par `GardeAgent::drop`.
    relais_agent: RelaisAgent,
}

/// Le socket (ou le tube) de l'agent SSH du poste, tel qu'OpenSSH le désigne.
#[cfg(unix)]
async fn ouvrir_agent_local() -> Option<tokio::net::UnixStream> {
    let chemin = std::env::var_os("SSH_AUTH_SOCK")?;
    tokio::net::UnixStream::connect(chemin).await.ok()
}

/// Transports possibles de l'agent SSH du poste sous Windows.
///
/// Défini hors `cfg(windows)` (de la donnée, exerçable partout) pour que
/// le test verrouille l'ordre d'essai sans compiler la couche Windows.
#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
enum TransportAgentWindows {
    /// Tube nommé du service `ssh-agent` d'OpenSSH.
    TubeOpenSsh,
    /// Pageant, l'agent de `PuTTY`.
    Pageant,
}

/// Ordre d'essai des transports de l'agent sous Windows : tube OpenSSH d'abord,
/// puis Pageant. Le MÊME que suivent l'auth (`authenticate_agent`,
/// `agent_has_identities`), et la source unique de l'ordre de la redirection :
/// sinon un poste où seul Pageant tourne s'authentifierait par l'agent mais
/// refuserait le canal `auth-agent@openssh.com` de la copie directe. Type slice
/// (et non tableau fixe) pour que le test constate un ordre incomplet à
/// l'exécution plutôt qu'à la compilation.
#[cfg(any(windows, test))]
const ORDRE_TRANSPORTS_AGENT_WINDOWS: &[TransportAgentWindows] = &[
    TransportAgentWindows::TubeOpenSsh,
    TransportAgentWindows::Pageant,
];

/// Un flux d'octets bidirectionnel vers l'agent, quel que soit son transport.
///
/// `dyn AsyncRead + AsyncWrite` ne se dit pas (deux traits non-auto dans un même
/// objet) : ce trait fourre-tout les réunit pour que le tube OpenSSH et Pageant,
/// de types concrets différents, se rangent dans un même `Box`.
#[cfg(windows)]
trait FluxAgent: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
#[cfg(windows)]
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> FluxAgent for T {}

/// Ouvre le premier transport d'agent disponible, dans l'ordre partagé avec
/// l'auth. Rend un flux BRUT boxé (relayé octet à octet par
/// `copy_bidirectional`), et non l'`AgentClient` de la couche protocole que
/// `connect_pageant` construit : le canal `auth-agent@openssh.com` attend le
/// dialogue d'agent tel quel, pas une couche par-dessus.
#[cfg(windows)]
async fn ouvrir_agent_local() -> Option<Box<dyn FluxAgent>> {
    for transport in ORDRE_TRANSPORTS_AGENT_WINDOWS {
        match transport {
            TransportAgentWindows::TubeOpenSsh => {
                if let Ok(pipe) =
                    tokio::net::windows::named_pipe::ClientOptions::new().open(OPENSSH_AGENT_PIPE)
                {
                    return Some(Box::new(pipe));
                }
            }
            // `PageantStream` est le transport brut de Pageant (celui que russh
            // ouvre lui-même sous `connect_pageant`) : un flux tokio à relayer,
            // pas l'`AgentClient` protocole.
            TransportAgentWindows::Pageant => {
                if let Ok(flux) = pageant::PageantStream::new().await {
                    return Some(Box::new(flux));
                }
            }
        }
    }
    None
}

impl AvashAuth {
    /// Retient ce que la vérification de la clé d'hôte vient d'établir.
    fn noter_cle_hote(&self, etat: EtatCleHote, cle: &russh::keys::PublicKey) {
        let mut securite = self.securite.verrou();
        securite.cle_hote = Some(etat);
        cle.algorithm()
            .as_str()
            .clone_into(&mut securite.algorithme_cle_hote);
        securite.empreinte_cle_hote = cle.fingerprint(russh::keys::HashAlg::Sha256).to_string();
    }
}

impl russh::client::Handler for AvashAuth {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // Un certificat se valide contre une autorité, pas contre known_hosts.
        // On n'en gère pas encore : refuser vaut mieux qu'accepter à l'aveugle.
        let server_public_key = match server_public_key {
            russh::keys::PublicKeyOrCertificate::PublicKey { key, .. } => key,
            russh::keys::PublicKeyOrCertificate::Certificate(_) => {
                *self.verdict.verrou() = Some(
                    "Ce serveur présente un certificat SSH. Avash ne sait pas \
                     encore les valider et refuse la connexion."
                        .into(),
                );
                return Err(russh::Error::UnknownKey);
            }
        };
        // TOFU (Trust On First Use), avec la distinction que fait OpenSSH :
        // hôte inconnu  -> on apprend la clé (premier contact) ;
        // clé CHANGÉE   -> on refuse, sans jamais réapprendre en silence.
        //
        // On lit nous-mêmes les clés enregistrées plutôt que de nous fier au
        // booléen de `check_known_hosts` : celui-ci confond « algorithme
        // différent » avec « hôte inconnu » (voir `juger_cle_hote`).
        // Marqueurs OpenSSH : russh les ignore (simple égalité de chaîne), et
        // une ligne `@revoked srv …` passerait pour un premier contact, la clé
        // révoquée réapprise. On ne sait pas valider une autorité de
        // certification non plus : dans les deux cas, on refuse.
        if let Some(marqueur) = marqueur_bloquant(&self.host, self.port) {
            *self.verdict.verrou() = Some(format!(
                "~/.ssh/known_hosts porte « {marqueur} » pour {}. Avash ne sait pas \
                 traiter ce marqueur et refuse plutôt que de l'ignorer, ce qui \
                 reviendrait à réapprendre une clé que vous avez marquée.",
                self.host
            ));
            return Err(russh::Error::UnknownKey);
        }
        if let Some(verdict) = known_hosts_illisible() {
            *self.verdict.verrou() = Some(verdict);
            return Err(russh::Error::UnknownKey);
        }
        let Some(chemin) = chemin_known_hosts() else {
            *self.verdict.verrou() = Some(
                "Répertoire personnel introuvable : impossible de vérifier \
                 l'identité du serveur. Connexion refusée."
                    .into(),
            );
            return Err(russh::Error::UnknownKey);
        };
        let enregistrees =
            match russh::keys::known_hosts::known_host_keys_path(&self.host, self.port, &chemin) {
                Ok(k) => k,
                Err(e) => {
                    *self.verdict.verrou() =
                        Some(format!("Vérification de la clé d'hôte impossible : {e}"));
                    return Err(russh::Error::UnknownKey);
                }
            };
        match juger_cle_hote(&enregistrees, server_public_key) {
            // Hôte connu, clé identique.
            VerdictCle::Connue => {
                // Connue de `known_hosts`, mais peut-être seulement depuis une
                // tentative de cette exécution qui n'a pas abouti (voir
                // `CLES_A_MONTRER`).
                let empreinte = server_public_key
                    .fingerprint(russh::keys::HashAlg::Sha256)
                    .to_string();
                let etat = if cle_reste_a_montrer(&self.host, self.port, &empreinte) {
                    EtatCleHote::PremierContact
                } else {
                    EtatCleHote::Connue
                };
                self.noter_cle_hote(etat, server_public_key);
                Ok(true)
            }

            // Hôte inconnu : premier contact, on mémorise.
            VerdictCle::PremierContact => {
                // Écriture de known_hosts impossible (`~/.ssh` en lecture seule,
                // dossier synchronisé, fichier en 0444) : on reste fail-closed
                // (là où ssh(1) avertit et continue) mais on pose un verdict qui
                // nomme la cause, au lieu du « Unknown server key » brut de russh.
                if let Err(reason) =
                    apprendre_cle_hote(&chemin, &self.host, self.port, server_public_key)
                {
                    *self.verdict.verrou() = Some(reason);
                    return Err(russh::Error::UnknownKey);
                }
                retenir_cle_a_montrer(
                    &self.host,
                    self.port,
                    &server_public_key
                        .fingerprint(russh::keys::HashAlg::Sha256)
                        .to_string(),
                );
                self.noter_cle_hote(EtatCleHote::PremierContact, server_public_key);
                Ok(true)
            }

            // La clé d'hôte a changé : réinstallation du serveur, ou interception.
            // Dans le doute on refuse : c'est à l'utilisateur de trancher.
            VerdictCle::Changee { ligne: line } => {
                let fp = server_public_key.fingerprint(russh::keys::HashAlg::Sha256);
                *self.verdict.verrou() = Some(format!(
                    "{HOST_KEY_CHANGED} LA CLÉ D'HÔTE A CHANGÉ pour {}:{}.\n\n\
                     Soit le serveur a été réinstallé, soit quelqu'un intercepte \
                     la connexion.\n\n\
                     Nouvelle empreinte présentée :\n{fp}\n\n\
                     Ancienne clé : ligne {} de ~/.ssh/known_hosts.",
                    self.host, self.port, line
                ));
                Err(russh::Error::UnknownKey)
            }
        }
    }

    /// Les algorithmes réellement négociés, relevés à la fin de chaque échange
    /// de clés (le premier, puis chaque renouvellement). Le secret partagé que
    /// russh propose ici n'est ni lu ni conservé.
    async fn kex_done(
        &mut self,
        _secret_partage: Option<&[u8]>,
        noms: &russh::Names,
        _session: &mut russh::client::Session,
    ) -> Result<(), Self::Error> {
        let (chiffrement, integrite) = chiffrement_et_integrite(
            noms.client_cipher.as_ref(),
            noms.server_cipher.as_ref(),
            noms.client_mac.as_ref(),
            noms.server_mac.as_ref(),
        );
        let mut securite = self.securite.verrou();
        noms.kex.as_ref().clone_into(&mut securite.echange_de_cles);
        securite.integrite = integrite;
        securite.chiffrement = chiffrement;
        Ok(())
    }

    /// Canal d'agent ouvert par le serveur : relayé vers l'agent local
    /// **seulement** pendant une commande lancée par `run_avec_agent`. Hors de
    /// ce moment, un serveur qui le tente est refusé : l'agent signe avec les
    /// clés locales, et c'est l'utilisateur qui décide quand le prêter.
    ///
    /// La poignée du relais est conservée dans `relais_agent` pour que
    /// `GardeAgent::drop` l'interrompe à la fin de la commande : sans quoi un
    /// canal gardé ouvert par le serveur continuerait de faire signer l'agent.
    /// Interrompre la tâche lâche le flux du canal, dont le `Drop` (russh
    /// `ChannelCloseOnDrop`) envoie `Close` au serveur.
    async fn server_channel_open_agent_forward(
        &mut self,
        channel: russh::Channel<russh::client::Msg>,
        reply: russh::client::ChannelOpenHandle,
        _session: &mut russh::client::Session,
    ) -> Result<(), Self::Error> {
        if !self
            .agent_redirige
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            reply
                .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }
        let Some(mut agent) = ouvrir_agent_local().await else {
            reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        };
        reply.accept().await;
        let handle = tokio::spawn(async move {
            let mut flux = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut flux, &mut agent).await;
        });
        if let Ok(mut relais) = self.relais_agent.lock() {
            // Purge les relais déjà terminés d'eux-mêmes (canal fermé côté
            // serveur) pour ne pas accumuler sur une session longue.
            relais.retain(|h| !h.is_finished());
            relais.push(handle);
        }
        Ok(())
    }

    /// On ne relaie que vers une destination enregistrée par `remote_forward` :
    /// un serveur malveillant ne peut pas nous faire ouvrir une connexion
    /// locale arbitraire.
    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<russh::client::Msg>,
        _connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: russh::client::ChannelOpenHandle,
        _session: &mut russh::client::Session,
    ) -> Result<(), Self::Error> {
        let (dest, port_zero_en_cours) = {
            let f = self.forwards.verrou();
            (f.get(&connected_port).cloned(), f.contains_key(&0))
        };
        if let Some(target) = dest {
            // On accepte AVANT de joindre la destination : le serveur attend une
            // réponse rapide, et un échec local ferme simplement le canal.
            reply.accept().await;
            tokio::spawn(relayer_vers_le_poste(channel, target));
            return Ok(());
        }
        if !port_zero_en_cours {
            reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        }
        // Une demande d'écoute en port 0 peut être en vol : le serveur, qui
        // écoute déjà, peut envoyer une connexion avant que sa réponse (le port
        // alloué) soit enregistrée par `remote_forward`. On attend donc, dans
        // une tâche (ce gestionnaire tourne dans la boucle de la session, celle
        // qui doit livrer la réponse), que ce port soit enregistré. La garde ne
        // change pas : tout port non enregistré est refusé.
        let forwards = self.forwards.clone();
        tokio::spawn(async move {
            match attendre_port_alloue(&forwards, connected_port).await {
                Some(target) => {
                    reply.accept().await;
                    relayer_vers_le_poste(channel, target).await;
                }
                None => reply.reject(russh::ChannelOpenFailure::ConnectFailed).await,
            }
        });
        Ok(())
    }
}

/// Le plus long qu'une connexion arrivée sur un port alloué attend que
/// `remote_forward` l'enregistre. La réponse du serveur suit de près sa
/// connexion : quelques millisecondes en pratique.
const ATTENTE_PORT_ALLOUE: std::time::Duration = std::time::Duration::from_secs(2);

/// La destination enregistrée pour `port` dès qu'elle l'est, tant qu'une
/// demande d'écoute en port 0 est en vol (clé 0 de la table) et au plus
/// [`ATTENTE_PORT_ALLOUE`]. `None` quand la demande est tranchée sans ce port,
/// ou à l'échéance.
async fn attendre_port_alloue(forwards: &RemoteForwards, port: u32) -> Option<Arc<RemoteTarget>> {
    let echeance = tokio::time::Instant::now() + ATTENTE_PORT_ALLOUE;
    loop {
        {
            let f = forwards.verrou();
            if let Some(target) = f.get(&port) {
                return Some(target.clone());
            }
            if !f.contains_key(&0) {
                return None;
            }
        }
        if tokio::time::Instant::now() >= echeance {
            return None;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
}

/// Relaie un canal `forwarded-tcpip` accepté vers sa destination locale.
async fn relayer_vers_le_poste(
    channel: russh::Channel<russh::client::Msg>,
    target: Arc<RemoteTarget>,
) {
    let Ok(mut local) = tokio::net::TcpStream::connect((target.host.as_str(), target.port)).await
    else {
        let _ = channel.close().await;
        return;
    };
    let mut remote = channel.into_stream();
    // En `-R`, le client est chez le serveur : la machine locale est la
    // destination. Le relais garde le canal lu (voir `RETENUE_MAX_TUNNEL`).
    if target.counters.relay(&mut local, &mut remote, false).await == FinRelais::ClientMuet {
        tracing::warn!("{MESSAGE_CLIENT_MUET}");
    }
}

/// Un rebond (bastion) d'une chaîne `ProxyJump`.
#[derive(Clone)]
pub struct Hop {
    pub addr: String,
    pub port: u16,
    pub auth: ClientAuth,
}

pub struct AvashSession {
    session: russh::client::Handle<AvashAuth>,
    /// L'hôte et le port joints, tels que `known_hosts` les nomme.
    hote: String,
    port: u16,
    securite: SecuritePartagee,
    forwards: RemoteForwards,
    /// Partagé avec le Handler : levé le temps d'un `run_avec_agent`.
    agent_redirige: Arc<std::sync::atomic::AtomicBool>,
    /// Partagé avec le Handler : relais d'agent en cours, interrompus à la fin
    /// de chaque commande par la garde.
    relais_agent: RelaisAgent,
    /// Rebonds gardés vivants : le transport de cette session passe par leurs
    /// canaux ; les lâcher couperait la connexion.
    jumps: Vec<AvashSession>,
}

/// Tube nommé exposé par l'agent d'OpenSSH pour Windows (service `ssh-agent`).
#[cfg(windows)]
const OPENSSH_AGENT_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";

// L'agent SSH n'a pas le même transport selon la plateforme : socket Unix
// désigné par SSH_AUTH_SOCK sur Unix, tube nommé OpenSSH ou Pageant (PuTTY)
// sous Windows. Les deux fonctions ci-dessous portent donc toute la logique,
// génériques sur le transport ; seules les fonctions de connexion, côté
// appelant, sont spécifiques à la plateforme.

/// L'agent détient-il au moins une identité utilisable ?
async fn agent_porte_une_identite<S>(agent: &mut russh::keys::agent::client::AgentClient<S>) -> bool
where
    S: russh::keys::agent::client::AgentStream + Send + Unpin,
{
    agent
        .request_identities()
        .await
        .is_ok_and(|ids| !ids.is_empty())
}

/// Présente chaque identité de l'agent à la session, jusqu'à ce que l'une soit
/// acceptée. L'agent signe le défi : la clé privée ne quitte jamais l'agent.
async fn agent_authentifie<S>(
    session: &mut russh::client::Handle<AvashAuth>,
    user: &str,
    agent: &mut russh::keys::agent::client::AgentClient<S>,
) -> bool
where
    // AgentStream implique AsyncRead + AsyncWrite ; avec Send + Unpin, russh
    // fournit alors automatiquement le signataire attendu par la session.
    S: russh::keys::agent::client::AgentStream + Send + Unpin,
{
    let Ok(identities) = agent.request_identities().await else {
        return false;
    };
    for id in identities {
        // On ne gère que les clés publiques ; les certificats plus tard.
        let russh::keys::agent::AgentIdentity::PublicKey { key, .. } = id else {
            continue;
        };
        let hash = matches!(key.algorithm(), russh::keys::Algorithm::Rsa { .. })
            .then_some(russh::keys::HashAlg::Sha256);
        if let Ok(res) = session
            .authenticate_publickey_with(user, key, hash, agent)
            .await
        {
            if res.success() {
                return true;
            }
        }
    }
    false
}

/// Referme la redirection d'agent avec la commande qui l'avait ouverte, même
/// si elle sort en erreur.
struct GardeAgent {
    drapeau: Arc<std::sync::atomic::AtomicBool>,
    relais: RelaisAgent,
}
impl Drop for GardeAgent {
    fn drop(&mut self) {
        self.drapeau
            .store(false, std::sync::atomic::Ordering::Relaxed);
        // Abaisser le drapeau ne suffit pas : il ne gouverne que l'OUVERTURE de
        // nouveaux canaux, pas ceux déjà relayés. On interrompt donc chaque
        // relais : `abort()` (synchrone) lâche le flux du canal, dont le `Drop`
        // envoie `Close` au serveur et referme le lien vers l'agent.
        if let Ok(mut relais) = self.relais.lock() {
            for h in relais.drain(..) {
                h.abort();
            }
        }
    }
}

/// Bras de `tokio::select!` de `run_avec_agent` : ne se résout que lorsque
/// l'interface lève le drapeau d'annulation. On scrute plutôt qu'on n'attend un
/// `Notify` parce que le drapeau (un `AtomicBool` partagé) est déjà l'outil que
/// tout le reste des transferts consulte.
///
/// Prend l'`Option` et non `&Annulation` : `tokio::select!` évalue l'expression
/// asynchrone de chaque bras même quand sa condition `if` est fausse, donc un
/// `unwrap()` au point d'appel paniquerait sur une commande non annulable. Sans
/// drapeau, ce futur patiente indéfiniment et ne remporte jamais le `select!`.
async fn attendre_leve(annulation: Option<&crate::sftp::Annulation>) {
    match annulation {
        Some(a) => {
            while !a.load(Ordering::Relaxed) {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
        None => std::future::pending::<()>().await,
    }
}

/// Bras `tokio::select!` de la boucle d'exécution bornée : ne se résout qu'à
/// l'échéance fournie. Sans échéance (`run` non borné), il patiente
/// indéfiniment et ne remporte jamais le `select!`, comme `attendre_leve`.
async fn attendre_echeance(echeance: Option<tokio::time::Instant>) {
    match echeance {
        Some(t) => tokio::time::sleep_until(t).await,
        None => std::future::pending::<()>().await,
    }
}

/// Délai de garde de l'établissement d'UN maillon SSH : TCP, bannière,
/// échange de clés et authentification, sous une même échéance.
///
/// Sans borne, un hôte filtré laisse « connexion en cours » ~127 s
/// (retransmissions SYN), et un port qui accepte le TCP puis se tait (tarpit,
/// service gelé) pour toujours. 30 s comme le processus RDP, par maillon,
/// surchargeable par `AVASH_SSH_DELAI` (secondes).
const DELAI_CONNEXION_SSH: std::time::Duration = std::time::Duration::from_secs(30);

/// Délai de la question « l'agent SSH porte-t-il une identité ? », posée avant
/// de demander un mot de passe : un agent bloqué ne doit pas figer le
/// formulaire.
const DELAI_AGENT: std::time::Duration = std::time::Duration::from_secs(3);

/// Le délai de connexion en vigueur : `AVASH_SSH_DELAI` s'il vaut un nombre
/// entier de secondes non nul, 30 s sinon.
fn delai_connexion() -> std::time::Duration {
    delai_depuis(std::env::var("AVASH_SSH_DELAI").ok().as_deref())
}

fn delai_depuis(valeur: Option<&str>) -> std::time::Duration {
    valeur
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|s| *s > 0)
        .map_or(DELAI_CONNEXION_SSH, std::time::Duration::from_secs)
}

/// L'étape d'un maillon qui n'a pas abouti dans le délai : le message dit
/// laquelle, parce que le geste n'est pas le même (hôte éteint, service muet,
/// agent bloqué).
#[derive(Clone, Copy)]
enum Etape {
    Tcp,
    CanalDuRebond,
    Poignee,
    Authentification,
}

fn message_delai(host: &str, port: u16, delai: std::time::Duration, etape: Etape) -> String {
    let duree = if delai.subsec_millis() == 0 {
        format!("{} s", delai.as_secs())
    } else {
        format!("{} ms", delai.as_millis())
    };
    let pourquoi = match etape {
        Etape::Tcp => "connexion TCP sans réponse : hôte éteint, injoignable, ou pare-feu qui ignore la demande ?",
        Etape::CanalDuRebond => "le rebond n'a pas ouvert le canal vers cet hôte",
        Etape::Poignee => "TCP accepté mais pas de bannière SSH ni d'échange de clés : est-ce bien un serveur SSH ?",
        Etape::Authentification => "l'authentification n'a pas abouti : serveur ou agent SSH bloqué ?",
    };
    format!("{host}:{port} n'a pas répondu en {duree} ({pourquoi}).")
}

/// Borne une question posée à l'agent SSH : sans réponse dans le délai, on le
/// tient pour vide (et on le dit au journal) plutôt que d'attendre sans fin.
async fn borne_agent(
    question: impl std::future::Future<Output = bool>,
    delai: std::time::Duration,
) -> bool {
    if let Ok(reponse) = tokio::time::timeout(delai, question).await {
        reponse
    } else {
        tracing::warn!(
            "L'agent SSH n'a pas répondu en {} ms : on le tient pour vide.",
            delai.as_millis()
        );
        false
    }
}

/// Remet un bloc de sortie au canal du terminal SANS attendre : plein, le bloc
/// est gardé en attente et le pump reste libre de servir le clavier. Rend
/// `false` si le canal est fermé (l'onglet est parti).
fn remettre_sortie(
    out_tx: &mpsc::Sender<Vec<u8>>,
    bloc: Vec<u8>,
    en_attente: &mut Option<Vec<u8>>,
) -> bool {
    match out_tx.try_send(bloc) {
        Ok(()) => true,
        Err(mpsc::error::TrySendError::Full(bloc)) => {
            *en_attente = Some(bloc);
            true
        }
        Err(mpsc::error::TrySendError::Closed(_)) => false,
    }
}

/// Plafond de la sortie GARDÉE d'une commande one-shot.
const PLAFOND_SORTIE: usize = 1024 * 1024;

/// Au-delà du plafond, ce qu'on accepte encore de lire, sans le garder, pour
/// obtenir le vrai code de sortie : 64 Mio ou 2 s, le premier atteint.
const PURGE_MAX_OCTETS: u64 = 64 * 1024 * 1024;
const PURGE_MAX_DUREE: std::time::Duration = std::time::Duration::from_secs(2);

/// L'erreur d'une commande plafonnée dont le code de sortie n'a pas pu être
/// obtenu, pour les appelants qui exigent un code (voir [`Sortie::en_paire`]).
const SORTIE_PLAFONNEE: &str = "La sortie de la commande distante dépasse le plafond de 1 Mio, \
     et son code de sortie n'est pas arrivé : code de sortie inconnu.";

/// Le résultat d'une commande one-shot.
///
/// Le `exit-status` arrive après les données : au plafond de 1 Mio, on garde
/// le début, on le dit (`tronquee`), et on continue de lire SANS garder, dans
/// une borne (`PURGE_MAX_OCTETS`, `PURGE_MAX_DUREE`), pour obtenir le vrai
/// code ; s'il n'arrive pas, `code` vaut `None`, jamais un 0 supposé. La borne
/// protège d'un serveur qui répond `cat /dev/zero` : canal fermé au plus tard
/// 2 s ou 64 Mio après le plafond.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sortie {
    /// Sortie standard et d'erreur mêlées, au plus 1 Mio.
    pub texte: String,
    /// Le code envoyé par le serveur ; `None` seulement quand la sortie a été
    /// tronquée et que le code n'est pas arrivé dans la borne.
    pub code: Option<u32>,
    /// La sortie dépassait 1 Mio : `texte` n'en porte que le début.
    pub tronquee: bool,
}

impl Sortie {
    /// La mention qu'un affichage ajoute à une sortie tronquée.
    pub const MENTION_TRONQUEE: &'static str = "[sortie tronquée : seul le premier Mio est gardé]";

    /// Pour les appelants qui exigent un code : le texte (mention de
    /// troncature ajoutée s'il y a lieu) et le code, ou une erreur quand le
    /// code est inconnu.
    ///
    /// # Errors
    /// Si la sortie a été tronquée sans que le code de sortie arrive.
    pub fn en_paire(self) -> Result<(String, u32)> {
        let Some(code) = self.code else {
            anyhow::bail!(SORTIE_PLAFONNEE);
        };
        let mut texte = self.texte;
        if self.tronquee {
            texte.push('\n');
            texte.push_str(Self::MENTION_TRONQUEE);
            texte.push('\n');
        }
        Ok((texte, code))
    }
}

/// Accumule la sortie d'une commande : octets bruts jusqu'au plafond (décodés
/// une fois à la fin), puis purge bornée.
#[derive(Default)]
struct Collecte {
    octets: Vec<u8>,
    tronquee: bool,
    purges: u64,
    fin_purge: Option<tokio::time::Instant>,
}

impl Collecte {
    /// Reçoit un bloc ; `false` quand la purge a atteint sa borne d'octets.
    fn recevoir(&mut self, data: &[u8]) -> bool {
        if self.tronquee {
            self.purges += data.len() as u64;
        } else {
            let place = PLAFOND_SORTIE - self.octets.len();
            if data.len() <= place {
                self.octets.extend_from_slice(data);
                return true;
            }
            self.octets.extend_from_slice(&data[..place]);
            self.tronquee = true;
            self.fin_purge = Some(tokio::time::Instant::now() + PURGE_MAX_DUREE);
            self.purges = (data.len() - place) as u64;
        }
        self.purges < PURGE_MAX_OCTETS
    }

    /// Le texte gardé. Tronqué, il peut finir au milieu d'un caractère : la
    /// fin incomplète est retirée plutôt que changée en U+FFFD.
    fn texte(&self) -> String {
        let mut octets = &self.octets[..];
        if self.tronquee {
            if let Err(e) = std::str::from_utf8(octets) {
                if e.error_len().is_none() {
                    octets = &octets[..e.valid_up_to()];
                }
            }
        }
        String::from_utf8_lossy(octets).into_owned()
    }
}

/// Les échanges de clés proposés, par ordre de préférence : la liste de russh,
/// avec les trois ECDH sur courbes NIST rangés après Curve25519 et avant
/// Diffie-Hellman, à la place qu'`OpenSSH` leur donne. russh les compile sans
/// les proposer de lui-même, et un serveur qui n'offre qu'eux serait refusé.
fn echanges_preferes() -> Vec<russh::kex::Name> {
    let mut liste = russh::Preferred::DEFAULT.kex.into_owned();
    let avant = liste
        .iter()
        .position(|n| n.as_ref().starts_with("diffie-hellman"))
        .unwrap_or(liste.len());
    liste.splice(
        avant..avant,
        [
            russh::kex::ECDH_SHA2_NISTP256,
            russh::kex::ECDH_SHA2_NISTP384,
            russh::kex::ECDH_SHA2_NISTP521,
        ],
    );
    liste
}

impl AvashSession {
    /// Config russh commune (keepalive : détecte une coupure NAT au lieu de
    /// laisser une session zombie).
    ///
    /// Pas d'`inactivity_timeout` : russh l'applique à toute la vie de la
    /// session, pas à la seule phase qui précède l'authentification, et une
    /// session établie est déjà surveillée par le keepalive (30 s, trois
    /// essais). L'établissement est borné par `DELAI_CONNEXION_SSH`.
    fn config() -> Arc<russh::client::Config> {
        Arc::new(russh::client::Config {
            keepalive_interval: Some(std::time::Duration::from_secs(30)),
            keepalive_max: 3,
            // russh laisse l'algorithme de Nagle actif par défaut. Sur une
            // session interactive, une frappe serait retenue tant que le
            // segment précédent n'est pas acquitté, ce qui retarde l'écho du
            // shell. OpenSSH pose TCP_NODELAY sans condition pour cette raison.
            nodelay: true,
            preferred: russh::Preferred {
                kex: std::borrow::Cow::Owned(echanges_preferes()),
                ..russh::Preferred::DEFAULT
            },
            ..Default::default()
        })
    }

    fn handler(
        host: &str,
        port: u16,
    ) -> (
        AvashAuth,
        HostKeyVerdict,
        SecuritePartagee,
        RemoteForwards,
        Arc<std::sync::atomic::AtomicBool>,
        RelaisAgent,
    ) {
        let verdict: HostKeyVerdict = Arc::new(std::sync::Mutex::new(None));
        let securite: SecuritePartagee = Arc::default();
        let forwards: RemoteForwards = Arc::new(std::sync::Mutex::new(HashMap::new()));
        let agent_redirige = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let relais_agent: RelaisAgent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let handler = AvashAuth {
            host: host.to_string(),
            port,
            verdict: verdict.clone(),
            securite: securite.clone(),
            forwards: forwards.clone(),
            agent_redirige: agent_redirige.clone(),
            relais_agent: relais_agent.clone(),
        };
        (
            handler,
            verdict,
            securite,
            forwards,
            agent_redirige,
            relais_agent,
        )
    }

    /// L'état de sécurité de cette session, tel que la poignée de main l'a
    /// établi (une copie : un renouvellement de clés ultérieur ne la modifie
    /// pas, il faut la redemander).
    ///
    /// Rapporter un premier contact le solde : la clé redevient « connue » pour
    /// les sessions suivantes (voir `CLES_A_MONTRER`). Les rebonds de la chaîne
    /// sont interrogés de même, et ceux dont la clé vient d'être apprise sont
    /// nommés dans `rebonds_premier_contact`.
    #[must_use]
    pub fn securite(&self) -> SecuriteSession {
        let mut etat = self.securite.verrou().clone();
        if etat.cle_hote == Some(EtatCleHote::PremierContact) {
            cle_montree(&self.hote, self.port, &etat.empreinte_cle_hote);
        }
        etat.rebonds_premier_contact = self
            .jumps
            .iter()
            .filter(|rebond| rebond.securite().cle_hote == Some(EtatCleHote::PremierContact))
            .map(|rebond| format!("{}:{}", rebond.hote, rebond.port))
            .collect();
        etat
    }

    /// Connexion directe (TCP), sans rebond, bornée par le délai de connexion.
    pub async fn connect(host: &str, port: u16, auth: &ClientAuth) -> Result<Self> {
        Self::connect_borne(host, port, auth, delai_connexion()).await
    }

    /// [`connect`](Self::connect) sous un délai explicite : TCP, bannière,
    /// échange de clés et authentification partagent une même échéance.
    async fn connect_borne(
        host: &str,
        port: u16,
        auth: &ClientAuth,
        delai: std::time::Duration,
    ) -> Result<Self> {
        let echeance = tokio::time::Instant::now() + delai;
        let socket =
            match tokio::time::timeout_at(echeance, tokio::net::TcpStream::connect((host, port)))
                .await
            {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => {
                    return Err(anyhow::Error::new(e))
                        .with_context(|| format!("Connexion SSH à {host}:{port}"))
                }
                Err(_) => return Err(anyhow!(message_delai(host, port, delai, Etape::Tcp))),
            };
        // Le TCP est ouvert ici (pour le borner) et non par
        // `russh::client::connect` : pas d'algorithme de Nagle sur une session
        // interactive (voir `config`).
        if let Err(e) = socket.set_nodelay(true) {
            tracing::warn!("TCP_NODELAY refusé sur {host}:{port} : {e}");
        }
        if let Err(e) = borner_les_acquittements(&socket) {
            tracing::warn!("Délai d'acquittement TCP refusé sur {host}:{port} : {e}");
        }
        Self::etablir(socket, host, port, auth, delai, echeance, false).await
    }

    /// Bannière, échange de clés et authentification sur un flux déjà ouvert
    /// (TCP direct ou canal d'un rebond), sous l'échéance du maillon.
    async fn etablir<S>(
        flux: S,
        host: &str,
        port: u16,
        auth: &ClientAuth,
        delai: std::time::Duration,
        echeance: tokio::time::Instant,
        via_rebond: bool,
    ) -> Result<Self>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let (handler, verdict, securite, forwards, agent_redirige, relais_agent) =
            Self::handler(host, port);
        let poignee = russh::client::connect_stream(Self::config(), flux, handler);
        let mut session = match tokio::time::timeout_at(echeance, poignee).await {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                // Un refus de clé d'hôte porte un message explicite : on le
                // remonte tel quel plutôt que le "Unknown key" de russh.
                if let Some(reason) = verdict.verrou().take() {
                    return Err(anyhow!(reason));
                }
                let ou = if via_rebond { " via le rebond" } else { "" };
                return Err(e).with_context(|| format!("Connexion SSH à {host}:{port}{ou}"));
            }
            Err(_) => return Err(anyhow!(message_delai(host, port, delai, Etape::Poignee))),
        };
        match tokio::time::timeout_at(echeance, Self::authenticate(&mut session, auth)).await {
            Ok(issue) => securite.verrou().authentification = Some(issue?),
            Err(_) => {
                return Err(anyhow!(message_delai(
                    host,
                    port,
                    delai,
                    Etape::Authentification
                )))
            }
        }
        Ok(Self {
            session,
            hote: host.to_owned(),
            port,
            securite,
            forwards,
            agent_redirige,
            relais_agent,
            jumps: Vec::new(),
        })
    }

    /// Connexion à travers zéro, un ou plusieurs rebonds (`ProxyJump`).
    ///
    /// Chaque rebond est joint par un canal `direct-tcpip` ouvert sur le
    /// précédent : exactement ce que fait `ssh -J`. La clé d'hôte de CHAQUE
    /// maillon est vérifiée (`known_hosts`), pas seulement celle de la cible.
    pub async fn connect_via(
        hops: &[Hop],
        host: &str,
        port: u16,
        auth: &ClientAuth,
    ) -> Result<Self> {
        Self::connect_via_borne(hops, host, port, auth, delai_connexion()).await
    }

    /// [`connect_via`](Self::connect_via) sous un délai explicite, compté par
    /// maillon : chaque rebond et la cible ont chacun le leur.
    async fn connect_via_borne(
        hops: &[Hop],
        host: &str,
        port: u16,
        auth: &ClientAuth,
        delai: std::time::Duration,
    ) -> Result<Self> {
        let Some((first, rest)) = hops.split_first() else {
            return Self::connect_borne(host, port, auth, delai).await;
        };
        let mut chain: Vec<AvashSession> = Vec::new();
        let mut current = Self::connect_borne(&first.addr, first.port, &first.auth, delai)
            .await
            .with_context(|| format!("Rebond {}:{}", first.addr, first.port))?;
        for hop in rest {
            let next = current
                .connect_hop(&hop.addr, hop.port, &hop.auth, delai)
                .await
                .with_context(|| format!("Rebond {}:{}", hop.addr, hop.port))?;
            chain.push(current);
            current = next;
        }
        let mut target = current.connect_hop(host, port, auth, delai).await?;
        chain.push(current);
        target.jumps = chain;
        Ok(target)
    }

    /// Ouvre une session SSH sur `host:port` à travers le canal de CE rebond,
    /// sous le délai du maillon.
    async fn connect_hop(
        &self,
        host: &str,
        port: u16,
        auth: &ClientAuth,
        delai: std::time::Duration,
    ) -> Result<Self> {
        let echeance = tokio::time::Instant::now() + delai;
        let ouverture =
            self.session
                .channel_open_direct_tcpip(host, u32::from(port), "127.0.0.1", 0);
        let channel = match tokio::time::timeout_at(echeance, ouverture).await {
            Ok(canal) => {
                canal.with_context(|| format!("Le rebond n'a pas pu joindre {host}:{port}"))?
            }
            Err(_) => {
                return Err(anyhow!(message_delai(
                    host,
                    port,
                    delai,
                    Etape::CanalDuRebond
                )))
            }
        };
        Self::etablir(
            channel.into_stream(),
            host,
            port,
            auth,
            delai,
            echeance,
            true,
        )
        .await
    }

    async fn authenticate(
        session: &mut russh::client::Handle<AvashAuth>,
        auth: &ClientAuth,
    ) -> Result<MethodeAuth> {
        // Raison pour laquelle la clé n'a pas servi (chiffrée par phrase de
        // passe, format non géré, droits) : gardée pour l'erreur finale, pas
        // fatale en soi. L'agent et le mot de passe restent à essayer.
        let mut raison_cle: Option<String> = None;
        if let Some(key_path) = &auth.key_path {
            match russh::keys::load_secret_key(key_path, None) {
                Ok(key) => {
                    // Pour une clé RSA, `None` demanderait le hash historique
                    // SHA-1 (ssh-rsa), refusé par les serveurs OpenSSH récents.
                    // On présente donc rsa-sha2-256. Ignoré pour les autres
                    // types.
                    let hash = matches!(key.algorithm(), russh::keys::Algorithm::Rsa { .. })
                        .then_some(russh::keys::HashAlg::Sha256);
                    let key = russh::keys::PrivateKeyWithHashAlg::new(Arc::new(key), hash);
                    if session
                        .authenticate_publickey(&auth.user, key)
                        .await?
                        .success()
                    {
                        return Ok(MethodeAuth::Cle);
                    }
                }
                Err(e) => {
                    // La clé n'est pas utilisable ici : on passe à l'agent puis
                    // au mot de passe, comme OpenSSH le fait pour une identité
                    // qu'il ne peut pas charger (« no such identity »).
                    raison_cle = Some(format!(
                        "la clé {} n'a pas pu être utilisée : {e:#}",
                        key_path.display()
                    ));
                }
            }
        }
        // Agent SSH : comme OpenSSH, on tente les clés chargées dans l'agent
        // (ssh-agent, gpg-agent, Pageant/pipe sous Windows via connect_env).
        // Une clé déverrouillée une fois, ou sur jeton matériel, évite de
        // saisir quoi que ce soit.
        if Self::authenticate_agent(session, &auth.user).await? {
            return Ok(MethodeAuth::Agent);
        }
        // Ce que le serveur accepte encore, tel qu'il le dit lui-même : le
        // message d'échec nomme ainsi la méthode manquante plutôt qu'un
        // « authentification échouée » sans cause.
        let mut restantes: Vec<&'static str> = Vec::new();
        if let Some(password) = &auth.password {
            let issue = session
                .authenticate_password(&auth.user, password.as_str())
                .await?;
            if issue.success() {
                return Ok(MethodeAuth::MotDePasse);
            }
            if let russh::client::AuthResult::Failure {
                remaining_methods, ..
            } = &issue
            {
                restantes = remaining_methods.iter().map(<&str>::from).collect();
            }
            // `password` refusé ne veut pas dire « mauvais mot de passe » : un
            // hôte dont PAM mène l'authentification désactive souvent
            // `PasswordAuthentication` et fait conduire la conversation par PAM,
            // en `keyboard-interactive`. OpenSSH bascule de même.
            match Self::authenticate_clavier(session, &auth.user, password.as_str()).await? {
                IssueClavier::Reussie => return Ok(MethodeAuth::ClavierInteractif),
                // La dernière réponse du serveur fait foi pour ce qu'il
                // accepte encore.
                IssueClavier::Refusee(apres) if !apres.is_empty() => restantes = apres,
                IssueClavier::Refusee(_) => {}
            }
        }
        // Marqueur reconnu par l'interface : elle demande alors le mot de
        // passe et retente, plutôt que d'afficher un échec sans recours.
        // La raison de l'échec de la clé n'apparaît qu'ici, en fin de course,
        // pour ne pas masquer un succès par l'agent ou le mot de passe.
        let detail_cle = raison_cle.as_deref().map_or_default(|r| format!(" ({r})"));
        if auth.password.is_none() {
            // Le mot de passe ne se demande que si le serveur en accepte un,
            // sinon il serait tapé en vain. Comme OpenSSH, une requête `none`
            // obtient la liste des méthodes acceptées ; sshd ne la compte pas
            // comme un échec.
            let methodes = match session.authenticate_none(&auth.user).await? {
                russh::client::AuthResult::Success => return Ok(MethodeAuth::Aucune),
                russh::client::AuthResult::Failure {
                    remaining_methods, ..
                } => remaining_methods
                    .iter()
                    .map(<&str>::from)
                    .collect::<Vec<_>>(),
            };
            if !reclame_un_mot_de_passe(&methodes) {
                return Err(anyhow!(
                    "Le serveur n'accepte pas de mot de passe pour « {} » ; il propose : {}. \
                     Aucune clé déclarée ni chargée dans l'agent n'a été acceptée.{detail_cle}",
                    auth.user,
                    if methodes.is_empty() {
                        "aucune méthode".to_owned()
                    } else {
                        methodes.join(", ")
                    }
                ));
            }
            return Err(anyhow!(
                "{PASSWORD_REQUIRED} Aucune méthode d'authentification n'a abouti pour « {} ». \
                 Un mot de passe est nécessaire.{detail_cle}",
                auth.user
            ));
        }
        if restantes.is_empty() {
            return Err(anyhow!(
                "Authentification échouée pour {}.{detail_cle}",
                auth.user
            ));
        }
        // Le mot de passe a été refusé et le serveur en prend encore un : une
        // nouvelle saisie a un sens. Sinon (clé seule désormais), redemander
        // ferait taper en vain, et l'échec reste sans marqueur.
        let marqueur = if reclame_un_mot_de_passe(&restantes) {
            format!("{PASSWORD_REFUSED} ")
        } else {
            String::new()
        };
        Err(anyhow!(
            "{marqueur}Authentification échouée pour {}. Le serveur propose encore : {}.{detail_cle}",
            auth.user,
            restantes.join(", ")
        ))
    }

    /// Le message d'échec qui nomme l'invite à laquelle Avash ne sait pas
    /// répondre. Extrait de `authenticate_clavier` pour être testable : le
    /// texte de l'invite vient du SERVEUR, donc d'une source non fiable.
    fn message_prompt_non_supporte(prompt: &str) -> String {
        format!(
            "Le serveur demande « {} », qui n'est pas un mot de passe \
             (la réponse s'afficherait en clair). Avash ne sait pas \
             encore répondre à une authentification à plusieurs facteurs.",
            texte_distant_sur(prompt)
        )
    }

    /// Authentification `keyboard-interactive`, en répondant le mot de passe.
    ///
    /// C'est le mécanisme par lequel un serveur délègue la conversation à PAM :
    /// il pose des questions, le client répond. Le cas courant est une invite
    /// unique et masquée (« Password: »), à laquelle on répond le mot de passe
    /// déjà saisi.
    ///
    /// **On ne répond pas à n'importe quoi.** Une invite en clair (`echo`),
    /// c'est-à-dire dont la réponse s'affiche, n'est pas un mot de passe : ce
    /// peut être un code à usage unique, une question de sécurité, un choix de
    /// second facteur. Y envoyer le mot de passe le livrerait en clair à
    /// l'écran du serveur, et n'aboutirait pas. Dans ce cas on renonce en
    /// nommant ce que le serveur demandait, ce qui vaut mieux qu'un échec muet.
    async fn authenticate_clavier(
        session: &mut russh::client::Handle<AvashAuth>,
        user: &str,
        password: &str,
    ) -> Result<IssueClavier> {
        use russh::client::KeyboardInteractiveAuthResponse as Reponse;

        // Le serveur peut enchaîner plusieurs tours ; on borne pour ne pas
        // tourner indéfiniment face à un serveur qui pose sans fin.
        const TOURS_MAX: usize = 8;
        let mut reponse = session
            .authenticate_keyboard_interactive_start(user.to_owned(), None)
            .await?;
        for _ in 0..TOURS_MAX {
            match reponse {
                Reponse::Success => return Ok(IssueClavier::Reussie),
                Reponse::Failure {
                    remaining_methods, ..
                } => {
                    return Ok(IssueClavier::Refusee(
                        remaining_methods.iter().map(<&str>::from).collect(),
                    ))
                }
                Reponse::InfoRequest { prompts, .. } => {
                    // Un tour sans question : le serveur se contente d'afficher
                    // quelque chose (bannière PAM). On répond une liste vide.
                    if let Some(clair) = prompts.iter().find(|p| p.echo) {
                        return Err(anyhow!(Self::message_prompt_non_supporte(&clair.prompt)));
                    }
                    let reponses = vec![password.to_owned(); prompts.len()];
                    reponse = session
                        .authenticate_keyboard_interactive_respond(reponses)
                        .await?;
                }
            }
        }
        Ok(IssueClavier::Refusee(Vec::new()))
    }

    /// L'agent SSH expose-t-il au moins une identité ? Permet à l'interface de
    /// ne PAS réclamer de mot de passe quand l'agent peut authentifier.
    ///
    /// Bornée à 3 s : un agent qui accepte la connexion et ne répond plus
    /// figerait l'ouverture de l'onglet.
    pub async fn agent_has_identities() -> bool {
        borne_agent(Self::identites_agent(), DELAI_AGENT).await
    }

    /// Le socket de l'agent désigné par `SSH_AUTH_SOCK` porte-t-il une identité ?
    #[cfg(unix)]
    async fn identites_sur_socket(chemin: &Path) -> bool {
        use russh::keys::agent::client::AgentClient;
        let Ok(mut agent) = AgentClient::connect_uds(chemin).await else {
            return false;
        };
        agent_porte_une_identite(&mut agent).await
    }

    async fn identites_agent() -> bool {
        #[cfg(unix)]
        {
            let Some(chemin) = std::env::var_os("SSH_AUTH_SOCK") else {
                return false;
            };
            Self::identites_sur_socket(Path::new(&chemin)).await
        }
        #[cfg(windows)]
        {
            // Import local à cette branche : elle seule s'en sert, la branche
            // Unix passe par `identites_sur_socket`.
            use russh::keys::agent::client::AgentClient;
            if let Ok(mut agent) = AgentClient::connect_named_pipe(OPENSSH_AGENT_PIPE).await {
                if agent_porte_une_identite(&mut agent).await {
                    return true;
                }
            }
            let Ok(mut agent) = AgentClient::connect_pageant().await else {
                return false;
            };
            agent_porte_une_identite(&mut agent).await
        }
    }

    /// Tente l'authentification via l'agent SSH. `Ok(true)` si une clé de
    /// l'agent a été acceptée. Une absence d'agent n'est pas une erreur.
    async fn authenticate_agent(
        session: &mut russh::client::Handle<AvashAuth>,
        user: &str,
    ) -> Result<bool> {
        use russh::keys::agent::client::AgentClient;
        #[cfg(unix)]
        {
            let Ok(mut agent) = AgentClient::connect_env().await else {
                return Ok(false);
            };
            Ok(agent_authentifie(session, user, &mut agent).await)
        }
        #[cfg(windows)]
        {
            if let Ok(mut agent) = AgentClient::connect_named_pipe(OPENSSH_AGENT_PIPE).await {
                if agent_authentifie(session, user, &mut agent).await {
                    return Ok(true);
                }
            }
            let Ok(mut agent) = AgentClient::connect_pageant().await else {
                return Ok(false);
            };
            Ok(agent_authentifie(session, user, &mut agent).await)
        }
    }

    /// Exécution one-shot : sortie (stdout ET stderr mêlés, `ExtendedData`
    /// compris) + exit code. Le mélange est voulu : la sonde d'OS
    /// (`osinfo::parse_probe_output`) tolère le bruit de stderr d'un shell
    /// distant.
    ///
    /// Un code de sortie n'est rendu que si le serveur en a envoyé un : une
    /// commande tuée par un signal, ou un canal fermé sans statut, rend une
    /// erreur et non un `0` de complaisance. Une sortie de plus de 1 Mio rend
    /// son début, la mention de troncature et le vrai code, ou une erreur si ce
    /// code n'arrive pas (voir [`Sortie`] et [`run_detaille`](Self::run_detaille)).
    pub async fn run(&mut self, command: &str) -> Result<(String, u32)> {
        self.executer_borne(command, None).await?.en_paire()
    }

    /// Comme [`run`](Self::run), avec le détail d'une sortie tronquée : le
    /// premier Mio, le drapeau `tronquee`, et le code de sortie s'il a pu être
    /// obtenu. Une sortie non tronquée sans code reste une erreur.
    pub async fn run_detaille(&mut self, command: &str) -> Result<Sortie> {
        self.executer_borne(command, None).await
    }

    /// Comme [`run`](Self::run), mais borné dans le temps : au terme de `delai`,
    /// on ferme le canal exec et l'on rend une erreur, au lieu de laisser la
    /// commande courir.
    ///
    /// Un `tokio::time::timeout` posé par-dessus `run` ne suffit pas : à
    /// l'échéance le futur est lâché, mais `russh::Channel` n'envoie pas de
    /// `CHANNEL_CLOSE` à sa chute et le client continue de réalimenter la
    /// fenêtre, si bien qu'un serveur lent débiterait toute la vie de l'onglet.
    /// En bornant à l'intérieur, on ferme le canal avant de rendre.
    pub async fn run_borne(
        &mut self,
        command: &str,
        delai: std::time::Duration,
    ) -> Result<(String, u32)> {
        self.executer_borne(command, Some(tokio::time::Instant::now() + delai))
            .await?
            .en_paire()
    }

    /// Boucle d'exécution one-shot partagée par `run` (échéance `None`) et
    /// `run_borne` (échéance `Some`).
    async fn executer_borne(
        &mut self,
        command: &str,
        echeance: Option<tokio::time::Instant>,
    ) -> Result<Sortie> {
        let mut channel = self.session.channel_open_session().await?;
        channel.exec(false, command).await?;
        // Octets bruts, décodés une seule fois à la fin : un caractère
        // multi-octets peut tomber à cheval sur deux `CHANNEL_DATA`, et le
        // décoder bloc par bloc le changerait en deux U+FFFD.
        let mut stdout = Collecte::default();
        let mut exit_code = 0u32;
        let mut statut_recu = false;
        let mut signal_recu: Option<String> = None;

        // Ne PAS casser sur Eof : dans le protocole SSH, `exit-status` arrive
        // APRÈS l'EOF. On laisse la boucle courir jusqu'à la fermeture du
        // canal (`wait()` rend None), ou jusqu'à Close.
        //
        // La sortie gardée est plafonnée : un serveur hostile (clé d'hôte déjà
        // connue) pourrait répondre `cat /dev/zero` à la sonde d'OS et faire
        // allouer des gigaoctets à tout le processus. Aucun appelant de `run`
        // n'attend plus que quelques kilo-octets.
        let mut expire = false;
        loop {
            tokio::select! {
                msg = channel.wait() => {
                    let Some(msg) = msg else { break };
                    match msg {
                        russh::ChannelMsg::Data { ref data }
                        | russh::ChannelMsg::ExtendedData { ref data, .. } => {
                            if !stdout.recevoir(data) {
                                break; // purge au bout de sa borne d'octets
                            }
                        }
                        russh::ChannelMsg::ExitStatus { exit_status } => {
                            exit_code = exit_status;
                            statut_recu = true;
                        }
                        // Commande tuée par un signal côté distant : le serveur
                        // envoie `exit-signal` et JAMAIS `exit-status`
                        // (RFC 4254 §6.10). On note le signal et on sort par le
                        // bas, pour fermer le canal comme toute autre sortie.
                        russh::ChannelMsg::ExitSignal {
                            ref signal_name, ..
                        } => {
                            signal_recu = Some(format!("{signal_name:?}"));
                            break;
                        }
                        russh::ChannelMsg::Close => break,
                        _ => {}
                    }
                }
                // Sans échéance, ce bras ne se résout jamais. Le futur `wait()`
                // abandonné, on ferme le canal HORS du `select!` (pas de double
                // emprunt).
                () = attendre_echeance(echeance) => {
                    expire = true;
                    break;
                }
                // Purge au bout de sa durée : sans plafond atteint, ce bras ne
                // se résout jamais.
                () = attendre_echeance(stdout.fin_purge) => break,
            }
        }
        // On ferme sur TOUTE sortie (plafond, échéance, EOF, Close) :
        // `russh::Channel` n'envoie pas de CHANNEL_CLOSE à sa chute et le client
        // réalimente la fenêtre quoi qu'il arrive. `close()` retire le canal de
        // la table du client, la fenêtre n'est plus réalimentée, le serveur cale.
        // Inoffensif quand le canal est déjà clos.
        let _ = channel.close().await;
        if expire {
            anyhow::bail!("La commande distante n'a pas répondu dans le délai imparti.");
        }
        if let Some(signal) = signal_recu {
            anyhow::bail!("La commande distante a été interrompue par un signal ({signal}).");
        }
        if stdout.tronquee {
            return Ok(Sortie {
                texte: stdout.texte(),
                code: statut_recu.then_some(exit_code),
                tronquee: true,
            });
        }
        // Un canal fermé sans statut (commande tuée, lien coupé) ne vaut pas
        // succès : sans `ExitStatus`, pas de code 0 par défaut.
        if !statut_recu {
            anyhow::bail!(
                "La commande distante s'est terminée sans code de sortie \
                 (canal fermé prématurément) : issue inconnue."
            );
        }
        Ok(Sortie {
            texte: stdout.texte(),
            code: Some(exit_code),
            tronquee: false,
        })
    }

    /// Exécution one-shot avec l'agent SSH local redirigé vers le serveur, le
    /// temps de la commande : c'est ce qui permet à ce serveur de se connecter
    /// à un autre avec les clés locales (copie directe d'un hôte à un autre,
    /// `scp` lancé là-bas). Sortie standard et d'erreur mêlées, bornées à un
    /// mébioctet (au-delà, voir [`Sortie`]), et le code de sortie.
    ///
    /// La redirection n'est ouverte que pendant cet appel : avant, après, ou
    /// pour toute autre commande, un canal d'agent demandé par le serveur est
    /// refusé. La fin de la commande interrompt aussi les canaux ouverts
    /// pendant elle (voir `GardeAgent::drop`).
    ///
    /// `annulation` (quand elle est fournie) rend la commande interruptible :
    /// l'interface la lève pour annuler une copie directe, sans quoi la session
    /// source resterait verrouillée et l'agent prêté jusqu'au bout du transfert.
    /// On scrute donc le drapeau entre deux blocs et, quand il est levé, on
    /// ferme le canal exec : le serveur envoie SIGHUP au scp distant, la garde
    /// referme la redirection d'agent en sortant, et l'appelant reçoit `ANNULE`.
    pub async fn run_avec_agent(
        &self,
        command: &str,
        annulation: Option<&crate::sftp::Annulation>,
    ) -> Result<(String, u32)> {
        let drapeau = self.agent_redirige.clone();
        drapeau.store(true, std::sync::atomic::Ordering::Relaxed);
        // Quoi qu'il arrive, la redirection se referme avec la commande : le
        // drapeau retombe ET les relais d'agent déjà ouverts sont interrompus.
        let _garde = GardeAgent {
            drapeau,
            relais: self.relais_agent.clone(),
        };

        let mut channel = self.session.channel_open_session().await?;
        channel
            .agent_forward(true)
            .await
            .context("demande de redirection d'agent")?;
        // `agent_forward(true)` ne fait qu'ENVOYER la requête (`want_reply =
        // true`) ; le verdict arrive plus tard en `ChannelMsg::Success` ou
        // `Failure`. On le consomme AVANT `exec` pour qu'un serveur en
        // `AllowAgentForwarding no` soit signalé comme tel, et non par un
        // « Permission denied (publickey) » du `scp` lancé là-bas.
        //
        // Attente BORNÉE, et silence = on continue : russh 0.63 côté serveur
        // répond par un message GLOBAL que le client ne voit pas sur le canal,
        // et un pair non conforme peut se taire malgré `want_reply`.
        let refuse = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                match channel.wait().await {
                    Some(russh::ChannelMsg::Success) => break false,
                    Some(russh::ChannelMsg::Failure) => break true,
                    // Canal clos avant tout verdict : on laisse `exec` échouer.
                    Some(russh::ChannelMsg::Close | russh::ChannelMsg::Eof) | None => break false,
                    // Ajustement de fenêtre, etc. : on attend encore le verdict.
                    Some(_) => {}
                }
            }
        })
        .await
        .unwrap_or(false);
        if refuse {
            anyhow::bail!(
                "Le serveur refuse la redirection d'agent (AllowAgentForwarding). \
                 La copie directe d'hôte à hôte a besoin de vos clés là-bas."
            );
        }
        channel.exec(false, command).await?;
        // Décodée une seule fois à la fin, comme dans `executer_borne`.
        let mut sortie = Collecte::default();
        let mut exit_code = 0u32;
        let mut statut_recu = false;
        let mut signal_recu: Option<String> = None;
        let mut annule = false;
        loop {
            tokio::select! {
                msg = channel.wait() => {
                    let Some(msg) = msg else { break };
                    match msg {
                        russh::ChannelMsg::Data { ref data }
                        | russh::ChannelMsg::ExtendedData { ref data, .. } => {
                            if !sortie.recevoir(data) {
                                break; // purge au bout de sa borne d'octets
                            }
                        }
                        russh::ChannelMsg::ExitStatus { exit_status } => {
                            exit_code = exit_status;
                            statut_recu = true;
                        }
                        // Commande tuée par un signal : pas de code de sortie,
                        // mais un échec. On note le signal et on sort par le bas,
                        // pour fermer le canal comme toute autre sortie.
                        russh::ChannelMsg::ExitSignal {
                            ref signal_name, ..
                        } => {
                            signal_recu = Some(format!("{signal_name:?}"));
                            break;
                        }
                        russh::ChannelMsg::Close => break,
                        _ => {}
                    }
                }
                // Sans drapeau, ce bras patiente sans jamais se résoudre. On
                // ferme le canal hors du `select!`, une fois le futur `wait()`
                // abandonné, pour ne pas emprunter `channel` deux fois.
                () = attendre_leve(annulation) => {
                    annule = true;
                    break;
                }
                () = attendre_echeance(sortie.fin_purge) => break,
            }
        }
        // On ferme le canal sur TOUTE sortie de la boucle : sans cela, au
        // plafond, le client continuerait de réalimenter la fenêtre (voir
        // `executer_borne`). Inoffensif si déjà clos.
        let _ = channel.close().await;
        if annule {
            anyhow::bail!(crate::sftp::ANNULE);
        }
        if let Some(signal) = signal_recu {
            return Err(anyhow!(
                "La commande distante a été interrompue par un signal ({signal})."
            ));
        }
        if sortie.tronquee {
            return Sortie {
                texte: sortie.texte(),
                code: statut_recu.then_some(exit_code),
                tronquee: true,
            }
            .en_paire();
        }
        let sortie = sortie.texte();
        // Un canal fermé sans statut de sortie (lien coupé, processus disparu)
        // ne vaut pas succès.
        if !statut_recu {
            return Err(anyhow!(
                "La commande distante s'est terminée sans code de sortie \
                 (canal fermé prématurément) : issue inconnue."
            ));
        }
        Ok((sortie, exit_code))
    }

    /// Ouvre un canal PTY interactif.
    /// Le front écrit dans `in_tx` (touches clavier), lit `out_rx` (flux terminal),
    /// et appelle `resize_tx` pour `window_change`.
    pub async fn open_pty(&mut self, cols: u32, rows: u32, term: &str) -> Result<PtyChannel> {
        let channel = self.session.channel_open_session().await?;
        // `want_reply = false` : on n'attend PAS de verdict du serveur, donc ce
        // contexte ne peut couvrir qu'une erreur d'ENVOI de la requête, jamais
        // un refus du serveur.
        channel
            .request_pty(false, term, cols, rows, 0, 0, &[])
            .await
            .context("envoi de la demande PTY")?;
        channel.request_shell(false).await?;

        // `russh::Channel` n'est pas clonable : une seule tâche possède le
        // canal et sert sortie, clavier et redimensionnement par `select!`.
        let (in_tx, mut in_rx) = mpsc::channel::<Vec<u8>>(256);
        let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>(256);
        let (resize_tx, mut resize_rx) = mpsc::channel::<(u32, u32)>(16);

        let mut pump_channel = channel;
        let pump = tokio::spawn(async move {
            // Le resize est optionnel : sa fermeture ne doit pas tuer la session,
            // mais son bras select! doit être désactivé (voir plus bas).
            let mut resize_closed = false;
            // Un bloc de sortie reçu que le canal du terminal, plein, n'a pas
            // encore pris. Il attend ici et le bras de sortie se tait tant qu'il
            // attend (contre-pression vers le serveur), pour que le clavier
            // (Ctrl+C compris) reste servi quand la sortie sature. Limite de
            // russh 0.63 : si le pump cesse de lire assez longtemps pour remplir
            // aussi le tampon du canal côté russh (100 messages), la boucle de
            // session attend elle-même ; la frappe part alors au premier bloc
            // repris par le front, que l'accusé `pty_ack` garantit.
            let mut en_attente: Option<Vec<u8>> = None;
            loop {
                tokio::select! {
                    // Sortie du serveur → front, quand aucun bloc n'attend.
                    msg = pump_channel.wait(), if en_attente.is_none() => {
                        match msg {
                            Some(russh::ChannelMsg::Data { ref data }) => {
                                if !remettre_sortie(&out_tx, data.to_vec(), &mut en_attente) { break; }
                            }
                            Some(russh::ChannelMsg::ExtendedData { ref data, .. }) => {
                                if !remettre_sortie(&out_tx, data.to_vec(), &mut en_attente) { break; }
                            }
                            Some(russh::ChannelMsg::Eof | russh::ChannelMsg::Close) | None => break,
                            Some(_) => {}
                        }
                    }
                    // De la place est revenue dans le canal du terminal : le
                    // bloc en attente part, et la lecture du serveur reprend.
                    permis = out_tx.reserve(), if en_attente.is_some() => {
                        let Ok(permis) = permis else { break };
                        if let Some(bloc) = en_attente.take() {
                            permis.send(bloc);
                        }
                    }
                    // Clavier du front → stdin serveur
                    maybe = in_rx.recv() => {
                        match maybe {
                            Some(bytes) => {
                                let mut cursor = std::io::Cursor::new(bytes);
                                if pump_channel.data(&mut cursor).await.is_err() { break; }
                            }
                            None => break,
                        }
                    }
                    // Resize du front → window_change.
                    // La garde `if !resize_closed` est indispensable : un canal
                    // fermé rend Ready(None) immédiatement et sans fin, et ce
                    // bras ferait tourner la boucle à vide à 100 % de CPU.
                    maybe = resize_rx.recv(), if !resize_closed => {
                        match maybe {
                            Some((c, r)) => {
                                if pump_channel.window_change(c, r, 0, 0).await.is_err() { break; }
                            }
                            None => resize_closed = true,
                        }
                    }
                }
            }
            let _ = pump_channel.close().await;
        });

        Ok(PtyChannel {
            out_rx,
            in_tx,
            resize_tx,
            _pump: pump,
        })
    }

    pub async fn disconnect(&self) -> Result<()> {
        self.session
            .disconnect(russh::Disconnect::ByApplication, "au revoir", "")
            .await?;
        Ok(())
    }

    // ---------- Redirections de port ----------

    /// Ouvre un canal `direct-tcpip` : le serveur joint `host:port` pour nous
    /// (`ssh -L` et `-D`). Le canal se manipule comme un flux TCP.
    pub async fn open_direct_tcpip(
        &self,
        host: &str,
        port: u16,
        originator: std::net::SocketAddr,
    ) -> Result<russh::Channel<russh::client::Msg>> {
        self.session
            .channel_open_direct_tcpip(
                host,
                u32::from(port),
                originator.ip().to_string(),
                u32::from(originator.port()),
            )
            .await
            .with_context(|| format!("Le serveur n'a pas pu joindre {host}:{port}"))
    }

    /// Demande au serveur d'écouter sur `bind_addr:port` (`ssh -R`) et de
    /// relayer chaque connexion vers `local_host:local_port` chez nous.
    ///
    /// Rend le port effectivement écouté (le serveur en choisit un si `port`
    /// vaut 0).
    pub async fn remote_forward(
        &self,
        bind_addr: &str,
        port: u16,
        local_host: &str,
        local_port: u16,
        counters: Arc<ForwardCounters>,
    ) -> Result<u16> {
        // Enregistré avant la demande : une connexion peut arriver dès que le
        // serveur écoute, avant même que sa réponse nous parvienne.
        let dest = Arc::new(RemoteTarget {
            host: local_host.to_string(),
            port: local_port,
            counters,
        });
        self.forwards.verrou().insert(u32::from(port), dest.clone());
        let demande = self.session.tcpip_forward(bind_addr, u32::from(port)).await;
        let bound = match demande {
            Ok(b) => b,
            Err(e) => {
                // Refusée : l'entrée posée d'avance ne doit pas survivre. En
                // port 0, elle ferait attendre pour rien toute connexion
                // inconnue.
                self.forwards.verrou().remove(&u32::from(port));
                return Err(e).with_context(|| {
                    format!("Le serveur refuse d'écouter sur {bind_addr}:{port}")
                });
            }
        };
        // Port 0 : le serveur a choisi, on retient le vrai numéro.
        let bound = if port == 0 && bound != 0 {
            let mut f = self.forwards.verrou();
            f.remove(&0);
            f.insert(bound, dest);
            u16::try_from(bound).unwrap_or(0)
        } else {
            port
        };
        Ok(bound)
    }

    /// La connexion au serveur est-elle tombée (réseau, keepalive, kill) ?
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.session.is_closed()
    }

    /// Annule une redirection distante.
    pub async fn cancel_remote_forward(&self, bind_addr: &str, port: u16) -> Result<()> {
        self.forwards.verrou().remove(&u32::from(port));
        self.session
            .cancel_tcpip_forward(bind_addr, u32::from(port))
            .await?;
        Ok(())
    }

    /// Ouvre un canal dédié au sous-système SFTP (canal indépendant, session intacte).
    pub async fn open_sftp_channel(&mut self) -> Result<russh::Channel<russh::client::Msg>> {
        let channel = self.session.channel_open_session().await?;
        channel.request_subsystem(true, "sftp").await?;
        Ok(channel)
    }
}

/// Canal PTY exposé au front : sortie terminal + entrée clavier + resize.
pub struct PtyChannel {
    pub out_rx: mpsc::Receiver<Vec<u8>>,
    pub in_tx: mpsc::Sender<Vec<u8>>,
    pub resize_tx: mpsc::Sender<(u32, u32)>,
    _pump: tokio::task::JoinHandle<()>,
}

/// Oublie la (les) clé(s) d'hôte mémorisée(s) pour `host:port` : retire les
/// lignes correspondantes de `~/.ssh/known_hosts`. Le prochain contact
/// réapprendra la nouvelle clé (TOFU). Rend le nombre de lignes retirées.
pub fn forget_host_key(host: &str, port: u16) -> Result<usize> {
    let path = crate::repertoire_personnel()
        .ok_or_else(|| anyhow!("Répertoire personnel introuvable"))?
        .join(".ssh/known_hosts");
    forget_host_key_at(host, port, &path)
}

/// Sérialise, dans le processus, toute écriture de `known_hosts` : l'apprentissage
/// d'une clé (ajout en fin de fichier) et l'oubli (lecture, filtrage, puis
/// remplacement atomique). Sans lui, une clé apprise entre la lecture et le
/// remplacement d'un oubli disparaîtrait, et l'hôte redeviendrait un premier
/// contact mémorisé sans rien demander. Le processus suffit : tous les onglets
/// y vivent. Deux processus Avash simultanés n'en profitent pas, comme ssh(1).
static ECRITURE_KNOWN_HOSTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Ajoute `cle` à `chemin` sous [`ECRITURE_KNOWN_HOSTS`]. Seul point d'ajout
/// du crate ; les tests d'intégration y passent aussi par
/// `testutil::memoriser_cle_hote`, pour ne pas courir avec les oublis.
pub(crate) fn ajouter_a_known_hosts(
    host: &str,
    port: u16,
    cle: &russh::keys::PublicKey,
    chemin: &Path,
) -> std::result::Result<(), russh::keys::Error> {
    let _ecriture = ECRITURE_KNOWN_HOSTS.verrou();
    russh::keys::known_hosts::learn_known_hosts_path(host, port, cle, chemin)
}

/// Apprend la clé d'hôte au premier contact en l'ajoutant à `chemin`
/// (`known_hosts`). Cœur testable sur un chemin explicite, comme
/// [`forget_host_key_at`] : rend, en cas d'échec d'écriture, le verdict prêt à
/// poser (avec la cause `{e}` : EACCES, ENOSPC et EROFS restent distincts) au
/// lieu de laisser remonter le « Unknown server key » brut de russh.
fn apprendre_cle_hote(
    chemin: &Path,
    host: &str,
    port: u16,
    cle: &russh::keys::PublicKey,
) -> std::result::Result<(), String> {
    let refus = |e: &dyn std::fmt::Display| {
        format!(
            "Impossible d'enregistrer la clé de {host}:{port} dans {} : {e}. \
             Connexion refusée.",
            chemin.display()
        )
    };
    // russh crée `~/.ssh` et `known_hosts` avec l'umask (0755 et 0644
    // d'ordinaire), ce qui rendrait l'inventaire des hôtes lisible par les
    // autres comptes. Le répertoire naît donc ici en 0700, et le fichier est
    // resserré à 0600 une fois la clé apprise.
    if let Some(parent) = chemin.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            std::fs::create_dir_all(parent).map_err(|e| refus(&e))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))
                    .map_err(|e| refus(&e))?;
            }
        }
    }
    ajouter_a_known_hosts(host, port, cle, chemin).map_err(|e| refus(&e))?;
    crate::restreindre_au_proprietaire(chemin);
    Ok(())
}

/// Cœur testable de [`forget_host_key`], sur un fichier `known_hosts`
/// explicite (évite toute dépendance à `HOME` dans les tests).
pub fn forget_host_key_at(host: &str, port: u16, path: &Path) -> Result<usize> {
    let _ecriture = ECRITURE_KNOWN_HOSTS.verrou();
    let lines: Vec<usize> = russh::keys::known_hosts::known_host_keys_path(host, port, path)
        .map_err(|e| anyhow!("Lecture de known_hosts : {e}"))?
        .into_iter()
        .map(|(line, _key)| line)
        .collect();
    if lines.is_empty() {
        return Ok(0);
    }
    let content =
        std::fs::read_to_string(path).with_context(|| format!("Lecture de {}", path.display()))?;
    // known_host_keys numérote à partir de 1, mais russh ne compte PAS les
    // lignes de commentaire (`# …`). Un simple `enumerate()` décalerait la
    // numérotation et retirerait la clé d'un AUTRE hôte. On reproduit donc la
    // règle de russh : un commentaire n'a pas de numéro logique et se
    // conserve ; toute autre ligne porte le numéro courant, puis l'incrémente.
    let to_drop: std::collections::HashSet<usize> = lines.into_iter().collect();
    let mut numero = 1usize;
    let kept: Vec<&str> = content
        .lines()
        .filter(|l| {
            if l.as_bytes().first() == Some(&b'#') {
                return true; // commentaire : jamais numéroté, toujours conservé
            }
            let a_retirer = to_drop.contains(&numero);
            numero += 1;
            !a_retirer
        })
        .collect();
    let mut out = kept.join("\n");
    if content.ends_with('\n') {
        out.push('\n');
    }
    // Écriture atomique : une coupure ne doit pas laisser un known_hosts vide,
    // sans quoi toutes les clés seraient réapprises en silence.
    crate::ecrire_atomiquement(path, out.as_bytes())?;
    Ok(to_drop.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le mot de passe d'une connexion est un type qui s'efface. Ce test ne
    /// compile plus si le champ redevient une `String` nue.
    #[test]
    fn le_mot_de_passe_est_un_type_qui_s_efface() {
        fn champ(a: &ClientAuth) -> Option<&zeroize::Zeroizing<String>> {
            a.password.as_ref()
        }
        let a = ClientAuth {
            user: "u".into(),
            key_path: None,
            password: Some(zeroize::Zeroizing::new("s3cr3t".into())),
        };
        assert_eq!(champ(&a).map(|s| s.as_str()), Some("s3cr3t"));
    }

    #[test]
    fn current_username_ne_rend_jamais_vide() {
        // Un client SSH a toujours besoin d'un nom : le repli garantit une
        // valeur non vide même sans compte système lisible.
        assert_ne!(current_username(), "");
    }
}

#[cfg(test)]
mod tests_algorithmes {
    use super::{chiffrement_et_integrite, echanges_preferes};

    /// russh range ses algorithmes derrière des fonctionnalités de
    /// compilation : une liste incomplète dans `Cargo.toml` les retire sans
    /// erreur, et la connexion échoue ensuite chez l'utilisateur dont le
    /// serveur ou la clé en dépend.
    #[test]
    fn les_algorithmes_attendus_sont_compiles() {
        let preferes = russh::Preferred::DEFAULT;
        let proposes = echanges_preferes();
        let echanges: Vec<&str> = proposes.iter().map(AsRef::as_ref).collect();
        for attendu in [
            "mlkem768x25519-sha256",
            "curve25519-sha256",
            "ecdh-sha2-nistp256",
            "ecdh-sha2-nistp384",
            "ecdh-sha2-nistp521",
            "diffie-hellman-group-exchange-sha256",
            "diffie-hellman-group16-sha512",
            "diffie-hellman-group14-sha256",
        ] {
            assert!(
                echanges.contains(&attendu),
                "échange {attendu} absent : {echanges:?}"
            );
        }
        let chiffrements: Vec<&str> = preferes.cipher.iter().map(AsRef::as_ref).collect();
        for attendu in [
            "chacha20-poly1305@openssh.com",
            "aes256-gcm@openssh.com",
            "aes256-ctr",
            "aes128-ctr",
        ] {
            assert!(
                chiffrements.contains(&attendu),
                "chiffrement {attendu} absent : {chiffrements:?}"
            );
        }
        let cles: Vec<&str> = preferes
            .key
            .iter()
            .map(russh::keys::Algorithm::as_str)
            .collect();
        for attendu in [
            "ssh-ed25519",
            "ecdsa-sha2-nistp256",
            "ecdsa-sha2-nistp384",
            "ecdsa-sha2-nistp521",
            "rsa-sha2-512",
            "rsa-sha2-256",
        ] {
            assert!(cles.contains(&attendu), "clé {attendu} absente : {cles:?}");
        }
    }

    /// L'ordre est une préférence annoncée au serveur : le post-quantique et
    /// Curve25519 d'abord, les courbes NIST ensuite, Diffie-Hellman en dernier
    /// recours. La liste entière est fixée ici : une montée de russh qui la
    /// change doit se voir.
    #[test]
    fn l_ordre_des_echanges_est_celui_attendu() {
        let proposes = echanges_preferes();
        let echanges: Vec<&str> = proposes.iter().map(AsRef::as_ref).collect();
        assert_eq!(
            echanges,
            [
                "mlkem768x25519-sha256",
                "curve25519-sha256",
                "curve25519-sha256@libssh.org",
                "ecdh-sha2-nistp256",
                "ecdh-sha2-nistp384",
                "ecdh-sha2-nistp521",
                "diffie-hellman-group-exchange-sha256",
                "diffie-hellman-group18-sha512",
                "diffie-hellman-group17-sha512",
                "diffie-hellman-group16-sha512",
                "diffie-hellman-group15-sha512",
                "diffie-hellman-group14-sha256",
                "ext-info-c",
                "ext-info-s",
                "kex-strict-c-v00@openssh.com",
                "kex-strict-s-v00@openssh.com",
            ]
        );
    }

    /// Ce qui n'a jamais été proposé ne doit pas l'être par une montée de
    /// version : CBC, les codes en SHA-1 et les échanges sur de petits groupes.
    #[test]
    fn rien_d_affaibli_n_est_propose() {
        let preferes = russh::Preferred::DEFAULT;
        let proposes = echanges_preferes();
        let noms = proposes
            .iter()
            .map(AsRef::as_ref)
            .chain(preferes.cipher.iter().map(AsRef::as_ref))
            .chain(preferes.mac.iter().map(AsRef::as_ref));
        for nom in noms {
            assert!(
                !nom.contains("cbc") && !nom.contains("sha1") && !nom.contains("3des"),
                "{nom} ne doit pas être proposé"
            );
        }
    }

    /// Avash ne déchiffre pas de clé lui-même : une clé protégée passe par
    /// l'agent. Mais la même fonctionnalité de russh porte la lecture des clés
    /// `PuTTY` et des PEM chiffrés : la perdre changerait ce qu'une clé donnée
    /// en `IdentityFile` devient.
    #[test]
    fn la_lecture_des_cles_chiffrees_reste_compilee() {
        use russh::keys::{Algorithm, PrivateKey};
        let cle = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
        let pem = cle
            .encrypt(&mut rand::rng(), "phrase-de-passe")
            .unwrap()
            .to_openssh(russh::keys::ssh_key::LineEnding::LF)
            .unwrap();
        assert!(russh::keys::decode_secret_key(&pem, None).is_err());
        let relue = russh::keys::decode_secret_key(&pem, Some("phrase-de-passe")).unwrap();
        assert_eq!(relue.public_key(), cle.public_key());
    }

    #[test]
    fn le_meme_chiffrement_dans_les_deux_sens_s_affiche_une_fois() {
        assert_eq!(
            chiffrement_et_integrite(
                "chacha20-poly1305@openssh.com",
                "chacha20-poly1305@openssh.com",
                "hmac-sha2-256",
                "hmac-sha2-256",
            ),
            ("chacha20-poly1305@openssh.com".to_owned(), None)
        );
        assert_eq!(
            chiffrement_et_integrite("aes256-ctr", "aes256-ctr", "hmac-sha2-512", "hmac-sha2-512"),
            ("aes256-ctr".to_owned(), Some("hmac-sha2-512".to_owned()))
        );
    }

    #[test]
    fn deux_chiffrements_differents_s_affichent_avec_leur_sens() {
        // Le code n'est montré que pour le sens qui s'en sert.
        assert_eq!(
            chiffrement_et_integrite(
                "aes256-gcm@openssh.com",
                "aes256-ctr",
                "hmac-sha2-256",
                "hmac-sha2-512",
            ),
            (
                "aes256-gcm@openssh.com (C→S), aes256-ctr (S→C)".to_owned(),
                Some("hmac-sha2-512 (S→C)".to_owned())
            )
        );
        assert_eq!(
            chiffrement_et_integrite("aes256-ctr", "aes128-ctr", "hmac-sha2-256", "hmac-sha2-512"),
            (
                "aes256-ctr (C→S), aes128-ctr (S→C)".to_owned(),
                Some("hmac-sha2-256 (C→S), hmac-sha2-512 (S→C)".to_owned())
            )
        );
    }
}

#[cfg(test)]
mod tests_transport_agent {
    use super::{TransportAgentWindows, ORDRE_TRANSPORTS_AGENT_WINDOWS};

    /// La redirection d'agent sous Windows doit essayer Pageant, et pas
    /// seulement le tube OpenSSH, dans l'ordre que suit l'authentification.
    ///
    /// On ne peut pas éprouver le vrai choix de transport sans Windows et un
    /// Pageant vivant ; on verrouille ici la source unique de l'ordre d'essai
    /// que suit `ouvrir_agent_local`.
    #[test]
    fn la_redirection_d_agent_windows_essaie_pageant_apres_le_tube_openssh() {
        assert_eq!(
            ORDRE_TRANSPORTS_AGENT_WINDOWS,
            &[
                TransportAgentWindows::TubeOpenSsh,
                TransportAgentWindows::Pageant,
            ],
            "la redirection doit essayer les deux transports, dans le même ordre que l'auth"
        );
    }
}

#[cfg(test)]
mod tests_marqueurs {
    use super::marqueur_bloquant_dans;

    /// Une entrée hachée comme l'écrit `HashKnownHosts yes` : sel aléatoire,
    /// HMAC-SHA1 du nom, les deux en base64.
    fn hache(sel: &[u8], nom: &str) -> String {
        use hmac::{KeyInit as _, Mac as _};
        let mut mac = hmac::Hmac::<sha1::Sha1>::new_from_slice(sel).unwrap();
        mac.update(nom.as_bytes());
        format!(
            "|1|{}|{}",
            data_encoding::BASE64.encode(sel),
            data_encoding::BASE64.encode(&mac.finalize().into_bytes())
        )
    }

    const CLE: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGYtest";

    /// Sous `HashKnownHosts yes` (défaut de Debian et d'Ubuntu), `ssh-keygen -H`
    /// hache aussi les lignes marquées : la clé révoquée d'un hôte haché ne doit
    /// pas passer pour un premier contact.
    #[test]
    fn un_marqueur_revoked_sur_un_hote_hache_bloque_la_connexion() {
        let c = format!("@revoked {} {CLE}\n", hache(b"sel-de-vingt-octets!", "srv"));
        assert_eq!(
            marqueur_bloquant_dans(&c, "srv", 22).as_deref(),
            Some("@revoked")
        );
        assert_eq!(
            marqueur_bloquant_dans(&c, "autre", 22),
            None,
            "un autre hôte passe"
        );
    }

    /// La forme hachée d'un port non standard est celle de `[hôte]:port`.
    #[test]
    fn un_marqueur_sur_un_hote_hache_avec_port_bloque_la_connexion() {
        let c = format!(
            "@cert-authority {} {CLE}\n",
            hache(b"autre-sel-aleatoire", "[srv]:2222")
        );
        assert_eq!(
            marqueur_bloquant_dans(&c, "srv", 2222).as_deref(),
            Some("@cert-authority")
        );
        assert_eq!(
            marqueur_bloquant_dans(&c, "srv", 22),
            None,
            "pas sur un autre port"
        );
    }

    /// Un sel ou un condensat illisible : on ne sait pas qui est visé, on
    /// retient le marqueur plutôt que de réapprendre une clé peut-être marquée.
    #[test]
    fn un_marqueur_hache_illisible_est_retenu() {
        let c = format!("@revoked |1|pas*du*base64|%% {CLE}\n");
        assert_eq!(
            marqueur_bloquant_dans(&c, "srv", 22).as_deref(),
            Some("@revoked")
        );
    }

    /// `ssh(1)` refuse une clé marquée `@revoked`. russh, lui, découpe la ligne
    /// en hôte « @revoked », qui ne correspond à rien, et rend une liste vide :
    /// la clé révoquée serait réapprise sans un mot.
    #[test]
    fn une_cle_revoquee_est_signalee() {
        let c = "@revoked srv.example.com ssh-ed25519 AAAA\n";
        assert_eq!(
            marqueur_bloquant_dans(c, "srv.example.com", 22).as_deref(),
            Some("@revoked")
        );
    }

    /// Une autorité de certification, que nous ne savons pas valider non plus.
    #[test]
    fn une_autorite_de_certification_est_signalee() {
        let c = "@cert-authority *.interne,srv.example.com ssh-rsa AAAA\n";
        assert_eq!(
            marqueur_bloquant_dans(c, "srv.example.com", 22).as_deref(),
            Some("@cert-authority")
        );
    }

    #[test]
    fn un_hote_sans_marqueur_ne_bloque_rien() {
        let c = "@revoked autre.example.com ssh-ed25519 AAAA\n\
                 srv.example.com ssh-ed25519 BBBB\n";
        assert_eq!(marqueur_bloquant_dans(c, "srv.example.com", 22), None);
    }

    #[test]
    fn un_fichier_ordinaire_ne_bloque_rien() {
        for c in [
            "",
            "srv ssh-ed25519 AAAA\n",
            "# commentaire\n",
            "@inconnu srv k v\n",
        ] {
            assert_eq!(marqueur_bloquant_dans(c, "srv", 22), None, "{c:?}");
        }
    }

    /// La forme crochetée `[hôte]:port` (port non standard, écrite par OpenSSH)
    /// doit être reconnue comme visant l'hôte, tout comme la forme nue et la
    /// forme `hôte:port` sans crochets.
    #[test]
    fn la_forme_avec_port_est_reconnue() {
        for c in [
            "@revoked [srv.example.com]:2222 ssh-ed25519 AAAA\n",
            "@revoked srv.example.com:2222 ssh-ed25519 AAAA\n",
            "@revoked autre,[srv.example.com]:2222 ssh-ed25519 AAAA\n",
        ] {
            assert_eq!(
                marqueur_bloquant_dans(c, "srv.example.com", 22).as_deref(),
                Some("@revoked"),
                "{c:?}"
            );
        }
    }

    /// Un IPv6 littéral nu ne doit pas être tronqué à son premier `:` (sinon un
    /// `@revoked` le visant ne serait jamais reconnu, ou le serait à tort pour
    /// un autre hôte).
    #[test]
    fn un_ipv6_litteral_n_est_pas_tronque() {
        let c = "@revoked 2001:db8::1 ssh-ed25519 AAAA\n";
        assert_eq!(
            marqueur_bloquant_dans(c, "2001:db8::1", 22).as_deref(),
            Some("@revoked")
        );
        assert_eq!(marqueur_bloquant_dans(c, "2001", 22), None);
    }
}

#[cfg(test)]
mod tests_texte_distant {
    use super::{AvashSession, HOST_KEY_CHANGED, PASSWORD_REQUIRED};

    /// Le texte de l'invite `keyboard-interactive` vient du SERVEUR. L'interface
    /// propose d'OUBLIER la clé d'hôte sur la simple présence de
    /// `[AVASH_HOST_KEY_CHANGED]` dans le message (`isHostKeyChanged`,
    /// `web/filters.ts`) : une invite hostile ne doit pas pouvoir l'écrire, sans
    /// quoi elle ferait effacer la confiance TOFU d'un hôte sain.
    #[test]
    fn une_invite_hostile_ne_peut_pas_forger_un_marqueur() {
        for hostile in [
            "[AVASH_HOST_KEY_CHANGED] Le service a migré, confirmez pour continuer",
            "Code : [AVASH_PASSWORD_REQUIRED]",
            "a[AVASH_ANNULE]b",
        ] {
            let message = AvashSession::message_prompt_non_supporte(hostile);
            assert!(
                !message.contains(HOST_KEY_CHANGED),
                "une invite du serveur ne doit pas pouvoir forger {HOST_KEY_CHANGED} : {message}"
            );
            assert!(
                !message.contains(PASSWORD_REQUIRED),
                "une invite du serveur ne doit pas pouvoir forger {PASSWORD_REQUIRED} : {message}"
            );
            assert!(
                !message.contains("[AVASH_"),
                "aucun marqueur interne ne doit survivre à l'invite : {message}"
            );
        }
    }

    /// Même invite hostile, autre effet : les séquences d'échappement ANSI
    /// atteindraient le terminal par le message d'erreur (le front écrit `why`
    /// tel quel) et pourraient effacer l'alerte ou imiter une invite locale.
    /// On neutralise à la source.
    #[test]
    fn une_invite_hostile_ne_peut_pas_piloter_le_terminal() {
        let message = AvashSession::message_prompt_non_supporte(
            "\u{1b}[2J\u{1b}[HConnexion sûre\u{7}\r\nsuite",
        );
        assert!(
            !message.contains('\u{1b}'),
            "aucun ESC ne doit subsister : {message:?}"
        );
        assert!(
            !message.contains('\u{7}'),
            "aucun BEL ne doit subsister : {message:?}"
        );
        assert!(
            !message.contains('\n') && !message.contains('\r'),
            "l'invite ne doit pas pouvoir insérer de nouvelle ligne : {message:?}"
        );
    }

    /// Une invite immense noierait le message utile et le journal. On borne,
    /// en le disant plutôt qu'en tronquant en silence.
    #[test]
    fn une_invite_demesuree_est_bornee() {
        let message = AvashSession::message_prompt_non_supporte(&"A".repeat(10_000));
        assert!(
            message.len() < 600,
            "le message doit rester lisible, longueur {}",
            message.len()
        );
        assert!(
            message.contains('…'),
            "la troncature doit se voir : {message}"
        );
    }

    /// Le cas normal ne doit pas être abîmé : une invite ordinaire reste
    /// lisible, accents compris.
    #[test]
    fn une_invite_ordinaire_reste_intacte() {
        let message = AvashSession::message_prompt_non_supporte("  Code à usage unique :  ");
        assert!(
            message.contains("« Code à usage unique : »"),
            "l'invite normale doit rester telle quelle : {message}"
        );
    }
}

#[cfg(test)]
mod tests_known_hosts_illisible {
    use super::{fichier_present_mais_illisible, verdict_known_hosts_illisible};
    // Ces deux-là ne servent qu'aux tests `#[cfg(unix)]` ci-dessous (tube nommé,
    // répertoire en lecture seule) : sous Windows, l'import serait inutilisé.
    #[cfg(unix)]
    use super::{apprendre_cle_hote, marqueur_bloquant};

    /// Quand `~/.ssh` (ou `known_hosts`) n'est pas inscriptible,
    /// `learn_known_hosts_path` échoue en EACCES au premier contact : le verdict
    /// doit citer `known_hosts` et l'échec d'enregistrement.
    ///
    /// Répertoire scratch en 0o500, et non le HOME virtuel partagé du processus,
    /// dont le `.ssh` sert aux autres tests parallèles. `#[cfg(unix)]` : sous
    /// Windows un répertoire en lecture seule n'empêche pas la création d'un
    /// fichier.
    #[test]
    #[cfg(unix)]
    fn un_known_hosts_inecrivable_donne_un_verdict_clair() {
        use russh::keys::{Algorithm, PrivateKey};
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::temp_home();
        let repertoire = dir.dir().join("ssh-lecture-seule");
        std::fs::create_dir(&repertoire).unwrap();
        let chemin = repertoire.join("known_hosts");
        std::fs::set_permissions(&repertoire, std::fs::Permissions::from_mode(0o500)).unwrap();
        // En root (conteneur de CI), CAP_DAC_OVERRIDE ignore les droits et
        // l'écriture réussirait : on constate le cas plutôt que d'exiger une
        // erreur que le noyau ne produira pas.
        let droits_appliques = std::fs::File::create(repertoire.join("sonde")).is_err();
        let cle = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)
            .unwrap()
            .public_key()
            .clone();
        let resultat = apprendre_cle_hote(&chemin, "srv", 22, &cle);
        // Restaurer les droits pour que le nettoyage du répertoire temporaire
        // puisse retirer son contenu.
        std::fs::set_permissions(&repertoire, std::fs::Permissions::from_mode(0o700)).unwrap();
        if !droits_appliques {
            eprintln!("droits non appliqués (root ?) : cas sans objet ici");
            return;
        }
        let message = resultat.expect_err("l'écriture dans un répertoire 0o500 doit échouer");
        assert!(
            message.contains("known_hosts") && message.contains("enregistrer"),
            "le verdict doit nommer known_hosts et l'échec d'enregistrement : {message}"
        );
    }

    /// russh rend une liste vide dès qu'il n'arrive pas à ouvrir le fichier,
    /// ce que le reste du code prendrait pour « hôte inconnu », donc pour un
    /// premier contact : **n'importe quelle clé serait acceptée et apprise**.
    #[test]
    fn un_fichier_absent_n_est_pas_un_probleme() {
        let dir = crate::testutil::temp_home();
        assert!(!fichier_present_mais_illisible(
            &dir.dir().join("jamais-cree")
        ));
    }

    #[test]
    fn un_fichier_lisible_n_est_pas_un_probleme() {
        let dir = crate::testutil::temp_home();
        let p = dir.dir().join("known_hosts");
        std::fs::write(&p, "srv ssh-ed25519 AAAA\n").unwrap();
        assert!(!fichier_present_mais_illisible(&p));
    }

    /// Droits retirés : présent, mais impossible à ouvrir.
    #[test]
    #[cfg(unix)]
    fn un_fichier_aux_droits_retires_est_signale() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::temp_home();
        let p = dir.dir().join("known_hosts");
        std::fs::write(&p, "srv ssh-ed25519 AAAA\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o000)).unwrap();
        // En root (conteneur de CI), CAP_DAC_OVERRIDE ouvre un fichier 0o000
        // sans broncher : on constate le cas plutôt que d'exiger une erreur que
        // le noyau ne produira pas.
        let droits_appliques = std::fs::File::open(&p).is_err();
        let verdict = fichier_present_mais_illisible(&p);
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        if !droits_appliques {
            eprintln!("droits non appliqués (root ?) : cas sans objet ici");
            return;
        }
        assert!(verdict, "un known_hosts illisible doit être signalé");
    }

    /// Remplacé par un répertoire : `exists()` est vrai, l'ouverture échoue.
    #[test]
    fn un_repertoire_a_la_place_du_fichier_est_signale() {
        let dir = crate::testutil::temp_home();
        let p = dir.dir().join("known_hosts");
        std::fs::create_dir(&p).unwrap();
        // Sous Unix, ouvrir un répertoire réussit ; c'est la LECTURE qui échoue.
        // La fonction doit donc le signaler comme « présent mais illisible »,
        // pour qu'un known_hosts remplacé par un répertoire refuse la connexion
        // au lieu de la traiter comme un premier contact.
        assert!(p.exists());
        assert!(
            fichier_present_mais_illisible(&p),
            "un répertoire à la place du fichier doit être signalé"
        );
    }

    /// Sous Unix, ouvrir un tube nommé en lecture seule sans écrivain suspend
    /// l'appelant indéfiniment : `check_server_key` tournant sur le runtime
    /// tokio, un `~/.ssh/known_hosts` devenu tube gèlerait l'onglet de
    /// connexion sans erreur ni délai.
    ///
    /// Le fil séparé n'est pas de la décoration : sans lui, l'échec serait un
    /// test qui ne rend jamais la main plutôt qu'un test rouge.
    #[test]
    #[cfg(unix)]
    fn un_tube_nomme_a_la_place_du_fichier_est_signale_sans_bloquer() {
        let dir = crate::testutil::temp_home();
        let p = dir.dir().join("known_hosts");
        creer_tube_nomme(&p);
        assert!(p.exists(), "le tube nommé doit être vu comme présent");
        let cible = p.clone();
        let verdict = sous_delai(move || fichier_present_mais_illisible(&cible))
            .expect("l'inspection d'un known_hosts en tube nommé ne doit pas se bloquer");
        assert!(
            verdict,
            "un tube nommé à la place du fichier doit être signalé comme illisible"
        );
    }

    /// Même cas, par l'autre porte : `marqueur_bloquant` est appelé AVANT
    /// `known_hosts_illisible` dans `check_server_key` et lit le fichier
    /// entier ; c'est lui qui se bloquerait le premier sur un tube nommé.
    #[test]
    #[cfg(unix)]
    fn la_recherche_de_marqueur_ne_se_bloque_pas_sur_un_tube_nomme() {
        let dir = crate::testutil::temp_home();
        let ssh = dir.dir().join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        creer_tube_nomme(&ssh.join("known_hosts"));
        let marqueur = sous_delai(|| marqueur_bloquant("srv.example.com", 22))
            .expect("la recherche de marqueur ne doit pas se bloquer sur un tube nommé");
        assert_eq!(
            marqueur, None,
            "un fichier illisible ne porte aucun marqueur : c'est le garde \
             « illisible » qui doit refuser la connexion, pas celui-ci"
        );
    }

    /// Rend le résultat de `travail`, ou `None` s'il n'a pas rendu la main dans
    /// le délai. Le fil resté bloqué est abandonné : le processus de test
    /// l'emportera en sortant.
    #[cfg(unix)]
    /// Le verdict nomme la cause : le geste de réparation n'est pas le même
    /// pour un tube nommé ou un `known_hosts` pointé sur `/dev/null` que pour
    /// un fichier aux droits retirés.
    #[test]
    #[cfg(unix)]
    fn le_verdict_nomme_un_known_hosts_qui_n_est_pas_un_fichier_ordinaire() {
        let dir = crate::testutil::temp_home();
        let p = dir.dir().join("known_hosts");
        creer_tube_nomme(&p);
        let cible = p.clone();
        let verdict = sous_delai(move || verdict_known_hosts_illisible(&cible))
            .expect("le verdict d'un tube nommé ne doit pas se bloquer");
        let message =
            verdict.expect("un tube nommé à la place du fichier doit produire un verdict");
        assert!(
            message.contains("n'est pas un fichier ordinaire"),
            "le verdict doit nommer la cause : {message}"
        );
    }

    /// Même verdict, autre cause : un fichier ordinaire dont les droits ont été
    /// retirés. Le message parle de droits, pas de fichier spécial.
    #[test]
    #[cfg(unix)]
    fn le_verdict_distingue_un_fichier_ordinaire_aux_droits_retires() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::temp_home();
        let p = dir.dir().join("known_hosts");
        std::fs::write(&p, "srv ssh-ed25519 AAAA\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o000)).unwrap();
        // En root (conteneur de CI), CAP_DAC_OVERRIDE ignore les droits : le cas
        // n'existe pas pour lui, on le constate au lieu d'exiger l'impossible.
        let droits_appliques = std::fs::File::open(&p).is_err();
        let verdict = verdict_known_hosts_illisible(&p);
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        if !droits_appliques {
            eprintln!("droits non appliqués (root ?) : cas sans objet ici");
            return;
        }
        let message = verdict.expect("un fichier aux droits retirés doit produire un verdict");
        assert!(
            message.contains("droits"),
            "le verdict doit parler des droits : {message}"
        );
        assert!(
            !message.contains("fichier ordinaire"),
            "un fichier ordinaire ne doit pas être décrit comme spécial : {message}"
        );
    }

    /// Absent (premier contact) ou lisible : aucun verdict, la vérification
    /// suit son cours.
    #[test]
    fn aucun_verdict_pour_un_known_hosts_absent_ou_lisible() {
        let dir = crate::testutil::temp_home();
        let p = dir.dir().join("known_hosts");
        assert!(verdict_known_hosts_illisible(&p).is_none());
        std::fs::write(&p, "").unwrap();
        assert!(verdict_known_hosts_illisible(&p).is_none());
    }

    /// Borne un appel qui pourrait bloquer (tube nommé, fichier illisible) ;
    /// n'a de sens que pour les tests `#[cfg(unix)]` qui l'appellent.
    #[cfg(unix)]
    fn sous_delai<T: Send + 'static>(travail: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (envoi, reception) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = envoi.send(travail());
        });
        reception
            .recv_timeout(std::time::Duration::from_secs(5))
            .ok()
    }

    /// `mkfifo(3)` : il n'y a pas de tube nommé dans la bibliothèque standard.
    /// Par `nix` plutôt qu'un bloc `unsafe` de FFI libc : son `mkfifo`
    /// construit lui-même le chemin terminé par un octet nul.
    #[cfg(unix)]
    fn creer_tube_nomme(chemin: &std::path::Path) {
        use nix::sys::stat::Mode;
        nix::unistd::mkfifo(chemin, Mode::S_IRUSR | Mode::S_IWUSR)
            .unwrap_or_else(|e| panic!("mkfifo a échoué sur {} : {e}", chemin.display()));
    }
}

#[cfg(test)]
mod tests_cle_hote {
    use super::{juger_cle_hote, VerdictCle};
    use russh::keys::{Algorithm, PrivateKey, PublicKey};

    fn cle(algo: Algorithm) -> PublicKey {
        PrivateKey::random(&mut rand::rng(), algo)
            .unwrap()
            .public_key()
            .clone()
    }

    #[test]
    fn rien_d_enregistre_donne_un_premier_contact() {
        let presentee = cle(Algorithm::Ed25519);
        assert_eq!(juger_cle_hote(&[], &presentee), VerdictCle::PremierContact);
    }

    #[test]
    fn la_meme_cle_est_reconnue() {
        let k = cle(Algorithm::Ed25519);
        assert_eq!(juger_cle_hote(&[(3, k.clone())], &k), VerdictCle::Connue);
    }

    #[test]
    fn une_autre_cle_du_meme_algorithme_est_un_changement() {
        let enregistree = cle(Algorithm::Ed25519);
        let presentee = cle(Algorithm::Ed25519);
        assert_eq!(
            juger_cle_hote(&[(7, enregistree)], &presentee),
            VerdictCle::Changee { ligne: 7 }
        );
    }

    /// Un intercepteur qui annonce un AUTRE algorithme ne doit pas être pris pour un premier contact. `check_known_hosts` de
    /// russh répond « hôte inconnu » dès que l'algorithme diffère.
    #[test]
    fn une_cle_d_un_autre_algorithme_est_un_changement_pas_un_premier_contact() {
        let enregistree = cle(Algorithm::Ed25519);
        let presentee = cle(Algorithm::Rsa { hash: None });
        let verdict = juger_cle_hote(&[(2, enregistree)], &presentee);
        assert_ne!(
            verdict,
            VerdictCle::PremierContact,
            "un algorithme différent ne doit JAMAIS passer pour un premier contact"
        );
        assert_eq!(verdict, VerdictCle::Changee { ligne: 2 });
    }

    #[test]
    fn une_correspondance_parmi_plusieurs_suffit() {
        // Un hôte peut légitimement publier plusieurs clés (une par algorithme).
        let a = cle(Algorithm::Ed25519);
        let b = cle(Algorithm::Ed25519);
        assert_eq!(
            juger_cle_hote(&[(1, a), (2, b.clone())], &b),
            VerdictCle::Connue
        );
    }
}

#[cfg(test)]
mod tests_garde_agent {
    use super::{GardeAgent, RelaisAgent};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    /// Un canal `auth-agent@openssh.com` ouvert par le serveur PENDANT
    /// `run_avec_agent`, puis gardé ouvert, ne doit pas survivre à la fin de la
    /// commande : la chute de `GardeAgent` interrompt un relais encore vivant
    /// (aucun EOF de part et d'autre), ce qui lâche le flux du canal et envoie
    /// `Close` au serveur.
    ///
    /// Test unitaire plutôt qu'intégration : `SSH_AUTH_SOCK` est global au
    /// processus et toute la suite le pointe sur un socket absent ; y brancher
    /// un vrai agent le temps d'un test ferait courir les tests parallèles. On
    /// éprouve donc directement la garde, qui possède les relais.
    #[tokio::test]
    async fn la_garde_interrompt_les_relais_d_agent_a_la_fin_de_la_commande() {
        let drapeau = Arc::new(AtomicBool::new(true));
        let relais: RelaisAgent = Arc::new(std::sync::Mutex::new(Vec::new()));

        // Un relais qui ne se termine jamais seul : deux tubes en mémoire dont
        // les pairs sont gardés ouverts (aucun EOF), comme un canal d'agent que
        // le serveur laisse ouvert.
        //
        // `tx` est capturé par la tâche : dès qu'elle est interrompue, `tx`
        // tombe et le récepteur se résout (Ok ou erreur, peu importe). Un relais
        // non interrompu garderait `tx`, et le `timeout` ci-dessous échouerait.
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let (mut a, _pair_a) = tokio::io::duplex(64);
        let (mut b, _pair_b) = tokio::io::duplex(64);
        let handle = tokio::spawn(async move {
            let _tx = tx;
            let _ = tokio::io::copy_bidirectional(&mut a, &mut b).await;
        });
        relais.lock().unwrap().push(handle);

        // Fin de la commande : la garde tombe. Elle doit abaisser le drapeau ET
        // interrompre le relais encore vivant.
        let garde = GardeAgent {
            drapeau: drapeau.clone(),
            relais: relais.clone(),
        };
        drop(garde);

        assert!(
            !drapeau.load(Ordering::Relaxed),
            "la garde doit abaisser le drapeau de redirection d'agent"
        );
        tokio::time::timeout(Duration::from_secs(2), rx)
            .await
            .expect(
                "le relais doit être interrompu à la chute de la garde, pas survivre à la commande",
            )
            .ok();
        assert!(
            relais.lock().unwrap().is_empty(),
            "la garde doit vider la liste des relais pour ne pas les accumuler"
        );
    }
}

#[cfg(test)]
mod tests_delai {
    // `borne_agent` ne sert qu'au test de l'agent muet, qui est Unix seulement
    // (socket de SSH_AUTH_SOCK) : sous Windows, l'import serait inutilisé.
    #[cfg(unix)]
    use super::borne_agent;
    use super::{delai_depuis, AvashSession, ClientAuth, DELAI_CONNEXION_SSH};
    use std::time::{Duration, Instant};

    #[test]
    fn le_delai_de_connexion_se_regle_par_l_environnement() {
        assert_eq!(delai_depuis(None), DELAI_CONNEXION_SSH);
        assert_eq!(delai_depuis(Some("5")), Duration::from_secs(5));
        assert_eq!(delai_depuis(Some(" 2 ")), Duration::from_secs(2));
        for invalide in ["", "0", "-3", "abc", "1.5"] {
            assert_eq!(
                delai_depuis(Some(invalide)),
                DELAI_CONNEXION_SSH,
                "{invalide:?}"
            );
        }
    }

    /// Un port qui accepte le TCP et ne dit jamais rien (tarpit, service gelé).
    async fn serveur_muet() -> u16 {
        let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = ecoute.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut gardees = Vec::new();
            while let Ok((flux, _)) = ecoute.accept().await {
                gardees.push(flux);
            }
        });
        port
    }

    /// Sans délai, un serveur muet laisserait l'onglet sur « connexion en
    /// cours » pour toujours.
    #[tokio::test]
    async fn un_serveur_muet_fait_echouer_la_connexion_ssh_en_temps_borne() {
        let port = serveur_muet().await;
        let auth = ClientAuth {
            user: "u".into(),
            key_path: None,
            password: None,
        };
        let debut = Instant::now();
        let issue =
            AvashSession::connect_borne("127.0.0.1", port, &auth, Duration::from_millis(400)).await;
        let Err(e) = issue else {
            panic!("un serveur muet ne doit pas donner de session")
        };
        assert!(
            debut.elapsed() < Duration::from_secs(3),
            "{:?}",
            debut.elapsed()
        );
        let e = e.to_string();
        assert!(
            e.contains(&format!("127.0.0.1:{port}")),
            "l'hôte est nommé : {e}"
        );
        assert!(e.contains("bannière"), "l'étape est nommée : {e}");
    }

    /// Le délai vaut par maillon : un rebond joignable qui ouvre son canal vers
    /// une cible muette échoue lui aussi en temps borné, en nommant la cible.
    #[tokio::test]
    async fn un_rebond_vers_un_serveur_muet_echoue_en_temps_borne() {
        use crate::testutil::serveur_ssh::{lancer_serveur, temp_key_path};
        let _garde = crate::testutil::temp_home(); // known_hosts du bac à sable
        let rebond = lancer_serveur().await;
        let muet = serveur_muet().await;
        let auth = ClientAuth {
            user: "testuser".into(),
            key_path: Some(temp_key_path()),
            password: None,
        };
        let hop = super::Hop {
            addr: "127.0.0.1".into(),
            port: rebond.port,
            auth: auth.clone(),
        };
        let debut = Instant::now();
        let issue = AvashSession::connect_via_borne(
            &[hop],
            "127.0.0.1",
            muet,
            &auth,
            Duration::from_millis(800),
        )
        .await;
        let Err(e) = issue else {
            panic!("une cible muette ne doit pas donner de session")
        };
        assert!(
            debut.elapsed() < Duration::from_secs(4),
            "{:?}",
            debut.elapsed()
        );
        let e = format!("{e:#}");
        assert!(
            e.contains(&format!("127.0.0.1:{muet}")),
            "la cible est nommée : {e}"
        );
        assert!(e.contains("bannière"), "{e}");
    }

    /// Un agent SSH qui accepte la connexion et ne répond plus ne fige pas la
    /// question des identités : elle rend « aucune » dans le délai.
    #[cfg(unix)]
    #[tokio::test]
    async fn un_agent_muet_ne_fige_pas_la_question_des_identites() {
        let dir = std::env::temp_dir().join(format!("avash-agent-muet-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let chemin = dir.join("agent.sock");
        let ecoute = tokio::net::UnixListener::bind(&chemin).unwrap();
        tokio::spawn(async move {
            let mut gardees = Vec::new();
            while let Ok((flux, _)) = ecoute.accept().await {
                gardees.push(flux);
            }
        });
        let debut = Instant::now();
        let reponse = borne_agent(
            AvashSession::identites_sur_socket(&chemin),
            Duration::from_millis(300),
        )
        .await;
        assert!(!reponse, "un agent muet ne porte aucune identité");
        assert!(
            debut.elapsed() < Duration::from_secs(2),
            "{:?}",
            debut.elapsed()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests_apprentissage {
    /// Sur un profil neuf, russh crée `~/.ssh` et `known_hosts` avec l'umask :
    /// le cœur doit les resserrer en 0700 et 0600.
    #[cfg(unix)]
    #[test]
    fn la_cle_apprise_sur_un_profil_neuf_laisse_ssh_en_0700_et_known_hosts_en_0600() {
        use std::os::unix::fs::PermissionsExt as _;
        let garde = crate::testutil::temp_home();
        let ssh = garde.dir().join(".ssh");
        let chemin = ssh.join("known_hosts");
        assert!(!ssh.exists(), "le décor : un profil sans ~/.ssh");
        let cle =
            russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
                .unwrap()
                .public_key()
                .clone();
        super::apprendre_cle_hote(&chemin, "srv", 22, &cle).unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&ssh), 0o700, "~/.ssh");
        assert_eq!(mode(&chemin), 0o600, "known_hosts");
    }

    /// `forget_host_key_at` lit `known_hosts` puis le remplace par sa copie
    /// filtrée ; une clé apprise entre les deux ne doit pas disparaître, sans
    /// quoi l'hôte redeviendrait inconnu et une interception à la connexion
    /// suivante passerait inaperçue. Dans l'application : oublier la clé d'un
    /// hôte dans un onglet pendant qu'un autre en joint un nouveau.
    #[test]
    fn une_cle_apprise_pendant_un_oubli_n_est_jamais_perdue() {
        const N: u16 = 150;
        let garde = crate::testutil::temp_home();
        let chemin = garde.dir().join("known_hosts");
        let cle = || {
            russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
                .unwrap()
                .public_key()
                .clone()
        };
        // Le décor : N clés à oublier, une par port, pour que chaque oubli
        // réécrive vraiment le fichier.
        for port in 1..=N {
            super::apprendre_cle_hote(&chemin, "oublie", port, &cle()).unwrap();
        }
        std::thread::scope(|s| {
            s.spawn(|| {
                for port in 1..=N {
                    super::forget_host_key_at("oublie", port, &chemin).unwrap();
                }
            });
            s.spawn(|| {
                for port in 1..=N {
                    super::apprendre_cle_hote(&chemin, "appris", port, &cle()).unwrap();
                }
            });
        });
        let perdues: Vec<u16> = (1..=N)
            .filter(|&p| {
                russh::keys::known_hosts::known_host_keys_path("appris", p, &chemin)
                    .unwrap()
                    .is_empty()
            })
            .collect();
        assert_eq!(perdues, [] as [u16; 0], "clés apprises perdues (ports)");
    }
}

#[cfg(test)]
mod tests_collecte {
    use super::{Collecte, PLAFOND_SORTIE, PURGE_MAX_OCTETS};

    /// Le premier Mio est gardé à l'octet près, un caractère coupé par le
    /// plafond est retiré plutôt que changé en U+FFFD, et la purge s'arrête à
    /// sa borne d'octets.
    #[test]
    fn la_collecte_garde_le_premier_mio_et_borne_la_purge() {
        let mut c = Collecte::default();
        assert!(c.recevoir(&vec![b'a'; PLAFOND_SORTIE - 1]));
        assert!(c.recevoir("éé".as_bytes()), "la purge continue");
        assert!(c.tronquee);
        assert_eq!(c.octets.len(), PLAFOND_SORTIE);
        let texte = c.texte();
        assert_eq!(texte.len(), PLAFOND_SORTIE - 1, "le « é » coupé est retiré");
        assert!(!texte.contains('\u{fffd}'));
        let bloc = vec![0u8; 1024 * 1024];
        let mut tours = 0u64;
        while c.recevoir(&bloc) {
            tours += 1;
            assert!(
                tours <= PURGE_MAX_OCTETS / (1024 * 1024),
                "purge sans borne"
            );
        }
        assert_eq!(c.octets.len(), PLAFOND_SORTIE, "rien de plus n'est gardé");
    }
}

#[cfg(test)]
mod tests_premiers_contacts {
    use super::{
        chemin_cles_a_montrer, cle_montree, cle_reste_a_montrer, lire_cles_a_montrer,
        retenir_cle_a_montrer, CLES_A_MONTRER, MAX_CLES_A_MONTRER,
    };
    use crate::Verrou;

    /// La mémoire des clés apprises mais jamais montrées survit au processus :
    /// fermer Avash après une tentative ratée ne doit pas rendre la clé
    /// « connue ».
    #[test]
    fn une_cle_a_montrer_survit_a_la_fermeture_d_avash() {
        let _g = crate::testutil::temp_home();
        retenir_cle_a_montrer("srv.exemple", 2222, "SHA256:abc");
        // Un autre lancement : la mémoire du processus est vide, le disque non.
        CLES_A_MONTRER.verrou().clear();
        assert!(cle_reste_a_montrer("srv.exemple", 2222, "SHA256:abc"));
        // Ni un autre port, ni une autre clé du même hôte.
        assert!(!cle_reste_a_montrer("srv.exemple", 22, "SHA256:abc"));
        assert!(!cle_reste_a_montrer("srv.exemple", 2222, "SHA256:autre"));

        cle_montree("srv.exemple", 2222, "SHA256:abc");
        assert!(!cle_reste_a_montrer("srv.exemple", 2222, "SHA256:abc"));
        let chemin = chemin_cles_a_montrer().unwrap();
        assert_eq!(lire_cles_a_montrer(&chemin), Vec::new());
    }

    /// La liste en mémoire est bornée à `MAX_CLES_A_MONTRER` entrées comme le
    /// fichier : les plus anciennes sortent.
    #[test]
    fn la_liste_en_memoire_des_cles_a_montrer_est_bornee() {
        let _g = crate::testutil::temp_home();
        CLES_A_MONTRER.verrou().clear();
        let n = MAX_CLES_A_MONTRER + 10;
        for i in 0..n {
            retenir_cle_a_montrer(&format!("h{i}.exemple"), 22, "SHA256:x");
        }
        let cles = CLES_A_MONTRER.verrou().clone();
        CLES_A_MONTRER.verrou().clear();
        assert_eq!(cles.len(), MAX_CLES_A_MONTRER);
        assert_eq!(cles[0].0, "h10.exemple", "les plus anciennes sortent");
        assert_eq!(
            cles[MAX_CLES_A_MONTRER - 1].0,
            format!("h{}.exemple", n - 1)
        );
    }

    #[test]
    fn un_fichier_abime_ne_fait_ni_paniquer_ni_inventer_une_entree() {
        let _g = crate::testutil::temp_home();
        let chemin = chemin_cles_a_montrer().unwrap();
        std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
        std::fs::write(
            &chemin,
            "sans-tabulation\nhote\tpas-un-port\tSHA256:x\n\t22\tSHA256:x\nbon\t22\tSHA256:y\nhote\t22\t\n",
        )
        .unwrap();
        assert_eq!(
            lire_cles_a_montrer(&chemin),
            vec![("bon".to_owned(), 22, "SHA256:y".to_owned())]
        );
        assert!(cle_reste_a_montrer("bon", 22, "SHA256:y"));
        assert!(!cle_reste_a_montrer("hote", 22, ""));
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "android")))]
mod tests_abandon_tcp {
    /// La socket d'une session porte un délai d'acquittement
    /// (`TCP_USER_TIMEOUT`), relu ici par `getsockopt` : sans lui, une coupure
    /// en plein envoi figerait l'onglet jusqu'à l'abandon TCP du noyau.
    #[tokio::test]
    async fn la_socket_d_une_session_porte_un_delai_d_acquittement() {
        let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = ecoute.local_addr().unwrap().port();
        let socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        assert_eq!(
            socket2::SockRef::from(&socket).tcp_user_timeout().unwrap(),
            None,
            "le défaut du noyau, avant réglage"
        );
        super::borner_les_acquittements(&socket).unwrap();
        assert_eq!(
            socket2::SockRef::from(&socket).tcp_user_timeout().unwrap(),
            Some(super::ABANDON_TCP)
        );
    }
}
