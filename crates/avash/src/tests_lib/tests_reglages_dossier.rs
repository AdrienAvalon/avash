//! Réglages de dossier : le bloc posé, ce que `ssh` en lit, et ce que chaque
//! réécriture du fichier en fait.

use super::*;
use crate::testutil::HomeGuard;
use crate::{resoudre_hote_dans, ssh_config_path};

const CONF: &str = "# Mes serveurs
Host bastion
    HostName 10.0.0.1
    #Folder: Production

Host web-1
    HostName 10.0.0.2
    #Folder: Production

Host pg-1
    HostName 10.0.0.3
    User postgres
    #Folder: Production/Bases

Host perso
    HostName 10.0.0.9

# Pour tous
Host *
    User tous
    ServerAliveInterval 30
";

fn pret(conf: &str) -> HomeGuard {
    let garde = crate::testutil::temp_home();
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, conf).unwrap();
    garde
}

fn config() -> String {
    std::fs::read_to_string(ssh_config_path()).unwrap()
}

fn regler(dossier: &str, user: &str, cle: &str, rebond: &str) {
    regler_at(&ssh_config_path(), dossier, user, cle, rebond).unwrap();
}

fn hote(alias: &str, dossier: &str) -> SshHost {
    SshHost {
        alias: alias.into(),
        hostname: Some("10.0.0.7".into()),
        folder: dossier.into(),
        ..SshHost::default()
    }
}

/// Les hôtes que nomme le bloc de `dossier`.
fn membres(dossier: &str) -> Vec<String> {
    let texte = config();
    let mut lignes = texte
        .lines()
        .skip_while(|l| dossier_annonce(l).as_deref() != Some(dossier));
    lignes.next();
    lignes.next().map_or_else(Vec::new, |l| {
        l.split_whitespace().skip(1).map(str::to_owned).collect()
    })
}

fn utilisateur(alias: &str) -> Option<String> {
    resoudre_hote_dans(&config(), alias).unwrap().user
}

#[test]
fn le_bloc_se_pose_apres_les_hotes_et_avant_les_motifs() {
    let _g = pret(CONF);
    regler("Production", "deploy", "~/.ssh/prod", "bastion");
    let attendu = CONF.replace(
        "    HostName 10.0.0.9\n",
        "    HostName 10.0.0.9\n\n# Avash-Folder-Settings: Production\nHost web-1 pg-1\n    User deploy\n    IdentityFile ~/.ssh/prod\n    ProxyJump bastion\n",
    );
    assert_eq!(config(), attendu);
    let web = resoudre_hote_dans(&config(), "web-1").unwrap();
    assert_eq!(web.user.as_deref(), Some("deploy"));
    assert_eq!(web.identity_file.as_deref(), Some("~/.ssh/prod"));
    assert_eq!(web.proxy_jump.as_deref(), Some("bastion"));
    assert_eq!(web.hostname.as_deref(), Some("10.0.0.2"));
    assert_eq!(utilisateur("pg-1").as_deref(), Some("postgres"));
    let bastion = resoudre_hote_dans(&config(), "bastion").unwrap();
    assert_eq!(bastion.proxy_jump, None, "le rebond passerait par lui-même");
    assert_eq!(utilisateur("perso").as_deref(), Some("tous"));
    // Les hôtes nommés par le bloc ne se dédoublent pas dans la liste.
    assert_eq!(crate::parse_config_str(&config()).len(), 4);
}

#[test]
fn vider_les_reglages_rend_le_fichier_d_origine() {
    for conf in [
        CONF.to_owned(),
        CONF.replace('\n', "\r\n"),
        "Host a\n    HostName x\n    #Folder: Production\nHost *\n    User t\n".to_owned(),
        "Host *\n    User t\n\nHost a\n    HostName x\n    #Folder: Production\n".to_owned(),
        "Host a b\n    HostName x\n    #Folder: Production\n\n\n# fin\n".to_owned(),
    ] {
        let _g = pret(&conf);
        regler("Production", "deploy", "", "");
        assert_ne!(config(), conf);
        assert_eq!(
            config().matches("\r\n").count() > 0,
            conf.contains("\r\n"),
            "fin de ligne du fichier"
        );
        let une_fois = config();
        regler("Production", "deploy", "", "");
        assert_eq!(config(), une_fois, "reposer deux fois ne change rien");
        regler("Production", "", "", "");
        assert_eq!(config(), conf);
    }
}

