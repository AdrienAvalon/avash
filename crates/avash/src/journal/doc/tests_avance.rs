// Commandes tapées en avance, pendant que la précédente tourne encore :
// `sleep 3; echo termine` Entrée puis, pendant l'attente, `echo avance`
// Entrée. Deux points à tenir :
//
// - le capteur du front note la `cmd` même quand la frappe part entre les
//   marqueurs `C` et `D` (`web/journal-capteur.ts`, rejoué par
//   `web/journal-rejeux.dom.test.ts`) ;
// - le modèle borne les sorties par les marqueurs, pas seulement par les
//   Entrées : sinon la fin de sortie de la commande en cours (`termine`)
//   tombe dans la fenêtre de la suivante, et la seconde de deux commandes
//   d'avance n'a plus de sortie (`modele.rs`, `lancements.rs`).
//
// Les sessions de `rejeux/avance-*.json` sont enregistrées dans un pty par
// `scripts/enregistrer-rejeu.py <shell>-avance` (bash, zsh et fish avec les
// marqueurs OSC 133 de la suite bout en bout, `bash-nu` sans marqueur, et
// `bash-fin` avec la seule fin des commandes, faute de PS0 avant bash 4.4 ;
// dans le conteneur neutre de `conformite/Containerfile.rejeux`), puis
// rejouées dans le vrai capteur, qui y place les `cmd` et les codes.

use super::bandeau::Bandeau;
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
        bandeau: Bandeau::Aucun,
        titre: String::new(),
        auteur: "Ada".into(),
        reglage: Reglage::par_defaut(profil),
    };
    rendre(std::slice::from_ref(&s), &o)
        .expect("rendu")
        .md
        .to_string()
}

