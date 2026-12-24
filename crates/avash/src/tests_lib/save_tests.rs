use super::*;

/// Le commentaire de dossier se pose juste après la dernière directive du
/// bloc, avant ses lignes vides de fin.
#[test]
fn set_host_folder_se_pose_apres_la_derniere_directive() {
    let dir = std::env::temp_dir().join(format!("avash-sf2-{}", rand::random::<u64>()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config");
    std::fs::write(
        &path,
        "Host prod\n    HostName 10.0.0.1\n\n\nHost autre\n    HostName 10.0.0.2\n",
    )
    .unwrap();
    set_host_folder_at(&path, "prod", "x").unwrap();
    let t = std::fs::read_to_string(&path).unwrap();
    assert!(
        t.contains("    HostName 10.0.0.1\n    #Folder: x\n\n"),
        "commentaire mal placé : {t:?}"
    );
    assert!(t.starts_with("Host prod\n    HostName 10.0.0.1\n"), "{t:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn set_host_folder_preserve_les_autres_directives() {
    let dir = std::env::temp_dir().join(format!("avash-sf-{}", rand::random::<u64>()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config");
    std::fs::write(
        &path,
        "Host prod
HostName 10.0.0.1
ForwardAgent yes

Host autre
HostName 10.0.0.2
",
    )
    .unwrap();
    // Ranger « prod » dans prod/web : la directive custom reste, le folder est posé.
    set_host_folder_at(&path, "prod", "prod/web").unwrap();
    let t = std::fs::read_to_string(&path).unwrap();
    assert!(t.contains("ForwardAgent yes"), "directive perdue : {t}");
    assert!(t.contains("#Folder: prod/web"), "folder absent : {t}");
    // Le bloc « autre » n'est pas touché.
    assert!(
        !t.contains(
            "Host autre
HostName 10.0.0.2
#Folder"
        ),
        "{t}"
    );
    // Re-déplacer remplace (pas de doublon), et vider retire la ligne.
    set_host_folder_at(&path, "prod", "").unwrap();
    let t2 = std::fs::read_to_string(&path).unwrap();
    assert!(!t2.contains("#Folder"), "folder non retiré : {t2}");
    assert!(t2.contains("ForwardAgent yes"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn set_host_folder_refuse_une_injection_par_saut_de_ligne() {
    let dir = std::env::temp_dir().join(format!("avash-inj-{}", rand::random::<u64>()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config");
    std::fs::write(&path, "Host prod\n    HostName 10.0.0.1\n").unwrap();
    // Un dossier contenant un saut de ligne tenterait d'injecter une directive.
    let r = set_host_folder_at(&path, "prod", "web\n    ProxyCommand nc evil 22");
    assert!(r.is_err(), "l'injection aurait dû être refusée");
    let t = std::fs::read_to_string(&path).unwrap();
    assert!(!t.contains("ProxyCommand"), "directive injectée : {t}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn host(alias: &str) -> SshHost {
    SshHost {
        alias: alias.into(),
        hostname: Some("10.0.0.7".into()),
        user: Some("alice".into()),
        port: Some(2222),
        identity_file: Some("/home/a/.ssh/id_ed25519".into()),
        ..Default::default()
    }
}

#[test]
fn le_bloc_rendu_est_relu_a_l_identique() {
    // Boucle complète : ce qu'on écrit doit être relisible par le parseur.
    let h = host("prod");
    let relu = parse_config_str(&render_host_block(&h));
    assert_eq!(relu.len(), 1);
    assert_eq!(relu[0].alias, "prod");
    assert_eq!(relu[0].hostname.as_deref(), Some("10.0.0.7"));
    assert_eq!(relu[0].user.as_deref(), Some("alice"));
    assert_eq!(relu[0].port, Some(2222));
    assert_eq!(
        relu[0].identity_file.as_deref(),
        Some("/home/a/.ssh/id_ed25519")
    );
}

#[test]
fn un_port_non_dit_n_est_pas_ecrit() {
    // Écrire « Port 22 » partout alourdit le fichier pour rien ; saisi, il
    // compte : un motif (`Host *`) peut en donner un autre.
    let mut h = host("simple");
    h.port = None;
    assert!(!render_host_block(&h).contains("Port"));
    h.port = Some(22);
    assert!(render_host_block(&h).contains("    Port 22\n"));
}

#[test]
fn les_champs_vides_sont_omis() {
    let h = SshHost {
        alias: "minimal".into(),
        hostname: Some("  ".into()),
        user: None,
        ..Default::default()
    };
    let bloc = render_host_block(&h);
    assert_eq!(bloc.trim(), "Host minimal", "bloc : {bloc:?}");
    // Une clé ou un rebond faits d'espaces ne donnent pas de directive vide.
    let h = SshHost {
        alias: "blancs".into(),
        identity_file: Some("   ".into()),
        proxy_jump: Some(" \t".into()),
        ..Default::default()
    };
    let bloc = render_host_block(&h);
    assert_eq!(bloc.trim(), "Host blancs", "bloc : {bloc:?}");
}

#[test]
fn un_alias_avec_saut_de_ligne_est_refuse() {
    // Sans ce garde-fou on injecte n'importe quelle directive dans la
    // configuration SSH, ProxyCommand comprise.
    for mechant in [
        "prod\n    ProxyCommand nc evil.example 22",
        "prod\rHost *",
        "prod\0",
    ] {
        assert!(
            validate_alias(mechant).is_err(),
            "devrait etre refuse : {mechant:?}"
        );
    }
}

#[test]
fn append_host_refuse_une_injection_de_directive_dans_les_champs() {
    // Sécurité : un saut de ligne dans HostName/User/IdentityFile injecterait
    // une directive arbitraire (ex. ProxyCommand, exécutée par ssh à la
    // connexion), pas seulement dans l'alias.
    let _g = crate::testutil::temp_home();
    for bad in [
        SshHost {
            alias: "srv".into(),
            hostname: Some("203.0.113.4\n    ProxyCommand evil".into()),
            ..Default::default()
        },
        SshHost {
            alias: "srv".into(),
            user: Some("root\nProxyCommand evil".into()),
            ..Default::default()
        },
        SshHost {
            alias: "srv".into(),
            identity_file: Some("/k\r  ProxyCommand evil".into()),
            ..Default::default()
        },
    ] {
        assert!(append_host(&bad).is_err(), "doit refuser : {bad:?}");
    }
    // Un hôte propre passe toujours.
    assert!(append_host(&SshHost {
        alias: "ok".into(),
        hostname: Some("10.0.0.1".into()),
        ..Default::default()
    })
    .is_ok());
}

#[test]
fn un_alias_joker_est_refuse() {
    // « Host * » s'appliquerait à TOUTES les connexions de la machine.
    for mechant in ["*", "prod*", "?", "!prod"] {
        assert!(
            validate_alias(mechant).is_err(),
            "devrait etre refuse : {mechant}"
        );
    }
}

#[test]
fn un_alias_avec_espace_ou_vide_est_refuse() {
    assert!(validate_alias("").is_err());
    assert!(validate_alias("mon serveur").is_err());
}

#[test]
fn un_alias_normal_passe() {
    for bon in ["prod", "prod-web", "serveur_1", "10.0.0.5"] {
        assert!(validate_alias(bon).is_ok(), "devrait passer : {bon}");
    }
}
// ---------- Écriture dans ~/.ssh/config ----------

use crate::testutil::temp_home;

#[test]
fn append_host_cree_le_fichier_et_le_relit() {
    let _h = temp_home();
    append_host(&host("neuf")).unwrap();
    let relu = parse_ssh_config().unwrap();
    assert_eq!(relu.len(), 1);
    assert_eq!(relu[0].alias, "neuf");
}

#[test]
fn append_host_enregistre_un_rebond_a_plusieurs_sauts() {
    // Le scénario complet, celui que l'interface propose dans son propre
    // exemple de champ ProxyJump.
    let _h = temp_home();
    let mut h = host("prod");
    h.proxy_jump = Some("bastion, relais:2200".into());
    append_host(&h).unwrap();
    let relu = parse_ssh_config().unwrap();
    assert_eq!(
        relu[0].proxy_jump.as_deref(),
        Some("bastion,relais:2200"),
        "ssh refuse l'espace après la virgule, et tout le fichier avec elle"
    );
}

#[test]
fn append_host_preserve_le_contenu_existant() {
    // Le risque majeur : abîmer une configuration que l'utilisateur a
    // écrite à la main, commentaires compris.
    let _h = temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let avant = "# Ma config perso\nHost ancien\n    HostName 203.0.113.4\n";
    std::fs::write(&path, avant).unwrap();

    append_host(&host("nouveau")).unwrap();

    let apres = std::fs::read_to_string(&path).unwrap();
    assert!(
        apres.starts_with(avant),
        "le contenu d'origine doit rester intact :\n{apres}"
    );
    assert!(apres.contains("# Ma config perso"), "commentaire perdu");

    let relu = parse_ssh_config().unwrap();
    let noms: Vec<_> = relu.iter().map(|h| h.alias.as_str()).collect();
    assert_eq!(noms, vec!["ancien", "nouveau"]);
}

#[test]
fn append_host_separe_les_blocs_par_une_ligne_vide() {
    // Sans séparation, `Host` se colle à la directive précédente et en
    // devient une sous-directive : le nouvel hôte serait invisible.
    let _h = temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "Host a\n    HostName 192.0.2.1").unwrap(); // sans \n final
    append_host(&host("b")).unwrap();
    assert_eq!(parse_ssh_config().unwrap().len(), 2);
}

/// Un alias déclaré dans un fichier inclus doit être refusé lui aussi :
/// OpenSSH retenant la première occurrence, un second bloc pour le même alias
/// resterait sans effet et la liste afficherait deux entrées identiques.
/// La ligne vide avant un nouveau bloc n'est mise que s'il en faut une :
/// aucune sur un fichier vide, une seule après un bloc, aucune de plus
/// après une ligne vide déjà là.
#[test]
fn append_host_ne_met_de_ligne_vide_que_s_il_en_faut() {
    let _h = temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    for (avant, attendu) in [
        ("", "Host b\n"),
        (
            "Host a\n    HostName 1\n",
            "Host a\n    HostName 1\n\nHost b\n",
        ),
        (
            "Host a\n    HostName 1",
            "Host a\n    HostName 1\n\nHost b\n",
        ),
        (
            "Host a\n    HostName 1\n\n",
            "Host a\n    HostName 1\n\nHost b\n",
        ),
    ] {
        std::fs::write(&path, avant).unwrap();
        append_host(&host("b")).unwrap();
        let apres = std::fs::read_to_string(&path).unwrap();
        assert!(
            apres.starts_with(attendu),
            "avant {avant:?} : attendu {attendu:?}, obtenu {apres:?}"
        );
    }
}

#[test]
fn append_host_refuse_une_config_non_lisible_au_lieu_de_l_abimer() {
    // Un `~/.ssh/config` non UTF-8 (commentaire Latin-1 `# R\xe9seau` d'un
    // vieil éditeur) et sans saut de ligne final : lu comme vide, il fausserait
    // le contrôle d'unicité et `Host b` se souderait à `IdentityFile
    // ~/.ssh/k`. `append_host` doit refuser et laisser le fichier intact.
    let _h = temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let octets = b"# R\xe9seau\nHost a\n    IdentityFile ~/.ssh/k";
    std::fs::write(&path, octets).unwrap();
    let e = append_host(&host("b")).unwrap_err().to_string();
    assert!(e.contains("Lecture de"), "message inattendu : {e}");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        octets,
        "le fichier illisible a été modifié"
    );
}

#[test]
fn append_host_cree_le_fichier_absent_sans_erreur() {
    // Seul `NotFound` vaut `""` : sur un fichier absent (cas normal du premier
    // hôte), l'écriture doit réussir.
    let _h = temp_home();
    let path = ssh_config_path();
    assert!(!path.exists());
    append_host(&host("premier")).unwrap();
    assert_eq!(parse_ssh_config().unwrap().len(), 1);
}

#[test]
fn append_host_voit_les_alias_declares_dans_un_include() {
    let _h = temp_home();
    let ssh = repertoire_personnel().unwrap().join(".ssh");
    std::fs::create_dir_all(ssh.join("config.d")).unwrap();
    std::fs::write(
        ssh.join("config.d").join("10-prod"),
        "Host venu-d-un-include\n    HostName 10.0.0.9\n",
    )
    .unwrap();
    std::fs::write(ssh.join("config"), "Include config.d/*\n").unwrap();

    let e = append_host(&host("venu-d-un-include"))
        .unwrap_err()
        .to_string();
    assert!(e.contains("déjà déclaré"), "{e}");
}

#[test]
fn append_host_refuse_un_alias_deja_present() {
    let _h = temp_home();
    append_host(&host("double")).unwrap();
    let e = append_host(&host("double")).unwrap_err().to_string();
    assert!(e.contains("déjà déclaré"), "{e}");
    // Insensible à la casse : OpenSSH l'est aussi.
    let mut autre = host("DOUBLE");
    autre.alias = "DOUBLE".into();
    assert!(append_host(&autre).is_err());
}

#[cfg(unix)]
#[test]
fn append_host_pose_les_droits_attendus() {
    use std::os::unix::fs::PermissionsExt;
    let _h = temp_home();
    append_host(&host("droits")).unwrap();
    let path = ssh_config_path();
    let m = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(m, 0o600, "config SSH lisible par d'autres");
    let d = std::fs::metadata(path.parent().unwrap())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(d, 0o700, "~/.ssh trop ouvert");
}

// ---------- Match ----------

#[test]
fn un_bloc_match_ne_contamine_pas_l_hote_precedent() {
    // `Match` délimite le bloc `Host` : sinon ses directives s'appliqueraient
    // au dernier Host, et un `Match exec` jamais satisfait changerait
    // l'utilisateur et le port d'un hôte sans avertissement.
    let cfg = "Host prod\n  HostName 10.0.0.1\n  User root\n\n                   Match exec \"test -f /tmp/jamais\"\n  User compromis\n  Port 9999\n";
    let hosts = parse_config_str(cfg);
    assert_eq!(hosts.len(), 1, "seul `prod` est un hote : {hosts:?}");
    assert_eq!(
        hosts[0].user.as_deref(),
        Some("root"),
        "utilisateur contamine"
    );
    assert_eq!(hosts[0].port, None, "port contamine");
}

#[test]
fn un_host_apres_un_match_est_bien_lu() {
    let cfg = "Match user root\n  ForwardAgent yes\n\nHost apres\n  HostName 203.0.113.4\n";
    let hosts = parse_config_str(cfg);
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].alias, "apres");
    assert_eq!(hosts[0].hostname.as_deref(), Some("203.0.113.4"));
}

// ---------- Include ----------

#[test]
fn include_absolu_est_resolu() {
    let _h = crate::testutil::temp_home();
    let dir = ssh_config_path().parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    let inc = dir.join("perso");
    std::fs::write(&inc, "Host inclus\n  HostName 203.0.113.55\n").unwrap();
    std::fs::write(
        ssh_config_path(),
        format!(
            "Host principal\n  HostName 192.0.2.1\n\nInclude {}\n",
            inc.display()
        ),
    )
    .unwrap();

    let noms: Vec<_> = parse_ssh_config()
        .unwrap()
        .into_iter()
        .map(|h| h.alias)
        .collect();
    assert!(noms.contains(&"principal".to_string()), "{noms:?}");
    assert!(
        noms.contains(&"inclus".to_string()),
        "l'hote inclus doit apparaitre : {noms:?}"
    );
}

#[test]
fn include_relatif_part_de_ssh() {
    // OpenSSH résout les chemins relatifs depuis ~/.ssh.
    let _h = crate::testutil::temp_home();
    let dir = ssh_config_path().parent().unwrap().to_path_buf();
    std::fs::create_dir_all(dir.join("config.d")).unwrap();
    std::fs::write(
        dir.join("config.d/dix"),
        "Host relatif\n  HostName 198.51.100.9\n",
    )
    .unwrap();
    std::fs::write(ssh_config_path(), "Include config.d/dix\n").unwrap();

    let noms: Vec<_> = parse_ssh_config()
        .unwrap()
        .into_iter()
        .map(|h| h.alias)
        .collect();
    assert_eq!(noms, vec!["relatif"], "{noms:?}");
}

#[test]
fn include_avec_motif_prend_tous_les_fichiers_en_ordre() {
    let _h = crate::testutil::temp_home();
    let dir = ssh_config_path().parent().unwrap().to_path_buf();
    std::fs::create_dir_all(dir.join("config.d")).unwrap();
    std::fs::write(
        dir.join("config.d/10-a"),
        "Host aaa\n  HostName 192.0.2.1\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("config.d/20-b"),
        "Host bbb\n  HostName 192.0.2.2\n",
    )
    .unwrap();
    std::fs::write(ssh_config_path(), "Include config.d/*\n").unwrap();

    let noms: Vec<_> = parse_ssh_config()
        .unwrap()
        .into_iter()
        .map(|h| h.alias)
        .collect();
    assert_eq!(
        noms,
        vec!["aaa", "bbb"],
        "ordre lexicographique attendu : {noms:?}"
    );
}

#[test]
fn include_manquant_est_ignore_sans_planter() {
    // OpenSSH tolère un Include qui ne correspond à rien ; une config
    // partielle vaut mieux qu'aucune.
    let _h = crate::testutil::temp_home();
    let dir = ssh_config_path().parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        ssh_config_path(),
        "Include /rien/du/tout\nHost seul\n  HostName 192.0.2.1\n",
    )
    .unwrap();
    let noms: Vec<_> = parse_ssh_config()
        .unwrap()
        .into_iter()
        .map(|h| h.alias)
        .collect();
    assert_eq!(noms, vec!["seul"], "{noms:?}");
}

#[test]
fn include_circulaire_ne_boucle_pas() {
    // Deux fichiers qui s'incluent mutuellement : borne à 16 niveaux,
    // comme OpenSSH. Sans borne, le parseur ne rendrait jamais la main.
    let _h = crate::testutil::temp_home();
    let dir = ssh_config_path().parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("boucle"),
        "Include config\nHost cycle\n  HostName 192.0.2.3\n",
    )
    .unwrap();
    std::fs::write(ssh_config_path(), "Include boucle\n").unwrap();
    let hosts = parse_ssh_config().unwrap();
    assert!(hosts.iter().any(|h| h.alias == "cycle"), "{hosts:?}");
}

#[test]
fn glob_match_gere_etoile_et_point_interrogation() {
    assert!(glob_match("*", "quoi-que-ce-soit"));
    assert!(glob_match("10-*", "10-web"));
    assert!(glob_match("*.conf", "prod.conf"));
    assert!(glob_match("config?", "config1"));
    assert!(!glob_match("config?", "config12"));
    assert!(!glob_match("10-*", "20-web"));
    assert!(glob_match("a*b*c", "axxbyyc"));
    // Une étoile en fin de nom : rien à consommer, et rien ne déborde.
    assert!(glob_match("a*", "a"));
    assert!(!glob_match("a*b", "a"));
}

/// Un motif d'`Include` à plusieurs étoiles (`conf.d/*a*a*a…*b`) confronté à
/// un long nom sans correspondance ferait exploser un retour arrière naïf et
/// figerait `parse_ssh_config`. Le balayage itératif rend en O(n*m) : on borne
/// ici à une seconde.
#[test]
fn glob_match_ne_part_pas_en_retour_arriere_exponentiel() {
    let motif = format!("{}b", "*a".repeat(30));
    let nom = "a".repeat(60);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(glob_match(&motif, &nom));
    });
    match rx.recv_timeout(std::time::Duration::from_secs(1)) {
        Ok(r) => assert!(!r, "le motif ne doit pas correspondre au nom"),
        Err(e) => {
            panic!("glob_match n'a pas rendu la main en une seconde ({e}) : retour arrière exponentiel")
        }
    }
}

// ---------- remove_host ----------

/// Un bloc `Match` qui suit l'hôte retiré termine le bloc à retirer et
/// reste entier ; les directives de l'hôte retiré, elles, partent toutes.
#[test]
fn remove_host_s_arrete_au_bloc_match_qui_suit() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "Host prod\n    HostName 192.0.2.1\n    User root\n\nMatch host x\n    User u\n\nHost b\n    HostName 192.0.2.2\n",
    )
    .unwrap();
    remove_host("prod").unwrap();
    let apres = std::fs::read_to_string(&path).unwrap();
    assert!(
        !apres.contains("192.0.2.1") && !apres.contains("User root"),
        "{apres}"
    );
    assert!(apres.contains("Match host x\n    User u"), "{apres}");
    assert!(apres.contains("Host b\n    HostName 192.0.2.2"), "{apres}");
}

#[test]
fn remove_host_supprime_le_bon_bloc_et_garde_le_reste() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "# entete perso\nHost prod\n  HostName 192.0.2.1\n\nHost staging\n  HostName 192.0.2.2\n",
    )
    .unwrap();

    remove_host("prod").unwrap();

    let apres = std::fs::read_to_string(&path).unwrap();
    assert!(
        apres.contains("# entete perso"),
        "commentaire perdu : {apres}"
    );
    assert!(
        !apres.contains("prod"),
        "prod aurait du disparaitre : {apres}"
    );
    assert!(apres.contains("staging"), "staging efface a tort : {apres}");
    let noms: Vec<_> = parse_ssh_config()
        .unwrap()
        .into_iter()
        .map(|h| h.alias)
        .collect();
    assert_eq!(noms, vec!["staging"]);
}

