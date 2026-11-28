//! Lecture des sessions d'une intervention.
//!
//! Une intervention est une période (`de` à `a`) : on en liste les sessions
//! d'après l'index scellé ([`index::verifier`]), puis on en charge quelquesunes
//! en mémoire ([`charger`]). Les sessions altérées ou tronquées sont gardées
//! avec leur état : c'est aux documents de le dire, pas à la lecture de les
//! cacher (revue : « une session `Tronquee` ou `Alteree` dans la sélection »).
//!
//! **Provenance éphémère.** Il n'existe pas de répertoire à part pour elle :
//! avec un jeu de clés en mémoire, l'index et les `.avj` vivent dans la même
//! racine que pour les autres (voir les tests de `tests_index`), seule la clé
//! est perdue à la fermeture d'Avash. Elle passe donc par le même chemin que
//! le trousseau et la phrase de passe, sans cas particulier.
//!
//! **Rien en clair sur le disque.** Les événements ne vivent qu'en mémoire,
//! dans les [`SessionLue`] rendues ; ce module n'écrit aucun fichier.

use super::super::cles::{JeuDeCles, Provenance};
use super::super::index::{self, ID_INDEX};
use super::super::{relire, Etat, Evenement};
use anyhow::{bail, Context as _, Result};
use std::path::Path;
use std::time::{Duration, SystemTime};

/// Ce qu'on dit d'une session sans relire ses événements un par un.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeSession {
    pub id: String,
    pub ouverture: SystemTime,
    /// L'heure de l'événement `end`, absente d'une session tronquée ou dont
    /// la fin ne se lit pas.
    pub fin: Option<SystemTime>,
    pub protocole: String,
    pub hote: String,
    pub utilisateur: String,
    pub alias: String,
    /// L'état vu par la vérification de l'index (plus sévère que la seule
    /// relecture du fichier : un fichier renommé ou raccourci est altéré).
    pub etat: Etat,
}

/// Une session relue : son résumé et ses événements, en mémoire seulement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLue {
    pub resume: ResumeSession,
    pub evenements: Vec<Evenement>,
}

/// Les sessions du journal (index et fichiers d'index exclus), triées par
/// ouverture, avec leurs événements si le fichier se relit.
fn lire_tout(
    dir: &Path,
    jeu: &JeuDeCles,
    provenance: Provenance,
    garder: impl Fn(&str, SystemTime) -> bool,
    avec_evenements: bool,
) -> Result<Vec<SessionLue>> {
    let etats = index::verifier(dir, jeu, provenance).context("vérification du journal")?;
    let mut sessions = Vec::new();
    for e in etats {
        // Un fichier d'index en défaut ou un `.avj` au nom inattendu n'est
        // pas une session qu'on peut citer.
        if e.id.is_empty() || e.id == ID_INDEX || !garder(&e.id, e.ouverture) {
            continue;
        }
        // Un fichier qui ne se relit pas (manquant, en-tête illisible) reste
        // listé, vide, avec l'état que la vérification lui a trouvé.
        let relu = relire(&e.fichier, &jeu.cles).ok();
        let mut resume = ResumeSession {
            id: e.id,
            ouverture: e.ouverture,
            fin: None,
            protocole: String::new(),
            hote: String::new(),
            utilisateur: String::new(),
            alias: String::new(),
            etat: e.etat,
        };
        let mut evenements = Vec::new();
        if let Some(r) = relu {
            for ev in &r.evenements {
                match ev {
                    Evenement::Meta {
                        protocol,
                        host,
                        user,
                        alias,
                        ..
                    } => {
                        resume.protocole.clone_from(protocol);
                        resume.hote.clone_from(host);
                        resume.utilisateur = user.clone().unwrap_or_default();
                        resume.alias.clone_from(alias);
                    }
                    Evenement::End { t, .. } => {
                        resume.fin = Some(e.ouverture + Duration::from_millis(*t));
                    }
                    _ => {}
                }
            }
            if avec_evenements {
                evenements = r.evenements;
            }
        }
        sessions.push(SessionLue { resume, evenements });
    }
    sessions.sort_by_key(|s| (s.resume.ouverture, s.resume.id.clone()));
    Ok(sessions)
}

/// Les sessions dont l'ouverture tombe dans `[de, a]`, triées par ouverture.
/// Les altérées et les tronquées y sont avec leur état.
///
/// # Errors
/// La racine du journal illisible.
pub fn lister(
    dir: &Path,
    jeu: &JeuDeCles,
    provenance: Provenance,
    de: SystemTime,
    a: SystemTime,
) -> Result<Vec<ResumeSession>> {
    Ok(lire_tout(
        dir,
        jeu,
        provenance,
        |_, ouverture| ouverture >= de && ouverture <= a,
        false,
    )?
    .into_iter()
    .map(|s| s.resume)
    .collect())
}

/// Charge en mémoire les sessions `ids`, dans l'ordre chronologique.
///
/// # Errors
/// Un identifiant que le journal ne connaît pas (nommé dans l'erreur), ou la
/// racine du journal illisible.
pub fn charger(
    dir: &Path,
    jeu: &JeuDeCles,
    provenance: Provenance,
    ids: &[String],
) -> Result<Vec<SessionLue>> {
    let sessions = lire_tout(
        dir,
        jeu,
        provenance,
        |id, _| ids.iter().any(|i| i == id),
        true,
    )?;
    for id in ids {
        if !sessions.iter().any(|s| &s.resume.id == id) {
            bail!("session inconnue du journal : {id}");
        }
    }
    Ok(sessions)
}
