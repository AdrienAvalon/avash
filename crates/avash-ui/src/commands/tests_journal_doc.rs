//! Les commandes de la fenêtre « Générer une doc » et des repères (phase 2,
//! tâche 8) : la liste des sessions d'une période, l'aperçu de relecture de
//! la doc client, la génération avec les exclusions, le refus de la
//! classification quand le réglage est éteint, et le repère noté dans le
//! journal de l'onglet.
//!
//! Comme `tests_journal_reglages`, les sessions s'ouvrent par
//! `ouvrir_journal` directement, sans serveur SSH : ces tests tournent sur
//! toutes les plateformes. La boîte native (dossier, archive) n'est pas
//! jouée : on appelle ce qui la précède et ce qui la suit.

use super::tests::{app_de_test_avec, with_ssh_config, HomeGuard};
use super::*;
use crate::journal_session::{self, JournalOnglet, JournalSessions};
use avash::journal::cles;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::Manager as _;
use zeroize::Zeroizing;

type AppDeTest = tauri::App<tauri::test::MockRuntime>;

/// Le mot de passe tapé sans écho à l'invite de `sudo`.
const TEMOIN_MDP: &str = "Temoin-Mdp-Sudo-42";
/// Le mot de passe écrit dans la ligne de commande.
const TEMOIN_CMD: &str = "S3cretEnLigne77";
/// Le mot de passe injecté par Avash (mot de passe enregistré).
const TEMOIN_INJECTE: &str = "Injecte-Par-Avash-99";
const PHRASE_ARCHIVE: &str = "une phrase d'archive assez longue";

fn jeton() -> String {
    format!("ghp_{}", "Wx7".repeat(12))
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

async fn arreter(app: &AppDeTest) {
    let h = app.handle().clone();
    tokio::task::spawn_blocking(move || h.state::<JournalSessions>().arreter())
        .await
        .unwrap();
}

async fn clore(app: &AppDeTest, j: &JournalOnglet) {
    journal_session::clore(app.handle(), j, "closed");
    journal(app).attendre_le_calme().await;
}

/// Une commande tapée avec son écho, sa sortie, sa `cmd` et son code.
fn taper(j: &JournalOnglet, texte: &str, sortie: &str, code: i32) {
    for c in texte.chars() {
        journal_session::noter_entree(j, &c.to_string(), false, false);
        journal_session::noter_sortie(j, &c.to_string());
    }
    journal_session::noter_entree(j, "\r", false, false);
    journal_session::noter_sortie(j, "\r\n");
    if !sortie.is_empty() {
        journal_session::noter_sortie(j, sortie);
    }
    journal_session::noter_commande(j, texte, Some("/srv/www"));
    journal_session::noter_code(j, code);
    journal_session::noter_sortie(j, "moi@hote:~$ ");
}

/// Une intervention close sur `hote.exemple` : un repère, `sudo` et son mot
/// de passe sans écho (sans verdict écrit : le détecteur le voit), un mot de
/// passe en ligne de commande, un jeton affiché, un mot de passe injecté,
/// puis `uptime` et `systemctl restart nginx`.
async fn intervention(app: &AppDeTest) {
    let j = journal_session::ouvrir_journal(
        app.handle(),
        1,
        journal_session::meta("ssh", "hote.exemple", 22, Some("moi"), "hote", None),
    )
    .await;
    journal_session::noter_sortie(&j, "moi@hote:~$ ");
    assert!(journal_session::noter_repere(&j, "Mise à jour de nginx"));
    // `sudo` : l'invite, puis la saisie sans écho.
    for c in "sudo -v".chars() {
        journal_session::noter_entree(&j, &c.to_string(), false, false);
        journal_session::noter_sortie(&j, &c.to_string());
    }
    journal_session::noter_entree(&j, "\r", false, false);
    journal_session::noter_sortie(&j, "\r\n[sudo] password for moi: ");
    journal_session::noter_commande(&j, "sudo -v", None);
    journal_session::noter_entree(&j, &format!("{TEMOIN_MDP}\r"), false, false);
    journal_session::noter_sortie(&j, "\r\n");
    journal_session::noter_code(&j, 0);
    journal_session::noter_sortie(&j, "moi@hote:~$ ");
    taper(
        &j,
        &format!("mysql -u root -p{TEMOIN_CMD} -e 'select 1'"),
        "1\r\n",
        0,
    );
    taper(
        &j,
        "printenv | grep TOKEN",
        &format!("GITHUB_TOKEN={}\r\n", jeton()),
        0,
    );
    journal_session::noter_entree(&j, &format!("{TEMOIN_INJECTE}\r"), false, true);
    taper(&j, "uptime", " 10:00:00 up 3 days\r\n", 0);
    taper(&j, "systemctl restart nginx", "", 0);
    clore(app, &j).await;
}

fn maintenant_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

/// Les sessions des dernières 24 h (et de l'heure qui vient).
async fn ids(app: &AppDeTest) -> Vec<String> {
    let liste = sessions_de(&journal(app), 0, maintenant_ms() + 3_600_000)
        .await
        .unwrap();
    liste.sessions.into_iter().map(|s| s.id).collect()
}

fn options(profil: &str) -> OptionsDoc {
    serde_json::from_value(serde_json::json!({
        "profil": profil,
        "langue": "fr",
        "protection": "aucune",
        "auteur": "Ada",
    }))
    .unwrap()
}

fn classifiee() -> OptionsDoc {
    serde_json::from_value(serde_json::json!({
        "profil": "procedure",
        "langue": "fr",
        "protection": "aucune",
        "classification": "secret",
        "champs": {
            "echeance": "2036-11-28",
            "autorite": "Autorité du test",
            "auteur": "Ada",
            "date_emission": "2026-11-28",
            "enregistrement": "N° 1",
        },
    }))
    .unwrap()
}

/// Les fichiers sous `dir`, récursivement.
fn fichiers_sous(dir: &Path) -> Vec<PathBuf> {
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
            } else {
                tout.push(p);
            }
        }
    }
    tout
}