#[test]
fn remove_host_ajoute_puis_retire_revient_a_l_etat_initial() {
    let _h = crate::testutil::temp_home();
    append_host(&host("temporaire")).unwrap();
    assert_eq!(parse_ssh_config().unwrap().len(), 1);
    remove_host("temporaire").unwrap();
    assert_eq!(parse_ssh_config().unwrap().len(), 0);
}

#[test]
fn remove_host_signale_un_alias_absent() {
    let _h = crate::testutil::temp_home();
    append_host(&host("existe")).unwrap();
    let e = remove_host("absent").unwrap_err().to_string();
    assert!(e.contains("introuvable"), "{e}");
}

#[test]
fn remove_host_ne_touche_pas_un_bloc_a_alias_multiples() {
    // `Host prod backup` partage des directives : retirer « prod » ne doit
    // pas casser « backup ». On laisse le bloc entier plutôt que d'abîmer
    // l'autre alias.
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "Host prod backup\n  User root\n").unwrap();
    let e = remove_host("prod").unwrap_err().to_string();
    // Le refus est délibéré, mais « prod » est bien listé : le message dit
    // « plusieurs alias » et nomme le bloc, pas « introuvable ».
    assert!(e.contains("plusieurs alias"), "{e}");
    assert!(e.contains("Host prod backup"), "{e}");
    assert!(!e.contains("introuvable"), "{e}");
}

