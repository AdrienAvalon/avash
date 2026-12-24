use super::*;

#[test]
fn une_cle_avec_espace_est_guillemetee_et_se_relit() {
    // Une valeur avec espace doit être guillemetée à l'écriture (sinon OpenSSH
    // rejette TOUTE la configuration) et déguillemetée à la lecture
    // (round-trip).
    let mut h = SshHost {
        alias: "prod".into(),
        hostname: Some("prod.example.com".into()),
        ..Default::default()
    };
    h.identity_file = Some(r"C:\Users\Alice Exemple\.ssh\id".into());
    let bloc = render_host_block(&h);
    assert!(
        bloc.contains(r#"IdentityFile "C:\Users\Alice Exemple\.ssh\id""#),
        "clé avec espace non guillemetée :\n{bloc}"
    );
    let relu = &parse_config_str(&bloc)[0];
    assert_eq!(
        relu.identity_file.as_deref(),
        Some(r"C:\Users\Alice Exemple\.ssh\id"),
        "la clé doit se relire sans les guillemets"
    );
    // Une clé sans espace n'est pas guillemetée.
    h.identity_file = Some("/home/u/.ssh/id".into());
    assert!(render_host_block(&h).contains("IdentityFile /home/u/.ssh/id"));
}

#[test]
fn validate_host_refuse_l_espace_dans_hostname_user_proxyjump() {
    let base = SshHost {
        alias: "a".into(),
        ..Default::default()
    };
    let avec = |f: fn(&mut SshHost)| {
        let mut h = base.clone();
        f(&mut h);
        validate_host(&h)
    };
    assert!(avec(|h| h.hostname = Some("un hote".into())).is_err());
    assert!(avec(|h| h.user = Some("alice exemple".into())).is_err());
    assert!(avec(|h| h.proxy_jump = Some("a b".into())).is_err());
    // Un guillemet est refusé partout ; l'espace dans IdentityFile passe.
    assert!(avec(|h| h.hostname = Some("a\"b".into())).is_err());
    assert!(avec(|h| h.identity_file = Some("/home/u/ma clé".into())).is_ok());
}

#[test]
fn validate_host_accepte_un_rebond_a_plusieurs_sauts() {
    // « bastion, relais:2200 » (virgule PUIS espace) est la forme que
    // l'interface donne en exemple, que `split_proxy_jump` découpe et
    // qu'OpenSSH enchaîne : elle doit rester réenregistrable.
    let avec_rebond = |v: &str| {
        validate_host(&SshHost {
            alias: "prod".into(),
            proxy_jump: Some(v.into()),
            ..Default::default()
        })
    };
    for bon in [
        "bastion, relais:2200",
        "bastion,deploy@10.0.0.1:2222",
        " bastion , relais ",
        "u@[2001:db8::1]:2222, bastion",
    ] {
        assert!(avec_rebond(bon).is_ok(), "devrait passer : {bon}");
    }
    // L'espace à l'intérieur d'un maillon reste refusée, par prudence : ssh
    // ne s'en plaint pas, il le lit de travers, « saut un.invalid » devenant
    // l'hôte « saut » suivi d'une commande distante « un.invalid ».
    for mauvais in ["bastion relais", "bastion, un relais", "a b"] {
        assert!(avec_rebond(mauvais).is_err(), "devrait échouer : {mauvais}");
    }
}

#[test]
fn validate_host_refuse_les_caracteres_de_controle() {
    // Les codes de contrôle C0 ne doivent jamais atteindre `~/.ssh/config` :
    // un `HostName srv\x1b]0;PWNED\x07` venu d'un export PuTTY hostile
    // repartirait vers le terminal à chaque `avash list` (titre de fenêtre
    // réécrit, presse-papiers manipulé par OSC 52, voire réponse d'une requête
    // d'état réinjectée comme une frappe sur certains émulateurs).
    let base = SshHost {
        alias: "prod".into(),
        ..Default::default()
    };
    let avec = |f: &dyn Fn(&mut SshHost)| {
        let mut h = base.clone();
        f(&mut h);
        validate_host(&h)
    };
    // ESC (début de toute séquence ANSI), BEL (fin d'un OSC), DEL, un C1
    // (0x9B, CSI sur un octet) et la tabulation, qui sépare la clé de la
    // valeur pour OpenSSH : aucun n'a sa place dans un champ.
    for c in ['\u{1b}', '\u{7}', '\u{7f}', '\u{9b}', '\t'] {
        let charge = format!("srv{c}x");
        assert!(
            avec(&|h| h.hostname = Some(charge.clone())).is_err(),
            "HostName devrait refuser U+{:04X}",
            c as u32
        );
        assert!(
            avec(&|h| h.user = Some(charge.clone())).is_err(),
            "User devrait refuser U+{:04X}",
            c as u32
        );
        assert!(
            avec(&|h| h.proxy_jump = Some(charge.clone())).is_err(),
            "ProxyJump devrait refuser U+{:04X}",
            c as u32
        );
        assert!(
            avec(&|h| h.identity_file = Some(format!("/home/u/{charge}"))).is_err(),
            "IdentityFile devrait refuser U+{:04X}",
            c as u32
        );
        assert!(
            avec(&|h| h.tags = vec![charge.clone()]).is_err(),
            "Tags devrait refuser U+{:04X}",
            c as u32
        );
        assert!(
            avec(&|h| h.folder = charge.clone()).is_err(),
            "Folder devrait refuser U+{:04X}",
            c as u32
        );
        // L'alias a sa propre validation : il finit sur la ligne `Host`, tout
        // aussi lue par le terminal.
        assert!(
            validate_host(&SshHost {
                alias: charge.clone(),
                ..Default::default()
            })
            .is_err(),
            "l'alias devrait refuser U+{:04X}",
            c as u32
        );
    }
    // Rien de légitime ne doit être devenu invalide au passage.
    assert!(avec(&|h| h.hostname = Some("prod.example.com".into())).is_ok());
    assert!(avec(&|h| h.identity_file = Some("/home/u/ma clé".into())).is_ok());
    assert!(avec(&|h| h.folder = "Prod/Bases".into()).is_ok());
    assert!(avec(&|h| h.tags = vec!["été".into(), "bases".into()]).is_ok());
}

#[test]
fn sans_controle_neutralise_une_sequence_ansi_avant_affichage() {
    // Durcir la seule écriture d'Avash ne protège pas d'un `~/.ssh/config`
    // déjà piégé par un autre outil : `avash list` neutralise alias, hôte et
    // rebond à l'affichage.
    let propre = sans_controle("srv\u{1b}]0;PWNED\u{7}");
    assert!(
        !propre.chars().any(char::is_control),
        "il reste un caractère de contrôle : {propre:?}"
    );
    assert_eq!(propre, "srv ]0;PWNED ");
    // Le texte inoffensif, accents compris, ne bouge pas.
    assert_eq!(sans_controle("prod.example.com"), "prod.example.com");
    assert_eq!(sans_controle("relais été"), "relais été");
}

#[test]
fn developper_tilde_resout_dans_le_repertoire_personnel() {
    // La forme `~/…` d'IdentityFile est développée : `~` seul et `~/x` visent
    // le HOME ; un chemin absolu ou relatif sans tilde reste inchangé.
    let g = crate::testutil::temp_home();
    assert_eq!(developper_tilde("~/.ssh/k"), g.dir().join(".ssh").join("k"));
    assert_eq!(developper_tilde("~"), g.dir().to_path_buf());
    assert_eq!(developper_tilde("/tmp/k"), PathBuf::from("/tmp/k"));
    assert_eq!(developper_tilde("k"), PathBuf::from("k"));
    // Un tilde qui n'est pas en tête n'est pas un raccourci de HOME.
    assert_eq!(developper_tilde("/a/~/b"), PathBuf::from("/a/~/b"));
}

#[test]
fn tags_lus_et_reecrits() {
    let cfg = "Host prod\n  HostName 10.0.0.1\n  #Tags: prod, web\n";
    let h = &parse_config_str(cfg)[0];
    assert_eq!(h.tags, vec!["prod", "web"]);
    // Round-trip : render puis relit les mêmes tags.
    let rendered = render_host_block(h);
    assert!(rendered.contains("#Tags: prod, web"), "{rendered}");
    assert_eq!(parse_config_str(&rendered)[0].tags, vec!["prod", "web"]);
}

#[test]
fn tags_hors_bloc_host_ignores() {
    // Un #Tags avant tout Host ne s'attache à rien.
    let h = parse_config_str("#Tags: orphelin\nHost a\n  HostName x\n");
    assert_eq!(h[0].tags, [] as [String; 0]);
}

#[test]
fn split_proxy_jump_decoupe_une_chaine() {
    let v = split_proxy_jump("ada@domaine@bastion");
    assert_eq!(v[0].user.as_deref(), Some("ada@domaine"));
    assert_eq!(v[0].host, "bastion");
    let v = split_proxy_jump("bastion, deploy@10.0.0.1:2222");
    assert_eq!(v.len(), 2);
    assert_eq!(
        v[0],
        HopSpec {
            user: None,
            host: "bastion".into(),
            port: None
        }
    );
    assert_eq!(
        v[1],
        HopSpec {
            user: Some("deploy".into()),
            host: "10.0.0.1".into(),
            port: Some(2222)
        }
    );
}

#[test]
fn split_proxy_jump_gere_none_et_vide() {
    assert_eq!(split_proxy_jump("none"), [] as [HopSpec; 0]);
    assert_eq!(split_proxy_jump(""), [] as [HopSpec; 0]);
    assert_eq!(split_proxy_jump("  ,  "), [] as [HopSpec; 0]);
}

// Un bastion IPv6 littéral s'écrit entre crochets (`[2001:db8::1]:2222`), la
// seule syntaxe qu'OpenSSH accepte en ProxyJump (`hpdelim` coupe une IPv6 nue
// au premier `:`, « Bad ProxyJump »). Les crochets ne doivent pas rester dans
// l'hôte : russh ne lit ni IP ni nom dans `"[2001:db8::1]"`.
#[test]
fn split_proxy_jump_retire_les_crochets_ipv6() {
    let v = split_proxy_jump("u@[2001:db8::1]:2222");
    assert_eq!(v.len(), 1);
    assert_eq!(
        v[0],
        HopSpec {
            user: Some("u".into()),
            host: "2001:db8::1".into(),
            port: Some(2222)
        }
    );

    // Même adresse sans port : les crochets tombent, port `None`.
    let sans_port = split_proxy_jump("[2001:db8::1]");
    assert_eq!(
        sans_port,
        vec![HopSpec {
            user: None,
            host: "2001:db8::1".into(),
            port: None
        }]
    );

    // Un port nul derrière les crochets reste refusé : morceau sans port,
    // la résolution le dira introuvable plutôt que de viser le port 0.
    let port_nul = split_proxy_jump("[2001:db8::1]:0");
    assert_eq!(port_nul[0].host, "2001:db8::1");
    assert_eq!(port_nul[0].port, None);

    // Crochet ouvrant sans fermant (saisie malformée) : on retire quand même
    // le `[` de tête pour tenir l'invariant « pas de crochet dans l'hôte »
    // gardé par la cible fuzz et le test de mutation. La résolution refusera
    // cet hôte de toute façon.
    let non_ferme = split_proxy_jump("[2001:db8::1");
    assert_eq!(non_ferme[0].host, "2001:db8::1");
    assert_eq!(non_ferme[0].port, None);
    assert!(!non_ferme[0].host.starts_with('['));

    // Crochets imbriqués (`[[h]:22`, cas trouvé par cargo-fuzz) : aucun crochet
    // ne doit subsister dans l'hôte.
    for pathologique in [
        "[[h]:22",
        "[[2001:db8::1]]",
        "[]",
        "[a]b]",
        "] a",
        "[ a",
        "a ]",
        "] a ]:2",
    ] {
        for hop in split_proxy_jump(pathologique) {
            assert!(
                !hop.host.contains(['[', ']']),
                "crochet gardé pour {pathologique:?} : {hop:?}"
            );
            assert_eq!(
                hop.host.trim(),
                hop.host,
                "hôte non rogné pour {pathologique:?} : {hop:?}"
            );
        }
    }
}

// Comportement documenté d'une IPv6 littérale SANS crochets : OpenSSH la
// refuse en ProxyJump, il n'y a donc pas de résultat « correct » à viser.
// On note ce que rend `split_proxy_jump` (découpe au dernier `:`, jamais
// entre crochets) pour que le choix soit visible et gardé : la forme entre
// crochets reste la seule voie vers un bastion IPv6 littéral.
#[test]
fn split_proxy_jump_ipv6_nue_reste_une_erreur_de_config() {
    let v = split_proxy_jump("2001:db8::1");
    // Le dernier groupe décimal (`1`) est pris pour un port : résultat
    // volontairement faux, comme une IPv6 nue l'est déjà pour OpenSSH.
    assert_eq!(v[0].host, "2001:db8:");
    assert_eq!(v[0].port, Some(1));
    // Aucun morceau ne conserve de crochet : invariant tenu même ici.
    assert!(!v[0].host.starts_with('['));
}

#[test]
fn parses_basic_config() {
    let cfg = r"
# commentaire
Host web
HostName 10.0.0.5
User alice
Port 2222
IdentityFile ~/.ssh/id_ed25519

Host db bastion
HostName 10.0.0.9
User root
";
    let hosts = parse_config_str(cfg);
    assert_eq!(hosts.len(), 3);
    assert_eq!(hosts[0].alias, "web");
    assert_eq!(hosts[0].port, Some(2222));
    assert_eq!(hosts[1].alias, "db");
    assert_eq!(hosts[2].alias, "bastion");
    assert_eq!(hosts[2].user, Some("root".into()));
}

#[test]
fn les_blocs_a_motif_sont_absents_de_la_liste_editable() {
    // La liste éditable ne montre que des hôtes connectables : un bloc à
    // joker (`Host db*`) n'en est pas un, on ne le liste donc pas. Ses valeurs
    // par défaut sont appliquées à la résolution (`resoudre_hote_dans`), comme
    // le fait `ssh`.
    let cfg = "Host db*\n  User admin\nHost prod-1\n  User root";
    let hosts = parse_config_str(cfg);
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].alias, "prod-1");
}

