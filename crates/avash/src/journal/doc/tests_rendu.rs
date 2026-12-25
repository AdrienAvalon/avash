// Rendu Markdown de la procédure, du compte rendu et de l'audit.
//
// La séance type est construite événement par événement, dans la forme
// que `avash-ui::journal_session` donne au journal (voir `tests_modele.rs`),
// puis mise en étapes par le vrai modèle : le mot de passe tapé à `sudo`
// n'a pas de verdict `secret` écrit, il est recalculé.

use super::bandeau::Bandeau;
use super::lecture::{ResumeSession, SessionLue};
use super::modele::{etapes, Etape, SessionEtapes};
use super::nettoyage::{Profil, Reglage};
use super::rendu::{apercu, rendre, rendre_sans, DocumentRendu, Genre, Langue, Options};
use super::textes::{EN, FR};
use crate::journal::{Etat, Evenement};
use std::collections::BTreeSet;
use std::time::{Duration, UNIX_EPOCH};

/// 2030-03-14 13:00:00 UTC.
const T0: u64 = 1_899_723_600;
/// Le mot de passe tapé sans écho à l'invite de `sudo`.
const MOT_DE_PASSE: &str = "Sup3rS3cret!";
/// Le mot de passe de base de données affiché par `cat .env`.
const MDP_BASE: &str = "Hunter2Hunter2";
const MINUTE: u64 = 60_000;

fn jeton() -> String {
    format!("ghp_{}", "Zq9".repeat(12))
}

fn entree(t: u64, data: &str) -> Evenement {
    Evenement::In {
        t,
        data: data.into(),
        paste: false,
    }
}

fn sortie(t: u64, data: &str) -> Evenement {
    Evenement::Out {
        t,
        data: data.into(),
    }
}

fn cmd(t: u64, line: &str) -> Evenement {
    Evenement::Cmd {
        t,
        line: line.into(),
        cwd: None,
    }
}

fn code(t: u64, code: i32) -> Evenement {
    Evenement::Exit { t, code }
}

/// Une commande tapée avec son écho, sa sortie, sa `cmd` et son code, puis
/// l'invite suivante.
fn commande(evts: &mut Vec<Evenement>, t: u64, invite: &str, texte: &str, out: &str, c: i32) {
    for ch in texte.chars() {
        evts.push(entree(t, &ch.to_string()));
        evts.push(sortie(t, &ch.to_string()));
    }
    evts.push(entree(t, "\r"));
    evts.push(sortie(t, "\r\n"));
    if !out.is_empty() {
        evts.push(sortie(t + 1, out));
    }
    evts.push(cmd(t + 2, texte));
    evts.push(code(t + 3, c));
    evts.push(sortie(t + 4, invite));
}

fn resume(alias: &str, hote: &str, utilisateur: &str, ouverture: u64) -> ResumeSession {
    ResumeSession {
        id: format!("{hote}-{ouverture}"),
        ouverture: UNIX_EPOCH + Duration::from_secs(ouverture),
        fin: None,
        protocole: "ssh".into(),
        hote: hote.into(),
        utilisateur: utilisateur.into(),
        alias: alias.into(),
        decalage_min: Some(60),
        etat: Etat::Intacte,
        en_cours: false,
    }
}

/// La session sur `srv-web` (10.0.0.5, `ada`), ouverte à 14:00, décalage
/// +01:00 : une faute de frappe corrigée, un repère, `sudo` avec mot de passe
/// sans écho, puis, après un passage sur l'autre machine, un `cat .env` qui
/// affiche un jeton et un mot de passe, un `ping` vers l'autre machine, et
/// des adresses dans les sorties d'`ifconfig` et de `netstat`.
fn session_web() -> SessionLue {
    let invite = "ada@srv-web:~$ ";
    let mut e = vec![sortie(0, invite)];
    commande(
        &mut e,
        MINUTE,
        invite,
        "sytemctl status nginx",
        "sytemctl: command not found\r\n",
        127,
    );
    commande(
        &mut e,
        2 * MINUTE,
        invite,
        "systemctl status nginx",
        "nginx.service - A high performance web server\r\n   Active: failed\r\n",
        0,
    );
    e.push(Evenement::Marker {
        t: 3 * MINUTE,
        ts: "2030-03-14T13:03:00.000Z".into(),
        title: "Redémarrage du service".into(),
    });
    // `sudo` : la commande, l'invite de mot de passe, la saisie sans écho.
    let t = 4 * MINUTE;
    let texte = "sudo systemctl restart nginx";
    for ch in texte.chars() {
        e.push(entree(t, &ch.to_string()));
        e.push(sortie(t, &ch.to_string()));
    }
    e.push(entree(t, "\r"));
    e.push(sortie(t, "\r\n"));
    e.push(cmd(t + 1, texte));
    e.push(sortie(t + 2, "[sudo] password for ada: "));
    e.push(entree(t + 3, &format!("{MOT_DE_PASSE}\r")));
    e.push(sortie(t + 4, "\r\n"));
    e.push(code(t + 5, 0));
    e.push(sortie(t + 6, invite));
    commande(
        &mut e,
        12 * MINUTE,
        invite,
        "cat .env",
        &format!(
            "GITHUB_TOKEN={}\r\nDB_PASSWORD={MDP_BASE}\r\nAPP_ENV=prod\r\n",
            jeton()
        ),
        0,
    );
    commande(
        &mut e,
        13 * MINUTE,
        invite,
        "ping -c1 10.0.0.6",
        "PING 10.0.0.6 (10.0.0.6) 56(84) bytes of data.\r\n",
        0,
    );
    // Des adresses collées à un deux-points :
    // `ifconfig` à l'ancienne et `netstat` en IPv4 dans IPv6.
    commande(
        &mut e,
        14 * MINUTE,
        invite,
        "ifconfig eth0",
        "inet addr:10.0.0.5  Bcast:10.0.0.255  Mask:255.255.255.0\r\n",
        0,
    );
    commande(
        &mut e,
        14 * MINUTE + 10,
        invite,
        "netstat -tn",
        "tcp6  0  0 ::ffff:10.0.0.5:22  ::ffff:10.0.0.6:51234  ESTABLISHED\r\n",
        0,
    );
    SessionLue {
        resume: resume("srv-web", "10.0.0.5", "ada", T0),
        evenements: e,
    }
}

/// La session sur `db01.example.org` (`bob`, sans alias), ouverte à 14:05 :
/// deux commandes, dont un échec sans reprise.
fn session_base() -> SessionLue {
    let invite = "bob@db01:~$ ";
    let mut e = vec![sortie(0, invite)];
    commande(
        &mut e,
        MINUTE,
        invite,
        "df -h",
        "Filesystem Size\r\n/dev/sda1 20G\r\n",
        0,
    );
    commande(
        &mut e,
        3 * MINUTE,
        invite,
        "pg_isready -h db01",
        "db01:5432 - no response\r\n",
        2,
    );
    SessionLue {
        resume: resume("", "db01.example.org", "bob", T0 + 5 * 60),
        evenements: e,
    }
}

fn seance_type() -> Vec<SessionEtapes> {
    vec![etapes(&session_web()), etapes(&session_base())]
}

fn options(profil: Profil, langue: Langue) -> Options {
    Options {
        profil,
        langue,
        reutilisable: false,
        bandeau: Bandeau::Aucun,
        titre: String::new(),
        auteur: "Ada Lovelace".into(),
        // Nettoyage et troncature par défaut : ces tests les décrivent ; les
        // options ont leurs propres tests.
        reglage: Reglage::nettoye(),
    }
}

fn rendu(sessions: &[SessionEtapes], o: &Options) -> DocumentRendu {
    rendre(sessions, o).expect("rendu")
}

fn md(sessions: &[SessionEtapes], o: &Options) -> String {
    rendu(sessions, o).md.as_str().to_owned()
}

fn position(md: &str, motif: &str) -> usize {
    md.find(motif)
        .unwrap_or_else(|| panic!("« {motif} » absent de :\n{md}"))
}

/// Le témoin du cas : le mot de passe a bien été vu comme un secret, sans
/// verdict écrit (sinon le test ne prouverait rien).
#[test]
fn le_mot_de_passe_de_sudo_est_recalcule() {
    let s = etapes(&session_web());
    assert!(
        s.saisies_secretes
            .iter()
            .any(|x| x.texte.contains(MOT_DE_PASSE)),
        "{:?}",
        s.plages_secretes
    );
}

