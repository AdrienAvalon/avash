//! Lecture des sessions d'une intervention.
//!
//! Une intervention est une période (`de` à `a`) : on en liste les sessions
//! d'après l'index scellé ([`index::verifier`]), puis on en charge quelques-unes
//! en mémoire ([`charger`]). Les sessions altérées ou tronquées sont gardées
//! avec leur état : c'est aux documents de le dire, pas à la lecture de les
//! cacher (revue : « une session `Tronquee` ou `Alteree` dans la sélection »).
//!
//! **Provenance éphémère.** Les sessions d'un lancement sans trousseau vivent
//! dans un répertoire à part, `journal-ephemere`, voisin de la racine du
//! journal, **sans index** (voir `avash-ui::journal_session`), et ne se
//! relisent que pendant le lancement qui les a écrites (la clé est en
//! mémoire). La couche d'interface passe donc ce répertoire-là avec
//! `Provenance::Ephemere`. Ici, la vérification de l'index ne s'applique pas
//! (elle marquerait chaque fichier « not in index », donc altéré) : les `.avj`
//! du répertoire sont listés directement, l'ouverture vient de la date du nom
//! et l'état de la seule relecture du fichier (intacte, tronquée, altérée).
//!
//! **Rien en clair sur le disque.** Les événements ne vivent qu'en mémoire,
//! dans les [`SessionLue`] rendues ; ce module n'écrit aucun fichier.

use super::super::cles::{JeuDeCles, Provenance};
use super::super::index::{self, analyser_nom, fichiers_de_session, ID_INDEX};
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
    /// la fin ne se lit pas. `ouverture` vient de l'index (ou du nom du
    /// fichier) à la seconde près, alors que `end.t` est en millisecondes
    /// depuis l'ouverture réelle : `fin` peut donc dériver de moins d'une
    /// seconde.
    pub fin: Option<SystemTime>,
    pub protocole: String,
    pub hote: String,
    pub utilisateur: String,
    pub alias: String,
    /// Le décalage de l'heure locale du poste sur UTC à l'ouverture, en
    /// minutes (`tz_offset_min` de `meta`) : absent si la session ne se relit
    /// pas. Les documents datent les étapes à l'heure locale de la session,
    /// sinon en UTC, dit comme tel.
    pub decalage_min: Option<i32>,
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

/// Une session à lire : l'état n'est connu d'avance que si l'index l'a
/// vérifiée.
struct Candidate {
    id: String,
    fichier: std::path::PathBuf,
    ouverture: SystemTime,
    etat: Option<Etat>,
}

/// Les fichiers de session de `dir` : d'après l'index scellé, sauf pour la
/// provenance éphémère, qui n'en a pas.
fn candidates(dir: &Path, jeu: &JeuDeCles, provenance: Provenance) -> Result<Vec<Candidate>> {
    if provenance == Provenance::Ephemere {
        let mut v = Vec::new();
        for fichier in fichiers_de_session(dir).context("liste des sessions éphémères")? {
            // Sans date ni identifiant dans le nom, on ne sait pas la citer.
            let Some((secondes, id)) = analyser_nom(&fichier) else {
                continue;
            };
            let id = id.to_owned();
            v.push(Candidate {
                id,
                fichier,
                ouverture: SystemTime::UNIX_EPOCH + Duration::from_secs(secondes),
                etat: None,
            });
        }
        return Ok(v);
    }
    let etats = index::verifier(dir, jeu, provenance).context("vérification du journal")?;
    Ok(etats
        .into_iter()
        // Un fichier d'index en défaut ou un `.avj` au nom inattendu n'est
        // pas une session qu'on peut citer.
        .filter(|e| !e.id.is_empty() && e.id != ID_INDEX)
        .map(|e| Candidate {
            id: e.id,
            fichier: e.fichier,
            ouverture: e.ouverture,
            etat: Some(e.etat),
        })
        .collect())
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
    let mut sessions = Vec::new();
    for e in candidates(dir, jeu, provenance)? {
        if !garder(&e.id, e.ouverture) {
            continue;
        }
        // Un fichier qui ne se relit pas (manquant, en-tête illisible) reste
        // listé, vide, avec l'état que la vérification lui a trouvé.
        let relu = relire(&e.fichier, &jeu.cles);
        let etat = match (e.etat, &relu) {
            (Some(etat), _) => etat,
            (None, Ok(r)) => r.etat.clone(),
            (None, Err(err)) => Etat::Alteree(format!("{err:#}")),
        };
        let relu = relu.ok();
        let mut resume = ResumeSession {
            id: e.id,
            ouverture: e.ouverture,
            fin: None,
            protocole: String::new(),
            hote: String::new(),
            utilisateur: String::new(),
            alias: String::new(),
            decalage_min: None,
            etat,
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
                        tz_offset_min,
                        ..
                    } => {
                        resume.decalage_min = Some(*tz_offset_min);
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

/// Les sessions qui **recouvrent** `[de, a]` : ouvertes avant `a` et
/// finies après `de`, ou encore ouvertes (sans `end`). Une session ouverte
/// avant `de` mais toujours active (un SSH resté trois jours dans un `tmux`)
/// a des commandes dans la période.
///
/// Le travail reste borné : seules les sessions ouvertes depuis moins de
/// `retour` avant `de` sont relues ; au-delà, une session sans fin connue
/// (tronquée) n'est plus cherchée.
///
/// # Errors
/// La racine du journal illisible.
pub fn lister_recouvrant(
    dir: &Path,
    jeu: &JeuDeCles,
    provenance: Provenance,
    de: SystemTime,
    a: SystemTime,
    retour: Duration,
) -> Result<Vec<ResumeSession>> {
    let debut = de.checked_sub(retour).unwrap_or(SystemTime::UNIX_EPOCH);
    Ok(lire_tout(
        dir,
        jeu,
        provenance,
        |_, ouverture| ouverture >= debut && ouverture <= a,
        false,
    )?
    .into_iter()
    .map(|s| s.resume)
    .filter(|r| r.ouverture >= de || r.fin.is_none_or(|f| f >= de))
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
