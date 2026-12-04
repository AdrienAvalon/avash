// Corpus des commandes de base (correctif de la 0.18.1, demandé par le
// mainteneur le 30 novembre 2026) : chaque commande d'usage courant, tapée
// dans un vrai shell, doit se retrouver dans la procédure avec sa ligne, son
// code de retour et sa sortie entière.
//
// Les sessions de `rejeux/corpus-*.json` sont enregistrées dans un pty par
// `scripts/enregistrer-rejeu.py` (bash, zsh et fish, sans configuration,
// avec l'intégration OSC 133 de la suite bout en bout), puis rejouées dans
// le vrai capteur du front (`web/journal-rejeux.dom.test.ts`), qui y place
// les `cmd` et les codes qu'il note : ce que l'application aurait écrit au
// journal. Ce corpus a trouvé, avant d'être vert :
//
// - les commandes de plusieurs lignes (here-doc, suite par `\`, collage
//   encadré) notées ligne par ligne, et leur sortie perdue sous bash, qui
//   redessine son invite (`D` de PS1) avant d'exécuter un collage ;
// - une commande plus large que le terminal jamais notée sous zsh (son
//   repli efface `isWrapped` dans xterm.js), et prise pour un mot de passe
//   sous bash et fish (repli par CR, que le détecteur prenait pour un
//   effacement) ;
// - le `q` qui quitte `less` ou `top`, et le `:q` de vim, qui faisaient de
//   la commande suivante, puis de toutes les autres, des secrets ;
// - la sortie des applications plein écran rendue en vrac (désormais
//   résumée).

use super::couleurs::{Couleur, Style};
use super::mentions::{Mentions, Protection};
use super::nettoyage::{Profil, Reglage};
use super::rendu::{rendre, Langue, Options};
use super::tests_rejeux::{session_rejouee, sortie_de};

const SHELLS: [&str; 3] = ["bash", "zsh", "fish"];
/// Le mot de passe tapé à l'invite de `sudo` (doublure de l'enregistrement).
const MDP_SUDO: &str = "Sudo-Temoin-42";

/// Ce que la sortie d'une commande doit être.
enum Sortie {
    /// Exactement ces lignes.
    Exacte(&'static [&'static str]),
    /// Ces lignes en tête, puis `n` lignes en tout.
    Debut(&'static [&'static str], usize),
    /// Au moins ces lignes, n'importe où.
    Contient(&'static [&'static str]),
    /// Rien.
    Vide,
    /// Une application plein écran : rien de ce qu'elle dessine.
    PleinEcran,
}

struct Cas {
    commande: &'static str,
    code: i32,
    sortie: Sortie,
}

const fn cas(commande: &'static str, code: i32, sortie: Sortie) -> Cas {
    Cas {
        commande,
        code,
        sortie,
    }
}

const NOTES: [&str; 35] = [
    "ligne 1", "ligne 2", "ligne 3", "ligne 4", "ligne 5", "ligne 6", "ligne 7", "ligne 8",
    "ligne 9", "ligne 10", "ligne 11", "ligne 12", "ligne 13", "ligne 14", "ligne 15", "ligne 16",
    "ligne 17", "ligne 18", "ligne 19", "ligne 20", "ligne 21", "ligne 22", "ligne 23", "ligne 24",
    "ligne 25", "ligne 26", "ligne 27", "ligne 28", "ligne 29", "ligne 30", "ligne 31", "ligne 32",
    "ligne 33", "ligne 34", "ligne 35",
];

