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
//! Seules les sessions qui recouvrent la période sont déchiffrées, choisies
//! sur l'index avant tout déchiffrement, une à une (la mémoire ne tient
//! jamais qu'une session), de la plus récente à la plus ancienne par leur
//! clôture : dès que [`LECTURE_MAX`] commandes plus récentes que la clôture
//! de la suivante sont lues, la lecture s'arrête. Une session ouverte avant
//! la période mais encore active est lue aussi (recouvrement).

use super::lecture::{
    recouvrantes, relever, SessionAuJournal, SessionLue, LECTURE_ANNULEE, MARGE_CLOTURE,
};
use super::masquage::masquer_sortie;
use super::modele::{etapes, SessionEtapes};
use crate::journal::cles::{JeuDeCles, Provenance};
use crate::journal_commandes::{masquer_secrets, preparer, Entree, LECTURE_MAX, MASQUE};
use anyhow::{bail, Result};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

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
///
/// Même préparation que l'ancien journal ([`preparer`]) : une ligne qui
/// commence par une espace (`HISTCONTROL=ignorespace`) n'est pas montrée, ni
/// une ligne vide ; le capteur de la page ne l'envoie déjà pas, mais un
/// journal d'une autre origine pourrait la porter.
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
            let commande = preparer(e.commande.as_deref()?)?;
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

/// L'écart d'horloge toléré entre une commande de session et la même dans un
/// ancien fichier, en secondes : la session date à la milliseconde depuis son
/// ouverture (arrondie à la seconde), l'ancien journal à `maintenant()`.
const ECART_MAX: u64 = 1;

/// L'intervalle (en secondes depuis l'époque) que couvre une session lue ;
/// `u64::MAX` à la fin d'une session encore ouverte.
pub type Couverture = (u64, u64);

