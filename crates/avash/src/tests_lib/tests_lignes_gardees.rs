//! Ce que l'utilisateur a écrit à la main dans `~/.ssh/config` survit à une
//! édition, un rangement ou une suppression faits depuis Avash.
use super::*;

/// Écrit `contenu` comme `~/.ssh/config` du foyer d'essai.
fn poser_config(contenu: &str) -> std::path::PathBuf {
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, contenu).unwrap();
    path
}

fn lire(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// La fiche de `alias` telle qu'Avash l'ouvre, avec une étiquette de plus.
fn fiche_etiquetee(contenu: &str, alias: &str) -> SshHost {
    let mut h = parse_config_str(contenu)
        .into_iter()
        .find(|h| h.alias == alias)
        .unwrap();
    h.tags.push("neuf".into());
    h
}

/// OpenSSH essaie toutes les clés d'un hôte : la fiche n'en montre qu'une, les
/// autres restent.
#[test]
fn editer_un_hote_garde_ses_autres_cles() {
    let _h = crate::testutil::temp_home();
    let avant = "Host web\n    HostName 192.0.2.1\n    IdentityFile ~/.ssh/a\n    IdentityFile ~/.ssh/b\n    IdentityFile ~/.ssh/c\n";
    let path = poser_config(avant);
    update_host("web", &fiche_etiquetee(avant, "web")).unwrap();
    let apres = lire(&path);
    let cles: Vec<&str> = apres
        .lines()
        .filter_map(|l| l.trim().strip_prefix("IdentityFile "))
        .collect();
    assert_eq!(cles, ["~/.ssh/a", "~/.ssh/b", "~/.ssh/c"], "{apres}");
}

/// Un `Include` écrit sous un hôte amène d'autres hôtes : le supprimer avec
/// lui les ferait tous disparaître.
#[test]
fn supprimer_un_hote_n_emporte_pas_un_include() {
    let _h = crate::testutil::temp_home();
    for include in ["Include conf.d/*", "    Include conf.d/*"] {
        let avant = format!("Host principal\n    HostName 192.0.2.1\n\n{include}\n");
        let path = poser_config(&avant);
        let e = remove_host("principal").unwrap_err().to_string();
        assert!(e.contains("Include conf.d/*"), "{e}");
        assert!(e.contains("principal"), "{e}");
        assert_eq!(lire(&path), avant);
    }
}

/// Même perte par les réglages d'un dossier supprimé.
#[test]
fn oublier_un_dossier_n_emporte_pas_un_include() {
    let _h = crate::testutil::temp_home();
    let path = poser_config("Host web\n    HostName 192.0.2.1\n    #Folder: prod\n");
    reglages_dossier::regler_at(&path, "prod", "ops", "", "").unwrap();
    let mut avant = lire(&path);
    avant.push_str("\nInclude conf.d/*\n");
    std::fs::write(&path, &avant).unwrap();
    let ailleurs = path.with_file_name("rdp.yaml");
    let registre = path.with_file_name("folders.yaml");
    let e = folders::delete_core(&path, &ailleurs, &registre, "prod").unwrap_err();
    assert!(format!("{e:#}").contains("Include conf.d/*"), "{e:#}");
    assert_eq!(lire(&path), avant);
    let e = reglages_dossier::oublier_at(&path, "prod").unwrap_err();
    assert!(format!("{e:#}").contains("Include conf.d/*"), "{e:#}");
    assert_eq!(lire(&path), avant);
}

/// Le commentaire qui annonce l'hôte suivant n'entre pas dans le bloc rangé, et
/// ne part donc pas avec lui.
#[test]
fn ranger_puis_supprimer_garde_le_commentaire_du_bloc_suivant() {
    let _h = crate::testutil::temp_home();
    let path = poser_config(
        "Host a\n    HostName 192.0.2.1\n\n# Staging\nHost staging\n    HostName 192.0.2.2\n",
    );
    set_host_folder("a", "prod").unwrap();
    let range = lire(&path);
    assert!(
        range.contains("    HostName 192.0.2.1\n    #Folder: prod\n\n# Staging\nHost staging\n"),
        "{range}"
    );
    remove_host("a").unwrap();
    assert_eq!(
        lire(&path),
        "# Staging\nHost staging\n    HostName 192.0.2.2\n"
    );
}

/// OpenSSH fusionne les blocs d'un même nom : l'édition du premier ne touche
/// pas aux valeurs du second, qui suit le nom et le dossier.
#[test]
fn editer_un_hote_declare_deux_fois_garde_le_second_bloc() {
    let _h = crate::testutil::temp_home();
    let avant = "Host web\n    HostName 192.0.2.1\n\nHost autre\n    HostName 192.0.2.9\n\nHost web # suite\n    Port 2222\n    User ops\n";
    let path = poser_config(avant);
    update_host("web", &fiche_etiquetee(avant, "web")).unwrap();
    let apres = lire(&path);
    assert!(
        apres.contains("Host web # suite\n    Port 2222\n    User ops\n"),
        "{apres}"
    );
    let h = resoudre_hote_dans(&apres, "web").unwrap();
    assert_eq!((h.port, h.user.as_deref()), (Some(2222), Some("ops")));

    let mut renomme = fiche_etiquetee(&apres, "web");
    renomme.alias = "front".into();
    renomme.folder = "prod".into();
    update_host("web", &renomme).unwrap();
    let apres = lire(&path);
    assert!(
        apres.contains("Host front # suite\n    Port 2222\n    User ops\n"),
        "{apres}"
    );
    assert!(!apres.contains("Host web"), "{apres}");
    let blocs = parse_config_str(&apres);
    assert!(
        blocs
            .iter()
            .filter(|h| h.alias == "front")
            .all(|h| h.folder == "prod"),
        "{apres}"
    );
}

/// `ssh` passe `HostName` et `User` au shell quand un `ProxyCommand` emploie
/// `%h` ou `%r`. Sur sa ligne de commande il refuse ces caractères ; dans le
/// fichier, non.
#[test]
fn une_valeur_que_le_shell_executerait_est_refusee() {
    let avec = |hostname: &str, user: &str, rebond: &str| SshHost {
        alias: "x".into(),
        hostname: Some(hostname.into()),
        user: Some(user.into()),
        proxy_jump: Some(rebond.into()),
        ..Default::default()
    };
    for hostname in [
        "x$(id)",
        "x`id`",
        "x;id",
        "x|id",
        "x&id",
        "x>f",
        "x<f",
        "-oProxyCommand=id",
        "$HOME",
    ] {
        assert!(
            valider_hote(&avec(hostname, "ops", "")).is_err(),
            "{hostname}"
        );
    }
    for user in ["u$(id)", "u`id`", "u;id", "u|id", "u&id", "-u", "u${IFS}"] {
        assert!(valider_hote(&avec("srv", user, "")).is_err(), "{user}");
    }
    for rebond in ["b;id", "u$(id)@b", "-b", "bon,x`id`"] {
        assert!(
            valider_hote(&avec("srv", "ops", rebond)).is_err(),
            "{rebond}"
        );
    }
    for (hostname, user) in [
        ("srv.example.org", "DOMAINE\\alice"),
        ("2001:db8::1", "alice@example.org"),
        ("fe80::1%eth0", "o'brien"),
        ("%h.example.org", "gmsa$"),
        ("srv_1-a", "prenom.nom+x"),
    ] {
        assert!(
            valider_hote(&avec(hostname, user, "ops@bastion:2222,[2001:db8::2]:22")).is_ok(),
            "{hostname} {user}"
        );
    }
}

/// Un `Port 22` écrit l'emporte sur celui d'un motif : l'effacer enverrait la
/// connexion ailleurs.
#[test]
fn un_port_22_explicite_reste() {
    let _h = crate::testutil::temp_home();
    let avant = "Host web\n    HostName 192.0.2.1\n    Port 22\n\nHost *\n    Port 2222\n";
    let path = poser_config(avant);
    update_host("web", &fiche_etiquetee(avant, "web")).unwrap();
    let apres = lire(&path);
    assert_eq!(
        resoudre_hote_dans(&apres, "web").unwrap().port,
        Some(22),
        "{apres}"
    );
    append_host(&SshHost {
        alias: "neuf".into(),
        hostname: Some("192.0.2.2".into()),
        port: Some(22),
        ..Default::default()
    })
    .unwrap();
    let apres = lire(&path);
    assert_eq!(
        resoudre_hote_dans(&apres, "neuf").unwrap().port,
        Some(22),
        "{apres}"
    );
}

/// Coupée en route, une écriture en fin de fichier laisserait une directive
/// tronquée, et `ssh` refuserait tout le fichier.
#[cfg(unix)]
#[test]
fn ajouter_un_hote_passe_par_un_renommage() {
    use std::os::unix::fs::MetadataExt as _;
    let _h = crate::testutil::temp_home();
    let path = poser_config("Host a\n    HostName 192.0.2.1\n");
    // Gardé ouvert : son numéro ne peut pas être redonné au nouveau fichier.
    let ancien = std::fs::File::open(&path).unwrap();
    append_host(&SshHost {
        alias: "b".into(),
        hostname: Some("192.0.2.2".into()),
        ..Default::default()
    })
    .unwrap();
    assert_ne!(
        ancien.metadata().unwrap().ino(),
        std::fs::metadata(&path).unwrap().ino()
    );
    assert_eq!(parse_config_str(&lire(&path)).len(), 2);
}

/// De `ProxyCommand` et `ProxyJump`, OpenSSH retient le premier : l'édition
/// garde leur ordre, sauf si l'on change le rebond dans la fiche.
#[test]
fn editer_garde_un_rebond_que_proxycommand_precede() {
    let _h = crate::testutil::temp_home();
    let avant =
        "Host web\n    HostName 192.0.2.1\n    ProxyCommand nc %h %p\n    ProxyJump bastion\n";
    let path = poser_config(avant);
    update_host("web", &fiche_etiquetee(avant, "web")).unwrap();
    let apres = lire(&path);
    assert!(
        apres.contains("    ProxyCommand nc %h %p\n    ProxyJump bastion\n"),
        "{apres}"
    );
    assert_eq!(apres.matches("ProxyJump").count(), 1, "{apres}");
    let mut h = fiche_etiquetee(&apres, "web");
    h.proxy_jump = Some("autre".into());
    update_host("web", &h).unwrap();
    let apres = lire(&path);
    assert!(
        apres.find("ProxyJump autre") < apres.find("ProxyCommand"),
        "{apres}"
    );
    assert_eq!(apres.matches("ProxyJump").count(), 1, "{apres}");
}

/// La liste d'un dossier donne deux fois un hôte déclaré en deux blocs.
#[test]
fn supprimer_accepte_un_nom_repete() {
    let _h = crate::testutil::temp_home();
    let path =
        poser_config("Host web\n    HostName 192.0.2.1\n\nHost web\n    Port 2222\n\nHost b\n");
    remove_hosts(&["web", "web"]).unwrap();
    assert_eq!(lire(&path), "Host b\n");
}

/// Les `Include` que `ssh` sait lire : chemin entre guillemets, motif dans un
/// répertoire, chemin relatif d'un fichier inclus (toujours depuis `~/.ssh`).
#[test]
fn les_include_se_resolvent_comme_ssh() {
    let _h = crate::testutil::temp_home();
    let path = poser_config("Include \"avec espace/config\" sites/*/config\nInclude sous/relais\n");
    let ssh = path.parent().unwrap();
    for (nom, contenu) in [
        ("avec espace/config", "Host cite\n"),
        ("sites/a/config", "Host site-a\n"),
        ("sites/b/config", "Host site-b\n"),
        ("sous/relais", "Include plat\n"),
        ("plat", "Host relatif\n"),
        ("sous/plat", "Host mauvais\n"),
    ] {
        let f = ssh.join(nom);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, contenu).unwrap();
    }
    let noms: Vec<String> = parse_ssh_config()
        .unwrap()
        .into_iter()
        .map(|h| h.alias)
        .collect();
    assert_eq!(noms, ["cite", "site-a", "site-b", "relatif"]);
}

