//! Commandes réseau de l'interface éprouvées contre une vraie session SSH : le
//! serveur SSH+SFTP en mémoire du cœur (`avash::testutil::serveur_ssh`,
//! fonctionnalité `outils-de-test`, en dépendance de développement seulement).
//!
//! Le panneau SFTP, les tunnels et le dépôt de clé exigent une vraie session :
//! `SftpHandle` est un type concret sur un canal russh, que le moteur factice
//! de Tauri ne sait pas simuler.

use super::tests::{app_de_test, with_ssh_config};
use super::*;
use avash::testutil::serveur_ssh::{
    fs_est_dossier, fs_lire, fs_poser, lancer_serveur, temp_key_path,
};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tauri::Manager as _;

type AppDeTest = tauri::App<tauri::test::MockRuntime>;

/// Un onglet branché sur une vraie session du serveur de test, construit comme
/// `open_on_target` le fait (canal SFTP et exécution sur la session de
/// l'onglet). Rend la session et le PTY : les garder vivants garde l'onglet.
async fn onglet_reel(
    app: &AppDeTest,
    id: u64,
    port: u16,
) -> (SessionPartagee, avash::ssh::PtyChannel) {
    let auth = avash::ssh::ClientAuth {
        user: "testuser".into(),
        key_path: Some(temp_key_path()),
        password: None,
        regles: avash::ssh::ReglesSsh::default(),
    };
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion au serveur de test");
    let pty = session.open_pty(80, 24, "xterm-256color").await.unwrap();
    let partagee: SessionPartagee = std::sync::Arc::new(tokio::sync::Mutex::new(session));
    let (vie, vue) = tokio::sync::watch::channel(());
    let handle = SessionHandle {
        securite: None,
        epoch: SESSION_EPOCH.fetch_add(1, Ordering::Relaxed),
        input: pty.in_tx.clone(),
        resize: pty.resize_tx.clone(),
        sftp: std::sync::Mutex::new(None),
        ouvrir_sftp: ouvreur_sftp(&partagee, vue),
        executer: executeur(&partagee, None),
        label: "serveur de test".into(),
        cible: ("127.0.0.1".into(), port, "testuser".into()),
        machine: crate::machine::Machine::default(),
        enregistreur: std::sync::Arc::new(std::sync::Mutex::new(None)),
        journal: crate::journal_session::JournalOnglet::default(),
        coupure: pty.coupure.clone(),
        vie,
    };
    enregistrer_session(&app.state::<SessionStore>(), id, handle).unwrap();
    (partagee, pty)
}

/// Attend une condition sans dormir : on rend la main au runtime (un seul fil)
/// à chaque tour, ce qui laisse avancer l'autre moitié d'un `join!` dès qu'elle
/// le peut. Bornée dans le temps, avec un message qui dit ce qu'on attendait.
async fn attendre(quoi: &str, mut condition: impl FnMut() -> bool) {
    let echeance = tokio::time::Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(
            tokio::time::Instant::now() < echeance,
            "jamais arrivé : {quoi}"
        );
        tokio::task::yield_now().await;
    }
}

/// Un port local libre au moment de l'appel.
fn port_libre() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// `~/.ssh/config` qui déclare `srv`, le serveur de test, par clé.
fn config_du_serveur(port: u16) -> String {
    format!(
        "Host srv\n  HostName 127.0.0.1\n  Port {port}\n  User testuser\n  IdentityFile {}\n",
        temp_key_path().display()
    )
}

/// Le panneau canonise et liste sur la session de l'onglet, sans
/// jamais ouvrir de seconde connexion (la promesse de `sftp_of`), et un seul
/// canal SFTP sert les deux commandes.
#[tokio::test]
async fn le_panneau_liste_et_canonise_sur_la_session_de_l_onglet() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config("");
    let app = app_de_test();
    let _onglet = onglet_reel(&app, 1, serveur.port).await;
    let racine = sftp_realpath(app.state::<SessionStore>(), 1, ".".into())
        .await
        .unwrap();
    assert_eq!(
        racine, "/home/testuser",
        "le « . » devient un chemin absolu"
    );
    let noms: Vec<String> = sftp_list(app.state::<SessionStore>(), 1, racine)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert!(noms.iter().any(|n| n == "rapport.md"), "{noms:?}");
    assert_eq!(
        serveur.connexions.load(Ordering::SeqCst),
        1,
        "jamais une seconde connexion"
    );
    assert_eq!(
        serveur.sous_systemes_sftp.load(Ordering::SeqCst),
        1,
        "un seul canal SFTP, réutilisé"
    );
}

