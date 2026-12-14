//! Les commandes des Paramètres du journal de session : bornage de la
//! rétention, phrases de passe trop courtes, export puis import des clés,
//! bascule à chaud d'un lancement sans
//! trousseau vers la phrase de passe, fusion d'un `keys.avk` né pendant une
//! panne, et la vérification ramenée à des motifs que l'interface explique.
//!
//! Les sessions s'ouvrent par `ouvrir_journal` directement, sans serveur SSH :
//! ces tests tournent sur toutes les plateformes.

use super::tests::{app_de_test_avec, ecouter, poser_variable, with_ssh_config, HomeGuard};
use super::*;
use crate::journal_session::{self, JournalOnglet, JournalSessions, PhraseDemandee};
use avash::journal::cles;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::Manager as _;
use zeroize::Zeroizing;

type AppDeTest = tauri::App<tauri::test::MockRuntime>;

const PHRASE: &str = "une phrase de passe du test";

fn phrase(p: &str) -> Zeroizing<String> {
    Zeroizing::new(p.to_owned())
}

fn racine(g: &HomeGuard) -> PathBuf {
    g.dir.join("journal-sessions")
}

fn demarrer(dir: &Path) -> AppDeTest {
    demarrer_avec(JournalSessions::enregistrant(dir.to_owned()))
}

fn demarrer_avec(journal: JournalSessions) -> AppDeTest {
    let app = app_de_test_avec(journal);
    app.state::<JournalSessions>()
        .demarrer(app.handle().clone());
    app
}

fn journal(app: &AppDeTest) -> tauri::State<'_, JournalSessions> {
    app.state::<JournalSessions>()
}

/// Ouvre le journal de l'onglet `id`, y note une sortie, et le rend.
async fn ouvrir(app: &AppDeTest, id: u64) -> JournalOnglet {
    let j = journal_session::ouvrir_journal(
        app.handle(),
        id,
        journal_session::meta("ssh", "hote.exemple", 22, Some("moi"), "hote", None),
    )
    .await;
    journal_session::noter_sortie(&j, "bonjour\r\n");
    j
}

async fn clore(app: &AppDeTest, j: &JournalOnglet) {
    journal_session::clore(app.handle(), j, "closed");
    journal(app).attendre_le_calme().await;
}

/// Arrête le fil du journal (hors des fils asynchrones, comme à la sortie).
async fn arreter(app: &AppDeTest) {
    let h = app.handle().clone();
    tokio::task::spawn_blocking(move || h.state::<JournalSessions>().arreter())
        .await
        .unwrap();
}

/// Les `.avj` de session sous `dir` (index exclus).
fn sessions_sous(dir: &Path) -> Vec<PathBuf> {
    let mut pile = vec![dir.to_owned()];
    let mut tout = Vec::new();
    while let Some(d) = pile.pop() {
        let Ok(l) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in l.flatten() {
            let p = e.path();
            if p.is_dir() {
                pile.push(p);
            } else if p.extension().is_some_and(|x| x == "avj")
                && !p
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("index")
            {
                tout.push(p);
            }
        }
    }
    tout
}

/// L'identifiant de session d'un `.avj` (`AAAAMMJJ-HHMMSS-<id>.avj`).
fn id_du_fichier(chemin: &Path) -> String {
    let nom = chemin.file_stem().unwrap().to_str().unwrap();
    nom.rsplit('-').next().unwrap().to_owned()
}

/// Les fichiers de la vérification qui sont des index en défaut : il n'en
/// faut aucun.
fn index_en_defaut(verif: &[SessionVerifiee]) -> Vec<&SessionVerifiee> {
    verif
        .iter()
        .filter(|s| s.id == avash::journal::index::ID_INDEX)
        .collect()
}

/// L'identifiant de la clé maîtresse d'un fichier du journal (octets 6 à 14
/// de l'en-tête, après « AVJ1 » et la version).
fn cle_du_fichier(chemin: &Path) -> [u8; 8] {
    std::fs::read(chemin).unwrap()[6..14].try_into().unwrap()
}

/// Le dernier `journal-etat` reçu pour l'onglet `id`.
async fn etat_de(
    recus: &std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    id: u64,
) -> String {
    for _ in 0..200 {
        let dernier = recus
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|v| v["id"] == id)
            .map(|v| v["etat"].as_str().unwrap_or_default().to_owned());
        if let Some(e) = dernier {
            return e;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("aucun journal-etat pour l'onglet {id}");
}

/// La rétention passe par la commande, ramenée à 30 jours au moins et dix ans
/// au plus : la page n'écrit pas n'importe quoi dans un réglage de sécurité.
#[tokio::test]
async fn la_retention_est_bornee_et_ecrite_dans_journal_yaml() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    assert_eq!(retention_de(&journal(&app), 5).await, Ok(30));
    assert_eq!(retention_de(&journal(&app), 99_999).await, Ok(3650));
    assert_eq!(retention_de(&journal(&app), 90).await, Ok(90));
    assert_eq!(avash::journal::reglages::lire(&dir).retention_jours, 90);
    let r = reglages_de(&journal(&app)).await.unwrap();
    assert_eq!(r.retention_jours, 90);
    assert_eq!(r.provenance, "trousseau");
    assert_eq!(r.phrase, None);
    assert_eq!(r.alerte, None);
    assert!(r.espace_octets > 0, "{r:?}");
    assert_eq!(r.sessions, 0);
    let j = ouvrir(&app, 1).await;
    clore(&app, &j).await;
    assert_eq!(reglages_de(&journal(&app)).await.unwrap().sessions, 1);
    arreter(&app).await;
}

