//! Les commandes des Paramètres du journal de session (tâche 6 de la phase 1,
//! 28 novembre 2026) : bornage de la rétention, phrases de passe trop
//! courtes, export puis import des clés, bascule à chaud d'un lancement sans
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
    let app = app_de_test_avec(JournalSessions::nouveau(Some(dir.to_owned())));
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
    // L'identifiant de la clé maîtresse est dans l'en-tête (octets 6 à 14,
    // après « AVJ1 » et la version).
    let cles_des_fichiers: Vec<[u8; 8]> = fichiers
        .iter()
        .map(|f| std::fs::read(f).unwrap()[6..14].try_into().unwrap())
        .collect();
    assert!(
        cles_des_fichiers.contains(&avant.courante),
        "{cles_des_fichiers:?}"
    );
    assert!(
        cles_des_fichiers.contains(&apres.courante),
        "{cles_des_fichiers:?}"
    );
    let verif = verifier_tout(&journal(&app)).await.unwrap();
    let sessions: Vec<_> = verif
        .iter()
        .filter(|s| s.id != avash::journal::index::ID_INDEX)
        .collect();
    assert_eq!(sessions.len(), 2, "{verif:?}");
    assert!(sessions.iter().all(|s| s.etat == "intacte"), "{verif:?}");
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
    let app = demarrer(&dir);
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
    clore(&app, &a).await;
    clore(&app, &b).await;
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
    assert!(
        verif
            .iter()
            .any(|s| s.etat == "intacte" && s.id != avash::journal::index::ID_INDEX),
        "{verif:?}"
    );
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
    let sessions: Vec<_> = verif
        .iter()
        .filter(|s| s.id != avash::journal::index::ID_INDEX)
        .collect();
    assert_eq!(sessions.len(), 1, "{verif:?}");
    assert_eq!(sessions[0].etat, "intacte", "{verif:?}");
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
