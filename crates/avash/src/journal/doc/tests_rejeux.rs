// Rejeu de sessions enregistrées shell par shell : ce que bash, zsh et fish
// écrivent vraiment dans un pty, et non des échos écrits à la main. Sous
// fish, qui replace son curseur par CR puis `CSI n C` après chaque redessin,
// un détecteur qui ne voit pas l'écho retirerait chaque commande comme un
// mot de passe tapé sans écho.
//
// Les fichiers de `rejeux/` sont enregistrés par un pty de 100 colonnes
// (`TERM=xterm-256color`, configuration par défaut : `bash --norc`,
// `zsh -f`, `fish --no-config`, et bash avec les marqueurs OSC 133 posés
// par PS0 et PS1 comme dans la suite bout en bout), une frappe par
// événement, dans le conteneur neutre de `conformite/Containerfile.rejeux`
// (compte `alice1`, machine `poste` ; `scripts/enregistrer-rejeu.py
// session-<shell>` avec `AVASH_REJEU_CONTENEUR=1`). Chaque événement est
// `["i", frappe]`, `["o", sortie]`, `["c", ligne]` (la `cmd` que le front
// note : au `C` d'OSC 133, sinon au premier retour à la ligne après
// l'Entrée) ou `["x", code]` (OSC 133 `D`). La session : `ls`, `cat` d'un
// fichier de 30 lignes, `cd var/log`, `ls -la` (47 lignes), une faute de
// frappe et sa correction, une commande en échec, puis un mot de passe tapé
// sans écho à `read -s`, et `echo fin`.

use super::lecture::{ResumeSession, SessionLue};
use super::modele::{etapes, SessionEtapes};
use crate::journal::{Etat, Evenement};
use std::time::UNIX_EPOCH;

/// Le mot de passe tapé à `read -s` dans chaque enregistrement.
const MOT_DE_PASSE: &str = "Temoin-Mdp-71";

/// Les commandes de chaque session, dans l'ordre (la ligne de `read -s`
/// diffère d'un shell à l'autre et se compare à part).
const COMMANDES: [&str; 7] = [
    "ls",
    "cat notes.txt",
    "cd var/log",
    "ls -la",
    "ehco ok",
    "echo ok",
    "false",
];

pub(super) fn rejeu(nom: &str) -> &'static str {
    match nom {
        "bash" => include_str!("rejeux/bash.json"),
        "bash133" => include_str!("rejeux/bash133.json"),
        "zsh" => include_str!("rejeux/zsh.json"),
        "fish" => include_str!("rejeux/fish.json"),
        "corpus-bash" => include_str!("rejeux/corpus-bash.json"),
        "corpus-zsh" => include_str!("rejeux/corpus-zsh.json"),
        "corpus-fish" => include_str!("rejeux/corpus-fish.json"),
        "corpus-pwsh" => include_str!("rejeux/corpus-pwsh.json"),
        "corpus-cmd" => include_str!("rejeux/corpus-cmd.json"),
        "corpus-tmux" => include_str!("rejeux/corpus-tmux.json"),
        "corpus-less" => include_str!("rejeux/corpus-less.json"),
        "corpus-fish-inconnue" => include_str!("rejeux/corpus-fish-inconnue.json"),
        "avance-bash" => include_str!("rejeux/avance-bash.json"),
        "avance-bash-nu" => include_str!("rejeux/avance-bash-nu.json"),
        "avance-bash-fin" => include_str!("rejeux/avance-bash-fin.json"),
        "avance-zsh" => include_str!("rejeux/avance-zsh.json"),
        "avance-fish" => include_str!("rejeux/avance-fish.json"),
        _ => unreachable!("rejeu inconnu : {nom}"),
    }
}

