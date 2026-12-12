//! Réception des fichiers copiés sur un bureau distant, côté natif : le
//! consentement de l'utilisateur et le dossier d'arrivée.
//!
//! Un script de la webview atteint le WebSocket du processus RDP : le
//! consentement ne peut donc pas y vivre. Le processus annonce chaque lot au
//! parent sur sa sortie standard (`FICHIERS <json>`), canal que la page
//! n'atteint pas ; le parent montre la liste dans une boîte native et,
//! seulement sur « Recevoir », écrit `ACCORD <lot> <empreinte> <dossier>` sur
//! l'entrée standard du processus. Même règle que l'offre (`AUTORISE`) : la
//! décision et les chemins viennent du natif.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Un élément d'un lot, tel que le processus RDP l'annonce.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub(crate) struct ElementLot {
    pub(crate) chemin: String,
    pub(crate) taille: u64,
    pub(crate) dossier: bool,
}

/// Un lot de fichiers que le distant a copiés : son numéro, le nombre et la
/// taille de ses éléments, et les premiers d'entre eux.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub(crate) struct Lot {
    #[serde(rename = "lot")]
    pub(crate) numero: u64,
    /// SHA-256 de la liste entière, que l'accord renvoie : il ne vaut que
    /// pour la liste que la boîte a montrée.
    pub(crate) empreinte: String,
    pub(crate) nombre: u64,
    /// Éléments dont un composant commence par un point, sur toute la liste.
    #[serde(default)]
    pub(crate) caches: u64,
    pub(crate) octets: u64,
    /// Fichiers (hors dossiers) dont le distant n'a pas dit la taille, sur
    /// toute la liste : ils ne comptent pas dans `octets`.
    #[serde(default)]
    pub(crate) tailles_inconnues: u64,
    pub(crate) fichiers: Vec<ElementLot>,
}

/// Ce que le parent sait de la sortie standard d'un sidecar : l'hôte de la
/// session et le dernier lot annoncé, pas encore accordé.
#[derive(Debug, Default)]
pub(crate) struct Sortie {
    pub(crate) hote: String,
    pub(crate) lot: Option<Lot>,
    /// Un accord « toujours pour cet hôte » de sécurité RDP standard, donné
    /// dans la boîte native pour cette ouverture, pas encore inscrit dans la
    /// fiche : hôte, port, utilisateur. Il ne le sera que si ce processus
    /// annonce une session ouverte en sécurité standard (`rdp_standard`).
    pub(crate) accord_a_inscrire: Option<(String, u16, String)>,
    /// Même attente pour un accord « toujours pour ce bureau » au VNC en
    /// clair : hôte, port. Inscrit seulement si ce processus annonce une
    /// session ouverte en clair (`vnc_clair`).
    pub(crate) vnc_clair_a_inscrire: Option<(String, u16)>,
}

/// Une ligne de la sortie standard du sidecar est-elle l'annonce d'un lot ?
#[must_use]
pub(crate) fn lot_depuis_ligne(ligne: &str) -> Option<Lot> {
    serde_json::from_str(ligne.strip_prefix("FICHIERS ")?).ok()
}

/// Le dossier sous lequel les lots arrivent, choisi par l'application.
pub(crate) fn base_reception() -> Result<PathBuf, String> {
    let sous_avash_home = std::env::var_os("AVASH_HOME").is_some_and(|v| !v.is_empty());
    // Sous `AVASH_HOME`, tout reste sous ce toit : `dirs::download_dir()`
    // ignore la variable.
    let telechargements = if sous_avash_home {
        None
    } else {
        dirs::download_dir()
    };
    base_depuis(telechargements, avash::repertoire_personnel())
}

/// La décision de [`base_reception`], sans lire l'environnement : le dossier
/// des téléchargements du système, sinon `Téléchargements` ou `Downloads`
/// sous le répertoire personnel (`Downloads`, créé au besoin, si aucun
/// n'existe). **Jamais** le répertoire personnel lui-même, ni un de ses
/// ancêtres, ni un chemin relatif.
///
/// `dirs::download_dir()` rend le répertoire personnel quand `user-dirs.dirs`
/// porte `XDG_DOWNLOAD_DIR="$HOME/"` (réglage courant, qui désactive le
/// dossier selon XDG) : un serveur hostile pourrait y déposer
/// `.config/autostart/x.desktop`.
pub(crate) fn base_depuis(
    telechargements: Option<PathBuf>,
    maison: Option<PathBuf>,
) -> Result<PathBuf, String> {
    let maison = maison
        .filter(|m| m.is_absolute())
        .ok_or("Répertoire personnel introuvable : réception refusée.")?;
    if let Some(t) = telechargements.filter(|t| t.is_absolute() && !maison.starts_with(t)) {
        return Ok(t);
    }
    Ok(["Téléchargements", "Downloads"]
        .iter()
        .map(|n| maison.join(n))
        .find(|d| d.is_dir())
        .unwrap_or_else(|| maison.join("Downloads")))
}