#[test]
fn le_sous_dossier_l_emporte_sur_son_parent() {
    let conf = CONF.replace("    User postgres\n", "");
    let _g = pret(&conf);
    regler("Production", "deploy", "~/.ssh/prod", "");
    regler("Production/Bases", "dba", "", "");
    let pg = resoudre_hote_dans(&config(), "pg-1").unwrap();
    assert_eq!(pg.user.as_deref(), Some("dba"));
    assert_eq!(pg.identity_file.as_deref(), Some("~/.ssh/prod"));
    let etat = etat_at(&ssh_config_path(), "Production/Bases").unwrap();
    assert_eq!(etat.user.as_deref(), Some("dba"));
    assert_eq!(etat.herite.user.as_deref(), Some("deploy"));
    assert_eq!(etat.herite.identity_file.as_deref(), Some("~/.ssh/prod"));
    assert_eq!(etat.hotes, 1);
}

#[test]
fn le_bloc_suit_ajout_renommage_deplacement_et_suppression() {
    let _g = pret(CONF);
    regler("Production", "deploy", "", "");
    assert_eq!(membres("Production"), ["bastion", "web-1", "pg-1"]);

    crate::append_host(&hote("web-2", "Production")).unwrap();
    assert_eq!(membres("Production"), ["bastion", "web-1", "pg-1", "web-2"]);
    assert_eq!(utilisateur("web-2").as_deref(), Some("deploy"));

    crate::update_host("web-1", &hote("front", "Production")).unwrap();
    assert_eq!(membres("Production"), ["bastion", "front", "pg-1", "web-2"]);

    crate::set_host_folder("front", "").unwrap();
    assert_eq!(membres("Production"), ["bastion", "pg-1", "web-2"]);

    crate::remove_hosts(&["pg-1", "web-2"]).unwrap();
    assert_eq!(membres("Production"), ["bastion"]);
    assert_eq!(config().matches(MARQUEUR).count(), 1);
}

/// Des hôtes des deux côtés de `Host *` (fichier écrit à la main) : un bloc de
/// chaque côté, pour que leurs valeurs propres l'emportent toujours.
#[test]
fn des_hotes_de_part_et_d_autre_des_motifs_ont_chacun_leur_bloc() {
    let _g = pret(
        "Host a\n    #Folder: Lab\n\nHost *\n    Port 2222\n\nHost b\n    User moi\n    #Folder: Lab\n",
    );
    regler("Lab", "root", "", "");
    assert_eq!(config().matches(MARQUEUR).count(), 2);
    assert_eq!(utilisateur("a").as_deref(), Some("root"));
    assert_eq!(utilisateur("b").as_deref(), Some("moi"));
    assert_eq!(etat_at(&ssh_config_path(), "Lab").unwrap().hotes, 2);
}

#[test]
fn un_dossier_vide_garde_ses_reglages() {
    let _g = pret("Host a\n    HostName x\n    #Folder: Lab\n");
    regler("Lab", "root", "", "");
    crate::remove_host("a").unwrap();
    assert_eq!(membres("Lab"), [PERSONNE]);
    assert!(crate::parse_config_str(&config()).is_empty());
    assert_eq!(crate::resoudre_maillon_dans(&config(), "a").user, None);
    crate::append_host(&hote("b", "Lab")).unwrap();
    assert_eq!(membres("Lab"), ["b"]);
    assert_eq!(utilisateur("b").as_deref(), Some("root"));
}

#[test]
fn renommer_et_supprimer_le_dossier_emmenent_les_reglages() {
    let g = pret(CONF);
    let (rdp, reg) = (g.dir().join("rdp.yaml"), g.dir().join("folders.yaml"));
    let ssh = ssh_config_path();
    regler("Production", "deploy", "", "");
    regler("Production/Bases", "dba", "", "");
    crate::folders::rename_core(&ssh, &rdp, &reg, "Production", "Sites/Prod").unwrap();
    assert_eq!(membres("Sites/Prod"), ["bastion", "web-1", "pg-1"]);
    assert_eq!(membres("Sites/Prod/Bases"), ["pg-1"]);
    assert!(!config().contains("Settings: Production"));

    crate::folders::delete_core(&ssh, &rdp, &reg, "Sites").unwrap();
    assert!(!config().contains(MARQUEUR), "{}", config());
    assert_eq!(utilisateur("web-1").as_deref(), Some("tous"));
}