/// Sans répertoire de données, le fil ne démarre jamais : les commandes le
/// disent au lieu d'attendre une réponse qui ne viendrait pas.
#[tokio::test]
async fn sans_journal_les_commandes_repondent_indisponible() {
    let app = app_de_test_avec(JournalSessions::nouveau(None));
    let attendu = Err(journal_session::JOURNAL_INDISPONIBLE.to_owned());
    let r = tokio::time::timeout(Duration::from_secs(5), reglages_de(&journal(&app)))
        .await
        .expect("la commande a attendu sans fin");
    assert_eq!(r, attendu);
    assert_eq!(
        journal(&app).renouveler_cle().await,
        Err(journal_session::JOURNAL_INDISPONIBLE.to_owned())
    );
}

/// 12 caractères au moins (et non 12 octets) à l'export et à la création de
/// `keys.avk` ; rien n'est écrit sur un refus.
#[tokio::test]
async fn une_phrase_courte_est_refusee_a_l_export_et_a_la_creation() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    let cible = g.dir.join("export.avk");
    let refus = exporter_vers(&journal(&app), cible.clone(), phrase("onze carac."))
        .await
        .unwrap_err();
    assert!(refus.contains("12"), "{refus}");
    assert!(!cible.exists());
    // Onze caractères accentués font plus de 12 octets : toujours trop court.
    assert!(journal_session::verifier_longueur("éééééééééée").is_err());
    assert!(journal_session::verifier_longueur("éééééééééééé").is_ok());
    arreter(&app).await;

    poser_variable("AVASH_TROUSSEAU", Some("panne".as_ref()));
    let app = demarrer(&dir);
    let refus = journal(&app)
        .definir_phrase(phrase("trop court"))
        .await
        .unwrap_err();
    assert!(refus.contains("12"), "{refus}");
    assert!(!dir.join(cles::FICHIER_PHRASE).exists());
    assert_eq!(
        reglages_de(&journal(&app)).await.unwrap().provenance,
        "ephemere"
    );
    arreter(&app).await;
}

/// Export puis import par les commandes. Le trousseau perd le jeu (poste
/// réinstallé) : une clé neuve naît, la session d'avant est « altérée » faute
/// de clé, et l'interface le dit (`cle_absente`) ; l'export importé, elle se
/// relit de nouveau. Un second import n'ajoute rien, une mauvaise phrase est
/// refusée.
#[tokio::test]
async fn l_export_puis_l_import_rendent_l_historique_lisible() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let cible = g.dir.join("sauvegarde").join("cle.avk");
    let app = demarrer(&dir);
    let j = ouvrir(&app, 1).await;
    clore(&app, &j).await;
    let ecrit = exporter_vers(&journal(&app), cible.clone(), phrase(PHRASE))
        .await
        .unwrap();
    assert_eq!(PathBuf::from(&ecrit), cible);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&cible).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    arreter(&app).await;

    avash::secrets::forget(cles::COMPTE_TROUSSEAU).unwrap();
    let app = demarrer(&dir);
    let avant = verifier_tout(&journal(&app)).await.unwrap();
    let ancienne = avant
        .iter()
        .find(|s| s.id != avash::journal::index::ID_INDEX)
        .expect("la session d'avant");
    assert_eq!(ancienne.etat, "alteree", "{avant:?}");
    assert_eq!(ancienne.motif, Some("cle_absente"), "{avant:?}");

    let refus = importer_depuis(&journal(&app), cible.clone(), phrase("pas la bonne phrase"))
        .await
        .unwrap_err();
    assert_ne!(refus, "");
    assert_eq!(
        importer_depuis(&journal(&app), cible.clone(), phrase(PHRASE)).await,
        Ok(1)
    );
    assert_eq!(
        importer_depuis(&journal(&app), cible.clone(), phrase(PHRASE)).await,
        Ok(0)
    );
    // Rangé dans le trousseau : le lancement suivant relit aussi.
    assert_eq!(cles::charger_ou_creer(&dir).unwrap().jeu.cles.len(), 2);
    let apres = verifier_tout(&journal(&app)).await.unwrap();
    let relue = apres.iter().find(|s| s.id == ancienne.id).unwrap();
    assert_ne!(relue.motif, Some("cle_absente"), "{apres:?}");
    assert!(!relue
        .raison
        .as_deref()
        .unwrap_or_default()
        .contains("absente"));
    arreter(&app).await;
}

/// Renouveler la clé : les sessions suivantes s'écrivent sous la nouvelle
/// courante, l'ancienne reste dans le jeu et relit les précédentes.
#[tokio::test]
async fn le_renouvellement_sert_aux_sessions_suivantes_et_garde_l_ancienne() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    let j = ouvrir(&app, 1).await;
    clore(&app, &j).await;
    let avant = cles::charger_ou_creer(&dir).unwrap().jeu;
    journal(&app).renouveler_cle().await.unwrap();
    let apres = cles::charger_ou_creer(&dir).unwrap().jeu;
    assert_eq!(apres.cles.len(), 2);
    assert_ne!(apres.courante, avant.courante);
    let j = ouvrir(&app, 2).await;
    clore(&app, &j).await;
    let fichiers = sessions_sous(&dir);
    assert_eq!(fichiers.len(), 2);
    let cles_des_fichiers: Vec<[u8; 8]> = fichiers.iter().map(|f| cle_du_fichier(f)).collect();
    assert!(
        cles_des_fichiers.contains(&avant.courante),
        "{cles_des_fichiers:?}"
    );
    assert!(
        cles_des_fichiers.contains(&apres.courante),
        "{cles_des_fichiers:?}"
    );
    // Limite documentée (`cles_a_chaud`) : l'index de ce lancement reste
    // sous la courante de son ouverture, et se vérifie sans défaut.
    assert_eq!(
        cle_du_fichier(&dir.join(avash::journal::index::NOM_INDEX)),
        avant.courante
    );
    let verif = verifier_tout(&journal(&app)).await.unwrap();
    assert_eq!(index_en_defaut(&verif), Vec::<&SessionVerifiee>::new());
    assert_eq!(verif.len(), 2, "{verif:?}");
    assert!(verif.iter().all(|s| s.etat == "intacte"), "{verif:?}");
    arreter(&app).await;
}