/// Un nom d'hôte réduit à un composant de dossier sûr : lettres et chiffres
/// ASCII, `.`, `-` et `_`, le reste en `_`, sans point en tête (ni `..`), et
/// borné. `:` d'une adresse IPv6 n'est pas un caractère de nom sous Windows.
fn composant_d_hote(hote: &str) -> String {
    let nom: String = hote
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let nom = nom.trim_start_matches('.');
    if nom.is_empty() {
        "bureau".to_owned()
    } else if peripherique_windows(nom) {
        format!("rdp-{nom}")
    } else {
        nom.to_owned()
    }
}

/// La tête du nom (avant le premier point ou tiret) est-elle un périphérique
/// réservé de Windows ? Sous Windows, `con.example.com-…` n'est pas un
/// dossier ordinaire.
/// `$` est déjà devenu `_` (`conin$` → `conin_`).
fn peripherique_windows(nom: &str) -> bool {
    let tete = nom
        .split(['.', '-'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let numerote = |prefixe: &str| {
        tete.len() == 4 && tete.starts_with(prefixe) && tete.as_bytes()[3].is_ascii_digit()
    };
    matches!(
        tete.as_str(),
        "con" | "prn" | "aux" | "nul" | "conin_" | "conout_"
    ) || numerote("com")
        || numerote("lpt")
}

/// Ce dossier est-il au compte courant, et à lui seul en écriture ?
///
/// Avec un dossier des téléchargements partagé (`XDG_DOWNLOAD_DIR=/tmp`), un
/// autre compte pourrait créer `Avash` avant nous, inscriptible par tous, et y
/// substituer un lien au dossier du lot. Sous Unix : propriétaire = utilisateur effectif, et ni le
/// groupe ni les autres n'y écrivent. Ailleurs, les droits du profil font foi.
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

/// Le propriétaire et le mode d'un dossier, tels que [`ancetres_surs`] les juge.
/// Hors Unix, seuls les tests s'en servent.
#[cfg_attr(not(unix), allow(dead_code))]
#[derive(Debug, Clone, Copy)]
pub(crate) struct Droits {
    pub(crate) uid: u32,
    pub(crate) mode: u32,
}

/// `chemin` (sans lien) et chacun de ses ancêtres jusqu'à la racine sont-ils
/// à `moi` ou à root, et, s'ils sont inscriptibles par le groupe ou les
/// autres, protégés par le bit collant ? Un dossier illisible fait refuser.
/// `lire` est injectée pour que les tests simulent d'autres propriétaires.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn ancetres_surs(
    chemin: &Path,
    moi: u32,
    lire: &dyn Fn(&Path) -> Option<Droits>,
) -> Result<(), String> {
    for p in chemin.ancestors() {
        let d =
            lire(p).ok_or_else(|| format!("{} est illisible : réception refusée.", p.display()))?;
        if d.uid != moi && d.uid != 0 {
            return Err(format!(
                "{} appartient à un autre compte : réception refusée.",
                p.display()
            ));
        }
        if d.mode & 0o022 != 0 && d.mode & 0o1000 == 0 {
            return Err(format!(
                "{} est modifiable par d'autres comptes sans protection : réception refusée.",
                p.display()
            ));
        }
    }
    Ok(())
}

/// [`ancetres_surs`] sur le disque, pour l'utilisateur effectif.
#[cfg(unix)]
fn verifier_ancetres(chemin: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt as _;
    // SAFETY: geteuid n'a ni argument ni précondition et ne peut pas échouer.
    let moi = unsafe { libc::geteuid() };
    ancetres_surs(chemin, moi, &|p| {
        std::fs::symlink_metadata(p)
            .ok()
            .filter(std::fs::Metadata::is_dir)
            .map(|m| Droits {
                uid: m.uid(),
                mode: m.mode(),
            })
    })
}

// Même signature que la version Unix, que l'appelant traite pareil.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn verifier_ancetres(_chemin: &Path) -> Result<(), String> {
    Ok(())
}

/// Crée `chemin` (et ses parents manquants) en 0700 sous Unix ; un dossier
/// déjà là garde ses droits.
fn creer_prive(chemin: &Path, recursif: bool) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(recursif);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        b.mode(0o700);
    }
    b.create(chemin)
}

