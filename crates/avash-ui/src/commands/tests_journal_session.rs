//! Le journal de session branché sur de vraies sessions : le serveur SSH en
//! mémoire du cœur, en compte
//! `terminal` (écho d'un vrai terminal, lecture sans écho après `read -s`),
//! le trousseau simulé (`AVASH_TROUSSEAU=memoire`, posé par
//! `with_ssh_config`), et un répertoire de journal propre à chaque test.

use super::tests::{app_de_test_avec, ecouter, with_ssh_config};
use super::*;
use crate::journal_session::{self, JournalSessions};
use avash::journal::{self, cles, index, relire, Etat, Evenement, OrigineSecret, Relecture};
use avash::testutil::serveur_ssh::{lancer_serveur, temp_key_path, COMPTE_TERMINAL};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::Manager as _;

type AppDeTest = tauri::App<tauri::test::MockRuntime>;
type Recus = Arc<Mutex<Vec<serde_json::Value>>>;

/// Une application dont le journal écrit dans `dir`, fil du journal démarré.
fn demarrer(journal: JournalSessions) -> AppDeTest {
    let app = app_de_test_avec(journal);
    app.state::<JournalSessions>()
        .demarrer(app.handle().clone());
    app
}

/// Ouvre l'onglet `id` sur le serveur de test, en compte `terminal`, par le
/// vrai chemin de la commande (`pty_open_manual` puis `open_on_target`).
async fn ouvrir_ssh(app: &AppDeTest, id: u64, port: u16) -> String {
    pty_open_manual(
        app.handle().clone(),
        app.state::<SessionStore>(),
        id,
        "127.0.0.1".into(),
        Some(port),
        COMPTE_TERMINAL.into(),
        None,
        Some(temp_key_path().display().to_string()),
        80,
        24,
    )
    .await
    .expect("ouverture de la session de test")
}

/// Le texte reçu par le terminal de l'onglet `id`, dans l'ordre.
fn texte_recu(sorties: &Recus, id: u64) -> String {
    sorties
        .lock()
        .unwrap()
        .iter()
        .filter(|v| v["id"] == id)
        .filter_map(|v| v["data"].as_str().map(str::to_owned))
        .collect()
}

/// Attend que le terminal de l'onglet `id` ait affiché `motif`.
async fn attendre_sortie(sorties: &Recus, id: u64, motif: &str) {
    for _ in 0..500 {
        if texte_recu(sorties, id).contains(motif) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "jamais affiché : {motif:?} ; reçu : {:?}",
        texte_recu(sorties, id)
    );
}

/// Attend un événement `journal-etat` de l'onglet `id` dans l'état `etat`, et
/// rend son détail.
async fn attendre_etat(etats: &Recus, id: u64, etat: &str, rang: usize) -> serde_json::Value {
    for _ in 0..500 {
        let vus: Vec<serde_json::Value> = etats
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v["id"] == id && v["etat"] == etat)
            .cloned()
            .collect();
        if let Some(v) = vus.get(rang) {
            return v["detail"].clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "jamais vu : journal-etat {etat} n° {rang} pour l'onglet {id} ; vus : {:?}",
        etats.lock().unwrap()
    );
}

async fn ecrire(app: &AppDeTest, id: u64, data: &str, secret: Option<bool>) {
    pty_write(app.state::<SessionStore>(), id, data.into(), secret)
        .await
        .expect("frappe");
}

/// Ferme l'onglet comme le front, puis attend que le fil du journal ait tout
/// traité (clôture du fichier et de l'index comprises).
async fn fermer(app: &AppDeTest, id: u64) {
    pty_close(app.handle().clone(), app.state::<SessionStore>(), id)
        .await
        .unwrap();
    app.state::<JournalSessions>().attendre_le_calme().await;
}

/// Le jeu de clés du trousseau simulé (partagé par tout le processus).
fn jeu(dir: &Path) -> cles::JeuDeCles {
    cles::charger_ou_creer(dir)
        .expect("jeu du trousseau simulé")
        .jeu
}

/// Les `.avj` de session sous `dir/AAAA/MM/`.
fn sessions_du_journal(dir: &Path) -> Vec<PathBuf> {
    let mut trouves = Vec::new();
    let Ok(annees) = std::fs::read_dir(dir) else {
        return trouves;
    };
    for annee in annees.flatten().filter(|a| a.path().is_dir()) {
        for mois in std::fs::read_dir(annee.path()).unwrap().flatten() {
            for f in std::fs::read_dir(mois.path()).unwrap().flatten() {
                if f.path().extension().is_some_and(|e| e == "avj") {
                    trouves.push(f.path());
                }
            }
        }
    }
    trouves
}

/// Relit l'unique session du journal.
fn relire_seule(dir: &Path) -> Relecture {
    let fichiers = sessions_du_journal(dir);
    assert_eq!(fichiers.len(), 1, "{fichiers:?}");
    relire(&fichiers[0], &jeu(dir).cles).expect("relecture")
}

/// Les données des événements `In`, dans l'ordre.
fn entrees(r: &Relecture) -> Vec<String> {
    r.evenements
        .iter()
        .filter_map(|e| match e {
            Evenement::In { data, .. } => Some(data.clone()),
            _ => None,
        })
        .collect()
}

/// Les plages `secret` : (`from_seq`, `from_byte`, `to_byte`, `origin`), une
/// fois chacune (un `secret` noté une seconde fois, avec `not_shown`, désigne
/// la même plage).
fn secrets(r: &Relecture) -> Vec<(u64, u64, u64, OrigineSecret)> {
    let mut plages = Vec::new();
    for e in &r.evenements {
        if let Evenement::Secret {
            from_seq,
            from_byte,
            to_byte,
            origin,
            ..
        } = e
        {
            let plage = (*from_seq, *from_byte, *to_byte, *origin);
            if !plages.contains(&plage) {
                plages.push(plage);
            }
        }
    }
    plages
}

/// Les plages que l'écriture a dites non montrées à l'écran (`not_shown`).
fn non_montrees(r: &Relecture) -> Vec<(u64, u64, u64)> {
    r.evenements
        .iter()
        .filter_map(|e| match e {
            Evenement::Secret {
                from_seq,
                from_byte,
                to_byte,
                not_shown: true,
                ..
            } => Some((*from_seq, *from_byte, *to_byte)),
            _ => None,
        })
        .collect()
}

/// Chaque `secret` dit sa saisie retirée du journal (`removed`).
fn tous_retires(r: &Relecture) -> bool {
    r.evenements.iter().all(|e| match e {
        Evenement::Secret { removed, .. } => *removed,
        _ => true,
    })
}

/// L'unique session du journal, événements **tels qu'écrits** : avant que la
/// relecture ne rassemble les frappes retenues et n'écarte un `in_text` en
/// double ou discordant.
fn brut_seule(dir: &Path) -> Relecture {
    let fichiers = sessions_du_journal(dir);
    assert_eq!(fichiers.len(), 1, "{fichiers:?}");
    avash::journal::relire_brut(&fichiers[0], &jeu(dir).cles).expect("lecture brute")
}

/// Le texte de `secret` n'est dans aucun événement du fichier, sous aucune
/// forme : ni dans les frappes, ni dans une commande ou une note, ni dans la
/// sortie. `brut` est la lecture brute (`relire_brut`) : tout le clair du
/// fichier, y compris ce que la relecture ordinaire écarterait. Aucune frappe
/// n'y est écrite sans retenue (`in`).
fn nulle_part(brut: &Relecture, secret: &str) -> bool {
    assert!(
        !brut
            .evenements
            .iter()
            .any(|e| matches!(e, Evenement::In { .. })),
        "des frappes écrites sans retenue"
    );
    brut.evenements.iter().all(|e| {
        !serde_json::to_string(e)
            .expect("événement en JSON")
            .contains(secret)
    })
}

/// La sortie journalisée, mise bout à bout.
fn sortie(r: &Relecture) -> String {
    r.evenements
        .iter()
        .filter_map(|e| match e {
            Evenement::Out { data, .. } => Some(data.as_str()),
            _ => None,
        })
        .collect()
}

/// Le numéro d'ordre (parmi les `In`) de l'entrée `data`.
fn rang_de(r: &Relecture, data: &str) -> u64 {
    let rang = entrees(r)
        .iter()
        .position(|d| d == data)
        .unwrap_or_else(|| panic!("aucune entrée {data:?} dans {:?}", entrees(r)));
    u64::try_from(rang).unwrap()
}

/// Le répertoire du journal du test, sous le `HOME` isolé.
fn racine(g: &super::tests::HomeGuard) -> PathBuf {
    g.dir.join("journal-sessions")
}