/// `pty-closed` dit pourquoi la session est tombée, et se tait sur un shell
/// simplement quitté.
#[tokio::test]
async fn la_fin_de_l_onglet_porte_la_raison_de_la_coupure() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config("");
    let app = app_de_test();
    let fermes = super::tests::ecouter(&app, "pty-closed");
    for (id, frappe) in [(1u64, "FIN_DU_SHELL"), (2, "FIN_ANNONCEE")] {
        let (session, pty) = onglet_reel(&app, id, serveur.port).await;
        let epoch = app.state::<SessionStore>().inner.lock().unwrap()[&id].epoch;
        pty.in_tx.send(frappe.into()).await.unwrap();
        lancer_relais(
            app.handle().clone(),
            id,
            epoch,
            pty.out_rx,
            Default::default(),
            async {},
            async { drop(session) },
        )
        .await
        .unwrap();
    }
    assert_eq!(
        *fermes.lock().unwrap(),
        [
            serde_json::json!({ "id": 1 }),
            serde_json::json!({
                "id": 2,
                "coupure": { "genre": "serveur", "message": "arrêt prévu [2J" }
            }),
        ]
    );
}

/// Créer, renommer et supprimer passent par le canal de l'onglet
/// et atteignent le serveur ; un refus du serveur remonte.
#[tokio::test]
async fn mkdir_remove_rename_passent_par_le_canal_de_l_onglet() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config("");
    let app = app_de_test();
    let _onglet = onglet_reel(&app, 1, serveur.port).await;
    let st = || app.state::<SessionStore>();
    sftp_mkdir(st(), 1, "/fs/ui-panneau".into()).await.unwrap();
    assert!(fs_est_dossier("/fs/ui-panneau"));
    fs_poser("/fs/ui-panneau/a.txt", b"alpha");
    sftp_rename(
        st(),
        1,
        "/fs/ui-panneau/a.txt".into(),
        "/fs/ui-panneau/b.txt".into(),
    )
    .await
    .unwrap();
    assert!(fs_lire("/fs/ui-panneau/a.txt").is_none());
    assert_eq!(
        fs_lire("/fs/ui-panneau/b.txt").as_deref(),
        Some(&b"alpha"[..])
    );
    sftp_remove(st(), 1, "/fs/ui-panneau/b.txt".into(), false)
        .await
        .unwrap();
    assert!(fs_lire("/fs/ui-panneau/b.txt").is_none());
    sftp_remove(st(), 1, "/fs/ui-panneau".into(), true)
        .await
        .unwrap();
    assert!(!fs_est_dossier("/fs/ui-panneau"));
    assert!(
        sftp_mkdir(st(), 1, "/fs".into()).await.is_err(),
        "un dossier déjà là : le refus du serveur remonte"
    );
}

/// Deux commandes SFTP concurrentes sur un onglet sans canal
/// ouvert n'en gardent qu'un ; le canal perdu de la course est refermé chez le
/// serveur, pas laissé ouvert.
#[tokio::test]
async fn deux_ouvertures_concurrentes_du_canal_n_en_gardent_qu_une() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config("");
    let app = app_de_test();
    let _onglet = onglet_reel(&app, 1, serveur.port).await;
    let state = app.state::<SessionStore>();
    let (a, b) = tokio::join!(sftp_of(&state, 1), sftp_of(&state, 1));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert!(
        std::sync::Arc::ptr_eq(&a, &b),
        "un seul canal pour l'onglet"
    );
    let ouverts = serveur.sous_systemes_sftp.load(Ordering::SeqCst);
    assert!((1..=2).contains(&ouverts), "{ouverts} canaux ouverts");
    if ouverts == 2 {
        attendre("la fermeture du canal perdant", || {
            serveur.fermetures.load(Ordering::SeqCst) >= 1
        })
        .await;
    }
    assert_eq!(
        a.realpath(".").await,
        "/home/testuser",
        "le canal gardé sert"
    );
}

