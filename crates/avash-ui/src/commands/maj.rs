//! Canal de mise à jour : dire au front qui installe les mises à jour.
//!
//! Le manifeste `latest.json` ne déclare que `linux-x86_64` (l'`AppImage`),
//! `windows-x86_64` (le setup NSIS) et `darwin-aarch64` (l'`app` macOS) ; le
//! greffon `tauri-plugin-updater` échouerait ailleurs :
//!
//! - `.deb`/`.rpm` : la clé spécifique manque, le greffon retombe sur
//!   l'`AppImage` que `install_deb`/`install_rpm` rejettent
//!   (`InvalidUpdaterFormat`). Et aucun dépôt apt ni rpm ne les sert : ni
//!   `apt` ni `dnf` ne les mettra à jour. On lit le manifeste et on renvoie
//!   vers la page de release.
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
///   Flathub) ; le front y renvoie l'utilisateur ;
/// - `"paquet"` : `.deb` ou `.rpm` installé à la main, qu'aucun dépôt ne met
///   à jour ; le front lit le manifeste et renvoie vers la page de release ;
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

/// Une autre fenêtre d'Avash tourne-t-elle ? L'installeur de Windows arrête tous
/// les processus de ce nom, avec leurs sessions. Ailleurs, rien n'est arrêté.
#[tauri::command(async)]
#[must_use]
pub fn maj_autre_fenetre() -> bool {
    #[cfg(windows)]
    {
        let Some(nom) = std::env::current_exe()
            .ok()
            .and_then(|e| Some(e.file_name()?.to_string_lossy().into_owned()))
        else {
            return false;
        };
        // L'outil peut ne jamais répondre : la mise à jour ne l'attend pas sans fin.
        let (dit, reponse) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let autre = avash::systeme_windows::commande("tasklist")
                .args(["/fi", &format!("IMAGENAME eq {nom}"), "/fo", "csv", "/nh"])
                .stdin(std::process::Stdio::null())
                .output()
                .is_ok_and(|s| {
                    autre_processus(
                        &String::from_utf8_lossy(&s.stdout),
                        &nom,
                        std::process::id(),
                    )
                });
            let _ = dit.send(autre);
        });
        reponse
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    false
}

/// La sortie `"nom.exe","1234","Console",…` de `tasklist` cite-t-elle `nom` sous
/// un autre numéro que `moi` ?
#[cfg(any(windows, test))]
fn autre_processus(sortie: &str, nom: &str, moi: u32) -> bool {
    sortie.lines().any(|l| {
        let mut champs = l.trim().trim_matches('"').split("\",\"");
        champs.next().is_some_and(|n| n.eq_ignore_ascii_case(nom))
            && champs
                .next()
                .and_then(|p| p.parse::<u32>().ok())
                .is_some_and(|p| p != moi)
    })
}

/// Décision isolée du greffon et de l'environnement pour être testable sur
/// n'importe quelle plateforme (linux/windows passés en paramètre).
fn canal(bundle: Option<BundleType>, linux: bool, windows: bool, flatpak: bool) -> &'static str {
    // Flatpak : /app en lecture seule, c'est flatpak qui met à jour, quelle que
    // soit l'estampille du binaire.
    if flatpak {
        return "gestionnaire";
    }
    // .deb/.rpm : le greffon retomberait sur l'AppImage, et aucun dépôt apt
    // ni rpm ne les sert : on renvoie vers la page de release.
    if linux && matches!(bundle, Some(BundleType::Deb | BundleType::Rpm)) {
        return "paquet";
    }
    // AUR/Flathub (bundle None) : le gestionnaire de paquets (pacman, flatpak)
    // met à jour.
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

