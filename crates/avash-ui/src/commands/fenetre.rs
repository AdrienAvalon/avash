//! La fermeture de la fenêtre : la page la fait confirmer quand des sessions
//! sont ouvertes, et le natif s'en charge quand elle ne répond plus.

use avash::Verrou as _;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Depuis quand une demande de fermeture attend que la page l'ait entendue.
static DEMANDE: Mutex<Option<Instant>> = Mutex::new(None);

/// Une page vivante accuse réception en quelques millisecondes.
const PATIENCE: Duration = Duration::from_secs(2);

/// Une demande de fermeture arrive ; vrai si la page n'a pas entendu la
/// précédente, donc qu'elle n'entendra pas celle-ci.
fn page_muette(demande: &mut Option<Instant>, maintenant: Instant) -> bool {
    let depuis = *demande.get_or_insert(maintenant);
    maintenant.duration_since(depuis) > PATIENCE
}

/// Dès que la page écoute la fermeture, Tauri attend sa réponse. Une page figée
/// n'en donnerait jamais : la seconde demande ferme alors sans elle.
pub(crate) fn fermeture_demandee<R: tauri::Runtime>(fenetre: &tauri::Window<R>) {
    if page_muette(&mut DEMANDE.verrou(), Instant::now()) {
        tracing::warn!("fermeture sans la page, qui ne répond plus");
        let _ = fenetre.destroy();
        return;
    }
    // La question ne se verrait pas dans une fenêtre réduite.
    if fenetre.is_minimized().unwrap_or(false) {
        let _ = fenetre.unminimize();
        let _ = fenetre.set_focus();
    }
}

/// La page a reçu la demande de fermeture et s'en occupe.
#[tauri::command]
pub fn fermeture_entendue() {
    *DEMANDE.verrou() = None;
}

/// L'utilisateur a confirmé : la page détruit la fenêtre, et l'application
/// s'arrête avec elle. Si la boucle d'événements ne la suit plus (`taskkill` sans
/// `/F` ferme aussi sa fenêtre interne sous Windows), le processus s'arrête de
/// lui-même, journaux clos.
#[tauri::command]
pub fn fermeture_accordee(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        use tauri::Manager as _;
        std::thread::sleep(Duration::from_secs(3));
        app.state::<crate::journal_session::JournalSessions>()
            .arreter();
        std::process::exit(0);
    });
}

/// Sous macOS, « Quitter » (Cmd+Q) du menu par défaut arrête l'application sans
/// passer par la fenêtre. Il est remplacé par une demande de fermeture, que la
/// page fait confirmer comme les autres. Le reste du menu est gardé : Cmd+C et
/// Cmd+V en dépendent.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn menu_qui_demande<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem, MenuItemKind};
    use tauri::Manager as _;
    const QUITTER: &str = "quitter-avash";
    let menu = Menu::default(app)?;
    if let Some(MenuItemKind::Submenu(application)) = menu.items()?.into_iter().next() {
        let dernier = application.items()?.len().saturating_sub(1);
        application.remove_at(dernier)?;
        let texte = "Quitter Avash (Quit)";
        application.append(&MenuItem::with_id(
            app,
            QUITTER,
            texte,
            true,
            Some("Cmd+Q"),
        )?)?;
    }
    app.set_menu(menu)?;
    app.on_menu_event(|app, evenement| {
        if evenement.id() == QUITTER {
            for fenetre in app.webview_windows().values() {
                let _ = fenetre.close();
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une page vivante est toujours attendue ; muette deux secondes, plus.
    #[test]
    fn une_page_qui_ne_repond_plus_ne_retient_pas_la_fenetre() {
        let debut = Instant::now();
        let mut demande = None;
        assert!(!page_muette(&mut demande, debut));
        assert!(!page_muette(&mut demande, debut + Duration::from_secs(1)));
        assert!(page_muette(&mut demande, debut + Duration::from_secs(3)));
        demande = None; // entendue
        assert!(!page_muette(&mut demande, debut + Duration::from_secs(9)));
    }
}