/// Les commandes du corpus, dans l'ordre où elles ont été tapées : une
/// table, longue d'autant de commandes.
#[allow(clippy::too_many_lines)]
fn corpus(shell: &str) -> Vec<Cas> {
    use Sortie::{Contient, Debut, Exacte, PleinEcran, Vide};
    let fish = shell == "fish";
    let mut v =
        vec![
        cas("pwd", 0, Exacte(&["/tmp/avash-corpus"])),
        cas("ls", 0, Contient(&[])),
        cas("ls -la", 0, Contient(&[])),
        cas("cd projet", 0, Vide),
        cas("cd src", 0, Vide),
        cas("cd ..", 0, Vide),
        cas("cd /tmp/avash-corpus/projet/src", 0, Vide),
        // bash et zsh disent où `cd -` mène, fish non.
        cas(
            "cd -",
            0,
            match shell {
                "bash" => Exacte(&["/tmp/avash-corpus/projet"]),
                "zsh" => Exacte(&["~/projet"]),
                _ => Vide,
            },
        ),
        cas("cd ~", 0, Vide),
        cas("cat court.txt", 0, Exacte(&["alpha", "beta", "gamma"])),
        cas("cat notes.txt", 0, Exacte(&NOTES)),
        cas("head -n 3 notes.txt", 0, Exacte(&["ligne 1", "ligne 2", "ligne 3"])),
        cas("tail -n 2 notes.txt", 0, Exacte(&["ligne 34", "ligne 35"])),
        cas("grep beta court.txt", 0, Exacte(&["beta"])),
        // Aucune ligne trouvée : code 1, sans sortie.
        cas("grep zeta court.txt", 1, Vide),
        cas(
            "find projet -name '*.rs'",
            0,
            Contient(&["projet/src/main.rs", "projet/src/lib.rs", "projet/src/util.rs"]),
        ),
        cas("wc -l notes.txt", 0, Exacte(&["35 notes.txt"])),
        cas("echo bonjour le monde", 0, Exacte(&["bonjour le monde"])),
        cas("printf '%s-%s\\n' un deux", 0, Exacte(&["un-deux"])),
        cas("mkdir essai", 0, Vide),
        cas("touch essai/vide.txt", 0, Vide),
        cas("cp court.txt essai/copie.txt", 0, Vide),
        cas("mv essai/copie.txt essai/deplace.txt", 0, Vide),
        cas("ls essai", 0, Exacte(&["deplace.txt  vide.txt"])),
        cas("rm essai/deplace.txt", 0, Vide),
        cas("chmod 600 essai/vide.txt", 0, Vide),
        cas("ls -l essai", 0, Debut(&["total 0"], 2)),
        cas(
            "ps aux",
            0,
            Debut(
                &["USER         PID %CPU %MEM    VSZ   RSS TTY      STAT START   TIME COMMAND"],
                3,
            ),
        ),
        cas(
            "df -h .",
            0,
            Debut(&["Filesystem      Size  Used Avail Use% Mounted on"], 2),
        ),
        cas("du -sh projet", 0, Exacte(&["12K     projet"])),
        cas("free -m", 0, Debut(&[], 3)),
        cas("uname -s", 0, Exacte(&["Linux"])),
        cas("whoami", 0, Exacte(&["alicia"])),
        cas("id -un", 0, Exacte(&["alicia"])),
        if fish {
            cas("set -x DEMO valeur-demo", 0, Vide)
        } else {
            cas("export DEMO=valeur-demo", 0, Vide)
        },
        cas("env | grep DEMO", 0, Exacte(&["DEMO=valeur-demo"])),
        cas("which ls", 0, Exacte(&["/usr/bin/ls"])),
        if fish {
            cas("type cd", 0, Debut(&["cd is a function with definition"], 50))
        } else {
            cas("type cd", 0, Exacte(&["cd is a shell builtin"]))
        },
        match shell {
            // bash liste tout ce qui a été tapé, l'intégration comprise.
            "bash" => cas("history", 0, Debut(&[], 40)),
            "zsh" => cas("history", 0, Debut(&[], 16)),
            _ => cas(
                "history | head -n 3",
                0,
                Exacte(&["type cd", "which ls", "env | grep DEMO"]),
            ),
        },
        cas("cat notes.txt | grep 'ligne 3' | wc -l", 0, Exacte(&["7"])),
        cas("echo premier > sortie.txt", 0, Vide),
        cas("echo second >> sortie.txt", 0, Vide),
        cas("cat sortie.txt", 0, Exacte(&["premier", "second"])),
        cas(
            "ls absent 2>&1",
            2,
            Exacte(&["ls: cannot access 'absent': No such file or directory"]),
        ),
        cas("true && echo et-reussi", 0, Exacte(&["et-reussi"])),
        cas("false || echo ou-repris", 0, Exacte(&["ou-repris"])),
        cas("echo un; echo deux", 0, Exacte(&["un", "deux"])),
        if fish {
            cas("fish -c 'cd projet; pwd'", 0, Exacte(&["/tmp/avash-corpus/projet"]))
        } else {
            cas("(cd projet && pwd)", 0, Exacte(&["/tmp/avash-corpus/projet"]))
        },
        // Le sous-shell n'a pas changé le répertoire.
        cas("pwd", 0, Exacte(&["/tmp/avash-corpus"])),
    ];
    // fish n'a pas de here-doc.
    if !fish {
        v.push(cas(
            "cat <<FIN\nligne du document\nFIN",
            0,
            Exacte(&["ligne du document"]),
        ));
    }
    v.extend([
        cas("echo debut \\\nsuite", 0, Exacte(&["debut suite"])),
        cas(
            "echo colle-un\necho colle-deux",
            0,
            Exacte(&["colle-un", "colle-deux"]),
        ),
        // Interrompue par Ctrl+C : 130, l'écho du ^C pour sortie.
        cas("sleep 30", 130, Exacte(&["^C"])),
        // Une commande sans sortie (la précédente, `echo jamais-lancee`, a été
        // abandonnée par Ctrl+C avant Entrée : pas d'étape).
        cas("touch essai/rien", 0, Vide),
        cas(
            "sudo echo ok-sudo",
            0,
            Exacte(&["[sudo] password for alicia:", "ok-sudo"]),
        ),
        cas(
            "ls --color=always projet",
            0,
            Exacte(if fish { &["src/"] } else { &["src"] }),
        ),
        cas("grep --color=always beta court.txt", 0, Exacte(&["beta"])),
        cas(
            "printf '\\033[1;31mrouge\\033[0m \\033[38;5;208morange\\033[0m \\033[38;2;10;200;30mvert\\033[0m\\n'",
            0,
            Exacte(&["rouge orange vert"]),
        ),
        cas("less notes.txt", 0, PleinEcran),
        cas("vim -u NONE -N notes.txt", 0, PleinEcran),
        cas("top", 0, PleinEcran),
        cas("echo fin", 0, Exacte(&["fin"])),
    ]);
    v
}

