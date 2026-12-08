//! L'écriture des documents tirés du journal : un dossier neuf pour la
//! procédure et le compte rendu, une archive chiffrée pour l'audit.
//!
//! Le dossier parent et le chemin de l'archive viennent d'une boîte native,
//! jamais du front. Rien n'est jamais écrasé : un document
//! qui en recouvrirait un autre serait une perte silencieuse.

use super::nettoyage::Profil;
use super::rendu::DocumentRendu;
use crate::journal::export_asciicast::{ecrire_archive_chiffree_neuve, verifier_phrase_archive};
use crate::journal::format::synchroniser_repertoire;
use anyhow::{bail, Context as _, Result};
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// Longueur maximale d'un nom de dossier, en caractères.
const NOM_MAX: usize = 120;

/// Machines nommées au plus dans le nom par défaut, avant `-etc`.
const MACHINES_MAX: usize = 3;

/// Assainit `nom` en nom de dossier : seuls `[A-Za-z0-9._-]` restent (un
/// accent, une barre, un espace deviennent `-`), les répétitions de `-` sont
/// réduites, les `.` et `-` de tête retirés (pas de fichier caché, pas de
/// `..`, pas d'option de commande), 120 caractères au plus. Jamais vide :
/// `document` à défaut.
#[must_use]
pub fn assainir_nom(nom: &str) -> String {
    let mut sortie = String::new();
    for c in nom.chars() {
        let c = if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            c
        } else {
            '-'
        };
        if c == '-' && sortie.ends_with('-') {
            continue;
        }
        sortie.push(c);
    }
    let mut sortie: String = sortie
        .trim_start_matches(['.', '-'])
        .chars()
        .take(NOM_MAX)
        .collect();
    // Un point final ou un tiret final ne sert à rien, et `..` n'est plus
    // possible en tête : on ne garde pas non plus de nom fait de points.
    while sortie.ends_with(['.', '-']) {
        sortie.pop();
    }
    if sortie.is_empty() {
        return "document".to_owned();
    }
    // Noms réservés de Windows (radical avant le premier point, sans casse) :
    // `CON.md` y désigne la console, pas un fichier.
    let radical = sortie.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserve = matches!(radical.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (radical.len() == 4
            && (radical.starts_with("COM") || radical.starts_with("LPT"))
            && matches!(radical.as_bytes()[3], b'1'..=b'9'));
    if reserve {
        sortie.insert(0, '_');
    }
    sortie
}

/// Le nom proposé par défaut : `AAAA-MM-JJ-sessions-<machines>-<profil>`,
/// les machines assainies et jointes par `-` (trois au plus, puis `-etc`).
#[must_use]
pub fn nom_par_defaut(date: &str, machines: &[String], profil: Profil) -> String {
    let mut noms: Vec<String> = machines
        .iter()
        .take(MACHINES_MAX)
        .map(|m| assainir_nom(m))
        .collect();
    if machines.len() > MACHINES_MAX {
        noms.push("etc".to_owned());
    }
    let suffixe = match profil {
        Profil::Procedure => "procedure",
        Profil::Audit => "audit",
        Profil::CompteRendu => "compte-rendu",
    };
    let mut nom = format!("{date}-sessions");
    for n in noms {
        nom.push('-');
        nom.push_str(&n);
    }
    nom.push('-');
    nom.push_str(suffixe);
    assainir_nom(&nom)
}

/// Le nom d'une image du document : `images/` puis un nom simple, sans
/// séparateur ni `..`. Rend la partie après `images/`.
fn nom_image(chemin: &str) -> Result<&str> {
    let simple = chemin
        .strip_prefix("images/")
        .filter(|n| !n.is_empty() && *n != "." && *n != ".." && !n.contains(['/', '\\', '\0', ':']))
        .with_context(|| format!("nom d'image invalide : {chemin:?}"))?;
    Ok(simple)
}

