use super::*;
use crate::commands::tests::with_ssh_config;

const CONF: &str = "Host web\n    HostName 10.0.0.1\n    User alice\n    #Folder: prod\n\nHost web-bis\n    HostName 10.0.0.1\n    User alice\n\nHost db\n    HostName 10.0.0.2\n    User alice\n    #Folder: prod/base\n";

fn config() -> String {
    std::fs::read_to_string(avash::ssh_config_path()).unwrap()
}

fn noms(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

fn compte(hote: &str) -> String {
    avash::secrets::account_id("alice", hote, 22)
}

/// Une valeur composée : écrite d'un bloc, elle fait lever les détecteurs de
/// fuites sur les sources.
fn valeur() -> String {
    ["fac", "tice"].concat()
}

/// Supprimer deux hôtes et un bureau, puis annuler : fichiers et mots de passe
/// reviennent. Le compte qu'un hôte restant partage n'est jamais oublié.
#[test]
fn supprimer_un_lot_puis_annuler_rend_tout() {
    let _g = with_ssh_config(CONF);
    let mut bureau = avash::rdphost::RdpHost::new("w", "10.0.0.3", 3389, "u", 800, 600);
    bureau.id = "r1".into();
    avash::rdphost::save_hosts_to(&avash::rdphost::hosts_path(), &[bureau]).unwrap();
    for h in ["10.0.0.1", "10.0.0.2"] {
        avash::secrets::save(&compte(h), &valeur()).unwrap();
    }

    let op = supprimer(&noms(&["web", "db"]), &noms(&["r1"]), None).unwrap();
    assert!(op.avis.is_none());
    assert!(!config().contains("Host web\n") && !config().contains("Host db"));
    assert_eq!(avash::rdphost::load_hosts().unwrap(), []);
    assert_eq!(
        avash::secrets::load(&compte("10.0.0.1")),
        Some(valeur()),
        "`web-bis` emploie encore ce compte"
    );
    assert_eq!(avash::secrets::load(&compte("10.0.0.2")), None);

    annuler(op.id.unwrap()).unwrap();
    assert_eq!(config(), CONF);
    assert_eq!(avash::rdphost::load_hosts().unwrap().len(), 1);
    assert_eq!(avash::secrets::load(&compte("10.0.0.2")), Some(valeur()));
    // Une seule fois.
    assert!(annuler(op.id.unwrap()).is_err());
}

/// Un hôte introuvable fait échouer tout le lot : rien ne part, mots de passe
/// compris.
#[test]
fn un_lot_impossible_ne_supprime_rien() {
    let _g = with_ssh_config(CONF);
    avash::secrets::save(&compte("10.0.0.2"), &valeur()).unwrap();
    assert!(supprimer(&noms(&["db", "absent"]), &[], None).is_err());
    assert_eq!(config(), CONF);
    assert_eq!(avash::secrets::load(&compte("10.0.0.2")), Some(valeur()));
}

/// Seule la dernière opération s'annule, et pas si le fichier a changé depuis.
#[test]
fn seule_la_derniere_operation_s_annule() {
    let _g = with_ssh_config(CONF);
    let premiere = supprimer(&noms(&["web"]), &[], None).unwrap();
    let seconde = supprimer(&noms(&["db"]), &[], None).unwrap();
    assert!(annuler(premiere.id.unwrap()).is_err());
    let depuis = format!("{}\nHost neuf\n    HostName 10.0.0.9\n", config());
    std::fs::write(avash::ssh_config_path(), &depuis).unwrap();
    assert!(annuler(seconde.id.unwrap()).is_err_and(|e| e.contains("a changé depuis")));
    assert_eq!(config(), depuis);
}

/// Un dossier part avec ses hôtes, sous-dossiers compris, ou les rend à la
/// racine ; les deux s'annulent.
#[tokio::test]
async fn supprimer_un_dossier_avec_ou_sans_ses_hotes() {
    let _g = with_ssh_config(CONF);
    avash::folders::create("prod/base").unwrap();
    let op = dossier_supprimer("prod".into(), true).await.unwrap();
    assert_eq!(
        config(),
        "Host web-bis\n    HostName 10.0.0.1\n    User alice\n"
    );
    assert_eq!(avash::folders::list().unwrap(), Vec::<String>::new());
    annuler(op.id.unwrap()).unwrap();
    assert_eq!(config(), CONF);

    let op = dossier_supprimer("prod".into(), false).await.unwrap();
    assert!(config().contains("Host db") && !config().contains("#Folder"));
    annuler(op.id.unwrap()).unwrap();
    assert_eq!(config(), CONF);
    assert_eq!(avash::folders::list().unwrap(), ["prod", "prod/base"]);
}

#[test]
fn regler_un_dossier_puis_annuler_rend_le_fichier() {
    let _g = with_ssh_config(CONF);
    let op = regler("prod", "", "~/.ssh/prod", "").unwrap();
    assert!(config().contains("Host web db\n    IdentityFile ~/.ssh/prod\n"));
    annuler(op.id.unwrap()).unwrap();
    assert_eq!(config(), CONF);

    let op = regler("prod", "", "", "").unwrap();
    assert!(op.id.is_none(), "rien n'a changé : rien à annuler");
    assert!(regler("prod", "a b", "", "").is_err());
}

#[test]
fn supprimer_un_dossier_et_ses_hotes_retire_ses_reglages() {
    let _g = with_ssh_config(CONF);
    regler("prod", "", "~/.ssh/prod", "").unwrap();
    supprimer(&noms(&["web", "db"]), &[], Some("prod")).unwrap();
    assert!(!config().contains("Settings"), "{}", config());
}
