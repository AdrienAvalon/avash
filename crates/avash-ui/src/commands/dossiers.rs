//! Dossiers de rangement de l'arbre unifié SSH + RDP.

/// Liste des dossiers connus (registre ; les dossiers dérivés des hôtes sont
/// ajoutés côté front).
#[tauri::command(async)]
pub fn folders_list() -> Result<Vec<String>, String> {
    avash::folders::list().map_err(|e| format!("{e:#}"))
}

/// Crée un dossier (et ses ancêtres).
#[tauri::command(async)]
pub fn folder_create(path: String) -> Result<Vec<String>, String> {
    avash::folders::create(&path).map_err(|e| format!("{e:#}"))
}

/// Renomme un dossier et remappe ses hôtes (et sous-dossiers) : tout passe, ou
/// rien.
#[tauri::command(async)]
pub fn folder_rename(from: String, to: String) -> Result<Vec<String>, String> {
    let (ssh, rdp, registre) = (
        avash::ssh_config_path(),
        avash::rdphost::hosts_path(),
        avash::folders::folders_path(),
    );
    avash::annulation::avec_copie(&[ssh.clone(), rdp.clone(), registre.clone()], || {
        avash::folders::rename_core(&ssh, &rdp, &registre, &from, &to)
    })
    .map(|(restants, _)| restants)
    .map_err(|e| format!("{e:#}"))
}

#[cfg(test)]
mod tests_renommage {
    /// Un registre illisible fait échouer le renommage après l'écriture de la
    /// configuration SSH : elle reprend son contenu, et la protection du
    /// dossier reste posée sur le bon nom.
    #[test]
    fn un_renommage_qui_echoue_ne_laisse_rien_a_moitie() {
        let avant = "Host web\n    HostName 192.0.2.1\n    #Folder: Agence\n";
        let _g = crate::commands::tests::with_ssh_config(avant);
        let ssh = avash::ssh_config_path();
        let registre = avash::folders::folders_path();
        std::fs::create_dir_all(registre.parent().unwrap()).unwrap();
        std::fs::write(&registre, "{ pas une liste").unwrap();
        super::folder_rename("Agence".into(), "Agence-Nord".into()).unwrap_err();
        assert_eq!(std::fs::read_to_string(&ssh).unwrap(), avant);
    }
}

/// État des verrous clavier du poste : bit 1 = numérique, 2 = majuscules,
/// 4 = défilement. `None` quand le système ne sait pas le dire.
///
/// Le navigateur ne révèle ces verrous que sur un événement clavier. Or une
/// session RDP s'ouvre le plus souvent à la souris : sans interrogation du
/// système, le bureau distant démarrerait avec ses propres verrous, et le pavé
/// numérique paraîtrait éteint alors qu'il est allumé côté utilisateur.
///
/// **Reste synchrone**, seule exception à la règle « hors du fil principal » :
/// sous Windows,
/// `GetKeyState` rend l'état des bascules du fil APPELANT ; une commande
/// synchrone s'exécute sur le fil de la webview, celui qui reçoit le clavier.
/// Déplacée sur un fil tokio, elle pourrait rendre un état périmé. Sous Linux
/// elle lit quelques fichiers de `/sys`, en mémoire. Un test refuse de
/// compiler si elle devient `async` (`keyboard_locks_reste_une_commande_synchrone`).
#[tauri::command]
#[must_use]
pub fn keyboard_locks() -> Option<u8> {
    lock_bits()
}

#[cfg(target_os = "linux")]
fn lock_bits() -> Option<u8> {
    lock_bits_from_leds(std::path::Path::new("/sys/class/leds"))
}

/// Lit l'état des verrous dans une arborescence de diodes à la façon du noyau.
///
/// Tous les claviers n'exposent pas de diode (claviers virtuels, machines sans
/// témoin lumineux) : sans aucune diode reconnue on rend `None`, pour ne pas
/// imposer un état inventé au bureau distant.
#[cfg(target_os = "linux")]
fn lock_bits_from_leds(racine: &std::path::Path) -> Option<u8> {
    let mut bits = 0u8;
    let mut connu = false;
    for e in std::fs::read_dir(racine).ok()?.flatten() {
        let nom = e.file_name().to_string_lossy().to_lowercase();
        let bit = if nom.ends_with("::numlock") {
            1
        } else if nom.ends_with("::capslock") {
            2
        } else if nom.ends_with("::scrolllock") {
            4
        } else {
            continue;
        };
        if let Ok(v) = std::fs::read_to_string(e.path().join("brightness")) {
            connu = true;
            if v.trim() != "0" {
                bits |= bit;
            }
        }
    }
    connu.then_some(bits)
}