/// `sftp-server` tué chez le serveur : l'opération suivante rouvre un canal,
/// au lieu d'échouer jusqu'à la fermeture de l'onglet.
#[tokio::test]
async fn un_canal_sftp_mort_se_rouvre() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config("");
    let app = app_de_test();
    let _onglet = onglet_reel(&app, 1, serveur.port).await;
    let st = || app.state::<SessionStore>();
    sftp_mkdir(st(), 1, "/fs/ui-mort-avant".into())
        .await
        .unwrap();
    let canal = sftp_of(&st(), 1).await.unwrap();
    serveur.sftp_a_tuer.notify_waiters();
    attendre("le client voit son canal mort", || canal.mort()).await;
    sftp_mkdir(st(), 1, "/fs/ui-mort-apres".into())
        .await
        .expect("un nouveau canal doit s'ouvrir");
    assert!(fs_est_dossier("/fs/ui-mort-apres"));
    assert_eq!(serveur.sous_systemes_sftp.load(Ordering::SeqCst), 2);
}

/// Fermer l'onglet ferme aussi son canal SFTP chez le serveur
/// (le terminal, lui, reste ouvert ici : le test garde son PTY).
#[tokio::test]
async fn fermer_l_onglet_ferme_le_canal_sftp() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config("");
    let app = app_de_test();
    let _onglet = onglet_reel(&app, 1, serveur.port).await;
    // Le magasin garde la seule référence au canal : c'est elle que la
    // fermeture de l'onglet referme.
    drop(sftp_of(&app.state::<SessionStore>(), 1).await.unwrap());
    let avant = serveur.fermetures.load(Ordering::SeqCst);
    pty_close(app.handle().clone(), app.state::<SessionStore>(), 1)
        .await
        .unwrap();
    attendre("le serveur voit le canal SFTP se fermer", || {
        serveur.fermetures.load(Ordering::SeqCst) > avant
    })
    .await;
    assert!(app.state::<SessionStore>().inner.lock().unwrap().is_empty());
}

/// Un équipement qui ignore le second canal d'une session laisse l'ouverture du
/// panneau en attente. Fermer l'onglet y met fin et déconnecte tout de suite.
#[tokio::test]
async fn fermer_l_onglet_deconnecte_malgre_une_ouverture_sftp_sans_reponse() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config(&config_du_serveur(serveur.port).replace("testuser", "un-seul-canal"));
    let app = app_de_test();
    let store = || app.state::<SessionStore>();
    pty_open(app.handle().clone(), store(), 3, "srv".into(), None, 80, 24)
        .await
        .unwrap();
    let (liste, ()) = tokio::join!(sftp_list(store(), 3, "/".into()), async {
        attendre("un second canal demandé", || {
            serveur.canaux_ignores.load(Ordering::SeqCst) > 0
        })
        .await;
        pty_close(app.handle().clone(), store(), 3).await.unwrap();
        attendre("la déconnexion", || {
            serveur.deconnexions.load(Ordering::SeqCst) == 1
        })
        .await;
    });
    assert!(liste.unwrap_err().contains("onglet"));
}

