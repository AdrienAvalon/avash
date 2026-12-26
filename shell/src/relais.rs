//! Les commandes incorporées, vues des commandes qui en lancent d'autres.
//!
//! `xargs`, `find -exec` et `env` lancent un programme du poste. Or les
//! commandes livrées ici ne sont pas des programmes : seul le shell les
//! connaît. Avant de leur passer la main, on met donc devant le nom d'une
//! commande incorporée de quoi la lancer : ce binaire et `--invoke-bundled`.
//! Comme dans le shell, elle passe avant un programme du poste du même nom.
//!
//! Chaque lecture d'arguments est prudente : au moindre doute sur la place de
//! la commande, rien n'est touché et le programme du poste est cherché comme
//! avant.

use std::ffi::{OsStr, OsString};

use brush_shell::bundled::DISPATCH_FLAG;

/// De quoi lancer une commande incorporée depuis une autre.
pub struct Relais<'a> {
    binaire: &'a OsStr,
    incorporee: &'a dyn Fn(&str) -> bool,
}

impl<'a> Relais<'a> {
    pub fn nouveau(binaire: &'a OsStr, incorporee: &'a dyn Fn(&str) -> bool) -> Self {
        Self {
            binaire,
            incorporee,
        }
    }

    /// Les arguments de `commande`, où toute commande incorporée à lancer est
    /// précédée de ce qui la lance.
    pub fn reecrire(&self, commande: &str, args: Vec<OsString>) -> Vec<OsString> {
        let places = match commande {
            "xargs" => commande_de_xargs(&args).into_iter().collect(),
            "env" => commande_d_env(&args).into_iter().collect(),
            "find" => commandes_de_find(&args),
            _ => Vec::new(),
        };
        // De la fin vers le début : une insertion ne déplace pas les places
        // qui restent à traiter.
        places
            .into_iter()
            .rev()
            .fold(args, |args, place| self.inserer(args, place))
    }

    fn inserer(&self, mut args: Vec<OsString>, place: usize) -> Vec<OsString> {
        let incorporee = args
            .get(place)
            .and_then(|nom| nom.to_str())
            .is_some_and(|nom| (self.incorporee)(nom));
        if incorporee {
            args.splice(
                place..place,
                [self.binaire.to_owned(), OsString::from(DISPATCH_FLAG)],
            );
        }
        args
    }
}

/// La place de la commande dans les arguments de `xargs`, d'après sa table
/// d'options (findutils). Les options à valeur facultative (`-e`, `-l`,
/// `--eof`) et toute option inconnue font renoncer.
fn commande_de_xargs(args: &[OsString]) -> Option<usize> {
    const COURTES_SEULES: &str = "xr0t";
    const COURTES_A_VALEUR: &str = "adnLPsIE";
    const LONGUES_SEULES: [&str; 5] = ["exit", "no-run-if-empty", "null", "verbose", "replace"];
    const LONGUES_A_VALEUR: [&str; 6] = [
        "arg-file",
        "delimiter",
        "max-args",
        "max-lines",
        "max-procs",
        "max-chars",
    ];
    let mut place = 1;
    while place < args.len() {
        let mot = args[place].to_str()?;
        if mot == "--" {
            return Some(place + 1);
        }
        if let Some(longue) = mot.strip_prefix("--") {
            place += match longue.split_once('=') {
                Some((nom, _)) if LONGUES_A_VALEUR.contains(&nom) || nom == "replace" => 1,
                None if LONGUES_SEULES.contains(&longue) => 1,
                None if LONGUES_A_VALEUR.contains(&longue) => 2,
                _ => return None,
            };
        } else if let Some(courtes) = mot.strip_prefix('-').filter(|courtes| !courtes.is_empty()) {
            let mut lettres = courtes.chars();
            let mut pas = 1;
            while let Some(lettre) = lettres.next() {
                if COURTES_SEULES.contains(lettre) {
                    continue;
                }
                let derniere = lettres.as_str().is_empty();
                if COURTES_A_VALEUR.contains(lettre) {
                    // La valeur est collée, ou c'est le mot suivant.
                    pas = if derniere { 2 } else { 1 };
                    break;
                }
                // `-i` seul remplace `{}` ; avec une valeur, on renonce.
                if lettre == 'i' && derniere {
                    break;
                }
                return None;
            }
            place += pas;
        } else {
            return Some(place);
        }
    }
    None
}