/// Sans trousseau : clé éphémère, puis la phrase posée à chaud. La session
/// déjà ouverte finit en éphémère ; la suivante est durable, sous l'index, et
/// le lancement suivant la relit après avoir demandé la même phrase.
#[tokio::test]
async fn sans_trousseau_la_phrase_de_passe_bascule_a_chaud() {
    let g = with_ssh_config("");
    poser_variable("AVASH_TROUSSEAU", Some("panne".as_ref()));
    let dir = racine(&g);
    let ephemere = g.dir.join("journal-ephemere");
    // Scellement toutes les 20 ms : la session éphémère d'avant la bascule
    // passe par `sceller` après que l'index durable est là.
    let app = demarrer_avec(JournalSessions::enregistrant(dir.clone()).avec_periodes(
        Duration::from_millis(20),
        Duration::from_secs(3600),
        Duration::from_secs(3600),
    ));
    let etats = ecouter(&app, "journal-etat");
    let a = ouvrir(&app, 1).await;
    assert_eq!(etat_de(&etats, 1).await, "ephemere");
    let r = reglages_de(&journal(&app)).await.unwrap();
    assert_eq!(
        (r.provenance, r.phrase),
        ("ephemere", Some(PhraseDemandee::Creer))
    );
    // Sous clé éphémère, ni export, ni renouvellement, ni vérification.
    assert_eq!(
        exporter_vers(&journal(&app), g.dir.join("x.avk"), phrase(PHRASE)).await,
        Err(journal_session::CLE_EPHEMERE.to_owned())
    );
    assert_eq!(
        journal(&app).renouveler_cle().await,
        Err(journal_session::CLE_EPHEMERE.to_owned())
    );
    assert!(verifier_tout(&journal(&app)).await.is_err());

    journal(&app).definir_phrase(phrase(PHRASE)).await.unwrap();
    assert!(dir.join(cles::FICHIER_PHRASE).exists());
    let r = reglages_de(&journal(&app)).await.unwrap();
    assert_eq!((r.provenance, r.phrase), ("phrase", None));
    // Une seconde fois : refusée, le jeu durable est déjà là.
    assert!(journal(&app).definir_phrase(phrase(PHRASE)).await.is_err());

    let b = ouvrir(&app, 2).await;
    assert_eq!(etat_de(&etats, 2).await, "actif");
    // La session d'avant écrit encore, et se scelle, après la bascule.
    journal_session::noter_sortie(&a, "encore\r\n");
    tokio::time::sleep(Duration::from_millis(100)).await;
    journal(&app).attendre_le_calme().await;
    clore(&app, &a).await;
    clore(&app, &b).await;
    // Ni sceau ni clôture de la session éphémère
    // dans l'index durable (elle n'y est pas ouverte, et l'arrêt la retire).
    let id_a = id_du_fichier(&sessions_sous(&ephemere)[0]);
    let jeu_durable = cles::ouvrir_par_phrase(&dir, PHRASE).unwrap();
    let evenements = avash::journal::index::lire_evenements(&dir, &jeu_durable.cles).unwrap();
    assert_ne!(evenements, Vec::new());
    assert!(
        evenements.iter().all(|e| !format!("{e:?}").contains(&id_a)),
        "la session éphémère {id_a} est entrée dans l'index : {evenements:?}"
    );
    assert_eq!(
        sessions_sous(&ephemere).len(),
        1,
        "la session d'avant reste éphémère"
    );
    assert_eq!(sessions_sous(&dir).len(), 1, "la suivante est durable");
    // Sous phrase de passe, le renouvellement réécrit `keys.avk`.
    journal(&app).renouveler_cle().await.unwrap();
    assert_eq!(cles::ouvrir_par_phrase(&dir, PHRASE).unwrap().cles.len(), 2);
    let verif = verifier_tout(&journal(&app)).await.unwrap();
    assert_eq!(index_en_defaut(&verif), Vec::<&SessionVerifiee>::new());
    assert_eq!(verif.len(), 1, "{verif:?}");
    assert_eq!(verif[0].etat, "intacte", "{verif:?}");
    arreter(&app).await;

    let app = demarrer(&dir);
    let r = reglages_de(&journal(&app)).await.unwrap();
    assert_eq!(
        (r.provenance, r.phrase),
        ("ephemere", Some(PhraseDemandee::Ouvrir))
    );
    assert!(journal(&app)
        .definir_phrase(phrase("une autre phrase bien longue"))
        .await
        .is_err());
    assert_eq!(
        journal(&app).definir_phrase(phrase(PHRASE)).await,
        Ok(cles::Provenance::PhraseDePasse)
    );
    let verif = verifier_tout(&journal(&app)).await.unwrap();
    assert_eq!(index_en_defaut(&verif), Vec::<&SessionVerifiee>::new());
    assert_eq!(verif.len(), 1, "{verif:?}");
    assert_eq!(verif[0].etat, "intacte", "{verif:?}");
    arreter(&app).await;
}