/// Ni le mot de passe tapé, ni le jeton, ni le mot de
/// passe affichés ne sortent dans la procédure ni le compte rendu, en français
/// comme en anglais, réutilisable ou non ; l'audit les garde tous.
#[test]
fn aucun_secret_hors_de_l_audit_et_tous_dans_l_audit() {
    let sessions = seance_type();
    let temoins = [MOT_DE_PASSE.to_owned(), MDP_BASE.to_owned(), jeton()];
    for langue in [Langue::Fr, Langue::En] {
        for profil in [Profil::Procedure, Profil::CompteRendu] {
            for reutilisable in [false, true] {
                let mut o = options(profil, langue);
                o.reutilisable = reutilisable;
                let d = md(&sessions, &o);
                for t in &temoins {
                    assert!(
                        !d.contains(t.as_str()),
                        "{profil:?} {langue:?} : « {t} » dans\n{d}"
                    );
                }
                // Même un morceau du jeton.
                assert!(!d.contains("Zq9Zq9"), "{d}");
            }
        }
        let d = md(&sessions, &options(Profil::Audit, langue));
        for t in &temoins {
            assert!(
                d.contains(t.as_str()),
                "audit {langue:?} : « {t} » absent de\n{d}"
            );
        }
    }
}

/// La procédure en français : deux machines dans l'ordre de leur première
/// activité, la reprise datée, la faute corrigée retirée, le repère, le
/// `cat .env` gardé mais masqué, les étapes numérotées dans l'ordre global,
/// l'échec sans reprise dans « Problèmes rencontrés ».
#[test]
fn la_procedure_type_en_francais() {
    let d = md(&seance_type(), &options(Profil::Procedure, Langue::Fr));
    assert!(d.starts_with("# Procédure\n\n"), "{d}");
    assert!(d.contains("- Document : Procédure\n"), "{d}");
    assert!(d.contains("- Date : 2030-03-14, 14:00\n"), "{d}");
    assert!(d.contains("- Durée : 14 min\n"), "{d}");
    assert!(
        d.contains("- Machines : srv-web, bob@db01.example.org\n"),
        "{d}"
    );
    assert!(d.contains("- Auteur : Ada Lovelace\n"), "{d}");
    // Chronologie : web, base, web.
    let chrono = position(&d, "**Chronologie**");
    let c1 = position(&d, "- 14:02, srv-web\n");
    let c2 = position(&d, "- 14:06, bob@db01.example.org\n");
    let c3 = position(&d, "- 14:12, srv-web\n");
    assert!(chrono < c1 && c1 < c2 && c2 < c3, "{d}");
    // Sections : web d'abord, sa reprise dans sa section, puis la base.
    let web = position(&d, "## srv-web\n");
    let reprise = position(&d, "### srv-web (reprise, 14:12)\n");
    let base = position(&d, "## bob@db01.example.org\n");
    let problemes = position(&d, "## Problèmes rencontrés\n");
    assert!(web < reprise && reprise < base && base < problemes, "{d}");
    // La faute de frappe reprise ne figure pas.
    assert!(!d.contains("sytemctl"), "{d}");
    // Numérotation chronologique : la base (14:06, 14:08) passe avant la
    // reprise du web (14:12).
    assert!(
        d.contains("**Étape 1** · 14:02\n\n```sh\nsystemctl status nginx\n```\n"),
        "{d}"
    );
    assert!(
        d.contains("### Repère : Redémarrage du service (14:03)\n"),
        "{d}"
    );
    assert!(
        d.contains("**Étape 2** · 14:04\n\n```sh\nsudo systemctl restart nginx\n```\n"),
        "{d}"
    );
    assert!(
        d.contains("**Étape 3** · 14:06\n\n```sh\ndf -h\n```\n"),
        "{d}"
    );
    assert!(
        d.contains("**Étape 4** · 14:12\n\n```sh\ncat .env\n```\n"),
        "{d}"
    );
    assert!(d.contains("GITHUB_TOKEN=••••"), "{d}");
    assert!(d.contains("APP_ENV=prod"), "{d}");
    // L'échec sans reprise : dans sa section et dans les problèmes ? Non :
    // le nettoyage le sort des étapes et le met dans les problèmes.
    let pb = &d[problemes..];
    assert!(
        pb.contains("### bob@db01.example.org, 14:08\n\ncode de retour 2\n"),
        "{pb}"
    );
    assert!(pb.contains("pg_isready -h db01"), "{pb}");
    assert!(pb.contains("no response"), "{pb}");
    // Ni avertissement d'audit, ni table, ni secrets saisis.
    assert!(!d.contains("secrets en clair"), "{d}");
    assert!(!d.contains("Table de correspondance"), "{d}");
    assert!(!d.contains("Secrets saisis"), "{d}");
}

#[test]
fn la_procedure_type_en_anglais() {
    let d = md(&seance_type(), &options(Profil::Procedure, Langue::En));
    assert!(d.starts_with("# Procedure\n\n"), "{d}");
    assert!(d.contains("- Document: Procedure\n"), "{d}");
    assert!(d.contains("- Duration: 14 min\n"), "{d}");
    assert!(d.contains("- Author: Ada Lovelace\n"), "{d}");
    assert!(d.contains("**Timeline**"), "{d}");
    assert!(d.contains("### srv-web (resumed, 14:12)\n"), "{d}");
    assert!(
        d.contains("### Marker: Redémarrage du service (14:03)\n"),
        "{d}"
    );
    assert!(d.contains("**Step 1** · 14:02\n"), "{d}");
    assert!(d.contains("## Issues encountered\n"), "{d}");
    assert!(d.contains("exit code 2\n"), "{d}");
    // Aucun libellé français ne reste.
    for fr in ["Étape", "Repère", "reprise", "Problèmes", "Durée", "Auteur"] {
        assert!(!d.contains(fr), "« {fr} » dans\n{d}");
    }
}

/// Le compte rendu retire la consultation pure (`cat .env`, `df` n'en est pas)
/// et garde le reste.
#[test]
fn le_compte_rendu_type() {
    for (langue, titre) in [(Langue::Fr, "# Compte rendu\n"), (Langue::En, "# Report\n")] {
        let d = md(&seance_type(), &options(Profil::CompteRendu, langue));
        assert!(d.starts_with(titre), "{d}");
        assert!(!d.contains("cat .env"), "{d}");
        assert!(!d.contains("GITHUB_TOKEN"), "{d}");
        assert!(d.contains("sudo systemctl restart nginx"), "{d}");
        assert!(d.contains("df -h"), "{d}");
        assert!(!d.contains("sytemctl"), "{d}");
    }
}

/// L'audit : tout dans l'ordre (la faute de frappe comprise), l'étape qui
/// touche un secret signalée, l'avertissement en tête, les secrets saisis
/// relevés tels qu'enregistrés.
#[test]
fn l_audit_type() {
    let d = md(&seance_type(), &options(Profil::Audit, Langue::Fr));
    let titre = position(&d, "# Audit des sessions\n");
    let alerte = position(
        &d,
        "> **Attention : ce document contient des secrets en clair, ne pas diffuser.**\n",
    );
    assert!(
        titre < alerte && alerte < position(&d, "- Document : Audit"),
        "{d}"
    );
    assert!(d.contains("```sh\nsytemctl status nginx\n```"), "{d}");
    assert!(d.contains("code de retour 127"), "{d}");
    assert!(d.contains(&format!("GITHUB_TOKEN={}", jeton())), "{d}");
    let secrets = position(&d, "## Secrets saisis\n");
    assert!(d[secrets..].contains(MOT_DE_PASSE), "{d}");
    // L'échec sans reprise est dans sa section et relevé dans les problèmes.
    let problemes = position(&d, "## Problèmes rencontrés\n");
    assert!(d[..problemes].contains("pg_isready"), "{d}");
    assert!(d[problemes..secrets].contains("pg_isready"), "{d}");

    let en = md(&seance_type(), &options(Profil::Audit, Langue::En));
    assert!(en.contains(
        "> **Warning: this document contains secrets in clear text, do not distribute.**\n"
    ));
    assert!(en.contains("## Typed secrets\n"), "{en}");
}

/// Sans décalage connu, les heures sont en UTC, et le disent.
#[test]
fn sans_decalage_les_heures_sont_en_utc() {
    let mut s = session_web();
    s.resume.decalage_min = None;
    let d = md(&[etapes(&s)], &options(Profil::Procedure, Langue::Fr));
    assert!(d.contains("**Étape 1** · 13:02 UTC\n"), "{d}");
    assert!(d.contains("- Date : 2030-03-14, 13:00 UTC\n"), "{d}");
}

