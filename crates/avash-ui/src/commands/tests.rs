//! Tests des commandes : magasin de sessions, cibles, UTF-8, verrous, hôtes.

use super::*;
use avash::tunnel::TunnelKind;
use std::sync::Mutex;

fn target_with(password: Option<&str>) -> Target {
    Target {
        addr: "h".into(),
        port: 22,
        user: "u".into(),
        key_path: None,
        password: password.map(|p| avash::secrets::Zeroizing::new(p.to_owned())),
        label: "h".into(),
        jumps: Vec::new(),
        regles: avash::ssh::ReglesSsh::default(),
        seule: false,
    }
}

#[test]
fn override_password_garde_le_mot_de_passe_du_trousseau_sans_saisie() {
    let mut t = target_with(Some("du-trousseau"));
    t.override_password(None);
    assert_eq!(
        t.password.as_deref().map(String::as_str),
        Some("du-trousseau")
    );
    t.override_password(Some(String::new()));
    assert_eq!(
        t.password.as_deref().map(String::as_str),
        Some("du-trousseau"),
        "saisie vide = pas de saisie"
    );
}

#[test]
fn override_password_prefere_la_saisie_quand_il_y_en_a_une() {
    let mut t = target_with(Some("ancien"));
    t.override_password(Some("nouveau".into()));
    assert_eq!(t.password.as_deref().map(String::as_str), Some("nouveau"));
    let mut t = target_with(None);
    t.override_password(Some("saisi".into()));
    assert_eq!(t.password.as_deref().map(String::as_str), Some("saisi"));
}

#[test]
fn effective_user_retombe_sur_l_utilisateur_courant() {
    // Clé du trousseau cohérente entre save et load : un hôte sans `User`
    // doit résoudre le même utilisateur des deux côtés, sinon « mémoriser »
    // casse pour ces hôtes.
    assert_eq!(effective_user(Some("deploy".into())), "deploy");
    assert_eq!(effective_user(Some("  deploy ".into())), "deploy");
    assert_eq!(effective_user(None), avash::ssh::current_username());
    assert_eq!(
        effective_user(Some(String::new())),
        avash::ssh::current_username()
    );
}

#[test]
fn remote_join_gere_racine_point_et_slash_final() {
    assert_eq!(remote_join("/srv", "a.txt"), "/srv/a.txt");
    assert_eq!(remote_join("/srv/", "a.txt"), "/srv/a.txt");
    assert_eq!(remote_join("/", "a.txt"), "/a.txt");
    assert_eq!(
        remote_join(".", "a.txt"),
        "a.txt",
        "cwd du login : chemin relatif"
    );
    assert_eq!(remote_join("", "a.txt"), "a.txt");
}

#[test]
fn parse_kind_reconnait_les_trois_types_et_refuse_le_reste() {
    assert_eq!(parse_kind("local").unwrap(), TunnelKind::Local);
    assert_eq!(parse_kind("remote").unwrap(), TunnelKind::Remote);
    assert_eq!(parse_kind("dynamic").unwrap(), TunnelKind::Dynamic);
    assert!(parse_kind("socks").is_err());
}

