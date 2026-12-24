use super::*;
use crate::avis::Avis;
use crate::tunnel::{load_defs, save_defs, TunnelDef, TunnelKind};
use crate::{fiche_hote, modifier_hote, ssh_config_path, update_host, SshHost};

fn poser(contenu: &str) -> std::path::PathBuf {
    let path = ssh_config_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, contenu).unwrap();
    path
}

fn renomme(ancien: &str, nouveau: &str) -> SshHost {
    SshHost {
        alias: nouveau.into(),
        ..fiche_hote(ancien).unwrap().unwrap()
    }
}

const CONF: &str = "Host bastion\n  HostName 192.0.2.10\n  User ops\n  Port 2222\n\nHost web\n  ProxyJump  relais,ops@bastion:23 # par bastion\n\nHost bastion-2 xbastion\n  ProxyJump bastion-2,\"bastion\"\n\nHost * !bastion\n  ProxyJump bastion\n";

/// Les rebonds, les négations et les tunnels suivent le nouveau nom, et lui seul ;
/// une seule annulation rend tout.
#[test]
fn ce_qui_cite_un_hote_renomme_le_suit() {
    let _h = crate::testutil::temp_home();
    let path = poser(CONF);
    let defs = ["bastion", "web"].map(|a| TunnelDef::new(a, TunnelKind::Dynamic, 1080, "", 0, ""));
    save_defs(&defs).unwrap();
    let (avis, copie) = modifier_hote("bastion", &renomme("bastion", "paris")).unwrap();
    assert_eq!(avis, []);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "Host paris\n  HostName 192.0.2.10\n  User ops\n  Port 2222\n\nHost web\n  ProxyJump  relais,ops@paris:23 # par bastion\n\nHost bastion-2 xbastion\n  ProxyJump bastion-2,\"paris\"\n\nHost * !paris\n  ProxyJump paris\n"
    );
    let noms = || {
        load_defs()
            .unwrap()
            .into_iter()
            .map(|d| d.alias)
            .collect::<Vec<_>>()
    };
    assert_eq!(noms(), ["paris", "web"]);
    copie.defaire().unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), CONF);
    assert_eq!(noms(), ["bastion", "web"]);
}

/// Le rebond d'un dossier suit aussi, et ses hôtes passent toujours par lui.
#[test]
fn le_rebond_d_un_dossier_suit_l_hote_renomme() {
    let _h = crate::testutil::temp_home();
    let path = poser("Host bastion\r\n  HostName 192.0.2.10\r\n\r\nHost web\r\n  HostName 10.0.0.1\r\n  #Folder: Prod\r\n");
    crate::reglages_dossier::regler_at(&path, "Prod", "", "", "bastion").unwrap();
    update_host("bastion", &renomme("bastion", "paris")).unwrap();
    let web = crate::resoudre_hote("web").unwrap();
    assert_eq!(web.proxy_jump.as_deref(), Some("paris"));
    let texte = std::fs::read_to_string(&path).unwrap();
    assert!(!texte.contains("bastion"), "{texte}");
    assert!(!texte.replace("\r\n", "").contains('\n'), "{texte:?}");
}

/// Ce qu'un fichier inclus, une commande ou une condition citent n'est pas
/// réécrit : l'avis donne les lignes.
#[test]
fn ce_qui_vit_ailleurs_est_signale() {
    let _h = crate::testutil::temp_home();
    let inclus = "Host db\n  ProxyJump bastion\n";
    let path = poser("Include equipe\nHost bastion\n  HostName 192.0.2.10\nHost app\n  ProxyCommand ssh -W %h:%p ops@bastion\nMatch originalhost bastion\n  Port 1\n");
    std::fs::write(path.with_file_name("equipe"), inclus).unwrap();
    let avis = update_host("bastion", &renomme("bastion", "paris")).unwrap();
    let lignes = [
        "ProxyJump bastion",
        "ProxyCommand ssh -W %h:%p ops@bastion",
        "Match originalhost bastion",
    ];
    let cite = Avis::EncoreCite {
        nom: "bastion".into(),
        lignes: lignes.map(str::to_owned).to_vec(),
    };
    assert_eq!(avis, [cite]);
    assert_eq!(
        std::fs::read_to_string(path.with_file_name("equipe")).unwrap(),
        inclus
    );
}