#[tokio::test]
async fn une_session_ssh_ecrit_meta_out_in_resize_et_end() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::enregistrant(dir.clone()));
    let etats = ecouter(&app, "journal-etat");
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    attendre_sortie(&sorties, 1, "PTY(xterm-256color 80x24)").await;
    ecrire(&app, 1, "echo bonjour\r", None).await;
    attendre_sortie(&sorties, 1, "echo bonjour\r\n").await;
    pty_resize(
        app.handle().clone(),
        app.state::<SessionStore>(),
        1,
        100,
        30,
    )
    .await
    .unwrap();
    attendre_sortie(&sorties, 1, "RESIZED:100x30").await;
    fermer(&app, 1).await;

    let r = relire_seule(&dir);
    assert_eq!(r.etat, Etat::Intacte);
    match &r.evenements[0] {
        Evenement::Meta {
            ts,
            protocol,
            host,
            port,
            user,
            alias,
            host_key,
            app_version,
            tz_offset_min,
        } => {
            assert_eq!(protocol, "ssh");
            assert_eq!(host, "127.0.0.1");
            assert_eq!(*port, u32::from(serveur.port));
            assert_eq!(user.as_deref(), Some(COMPTE_TERMINAL));
            assert_eq!(alias, &format!("{COMPTE_TERMINAL}@127.0.0.1"));
            assert!(
                host_key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("SHA256:")),
                "{host_key:?}"
            );
            assert_eq!(app_version, env!("CARGO_PKG_VERSION"));
            assert_eq!(*tz_offset_min, journal::decalage_local_minutes());
            assert!(ts.ends_with('Z') && ts.len() == 24, "{ts}");
        }
        autre => panic!("le premier événement n'est pas meta : {autre:?}"),
    }
    let texte = sortie(&r);
    assert!(texte.contains("PTY(xterm-256color 80x24)"), "{texte:?}");
    assert!(texte.contains("echo bonjour\r\n"), "{texte:?}");
    assert_eq!(entrees(&r), ["echo bonjour\r"]);
    assert!(r.evenements.iter().any(|e| matches!(
        e,
        Evenement::Resize {
            cols: 100,
            rows: 30,
            ..
        }
    )));
    assert!(
        matches!(r.evenements.last(), Some(Evenement::End { reason, .. }) if reason == "closed"),
        "{:?}",
        r.evenements.last()
    );
    assert_eq!(
        *etats.lock().unwrap(),
        [serde_json::json!({ "id": 1, "etat": "actif", "detail": null })]
    );
}

/// Le front passe `secret: true` pour un mot de passe qu'il
/// injecte. Toute l'entrée est alors retirée du journal (il n'en reste que le
/// remplissage, de sa longueur) et couverte par un `secret` « injected ».
#[tokio::test]
async fn une_frappe_injectee_marquee_secret_produit_un_evenement_secret_injected() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::enregistrant(dir.clone()));
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    attendre_sortie(&sorties, 1, "PTY(").await;
    ecrire(&app, 1, "ls\r", None).await;
    attendre_sortie(&sorties, 1, "ls\r\n").await;
    ecrire(&app, 1, "s3cr3t-injecté\r", Some(true)).await;
    attendre_sortie(&sorties, 1, "s3cr3t-injecté\r\n").await;
    fermer(&app, 1).await;

    let r = relire_seule(&dir);
    let octets = "s3cr3t-injecté\r".len();
    // La frappe ordinaire est l'entrée n° 0, entière ; l'injectée n'est plus
    // que du remplissage.
    assert_eq!(entrees(&r), ["ls\r".to_owned(), "*".repeat(octets)]);
    let rang = 1;
    let longueur = u64::try_from(octets).unwrap();
    assert!(
        secrets(&r).contains(&(rang, 0, longueur, OrigineSecret::Injected)),
        "{:?}",
        secrets(&r)
    );
    assert!(tous_retires(&r), "{:?}", r.evenements);
    assert!(
        entrees(&r).iter().all(|e| !e.contains("s3cr3t")),
        "{:?}",
        entrees(&r)
    );
    assert!(
        secrets(&r).iter().all(|s| s.0 != 0),
        "la frappe ordinaire n'est pas un secret : {:?}",
        secrets(&r)
    );
}

/// Un mot de passe tapé à une lecture sans écho (`read -s`), suivi d'une
/// commande ordinaire : seul le premier est retiré, de bout en bout sur une
/// vraie session, et son texte n'est dans aucun événement du fichier.
#[tokio::test]
async fn une_saisie_sans_echo_produit_un_evenement_secret_no_echo() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::enregistrant(dir.clone()));
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    attendre_sortie(&sorties, 1, "PTY(").await;
    ecrire(&app, 1, "read -s\r", None).await;
    attendre_sortie(&sorties, 1, "read -s\r\n").await;
    ecrire(&app, 1, "hunter2\r", None).await;
    ecrire(&app, 1, "echo fini\r", None).await;
    attendre_sortie(&sorties, 1, "echo fini\r\n").await;
    fermer(&app, 1).await;

    let r = relire_seule(&dir);
    assert!(
        !sortie(&r).contains("hunter2"),
        "le serveur ne l'a pas renvoyé"
    );
    assert_eq!(entrees(&r), ["read -s\r", "*******\r", "echo fini\r"]);
    let rang = rang_de(&r, "*******\r");
    assert_eq!(
        secrets(&r),
        [(rang, 0, 7, OrigineSecret::NoEcho)],
        "seul « hunter2 » est un secret"
    );
    assert!(tous_retires(&r), "{:?}", r.evenements);
    let brut = brut_seule(&dir);
    assert!(nulle_part(&brut, "hunter2"), "{:?}", brut.evenements);
    assert!(nulle_part(&brut, "hunt"), "{:?}", brut.evenements);
    assert!(nulle_part(&brut, "ter2"), "{:?}", brut.evenements);
}

/// La relecture rejoue le détecteur sur les `in` et `out`
/// du fichier pour retrouver un `secret` dont le verdict n'aurait jamais été
/// écrit. Ce rejeu n'a de sens que si sa numérotation des `in` est celle du
/// journal vivant : sur une vraie session (écho d'un vrai terminal, `read
/// -s`, frappes envoyées par `pty_write`), les plages relues et recalculées
/// sont exactement celles que le journal a notées, remplissage compris. La
/// commande qui suit le mot de passe, sur sa propre ligne, reste : l'écriture
/// a jugé, texte en main, que l'écran n'a pas montré la saisie (`not_shown`).
#[tokio::test]
async fn les_plages_relues_sont_celles_du_journal_vivant() {
    use avash::journal::doc::lecture::{ResumeSession, SessionLue};
    use avash::journal::doc::modele::{etapes, plages_recalculees};
    use avash::journal::secrets_terminal::PlageSecrete;
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::enregistrant(dir.clone()));
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    attendre_sortie(&sorties, 1, "PTY(").await;
    ecrire(&app, 1, "read -s\r", None).await;
    attendre_sortie(&sorties, 1, "read -s\r\n").await;
    journal_session_cmd(app.state::<SessionStore>(), 1, "read -s".into(), None)
        .await
        .unwrap();
    ecrire(&app, 1, "hunter2\r", None).await;
    for c in ["e", "c", "h", "o", " ", "f", "i", "n", "i", "\r"] {
        ecrire(&app, 1, c, None).await;
    }
    attendre_sortie(&sorties, 1, "echo fini\r\n").await;
    journal_session_cmd(app.state::<SessionStore>(), 1, "echo fini".into(), None)
        .await
        .unwrap();
    fermer(&app, 1).await;

    let r = relire_seule(&dir);
    assert_eq!(r.etat, Etat::Intacte);
    let notees: Vec<PlageSecrete> = secrets(&r)
        .into_iter()
        .map(|(from_seq, from_byte, to_byte, origine)| PlageSecrete {
            from_seq,
            from_byte,
            to_byte,
            origine,
        })
        .collect();
    assert_eq!(
        notees,
        [PlageSecrete {
            from_seq: rang_de(&r, "*******\r"),
            from_byte: 0,
            to_byte: 7,
            origine: OrigineSecret::NoEcho,
        }]
    );
    assert_eq!(plages_recalculees(&r.evenements), notees);
    let session = SessionLue {
        resume: ResumeSession {
            id: "test".into(),
            ouverture: std::time::SystemTime::UNIX_EPOCH,
            fin: None,
            protocole: "ssh".into(),
            hote: "127.0.0.1".into(),
            utilisateur: COMPTE_TERMINAL.into(),
            alias: String::new(),
            decalage_min: None,
            etat: r.etat.clone(),
            en_cours: false,
        },
        evenements: r.evenements.clone(),
    };
    let s = etapes(&session);
    assert_eq!(s.plages_secretes, notees);
    assert_eq!(
        s.etapes
            .iter()
            .map(|e| (e.commande.as_deref(), e.retiree_secret))
            .collect::<Vec<_>>(),
        [(Some("read -s"), false), (Some("echo fini"), false)]
    );
    assert_eq!(non_montrees(&r), [(rang_de(&r, "*******\r"), 0, 7)]);
    assert_eq!(s.saisies_secretes.len(), 1);
    assert!(s.saisies_secretes[0].texte.is_empty());
    assert_eq!(s.saisies_secretes[0].retires, Some(7));
}