/// Procédure réutilisable : hôtes, alias, adresses et utilisateurs remplacés,
/// numérotés à leur première apparition, avec la table en tête ; rien des
/// vraies valeurs hors de la table.
#[test]
fn la_procedure_reutilisable_remplace_hotes_adresses_et_utilisateurs() {
    let mut o = options(Profil::Procedure, Langue::Fr);
    o.reutilisable = true;
    let d = md(&seance_type(), &o);
    let table = position(&d, "## Table de correspondance\n");
    let entete = position(&d, "- Document : Procédure");
    assert!(table < entete, "{d}");
    let (tete, corps) = d.split_at(entete);
    assert!(
        tete.contains(
            "| Marque | Valeur |\n|---|---|\n\
             | `<SERVER_1>` | srv-web |\n\
             | `<USER_1>` | bob |\n\
             | `<SERVER_2>` | db01.example.org |\n\
             | `<USER_2>` | ada |\n\
             | `<IP_1>` | 10.0.0.6 |\n\
             | `<IP_2>` | 10.0.0.5 |\n\
             | `<IP_3>` | 10.0.0.255 |\n\
             | `<IP_4>` | 255.255.255.0 |\n\n"
        ),
        "{tete}"
    );
    for reel in ["srv-web", "db01", "bob", "ada", "10.0.0", "ffff", "255.255"] {
        assert!(
            !corps.contains(reel),
            "« {reel} » hors de la table :\n{corps}"
        );
    }
    assert!(
        corps.contains("- Machines : `<SERVER_1>`, `<USER_1>`@`<SERVER_2>`\n"),
        "{corps}"
    );
    assert!(corps.contains("ping -c1 <IP_1>"), "{corps}");
    assert!(corps.contains("PING <IP_1> (<IP_1>) 56(84)"), "{corps}");
    // `db01` seul (l'invite, l'hôte de `pg_isready`) est le même serveur.
    assert!(corps.contains("pg_isready -h <SERVER_2>"), "{corps}");
    assert!(corps.contains("[sudo] password for <USER_2>:"), "{corps}");
    assert!(corps.contains("## `<SERVER_1>`\n"), "{corps}");
    assert!(
        corps.contains("inet addr:<IP_2>  Bcast:<IP_3>  Mask:<IP_4>\n"),
        "{corps}"
    );
    assert!(
        corps.contains("tcp6  0  0 <IP_2>:22  <IP_1>:51234  ESTABLISHED\n"),
        "{corps}"
    );
    // L'auteur n'est pas un texte des sessions : il n'est pas
    // anonymisé, bien que « Ada » soit `ada` à la casse près.
    assert!(corps.contains("- Auteur : Ada Lovelace\n"), "{corps}");
}

/// L'audit n'est jamais anonymisé, même si l'option est cochée.
#[test]
fn l_audit_n_est_pas_reutilisable() {
    let mut o = options(Profil::Audit, Langue::Fr);
    o.reutilisable = true;
    let d = md(&seance_type(), &o);
    assert!(!d.contains("Table de correspondance"), "{d}");
    assert!(!d.contains("<SERVER_"), "{d}");
    assert!(d.contains("ping -c1 10.0.0.6"), "{d}");
}

/// Une session tronquée ou altérée est signalée en tête de
/// sa section, dans la procédure comme dans l'audit, en français et en
/// anglais.
#[test]
fn une_session_alteree_ou_tronquee_est_signalee_en_tete_de_section() {
    // La raison brute (`Etat::Alteree`) peut porter un chemin local : seul
    // un motif fixe et traduit entre dans le document.
    let mut web = etapes(&session_web());
    web.resume.etat = Etat::Alteree(
        "unreadable: /home/ada/.local/share/avash/journal/2030/x.avj : lot 4 <b>".into(),
    );
    let mut base = etapes(&session_base());
    base.resume.etat = Etat::Tronquee;
    let sessions = [web, base];
    for profil in [Profil::Procedure, Profil::Audit, Profil::CompteRendu] {
        let d = md(&sessions, &options(profil, Langue::Fr));
        assert!(!d.contains("/home/ada") && !d.contains("lot 4"), "{d}");
        let section = position(&d, "## srv-web\n");
        let alerte = position(
            &d,
            "> **Session altérée : un enregistrement ne se déchiffre pas ou la chaîne est rompue (ouverte à 14:00).",
        );
        assert!(section < alerte, "{d}");
        assert!(alerte < position(&d, "**Étape 1**"), "{d}");
        let base = position(&d, "## bob@db01.example.org\n");
        let tronquee = position(&d, "> **Session tronquée (ouverte à 14:05)");
        assert!(base < tronquee, "{d}");
        assert!(!d.contains("<b>"), "{d}");
    }
    let en = md(&sessions, &options(Profil::Procedure, Langue::En));
    assert!(
        en.contains("> **Altered session: a record does not decrypt or the chain is broken"),
        "{en}"
    );
    assert!(!en.contains("/home/ada"), "{en}");
    assert!(
        en.contains("> **Truncated session (opened at 14:05)"),
        "{en}"
    );
}

/// Une session ouverte dans un onglet pendant la génération se relit sans
/// `end`. Elle est dite « en cours », pas tronquée, en français et en anglais.
#[test]
fn une_session_en_cours_est_dite_en_cours_pas_tronquee() {
    let mut base = etapes(&session_base());
    base.resume.etat = Etat::Tronquee;
    base.resume.en_cours = true;
    let sessions = [base];
    let d = md(&sessions, &options(Profil::Procedure, Langue::Fr));
    assert!(d.contains("> **Session en cours (ouverte à 14:05)"), "{d}");
    assert!(!d.contains("tronquée"), "{d}");
    let en = md(&sessions, &options(Profil::CompteRendu, Langue::En));
    assert!(
        en.contains("> **Session in progress (opened at 14:05)"),
        "{en}"
    );
    assert!(!en.contains("Truncated"), "{en}");
}

/// Une session sans étape retenue garde sa section, pour que son état y
/// soit dit.
#[test]
fn une_session_sans_etape_a_sa_section() {
    let mut s = SessionLue {
        resume: resume("vide", "10.0.0.9", "root", T0),
        evenements: Vec::new(),
    };
    s.resume.etat = Etat::Tronquee;
    let d = md(&[etapes(&s)], &options(Profil::Procedure, Langue::Fr));
    let section = position(&d, "## vide\n");
    assert!(section < position(&d, "> **Session tronquée"), "{d}");
    assert!(d.contains("Aucune étape retenue."), "{d}");
}

fn etape(t: u64, commande: Option<&str>, sortie: &[&str]) -> Etape {
    Etape {
        t,
        machine: "srv".into(),
        commande: commande.map(str::to_owned),
        cwd: None,
        code: Some(0),
        sortie: sortie.iter().map(|&l| l.to_owned()).collect(),
        couleurs: Vec::new(),
        plein_ecran: false,
        repere: None,
        collage: false,
        retiree_secret: false,
    }
}

fn session_de(etapes: Vec<Etape>) -> SessionEtapes {
    SessionEtapes {
        resume: resume("srv", "srv", "ada", T0),
        etapes,
        plages_secretes: Vec::new(),
        saisies_secretes: Vec::new(),
        sans_releve: 0,
    }
}

/// Le document attendu en entier, pour une session d'une commande : il fige
/// la forme (l'ordre des blocs, les lignes vides, les clôtures).
#[test]
fn le_document_attendu_d_une_session_simple() {
    let s = session_de(vec![etape(MINUTE, Some("uname -a"), &["Linux srv 6.1"])]);
    let d = md(&[s], &options(Profil::Procedure, Langue::Fr));
    assert_eq!(
        d,
        "# Procédure\n\n\
         - Document : Procédure\n\
         - Date : 2030-03-14, 14:00\n\
         - Durée : 1 min\n\
         - Machines : srv\n\
         - Auteur : Ada Lovelace\n\
         \n\
         **Chronologie**\n\n\
         - 14:01, srv\n\
         \n\
         ## srv\n\n\
         **Étape 1** · 14:01\n\n\
         ```sh\nuname -a\n```\n\n\
         ```text\nLinux srv 6.1\n```\n\n\
         ## Problèmes rencontrés\n\n\
         Aucun problème rencontré.\n\n"
    );
}

