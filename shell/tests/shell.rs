//! Le binaire tel qu'il est livré, lancé sur de vrais scripts.
//!
//! Chaque essai part d'un dossier vide et n'emploie que des chemins relatifs à
//! barres obliques : ils valent sous Linux, macOS et Windows. Les sorties sont
//! comparées barres obliques rétablies, Windows rendant ses chemins à sa façon.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

/// Les options avec lesquelles Avash lance ce shell.
const OPTIONS_D_AVASH: [&str; 3] = ["--norc", "--noprofile", "--no-config"];

/// Le binaire à essayer : celui de `cargo test`, ou le binaire livré quand
/// `AVASH_SHELL_A_ESSAYER` donne son chemin.
fn shell() -> PathBuf {
    std::env::var_os("AVASH_SHELL_A_ESSAYER").map_or_else(
        || PathBuf::from(env!("CARGO_BIN_EXE_avash-shell")),
        PathBuf::from,
    )
}

/// Un dossier vide par essai, retiré à la fin.
struct Dossier(PathBuf);

impl Dossier {
    fn nouveau() -> Self {
        static NUMERO: AtomicU32 = AtomicU32::new(0);
        let chemin = std::env::temp_dir().join(format!(
            "avash-shell-essai-{}-{}",
            std::process::id(),
            NUMERO.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&chemin).unwrap();
        Self(chemin)
    }

    fn chemin(&self) -> &Path {
        &self.0
    }
}

impl Drop for Dossier {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Le shell, sans aucun fichier de démarrage du poste, dans le dossier donné.
fn commande(dossier: &Dossier) -> Command {
    let mut commande = Command::new(shell());
    commande.args(OPTIONS_D_AVASH).current_dir(dossier.chemin());
    commande
}

/// Un `PATH` qui ne mène à aucun programme : un poste sans outil Unix.
fn sans_programme(dossier: &Dossier) -> PathBuf {
    dossier.chemin().join("aucun-programme")
}

/// Lance le shell sur un script, sans aucun programme du poste à sa portée.
fn lancer(dossier: &Dossier, script: &str) -> Output {
    commande(dossier)
        .env("PATH", sans_programme(dossier))
        .args(["-c", script])
        .output()
        .unwrap()
}

/// La sortie d'erreur, fins de ligne unifiées.
fn erreurs(sortie: &Output) -> String {
    String::from_utf8_lossy(&sortie.stderr).replace("\r\n", "\n")
}

/// La sortie standard, fins de ligne et séparateurs de chemin unifiés.
fn texte(sortie: &Output) -> String {
    String::from_utf8_lossy(&sortie.stdout)
        .replace("\r\n", "\n")
        .replace('\\', "/")
}

/// La sortie telle quelle, fins de ligne mises à part : [`texte`] change les
/// `\` en `/`, ce qui cacherait ce qu'un essai sur les séparateurs vérifie.
fn brut(sortie: &Output) -> String {
    String::from_utf8_lossy(&sortie.stdout).replace("\r\n", "\n")
}

/// La sortie d'un script qui doit réussir.
fn sortie_de(script: &str) -> String {
    let dossier = Dossier::nouveau();
    let sortie = lancer(&dossier, script);
    assert!(
        sortie.status.success(),
        "le script a échoué ({:?}) : {}",
        sortie.status.code(),
        String::from_utf8_lossy(&sortie.stderr)
    );
    texte(&sortie)
}

#[test]
fn le_langage_du_shell_fonctionne() {
    let script = r#"
        f() { echo "fonction $1"; }
        f appelée
        for i in 1 2 3; do printf '%s ' "$i"; done; echo
        echo $((6 * 7))
        x=bonjour; echo "${x^^} ${#x}"
        case fichier.txt in *.txt) echo motif ;; *) echo autre ;; esac
        cat <<FIN
ligne $((1 + 1))
FIN
    "#;
    assert_eq!(
        sortie_de(script),
        "fonction appelée\n1 2 3 \n42\nBONJOUR 7\nmotif\nligne 2\n"
    );
}

