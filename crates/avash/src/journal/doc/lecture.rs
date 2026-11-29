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
//! **Une seule passe.** Les sessions se choisissent sur l'index (ouverture,
//! clôture, identifiant) **avant** tout déchiffrement, et chaque fichier
//! retenu ne se relit qu'une fois : la même relecture donne l'état et les
//! événements. La revue finale de la phase 2 a trouvé une lecture
//! quadratique : chaque liste passait par la vérification complète, qui
//! déchiffre tout le journal, puis relisait les sessions retenues, et le
//! journal des commandes recommençait à chaque lot de huit.
//!
//! **Rien en clair sur le disque.** Les événements ne vivent qu'en mémoire,
//! dans les [`SessionLue`] rendues ; ce module n'écrit aucun fichier.

use super::super::cles::{JeuDeCles, Provenance};
use super::super::index::{self, analyser_nom, fichiers_de_session};
use super::super::{relire, Etat, Evenement};
use anyhow::{bail, Context as _, Result};
use std::path::{Path, PathBuf};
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
    /// La session est encore ouverte dans un onglet de ce lancement : sans
    /// `end`, elle se relit « tronquée », mais elle est **en cours**. Posé
    /// par l'interface, qui connaît les onglets ; jamais par la lecture.
    pub en_cours: bool,
}

/// Une session relue : son résumé et ses événements, en mémoire seulement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLue {
    pub resume: ResumeSession,
    pub evenements: Vec<Evenement>,
}

/// Une session du journal, choisie sur l'index sans avoir été déchiffrée.
#[derive(Debug, Clone)]
pub struct SessionAuJournal {
    pub id: String,
    /// L'ouverture notée par l'index (ou, en provenance éphémère, la date du
    /// nom du fichier).
    pub ouverture: SystemTime,
    /// La clôture notée par l'index ; absente d'une session encore ouverte,
    /// tronquée, ou éphémère (sans index).
    pub fermee: Option<SystemTime>,
    /// La taille du fichier chiffré.
    pub octets: u64,
    source: Source,
}

#[derive(Debug, Clone)]
enum Source {
    Index(index::Candidate),
    Ephemere(PathBuf),
}

impl SessionAuJournal {
    /// Une session éphémère (`fichier`) aux dates choisies : les tests de
    /// l'arrêt anticipé du journal des commandes (l'index date la clôture à
    /// l'horloge murale, qu'un test ne choisit pas).
    #[cfg(test)]
    pub(crate) fn pour_test(
        id: &str,
        fichier: PathBuf,
        ouverture: SystemTime,
        fermee: Option<SystemTime>,
    ) -> Self {
        SessionAuJournal {
            id: id.to_owned(),
            ouverture,
            fermee,
            octets: 0,
            source: Source::Ephemere(fichier),
        }
    }

    /// Déchiffre la session, une fois : l'état et les événements viennent de
    /// la même relecture. Un fichier qui ne se relit pas (manquant, en-tête
    /// illisible) rend une session vide, avec l'état qui le dit.
    #[must_use]
    pub fn lire(&self, jeu: &JeuDeCles) -> SessionLue {
        let (etat, relu) = match &self.source {
            Source::Index(c) => c.juger(jeu),
            Source::Ephemere(fichier) => match relire(fichier, &jeu.cles) {
                Ok(r) => (r.etat.clone(), Some(r)),
                Err(err) => (Etat::Alteree(format!("{err:#}")), None),
            },
        };
        let mut resume = ResumeSession {
            id: self.id.clone(),
            ouverture: self.ouverture,
            fin: None,
            protocole: String::new(),
            hote: String::new(),
            utilisateur: String::new(),
            alias: String::new(),
            decalage_min: None,
            etat,
            en_cours: false,
        };
        let Some(r) = relu else {
            return SessionLue {
                resume,
                evenements: Vec::new(),
            };
        };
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
                    resume.fin = Some(self.ouverture + Duration::from_millis(*t));
                }
                _ => {}
            }
        }
        SessionLue {
            resume,
            evenements: r.evenements,
        }
    }
}

/// Les sessions de `dir`, triées par ouverture, **sans rien déchiffrer** :
/// d'après l'index scellé, sauf pour la provenance éphémère, qui n'en a pas.
/// Les fichiers d'index en défaut et les `.avj` au nom inattendu n'y sont
/// pas : ce ne sont pas des sessions qu'on peut citer.
///
/// # Errors
/// La racine du journal illisible.
pub fn relever(
    dir: &Path,
    jeu: &JeuDeCles,
    provenance: Provenance,
) -> Result<Vec<SessionAuJournal>> {
    let mut v = Vec::new();
    if provenance == Provenance::Ephemere {
        for fichier in fichiers_de_session(dir).context("liste des sessions éphémères")? {
            // Sans date ni identifiant dans le nom, on ne sait pas la citer.
            let Some((secondes, id)) = analyser_nom(&fichier) else {
                continue;
            };
            v.push(SessionAuJournal {
                id: id.to_owned(),
                ouverture: SystemTime::UNIX_EPOCH + Duration::from_secs(secondes),
                fermee: None,
                octets: std::fs::metadata(&fichier).map_or(0, |m| m.len()),
                source: Source::Ephemere(fichier),
            });
        }
    } else {
        let releve = index::relever(dir, jeu, provenance).context("vérification du journal")?;
        for c in releve.candidates {
            v.push(SessionAuJournal {
                id: c.id.clone(),
                ouverture: c.ouverture,
                fermee: c.fermee,
                octets: c.octets,
                source: Source::Index(c),
            });
        }
    }
    v.sort_by(|a, b| (a.ouverture, &a.id).cmp(&(b.ouverture, &b.id)));
    Ok(v)
}

