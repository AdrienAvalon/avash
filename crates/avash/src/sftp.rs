//! SFTP : liste, transferts avec progression, dossiers, renommage,
//! suppression, via russh-sftp sur une session existante.

use anyhow::{anyhow, Context, Result};
use russh_sftp::client::SftpSession;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Taille des blocs de transfert. 64 Kio : au-dessus, le gain est nul ;
/// en dessous, la progression est fine mais les allers-retours coûtent.
const CHUNK: usize = 64 * 1024;

/// Écritures SFTP en vol par fichier (voir `SftpHandle::sous_systeme`).
const ECRITURES_EN_VOL: usize = 16;

/// Ce qu'une requête de lecture peut demander : russh-sftp 4 demande la taille
/// que le serveur annonce (`limits@openssh.com`, 255 Kio chez OpenSSH), bornée
/// par sa taille de paquet (256 Kio), quel que soit le tampon de l'appelant.
const LECTURE_MAX: usize = 256 * 1024;

/// Octets de lecture en vol sur une session SFTP, toutes bandes et tous
/// fichiers confondus.
///
/// russh-sftp exige la réponse de chaque requête dans un délai compté dès son
/// écriture, et le serveur répond dans l'ordre, au débit du lien : trop de
/// lectures en vol font expirer les dernières sur un lien lent. Chaque lecture
/// prend sa part de ce budget avant de partir et la rend à sa réponse, si bien
/// que ce qui attend chez le serveur ne dépasse jamais 2 Mio, soit une fenêtre
/// de canal SSH. Les écritures n'en ont pas besoin : elles ne partent qu'à
/// mesure que la fenêtre SSH du serveur s'ouvre, et le délai de russh-sftp ne
/// court qu'une fois la requête écrite.
const BUDGET_LECTURES: usize = 2 * 1024 * 1024;

/// Délai de réponse d'une requête SFTP, en secondes.
///
/// Les 10 s par défaut de russh-sftp feraient de ce délai un débit plancher
/// (2 Mio en vol en 10 s, 1,7 Mbit/s). À 30 s, le plancher tombe à
/// 0,6 Mbit/s. Un lien mort reste vu par le keepalive SSH (30 s, trois essais)
/// et, en plein envoi, par le délai d'acquittement TCP de la session.
const DELAI_REQUETE_S: u64 = 30;

/// Suffixe du fichier partiel d'un téléchargement (`rapport.pdf.avash-part`),
/// du marqueur d'un dossier en cours de téléchargement (`logs.avash-part`) et
/// du partiel d'un relais chez la cible.
///
/// Propre à Avash : `.part` est aussi celui des navigateurs, et un partiel qui
/// porterait le nom d'un vrai fichier le tronquerait, ou serait remplacé par
/// lui en plein transfert. Une entrée distante qui porte ce suffixe (ou celui
/// de la carte de reprise) est écartée d'un transfert de dossier.
pub const SUFFIXE_PARTIEL: &str = ".avash-part";

/// Suffixe de la carte de reprise, après celui du partiel.
const SUFFIXE_CARTE: &str = ".reprise";

/// Le dossier qui reçoit `local`.
fn dossier_de(local: &Path) -> &Path {
    local.parent().unwrap_or(Path::new(""))
}

/// Nom du fichier temporaire d'un téléchargement : `rapport.pdf.avash-part`.
fn chemin_partiel(local: &Path) -> PathBuf {
    let nom = local
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    if nom.len() <= NOM_MAX {
        let mut p = local.as_os_str().to_owned();
        p.push(SUFFIXE_PARTIEL);
        return PathBuf::from(p);
    }
    local.with_file_name(format!("{}{SUFFIXE_PARTIEL}", nom_court(&nom)))
}

/// Le nom le plus long, en octets, qui laisse place aux deux suffixes d'Avash :
/// les disques d'usage s'arrêtent à 255.
const NOM_MAX: usize = 255 - SUFFIXE_PARTIEL.len() - SUFFIXE_CARTE.len() - 10;

/// Huit chiffres hexadécimaux tirés de `parties`, chacune précédée de sa taille.
fn empreinte_courte(parties: &[&str]) -> String {
    use sha2::Digest as _;
    use std::fmt::Write as _;
    let mut h = sha2::Sha256::new();
    for x in parties {
        h.update((x.len() as u64).to_le_bytes());
        h.update(x.as_bytes());
    }
    h.finalize().iter().take(4).fold(String::new(), |mut s, o| {
        let _ = write!(s, "{o:02x}");
        s
    })
}

/// Un nom trop long, coupé et rendu unique par une empreinte du nom entier.
fn nom_court(nom: &str) -> String {
    let mut fin = NOM_MAX - 40;
    while !nom.is_char_boundary(fin) {
        fin -= 1;
    }
    format!("{}-{}", &nom[..fin], empreinte_courte(&[nom]))
}

/// Le nom provisoire d'un fichier distant en cours d'écriture, à côté de lui.
/// `marque` distingue deux copies de sources différentes vers le même nom.
fn partiel_distant(remote: &str, marque: &str) -> String {
    let (dossier, nom) = match remote.rfind('/') {
        Some(i) => remote.split_at(i + 1),
        None => ("", remote),
    };
    let court = if nom.len() <= NOM_MAX {
        nom.to_owned()
    } else {
        nom_court(nom)
    };
    format!("{dossier}{court}{marque}{SUFFIXE_PARTIEL}")
}

/// Les fichiers distants qu'un transfert d'ici écrit : deux envois vers le même
/// nom mêleraient leurs octets, et se diraient réussis tous les deux.
static DISTANTS_EN_COURS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashSet<(String, String)>>,
> = std::sync::LazyLock::new(std::sync::Mutex::default);

/// Retient un fichier distant le temps d'un transfert.
struct DistantReserve((String, String));

impl DistantReserve {
    fn prendre(origine: Option<&str>, remote: &str) -> Result<Self> {
        use crate::Verrou as _;
        let cle = (origine.unwrap_or_default().to_owned(), remote.to_owned());
        anyhow::ensure!(
            DISTANTS_EN_COURS.verrou().insert(cle.clone()),
            "Un autre transfert écrit déjà « {remote} » : envoi refusé pour ne pas les mêler."
        );
        Ok(Self(cle))
    }
}

impl Drop for DistantReserve {
    fn drop(&mut self) {
        use crate::Verrou as _;
        DISTANTS_EN_COURS.verrou().remove(&self.0);
    }
}

/// Le serveur n'a pas voulu créer un fichier provisoire (la session, elle, vit).
#[derive(Debug)]
struct PartielRefuse(String);

impl std::fmt::Display for PartielRefuse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Le serveur refuse le fichier provisoire {}", self.0)
    }
}

/// Le nom de cet ordinateur, pour distinguer ses fichiers provisoires de ceux
/// d'un autre ; vide s'il ne se lit pas.
fn nom_du_poste() -> String {
    ["/proc/sys/kernel/hostname", "/etc/hostname"]
        .iter()
        .find_map(|f| std::fs::read_to_string(f).ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| nom_sans_domaine(&whoami::hostname().ok()?))
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// macOS n'a ni l'un ni l'autre de ces fichiers, et une application lancée du
/// Finder, aucune de ces variables. Le nom qu'il rend suit le réseau
/// (`mac.local`, `mac.lan`) : seul son début est stable.
fn nom_sans_domaine(nom: &str) -> Option<String> {
    let court = nom.split('.').next().unwrap_or_default();
    (!court.is_empty()).then(|| court.to_owned())
}

/// Un refus qui ne vaut que pour l'élément demandé : droits, ou disparu depuis le
/// parcours. Le reste d'un dossier peut continuer, comme avec `sftp -r`.
fn refus_isole(e: &anyhow::Error) -> bool {
    use russh_sftp::protocol::StatusCode;
    e.chain().any(|c| {
        if let Some(russh_sftp::client::error::Error::Status(s)) = c.downcast_ref() {
            return matches!(
                s.status_code,
                StatusCode::PermissionDenied | StatusCode::NoSuchFile
            );
        }
        c.downcast_ref::<std::io::Error>().is_some_and(|e| {
            // Windows : fichier ou région tenus par un autre programme
            // (`ERROR_SHARING_VIOLATION`, `ERROR_LOCK_VIOLATION`).
            let tenu = cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33));
            tenu || matches!(
                e.kind(),
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::NotFound
            )
        })
    })
}

/// Les éléments d'un dossier qu'un transfert a dû laisser, et le premier refus.
#[derive(Default)]
struct Refuses(std::sync::Mutex<(Vec<String>, Option<anyhow::Error>)>);

impl Refuses {
    /// Absorbe un refus isolé : l'élément est noté et compte pour fait.
    fn absorber(&self, issue: Result<u64>, chemin: &str, suivi: &Rapporteur) -> Result<u64> {
        use crate::Verrou as _;
        match issue {
            Err(e) if refus_isole(&e) => {
                let mut g = self.0.verrou();
                g.0.push(chemin.to_owned());
                g.1.get_or_insert(e);
                drop(g);
                suivi.fini(0);
                Ok(0)
            }
            autre => autre,
        }
    }

    /// La liste, ou l'erreur quand rien n'a pu être transféré.
    fn rendre(self, transferes: usize) -> Result<Vec<String>> {
        let (mut noms, cause) = self
            .0
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let (Some(e), true) = (cause, noms.len() >= transferes) {
            return Err(avec_le_fichier(e, noms.first().map_or("", String::as_str)));
        }
        noms.sort();
        Ok(noms)
    }
}

/// Suffixe des cartes de reprise d'envoi que les versions précédentes
/// écrivaient à côté du fichier envoyé (`rapport.pdf.envoi.reprise`).
const SUFFIXE_CARTE_ENVOI_ANCIENNE: &str = ".envoi.reprise";

/// Une carte de reprise d'envoi laissée par une version précédente, à côté du
/// fichier envoyé : elle n'est jamais téléversée.
fn carte_d_envoi_ancienne(chemin: &Path) -> bool {
    chemin
        .file_name()
        .is_some_and(|n| n.to_string_lossy().ends_with(SUFFIXE_CARTE_ENVOI_ANCIENNE))
}

/// Âge au-delà duquel une carte de reprise d'envoi (`reprises-envoi/`) est
/// retirée : celle d'un envoi abandonné ne servirait plus.
const GARDE_CARTES_D_ENVOI: std::time::Duration = std::time::Duration::from_hours(30 * 24);

/// Le nom d'une carte de `reprises-envoi/` (`<sha256>.json`), ou de son
/// temporaire d'écriture laissé par un arrêt brutal (`<sha256>.json.tmp-…`).
fn nom_de_carte_d_envoi(nom: &str) -> bool {
    let (empreinte, reste) = nom.split_at_checked(64).unwrap_or(("", ""));
    empreinte.bytes().all(|o| o.is_ascii_hexdigit())
        && !empreinte.is_empty()
        && (reste == ".json" || reste.starts_with(".json.tmp-"))
}

/// Retire de `dossier` les cartes de reprise d'envoi dont la dernière
/// écriture date de plus de `garde`, sauf `sauf` (celle de l'envoi qui
/// commence). Rien d'autre n'est touché : ni un autre fichier, ni un lien, ni
/// un dossier. Rend le nombre de cartes retirées ; une erreur de lecture vaut
/// « rien à retirer ».
fn purger_cartes_d_envoi(
    dossier: &Path,
    garde: std::time::Duration,
    maintenant: std::time::SystemTime,
    sauf: Option<&Path>,
) -> usize {
    let Ok(entrees) = std::fs::read_dir(dossier) else {
        return 0;
    };
    let mut retirees = 0;
    for entree in entrees.flatten() {
        let chemin = entree.path();
        if sauf == Some(chemin.as_path())
            || !nom_de_carte_d_envoi(&entree.file_name().to_string_lossy())
        {
            continue;
        }
        // `DirEntry::metadata` ne suit pas les liens.
        let ancienne = entree.metadata().is_ok_and(|m| {
            m.is_file()
                && m.modified()
                    .ok()
                    .and_then(|t| maintenant.duration_since(t).ok())
                    .is_some_and(|age| age > garde)
        });
        if ancienne && std::fs::remove_file(&chemin).is_ok() {
            retirees += 1;
        }
    }
    retirees
}

/// Au départ d'un envoi dont la carte est `carte` : les cartes d'envois
/// abandonnés ne s'accumulent pas, celles de plus de `GARDE_CARTES_D_ENVOI`
/// sont retirées de leur dossier (hors des fils du runtime).
async fn purger_les_vieilles_cartes(carte: Option<PathBuf>) {
    let Some(carte) = carte else {
        return;
    };
    let _ = tokio::task::spawn_blocking(move || {
        carte.parent().map(|dossier| {
            purger_cartes_d_envoi(
                dossier,
                GARDE_CARTES_D_ENVOI,
                std::time::SystemTime::now(),
                Some(&carte),
            )
        })
    })
    .await;
}

/// La taille et la date d'un fichier à envoyer, refusé s'il est une carte de
/// reprise laissée par une version précédente.
async fn source_d_envoi(local: &Path) -> Result<(u64, Option<u64>)> {
    anyhow::ensure!(
        !carte_d_envoi_ancienne(local),
        "{} est une carte de reprise laissée par une version précédente d'Avash : \
         elle n'est pas envoyée.",
        local.display()
    );
    let meta = tokio::fs::metadata(local)
        .await
        .with_context(|| format!("Lecture de {}", local.display()))?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    Ok((meta.len(), mtime))
}

/// Où se range la carte de reprise de l'envoi de `local` vers `remote` chez le
/// serveur `origine` (voir [`SftpHandle::carte_d_envoi`]).
fn carte_d_envoi_depuis(origine: Option<&str>, local: &Path, remote: &str) -> Option<PathBuf> {
    use sha2::Digest as _;
    let local = std::fs::canonicalize(local).unwrap_or_else(|_| local.to_path_buf());
    let mut empreinte = sha2::Sha256::new();
    for partie in [
        origine.unwrap_or_default().as_bytes(),
        local.as_os_str().as_encoded_bytes(),
        remote.as_bytes(),
    ] {
        // Chaque partie précédée de sa longueur : pas d'ambiguïté de découpe.
        empreinte.update((partie.len() as u64).to_le_bytes());
        empreinte.update(partie);
    }
    let nom = empreinte
        .finalize()
        .iter()
        .fold(String::with_capacity(64), |mut nom, o| {
            use std::fmt::Write as _;
            let _ = write!(nom, "{o:02x}");
            nom
        });
    crate::donnees_locales::repertoire_de_base().map(|b| {
        b.join("avash")
            .join("reprises-envoi")
            .join(format!("{nom}.json"))
    })
}

/// Un nom qu'Avash dérive d'un autre pour ses partiels et ses cartes de reprise.
fn nom_derive(nom: &str) -> bool {
    nom.ends_with(SUFFIXE_PARTIEL)
        || nom
            .strip_suffix(SUFFIXE_CARTE)
            .is_some_and(|n| n.ends_with(SUFFIXE_PARTIEL))
}

/// Somme qui sature au lieu de déborder : les tailles viennent du serveur.
fn somme(tailles: impl Iterator<Item = u64>) -> u64 {
    tailles.fold(0, u64::saturating_add)
}

/// Les partiels locaux qu'un transfert de ce processus est en train d'écrire.
static PARTIELS_EN_COURS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashSet<PathBuf>>,
> = std::sync::LazyLock::new(Default::default);

/// Un partiel (ou le marqueur d'un dossier) réservé à un transfert pour sa
/// durée : un second transfert vers le même chemin est refusé au lieu d'écrire
/// dans le même fichier. La réservation tombe avec la garde.
struct PartielReserve(PathBuf);

impl PartielReserve {
    fn prendre(partiel: &Path) -> Result<Self> {
        use crate::Verrou as _;
        anyhow::ensure!(
            PARTIELS_EN_COURS.verrou().insert(partiel.to_path_buf()),
            "Un autre transfert écrit déjà dans {} : téléchargement refusé, rien n'est écrit.",
            partiel.display()
        );
        Ok(Self(partiel.to_path_buf()))
    }
}

impl Drop for PartielReserve {
    fn drop(&mut self) {
        use crate::Verrou as _;
        PARTIELS_EN_COURS.verrou().remove(&self.0);
    }
}

/// Un partiel déjà présent qui ne vient pas de ce téléchargement : on ne le
/// tronque pas.
fn partiel_etranger(partiel: &Path) -> anyhow::Error {
    anyhow!(
        "{} existe déjà et ne vient pas de ce téléchargement : il n'est pas écrasé. \
         Supprimez-le ou déplacez-le pour télécharger ce fichier.",
        partiel.display()
    )
}

/// Ouvre le partiel d'un téléchargement qui part de zéro. Il est créé s'il
/// n'existe pas ; s'il existe, il n'est vidé que s'il vient d'un essai
/// précédent de ce même téléchargement (`a_nous` : sa carte de reprise, ou le
/// marqueur de son dossier, le dit), et refusé sinon. Jamais un fichier étranger
/// n'est tronqué.
///
/// Il n'est lisible que de son propriétaire : un fichier privé ne se lit pas par
/// d'autres, même le temps du transfert, même s'il s'interrompt.
async fn partiel_neuf(partiel: &Path, a_nous: bool) -> Result<tokio::fs::File> {
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    options.mode(0o600);
    if a_nous {
        // Un lien posé là depuis ne se suit pas : il se retire.
        if tokio::fs::symlink_metadata(partiel)
            .await
            .is_ok_and(|m| m.is_symlink())
        {
            let _ = tokio::fs::remove_file(partiel).await;
        }
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    let fichier = options.open(partiel).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            partiel_etranger(partiel)
        } else {
            anyhow!(e).context(format!("Création local {}", partiel.display()))
        }
    })?;
    if a_nous {
        fermer_aux_autres(partiel).await;
    }
    Ok(fichier)
}

/// Un partiel laissé par une version précédente était lisible par tous.
#[cfg_attr(not(unix), allow(clippy::unused_async))]
async fn fermer_aux_autres(partiel: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = tokio::fs::set_permissions(partiel, std::fs::Permissions::from_mode(0o600)).await;
    }
    #[cfg(not(unix))]
    let _ = partiel;
}

/// Les droits que prend un fichier neuf dans `dossier` (umask, ACL par défaut).
/// Le partiel naît fermé et ne les dit plus : ils se lisent sur un fichier vide,
/// aussitôt retiré.
#[cfg_attr(not(unix), allow(clippy::unused_async))]
async fn droits_d_un_fichier_neuf(dossier: &Path) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        static RANG: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let rang = RANG.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let essai = dossier.join(format!(
            ".droits-{}-{rang}{SUFFIXE_PARTIEL}",
            std::process::id()
        ));
        tokio::task::spawn_blocking(move || {
            let f = std::fs::File::create_new(&essai).ok()?;
            let droits = f.metadata().map(|m| m.permissions().mode() & 0o777);
            let _ = std::fs::remove_file(&essai);
            droits.ok()
        })
        .await
        .ok()
        .flatten()
    }
    #[cfg(not(unix))]
    {
        let _ = dossier;
        None
    }
}

/// D'où part un partiel, et ce qu'on fait du fichier rendu.
#[derive(Debug, Clone, Copy, Default)]
struct Promotion {
    /// Le partiel est dans un dossier dont le marqueur est le nôtre : même sans
    /// carte de reprise (petit fichier, arrêt brutal), il est à nous.
    a_nous: bool,
    /// Les droits que l'umask donne ici (voir [`droits_d_un_fichier_neuf`]).
    /// Inconnus, le fichier reste à son seul propriétaire.
    #[cfg_attr(not(unix), allow(dead_code))]
    ici: Option<u32>,
    /// Date de modification à poser sur le fichier (celle du serveur), pour
    /// qu'une reprise de dossier reconnaisse un fichier déjà arrivé.
    date: Option<u64>,
    /// Ses droits chez le serveur : une clé privée ne devient pas lisible par
    /// tous, un script reste exécutable.
    #[cfg_attr(not(unix), allow(dead_code))]
    droits: Option<u32>,
}

/// Donne à un fichier reçu les droits du serveur, dans ce que l'umask du poste
/// permet : les bits d'exécution suivent ceux de lecture. Un échec est sans
/// conséquence.
#[cfg(unix)]
async fn ouvrir_comme(chemin: &Path, ici: u32, droits: Option<u32>) {
    use std::os::unix::fs::PermissionsExt as _;
    let permis = ici | ((ici & 0o444) >> 2);
    let voulu = droits.map_or(ici, |d| (d | 0o600) & permis);
    let _ = tokio::fs::set_permissions(chemin, std::fs::Permissions::from_mode(voulu)).await;
}

/// Un dossier incomplet garde sa marque : le relancer le complète.
async fn demarquer_si_complet(marque: &Path, refuses: &[String]) {
    if refuses.is_empty() {
        let _ = tokio::fs::remove_file(marque).await;
    }
}

/// Pose la date du serveur sur un fichier local. Un échec ne coûte qu'une
/// reprise moins économe : il est journalisé, pas propagé.
async fn dater(chemin: &Path, mtime: u64) {
    let p = chemin.to_path_buf();
    let issue = tokio::task::spawn_blocking(move || {
        std::fs::OpenOptions::new()
            .write(true)
            .open(&p)?
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime))
    })
    .await;
    if !matches!(issue, Ok(Ok(()))) {
        tracing::warn!("Date de {} non posée : {issue:?}", chemin.display());
    }
}

/// Promeut le partiel complet sur sa cible définitive ; si le renommage échoue,
/// garde le partiel et le dit dans l'erreur.
///
/// Un fichier déjà présent sous le nom final n'est pas remplacé (sauf
/// `remplacer`) : un téléchargement ne remplace jamais un fichier existant, et
/// deux noms distants qu'un disque insensible à la casse confond ne
/// s'écrasent pas en silence. L'interface choisit déjà un nom libre ; ceci est
/// le filet du cœur.
///
/// Sous Windows, le remplacement échoue si la cible est ouverte ailleurs sans
/// `FILE_SHARE_DELETE` ou porte l'attribut lecture seule. Le transfert est
/// pourtant complet dans le partiel : on le pointe sans le supprimer, pour
/// qu'aucune donnée ne soit perdue. Le message n'est pas réservé à
/// `cfg(windows)` : tout échec de renommage laisse bien le partiel, ce qui le
/// rend vérifiable sous Unix (cible qui est un répertoire).
async fn promouvoir_partiel(partiel: &Path, local: &Path, promotion: Promotion) -> Result<()> {
    if let Some(mtime) = promotion.date {
        dater(partiel, mtime).await;
    }
    #[cfg(unix)]
    if let Some(ici) = promotion.ici {
        ouvrir_comme(partiel, ici, promotion.droits).await;
    }
    if tokio::fs::symlink_metadata(local).await.is_ok() {
        anyhow::bail!(
            "{} existe déjà sur le disque local : il n'est pas remplacé (le fichier \
             complet est dans {})",
            local.display(),
            partiel.display()
        );
    }
    tokio::fs::rename(partiel, local).await.with_context(|| {
        format!(
            "Renommage vers {} (le fichier complet est dans {})",
            local.display(),
            partiel.display()
        )
    })
}

use super::ssh::AvashSession;

