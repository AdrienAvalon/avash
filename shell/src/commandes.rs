//! Les commandes livrées dans le binaire.
//!
//! Celles d'uutils viennent de `brush-coreutils-builtins`, choisies une à une
//! dans `Cargo.toml`. `grep`, `sed`, `find` et `xargs` n'y sont pas : elles
//! sont branchées ici, chacune sur le point d'entrée de son crate.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Write;

use brush_shell::bundled::BundledFn;

/// Code de sortie d'une commande qui n'a pas pu démarrer.
const ECHEC_AU_DEMARRAGE: i32 = 99;
/// Code de sortie d'une commande dont un argument est illisible.
const ARGUMENT_REFUSE: i32 = 1;

/// Toutes les commandes incorporées, par nom.
pub fn registre() -> HashMap<String, BundledFn> {
    let mut commandes = brush_coreutils_builtins::bundled_commands();
    for (nom, commande) in [
        ("grep", grep as BundledFn),
        ("sed", sed),
        ("find", find),
        ("xargs", xargs),
    ] {
        commandes.insert(nom.to_owned(), commande);
    }
    commandes
}

/// Ces commandes écrivent par la sortie tamponnée de Rust et le processus
/// finit par `exit` : sans ce vidage, la fin de leur sortie se perdrait.
fn vider_la_sortie() {
    let _ = std::io::stdout().flush();
}

fn grep(args: Vec<OsString>) -> i32 {
    // Un lecteur qui ferme le tube (`grep … | head -1`) arrête la commande
    // sans message de panique.
    uucore_grep::panic::mute_sigpipe_panic();
    if let Err(erreur) = uucore_grep::locale::setup_localization("grep") {
        eprintln!("grep : {erreur}");
        return ECHEC_AU_DEMARRAGE;
    }
    let code = uu_grep::uumain(args.into_iter());
    vider_la_sortie();
    code
}

fn sed(args: Vec<OsString>) -> i32 {
    let code = sed::sed::uumain(args.into_iter());
    vider_la_sortie();
    code
}

/// `find` et `xargs` ne prennent que du texte UTF-8 : un argument qui n'en est
/// pas est refusé avec son nom, au lieu d'être déformé en silence.
fn en_utf8(nom: &str, args: Vec<OsString>) -> Result<Vec<String>, i32> {
    args.into_iter()
        .map(OsString::into_string)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|refuse| {
            eprintln!(
                "{nom} : argument qui n'est pas de l'UTF-8 : {}",
                refuse.to_string_lossy()
            );
            ARGUMENT_REFUSE
        })
}

fn find(args: Vec<OsString>) -> i32 {
    let args = match en_utf8("find", args) {
        Ok(args) => args,
        Err(code) => return code,
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let dependances = findutils::find::StandardDependencies::new();
    let code = findutils::find::find_main(&args, &dependances);
    vider_la_sortie();
    code
}

fn xargs(args: Vec<OsString>) -> i32 {
    let args = match en_utf8("xargs", args) {
        Ok(args) => args,
        Err(code) => return code,
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let code = findutils::xargs::xargs_main(&args);
    vider_la_sortie();
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_registre_porte_les_commandes_branchees_ici() {
        let commandes = registre();
        for nom in ["grep", "sed", "find", "xargs", "ls", "cat", "cp", "sort"] {
            assert!(commandes.contains_key(nom), "{nom} manque au registre");
        }
    }

    #[test]
    fn factor_n_est_pas_livree() {
        // Elle seule tire `lru`, signalée non sûre : voir Cargo.toml.
        assert!(!registre().contains_key("factor"));
    }

    #[cfg(unix)]
    #[test]
    fn un_argument_hors_utf8_est_refuse_avec_un_code() {
        use std::os::unix::ffi::OsStringExt as _;
        let refuse = OsString::from_vec(vec![b'a', 0xff]);
        assert_eq!(
            en_utf8("find", vec!["find".into(), refuse]),
            Err(ARGUMENT_REFUSE)
        );
        assert_eq!(
            en_utf8("find", vec!["find".into(), ".".into()]),
            Ok(vec!["find".to_owned(), ".".to_owned()])
        );
    }
}