/// Un tunnel arrêté pendant qu'il s'ouvre ne s'installe pas, et
/// sa socket d'écoute est refermée.
#[tokio::test]
async fn un_tunnel_arrete_pendant_son_ouverture_n_est_pas_installe() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config(&config_du_serveur(serveur.port));
    let app = app_de_test();
    let port_local = port_libre();
    let def = tunnel_def_save(
        None,
        "srv".into(),
        "local".into(),
        port_local,
        Some("cible".into()),
        Some(80),
        None,
    )
    .unwrap();
    let tunnels = || app.state::<TunnelStore>();
    let (issue, ()) = tokio::join!(
        tunnel_start(app.handle().clone(), tunnels(), def.id.clone(), None),
        async {
            attendre("l'ouverture en cours", || {
                tunnels().en_cours.lock().unwrap().contains_key(&def.id)
            })
            .await;
            tunnel_stop(tunnels(), def.id.clone()).await.unwrap();
        }
    );
    assert_eq!(
        issue.err().as_deref(),
        Some("Tunnel arrêté pendant l'ouverture.")
    );
    assert!(tunnel_status(tunnels()).is_empty(), "rien d'installé");
    std::net::TcpListener::bind(("127.0.0.1", port_local))
        .expect("la socket d'écoute du tunnel arrêté est refermée");
}

/// Occupe le seul fil bloquant du runtime, comme un portefeuille verrouillé
/// retient la lecture du trousseau, jusqu'à ce que l'émetteur rendu tombe.
fn trousseau_retenu() -> std::sync::mpsc::Sender<()> {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    tokio::task::spawn_blocking(move || rx.recv());
    tx
}

fn un_seul_fil_bloquant() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap()
}

/// Fermer l'onglet pendant que le trousseau attend son mot de passe annule
/// l'ouverture : la connexion ne part pas, et rien ne reste sans onglet. Le même
/// numéro resservi se connecte.
#[test]
fn un_onglet_ferme_pendant_la_lecture_du_trousseau_ne_se_connecte_pas() {
    un_seul_fil_bloquant().block_on(async {
        let serveur = lancer_serveur().await;
        let _g = with_ssh_config(&config_du_serveur(serveur.port));
        let app = app_de_test();
        let store = || app.state::<SessionStore>();
        let ouvrir = || pty_open(app.handle().clone(), store(), 7, "srv".into(), None, 80, 24);
        let trousseau = trousseau_retenu();
        let (issue, ()) = tokio::join!(ouvrir(), async {
            attendre("l'ouverture inscrite", || {
                store().en_cours.lock().unwrap().contains(&7)
            })
            .await;
            pty_close(app.handle().clone(), store(), 7).await.unwrap();
            drop(trousseau);
        });
        assert_eq!(issue.err().as_deref(), Some(CONNEXION_ANNULEE));
        assert!(open_sessions(store()).is_empty());
        assert_eq!(serveur.connexions.load(Ordering::SeqCst), 0);
        assert!(store().en_cours.lock().unwrap().is_empty());
        assert!(store().annules.lock().unwrap().is_empty());

        ouvrir().await.unwrap();
        assert_eq!(open_sessions(store()).len(), 1);
        pty_close(app.handle().clone(), store(), 7).await.unwrap();
        // Un alias inconnu échoue sans rien laisser d'inscrit.
        assert!(pty_open(
            app.handle().clone(),
            store(),
            8,
            "absent".into(),
            None,
            80,
            24
        )
        .await
        .is_err());
        assert!(store().en_cours.lock().unwrap().is_empty());
    });
}

/// De même pour un tunnel, neuf ou relancé alors que l'ancien tourne encore.
#[test]
fn un_tunnel_arrete_pendant_la_lecture_du_trousseau_ne_s_ouvre_pas() {
    un_seul_fil_bloquant().block_on(async {
        let serveur = lancer_serveur().await;
        let _g = with_ssh_config(&config_du_serveur(serveur.port));
        let app = app_de_test();
        let tunnels = || app.state::<TunnelStore>();
        let def = tunnel_def_save(
            None,
            "srv".into(),
            "local".into(),
            port_libre(),
            Some("cible".into()),
            Some(80),
            None,
        )
        .unwrap();
        let ouvrir = || tunnel_start(app.handle().clone(), tunnels(), def.id.clone(), None);
        for relance in [false, true] {
            if relance {
                ouvrir().await.unwrap();
            }
            let avant = serveur.connexions.load(Ordering::SeqCst);
            let trousseau = trousseau_retenu();
            let (issue, ()) = tokio::join!(ouvrir(), async {
                attendre("l'ouverture inscrite", || {
                    tunnels().en_cours.lock().unwrap().contains_key(&def.id)
                })
                .await;
                tunnel_stop(tunnels(), def.id.clone()).await.unwrap();
                drop(trousseau);
            });
            assert_eq!(
                issue.err().as_deref(),
                Some("Tunnel arrêté pendant l'ouverture."),
                "relance : {relance}"
            );
            assert!(tunnel_status(tunnels()).is_empty());
            assert_eq!(serveur.connexions.load(Ordering::SeqCst), avant);
            assert!(tunnels().en_cours.lock().unwrap().is_empty());
        }
    });
}