#[test]
fn les_valeurs_par_defaut_de_host_etoile_s_appliquent() {
    // Un `User`/`IdentityFile` posé dans `Host *` s'applique à chaque hôte :
    // `prod` prend l'utilisateur et la clé du `Host *`, comme `ssh prod`.
    let cfg = "Host *\n  User alice\n  IdentityFile ~/.ssh/id_ed25519\n\n\
               Host prod\n  HostName 10.0.0.1\n";
    let h = resoudre_hote_dans(cfg, "prod").expect("prod est un hôte littéral");
    assert_eq!(h.user.as_deref(), Some("alice"));
    assert_eq!(h.identity_file.as_deref(), Some("~/.ssh/id_ed25519"));
    assert_eq!(h.hostname.as_deref(), Some("10.0.0.1"));
    // Le tilde n'est PAS développé ici : la résolution le laisse au fichier,
    // les appelants (Target::from_alias…) appellent `developper_tilde`. Le
    // port reste vide, le défaut 22 étant appliqué par les appelants.
    assert_eq!(h.port, None);
}

#[test]
fn la_premiere_valeur_obtenue_est_retenue() {
    // Ordre du fichier : `Host *` en tête pose `User root` AVANT que le bloc
    // littéral `Host prod` ne pose `User alice`. OpenSSH retient la première
    // valeur obtenue : root l'emporte.
    let cfg = "Host *\n  User root\n\nHost prod\n  HostName 10.0.0.1\n  User alice\n";
    assert_eq!(
        resoudre_hote_dans(cfg, "prod").unwrap().user.as_deref(),
        Some("root"),
        "première valeur = Host *"
    );
    // Bloc littéral d'abord : c'est lui qui l'emporte alors (disposition
    // recommandée par le man, `Host *` en fin de fichier).
    let cfg2 = "Host prod\n  HostName 10.0.0.1\n  User alice\n\nHost *\n  User root\n";
    assert_eq!(
        resoudre_hote_dans(cfg2, "prod").unwrap().user.as_deref(),
        Some("alice"),
        "le bloc littéral vient avant"
    );
}