/// L'union des commandes de session et des anciens fichiers : de la plus
/// récente à la plus ancienne, [`LECTURE_MAX`] au plus.
///
/// - **Doublon** : la même commande des deux côtés à une seconde près (l'ancien
///   journal allumé pendant une session journalisée) ne compte qu'une fois ; on
///   garde celle de la session, qui a le répertoire, et le code de l'autre si
///   elle n'en a pas. Chaque entrée de session ne sert qu'à **un** doublon :
///   deux exécutions rapprochées de la même commande restent deux.
/// - **Fermé par défaut** : une ancienne entrée masquée (elle contient
///   [`MASQUE`]) tombant dans une session lue, sans équivalent côté session,
///   y a peut-être été retirée comme secret : on ne la montre pas.
#[must_use]
pub fn fusionner(
    sessions: Vec<Entree>,
    anciennes: Vec<Entree>,
    couvertures: &[Couverture],
) -> Vec<Entree> {
    let mut tout = sessions;
    let nb_sessions = tout.len();
    // Les indices des entrées de session, par commande, triés par heure.
    let mut par_commande: std::collections::HashMap<String, Vec<usize>> =
        std::collections::HashMap::new();
    for (i, e) in tout.iter().enumerate() {
        par_commande.entry(e.commande.clone()).or_default().push(i);
    }
    for v in par_commande.values_mut() {
        v.sort_by_key(|&i| tout[i].t);
    }
    let mut prise = vec![false; nb_sessions];
    for ancienne in anciennes {
        let candidat = par_commande.get(&ancienne.commande).and_then(|v| {
            let debut = v.partition_point(|&i| tout[i].t + ECART_MAX < ancienne.t);
            v[debut..]
                .iter()
                .take_while(|&&i| tout[i].t <= ancienne.t + ECART_MAX)
                .filter(|&&i| !prise[i])
                .min_by_key(|&&i| tout[i].t.abs_diff(ancienne.t))
                .copied()
        });
        if let Some(i) = candidat {
            prise[i] = true;
            if tout[i].code.is_none() {
                tout[i].code = ancienne.code;
            }
            continue;
        }
        let couverte = couvertures.iter().any(|&(de, a)| {
            ancienne.t + ECART_MAX >= de && ancienne.t <= a.saturating_add(ECART_MAX)
        });
        if couverte && ancienne.commande.contains(MASQUE) {
            continue;
        }
        tout.push(ancienne);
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

/// Ce que la lecture des sessions d'une période rend.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LecturePeriode {
    /// Les commandes de la période, de la plus récente à la plus ancienne,
    /// [`LECTURE_MAX`] au plus.
    pub entrees: Vec<Entree>,
    /// Ce que les sessions lues couvrent (voir [`fusionner`]).
    pub couvertures: Vec<Couverture>,
}

/// Jusqu'où avant la période on cherche une session encore active : un mois.
const RETOUR_MAX: Duration = Duration::from_hours(30 * 24);

/// Les commandes des sessions qui recouvrent `[de, a]` (celles ouvertes avant
/// `de` mais encore actives comprises), de la plus récente à la plus ancienne,
/// [`LECTURE_MAX`] au plus, et seulement celles dont l'heure tombe dans la
/// période. Déchiffre : à appeler hors du fil de l'interface.
///
/// # Errors
/// La racine du journal illisible.
pub fn lire_periode(
    dir: &Path,
    jeu: &JeuDeCles,
    provenance: Provenance,
    de: SystemTime,
    a: SystemTime,
) -> Result<LecturePeriode> {
    lire_periode_annulable(dir, jeu, provenance, de, a, &|| true)
}

/// [`lire_periode`], et `continuer` consulté avant chaque session.
///
/// # Errors
/// La racine du journal illisible ; [`LECTURE_ANNULEE`].
pub fn lire_periode_annulable(
    dir: &Path,
    jeu: &JeuDeCles,
    provenance: Provenance,
    de: SystemTime,
    a: SystemTime,
    continuer: &dyn Fn() -> bool,
) -> Result<LecturePeriode> {
    let choisies = recouvrantes(relever(dir, jeu, provenance)?, de, a, RETOUR_MAX);
    lire_les_plus_recentes(choisies, jeu, de, continuer, LECTURE_MAX)
}

/// Le cœur de [`lire_periode_annulable`] : les sessions déjà choisies, lues
/// de la plus récente à la plus ancienne par leur borne haute, jusqu'à
/// `max` commandes. Séparé pour que l'arrêt anticipé se teste sur des
/// clôtures choisies (l'index les date à l'horloge murale).
pub(crate) fn lire_les_plus_recentes(
    mut choisies: Vec<SessionAuJournal>,
    jeu: &JeuDeCles,
    de: SystemTime,
    continuer: &dyn Fn() -> bool,
    max: usize,
) -> Result<LecturePeriode> {
    let secondes = |t: SystemTime| t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let de_s = secondes(de);
    // La plus haute heure possible d'une commande de la session : sa clôture
    // notée (avec la marge), sinon l'infini (encore ouverte, tronquée,
    // éphémère).
    let borne = |c: Option<SystemTime>| c.map_or(u64::MAX, |f| secondes(f + MARGE_CLOTURE));
    choisies.sort_by_key(|s| std::cmp::Reverse((borne(s.fermee), s.ouverture)));
    let mut couvertures: Vec<Couverture> = Vec::with_capacity(choisies.len());
    let mut tout: Vec<Entree> = Vec::new();
    let mut reste = choisies.into_iter();
    for s in reste.by_ref() {
        // Assez de commandes plus récentes que tout ce que la suite peut
        // contenir : les sessions restantes ne changeraient rien.
        // `max` nul : rien à lire (vague 4, `tout[max - 1]` paniquait).
        if max == 0 || (tout.len() >= max && tout[max - 1].t > borne(s.fermee)) {
            couvertures.push((secondes(s.ouverture), borne(s.fermee)));
            break;
        }
        if !continuer() {
            bail!(LECTURE_ANNULEE);
        }
        let lue = s.lire(jeu);
        let r = &lue.resume;
        if r.ouverture < de && r.fin.is_some_and(|f| f < de) {
            continue;
        }
        couvertures.push((secondes(r.ouverture), r.fin.map_or(u64::MAX, secondes)));
        tout.extend(
            entrees_de(&etapes(&lue))
                .into_iter()
                .filter(|e| e.t >= de_s),
        );
        drop(lue);
        if tout.len() >= max {
            tout.sort_by_key(|e| std::cmp::Reverse(e.t));
            tout.truncate(max);
        }
    }
    // Les sessions non lues couvrent ce que l'index en dit.
    couvertures.extend(reste.map(|s| (secondes(s.ouverture), borne(s.fermee))));
    tout.sort_by_key(|e| std::cmp::Reverse(e.t));
    tout.truncate(max);
    Ok(LecturePeriode {
        entrees: tout,
        couvertures,
    })
}