/// La place de la commande dans les arguments d'`env` : après les options
/// simples, puis les affectations `NOM=valeur`. Toute autre option fait
/// renoncer.
fn commande_d_env(args: &[OsString]) -> Option<usize> {
    let mut place = 1;
    while place < args.len() {
        let mot = args[place].to_str()?;
        place += match mot {
            "--" => {
                place += 1;
                break;
            }
            "-" | "-i" | "--ignore-environment" | "-v" | "--debug" => 1,
            "-u" | "--unset" | "-C" | "--chdir" => 2,
            _ if mot.starts_with("--unset=") || mot.starts_with("--chdir=") => 1,
            _ if mot.starts_with('-') => return None,
            _ => break,
        };
    }
    while place < args.len() {
        if !args[place].to_str()?.contains('=') {
            return Some(place);
        }
        place += 1;
    }
    None
}

/// Les places des commandes que `find` lance : le mot qui suit `-exec`,
/// `-execdir`, `-ok` ou `-okdir`. Ce qui suit jusqu'au `;` ou au `{} +` de
/// fin appartient à cette commande et n'est pas relu.
fn commandes_de_find(args: &[OsString]) -> Vec<usize> {
    let mut places = Vec::new();
    let mut place = 1;
    while place < args.len() {
        let lance = matches!(
            args[place].to_str(),
            Some("-exec" | "-execdir" | "-ok" | "-okdir")
        );
        place += 1;
        if !lance || place >= args.len() {
            continue;
        }
        places.push(place);
        while place < args.len() {
            let fin = args[place] == ";" || (args[place] == "+" && args[place - 1] == "{}");
            place += 1;
            if fin {
                break;
            }
        }
    }
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    const BINAIRE: &str = "/opt/avash/avash-shell";

    fn mots(ligne: &str) -> Vec<OsString> {
        ligne.split(' ').map(OsString::from).collect()
    }

    /// La ligne réécrite, le relais noté `@` pour la lisibilité.
    fn reecrite(ligne: &str) -> String {
        let incorporee = |nom: &str| ["cat", "grep", "echo", "find", "ls"].contains(&nom);
        let relais = Relais::nouveau(OsStr::new(BINAIRE), &incorporee);
        let args = mots(ligne);
        let commande = args[0].to_str().unwrap().to_owned();
        relais
            .reecrire(&commande, args)
            .into_iter()
            .map(|mot| mot.into_string().unwrap())
            .collect::<Vec<_>>()
            .join(" ")
            .replace(&format!("{BINAIRE} {DISPATCH_FLAG}"), "@")
    }

    #[test]
    fn xargs_lance_une_commande_incorporee_par_ce_binaire() {
        assert_eq!(reecrite("xargs grep x"), "xargs @ grep x");
        assert_eq!(reecrite("xargs -0 -n 2 cat"), "xargs -0 -n 2 @ cat");
        assert_eq!(reecrite("xargs -0rn2 cat -A"), "xargs -0rn2 @ cat -A");
        assert_eq!(reecrite("xargs -I {} cat {}"), "xargs -I {} @ cat {}");
        assert_eq!(reecrite("xargs -i cat {}"), "xargs -i @ cat {}");
        assert_eq!(
            reecrite("xargs --max-args 2 --null cat"),
            "xargs --max-args 2 --null @ cat"
        );
        assert_eq!(
            reecrite("xargs --max-args=2 --replace=X cat X"),
            "xargs --max-args=2 --replace=X @ cat X"
        );
        assert_eq!(reecrite("xargs -- cat"), "xargs -- @ cat");
    }

    #[test]
    fn xargs_ne_prend_pas_une_valeur_d_option_pour_la_commande() {
        // `cat` est ici la chaîne à remplacer, puis le fichier d'arguments.
        assert_eq!(reecrite("xargs -I cat echo cat"), "xargs -I cat @ echo cat");
        assert_eq!(reecrite("xargs -a cat grep x"), "xargs -a cat @ grep x");
        assert_eq!(reecrite("xargs -E cat"), "xargs -E cat");
        // Les arguments de la commande ne sont pas relus.
        assert_eq!(reecrite("xargs printf cat"), "xargs printf cat");
        assert_eq!(reecrite("xargs grep -e cat"), "xargs @ grep -e cat");
    }

    #[test]
    fn xargs_renonce_devant_une_option_qu_il_ne_sait_pas_lire() {
        for ligne in [
            "xargs -e cat",
            "xargs -l cat",
            "xargs --eof cat",
            "xargs -iX cat X",
            "xargs -z cat",
            "xargs --inconnue cat",
            "xargs --max-args",
            "xargs -n",
            "xargs",
            "xargs --",
        ] {
            assert_eq!(reecrite(ligne), ligne);
        }
    }

    #[test]
    fn un_programme_du_poste_et_un_chemin_restent_tels_quels() {
        assert_eq!(reecrite("xargs git log"), "xargs git log");
        assert_eq!(reecrite("xargs ./cat"), "xargs ./cat");
        assert_eq!(reecrite("xargs /bin/cat"), "xargs /bin/cat");
        assert_eq!(reecrite("env git log"), "env git log");
        assert_eq!(
            reecrite("find . -exec git add {} ;"),
            "find . -exec git add {} ;"
        );
        // Une commande qui n'en lance pas d'autre n'est jamais touchée.
        assert_eq!(reecrite("echo xargs cat"), "echo xargs cat");
    }

    #[test]
    fn env_lance_une_commande_incorporee_par_ce_binaire() {
        assert_eq!(reecrite("env cat f"), "env @ cat f");
        assert_eq!(reecrite("env A=1 B=2 grep x"), "env A=1 B=2 @ grep x");
        assert_eq!(reecrite("env -i A=1 cat"), "env -i A=1 @ cat");
        assert_eq!(reecrite("env - cat"), "env - @ cat");
        assert_eq!(reecrite("env -u A -C /tmp cat"), "env -u A -C /tmp @ cat");
        assert_eq!(
            reecrite("env --unset=A --chdir=/tmp cat"),
            "env --unset=A --chdir=/tmp @ cat"
        );
        assert_eq!(reecrite("env -- A=1 cat"), "env -- A=1 @ cat");
        // `cat` est ici le nom d'une variable à retirer.
        assert_eq!(reecrite("env -u cat ls"), "env -u cat @ ls");
    }

    #[test]
    fn env_renonce_devant_une_option_qu_il_ne_sait_pas_lire() {
        for ligne in [
            "env -S cat",
            "env -uA cat",
            "env --uns A cat",
            "env -0",
            "env A=1",
            "env",
            // Après la commande, plus rien n'est une option d'env.
            "env printf -i cat",
        ] {
            assert_eq!(reecrite(ligne), ligne);
        }
    }

    #[test]
    fn find_lance_une_commande_incorporee_par_ce_binaire() {
        assert_eq!(
            reecrite("find . -name *.log -exec cat {} ;"),
            "find . -name *.log -exec @ cat {} ;"
        );
        assert_eq!(
            reecrite("find . -execdir grep -l x {} +"),
            "find . -execdir @ grep -l x {} +"
        );
        assert_eq!(reecrite("find . -ok cat {} ;"), "find . -ok @ cat {} ;");
        assert_eq!(
            reecrite("find . -exec cat {} ; -o -exec ls {} ;"),
            "find . -exec @ cat {} ; -o -exec @ ls {} ;"
        );
    }

    #[test]
    fn find_ne_relit_pas_les_arguments_de_la_commande_lancee() {
        // Le second `-exec` est un argument de `printf`, jusqu'au `;`.
        assert_eq!(
            reecrite("find . -exec printf -exec cat ; -print"),
            "find . -exec printf -exec cat ; -print"
        );
        // Un `+` qui ne suit pas `{}` ne finit pas la commande.
        assert_eq!(
            reecrite("find . -exec cat + {} + -exec ls ;"),
            "find . -exec @ cat + {} + -exec @ ls ;"
        );
        assert_eq!(reecrite("find . -exec"), "find . -exec");
        assert_eq!(reecrite("find . -print"), "find . -print");
    }

    #[cfg(unix)]
    #[test]
    fn un_argument_hors_utf8_ne_fait_rien_reecrire_a_tort() {
        use std::os::unix::ffi::OsStringExt as _;
        let incorporee = |nom: &str| nom == "cat";
        let relais = Relais::nouveau(OsStr::new(BINAIRE), &incorporee);
        let illisible = OsString::from_vec(vec![b'-', 0xff]);
        let args = vec!["xargs".into(), illisible, "cat".into()];
        assert_eq!(relais.reecrire("xargs", args.clone()), args);
    }
}
