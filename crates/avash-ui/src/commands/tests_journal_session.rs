//! Le journal de session branché sur de vraies sessions (tâche 5 de la phase 1,
//! 28 novembre 2026) : le serveur SSH en mémoire du cœur, en compte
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

/// Les plages `secret` : (`from_seq`, `from_byte`, `to_byte`, `origin`).
fn secrets(r: &Relecture) -> Vec<(u64, u64, u64, OrigineSecret)> {
    r.evenements
        .iter()
        .filter_map(|e| match e {
            Evenement::Secret {
                from_seq,
                from_byte,
                to_byte,
                origin,
                ..
            } => Some((*from_seq, *from_byte, *to_byte, *origin)),
            _ => None,
        })
        .collect()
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
    let app = demarrer(JournalSessions::nouveau(Some(dir.clone())));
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

/// Tâche 7 : le front passera `secret: true` pour un mot de passe qu'il
/// injecte. Toute l'entrée est alors couverte par un `secret` « injected ».
#[tokio::test]
async fn une_frappe_injectee_marquee_secret_produit_un_evenement_secret_injected() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::nouveau(Some(dir.clone())));
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    attendre_sortie(&sorties, 1, "PTY(").await;
    ecrire(&app, 1, "ls\r", None).await;
    attendre_sortie(&sorties, 1, "ls\r\n").await;
    ecrire(&app, 1, "s3cr3t-injecté\r", Some(true)).await;
    attendre_sortie(&sorties, 1, "s3cr3t-injecté\r\n").await;
    fermer(&app, 1).await;

    let r = relire_seule(&dir);
    let rang = rang_de(&r, "s3cr3t-injecté\r");
    assert_eq!(rang, 1, "la frappe ordinaire est l'entrée n° 0");
    let longueur = u64::try_from("s3cr3t-injecté\r".len()).unwrap();
    assert!(
        secrets(&r).contains(&(rang, 0, longueur, OrigineSecret::Injected)),
        "{:?}",
        secrets(&r)
    );
    assert!(
        secrets(&r).iter().all(|s| s.0 != 0),
        "la frappe ordinaire n'est pas un secret : {:?}",
        secrets(&r)
    );
}

/// Un mot de passe tapé à une lecture sans écho (`read -s`), suivi d'une
/// commande ordinaire : seul le premier est marqué (Review Focus 4, ici de
/// bout en bout sur une vraie session).
#[tokio::test]
async fn une_saisie_sans_echo_produit_un_evenement_secret_no_echo() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::nouveau(Some(dir.clone())));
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
    let rang = rang_de(&r, "hunter2\r");
    assert_eq!(
        secrets(&r),
        [(rang, 0, 7, OrigineSecret::NoEcho)],
        "seul « hunter2 » est un secret"
    );
}

/// Spec 6.9 : un journal qui ne peut pas naître (ici, l'année du chemin est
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
    let app = demarrer(JournalSessions::nouveau(Some(dir.clone())));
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
    let app = demarrer(JournalSessions::nouveau(Some(dir.clone())));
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
    let app = demarrer(JournalSessions::nouveau(Some(dir.clone())));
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
    maitre.write_all(b"Cisco IOS\r\n").unwrap();
    attendre_sortie(&sorties, 1, "Cisco IOS").await;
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
    assert!(sortie(&r).contains("Cisco IOS"), "{:?}", sortie(&r));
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

/// Review Focus 1 : le disque se remplit en pleine session. La session
/// continue, l'onglet passe en alerte puis en revient, une note dit combien
/// d'événements ont été perdus, et la relecture n'est jamais « altérée ».
#[tokio::test]
async fn le_disque_plein_en_cours_de_session_ne_coupe_pas_la_session() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let disque = DisqueSimule::default();
    let journal = JournalSessions::nouveau(Some(dir.clone()));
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
    journal_session::vider(app.handle(), &onglet);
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
    let app = demarrer(JournalSessions::nouveau(Some(dir.clone())));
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
    let app = demarrer(
        JournalSessions::nouveau(Some(dir.clone()))
            .avec_periodes(Duration::from_millis(20), Duration::from_secs(3600)),
    );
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

/// À l'arrêt de l'application, les journaux encore ouverts se closent
/// (« shutdown »), puis l'index.
#[tokio::test]
async fn l_arret_de_l_application_clot_les_journaux_et_l_index() {
    let serveur = lancer_serveur().await;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(JournalSessions::nouveau(Some(dir.clone())));
    let sorties = ecouter(&app, "pty-output");
    ouvrir_ssh(&app, 1, serveur.port).await;
    attendre_sortie(&sorties, 1, "PTY(").await;
    ecrire(&app, 1, "whoami\r", None).await;
    attendre_sortie(&sorties, 1, "whoami\r\n").await;
    let h = app.handle().clone();
    tokio::task::spawn_blocking(move || h.state::<JournalSessions>().arreter())
        .await
        .unwrap();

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
/// caractères, et un secret injecté les couvre toutes.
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
    assert_eq!(morceaux.concat(), collage);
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

/// Pendant une panne d'écriture, l'écrivain jette au-delà de 10 000
/// événements en attente. Si l'`in` d'un mot de passe entre juste sous le
/// plafond et que son `secret` tombe juste au-dessus, le mot de passe
/// resterait en clair dans le journal : le `secret` est gardé et renoté dès
/// que la place revient, ici à la clôture.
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
    let r = relire(&chemin, &[cle]).unwrap();
    assert_eq!(entrees(&r), ["mot-de-passe\r"]);
    assert!(
        secrets(&r).contains(&(0, 0, 13, OrigineSecret::Injected)),
        "{:?}",
        secrets(&r)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