/// Le `.md` écrit dans le dossier rendu par la génération.
fn md_ecrit(dossier: &str) -> String {
    let d = PathBuf::from(dossier);
    let nom = d.file_name().unwrap().to_string_lossy().into_owned();
    std::fs::read_to_string(d.join(format!("{nom}.md"))).unwrap()
}

/// La liste ne dit que l'hôte, l'heure et l'état ; une période vide rend
/// une liste vide, une période à l'envers est refusée.
#[tokio::test]
async fn la_liste_des_sessions_ne_dit_que_l_hote_l_heure_et_l_etat() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    intervention(&app).await;
    let liste = sessions_de(&journal(&app), 0, maintenant_ms() + 3_600_000)
        .await
        .unwrap();
    assert_eq!(liste.sessions.len(), 1, "{liste:?}");
    let s = &liste.sessions[0];
    assert_eq!(s.hote, "hote.exemple");
    assert_eq!(s.alias, "hote");
    assert_eq!(s.etat, "intacte");
    assert!(s.fin_ms.is_some());
    let json = serde_json::to_string(&liste).unwrap();
    for t in [TEMOIN_MDP, TEMOIN_CMD, TEMOIN_INJECTE, "uptime", "printenv"] {
        assert!(!json.contains(t), "« {t} » dans la liste : {json}");
    }
    // Une période d'avant l'intervention : rien.
    let vide = sessions_de(&journal(&app), 0, 1_000).await.unwrap();
    assert_eq!(vide.sessions, []);
    assert_eq!(
        sessions_de(&journal(&app), 2_000, 1_000).await.unwrap_err(),
        PERIODE_INVERSEE
    );
    arreter(&app).await;
}