/// HOME est global au processus : deux tests qui le modifient en parallèle
/// se marchent dessus. Ce verrou les sérialise (les autres tests restent
/// parallèles).
static HOME_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Isole HOME pour ne pas dépendre du ~/.ssh/config de la machine.
/// Le HOME précédent est restauré à la destruction du garde.
pub(crate) fn with_ssh_config(contents: &str) -> HomeGuard {
    let lock = HOME_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = std::env::temp_dir().join(format!(
        "avash-ui-test-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let ssh = dir.join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    std::fs::write(ssh.join("config"), contents).unwrap();
    // `HOME` ne suffit pas : sous Windows, `dirs::home_dir()` l'ignore et
    // consulte le profil du système. `AVASH_HOME` est la dérogation que `repertoire_personnel()` honore sur
    // toutes les plateformes ; on pose les deux, comme `testutil::temp_home`
    // dans le cœur.
    let previous = std::env::var("HOME").ok();
    let previous_avash = std::env::var("AVASH_HOME").ok();
    // Isole aussi le trousseau : `Target::from_alias` appelle `secrets::load`
    // et le diagnostic `secrets::sonder`, qui sans cette dérogation liraient
    // le Secret Service du système. Voir `avash::secrets::en_memoire`.
    let previous_trousseau = std::env::var("AVASH_TROUSSEAU").ok();
    poser_variable("HOME", Some(dir.as_os_str()));
    poser_variable("AVASH_HOME", Some(dir.as_os_str()));
    poser_variable("AVASH_TROUSSEAU", Some("memoire".as_ref()));
    HomeGuard {
        previous,
        previous_avash,
        previous_trousseau,
        dir,
        _lock: lock,
    }
}

pub(crate) struct HomeGuard {
    previous: Option<String>,
    previous_avash: Option<String>,
    previous_trousseau: Option<String>,
    pub(crate) dir: std::path::PathBuf,
    _lock: std::sync::MutexGuard<'static, ()>,
}

/// Pose (`Some`) ou retire (`None`) une variable d'environnement du
/// processus de test. Un seul bloc `unsafe` pour les deux gardes de ce
/// fichier.
pub(crate) fn poser_variable(nom: &str, valeur: Option<&std::ffi::OsStr>) {
    match valeur {
        // SAFETY: appelé sous HOME_LOCK (tenu par `HomeGuard`), qui sérialise
        // tous les tests de ce binaire qui écrivent l'environnement ; les
        // autres fils ne le lisent que par std::env (verrou interne de la
        // std), et aucun code C de ce binaire de test n'y lit (moteur factice
        // pur Rust, trousseau simulé).
        Some(v) => unsafe { std::env::set_var(nom, v) },
        // SAFETY: même garantie que le bras précédent : sous HOME_LOCK,
        // lecteurs Rust seulement.
        None => unsafe { std::env::remove_var(nom) },
    }
}

impl Drop for HomeGuard {
    fn drop(&mut self) {
        poser_variable("HOME", self.previous.as_deref().map(std::ffi::OsStr::new));
        poser_variable(
            "AVASH_HOME",
            self.previous_avash.as_deref().map(std::ffi::OsStr::new),
        );
        poser_variable(
            "AVASH_TROUSSEAU",
            self.previous_trousseau.as_deref().map(std::ffi::OsStr::new),
        );
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Comme `with_ssh_config`, mais le trousseau simulé est EN PANNE : tout accès
/// rend une erreur.
pub(crate) fn with_trousseau_en_panne(contents: &str) -> HomeGuard {
    let g = with_ssh_config(contents);
    poser_variable("AVASH_TROUSSEAU", Some("panne".as_ref()));
    g
}

/// Les charges d'un événement émis par l'application factice, dans l'ordre.
pub(crate) fn ecouter(
    app: &tauri::App<tauri::test::MockRuntime>,
    evenement: &str,
) -> std::sync::Arc<Mutex<Vec<serde_json::Value>>> {
    use tauri::Listener as _;
    let recus = std::sync::Arc::new(Mutex::new(Vec::new()));
    let r = recus.clone();
    app.listen_any(evenement, move |e| {
        r.lock()
            .unwrap()
            .push(serde_json::from_str(e.payload()).unwrap());
    });
    recus
}

// ---------- local_target ----------

/// `local_target` sans session : un nom est pris s'il existe. La réservation
/// tombe aussitôt.
fn cible_locale(remote: &str) -> Result<String, String> {
    local_target(remote, etat_par_existence).map(|c| c.chemin().to_string_lossy().into_owned())
}

/// Tant qu'un téléchargement tient sa cible, un second de même nom reçoit
/// `nom (2)`, même si rien n'existe encore sur le disque ; la cible se libère
/// à la fin du premier.
#[test]
fn local_target_ne_rend_pas_une_cible_deja_reservee() {
    let _g = with_ssh_config("");
    let premiere = local_target("/srv/un/syslog", etat_par_existence).unwrap();
    let seconde = local_target("/srv/deux/syslog", etat_par_existence).unwrap();
    assert!(
        premiere.chemin().ends_with("syslog"),
        "{}",
        premiere.chemin().display()
    );
    assert!(
        seconde.chemin().ends_with("syslog (2)"),
        "{}",
        seconde.chemin().display()
    );
    let chemin = premiere.chemin().to_path_buf();
    drop(premiere);
    let troisieme = local_target("/srv/trois/syslog", etat_par_existence).unwrap();
    assert_eq!(troisieme.chemin(), chemin, "la cible libérée resert");
}

/// Un dossier laissé par un téléchargement interrompu de la même source
/// (`Reprendre`) est réutilisé, au lieu de glisser à `nom (2)` ; un dossier
/// étranger (`Prise`) ne l'est pas.
#[test]
fn local_target_reprend_un_dossier_interrompu_de_la_meme_source() {
    let _g = with_ssh_config("");
    let dir = avash::sftp::default_local_dir();
    std::fs::create_dir_all(dir.join("journaux")).unwrap();
    let repris = local_target("/srv/journaux", |p| {
        if p.ends_with("journaux") {
            avash::sftp::EtatCible::Reprendre
        } else {
            etat_par_existence(p)
        }
    })
    .unwrap();
    assert_eq!(repris.chemin(), dir.join("journaux"));
    drop(repris);
    let autre = cible_locale("/srv/journaux").unwrap();
    assert!(autre.ends_with("journaux (2)"), "{autre}");
}

#[test]
fn local_target_derive_le_nom_du_fichier_distant() {
    // `with_ssh_config` pose `AVASH_HOME` sur un dossier vierge : la cible par
    // défaut n'existe pas, on garde donc le nom tel quel (déterministe, sans
    // dépendre du vrai dossier Téléchargements du poste).
    let _g = with_ssh_config("");
    let got = cible_locale("/srv/data/rapport.md").unwrap();
    assert!(
        got.ends_with("rapport.md"),
        "le nom distant doit etre conserve : {got}"
    );
}

/// Sous Windows, `C:x` joint au dossier de téléchargement remplacerait tout le
/// chemin : le nom est transcrit (`C%3Ax`) et reste dans le dossier.
#[cfg(windows)]
#[test]
fn local_target_transcrit_un_nom_a_prefixe_de_lecteur() {
    let _g = with_ssh_config("");
    let reference = cible_locale("/srv/rapport.md").unwrap();
    let dossier = std::path::Path::new(&reference).parent().unwrap();
    for (distant, attendu) in [
        ("/srv/C:x", "C%3Ax"),
        ("/srv/D:evil.dll", "D%3Aevil.dll"),
        ("/srv/CON", "%43ON"),
    ] {
        let got = cible_locale(distant).unwrap_or_else(|e| panic!("{distant} : {e}"));
        assert_eq!(got, dossier.join(attendu).to_string_lossy(), "{distant}");
    }
}

#[test]
fn local_target_ne_garde_que_le_dernier_segment() {
    // Un remote contenant ../ ne doit pas remonter dans l'arborescence locale.
    let _g = with_ssh_config("");
    let got = cible_locale("/srv/../../etc/passwd").unwrap();
    assert!(got.ends_with("passwd"), "{got}");
    assert!(!got.contains(".."), "traversee de chemin : {got}");
}

/// Un fichier déjà présent au chemin par défaut n'est pas écrasé :
/// `local_target` rend un chemin libre, différent, et laisse l'existant intact.
#[test]
fn local_target_ne_prend_pas_un_nom_deja_pris() {
    let _g = with_ssh_config("");
    let dir = avash::sftp::default_local_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let pris = dir.join("backup.sql");
    std::fs::write(&pris, b"ancien").unwrap();

    let got = cible_locale("/srv/backup.sql").unwrap();
    let got = std::path::Path::new(&got);
    assert_ne!(got, pris, "la cible ne doit pas viser le fichier existant");
    assert!(
        !got.exists(),
        "le nom choisi doit etre libre : {}",
        got.display()
    );
    assert!(
        got.ends_with("backup (2).sql"),
        "nom libre attendu : {}",
        got.display()
    );
    assert_eq!(
        std::fs::read(&pris).unwrap(),
        b"ancien",
        "le fichier existant a ete touche"
    );
}

/// Le nom libre se décide aussi sur un dossier : télécharger un dossier distant
/// sur un dossier local homonyme ne doit pas les fusionner (racine du transfert).
#[test]
fn local_target_evite_aussi_un_dossier_homonyme() {
    let _g = with_ssh_config("");
    let dir = avash::sftp::default_local_dir();
    std::fs::create_dir_all(dir.join("logs")).unwrap();

    let got = cible_locale("/srv/logs").unwrap();
    let got = std::path::Path::new(&got);
    assert!(
        !got.exists(),
        "le nom choisi doit etre libre : {}",
        got.display()
    );
    assert!(
        got.ends_with("logs (2)"),
        "nom libre attendu : {}",
        got.display()
    );
}

/// Le `local` de `sftp_upload` (fichier LOCAL lu puis envoyé) doit être absolu
/// et exister : un chemin relatif viserait le répertoire courant de
/// l'application, et une cible absente doit donner une erreur claire plutôt
/// qu'un échec au milieu du transfert.
#[test]
fn local_source_refuse_un_chemin_relatif_ou_absent() {
    let _g = with_ssh_config("");
    let dir = avash::sftp::default_local_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let present = dir.join("rapport.md");
    std::fs::write(&present, b"contenu").unwrap();

    assert!(
        local_source("rapport.md").is_err(),
        "un chemin relatif devrait être refusé"
    );
    assert!(
        local_source("").is_err(),
        "un chemin vide devrait être refusé"
    );
    assert!(
        local_source(&dir.join("absent.md").to_string_lossy()).is_err(),
        "un fichier absent devrait être refusé"
    );
    assert_eq!(
        local_source(&present.to_string_lossy()).unwrap(),
        present,
        "un fichier absolu et existant reste accepte tel quel"
    );
}

#[test]
fn local_target_refuse_un_chemin_sans_nom_de_fichier() {
    // Sans nom : sans refus, la destination deviendrait le dossier lui-même.
    for remote in ["/", "..", "/srv/..", "/srv/.", "", "/srv/../"] {
        assert!(
            cible_locale(remote).is_err(),
            "{remote} devrait etre refuse"
        );
    }
}

// ---------- find_host / auth_for ----------

#[test]
fn find_host_trouve_un_alias_declare() {
    let _g = with_ssh_config("Host prod\n  HostName 10.0.0.1\n  User deploy\n  Port 2222\n");
    let h = find_host("prod").expect("alias prod doit etre trouve");
    assert_eq!(h.hostname.as_deref(), Some("10.0.0.1"));
    assert_eq!(h.user.as_deref(), Some("deploy"));
    assert_eq!(h.port, Some(2222));
}

#[test]
fn find_host_signale_un_alias_inconnu() {
    let _g = with_ssh_config("Host prod\n  HostName 10.0.0.1\n");
    let err = find_host("absent").unwrap_err();
    assert!(err.contains("absent"), "message peu clair : {err}");
}

#[test]
fn target_depuis_alias_reprend_user_port_et_cle() {
    let _g = with_ssh_config(
        "Host prod\n  HostName 10.0.0.1\n  User deploy\n  Port 2222\n  IdentityFile /tmp/k\n",
    );
    let t = Target::from_alias("prod").unwrap();
    assert_eq!(t.addr, "10.0.0.1");
    assert_eq!(t.user, "deploy");
    assert_eq!(t.port, 2222);
    assert_eq!(t.key_path.as_deref(), Some(std::path::Path::new("/tmp/k")));
    assert!(t.password.is_none(), "aucun mot de passe depuis un alias");
    assert_eq!(t.label, "prod");
}

/// Un `ProxyCommand` désigne une route qu'Avash ne prend pas : la connexion
/// est refusée, jamais ouverte en direct vers `HostName`, qui serait une autre
/// route, peut-être vers une autre machine.
#[test]
fn une_cible_derriere_un_proxycommand_est_refusee() {
    let _g =
        with_ssh_config("Host interne\n  HostName 10.0.0.9\n  ProxyCommand ssh -W %h:%p bastion\n");
    let refus = Target::from_alias("interne").unwrap_err();
    assert!(refus.contains("ProxyCommand"), "refus peu clair : {refus}");
}

#[test]
fn from_alias_applique_les_defauts_de_host_etoile() {
    // `Host *` posant User + IdentityFile s'applique à `prod` (qui n'a ni l'un
    // ni l'autre), comme `ssh prod`.
    let _g = with_ssh_config(
        "Host *\n  User alice\n  IdentityFile /tmp/k\n\nHost prod\n  HostName 10.0.0.1\n",
    );
    let t = Target::from_alias("prod").unwrap();
    assert_eq!(t.addr, "10.0.0.1");
    assert_eq!(t.user, "alice");
    assert_eq!(t.key_path.as_deref(), Some(std::path::Path::new("/tmp/k")));
}

#[test]
fn from_alias_retient_la_premiere_valeur_du_fichier() {
    // `Host *` en tête pose `User root` avant le bloc littéral `Host prod`
    // (`User alice`) : OpenSSH retient la première valeur obtenue, root gagne.
    let _g =
        with_ssh_config("Host *\n  User root\n\nHost prod\n  HostName 10.0.0.1\n  User alice\n");
    assert_eq!(Target::from_alias("prod").unwrap().user, "root");
}

#[test]
fn un_rebond_par_alias_herite_du_host_etoile() {
    // Variante de `un_rebond_par_alias_reprend_la_config_du_bastion` : le bastion
    // n'a pas de `User` propre, il l'hérite de `Host *`. Le rebond doit prendre
    // cet utilisateur, pas l'utilisateur courant.
    let _g = with_ssh_config(
        "Host *\n  User global\n\nHost bastion\n  HostName 10.0.0.1\n\n\
         Host cible\n  HostName 10.0.0.2\n  ProxyJump bastion\n",
    );
    let t = Target::from_alias("cible").unwrap();
    assert_eq!(t.jumps.len(), 1);
    assert_eq!(t.jumps[0].auth.user, "global");
    assert_eq!(t.jumps[0].addr, "10.0.0.1");
}

/// Un rebond à mot de passe prend le sien au trousseau, et les règles de clé de
/// l'hôte comme du rebond suivent la connexion.
#[test]
fn un_rebond_prend_son_mot_de_passe_au_trousseau() {
    let _g = with_ssh_config(
        "Host bastion\n  HostName 10.0.0.1\n  User ada\n  HostKeyAlias porte\n\n\
         Host cible\n  HostName 10.0.0.2\n  ProxyJump bastion\n  IdentitiesOnly yes\n",
    );
    let valeur = mdp_factice();
    let conf = avash::configuration_resolue().unwrap();
    let compte = Target::identifiant(&conf, "bastion").unwrap();
    avash::secrets::save(&compte, &valeur).unwrap();
    let t = Target::from_alias("cible").unwrap();
    assert_eq!(
        t.jumps[0].auth.password.as_ref().map(|p| p.as_str()),
        Some(valeur.as_str())
    );
    assert_eq!(t.jumps[0].auth.regles.nom_de_cle.as_deref(), Some("porte"));
    assert!(t.password.is_none(), "le sien n'est pas celui de la cible");
    assert!(t.auth().regles.identites_seules);
}

#[test]
fn une_cle_en_tilde_est_resolue_dans_le_repertoire_personnel() {
    // Le tilde de `IdentityFile ~/.ssh/k` doit être développé à la résolution, dans le répertoire personnel (ici le bac
    // à sable via AVASH_HOME).
    // `with_ssh_config` prend un verrou global non réentrant : chaque garde
    // doit être relâché avant d'en reprendre un (sinon interblocage). D'où les
    // deux blocs distincts.
    {
        let g = with_ssh_config("Host prod\n  HostName 10.0.0.1\n  IdentityFile ~/.ssh/k\n");
        let attendu = g.dir.join(".ssh").join("k");
        let t = Target::from_alias("prod").unwrap();
        assert_eq!(t.key_path.as_deref(), Some(attendu.as_path()));
    }
    // Un rebond qui reprend une clé en `~/` du bastion doit aussi la développer.
    {
        let g2 = with_ssh_config(
            "Host bastion\n  HostName 10.0.0.9\n  IdentityFile ~/.ssh/b\n\
             Host cible\n  HostName 10.0.0.2\n  ProxyJump bastion\n",
        );
        let attendu2 = g2.dir.join(".ssh").join("b");
        let t2 = Target::from_alias("cible").unwrap();
        assert_eq!(t2.jumps.len(), 1);
        assert_eq!(
            t2.jumps[0].auth.key_path.as_deref(),
            Some(attendu2.as_path())
        );
    }
}

// ---------- identifiant_encore_utilise ----------

#[test]
fn deux_alias_vers_le_meme_serveur_partagent_le_secret_a_ne_pas_oublier() {
    // `Host web` et `Host web-via-bastion`
    // (même HostName/User, un `ProxyJump` en plus) partagent l'entrée du
    // trousseau `deploy@web.example.com:22`. Supprimer l'un ne doit pas oublier
    // le mot de passe tant que l'autre le réclame.
    let _g = with_ssh_config(
        "Host web\n  HostName web.example.com\n  User deploy\n\
         Host web-via-bastion\n  HostName web.example.com\n  User deploy\n  ProxyJump bastion\n",
    );
    let hotes = avash::parse_ssh_config().unwrap();
    let id = avash::secrets::account_id("deploy", "web.example.com", 22);
    assert!(
        identifiant_encore_utilise(
            &avash::configuration_resolue().unwrap(),
            &hotes,
            "web-via-bastion",
            &id
        ),
        "web réclame encore l'entrée : ne pas l'oublier"
    );
}

#[test]
fn un_seul_alias_vers_le_serveur_laisse_oublier_le_secret() {
    // Le cas inverse : plus aucun autre alias, on doit bien oublier.
    let _g = with_ssh_config("Host web\n  HostName web.example.com\n  User deploy\n");
    let hotes = avash::parse_ssh_config().unwrap();
    let id = avash::secrets::account_id("deploy", "web.example.com", 22);
    assert!(
        !identifiant_encore_utilise(&avash::configuration_resolue().unwrap(), &hotes, "web", &id),
        "aucun autre alias : l'entrée est orpheline, on l'oublie"
    );
}

#[test]
fn un_port_different_ne_partage_pas_l_entree() {
    // Deux alias vers le même hôte mais un port distinct : identifiants
    // différents, changer le port de l'un ne touche pas l'entrée de l'autre.
    let _g = with_ssh_config(
        "Host web\n  HostName web.example.com\n  User deploy\n\
         Host web-alt\n  HostName web.example.com\n  User deploy\n  Port 2222\n",
    );
    let hotes = avash::parse_ssh_config().unwrap();
    let id = avash::secrets::account_id("deploy", "web.example.com", 22);
    assert!(
        !identifiant_encore_utilise(&avash::configuration_resolue().unwrap(), &hotes, "web", &id),
        "web-alt est sur le port 2222 : il ne partage pas deploy@…:22"
    );
}

#[test]
fn un_alias_venu_d_un_include_compte_comme_utilisateur_de_l_entree() {
    // L'alias partagé peut venir d'un fichier `Include` : la résolution parcourt
    // la config aplatie, comme `parse_ssh_config`. Sinon on oublierait un secret
    // encore réclamé par un hôte déclaré ailleurs.
    let g = with_ssh_config(
        "Include config.d/*\nHost web\n  HostName web.example.com\n  User deploy\n",
    );
    let confd = g.dir.join(".ssh").join("config.d");
    std::fs::create_dir_all(&confd).unwrap();
    std::fs::write(
        confd.join("bastion.conf"),
        "Host web-via-bastion\n  HostName web.example.com\n  User deploy\n  ProxyJump bastion\n",
    )
    .unwrap();
    let hotes = avash::parse_ssh_config().unwrap();
    let id = avash::secrets::account_id("deploy", "web.example.com", 22);
    assert!(
        identifiant_encore_utilise(&avash::configuration_resolue().unwrap(), &hotes, "web", &id),
        "web-via-bastion vient d'un Include mais réclame encore l'entrée"
    );
}

#[test]
fn un_alias_sans_user_partage_l_entree_utilisateur_courant() {
    // Piège de résolution : un alias sans `User` ni `Port` retombe sur
    // l'utilisateur courant et le port 22, exactement comme `Target::from_alias`.
    // Il doit compter comme utilisateur de l'entrée `courant@hote:22`, sinon on
    // retombe sur le décalage save/relit de secrets.rs.
    let courant = avash::ssh::current_username();
    let _g = with_ssh_config(&format!(
        "Host implicite\n  HostName srv\n\
         Host explicite\n  HostName srv\n  User {courant}\n"
    ));
    let hotes = avash::parse_ssh_config().unwrap();
    let id = avash::secrets::account_id(&courant, "srv", 22);
    assert!(
        identifiant_encore_utilise(
            &avash::configuration_resolue().unwrap(),
            &hotes,
            "explicite",
            &id
        ),
        "l'alias sans User résout courant@srv:22 et partage l'entrée"
    );
}

// ---------- plan_deplacement ----------

#[test]
fn repointer_un_hote_n_ecrase_pas_le_secret_de_la_cible() {
    // Repointer `web` vers 10.0.0.2 où `db` a déjà mémorisé son mot de passe
    // ne doit pas écraser celui de `db`. Quand la cible est occupée, on ne
    // copie pas (le secret existant lui appartient), donc on n'oublie pas non
    // plus l'ancien.
    assert_eq!(plan_deplacement(false, true), (false, false));
    // Même l'ancien non partagé ne change rien tant que la cible porte un secret.
    assert_eq!(plan_deplacement(true, true), (false, false));
}

#[test]
fn modifier_un_alias_ne_perd_pas_le_secret_d_un_alias_jumeau() {
    // Un jumeau (`prod` et `prod-tunnel` vers deploy@10.0.0.1:22) partage
    // l'entrée : changer le port de l'un copie le secret vers la nouvelle cible
    // mais NE l'oublie PAS pour l'ancienne, que le jumeau réclame encore.
    assert_eq!(plan_deplacement(true, false), (true, false));
    // Aucun jumeau, cible libre : déplacement classique (copier puis oublier).
    assert_eq!(plan_deplacement(false, false), (true, true));
}

// ---------- rebonds ----------

/// Un maillon nu est un alias de `~/.ssh/config` : on reprend son adresse,
/// son port, son utilisateur et sa clé.
#[test]
fn un_rebond_par_alias_reprend_la_config_du_bastion() {
    let _g = with_ssh_config(
        "Host bastion\n  HostName 10.0.0.1\n  User rebond\n  Port 2222\n  IdentityFile /k/bastion\n\n\
         Host cible\n  HostName 10.0.0.2\n  ProxyJump bastion\n",
    );
    let t = Target::from_alias("cible").unwrap();
    assert_eq!(t.jumps.len(), 1);
    let h = &t.jumps[0];
    assert_eq!(h.addr, "10.0.0.1");
    assert_eq!(h.port, 2222);
    assert_eq!(h.auth.user, "rebond");
    assert_eq!(
        h.auth.key_path.as_deref(),
        Some(std::path::Path::new("/k/bastion"))
    );
    assert!(
        h.auth.password.is_none(),
        "un rebond n'a pas de mot de passe"
    );
}

/// `user@hote:port` vers un hôte qui n'est pas un alias : la saisie fait foi,
/// et faute de clé propre le rebond réutilise celle de la cible.
#[test]
fn un_rebond_explicite_reutilise_la_cle_de_la_cible() {
    let _g = with_ssh_config(
        "Host cible\n  HostName 10.0.0.2\n  IdentityFile /k/cible\n  ProxyJump deploy@203.0.113.4:2200\n",
    );
    let t = Target::from_alias("cible").unwrap();
    assert_eq!(t.jumps.len(), 1);
    let h = &t.jumps[0];
    assert_eq!(
        (h.addr.as_str(), h.port, h.auth.user.as_str()),
        ("203.0.113.4", 2200, "deploy")
    );
    assert_eq!(
        h.auth.key_path.as_deref(),
        Some(std::path::Path::new("/k/cible"))
    );
}

/// Un maillon qui porte un port ou un utilisateur explicite se cherche aussi
/// dans la configuration : OpenSSH en fait `ssh -l <user> -p <port> <alias>`,
/// l'alias se résout, et le port comme l'utilisateur explicites priment sur
/// ceux du bloc.
#[test]
fn un_rebond_alias_avec_port_ou_utilisateur_se_resout_comme_ssh_j() {
    let _g = with_ssh_config(
        "Host bastion\n  HostName 10.0.0.1\n  User admin\n  Port 2222\n  IdentityFile /k/bastion\n\n\
         Host par-port\n  HostName 10.0.0.2\n  ProxyJump bastion:2200\n\n\
         Host par-user\n  HostName 10.0.0.3\n  ProxyJump moi@bastion\n\n\
         Host les-deux\n  HostName 10.0.0.4\n  ProxyJump moi@bastion:2200\n",
    );
    let maillon = |alias: &str| {
        let t = Target::from_alias(alias).unwrap();
        assert_eq!(t.jumps.len(), 1, "{alias}");
        let h = t.jumps[0].clone();
        (
            h.addr,
            h.port,
            h.auth.user,
            h.auth.key_path.map(|k| k.display().to_string()),
        )
    };
    let cle = Some("/k/bastion".to_owned());
    assert_eq!(
        maillon("par-port"),
        ("10.0.0.1".into(), 2200, "admin".into(), cle.clone())
    );
    assert_eq!(
        maillon("par-user"),
        ("10.0.0.1".into(), 2222, "moi".into(), cle.clone())
    );
    assert_eq!(
        maillon("les-deux"),
        ("10.0.0.1".into(), 2200, "moi".into(), cle)
    );
}

/// Un maillon dont le bloc porte lui-même un `ProxyJump` ou une `ProxyCommand`
/// passe, chez OpenSSH, par ce mandataire. Le joindre en direct serait une
/// autre route : Avash refuse, en le disant. `ProxyJump none` n'est pas un
/// mandataire.
#[test]
fn un_rebond_qui_a_son_propre_mandataire_est_refuse() {
    let _g = with_ssh_config(
        "Host bastion\n  HostName 10.0.0.1\n  ProxyJump autre\n\n\
         Host passerelle\n  HostName 10.0.0.5\n  ProxyCommand nc -X 5 -x mandataire:1080 %h %p\n\n\
         Host direct\n  HostName 10.0.0.6\n  ProxyJump none\n\n\
         Host c1\n  HostName 10.0.0.2\n  ProxyJump admin@bastion:2200\n\n\
         Host c2\n  HostName 10.0.0.3\n  ProxyJump passerelle\n\n\
         Host c3\n  HostName 10.0.0.4\n  ProxyJump direct\n",
    );
    let Err(e) = Target::from_alias("c1") else {
        panic!("c1 : rebond à mandataire accepté")
    };
    assert!(e.contains("bastion") && e.contains("ProxyJump"), "{e}");
    let Err(e) = Target::from_alias("c2") else {
        panic!("c2 : rebond à mandataire accepté")
    };
    assert!(
        e.contains("passerelle") && e.contains("ProxyCommand"),
        "{e}"
    );
    assert_eq!(Target::from_alias("c3").unwrap().jumps[0].addr, "10.0.0.6");
}

/// Un maillon qui n'est pas un alias littéral prend quand même les blocs à
/// motif qui le visent, comme `ssh -G db.test` sous `Host *.test`.
#[test]
fn un_rebond_non_declare_prend_les_blocs_a_motif() {
    let _g = with_ssh_config(
        "Host *.test\n  User motif\n  Port 2200\n  IdentityFile /k/motif\n\n\
         Host cible\n  HostName 10.0.0.2\n  ProxyJump db.test\n",
    );
    let t = Target::from_alias("cible").unwrap();
    let h = &t.jumps[0];
    assert_eq!(
        (h.addr.as_str(), h.port, h.auth.user.as_str()),
        ("db.test", 2200, "motif")
    );
    assert_eq!(
        h.auth.key_path.as_deref(),
        Some(std::path::Path::new("/k/motif"))
    );
}

/// Une chaîne `a,b` donne deux rebonds dans l'ordre ; `none` et l'absence
/// de directive n'en donnent aucun.
#[test]
fn une_chaine_de_rebonds_garde_l_ordre_et_none_n_en_donne_aucun() {
    let _g = with_ssh_config(
        "Host a\n  HostName 10.0.0.10\n\nHost b\n  HostName 10.0.0.11\n\n\
         Host cible\n  HostName 10.0.0.2\n  ProxyJump a, b\n\nHost direct\n  HostName 10.0.0.3\n  ProxyJump none\n",
    );
    let t = Target::from_alias("cible").unwrap();
    let adresses: Vec<&str> = t.jumps.iter().map(|h| h.addr.as_str()).collect();
    assert_eq!(adresses, vec!["10.0.0.10", "10.0.0.11"]);
    assert!(Target::from_alias("direct").unwrap().jumps.is_empty());
}

#[test]
fn target_depuis_alias_retombe_sur_les_defauts() {
    let _g = with_ssh_config("Host simple\n  HostName 10.0.0.9\n");
    let t = Target::from_alias("simple").unwrap();
    assert_eq!(t.port, 22, "port par defaut");
    assert_eq!(
        t.user,
        avash::ssh::current_username(),
        "utilisateur courant par defaut"
    );
    assert!(t.key_path.is_none());
}
// ---------- Utf8Stream ----------

#[test]
fn utf8_recolle_un_caractere_coupe_en_deux() {
    // "é" = 0xC3 0xA9 : on coupe entre les deux octets.
    let mut d = Utf8Stream::default();
    assert_eq!(d.push(&[0xC3]), "", "un octet seul n'est pas decodable");
    assert_eq!(d.push(&[0xA9]), "é", "le caractere doit etre recolle");
}

#[test]
fn utf8_gere_une_coupure_au_milieu_d_un_emoji() {
    // 😈 = 4 octets, coupe apres le premier.
    let full = "😈".as_bytes().to_vec();
    let mut d = Utf8Stream::default();
    assert_eq!(d.push(&full[..1]), "");
    assert_eq!(d.push(&full[1..]), "😈");
}

#[test]
fn utf8_texte_coupe_a_chaque_octet_est_restitue_intact() {
    let source = "Déjà vu — 100 % réussi 😈 ✓";
    let mut d = Utf8Stream::default();
    let mut out = String::new();
    for b in source.as_bytes() {
        out.push_str(&d.push(&[*b]));
    }
    assert_eq!(out, source, "le flux doit etre restitue a l'identique");
}

#[test]
fn utf8_ne_bloque_pas_sur_un_octet_invalide() {
    // Un octet illegal ne doit pas figer le terminal : on le saute.
    let mut d = Utf8Stream::default();
    let out = d.push(&[b'a', 0xFF, b'b']);
    assert!(out.starts_with('a'), "{out:?}");
    let suite = d.push(b"c");
    assert!(
        format!("{out}{suite}").contains('c'),
        "le flux doit repartir apres l'octet invalide"
    );
}

#[test]
fn utf8_ascii_passe_sans_latence() {
    let mut d = Utf8Stream::default();
    assert_eq!(d.push(b"ls -la\r\n"), "ls -la\r\n");
}

#[test]
fn utf8_un_flot_d_octets_invalides_ne_gonfle_pas_le_carry() {
    // Tout le bloc doit être consommé ; `carry` ne retient qu'une éventuelle
    // séquence tronquée de fin (au plus 3 octets), sinon un flux binaire le
    // ferait gonfler sans borne.
    let mut d = Utf8Stream::default();
    for _ in 0..1000 {
        let _ = d.push(&[0x80u8; 512]); // octets de continuation, tous invalides
        assert!(d.carry.len() <= 3, "carry non borné : {}", d.carry.len());
    }
    // Le texte qui suit un octet invalide sort dans le MÊME appel, pas au suivant.
    let out = d.push(&[0xFF, b'O', b'K']);
    assert!(out.ends_with("OK"), "{out:?}");
}
// ---------- Target::manual ----------

#[test]
fn manual_accepte_adresse_user_et_mot_de_passe() {
    let t = Target::manual(
        "10.0.0.5".into(),
        Some(2222),
        "alice".into(),
        Some("secret".into()),
        None,
    )
    .unwrap();
    assert_eq!(t.addr, "10.0.0.5");
    assert_eq!(t.port, 2222);
    assert_eq!(t.user, "alice");
    assert_eq!(t.password.as_deref().map(String::as_str), Some("secret"));
    assert_eq!(t.label, "alice@10.0.0.5", "libelle affiche dans l'onglet");
}

#[test]
fn manual_utilise_22_par_defaut() {
    let t = Target::manual("srv".into(), None, "u".into(), Some("p".into()), None).unwrap();
    assert_eq!(t.port, 22);
}

#[test]
fn manual_rogne_les_espaces_de_saisie() {
    // Un copier-coller traîne souvent une espace : elle casserait la
    // résolution DNS avec un message incompréhensible.
    let t = Target::manual(
        "  10.0.0.5  ".into(),
        None,
        " alice ".into(),
        Some("p".into()),
        None,
    )
    .unwrap();
    assert_eq!(t.addr, "10.0.0.5");
    assert_eq!(t.user, "alice");
}

#[test]
fn manual_refuse_une_adresse_vide() {
    let e = Target::manual("   ".into(), None, "u".into(), Some("p".into()), None).unwrap_err();
    assert!(e.contains("adresse"), "{e}");
}

#[test]
fn manual_refuse_un_utilisateur_vide() {
    let e = Target::manual("srv".into(), None, String::new(), Some("p".into()), None).unwrap_err();
    assert!(e.contains("utilisateur"), "{e}");
}

#[test]
fn manual_exige_un_mot_de_passe_ou_une_cle() {
    // Sans l'un des deux, l'authentification echouerait cote serveur avec
    // un message opaque : autant le dire avant de tenter la connexion.
    let e = Target::manual("srv".into(), None, "u".into(), None, None).unwrap_err();
    assert!(e.contains("mot de passe") && e.contains("clé"), "{e}");
    // Une chaine vide vaut absence.
    let e = Target::manual(
        "srv".into(),
        None,
        "u".into(),
        Some(String::new()),
        Some(String::new()),
    )
    .unwrap_err();
    assert!(e.contains("mot de passe"), "{e}");
}

#[test]
fn manual_signale_une_cle_introuvable() {
    let e = Target::manual(
        "srv".into(),
        None,
        "u".into(),
        None,
        Some("/chemin/qui/n/existe/pas".into()),
    )
    .unwrap_err();
    assert!(e.contains("introuvable"), "{e}");
    assert!(
        e.contains("/chemin/qui/n/existe/pas"),
        "le chemin fautif doit etre nomme : {e}"
    );
}

#[test]
fn manual_accepte_une_cle_existante_sans_mot_de_passe() {
    let key = std::env::temp_dir().join(format!("avash-key-{}", std::process::id()));
    std::fs::write(&key, b"factice").unwrap();
    let t = Target::manual(
        "srv".into(),
        None,
        "u".into(),
        None,
        Some(key.to_string_lossy().into_owned()),
    )
    .unwrap();
    assert_eq!(t.key_path.as_deref(), Some(key.as_path()));
    assert!(t.password.is_none());
    let _ = std::fs::remove_file(&key);
}
#[test]
fn debug_ne_divulgue_jamais_le_mot_de_passe() {
    let t = Target::manual(
        "srv".into(),
        None,
        "u".into(),
        Some("tres-secret".into()),
        None,
    )
    .unwrap();
    let rendu = format!("{t:?}");
    assert!(
        !rendu.contains("tres-secret"),
        "le mot de passe ne doit jamais apparaitre dans une trace : {rendu}"
    );
    assert!(rendu.contains("masqué"), "{rendu}");
}

// ---------- Magasin de sessions : annulation pendant la connexion ----------
//
// Le moteur factice de Tauri permet de construire l'état sans fenêtre.

use tauri::Manager as _;

/// Application factice qui gère TOUS les états de `lib.rs::run` : un test de
/// n'importe quel module (`rdp.rs`, `sante.rs`, `tests_reseau.rs`) la prend
/// telle quelle au lieu de recopier l'état factice.
pub(crate) fn app_de_test() -> tauri::App<tauri::test::MockRuntime> {
    app_de_test_avec(crate::journal_session::JournalSessions::inactif())
}

/// `app_de_test` avec un journal de session choisi : inactif partout ailleurs
/// (aucun fil, aucun fichier), réel dans `tests_journal_session`.
pub(crate) fn app_de_test_avec(
    journal: crate::journal_session::JournalSessions,
) -> tauri::App<tauri::test::MockRuntime> {
    tauri::test::mock_builder()
        .manage(journal)
        .manage(SessionStore::default())
        .manage(TunnelStore::default())
        .manage(TransfertsStore::default())
        .manage(ChoixLocaux::default())
        .manage(crate::cle_hote::QuestionsCleHote::default())
        .manage(crate::pret_agent::AccordsAgent::default())
        .manage(crate::commands::AccordLocal::default())
        .manage(crate::rdp::RdpStore::default())
        .manage(Accuses::default())
        .manage(TrousseauSignale::default())
        .manage(RenduTerminal::default())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .expect("application factice")
}

/// Poignée de session sans transport : SFTP et exécution rendent une erreur,
/// le clavier part dans le vide.
pub(crate) fn poignee(epoch: u64) -> SessionHandle {
    poignee_avec_clavier(epoch).0
}

/// Comme `poignee`, mais rend aussi le récepteur du clavier : un test voit ce
/// que `pty_write` ou `snippet_send` a réellement envoyé au canal. Le garder
/// vivant compte : lâché, le canal se ferme et `pty_write` rend une erreur.
pub(crate) fn poignee_avec_clavier(
    epoch: u64,
) -> (SessionHandle, tokio::sync::mpsc::Receiver<Vec<u8>>) {
    let (input, clavier) = tokio::sync::mpsc::channel(16);
    let (resize, _) = tokio::sync::mpsc::channel(1);
    let h = SessionHandle {
        securite: None,
        epoch,
        input,
        resize,
        sftp: Mutex::new(None),
        ouvrir_sftp: std::sync::Arc::new(|| {
            Box::pin(async { Err("pas de transport dans ce test".to_owned()) })
        }),
        executer: std::sync::Arc::new(|_, _| {
            Box::pin(async { Err("pas de transport dans ce test".to_owned()) })
        }),
        label: "h".into(),
        cible: ("h".into(), 22, "u".into()),
        machine: crate::machine::Machine::default(),
        enregistreur: std::sync::Arc::new(Mutex::new(None)),
        journal: crate::journal_session::JournalOnglet::default(),
        coupure: std::sync::Arc::default(),
        vie: tokio::sync::watch::Sender::default(),
    };
    (h, clavier)
}

/// L'enregistreur tamponne : l'en-tête et l'état initial de l'écran doivent
/// pourtant être sur le disque dès le retour de la commande, sans attendre la
/// première sortie du terminal.
#[tokio::test]
async fn le_demarrage_d_un_enregistrement_est_deja_sur_le_disque() {
    let _g = with_ssh_config("");
    let app = app_de_test();
    let state = app.state::<SessionStore>();
    enregistrer_session(&state, 7, poignee(1)).unwrap();
    let chemin = enregistrement_demarrer(
        app.state::<SessionStore>(),
        7,
        80,
        24,
        Some("$ ecran-initial".into()),
    )
    .unwrap();
    let contenu = std::fs::read_to_string(&chemin).unwrap();
    let lignes: Vec<&str> = contenu.lines().collect();
    assert_eq!(
        lignes.len(),
        2,
        "en-tête et état initial attendus : {contenu:?}"
    );
    assert!(lignes[1].contains("ecran-initial"), "{contenu:?}");
}

/// Démarrer, écrire par le chemin du pump, arrêter : le fichier existe,
/// se relit, et un second démarrage pendant l'enregistrement rend le même
/// chemin au lieu d'en ouvrir un autre.
#[tokio::test]
async fn un_enregistrement_se_demarre_recoit_la_sortie_et_s_arrete() {
    let _g = with_ssh_config("");
    let app = app_de_test();
    let state = app.state::<SessionStore>();
    enregistrer_session(&state, 7, poignee(1)).unwrap();
    assert!(enregistrement_en_cours(app.state::<SessionStore>(), 7).is_none());
    let chemin = enregistrement_demarrer(
        app.state::<SessionStore>(),
        7,
        80,
        24,
        Some("\x1b[2J$ ecran-initial".into()),
    )
    .unwrap();
    assert_eq!(
        std::path::Path::new(&chemin)
            .extension()
            .and_then(|e| e.to_str()),
        Some("cast"),
        "{chemin}"
    );
    assert_eq!(
        enregistrement_demarrer(app.state::<SessionStore>(), 7, 80, 24, None).unwrap(),
        chemin
    );
    assert_eq!(
        enregistrement_en_cours(app.state::<SessionStore>(), 7).as_deref(),
        Some(chemin.as_str())
    );
    // Ce que ferait le pump.
    {
        let e = state.inner.lock().unwrap()[&7].enregistreur.clone();
        e.lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .sortie("bonjour\r\n")
            .unwrap();
    }
    pty_resize(
        app.handle().clone(),
        app.state::<SessionStore>(),
        7,
        100,
        30,
    )
    .await
    .unwrap();
    let fin = enregistrement_arreter(app.state::<SessionStore>(), 7).unwrap();
    assert_eq!(fin.as_deref(), Some(chemin.as_str()));
    assert!(enregistrement_arreter(app.state::<SessionStore>(), 7)
        .unwrap()
        .is_none());
    let contenu = std::fs::read_to_string(&chemin).unwrap();
    let (entete, ev) = avash::enregistrement::relire(&contenu).unwrap();
    assert_eq!(entete["title"], "h");
    let kinds: Vec<&str> = ev.iter().map(|(_, k, _)| k.as_str()).collect();
    assert_eq!(
        kinds,
        vec!["o", "o", "r"],
        "l'écran initial vient en premier"
    );
    assert_eq!(ev[0].2, "\x1b[2J$ ecran-initial");
    assert_eq!(ev[1].2, "bonjour\r\n");
    assert!(enregistrement_demarrer(app.state::<SessionStore>(), 99, 80, 24, None).is_err());
    let liste = enregistrements_lister();
    assert!(
        liste
            .iter()
            .any(|i| i.chemin.display().to_string() == chemin),
        "{liste:?}"
    );
}

/// Le panneau SFTP dépend de la session de l'onglet : si le canal ne peut
/// pas s'ouvrir, l'erreur remonte telle quelle et rien n'est mémorisé :
/// le prochain essai repart de zéro, plutôt que de rendre un canal mort.
#[tokio::test]
async fn un_canal_sftp_qui_ne_s_ouvre_pas_ne_laisse_rien_dans_le_magasin() {
    let app = app_de_test();
    let state = app.state::<SessionStore>();
    enregistrer_session(&state, 5, poignee(1)).unwrap();
    let e = sftp_of(&app.state::<SessionStore>(), 5)
        .await
        .err()
        .unwrap();
    assert_eq!(e, "pas de transport dans ce test");
    let vide = state.inner.lock().unwrap()[&5]
        .sftp
        .lock()
        .unwrap()
        .is_none();
    assert!(vide, "aucun canal ne doit être mémorisé");
    let e = sftp_of(&app.state::<SessionStore>(), 6)
        .await
        .err()
        .unwrap();
    assert!(e.contains("inconnue"), "{e}");
}

/// Onglet fermé PENDANT la connexion : l'enregistrement qui suit doit
/// échouer en le disant, et ne rien laisser dans le magasin, sinon une
/// session SSH établie survivrait sans onglet, listée comme cible de snippet.
#[tokio::test]
async fn fermer_pendant_la_connexion_annule_l_enregistrement() {
    let app = app_de_test();
    let state = app.state::<SessionStore>();
    state.en_cours.lock().unwrap().insert(1);
    pty_close(app.handle().clone(), app.state::<SessionStore>(), 1)
        .await
        .unwrap();
    let issue = enregistrer_session(&state, 1, poignee(1));
    assert_eq!(issue.unwrap_err(), CONNEXION_ANNULEE);
    assert!(
        state.inner.lock().unwrap().is_empty(),
        "rien ne doit rester"
    );
    assert!(
        state.annules.lock().unwrap().is_empty(),
        "l'annulation est consommée"
    );
    assert!(state.en_cours.lock().unwrap().is_empty());
}

/// Fermer un onglet dont la connexion avait déjà échoué ne doit PAS semer
/// une annulation : l'identifiant est réattribué après un rechargement de
/// fenêtre, et la session suivante se verrait répondre « annulée ».
#[tokio::test]
async fn fermer_sans_connexion_en_vol_ne_seme_pas_d_annulation() {
    let app = app_de_test();
    let state = app.state::<SessionStore>();
    pty_close(app.handle().clone(), app.state::<SessionStore>(), 2)
        .await
        .unwrap();
    assert!(state.annules.lock().unwrap().is_empty());
    assert!(enregistrer_session(&state, 2, poignee(1)).is_ok());
    assert!(state.inner.lock().unwrap().contains_key(&2));
}

/// Le front renumérote ses onglets à chaque rechargement : une session plus
/// récente sous le même identifiant évince l'ancienne, et la fin de
/// l'ancienne ne doit pas fermer la nouvelle.
#[tokio::test]
async fn une_session_plus_recente_evince_l_ancienne_sans_etre_close_par_elle() {
    let app = app_de_test();
    let state = app.state::<SessionStore>();
    enregistrer_session(&state, 3, poignee(1)).unwrap();
    enregistrer_session(&state, 3, poignee(2)).unwrap();
    assert!(is_superseded(app.handle(), 3, 1), "l'époque 1 est évincée");
    assert!(!is_superseded(app.handle(), 3, 2));
    // La fin du pump de l'ancienne session ne touche pas à la nouvelle.
    clore_session(app.handle(), 3, 1);
    assert_eq!(
        state.inner.lock().unwrap().get(&3).map(|h| h.epoch),
        Some(2)
    );
    // Celle de la session courante, si.
    clore_session(app.handle(), 3, 2);
    assert!(state.inner.lock().unwrap().get(&3).is_none());
}

/// `clore_session` teste l'époque et retire l'entrée sous un seul verrou :
/// sinon une session enregistrée entre les deux serait retirée à la place de
/// l'ancienne.
///
/// Deux fils martèlent le même identifiant : l'un enregistre l'époque
/// « nouvelle », l'autre clôt l'époque « ancienne » que le magasin portait
/// avant le tour. La clôture de l'ancienne ne doit JAMAIS emporter la nouvelle :
/// à la fin de chaque tour, l'entrée doit exister et porter la nouvelle époque.
/// Le test tourne sous un runtime multi-thread : en `current_thread`, l'absence
/// d'`await` dans `clore_session` rend l'entrelacement impossible et le trou
/// resterait invisible.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clore_session_ne_retire_que_l_epoque_qu_on_lui_donne() {
    use std::sync::Arc;
    use std::sync::Barrier;

    const N: u64 = 20_000;
    const ID: u64 = 3;

    let app = app_de_test();
    let debut = Arc::new(Barrier::new(3));
    let fin = Arc::new(Barrier::new(3));

    // Fil qui enregistre l'époque « nouvelle » du tour.
    let fil_reg = {
        let handle = app.handle().clone();
        let debut = debut.clone();
        let fin = fin.clone();
        std::thread::spawn(move || {
            for i in 1..=N {
                debut.wait();
                let e_new = 2 * i;
                enregistrer_session(&handle.state::<SessionStore>(), ID, poignee(e_new)).unwrap();
                fin.wait();
            }
        })
    };
    // Fil qui clôt l'époque « ancienne » que le magasin portait au départ.
    let fil_clo = {
        let handle = app.handle().clone();
        let debut = debut.clone();
        let fin = fin.clone();
        std::thread::spawn(move || {
            for i in 1..=N {
                debut.wait();
                let e_prev = 2 * i - 1;
                clore_session(&handle, ID, e_prev);
                fin.wait();
            }
        })
    };

    for i in 1..=N {
        let e_prev = 2 * i - 1;
        let e_new = 2 * i;
        // On amorce le magasin avec l'époque « ancienne » : la clôture concurrente
        // la voit et croit avoir le droit de retirer, tandis que l'enregistrement
        // concurrent la remplace par l'époque « nouvelle ».
        enregistrer_session(&app.state::<SessionStore>(), ID, poignee(e_prev)).unwrap();
        debut.wait();
        fin.wait();
        // Seule une clôture de `e_new` pourrait retirer l'entrée, et aucune
        // n'est demandée ce tour-ci : l'entrée doit donc exister et porter
        // `e_new`.
        let epoque = app
            .state::<SessionStore>()
            .inner
            .lock()
            .unwrap()
            .get(&ID)
            .map(|h| h.epoch);
        assert_eq!(
            epoque,
            Some(e_new),
            "la clôture de l'époque {e_prev} a emporté l'époque {e_new} (tour {i})"
        );
    }

    fil_reg.join().unwrap();
    fil_clo.join().unwrap();
}

/// Une copie directe (scp) peut retenir le verrou de session et bloquer le
/// `disconnect().await` du pump. La fermeture de l'onglet précède donc la
/// déconnexion : même si celle-ci ne rend jamais la main, l'entrée a déjà
/// quitté le magasin.
#[tokio::test]
async fn le_pump_ferme_l_onglet_avant_le_disconnect_bloque() {
    let app = app_de_test();
    let id = 5u64;
    let epoch = 9u64;
    enregistrer_session(&app.state::<SessionStore>(), id, poignee(epoch)).unwrap();

    // `deconnexion` qui ne se résout jamais : imite un `disconnect().await`
    // retenu par une copie directe toujours en cours.
    let jamais = tokio::sync::Notify::new();
    let handle = app.handle().clone();
    tokio::select! {
        () = fermer_onglet_apres_pump(&handle, id, epoch, async { jamais.notified().await }) => {
            panic!("la déconnexion ne devait jamais rendre la main");
        }
        () = tokio::time::sleep(std::time::Duration::from_millis(50)) => {}
    }
    assert!(
        app.state::<SessionStore>()
            .inner
            .lock()
            .unwrap()
            .get(&id)
            .is_none(),
        "l'onglet doit avoir quitté le magasin avant que le disconnect ne rende la main"
    );
}

/// Une frappe vers une session fermée doit être une erreur, pas un silence :
/// le front croirait sinon l'avoir transmise.
#[tokio::test]
async fn ecrire_dans_une_session_inconnue_est_une_erreur() {
    let app = app_de_test();
    let e = pty_write(app.state::<SessionStore>(), 9, "ls".into(), None)
        .await
        .unwrap_err();
    assert!(e.contains("inconnue"), "{e}");
    assert!(
        pty_resize(app.handle().clone(), app.state::<SessionStore>(), 9, 80, 24)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn open_sessions_liste_les_sessions_enregistrees() {
    let app = app_de_test();
    let state = app.state::<SessionStore>();
    assert!(open_sessions(app.state::<SessionStore>()).is_empty());
    enregistrer_session(&state, 4, poignee(1)).unwrap();
    let liste = open_sessions(app.state::<SessionStore>());
    assert_eq!(liste.len(), 1);
    assert_eq!((liste[0].id, liste[0].label.as_str()), (4, "h"));
}

/// Un écrivain qui accepte l'en-tête mais refuse toute écriture qui porte un
/// événement (`"o"` ou `"r"`) : il rejoue un disque qui se remplit dès la
/// première sortie, sans dépendre de `/dev/full` (absent sous Windows).
///
/// L'enregistreur tamponne et ne vide qu'à `vider()` : en-tête et première
/// sortie partent dans la même écriture. On regarde donc ce que portent les
/// écritures, pas leur nombre.
struct PleinApresEntete {
    ecritures: usize,
}

impl std::io::Write for PleinApresEntete {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.ecritures += 1;
        let evenement = buf.windows(3).any(|w| w == b"\"o\"" || w == b"\"r\"");
        if evenement {
            Err(std::io::Error::other("No space left on device"))
        } else {
            Ok(buf.len()) // l'en-tête
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn enregistreur_condamne() -> avash::enregistrement::Enregistreur {
    avash::enregistrement::Enregistreur::depuis_ecrivain(
        Box::new(PleinApresEntete { ecritures: 0 }),
        std::path::PathBuf::from("/inexistant/plein.cast"),
        "h",
        80,
        24,
    )
    .expect("l'en-tête passe")
}

/// Le pump retire l'enregistreur dès qu'une écriture est refusée, au lieu de
/// l'avaler et de poursuivre après un trou (voyant « rec » allumé sur un
/// fichier lacunaire).
#[tokio::test]
async fn le_pump_retire_l_enregistreur_sur_ecriture_refusee() {
    let app = app_de_test();
    let slot: Enregistrement = std::sync::Arc::new(Mutex::new(Some(enregistreur_condamne())));
    let (tx, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(4);
    tx.send(b"bonjour\r\n".to_vec()).await.unwrap();
    drop(tx); // ferme le canal : le pump s'arrête après avoir traité l'octet
    relayer_sortie(app.handle(), 1, rx, slot.clone(), std::sync::Arc::default()).await;
    assert!(
        slot.lock().unwrap().is_none(),
        "un refus d'écriture doit retirer l'enregistreur du magasin"
    );
}

/// Un redimensionnement écrit lui aussi dans l'enregistrement : une écriture
/// refusée doit le retirer comme le pump, sinon `pty_resize` continuerait
/// d'écrire dans un enregistreur condamné.
#[tokio::test]
async fn un_redimensionnement_refuse_retire_l_enregistreur() {
    let app = app_de_test();
    let state = app.state::<SessionStore>();
    let mut h = poignee(1);
    h.enregistreur = std::sync::Arc::new(Mutex::new(Some(enregistreur_condamne())));
    let slot = h.enregistreur.clone();
    enregistrer_session(&state, 8, h).unwrap();
    pty_resize(
        app.handle().clone(),
        app.state::<SessionStore>(),
        8,
        100,
        30,
    )
    .await
    .unwrap();
    assert!(
        slot.lock().unwrap().is_none(),
        "un redimensionnement refusé doit retirer l'enregistreur"
    );
}

/// Fermer l'onglet ferme le fichier : `pty_close` arrête explicitement
/// l'enregistrement et prévient si le fichier est incomplet, au lieu de laisser
/// le `Drop` du `BufWriter` avaler l'erreur de vidage.
#[tokio::test]
async fn fermer_l_onglet_arrete_l_enregistrement_et_signale_l_echec() {
    let app = app_de_test();
    let state = app.state::<SessionStore>();
    let mut h = poignee(1);
    let mut enr = enregistreur_condamne();
    // Un vidage refusé condamne l'enregistreur (l'écriture est tamponnée,
    // l'erreur apparaît au vidage) : la fermeture doit passer par la
    // branche qui signale l'échec, sans planter.
    enr.sortie("x").unwrap();
    assert!(enr.vider().is_err());
    h.enregistreur = std::sync::Arc::new(Mutex::new(Some(enr)));
    let slot = h.enregistreur.clone();
    enregistrer_session(&state, 10, h).unwrap();
    pty_close(app.handle().clone(), app.state::<SessionStore>(), 10)
        .await
        .unwrap();
    assert!(
        slot.lock().unwrap().is_none(),
        "fermer l'onglet doit fermer (retirer) l'enregistreur, pas le lâcher"
    );
}

/// Plancher de débit du décodeur UTF-8 en flux : il traverse chaque octet
/// de sortie du terminal. La mesure (`benches/utf8.rs`) donne des centaines
/// de Mo/s en release ; le plancher est posé dix fois sous ce qu'on observe
/// en profil de test, pour ne pas rougir sous charge, mais une régression
/// algorithmique (un recollage quadratique, un tampon recopié à chaque
/// bloc) le franchirait de loin.
#[test]
fn le_decodeur_utf8_garde_un_debit_plancher() {
    let ligne = "\x1b[32malice\x1b[m@\x1b[36mposte\x1b[m ~ » déjà vu — 100 % ✓\r\n";
    let source: Vec<u8> = ligne.repeat(5_000).into_bytes();
    let mut d = Utf8Stream::default();
    let depart = std::time::Instant::now();
    let mut sortie = 0usize;
    for bloc in source.chunks(64) {
        sortie += d.push(bloc).len();
    }
    let secondes = depart.elapsed().as_secs_f64();
    let debit = source.len() as f64 / secondes / 1e6;
    assert!(sortie > 0);
    assert!(
        debit > 2.0,
        "décodeur UTF-8 à {debit:.1} Mo/s sur des blocs de 64 octets : régression"
    );
}

#[tokio::test]
async fn open_external_refuse_les_schemas_dangereux() {
    // Un lien du terminal ne doit jamais ouvrir file://, javascript:, etc.
    for mauvais in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "data:text/html,<script>",
        "vbscript:x",
        "  file:///home",
    ] {
        assert!(
            open_external(mauvais.into()).await.is_err(),
            "devrait refuser : {mauvais}"
        );
    }
}

// ---------- Copie directe (scp chez la source) : annulation ----------
//
// La branche `direct` de `sftp_copier_vers` inscrit un drapeau d'annulation :
// sans lui, le bouton « Annuler » du front ne couperait rien, sans le dire.

/// La clé d'hôte des cibles de copie directe de ces tests.
const CLE_DE_CIBLE: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKZTt57uQjti9xLGa1ZW+/8=";

/// Une cible de copie directe : une session dont la clé d'hôte est vérifiée.
fn cible_de_copie(adresse: &str) -> SessionHandle {
    let mut h = poignee(1);
    h.cible = (adresse.into(), 22, "admin".into());
    h.securite = Some(avash::ssh::SecuriteSession {
        cle_hote_publique: CLE_DE_CIBLE.into(),
        ..Default::default()
    });
    h
}

/// Une poignée de session dont l'`executer` mime `run_avec_agent` : il tourne
/// jusqu'à ce que l'interface lève le drapeau d'annulation, puis rend l'erreur
/// `ANNULE` que le front reconnaît. C'est la source d'une copie directe.
pub(crate) fn poignee_scp_annulable(epoch: u64) -> SessionHandle {
    let (input, _) = tokio::sync::mpsc::channel(1);
    let (resize, _) = tokio::sync::mpsc::channel(1);
    SessionHandle {
        securite: None,
        epoch,
        input,
        resize,
        sftp: Mutex::new(None),
        ouvrir_sftp: std::sync::Arc::new(|| {
            Box::pin(async { Err("pas de transport dans ce test".to_owned()) })
        }),
        executer: std::sync::Arc::new(|_commande, annulation| {
            Box::pin(async move {
                loop {
                    if annulation
                        .as_ref()
                        .is_some_and(|a| a.load(std::sync::atomic::Ordering::Relaxed))
                    {
                        return Err(avash::sftp::ANNULE.to_owned());
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
                }
            })
        }),
        label: "src".into(),
        cible: ("s".into(), 22, "u".into()),
        machine: crate::machine::Machine::default(),
        enregistreur: std::sync::Arc::new(Mutex::new(None)),
        journal: crate::journal_session::JournalOnglet::default(),
        coupure: std::sync::Arc::default(),
        vie: tokio::sync::watch::Sender::default(),
    }
}

#[tokio::test]
async fn une_copie_directe_s_annule_pendant_le_transfert() {
    let app = app_de_test();
    enregistrer_session(&app.state::<SessionStore>(), 1, poignee_scp_annulable(1)).unwrap();
    // La cible ne sert que par son adresse et sa clé (arguments de scp) : son
    // `executer` n'est jamais appelé.
    enregistrer_session(&app.state::<SessionStore>(), 2, cible_de_copie("h")).unwrap();

    let copie = sftp_copier_vers(
        app.handle().clone(),
        app.state::<SessionStore>(),
        app.state::<TransfertsStore>(),
        1,
        42,
        "f.txt".into(),
        false,
        2,
        "/tmp".into(),
        true,
    );
    // En parallèle, on lève le drapeau dès que le transfert est inscrit :
    // `sftp_annuler` doit rendre `true`, puis la copie
    // doit se terminer en `Err` contenant « Transfert annulé ».
    // Borné : une copie refusée avant de s'inscrire ferait attendre sans fin.
    let annule = async {
        for _ in 0..10_000 {
            if sftp_annuler(app.state::<TransfertsStore>(), 42) {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        false
    };
    let (issue, a_rendu_true) = tokio::join!(copie, annule);
    assert!(
        a_rendu_true,
        "sftp_annuler doit trouver le transfert de copie directe et rendre true"
    );
    let e = issue.expect_err("la copie directe annulée doit rendre une erreur");
    assert!(
        e.contains("Transfert annulé"),
        "le front reconnaît ce marqueur : {e}"
    );
    // Le drapeau a bien été retiré à la fin de la commande.
    assert!(
        !sftp_annuler(app.state::<TransfertsStore>(), 42),
        "après la fin, plus aucun transfert 42 à annuler"
    );
}

#[tokio::test]
async fn une_copie_directe_terminee_ne_reste_pas_annulable() {
    // Après une copie directe menée à bien,
    // `sftp_annuler` doit rendre `false` (le drapeau a été retiré), sinon la
    // ligne resterait « annulable » alors que le transfert est fini.
    let app = app_de_test();
    let (input, _) = tokio::sync::mpsc::channel(1);
    let (resize, _) = tokio::sync::mpsc::channel(1);
    let source = SessionHandle {
        securite: None,
        epoch: 1,
        input,
        resize,
        sftp: Mutex::new(None),
        ouvrir_sftp: std::sync::Arc::new(|| {
            Box::pin(async { Err("pas de transport dans ce test".to_owned()) })
        }),
        // scp « réussit » tout de suite (code 0).
        executer: std::sync::Arc::new(|_c, _a| {
            Box::pin(async { Ok(("OpenSSH_9.6p1".to_owned(), 0u32)) })
        }),
        label: "src".into(),
        cible: ("s".into(), 22, "u".into()),
        machine: crate::machine::Machine::default(),
        enregistreur: std::sync::Arc::new(Mutex::new(None)),
        journal: crate::journal_session::JournalOnglet::default(),
        coupure: std::sync::Arc::default(),
        vie: tokio::sync::watch::Sender::default(),
    };
    enregistrer_session(&app.state::<SessionStore>(), 1, source).unwrap();
    enregistrer_session(&app.state::<SessionStore>(), 2, cible_de_copie("h")).unwrap();

    let cible = sftp_copier_vers(
        app.handle().clone(),
        app.state::<SessionStore>(),
        app.state::<TransfertsStore>(),
        1,
        7,
        "f.txt".into(),
        false,
        2,
        "/tmp".into(),
        true,
    )
    .await
    .expect("la copie directe doit réussir");
    assert_eq!(cible.cible, "/tmp/f.txt");
    assert!(
        !sftp_annuler(app.state::<TransfertsStore>(), 7),
        "le transfert terminé a été retiré du magasin"
    );
}

// ---------- ChoixLocaux : les chemins que l'utilisateur a désignés ----------

/// Exiger de `sftp_upload` un chemin absolu et existant ne ferme pas
/// l'exfiltration (`~/.ssh/id_ed25519` l'est). Le front tient un fichier à
/// envoyer de la boîte de sélection ou d'un dépôt sur la fenêtre, deux gestes
/// que le natif voit passer : il retient ces chemins, et n'envoie ensuite que
/// ce qu'il a vu l'utilisateur désigner.
#[test]
fn seul_un_chemin_designe_par_l_utilisateur_peut_etre_envoye() {
    let _g = with_ssh_config("");
    let dir = avash::sftp::default_local_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let choisi = dir.join("rapport.pdf");
    let voisin = dir.join("id_ed25519");
    std::fs::write(&choisi, b"choisi").unwrap();
    std::fs::write(&voisin, b"secret").unwrap();

    let choix = ChoixLocaux::default();
    assert!(
        source_autorisee(&choix, &choisi.to_string_lossy()).is_err(),
        "rien n'est envoyable tant que l'utilisateur n'a rien désigné"
    );
    choix.retenir([choisi.clone()]);
    assert_eq!(
        source_autorisee(&choix, &choisi.to_string_lossy()).unwrap(),
        choisi,
        "un chemin désigné est accepté tel quel"
    );
    let refus = source_autorisee(&choix, &voisin.to_string_lossy()).unwrap_err();
    assert!(
        refus.contains("désigné"),
        "le refus doit dire que le chemin n'a pas été désigné : {refus}"
    );
}

/// La désignation complète la garde d'existence, elle ne la remplace pas : un
/// chemin choisi puis supprimé avant l'envoi reste refusé, avec le
/// message de la garde d'existence.
#[test]
fn un_chemin_designe_mais_disparu_reste_refuse() {
    let _g = with_ssh_config("");
    let dir = avash::sftp::default_local_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let choisi = dir.join("ephemere.txt");
    std::fs::write(&choisi, b"x").unwrap();
    let choix = ChoixLocaux::default();
    choix.retenir([choisi.clone()]);
    std::fs::remove_file(&choisi).unwrap();
    let refus = source_autorisee(&choix, &choisi.to_string_lossy()).unwrap_err();
    assert!(refus.contains("n'existe pas"), "{refus}");
}

// ---------- Surface IPC ----------

/// `sftp_download` n'accepte aucun chemin local imposé par la page : un script
/// de la webview pourrait sinon CRÉER un fichier au contenu choisi n'importe
/// où (`~/.config/autostart/x.desktop`). Le comportement est éprouvé contre
/// une vraie session (`tests_reseau::sftp_download_ecrit_toujours_sous_telechargements`) ;
/// cette garde-ci tient la liste blanche de ses arguments : un argument de
/// plus, quel que soit son nom, se décide en relisant cette promesse.
#[test]
fn sftp_download_ne_prend_que_des_arguments_connus() {
    // Une copie Windows peut porter des fins de ligne CRLF.
    let source = include_str!("sftp.rs").replace("\r\n", "\n");
    let debut = source.find("pub async fn sftp_download<").unwrap();
    let ouvrant = debut + source[debut..].find("(\n").unwrap();
    let fin = debut + source[debut..].find(") -> Result").unwrap();
    // Un argument par ligne (rustfmt) : son nom précède le premier « : ».
    let noms: Vec<&str> = source[ouvrant + 1..fin]
        .lines()
        .filter_map(|l| l.split(':').next())
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .collect();
    assert_eq!(
        noms,
        [
            "app",
            "state",
            "transferts",
            "id",
            "transfert",
            "remote",
            "is_dir"
        ],
        "arguments de sftp_download"
    );
}

/// Ouvrir le panneau SFTP pendant une copie directe ne doit pas attendre la
/// fin de la copie derrière le verrou de la session. La poignée rejoue ce verrou : la copie le tient, et
/// l'ouverture du canal SFTP l'attend. La réponse doit venir tout de suite.
#[tokio::test]
async fn ouvrir_le_sftp_pendant_une_copie_directe_repond_tout_de_suite() {
    let app = app_de_test();
    let verrou = std::sync::Arc::new(tokio::sync::Mutex::new(()));
    let mut source = poignee_scp_annulable(1);
    {
        let v = verrou.clone();
        source.ouvrir_sftp = std::sync::Arc::new(move || {
            let v = v.clone();
            Box::pin(async move {
                let _g = v.lock().await;
                Err("pas de transport dans ce test".to_owned())
            })
        });
        let v = verrou.clone();
        let executer = source.executer.clone();
        source.executer = std::sync::Arc::new(move |c, a| {
            let v = v.clone();
            let executer = executer.clone();
            Box::pin(async move {
                let _g = v.lock().await;
                executer(c, a).await
            })
        });
    }
    enregistrer_session(&app.state::<SessionStore>(), 1, source).unwrap();
    enregistrer_session(&app.state::<SessionStore>(), 2, cible_de_copie("h")).unwrap();
    let copie = sftp_copier_vers(
        app.handle().clone(),
        app.state::<SessionStore>(),
        app.state::<TransfertsStore>(),
        1,
        42,
        "f.txt".into(),
        false,
        2,
        "/tmp".into(),
        true,
    );
    let pendant = async {
        // La copie est inscrite (donc lancée) : on ouvre le panneau.
        let mut essais = 0;
        while !app
            .state::<TransfertsStore>()
            .inner
            .lock()
            .unwrap()
            .contains_key(&42)
        {
            essais += 1;
            assert!(essais < 10_000, "la copie directe ne s'inscrit pas");
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        let issue = tokio::time::timeout(
            std::time::Duration::from_millis(500),
            sftp_of(&app.state::<SessionStore>(), 1),
        )
        .await;
        assert!(sftp_annuler(app.state::<TransfertsStore>(), 42));
        issue
    };
    let (_, issue) = tokio::join!(copie, pendant);
    let Ok(Err(e)) = issue else {
        panic!("l'ouverture du panneau a attendu la fin de la copie directe")
    };
    assert!(e.contains("copie directe"), "{e}");
    // La copie finie, le panneau s'ouvre de nouveau normalement.
    let e = sftp_of(&app.state::<SessionStore>(), 1)
        .await
        .err()
        .unwrap();
    assert_eq!(e, "pas de transport dans ce test");
}

// ---------- Relais de la sortie : regroupement et contre-pression ----------

/// L'émetteur d'un relais de test, sa tâche, et les messages reçus.
type RelaisDeTest = (
    tokio::sync::mpsc::Sender<Vec<u8>>,
    tokio::task::JoinHandle<()>,
    std::sync::Arc<Mutex<Vec<serde_json::Value>>>,
);

/// Pousse des blocs dans un relais lancé à part, et rend l'émetteur, la tâche
/// et les messages `pty-output` reçus.
fn relais_de_test(app: &tauri::App<tauri::test::MockRuntime>) -> RelaisDeTest {
    let recus = ecouter(app, "pty-output");
    let (tx, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(32);
    let h = app.handle().clone();
    let tache = tokio::spawn(async move {
        relayer_sortie(
            &h,
            1,
            rx,
            std::sync::Arc::new(Mutex::new(None)),
            std::sync::Arc::default(),
        )
        .await;
    });
    (tx, tache, recus)
}

fn donnees(recus: &Mutex<Vec<serde_json::Value>>) -> Vec<String> {
    recus
        .lock()
        .unwrap()
        .iter()
        .map(|v| v["data"].as_str().unwrap().to_owned())
        .collect()
}

/// Le regroupement se fait en début de fenêtre : un écho de frappe n'attend
/// pas la fenêtre. Temps figé : l'écho doit être émis sans que l'horloge
/// avance d'un instant.
#[tokio::test(start_paused = true)]
async fn un_echo_isole_part_sans_attendre_la_fenetre_de_regroupement() {
    let app = app_de_test();
    let (tx, tache, recus) = relais_de_test(&app);
    let depart = tokio::time::Instant::now();
    tx.send(b"a".to_vec()).await.unwrap();
    for _ in 0..100 {
        if !recus.lock().unwrap().is_empty() {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(tokio::time::Instant::now(), depart, "l'horloge a avancé");
    assert_eq!(donnees(&recus), ["a"]);
    assert_eq!(recus.lock().unwrap()[0]["seq"], 1);
    drop(tx);
    tache.await.unwrap();
}

/// Ce qui suit l'écho dans la même fenêtre part en un seul message : le
/// regroupement se fait en début de fenêtre, pas en fin.
#[tokio::test(start_paused = true)]
async fn deux_blocs_dans_la_meme_fenetre_ne_font_qu_un_message() {
    let app = app_de_test();
    let (tx, tache, recus) = relais_de_test(&app);
    tx.send(b"a".to_vec()).await.unwrap();
    while recus.lock().unwrap().is_empty() {
        tokio::task::yield_now().await;
    }
    tx.send(b"b".to_vec()).await.unwrap();
    tx.send(b"c".to_vec()).await.unwrap();
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        donnees(&recus),
        ["a"],
        "b et c attendent la fin de la fenêtre"
    );
    tokio::time::sleep(std::time::Duration::from_millis(9)).await;
    assert_eq!(donnees(&recus), ["a", "bc"]);
    assert_eq!(recus.lock().unwrap()[1]["seq"], 2);
    drop(tx);
    tache.await.unwrap();
}

/// Envoie `0` à `9`, un bloc toutes les 10 ms (chacun après une fenêtre
/// calme, donc émis seul tant que la contre-pression le permet).
async fn dix_blocs_espaces(tx: &tokio::sync::mpsc::Sender<Vec<u8>>) {
    for i in 0..10 {
        tx.send(i.to_string().into_bytes()).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

/// Sans accusé du front, le relais
/// n'a jamais plus de quatre messages en vol ; un accusé rouvre la fenêtre.
#[tokio::test(start_paused = true)]
async fn le_relais_n_emet_pas_plus_de_quatre_messages_sans_accuse() {
    let app = app_de_test();
    let (tx, tache, recus) = relais_de_test(&app);
    dix_blocs_espaces(&tx).await;
    assert_eq!(
        donnees(&recus),
        ["0", "1", "2", "3"],
        "quatre messages au plus sans accusé"
    );
    pty_ack(app.state::<Accuses>(), 1, 2);
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert_eq!(
        donnees(&recus),
        ["0", "1", "2", "3", "456789"],
        "ce qui attendait part ensemble"
    );
    drop(tx);
    tache.await.unwrap();
}

/// Un front qui n'accuse jamais ne gèle pas l'onglet ; passé le
/// filet de 250 ms, le relais reprend.
#[tokio::test(start_paused = true)]
async fn sans_accuse_le_relais_reprend_apres_le_filet() {
    let app = app_de_test();
    let (tx, tache, recus) = relais_de_test(&app);
    dix_blocs_espaces(&tx).await;
    assert_eq!(donnees(&recus).len(), 4);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let recu = donnees(&recus);
    assert_eq!(recu.len(), 5, "{recu:?}");
    assert_eq!(recu.concat(), "0123456789");
    drop(tx);
    tache.await.unwrap();
}

/// Le lot suit le front : il double quand l'accusé vient vite, diminue quand il
/// tarde, repart du plus petit quand il manque, sans sortir de ses bornes.
#[test]
fn le_lot_grandit_avec_un_front_rapide_et_diminue_avec_un_front_lent() {
    let ms = std::time::Duration::from_millis;
    assert_eq!(prochain_lot(FLUSH_BYTES, Some(ms(5))), 2 * FLUSH_BYTES);
    assert_eq!(
        prochain_lot(FLUSH_BYTES, Some(ATTENTE_COURTE)),
        2 * FLUSH_BYTES
    );
    assert_eq!(prochain_lot(FLUSH_BYTES, Some(ms(16))), FLUSH_BYTES);
    assert_eq!(prochain_lot(LOT_MAX, Some(ATTENTE_LONGUE)), LOT_MAX);
    assert_eq!(prochain_lot(LOT_MAX, Some(ms(5))), LOT_MAX);
    assert_eq!(prochain_lot(LOT_MAX, Some(ms(31))), LOT_MAX / 2);
    assert_eq!(prochain_lot(FLUSH_BYTES, Some(ms(200))), FLUSH_BYTES);
    assert_eq!(prochain_lot(LOT_MAX, None), FLUSH_BYTES);
}

/// Tailles des messages d'un flot de 2 Mio, dont le front accuse chacun après
/// `delai` (jamais, sans délai).
async fn tailles_d_un_flot(delai: Option<u64>) -> Vec<usize> {
    let app = app_de_test();
    let (tx, tache, recus) = relais_de_test(&app);
    let source = tokio::spawn(async move {
        for _ in 0..512 {
            tx.send(vec![b'x'; 4096]).await.unwrap();
        }
    });
    let mut accuses = 0;
    while !tache.is_finished() {
        tokio::time::sleep(std::time::Duration::from_millis(delai.unwrap_or(1))).await;
        if delai.is_some() && recus.lock().unwrap().len() > accuses {
            accuses += 1;
            pty_ack(app.state::<Accuses>(), 1, accuses as u64);
        }
    }
    source.await.unwrap();
    tache.await.unwrap();
    let tailles: Vec<usize> = donnees(&recus).iter().map(String::len).collect();
    assert_eq!(tailles.iter().sum::<usize>(), 512 * 4096, "rien ne se perd");
    tailles
}

#[tokio::test(start_paused = true)]
async fn un_flot_part_en_gros_messages_quand_le_front_suit() {
    let tailles = tailles_d_un_flot(Some(2)).await;
    assert_eq!(tailles.iter().max(), Some(&LOT_MAX), "{tailles:?}");
}

/// Un front lent ou muet garde les petits messages : avec de gros lots, chaque
/// filet pousserait davantage que ce que la page sait écrire.
#[tokio::test(start_paused = true)]
async fn un_flot_garde_de_petits_messages_quand_le_front_peine() {
    for delai in [Some(80), None] {
        let tailles = tailles_d_un_flot(delai).await;
        assert!(
            tailles.iter().all(|&t| t <= 2 * FLUSH_BYTES),
            "{delai:?} : {tailles:?}"
        );
    }
}

/// Une séquence UTF-8 coupée entre deux blocs qui attendent se recolle.
#[tokio::test(start_paused = true)]
async fn un_caractere_coupe_entre_deux_blocs_regroupes_arrive_entier() {
    let app = app_de_test();
    let (tx, tache, recus) = relais_de_test(&app);
    for bloc in [&b"a\xC3"[..], b"\xA9", b"b"] {
        tx.send(bloc.to_vec()).await.unwrap();
    }
    drop(tx);
    tache.await.unwrap();
    assert_eq!(donnees(&recus).concat(), "aéb");
}

/// Un accusé pour un onglet inconnu (fermé entre-temps) ne fait rien.
#[test]
fn un_accuse_pour_un_onglet_inconnu_est_ignore() {
    let app = app_de_test();
    pty_ack(app.state::<Accuses>(), 77, 3);
}

/// Un bloc valide sans reliquat, cas de presque tous les blocs, ne passe pas
/// par `carry`.
#[test]
fn un_bloc_valide_sans_reliquat_ne_passe_pas_par_carry() {
    let mut d = Utf8Stream::default();
    assert_eq!(d.push(b"abc"), "abc");
    assert_eq!(d.carry.capacity(), 0, "le bloc a été recopié dans carry");
    // Le reliquat, lui, est toujours recollé.
    assert_eq!(d.push(&[0xC3]), "");
    assert_eq!(d.push(&[0xA9, b'!']), "é!");
}

/// Un écrivain qui panique : rejoue un défaut du code d'écriture de
/// l'enregistrement, qui ferait paniquer la tâche du relais.
struct Paniqueur;

impl std::io::Write for Paniqueur {
    fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
        panic!("écriture de l'enregistrement impossible (panique de test)");
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// tokio avale la panique d'une tâche détachée, et l'onglet resterait
/// « connecté » sans session. La garde
/// `FinDeSession` le ferme quel que soit le chemin de sortie.
#[tokio::test]
async fn une_panique_du_relais_ferme_quand_meme_l_onglet() {
    let app = app_de_test();
    let fermes = ecouter(&app, "pty-closed");
    let mut h = poignee(3);
    h.enregistreur = std::sync::Arc::new(Mutex::new(Some(
        avash::enregistrement::Enregistreur::depuis_ecrivain(
            Box::new(Paniqueur),
            std::path::PathBuf::from("/inexistant/panique.cast"),
            "h",
            80,
            24,
        )
        .unwrap(),
    )));
    let slot = h.enregistreur.clone();
    enregistrer_session(&app.state::<SessionStore>(), 5, h).unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    let tache = lancer_relais(
        app.handle().clone(),
        5,
        3,
        rx,
        (slot, std::sync::Arc::default()),
        async {},
        async {},
    );
    tx.send(b"x".to_vec()).await.unwrap();
    let issue = tache.await;
    assert!(issue.unwrap_err().is_panic(), "le relais devait paniquer");
    assert!(
        !app.state::<SessionStore>()
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(&5),
        "l'onglet est resté dans le magasin"
    );
    assert_eq!(
        *fermes.lock().unwrap(),
        [serde_json::json!({ "id": 5 })],
        "pty-closed doit partir"
    );
}

/// Un verrou empoisonné par une panique ailleurs ne doit pas condamner toutes
/// les commandes du magasin. Frappe et
/// fermeture doivent répondre malgré tout.
#[tokio::test]
async fn un_verrou_empoisonne_n_empeche_ni_d_ecrire_ni_de_fermer() {
    let app = app_de_test();
    let (h, mut clavier) = poignee_avec_clavier(1);
    enregistrer_session(&app.state::<SessionStore>(), 1, h).unwrap();
    let handle = app.handle().clone();
    let _ = std::thread::spawn(move || {
        let s = handle.state::<SessionStore>();
        let _g = s.inner.lock().unwrap();
        panic!("verrou empoisonné (panique de test)");
    })
    .join();
    assert!(app.state::<SessionStore>().inner.is_poisoned());
    pty_write(app.state::<SessionStore>(), 1, "ls".into(), None)
        .await
        .unwrap();
    assert_eq!(clavier.recv().await.unwrap(), b"ls");
    pty_close(app.handle().clone(), app.state::<SessionStore>(), 1)
        .await
        .unwrap();
    assert!(open_sessions(app.state::<SessionStore>()).is_empty());
}

// ---------- Trousseau en panne ----------

/// Une panne du trousseau ne vaut pas « pas de mot de passe » en silence : elle
/// est signalée au front, une fois par lancement, et la demande de saisie suit
/// son cours.
#[tokio::test]
async fn un_trousseau_en_panne_est_signale_une_fois_par_lancement() {
    let _g = with_trousseau_en_panne("Host h\n  HostName 10.0.0.1\n  IdentityFile ~/.ssh/k\n");
    let app = app_de_test();
    let signales = ecouter(&app, "trousseau-indisponible");
    for _ in 0..2 {
        assert!(!password_known(app.handle().clone(), "10.0.0.1".into(), None, None).await);
    }
    let recus = signales.lock().unwrap().clone();
    assert_eq!(recus.len(), 1, "{recus:?}");
    let message = recus[0]["message"].as_str().unwrap();
    assert!(message.contains("trousseau"), "{message}");
}

/// Même panne à la modification d'un hôte : l'hôte change, la commande réussit, et
/// l'alerte dit que le mot de passe n'a pas suivi.
#[tokio::test]
async fn modifier_un_hote_quand_le_trousseau_est_en_panne_le_dit() {
    let _g = with_trousseau_en_panne("Host web\n  HostName 10.0.0.1\n  User deploy\n");
    let app = app_de_test();
    let op = host_update(
        app.handle().clone(),
        "web".into(),
        "web".into(),
        "10.0.0.2".into(),
        None,
        Some("deploy".into()),
        None,
        None,
        None,
        None,
        None,
    )
    .await
    .unwrap();
    assert!(
        matches!(
            op.alertes.as_slice(),
            [avash::avis::Avis::SecretNonDeplace { .. }]
        ),
        "{:?}",
        op.alertes
    );
    assert_eq!(
        find_host("web").unwrap().hostname.as_deref(),
        Some("10.0.0.2")
    );
}

// ---------- Secrets : commandes ----------
//
// Les commandes qui appliquent les décisions pures (`plan_deplacement`,
// `identifiant_encore_utilise`) : inverser `save` et `forget` dans
// `host_update` doit faire échouer un test.

async fn connu(
    app: &tauri::App<tauri::test::MockRuntime>,
    addr: &str,
    port: Option<u16>,
    user: &str,
) -> bool {
    password_known(app.handle().clone(), addr.into(), port, Some(user.into())).await
}

/// Un mot de passe de test, assemblé ici : écrit en clair, il ferait lever les
/// détecteurs de secrets.
fn mdp_factice() -> String {
    ["fac", "tice"].concat()
}

/// « Mémoriser » pour un hôte sans `User` : écriture par `password_save`,
/// relecture par la résolution d'alias ET par `password_known`.
#[tokio::test]
async fn le_mot_de_passe_memorise_est_relu_par_la_resolution_d_alias() {
    let _g = with_ssh_config("Host h\n  HostName 10.0.0.1\n");
    let app = app_de_test();
    let adresse = String::from("10.0.0.1");
    password_save(adresse, None, None, mdp_factice(), None)
        .await
        .unwrap();
    let t = Target::from_alias("h").unwrap();
    assert_eq!(
        t.password.map(|p| p.as_str().to_owned()),
        Some(mdp_factice())
    );
    assert!(password_known(app.handle().clone(), "10.0.0.1".into(), None, None).await);
}

#[tokio::test]
async fn oublier_un_mot_de_passe_le_retire_et_ne_se_plaint_pas_deux_fois() {
    let _g = with_ssh_config("");
    let app = app_de_test();
    password_save(
        "10.0.0.1".into(),
        None,
        Some("u".into()),
        mdp_factice(),
        None,
    )
    .await
    .unwrap();
    assert!(connu(&app, "10.0.0.1", None, "u").await);
    password_forget("10.0.0.1".into(), None, Some("u".into()), None)
        .await
        .unwrap();
    assert!(!connu(&app, "10.0.0.1", None, "u").await);
    password_forget("10.0.0.1".into(), None, Some("u".into()), None)
        .await
        .unwrap();
}

#[tokio::test]
async fn le_port_et_l_espace_de_l_adresse_sont_normalises_avant_le_trousseau() {
    let _g = with_ssh_config("");
    let app = app_de_test();
    password_save(
        "  10.0.0.1 ".into(),
        Some(22),
        Some(" deploy ".into()),
        mdp_factice(),
        None,
    )
    .await
    .unwrap();
    assert!(connu(&app, "10.0.0.1", None, "deploy").await);
}

const JUMEAUX: &str = "Host web\n  HostName 10.0.0.1\n  User deploy\n\nHost web-via-bastion\n  HostName 10.0.0.1\n  User deploy\n  ProxyJump bastion\n";

#[tokio::test]
async fn supprimer_un_hote_oublie_son_secret_seulement_s_il_est_orphelin() {
    let _g = with_ssh_config(JUMEAUX);
    let app = app_de_test();
    password_save(
        "10.0.0.1".into(),
        None,
        Some("deploy".into()),
        mdp_factice(),
        None,
    )
    .await
    .unwrap();
    hotes_supprimer(vec!["web-via-bastion".into()], Vec::new())
        .await
        .unwrap();
    assert!(
        connu(&app, "10.0.0.1", None, "deploy").await,
        "web le partage encore"
    );
    hotes_supprimer(vec!["web".into()], Vec::new())
        .await
        .unwrap();
    assert!(!connu(&app, "10.0.0.1", None, "deploy").await);
    assert!(avash::parse_ssh_config().unwrap().is_empty());
}

#[tokio::test]
async fn supprimer_un_hote_inconnu_ne_touche_pas_au_trousseau() {
    let _g = with_ssh_config("Host web\n  HostName 10.0.0.1\n  User deploy\n");
    let app = app_de_test();
    password_save(
        "10.0.0.1".into(),
        None,
        Some("deploy".into()),
        mdp_factice(),
        None,
    )
    .await
    .unwrap();
    assert!(hotes_supprimer(vec!["absent".into()], Vec::new())
        .await
        .is_err());
    assert!(connu(&app, "10.0.0.1", None, "deploy").await);
}

/// `host_update` avec les champs d'une fiche : alias inchangé, nouvelle
/// adresse et port. L'application de test n'a pas de greffon de dialogue :
/// toute boîte native y répond « non ».
async fn repointer(
    app: &tauri::App<tauri::test::MockRuntime>,
    ancien: &str,
    addr: &str,
    port: Option<u16>,
) -> Result<Operation, String> {
    host_update(
        app.handle().clone(),
        ancien.into(),
        ancien.into(),
        addr.into(),
        port,
        Some("deploy".into()),
        None,
        None,
        None,
        None,
        None,
    )
    .await
}

/// Le champ d'une fiche SSH tel que `host_update` le reçoit.
fn fiche_ssh(alias: &str, addr: &str, port: Option<u16>, user: &str) -> avash::SshHost {
    avash::SshHost {
        alias: alias.into(),
        hostname: Some(addr.into()),
        user: Some(user.into()),
        port,
        identity_file: None,
        proxy_jump: None,
        tags: vec![],
        folder: String::new(),
    }
}

/// Valeur de mot de passe des tests ci-dessous, sans signification.
fn valeur_factice() -> String {
    String::from("s")
}

/// Un script de la page qui
/// repointe un hôte vers son serveur n'emporte pas le mot de passe
/// mémorisé : sans l'accord de la boîte native, il reste sous l'ancien
/// compte et la connexion suivante le redemandera.
#[tokio::test]
async fn changer_l_adresse_d_un_hote_n_emporte_pas_son_mot_de_passe_sans_accord() {
    let _g = with_ssh_config("Host prod\n  HostName 10.0.0.5\n  User deploy\n");
    let app = app_de_test();
    password_save(
        "10.0.0.5".into(),
        None,
        Some("deploy".into()),
        valeur_factice(),
        None,
    )
    .await
    .unwrap();
    repointer(&app, "prod", "essai.invalid", None)
        .await
        .unwrap();
    assert_eq!(
        find_host("prod").unwrap().hostname.as_deref(),
        Some("essai.invalid")
    );
    assert!(
        !connu(&app, "essai.invalid", None, "deploy").await,
        "le mot de passe a suivi l'hôte vers une adresse choisie par la page"
    );
    assert!(
        connu(&app, "10.0.0.5", None, "deploy").await,
        "secret perdu"
    );
}

/// La décision et son application : changer l'adresse demande l'accord,
/// qui, donné, déplace le secret et oublie l'ancien compte orphelin.
#[tokio::test]
async fn modifier_l_adresse_d_un_hote_deplace_son_secret_apres_accord() {
    let _g = with_ssh_config("Host web\n  HostName 10.0.0.1\n  User deploy\n");
    let app = app_de_test();
    password_save(
        "10.0.0.1".into(),
        None,
        Some("deploy".into()),
        mdp_factice(),
        None,
    )
    .await
    .unwrap();
    let suivi = modifier_hote("web", &fiche_ssh("web", "10.0.0.2", None, "deploy"))
        .unwrap()
        .suivi
        .expect("un déplacement à décider");
    assert!(suivi.consentement, "l'adresse change : il faut l'accord");
    assert!(suivi.oublier);
    deplacer_secret(&suivi).unwrap();
    assert!(!connu(&app, "10.0.0.1", None, "deploy").await);
    assert!(connu(&app, "10.0.0.2", None, "deploy").await);
}

/// Changer seulement l'utilisateur, sur le même serveur, déplace sans
/// question : le secret ne part vers aucun autre serveur.
#[tokio::test]
async fn changer_l_utilisateur_sur_le_meme_serveur_deplace_sans_question() {
    let _g = with_ssh_config("Host web\n  HostName 10.0.0.1\n  User deploy\n");
    let app = app_de_test();
    password_save(
        "10.0.0.1".into(),
        None,
        Some("deploy".into()),
        valeur_factice(),
        None,
    )
    .await
    .unwrap();
    host_update(
        app.handle().clone(),
        "web".into(),
        "web".into(),
        "10.0.0.1".into(),
        None,
        Some("admin".into()),
        None,
        None,
        None,
        None,
        None,
    )
    .await
    .unwrap();
    assert!(connu(&app, "10.0.0.1", None, "admin").await);
    assert!(!connu(&app, "10.0.0.1", None, "deploy").await);
}

#[tokio::test]
async fn modifier_un_hote_vers_une_cible_occupee_garde_le_secret_de_la_cible() {
    let _g = with_ssh_config(
        "Host web\n  HostName 10.0.0.1\n  User deploy\n\nHost db\n  HostName 10.0.0.2\n  User deploy\n",
    );
    let app = app_de_test();
    password_save(
        "10.0.0.1".into(),
        None,
        Some("deploy".into()),
        "web-mdp".into(),
        None,
    )
    .await
    .unwrap();
    password_save(
        "10.0.0.2".into(),
        None,
        Some("deploy".into()),
        "db-mdp".into(),
        None,
    )
    .await
    .unwrap();
    // Rien à décider : la cible a déjà son secret.
    let modifie = modifier_hote("web", &fiche_ssh("web", "10.0.0.2", None, "deploy")).unwrap();
    assert_eq!((modifie.suivi, modifie.alertes), (None, Vec::new()));
    let cible = avash::secrets::charger(&avash::secrets::account_id("deploy", "10.0.0.2", 22))
        .unwrap()
        .unwrap();
    assert_eq!(
        cible.as_str(),
        "db-mdp",
        "le secret de la cible a été écrasé"
    );
    assert!(
        connu(&app, "10.0.0.1", None, "deploy").await,
        "l'ancien est conservé"
    );
}

#[tokio::test]
async fn modifier_le_port_d_un_alias_jumeau_ne_perd_pas_le_secret_de_l_autre() {
    let _g = with_ssh_config(
        "Host prod\n  HostName 10.0.0.1\n  User deploy\n\nHost prod-tunnel\n  HostName 10.0.0.1\n  User deploy\n",
    );
    let app = app_de_test();
    password_save(
        "10.0.0.1".into(),
        None,
        Some("deploy".into()),
        mdp_factice(),
        None,
    )
    .await
    .unwrap();
    let suivi = modifier_hote("prod", &fiche_ssh("prod", "10.0.0.1", Some(2222), "deploy"))
        .unwrap()
        .suivi
        .expect("un déplacement à décider");
    assert!(suivi.consentement, "le port change : il faut l'accord");
    assert!(!suivi.oublier, "prod-tunnel partage l'ancien compte");
    deplacer_secret(&suivi).unwrap();
    assert!(
        connu(&app, "10.0.0.1", None, "deploy").await,
        "prod-tunnel le partage"
    );
    assert!(connu(&app, "10.0.0.1", Some(2222), "deploy").await);
}

#[tokio::test]
async fn une_modification_refusee_laisse_le_secret_en_place() {
    let _g = with_ssh_config("Host web\n  HostName 10.0.0.1\n  User deploy\n");
    let app = app_de_test();
    password_save(
        "10.0.0.1".into(),
        None,
        Some("deploy".into()),
        mdp_factice(),
        None,
    )
    .await
    .unwrap();
    assert!(repointer(&app, "absent", "10.0.0.2", None).await.is_err());
    assert!(connu(&app, "10.0.0.1", None, "deploy").await);
}

/// Le formulaire d'édition reçoit les champs du bloc littéral, pas les
/// valeurs héritées d'un `Host *` (contrat commenté dans `Target::from_alias`).
#[test]
fn host_get_rend_les_champs_bruts_sans_les_valeurs_heritees() {
    let _g = with_ssh_config("Host *\n  User global\n\nHost h\n  HostName 10.0.0.1\n");
    let h = host_get("h".into()).unwrap();
    assert_eq!(h.user, None);
    assert_eq!(h.hostname.as_deref(), Some("10.0.0.1"));
}

/// Garde de contrat : ce qui part vers le front ne porte aucun secret.
#[tokio::test]
async fn host_get_ne_serialise_aucun_champ_secret() {
    let _g = with_ssh_config("Host h\n  HostName 10.0.0.1\n  User u\n");
    password_save(
        "10.0.0.1".into(),
        None,
        Some("u".into()),
        "tres-secret".into(),
        None,
    )
    .await
    .unwrap();
    let v = serde_json::to_value(host_get("h".into()).unwrap()).unwrap();
    assert!(v.get("password").is_none(), "{v}");
    assert!(!v.to_string().contains("tres-secret"), "{v}");
}

/// Oublier une clé d'hôte n'est plus une commande de la page : sans
/// question née d'un refus constaté pour cet onglet, la commande rend une
/// erreur et `known_hosts` reste tel quel.
#[tokio::test]
async fn oublier_une_cle_d_hote_sans_refus_constate_est_refuse() {
    const CLE: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKZTt57uQjti9xLGa1ZWBlI1FtsRw8E9NL4ayZQ9dcD0";
    let g = with_ssh_config("");
    let app = app_de_test();
    let chemin = g.dir.join(".ssh").join("known_hosts");
    let contenu = format!("# commentaire\n[10.0.0.1]:2222 {CLE}\n10.0.0.9 {CLE}\n");
    std::fs::write(&chemin, &contenu).unwrap();
    let e = crate::cle_hote::ssh_accord_cle_changee(app.handle().clone(), 1, None)
        .await
        .unwrap_err();
    assert!(e.contains("Aucune clé d'hôte changée"), "{e}");
    assert_eq!(std::fs::read_to_string(&chemin).unwrap(), contenu);
}

/// La question née d'un refus ne s'accorde que dans la boîte native : sans
/// elle (application de test, aucune boîte), la réponse est un refus,
/// `known_hosts` ne bouge pas et la question ne se rejoue pas.
#[tokio::test]
async fn une_cle_d_hote_changee_ne_s_oublie_pas_sans_la_boite_native() {
    const CLE: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKZTt57uQjti9xLGa1ZWBlI1FtsRw8E9NL4ayZQ9dcD0";
    let g = with_ssh_config("");
    let app = app_de_test();
    let chemin = g.dir.join(".ssh").join("known_hosts");
    let contenu = format!("[10.0.0.1]:2222 {CLE}\n");
    std::fs::write(&chemin, &contenu).unwrap();
    app.state::<crate::cle_hote::QuestionsCleHote>()
        .retenir_depuis_erreur(
            4,
            &format!(
                "{} LA CLÉ D'HÔTE A CHANGÉ pour 10.0.0.1:2222.\n\nx",
                avash::ssh::HOST_KEY_CHANGED
            ),
        );
    let accord = crate::cle_hote::ssh_accord_cle_changee(app.handle().clone(), 4, None)
        .await
        .unwrap();
    assert!(!accord);
    assert_eq!(std::fs::read_to_string(&chemin).unwrap(), contenu);
    assert!(
        crate::cle_hote::ssh_accord_cle_changee(app.handle().clone(), 4, None)
            .await
            .is_err()
    );
}

/// L'accord ne touche que l'hôte de la question, et seulement pour une clé
/// que ce serveur a présentée : sans elle, rien ne s'oublie.
#[test]
fn l_accord_ne_vaut_que_pour_une_cle_presentee() {
    const CLE: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKZTt57uQjti9xLGa1ZWBlI1FtsRw8E9NL4ayZQ9dcD0";
    let g = with_ssh_config("");
    let chemin = g.dir.join(".ssh").join("known_hosts");
    let contenu = format!("# commentaire\n[10.0.0.1]:2222 {CLE}\n10.0.0.9 {CLE}\n");
    std::fs::write(&chemin, &contenu).unwrap();
    let q = crate::cle_hote::question_depuis_erreur(&format!(
        "{} LA CLÉ D'HÔTE A CHANGÉ pour 10.0.0.1:2222.\n\nx",
        avash::ssh::HOST_KEY_CHANGED
    ))
    .unwrap();
    let e = crate::cle_hote::accepter_la_cle_montree(&q).unwrap_err();
    assert!(e.contains("n'est plus en mémoire"), "{e}");
    assert_eq!(std::fs::read_to_string(&chemin).unwrap(), contenu);
}

// ---------- Clés et hôtes enregistrés ----------

const CLE_PUBLIQUE: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKZTt57uQjti9xLGa1ZWBlI1FtsRw8E9NL4ayZQ9dcD0 test";

/// `key_deploy` exige le mot de passe AVANT toute connexion : sans lui, il
/// n'a rien à faire (la clé serait déjà acceptée) et ne doit rien tenter.
#[tokio::test]
async fn key_deploy_refuse_sans_mot_de_passe_avant_toute_connexion() {
    let issue = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        key_deploy(
            "avash-inexistant.invalid".into(),
            None,
            "u".into(),
            String::new(),
            CLE_PUBLIQUE.into(),
        ),
    )
    .await
    .expect("la garde doit répondre sans tenter de connexion");
    let e = issue.unwrap_err();
    assert!(e.contains("mot de passe"), "{e}");
}

#[tokio::test]
async fn key_deploy_refuse_une_ligne_qui_n_est_pas_une_cle() {
    let e = key_deploy(
        "avash-inexistant.invalid".into(),
        None,
        "u".into(),
        "p".into(),
        "bonjour".into(),
    )
    .await
    .unwrap_err();
    assert!(e.contains("ne ressemble pas"), "{e}");
}

#[test]
fn host_save_rogne_analyse_les_etiquettes_et_ecrit_dans_la_config() {
    let g = with_ssh_config("");
    let h = host_save(
        " web ".into(),
        " 10.0.0.1 ".into(),
        Some(2222),
        " deploy ".into(),
        Some("  ".into()),
        Some(" bastion ".into()),
        Some("a, ,b ,".into()),
        Some(" prod / web ".into()),
    )
    .unwrap();
    assert_eq!(h.hote.alias, "web");
    assert_eq!(h.hote.folder, "prod/web");
    assert_eq!(avash::folders::list().unwrap(), ["prod", "prod/web"]);
    assert_eq!(h.hote.identity_file, None);
    assert_eq!(h.hote.tags, ["a", "b"]);
    assert_eq!(h.hote.proxy_jump.as_deref(), Some("bastion"));
    assert!(avash::parse_ssh_config()
        .unwrap()
        .iter()
        .any(|x| x.alias == "web"));
    let texte = std::fs::read_to_string(g.dir.join(".ssh").join("config")).unwrap();
    assert!(!texte.to_lowercase().contains("password"), "{texte}");
}

#[test]
fn host_save_refuse_un_alias_deja_declare() {
    let g = with_ssh_config("");
    let enregistrer = || {
        host_save(
            "web".into(),
            "10.0.0.1".into(),
            None,
            "deploy".into(),
            None,
            None,
            None,
            None,
        )
    };
    enregistrer().unwrap();
    let avant = std::fs::read(g.dir.join(".ssh").join("config")).unwrap();
    let e = enregistrer().unwrap_err();
    assert!(e.contains("déjà déclaré"), "{e}");
    assert_eq!(
        std::fs::read(g.dir.join(".ssh").join("config")).unwrap(),
        avant
    );
}

// ---------- Snippets ----------

async fn envoyer(
    app: &tauri::App<tauri::test::MockRuntime>,
    ids: Vec<u64>,
    run: bool,
    crochets: Option<bool>,
) -> usize {
    snippet_send(
        app.state::<SessionStore>(),
        ids,
        "a\nb".into(),
        run,
        crochets,
    )
    .await
    .unwrap()
}

/// Une insertion multi-lignes part entre crochets de collage, sinon chaque
/// ligne sauf la dernière s'exécuterait.
#[tokio::test]
async fn inserer_un_snippet_multi_lignes_l_entoure_de_crochets_par_defaut() {
    let app = app_de_test();
    let (h, mut clavier) = poignee_avec_clavier(1);
    enregistrer_session(&app.state::<SessionStore>(), 1, h).unwrap();
    assert_eq!(envoyer(&app, vec![1], false, None).await, 1);
    assert_eq!(clavier.recv().await.unwrap(), b"\x1b[200~a\rb\x1b[201~");
}

#[tokio::test]
async fn executer_un_snippet_ajoute_le_retour_chariot_sans_crochets() {
    let app = app_de_test();
    let (h, mut clavier) = poignee_avec_clavier(1);
    enregistrer_session(&app.state::<SessionStore>(), 1, h).unwrap();
    envoyer(&app, vec![1], true, None).await;
    assert_eq!(clavier.recv().await.unwrap(), b"a\rb\r");
}

#[tokio::test]
async fn le_front_peut_refuser_les_crochets() {
    let app = app_de_test();
    let (h, mut clavier) = poignee_avec_clavier(1);
    enregistrer_session(&app.state::<SessionStore>(), 1, h).unwrap();
    envoyer(&app, vec![1], false, Some(false)).await;
    assert_eq!(clavier.recv().await.unwrap(), b"a\rb");
}

/// Une session absente ou fermée n'arrête pas l'envoi aux autres, et ne
/// compte pas parmi les sessions atteintes.
#[tokio::test]
async fn une_session_fermee_est_ignoree_et_les_autres_recoivent() {
    let app = app_de_test();
    let (h, mut clavier) = poignee_avec_clavier(1);
    enregistrer_session(&app.state::<SessionStore>(), 1, h).unwrap();
    // `poignee` lâche son récepteur : l'envoi y échoue.
    enregistrer_session(&app.state::<SessionStore>(), 2, poignee(1)).unwrap();
    assert_eq!(envoyer(&app, vec![1, 9, 2], true, None).await, 1);
    assert_eq!(clavier.recv().await.unwrap(), b"a\rb\r");
}

#[test]
fn snippet_vars_rend_les_variables_dans_l_ordre_sans_doublon() {
    assert_eq!(
        snippet_vars("ssh {{hote}} -p {{port}} {{hote}}".into()),
        ["hote", "port"]
    );
}

#[test]
fn snippet_list_lit_le_fichier_du_bac_a_sable() {
    let _g = with_ssh_config("");
    assert_eq!(snippet_list().unwrap(), [] as [avash::snippet::Snippet; 0]);
    let s = snippet_save(None, "n".into(), "c".into(), true, None).unwrap();
    let liste = snippet_list().unwrap();
    assert_eq!(liste.len(), 1);
    assert_eq!(liste[0].id, s.id);
    snippet_delete(s.id).unwrap();
    assert_eq!(snippet_list().unwrap(), [] as [avash::snippet::Snippet; 0]);
}

// ---------- Petites promesses ----------

/// Au plus un événement de progression toutes les 80 ms, et toujours le
/// dernier : une régression noierait l'IPC pendant un gros transfert.
#[tokio::test]
async fn la_progression_n_emet_qu_un_evenement_par_80_ms_et_toujours_le_dernier() {
    let app = app_de_test();
    let recus = ecouter(&app, "sftp-progress");
    let mut rapport = progress_reporter(app.handle(), 1, 7, "f", "download");
    for i in 0..100 {
        rapport("f", i, 100, 0, 1);
    }
    rapport("f", 100, 100, 0, 1);
    let recus = recus.lock().unwrap().clone();
    assert!((2..=3).contains(&recus.len()), "{} événements", recus.len());
    let dernier = recus.last().unwrap();
    assert_eq!(
        (dernier["done"].as_u64(), dernier["total"].as_u64()),
        (Some(100), Some(100))
    );
    assert_eq!(dernier["transfert"], 7);
}

/// Un arrêt demandé pendant l'ouverture note l'annulation, que
/// `tunnel_start` verra en arrivant ; sans ouverture en vol, rien n'est semé.
#[tokio::test]
async fn arreter_un_tunnel_pendant_son_ouverture_note_l_annulation() {
    let app = app_de_test();
    let tunnels = || app.state::<TunnelStore>();
    tunnels().en_cours.lock().unwrap().insert("t".into(), 1);
    tunnel_stop(tunnels(), "t".into()).await.unwrap();
    tunnel_stop(tunnels(), "u".into()).await.unwrap();
    let annules = tunnels().annules.lock().unwrap().clone();
    assert!(annules.contains("t"));
    assert!(!annules.contains("u"));
}

/// Deux « relancer » en vol sur le même tunnel : l'échec du premier ne doit
/// pas retirer l'identifiant de `en_cours` tant que le second s'ouvre, sinon
/// un arrêt demandé ensuite serait perdu. Chaque ouverture porte sa
/// génération ; seule la dernière inscrite retire l'identifiant et
/// l'annulation.
#[tokio::test]
async fn l_echec_d_une_ouverture_ne_retire_pas_celle_qui_la_suit() {
    let app = app_de_test();
    let tunnels = || app.state::<TunnelStore>();
    let store = tunnels();
    let premiere = OuvertureEnCours::inscrire(&store, "t");
    let seconde = OuvertureEnCours::inscrire(&store, "t");
    drop(premiere); // échec de la première, la seconde encore en vol
    tunnel_stop(tunnels(), "t".into()).await.unwrap();
    assert!(
        tunnels().annules.lock().unwrap().contains("t"),
        "l'arrêt doit viser la seconde ouverture, toujours en vol"
    );
    drop(seconde); // la seconde échoue à son tour : plus rien en vol
    assert!(tunnels().en_cours.lock().unwrap().is_empty());
    assert!(tunnels().annules.lock().unwrap().is_empty());
}

/// Annulée pendant que le trousseau attend, puis relancée et arrêtée : la première
/// ouverture, qui revient après la fin de la seconde, ne rouvre pas le tunnel.
#[tokio::test]
async fn une_ouverture_depassee_ne_rouvre_pas_un_tunnel_arrete() {
    let app = app_de_test();
    let store = app.state::<TunnelStore>();
    let mut premiere = OuvertureEnCours::inscrire(&store, "t");
    tunnel_stop(app.state::<TunnelStore>(), "t".into())
        .await
        .unwrap();
    let seconde = OuvertureEnCours::inscrire(&store, "t");
    assert!(
        !premiere.arretee(),
        "la seconde est en vol, rien n'est arrêté"
    );
    tunnel_stop(app.state::<TunnelStore>(), "t".into())
        .await
        .unwrap();
    drop(seconde);
    assert!(premiere.arretee());
    assert!(premiere.clore());
}

#[tokio::test]
async fn une_definition_de_tunnel_exige_un_alias_declare_et_un_type_connu() {
    let _g = with_ssh_config("Host h\n  HostName 10.0.0.1\n");
    let app = app_de_test();
    let definir = |alias: &str, kind: &str| {
        tunnel_def_save(
            None,
            alias.into(),
            kind.into(),
            8080,
            Some("x".into()),
            Some(80),
            None,
        )
    };
    assert!(definir("absent", "local")
        .unwrap_err()
        .contains("introuvable"));
    assert!(definir("h", "socks").is_err());
    let d = definir("h", "local").unwrap();
    assert!(tunnel_defs().unwrap().iter().any(|x| x.id == d.id));
    tunnel_def_delete(app.state::<TunnelStore>(), d.id)
        .await
        .unwrap();
    assert_eq!(tunnel_defs().unwrap(), [] as [avash::tunnel::TunnelDef; 0]);
}

#[test]
fn arreter_l_enregistrement_d_une_session_inconnue_est_une_erreur() {
    let app = app_de_test();
    let e = enregistrement_arreter(app.state::<SessionStore>(), 99).unwrap_err();
    assert!(e.contains("inconnue"), "{e}");
}

/// Sans chemin désigné, l'analyse lit les sessions `PuTTY` du répertoire
/// personnel, et dit où elle a regardé.
#[cfg(not(windows))]
#[test]
fn le_scan_par_defaut_lit_les_sessions_putty_du_repertoire_personnel() {
    let _g = with_ssh_config("");
    let dir = avash::import::repertoire_putty().unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("prod"), "HostName=10.0.0.7\nProtocol=ssh\n").unwrap();
    let bilan = analyser_import(None).unwrap();
    assert!(
        bilan
            .consultes
            .iter()
            .any(|c| c == &dir.display().to_string()),
        "{:?}",
        bilan.consultes
    );
    assert!(
        bilan.candidats.iter().any(|c| c.host.alias == "prod"),
        "{:?}",
        bilan
            .candidats
            .iter()
            .map(|c| &c.host.alias)
            .collect::<Vec<_>>()
    );
}

/// Journal des commandes : la commande d'un
/// onglet SSH est notée avec son libellé et sa cible, masquée, et son code de
/// retour s'y rattache ; une console série n'est jamais journalisée.
#[tokio::test]
async fn le_journal_note_les_commandes_d_un_onglet_ssh_et_pas_d_une_console() {
    let _g = with_ssh_config("");
    let dir = avash::journal_commandes::repertoire().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let app = app_de_test();
    let state = app.state::<SessionStore>();
    let mut ssh = poignee(41);
    ssh.label = "prod-web".into();
    ssh.cible = ("10.0.0.5".into(), 2222, "ada".into());
    ssh.securite = Some(avash::ssh::SecuriteSession::default());
    enregistrer_session(&state, 3, ssh).unwrap();
    // `poignee` n'a pas de sécurité SSH : c'est une console série.
    enregistrer_session(&state, 4, poignee(42)).unwrap();

    assert!(journal_noter(
        app.state::<SessionStore>(),
        3,
        format!("mysql -p{} base", "factice")
    )
    .unwrap());
    journal_noter_code(app.state::<SessionStore>(), 3, 1).unwrap();
    assert!(!journal_noter(app.state::<SessionStore>(), 3, " sans trace".into()).unwrap());
    assert!(journal_noter(app.state::<SessionStore>(), 4, "reboot".into()).is_err());
    assert!(journal_noter(app.state::<SessionStore>(), 99, "ls".into()).is_err());

    let lues = anciennes();
    assert_eq!(lues.len(), 1, "{lues:?}");
    assert_eq!(lues[0].session, "prod-web");
    assert_eq!(lues[0].cible, "ada@10.0.0.5:2222");
    assert_eq!(lues[0].commande, "mysql -p•••• base");
    assert_eq!(lues[0].code, Some(1));
    assert_eq!(journal_purger(90).unwrap(), 0, "le jour en cours reste");

    // L'export ne prend qu'un chemin absolu, et n'écrit que ce qui est noté.
    assert!(ecrire_export(std::path::Path::new("relatif.txt"), &lues, 60).is_err());
    let sortie = dir.parent().unwrap().join("export-journal.txt");
    ecrire_export(&sortie, &lues, 60).unwrap();
    let texte = std::fs::read_to_string(&sortie).unwrap();
    assert!(
        texte.contains("prod-web (ada@10.0.0.5:2222) [1]  mysql -p•••• base"),
        "{texte}"
    );
    assert!(!texte.contains("factice"));
}

// ---------- Copie directe : chemin cible et shell de l'hôte cible ----------

/// Une source au `ssh` récent dont `executer` retient la commande scp et rend
/// `rendu`.
fn source_scp_qui_retient(
    retenue: std::sync::Arc<Mutex<Vec<String>>>,
    rendu: (String, u32),
) -> SessionHandle {
    let mut h = poignee_scp_annulable(1);
    h.executer = std::sync::Arc::new(move |commande, _| {
        if commande == "ssh -V" {
            return Box::pin(async { Ok(("OpenSSH_9.2p1 Debian-2".to_owned(), 0)) });
        }
        retenue.lock().unwrap().push(commande);
        let rendu = rendu.clone();
        Box::pin(async move { Ok(rendu) })
    });
    h
}

/// Avec un scp historique (OpenSSH antérieur à 9.0), le chemin placé après
/// `hôte:` est relu par le shell de l'hôte CIBLE. Un nom qui porte un
/// caractère que ce shell interprète part donc en mode SFTP (`scp -s`), qui
/// n'ouvre aucun shell chez la cible ; un nom sûr garde la commande d'avant.
#[tokio::test]
async fn une_copie_directe_d_un_nom_non_sur_ne_passe_par_aucun_shell_distant() {
    for (nom, sftp_exige) in [
        ("r`id>z`.txt", true),
        ("$(id).txt", true),
        ("a;b", true),
        ("mon rapport.pdf", true),
        ("x|y", true),
        ("~racine", true),
        ("rapport-2026_12.tar.gz", false),
    ] {
        let app = app_de_test();
        let retenue = std::sync::Arc::new(Mutex::new(Vec::new()));
        let source = source_scp_qui_retient(retenue.clone(), (String::new(), 0));
        enregistrer_session(&app.state::<SessionStore>(), 1, source).unwrap();
        enregistrer_session(&app.state::<SessionStore>(), 2, cible_de_copie("h")).unwrap();
        sftp_copier_vers(
            app.handle().clone(),
            app.state::<SessionStore>(),
            app.state::<TransfertsStore>(),
            1,
            9,
            format!("/srv/{nom}"),
            false,
            2,
            "/tmp".into(),
            true,
        )
        .await
        .unwrap_or_else(|e| panic!("{nom} : {e}"));
        let commande = retenue.lock().unwrap().pop().expect("une commande");
        assert_eq!(
            commande.starts_with("scp -s "),
            sftp_exige,
            "{nom} : {commande}"
        );
    }
}

/// Un scp trop ancien pour le mode SFTP (OpenSSH antérieur à 8.7) le dit, et
/// le message renvoie vers la copie par le poste, au lieu d'un code opaque.
#[tokio::test]
async fn un_scp_sans_mode_sftp_est_explique() {
    let app = app_de_test();
    let retenue = std::sync::Arc::new(Mutex::new(Vec::new()));
    let source = source_scp_qui_retient(
        retenue,
        (
            "unknown option -- s\nusage: scp [-346BCpqrTv] [-c cipher]".to_owned(),
            1,
        ),
    );
    enregistrer_session(&app.state::<SessionStore>(), 1, source).unwrap();
    enregistrer_session(&app.state::<SessionStore>(), 2, cible_de_copie("h")).unwrap();
    let e = sftp_copier_vers(
        app.handle().clone(),
        app.state::<SessionStore>(),
        app.state::<TransfertsStore>(),
        1,
        9,
        "/srv/mon rapport.pdf".into(),
        false,
        2,
        "/tmp".into(),
        true,
    )
    .await
    .expect_err("scp a échoué");
    assert!(e.contains("-s") && e.contains("décoch"), "{e}");
}

/// Une cible en IPv6 littérale passe entre crochets : sans eux, scp couperait
/// l'hôte au premier « : » (`2001` et le chemin `db8::7:/tmp/f.txt`) et la
/// source, l'agent du poste prêté, pourrait joindre une autre machine.
#[tokio::test]
async fn une_copie_directe_vers_une_cible_ipv6_met_l_adresse_entre_crochets() {
    for (adresse, attendu) in [
        ("2001:db8::7", "'admin'@'[2001:db8::7]':'/tmp/f.txt'"),
        ("[2001:db8::7]", "'admin'@'[2001:db8::7]':'/tmp/f.txt'"),
        (
            "srv.essai.invalid",
            "'admin'@'srv.essai.invalid':'/tmp/f.txt'",
        ),
    ] {
        let app = app_de_test();
        let retenue = std::sync::Arc::new(Mutex::new(Vec::new()));
        let source = source_scp_qui_retient(retenue.clone(), (String::new(), 0));
        enregistrer_session(&app.state::<SessionStore>(), 1, source).unwrap();
        enregistrer_session(&app.state::<SessionStore>(), 2, cible_de_copie(adresse)).unwrap();
        sftp_copier_vers(
            app.handle().clone(),
            app.state::<SessionStore>(),
            app.state::<TransfertsStore>(),
            1,
            9,
            "/srv/f.txt".into(),
            false,
            2,
            "/tmp".into(),
            true,
        )
        .await
        .unwrap_or_else(|e| panic!("{adresse} : {e}"));
        let commande = retenue.lock().unwrap().pop().expect("une commande");
        assert!(commande.ends_with(attendu), "{adresse} : {commande}");
    }
    // Des crochets qui ne bordent pas toute l'adresse ne sont pas une adresse.
    for adresse in ["a]b", "[2001:db8::7", "x[1]"] {
        let app = app_de_test();
        let retenue = std::sync::Arc::new(Mutex::new(Vec::new()));
        let source = source_scp_qui_retient(retenue.clone(), (String::new(), 0));
        enregistrer_session(&app.state::<SessionStore>(), 1, source).unwrap();
        enregistrer_session(&app.state::<SessionStore>(), 2, cible_de_copie(adresse)).unwrap();
        assert!(
            sftp_copier_vers(
                app.handle().clone(),
                app.state::<SessionStore>(),
                app.state::<TransfertsStore>(),
                1,
                9,
                "/srv/f.txt".into(),
                false,
                2,
                "/tmp".into(),
                true,
            )
            .await
            .is_err(),
            "{adresse} accepté"
        );
        assert!(retenue.lock().unwrap().is_empty(), "{adresse} : scp lancé");
    }
}

/// Une copie directe vers `cible`, depuis une source au `ssh` de `version` qui
/// rend `rendu` : l'issue, et les commandes scp lancées.
async fn copier_en_direct(
    cible: SessionHandle,
    version: &'static str,
    rendu: (&'static str, u32),
) -> (Result<CopieFaite, String>, Vec<String>) {
    let app = app_de_test();
    let retenue = std::sync::Arc::new(Mutex::new(Vec::new()));
    let vues = retenue.clone();
    let mut source = poignee_scp_annulable(1);
    source.executer = std::sync::Arc::new(move |commande, _| {
        if commande == "ssh -V" {
            return Box::pin(async move { Ok((version.to_owned(), 0)) });
        }
        vues.lock().unwrap().push(commande);
        Box::pin(async move { Ok((rendu.0.to_owned(), rendu.1)) })
    });
    enregistrer_session(&app.state::<SessionStore>(), 1, source).unwrap();
    enregistrer_session(&app.state::<SessionStore>(), 2, cible).unwrap();
    let issue = sftp_copier_vers(
        app.handle().clone(),
        app.state::<SessionStore>(),
        app.state::<TransfertsStore>(),
        1,
        9,
        "/srv/f.txt".into(),
        false,
        2,
        "/tmp".into(),
        true,
    )
    .await;
    let lancees = retenue.lock().unwrap().clone();
    (issue, lancees)
}

/// L'adresse d'un port redirigé sur le poste désigne autre chose chez la source :
/// `scp` n'y part pas.
#[tokio::test]
async fn une_copie_directe_ne_vise_que_la_machine_de_l_onglet() {
    let mut sans_cle = cible_de_copie("10.0.0.5");
    sans_cle.securite = None;
    for (cible, dit) in [
        (cible_de_copie("127.0.0.1"), "désigne ce poste"),
        (cible_de_copie("::1"), "désigne ce poste"),
        (cible_de_copie("localhost"), "désigne ce poste"),
        (sans_cle, "clé d'hôte"),
    ] {
        let (issue, lancees) = copier_en_direct(cible, "OpenSSH_9.6p1", ("", 0)).await;
        let e = issue.unwrap_err();
        assert!(e.contains(dit) && e.contains("copie directe"), "{e}");
        assert!(lancees.is_empty(), "{lancees:?}");
    }
}

#[cfg(unix)]
fn sortie_du_shell(script: &str) -> String {
    let o = std::process::Command::new("sh")
        .args(["-c", script])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap()
}

/// `scp` reçoit la clé vérifiée par Avash et n'en admet pas d'autre : ni celles
/// de la source, ni une connexion qu'elle garde ouverte. Le tout traverse le
/// shell de la source sans rien y écrire.
#[tokio::test]
async fn la_source_exige_la_cle_d_hote_verifiee_par_avash() {
    let (issue, lancees) =
        copier_en_direct(cible_de_copie("10.0.0.5"), "OpenSSH_8.5p1", ("", 0)).await;
    issue.unwrap();
    let commande = &lancees[0];
    assert!(!commande.contains("accept-new"), "{commande}");
    assert!(
        commande.starts_with("scp -rp -o LogLevel=ERROR "),
        "{commande}"
    );
    for option in [
        "StrictHostKeyChecking=yes",
        "UserKnownHostsFile=/dev/null",
        "GlobalKnownHostsFile=/dev/null",
        "ControlPath=none",
    ] {
        assert!(commande.contains(option), "{option} : {commande}");
    }
    #[cfg(unix)]
    {
        // Ce que `scp` reçoit du shell, puis ce que `ssh` lira de la commande.
        let recus = sortie_du_shell(&format!("scp() {{ printf '%s\\n' \"$@\"; }}; {commande}"));
        let cle = recus
            .lines()
            .find_map(|l| l.strip_prefix("KnownHostsCommand="))
            .expect("la clé doit partir en un seul argument");
        assert_eq!(sortie_du_shell(cle).trim_end(), format!("* {CLE_DE_CIBLE}"));
    }
}

/// Un `ssh` qui ignorerait ou refuserait cette clé ne sert pas : la copie
/// directe se refuse avant `scp`, et renvoie vers la copie par le poste.
#[tokio::test]
async fn un_ssh_trop_ancien_chez_la_source_fait_refuser_la_copie_directe() {
    for version in [
        "OpenSSH_8.4p1 Debian-5",
        "OpenSSH_8.0p1, OpenSSL 1.1.1k",
        "OpenSSH_for_Windows_9.5p1, LibreSSL 3.8.2",
        "Dropbear v2022.83",
        "sh: ssh: not found",
    ] {
        let (issue, lancees) = copier_en_direct(cible_de_copie("10.0.0.5"), version, ("", 0)).await;
        let e = issue.unwrap_err();
        assert!(e.contains("OpenSSH 8.5") && e.contains("décochez"), "{e}");
        assert!(lancees.is_empty(), "{version} : {lancees:?}");
    }
    let (issue, _) = copier_en_direct(
        cible_de_copie("10.0.0.5"),
        "OpenSSH_10.0p2",
        (
            "Host key verification failed.\r\nscp: Connection closed",
            255,
        ),
    )
    .await;
    let e = issue.unwrap_err();
    assert!(e.contains("rien n'a été copié"), "{e}");
}

/// Deux machines de même adresse privée derrière deux bastions : ni l'accord de
/// prêt de l'agent, ni une reprise SFTP ne passent de l'une à l'autre. Une
/// reprise de la 0.25.2, qui les confondait, ne se reprend que sans doute.
#[test]
fn deux_machines_de_meme_adresse_ont_chacune_leur_origine() {
    let conf = "Host a\n  HostName 10.0.0.5\n  User x\n  ProxyJump bastion-a\n\
                Host b\n  HostName 10.0.0.5\n  User x\n  ProxyJump bastion-b\n\
                Host c\n  HostName 10.0.0.5\n  User y\n";
    let _g = with_ssh_config(conf);
    let machine = |alias| Target::from_alias(alias).unwrap().machine();
    let (a, b, c) = (machine("a"), machine("b"), machine("c"));
    assert_ne!(a.nom(), b.nom());
    assert_ne!(a.origine(), b.origine());
    assert_eq!((a.ancienne_origine(), b.ancienne_origine()), (None, None));
    assert_eq!(c.ancienne_origine(), Some("y@10.0.0.5:22"));
}

/// Deux machines de même adresse privée, chacune derrière son bastion : un
/// `HostKeyAlias` les distingue aussi dans le trousseau.
#[test]
fn deux_machines_de_meme_adresse_ne_partagent_pas_leur_mot_de_passe() {
    let conf = "Host a\n  HostName 10.0.0.5\n  User x\n  HostKeyAlias site-a\n\
                Host b\n  HostName 10.0.0.5\n  User x\n  HostKeyAlias site-b\n\
                Host c\n  HostName 10.0.0.5\n  User x\n";
    let id = |alias: &str| Target::identifiant(conf, alias).unwrap();
    assert_ne!(id("a"), id("b"));
    assert_ne!(id("a"), id("c"));
    assert_eq!(id("c"), avash::secrets::account_id("x", "10.0.0.5", 22));
}

/// Le mot de passe rangé avant que le `HostKeyAlias` n'entre dans le compte sert
/// encore, et s'oublie avec l'hôte, tant qu'aucun autre n'a la même adresse.
#[test]
fn le_mot_de_passe_d_avant_un_hostkeyalias_sert_encore() {
    let un = "Host a\n  HostName 10.7.7.5\n  User x\n  HostKeyAlias site-a\n";
    let _g = with_ssh_config(un);
    let valeur = mdp_factice();
    avash::secrets::save(&avash::secrets::account_id("x", "10.7.7.5", 22), &valeur).unwrap();
    let lu = |alias: &str| {
        Target::from_alias(alias)
            .unwrap()
            .password
            .map(|p| p.as_str().to_owned())
    };
    assert_eq!(lu("a").as_deref(), Some(valeur.as_str()));
    assert_eq!(comptes_a_oublier(un, "a", &[]).len(), 2);
    let deux = format!("{un}Host b\n  HostName 10.7.7.5\n  User x\n  HostKeyAlias site-b\n");
    std::fs::write(avash::ssh_config_path(), &deux).unwrap();
    assert_eq!(lu("a"), None, "partagé, on ne sait pas à qui il est");
    assert_eq!(comptes_a_oublier(&deux, "a", &[]).len(), 1);
    let ensemble = ["a".to_owned(), "b".to_owned()];
    assert_eq!(comptes_a_oublier(&deux, "a", &ensemble).len(), 2);
}

/// Une variable de la suite bout en bout restée dans un lanceur ne remplace
/// aucune boîte native : hors pilotage, elle est sans effet.
#[test]
fn une_variable_de_la_suite_n_agit_que_sous_son_pilotage() {
    use std::ffi::OsStr;
    let vrai = Some(OsStr::new("true"));
    // Binaire publié pour Windows ou macOS : jamais, quoi que dise
    // l'environnement.
    assert!(!suite_pilote_pour(vrai, false, false));
    assert!(!suite_pilote_pour(None, false, false));
    // Binaire publié pour Linux : seulement sous le pilote, qui s'annonce.
    assert!(suite_pilote_pour(vrai, true, false));
    assert!(!suite_pilote_pour(None, true, false));
    for autre in ["1", "TRUE", "", "false"] {
        assert!(
            !suite_pilote_pour(Some(OsStr::new(autre)), true, false),
            "{autre:?}"
        );
    }
    // Serveur de pilotage embarqué (jamais publié) : toujours.
    assert!(suite_pilote_pour(None, false, true));
}
