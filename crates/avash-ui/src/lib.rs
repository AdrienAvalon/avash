//! Avash GUI : coquille Tauri 2. Sessions PTY multi-onglets côté Rust.

mod cle_hote;
pub mod commands;
#[cfg(windows)]
mod fenetre_windows;
pub mod journal;
pub mod journal_session;
pub mod langue;
mod machine;
mod pret_agent;
pub mod rdp;
mod rdp_reception;
mod rdp_standard;
mod reprise_journal;
mod suivi_secret;
mod vnc_clair;

pub use commands::*;

/// Un fichier déposé sur la fenêtre est un geste de l'utilisateur que le natif
/// voit avant la webview : c'est ici qu'il est retenu comme chemin désigné
/// pour un envoi (voir `commands::choix_locaux`), pas sur la foi du front.
///
/// Retenu ici même, avant de rendre la main : la page reçoit le même dépôt et
/// peut appeler `sftp_upload` aussitôt. Seule l'annonce aux processus de
/// bureau distant, qui écrit sur leur entrée standard, part en tâche.
fn retenir_un_depot<R: tauri::Runtime>(fenetre: &tauri::Window<R>, evenement: &tauri::WindowEvent) {
    if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = evenement {
        use tauri::Manager as _;
        retenir_depot_dans(fenetre.app_handle(), paths);
    }
}

/// Les événements de la fenêtre : un dépôt de fichiers, une demande de fermeture.
fn suivre_la_fenetre<R: tauri::Runtime>(
    fenetre: &tauri::Window<R>,
    evenement: &tauri::WindowEvent,
) {
    retenir_un_depot(fenetre, evenement);
    if let tauri::WindowEvent::CloseRequested { .. } = evenement {
        commands::fermeture_demandee(fenetre);
    }
}

/// Le cœur de `retenir_un_depot`, sans la fenêtre.
fn retenir_depot_dans<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    chemins: &[std::path::PathBuf],
) {
    use tauri::Manager as _;
    app.state::<commands::ChoixLocaux>()
        .retenir(chemins.iter().cloned());
    let app = app.clone();
    let chemins = chemins.to_vec();
    tauri::async_runtime::spawn(async move {
        rdp::annoncer_designations(&app.state::<rdp::RdpStore>(), &chemins).await;
    });
}

/// Dit pourquoi l'application ne s'est pas lancée, et rend le code de sortie.
///
/// Windows ne montre pas stderr en release (`windows_subsystem = "windows"`) :
/// sans cela, une `WebView2` absente ou un `WebKitGTK` cassé fermerait
/// l'application sans un mot. Le message part sur `sortie` (stderr) et au
/// journal ; sous Windows, `run` ouvre en plus une boîte native.
pub(crate) fn rapporter_echec_lancement(
    erreur: &dyn std::fmt::Display,
    sortie: &mut dyn std::io::Write,
) -> (String, i32) {
    let message = format!("Avash n'a pas pu démarrer : {erreur}");
    tracing::error!("{message}");
    let _ = writeln!(sortie, "{message}");
    (message, 1)
}

/// Boîte de message native pour un échec de lancement : sans console, c'est le
/// seul endroit où l'utilisateur Windows peut lire la cause.
#[cfg(windows)]
fn boite_echec_lancement(message: &str) {
    const MB_ICONERROR: u32 = 0x0000_0010;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(
            hwnd: *mut std::ffi::c_void,
            texte: *const u16,
            titre: *const u16,
            genre: u32,
        ) -> i32;
    }
    let large = |s: &str| {
        s.encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    };
    let (texte, titre) = (large(message), large("Avash"));
    // SAFETY: `texte` et `titre` sont des tampons UTF-16 terminés par un zéro,
    // vivants pendant tout l'appel (liés au-dessus) ; une fenêtre parente nulle
    // est admise par l'API, qui ne conserve aucun des pointeurs.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            texte.as_ptr(),
            titre.as_ptr(),
            MB_ICONERROR,
        );
    }
}