#[derive(Debug, Clone, Serialize)]
pub struct SftpEntry {
    pub name: String,
    pub is_dir: bool,
    /// Fichier régulier ? Distinct de `!is_dir` : un lien symbolique et un
    /// fichier spécial ne sont ni l'un ni l'autre. `parcourir` s'en sert pour
    /// écarter ces entrées d'un transfert récursif.
    pub is_file: bool,
    pub size: u64,
    pub modified: Option<u64>,
    /// Type et droits POSIX (`st_mode`), si le serveur les donne.
    pub mode: Option<u32>,
}

type Drapeau = std::sync::Arc<std::sync::atomic::AtomicBool>;

/// Le flux d'un canal SFTP, qui retient qu'il est tombé : russh-sftp n'en dit
/// rien avant la prochaine requête, qui échoue comme toutes les suivantes.
struct FluxSuivi<S> {
    flux: S,
    mort: Drapeau,
}

/// russh-sftp lâche le flux quand il renonce (paquet illisible) : plus personne ne
/// le lira.
impl<S> Drop for FluxSuivi<S> {
    fn drop(&mut self) {
        self.mort.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl<S: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for FluxSuivi<S> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let avant = buf.filled().len();
        let lu = std::pin::Pin::new(&mut self.flux).poll_read(cx, buf);
        let fini = match &lu {
            std::task::Poll::Ready(Ok(())) => buf.filled().len() == avant && buf.remaining() > 0,
            std::task::Poll::Ready(Err(_)) => true,
            std::task::Poll::Pending => false,
        };
        if fini {
            self.mort.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        lu
    }
}

impl<S: tokio::io::AsyncWrite + Unpin> tokio::io::AsyncWrite for FluxSuivi<S> {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.flux).poll_write(cx, buf)
    }
    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.flux).poll_flush(cx)
    }
    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.flux).poll_shutdown(cx)
    }
}

/// Handle SFTP vivant : le front liste et transfère via ces commandes.
///
/// Possède la session SSH mère quand il l'a reçue (`open`) ; avec `open_on`,
/// elle reste à l'appelant, qui doit la garder vivante.
pub struct SftpHandle {
    pub sftp: SftpSession,
    /// Levé quand le canal tombe (voir [`SftpHandle::mort`]).
    mort: Drapeau,
    _session: Option<AvashSession>,
    /// Budget d'octets de lecture en vol de cette session (`BUDGET_LECTURES`).
    lectures: tokio::sync::Semaphore,
    /// Le serveur derrière cette session (compte, adresse, port, alias de clé
    /// et rebonds), que l'interface pose : une carte de reprise ou le marqueur
    /// d'un dossier ne valent que pour le même serveur et le même chemin distant.
    origine: std::sync::OnceLock<String>,
    /// Son nom dans les reprises d'une version précédente, s'il est sûr.
    ancienne_origine: std::sync::OnceLock<String>,
    /// Les fichiers provisoires qu'un serveur a refusé de retirer.
    restes: std::sync::Mutex<Vec<String>>,
    /// Ce serveur ne renomme pas : un nom provisoire n'y servirait qu'à envoyer
    /// deux fois, et resterait là.
    sans_renommage: std::sync::atomic::AtomicBool,
}

impl SftpHandle {
    /// Ouvre le sous-système SFTP sur une session (consommée, gardée vivante).
    pub async fn open(mut session: AvashSession) -> Result<Self> {
        let (sftp, mort) = Self::sous_systeme(&mut session).await?;
        Ok(Self {
            sftp,
            mort,
            _session: Some(session),
            lectures: tokio::sync::Semaphore::new(BUDGET_LECTURES),
            origine: std::sync::OnceLock::new(),
            ancienne_origine: std::sync::OnceLock::new(),
            restes: std::sync::Mutex::default(),
            sans_renommage: std::sync::atomic::AtomicBool::default(),
        })
    }

    /// Nomme le serveur de cette session, une fois. Sans origine, une reprise ne
    /// se fie qu'au chemin distant.
    pub fn poser_origine(&self, origine: String) {
        let _ = self.origine.set(origine);
    }

    /// Le nom que ce serveur portait dans les reprises d'une version précédente :
    /// à ne donner que s'il ne peut désigner aucun autre serveur.
    pub fn poser_ancienne_origine(&self, origine: String) {
        let _ = self.ancienne_origine.set(origine);
    }

    /// Une carte ou un marqueur est-il de ce serveur, sous son nom ou sous
    /// l'ancien ?
    fn est_d_ici(&self, est_de: impl Fn(Option<&str>) -> bool) -> bool {
        est_de(self.origine()) || self.ancienne_origine.get().is_some_and(|a| est_de(Some(a)))
    }

    fn origine(&self) -> Option<&str> {
        self.origine.get().map(String::as_str)
    }

    /// Où se range la carte de reprise de l'envoi de `local` vers `remote` :
    /// dans les données locales d'Avash (`reprises-envoi`), sous une empreinte
    /// SHA-256 du serveur, du chemin local et du chemin distant. Jamais dans
    /// l'arbre envoyé, que la relance repartirait. `None` sans répertoire de
    /// données : l'envoi se fait alors sans reprise.
    #[must_use]
    pub fn carte_d_envoi(&self, local: &Path, remote: &str) -> Option<PathBuf> {
        carte_d_envoi_depuis(self.origine(), local, remote)
    }

    /// Un envoi commencé avec une version précédente a sa carte sous l'ancien nom
    /// du serveur : elle prend le nouveau. Un échec ne coûte que la reprise.
    async fn adopter_l_ancienne_carte(&self, local: &Path, remote: &str, carte: &Path) {
        let ancienne = self.ancienne_origine.get().map(String::as_str);
        if ancienne.is_none() || carte.exists() {
            return;
        }
        if let Some(a) = carte_d_envoi_depuis(ancienne, local, remote) {
            let _ = tokio::fs::rename(a, carte).await;
        }
    }

    /// La carte de reprise d'un téléchargement de `remote`, si elle est là et
    /// vient bien de lui (même serveur, même chemin distant).
    async fn carte_a_nous(&self, carte: &Path, remote: &str) -> Option<Reprise> {
        Reprise::lire_async(carte)
            .await
            .filter(|r| self.est_d_ici(|o| r.est_de(o, remote)))
    }

    /// Ce qu'est `local` pour un téléchargement de `remote` (un `dossier` ou
    /// un fichier) depuis ce serveur : libre, à reprendre (partiel ou dossier
    /// laissé par un essai précédent du même téléchargement), ou pris.
    ///
    /// L'interface s'en sert pour choisir la cible : un nom pris glisse à
    /// `nom (2)`, un nom à reprendre est réutilisé, pour que la reprise
    /// retombe sur ses partiels.
    #[must_use]
    pub fn etat_cible(&self, local: &Path, remote: &str, dossier: bool) -> EtatCible {
        use crate::Verrou as _;
        let partiel = chemin_partiel(local);
        if PARTIELS_EN_COURS.verrou().contains(&partiel) {
            return EtatCible::Prise;
        }
        let existe = |p: &Path| std::fs::symlink_metadata(p).is_ok();
        if dossier {
            let a_nous = MarqueDossier::lire(&partiel)
                .is_some_and(|m| self.est_d_ici(|o| m.est_de(o, remote)));
            return match (existe(local), existe(&partiel)) {
                (_, true) if a_nous => EtatCible::Reprendre,
                (false, false) => EtatCible::Libre,
                _ => EtatCible::Prise,
            };
        }
        let carte = chemin_reprise(&partiel);
        let a_nous = Reprise::lire(&carte).is_some_and(|r| self.est_d_ici(|o| r.est_de(o, remote)));
        if existe(local) || ((existe(&partiel) || existe(&carte)) && !a_nous) {
            EtatCible::Prise
        } else if a_nous {
            EtatCible::Reprendre
        } else {
            EtatCible::Libre
        }
    }

    /// Ouvre le sous-système SFTP sur un canal supplémentaire d'une session
    /// qui reste à l'appelant (celle du terminal, typiquement). Pas de seconde
    /// connexion ni de seconde authentification : le protocole multiplexe les
    /// canaux, et le serveur ne voit qu'une session. Le canal vit tant que la
    /// session vit.
    pub async fn open_on(session: &mut AvashSession) -> Result<Self> {
        let (sftp, mort) = Self::sous_systeme(session).await?;
        Ok(Self {
            sftp,
            mort,
            _session: None,
            lectures: tokio::sync::Semaphore::new(BUDGET_LECTURES),
            origine: std::sync::OnceLock::new(),
            ancienne_origine: std::sync::OnceLock::new(),
            restes: std::sync::Mutex::default(),
            sans_renommage: std::sync::atomic::AtomicBool::default(),
        })
    }

    /// Le canal est-il tombé (`sftp-server` tué, paquet illisible) ? Plus rien
    /// n'y passera : il faut en ouvrir un autre.
    #[must_use]
    pub fn mort(&self) -> bool {
        self.mort.load(std::sync::atomic::Ordering::Relaxed)
    }

    async fn sous_systeme(session: &mut AvashSession) -> Result<(SftpSession, Drapeau)> {
        let channel = session.open_sftp_channel().await?;
        // Une lecture à la fois par fichier, seize écritures en vol.
        //
        // Lectures : le parallélisme est déjà fait ici, par bandes, et la
        // reprise repose sur la carte des bandes reçues. La lecture anticipée
        // de russh-sftp ferait déborder une bande sur la suivante et laisserait,
        // après une annulation, des requêtes en vol qui feraient expirer la
        // suivante.
        //
        // Écritures : seize en vol (le défaut de russh-sftp 4) ; une seule
        // limiterait l'envoi à 64 Kio par aller-retour. La reprise d'un envoi
        // n'inscrit sa carte qu'après un `flush`, qui attend tous les accusés :
        // une erreur en plein envoi ne perd que des écritures que la carte ne
        // promettait pas. Test `un_envoi_sous_latence_garde_plusieurs_ecritures_en_vol`.
        //
        // Taille des écritures : russh-sftp 4 préfère 32 Kio par paquet ; on
        // aligne la préférence sur la taille maximale du paquet, le serveur
        // restant maître par `limits@openssh.com` ; les blocs font 64 Kio
        // (`CHUNK`).
        let defaut = russh_sftp::client::Config::default();
        let reglages = russh_sftp::client::Config {
            max_concurrent_reads: 1,
            max_concurrent_writes: ECRITURES_EN_VOL,
            max_write_packet_len: defaut.max_packet_len,
            request_timeout_secs: DELAI_REQUETE_S,
            ..defaut
        };
        let mort = Drapeau::default();
        let flux = FluxSuivi {
            flux: channel.into_stream(),
            mort: mort.clone(),
        };
        let sftp = SftpSession::new_with_config(flux, reglages)
            .await
            .context("Ouverture sous-système SFTP")?;
        Ok((sftp, mort))
    }

    /// Prend sur le budget de la session de quoi lire `octets` en une requête
    /// (voir `BUDGET_LECTURES`) ; la part revient au budget quand la garde
    /// tombe, une fois la lecture rendue. Un appel à `read` sur un `File` de
    /// russh-sftp émet au plus une requête : la garde la couvre donc entière.
    /// Le sémaphore n'est jamais fermé ; s'il l'était, on lirait sans budget
    /// plutôt que d'échouer.
    async fn avant_lecture(&self, octets: u64) -> Option<tokio::sync::SemaphorePermit<'_>> {
        let part = usize::try_from(octets).map_or(LECTURE_MAX, |o| o.clamp(1, LECTURE_MAX));
        self.lectures
            .acquire_many(u32::try_from(part).unwrap_or(u32::MAX))
            .await
            .ok()
    }

    /// Liste un répertoire distant.
    pub async fn list(&self, path: &str) -> Result<Vec<SftpEntry>> {
        let entries = self
            .sftp
            .read_dir(path)
            .await
            .with_context(|| format!("Lecture répertoire distant {path}"))?;
        Ok(entries
            .into_iter()
            .map(|e| {
                let m = e.metadata();
                SftpEntry {
                    name: e.file_name(),
                    is_dir: e.file_type().is_dir(),
                    is_file: e.file_type().is_file(),
                    size: m.len(),
                    modified: m.mtime.map(u64::from),
                    mode: m.permissions,
                }
            })
            .collect())
    }

    /// Télécharge un fichier distant → local.
    pub async fn download(&self, remote: &str, local: &Path) -> Result<u64> {
        self.download_with(remote, local, |_, _| {}).await
    }

    /// Téléverse un fichier local → distant.
    pub async fn upload(&self, local: &Path, remote: &str) -> Result<u64> {
        self.upload_with(local, remote, |_, _| {}).await
    }

    /// Téléchargement avec progression : `progress(octets_faits, total)`.
    /// `total` vaut 0 si le serveur ne donne pas la taille.
    ///
    /// Le transfert passe par un partiel voisin (`SUFFIXE_PARTIEL`), renommé
    /// une fois complet : `File::create` tronquerait la cible, et une coupure
    /// laisserait à sa place un fichier tronqué portant le bon nom. Tant que le
    /// transfert n'a pas abouti, la cible n'est pas touchée, et un fichier déjà
    /// présent sous le nom final n'est pas remplacé.
    pub async fn download_with(
        &self,
        remote: &str,
        local: &Path,
        progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        cible_locale_nommable(local, cfg!(windows))?;
        let total = self.sftp.metadata(remote).await.map_or(0, |m| m.len());
        let promotion = Promotion {
            ici: droits_d_un_fichier_neuf(dossier_de(local)).await,
            ..Promotion::default()
        };
        self.telecharger_connu(remote, local, total, None, promotion, progress)
            .await
    }

    /// [`download_with`](Self::download_with) sur un fichier dont la taille
    /// est déjà lue (0 : inconnue), annulable entre deux blocs. Évite de relire
    /// les attributs, un aller-retour de plus par fichier.
    ///
    /// Le partiel est réservé à ce transfert pour sa durée (deux
    /// téléchargements vers le même chemin n'écrivent jamais dans le même
    /// fichier) et n'est créé que s'il n'existe pas, ou s'il vient d'un essai
    /// précédent de ce même téléchargement (`partiel_neuf`).
    async fn telecharger_connu(
        &self,
        remote: &str,
        local: &Path,
        total: u64,
        annulation: Option<&Annulation>,
        promotion: Promotion,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        let partiel = chemin_partiel(local);
        let _reserve = PartielReserve::prendre(&partiel)?;
        // Une carte à nous : un essai précédent de ce téléchargement, quand le
        // fichier était plus gros. Son partiel peut repartir de zéro.
        let carte = chemin_reprise(&partiel);
        let a_nous = self.carte_a_nous(&carte, remote).await.is_some();
        let mut local_file = partiel_neuf(&partiel, a_nous || promotion.a_nous).await?;
        if a_nous {
            let _ = tokio::fs::remove_file(&carte).await;
        }
        // Taille connue et fichier assez gros : on lit en bandes parallèles.
        if total > (2 * CHUNK) as u64 {
            drop(local_file);
            let recu = self
                .telecharger_en_bandes(remote, &partiel, total, &mut progress)
                .await;
            return match recu {
                Ok(n) => {
                    promouvoir_partiel(&partiel, local, promotion).await?;
                    Ok(n)
                }
                Err(e) => {
                    let _ = tokio::fs::remove_file(&partiel).await;
                    Err(e)
                }
            };
        }
        // Le descripteur distant n'est ouvert qu'ici : le chemin en bandes
        // ouvre les siens, et l'ouvrir plus tôt coûterait un aller-retour.
        let ouvert = self
            .sftp
            .open(remote)
            .await
            .with_context(|| format!("Ouverture distant {remote}"));
        let mut remote_file = match ouvert {
            Ok(f) => f,
            Err(e) => {
                drop(local_file);
                let _ = tokio::fs::remove_file(&partiel).await;
                return Err(e);
            }
        };
        let mut buf = vec![0u8; CHUNK];
        let mut done = 0u64;
        // Une taille connue borne ce que le serveur rendra ; inconnue, une
        // requête entière.
        let part = if total > 0 { total } else { LECTURE_MAX as u64 };
        let issue = async {
            loop {
                verifier(annulation)?;
                let garde = self.avant_lecture(part).await;
                let n = remote_file
                    .read(&mut buf)
                    .await
                    .context("Lecture distante")?;
                drop(garde);
                if n == 0 {
                    break;
                }
                local_file
                    .write_all(&buf[..n])
                    .await
                    .context("Écriture locale")?;
                done += n as u64;
                progress(done, total.max(done));
            }
            local_file.flush().await.context("Vidage local")?;
            anyhow::Ok(())
        }
        .await;
        drop(local_file);
        // Un transfert interrompu n'a pas à laisser de trace : ni fichier
        // tronqué à la place de la cible, ni `.part` orphelin.
        if let Err(e) = issue {
            let _ = tokio::fs::remove_file(&partiel).await;
            return Err(e);
        }
        // Un fichier distant rétréci pendant la lecture (journal en rotation)
        // atteint un EOF propre plus tôt : sans ce contrôle, le préfixe serait
        // promu sur la cible, transfert annoncé réussi. On ne contrôle qu'une
        // taille connue (`total > 0`) et on n'exige que `done >= total` : un
        // fichier qui GROSSIT pendant la lecture reste un transfert complet.
        // Le `drop(local_file)` a déjà eu lieu : le `.part` peut être supprimé
        // même sous Windows.
        if total > 0 && done < total {
            let _ = tokio::fs::remove_file(&partiel).await;
            anyhow::bail!(
                "Transfert incomplet : {done} octets reçus sur {total} annoncés \
                 (le fichier distant a changé pendant le transfert)."
            );
        }
        promouvoir_partiel(&partiel, local, promotion).await?;
        Ok(done)
    }

    /// Téléchargement en bandes parallèles.
    ///
    /// `File` de russh-sftp n'émet **qu'une** requête `SSH_FXP_READ` à la fois
    /// et attend sa réponse : le débit descendant plafonnerait à
    /// `CHUNK / aller-retour`. La montée, elle, est pipelinée par la
    /// bibliothèque (`ECRITURES_EN_VOL` écritures en vol par fichier).
    ///
    /// Gain mesuré contre un `internal-sftp` d'OpenSSH sur 8 Mio
    /// (`examples/sftp_probe.rs`, latence introduite par un relais) : environ
    /// 6 à 7 × entre 10 et 60 ms d'aller-retour, ~2 × à faible latence.
    ///
    /// Faute d'API publique pour empiler des lectures sur un même descripteur,
    /// on ouvre plusieurs descripteurs sur le même chemin (licite, et bien en
    /// deçà de la limite d'un serveur OpenSSH) et chacun lit sa bande, à son
    /// propre décalage. Les écritures locales ne se recouvrent pas : chaque
    /// bande a son propre descripteur local et son propre intervalle, donc
    /// aucun verrou.
    async fn telecharger_en_bandes(
        &self,
        remote: &str,
        partiel: &Path,
        total: u64,
        progress: &mut impl FnMut(u64, u64),
    ) -> Result<u64> {
        // Le partiel est déjà créé, vide (`telecharger_connu`) : les bandes y
        // écrivent chacune à son décalage.
        //
        // La progression appartient à l'appelant et n'est pas partageable : les
        // bandes annoncent leur avancement, cette tâche-ci le rapporte.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
        let mut travaux = Vec::new();
        for (debut, fin) in bandes(total) {
            travaux.push(self.une_bande(remote, partiel, debut, fin, tx.clone()));
        }
        drop(tx); // sans quoi la boucle d'annonce n'aurait pas de fin

        let annonces = async {
            let mut fait = 0u64;
            while let Some(n) = rx.recv().await {
                fait += n;
                progress(fait, total);
            }
            fait
        };
        let (issues, fait) = tokio::join!(futures::future::join_all(travaux), annonces);
        for issue in issues {
            issue?;
        }
        // Une bande qui tombe sur une fin de fichier prématurée sort de sa
        // boucle sans erreur : le fichier distant a rétréci en cours de route.
        // Sans ce contrôle, le `.part`, écrit à des décalages disjoints,
        // contiendrait des **zéros au milieu** et serait promu sur la cible.
        anyhow::ensure!(
            fait == total,
            "Transfert incomplet : {fait} octets reçus sur {total} annoncés \
             (le fichier distant a changé pendant le transfert)."
        );
        Ok(fait)
    }

    /// Lit `[debut, fin)` du fichier distant et l'écrit au même décalage local.
    async fn une_bande(
        &self,
        remote: &str,
        partiel: &Path,
        debut: u64,
        fin: u64,
        tx: tokio::sync::mpsc::UnboundedSender<u64>,
    ) -> Result<()> {
        use tokio::io::AsyncSeekExt as _;
        let mut distant = self
            .sftp
            .open(remote)
            .await
            .with_context(|| format!("Ouverture distant {remote}"))?;
        distant
            .seek(std::io::SeekFrom::Start(debut))
            .await
            .context("Positionnement distant")?;
        let mut local = tokio::fs::OpenOptions::new()
            .write(true)
            .open(partiel)
            .await
            .with_context(|| format!("Ouverture local {}", partiel.display()))?;
        local
            .seek(std::io::SeekFrom::Start(debut))
            .await
            .context("Positionnement local")?;

        let mut buf = vec![0u8; CHUNK];
        let mut reste = fin - debut;
        while reste > 0 {
            let vise = usize::try_from(reste.min(CHUNK as u64)).unwrap_or(CHUNK);
            let garde = self.avant_lecture(LECTURE_MAX as u64).await;
            let n = distant
                .read(&mut buf[..vise])
                .await
                .context("Lecture distante")?;
            drop(garde);
            if n == 0 {
                break; // le fichier a rétréci depuis la lecture de sa taille
            }
            local
                .write_all(&buf[..n])
                .await
                .context("Écriture locale")?;
            reste -= n as u64;
            let _ = tx.send(n as u64);
        }
        local.flush().await.context("Vidage local")?;
        Ok(())
    }

    /// Téléversement avec progression.
    pub async fn upload_with(
        &self,
        local: &Path,
        remote: &str,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        let mut local_file = tokio::fs::File::open(local)
            .await
            .with_context(|| format!("Ouverture local {}", local.display()))?;
        let attributs = local_file.metadata().await;
        let total = attributs.as_ref().map_or(0, std::fs::Metadata::len);
        let mut remote_file = self
            .creer(remote, attributs.ok().and_then(|m| droits_locaux(&m)))
            .await?;
        let mut buf = vec![0u8; CHUNK];
        let mut done = 0u64;
        loop {
            let n = local_file.read(&mut buf).await.context("Lecture locale")?;
            if n == 0 {
                break;
            }
            remote_file
                .write_all(&buf[..n])
                .await
                .context("Écriture distante")?;
            done += n as u64;
            progress(done, total.max(done));
        }
        remote_file.shutdown().await.context("Fermeture distante")?;
        // Même règle que `download_with` : un fichier local tronqué pendant
        // l'envoi atteint un EOF plus tôt, et le distant recevrait un fichier
        // court annoncé réussi. Taille connue (`total > 0`) et `done >= total`
        // toléré (un fichier local qui grossit reste complet).
        if total > 0 && done < total {
            anyhow::bail!(
                "Envoi incomplet : {done} octets envoyés sur {total} (le fichier local a changé pendant l'envoi)."
            );
        }
        Ok(done)
    }

    /// Chemin absolu correspondant à `path` (`.` → home au login).
    /// En cas d'échec, rend `path` inchangé : mieux vaut tenter la liste que
    /// bloquer l'ouverture du panneau.
    pub async fn realpath(&self, path: &str) -> String {
        self.sftp
            .canonicalize(path)
            .await
            .unwrap_or_else(|_| path.to_string())
    }

    pub async fn mkdir(&self, path: &str) -> Result<()> {
        self.sftp
            .create_dir(path)
            .await
            .with_context(|| format!("Création du dossier {path}"))
    }

    /// Supprime un fichier, ou un dossier **vide** (`is_dir`). Un dossier
    /// plein est refusé par le serveur : on ne fait pas de `rm -rf` implicite.
    pub async fn remove(&self, path: &str, is_dir: bool) -> Result<()> {
        if is_dir {
            self.sftp
                .remove_dir(path)
                .await
                .with_context(|| format!("Suppression du dossier {path} (doit être vide)"))
        } else {
            self.sftp
                .remove_file(path)
                .await
                .with_context(|| format!("Suppression de {path}"))
        }
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<()> {
        self.sftp
            .rename(from, to)
            .await
            .with_context(|| format!("Renommage {from} → {to}"))
    }

    pub async fn close(self) -> Result<()> {
        self.sftp.close().await.map_err(|e| anyhow!(e))
    }
}