/// Deux écrivains à la fois (un import, une suppression) : aucun effet perdu.
#[test]
fn deux_ecritures_a_la_fois_gardent_leurs_effets() {
    let _h = crate::testutil::temp_home();
    let depart: Vec<String> = (0..40)
        .map(|i| format!("Host vieux{i}\n    HostName 192.0.2.1\n\n"))
        .collect();
    let depart = depart.concat();
    let path = poser_config(&depart);
    std::thread::scope(|s| {
        s.spawn(|| {
            for i in 0..40 {
                append_host(&SshHost {
                    alias: format!("neuf{i}"),
                    hostname: Some("192.0.2.2".into()),
                    ..Default::default()
                })
                .unwrap();
            }
        });
        s.spawn(|| {
            for i in 0..40 {
                annulation::avec_copie(&[ssh_config_path()], || remove_host(&format!("vieux{i}")))
                    .unwrap();
            }
        });
    });
    let restent = parse_config_str(&lire(&path));
    assert_eq!(restent.len(), 40);
    assert!(restent.iter().all(|h| h.alias.starts_with("neuf")));
}

/// Les trois directives qu'une connexion honore au-delà de la fiche : la première
/// valeur l'emporte, motifs compris, et un bloc `Match` ne compte pas.
#[test]
fn les_regles_de_cle_suivent_la_configuration() {
    let conf = "Host db\n    HostKeyAlias db-prod\n    IdentitiesOnly yes\n\nHost autre\n    StrictHostKeyChecking no\n\nMatch host db\n    HostKeyAlias non\n\nHost *\n    StrictHostKeyChecking yes\n    HostKeyAlias tous\n";
    let db = regles_dans(conf, "db");
    assert_eq!(db.nom_de_cle.as_deref(), Some("db-prod"));
    assert!(db.cle_connue_exigee && db.identites_seules);
    let conf2 = "Host db\n    IdentityFile /c/a\n    UserKnownHostsFile /k/prod \"/k/avec espace\" /dev/null\n\nHost *\n    IdentityFile /c/b\n    UserKnownHostsFile /k/non\n";
    let db = regles_dans(conf2, "db");
    assert_eq!(db.cles_declarees, [Path::new("/c/a"), Path::new("/c/b")]);
    assert_eq!(
        db.autres_known_hosts,
        [Path::new("/k/prod"), Path::new("/k/avec espace")]
    );
    let autre = regles_dans(conf, "autre");
    assert_eq!(autre.nom_de_cle.as_deref(), Some("tous"));
    assert!(!autre.cle_connue_exigee && !autre.identites_seules);
    assert_eq!(
        regles_dans("Host db\n    StrictHostKeyChecking ask\n", "db"),
        ssh::ReglesSsh {
            cles_usuelles: true,
            ..Default::default()
        }
    );
    assert!(!db.cles_usuelles, "une clé déclarée remplace les usuelles");
    assert!(!regles_dans("Host db\n    IdentityFile none\n", "db").cles_usuelles);
}