#[test]
fn la_premiere_occurrence_dans_un_meme_bloc_est_retenue() {
    // La règle « la première valeur obtenue est retenue » vaut aussi à
    // l'intérieur d'un même bloc : `User alice` puis `User root` donne
    // « alice », comme `ssh prod`.
    let cfg = "Host prod\n  HostName 10.0.0.1\n  HostName 10.0.0.2\n  \
               User alice\n  User root\n  Port 22\n  Port 2222\n  \
               IdentityFile ~/.ssh/premiere\n  IdentityFile ~/.ssh/seconde\n  \
               ProxyJump bastion\n  ProxyJump autre\n";

    let liste = parse_config_str(cfg);
    assert_eq!(liste.len(), 1);
    let h = &liste[0];
    assert_eq!(h.hostname.as_deref(), Some("10.0.0.1"), "HostName dupliqué");
    assert_eq!(h.user.as_deref(), Some("alice"), "User dupliqué");
    assert_eq!(h.port, Some(22), "Port dupliqué");
    assert_eq!(
        h.identity_file.as_deref(),
        Some("~/.ssh/premiere"),
        "IdentityFile dupliqué"
    );
    assert_eq!(
        h.proxy_jump.as_deref(),
        Some("bastion"),
        "ProxyJump dupliqué"
    );

    // Même règle à la résolution : les deux chemins partagent `blocs_bruts`.
    let r = resoudre_hote_dans(cfg, "prod").unwrap();
    assert_eq!(r.hostname.as_deref(), Some("10.0.0.1"));
    assert_eq!(r.user.as_deref(), Some("alice"));
    assert_eq!(r.port, Some(22));
    assert_eq!(r.identity_file.as_deref(), Some("~/.ssh/premiere"));
    assert_eq!(r.proxy_jump.as_deref(), Some("bastion"));

    // Un port refusé par OpenSSH (`Port 0`, « Bad port ») l'emporte comme chez lui :
    // le suivant ne passe pas pour celui de l'hôte, qui n'est pas joint. L'ordre
    // inverse est le cas qui discrimine : sans la règle « premier gagnant », le
    // `Port 0` final effaçait le 2222 déjà lu.
    let cfg_port_nul = "Host prod\n  HostName 10.0.0.1\n  Port 0\n  Port 2222\n";
    assert_eq!(resoudre_hote_dans(cfg_port_nul, "prod").unwrap().port, None);
    assert!(route_refusee(cfg_port_nul, "prod").is_some());
    let cfg_port_nul_apres = "Host prod\n  HostName 10.0.0.1\n  Port 2222\n  Port 0\n";
    assert_eq!(
        resoudre_hote_dans(cfg_port_nul_apres, "prod").unwrap().port,
        Some(2222)
    );
}

