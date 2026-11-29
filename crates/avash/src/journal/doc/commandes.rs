//! Le journal des commandes lu dans les journaux de session (conception
//! 6.11, phase 2, tâche 9).
//!
//! La fenêtre du journal des commandes montre l'union de deux sources : les
//! anciens fichiers par jour (`journal_commandes`, en clair mais masqués à
//! l'écriture) et les journaux de session chiffrés, dont les `cmd` sont lues
//! ici par [`etapes`].
//!
//! # Ce qui sort, ce qui ne sort jamais
//!
//! - Une étape sans commande (un repère posé à la main) n'est pas une
//!   commande : sautée.
//! - Une étape `retiree_secret` (ses frappes touchent une plage secrète,
//!   enregistrée ou recalculée) est **retirée en entier** : on ne montre pas
//!   même sa version masquée, dans le doute (fermé par défaut).
//! - La commande passe par `masquer_secrets` (`mysql -pS3cret` devient
//!   `mysql -p••••`), le répertoire par le même masquage que dans les
//!   documents. Les octets `in` ne sont jamais rendus : le mot de passe tapé
//!   à une invite sans écho n'est dans aucune étape.
//!
//! # Borne du travail
//!
//! Seules les sessions ouvertes dans la période sont déchiffrées, par lots
//! (la mémoire ne tient jamais toutes les sessions à la fois), et le
//! résultat est borné à [`LECTURE_MAX`] entrées, les plus récentes.

use super::lecture::{charger, lister, SessionLue};
use super::masquage::masquer_sortie;
use super::modele::{etapes, SessionEtapes};
use crate::journal::cles::{JeuDeCles, Provenance};
use crate::journal_commandes::{masquer_secrets, Entree, LECTURE_MAX};
use anyhow::Result;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

/// Combien de sessions se déchiffrent à la fois.
const LOT: usize = 8;

/// Le répertoire courant, masqué comme dans les documents : ni commande ni
/// sortie, donc les deux heuristiques passent.
fn masquer_libre(texte: &str) -> String {
    let m = Zeroizing::new(masquer_secrets(texte));
    masquer_sortie(std::slice::from_ref(&*m))
        .pop()
        .unwrap_or_default()
}

/// Un numéro stable pour l'identité de la session (FNV-1a de son identifiant) :
/// deux sessions sur le même hôte ne se mélangent pas dans la fenêtre.
fn numero(id: &str) -> u64 {
    id.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Les commandes d'une session mise en étapes, masquées, dans l'ordre.
#[must_use]
pub fn entrees_de(session: &SessionEtapes) -> Vec<Entree> {
    let ouverture = session
        .resume
        .ouverture
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let s = numero(&session.resume.id);
    let utilisateur = if session.resume.utilisateur.is_empty() {
        String::new()
    } else {
        format!("{}@", session.resume.utilisateur)
    };
    let cible = format!("{utilisateur}{}", session.resume.hote);
    session
        .etapes
        .iter()
        .filter(|e| !e.retiree_secret)
        .filter_map(|e| {
            let commande = masquer_secrets(e.commande.as_deref()?);
            Some(Entree {
                t: ouverture + e.t / 1000,
                s,
                session: e.machine.clone(),
                cible: cible.clone(),
                commande,
                code: e.code,
                cwd: e.cwd.as_deref().map(masquer_libre),
            })
        })
        .collect()
}

/// L'union des commandes de session et des anciens fichiers : de la plus
/// récente à la plus ancienne, [`LECTURE_MAX`] au plus. La même commande à la
/// même seconde des deux côtés (l'ancien journal allumé pendant une session
/// journalisée) ne compte qu'une fois : on garde celle de la session, qui a
/// le répertoire, et le code de l'autre si elle n'en a pas.
#[must_use]
pub fn fusionner(sessions: Vec<Entree>, anciennes: Vec<Entree>) -> Vec<Entree> {
    let mut tout = sessions;
    let nb_sessions = tout.len();
    for ancienne in anciennes {
        let doublon = tout[..nb_sessions]
            .iter_mut()
            .find(|e| e.t == ancienne.t && e.commande == ancienne.commande);
        match doublon {
            Some(e) => {
                if e.code.is_none() {
                    e.code = ancienne.code;
                }
            }
            None => tout.push(ancienne),
        }
    }
    // Stable : à la même seconde, l'ordre d'arrivée est conservé.
    tout.sort_by_key(|e| std::cmp::Reverse(e.t));
    tout.truncate(LECTURE_MAX);
    tout
}

/// Les commandes des sessions déjà chargées (voir [`entrees_de`]).
#[must_use]
pub fn entrees_des_sessions(lues: &[SessionLue]) -> Vec<Entree> {
    lues.iter().flat_map(|l| entrees_de(&etapes(l))).collect()
}

/// Les commandes des sessions ouvertes dans `[de, a]`, de la plus récente à
/// la plus ancienne, [`LECTURE_MAX`] au plus. Déchiffre : à appeler hors du fil
/// de l'interface.
///
/// # Errors
/// La racine du journal illisible.
pub fn lire_periode(
    dir: &Path,
    jeu: &JeuDeCles,
    provenance: Provenance,
    de: SystemTime,
    a: SystemTime,
) -> Result<Vec<Entree>> {
    let ids: Vec<String> = lister(dir, jeu, provenance, de, a)?
        .into_iter()
        .map(|r| r.id)
        .collect();
    let mut tout: Vec<Entree> = Vec::new();
    for lot in ids.chunks(LOT) {
        // Une session qui disparaît entre la liste et le chargement (purge,
        // clôture concurrente) ne doit pas vider la fenêtre : on la saute.
        let lues = match charger(dir, jeu, provenance, lot) {
            Ok(l) => l,
            Err(_) => lot
                .iter()
                .filter_map(|id| charger(dir, jeu, provenance, std::slice::from_ref(id)).ok())
                .flatten()
                .collect(),
        };
        tout.extend(entrees_des_sessions(&lues));
        tout.sort_by_key(|e| std::cmp::Reverse(e.t));
        tout.truncate(LECTURE_MAX);
    }
    Ok(tout)
}