/// Un journal qui ne peut pas naître (ici, l'année du chemin est
/// un fichier) n'empêche pas la session de s'ouvrir ni de servir, et l'onglet
/// le dit.
#[tokio::test]
async fn un_journal_impossible_a_creer_n_empeche_pas_la_session() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    std::fs::create_dir_all(&dir).unwrap();
    let annee = &journal::ts_iso(std::time::SystemTime::now())[0..4];
    std::fs::write(dir.join(annee), b"pas un repertoire").unwrap();
    let app = demarrer(JournalSessions::enregistrant(dir.clone()));
    let etats = ecouter(&app, "journal-etat");
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    let detail = attendre_etat(&etats, 1, "alerte", 0).await;
    assert!(
        detail.as_str().is_some_and(|d| d.contains("impossible")),
        "{detail:?}"
    );
    ecrire(&app, 1, "echo toujours\r", None).await;
    attendre_sortie(&sorties, 1, "echo toujours\r\n").await;
    assert_eq!(
        open_sessions(app.state::<SessionStore>())
            .iter()
            .map(|o| o.id)
            .collect::<Vec<_>>(),
        [1]
    );
    fermer(&app, 1).await;
    assert_eq!(sessions_du_journal(&dir), Vec::<PathBuf>::new());
}

#[tokio::test]
async fn la_fermeture_de_l_onglet_clot_le_journal_et_l_index() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::enregistrant(dir.clone()));
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    attendre_sortie(&sorties, 1, "PTY(").await;
    ecrire(&app, 1, "uptime\r", None).await;
    attendre_sortie(&sorties, 1, "uptime\r\n").await;
    fermer(&app, 1).await;

    let r = relire_seule(&dir);
    assert_eq!(r.etat, Etat::Intacte);
    let evenements = index::lire_evenements(&dir, &jeu(&dir).cles).unwrap();
    assert!(
        evenements
            .iter()
            .any(|e| matches!(e, Evenement::SessionOpened { id, .. } if *id == r.id)),
        "{evenements:?}"
    );
    let chaine = r
        .dernier_sceau
        .chain
        .iter()
        .fold(String::new(), |mut h, o| {
            use std::fmt::Write as _;
            let _ = write!(h, "{o:02x}");
            h
        });
    assert!(
        evenements.iter().any(|e| matches!(
            e,
            Evenement::SessionClosed { id, seq, chain, .. }
                if *id == r.id && *seq == r.dernier_sceau.seq && *chain == chaine
        )),
        "{evenements:?}"
    );
}

/// Un pseudo-terminal : le maître, et le chemin de l'esclave, qui tient lieu
/// de port série.
#[cfg(target_os = "linux")]
fn pty() -> (nix::pty::PtyMaster, String) {
    use nix::fcntl::OFlag;
    let maitre = nix::pty::posix_openpt(OFlag::O_RDWR | OFlag::O_NOCTTY).unwrap();
    nix::pty::grantpt(&maitre).unwrap();
    nix::pty::unlockpt(&maitre).unwrap();
    let chemin = nix::pty::ptsname_r(&maitre).unwrap();
    (maitre, chemin)
}

/// Même relais et même `pty_write` que SSH : la console série est journalisée
/// de la même façon, avec son chemin pour hôte et son débit pour port.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn une_console_serie_est_journalisee() {
    use std::io::{Read as _, Write as _};
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::enregistrant(dir.clone()));
    let sorties = ecouter(&app, "pty-output");
    let (mut maitre, esclave) = pty();
    serie_open(
        app.handle().clone(),
        app.state::<SessionStore>(),
        1,
        esclave.clone(),
        115_200,
    )
    .await
    .unwrap();
    ecrire(&app, 1, "show version\r", None).await;
    let mut lecteur = std::fs::File::from(nix::unistd::dup(&maitre).unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut lu = Vec::new();
        let mut tampon = [0u8; 64];
        while !lu.ends_with(b"show version\r") {
            match lecteur.read(&mut tampon) {
                Ok(0) | Err(_) => break,
                Ok(n) => lu.extend_from_slice(&tampon[..n]),
            }
        }
        let _ = tx.send(lu);
    });
    rx.recv_timeout(Duration::from_secs(2))
        .expect("rien n'est arrivé au port");
    // L'équipement renvoie l'écho de la commande, puis sa réponse : sans
    // écho, la ligne tapée serait prise pour une saisie secrète et retirée.
    maitre
        .write_all(b"show version\r\nequipement-test v1\r\n")
        .unwrap();
    attendre_sortie(&sorties, 1, "equipement-test v1").await;
    fermer(&app, 1).await;

    let r = relire_seule(&dir);
    assert_eq!(r.etat, Etat::Intacte);
    match &r.evenements[0] {
        Evenement::Meta {
            protocol,
            host,
            port,
            user,
            host_key,
            ..
        } => {
            assert_eq!(protocol, "serial");
            assert_eq!(host, &esclave);
            assert_eq!(*port, 115_200, "le débit, au-delà d'un u16");
            assert!(user.is_none() && host_key.is_none());
        }
        autre => panic!("le premier événement n'est pas meta : {autre:?}"),
    }
    assert_eq!(entrees(&r), ["show version\r"]);
    assert!(
        sortie(&r).contains("equipement-test v1"),
        "{:?}",
        sortie(&r)
    );
    assert!(matches!(r.evenements.last(), Some(Evenement::End { .. })));
}

/// Un disque simulé : garde ce qu'on lui écrit, et refuse tout quand il est
/// plein.
#[derive(Clone, Default)]
struct DisqueSimule {
    octets: Arc<Mutex<Vec<u8>>>,
    plein: Arc<std::sync::atomic::AtomicBool>,
}

impl std::io::Write for DisqueSimule {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.plein.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::StorageFull,
                "disque plein (simulé)",
            ));
        }
        self.octets.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Le disque se remplit en pleine session. La session
/// continue, l'onglet passe en alerte puis en revient, une note dit combien
/// d'événements ont été perdus, et la relecture n'est jamais « altérée ».
#[tokio::test]
async fn le_disque_plein_en_cours_de_session_ne_coupe_pas_la_session() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let disque = DisqueSimule::default();
    let journal = JournalSessions::enregistrant(dir.clone());
    let d = disque.clone();
    journal.injecter_sortie(Box::new(move || Box::new(d.clone())));
    let app = demarrer(journal);
    let etats = ecouter(&app, "journal-etat");
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    attendre_sortie(&sorties, 1, "PTY(").await;

    disque
        .plein
        .store(true, std::sync::atomic::Ordering::SeqCst);
    ecrire(&app, 1, "echo un\r", None).await;
    attendre_sortie(&sorties, 1, "echo un\r\n").await;
    let detail = attendre_etat(&etats, 1, "alerte", 0).await;
    assert!(
        detail.as_str().is_some_and(|d| d.contains("disque plein")),
        "{detail:?}"
    );
    // Au-delà de 10 000 événements en attente, l'écrivain jette et compte.
    let onglet = app.state::<SessionStore>().inner.lock().unwrap()[&1]
        .journal
        .clone();
    for _ in 0..10_050 {
        journal_session::noter_sortie(&onglet, "x");
    }
    disque
        .plein
        .store(false, std::sync::atomic::Ordering::SeqCst);
    // Le vidage suivant (ici forcé, d'ordinaire au prochain message du
    // terminal) écrit ce qui attendait, note la perte et sort de l'alerte.
    journal_session::vider_maintenant(app.handle(), &onglet);
    attendre_etat(&etats, 1, "actif", 1).await;
    ecrire(&app, 1, "echo deux\r", None).await;
    attendre_sortie(&sorties, 1, "echo deux\r\n").await;
    fermer(&app, 1).await;

    let ouverte = index::lire_evenements(&dir, &jeu(&dir).cles)
        .unwrap()
        .iter()
        .find_map(|e| match e {
            Evenement::SessionOpened { file, .. } => Some(file.clone()),
            _ => None,
        })
        .expect("l'index connaît la session");
    let chemin = dir.join(&ouverte);
    std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
    std::fs::write(&chemin, &*disque.octets.lock().unwrap()).unwrap();
    let r = relire(&chemin, &jeu(&dir).cles).unwrap();
    assert!(
        matches!(r.etat, Etat::Intacte | Etat::Tronquee),
        "{:?}",
        r.etat
    );
    let perdus = r.evenements.iter().find_map(|e| match e {
        Evenement::Note { text, .. } => text
            .strip_suffix(" events lost")
            .and_then(|n| n.parse::<u64>().ok()),
        _ => None,
    });
    assert!(perdus.is_some_and(|n| n > 0), "{perdus:?}");
    assert!(entrees(&r).iter().any(|d| d == "echo deux\r"));
}