fn verifier_sortie(shell: &str, c: &Cas, sortie: &[String], plein_ecran: bool) {
    let dire = || format!("{shell}, « {} » : {sortie:?}", c.commande);
    assert_eq!(
        plein_ecran,
        matches!(c.sortie, Sortie::PleinEcran),
        "{}",
        dire()
    );
    match &c.sortie {
        Sortie::Exacte(l) => assert_eq!(sortie, *l, "{}", dire()),
        Sortie::Debut(l, n) => {
            assert_eq!(sortie.len(), *n, "{}", dire());
            assert_eq!(&sortie[..l.len()], *l, "{}", dire());
        }
        Sortie::Contient(l) => {
            assert!(!sortie.is_empty(), "{}", dire());
            for x in *l {
                assert!(sortie.iter().any(|s| s == x), "{x} : {}", dire());
            }
        }
        Sortie::Vide | Sortie::PleinEcran => assert!(sortie.is_empty(), "{}", dire()),
    }
}

/// Le modèle : chaque commande, dans l'ordre, ni retirée ni fusionnée, avec
/// son code et sa sortie entière ; rien d'autre.
#[test]
fn le_modele_garde_chaque_commande_du_corpus_avec_son_code_et_sa_sortie() {
    for shell in SHELLS {
        let s = session_rejouee(&format!("corpus-{shell}"));
        let attendu = corpus(shell);
        let commandes: Vec<&str> = s
            .etapes
            .iter()
            .filter_map(|e| e.commande.as_deref())
            .collect();
        let voulues: Vec<&str> = attendu.iter().map(|c| c.commande).collect();
        assert_eq!(commandes, voulues, "{shell}");
        for (e, c) in s.etapes.iter().zip(&attendu) {
            assert!(
                !e.retiree_secret,
                "{shell}, « {} » retirée en secret",
                c.commande
            );
            assert_eq!(e.code, Some(c.code), "{shell}, « {} »", c.commande);
            verifier_sortie(shell, c, &e.sortie, e.plein_ecran);
        }
        // Les secrets : le mot de passe tapé à `sudo`, reconnu à son invite,
        // puis ce qui a été tapé sans écho pour les applications plein
        // écran, jugé depuis la décision de sécurité de la 0.18.1 (le
        // repérage reste actif dans l'écran alterné) : le `q` de `less`,
        // tranché quand l'écran alterné est rendu, le `:q` de vim, et le `q`
        // de `top` (écran normal), tranché à l'invite suivante. Fermé par
        // défaut, sans effet sur les étapes (vérifié ci-dessus).
        let saisies: Vec<&str> = s
            .saisies_secretes
            .iter()
            .map(|x| x.texte.as_str())
            .collect();
        assert_eq!(saisies, [MDP_SUDO, "q", ":q", "q"], "{shell} : {saisies:?}");
    }
}