#[test]
fn update_host_dit_plusieurs_alias_sur_un_bloc_a_noms_multiples() {
    // Même message pour une édition de « prod » dans un bloc
    // `Host prod backup`.
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "Host prod backup\n  User root\n").unwrap();
    let e = update_host("prod", &host("prod")).unwrap_err().to_string();
    assert!(e.contains("plusieurs alias"), "{e}");
    assert!(e.contains("Host prod backup"), "{e}");
    assert!(!e.contains("introuvable"), "{e}");
}

// Vrai si aucun `\n` du texte n'est « nu » (non précédé de `\r`) : la marque
// qu'un fichier CRLF n'a pas été partiellement converti en LF.
fn aucun_lf_nu(s: &str) -> bool {
    let b = s.as_bytes();
    b.iter()
        .enumerate()
        .all(|(i, &c)| c != b'\n' || (i > 0 && b[i - 1] == b'\r'))
}

#[test]
fn un_fichier_crlf_reste_en_crlf_apres_suppression() {
    // Un `~/.ssh/config` CRLF (Bloc-notes, dotfiles versionnés sous Windows)
    // ne doit pas passer en LF au premier retrait : `git diff` montrerait
    // toutes les lignes au lieu d'une.
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "Host a\r\n  HostName 1\r\n\r\nHost b\r\n  HostName 2\r\n",
    )
    .unwrap();
    remove_host("a").unwrap();
    let apres = std::fs::read_to_string(&path).unwrap();
    assert!(aucun_lf_nu(&apres), "LF nu introduit : {apres:?}");
    assert!(apres.contains("Host b\r\n  HostName 2\r\n"), "{apres:?}");
    assert!(!apres.contains("Host a"), "{apres:?}");
}