/// Review Focus 5 : une sélection vide est refusée par l'aperçu comme par la
/// génération, et rien n'est écrit.
#[tokio::test]
async fn une_selection_vide_est_refusee_sans_rien_ecrire() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    intervention(&app).await;
    assert_eq!(
        apercu_de(&journal(&app), vec![], options("client"))
            .await
            .unwrap_err(),
        SELECTION_VIDE
    );
    let refus = preparer_document(&journal(&app), vec![], options("procedure"), vec![], None)
        .await
        .err()
        .unwrap();
    assert_eq!(refus, SELECTION_VIDE);
    // Un identifiant que le journal ne connaît pas : refusé, nommé.
    let refus = preparer_document(
        &journal(&app),
        vec!["inconnue".into()],
        options("procedure"),
        vec![],
        None,
    )
    .await
    .err()
    .unwrap();
    assert!(refus.contains("session inconnue du journal"), "{refus}");
    let sortie = g.dir.join("documents");
    std::fs::create_dir_all(&sortie).unwrap();
    assert_eq!(fichiers_sous(&sortie), Vec::<PathBuf>::new());
    arreter(&app).await;
}

/// Review Focus 1 et 2 : l'aperçu que reçoit la page ne porte aucun secret,
/// ni le mot de passe tapé sans écho, ni celui de la ligne de commande, ni le
/// jeton affiché, ni le mot de passe injecté ; l'aperçu de l'audit n'existe
/// pas.
#[tokio::test]
async fn l_apercu_ne_porte_aucun_contenu_non_masque() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    intervention(&app).await;
    let ids = ids(&app).await;
    for profil in ["client", "procedure"] {
        let a = apercu_de(&journal(&app), ids.clone(), options(profil))
            .await
            .unwrap();
        let json = serde_json::to_string(&a).unwrap();
        for t in [TEMOIN_MDP, TEMOIN_CMD, TEMOIN_INJECTE, &jeton()] {
            assert!(
                !json.contains(t),
                "{profil} : « {t} » dans l'aperçu : {json}"
            );
        }
        assert!(!json.contains("Wx7Wx7"), "{json}");
        // Le reste est là : l'aperçu n'est pas vide pour rien.
        assert!(json.contains("systemctl restart nginx"), "{json}");
        assert!(json.contains("Mise à jour de nginx"), "{json}");
        // Les étapes qui portaient un secret sont là, masquées : le test ne
        // passe pas parce qu'elles auraient disparu.
        assert!(json.contains("mysql -u root"), "{json}");
        assert!(json.contains("GITHUB_TOKEN"), "{json}");
    }
    let refus = apercu_de(&journal(&app), ids, options("audit"))
        .await
        .unwrap_err();
    assert!(refus.contains("l'audit n'a pas d'aperçu"), "{refus}");
    arreter(&app).await;
}

/// Les exclusions de la relecture s'appliquent au document écrit : `uptime`
/// retiré n'y est plus, le reste y est ; sans exclusion, il y est.
#[tokio::test]
async fn les_exclusions_de_la_relecture_sont_appliquees() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    intervention(&app).await;
    let ids = ids(&app).await;
    let a = apercu_de(&journal(&app), ids.clone(), options("client"))
        .await
        .unwrap();
    let uptime = a
        .elements
        .iter()
        .find(|e| e.commande.as_deref() == Some("uptime"))
        .expect("uptime dans l'aperçu")
        .index;
    let sortie = g.dir.join("documents");
    std::fs::create_dir_all(&sortie).unwrap();

    let doc = preparer_document(
        &journal(&app),
        ids.clone(),
        options("client"),
        vec![uptime],
        Some(a.empreinte.clone()),
    )
    .await
    .unwrap();
    let ecrit = ecrire_document(doc, Cible::Dossier(sortie.clone()), None)
        .await
        .unwrap();
    let md = md_ecrit(&ecrit);
    assert!(!md.contains("uptime"), "{md}");
    assert!(md.contains("systemctl restart nginx"), "{md}");
    for t in [TEMOIN_MDP, TEMOIN_CMD, TEMOIN_INJECTE, &jeton()] {
        assert!(!md.contains(t), "« {t} » dans la doc client : {md}");
    }

    // La même relecture sans exclusion : `uptime` y est. Le même jour, le
    // même nom : un second dossier à côté, jamais d'écrasement.
    let doc = preparer_document(
        &journal(&app),
        ids,
        options("client"),
        vec![],
        Some(a.empreinte.clone()),
    )
    .await
    .unwrap();
    let second = ecrire_document(doc, Cible::Dossier(sortie.clone()), None)
        .await
        .unwrap();
    assert_ne!(second, ecrit);
    assert!(second.ends_with("-2"), "{second}");
    assert!(md_ecrit(&second).contains("uptime"));
    assert_eq!(md_ecrit(&ecrit), md, "le premier document n'a pas bougé");
    arreter(&app).await;
}