fn options(profil: Profil, reglage: Reglage) -> Options {
    Options {
        profil,
        langue: Langue::Fr,
        reutilisable: false,
        mentions: Mentions {
            protection: Protection::Aucune,
            classification: None,
            special_france: false,
        },
        titre: String::new(),
        auteur: "Ada".into(),
        reglage,
    }
}

fn md(shell: &str, profil: Profil, reglage: Reglage) -> String {
    let s = session_rejouee(&format!("corpus-{shell}"));
    rendre(&[s], &options(profil, reglage))
        .expect("rendu")
        .md
        .to_string()
}

/// La procédure telle que la fenêtre la propose par défaut : rien de
/// nettoyé, sorties entières, couleurs, mots de passe en clair.
fn procedure_par_defaut() -> Reglage {
    Reglage {
        garder_secrets: true,
        ..Reglage::par_defaut(Profil::Procedure)
    }
}

/// La procédure par défaut : chaque commande à sa place, sa sortie entière,
/// son code d'échec dit, le résumé des applications plein écran.
#[test]
fn la_procedure_par_defaut_montre_tout_le_corpus() {
    for shell in SHELLS {
        let d = md(shell, Profil::Procedure, procedure_par_defaut());
        assert!(!d.contains('\x1b'), "{shell} : ESC dans le document");
        let mut depuis = 0;
        for c in corpus(shell) {
            let bloc = format!("```sh\n{}\n```\n\n", c.commande);
            let i = d[depuis..].find(&bloc).unwrap_or_else(|| {
                panic!("{shell} : « {} » absente ou déplacée :\n{d}", c.commande)
            });
            depuis += i;
            let apres = &d[depuis + bloc.len()..];
            let plein = apres
                .split("```sh\n")
                .next()
                .unwrap_or("")
                .contains("*Application plein écran : affichage non reproduit.*");
            verifier_sortie(shell, &c, &sortie_de(&d[depuis..], c.commande), plein);
            // Le code d'un échec est dit dans l'en-tête de l'étape.
            if c.code != 0 {
                let tete = &d[..depuis];
                let tete = &tete[tete.rfind("**Étape ").unwrap_or(0)..];
                assert!(
                    tete.contains(&format!("code de retour {}", c.code)),
                    "{shell}, « {} » : {tete}",
                    c.commande
                );
            }
        }
        // La ligne abandonnée par Ctrl+C n'est pas une étape.
        assert!(!d.contains("jamais-lancee"), "{shell}");
        // Le mot de passe de sudo, en clair, dans « Secrets saisis ».
        let secrets = d.split("## Secrets saisis").nth(1).unwrap_or("");
        assert!(secrets.contains(MDP_SUDO), "{shell} :\n{d}");
        assert_eq!(d.matches(MDP_SUDO).count(), 1, "{shell}");
        // Il n'est montré qu'à cet endroit : ni l'écho ni la sortie de sudo.
        assert!(
            sortie_de(&d, "sudo echo ok-sudo")
                .iter()
                .all(|l| !l.contains(MDP_SUDO)),
            "{shell}"
        );
    }
}

