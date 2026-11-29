// Rejeu de sessions enregistrées shell par shell (correctif de la 0.18.1).
//
// Le mainteneur a testé la 0.18.0 : `cd /var/log` puis `ls -la` manquaient à
// la procédure, sans mention d'étape omise. La cause : sous fish, le
// détecteur de secrets ne voyait jamais l'écho des commandes (fish replace
// son curseur par CR puis `CSI n C` après chaque redessin) et retirait
// chaque étape comme un mot de passe tapé sans écho. Les tests du modèle ne
// jouaient que des échos écrits à la main, jamais les octets d'un vrai
// shell : ceux-ci rejouent ce que bash, zsh et fish écrivent dans un pty.
//
// Les fichiers de `rejeux/` sont enregistrés par un pty de 100 colonnes
// (`TERM=xterm-256color`, configuration par défaut : `bash --norc`,
// `zsh -f`, `fish --no-config`, et bash avec les marqueurs OSC 133 posés
// par PS0 et PS1 comme dans la suite bout en bout), une frappe par
// événement, le nom d'utilisateur remplacé par `alicia` (même longueur : les colonnes de `CSI n C` restent justes). Chaque événement est
// `["i", frappe]`, `["o", sortie]`, `["c", ligne]` (la `cmd` que le front
// note : au `C` d'OSC 133, sinon au premier retour à la ligne après
// l'Entrée) ou `["x", code]` (OSC 133 `D`). La session : `ls`, `cat` d'un
// fichier de 30 lignes, `cd var/log`, `ls -la` (46 lignes), une faute de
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
                "i" => Evenement::In {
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
        evenements: evenements(nom),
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
    // Toutes les commandes tapées au shell, dans l'ordre, aucune retirée :
    // celles d'avant `read -s` et `echo fin` après.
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
    assert_eq!(gardees.last(), Some(&"echo fin"), "{nom} : {gardees:?}");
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

/// Le cas du mainteneur (0.18.0) : sous fish, chaque commande partait comme
/// un secret, `cd var/log` et `ls -la` compris.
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