#[test]
fn un_fichier_crlf_reste_en_crlf_apres_edition() {
    // Idem pour `update_host` : éditer un hôte d'un fichier CRLF ne doit
    // toucher que son bloc, pas les fins de ligne du reste.
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "Host a\r\n  HostName 1\r\n\r\nHost b\r\n  HostName 2\r\n",
    )
    .unwrap();
    update_host("a", &host("a")).unwrap();
    let apres = std::fs::read_to_string(&path).unwrap();
    assert!(aucun_lf_nu(&apres), "LF nu introduit : {apres:?}");
    assert!(apres.contains("Host b\r\n  HostName 2\r\n"), "{apres:?}");
}

#[test]
fn un_fichier_crlf_reste_en_crlf_apres_rangement() {
    // `set_host_folder_at` ne pose qu'une ligne `#Folder:` : le reste du
    // fichier CRLF doit rester octet pour octet identique, fins de ligne
    // comprises. Chemin emprunté aussi par `folders::rename_core`.
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let origine = "Host a\r\n  HostName x\r\n";
    std::fs::write(&path, origine).unwrap();
    set_host_folder_at(&path, "a", "prod").unwrap();
    let apres = std::fs::read_to_string(&path).unwrap();
    assert!(aucun_lf_nu(&apres), "LF nu introduit : {apres:?}");
    assert!(apres.contains("    #Folder: prod\r\n"), "{apres:?}");
    // Hors la ligne #Folder, le fichier est inchangé octet pour octet.
    let mut sans_folder = String::new();
    for l in apres.lines().filter(|l| !l.contains("#Folder:")) {
        sans_folder.push_str(l);
        sans_folder.push_str("\r\n");
    }
    assert_eq!(sans_folder, origine, "contenu altéré hors #Folder");
}

#[test]
fn append_host_conserve_le_crlf_du_fichier() {
    // `append_host` colle `render_host_block` (LF) à la fin du fichier : le
    // bloc ajouté doit suivre la fin de ligne d'un fichier CRLF.
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "Host a\r\n  HostName 1\r\n").unwrap();
    append_host(&host("b")).unwrap();
    let apres = std::fs::read_to_string(&path).unwrap();
    assert!(
        aucun_lf_nu(&apres),
        "bloc ajouté en LF dans un fichier CRLF : {apres:?}"
    );
    assert!(apres.contains("Host b\r\n"), "{apres:?}");
}