/// Une seconde instance d'Avash (le verrou de l'index déjà tenu) travaille
/// sans journal, et le dit sur chaque onglet.
#[tokio::test]
async fn une_seconde_instance_n_enregistre_pas_et_le_dit() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let premiere = cles::charger_ou_creer(&dir).unwrap();
    let _tenu = index::Index::ouvrir(&dir, &premiere.jeu, premiere.provenance).unwrap();
    // Attente large : ce test vérifie la seconde instance, pas le délai de 3 s,
    // que l'initialisation (réessai du verrou compris) dépasse sur un
    // exécuteur lent.
    let app =
        demarrer(JournalSessions::enregistrant(dir.clone()).avec_attente(Duration::from_secs(60)));
    let etats = ecouter(&app, "journal-etat");
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    let detail = attendre_etat(&etats, 1, "alerte", 0).await;
    assert_eq!(
        detail.as_str(),
        Some(journal_session::TENU_PAR_UNE_AUTRE_INSTANCE)
    );
    ecrire(&app, 1, "echo seconde\r", None).await;
    attendre_sortie(&sorties, 1, "echo seconde\r\n").await;
    fermer(&app, 1).await;
    assert_eq!(sessions_du_journal(&dir), Vec::<PathBuf>::new());
}

/// L'identifiant de session d'un `.avj` (`AAAAMMJJ-HHMMSS-<id>.avj`).
fn id_du_fichier(chemin: &Path) -> String {
    let nom = chemin.file_stem().unwrap().to_str().unwrap();
    nom.rsplit('-').next().unwrap().to_owned()
}

/// Le protocole de scellement tourne pour chaque journal vivant : un `seal`
/// de la session arrive dans l'index sans attendre sa clôture.
#[tokio::test]
async fn un_journal_vivant_est_scelle_periodiquement() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::enregistrant(dir.clone()).avec_periodes(
        Duration::from_millis(20),
        Duration::from_secs(3600),
        Duration::from_secs(3600),
    ));
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    attendre_sortie(&sorties, 1, "PTY(").await;
    ecrire(&app, 1, "date\r", None).await;
    attendre_sortie(&sorties, 1, "date\r\n").await;
    let fichiers = sessions_du_journal(&dir);
    assert_eq!(fichiers.len(), 1);
    let id = id_du_fichier(&fichiers[0]);
    let mut scelle = false;
    for _ in 0..200 {
        app.state::<JournalSessions>().attendre_le_calme().await;
        let evenements = index::lire_evenements(&dir, &jeu(&dir).cles).unwrap();
        if evenements
            .iter()
            .any(|e| matches!(e, Evenement::Seal { id: i, seq, .. } if *i == id && *seq > 0))
        {
            scelle = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(scelle, "aucun sceau de la session vivante dans l'index");
    fermer(&app, 1).await;
}

/// L'index ne doit pas grossir d'un sceau par
/// période et par session inactive. Une session qui n'avance plus n'est plus
/// scellée, si nombreuses que soient les périodes écoulées.
#[tokio::test]
async fn une_session_inactive_n_est_pas_rescellee() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::enregistrant(dir.clone()).avec_periodes(
        Duration::from_millis(20),
        Duration::from_secs(3600),
        Duration::from_secs(3600),
    ));
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    attendre_sortie(&sorties, 1, "PTY(").await;
    ecrire(&app, 1, "date\r", None).await;
    attendre_sortie(&sorties, 1, "date\r\n").await;
    let id = id_du_fichier(&sessions_du_journal(&dir)[0]);
    let sceaux = || {
        index::lire_evenements(&dir, &jeu(&dir).cles)
            .unwrap()
            .iter()
            .filter(|e| matches!(e, Evenement::Seal { id: i, .. } if *i == id))
            .count()
    };
    // Le temps que la sortie s'arrête et que le dernier sceau soit posé.
    tokio::time::sleep(Duration::from_millis(300)).await;
    app.state::<JournalSessions>().attendre_le_calme().await;
    let avant = sceaux();
    assert!(avant >= 1, "la session active a été scellée");
    // Vingt-cinq périodes sans rien de neuf.
    tokio::time::sleep(Duration::from_millis(500)).await;
    app.state::<JournalSessions>().attendre_le_calme().await;
    assert_eq!(sceaux(), avant, "sceaux répétés pour une session inactive");
    fermer(&app, 1).await;
}

/// À l'arrêt de l'application, les journaux encore ouverts se closent
/// (« shutdown »), puis l'index.
#[tokio::test]
async fn l_arret_de_l_application_clot_les_journaux_et_l_index() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::enregistrant(dir.clone()));
    let etats = ecouter(&app, "journal-etat");
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    attendre_sortie(&sorties, 1, "PTY(").await;
    ecrire(&app, 1, "whoami\r", None).await;
    attendre_sortie(&sorties, 1, "whoami\r\n").await;
    // Deux demandes concurrentes (le front avant une mise à jour, puis la
    // sortie normale) : chacune ne rend la main qu'une fois tout clos, et la
    // seconde ne refait rien.
    let (premier, second) = tokio::join!(
        journal_arreter(app.handle().clone()),
        journal_arreter(app.handle().clone())
    );
    premier.unwrap();
    second.unwrap();
    let h = app.handle().clone();
    tokio::task::spawn_blocking(move || h.state::<JournalSessions>().arreter())
        .await
        .unwrap();

    // L'onglet reste ouvert (installation qui échoue, redémarrage refusé) :
    // il ne doit plus se dire « actif ».
    let detail = attendre_etat(&etats, 1, "alerte", 0).await;
    assert_eq!(detail.as_str(), Some(journal_session::JOURNAL_ARRETE));
    let r = relire_seule(&dir);
    assert_eq!(r.etat, Etat::Intacte);
    assert!(
        matches!(r.evenements.last(), Some(Evenement::End { reason, .. }) if reason == "shutdown"),
        "{:?}",
        r.evenements.last()
    );
    let idx = index::relire_index(&dir.join(index::NOM_INDEX), &jeu(&dir).cles).unwrap();
    assert_eq!(idx.etat, Etat::Intacte, "l'index est clos");
    // L'onglet se ferme ensuite sans rien casser : plus de journal à clore.
    pty_close(app.handle().clone(), app.state::<SessionStore>(), 1)
        .await
        .unwrap();
}