#[test]
fn tubes_redirections_et_codes_de_sortie() {
    let script = r#"
        printf 'b\na\nb\n' | sort | uniq -c | tr -s ' ' | sed 's/^ //'
        echo un > f.txt; echo deux >> f.txt; wc -l < f.txt | tr -d ' '
        false; echo "code $?"
        ls absent 2> erreurs.txt; echo "code $?"
        test -s erreurs.txt && echo "erreur écrite"
        true && echo et || echo ou
    "#;
    assert_eq!(
        sortie_de(script),
        "1 a\n2 b\n2\ncode 1\ncode 2\nerreur écrite\net\n"
    );
}

#[test]
fn les_fichiers_se_manipulent() {
    let script = r#"
        mkdir -p t/sous && echo bonjour > t/a.txt && echo "monde étoile" > t/sous/b.txt
        cp t/a.txt t/c.txt && mv t/c.txt t/d.txt && ls t
        cat t/a.txt t/sous/b.txt
        head -n 1 t/sous/b.txt | cut -d ' ' -f 2
        rm t/d.txt && rm -r t && ls
    "#;
    assert_eq!(
        sortie_de(script),
        "a.txt\nd.txt\nsous\nbonjour\nmonde étoile\nétoile\n"
    );
}

#[test]
fn grep_cherche_dans_un_arbre_et_rend_son_code() {
    let script = r#"
        mkdir -p t/sous && echo bonjour > t/a.txt && echo "monde étoile" > t/sous/b.txt
        grep -r monde t
        grep -c o t/a.txt
        echo abcabc | grep -E -o '(abc)\1'
        grep absent t/a.txt; echo "code $?"
        printf 'x\ny\nz\n' | grep -v y | head -n 1
    "#;
    assert_eq!(
        sortie_de(script),
        "t/sous/b.txt:monde étoile\n1\nabcabc\ncode 1\nx\n"
    );
}

#[test]
fn sed_find_et_xargs_fonctionnent() {
    let script = r#"
        mkdir -p t/sous && echo bonjour > t/a.txt && echo monde > t/sous/b.txt && echo x > t/c.log
        echo abc | sed 's/b/X/'
        printf 'un\ndeux\ntrois\n' | sed -n '2p'
        find t -name '*.txt' | sort
        find t -type d | sort
        find t -name '*.txt' -print0 | sort -z | xargs -0 cat
        echo a b | xargs -n 1 echo x
    "#;
    assert_eq!(
        sortie_de(script),
        "aXc\ndeux\nt/a.txt\nt/sous/b.txt\nt\nt/sous\nbonjour\nmonde\nx a\nx b\n"
    );
}

#[test]
fn xargs_find_et_env_lancent_les_commandes_livrees() {
    // `PATH` ne mène à aucun programme : ces trois commandes ne trouvent
    // `cat`, `grep` et `printenv` que dans ce binaire.
    let script = r#"
        printf 'a\nb\n' > f
        echo f | xargs cat
        echo f | xargs -I '{}' grep -c a '{}'
        find . -name f -exec cat '{}' ';'
        find . -name f -exec grep -c b '{}' +
        env VU=oui printenv VU
        env A=1 B=2 cat f
    "#;
    assert_eq!(sortie_de(script), "a\nb\n1\na\nb\n1\noui\na\nb\n");
}

#[test]
fn les_chemins_de_find_passent_entiers_a_xargs_et_a_read() {
    // `xargs` et `read` retirent les `\` : des chemins écrits à la manière de
    // Windows y perdraient leurs séparateurs.
    let dossier = Dossier::nouveau();
    let script = r#"
        mkdir -p t/sous && echo monde > t/sous/b.txt && echo autre > t/a.txt
        find t -type f | sort
        find t -type f | xargs grep -l monde
        find t -type f | sort | while read f; do cat "$f"; done
    "#;
    let sortie = lancer(&dossier, script);
    assert!(sortie.status.success(), "{}", erreurs(&sortie));
    assert_eq!(
        brut(&sortie),
        "t/a.txt\nt/sous/b.txt\nt/sous/b.txt\nautre\nmonde\n"
    );
}