// ---------- Transferts : dossiers, reprise, bandes montantes, annulation, relais ----------

/// Annulation coopérative d'un transfert : l'interface la lève, les boucles la
/// lisent entre deux blocs. Ce qui est déjà écrit reste en place, avec sa carte
/// de reprise.
pub type Annulation = std::sync::Arc<std::sync::atomic::AtomicBool>;

/// Où en est un transfert qui peut porter plusieurs fichiers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Avancement {
    /// Le fichier en cours (chemin relatif à la racine du transfert).
    pub fichier: String,
    /// Octets faits et total, tous fichiers confondus.
    pub fait: u64,
    pub total: u64,
    /// Fichiers terminés et nombre de fichiers (les dossiers ne comptent pas).
    pub termines: usize,
    pub nombre: usize,
}

/// Une entrée d'un parcours distant, relative à la racine parcourue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntreeDistante {
    pub chemin: String,
    pub dossier: bool,
    pub taille: u64,
    /// Date de modification lue dans le `READDIR` : avec la taille, de quoi
    /// valider une carte de reprise sans relire les attributs.
    pub mtime: Option<u64>,
    /// Droits, si le serveur les donne.
    pub droits: Option<u32>,
}

/// Nombre d'entrées qu'un parcours accepte : un serveur peut annoncer une
/// arborescence sans fin (lien qui boucle), on s'arrête et on le dit.
const ENTREES_MAX: usize = 100_000;

/// Message de l'erreur d'annulation, que l'interface reconnaît.
pub const ANNULE: &str = "Transfert annulé.";

/// L'annulation, reconnue à son type : le texte d'une erreur porte des noms de
/// fichiers, qui peuvent dire la même chose.
#[derive(Debug)]
struct Annule;

impl std::fmt::Display for Annule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(ANNULE)
    }
}

impl std::error::Error for Annule {}

/// L'erreur d'un transfert que l'utilisateur annule.
pub(crate) fn annule() -> anyhow::Error {
    anyhow::Error::new(Annule)
}

/// Fichiers d'un dossier transférés à la fois.
///
/// Un petit fichier coûte plusieurs allers-retours strictement séquentiels :
/// les passer un à un ferait dépendre un dossier de petits fichiers de la
/// latence, quel que soit le débit. Seize petits fichiers sont en vol ; un gros
/// fichier (en bandes) compte pour `PLACES_GROS_FICHIER`, si bien que quatre
/// gros au plus restent de front : leurs lectures se partagent de toute façon
/// le budget de la session (`BUDGET_LECTURES`), et seize fois huit bandes
/// ouvriraient cent vingt-huit descripteurs chez le serveur pour rien.
const FICHIERS_EN_VOL: usize = 16;

/// Places qu'un gros fichier (plus de deux blocs, donc en bandes ou en
/// reprise) prend parmi les `FICHIERS_EN_VOL` d'un dossier.
const PLACES_GROS_FICHIER: u32 = 4;

/// Places qu'un fichier de `taille` octets prend dans un dossier.
fn places_pour(taille: u64) -> u32 {
    if taille > (2 * CHUNK) as u64 {
        PLACES_GROS_FICHIER
    } else {
        1
    }
}

/// Ce qu'un fichier en vol rapporte à la boucle qui tient la progression.
enum Nouvelle {
    /// Octets de plus pour ce fichier, depuis sa dernière annonce.
    Octets(String, u64),
    /// Fichier terminé ; porte le reliquat entre les annonces et le total rendu.
    Fini(String, u64),
}

/// Traduit l'avancement cumulé d'un fichier (ce que rapportent les transferts
/// d'un fichier) en écarts pour la boucle commune du dossier.
struct Rapporteur {
    nom: String,
    vu: std::sync::atomic::AtomicU64,
    tx: tokio::sync::mpsc::UnboundedSender<Nouvelle>,
}

impl Rapporteur {
    fn nouveau(nom: String, tx: tokio::sync::mpsc::UnboundedSender<Nouvelle>) -> Self {
        Self {
            nom,
            vu: std::sync::atomic::AtomicU64::new(0),
            tx,
        }
    }

    fn avance(&self, cumul: u64) {
        let avant = self
            .vu
            .fetch_max(cumul, std::sync::atomic::Ordering::Relaxed);
        if cumul > avant {
            let _ = self
                .tx
                .send(Nouvelle::Octets(self.nom.clone(), cumul - avant));
        }
    }

    fn fini(&self, n: u64) {
        let vu = self.vu.load(std::sync::atomic::Ordering::Relaxed);
        let _ = self
            .tx
            .send(Nouvelle::Fini(self.nom.clone(), n.saturating_sub(vu)));
    }
}

/// Le texte d'une erreur de transfert, causes comprises. Celui d'une annulation,
/// et de rien d'autre, est [`ANNULE`] : l'interface la reconnaît ainsi.
#[must_use]
pub fn erreur_de_transfert(e: &anyhow::Error) -> String {
    if est_annule(e) {
        ANNULE.to_owned()
    } else {
        format!("{e:#}")
    }
}

/// L'erreur est-elle (au fond) une annulation ?
fn est_annule(e: &anyhow::Error) -> bool {
    e.is::<Annule>()
}

/// Ce qu'un fichier en vol rend en erreur : l'annulation telle quelle (que
/// l'interface reconnaît), toute autre erreur avec le nom du fichier.
fn avec_le_fichier(e: anyhow::Error, nom: &str) -> anyhow::Error {
    if est_annule(&e) {
        annule()
    } else {
        e.context(nom.to_owned())
    }
}

/// Transfère les `fichiers` d'un dossier, `FICHIERS_EN_VOL` à la fois, et tient
/// la progression commune.
///
/// Chaque fichier reçoit un drapeau d'arrêt levé à la première erreur, ou dès
/// que l'utilisateur annule : ceux qui sont en vol s'arrêtent à leur prochain
/// bloc et nettoient derrière eux (partiel retiré, ou gardé avec sa carte de
/// reprise pour un gros fichier), ceux qui n'étaient pas partis ne partent pas.
/// On attend qu'ils aient tous rendu la main avant de répondre, et l'erreur
/// rendue est la vraie cause, pas l'« annulé » des fichiers qu'elle a arrêtés.
async fn en_vol<T, F, Fut>(
    fichiers: Vec<(T, u32)>,
    total: u64,
    annulation: Option<&Annulation>,
    mut progress: impl FnMut(Avancement),
    un_fichier: F,
) -> Result<u64>
where
    F: Fn(T, Annulation, tokio::sync::mpsc::UnboundedSender<Nouvelle>) -> Fut,
    Fut: std::future::Future<Output = Result<u64>>,
{
    use futures::StreamExt as _;
    use std::sync::atomic::Ordering::Relaxed;
    verifier(annulation)?;
    let nombre = fichiers.len();
    let arret: Annulation = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fini = std::sync::atomic::AtomicBool::new(false);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Nouvelle>();
    let arret_des_fichiers = arret.clone();
    // Chaque fichier porte ses places (voir `places_pour`) : seize petits ou
    // quatre gros à la fois. Le sémaphore est équitable : un gros fichier qui
    // attend ses places ne se fait pas doubler sans fin par les petits.
    let places = tokio::sync::Semaphore::new(FICHIERS_EN_VOL);
    let places = &places;
    let un_fichier = &un_fichier;
    let travaux = futures::stream::iter(fichiers)
        .map(move |(f, poids)| {
            let arret = arret_des_fichiers.clone();
            let tx = tx.clone();
            async move {
                let _place = places.acquire_many(poids).await.ok();
                un_fichier(f, arret, tx).await
            }
        })
        .buffer_unordered(FICHIERS_EN_VOL);
    let consommer = async {
        // Le flux (et le dernier émetteur d'annonces qu'il tient) meurt à la
        // fin de ce bloc : la boucle d'annonces peut alors s'arrêter.
        let mut travaux = std::pin::pin!(travaux);
        let mut cause: Option<anyhow::Error> = None;
        while let Some(issue) = travaux.next().await {
            if let Err(e) = issue {
                arret.store(true, Relaxed);
                let remplacer = match &cause {
                    None => true,
                    Some(c) => est_annule(c) && !est_annule(&e),
                };
                if remplacer {
                    cause = Some(e);
                }
            }
        }
        fini.store(true, Relaxed);
        cause
    };
    let annonces = async {
        let (mut fait, mut termines) = (0u64, 0usize);
        while let Some(nouvelle) = rx.recv().await {
            let fichier = match nouvelle {
                Nouvelle::Octets(nom, n) => {
                    fait += n;
                    nom
                }
                Nouvelle::Fini(nom, reliquat) => {
                    fait += reliquat;
                    termines += 1;
                    nom
                }
            };
            // Un fichier qui grossit pendant le transfert fait passer `fait`
            // au-delà du total compté au parcours. Le total suit alors ce qui
            // passe : la progression ne dépasse jamais 100 %.
            progress(Avancement {
                fichier,
                fait,
                total: total.max(fait),
                termines,
                nombre,
            });
        }
        fait
    };
    // L'annulation de l'utilisateur, recopiée sur le drapeau des fichiers.
    let miroir = async {
        let Some(a) = annulation else { return };
        while !fini.load(Relaxed) {
            if a.load(Relaxed) {
                arret.store(true, Relaxed);
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    };
    let (cause, fait, ()) = tokio::join!(consommer, annonces, miroir);
    match cause {
        Some(e) => Err(e),
        None => Ok(fait),
    }
}

fn verifier(annulation: Option<&Annulation>) -> Result<()> {
    if annulation.is_some_and(|a| a.load(std::sync::atomic::Ordering::Relaxed)) {
        return Err(annule());
    }
    Ok(())
}

fn chemin_reprise(partiel: &Path) -> PathBuf {
    let mut nom = partiel.as_os_str().to_owned();
    nom.push(SUFFIXE_CARTE);
    PathBuf::from(nom)
}

/// Ce qu'est un chemin local pour un téléchargement donné (voir
/// [`SftpHandle::etat_cible`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EtatCible {
    /// Rien n'existe sous ce nom : le téléchargement peut le prendre.
    Libre,
    /// Un essai précédent de ce même téléchargement l'a laissé : le reprendre.
    Reprendre,
    /// Un autre fichier, un autre transfert, ou un partiel étranger.
    Prise,
}

/// Marqueur d'un dossier en cours de téléchargement, écrit à côté de lui
/// (`logs.avash-part`) et retiré quand tout est arrivé : une relance du même
/// téléchargement reprend dans ce dossier au lieu de repartir de zéro ailleurs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
struct MarqueDossier {
    /// Serveur (voir `SftpHandle::poser_origine`) et dossier distant téléchargés.
    dossier_origine: Option<String>,
    dossier_source: String,
}

impl MarqueDossier {
    async fn lire_async(marque: PathBuf) -> Option<Self> {
        tokio::task::spawn_blocking(move || Self::lire(&marque))
            .await
            .ok()
            .flatten()
    }

    fn lire(chemin: &Path) -> Option<Self> {
        let octets = std::fs::read(chemin).ok()?;
        serde_json::from_slice(&octets).ok()
    }
    fn est_de(&self, origine: Option<&str>, source: &str) -> bool {
        self.dossier_origine.as_deref() == origine && self.dossier_source == source
    }
}

/// Carte de reprise d'un transfert en bandes : ce que le fichier fait, quand,
/// et les bandes déjà complètes. Écrite à côté du partiel ; effacée avec lui.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
struct Reprise {
    taille: u64,
    mtime: Option<u64>,
    /// Bandes complètes, `[debut, fin)`.
    faites: Vec<(u64, u64)>,
    /// Chemin distant que cette carte vise (envoi seulement ; `None` en
    /// téléchargement, où la carte est repérée par le partiel local).
    /// `default` de serde : une vieille carte sans ce champ se relit encore, et
    /// vaut alors pour aucune cible.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cible: Option<String>,
    /// Téléchargement : le serveur et le chemin distant d'où vient le partiel.
    /// Deux serveurs qui servent un fichier de même nom, même taille et même date
    /// n'ont pas pour autant le même contenu : une carte ne vaut que pour sa
    /// source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<String>,
}

impl Reprise {
    fn lire(chemin: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(chemin).ok()?).ok()
    }
    /// [`lire`](Self::lire) hors du fil du runtime.
    async fn lire_async(chemin: &Path) -> Option<Self> {
        let p = chemin.to_path_buf();
        tokio::task::spawn_blocking(move || Self::lire(&p))
            .await
            .ok()
            .flatten()
    }
    /// [`ecrire`](Self::ecrire) hors du fil du runtime : l'écriture atomique
    /// attend un `fsync`.
    async fn ecrire_async(&self, chemin: &Path) {
        let (carte, p) = (self.clone(), chemin.to_path_buf());
        let _ = tokio::task::spawn_blocking(move || carte.ecrire(&p)).await;
    }
    /// Cette carte de téléchargement vient-elle de ce serveur et de ce chemin ?
    fn est_de(&self, origine: Option<&str>, source: &str) -> bool {
        self.origine.as_deref() == origine && self.source.as_deref() == Some(source)
    }
    /// Les bandes faites qui sont bien des bandes d'un fichier de `total`
    /// octets, sans doublon : une carte abîmée ou forgée ne fait ni déborder
    /// le compte des octets déjà là, ni promettre ce qu'aucune bande ne lit.
    fn faites_valides(&self, total: u64) -> Vec<(u64, u64)> {
        let attendues = bandes(total);
        let mut faites: Vec<(u64, u64)> = self
            .faites
            .iter()
            .copied()
            .filter(|b| attendues.contains(b))
            .collect();
        faites.sort_unstable();
        faites.dedup();
        faites
    }
    /// Écrit la carte. Un échec n'arrête pas le transfert (il n'y perd rien
    /// grâce à `vaut_pour` et à `part_assez_long`), mais il est journalisé pour
    /// expliquer une relance qui repart de zéro.
    fn ecrire(&self, chemin: &Path) {
        let ecrit = serde_json::to_vec(self)
            .map_err(anyhow::Error::from)
            .and_then(|json| crate::ecrire_atomiquement(chemin, &json));
        if let Err(e) = ecrit {
            tracing::warn!(
                "Carte de reprise {} non écrite : {e:#}. Une relance repartira de zéro \
                 pour ce fichier.",
                chemin.display()
            );
        }
    }
    /// Cette carte vaut-elle pour un fichier de cette taille et de cette date ?
    fn vaut_pour(&self, taille: u64, mtime: Option<u64>) -> bool {
        self.taille == taille && self.mtime == mtime
    }
    /// Cette carte d'envoi vise-t-elle bien ce chemin distant ?
    ///
    /// Sans cette garde, une carte d'envoi laissée par un envoi
    /// interrompu servirait à un autre envoi du même fichier local vers un
    /// chemin différent, et grefferait la queue du fichier au milieu d'un
    /// fichier distant sans rapport. La carte porte donc sa cible et ne vaut
    /// que pour elle.
    fn vise(&self, remote: &str) -> bool {
        self.cible.as_deref() == Some(remote)
    }
}

/// Octets envoyés au moins entre deux points de contrôle d'un envoi.
const POINT_DE_CONTROLE: u64 = 4 * 1024 * 1024;
/// Temps au moins entre deux points de contrôle d'un envoi.
const CADENCE_POINT_DE_CONTROLE: std::time::Duration = std::time::Duration::from_secs(2);

/// Faut-il poser un point de contrôle d'envoi, `octets` envoyés et `ecoule`
/// passé depuis le précédent (ou le départ, `premier`) ?
///
/// Un point de contrôle vide la file d'écritures puis attend le
/// `fsync@openssh.com` du serveur, pendant quoi rien ne part : un tous les
/// 4 Mio coûterait une part notable du débit sur un lien rapide. Cadencé au
/// temps, il garde la promesse de la carte (une coupure ne coûte que quelques
/// secondes) sans freiner. Les 4 Mio restent un plancher : sur un lien lent,
/// pas de `fsync` distant pour quelques kilo-octets. Le PREMIER point tombe
/// toujours à 4 Mio : sans carte, un envoi interrompu ne se relance pas (le
/// distant partiel existe, l'écrasement est refusé), et cette fenêtre ne doit
/// pas s'allonger sur un lien rapide.
fn point_de_controle_du(octets: u64, ecoule: std::time::Duration, premier: bool) -> bool {
    octets >= POINT_DE_CONTROLE && (premier || ecoule >= CADENCE_POINT_DE_CONTROLE)
}

/// Les bandes d'un fichier : `[debut, fin)`, au plus `BANDES_MAX`.
///
/// Au-delà de huit, on encombre le serveur sans gagner : le lien sature avant.
/// Les produits saturent : une taille annoncée par le serveur peut valoir
/// `u64::MAX`.
fn bandes(total: u64) -> Vec<(u64, u64)> {
    const BANDES_MAX: u64 = 8;
    let n = (total / (CHUNK as u64)).clamp(1, BANDES_MAX);
    let taille = total.div_ceil(n);
    (0..n)
        .map(|i| {
            (
                i.saturating_mul(taille),
                (i + 1).saturating_mul(taille).min(total),
            )
        })
        .filter(|(d, f)| d < f)
        .collect()
}

/// Les droits d'un fichier local, à donner à sa copie distante ; aucun sous
/// Windows, qui n'en a pas de cette sorte.
#[allow(clippy::unnecessary_wraps)]
fn droits_locaux(m: &std::fs::Metadata) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        Some(m.permissions().mode())
    }
    #[cfg(not(unix))]
    {
        let _ = m;
        None
    }
}

/// Les attributs d'une création : les droits seuls, sans setuid ni setgid.
/// L'écriture reste au propriétaire : le fichier se rouvre pendant le transfert,
/// à une reprise et au prochain envoi, ce qu'un 0444 interdirait à son auteur.
fn avec_droits(droits: Option<u32>) -> russh_sftp::protocol::FileAttributes {
    let mut a = russh_sftp::protocol::FileAttributes::empty();
    a.permissions = droits.map(|d| (d & 0o777) | 0o200);
    a
}

/// Un fichier qu'une reprise de dossier n'a pas à redemander : déjà là, de la
/// taille et de la date que le serveur annonce (la date qu'Avash y a posée en
/// le recevant). Sans date connue, on ne présume rien.
async fn deja_arrive(local: &Path, taille: u64, mtime: Option<u64>) -> bool {
    let Some(mtime) = mtime else {
        return false;
    };
    tokio::fs::symlink_metadata(local).await.is_ok_and(|m| {
        m.is_file()
            && m.len() == taille
            && m.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                == Some(mtime)
    })
}

/// Ce qu'un dossier distant contient.
struct Parcours {
    entrees: Vec<EntreeDistante>,
    /// Liens symboliques et fichiers spéciaux.
    liens: Vec<String>,
    /// Sous-dossiers qu'on n'a pas le droit de lire.
    refuses: Vec<String>,
}

/// Les événements qu'une bande rapporte à la tâche qui tient la progression.
enum Bande {
    Octets(u64),
    Finie(u64, u64),
}

impl SftpHandle {
    /// Parcourt un dossier distant, dossiers d'abord, puis fichiers, en
    /// profondeur ; les chemins sont relatifs à `racine`. Rend à part les liens
    /// symboliques et fichiers spéciaux, qu'aucun transfert ne prend.
    async fn parcourir(&self, racine: &str) -> Result<Parcours> {
        let mut entrees = Vec::new();
        let mut ignores = Vec::new();
        let mut refuses = Vec::new();
        let mut a_visiter = vec![String::new()];
        while let Some(rel) = a_visiter.pop() {
            let chemin = if rel.is_empty() {
                racine.to_owned()
            } else {
                joindre(racine, &rel)
            };
            let liste = match self.list(&chemin).await {
                Ok(l) => l,
                // Un sous-dossier illisible se dit ; la racine, elle, est l'erreur.
                Err(e) if !rel.is_empty() && refus_isole(&e) => {
                    refuses.push(rel);
                    continue;
                }
                Err(e) => return Err(e),
            };
            for e in liste {
                if e.name == "." || e.name == ".." {
                    continue;
                }
                // Le nom vient du serveur : un « ../x » ou un « a/b » y
                // deviendrait un chemin qui sort du dossier de réception (ou
                // du dossier cible, pour un relais). On s'arrête, plutôt que
                // d'ignorer une entrée d'un serveur qui ment.
                //
                // `\` est un caractère ordinaire pour un serveur POSIX (unités
                // systemd échappées) : la règle du disque qui reçoit décide de
                // son sort (`RegleDisque`), sans arrêter le dossier, comme la
                // règle NTFS (« : », noms réservés…). La règle d'évasion POSIX,
                // elle, reste commune.
                anyhow::ensure!(
                    composant_posix(&e.name),
                    "Le serveur annonce une entrée au nom interdit sous {chemin} : {:?}",
                    e.name
                );
                anyhow::ensure!(
                    entrees.len() + ignores.len() < ENTREES_MAX,
                    "Plus de {ENTREES_MAX} entrées sous {racine} : le parcours s'arrête."
                );
                let rel_e = if rel.is_empty() {
                    e.name.clone()
                } else {
                    format!("{rel}/{}", e.name)
                };
                // Liens symboliques et fichiers spéciaux : passés, comme
                // `sftp -r`, et dits dans le bilan. `list` déduit le type d'un
                // `lstat` : un lien a `is_dir` faux, et le traiter en fichier
                // ferait échouer tout le dossier (lien vers un dossier, lien
                // cassé), voire créer un fichier vide.
                if !e.is_dir && !e.is_file {
                    ignores.push(rel_e);
                    continue;
                }
                if e.is_dir {
                    a_visiter.push(rel_e.clone());
                }
                entrees.push(EntreeDistante {
                    chemin: rel_e,
                    dossier: e.is_dir,
                    taille: if e.is_dir { 0 } else { e.size },
                    mtime: e.modified,
                    droits: e.mode,
                });
            }
        }
        // Les dossiers d'abord, du moins profond au plus profond : chacun
        // existe avant ce qu'il contient.
        entrees.sort_by(|a, b| {
            b.dossier
                .cmp(&a.dossier)
                .then(
                    a.chemin
                        .matches('/')
                        .count()
                        .cmp(&b.chemin.matches('/').count()),
                )
                .then(a.chemin.cmp(&b.chemin))
        });
        ignores.sort();
        Ok(Parcours {
            entrees,
            liens: ignores,
            refuses,
        })
    }

