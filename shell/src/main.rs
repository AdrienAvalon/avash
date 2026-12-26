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
mod relais;

use std::ffi::{OsStr, OsString};

use brush_shell::bundled::DISPATCH_FLAG;

/// Variable dont la présence retient `brush` d'écrire un rapport de plantage.
const TRACE_DE_PLANTAGE: &str = "RUST_BACKTRACE";

fn main() {
    preparer_l_environnement();
    // Avant `run` : le registre sert à la fois au processus d'une commande
    // incorporée et au shell, qui en fait ses commandes internes. `run`
    // n'installe ensuite rien de plus, le premier registre posé l'emporte.
    brush_shell::bundled::install(commandes::registre());
    brush_shell::entry::run();
}

/// Deux réglages posés avant tout autre fil d'exécution.
///
/// Sans `RUST_BACKTRACE`, un plantage du shell écrirait un rapport dans le
/// dossier temporaire du poste (pile d'appels, système) : la variable posée,
/// le message part sur la sortie d'erreur et rien n'est écrit. La valeur `0`
/// vaut l'absence pour les programmes lancés depuis le shell.
///
/// Le shell cherche ses programmes dans `PATH`, où une entrée vide ou
/// relative désigne le dossier courant : un programme posé dans un dossier
/// que l'on visite passerait pour une commande. Ces entrées sont retirées au
/// démarrage du shell ; ce que l'on ajoute ensuite à `PATH` reste un choix.
fn preparer_l_environnement() {
    if std::env::var_os(TRACE_DE_PLANTAGE).is_none() {
        std::env::set_var(TRACE_DE_PLANTAGE, "0");
    }
    let commande_incorporee = std::env::args_os()
        .nth(1)
        .is_some_and(|option| option == DISPATCH_FLAG);
    if commande_incorporee {
        return;
    }
    if let Some(path) = std::env::var_os("PATH") {
        let absolus = chemins_absolus(&path);
        if absolus.is_empty() {
            // Un `PATH` vide désignerait encore le dossier courant : sans la
            // variable, le shell prend ses dossiers par défaut.
            std::env::remove_var("PATH");
        } else if absolus != path {
            std::env::set_var("PATH", absolus);
        }
    }
}

/// `PATH` réduit à ses entrées absolues, dans leur ordre.
fn chemins_absolus(path: &OsStr) -> OsString {
    let absolus = std::env::split_paths(path)
        .filter(|chemin| chemin.is_absolute())
        // Une entrée que l'on ne saurait pas réécrire est retirée aussi.
        .filter(|chemin| std::env::join_paths([chemin]).is_ok());
    std::env::join_paths(absolus).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_ne_garde_que_ses_entrees_absolues() {
        #[cfg(unix)]
        let cas = [
            ("/usr/bin:/bin", "/usr/bin:/bin"),
            // Vide en tête, au milieu, en fin : le dossier courant.
            (":/usr/bin", "/usr/bin"),
            ("/usr/bin::/bin", "/usr/bin:/bin"),
            ("/usr/bin:", "/usr/bin"),
            (".:/usr/bin:bin:../outils:/bin", "/usr/bin:/bin"),
            ("", ""),
            (".", ""),
        ];
        #[cfg(windows)]
        let cas = [
            (r"C:\Windows;C:\outils", r"C:\Windows;C:\outils"),
            (r"C:\Windows;", r"C:\Windows"),
            (r";C:\Windows;;C:\outils", r"C:\Windows;C:\outils"),
            // Relatives au dossier ou au lecteur courant.
            (r".;C:\Windows;outils;\outils;C:outils", r"C:\Windows"),
            ("", ""),
        ];
        for (path, attendu) in cas {
            assert_eq!(chemins_absolus(OsStr::new(path)), attendu, "{path:?}");
        }
    }
}
