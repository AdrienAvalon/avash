#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// Sous cargo-llvm-cov (`cfg(coverage)`, posé par lui seul), le profil
/// d'exécution est réécrit toutes les secondes. Le profil ne s'écrit
/// normalement qu'à la sortie du processus ; or le pilote WebDriver de la
/// suite bout en bout arrête l'application sans la laisser sortir, et cette
/// suite est le seul test à traverser les commandes Tauri. Sans ce fil, leur
/// couverture resterait à zéro (scripts/couverture.sh). Jamais dans un
/// binaire publié.
#[cfg(coverage)]
fn ecrire_le_profil_en_continu() {
    extern "C" {
        fn __llvm_profile_write_file() -> i32;
    }
    std::thread::spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        // SAFETY: fonction du runtime de profilage, liée dès que le binaire
        // est instrumenté ; sans argument ni état partagé avec nous.
        let _ = unsafe { __llvm_profile_write_file() };
    });
}

fn main() {
    // Pilotage WebDriver (suite bout en bout) : tauri-driver le signale par
    // TAURI_WEBVIEW_AUTOMATION=true, que Tauri lit lui-même pour ouvrir
    // l'automatisation de la webview. Les deux durcissements ci-dessous en
    // dépendent : le canal par lequel le pilote natif commande l'application
    // est une variable d'environnement qu'ils retireraient sinon. Sous
    // Windows, la suite passe par le serveur WebDriver embarqué (fonctionnalité
    // `webdriver`, jamais publiée) : le binaire publié n'y lève donc pas son
    // durcissement, quoi que dise la variable (voir `automatisation_lue`).
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let automatisation = automatisation_lue(
        std::env::var_os("TAURI_WEBVIEW_AUTOMATION").as_deref(),
        cfg!(target_os = "linux") || cfg!(feature = "webdriver"),
    );

    // AppImage : la bibliothèque Wayland du système d'abord (voir
    // `relance_avec_wayland_du_systeme`). Avant tout le reste : si elle a lieu,
    // la relance remplace ce processus et rien de ce qui suit n'a été fait deux
    // fois.
    #[cfg(target_os = "linux")]
    relance_avec_wayland_du_systeme();

    #[cfg(target_os = "linux")]
    {
        // Pilote NVIDIA sur X11 ou XWayland : le rendu DMABUF de WebKitGTK ne
        // parvient pas à allouer ses tampons (« Failed to create GBM buffer »)
        // et la fenêtre reste entièrement grise ; en Wayland natif, tout
        // s'affiche. Surchargeable : qui pose la variable garde sa valeur.
        if couper_dmabuf(
            std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_some(),
            std::path::Path::new("/proc/driver/nvidia/version").exists(),
            std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()),
            std::env::var("GDK_BACKEND").ok().as_deref(),
        ) {
            // SAFETY: aucun autre fil n'existe encore (le fil de profilage, sous
            // cfg(coverage), est lancé plus bas, après ce bloc) et WebKit n'est
            // pas chargé : personne ne lit l'environnement en parallèle.
            unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
        }
        // Le compositing accéléré de WebKitGTK réalloue ses tampons vidéo à
        // chaque image d'un redimensionnement, qui devient saccadé ; sans lui,
        // le débit RDP ne change pas. Surchargeable (valeur 0).
        if std::env::var_os("WEBKIT_DISABLE_COMPOSITING_MODE").is_none() {
            // SAFETY: aucun autre fil n'existe encore (le fil de profilage, sous
            // cfg(coverage), est lancé plus bas, après ce bloc) et WebKit n'est
            // pas chargé : personne ne lit l'environnement en parallèle.
            unsafe { std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1") };
        }
        // Un serveur d'inspection WebKit hérité de l'environnement ouvrirait un
        // débogueur distant sur la webview (lecture des hôtes, commandes
        // distantes) à qui s'y connecte en local : on le ferme.
        //
        // Sauf sous pilotage WebDriver, dont c'est le canal de commande : qui
        // peut poser TAURI_WEBVIEW_AUTOMATION peut poser l'autre, l'exception
        // n'ajoute aucune surface. Voir `retirer_inspecteur_webkit`.
        if retirer_inspecteur_webkit(
            std::env::var_os("WEBKIT_INSPECTOR_SERVER").is_some(),
            automatisation,
        ) {
            // SAFETY: même garantie : aucun autre fil (profilage compris, lancé
            // plus bas) et WebKit pas encore chargé.
            unsafe { std::env::remove_var("WEBKIT_INSPECTOR_SERVER") };
        }
        // WEBKIT_INSPECTOR_HTTP_SERVER ouvre un serveur HTTP d'inspection
        // distante, sans adresse de bouclage imposée, et WebKit le teste avant
        // WEBKIT_INSPECTOR_SERVER. Retiré sans exception : WebKitWebDriver ne
        // pose jamais cette variante.
        if retirer_inspecteur_http_webkit(
            std::env::var_os("WEBKIT_INSPECTOR_HTTP_SERVER").is_some(),
        ) {
            // SAFETY: même garantie : aucun autre fil (profilage compris, lancé
            // plus bas) et WebKit pas encore chargé.
            unsafe { std::env::remove_var("WEBKIT_INSPECTOR_HTTP_SERVER") };
        }
    }

    // Windows : à travers une session RDP, la composition GPU de WebView2 montre
    // un instant en noir les tuiles fraîchement peintes ; `--disable-gpu-compositing`
    // passe en logiciel, sans toucher au rendu sur écran physique.
    //
    // WebView2 concatène WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS à la ligne de
    // commande de Chromium : une valeur héritée pourrait y glisser
    // `--remote-debugging-port`, `--no-sandbox` ou `--renderer-cmd-prefix`, et
    // aucun filtre par liste noire n'est sûr (`--no-sand"box`). avash ne défère
    // donc jamais la valeur héritée : il pose la sienne en session distante, la
    // retire sinon (`action_webview2`).
    //
    // Sauf sous pilotage WebDriver : Edge WebDriver pose cette variable, c'est
    // son canal de commande. Aucune surface ajoutée (même raisonnement que
    // pour WebKit).
    #[cfg(target_os = "windows")]
    {
        let herite = std::env::var_os("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").is_some();
        match action_webview2(herite, avash_ui_lib::session_distante(), automatisation) {
            // SAFETY: sous Windows, set_var et remove_var sont toujours sûrs
            // (std::env, section Safety) ; on est de surcroît avant WebView2 et
            // avant tout autre fil (le profilage est lancé plus bas).
            ActionWebview2::Poser(v) => unsafe {
                std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", v);
            },
            // SAFETY: même garantie que le bras précédent (un commentaire
            // au-dessus du premier bras ne couvre pas le second).
            ActionWebview2::Retirer => unsafe {
                std::env::remove_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS");
            },
            ActionWebview2::NePasToucher => {}
        }
    }

    // Le fil du profil de couverture part après le bloc d'environnement : les
    // commentaires de sûreté ci-dessus supposent qu'aucun autre fil n'existe.
    #[cfg(coverage)]
    ecrire_le_profil_en_continu();

    avash_ui_lib::run();
}