    /// Télécharge un dossier distant entier dans `local` (créé), fichier par
    /// fichier, chacun repris s'il l'avait été à moitié. Rend les octets
    /// reçus ; une entrée que le système de fichiers local ne peut pas nommer
    /// est écartée (voir [`download_dir_bilan`](Self::download_dir_bilan)) et
    /// signalée au journal.
    pub async fn download_dir_with(
        &self,
        remote_dir: &str,
        local: &Path,
        annulation: Option<&Annulation>,
        progress: impl FnMut(Avancement),
    ) -> Result<u64> {
        let bilan = self
            .download_dir_bilan(remote_dir, local, annulation, progress)
            .await?;
        if !bilan.ecartes.is_empty() {
            tracing::warn!(
                "{} : {} entrée(s) non téléchargée(s), nom impossible sur ce système : {:?}",
                remote_dir,
                bilan.ecartes.len(),
                bilan.ecartes
            );
        }
        Ok(bilan.octets)
    }

    /// Écrit le marqueur d'un dossier en cours de réception, à côté de lui. Un
    /// échec ne coûte qu'une reprise : il est journalisé.
    async fn poser_marqueur(&self, marque: &Path, remote_dir: &str) -> Result<()> {
        let ecrite = {
            let (m, json) = (
                marque.to_path_buf(),
                serde_json::to_vec(&MarqueDossier {
                    dossier_origine: self.origine().map(str::to_owned),
                    dossier_source: remote_dir.to_owned(),
                })?,
            );
            tokio::task::spawn_blocking(move || crate::ecrire_atomiquement(&m, &json)).await
        };
        if !matches!(ecrite, Ok(Ok(()))) {
            tracing::warn!(
                "Marqueur {} non écrit : {ecrite:?}. Une relance repartira dans un autre dossier.",
                marque.display()
            );
        }
        Ok(())
    }

    /// Comme [`download_dir_with`](Self::download_dir_with), avec la liste
    /// des entrées écartées, pour que l'interface la montre.
    pub async fn download_dir_bilan(
        &self,
        remote_dir: &str,
        local: &Path,
        annulation: Option<&Annulation>,
        progress: impl FnMut(Avancement),
    ) -> Result<BilanDossier> {
        // La racine elle-même, que l'écartement des entrées ne voit pas.
        cible_locale_nommable(local, cfg!(windows))?;
        // Le marqueur du dossier en cours (`logs.avash-part`), réservé comme un
        // partiel : deux téléchargements n'écrivent pas dans le même dossier.
        // S'il vient d'un essai précédent de ce téléchargement et que le
        // dossier est là, on reprend dedans : les fichiers déjà arrivés (même
        // taille, même date que chez le serveur) ne sont pas redemandés, et
        // ceux qui ne le sont qu'à moitié reprennent sur leur carte.
        let marque = chemin_partiel(local);
        let _reserve = PartielReserve::prendre(&marque)?;
        let lue = MarqueDossier::lire_async(marque.clone()).await;
        let a_nous = lue.map(|m| self.est_d_ici(|o| m.est_de(o, remote_dir)));
        let reprise =
            a_nous == Some(true) && tokio::fs::metadata(local).await.is_ok_and(|m| m.is_dir());
        if a_nous != Some(true) && tokio::fs::symlink_metadata(&marque).await.is_ok() {
            return Err(partiel_etranger(&marque));
        }
        let Parcours {
            entrees: parcours,
            liens,
            refuses: illisibles,
        } = self.parcourir(remote_dir).await?;
        let NomsLocaux {
            gardees: entrees,
            ecartes,
            transcrits,
        } = noms_locaux(parcours, RegleDisque::locale());
        let total = somme(entrees.iter().map(|(e, _)| e.taille));
        self.poser_marqueur(&marque, remote_dir).await?;
        tokio::fs::create_dir_all(local)
            .await
            .with_context(|| format!("Création de {}", local.display()))?;
        // Les dossiers d'abord, dans l'ordre du parcours (chacun avant ce qu'il
        // contient) ; les fichiers ensuite, plusieurs à la fois.
        for (_, chemin_local) in entrees.iter().filter(|(e, _)| e.dossier) {
            verifier(annulation)?;
            let cible = local.join(chemin_local.replace('/', std::path::MAIN_SEPARATOR_STR));
            tokio::fs::create_dir_all(&cible)
                .await
                .with_context(|| format!("Création de {}", cible.display()))?;
        }
        let fichiers: Vec<(&(EntreeDistante, String), u32)> = entrees
            .iter()
            .filter(|(e, _)| !e.dossier)
            .map(|paire| (paire, places_pour(paire.0.taille)))
            .collect();
        let ici = droits_d_un_fichier_neuf(local).await;
        let differents = std::sync::Mutex::new(Vec::new());
        let gardes = &differents;
        let refuses = Refuses::default();
        let laisses = &refuses;
        let nombre = fichiers.len();
        let octets = en_vol(
            fichiers,
            total,
            annulation,
            progress,
            move |(e, chemin_local), arret, tx| async move {
                verifier(Some(&arret))?;
                let cible = local.join(chemin_local.replace('/', std::path::MAIN_SEPARATOR_STR));
                let suivi = Rapporteur::nouveau(e.chemin.clone(), tx);
                if reprise && deja_arrive(&cible, e.taille, e.mtime).await {
                    suivi.fini(e.taille);
                    return Ok(e.taille);
                }
                // Un nom définitif n'existe qu'une fois son fichier complet : s'il
                // diffère, c'est qu'on l'a modifié depuis. Il est à l'utilisateur.
                if reprise && tokio::fs::symlink_metadata(&cible).await.is_ok() {
                    if let Ok(mut g) = gardes.lock() {
                        g.push(e.chemin.clone());
                    }
                    suivi.fini(e.taille);
                    return Ok(e.taille);
                }
                // La taille et la date viennent du parcours (`READDIR`) : pas
                // de `STAT` de plus par fichier. Chaque fichier prend la date
                // du serveur, ce qui permet à une reprise de le reconnaître.
                let issue = self
                    .download_reprise_connu(
                        &joindre(remote_dir, &e.chemin),
                        &cible,
                        e.taille,
                        e.mtime,
                        Some(&arret),
                        Promotion {
                            a_nous: reprise,
                            ici,
                            date: e.mtime,
                            droits: e.droits,
                        },
                        |f, _| suivi.avance(f),
                    )
                    .await
                    .map_err(|err| avec_le_fichier(err, &e.chemin));
                let n = laisses.absorber(issue, &e.chemin, &suivi)?;
                suivi.fini(n);
                Ok(n)
            },
        )
        .await?;
        let refuses = [illisibles, refuses.rendre(nombre)?].concat();
        demarquer_si_complet(&marque, &refuses).await;
        Ok(BilanDossier {
            octets,
            ecartes,
            transcrits,
            liens,
            differents: differents.into_inner().unwrap_or_default(),
            refuses,
        })
    }

    /// Téléverse un dossier local entier sous `remote_dir` (créé), fichier par
    /// fichier, chacun repris s'il l'avait été à moitié. Rend les octets envoyés.
    pub async fn upload_dir_with(
        &self,
        local: &Path,
        remote_dir: &str,
        annulation: Option<&Annulation>,
        progress: impl FnMut(Avancement),
    ) -> Result<u64> {
        self.upload_dir_bilan(local, remote_dir, annulation, progress)
            .await
            .map(|b| b.octets)
    }

    /// Comme [`upload_dir_with`](Self::upload_dir_with), avec les liens que
    /// l'envoi n'a pas pris, pour que l'interface les montre.
    pub async fn upload_dir_bilan(
        &self,
        local: &Path,
        remote_dir: &str,
        annulation: Option<&Annulation>,
        progress: impl FnMut(Avancement),
    ) -> Result<BilanDossier> {
        // Parcours local : dossiers d'abord, fichiers ensuite, chemins relatifs.
        let mut dossiers: Vec<PathBuf> = vec![PathBuf::new()];
        let mut fichiers: Vec<(PathBuf, u64)> = Vec::new();
        let mut liens: Vec<String> = Vec::new();
        let mut ecartes: Vec<String> = Vec::new();
        let mut illisibles: Vec<String> = Vec::new();
        let mut pile = vec![PathBuf::new()];
        while let Some(rel) = pile.pop() {
            let ouvert = tokio::fs::read_dir(local.join(&rel))
                .await
                .with_context(|| format!("Lecture de {}", local.join(&rel).display()));
            let mut lecture = match ouvert {
                Err(e) if !rel.as_os_str().is_empty() && refus_isole(&e) => {
                    illisibles.push(rel_texte(&rel));
                    continue;
                }
                autre => autre?,
            };
            while let Some(e) = lecture.next_entry().await? {
                anyhow::ensure!(
                    dossiers.len() + fichiers.len() < ENTREES_MAX,
                    "Plus de {ENTREES_MAX} entrées sous {} : l'envoi s'arrête.",
                    local.display()
                );
                let m = e.metadata().await?;
                let rel_e = rel.join(e.file_name());
                // SFTP veut des noms en UTF-8 : deux noms Latin-1 deviendraient le
                // même, et l'un écraserait l'autre.
                if e.file_name().to_str().is_none() {
                    ecartes.push(rel_texte(&rel_e));
                } else if m.is_dir() {
                    dossiers.push(rel_e.clone());
                    pile.push(rel_e);
                } else if m.is_file() && !carte_d_envoi_ancienne(&rel_e) {
                    fichiers.push((rel_e, m.len()));
                } else if !m.is_file() {
                    // Liens et fichiers spéciaux : passés, et dits.
                    liens.push(rel_texte(&rel_e));
                }
                // Une carte de reprise qu'une version précédente laissait à
                // côté du fichier envoyé n'est pas un fichier de l'utilisateur :
                // jamais téléversée.
            }
        }
        dossiers.sort();
        fichiers.sort();
        liens.sort();
        let total: u64 = fichiers.iter().map(|(_, t)| *t).sum();
        for d in &dossiers {
            verifier(annulation)?;
            let chemin = joindre(remote_dir, &rel_texte(d));
            // Un dossier déjà présent n'est pas une erreur : on continue dedans.
            if self.sftp.metadata(&chemin).await.is_err() {
                match self.mkdir(&chemin).await {
                    // Ce qu'il contient se refusera à son tour, et se dira.
                    Err(e) if !d.as_os_str().is_empty() && refus_isole(&e) => {
                        illisibles.push(rel_texte(d));
                    }
                    autre => autre?,
                }
            }
        }
        let refuses = Refuses::default();
        let laisses = &refuses;
        let nombre = fichiers.len();
        // Les dossiers sont créés ci-dessus, dans l'ordre ; les fichiers
        // partent plusieurs à la fois.
        let octets = en_vol(
            fichiers.iter().map(|f| (f, places_pour(f.1))).collect(),
            total,
            annulation,
            progress,
            move |(rel, _): &(PathBuf, u64), arret, tx| async move {
                verifier(Some(&arret))?;
                let nom = rel_texte(rel);
                let suivi = Rapporteur::nouveau(nom.clone(), tx);
                let issue = self
                    .upload_reprise(
                        &local.join(rel),
                        &joindre(remote_dir, &nom),
                        // Fusion volontaire : un fichier déjà présent est
                        // remplacé, comme une resynchronisation de dossier
                        // l'attend.
                        false,
                        Some(&arret),
                        |f, _| suivi.avance(f),
                    )
                    .await
                    .map_err(|err| avec_le_fichier(err, &nom));
                let n = laisses.absorber(issue, &nom, &suivi)?;
                suivi.fini(n);
                Ok(n)
            },
        )
        .await?;
        Ok(BilanDossier {
            octets,
            ecartes,
            liens,
            refuses: [illisibles, refuses.rendre(nombre)?].concat(),
            ..BilanDossier::default()
        })
    }

    /// Téléchargement d'un fichier, annulable et repris là où il s'était
    /// arrêté : les bandes déjà complètes (carte `.part.reprise`) ne sont pas
    /// redemandées, pour peu que le fichier distant ait encore la même taille
    /// et la même date. Un fichier trop petit pour les bandes repart de zéro.
    pub async fn download_reprise(
        &self,
        remote: &str,
        local: &Path,
        annulation: Option<&Annulation>,
        progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        cible_locale_nommable(local, cfg!(windows))?;
        let meta = self.sftp.metadata(remote).await.ok();
        let total = meta
            .as_ref()
            .map_or(0, russh_sftp::protocol::FileAttributes::len);
        let mtime = meta.as_ref().and_then(|m| m.mtime).map(u64::from);
        self.download_reprise_connu(
            remote,
            local,
            total,
            mtime,
            annulation,
            Promotion {
                a_nous: false,
                ici: droits_d_un_fichier_neuf(dossier_de(local)).await,
                date: None,
                droits: meta.and_then(|m| m.permissions),
            },
            progress,
        )
        .await
    }

    /// [`download_reprise`](Self::download_reprise) sur un fichier dont la
    /// taille et la date sont déjà lues (taille 0 : inconnue), lues dans le
    /// `READDIR` du parcours : pas de `STAT` de plus par fichier.
    #[allow(clippy::too_many_arguments)]
    async fn download_reprise_connu(
        &self,
        remote: &str,
        local: &Path,
        total: u64,
        mtime: Option<u64>,
        annulation: Option<&Annulation>,
        promotion: Promotion,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        if total <= (2 * CHUNK) as u64 {
            verifier(annulation)?;
            // La taille lue ci-dessus sert telle quelle.
            return self
                .telecharger_connu(remote, local, total, annulation, promotion, progress)
                .await;
        }
        let partiel = chemin_partiel(local);
        let _reserve = PartielReserve::prendre(&partiel)?;
        let carte = chemin_reprise(&partiel);
        // Une carte ne vaut que si elle vient de ce téléchargement (même
        // serveur, même chemin distant) ; une carte étrangère, ou un fichier
        // quelconque sous son nom, n'est pas écrasée.
        let a_nous = self.carte_a_nous(&carte, remote).await;
        if a_nous.is_none() && tokio::fs::symlink_metadata(&carte).await.is_ok() {
            return Err(partiel_etranger(&carte));
        }
        let mut deja = Reprise {
            faites: a_nous
                .as_ref()
                .filter(|r| r.vaut_pour(total, mtime) && partiel.exists())
                .map_or_default(|r| r.faites_valides(total)),
            ..Reprise::default()
        };
        // Chaque bande est rendue durable avant d'être annoncée (voir
        // `une_bande_annulable`) ; à la reprise, on refuse encore une carte dont
        // le `.part` est plus court que la plus grande bande dite faite (ou dont
        // la métadonnée est illisible) : on repart de zéro, comme pour une carte
        // périmée. Garde partielle : un `.part` de la bonne longueur mais troué
        // n'est pas rattrapé ici (il faudrait un condensé par bande).
        let plus_grande_fin = deja.faites.iter().map(|(_, f)| *f).max().unwrap_or(0);
        let part_assez_long = tokio::fs::metadata(&partiel)
            .await
            .is_ok_and(|m| m.len() >= plus_grande_fin);
        if !part_assez_long {
            deja.faites.clear();
        }
        if deja.faites.is_empty() {
            drop(partiel_neuf(&partiel, a_nous.is_some() || promotion.a_nous).await?);
        } else {
            fermer_aux_autres(&partiel).await;
        }
        let mut reprise = Reprise {
            taille: total,
            mtime,
            faites: deja.faites,
            cible: None,
            origine: self.origine().map(str::to_owned),
            source: Some(remote.to_owned()),
        };
        // La carte est posée dès le départ : un partiel qu'on annule avant sa
        // première bande finie reste reconnaissable comme le nôtre.
        reprise.ecrire_async(&carte).await;
        let deja_fait = somme(reprise.faites.iter().map(|(d, f)| f - d));
        progress(deja_fait, total);

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Bande>();
        let mut travaux = Vec::new();
        for (debut, fin) in bandes(total) {
            if reprise.faites.contains(&(debut, fin)) {
                continue;
            }
            travaux.push(self.une_bande_annulable(
                remote,
                &partiel,
                debut,
                fin,
                annulation,
                tx.clone(),
            ));
        }
        drop(tx);
        let annonces = async {
            let mut fait = deja_fait;
            while let Some(ev) = rx.recv().await {
                match ev {
                    Bande::Octets(n) => {
                        fait += n;
                        progress(fait, total);
                    }
                    Bande::Finie(d, f) => {
                        reprise.faites.push((d, f));
                        reprise.ecrire_async(&carte).await;
                    }
                }
            }
            fait
        };
        let (issues, fait) = tokio::join!(futures::future::join_all(travaux), annonces);
        for issue in issues {
            if let Err(e) = issue {
                // Le serveur refuse de l'ouvrir : rien n'est arrivé, rien ne reste.
                if fait == 0 && refus_isole(&e) {
                    let _ = tokio::fs::remove_file(&partiel).await;
                    let _ = tokio::fs::remove_file(&carte).await;
                }
                return Err(e);
            }
        }
        anyhow::ensure!(
            fait == total,
            "Transfert incomplet : {fait} octets reçus sur {total} annoncés \
             (le fichier distant a changé pendant le transfert)."
        );
        promouvoir_partiel(&partiel, local, promotion).await?;
        let _ = tokio::fs::remove_file(&carte).await;
        Ok(fait)
    }

    /// Une bande, qui s'arrête entre deux blocs si le transfert est annulé et
    /// annonce sa fin pour la carte de reprise.
    async fn une_bande_annulable(
        &self,
        remote: &str,
        partiel: &Path,
        debut: u64,
        fin: u64,
        annulation: Option<&Annulation>,
        tx: tokio::sync::mpsc::UnboundedSender<Bande>,
    ) -> Result<()> {
        use tokio::io::AsyncSeekExt as _;
        let mut distant = self
            .sftp
            .open(remote)
            .await
            .with_context(|| format!("Ouverture distant {remote}"))?;
        distant
            .seek(std::io::SeekFrom::Start(debut))
            .await
            .context("Positionnement distant")?;
        let mut local = tokio::fs::OpenOptions::new()
            .write(true)
            .open(partiel)
            .await
            .with_context(|| format!("Ouverture local {}", partiel.display()))?;
        local
            .seek(std::io::SeekFrom::Start(debut))
            .await
            .context("Positionnement local")?;
        let mut buf = vec![0u8; CHUNK];
        let mut reste = fin - debut;
        while reste > 0 {
            verifier(annulation)?;
            let vise = usize::try_from(reste.min(CHUNK as u64)).unwrap_or(CHUNK);
            let garde = self.avant_lecture(LECTURE_MAX as u64).await;
            let n = distant
                .read(&mut buf[..vise])
                .await
                .context("Lecture distante")?;
            drop(garde);
            if n == 0 {
                break;
            }
            local
                .write_all(&buf[..n])
                .await
                .context("Écriture locale")?;
            reste -= n as u64;
            let _ = tx.send(Bande::Octets(n as u64));
        }
        local.flush().await.context("Vidage local")?;
        if reste == 0 {
            // La carte de reprise est écrite avec un `fsync`, mais `flush`
            // (tokio) n'en fait pas : sans ce `sync_data`, une coupure pourrait
            // laisser la carte promettre une bande absente du disque. On rend
            // donc la bande durable AVANT d'en annoncer la fin ; une erreur d'E/S
            // fait échouer la bande plutôt que de la déclarer faite à tort.
            local.sync_data().await.context("Synchronisation local")?;
            let _ = tx.send(Bande::Finie(debut, fin));
        }
        Ok(())
    }

    /// Où reprendre un envoi (octet `deja`, 0 = départ), et refus d'un
    /// écrasement silencieux.
    ///
    /// `create(remote)` TRONQUE une cible du même nom : un envoi unitaire
    /// refuse donc d'écraser une cible qui existe déjà, SAUF quand c'est la
    /// reprise d'un envoi interrompu vers ce même chemin (carte
    /// d'envoi valable, donc `deja > 0`). L'envoi de DOSSIER fusionne
    /// volontairement dans une arborescence déjà là (`refuser_ecrasement =
    /// false`), comme une resynchronisation.
    async fn plan_envoi(
        &self,
        local: &Path,
        remote: &str,
        carte: Option<&Path>,
        total: u64,
        mtime: Option<u64>,
        refuser_ecrasement: bool,
    ) -> Result<u64> {
        // Le `STAT` distant ne sert qu'à valider une carte (le distant porte-t-il
        // encore ces octets ?) et à refuser un écrasement. La carte locale se lit
        // d'abord : sans carte candidate, un envoi de dossier évite cet
        // aller-retour ; le refus d'écrasement d'un envoi unitaire garde le sien.
        let lue = match carte {
            Some(c) => Reprise::lire_async(c).await,
            None => None,
        };
        let candidate = lue
            .filter(|r| r.vaut_pour(total, mtime) && r.vise(remote))
            .and_then(|r| r.faites.first().map(|(_, fin)| *fin))
            .filter(|fin| *fin > 0 && *fin < total);
        if candidate.is_none() && !refuser_ecrasement {
            return Ok(0);
        }
        let distant = self.sftp.metadata(remote).await.ok();
        let distant_len = distant
            .as_ref()
            .map_or(0, russh_sftp::protocol::FileAttributes::len);
        // Assez long ne suffit pas : un autre fichier a pu prendre la place
        // depuis, et la reprise y grefferait notre fin.
        let deja = match candidate {
            Some(fin)
                if (fin..=total).contains(&distant_len)
                    && self.meme_fin(local, remote, fin).await? =>
            {
                fin
            }
            _ => 0,
        };
        if refuser_ecrasement && deja == 0 && distant.is_some() {
            // Une carte qui promet plus d'octets que le distant n'en porte encore
            // (fichier réécrit plus court côté serveur) ne vaut plus : la cause est
            // nommée plutôt que de tomber sur le refus générique ci-dessous. Le
            // distant reste intact, l'écraser reste le choix de l'utilisateur.
            if let Some(fin) = candidate {
                anyhow::ensure!(
                    distant_len < fin,
                    "Le fichier distant « {remote} » a changé depuis l'envoi interrompu : \
                     reprise impossible, et envoi refusé pour ne pas l'écraser. \
                     Supprimez-le ou renommez-le sur le serveur pour renvoyer le \
                     fichier en entier."
                );
                anyhow::bail!(
                    "Le fichier distant « {remote} » a raccourci depuis l'envoi \
                     interrompu ({distant_len} octets, la reprise en attendait {fin}) : \
                     reprise impossible, et envoi refusé pour ne pas l'écraser. \
                     Supprimez-le ou renommez-le sur le serveur pour renvoyer le \
                     fichier en entier."
                );
            }
            anyhow::bail!(
                "Le fichier distant « {remote} » existe déjà : envoi refusé pour ne pas l'écraser."
            );
        }
        Ok(deja)
    }

    /// Les derniers octets avant `fin` sont-ils les mêmes ici et chez le
    /// serveur ? Une lecture d'un bloc : assez pour ne pas confondre l'envoi
    /// interrompu avec un autre fichier déposé au même endroit.
    async fn meme_fin(&self, local: &Path, remote: &str, fin: u64) -> Result<bool> {
        use tokio::io::AsyncSeekExt as _;
        let debut = fin.saturating_sub(CHUNK as u64);
        let taille = usize::try_from(fin - debut).unwrap_or(CHUNK);
        let (mut ici, mut la_bas) = (vec![0u8; taille], vec![0u8; taille]);
        let mut source = tokio::fs::File::open(local)
            .await
            .with_context(|| format!("Ouverture local {}", local.display()))?;
        source
            .seek(std::io::SeekFrom::Start(debut))
            .await
            .context("Positionnement local")?;
        source
            .read_exact(&mut ici)
            .await
            .context("Lecture locale")?;
        // Un fichier distant illisible (écriture seule) ne se vérifie pas : on
        // repart de zéro plutôt que de greffer à l'aveugle.
        let Ok(mut distant) = self.sftp.open(remote).await else {
            return Ok(false);
        };
        let lu = async {
            distant.seek(std::io::SeekFrom::Start(debut)).await?;
            distant.read_exact(&mut la_bas).await
        };
        Ok(lu.await.is_ok() && ici == la_bas)
    }

