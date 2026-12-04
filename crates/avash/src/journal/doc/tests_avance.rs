// Commandes tapées en avance, pendant que la précédente tourne encore
// (ticket #221, trouvé le 3 décembre 2026 en stabilisant la suite bout en
// bout du journal).
//
// `sleep 3; echo termine` Entrée puis, pendant l'attente, `echo avance`
// Entrée : la procédure n'avait aucune étape `echo avance`, et rien ne le
// disait. Deux causes, l'une derrière l'autre :
//
// - le capteur du front jetait toute frappe partie entre les marqueurs `C` et
//   `D` (elle va au programme qui tourne) : la `cmd` n'était jamais notée
//   (`web/journal-capteur.ts`, corrigé, rejoué par
//   `web/journal-rejeux.dom.test.ts`) ;
// - une fois la `cmd` notée, le modèle bornait les sorties par les Entrées :
//   la fin de sortie de la commande en cours (`termine`) tombait dans la
//   fenêtre de la suivante et disparaissait, et la seconde de deux commandes
//   d'avance n'avait plus de sortie (`modele.rs`, `lancements.rs`).
//
// Les sessions de `rejeux/avance-*.json` sont enregistrées dans un pty par
// `scripts/enregistrer-rejeu.py <shell>-avance` (bash, zsh et fish avec les
// marqueurs OSC 133 de la suite bout en bout, et `bash-nu` sans marqueur),
// puis rejouées dans le vrai capteur, qui y place les `cmd` et les codes.

use super::mentions::{Mentions, Protection};
use super::modele::Etape;
use super::nettoyage::{Profil, Reglage};
use super::rendu::{rendre, Langue, Options};
use super::tests_rejeux::{evenements, session_de, session_rejouee};
use crate::journal::Evenement;

/// Les shells qui écrivent les marqueurs OSC 133.
const MARQUES: [&str; 3] = ["avance-bash", "avance-zsh", "avance-fish"];
/// Le mot de passe tapé sans écho à l'invite de `sudo` (doublure).
const MDP_SUDO: &str = "Sudo-Temoin-42";

fn etape<'a>(etapes: &'a [Etape], commande: &str) -> &'a Etape {
    etapes
        .iter()
        .find(|e| e.commande.as_deref() == Some(commande))
        .unwrap_or_else(|| panic!("« {commande} » absente de {etapes:?}"))
}

fn commandes(etapes: &[Etape]) -> Vec<&str> {
    etapes
        .iter()
        .filter_map(|e| e.commande.as_deref())
        .collect()
}

/// La boucle qui écrit pendant qu'on tape la suivante.
fn tics(nom: &str) -> &'static str {
    if nom == "avance-fish" {
        "for i in 1 2 3 4 5 6 7 8; echo tic $i; sleep 0.25; end"
    } else {
        "for i in 1 2 3 4 5 6 7 8; do echo tic $i; sleep 0.25; done"
    }
}

fn procedure(evenements: Vec<Evenement>, profil: Profil) -> String {
    let s = session_de(evenements);
    let o = Options {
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
        reglage: Reglage::par_defaut(profil),
    };
    rendre(std::slice::from_ref(&s), &o)
        .expect("rendu")
        .md
        .to_string()
}

/// Le cas du ticket, sous chaque shell : toutes les commandes sont des
/// étapes, dans l'ordre où elles ont été lancées.
#[test]
fn chaque_commande_tapee_en_avance_est_une_etape() {
    for nom in MARQUES.into_iter().chain(["avance-bash-nu"]) {
        let s = session_rejouee(nom);
        assert_eq!(
            commandes(&s.etapes),
            [
                "echo avant",
                "sleep 2; echo termine",
                "echo avance",
                "sleep 2",
                "echo seule",
                "sleep 2; echo fini",
                "echo un",
                "echo deux",
                "sleep 3",
                "echo trois",
                "echo quatre",
                tics(nom),
                "echo coupee",
                "sudo sleep 2",
                "echo apres-sudo",
                "echo fin",
            ],
            "{nom}"
        );
        assert_eq!(s.sans_releve, 0, "{nom}");
    }
}