/// Là où les distributions rangent `libwayland-client` : Arch et dérivées,
/// Fedora et openSUSE, Debian et Ubuntu.
#[cfg(any(target_os = "linux", test))]
const WAYLAND_DU_SYSTEME: [&str; 4] = [
    "/usr/lib/libwayland-client.so.0",
    "/usr/lib64/libwayland-client.so.0",
    "/usr/lib/x86_64-linux-gnu/libwayland-client.so.0",
    "/lib/x86_64-linux-gnu/libwayland-client.so.0",
];

/// `AppImage` : relance le processus avec la `libwayland-client` du système en
/// tête de `LD_PRELOAD`.
///
/// L'`AppImage` embarque les `libwayland-*` de la machine de construction
/// (Ubuntu), mais pas Mesa : le pilote EGL du système se retrouve lié à une
/// `libwayland-client` plus vieille que lui et refuse de créer son écran,
/// « Could not create default EGL display: `EGL_BAD_PARAMETER`. Aborting... »,
/// fenêtre jamais affichée. Seule la bibliothèque du système répare, et
/// l'éditeur de liens ne relit pas `LD_PRELOAD` en cours de route : il faut un
/// nouveau processus.
///
/// `LD_PRELOAD` reste posé après la relance : les processus de `WebKit` (rendu,
/// réseau) en sont des fils et butent sur la même erreur sans lui. Les autres
/// fils en héritent sans effet. C'est aussi ce qui arrête la boucle : au second
/// passage, la bibliothèque est déjà dans `LD_PRELOAD`.
#[cfg(target_os = "linux")]
fn relance_avec_wayland_du_systeme() {
    use std::os::unix::process::CommandExt;

    let preload = std::env::var("LD_PRELOAD").unwrap_or_default();
    let Some(appdir) = std::env::var_os("APPDIR").filter(|v| !v.is_empty()) else {
        return;
    };
    let Some(bibliotheque) = wayland_du_systeme(
        std::path::Path::new(&appdir),
        &preload,
        std::path::Path::exists,
    ) else {
        return;
    };
    let nouveau = if preload.is_empty() {
        bibliotheque.to_owned()
    } else {
        format!("{bibliotheque}:{preload}")
    };
    // `exec` ne revient que sur un échec : on continue alors sans la relance.
    // `arg0` : le nom sous lequel on a été lancé, pas « /proc/self/exe », que
    // GTK prendrait pour nom de programme (classe de fenêtre, regroupement dans
    // la barre des tâches).
    let mut arguments = std::env::args_os();
    let nom = arguments.next().unwrap_or_else(|| "avash-ui".into());
    let erreur = std::process::Command::new("/proc/self/exe")
        .arg0(nom)
        .args(arguments)
        .env("LD_PRELOAD", nouveau)
        .exec();
    eprintln!("avash : relance avec la bibliothèque Wayland du système impossible ({erreur})");
}