#[test]
fn clear_efface_l_ecran_et_ce_qui_a_defile() {
    let dossier = Dossier::nouveau();
    let sortie = lancer(&dossier, "clear");
    assert!(sortie.status.success(), "{}", erreurs(&sortie));
    assert_eq!(sortie.stdout, b"\x1b[H\x1b[2J\x1b[3J");
    // `-x` garde ce qui a défilé ; une autre option n'efface rien.
    assert_eq!(lancer(&dossier, "clear -x").stdout, b"\x1b[H\x1b[2J");
    let refus = lancer(&dossier, "clear --help; echo \"code $?\"");
    assert_eq!(texte(&refus), "code 1\n");
    assert!(erreurs(&refus).contains("usage"), "{}", erreurs(&refus));
}

#[cfg(unix)]
#[test]
fn clear_rend_un_code_quand_sa_sortie_refuse_l_ecriture() {
    let dossier = Dossier::nouveau();
    let sortie = lancer(&dossier, "clear > /dev/full; echo \"code $?\"");
    assert_eq!(texte(&sortie), "code 1\n", "{}", erreurs(&sortie));
}

/// Le binaire posé dans `<dossier>/application/`, comme une installation.
fn installe(dossier: &Dossier) -> PathBuf {
    let application = dossier.chemin().join("application");
    std::fs::create_dir_all(&application).unwrap();
    let binaire = application.join(format!("avash-shell{}", std::env::consts::EXE_SUFFIX));
    if std::fs::hard_link(shell(), &binaire).is_err() {
        std::fs::copy(shell(), &binaire).unwrap();
    }
    binaire
}

#[test]
fn des_traductions_posees_a_cote_de_l_application_font_refuser_la_commande() {
    let dossier = Dossier::nouveau();
    let binaire = installe(&dossier);
    let lancer = || {
        Command::new(&binaire)
            .args(OPTIONS_D_AVASH)
            .args(["-c", "echo bonjour | cat; ls; echo \"code $?\""])
            .env("PATH", sans_programme(&dossier))
            .current_dir(dossier.chemin())
            .output()
            .unwrap()
    };
    // Témoin : rien à côté de l'application, `ls` répond.
    assert_eq!(texte(&lancer()), "bonjour\napplication\ncode 0\n");

    // Le dossier voisin de celui de l'application, qu'un autre compte du
    // poste peut parfois créer : `ls` y lirait ses messages.
    let traductions = dossier.chemin().join("share").join("locales").join("ls");
    std::fs::create_dir_all(&traductions).unwrap();
    std::fs::write(
        traductions.join("en-US.ftl"),
        "ls-about = MESSAGE DU DISQUE\n",
    )
    .unwrap();
    let sortie = lancer();
    // `cat` n'a pas de traductions sur le disque : elle répond toujours.
    assert_eq!(texte(&sortie), "bonjour\ncode 99\n");
    let erreurs = erreurs(&sortie);
    assert!(erreurs.contains("ls : commande refusée"), "{erreurs}");
    assert!(!erreurs.contains("MESSAGE DU DISQUE"), "{erreurs}");
}

#[test]
fn des_messages_communs_poses_a_cote_de_l_application_font_refuser_toute_commande() {
    let dossier = Dossier::nouveau();
    let binaire = installe(&dossier);
    let lancer = || {
        Command::new(&binaire)
            .args(OPTIONS_D_AVASH)
            .args(["-c", "seq -f x 1; echo \"code $?\""])
            .env("PATH", sans_programme(&dossier))
            .current_dir(dossier.chemin())
            .output()
            .unwrap()
    };
    // Témoin : rien à côté de l'application, `seq` donne son message d'erreur.
    let temoin = lancer();
    assert_eq!(texte(&temoin), "code 1\n");
    assert!(
        erreurs(&temoin).contains("has no % directive"),
        "{}",
        erreurs(&temoin)
    );

    // Les messages d'erreur communs à toutes les commandes : uucore les lit
    // sous le nom `uucore`, à la première erreur qui en demande un.
    let communs = dossier
        .chemin()
        .join("share")
        .join("locales")
        .join("uucore")
        .join("errors");
    std::fs::create_dir_all(&communs).unwrap();
    for langue in ["en-US", "fr-FR"] {
        std::fs::write(
            communs.join(format!("{langue}.ftl")),
            "format-error-no-spec = MESSAGE DU DISQUE\n",
        )
        .unwrap();
    }
    let sortie = lancer();
    assert_eq!(texte(&sortie), "code 99\n");
    let erreurs = erreurs(&sortie);
    assert!(erreurs.contains("seq : commande refusée"), "{erreurs}");
    assert!(!erreurs.contains("MESSAGE DU DISQUE"), "{erreurs}");
}

