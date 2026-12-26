//! Les commandes livrées dans le binaire.
//!
//! Celles d'uutils viennent de `brush-coreutils-builtins`, choisies une à une
//! dans `Cargo.toml`. `grep`, `sed`, `find` et `xargs` n'y sont pas : elles
//! sont branchées ici, chacune sur le point d'entrée de son crate. `clear`
//! est écrite ici : aucun de ces crates ne la fournit.
//!
//! Toutes passent par [`lancer`], qui refuse des traductions posées sur le
//! disque et donne à `xargs`, `find` et `env` de quoi lancer les autres.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use brush_shell::bundled::BundledFn;

use crate::relais::Relais;

/// Code de sortie d'une commande qui n'a pas pu démarrer.
const ECHEC_AU_DEMARRAGE: i32 = 99;
/// Code de sortie d'une commande dont un argument est illisible.
const ARGUMENT_REFUSE: i32 = 1;

/// Code de sortie d'une commande que ce binaire ne connaît pas.
const COMMANDE_INCONNUE: i32 = 127;

/// Toutes les commandes incorporées, par nom. Chacune entre par [`lancer`].
pub fn registre() -> HashMap<String, BundledFn> {
    commandes()
        .into_keys()
        .map(|nom| (nom, lancer as BundledFn))
        .collect()
}

/// L'entrée de toute commande incorporée, `args[0]` portant son nom.
fn lancer(args: Vec<OsString>) -> i32 {
    let nom = args
        .first()
        .and_then(|nom| nom.to_str())
        .unwrap_or_default()
        .to_owned();
    let commandes = commandes();
    let Some(commande) = commandes.get(&nom) else {
        eprintln!("{nom} : commande inconnue");
        return COMMANDE_INCONNUE;
    };
    let Ok(binaire) = std::env::current_exe() else {
        // Sans chemin du binaire, les commandes ne cherchent rien sur le
        // disque et aucune ne peut en lancer une autre.
        return commande(args);
    };
    if let Some(dossier) = traductions_sur_disque(&binaire, &nom, &|chemin| chemin.is_dir()) {
        eprintln!(
            "{nom} : commande refusée, des traductions posées sur le disque seraient lues : {}",
            dossier.display()
        );
        return ECHEC_AU_DEMARRAGE;
    }
    let incorporee = |nom: &str| commandes.contains_key(nom);
    let relais = Relais::nouveau(binaire.as_os_str(), &incorporee);
    commande(relais.reecrire(&nom, args))
}

/// Le dossier où une commande irait lire ses messages au lieu de ceux du
/// binaire, s'il existe.
///
/// uucore cherche des traductions à côté du binaire avant celles qu'il
/// incorpore, dont un dossier voisin de celui de l'application
/// (`<parent>/share/locales/<commande>`), que d'autres comptes du poste
/// peuvent parfois créer. Les trois emplacements sont ceux d'uucore, dans son
/// ordre ; aucun n'existe dans une installation d'Avash. Il y cherche sous
/// deux noms : celui de la commande, au démarrage, et `uucore`, pour les
/// messages d'erreur communs, à la première erreur qui en demande un.
fn traductions_sur_disque(
    binaire: &Path,
    commande: &str,
    est_un_dossier: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let dossier = binaire.parent()?;
    // Les noms sous lesquels uucore range les traductions.
    let commande = match commande {
        "[" => "test",
        "dir" | "vdir" => "ls",
        autre => autre,
    };
    [commande, MESSAGES_COMMUNS].into_iter().find_map(|nom| {
        let voisin = dossier
            .parent()
            .map(|prefixe| prefixe.join("share").join("locales").join(nom));
        [
            Some(dossier.join("locales").join(nom)),
            voisin,
            Some(dossier.join(nom)),
        ]
        .into_iter()
        .flatten()
        .find(|candidat| est_un_dossier(candidat))
    })
}

/// Le nom sous lequel uucore range les messages d'erreur communs à toutes
/// ses commandes.
const MESSAGES_COMMUNS: &str = "uucore";