/// La doc client : la commande `sudo` reste, son mot de passe n'est nulle
/// part ; ni couleurs ni HTML par défaut.
#[test]
fn la_doc_client_garde_sudo_sans_son_mot_de_passe_ni_couleurs() {
    for shell in SHELLS {
        let d = md(shell, Profil::Client, Reglage::par_defaut(Profil::Client));
        assert!(!d.contains(MDP_SUDO), "{shell}");
        assert!(
            d.contains("```sh\nsudo echo ok-sudo\n```"),
            "{shell} :\n{d}"
        );
        assert!(!d.contains("<pre>") && !d.contains("<span"), "{shell}");
        // Aucune étape ne part en secret : le corpus n'en a qu'un, sur sa
        // propre ligne.
        assert!(
            !d.contains("parce qu'elles touchent un secret"),
            "{shell} :\n{d}"
        );
    }
}

/// Le style attendu d'un mot du `printf` coloré.
fn style(couleur: Couleur, gras: bool) -> Style {
    Style {
        couleur: Some(couleur),
        gras,
    }
}

/// Les couleurs : le modèle garde les styles SGR du `printf` (rouge gras,
/// 208 de la palette, couleur directe), la procédure les rend en `<pre>`.
#[test]
fn les_couleurs_du_corpus_passent_dans_la_procedure() {
    for shell in SHELLS {
        let s = session_rejouee(&format!("corpus-{shell}"));
        let e = s
            .etapes
            .iter()
            .find(|e| e.commande.as_deref().is_some_and(|c| c.contains("rouge")))
            .expect("printf");
        assert_eq!(e.couleurs.len(), 1, "{shell}");
        let st = &e.couleurs[0];
        assert_eq!(st[0], style(Couleur::Palette(1), true), "{shell}");
        assert_eq!(
            st[5],
            Style::default(),
            "{shell} : l'espace après la remise à zéro"
        );
        assert_eq!(st[6], style(Couleur::Palette(208), false), "{shell}");
        assert_eq!(
            st[13],
            style(Couleur::Directe(10, 200, 30), false),
            "{shell}"
        );
        let d = md(shell, Profil::Procedure, procedure_par_defaut());
        assert!(
            d.contains(
                "<pre>\n<span style=\"color:#cd0000;font-weight:bold\">rouge</span> \
                 <span style=\"color:#ff8700\">orange</span> \
                 <span style=\"color:#0ac81e\">vert</span>\n</pre>"
            ),
            "{shell} :\n{d}"
        );
        // Couleurs coupées : le bloc de code d'avant.
        let sans = md(
            shell,
            Profil::Procedure,
            Reglage {
                couleurs: false,
                ..procedure_par_defaut()
            },
        );
        assert!(!sans.contains("<pre>"), "{shell}");
        assert!(sans.contains("```text\nrouge orange vert\n```"), "{shell}");
    }
}

// ---------- Windows : PowerShell 5.1 et cmd.exe derrière ConPTY ----------
//
// Enregistrés par `ssh -tt` vers la VM Windows de test, dont OpenSSH Server
// lance le shell de connexion dans ConPTY : les octets que reçoit Avash d'un
// serveur Windows (repeints par positionnement, curseur caché à chaque
// écriture). Sans intégration OSC 133, aucun code de retour.

/// Le mot de passe tapé à `Read-Host -AsSecureString` et à `set /p`.
const MDP_WINDOWS: &str = "Saisie-Temoin-73";
/// Le code tapé sous PowerShell à une invite que le repérage ne connaît pas.
const MDP_INCONNU: &str = "Code-Inconnu-64";

