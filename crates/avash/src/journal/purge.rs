//! La purge des vieilles sessions (conception, 6.6) et l'espace occupé.
//!
//! La purge a lieu au lancement, puis une fois par jour (l'appelant). Elle ne
//! retire que des `.avj` de session : jamais l'index ni ses fichiers tournés,
//! qui portent la trace de ce qui a été retiré, jamais `keys.avk` ni
//! `journal.yaml`. Les temporaires orphelins d'une écriture interrompue
//! (`keys.avk.tmp-*`, `journal.yaml.tmp-*`, `index.avj.tmp-*`) partent quand
//! ils ont plus d'un jour : plus jeunes, une écriture peut être en cours.

use super::index::{self, Index};
use anyhow::Result;
use std::path::Path;
use std::time::{Duration, SystemTime};

const JOUR: u64 = 86_400;

/// Préfixes des temporaires que la purge retire passé un jour.
const TEMPORAIRES: [&str; 3] = ["keys.avk.tmp-", "journal.yaml.tmp-", "index.avj.tmp-"];

/// Retire les sessions ouvertes il y a plus de `retention_jours` à
/// `maintenant`, note chacune dans l'index (`purged`) et rend leur nombre.
///
/// L'âge d'une session est celui que l'index a noté à son ouverture, qui est
/// authentifié ; la date du nom ne sert qu'aux sessions que l'index ne connaît
/// pas. Sans quoi une session récente renommée à une vieille date aurait été
/// effacée et notée « purgée », c'est-à-dire effacée sans laisser d'alerte.
///
/// # Errors
/// La racine du journal illisible.
pub fn purger(
    dir: &Path,
    index: &mut Index,
    retention_jours: u32,
    maintenant: SystemTime,
) -> Result<usize> {
    // Ce que l'index a en attente (une ouverture toute récente) doit être sur
    // le disque pour entrer dans le registre.
    if let Err(e) = index.vider() {
        tracing::warn!("journal : vidage de l'index avant la purge : {e:#}");
    }
    let registre = index::registre_du_journal(dir, index.cles());
    let limite = maintenant
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        .saturating_sub(u64::from(retention_jours) * JOUR);
    let mut purgees = 0;
    for chemin in index::fichiers_de_session(dir)? {
        let Some((date_nom, id)) = index::analyser_nom(&chemin) else {
            // Un `.avj` au nom inattendu n'est pas à nous : la vérification le
            // signale, la purge n'y touche pas.
            continue;
        };
        let ouverture = registre
            .get(id)
            .and_then(|t| t.ouverte.as_ref())
            .map_or(date_nom, |(s, _)| *s);
        if ouverture >= limite {
            continue;
        }
        let id = id.to_owned();
        match std::fs::remove_file(&chemin) {
            Ok(()) => {
                index.purgee(&id, &chemin);
                purgees += 1;
                // Le mois, puis l'année, s'ils restent vides. Jamais la
                // racine, et jamais un répertoire qu'aucune purge n'a vidé :
                // celui du mois courant peut attendre son premier fichier.
                for rep in chemin.ancestors().skip(1).take(2) {
                    if rep == dir || std::fs::remove_dir(rep).is_err() {
                        break;
                    }
                }
            }
            Err(e) => tracing::warn!("journal : purge de {} : {e}", chemin.display()),
        }
    }
    retirer_temporaires(dir, maintenant);
    if let Err(e) = index.vider() {
        tracing::warn!("journal : vidage de l'index après la purge : {e:#}");
    }
    Ok(purgees)
}

/// Retire les temporaires orphelins de plus d'un jour à la racine.
fn retirer_temporaires(dir: &Path, maintenant: SystemTime) {
    let Ok(lecture) = std::fs::read_dir(dir) else {
        return;
    };
    for entree in lecture.filter_map(std::result::Result::ok) {
        let nom = entree.file_name();
        let nom = nom.to_string_lossy();
        if !TEMPORAIRES.iter().any(|p| nom.starts_with(p)) {
            continue;
        }
        let Ok(meta) = entree.metadata() else {
            continue;
        };
        let vieux = meta
            .modified()
            .ok()
            .and_then(|m| maintenant.duration_since(m).ok())
            .is_some_and(|age| age > Duration::from_secs(JOUR));
        if meta.is_file() && vieux {
            if let Err(e) = std::fs::remove_file(entree.path()) {
                tracing::warn!("journal : retrait de {nom} : {e}");
            }
        }
    }
}

/// L'espace qu'occupe le journal sous `dir`, en octets : sessions, index,
/// clés et réglages. Les liens symboliques ne sont pas suivis ; un répertoire
/// illisible compte pour zéro.
#[must_use]
pub fn espace_occupe(dir: &Path) -> u64 {
    let mut total = 0u64;
    let mut pile = vec![dir.to_owned()];
    while let Some(rep) = pile.pop() {
        let Ok(lecture) = std::fs::read_dir(&rep) else {
            continue;
        };
        for entree in lecture.filter_map(std::result::Result::ok) {
            let Ok(meta) = entree.metadata() else {
                continue;
            };
            if meta.is_dir() {
                pile.push(entree.path());
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}