/// Les commandes elles-mêmes, par nom.
fn commandes() -> HashMap<String, BundledFn> {
    let mut commandes = brush_coreutils_builtins::bundled_commands();
    for (nom, commande) in [
        ("grep", grep as BundledFn),
        ("sed", sed),
        ("find", find),
        ("xargs", xargs),
        ("clear", clear),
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
    let dependances = DependancesDeFind {
        standard: findutils::find::StandardDependencies::new(),
        sortie: RefCell::new(SeparateursUnix {
            sortie: std::io::stdout(),
            actif: cfg!(windows),
        }),
    };
    let code = findutils::find::find_main(&args, &dependances);
    vider_la_sortie();
    code
}

/// Ce dont `find` a besoin pour tourner, avec sa sortie passée par
/// [`SeparateursUnix`].
struct DependancesDeFind {
    standard: findutils::find::StandardDependencies,
    sortie: RefCell<SeparateursUnix<std::io::Stdout>>,
}

impl findutils::find::Dependencies for DependancesDeFind {
    fn get_output(&self) -> &RefCell<dyn Write> {
        &self.sortie
    }

    fn now(&self) -> SystemTime {
        self.standard.now()
    }

    fn confirm(&self, prompt: &str) -> bool {
        self.standard.confirm(prompt)
    }
}

/// Sous Windows, `find` écrirait `dossier\fichier`. Or `xargs` et `read`
/// prennent `\` pour un échappement et le retirent : `find … | xargs …`
/// chercherait `dossierfichier`. Les chemins partent donc avec `/`, que
/// Windows accepte partout et qu'un nom de fichier ne peut pas contenir.
///
/// Un `\` littéral demandé par `-printf` est changé lui aussi. Les commandes
/// lancées par `-exec` reçoivent leurs chemins en arguments : ils ne passent
/// pas par ici.
struct SeparateursUnix<S: Write> {
    sortie: S,
    actif: bool,
}

impl<S: Write> Write for SeparateursUnix<S> {
    /// Un octet écrit pour un octet reçu : le compte rendu vaut pour l'entrée.
    fn write(&mut self, octets: &[u8]) -> std::io::Result<usize> {
        if !self.actif || !octets.contains(&b'\\') {
            return self.sortie.write(octets);
        }
        let traduits: Vec<u8> = octets
            .iter()
            .map(|&octet| if octet == b'\\' { b'/' } else { octet })
            .collect();
        self.sortie.write(&traduits)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.sortie.flush()
    }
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

/// Place le curseur en haut, efface l'écran puis ce qui a défilé : ce
/// qu'écrit `clear` pour un terminal xterm, le seul qu'Avash présente.
const EFFACER_L_ECRAN: &str = "\x1b[H\x1b[2J\x1b[3J";

/// La même chose sans toucher à ce qui a défilé : `clear -x`.
const EFFACER_L_ECRAN_SEUL: &str = "\x1b[H\x1b[2J";

fn clear(args: Vec<OsString>) -> i32 {
    let sequence = match args.get(1..).unwrap_or_default() {
        [] => EFFACER_L_ECRAN,
        [option] if option == "-x" => EFFACER_L_ECRAN_SEUL,
        _ => {
            eprintln!("clear : usage : clear [-x]");
            return 1;
        }
    };
    // Une sortie fermée rend un code, pas un arrêt brutal du binaire.
    let mut sortie = std::io::stdout();
    match sortie
        .write_all(sequence.as_bytes())
        .and_then(|()| sortie.flush())
    {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_registre_porte_les_commandes_branchees_ici() {
        let commandes = commandes();
        for nom in [
            "grep", "sed", "find", "xargs", "clear", "ls", "cat", "cp", "sort",
        ] {
            assert!(commandes.contains_key(nom), "{nom} manque au registre");
        }
    }

    #[test]
    fn toute_commande_entre_par_le_meme_controle() {
        let direct = commandes();
        let registre = registre();
        assert_eq!(registre.len(), direct.len());
        for (nom, entree) in &registre {
            assert!(direct.contains_key(nom), "{nom} n'est pas une commande");
            assert!(
                std::ptr::fn_addr_eq(*entree, lancer as BundledFn),
                "{nom} n'entre pas par le contrôle"
            );
        }
    }

    #[test]
    fn les_chemins_de_find_partent_avec_des_separateurs_unix() {
        let ecrire = |actif: bool| {
            let mut sortie = SeparateursUnix {
                sortie: Vec::new(),
                actif,
            };
            let recu = b"t\\sous\\b.txt\nC:\\essai\0";
            assert_eq!(sortie.write(recu).unwrap(), recu.len());
            sortie.flush().unwrap();
            sortie.sortie
        };
        assert_eq!(ecrire(true), b"t/sous/b.txt\nC:/essai\0");
        // Hors de Windows, `\` peut faire partie d'un nom de fichier.
        assert_eq!(ecrire(false), b"t\\sous\\b.txt\nC:\\essai\0");
    }

    #[test]
    fn une_commande_inconnue_rend_son_code() {
        assert_eq!(lancer(vec!["absente".into()]), COMMANDE_INCONNUE);
        assert_eq!(lancer(Vec::new()), COMMANDE_INCONNUE);
    }

    #[test]
    fn les_traductions_sur_disque_sont_vues_aux_trois_emplacements_d_uucore() {
        let binaire = Path::new("/opt/avash/bin/avash-shell");
        let vu = |present: &'static str, commande: &str| {
            traductions_sur_disque(binaire, commande, &|chemin| chemin == Path::new(present))
        };
        for present in [
            "/opt/avash/bin/locales/ls",
            "/opt/avash/share/locales/ls",
            "/opt/avash/bin/ls",
        ] {
            assert_eq!(vu(present, "ls"), Some(PathBuf::from(present)));
            // `dir` et `vdir` lisent les traductions de `ls`, `[` celles de `test`.
            assert_eq!(vu(present, "dir"), Some(PathBuf::from(present)));
            assert_eq!(vu(present, "cat"), None);
        }
        assert_eq!(
            vu("/opt/avash/share/locales/test", "["),
            Some(PathBuf::from("/opt/avash/share/locales/test"))
        );
        // Les messages d'erreur communs se lisent sous le nom `uucore`, quelle
        // que soit la commande.
        for present in [
            "/opt/avash/bin/locales/uucore",
            "/opt/avash/share/locales/uucore",
            "/opt/avash/bin/uucore",
        ] {
            assert_eq!(vu(present, "ls"), Some(PathBuf::from(present)));
            assert_eq!(vu(present, "cat"), Some(PathBuf::from(present)));
        }
        // Rien sur le disque : la commande part.
        assert_eq!(traductions_sur_disque(binaire, "ls", &|_| false), None);
        // Un fichier du même nom n'est pas un dossier de traductions.
        assert_eq!(vu("/opt/avash/bin/locales", "ls"), None);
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
