//! Les réglages du journal : des réglages de **sécurité**,
//! donc côté natif, dans `journal.yaml` à la racine du journal, et non dans le
//! `localStorage` du front, que n'importe quel script de la page réécrit.
//!
//! La durée de conservation y vit : 30 jours par défaut, jusqu'à 10 ans.
//! L'interrupteur aussi : l'enregistrement, coupé par défaut, s'active pour
//! toutes les sessions et se coupe pour certains hôtes (par alias).
//!
//! Un journal d'avant ces défauts garde les siens (enregistrement actif, un
//! an) : changer de version ne doit ni couper un enregistrement sur lequel
//! l'utilisateur compte, ni purger onze mois de sessions. On le reconnaît à
//! un `journal.yaml` où une clé manque (depuis, les deux sont toujours
//! écrites), ou, sans fichier, à des sessions déjà sur le disque ;
//! [`figer_l_existant`] l'écrit alors une fois pour toutes. Une clé inconnue
//! (écrite à la main, ou laissée par une version qui portait un autre
//! réglage) est ignorée à la lecture, puis disparaît à la prochaine écriture :
//! elle ne doit jamais rendre le fichier illisible.

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

/// Le fichier des réglages, à la racine du journal.
pub const FICHIER_REGLAGES: &str = "journal.yaml";
/// Conservation minimale : en deçà, une séance du mois passé ne se
/// documenterait déjà plus.
pub const RETENTION_MIN: u32 = 30;
/// Conservation par défaut : 30 jours.
pub const RETENTION_DEFAUT: u32 = RETENTION_MIN;
/// Conservation d'un journal d'avant ce défaut : un an.
pub const RETENTION_D_AVANT: u32 = 365;
/// Conservation maximale : dix ans.
pub const RETENTION_MAX: u32 = 3650;
/// Au plus autant d'hôtes non enregistrés : un fichier gonflé à la main ne
/// doit pas coûter à chaque ouverture de session.
pub const HOTES_MAX: usize = 10_000;
/// Longueur maximale d'un alias retenu, en octets.
pub const ALIAS_MAX: usize = 1024;

/// Les réglages du journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reglages {
    /// Durée de conservation des sessions, en jours.
    pub retention_jours: u32,
    /// L'enregistrement des sessions, pour toutes les connexions.
    pub enregistrer: bool,
    /// Les alias dont les sessions ne sont jamais enregistrées, même
    /// l'enregistrement actif.
    pub hotes_non_enregistres: BTreeSet<String>,
}

impl Default for Reglages {
    fn default() -> Self {
        Self {
            retention_jours: RETENTION_DEFAUT,
            enregistrer: false,
            hotes_non_enregistres: BTreeSet::new(),
        }
    }
}

impl Reglages {
    /// Les défauts d'un journal d'avant : enregistrement actif, un an.
    #[must_use]
    pub fn d_avant() -> Self {
        Self {
            retention_jours: RETENTION_D_AVANT,
            enregistrer: true,
            hotes_non_enregistres: BTreeSet::new(),
        }
    }

    /// Les défauts quand `journal.yaml` ne dit rien : ceux d'avant si des
    /// sessions sont déjà sur le disque, ceux d'aujourd'hui sinon.
    fn sans_fichier(dir: &Path) -> Self {
        if super::index::nombre_de_sessions(dir) > 0 {
            Self::d_avant()
        } else {
            Self::default()
        }
    }

    /// Un `journal.yaml` présent mais illisible ne dit plus si l'enregistrement
    /// était coupé, ni pour quels hôtes : rien ne s'enregistre tant qu'il n'est
    /// pas réparé, ou réglé de nouveau. La conservation, elle, ne se raccourcit
    /// pas.
    fn illisible(dir: &Path) -> Self {
        Self {
            enregistrer: false,
            ..Self::sans_fichier(dir)
        }
    }
}

impl Reglages {
    /// Une session de cet alias s'enregistre-t-elle ? L'interrupteur
    /// général, puis l'exception de l'hôte.
    #[must_use]
    pub fn enregistre(&self, alias: &str) -> bool {
        self.enregistrer && !self.hotes_non_enregistres.contains(alias)
    }
}

/// Un alias que `journal.yaml` peut retenir : non vide, sans caractère de
/// contrôle, borné.
#[must_use]
pub fn alias_valide(alias: &str) -> bool {
    !alias.is_empty() && alias.len() <= ALIAS_MAX && !alias.contains(char::is_control)
}

/// La forme sur le disque, en anglais comme le contenu des journaux. Un
/// entier signé et large : `-5` ou `99999999999` se ramènent à la borne au
/// lieu de rendre tout le fichier illisible. Pas de `deny_unknown_fields` :
/// une clé d'une autre version se relit sans erreur.
#[derive(Serialize, Deserialize)]
struct Fichier {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retention_days: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    record_sessions: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unrecorded_hosts: Vec<String>,
}

