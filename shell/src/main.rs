//! Avash : shell Unix incorporé.
//!
//! Un seul binaire : le shell `brush`, compatible bash, et les commandes Unix
//! courantes (celles d'uutils, plus `grep`, `sed`, `find` et `xargs`). Il donne
//! une invite et ces commandes à un poste qui n'en a pas, Windows d'abord,
//! sans rien installer. Ce n'est pas un Linux : ni gestionnaire de paquets ni
//! programmes Linux ; les chemins et les programmes sont ceux du poste.
//!
//! Chaque commande incorporée s'exécute dans un nouveau processus de ce même
//! binaire (`--invoke-bundled <nom> …`, mécanisme de `brush`) : redirections,
//! tubes et codes de sortie sont ceux d'un programme ordinaire.

mod commandes;

fn main() {
    // Avant `run` : le registre sert à la fois au processus d'une commande
    // incorporée et au shell, qui en fait ses commandes internes. `run`
    // n'installe ensuite rien de plus, le premier registre posé l'emporte.
    brush_shell::bundled::install(commandes::registre());
    brush_shell::entry::run();
}