/// Avec les marqueurs, chaque commande garde sa sortie et son code : la fin
/// de sortie de la commande en cours ne passe pas à la suivante, et l'écho
/// brut de la ligne tapée en avance n'est la sortie de personne.
#[test]
fn chaque_commande_garde_sa_sortie_et_son_code() {
    for nom in MARQUES {
        let s = session_rejouee(nom);
        let sortie = |c: &str| etape(&s.etapes, c).sortie.clone();
        // `termine` était perdu : écrit après l'Entrée de `echo avance`.
        assert_eq!(sortie("sleep 2; echo termine"), ["termine"], "{nom}");
        assert_eq!(sortie("echo avance"), ["avance"], "{nom}");
        assert_eq!(sortie("sleep 2"), [""; 0], "{nom}");
        assert_eq!(sortie("echo seule"), ["seule"], "{nom}");
        assert_eq!(sortie("echo un"), ["un"], "{nom}");
        assert_eq!(sortie("echo deux"), ["deux"], "{nom}");
        // Deux commandes d'avance, lancées d'un bloc : la seconde n'avait
        // plus de sortie, et leurs deux échos restaient dans `sleep 3`.
        assert_eq!(sortie("sleep 3"), [""; 0], "{nom}");
        assert_eq!(sortie("echo trois"), ["trois"], "{nom}");
        assert_eq!(sortie("echo quatre"), ["quatre"], "{nom}");
        assert_eq!(sortie("echo apres-sudo"), ["apres-sudo"], "{nom}");
        for e in &s.etapes {
            assert_eq!(e.code, Some(0), "{nom} : {e:?}");
        }
    }
}

/// La sortie qui coupe l'écho en pleine frappe : l'écran a vraiment montré
/// les deux mêlés, la sortie le dit telle quelle, entière (`tic 8` compris).
#[test]
fn une_sortie_melee_a_la_frappe_reste_entiere() {
    for nom in MARQUES {
        let s = session_rejouee(nom);
        let sortie = &etape(&s.etapes, tics(nom)).sortie;
        for n in 1..=8 {
            assert!(
                sortie.iter().any(|l| l.ends_with(&format!("tic {n}"))),
                "{nom} : {sortie:?}"
            );
        }
    }
}

/// La variante du ticket, **non corrigée, par choix** : quand la sortie coupe
/// l'écho de la ligne tapée en avance, le détecteur de secrets ne voit son
/// texte en fin d'aucune ligne affichée et la tient pour une saisie sans
/// écho. La blanchir demanderait de chercher l'écho plus loin que la première
/// ligne affichée après l'Entrée, ce qui affaiblit le repérage (règle 3 de
/// `secrets_terminal`) : la décision revient au mainteneur. L'étape existe
/// désormais, marquée ; la procédure la compte parmi les étapes omises, et
/// l'audit la montre.
#[test]
fn une_ligne_dont_l_echo_est_coupe_par_la_sortie_reste_retiree_et_comptee() {
    for nom in MARQUES.into_iter().chain(["avance-bash-nu"]) {
        let s = session_rejouee(nom);
        for e in &s.etapes {
            let coupee = e.commande.as_deref() == Some("echo coupee");
            assert_eq!(e.retiree_secret, coupee, "{nom} : {e:?}");
        }
        let md = procedure(evenements(nom), Profil::Client);
        assert!(!md.contains("echo coupee"), "{nom}");
        assert!(
            md.contains("- Étapes omises : 1, dont 1 parce qu'elles touchent un secret\n"),
            "{nom} :\n{md}"
        );
        assert!(procedure(evenements(nom), Profil::Audit).contains("echo coupee"));
    }
}

/// Le mot de passe tapé sans écho à `sudo`, puis une ligne tapée en avance :
/// la première va au programme et n'est dans aucune étape, la seconde est
/// une commande comme les autres.
#[test]
fn le_mot_de_passe_tape_avant_une_ligne_d_avance_n_est_dans_aucune_etape() {
    for nom in MARQUES.into_iter().chain(["avance-bash-nu"]) {
        let s = session_rejouee(nom);
        assert!(!s.plages_secretes.is_empty(), "{nom}");
        for e in &s.etapes {
            for texte in e.commande.iter().chain(e.sortie.iter()) {
                assert!(!texte.contains(MDP_SUDO), "{nom} : {e:?}");
            }
        }
        assert!(!etape(&s.etapes, "echo apres-sudo").retiree_secret, "{nom}");
        for profil in [Profil::Procedure, Profil::Client] {
            assert!(!procedure(evenements(nom), profil).contains(MDP_SUDO));
        }
    }
}

