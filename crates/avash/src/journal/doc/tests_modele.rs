// Modèle d'étapes d'une session et secrets recalculés (phase 2, tâche 2).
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
        etat: Etat::Intacte,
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
        ts: "2026-11-28T14:30:12.000Z".into(),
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
    s.resume.alias = "routeur-paris".into();
    assert_eq!(etapes(&s).etapes[0].machine, "routeur-paris");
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

/// Review Focus 1 : un mot de passe tapé à `read -s`, dont le verdict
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

/// Même cas, mais la session a continué et le `secret` s'est perdu (un
/// journal abîmé, écrit avant le correctif de la phase 1) : la commande
/// suivante, dont les frappes comprennent le mot de passe, est retirée ;
/// fermé par défaut, mieux vaut une commande de trop retirée qu'un mot de
/// passe dans la procédure.
#[test]
fn une_commande_dont_les_frappes_touchent_un_secret_recalcule_est_retiree() {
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
        [(Some("read -s"), false), (Some("echo fini"), true)]
    );
    // L'audit garde la commande et son code : le modèle ne les efface pas.
    assert_eq!(s.etapes[1].code, Some(0));
}

/// Une plage enregistrée (secret injecté par Avash) compte autant qu'une
/// plage recalculée, et figure dans `plages_secretes`.
#[test]
fn une_plage_enregistree_retire_la_commande_qui_la_touche() {
    let mut evts = vec![invite()];
    // `in` 0, 1 et 2 : « s », « u », l'Entrée.
    taper(&mut evts, 1, "su");
    evts.push(cmd(2, "su", None));
    evts.push(sortie(3, "Password: "));
    // `in` 3 : le mot de passe injecté, suivi de son `secret` « injected ».
    evts.push(entree(4, "s3cr3t-Mdp"));
    let injecte = PlageSecrete {
        from_seq: 3,
        from_byte: 0,
        to_byte: 10,
        origine: OrigineSecret::Injected,
    };
    evts.push(secret(injecte));
    evts.push(entree(4, "\r"));
    evts.push(sortie(5, "\r\n# "));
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
        [false, true]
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
            ("uname", true), // ses frappes suivent le mot de passe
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
        r#"{"k":"marker","t":42,"ts":"2026-11-28T14:30:12.000Z","title":"Étape 2"}"#
    );
    assert_eq!(serde_json::from_str::<Evenement>(&json).unwrap(), e);
}

/// Numérotation des `in` identique à la phase 1 (`journal_session`) : un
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
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| e.retiree_secret)
            .collect::<Vec<_>>(),
        [false, true]
    );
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
        [("pinentry", true), ("id", true), ("ss -l", false)]
    );
}

/// Une chaîne OSC interrompue par une autre séquence (ESC sans `\`) : comme
/// dans xterm.js, l'ESC ouvre la séquence suivante, qui est retirée à son
/// tour au lieu de s'afficher (« [31m »). Trouvé en relisant le nettoyage.
#[test]
fn un_esc_qui_interrompt_une_osc_ouvre_la_sequence_suivante() {
    let mut evts = vec![invite()];
    taper(&mut evts, 1, "ls");
    evts.push(sortie(2, "\x1b]0;titre\x1b[31mrouge\x1b[0m\r\n"));
    evts.push(cmd(3, "ls", None));
    evts.push(invite());
    assert_eq!(etapes(&session(evts)).etapes[0].sortie, ["rouge"]);
}
