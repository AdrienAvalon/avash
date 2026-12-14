// Modèle d'étapes d'une session et secrets recalculés.
//
// Les journaux sont construits à la main, dans la forme exacte que
// `avash-ui::journal_session` leur donne : un `in` par appel de
// `noter_entree` (découpé à 64 Kio), un `out` par bloc reçu, les `secret`
// poussés juste après l'`in` ou la sortie qui les a tranchés, la `cmd` notée
// par le front une fois l'écho revenu, donc **après** l'`in` de son Entrée.
// Le test croisé sur le vrai chemin vivant est côté interface
// (`tests_journal_session.rs`, `les_plages_relues_sont_celles_du_journal_vivant`).

use super::lecture::{ResumeSession, SessionLue};
use super::modele::{etapes, plages_recalculees, Etape, SessionEtapes};
use crate::journal::secrets_terminal::PlageSecrete;
use crate::journal::{Etat, Evenement, OrigineSecret};
use std::time::UNIX_EPOCH;

fn resume(alias: &str) -> ResumeSession {
    ResumeSession {
        id: "0123456789abcdef".into(),
        ouverture: UNIX_EPOCH,
        fin: None,
        protocole: "ssh".into(),
        hote: "srv".into(),
        utilisateur: "ada".into(),
        alias: alias.into(),
        decalage_min: None,
        etat: Etat::Intacte,
        en_cours: false,
    }
}

fn session(evenements: Vec<Evenement>) -> SessionLue {
    SessionLue {
        resume: resume(""),
        evenements,
    }
}

fn entree(t: u64, data: &str) -> Evenement {
    Evenement::In {
        t,
        data: data.into(),
        paste: false,
    }
}

fn collage(t: u64, data: &str) -> Evenement {
    Evenement::In {
        t,
        data: data.into(),
        paste: true,
    }
}

fn sortie(t: u64, data: &str) -> Evenement {
    Evenement::Out {
        t,
        data: data.into(),
    }
}

fn cmd(t: u64, line: &str, cwd: Option<&str>) -> Evenement {
    Evenement::Cmd {
        t,
        line: line.into(),
        cwd: cwd.map(str::to_owned),
    }
}

fn code(t: u64, code: i32) -> Evenement {
    Evenement::Exit { t, code }
}

fn repere(t: u64, titre: &str) -> Evenement {
    Evenement::Marker {
        t,
        ts: "2030-03-14T14:30:12.000Z".into(),
        title: titre.into(),
    }
}

fn secret(p: PlageSecrete) -> Evenement {
    Evenement::Secret {
        t: 0,
        from_seq: p.from_seq,
        from_byte: p.from_byte,
        to_byte: p.to_byte,
        origin: p.origine,
        removed: false,
        not_shown: false,
    }
}

/// Une commande tapée lettre par lettre avec son écho, puis l'Entrée et
/// l'écho du retour à la ligne, comme une vraie session : l'écho revient
/// après chaque frappe.
fn taper(evts: &mut Vec<Evenement>, t: u64, texte: &str) {
    for c in texte.chars() {
        evts.push(entree(t, &c.to_string()));
        evts.push(sortie(t, &c.to_string()));
    }
    evts.push(entree(t, "\r"));
    evts.push(sortie(t, "\r\n"));
}

fn invite() -> Evenement {
    sortie(0, "ada@srv:~$ ")
}

fn commandes(s: &SessionEtapes) -> Vec<Option<&str>> {
    s.etapes.iter().map(|e| e.commande.as_deref()).collect()
}

fn ne_contient_pas(s: &SessionEtapes, mot: &str) {
    // Le modèle garde tout (l'audit en a besoin) : c'est le drapeau qui doit
    // exclure, ici on vérifie que tout ce qui contient `mot` est drapé.
    for e in &s.etapes {
        let visible = e
            .commande
            .iter()
            .chain(e.sortie.iter())
            .chain(e.repere.iter());
        for texte in visible {
            assert!(
                !texte.contains(mot) || e.retiree_secret,
                "« {mot} » visible dans une étape gardée : {e:?}"
            );
        }
    }
}

/// Une commande ordinaire : son code (le premier `exit` qui la suit), sa
/// sortie (sans l'écho de la commande ni l'invite suivante), le répertoire
/// de l'OSC 7 tel quel, la machine `utilisateur@hôte` faute d'alias.
#[test]
fn une_commande_ordinaire_est_gardee_avec_son_code_et_sa_sortie() {
    let mut evts = vec![invite()];
    taper(&mut evts, 10, "ls");
    evts.push(sortie(11, "fichier1  fichier2\r\n"));
    evts.push(cmd(12, "ls", Some("/home/ada")));
    evts.push(code(13, 0));
    evts.push(invite());
    let s = etapes(&session(evts));
    assert!(s.plages_secretes.is_empty(), "{:?}", s.plages_secretes);
    assert_eq!(
        s.etapes,
        [Etape {
            t: 12,
            machine: "ada@srv".into(),
            commande: Some("ls".into()),
            cwd: Some("/home/ada".into()),
            code: Some(0),
            sortie: vec!["fichier1  fichier2".into()],
            couleurs: Vec::new(),
            plein_ecran: false,
            repere: None,
            collage: false,
            retiree_secret: false,
        }]
    );
}

/// L'alias de la connexion, quand il y en a un, nomme la machine.
#[test]
fn l_alias_nomme_la_machine() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "id");
    evts.push(cmd(2, "id", None));
    let mut s = session(evts);
    s.resume.alias = "routeur-nord".into();
    assert_eq!(etapes(&s).etapes[0].machine, "routeur-nord");
}

/// Seul le premier `exit` après la `cmd` lui revient ; un `exit` venu après
/// la `cmd` suivante est à elle, et une commande sans code n'en a pas.
#[test]
fn le_code_est_le_premier_exit_avant_la_commande_suivante() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "false");
    evts.push(cmd(2, "false", None));
    evts.push(code(3, 1));
    evts.push(code(4, 7));
    evts.push(invite());
    taper(&mut evts, 5, "vim");
    evts.push(cmd(6, "vim", None));
    evts.push(invite());
    taper(&mut evts, 7, "true");
    evts.push(cmd(8, "true", None));
    evts.push(code(9, 0));
    let s = etapes(&session(evts));
    let codes: Vec<Option<i32>> = s.etapes.iter().map(|e| e.code).collect();
    assert_eq!(codes, [Some(1), None, Some(0)]);
}

/// Les séquences ANSI (couleurs SGR, titre OSC, effacement de ligne) sont
/// retirées ; un retour chariot réécrit la ligne depuis le début (barre de
/// progression), un retour arrière recule le curseur.
#[test]
fn les_sequences_ansi_et_les_retours_chariot_sont_nettoyes() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "make");
    evts.push(sortie(
        2,
        "\x1b[1;32mvert\x1b[0m\r\n10%\r50%\r100%\r\nabc\x08\x08XY\r\n\x1b]0;titre\x07ligne\r\n",
    ));
    evts.push(sortie(
        2,
        "téléchargement\r\x1b[Kfini\r\n\x1b[?25lcaché\x1b[?25h\r\n\x1bP+q\x1b\\dcs\r\n",
    ));
    evts.push(cmd(3, "make", None));
    evts.push(invite());
    let s = etapes(&session(evts));
    assert_eq!(
        s.etapes[0].sortie,
        ["vert", "100%", "aXY", "ligne", "fini", "caché", "dcs"]
    );
}

/// Une sortie découpée au milieu d'une séquence (deux blocs `out`) se
/// nettoie comme si elle était d'un seul tenant.
#[test]
fn une_sequence_coupee_entre_deux_sorties_est_retiree() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "ls");
    evts.push(sortie(2, "\x1b[01;3"));
    evts.push(sortie(2, "4mdossier\x1b[0m\r\n"));
    evts.push(cmd(3, "ls", None));
    evts.push(invite());
    assert_eq!(etapes(&session(evts)).etapes[0].sortie, ["dossier"]);
}

/// Avec l'intégration du shell (OSC 133), la sortie est exactement ce qui
/// va de `C` (la commande part) à `D` (elle finit) : ni le redessin de la
/// ligne par le shell, ni l'invite suivante.
#[test]
fn les_marqueurs_osc_133_bornent_la_sortie() {
    let mut evts = vec![sortie(0, "\x1b]133;A\x07❯ \x1b]133;B\x07")];
    taper(&mut evts, 1, "uptime");
    evts.push(sortie(
        2,
        "\r\x1b[K❯ uptime\r\n\x1b]133;C\x07 14:30  up 3 days\r\n\x1b]133;D;0\x07\x1b]133;A\x07❯ \x1b]133;B\x07",
    ));
    evts.push(cmd(3, "uptime", None));
    evts.push(code(3, 0));
    let s = etapes(&session(evts));
    // L'espace de tête est celle d'`uptime` : seules les fins de ligne sont
    // nettoyées.
    assert_eq!(s.etapes[0].sortie, [" 14:30  up 3 days"]);
}

/// Un mot de passe tapé à `read -s`, dont le verdict
/// `secret` n'a jamais été écrit (la session s'est arrêtée juste après
/// l'Entrée : plantage, arrêt dépassé). Le rejeu du détecteur et `fin()`
/// retrouvent la plage, et la commande `read -s`, qui ne l'a pas tapé,
/// reste.
#[test]
fn un_secret_dont_le_verdict_manque_est_recalcule() {
    let mut evts = vec![invite()];
    evts.push(entree(1, "read -s\r"));
    evts.push(sortie(1, "read -s\r\n"));
    evts.push(cmd(2, "read -s", None));
    evts.push(entree(3, "hunter2\r"));
    let s = etapes(&session(evts));
    assert_eq!(
        s.plages_secretes,
        [PlageSecrete {
            from_seq: 1,
            from_byte: 0,
            to_byte: 7,
            origine: OrigineSecret::NoEcho,
        }]
    );
    assert_eq!(commandes(&s), [Some("read -s")]);
    assert!(!s.etapes[0].retiree_secret);
}

/// Même cas, mais la session a continué et le `secret` s'est perdu (journal
/// abîmé). La plage est recalculée ; la commande suivante n'est pas sur la
/// ligne du mot de passe (règle de la ligne) : elle reste, avec son code.
/// Compter tout ce qui a été tapé depuis la `cmd` précédente retirerait
/// chaque commande qui suit un mot de passe `sudo`.
#[test]
fn la_commande_qui_suit_un_secret_recalcule_est_gardee() {
    let mut evts = vec![invite()];
    evts.push(entree(1, "read -s\r"));
    evts.push(sortie(1, "read -s\r\n"));
    evts.push(cmd(2, "read -s", None));
    evts.push(entree(3, "hunter2\r"));
    evts.push(sortie(4, "ada@srv:~$ "));
    taper(&mut evts, 5, "echo fini");
    evts.push(sortie(6, "fini\r\n"));
    evts.push(cmd(7, "echo fini", None));
    evts.push(code(8, 0));
    let s = etapes(&session(evts));
    assert_eq!(s.plages_secretes.len(), 1, "{:?}", s.plages_secretes);
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| (e.commande.as_deref(), e.retiree_secret))
            .collect::<Vec<_>>(),
        [(Some("read -s"), false), (Some("echo fini"), false)]
    );
    assert_eq!(s.etapes[1].code, Some(0));
    assert_eq!(s.etapes[1].sortie, ["fini"]);
    ne_contient_pas(&s, "hunter2");
}

/// Une plage enregistrée (secret injecté par Avash au milieu d'une ligne,
/// trop court pour être cherché partout) compte autant qu'une plage
/// recalculée : la commande dont la ligne la contient est retirée, la
/// suivante reste.
#[test]
fn une_plage_enregistree_retire_la_commande_qui_la_touche() {
    let mut evts = vec![invite()];
    // `in` 0 : le début de la ligne, tapé.
    evts.push(entree(1, "mysql -p"));
    evts.push(sortie(1, "mysql -p"));
    // `in` 1 : le mot de passe injecté, suivi de son `secret` « injected ».
    evts.push(entree(2, "Zx9"));
    let injecte = PlageSecrete {
        from_seq: 1,
        from_byte: 0,
        to_byte: 3,
        origine: OrigineSecret::Injected,
    };
    evts.push(secret(injecte));
    evts.push(sortie(2, "Zx9"));
    evts.push(entree(3, " base\r"));
    evts.push(sortie(3, " base\r\nmysql>"));
    evts.push(cmd(4, "mysql -pZx9 base", None));
    evts.push(sortie(5, "\r\nada@srv:~$ "));
    taper(&mut evts, 6, "id");
    evts.push(cmd(7, "id", None));
    let s = etapes(&session(evts));
    assert!(
        s.plages_secretes.contains(&injecte),
        "{:?}",
        s.plages_secretes
    );
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| e.retiree_secret)
            .collect::<Vec<_>>(),
        [true, false]
    );
}