/// La doc client se relit avant d'être générée : sans empreinte, refusée ;
/// avec une empreinte qui ne correspond plus aux sessions, refusée aussi
/// (les exclusions viseraient d'autres étapes). Rien n'est écrit.
#[tokio::test]
async fn une_relecture_absente_ou_perimee_est_refusee() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    intervention(&app).await;
    let ids = ids(&app).await;
    let refus = preparer_document(&journal(&app), ids.clone(), options("client"), vec![], None)
        .await
        .err()
        .unwrap();
    assert_eq!(refus, RELECTURE_EXIGEE);
    let refus = preparer_document(
        &journal(&app),
        ids.clone(),
        options("client"),
        vec![0],
        Some("0".repeat(64)),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(refus, RELECTURE_PERIMEE);
    // Des exclusions sans relecture, même en procédure : refusées.
    let refus = preparer_document(&journal(&app), ids, options("procedure"), vec![0], None)
        .await
        .err()
        .unwrap();
    assert_eq!(refus, RELECTURE_EXIGEE);
    arreter(&app).await;
}

/// Réglage éteint (par défaut) : la classification est refusée côté natif,
/// par l'aperçu comme par la génération. Allumée, elle passe.
#[tokio::test]
async fn la_classification_est_refusee_tant_que_le_reglage_est_eteint() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    intervention(&app).await;
    let ids = ids(&app).await;
    assert!(
        !reglages_de(&journal(&app))
            .await
            .unwrap()
            .classification_activee
    );
    assert_eq!(
        apercu_de(&journal(&app), ids.clone(), classifiee())
            .await
            .unwrap_err(),
        CLASSIFICATION_DESACTIVEE
    );
    let refus = preparer_document(&journal(&app), ids.clone(), classifiee(), vec![], None)
        .await
        .err()
        .unwrap();
    assert_eq!(refus, CLASSIFICATION_DESACTIVEE);

    assert_eq!(classification_de(&journal(&app), true).await, Ok(true));
    assert!(
        reglages_de(&journal(&app))
            .await
            .unwrap()
            .classification_activee
    );
    let doc = preparer_document(&journal(&app), ids.clone(), classifiee(), vec![], None)
        .await
        .unwrap();
    let sortie = g.dir.join("documents");
    std::fs::create_dir_all(&sortie).unwrap();
    let ecrit = ecrire_document(doc, Cible::Dossier(sortie), None)
        .await
        .unwrap();
    assert!(md_ecrit(&ecrit).contains("Autorité du test"));

    assert_eq!(classification_de(&journal(&app), false).await, Ok(false));
    let refus = preparer_document(&journal(&app), ids, classifiee(), vec![], None)
        .await
        .err()
        .unwrap();
    assert_eq!(refus, CLASSIFICATION_DESACTIVEE);
    arreter(&app).await;
}