/// Le trousseau, vide, laisse un `keys.avk` (le premier lancement s'était
/// fait sans trousseau) : la phrase ouvre le fichier et le jeu passe dans le
/// trousseau, qui le garde pour les lancements suivants.
#[tokio::test]
async fn un_jeu_sous_phrase_passe_dans_le_trousseau_revenu() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let jeu = cles::creer_par_phrase(&dir, PHRASE).unwrap();
    let app = demarrer(&dir);
    let r = reglages_de(&journal(&app)).await.unwrap();
    assert_eq!(
        (r.provenance, r.phrase),
        ("ephemere", Some(PhraseDemandee::Ouvrir))
    );
    assert_eq!(
        journal(&app).definir_phrase(phrase(PHRASE)).await,
        Ok(cles::Provenance::Trousseau)
    );
    assert!(!dir.join(cles::FICHIER_PHRASE).exists());
    assert_eq!(
        cles::charger_ou_creer(&dir).unwrap().jeu.courante,
        jeu.courante
    );
    arreter(&app).await;
}

/// Le trousseau revient avec son jeu, et un `keys.avk` né pendant sa panne
/// attend : la fusion par la phrase ajoute ses clés au trousseau et retire
/// le fichier ; une mauvaise phrase ne change rien.
#[tokio::test]
async fn la_fusion_ajoute_au_trousseau_le_jeu_ne_pendant_la_panne() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let du_trousseau = cles::charger_ou_creer(&dir).unwrap().jeu;
    let sous_phrase = cles::creer_par_phrase(&dir, PHRASE).unwrap();
    let app = demarrer(&dir);
    let r = reglages_de(&journal(&app)).await.unwrap();
    assert_eq!(
        (r.provenance, r.phrase),
        ("trousseau", Some(PhraseDemandee::Fusionner))
    );
    assert!(journal(&app)
        .fusionner(phrase("pas la bonne phrase"))
        .await
        .is_err());
    assert!(dir.join(cles::FICHIER_PHRASE).exists());
    assert_eq!(journal(&app).fusionner(phrase(PHRASE)).await, Ok(1));
    assert!(!dir.join(cles::FICHIER_PHRASE).exists());
    let r = reglages_de(&journal(&app)).await.unwrap();
    assert_eq!(r.phrase, None);
    let jeu = cles::charger_ou_creer(&dir).unwrap().jeu;
    assert_eq!(jeu.courante, du_trousseau.courante);
    assert!(jeu.cles.iter().any(|c| c.id == sous_phrase.courante));
    assert!(journal(&app).fusionner(phrase(PHRASE)).await.is_err());
    arreter(&app).await;
}

/// `keys.avk` ne peut pas être retiré après que
/// le trousseau a gardé la fusion (répertoire en lecture seule). Les clés
/// sont fusionnées et publiées, l'utilisateur apprend que le fichier reste,
/// et la fusion rejouée, une fois le répertoire rendu, n'ajoute rien et le
/// retire.
#[cfg(unix)]
#[tokio::test]
async fn une_fusion_dont_keys_avk_reste_le_dit_et_se_rejoue() {
    use std::os::unix::fs::PermissionsExt as _;
    let g = with_ssh_config("");
    let dir = racine(&g);
    cles::charger_ou_creer(&dir).unwrap();
    let sous_phrase = cles::creer_par_phrase(&dir, PHRASE).unwrap();
    let app = demarrer(&dir);
    reglages_de(&journal(&app)).await.unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let refus = journal(&app).fusionner(phrase(PHRASE)).await;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let refus = refus.unwrap_err();
    assert!(
        refus.starts_with(journal_session::FUSION_INACHEVEE),
        "{refus}"
    );
    assert!(refus.contains("1 clé(s)"), "{refus}");
    assert!(dir.join(cles::FICHIER_PHRASE).exists());
    let jeu = cles::charger_ou_creer(&dir).unwrap().jeu;
    assert!(jeu.cles.iter().any(|c| c.id == sous_phrase.courante));
    assert_eq!(
        reglages_de(&journal(&app)).await.unwrap().phrase,
        Some(PhraseDemandee::Fusionner)
    );
    assert_eq!(journal(&app).fusionner(phrase(PHRASE)).await, Ok(0));
    assert!(!dir.join(cles::FICHIER_PHRASE).exists());
    arreter(&app).await;
}

/// Un fil retenu au lancement par le trousseau
/// (boîte de déverrouillage restée ouverte) ne fait pas attendre les
/// Paramètres sans fin ; ils disent « en attente du trousseau », et l'ordre
/// n'est pas laissé dans la file pour être joué plus tard.
#[tokio::test]
async fn des_cles_qui_ne_viennent_pas_font_repondre_en_attente() {
    let g = with_ssh_config("");
    // Sans trousseau : une phrase jouée en retard créerait `keys.avk`.
    poser_variable("AVASH_TROUSSEAU", Some("panne".as_ref()));
    let dir = racine(&g);
    // Fil non démarré : aucune génération publiée, comme un `initialiser`
    // bloqué.
    let app = app_de_test_avec(
        JournalSessions::enregistrant(dir.clone()).avec_attente(Duration::from_millis(50)),
    );
    let r = tokio::time::timeout(Duration::from_secs(5), reglages_de(&journal(&app)))
        .await
        .expect("la commande a attendu sans fin");
    assert_eq!(r, Err(journal_session::CLES_EN_ATTENTE.to_owned()));
    let r = tokio::time::timeout(
        Duration::from_secs(5),
        journal(&app).definir_phrase(phrase(PHRASE)),
    )
    .await
    .expect("la commande a attendu sans fin");
    assert_eq!(r, Err(journal_session::CLES_EN_ATTENTE.to_owned()));
    // Les clés arrivent : l'ordre refusé n'a pas été joué derrière.
    journal(&app).demarrer(app.handle().clone());
    assert_eq!(
        reglages_de(&journal(&app)).await.unwrap().provenance,
        "ephemere"
    );
    journal(&app).attendre_le_calme().await;
    assert!(!dir.join(cles::FICHIER_PHRASE).exists());
    arreter(&app).await;
}