/// Une plage en double (enregistrée et recalculée à l'identique) n'apparaît
/// qu'une fois, et les plages sont rangées dans l'ordre des frappes.
#[test]
fn les_plages_sont_unies_sans_doublon() {
    let mut evts = vec![invite()];
    evts.push(entree(1, "read -s\r"));
    evts.push(sortie(1, "read -s\r\n"));
    evts.push(cmd(2, "read -s", None));
    evts.push(entree(3, "hunter2\r"));
    let recalculees = plages_recalculees(&evts);
    assert_eq!(recalculees.len(), 1);
    evts.push(secret(recalculees[0]));
    let s = etapes(&session(evts));
    assert_eq!(s.plages_secretes, recalculees);
}

/// Un mot de passe tapé avec écho à une invite reconnue (`read -p
/// "Password: "`) : le détecteur le marque `Prompt`, mais l'écho l'a écrit
/// dans la sortie de la commande. Une étape dont la sortie (ou la commande)
/// montre le texte d'un secret est retirée, celle de l'invite comme celle,
/// plus loin, qui le réaffiche (`history`).
#[test]
fn une_sortie_qui_montre_un_secret_retire_son_etape() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "read -p Password: x");
    evts.push(cmd(2, "read -p Password: x", None));
    evts.push(sortie(3, "Password: "));
    for c in "Tr0ub4dor".chars() {
        evts.push(entree(4, &c.to_string()));
        evts.push(sortie(4, &c.to_string()));
    }
    evts.push(entree(4, "\r"));
    evts.push(sortie(4, "\r\nada@srv:~$ "));
    taper(&mut evts, 5, "uname");
    evts.push(sortie(6, "Linux\r\n"));
    evts.push(cmd(7, "uname", None));
    evts.push(invite());
    taper(&mut evts, 8, "history");
    evts.push(sortie(9, "  1  read -p Password: x\r\n  2  Tr0ub4dor\r\n"));
    evts.push(cmd(10, "history", None));
    evts.push(invite());
    taper(&mut evts, 11, "date");
    evts.push(sortie(12, "samedi\r\n"));
    evts.push(cmd(13, "date", None));
    let s = etapes(&session(evts));
    assert!(
        s.plages_secretes
            .iter()
            .any(|p| p.origine == OrigineSecret::Prompt),
        "{:?}",
        s.plages_secretes
    );
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| (e.commande.as_deref().unwrap_or(""), e.retiree_secret))
            .collect::<Vec<_>>(),
        [
            ("read -p Password: x", true),
            ("uname", false), // sa ligne suit celle du mot de passe
            ("history", true),
            ("date", false),
        ]
    );
    ne_contient_pas(&s, "Tr0ub4dor");
}

/// Un bloc de plusieurs lignes collé d'un coup (collage entre crochets de
/// xterm) : chaque commande qu'il a produite est marquée `collage`, même
/// celles qui n'ont pas de frappes à elles (toutes étaient dans le même
/// `in`). Un collage d'une seule ligne n'est pas un bloc.
#[test]
fn un_bloc_colle_de_plusieurs_lignes_est_marque_collage() {
    let mut evts = vec![invite()];
    evts.push(collage(1, "\x1b[200~cd /etc\rls\r\x1b[201~"));
    evts.push(sortie(1, "cd /etc\r\nada@srv:/etc$ ls\r\nhosts\r\n"));
    evts.push(cmd(2, "cd /etc", None));
    evts.push(cmd(3, "ls", None));
    evts.push(sortie(3, "ada@srv:/etc$ "));
    evts.push(collage(4, "\x1b[200~pwd\r\x1b[201~"));
    evts.push(sortie(4, "pwd\r\n/etc\r\n"));
    evts.push(cmd(5, "pwd", None));
    let s = etapes(&session(evts));
    assert_eq!(
        s.etapes.iter().map(|e| e.collage).collect::<Vec<_>>(),
        [true, true, false]
    );
}

/// Un collage découpé à 64 Kio en plusieurs `in` (même `t`) se juge en
/// entier : une ligne par morceau reste un bloc de plusieurs lignes.
#[test]
fn un_collage_decoupe_en_morceaux_se_juge_en_entier() {
    let mut evts = vec![invite()];
    evts.push(collage(1, "echo a\r"));
    evts.push(collage(1, "echo b\r"));
    evts.push(sortie(1, "echo a\r\na\r\n"));
    evts.push(cmd(2, "echo a", None));
    let s = etapes(&session(evts));
    assert!(s.etapes[0].collage);
}

/// Un repère posé à la main est une étape à son rang, avec son titre ; il
/// ne coupe ni la sortie ni les frappes de la commande qui l'entoure.
#[test]
fn un_repere_est_une_etape_a_son_rang() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "ls");
    evts.push(cmd(2, "ls", None));
    evts.push(repere(3, "Configuration du pare-feu"));
    evts.push(sortie(3, "a  b\r\n"));
    evts.push(invite());
    taper(&mut evts, 4, "pwd");
    evts.push(cmd(5, "pwd", None));
    let s = etapes(&session(evts));
    assert_eq!(commandes(&s), [Some("ls"), None, Some("pwd")]);
    assert_eq!(
        s.etapes[1].repere.as_deref(),
        Some("Configuration du pare-feu")
    );
    assert_eq!(s.etapes[1].t, 3);
    assert_eq!(s.etapes[0].sortie, ["a  b"]);
}

/// Le repère se lit et s'écrit sous `k = "marker"` (contenu du journal en
/// anglais).
#[test]
fn un_repere_se_serialise_sous_marker() {
    let e = repere(42, "Étape 2");
    let json = serde_json::to_string(&e).unwrap();
    assert_eq!(
        json,
        r#"{"k":"marker","t":42,"ts":"2030-03-14T14:30:12.000Z","title":"Étape 2"}"#
    );
    assert_eq!(serde_json::from_str::<Evenement>(&json).unwrap(), e);
}

/// Numérotation des `in` identique à celle de `journal_session` : un
/// collage de plus de 64 Kio arrive en plusieurs `in` du même appel, chacun
/// passé au détecteur sous son propre numéro, les `secret` poussés entre
/// eux ; les `out`, `cmd` et `secret` ne comptent pas. Les plages
/// enregistrées sur le vif et les plages recalculées à la relecture sont
/// alors les mêmes.
#[test]
fn la_numerotation_rejouee_est_celle_du_journal_vivant() {
    use crate::journal::secrets_terminal::DetecteurSecrets;
    // Ce que fait `journal_session` : un compteur des `in` notés, et chaque
    // plage rendue par le détecteur poussée en `secret` à la suite.
    let mut d = DetecteurSecrets::new();
    let mut seq = 0u64;
    let mut evts: Vec<Evenement> = Vec::new();
    let mut noter_entree = |evts: &mut Vec<Evenement>, d: &mut DetecteurSecrets, data: &str| {
        evts.push(entree(0, data));
        let plages = d.entree(seq, data);
        seq += 1;
        evts.extend(plages.into_iter().map(secret));
    };
    let noter_sortie = |evts: &mut Vec<Evenement>, d: &mut DetecteurSecrets, data: &str| {
        evts.push(sortie(0, data));
        let plages = d.sortie(data);
        evts.extend(plages.into_iter().map(secret));
    };
    noter_sortie(&mut evts, &mut d, "ada@srv:~$ ");
    for c in ["s", "u", "d", "o", " ", "-", "i"] {
        noter_entree(&mut evts, &mut d, c);
        noter_sortie(&mut evts, &mut d, c);
    }
    noter_entree(&mut evts, &mut d, "\r");
    noter_sortie(&mut evts, &mut d, "\r\n");
    evts.push(cmd(0, "sudo -i", None));
    noter_sortie(&mut evts, &mut d, "[sudo] password for ada: ");
    noter_entree(&mut evts, &mut d, "hunter2");
    noter_entree(&mut evts, &mut d, "\r");
    noter_sortie(&mut evts, &mut d, "\r\n# ");
    // Une clé collée sans écho, sur deux `in` (le découpage à 64 Kio).
    noter_entree(&mut evts, &mut d, "-----BEGIN KEY-----\r");
    noter_entree(&mut evts, &mut d, "abcdefgh\r");
    noter_sortie(&mut evts, &mut d, "# ");
    for c in ["l", "s", "\r"] {
        noter_entree(&mut evts, &mut d, c);
        noter_sortie(&mut evts, &mut d, if c == "\r" { "\r\n" } else { c });
    }
    evts.push(cmd(0, "ls", None));
    evts.extend(d.fin().into_iter().map(secret));
    let enregistrees: Vec<PlageSecrete> = evts
        .iter()
        .filter_map(|e| match e {
            Evenement::Secret {
                from_seq,
                from_byte,
                to_byte,
                origin,
                ..
            } => Some(PlageSecrete {
                from_seq: *from_seq,
                from_byte: *from_byte,
                to_byte: *to_byte,
                origine: *origin,
            }),
            _ => None,
        })
        .collect();
    assert!(enregistrees.len() >= 2, "{enregistrees:?}");
    assert_eq!(plages_recalculees(&evts), enregistrees);
    let s = etapes(&session(evts));
    assert_eq!(s.plages_secretes.len(), enregistrees.len());
    // `ls` est sur sa propre ligne, après celles du mot de passe et de la
    // clé : elle reste.
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| e.retiree_secret)
            .collect::<Vec<_>>(),
        [false, false]
    );
    ne_contient_pas(&s, "hunter2");
    ne_contient_pas(&s, "abcdefgh");
}

/// Une plage qui déborde des frappes relues (la fin du journal est perdue)
/// couvre tout ce qui suit son début : on ne sait pas où elle s'arrêtait.
#[test]
fn une_plage_qui_deborde_couvre_toute_la_suite() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "ls");
    evts.push(cmd(2, "ls", None));
    evts.push(secret(PlageSecrete {
        from_seq: 0,
        from_byte: 2,
        to_byte: 1_000,
        origine: OrigineSecret::NoEcho,
    }));
    taper(&mut evts, 3, "pwd");
    evts.push(cmd(4, "pwd", None));
    let s = etapes(&session(evts));
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| e.retiree_secret)
            .collect::<Vec<_>>(),
        [true, true]
    );
}

/// Une plage enregistrée qui ne désigne aucun `in` relu (son `in` est parti
/// avec la fin du journal) ne retire rien et ne fait pas paniquer.
#[test]
fn une_plage_sans_son_entree_ne_retire_rien() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "ls");
    evts.push(cmd(2, "ls", None));
    evts.push(secret(PlageSecrete {
        from_seq: 99,
        from_byte: 0,
        to_byte: 4,
        origine: OrigineSecret::Injected,
    }));
    let s = etapes(&session(evts));
    assert!(!s.etapes[0].retiree_secret);
}

/// Une session sans commande (bureau à distance, console sans capteur) n'a
/// aucune étape, et ses secrets sont tout de même rendus.
#[test]
fn une_session_sans_commande_n_a_pas_d_etape() {
    let evts = vec![invite(), entree(1, "hunter2\r")];
    let s = etapes(&session(evts));
    assert_eq!(s.etapes, [] as [Etape; 0]);
    assert_eq!(s.plages_secretes.len(), 1);
}

/// Un code court tapé avec écho à une invite reconnue (« PIN: ») : l'étape
/// dont une ligne de sortie, reçue pendant la frappe, finit par lui est
/// retirée (règle 3) ; ailleurs, trois chiffres ne sont pas cherchés (ils
/// retireraient la moitié des sorties), seules les frappes comptent.
#[test]
fn un_code_court_en_echo_retire_seulement_l_etape_de_son_invite() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "pinentry");
    evts.push(cmd(2, "pinentry", None));
    evts.push(sortie(3, "PIN: "));
    for c in ["8", "1", "3"] {
        evts.push(entree(4, c));
        evts.push(sortie(4, c));
    }
    evts.push(entree(4, "\r"));
    evts.push(sortie(4, "\r\nOK\r\nada@srv:~$ "));
    taper(&mut evts, 5, "id");
    evts.push(cmd(6, "id", None));
    evts.push(invite());
    taper(&mut evts, 7, "ss -l");
    evts.push(sortie(8, "tcp LISTEN 0.0.0.0:8130\r\n"));
    evts.push(cmd(9, "ss -l", None));
    evts.push(invite());
    let s = etapes(&session(evts));
    assert!(
        s.plages_secretes
            .iter()
            .any(|p| p.origine == OrigineSecret::Prompt),
        "{:?}",
        s.plages_secretes
    );
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| (e.commande.as_deref().unwrap_or(""), e.retiree_secret))
            .collect::<Vec<_>>(),
        [("pinentry", true), ("id", false), ("ss -l", false)]
    );
}

