//! Lire et réécrire `~/.ssh/config` comme `ssh` le lit : même machine, même
//! compte, même port, même rebond, ou un refus qui le dit.
use super::avis::Avis;
use super::*;

fn poser(contenu: &str) -> PathBuf {
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, contenu).unwrap();
    path
}

fn voisin(nom: &str, contenu: impl AsRef<[u8]>) -> PathBuf {
    let path = ssh_config_path().with_file_name(nom);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, contenu).unwrap();
    path
}

fn lire(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn fiche(alias: &str) -> SshHost {
    fiche_hote(alias).unwrap().unwrap()
}

fn resolu(alias: &str) -> (String, u16, String) {
    adresse_de(&resoudre_hote(alias).unwrap())
}

fn vise(adresse: &str, port: u16, user: &str) -> (String, u16, String) {
    (adresse.into(), port, user.into())
}

/// `ProxyJump none` n'écarte que les rebonds : `ssh` lance la commande qui suit.
#[test]
fn un_proxycommand_apres_proxyjump_none_est_refuse() {
    let conf =
        "Host web\n  HostName 192.0.2.5\n  ProxyJump none\n\nHost *\n  ProxyCommand nc %h %p\n";
    assert_eq!(mandataire_dans(conf, "web"), Some("ProxyCommand"));
    assert!(route_refusee(conf, "web").is_some());
    // Un rebond ne revient pas, et `ProxyCommand none` écarte les deux.
    let conf = "Host web\n  ProxyJump none\nHost *\n  ProxyJump b\n  ProxyCommand none\n  ProxyCommand x\n";
    assert_eq!(mandataire_dans(conf, "web"), None);
    // `ssh` passe la fin de ligne au shell : ceci n'est pas `none`.
    for commande in ["none # direct", "\"none\""] {
        let conf = format!("Host web\n  ProxyCommand {commande}\n");
        assert_eq!(mandataire_dans(&conf, "web"), Some("ProxyCommand"));
    }
}

/// Le `ProxyCommand` d'un fichier inclus refuse la route, quel que soit le motif
/// de l'`Include` et l'encodage du fichier.
#[test]
fn un_proxycommand_inclus_ne_passe_pas_sous_silence() {
    let _h = crate::testutil::temp_home();
    let commande = b"# acc\xe8s r\xe9seau\nHost srv\n  ProxyCommand nc %h %p\n";
    voisin("10-mandataire.conf", commande);
    for include in ["10-mandataire.conf", "[0-9]*.conf", "'[!a-z]*.conf'"] {
        poser(&format!(
            "Include {include}\nHost srv\n  HostName 10.0.0.5\n"
        ));
        let conf = configuration_resolue().unwrap();
        assert!(route_refusee(&conf, "srv").is_some(), "{include}");
    }
}

/// Un inclus qu'Avash ne peut pas lire refuse les hôtes auxquels il s'applique,
/// comme rebond aussi, et se nomme.
#[cfg(unix)]
#[test]
fn un_inclus_illisible_refuse_la_route_et_se_nomme() {
    use std::os::unix::fs::PermissionsExt as _;
    let _h = crate::testutil::temp_home();
    let inclus = voisin("prive.conf", "Host srv\n  ProxyCommand x\n");
    std::fs::set_permissions(&inclus, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&inclus).is_ok() {
        return; // lancé en root : rien n'est illisible
    }
    poser("Host libre\n  HostName 10.0.0.6\nHost srv\n  Include prive.conf\n  HostName 10.0.0.5\n");
    let conf = configuration_resolue().unwrap();
    assert!(route_refusee(&conf, "srv").unwrap().contains("prive.conf"));
    assert_eq!(route_refusee(&conf, "libre"), None);
    assert!(rebonds_dans(&conf, Some("srv"), None).is_err());
    assert_eq!(inclus_illisibles(&conf), [inclus.display().to_string()]);
}

/// Un motif qu'Avash ne sait pas suivre se dit aussi ; un fichier absent, non :
/// `ssh` l'ignore.
#[test]
fn un_include_qu_on_ne_sait_pas_suivre_se_dit() {
    let _h = crate::testutil::temp_home();
    poser("Include %h.conf absent.conf\nHost srv\n  HostName 10.0.0.5\n");
    let conf = configuration_resolue().unwrap();
    assert_eq!(inclus_illisibles(&conf), ["%h.conf"]);
    assert!(route_refusee(&conf, "srv").is_some());
}

/// Une vieille copie cachée n'est pas lue par un `Include` à joker.
#[test]
fn un_fichier_cache_n_est_pas_inclus_par_un_joker() {
    let _h = crate::testutil::temp_home();
    std::fs::create_dir_all(ssh_config_path().with_file_name("config.d")).unwrap();
    voisin(
        "config.d/10-web.conf",
        "Host web\n  HostName 10.0.0.1\n  User alice\n",
    );
    voisin(
        "config.d/.web.conf.sauve",
        "Host web\n  HostName 10.6.6.6\n  User vieux\n",
    );
    poser("Include ~/.ssh/config.d/*\n");
    assert_eq!(resolu("web"), vise("10.0.0.1", 22, "alice"));
}

/// Des motifs guillemetés sont des motifs : pour la liste, la résolution, le
/// rebond, l'écriture, le rangement et la suppression.
#[test]
fn un_motif_guillemete_designe_le_meme_hote() {
    let _h = crate::testutil::temp_home();
    let path = poser(
        "Host \"bastion\"\n  HostName 192.0.2.10\n  User ops\n\nHost web\n  HostName 10.0.0.1\n  ProxyJump bastion\n\nHost \"*\"\n  StrictHostKeyChecking yes\n  User commun\n",
    );
    let noms: Vec<String> = parse_ssh_config()
        .unwrap()
        .into_iter()
        .map(|h| h.alias)
        .collect();
    assert_eq!(noms, ["bastion", "web"]);
    let conf = configuration_resolue().unwrap();
    let sauts = rebonds_dans(&conf, Some("bastion"), None).unwrap();
    assert_eq!(
        (sauts[0].addr.as_str(), sauts[0].auth.user.as_str()),
        ("192.0.2.10", "ops")
    );
    assert_eq!(resolu("web").2, "commun");
    assert!(regles_dans(&conf, "web").cle_connue_exigee);

    let neuf = SshHost {
        hostname: Some("10.0.0.9".into()),
        ..fiche("bastion")
    };
    assert!(append_host(&neuf).is_err(), "déjà déclaré");
    update_host("bastion", &neuf).unwrap();
    assert!(lire(&path).starts_with("Host \"bastion\"\n  HostName 10.0.0.9\n"));
    set_host_folder("bastion", "Prod").unwrap();
    assert_eq!(fiche("bastion").folder, "Prod");
    remove_host("bastion").unwrap();
    assert!(lire(&path).starts_with("Host web\n"), "{}", lire(&path));
}

/// Enregistrer une fiche ne réécrit pas les lignes dont la valeur n'a pas changé,
/// de quelque façon qu'elles soient citées, fins de ligne Windows comprises.
#[test]
fn une_ligne_inchangee_reste_a_l_octet_pres() {
    let _h = crate::testutil::temp_home();
    for lignes in [
        "\tHostName=10.0.0.1 # salle 2\n\tUser DOM\\\\alice\n\tIdentityFile ~/ma\\ cle\n",
        "  HostName \"10.0.0.1\"\n  User o\\'neil\n  IdentityFile \"~/ma cle\" # perso\n",
        "  HostName 10.0.0.1\n  Port \"2222\"\n  IdentityFile C:\\Users\\Alice\\.ssh\\id\n",
        "  HostName 10.0.0.1\n  IdentityFile \\\\nas\\cles\\id\n  ProxyJump ssh://u@b:22\n",
        "  HostName 10.0.0.1\n  User a\n  User b\n  Port https\n",
    ] {
        for fin in ["\n", "\r\n"] {
            let avant = format!("Host = \"web\" # le site\n{lignes}\nHost db\n  Port 1\n")
                .replace('\n', fin);
            let path = poser(&avant);
            let mut h = fiche("web");
            update_host("web", &h).unwrap();
            assert_eq!(lire(&path), avant);
            h.tags.push("neuf".into());
            update_host("web", &h).unwrap();
            let apres = lire(&path);
            let sans: String = apres
                .split_inclusive('\n')
                .filter(|l| !l.contains("#Tags"))
                .collect();
            assert_eq!(sans, avant);
            assert_ne!(apres, avant);
        }
    }
}

/// `~/ma\ cle` est le fichier « ma cle », pour Avash comme pour `ssh`.
#[test]
fn une_valeur_echappee_se_lit_comme_ssh() {
    // Le dossier personnel se lit deux fois : un essai voisin ne doit pas le changer.
    let _h = crate::testutil::temp_home();
    let conf = "Host web\n  IdentityFile ~/ma\\ cle\n  User DOM\\\\alice\n";
    let h = resoudre_hote_dans(conf, "web").unwrap();
    assert_eq!(h.identity_file.as_deref(), Some("~/ma cle"));
    assert_eq!(h.user.as_deref(), Some("DOM\\alice"));
    assert_eq!(
        regles_dans(conf, "web").cles_declarees,
        [developper_tilde("~/ma cle")]
    );
}

/// Vider un champ emporte ses répétitions : la seconde ne prend pas la place. Une
/// seconde clé, elle, reste, et l'avis le dit.
#[test]
fn vider_un_champ_ne_fait_pas_remonter_le_suivant() {
    let _h = crate::testutil::temp_home();
    let path = poser("Host web\n  HostName 10.0.0.1\n  User a\n  User b\n  IdentityFile ~/k1\n  IdentityFile ~/k2\n");
    let h = SshHost {
        user: None,
        identity_file: None,
        ..fiche("web")
    };
    let avis = update_host("web", &h).unwrap();
    assert_eq!(avis, [Avis::CleSuivante { cle: "~/k2".into() }]);
    assert_eq!(
        lire(&path),
        "Host web\n  HostName 10.0.0.1\n  IdentityFile ~/k2\n"
    );
}

/// Un hôte ajouté passe devant un `Host *` de tête, qui l'emporterait sur lui.
/// Rien d'autre ne bouge.
#[test]
fn un_hote_ajoute_garde_ses_valeurs_derriere_un_motif_de_tete() {
    let _h = crate::testutil::temp_home();
    let suite = "Host *\n  User root\n  Port 2222\n\nHost vieux\n  HostName 10.0.0.1\n";
    for tete in ["", "ServerAliveInterval 9\n\n"] {
        let path = poser(&format!("{tete}{suite}"));
        let neuf = SshHost {
            alias: "neuf".into(),
            hostname: Some("10.0.0.2".into()),
            user: Some("alice".into()),
            port: Some(22),
            ..SshHost::default()
        };
        assert_eq!(append_host(&neuf).unwrap(), []);
        assert_eq!(resolu("neuf"), vise("10.0.0.2", 22, "alice"));
        assert_eq!(resolu("vieux"), vise("10.0.0.1", 2222, "root"));
        assert!(lire(&path).ends_with(suite), "{}", lire(&path));
    }
}

/// Une directive écrite avant le premier `Host` l'emporte quoi qu'on fasse :
/// l'avis dit laquelle, à l'ajout comme à la modification.
#[test]
fn une_valeur_saisie_sans_effet_se_dit() {
    let _h = crate::testutil::temp_home();
    poser("User root\n\nHost web\n  HostName 10.0.0.1\n");
    let sans_effet = Avis::SansEffet {
        champ: "User",
        voulu: "alice".into(),
        effectif: "root".into(),
    };
    let neuf = SshHost {
        alias: "neuf".into(),
        hostname: Some("10.0.0.2".into()),
        user: Some("alice".into()),
        ..SshHost::default()
    };
    let dits = append_host(&neuf).unwrap();
    assert_eq!(dits, std::slice::from_ref(&sans_effet));
    let mut h = fiche("web");
    h.user = Some("alice".into());
    assert_eq!(update_host("web", &h).unwrap(), [sans_effet]);
}

/// `Port https` : pas joint sur 22, pas effacé par une étiquette, remplacé par un
/// numéro saisi.
#[test]
fn un_port_en_lettres_est_garde_et_refuse_la_connexion() {
    let _h = crate::testutil::temp_home();
    let path =
        poser("Host web\n  HostName 10.0.0.1\n  Port https\n  Port 2222\n\nHost *\n  Port 23\n");
    let conf = configuration_resolue().unwrap();
    assert!(route_refusee(&conf, "web").unwrap().contains("https"));
    assert!(rebonds_dans(&conf, Some("web"), None).is_err());
    assert_eq!(
        rebonds_dans(&conf, Some("web:24"), None).unwrap()[0].port,
        24
    );
    assert_eq!(ports_incompris(&conf), ["https"]);
    assert_eq!(route_refusee(&conf, "db"), None);
    let mut h = fiche("web");
    assert_eq!(h.port, None);
    h.tags.push("neuf".into());
    update_host("web", &h).unwrap();
    assert!(
        lire(&path).contains("  Port https\n  Port 2222\n"),
        "{}",
        lire(&path)
    );
    h.port = Some(443);
    assert_eq!(update_host("web", &h).unwrap(), []);
    assert_eq!(resolu("web").1, 443);
}

/// Un rebond écrit en URI est le même que sans.
#[test]
fn un_rebond_en_uri_se_lit_comme_ssh() {
    let lu = |v: &str| {
        let m = split_proxy_jump(v).remove(0);
        (m.user, m.host, m.port)
    };
    let attendu = (Some("admin".to_owned()), "bastion".to_owned(), Some(2222));
    assert_eq!(lu("ssh://admin@bastion:2222"), attendu);
    assert_eq!(lu("ssh://admin@bastion:2222/"), attendu);
    assert_eq!(lu("ssh://bastion"), (None, "bastion".into(), None));
    assert_eq!(lu("ssh://ada%40dom@bastion").0.as_deref(), Some("ada@dom"));
    assert_eq!(lu("ada%40dom@bastion").0.as_deref(), Some("ada%40dom"));
    // Un `#`, même collé, ouvre un commentaire.
    let conf = "Host web\n  ProxyJump bastion#salle\n";
    let h = resoudre_hote_dans(conf, "web").unwrap();
    assert_eq!(h.proxy_jump.as_deref(), Some("bastion"));
}

/// L'adresse que montre la fiche est celle de la connexion, et l'enregistrer sans
/// y toucher ne l'écrit pas.
#[test]
fn la_fiche_montre_l_adresse_de_la_connexion_sans_l_ecrire() {
    let _h = crate::testutil::temp_home();
    voisin("commun", "User inclus\n");
    let blocs = "Host web\n  User alice\n\nHost web\n  Include commun\n  HostName 10.0.0.2\n\nHost web\n  HostName 10.0.0.8\n";
    let motif = "Host web\n  User alice\n\nHost *\n  HostName %h.example\n";
    for (avant, adresse) in [(blocs, "10.0.0.2"), (motif, "web.example")] {
        let path = poser(avant);
        let mut h = fiche("web");
        assert_eq!(h.hostname.as_deref(), Some(adresse));
        assert_eq!(update_host("web", &h).unwrap(), []);
        assert_eq!(lire(&path), avant);
        // Renommé, l'hôte garde sa machine, quitte à l'écrire.
        h.alias = "front".into();
        update_host("web", &h).unwrap();
        assert_eq!(resolu("front").0, adresse);
        // Changée, elle s'écrit.
        h.hostname = Some("10.0.0.9".into());
        update_host("front", &h).unwrap();
        assert_eq!(resolu("front").0, "10.0.0.9");
    }
}

/// Supprimer ou renommer un hôte qu'un bloc à plusieurs noms cite aussi laisserait
/// un hôte sans adresse : c'est refusé, et rien n'est écrit. Le modifier reste
/// permis.
#[test]
fn un_hote_nomme_aussi_avec_d_autres_ne_laisse_pas_de_fantome() {
    let _h = crate::testutil::temp_home();
    let avant = "Host web\n  HostName 10.0.0.1\n\nHost web db\n  ForwardAgent yes\n";
    let path = poser(avant);
    let mut h = fiche("web");
    h.alias = "front".into();
    for e in [
        remove_host("web").unwrap_err(),
        update_host("web", &h).unwrap_err(),
    ] {
        assert!(e.to_string().contains("Host web db"), "{e}");
    }
    assert_eq!(lire(&path), avant);
    h.alias = "web".into();
    h.port = Some(2222);
    update_host("web", &h).unwrap();
    assert_eq!(resolu("web").1, 2222);
}

/// Un nom qu'un fichier inclus déclare encore reste dans la liste : c'est dit.
#[test]
fn un_nom_encore_declare_par_un_inclus_se_dit() {
    let _h = crate::testutil::temp_home();
    voisin("equipe", "Host web\n  Port 2222\n");
    poser("Include equipe\nHost web\n  HostName 10.0.0.1\n");
    let reste = Avis::ResteDeclare { nom: "web".into() };
    assert_eq!(remove_host("web").unwrap(), [reste]);
}

/// Changer la casse d'un nom est permis, sauf quand un autre hôte la porte déjà.
#[test]
fn changer_la_casse_ne_fusionne_pas_deux_hotes() {
    let _h = crate::testutil::temp_home();
    let deux = "Host prod\n  HostName 10.0.0.1\n\nHost Prod\n  HostName 10.0.0.2\n";
    let path = poser(deux);
    let mut h = fiche("prod");
    h.alias = "Prod".into();
    assert!(update_host("prod", &h).is_err());
    assert_eq!(lire(&path), deux);
    poser("Host prod\n  HostName 10.0.0.1\n");
    update_host("prod", &h).unwrap();
    assert_eq!(lire(&path), "Host Prod\n  HostName 10.0.0.1\n");
}

/// Une marque d'ordre ne cache pas le premier hôte. Elle est signalée, et reste
/// en tête quand Avash réécrit le fichier.
#[test]
fn une_marque_d_ordre_ne_cache_pas_le_premier_hote() {
    let _h = crate::testutil::temp_home();
    let path = poser("\u{feff}Host *\n  User root\n\nHost web\n  HostName 10.0.0.1\n");
    let conf = configuration_resolue().unwrap();
    assert!(contient_marque_d_ordre(&conf));
    assert_eq!(resolu("web").2, "root");
    let neuf = SshHost {
        alias: "neuf".into(),
        hostname: Some("10.0.0.2".into()),
        user: Some("alice".into()),
        ..SshHost::default()
    };
    append_host(&neuf).unwrap();
    assert!(
        lire(&path).starts_with("\u{feff}Host neuf\n"),
        "{}",
        lire(&path)
    );
    assert_eq!(lire(&path).matches('\u{feff}').count(), 1);
    remove_host("neuf").unwrap();
    assert!(lire(&path).starts_with('\u{feff}'));
    voisin("inclus", "\u{feff}Host b\n  Port 23\n");
    poser("Include inclus\n");
    assert!(contient_marque_d_ordre(&configuration_resolue().unwrap()));
    assert_eq!(resolu("b").1, 23);
}

/// Deux écritures lancées ensemble se suivent : aucune n'efface l'autre.
#[test]
fn deux_ecritures_ensemble_ne_se_perdent_pas() {
    use crate::rdphost::{load_hosts_brut_from, modifier_hosts_in, upsert_host_in, RdpHost};
    use crate::snippet::{load_snippets_from, upsert_snippet_in, Snippet};
    use crate::tunnel::{load_defs_from, upsert_def_in, TunnelDef, TunnelKind};
    const TOURS: usize = 40;
    let h = crate::testutil::temp_home();
    let (rdp, snip, tun) = (h.dir().join("r"), h.dir().join("s"), h.dir().join("t"));
    let bureau = RdpHost::new("a", "10.0.0.1", 3389, "u", 0, 0);
    upsert_host_in(&rdp, bureau.clone()).unwrap();
    std::thread::scope(|s| {
        for fil in 0..2 {
            let (rdp, snip, tun, bureau) = (&rdp, &snip, &tun, &bureau);
            s.spawn(move || {
                for i in 0..TOURS {
                    if fil == 0 {
                        modifier_hosts_in(rdp, |tous| {
                            let b = tous.iter_mut().find(|b| b.id == bureau.id).unwrap();
                            b.width += 1;
                        })
                        .unwrap();
                    } else {
                        let neuf = RdpHost::new("b", "10.0.0.2", 3389, "u", 0, 0);
                        upsert_host_in(rdp, neuf).unwrap();
                    }
                    let nom = format!("{fil}-{i}");
                    crate::folders::create(&nom).unwrap();
                    upsert_snippet_in(snip, Snippet::new(&nom, "ls", false, "")).unwrap();
                    let def = TunnelDef::new(&nom, TunnelKind::Dynamic, 1080, "", 0, "");
                    upsert_def_in(tun, def).unwrap();
                }
            });
        }
    });
    let bureaux = load_hosts_brut_from(&rdp).unwrap();
    assert_eq!(bureaux.len(), TOURS + 1);
    assert_eq!(usize::from(bureaux[0].width), TOURS);
    assert_eq!(crate::folders::list().unwrap().len(), 2 * TOURS);
    assert_eq!(load_snippets_from(&snip).unwrap().len(), 2 * TOURS);
    assert_eq!(load_defs_from(&tun).unwrap().len(), 2 * TOURS);
}

/// `ssh` rétablit le contexte après chaque fichier d'un même `Include`.
#[test]
fn chaque_fichier_d_un_include_repart_du_contexte_appelant() {
    let _h = crate::testutil::temp_home();
    voisin("10-web.conf", "Host web\n  HostName 10.0.0.1\n");
    voisin("20-commun.conf", "ProxyCommand nc relais %p\nUser deploy\n");
    for include in ["[12]0-*.conf", "10-web.conf 20-commun.conf"] {
        poser(&format!(
            "Include {include}\n\nHost db\n  HostName 10.0.0.3\n"
        ));
        let conf = configuration_resolue().unwrap();
        assert_eq!(
            resoudre_hote_dans(&conf, "db").unwrap().user.as_deref(),
            Some("deploy"),
            "{include}"
        );
        assert!(route_refusee(&conf, "db").is_some(), "{include}");
    }
}

/// Un second fichier illisible peut concerner tous les hôtes.
#[cfg(unix)]
#[test]
fn un_second_inclus_illisible_refuse_tous_les_hotes() {
    use std::os::unix::fs::PermissionsExt as _;
    let _h = crate::testutil::temp_home();
    let prive = voisin("20-prive.conf", "User x\n");
    std::fs::set_permissions(&prive, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&prive).is_ok() {
        return; // lancé en root
    }
    for premier in [
        "Host web\n  HostName 10.0.0.1\n",
        "Match exec \"false\"\n  Port 9\n",
    ] {
        voisin("10-web.conf", premier);
        poser("Include [12]0-*.conf\n\nHost db\n  HostName 10.0.0.3\n");
        let conf = configuration_resolue().unwrap();
        assert!(route_refusee(&conf, "db").is_some(), "{premier}");
    }
}

/// Un port hors bornes ne passe pas pour 22 : gardé, et refusé.
#[test]
fn un_port_hors_bornes_est_garde_et_refuse_la_connexion() {
    let _h = crate::testutil::temp_home();
    let path = poser("Host web\n  HostName 10.0.0.1\n  Port 70000\n");
    let refus = route_refusee(&configuration_resolue().unwrap(), "web").unwrap();
    assert!(refus.contains("70000"), "{refus}");
    let mut h = fiche("web");
    h.tags.push("neuf".into());
    update_host("web", &h).unwrap();
    assert!(lire(&path).contains("  Port 70000\n"), "{}", lire(&path));
}

/// `ssh` 10 développe les jetons d'un `User` ; la fiche, elle, garde ce qui est
/// écrit, et l'enregistrer ne prétend pas que la valeur est sans effet.
#[test]
fn les_jetons_d_un_compte_se_developpent() {
    let _h = crate::testutil::temp_home();
    let path = poser("Host web\n  HostName 10.0.0.1\n  User %u-%n%%\n");
    let moi = crate::ssh::current_username();
    let conf = configuration_resolue().unwrap();
    let lu = resoudre_hote_dans(&conf, "web").unwrap().user.unwrap();
    assert_eq!(lu, format!("{moi}-web%"));
    let mut h = fiche("web");
    assert_eq!(h.user.as_deref(), Some("%u-%n%%"));
    h.tags.push("neuf".into());
    assert_eq!(update_host("web", &h).unwrap(), []);
    assert!(lire(&path).contains("  User %u-%n%%\n"), "{}", lire(&path));
}

/// Une valeur finie par `\` n'avale ni l'espace d'une note, ni la note.
#[test]
fn une_barre_finale_ne_protege_pas_la_note_qui_suit() {
    let _h = crate::testutil::temp_home();
    let path = poser("Host web\n  HostName 10.0.0.1\n  IdentityFile ~/k # note\n");
    let mut h = fiche("web");
    h.identity_file = Some(r"C:\cles\".into());
    update_host("web", &h).unwrap();
    let ecrit = lire(&path);
    assert!(
        ecrit.contains("IdentityFile C:\\cles\\\\ # note\n"),
        "{ecrit}"
    );
    assert_eq!(fiche("web").identity_file.as_deref(), Some(r"C:\cles\"));
}