#[test]
fn une_valeur_vide_ne_compte_pas_comme_premiere_valeur() {
    // Un résidu de fusion manuelle (`HostName` sans argument, `User ""`) ne
    // compte pas comme première valeur : il masquerait la vraie valeur écrite
    // en dessous, et `hostname.unwrap_or(alias)` laisse passer `""`.
    let cfg = "Host prod\n  HostName\n  HostName 10.0.0.1\n  \
               User \"\"\n  User alice\n  IdentityFile\n  \
               IdentityFile ~/.ssh/prod\n  ProxyJump \"\"\n  ProxyJump bastion\n";

    let h = resoudre_hote_dans(cfg, "prod").unwrap();
    assert_eq!(h.hostname.as_deref(), Some("10.0.0.1"), "HostName vide");
    assert_eq!(h.user.as_deref(), Some("alice"), "User vide");
    assert_eq!(
        h.identity_file.as_deref(),
        Some("~/.ssh/prod"),
        "IdentityFile vide"
    );
    assert_eq!(h.proxy_jump.as_deref(), Some("bastion"), "ProxyJump vide");

    // Seule : une directive vide laisse le champ absent, jamais `Some("")`.
    // Le repli sur l'alias peut alors jouer.
    let seule = parse_config_str("Host prod\n  HostName\n  User \"\"\n");
    assert_eq!(seule[0].hostname, None);
    assert_eq!(seule[0].user, None);
}

#[test]
fn la_premiere_convention_avash_du_bloc_est_retenue() {
    // Les conventions `#Tags:`/`#Folder:` suivent aussi le premier-gagne dans
    // un bloc : un bloc recollé à la main garde l'étiquette d'origine.
    let cfg = "Host prod\n  #Tags: prod, linux\n  #Tags: brouillon\n  \
               #Folder: Equipe/Prod\n  #Folder: Corbeille\n  HostName 10.0.0.1\n";
    let h = &parse_config_str(cfg)[0];
    assert_eq!(h.tags, vec!["prod".to_string(), "linux".to_string()]);
    assert_eq!(h.folder, "Equipe/Prod");

    // Une liste vide ne compte pas comme première valeur non plus.
    let vide = "Host prod\n  #Tags:\n  #Tags: prod\n  #Folder:\n  \
                #Folder: Equipe\n  HostName 10.0.0.1\n";
    let h = &parse_config_str(vide)[0];
    assert_eq!(h.tags, vec!["prod".to_string()]);
    assert_eq!(h.folder, "Equipe");
}

#[test]
fn un_motif_de_negation_annule_le_bloc() {
    // `Host !prod *` : le `!prod` matche `prod` et annule tout le bloc, donc
    // `prod` n'hérite pas de son `User`. Un autre hôte, lui, en hérite.
    let cfg = "Host !prod *\n  User root\n\nHost prod\n  HostName 10.0.0.1\n\n\
               Host web\n  HostName 10.0.0.2\n";
    assert_eq!(resoudre_hote_dans(cfg, "prod").unwrap().user, None);
    assert_eq!(
        resoudre_hote_dans(cfg, "web").unwrap().user.as_deref(),
        Some("root")
    );
}

#[test]
fn un_alias_inconnu_ne_se_resout_pas() {
    // Sans bloc littéral, ce n'est pas un hôte connu d'Avash, même si
    // `Host *` le couvrirait : `resoudre_hote` rend alors `None`.
    let cfg = "Host *\n  User root\n";
    assert!(resoudre_hote_dans(cfg, "inexistant").is_none());
}

/// Un `~/.ssh/config` absent est une configuration vide, un fichier présent
/// mais illisible est une erreur : l'interface ne doit pas montrer « Aucun
/// hôte » pour un fichier illisible. Le fichier illisible est ici un
/// répertoire à sa place : la lecture échoue même pour root, contrairement à
/// un mode 0000.
#[test]
fn un_config_illisible_n_est_pas_un_config_vide() {
    let garde = crate::testutil::temp_home();
    assert!(
        parse_ssh_config().expect("absent : Ok").is_empty(),
        "un fichier absent vaut une configuration vide"
    );
    assert_eq!(configuration_resolue().expect("absent : Ok"), "");
    std::fs::create_dir_all(garde.dir().join(".ssh").join("config")).unwrap();
    let e = parse_ssh_config().expect_err("un fichier illisible est une erreur");
    assert!(
        e.to_string().contains("config"),
        "l'erreur nomme le fichier : {e}"
    );
    assert!(configuration_resolue().is_err());
}

/// La configuration lue une fois, `Include` résolus, pour que les appelants
/// qui résolvent plusieurs hôtes passent par `resoudre_hote_dans` au lieu de
/// relire le fichier (et ses inclus) une fois par hôte.
#[test]
fn la_configuration_resolue_porte_les_hotes_inclus() {
    let garde = crate::testutil::temp_home();
    let ssh = garde.dir().join(".ssh");
    std::fs::create_dir_all(ssh.join("config.d")).unwrap();
    std::fs::write(
        ssh.join("config"),
        "Include config.d/*\n\nHost principal\n  HostName 10.0.0.1\n\nHost *\n  User defaut\n",
    )
    .unwrap();
    std::fs::write(
        ssh.join("config.d").join("equipe"),
        "Host inclus\n  HostName 10.0.0.2\n",
    )
    .unwrap();
    let contenu = configuration_resolue().unwrap();
    let inclus = resoudre_hote_dans(&contenu, "inclus").expect("hôte d'un Include");
    assert_eq!(inclus.hostname.as_deref(), Some("10.0.0.2"));
    assert_eq!(
        inclus.user.as_deref(),
        Some("defaut"),
        "le Host * s'applique"
    );
    assert!(resoudre_hote_dans(&contenu, "principal").is_some());
    // Même résultat que la résolution qui relit le fichier.
    assert_eq!(resoudre_hote("inclus").unwrap().hostname, inclus.hostname);
}

/// Un verrou empoisonné par une panique ailleurs se reprend, avec ses données,
/// au lieu de faire paniquer à son tour chaque commande qui le prend.
#[test]
fn un_verrou_empoisonne_se_reprend_avec_ses_donnees() {
    let m = std::sync::Arc::new(std::sync::Mutex::new(vec![1]));
    let m2 = m.clone();
    let _ = std::thread::spawn(move || {
        let _g = m2.lock().unwrap();
        panic!("panique volontaire sous le verrou");
    })
    .join();
    assert!(m.is_poisoned(), "le décor : un verrou empoisonné");
    m.verrou().push(2);
    assert_eq!(*m.verrou(), vec![1, 2]);
}