/// `IdentityFile`, `IdentityAgent` et `UserKnownHostsFile` se développent comme
/// chez `ssh` ; un jeton inconnu reste écrit.
#[test]
fn les_chemins_se_developpent_pour_l_hote() {
    let garde = crate::testutil::temp_home();
    garde.poser("AVASH_ESSAI_CLES", Some("/c"));
    let conf = "Host db\n    HostName %h.corp\n    User ada\n    Port 2222\n    IdentityFile ~/.ssh/%h-%r-%p\n    IdentityFile ${AVASH_ESSAI_CLES}/%n\n    IdentityFile %d/100%%\n    IdentityFile /c/%Z\n    IdentityAgent ~/a.sock\n    PubkeyAuthentication no\n";
    let r = regles_dans(conf, "db");
    let foyer = garde.dir();
    assert_eq!(
        r.cles_declarees,
        [
            foyer.join(".ssh/db.corp-ada-2222"),
            "/c/db".into(),
            foyer.join("100%"),
            "/c/%Z".into()
        ]
    );
    assert_eq!(r.agent, ssh::Agent::Socket(foyer.join("a.sock")));
    assert!(r.sans_cle);
    let agent = |v: &str| regles_dans(&format!("Host db\n    IdentityAgent {v}\n"), "db").agent;
    assert_eq!(agent("none"), ssh::Agent::Aucun);
    assert_eq!(agent("SSH_AUTH_SOCK"), ssh::Agent::DuPoste);
    assert_eq!(agent("$AVASH_ESSAI_CLES"), ssh::Agent::Socket("/c".into()));
}