/// Une sortie qui affiche des clôtures de bloc ne ferme pas le sien : la
/// clôture est plus longue que la plus longue suite d'accents graves.
#[test]
fn une_sortie_avec_des_clotures_ne_ferme_pas_son_bloc() {
    let s = session_de(vec![etape(
        MINUTE,
        Some("cat README.md"),
        &["```", "# pas un titre", "````rust", "<script>x</script>"],
    )]);
    for profil in [Profil::Procedure, Profil::Audit] {
        let d = md(std::slice::from_ref(&s), &options(profil, Langue::Fr));
        assert!(
            d.contains("`````text\n```\n# pas un titre\n````rust\n<script>x</script>\n`````\n"),
            "{d}"
        );
        // Aucune ligne hors bloc ne commence par `# pas`.
        let mut dans_bloc: Option<usize> = None;
        for l in d.lines() {
            let n = l.chars().take_while(|&c| c == '`').count();
            match dans_bloc {
                None if n >= 3 => dans_bloc = Some(n),
                Some(m) if n >= m && l.trim_start_matches('`').is_empty() => dans_bloc = None,
                None => assert!(!l.starts_with("# pas") && !l.contains("<script>"), "{l}"),
                Some(_) => {}
            }
        }
        assert!(dans_bloc.is_none(), "bloc non fermé :\n{d}");
    }
}

/// Titres, repères, alias et auteur sont échappés : ni HTML brut, ni lien,
/// ni image, ni titre injecté.
#[test]
fn les_textes_libres_sont_echappes() {
    let mut repere = etape(MINUTE, None, &[]);
    repere.repere = Some("<img src=x onerror=alert(1)> [clic](https://piege.example)".into());
    repere.code = None;
    let mut s = session_de(vec![repere, etape(2 * MINUTE, Some("true"), &[])]);
    s.resume.alias = "# faux titre ![x](https://piege.example/y.png)".into();
    for e in &mut s.etapes {
        e.machine = s.resume.alias.clone();
    }
    let mut o = options(Profil::Procedure, Langue::Fr);
    o.titre = "Titre <script>alert(1)</script>\n# injecté".into();
    o.auteur = "[moi](javascript:alert(1))".into();
    let d = md(&[s], &o);
    // Hors des blocs de code, aucun caractère qui ouvre une construction
    // n'est laissé nu : `\<img` s'affiche `<img`, il n'est pas du HTML.
    let mut dans_bloc = false;
    for l in d.lines() {
        if l.starts_with("```") {
            dans_bloc = !dans_bloc;
            continue;
        }
        if dans_bloc {
            continue;
        }
        let c: Vec<char> = l.chars().collect();
        for (i, x) in c.iter().enumerate() {
            if matches!(x, '<' | '>' | '[' | ']' | '!') {
                assert!(i > 0 && c[i - 1] == '\\', "« {x} » nu dans « {l} »");
            }
        }
    }
    for interdit in ["\n# injecté", "\n# faux", "](", "<img", "<script"] {
        let nus = d
            .match_indices(interdit)
            .filter(|(i, _)| !d[..*i].ends_with('\\'));
        assert_eq!(nus.count(), 0, "« {interdit} » nu dans\n{d}");
    }
    assert!(
        d.starts_with("# Titre \\<script\\>alert(1)\\</script\\> \\# injecté\n"),
        "{d}"
    );
}

/// Un repère dont le titre montre un secret reste à sa place, titre masqué,
/// dans la procédure ; l'audit le montre.
#[test]
fn un_repere_qui_montre_un_secret_est_masque_hors_de_l_audit() {
    let mut r = etape(MINUTE, None, &[]);
    r.repere = Some(format!("mot de passe {MOT_DE_PASSE}"));
    r.code = None;
    r.retiree_secret = true;
    let s = session_de(vec![r, etape(2 * MINUTE, Some("true"), &[])]);
    let d = md(
        std::slice::from_ref(&s),
        &options(Profil::Procedure, Langue::Fr),
    );
    assert!(!d.contains("Sup3rS3cret"), "{d}");
    assert!(d.contains("### Repère : *titre masqué* (14:01)\n"), "{d}");
    // L'audit le montre, échappé comme tout titre (`!` devient `\!`).
    let a = md(&[s], &options(Profil::Audit, Langue::Fr));
    assert!(a.contains("mot de passe Sup3rS3cret\\! (14:01)"), "{a}");
}

/// La fin d'une clé privée dans la sortie d'un échec : le nettoyage ne garde
/// que les dernières lignes, sans l'en-tête `BEGIN`, mais la sortie a été
/// masquée en entier avant (voir le module de rendu).
#[test]
fn la_fin_d_une_cle_dans_un_probleme_reste_masquee() {
    let corps = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7";
    // `\x2d` est le premier tiret : écrit d'un bloc, l'en-tête fait lever la
    // règle `private-key` de gitleaks sur les sources.
    let mut lignes = vec!["\x2d----BEGIN PRIVATE KEY-----".to_owned()];
    lignes.extend((0..30).map(|i| format!("{corps}{i:02}")));
    lignes.push("-----END PRIVATE KEY-----".into());
    lignes.push("erreur : clé refusée".into());
    let mut e = etape(MINUTE, Some("ssh-add /tmp/cle"), &[]);
    e.sortie = lignes;
    e.code = Some(1);
    let s = session_de(vec![e]);
    for profil in [Profil::Procedure, Profil::CompteRendu] {
        let d = md(std::slice::from_ref(&s), &options(profil, Langue::Fr));
        assert!(d.contains("## Problèmes rencontrés"), "{d}");
        assert!(d.contains("ssh-add /tmp/cle"), "{d}");
        assert!(!d.contains(corps), "{d}");
    }
}

/// La troncature du nettoyage est dite hors du bloc, dans la langue du
/// document.
#[test]
fn les_lignes_omises_sont_dites_dans_la_langue_du_document() {
    let lignes: Vec<String> = (1..=30).map(|i| format!("ligne {i}")).collect();
    let mut e = etape(MINUTE, Some("journalctl -u nginx"), &[]);
    e.sortie = lignes;
    let s = session_de(vec![e]);
    let fr = md(
        std::slice::from_ref(&s),
        &options(Profil::Procedure, Langue::Fr),
    );
    assert!(
        fr.contains("ligne 20\n```\n\n*… 10 lignes omises*\n"),
        "{fr}"
    );
    let en = md(&[s], &options(Profil::Procedure, Langue::En));
    assert!(
        en.contains("ligne 20\n```\n\n*… 10 lines omitted*\n"),
        "{en}"
    );
}

/// Un bandeau invalide : refusé avant tout rendu.
#[test]
fn un_bandeau_invalide_est_refuse() {
    let s = [session_de(vec![etape(MINUTE, Some("true"), &[])])];
    let mut o = options(Profil::Procedure, Langue::Fr);
    o.bandeau = Bandeau::Texte("  ".into());
    assert!(rendre(&s, &o).is_err());
    o.bandeau = Bandeau::Texte("x".repeat(61));
    assert!(rendre(&s, &o).is_err());
    o.bandeau = Bandeau::Texte("Projet\u{202E}exemple".into());
    assert!(rendre(&s, &o).is_err());
    o.bandeau = Bandeau::Aucun;
    assert!(rendre(&s, &o).is_ok());
}

#[test]
fn une_selection_vide_est_refusee() {
    assert!(rendre(&[], &options(Profil::Procedure, Langue::Fr)).is_err());
}

/// Un texte libre : le bandeau en tête, une seule image, rien en fin.
#[test]
fn le_bandeau_est_en_tete_du_document() {
    let s = [session_de(vec![etape(MINUTE, Some("true"), &[])])];
    let mut o = options(Profil::Procedure, Langue::Fr);
    o.bandeau = Bandeau::Texte("Projet exemple".into());
    let r = rendu(&s, &o);
    let d = r.md.as_str();
    assert!(
        d.starts_with("![Projet exemple](images/bandeau.svg)\n\n# "),
        "{d}"
    );
    assert_eq!(d.matches("images/bandeau.svg").count(), 1, "{d}");
    let noms: Vec<&str> = r.images.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(noms, ["images/bandeau.svg"]);
    let svg = String::from_utf8(r.images[0].1.clone()).expect("utf-8");
    assert!(
        svg.starts_with("<svg") && svg.contains(">Projet exemple</text>"),
        "{svg}"
    );
}