/// Trois fichiers de `config.d` qui s'incluent chacun par motif feraient 3^16
/// lectures : chaque fichier n'est lu qu'une fois, et chaque hôte n'apparaît
/// qu'une fois.
#[test]
fn trois_fichiers_qui_s_incluent_par_motif_ne_figent_pas() {
    let garde = crate::testutil::temp_home();
    let ssh = garde.dir().join(".ssh");
    std::fs::create_dir_all(ssh.join("config.d")).unwrap();
    std::fs::write(ssh.join("config"), "Include ~/.ssh/config.d/*\n").unwrap();
    for nom in ["a", "b", "c"] {
        std::fs::write(
            ssh.join("config.d").join(nom),
            format!("Include ~/.ssh/config.d/*\n\nHost hote-{nom}\n  HostName 10.0.0.1\n"),
        )
        .unwrap();
    }
    let (envoi, reception) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = envoi.send(parse_ssh_config());
    });
    let hotes = reception
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("la résolution des Include doit terminer")
        .unwrap();
    let mut noms: Vec<_> = hotes.iter().map(|h| h.alias.as_str()).collect();
    noms.sort_unstable();
    assert_eq!(noms, ["hote-a", "hote-b", "hote-c"], "chaque hôte une fois");
}

/// OpenSSH sépare le mot-clé de sa valeur par des blancs OU par un seul `=`
/// entouré de blancs facultatifs (`strdelim` de `misc.c`, appelé par
/// `process_config_line`) : les quatre formes ci-dessous sont équivalentes
/// (vérifié par `ssh -G`).
#[test]
fn la_forme_cle_egal_valeur_vaut_la_forme_a_espace() {
    let reference = "Host prod\n  HostName example.com\n  User alice\n  Port 2222\n  \
                     IdentityFile ~/.ssh/prod\n  ProxyJump bastion\n";
    // `SshHost` n'implémente pas `PartialEq` : on compare leur rendu `Debug`.
    let attendu = format!("{:?}", parse_config_str(reference));
    let attendu_resolu = format!("{:?}", resoudre_hote_dans(reference, "prod"));
    assert!(attendu.contains("example.com"), "{attendu}");
    for sep in ["=", " =", "= ", " = ", "\t=\t", " "] {
        let cfg = format!(
            "Host{sep}prod\n  HostName{sep}example.com\n  User{sep}alice\n  Port{sep}2222\n  \
             IdentityFile{sep}~/.ssh/prod\n  ProxyJump{sep}bastion\n"
        );
        assert_eq!(
            format!("{:?}", parse_config_str(&cfg)),
            attendu,
            "séparateur {sep:?}"
        );
        assert_eq!(
            format!("{:?}", resoudre_hote_dans(&cfg, "prod")),
            attendu_resolu,
            "séparateur {sep:?}"
        );
    }
    // Un seul `=` est sauté, comme chez OpenSSH (`HostName==x` y donne
    // l'adresse `=x`) : le second appartient à la valeur.
    let double = parse_config_str("Host prod\n  HostName==x\n");
    assert_eq!(double[0].hostname.as_deref(), Some("=x"));
}

/// Un alias ou une valeur qui COMMENCE par `=` (`Host a =b`, `HostName==x`)
/// doit garder ce `=` une fois réécrit par `render_host_block` puis relu (cas
/// trouvé par cargo-fuzz, cible `config_ssh`).
#[test]
fn une_valeur_commencant_par_egal_survit_au_rendu() {
    for h in parse_config_str("Host a =b\n  HostName==x\n  User ==u\n") {
        let relu = parse_config_str(&render_host_block(&h));
        assert_eq!(relu.len(), 1, "{h:?}");
        assert_eq!(relu[0].alias, h.alias);
        assert_eq!(relu[0].hostname.as_deref(), Some("=x"));
        assert_eq!(relu[0].user.as_deref(), Some("=u"));
    }
}

/// Un commentaire de fin de ligne n'entre pas dans la valeur : OpenSSH coupe
/// la ligne (`argv_split` avec `terminate_on_comment`) au `#` qui OUVRE un mot,
/// hors guillemets. `srv#note` reste entier, et `"a # b"` garde son `#`.
#[test]
fn un_commentaire_de_fin_de_ligne_n_entre_pas_dans_la_valeur() {
    let cfg = "Host prod # serveur principal\n  HostName srv # note interne\n  \
               User alice\t#tabulation\n  Port 2222 # c\n  \
               IdentityFile \"~/ma cle\" # c\n  ProxyJump bastion #\n";
    let hotes = parse_config_str(cfg);
    assert_eq!(
        hotes.len(),
        1,
        "le commentaire de `Host` fait des hôtes : {hotes:?}"
    );
    let h = &hotes[0];
    assert_eq!(h.alias, "prod");
    assert_eq!(h.hostname.as_deref(), Some("srv"));
    assert_eq!(h.user.as_deref(), Some("alice"));
    assert_eq!(h.port, Some(2222), "Port 2222 # c");
    assert_eq!(h.identity_file.as_deref(), Some("~/ma cle"));
    assert_eq!(h.proxy_jump.as_deref(), Some("bastion"));
    assert_eq!(
        resoudre_hote_dans(cfg, "prod").unwrap().hostname.as_deref(),
        Some("srv")
    );

    // Ce qui n'est PAS un commentaire pour OpenSSH : `#` collé à un mot, ou
    // entre guillemets (doubles ou simples).
    let colle = parse_config_str("Host prod\n  HostName srv#note\n");
    assert_eq!(colle[0].hostname.as_deref(), Some("srv#note"));
    let guillemets = parse_config_str("Host prod\n  HostName \"a # b\"\n  User 'x # y' # c\n");
    assert_eq!(guillemets[0].hostname.as_deref(), Some("a # b"));
    assert_eq!(guillemets[0].user.as_deref(), Some("x # y"));
}

/// OpenSSH relit le mot-clé quand le premier découpage le laisse vide
/// (`=Host b`, ` = HostName zz`) et retire les guillemets d'un mot-clé
/// guillemeté (`"User" u1`). Vérifié par `ssh -G` : `=Host b` ouvre le bloc
/// `b`, `"User" u1` vaut `User u1`.
#[test]
fn un_mot_cle_vide_ou_guillemete_se_lit_comme_openssh() {
    let cfg = "Host a\n  User ua\n = HostName zz\n=Host b\n  \"User\" ub\n\"Host\" c\n  User uc\n";
    let a = resoudre_hote_dans(cfg, "a").unwrap();
    assert_eq!(a.user.as_deref(), Some("ua"));
    assert_eq!(a.hostname.as_deref(), Some("zz"));
    let b = resoudre_hote_dans(cfg, "b").expect("`=Host b` ouvre un bloc");
    assert_eq!(b.user.as_deref(), Some("ub"));
    let c = resoudre_hote_dans(cfg, "c").expect("`\"Host\" c` ouvre un bloc");
    assert_eq!(c.user.as_deref(), Some("uc"));
    // Deux mots-clés vides de suite (`==Host x`) : OpenSSH ignore la ligne.
    assert!(resoudre_hote_dans("==Host x\n  User u\n", "x").is_none());
    // Guillemet de mot-clé jamais fermé : ligne ignorée aussi.
    assert!(resoudre_hote_dans("\"Host x\n  User u\n", "x").is_none());
}