/// Les états partagés par les commandes : magasins des sessions, tunnels,
/// bureaux, transferts, chemins désignés, accusés du terminal,
/// signalement du trousseau, moteur de rendu et journal de session
/// (son fil démarre dans `preparer`).
fn gerer_les_etats<R: tauri::Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder
        .manage(journal_session::JournalSessions::nouveau(
            avash::journal::repertoire(),
        ))
        .manage(commands::SessionStore::default())
        .manage(commands::TunnelStore::default())
        .manage(rdp::RdpStore::default())
        .manage(commands::TransfertsStore::default())
        .manage(commands::ChoixLocaux::default())
        .manage(cle_hote::QuestionsCleHote::default())
        .manage(pret_agent::AccordsAgent::default())
        .manage(commands::AccordLocal::default())
        .manage(commands::Accuses::default())
        .manage(commands::TrousseauSignale::default())
        .manage(commands::RenduTerminal::default())
}

/// Vrai quand le processus s'exécute dans une session RDP (Terminal Services),
/// et non sur un écran physique. `GetSystemMetrics(SM_REMOTESESSION)` renvoie
/// une valeur non nulle exactement dans ce cas (test documenté par Microsoft,
/// plus fiable que les variables d'environnement). FFI directe vers user32 ;
/// `#[link]` explicite pour ne pas dépendre d'un autre crate qui le lierait.
#[cfg(windows)]
#[must_use]
pub fn session_distante() -> bool {
    // SM_REMOTESESSION, cf. MS-RDPBCGR / winuser.h.
    const SM_REMOTESESSION: i32 = 0x1000;
    // SAFETY: GetSystemMetrics n'a ni pointeur, ni précondition, ni effet de
    // bord : l'assertion de sûreté remonte à la déclaration (`safe fn`, Rust
    // 1.82), et l'appel n'a plus besoin de bloc.
    #[link(name = "user32")]
    unsafe extern "system" {
        safe fn GetSystemMetrics(n_index: i32) -> i32;
    }
    GetSystemMetrics(SM_REMOTESESSION) != 0
}

/// Le type de session a-t-il changé depuis le lancement ? Rend le nouveau,
/// une seule fois : le remède est un redémarrage.
#[cfg(any(windows, test))]
fn changement_de_session(au_lancement: bool, maintenant: bool) -> Option<bool> {
    (au_lancement != maintenant).then_some(maintenant)
}

/// Prévient la page quand Avash, lancé sur l'écran du poste, est repris à
/// distance par RDP, ou l'inverse.
///
/// Les arguments de `WebView2` (dont la composition logicielle) sont figés à la
/// création de la vue : un changement de type de session demande un
/// redémarrage. Lecture de `GetSystemMetrics` toutes les cinq secondes ; au
/// premier changement, la page propose de redémarrer et la veille s'arrête.
#[cfg(windows)]
fn surveiller_le_type_de_session(app: tauri::AppHandle) {
    let au_lancement = session_distante();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(5));
        if let Some(distante) = changement_de_session(au_lancement, session_distante()) {
            commands::emettre(
                &app,
                "session-distante-changee",
                serde_json::json!({ "distante": distante }),
            );
            break;
        }
    });
}

/// Au début de chaque chargement de la fenêtre principale, le cœur ferme ce
/// que possédait la page précédente : une page neuve n'a aucun onglet, donc
/// aucune session. Le premier
/// chargement trouve les magasins vides.
fn purger_au_chargement<R: tauri::Runtime>(
    vue: &tauri::Webview<R>,
    charge: &tauri::webview::PageLoadPayload<'_>,
) {
    use tauri::Manager as _;
    if charge.event() == tauri::webview::PageLoadEvent::Started && vue.label() == "main" {
        commands::fermeture_entendue();
        commands::purger_la_page(vue.app_handle());
    }
}

/// Les greffons de Tauri dont l'application se sert.
fn greffons() -> tauri::Builder<tauri::Wry> {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        // Mise à jour intégrée : une version annoncée n'est une mise à jour
        // que plus récente ET portée par chaque signature du manifeste
        // (voir `commands::mise_a_jour_acceptable`).
        .plugin(
            tauri_plugin_updater::Builder::new()
                .default_version_comparator(|courante, release| {
                    let signatures: Vec<&str> = match &release.data {
                        tauri_plugin_updater::RemoteReleaseInner::Dynamic(p) => {
                            vec![p.signature.as_str()]
                        }
                        tauri_plugin_updater::RemoteReleaseInner::Static { platforms } => {
                            platforms.values().map(|p| p.signature.as_str()).collect()
                        }
                    };
                    commands::mise_a_jour_acceptable(
                        release.version > courante,
                        &release.version.to_string(),
                        signatures,
                    )
                })
                .build(),
        )
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_clipboard_manager::init())
}