/// Une chaîne OSC interrompue par une autre séquence (ESC sans `\`) : comme
/// dans xterm.js, l'ESC ouvre la séquence suivante, qui est retirée à son
/// tour au lieu de s'afficher (« [31m »).
#[test]
fn un_esc_qui_interrompt_une_osc_ouvre_la_sequence_suivante() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "ls");
    evts.push(sortie(2, "\x1b]0;titre\x1b[31mrouge\x1b[0m\r\n"));
    evts.push(cmd(3, "ls", None));
    evts.push(invite());
    assert_eq!(etapes(&session(evts)).etapes[0].sortie, ["rouge"]);
}

/// Une ligne tapée **avec écho** à une invite reconnue (`PIN: 813`,
/// une invite de mot de passe suivie du mot tapé) : sans OSC 133, le front la lit à l'écran et en
/// note une `cmd` (`813`). Cette `cmd` arrive par une commande Tauri, l'`in`
/// de l'Entrée suivante par une autre, sans ordre garanti : `avant` dit si
/// la `cmd` est notée avant que la ligne suivante (`ls`) ne parte, ou après.
fn ligne_en_echo_a_une_invite(invite_secrete: &str, saisie: &str, avant: bool) -> SessionEtapes {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "pinentry");
    evts.push(cmd(2, "pinentry", None));
    evts.push(sortie(3, invite_secrete));
    for c in saisie.chars() {
        evts.push(entree(4, &c.to_string()));
        evts.push(sortie(4, &c.to_string()));
    }
    evts.push(entree(5, "\r"));
    evts.push(sortie(5, "\r\nOK\r\nada@srv:~$ "));
    if avant {
        evts.push(cmd(6, saisie, None));
    }
    for c in ["l", "s"] {
        evts.push(entree(7, c));
        evts.push(sortie(7, c));
    }
    evts.push(entree(7, "\r"));
    if !avant {
        evts.push(cmd(8, saisie, None));
    }
    evts.push(sortie(8, "\r\nfichier\r\n"));
    evts.push(cmd(9, "ls", None));
    evts.push(invite());
    etapes(&session(evts))
}

/// La `cmd` d'une ligne tapée en écho à une invite
/// est retirée dans les deux ordres, pour un code court comme pour un mot de
/// passe ; `ls`, sur sa propre ligne, reste. Avec la seule règle de la ligne,
/// la `cmd` `813` notée après l'Entrée de `ls` aurait pris la ligne `ls`, et
/// gardé `813` en clair (moins de 4 caractères : pas cherché partout).
#[test]
fn la_commande_d_une_ligne_en_echo_a_une_invite_est_retiree_dans_les_deux_ordres() {
    for (invite_secrete, saisie) in [("PIN: ", "813"), ("Password: ", "Tr0ub4dor")] {
        for avant in [true, false] {
            let s = ligne_en_echo_a_une_invite(invite_secrete, saisie, avant);
            assert!(
                s.plages_secretes
                    .iter()
                    .any(|p| p.origine == OrigineSecret::Prompt),
                "{saisie} {avant} : {:?}",
                s.plages_secretes
            );
            let vues: Vec<(&str, bool)> = s
                .etapes
                .iter()
                .map(|e| (e.commande.as_deref().unwrap_or(""), e.retiree_secret))
                .collect();
            assert!(
                vues.contains(&(saisie, true)),
                "{saisie} {avant} : {vues:?}"
            );
            assert!(vues.contains(&("ls", false)), "{saisie} {avant} : {vues:?}");
            ne_contient_pas(&s, saisie);
        }
    }
}

/// Liaison lente. Un code court est tapé à une
/// invite reconnue, Entrée, puis `ls` est tapé avant que l'écho du code ne
/// revienne : `813\r\n` tombe dans la sortie de `ls`. La zone d'écho du
/// secret va jusqu'à la première ligne non vide après son Entrée, quelle que
/// soit l'étape : celle de `ls` montre le code, elle est retirée.
#[test]
fn un_echo_tardif_dans_l_etape_suivante_la_retire() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "pinentry");
    evts.push(cmd(2, "pinentry", None));
    evts.push(sortie(3, "PIN: "));
    for c in ["8", "1", "3", "\r", "l", "s", "\r"] {
        evts.push(entree(4, c));
    }
    evts.push(sortie(5, "813\r\nOK\r\nada@srv:~$ ls\r\nfichier\r\n"));
    evts.push(cmd(6, "ls", None));
    evts.push(invite());
    let s = etapes(&session(evts));
    assert_ne!(s.plages_secretes, []);
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| (e.commande.as_deref().unwrap_or(""), e.retiree_secret))
            .collect::<Vec<_>>(),
        [("pinentry", false), ("ls", true)]
    );
    ne_contient_pas(&s, "813");
}

/// Une note de perte (« N events lost ») entre le début de la ligne d'une
/// commande et la commande suivante la retire, fermé par défaut : la note
/// arrive au vidage, après ce qui a été perdu. Une commande dont la ligne
/// commence après la note reste.
#[test]
fn une_perte_d_evenements_retire_la_commande_qu_elle_peut_toucher() {
    let perte = |t| Evenement::Note {
        t,
        text: "3 events lost".into(),
    };
    let mut evts = vec![invite()];
    evts.push(entree(1, "l"));
    evts.push(perte(1));
    evts.push(entree(1, "s"));
    evts.push(entree(1, "\r"));
    evts.push(sortie(1, "ls\r\n"));
    evts.push(cmd(2, "ls", None));
    evts.push(invite());
    taper(&mut evts, 3, "pwd");
    evts.push(cmd(4, "pwd", None));
    evts.push(perte(5));
    evts.push(invite());
    taper(&mut evts, 6, "id");
    evts.push(cmd(7, "id", None));
    // Une note qui n'est pas une perte ne retire rien.
    evts.push(Evenement::Note {
        t: 8,
        text: "recording resumed".into(),
    });
    let s = etapes(&session(evts));
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| (e.commande.as_deref().unwrap_or(""), e.retiree_secret))
            .collect::<Vec<_>>(),
        [("ls", true), ("pwd", true), ("id", false)]
    );
}

/// Une session tronquée : la relecture s'arrête au premier lot manquant, et
/// le `secret` « injected » d'un mot de passe envoyé par Avash (le seul
/// qu'on ne sait pas recalculer) a pu partir avec la fin. Il suit ses `in`
/// dans la même file : s'il manque, tout ce qui suivait manque, et ces `in`
/// sont en queue, hors de toute étape. Même en écho, le mot de passe
/// n'apparaît dans aucune étape.
#[test]
fn une_session_tronquee_ne_montre_pas_un_secret_injecte_sans_son_verdict() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "su");
    evts.push(cmd(2, "su", None));
    evts.push(sortie(3, "mot de passe ? "));
    // Coupé ici : l'`in` injecté est écrit, son `secret` ne l'est pas.
    evts.push(entree(4, "Inj3ct3-P4ss\r"));
    let mut s = session(evts);
    s.resume.etat = Etat::Tronquee;
    let s = etapes(&s);
    assert_eq!(commandes(&s), [Some("su")]);
    ne_contient_pas(&s, "Inj3ct3");
    assert!(
        s.etapes
            .iter()
            .all(|e| !e.sortie.concat().contains("Inj3ct3")),
        "{:?}",
        s.etapes
    );
}

/// Les flèches en mode application (SS3, `ESC O A`) et en mode normal
/// (`ESC [ D`) ne laissent pas de lettre dans le texte d'une saisie ; un ESC
/// d'une autre forme (Alt+touche) est ignoré seul, comme dans le détecteur.
#[test]
fn le_texte_d_une_saisie_avale_les_touches_flechees() {
    use super::modele::textes_edites;
    let texte = |octets: &str| -> Vec<String> {
        textes_edites(octets.as_bytes())
            .iter()
            .map(|t| t.as_str().to_owned())
            .collect()
    };
    assert_eq!(texte("ab\x1bOAcd"), ["abcd"]);
    assert_eq!(texte("x\x1b[1;5Dy\r"), ["xy"]);
    assert_eq!(texte("\x1bbmot"), ["bmot"]);
    assert_eq!(texte("abc\x7f\x7fz\rsuite\x15ok"), ["az", "ok"]);
}

/// Ordre le plus défavorable : la `cmd` de
/// `pinentry` elle-même est notée en retard, après l'Entrée du code ; puis
/// celle du code après l'Entrée de `ls`. Le code est avant la `cmd`
/// précédente (repli « depuis la `cmd` précédente » aveugle) et avant son
/// ancre (règle 3 aveugle si elle partait de l'ancre) : les deux partent de
/// la ligne de la commande précédente.
#[test]
fn une_invite_notee_en_retard_ne_laisse_pas_passer_le_code() {
    let mut evts = vec![invite()];
    for c in "pinentry".chars() {
        evts.push(entree(1, &c.to_string()));
        evts.push(sortie(1, &c.to_string()));
    }
    evts.push(entree(1, "\r"));
    evts.push(sortie(1, "\r\nPIN: "));
    for c in ["8", "1", "3"] {
        evts.push(entree(2, c));
        evts.push(sortie(2, c));
    }
    evts.push(entree(2, "\r"));
    evts.push(cmd(3, "pinentry", None));
    evts.push(sortie(3, "\r\nada@srv:~$ "));
    for c in ["l", "s", "\r"] {
        evts.push(entree(4, c));
    }
    evts.push(cmd(5, "813", None));
    evts.push(sortie(5, "ls\r\nfichier\r\n"));
    evts.push(cmd(6, "ls", None));
    evts.push(invite());
    let s = etapes(&session(evts));
    let vues: Vec<(&str, bool)> = s
        .etapes
        .iter()
        .map(|e| (e.commande.as_deref().unwrap_or(""), e.retiree_secret))
        .collect();
    assert!(vues.contains(&("813", true)), "{vues:?}");
    ne_contient_pas(&s, "813");
}

/// Un secret court injecté au milieu d'une ligne, dont la `cmd` est notée
/// après l'Entrée de la ligne suivante : la commande ne finit ni par la
/// ligne qu'on lui attacherait (`id`) ni par le secret. Seul le repli fermé
/// (tout depuis la ligne de la commande précédente) la retire.
#[test]
fn une_commande_notee_apres_l_entree_suivante_reprend_ce_qui_precede() {
    let mut evts = vec![invite()];
    evts.push(entree(1, "mysql -p"));
    evts.push(sortie(1, "mysql -p"));
    evts.push(entree(2, "Zx9"));
    evts.push(secret(PlageSecrete {
        from_seq: 1,
        from_byte: 0,
        to_byte: 3,
        origine: OrigineSecret::Injected,
    }));
    evts.push(sortie(2, "Zx9"));
    evts.push(entree(3, " base\r"));
    evts.push(sortie(3, " base\r\nmysql> "));
    for c in ["i", "d", "\r"] {
        evts.push(entree(4, c));
        evts.push(sortie(4, if c == "\r" { "\r\n" } else { c }));
    }
    evts.push(cmd(5, "mysql -pZx9 base", None));
    evts.push(cmd(6, "id", None));
    let s = etapes(&session(evts));
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| (e.commande.as_deref().unwrap_or(""), e.retiree_secret))
            .collect::<Vec<_>>(),
        [("mysql -pZx9 base", true), ("id", false)]
    );
}

/// Deux `cmd` notées en retard l'une derrière l'autre : celle de `echo a`
/// après l'Entrée de la ligne `mysql`, celle de `mysql` après l'Entrée de
/// `id`. Rapprochées par leur rang, chacune aurait pris la ligne d'une autre
/// et `Zx9` (injecté, trop court pour être cherché partout) serait resté en
/// clair. Chaque `cmd` est rapprochée de la ligne dont le texte la termine,
/// avec tout ce qui a été tapé ensuite avant elle (fermé par défaut) :
/// `echo a`, notée après la ligne `mysql`, part avec elle.
#[test]
fn des_commandes_notees_en_retard_retrouvent_leur_ligne() {
    let mut evts = vec![invite()];
    let ligne = |evts: &mut Vec<Evenement>, t, texte: &str| {
        for c in texte.chars() {
            evts.push(entree(t, &c.to_string()));
            evts.push(sortie(t, &c.to_string()));
        }
    };
    ligne(&mut evts, 1, "echo a");
    evts.push(entree(1, "\r"));
    evts.push(sortie(1, "\r\na\r\n$ "));
    ligne(&mut evts, 2, "mysql -p");
    evts.push(entree(3, "Zx9"));
    evts.push(secret(PlageSecrete {
        from_seq: 7 + 8,
        from_byte: 0,
        to_byte: 3,
        origine: OrigineSecret::Injected,
    }));
    evts.push(sortie(3, "Zx9"));
    ligne(&mut evts, 3, " base");
    evts.push(entree(3, "\r"));
    evts.push(cmd(4, "echo a", None));
    evts.push(sortie(4, "\r\nmysql> "));
    ligne(&mut evts, 5, "id");
    evts.push(entree(5, "\r"));
    evts.push(sortie(5, "\r\n"));
    evts.push(cmd(6, "mysql -pZx9 base", None));
    evts.push(cmd(7, "id", None));
    let s = etapes(&session(evts));
    assert!(
        s.plages_secretes
            .iter()
            .any(|p| p.origine == OrigineSecret::Injected && p.from_seq == 15),
        "{:?}",
        s.plages_secretes
    );
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| (e.commande.as_deref().unwrap_or(""), e.retiree_secret))
            .collect::<Vec<_>>(),
        [("echo a", true), ("mysql -pZx9 base", true), ("id", false)]
    );
}