/// La `libwayland-client` du système à précharger, ou `None` s'il n'y a rien à
/// faire : une bibliothèque Wayland est déjà préchargée (par l'utilisateur ou
/// par une relance précédente), ou aucune n'existe hors de l'`AppImage`.
///
/// Pur à l'accès au disque près, passé en paramètre : testable partout.
#[cfg(any(target_os = "linux", test))]
fn wayland_du_systeme(
    appdir: &std::path::Path,
    preload: &str,
    existe: impl Fn(&std::path::Path) -> bool,
) -> Option<&'static str> {
    if preload.contains("libwayland-client") {
        return None;
    }
    WAYLAND_DU_SYSTEME.into_iter().find(|chemin| {
        let chemin = std::path::Path::new(chemin);
        !chemin.starts_with(appdir) && existe(chemin)
    })
}

/// Faut-il couper le rendu DMABUF de `WebKitGTK` ? Oui avec le pilote NVIDIA dès
/// que GTK passe par X11 (session X11, `XWayland`, ou `GDK_BACKEND=x11` comme
/// dans l'`AppImage`), jamais si l'utilisateur a déjà tranché.
///
/// Pur : aucun accès à l'environnement, testable sur toute plateforme.
#[cfg(any(target_os = "linux", test))]
fn couper_dmabuf(
    deja_pose: bool,
    nvidia: bool,
    wayland_display: bool,
    gdk_backend: Option<&str>,
) -> bool {
    // GTK essaie les moteurs de GDK_BACKEND dans l'ordre ; sans la variable, il
    // prend Wayland dès qu'un compositeur répond.
    let premier = gdk_backend.and_then(|v| v.split(',').next()).map(str::trim);
    let par_x11 = match premier {
        Some("x11") => true,
        Some("wayland") => false,
        _ => !wayland_display,
    };
    !deja_pose && nvidia && par_x11
}

/// Le pilotage `WebDriver` est-il demandé, et ce binaire en tient-il compte ?
/// `lue` : sous Linux, la suite bout en bout pilote le binaire publié par
/// `WebKitWebDriver`, qui passe par cette variable ; sous Windows, seul un
/// binaire construit avec la fonctionnalité `webdriver` l'écoute.
///
/// Pur : aucun accès à l'environnement, testable sur toute plateforme.
#[cfg(any(target_os = "linux", target_os = "windows", test))]
fn automatisation_lue(valeur: Option<&std::ffi::OsStr>, lue: bool) -> bool {
    lue && valeur.is_some_and(|v| v == "true")
}

/// Faut-il retirer `WEBKIT_INSPECTOR_SERVER` de l'environnement ? Oui dès
/// qu'une valeur est héritée, sauf sous pilotage `WebDriver`, où cette variable
/// est le canal par lequel `WebKitWebDriver` commande l'application.
///
/// Pur : aucun accès à l'environnement, testable sur toute plateforme.
#[cfg(any(target_os = "linux", test))]
fn retirer_inspecteur_webkit(herite: bool, automatisation: bool) -> bool {
    herite && !automatisation
}