/// Une seconde instance n'enregistre pas et ne touche pas au jeu, que la
/// première range aussi : les Paramètres le disent (alerte des onglets) et
/// les opérations qui changent le jeu sont refusées.
#[tokio::test]
async fn une_seconde_instance_ne_touche_pas_aux_cles() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let c = cles::charger_ou_creer(&dir).unwrap();
    let premiere = avash::journal::index::Index::ouvrir(&dir, &c.jeu, c.provenance).unwrap();
    let app = demarrer(&dir);
    let r = reglages_de(&journal(&app)).await.unwrap();
    assert!(r.seconde_instance);
    assert_eq!(
        r.alerte.as_deref(),
        Some(journal_session::TENU_PAR_UNE_AUTRE_INSTANCE)
    );
    assert_eq!(
        journal(&app).renouveler_cle().await,
        Err(journal_session::TENU_PAR_UNE_AUTRE_INSTANCE.to_owned())
    );
    assert_eq!(cles::charger_ou_creer(&dir).unwrap().jeu.cles.len(), 1);
    arreter(&app).await;
    premiere.fermer().unwrap();
}

/// La vérification ramène chaque raison d'altération à un motif traduit : un
/// fichier renommé à la main (« renamed »), un fichier supprimé
/// (« missing »), un fichier inconnu de l'index (« not in index »).
#[tokio::test]
async fn la_verification_donne_un_motif_a_chaque_alteration() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    for id in 1..=3 {
        let j = ouvrir(&app, id).await;
        clore(&app, &j).await;
        // Des secondes différentes, pour des noms bien distincts.
        tokio::time::sleep(Duration::from_millis(1100)).await;
    }
    let mut fichiers = sessions_sous(&dir);
    fichiers.sort();
    assert_eq!(fichiers.len(), 3);
    // Renommée : la même session, datée d'une autre année.
    let nom = fichiers[0]
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let renomme = fichiers[0].with_file_name(format!("2001{}", &nom[4..]));
    std::fs::rename(&fichiers[0], &renomme).unwrap();
    std::fs::remove_file(&fichiers[1]).unwrap();
    // Inconnue de l'index : une copie sous un autre identifiant.
    let intrus = fichiers[2].with_file_name(format!("{}{}.avj", &nom[..16], "f".repeat(32)));
    std::fs::copy(&fichiers[2], &intrus).unwrap();
    let verif = verifier_tout(&journal(&app)).await.unwrap();
    let motif_de = |f: &Path| {
        let n = f.file_name().unwrap().to_str().unwrap();
        verif
            .iter()
            .find(|s| s.fichier == n)
            .unwrap_or_else(|| panic!("{n} absent : {verif:?}"))
            .motif
    };
    assert_eq!(motif_de(&renomme), Some("renommee"), "{verif:?}");
    assert_eq!(motif_de(&fichiers[1]), Some("manquante"), "{verif:?}");
    assert_eq!(motif_de(&fichiers[2]), None, "{verif:?}");
    assert!(
        matches!(motif_de(&intrus), Some("hors_index" | "renommee")),
        "{verif:?}"
    );
    arreter(&app).await;
}

#[test]
fn les_motifs_couvrent_les_raisons_du_coeur() {
    use avash::journal::index::ID_INDEX;
    let id = "0123456789abcdef0123456789abcdef";
    assert_eq!(motif(id, "missing"), "manquante");
    assert_eq!(motif(id, "renamed"), "renommee");
    assert_eq!(motif(id, "not in index"), "hors_index");
    assert_eq!(motif(id, "not in index chain"), "hors_index");
    assert_eq!(motif(id, "shorter than last seal"), "sceau");
    assert_eq!(motif(id, "does not match its last seal"), "sceau");
    assert_eq!(motif(id, "empty file"), "entete");
    assert_eq!(motif(id, "incomplete header"), "entete");
    assert_eq!(motif(id, "unexpected file name"), "nom");
    assert_eq!(
        motif(
            id,
            "unreadable: x.avj est chiffré par la clé du journal 00, absente du trousseau"
        ),
        "cle_absente"
    );
    assert_eq!(motif(id, "lot 3 : chaîne rompue"), "illisible");
    assert_eq!(motif(ID_INDEX, "missing"), "index");
}

// ---------- Export asciicast ----------

/// Un onglet qui vient de taper un mot de passe injecté puis d'afficher une
/// dernière ligne, **sans clôture** : sa file n'est pas encore vidée.
async fn onglet_a_exporter(app: &AppDeTest) -> JournalOnglet {
    let j = ouvrir(app, 1).await;
    journal_session::noter_redimension(&j, 120, 40);
    journal_session::noter_entree(&j, "Mot-De-Passe-Sentinelle\r", false, true);
    journal_session::noter_sortie(&j, "derniere-ligne\r\n");
    j
}

/// L'export vide d'abord la file de l'onglet sur le
/// disque, puis relit le fichier ; sans ce vidage, la dernière sortie
/// manquerait. Sans les frappes, aucun `"i"`, même avec un `secret` noté, et
/// le `.cast` naît en 0600.
#[tokio::test]
async fn l_export_vide_la_file_et_ne_sort_aucune_frappe_sans_les_frappes() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    let j = onglet_a_exporter(&app).await;
    let cible = g.dir.join("export.cast");
    let ecrit = exporter_asciicast_vers(app.handle(), j.clone(), cible.clone(), None)
        .await
        .unwrap();
    assert_eq!(ecrit, cible.display().to_string());
    let cast = std::fs::read_to_string(&cible).unwrap();
    let (entete, evenements) = avash::enregistrement::relire(&cast).expect("asciicast v2");
    assert_eq!(
        (entete["width"].as_u64(), entete["height"].as_u64()),
        (Some(120), Some(40))
    );
    assert_eq!(entete["title"], "hote");
    assert!(cast.contains("derniere-ligne"), "file non vidée : {cast}");
    assert!(
        evenements.iter().all(|(_, k, _)| k != "i"),
        "{evenements:?}"
    );
    assert!(!cast.contains("Mot-De-Passe-Sentinelle"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&cible).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // La session continue après l'export, et se clôt intacte.
    journal_session::noter_sortie(&j, "apres\r\n");
    clore(&app, &j).await;
    let fichiers = sessions_sous(&dir);
    let r = avash::journal::relire(
        &fichiers[0],
        &cles::charger_ou_creer(&dir).unwrap().jeu.cles,
    )
    .unwrap();
    assert_eq!(r.etat, avash::journal::Etat::Intacte);
    arreter(&app).await;
}