#[test]
fn renommer_un_dossier_sans_hote_emmene_ses_reglages() {
    let g = pret("Host a\n    HostName x\n");
    regler("Lab", "root", "", "");
    crate::folders::rename_core(
        &ssh_config_path(),
        &g.dir().join("rdp.yaml"),
        &g.dir().join("folders.yaml"),
        "Lab",
        "Essais",
    )
    .unwrap();
    assert_eq!(membres("Essais"), [PERSONNE]);
    assert_eq!(membres("Lab"), Vec::<String>::new());
}

#[test]
fn une_ligne_ajoutee_a_la_main_reste_dans_le_bloc() {
    let _g = pret(CONF);
    regler("Production", "deploy", "~/.ssh/a", "");
    let a_la_main = config().replace(
        "    IdentityFile ~/.ssh/a\n",
        "    IdentityFile ~/.ssh/a\n    # agent voulu\n    IdentityFile ~/.ssh/b\n    ForwardAgent yes\n",
    );
    std::fs::write(ssh_config_path(), &a_la_main).unwrap();
    regler("Production", "admin", "~/.ssh/a", "");
    assert_eq!(config(), a_la_main.replace("User deploy", "User admin"));
    regler("Production", "", "", "");
    assert!(config().contains("ForwardAgent yes"));
}

/// Trouvé par cargo-fuzz : un marqueur resté seul ne s'approprie pas l'hôte qui
/// le suit, que la réécriture effacerait.
#[test]
fn un_marqueur_reste_seul_ne_prend_pas_l_hote_suivant() {
    let seul = "# Avash-Folder-Settings: Lab\n";
    let hote = "Host a\n    HostName x\n    User u\n";
    for conf in [
        format!("{seul}{hote}"),
        format!("{seul}\n{hote}"),
        format!("{seul}# autre\n{hote}"),
        format!("{hote}{seul}"),
        format!("{seul}{seul}{hote}"),
    ] {
        assert_eq!(crate::parse_config_str(&conf).len(), 1, "{conf}");
        assert_eq!(
            resoudre_hote_dans(&conf, "a").unwrap().user.as_deref(),
            Some("u")
        );
        assert_eq!(extraire(&conf), (conf.replace(seul, ""), Vec::new()));
    }
}

/// Trouvé par cargo-fuzz : un marqueur en retrait annonce lui aussi le bloc qui
/// le suit, au lieu de finir le précédent.
#[test]
fn un_marqueur_en_retrait_annonce_le_bloc_suivant() {
    let conf = "# Avash-Folder-Settings: A\nHost x\n    User a\n  # Avash-Folder-Settings: B\nHost x\n    User b\n";
    let (nu, reglages) = extraire(conf);
    assert_eq!(nu, "");
    let vus: Vec<_> = reglages
        .iter()
        .map(|r| (r.dossier.as_str(), r.user.as_deref()))
        .collect();
    assert_eq!(vus, [("A", Some("a")), ("B", Some("b"))]);
}

#[test]
fn les_hotes_d_un_include_suivent_leur_dossier() {
    let g = pret("Include conf.d/*\n\nHost *\n    User tous\n");
    let inclus = ssh_config_path().parent().unwrap().join("conf.d");
    std::fs::create_dir_all(&inclus).unwrap();
    std::fs::write(
        inclus.join("a"),
        "Host inclus\n    HostName 10.0.0.4\n    #Folder: Lab\n",
    )
    .unwrap();
    regler("Lab", "root", "", "");
    assert_eq!(membres("Lab"), ["inclus"]);
    let conf = crate::configuration_resolue().unwrap();
    let h = resoudre_hote_dans(&conf, "inclus").unwrap();
    assert_eq!(h.user.as_deref(), Some("root"));
    drop(g);
}

#[test]
fn le_rebond_est_reconnu_par_son_nom_et_par_son_adresse() {
    for rebond in ["bastion", "ops@bastion:2222", "10.0.0.1", "relais, bastion"] {
        let _g = pret(CONF);
        regler("Production", "", "", rebond);
        assert_eq!(membres("Production"), ["web-1", "pg-1"], "{rebond}");
        let etat = etat_at(&ssh_config_path(), "Production").unwrap();
        assert_eq!((etat.hotes, etat.rebonds), (2, vec!["bastion".to_owned()]));
    }
}