/// Bandeau vide : ni image ni mention dans le document.
#[test]
fn un_bandeau_vide_ne_laisse_aucune_trace_dans_le_document() {
    let s = [session_de(vec![etape(MINUTE, Some("true"), &[])])];
    for profil in [Profil::Procedure, Profil::CompteRendu, Profil::Audit] {
        let r = rendu(&s, &options(profil, Langue::Fr));
        assert!(r.images.is_empty(), "{profil:?}");
        assert!(r.md.starts_with("# "), "{profil:?}");
        assert!(!r.md.contains("bandeau"), "{profil:?}");
        assert!(!r.md.contains("!["), "{profil:?}");
    }
}

/// Le texte du bandeau est échappé dans le texte de remplacement de
/// l'image.
#[test]
fn le_texte_du_bandeau_est_echappe() {
    let s = [session_de(vec![etape(MINUTE, Some("true"), &[])])];
    let mut o = options(Profil::Procedure, Langue::Fr);
    o.bandeau = Bandeau::Texte("Brouillon](x)".into());
    let d = md(&s, &o);
    assert!(
        d.starts_with("![Brouillon\\](x)](images/bandeau.svg)\n"),
        "{d}"
    );
}

/// Les deux tables de libellés ont les mêmes clés, sans doublon, et chaque
/// clé appelée par le rendu existe.
#[test]
fn les_libelles_francais_et_anglais_ont_les_memes_cles() {
    let fr: Vec<&str> = FR.iter().map(|(k, _)| *k).collect();
    let en: Vec<&str> = EN.iter().map(|(k, _)| *k).collect();
    let fr_set: BTreeSet<&str> = fr.iter().copied().collect();
    let en_set: BTreeSet<&str> = en.iter().copied().collect();
    assert_eq!(fr.len(), fr_set.len(), "doublon dans FR");
    assert_eq!(en.len(), en_set.len(), "doublon dans EN");
    assert_eq!(fr_set, en_set);
    let source = include_str!("rendu.rs");
    let mut appelees = BTreeSet::new();
    // L'appel peut être coupé par rustfmt : `tx_avec(\n    "clé"`.
    for motif in ["tx(", "tx_avec(", "champ("] {
        for (i, _) in source.match_indices(motif) {
            let reste = source[i + motif.len()..].trim_start();
            if let Some(reste) = reste.strip_prefix('"') {
                let fin = reste.find('"').expect("guillemet fermant");
                appelees.insert(&reste[..fin]);
            }
        }
    }
    // Les clés choisies dans un `match` (`self.tx(match … { … => "clé" })`).
    for (i, _) in source.match_indices("=> \"") {
        let reste = &source[i + 4..];
        let fin = reste.find('"').expect("guillemet fermant");
        let cle = &reste[..fin];
        if cle.contains('.') {
            appelees.insert(cle);
        }
    }
    assert!(appelees.len() > 20, "{appelees:?}");
    for cle in &appelees {
        assert!(fr_set.contains(cle), "clé « {cle} » absente des libellés");
    }
    // Et aucune clé morte.
    for cle in &fr_set {
        assert!(appelees.contains(cle), "clé « {cle} » jamais appelée");
    }
}

/// Les règles fines de la procédure réutilisable : mot entier (`ada` reste
/// dans `adapter`), le point n'arrête pas un nom (`srv-web.local`), le nom
/// court d'un hôte complet, le compte d'un `DOMAINE\compte`, IPv4 avec port
/// ou masque, IPv6 (complète, abrégée, entre crochets, `::ffff:` + IPv4),
/// et ce qui ressemble à une adresse sans en être une.
#[test]
fn la_procedure_reutilisable_reconnait_noms_et_adresses_en_mot_entier() {
    let lignes = [
        "adapter ada ADA ada-backup ada_x",
        "srv-web.local et web01 et web01.example.org et web010",
        "EXEMPLE\\zoe zoe",
        "10.1.2.3:22 10.1.2.3/24 10.1.2.3. 1.2.3.4.5 v10.1.2.3",
        "[2001:db8::1]:22 fe80::1 2001:0db8:0000:0000:0000:0000:0000:0001 ::ffff:10.1.2.3",
        "12:34:56 aa:bb:cc:dd:ee:ff std::fmt nginx 1.24.0",
    ];
    let mut s = session_de(vec![etape(MINUTE, Some("true"), &lignes)]);
    s.resume.alias = "srv-web".into();
    s.resume.hote = "web01.example.org".into();
    s.resume.utilisateur = "EXEMPLE\\zoe".into();
    for e in &mut s.etapes {
        e.machine = "srv-web".into();
    }
    let ada = SessionEtapes {
        // Ouverte après l'étape de la première : sa section vient ensuite.
        resume: resume("", "10.9.9.9", "ada", T0 + 600),
        etapes: Vec::new(),
        plages_secretes: Vec::new(),
        saisies_secretes: Vec::new(),
        sans_releve: 0,
    };
    let mut o = options(Profil::Procedure, Langue::Fr);
    o.reutilisable = true;
    let d = md(&[s, ada], &o);
    let bloc = &d[position(&d, "```text\n")..];
    let bloc = &bloc[..position(bloc, "\n```\n")];
    let attendu = [
        "```text",
        // `ada` a reçu sa marque dans l'en-tête (`ada@10.9.9.9`), avant
        // `zoe`, qui n'y paraît pas.
        "adapter <USER_1> <USER_1> ada-backup ada_x",
        "<SERVER_1>.local et <SERVER_2> et <SERVER_2> et web010",
        "<USER_2> <USER_2>",
        "<IP_2>:22 <IP_2>/24 <IP_2>. 1.2.3.4.5 v10.1.2.3",
        "[<IP_3>]:22 <IP_4> <IP_3> <IP_2>",
        "12:34:56 aa:bb:cc:dd:ee:ff std::fmt nginx 1.24.0",
    ]
    .join("\n");
    assert_eq!(bloc, attendu, "{d}");
    // L'en-tête a numéroté `srv-web` puis `ada@10.9.9.9`.
    assert!(
        d.contains("- Machines : `<SERVER_1>`, `<USER_1>`@`<IP_1>`\n"),
        "{d}"
    );
}

/// Le répertoire annoncé par le serveur (OSC 7) est une donnée non fiable :
/// échappé (ni lien, ni HTML), sur une ligne, et masqué hors de l'audit.
#[test]
fn le_repertoire_annonce_est_echappe_et_masque() {
    let piege = format!(
        "/srv/[x](javascript:alert(1))<img src=x>\n# titre/GITHUB_TOKEN={}",
        jeton()
    );
    let mut e = etape(MINUTE, Some("make"), &[]);
    e.cwd = Some(piege);
    let s = session_de(vec![e]);
    for profil in [Profil::Procedure, Profil::CompteRendu] {
        let d = md(std::slice::from_ref(&s), &options(profil, Langue::Fr));
        let ligne = d
            .lines()
            .find(|l| l.starts_with("*Répertoire annoncé par le serveur*"))
            .unwrap_or_else(|| panic!("répertoire absent :\n{d}"));
        assert!(
            ligne.starts_with("*Répertoire annoncé par le serveur* : /srv/\\[x\\](javascript:alert(1))\\<img src=x\\> \\# titre/"),
            "{ligne}"
        );
        assert!(!d.contains("Zq9"), "{d}");
        assert!(!d.contains("\n# titre"), "{d}");
    }
    // L'audit le montre, échappé comme tout texte libre (`ghp\_…`).
    let a = md(&[s], &options(Profil::Audit, Langue::Fr));
    assert!(
        a.contains(&format!("GITHUB\\_TOKEN=ghp\\_{}", "Zq9".repeat(12))),
        "{a}"
    );
}

/// Le `.md` brut reste lisible : noms, chemins et adresses tels quels.
#[test]
fn le_markdown_brut_garde_noms_chemins_et_adresses_lisibles() {
    let mut r = etape(MINUTE, None, &[]);
    r.repere = Some("bascule vers 10.0.0.6 (secours)".into());
    r.code = None;
    let mut e = etape(2 * MINUTE, Some("ls"), &[]);
    e.cwd = Some("/var/www/html".into());
    let mut s = session_de(vec![r, e]);
    s.resume.alias = "srv-web.example.org".into();
    for x in &mut s.etapes {
        x.machine = s.resume.alias.clone();
    }
    let d = md(&[s], &options(Profil::Procedure, Langue::Fr));
    assert!(d.contains("## srv-web.example.org\n"), "{d}");
    assert!(
        d.contains("### Repère : bascule vers 10.0.0.6 (secours) (14:01)\n"),
        "{d}"
    );
    assert!(
        d.contains("*Répertoire annoncé par le serveur* : /var/www/html\n"),
        "{d}"
    );
}

