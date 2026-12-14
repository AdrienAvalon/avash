//! Les documents tirés du journal de session : procédure, compte
//! rendu et audit.
//!
//! Tout part de [`lecture`] : on choisit les sessions d'une période,
//! puis on les relit en mémoire. Rien de déchiffré n'est jamais écrit sur le
//! disque par ce module.

mod anonymisation;
pub mod bandeau;
pub mod commandes;
pub mod couleurs;
mod lancements;
pub mod lecture;
pub mod masquage;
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
mod tests_bandeau;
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
mod tests_modele;
#[cfg(test)]
mod tests_nettoyage;
#[cfg(test)]
mod tests_rejeux;
#[cfg(test)]
mod tests_rendu;
#[cfg(test)]
mod tests_retenue;
#[cfg(test)]
mod tests_sortie;