#[test]
fn set_host_folder_dit_plusieurs_alias_sur_un_bloc_a_noms_multiples() {
    // Glisser « a » de `Host a b` dans un dossier ne doit pas répondre
    // « Hôte « a » introuvable » : il est listé.
    let dir = std::env::temp_dir().join(format!("avash-multi-{}", rand::random::<u64>()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config");
    std::fs::write(&path, "Host a b\n  HostName x\n").unwrap();
    let e = set_host_folder_at(&path, "a", "prod")
        .unwrap_err()
        .to_string();
    assert!(e.contains("plusieurs alias"), "{e}");
    assert!(e.contains("Host a b"), "{e}");
    assert!(!e.contains("introuvable"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn set_host_folder_detecte_le_bloc_multi_alias_en_casse_mixte() {
    // `parse_config_str` accepte `HoSt` et la tabulation comme séparateur :
    // la détection du bloc à plusieurs alias doit les reconnaître aussi, sinon
    // `HoSt\ta b` retomberait sur « introuvable ».
    let dir = std::env::temp_dir().join(format!("avash-multi-cx-{}", rand::random::<u64>()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config");
    std::fs::write(&path, "HoSt\ta b\n  HostName x\n").unwrap();
    let e = set_host_folder_at(&path, "a", "prod")
        .unwrap_err()
        .to_string();
    assert!(e.contains("plusieurs alias"), "{e}");
    assert!(!e.contains("introuvable"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn set_host_folder_garde_introuvable_pour_un_vrai_absent() {
    // Aucun bloc ne cite « fantome » : le message « introuvable » reste juste.
    let dir = std::env::temp_dir().join(format!("avash-absent-{}", rand::random::<u64>()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config");
    std::fs::write(&path, "Host a b\n  HostName x\n").unwrap();
    let e = set_host_folder_at(&path, "fantome", "prod")
        .unwrap_err()
        .to_string();
    assert!(e.contains("introuvable"), "{e}");
    assert!(!e.contains("plusieurs alias"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn remove_host_garde_le_commentaire_qui_annonce_le_bloc_suivant() {
    // La ligne vide et le commentaire qui SUIVENT le bloc retiré annoncent le
    // bloc suivant (« # Staging » avant `Host staging`) : ils restent.
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "# Prod\nHost prod\n  HostName 1\n\n# Staging — note libre\nHost staging\n  HostName 2\n",
    )
    .unwrap();

    remove_host("prod").unwrap();

    let apres = std::fs::read_to_string(&path).unwrap();
    assert!(
        apres.contains("# Staging — note libre\nHost staging"),
        "la note sur staging doit rester devant son bloc :\n{apres}"
    );
    assert!(
        !apres.contains("HostName 1"),
        "prod aurait dû partir :\n{apres}"
    );
}

#[test]
fn remove_host_emporte_les_marqueurs_avash_du_bloc() {
    // Complément du cas précédent : un `#Tags:` non indenté que le parseur
    // rattache à prod (jusqu'au prochain Host/Match) doit partir AVEC prod,
    // sans que le tampon ne le prenne pour l'annonce du bloc suivant.
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "Host prod\n  HostName 1\n#Tags: x\n\n# Staging note\nHost staging\n  HostName 2\n",
    )
    .unwrap();

    remove_host("prod").unwrap();

    let apres = std::fs::read_to_string(&path).unwrap();
    assert!(
        !apres.contains("#Tags: x"),
        "le marqueur Avash aurait dû partir :\n{apres}"
    );
    assert!(
        apres.contains("# Staging note\nHost staging"),
        "l'annonce de staging doit rester :\n{apres}"
    );
}

#[test]
fn remove_host_garde_un_commentaire_de_fin_de_fichier() {
    // Bloc en fin de fichier suivi d'un commentaire : le tampon est réémis à
    // la fin, le commentaire survit à la suppression du dernier bloc.
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "Host last\n  HostName x\n\n# fin\n").unwrap();

    remove_host("last").unwrap();

    let apres = std::fs::read_to_string(&path).unwrap();
    assert!(
        apres.contains("# fin"),
        "commentaire de fin perdu :\n{apres}"
    );
    assert!(
        !apres.contains("HostName x"),
        "last aurait dû partir :\n{apres}"
    );
}

// ---------- update_host ----------

#[test]
fn update_host_remplace_le_bloc_sur_place() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "Host un\n  HostName 192.0.2.1\n\nHost prod\n  HostName 192.0.2.2\n  User old\n\nHost deux\n  HostName 192.0.2.3\n",
    )
    .unwrap();

    let mut modifie = host("prod");
    modifie.hostname = Some("198.51.100.9".into());
    modifie.user = Some("nouveau".into());
    update_host("prod", &modifie).unwrap();

    let hosts = parse_ssh_config().unwrap();
    // Ordre préservé : un, prod, deux.
    let noms: Vec<_> = hosts.iter().map(|h| h.alias.as_str()).collect();
    assert_eq!(noms, vec!["un", "prod", "deux"], "ordre casse");
    let p = hosts.iter().find(|h| h.alias == "prod").unwrap();
    assert_eq!(p.hostname.as_deref(), Some("198.51.100.9"));
    assert_eq!(p.user.as_deref(), Some("nouveau"));
}

#[test]
fn update_host_preserve_les_directives_non_gerees() {
    // Éditer un hôte depuis l'interface ne doit perdre aucune directive
    // qu'Avash ne gère pas (ForwardAgent, LocalForward, IdentitiesOnly…).
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "Host prod\n  HostName 192.0.2.2\n  User old\n  ForwardAgent yes\n  \
         LocalForward 8080 127.0.0.1:80\n  IdentitiesOnly yes\n  # note perso\n\nHost autre\n  HostName 192.0.2.3\n",
    )
    .unwrap();

    let mut modifie = host("prod");
    modifie.hostname = Some("198.51.100.9".into());
    modifie.user = Some("nouveau".into());
    update_host("prod", &modifie).unwrap();

    let texte = std::fs::read_to_string(&path).unwrap();
    for attendu in [
        "ForwardAgent yes",
        "LocalForward 8080 127.0.0.1:80",
        "IdentitiesOnly yes",
        "# note perso",
        "HostName 198.51.100.9",
        "User nouveau",
    ] {
        assert!(texte.contains(attendu), "« {attendu} » perdu :\n{texte}");
    }
    // L'ancienne valeur régénérée ne subsiste pas en double.
    assert!(
        !texte.contains("192.0.2.2"),
        "ancienne HostName restée :\n{texte}"
    );
    assert!(!texte.contains("User old"), "ancien User resté :\n{texte}");
    // L'hôte voisin et l'ordre sont intacts.
    let noms: Vec<_> = parse_ssh_config()
        .unwrap()
        .into_iter()
        .map(|h| h.alias)
        .collect();
    assert_eq!(noms, vec!["prod", "autre"]);
}

#[test]
fn update_host_gere_le_renommage() {
    let _h = crate::testutil::temp_home();
    append_host(&host("ancien")).unwrap();
    let mut renomme = host("ancien");
    renomme.alias = "nouveau".into();
    update_host("ancien", &renomme).unwrap();
    let noms: Vec<_> = parse_ssh_config()
        .unwrap()
        .into_iter()
        .map(|h| h.alias)
        .collect();
    assert_eq!(noms, vec!["nouveau"]);
}

#[test]
fn update_host_refuse_de_renommer_vers_un_alias_existant() {
    let _h = crate::testutil::temp_home();
    append_host(&host("a")).unwrap();
    append_host(&host("b")).unwrap();
    let mut collision = host("a");
    collision.alias = "b".into();
    let e = update_host("a", &collision).unwrap_err().to_string();
    assert!(e.contains("existe déjà"), "{e}");
}

#[test]
fn update_host_voit_les_alias_declares_dans_un_include_lors_d_un_renommage() {
    // L'unicité se vérifie sur la configuration COMPLÈTE (Include résolus) :
    // renommer « ancien » en « backup » quand un fichier inclus déclare déjà
    // « backup » est refusé, sinon OpenSSH, qui retient la PREMIÈRE
    // occurrence, joindrait la machine du fichier inclus.
    let _h = crate::testutil::temp_home();
    let ssh = repertoire_personnel().unwrap().join(".ssh");
    std::fs::create_dir_all(ssh.join("conf.d")).unwrap();
    std::fs::write(
        ssh.join("conf.d").join("prod.conf"),
        "Host backup\n    HostName 10.0.0.99\n",
    )
    .unwrap();
    std::fs::write(
        ssh.join("config"),
        "Include conf.d/*.conf\n\nHost ancien\n    HostName 10.0.0.1\n",
    )
    .unwrap();

    let mut collision = host("ancien");
    collision.alias = "backup".into();
    let e = update_host("ancien", &collision).unwrap_err().to_string();
    assert!(e.contains("existe déjà"), "{e}");
    let principal = std::fs::read_to_string(ssh.join("config")).unwrap();
    assert!(
        principal.contains("Host ancien"),
        "le bloc a été renommé malgré la collision : {principal}"
    );
    assert!(
        !principal.contains("Host backup"),
        "un second « backup » a été écrit dans le fichier principal : {principal}"
    );
}

#[test]
fn update_host_meme_alias_ne_declenche_pas_la_collision() {
    // Modifier sans renommer ne doit pas se heurter à « existe déjà ».
    let _h = crate::testutil::temp_home();
    append_host(&host("stable")).unwrap();
    let mut m = host("stable");
    m.user = Some("change".into());
    assert!(update_host("stable", &m).is_ok());
    assert_eq!(
        parse_ssh_config().unwrap()[0].user.as_deref(),
        Some("change")
    );
}

#[test]
fn update_host_garde_le_commentaire_qui_annonce_le_bloc_suivant() {
    // Comme pour `remove_host`, la ligne vide qui sépare le bloc réécrit du
    // suivant et la note qui annonce staging restent devant leur bloc.
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "# Prod\nHost prod\n  HostName 1\n\n# Staging — note libre\nHost staging\n  HostName 2\n",
    )
    .unwrap();

    let mut modifie = host("prod");
    modifie.hostname = Some("198.51.100.9".into());
    update_host("prod", &modifie).unwrap();

    let apres = std::fs::read_to_string(&path).unwrap();
    assert!(
        apres.contains("# Staging — note libre\nHost staging"),
        "la note sur staging doit rester devant son bloc :\n{apres}"
    );
    // Le bloc réécrit ne se colle pas à staging : une ligne vide sépare
    // encore les deux blocs.
    assert!(
        apres.contains("\n\n# Staging"),
        "le séparateur entre les deux blocs a été avalé :\n{apres}"
    );
    assert_eq!(
        parse_ssh_config().unwrap()[0].hostname.as_deref(),
        Some("198.51.100.9")
    );
}

/// Les éditeurs de blocs découpent comme le parseur : un bloc écrit `Host=b`
/// est un nouveau bloc, et retirer l'hôte « a » qui le précède ne l'emporte
/// pas.
#[test]
fn remove_host_s_arrete_a_un_bloc_ecrit_host_egal() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "Host a\n  HostName 192.0.2.1\n\nHost=b\n  HostName=192.0.2.2\n",
    )
    .unwrap();
    remove_host("a").unwrap();
    let apres = std::fs::read_to_string(&path).unwrap();
    assert_eq!(apres, "Host=b\n  HostName=192.0.2.2\n");
}

/// `update_host` doit trouver un bloc `Host=a` et reconnaître `HostName=…`
/// comme une directive qu'il régénère (sinon elle serait reconduite en
/// double), tout en gardant `ForwardAgent=yes`.
#[test]
fn update_host_edite_un_bloc_ecrit_cle_egal_valeur() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "Host=a\n  HostName=192.0.2.1\n  User = root\n  ForwardAgent=yes\n",
    )
    .unwrap();
    update_host("a", &host("a")).unwrap();
    let apres = std::fs::read_to_string(&path).unwrap();
    assert!(
        !apres.contains("192.0.2.1"),
        "ancienne adresse gardée : {apres}"
    );
    assert!(
        !apres.contains("root"),
        "ancien utilisateur gardé : {apres}"
    );
    assert!(apres.contains("ForwardAgent=yes"), "{apres}");
    let hotes = parse_config_str(&apres);
    assert_eq!(hotes.len(), 1, "{apres}");
    assert_eq!(hotes[0].hostname.as_deref(), Some("10.0.0.7"));
}

/// Même découpage pour le rangement en dossier.
#[test]
fn set_host_folder_range_un_bloc_ecrit_host_egal() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "Host = a\n  HostName=192.0.2.1\n").unwrap();
    set_host_folder_at(&path, "a", "prod").unwrap();
    let apres = std::fs::read_to_string(&path).unwrap();
    assert_eq!(apres, "Host = a\n  HostName=192.0.2.1\n    #Folder: prod\n");
}

/// Un commentaire sur la ligne `Host` (`Host prod # ancien serveur`) ne doit
/// pas empêcher les éditeurs de reconnaître le bloc de « prod ».
#[test]
fn les_editeurs_trouvent_un_bloc_host_suivi_d_un_commentaire() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let origine =
        "Host prod # ancien serveur\n  HostName 192.0.2.1\n\nHost b\n  HostName 192.0.2.2\n";
    std::fs::write(&path, origine).unwrap();
    set_host_folder_at(&path, "prod", "x").unwrap();
    assert!(std::fs::read_to_string(&path)
        .unwrap()
        .contains("HostName 192.0.2.1\n    #Folder: x\n"),);
    update_host("prod", &host("prod")).unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains("10.0.0.7"));
    remove_host("prod").unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "Host b\n  HostName 192.0.2.2\n"
    );
}