fn corpus_windows(shell: &str) -> Vec<(&'static str, Sortie)> {
    use Sortie::{Contient, Exacte, Vide};
    if shell == "pwsh" {
        vec![
            // `echo` est `Write-Output` : un objet, une ligne, par argument.
            ("echo bonjour le monde", Exacte(&["bonjour", "le", "monde"])),
            (
                "Get-Location",
                Exacte(&["Path", "----", "C:\\Users\\Alicia01"]),
            ),
            ("cd C:\\Windows", Vide),
            ("Get-ChildItem -Name win.ini", Exacte(&["win.ini"])),
            ("Get-Content win.ini", Contient(&["[fonts]", "MAPI=1"])),
            ("cd ~", Vide),
            ("1..30", Exacte(&TRENTE)),
            (
                "Select-String -Path C:\\Windows\\win.ini -Pattern fonts",
                Exacte(&["C:\\Windows\\win.ini:2:[fonts]"]),
            ),
            (
                "ehco faute",
                Contient(&["    + FullyQualifiedErrorId : CommandNotFoundException"]),
            ),
            ("$env:DEMO = 'valeur-demo'", Vide),
            ("$env:DEMO", Exacte(&["valeur-demo"])),
            ("echo un; echo deux", Exacte(&["un", "deux"])),
            (
                "Get-ChildItem C:\\absent 2>&1 | Out-Null; $?",
                Exacte(&["False"]),
            ),
            (
                "$x = Read-Host -AsSecureString -Prompt Password",
                Exacte(&["Password: ****************"]),
            ),
            (
                "$y = Read-Host -AsSecureString -Prompt Code",
                Exacte(&["Code: ***************"]),
            ),
            ("echo fin", Exacte(&["fin"])),
        ]
    } else {
        vec![
            ("echo bonjour le monde", Exacte(&["bonjour le monde"])),
            ("cd", Exacte(&["C:\\Users\\Alicia01"])),
            ("cd C:\\Windows", Vide),
            ("dir /b win.ini", Exacte(&["win.ini"])),
            ("type win.ini", Contient(&["[fonts]", "MAPI=1"])),
            ("cd %USERPROFILE%", Vide),
            ("for /l %i in (1,1,30) do @echo %i", Exacte(&TRENTE)),
            (
                "ehco faute",
                Exacte(&[
                    "'ehco' is not recognized as an internal or external command,",
                    "operable program or batch file.",
                ]),
            ),
            ("set DEMO=valeur-demo", Vide),
            ("echo %DEMO%", Exacte(&["valeur-demo"])),
            ("echo un & echo deux", Exacte(&["un", "deux"])),
            ("dir C:\\absent", Contient(&["File Not Found"])),
            // L'invite de `set /p` : cmd.exe affiche ce qu'on tape, et le
            // front note la ligne du mot de passe comme une commande.
            ("set /p x=Password:", Vide),
            (MDP_WINDOWS, Vide),
            ("echo fin", Exacte(&["fin"])),
        ]
    }
}

const TRENTE: [&str; 30] = [
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17",
    "18", "19", "20", "21", "22", "23", "24", "25", "26", "27", "28", "29", "30",
];

