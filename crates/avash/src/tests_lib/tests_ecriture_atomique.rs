use super::ecrire_atomiquement;
// Seul le test du lien symbolique préposé (Unix) s'en sert : importées sans
// condition, elles seraient inutilisées sous Windows.
#[cfg(unix)]
use super::{ecrire_atomiquement_tire, nom_temporaire};
use crate::testutil::temp_home;

/// Le contenu doit être intégralement lisible, et le fichier ne doit jamais
/// avoir été lisible par un autre compte (le temporaire naît en 0600, pas
/// avec l'umask).
#[test]
fn le_fichier_ecrit_est_complet_et_prive() {
    let home = temp_home();
    let cible = home.dir().join("secrets.yaml");
    ecrire_atomiquement(&cible, b"contenu complet\n").unwrap();
    assert_eq!(
        std::fs::read_to_string(&cible).unwrap(),
        "contenu complet\n"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&cible).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "lisible par d'autres comptes : {mode:o}");
    }
}

/// Réécrire remplace le contenu sans laisser d'intermédiaire : aucun
/// résidu `.tmp` ne doit subsister dans le répertoire.
#[test]
fn la_reecriture_ne_laisse_aucun_residu() {
    let home = temp_home();
    let cible = home.dir().join("liste.yaml");
    ecrire_atomiquement(&cible, b"premier").unwrap();
    ecrire_atomiquement(&cible, b"second").unwrap();
    assert_eq!(std::fs::read_to_string(&cible).unwrap(), "second");
    let restants: Vec<_> = std::fs::read_dir(home.dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        restants,
        vec!["liste.yaml".to_owned()],
        "résidu : {restants:?}"
    );
}

/// Le répertoire manquant est créé, et en 0700, pas avec l'umask.
#[test]
fn le_repertoire_absent_est_cree_et_prive() {
    let home = temp_home();
    let cible = home.dir().join("neuf/sous/fichier.yaml");
    ecrire_atomiquement(&cible, b"x").unwrap();
    assert!(cible.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(cible.parent().unwrap())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "répertoire ouvert : {mode:o}");
    }
}

/// Un répertoire qui existait déjà garde ses droits : le resserrer à 0700
/// passerait /tmp en 0700 pour une suite lancée en root, ou fermerait les
/// propres répertoires d'un compte ordinaire.
#[test]
#[cfg(unix)]
fn un_repertoire_existant_garde_ses_droits() {
    use std::os::unix::fs::PermissionsExt;
    let home = temp_home();
    let partage = home.dir().join("partage");
    std::fs::create_dir(&partage).unwrap();
    std::fs::set_permissions(&partage, std::fs::Permissions::from_mode(0o755)).unwrap();
    ecrire_atomiquement(&partage.join("export.yaml"), b"x").unwrap();
    let mode = std::fs::metadata(&partage).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o755, "répertoire existant resserré : {mode:o}");
}

/// Les répertoires d'Avash, eux, sont resserrés même s'ils existaient
/// déjà : `~/.config/avash` et `~/.ssh` créés avec l'umask peuvent être
/// lisibles par tous.
#[test]
#[cfg(unix)]
fn les_repertoires_d_avash_sont_resserres_meme_existants() {
    use std::os::unix::fs::PermissionsExt;
    let home = temp_home();
    let ouverts = std::fs::Permissions::from_mode(0o755);
    let config = crate::repertoire_configuration().unwrap().join("avash");
    let ssh = home.dir().join(".ssh");
    for (dir, fichier) in [(&config, "folders.yaml"), (&ssh, "config")] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::set_permissions(dir, ouverts.clone()).unwrap();
        ecrire_atomiquement(&dir.join(fichier), b"x").unwrap();
        let mode = std::fs::metadata(dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "{} non resserré : {mode:o}", dir.display());
    }
}

/// Un parent qui est un fichier fait échouer `create_dir_all` : on remonte
/// une erreur avant même de créer un temporaire.
///
/// L'absence de temporaire après un échec d'écriture est gardée par
/// `un_renommage_impossible_ne_laisse_pas_de_temporaire`.
#[test]
fn un_parent_qui_est_un_fichier_remonte_une_erreur() {
    let home = temp_home();
    let obstacle = home.dir().join("obstacle");
    std::fs::write(&obstacle, b"je suis un fichier").unwrap();
    // « obstacle » est un fichier : on ne peut pas en faire un répertoire.
    let cible = obstacle.join("dedans.yaml");
    assert!(ecrire_atomiquement(&cible, b"x").is_err());
}