/// L'écho d'un code, imprimé en retard par le programme qui l'a lu, tombe
/// dans la sortie de la commande suivante alors que celle-ci a eu son écho à
/// temps (elle n'est pas un secret pour le détecteur). La zone d'écho du
/// code, qui va jusqu'à la première ligne non vide après son Entrée, couvre
/// cette sortie : l'étape est retirée.
#[test]
fn un_echo_tardif_apres_une_commande_blanchie_la_retire() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "pinentry");
    evts.push(cmd(2, "pinentry", None));
    evts.push(sortie(3, "PIN: "));
    for c in ["8", "1", "3", "\r"] {
        evts.push(entree(4, c));
    }
    // Le programme rend la main sans avoir encore affiché le code.
    evts.push(sortie(4, "\r\nada@srv:~$ "));
    for c in ["l", "s"] {
        evts.push(entree(5, c));
        evts.push(sortie(5, c));
    }
    evts.push(entree(5, "\r"));
    evts.push(sortie(6, "\r\n813\r\nfichier\r\n"));
    evts.push(cmd(7, "ls", None));
    evts.push(invite());
    let s = etapes(&session(evts));
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| (e.commande.as_deref().unwrap_or(""), e.retiree_secret))
            .collect::<Vec<_>>(),
        [("pinentry", false), ("ls", true)]
    );
    ne_contient_pas(&s, "813");
}

/// Une ligne complétée par Tab (`ba<Tab>` devient `base` à l'écran) avec un
/// secret court injecté au milieu : la commande lue à l'écran ne finit par
/// le texte d'aucune ligne tapée. Le repli fermé reprend tout ce qui suit la
/// commande précédente, et la retire.
#[test]
fn une_ligne_completee_par_tab_retombe_sur_le_repli_ferme() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "id");
    evts.push(cmd(2, "id", None));
    evts.push(invite());
    for c in "mysql -p".chars() {
        evts.push(entree(3, &c.to_string()));
        evts.push(sortie(3, &c.to_string()));
    }
    evts.push(entree(4, "Zx9"));
    evts.push(secret(PlageSecrete {
        from_seq: 11,
        from_byte: 0,
        to_byte: 3,
        origine: OrigineSecret::Injected,
    }));
    evts.push(sortie(4, "Zx9"));
    for c in [" ", "b", "a", "\t"] {
        evts.push(entree(5, c));
        evts.push(sortie(5, if c == "\t" { "se" } else { c }));
    }
    evts.push(entree(5, "\r"));
    evts.push(sortie(5, "\r\nmysql> "));
    evts.push(cmd(6, "mysql -pZx9 base", None));
    let s = etapes(&session(evts));
    assert!(
        s.plages_secretes.iter().any(|p| p.from_seq == 11),
        "{:?}",
        s.plages_secretes
    );
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| (e.commande.as_deref().unwrap_or(""), e.retiree_secret))
            .collect::<Vec<_>>(),
        [("id", false), ("mysql -pZx9 base", true)]
    );
}

// ---- Secrets édités avant l'Entrée : effacements, leurres, flèches ----

fn taper_saisie(evts: &mut Vec<Evenement>, t: u64, frappes: &[(&str, &str)]) {
    for (i, o) in frappes {
        evts.push(entree(t, i));
        if !o.is_empty() {
            evts.push(sortie(t, o));
        }
    }
}

/// Le texte `vrai` (ce que l'écran montre du secret) n'est dans la commande
/// ni dans la sortie d'aucune étape gardée.
fn jamais_garde(s: &SessionEtapes, vrai: &str) {
    for e in s.etapes.iter().filter(|e| !e.retiree_secret) {
        assert!(
            !e.commande.as_deref().unwrap_or("").contains(vrai)
                && !e.sortie.iter().any(|l| l.contains(vrai)),
            "« {vrai} » visible dans une étape gardée : {:?}",
            s.etapes
        );
    }
}

fn gardee(s: &SessionEtapes, commande: &str) -> bool {
    s.etapes
        .iter()
        .any(|e| e.commande.as_deref() == Some(commande) && !e.retiree_secret)
}

/// Intégration du shell (OSC 133), `./deploy.sh` demande un code, `8135` est
/// tapé puis le `5` effacé avant l'Entrée : l'écran montre `PIN: 813`. Le
/// texte du secret se calcule sur toute la ligne jusqu'à l'Entrée,
/// effacements appliqués, et non sur la plage seule (`8135`). Idem pour un
/// mot de passe (`Tr0ub4dorX ⌫`).
#[test]
fn un_effacement_final_ne_cache_pas_le_secret_affiche() {
    for (invite_secrete, tape, vrai) in [
        ("PIN: ", "8135", "813"),
        ("Password: ", "Tr0ub4dorX", "Tr0ub4dor"),
    ] {
        let mut evts = vec![sortie(0, "\x1b]133;A\x07ada@srv:~$ \x1b]133;B\x07")];
        taper(&mut evts, 1, "./deploy.sh");
        evts.push(cmd(2, "./deploy.sh", None));
        evts.push(sortie(2, "\x1b]133;C\x07"));
        evts.push(sortie(3, invite_secrete));
        for c in tape.chars() {
            evts.push(entree(4, &c.to_string()));
            evts.push(sortie(4, &c.to_string()));
        }
        evts.push(entree(4, "\x7f"));
        evts.push(sortie(4, "\x08 \x08"));
        evts.push(entree(5, "\r"));
        evts.push(sortie(5, "\r\nOK\r\n\x1b]133;D;0\x07"));
        evts.push(sortie(5, "\x1b]133;A\x07ada@srv:~$ \x1b]133;B\x07"));
        taper(&mut evts, 6, "ls");
        evts.push(cmd(7, "ls", None));
        evts.push(sortie(7, "\x1b]133;C\x07fichier\r\n\x1b]133;D;0\x07"));
        let s = etapes(&session(evts));
        jamais_garde(&s, vrai);
        assert!(gardee(&s, "ls"), "{vrai} : {:?}", s.etapes);
    }
}

/// Un leurre d'un caractère (`3`, choix d'un menu) termine la `cmd` `813` ;
/// la ligne du code, éditée à la flèche (`8 3 ← 1`), ne la termine pas. Une
/// ligne de moins de deux caractères ne suffit pas à éviter le repli, et une
/// ligne éditée au curseur a un texte inconnu (fermé par défaut).
#[test]
fn un_leurre_court_et_une_fleche_ne_gardent_pas_le_code() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./menu.py");
    evts.push(cmd(2, "./menu.py", None));
    evts.push(sortie(2, "Choix [1-3]: "));
    taper_saisie(&mut evts, 3, &[("3", "3"), ("\r", "\r\n")]);
    evts.push(cmd(3, "3", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[("8", "8"), ("3", "3"), ("\x1b[D", "\x08"), ("1", "13\x08")],
    );
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nada@srv:~$ ")]);
    evts.push(cmd(6, "813", None));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
    assert!(gardee(&s, "ls"), "{:?}", s.etapes);
}

/// Même leurre, code `8135 ⌫`, et la `cmd` `813` notée avant même
/// l'Entrée du code (ses frappes sont encore ouvertes).
#[test]
fn un_leurre_et_une_commande_notee_avant_l_entree_ne_gardent_pas_le_code() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./menu.py");
    evts.push(cmd(2, "./menu.py", None));
    evts.push(sortie(2, "Choix [1-3]: "));
    taper_saisie(&mut evts, 3, &[("3", "3"), ("\r", "\r\n")]);
    evts.push(cmd(3, "3", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[
            ("8", "8"),
            ("1", "1"),
            ("3", "3"),
            ("5", "5"),
            ("\x7f", "\x08 \x08"),
        ],
    );
    evts.push(cmd(5, "813", None));
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nada@srv:~$ ")]);
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
    assert!(gardee(&s, "ls"), "{:?}", s.etapes);
}

/// Sans OSC 133, Retour arrière final, et la `cmd` du code notée après
/// l'Entrée de `ls`.
#[test]
fn un_effacement_final_et_l_ordre_inverse_ne_gardent_pas_le_code() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "pinentry");
    evts.push(cmd(2, "pinentry", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[
            ("8", "8"),
            ("1", "1"),
            ("3", "3"),
            ("5", "5"),
            ("\x7f", "\x08 \x08"),
        ],
    );
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nada@srv:~$ ")]);
    taper_saisie(&mut evts, 7, &[("l", "l"), ("s", "s"), ("\r", "")]);
    evts.push(cmd(8, "813", None));
    evts.push(sortie(8, "\r\nfichier\r\n"));
    evts.push(cmd(9, "ls", None));
    evts.push(invite());
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
    assert!(gardee(&s, "ls"), "{:?}", s.etapes);
}

/// Le texte d'une saisie suit le détecteur (`longueur_sequence_entree`) :
/// seules les touches de xterm.js sont avalées. Alt+[ suivi de chiffres et
/// d'une lettre qui n'est pas une finale de touche compte comme tapé.
#[test]
fn le_texte_d_une_saisie_ne_mange_que_les_touches_de_xterm() {
    use super::modele::textes_edites;
    let texte = |octets: &str| -> Vec<String> {
        textes_edites(octets.as_bytes())
            .iter()
            .map(|t| t.as_str().to_owned())
            .collect()
    };
    assert_eq!(texte("\x1b[1234a"), ["[1234a"]);
    assert_eq!(texte("a\x1b[3~b"), ["ab"]);
    assert_eq!(texte("a\x1bOPb"), ["ab"]);
    assert_eq!(texte("a\x1bOxb"), ["aOxb"]);
}

/// Variante à la flèche de l'effacement final : `8 3 ← 1` affiche `813`, mais les frappes
/// donnent `831`. Le texte affiché est inconnu : toute sortie qui croise la
/// zone d'écho du code (celle de `./deploy.sh`, `PIN: 813`) est retirée, et
/// la première `cmd` notée après la saisie aussi (ici `ls` : avec OSC 133, la
/// ligne du code n'a pas de `cmd`, on ne sait pas laquelle est la sienne).
#[test]
fn une_saisie_editee_a_la_fleche_retire_la_sortie_qui_croise_son_echo() {
    let mut evts = vec![sortie(0, "\x1b]133;A\x07ada@srv:~$ \x1b]133;B\x07")];
    taper(&mut evts, 1, "./deploy.sh");
    evts.push(cmd(2, "./deploy.sh", None));
    evts.push(sortie(2, "\x1b]133;C\x07"));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[("8", "8"), ("3", "3"), ("\x1b[D", "\x08"), ("1", "13\x08")],
    );
    evts.push(entree(5, "\r"));
    evts.push(sortie(5, "\r\nOK\r\n\x1b]133;D;0\x07"));
    evts.push(sortie(5, "\x1b]133;A\x07ada@srv:~$ \x1b]133;B\x07"));
    taper(&mut evts, 6, "ls");
    evts.push(cmd(7, "ls", None));
    evts.push(sortie(7, "\x1b]133;C\x07fichier\r\n\x1b]133;D;0\x07"));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
    assert!(!gardee(&s, "./deploy.sh"), "{:?}", s.etapes);
}

/// Un leurre d'un caractère (`e`, réponse à une question) tapé **après** la
/// ligne `mysql -pZx9 ba⇥` (secret court injecté, complétée par Tab en
/// `base`) et avant que sa `cmd` n'arrive : `base` finit par `e`, et aucune
/// autre ligne ne termine la commande. Le leurre ne suffit pas, le repli
/// reprend la ligne `mysql`, qui est retirée.
#[test]
fn un_leurre_tape_apres_la_ligne_ne_la_remplace_pas() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "id");
    evts.push(cmd(2, "id", None));
    evts.push(invite());
    for c in "mysql -p".chars() {
        evts.push(entree(3, &c.to_string()));
        evts.push(sortie(3, &c.to_string()));
    }
    evts.push(entree(4, "Zx9"));
    evts.push(secret(PlageSecrete {
        from_seq: 11,
        from_byte: 0,
        to_byte: 3,
        origine: OrigineSecret::Injected,
    }));
    evts.push(sortie(4, "Zx9"));
    // `ba` puis Tab : l'écran complète en `base`, les frappes disent `ba`.
    for (c, echo) in [(" ", " "), ("b", "b"), ("a", "a"), ("\t", "se")] {
        evts.push(entree(5, c));
        evts.push(sortie(5, echo));
    }
    evts.push(entree(5, "\r"));
    evts.push(sortie(5, "\r\nContinuer ? "));
    taper_saisie(&mut evts, 6, &[("e", "e"), ("\r", "\r\n")]);
    evts.push(cmd(7, "mysql -pZx9 base", None));
    let s = etapes(&session(evts));
    assert!(
        s.plages_secretes.iter().any(|p| p.from_seq == 11),
        "{:?}",
        s.plages_secretes
    );
    assert!(!gardee(&s, "mysql -pZx9 base"), "{:?}", s.etapes);
}

