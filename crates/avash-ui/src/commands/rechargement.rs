//! Rechargement de la page : le cœur oublie ce que la page disparue possédait.
//!
//! Les sessions vivent dans le processus Rust, les onglets dans la page. Quand
//! la page se recharge (F5 ou Ctrl+R sous `WebView2`, menu contextuel
//! « Recharger », moteur de rendu relancé), le front repart d'une liste vide
//! et renumérote ses onglets à partir de 1. Des sessions gardées par le cœur
//! resteraient établies sans onglet (un snippet « toutes les sessions » les
//! viserait), et un nouvel onglet héritant d'un ancien numéro enverrait ses
//! frappes à l'ancienne session. Une page neuve ne possède aucune session :
//! au début de chaque chargement, on ferme tout ce que l'ancienne tenait.
//!
//! Ce qui n'appartient pas à la page reste : les tunnels (relus par
//! `tunnel_status`), les chemins désignés, la configuration.

use super::sessions::{finaliser_enregistrement, SessionStore};
use super::TransfertsStore;
use avash::Verrou as _;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Manager as _};

/// Ce que la purge a fermé, pour le journal et les tests.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Purge {
    /// Sessions SSH et série retirées du magasin.
    pub sessions: usize,
    /// Processus de bureau distant arrêtés.
    pub bureaux: usize,
    /// Transferts SFTP (et copies directes) dont l'annulation a été demandée.
    pub transferts: usize,
}

/// Ferme tout ce que possédait la page qui vient de disparaître.
///
/// Appelée au début de chaque chargement de la fenêtre principale
/// (`on_page_load`, événement `Started`) ; au premier chargement, les magasins
/// sont vides et rien ne change.
///
/// - Sessions : la génération de page avance et le magasin se vide sous le
///   même verrou (voir `enregistrer_session_de_la_page`) ; une connexion encore
///   en vol pour l'ancienne page sera refusée à son arrivée. Les poignées sont
///   lâchées hors du verrou : leurs canaux se ferment, le relais s'arrête et
///   envoie le `disconnect`. Aucun `pty-closed` n'est émis (`clore_session` ne
///   trouve plus rien à retirer) : la nouvelle page n'a pas ces onglets, et un
///   numéro qu'elle a déjà réattribué ne doit pas se fermer sous elle.
/// - `en_cours` et `annules` décrivaient les onglets de l'ancienne page : ils
///   repartent vides, sinon un numéro réattribué hériterait d'une annulation.
/// - Transferts : leur drapeau d'annulation est levé ; la boucle s'arrête
///   entre deux blocs et la carte de reprise est écrite.
/// - Bureaux distants : ils s'arrêtent déjà sur la fermeture de leur
///   WebSocket, mais l'enfant mort resterait dans `RdpStore` (zombie sous
///   Linux) jusqu'à la réutilisation du numéro ; on les arrête et on les retire,
///   comme `rdp_close`.
pub fn purger_la_page<R: tauri::Runtime>(app: &AppHandle<R>) -> Purge {
    let mut purge = Purge::default();

    let store = app.state::<SessionStore>();
    let poignees = {
        let mut inner = store.inner.verrou();
        store.page.fetch_add(1, Ordering::AcqRel);
        store.en_cours.verrou().clear();
        store.annules.verrou().clear();
        std::mem::take(&mut *inner)
    };
    purge.sessions = poignees.len();
    for (id, h) in poignees {
        // Comme à la fermeture d'un onglet : l'erreur de vidage d'un
        // enregistrement ne doit pas se perdre dans le `Drop`.
        finaliser_enregistrement(app, id, &h.enregistreur);
        crate::journal_session::clore(app, &h.journal, crate::journal_session::RAISON_RECHARGEMENT);
        drop(h);
    }

    if let Some(transferts) = app.try_state::<TransfertsStore>() {
        let inner = transferts.inner.verrou();
        for drapeau in inner.values() {
            drapeau.store(true, Ordering::Relaxed);
        }
        purge.transferts = inner.len();
    }

    if let Some(rdp) = app.try_state::<crate::rdp::RdpStore>() {
        let enfants = std::mem::take(&mut *rdp.inner.verrou());
        purge.bureaux = enfants.len();
        for (_, mut enfant) in enfants {
            let _ = enfant.start_kill();
        }
        // Verrou tokio, pris sans attendre : l'entrée standard n'est tenue que
        // le temps d'une annonce (même choix que `rdp_close`). Si elle est
        // prise, l'entrée se fermera avec le processus arrêté.
        if let Ok(mut stdins) = rdp.stdins.try_lock() {
            stdins.clear();
        }
        rdp.journaux.verrou().clear();
        rdp.journaux_finis.verrou().clear();
        // Les lots en attente de consentement, les questions de sécurité
        // faible et les accords frais de l'ancienne page : un onglet neuf du
        // même numéro ne doit pas en hériter, ni une ouverture de la page
        // neuve consommer un accord qu'elle n'a pas demandé. L'état des
        // boîtes, lui, reste : il est tenu par cible et non par onglet, une
        // boîte encore ouverte se libère d'elle-même, et vider les refus
        // récents rendrait le répit à qui recharge la page.
        rdp.sorties.verrou().clear();
        rdp.questions_standard.verrou().clear();
        rdp.accords_standard.verrou().clear();
        rdp.questions_vnc_clair.verrou().clear();
        rdp.accords_vnc_clair.verrou().clear();
    }
    if let Some(questions) = app.try_state::<crate::cle_hote::QuestionsCleHote>() {
        questions.vider();
    }

    if purge != Purge::default() {
        tracing::info!(
            sessions = purge.sessions,
            bureaux = purge.bureaux,
            transferts = purge.transferts,
            "page rechargée : ce que l'ancienne page possédait est fermé"
        );
    }
    purge
}