/// Un fichier neuf, 0600 sous Unix, jamais d'écrasement.
fn creer_fichier(chemin: &Path, contenu: &[u8]) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options
        .open(chemin)
        .with_context(|| format!("création de {}", chemin.display()))?;
    f.write_all(contenu)
        .and_then(|()| f.sync_all())
        .with_context(|| format!("écriture de {}", chemin.display()))
}

/// Un dossier neuf, 0700 sous Unix ; échoue s'il existe.
fn creer_dossier(chemin: &Path) -> Result<()> {
    // `mut` sous Unix seulement : ailleurs, clippy Windows le refuse.
    #[cfg(unix)]
    let b = {
        use std::os::unix::fs::DirBuilderExt;
        let mut b = std::fs::DirBuilder::new();
        b.mode(0o700);
        b
    };
    #[cfg(not(unix))]
    let b = std::fs::DirBuilder::new();
    b.create(chemin)
        .with_context(|| format!("création de {}", chemin.display()))
}

/// Écrit le document dans un dossier **neuf** `parent/<nom assaini>/` :
/// `<nom>.md` et `images/<fichier>`. Le dossier ne doit pas exister (jamais
/// de fusion). Si une écriture échoue après la création du dossier, tout ce
/// que cet appel a créé est retiré (au mieux) : pas de document à moitié écrit.
///
/// # Errors
/// Dossier existant, nom d'image invalide ou en double, écriture refusée.
pub fn ecrire_dossier(parent: &Path, nom: &str, doc: &DocumentRendu) -> Result<PathBuf> {
    let nom = assainir_nom(nom);
    // Tous les noms d'image sont vérifiés avant de toucher au disque.
    let images: Vec<(&str, &[u8])> = doc
        .images
        .iter()
        .map(|(n, c)| nom_image(n).map(|n| (n, c.as_slice())))
        .collect::<Result<_>>()?;
    let dossier = parent.join(&nom);
    creer_dossier(&dossier)?;
    // La création du dossier doit survivre à une coupure, comme son contenu.
    synchroniser_repertoire(parent);
    let resultat = (|| {
        creer_fichier(&dossier.join(format!("{nom}.md")), doc.md.as_bytes())?;
        if !images.is_empty() {
            creer_dossier(&dossier.join("images"))?;
        }
        for (n, contenu) in &images {
            creer_fichier(&dossier.join("images").join(n), contenu)?;
        }
        Ok(())
    })();
    if let Err(e) = resultat {
        // Le dossier est le nôtre (create_dir a réussi) : on le retire en entier.
        let _ = std::fs::remove_dir_all(&dossier);
        return Err(e);
    }
    Ok(dossier)
}

/// Écrit l'audit dans une archive chiffrée (`audit.md` et `images/…`),
/// construite en mémoire : rien de l'audit ne touche le disque en clair.
/// Refuse d'écraser un fichier existant ; le dossier parent doit exister
/// (il n'est pas créé).
///
/// # Errors
/// Phrase trop courte, `chemin` existant, parent absent, nom d'image
/// invalide, écriture refusée.
pub fn ecrire_audit(chemin: &Path, doc: &DocumentRendu, phrase: &str) -> Result<()> {
    verifier_phrase_archive(phrase)?;
    for (n, _) in &doc.images {
        nom_image(n)?;
    }
    // Simple message clair en amont : le refus réel est le `create_new` de
    // `ecrire_archive_chiffree_neuve`, sans fenêtre de course (et un lien
    // symbolique, même pendant, n'est jamais suivi).
    if std::fs::symlink_metadata(chemin).is_ok() {
        bail!("{} existe déjà : rien n'est écrasé", chemin.display());
    }
    let mut fichiers: Vec<(&str, &[u8])> = vec![("audit.md", doc.md.as_bytes())];
    fichiers.extend(doc.images.iter().map(|(n, c)| (n.as_str(), c.as_slice())));
    ecrire_archive_chiffree_neuve(chemin, &fichiers, phrase)
}