    /// Crée un fichier distant, ou vide celui qui existe. `droits` ne valent que
    /// pour un fichier neuf, bornés par l'umask du serveur, comme avec `scp` : une
    /// clé en 0600 ne devient pas lisible par tous, ni un script inexécutable.
    async fn creer(
        &self,
        remote: &str,
        droits: Option<u32>,
    ) -> Result<russh_sftp::client::fs::File> {
        use russh_sftp::protocol::OpenFlags;
        if remote.ends_with(SUFFIXE_PARTIEL) {
            return self.creer_partiel(remote, droits).await;
        }
        self.sftp
            .open_with_flags_and_attributes(
                remote,
                OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE,
                avec_droits(droits),
            )
            .await
            .with_context(|| format!("Création distant {remote}"))
    }

    /// Crée un partiel, toujours neuf : son nom se devine, et dans un dossier
    /// partagé (`/tmp`) un autre compte peut y avoir posé un lien ou un fichier à
    /// lui. Ce qui s'y trouve est retiré (le lien, pas sa cible), puis la création
    /// est exclusive : rien d'existant n'est jamais ouvert.
    async fn creer_partiel(
        &self,
        partiel: &str,
        droits: Option<u32>,
    ) -> Result<russh_sftp::client::fs::File> {
        use russh_sftp::protocol::OpenFlags;
        let _ = self.sftp.remove_file(partiel).await;
        let cree = self
            .sftp
            .open_with_flags_and_attributes(
                partiel,
                OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                avec_droits(droits),
            )
            .await;
        cree.map_err(|e| {
            let du_serveur = matches!(e, russh_sftp::client::error::Error::Status(_));
            let e = anyhow!(e).context(format!("Création de {partiel}"));
            if du_serveur {
                e.context(PartielRefuse(partiel.to_owned()))
            } else {
                e
            }
        })
    }

    /// Le fichier distant d'un envoi, placé à `deja` : créé (donc vidé) au
    /// départ, gardé à une reprise, où il porte déjà ces octets.
    async fn ouvrir_l_envoi(
        &self,
        remote: &str,
        deja: u64,
        droits: Option<u32>,
    ) -> Result<russh_sftp::client::fs::File> {
        use russh_sftp::protocol::OpenFlags;
        use tokio::io::AsyncSeekExt as _;
        if deja == 0 {
            return self.creer(remote, droits).await;
        }
        let mut f = self
            .sftp
            .open_with_flags(remote, OpenFlags::WRITE)
            .await
            .with_context(|| format!("Ouverture distant {remote}"))?;
        f.seek(std::io::SeekFrom::Start(deja))
            .await
            .context("Positionnement distant")?;
        Ok(f)
    }

    /// Téléversement d'un fichier, annulable, repris là où il s'était arrêté.
    ///
    /// Un seul descripteur, **pas** de bandes : `File` de russh-sftp tient
    /// déjà `ECRITURES_EN_VOL` écritures en vol : des descripteurs
    /// supplémentaires n'apporteraient qu'un gain marginal.
    ///
    /// La reprise : une carte note, à chaque point de contrôle (voir
    /// `point_de_controle_du`, après un vidage), ce qui est sûrement écrit chez
    /// le distant, avec la taille et la date du fichier local. Relancer le même
    /// envoi repart de là, si le fichier n'a pas changé et si le distant porte
    /// encore au moins ces octets. La carte vit dans les données locales
    /// d'Avash ([`carte_d_envoi`](Self::carte_d_envoi)), jamais à côté du
    /// fichier : écrite dans le dossier envoyé, elle partirait avec lui à la
    /// relance.
    ///
    /// Un fichier neuf s'écrit sous un nom provisoire (`….avash-part`), renommé
    /// une fois complet : coupé, l'envoi ne laisse jamais un fichier tronqué sous
    /// le nom attendu. Un fichier remplacé (fusion de dossier) s'écrit sur place,
    /// ce qui garde ses droits, son propriétaire et ses liens.
    pub async fn upload_reprise(
        &self,
        local: &Path,
        remote: &str,
        refuser_ecrasement: bool,
        annulation: Option<&Annulation>,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        let _reserve = DistantReserve::prendre(self.origine(), remote)?;
        let (total, _) = source_d_envoi(local).await?;
        // Un petit fichier de dossier tient en une salve : le nom provisoire lui
        // coûterait deux allers-retours de plus, mille fois pour mille fichiers.
        let mut sur_place = !refuser_ecrasement && total <= (2 * CHUNK) as u64;
        if !sur_place {
            let mut en_place = self.sftp.metadata(remote).await.is_ok();
            // Un lien sans cible occupe le nom sans que `stat` le dise : y écrire
            // créerait sa cible, où qu'elle soit.
            if !en_place && self.sftp.symlink_metadata(remote).await.is_ok() {
                anyhow::ensure!(
                    !refuser_ecrasement,
                    "Le fichier distant « {remote} » existe déjà : envoi refusé pour ne pas l'écraser."
                );
                en_place = true;
            }
            sur_place = en_place
                || self
                    .sans_renommage
                    .load(std::sync::atomic::Ordering::Relaxed);
        }
        if sur_place {
            return self
                .envoyer(local, remote, refuser_ecrasement, annulation, progress)
                .await;
        }
        let partiel = self.partiel_d_envoi(local, remote);
        // Une reprise rouvre le partiel : jamais à travers un lien, qui mènerait
        // l'envoi dans le fichier d'un autre.
        if let Ok(m) = self.sftp.symlink_metadata(&partiel).await {
            if m.is_symlink() {
                self.sftp
                    .remove_file(&partiel)
                    .await
                    .with_context(|| format!("« {partiel} » est un lien : envoi refusé"))?;
            }
        }
        let n = match self
            .envoyer(local, &partiel, false, annulation, &mut progress)
            .await
        {
            // Un dépôt qui n'admet pas ce nom, ou n'y laisse rien remplacer : sous
            // le nom demandé, alors.
            Err(e) if e.is::<PartielRefuse>() && !self.existe(remote).await => {
                return self
                    .envoyer(local, remote, refuser_ecrasement, annulation, progress)
                    .await;
            }
            autre => autre?,
        };
        // Un autre Avash a pu le reprendre à son compte pendant ce temps.
        // Plus court que l'envoi, il n'est plus le nôtre : sous le nom demandé.
        let ecrit = self.sftp.metadata(&partiel).await.ok();
        if ecrit.and_then(|m| m.size).is_some_and(|t| t < n) {
            return self
                .envoyer(local, remote, refuser_ecrasement, annulation, progress)
                .await;
        }
        // Sans remplacer : `rename` refuse une cible chez OpenSSH, et l'on revérifie
        // pour les serveurs qui remplaceraient.
        let apparu = self.existe(remote).await;
        if !apparu && self.sftp.rename(&partiel, remote).await.is_ok() {
            return Ok(n);
        }
        anyhow::ensure!(
            !apparu && !self.existe(remote).await,
            "« {remote} » est apparu pendant l'envoi : il n'est pas écrasé (l'envoi \
             complet est dans {partiel})"
        );
        // Un dépôt où l'on écrit sans pouvoir renommer : directement, alors, et
        // d'emblée pour les suivants.
        self.sans_renommage
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let n = self
            .envoyer(local, remote, false, annulation, progress)
            .await?;
        if self.sftp.remove_file(&partiel).await.is_err() && self.existe(&partiel).await {
            use crate::Verrou as _;
            // L'envoi est arrivé : ce n'est pas un échec, mais cela se dit.
            self.restes.verrou().push(partiel);
        }
        Ok(n)
    }

    /// Les fichiers provisoires laissés sous `remote` par un serveur qui refuse de
    /// les retirer, rendus une fois.
    #[must_use]
    pub fn restes_de(&self, remote: &str) -> Vec<String> {
        use crate::Verrou as _;
        let mut restes = self.restes.verrou();
        let (a_dire, autres) = restes.drain(..).partition(|r| r.starts_with(remote));
        *restes = autres;
        a_dire
    }

    /// Le nom provisoire d'un envoi. La marque vient du poste, du compte et du
    /// fichier envoyé : deux personnes qui déposent le même nom ne partagent pas
    /// leur partiel, et une reprise retrouve le sien.
    #[doc(hidden)]
    pub fn partiel_d_envoi(&self, local: &Path, remote: &str) -> String {
        let marque = empreinte_courte(&[
            &nom_du_poste(),
            &crate::ssh::current_username(),
            &local.to_string_lossy(),
        ]);
        partiel_distant(remote, &format!(".{marque}"))
    }

    /// Ce chemin distant existe-t-il ?
    pub async fn existe(&self, remote: &str) -> bool {
        self.sftp.symlink_metadata(remote).await.is_ok() || self.sftp.metadata(remote).await.is_ok()
    }

    /// Écrit `local` dans `remote` tel quel, repris s'il l'avait été à moitié.
    async fn envoyer(
        &self,
        local: &Path,
        remote: &str,
        refuser_ecrasement: bool,
        annulation: Option<&Annulation>,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        use tokio::io::AsyncSeekExt as _;

        let (total, mtime) = source_d_envoi(local).await?;
        let carte = self.carte_d_envoi(local, remote);
        if let Some(c) = &carte {
            self.adopter_l_ancienne_carte(local, remote, c).await;
        }
        purger_les_vieilles_cartes(carte.clone()).await;
        // Reprise éventuelle et refus d'un écrasement silencieux (voir
        // `plan_envoi`) : `deja` est l'octet où l'envoi doit reprendre.
        let deja = self
            .plan_envoi(
                local,
                remote,
                carte.as_deref(),
                total,
                mtime,
                refuser_ecrasement,
            )
            .await?;
        if total <= (2 * CHUNK) as u64 {
            verifier(annulation)?;
            return self.upload_with(local, remote, progress).await;
        }

        let mut source = tokio::fs::File::open(local)
            .await
            .with_context(|| format!("Ouverture local {}", local.display()))?;
        source
            .seek(std::io::SeekFrom::Start(deja))
            .await
            .context("Positionnement local")?;
        let droits = source.metadata().await.ok().and_then(|m| droits_locaux(&m));
        let mut distant = self.ouvrir_l_envoi(remote, deja, droits).await?;
        let mut reprise = Reprise {
            taille: total,
            mtime,
            faites: vec![(0, deja)],
            cible: Some(remote.to_string()),
            ..Reprise::default()
        };
        let mut fait = deja;
        let mut dernier_point = deja;
        let mut dernier_instant = std::time::Instant::now();
        progress(fait, total);
        let mut buf = vec![0u8; CHUNK];
        let envoi = async {
            loop {
                verifier(annulation)?;
                let n = source.read(&mut buf).await.context("Lecture locale")?;
                if n == 0 {
                    break;
                }
                distant
                    .write_all(&buf[..n])
                    .await
                    .context("Écriture distante")?;
                fait += n as u64;
                progress(fait, total.max(fait));
                if point_de_controle_du(
                    fait - dernier_point,
                    dernier_instant.elapsed(),
                    dernier_point == deja,
                ) {
                    // Vidé, donc sûrement chez le distant : la carte peut le dire.
                    distant.flush().await.context("Vidage distant")?;
                    dernier_point = fait;
                    dernier_instant = std::time::Instant::now();
                    reprise.faites = vec![(0, fait)];
                    if let Some(c) = &carte {
                        reprise.ecrire_async(c).await;
                    }
                }
            }
            distant.shutdown().await.context("Fermeture distante")?;
            anyhow::Ok(())
        }
        .await;
        if let Err(e) = envoi {
            // Ce qui a été vidé est acquis ; on l'inscrit pour la reprise. Une
            // annulation vide d'abord : tout ce qui est parti compte.
            if est_annule(&e) && distant.flush().await.is_ok() {
                reprise.faites = vec![(0, fait)];
                if let Some(c) = &carte {
                    reprise.ecrire_async(c).await;
                }
            }
            return Err(e);
        }
        // Seul un fichier plus court que prévu est incomplet : un fichier qui
        // a GROSSI pendant l'envoi (journal vivant) est parti en entier. Même
        // règle qu'`upload_with` et le téléchargement.
        anyhow::ensure!(
            fait >= total,
            "Envoi incomplet : {fait} octets envoyés sur {total} (le fichier local a changé pendant l'envoi)."
        );
        if let Some(c) = &carte {
            let _ = tokio::fs::remove_file(c).await;
        }
        Ok(fait)
    }

    /// Ce qu'il faut vérifier avant qu'un seul octet ne parte en relais, et le
    /// partiel qui recevra la copie chez la cible (avec la taille de la source).
    async fn preparer_relais(
        &self,
        remote: &str,
        cible: &SftpHandle,
        remote_cible: &str,
        refuser_ecrasement: bool,
    ) -> Result<(u64, String)> {
        // On lit d'abord les attributs (erreur propagée : un lien cassé ne doit
        // pas donner `total = 0` et une cible vide annoncée réussie), puis on
        // s'assure que la source S'OUVRE, sans rien créer chez la cible : une
        // source lisible par `stat` mais pas par `open` tronquerait sinon une
        // cible existante avant d'échouer.
        let source = self
            .sftp
            .metadata(remote)
            .await
            .with_context(|| format!("Lecture des attributs de {remote}"))?;
        let total = source.len();
        {
            let sonde = self
                .sftp
                .open(remote)
                .await
                .with_context(|| format!("Ouverture distant {remote}"))?;
            drop(sonde); // les bandes rouvrent leur propre descripteur
        }
        // Un nom propre à cette source : ce qu'une copie coupée y a laissé est à
        // elle, et se remplace ; tout autre fichier garde son nom.
        let marque = empreinte_courte(&[self.origine().unwrap_or_default(), remote]);
        let partiel = partiel_distant(remote_cible, &format!(".{marque}"));
        // `create(remote_cible)` TRONQUE un fichier du même nom chez la cible :
        // une copie unitaire refuse d'écraser une cible qui existe déjà ; la
        // copie de DOSSIER fusionne (`refuser_ecrasement = false`), comme
        // l'envoi.
        let en_place = cible.sftp.metadata(remote_cible).await.ok();
        if refuser_ecrasement && (en_place.is_some() || cible.existe(remote_cible).await) {
            anyhow::bail!(
                "Le fichier « {remote_cible} » existe déjà chez la cible : copie refusée pour ne pas l'écraser."
            );
        }
        // On écrit dans un partiel qu'on ne promeut qu'une fois tous les octets
        // arrivés : créer la cible d'emblée la tronquerait, et un relais
        // interrompu laisserait à sa place un fragment troué (les bandes
        // écrivent à des décalages disjoints), sans carte de reprise pour le
        // rattraper. Un relais qui échoue retire son partiel ; seul un arrêt brutal
        // ou une coupure en laisse un, que la copie suivante reprend de zéro.
        // Les droits dès la création : le contenu d'un fichier privé ne se lit
        // pas, même le temps de la copie.
        cible
            .creer_partiel(&partiel, en_place.unwrap_or(source).permissions)
            .await
            .context("Copie chez la cible")?
            .shutdown()
            .await
            .context("Fermeture distante")?;
        Ok((total, partiel))
    }

    /// Promeut un partiel distant sur son nom définitif, chez le serveur qui le
    /// porte. Si le renommage échoue, on dit où sont les octets plutôt que de
    /// les jeter : ils sont complets dans le partiel.
    ///
    /// `refuser_ecrasement` : une copie unitaire a vérifié au départ que la cible
    /// était libre. Un fichier apparu depuis reste, et la copie échoue.
    async fn promouvoir_distant(
        &self,
        partiel: &str,
        cible: &str,
        refuser_ecrasement: bool,
    ) -> Result<()> {
        if refuser_ecrasement {
            anyhow::ensure!(
                !self.existe(cible).await,
                "« {cible} » est apparu pendant la copie : il n'est pas écrasé (la copie \
                 complète est dans {partiel})"
            );
        } else if let Ok(en_place) = self.sftp.metadata(cible).await {
            return self.remplacer_distant(partiel, cible, &en_place).await;
        }
        self.sftp.rename(partiel, cible).await.with_context(|| {
            format!("Renommage vers {cible} (la copie complète est dans {partiel})")
        })
    }

    /// Remplace un fichier distant par un partiel complet, sans changer ce que le
    /// fichier est : son propriétaire, ses droits, et le lien s'il en est un. Un
    /// `secret.env` en 0600 à `app` ne devient pas lisible par tous, à `root`.
    ///
    /// Le partiel prend ces attributs, puis la place. Quand il ne le peut pas
    /// (compte ordinaire, fichier d'un autre), ou qu'il remplacerait un lien, son
    /// contenu est recopié dans le fichier en place.
    async fn remplacer_distant(
        &self,
        partiel: &str,
        cible: &str,
        en_place: &russh_sftp::protocol::FileAttributes,
    ) -> Result<()> {
        let lien = self
            .sftp
            .symlink_metadata(cible)
            .await
            .is_ok_and(|m| m.is_symlink());
        if lien || !self.donner_les_attributs(partiel, en_place).await {
            return self.recopier_dans(partiel, cible).await;
        }
        // Atomique où le serveur le sait (OpenSSH, par extension ; d'autres au
        // renommage simple) : le fichier ne manque à aucun instant. Sinon, celui
        // en place ne s'en va qu'après ce refus.
        if matches!(self.sftp.posix_rename(partiel, cible).await, Ok(true))
            || self.sftp.rename(partiel, cible).await.is_ok()
        {
            return Ok(());
        }
        self.sftp.remove_file(cible).await.with_context(|| {
            format!("Remplacement de {cible} (la copie complète est dans {partiel})")
        })?;
        self.sftp.rename(partiel, cible).await.with_context(|| {
            format!("Renommage vers {cible} (la copie complète est dans {partiel})")
        })
    }

    /// Donne à `chemin` le propriétaire et les droits de `modele`. Rend vrai s'il
    /// les porte bien, relus chez le serveur ; ce qu'il n'annonce pas est ignoré.
    async fn donner_les_attributs(
        &self,
        chemin: &str,
        modele: &russh_sftp::protocol::FileAttributes,
    ) -> bool {
        use russh_sftp::protocol::FileAttributes;
        let droits = |a: &FileAttributes| a.permissions.map(|p| p & 0o7777);
        let porte = |a: &FileAttributes| {
            (modele.uid.is_none() || a.uid == modele.uid)
                && (modele.gid.is_none() || a.gid == modele.gid)
                && (droits(modele).is_none() || droits(a) == droits(modele))
        };
        let Ok(avant) = self.sftp.metadata(chemin).await else {
            return false;
        };
        if porte(&avant) {
            return true;
        }
        // Le propriétaire d'abord : en changer efface les bits setuid et setgid.
        if (avant.uid, avant.gid) != (modele.uid, modele.gid) {
            let mut a = FileAttributes::empty();
            (a.uid, a.gid) = (modele.uid, modele.gid);
            let _ = self.sftp.set_metadata(chemin, a).await;
        }
        let mut a = FileAttributes::empty();
        a.permissions = droits(modele);
        let _ = self.sftp.set_metadata(chemin, a).await;
        self.sftp.metadata(chemin).await.is_ok_and(|a| porte(&a))
    }

    /// Recopie un partiel complet dans un fichier en place, chez le même serveur,
    /// puis retire le partiel. Coupée, elle laisse le partiel, que l'erreur nomme.
    async fn recopier_dans(&self, partiel: &str, cible: &str) -> Result<()> {
        use russh_sftp::protocol::OpenFlags;
        let recopie = async {
            let mut source = self.sftp.open(partiel).await?;
            let ouverte = self
                .sftp
                .open_with_flags(cible, OpenFlags::WRITE | OpenFlags::TRUNCATE)
                .await;
            let mut dest = match ouverte {
                Ok(d) => d,
                Err(e) => {
                    // La cible est intacte, la source aussi : la copie ne sert plus.
                    let _ = self.sftp.remove_file(partiel).await;
                    return Err(anyhow!(e).context(format!("Écriture dans {cible} refusée")));
                }
            };
            let mut buf = vec![0u8; CHUNK];
            loop {
                let garde = self.avant_lecture(LECTURE_MAX as u64).await;
                let n = source.read(&mut buf).await?;
                drop(garde);
                if n == 0 {
                    break;
                }
                dest.write_all(&buf[..n]).await?;
            }
            dest.shutdown().await?;
            anyhow::Ok(())
        };
        if let Err(e) = recopie.await {
            return Err(if self.existe(partiel).await {
                e.context(format!(
                    "Remplacement de {cible} (la copie complète est dans {partiel})"
                ))
            } else {
                e
            });
        }
        let _ = self.sftp.remove_file(partiel).await;
        Ok(())
    }

    /// Copie un fichier de ce serveur vers un autre, sans rien écrire en
    /// local : les octets ne font que traverser, par bandes, chaque bande
    /// avec son descripteur de lecture ici et son descripteur d'écriture
    /// là-bas.
    ///
    /// Comme le téléchargement, la copie passe par un `.part` chez la cible :
    /// interrompue, elle ne laisse rien, et le fichier qu'elle remplace reste
    /// entier jusqu'au dernier octet reçu.
    pub async fn relayer_vers(
        &self,
        remote: &str,
        cible: &SftpHandle,
        remote_cible: &str,
        refuser_ecrasement: bool,
        annulation: Option<&Annulation>,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        use russh_sftp::protocol::OpenFlags;
        use tokio::io::AsyncSeekExt as _;
        let _reserve = DistantReserve::prendre(cible.origine(), remote_cible)?;
        let (total, partiel) = self
            .preparer_relais(remote, cible, remote_cible, refuser_ecrasement)
            .await?;
        if total == 0 {
            // Taille 0 : inconnue (`/proc`, `/sys`, attribut absent), pas
            // « vide ». Comme le téléchargement, on lit jusqu'à la fin, d'un
            // seul flux.
            let copie = self
                .relayer_d_un_flux(remote, cible, &partiel, annulation, &mut progress)
                .await;
            return match copie {
                Ok(n) => {
                    cible
                        .promouvoir_distant(&partiel, remote_cible, refuser_ecrasement)
                        .await?;
                    Ok(n)
                }
                Err(e) => {
                    let _ = cible.sftp.remove_file(&partiel).await;
                    Err(e)
                }
            };
        }
        let partiel_ref: &str = &partiel;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
        let travaux: Vec<_> = bandes(total)
            .into_iter()
            .map(|(debut, fin)| {
                let tx = tx.clone();
                async move {
                    let mut source = self
                        .sftp
                        .open(remote)
                        .await
                        .with_context(|| format!("Ouverture distant {remote}"))?;
                    source
                        .seek(std::io::SeekFrom::Start(debut))
                        .await
                        .context("Positionnement source")?;
                    let mut dest = cible
                        .sftp
                        .open_with_flags(partiel_ref, OpenFlags::WRITE)
                        .await
                        .with_context(|| format!("Ouverture distant {partiel_ref}"))?;
                    dest.seek(std::io::SeekFrom::Start(debut))
                        .await
                        .context("Positionnement cible")?;
                    let mut buf = vec![0u8; CHUNK];
                    let mut reste = fin - debut;
                    while reste > 0 {
                        verifier(annulation)?;
                        let vise = usize::try_from(reste.min(CHUNK as u64)).unwrap_or(CHUNK);
                        let garde = self.avant_lecture(LECTURE_MAX as u64).await;
                        let n = source
                            .read(&mut buf[..vise])
                            .await
                            .context("Lecture source")?;
                        drop(garde);
                        if n == 0 {
                            break;
                        }
                        dest.write_all(&buf[..n]).await.context("Écriture cible")?;
                        reste -= n as u64;
                        let _ = tx.send(n as u64);
                    }
                    dest.shutdown().await.context("Fermeture cible")?;
                    anyhow::Ok(())
                }
            })
            .collect();
        drop(tx);
        let annonces = async {
            let mut fait = 0u64;
            while let Some(n) = rx.recv().await {
                fait += n;
                progress(fait, total);
            }
            fait
        };
        let (issues, fait) = tokio::join!(futures::future::join_all(travaux), annonces);
        let souci = issues.into_iter().find_map(Result::err).or_else(|| {
            (fait != total).then(|| {
                anyhow!(
                    "Copie incomplète : {fait} octets sur {total} (le fichier source a changé pendant la copie)."
                )
            })
        });
        if let Some(e) = souci {
            // Rien ne doit rester qui puisse se faire passer pour une copie
            // complète, ni encombrer la cible : le partiel s'en va avec l'échec.
            let _ = cible.sftp.remove_file(&partiel).await;
            return Err(e);
        }
        cible
            .promouvoir_distant(&partiel, remote_cible, refuser_ecrasement)
            .await?;
        Ok(fait)
    }