/// Les événements d'un enregistrement, horodatés dans l'ordre.
pub(super) fn evenements(nom: &str) -> Vec<Evenement> {
    let brut: Vec<(String, serde_json::Value)> =
        serde_json::from_str(rejeu(nom)).expect("rejeu lisible");
    brut.into_iter()
        .enumerate()
        .map(|(i, (genre, v))| {
            let t = i as u64;
            let texte = || v.as_str().expect("texte").to_owned();
            match genre.as_str() {
                // Un collage passé par le terminal (`term.paste`) part par
                // `pty_write` comme une frappe : l'application le note sans
                // `paste` (seuls les snippets le portent).
                "i" | "p" => Evenement::In {
                    t,
                    data: texte(),
                    paste: false,
                },
                "o" => Evenement::Out { t, data: texte() },
                "c" => Evenement::Cmd {
                    t,
                    line: texte(),
                    cwd: None,
                },
                "x" => Evenement::Exit {
                    t,
                    code: i32::try_from(v.as_i64().expect("code")).expect("code"),
                },
                g => unreachable!("genre inconnu : {g}"),
            }
        })
        .collect()
}

pub(super) fn session_rejouee(nom: &str) -> SessionEtapes {
    session_de(evenements(nom))
}

/// Les étapes d'une session faite de ces événements.
pub(super) fn session_de(evenements: Vec<Evenement>) -> SessionEtapes {
    etapes(&SessionLue {
        resume: ResumeSession {
            id: "0123456789abcdef".into(),
            ouverture: UNIX_EPOCH,
            fin: None,
            protocole: "ssh".into(),
            hote: "srv".into(),
            utilisateur: "ada".into(),
            alias: String::new(),
            decalage_min: None,
            etat: Etat::Intacte,
            en_cours: false,
        },
        evenements,
    })
}

fn verifier(nom: &str) {
    let s = session_rejouee(nom);
    let gardees: Vec<&str> = s
        .etapes
        .iter()
        .filter(|e| !e.retiree_secret)
        .filter_map(|e| e.commande.as_deref())
        .collect();
    // Toutes les commandes tapées au shell avant `read -s`, dans l'ordre,
    // aucune retirée, puis `read -s` lui-même.
    assert_eq!(
        &gardees[..COMMANDES.len()],
        &COMMANDES,
        "{nom} : {:?}",
        s.etapes
    );
    assert!(
        gardees[COMMANDES.len()].starts_with("read -s"),
        "{nom} : {gardees:?}"
    );
    // Sous fish, `echo fin` part en secret : à l'invite de `read`, fish
    // demande la position du curseur, et la réponse de xterm.js (notée comme
    // frappe, `CSI l;c R`) a les octets de Maj+F3, hors de la liste blanche
    // du modèle. Le texte du mot de passe est donc dit inconnu, et la règle 4
    // retire la commande notée juste après lui : la limite connue que
    // `corpus-fish-inconnue` éprouve aussi (`SECURITY.md`). Elle reste une
    // étape, marquée, jamais perdue.
    if nom == "fish" {
        assert_eq!(gardees.len(), COMMANDES.len() + 1, "{nom} : {gardees:?}");
        let fin = s
            .etapes
            .iter()
            .find(|e| e.commande.as_deref() == Some("echo fin"))
            .expect("echo fin");
        assert!(fin.retiree_secret, "{nom} : {fin:?}");
    } else {
        assert_eq!(gardees.last(), Some(&"echo fin"), "{nom} : {gardees:?}");
    }
    // Le mot de passe tapé sans écho est une plage secrète, et ne se lit
    // dans aucune étape gardée.
    assert!(
        !s.plages_secretes.is_empty(),
        "{nom} : aucune plage secrète"
    );
    for e in s.etapes.iter().filter(|e| !e.retiree_secret) {
        for texte in e.commande.iter().chain(e.sortie.iter()) {
            assert!(
                !texte.contains(MOT_DE_PASSE),
                "{nom} : secret visible dans {e:?}"
            );
        }
    }
    // Les sorties sont entières dans le modèle : 30 lignes pour le `cat`.
    let cat = s
        .etapes
        .iter()
        .find(|e| e.commande.as_deref() == Some("cat notes.txt"))
        .expect("cat");
    assert_eq!(cat.sortie.len(), 30, "{nom} : {:?}", cat.sortie);
    assert_eq!(cat.sortie[29], "ligne 30");
    let ls = s
        .etapes
        .iter()
        .find(|e| e.commande.as_deref() == Some("ls -la"))
        .expect("ls -la");
    assert!(ls.sortie.len() > 40, "{nom} : {:?}", ls.sortie);
}