/// Un collage de plusieurs centaines de kilooctets (caractères de deux
/// octets) est découpé en entrées d'au plus 64 Kio, coupées entre deux
/// caractères, et un secret injecté les couvre toutes : il n'en reste que le
/// remplissage, octet pour octet.
#[test]
fn un_gros_collage_est_decoupe_a_64_kio_et_reste_couvert() {
    let dir = std::env::temp_dir().join(format!("avash-collage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cle = avash::journal::CleMaitresse::aleatoire();
    let disque = DisqueSimule::default();
    let ecrivain = avash::journal::Ecrivain::creer(
        &dir,
        &cle,
        std::time::SystemTime::now(),
        Box::new(disque.clone()),
    )
    .unwrap();
    // La relecture exige le nom que l'écrivain a choisi (il porte l'id).
    let chemin = ecrivain.chemin().to_owned();
    let onglet = journal_session::onglet_de_test(ecrivain);
    let collage = "é".repeat(100_000);
    journal_session::noter_entree(&onglet, &collage, true, true);
    let pris = onglet.lock().unwrap().take().unwrap();
    pris.clore_pour_test();
    std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
    std::fs::write(&chemin, &*disque.octets.lock().unwrap()).unwrap();
    let r = relire(&chemin, &[cle]).unwrap();
    let morceaux = entrees(&r);
    assert_eq!(r.etat, Etat::Intacte);
    assert!(morceaux.len() >= 4, "{}", morceaux.len());
    assert!(morceaux
        .iter()
        .all(|m| m.len() <= journal_session::MORCEAU_MAX));
    assert_eq!(morceaux.concat(), "*".repeat(collage.len()));
    assert!(tous_retires(&r));
    assert!(r
        .evenements
        .iter()
        .all(|e| !matches!(e, Evenement::In { paste: false, .. })));
    let total = u64::try_from(collage.len()).unwrap();
    assert!(
        secrets(&r).contains(&(0, 0, total, OrigineSecret::Injected)),
        "{:?}",
        secrets(&r)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Pendant une panne d'écriture, la file d'un onglet jette au-delà de 10 000
/// événements. Les frappes d'un mot de passe entrent juste sous le plafond
/// (`in_held`) ; leur texte, lui, tombe au-dessus et est jeté. Rien n'en est
/// écrit : la relecture rend le remplissage, et le `secret`, jamais jeté, dit
/// ce qu'il couvrait.
#[test]
fn un_secret_jete_faute_de_place_est_renote_quand_la_place_revient() {
    let dir = std::env::temp_dir().join(format!("avash-souffrance-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cle = avash::journal::CleMaitresse::aleatoire();
    let disque = DisqueSimule::default();
    let ecrivain = avash::journal::Ecrivain::creer(
        &dir,
        &cle,
        std::time::SystemTime::now(),
        Box::new(disque.clone()),
    )
    .unwrap();
    let chemin = ecrivain.chemin().to_owned();
    let onglet = journal_session::onglet_de_test(ecrivain);
    disque
        .plein
        .store(true, std::sync::atomic::Ordering::SeqCst);
    // 9 999 en attente : l'`in` est le 10 000e, son `secret` le 10 001e.
    for _ in 0..9_999 {
        journal_session::noter_sortie(&onglet, "x");
    }
    journal_session::noter_entree(&onglet, "mot-de-passe\r", false, true);
    disque
        .plein
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let pris = onglet.lock().unwrap().take().unwrap();
    pris.clore_pour_test();
    std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
    std::fs::write(&chemin, &*disque.octets.lock().unwrap()).unwrap();
    let brut = avash::journal::relire_brut(&chemin, std::slice::from_ref(&cle)).unwrap();
    let r = relire(&chemin, &[cle]).unwrap();
    assert_eq!(entrees(&r), ["*".repeat(13)]);
    assert!(
        secrets(&r).contains(&(0, 0, 13, OrigineSecret::Injected)),
        "{:?}",
        secrets(&r)
    );
    assert!(tous_retires(&r));
    assert!(nulle_part(&brut, "mot-de-passe"), "{:?}", brut.evenements);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Une session sur un disque en mémoire : `frappes` y note ce qu'il veut, puis
/// deux commandes ordinaires sont tapées avec leur écho, la session est close
/// et relue.
fn relire_apres(frappes: impl FnOnce(&journal_session::JournalOnglet), nom: &str) -> Relecture {
    let dir = std::env::temp_dir().join(format!("avash-{nom}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cle = avash::journal::CleMaitresse::aleatoire();
    let disque = DisqueSimule::default();
    let ecrivain = avash::journal::Ecrivain::creer(
        &dir,
        &cle,
        std::time::SystemTime::now(),
        Box::new(disque.clone()),
    )
    .unwrap();
    let chemin = ecrivain.chemin().to_owned();
    let onglet = journal_session::onglet_de_test(ecrivain);
    journal_session::noter_sortie(&onglet, "$ ");
    frappes(&onglet);
    journal_session::noter_entree(&onglet, "\r", false, false);
    journal_session::noter_sortie(&onglet, "\r\n$ ");
    for commande in ["ls", "pwd"] {
        for c in commande.chars() {
            journal_session::noter_entree(&onglet, &c.to_string(), false, false);
            journal_session::noter_sortie(&onglet, &c.to_string());
        }
        journal_session::noter_entree(&onglet, "\r", false, false);
        journal_session::noter_sortie(&onglet, "\r\nfait\r\n$ ");
    }
    let pris = onglet.lock().unwrap().take().unwrap();
    pris.clore_pour_test();
    std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
    std::fs::write(&chemin, &*disque.octets.lock().unwrap()).unwrap();
    let r = relire(&chemin, &[cle]).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    r
}

/// Aucune note de perte dans la session relue.
fn sans_perte(r: &Relecture) -> bool {
    !r.evenements
        .iter()
        .any(|e| matches!(e, Evenement::Note { text, .. } if text.ends_with("events lost")))
}

/// Un collage de plus de 8 Mio sans retour à la ligne remplit la retenue des
/// frappes avant que le détecteur n'ait rien pu juger. La retenue pleine ne
/// jette rien : le verdict est forcé sur ce qui est retenu, et la suite de
/// la session s'enregistre. Sans cela, l'Entrée elle-même était jetée, le
/// détecteur n'apprenait jamais la fin de la ligne, et plus aucune frappe de
/// la session n'était enregistrée.
#[test]
fn une_retenue_pleine_force_le_verdict_et_la_session_continue() {
    let collage = "a".repeat(9 << 20);
    let r = relire_apres(
        |onglet| journal_session::noter_entree(onglet, &collage, true, false),
        "retenue-pleine",
    );
    assert_eq!(r.etat, Etat::Intacte);
    let frappes = entrees(&r);
    let total: usize = frappes.iter().map(String::len).sum();
    assert_eq!(
        total,
        collage.len() + "\rls\rpwd\r".len(),
        "rien n'est jeté"
    );
    assert!(frappes.concat().ends_with("\rls\rpwd\r"), "la suite manque");
    assert!(sans_perte(&r));
}

/// Même borne sur le nombre d'entrées retenues : des milliers de touches
/// tapées sans écho ni Entrée ne grossissent pas la retenue sans fin, et la
/// suite s'enregistre.
#[test]
fn trop_d_entrees_retenues_forcent_le_verdict_et_la_session_continue() {
    let r = relire_apres(
        |onglet| {
            for _ in 0..4_500 {
                journal_session::noter_entree(onglet, "j", false, false);
            }
        },
        "retenue-nombreuse",
    );
    assert_eq!(r.etat, Etat::Intacte);
    let frappes = entrees(&r);
    assert_eq!(frappes.len(), 4_500 + 1 + 7, "rien n'est jeté");
    assert!(frappes.concat().ends_with("\rls\rpwd\r"), "la suite manque");
    assert!(sans_perte(&r));
    // Sans écho, ces touches sont une saisie secrète : aucune n'est écrite.
    assert!(frappes[..4_500].iter().all(|f| f == "*"));
}

/// `taille()` compte un `cmd` à son poids réel (jusqu'à 128 Kio) : une rafale
/// de `cmd` maximaux ne doit pas dépasser les 32 Mio de la file ni les 64 Mio
/// d'une tranche, sinon l'écrivain jetterait la suite, `secret` compris. La
/// file jette elle-même, et l'écrivain ne perd jamais rien.
#[test]
fn une_rafale_de_commandes_maximales_reste_sous_les_plafonds_de_l_ecrivain() {
    let dir = std::env::temp_dir().join(format!("avash-rafale-cmd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cle = avash::journal::CleMaitresse::aleatoire();
    let disque = DisqueSimule::default();
    let ecrivain = avash::journal::Ecrivain::creer(
        &dir,
        &cle,
        std::time::SystemTime::now(),
        Box::new(disque.clone()),
    )
    .unwrap();
    let chemin = ecrivain.chemin().to_owned();
    let onglet = journal_session::onglet_de_test(ecrivain);
    let ligne = "l".repeat(journal_session::MORCEAU_MAX);
    let cwd = "/".repeat(journal_session::MORCEAU_MAX);
    for _ in 0..600 {
        journal_session::noter_commande(&onglet, &ligne, Some(&cwd));
    }
    journal_session::noter_entree(&onglet, "mot-de-passe\r", false, true);
    let pris = onglet.lock().unwrap().take().unwrap();
    assert_eq!(
        pris.clore_et_compter_pour_test(),
        0,
        "l'écrivain a jeté des événements : la file les a sous-comptés"
    );
    std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
    std::fs::write(&chemin, &*disque.octets.lock().unwrap()).unwrap();
    let brut = avash::journal::relire_brut(&chemin, std::slice::from_ref(&cle)).unwrap();
    let r = relire(&chemin, &[cle]).unwrap();
    assert_eq!(r.etat, Etat::Intacte);
    let commandes = r
        .evenements
        .iter()
        .filter(|e| matches!(e, Evenement::Cmd { .. }))
        .count();
    // 32 Mio de file, 128 Kio par commande : la file a jeté le reste.
    assert!(commandes <= 256, "{commandes} commandes gardées");
    // La frappe injectée n'est jamais écrite, gardée ou non ; gardée, elle
    // l'est avec son `secret`.
    assert!(nulle_part(&brut, "mot-de-passe"));
    if !entrees(&r).is_empty() {
        assert!(
            secrets(&r).iter().any(|s| s.3 == OrigineSecret::Injected),
            "{:?}",
            secrets(&r)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// L'ouverture d'une session n'attend pas les clés sans borne (boîte de
/// déverrouillage du trousseau restée ouverte) : une génération jamais publiée (ici, fil jamais lancé) laisse la session
/// s'ouvrir dans le délai, sans journal, et l'onglet le dit.
#[tokio::test]
async fn des_cles_qui_ne_viennent_pas_n_empechent_pas_la_session() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = app_de_test_avec(
        JournalSessions::enregistrant(dir.clone()).avec_attente(Duration::from_millis(200)),
    );
    let etats = ecouter(&app, "journal-etat");
    let sorties = ecouter(&app, "pty-output");
    let debut = std::time::Instant::now();
    ouvrir_ssh(&app, 1, serveur.port).await;
    assert!(
        debut.elapsed() < Duration::from_secs(3),
        "{:?}",
        debut.elapsed()
    );
    let detail = attendre_etat(&etats, 1, "alerte", 0).await;
    assert_eq!(
        detail.as_str(),
        Some(journal_session::EN_ATTENTE_DU_TROUSSEAU)
    );
    ecrire(&app, 1, "echo sans journal\r", None).await;
    attendre_sortie(&sorties, 1, "echo sans journal\r\n").await;
    pty_close(app.handle().clone(), app.state::<SessionStore>(), 1)
        .await
        .unwrap();
    assert_eq!(sessions_du_journal(&dir), Vec::<PathBuf>::new());
}

/// Un écrivain dont chaque écriture dure 300 ms une fois `lent` levé, et qui
/// dit quand il est en train d'écrire.
#[derive(Clone, Default)]
struct DisqueLent {
    lent: Arc<std::sync::atomic::AtomicBool>,
    en_ecriture: Arc<std::sync::atomic::AtomicBool>,
}

impl std::io::Write for DisqueLent {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use std::sync::atomic::Ordering::SeqCst;
        if self.lent.load(SeqCst) {
            self.en_ecriture.store(true, SeqCst);
            std::thread::sleep(Duration::from_millis(300));
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// La création du fichier (répertoires, en-tête synchronisé) est bornée : un
/// disque qui ne répond plus ne tient pas l'ouverture. Au-delà du délai, la session part
/// sans journal et l'onglet le dit ; la création tardive entre ensuite dans
/// l'index, close aussitôt, au lieu de rester un fichier inconnu.
#[tokio::test]
async fn une_creation_de_fichier_trop_lente_n_empeche_pas_la_session() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let disque = DisqueLent::default();
    disque.lent.store(true, std::sync::atomic::Ordering::SeqCst);
    let journal = JournalSessions::enregistrant(dir.clone())
        .avec_attente_creation(Duration::from_millis(100));
    let d = disque.clone();
    journal.injecter_sortie(Box::new(move || Box::new(d.clone())));
    let app = demarrer(journal);
    let etats = ecouter(&app, "journal-etat");
    let sorties = ecouter(&app, "pty-output");
    let debut = std::time::Instant::now();
    ouvrir_ssh(&app, 1, serveur.port).await;
    assert!(
        debut.elapsed() < Duration::from_secs(3),
        "{:?}",
        debut.elapsed()
    );
    let detail = attendre_etat(&etats, 1, "alerte", 0).await;
    assert_eq!(detail.as_str(), Some(journal_session::CREATION_TROP_LENTE));
    ecrire(&app, 1, "echo sans fichier\r", None).await;
    attendre_sortie(&sorties, 1, "echo sans fichier\r\n").await;
    pty_close(app.handle().clone(), app.state::<SessionStore>(), 1)
        .await
        .unwrap();
    let mut close = false;
    for _ in 0..100 {
        app.state::<JournalSessions>().attendre_le_calme().await;
        close = index::lire_evenements(&dir, &jeu(&dir).cles)
            .unwrap()
            .iter()
            .any(|e| matches!(e, Evenement::SessionClosed { .. }));
        if close {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(close, "la création tardive n'a pas été close dans l'index");
}

/// Le vidage ne tient pas le verrou de l'onglet pendant le chiffrement et le
/// `write(2)` : pendant qu'il écrit sur un disque lent, une frappe se note
/// sans attendre.
#[test]
fn une_frappe_n_attend_pas_un_vidage_lent() {
    // Preuve par structure, sans borne d'horloge : le disque reste figé
    // pendant toute la frappe ; si elle attendait le verrou du disque, elle
    // ne reviendrait jamais.
    let dir = std::env::temp_dir().join(format!("avash-lent-{}", std::process::id()));
    let cle = avash::journal::CleMaitresse::aleatoire();
    let disque = DisqueFige::default();
    let ecrivain = avash::journal::Ecrivain::creer(
        &dir,
        &cle,
        std::time::SystemTime::now(),
        Box::new(disque.clone()),
    )
    .unwrap();
    let onglet = journal_session::onglet_de_test(ecrivain);
    journal_session::noter_sortie(&onglet, "une sortie à écrire");
    disque.figer(true);
    let app = super::tests::app_de_test();
    let h = app.handle().clone();
    let o = onglet.clone();
    let videur = std::thread::spawn(move || journal_session::vider_maintenant(&h, &o));
    let echeance = std::time::Instant::now() + Duration::from_secs(5);
    while !disque.en_ecriture.load(std::sync::atomic::Ordering::SeqCst) {
        assert!(
            std::time::Instant::now() < echeance,
            "le vidage n'écrit pas"
        );
        std::thread::yield_now();
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let o = onglet.clone();
    std::thread::spawn(move || {
        journal_session::noter_entree(&o, "ls\r", false, false);
        let _ = tx.send(());
    });
    assert!(
        rx.recv_timeout(Duration::from_secs(5)).is_ok(),
        "la frappe a attendu le disque"
    );
    disque.figer(false);
    videur.join().unwrap();
}

/// Une frappe notée puis refusée par le canal (session partie entre-temps) ne
/// doit pas laisser croire, à la relecture, que le serveur l'a reçue. Aucun
/// écho n'en est revenu : à la clôture, son texte est retiré comme une saisie
/// sans écho, et il n'en reste que la longueur.
#[tokio::test]
async fn une_frappe_non_remise_est_signalee_dans_le_journal() {
    let dir = std::env::temp_dir().join(format!("avash-non-remise-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cle = avash::journal::CleMaitresse::aleatoire();
    let disque = DisqueSimule::default();
    let ecrivain = avash::journal::Ecrivain::creer(
        &dir,
        &cle,
        std::time::SystemTime::now(),
        Box::new(disque.clone()),
    )
    .unwrap();
    let chemin = ecrivain.chemin().to_owned();
    let onglet = journal_session::onglet_de_test(ecrivain);
    let app = super::tests::app_de_test();
    let mut h = super::tests::poignee(1); // clavier sans récepteur
    h.journal = onglet.clone();
    enregistrer_session(&app.state::<SessionStore>(), 1, h).unwrap();
    assert!(ecrire_brut(&app, 1, "reboot\r").await.is_err());
    let pris = onglet.lock().unwrap().take().unwrap();
    pris.clore_pour_test();
    std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
    std::fs::write(&chemin, &*disque.octets.lock().unwrap()).unwrap();
    let r = relire(&chemin, &[cle]).unwrap();
    let apres_in: Vec<&Evenement> = r
        .evenements
        .iter()
        .skip_while(|e| !matches!(e, Evenement::In { .. }))
        .collect();
    assert!(
        matches!(apres_in.as_slice(), [Evenement::In { data, .. }, Evenement::Note { text, .. }, ..]
            if data == "******\r" && text == "keystrokes not delivered"),
        "{apres_in:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Jumeau du précédent pour `snippet_send` : un collage refusé par le canal
/// ne doit pas apparaître à la relecture comme reçu par le serveur.
#[tokio::test]
async fn un_snippet_non_remis_est_signale_dans_le_journal() {
    let dir = std::env::temp_dir().join(format!("avash-snippet-non-remis-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cle = avash::journal::CleMaitresse::aleatoire();
    let disque = DisqueSimule::default();
    let ecrivain = avash::journal::Ecrivain::creer(
        &dir,
        &cle,
        std::time::SystemTime::now(),
        Box::new(disque.clone()),
    )
    .unwrap();
    let chemin = ecrivain.chemin().to_owned();
    let onglet = journal_session::onglet_de_test(ecrivain);
    let app = super::tests::app_de_test();
    let mut h = super::tests::poignee(1); // clavier sans récepteur
    h.journal = onglet.clone();
    enregistrer_session(&app.state::<SessionStore>(), 1, h).unwrap();
    let remis = snippet_send(
        app.state::<SessionStore>(),
        vec![1],
        "reboot".into(),
        true,
        None,
    )
    .await
    .unwrap();
    assert_eq!(remis, 0, "le canal fermé n'a rien reçu");
    let pris = onglet.lock().unwrap().take().unwrap();
    pris.clore_pour_test();
    std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
    std::fs::write(&chemin, &*disque.octets.lock().unwrap()).unwrap();
    let r = relire(&chemin, &[cle]).unwrap();
    let apres_in: Vec<&Evenement> = r
        .evenements
        .iter()
        .skip_while(|e| !matches!(e, Evenement::In { .. }))
        .collect();
    assert!(
        matches!(apres_in.as_slice(), [Evenement::In { data, .. }, Evenement::Note { text, .. }, ..]
            if data == "******\r" && text == "snippet not delivered"),
        "{apres_in:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

async fn ecrire_brut(app: &AppDeTest, id: u64, data: &str) -> Result<(), String> {
    pty_write(app.state::<SessionStore>(), id, data.into(), None).await
}

/// Un index qui ne s'ouvre pas (ici, son verrou est un répertoire) : les
/// sessions s'enregistrent quand même, hors index, et l'onglet le dit.
#[tokio::test]
async fn un_index_indisponible_laisse_enregistrer_hors_index() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    std::fs::create_dir_all(dir.join(index::FICHIER_VERROU)).unwrap();
    let app = demarrer(JournalSessions::enregistrant(dir.clone()));
    let etats = ecouter(&app, "journal-etat");
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    let detail = attendre_etat(&etats, 1, "alerte", 0).await;
    assert!(
        detail
            .as_str()
            .is_some_and(|d| d.starts_with("index du journal indisponible")),
        "{detail:?}"
    );
    // Après la bannière : une commande tapée en avance sur elle n'aurait pas
    // son écho sur la première ligne affichée, et serait retirée comme une
    // saisie secrète.
    attendre_sortie(&sorties, 1, "PTY(").await;
    ecrire(&app, 1, "hostname\r", None).await;
    attendre_sortie(&sorties, 1, "hostname\r\n").await;
    fermer(&app, 1).await;
    let r = relire_seule(&dir);
    assert_eq!(r.etat, Etat::Intacte);
    assert_eq!(entrees(&r), ["hostname\r"]);
}

/// Le contenu de chaque fichier sous `dir`, pour voir que rien n'a bougé.
fn instantane(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut pile = vec![dir.to_owned()];
    let mut tout = Vec::new();
    while let Some(rep) = pile.pop() {
        for e in std::fs::read_dir(&rep).unwrap().flatten() {
            if e.path().is_dir() {
                pile.push(e.path());
            } else {
                tout.push((e.path(), std::fs::read(e.path()).unwrap()));
            }
        }
    }
    tout.sort();
    tout
}

/// Le trousseau en panne : sessions sous clé éphémère, dans
/// `journal-ephemere`, et l'onglet en « ephemere ». `index_existant` : un
/// lancement précédent a laissé un index persistant, qui ne doit pas bouger
/// (ouvert sous la clé éphémère, il serait tourné et remplacé par un index
/// qu'aucun lancement suivant ne relirait).
async fn sans_trousseau(index_existant: bool) {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    if index_existant {
        let c = cles::charger_ou_creer(&dir).unwrap();
        index::Index::ouvrir(&dir, &c.jeu, c.provenance)
            .unwrap()
            .fermer()
            .unwrap();
    }
    // L'enregistrement est activé avant l'instantané : ce réglage est la
    // seule chose que ce lancement pose dans le journal persistant.
    std::fs::create_dir_all(&dir).unwrap();
    avash::journal::reglages::ecrire(&dir, &avash::journal::reglages::Reglages::d_avant()).unwrap();
    let avant = if dir.exists() {
        instantane(&dir)
    } else {
        Vec::new()
    };
    super::tests::poser_variable("AVASH_TROUSSEAU", Some("panne".as_ref()));
    let app = demarrer(JournalSessions::enregistrant(dir.clone()));
    let etats = ecouter(&app, "journal-etat");
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    let detail = attendre_etat(&etats, 1, "ephemere", 0).await;
    assert!(
        detail.as_str().is_some_and(|d| d.contains("éphémère")),
        "{detail:?}"
    );
    ecrire(&app, 1, "id\r", None).await;
    attendre_sortie(&sorties, 1, "id\r\n").await;
    fermer(&app, 1).await;
    let ephemere = g.dir.join("journal-ephemere");
    assert_eq!(sessions_du_journal(&ephemere).len(), 1);
    // Illisible une fois Avash fermé : l'arrêt propre le retire.
    let h = app.handle().clone();
    tokio::task::spawn_blocking(move || h.state::<JournalSessions>().arreter())
        .await
        .unwrap();
    assert_eq!(sessions_du_journal(&ephemere), Vec::<PathBuf>::new());
    let apres = if dir.exists() {
        instantane(&dir)
    } else {
        Vec::new()
    };
    assert_eq!(apres, avant, "le journal persistant n'a pas bougé");
}

#[tokio::test]
async fn sans_trousseau_les_sessions_sont_ephemeres() {
    sans_trousseau(false).await;
}

#[tokio::test]
async fn sans_trousseau_l_index_persistant_reste_intact() {
    sans_trousseau(true).await;
}

/// Les fichiers éphémères d'un lancement passé (plus de 24 h) sont retirés
/// au lancement suivant, avec ou sans trousseau ; un récent (une autre
/// instance) reste.
async fn ephemeres_d_un_lancement_passe(trousseau_en_panne: bool) {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let mois = g.dir.join("journal-ephemere").join("2020").join("01");
    std::fs::create_dir_all(&mois).unwrap();
    let vieux = mois.join("20200101-000000-vieux.avj");
    let recent = mois.join("20200101-000000-recent.avj");
    std::fs::write(&vieux, b"x").unwrap();
    std::fs::write(&recent, b"x").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&vieux)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_hours(48))
        .unwrap();
    if trousseau_en_panne {
        super::tests::poser_variable("AVASH_TROUSSEAU", Some("panne".as_ref()));
    }
    let app = demarrer(JournalSessions::enregistrant(dir));
    app.state::<JournalSessions>().attendre_le_calme().await;
    assert!(!vieux.exists(), "le fichier d'un lancement passé reste");
    assert!(recent.exists(), "un fichier récent a été retiré");
}

#[tokio::test]
async fn les_sessions_ephemeres_d_un_lancement_passe_sont_retirees() {
    ephemeres_d_un_lancement_passe(true).await;
}

/// Le nettoyage a lieu aussi aux lancements avec trousseau, sinon les restes
/// ne partiraient jamais.
#[tokio::test]
async fn les_sessions_ephemeres_passees_partent_aussi_avec_le_trousseau() {
    ephemeres_d_un_lancement_passe(false).await;
}

/// La purge revient à chaque période (24 h en vrai) : la session close
/// survit à la purge du lancement, puis, l'horloge avancée au-delà de la
/// rétention, une purge périodique la retire.
#[tokio::test]
async fn la_purge_periodique_retire_les_sessions_echues() {
    use std::sync::atomic::Ordering::SeqCst;
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let avance = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let a = avance.clone();
    let app = demarrer(
        JournalSessions::enregistrant(dir.clone())
            .avec_periodes(
                Duration::from_secs(3600),
                Duration::from_millis(30),
                Duration::ZERO,
            )
            .avec_horloge(Arc::new(move || {
                std::time::SystemTime::now() + Duration::from_secs(a.load(SeqCst))
            })),
    );
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    attendre_sortie(&sorties, 1, "PTY(").await;
    fermer(&app, 1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(sessions_du_journal(&dir).len(), 1, "purgée trop tôt");
    avance.store(400 * 86_400, SeqCst);
    for _ in 0..300 {
        if sessions_du_journal(&dir).is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("aucune purge périodique n'a retiré la session échue");
}

/// Un disque qui accepte un budget d'octets puis refuse, et peut refuser un
/// nombre donné d'écritures avant de reprendre.
#[derive(Clone, Default)]
struct DisqueCapricieux {
    octets: Arc<Mutex<Vec<u8>>>,
    /// `Some(n)` : encore `n` octets acceptés, puis refus.
    budget: Arc<Mutex<Option<usize>>>,
    refus: Arc<std::sync::atomic::AtomicUsize>,
}

impl std::io::Write for DisqueCapricieux {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use std::sync::atomic::Ordering::SeqCst;
        let plein =
            || std::io::Error::new(std::io::ErrorKind::StorageFull, "disque plein (simulé)");
        if self
            .refus
            .try_update(SeqCst, SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            return Err(plein());
        }
        let mut budget = self.budget.lock().unwrap();
        if let Some(b) = budget.as_mut() {
            if buf.len() > *b {
                return Err(plein());
            }
            *b -= buf.len();
        }
        self.octets.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Un vidage interrompu laisse un reste : à la clôture, la file ne doit pas
/// être remise d'un bloc à l'écrivain au-delà de ses 10 000 événements, sinon
/// le `secret` différé (verdict « sans écho » rendu à la fermeture) tomberait.
/// Les frappes du mot de passe sont écrites (`in_held`) dès le premier
/// vidage, sans leur texte, retenu jusqu'au verdict : il part à la clôture,
/// la saisie retirée, ou pas du tout.
/// `refus_a_la_cloture` : le disque refuse encore une fois au moment de
/// clore puis revient, chemin dégradé où le texte des frappes est écarté ; la
/// relecture rend alors le remplissage sur toute leur longueur.
fn un_secret_differe_survit_a_une_cloture_saturee(refus_a_la_cloture: usize) {
    use std::sync::atomic::Ordering::SeqCst;
    let dir = std::env::temp_dir().join(format!(
        "avash-cloture-saturee-{}-{refus_a_la_cloture}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let cle = avash::journal::CleMaitresse::aleatoire();
    let disque = DisqueCapricieux::default();
    let ecrivain = avash::journal::Ecrivain::creer(
        &dir,
        &cle,
        std::time::SystemTime::now(),
        Box::new(disque.clone()),
    )
    .unwrap();
    let chemin = ecrivain.chemin().to_owned();
    let onglet = journal_session::onglet_de_test(ecrivain);
    // Un mot de passe tapé sans écho : son verdict attend la suite.
    journal_session::noter_entree(&onglet, "hunter2\r", false, false);
    for _ in 0..9_000 {
        journal_session::noter_redimension(&onglet, 80, 24);
    }
    // Assez pour la première tranche (l'`in` compris), pas pour la seconde.
    *disque.budget.lock().unwrap() = Some(200_000);
    let app = super::tests::app_de_test();
    journal_session::vider_maintenant(app.handle(), &onglet);
    // La file se remplit à nouveau jusqu'au plafond.
    for _ in 0..10_000 {
        journal_session::noter_redimension(&onglet, 80, 24);
    }
    *disque.budget.lock().unwrap() = None;
    disque.refus.store(refus_a_la_cloture, SeqCst);
    let pris = onglet.lock().unwrap().take().unwrap();
    pris.clore_pour_test();
    std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
    std::fs::write(&chemin, &*disque.octets.lock().unwrap()).unwrap();
    let brut = avash::journal::relire_brut(&chemin, std::slice::from_ref(&cle)).unwrap();
    let r = relire(&chemin, &[cle]).unwrap();
    let frappes = entrees(&r);
    assert!(
        frappes[0] == "*******\r" || frappes[0] == "********",
        "les frappes sont dans le fichier, sans leur texte : {frappes:?}"
    );
    assert!(
        secrets(&r).contains(&(0, 0, 7, OrigineSecret::NoEcho)),
        "le verdict différé manque : {:?}",
        secrets(&r)
    );
    assert!(tous_retires(&r));
    assert!(nulle_part(&brut, "hunter2"), "le mot de passe est écrit");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn un_secret_differe_survit_a_une_cloture_apres_un_vidage_interrompu() {
    un_secret_differe_survit_a_une_cloture_saturee(0);
}

#[test]
fn un_secret_differe_survit_a_une_cloture_dont_le_vidage_echoue() {
    un_secret_differe_survit_a_une_cloture_saturee(1);
}

/// Le front annote la session avec les commandes qu'il lit à
/// l'écran et leur code de retour ; les événements `cmd` et `exit` entrent
/// dans le journal chiffré, dans l'ordre, avec le répertoire s'il est connu.
#[tokio::test(flavor = "multi_thread")]
async fn les_commandes_et_les_codes_du_front_entrent_dans_le_journal() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::enregistrant(dir.clone()));
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    attendre_sortie(&sorties, 1, "PTY(").await;
    journal_session_cmd(
        app.state::<SessionStore>(),
        1,
        "ls /etc".into(),
        Some("/home/ada".into()),
    )
    .await
    .unwrap();
    journal_session_exit(app.state::<SessionStore>(), 1, 2)
        .await
        .unwrap();
    journal_session_cmd(app.state::<SessionStore>(), 1, "pwd".into(), None)
        .await
        .unwrap();
    fermer(&app, 1).await;

    let r = relire_seule(&dir);
    assert_eq!(r.etat, Etat::Intacte);
    let annotations: Vec<&Evenement> = r
        .evenements
        .iter()
        .filter(|e| matches!(e, Evenement::Cmd { .. } | Evenement::Exit { .. }))
        .collect();
    assert!(
        matches!(annotations[0], Evenement::Cmd { line, cwd, .. }
            if line == "ls /etc" && cwd.as_deref() == Some("/home/ada")),
        "{annotations:?}"
    );
    assert!(matches!(annotations[1], Evenement::Exit { code: 2, .. }));
    assert!(
        matches!(annotations[2], Evenement::Cmd { line, cwd: None, .. } if line == "pwd"),
        "{annotations:?}"
    );
    assert_eq!(annotations.len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn commande_et_code_d_un_onglet_inconnu_sont_refuses_sans_panique() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::enregistrant(dir));
    let e = journal_session_cmd(app.state::<SessionStore>(), 99, "ls".into(), None)
        .await
        .unwrap_err();
    assert_eq!(e, "Session 99 inconnue");
    let e = journal_session_exit(app.state::<SessionStore>(), 99, 0)
        .await
        .unwrap_err();
    assert_eq!(e, "Session 99 inconnue");
}

/// Une ligne démesurée est bornée comme un `in` : un front fautif ne remplit
/// pas un lot.
#[test]
fn une_commande_demesuree_est_bornee() {
    let dir = std::env::temp_dir().join(format!("avash-cmd-bornee-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cle = avash::journal::CleMaitresse::aleatoire();
    let disque = DisqueCapricieux::default();
    let ecrivain = avash::journal::Ecrivain::creer(
        &dir,
        &cle,
        std::time::SystemTime::now(),
        Box::new(disque.clone()),
    )
    .unwrap();
    let chemin = ecrivain.chemin().to_owned();
    let onglet = journal_session::onglet_de_test(ecrivain);
    let enorme = "é".repeat(journal_session::MORCEAU_MAX);
    journal_session::noter_commande(&onglet, &enorme, Some(&enorme));
    journal_session::noter_code(&onglet, 0);
    onglet.lock().unwrap().take().unwrap().clore_pour_test();
    std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
    std::fs::write(&chemin, &*disque.octets.lock().unwrap()).unwrap();
    let r = relire(&chemin, &[cle]).unwrap();
    let Some(Evenement::Cmd { line, cwd, .. }) = r
        .evenements
        .iter()
        .find(|e| matches!(e, Evenement::Cmd { .. }))
    else {
        panic!("pas de cmd : {:?}", r.evenements);
    };
    assert!(line.len() <= journal_session::MORCEAU_MAX && !line.is_empty());
    assert!(cwd
        .as_ref()
        .is_some_and(|c| c.len() <= journal_session::MORCEAU_MAX));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sous les tests, `demarrer` attend que les clés soient chargées. Sinon un
/// test court finit avant, et son fil charge (ou crée) les clés plus tard,
/// sous le bac à sable du test suivant (variables d'environnement du
/// processus) : deux jeux au même compte, et les sessions écrites sous
/// l'autre ne se relisent plus.
#[tokio::test]
async fn les_cles_sont_chargees_avant_que_demarrer_rende_la_main() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::enregistrant(dir));
    let range =
        avash::secrets::charger(avash::journal::cles::COMPTE_TROUSSEAU).expect("trousseau simulé");
    assert!(
        range.is_some(),
        "les clés du journal ne sont pas encore rangées"
    );
    let h = app.handle().clone();
    tokio::task::spawn_blocking(move || h.state::<JournalSessions>().arreter())
        .await
        .unwrap();
}

/// Un écrivain dont l'écriture ne revient pas tant que le test ne la relâche
/// pas : un disque réseau qui ne répond plus.
#[derive(Clone, Default)]
struct DisqueFige {
    fige: Arc<(Mutex<bool>, std::sync::Condvar)>,
    ecrit: Arc<Mutex<Vec<u8>>>,
    /// Une écriture attend que le disque reprenne.
    en_ecriture: Arc<std::sync::atomic::AtomicBool>,
}

impl DisqueFige {
    fn figer(&self, oui: bool) {
        let (m, c) = &*self.fige;
        *m.lock().unwrap() = oui;
        c.notify_all();
    }
}

impl std::io::Write for DisqueFige {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let (m, c) = &*self.fige;
        let mut f = m.lock().unwrap();
        if *f {
            self.en_ecriture
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        while *f {
            f = c.wait(f).unwrap();
        }
        self.ecrit.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Le relais de sortie vide le journal à chaque message du terminal, depuis
/// un fil asynchrone : un disque qui ne répond plus ne doit pas l'y bloquer
/// (avec autant d'onglets que de fils, plus aucune frappe ne passerait). Le
/// vidage part hors du relais ; il écrit tout dès que le disque répond.
#[test]
fn un_disque_qui_ne_repond_plus_ne_fige_pas_le_relais() {
    let dir = std::env::temp_dir().join(format!("avash-fige-{}", std::process::id()));
    let cle = avash::journal::CleMaitresse::aleatoire();
    let disque = DisqueFige::default();
    let ecrivain = avash::journal::Ecrivain::creer(
        &dir,
        &cle,
        std::time::SystemTime::now(),
        Box::new(disque.clone()),
    )
    .unwrap();
    let avant = disque.ecrit.lock().unwrap().len();
    let onglet = journal_session::onglet_de_test(ecrivain);
    disque.figer(true);
    let app = super::tests::app_de_test();
    let (tx, rx) = std::sync::mpsc::channel();
    for k in 0..3 {
        journal_session::noter_sortie(&onglet, &format!("sortie {k}"));
        let (h, o, tx) = (app.handle().clone(), onglet.clone(), tx.clone());
        std::thread::spawn(move || {
            journal_session::vider(&h, &o);
            let _ = tx.send(());
        });
        assert!(
            rx.recv_timeout(Duration::from_secs(5)).is_ok(),
            "le relais attend un disque qui ne répond plus"
        );
    }
    disque.figer(false);
    // Tout part une fois le disque revenu, sans autre message du terminal.
    let echeance = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        if disque.ecrit.lock().unwrap().len() > avant {
            break;
        }
        assert!(std::time::Instant::now() < echeance, "rien n'a été écrit");
        std::thread::sleep(Duration::from_millis(10));
    }
}