/// Un nom qu'un `ProxyJump` lirait autrement est refusé à un rebond, rien n'est
/// écrit ; à un hôte que personne ne cite, il reste permis.
#[test]
fn un_rebond_ne_prend_pas_un_nom_qu_on_lirait_autrement() {
    let _h = crate::testutil::temp_home();
    let path = poser(CONF);
    for nom in ["paris:1", "ops@paris", "a,b", "ssh://paris"] {
        assert!(
            update_host("bastion", &renomme("bastion", nom)).is_err(),
            "{nom}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), CONF);
    }
    poser("Host seul\n  HostName 192.0.2.1\n");
    update_host("seul", &renomme("seul", "ops@paris")).unwrap();
}

/// Des tunnels illisibles ne retiennent pas l'hôte : il est renommé, et c'est dit.
#[test]
fn des_tunnels_illisibles_n_empechent_pas_de_renommer() {
    let _h = crate::testutil::temp_home();
    let path = poser("Host web\n  HostName 192.0.2.1\n");
    let tunnels = crate::tunnel::defs_path();
    std::fs::create_dir_all(tunnels.parent().unwrap()).unwrap();
    std::fs::write(&tunnels, "{ pas une liste").unwrap();
    let avis = update_host("web", &renomme("web", "front")).unwrap();
    assert!(
        matches!(avis.as_slice(), [Avis::TunnelsNonSuivis { .. }]),
        "{avis:?}"
    );
    assert!(std::fs::read_to_string(&path)
        .unwrap()
        .starts_with("Host front\n"));
    assert_eq!(
        std::fs::read_to_string(&tunnels).unwrap(),
        "{ pas une liste"
    );
}

/// Ce que l'hôte tenait de son ancien nom et perd avec le nouveau est dit.
#[test]
fn un_heritage_perdu_au_renommage_est_dit() {
    let _h = crate::testutil::temp_home();
    poser(
        "Host web-1\n  HostName 10.0.0.1\n\nHost web-*\n  User deploy\n  ProxyCommand nc %h %p\n",
    );
    let avis = update_host("web-1", &renomme("web-1", "front")).unwrap();
    let perdu = |champ, avant: &str| Avis::HeritageChange {
        champ,
        avant: avant.into(),
        apres: String::new(),
    };
    // Sans sa commande, l'hôte serait joint en direct.
    assert_eq!(
        avis,
        [perdu("User", "deploy"), perdu("ProxyCommand", "nc %h %p")]
    );
}

/// Avant une suppression, on sait qui passe par ces hôtes : hôtes, dossiers,
/// tunnels, fichiers inclus compris. Ceux qu'on supprime ensemble ne comptent pas.
#[test]
fn on_sait_qui_passe_par_un_hote() {
    let _h = crate::testutil::temp_home();
    let path = poser("ProxyJump bastion\nInclude equipe\n\nHost bastion\n  HostName 192.0.2.10\nHost web\n  ProxyJump u@bastion\n  #Folder: Prod\n");
    std::fs::write(
        path.with_file_name("equipe"),
        "Host db\n  ProxyJump bastion\n",
    )
    .unwrap();
    crate::reglages_dossier::regler_at(&path, "Prod", "", "", "bastion").unwrap();
    save_defs(&[TunnelDef::new(
        "bastion",
        TunnelKind::Dynamic,
        1080,
        "",
        0,
        "mandataire",
    )])
    .unwrap();
    let trouves = citations(&["bastion".into()]).unwrap();
    assert_eq!(trouves.hotes, ["*", "db", "web"]);
    assert_eq!(trouves.dossiers, ["Prod"]);
    assert_eq!(trouves.tunnels, ["mandataire"]);
    let ensemble = citations(&["bastion".into(), "web".into()]).unwrap();
    assert_eq!(ensemble.hotes, ["*", "db"]);
    assert_eq!(citations(&["web".into()]).unwrap(), Citations::default());
}

/// Un hôte peut s'appeler `none` : le renommer ne donne pas un rebond à ceux qui
/// écrivent `ProxyJump none`.
#[test]
fn proxyjump_none_ne_cite_personne() {
    let conf = "Host none\nHost web\n  ProxyJump none\nHost db\n  ProxyJump none,web\n";
    let suivi = super::suivre(conf, "none", "relais").unwrap();
    assert!(suivi.contains("Host web\n  ProxyJump none\n"), "{suivi}");
}
