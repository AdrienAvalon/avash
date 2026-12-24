//! Fichiers par le presse-papiers RDP (CLIPRDR, [MS-RDPECLIP] 2.2.5) : la
//! réception des fichiers copiés sur le bureau distant, et l'offre de fichiers
//! du poste au bureau distant.
//!
//! IronRDP porte le protocole (liste de fichiers, verrous, requêtes de contenu
//! par flux) ; ce module tient ce que le protocole ne décide pas : découper un
//! fichier en morceaux demandés à la suite, écrire chaque réponse à sa
//! position, promouvoir le fichier une fois complet, et de l'autre côté
//! parcourir les dossiers offerts et servir les octets demandés. Tout ce qui
//! vient du distant reste une entrée non fiable : IronRDP retire `..` et les
//! préfixes absolus en tête, mais laisse passer un nom sans séparateur portant
//! une lettre de lecteur (« C:evil.exe »), un nom de périphérique réservé ou un
//! nom truqué par un contrôle de direction Unicode qui inverse l'extension à
//! l'affichage, si bien qu'on revalide chaque composant nous-mêmes (voir
//! [`composant_sur`]) et qu'on rend lisible ce qu'on affiche (voir
//! [`lisible`]) ;
//! les tailles annoncées ne servent qu'à l'affichage et à borner les requêtes,
//! jamais à allouer.

use crate::verrou::Verrou as _;
use anyhow::{Context, Result};
use cap_std::fs::Dir;
use ironrdp::cliprdr::pdu::{
    ClipboardFileAttributes, FileContentsFlags, FileContentsRequest, FileContentsResponse,
    FileDescriptor,
};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

/// Taille d'un morceau demandé au distant. Un mégaoctet : assez pour que la
/// latence ne domine pas, assez peu pour que la progression se voie.
pub(crate) const MORCEAU: u32 = 1 << 20;
/// Morceaux en vol par fichier : chaque requête porte son propre `streamId`,
/// les réponses reviennent dans l'ordre que le serveur veut.
pub(crate) const EN_VOL: usize = 4;
/// Ce qu'on laisse à un morceau pour arriver. Quatre sont en vol : au débit le
/// plus bas qu'on veuille servir (128 kbit/s), le dernier met un peu plus de
/// quatre minutes. À soixante secondes, le défaut de la bibliothèque, un gros
/// fichier échouait toujours sous 560 kbit/s.
pub(crate) const DELAI_MORCEAU: std::time::Duration = std::time::Duration::from_secs(5 * 60);
/// Plus grande demande qu'on sert au distant d'un coup (16 Mio) : un serveur
/// peut demander `u32::MAX` octets, on ne lit pas cela en mémoire.
pub(crate) const SERVI_MAX: u32 = 16 << 20;
/// Nombre de fichiers qu'une offre peut porter, racines désignées et dossiers
/// parcourus compris.
pub(crate) const FICHIERS_MAX: usize = 10_000;

/// Un fichier annoncé par le distant, tel que l'interface le présente.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct FichierDistant {
    /// Chemin relatif, séparateurs `/`, nom compris.
    pub(crate) chemin: String,
    pub(crate) taille: u64,
    pub(crate) dossier: bool,
}

/// Un caractère qui ment sur ce qu'on lit : contrôles de direction
/// bidirectionnelle (ils réordonnent le texte qui suit), caractères invisibles
/// sans chasse (un nom peut alors se lire comme un autre), et caractères qui
/// coupent une ligne d'affichage en deux. Voir [`composant_sur`].
///
/// U+2028 et U+2029 comptent autant que les contrôles C0/C1 : dans un nœud
/// texte de la webview, « \n » est replié en espace, eux restent des sauts de
/// ligne forcés.
///
/// L'antiliant et le liant sans chasse (U+200C, U+200D) restent permis : ils
/// ne réordonnent rien, l'écriture persane repose sur l'antiliant et les
/// séquences emoji sur le liant. Les sélecteurs de variante restent permis
/// pour la même raison (U+FE0F fait l'emoji).
fn caractere_trompeur(c: char) -> bool {
    matches!(c,
        '\u{0}'..='\u{1f}'
            | '\u{7f}'..='\u{9f}'
            | '\u{ad}'
            | '\u{61c}'
            | '\u{115f}'
            | '\u{1160}'
            | '\u{180e}'
            | '\u{200b}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{3164}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff9}'..='\u{fffb}')
}

/// Le même nom, mais lisible : chaque caractère trompeur devient U+FFFD.
///
/// L'interface voit le nom annoncé *avant* que l'utilisateur accepte la
/// réception, et le voit encore dans les messages d'erreur du bilan : sans
/// cela, « malware\u{202E}txt.exe » s'afficherait « malwareexe.txt » et le
/// texte qui l'entoure partirait à l'envers.
fn lisible(nom: &str) -> String {
    if nom.chars().any(caractere_trompeur) {
        nom.chars()
            .map(|c| if caractere_trompeur(c) { '\u{fffd}' } else { c })
            .collect()
    } else {
        nom.to_owned()
    }
}

/// Chemin relatif d'un descripteur, séparateurs `/`, rendu lisible pour
/// l'affichage : ce chemin ne sert jamais à ouvrir un fichier (c'est
/// [`chemin_local`] qui construit la cible), seulement à dire à l'utilisateur
/// ce que le distant annonce.
fn chemin_relatif(d: &FileDescriptor) -> String {
    let brut = match d.relative_path.as_deref().filter(|p| !p.is_empty()) {
        Some(p) => format!("{}/{}", p.replace('\\', "/"), d.name),
        None => d.name.clone(),
    };
    lisible(&brut)
}

fn est_dossier(d: &FileDescriptor) -> bool {
    d.attributes
        .is_some_and(|a| a.contains(ClipboardFileAttributes::DIRECTORY))
}

/// Noms montrés au parent pour un lot, au plus : la boîte native en montre
/// les premiers et compte le reste.
const NOMS_ANNONCES_MAX: usize = 20;

/// La ligne `FICHIERS <json>` qui annonce au parent, sur la sortie standard,
/// le lot `lot` que le distant a copié : ses premiers éléments, leur nombre
/// et leur taille. Le parent la montre dans sa boîte de consentement, et
/// c'est sur ce numéro qu'il rend son accord (`Accords`).
pub(crate) fn ligne_lot(distants: &Distants) -> String {
    let (lot, liste) = (distants.lot, distants.liste.as_slice());
    let tous = annonce(liste);
    let nombre = tous.len();
    let premiers: Vec<_> = tous.into_iter().take(NOMS_ANNONCES_MAX).collect();
    // Les éléments dont un composant commence par un point (`.bashrc`,
    // `.config/autostart/…`) : cachés dans un gestionnaire de fichiers, la
    // boîte native les signale.
    let caches = liste
        .iter()
        .filter(|d| chemin_relatif(d).split('/').any(|c| c.starts_with('.')))
        .count();
    // Les fichiers dont le distant ne dit pas la taille : ils ne comptent
    // pas dans `octets`, et la boîte dit « taille inconnue » plutôt que 0 o.
    let tailles_inconnues = liste
        .iter()
        .filter(|d| !est_dossier(d) && d.file_size.is_none())
        .count();
    let json = serde_json::json!({
        "lot": lot,
        "empreinte": distants.empreinte,
        "nombre": nombre,
        "caches": caches,
        "octets": octets_annonces(liste),
        "tailles_inconnues": tailles_inconnues,
        "fichiers": premiers,
    });
    format!("FICHIERS {json}")
}

/// Ce que l'interface reçoit quand le distant a copié des fichiers.
pub(crate) fn annonce(files: &[FileDescriptor]) -> Vec<FichierDistant> {
    files
        .iter()
        .map(|d| FichierDistant {
            chemin: chemin_relatif(d),
            taille: if est_dossier(d) {
                0
            } else {
                d.file_size.unwrap_or(0)
            },
            dossier: est_dossier(d),
        })
        .collect()
}

/// Les fichiers que le distant a copiés, en attente d'une décision, tels
/// qu'annoncés au parent (voir [`annoncer_lot`]).
#[derive(Debug, Clone)]
pub(crate) struct Distants {
    pub(crate) liste: Vec<FileDescriptor>,
    /// Le verrou du distant sur sa copie (`lockId`), s'il en a posé un.
    pub(crate) data_id: Option<u32>,
    /// Numéro du lot, unique dans tout le processus.
    pub(crate) lot: u64,
    /// SHA-256 de la liste (noms, chemins, tailles, attributs), en hexadécimal.
    pub(crate) empreinte: String,
}

/// Le prochain numéro de lot. Global au processus, jamais remis à zéro : les
/// accords vivent dans tout le processus, et un accord resté d'un tour
/// précédent (reconnexion, redirection) ne doit valoir pour aucun autre lot.
static PROCHAIN_LOT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// L'empreinte d'une liste de fichiers distants : ce que le parent a montré
/// à l'utilisateur, et à quoi son accord est lié.
fn empreinte_liste(liste: &[FileDescriptor]) -> String {
    use sha2::Digest as _;
    let mut h = sha2::Sha256::new();
    for d in liste {
        // Longueurs en tête : deux listes différentes ne s'enchaînent jamais
        // en un même flux d'octets.
        let rel = chemin_relatif(d);
        h.update((rel.len() as u64).to_le_bytes());
        h.update(rel.as_bytes());
        h.update(d.file_size.unwrap_or(u64::MAX).to_le_bytes());
        h.update([u8::from(est_dossier(d))]);
    }
    h.finalize().iter().map(|o| format!("{o:02x}")).collect()
}

/// Le distant a changé son presse-papiers : la liste en attente est caduque.
/// Tout accord en attente est oublié, et rend la ligne à écrire au parent
/// sur la sortie standard pour qu'il oublie son lot.
pub(crate) fn rendre_caduc(accords: &Accords) -> &'static str {
    accords.vider();
    "FICHIERS_CADUC"
}

/// Un nouveau lot de fichiers distants : numéro neuf, empreinte de la liste,
/// et tout accord encore en attente oublié (il visait une copie que le
/// distant vient de remplacer).
pub(crate) fn annoncer_lot(
    accords: &Accords,
    liste: Vec<FileDescriptor>,
    data_id: Option<u32>,
) -> Distants {
    accords.vider();
    let lot = PROCHAIN_LOT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let empreinte = empreinte_liste(&liste);
    Distants {
        liste,
        data_id,
        lot,
        empreinte,
    }
}

/// Les accords de réception donnés par le parent, une ligne
/// `ACCORD <lot> <empreinte> <dossier>` sur l'entrée standard par accord.
///
/// Un script de la webview atteint le WebSocket avec le jeton : le
/// consentement ne peut donc pas venir de la page. Le parent montre la liste
/// dans une boîte native, crée le dossier du lot, puis écrit l'accord ; ce
/// processus ne reçoit que pour un lot accordé, dans ce dossier, une seule
/// fois. Le message `[16]` n'est qu'un signal de départ.
#[derive(Debug, Default)]
pub struct Accords {
    inner: std::sync::Mutex<Vec<Accord>>,
}

/// Un accord du parent : le lot, l'empreinte de la liste qu'il a montrée,
/// et le dossier qu'il a créé pour elle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accord {
    pub lot: u64,
    pub empreinte: String,
    pub dossier: PathBuf,
}

/// Accords gardés au plus : le parent n'en écrit qu'un par lot, et un lot
/// chasse le précédent. Borne de principe contre une entrée qui s'emballe.
const ACCORDS_MAX: usize = 8;

impl Accords {
    /// Constructible en `static`.
    pub const fn new() -> Self {
        Self {
            inner: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// Retient un accord du parent.
    pub fn accorder(&self, accord: Accord) {
        let mut g = self.inner.verrou();
        if g.len() == ACCORDS_MAX {
            g.remove(0);
        }
        g.push(accord);
    }

    /// Oublie tous les accords : à chaque nouveau lot et à chaque tour de
    /// session, un accord en attente ne vise plus rien de vivant.
    pub fn vider(&self) {
        self.inner.verrou().clear();
    }

    /// Consomme l'accord du lot `lot` : il ne sert qu'une fois. Un accord en
    /// route (le parent écrit sur stdin juste avant que la page n'envoie le
    /// `[16]`, par deux fils que rien n'ordonne) est attendu au plus
    /// `DELAI_DESIGNATION`, comme une désignation d'offre.
    async fn prendre(&self, distants: &Distants) -> Option<PathBuf> {
        let debut = std::time::Instant::now();
        loop {
            {
                let mut g = self.inner.verrou();
                if let Some(i) = g.iter().position(|a| a.lot == distants.lot) {
                    let a = g.remove(i);
                    // Le bon numéro pour une autre liste : refusé, et
                    // consommé quand même.
                    return (a.empreinte == distants.empreinte).then_some(a.dossier);
                }
            }
            if debut.elapsed() >= DELAI_DESIGNATION {
                return None;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
}

/// Une ligne de stdin est-elle un accord
/// (`ACCORD <lot> <empreinte> <dossier absolu>`) ? `Err` pour une ligne
/// d'accord malformée, que l'appelant journalise.
pub fn accord_depuis_ligne(ligne: &str) -> Option<std::result::Result<Accord, String>> {
    let reste = ligne
        .trim_end_matches(['\n', '\r'])
        .strip_prefix("ACCORD ")?;
    let lu = reste.split_once(' ').and_then(|(lot, suite)| {
        let (empreinte, chemin) = suite.split_once(' ')?;
        let dossier = PathBuf::from(chemin);
        let bonne = empreinte.len() == 64 && empreinte.bytes().all(|o| o.is_ascii_hexdigit());
        (bonne && dossier.is_absolute()).then_some(Accord {
            lot: lot.parse().ok()?,
            empreinte: empreinte.to_owned(),
            dossier,
        })
    });
    Some(lu.ok_or_else(|| format!("accord illisible ou dossier non absolu ignoré : {reste:?}")))
}

/// Les accords de ce processus, alimentés par la lecture de stdin.
pub static ACCORDS: Accords = Accords::new();

/// La demande `[16] RECEVOIR` du WebSocket, de contenu `corps` : la réception
/// à démarrer pour les fichiers distants en attente, dans le dossier que le
/// parent a accordé pour ce lot, ou ce qui l'empêche.
pub(crate) async fn demande_de_reception(
    corps: &[u8],
    distants: &Distants,
    accords: &Accords,
    premier_flux: u32,
) -> std::result::Result<Reception, String> {
    // Le corps ne compte pas : ni dossier, ni consentement.
    let _ = corps;
    let dossier = accords
        .prendre(distants)
        .await
        .ok_or_else(|| "réception non accordée par l'application".to_owned())?;
    // Le parent vient de créer ce dossier ; il doit l'être encore, pas sous
    // la forme d'un lien, et ni lui ni son parent `Avash` ne doivent être
    // modifiables par un autre compte (dossier des téléchargements partagé).
    let sur = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && a_nous_seul(&m));
    let parent_sur = dossier.parent().is_some_and(sur);
    if !sur(&dossier) || !parent_sur {
        return Err(format!(
            "{} n'est pas un dossier de réception à vous seul",
            dossier.display()
        ));
    }
    // Le dossier est ouvert une fois, ici ; tout s'écrit ensuite par rapport
    // à ce descripteur.
    let racine = ouvrir_racine(&dossier)
        .map_err(|e| format!("{} : ouverture refusée ({e})", dossier.display()))?;
    Ok(Reception::sur(
        dossier,
        racine,
        distants.liste.clone(),
        distants.data_id,
        premier_flux,
    ))
}

/// Ce dossier est-il au compte courant, et à lui seul en écriture ? Voir
/// [`demande_de_reception`].
#[cfg(unix)]
fn a_nous_seul(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    // SAFETY: geteuid n'a ni argument ni précondition et ne peut pas échouer.
    let moi = unsafe { libc::geteuid() };
    m.uid() == moi && m.mode() & 0o022 == 0
}

#[cfg(not(unix))]
fn a_nous_seul(_m: &std::fs::Metadata) -> bool {
    true
}

/// Un composant de nom sûr : un unique [`Component::Normal`], sans deux-points
/// (préfixe de disque « C: » ou flux ADS sous Windows), sans séparateur ni
/// octet nul, sans caractère trompeur ([`caractere_trompeur`]), et qui n'est
/// pas un nom de périphérique réservé Windows (CON, NUL, LPT1…, que
/// `sanitize_file_path` ne filtre pas).
///
/// Un « malware\u{202E}txt.exe » se lirait « malwareexe.txt » à l'acceptation
/// comme dans le gestionnaire de fichiers : on refuse le fichier plutôt que de
/// réécrire son nom, pour que le nom accepté soit celui que l'utilisateur a vu.
///
/// `sanitize_file_path` d'IronRDP laisse passer « C:evil.exe », et sous
/// Windows `PathBuf::push` d'un tel nom remplace le chemin construit, hors du
/// dossier de réception : chaque composant est donc validé ici.
///
/// Ni point ni espace en fin de nom : Windows les retire, et `CON ` mènerait
/// au périphérique malgré le test amont, qui compare le radical.
fn composant_sur(c: &str) -> bool {
    if c.contains([':', '/', '\\', '\0'])
        || c.ends_with(['.', ' '])
        || ironrdp::cliprdr::is_windows_device_name(c)
    {
        return false;
    }
    if c.chars().any(caractere_trompeur) {
        return false;
    }
    let mut composants = Path::new(c).components();
    matches!(
        (composants.next(), composants.next()),
        (Some(Component::Normal(_)), None)
    )
}

/// Chemin d'un fichier reçu, **relatif au dossier du lot** : son chemin
/// relatif annoncé puis son nom. Un nom qui existe déjà prend un suffixe
/// « (2) », « (3) »… plutôt que d'écraser : le poste garde ce qu'il avait.
///
/// Chaque composant (parties du chemin relatif et nom) doit être sûr
/// ([`composant_sur`]) ; sinon `None`, et l'appelant écarte le fichier avec une
/// entrée dans `erreurs` plutôt que d'écrire hors du dossier.
///
/// Le chemin rendu ne porte ni racine ni `..` : il ne se résout que par
/// rapport au descripteur du dossier du lot ([`ouvrir_racine`]).
fn chemin_local(d: &FileDescriptor) -> Option<PathBuf> {
    let mut p = PathBuf::new();
    if let Some(rel) = d.relative_path.as_deref().filter(|r| !r.is_empty()) {
        // Découpe sur `/` et `\` : IronRDP joint avec `\`, mais un composant
        // piégé pourrait porter l'autre séparateur (défense en profondeur).
        for c in rel
            .split(['\\', '/'])
            .filter(|c| !c.is_empty() && *c != "." && *c != "..")
        {
            if !composant_sur(c) {
                return None;
            }
            p.push(c);
        }
    }
    if !composant_sur(&d.name) {
        return None;
    }
    p.push(&d.name);
    // Défense en profondeur : après le join, le chemin n'est fait que de
    // composants ordinaires (les composants validés le garantissent déjà).
    p.components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then_some(p)
}

/// [`chemin_local`] pour un nom et un chemin relatif bruts, tels qu'un
/// serveur les annonce. Public pour la cible de fuzzing `chemins_distants`.
#[must_use]
pub fn chemin_local_annonce(relatif: Option<&str>, nom: &str) -> Option<PathBuf> {
    let mut d = FileDescriptor::new(nom);
    d.relative_path = relatif.map(str::to_owned);
    chemin_local(&d)
}

/// Ouvre le dossier du lot une fois pour toutes : toute écriture de la
/// réception se fait ensuite par rapport à ce descripteur (`openat`,
/// `mkdirat`, `linkat` sous Unix, poignée sous Windows, par `cap-std`), jamais
/// par chemin absolu.
///
/// Par chemin, un composant échangé contre un lien entre le contrôle et
/// l'écriture ferait écrire ailleurs. Avec le descripteur, ce qui a été ouvert
/// reste ce qui est écrit, et `cap-std` refuse toute résolution qui sortirait
/// du dossier.
///
/// Sous Unix, l'ouverture porte `O_DIRECTORY | O_NOFOLLOW` : un lien posé à la
/// place du dossier fait échouer l'ouverture au lieu d'être suivi. Le contrôle
/// de propriété ([`a_nous_seul`]) se refait ensuite sur le descripteur ouvert,
/// pas sur le nom.
fn ouvrir_racine(dossier: &Path) -> std::io::Result<Dir> {
    #[cfg(unix)]
    let racine = {
        use std::os::unix::fs::OpenOptionsExt as _;
        let f = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(dossier)?;
        Dir::from_std_file(f)
    };
    #[cfg(not(unix))]
    let racine = Dir::open_ambient_dir(dossier, cap_std::ambient_authority())?;
    let m = racine.dir_metadata()?;
    if !m.is_dir() || !racine_a_nous_seul(&m) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "le dossier ouvert n'est pas à vous seul",
        ));
    }
    Ok(racine)
}

/// [`a_nous_seul`], lu sur le descripteur ouvert du dossier du lot.
#[cfg(unix)]
fn racine_a_nous_seul(m: &cap_std::fs::Metadata) -> bool {
    use cap_std::fs::MetadataExt as _;
    // SAFETY: geteuid n'a ni argument ni précondition et ne peut pas échouer.
    let moi = unsafe { libc::geteuid() };
    m.uid() == moi && m.mode() & 0o022 == 0
}

#[cfg(not(unix))]
fn racine_a_nous_seul(_m: &cap_std::fs::Metadata) -> bool {
    true
}

/// Joue `f` sur le dossier du lot hors du fil asynchrone : les appels de
/// `cap-std` sont bloquants, et un dossier de réception peut vivre sur un
/// disque lent ou un partage réseau.
async fn sur_racine<T, F>(racine: &Arc<Dir>, f: F) -> std::io::Result<T>
where
    T: Send + 'static,
    F: FnOnce(&Dir) -> T + Send + 'static,
{
    let racine = Arc::clone(racine);
    tokio::task::spawn_blocking(move || f(&racine))
        .await
        .map_err(std::io::Error::other)
}

/// Un nom déjà pris sous `racine`, lien symbolique compris (même pendouillant).
/// `exists()` suit les liens : un lien pendouillant passerait pour un nom libre
/// et l'écriture irait au bout du lien.
fn occupe(racine: &Dir, p: &Path) -> bool {
    racine.symlink_metadata(p).is_ok()
}

/// Crée sous `racine` chaque composant manquant de `chemin` (relatif) sans
/// jamais suivre un lien : un composant qui existe déjà mais n'est pas un vrai
/// dossier (lien symbolique en tête) fait échouer la préparation.
///
/// `create_dir_all` traverse un sous-dossier qui est en réalité un lien : un
/// `partage -> ~/.ssh` préexistant laisserait un serveur annonçant
/// `relative_path = "partage"` écrire où pointe le lien. Le descripteur
/// ([`ouvrir_racine`]) ajoute une seconde barrière contre un échange tardif.
fn creer_sous(racine: &Dir, chemin: &Path) -> Result<()> {
    let mut courant = PathBuf::new();
    for c in chemin.components() {
        courant.push(c);
        match racine.symlink_metadata(&courant) {
            Ok(m) if m.is_dir() => continue,
            Ok(m) if m.is_symlink() => {
                anyhow::bail!("{} est un lien symbolique", courant.display())
            }
            Ok(_) => anyhow::bail!("{} n'est pas un dossier", courant.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("lecture de {}", courant.display())),
        }
        match creer_dossier_prive(racine, &courant) {
            Ok(()) => {}
            // Course avec un autre écrivain : on repasse par la même règle,
            // c'est le lien qu'on refuse, pas la simultanéité.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let vrai_dossier = racine.symlink_metadata(&courant).is_ok_and(|m| m.is_dir());
                if !vrai_dossier {
                    anyhow::bail!("{} n'est pas un dossier", courant.display());
                }
            }
            Err(e) => return Err(e).with_context(|| format!("création de {}", courant.display())),
        }
    }
    Ok(())
}