/// Un bloc à joker `?` n'est pas un hôte à cliquer.
#[test]
fn un_motif_a_point_d_interrogation_n_est_pas_un_hote() {
    let hotes = parse_config_str("Host 192.168.0.?\n    User x\nHost vrai\n");
    assert_eq!(hotes.len(), 1);
    assert_eq!(hotes[0].alias, "vrai");
}

/// Ce qu'Avash n'applique pas se dit ; une configuration commune ne compte que
/// si elle vise un hôte quelconque.
#[test]
fn les_directives_non_appliquees_se_nomment() {
    let conf = "Host a\n  certificatefile ~/c.pub\n  # AddressFamily inet\nHost b\n  CertificateFile x\n  AddressFamily=inet6\n";
    assert_eq!(
        directives_ignorees(conf),
        ["CertificateFile", "AddressFamily"]
    );
    assert!(impose("Host *\n  ProxyJump bastion\n"));
    assert!(impose("StrictHostKeyChecking yes\n"));
    assert!(!impose(
        "Host *\n  SendEnv LANG\n  ProxyCommand none\nHost unix/*\n  ProxyCommand x\n"
    ));
}

/// Un bloc écrit avec un autre retrait garde le sien.
#[test]
fn le_retrait_d_un_bloc_se_garde() {
    for (retrait, conf) in [
        ("  ", "Host a\n  HostName b\n  ForwardAgent yes\n"),
        ("\t", "Host a\n\tHostName b\n\tForwardAgent yes\n"),
    ] {
        let hote = SshHost {
            alias: "a".into(),
            hostname: Some("c".into()),
            port: Some(2222),
            ..SshHost::default()
        };
        assert_eq!(
            remplacer_bloc(conf, "a", &hote).as_deref(),
            Some(
                format!(
                    "Host a\n{retrait}HostName c\n{retrait}Port 2222\n{retrait}ForwardAgent yes\n"
                )
                .as_str()
            )
        );
    }
}

/// `%k` est le `HostKeyAlias` ; `%r` et `%p` d'un rebond sont ceux du maillon. Un
/// fichier inclus deux fois ne double pas ses hôtes.
#[test]
fn les_jetons_suivent_le_maillon_et_l_alias_de_cle() {
    let conf =
        "Host b\n  UserKnownHostsFile /k/%k\n  HostKeyAlias porte\n  IdentityFile /c/%r-%p\n";
    let r = regles_dans(conf, "b");
    assert_eq!(r.autres_known_hosts, [PathBuf::from("/k/porte")]);
    let rebonds = rebonds_dans(conf, Some("ops@b:2200"), None).unwrap();
    assert_eq!(
        rebonds[0].auth.regles.cles_declarees,
        [PathBuf::from("/c/ops-2200")]
    );
    let double = "Host a\n  HostName x\nHost c\nHost a\n  HostName x\n";
    assert_eq!(hotes_resolus(double).len(), 2);
}
