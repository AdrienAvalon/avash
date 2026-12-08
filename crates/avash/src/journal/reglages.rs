//! Les réglages du journal : des réglages de **sécurité**,
//! donc côté natif, dans `journal.yaml` à la racine du journal, et non dans le
//! `localStorage` du front, que n'importe quel script de la page réécrit.
//!
//! La durée de conservation y vit : 1 an par défaut, de 30 jours à 10 ans.
//! Une clé inconnue (écrite à la main, ou laissée par une version qui
//! portait un autre réglage) est ignorée à la lecture, puis disparaît à la
//! prochaine écriture : elle ne doit jamais rendre le fichier illisible.
//! L'enregistrement lui-même est toujours actif et n'a pas d'interrupteur.

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Le fichier des réglages, à la racine du journal.
pub const FICHIER_REGLAGES: &str = "journal.yaml";
/// Conservation par défaut : un an.
pub const RETENTION_DEFAUT: u32 = 365;
/// Conservation minimale : en deçà, une séance du mois passé ne se
/// documenterait déjà plus.
pub const RETENTION_MIN: u32 = 30;
/// Conservation maximale : dix ans.
pub const RETENTION_MAX: u32 = 3650;

/// Les réglages du journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reglages {
    /// Durée de conservation des sessions, en jours.
    pub retention_jours: u32,
}

impl Default for Reglages {
    fn default() -> Self {
        Self {
            retention_jours: RETENTION_DEFAUT,
        }
    }
}

/// La forme sur le disque, en anglais comme le contenu des journaux. Un
/// entier signé et large : `-5` ou `99999999999` se ramènent à la borne au
/// lieu de rendre tout le fichier illisible. Pas de `deny_unknown_fields` :
/// une clé d'une autre version se relit sans erreur.
#[derive(Serialize, Deserialize)]
struct Fichier {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retention_days: Option<i64>,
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

/// Lit les réglages de `dir` (la racine du journal). Absents ou illisibles,
/// ce sont les réglages par défaut : la purge ne doit jamais tomber à zéro
/// jour parce que le fichier est abîmé.
#[must_use]
pub fn lire(dir: &Path) -> Reglages {
    let chemin = dir.join(FICHIER_REGLAGES);
    let texte = match std::fs::read_to_string(&chemin) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Reglages::default(),
        Err(e) => {
            tracing::warn!("journal : {} illisible : {e}", chemin.display());
            return Reglages::default();
        }
    };
    match serde_saphyr::from_str::<Fichier>(&texte) {
        Ok(f) => Reglages {
            retention_jours: f.retention_days.map_or(RETENTION_DEFAUT, borner),
        },
        Err(e) => {
            tracing::warn!("journal : {} illisible : {e}", chemin.display());
            Reglages::default()
        }
    }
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
    };
    let yaml = serde_saphyr::to_string(&f).context("sérialisation de journal.yaml")?;
    crate::ecrire_atomiquement(&dir.join(FICHIER_REGLAGES), yaml.as_bytes())
}