/// Ramène en persistance locale au poste les mots de passe d'Avash rangés
/// dans une persistance itinérante, hors du fil de l'interface : le
/// Gestionnaire d'identification n'est pas instantané. Voir `avash::secrets`.
fn migrer_le_trousseau() {
    #[cfg(windows)]
    std::thread::spawn(
        || match avash::secrets::migrer_vers_la_persistance_locale() {
            Ok(0) => {}
            Ok(n) => tracing::info!("{n} mot(s) de passe du trousseau rendu(s) locaux au poste"),
            Err(e) => tracing::warn!("trousseau : passage en persistance locale incomplet : {e:#}"),
        },
    );
}

/// Sous Windows, `%APPDATA%` suit le profil itinérant : les données propres
/// au poste qui s'y trouvent vont sous `%LOCALAPPDATA%`, puis le journal de
/// l'application s'installe. Le déplacement passe avant le journal, qui
/// s'ouvre dans l'un des répertoires déplacés ; son bilan y est écrit juste
/// après. Ailleurs que sous Windows, les deux répertoires coïncident : rien.
fn demarrer_journal_et_migrations() {
    let migration = avash::donnees_locales::migrer_vers_le_local();
    // Le journal d'abord : tout ce qui suit peut avoir à y écrire.
    journal::installer();
    match migration {
        Ok(bilan) if bilan != avash::donnees_locales::Bilan::default() => {
            tracing::info!(?bilan, "données déplacées hors du profil itinérant");
        }
        Ok(_) => {}
        Err(e) => tracing::warn!("déplacement des données hors du profil itinérant : {e:#}"),
    }
    migrer_le_trousseau();
}

/// Réglages posés une fois l'application construite : raccourcis de
/// navigateur et reprise du moteur de rendu, que Tauri n'expose pas (voir
/// `fenetre_windows`), veille du type de session, et fil du journal
/// de session, qui charge ses clés et purge sans retarder la fenêtre.
#[allow(clippy::unnecessary_wraps)] // signature imposée par `Builder::setup`
fn preparer(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::Manager as _;
    app.state::<journal_session::JournalSessions>()
        .demarrer(app.handle().clone());
    #[cfg(target_os = "macos")]
    commands::menu_qui_demande(app.handle())?;
    #[cfg(windows)]
    {
        if let Some(fenetre) = app.get_webview_window("main") {
            fenetre_windows::regler(&fenetre);
        }
        surveiller_le_type_de_session(app.handle().clone());
    }
    Ok(())
}

/// À la sortie de l'application, les journaux de session encore ouverts
/// reçoivent leur `end` (« shutdown ») et l'index est clos : sans cela, ils se
/// reliraient « tronqués ».
fn a_la_sortie<R: tauri::Runtime>(app: &tauri::AppHandle<R>, evenement: tauri::RunEvent) {
    use tauri::Manager as _;
    if let tauri::RunEvent::Exit = evenement {
        app.state::<journal_session::JournalSessions>().arreter();
    }
}

/// Les crochets de la fenêtre : dépôt de fichiers, chargement de la page,
/// préparation une fois l'application construite.
fn crochets(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    builder
        .plugin(garde_de_navigation())
        .on_window_event(suivre_la_fenetre)
        .on_page_load(purger_au_chargement)
        .setup(preparer)
}

/// La page ne quitte jamais l'application : toute navigation de premier
/// niveau hors des fichiers embarqués est refusée.
///
/// La politique de contenu interdit à la page de joindre un serveur
/// (`connect-src`, `form-action`, `img-src`), mais elle ne borne pas la
/// navigation : `location.href = "https://…/?d=" + …` ferait sortir des
/// données par l'adresse et remplacerait l'interface, dans la fenêtre titrée
/// Avash, par une page distante. Les liens s'ouvrent par `open_external`,
/// dans le navigateur du système.
fn garde_de_navigation<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("navigation")
        .on_navigation(|_, url| {
            let permise = navigation_permise(url);
            if !permise {
                tracing::warn!(
                    schema = url.scheme(),
                    hote = url.host_str().unwrap_or(""),
                    "navigation hors de l'application refusée"
                );
            }
            permise
        })
        .build()
}

/// L'adresse est-elle celle des fichiers embarqués ? `tauri://localhost`
/// (Linux, macOS), `http(s)://tauri.localhost` (Windows), et `about:blank`.
fn navigation_permise(url: &tauri::Url) -> bool {
    match url.scheme() {
        "tauri" => url.host_str() == Some("localhost"),
        "http" | "https" => url.host_str() == Some("tauri.localhost") && url.port().is_none(),
        "about" => url.path() == "blank",
        _ => false,
    }
}