#[test]
fn une_valeur_qui_injecterait_une_directive_est_refusee() {
    let _g = pret(CONF);
    let path = ssh_config_path();
    for (d, u, c, r) in [
        ("Production", "a\nProxyCommand x", "", ""),
        ("Production", "", "/cle\"", ""),
        ("Production", "", "", "bastion x"),
        ("", "deploy", "", ""),
        ("Prod\nHost *", "deploy", "", ""),
    ] {
        assert!(
            regler_at(&path, d, u, c, r).is_err(),
            "{d:?} {u:?} {c:?} {r:?}"
        );
    }
    assert_eq!(config(), CONF);
}

#[test]
fn un_alias_a_guillemet_orphelin_n_entre_pas_dans_le_bloc() {
    let _g = pret("Host \"x y\" sain\n    HostName h\n    #Folder: Lab\n");
    regler("Lab", "root", "", "");
    assert_eq!(membres("Lab"), ["sain"]);
}

/// Un rebond qui passe lui-même par un hôte du dossier : sans l'exclure lui
/// aussi, `ssh` se relancerait sans fin.
#[test]
fn le_rebond_du_rebond_reste_hors_du_bloc() {
    let conf = "Host bastion
    HostName 10.0.0.1
    ProxyJump relais

Host relais
    HostName 10.0.0.2
    #Folder: Lab

Host a
    HostName 10.0.0.3
    #Folder: Lab
";
    let garde = pret(conf);
    regler("Lab", "", "", "bastion");
    assert_eq!(membres("Lab"), ["a"]);
    assert_eq!(
        etat_at(&ssh_config_path(), "Lab").unwrap().rebonds,
        ["relais"]
    );

    // La même boucle, nouée par les réglages de deux dossiers.
    let _g = {
        drop(garde);
        pret("Host b1\n    HostName x\n    #Folder: L2\n\nHost b2\n    HostName y\n    #Folder: L1\n\nHost c\n    HostName z\n    #Folder: L1\n")
    };
    regler("L1", "", "", "b1");
    regler("L2", "", "", "b2");
    assert_eq!(membres("L1"), ["c"]);
    assert_eq!(membres("L2"), [PERSONNE]);
}

#[test]
fn deux_machines_derriere_la_meme_adresse_se_distinguent_par_leur_port() {
    let _g = pret("Host nat-1\n    HostName 1.2.3.4\n    Port 2201\n    #Folder: Lab\n\nHost nat-2\n    HostName 1.2.3.4\n    Port 2222\n    #Folder: Lab\n");
    regler("Lab", "", "", "ops@1.2.3.4:2222");
    assert_eq!(membres("Lab"), ["nat-1"]);
}

/// Un bloc à plusieurs alias ne se range pas : il garde les réglages du dossier
/// où il reste.
#[test]
fn un_bloc_a_plusieurs_alias_garde_ses_reglages() {
    let conf = "Host m1 m2\n    HostName x\n    #Folder: Prod\n\nHost a\n    HostName y\n    #Folder: Prod\n";
    let g = pret(conf);
    let (rdp, reg) = (g.dir().join("rdp.yaml"), g.dir().join("folders.yaml"));
    regler("Prod", "root", "", "");
    crate::folders::rename_core(&ssh_config_path(), &rdp, &reg, "Prod", "Q").unwrap();
    assert_eq!(
        (membres("Prod"), membres("Q")),
        (vec!["m1".to_owned(), "m2".into()], vec!["a".into()])
    );
    crate::folders::delete_core(&ssh_config_path(), &rdp, &reg, "Prod").unwrap();
    assert_eq!(utilisateur("m1").as_deref(), Some("root"));
}