/// `remove_host` et `update_host` ne touchent pas aux suites de lignes vides
/// posées loin du bloc (bruit dans le `git diff` de dotfiles versionnés) :
/// seul le séparateur rendu orphelin par le bloc retiré part.
#[test]
fn retirer_ou_editer_un_hote_garde_les_lignes_vides_ailleurs() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    for fin in ["\n", "\r\n"] {
        let en = |s: &str| s.replace('\n', fin);
        // Trois lignes vides entre `a` et `b`, trois après `c` : posées par
        // l'utilisateur, sans rapport avec `cible`.
        let origine = en(
            "# tête\n\n\n\nHost a\n  HostName 1\n\n\n\nHost b\n  HostName 2\n\n\
                          Host cible\n  HostName 3\n\nHost c\n  HostName 4\n\n\n\n",
        );
        std::fs::write(&path, &origine).unwrap();
        remove_host("cible").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            en(
                "# tête\n\n\n\nHost a\n  HostName 1\n\n\n\nHost b\n  HostName 2\n\n\
                Host c\n  HostName 4\n\n\n\n"
            ),
            "retrait, fin de ligne {fin:?}"
        );

        std::fs::write(&path, &origine).unwrap();
        update_host("cible", &host("cible")).unwrap();
        let attendu = origine.replace(
            &en("Host cible\n  HostName 3\n"),
            &render_host_block(&host("cible"))
                .replace("    ", "  ")
                .replace('\n', fin),
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            attendu,
            "édition, fin de ligne {fin:?}"
        );
    }
}

/// Le séparateur rendu orphelin par le retrait part bien, que le
/// bloc soit en tête, au milieu (séparé par plusieurs lignes vides) ou en fin
/// de fichier, et les lignes vides propres au bloc suivant restent.
#[test]
fn retirer_un_hote_ne_laisse_pas_de_separateur_orphelin() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let cas = [
        // (fichier, alias retiré, attendu)
        (
            "Host x\n  HostName 1\n\nHost b\n  HostName 2\n",
            "x",
            "Host b\n  HostName 2\n",
        ),
        (
            "Host a\n  HostName 1\n\nHost x\n  HostName 2\n\nHost b\n  HostName 3\n",
            "x",
            "Host a\n  HostName 1\n\nHost b\n  HostName 3\n",
        ),
        (
            "Host a\n  HostName 1\n\n\nHost x\n  HostName 2\n\n\nHost b\n  HostName 3\n",
            "x",
            "Host a\n  HostName 1\n\n\nHost b\n  HostName 3\n",
        ),
    ];
    for (origine, alias, attendu) in cas {
        std::fs::write(&path, origine).unwrap();
        remove_host(alias).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            attendu,
            "{origine:?}"
        );
    }
}

/// `=Host b` ouvre un bloc pour OpenSSH ; les éditeurs doivent le voir comme
/// tel.
#[test]
fn remove_host_reconnait_un_bloc_au_mot_cle_vide() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "Host a\n  User ua\n=Host b\n  User ub\n").unwrap();
    remove_host("a").unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "=Host b\n  User ub\n"
    );
}

/// Retirer le DERNIER bloc ne laisse pas en fin de fichier le séparateur qui
/// le précédait, et un fichier sans saut de ligne final n'en gagne pas à un
/// retrait ou une édition. Vérifié à l'octet près, en LF et en CRLF.
#[test]
fn retirer_ou_editer_est_exact_en_fin_de_fichier() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    for fin in ["\n", "\r\n"] {
        let en = |s: &str| s.replace('\n', fin);
        std::fs::write(&path, en("Host a\n  HostName 1\n\nHost x\n  HostName 2\n")).unwrap();
        remove_host("x").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            en("Host a\n  HostName 1\n"),
            "dernier bloc retiré, {fin:?}"
        );

        let sans_fin = en("Host a\n  HostName 1\n\nHost b\n  HostName 2");
        std::fs::write(&path, &sans_fin).unwrap();
        remove_host("a").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            en("Host b\n  HostName 2"),
            "sans saut de ligne final, {fin:?}"
        );

        std::fs::write(&path, &sans_fin).unwrap();
        update_host("b", &host("b")).unwrap();
        let attendu = en(&format!(
            "Host a\n  HostName 1\n\n{}",
            render_host_block(&host("b"))
                .trim_end()
                .replace("    ", "  ")
        ));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            attendu,
            "édition sans saut de ligne final, {fin:?}"
        );
    }
}

/// `update_host` régénère les directives qu'il connaît : le commentaire de fin
/// de ligne posé par l'utilisateur (`Host prod # note`, `HostName srv # note`)
/// est reposé sur la directive régénérée, ou gardé seul si le champ a été
/// vidé.
#[test]
fn update_host_garde_les_commentaires_de_fin_de_ligne() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "Host prod # serveur principal\n  HostName srv # derrière le NAT\n  \
         User root # à changer\n  ProxyJump bastion # plus utile\n",
    )
    .unwrap();
    update_host("prod", &host("prod")).unwrap();
    let apres = std::fs::read_to_string(&path).unwrap();
    assert!(apres.contains("Host prod # serveur principal\n"), "{apres}");
    assert!(
        apres.contains("HostName 10.0.0.7 # derrière le NAT\n"),
        "{apres}"
    );
    assert!(apres.contains("User alice # à changer\n"), "{apres}");
    assert!(apres.contains("# plus utile\n"), "{apres}");
    let relu = parse_config_str(&apres);
    assert_eq!(relu.len(), 1, "{apres}");
    assert_eq!(relu[0].hostname.as_deref(), Some("10.0.0.7"));
    assert_eq!(relu[0].proxy_jump, None, "{apres}");
}

/// Une apostrophe dans un chemin de clé ou un nom d'utilisateur (`O'Brien`)
/// ne doit pas faire rejeter tout `~/.ssh/config` par `ssh` : la valeur est
/// guillemetée, et se relit telle quelle.
#[test]
fn une_apostrophe_ne_casse_pas_la_configuration() {
    let _h = temp_home();
    let h = SshHost {
        alias: "obrien".into(),
        hostname: Some("10.0.0.8".into()),
        user: Some("o'brien".into()),
        identity_file: Some(r"C:\Users\O'Brien\id".into()),
        ..Default::default()
    };
    append_host(&h).unwrap();
    let ecrit = std::fs::read_to_string(ssh_config_path()).unwrap();
    for ligne in ecrit.lines() {
        assert!(guillemets_apparies(ligne), "{ligne:?} dans {ecrit:?}");
    }
    let relu = resoudre_hote_dans(&ecrit, "obrien").unwrap();
    assert_eq!(relu.user.as_deref(), Some("o'brien"));
    assert_eq!(relu.identity_file.as_deref(), Some(r"C:\Users\O'Brien\id"));
}