/// L'audit ne sort que dans une archive chiffrée, sous une phrase d'au moins
/// 16 caractères : rien de lisible sans elle, et un dossier lui est refusé.
#[tokio::test]
async fn l_audit_sort_dans_une_archive_chiffree_seulement() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    intervention(&app).await;
    let ids = ids(&app).await;
    let sortie = g.dir.join("documents");
    std::fs::create_dir_all(&sortie).unwrap();
    let doc = preparer_document(&journal(&app), ids.clone(), options("audit"), vec![], None)
        .await
        .unwrap();
    let refus = ecrire_document(doc, Cible::Dossier(sortie.clone()), None)
        .await
        .unwrap_err();
    assert_eq!(refus, AUDIT_EN_ARCHIVE);
    let doc = preparer_document(&journal(&app), ids.clone(), options("audit"), vec![], None)
        .await
        .unwrap();
    let refus = ecrire_document(doc, Cible::Archive(sortie.join("a.zip")), None)
        .await
        .unwrap_err();
    assert_eq!(refus, AUDIT_PHRASE_EXIGEE);
    assert_eq!(fichiers_sous(&sortie), Vec::<PathBuf>::new());

    let doc = preparer_document(&journal(&app), ids, options("audit"), vec![], None)
        .await
        .unwrap();
    let chemin = sortie.join("audit.zip");
    let ecrit = ecrire_document(
        doc,
        Cible::Archive(chemin.clone()),
        Some(Zeroizing::new(PHRASE_ARCHIVE.to_owned())),
    )
    .await
    .unwrap();
    assert_eq!(PathBuf::from(&ecrit), chemin);
    let octets = std::fs::read(&chemin).unwrap();
    let brut = String::from_utf8_lossy(&octets);
    for t in [TEMOIN_MDP, TEMOIN_CMD, "systemctl"] {
        assert!(!brut.contains(t), "« {t} » en clair dans l'archive");
    }
    arreter(&app).await;
}

/// Ctrl+Maj+M : le repère est noté dans le journal de l'onglet, rogné, sans
/// touche de contrôle ; un titre vide est refusé, comme un onglet qui
/// n'enregistre plus.
#[tokio::test]
async fn le_repere_est_note_dans_le_journal_de_l_onglet() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    let app = demarrer(&dir);
    let j = journal_session::ouvrir_journal(
        app.handle(),
        3,
        journal_session::meta("ssh", "hote.exemple", 22, Some("moi"), "hote", None),
    )
    .await;
    assert_eq!(repere_dans(&j, "  Étape\u{7} 1  "), Ok(()));
    assert_eq!(repere_dans(&j, " \t "), Err(REPERE_VIDE.to_owned()));
    let long = "x".repeat(500);
    assert_eq!(repere_dans(&j, &long), Ok(()));
    clore(&app, &j).await;
    assert_eq!(
        repere_dans(&j, "après la clôture"),
        Err(journal_session::ONGLET_NON_ENREGISTRE.to_owned())
    );
    let fichier = fichiers_sous(&dir)
        .into_iter()
        .find(|p| {
            p.extension().is_some_and(|x| x == "avj")
                && !p
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("index")
        })
        .expect("le journal de l'onglet");
    let r =
        avash::journal::relire(&fichier, &cles::charger_ou_creer(&dir).unwrap().jeu.cles).unwrap();
    let titres: Vec<(&str, &str)> = r
        .evenements
        .iter()
        .filter_map(|e| match e {
            avash::journal::Evenement::Marker { ts, title, .. } => {
                Some((ts.as_str(), title.as_str()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(titres.len(), 2, "{titres:?}");
    assert_eq!(titres[0].1, "Étape  1");
    assert!(
        titres[0].0.ends_with('Z') && titres[0].0.contains('T'),
        "{titres:?}"
    );
    assert_eq!(
        titres[1].1.chars().count(),
        journal_session::REPERE_MAX,
        "un titre borné"
    );
    arreter(&app).await;
}

/// `journal.yaml` reste compatible : un fichier de la phase 1 se relit
/// classification éteinte, et changer un réglage garde l'autre.
#[tokio::test]
async fn les_reglages_restent_compatibles_et_independants() {
    let g = with_ssh_config("");
    let dir = racine(&g);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("journal.yaml"), "retention_days: 90\n").unwrap();
    let app = demarrer(&dir);
    let r = reglages_de(&journal(&app)).await.unwrap();
    assert_eq!((r.retention_jours, r.classification_activee), (90, false));
    assert_eq!(classification_de(&journal(&app), true).await, Ok(true));
    assert_eq!(
        avash::journal::reglages::lire(&dir).retention_jours,
        90,
        "allumer la classification garde la rétention"
    );
    assert_eq!(retention_de(&journal(&app), 180).await, Ok(180));
    assert!(
        avash::journal::reglages::lire(&dir).classification_activee,
        "changer la rétention garde la classification"
    );
    arreter(&app).await;
}