/// Les commandes offertes à la webview, à part de `run`, que la liste ferait
/// passer au-delà des 100 lignes admises par clippy.
///
/// Une commande enregistrée est une surface offerte à tout script de la
/// webview : celle que le front n'appelle pas ne s'enregistre pas (ainsi
/// `run_command`, `snippet_vars`, `password_known`, `enregistrement_en_cours`,
/// publiques dans le crate et testées). Contrôle :
/// `scripts/tests/ipc-commandes-appelees-par-le-front.sh`.
// Une liste, pas de la logique : la couper en deux ne la rendrait pas plus
// lisible, et le contrôle ci-dessus la relit d'un seul bloc.
#[allow(clippy::too_many_lines)]
fn commandes() -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        commands::list_hosts,
        commands::config_ssh_avertissements,
        commands::canal_de_mise_a_jour,
        commands::maj_autre_fenetre,
        commands::fermeture_entendue,
        commands::fermeture_accordee,
        commands::dossiers_designes,
        commands::open_external,
        commands::keyboard_locks,
        commands::pty_open,
        commands::pty_open_manual,
        commands::pty_write,
        commands::pty_ack,
        commands::pty_resize,
        commands::session_securite,
        commands::pty_close,
        commands::sftp_realpath,
        commands::sftp_list,
        commands::sftp_download,
        commands::sftp_upload,
        commands::choisir_fichiers_locaux,
        commands::sftp_annuler,
        commands::sftp_copier_vers,
        commands::sftp_mkdir,
        commands::sftp_remove,
        commands::sftp_rename,
        commands::host_save,
        commands::import_choisir,
        commands::import_scan,
        commands::import_apply,
        commands::enregistrement_demarrer,
        commands::enregistrement_arreter,
        commands::enregistrements_lister,
        commands::enregistrements_ouvrir_dossier,
        commands::journal_noter,
        commands::journal_noter_code,
        commands::journal_lister,
        commands::journal_anciens_fichiers,
        commands::journal_purger,
        commands::journal_exporter,
        commands::journal_ouvrir_dossier,
        commands::journal_arreter,
        commands::journal_reglages,
        commands::journal_retention,
        commands::journal_enregistrement,
        commands::journal_enregistrement_hote,
        commands::journal_cle_exporter,
        commands::journal_cle_importer,
        commands::journal_cle_renouveler,
        commands::journal_phrase_definir,
        commands::journal_fusionner,
        commands::journal_verifier,
        commands::journal_session_cmd,
        commands::journal_session_exit,
        commands::journal_exporter_asciicast,
        commands::journal_phrase_generer,
        commands::journal_repere,
        commands::journal_doc_sessions,
        commands::journal_doc_apercu,
        commands::journal_doc_generer,
        commands::hosts_health,
        commands::diagnostic_exporter,
        commands::signalement_apercu,
        commands::diagnostic_noter_rendu,
        commands::terminal_webgl_permis,
        commands::onglets_memoriser,
        commands::onglets_memorises,
        commands::serie_ports,
        commands::serie_open,
        commands::local_shells,
        commands::local_accord,
        commands::local_open,
        commands::host_get,
        commands::host_update,
        commands::hotes_supprimer,
        commands::hotes_cites,
        commands::hotes_ranger,
        commands::dossier_supprimer,
        commands::dossier_reglages,
        commands::dossier_regler,
        commands::operation_annuler,
        commands::folders_list,
        commands::folder_create,
        commands::folder_rename,
        commands::password_save,
        commands::password_forget,
        cle_hote::ssh_accord_cle_changee,
        pret_agent::ssh_accord_pret_agent,
        commands::keys_list,
        commands::key_generate,
        commands::key_deploy,
        commands::tunnel_defs,
        commands::tunnel_def_save,
        commands::tunnel_def_delete,
        commands::tunnel_start,
        commands::tunnel_stop,
        commands::tunnel_status,
        rdp::rdp_open,
        rdp::rdp_close,
        rdp::rdp_ouvrir_dossier,
        rdp::rdp_recevoir_fichiers,
        rdp::rdp_hosts,
        rdp::rdp_host_save,
        rdp::rdp_password_save,
        rdp::rdp_diagnostic,
        rdp::rdp_host_set_sans_nla,
        rdp::rdp_host_set_tls_herite,
        rdp::rdp_accord_securite_standard,
        rdp::rdp_host_retirer_securite_standard,
        rdp::rdp_accord_vnc_clair,
        rdp::rdp_host_retirer_vnc_clair,
        rdp::rdp_password_known,
        rdp::rdp_password_forget,
        commands::open_sessions,
        commands::snippet_list,
        commands::snippet_save,
        commands::snippet_delete,
        commands::snippet_send
    ]
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    demarrer_journal_et_migrations();
    let builder = crochets(gerer_les_etats(greffons())).plugin(langue::plugin());
    // Serveur WebDriver embarqué : la suite bout en bout pilote l'application
    // par lui sous Windows et macOS. Compilé seulement avec la fonctionnalité
    // `webdriver`, que la publication ne pose jamais.
    #[cfg(feature = "webdriver")]
    let builder = builder.plugin(tauri_plugin_wdio_webdriver::init());
    builder
        .invoke_handler(commandes())
        .build(tauri::generate_context!())
        .unwrap_or_else(|e| quitter_sur_echec(&e))
        .run(a_la_sortie);
}