/// Les sessions dont l'ouverture tombe dans `[de, a]`, triées par ouverture.
/// Les altérées et les tronquées y sont avec leur état. Seules celles de la
/// période se déchiffrent, une fois chacune.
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
    lister_annulable(dir, jeu, provenance, de, a, &|| true)
}

/// [`lister`], et `continuer` consulté avant chaque session : une lecture
/// qu'une demande plus récente a remplacée s'arrête.
///
/// # Errors
/// La racine du journal illisible ; [`LECTURE_ANNULEE`] quand `continuer`
/// répond non.
pub fn lister_annulable(
    dir: &Path,
    jeu: &JeuDeCles,
    provenance: Provenance,
    de: SystemTime,
    a: SystemTime,
    continuer: &dyn Fn() -> bool,
) -> Result<Vec<ResumeSession>> {
    let mut v = Vec::new();
    for s in relever(dir, jeu, provenance)?
        .into_iter()
        .filter(|s| s.ouverture >= de && s.ouverture <= a)
    {
        if !continuer() {
            bail!(LECTURE_ANNULEE);
        }
        v.push(s.lire(jeu).resume);
    }
    Ok(v)
}

/// Ce que rend une lecture qu'une demande plus récente a rendue inutile.
pub const LECTURE_ANNULEE: &str = "lecture annulée : une demande plus récente l'a remplacée";

/// Marge entre la clôture notée par l'index (horloge murale, à la seconde)
/// et la fin relue (`end.t`, en millisecondes depuis l'ouverture réelle).
pub const MARGE_CLOTURE: Duration = Duration::from_secs(2);

/// Les sessions qui **recouvrent** `[de, a]` : ouvertes avant `a` et
/// finies après `de`, ou encore ouvertes (sans `end`). Une session ouverte
/// avant `de` mais toujours active (un SSH resté trois jours dans un `tmux`)
/// a des commandes dans la période.
///
/// Le travail reste borné : seules les sessions ouvertes depuis moins de
/// `retour` avant `de` sont relues ; au-delà, une session sans fin connue
/// (tronquée) n'est plus cherchée. Une session que l'index dit close avant
/// `de` n'est pas déchiffrée.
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
    lister_recouvrant_annulable(dir, jeu, provenance, de, a, retour, &|| true)
}

/// [`lister_recouvrant`], et `continuer` consulté avant chaque session.
///
/// # Errors
/// La racine du journal illisible ; [`LECTURE_ANNULEE`].
pub fn lister_recouvrant_annulable(
    dir: &Path,
    jeu: &JeuDeCles,
    provenance: Provenance,
    de: SystemTime,
    a: SystemTime,
    retour: Duration,
    continuer: &dyn Fn() -> bool,
) -> Result<Vec<ResumeSession>> {
    let mut v = Vec::new();
    for s in recouvrantes(relever(dir, jeu, provenance)?, de, a, retour) {
        if !continuer() {
            bail!(LECTURE_ANNULEE);
        }
        let r = s.lire(jeu).resume;
        if r.ouverture >= de || r.fin.is_none_or(|f| f >= de) {
            v.push(r);
        }
    }
    Ok(v)
}

/// Les sessions relevées qui peuvent recouvrir `[de, a]`, d'après l'index
/// seul (voir [`lister_recouvrant`]).
#[must_use]
pub fn recouvrantes(
    sessions: Vec<SessionAuJournal>,
    de: SystemTime,
    a: SystemTime,
    retour: Duration,
) -> Vec<SessionAuJournal> {
    let debut = de.checked_sub(retour).unwrap_or(SystemTime::UNIX_EPOCH);
    sessions
        .into_iter()
        .filter(|s| s.ouverture >= debut && s.ouverture <= a)
        .filter(|s| s.ouverture >= de || s.fermee.is_none_or(|f| f + MARGE_CLOTURE >= de))
        .collect()
}

/// Les sessions `ids`, choisies sur l'index, dans l'ordre chronologique,
/// sans rien déchiffrer : à lire une par une ([`SessionAuJournal::lire`]).
///
/// # Errors
/// Un identifiant que le journal ne connaît pas (nommé dans l'erreur), ou la
/// racine du journal illisible.
pub fn choisir(
    dir: &Path,
    jeu: &JeuDeCles,
    provenance: Provenance,
    ids: &[String],
) -> Result<Vec<SessionAuJournal>> {
    let choisies: Vec<SessionAuJournal> = relever(dir, jeu, provenance)?
        .into_iter()
        .filter(|s| ids.iter().any(|i| i == &s.id))
        .collect();
    for id in ids {
        if !choisies.iter().any(|s| &s.id == id) {
            bail!("session inconnue du journal : {id}");
        }
    }
    Ok(choisies)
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
    Ok(choisir(dir, jeu, provenance, ids)?
        .iter()
        .map(|s| s.lire(jeu))
        .collect())
}