/// Crée, sous `base`, le dossier neuf d'un lot :
/// `<base>/Avash/<hôte>-<AAAAMMJJ-HHMMSS>` (suffixé `-2`, `-3`… si le nom est
/// pris), en 0700. Chaque lot a le sien : ce que le serveur nomme, y compris
/// des noms à point ou des sous-dossiers, ne tombe jamais dans un dossier qui
/// existait déjà. `Avash` est
/// refusé s'il est un lien.
pub(crate) fn creer_dossier_de_lot(
    base: &Path,
    hote: &str,
    secondes: u64,
) -> Result<PathBuf, String> {
    // Vérifier avant de créer quoi que ce soit, et n'utiliser ensuite que le
    // chemin vérifié : d'abord le plus proche
    // ancêtre existant, résolu ; puis la base, créée au besoin et résolue à
    // son tour ; `Avash`, ses lots et la ligne `ACCORD` partent de ce chemin
    // résolu. Chacun de ces dossiers et ses ancêtres : à nous ou à root, et
    // protégés (bit collant) s'ils sont inscriptibles par d'autres comptes.
    let existant = base
        .ancestors()
        .find(|p| p.exists())
        .ok_or_else(|| format!("{} : aucun dossier existant.", base.display()))?;
    let existant = std::fs::canonicalize(existant)
        .map_err(|e| format!("Lecture de {} : {e}", existant.display()))?;
    verifier_ancetres(&existant)?;
    creer_prive(base, true).map_err(|e| format!("Création de {} : {e}", base.display()))?;
    let reelle =
        std::fs::canonicalize(base).map_err(|e| format!("Lecture de {} : {e}", base.display()))?;
    verifier_ancetres(&reelle)?;
    let racine = reelle.join("Avash");
    match creer_prive(&racine, false) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("Création de {} : {e}", racine.display())),
    }
    let sur = std::fs::symlink_metadata(&racine).is_ok_and(|m| m.is_dir() && a_nous_seul(&m));
    if !sur {
        return Err(format!(
            "{} n'est pas un dossier à vous seul (lien, autre propriétaire, ou modifiable par d'autres comptes) : réception refusée.",
            racine.display()
        ));
    }
    let nom = format!(
        "{}-{}",
        composant_d_hote(hote),
        avash::enregistrement::horodatage(secondes)
    );
    for n in 1..=100u32 {
        let candidat = if n == 1 {
            racine.join(&nom)
        } else {
            racine.join(format!("{nom}-{n}"))
        };
        match creer_prive(&candidat, false) {
            Ok(()) => return Ok(candidat),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("Création de {} : {e}", candidat.display())),
        }
    }
    Err(format!(
        "{} : aucun nom libre pour ce lot.",
        racine.display()
    ))
}

/// Noms montrés dans la boîte de consentement, au plus.
const NOMS_MONTRES: usize = 10;

/// Un nom venu du serveur, rendu inoffensif pour la boîte native : les
/// caractères de contrôle et les marques de direction (qui feraient lire
/// « malwareexe.txt » pour « malware\u{202E}txt.exe ») deviennent « � ». Le
/// processus RDP refuse de toute façon ces fichiers à l'arrivée.
fn affichable(nom: &str) -> String {
    nom.chars()
        .map(|c| {
            let trompeur = c.is_control()
                || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{061C}' | '\u{FEFF}');
            if trompeur {
                '\u{FFFD}'
            } else {
                c
            }
        })
        .collect()
}

/// Une taille lisible, en unités binaires.
fn taille_lisible(octets: u64, anglais: bool) -> String {
    const UNITES_FR: [&str; 5] = ["o", "Kio", "Mio", "Gio", "Tio"];
    const UNITES_EN: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let unites = if anglais { UNITES_EN } else { UNITES_FR };
    let mut valeur = octets;
    let mut reste = 0u64;
    let mut i = 0;
    while valeur >= 1024 && i < unites.len() - 1 {
        reste = valeur % 1024;
        valeur /= 1024;
        i += 1;
    }
    if i == 0 {
        format!("{valeur} {}", unites[0])
    } else {
        let dixiemes = reste * 10 / 1024;
        let sep = if anglais { '.' } else { ',' };
        format!("{valeur}{sep}{dixiemes} {}", unites[i])
    }
}

/// La taille du lot telle que la boîte la dit. Un fichier dont le distant
/// n'a pas donné la taille ne compte pas dans `octets` : la boîte ne dit pas
/// « 0 o » pour lui, mais « taille inconnue » ou « au moins ».
fn taille_annoncee(lot: &Lot, anglais: bool) -> String {
    let n = lot.tailles_inconnues;
    match (n, lot.octets, anglais) {
        (0, octets, _) => taille_lisible(octets, anglais),
        (_, 0, false) => "taille inconnue".to_owned(),
        (_, 0, true) => "unknown size".to_owned(),
        (_, octets, false) => format!(
            "au moins {} ({n} taille(s) inconnue(s))",
            taille_lisible(octets, false)
        ),
        (_, octets, true) => format!(
            "at least {} ({n} unknown size(s))",
            taille_lisible(octets, true)
        ),
    }
}