/// `ssh` écarte une ligne de commentaire avant d'en lire les guillemets : un
/// dossier à apostrophe (`#Folder: Equipe/O'Brien`) ne fait pas rejeter le
/// fichier. Hors commentaire, un guillemet non refermé reste repéré.
#[test]
fn une_ligne_de_commentaire_n_a_pas_de_guillemets_a_apparier() {
    for ligne in [
        "    #Folder: Equipe/O'Brien",
        "#Tags: l'equipe",
        "\t# \"ouvert",
        "#",
    ] {
        assert!(guillemets_apparies(ligne), "{ligne:?}");
    }
    for ligne in [
        "    User o'brien",
        "    HostName \"essai.invalid",
        "Host a#'b",
    ] {
        assert!(!guillemets_apparies(ligne), "{ligne:?}");
    }
}

/// Un hôte rangé dans un dossier à apostrophe s'écrit, se relit avec son
/// dossier, et chaque ligne écrite reste acceptée par `ssh`.
#[test]
fn un_dossier_a_apostrophe_ne_casse_pas_la_configuration() {
    let _h = temp_home();
    let h = SshHost {
        alias: "obrien".into(),
        hostname: Some("127.0.0.1".into()),
        folder: "Equipe/O'Brien".into(),
        ..Default::default()
    };
    append_host(&h).unwrap();
    let ecrit = std::fs::read_to_string(ssh_config_path()).unwrap();
    for ligne in ecrit.lines() {
        assert!(guillemets_apparies(ligne), "{ligne:?} dans {ecrit:?}");
    }
    let relu = parse_config_str(&ecrit);
    assert_eq!(relu.len(), 1, "{ecrit:?}");
    assert_eq!(relu[0].folder, "Equipe/O'Brien");
}

/// Là où rien de légitime n'en contient, un guillemet est refusé : alias,
/// `HostName`, `ProxyJump`.
#[test]
fn un_guillemet_est_refuse_la_ou_il_casserait_la_configuration() {
    let _h = temp_home();
    let base = || SshHost {
        alias: "srv".into(),
        ..Default::default()
    };
    let refuses = [
        SshHost {
            alias: "l'hote".into(),
            ..base()
        },
        SshHost {
            alias: "a\"b".into(),
            ..base()
        },
        SshHost {
            hostname: Some("srv'x".into()),
            ..base()
        },
        SshHost {
            proxy_jump: Some("bastion,l'autre".into()),
            ..base()
        },
    ];
    for h in refuses {
        assert!(append_host(&h).is_err(), "doit refuser : {h:?}");
    }
    assert!(!ssh_config_path().exists(), "rien n'est écrit");
}

/// Une barre oblique inverse que `ssh` prendrait pour un échappement s'écrit
/// doublée ; les autres restent telles quelles (`C:\Users\…`, `DOMAINE\alice`).
#[test]
fn une_valeur_ecrite_se_relit_telle_quelle() {
    for (valeur, ecrite) in [
        (r"C:\Users\Alice\.ssh\id", r"C:\Users\Alice\.ssh\id"),
        (
            r"C:\Users\Alice Exemple\id",
            r#""C:\Users\Alice Exemple\id""#,
        ),
        (r"C:\Users\Alice Exemple\", r#""C:\Users\Alice Exemple\\""#),
        (r"C:\Users\O'Brien\id", r#""C:\Users\O'Brien\id""#),
        (r"\\nas\cles\id", r"\\\\nas\cles\id"),
        (r"a\'b", r#""a\\'b""#),
        (r"DOMAINE\alice", r"DOMAINE\alice"),
        ("~/ma clé", "\"~/ma clé\""),
        (r"~/ma\ cle", r#""~/ma\ cle""#),
        // Une note reposée derrière elle serait avalée avec l'espace.
        ("fini\\", r"fini\\"),
    ] {
        assert_eq!(citer(valeur), ecrite);
        for windows in [false, true] {
            assert_eq!(
                arguments_sous(ecrite, windows),
                Some(vec![valeur.to_owned()]),
                "{ecrite}, windows : {windows}"
            );
        }
        let hote = SshHost {
            alias: "srv".into(),
            identity_file: Some(valeur.into()),
            ..Default::default()
        };
        let relu = parse_config_str(&render_host_block(&hote));
        assert_eq!(relu[0].identity_file.as_deref(), Some(valeur));
    }
}

/// Les deux barres d'un chemin réseau écrit à la main ne deviennent pas une seule
/// sous Windows ; ailleurs, la lecture est celle de `ssh`.
#[test]
fn un_chemin_reseau_garde_ses_deux_barres_sous_windows() {
    let lu = |v: &str, windows| arguments_sous(v, windows).unwrap().join("|");
    assert_eq!(lu(r"\\nas\cles\id", true), r"\\nas\cles\id");
    assert_eq!(lu(r#""\\nas\mes cles\id""#, true), r"\\nas\mes cles\id");
    assert_eq!(lu(r"\\\\nas\\cles\\id", true), r"\\nas\cles\id");
    assert_eq!(lu(r"\\nas\cles\id", false), r"\nas\cles\id");
    assert_eq!(lu(r"C:\\Users\\Alice", true), r"C:\Users\Alice");
}

/// Ranger un hôte ne touche qu'à la ligne `#Folder:` : un fichier aux fins de
/// ligne mêlées et sans saut de ligne final garde tout le reste à l'octet près.
#[test]
fn ranger_un_hote_ne_touche_pas_aux_autres_lignes() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let origine = "Host a\n  HostName x\n\nHost b\r\n  HostName y\r\n\nHost c\n  HostName z";
    std::fs::write(&path, origine).unwrap();
    set_host_folder_at(&path, "a", "prod").unwrap();
    let apres = std::fs::read_to_string(&path).unwrap();
    let sans_folder: String = apres
        .split_inclusive('\n')
        .filter(|l| !l.contains("#Folder:"))
        .collect();
    assert_eq!(sans_folder, origine, "{apres:?}");
    assert!(
        apres.contains("  HostName x\n    #Folder: prod\n"),
        "{apres:?}"
    );
    // Et sur le dernier bloc, sans saut de ligne final : la ligne posée ne se
    // colle pas à la précédente, et le retrait rend le fichier d'origine.
    set_host_folder_at(&path, "a", "").unwrap();
    set_host_folder_at(&path, "c", "x").unwrap();
    let apres = std::fs::read_to_string(&path).unwrap();
    assert!(
        apres.ends_with("  HostName z\n    #Folder: x\n"),
        "{apres:?}"
    );
    assert_eq!(parse_config_str(&apres).len(), 3);
}
/// La résolution des `Include` s'arrête à seize niveaux, comme OpenSSH : une
/// chaîne de fichiers tous distincts (qu'aucune garde de cycle n'arrête) est
/// lue jusqu'au seizième, et pas au-delà.
#[test]
fn une_chaine_d_include_s_arrete_au_seizieme_niveau() {
    let _h = crate::testutil::temp_home();
    let dir = ssh_config_path().parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    for n in 1..=20 {
        std::fs::write(
            dir.join(format!("niveau{n}")),
            format!(
                "Include niveau{}\nHost h{n}\n  HostName 192.0.2.{n}\n",
                n + 1
            ),
        )
        .unwrap();
    }
    std::fs::write(ssh_config_path(), "Include niveau1\n").unwrap();
    let noms: Vec<_> = parse_ssh_config()
        .unwrap()
        .into_iter()
        .map(|h| h.alias)
        .collect();
    assert!(noms.contains(&"h1".to_string()), "{noms:?}");
    assert!(noms.contains(&"h16".to_string()), "{noms:?}");
    assert!(
        !noms.contains(&"h17".to_string()),
        "dix-septième niveau lu : {noms:?}"
    );
}

/// Un nom de fichier peut porter une étoile littérale : quand l'étoile du
/// motif reprend sur ce caractère, c'est la suite du motif qui le juge, et le
/// `?` qui suit l'étoile le prend.
#[test]
fn glob_match_reprend_apres_l_etoile_sur_un_nom_qui_porte_une_etoile() {
    assert!(glob_match("*?", "a*"));
    assert!(glob_match("*?b", "a*b"));
    assert!(!glob_match("*?b", "a*c"));
}

/// Un fichier qui s'ouvre sur une ligne vide est en LF, quelles que soient
/// les lignes suivantes, et le repérage ne lit pas avant le premier octet.
#[test]
fn un_fichier_qui_s_ouvre_sur_une_ligne_vide_reste_en_lf() {
    assert_eq!(fin_de_ligne("\nHost a\r\n  HostName x\r\n"), "\n");
    assert_eq!(fin_de_ligne("\r\nHost a\n"), "\r\n");
    assert_eq!(fin_de_ligne("Host a"), "\n");
    // Et l'ajout d'un hôte à un tel fichier passe, en LF.
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "\nHost a\n  HostName x\n").unwrap();
    append_host(&host("b")).unwrap();
    let texte = std::fs::read_to_string(&path).unwrap();
    assert!(!texte.contains('\r'), "{texte:?}");
    assert_eq!(parse_config_str(&texte).len(), 2);
}

/// Seul un bloc à PLUSIEURS noms explique qu'un alias ne soit pas éditable :
/// un bloc à un seul alias n'en est pas un, sans quoi le message dirait
/// « plusieurs alias » d'un bloc qui n'en a qu'un.
#[test]
fn un_bloc_a_un_seul_alias_n_est_pas_un_bloc_a_plusieurs_alias() {
    assert_eq!(bloc_multi_alias_citant("Host a\n  HostName x\n", "a"), None);
    assert_eq!(
        bloc_multi_alias_citant("Host a b\n  HostName x\n", "a").as_deref(),
        Some("a b")
    );
    assert_eq!(bloc_multi_alias_citant("Host a b\n", "c"), None);
}

/// Un commentaire libre écrit au MILIEU du bloc édité (une autre directive le
/// suit) appartient à ce bloc : il est reconduit avec les directives qu'Avash
/// ne gère pas, et les lignes vides intérieures sont jetées, pas l'inverse.
#[test]
fn update_host_reconduit_un_commentaire_interieur_et_jette_les_lignes_vides() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "Host prod\n  HostName 192.0.2.2\n  # note interne\n\n  ForwardAgent yes\n\
         Host autre\n  HostName 192.0.2.3\n",
    )
    .unwrap();
    let modifie = SshHost {
        alias: "prod".into(),
        hostname: Some("198.51.100.9".into()),
        ..Default::default()
    };
    update_host("prod", &modifie).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "Host prod\n  HostName 198.51.100.9\n  # note interne\n  ForwardAgent yes\n\
         Host autre\n  HostName 192.0.2.3\n"
    );
}

/// Les marqueurs `#Tags:` et `#Folder:` du bloc édité sont régénérés depuis
/// l'hôte, jamais reconduits : l'ancien marqueur resté à côté du nouveau
/// laisserait l'hôte sous ses anciennes étiquettes ou dans deux dossiers.
#[test]
fn update_host_ne_double_ni_les_etiquettes_ni_le_dossier() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "Host prod\n  HostName 192.0.2.2\n  #Tags: ancienne\n  #Folder: vieux/dossier\n  \
         ForwardAgent yes\n",
    )
    .unwrap();
    let modifie = SshHost {
        alias: "prod".into(),
        hostname: Some("192.0.2.2".into()),
        tags: vec!["neuve".into()],
        folder: "nouveau".into(),
        ..Default::default()
    };
    update_host("prod", &modifie).unwrap();
    let texte = std::fs::read_to_string(&path).unwrap();
    assert_eq!(texte.matches("#Tags:").count(), 1, "{texte}");
    assert_eq!(texte.matches("#Folder:").count(), 1, "{texte}");
    assert!(!texte.contains("ancienne"), "{texte}");
    assert!(!texte.contains("vieux/dossier"), "{texte}");
    assert!(texte.contains("ForwardAgent yes"), "{texte}");
    let relu = &parse_config_str(&texte)[0];
    assert_eq!(relu.tags, vec!["neuve".to_string()]);
    assert_eq!(relu.folder, "nouveau");
}

