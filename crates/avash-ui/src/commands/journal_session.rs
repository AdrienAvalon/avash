//! Commandes du journal de session (conception 6.6) ; la tâche 6 y ajoute
//! les réglages et les clés.

use tauri::{AppHandle, Manager as _, Runtime};

/// Clôt tous les journaux de session ouverts (`end` « shutdown ») puis
/// l'index, et ne rend la main qu'une fois fait.
///
/// Relecture de la tâche 5 : sous Windows, `update.install()` lance
/// l'installeur puis quitte par `std::process::exit`, sans `RunEvent::Exit` ;
/// `relaunch()` ailleurs fait de même. Les sessions encore ouvertes s'y
/// relisaient « tronquées » et l'index restait sans clôture. Le front
/// l'appelle donc après avoir fermé ses onglets et avant d'installer ou de
/// redémarrer. Sans danger à rejouer : `RunEvent::Exit` le refait à vide. Si
/// l'installation échoue ensuite, Avash continue, ses sessions suivantes
/// s'écrivent hors index (l'onglet le dit) jusqu'au prochain lancement.
#[tauri::command]
pub async fn journal_arreter<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    super::bloquant(move || {
        app.state::<crate::journal_session::JournalSessions>()
            .arreter();
        Ok(())
    })
    .await
}