/// Un motif guillemeté qui contient ` #` (`Host "x #y"`, `Host 'a #b'`) n'est
/// pas coupé (OpenSSH non plus), mais la liste éditable le découpe aux blancs :
/// l'alias `#y"`, réécrit `Host #y"`, se relirait comme un commentaire et
/// l'hôte disparaîtrait (invariant de la cible de fuzz `config_ssh`).
#[test]
fn un_alias_qui_commencerait_par_diese_n_est_pas_liste() {
    for cfg in [
        "Host \"x #y\"\n  HostName h\n",
        "Host 'a #b'\n  HostName h\n",
    ] {
        for h in parse_config_str(cfg) {
            assert!(!h.alias.starts_with('#'), "{cfg:?} : {h:?}");
            let relu = parse_config_str(&render_host_block(&h));
            assert_eq!(relu.len(), 1, "{cfg:?} : bloc rendu illisible");
            assert_eq!(relu[0].alias, h.alias);
        }
    }
}

/// L'écriture refuse un mot qui commence par `#` : `Host #prod` est un
/// commentaire pour OpenSSH (hôte invisible) ; `User #root` vaut « Missing
/// argument » et fait rejeter TOUT le fichier par `ssh` ; `ProxyJump bastion,
/// #relais` est refusé de même (« Invalid `ProxyJump` ») ; `IdentityFile #cle`
/// perd la clé.
#[test]
fn l_ecriture_refuse_un_mot_qui_commence_par_diese() {
    let base = || SshHost {
        alias: "prod".into(),
        hostname: Some("10.0.0.1".into()),
        ..Default::default()
    };
    let refuses = [
        SshHost {
            alias: "#prod".into(),
            ..base()
        },
        SshHost {
            hostname: Some("#h".into()),
            ..base()
        },
        SshHost {
            user: Some("#root".into()),
            ..base()
        },
        SshHost {
            proxy_jump: Some("bastion, #relais".into()),
            ..base()
        },
        SshHost {
            proxy_jump: Some("#bastion".into()),
            ..base()
        },
        SshHost {
            identity_file: Some("#cle".into()),
            ..base()
        },
        SshHost {
            identity_file: Some("~/ma cle #perso".into()),
            ..base()
        },
    ];
    for h in refuses {
        let e = validate_host(&h)
            .expect_err(&format!("accepté : {h:?}"))
            .to_string();
        assert!(e.contains("« # »"), "message peu clair : {e}");
    }
    // Un `#` à l'intérieur d'un mot n'est pas un commentaire : accepté.
    let acceptes = [
        SshHost {
            user: Some("a#b".into()),
            ..base()
        },
        SshHost {
            identity_file: Some("~/cles/#perso".into()),
            ..base()
        },
        SshHost {
            tags: vec!["#urgent".into()],
            ..base()
        },
    ];
    for h in acceptes {
        validate_host(&h).unwrap_or_else(|e| panic!("refusé à tort : {h:?} : {e}"));
    }
}

/// OpenSSH compare les motifs `Host` à l'alias TEL QU'IL EST TAPÉ, casse
/// comprise (seul le `HostName` final est abaissé) : sous `Host prod` puis
/// `Host PROD`, l'alias `PROD` ne doit pas hériter de l'utilisateur et du port
/// de `prod`.
#[test]
fn un_bloc_host_distingue_la_casse_comme_openssh() {
    let cfg = "Host prod\n  User uu\n  Port 2222\nHost PROD\n  HostName srv2\n";
    let majuscule = resoudre_hote_dans(cfg, "PROD").expect("PROD est un hôte littéral");
    assert_eq!(majuscule.hostname.as_deref(), Some("srv2"));
    assert_eq!(majuscule.user, None, "User de `Host prod` appliqué à PROD");
    assert_eq!(majuscule.port, None, "Port de `Host prod` appliqué à PROD");
    let minuscule = resoudre_hote_dans(cfg, "prod").expect("prod est un hôte littéral");
    assert_eq!(minuscule.user.as_deref(), Some("uu"));
    assert_eq!(minuscule.port, Some(2222));
    assert_eq!(minuscule.hostname, None, "HostName de `Host PROD` appliqué");
    // Les motifs à joker et les négations suivent la même règle.
    let motifs = "Host *.Test !Bad.Test\n  User test\n  ProxyJump saut\n";
    assert_eq!(
        resoudre_maillon_dans(motifs, "db.Test").user.as_deref(),
        Some("test")
    );
    assert_eq!(resoudre_maillon_dans(motifs, "db.test").user, None);
    assert_eq!(
        resoudre_maillon_dans(motifs, "bad.Test").user.as_deref(),
        Some("test"),
        "`!Bad.Test` ne vise pas `bad.Test`"
    );
    assert_eq!(resoudre_maillon_dans(motifs, "Bad.Test").user, None);
    assert_eq!(mandataire_dans(motifs, "db.Test"), Some("ProxyJump"));
    assert_eq!(mandataire_dans(motifs, "db.test"), None);
}

/// Ce que `ssh -G` rend pour `alias` sous la configuration `cfg` : les lignes
/// `clé valeur`. `None` si `ssh` n'est pas installé (le test de référence se
/// passe alors, en le disant) ; tout autre échec est un échec du test.
fn ssh_g(cfg: &std::path::Path, alias: &str) -> Option<std::collections::BTreeMap<String, String>> {
    let sortie = match std::process::Command::new("ssh")
        .arg("-F")
        .arg(cfg)
        .args(["-G", "--", alias])
        .stdin(std::process::Stdio::null())
        .output()
    {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => panic!("ssh -G impossible à lancer : {e}"),
    };
    assert!(
        sortie.status.success(),
        "ssh -G {alias} a échoué : {}",
        String::from_utf8_lossy(&sortie.stderr)
    );
    Some(
        String::from_utf8_lossy(&sortie.stdout)
            .lines()
            .filter_map(|l| l.split_once(' '))
            .map(|(c, v)| (c.to_owned(), v.to_owned()))
            .collect(),
    )
}