/// Chaque commande notée par le capteur, dans l'ordre, avec sa sortie
/// entière : la procédure par défaut les montre toutes, le mot de passe
/// seulement dans « Secrets saisis ».
#[test]
fn les_sessions_windows_passent_entieres_dans_la_procedure() {
    for shell in ["pwsh", "cmd"] {
        let s = session_rejouee(&format!("corpus-{shell}"));
        let attendu = corpus_windows(shell);
        let commandes: Vec<&str> = s
            .etapes
            .iter()
            .filter_map(|e| e.commande.as_deref())
            .collect();
        let voulues: Vec<&str> = attendu.iter().map(|c| c.0).collect();
        assert_eq!(commandes, voulues, "{shell}");
        for (e, (c, sortie)) in s.etapes.iter().zip(&attendu) {
            assert_eq!(e.code, None, "{shell}, « {c} »");
            let cas = Cas {
                commande: c,
                code: 0,
                sortie: match sortie {
                    Sortie::Exacte(l) => Sortie::Exacte(l),
                    Sortie::Contient(l) => Sortie::Contient(l),
                    _ => Sortie::Vide,
                },
            };
            verifier_sortie(shell, &cas, &e.sortie, e.plein_ecran);
        }
        // Le mot de passe est une plage secrète (invite « Password: »), et la
        // ligne que cmd.exe en affiche part avec lui. Sous PowerShell, le
        // code tapé à une invite inconnue du repérage (« Code: », des
        // étoiles en écho) l'est aussi, par l'absence d'écho ; rien d'autre.
        let saisies: Vec<&str> = s
            .saisies_secretes
            .iter()
            .map(|x| x.texte.as_str())
            .collect();
        if shell == "pwsh" {
            assert_eq!(saisies, [MDP_WINDOWS, MDP_INCONNU], "{shell}");
        } else {
            assert_eq!(saisies, [MDP_WINDOWS], "{shell}");
        }
        if shell == "cmd" {
            let e = s
                .etapes
                .iter()
                .find(|e| e.commande.as_deref() == Some(MDP_WINDOWS))
                .expect("la ligne du mot de passe");
            assert!(e.retiree_secret, "{shell}");
        }
        let d = md(shell, Profil::Procedure, procedure_par_defaut());
        let mut depuis = 0;
        for (c, _) in &attendu {
            let i = d[depuis..]
                .find(&format!("```sh\n{c}\n```"))
                .unwrap_or_else(|| panic!("{shell} : « {c} » absente ou déplacée :\n{d}"));
            depuis += i;
        }
        let trente = if shell == "pwsh" {
            "1..30"
        } else {
            "for /l %i in (1,1,30) do @echo %i"
        };
        assert_eq!(sortie_de(&d, trente), TRENTE, "{shell}");
        assert!(
            d.split("## Secrets saisis")
                .nth(1)
                .unwrap_or("")
                .contains(MDP_WINDOWS),
            "{shell}"
        );
        let client = md(shell, Profil::Client, Reglage::par_defaut(Profil::Client));
        assert!(!client.contains(MDP_WINDOWS), "{shell} :\n{client}");
        assert!(!client.contains(MDP_INCONNU), "{shell} :\n{client}");
        assert!(!client.contains('\x1b'), "{shell}");
    }
}

/// Signalé à la relecture de la 0.18.1 : sous Windows, la doc client perdait
/// presque toutes les commandes PowerShell et cmd.exe. `ConPTY` pose chaque
/// invite par `CSI l;1 H` et `PSReadLine` repeint la ligne tapée par `CSI l;c
/// H` : le repérage excluait de l'écho tout texte dessiné après un
/// positionnement, et chaque commande passait pour un mot de passe tapé sans
/// écho. La doc client garde maintenant chaque commande tapée en écho, et
/// seulement la ligne que cmd.exe affiche du mot de passe part.
#[test]
fn la_doc_client_windows_garde_les_commandes_tapees_en_echo() {
    for shell in ["pwsh", "cmd"] {
        let s = session_rejouee(&format!("corpus-{shell}"));
        let retirees: Vec<&str> = s
            .etapes
            .iter()
            .filter(|e| e.retiree_secret)
            .filter_map(|e| e.commande.as_deref())
            .collect();
        let attendu: Vec<&str> = if shell == "cmd" {
            vec![MDP_WINDOWS]
        } else {
            vec![]
        };
        assert_eq!(retirees, attendu, "{shell}");
        // Par défaut, la doc client est nettoyée (les `cd` sans sortie
        // partent comme consultation pure) : aucune étape n'y manque pour un
        // secret, sauf la ligne du mot de passe sous cmd.exe.
        let defaut = md(shell, Profil::Client, Reglage::par_defaut(Profil::Client));
        let secrets = usize::from(shell == "cmd");
        assert!(
            (secrets == 0 && !defaut.contains("touchent un secret"))
                || defaut.contains("dont 1 parce qu'elles touchent un secret"),
            "{shell} :\n{defaut}"
        );
        let client = md(
            shell,
            Profil::Client,
            Reglage {
                nettoyer: false,
                ..Reglage::par_defaut(Profil::Client)
            },
        );
        for (c, _) in corpus_windows(shell) {
            if c == MDP_WINDOWS {
                continue;
            }
            assert!(
                client.contains(&format!("```sh\n{c}\n```")),
                "{shell} : « {c} » absente de la doc client :\n{client}"
            );
        }
    }
}

