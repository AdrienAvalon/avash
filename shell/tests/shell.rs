//! Le binaire tel qu'il est livré, lancé sur de vrais scripts.
//!
//! Chaque essai part d'un dossier vide et n'emploie que des chemins relatifs à
//! barres obliques : ils valent sous Linux, macOS et Windows. Les sorties sont
//! comparées barres obliques rétablies, Windows rendant ses chemins à sa façon.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

const SHELL: &str = env!("CARGO_BIN_EXE_avash-shell");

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

/// Lance le shell sur un script, sans aucun fichier de démarrage du poste.
fn lancer(dossier: &Dossier, script: &str) -> Output {
    Command::new(SHELL)
        .args(["--norc", "--noprofile", "--no-config", "-c", script])
        .current_dir(dossier.chemin())
        .output()
        .unwrap()
}

/// La sortie standard, fins de ligne et séparateurs de chemin unifiés.
fn texte(sortie: &Output) -> String {
    String::from_utf8_lossy(&sortie.stdout)
        .replace("\r\n", "\n")
        .replace('\\', "/")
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
    let script = r#"/bin/sh -c 'echo depuis le poste'"#;
    assert_eq!(sortie_de(script).trim_end(), "depuis le poste");
}

#[test]
fn un_script_recoit_ses_arguments_et_rend_son_code() {
    let dossier = Dossier::nouveau();
    std::fs::write(
        dossier.chemin().join("s.sh"),
        "echo \"$# arguments : $1 et $2\"\nexit 7\n",
    )
    .unwrap();
    let sortie = Command::new(SHELL)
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
    let sortie = Command::new(SHELL)
        .args(["--invoke-bundled", "absente"])
        .output()
        .unwrap();
    assert!(!sortie.status.success());
    assert!(String::from_utf8_lossy(&sortie.stderr).contains("unknown bundled command"));
}

/// Un shell interactif lancé avec le `.bashrc` donné comme seul fichier de
/// démarrage possible.
fn interactif(dossier: &Dossier, options: &[&str]) -> String {
    std::fs::write(dossier.chemin().join(".bashrc"), "echo FICHIER_DU_POSTE\n").unwrap();
    let sortie = Command::new(SHELL)
        .args(options)
        .args(["--noprofile", "--no-config", "-i", "-c", "echo propre"])
        .env("HOME", dossier.chemin())
        .env("USERPROFILE", dossier.chemin())
        .current_dir(dossier.chemin())
        .output()
        .unwrap();
    texte(&sortie)
}

#[test]
fn norc_ecarte_le_fichier_de_demarrage_du_poste() {
    // Sous Windows, `~/.bashrc` est celui de Git Bash, écrit pour un autre
    // shell : Avash lance le sien avec `--norc`. L'essai tient à ce que, sans
    // l'option, ce fichier soit bien lu.
    let dossier = Dossier::nouveau();
    assert_eq!(interactif(&dossier, &[]), "FICHIER_DU_POSTE\npropre\n");
    assert_eq!(interactif(&dossier, &["--norc"]), "propre\n");
}
