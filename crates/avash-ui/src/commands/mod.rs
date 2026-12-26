//! Commandes Tauri d'Avash : hôtes, one-shot, sessions PTY, SFTP, tunnels.

// Un fichier par domaine ; tout est réexporté ici, si bien que `commands::x`
// reste le chemin de chaque commande, et que chaque fichier voit ses voisins
// par `use super::*`.

mod choix_locaux;
mod cles;
mod diagnostic;
mod dossiers;
mod enregistrement;
mod fenetre;
mod gestion;
mod import;
mod journal;
mod journal_doc;
mod journal_session;
mod maj;
mod onglets;
mod rechargement;
mod sante;
mod secrets;
mod serie;
mod sessions;
mod sftp;
mod snippets;
mod terminal_local;
mod tunnels;

#[cfg(test)]
pub(crate) mod tests;
// Contre de vrais sshd en conteneur, à la demande : scripts/conformite-sshd.sh.
#[cfg(test)]
#[cfg(unix)]
mod tests_conformite_sshd;
// Les Paramètres du journal de session : sans serveur SSH, toutes plateformes.
#[cfg(test)]
mod tests_journal_reglages;
// La fenêtre « Générer un document » et les repères : sans serveur SSH non plus.
#[cfg(test)]
mod tests_journal_doc;
// Unix seulement : la fonctionnalité `outils-de-test` du cœur (serveur SSH+SFTP
// en mémoire) n'est tirée que par `[target.'cfg(unix)'.dev-dependencies]`
// dans Cargo.toml : `avash::testutil` n'existe pas sous Windows.
#[cfg(test)]
#[cfg(unix)]
mod tests_reseau;
// Unix seulement, pour la même raison que `tests_reseau` : le serveur SSH en
// mémoire du cœur.
#[cfg(test)]
#[cfg(unix)]
mod tests_journal_session;

pub use choix_locaux::*;
pub use cles::*;
pub use diagnostic::*;
pub use dossiers::*;
pub use enregistrement::*;
pub use fenetre::*;
pub use gestion::*;
pub use import::*;
pub use journal::*;
pub use journal_doc::*;
pub use journal_session::*;
pub use maj::*;
pub use onglets::*;
pub use rechargement::*;
pub use sante::*;
pub use secrets::*;
pub use serie::*;
pub use sessions::*;
pub use sftp::*;
pub use snippets::*;
pub use terminal_local::*;
pub use tunnels::*;