/// Un échec de `tunnel_start` (port local pris, serveur injoignable) retire
/// l'identifiant de `en_cours`, sinon un `tunnel_stop` ultérieur noterait une
/// annulation pour rien. Chemins éprouvés : `Tunnel::open` refusé, puis
/// connexion refusée.
#[tokio::test]
async fn un_tunnel_qui_echoue_a_s_ouvrir_ne_reste_pas_en_cours() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config(&format!(
        "{}\nHost mort\n  HostName 127.0.0.1\n  Port {}\n  User testuser\n",
        config_du_serveur(serveur.port),
        port_libre()
    ));
    let app = app_de_test();
    let tunnels = || app.state::<TunnelStore>();
    let occupe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port_pris = occupe.local_addr().unwrap().port();
    for (alias, port_local) in [("srv", port_pris), ("mort", port_libre())] {
        let def = tunnel_def_save(
            None,
            alias.into(),
            "local".into(),
            port_local,
            Some("cible".into()),
            Some(80),
            None,
        )
        .unwrap();
        let issue = tunnel_start(app.handle().clone(), tunnels(), def.id.clone(), None).await;
        assert!(issue.is_err(), "{alias} : l'ouverture devait échouer");
        assert!(
            !tunnels().en_cours.lock().unwrap().contains_key(&def.id),
            "{alias} : l'échec laisse l'identifiant dans en_cours"
        );
        tunnel_stop(tunnels(), def.id.clone()).await.unwrap();
        assert!(
            !tunnels().annules.lock().unwrap().contains(&def.id),
            "{alias} : un arrêt après l'échec note une annulation pour rien"
        );
    }
    drop(occupe);
}

/// Relancer un tunnel ferme l'ancien avant d'ouvrir le nouveau
/// (sans quoi la seconde écoute sur le même port échouerait), et le magasin
/// n'en garde qu'un. Le relancer deux fois à la fois n'est pas jouable ici :
/// les deux ouvertures se disputeraient le port local fixe (un port à 0 est
/// refusé par `TunnelDef::validate`).
#[tokio::test]
async fn relancer_un_tunnel_ferme_l_ancien_et_n_en_garde_qu_un() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config(&config_du_serveur(serveur.port));
    let app = app_de_test();
    let port_local = port_libre();
    let def = tunnel_def_save(
        None,
        "srv".into(),
        "local".into(),
        port_local,
        Some("cible".into()),
        Some(80),
        None,
    )
    .unwrap();
    let tunnels = || app.state::<TunnelStore>();
    tunnel_start(app.handle().clone(), tunnels(), def.id.clone(), None)
        .await
        .unwrap();
    tunnel_start(app.handle().clone(), tunnels(), def.id.clone(), None)
        .await
        .expect("la relance reprend le port de l'ancien, fermé d'abord");
    assert_eq!(tunnel_status(tunnels()).len(), 1);
    tunnel_stop(tunnels(), def.id.clone()).await.unwrap();
    assert!(tunnel_status(tunnels()).is_empty());
    std::net::TcpListener::bind(("127.0.0.1", port_local))
        .expect("l'arrêt referme la socket d'écoute");
}

/// Une ligne publique OpenSSH quelconque : le serveur de test ne l'analyse pas.
const CLE_PUBLIQUE: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHRlc3Q avash@test";