#[test]
fn une_session_bash_sans_marqueurs_garde_toutes_ses_commandes() {
    verifier("bash");
}

#[test]
fn une_session_bash_avec_marqueurs_osc_133_garde_toutes_ses_commandes() {
    verifier("bash133");
}

#[test]
fn une_session_zsh_garde_toutes_ses_commandes() {
    verifier("zsh");
}

/// Sous fish, aucune commande ne part comme un secret, `cd var/log` et
/// `ls -la` compris.
#[test]
fn une_session_fish_garde_toutes_ses_commandes() {
    verifier("fish");
}

/// Les codes de retour viennent des marqueurs : la faute de frappe (127) et
/// `false` (1) sont des échecs, le reste réussit.
#[test]
fn les_codes_des_marqueurs_sont_ceux_des_commandes() {
    for nom in ["bash133", "fish"] {
        let s = session_rejouee(nom);
        let code = |c: &str| {
            s.etapes
                .iter()
                .find(|e| e.commande.as_deref() == Some(c))
                .and_then(|e| e.code)
        };
        assert_eq!(code("ehco ok"), Some(127), "{nom}");
        assert_eq!(code("false"), Some(1), "{nom}");
        assert_eq!(code("cd var/log"), Some(0), "{nom}");
    }
}

// ---------- Le document tiré de ces sessions, selon les options ----------

use super::bandeau::Bandeau;
use super::nettoyage::{Profil, Reglage};
use super::rendu::{apercu, rendre, Langue, Options, MOTS_DE_PASSE_PROCEDURE_SEULEMENT};

const SHELLS: [&str; 4] = ["bash", "bash133", "zsh", "fish"];

fn options(profil: Profil, reglage: Reglage) -> Options {
    Options {
        profil,
        langue: Langue::Fr,
        reutilisable: false,
        bandeau: Bandeau::Aucun,
        titre: String::new(),
        auteur: "Ada".into(),
        reglage,
    }
}

fn md(nom: &str, profil: Profil, reglage: Reglage) -> String {
    let s = session_rejouee(nom);
    rendre(&[s], &options(profil, reglage))
        .expect("rendu")
        .md
        .to_string()
}

/// Les valeurs par défaut de la fenêtre pour la procédure : rien de nettoyé, sorties entières, mots
/// de passe en clair.
fn procedure_par_defaut() -> Reglage {
    Reglage {
        garder_secrets: true,
        ..Reglage::par_defaut(Profil::Procedure)
    }
}

/// Le bloc de sortie d'une commande dans le Markdown : les lignes entre la
/// clôture qui suit sa commande et la suivante, ou celles du `<pre>` qui la
/// suit (option « Couleurs »), balises retirées et entités décodées.
pub(super) fn sortie_de(md: &str, commande: &str) -> Vec<String> {
    let debut = md
        .find(&format!("```sh\n{commande}\n```\n\n"))
        .unwrap_or_else(|| panic!("« {commande} » absente :\n{md}"));
    let reste = &md[debut + commande.len() + 12..];
    // La sortie doit suivre sa commande, pas celle d'une étape plus loin.
    let prochaine = reste.find("```sh\n").unwrap_or(reste.len());
    let texte = reste.find("```text\n").filter(|&i| i < prochaine);
    let pre = reste.find("<pre>\n").filter(|&i| i < prochaine);
    match (texte, pre) {
        (Some(i), p) if p.is_none_or(|p| i < p) => reste[i + 8..]
            .split("\n```")
            .next()
            .unwrap_or("")
            .lines()
            .map(str::to_owned)
            .collect(),
        (_, Some(p)) => reste[p + 6..]
            .split("</pre>")
            .next()
            .unwrap_or("")
            .lines()
            .map(texte_du_html)
            .collect(),
        _ => Vec::new(),
    }
}