/// Avec les frappes, l'export est une archive zip chiffrée qui contient le
/// `.cast` avec ses `"i"` (le mot de passe compris), et rien en clair.
#[tokio::test]
async fn l_export_avec_frappes_sort_une_archive_qui_se_rouvre_avec_la_phrase() {
    use std::io::Read as _;
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    let j = onglet_a_exporter(&app).await;
    let cible = g.dir.join("srv-prod-sessions.zip");
    exporter_asciicast_vers(app.handle(), j.clone(), cible.clone(), Some(phrase(PHRASE)))
        .await
        .unwrap();
    let octets = std::fs::read(&cible).unwrap();
    // Ni le contenu, ni le nom choisi pour l'archive : l'entrée porte un nom
    // neutre, les noms d'une archive zip n'étant pas chiffrés.
    for motif in [
        "Mot-De-Passe-Sentinelle",
        "derniere-ligne",
        "hote.exemple",
        "srv-prod",
    ] {
        assert!(
            !octets.windows(motif.len()).any(|w| w == motif.as_bytes()),
            "{motif} en clair"
        );
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(octets)).unwrap();
    assert_eq!(zip.len(), 1);
    let mut cast = String::new();
    zip.by_name_decrypt(NOM_DANS_L_ARCHIVE, PHRASE.as_bytes())
        .unwrap()
        .read_to_string(&mut cast)
        .unwrap();
    let (_, evenements) = avash::enregistrement::relire(&cast).expect("asciicast v2");
    // Les frappes sortent, à leur place ; le mot de passe injecté, retiré du
    // journal à l'écriture, n'y est plus que du remplissage, de sa longueur.
    let masque = "*".repeat("Mot-De-Passe-Sentinelle\r".len());
    assert!(
        evenements.iter().any(|(_, k, d)| k == "i" && *d == masque),
        "{evenements:?}"
    );
    assert!(!cast.contains("Mot-De-Passe"), "{cast}");
    assert!(cast.contains("derniere-ligne"));
    clore(&app, &j).await;
    arreter(&app).await;
}

/// Les frappes ne sortent jamais sans phrase, ni sous une phrase trop courte :
/// la commande refuse avant d'ouvrir la boîte d'enregistrement.
#[tokio::test]
async fn l_export_avec_frappes_sans_phrase_est_refuse() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    let e = journal_exporter_asciicast(
        app.handle().clone(),
        app.state::<SessionStore>(),
        1,
        true,
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(e, PHRASE_EXIGEE);
    let e = journal_exporter_asciicast(
        app.handle().clone(),
        app.state::<SessionStore>(),
        1,
        true,
        Some("onze carac.".into()),
    )
    .await
    .unwrap_err();
    assert!(e.contains("trop courte"), "{e}");
    // Une archive zip dérive sa clé par 1 000 tours de PBKDF2 : 16 caractères
    // au moins, là où les clés du journal (Argon2id) se contentent de 12.
    let e = journal_exporter_asciicast(
        app.handle().clone(),
        app.state::<SessionStore>(),
        1,
        true,
        Some("quinze caractèr".into()),
    )
    .await
    .unwrap_err();
    assert!(
        e.starts_with(avash::journal::export_asciicast::PHRASE_ARCHIVE_COURTE),
        "{e}"
    );
    assert!(journal_session::verifier_longueur("quinze caractèr").is_ok());
    // Sans les frappes, la phrase est ignorée : le refus vient de l'onglet,
    // inconnu ici.
    let e = journal_exporter_asciicast(
        app.handle().clone(),
        app.state::<SessionStore>(),
        7,
        false,
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(e, format!("{ONGLET_INCONNU} (7)"));
    assert_eq!(phrase_d_export(false, Some("x".into())), Ok(None));
    arreter(&app).await;
}

/// Un onglet sans journal (en alerte dès l'ouverture, ou déjà clos) ne
/// s'exporte pas, et rien n'est écrit.
#[tokio::test]
async fn un_onglet_sans_journal_ne_s_exporte_pas() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    let cible = g.dir.join("rien.cast");
    let e = exporter_asciicast_vers(app.handle(), JournalOnglet::default(), cible.clone(), None)
        .await
        .unwrap_err();
    assert_eq!(e, journal_session::ONGLET_NON_ENREGISTRE);
    assert!(!cible.exists());
    arreter(&app).await;
}