fn sans_collision(racine: &Dir, p: &Path) -> PathBuf {
    if !occupe(racine, p) {
        return p.to_path_buf();
    }
    let tige = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = p
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for n in 2..10_000u32 {
        let candidat = p.with_file_name(format!("{tige} ({n}){ext}"));
        if !occupe(racine, &candidat) {
            return candidat;
        }
    }
    p.to_path_buf()
}

/// Ouvre un fichier de travail neuf sans jamais tronquer un fichier existant :
/// `create_new` sur `base`, puis sur des noms dérivés « (2) », « (3) »… tant
/// qu'un fichier occupe le nom. Rend le chemin retenu (relatif à `racine`) et
/// le fichier ouvert.
///
/// `create_new` ferme aussi la course entre le test d'existence et
/// l'ouverture.
fn ouvrir_travail(racine: &Dir, base: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    let tige = base
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut chemin = base.to_path_buf();
    let mut n = 2u32;
    loop {
        match racine.open_with(&chemin, &ouvrir_neuf_prive()) {
            Ok(f) => return Ok((chemin, f.into_std())),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 10_000 => {
                chemin = base.with_file_name(format!("{tige} ({n}).part"));
                n += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Un fichier en cours de réception.
///
/// `fichier` précède `partiel` : les champs se détruisent dans l'ordre de
/// déclaration, et Windows refuse de supprimer un fichier encore ouvert.
struct EnCours {
    index: usize,
    fichier: tokio::fs::File,
    partiel: Partiel,
    cible: PathBuf,
    /// Où s'arrête la demande ; une réponse courte la ramène à ce qui est venu.
    taille: u64,
    /// La taille que le distant a annoncée, elle, ne change pas.
    annonce: u64,
    /// Prochaine position à demander.
    demande: u64,
    /// Octets écrits.
    recu: u64,
    /// Requêtes en vol : `streamId` → (position, longueur demandée).
    en_vol: HashMap<u32, (u64, u32)>,
    /// `streamId` d'une requête FILECONTENTS_SIZE en attente, quand le
    /// descripteur n'a pas donné la taille (FD_FILESIZE absent) ; sinon `None`.
    flux_taille: Option<u32>,
}

/// L'état d'une réception : les fichiers annoncés, celui qu'on reçoit, ce qui
/// a été écrit. Produit les requêtes à envoyer, consomme les réponses.
pub(crate) struct Reception {
    /// Le chemin du dossier du lot, pour l'affichage seulement.
    dossier: PathBuf,
    /// Le dossier du lot, ouvert : toutes les écritures s'y rapportent.
    racine: Arc<Dir>,
    fichiers: Vec<FileDescriptor>,
    data_id: Option<u32>,
    prochain: usize,
    en_cours: Option<EnCours>,
    prochain_flux: u32,
    fait: u64,
    total: u64,
    termines: usize,
    erreurs: Vec<String>,
}

/// Où en est une réception, pour l'interface.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Progression {
    pub(crate) fichier: String,
    pub(crate) fait: u64,
    pub(crate) total: u64,
    pub(crate) termines: usize,
    pub(crate) nombre: usize,
}

/// Crée un dossier de test (et ses parents) en 0700, comme l'application
/// (`creer_prive`, rdp_reception.rs) : avec le masque du compte, un umask 002
/// (groupe privé d'Ubuntu) le rendrait inscriptible par le groupe, et le
/// contrôle de propriété le refuserait.
#[cfg(test)]
pub(crate) fn dossier_de_test(p: &Path) {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        b.mode(0o700);
    }
    b.create(p).unwrap();
}

impl Reception {
    /// Réception dans `dossier`, ouvert pour l'occasion : raccourci des tests,
    /// la session passe par [`demande_de_reception`].
    #[cfg(test)]
    pub(crate) fn nouvelle(
        dossier: PathBuf,
        fichiers: Vec<FileDescriptor>,
        data_id: Option<u32>,
        premier_flux: u32,
    ) -> Self {
        dossier_de_test(&dossier);
        let racine = ouvrir_racine(&dossier).unwrap();
        Self::sur(dossier, racine, fichiers, data_id, premier_flux)
    }

    pub(crate) fn sur(
        dossier: PathBuf,
        racine: Dir,
        fichiers: Vec<FileDescriptor>,
        data_id: Option<u32>,
        premier_flux: u32,
    ) -> Self {
        // Saturé : voir `octets_annonces`.
        let total = fichiers
            .iter()
            .filter(|d| !est_dossier(d))
            .map(|d| d.file_size.unwrap_or(0))
            .fold(0u64, u64::saturating_add);
        Self {
            dossier,
            racine: Arc::new(racine),
            fichiers,
            data_id,
            prochain: 0,
            en_cours: None,
            prochain_flux: premier_flux,
            fait: 0,
            total,
            termines: 0,
            erreurs: Vec::new(),
        }
    }

    pub(crate) fn dossier(&self) -> &Path {
        &self.dossier
    }

    pub(crate) fn terminee(&self) -> bool {
        self.en_cours.is_none() && self.prochain >= self.fichiers.len()
    }

    pub(crate) fn erreurs(&self) -> &[String] {
        &self.erreurs
    }

    /// Le distant n'a-t-il posé aucun verrou sur sa liste ? Une nouvelle copie
    /// là-bas la remplace alors, et les plages suivantes, demandées par rang,
    /// viendraient d'autres fichiers.
    pub(crate) fn sans_verrou(&self) -> bool {
        self.data_id.is_none()
    }

    /// Arrête la réception : le fichier en cours et les suivants entrent au
    /// bilan avec `raison`. Ce qui est déjà complet reste.
    pub(crate) fn interrompre(&mut self, raison: &str) {
        let en_cours = self.en_cours.take().map(|e| e.index);
        for index in en_cours
            .into_iter()
            .chain(self.prochain..self.fichiers.len())
        {
            let nom = chemin_relatif(&self.fichiers[index]);
            self.erreurs.push(format!("{nom} : {raison}"));
            self.termines += 1;
        }
        self.prochain = self.fichiers.len();
    }

    /// Cette requête appartient-elle au fichier en cours ?
    fn suit(&self, stream_id: u32) -> bool {
        self.en_cours
            .as_ref()
            .is_some_and(|e| e.flux_taille == Some(stream_id) || e.en_vol.contains_key(&stream_id))
    }

    pub(crate) fn progression(&self) -> Progression {
        Progression {
            fichier: self
                .en_cours
                .as_ref()
                .and_then(|e| self.fichiers.get(e.index))
                .map(chemin_relatif)
                .unwrap_or_default(),
            fait: self.fait,
            total: self.total,
            termines: self.termines,
            nombre: self.fichiers.len(),
        }
    }

    /// Ouvre les fichiers suivants jusqu'à en avoir un en réception, et rend
    /// les requêtes à envoyer.
    pub(crate) async fn demarrer(&mut self) -> Vec<FileContentsRequest> {
        while self.en_cours.is_none() && self.prochain < self.fichiers.len() {
            let index = self.prochain;
            self.prochain += 1;
            let d = self.fichiers[index].clone();
            let Some(cible) = chemin_local(&d) else {
                // Nom refusé (préfixe de disque, séparateur, périphérique
                // réservé, caractère trompeur) : on n'écrit rien et on signale
                // le fichier.
                self.erreurs
                    .push(format!("{} : nom de fichier refusé", chemin_relatif(&d)));
                self.termines += 1;
                continue;
            };
            if est_dossier(&d) {
                let fait = sur_racine(&self.racine, move |r| creer_sous(r, &cible)).await;
                if let Err(e) = fait.map_err(anyhow::Error::from).and_then(|r| r) {
                    self.erreurs.push(format!("{} : {e}", chemin_relatif(&d)));
                }
                self.termines += 1;
                continue;
            }
            match self.ouvrir(index, &d, cible).await {
                Ok(Some(reqs)) => return reqs,
                Ok(None) => self.termines += 1, // fichier vide, déjà écrit
                Err(e) => {
                    self.erreurs.push(format!("{} : {e:#}", chemin_relatif(&d)));
                    self.termines += 1;
                }
            }
        }
        Vec::new()
    }

    async fn ouvrir(
        &mut self,
        index: usize,
        d: &FileDescriptor,
        cible: PathBuf,
    ) -> Result<Option<Vec<FileContentsRequest>>> {
        let vide = d.file_size == Some(0);
        // Dossiers parents, nom libre et fichier de travail d'un seul tenant,
        // par rapport au descripteur du dossier du lot.
        let prepare = sur_racine(&self.racine, move |r| -> Result<_> {
            if let Some(parent) = cible.parent() {
                creer_sous(r, parent)?;
            }
            let cible = sans_collision(r, &cible);
            if vide {
                creer_vide(r, &cible)?;
                return Ok(None);
            }
            let mut base = cible.as_os_str().to_owned();
            base.push(".part");
            let base = PathBuf::from(base);
            let (partiel, fichier) = ouvrir_travail(r, &base)
                .with_context(|| format!("création de {}", base.display()))?;
            Ok(Some((cible, partiel, fichier)))
        })
        .await??;
        // On distingue `Some(0)` (le distant affirme un fichier vide, on le
        // crée tel quel) de `None` (FD_FILESIZE absent : la taille est inconnue,
        // MS-RDPECLIP 2.2.5.2.3.1), sans quoi un fichier sans taille serait
        // reçu vide et compté réussi. Pour `None`, on demande d'abord la
        // taille par FILECONTENTS_SIZE (plus bas). Le fichier vide est créé
        // dans `prepare`, qui rend alors `None`.
        let Some((cible, partiel, fichier)) = prepare else {
            return Ok(None);
        };
        // Fichier de travail : jamais `File::create`, qui tronque. Le nom vient
        // du serveur, et un navigateur peut écrire son téléchargement en cours
        // sous le même « <nom>.part ». On ouvre en `create_new` et, si le nom
        // est pris, on se replie sur un nom de travail dérivé.
        self.en_cours = Some(EnCours {
            index,
            fichier: tokio::fs::File::from_std(fichier),
            partiel: Partiel::nouveau(Arc::clone(&self.racine), partiel),
            cible,
            taille: d.file_size.unwrap_or(0),
            annonce: d.file_size.unwrap_or(0),
            demande: 0,
            recu: 0,
            en_vol: HashMap::new(),
            flux_taille: None,
        });
        // Taille connue (> 0) : on demande les plages. Taille inconnue (`None`) :
        // on demande d'abord la taille, la réponse SIZE fixera `taille`.
        if d.file_size.is_some() {
            Ok(Some(self.remplir()))
        } else {
            Ok(Some(self.demander_taille()))
        }
    }

    /// Émet une requête FILECONTENTS_SIZE pour le fichier en cours dont le
    /// descripteur n'a pas donné la taille (FD_FILESIZE absent). La réponse
    /// (8 octets, taille en petit-boutien, MS-RDPECLIP 2.2.5.4) fixera `taille`
    /// dans [`Self::recevoir`], puis les plages suivront par [`Self::remplir`].
    fn demander_taille(&mut self) -> Vec<FileContentsRequest> {
        let data_id = self.data_id;
        let stream_id = {
            let f = self.prochain_flux;
            self.prochain_flux = self.prochain_flux.wrapping_add(1).max(1);
            f
        };
        let Some(e) = self.en_cours.as_mut() else {
            return Vec::new();
        };
        e.flux_taille = Some(stream_id);
        let index = i32::try_from(e.index).unwrap_or(i32::MAX);
        vec![FileContentsRequest {
            stream_id,
            index,
            flags: FileContentsFlags::SIZE,
            position: 0,
            requested_size: 8,
            data_id,
        }]
    }

    /// Remet des requêtes en vol jusqu'à `EN_VOL`, ou jusqu'à la fin du fichier.
    fn remplir(&mut self) -> Vec<FileContentsRequest> {
        let data_id = self.data_id;
        let mut flux_ids = Vec::new();
        let Some(e) = self.en_cours.as_mut() else {
            return Vec::new();
        };
        let mut reqs = Vec::new();
        // `flux_ids` compte avec `en_vol`, qui ne se remplit qu'après cette
        // boucle : sans lui, toutes les plages partiraient d'un coup (test
        // `un_gros_fichier_ne_met_jamais_plus_de_en_vol_requetes_en_vol`).
        while e.en_vol.len() + flux_ids.len() < EN_VOL && e.demande < e.taille {
            let longueur =
                u32::try_from((e.taille - e.demande).min(u64::from(MORCEAU))).unwrap_or(MORCEAU);
            flux_ids.push((e.demande, longueur));
            e.demande += u64::from(longueur);
        }
        let index = i32::try_from(e.index).unwrap_or(i32::MAX);
        for (position, longueur) in flux_ids {
            let stream_id = {
                let f = self.prochain_flux;
                self.prochain_flux = self.prochain_flux.wrapping_add(1).max(1);
                f
            };
            if let Some(e) = self.en_cours.as_mut() {
                e.en_vol.insert(stream_id, (position, longueur));
            }
            reqs.push(FileContentsRequest {
                stream_id,
                index,
                flags: FileContentsFlags::RANGE,
                position,
                requested_size: longueur,
                data_id,
            });
        }
        reqs
    }

    /// Une réponse du distant (`None` : erreur). Rend les requêtes suivantes ;
    /// quand le fichier est complet, il est promu et le suivant commence.
    pub(crate) async fn recevoir(
        &mut self,
        stream_id: u32,
        donnees: Option<&[u8]>,
    ) -> Vec<FileContentsRequest> {
        let Some(e) = self.en_cours.as_mut() else {
            return Vec::new();
        };
        if e.flux_taille == Some(stream_id) {
            // Réponse à la requête FILECONTENTS_SIZE émise pour un descripteur
            // sans FD_FILESIZE : 8 octets, taille en petit-boutien (2.2.5.4).
            e.flux_taille = None;
            let taille = donnees
                .and_then(|d| <[u8; 8]>::try_from(d).ok())
                .map(u64::from_le_bytes);
            let Some(taille) = taille else {
                // Toujours pas de taille : on ne peut pas recevoir ce fichier,
                // et on le signale au lieu de le compter « réussi » (0 octet).
                return self.abandonner_en_cours("taille inconnue").await;
            };
            // L'utilisateur a accepté un fichier de taille inconnue : la
            // réponse SIZE pourrait annoncer n'importe quoi et remplir le
            // disque. Ce qui ne laisse pas au volume sa réserve
            // (`RESERVE_TAILLE_APPRISE`) est refusé avant toute plage.
            let libres = crate::disque::octets_libres(&self.dossier);
            if taille > libres.saturating_sub(RESERVE_TAILLE_APPRISE) {
                return self
                    .abandonner_en_cours(&format!(
                        "taille annoncée après coup ({taille} octets) : il ne resterait \
                         pas {RESERVE_TAILLE_APPRISE} octets libres dans le dossier \
                         ({libres} octets libres)"
                    ))
                    .await;
            }
            e.taille = taille;
            e.annonce = taille;
            // La taille annoncée manquait au total (comptée 0) : on la rattrape
            // pour que la progression n'affiche plus 0 pour ce fichier.
            self.total = self.total.saturating_add(taille);
            if taille == 0 {
                // Le distant confirme un fichier vide : le `.part` (vide) est
                // promu tel quel.
                return self.promouvoir_et_suivre().await;
            }
            return self.remplir();
        }
        let Some((position, longueur)) = e.en_vol.remove(&stream_id) else {
            return Vec::new(); // une réponse à une requête qu'on ne suit plus
        };
        let mut echec: Option<String> = None;
        match donnees {
            None => echec = Some("le distant a refusé de servir le fichier".to_owned()),
            Some(d) => {
                // Un serveur ne rend jamais plus que demandé ; s'il le fait, on
                // n'écrit que la fenêtre demandée.
                let d = &d[..d.len().min(longueur as usize)];
                let ecrit = async {
                    e.fichier
                        .seek(std::io::SeekFrom::Start(position))
                        .await
                        .context("positionnement")?;
                    e.fichier.write_all(d).await.context("écriture")?;
                    anyhow::Ok(())
                }
                .await;
                match ecrit {
                    Ok(()) => {
                        e.recu += d.len() as u64;
                        self.fait += d.len() as u64;
                        // Moins que demandé : le fichier a rétréci ou le serveur
                        // coupe court. On ne demandera pas plus loin que ce qui
                        // vient d'arriver.
                        if (d.len() as u64) < u64::from(longueur) {
                            e.taille = e.taille.min(position + d.len() as u64);
                        }
                    }
                    Err(err) => echec = Some(format!("{err:#}")),
                }
            }
        }
        if let Some(raison) = echec {
            return self.abandonner_en_cours(&raison).await;
        }
        let complet = self
            .en_cours
            .as_ref()
            .is_some_and(|e| e.recu >= e.taille && e.en_vol.is_empty());
        if complet {
            return self.promouvoir_et_suivre().await;
        }
        self.remplir()
    }

    /// Abandonne le fichier en cours : la raison entre au bilan, le `.part`
    /// part avec lui (voir `Partiel`), il compte pour terminé et le suivant
    /// démarre. Le `.part` est retiré après le démarrage du suivant.
    async fn abandonner_en_cours(&mut self, raison: &str) -> Vec<FileContentsRequest> {
        let Some(e) = self.en_cours.take() else {
            return Vec::new();
        };
        self.erreurs.push(format!(
            "{} : {raison}",
            chemin_relatif(&self.fichiers[e.index])
        ));
        self.termines += 1;
        self.demarrer().await
    }

    /// Promeut le fichier en cours (`.part` → cible), le compte terminé, et
    /// démarre le suivant. Un échec de vidage ou de renommage retire le `.part`
    /// et devient une erreur du bilan.
    async fn promouvoir_et_suivre(&mut self) -> Vec<FileContentsRequest> {
        let Some(mut e) = self.en_cours.take() else {
            return self.demarrer().await;
        };
        let fin = async {
            e.fichier.flush().await.context("vidage")?;
            // La date du bureau distant, comme une copie de l'Explorateur.
            let quand = self.fichiers[e.index]
                .last_write_time
                .and_then(depuis_filetime);
            let ecrit = e.fichier.into_std().await;
            if let Some(quand) = quand {
                let _ = ecrit.set_modified(quand);
            }
            drop(ecrit);
            let (partiel, cible) = (e.partiel.chemin.clone(), e.cible.clone());
            sur_racine(&self.racine, move |r| promouvoir(r, &partiel, &cible))
                .await
                .and_then(|r| r)
                .with_context(|| format!("promotion vers {}", e.cible.display()))
        }
        .await;
        match fin {
            Ok(_) => {
                e.partiel.promu();
                // Gardé, mais dit : le distant a servi moins qu'il n'annonçait.
                if e.recu < e.annonce {
                    self.erreurs.push(format!(
                        "{} : incomplet, {} octets reçus sur {}",
                        chemin_relatif(&self.fichiers[e.index]),
                        e.recu,
                        e.annonce
                    ));
                }
            }
            // Le `.part` part avec `e.partiel` (voir `Partiel`).
            Err(err) => self.erreurs.push(format!(
                "{} : {err:#}",
                chemin_relatif(&self.fichiers[e.index])
            )),
        }
        self.termines += 1;
        self.demarrer().await
    }
}

/// Les requêtes d'une réception, encodées par `encoder` pour le canal. Une
/// requête que le canal refuse (`None`) compte son fichier en échec, au lieu
/// d'attendre une réponse qui ne viendra jamais ; les requêtes qui suivent
/// alors (le fichier suivant) passent par le même chemin.
///
/// La bibliothèque peut refuser une requête (« clipboard channel is not in
/// Ready state ») : perdue en silence, elle laisserait un `streamId` jamais
/// servi, une réception sans fin et un `.part` sur le disque.
pub(crate) async fn preparer_requetes<M>(
    r: &mut Reception,
    reqs: Vec<FileContentsRequest>,
    mut encoder: impl FnMut(FileContentsRequest) -> Option<M>,
) -> Vec<M> {
    let mut file: std::collections::VecDeque<FileContentsRequest> = reqs.into();
    let mut messages = Vec::new();
    while let Some(req) = file.pop_front() {
        // Les autres requêtes d'un fichier déjà compté en échec ne partent pas.
        if !r.suit(req.stream_id) {
            continue;
        }
        let flux = req.stream_id;
        match encoder(req) {
            Some(m) => messages.push(m),
            None => file.extend(r.recevoir(flux, None).await),
        }
    }
    messages
}

/// Espace libre que la réception d'un fichier de taille inconnue doit laisser
/// au volume : l'accord a été donné sans taille, il ne vaut pas pour le
/// remplir.
const RESERVE_TAILLE_APPRISE: u64 = 1 << 30;

/// Le total des tailles annoncées, saturé : deux descripteurs à 2^63 feraient
/// paniquer un binaire debug, ou boucler le total en publication.
pub(crate) fn octets_annonces(liste: &[FileDescriptor]) -> u64 {
    liste
        .iter()
        .filter_map(|d| d.file_size)
        .fold(0u64, u64::saturating_add)
}

/// Les options d'ouverture d'un fichier reçu : neuf (jamais un fichier déjà
/// là) et, sous Unix, en 0600 plutôt qu'avec les droits du masque, lisibles
/// par tous les comptes du poste.
fn ouvrir_neuf_prive() -> cap_std::fs::OpenOptions {
    let mut o = cap_std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    o
}

/// Crée le dossier `chemin` (sans ses parents) sous `racine`, en 0700 sous
/// Unix, pour la même raison que [`ouvrir_neuf_prive`].
fn creer_dossier_prive(racine: &Dir, chemin: &Path) -> std::io::Result<()> {
    #[cfg_attr(
        not(unix),
        expect(unused_mut, reason = "le mode ne se pose que sous Unix")
    )]
    let mut b = cap_std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use cap_std::fs::DirBuilderExt as _;
        b.mode(0o700);
    }
    racine.create_dir_with(chemin, &b)
}