/// `set_host_folder` range dans le `~/.ssh/config` du répertoire personnel,
/// et dit quand l'hôte n'y est pas.
#[test]
fn set_host_folder_range_dans_le_config_du_repertoire_personnel() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "Host prod\n  HostName 10.0.0.1\n").unwrap();
    set_host_folder("prod", "equipes/acme").unwrap();
    let texte = std::fs::read_to_string(&path).unwrap();
    assert!(texte.contains("#Folder: equipes/acme"), "{texte}");
    assert!(set_host_folder("absent", "x").is_err());
}

/// Quand aucun des hôtes à ranger n'est dans le fichier, rien n'est écrit :
/// le `config` de l'utilisateur n'est pas remplacé par une copie pour rien.
/// Un seul hôte trouvé suffit à écrire, les autres sont rendus.
#[cfg(unix)]
#[test]
fn ranger_des_hotes_tous_introuvables_ne_reecrit_pas_le_fichier() {
    use std::os::unix::fs::MetadataExt as _;
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "Host a\n  HostName x\n").unwrap();
    let inode = std::fs::metadata(&path).unwrap().ino();
    let absent = ("absent".to_owned(), "dossier".to_owned());
    let manquants = ranger_hotes_at(&path, std::slice::from_ref(&absent), |_, _| {}).unwrap();
    assert_eq!(manquants, vec!["absent".to_owned()]);
    assert_eq!(
        std::fs::metadata(&path).unwrap().ino(),
        inode,
        "fichier remplacé alors que rien n'a changé"
    );
    let manquants = ranger_hotes_at(
        &path,
        &[absent, ("a".to_owned(), "dossier".to_owned())],
        |_, _| {},
    )
    .unwrap();
    assert_eq!(manquants, vec!["absent".to_owned()]);
    let texte = std::fs::read_to_string(&path).unwrap();
    assert!(texte.contains("#Folder: dossier"), "{texte}");
}

/// `valider_hote` applique les règles d'écriture de `~/.ssh/config` : les
/// cibles de fuzz d'import s'y fient pour écarter ce qui ne se réécrirait pas.
#[test]
fn valider_hote_refuse_ce_que_l_ecriture_refuserait() {
    valider_hote(&host("prod")).unwrap();
    let mut injection = host("prod");
    injection.hostname = Some("srv\n  ProxyCommand evil".into());
    assert!(valider_hote(&injection).is_err());
    assert!(valider_hote(&host("deux mots")).is_err());
    assert!(valider_hote(&host("")).is_err());
}

/// OpenSSH garde la première valeur lue : ajouté après `Host *`, un hôte
/// perdrait son propre utilisateur au profit de celui du motif.
#[test]
fn un_hote_ajoute_passe_avant_les_motifs_de_fin() {
    let _h = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let hote = SshHost {
        alias: "neuf".into(),
        hostname: Some("h".into()),
        user: Some("alice".into()),
        ..SshHost::default()
    };
    let bloc = "Host neuf\n    HostName h\n    User alice\n";
    for (avant, apres) in [
        (
            "Host a\n    HostName x\n\n# Pour tous\nHost *\n    User root\n",
            format!("Host a\n    HostName x\n\n{bloc}\n# Pour tous\nHost *\n    User root\n"),
        ),
        (
            "Host a\n    HostName x\nMatch all\n    User root",
            format!("Host a\n    HostName x\n\n{bloc}\nMatch all\n    User root"),
        ),
        (
            "Host *\r\n    User root\r\n",
            format!("{bloc}\nHost *\n    User root\n").replace('\n', "\r\n"),
        ),
        // Des motifs suivis d'hôtes : l'ordre voulu par l'utilisateur reste.
        (
            "Host *\n    Port 2\n\nHost a\n    HostName x\n",
            format!("Host *\n    Port 2\n\nHost a\n    HostName x\n\n{bloc}"),
        ),
    ] {
        std::fs::write(&path, avant).unwrap();
        append_host(&hote).unwrap();
        let lu = std::fs::read_to_string(&path).unwrap();
        assert_eq!(lu, apres);
        let resolu = resoudre_hote_dans(&lu, "neuf").unwrap();
        assert_eq!(resolu.user.as_deref(), Some("alice"));
    }
}