// ---- Les éditions de readline que le texte calculé ne suit pas (Ctrl+T,
// Ctrl+Y, Alt+⌫, ↑, Tab) rendent le texte inconnu (liste blanche) ; Ctrl+C
// clôt une ligne. ----

/// Ctrl+T (transposition readline) : `831 ^T` affiche `813`.
#[test]
fn une_transposition_ctrl_t_ne_garde_pas_le_code() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[("8", "8"), ("3", "3"), ("1", "1"), ("\x14", "\x08\x0813")],
    );
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nada@srv:~$ ")]);
    evts.push(cmd(6, "813", None));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Ctrl+W puis Ctrl+Y (yank) : `813 ^W x ^Y` affiche `x813`.
#[test]
fn un_rappel_ctrl_y_ne_garde_pas_le_code() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[
            ("8", "8"),
            ("1", "1"),
            ("3", "3"),
            ("\x17", "\x08\x08\x08   \x08\x08\x08"),
            ("x", "x"),
            ("\x19", "813"),
        ],
    );
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nada@srv:~$ ")]);
    evts.push(cmd(6, "x813", None));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Alt+Retour arrière (mot entier) : `Tr0ub4dor xyz Alt+⌫` affiche
/// `Tr0ub4dor`.
#[test]
fn alt_retour_arriere_ne_garde_pas_le_mot_de_passe() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./login.sh");
    evts.push(cmd(2, "./login.sh", None));
    evts.push(sortie(3, "Password: "));
    for c in "Tr0ub4dor xyz".chars() {
        evts.push(entree(4, &c.to_string()));
        evts.push(sortie(4, &c.to_string()));
    }
    evts.push(entree(4, "\x1b\x7f"));
    evts.push(sortie(4, "\x08\x08\x08   \x08\x08\x08"));
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nada@srv:~$ ")]);
    evts.push(cmd(6, "Tr0ub4dor", None));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "Tr0ub4dor");
}

/// Leurre de 2 caractères après la ligne du code, `cmd` en retard,
/// code transposé (Ctrl+T) : la commande `813` elle-même.
#[test]
fn leurre_de_deux_et_transposition_en_retard() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[("8", "8"), ("3", "3"), ("1", "1"), ("\x14", "\x08\x0813")],
    );
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nConfirmer [13]: ")]);
    taper_saisie(
        &mut evts,
        6,
        &[("1", "1"), ("3", "3"), ("\r", "\r\nada@srv:~$ ")],
    );
    evts.push(cmd(6, "813", None));
    evts.push(cmd(6, "13", None));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Flèche (texte inconnu), `cmd` de
/// `./pin.sh` notée après les frappes du code, leurre de 2 caractères,
/// `cmd` du code en retard derrière le leurre.
#[test]
fn fleche_cmd_en_retard_et_leurre_de_deux() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[("8", "8"), ("3", "3"), ("\x1b[D", "\x08"), ("1", "13\x08")],
    );
    evts.push(cmd(2, "./pin.sh", None));
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nConfirmer [13]: ")]);
    taper_saisie(
        &mut evts,
        6,
        &[("1", "1"), ("3", "3"), ("\r", "\r\nada@srv:~$ ")],
    );
    evts.push(cmd(6, "813", None));
    evts.push(cmd(6, "13", None));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Comme `fleche_cmd_en_retard_et_leurre_de_deux`,
/// sans leurre (la `cmd` du code à sa place).
#[test]
fn fleche_et_cmd_de_l_invite_en_retard() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[("8", "8"), ("3", "3"), ("\x1b[D", "\x08"), ("1", "13\x08")],
    );
    evts.push(cmd(2, "./pin.sh", None));
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nada@srv:~$ ")]);
    evts.push(cmd(6, "813", None));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// `cmd` en retard de deux positions (dans l'ordre), flèche.
#[test]
fn fleche_et_cmd_en_retard_de_deux_lignes() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[("8", "8"), ("3", "3"), ("\x1b[D", "\x08"), ("1", "13\x08")],
    );
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nada@srv:~$ ")]);
    taper_saisie(
        &mut evts,
        6,
        &[("l", "l"), ("s", "s"), ("\r", "\r\nfichier\r\nada@srv:~$ ")],
    );
    taper_saisie(
        &mut evts,
        7,
        &[
            ("p", "p"),
            ("w", "w"),
            ("d", "d"),
            ("\r", "\r\n/home\r\nada@srv:~$ "),
        ],
    );
    evts.push(cmd(8, "813", None));
    evts.push(cmd(8, "ls", None));
    evts.push(cmd(8, "pwd", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Comme le test précédent, effacement final (texte connu), retard de deux.
#[test]
fn effacement_et_cmd_en_retard_de_deux_lignes() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[
            ("8", "8"),
            ("1", "1"),
            ("3", "3"),
            ("5", "5"),
            ("\x7f", "\x08 \x08"),
        ],
    );
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nada@srv:~$ ")]);
    taper_saisie(
        &mut evts,
        6,
        &[("l", "l"), ("s", "s"), ("\r", "\r\nfichier\r\nada@srv:~$ ")],
    );
    taper_saisie(
        &mut evts,
        7,
        &[
            ("p", "p"),
            ("w", "w"),
            ("d", "d"),
            ("\r", "\r\n/home\r\nada@srv:~$ "),
        ],
    );
    evts.push(cmd(8, "813", None));
    evts.push(cmd(8, "ls", None));
    evts.push(cmd(8, "pwd", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Effacement puis refrappe : `8135 ⌫⌫ 72` affiche `8172`, écho en
/// retard (effacement avant l'écho : plage close tôt).
#[test]
fn effacement_puis_refrappe_avant_l_echo() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    for f in ["8", "1", "3", "5", "\x7f", "\x7f", "7", "2"] {
        evts.push(entree(4, f));
    }
    evts.push(sortie(4, "8135\x08 \x08\x08 \x0872"));
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nada@srv:~$ ")]);
    evts.push(cmd(6, "8172", None));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "8172");
}

/// Collage du code (entre crochets) puis effacement final.
#[test]
fn collage_du_code_puis_effacement() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    evts.push(collage(4, "\x1b[200~8135\x1b[201~"));
    evts.push(sortie(4, "8135"));
    taper_saisie(&mut evts, 4, &[("\x7f", "\x08 \x08")]);
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nada@srv:~$ ")]);
    evts.push(cmd(6, "813", None));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Collage de deux lignes à l'invite du code : `813\rls\r`.
#[test]
fn collage_de_deux_lignes_a_l_invite() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    evts.push(collage(4, "813\rls\r"));
    evts.push(sortie(
        4,
        "813\r\nOK\r\nada@srv:~$ ls\r\nfichier\r\nada@srv:~$ ",
    ));
    evts.push(cmd(6, "813", None));
    evts.push(cmd(6, "ls", None));
    taper(&mut evts, 7, "pwd");
    evts.push(cmd(8, "pwd", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Flèche haut (rappel d'historique readline) puis Entrée à l'invite
/// d'un code, après un premier essai `813` dans une autre commande.
#[test]
fn rappel_d_historique_a_l_invite() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(&mut evts, 4, &[("9", "9"), ("\x1b[A", "\x08813")]);
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nada@srv:~$ ")]);
    evts.push(cmd(6, "813", None));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Variantes OSC 133 (la sortie de `./deploy.sh` montre `PIN: …`).
fn tour3_osc(frappes: &[(&str, &str)], invite_secrete: &str) -> SessionEtapes {
    let mut evts = vec![sortie(0, "\x1b]133;A\x07ada@srv:~$ \x1b]133;B\x07")];
    taper(&mut evts, 1, "./deploy.sh");
    evts.push(cmd(2, "./deploy.sh", None));
    evts.push(sortie(2, "\x1b]133;C\x07"));
    evts.push(sortie(3, invite_secrete));
    taper_saisie(&mut evts, 4, frappes);
    evts.push(entree(5, "\r"));
    evts.push(sortie(5, "\r\nOK\r\n\x1b]133;D;0\x07"));
    evts.push(sortie(5, "\x1b]133;A\x07ada@srv:~$ \x1b]133;B\x07"));
    taper(&mut evts, 6, "ls");
    evts.push(cmd(7, "ls", None));
    evts.push(sortie(7, "\x1b]133;C\x07fichier\r\n\x1b]133;D;0\x07"));
    etapes(&session(evts))
}

#[test]
fn osc_133_et_transposition() {
    let s = tour3_osc(
        &[("8", "8"), ("3", "3"), ("1", "1"), ("\x14", "\x08\x0813")],
        "PIN: ",
    );
    jamais_garde(&s, "813");
}

#[test]
fn osc_133_et_rappel_ctrl_y() {
    let s = tour3_osc(
        &[
            ("8", "8"),
            ("1", "1"),
            ("3", "3"),
            ("\x17", "\x08\x08\x08   \x08\x08\x08"),
            ("x", "x"),
            ("\x19", "813"),
        ],
        "PIN: ",
    );
    jamais_garde(&s, "813");
}

#[test]
fn osc_133_et_alt_retour_arriere() {
    let mut f: Vec<(String, String)> = "Tr0ub4dor xyz"
        .chars()
        .map(|c| (c.to_string(), c.to_string()))
        .collect();
    f.push(("\x1b\x7f".into(), "\x08\x08\x08   \x08\x08\x08".into()));
    let r: Vec<(&str, &str)> = f.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let s = tour3_osc(&r, "Password: ");
    jamais_garde(&s, "Tr0ub4dor");
}

#[test]
fn osc_133_et_rappel_d_historique() {
    let s = tour3_osc(&[("9", "9"), ("\x1b[A", "\x08813")], "PIN: ");
    jamais_garde(&s, "813");
}

#[test]
fn osc_133_et_completion_par_tab() {
    let s = tour3_osc(&[("8", "8"), ("1", "1"), ("\t", "3 ")], "PIN: ");
    jamais_garde(&s, "813");
}

#[test]
fn leurre_de_deux_texte_connu_en_retard() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[
            ("8", "8"),
            ("1", "1"),
            ("3", "3"),
            ("5", "5"),
            ("\x7f", "\x08 \x08"),
        ],
    );
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nConfirmer [13]: ")]);
    taper_saisie(
        &mut evts,
        6,
        &[("1", "1"), ("3", "3"), ("\r", "\r\nada@srv:~$ ")],
    );
    evts.push(cmd(6, "813", None));
    evts.push(cmd(6, "13", None));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

#[test]
fn une_invite_abandonnee_ne_deborde_pas() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "sudo -k ls");
    evts.push(cmd(2, "sudo -k ls", None));
    evts.push(sortie(3, "[sudo] password for ada: "));
    taper_saisie(
        &mut evts,
        4,
        &[
            ("a", ""),
            ("b", ""),
            ("c", ""),
            ("\x03", "^C\r\nada@srv:~$ "),
        ],
    );
    taper(&mut evts, 5, "uptime");
    evts.push(cmd(6, "uptime", None));
    evts.push(sortie(6, " 10:00 up 3 days\r\nada@srv:~$ "));
    taper(&mut evts, 7, "uptime");
    evts.push(cmd(8, "uptime", None));
    let s = etapes(&session(evts));
    // Une invite abandonnée (Ctrl+C) ne déborde pas sur la ligne suivante :
    // les deux `uptime` restent.
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| (e.commande.as_deref().unwrap_or(""), e.retiree_secret))
            .collect::<Vec<_>>(),
        [("sudo -k ls", false), ("uptime", false), ("uptime", false)]
    );
}

/// Deux lignes identiques parmi les candidates. La première porte un secret
/// injecté (`Zx9`), la seconde est retapée à la main. La `cmd` de la première
/// arrive après la seconde : seule la plus récente fait ses frappes, mais
/// chaque ligne qui termine la commande est vérifiée, et la première la fait
/// retirer.
#[test]
fn deux_lignes_identiques_sont_verifiees_toutes_les_deux() {
    let mut evts = vec![invite()];
    for c in "mysql -p".chars() {
        evts.push(entree(1, &c.to_string()));
        evts.push(sortie(1, &c.to_string()));
    }
    evts.push(entree(2, "Zx9"));
    evts.push(secret(PlageSecrete {
        from_seq: 8,
        from_byte: 0,
        to_byte: 3,
        origine: OrigineSecret::Injected,
    }));
    evts.push(sortie(2, "Zx9"));
    for c in [" ", "b", "\r"] {
        evts.push(entree(3, c));
        evts.push(sortie(
            3,
            if c == "\r" {
                "\r\nERROR\r\nada@srv:~$ "
            } else {
                c
            },
        ));
    }
    for c in "mysql -pZx9 b".chars() {
        evts.push(entree(4, &c.to_string()));
        evts.push(sortie(4, &c.to_string()));
    }
    evts.push(entree(4, "\r"));
    evts.push(sortie(4, "\r\nERROR\r\n"));
    evts.push(cmd(5, "mysql -pZx9 b", None));
    evts.push(cmd(5, "mysql -pZx9 b", None));
    let s = etapes(&session(evts));
    assert!(s.etapes.iter().all(|e| e.retiree_secret), "{:?}", s.etapes);
}