/// Le renommage sur un répertoire existant échoue APRÈS création du
/// temporaire : c'est la seule branche où `remove_file` (le nettoyage sur
/// échec de renommage) compte, et le test précédent ne l'atteignait pas.
///
/// Sans ce nettoyage, un `<nom>.tmp-…` orphelin (fichier 0600) resterait dans
/// `~/.ssh` ou `~/.config/avash`. On vérifie d'abord qu'on est bien tombé dans
/// la branche de renommage, sans quoi un échec plus précoce rendrait ce test
/// vert pour la mauvaise raison.
#[test]
fn un_renommage_impossible_ne_laisse_pas_de_temporaire() {
    let home = temp_home();
    let dir = home.dir().join("cible-est-un-dossier");
    std::fs::create_dir(&dir).unwrap();
    // Cible = un répertoire existant : le temporaire est créé, puis
    // `rename(tmp, dir)` échoue (EISDIR), la branche à garder.
    let e = ecrire_atomiquement(&dir, b"x").unwrap_err().to_string();
    assert!(e.contains("Renommage vers"), "échec trop tôt : {e}");
    // Le temporaire s'appelle `<nom>.tmp-<suffixe>`, d'où le `contains`.
    let restants: Vec<_> = std::fs::read_dir(home.dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        restants.iter().all(|n| !n.contains(".tmp")),
        "temporaire orphelin : {restants:?}"
    );
}

/// Le temporaire a un nom imprévisible et son ouverture ne suit pas un lien
/// symbolique déjà posé à ce nom : dans un répertoire partagé, un autre compte
/// ne peut pas faire écraser un fichier de la victime. Le lien d'autrui n'est
/// ni suivi, ni écrasé, ni retiré.
#[cfg(unix)]
#[test]
fn un_lien_symbolique_prepose_au_nom_du_temporaire_n_est_ni_suivi_ni_ecrase() {
    let dir = std::env::temp_dir().join(format!("avash-lien-prepose-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cible = dir.join("diagnostic.txt");
    let temoin = dir.join("temoin");
    std::fs::write(&temoin, "intact").unwrap();
    let piege = nom_temporaire(&cible, 7);
    std::os::unix::fs::symlink(&temoin, &piege).unwrap();
    let mut tirages = [7u64, 8].into_iter();
    ecrire_atomiquement_tire(&cible, b"contenu", &mut || tirages.next().unwrap()).unwrap();
    assert_eq!(
        std::fs::read_to_string(&temoin).unwrap(),
        "intact",
        "témoin écrasé"
    );
    assert_eq!(std::fs::read_to_string(&cible).unwrap(), "contenu");
    assert!(
        std::fs::symlink_metadata(&piege)
            .unwrap()
            .file_type()
            .is_symlink(),
        "le lien d'autrui reste en place"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
/// Seul un nom déjà pris fait tirer un autre suffixe. Toute autre erreur à la
/// création du temporaire (ici un nom trop long pour le système de fichiers)
/// remonte aussitôt avec sa cause, au lieu de soixante-quatre essais voués au
/// même échec et d'un message qui parlerait de noms pris.
#[cfg(unix)]
#[test]
fn un_temporaire_impossible_a_creer_remonte_sa_cause_au_premier_essai() {
    let home = temp_home();
    // 250 octets : le nom passe, celui du temporaire (`.tmp-` et seize
    // chiffres de plus) dépasse les 255 octets d'un nom de fichier.
    let cible = home.dir().join("n".repeat(250));
    let mut tirages = 0u64;
    let e = ecrire_atomiquement_tire(&cible, b"x", &mut || {
        tirages += 1;
        tirages
    })
    .unwrap_err()
    .to_string();
    assert_eq!(tirages, 1, "nouveaux tirages après une erreur sans remède");
    assert!(e.contains(".tmp-"), "le temporaire refusé est nommé : {e}");
    assert!(!e.contains("64 essais"), "{e}");
    assert!(!cible.exists());
}

/// Un échec passager se retente, un autre se rend tout de suite, et l'insistance
/// finit.
#[test]
fn on_insiste_sur_un_fichier_tenu_et_sur_rien_d_autre() {
    let tenu = || std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    let passager = |e: &std::io::Error| e.kind() == std::io::ErrorKind::PermissionDenied;
    let mut essais = 0;
    let issue = super::insister(passager, || {
        essais += 1;
        if essais < 3 {
            Err(tenu())
        } else {
            Ok(essais)
        }
    });
    assert_eq!(issue.unwrap(), 3);
    let mut essais = 0;
    let issue = super::insister(passager, || {
        essais += 1;
        Err::<(), _>(std::io::Error::from(std::io::ErrorKind::StorageFull))
    });
    assert!(issue.is_err() && essais == 1);
    let mut essais = 0;
    let issue = super::insister(passager, || {
        essais += 1;
        Err::<(), _>(tenu())
    });
    assert!(issue.is_err() && essais == 7);
}

/// Un antivirus tient le fichier sans le partager : l'écriture attend qu'il le
/// lâche.
#[cfg(windows)]
#[test]
fn un_fichier_tenu_un_instant_s_ecrit_quand_meme() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let garde = crate::testutil::temp_home();
    let cible = garde.dir().join("snippets.yaml");
    std::fs::write(&cible, "avant").unwrap();
    let tenu = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&cible)
        .unwrap();
    let lache = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        drop(tenu);
    });
    super::ecrire_atomiquement(&cible, b"apres").unwrap();
    lache.join().unwrap();
    assert_eq!(std::fs::read_to_string(&cible).unwrap(), "apres");
}