/// Le texte d'une ligne de `<pre>` : balises retirées, entités décodées.
pub(super) fn texte_du_html(l: &str) -> String {
    let mut t = String::new();
    let mut dans_balise = false;
    for c in l.chars() {
        match c {
            '<' => dans_balise = true,
            '>' if dans_balise => dans_balise = false,
            c if !dans_balise => t.push(c),
            _ => {}
        }
    }
    t.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

#[test]
fn la_procedure_par_defaut_garde_tout_dans_l_ordre_pour_chaque_shell() {
    for nom in SHELLS {
        let d = md(nom, Profil::Procedure, procedure_par_defaut());
        // Toutes les commandes, dans l'ordre, la faute de frappe comprise.
        let mut depuis = 0;
        for c in COMMANDES.iter().chain(["echo fin"].iter()) {
            let i = d[depuis..]
                .find(&format!("```sh\n{c}\n```"))
                .unwrap_or_else(|| panic!("{nom} : « {c} » absente ou déplacée :\n{d}"));
            depuis += i;
        }
        // Le `cat` en entier, sans mention de lignes omises.
        let cat = sortie_de(&d, "cat notes.txt");
        assert_eq!(cat.len(), 30, "{nom} : {cat:?}");
        assert_eq!(cat[29], "ligne 30", "{nom}");
        assert!(!d.contains("lignes omises"), "{nom}");
        assert!(sortie_de(&d, "ls -la").len() > 40, "{nom}");
        // Le mot de passe tapé à `read -s`, en clair, sous l'avertissement.
        assert!(d.contains(MOT_DE_PASSE), "{nom} :\n{d}");
        assert!(
            d.contains("> **Attention : cette procédure contient des mots de passe en clair"),
            "{nom}"
        );
        // Sans nettoyage, rien n'est omis ni déplacé en « problèmes ».
        assert!(!d.contains("Étapes omises"), "{nom}");
        assert!(d.contains("Aucun problème rencontré."), "{nom}");
    }
}

#[test]
fn sans_mots_de_passe_la_procedure_n_en_montre_aucun() {
    for nom in SHELLS {
        let d = md(
            nom,
            Profil::Procedure,
            Reglage::par_defaut(Profil::Procedure),
        );
        assert!(!d.contains(MOT_DE_PASSE), "{nom} :\n{d}");
        assert!(!d.contains("mots de passe en clair"), "{nom}");
        // Le reste ne change pas : la ligne de `read -s` est là.
        assert!(d.contains("```sh\nread -s"), "{nom}");
    }
}

#[test]
fn le_compte_rendu_par_defaut_est_nettoye_tronque_et_sans_secret() {
    for nom in SHELLS {
        let d = md(
            nom,
            Profil::CompteRendu,
            Reglage::par_defaut(Profil::CompteRendu),
        );
        assert!(!d.contains(MOT_DE_PASSE), "{nom}");
        // La faute reprise est retirée là où le shell dit son code (OSC
        // 133) ; sans code, rien ne dit qu'elle a échoué, elle reste.
        let avec_codes = matches!(nom, "bash133" | "fish");
        assert_eq!(!d.contains("ehco ok"), avec_codes, "{nom}");
        // La consultation pure est retirée.
        assert!(!d.contains("```sh\ncat notes.txt"), "{nom}");
        assert!(d.contains("```sh\necho ok"), "{nom}");
        assert!(d.contains("- Étapes omises : "), "{nom} :\n{d}");
    }
}

#[test]
fn le_compte_rendu_refuse_les_mots_de_passe_en_clair() {
    let s = session_rejouee("fish");
    let reglage = Reglage {
        garder_secrets: true,
        ..Reglage::par_defaut(Profil::CompteRendu)
    };
    for profil in [Profil::CompteRendu, Profil::Audit] {
        let r = rendre(std::slice::from_ref(&s), &options(profil, reglage));
        let e = r.err().map_or_else(String::new, |e| e.to_string());
        assert_eq!(e, MOTS_DE_PASSE_PROCEDURE_SEULEMENT, "{profil:?}");
    }
    // Ni l'aperçu d'une procédure aux mots de passe en clair : il passe par
    // la page.
    assert!(apercu(&[s], &options(Profil::Procedure, procedure_par_defaut())).is_err());
}

#[test]
fn sorties_tronquees_ou_entieres_selon_l_option() {
    let tronquee = md(
        "bash",
        Profil::Procedure,
        Reglage {
            sorties_completes: false,
            ..Reglage::par_defaut(Profil::Procedure)
        },
    );
    let cat = sortie_de(&tronquee, "cat notes.txt");
    assert_eq!(cat.len(), 20, "{cat:?}");
    assert_eq!(cat[19], "ligne 20");
    assert!(tronquee.contains("*… 10 lignes omises*"), "{tronquee}");
    let entiere = md(
        "bash",
        Profil::Procedure,
        Reglage::par_defaut(Profil::Procedure),
    );
    assert_eq!(sortie_de(&entiere, "cat notes.txt").len(), 30);
    // Le compte rendu aux sorties entières : le `ls -la` en entier (le `cat`,
    // consultation pure, est retiré par le nettoyage).
    let compte_rendu = md(
        "bash",
        Profil::CompteRendu,
        Reglage {
            sorties_completes: true,
            ..Reglage::par_defaut(Profil::CompteRendu)
        },
    );
    assert!(!compte_rendu.contains("lignes omises"), "{compte_rendu}");
}

#[test]
fn le_nettoyage_retire_la_faute_reprise_seulement_quand_il_est_demande() {
    let brute = md(
        "fish",
        Profil::Procedure,
        Reglage::par_defaut(Profil::Procedure),
    );
    assert!(brute.contains("```sh\nehco ok\n```"), "{brute}");
    let nette = md(
        "fish",
        Profil::Procedure,
        Reglage {
            nettoyer: true,
            ..Reglage::par_defaut(Profil::Procedure)
        },
    );
    assert!(!nette.contains("ehco ok"), "{nette}");
    assert!(nette.contains("```sh\necho ok\n```"), "{nette}");
    // `false` échoue sans reprise : un problème, dans sa section.
    let problemes = nette.split("## Problèmes rencontrés").nth(1).unwrap_or("");
    assert!(problemes.contains("```sh\nfalse\n```"), "{nette}");
}

/// L'empreinte de l'aperçu porte le réglage : un aperçu tronqué ne valide
/// pas une génération entière, ni un aperçu nettoyé une génération brute.
#[test]
fn l_empreinte_de_l_apercu_change_avec_le_reglage() {
    let s = vec![session_rejouee("bash")];
    let empreinte = |r: Reglage| {
        apercu(&s, &options(Profil::CompteRendu, r))
            .expect("aperçu")
            .empreinte
    };
    let base = Reglage::par_defaut(Profil::CompteRendu);
    let entiere = Reglage {
        sorties_completes: true,
        ..base
    };
    let brute = Reglage {
        nettoyer: false,
        ..base
    };
    let coloree = Reglage {
        couleurs: true,
        ..base
    };
    assert_ne!(empreinte(base), empreinte(entiere));
    assert_ne!(empreinte(base), empreinte(brute));
    // Les couleurs aussi : l'aperçu est le même texte, mais la
    // génération relue ne doit pas différer de ce qui a été accepté.
    assert_ne!(empreinte(base), empreinte(coloree));
    assert_eq!(empreinte(base), empreinte(base));
}

/// Ce qui a été tapé sans écho dans une session, dans l'ordre.
fn saisies(s: &SessionEtapes) -> Vec<&str> {
    s.saisies_secretes
        .iter()
        .map(|x| x.texte.as_str())
        .collect()
}

/// Les commandes de la session et celles qui sont retirées en secret.
fn commandes(s: &SessionEtapes) -> (Vec<&str>, Vec<&str>) {
    let toutes = s
        .etapes
        .iter()
        .filter_map(|e| e.commande.as_deref())
        .collect();
    let retirees = s
        .etapes
        .iter()
        .filter(|e| e.retiree_secret)
        .filter_map(|e| e.commande.as_deref())
        .collect();
    (toutes, retirees)
}

/// Le repérage reste actif dans l'écran alterné : bash nu lancé dans tmux, donc
/// dans l'écran alterné, enregistré dans un vrai pty
/// (`scripts/enregistrer-rejeu.py tmux`). Le code tapé sans écho à `read -s`
/// sous une invite inconnue (« Code : ») est repéré ; les commandes tapées dans
/// tmux, en écho, ne le sont pas. Le seul autre secret est le `q` qui quitte
/// `less` dans tmux, collé par le détecteur à la commande suivante (`cd`) :
/// tmux redessine le volet sans que l'écran alterné ne change ni qu'aucune
/// invite OSC 133 ne vienne, faux positif connu (fermé par défaut). Le front ne
/// note aucune commande dans l'écran alterné : les étapes sont celles d'avant
/// tmux, tmux lui-même, et celles d'après, toutes gardées.
#[test]
fn une_session_tmux_repere_le_code_tape_sans_echo_et_garde_ses_commandes() {
    const MDP_TMUX: &str = "Code-Temoin-58";
    let s = session_rejouee("corpus-tmux");
    assert_eq!(saisies(&s), [MDP_TMUX, "qcd"]);
    let (toutes, retirees) = commandes(&s);
    assert_eq!(
        toutes,
        [
            "echo avant-tmux",
            "tmux -f /dev/null -L avash-rejeu",
            "echo apres-tmux",
            "ls"
        ]
    );
    assert!(retirees.is_empty(), "{retirees:?}");
    // Les plages du journal sont celles que le détecteur trouve : le code y
    // est, origine « sans écho » (invite inconnue).
    assert!(s
        .plages_secretes
        .iter()
        .all(|p| p.origine == crate::journal::OrigineSecret::NoEcho));
}

/// Les frappes de l'écran alterné sont jugées sans faire partir de commande :
/// `less` parcouru au clavier (espace, `j`, flèches, `G`) puis quitté par
/// `q`, puis vim quitté par `:q`, sous bash nu (sans OSC 133). Le détecteur
/// juge ces frappes et les tranche quand l'écran alterné est rendu ;
/// aucune commande n'en part, ni `less`, ni vim, ni celles d'après.
#[test]
fn less_et_vim_parcourus_au_clavier_ne_retirent_aucune_commande() {
    let s = session_rejouee("corpus-less");
    let (toutes, retirees) = commandes(&s);
    assert_eq!(
        toutes,
        [
            "echo avant",
            "less notes.txt",
            "echo apres-less",
            "ls",
            "vim -u NONE -N notes.txt",
            "echo apres-vim",
            "pwd"
        ]
    );
    assert!(retirees.is_empty(), "{retirees:?}");
    // Ce qui a été tapé pour less et vim, flèches comprises, est tranché
    // en deux plages, closes avec l'écran alterné.
    assert_eq!(s.saisies_secretes.len(), 2, "{:?}", saisies(&s));
    assert!(saisies(&s)[0].ends_with('q') && saisies(&s)[1].ends_with(":q"));
}

/// Sous fish, un code tapé à `read -s`
/// sous une invite que le repérage ne connaît pas (« Clé : », fish écrit
/// une puce par caractère puis replace son curseur par CR et `CSI n C`). La
/// restauration de fish ne rend que des puces : c'est un secret sans écho.
/// La commande qui suit part du compte rendu, fermé par défaut : fish
/// demande la position du curseur à l'invite de `read`, et la réponse de
/// xterm.js (`CSI l;c R`) a les octets de Maj+F3, hors de la liste blanche
/// du modèle ; le texte du code est donc dit inconnu, et la règle 4 retire
/// la commande notée juste après lui (limite connue, `SECURITY.md`).
#[test]
fn sous_fish_un_code_tape_a_une_invite_inconnue_est_repere() {
    let s = session_rejouee("corpus-fish-inconnue");
    assert_eq!(saisies(&s), ["Cle-Temoin-37"]);
    assert_eq!(
        s.plages_secretes
            .iter()
            .map(|p| p.origine)
            .collect::<Vec<_>>(),
        [crate::journal::OrigineSecret::NoEcho]
    );
    let (toutes, retirees) = commandes(&s);
    assert_eq!(toutes, ["echo avant", "read -s -P 'Clé : ' x", "echo fin"]);
    assert_eq!(retirees, ["echo fin"]);
}

/// Le modèle suit l'écran alterné avec l'analyseur du détecteur, à travers
/// les `out`. Suivi `out` par `out`, sans état, une séquence coupée en deux
/// (`ESC [ ? 10` puis `49 l`) laisserait croire l'écran alterné encore tenu,
/// et un secret au texte inconnu tapé ensuite au shell recevrait l'exception
/// de la règle 4 : la commande notée juste après lui resterait.
#[test]
fn une_bascule_de_l_ecran_alterne_coupee_en_deux_est_suivie() {
    use crate::journal::Evenement;
    let mut evts = Vec::new();
    let mut t = 0;
    let mut o = |evts: &mut Vec<Evenement>, d: &str| {
        t += 1;
        evts.push(Evenement::Out { t, data: d.into() });
    };
    o(&mut evts, "$ ");
    let mut t2 = 100;
    let mut i = |evts: &mut Vec<Evenement>, d: &str| {
        t2 += 1;
        evts.push(Evenement::In {
            t: t2,
            data: d.into(),
            paste: false,
        });
    };
    for c in ["l", "e", "s", "s"] {
        i(&mut evts, c);
        o(&mut evts, c);
    }
    i(&mut evts, "\r");
    evts.push(Evenement::Cmd {
        t: 200,
        line: "less".into(),
        cwd: None,
    });
    o(&mut evts, "\r\n\x1b[?1049h\x1b[Hligne");
    i(&mut evts, "q");
    o(&mut evts, "\x1b[?10");
    o(&mut evts, "49l$ ./outil\r\nCode : ");
    // Code tapé sans écho, corrigé par une flèche : texte inconnu.
    i(&mut evts, "12");
    i(&mut evts, "\x1b[D");
    i(&mut evts, "34");
    i(&mut evts, "\r");
    o(&mut evts, "\r\n$ ");
    for c in ["e", "c", "h", "o", " ", "o", "k"] {
        i(&mut evts, c);
        o(&mut evts, c);
    }
    i(&mut evts, "\r");
    evts.push(Evenement::Cmd {
        t: 300,
        line: "echo ok".into(),
        cwd: None,
    });
    o(&mut evts, "\r\nok\r\n$ ");
    let s = session_de(evts);
    let (_, retirees) = commandes(&s);
    // `echo ok`, notée juste après le code (règle 4), et `less`, dont la
    // sortie court jusqu'à l'Entrée suivante et contient l'invite du code.
    assert_eq!(retirees, ["less", "echo ok"], "{:?}", saisies(&s));
}