// Même signature que les autres plateformes, où l'état peut être inconnu.
#[cfg(windows)]
#[allow(clippy::unnecessary_wraps)]
fn lock_bits() -> Option<u8> {
    // Bit de poids faible de GetKeyState : état de bascule de la touche.
    // `#[link]` explicite : ne pas dépendre d'un autre crate du graphe qui
    // lierait déjà user32, sinon la panne surgirait à l'édition de liens.
    //
    // SAFETY: GetKeyState n'a ni pointeur ni précondition ; un code virtuel
    // inconnu rend 0. Déclarée `safe fn`, l'appel n'a pas besoin de bloc.
    // L'état des bascules est celui du fil appelant : `keyboard_locks` doit
    // rester synchrone.
    #[link(name = "user32")]
    unsafe extern "system" {
        safe fn GetKeyState(virtual_key: i32) -> i16;
    }
    const VK_CAPITAL: i32 = 0x14;
    const VK_NUMLOCK: i32 = 0x90;
    const VK_SCROLL: i32 = 0x91;
    let actif = |vk: i32| GetKeyState(vk) & 1 != 0;
    Some(
        u8::from(actif(VK_NUMLOCK))
            | (u8::from(actif(VK_CAPITAL)) << 1)
            | (u8::from(actif(VK_SCROLL)) << 2),
    )
}

#[cfg(not(any(target_os = "linux", windows)))]
fn lock_bits() -> Option<u8> {
    None // macOS : pas d'interface simple, on s'en remet aux événements clavier.
}

/// La commande reste synchrone (voir `keyboard_locks`) : si elle devenait
/// `async`, son type ne serait plus `fn() -> Option<u8>` et ce test ne
/// compilerait plus.
#[cfg(test)]
mod tests_synchrone {
    #[test]
    fn keyboard_locks_reste_une_commande_synchrone() {
        let synchrone: fn() -> Option<u8> = super::keyboard_locks;
        let _ = synchrone();
    }
}

// `cfg(test)` seul d'abord, la plateforme ensuite : clippy ne reconnaît pas
// `cfg(all(test, …))` comme un module de test (`allow-unwrap-in-tests`).
#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests_verrous {
    use super::lock_bits_from_leds;
    use std::path::{Path, PathBuf};

    /// Arborescence de diodes jetable, à la façon de /sys/class/leds.
    /// Le projet n'a pas de dépendance de test pour les répertoires temporaires :
    /// on suit la convention des autres tests et on nettoie à la libération.
    struct Leds(PathBuf);
    impl Leds {
        fn new(entrees: &[(&str, &str)]) -> Self {
            let base = std::env::temp_dir().join(format!(
                "avash-leds-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&base);
            for (nom, valeur) in entrees {
                let p = base.join(nom);
                std::fs::create_dir_all(&p).unwrap();
                std::fs::write(p.join("brightness"), valeur).unwrap();
            }
            std::fs::create_dir_all(&base).unwrap();
            Self(base)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Leds {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn aucune_diode_reconnue_ne_rend_rien() {
        // Mieux vaut ne rien affirmer que d'éteindre le pavé numérique du distant.
        let d = Leds::new(&[("input0::compose", "1")]);
        assert_eq!(lock_bits_from_leds(d.path()), None);
    }

    #[test]
    fn repertoire_absent_ne_rend_rien() {
        assert_eq!(lock_bits_from_leds(Path::new("/n/existe/pas")), None);
    }

    #[test]
    fn diodes_eteintes_donnent_zero() {
        let d = Leds::new(&[("input3::numlock", "0"), ("input3::capslock", "0")]);
        assert_eq!(lock_bits_from_leds(d.path()), Some(0));
    }

    #[test]
    fn chaque_verrou_a_son_bit() {
        assert_eq!(
            lock_bits_from_leds(Leds::new(&[("a::numlock", "1")]).path()),
            Some(1)
        );
        assert_eq!(
            lock_bits_from_leds(Leds::new(&[("a::capslock", "1")]).path()),
            Some(2)
        );
        assert_eq!(
            lock_bits_from_leds(Leds::new(&[("a::scrolllock", "1")]).path()),
            Some(4)
        );
    }

    #[test]
    fn les_verrous_se_combinent_et_plusieurs_claviers_s_agregent() {
        // Deux claviers branchés : l'état allumé de l'un suffit.
        let d = Leds::new(&[
            ("input3::numlock", "0"),
            ("input9::numlock", "1"),
            ("input9::scrolllock", "1"),
        ]);
        assert_eq!(lock_bits_from_leds(d.path()), Some(1 | 4));
    }
}