/// Le titre, le texte et les deux boutons de la boîte de consentement.
///
/// La boîte nomme le bureau d'où viennent les fichiers (`hote`, neutralisé
/// comme les noms) : avec plusieurs onglets, l'utilisateur sait ce qu'il
/// accepte.
pub(crate) fn texte_consentement(
    lot: &Lot,
    hote: &str,
    destination: &Path,
    anglais: bool,
) -> (String, String, String, String) {
    let hote = affichable(hote);
    let mut liste = String::new();
    for e in lot.fichiers.iter().take(NOMS_MONTRES) {
        let suffixe = if e.dossier { "/" } else { "" };
        let cache = if e.chemin.split('/').any(|c| c.starts_with('.')) {
            if anglais {
                "  (hidden)"
            } else {
                "  (caché)"
            }
        } else {
            ""
        };
        let _ = writeln!(liste, "  {}{suffixe}{cache}", affichable(&e.chemin));
    }
    let montres = u64::try_from(lot.fichiers.len().min(NOMS_MONTRES)).unwrap_or(u64::MAX);
    let autres = lot.nombre.saturating_sub(montres);
    let taille = taille_annoncee(lot, anglais);
    let dest = affichable(&destination.display().to_string());
    if anglais {
        if autres > 0 {
            let _ = writeln!(liste, "  … and {autres} more, not listed");
        }
        if lot.caches > 0 {
            let _ = writeln!(
                liste,
                "\nWarning: {} item(s) have hidden names (starting with a dot).",
                lot.caches
            );
        }
        (
            format!("Receive files from {hote}?"),
            format!(
                "The remote desktop {hote} copied {} item(s), {taille}:\n{liste}\nThey will be written into a new folder under:\n{dest}\n\nNothing has been downloaded yet, and an existing file is never overwritten.",
                lot.nombre
            ),
            "Receive".to_owned(),
            "Cancel".to_owned(),
        )
    } else {
        if autres > 0 {
            let _ = writeln!(liste, "  … et {autres} autre(s), non listé(s)");
        }
        if lot.caches > 0 {
            let _ = writeln!(
                liste,
                "\nAttention : {} élément(s) aux noms cachés (commençant par un point).",
                lot.caches
            );
        }
        (
            format!("Recevoir les fichiers de {hote} ?"),
            format!(
                "Le bureau distant {hote} a copié {} élément(s), {taille} :\n{liste}\nIls seront écrits dans un nouveau dossier sous :\n{dest}\n\nRien n'a encore été téléchargé, et un fichier déjà présent n'est jamais écrasé.",
                lot.nombre
            ),
            "Recevoir".to_owned(),
            "Annuler".to_owned(),
        )
    }
}

/// La ligne d'accord à écrire sur l'entrée standard du sidecar, ou `None`
/// si le dossier ou l'empreinte ne peuvent pas s'écrire sur ce protocole
/// ligne à ligne.
#[must_use]
pub(crate) fn ligne_accord(lot: &Lot, dossier: &Path) -> Option<String> {
    let texte = dossier.to_str()?;
    let empreinte = &lot.empreinte;
    let empreinte_lisible =
        empreinte.len() == 64 && empreinte.bytes().all(|o| o.is_ascii_hexdigit());
    if !empreinte_lisible || texte.contains(['\n', '\r']) || !dossier.is_absolute() {
        return None;
    }
    Some(format!("ACCORD {} {empreinte} {texte}\n", lot.numero))
}

#[cfg(test)]
mod tests {
    use super::{
        affichable, ligne_accord, lot_depuis_ligne, taille_lisible, texte_consentement, Lot,
    };
    use std::path::PathBuf;

    /// Variable qui fait jouer au test suivant son rôle d'enfant.
    #[cfg(target_os = "linux")]
    const ENFANT: &str = "AVASH_TEST_ENFANT_RECEPTION";