/// Référence : pour chaque alias, Avash résout le même utilisateur, le même
/// port et le même `HostName` que `ssh -G`. Un champ qu'Avash laisse vide doit
/// être, chez OpenSSH, sa valeur par défaut : aucun des utilisateurs du
/// fichier, le port 22, l'alias abaissé pour `HostName`.
#[test]
fn la_casse_des_blocs_host_suit_ssh_g() {
    let cfg = "Host prod\n  User uu\n  Port 2222\nHost PROD\n  HostName srv2\n\
               Host *.Test !Bad.Test\n  User test\n  Port 2200\n";
    let dossier = std::env::temp_dir().join(format!("avash-ssh-g-{}", std::process::id()));
    std::fs::create_dir_all(&dossier).unwrap();
    let fichier = dossier.join("config");
    std::fs::write(&fichier, cfg).unwrap();
    let mut compares = 0;
    for alias in [
        "prod", "PROD", "Prod", "db.Test", "db.test", "DB.TEST", "Bad.Test", "bad.Test",
    ] {
        let Some(reference) = ssh_g(&fichier, alias) else {
            eprintln!("ssh introuvable : référence `ssh -G` non jouée");
            break;
        };
        let avash = resoudre_maillon_dans(cfg, alias);
        match &avash.user {
            Some(u) => assert_eq!(reference["user"], *u, "user de {alias}"),
            None => assert!(
                !["uu", "corp"].contains(&reference["user"].as_str()),
                "user de {alias} : ssh rend {}, Avash rien",
                reference["user"]
            ),
        }
        assert_eq!(
            reference["port"],
            avash.port.unwrap_or(22).to_string(),
            "port de {alias}"
        );
        assert_eq!(
            reference["hostname"],
            avash.hostname.unwrap_or_else(|| alias.to_ascii_lowercase()),
            "hostname de {alias}"
        );
        compares += 1;
    }
    let _ = std::fs::remove_dir_all(&dossier);
    assert!(compares == 0 || compares == 8, "référence jouée à moitié");
}

/// Chez OpenSSH, une directive écrite avant le premier `Host` vaut pour tous
/// les hôtes (vérifié par `ssh -G`).
#[test]
fn une_directive_avant_le_premier_host_vaut_pour_tous() {
    let conf = "User deploy\nPort 2222\nHost web\n  HostName w\n";
    let web = resoudre_hote_dans(conf, "web").expect("web déclaré");
    assert_eq!(web.user.as_deref(), Some("deploy"));
    assert_eq!(web.port, Some(2222));
    assert_eq!(web.hostname.as_deref(), Some("w"));
    // Le bloc implicite n'est pas un hôte de la liste.
    let liste: Vec<String> = parse_config_str(conf)
        .into_iter()
        .map(|h| h.alias)
        .collect();
    assert_eq!(liste, ["web"]);
}

/// Un `Include` rend la main au contexte du fichier appelant : une directive
/// écrite après lui ne tombe pas dans le dernier bloc du fichier inclus.
#[test]
fn une_directive_apres_un_include_revient_au_contexte_appelant() {
    let garde = crate::testutil::temp_home();
    let ssh = garde.dir().join(".ssh");
    std::fs::create_dir_all(ssh.join("config.d")).unwrap();
    std::fs::write(
        ssh.join("config"),
        "Include config.d/*\nUser deploy\nPort 2222\n\nHost a\n  Include inc\n  IdentityFile ~/.ssh/cle_a\n\nHost web\n  HostName w\n",
    )
    .unwrap();
    std::fs::write(
        ssh.join("config.d").join("equipe"),
        "Host inclus\n  HostName i\n",
    )
    .unwrap();
    std::fs::write(ssh.join("inc"), "Host autre\n  HostName o\n").unwrap();
    let conf = configuration_resolue().unwrap();
    // `ssh -G` : les directives globales écrites après l'Include valent pour
    // tous, l'hôte inclus compris.
    for alias in ["web", "inclus"] {
        let h = resoudre_hote_dans(&conf, alias).expect(alias);
        assert_eq!(h.user.as_deref(), Some("deploy"), "{alias}");
        assert_eq!(h.port, Some(2222), "{alias}");
    }
    // `IdentityFile` suit l'Include du bloc `a` : il revient à `a`, pas au
    // bloc `autre` du fichier inclus.
    let a = resoudre_hote_dans(&conf, "a").expect("a");
    assert_eq!(a.identity_file.as_deref(), Some("~/.ssh/cle_a"));
    let autre = resoudre_hote_dans(&conf, "autre").expect("autre");
    assert_eq!(autre.identity_file, None);
    // Les hôtes listés ne sont pas dédoublés par le retour de contexte.
    let mut liste: Vec<String> = parse_config_str(&conf)
        .into_iter()
        .map(|h| h.alias)
        .collect();
    liste.sort();
    assert_eq!(liste, ["a", "autre", "inclus", "web"]);
}

/// Une cible sous `ProxyCommand`, écrit dans son bloc ou hérité d'un motif,
/// est refusée en le nommant ; `ProxyJump` et `ProxyCommand none` ne le sont
/// pas.
#[test]
fn une_cible_sous_proxycommand_est_refusee_en_le_nommant() {
    let conf = "Host interne\n  HostName 10.0.0.5\n  ProxyCommand ssh -W %h:%p bastion\n\n\
                Host *.lan\n  ProxyCommand nc %h %p\n\nHost web.lan\n  HostName 10.0.0.6\n\n\
                Host saut\n  ProxyJump bastion\n\nHost direct\n  ProxyCommand none\n";
    for alias in ["interne", "web.lan"] {
        let refus = route_refusee(conf, alias).expect(alias);
        assert!(
            refus.contains("ProxyCommand") && refus.contains(alias),
            "{refus}"
        );
    }
    assert_eq!(route_refusee(conf, "saut"), None);
    assert_eq!(route_refusee(conf, "direct"), None);
}

/// Les rebonds se résolvent comme chez OpenSSH : utilisateur et port du
/// maillon d'abord, puis ceux de son bloc ; clé de la cible à défaut de la
/// sienne ; un maillon sous mandataire est refusé.
#[test]
fn les_rebonds_se_resolvent_comme_ssh() {
    let conf = "Host bastion\n  HostName 192.0.2.10\n  User saut\n  Port 2200\n\n\
                Host relais\n  ProxyCommand nc %h %p\n";
    let cle = std::path::PathBuf::from("/cle/cible");
    let hops = rebonds_dans(conf, Some("moi@bastion:2222, autre"), Some(&cle)).unwrap();
    assert_eq!(hops.len(), 2);
    assert_eq!(
        (
            hops[0].addr.as_str(),
            hops[0].port,
            hops[0].auth.user.as_str()
        ),
        ("192.0.2.10", 2222, "moi")
    );
    assert_eq!(hops[0].auth.key_path.as_ref(), Some(&cle));
    assert_eq!((hops[1].addr.as_str(), hops[1].port), ("autre", 22));
    assert!(rebonds_dans(conf, None, None).unwrap().is_empty());
    // Après un premier saut, `ssh` joint « relais » par `-J` : son propre
    // mandataire ne compte plus. C'est la chaîne que conseille le refus.
    let chaine = rebonds_dans(conf, Some("bastion,relais"), None).unwrap();
    assert_eq!(chaine.len(), 2);
    let e = rebonds_dans(conf, Some("relais"), None).err().unwrap();
    assert!(e.contains("ProxyCommand"), "{e}");
}