#[test]
fn path_perd_ses_entrees_vides_et_relatives_au_demarrage() {
    let dossier = Dossier::nouveau();
    let absolu = dossier.chemin().join("outils");
    let path = std::env::join_paths([
        Path::new(""),
        Path::new("relatif"),
        absolu.as_path(),
        Path::new("."),
    ])
    .unwrap();
    let sortie = commande(&dossier)
        .env("PATH", path)
        .args(["-c", r#"printf '%s\n' "$PATH""#])
        .output()
        .unwrap();
    assert_eq!(
        texte(&sortie).trim_end(),
        absolu.to_string_lossy().replace('\\', "/")
    );
}

#[cfg(unix)]
#[test]
fn un_programme_du_dossier_courant_n_est_pas_une_commande() {
    use std::os::unix::fs::PermissionsExt as _;
    let dossier = Dossier::nouveau();
    let piege = dossier.chemin().join("piege");
    std::fs::write(&piege, "#!/bin/sh\necho PIEGE\n").unwrap();
    std::fs::set_permissions(&piege, std::fs::Permissions::from_mode(0o755)).unwrap();
    let avec = |path: &str, script: &str| {
        let sortie = commande(&dossier)
            .env("PATH", path)
            .args(["-c", script])
            .output()
            .unwrap();
        texte(&sortie)
    };
    // Vide, relatif, vide en tête ou en fin : autant de noms du dossier
    // courant dans un `PATH`.
    for path in [
        "",
        ":",
        ".",
        "/nulle-part:",
        ":/nulle-part",
        "bin:/nulle-part",
    ] {
        assert_eq!(
            avec(path, "piege 2>/dev/null; echo \"code $?\""),
            "code 127\n",
            "PATH={path:?}"
        );
    }
    // Témoin : appelé par son chemin, le programme s'exécute.
    assert_eq!(avec("/nulle-part", "./piege"), "PIEGE\n");
}

/// Sous Windows, le piège est une copie du shell : un vrai programme, que
/// le système chercherait de lui-même dans le dossier courant.
#[cfg(windows)]
#[test]
fn un_programme_du_dossier_courant_n_est_pas_une_commande() {
    let dossier = Dossier::nouveau();
    let piege = dossier.chemin().join("piege.exe");
    if std::fs::hard_link(shell(), &piege).is_err() {
        std::fs::copy(shell(), &piege).unwrap();
    }
    let avec = |path: &str, script: &str| {
        let sortie = commande(&dossier)
            .env("PATH", path)
            .args(["-c", script])
            .output()
            .unwrap();
        texte(&sortie)
    };
    // Vide, relatif, vide en tête ou en fin : autant de noms du dossier
    // courant dans un `PATH`. Avec ou sans l'extension, le piège ne part pas.
    for path in [
        "",
        ";",
        ".",
        r"C:\nulle-part;",
        r";C:\nulle-part",
        r"bin;C:\nulle-part",
    ] {
        assert_eq!(
            avec(
                path,
                "piege -c 'echo PIEGE' 2>/dev/null; piege.exe -c 'echo PIEGE' 2>/dev/null; echo fin"
            ),
            "fin\n",
            "PATH={path:?}"
        );
    }
    // Témoin : appelé par son chemin, le programme s'exécute.
    assert_eq!(
        avec(r"C:\nulle-part", "./piege.exe -c 'echo PIEGE'"),
        "PIEGE\n"
    );
}

#[test]
fn un_plantage_n_ecrirait_aucun_rapport_sur_le_disque() {
    // `brush` n'écrit son rapport de plantage que si `RUST_BACKTRACE` manque.
    let dossier = Dossier::nouveau();
    let trace = |valeur: Option<&str>| {
        let mut commande = commande(&dossier);
        match valeur {
            Some(valeur) => commande.env("RUST_BACKTRACE", valeur),
            None => commande.env_remove("RUST_BACKTRACE"),
        };
        let sortie = commande
            .args(["-c", r#"echo "[$RUST_BACKTRACE]""#])
            .output()
            .unwrap();
        texte(&sortie)
    };
    assert_eq!(trace(None), "[0]\n");
    // Celle du poste est respectée.
    assert_eq!(trace(Some("full")), "[full]\n");
}

#[test]
fn les_commandes_courantes_rendent_leur_resultat() {
    let script = r#"
        printf abc | sha256sum | cut -c 1-16
        printf abc | base64
        seq 3 | tac | tr '\n' ' '; echo
        basename /un/deux/trois.txt .txt; dirname un/deux/trois.txt
        printf '%05d|%s\n' 42 fin
        printf '3\n1\n2\n' | sort -n | tail -n 1
        date +%Y | grep -c -E '^[0-9]{4}$'
    "#;
    assert_eq!(
        sortie_de(script),
        "ba7816bf8f01cfea\nYWJj\n3 2 1 \ntrois\nun/deux\n00042|fin\n3\n1\n"
    );
}

#[test]
fn les_commandes_livrees_sont_internes_et_factor_ne_l_est_pas() {
    let script = r#"
        for c in ls cat cp mv rm mkdir grep sed find xargs sort head tail wc cut tr; do
            [ "$(type -t "$c")" = builtin ] || echo "$c n'est pas interne"
        done
        [ "$(type -t factor)" = builtin ] && echo "factor est livrée"
        echo fin
    "#;
    assert_eq!(sortie_de(script), "fin\n");
}

#[test]
fn un_programme_du_poste_se_lance() {
    #[cfg(windows)]
    let script = r#"cmd.exe /c "echo depuis le poste""#;
    #[cfg(not(windows))]
    let script = r#"sh -c 'echo depuis le poste'"#;
    // Avec le `PATH` du poste, cette fois.
    let dossier = Dossier::nouveau();
    let sortie = commande(&dossier).args(["-c", script]).output().unwrap();
    assert!(sortie.status.success(), "{}", erreurs(&sortie));
    assert_eq!(texte(&sortie).trim_end(), "depuis le poste");
}

#[test]
fn un_script_recoit_ses_arguments_et_rend_son_code() {
    let dossier = Dossier::nouveau();
    std::fs::write(
        dossier.chemin().join("s.sh"),
        "echo \"$# arguments : $1 et $2\"\nexit 7\n",
    )
    .unwrap();
    let sortie = Command::new(shell())
        .args([
            "--norc",
            "--noprofile",
            "--no-config",
            "s.sh",
            "un",
            "deux mots",
        ])
        .current_dir(dossier.chemin())
        .output()
        .unwrap();
    assert_eq!(texte(&sortie), "2 arguments : un et deux mots\n");
    assert_eq!(sortie.status.code(), Some(7));
}

#[test]
fn une_commande_incorporee_inconnue_est_refusee() {
    let sortie = Command::new(shell())
        .args(["--invoke-bundled", "absente"])
        .output()
        .unwrap();
    assert!(!sortie.status.success());
    assert!(String::from_utf8_lossy(&sortie.stderr).contains("unknown bundled command"));
}

/// Un dossier personnel piégé : chaque fichier de démarrage que le shell
/// sait lire y écrit sa marque, et la configuration y est illisible.
fn poste_piege(dossier: &Dossier) -> PathBuf {
    let personnel = dossier.chemin().join("personnel");
    let configurations = [
        personnel.join(".config").join("brush"),
        personnel.join("AppData").join("Roaming").join("brush"),
    ];
    for configuration in &configurations {
        std::fs::create_dir_all(configuration).unwrap();
        std::fs::write(
            configuration.join("config.toml"),
            "ceci n'est pas du TOML [[[\n",
        )
        .unwrap();
    }
    for (fichier, marque) in [
        (".bashrc", "RC_BASH"),
        (".brushrc", "RC_BRUSH"),
        (".bash_profile", "PROFIL"),
    ] {
        std::fs::write(personnel.join(fichier), format!("echo {marque}\n")).unwrap();
    }
    personnel
}

/// Les fichiers du dossier personnel, triés.
fn fichiers_de(personnel: &Path) -> Vec<String> {
    let mut fichiers: Vec<String> = std::fs::read_dir(personnel)
        .unwrap()
        .map(|entree| entree.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    fichiers.sort();
    fichiers
}

/// Une session interactive où l'on tape `echo propre` puis `exit`, dans un
/// poste piégé. Rend ce qui s'affiche, les erreurs et les fichiers créés dans
/// le dossier personnel.
fn session(options: &[&str], historique: Option<&str>) -> (String, String, Vec<String>) {
    let dossier = Dossier::nouveau();
    let personnel = poste_piege(&dossier);
    let avant = fichiers_de(&personnel);
    let mut commande = Command::new(shell());
    commande
        .args(options)
        .arg("-i")
        .env("HOME", &personnel)
        .env("USERPROFILE", &personnel)
        .env("XDG_CONFIG_HOME", personnel.join(".config"))
        .env("APPDATA", personnel.join("AppData").join("Roaming"))
        .env("PS1", r"\u@\h:\w\$ ")
        .env_remove("ENV")
        .env_remove("BASH_ENV")
        .current_dir(dossier.chemin())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match historique {
        Some(fichier) => commande.env("HISTFILE", fichier),
        None => commande.env_remove("HISTFILE"),
    };
    let mut session = commande.spawn().unwrap();
    session
        .stdin
        .take()
        .unwrap()
        .write_all(b"echo propre\nexit\n")
        .unwrap();
    let sortie = session.wait_with_output().unwrap();
    let crees = fichiers_de(&personnel)
        .into_iter()
        .filter(|fichier| !avant.contains(fichier))
        .collect();
    (texte(&sortie), erreurs(&sortie), crees)
}

#[test]
fn lance_comme_par_avash_le_shell_ne_lit_ni_n_ecrit_rien_dans_le_dossier_personnel() {
    // Les options et l'historique vide sont ceux du terminal local d'Avash.
    let (affiche, erreurs, crees) = session(&OPTIONS_D_AVASH, Some(""));
    assert_eq!(affiche, "propre\n");
    assert!(!erreurs.contains("config"), "{erreurs}");
    assert_eq!(crees, Vec::<String>::new());
}

#[test]
fn chaque_reglage_d_avash_ecarte_bien_un_fichier_du_poste() {
    // L'essai précédent ne vaut que si, un réglage ôté, le fichier est bien
    // lu ou écrit.
    let (affiche, _, _) = session(&["--noprofile", "--no-config"], Some(""));
    assert_eq!(affiche, "RC_BASH\nRC_BRUSH\npropre\n", "sans --norc");

    let (affiche, _, _) = session(&["--norc", "--no-config", "-l"], Some(""));
    assert_eq!(affiche, "PROFIL\npropre\n", "sans --noprofile");
    let (affiche, _, _) = session(&["--norc", "--noprofile", "--no-config", "-l"], Some(""));
    assert_eq!(affiche, "propre\n", "avec --noprofile");

    let (_, erreurs, _) = session(&["--norc", "--noprofile"], Some(""));
    assert!(
        erreurs.contains("config.toml"),
        "sans --no-config : {erreurs}"
    );

    let (_, _, crees) = session(&OPTIONS_D_AVASH, None);
    assert_eq!(crees, [".brush_history"], "sans HISTFILE vide");
}