/// Sans marqueur, rien ne dit où finit une sortie : celle de la commande en
/// cours passe à la suivante, mais rien n'est perdu.
#[test]
fn sans_marqueur_la_sortie_change_d_etape_mais_ne_se_perd_pas() {
    let s = session_rejouee("avance-bash-nu");
    let toutes: Vec<&str> = s
        .etapes
        .iter()
        .flat_map(|e| e.sortie.iter().map(String::as_str))
        .collect();
    for attendue in [
        "termine", "avance", "seule", "un", "deux", "trois", "quatre",
    ] {
        assert!(toutes.contains(&attendue), "{attendue} : {toutes:?}");
    }
}

/// Ce que le document disait avant le correctif du capteur, et dit encore
/// pour toute commande que le front ne saurait pas relever : le shell l'a
/// lancée (son `C` suit une ligne tapée), aucune `cmd` ne la porte, le
/// document le signale au lieu de l'omettre en silence.
#[test]
fn une_commande_lancee_sans_releve_est_signalee_dans_chaque_document() {
    for nom in MARQUES {
        let sans_les_avances = || -> Vec<Evenement> {
            evenements(nom)
                .into_iter()
                .filter(|e| {
                    !matches!(e, Evenement::Cmd { line, .. }
                        if line == "echo avance" || line == "echo quatre")
                })
                .collect()
        };
        let s = session_de(sans_les_avances());
        assert_eq!(s.sans_releve, 2, "{nom}");
        for profil in [Profil::Procedure, Profil::Client, Profil::Audit] {
            let md = procedure(sans_les_avances(), profil);
            assert!(
                md.contains("- Commandes lancées sans relevé (absentes de ce document) : 2\n"),
                "{nom}, {profil:?} :\n{md}"
            );
        }
        // Rien à signaler quand tout est relevé.
        let md = procedure(evenements(nom), Profil::Procedure);
        assert!(!md.contains("sans relevé"), "{nom}");
    }
}

fn sortie(data: &str) -> Evenement {
    Evenement::Out {
        t: 0,
        data: data.into(),
    }
}

fn frappe(data: &str) -> Evenement {
    Evenement::In {
        t: 0,
        data: data.into(),
        paste: false,
    }
}

/// Ce qui n'est pas signalé : une ligne écartée exprès par son espace de
/// tête, ce qu'un shell lance dans l'écran alterné (tmux), et un marqueur
/// qu'aucune ligne tapée ne précède (la seule parole du serveur).
#[test]
fn seule_une_ligne_tapee_et_visible_fait_une_commande_sans_releve() {
    let invite = "\x1b]133;D;0\x07$ ";
    let lancee = |ligne: &str| {
        vec![
            sortie(invite),
            frappe(ligne),
            frappe("\r"),
            sortie(&format!("{ligne}\r\n\x1b]133;C\x07fait\r\n{invite}")),
        ]
    };
    assert_eq!(session_de(lancee("ls -la")).sans_releve, 1);
    assert_eq!(session_de(lancee(" ls -la")).sans_releve, 0);
    // Deux marqueurs pour une seule ligne tapée : le second n'est pas compté.
    let mut double = lancee("ls -la");
    double.push(sortie("\x1b]133;C\x07encore\r\n\x1b]133;D;0\x07$ "));
    assert_eq!(session_de(double).sans_releve, 1);
    // Aucune ligne tapée.
    assert_eq!(
        session_de(vec![sortie("\x1b]133;C\x07rien\r\n\x1b]133;D;0\x07")]).sans_releve,
        0
    );
    // Dans l'écran alterné.
    let mut tmux = vec![sortie("\x1b[?1049h")];
    tmux.extend(lancee("ls -la"));
    assert_eq!(session_de(tmux).sans_releve, 0);
}