/// Le cas de base, sous chaque shell : toutes les commandes sont des
/// étapes, dans l'ordre où elles ont été lancées.
#[test]
fn chaque_commande_tapee_en_avance_est_une_etape() {
    for nom in MARQUES
        .into_iter()
        .chain(["avance-bash-nu", "avance-bash-fin"])
    {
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
        // `termine` est écrit après l'Entrée de `echo avance` : il reste à
        // `sleep 3`.
        assert_eq!(sortie("sleep 2; echo termine"), ["termine"], "{nom}");
        assert_eq!(sortie("echo avance"), ["avance"], "{nom}");
        assert_eq!(sortie("sleep 2"), [""; 0], "{nom}");
        assert_eq!(sortie("echo seule"), ["seule"], "{nom}");
        assert_eq!(sortie("echo un"), ["un"], "{nom}");
        assert_eq!(sortie("echo deux"), ["deux"], "{nom}");
        // Deux commandes d'avance, lancées d'un bloc : chacune garde sa
        // sortie, et leurs échos ne restent pas dans `sleep 3`.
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

/// Limite connue : quand la sortie coupe l'écho de la ligne tapée en avance,
/// le détecteur de secrets ne voit son texte en fin d'aucune ligne affichée
/// et la tient pour une saisie sans écho. La blanchir demanderait de chercher
/// l'écho plus loin que la première ligne affichée après l'Entrée, ce qui
/// affaiblirait le repérage (règle 3 de `secrets_terminal`). L'étape existe,
/// marquée ; la procédure la compte parmi les étapes omises, et l'audit la
/// montre.
#[test]
fn une_ligne_dont_l_echo_est_coupe_par_la_sortie_reste_retiree_et_comptee() {
    for nom in MARQUES
        .into_iter()
        .chain(["avance-bash-nu", "avance-bash-fin"])
    {
        let s = session_rejouee(nom);
        for e in &s.etapes {
            let coupee = e.commande.as_deref() == Some("echo coupee");
            assert_eq!(e.retiree_secret, coupee, "{nom} : {e:?}");
        }
        let md = procedure(evenements(nom), Profil::CompteRendu);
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
    for nom in MARQUES
        .into_iter()
        .chain(["avance-bash-nu", "avance-bash-fin"])
    {
        let s = session_rejouee(nom);
        assert!(!s.plages_secretes.is_empty(), "{nom}");
        for e in &s.etapes {
            for texte in e.commande.iter().chain(e.sortie.iter()) {
                assert!(!texte.contains(MDP_SUDO), "{nom} : {e:?}");
            }
        }
        assert!(!etape(&s.etapes, "echo apres-sudo").retiree_secret, "{nom}");
        for profil in [Profil::Procedure, Profil::CompteRendu] {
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

/// bash avant 4.4 (celui de macOS) dit la fin des commandes, pas leur début :
/// la ligne que le shell réaffiche avant chaque commande d'avance borne sa
/// sortie, et la fin qui suit porte son code.
#[test]
fn avec_la_seule_fin_chaque_commande_d_avance_garde_sa_sortie() {
    let s = session_rejouee("avance-bash-fin");
    for (commande, sortie) in [
        ("sleep 2; echo termine", &["termine"][..]),
        ("echo avance", &["avance"]),
        ("sleep 2", &[]),
        ("echo seule", &["seule"]),
        ("echo un", &["un"]),
        ("echo deux", &["deux"]),
        ("sleep 3", &[]),
        ("echo trois", &["trois"]),
        ("echo quatre", &["quatre"]),
        ("echo fin", &["fin"]),
    ] {
        let e = etape(&s.etapes, commande);
        assert_eq!(e.sortie, sortie, "{commande}");
        assert_eq!(e.code, Some(0), "{commande}");
    }
    assert_eq!(s.sans_releve, 0);
}

/// Les marqueurs n'arrivent qu'en cours de session (le shell préparé à la main) :
/// les premières commandes gardent leur propre sortie, et l'attribution reprend
/// dès qu'une fin sépare deux commandes.
#[test]
fn avec_la_seule_fin_l_attribution_reprend_apres_un_debut_sans_marqueur() {
    let mut ev = vec![Evenement::Out {
        t: 0,
        data: "$ ".into(),
    }];
    let mut jouer = |ligne: &str, sortie: &str| {
        ev.push(Evenement::In {
            t: 0,
            data: format!("{ligne}\r"),
            paste: false,
        });
        ev.push(Evenement::Out {
            t: 0,
            data: format!("{ligne}\r\n"),
        });
        ev.push(Evenement::Cmd {
            t: 0,
            line: ligne.into(),
            cwd: None,
        });
        if !sortie.is_empty() {
            ev.push(Evenement::Out {
                t: 0,
                data: sortie.into(),
            });
        }
    };
    jouer("bash", "bienvenue\r\n$ ");
    jouer("PS1=x; echo pret", "pret\r\n\x1b]133;D;0\x07> ");
    jouer("sleep 3; echo termine", "");
    jouer(
        "echo avance",
        "termine\r\n\x1b]133;D;0\x07> echo avance\r\navance\r\n\x1b]133;D;0\x07> ",
    );
    jouer("echo fin", "fin\r\n\x1b]133;D;0\x07> ");
    let s = session_de(ev);
    for (commande, sortie) in [
        ("bash", "bienvenue"),
        ("PS1=x; echo pret", "pret"),
        ("sleep 3; echo termine", "termine"),
        ("echo avance", "avance"),
        ("echo fin", "fin"),
    ] {
        assert_eq!(etape(&s.etapes, commande).sortie, [sortie], "{commande}");
    }
}

/// Une commande d'avance qui échoue garde son échec, et une ligne écartée
/// (précédée d'une espace) ne prête sa sortie à personne.
#[test]
fn avec_la_seule_fin_les_codes_et_les_lignes_ecartees_restent_a_leur_place() {
    let cmd = |line: &str| Evenement::Cmd {
        t: 0,
        line: line.into(),
        cwd: None,
    };
    let frappe = |data: &str| Evenement::In {
        t: 0,
        data: data.into(),
        paste: false,
    };
    let sortie = |data: &str| Evenement::Out {
        t: 0,
        data: data.into(),
    };
    let s = session_de(vec![
        sortie("\x1b]133;D;0\x07$ "),
        frappe("sleep 2; false\r"),
        sortie("sleep 2; false\r\n"),
        cmd("sleep 2; false"),
        frappe("echo ok\r"),
        sortie("echo ok\r\n"),
        cmd("echo ok"),
        sortie("\x1b]133;D;1\x07$ echo ok\r\nok\r\n\x1b]133;D;0\x07$ "),
        Evenement::Exit { t: 0, code: 1 },
        frappe("echo fin\r"),
        sortie("echo fin\r\n"),
        cmd("echo fin"),
        sortie("fin\r\n\x1b]133;D;0\x07$ "),
        Evenement::Exit { t: 0, code: 0 },
    ]);
    assert_eq!(etape(&s.etapes, "sleep 2; false").code, Some(1));
    assert_eq!(etape(&s.etapes, "echo ok").code, Some(0));
    assert_eq!(etape(&s.etapes, "echo ok").sortie, ["ok"]);
    assert_eq!(etape(&s.etapes, "echo fin").sortie, ["fin"]);

    let s = session_de(vec![
        sortie("\x1b]133;D;0\x07$ "),
        frappe("sleep 2\r"),
        sortie("sleep 2\r\n"),
        cmd("sleep 2"),
        frappe(" cat discret\r"),
        sortie(" cat discret\r\n"),
        frappe("echo ok\r"),
        sortie("echo ok\r\n"),
        cmd("echo ok"),
        sortie("\x1b]133;D;0\x07$  cat discret\r\ntu-ne-me-vois-pas\r\n\x1b]133;D;0\x07$ echo ok\r\nok\r\n\x1b]133;D;0\x07$ "),
    ]);
    assert!(
        !format!("{:?}", s.etapes).contains("tu-ne-me-vois-pas"),
        "{:?}",
        s.etapes
    );
}

/// Pour toute commande que le front ne sait pas relever : le shell l'a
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
        for profil in [Profil::Procedure, Profil::CompteRendu, Profil::Audit] {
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

/// Un `in` qui porte plusieurs lignes (collage non encadré, frappes groupées)
/// en lance autant : chacune compte. Trois lignes, une seule relevée : deux
/// commandes sans relevé, et non une.
#[test]
fn un_in_de_trois_lignes_dont_une_relevee_compte_deux_commandes_sans_releve() {
    let invite = "\x1b]133;D;0\x07$ ";
    let s = session_de(vec![
        sortie(invite),
        frappe("echo un\recho deux\recho trois\r"),
        sortie(&format!(
            "echo un\r\n\x1b]133;C\x07un\r\n{invite}echo deux\r\n\x1b]133;C\x07deux\r\n{invite}echo trois\r\n\x1b]133;C\x07trois\r\n{invite}"
        )),
        Evenement::Cmd {
            t: 0,
            line: "echo un".into(),
            cwd: None,
        },
    ]);
    assert_eq!(s.sans_releve, 2);
}