/// Crée un fichier vide à `cible` (relatif à `racine`), ou sous un nom dérivé
/// si la place est prise entre-temps : jamais de troncature. Rend le chemin
/// retenu. `File::create` tronquerait une cible apparue entre le choix du nom
/// et la création.
fn creer_vide(racine: &Dir, cible: &Path) -> Result<PathBuf> {
    let mut chemin = cible.to_path_buf();
    for _ in 0..16 {
        match racine.open_with(&chemin, &ouvrir_neuf_prive()) {
            Ok(_) => return Ok(chemin),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                chemin = sans_collision(racine, cible);
            }
            Err(e) => return Err(e).with_context(|| format!("création de {}", chemin.display())),
        }
    }
    anyhow::bail!("création de {} : le nom reste pris", cible.display())
}

/// Promeut le fichier de travail `partiel` en `cible` (tous deux relatifs à
/// `racine`) sans jamais remplacer un fichier existant. Rend le nom retenu,
/// dérivé (« (2) »…) si `cible` est apparue pendant le transfert.
///
/// `rename(2)` écraserait une cible apparue pendant le transfert ; un lien
/// physique, lui, échoue si le nom est pris, et on retire ensuite le nom de
/// travail. Sans liens physiques (FAT, exFAT, certains partages SMB), repli
/// sur le renommage après un dernier test du nom.
fn promouvoir(racine: &Dir, partiel: &Path, cible: &Path) -> std::io::Result<PathBuf> {
    let mut chemin = cible.to_path_buf();
    for _ in 0..16 {
        match racine.hard_link(partiel, racine, &chemin) {
            Ok(()) => {
                racine.remove_file(partiel)?;
                return Ok(chemin);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                chemin = sans_collision(racine, cible);
            }
            Err(_) if occupe(racine, &chemin) => chemin = sans_collision(racine, cible),
            Err(_) => {
                racine.rename(partiel, racine, &chemin)?;
                return Ok(chemin);
            }
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("{} : le nom reste pris", cible.display()),
    ))
}

/// Le fichier de travail (`.part`) d'une réception : retiré du disque s'il
/// n'a pas été promu, quelle que soit la façon dont la réception s'arrête.
/// `chemin` est relatif à `racine`, comme toute écriture de la réception.
/// Couvre aussi une session coupée en plein transfert.
///
/// Une sortie par `std::process::exit` (fin de l'entrée standard : le parent
/// a disparu ou ferme l'onglet) ne joue aucun destructeur : chaque fichier de
/// travail vivant est donc aussi inscrit dans [`PARTIELS`], que
/// [`retirer_les_partiels`] vide avant de sortir.
struct Partiel {
    racine: Arc<Dir>,
    chemin: PathBuf,
    a_retirer: bool,
    numero: u64,
}

/// Les fichiers temporaires vivants du processus : numéro, dossier, chemin.
static PARTIELS: std::sync::Mutex<Vec<(u64, Arc<Dir>, PathBuf)>> =
    std::sync::Mutex::new(Vec::new());
static PROCHAIN_PARTIEL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Retire du disque tous les fichiers temporaires encore vivants. Appelé juste
/// avant une sortie du processus, qui ne jouerait pas leurs destructeurs.
pub fn retirer_les_partiels() {
    retirer_partiels_si(|_| true);
}

/// [`retirer_les_partiels`], restreint aux chemins que `choisir` retient.
fn retirer_partiels_si(choisir: impl Fn(&Path) -> bool) {
    let Ok(mut vivants) = PARTIELS.lock() else {
        return;
    };
    vivants.retain(|(_, racine, chemin)| {
        if choisir(chemin) {
            let _ = racine.remove_file(chemin);
            false
        } else {
            true
        }
    });
}

impl Partiel {
    fn nouveau(racine: Arc<Dir>, chemin: PathBuf) -> Self {
        let numero = PROCHAIN_PARTIEL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut vivants) = PARTIELS.lock() {
            vivants.push((numero, racine.clone(), chemin.clone()));
        }
        Self {
            racine,
            chemin,
            a_retirer: true,
            numero,
        }
    }

    /// Le nom de travail a été promu : il ne nous appartient plus.
    fn promu(mut self) {
        self.a_retirer = false;
    }
}

impl Drop for Partiel {
    fn drop(&mut self) {
        if let Ok(mut vivants) = PARTIELS.lock() {
            vivants.retain(|(n, _, _)| *n != self.numero);
        }
        if self.a_retirer {
            let _ = self.racine.remove_file(&self.chemin);
        }
    }
}

/// Les chemins que l'utilisateur a désignés, annoncés par le parent Tauri sur
/// l'entrée standard (`AUTORISE <chemin>`, une ligne par chemin) : seuls ceux-là
/// peuvent être offerts au distant.
///
/// Tout script de la webview atteint le WebSocket avec le jeton et pourrait
/// désigner `~/.ssh/id_ed25519`. Le parent, qui voit la boîte de sélection et
/// le dépôt sur la fenêtre, annonce ; une offre ne porte que de l'annoncé.
#[derive(Debug, Default)]
pub struct Designations {
    inner: std::sync::Mutex<Vec<PathBuf>>,
}