/// Suite bout en bout Windows (0.18.1) : PowerShell sous `ConPTY`, la commande
/// envoyée d'un bloc. Après l'Entrée, `ConPTY` repeint la ligne de la commande
/// (invite comprise) puis écrit sa sortie : la première ligne n'est pas la
/// sortie. Avec un marqueur `C`, rien n'est retiré (la sortie commence après
/// lui), ni une ligne qui ne finit pas par la commande.
#[test]
fn sans_marqueur_l_echo_repeint_de_la_commande_n_est_pas_sa_sortie() {
    use crate::journal::Evenement;
    let session = |sortie: &str| {
        let evenements = vec![
            Evenement::Out {
                t: 0,
                data: "PS C:\\> ".into(),
            },
            Evenement::In {
                t: 1,
                data: "echo maison".into(),
                paste: false,
            },
            Evenement::Out {
                t: 2,
                data: "echo maison".into(),
            },
            Evenement::In {
                t: 3,
                data: "\r".into(),
                paste: false,
            },
            Evenement::Out {
                t: 4,
                data: sortie.into(),
            },
            Evenement::Cmd {
                t: 5,
                line: "echo maison".into(),
                cwd: None,
            },
            Evenement::Out {
                t: 6,
                data: "PS C:\\> ".into(),
            },
        ];
        let s = super::tests_rejeux::session_de(evenements);
        s.etapes[0].sortie.clone()
    };
    assert_eq!(
        session("\x1b[?25l\x1b[5;1HPS C:\\> echo maison\r\nmaison\r\n\x1b[?25h"),
        ["maison"]
    );
    assert_eq!(session("\r\nmaison\r\n"), ["maison"]);
    assert_eq!(
        session("\r\n\x1b]133;C\x07echo maison\r\n"),
        ["echo maison"]
    );
}

/// Relecture adverse de la 0.18.1 (F7) : la doc client, sous chaque
/// combinaison des options de la fenêtre (nettoyer, sorties complètes,
/// couleurs, réutilisable), et la procédure sans « mots de passe en clair »,
/// ne montrent aucun des codes tapés dans les sessions enregistrées, quel
/// que soit le shell. La doc client refuse les mots de passe en clair.
#[test]
fn aucune_combinaison_d_options_ne_montre_un_mot_de_passe_hors_de_la_procedure_en_clair() {
    const SESSIONS: [(&str, &[&str]); 12] = [
        // Le mot de passe tapé à sudo, une commande tapée en avance derrière
        // lui (ticket #221).
        ("avance-bash", &[MDP_SUDO]),
        ("avance-bash-nu", &[MDP_SUDO]),
        ("avance-zsh", &[MDP_SUDO]),
        ("avance-fish", &[MDP_SUDO]),
        ("corpus-bash", &[MDP_SUDO]),
        ("corpus-zsh", &[MDP_SUDO]),
        ("corpus-fish", &[MDP_SUDO]),
        ("corpus-pwsh", &[MDP_WINDOWS, MDP_INCONNU]),
        ("corpus-cmd", &[MDP_WINDOWS]),
        ("corpus-tmux", &["Code-Temoin-58"]),
        ("corpus-fish-inconnue", &["Cle-Temoin-37"]),
        ("corpus-less", &[]),
    ];
    for (nom, secrets) in SESSIONS {
        let s = session_rejouee(nom);
        for profil in [Profil::Client, Profil::Procedure] {
            for bits in 0u8..16 {
                let reglage = Reglage {
                    nettoyer: bits & 1 != 0,
                    sorties_completes: bits & 2 != 0,
                    couleurs: bits & 4 != 0,
                    garder_secrets: false,
                };
                let mut o = options(profil, reglage);
                o.reutilisable = bits & 8 != 0;
                let d = rendre(std::slice::from_ref(&s), &o)
                    .expect("rendu")
                    .md
                    .to_string();
                for x in secrets {
                    assert!(!d.contains(x), "{nom}, {profil:?}, {bits:04b} : {x}");
                }
            }
        }
        let refus = rendre(
            std::slice::from_ref(&s),
            &options(
                Profil::Client,
                Reglage {
                    garder_secrets: true,
                    ..Reglage::par_defaut(Profil::Client)
                },
            ),
        );
        assert!(refus.is_err(), "{nom}");
    }
}