// ---- Commandes notées en retard, échos tardifs et touches de contrôle ----

/// Comme `fleche_cmd_en_retard_et_leurre_de_deux`, mais la `cmd`
/// de `./pin.sh` arrive après l'Entrée du code, derrière un leurre `13`
/// tapé à la confirmation. `juste_avant` part de la ligne rapprochée de la
/// `cmd` précédente, et non de la dernière Entrée vue avant elle.
#[test]
fn la_cmd_de_l_invite_notee_apres_l_entree_du_code_ne_le_garde_pas() {
    for edition in [("\x1b[D", "\x08"), ("\x14", "\x08\x0813")] {
        let mut evts = vec![invite()];
        taper(&mut evts, 1, "./pin.sh");
        evts.push(sortie(3, "PIN: "));
        if edition.0 == "\x14" {
            taper_saisie(&mut evts, 4, &[("8", "8"), ("3", "3"), ("1", "1"), edition]);
        } else {
            taper_saisie(
                &mut evts,
                4,
                &[("8", "8"), ("3", "3"), edition, ("1", "13\x08")],
            );
        }
        taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nConfirmer [13]: ")]);
        evts.push(cmd(2, "./pin.sh", None));
        taper_saisie(
            &mut evts,
            6,
            &[("1", "1"), ("3", "3"), ("\r", "\r\nada@srv:~$ ")],
        );
        evts.push(cmd(6, "813", None));
        evts.push(cmd(6, "13", None));
        taper(&mut evts, 7, "ls");
        evts.push(cmd(8, "ls", None));
        let s = etapes(&session(evts));
        jamais_garde(&s, "813");
        assert!(gardee(&s, "ls"), "{:?}", s.etapes);
    }
}

/// Les trois `cmd` en retard derrière
/// le leurre.
#[test]
fn trois_cmd_en_retard_derriere_le_leurre_ne_gardent_pas_le_code() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[("8", "8"), ("3", "3"), ("1", "1"), ("\x14", "\x08\x0813")],
    );
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nConfirmer [13]: ")]);
    taper_saisie(
        &mut evts,
        6,
        &[("1", "1"), ("3", "3"), ("\r", "\r\nada@srv:~$ ")],
    );
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(cmd(6, "813", None));
    evts.push(cmd(6, "13", None));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
    assert!(gardee(&s, "ls"), "{:?}", s.etapes);
}

/// Comme `la_cmd_de_l_invite_notee_apres_l_entree_du_code_ne_le_garde_pas`,
/// `./pin.sh` rappelée de l'historique (↑) : sa ligne a un texte vide,
/// elle retombe sur le repli, et ses frappes vont jusqu'au leurre `13`.
/// La commande suivante, `813`, doit voir le code dans ce qui a été tapé
/// juste avant elle : après la première ligne de ces frappes, et non après
/// leur dernière Entrée.
#[test]
fn une_cmd_rappelee_de_l_historique_derriere_le_leurre_ne_garde_pas_le_code() {
    let mut evts = vec![invite()];
    taper_saisie(&mut evts, 1, &[("\x1b[A", "./pin.sh"), ("\r", "\r\n")]);
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[("8", "8"), ("3", "3"), ("1", "1"), ("\x14", "\x08\x0813")],
    );
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nConfirmer [13]: ")]);
    taper_saisie(
        &mut evts,
        6,
        &[("1", "1"), ("3", "3"), ("\r", "\r\nada@srv:~$ ")],
    );
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(cmd(6, "813", None));
    evts.push(cmd(6, "13", None));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
    assert!(gardee(&s, "ls"), "{:?}", s.etapes);
}

/// Sans leurre, `cmd` de l'invite après l'Entrée du code : fermé, et
/// doit le rester.
#[test]
fn sans_leurre_la_cmd_de_l_invite_apres_l_entree_reste_fermee() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[("8", "8"), ("3", "3"), ("1", "1"), ("\x14", "\x08\x0813")],
    );
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nada@srv:~$ ")]);
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(cmd(6, "813", None));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Retrait volontairement excessif (fermé par défaut) :
/// un secret d'un caractère (`y` tapé sans écho) retire les commandes notées
/// ensuite qui finissent par lui (règle 3 sur la commande, depuis la ligne
/// de la commande précédente) ; les autres restent. Si ce test change, la
/// règle a changé : le dire dans le module.
#[test]
fn un_secret_d_un_caractere_retire_les_commandes_qui_finissent_par_lui() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./ask.sh");
    evts.push(cmd(2, "./ask.sh", None));
    evts.push(sortie(2, "Continuer ? "));
    evts.push(entree(3, "y"));
    evts.push(entree(3, "\r"));
    evts.push(sortie(3, "\r\nada@srv:~$ "));
    taper(&mut evts, 4, "ls");
    evts.push(cmd(4, "ls", None));
    evts.push(sortie(4, "fichier\r\nada@srv:~$ "));
    taper(&mut evts, 5, "python3 app.py");
    evts.push(cmd(5, "python3 app.py", None));
    evts.push(sortie(5, "ok\r\nada@srv:~$ "));
    let s = etapes(&session(evts));
    assert!(gardee(&s, "ls"), "{:?}", s.etapes);
    assert!(!gardee(&s, "python3 app.py"), "{:?}", s.etapes);
}

/// Retrait volontairement excessif (fermé par défaut) :
/// mot de passe `sudo` complété par Tab (texte inconnu), puis une appli plein
/// écran qui n'écrit aucun retour à la ligne sur plus de 4 Kio. La zone
/// d'écho ne trouve pas sa ligne dans la borne et court jusqu'à la fin du
/// journal : les commandes suivantes partent, faute de savoir où l'écho
/// s'est arrêté (fermé par défaut).
#[test]
fn une_appli_plein_ecran_apres_un_secret_inconnu_retire_la_suite() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "sudo -k htop");
    evts.push(cmd(2, "sudo -k htop", None));
    evts.push(sortie(2, "[sudo] password for ada: "));
    for c in ["h", "u", "n", "\t", "2"] {
        evts.push(entree(3, c));
    }
    evts.push(entree(3, "\r"));
    evts.push(sortie(3, "\r\n"));
    for k in 0..200 {
        evts.push(sortie(
            4,
            &format!("\x1b[{};1H\x1b[7mCPU 42% ligne {k}", k % 40 + 1),
        ));
    }
    evts.push(entree(5, "\x03"));
    evts.push(sortie(5, "\x1b[?1049l\r\nada@srv:~$ "));
    taper(&mut evts, 6, "ls");
    evts.push(cmd(6, "ls", None));
    evts.push(sortie(6, "fichier\r\nada@srv:~$ "));
    taper(&mut evts, 7, "pwd");
    evts.push(cmd(7, "pwd", None));
    evts.push(sortie(7, "/home\r\nada@srv:~$ "));
    let s = etapes(&session(evts));
    assert!(!gardee(&s, "ls") && !gardee(&s, "pwd"), "{:?}", s.etapes);
}

/// Intégration du shell, marqueurs OSC 133 coupés entre deux `out`,
/// programme en mode brut qui ne renvoie pas la ligne : l'écho `PIN: 813`
/// reste sur la ligne que `finir` garde. Jugé `out` par `out`,
/// `peut_montrer` ne verrait aucune clôture.
#[test]
fn un_marqueur_osc_coupe_entre_deux_sorties_ne_garde_pas_le_code() {
    let mut evts = vec![sortie(0, "\x1b]133;A\x07ada@srv:~$ \x1b]133;B\x07")];
    taper(&mut evts, 1, "./deploy.sh");
    evts.push(cmd(2, "./deploy.sh", None));
    evts.push(sortie(2, "\x1b]133;C\x07"));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[("8", "8"), ("3", "3"), ("1", "1"), ("\x14", "\x08\x0813")],
    );
    evts.push(entree(5, "\r"));
    evts.push(sortie(5, "\x1b"));
    evts.push(sortie(5, "]133;D;0\x07\x1b"));
    evts.push(sortie(5, "]133;A\x07ada@srv:~$ \x1b"));
    evts.push(sortie(5, "]133;B\x07"));
    taper(&mut evts, 6, "ls");
    evts.push(cmd(7, "ls", None));
    evts.push(sortie(7, "\x1b]133;C\x07fichier\r\n\x1b]133;D;0\x07"));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Ctrl+R tapé avant la première frappe imprimable, donc hors de la
/// plage : la liste blanche doit regarder la ligne depuis son début, pas
/// depuis celui du secret, car l'écran montre `PIN: 813`.
#[test]
fn une_recherche_ctrl_r_avant_le_secret_rend_son_texte_inconnu() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[
            ("\x12", "\r(reverse-i-search)`': "),
            ("8", "\x08\x08\x088': 813"),
            ("\r", "\r\x1b[KPIN: 813\r\nOK\r\nada@srv:~$ "),
        ],
    );
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Ctrl+D au milieu d'une ligne du shell (readline efface vers
/// l'avant, ne clôt pas) après un secret injecté court. Compté comme une
/// fin, il ferait de `mysql -pZx9` et ` base` deux lignes, et
/// `mysql -pZx9 base` resterait gardée.
#[test]
fn un_ctrl_d_au_milieu_d_une_ligne_ne_la_coupe_pas() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "id");
    evts.push(cmd(2, "id", None));
    evts.push(invite());
    for c in "mysql -p".chars() {
        evts.push(entree(3, &c.to_string()));
        evts.push(sortie(3, &c.to_string()));
    }
    evts.push(entree(4, "Zx9"));
    evts.push(secret(PlageSecrete {
        from_seq: 11,
        from_byte: 0,
        to_byte: 3,
        origine: OrigineSecret::Injected,
    }));
    evts.push(sortie(4, "Zx9"));
    evts.push(entree(5, "\x04"));
    for c in [" ", "b", "a", "s", "e"] {
        evts.push(entree(5, c));
        evts.push(sortie(5, c));
    }
    evts.push(entree(5, "\r"));
    evts.push(sortie(5, "\r\nmysql> "));
    evts.push(cmd(6, "mysql -pZx9 base", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "Zx9");
    assert!(gardee(&s, "id"), "{:?}", s.etapes);
}

/// Code court tapé en écho à une invite,
/// puis abandonné par Ctrl+C : l'écran montre `PIN: 813^C`, qui ne finit
/// plus par le secret.
#[test]
fn un_code_court_abandonne_par_ctrl_c_ne_reste_pas_dans_la_sortie() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[
            ("8", "8"),
            ("1", "1"),
            ("3", "3"),
            ("\x03", "^C\r\nada@srv:~$ "),
        ],
    );
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
    assert!(gardee(&s, "ls"), "{:?}", s.etapes);
}

/// L'écho d'un secret au texte inconnu se clôt
/// après plus de 4 Kio de sortie sans retour à la ligne. La zone d'écho qui
/// ne trouve pas sa ligne dans la borne court jusqu'à la fin du journal ;
/// arrêtée à la borne, elle laisserait l'écho `PIN: 813` dans l'étape.
#[test]
fn un_echo_inconnu_clos_au_dela_de_4_kio_reste_dans_la_zone() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[("8", "8"), ("3", "3"), ("1", "1"), ("\x14", "\x08\x0813")],
    );
    evts.push(entree(5, "\r"));
    for _ in 0..600 {
        evts.push(sortie(5, "\x1b[1m\x1b[0m"));
    }
    evts.push(sortie(5, "\r\nOK\r\nada@srv:~$ "));
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Une ligne de plus de 64 Kio (`JUSQU_A_L_ENTREE_MAX`)
/// est lue tronquée, sans sa fin. Ici `8135`, puis 70 000 `a`, puis
/// 70 001 Retour arrière : l'écran montre `PIN: 813`, le texte calculé sur
/// la ligne tronquée est `8135aaa…`. Une ligne sans sa fin est inconnue.
#[test]
fn une_ligne_tronquee_sans_sa_fin_rend_le_texte_inconnu() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[("8", "8"), ("1", "1"), ("3", "3"), ("5", "5")],
    );
    evts.push(entree(4, &"a".repeat(70_000)));
    evts.push(sortie(4, &"a".repeat(70_000)));
    evts.push(entree(4, &"\x7f".repeat(70_001)));
    evts.push(sortie(4, &"\x08 \x08".repeat(70_001)));
    taper_saisie(&mut evts, 5, &[("\r", "\r\nOK\r\nada@srv:~$ ")]);
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
    // `ls`, notée juste après le secret inconnu, part aussi : retrait
    // volontairement excessif, décrit dans le module (on ne sait pas quelle
    // `cmd` est la ligne du code).
    assert!(s.etapes.iter().all(|e| e.retiree_secret), "{:?}", s.etapes);
}