    /// Relaie un fichier de taille inconnue d'un seul flux, jusqu'à la fin de
    /// fichier, dans le partiel déjà créé chez la cible.
    async fn relayer_d_un_flux(
        &self,
        remote: &str,
        cible: &SftpHandle,
        partiel: &str,
        annulation: Option<&Annulation>,
        progress: &mut impl FnMut(u64, u64),
    ) -> Result<u64> {
        use russh_sftp::protocol::OpenFlags;
        let mut source = self
            .sftp
            .open(remote)
            .await
            .with_context(|| format!("Ouverture distant {remote}"))?;
        let mut dest = cible
            .sftp
            .open_with_flags(partiel, OpenFlags::WRITE)
            .await
            .with_context(|| format!("Ouverture distant {partiel}"))?;
        let mut buf = vec![0u8; CHUNK];
        let mut fait = 0u64;
        loop {
            verifier(annulation)?;
            let garde = self.avant_lecture(LECTURE_MAX as u64).await;
            let n = source.read(&mut buf).await.context("Lecture source")?;
            drop(garde);
            if n == 0 {
                break;
            }
            dest.write_all(&buf[..n]).await.context("Écriture cible")?;
            fait = fait.saturating_add(n as u64);
            progress(fait, fait);
        }
        dest.shutdown().await.context("Fermeture cible")?;
        Ok(fait)
    }

    /// Copie un dossier entier de ce serveur vers un autre, sans passer par le
    /// disque local. Rend les octets copiés ; une entrée écartée (voir
    /// [`relayer_dir_bilan`](Self::relayer_dir_bilan)) est signalée au journal.
    pub async fn relayer_dir_vers(
        &self,
        remote_dir: &str,
        cible: &SftpHandle,
        remote_cible: &str,
        annulation: Option<&Annulation>,
        progress: impl FnMut(Avancement),
    ) -> Result<u64> {
        let bilan = self
            .relayer_dir_bilan(remote_dir, cible, remote_cible, annulation, progress)
            .await?;
        if !bilan.ecartes.is_empty() {
            tracing::warn!(
                "{} : {} entrée(s) non copiée(s) : {:?}",
                remote_dir,
                bilan.ecartes.len(),
                bilan.ecartes
            );
        }
        Ok(bilan.octets)
    }

    /// Comme [`relayer_dir_vers`](Self::relayer_dir_vers), avec la liste des
    /// entrées écartées, pour que l'interface la montre : un nom qui porte
    /// `\` (que la cible, si elle est sous Windows, lirait comme un
    /// séparateur, de quoi sortir du dossier) ou le suffixe d'un partiel
    /// d'Avash.
    pub async fn relayer_dir_bilan(
        &self,
        remote_dir: &str,
        cible: &SftpHandle,
        remote_cible: &str,
        annulation: Option<&Annulation>,
        progress: impl FnMut(Avancement),
    ) -> Result<BilanDossier> {
        let Parcours {
            entrees: parcours,
            liens,
            refuses: mut illisibles,
        } = self.parcourir(remote_dir).await?;
        let NomsLocaux {
            gardees, ecartes, ..
        } = noms_locaux(parcours, RegleDisque::Relais);
        let entrees: Vec<EntreeDistante> = gardees.into_iter().map(|(e, _)| e).collect();
        let total = somme(entrees.iter().map(|e| e.taille));
        if cible.sftp.metadata(remote_cible).await.is_err() {
            cible.mkdir(remote_cible).await?;
        }
        // Les dossiers d'abord, dans l'ordre ; les fichiers ensuite, plusieurs
        // à la fois.
        for e in entrees.iter().filter(|e| e.dossier) {
            verifier(annulation)?;
            let chez_cible = joindre(remote_cible, &e.chemin);
            if cible.sftp.metadata(&chez_cible).await.is_err() {
                match cible.mkdir(&chez_cible).await {
                    // Comme à l'envoi : ce qu'il contient se refusera à son tour,
                    // et se dira.
                    Err(err) if refus_isole(&err) => illisibles.push(e.chemin.clone()),
                    autre => autre?,
                }
            }
        }
        let fichiers: Vec<(&EntreeDistante, u32)> = entrees
            .iter()
            .filter(|e| !e.dossier)
            .map(|e| (e, places_pour(e.taille)))
            .collect();
        let refuses = Refuses::default();
        let laisses = &refuses;
        let nombre = fichiers.len();
        let octets = en_vol(
            fichiers,
            total,
            annulation,
            progress,
            move |e, arret, tx| async move {
                verifier(Some(&arret))?;
                let suivi = Rapporteur::nouveau(e.chemin.clone(), tx);
                let issue = self
                    .relayer_vers(
                        &joindre(remote_dir, &e.chemin),
                        cible,
                        &joindre(remote_cible, &e.chemin),
                        // Fusion volontaire dans l'arborescence cible déjà là ;
                        // le fichier correspondant déjà présent n'est remplacé
                        // qu'une fois sa relève complète (partiel promu),
                        // jamais avant.
                        false,
                        Some(&arret),
                        |f, _| suivi.avance(f),
                    )
                    .await
                    .map_err(|err| avec_le_fichier(err, &e.chemin));
                let n = laisses.absorber(issue, &e.chemin, &suivi)?;
                suivi.fini(n);
                Ok(n)
            },
        )
        .await?;
        Ok(BilanDossier {
            octets,
            ecartes,
            liens,
            refuses: [illisibles, refuses.rendre(nombre)?].concat(),
            ..BilanDossier::default()
        })
    }
}

/// Ce qu'un transfert de dossier a fait.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BilanDossier {
    /// Octets reçus.
    pub octets: u64,
    /// Entrées écartées (chemins relatifs à la racine), parce que le disque
    /// local ne peut pas les nommer ; ce qu'elles contiennent l'est aussi.
    pub ecartes: Vec<String>,
    /// Noms transcrits pour le disque local : chemin distant, puis chemin
    /// local, relatifs à la racine.
    pub transcrits: Vec<(String, String)>,
    /// Liens symboliques et fichiers spéciaux, non transférés.
    pub liens: Vec<String>,
    /// À la reprise d'un dossier : fichiers déjà là, autres que ceux du serveur,
    /// donc modifiés ici ou là-bas depuis. Gardés tels quels.
    pub differents: Vec<String>,
    /// Éléments que les droits interdisent, ou disparus pendant le transfert.
    pub refuses: Vec<String>,
}

/// Ce qu'un parcours devient sur le disque local : les entrées gardées,
/// chacune avec son chemin local, celles qu'on écarte, et les noms transcrits.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct NomsLocaux {
    pub gardees: Vec<(EntreeDistante, String)>,
    pub ecartes: Vec<String>,
    pub transcrits: Vec<(String, String)>,
}

/// Ce que le disque qui reçoit un dossier accepte comme noms, et ce qu'il
/// confond.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegleDisque {
    /// Linux et les autres Unix : tout nom POSIX, la casse distingue.
    Sensible,
    /// Windows : la règle NTFS (transcription `%XX` des noms qu'il refuse,
    /// `\` compris), et la casse ne distingue pas.
    Ntfs,
    /// macOS : APFS (et HFS+) ne distinguent pas la casse par défaut.
    Apfs,
    /// Relais d'un serveur à l'autre : rien n'est écrit en local, mais la
    /// cible peut être un serveur Windows, qui lirait `\` comme un séparateur.
    Relais,
}

impl RegleDisque {
    /// La règle du disque local de cette plateforme. Sous macOS, on suppose
    /// le cas par défaut (insensible à la casse) : supposer l'inverse ferait
    /// écraser, supposer celui-ci ne coûte, sur un volume sensible à la
    /// casse, qu'un homonyme écarté et signalé.
    #[must_use]
    pub fn locale() -> Self {
        if cfg!(windows) {
            Self::Ntfs
        } else if cfg!(target_os = "macos") {
            Self::Apfs
        } else {
            Self::Sensible
        }
    }

    /// Le nom qu'une entrée prend sous cette règle, ou `None` si elle est
    /// écartée : un nom qu'Avash dérive pour ses partiels et ses cartes de
    /// reprise (`SUFFIXE_PARTIEL`) ne peut pas arriver à côté de son vrai
    /// fichier sans le remplacer en plein transfert.
    fn nom(self, nom: &str) -> Option<String> {
        if nom_derive(nom) {
            return None;
        }
        match self {
            Self::Ntfs => transcrire_pour_windows(nom),
            Self::Relais => (!nom.contains('\\')).then(|| nom.to_owned()),
            Self::Sensible | Self::Apfs => Some(nom.to_owned()),
        }
    }

    /// Un chemin tel que ce disque le compare.
    fn cle(self, chemin: &str) -> String {
        match self {
            Self::Ntfs => cle_ntfs(chemin),
            Self::Apfs => chemin.chars().flat_map(char::to_lowercase).collect(),
            Self::Sensible | Self::Relais => chemin.to_owned(),
        }
    }
}

/// Donne à chaque entrée d'un parcours un chemin que le disque qui reçoit peut
/// créer, selon sa `regle`.
///
/// Les noms à deux-points sont courants sous Linux (messages d'un Maildir
/// `1700000000.M1P2.hote:2,S`, horodatages ISO `sauvegarde-10:00.tar`) : sous
/// Windows, ils sont transcrits comme le fait `WinSCP`
/// ([`transcrire_pour_windows`] : `10:00` devient `10%3A00`) et listés dans le
/// bilan. Deux entrées que le disque confond (casse sous Windows et macOS, ou
/// transcription qui tomberait sur un voisin) ne s'écrasent pas : une seule
/// est gardée, l'autre est écartée ; un nom sans transcription sûre l'est
/// aussi, comme un nom dérivé d'Avash. Une entrée écartée est rendue une fois,
/// sans le contenu d'un dossier écarté, qui part avec lui. La règle d'évasion
/// POSIX (`..`, `/`, NUL) n'est pas ici : elle arrête toujours le parcours.
pub(crate) fn noms_locaux(entrees: Vec<EntreeDistante>, regle: RegleDisque) -> NomsLocaux {
    // Premier passage : le chemin local de chaque entrée, s'il en a un.
    let candidats: Vec<Option<String>> = entrees
        .iter()
        .map(|e| {
            e.chemin
                .split('/')
                .map(|nom| regle.nom(nom))
                .collect::<Option<Vec<_>>>()
                .map(|parties| parties.join("/"))
        })
        .collect();
    // Chaque chemin local, tel que le disque le compare : sous Windows, NTFS
    // passe chaque caractère en majuscule (sa table `$UpCase`), si bien que
    // `ς` et `σ`, ou `README` et `readme`, désignent le même fichier ; APFS
    // confond de même `README` et `readme`. Deux entrées qui y tombent
    // ensemble se marcheraient dessus. Une seule l'obtient : la première qui
    // porte son nom tel quel, à défaut la première transcrite ; les autres
    // sont écartées. Un parcours peut compter cent mille entrées (un
    // Maildir) : pas de recherche quadratique.
    let cle = |c: &str| regle.cle(c);
    let mut elus: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, (e, c)) in entrees.iter().zip(&candidats).enumerate() {
        let Some(c) = c else { continue };
        let tel_quel = *c == e.chemin;
        elus.entry(cle(c))
            .and_modify(|elu| {
                let elu_tel_quel =
                    candidats[*elu].as_deref() == Some(entrees[*elu].chemin.as_str());
                if tel_quel && !elu_tel_quel {
                    *elu = i;
                }
            })
            .or_insert(i);
    }
    let mut sortie = NomsLocaux::default();
    let mut ecartes_vus = std::collections::HashSet::new();
    for (i, (e, candidat)) in entrees.into_iter().zip(candidats).enumerate() {
        // Sous un dossier déjà écarté : part avec lui, sans être redit.
        if ancetres(&e.chemin).any(|a| ecartes_vus.contains(a)) {
            continue;
        }
        let local = match candidat {
            Some(local) if elus[&cle(&local)] == i => local,
            // Pas de transcription sûre, ou un autre a déjà ce nom.
            _ => {
                ecartes_vus.insert(e.chemin.clone());
                sortie.ecartes.push(e.chemin);
                continue;
            }
        };
        let nom_distant = e.chemin.rsplit('/').next().unwrap_or_default();
        let nom_local = local.rsplit('/').next().unwrap_or_default();
        if nom_distant != nom_local {
            sortie.transcrits.push((e.chemin.clone(), local.clone()));
        }
        sortie.gardees.push((e, local));
    }
    sortie
}

/// Un chemin tel que NTFS le compare : chaque caractère passé en majuscule,
/// sauf ceux dont la majuscule tient en plusieurs caractères (`ß`), que NTFS
/// laisse tels quels.
fn cle_ntfs(chemin: &str) -> String {
    chemin
        .chars()
        .map(|c| {
            let mut haut = c.to_uppercase();
            match (haut.next(), haut.next()) {
                (Some(h), None) => h,
                _ => c,
            }
        })
        .collect()
}

/// Les préfixes stricts d'un chemin relatif : `a/b/c` donne `a`, puis `a/b`.
fn ancetres(chemin: &str) -> impl Iterator<Item = &str> {
    chemin.match_indices('/').map(move |(i, _)| &chemin[..i])
}

/// Le nom qu'un fichier distant prend sur un disque Windows : lui-même s'il
/// s'y crée tel quel, sinon sa transcription à la manière de `WinSCP`, ou
/// `None` s'il n'en a pas de sûre.
///
/// Chaque caractère que NTFS refuse (`< > : " | ? *`, contrôle) ou lit comme
/// un séparateur (`\`, licite dans un nom POSIX) devient `%XX`
/// (octets UTF-8 en hexadécimal majuscule), comme le point ou l'espace final
/// qu'il retirerait, et la première lettre d'un nom de périphérique (`CON`
/// devient `%43ON`). Dans un nom transcrit, le `%` lui-même devient `%25` : la
/// transcription se relit sans ambiguïté. Un nom qui se crée déjà tel quel
/// n'est jamais touché, `%` compris. Le résultat repasse par les deux gardes
/// (évasion et NTFS) : un `C:x` devient `C%3Ax` et reste dans son dossier.
#[must_use]
pub fn transcrire_pour_windows(nom: &str) -> Option<String> {
    use std::fmt::Write as _;
    if !composant_posix(nom) {
        return None;
    }
    if nom_representable_localement(nom, true) {
        return Some(nom.to_owned());
    }
    let reserve = nom_reserve_windows(nom);
    let total = nom.chars().count();
    let mut sortie = String::with_capacity(nom.len() + 8);
    for (i, c) in nom.chars().enumerate() {
        let coder = matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '%' | '\\')
            || u32::from(c) < 0x20
            || (i + 1 == total && matches!(c, '.' | ' '))
            || (i == 0 && reserve);
        if coder {
            let mut octets = [0u8; 4];
            for o in c.encode_utf8(&mut octets).bytes() {
                let _ = write!(sortie, "%{o:02X}");
            }
        } else {
            sortie.push(c);
        }
    }
    // Chaque caractère codé triple : un nom de plus de 255 unités UTF-16 est
    // écarté plutôt que de faire échouer tout le dossier.
    (sortie.encode_utf16().count() <= 255
        && nom_sans_evasion(&sortie)
        && nom_representable_localement(&sortie, true))
    .then_some(sortie)
}

/// Le nom local d'un fichier ou d'un dossier téléchargé à la racine d'un
/// transfert : le nom distant, transcrit sous Windows s'il le faut, vérifié
/// AVANT d'être joint au dossier local.
///
/// # Errors
/// Si le nom sort du dossier, ou s'il n'a pas de transcription sûre.
pub fn nom_local_telechargeable(nom: &str, windows: bool) -> Result<String> {
    let local = if windows {
        transcrire_pour_windows(nom)
    } else {
        Some(nom.to_owned())
    };
    let Some(local) = local else {
        return nom_distant_telechargeable(nom, windows).map(|()| nom.to_owned());
    };
    nom_distant_telechargeable(&local, windows)?;
    Ok(local)
}
/// Un nom qu'on peut créer tel quel sur le disque local. Sous Windows
/// (`windows`), NTFS refuse `< > : " | ? *` et les caractères de contrôle,
/// lit `\` comme un séparateur,
/// retire un point ou une espace final (et retombe sur un autre nom), et lit
/// CON, NUL, COM1… comme des périphériques. Pure, la plateforme en paramètre :
/// la règle se teste partout.
pub(crate) fn nom_representable_localement(nom: &str, windows: bool) -> bool {
    !windows
        || !(piege_ntfs(nom)
            || nom.contains(['<', '>', '"', '|', '?', '*', '\\'])
            || nom.chars().any(|c| u32::from(c) < 0x20))
}

/// Refuse la cible locale d'un fichier unique dont le nom ne se crée pas tel
/// quel sur le disque local (`windows` : la règle NTFS s'applique).
///
/// L'interface nomme la cible d'après le nom distant : sous Windows, `cur:x`
/// (Maildir) s'écrirait dans le flux de données alternatif `x` d'un fichier
/// `cur`, invisible de l'explorateur, et `CON` dans le périphérique console.
/// Même règle que le dossier (`nom_representable_localement`), mais ici il n'y
/// a rien d'autre à faire arriver : on refuse et on dit pourquoi.
pub(crate) fn cible_locale_nommable(local: &Path, windows: bool) -> Result<()> {
    // Un chemin relatif ici est le signe d'une jointure détournée (sous
    // Windows, `dossier.join("C:x")` rend `C:x`, relatif au lecteur) ; jamais
    // une cible légitime.
    anyhow::ensure!(
        local.is_absolute(),
        "Cible de téléchargement inattendue ({}) : un chemin absolu est exigé, rien \
         n'est écrit.",
        local.display()
    );
    let Some(nom) = local.file_name().and_then(|n| n.to_str()) else {
        return Ok(());
    };
    if !nom_representable_localement(nom, windows) {
        anyhow::bail!(
            "Le nom « {nom} » ne peut pas être créé tel quel sous Windows (caractère \
             interdit, nom réservé ou point final) : téléchargement refusé, rien \
             n'est écrit. Renommez le fichier sur le serveur pour le récupérer."
        );
    }
    Ok(())
}

/// Le nom distant d'un fichier ou d'un dossier qu'on télécharge à la racine
/// d'un transfert, vérifié AVANT d'être joint au dossier local.
///
/// Sous Windows, joindre `C:evil.dll` au dossier de téléchargement remplace
/// tout le chemin (préfixe de lecteur), et vérifier le seul dernier composant
/// de la cible (`evil.dll`) le laisserait sortir du dossier. Règle d'évasion
/// POSIX (`composant_posix`) partout, règle NTFS sous `windows`, où `\` est
/// aussi un séparateur.
///
/// # Errors
/// Si le nom sort du dossier ou ne peut pas être créé tel quel.
pub fn nom_distant_telechargeable(nom: &str, windows: bool) -> Result<()> {
    if !composant_posix(nom) || !nom_representable_localement(nom, windows) {
        anyhow::bail!(
            "Le nom distant « {nom} » ne peut pas être créé tel quel dans le dossier \
             de téléchargement (séparateur, lecteur, caractère interdit sous Windows \
             ou nom réservé) : téléchargement refusé, rien n'est écrit."
        );
    }
    Ok(())
}

/// Les pièges NTFS d'un nom que le reste du chemin ne voit pas : flux de
/// données alternatif (« : »), point ou espace final retiré, nom réservé.
fn piege_ntfs(nom: &str) -> bool {
    nom.contains(':') || nom.ends_with('.') || nom.ends_with(' ') || nom_reserve_windows(nom)
}

/// Un nom qui ne fait pas sortir du dossier où on le recopie, sur quelque
/// système que ce soit : un seul composant, sans séparateur (`/` ni `\`) ni
/// octet nul, ni `.` ni `..`.
pub(crate) fn nom_sans_evasion(nom: &str) -> bool {
    composant_posix(nom) && !nom.contains('\\')
}

/// Un composant de chemin POSIX : ni vide, ni `.`, ni `..`, sans `/` ni octet
/// nul. `\` y est un caractère ordinaire (unités systemd échappées) ; c'est
/// la règle du disque qui reçoit qui en décide (`RegleDisque`). Commun à tous
/// les parcours de serveur (voir `parcourir`).
pub(crate) fn composant_posix(nom: &str) -> bool {
    !nom.is_empty() && nom != "." && nom != ".." && !nom.contains(['/', '\0'])
}

/// Un nom d'entrée qu'on accepte de recopier tel quel sous un dossier, et
/// plus largement un nom de fichier qu'on accepte de créer : un seul
/// composant, sans séparateur ni octet nul, ni `.` ni `..`. Un serveur SFTP
/// peut annoncer n'importe quoi et un nom de clé vient de l'utilisateur ;
/// c'est ici que ça s'arrête.
///
/// Sous Windows on écarte en plus les pièges NTFS que le reste du chemin ne
/// voit pas : « cle:pro » désigne le flux de données alternatif « pro » du
/// fichier « cle », invisible du panneau. Les noms réservés (CON, NUL,
/// COM1…) désignent un périphérique et non un fichier, et un point ou une
/// espace final est retiré par le système, ce qui fait retomber sur un autre
/// nom.
pub(crate) fn nom_d_entree_sur(nom: &str) -> bool {
    nom_sans_evasion(nom) && !(cfg!(windows) && piege_ntfs(nom))
}