/// Faut-il retirer `WEBKIT_INSPECTOR_HTTP_SERVER` de l'environnement ? Oui dès
/// qu'une valeur est héritée, SANS exception de pilotage : contrairement à
/// `WEBKIT_INSPECTOR_SERVER`, `WebKitWebDriver` ne pose jamais cette variante
/// HTTP (littéral absent de son binaire), donc la garder sous pilotage
/// n'ouvrirait le serveur d'inspection HTTP que pour rien. Aucun drapeau
/// `automatisation` ici, à dessein.
///
/// Pur : aucun accès à l'environnement, testable sur toute plateforme.
#[cfg(any(target_os = "linux", test))]
fn retirer_inspecteur_http_webkit(herite: bool) -> bool {
    herite
}

/// Ce qu'il faut faire de `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`.
#[cfg(any(target_os = "windows", test))]
#[derive(Debug, PartialEq, Eq)]
enum ActionWebview2 {
    /// Poser exactement cette valeur (la nôtre).
    Poser(&'static str),
    /// Retirer la variable de l'environnement (valeur héritée non fiable).
    Retirer,
    /// Ne rien faire (aucune valeur héritée, hors session distante).
    NePasToucher,
}

/// Décide l'action à mener sur `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`, selon
/// qu'une valeur est déjà présente dans l'environnement (`herite`), qu'on soit
/// en session distante, et qu'on soit piloté par `WebDriver` (`automatisation`).
///
/// avash ne défère jamais la valeur héritée : filtrer une ligne de commande
/// Chromium par liste noire est illusoire. En session distante on impose la
/// nôtre (`--disable-gpu-compositing`), sinon on retire toute valeur héritée.
///
/// Sous pilotage `WebDriver`, la variable est le canal de commande du pilote
/// (Edge `WebDriver` la pose lui-même) : on n'y touche pas, session distante
/// ou non.
///
/// Pur : aucun accès à l'environnement, testable sur toute plateforme.
#[cfg(any(target_os = "windows", test))]
fn action_webview2(herite: bool, distante: bool, automatisation: bool) -> ActionWebview2 {
    if automatisation {
        ActionWebview2::NePasToucher
    } else if distante {
        ActionWebview2::Poser("--disable-gpu-compositing")
    } else if herite {
        ActionWebview2::Retirer
    } else {
        ActionWebview2::NePasToucher
    }
}

#[cfg(test)]
mod tests {
    use super::{
        action_webview2, automatisation_lue, couper_dmabuf, retirer_inspecteur_http_webkit,
        retirer_inspecteur_webkit, wayland_du_systeme, ActionWebview2,
    };
    use std::path::Path;

    /// Un binaire publié Windows (sans
    /// la fonctionnalité `webdriver`) ignore `TAURI_WEBVIEW_AUTOMATION` : une
    /// variable de test restée dans un lanceur n'y lève pas le retrait de
    /// `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`.
    #[test]
    fn la_variable_de_pilotage_n_est_lue_que_la_ou_elle_sert() {
        let vrai = Some(std::ffi::OsStr::new("true"));
        assert!(automatisation_lue(vrai, true));
        assert!(!automatisation_lue(vrai, false), "lue sans y être autorisé");
        assert!(!automatisation_lue(Some(std::ffi::OsStr::new("1")), true));
        assert!(!automatisation_lue(None, true));
        // Le binaire publié Windows ne la lit pas.
        let lue_windows_publie = cfg!(feature = "webdriver");
        if !cfg!(feature = "webdriver") {
            assert!(!automatisation_lue(vrai, lue_windows_publie));
            assert_eq!(
                action_webview2(true, false, automatisation_lue(vrai, lue_windows_publie)),
                ActionWebview2::Retirer
            );
        }
    }

    #[test]
    fn l_appimage_precharge_la_bibliotheque_wayland_du_systeme() {
        // Sans cela, l'AppImage ne s'ouvre pas (EGL_BAD_PARAMETER) : la
        // bibliothèque embarquée masque celle du système.
        let arch = |p: &Path| p == Path::new("/usr/lib/libwayland-client.so.0");
        assert_eq!(
            wayland_du_systeme(Path::new("/tmp/.mount_AvashX"), "", arch),
            Some("/usr/lib/libwayland-client.so.0")
        );
        let debian = |p: &Path| p == Path::new("/usr/lib/x86_64-linux-gnu/libwayland-client.so.0");
        assert_eq!(
            wayland_du_systeme(Path::new("/tmp/.mount_AvashX"), "/opt/autre.so", debian),
            Some("/usr/lib/x86_64-linux-gnu/libwayland-client.so.0")
        );
    }