/// Le comparateur de versions de la mise à jour intégrée : une version
/// annoncée n'est une mise à jour que si elle est plus récente ET que chaque
/// signature du manifeste porte cette version.
///
/// Le manifeste `latest.json` n'est pas signé ; seuls les artefacts le sont.
/// Le greffon (2.14) lie la version annoncée à la signature quand celle-ci
/// porte un champ `version:` dans son commentaire de confiance, mais les
/// signatures d'Avash (`cargo tauri signer sign`) ne portent que le nom du
/// fichier (`file:Avash_0.21.3_amd64.AppImage`). Sans ce contrôle, qui peut
/// réécrire le manifeste sans détenir la clé servirait un ancien artefact,
/// authentiquement signé, sous un numéro plus haut : une rétrogradation.
///
/// Le commentaire de confiance est lu ici avant la vérification de la
/// signature, mais c'est elle qui le couvre : le greffon refuse ensuite tout
/// artefact dont la signature globale (commentaire compris) ne vérifie pas.
pub(crate) fn mise_a_jour_acceptable<'a>(
    plus_recente: bool,
    annoncee: &str,
    signatures: impl IntoIterator<Item = &'a str>,
) -> bool {
    let annoncee = annoncee.trim_start_matches('v');
    let coeur = annoncee.split(['-', '+']).next().unwrap_or(annoncee);
    let preversion = annoncee
        .split('+')
        .next()
        .and_then(|v| v.split_once('-'))
        .map(|(_, suffixe)| suffixe);
    let mut au_moins_une = false;
    for signature in signatures {
        au_moins_une = true;
        let Some(commentaire) = commentaire_de_confiance(signature) else {
            return false;
        };
        let champs = || commentaire.split('\t');
        if let Some(v) = champs().find_map(|c| c.strip_prefix("version:")) {
            if v.trim_start_matches('v') != annoncee {
                return false;
            }
            continue;
        }
        let Some(fichier) = champs().find_map(|c| c.strip_prefix("file:")) else {
            return false;
        };
        // Un nom sans numéro (l'archive macOS d'avant la 0.22.0) ne prouve pas
        // sa version : refusé, sinon une ancienne archive bien signée passerait
        // pour la dernière.
        let nom = fichier.rsplit(['/', '\\']).next().unwrap_or(fichier);
        if version_du_fichier(nom) != Some(coeur) {
            return false;
        }
        // Une préversion signée n'est que celle qu'elle annonce, jamais la version
        // finale du même numéro.
        if preversion_du_fichier(nom) != preversion {
            return false;
        }
    }
    plus_recente && au_moins_une
}

/// Le commentaire de confiance d'une signature minisign telle que la porte
/// `latest.json` (le fichier `.sig` entier, en base64).
fn commentaire_de_confiance(signature: &str) -> Option<String> {
    let texte = String::from_utf8(base64_decode(signature.trim())?).ok()?;
    texte
        .lines()
        .find_map(|l| l.strip_prefix("trusted comment: "))
        .map(str::to_owned)
}

/// Le premier numéro `x.y.z` d'un nom d'artefact (`Avash_0.21.3_amd64.AppImage`,
/// `Avash-0.21.3-1.x86_64.rpm`).
fn version_du_fichier(fichier: &str) -> Option<&str> {
    let octets = fichier.as_bytes();
    let mut debut = 0;
    while debut < octets.len() {
        if octets[debut].is_ascii_digit()
            && (debut == 0 || !octets[debut - 1].is_ascii_alphanumeric())
        {
            let fin = octets[debut..]
                .iter()
                .position(|o| !(o.is_ascii_digit() || *o == b'.'))
                .map_or(octets.len(), |n| debut + n);
            let candidat = fichier[debut..fin].trim_end_matches('.');
            if candidat.split('.').count() == 3 && candidat.split('.').all(|p| !p.is_empty()) {
                return Some(candidat);
            }
            debut = fin;
        } else {
            debut += 1;
        }
    }
    None
}