/// Déclaré deux fois autour d'un motif, l'hôte garde ses valeurs propres.
#[test]
fn un_hote_declare_deux_fois_garde_ses_valeurs() {
    for (premier, second) in [("    #Folder: Lab\n", ""), ("", "    #Folder: Lab\n")] {
        let _g = pret(&format!(
            "Host a\n    HostName x\n{premier}\nHost *\n    Port 2222\n\nHost a\n    User moi\n{second}"
        ));
        regler("Lab", "root", "~/.ssh/lab", "");
        assert_eq!(membres("Lab"), ["a"]);
        let a = resoudre_hote_dans(&config(), "a").unwrap();
        assert_eq!(a.user.as_deref(), Some("moi"));
        assert_eq!(a.identity_file.as_deref(), Some("~/.ssh/lab"));
    }
}

/// Ce qu'on écrit à la main dans le bloc : citation, commentaire final, ordre
/// de `ProxyCommand` et `ProxyJump`.
#[test]
fn les_retouches_a_la_main_survivent_a_la_reecriture() {
    let _g = pret(CONF);
    regler("Production", "deploy", "", "");
    for lignes in [
        "    User deploy # ticket 42\n",
        "    User deploy\n    IdentityFile '~/.ssh/ma cle'\n",
        "    User deploy\n    ProxyCommand nc %h %p\n    ProxyJump bastion\n",
    ] {
        let conf = CONF.replace(
            "\n# Pour tous",
            &format!("\n# Avash-Folder-Settings: Production\nHost bastion web-1 pg-1\n{lignes}\n# Pour tous"),
        );
        std::fs::write(ssh_config_path(), &conf).unwrap();
        regler("Autre", "x", "", "");
        regler("Autre", "", "", "");
        assert_eq!(config(), conf);
    }
}

#[test]
fn un_alias_a_barre_oblique_finale_n_absorbe_pas_le_suivant() {
    let _g = pret("Host a\\\n    #Folder: Lab\n\nHost b\n    #Folder: Lab\n");
    regler("Lab", "root", "", "");
    assert_eq!(membres("Lab"), ["b"]);
}

/// La liste montre ce qu'une connexion emploiera, réglages de dossier et
/// motifs compris : le mot de passe se mémorise sous ce compte.
#[test]
fn la_liste_resolue_applique_dossier_et_motifs() {
    let _g = pret(CONF);
    regler("Production", "deploy", "", "bastion");
    let hotes = crate::hotes_resolus(&config());
    let vus: Vec<_> = hotes
        .iter()
        .map(|h| (h.alias.as_str(), h.user.as_deref(), h.proxy_jump.as_deref()))
        .collect();
    assert_eq!(
        vus,
        [
            ("bastion", Some("tous"), None),
            ("web-1", Some("deploy"), Some("bastion")),
            ("pg-1", Some("postgres"), Some("bastion")),
            ("perso", Some("tous"), None),
        ]
    );
}

/// Le vrai `ssh` lit le fichier produit comme Avash.
#[cfg(unix)]
#[test]
fn ssh_lit_les_memes_reglages() {
    let _g = pret(CONF);
    // Tel que la fenêtre le donne en exemple, espace comprise.
    regler(
        "Production",
        "deploy",
        "~/.ssh/prod",
        "bastion, ada@10.0.0.8:2222",
    );
    regler("Vide", "jamais", "", "");
    crate::append_host(&hote("web-2", "Production")).unwrap();
    for h in crate::parse_config_str(&config()) {
        let sortie = std::process::Command::new("ssh")
            .args(["-G", "-F"])
            .arg(ssh_config_path())
            .arg(&h.alias)
            .output();
        let sortie = match sortie {
            Ok(s) => s,
            Err(e) => {
                assert!(std::env::var_os("CI").is_none(), "ssh absent en CI : {e}");
                return;
            }
        };
        assert!(sortie.status.success(), "ssh refuse le fichier");
        let texte = String::from_utf8_lossy(&sortie.stdout).into_owned();
        let lu = |cle: &str| {
            texte
                .lines()
                .find_map(|l| l.strip_prefix(cle).map(|v| v.trim().to_owned()))
        };
        let resolu = resoudre_hote_dans(&config(), &h.alias).unwrap();
        assert_eq!(lu("user "), resolu.user, "{}", h.alias);
        assert_eq!(
            lu("proxyjump ").map(|v| v.replace(['[', ']'], "")),
            resolu.proxy_jump,
            "{}",
            h.alias
        );
        assert_eq!(
            lu("identityfile ").filter(|c| c.contains("prod")),
            resolu.identity_file,
            "{}",
            h.alias
        );
    }
}