    #[test]
    fn rien_a_precharger_sans_bibliotheque_du_systeme_ou_si_c_est_deja_fait() {
        let aucune = |_: &Path| false;
        assert_eq!(wayland_du_systeme(Path::new("/tmp/app"), "", aucune), None);
        // Déjà préchargée (par l'utilisateur ou une relance) : pas de seconde
        // relance.
        let toutes = |_: &Path| true;
        assert_eq!(
            wayland_du_systeme(
                Path::new("/tmp/app"),
                "/usr/lib/libwayland-client.so.0",
                toutes
            ),
            None
        );
        // Une AppImage extraite sous /usr/lib ne se précharge pas elle-même.
        assert_eq!(
            wayland_du_systeme(Path::new("/usr/lib"), "", |p| p
                == Path::new("/usr/lib/libwayland-client.so.0")),
            None
        );
    }

    #[test]
    fn le_rendu_dmabuf_est_coupe_pour_nvidia_sur_x11_seulement() {
        // Fenêtre grise, « Failed to create GBM buffer », sous XWayland avec
        // le pilote NVIDIA.
        assert!(couper_dmabuf(false, true, true, Some("x11")));
        assert!(couper_dmabuf(false, true, false, None), "session X11 pure");
        assert!(couper_dmabuf(false, true, true, Some("x11,wayland")));
        // Wayland natif : tout s'affiche, on n'y touche pas.
        assert!(!couper_dmabuf(false, true, true, None));
        assert!(!couper_dmabuf(false, true, true, Some("wayland,x11")));
        // Autre pilote, ou choix déjà fait par l'utilisateur.
        assert!(!couper_dmabuf(false, false, false, Some("x11")));
        assert!(!couper_dmabuf(true, true, false, Some("x11")));
    }

    #[test]
    fn l_inspecteur_webkit_herite_est_retire_hors_pilotage() {
        assert!(retirer_inspecteur_webkit(true, false));
        assert!(!retirer_inspecteur_webkit(false, false));
    }

    #[test]
    fn l_inspecteur_webkit_est_garde_sous_webdriver() {
        // Sans cela, la variable posée par WebKitWebDriver serait retirée
        // avant WebKit, et la suite bout en bout ne démarrerait pas.
        assert!(!retirer_inspecteur_webkit(true, true));
        assert!(!retirer_inspecteur_webkit(false, true));
    }

    #[test]
    fn l_inspecteur_http_herite_est_retire_meme_sous_pilotage() {
        // WEBKIT_INSPECTOR_HTTP_SERVER ouvre le même débogueur distant (en
        // HTTP) ; WebKitWebDriver ne la pose jamais, donc pas d'exception.
        assert!(retirer_inspecteur_http_webkit(true));
        assert!(!retirer_inspecteur_http_webkit(false));
    }

    #[test]
    fn hors_session_distante_sans_heritage_ne_touche_a_rien() {
        assert_eq!(
            action_webview2(false, false, false),
            ActionWebview2::NePasToucher
        );
    }

    #[test]
    fn en_session_distante_pose_toujours_la_composition_logicielle() {
        // Peu importe une éventuelle valeur héritée : on impose la nôtre, on ne la
        // fusionne pas (une ligne de commande Chromium n'est pas filtrable sûrement).
        assert_eq!(
            action_webview2(false, true, false),
            ActionWebview2::Poser("--disable-gpu-compositing")
        );
        assert_eq!(
            action_webview2(true, true, false),
            ActionWebview2::Poser("--disable-gpu-compositing")
        );
    }

    #[test]
    fn hors_session_distante_une_valeur_heritee_est_retiree() {
        // Un --remote-debugging-port (ou --renderer-cmd-prefix, --no-sand"box)
        // hérité n'atteint jamais la webview : la variable est retirée, pas
        // nettoyée.
        assert_eq!(action_webview2(true, false, false), ActionWebview2::Retirer);
    }

    #[test]
    fn sous_webdriver_la_variable_posee_par_le_pilote_est_gardee() {
        // Edge WebDriver pose son port de débogage dans cette variable ; la
        // retirer donne « DevToolsActivePort file doesn't exist ».
        assert_eq!(
            action_webview2(true, false, true),
            ActionWebview2::NePasToucher
        );
        assert_eq!(
            action_webview2(false, false, true),
            ActionWebview2::NePasToucher
        );
        // Même à travers RDP : le pilote a besoin de son port, pas de notre
        // composition logicielle.
        assert_eq!(
            action_webview2(true, true, true),
            ActionWebview2::NePasToucher
        );
    }
}