/// Le dépôt de clé installe, puis dit « déjà présente » au second
/// passage. Le serveur de test répond le seul marqueur, SANS écho de la
/// commande : l'écho contiendrait les deux marqueurs, et `interpret_deploy`
/// conclurait « installée » pour la mauvaise raison.
#[tokio::test]
async fn key_deploy_installe_puis_dit_deja_presente() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config("");
    let deposer = || {
        key_deploy(
            "127.0.0.1".into(),
            Some(serveur.port),
            "deploy".into(),
            "mdp".into(),
            CLE_PUBLIQUE.into(),
        )
    };
    assert_eq!(deposer().await.unwrap(), "Clé installée sur le serveur.");
    assert_eq!(
        deposer().await.unwrap(),
        "La clé était déjà autorisée sur ce serveur."
    );
}

/// Un refus du shell distant (code non nul) remonte avec son code
/// et la sortie du serveur, au lieu d'un « installée » de complaisance.
#[tokio::test]
async fn key_deploy_signale_un_code_non_nul_avec_la_sortie_du_serveur() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config("");
    let e = key_deploy(
        "127.0.0.1".into(),
        Some(serveur.port),
        "sans-droit".into(),
        "mdp".into(),
        CLE_PUBLIQUE.into(),
    )
    .await
    .unwrap_err();
    assert!(e.contains("code 3"), "{e}");
    assert!(e.contains("Permission denied"), "{e}");
}

/// Le prêt de l'agent du poste ne se décide pas
/// par un booléen de la page : sans accord donné pour cet hôte dans la boîte
/// native, l'exécuteur refuse la commande avant toute redirection, et
/// l'accord d'un autre hôte ne vaut pas pour lui.
#[tokio::test]
async fn sans_accord_natif_l_agent_n_est_pas_prete() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config("");
    let app = app_de_test();
    let (partagee, _pty) = onglet_reel(&app, 1, serveur.port).await;
    let sans = executeur(&partagee, None);
    assert_eq!(
        sans("true".into(), None).await.unwrap_err(),
        crate::pret_agent::REFUS
    );
    let accords = crate::pret_agent::AccordsAgent::default();
    accords.accorder("u@10.0.0.6:22".to_owned());
    let autre = executeur(
        &partagee,
        Some((accords, format!("testuser@127.0.0.1:{}", serveur.port))),
    );
    assert_eq!(
        autre("true".into(), None).await.unwrap_err(),
        crate::pret_agent::REFUS
    );
}

// ---------- Téléchargements : cible locale ----------

/// Le chemin local d'un téléchargement réussi.
fn chemin_du_message(fait: &TransfertFait) -> std::path::PathBuf {
    std::path::PathBuf::from(&fait.chemin)
}

/// Deux téléchargements de même nom menés de front (deux onglets, deux
/// fichiers différents) reçoivent deux cibles distinctes, chacune identique à
/// sa source : aucun ne tronque ni ne promeut le partiel de l'autre.
#[tokio::test]
async fn deux_telechargements_homonymes_menes_de_front_arrivent_chacun_entier() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config("");
    let app = app_de_test();
    let _un = onglet_reel(&app, 1, serveur.port).await;
    let _deux = onglet_reel(&app, 2, serveur.port).await;
    let un: Vec<u8> = (0..1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    let deux: Vec<u8> = (0..1024 * 1024u32).map(|i| (i % 241) as u8).collect();
    fs_poser("/fs/lent/ui-homonyme-un/journal.bin", &un);
    fs_poser("/fs/lent/ui-homonyme-deux/journal.bin", &deux);
    let st = || app.state::<SessionStore>();
    let tr = || app.state::<TransfertsStore>();
    let (ra, rb) = tokio::join!(
        sftp_download(
            app.handle().clone(),
            st(),
            tr(),
            1,
            101,
            "/fs/lent/ui-homonyme-un/journal.bin".into(),
            None,
        ),
        sftp_download(
            app.handle().clone(),
            st(),
            tr(),
            2,
            102,
            "/fs/lent/ui-homonyme-deux/journal.bin".into(),
            None,
        ),
    );
    let (a, b) = (
        chemin_du_message(&ra.unwrap()),
        chemin_du_message(&rb.unwrap()),
    );
    assert_ne!(a, b, "deux transferts en vol ont reçu la même cible");
    assert!(std::fs::read(&a).unwrap() == un, "{} est faux", a.display());
    assert!(
        std::fs::read(&b).unwrap() == deux,
        "{} est faux",
        b.display()
    );
    let _ = std::fs::remove_file(a);
    let _ = std::fs::remove_file(b);
}