/// Les alias lus, débarrassés de ce qu'un fichier écrit à la main pourrait
/// porter (vide, contrôle, démesure), et bornés en nombre.
fn hotes_lus(brut: Vec<String>) -> BTreeSet<String> {
    let mut hotes = BTreeSet::new();
    for a in brut {
        if hotes.len() >= HOTES_MAX {
            tracing::warn!(
                "journal : plus de {HOTES_MAX} hôtes non enregistrés, la suite est ignorée"
            );
            break;
        }
        if alias_valide(&a) {
            hotes.insert(a);
        }
    }
    hotes
}

/// La rétention ramenée dans ses bornes, avec un avertissement si elle en
/// sortait : une valeur écrite à la main ne doit ni tout purger (0 jour) ni
/// passer en silence.
fn borner(jours: i64) -> u32 {
    let borne = jours.clamp(i64::from(RETENTION_MIN), i64::from(RETENTION_MAX));
    if borne != jours {
        tracing::warn!(
            "journal : conservation de {jours} jours hors bornes ({RETENTION_MIN} à {RETENTION_MAX}), ramenée à {borne}"
        );
    }
    // Dans les bornes, donc dans `u32`.
    u32::try_from(borne).unwrap_or(RETENTION_DEFAUT)
}

/// Lit les réglages de `dir` (la racine du journal). Absents, ce sont les
/// réglages par défaut, ceux d'avant si le journal porte déjà des sessions ;
/// illisibles, de même, l'enregistrement coupé. La purge ne doit jamais se
/// raccourcir parce que le fichier manque ou est abîmé, ni l'enregistrement se
/// rallumer.
#[must_use]
pub fn lire(dir: &Path) -> Reglages {
    lire_et_dire(dir).0
}

/// [`lire`], et s'il n'y a rien à figer : `journal.yaml` dit lui-même tout ce
/// qui a un défaut, ou il est abîmé et l'écraser perdrait ce qu'il disait.
fn lire_et_dire(dir: &Path) -> (Reglages, bool) {
    let chemin = dir.join(FICHIER_REGLAGES);
    let texte = match std::fs::read_to_string(&chemin) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (Reglages::sans_fichier(dir), false);
        }
        Err(e) => {
            tracing::warn!("journal : {} illisible : {e}", chemin.display());
            return (Reglages::illisible(dir), true);
        }
    };
    match serde_saphyr::from_str::<Fichier>(&texte) {
        // Une clé qui manque : le fichier vient d'une version d'avant, qui
        // enregistrait par défaut et gardait un an.
        Ok(f) => (
            Reglages {
                retention_jours: f.retention_days.map_or(RETENTION_D_AVANT, borner),
                enregistrer: f.record_sessions.unwrap_or(true),
                hotes_non_enregistres: hotes_lus(f.unrecorded_hosts),
            },
            f.retention_days.is_some() && f.record_sessions.is_some(),
        ),
        Err(e) => {
            tracing::warn!("journal : {} illisible : {e}", chemin.display());
            (Reglages::illisible(dir), true)
        }
    }
}

/// Écrit dans `journal.yaml` les défauts d'avant d'un journal qui en dépend
/// encore (voir l'en-tête), pour qu'ils ne changent plus : sans cela, la
/// dernière session purgée couperait l'enregistrement. Un journal neuf n'est
/// pas touché. À appeler au lancement.
///
/// # Errors
/// L'écriture refusée ; les réglages lus restent alors ceux d'avant.
pub fn figer_l_existant(dir: &Path) -> Result<()> {
    let (r, complet) = lire_et_dire(dir);
    if complet || r == Reglages::default() {
        return Ok(());
    }
    ecrire(dir, &r)
}

/// Écrit les réglages dans `dir`, atomiquement et en 0600 ; une rétention
/// hors bornes y est ramenée. Écrit **tous** les réglages : pour en changer
/// un seul, relire d'abord ([`lire`]) et ne changer que lui, sinon les
/// autres reviennent à leur valeur par défaut.
///
/// # Errors
/// Sérialisation ou écriture refusée.
pub fn ecrire(dir: &Path, r: &Reglages) -> Result<()> {
    let f = Fichier {
        retention_days: Some(i64::from(borner(i64::from(r.retention_jours)))),
        record_sessions: Some(r.enregistrer),
        unrecorded_hosts: r
            .hotes_non_enregistres
            .iter()
            .filter(|a| alias_valide(a))
            .take(HOTES_MAX)
            .cloned()
            .collect(),
    };
    let yaml = serde_saphyr::to_string(&f).context("sérialisation de journal.yaml")?;
    crate::ecrire_atomiquement(&dir.join(FICHIER_REGLAGES), yaml.as_bytes())
}