/// Un repère sous une reprise est un titre de niveau 4, sous la sous-section
/// de niveau 3 ; sous la section, de niveau 3 : aucun niveau sauté.
#[test]
fn un_repere_sous_une_reprise_est_de_niveau_quatre() {
    let mut a1 = etape(MINUTE, Some("uptime"), &[]);
    a1.machine = "srv-a".into();
    let mut r = etape(3 * MINUTE, None, &[]);
    r.repere = Some("retour".into());
    r.code = None;
    r.machine = "srv-a".into();
    let mut a2 = etape(4 * MINUTE, Some("df"), &[]);
    a2.machine = "srv-a".into();
    let mut b = etape(2 * MINUTE, Some("free"), &[]);
    b.machine = "srv-b".into();
    let mut sa = session_de(vec![a1, r, a2]);
    sa.resume.alias = "srv-a".into();
    let mut sb = session_de(vec![b]);
    sb.resume.alias = "srv-b".into();
    let d = md(&[sa, sb], &options(Profil::Procedure, Langue::Fr));
    let reprise = position(&d, "### srv-a (reprise, 14:03)\n");
    let repere = position(&d, "#### Repère : retour (14:03)\n");
    assert!(reprise < repere, "{d}");
}

/// Un `{:?}` du modèle (trace, assertion ratée) ne montre pas le mot de
/// passe tapé : `SaisieSecrete` le tait.
#[test]
fn le_debug_du_modele_tait_les_saisies_secretes() {
    let s = etapes(&session_web());
    assert_ne!(s.saisies_secretes.len(), 0);
    let trace = format!("{s:?}");
    assert!(!trace.contains(MOT_DE_PASSE), "{trace}");
    assert!(trace.contains("octets masqués"), "{trace}");
}

/// Deux marques collées partagent un seul code dans le texte libre : deux
/// codes accolés se liraient comme un seul code qui contient deux accents
/// graves.
#[test]
fn deux_marques_collees_partagent_un_seul_code() {
    let mut e = etape(MINUTE, Some("true"), &[]);
    e.cwd = Some("/x/web (prod)ada".into());
    e.machine = "web (prod)".into();
    let mut s = session_de(vec![e]);
    s.resume.alias = "web (prod)".into();
    let mut o = options(Profil::Procedure, Langue::Fr);
    o.reutilisable = true;
    let d = md(&[s], &o);
    assert!(
        d.contains("*Répertoire annoncé par le serveur* : /x/`<SERVER_1><USER_1>`\n"),
        "{d}"
    );
    assert!(!d.contains("``<"), "{d}");
}

/// Une ligne de 64 Kio venue du serveur, faite de ce qui ressemble à des
/// adresses (`a:a:a:…`, `1.1.1.…`), s'anonymise en temps linéaire : la
/// recherche d'une adresse est bornée à sa plus longue écriture. Sans la borne,
/// `a:a:…` sur 64 Kio prendrait des dizaines de minutes. Borne large, pour une
/// machine chargée en debug.
#[test]
fn une_longue_ligne_d_allure_d_adresses_s_anonymise_en_temps_lineaire() {
    use super::anonymisation::Anonymiseur;
    let s = session_de(Vec::new());
    for motif in ["a:", "1.", "f:1.", "::"] {
        let ligne = motif.repeat(64 * 1024 / motif.len());
        let mut a = Anonymiseur::nouveau(std::slice::from_ref(&s), true);
        let debut = super::tests_masquage::temps_de_calcul();
        let r = a.appliquer(&ligne);
        let duree = super::tests_masquage::temps_de_calcul().saturating_sub(debut);
        assert!(!r.is_empty());
        assert!(
            duree < std::time::Duration::from_millis(500),
            "« {motif} » × 64 Kio : {duree:?}"
        );
    }
}

// ---------- Relecture et exclusions ----------

/// L'aperçu de relecture ne porte que du texte masqué : ni le mot de passe
/// tapé à `sudo` (sans verdict écrit), ni le jeton ni le mot de passe
/// affichés, dans aucun de ses champs, en procédure comme en compte rendu.
#[test]
fn l_apercu_ne_porte_aucun_secret() {
    let sessions = seance_type();
    for profil in [Profil::Procedure, Profil::CompteRendu] {
        let a = apercu(&sessions, &options(profil, Langue::Fr)).unwrap();
        let tout = format!("{a:?}");
        for t in [MOT_DE_PASSE.to_owned(), MDP_BASE.to_owned(), jeton()] {
            assert!(
                !tout.contains(t.as_str()),
                "{profil:?} : « {t} » dans {tout}"
            );
        }
        assert!(!tout.contains("Zq9Zq9"), "{tout}");
        assert_ne!(a.elements.len(), 0);
    }
}

/// L'audit n'a pas d'aperçu : son contenu est en clair.
#[test]
fn l_audit_n_a_pas_d_apercu() {
    let e = apercu(&seance_type(), &options(Profil::Audit, Langue::Fr)).unwrap_err();
    assert!(
        format!("{e:#}").contains("l'audit n'a pas d'aperçu"),
        "{e:#}"
    );
    // Ni d'exclusions : il garde tout.
    let o = options(Profil::Audit, Langue::Fr);
    assert!(rendre_sans(&seance_type(), &o, &[0]).is_err());
    assert!(rendre_sans(&seance_type(), &o, &[]).is_ok());
}

/// L'aperçu liste étapes, repères et problèmes avec des indices tous
/// distincts, les problèmes à la fin ; son empreinte est stable pour les
/// mêmes sessions et change dès qu'une étape change.
#[test]
fn l_apercu_est_indexe_et_son_empreinte_suit_les_sessions() {
    let o = options(Profil::CompteRendu, Langue::Fr);
    let a = apercu(&seance_type(), &o).unwrap();
    let indices: BTreeSet<u32> = a.elements.iter().map(|e| e.index).collect();
    assert_eq!(indices.len(), a.elements.len());
    assert!(
        a.elements
            .iter()
            .any(|e| e.genre == Genre::Repere
                && e.repere.as_deref() == Some("Redémarrage du service"))
    );
    let premier_probleme = a
        .elements
        .iter()
        .position(|e| e.genre == Genre::Probleme)
        .expect("le pg_isready sans reprise");
    assert!(a.elements[premier_probleme..]
        .iter()
        .all(|e| e.genre == Genre::Probleme));
    assert_eq!(apercu(&seance_type(), &o).unwrap().empreinte, a.empreinte);
    assert_eq!(a.empreinte.len(), 64);
    // Une sortie qui grandit (session encore ouverte) : autre empreinte.
    let mut autre = seance_type();
    autre[1].etapes[0].sortie.push("/dev/sdb1 40G".into());
    assert_ne!(apercu(&autre, &o).unwrap().empreinte, a.empreinte);
    // La procédure ne nettoie pas comme le compte rendu : autre empreinte.
    assert_ne!(
        apercu(&seance_type(), &options(Profil::Procedure, Langue::Fr))
            .unwrap()
            .empreinte,
        a.empreinte
    );
}

/// Une étape retirée à la relecture disparaît du document, sa numérotation
/// avec elle ; un problème retiré quitte « Problèmes rencontrés » ; un
/// repère retiré aussi. Le reste ne bouge pas.
#[test]
fn les_exclusions_retirent_les_elements_designes() {
    let sessions = seance_type();
    let o = options(Profil::CompteRendu, Langue::Fr);
    let a = apercu(&sessions, &o).unwrap();
    let indice = |pred: &dyn Fn(&super::rendu::ElementApercu) -> bool| {
        a.elements.iter().find(|e| pred(e)).expect("élément").index
    };
    let df = indice(&|e| e.commande.as_deref() == Some("df -h"));
    let pg = indice(&|e| e.genre == Genre::Probleme);
    let repere = indice(&|e| e.genre == Genre::Repere);
    let complet = md(&sessions, &o);
    assert!(complet.contains("df -h"), "{complet}");
    assert!(complet.contains("pg_isready"), "{complet}");
    assert!(complet.contains("Redémarrage du service"), "{complet}");
    let sans = rendre_sans(&sessions, &o, &[df, pg, repere]).unwrap();
    let sans = sans.md.as_str();
    assert!(!sans.contains("df -h"), "{sans}");
    assert!(!sans.contains("pg_isready"), "{sans}");
    assert!(!sans.contains("Redémarrage du service"), "{sans}");
    assert!(sans.contains("sudo systemctl restart nginx"), "{sans}");
    // Sans le problème, la section le dit vide.
    assert!(sans.contains("Aucun"), "{sans}");
    // Un indice inconnu ne retire rien.
    assert_eq!(
        rendre_sans(&sessions, &o, &[9_999]).unwrap().md.as_str(),
        complet
    );
}