#[cfg(test)]
mod tests {
    use super::{purger_la_page, Purge};
    use crate::commands::tests::{app_de_test, poignee, poignee_avec_clavier};
    use crate::commands::{
        enregistrer_session, enregistrer_session_de_la_page, open_sessions, page_courante,
        pty_close, SessionStore, TransfertsStore, CONNEXION_ANNULEE,
    };
    use avash::Verrou as _;
    use tauri::Manager as _;

    /// Après un rechargement, les sessions de l'ancienne page sont fermées :
    /// le canal du clavier se ferme (le relais s'arrête et se déconnecte) et
    /// le magasin est vide.
    #[tokio::test]
    async fn un_rechargement_de_la_page_ferme_les_sessions_du_coeur() {
        let app = app_de_test();
        let state = app.state::<SessionStore>();
        let (h1, mut clavier1) = poignee_avec_clavier(1);
        let (h2, mut clavier2) = poignee_avec_clavier(2);
        enregistrer_session(&state, 1, h1).unwrap();
        enregistrer_session(&state, 2, h2).unwrap();
        assert_eq!(open_sessions(app.state()).len(), 2);

        let purge = purger_la_page(app.handle());

        assert_eq!(purge.sessions, 2);
        assert!(open_sessions(app.state()).is_empty());
        // L'émetteur du clavier est lâché : la boucle PTY du cœur sort sur
        // `None` et ferme le canal SSH.
        assert!(clavier1.recv().await.is_none());
        assert!(clavier2.recv().await.is_none());
    }

    /// Le premier chargement trouve des magasins vides : rien n'est fermé, rien
    /// n'est journalisé, et l'application démarre normalement.
    #[test]
    fn le_premier_chargement_ne_ferme_rien() {
        let app = app_de_test();
        assert_eq!(purger_la_page(app.handle()), Purge::default());
    }

    /// Une connexion lancée par l'ancienne page et aboutie après le
    /// rechargement viserait un numéro que la nouvelle page attribue à un
    /// autre onglet. Elle est refusée comme une annulation.
    #[test]
    fn une_connexion_partie_avant_le_rechargement_est_refusee_a_son_arrivee() {
        let app = app_de_test();
        let state = app.state::<SessionStore>();
        state.en_cours.verrou().insert(1);
        let page_de_depart = page_courante(&state);

        purger_la_page(app.handle());

        let issue = enregistrer_session_de_la_page(&state, 1, page_de_depart, poignee(1));
        assert_eq!(issue.unwrap_err(), CONNEXION_ANNULEE);
        assert!(open_sessions(app.state()).is_empty());
        // La nouvelle page, elle, enregistre ses sessions normalement.
        let page = page_courante(&state);
        enregistrer_session_de_la_page(&state, 1, page, poignee(2)).unwrap();
        assert_eq!(open_sessions(app.state()).len(), 1);
    }

    /// `en_cours` et `annules` décrivaient les onglets de l'ancienne page :
    /// gardés, l'annulation d'un onglet fermé pendant sa connexion aurait
    /// frappé le premier onglet de la nouvelle page qui hérite de son numéro.
    #[tokio::test]
    async fn les_annulations_de_l_ancienne_page_ne_frappent_pas_la_nouvelle() {
        let app = app_de_test();
        let state = app.state::<SessionStore>();
        state.en_cours.verrou().insert(3);
        pty_close(app.handle().clone(), app.state(), 3)
            .await
            .unwrap();
        assert!(state.annules.verrou().contains(&3));

        purger_la_page(app.handle());

        assert!(state.annules.verrou().is_empty());
        assert!(state.en_cours.verrou().is_empty());
        enregistrer_session(&state, 3, poignee(1)).unwrap();
    }