/// Le suffixe de préversion du nom d'un artefact (`rc.1` dans
/// `Avash_0.26.0-rc.1_amd64.AppImage`). Le `-1` d'un rpm est un numéro de
/// paquet, pas une préversion.
fn preversion_du_fichier(fichier: &str) -> Option<&str> {
    let (_, reste) = fichier.split_once(version_du_fichier(fichier)?)?;
    let suffixe = reste.strip_prefix(['-', '~'])?.split('_').next()?;
    suffixe
        .starts_with(|c: char| c.is_ascii_alphabetic())
        .then_some(suffixe)
}

/// Décodage base64 standard (avec ou sans remplissage) ; `None` si la
/// chaîne n'en est pas.
fn base64_decode(texte: &str) -> Option<Vec<u8>> {
    fn valeur(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some(u32::from(c - b'A')),
            b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let utiles = texte.trim_end_matches('=').as_bytes();
    let mut sortie = Vec::with_capacity(utiles.len() * 3 / 4);
    for bloc in utiles.chunks(4) {
        let mut n = 0u32;
        for (i, c) in bloc.iter().enumerate() {
            n |= valeur(*c)? << (18 - 6 * i);
        }
        let octets = n.to_be_bytes();
        match bloc.len() {
            4 => sortie.extend_from_slice(&octets[1..4]),
            3 => sortie.extend_from_slice(&octets[1..3]),
            2 => sortie.push(octets[1]),
            _ => return None,
        }
    }
    Some(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `tasklist` cite cette fenêtre-ci aussi ; un texte sans tâche n'en cite aucune.
    #[test]
    fn une_autre_fenetre_se_reconnait_a_son_numero() {
        let ligne = |pid| format!("\"avash-ui.exe\",\"{pid}\",\"Console\",\"1\",\"98 304 Ko\"\r\n");
        let nom = "Avash-UI.exe";
        assert!(!autre_processus(&ligne(12), nom, 12));
        assert!(autre_processus(&(ligne(12) + &ligne(40)), nom, 12));
        assert!(!autre_processus("INFO: No tasks are running.\r\n", nom, 12));
    }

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
        // AUR/Flathub (bundle None) retomberaient sur l'AppImage, seule clé
        // linux-x86_64 de latest.json, et échoueraient.
        assert_eq!(canal(None, true, false, false), "gestionnaire");
    }

    #[test]
    fn deb_et_rpm_renvoient_vers_la_release() {
        // Aucun dépôt apt ni rpm : leur gestionnaire ne les mettrait jamais à
        // jour, et le greffon retomberait sur l'AppImage.
        assert_eq!(canal(Some(BundleType::Deb), true, false, false), "paquet");
        assert_eq!(canal(Some(BundleType::Rpm), true, false, false), "paquet");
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

    /// Une signature telle que `latest.json` la porte : le fichier `.sig`
    /// minisign entier, en base64, avec ce commentaire de confiance.
    fn signature(commentaire: &str) -> String {
        let sig = format!(
            "untrusted comment: signature from tauri secret key\nRUQ5Hl/qovw9+SIG\ntrusted comment: {commentaire}\nGLOBALE\n"
        );
        encoder(sig.as_bytes())
    }

    fn encoder(octets: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for bloc in octets.chunks(3) {
            let n = bloc
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, o)| n | u32::from(*o) << (16 - 8 * i));
            for i in 0..=bloc.len() {
                s.push(char::from(A[((n >> (18 - 6 * i)) & 63) as usize]));
            }
        }
        while !s.len().is_multiple_of(4) {
            s.push('=');
        }
        s
    }

    /// Un manifeste réécrit
    /// qui annonce 0.99.0 avec l'artefact et la signature d'une 0.13.1 n'est
    /// pas une mise à jour ; le vrai manifeste d'une version plus récente
    /// l'est.
    #[test]
    fn une_signature_d_une_autre_version_n_est_pas_une_mise_a_jour() {
        let ancienne = signature("timestamp:1700000000\tfile:Avash_0.13.1_amd64.AppImage");
        assert!(!mise_a_jour_acceptable(true, "0.99.0", [ancienne.as_str()]));
        let vraie = [
            signature("timestamp:1800000000\tfile:Avash_0.22.0_amd64.AppImage"),
            signature("timestamp:1800000000\tfile:Avash_0.22.0_x64-setup.exe"),
            signature("timestamp:1800000000\tfile:Avash-0.22.0-1.x86_64.rpm"),
            signature("timestamp:1800000000\tfile:Avash_0.22.0_aarch64.app.tar.gz"),
        ];
        assert!(mise_a_jour_acceptable(
            true,
            "0.22.0",
            vraie.iter().map(String::as_str)
        ));
        assert!(mise_a_jour_acceptable(
            true,
            "v0.22.0",
            vraie.iter().map(String::as_str)
        ));
        // Seul le nom du fichier compte, pas le dossier où il a été signé.
        let chemin =
            signature("timestamp:1\tfile:artefacts/avash-1.2.3/Avash_0.22.0_amd64.AppImage");
        assert!(mise_a_jour_acceptable(true, "0.22.0", [chemin.as_str()]));
        // Une seule entrée d'une autre version suffit à tout refuser.
        let melange = [vraie[0].clone(), ancienne.clone()];
        assert!(!mise_a_jour_acceptable(
            true,
            "0.22.0",
            melange.iter().map(String::as_str)
        ));
        // Pas plus récente : refusée, même bien signée.
        assert!(!mise_a_jour_acceptable(
            false,
            "0.22.0",
            vraie.iter().map(String::as_str)
        ));
        // Une archive d'avant la 0.22.0, au nom sans numéro : sa version ne se
        // prouve pas.
        let sans_numero = signature("timestamp:1\tfile:Avash.app.tar.gz");
        assert!(!mise_a_jour_acceptable(
            true,
            "99.0.0",
            [sans_numero.as_str()]
        ));
        // Un champ `version:` signé prime sur le nom.
        let versionnee = signature("timestamp:1\tfile:x.AppImage\tversion:0.22.0");
        assert!(mise_a_jour_acceptable(
            true,
            "0.22.0",
            [versionnee.as_str()]
        ));
        assert!(!mise_a_jour_acceptable(
            true,
            "0.23.0",
            [versionnee.as_str()]
        ));
        // Une préversion signée ne passe ni pour la version finale, ni pour une
        // autre préversion.
        let pre = signature("timestamp:1\tfile:Avash_0.26.0-rc.1_amd64.AppImage");
        assert!(!mise_a_jour_acceptable(true, "0.26.0", [pre.as_str()]));
        assert!(!mise_a_jour_acceptable(true, "0.26.0-rc.2", [pre.as_str()]));
        assert!(!mise_a_jour_acceptable(
            true,
            "0.26.0-rc.10",
            [pre.as_str()]
        ));
        assert!(mise_a_jour_acceptable(true, "0.26.0-rc.1", [pre.as_str()]));
        // Illisible, ou aucune signature : refusé.
        assert!(!mise_a_jour_acceptable(true, "0.22.0", ["@@@"]));
        assert!(!mise_a_jour_acceptable(true, "0.22.0", std::iter::empty()));
    }

    #[test]
    fn le_numero_se_lit_dans_le_nom_de_l_artefact() {
        assert_eq!(
            version_du_fichier("Avash_0.21.3_amd64.AppImage"),
            Some("0.21.3")
        );
        assert_eq!(
            version_du_fichier("Avash-0.21.3-1.x86_64.rpm"),
            Some("0.21.3")
        );
        assert_eq!(
            version_du_fichier("Avash_0.21.3_x64-setup.exe"),
            Some("0.21.3")
        );
        assert_eq!(version_du_fichier("Avash.app.tar.gz"), None);
        assert_eq!(
            base64_decode(&encoder(b"abc\x00\xff")),
            Some(b"abc\x00\xff".to_vec())
        );
        assert_eq!(base64_decode("a$"), None);
    }
}