    /// Sous Linux, `dirs::download_dir()` rend le répertoire personnel quand
    /// `user-dirs.dirs` porte `XDG_DOWNLOAD_DIR="$HOME/"` : la réception ne
    /// doit jamais s'y replier (`.config\autostart\x.desktop` d'un serveur
    /// hostile s'exécuterait à la connexion suivante). Joué dans un processus
    /// enfant : l'environnement (`HOME`,
    /// `XDG_CONFIG_HOME`) y est posé sans toucher aux tests voisins.
    #[cfg(target_os = "linux")]
    #[test]
    fn une_reception_ne_cree_rien_directement_sous_le_repertoire_personnel() {
        use std::os::unix::fs::PermissionsExt as _;
        if std::env::var_os(ENFANT).is_some() {
            let base = super::base_reception().unwrap();
            let d = super::creer_dossier_de_lot(&base, "hôte:1", 1_764_633_600).unwrap();
            println!("DOSSIER={}", d.display());
            return;
        }
        let maison =
            std::env::temp_dir().join(format!("avash-reception-maison-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&maison);
        super::creer_prive(&maison.join(".config"), true).unwrap();
        std::fs::write(
            maison.join(".config").join("user-dirs.dirs"),
            "XDG_DOWNLOAD_DIR=\"$HOME/\"\n",
        )
        .unwrap();
        let sortie = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "rdp_reception::tests::une_reception_ne_cree_rien_directement_sous_le_repertoire_personnel",
                "--nocapture",
                "--test-threads=1",
            ])
            .env_remove("AVASH_HOME")
            .env("HOME", &maison)
            .env("XDG_CONFIG_HOME", maison.join(".config"))
            .env(ENFANT, "1")
            .output()
            .unwrap();
        let texte = String::from_utf8_lossy(&sortie.stdout).into_owned();
        assert!(
            sortie.status.success(),
            "{texte}{}",
            String::from_utf8_lossy(&sortie.stderr)
        );
        let dossier = PathBuf::from(
            texte
                .lines()
                .find_map(|l| l.split_once("DOSSIER=").map(|(_, d)| d.trim()))
                .expect("l'enfant n'a pas rendu de dossier"),
        );
        let mut noms: Vec<String> = std::fs::read_dir(&maison)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        noms.sort();
        assert_eq!(
            noms,
            [".config", "Downloads"],
            "créé sous la maison : {noms:?}"
        );
        assert_ne!(dossier, maison, "réception dans le répertoire personnel");
        assert!(
            dossier.starts_with(maison.join("Downloads").join("Avash")),
            "{}",
            dossier.display()
        );
        let mode = std::fs::metadata(&dossier).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "dossier du lot en {mode:o}");
        let _ = std::fs::remove_dir_all(&maison);
    }

    /// Chaque lot arrive dans un dossier neuf, jamais dans un dossier déjà là :
    /// deux lots de la même seconde ne se mêlent pas, et un nom d'hôte ne
    /// sort pas du dossier `Avash`.
    /// Avec un dossier des téléchargements partagé (`XDG_DOWNLOAD_DIR=/tmp`),
    /// un autre compte pourrait créer `/tmp/Avash` avant nous, inscriptible
    /// par tous, et y substituer un lien au dossier du lot. Un `Avash` que d'autres comptes peuvent modifier (ou qui
    /// n'est pas à nous) est refusé.
    #[cfg(unix)]
    #[test]
    fn un_dossier_avash_modifiable_par_d_autres_comptes_est_refuse() {
        use std::os::unix::fs::PermissionsExt as _;
        let base =
            std::env::temp_dir().join(format!("avash-reception-partage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        super::creer_prive(&base.join("Avash"), true).unwrap();
        for mode in [0o777, 0o770, 0o702] {
            std::fs::set_permissions(base.join("Avash"), std::fs::Permissions::from_mode(mode))
                .unwrap();
            assert!(
                super::creer_dossier_de_lot(&base, "h", 0).is_err(),
                "Avash en {mode:o} accepté"
            );
        }
        std::fs::set_permissions(base.join("Avash"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        assert!(super::creer_dossier_de_lot(&base, "h", 0).is_ok());
        // Une base inscriptible par tous sans bit collant : refusée ; avec
        // (comme `/tmp`), acceptée.
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(super::creer_dossier_de_lot(&base, "h", 0).is_err());
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o1777)).unwrap();
        assert!(super::creer_dossier_de_lot(&base, "h", 0).is_ok());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Une base (ou un ancêtre) à un autre compte que nous ou root est refusée ;
    /// un ancêtre inscriptible par d'autres doit porter le bit collant. Le
    /// propriétaire est simulé par une fonction de lecture injectée.
    #[cfg(unix)]
    #[test]
    fn la_base_et_ses_ancetres_sont_a_nous_ou_a_root() {
        use super::{ancetres_surs, Droits};
        let moi = 1000;
        let table = |pairs: &'static [(&'static str, u32, u32)]| {
            move |p: &std::path::Path| {
                pairs
                    .iter()
                    .find(|(c, _, _)| std::path::Path::new(c) == p)
                    .map(|(_, uid, mode)| Droits {
                        uid: *uid,
                        mode: *mode,
                    })
            }
        };
        // `/tmp` collant à root, nos `Downloads` : accepté.
        let ok = table(&[
            ("/", 0, 0o755),
            ("/tmp", 0, 0o1777),
            ("/tmp/d", 1000, 0o700),
        ]);
        assert!(ancetres_surs(std::path::Path::new("/tmp/d"), moi, &ok).is_ok());
        assert!(ancetres_surs(std::path::Path::new("/tmp"), moi, &ok).is_ok());
        // La base à un autre compte : refusée.
        let autre = table(&[
            ("/", 0, 0o755),
            ("/tmp", 0, 0o1777),
            ("/tmp/d", 1234, 0o700),
        ]);
        assert!(ancetres_surs(std::path::Path::new("/tmp/d"), moi, &autre).is_err());
        // Un ancêtre à un autre compte, ou inscriptible sans bit collant : refusé.
        let ancetre = table(&[
            ("/", 0, 0o755),
            ("/partage", 1234, 0o755),
            ("/partage/d", 1000, 0o700),
        ]);
        assert!(ancetres_surs(std::path::Path::new("/partage/d"), moi, &ancetre).is_err());
        let ouvert = table(&[
            ("/", 0, 0o755),
            ("/partage", 0, 0o777),
            ("/partage/d", 1000, 0o700),
        ]);
        assert!(ancetres_surs(std::path::Path::new("/partage/d"), moi, &ouvert).is_err());
        // Un ancêtre illisible : refusé (on ferme).
        let trou = table(&[("/", 0, 0o755), ("/tmp/d", 1000, 0o700)]);
        assert!(ancetres_surs(std::path::Path::new("/tmp/d"), moi, &trou).is_err());
    }

    /// Sous Windows, un
    /// nom de dossier dont la partie avant le premier point est un
    /// périphérique réservé (`con.example.com-…`, `aux.test-…`) n'est pas un
    /// dossier ordinaire. Le dossier d'un tel hôte est préfixé `rdp-`.
    #[test]
    fn un_hote_au_nom_de_peripherique_windows_est_prefixe() {
        let base =
            std::env::temp_dir().join(format!("avash-reception-reserves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for hote in [
            "con.example.com",
            "AUX.test",
            "nul",
            "com1.local",
            "Lpt9.x",
            "conin$.x",
        ] {
            let d = super::creer_dossier_de_lot(&base, hote, 0).unwrap();
            let nom = d.file_name().unwrap().to_string_lossy().to_lowercase();
            let tete = nom.split('.').next().unwrap();
            let tete = tete.split('-').next().unwrap();
            assert!(
                !matches!(tete, "con" | "prn" | "aux" | "nul" | "conin_" | "conout_")
                    && !(tete.len() == 4
                        && (tete.starts_with("com") || tete.starts_with("lpt"))
                        && tete.as_bytes()[3].is_ascii_digit()),
                "{nom} commence par un nom réservé"
            );
        }
        let ordinaire = super::creer_dossier_de_lot(&base, "console.test", 0).unwrap();
        assert!(ordinaire
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("console.test-"));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Ce qui est vérifié est ce qui est utilisé : rien n'est créé avant la
    /// vérification, et la ligne `ACCORD` porte le chemin résolu. Une base
    /// qui est un lien
    /// vers un dossier modifiable par d'autres comptes est refusée sans rien
    /// y créer ; une base saine atteinte par un lien rend le chemin résolu.
    #[cfg(unix)]
    #[test]
    fn une_base_en_lien_est_resolue_avant_toute_creation() {
        use std::os::unix::fs::PermissionsExt as _;
        let racine =
            std::env::temp_dir().join(format!("avash-reception-lien-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&racine);
        let ouvert = racine.join("ouvert");
        let sain = racine.join("sain");
        super::creer_prive(&ouvert, true).unwrap();
        super::creer_prive(&sain, true).unwrap();
        std::fs::set_permissions(&ouvert, std::fs::Permissions::from_mode(0o777)).unwrap();
        std::os::unix::fs::symlink(&ouvert, racine.join("vers-ouvert")).unwrap();
        std::os::unix::fs::symlink(&sain, racine.join("vers-sain")).unwrap();
        assert!(super::creer_dossier_de_lot(&racine.join("vers-ouvert"), "h", 0).is_err());
        assert!(
            !ouvert.join("Avash").exists(),
            "Avash créé dans un dossier refusé"
        );
        let d = super::creer_dossier_de_lot(&racine.join("vers-sain"), "h", 0).unwrap();
        let attendu = std::fs::canonicalize(&sain).unwrap().join("Avash");
        assert_eq!(
            d.parent(),
            Some(attendu.as_path()),
            "chemin d'accord non résolu"
        );
        let _ = std::fs::remove_dir_all(&racine);
    }

    #[test]
    fn chaque_lot_arrive_dans_un_dossier_neuf() {
        // La maison, un de ses ancêtres ou un chemin relatif ne sont pas un
        // dossier des téléchargements.
        // Chemins absolus de la plate-forme : « /home/a » n'en est pas un
        // sous Windows, où la maison serait refusée avant le cas à juger.
        let (maison, mauvais) = if cfg!(windows) {
            (
                "C:\\Users\\a",
                ["C:\\Users\\a", "C:\\Users\\a\\", "C:\\", "Downloads"],
            )
        } else {
            ("/home/a", ["/home/a", "/home/a/", "/", "Downloads"])
        };
        let maison = PathBuf::from(maison);
        for mauvais in mauvais {
            assert_eq!(
                super::base_depuis(Some(PathBuf::from(mauvais)), Some(maison.clone())).unwrap(),
                maison.join("Downloads"),
                "{mauvais}"
            );
        }
        assert!(super::base_depuis(None, Some(PathBuf::from("relatif"))).is_err());
        assert!(super::base_depuis(None, None).is_err());
        let base =
            std::env::temp_dir().join(format!("avash-reception-lots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let a = super::creer_dossier_de_lot(&base, "../../etc", 0).unwrap();
        let b = super::creer_dossier_de_lot(&base, "../../etc", 0).unwrap();
        assert_ne!(a, b);
        for d in [&a, &b] {
            // Le dossier rendu est canonique : sous macOS, le dossier
            // temporaire passe par le lien /var -> /private/var.
            assert_eq!(
                d.parent(),
                Some(base.join("Avash").canonicalize().unwrap().as_path()),
                "{}",
                d.display()
            );
            assert!(
                std::fs::read_dir(d).unwrap().next().is_none(),
                "dossier neuf et vide"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Le format que le processus RDP écrit (`fichiers::ligne_lot`) ; toute
    /// autre ligne de sa sortie standard n'est pas un lot.
    #[test]
    fn un_lot_se_lit_sur_la_sortie_du_sidecar() {
        let l = lot_depuis_ligne(
            r#"FICHIERS {"lot":3,"empreinte":"ab","nombre":2,"octets":9,"fichiers":[{"chemin":"d","taille":0,"dossier":true},{"chemin":"d/a.txt","taille":9,"dossier":false}]}"#,
        )
        .unwrap();
        assert_eq!(
            (l.numero, l.nombre, l.octets, l.fichiers.len()),
            (3, 2, 9, 2)
        );
        assert!(lot_depuis_ligne("5000 jeton").is_none());
        assert!(lot_depuis_ligne("FICHIERS {pas du json").is_none());
    }

    /// La fixture commune, écrite par `ligne_lot` du processus
    /// RDP avec des noms hostiles, se relit telle quelle.
    #[test]
    fn la_fixture_commune_du_sidecar_se_relit() {
        let texte = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/lot-fichiers-hostile.txt"),
        )
        .expect("fixture commune absente");
        let l = lot_depuis_ligne(texte.trim_end_matches(['\r', '\n'])).expect("ligne illisible");
        assert_eq!(
            (l.numero, l.nombre, l.caches, l.octets, l.tailles_inconnues),
            (42, 6, 1, 15, 1)
        );
        assert_eq!(l.empreinte.len(), 64);
        let noms: Vec<&str> = l.fichiers.iter().map(|e| e.chemin.as_str()).collect();
        assert!(noms.contains(&"guillemets \"x\".txt"), "{noms:?}");
        // U+2028 (séparateur de ligne) arrive déjà neutralisé par l'annonce
        // du processus : jamais brut dans la ligne ni dans la boîte.
        assert!(noms.contains(&"sep\u{FFFD}ligne.txt"), "{noms:?}");
        assert!(!texte.contains('\u{2028}'));
        assert!(noms.iter().any(|n| n.chars().count() == 260), "{noms:?}");
        assert!(
            noms.iter()
                .any(|n| n.contains("barre") && n.contains("inverse")),
            "{noms:?}"
        );
    }

    /// La boîte native montre les premiers noms, neutralisés, et compte le
    /// reste ; un contrôle de direction ne ment pas sur l'extension.
    #[test]
    fn la_boite_de_consentement_montre_la_liste_sans_se_laisser_tromper() {
        let fichiers = (0..12)
            .map(|n| super::ElementLot {
                chemin: if n == 0 {
                    "malware\u{202E}txt.exe".to_owned()
                } else if n == 1 {
                    ".config/autostart/x.desktop".to_owned()
                } else {
                    format!("f{n}")
                },
                taille: 1,
                dossier: false,
            })
            .collect();
        let lot = Lot {
            numero: 1,
            empreinte: String::new(),
            nombre: 40,
            caches: 2,
            octets: 3 * 1024 * 1024 / 2,
            tailles_inconnues: 0,
            fichiers,
        };
        let (titre, texte, oui, _) = texte_consentement(
            &lot,
            "serveur\u{202E}lmth.exe",
            &PathBuf::from("/home/a/Avash"),
            false,
        );
        // La boîte nomme le bureau dont viennent les fichiers,
        // neutralisé lui aussi.
        assert!(titre.contains("serveur\u{FFFD}lmth.exe"), "{titre}");
        assert!(texte.contains("serveur\u{FFFD}lmth.exe"), "{texte}");
        assert!(texte.contains("40 élément(s), 1,5 Mio"), "{texte}");
        assert!(texte.contains("malware\u{FFFD}txt.exe"), "{texte}");
        assert!(!texte.contains('\u{202E}'));
        assert!(
            texte.contains("f9") && !texte.contains("f10"),
            "dix noms au plus"
        );
        assert!(texte.contains("… et 30 autre(s), non listé(s)"), "{texte}");
        assert!(texte.contains("/home/a/Avash"));
        assert!(
            texte.contains(".config/autostart/x.desktop  (caché)"),
            "{texte}"
        );
        assert!(texte.contains("2 élément(s) aux noms cachés"), "{texte}");
        assert_eq!(oui, "Recevoir");
        assert!(!texte.contains("inconnue"), "{texte}");
        assert_eq!(affichable("a\nb"), "a\u{FFFD}b");
        assert_eq!(taille_lisible(512, true), "512 B");
    }

    /// Des fichiers dont le distant ne dit pas la taille ne s'affichent pas
    /// « 0 o » : la boîte dit que leur taille est inconnue, dans les deux
    /// langues.
    #[test]
    fn la_boite_dit_qu_une_taille_est_inconnue_au_lieu_de_zero() {
        let element = |chemin: &str, taille| super::ElementLot {
            chemin: chemin.to_owned(),
            taille,
            dossier: false,
        };
        let tout_inconnu = Lot {
            numero: 1,
            empreinte: String::new(),
            nombre: 2,
            caches: 0,
            octets: 0,
            tailles_inconnues: 2,
            fichiers: vec![element("a.bin", 0), element("b.bin", 0)],
        };
        let dest = PathBuf::from("/home/a/Avash");
        let (_, fr, _, _) = texte_consentement(&tout_inconnu, "h", &dest, false);
        assert!(fr.contains("2 élément(s), taille inconnue :"), "{fr}");
        assert!(!fr.contains("0 o"), "{fr}");
        let (_, en, _, _) = texte_consentement(&tout_inconnu, "h", &dest, true);
        assert!(en.contains("2 item(s), unknown size:"), "{en}");
        let en_partie = Lot {
            nombre: 3,
            octets: 2048,
            tailles_inconnues: 1,
            fichiers: vec![element("a.bin", 0), element("c.bin", 2048)],
            ..tout_inconnu
        };
        let (_, fr, _, _) = texte_consentement(&en_partie, "h", &dest, false);
        assert!(
            fr.contains("3 élément(s), au moins 2,0 Kio (1 taille(s) inconnue(s)) :"),
            "{fr}"
        );
        let (_, en, _, _) = texte_consentement(&en_partie, "h", &dest, true);
        assert!(
            en.contains("3 item(s), at least 2.0 KiB (1 unknown size(s)):"),
            "{en}"
        );
    }

    /// Un dossier qui casserait le protocole ligne à ligne, ou relatif, ne
    /// s'accorde pas.
    #[test]
    fn l_accord_s_ecrit_sur_une_ligne_et_refuse_un_dossier_piege() {
        let e = "0f".repeat(32);
        let lot = Lot {
            numero: 4,
            empreinte: e.clone(),
            nombre: 1,
            caches: 0,
            octets: 1,
            tailles_inconnues: 0,
            fichiers: Vec::new(),
        };
        let absolu = std::env::temp_dir().join("Avash").join("h-1");
        assert_eq!(
            ligne_accord(&lot, &absolu),
            Some(format!("ACCORD 4 {e} {}\n", absolu.display()))
        );
        assert_eq!(ligne_accord(&lot, &absolu.join("x\nAUTORISE /etc")), None);
        assert_eq!(ligne_accord(&lot, &PathBuf::from("relatif")), None);
        // Une empreinte qui n'en est pas une (espace, saut de ligne) ne passe pas.
        for e in ["x /etc".to_owned(), format!("{}\nACCORD", "0".repeat(57))] {
            let piege = Lot {
                empreinte: e,
                ..lot.clone()
            };
            assert_eq!(ligne_accord(&piege, &absolu), None);
        }
    }
}