    /// Les transferts de l'ancienne page sont annulés : leur boucle s'arrête
    /// entre deux blocs, carte de reprise écrite, au lieu de continuer pour une
    /// file que personne n'affiche plus.
    #[test]
    fn un_rechargement_annule_les_transferts_en_cours() {
        let app = app_de_test();
        let drapeau: avash::sftp::Annulation = std::sync::Arc::default();
        app.state::<TransfertsStore>()
            .inner
            .verrou()
            .insert(9, drapeau.clone());

        let purge = purger_la_page(app.handle());

        assert_eq!(purge.transferts, 1);
        assert!(drapeau.load(std::sync::atomic::Ordering::Relaxed));
    }

    /// Un rechargement oublie les lots en attente de consentement : un
    /// onglet neuf du même numéro hériterait d'un lot qu'il n'a jamais
    /// montré. Le refus récent d'une boîte, lui, survit : recharger la page
    /// ne rend pas le répit.
    #[tokio::test]
    async fn un_rechargement_oublie_les_lots_en_attente() {
        let app = app_de_test();
        let rdp = app.state::<crate::rdp::RdpStore>();
        rdp.sorties.verrou().insert(4, std::sync::Arc::default());
        let maintenant = std::time::Instant::now();
        let mut garde = crate::rdp::reserver_boite(&rdp, "srv:3389", maintenant).unwrap();
        garde.refusee();
        drop(garde);
        purger_la_page(app.handle());
        assert!(
            rdp.sorties.verrou().is_empty(),
            "lot de l'ancienne page gardé"
        );
        assert!(
            crate::rdp::reserver_boite(&rdp, "srv:3389", std::time::Instant::now()).is_err(),
            "le rechargement a rendu le répit"
        );
        assert!(rdp.journaux_finis.verrou().is_empty());
    }

    /// Les questions de sécurité faible et les accords frais de l'ancienne
    /// page ne survivent pas au rechargement : la page neuve renumérote ses
    /// onglets, et l'onglet 2 neuf n'a rien demandé.
    #[tokio::test]
    async fn un_rechargement_oublie_questions_et_accords() {
        use crate::{rdp_standard, vnc_clair};
        let app = app_de_test();
        let rdp = app.state::<crate::rdp::RdpStore>();
        let q =
            rdp_standard::question_depuis_erreur("[AVASH_RDP_SECURITE_STANDARD] x", "h", 3389, "u")
                .unwrap();
        rdp.questions_standard.verrou().insert(2, q);
        rdp.accords_standard.verrou().insert(
            "h:3389".into(),
            rdp_standard::Accord {
                utilisateur: "u".into(),
                toujours: false,
                donne: std::time::Instant::now(),
                empreinte: None,
            },
        );
        let qv =
            vnc_clair::question_depuis_erreur(&format!("{} x", vnc_clair::MARQUEUR), "h", 5900)
                .unwrap();
        rdp.questions_vnc_clair.verrou().insert(3, qv);
        rdp.accords_vnc_clair.verrou().insert(
            "h:5900".into(),
            vnc_clair::Accord {
                toujours: false,
                donne: std::time::Instant::now(),
            },
        );
        let cles = app.state::<crate::cle_hote::QuestionsCleHote>();
        cles.retenir_depuis_erreur(
            5,
            "[AVASH_HOST_KEY_CHANGED] LA CLÉ D'HÔTE A CHANGÉ pour 10.0.0.7:22.\n\nx",
        );
        purger_la_page(app.handle());
        assert!(rdp.questions_standard.verrou().is_empty());
        assert!(rdp.accords_standard.verrou().is_empty());
        assert!(rdp.questions_vnc_clair.verrou().is_empty());
        assert!(rdp.accords_vnc_clair.verrou().is_empty());
        assert!(cles.question(5).is_none(), "question de clé d'hôte gardée");
    }

    /// Le processus d'un bureau de l'ancienne page ne reste pas dans
    /// `RdpStore` (zombie sous Linux) jusqu'à la réutilisation de son numéro.
    #[cfg(unix)]
    #[tokio::test]
    async fn un_rechargement_arrete_les_processus_de_bureau() {
        let app = app_de_test();
        let enfant = tokio::process::Command::new("sleep")
            .arg("30")
            .kill_on_drop(true)
            .spawn()
            .expect("processus de test");
        let pid = enfant.id().expect("pid");
        app.state::<crate::rdp::RdpStore>()
            .inner
            .verrou()
            .insert(4, enfant);

        let purge = purger_la_page(app.handle());

        assert_eq!(purge.bureaux, 1);
        assert!(app
            .state::<crate::rdp::RdpStore>()
            .inner
            .verrou()
            .is_empty());
        // Le signal est parti : le processus disparaît (ou n'est plus qu'un
        // zombie récolté par tokio) en peu de temps.
        let proc = std::path::PathBuf::from(format!("/proc/{pid}/status"));
        let mut vivant = true;
        for _ in 0..100 {
            let etat = std::fs::read_to_string(&proc).unwrap_or_default();
            if etat.is_empty() || etat.contains("State:\tZ") {
                vivant = false;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(!vivant, "le processus du bureau tourne encore");
    }
}