/// Le répertoire annoncé (OSC 7) sort dans le compte rendu ; l'aperçu le
/// montre tel que le document l'écrira, masqué, et un répertoire qui change
/// change l'empreinte.
#[test]
fn l_apercu_montre_le_repertoire_tel_que_le_document_l_ecrit() {
    let mut sessions = vec![session_de(vec![etape(
        MINUTE,
        Some("uptime"),
        &["up 3 days"],
    )])];
    sessions[0].etapes[0].cwd = Some(format!("/srv/TOKEN={}", jeton()));
    let o = options(Profil::CompteRendu, Langue::Fr);
    let a = apercu(&sessions, &o).unwrap();
    let cwd = a.elements[0]
        .cwd
        .clone()
        .expect("le répertoire dans l'aperçu");
    assert!(!cwd.contains("Zq9Zq9"), "{cwd}");
    assert!(cwd.starts_with("/srv/"), "{cwd}");
    let d = md(&sessions, &o);
    assert!(!d.contains("Zq9Zq9"), "{d}");
    // Le document écrit ce que l'aperçu a montré (échappé pour le Markdown).
    assert!(
        d.contains(&super::rendu::echapper(&cwd)),
        "« {cwd} » absent de :\n{d}"
    );
    let mut autre = sessions.clone();
    autre[0].etapes[0].cwd = Some("/var/www".into());
    assert_ne!(apercu(&autre, &o).unwrap().empreinte, a.empreinte);
}

/// Le titre et l'auteur viennent de la page ;
/// le natif les borne (200 caractères), et aucun contrôle bidirectionnel
/// n'entre dans le document, ni par eux ni par une sortie.
#[test]
fn titre_et_auteur_bornes_et_controles_bidirectionnels_neutralises() {
    let sessions = [etapes(&session_web())];
    let mut o = options(Profil::Procedure, Langue::Fr);
    o.titre = "t".repeat(201);
    assert!(rendre(&sessions, &o).is_err());
    o.titre = "t".repeat(200);
    assert!(rendre(&sessions, &o).is_ok());
    o.auteur = "Ada\u{202E}ecalevoL".into();
    let d = md(&sessions, &o);
    assert!(!d.contains('\u{202E}') && d.contains("Ada ecalevoL"), "{d}");
    // Une sortie qui porte un contrôle bidirectionnel : remplacé dans le
    // bloc de code.
    let mut s = etapes(&session_web());
    if let Some(e) = s.etapes.iter_mut().find(|e| !e.sortie.is_empty()) {
        e.sortie[0] = "ok\u{202E}lmth.exe\u{2066}".to_owned();
    }
    let d = md(&[s], &options(Profil::Audit, Langue::Fr));
    assert!(!d.contains('\u{202E}') && !d.contains('\u{2066}'), "{d}");
}

/// La plus longue écriture d'une IPv6 (45 caractères) suivie d'un point de
/// fin de phrase est anonymisée dans la procédure réutilisable.
#[test]
fn une_ipv6_de_45_caracteres_suivie_d_un_point_est_anonymisee() {
    let longue = "ffff:ffff:ffff:ffff:ffff:ffff:255.255.255.254";
    assert_eq!(longue.len(), 45);
    let lignes = [format!("joint {longue}."), longue.to_owned()];
    let lignes: Vec<&str> = lignes.iter().map(String::as_str).collect();
    let mut s = session_de(vec![etape(MINUTE, Some("true"), &lignes)]);
    for e in &mut s.etapes {
        e.machine = "srv-web".into();
    }
    let mut o = options(Profil::Procedure, Langue::Fr);
    o.reutilisable = true;
    let d = md(&[s], &o);
    assert!(!d.contains("255.255.255.254"), "{d}");
    assert!(d.contains("<IP_1>."), "{d}");
}

/// Une étape retirée parce qu'elle touche un secret ne disparaît pas sans un
/// mot : l'en-tête dit combien d'étapes sont omises, et combien pour un
/// secret ; l'étape elle-même ne sort pas.
#[test]
fn les_etapes_omises_pour_un_secret_sont_comptees_dans_l_en_tete() {
    let invite = "ada@srv:~$ ";
    let mut e = vec![sortie(0, invite)];
    commande(&mut e, MINUTE, invite, "uptime", "up 3 days\r\n", 0);
    // `export` : ses frappes (rangs 7 et suivants) sont une plage secrète
    // enregistrée par le détecteur vivant.
    commande(&mut e, 2 * MINUTE, invite, "export K=v", "", 0);
    e.push(Evenement::Secret {
        t: 2 * MINUTE + 5,
        from_seq: 7,
        from_byte: 0,
        to_byte: 1,
        origin: crate::journal::OrigineSecret::NoEcho,
        removed: false,
        not_shown: false,
    });
    let s = etapes(&SessionLue {
        resume: resume("", "srv", "ada", T0),
        evenements: e,
    });
    assert!(s.etapes.iter().any(|x| x.retiree_secret), "{:?}", s.etapes);
    let md = rendre(
        std::slice::from_ref(&s),
        &options(Profil::Procedure, Langue::Fr),
    )
    .unwrap()
    .md;
    assert!(md.contains("uptime"), "{}", md.as_str());
    assert!(!md.contains("export K=v"), "{}", md.as_str());
    assert!(
        md.contains("- Étapes omises : 1, dont 1 parce qu'elles touchent un secret\n"),
        "{}",
        md.as_str()
    );
    let en = rendre(&[s], &options(Profil::CompteRendu, Langue::En))
        .unwrap()
        .md;
    assert!(
        en.contains("- Steps left out: 1, including 1 because they touch a secret\n"),
        "{}",
        en.as_str()
    );
}

/// Rien d'omis : pas de ligne dans l'en-tête.
#[test]
fn sans_etape_omise_l_en_tete_ne_dit_rien() {
    let invite = "ada@srv:~$ ";
    let mut e = vec![sortie(0, invite)];
    commande(&mut e, MINUTE, invite, "uptime", "up 3 days\r\n", 0);
    let s = etapes(&SessionLue {
        resume: resume("", "srv", "ada", T0),
        evenements: e,
    });
    let md = rendre(&[s], &options(Profil::Procedure, Langue::Fr))
        .unwrap()
        .md;
    assert!(!md.contains("omises"), "{}", md.as_str());
}

/// Le texte qui suit une commande tapée précédée d'une espace (le conseil de
/// `SECURITY.md` pour une commande qui porte un secret) : il ne doit sortir
/// dans aucune étape, ni dans un document, quel que soit le réglage.
fn rien_d_une_ligne_ecartee(evenements: Vec<Evenement>, temoin: &str) {
    let s = etapes(&SessionLue {
        resume: resume("", "srv", "ada", T0),
        evenements,
    });
    for e in &s.etapes {
        assert!(
            !e.sortie.iter().any(|l| l.contains(temoin))
                && !e.commande.as_deref().unwrap_or_default().contains(temoin),
            "{:?} : {:?}",
            e.commande,
            e.sortie
        );
    }
    for profil in [Profil::Procedure, Profil::CompteRendu] {
        for bits in 0u8..8 {
            let mut o = options(profil, Langue::Fr);
            o.reglage = Reglage {
                nettoyer: bits & 1 != 0,
                sorties_completes: bits & 2 != 0,
                couleurs: bits & 4 != 0,
                garder_secrets: false,
            };
            let d = md(std::slice::from_ref(&s), &o);
            assert!(!d.contains(temoin), "{profil:?} {bits:03b} :\n{d}");
        }
    }
}

/// Sans OSC 133 : la ligne à espace de tête, son écho revenu d'un bloc après
/// l'Entrée, et sa sortie, ne passent pas dans la sortie de `ls`.
#[test]
fn une_commande_a_espace_initiale_ne_sort_dans_aucune_etape_sans_osc_133() {
    let invite = "$ ";
    let mut e = vec![sortie(0, invite)];
    e.push(entree(MINUTE, "ls\r"));
    e.push(sortie(MINUTE, "ls\r\nf1 f2\r\n$ "));
    e.push(cmd(MINUTE + 1, "ls"));
    e.push(code(MINUTE + 2, 0));
    e.push(entree(2 * MINUTE, " outil login S3cretPositionnel\r"));
    e.push(sortie(
        2 * MINUTE,
        " outil login S3cretPositionnel\r\nok S3cretPositionnel\r\n$ ",
    ));
    commande(&mut e, 3 * MINUTE, invite, "pwd", "/home/ada\r\n", 0);
    let s = etapes(&SessionLue {
        resume: resume("", "srv", "ada", T0),
        evenements: e.clone(),
    });
    assert_eq!(s.etapes[0].sortie, ["f1 f2"]);
    assert_eq!(s.etapes[1].sortie, ["/home/ada"]);
    rien_d_une_ligne_ecartee(e, "S3cretPositionnel");
}