/// Un dossier dont le téléchargement est annulé se reprend dans le même dossier
/// local à la relance, au lieu de repartir de zéro dans `nom (2)`.
#[tokio::test]
async fn un_dossier_annule_puis_relance_reprend_dans_le_meme_dossier() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config("");
    let app = app_de_test();
    let _onglet = onglet_reel(&app, 1, serveur.port).await;
    fs_poser("/fs/ui-reprise-dossier/a.txt", b"alpha");
    fs_poser("/fs/ui-reprise-dossier/sous/b.txt", b"beta");
    let st = || app.state::<SessionStore>();
    let tr = || app.state::<TransfertsStore>();
    let annuler = async {
        while !sftp_annuler(tr(), 201) {
            tokio::task::yield_now().await;
        }
    };
    let (premier, ()) = tokio::join!(
        sftp_download(
            app.handle().clone(),
            st(),
            tr(),
            1,
            201,
            "/fs/ui-reprise-dossier".into(),
            Some(true),
        ),
        annuler,
    );
    let e = premier.expect_err("le premier passage est annulé");
    assert!(e.contains(avash::sftp::ANNULE), "{e}");
    let dossier = avash::sftp::default_local_dir().join("ui-reprise-dossier");
    assert!(dossier.is_dir(), "le premier passage a créé le dossier");
    let second = sftp_download(
        app.handle().clone(),
        st(),
        tr(),
        1,
        202,
        "/fs/ui-reprise-dossier".into(),
        Some(true),
    )
    .await
    .unwrap();
    assert_eq!(
        chemin_du_message(&second),
        dossier,
        "la relance reprend dans le même dossier"
    );
    assert_eq!(std::fs::read(dossier.join("a.txt")).unwrap(), b"alpha");
    assert_eq!(
        std::fs::read(dossier.join("sous").join("b.txt")).unwrap(),
        b"beta"
    );
    let _ = std::fs::remove_dir_all(&dossier);
}

/// Quel que soit le nom distant, `sftp_download` n'écrit que directement sous
/// le dossier de téléchargement : la page ne choisit pas la cible, et un nom
/// hostile ne la fait pas sortir de ce dossier.
#[tokio::test]
async fn sftp_download_ecrit_toujours_sous_telechargements() {
    let serveur = lancer_serveur().await;
    let _g = with_ssh_config("");
    let app = app_de_test();
    let _onglet = onglet_reel(&app, 1, serveur.port).await;
    let racine = avash::sftp::default_local_dir();
    let mut numero = 300;
    for nom in ["C:evil.dll", "x\\..\\..\\evil", ".bashrc", "..."] {
        let distant = format!("/fs/ui-hostile/{nom}");
        fs_poser(&distant, b"charge");
        numero += 1;
        let message = sftp_download(
            app.handle().clone(),
            app.state::<SessionStore>(),
            app.state::<TransfertsStore>(),
            1,
            numero,
            distant.clone(),
            None,
        )
        .await
        .unwrap_or_else(|e| panic!("{nom} : {e}"));
        let chemin = chemin_du_message(&message);
        assert_eq!(
            chemin.parent(),
            Some(racine.as_path()),
            "{nom} écrit hors du dossier de téléchargement : {}",
            chemin.display()
        );
        assert_eq!(std::fs::read(&chemin).unwrap(), b"charge", "{nom}");
        let _ = std::fs::remove_file(&chemin);
    }
    for distant in ["/", "/fs/ui-hostile/..", "/fs/ui-hostile/."] {
        numero += 1;
        assert!(
            sftp_download(
                app.handle().clone(),
                app.state::<SessionStore>(),
                app.state::<TransfertsStore>(),
                1,
                numero,
                distant.into(),
                None,
            )
            .await
            .is_err(),
            "{distant} n'a pas de nom de fichier"
        );
    }
}