/// Vrai si `nom` est un nom de périphérique réservé par Windows (CON, PRN,
/// AUX, NUL, COM1-9, LPT1-9), quelle que soit la casse et même suivi d'une
/// extension : `com1.txt` désigne toujours le port série, pas un fichier.
/// Le calcul ne dépend pas du système hôte, ce qui rend la règle testable
/// partout ; l'appel n'est fait que sous Windows.
pub(crate) fn nom_reserve_windows(nom: &str) -> bool {
    // Le radical est la partie avant le premier point (con.txt -> con), puis
    // débarrassée des espaces finaux, que Windows retire aussi.
    let radical = nom.split('.').next().unwrap_or(nom).trim_end_matches(' ');
    let haut = radical.to_ascii_uppercase();
    // COM0 à COM9 et LPT0 à LPT9, plus les chiffres en exposant ¹ ² ³ que
    // Windows lit aussi comme des chiffres.
    let numero = haut
        .strip_prefix("COM")
        .or_else(|| haut.strip_prefix("LPT"));
    // CONIN$ et CONOUT$ : la console, pour l'API Win32.
    matches!(
        haut.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || numero.is_some_and(|n| {
        matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
            || matches!(n, "\u{b9}" | "\u{b2}" | "\u{b3}")
    })
}

/// Concatène un dossier distant et un chemin relatif (séparateur `/`).
fn joindre(dir: &str, rel: &str) -> String {
    if dir.is_empty() || dir == "." {
        rel.to_owned()
    } else if dir.ends_with('/') {
        format!("{dir}{rel}")
    } else {
        format!("{dir}/{rel}")
    }
}

/// Un chemin relatif local en texte à séparateurs `/`, tel que le distant le veut.
fn rel_texte(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Résolveur de chemin de téléchargement local par défaut.
///
/// Le repli passe par `repertoire_personnel()`, le point d'entrée unique du
/// crate, et non par `dirs::home_dir()` : sous `AVASH_HOME` (les tests, ou une
/// installation qui isole sa configuration), tout reste sous ce toit.
/// `dirs::download_dir()` ignore la variable et, sous Windows, rendrait le
/// dossier Téléchargements de l'utilisateur, hors du bac à sable des tests. Le
/// sous-dossier des téléchargements y est pris s'il existe, le foyer sinon.
#[must_use]
pub fn default_local_dir() -> PathBuf {
    if std::env::var_os("AVASH_HOME").is_some_and(|v| !v.is_empty()) {
        if let Some(foyer) = crate::repertoire_personnel() {
            return ["Téléchargements", "Downloads"]
                .iter()
                .map(|n| foyer.join(n))
                .find(|d| d.is_dir())
                .unwrap_or(foyer);
        }
    }
    dossier_de_reception(dirs::download_dir(), crate::repertoire_personnel())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Où écrire ce qu'envoie un serveur : le dossier des téléchargements du
/// système, sinon `Téléchargements` ou `Downloads` sous le répertoire personnel
/// (`Downloads`, à créer, si aucun n'existe). **Jamais** le répertoire personnel
/// lui-même, ni un de ses ancêtres, ni un chemin relatif. `None` sans
/// répertoire personnel.
///
/// `dirs::download_dir()` ne rend rien sans `user-dirs.dirs`, et le répertoire
/// personnel quand il porte `XDG_DOWNLOAD_DIR="$HOME/"` (réglage courant, qui
/// désactive le dossier selon XDG) : un serveur y déposerait `.bash_profile` ou
/// `.config/autostart/x.desktop`.
#[must_use]
pub fn dossier_de_reception(
    telechargements: Option<PathBuf>,
    maison: Option<PathBuf>,
) -> Option<PathBuf> {
    let maison = maison.filter(|m| m.is_absolute())?;
    if let Some(t) = telechargements.filter(|t| t.is_absolute() && !maison.starts_with(t)) {
        return Some(t);
    }
    Some(
        ["Téléchargements", "Downloads"]
            .iter()
            .map(|n| maison.join(n))
            .find(|d| d.is_dir())
            .unwrap_or_else(|| maison.join("Downloads")),
    )
}

#[cfg(test)]
mod tests_bandes {
    use super::{bandes, joindre, point_de_controle_du, rel_texte, RegleDisque, Reprise, CHUNK};

    /// Passé le premier point de contrôle d'envoi (toujours à 4 Mio), il faut
    /// deux secondes ET 4 Mio depuis le précédent : ni un lien rapide freiné
    /// par un `fsync` distant à chaque fraction de seconde, ni un lien lent qui
    /// en paierait un pour quelques octets.
    #[test]
    fn le_point_de_controle_suit_le_temps_et_non_les_octets() {
        use std::time::Duration;
        const MIO: u64 = 1024 * 1024;
        let deux_s = Duration::from_secs(2);
        assert!(point_de_controle_du(4 * MIO, deux_s, false));
        assert!(point_de_controle_du(
            400 * MIO,
            Duration::from_secs(5),
            false
        ));
        assert!(
            !point_de_controle_du(400 * MIO, Duration::from_millis(1999), false),
            "un lien rapide ne vide pas sa file à chaque fraction de seconde"
        );
        assert!(
            !point_de_controle_du(4 * MIO - 1, Duration::from_secs(60), false),
            "un lien lent ne paie pas un fsync distant pour quelques octets"
        );
        assert!(
            point_de_controle_du(4 * MIO, Duration::ZERO, true),
            "le premier point tombe à 4 Mio, sans attendre"
        );
        assert!(!point_de_controle_du(4 * MIO - 1, Duration::ZERO, true));
    }

    /// Une carte de reprise qui ne s'écrit pas (répertoire devenu fichier,
    /// disque plein) est nommée au journal.
    #[test]
    fn une_carte_de_reprise_non_ecrite_est_signalee_au_journal() {
        let dir = std::env::temp_dir().join(format!("avash-carte-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fichier"), b"x").unwrap();
        // Le parent de la carte est un fichier : impossible d'y écrire.
        let carte = dir.join("fichier").join("x.part.reprise");
        let ((), journal) =
            crate::testutil::avertissements_pendant(|| Reprise::default().ecrire(&carte));
        assert!(
            journal.iter().any(|l| l.contains("x.part.reprise")),
            "le journal nomme la carte : {journal:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Les bandes couvrent exactement le fichier, sans trou ni recouvrement,
    /// et il n'y en a jamais plus de huit.
    #[test]
    fn les_bandes_couvrent_le_fichier_sans_trou() {
        for total in [
            1u64,
            CHUNK as u64,
            3 * CHUNK as u64 + 17,
            100 * CHUNK as u64,
        ] {
            let b = bandes(total);
            assert!(!b.is_empty() && b.len() <= 8, "{total} : {b:?}");
            assert_eq!(b[0].0, 0);
            assert_eq!(b.last().unwrap().1, total);
            for w in b.windows(2) {
                assert_eq!(w[0].1, w[1].0, "trou ou recouvrement : {w:?}");
            }
        }
        assert_eq!(bandes(0), [] as [(u64, u64); 0]);
    }

    /// Une carte ne vaut que pour le même fichier : même taille, même date.
    #[test]
    fn une_carte_ne_vaut_que_pour_le_meme_fichier() {
        let r = Reprise {
            taille: 10,
            mtime: Some(5),
            faites: vec![(0, 5)],
            ..Reprise::default()
        };
        assert!(r.vaut_pour(10, Some(5)));
        assert!(!r.vaut_pour(11, Some(5)));
        assert!(!r.vaut_pour(10, Some(6)));
        assert!(!r.vaut_pour(10, None));
    }

    /// Une carte d'envoi ne vaut que pour la cible distante qu'elle porte :
    /// une carte laissée par un envoi interrompu vers `/a/backup.sql` ne doit
    /// pas servir à un envoi vers `/b/backup.sql`, sous peine de greffer la
    /// queue du fichier au milieu d'un fichier distant sans rapport.
    #[test]
    fn une_carte_d_envoi_ne_vaut_que_pour_la_meme_cible_distante() {
        let r = Reprise {
            taille: 10,
            mtime: Some(5),
            faites: vec![(0, 4)],
            cible: Some("/a/backup.sql".into()),
            ..Reprise::default()
        };
        assert!(r.vise("/a/backup.sql"));
        assert!(!r.vise("/b/backup.sql"), "chemin distant différent");
        // Une vieille carte sans cible enregistrée ne vaut pour aucun envoi :
        // mieux vaut repartir de zéro que se greffer sur un fichier inconnu.
        let ancienne = Reprise {
            cible: None,
            ..r.clone()
        };
        assert!(!ancienne.vise("/a/backup.sql"));
    }

    /// La purge des cartes d'envoi ne retire que des cartes (et leurs
    /// temporaires) plus vieilles que la garde : ni la carte de l'envoi en
    /// cours, ni un autre fichier, ni un lien, ni un dossier.
    #[test]
    fn la_purge_des_cartes_d_envoi_ne_retire_que_les_vieilles_cartes() {
        use super::purger_cartes_d_envoi;
        use std::time::{Duration, SystemTime};
        let d = std::env::temp_dir().join(format!("avash-purge-cartes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let carte = |c: &str| format!("{}.json", c.repeat(64));
        let vieille = d.join(carte("a"));
        let temporaire = d.join(format!("{}.tmp-1f", carte("b")));
        let en_cours = d.join(carte("c"));
        let recente = d.join(carte("d"));
        let etranger = d.join("notes.json");
        for f in [&vieille, &temporaire, &en_cours, &recente, &etranger] {
            std::fs::write(f, b"{}").unwrap();
        }
        std::fs::create_dir(d.join(carte("e"))).unwrap();
        let maintenant = SystemTime::now() + Duration::from_hours(40 * 24);
        // `recente` est écrite après le « maintenant » simulé moins la garde.
        let garde = Duration::from_hours(30 * 24);
        std::fs::File::options()
            .write(true)
            .open(&recente)
            .unwrap()
            .set_modified(maintenant - Duration::from_hours(1))
            .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&etranger, d.join(carte("f"))).unwrap();
        assert_eq!(
            purger_cartes_d_envoi(&d, garde, maintenant, Some(&en_cours)),
            2
        );
        assert!(!vieille.exists() && !temporaire.exists());
        assert!(en_cours.exists() && recente.exists() && etranger.exists());
        assert!(d.join(carte("e")).is_dir());
        #[cfg(unix)]
        assert!(d.join(carte("f")).symlink_metadata().is_ok());
        assert_eq!(
            purger_cartes_d_envoi(&d.join("absent"), garde, maintenant, None),
            0
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un serveur hostile qui nomme une entrée « ../évasion » ferait écrire
    /// hors du dossier local.
    #[test]
    fn un_nom_d_entree_qui_sort_du_dossier_est_refuse() {
        use super::nom_d_entree_sur;
        assert!(nom_d_entree_sur("rapport.md"));
        assert!(nom_d_entree_sur("..rapport"));
        assert!(!nom_d_entree_sur(".."));
        assert!(!nom_d_entree_sur("."));
        assert!(!nom_d_entree_sur(""));
        assert!(!nom_d_entree_sur("../evasion"));
        assert!(!nom_d_entree_sur("a/b"));
        assert!(!nom_d_entree_sur("a\\b"));
        assert!(!nom_d_entree_sur("nul\0"));
    }

    /// La règle d'évasion vaut partout et pour tout transfert ; la règle NTFS
    /// ne vaut que pour un disque Windows, sans arrêter le dossier.
    #[test]
    fn un_nom_a_deux_points_n_est_ecarte_que_du_disque_windows() {
        use super::{nom_representable_localement, nom_sans_evasion};
        for nom in [
            "1700000000.M1P2.hote:2,S",
            "sauvegarde-10:00.tar",
            "CON",
            "a?b",
            "fin.",
        ] {
            assert!(nom_sans_evasion(nom), "{nom} ne sort pas du dossier");
            assert!(nom_representable_localement(nom, false), "{nom} sous Linux");
            assert!(
                !nom_representable_localement(nom, true),
                "{nom} sous Windows"
            );
        }
        assert!(nom_representable_localement("rapport.md", true));
        assert!(!nom_sans_evasion(".."));
        assert!(!nom_sans_evasion("a\\b"));
    }

    /// Le téléchargement d'un fichier unique applique la même garde que celui
    /// d'un dossier (`nom_representable_localement`) : sous Windows, `cur:x`
    /// (Maildir) s'écrirait dans un flux de données alternatif invisible, et
    /// `CON` dans le périphérique console. La cible est refusée, avec un
    /// message qui dit pourquoi.
    #[test]
    fn un_fichier_unique_au_nom_impossible_sous_windows_est_refuse() {
        use super::cible_locale_nommable;
        let dossier = std::env::temp_dir().join("telechargements");
        for nom in ["cur:x", "CON", "nul.txt", "a?b", "fin."] {
            let e = cible_locale_nommable(&dossier.join(nom), true)
                .expect_err(nom)
                .to_string();
            assert!(e.contains(nom) && e.contains("Windows"), "{nom} : {e}");
            cible_locale_nommable(&dossier.join(nom), false)
                .unwrap_or_else(|e| panic!("{nom} hors Windows : {e}"));
        }
        cible_locale_nommable(&dossier.join("rapport.md"), true).unwrap();
    }

    /// Sous Windows, un nom distant `C:evil.dll` joint au dossier de
    /// téléchargement remplace tout le chemin (préfixe de lecteur). Le nom
    /// distant se vérifie donc AVANT la jointure, règle de la plateforme en
    /// paramètre pour que le cas se teste partout, et la cible doit rester un
    /// chemin absolu.
    #[test]
    fn un_nom_distant_a_prefixe_de_lecteur_ne_sort_pas_du_dossier() {
        use super::{cible_locale_nommable, nom_distant_telechargeable};
        for nom in [
            "C:evil.dll",
            "D:x",
            "c:",
            "cur:x",
            "COM0",
            "LPT0",
            "COM\u{b9}",
            "lpt\u{b3}.txt",
        ] {
            let e = nom_distant_telechargeable(nom, true)
                .expect_err(nom)
                .to_string();
            assert!(e.contains(nom), "{nom} : {e}");
        }
        for nom in ["..", ".", "", "a/b"] {
            assert!(nom_distant_telechargeable(nom, false).is_err(), "{nom:?}");
            assert!(nom_distant_telechargeable(nom, true).is_err(), "{nom:?}");
        }
        // `\` est un séparateur sous Windows seulement.
        assert!(nom_distant_telechargeable("a\\b", true).is_err());
        nom_distant_telechargeable("a\\b", false).unwrap();
        nom_distant_telechargeable("C:evil.dll", false).unwrap();
        nom_distant_telechargeable("rapport.md", true).unwrap();
        // Ce qu'une jointure à préfixe aurait produit : un chemin relatif au
        // lecteur, jamais une cible acceptable.
        assert!(cible_locale_nommable(std::path::Path::new("evil.dll"), false).is_err());
    }

    fn entree(chemin: &str, dossier: bool) -> super::EntreeDistante {
        super::EntreeDistante {
            chemin: chemin.to_owned(),
            dossier,
            taille: 1,
            mtime: None,
            droits: None,
        }
    }

    /// Un dossier Maildir arrive entier sous Windows, ses noms transcrits et
    /// listés ; hors Windows, rien ne change.
    #[test]
    fn un_dossier_transcrit_ce_que_windows_ne_sait_pas_nommer() {
        use super::noms_locaux;
        let parcours = vec![
            entree("Maildir", true),
            entree("Maildir/cur:x", true),
            entree("a.txt", false),
            entree("Maildir/1.M1:2,S", false),
            entree("Maildir/cur:x/y", false),
            entree("Maildir/propre", false),
        ];
        let n = noms_locaux(parcours.clone(), RegleDisque::Ntfs);
        let locaux: Vec<&str> = n.gardees.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(
            locaux,
            [
                "Maildir",
                "Maildir/cur%3Ax",
                "a.txt",
                "Maildir/1.M1%3A2,S",
                "Maildir/cur%3Ax/y",
                "Maildir/propre"
            ]
        );
        assert_eq!(n.ecartes, Vec::<String>::new());
        assert_eq!(
            n.transcrits,
            [
                ("Maildir/cur:x".to_owned(), "Maildir/cur%3Ax".to_owned()),
                (
                    "Maildir/1.M1:2,S".to_owned(),
                    "Maildir/1.M1%3A2,S".to_owned()
                ),
            ]
        );
        let tels_quels = noms_locaux(parcours.clone(), RegleDisque::Sensible);
        let distants: Vec<_> = parcours
            .iter()
            .map(|e| (e.clone(), e.chemin.clone()))
            .collect();
        assert_eq!(tels_quels.gardees, distants);
        assert!(tels_quels.ecartes.is_empty() && tels_quels.transcrits.is_empty());
    }

    /// Une transcription ne doit jamais écraser une autre entrée. `a:b`, qui
    /// deviendrait `a%3Ab` à côté d'un vrai `A%3AB` (NTFS ignore la casse), est
    /// écarté avec son contenu ; le voisin arrive intact.
    #[test]
    fn une_transcription_qui_tomberait_sur_un_voisin_est_ecartee() {
        use super::noms_locaux;
        let parcours = vec![
            entree("A%3AB", false),
            entree("a:b", true),
            entree("a:b/dedans", false),
            entree("sauvegarde-10:00.tar", false),
        ];
        let n = noms_locaux(parcours, RegleDisque::Ntfs);
        let locaux: Vec<&str> = n.gardees.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(locaux, ["A%3AB", "sauvegarde-10%3A00.tar"]);
        assert_eq!(n.ecartes, ["a:b"]);
    }

    /// NTFS compare en majuscules. Deux noms que Linux distingue mais que NTFS
    /// confond ne s'écrasent pas : le premier gardé tel quel l'emporte, l'autre
    /// est écarté et signalé.
    #[test]
    fn deux_noms_que_ntfs_confond_ne_s_ecrasent_pas() {
        use super::noms_locaux;
        let parcours = vec![
            entree("README", false),
            entree("readme", false),
            entree("x:ας", false),
            entree("x%3Aασ", false),
            entree("Straße", false),
        ];
        let n = noms_locaux(parcours.clone(), RegleDisque::Ntfs);
        let locaux: Vec<&str> = n.gardees.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(locaux, ["README", "x%3Aασ", "Straße"]);
        assert_eq!(n.ecartes, ["readme", "x:ας"]);
        // Sur un disque sensible à la casse, tout arrive.
        assert_eq!(
            noms_locaux(parcours, RegleDisque::Sensible).gardees.len(),
            5
        );
    }

    /// APFS (macOS) ne distingue pas la casse par défaut : `README` et
    /// `readme`, ou `Makefile` et `makefile`, viseraient le même fichier et le
    /// même partiel. Le premier est gardé, l'autre écarté et signalé, et un
    /// dossier écarté part avec son contenu. La décision ne dépend pas de la
    /// plateforme qui fait tourner le test.
    #[test]
    fn deux_noms_que_apfs_confond_ne_s_ecrasent_pas() {
        use super::noms_locaux;
        let parcours = vec![
            entree("Docs", true),
            entree("docs", true),
            entree("Docs/a.txt", false),
            entree("docs/b.txt", false),
            entree("Makefile", false),
            entree("README", false),
            entree("makefile", false),
            entree("readme", false),
            entree("Straße", false),
            entree("Été.txt", false),
            entree("été.txt", false),
        ];
        let n = noms_locaux(parcours, RegleDisque::Apfs);
        let locaux: Vec<&str> = n.gardees.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(
            locaux,
            [
                "Docs",
                "Docs/a.txt",
                "Makefile",
                "README",
                "Straße",
                "Été.txt"
            ]
        );
        assert_eq!(n.ecartes, ["docs", "makefile", "readme", "été.txt"]);
        assert_eq!(n.transcrits, Vec::<(String, String)>::new());
    }

    /// Sur macOS, la règle locale est celle d'APFS ; sous Windows, NTFS ;
    /// ailleurs, la casse distingue.
    #[test]
    fn la_regle_locale_suit_la_plateforme() {
        let attendue = if cfg!(windows) {
            RegleDisque::Ntfs
        } else if cfg!(target_os = "macos") {
            RegleDisque::Apfs
        } else {
            RegleDisque::Sensible
        };
        assert_eq!(RegleDisque::locale(), attendue);
    }

    /// `\` est licite sous Unix (`dev-disk-by\x2duuid….device.wants`) : un
    /// disque Unix le garde tel quel, Windows le transcrit (`%5C`), et un
    /// relais l'écarte (la cible peut être un serveur Windows, qui y verrait
    /// un séparateur). Rien n'arrête le dossier.
    #[test]
    fn un_nom_a_antislash_suit_la_regle_du_disque() {
        use super::noms_locaux;
        let parcours = vec![
            entree("a\\x2db.wants", true),
            entree("a\\x2db.wants/u.service", false),
            entree("simple", false),
        ];
        let tels_quels: Vec<String> = noms_locaux(parcours.clone(), RegleDisque::Sensible)
            .gardees
            .into_iter()
            .map(|(_, l)| l)
            .collect();
        assert_eq!(
            tels_quels,
            ["a\\x2db.wants", "a\\x2db.wants/u.service", "simple"]
        );
        let windows = noms_locaux(parcours.clone(), RegleDisque::Ntfs);
        let locaux: Vec<&str> = windows.gardees.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(
            locaux,
            ["a%5Cx2db.wants", "a%5Cx2db.wants/u.service", "simple"]
        );
        let relais = noms_locaux(parcours, RegleDisque::Relais);
        assert_eq!(relais.ecartes, ["a\\x2db.wants"]);
        assert_eq!(relais.gardees.len(), 1);
    }

    /// Une entrée qui porte le nom d'un partiel ou d'une carte de reprise
    /// d'Avash est écartée : arrivée à côté de son vrai fichier, elle le
    /// remplacerait en plein transfert. Un `.part` ordinaire (navigateur)
    /// arrive, lui, tel quel.
    #[test]
    fn un_nom_de_partiel_d_avash_est_ecarte_d_un_dossier() {
        use super::noms_locaux;
        let parcours = vec![
            entree("a", false),
            entree("a.part", false),
            entree("a.avash-part", false),
            entree("a.avash-part.reprise", false),
            entree("b.reprise", false),
        ];
        for regle in [
            RegleDisque::Sensible,
            RegleDisque::Ntfs,
            RegleDisque::Apfs,
            RegleDisque::Relais,
        ] {
            let n = noms_locaux(parcours.clone(), regle);
            let locaux: Vec<&str> = n.gardees.iter().map(|(_, l)| l.as_str()).collect();
            assert_eq!(locaux, ["a", "a.part", "b.reprise"], "{regle:?}");
            assert_eq!(
                n.ecartes,
                ["a.avash-part", "a.avash-part.reprise"],
                "{regle:?}"
            );
        }
    }

    /// Une taille annoncée de `u64::MAX` ne fait déborder ni le découpage en
    /// bandes ni une somme : les bandes couvrent encore le fichier sans trou.
    #[test]
    fn des_tailles_enormes_ne_font_pas_deborder_les_bandes() {
        let b = bandes(u64::MAX);
        assert_eq!(b.len(), 8);
        assert_eq!(b[0].0, 0);
        assert_eq!(b.last().unwrap().1, u64::MAX);
        for w in b.windows(2) {
            assert_eq!(w[0].1, w[1].0, "trou ou recouvrement : {w:?}");
        }
        assert_eq!(super::somme([u64::MAX, u64::MAX].into_iter()), u64::MAX);
    }

    /// Une carte abîmée ou forgée (bande inversée, hors du fichier, en double,
    /// ou qui n'est pas une des bandes du fichier) ne compte pour rien : la
    /// reprise ne promet que de vraies bandes.
    #[test]
    fn une_carte_abimee_ne_promet_que_de_vraies_bandes() {
        let total = 100 * CHUNK as u64;
        let vraies = bandes(total);
        let r = Reprise {
            taille: total,
            faites: vec![
                vraies[1],
                (10, 5),
                (0, u64::MAX),
                vraies[1],
                (1, 2),
                vraies[0],
            ],
            ..Reprise::default()
        };
        assert_eq!(r.faites_valides(total), [vraies[0], vraies[1]]);
    }

    /// Une carte de téléchargement ne vaut que pour sa source : même serveur
    /// et même chemin distant. Deux serveurs qui servent `/var/log/syslog`
    /// n'ont pas le même fichier, même à taille et date égales.
    #[test]
    fn une_carte_de_telechargement_ne_vaut_que_pour_sa_source() {
        let r = Reprise {
            origine: Some("u@srv1:22".into()),
            source: Some("/var/log/syslog".into()),
            ..Reprise::default()
        };
        assert!(r.est_de(Some("u@srv1:22"), "/var/log/syslog"));
        assert!(!r.est_de(Some("u@srv2:22"), "/var/log/syslog"));
        assert!(!r.est_de(Some("u@srv1:22"), "/var/log/messages"));
        assert!(!r.est_de(None, "/var/log/syslog"));
        assert!(!Reprise::default().est_de(None, "/var/log/syslog"));
    }

    /// Un nom qui dépasserait 255 unités une fois transcrit est écarté, au lieu
    /// de faire échouer le dossier.
    #[test]
    fn une_transcription_trop_longue_est_ecartee() {
        use super::transcrire_pour_windows;
        let long = ":".repeat(90);
        assert_eq!(transcrire_pour_windows(&long), None);
        assert_eq!(
            transcrire_pour_windows(&":".repeat(85)).map(|t| t.len()),
            Some(255)
        );
        assert_eq!(
            transcrire_pour_windows("CONIN$").as_deref(),
            Some("%43ONIN$")
        );
    }

    /// La transcription suit `WinSCP`, ne touche jamais un nom qui se crée tel
    /// quel, se relit sans ambiguïté, et son résultat passe les deux gardes
    /// (un préfixe de lecteur ne sort plus du dossier).
    #[test]
    fn la_transcription_rend_un_nom_que_windows_accepte() {
        use super::{nom_distant_telechargeable, transcrire_pour_windows};
        for (nom, attendu) in [
            ("rapport.md", "rapport.md"),
            ("100%.txt", "100%.txt"),
            ("sauvegarde-10:00.tar", "sauvegarde-10%3A00.tar"),
            ("1700000000.M1P2.hote:2,S", "1700000000.M1P2.hote%3A2,S"),
            ("a?b*c", "a%3Fb%2Ac"),
            ("50%:x", "50%25%3Ax"),
            ("fin.", "fin%2E"),
            ("fin ", "fin%20"),
            ("CON", "%43ON"),
            ("nul.txt", "%6Eul.txt"),
            ("COM\u{b9}", "%43OM\u{b9}"),
            ("C:evil.dll", "C%3Aevil.dll"),
            ("tab\tici", "tab%09ici"),
        ] {
            let t = transcrire_pour_windows(nom).unwrap_or_else(|| panic!("{nom:?}"));
            assert_eq!(t, attendu, "{nom:?}");
            nom_distant_telechargeable(&t, true).unwrap_or_else(|e| panic!("{nom:?} : {e}"));
        }
        for nom in ["..", ".", "", "a/b"] {
            assert_eq!(transcrire_pour_windows(nom), None, "{nom:?}");
        }
        // `\` est licite dans un nom POSIX et un séparateur sous Windows : il
        // se transcrit, et le résultat ne sort plus du dossier.
        assert_eq!(
            transcrire_pour_windows("x\\..\\..\\evil").as_deref(),
            Some("x%5C..%5C..%5Cevil")
        );
    }

    /// Le fichier ou le dossier téléchargé à la racine prend lui aussi son nom
    /// transcrit sous Windows, au lieu d'être refusé.
    #[test]
    fn la_racine_d_un_telechargement_prend_son_nom_transcrit() {
        use super::nom_local_telechargeable;
        assert_eq!(nom_local_telechargeable("cur:x", true).unwrap(), "cur%3Ax");
        assert_eq!(nom_local_telechargeable("cur:x", false).unwrap(), "cur:x");
        assert_eq!(
            nom_local_telechargeable("C:evil.dll", true).unwrap(),
            "C%3Aevil.dll"
        );
        for nom in ["..", "a/b", ""] {
            assert!(nom_local_telechargeable(nom, true).is_err(), "{nom:?}");
            assert!(nom_local_telechargeable(nom, false).is_err(), "{nom:?}");
        }
        assert_eq!(nom_local_telechargeable("a\\b", true).unwrap(), "a%5Cb");
        assert_eq!(nom_local_telechargeable("a\\b", false).unwrap(), "a\\b");
    }
    #[test]
    fn joindre_et_rel_texte_parlent_le_langage_du_distant() {
        assert_eq!(joindre("/srv", "a/b"), "/srv/a/b");
        assert_eq!(joindre("/srv/", "a"), "/srv/a");
        assert_eq!(joindre(".", "a"), "a");
        assert_eq!(rel_texte(std::path::Path::new("a/b/c.txt")), "a/b/c.txt");
        assert_eq!(rel_texte(std::path::Path::new("")), "");
    }

    /// Un dossier temporaire à ce test, vide.
    fn dossier_d_essai(nom: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("avash-sftp-{nom}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Mène un futur à son terme sur ce fil, pour que les avertissements qu'il
    /// émet restent visibles de `avertissements_pendant`.
    fn mener<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(f)
    }

    /// Pose une date de modification, en secondes depuis l'époque Unix.
    fn poser_date(chemin: &std::path::Path, secondes: u64) {
        std::fs::File::options()
            .write(true)
            .open(chemin)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secondes))
            .unwrap();
    }

    /// La date de modification d'un fichier, en secondes depuis l'époque Unix.
    fn date_de(chemin: &std::path::Path) -> u64 {
        std::fs::metadata(chemin)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    /// La purge ne reconnaît comme carte d'envoi qu'une empreinte de 64
    /// chiffres hexadécimaux suivie de `.json` (ou de son temporaire) : un
    /// autre fichier rangé dans le même dossier n'est jamais retiré à sa place.
    #[test]
    fn seule_une_empreinte_suivie_de_json_nomme_une_carte_d_envoi() {
        use super::nom_de_carte_d_envoi;
        let empreinte = "0f".repeat(32);
        assert!(nom_de_carte_d_envoi(&format!("{empreinte}.json")));
        assert!(nom_de_carte_d_envoi(&format!("{empreinte}.json.tmp-1f")));
        for nom in [
            format!("{empreinte}.txt"),
            format!("{empreinte}.jsonl"),
            empreinte.clone(),
            format!("{}.json", "z".repeat(64)),
            format!("{}.json", "0f".repeat(31)),
            format!("{}.json", "é".repeat(40)),
            "notes.json".to_owned(),
            ".json".to_owned(),
            String::new(),
        ] {
            assert!(!nom_de_carte_d_envoi(&nom), "{nom:?}");
        }
    }

    /// Une carte d'envoi âgée d'exactement la garde reste : seule une carte
    /// plus vieille est retirée, à la seconde près.
    #[test]
    fn une_carte_d_envoi_agee_pile_de_la_garde_reste() {
        use super::purger_cartes_d_envoi;
        use std::time::Duration;
        let d = dossier_d_essai("garde-pile");
        let pile = d.join(format!("{}.json", "a".repeat(64)));
        let passee = d.join(format!("{}.json", "b".repeat(64)));
        std::fs::write(&pile, b"{}").unwrap();
        std::fs::write(&passee, b"{}").unwrap();
        // Des secondes entières : la date relue est exacte sur tout disque.
        let (instant, age) = (1_800_000_007u64, 1000u64);
        let maintenant = std::time::UNIX_EPOCH + Duration::from_secs(instant);
        let garde = Duration::from_secs(age);
        poser_date(&pile, instant - age);
        poser_date(&passee, instant - age - 1);
        assert_eq!(purger_cartes_d_envoi(&d, garde, maintenant, None), 1);
        assert!(
            pile.exists(),
            "une carte âgée pile de la garde a été retirée"
        );
        assert!(!passee.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Au départ d'un envoi, la garde est de trente jours : une carte de
    /// vingt-neuf jours sert encore à reprendre, une de trente et un s'en va,
    /// et la carte de l'envoi qui commence reste quel que soit son âge.
    #[test]
    fn un_envoi_garde_les_cartes_de_moins_de_trente_jours() {
        use std::time::SystemTime;
        let d = dossier_d_essai("garde-trente-jours");
        let carte = |c: &str| d.join(format!("{}.json", c.repeat(64)));
        let (jeune, vieille, la_mienne) = (carte("a"), carte("b"), carte("c"));
        let il_y_a = |jours: u64| {
            SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                - jours * 24 * 3600
        };
        for (f, jours) in [(&jeune, 29), (&vieille, 31), (&la_mienne, 31)] {
            std::fs::write(f, b"{}").unwrap();
            poser_date(f, il_y_a(jours));
        }
        mener(super::purger_les_vieilles_cartes(Some(la_mienne.clone())));
        assert!(jeune.exists(), "une carte de 29 jours a été retirée");
        assert!(!vieille.exists(), "une carte de 31 jours reste");
        assert!(
            la_mienne.exists(),
            "la carte de l'envoi en cours a été retirée"
        );
        // Sans carte (pas de répertoire de données) : rien à purger.
        mener(super::purger_les_vieilles_cartes(None));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un partiel déjà là qui ne vient pas de ce téléchargement n'est pas
    /// tronqué, et l'erreur dit pourquoi : « existe déjà », pas une panne de
    /// création que l'utilisateur ne saurait pas lever. Une vraie panne
    /// (dossier absent) garde son message à elle.
    #[test]
    fn un_partiel_etranger_est_refuse_en_le_disant() {
        use super::partiel_neuf;
        let d = dossier_d_essai("partiel-neuf");
        let partiel = d.join("rapport.pdf.avash-part");
        std::fs::write(&partiel, b"pas a nous").unwrap();
        let e = mener(partiel_neuf(&partiel, false)).expect_err("partiel étranger");
        assert!(
            e.to_string().contains("ne vient pas de ce téléchargement"),
            "{e:#}"
        );
        assert_eq!(std::fs::read(&partiel).unwrap(), b"pas a nous");
        // Le nôtre (sa carte le dit) repart de zéro.
        drop(mener(partiel_neuf(&partiel, true)).unwrap());
        assert_eq!(std::fs::read(&partiel).unwrap(), b"");
        let ailleurs = d.join("absent").join("x.avash-part");
        let e = mener(partiel_neuf(&ailleurs, false)).expect_err("dossier absent");
        assert!(format!("{e:#}").contains("Création local"), "{e:#}");
        assert!(
            !format!("{e:#}").contains("ne vient pas de ce téléchargement"),
            "{e:#}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un fichier reçu prend la date du serveur, à la seconde : c'est elle
    /// qu'une reprise de dossier compare pour ne pas le redemander. Un échec
    /// est dit au journal, un succès ne l'encombre pas.
    #[test]
    fn dater_pose_la_date_du_serveur_et_signale_son_echec() {
        use super::dater;
        let d = dossier_d_essai("dater");
        let f = d.join("recu.bin");
        std::fs::write(&f, b"x").unwrap();
        let ((), journal) = crate::testutil::avertissements_pendant(|| {
            mener(dater(&f, 1_700_000_000));
        });
        assert_eq!(date_de(&f), 1_700_000_000);
        assert!(
            !journal.iter().any(|l| l.contains("non posée")),
            "{journal:?}"
        );
        let absent = d.join("absent.bin");
        let ((), journal) = crate::testutil::avertissements_pendant(|| {
            mener(dater(&absent, 1_700_000_000));
        });
        assert!(
            journal
                .iter()
                .any(|l| l.contains("non posée") && l.contains("absent.bin")),
            "le journal nomme le fichier : {journal:?}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un téléchargement ne remplace jamais un fichier déjà présent sous le
    /// nom final : le fichier reste, et le partiel complet aussi. Un fichier
    /// promu porte la date du serveur.
    #[test]
    fn la_promotion_ne_remplace_jamais_un_fichier_present() {
        use super::{promouvoir_partiel, Promotion};
        let d = dossier_d_essai("promotion");
        let (partiel, local) = (d.join("a.txt.avash-part"), d.join("a.txt"));
        std::fs::write(&partiel, b"recu").unwrap();
        std::fs::write(&local, b"a moi").unwrap();
        let promotion = Promotion {
            date: Some(1_700_000_000),
            ..Promotion::default()
        };
        let e = mener(promouvoir_partiel(&partiel, &local, promotion))
            .expect_err("un fichier présent n'est pas remplacé");
        assert!(e.to_string().contains("existe déjà"), "{e:#}");
        assert_eq!(std::fs::read(&local).unwrap(), b"a moi");
        assert_eq!(std::fs::read(&partiel).unwrap(), b"recu");
        let libre = d.join("b.txt");
        mener(promouvoir_partiel(&partiel, &libre, promotion)).unwrap();
        assert_eq!(std::fs::read(&libre).unwrap(), b"recu");
        assert_eq!(date_de(&libre), 1_700_000_000);
        assert!(!partiel.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un fichier de plus de deux blocs (lu en bandes) prend quatre places
    /// d'un dossier, un plus petit une seule : au seuil près, sans quoi seize
    /// gros fichiers ouvriraient cent vingt-huit descripteurs chez le serveur.
    #[test]
    fn seul_un_fichier_de_plus_de_deux_blocs_prend_quatre_places() {
        use super::places_pour;
        let deux_blocs = 2 * CHUNK as u64;
        assert_eq!(places_pour(0), 1);
        assert_eq!(places_pour(CHUNK as u64 + 3), 1);
        assert_eq!(places_pour(deux_blocs), 1);
        assert_eq!(places_pour(deux_blocs + 1), 4);
        assert_eq!(places_pour(u64::MAX), 4);
    }

    /// Le rapporteur d'un fichier n'annonce que des octets nouveaux : un
    /// cumul répété ou en recul ne produit rien, et la fin porte ce qui
    /// manquait entre la dernière annonce et le total rendu.
    #[test]
    fn le_rapporteur_n_annonce_que_les_octets_nouveaux() {
        use super::{Nouvelle, Rapporteur};
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let suivi = Rapporteur::nouveau("a.bin".to_owned(), tx);
        suivi.avance(5);
        suivi.avance(5);
        suivi.avance(3);
        suivi.avance(8);
        suivi.fini(10);
        drop(suivi);
        let mut recues = Vec::new();
        while let Ok(n) = rx.try_recv() {
            recues.push(match n {
                Nouvelle::Octets(nom, n) => (nom, "octets", n),
                Nouvelle::Fini(nom, n) => (nom, "fini", n),
            });
        }
        let a = || "a.bin".to_owned();
        assert_eq!(
            recues,
            [(a(), "octets", 5), (a(), "octets", 3), (a(), "fini", 2)]
        );
    }

    /// Le nom que macOS donne au poste change de domaine avec le réseau : la
    /// reprise d'un envoi doit retrouver son partiel.
    #[test]
    fn le_nom_du_poste_ne_suit_pas_le_reseau() {
        use super::{nom_du_poste, nom_sans_domaine};
        for nom in ["mac-ada.local", "mac-ada.lan", "mac-ada"] {
            assert_eq!(nom_sans_domaine(nom).as_deref(), Some("mac-ada"));
        }
        assert_eq!(nom_sans_domaine(""), None);
        assert_ne!(nom_du_poste(), "");
    }

    /// L'annulation se reconnaît sous les contextes qu'on lui ajoute, et un
    /// fichier en vol la rend telle quelle (l'interface la reconnaît à son
    /// texte) ; toute autre erreur reçoit le nom du fichier.
    #[test]
    fn une_annulation_se_reconnait_sous_son_contexte() {
        use super::{annule, avec_le_fichier, erreur_de_transfert, est_annule, ANNULE};
        use anyhow::anyhow;
        assert!(est_annule(&annule()));
        assert!(est_annule(&annule().context("Lecture distante")));
        assert!(!est_annule(&anyhow!("disque plein")));
        assert_eq!(
            avec_le_fichier(annule().context("Lecture distante"), "a.bin").to_string(),
            ANNULE
        );
        // Un fichier qui porte ce nom n'annule rien.
        let refus = avec_le_fichier(anyhow!("refus"), ANNULE);
        assert!(!est_annule(&refus));
        assert_eq!(erreur_de_transfert(&refus), "Transfert annulé.: refus");
        let annulee = annule().context("Lecture distante");
        assert_eq!(erreur_de_transfert(&annulee), ANNULE);
        let e = avec_le_fichier(anyhow!("disque plein"), "a.bin");
        assert_eq!(format!("{e:#}"), "a.bin: disque plein");
    }

    /// Mène deux fichiers d'un dossier : le premier échoue avec `premiere`,
    /// le second attend que cet échec ait levé le drapeau d'arrêt puis échoue
    /// avec `seconde`. Rend le texte de l'erreur du dossier.
    fn cause_de(premiere: &'static str, seconde: &'static str) -> String {
        use std::sync::atomic::Ordering::Relaxed;
        let issue = mener(super::en_vol(
            vec![((true, premiere), 1), ((false, seconde), 1)],
            0,
            None,
            |_| {},
            |(en_premier, texte), arret, _tx| async move {
                while !en_premier && !arret.load(Relaxed) {
                    tokio::task::yield_now().await;
                }
                Err(if texte == super::ANNULE {
                    super::annule()
                } else {
                    anyhow::anyhow!(texte)
                })
            },
        ));
        issue.expect_err("le dossier échoue").to_string()
    }

    /// Un dossier qui échoue rend la vraie cause : ni l'« annulé » des
    /// fichiers que l'erreur a arrêtés, ni une erreur venue après la première.
    #[test]
    fn un_dossier_rend_la_premiere_vraie_cause() {
        use super::ANNULE;
        assert_eq!(
            cause_de(ANNULE, "disque plein"),
            "disque plein",
            "une vraie cause remplace l'annulation arrivée avant elle"
        );
        assert_eq!(
            cause_de("disque plein", ANNULE),
            "disque plein",
            "l'annulation des fichiers arrêtés ne masque pas la cause"
        );
        assert_eq!(
            cause_de("disque plein", "lien coupé"),
            "disque plein",
            "la première vraie cause reste"
        );
        assert_eq!(cause_de(ANNULE, ANNULE), ANNULE);
    }

    /// La progression d'un dossier additionne ce que chaque fichier annonce,
    /// reliquat de fin compris : un fichier déjà arrivé (aucune annonce, tout
    /// en reliquat) compte autant qu'un fichier transféré.
    #[test]
    fn la_progression_d_un_dossier_compte_le_reliquat_de_chaque_fichier() {
        use super::{en_vol, Avancement, Rapporteur};
        let mut vus: Vec<Avancement> = Vec::new();
        let octets = mener(en_vol(
            vec![(("a.bin", 4u64), 1), (("b.bin", 0u64), 1)],
            20,
            None,
            |a| vus.push(a),
            |(nom, annonce), _arret, tx| async move {
                let suivi = Rapporteur::nouveau(nom.to_owned(), tx);
                if annonce > 0 {
                    suivi.avance(annonce);
                }
                suivi.fini(10);
                Ok(10)
            },
        ))
        .unwrap();
        assert_eq!(octets, 20);
        let dernier = vus.last().unwrap();
        assert_eq!(
            (
                dernier.fait,
                dernier.total,
                dernier.termines,
                dernier.nombre
            ),
            (20, 20, 2, 2)
        );
        assert!(
            vus.windows(2).all(|w| w[0].fait < w[1].fait),
            "chaque annonce apporte des octets : {vus:?}"
        );
    }

    /// Le marqueur d'un dossier en cours ne vaut que pour le même serveur et
    /// le même dossier distant : reprendre dans le dossier d'un autre
    /// téléchargement y remplacerait des fichiers sans rapport.
    #[test]
    fn un_marqueur_de_dossier_ne_vaut_que_pour_sa_source() {
        use super::MarqueDossier;
        let m = MarqueDossier {
            dossier_origine: Some("u@srv1:22".into()),
            dossier_source: "/var/log".into(),
        };
        assert!(m.est_de(Some("u@srv1:22"), "/var/log"));
        assert!(!m.est_de(Some("u@srv2:22"), "/var/log"), "autre serveur");
        assert!(!m.est_de(Some("u@srv1:22"), "/var/www"), "autre dossier");
        assert!(!m.est_de(Some("u@srv2:22"), "/var/www"));
        assert!(!m.est_de(None, "/var/log"), "serveur inconnu");
        let sans_origine = MarqueDossier {
            dossier_origine: None,
            ..m.clone()
        };
        assert!(sans_origine.est_de(None, "/var/log"));
        assert!(!sans_origine.est_de(Some("u@srv1:22"), "/var/log"));
    }

    /// Le marqueur se relit tel qu'il a été écrit ; un fichier quelconque
    /// sous son nom, ou son absence, ne font pas un marqueur.
    #[test]
    fn un_marqueur_de_dossier_se_relit() {
        use super::MarqueDossier;
        let d = dossier_d_essai("marqueur");
        let chemin = d.join("logs.avash-part");
        assert_eq!(MarqueDossier::lire(&chemin), None);
        let m = MarqueDossier {
            dossier_origine: Some("u@srv1:22".into()),
            dossier_source: "/var/log".into(),
        };
        std::fs::write(&chemin, serde_json::to_vec(&m).unwrap()).unwrap();
        assert_eq!(MarqueDossier::lire(&chemin), Some(m));
        std::fs::write(&chemin, b"un fichier de l'utilisateur").unwrap();
        assert_eq!(MarqueDossier::lire(&chemin), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Une reprise de dossier ne tient un fichier pour arrivé que s'il est un
    /// fichier, de la taille ET de la date que le serveur annonce : sinon elle
    /// garderait un fichier périmé ou tronqué à la place du bon.
    #[test]
    fn un_fichier_n_est_deja_arrive_qu_a_taille_et_date_egales() {
        use super::deja_arrive;
        let d = dossier_d_essai("deja-arrive");
        let f = d.join("a.txt");
        std::fs::write(&f, b"alpha").unwrap();
        poser_date(&f, 1_700_000_000);
        let date = Some(1_700_000_000);
        assert!(mener(deja_arrive(&f, 5, date)));
        assert!(!mener(deja_arrive(&f, 6, date)), "autre taille");
        assert!(
            !mener(deja_arrive(&f, 5, Some(1_700_000_001))),
            "autre date"
        );
        assert!(!mener(deja_arrive(&f, 6, Some(1_700_000_001))));
        assert!(!mener(deja_arrive(&f, 5, None)), "date inconnue");
        assert!(!mener(deja_arrive(&d.join("absent"), 5, date)));
        // Un dossier du même nom, à la taille et à la date annoncées, n'est
        // pas le fichier.
        let sous = d.join("sous");
        std::fs::create_dir(&sous).unwrap();
        let taille = std::fs::metadata(&sous).unwrap().len();
        assert!(
            !mener(deja_arrive(&sous, taille, Some(date_de(&sous)))),
            "un dossier"
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