/// La boîte de GTK n'ajoute pas l'extension : elle est posée, et un chemin
/// ainsi complété qui existe déjà n'est pas écrasé sans avoir été confirmé.
#[test]
fn l_extension_est_posee_sans_ecraser_un_fichier_non_confirme() {
    let dir = std::env::temp_dir().join(format!("avash-ext-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(
        avec_extension(dir.join("a.zip"), "zip"),
        Ok(dir.join("a.zip"))
    );
    assert_eq!(
        avec_extension(dir.join("a.ZIP"), "zip"),
        Ok(dir.join("a.ZIP"))
    );
    assert_eq!(avec_extension(dir.join("a"), "zip"), Ok(dir.join("a.zip")));
    std::fs::write(dir.join("b.cast"), b"").unwrap();
    assert!(avec_extension(dir.join("b"), "cast").is_err_and(|e| e.starts_with(FICHIER_EXISTANT)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// La phrase forte passe par la commande : 29 caractères (six groupes de
/// quatre), acceptée pour une archive, différente à chaque appel.
#[tokio::test]
async fn la_commande_genere_une_phrase_forte_acceptee_pour_une_archive() {
    let a = journal_phrase_generer().await.unwrap();
    let b = journal_phrase_generer().await.unwrap();
    assert_eq!(a.len(), 29, "{a}");
    assert_ne!(a, b);
    assert_eq!(
        phrase_d_export(true, Some(a)).map(|p| p.is_some()),
        Ok(true)
    );
}

/// Une session ouverte sous la clé éphémère avant que la phrase de passe ne
/// soit posée à chaud ne se relit plus (le jeu éphémère est remplacé) :
/// l'export le dit par un refus que le front traduit, au lieu du message brut
/// de la relecture.
#[tokio::test]
async fn une_session_ephemere_d_avant_la_bascule_dit_que_sa_cle_manque() {
    let g = with_ssh_config("");
    poser_variable("AVASH_TROUSSEAU", Some("panne".as_ref()));
    let dir = racine(&g);
    let app = demarrer(&dir);
    let j = ouvrir(&app, 1).await;
    journal(&app).definir_phrase(phrase(PHRASE)).await.unwrap();
    let cible = g.dir.join("ephemere.cast");
    let e = exporter_asciicast_vers(app.handle(), j.clone(), cible.clone(), None)
        .await
        .unwrap_err();
    assert!(e.starts_with(CLE_DE_SESSION_ABSENTE), "{e}");
    assert!(!cible.exists());
    clore(&app, &j).await;
    arreter(&app).await;
}

/// Une instance lancée pendant qu'une autre finit de s'arrêter (verrou de
/// l'index encore tenu) n'enregistrait jamais, toute la journée : le verdict
/// « seconde instance » est retenté, et les sessions ouvertes après le départ
/// de la première sont enregistrées.
#[tokio::test]
async fn la_seconde_instance_reprend_le_journal_quand_la_premiere_s_arrete() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let c = cles::charger_ou_creer(&dir).unwrap();
    let premiere = avash::journal::index::Index::ouvrir(&dir, &c.jeu, c.provenance).unwrap();
    let app = demarrer_avec(JournalSessions::enregistrant(dir.clone()).avec_periodes(
        Duration::from_millis(100),
        Duration::from_secs(3600),
        Duration::from_secs(3600),
    ));
    assert!(reglages_de(&journal(&app)).await.unwrap().seconde_instance);
    premiere.fermer().unwrap();
    let echeance = std::time::Instant::now() + Duration::from_secs(20);
    while reglages_de(&journal(&app)).await.unwrap().seconde_instance {
        assert!(
            std::time::Instant::now() < echeance,
            "le journal reste tenu par une instance partie"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let j = ouvrir(&app, 1).await;
    clore(&app, &j).await;
    assert_eq!(sessions_sous(&dir).len(), 1);
    arreter(&app).await;
}

// ---------- Interrupteur de l'enregistrement ----------

/// Ouvre le journal d'un onglet pour l'alias donné, y note une sortie, le
/// clôt, et rend l'état annoncé à l'onglet.
async fn ouvrir_pour(
    app: &AppDeTest,
    recus: &std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    id: u64,
    alias: &str,
) -> String {
    let j = journal_session::ouvrir_journal(
        app.handle(),
        id,
        journal_session::meta("ssh", "hote.exemple", 22, Some("moi"), alias, None),
    )
    .await;
    journal_session::noter_entree(&j, "sudo -i\r", false, false);
    journal_session::noter_sortie(&j, "bonjour\r\n");
    clore(app, &j).await;
    etat_de(recus, id).await
}

/// Une installation neuve n'enregistre rien tant que l'utilisateur ne l'a pas
/// demandé : aucun fichier de session, l'onglet le dit, et aucun réglage
/// n'est écrit à sa place.
#[tokio::test]
async fn une_installation_neuve_n_enregistre_pas() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer_avec(JournalSessions::nouveau(Some(dir.clone())));
    let recus = ecouter(&app, "journal-etat");
    assert_eq!(ouvrir_pour(&app, &recus, 1, "web").await, "coupe");
    assert_eq!(sessions_sous(&dir), Vec::<PathBuf>::new());
    assert!(!dir.join("journal.yaml").exists());
    let r = avash::journal::reglages::lire(&dir);
    assert!(!r.enregistrer);
    assert_eq!(r.retention_jours, 30);
    arreter(&app).await;
}

/// Un journal qui porte déjà des sessions, sans réglage écrit, vient d'une
/// version qui enregistrait par défaut et gardait un an : le lancement
/// l'écrit, et la session suivante s'enregistre.
#[tokio::test]
async fn un_journal_d_avant_continue_d_enregistrer() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    {
        let app = demarrer(&dir);
        let recus = ecouter(&app, "journal-etat");
        assert_ne!(ouvrir_pour(&app, &recus, 1, "web").await, "coupe");
        arreter(&app).await;
    }
    assert_eq!(sessions_sous(&dir).len(), 1);
    std::fs::remove_file(dir.join("journal.yaml")).unwrap();
    let app = demarrer_avec(JournalSessions::nouveau(Some(dir.clone())));
    let recus = ecouter(&app, "journal-etat");
    assert_ne!(ouvrir_pour(&app, &recus, 2, "web").await, "coupe");
    assert_eq!(sessions_sous(&dir).len(), 2);
    let texte = std::fs::read_to_string(dir.join("journal.yaml")).unwrap();
    assert!(texte.contains("record_sessions: true"), "{texte}");
    assert!(texte.contains("retention_days: 365"), "{texte}");
    arreter(&app).await;
}

/// Coupé pour toutes les sessions : aucun fichier de session n'est créé, pas
/// même l'ouverture, et l'onglet l'annonce « coupe ». Repris, la session
/// suivante s'enregistre.
#[tokio::test]
async fn coupe_pour_tous_rien_n_est_ecrit() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    let recus = ecouter(&app, "journal-etat");
    let coupe = enregistrement_de(&journal(&app), Portee::Toutes, false, || async {
        panic!("couper ne demande rien")
    })
    .await;
    assert_eq!(coupe, Ok(false));
    assert!(!avash::journal::reglages::lire(&dir).enregistrer);
    assert_eq!(ouvrir_pour(&app, &recus, 1, "web").await, "coupe");
    assert_eq!(sessions_sous(&dir), Vec::<PathBuf>::new());
    // Reprendre passe par la boîte : refusée, rien ne change.
    let refuse = enregistrement_de(&journal(&app), Portee::Toutes, true, || async { false }).await;
    assert_eq!(refuse, Ok(false));
    assert_eq!(ouvrir_pour(&app, &recus, 2, "web").await, "coupe");
    assert_eq!(sessions_sous(&dir), Vec::<PathBuf>::new());
    // Accordée : la session suivante s'enregistre.
    let repris = enregistrement_de(&journal(&app), Portee::Toutes, true, || async { true }).await;
    assert_eq!(repris, Ok(true));
    assert_ne!(ouvrir_pour(&app, &recus, 3, "web").await, "coupe");
    assert_eq!(sessions_sous(&dir).len(), 1);
    // La durée de conservation n'a pas bougé.
    assert_eq!(
        avash::journal::reglages::lire(&dir).retention_jours,
        avash::journal::reglages::RETENTION_D_AVANT
    );
    arreter(&app).await;
}

/// Coupé pour un hôte : ses sessions ne s'écrivent pas, celles d'un autre
/// alias si, même d'un alias qui le prolonge.
#[tokio::test]
async fn coupe_pour_un_hote_seulement() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    let recus = ecouter(&app, "journal-etat");
    let coupe = enregistrement_de(
        &journal(&app),
        Portee::Hote("prod".to_owned()),
        false,
        || async { panic!("couper ne demande rien") },
    )
    .await;
    assert_eq!(coupe, Ok(false));
    assert_eq!(ouvrir_pour(&app, &recus, 1, "prod").await, "coupe");
    assert_eq!(sessions_sous(&dir), Vec::<PathBuf>::new());
    assert_ne!(ouvrir_pour(&app, &recus, 2, "prod2").await, "coupe");
    assert_eq!(sessions_sous(&dir).len(), 1);
    let r = reglages_de(&journal(&app)).await.unwrap();
    assert!(r.enregistrer);
    assert_eq!(r.hotes_non_enregistres, ["prod"]);
    // Un alias impossible à retenir est refusé, rien n'est écrit.
    assert!(enregistrement_de(
        &journal(&app),
        Portee::Hote("a\nb".to_owned()),
        false,
        || async { true }
    )
    .await
    .is_err());
    arreter(&app).await;
}

/// Une session ouverte garde l'état de son ouverture : couper ensuite ne
/// l'interrompt pas, et ses frappes suivantes restent dans son fichier.
#[tokio::test]
async fn une_session_ouverte_garde_l_etat_de_son_ouverture() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    let j = ouvrir(&app, 1).await;
    enregistrement_de(&journal(&app), Portee::Toutes, false, || async { false })
        .await
        .unwrap();
    journal_session::noter_sortie(&j, "encore\r\n");
    assert!(journal_session::id_de_session(&j).is_some());
    clore(&app, &j).await;
    assert_eq!(sessions_sous(&dir).len(), 1);
    arreter(&app).await;
}