impl Designations {
    /// Constructible en `static` : pas de table de hachage, dont la
    /// construction n'est pas constante ; la liste reste courte.
    pub const fn new() -> Self {
        Self {
            inner: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// Retient un chemin désigné par l'utilisateur.
    pub fn designer(&self, chemin: PathBuf) {
        let mut g = self.inner.verrou();
        if !g.contains(&chemin) {
            g.push(chemin);
        }
    }

    /// Ce chemin a-t-il été désigné tel quel ?
    pub fn est_designe(&self, chemin: &Path) -> bool {
        self.inner.verrou().iter().any(|c| c == chemin)
    }
}

/// Les désignations de ce processus, alimentées par la lecture de stdin.
pub static DESIGNATIONS: Designations = Designations::new();

/// Une ligne de stdin est-elle une désignation ? Le mot de passe occupe la
/// première ligne et est consommé avant ; tout le reste suit ce format.
#[must_use]
pub fn designation_depuis_ligne(ligne: &str) -> Option<PathBuf> {
    let chemin = ligne
        .trim_end_matches(['\n', '\r'])
        .strip_prefix("AUTORISE ")?;
    (!chemin.is_empty()).then(|| PathBuf::from(chemin))
}

/// Un fichier offert au distant : son chemin sur le poste et ce qu'on en dit.
#[derive(Debug, Clone)]
pub(crate) struct Offre {
    pub(crate) fichiers: Vec<(PathBuf, FileDescriptor)>,
    /// Éléments que le presse-papiers distant ne sait pas porter (voir
    /// [`offrable`]).
    pub(crate) ecartes: usize,
    /// Liens et fichiers spéciaux d'un dossier, laissés sur le poste.
    pub(crate) liens: usize,
}

/// Heure de modification en FILETIME (centaines de nanosecondes depuis 1601),
/// ou `None` hors de ce que FILETIME représente (au-delà de l'an 60 000
/// environ) : la date est alors omise du descripteur.
fn filetime(m: &std::fs::Metadata) -> Option<u64> {
    let d = m
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    d.as_secs()
        .checked_add(11_644_473_600)?
        .checked_mul(10_000_000)?
        .checked_add(u64::from(d.subsec_nanos() / 100))
}

/// L'inverse de [`filetime`] : `None` pour une date absente (0) ou d'avant 1970.
pub(crate) fn depuis_filetime(t: u64) -> Option<std::time::SystemTime> {
    let depuis_1970 = t.checked_sub(116_444_736_000_000_000)?;
    let duree = std::time::Duration::from_nanos(depuis_1970.checked_mul(100)?);
    std::time::UNIX_EPOCH.checked_add(duree)
}

/// Ajoute un élément à une offre en construction, sauf au-delà de
/// `FICHIERS_MAX`.
///
/// La garde est juste avant chaque ajout, racines comprises : les liens et
/// fichiers spéciaux jamais offerts ne comptent pas, et le verdict ne dépend
/// pas de l'ordre du répertoire.
fn pousser(offre: &mut Offre, element: (PathBuf, FileDescriptor)) -> Result<()> {
    anyhow::ensure!(
        offre.fichiers.len() + offre.ecartes < FICHIERS_MAX,
        "plus de {FICHIERS_MAX} fichiers : trop pour un presse-papiers"
    );
    if offrable(&element.1) {
        offre.fichiers.push(element);
    } else {
        offre.ecartes += 1;
    }
    Ok(())
}

/// La liste de fichiers (MS-RDPECLIP 2.2.5.2.3.1) porte-t-elle ce nom ?
///
/// `initiate_file_copy` écarte sans le dire un nom de plus de 259 caractères ou
/// absolu, et le distant demande ensuite les fichiers par leur rang dans la
/// liste raccourcie : tous les suivants recevraient le contenu d'un voisin. On
/// écarte donc d'avance. La mesure est en unités UTF-16, celles du champ : un
/// nom plus court en caractères mais pas en unités ferait échouer l'encodage de
/// la liste, et tomber la session.
fn offrable(d: &FileDescriptor) -> bool {
    const NOM_MAX: usize = 259;
    let chemin = d.relative_path.as_deref().filter(|p| !p.is_empty());
    let unites = |s: &str| s.encode_utf16().count();
    let tete = chemin.unwrap_or(&d.name);
    let absolu = tete.starts_with(['\\', '/']) || tete.as_bytes().get(1) == Some(&b':');
    !d.name.is_empty()
        && !absolu
        && chemin.map_or(0, |p| unites(p) + 1) + unites(&d.name) <= NOM_MAX
}

/// Ce qu'on accorde à une désignation encore en route. Le parent l'écrit sur
/// stdin juste avant que le front n'envoie l'offre par le WebSocket, par des
/// fils que rien n'ordonne. Deux secondes : la ligne est déjà dans le tube ; un
/// script hostile qui invente un chemin attend ce délai pour rien.
const DELAI_DESIGNATION: std::time::Duration = std::time::Duration::from_secs(2);

/// Parcourt les chemins donnés (fichiers ou dossiers, récursivement) et
/// construit l'offre : chemins relatifs à la racine choisie, `\` comme
/// séparateur, taille et date pour les fichiers, attribut dossier pour les
/// dossiers. Les liens symboliques ne sont pas suivis : une offre ne doit
/// pas sortir de ce que l'utilisateur a désigné.
pub(crate) async fn preparer_offre(chemins: &[PathBuf], designes: &Designations) -> Result<Offre> {
    // La liste des racines vient du WebSocket. Bornée d'emblée,
    // avant la vérification des désignations, qui compare chaque racine à
    // chaque désignation.
    anyhow::ensure!(
        chemins.len() <= FICHIERS_MAX,
        "plus de {FICHIERS_MAX} fichiers : trop pour un presse-papiers"
    );
    // Avant toute lecture : un seul chemin non désigné fait refuser l'offre
    // entière, sans rien parcourir. Un script hostile n'apprend même pas si le
    // chemin existe. Une désignation en route est attendue un court instant.
    let debut = std::time::Instant::now();
    while let Some(racine) = chemins.iter().find(|r| !designes.est_designe(r)) {
        anyhow::ensure!(
            debut.elapsed() < DELAI_DESIGNATION,
            "{} n'a pas été désigné par l'utilisateur (boîte de sélection ou dépôt sur la fenêtre) : offre refusée",
            racine.display()
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let mut offre = Offre {
        fichiers: Vec::new(),
        ecartes: 0,
        liens: 0,
    };
    for racine in chemins {
        let nom = racine
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .with_context(|| format!("chemin sans nom : {}", racine.display()))?;
        let m = tokio::fs::symlink_metadata(racine)
            .await
            .with_context(|| format!("lecture de {}", racine.display()))?;
        if m.is_dir() {
            pousser(
                &mut offre,
                (
                    racine.clone(),
                    FileDescriptor::new(nom.clone())
                        .with_attributes(ClipboardFileAttributes::DIRECTORY),
                ),
            )?;
            let mut pile = vec![(racine.clone(), nom)];
            while let Some((dossier, rel)) = pile.pop() {
                let mut entrees = tokio::fs::read_dir(&dossier)
                    .await
                    .with_context(|| format!("lecture de {}", dossier.display()))?;
                while let Some(e) = entrees.next_entry().await? {
                    let m = e.metadata().await?;
                    let nom = e.file_name().to_string_lossy().into_owned();
                    if m.is_dir() {
                        let rel_enfant = format!("{rel}\\{nom}");
                        pousser(
                            &mut offre,
                            (
                                e.path(),
                                FileDescriptor::new(nom)
                                    .with_relative_path(rel.clone())
                                    .with_attributes(ClipboardFileAttributes::DIRECTORY),
                            ),
                        )?;
                        pile.push((e.path(), rel_enfant));
                    } else if m.is_file() {
                        let mut d = FileDescriptor::new(nom)
                            .with_relative_path(rel.clone())
                            .with_file_size(m.len())
                            .with_attributes(ClipboardFileAttributes::NORMAL);
                        if let Some(t) = filetime(&m) {
                            d = d.with_last_write_time(t);
                        }
                        pousser(&mut offre, (e.path(), d))?;
                    } else {
                        // Ne se suivent pas : ils mèneraient hors du dossier
                        // désigné. Le bilan les compte.
                        offre.liens += 1;
                    }
                }
            }
        } else if m.is_file() {
            let mut d = FileDescriptor::new(nom)
                .with_file_size(m.len())
                .with_attributes(ClipboardFileAttributes::NORMAL);
            if let Some(t) = filetime(&m) {
                d = d.with_last_write_time(t);
            }
            pousser(&mut offre, (racine.clone(), d))?;
        } else {
            anyhow::bail!("{} n'est ni un fichier ni un dossier", racine.display());
        }
    }
    anyhow::ensure!(
        offre.ecartes == 0 || !offre.fichiers.is_empty(),
        "nom trop long pour le presse-papiers distant (259 caractères au plus, dossiers compris)"
    );
    anyhow::ensure!(!offre.fichiers.is_empty(), "aucun fichier à offrir");
    Ok(offre)
}

impl Offre {
    pub(crate) fn descripteurs(&self) -> Vec<FileDescriptor> {
        self.fichiers.iter().map(|(_, d)| d.clone()).collect()
    }

    /// Le total des tailles offertes, saturé comme `octets_annonces` : `sum()`
    /// paniquerait en debug sur un débordement.
    pub(crate) fn taille_totale(&self) -> u64 {
        self.fichiers
            .iter()
            .filter_map(|(_, d)| d.file_size)
            .fold(0u64, u64::saturating_add)
    }

    /// Sert une requête du distant : la taille, ou une plage d'octets.
    pub(crate) async fn servir(&self, req: &FileContentsRequest) -> FileContentsResponse<'static> {
        let erreur = FileContentsResponse::new_error(req.stream_id);
        let Some((chemin, d)) = usize::try_from(req.index)
            .ok()
            .and_then(|i| self.fichiers.get(i))
        else {
            return erreur;
        };
        if est_dossier(d) {
            return erreur;
        }
        if req.flags.contains(FileContentsFlags::SIZE) {
            return match tokio::fs::metadata(chemin).await {
                Ok(m) => FileContentsResponse::new_size_response(req.stream_id, m.len()),
                Err(_) => erreur,
            };
        }
        let longueur = req.requested_size.min(SERVI_MAX) as usize;
        let lu = async {
            let mut f = tokio::fs::File::open(chemin).await?;
            f.seek(std::io::SeekFrom::Start(req.position)).await?;
            let mut tampon = vec![0u8; longueur];
            let mut total = 0;
            while total < longueur {
                let n = f.read(&mut tampon[total..]).await?;
                if n == 0 {
                    break;
                }
                total += n;
            }
            tampon.truncate(total);
            std::io::Result::Ok(tampon)
        }
        .await;
        match lu {
            Ok(donnees) => FileContentsResponse::new_data_response(req.stream_id, donnees),
            Err(_) => erreur,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        annonce, chemin_local, designation_depuis_ligne, preparer_offre, Designations, Reception,
        MORCEAU,
    };
    // Les épreuves de liens symboliques ne se jouent que sous Unix.
    #[cfg(unix)]
    use super::{creer_dossier_prive, creer_vide, ouvrir_racine, ouvrir_travail, promouvoir};
    use ironrdp::cliprdr::pdu::{
        ClipboardFileAttributes, FileContentsFlags, FileContentsRequest, FileDescriptor,
    };
    #[cfg(unix)]
    use std::path::Path;
    use std::path::PathBuf;

    /// Des désignations qui couvrent les chemins donnés : le cas courant des
    /// tests, où c'est l'offre elle-même qui est à l'épreuve.
    fn designe_tout(chemins: &[PathBuf]) -> Designations {
        let d = Designations::default();
        for c in chemins {
            d.designer(c.clone());
        }
        d
    }

    /// Le protocole d'accord du parent. Un
    /// accord sans lot, au lot illisible, au dossier relatif ou vide est
    /// refusé (et journalisé par l'appelant) ; une ligne `AUTORISE` n'en est
    /// pas un, et un accord n'est pas une désignation d'offre.
    #[test]
    fn un_accord_du_parent_porte_un_lot_et_un_dossier_absolu() {
        use super::accord_depuis_ligne;
        // Absolu sur chaque système : `/home/a` ne l'est pas sous Windows.
        let absolu = std::env::temp_dir().join("Avash").join("hôte-1");
        let e = "ab".repeat(32);
        assert_eq!(
            accord_depuis_ligne(&format!("ACCORD 3 {e} {}\n", absolu.display())),
            Some(Ok(super::Accord {
                lot: 3,
                empreinte: e.clone(),
                dossier: absolu.clone()
            }))
        );
        for mauvais in [
            "ACCORD ".to_owned(),
            "ACCORD 3".to_owned(),
            format!("ACCORD 3 {}", absolu.display()),
            format!("ACCORD x {e} {}", absolu.display()),
            format!("ACCORD 3 {e} relatif/x"),
            format!("ACCORD -1 {e} {}", absolu.display()),
            format!("ACCORD 3 zz{} {}", &e[2..], absolu.display()),
            format!("ACCORD 3 {} {}", &e[1..], absolu.display()),
        ] {
            let mauvais = mauvais.as_str();
            assert!(
                matches!(accord_depuis_ligne(mauvais), Some(Err(_))),
                "{mauvais:?} accepté"
            );
        }
        assert_eq!(accord_depuis_ligne("AUTORISE /home/a"), None);
        assert_eq!(
            designation_depuis_ligne(&format!("ACCORD 3 {}", absolu.display())),
            None
        );
    }

    /// Le protocole d'annonce du parent : préfixe, chemin, fin de ligne.
    #[test]
    fn une_designation_se_lit_sur_une_ligne_prefixee() {
        assert_eq!(
            designation_depuis_ligne("AUTORISE /home/a/rapport.pdf\n"),
            Some(PathBuf::from("/home/a/rapport.pdf"))
        );
        assert_eq!(designation_depuis_ligne("AUTORISE \n"), None);
        assert_eq!(designation_depuis_ligne("/home/a/rapport.pdf\n"), None);
        assert_eq!(designation_depuis_ligne("autorise /x\n"), None);
    }

    fn temp(nom: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("avash-fichiers-{}-{nom}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        crate::fichiers::dossier_de_test(&p);
        p
    }

    /// Un « distant » en mémoire : sert les plages demandées depuis des octets
    /// connus, dans l'ordre inverse pour éprouver l'écriture à la position.
    async fn jouer(r: &mut Reception, contenus: &[Vec<u8>]) {
        let mut reqs = r.demarrer().await;
        while !reqs.is_empty() {
            reqs.reverse();
            let mut suivantes = Vec::new();
            for req in reqs {
                let c = &contenus[usize::try_from(req.index).unwrap()];
                let debut = usize::try_from(req.position).unwrap().min(c.len());
                let fin = (debut + req.requested_size as usize).min(c.len());
                suivantes.extend(r.recevoir(req.stream_id, Some(&c[debut..fin])).await);
            }
            reqs = suivantes;
        }
    }

    fn fichier(nom: &str, taille: u64) -> FileDescriptor {
        FileDescriptor::new(nom)
            .with_file_size(taille)
            .with_attributes(ClipboardFileAttributes::NORMAL)
    }

    #[tokio::test]
    async fn un_fichier_de_plusieurs_morceaux_arrive_entier_meme_dans_le_desordre() {
        let d = temp("morceaux");
        let taille = u64::from(MORCEAU) * 2 + 12_345;
        let contenu: Vec<u8> = (0..taille).map(|i| (i % 251) as u8).collect();
        let mut r = Reception::nouvelle(d.clone(), vec![fichier("gros.bin", taille)], Some(7), 1);
        jouer(&mut r, std::slice::from_ref(&contenu)).await;
        assert!(r.terminee());
        assert!(r.erreurs().is_empty(), "{:?}", r.erreurs());
        assert_eq!(std::fs::read(d.join("gros.bin")).unwrap(), contenu);
        assert!(
            !d.join("gros.bin.part").exists(),
            "le .part doit être promu"
        );
        let p = r.progression();
        assert_eq!(
            (p.fait, p.total, p.termines, p.nombre),
            (taille, taille, 1, 1)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Les requêtes portent le verrou du presse-papiers et des flux distincts,
    /// et ne dépassent jamais la fin du fichier.
    #[tokio::test]
    async fn les_requetes_sont_bornees_et_portent_le_verrou() {
        let d = temp("requetes");
        let taille = u64::from(MORCEAU) + 1;
        let mut r = Reception::nouvelle(d.clone(), vec![fichier("f", taille)], Some(42), 100);
        let reqs = r.demarrer().await;
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].requested_size, MORCEAU);
        assert_eq!(
            (reqs[1].position, reqs[1].requested_size),
            (u64::from(MORCEAU), 1)
        );
        assert!(reqs
            .iter()
            .all(|q| q.data_id == Some(42) && q.flags == FileContentsFlags::RANGE));
        assert_ne!(reqs[0].stream_id, reqs[1].stream_id);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un dossier annoncé est créé, ses fichiers vont dedans, et un nom déjà
    /// pris reçoit un suffixe plutôt que d'écraser.
    #[tokio::test]
    async fn les_dossiers_sont_recrees_et_rien_n_est_ecrase() {
        let d = temp("dossiers");
        std::fs::write(d.join("a.txt"), b"ancien").unwrap();
        let fichiers = vec![
            FileDescriptor::new("sous").with_attributes(ClipboardFileAttributes::DIRECTORY),
            fichier("b.txt", 3).with_relative_path("sous"),
            fichier("a.txt", 5),
            fichier("vide", 0),
        ];
        let mut r = Reception::nouvelle(d.clone(), fichiers, None, 1);
        jouer(
            &mut r,
            &[vec![], b"bcd".to_vec(), b"neuf!".to_vec(), vec![]],
        )
        .await;
        assert!(r.terminee() && r.erreurs().is_empty(), "{:?}", r.erreurs());
        assert_eq!(std::fs::read(d.join("sous").join("b.txt")).unwrap(), b"bcd");
        assert_eq!(std::fs::read(d.join("a.txt")).unwrap(), b"ancien");
        assert_eq!(std::fs::read(d.join("a (2).txt")).unwrap(), b"neuf!");
        assert_eq!(std::fs::metadata(d.join("vide")).unwrap().len(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un « .part » préexistant du poste n'est ni tronqué ni promu quand le
    /// serveur copie un fichier de même nom (un navigateur écrit son
    /// téléchargement en cours sous « <nom>.part ») : la réception se replie
    /// sur un nom de travail dérivé.
    #[tokio::test]
    async fn un_part_preexistant_n_est_ni_tronque_ni_promu() {
        let d = temp("part-preexistant");
        // Téléchargement du navigateur en cours : « installateur.iso.part » plein,
        // « installateur.iso » pas encore là.
        std::fs::write(
            d.join("installateur.iso.part"),
            b"telechargement firefox en cours",
        )
        .unwrap();
        let mut r = Reception::nouvelle(d.clone(), vec![fichier("installateur.iso", 4)], None, 1);
        jouer(&mut r, &[b"avsh".to_vec()]).await;
        assert!(r.terminee() && r.erreurs().is_empty(), "{:?}", r.erreurs());
        // Le .part du navigateur est intact (ni tronqué, ni renommé/promu).
        assert_eq!(
            std::fs::read(d.join("installateur.iso.part")).unwrap(),
            b"telechargement firefox en cours"
        );
        // Le fichier reçu a bien atterri sous le nom cible (aucune collision
        // sur la cible finale, seul le « .part » était pris).
        assert_eq!(std::fs::read(d.join("installateur.iso")).unwrap(), b"avsh");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un refus du distant sur un fichier ne perd pas les autres, et ne laisse
    /// pas de `.part`.
    #[tokio::test]
    async fn un_refus_saute_le_fichier_et_continue() {
        let d = temp("refus");
        let mut r = Reception::nouvelle(d.clone(), vec![fichier("x", 4), fichier("y", 2)], None, 1);
        let reqs = r.demarrer().await;
        let mut suite = r.recevoir(reqs[0].stream_id, None).await;
        assert_eq!(suite.len(), 1, "le fichier suivant démarre");
        let q = suite.remove(0);
        let fin = r.recevoir(q.stream_id, Some(b"ok")).await;
        assert!(fin.is_empty() && r.terminee());
        assert_eq!(r.erreurs().len(), 1);
        assert!(!d.join("x").exists() && !d.join("x.part").exists());
        assert_eq!(std::fs::read(d.join("y")).unwrap(), b"ok");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un serveur qui rend moins que demandé termine le fichier là : pas
    /// d'attente sans fin sur des octets qui ne viendront pas.
    #[tokio::test]
    async fn une_reponse_courte_termine_le_fichier() {
        let d = temp("court");
        let mut r = Reception::nouvelle(d.clone(), vec![fichier("f", 10)], None, 1);
        let reqs = r.demarrer().await;
        let suite = r.recevoir(reqs[0].stream_id, Some(b"abc")).await;
        assert!(suite.is_empty() && r.terminee());
        assert_eq!(std::fs::read(d.join("f")).unwrap(), b"abc");
        assert_eq!(r.erreurs(), ["f : incomplet, 3 octets reçus sur 10"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// De même quand la taille n'est venue qu'après coup, par la réponse SIZE.
    #[tokio::test]
    async fn une_reponse_courte_se_dit_aussi_sans_taille_au_descripteur() {
        let d = temp("court-sans-taille");
        let mut r = Reception::nouvelle(d.clone(), vec![FileDescriptor::new("f")], None, 1);
        let taille = r.demarrer().await;
        let reqs = r
            .recevoir(taille[0].stream_id, Some(&10u64.to_le_bytes()))
            .await;
        r.recevoir(reqs[0].stream_id, Some(b"abc")).await;
        assert!(r.terminee());
        assert_eq!(r.erreurs(), ["f : incomplet, 3 octets reçus sur 10"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Le presse-papiers distant change pendant une réception qu'aucun verrou ne
    /// protège : le fichier en cours et les suivants s'arrêtent là, au bilan, au
    /// lieu de recevoir le contenu d'autres fichiers. Ce qui est fini reste.
    #[tokio::test]
    async fn une_reception_sans_verrou_s_arrete_quand_la_liste_change() {
        let d = temp("sans-verrou");
        let liste = vec![fichier("a", 3), fichier("b", 10), fichier("c", 10)];
        let mut r = Reception::nouvelle(d.clone(), liste, None, 1);
        assert!(r.sans_verrou());
        let reqs = r.demarrer().await;
        let suite = r.recevoir(reqs[0].stream_id, Some(b"abc")).await;
        assert!(!suite.is_empty() && !r.terminee());
        r.interrompre("la liste a changé");
        assert!(r.terminee());
        assert_eq!(
            r.erreurs(),
            ["b : la liste a changé", "c : la liste a changé"]
        );
        // Une réponse encore en route ne ranime rien.
        assert!(r
            .recevoir(suite[0].stream_id, Some(b"0123456789"))
            .await
            .is_empty());
        assert_eq!(std::fs::read(d.join("a")).unwrap(), b"abc");
        assert!(!d.join("b").exists() && !d.join("c").exists());
        let verrouillee = Reception::nouvelle(d.clone(), vec![fichier("z", 1)], Some(4), 1);
        assert!(!verrouillee.sans_verrou());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un chemin ordinaire reste sous le dossier de réception, `..` est ôté.
    /// Mais un composant piégé qui échapperait au dossier sous Windows
    /// (`PathBuf::push` d'un préfixe de disque remplace le chemin construit)
    /// est refusé : `d.name` « C:evil.exe » que `sanitize_file_path` laisse
    /// passer tel quel, un `relative_path` « a\\D:\\b » dont IronRDP ne retire
    /// pas la lettre de lecteur en milieu de chemin, un nom de périphérique
    /// réservé, un séparateur ou un octet nul glissés dans le nom.
    #[test]
    fn le_chemin_local_reste_sous_le_dossier() {
        let d = FileDescriptor::new("f.txt").with_relative_path("a\\..\\b");
        assert_eq!(chemin_local(&d), Some(PathBuf::from("a/b/f.txt")));
        let plat = FileDescriptor::new("seul");
        assert_eq!(chemin_local(&plat), Some(PathBuf::from("seul")));
        // Cas d'évasion : chacun doit être refusé (aucun chemin rendu).
        for d in [
            FileDescriptor::new("C:evil.exe"),
            FileDescriptor::new("f.txt").with_relative_path("a\\D:\\b"),
            FileDescriptor::new("f.txt").with_relative_path("C:"),
            FileDescriptor::new("a/b"),
            FileDescriptor::new("NUL"),
            FileDescriptor::new("lpt1.txt"),
        ] {
            assert_eq!(
                chemin_local(&d),
                None,
                "nom piégé accepté : {:?} / {:?}",
                d.relative_path,
                d.name
            );
        }
    }

    /// La réception écarte un fichier au nom piégé (préfixe de disque) sans
    /// écrire hors du dossier, et le signale dans `erreurs` : sous Windows, le
    /// `.part` de « C:evil.exe » serait créé hors du dossier annoncé.
    #[tokio::test]
    async fn un_nom_a_prefixe_de_disque_est_refuse_et_signale() {
        let d = temp("prefixe");
        let mut r = Reception::nouvelle(
            d.clone(),
            vec![fichier("C:evil.exe", 4), fichier("bon.txt", 2)],
            None,
            1,
        );
        let reqs = r.demarrer().await;
        // Le premier fichier est écarté ; c'est « bon.txt » qui démarre.
        assert_eq!(reqs.len(), 1);
        let fin = r.recevoir(reqs[0].stream_id, Some(b"ok")).await;
        assert!(fin.is_empty() && r.terminee());
        assert_eq!(r.erreurs().len(), 1);
        assert!(r.erreurs()[0].contains("refusé"), "{:?}", r.erreurs());
        assert!(!d.join("C:evil.exe.part").exists());
        assert_eq!(std::fs::read(d.join("bon.txt")).unwrap(), b"ok");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un nom qui porte un contrôle bidirectionnel Unicode ou un caractère
    /// invisible est refusé à l'écriture, et l'affichage rend ces caractères
    /// visibles au lieu de les laisser réordonner le texte. Les caractères
    /// légitimes (accents, liant d'emoji) passent. Le RIGHT-TO-LEFT OVERRIDE
    /// ferait lire « malwareexe.txt » pour « malware\u{202E}txt.exe ».
    #[test]
    fn un_nom_a_controle_bidirectionnel_est_refuse_et_neutralise_a_l_affichage() {
        for d in [
            FileDescriptor::new("malware\u{202E}txt.exe"),
            FileDescriptor::new("facture\u{2066}gpj.exe"),
            FileDescriptor::new("note\u{200F}txt.exe"),
            FileDescriptor::new("a\u{200B}b.txt"),
            FileDescriptor::new("a\u{FEFF}b.txt"),
            FileDescriptor::new("saut\nde ligne.txt"),
            // Le front est une webview : dans un nœud texte, « \n » est replié
            // en espace par le traitement des blancs, tandis que U+2028 et
            // U+2029 restent des sauts de ligne forcés. C'est donc eux, et non
            // « \n », qui coupent en deux le badge des fichiers en cours et la
            // notification d'erreurs.
            FileDescriptor::new("a\u{2028}b.txt"),
            FileDescriptor::new("a\u{2029}b.txt"),
            // Invisibles sans chasse.
            FileDescriptor::new("a\u{00AD}b.txt"),
            FileDescriptor::new("a\u{180E}b.txt"),
            FileDescriptor::new("a\u{115F}b.txt"),
            FileDescriptor::new("a\u{1160}b.txt"),
            FileDescriptor::new("a\u{3164}b.txt"),
            FileDescriptor::new("a\u{FFA0}b.txt"),
            FileDescriptor::new("a\u{2061}b.txt"),
            FileDescriptor::new("a\u{FFF9}b.txt"),
            FileDescriptor::new("f.txt").with_relative_path("dossier\u{202E}"),
        ] {
            assert_eq!(
                chemin_local(&d),
                None,
                "nom trompeur accepté : {:?} / {:?}",
                d.relative_path,
                d.name
            );
        }
        // Ce qui est légitime reste accepté : accents, liant d'emoji (U+200D,
        // ce qui soude une séquence emoji) et antiliant (U+200C, ce sur quoi
        // repose l'écriture persane, « می‌رود » sans lui devient un autre mot).
        for d in [
            FileDescriptor::new("é\u{300}tat des lieux.txt"),
            FileDescriptor::new("famille \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}.png"),
            FileDescriptor::new("می\u{200C}رود.txt"),
        ] {
            assert!(
                chemin_local(&d).is_some(),
                "nom légitime refusé : {:?}",
                d.name
            );
        }
        // L'affichage voit le nom avant toute acceptation : il ne doit plus
        // porter le caractère qui inverse la lecture.
        let a = annonce(&[fichier("malware\u{202E}txt.exe", 4)]);
        assert!(
            !a[0].chemin.contains('\u{202E}'),
            "le chemin annoncé garde le contrôle bidi : {:?}",
            a[0].chemin
        );
        assert!(a[0].chemin.contains('\u{FFFD}'), "{:?}", a[0].chemin);
    }

    /// La réception écarte le fichier au nom trompeur sans rien écrire, et le
    /// message d'erreur lui-même ne réordonne pas le bilan affiché.
    #[tokio::test]
    async fn un_nom_a_controle_bidirectionnel_n_est_pas_ecrit_sur_le_disque() {
        let d = temp("bidi");
        let piege = "malware\u{202E}txt.exe";
        // Le second piège coupe en deux le bilan affiché : dans la webview,
        // U+2028 est un saut de ligne forcé que le traitement des blancs ne
        // replie pas, contrairement à « \n ».
        let coupure = "bilan\u{2028}tronqué.txt";
        let mut r = Reception::nouvelle(
            d.clone(),
            vec![
                fichier(piege, 4),
                fichier(coupure, 4),
                fichier("bon.txt", 2),
            ],
            None,
            1,
        );
        let reqs = r.demarrer().await;
        // Les deux premiers fichiers sont écartés ; c'est « bon.txt » qui démarre.
        assert_eq!(reqs.len(), 1);
        let fin = r.recevoir(reqs[0].stream_id, Some(b"ok")).await;
        assert!(fin.is_empty() && r.terminee());
        assert_eq!(r.erreurs().len(), 2, "{:?}", r.erreurs());
        assert!(
            r.erreurs().iter().all(|e| e.contains("refusé")),
            "{:?}",
            r.erreurs()
        );
        assert!(
            !r.erreurs()
                .iter()
                .any(|e| e.contains('\u{202E}') || e.contains('\u{2028}')),
            "l'erreur affichée garde le caractère trompeur : {:?}",
            r.erreurs()
        );
        assert!(!d.join(piege).exists() && !d.join(format!("{piege}.part")).exists());
        assert!(!d.join(coupure).exists() && !d.join(format!("{coupure}.part")).exists());
        assert_eq!(std::fs::read(d.join("bon.txt")).unwrap(), b"ok");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un composant échangé contre un lien après le contrôle ([`creer_sous`])
    /// ne fait pas écrire au bout du lien. On joue l'état d'après l'échange en
    /// appelant les écritures sans le contrôle : par rapport au descripteur du
    /// dossier, elles échouent toutes et rien n'apparaît dehors.
    #[cfg(unix)]
    #[test]
    fn un_composant_echange_contre_un_lien_apres_le_controle_ne_fait_rien_ecrire_dehors() {
        let d = temp("echange");
        let dehors = temp("echange-dehors");
        std::os::unix::fs::symlink(&dehors, d.join("partage")).unwrap();
        std::fs::write(d.join("recu.part"), b"contenu").unwrap();
        let racine = ouvrir_racine(&d).unwrap();

        assert!(ouvrir_travail(&racine, Path::new("partage/f.part")).is_err());
        assert!(creer_vide(&racine, Path::new("partage/vide")).is_err());
        assert!(creer_dossier_prive(&racine, Path::new("partage/sous")).is_err());
        assert!(promouvoir(&racine, Path::new("recu.part"), Path::new("partage/recu")).is_err());
        // Ni chemin absolu ni remontée : le descripteur ne mène qu'au dossier.
        assert!(ouvrir_travail(&racine, &dehors.join("abs.part")).is_err());
        assert!(ouvrir_travail(&racine, Path::new("../echappe.part")).is_err());

        assert_eq!(
            std::fs::read_dir(&dehors).unwrap().count(),
            0,
            "une écriture a traversé le lien"
        );
        assert_eq!(std::fs::read(d.join("recu.part")).unwrap(), b"contenu");
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&dehors);
    }

    /// Le dossier du lot lui-même, remplacé par un lien après
    /// son ouverture, ne détourne rien. La réception écrit dans le dossier
    /// qu'elle a ouvert et contrôlé, où qu'on l'ait déplacé, pas dans ce que
    /// son ancien nom désigne maintenant.
    #[cfg(unix)]
    #[tokio::test]
    async fn le_dossier_du_lot_remplace_par_un_lien_apres_l_ouverture_ne_detourne_rien() {
        let parent = temp("remplace");
        let dehors = temp("remplace-dehors");
        let d = parent.join("lot");
        crate::fichiers::dossier_de_test(&d);
        let mut r = Reception::nouvelle(d.clone(), vec![fichier("f.txt", 3)], None, 1);
        // L'échange, après l'ouverture et avant la première écriture.
        let ecarte = parent.join("lot-ecarte");
        std::fs::rename(&d, &ecarte).unwrap();
        std::os::unix::fs::symlink(&dehors, &d).unwrap();

        jouer(&mut r, &[b"abc".to_vec()]).await;
        assert!(r.terminee());
        assert!(r.erreurs().is_empty(), "{:?}", r.erreurs());
        assert_eq!(std::fs::read(ecarte.join("f.txt")).unwrap(), b"abc");
        assert_eq!(
            std::fs::read_dir(&dehors).unwrap().count(),
            0,
            "la réception a suivi le lien posé à la place du dossier"
        );
        let _ = std::fs::remove_dir_all(&parent);
        let _ = std::fs::remove_dir_all(&dehors);
    }

    /// Un lien à la place du dossier du lot fait échouer
    /// l'ouverture (`O_NOFOLLOW`), au lieu de faire recevoir dans sa cible.
    #[cfg(unix)]
    #[test]
    fn un_lien_a_la_place_du_dossier_du_lot_n_est_pas_ouvert() {
        let parent = temp("lot-lien");
        let dehors = temp("lot-lien-dehors");
        std::os::unix::fs::symlink(&dehors, parent.join("lot")).unwrap();
        assert!(ouvrir_racine(&parent.join("lot")).is_err());
        let _ = std::fs::remove_dir_all(&parent);
        let _ = std::fs::remove_dir_all(&dehors);
    }

    /// Un sous-dossier du dossier de réception qui est en réalité un lien
    /// symbolique ne laisse pas le serveur distant écrire à l'autre bout du
    /// lien, et un nom de fichier déjà occupé par un lien pendouillant n'est
    /// pas suivi non plus. Un contrôle seulement lexical laisserait un
    /// `partage -> ~/.ssh` préexistant recevoir `authorized_keys`.
    #[cfg(unix)]
    #[tokio::test]
    async fn un_lien_du_dossier_de_reception_n_est_pas_suivi() {
        let d = temp("lien-reception");
        let dehors = temp("lien-reception-dehors");
        std::fs::write(dehors.join("authorized_keys"), b"cle de l utilisateur").unwrap();
        // Le piège du scénario : un sous-dossier qui est un lien vers ailleurs.
        std::os::unix::fs::symlink(&dehors, d.join("partage")).unwrap();
        // Second piège : un lien pendouillant portant le nom d'un fichier
        // annoncé : sa cible n'existe pas, `exists()` le dirait libre.
        std::os::unix::fs::symlink(dehors.join("neuf.txt"), d.join("neuf.txt")).unwrap();

        let fichiers = vec![
            fichier("authorized_keys", 4).with_relative_path("partage"),
            fichier("neuf.txt", 0),
            fichier("bon.txt", 2),
        ];
        let mut r = Reception::nouvelle(d.clone(), fichiers, None, 1);
        jouer(&mut r, &[b"pwn!".to_vec(), vec![], b"ok".to_vec()]).await;
        assert!(r.terminee());

        // Rien n'a traversé les liens : au bout, on retrouve exactement ce que
        // le poste y avait, et pas un fichier de plus (ni la cible reçue, ni un
        // nom dérivé « (2) », ni un fichier de travail « .part »).
        let mut restant: Vec<String> = std::fs::read_dir(&dehors)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        restant.sort();
        assert_eq!(
            restant,
            ["authorized_keys"],
            "le serveur a écrit hors du dossier de réception"
        );
        assert_eq!(
            std::fs::read(dehors.join("authorized_keys")).unwrap(),
            b"cle de l utilisateur"
        );
        assert_eq!(r.erreurs().len(), 1, "{:?}", r.erreurs());
        assert!(r.erreurs()[0].contains("lien"), "{:?}", r.erreurs());

        // Le lien pendouillant n'a pas été suivi : le lien est toujours là et
        // le fichier reçu a pris un nom dérivé, à l'intérieur du dossier.
        assert!(std::fs::symlink_metadata(d.join("neuf.txt"))
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(d.join("neuf (2).txt").exists());

        // Un fichier sain de la même offre passe quand même.
        assert_eq!(std::fs::read(d.join("bon.txt")).unwrap(), b"ok");
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&dehors);
    }

    /// Le dossier de réception manquant est créé, malgré la descente composant
    /// par composant qui remplace `create_dir_all`.
    #[tokio::test]
    async fn un_dossier_de_reception_absent_est_cree() {
        let d = temp("absent").join("sous").join("encore");
        assert!(!d.exists());
        let mut r = Reception::nouvelle(d.clone(), vec![fichier("f.txt", 2)], None, 1);
        jouer(&mut r, &[b"ok".to_vec()]).await;
        assert!(r.terminee() && r.erreurs().is_empty(), "{:?}", r.erreurs());
        assert_eq!(std::fs::read(d.join("f.txt")).unwrap(), b"ok");
        let _ = std::fs::remove_dir_all(d.parent().unwrap().parent().unwrap());
    }

    /// Les fichiers reçus naissent en 0600 et les sous-dossiers en 0700, comme
    /// le dossier du lot que crée le parent, et non avec les droits du masque.
    #[cfg(unix)]
    #[tokio::test]
    async fn un_fichier_recu_nait_prive() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = temp("prive");
        let mut r = Reception::nouvelle(
            d.clone(),
            vec![fichier("f.txt", 2).with_relative_path("sous".to_owned())],
            None,
            1,
        );
        jouer(&mut r, &[b"ok".to_vec()]).await;
        assert!(r.terminee() && r.erreurs().is_empty(), "{:?}", r.erreurs());
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&d.join("sous").join("f.txt")), 0o600);
        assert_eq!(mode(&d.join("sous")), 0o700);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un descripteur sans FD_FILESIZE (`file_size` à `None`) ne doit pas être
    /// confondu avec un fichier vide : le sidecar demande d'abord la taille par
    /// FILECONTENTS_SIZE (MS-RDPECLIP 2.2.5.2.3.1), puis reçoit le contenu
    /// entier, au lieu d'un fichier de 0 octet compté « réussi ».
    #[tokio::test]
    async fn un_descripteur_sans_taille_demande_filecontents_size() {
        let d = temp("sans-taille");
        let taille = u64::from(MORCEAU) + 42; // plus d'un morceau
        let contenu: Vec<u8> = (0..taille).map(|i| (i % 251) as u8).collect();
        // Descripteur SANS with_file_size : file_size vaut None (FD_FILESIZE
        // absent), comme un serveur qui ne renseigne pas la taille.
        let desc =
            FileDescriptor::new("mystere.bin").with_attributes(ClipboardFileAttributes::NORMAL);
        assert_eq!(
            desc.file_size, None,
            "le descripteur ne porte pas de taille"
        );
        let mut r = Reception::nouvelle(d.clone(), vec![desc], Some(3), 1);

        // Premier tour : une seule requête, et c'est une requête de TAILLE.
        let reqs = r.demarrer().await;
        assert_eq!(reqs.len(), 1, "une requête FILECONTENTS_SIZE d'abord");
        assert_eq!(reqs[0].flags, FileContentsFlags::SIZE);
        assert_eq!((reqs[0].requested_size, reqs[0].position), (8, 0));
        assert_eq!(reqs[0].data_id, Some(3));

        // On répond la taille (8 octets petit-boutien) : les requêtes de plage
        // suivent, et aucune n'est encore une requête de taille.
        let mut suite = r
            .recevoir(reqs[0].stream_id, Some(&taille.to_le_bytes()))
            .await;
        assert!(!suite.is_empty(), "les plages suivent la taille");
        assert!(suite.iter().all(|q| q.flags == FileContentsFlags::RANGE));
        while !suite.is_empty() {
            let mut prochaines = Vec::new();
            for req in suite {
                let debut = usize::try_from(req.position).unwrap().min(contenu.len());
                let fin = (debut + req.requested_size as usize).min(contenu.len());
                prochaines.extend(r.recevoir(req.stream_id, Some(&contenu[debut..fin])).await);
            }
            suite = prochaines;
        }
        assert!(r.terminee() && r.erreurs().is_empty(), "{:?}", r.erreurs());
        assert_eq!(std::fs::read(d.join("mystere.bin")).unwrap(), contenu);
        assert!(
            !d.join("mystere.bin.part").exists(),
            "le .part doit être promu"
        );
        // La progression connaît la vraie taille : elle n'affiche plus 0.
        let p = r.progression();
        assert_eq!(
            (p.fait, p.total, p.termines, p.nombre),
            (taille, taille, 1, 1)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// L'accord a été donné pour une taille inconnue : la taille apprise
    /// ensuite ne peut pas remplir le volume. Annoncer exactement l'espace
    /// libre est refusé avant toute plage ; il doit en rester une réserve.
    #[tokio::test]
    async fn une_taille_apprise_apres_l_accord_ne_peut_pas_remplir_le_volume() {
        let d = temp("taille-apprise");
        let desc =
            FileDescriptor::new("plein.bin").with_attributes(ClipboardFileAttributes::NORMAL);
        let mut r = Reception::nouvelle(d.clone(), vec![desc], Some(3), 1);
        let reqs = r.demarrer().await;
        assert_eq!(reqs[0].flags, FileContentsFlags::SIZE);
        let libres = crate::disque::octets_libres(&d);
        let suite = r
            .recevoir(reqs[0].stream_id, Some(&libres.to_le_bytes()))
            .await;
        assert!(suite.is_empty(), "aucune plage demandée");
        assert!(r.terminee() && r.erreurs().len() == 1, "{:?}", r.erreurs());
        assert!(!d.join("plein.bin").exists() && !d.join("plein.bin.part").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un serveur qui, taille demandée, refuse la réponse (aucune donnée) ne
    /// laisse pas croire à une réussite : le fichier devient une erreur du
    /// bilan, pas un fichier de 0 octet silencieux.
    #[tokio::test]
    async fn une_taille_refusee_devient_une_erreur() {
        let d = temp("taille-refusee");
        let desc =
            FileDescriptor::new("mystere.bin").with_attributes(ClipboardFileAttributes::NORMAL);
        let mut r = Reception::nouvelle(d.clone(), vec![desc], None, 1);
        let reqs = r.demarrer().await;
        assert_eq!(reqs[0].flags, FileContentsFlags::SIZE);
        // Le distant refuse : `None` (réponse d'erreur côté protocole).
        let suite = r.recevoir(reqs[0].stream_id, None).await;
        assert!(suite.is_empty() && r.terminee());
        assert_eq!(r.erreurs().len(), 1, "{:?}", r.erreurs());
        assert!(
            r.erreurs()[0].contains("taille inconnue"),
            "{:?}",
            r.erreurs()
        );
        assert!(!d.join("mystere.bin").exists() && !d.join("mystere.bin.part").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn l_annonce_dit_les_chemins_et_les_tailles() {
        let a = annonce(&[
            FileDescriptor::new("d").with_attributes(ClipboardFileAttributes::DIRECTORY),
            fichier("f", 9).with_relative_path("d\\e"),
        ]);
        assert_eq!(a[0].chemin, "d");
        assert!(a[0].dossier && a[0].taille == 0);
        assert_eq!(
            (a[1].chemin.as_str(), a[1].taille, a[1].dossier),
            ("d/e/f", 9, false)
        );
    }

    /// Sur une machine chargée, l'offre peut passer
    /// avant que la ligne `AUTORISE <chemin>` soit lue sur stdin. Une offre
    /// attend un court instant la désignation en route avant de refuser.
    #[tokio::test]
    async fn une_designation_en_route_n_est_pas_prise_pour_une_absence() {
        let d = temp("offre-en-route");
        crate::fichiers::dossier_de_test(&d);
        let choisi = d.join("doc.txt");
        std::fs::write(&choisi, b"doc").unwrap();
        let designes = std::sync::Arc::new(Designations::default());
        let tardif = designes.clone();
        let chemin = choisi.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            tardif.designer(chemin);
        });
        let debut = std::time::Instant::now();
        preparer_offre(std::slice::from_ref(&choisi), &designes)
            .await
            .expect("une désignation qui arrive 150 ms après l'offre doit être acceptée");
        assert!(
            debut.elapsed() < std::time::Duration::from_secs(2),
            "l'attente s'arrête dès que la désignation arrive"
        );
    }

    /// Un script de la webview pourrait désigner `~/.ssh/id_ed25519` par le
    /// WebSocket : une offre ne porte que des chemins annoncés sur stdin par
    /// le parent Tauri.
    #[tokio::test]
    async fn une_offre_ne_porte_que_des_chemins_designes_par_l_utilisateur() {
        let d = temp("offre-designee");
        crate::fichiers::dossier_de_test(&d);
        let choisi = d.join("doc.txt");
        let secret = d.join("id_ed25519");
        std::fs::write(&choisi, b"doc").unwrap();
        std::fs::write(&secret, b"secret").unwrap();
        let designes = Designations::default();
        assert!(
            preparer_offre(std::slice::from_ref(&choisi), &designes)
                .await
                .is_err(),
            "rien n'est offrable tant que rien n'a été désigné"
        );
        designes.designer(choisi.clone());
        preparer_offre(std::slice::from_ref(&choisi), &designes)
            .await
            .expect("un chemin désigné s'offre");
        let err = preparer_offre(&[choisi.clone(), secret.clone()], &designes)
            .await
            .expect_err("un chemin non désigné fait refuser l'offre entière");
        assert!(
            format!("{err:#}").contains("désigné"),
            "le refus dit pourquoi : {err:#}"
        );
    }
    /// Un fichier reçu garde la date du bureau distant ; sans date annoncée, il
    /// prend celle du moment.
    #[tokio::test]
    async fn un_fichier_recu_garde_sa_date() {
        let d = temp("date-recue");
        let quand = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        let date = fichier("date.txt", 2)
            .with_last_write_time((1_000_000_000 + 11_644_473_600) * 10_000_000);
        let mut r = Reception::nouvelle(d.clone(), vec![date, fichier("sans.txt", 2)], None, 1);
        jouer(&mut r, &[b"ok".to_vec(), b"ok".to_vec()]).await;
        assert!(r.terminee() && r.erreurs().is_empty(), "{:?}", r.erreurs());
        let lue = |n: &str| std::fs::metadata(d.join(n)).unwrap().modified().unwrap();
        assert_eq!(lue("date.txt"), quand);
        assert!(lue("sans.txt") > quand);
        assert_eq!(super::depuis_filetime(0), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Les liens d'un dossier offert restent sur le poste, et se comptent.
    #[cfg(unix)]
    #[tokio::test]
    async fn les_liens_d_un_dossier_offert_se_comptent() {
        let d = temp("offre-liens");
        let doc = d.join("doc");
        crate::fichiers::dossier_de_test(&doc);
        std::fs::write(doc.join("vrai.txt"), b"ok").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", doc.join("lien")).unwrap();
        let designes = Designations::new();
        designes.designer(doc.clone());
        let offre = preparer_offre(&[doc], &designes).await.unwrap();
        assert_eq!((offre.fichiers.len(), offre.liens), (2, 1));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Le canal écarte de la liste les noms de plus de 259 caractères, et le
    /// distant demande ensuite les fichiers par leur rang dans SA liste : l'offre
    /// les écarte d'avance, sans quoi chaque nom recevrait le contenu du voisin.
    #[tokio::test]
    async fn un_nom_trop_long_ne_decale_pas_les_fichiers_offerts() {
        let d = temp("offre-longue");
        let doc = d.join("doc");
        let long = doc.join("d".repeat(200)).join("e".repeat(100));
        crate::fichiers::dossier_de_test(&long);
        std::fs::write(long.join("perdu.txt"), b"perdu").unwrap();
        // 130 caractères, mais 260 unités UTF-16 : la liste ne s'encoderait pas.
        let _ = std::fs::write(doc.join("\u{1f600}".repeat(60)), b"court en octets");
        for i in 0..6 {
            std::fs::write(doc.join(format!("f{i}.txt")), format!("contenu {i}")).unwrap();
        }
        let offre = preparer_offre(
            std::slice::from_ref(&doc),
            &designe_tout(std::slice::from_ref(&doc)),
        )
        .await
        .unwrap();
        // `e…` et `perdu.txt` : le dossier trop long part avec ce qu'il contient.
        assert_eq!(offre.ecartes, 2);
        let descripteurs = offre.descripteurs();
        for (i, f) in descripteurs.iter().enumerate() {
            let nom = f
                .relative_path
                .as_ref()
                .map_or_else(|| f.name.clone(), |r| format!("{r}\\{}", f.name));
            assert!(nom.encode_utf16().count() <= 259, "{nom}");
            if let Some(n) = f
                .name
                .strip_prefix('f')
                .and_then(|n| n.strip_suffix(".txt"))
            {
                let rep = offre
                    .servir(&FileContentsRequest {
                        stream_id: 1,
                        index: i32::try_from(i).unwrap(),
                        flags: FileContentsFlags::RANGE,
                        position: 0,
                        requested_size: 100,
                        data_id: None,
                    })
                    .await;
                assert_eq!(rep.data(), format!("contenu {n}").as_bytes());
            }
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// L'offre parcourt les dossiers et sert les plages ; une plage au-delà
    /// du fichier rend ce qui reste, un index inconnu une erreur.
    #[tokio::test]
    async fn une_offre_parcourt_les_dossiers_et_sert_les_plages() {
        let d = temp("offre");
        crate::fichiers::dossier_de_test(&d.join("doc").join("sous"));
        std::fs::write(d.join("doc").join("a.txt"), b"hello").unwrap();
        std::fs::write(d.join("doc").join("sous").join("b.txt"), b"world!").unwrap();
        std::fs::write(d.join("seul.bin"), b"xyz").unwrap();
        let offre = preparer_offre(
            &[d.join("doc"), d.join("seul.bin")],
            &designe_tout(&[d.join("doc"), d.join("seul.bin")]),
        )
        .await
        .unwrap();
        let noms: Vec<String> = offre
            .descripteurs()
            .iter()
            .map(|f| match &f.relative_path {
                Some(r) => format!("{r}\\{}", f.name),
                None => f.name.clone(),
            })
            .collect();
        assert!(noms.contains(&"doc".to_owned()));
        assert!(noms.contains(&"doc\\a.txt".to_owned()));
        assert!(noms.contains(&"doc\\sous\\b.txt".to_owned()));
        assert!(noms.contains(&"seul.bin".to_owned()));
        assert_eq!(offre.taille_totale(), 5 + 6 + 3);
        let i = noms.iter().position(|n| n == "doc\\sous\\b.txt").unwrap();
        let req = |flags, position, requested_size| FileContentsRequest {
            stream_id: 9,
            index: i32::try_from(i).unwrap(),
            flags,
            position,
            requested_size,
            data_id: None,
        };
        let taille = offre.servir(&req(FileContentsFlags::SIZE, 0, 8)).await;
        assert_eq!(taille.data_as_size().unwrap(), 6);
        let plage = offre.servir(&req(FileContentsFlags::RANGE, 2, 100)).await;
        assert_eq!(plage.data(), b"rld!");
        let dossier = offre
            .servir(&FileContentsRequest {
                index: 0,
                ..req(FileContentsFlags::RANGE, 0, 1)
            })
            .await;
        assert!(dossier.is_error(), "un dossier n'a pas de contenu");
        let inconnu = offre
            .servir(&FileContentsRequest {
                index: 99,
                ..req(FileContentsFlags::RANGE, 0, 1)
            })
            .await;
        assert!(inconnu.is_error());
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod tests_bornes_reception {
    use super::{
        annoncer_lot, composant_sur, creer_vide, demande_de_reception, octets_annonces,
        preparer_offre, preparer_requetes, Accord, Accords, Designations, Reception, MORCEAU,
    };
    use ironrdp::cliprdr::pdu::{ClipboardFileAttributes, FileContentsFlags, FileDescriptor};
    use std::path::PathBuf;

    fn designe_tout(chemins: &[PathBuf]) -> Designations {
        let d = Designations::default();
        for c in chemins {
            d.designer(c.clone());
        }
        d
    }

    fn temp(nom: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("avash-bornes-{}-{nom}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        crate::fichiers::dossier_de_test(&p);
        p
    }

    fn fichier(nom: &str, taille: u64) -> FileDescriptor {
        FileDescriptor::new(nom)
            .with_file_size(taille)
            .with_attributes(ClipboardFileAttributes::NORMAL)
    }

    /// Une requête de contenu refusée par la bibliothèque (« clipboard channel
    /// is not in Ready state ») compte son fichier en échec, au lieu de laisser
    /// un `streamId` jamais servi et une réception sans fin.
    #[tokio::test]
    async fn une_requete_de_contenu_refusee_par_le_canal_termine_le_fichier_au_lieu_de_bloquer() {
        let d = temp("refus-canal");
        let mut r = Reception::nouvelle(d.clone(), vec![fichier("f", 10)], None, 1);
        let reqs = r.demarrer().await;
        assert!(!reqs.is_empty());
        let envoyes = preparer_requetes(&mut r, reqs, |_| None::<()>).await;
        assert!(envoyes.is_empty());
        assert!(
            r.terminee(),
            "la réception attend une réponse qui ne viendra pas"
        );
        assert_eq!(r.erreurs().len(), 1, "{:?}", r.erreurs());
        assert!(!d.join("f.part").exists() && !d.join("f").exists());
        // Contrôle : un canal qui accepte tout reçoit toutes les requêtes.
        let mut r = Reception::nouvelle(d.clone(), vec![fichier("g", 10)], None, 1);
        let reqs = r.demarrer().await;
        let n = reqs.len();
        assert_eq!(preparer_requetes(&mut r, reqs, Some).await.len(), n);
        assert!(!r.terminee());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Les tailles annoncées par le distant s'additionnent en saturant : deux
    /// descripteurs à 2^63 ne font pas paniquer un binaire debug.
    #[test]
    fn des_tailles_annoncees_gigantesques_ne_font_pas_deborder_le_total() {
        let enormes = vec![
            fichier("a", u64::MAX / 2 + 1),
            fichier("b", u64::MAX / 2 + 1),
        ];
        assert_eq!(octets_annonces(&enormes), u64::MAX);
        let d = temp("enormes");
        let r = Reception::nouvelle(d.clone(), enormes, None, 1);
        assert_eq!(r.progression().total, u64::MAX);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un script de la webview ne peut pas accepter à la place de
    /// l'utilisateur : le `[16]` est refusé sans un accord du parent (boîte
    /// native) pour ce lot précis, et l'accord ne sert qu'une fois. Épreuve par
    /// le gestionnaire effectif du message, corps hostile compris.
    #[tokio::test]
    async fn une_reception_sans_accord_natif_du_lot_est_refusee() {
        // Le dossier du lot sous un parent à nous, comme `Avash/<lot>`.
        let parent = temp("accord");
        let d = parent.join("lot");
        crate::fichiers::dossier_de_test(&d);
        let victime = temp("accord-victime");
        let accords = Accords::default();
        let distants = annoncer_lot(&accords, vec![fichier("a.txt", 3)], None);
        let accord = |dossier: PathBuf| Accord {
            lot: distants.lot,
            empreinte: distants.empreinte.clone(),
            dossier,
        };
        // Le corps nomme un autre dossier : il ne compte pas plus que
        // l'absence d'accord.
        let hostile = serde_json::json!({ "dossier": victime.to_string_lossy() }).to_string();
        assert!(
            demande_de_reception(hostile.as_bytes(), &distants, &accords, 1)
                .await
                .is_err(),
            "sans accord, la page seule a lancé la réception"
        );
        accords.accorder(Accord {
            lot: distants.lot + 1,
            ..accord(d.clone())
        });
        assert!(
            demande_de_reception(b"{}", &distants, &accords, 1)
                .await
                .is_err(),
            "l'accord d'un autre lot a servi"
        );
        accords.accorder(accord(d.clone()));
        let r = demande_de_reception(hostile.as_bytes(), &distants, &accords, 1)
            .await
            .expect("l'accord du lot vaut");
        assert_eq!(r.dossier(), d.as_path(), "le corps a détourné la réception");
        assert!(
            demande_de_reception(b"{}", &distants, &accords, 1)
                .await
                .is_err(),
            "l'accord a été rejoué"
        );
        // Un accord vers un lien, ou vers un dossier disparu, ne sert pas.
        #[cfg(unix)]
        {
            let lien = d.join("lien");
            std::os::unix::fs::symlink(&victime, &lien).unwrap();
            accords.accorder(accord(lien));
            assert!(demande_de_reception(b"{}", &distants, &accords, 1)
                .await
                .is_err());
        }
        accords.accorder(accord(d.join("disparu")));
        assert!(demande_de_reception(b"{}", &distants, &accords, 1)
            .await
            .is_err());
        let _ = std::fs::remove_dir_all(&parent);
        let _ = std::fs::remove_dir_all(&victime);
    }

    /// Un dossier de lot (ou son parent `Avash`) modifiable par d'autres
    /// comptes est refusé : dans un dossier partagé, un autre compte pourrait y
    /// substituer un lien après le contrôle.
    #[cfg(unix)]
    #[tokio::test]
    async fn un_dossier_de_lot_modifiable_par_d_autres_comptes_est_refuse() {
        use std::os::unix::fs::PermissionsExt as _;
        let racine = temp("lot-partage");
        let lot = racine.join("Avash").join("h-1");
        crate::fichiers::dossier_de_test(&lot);
        let accords = Accords::default();
        let distants = annoncer_lot(&accords, vec![fichier("a.txt", 3)], None);
        let accorder = || {
            accords.accorder(Accord {
                lot: distants.lot,
                empreinte: distants.empreinte.clone(),
                dossier: lot.clone(),
            });
        };
        let mode = |p: &std::path::Path, m: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        };
        mode(&lot, 0o777);
        accorder();
        assert!(
            demande_de_reception(b"{}", &distants, &accords, 1)
                .await
                .is_err(),
            "dossier de lot en 777 accepté"
        );
        mode(&lot, 0o700);
        mode(&racine.join("Avash"), 0o777);
        accorder();
        assert!(
            demande_de_reception(b"{}", &distants, &accords, 1)
                .await
                .is_err(),
            "parent Avash en 777 accepté"
        );
        mode(&racine.join("Avash"), 0o700);
        accorder();
        assert!(demande_de_reception(b"{}", &distants, &accords, 1)
            .await
            .is_ok());
        let _ = std::fs::remove_dir_all(&racine);
    }

    /// La ligne `FICHIERS <json>` est écrite ici et relue par l'interface
    /// (`rdp_reception::lot_depuis_ligne`). Une fixture commune, générée par
    /// ce test avec des noms hostiles (guillemets, barre oblique inverse,
    /// U+2028, 260 caractères), garde les deux côtés d'accord : ce test
    /// échoue si la ligne change sans que la fixture suive, celui de
    /// l'interface si elle ne se relit plus. `AVASH_REGENERER_FIXTURES=1`
    /// la réécrit.
    #[test]
    fn la_ligne_d_un_lot_hostile_reste_celle_de_la_fixture_commune() {
        let liste = vec![
            fichier("guillemets \"x\".txt", 1),
            fichier("barre\\inverse.txt", 2),
            fichier("sep\u{2028}ligne.txt", 3),
            fichier(&"n".repeat(260), 4),
            fichier(".bashrc", 5),
            // Sans `file_size` : la boîte native dit « taille inconnue ».
            FileDescriptor::new("sans-taille.bin").with_attributes(ClipboardFileAttributes::NORMAL),
        ];
        let distants = super::Distants {
            empreinte: super::empreinte_liste(&liste),
            liste,
            data_id: None,
            lot: 42,
        };
        let ligne = super::ligne_lot(&distants);
        assert!(
            ligne.contains("\"tailles_inconnues\":1"),
            "un fichier sans taille doit être compté : {ligne}"
        );
        let chemin = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../crates/avash-ui/tests/fixtures/lot-fichiers-hostile.txt");
        if std::env::var_os("AVASH_REGENERER_FIXTURES").is_some() {
            std::fs::write(&chemin, format!("{ligne}\n")).unwrap();
        }
        let fixture = std::fs::read_to_string(&chemin).expect("fixture commune absente");
        assert_eq!(
            // Un checkout Windows (autocrlf) rend la fixture en CRLF.
            fixture.trim_end_matches(['\r', '\n']),
            ligne,
            "la fixture ne suit plus `ligne_lot`"
        );
        assert!(!ligne.contains('\n'), "une seule ligne");
    }

    /// Quand le distant
    /// change son presse-papiers, la liste en attente devient caduque ; un
    /// accord en attente pour elle est oublié, et le parent en est prévenu
    /// par la ligne `FICHIERS_CADUC`.
    #[tokio::test]
    async fn un_lot_caduc_oublie_ses_accords() {
        let parent = temp("caduc");
        let d = parent.join("lot");
        crate::fichiers::dossier_de_test(&d);
        let accords = Accords::default();
        let distants = annoncer_lot(&accords, vec![fichier("a.txt", 3)], None);
        accords.accorder(Accord {
            lot: distants.lot,
            empreinte: distants.empreinte.clone(),
            dossier: d.clone(),
        });
        assert_eq!(super::rendre_caduc(&accords), "FICHIERS_CADUC");
        assert!(demande_de_reception(b"{}", &distants, &accords, 1)
            .await
            .is_err());
        let _ = std::fs::remove_dir_all(&parent);
    }

    /// D'un tour de session à l'autre (reconnexion, redirection), les numéros
    /// de lot ne se répètent pas, une annonce oublie les accords en attente, et
    /// un accord est lié à l'empreinte de la liste montrée : le bon numéro pour
    /// une autre liste ne vaut pas.
    #[tokio::test]
    async fn un_accord_d_un_tour_precedent_ne_vaut_pas_pour_un_nouveau_lot() {
        let d = temp("accord-perime");
        let accords = Accords::default();
        let ancien = annoncer_lot(&accords, vec![fichier("a.txt", 3)], None);
        accords.accorder(Accord {
            lot: ancien.lot,
            empreinte: ancien.empreinte.clone(),
            dossier: d.clone(),
        });
        // Nouveau tour, nouvelle annonce : une autre liste.
        let nouveau = annoncer_lot(&accords, vec![fichier(".bashrc", 3)], None);
        assert_ne!(nouveau.lot, ancien.lot, "numéro de lot répété");
        // Même avec le numéro du nouveau lot, l'empreinte de l'ancien ne vaut pas.
        accords.accorder(Accord {
            lot: nouveau.lot,
            empreinte: ancien.empreinte.clone(),
            dossier: d.clone(),
        });
        assert!(
            demande_de_reception(b"{}", &nouveau, &accords, 1)
                .await
                .is_err(),
            "l'accord d'une autre liste a servi"
        );
        // Un accord en attente est oublié par l'annonce suivante.
        let troisieme = annoncer_lot(&accords, vec![fichier("b.txt", 1)], None);
        accords.accorder(Accord {
            lot: troisieme.lot,
            empreinte: troisieme.empreinte.clone(),
            dossier: d.clone(),
        });
        let quatrieme = annoncer_lot(&accords, troisieme.liste.clone(), None);
        assert_eq!(
            quatrieme.empreinte, troisieme.empreinte,
            "même liste, même empreinte"
        );
        assert!(
            demande_de_reception(b"{}", &troisieme, &accords, 1)
                .await
                .is_err(),
            "un accord a survécu à l'annonce suivante"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un fichier offert daté au-delà de l'an 60 000 environ (archive forgée ;
    /// possible sur tmpfs, btrfs, XFS) voit sa date omise, sans débordement
    /// de la conversion en FILETIME.
    #[test]
    fn une_date_hors_filetime_est_omise_au_lieu_de_deborder() {
        let d = temp("filetime");
        let f = d.join("futur");
        let fichier = std::fs::File::create(&f).unwrap();
        // Sous Windows, `SystemTime` ne sait pas représenter une date si
        // lointaine : l'addition paniquerait avant même le code à juger.
        let Some(loin) =
            std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(4_000_000_000_000))
        else {
            return;
        };
        if fichier.set_modified(loin).is_err() {
            // Système de fichiers qui ne sait pas dater si loin : rien à juger.
            return;
        }
        let m = std::fs::metadata(&f).unwrap();
        if m.modified().ok() != Some(loin) {
            return;
        }
        assert_eq!(super::filetime(&m), None);
        let proche = std::fs::metadata(&d).unwrap();
        assert!(super::filetime(&proche).is_some());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Le total de l'offre sature comme `octets_annonces`. Aux bornes : juste
    /// sous le maximum, exactement au maximum, puis au-delà.
    #[test]
    fn le_total_d_une_offre_sature_au_lieu_de_deborder() {
        let offre = |tailles: &[u64]| super::Offre {
            ecartes: 0,
            liens: 0,
            fichiers: tailles
                .iter()
                .map(|t| (PathBuf::from("/x"), fichier("x", *t)))
                .collect(),
        };
        assert_eq!(offre(&[u64::MAX - 1]).taille_totale(), u64::MAX - 1);
        assert_eq!(offre(&[u64::MAX - 1, 1]).taille_totale(), u64::MAX);
        assert_eq!(
            offre(&[u64::MAX / 2 + 1, u64::MAX / 2 + 1]).taille_totale(),
            u64::MAX
        );
        assert_eq!(offre(&[u64::MAX, u64::MAX, 7]).taille_totale(), u64::MAX);
    }

    /// `FICHIERS_MAX` compte aussi les racines désignées. Un dossier de
    /// `FICHIERS_MAX - 2` entrées, plus lui-même,
    /// plus un fichier désigné à côté, fait exactement la borne et passe ; un
    /// second fichier désigné la dépasse d'une unité et doit faire refuser
    /// l'offre, comme une entrée de trop dans un dossier.
    #[tokio::test]
    async fn les_racines_designees_comptent_dans_fichiers_max() {
        let d = temp("offre-racines-max");
        let dossier = d.join("lot");
        crate::fichiers::dossier_de_test(&dossier);
        for n in 0..super::FICHIERS_MAX - 2 {
            std::fs::write(dossier.join(format!("{n}")), b"").unwrap();
        }
        let (un, deux) = (d.join("un.txt"), d.join("deux.txt"));
        std::fs::write(&un, b"1").unwrap();
        std::fs::write(&deux, b"2").unwrap();
        let designes = designe_tout(&[dossier.clone(), un.clone(), deux.clone()]);
        let a_la_borne = preparer_offre(&[dossier.clone(), un.clone()], &designes)
            .await
            .expect("exactement FICHIERS_MAX éléments, racines comprises");
        assert_eq!(a_la_borne.fichiers.len(), super::FICHIERS_MAX);
        let err = preparer_offre(&[dossier.clone(), un.clone(), deux.clone()], &designes)
            .await
            .expect_err("une racine de plus dépasse la borne");
        assert!(format!("{err:#}").contains("plus de"), "{err:#}");
        // Dans l'autre ordre, le dépassement tombe dans le parcours du dossier :
        // même refus.
        let err = preparer_offre(&[un, deux, dossier], &designes)
            .await
            .expect_err("un dossier racine poussé au-delà de la borne");
        assert!(format!("{err:#}").contains("plus de"), "{err:#}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Les liens et fichiers spéciaux, jamais offerts, ne comptent pas pour
    /// `FICHIERS_MAX` : une offre exactement à la borne passe quel que soit
    /// l'ordre du répertoire.
    #[cfg(unix)]
    #[tokio::test]
    async fn une_offre_a_la_borne_ne_depend_pas_des_liens_du_dossier() {
        let d = temp("offre-liens");
        let dossier = d.join("lot");
        crate::fichiers::dossier_de_test(&dossier);
        // Liens d'abord, fichiers ensuite : tmpfs (le `/tmp` courant) rend les
        // entrées de la plus récente à la plus ancienne, les liens viennent
        // donc après le dernier fichier ; ailleurs, l'ordre haché les mêle.
        for n in 0..100 {
            std::os::unix::fs::symlink("/etc/hostname", dossier.join(format!("lien-{n}"))).unwrap();
        }
        for n in 0..super::FICHIERS_MAX - 2 {
            std::fs::write(dossier.join(format!("{n}")), b"").unwrap();
        }
        let un = d.join("un.txt");
        std::fs::write(&un, b"1").unwrap();
        let designes = designe_tout(&[dossier.clone(), un.clone()]);
        let offre = preparer_offre(&[un, dossier], &designes)
            .await
            .expect("exactement FICHIERS_MAX éléments offerts, liens ignorés");
        assert_eq!(offre.fichiers.len(), super::FICHIERS_MAX);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Une liste de racines plus longue que la borne est refusée
    /// d'emblée, avant la vérification des désignations, qui compare chaque
    /// racine à chaque désignation et coûterait sinon le carré de la liste
    /// qu'un script de la webview choisit.
    #[tokio::test]
    async fn une_offre_de_plus_de_fichiers_max_racines_est_refusee_d_emblee() {
        let racines: Vec<PathBuf> = (0..=super::FICHIERS_MAX)
            .map(|n| PathBuf::from(format!("/nulle-part/{n}")))
            .collect();
        let debut = std::time::Instant::now();
        let err = preparer_offre(&racines, &Designations::default())
            .await
            .expect_err("trop de racines");
        assert!(format!("{err:#}").contains("plus de"), "{err:#}");
        assert!(
            debut.elapsed() < std::time::Duration::from_secs(1),
            "refus sans attendre de désignation"
        );
    }

    /// Un fichier annoncé sans taille s'affiche à 0 octet : une réponse SIZE
    /// qui ne tient pas dans l'espace libre du dossier devient une erreur, sans
    /// une requête de plage.
    #[tokio::test]
    async fn une_taille_size_deraisonnable_devient_une_erreur_sans_requete_de_plage() {
        let d = temp("size-demesuree");
        let desc =
            FileDescriptor::new("mystere.bin").with_attributes(ClipboardFileAttributes::NORMAL);
        let mut r = Reception::nouvelle(d.clone(), vec![desc], None, 1);
        let reqs = r.demarrer().await;
        assert_eq!(reqs[0].flags, FileContentsFlags::SIZE);
        let suite = r
            .recevoir(reqs[0].stream_id, Some(&u64::MAX.to_le_bytes()))
            .await;
        assert!(
            suite.is_empty(),
            "{} requêtes de plage pour une taille démesurée",
            suite.len()
        );
        assert!(r.terminee());
        assert_eq!(r.erreurs().len(), 1, "{:?}", r.erreurs());
        assert!(!d.join("mystere.bin").exists() && !d.join("mystere.bin.part").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Une cible apparue pendant le transfert (deux onglets qui reçoivent
    /// `rapport.pdf`) n'est pas écrasée par la promotion finale.
    #[tokio::test]
    async fn un_fichier_apparu_pendant_la_reception_n_est_pas_ecrase() {
        let d = temp("apparu");
        let mut r = Reception::nouvelle(d.clone(), vec![fichier("f", 4)], None, 1);
        let reqs = r.demarrer().await;
        assert_eq!(reqs.len(), 1);
        // Apparu entre le choix du nom et la fin du transfert.
        std::fs::write(d.join("f"), b"local").unwrap();
        for q in reqs {
            assert!(r.recevoir(q.stream_id, Some(b"recu")).await.is_empty());
        }
        assert!(r.terminee() && r.erreurs().is_empty(), "{:?}", r.erreurs());
        assert_eq!(std::fs::read(d.join("f")).unwrap(), b"local", "écrasé");
        assert_eq!(std::fs::read(d.join("f (2)")).unwrap(), b"recu");
        assert!(!d.join("f.part").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un fichier annoncé vide ne tronque pas une cible apparue entre le test
    /// du nom libre et la création.
    #[tokio::test]
    async fn un_fichier_vide_annonce_ne_tronque_pas_un_fichier_apparu_entre_temps() {
        let d = temp("vide");
        std::fs::write(d.join("f"), b"local").unwrap();
        let racine = crate::fichiers::ouvrir_racine(&d).unwrap();
        let cree = d.join(creer_vide(&racine, std::path::Path::new("f")).unwrap());
        assert_eq!(std::fs::read(d.join("f")).unwrap(), b"local", "tronqué");
        assert_eq!(cree, d.join("f (2)"));
        assert!(std::fs::read(&cree).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `CON ` (espace finale) passe le test amont, qui compare le radical, mais
    /// Windows retire les points et espaces finaux : il mène au périphérique.
    #[test]
    fn un_nom_a_fin_blanche_est_refuse_a_la_reception() {
        for c in ["CON ", "nom.", "nom ", "aux.", "rapport.pdf "] {
            assert!(!composant_sur(c), "{c:?} accepté");
        }
        assert!(composant_sur("nom.txt"));
        assert!(composant_sur(".cache"));
    }

    /// Jamais plus de `EN_VOL` requêtes en vol, même pour un gros fichier :
    /// sans cette borne, une taille de `u64::MAX` émettrait 2^44 requêtes d'un
    /// coup. Ici 64 Mio, de quoi voir le défaut sans danger pour la mémoire.
    #[tokio::test]
    async fn un_gros_fichier_ne_met_jamais_plus_de_en_vol_requetes_en_vol() {
        let d = temp("en-vol");
        let taille = u64::from(MORCEAU) * 64;
        let mut r = Reception::nouvelle(d.clone(), vec![fichier("gros", taille)], None, 1);
        let reqs = r.demarrer().await;
        assert_eq!(reqs.len(), super::EN_VOL, "requêtes émises d'un coup");
        // Une réponse libère une place, et une seule requête la reprend.
        let q = &reqs[0];
        let suite = r
            .recevoir(q.stream_id, Some(&vec![0u8; q.requested_size as usize]))
            .await;
        assert_eq!(suite.len(), 1);
        drop(r);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Le `.part` disparaît aussi quand la session se termine au milieu d'un
    /// transfert (WebSocket fermé, serveur qui raccroche).
    #[tokio::test]
    async fn une_reception_abandonnee_ne_laisse_pas_de_part() {
        let d = temp("abandon");
        let taille = u64::from(MORCEAU) * 2;
        let mut r = Reception::nouvelle(d.clone(), vec![fichier("f", taille)], None, 1);
        let reqs = r.demarrer().await;
        assert!(reqs.len() >= 2);
        let q = &reqs[0];
        let _ = r
            .recevoir(q.stream_id, Some(&vec![1u8; q.requested_size as usize]))
            .await;
        assert!(d.join("f.part").exists(), "la réception est en cours");
        drop(r);
        assert!(!d.join("f.part").exists(), "le .part survit à l'abandon");
        assert!(!d.join("f").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Une sortie par fin de l'entrée standard (`exit`, sans destructeur) ne
    /// laisse pas le fichier de travail d'une réception en cours.
    #[tokio::test]
    async fn une_sortie_sans_destructeur_ne_laisse_pas_de_part() {
        let d = temp("sortie-sans-destructeur");
        let taille = u64::from(MORCEAU) * 2;
        let nom = "reception-interrompue-par-la-sortie";
        let mut r = Reception::nouvelle(d.clone(), vec![fichier(nom, taille)], None, 1);
        let reqs = r.demarrer().await;
        let q = &reqs[0];
        let _ = r
            .recevoir(q.stream_id, Some(&vec![1u8; q.requested_size as usize]))
            .await;
        let part = d.join(format!("{nom}.part"));
        assert!(part.exists(), "la réception est en cours");
        // Ce que fait la fin de l'entrée standard, restreint à ce test : les
        // autres tests du processus ont leurs propres réceptions.
        super::retirer_partiels_si(|c| c.to_string_lossy().contains(nom));
        assert!(!part.exists(), "le .part survit à la sortie");
        std::mem::forget(r);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// L'accord du parent et le `[16]` de la page arrivent par deux fils que
    /// rien n'ordonne : un accord encore en route est attendu, il n'est pas
    /// pris pour une absence d'accord.
    #[tokio::test]
    async fn un_accord_en_route_n_est_pas_pris_pour_une_absence() {
        let parent = temp("accord-en-route");
        let d = parent.join("lot");
        crate::fichiers::dossier_de_test(&d);
        let accords = Accords::default();
        let distants = annoncer_lot(&accords, vec![fichier("a.txt", 3)], None);
        // La demande est jouée la première et ne trouve rien ; l'accord
        // n'arrive qu'ensuite.
        let (recue, ()) =
            tokio::join!(demande_de_reception(b"{}", &distants, &accords, 1), async {
                tokio::task::yield_now().await;
                accords.accorder(Accord {
                    lot: distants.lot,
                    empreinte: distants.empreinte.clone(),
                    dossier: d.clone(),
                });
            });
        let r = recue.expect("un accord arrivé juste après la demande doit valoir");
        assert_eq!(r.dossier(), d.as_path());
        let _ = std::fs::remove_dir_all(&parent);
    }

    /// L'entrée publique de la résolution des chemins (cible de fuzzing
    /// `chemins_distants`) juge comme la réception : le chemin relatif puis
    /// le nom, sous le dossier du lot, et rien du tout pour un composant
    /// refusé.
    #[test]
    fn un_chemin_annonce_se_resout_sous_le_dossier_ou_pas_du_tout() {
        use super::chemin_local_annonce;
        assert_eq!(
            chemin_local_annonce(None, "a.txt"),
            Some(PathBuf::from("a.txt"))
        );
        assert_eq!(
            chemin_local_annonce(Some(""), "a.txt"),
            Some(PathBuf::from("a.txt"))
        );
        assert_eq!(
            chemin_local_annonce(Some("sous\\plus"), "a.txt"),
            Some(PathBuf::from("sous").join("plus").join("a.txt"))
        );
        assert_eq!(chemin_local_annonce(None, "C:evil.exe"), None);
        assert_eq!(chemin_local_annonce(Some("a\\D:\\b"), "a.txt"), None);
        assert_eq!(chemin_local_annonce(None, ""), None);
    }

    /// Le contrôle de propriété se refait sur le dossier ouvert, pas
    /// seulement sur son nom : un dossier que le groupe ou les autres comptes
    /// peuvent modifier est refusé à l'ouverture, quel que soit le contrôle
    /// fait avant par le chemin ; de même le dossier d'un autre compte.
    #[cfg(unix)]
    #[test]
    fn un_dossier_ouvert_modifiable_par_d_autres_comptes_est_refuse() {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let d = temp("racine-partagee");
        let mode = |m: u32| {
            std::fs::set_permissions(&d, std::fs::Permissions::from_mode(m)).unwrap();
        };
        for partage in [0o777, 0o770, 0o720, 0o702, 0o722] {
            mode(partage);
            let r = super::ouvrir_racine(&d);
            assert!(
                r.is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied),
                "dossier en {partage:o} ouvert"
            );
        }
        for prive in [0o700, 0o750, 0o705, 0o755] {
            mode(prive);
            assert!(
                super::ouvrir_racine(&d).is_ok(),
                "dossier en {prive:o} refusé"
            );
        }
        // La racine du système appartient à un autre compte, sauf pour qui
        // joue les tests sous ce compte-là.
        let a_nous = std::fs::metadata(&d).unwrap().uid();
        if std::fs::metadata("/").unwrap().uid() != a_nous {
            assert!(super::ouvrir_racine(std::path::Path::new("/")).is_err());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// La préparation des dossiers dit ce qui la bloque : un fichier à la
    /// place d'un dossier n'est pas annoncé comme un lien, et un nom que le
    /// système refuse de lire n'est pas pris pour un nom libre à créer.
    #[cfg(unix)]
    #[test]
    fn la_preparation_des_dossiers_nomme_ce_qui_la_bloque() {
        use super::creer_sous;
        use std::path::Path;
        let d = temp("creer-sous");
        let dehors = temp("creer-sous-dehors");
        std::fs::write(d.join("fichier"), b"x").unwrap();
        std::os::unix::fs::symlink(&dehors, d.join("lien")).unwrap();
        let racine = super::ouvrir_racine(&d).unwrap();
        let message = |chemin: &str| {
            let e = creer_sous(&racine, Path::new(chemin)).unwrap_err();
            format!("{e:#}")
        };
        assert_eq!(message("fichier/sous"), "fichier n'est pas un dossier");
        assert_eq!(message("fichier"), "fichier n'est pas un dossier");
        assert_eq!(message("lien/sous"), "lien est un lien symbolique");
        // Un composant trop long pour le système : l'échec est celui de la
        // lecture du nom, et ce qui le précède est déjà créé.
        let m = message(&format!("a/{}", "n".repeat(300)));
        assert!(m.starts_with("lecture de a/nnn"), "{m}");
        assert!(d.join("a").is_dir());
        creer_sous(&racine, Path::new("a/b/c")).unwrap();
        assert!(d.join("a").join("b").join("c").is_dir());
        assert_eq!(
            std::fs::read_dir(&dehors).unwrap().count(),
            0,
            "un dossier a été créé à travers le lien"
        );
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&dehors);
    }

    /// Un dossier qu'on ne peut pas créer (son parent est en lecture seule)
    /// est une erreur de création, dite comme telle : seule l'apparition du
    /// même nom entre le contrôle et la création est tolérée.
    #[cfg(unix)]
    #[test]
    fn un_dossier_impossible_a_creer_est_une_erreur_de_creation() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = temp("creer-sous-ferme");
        let ferme = d.join("ferme");
        crate::fichiers::dossier_de_test(&ferme);
        let mode = |m: u32| {
            std::fs::set_permissions(&ferme, std::fs::Permissions::from_mode(m)).unwrap();
        };
        mode(0o500);
        // Un compte qui passe outre les droits (root) : rien à juger.
        if std::fs::create_dir(ferme.join("sonde")).is_err() {
            let racine = super::ouvrir_racine(&d).unwrap();
            let e =
                super::creer_sous(&racine, std::path::Path::new("ferme/neuf/plus")).unwrap_err();
            let m = format!("{e:#}");
            assert!(m.starts_with("création de ferme/neuf: "), "{m}");
            assert!(!ferme.join("neuf").exists());
        }
        mode(0o700);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Deux écrivains qui préparent le même chemin en même temps réussissent
    /// tous les deux : un dossier apparu entre le contrôle et la création
    /// n'est pas une erreur, pourvu que ce soit un vrai dossier.
    #[test]
    fn des_preparations_simultanees_du_meme_chemin_reussissent_toutes() {
        const ECRIVAINS: usize = 4;
        const TOURS: usize = 300;
        let d = temp("creer-sous-course");
        let racine = super::ouvrir_racine(&d).unwrap();
        let depart = std::sync::Barrier::new(ECRIVAINS);
        let echecs: Vec<String> = std::thread::scope(|s| {
            let fils: Vec<_> = (0..ECRIVAINS)
                .map(|_| {
                    s.spawn(|| {
                        let mut echecs = Vec::new();
                        for tour in 0..TOURS {
                            let chemin = PathBuf::from(tour.to_string())
                                .join("a")
                                .join("b")
                                .join("c");
                            depart.wait();
                            if let Err(e) = super::creer_sous(&racine, &chemin) {
                                echecs.push(format!("tour {tour} : {e:#}"));
                            }
                        }
                        echecs
                    })
                })
                .collect();
            fils.into_iter().flat_map(|f| f.join().unwrap()).collect()
        });
        assert!(echecs.is_empty(), "{echecs:?}");
        assert!(d
            .join((TOURS - 1).to_string())
            .join("a")
            .join("b")
            .join("c")
            .is_dir());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Les noms provisoires dérivés se suivent, « (2) », « (3) », « (4) »… :
    /// chaque nom occupé est laissé intact et le suivant est essayé.
    #[test]
    fn les_noms_de_travail_derives_se_suivent() {
        use std::path::Path;
        let d = temp("travail-derive");
        let pris = ["f.bin.part", "f.bin (2).part", "f.bin (3).part"];
        for nom in pris {
            std::fs::write(d.join(nom), b"occupe").unwrap();
        }
        let racine = super::ouvrir_racine(&d).unwrap();
        let (quatrieme, _f) = super::ouvrir_travail(&racine, Path::new("f.bin.part")).unwrap();
        assert_eq!(quatrieme, Path::new("f.bin (4).part"));
        let (cinquieme, _g) = super::ouvrir_travail(&racine, Path::new("f.bin.part")).unwrap();
        assert_eq!(cinquieme, Path::new("f.bin (5).part"));
        for nom in pris {
            assert_eq!(std::fs::read(d.join(nom)).unwrap(), b"occupe", "{nom}");
        }
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 5);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Seul un nom occupé fait essayer un nom dérivé : toute autre erreur
    /// d'ouverture remonte telle quelle, sans rien créer à côté.
    #[test]
    fn une_erreur_d_ouverture_du_fichier_de_travail_ne_fait_pas_deriver_le_nom() {
        let d = temp("travail-erreur");
        let racine = super::ouvrir_racine(&d).unwrap();
        // Un nom vide : le système le refuse sans que rien ne l'occupe.
        let r = super::ouvrir_travail(&racine, std::path::Path::new(""));
        assert!(r.is_err_and(|e| e.kind() != std::io::ErrorKind::AlreadyExists));
        assert_eq!(
            std::fs::read_dir(&d).unwrap().count(),
            0,
            "un nom dérivé a été créé"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// La recherche d'un nom provisoire libre est bornée : le dernier nom
    /// essayé est « (9999) », après quoi l'ouverture échoue au lieu de
    /// continuer sans fin.
    #[test]
    fn la_recherche_d_un_nom_de_travail_s_arrete_a_la_borne() {
        let d = temp("travail-borne");
        std::fs::write(d.join("f.part"), b"").unwrap();
        for n in 2..10_000 {
            std::fs::write(d.join(format!("f ({n}).part")), b"").unwrap();
        }
        let racine = super::ouvrir_racine(&d).unwrap();
        let r = super::ouvrir_travail(&racine, std::path::Path::new("f.part"));
        assert!(r.is_err_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists));
        assert!(!d.join("f (10000).part").exists());
        // Une place libérée juste sous la borne est prise.
        std::fs::remove_file(d.join("f (9999).part")).unwrap();
        let (dernier, _f) = super::ouvrir_travail(&racine, std::path::Path::new("f.part")).unwrap();
        assert_eq!(dernier, std::path::Path::new("f (9999).part"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Quand le canal refuse une requête d'un fichier, les autres requêtes de
    /// ce fichier, déjà compté en échec, ne partent pas : seules celles du
    /// fichier suivant sont envoyées. Une requête de taille, elle, appartient
    /// bien au fichier en cours et part.
    #[tokio::test]
    async fn les_requetes_d_un_fichier_en_echec_ne_partent_pas() {
        let d = temp("requetes-en-echec");
        let fichiers = vec![fichier("gros", u64::from(MORCEAU) * 3), fichier("petit", 4)];
        let mut r = Reception::nouvelle(d.clone(), fichiers, None, 1);
        let reqs = r.demarrer().await;
        assert_eq!(reqs.len(), 3);
        let refusee = reqs[0].stream_id;
        let envoyees =
            preparer_requetes(&mut r, reqs, |q| (q.stream_id != refusee).then_some(q)).await;
        assert_eq!(envoyees.len(), 1, "{envoyees:?}");
        assert_eq!(envoyees[0].index, 1, "la requête du fichier suivant");
        assert_eq!(r.erreurs().len(), 1, "{:?}", r.erreurs());
        assert!(!r.terminee());
        drop(r);

        let sans_taille =
            FileDescriptor::new("mystere").with_attributes(ClipboardFileAttributes::NORMAL);
        let mut r = Reception::nouvelle(d.clone(), vec![sans_taille], None, 1);
        let reqs = r.demarrer().await;
        let envoyees = preparer_requetes(&mut r, reqs, Some).await;
        assert_eq!(envoyees.len(), 1, "la requête de taille part");
        assert_eq!(envoyees[0].flags, FileContentsFlags::SIZE);
        drop(r);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Chaque fichier d'un lot est compté terminé une fois, quelle que soit
    /// sa fin : nom refusé, dossier créé, fichier vide, fichier impossible à
    /// ouvrir, fichier refusé par le distant. L'interface affiche ce compte.
    #[tokio::test]
    async fn chaque_fichier_du_lot_est_compte_termine_une_fois() {
        let d = temp("compte");
        std::fs::write(d.join("bloc"), b"un fichier a la place d'un dossier").unwrap();
        let fichiers = vec![
            fichier("C:evil.exe", 3),
            FileDescriptor::new("sous").with_attributes(ClipboardFileAttributes::DIRECTORY),
            fichier("vide", 0),
            fichier("x", 3).with_relative_path("bloc"),
            fichier("f", 5),
        ];
        let mut r = Reception::nouvelle(d.clone(), fichiers, None, 1);
        assert_eq!(r.progression().termines, 0);
        let reqs = r.demarrer().await;
        assert_eq!(reqs.len(), 1, "le dernier fichier est en réception");
        assert_eq!(reqs[0].index, 4);
        let p = r.progression();
        assert_eq!((p.termines, p.nombre), (4, 5));
        assert_eq!(r.erreurs().len(), 2, "{:?}", r.erreurs());
        assert!(d.join("sous").is_dir() && d.join("vide").is_file());
        let suite = r.recevoir(reqs[0].stream_id, None).await;
        assert!(suite.is_empty() && r.terminee());
        assert_eq!(r.progression().termines, 5);
        assert_eq!(r.erreurs().len(), 3, "{:?}", r.erreurs());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// La réserve laissée au volume se compte à l'octet près : une taille
    /// apprise qui laisse exactement la réserve est reçue, un octet de plus
    /// est refusé. Le dossier du lot est déplacé après son ouverture : son
    /// ancien nom ne mène plus à rien, l'espace libre se lit alors comme une
    /// valeur fixe, ce qui rend la borne observable. Sous Unix seulement :
    /// Windows refuse de déplacer un dossier encore ouvert.
    #[cfg(unix)]
    #[tokio::test]
    async fn la_reserve_d_une_taille_apprise_se_compte_a_l_octet_pres() {
        let parent = temp("reserve");
        for (nom, depasse) in [("juste", 0u64), ("trop", 1)] {
            let d = parent.join(nom);
            let sans_taille =
                FileDescriptor::new("f.bin").with_attributes(ClipboardFileAttributes::NORMAL);
            let mut r = Reception::nouvelle(d.clone(), vec![sans_taille], None, 1);
            let reqs = r.demarrer().await;
            assert_eq!(reqs[0].flags, FileContentsFlags::SIZE);
            std::fs::rename(&d, parent.join(format!("{nom}-ecarte"))).unwrap();
            let libres = crate::disque::octets_libres(&d);
            assert_eq!(libres, crate::disque::octets_libres(&d));
            let taille = libres - super::RESERVE_TAILLE_APPRISE + depasse;
            let suite = r
                .recevoir(reqs[0].stream_id, Some(&taille.to_le_bytes()))
                .await;
            if depasse == 0 {
                assert_eq!(suite.len(), super::EN_VOL, "les plages sont demandées");
                assert!(r.erreurs().is_empty(), "{:?}", r.erreurs());
                assert_eq!(r.progression().total, taille);
            } else {
                assert!(suite.is_empty() && r.terminee());
                assert_eq!(r.erreurs().len(), 1, "{:?}", r.erreurs());
                assert!(r.erreurs()[0].contains("il ne resterait pas"));
            }
        }
        let _ = std::fs::remove_dir_all(&parent);
    }

    /// Une réponse courte au milieu d'un fichier le termine là où elle
    /// s'arrête : ce qui précède est gardé, rien n'est attendu au-delà.
    #[tokio::test]
    async fn une_reponse_courte_au_milieu_du_fichier_le_termine_a_cet_endroit() {
        let d = temp("court-au-milieu");
        let morceau = MORCEAU as usize;
        let taille = u64::from(MORCEAU) * 2;
        let mut r = Reception::nouvelle(d.clone(), vec![fichier("f", taille)], None, 1);
        let reqs = r.demarrer().await;
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[1].position, u64::from(MORCEAU));
        let suite = r
            .recevoir(reqs[0].stream_id, Some(&vec![7u8; morceau]))
            .await;
        assert!(suite.is_empty() && !r.terminee());
        // Le second morceau s'arrête après dix octets : le fichier a rétréci.
        let suite = r.recevoir(reqs[1].stream_id, Some(&[9u8; 10])).await;
        assert!(suite.is_empty());
        assert!(
            r.terminee(),
            "la réception attend des octets qui ne viendront pas"
        );
        assert_eq!(r.erreurs().len(), 1, "l'écart se dit : {:?}", r.erreurs());
        let recu = std::fs::read(d.join("f")).unwrap();
        assert_eq!(recu.len(), morceau + 10);
        assert!(recu[..morceau].iter().all(|o| *o == 7));
        assert_eq!(&recu[morceau..], &[9u8; 10]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Une réponse courte ne termine pas le fichier tant que d'autres
    /// réponses sont en route : il n'est promu qu'une fois toutes arrivées.
    #[tokio::test]
    async fn un_fichier_n_est_promu_qu_une_fois_toutes_ses_reponses_arrivees() {
        let d = temp("court-en-vol");
        let taille = u64::from(MORCEAU) * 3;
        let mut r = Reception::nouvelle(d.clone(), vec![fichier("f", taille)], None, 1);
        let reqs = r.demarrer().await;
        assert_eq!(reqs.len(), 3);
        assert_eq!(reqs[0].position, 0);
        // Le premier morceau revient court : le fichier s'arrête là, mais
        // deux réponses sont encore attendues.
        let suite = r.recevoir(reqs[0].stream_id, Some(b"dix octets")).await;
        assert!(suite.is_empty());
        assert!(!r.terminee(), "promu avant la fin des réponses en route");
        assert!(d.join("f.part").exists() && !d.join("f").exists());
        assert!(r.recevoir(reqs[1].stream_id, Some(b"")).await.is_empty());
        assert!(!r.terminee());
        assert!(r.recevoir(reqs[2].stream_id, Some(b"")).await.is_empty());
        assert!(r.terminee());
        assert_eq!(r.erreurs().len(), 1, "l'écart se dit : {:?}", r.erreurs());
        assert_eq!(std::fs::read(d.join("f")).unwrap(), b"dix octets");
        assert!(!d.join("f.part").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un fichier vide impossible à créer pour une autre raison qu'un nom
    /// pris (ici, son dossier n'existe pas) rend cette raison, sans chercher
    /// de nom dérivé.
    #[test]
    fn un_fichier_vide_impossible_a_creer_dit_pourquoi() {
        let d = temp("vide-erreur");
        let racine = crate::fichiers::ouvrir_racine(&d).unwrap();
        let e = creer_vide(&racine, std::path::Path::new("absent/vide")).unwrap_err();
        let m = format!("{e:#}");
        assert!(m.starts_with("création de absent/vide: "), "{m}");
        let cause = e
            .root_cause()
            .downcast_ref::<std::io::Error>()
            .map(std::io::Error::kind);
        assert_eq!(cause, Some(std::io::ErrorKind::NotFound), "{m}");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un fichier de travail disparu avant sa promotion est une erreur
    /// « introuvable », rendue telle quelle : ce n'est pas un nom pris, et
    /// rien n'est cherché sous des noms dérivés.
    #[test]
    fn la_promotion_d_un_fichier_de_travail_disparu_dit_qu_il_manque() {
        use std::path::Path;
        let d = temp("promotion-absente");
        let racine = crate::fichiers::ouvrir_racine(&d).unwrap();
        let r = super::promouvoir(&racine, Path::new("f.part"), Path::new("f"));
        assert!(r.is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Quand le système refuse le lien physique (volume FAT, certains
    /// partages ; ici un dossier, que nul système ne lie, seul cas
    /// reproductible partout), la promotion se replie sur le renommage, mais
    /// jamais par-dessus un nom pris : ce qui occupe la cible est gardé, et
    /// le travail prend un nom dérivé. Sous Linux, lier vers un nom pris rend
    /// « existe déjà » avant le refus du lien : la cible prise y est gardée
    /// par ce premier verdict, et le repli n'est exercé que sur la cible libre.
    #[cfg(unix)]
    #[test]
    fn sans_lien_physique_la_promotion_renomme_sans_rien_ecraser() {
        use std::path::Path;
        let d = temp("promotion-sans-lien");
        let racine = crate::fichiers::ouvrir_racine(&d).unwrap();
        let travail = |contenu: &[u8]| {
            std::fs::create_dir(d.join("travail")).unwrap();
            std::fs::write(d.join("travail").join("temoin"), contenu).unwrap();
        };
        // Nom libre : le renommage suffit.
        travail(b"premier");
        let promu = super::promouvoir(&racine, Path::new("travail"), Path::new("libre")).unwrap();
        assert_eq!(promu, Path::new("libre"));
        assert_eq!(
            std::fs::read(d.join("libre").join("temoin")).unwrap(),
            b"premier"
        );
        assert!(!d.join("travail").exists());
        // Nom pris par un dossier vide, qu'un renommage remplacerait sans un
        // mot.
        std::fs::create_dir(d.join("pris")).unwrap();
        travail(b"second");
        let promu = super::promouvoir(&racine, Path::new("travail"), Path::new("pris")).unwrap();
        assert_eq!(promu, Path::new("pris (2)"));
        assert_eq!(
            std::fs::read_dir(d.join("pris")).unwrap().count(),
            0,
            "la cible occupée a été remplacée"
        );
        assert_eq!(
            std::fs::read(d.join("pris (2)").join("temoin")).unwrap(),
            b"second"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// La sortie par fin de l'entrée standard retire tous les fichiers de
    /// travail vivants du processus, sans compter sur leurs destructeurs.
    /// Elle ne se joue pas au milieu des autres tests, dont elle emporterait
    /// les réceptions en cours : le test se relance lui-même, seul dans son
    /// processus.
    #[tokio::test]
    async fn la_sortie_retire_tous_les_fichiers_de_travail_vivants() {
        const DOSSIER: &str = "AVASH_ESSAI_RETRAIT_DES_PARTIELS";
        let lots = ["un", "deux"];
        if let Some(d) = std::env::var_os(DOSSIER) {
            let d = PathBuf::from(d);
            let taille = u64::from(MORCEAU) * 2;
            let mut receptions = Vec::new();
            for lot in lots {
                let mut r = Reception::nouvelle(d.join(lot), vec![fichier("f", taille)], None, 1);
                assert!(!r.demarrer().await.is_empty());
                assert!(d.join(lot).join("f.part").exists(), "réception en cours");
                receptions.push(r);
            }
            super::retirer_les_partiels();
            for lot in lots {
                assert!(
                    !d.join(lot).join("f.part").exists(),
                    "le .part du lot {lot} survit à la sortie"
                );
            }
            // Comme `exit` : aucun destructeur.
            std::mem::forget(receptions);
            return;
        }
        let d = temp("retrait-des-partiels");
        // Le nom du test pour libtest : le chemin du module sans le crate.
        let nom = format!(
            "{}::la_sortie_retire_tous_les_fichiers_de_travail_vivants",
            module_path!().split_once("::").unwrap().1
        );
        let sortie = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &nom, "--test-threads=1"])
            .env(DOSSIER, &d)
            .output()
            .unwrap();
        let journal = String::from_utf8_lossy(&sortie.stdout);
        assert!(sortie.status.success(), "{journal}");
        assert!(
            journal.contains("1 passed"),
            "le test relancé n'a pas été joué : {journal}"
        );
        for lot in lots {
            assert!(d.join(lot).is_dir(), "le lot {lot} n'a pas été reçu");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// La fin d'une réception ne retire du registre des fichiers partiels
    /// que le sien : ceux des autres réceptions y restent, pour être retirés
    /// à la sortie du processus, et le sien n'y traîne pas.
    #[tokio::test]
    async fn la_fin_d_une_reception_ne_retire_du_registre_que_son_fichier_de_travail() {
        let d = temp("registre");
        let taille = u64::from(MORCEAU) * 2;
        let (finie, vivante) = ("registre-reception-finie", "registre-reception-vivante");
        let mut a = Reception::nouvelle(d.join("a"), vec![fichier(finie, taille)], None, 1);
        let mut b = Reception::nouvelle(d.join("b"), vec![fichier(vivante, taille)], None, 1);
        assert!(!b.demarrer().await.is_empty());
        assert!(!a.demarrer().await.is_empty());
        let part_a = d.join("a").join(format!("{finie}.part"));
        let part_b = d.join("b").join(format!("{vivante}.part"));
        assert!(part_a.exists() && part_b.exists());
        drop(a);
        assert!(!part_a.exists());
        // Ce que ferait la sortie du processus, restreint à ce test.
        super::retirer_partiels_si(|c| c.to_string_lossy().contains(vivante));
        assert!(
            !part_b.exists(),
            "le fichier de travail d'une autre réception a quitté le registre"
        );
        // Un fichier venu depuis sous le nom provisoire fini n'est plus à nous.
        std::fs::write(&part_a, b"autre chose").unwrap();
        super::retirer_partiels_si(|c| c.to_string_lossy().contains(finie));
        assert!(
            part_a.exists(),
            "un fichier de travail fini est resté au registre"
        );
        drop(b);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// La date d'un fichier offert est la sienne, en FILETIME : centaines de
    /// nanosecondes depuis 1601, fraction de seconde comprise. Le distant
    /// l'affiche et la pose sur sa copie.
    #[tokio::test]
    async fn la_date_d_un_fichier_offert_est_la_sienne_en_filetime() {
        let d = temp("filetime-proche");
        let f = d.join("date.txt");
        std::fs::write(&f, b"date").unwrap();
        // Le 14 novembre 2023 à 22:13:20 UTC, plus 0,1234567 s.
        let quand = std::time::UNIX_EPOCH + std::time::Duration::new(1_700_000_000, 123_456_700);
        let fichier = std::fs::File::options().write(true).open(&f).unwrap();
        fichier.set_modified(quand).unwrap();
        drop(fichier);
        let m = std::fs::metadata(&f).unwrap();
        if m.modified().ok() != Some(quand) {
            // Volume à l'horodatage plus grossier : rien à juger.
            return;
        }
        let attendu = 133_444_736_001_234_567;
        assert_eq!(super::filetime(&m), Some(attendu));
        let offre = preparer_offre(
            std::slice::from_ref(&f),
            &designe_tout(std::slice::from_ref(&f)),
        )
        .await
        .unwrap();
        assert_eq!(offre.descripteurs()[0].last_write_time, Some(attendu));
        let _ = std::fs::remove_dir_all(&d);
    }
}
