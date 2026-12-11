//! Avash GUI : coquille Tauri 2. Sessions PTY multi-onglets côté Rust.

pub mod commands;
#[cfg(windows)]
mod fenetre_windows;
pub mod journal;
pub mod journal_session;
pub mod langue;
pub mod rdp;
mod rdp_reception;
mod rdp_standard;
mod vnc_clair;

pub use commands::*;

/// Un fichier déposé sur la fenêtre est un geste de l'utilisateur que le natif
/// voit avant la webview : c'est ici qu'il est retenu comme chemin désigné
/// (voir `commands::choix_locaux`), pas sur la foi du front.
fn retenir_un_depot<R: tauri::Runtime>(fenetre: &tauri::Window<R>, evenement: &tauri::WindowEvent) {
    if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = evenement {
        use tauri::Manager as _;
        let app = fenetre.app_handle().clone();
        let chemins = paths.clone();
        tauri::async_runtime::spawn(async move {
            commands::designer(
                &app.state::<commands::ChoixLocaux>(),
                &app.state::<rdp::RdpStore>(),
                chemins,
            )
            .await;
        });
    }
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
        commands::purger_la_page(vue.app_handle());
    }
}

/// Les greffons de Tauri dont l'application se sert.
fn greffons() -> tauri::Builder<tauri::Wry> {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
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
        .on_window_event(retenir_un_depot)
        .on_page_load(purger_au_chargement)
        .setup(preparer)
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
        commands::canal_de_mise_a_jour,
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
        commands::diagnostic_noter_rendu,
        commands::terminal_webgl_permis,
        commands::onglets_memoriser,
        commands::onglets_memorises,
        commands::serie_ports,
        commands::serie_open,
        commands::host_delete,
        commands::host_get,
        commands::host_update,
        commands::folders_list,
        commands::folder_create,
        commands::folder_delete,
        commands::folder_rename,
        commands::host_set_folder,
        commands::password_save,
        commands::password_forget,
        commands::known_hosts_forget,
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
        rdp::rdp_host_delete,
        rdp::rdp_host_set_folder,
        rdp::rdp_password_save,
        rdp::rdp_diagnostic,
        rdp::rdp_host_set_sans_nla,
        rdp::rdp_host_set_tls_herite,
        rdp::rdp_accord_securite_standard,
        rdp::rdp_host_retirer_securite_standard,
        rdp::rdp_accord_vnc_clair,
        rdp::rdp_host_retirer_vnc_clair,
        rdp::rdp_password_known,
        rdp::rdp_password_move,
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
