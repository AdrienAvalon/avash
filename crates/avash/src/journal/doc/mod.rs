//! Les documents tirés du journal de session : procédure, documentation
//! client et audit (conception du 28 novembre 2026, phase 2).
//!
//! Tout part de [`lecture`] : on choisit les sessions d'une intervention,
//! puis on les relit en mémoire. Rien de déchiffré n'est jamais écrit sur le
//! disque par ce module.

mod anonymisation;
pub mod commandes;
pub mod couleurs;
mod lancements;
pub mod lecture;
pub mod masquage;
pub mod mentions;
pub mod modele;
pub mod nettoyage;
pub mod rendu;
pub mod sortie;
mod textes;

#[cfg(test)]
mod tests_avance;
#[cfg(test)]
mod tests_banc_lecture;
#[cfg(test)]
mod tests_commandes;
#[cfg(test)]
mod tests_corpus;
#[cfg(test)]
mod tests_couleurs;
#[cfg(test)]
mod tests_lecture;
#[cfg(test)]
mod tests_masquage;
#[cfg(test)]
mod tests_mentions;
#[cfg(test)]
mod tests_modele;
#[cfg(test)]
mod tests_nettoyage;
#[cfg(test)]
mod tests_rejeux;
#[cfg(test)]
mod tests_rendu;
#[cfg(test)]
mod tests_sortie;