// ---- Échos de contrôle et commandes retapées ----

/// Code court, espace, puis Ctrl+C : l'écran montre `PIN: 813 ^C`.
/// L'écho de contrôle peut être séparé du secret par des espaces.
#[test]
fn un_espace_avant_l_echo_de_ctrl_c_ne_garde_pas_le_code() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[
            ("8", "8"),
            ("1", "1"),
            ("3", "3"),
            (" ", " "),
            ("\x03", "^C\r\nada@srv:~$ "),
        ],
    );
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
    assert!(gardee(&s, "ls"), "{:?}", s.etapes);
}

/// Comme le test précédent, l'écho `^C` précédé d'un `ESC[0m`,
/// au rendu identique.
#[test]
fn un_sgr_avant_l_echo_de_ctrl_c_ne_garde_pas_le_code() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[
            ("8", "8"),
            ("1", "1"),
            ("3", "3"),
            ("\x03", "\x1b[0m^C\r\nada@srv:~$ "),
        ],
    );
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Le secret `121`, derrière `12` déjà affiché par le programme, s'écrit
/// `PIN: 12121^C`. `match_indices` ne voit pas les occurrences qui se
/// chevauchent : seule `121` en tête serait examinée.
#[test]
fn un_echo_de_controle_derriere_une_occurrence_chevauchante_est_vu() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    evts.push(sortie(3, "12"));
    taper_saisie(&mut evts, 4, &[("1", "1"), ("2", "2"), ("1", "1")]);
    evts.push(secret(PlageSecrete {
        from_seq: 9,
        from_byte: 0,
        to_byte: 3,
        origine: OrigineSecret::Injected,
    }));
    taper_saisie(&mut evts, 5, &[("\x03", "^C\r\nada@srv:~$ ")]);
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "12121");
}

/// Comme `la_cmd_de_l_invite_notee_apres_l_entree_du_code_ne_le_garde_pas`,
/// mais `./pin.sh` retapée après l'échec avant que les `cmd`
/// arrivent. Si ce qui suit la ligne partait de la plus récente des deux
/// lignes identiques, le code, tapé entre les deux, ne serait plus « juste
/// avant » `813`.
#[test]
fn une_commande_retapee_avant_les_cmd_ne_garde_pas_le_code() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[("8", "8"), ("3", "3"), ("1", "1"), ("\x14", "\x08\x0813")],
    );
    taper_saisie(&mut evts, 5, &[("\r", "\r\nFaux\r\nada@srv:~$ ")]);
    for c in "./pin.sh".chars() {
        evts.push(entree(6, &c.to_string()));
        evts.push(sortie(6, &c.to_string()));
    }
    evts.push(entree(6, "\r"));
    evts.push(sortie(6, "\r\nPIN: "));
    evts.push(cmd(6, "./pin.sh", None));
    evts.push(cmd(6, "813", None));
    evts.push(cmd(6, "./pin.sh", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
}

/// Ctrl+D au milieu d'une invite de code
/// (mode canonique), puis Entrée.
#[test]
fn un_ctrl_d_au_milieu_d_une_invite_ne_garde_pas_le_code() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "./pin.sh");
    evts.push(cmd(2, "./pin.sh", None));
    evts.push(sortie(3, "PIN: "));
    taper_saisie(
        &mut evts,
        4,
        &[
            ("8", "8"),
            ("1", "1"),
            ("\x04", ""),
            ("3", "3"),
            ("\r", "\r\nOK\r\nada@srv:~$ "),
        ],
    );
    taper(&mut evts, 7, "ls");
    evts.push(cmd(8, "ls", None));
    let s = etapes(&session(evts));
    jamais_garde(&s, "813");
    jamais_garde(&s, "81");
}

/// Mesure : 5 000 commandes, 50 secrets au texte
/// inconnu. À lancer en release : `cargo test -p avash --release --lib
/// mesure_ -- --ignored --nocapture`.
#[test]
#[ignore = "mesure de coût, à lancer à la main en release"]
fn mesure_cout_de_5000_commandes_et_50_secrets_inconnus() {
    for (nom, plein_ecran) in [("zone bornee", false), ("zone jusqu'a la fin", true)] {
        let mut evts = vec![invite()];
        let bloc = "x".repeat(60) + "\r\n";
        let mut t = 1;
        for k in 0..5000 {
            let c = format!("cmd{k}");
            taper(&mut evts, t, &c);
            evts.push(cmd(t, &c, None));
            if k % 100 == 50 {
                evts.push(sortie(t, "[sudo] password for ada: "));
                for c in ["h", "u", "n", "\t", "2"] {
                    evts.push(entree(t, c));
                }
                evts.push(entree(t, "\r"));
                if plein_ecran {
                    for j in 0..2000 {
                        evts.push(sortie(t, &format!("\x1b[{};1H\x1b[7mCPU {j}", j % 40 + 1)));
                    }
                    evts.push(entree(t, "q"));
                    evts.push(sortie(t, "\x1b[?1049l\r\nada@srv:~$ "));
                    t += 1;
                    continue;
                }
                evts.push(sortie(t, "\r\n"));
            }
            for _ in 0..30 {
                evts.push(sortie(t, &bloc));
            }
            evts.push(sortie(t, "ada@srv:~$ "));
            t += 1;
        }
        let octets: usize = evts
            .iter()
            .map(|e| match e {
                Evenement::Out { data, .. } => data.len(),
                _ => 0,
            })
            .sum();
        let debut = std::time::Instant::now();
        let s = etapes(&session(evts));
        eprintln!(
            "{nom} : {} étapes, {} Mo de sortie, {} retirées, {:?}",
            s.etapes.len(),
            octets / 1_000_000,
            s.etapes.iter().filter(|e| e.retiree_secret).count(),
            debut.elapsed()
        );
    }
}

/// Mesure du pire cas : une longue fenêtre sans retour à la ligne (appli plein
/// écran), puis 50 secrets inconnus tapés dedans sans `cmd`.
#[test]
#[ignore = "mesure de coût, à lancer à la main en release"]
fn mesure_pire_cas_d_une_longue_fenetre_sans_retour() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "tmux");
    evts.push(cmd(1, "tmux", None));
    let mut octets = 0;
    for k in 0..50 {
        for j in 0..4000 {
            let o = format!("\x1b[{};1H\x1b[7mCPU {j} {}", j % 40 + 1, "y".repeat(40));
            octets += o.len();
            evts.push(sortie(2, &o));
        }
        evts.push(sortie(2, "[sudo] password for ada: "));
        for c in ["h", "u", "n", "\t", "2"] {
            evts.push(entree(2, c));
        }
        evts.push(entree(2, "\r"));
        let _ = k;
    }
    taper(&mut evts, 3, "ls");
    evts.push(cmd(3, "ls", None));
    let debut = std::time::Instant::now();
    let s = etapes(&session(evts));
    eprintln!(
        "pire cas : {} Mo, {} étapes, {:?}",
        octets / 1_000_000,
        s.etapes.len(),
        debut.elapsed()
    );
}

/// Le sshd de Windows passe par `ConPTY`, qui demande les signalements de
/// focus (`ESC[?1004h`) : la page répond `ESC[I` et `ESC[O`. Non avalés par
/// le repérage des secrets, ils passeraient pour tapés, la ligne suivante ne
/// reviendrait plus en écho telle quelle et partirait en secret au texte
/// inconnu, emportant la commande notée ensuite.
#[test]
fn les_signalements_de_focus_ne_sont_pas_des_frappes() {
    let ouverte = "echo ouverte-42";
    let evts = vec![
        sortie(1, "\x1b[?1004hPS C:\\> "),
        entree(2, "\x1b[I"),
        entree(3, "exec env HOME=/ bash"),
        entree(4, "\r"),
        sortie(5, "exec env HOME=/ bash\r\n"),
        cmd(6, "exec env HOME=/ bash", None),
        sortie(7, "> "),
        entree(8, "\x1b[O"),
        entree(9, "\x1b[I"),
        entree(10, ouverte),
        entree(11, "\r"),
        sortie(12, "echo ouverte-42\r\nouverte-42\r\n> "),
        cmd(13, ouverte, None),
        entree(14, "\x1b[O"),
    ];
    let s = etapes(&session(evts.clone()));
    assert_eq!(
        commandes(&s),
        [Some("exec env HOME=/ bash"), Some(ouverte)],
        "{:?}",
        s.etapes
    );
    assert!(s.etapes.iter().all(|e| !e.retiree_secret), "{:?}", s.etapes);
    assert_eq!(plages_recalculees(&evts), vec![]);
}

/// Octets écrits par `ConPTY` sous Windows. Une commande tapée avant la fin
/// de PS0 voit l'écho de PS0 avant le sien : en avance sur son écho, elle est
/// retirée (fermé par défaut, faux positif voulu de `SECURITY.md`). Tapée
/// après la fin de PS0, elle est gardée, même repeinte par `ConPTY` (`>`,
/// `ESC[K`, `ESC[1C` au lieu de l'espace).
#[test]
fn la_sortie_conpty_de_l_executeur_garde_une_commande_tapee_a_son_tour() {
    const AVANT_PS0: &str = "\x1b[?2004l\r\n\x1b[?2004h\x1b[32m\r\nada@srv \x1b[35mUCRT64 \x1b[33m/c/Users/ada\x1b[m\r\n$ ";
    const APRES_PS0: &str = "\x1b[?2004l\x1b[?2004h\r\npret\r\n";
    const INVITE: &str = "\x1b]133;D;0\x07>\x1b[K\x1b[1C";
    const ECHO: &str = "\x1b[?2004lecho ouverte-42\r\n";
    const FIN: &str = "\x1b]133;C\x07\x1b[?2004houverte-42\r\n\x1b]133;D;0\x07>\x1b[K\x1b[1C";
    const PS0: &str = "PS0='\\e]$[7*19];C\\a'; PS1='\\[\\e]$[7*19];D;$?\\a\\]> '; echo pret";
    let ouverte = "echo ouverte-42";
    let rejouer = |en_avance: bool| {
        let mut e = vec![
            sortie(1, "\x1b[?1004h$ "),
            entree(2, "\x1b[I"),
            entree(3, "exec env HOME=/ bash"),
            sortie(4, "exec env HOME=/ bash"),
            entree(5, "\r"),
            sortie(6, AVANT_PS0),
            cmd(7, "exec env HOME=/ bash", None),
            entree(8, PS0),
            sortie(9, PS0),
            entree(10, "\r"),
        ];
        if en_avance {
            e.extend([entree(11, ouverte), entree(12, "\r"), sortie(13, APRES_PS0)]);
        } else {
            e.extend([sortie(11, APRES_PS0), entree(12, ouverte), entree(13, "\r")]);
        }
        e.extend([
            sortie(14, INVITE),
            code(15, 0),
            sortie(16, ECHO),
            sortie(17, FIN),
            cmd(18, ouverte, None),
            code(19, 0),
            entree(20, "\x1b[O"),
        ]);
        etapes(&session(e))
    };
    let a_son_tour = rejouer(false);
    assert_eq!(
        commandes(&a_son_tour),
        [Some("exec env HOME=/ bash"), Some(ouverte)],
        "{:?}",
        a_son_tour.etapes
    );
    assert!(
        a_son_tour.etapes.iter().all(|e| !e.retiree_secret),
        "{:?}",
        a_son_tour.etapes
    );
    let en_avance = rejouer(true);
    assert!(
        en_avance.etapes[1].retiree_secret,
        "tapée avant la fin de PS0, la ligne reste retirée : {:?}",
        en_avance.etapes
    );
    assert!(
        !en_avance.etapes[0].retiree_secret,
        "{:?}",
        en_avance.etapes
    );
}

/// Sans marqueur, une vraie sortie dont la première ligne finit par le nom
/// de la commande (`ls` qui affiche `tools`) reste : seul l'écho de la
/// commande, repeint par `ConPTY` ou revenu en retard, est retiré.
#[test]
fn sans_marqueur_une_sortie_qui_finit_par_le_nom_de_la_commande_reste() {
    for (commande, sortie_vraie) in [
        ("ls", "docs  src  tools"),
        (
            "id",
            "uid=1000(ada) gid=1000(ada) groups=1000(ada),27(sudo),4(id",
        ),
        ("ls", "models  urls"),
    ] {
        let mut evts = vec![invite()];
        taper(&mut evts, 10, commande);
        evts.push(sortie(11, &format!("{sortie_vraie}\r\n")));
        evts.push(cmd(12, commande, None));
        evts.push(code(13, 0));
        evts.push(invite());
        let s = etapes(&session(evts));
        assert_eq!(s.etapes[0].sortie, [sortie_vraie], "{commande}");
    }
    // L'écho revenu d'un bloc après l'Entrée, lui, part.
    let evts = vec![
        invite(),
        entree(10, "ls\r"),
        sortie(11, "ls\r\ndocs  src  tools\r\n"),
        cmd(12, "ls", None),
        invite(),
    ];
    assert_eq!(
        etapes(&session(evts)).etapes[0].sortie,
        ["docs  src  tools"]
    );
}

