//! La purge des vieilles sessions (conception, 6.6) et l'espace occupé.
//!
//! La purge a lieu au lancement, puis une fois par jour (l'appelant). Elle
//! retire les `.avj` de session échus, puis les index tournés les plus
//! anciens dont toutes les sessions sont parties (voir « Une chaîne
//! élaguable » dans `index`) ; jamais l'index courant, jamais un index qui
//! porte une alerte, jamais `keys.avk` ni `journal.yaml`. Les temporaires
//! orphelins d'une écriture interrompue (`keys.avk.tmp-*`,
//! `journal.yaml.tmp-*`, `index.avj.tmp-*`) partent quand ils ont plus d'un
//! jour : plus jeunes, une écriture peut être en cours.

use super::format::synchroniser_repertoire;
use super::index::{self, Chaine, Index, NOM_INDEX};
use anyhow::{Context as _, Result};
use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, SystemTime};

const JOUR: u64 = 86_400;

/// Préfixes des temporaires que la purge retire passé un jour.
const TEMPORAIRES: [&str; 3] = ["keys.avk.tmp-", "journal.yaml.tmp-", "index.avj.tmp-"];

/// Retire les sessions ouvertes il y a plus de `retention_jours` à
/// `maintenant`, note chacune dans l'index (`purged`) et rend leur nombre.
///
/// Seules les sessions **que l'index connaît** sont purgées, à l'âge qu'il a
/// noté à leur ouverture, qui est authentifié. La date du nom n'est jamais
/// une raison d'effacer : une session récente renommée à une vieille date,
/// ou rendue inconnue par un index tourné abîmé, aurait sinon été effacée et
/// notée « purgée », c'est-à-dire effacée sans laisser d'alerte (relecture
/// de la tâche 3). Une session inconnue reste, et la vérification la signale.
/// Le `purged` de chaque session est écrit et synchronisé **avant** que son
/// fichier ne parte : jamais de fichier effacé sans sa trace.
///
/// # Errors
/// La racine du journal illisible, ou l'index qui refuse d'écrire les
/// `purged` (rien n'est alors effacé).
pub fn purger(
    dir: &Path,
    index: &mut Index,
    retention_jours: u32,
    maintenant: SystemTime,
) -> Result<usize> {
    purger_sauf(dir, index, retention_jours, maintenant, &HashSet::new())
}

/// [`purger`], sans jamais toucher aux sessions `en_cours` (identifiants) :
/// celles que le fil du journal écrit encore. Revue finale de la phase 1 :
/// une session ouverte depuis plus longtemps que la rétention (une console
/// laissée des semaines, une horloge avancée) voyait son fichier effacé sous
/// son écrivain, qui continuait d'écrire dans un fichier sans nom, et
/// l'index la notait purgée.
///
/// # Errors
/// Comme [`purger`].
pub fn purger_sauf<S: std::hash::BuildHasher>(
    dir: &Path,
    index: &mut Index,
    retention_jours: u32,
    maintenant: SystemTime,
    en_cours: &HashSet<String, S>,
) -> Result<usize> {
    // Ce que l'index a en attente (une ouverture toute récente) doit être sur
    // le disque pour entrer dans le registre.
    if let Err(e) = index.vider() {
        tracing::warn!("journal : vidage de l'index avant la purge : {e:#}");
    }
    let chaine = index::chaine_du_journal(dir, index.cles());
    let registre = &chaine.registre;
    let limite = maintenant
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        .saturating_sub(u64::from(retention_jours) * JOUR);
    let mut a_purger = Vec::new();
    for chemin in index::fichiers_de_session(dir)? {
        let Some((_, id)) = index::analyser_nom(&chemin) else {
            // Un `.avj` au nom inattendu n'est pas à nous : la vérification le
            // signale, la purge n'y touche pas.
            continue;
        };
        if en_cours.contains(id) {
            continue;
        }
        // Inconnue de l'index, ou d'une ouverture illisible : gardée.
        let Some(ouverture) = registre
            .get(id)
            .and_then(|t| t.ouverte.as_ref())
            .and_then(|(s, _)| *s)
        else {
            continue;
        };
        if ouverture < limite {
            a_purger.push((id.to_owned(), chemin));
        }
    }
    if !a_purger.is_empty() {
        for (id, chemin) in &a_purger {
            index.purgee(id, chemin);
        }
        index
            .vider()
            .context("purge abandonnée : l'index n'a pas noté ce qu'elle allait retirer")?;
    }
    let mut purgees = 0;
    for (_, chemin) in &a_purger {
        match std::fs::remove_file(chemin) {
            Ok(()) => {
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
            // Noté purgé mais resté là : la vérification le relit comme les
            // autres, et la purge suivante réessaie.
            Err(e) => tracing::warn!("journal : purge de {} : {e}", chemin.display()),
        }
    }
    let notees: HashSet<&str> = a_purger.iter().map(|(id, _)| id.as_str()).collect();
    elaguer(dir, index, &chaine, &notees, limite);
    retirer_temporaires(dir, maintenant);
    Ok(purgees)
}

/// Retire les plus anciens index tournés devenus sans objet, du plus ancien
/// au plus récent, et s'arrête au premier qui doit rester (voir « Une chaîne
/// élaguable » dans `index`). `notees` : les sessions que cette purge vient de
/// noter purgées. Rien ne part si la chaîne a le moindre problème : élaguer
/// une chaîne rompue pourrait effacer la trace d'une altération. Chaque
/// `index_purged` est écrit et synchronisé avant que son fichier ne parte.
fn elaguer(dir: &Path, index: &mut Index, chaine: &Chaine, notees: &HashSet<&str>, limite: u64) {
    if !chaine.problemes.is_empty() {
        return;
    }
    // Le dernier maillon est l'index courant : jamais retiré.
    let Some((_, anciens)) = chaine.maillons.split_last() else {
        return;
    };
    let partie = |id: &str, fichier: &str| {
        let retiree = notees.contains(id) || chaine.registre.get(id).is_some_and(|t| t.purgee);
        let chemin = fichier.split('/').fold(dir.to_owned(), |p, c| p.join(c));
        retiree && std::fs::symlink_metadata(chemin).is_err()
    };
    let mut retirer = Vec::new();
    for m in anciens {
        let date = index::ordre_du_nom(&m.nom).0;
        let echu = crate::journal::secondes_horodatage(&format!("{date}-000000"))
            .is_some_and(|s| s + JOUR <= limite);
        let (Some(id), Some((seq, chain))) = (&m.id, &m.sceau_cite) else {
            break;
        };
        if m.nom == NOM_INDEX || m.ecarts || !echu || !m.sessions.iter().all(|(i, f)| partie(i, f))
        {
            break;
        }
        retirer.push((id, &m.nom, *seq, chain));
    }
    if retirer.is_empty() {
        return;
    }
    for (id, nom, seq, chain) in &retirer {
        index.index_retire(id, nom, *seq, chain);
    }
    if let Err(e) = index.vider() {
        tracing::warn!("journal : élagage de l'index abandonné, rien n'a été noté : {e:#}");
        return;
    }
    for (_, nom, _, _) in &retirer {
        if let Err(e) = std::fs::remove_file(dir.join(nom)) {
            // Noté retiré mais resté là : il reste dans la chaîne, qui se
            // relit comme avant, et la purge suivante le revoit.
            tracing::warn!("journal : retrait de l'index {nom} : {e}");
        }
    }
    synchroniser_repertoire(dir);
    tracing::info!("journal : {} index tourné(s) retiré(s)", retirer.len());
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