/// L'application ne s'est pas construite : le dire (voir
/// `rapporter_echec_lancement`) et quitter.
fn quitter_sur_echec(e: &tauri::Error) -> ! {
    let (message, code) = rapporter_echec_lancement(e, &mut std::io::stderr());
    #[cfg(windows)]
    boite_echec_lancement(&message);
    #[cfg(not(windows))]
    let _ = message;
    std::process::exit(code);
}

#[cfg(test)]
mod tests_lancement {
    use super::rapporter_echec_lancement;

    /// Un changement de type de session
    /// (écran du poste vers RDP, ou retour) se signale ; l'absence de
    /// changement, non.
    #[test]
    fn un_changement_de_type_de_session_se_signale() {
        use super::changement_de_session;
        assert_eq!(changement_de_session(false, true), Some(true));
        assert_eq!(changement_de_session(true, false), Some(false));
        assert_eq!(changement_de_session(true, true), None);
        assert_eq!(changement_de_session(false, false), None);
    }

    /// Un échec de lancement se dit
    /// en clair et rend le code 1, au lieu d'une panique invisible sous Windows.
    #[test]
    fn un_echec_de_lancement_se_dit_sans_panique() {
        let mut sortie = Vec::new();
        let (message, code) = rapporter_echec_lancement(&"WebView2 absente", &mut sortie);
        assert_eq!(code, 1);
        assert!(message.contains("WebView2 absente"), "{message}");
        assert_eq!(String::from_utf8(sortie).unwrap(), format!("{message}\n"));
    }
}

#[cfg(test)]
mod tests_depot {
    use tauri::Manager as _;

    /// Un fichier déposé est désigné dès le retour du gestionnaire
    /// d'événement, avant toute tâche : la page, qui reçoit le même dépôt,
    /// peut l'envoyer aussitôt sans se le voir refuser.
    #[tokio::test(flavor = "current_thread")]
    async fn un_depot_est_retenu_avant_de_rendre_la_main() {
        let app = crate::commands::tests::app_de_test();
        let chemin = std::path::PathBuf::from("/tmp/depose-sur-la-fenetre.txt");
        super::retenir_depot_dans(app.handle(), std::slice::from_ref(&chemin));
        assert!(
            app.state::<crate::commands::ChoixLocaux>().designe(&chemin),
            "le dépôt n'est retenu qu'après une tâche"
        );
    }
}

#[cfg(test)]
mod tests_navigation {
    use super::navigation_permise;

    /// La page ne navigue que dans ses propres fichiers ;
    /// une adresse distante, un fichier local ou un autre schéma sont refusés.
    #[test]
    fn la_page_ne_navigue_que_dans_l_application() {
        let url = |u: &str| tauri::Url::parse(u).unwrap();
        for permise in [
            "tauri://localhost/",
            "tauri://localhost/index.html",
            "http://tauri.localhost/index.html",
            "https://tauri.localhost/",
            "about:blank",
        ] {
            assert!(navigation_permise(&url(permise)), "{permise}");
        }
        for refusee in [
            "https://essai.invalid/avash?c=secret",
            "http://tauri.localhost.essai.invalid/",
            "http://tauri.localhost:8080/",
            "tauri://essai.invalid/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<p>x</p>",
            "about:srcdoc",
        ] {
            assert!(!navigation_permise(&url(refusee)), "{refusee}");
        }
    }
}