/// PowerShell (`PSReadLine`) repeint la ligne à chaque frappe : l'écho revient
/// fait de débuts de la commande collés, puis de la commande entière
/// (`echo maison-17echo maison-1797echo maison-179709`). Cet écho part, même
/// sans repeint de `ConPTY` en tête de fenêtre ; une vraie sortie qui ne
/// finit par la commande qu'après un autre texte reste.
#[test]
fn l_echo_repeint_frappe_par_frappe_est_retire() {
    let commande = "echo maison-179709";
    let echo = "echo maison-17echo maison-1797echo maison-179709";
    let mut evts = vec![invite()];
    taper(&mut evts, 10, commande);
    evts.push(sortie(11, &format!("{echo}\r\nmaison-179709\r\n")));
    evts.push(cmd(12, commande, None));
    evts.push(code(13, 0));
    evts.push(invite());
    assert_eq!(etapes(&session(evts)).etapes[0].sortie, ["maison-179709"]);
    // Un texte étranger avant la commande : ce n'est pas un écho.
    let vraie = "bonjour echo maison-179709";
    let mut evts = vec![invite()];
    taper(&mut evts, 10, commande);
    evts.push(sortie(11, &format!("{vraie}\r\n")));
    evts.push(cmd(12, commande, None));
    evts.push(code(13, 0));
    evts.push(invite());
    assert_eq!(etapes(&session(evts)).etapes[0].sortie, [vraie]);
}

/// Une sortie distante qui place le curseur loin à chaque ligne
/// (`CSI 4096 G`, 9 octets) ne fait pas allouer 4 096 caractères par ligne :
/// ce qui est rendu reste proportionnel à ce qui a été reçu.
#[test]
fn une_sortie_qui_place_le_curseur_loin_a_chaque_ligne_reste_bornee() {
    let brut = "\x1b[4096Gx\n".repeat(20_000);
    let (lignes, styles) = super::modele::lignes_stylees(&brut);
    let caracteres: usize = lignes.iter().map(|l| l.chars().count()).sum();
    let styles: usize = styles.iter().map(Vec::len).sum();
    assert!(
        caracteres < 16 * brut.len() / 10 && styles < 16 * brut.len() / 10,
        "{caracteres} caractères et {styles} styles rendus pour {} octets reçus",
        brut.len()
    );
    // Même borne par le chemin d'une étape.
    let mut evts = vec![invite()];
    taper(&mut evts, 10, "cat piege");
    evts.push(sortie(11, &brut));
    evts.push(cmd(12, "cat piege", None));
    evts.push(invite());
    let s = etapes(&session(evts));
    let rendus: usize = s.etapes[0].sortie.iter().map(String::len).sum();
    assert!(
        rendus < 2 * brut.len(),
        "{rendus} octets rendus pour {}",
        brut.len()
    );
    // Un déplacement isolé reste rendu à sa colonne.
    let (une, _) = super::modele::lignes_stylees("a\x1b[20Gb\n");
    assert_eq!(une, [format!("a{}b", " ".repeat(18))]);
}

/// Journaux écrits avant que le front ne remette les notes dans l'ordre : le
/// code d'une commande brève (`C`, sortie et `D` dans un même bloc) a pu être
/// noté juste avant sa `cmd`. Sans commande qui attende encore son code, il
/// revient à la `cmd` qui le suit aussitôt, au lieu d'être perdu.
#[test]
fn un_exit_note_juste_avant_sa_cmd_lui_revient() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "make");
    evts.push(sortie(2, "\x1b]133;C\x07erreur\r\n\x1b]133;D;2\x07"));
    evts.push(code(3, 2));
    evts.push(cmd(3, "make", None));
    evts.push(invite());
    taper(&mut evts, 5, "ls");
    evts.push(cmd(6, "ls", None));
    evts.push(code(7, 0));
    evts.push(invite());
    let s = etapes(&session(evts));
    let codes: Vec<Option<i32>> = s.etapes.iter().map(|e| e.code).collect();
    assert_eq!(codes, [Some(2), Some(0)]);
}

/// Un `secret` qui dit sa saisie retirée du journal (`removed`).
fn secret_retire(p: PlageSecrete) -> Evenement {
    Evenement::Secret {
        t: 0,
        from_seq: p.from_seq,
        from_byte: p.from_byte,
        to_byte: p.to_byte,
        origin: p.origine,
        removed: true,
        not_shown: false,
    }
}

/// Le même, noté une seconde fois : l'écriture a jugé que l'écran n'a pas
/// montré la saisie (`not_shown`).
fn secret_non_montre(p: PlageSecrete) -> Evenement {
    Evenement::Secret {
        t: 0,
        from_seq: p.from_seq,
        from_byte: p.from_byte,
        to_byte: p.to_byte,
        origin: p.origine,
        removed: true,
        not_shown: true,
    }
}

/// Un mot de passe tapé à `sudo`, puis une commande : le journal tel que la
/// retenue des frappes le rend à la relecture (`retire`, le remplissage à la
/// place de la saisie), ou tel qu'il s'écrivait avant, texte marqué.
fn sudo_puis_une_commande(retire: bool) -> Vec<Evenement> {
    let plage = PlageSecrete {
        from_seq: 8,
        from_byte: 0,
        to_byte: 7,
        origine: OrigineSecret::Prompt,
    };
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "sudo -v");
    evts.push(cmd(2, "sudo -v", None));
    evts.push(sortie(2, "[sudo] password for ada: "));
    if retire {
        evts.push(entree(3, "*******\r"));
        evts.push(secret_retire(plage));
    } else {
        evts.push(entree(3, "hunter2\r"));
        evts.push(secret(plage));
    }
    evts.push(sortie(4, "\r\n"));
    evts.push(invite());
    taper(&mut evts, 5, "uptime");
    evts.push(sortie(6, " 14:30 up 3 days\r\n"));
    evts.push(cmd(7, "uptime", None));
    evts
}

/// Une saisie retirée du journal n'a plus de texte : l'audit n'en reçoit que
/// la longueur, et rien de ce que le modèle rend ne porte le remplissage
/// comme un secret à chercher (une sortie qui montre des étoiles reste).
#[test]
fn une_saisie_retiree_n_a_plus_de_texte_et_dit_sa_longueur() {
    let mut evts = sudo_puis_une_commande(true);
    evts.push(invite());
    taper(&mut evts, 8, "echo ok");
    evts.push(sortie(9, "******* ok\r\n"));
    evts.push(cmd(10, "echo ok", None));
    let s = etapes(&session(evts));
    assert_eq!(s.saisies_secretes.len(), 1, "{:?}", s.saisies_secretes);
    let saisie = &s.saisies_secretes[0];
    assert!(saisie.texte.is_empty(), "{saisie:?}");
    assert_eq!(saisie.retires, Some(7));
    assert_eq!(saisie.origine, OrigineSecret::Prompt);
    // Le remplissage n'est pas un texte de secret : la commande qui montre
    // des étoiles, loin de la saisie, n'est pas retirée pour autant.
    let echo = s.etapes.last().expect("echo ok");
    assert_eq!(echo.commande.as_deref(), Some("echo ok"));
    assert!(!echo.retiree_secret, "{echo:?}");
}

/// Sans `not_shown` (l'écriture n'a pas pu dire que l'écran ne l'a pas
/// montrée : session coupée avant le jugement, saisie affichée, texte
/// inconnu), une saisie retirée est jugée comme un secret au texte inconnu,
/// et la commande notée juste après elle part des documents (règle 4, fermé
/// par défaut). Le même journal écrit avec le texte marqué la garde : la
/// relecture des journaux d'avant ne change pas.
#[test]
fn une_saisie_retiree_est_jugee_comme_un_secret_au_texte_inconnu() {
    let gardees = |evts: Vec<Evenement>| -> Vec<(Option<String>, bool)> {
        etapes(&session(evts))
            .etapes
            .iter()
            .map(|e| (e.commande.clone(), e.retiree_secret))
            .collect()
    };
    let apres = gardees(sudo_puis_une_commande(true));
    assert_eq!(apres.len(), 2, "{apres:?}");
    assert_eq!(apres[1], (Some("uptime".into()), true), "{apres:?}");
    assert_eq!(
        gardees(sudo_puis_une_commande(false)),
        [
            (Some("sudo -v".into()), false),
            (Some("uptime".into()), false)
        ]
    );
    let avant = etapes(&session(sudo_puis_une_commande(false)));
    assert_eq!(avant.saisies_secretes.len(), 1);
    assert_eq!(avant.saisies_secretes[0].texte.as_str(), "hunter2");
    assert_eq!(avant.saisies_secretes[0].retires, None);
}

/// Quand l'écriture a jugé, texte en main, que l'écran n'a pas montré la
/// saisie retirée (`not_shown`), la commande tapée après le mot de passe
/// reste, comme dans un journal qui gardait le texte.
#[test]
fn une_saisie_retiree_dite_non_montree_garde_la_commande_qui_la_suit() {
    let plage = PlageSecrete {
        from_seq: 8,
        from_byte: 0,
        to_byte: 7,
        origine: OrigineSecret::Prompt,
    };
    let mut evts = sudo_puis_une_commande(true);
    evts.push(secret_non_montre(plage));
    let s = etapes(&session(evts));
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| (e.commande.as_deref(), e.retiree_secret))
            .collect::<Vec<_>>(),
        [(Some("sudo -v"), false), (Some("uptime"), false)]
    );
    // Elle reste une saisie retirée, sans texte.
    assert_eq!(s.saisies_secretes.len(), 1);
    assert_eq!(s.saisies_secretes[0].retires, Some(7));
}

/// Même dite non montrée, une saisie retirée fait partir la commande notée
/// juste après elle quand cette commande n'est pas exactement une ligne
/// tapée, relue en clair : relevée à l'écran par l'interface, elle pourrait
/// être la saisie elle-même (`813` après `PIN: `), et son texte n'est plus là
/// pour le vérifier.
#[test]
fn la_commande_notee_apres_une_saisie_retiree_doit_etre_une_ligne_tapee() {
    let plage = PlageSecrete {
        from_seq: 0,
        from_byte: 0,
        to_byte: 3,
        origine: OrigineSecret::Prompt,
    };
    let seance = |commande: &str| {
        let mut evts = vec![sortie(0, "PIN: ")];
        evts.push(entree(1, "***\r"));
        evts.push(secret_retire(plage));
        evts.push(secret_non_montre(plage));
        evts.push(sortie(2, "\r\n"));
        evts.push(invite());
        taper(&mut evts, 3, "uptime");
        evts.push(sortie(4, " 14:30 up 3 days\r\n"));
        evts.push(cmd(5, commande, None));
        etapes(&session(evts))
    };
    // La ligne tapée ensuite, telle quelle : elle reste.
    let s = seance("uptime");
    assert!(!s.etapes[0].retiree_secret, "{:?}", s.etapes[0]);
    // Une commande que ces frappes n'expliquent pas (le relevé d'une autre
    // ligne de l'écran) : elle part.
    let s = seance("813");
    assert!(s.etapes[0].retiree_secret, "{:?}", s.etapes[0]);
    let s = seance("sudo uptime");
    assert!(s.etapes[0].retiree_secret, "{:?}", s.etapes[0]);
}

/// Une plage recalculée par le rejeu du détecteur sur le remplissage (son
/// `secret` n'a jamais été écrit, ou couvre moins) est une saisie retirée
/// elle aussi : elle touche les octets d'un `secret` `removed`.
#[test]
fn une_plage_recalculee_sur_une_saisie_retiree_n_a_pas_de_texte() {
    let mut evts = vec![sortie(0, "Code : ")];
    evts.push(entree(1, "******\r"));
    // Le `secret` écrit ne couvre que le début de la saisie.
    evts.push(secret_retire(PlageSecrete {
        from_seq: 0,
        from_byte: 0,
        to_byte: 2,
        origine: OrigineSecret::NoEcho,
    }));
    evts.push(sortie(2, "\r\nrefuse\r\n"));
    let s = etapes(&session(evts));
    assert!(s.saisies_secretes.len() >= 2, "{:?}", s.saisies_secretes);
    for saisie in &s.saisies_secretes {
        assert!(saisie.texte.is_empty(), "{saisie:?}");
        assert!(saisie.retires.is_some(), "{saisie:?}");
    }
}
