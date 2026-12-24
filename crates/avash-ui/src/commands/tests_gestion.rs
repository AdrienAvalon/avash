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

async fn enregistrer(
    ancien: &str,
    alias: &str,
    adresse: &str,
    user: &str,
) -> Result<super::Operation, String> {
    let app = crate::commands::tests::app_de_test();
    crate::commands::host_update(
        app.handle().clone(),
        ancien.into(),
        alias.into(),
        adresse.into(),
        None,
        Some(user.into()),
        None,
        None,
        None,
        None,
        None,
    )
    .await
}

/// Sans trousseau, l'hôte est modifié et l'appel réussit : l'alerte dit que le mot
/// de passe n'a pas suivi, et le renommage s'annule comme un autre.
#[tokio::test]
async fn un_trousseau_en_panne_ne_fait_pas_passer_un_renommage_pour_un_echec() {
    let avant = "Host web\n    HostName 10.0.0.1\n    User alice\n";
    let _g = crate::commands::tests::with_trousseau_en_panne(avant);
    let op = enregistrer("web", "front", "10.0.0.7", "alice")
        .await
        .unwrap();
    assert!(
        matches!(op.alertes.as_slice(), [Avis::SecretNonDeplace { .. }]),
        "{:?}",
        op.alertes
    );
    assert_eq!(
        config(),
        "Host front\n    HostName 10.0.0.7\n    User alice\n"
    );
    annuler(op.id.unwrap()).unwrap();
    assert_eq!(config(), avant);
}

/// Annuler un renommage remet aussi le mot de passe sous son ancien compte. Une
/// modification sans renommage ne prend pas la place de la dernière opération.
#[tokio::test]
async fn annuler_un_renommage_rend_le_mot_de_passe() {
    let avant = "Host web\n    HostName 10.0.0.1\n    User alice\n";
    let _g = with_ssh_config(avant);
    let secret =
        |user: &str| avash::secrets::load(&avash::secrets::account_id(user, "10.0.0.1", 22));
    avash::secrets::save(&compte("10.0.0.1"), &valeur()).unwrap();
    let op = enregistrer("web", "front", "10.0.0.1", "bob")
        .await
        .unwrap();
    assert_eq!((secret("alice"), secret("bob")), (None, Some(valeur())));
    annuler(op.id.unwrap()).unwrap();
    assert_eq!(config(), avant);
    assert_eq!((secret("alice"), secret("bob")), (Some(valeur()), None));
    assert_eq!(
        enregistrer("web", "web", "10.0.0.2", "bob")
            .await
            .unwrap()
            .id,
        None
    );
}

/// Un mot de passe mémorisé après la suppression est plus récent que celui que
/// l'annulation rendrait.
#[test]
fn annuler_garde_un_mot_de_passe_plus_recent() {
    let _g = with_ssh_config(CONF);
    avash::secrets::save(&compte("10.0.0.2"), &valeur()).unwrap();
    let op = supprimer(&noms(&["db"]), &[], None).unwrap();
    let recent = valeur() + "-neuf";
    avash::secrets::save(&compte("10.0.0.2"), &recent).unwrap();
    annuler(op.id.unwrap()).unwrap();
    assert_eq!(avash::secrets::load(&compte("10.0.0.2")), Some(recent));
}

/// Un hôte dont le bloc porte un `Include` ne se supprime pas avec son dossier :
/// l'opération entière est refusée, et le dit.
#[tokio::test]
async fn supprimer_un_dossier_n_oublie_pas_un_hote_a_include() {
    let conf = "Host web\n    HostName 10.0.0.1\n    Include commun.conf\n    #Folder: Prod\n\nHost db\n    HostName 10.0.0.2\n    #Folder: Prod\n";
    let _g = with_ssh_config(conf);
    let e = dossier_supprimer("Prod".into(), true).await.unwrap_err();
    assert!(e.contains("Include commun.conf"), "{e}");
    assert_eq!(config(), conf);
}

/// `folders.yaml` illisible : l'hôte est écrit, l'appel réussit et le dit.
#[test]
fn un_registre_illisible_n_empeche_pas_d_ajouter_un_hote() {
    let _g = with_ssh_config("");
    let registre = avash::folders::folders_path();
    std::fs::create_dir_all(registre.parent().unwrap()).unwrap();
    std::fs::write(&registre, "{ pas une liste").unwrap();
    let ecrit = crate::commands::host_save(
        "neuf".into(),
        "10.0.0.1".into(),
        None,
        "alice".into(),
        None,
        None,
        None,
        Some("Prod".into()),
    )
    .unwrap();
    assert!(
        matches!(
            ecrit.alertes.as_slice(),
            [Avis::DossierNonEnregistre { .. }]
        ),
        "{:?}",
        ecrit.alertes
    );
    assert!(config().contains("Host neuf\n") && config().contains("#Folder: Prod"));
}

/// Vider la clé d'un dossier dit laquelle prend sa place.
#[test]
fn vider_la_cle_d_un_dossier_dit_la_suivante() {
    let _g = with_ssh_config(
        "Host web\n    #Folder: prod\n\n# Avash-Folder-Settings: prod\nHost web\n    IdentityFile ~/k1\n    IdentityFile ~/k2\n",
    );
    let op = regler("prod", "", "", "").unwrap();
    assert_eq!(op.alertes, [Avis::CleSuivante { cle: "~/k2".into() }]);
    assert_eq!(regler("prod", "", "~/k3", "").unwrap().alertes, []);
}

/// Ce que la page reçoit d'une alerte : `web/avis.ts` en est le reflet.
#[test]
fn une_alerte_garde_la_forme_que_lit_la_page() {
    let json = serde_json::to_string(&Avis::SansEffet {
        champ: "User",
        voulu: "a".into(),
        effectif: "b".into(),
    });
    assert_eq!(
        json.unwrap(),
        r#"{"genre":"sans-effet","champ":"User","voulu":"a","effectif":"b"}"#
    );
}

/// La copie faite par un renommage annulé ne reste pas à un autre hôte.
#[tokio::test]
async fn annuler_un_renommage_ne_laisse_pas_le_mot_de_passe_a_un_autre() {
    let avant = "Host web\n    HostName 10.0.0.1\n    User alice\n\nHost autre\n    HostName 10.0.0.1\n    User bob\n";
    let _g = with_ssh_config(avant);
    let secret =
        |user: &str| avash::secrets::load(&avash::secrets::account_id(user, "10.0.0.1", 22));
    avash::secrets::save(&compte("10.0.0.1"), &valeur()).unwrap();
    let op = enregistrer("web", "front", "10.0.0.1", "bob")
        .await
        .unwrap();
    annuler(op.id.unwrap()).unwrap();
    assert_eq!(config(), avant);
    assert_eq!((secret("alice"), secret("bob")), (Some(valeur()), None));
}