/// Même cas, frappe par frappe : l'écho de chaque caractère revient avant
/// l'Entrée.
#[test]
fn une_commande_a_espace_initiale_tapee_lettre_a_lettre_ne_sort_nulle_part() {
    let invite = "$ ";
    let mut e = vec![sortie(0, invite)];
    commande(&mut e, MINUTE, invite, "ls", "f1 f2\r\n", 0);
    for ch in " outil login S3cretPositionnel".chars() {
        e.push(entree(2 * MINUTE, &ch.to_string()));
        e.push(sortie(2 * MINUTE, &ch.to_string()));
    }
    e.push(entree(2 * MINUTE, "\r"));
    e.push(sortie(2 * MINUTE, "\r\nok S3cretPositionnel\r\n$ "));
    commande(&mut e, 3 * MINUTE, invite, "pwd", "/home/ada\r\n", 0);
    rien_d_une_ligne_ecartee(e, "S3cretPositionnel");
}

const A: &str = "\x1b]133;A\x07";
const B: &str = "\x1b]133;B\x07";
const C: &str = "\x1b]133;C\x07";

fn invite_133() -> String {
    format!("{A}$ {B}")
}

/// Avec OSC 133 : une commande sans `C` (erreur de syntaxe) ne prend ni la
/// sortie ni le lancement de la commande à espace de tête qui la suit, et
/// garde son message d'erreur.
#[test]
fn une_commande_sans_c_ne_prend_pas_la_sortie_du_lancement_suivant() {
    let p = invite_133();
    let mut e = vec![sortie(0, &p)];
    e.push(entree(MINUTE, "fi\r"));
    e.push(sortie(MINUTE, "fi\r\n"));
    e.push(cmd(MINUTE + 1, "fi"));
    e.push(sortie(
        MINUTE + 2,
        &format!("bash: syntax error near unexpected token `fi'\r\n\x1b]133;D;2\x07{p}"),
    ));
    e.push(code(MINUTE + 3, 2));
    e.push(entree(2 * MINUTE, " mysql -e S3cretSql\r"));
    e.push(sortie(
        2 * MINUTE,
        &format!(" mysql -e S3cretSql\r\n{C}ERREUR S3cretSql\r\n\x1b]133;D;1\x07{p}"),
    ));
    e.push(entree(3 * MINUTE, "echo ok\r"));
    e.push(sortie(
        3 * MINUTE,
        &format!("echo ok\r\n{C}ok\r\n\x1b]133;D;0\x07{p}"),
    ));
    e.push(cmd(3 * MINUTE + 1, "echo ok"));
    e.push(code(3 * MINUTE + 2, 0));
    let s = etapes(&SessionLue {
        resume: resume("", "srv", "ada", T0),
        evenements: e.clone(),
    });
    assert_eq!(
        s.etapes[0].sortie,
        ["bash: syntax error near unexpected token `fi'"]
    );
    assert_eq!(s.etapes[1].sortie, ["ok"]);
    rien_d_une_ligne_ecartee(e, "S3cretSql");
}

/// Avec OSC 133, tapée en avance pendant qu'une commande tourne : l'écho que
/// le terminal distant en écrit au milieu de la sortie de celle-ci n'y reste
/// pas, et son propre lancement n'est donné à personne.
#[test]
fn une_commande_a_espace_initiale_tapee_en_avance_ne_sort_nulle_part() {
    let p = invite_133();
    let mut e = vec![sortie(0, &p)];
    e.push(entree(MINUTE, "sleep 1\r"));
    e.push(sortie(MINUTE, &format!("sleep 1\r\n{C}")));
    e.push(cmd(MINUTE + 1, "sleep 1"));
    e.push(entree(MINUTE + 10, " outil S3cretAvance\r"));
    e.push(sortie(MINUTE + 10, " outil S3cretAvance\r\n"));
    e.push(sortie(
        MINUTE + 1000,
        &format!("fini\r\n\x1b]133;D;0\x07{p} outil S3cretAvance\r\n{C}ok S3cretAvance\r\n\x1b]133;D;0\x07{p}"),
    ));
    e.push(code(MINUTE + 1001, 0));
    e.push(entree(2 * MINUTE, "pwd\r"));
    e.push(sortie(
        2 * MINUTE,
        &format!("pwd\r\n{C}/home/ada\r\n\x1b]133;D;0\x07{p}"),
    ));
    e.push(cmd(2 * MINUTE + 1, "pwd"));
    e.push(code(2 * MINUTE + 2, 0));
    let s = etapes(&SessionLue {
        resume: resume("", "srv", "ada", T0),
        evenements: e.clone(),
    });
    assert_eq!(s.etapes[0].sortie, ["fini"]);
    assert_eq!(s.etapes[1].sortie, ["/home/ada"]);
    rien_d_une_ligne_ecartee(e, "S3cretAvance");
}

/// Une sortie dont la dernière ligne imite la mention du nettoyage (serveur
/// hostile, `cat` d'un ancien document) reste une ligne de sortie : le
/// document n'affirme pas des lignes omises qui ne l'ont pas été.
#[test]
fn une_sortie_qui_imite_la_mention_reste_une_sortie() {
    let s = session_de(vec![etape(
        MINUTE,
        Some("cat vieux.md"),
        &["début", "… 999 lignes omises"],
    )]);
    for reglage in [Reglage::nettoye(), Reglage::par_defaut(Profil::Procedure)] {
        let mut o = options(Profil::Procedure, Langue::Fr);
        o.reglage = reglage;
        let d = md(std::slice::from_ref(&s), &o);
        assert!(!d.contains("*… 999 lignes omises*"), "{d}");
        assert!(d.contains("début\n… 999 lignes omises\n```"), "{d}");
    }
}

/// Une saisie retirée du journal à l'écriture (`secret` qui porte
/// `removed`) : l'audit, qui liste les secrets tapés, dit qu'elle a été
/// retirée et sa longueur, dans les deux langues, sans bloc de texte ni
/// remplissage ; le texte d'un journal d'avant y reste listé.
#[test]
fn l_audit_dit_une_saisie_retiree_du_journal_sans_la_montrer() {
    let session = |retire: bool| {
        let e = vec![
            sortie(0, "ada@srv:~$ "),
            entree(1, "sudo -v\r"),
            sortie(1, "sudo -v\r\n[sudo] password for ada: "),
            Evenement::Cmd {
                t: 2,
                line: "sudo -v".into(),
                cwd: None,
            },
            entree(3, if retire { "*******\r" } else { "hunter2\r" }),
            Evenement::Secret {
                t: 3,
                from_seq: 1,
                from_byte: 0,
                to_byte: 7,
                origin: crate::journal::OrigineSecret::Prompt,
                removed: retire,
                not_shown: false,
            },
            sortie(4, "\r\nada@srv:~$ "),
        ];
        etapes(&SessionLue {
            resume: resume("srv-web", "10.0.0.5", "ada", T0),
            evenements: e,
        })
    };
    let fr = md(&[session(true)], &options(Profil::Audit, Langue::Fr));
    assert!(
        fr.contains(
            "invite de mot de passe\n\nSaisie retirée du journal à l'enregistrement (7 octets) : son texte n'a pas été écrit.\n"
        ),
        "{fr}"
    );
    assert!(!fr.contains("*******"), "{fr}");
    assert!(!fr.contains("hunter2"), "{fr}");
    let en = md(&[session(true)], &options(Profil::Audit, Langue::En));
    assert!(
        en.contains(
            "Input removed from the log when recorded (7 bytes): its text was not written.\n"
        ),
        "{en}"
    );
    // Un journal d'avant la retenue garde son texte, que l'audit liste.
    let avant = md(&[session(false)], &options(Profil::Audit, Langue::Fr));
    assert!(avant.contains("hunter2"), "{avant}");
    assert!(!avant.contains("Saisie retirée"), "{avant}");
}