/// Sans greffon de dialogue, les commandes refusent de reprendre : une page
/// ne rallume pas seule ce que l'utilisateur a coupé.
#[tokio::test]
async fn la_commande_ne_reprend_pas_sans_la_boite_native() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    let h = app.handle().clone();
    assert_eq!(
        journal_enregistrement(h.clone(), false, None).await,
        Ok(false)
    );
    assert_eq!(
        journal_enregistrement(h.clone(), true, None).await,
        Ok(false)
    );
    assert!(!avash::journal::reglages::lire(&dir).enregistrer);
    assert_eq!(
        journal_enregistrement_hote(h.clone(), "prod".to_owned(), false, None).await,
        Ok(false)
    );
    assert_eq!(
        journal_enregistrement_hote(h.clone(), "prod".to_owned(), true, Some(true)).await,
        Ok(false)
    );
    assert!(!avash::journal::reglages::lire(&dir).enregistre("prod"));
    arreter(&app).await;
}

/// Renommer un hôte reporte son exception sur le nouvel alias et la garde sur
/// l'ancien : renommer puis recréer ne rallume rien.
#[tokio::test]
async fn l_exception_suit_un_renommage_sans_quitter_l_ancien_alias() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    enregistrement_de(
        &journal(&app),
        Portee::Hote("prod".to_owned()),
        false,
        || async { false },
    )
    .await
    .unwrap();
    suivre_renommage(&journal(&app), "prod", "prod-eu").await;
    suivre_renommage(&journal(&app), "autre", "autre-2").await;
    let r = avash::journal::reglages::lire(&dir);
    assert!(!r.enregistre("prod") && !r.enregistre("prod-eu"));
    assert!(r.enregistre("autre-2"));
    arreter(&app).await;
}