/// Un bloc `Match` est repéré quelle que soit l'écriture du mot-clé, même dans
/// un fichier inclus ; un commentaire ou un mot qui le contient ne compte pas.
#[test]
fn un_bloc_match_est_repere() {
    assert!(contient_match("Host a\n  User x\nMatch host b\n  Port 2\n"));
    assert!(contient_match("  match=all\n"));
    assert!(contient_match("Host a\nMATCH exec \"true\"\n"));
    assert!(!contient_match("Host a\n  # Match host b\n  User x\n"));
    assert!(!contient_match("Host matcher\n  HostName match.example\n"));
    assert!(!contient_match(""));
    // Après un `Include` sous `Match`, la marque de retour n'est pas un bloc.
    assert!(!contient_match("AvashContexte Match\n"));
}

/// Un `Include` écrit sous un bloc `Host`, dont le fichier déclare des hôtes,
/// est repéré, même plus profond ; en tête de fichier, sous `Host *`, ou pour
/// les seuls réglages du bloc, il ne l'est pas.
#[test]
fn un_include_sous_un_hote_est_repere() {
    let dossier =
        std::env::temp_dir().join(format!("avash-include-hote-{:016x}", rand::random::<u64>()));
    std::fs::create_dir_all(&dossier).unwrap();
    let avec_hote = dossier.join("avec-hote");
    std::fs::write(&avec_hote, "Host perso\n  HostName perso.example\n").unwrap();
    let reglages = dossier.join("reglages");
    std::fs::write(&reglages, "User equipe\nPort 2022\n").unwrap();
    let relais = dossier.join("relais");
    std::fs::write(&relais, format!("Include {}\n", avec_hote.display())).unwrap();
    let repere = |config: &str| contient_include_sous_un_hote(&resolve_includes(config, &dossier));
    let (a, r, l) = (avec_hote.display(), reglages.display(), relais.display());

    // En fin de fichier, donc dans le dernier bloc : repéré.
    assert!(repere(&format!(
        "Host principal\n  HostName p\n\nInclude {a}\n"
    )));
    // Dans un bloc, à travers un fichier relais : repéré.
    assert!(repere(&format!("Host a b\n  Include {l}\n")));
    // En tête, sous `Host *`, ou pour les seuls réglages du bloc : non.
    assert!(!repere(&format!(
        "Include {a}\nHost principal\n  HostName p\n"
    )));
    assert!(!repere(&format!("Host *\n  Include {a}\n")));
    assert!(!repere(&format!("Host principal\n  Include {r}\n")));
    // Sous `Match`, la note des blocs `Match` le dit déjà.
    assert!(!repere(&format!("Match all\n  Include {a}\n")));
    // Un fichier inclus absent n'est pas un hôte déclaré.
    assert!(!repere("Host x\n  Include /nulle/part/absent\n"));
    let _ = std::fs::remove_dir_all(&dossier);
}
/// Une barre oblique inverse protège le caractère qui la suit, comme dans
/// `argv_split` d'OpenSSH : une espace protégée ne commence pas un mot (le
/// `#` qui la suit reste dans la valeur), et un guillemet protégé n'ouvre pas
/// de citation (le commentaire qui suit est bien coupé).
#[test]
fn une_barre_oblique_inverse_protege_le_caractere_qui_la_suit() {
    assert_eq!(
        decouper_directive(r"IdentityFile ~/ma\ #cle"),
        ("IdentityFile", r"~/ma\ #cle")
    );
    assert_eq!(decouper_directive(r#"User a\" # note"#), ("User", r#"a\""#));
    assert_eq!(
        commentaire_final(r#"User a\" # note"#),
        Some("# note"),
        "le commentaire est reconnu pour être reconduit"
    );
}

/// Un mandataire écrit sous un bloc `Match` (dont Avash n'évalue pas les
/// conditions) ne s'applique à aucun hôte, même après un bloc `Host` qui le
/// visait ; et après un `Include`, c'est le contexte rétabli du fichier
/// appelant qui décide (global, `Host …` ou `Match`), pas le dernier bloc du
/// fichier inclus. Se tromper là ferait refuser une cible joignable, ou
/// joindre en direct une cible qui passe par un mandataire.
#[test]
fn un_mandataire_suit_le_bloc_match_et_le_contexte_retabli() {
    let sous_match = "Host srv\n  HostName 192.0.2.1\nMatch host srv\n  ProxyCommand nc %h %p\n";
    assert_eq!(mandataire_dans(sous_match, "srv"), None);
    assert_eq!(
        mandataire_dans("Match all\n  ProxyJump saut\n", "srv"),
        None
    );

    let global = format!("Host autre\n  User u\n{RETOUR_DE_CONTEXTE}\nProxyJump saut\n");
    assert_eq!(mandataire_dans(&global, "srv"), Some("ProxyJump"));
    let hote = format!("{RETOUR_DE_CONTEXTE} Host autre\nProxyCommand nc %h %p\n");
    assert_eq!(mandataire_dans(&hote, "srv"), None);
    assert_eq!(mandataire_dans(&hote, "autre"), Some("ProxyCommand"));
    let sous = format!("Host srv\n{RETOUR_DE_CONTEXTE} Match\nProxyJump saut\n");
    assert_eq!(mandataire_dans(&sous, "srv"), None);
}

/// `AVASH_HOME` prime sur le répertoire personnel du système (c'est ce qui
/// isole les tests, et sous Windows le seul moyen), et une valeur vide ne
/// compte pas : elle ferait écrire `.ssh/config` dans le répertoire courant.
#[test]
fn avash_home_prime_sur_le_repertoire_du_systeme_sauf_s_il_est_vide() {
    let garde = crate::testutil::temp_home();
    let ailleurs = garde.dir().join("ailleurs");
    garde.poser("HOME", ailleurs.to_str());
    assert_eq!(repertoire_personnel().as_deref(), Some(garde.dir()));
    garde.poser("AVASH_HOME", Some(""));
    assert_eq!(repertoire_personnel(), dirs::home_dir());
    assert_ne!(repertoire_personnel(), Some(std::path::PathBuf::new()));
}
