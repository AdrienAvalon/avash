//! Canal de mise à jour : dire au front qui installe les mises à jour.
//!
//! Le manifeste `latest.json` ne déclare que `linux-x86_64` (l'`AppImage`),
//! `windows-x86_64` (le setup NSIS) et `darwin-aarch64` (l'`app` macOS) ; le
//! greffon `tauri-plugin-updater` échouerait ailleurs :
//!
//! - `.deb`/`.rpm` : la clé spécifique manque, le greffon retombe sur
//!   l'`AppImage` que `install_deb`/`install_rpm` rejettent
//!   (`InvalidUpdaterFormat`). C'est `apt`/`dnf` qui met à jour.
//! - AUR/Flathub (`cargo build` nu, `bundle_type()` rend `None`) : même
//!   retombée, et `/usr` comme `/app` sont en lecture seule. C'est
//!   `pacman`/`flatpak` qui met à jour.
//! - Archive portable Windows (binaire non estampillé, `None`) : le greffon
//!   installerait une seconde copie dans `%LOCALAPPDATA%\Programs` et le
//!   dossier portable resterait à la version installée. On renvoie vers la page
//!   de release.
//!
//! Seuls l'`AppImage` (Linux), le setup NSIS/MSI (Windows installé) et l'`app`
//! (macOS), que `latest.json` sert réellement, gardent la mise à jour intégrée
//! par le greffon.

use tauri::utils::config::BundleType;
use tauri::utils::platform::bundle_type;

/// Qui installe la mise à jour de l'empaquetage courant, pour le front :
///
/// - `"greffon"` : le greffon updater installe (`AppImage`, Windows installé,
///   macOS) ; le front propose la mise à jour intégrée ;
/// - `"gestionnaire"` : un gestionnaire de paquets met à jour (Flatpak, AUR,
///   Flathub, `.deb`, `.rpm`) ; le front y renvoie l'utilisateur ;
/// - `"archive"` : archive portable Windows non estampillée ; le front renvoie
///   vers la page de release pour télécharger la nouvelle archive.
///
/// Chaîne plutôt que booléen : `gestionnaire` et `archive` court-circuitent tous
/// deux le greffon mais avec un message distinct (pas de « gestionnaire de
/// paquets » sur une archive Windows).
#[tauri::command]
#[must_use]
pub fn canal_de_mise_a_jour() -> &'static str {
    canal(
        bundle_type(),
        cfg!(target_os = "linux"),
        cfg!(target_os = "windows"),
        std::env::var_os("FLATPAK_ID").is_some(),
    )
}

/// Décision isolée du greffon et de l'environnement pour être testable sur
/// n'importe quelle plateforme (linux/windows passés en paramètre).
fn canal(bundle: Option<BundleType>, linux: bool, windows: bool, flatpak: bool) -> &'static str {
    // Flatpak : /app en lecture seule, c'est flatpak qui met à jour, quelle que
    // soit l'estampille du binaire.
    if flatpak {
        return "gestionnaire";
    }
    // Linux hors AppImage : .deb/.rpm (bundle Deb/Rpm) et AUR/Flathub (bundle
    // None) retomberaient sur l'AppImage que latest.json sert seul. Le
    // gestionnaire de paquets (pacman/apt/dnf) met à jour.
    if linux && bundle != Some(BundleType::AppImage) {
        return "gestionnaire";
    }
    // Archive portable Windows : binaire brut jamais estampillé (bundle None). Le
    // greffon installerait le setup NSIS ailleurs (%LOCALAPPDATA%\Programs) en
    // laissant le dossier portable en arrière : on renvoie vers la release.
    if windows && bundle.is_none() {
        return "archive";
    }
    // AppImage, Windows installé (Nsis/Msi) et macOS (App) : le greffon installe.
    "greffon"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatpak_passe_par_le_gestionnaire() {
        // FLATPAK_ID posé : /app en lecture seule, aucune installation possible,
        // quelle que soit l'estampille du binaire.
        assert_eq!(canal(None, true, false, true), "gestionnaire");
        assert_eq!(
            canal(Some(BundleType::AppImage), true, false, true),
            "gestionnaire"
        );
    }

    #[test]
    fn linux_hors_appimage_passe_par_le_gestionnaire() {
        // deb, rpm et AUR/Flathub (bundle None) retomberaient sur l'AppImage,
        // seule clé linux-x86_64 de latest.json, et échoueraient.
        assert_eq!(
            canal(Some(BundleType::Deb), true, false, false),
            "gestionnaire"
        );
        assert_eq!(
            canal(Some(BundleType::Rpm), true, false, false),
            "gestionnaire"
        );
        assert_eq!(canal(None, true, false, false), "gestionnaire");
    }

    #[test]
    fn l_appimage_passe_par_le_greffon() {
        // Le seul canal Linux que latest.json sert vraiment : on n'y touche pas.
        assert_eq!(
            canal(Some(BundleType::AppImage), true, false, false),
            "greffon"
        );
    }

    #[test]
    fn l_archive_portable_windows_renvoie_a_la_release() {
        // Le zip portable contient un avash-ui.exe non estampillé (None) : le
        // greffon installerait le setup NSIS ailleurs et la mise à jour serait
        // reproposée à chaque lancement. On renvoie vers la nouvelle archive.
        assert_eq!(canal(None, false, true, false), "archive");
    }

    #[test]
    fn windows_installe_et_macos_passent_par_le_greffon() {
        // Setup NSIS/MSI (Windows installé) et app (macOS) ont chacun leur clé
        // dédiée dans latest.json : le greffon les installe.
        assert_eq!(canal(Some(BundleType::Nsis), false, true, false), "greffon");
        assert_eq!(canal(Some(BundleType::Msi), false, true, false), "greffon");
        assert_eq!(canal(Some(BundleType::App), false, false, false), "greffon");
    }
}
