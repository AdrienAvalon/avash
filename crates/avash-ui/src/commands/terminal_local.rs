//! Terminal local : un shell du poste dans un onglet de terminal.
//!
//! Une session locale est une session comme les autres pour le front et pour
//! le magasin : mêmes canaux clavier, taille et sortie, même relais vers
//! `pty-output`, mêmes `pty_write`, `pty_resize` et `pty_close`. Elle n'a ni
//! SFTP ni commande à distance, et n'entre pas dans le journal des sessions.
//!
//! La page ne désigne pas un programme : elle rend l'identifiant d'un shell
//! de la liste que le cœur a dressée, et le cœur le recherche dans cette
//! liste.
//!
//! Un shell du poste a les droits de l'utilisateur : la page ne décide pas
//! seule d'en ouvrir un. L'accord se donne dans une boîte NATIVE et vaut
//! jusqu'à la fermeture d'Avash ; sans lui, [`local_open`] refuse quoi que la
//! page demande.

use super::sessions::{
    enregistrer_session_de_la_page, inscrire_ouverture, lancer_relais, page_courante,
    Enregistrement, SessionHandle, SessionStore, SESSION_EPOCH,
};
use crate::journal_session::{self, JournalOnglet};
use crate::rdp_standard::{self, Boite};
use avash::Verrou as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::AppHandle;

/// L'accord donné dans la boîte native d'ouvrir des shells du poste, pour la
/// durée du processus. Géré par l'application.
#[derive(Default, Clone)]
pub struct AccordLocal(Arc<AtomicBool>);

impl AccordLocal {
    /// Le terminal local a-t-il été accepté ?
    #[must_use]
    pub(crate) fn accorde(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// Retient l'accord donné dans la boîte native. Pas une commande.
    pub(crate) fn accorder(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Ce que rend [`local_open`] tant que l'accord n'a pas été donné.
pub(crate) const REFUS: &str =
    "Terminal local refusé : l'ouverture d'un shell de cet ordinateur n'a pas été acceptée.";

/// La variable de la suite bout en bout qui tient lieu d'accord : la boîte
/// native, aucun pilote de la suite ne sait la conduire. Elle n'agit que sous
/// le pilotage de la suite (`variable_de_la_suite`, `SECURITY.md`), et le
/// shell ne la reçoit pas.
pub(crate) const ACCORD_E2E: &str = "AVASH_E2E_TERMINAL_LOCAL";

/// Refus d'une valeur de [`ACCORD_E2E`] autre que `1`.
pub(crate) const ACCORD_E2E_INVALIDE: &str = "AVASH_E2E_TERMINAL_LOCAL ne vaut pas 1";

/// L'accord imposé par [`ACCORD_E2E`] (valeur `valeur`), s'il est posé.
/// Fermé : toute autre valeur que `1` est une erreur, pas un retour discret
/// à la boîte (une variable de test mal posée doit se voir).
pub(crate) fn accord_e2e(valeur: Option<&std::ffi::OsStr>) -> Result<bool, String> {
    match valeur {
        None => Ok(false),
        Some(v) if v == "1" => Ok(true),
        Some(_) => Err(ACCORD_E2E_INVALIDE.to_owned()),
    }
}

/// La boîte : ce qu'un shell du poste peut faire, dit sans détour.
pub(crate) fn boite(anglais: bool) -> Boite {
    if anglais {
        Boite::nouvelle(
            "Open a terminal on this computer?",
            "A local terminal runs a shell of this computer with your rights: it can read \
             and change your files and start any program.\n\nThe consent holds until Avash \
             is closed: until then, Avash opens local terminals without asking again."
                .to_owned(),
            "Do not open",
            "Open a terminal",
            "Cancel",
        )
    } else {
        Boite::nouvelle(
            "Ouvrir un terminal sur cet ordinateur ?",
            "Un terminal local lance un shell de cet ordinateur avec vos droits : il peut \
             lire et modifier vos fichiers et lancer tout programme.\n\nL'accord vaut \
             jusqu'à la fermeture d'Avash : d'ici là, Avash ouvre des terminaux locaux \
             sans redemander."
                .to_owned(),
            "Ne pas ouvrir",
            "Ouvrir un terminal",
            "Annuler",
        )
    }
}

/// Demande, dans une boîte NATIVE, l'accord d'ouvrir des shells du poste.
/// Rend `true` s'il est donné ou l'était déjà.
///
/// La page peut demander la boîte, pas y répondre ; une boîte de
/// consentement à la fois et un répit après un refus (`rdp::reserver_boite`).
#[tauri::command]
pub async fn local_accord<R: tauri::Runtime>(
    app: AppHandle<R>,
    anglais: Option<bool>,
) -> Result<bool, String> {
    use tauri::Manager as _;
    let accord = app.state::<AccordLocal>();
    if accord.accorde() {
        return Ok(true);
    }
    // Sans shell à ouvrir (paquet Flatpak), la question ne se pose pas.
    if !super::bloquant(|| Ok(avash::terminal_local::propose_un_shell())).await? {
        return Err(avash::terminal_local::AUCUN_SHELL.to_owned());
    }
    if accord_e2e(super::variable_de_la_suite(ACCORD_E2E).as_deref())? {
        tracing::warn!("accord au terminal local tenu de {ACCORD_E2E} (suite bout en bout)");
        accord.accorder();
        return Ok(true);
    }
    let rdp = app.state::<crate::rdp::RdpStore>();
    let mut garde = crate::rdp::reserver_boite(&rdp, "terminal local", std::time::Instant::now())?;
    let question = boite(anglais == Some(true));
    let reponse = crate::rdp::montrer_boite(&app, &question).await;
    if rdp_standard::lire_question(&question, &reponse).is_some() {
        garde.refusee();
        return Ok(false);
    }
    accord.accorder();
    Ok(true)
}

/// Les shells que le poste propose, celui de l'utilisateur en tête.
///
/// Sous Windows, la liste interroge WSL, qui peut mettre quelques secondes à
/// répondre : hors des fils du runtime.
#[tauri::command]
pub async fn local_shells() -> Result<Vec<avash::terminal_local::ShellLocal>, String> {
    super::bloquant(|| Ok(avash::terminal_local::lister())).await
}

/// Ouvre un shell dans l'onglet `id` et rend le libellé de l'onglet. `shell`
/// est un identifiant rendu par `local_shells` ; sans lui, c'est le shell que
/// le poste propose d'abord.
///
/// Refusé tant que l'accord de [`local_accord`] n'a pas été donné.
///
/// Générique sur le moteur pour que les tests y passent la poignée d'un
/// moteur factice.
#[tauri::command]
pub async fn local_open<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: tauri::State<'_, SessionStore>,
    id: u64,
    shell: Option<String>,
    cols: u32,
    rows: u32,
) -> Result<String, String> {
    use tauri::Manager as _;
    if !app.state::<AccordLocal>().accorde() {
        return Err(REFUS.to_owned());
    }
    let page = inscrire_ouverture(&state, id);
    // Le lancement touche au système (pseudo-terminal, création de
    // processus) : hors des fils du runtime.
    let ouverture = super::bloquant(move || {
        avash::terminal_local::ouvrir(shell.as_deref(), cols, rows).map_err(|e| format!("{e:#}"))
    })
    .await;
    let session = match ouverture {
        Ok(s) => s,
        Err(e) => {
            // Page rechargée entre-temps : voir `open_on_target`.
            if page_courante(&state) == page {
                state.en_cours.verrou().remove(&id);
                state.annules.verrou().remove(&id);
            }
            return Err(e);
        }
    };
    let label = session.label.clone();
    let epoch = SESSION_EPOCH.fetch_add(1, Ordering::Relaxed);
    let enregistreur: Enregistrement = std::sync::Arc::new(Mutex::new(None));
    // Pas de journal de session : il enregistre ce qu'on fait sur un serveur
    // ou un équipement, et s'annonce ainsi. Un shell du poste n'y entre pas,
    // d'autant qu'aucun menu d'hôte ne permettrait de l'en exclure.
    let journal = JournalOnglet::default();
    let enregistre = enregistrer_session_de_la_page(
        &state,
        id,
        page,
        SessionHandle {
            securite: None,
            epoch,
            input: session.in_tx,
            resize: session.resize_tx,
            sftp: Mutex::new(None),
            ouvrir_sftp: std::sync::Arc::new(|| {
                Box::pin(async { Err("Pas de SFTP dans un terminal local.".to_owned()) })
            }),
            executer: std::sync::Arc::new(|_, _| {
                Box::pin(async {
                    Err("Pas de commande à distance dans un terminal local.".to_owned())
                })
            }),
            label: label.clone(),
            // Aucune adresse : un autre hôte ne peut pas joindre ce poste par
            // cette session.
            cible: (String::new(), 0, String::new()),
            machine: crate::machine::Machine::default(),
            enregistreur: enregistreur.clone(),
            journal: journal.clone(),
            coupure: std::sync::Arc::default(),
            vie: tokio::sync::watch::Sender::default(),
        },
    );
    if let Err(e) = enregistre {
        // La poignée refusée est lâchée ici : ses canaux se ferment, le
        // shell reçoit le raccrochage.
        journal_session::clore(&app, &journal, journal_session::RAISON_ANNULATION);
        return Err(e);
    }
    // Même relais que SSH (regroupement, contre-pression, garde de fin de
    // session) ; ni sonde d'OS ni déconnexion à attendre.
    let _relais = lancer_relais(
        app,
        id,
        epoch,
        session.out_rx,
        (enregistreur, journal),
        async {},
        async {},
    );
    Ok(label)
}

/// Tests de `local_open` sur le shell du poste d'essai.
#[cfg(test)]
#[cfg(unix)]
mod tests_terminal_local {
    use super::{
        accord_e2e, boite, local_accord, local_open, local_shells, AccordLocal,
        ACCORD_E2E_INVALIDE, REFUS,
    };
    use crate::commands::tests::{app_de_test, ecouter, with_ssh_config};
    use crate::commands::{
        open_sessions, pty_close, pty_resize, pty_write, sftp_of, SessionStore, CONNEXION_ANNULEE,
    };
    use crate::rdp_standard;
    use tauri::Manager as _;

    type App = tauri::App<tauri::test::MockRuntime>;

    // Chaque essai isole le dossier personnel : le shell y démarre, et celui
    // d'un essai voisin peut disparaître entre le contrôle et le lancement.

    /// Le shell par défaut du poste d'essai, ou `None` s'il n'en propose
    /// aucun (bac à sable).
    async fn shell() -> Option<String> {
        local_shells()
            .await
            .unwrap()
            .into_iter()
            .next()
            .map(|s| s.id)
    }

    async fn ouvrir(app: &App, id: u64, shell: &str) -> Result<String, String> {
        ouvrir_sur(app, id, Some(shell)).await
    }

    /// Ouvre comme après l'accord donné dans la boîte native.
    async fn ouvrir_sur(app: &App, id: u64, shell: Option<&str>) -> Result<String, String> {
        app.state::<AccordLocal>().accorder();
        ouvrir_sans_accord(app, id, shell).await
    }

    async fn ouvrir_sans_accord(app: &App, id: u64, shell: Option<&str>) -> Result<String, String> {
        local_open(
            app.handle().clone(),
            app.state::<SessionStore>(),
            id,
            shell.map(str::to_owned),
            100,
            30,
        )
        .await
    }

    fn en_cours_vide(app: &App) -> bool {
        let s = app.state::<SessionStore>();
        let vide = s.en_cours.lock().unwrap().is_empty() && s.annules.lock().unwrap().is_empty();
        vide
    }

    fn ouverte(app: &App, id: u64) -> bool {
        app.state::<SessionStore>()
            .inner
            .lock()
            .unwrap()
            .contains_key(&id)
    }

    /// Attend que la sortie relayée contienne `attendu`.
    async fn attendre_sortie(
        sorties: &std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
        attendu: &str,
    ) -> String {
        let mut texte = String::new();
        for _ in 0..200 {
            texte = sorties
                .lock()
                .unwrap()
                .iter()
                .filter_map(|v| v["data"].as_str().map(str::to_owned))
                .collect();
            if texte.contains(attendu) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        texte
    }

    async fn taper(app: &App, id: u64, texte: &str) {
        pty_write(app.state::<SessionStore>(), id, texte.into(), None)
            .await
            .unwrap();
    }

    #[test]
    fn la_boite_dit_ce_qu_un_shell_peut_faire_et_refuse_par_defaut() {
        use tauri_plugin_dialog::MessageDialogResult as R;
        for anglais in [false, true] {
            let b = boite(anglais);
            let texte = b.texte();
            assert!(
                texte.contains(if anglais {
                    "with your rights"
                } else {
                    "avec vos droits"
                }),
                "{texte}"
            );
            assert!(
                texte.contains(if anglais {
                    "until Avash is closed"
                } else {
                    "jusqu'à la fermeture d'Avash"
                }),
                "{texte}"
            );
            assert_eq!(
                rdp_standard::lire_question(&b, &R::Custom(b.oui.clone())),
                None
            );
            for refus in [
                R::Custom(b.defaut.clone()),
                R::Custom(b.fermeture.clone()),
                R::Ok,
                R::Cancel,
            ] {
                assert!(
                    rdp_standard::lire_question(&b, &refus).is_some(),
                    "{refus:?}"
                );
            }
        }
    }

    /// Sans boîte native (application de test : refus), l'accord n'est pas
    /// donné et aucun shell ne s'ouvre, quoi que la page demande.
    #[tokio::test]
    async fn sans_accord_dans_la_boite_native_aucun_shell_ne_s_ouvre() {
        let _maison = with_ssh_config("");
        let app = app_de_test();
        let demander = || local_accord(app.handle().clone(), None);
        assert_eq!(demander().await, Ok(false));
        assert!(!app.state::<AccordLocal>().accorde());
        for shell in [None, Some("sh"), Some("/bin/sh")] {
            let e = ouvrir_sans_accord(&app, 1, shell).await.unwrap_err();
            assert_eq!(e, REFUS);
        }
        assert!(!ouverte(&app, 1));
        assert!(en_cours_vide(&app));
        // Un refus à l'instant : la question ne se repose pas aussitôt.
        assert!(demander().await.is_err());
        // Donné, il vaut pour la suite sans autre question.
        app.state::<AccordLocal>().accorder();
        assert_eq!(demander().await, Ok(true));
    }

    #[test]
    fn la_variable_de_la_suite_bout_en_bout_ne_vaut_que_posee_a_1() {
        use std::ffi::OsStr;
        assert_eq!(accord_e2e(None), Ok(false));
        assert_eq!(accord_e2e(Some(OsStr::new("1"))), Ok(true));
        for autre in ["", "0", "true", "oui", " 1"] {
            assert_eq!(
                accord_e2e(Some(OsStr::new(autre))),
                Err(ACCORD_E2E_INVALIDE.to_owned()),
                "{autre:?}"
            );
        }
    }

    #[tokio::test]
    async fn la_liste_propose_un_shell_par_defaut_et_un_seul() {
        let _maison = with_ssh_config("");
        let shells = local_shells().await.unwrap();
        if shells.is_empty() {
            return;
        }
        assert!(shells[0].defaut);
        assert_eq!(shells.iter().filter(|s| s.defaut).count(), 1);
        let mut ids: Vec<&str> = shells.iter().map(|s| s.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), shells.len(), "identifiants en double");
    }

    #[tokio::test]
    async fn ouvrir_un_terminal_local_enregistre_une_session_sans_sftp_ni_commande() {
        let _maison = with_ssh_config("");
        let Some(shell) = shell().await else { return };
        let app = app_de_test();
        let label = ouvrir(&app, 1, &shell).await.unwrap();
        let nom = label
            .strip_suffix(" (local)")
            .expect("libellé sans « (local) »");
        assert!(shell.ends_with(nom), "{label} pour {shell}");
        let ouvertes = open_sessions(app.state::<SessionStore>());
        assert_eq!(ouvertes.iter().map(|o| o.id).collect::<Vec<_>>(), [1]);
        let e = sftp_of(&app.state::<SessionStore>(), 1)
            .await
            .err()
            .unwrap();
        assert_eq!(e, "Pas de SFTP dans un terminal local.");
        let executer = app.state::<SessionStore>().inner.lock().unwrap()[&1]
            .executer
            .clone();
        let e = executer("x".into(), None).await.unwrap_err();
        assert!(e.contains("commande à distance"), "{e}");
        assert!(en_cours_vide(&app));
        pty_close(app.handle().clone(), app.state::<SessionStore>(), 1)
            .await
            .unwrap();
    }

    /// Les frappes atteignent le shell, ce qu'il répond revient par le relais
    /// commun, et la taille demandée par l'onglet est celle qu'il voit.
    #[tokio::test]
    async fn les_frappes_la_sortie_et_la_taille_passent_par_les_commandes_communes() {
        let _maison = with_ssh_config("");
        let Some(shell) = shell().await else { return };
        let app = app_de_test();
        let sorties = ecouter(&app, "pty-output");
        ouvrir(&app, 1, &shell).await.unwrap();
        // En majuscules à l'arrivée : la marque ne peut pas venir de l'écho de
        // la frappe.
        taper(&app, 1, "echo marque-avash | tr a-z A-Z\r").await;
        let texte = attendre_sortie(&sorties, "MARQUE-AVASH").await;
        assert!(texte.contains("MARQUE-AVASH"), "{texte:?}");
        taper(&app, 1, "stty size\r").await;
        let texte = attendre_sortie(&sorties, "30 100").await;
        assert!(texte.contains("30 100"), "taille de départ : {texte:?}");
        pty_resize(
            app.handle().clone(),
            app.state::<SessionStore>(),
            1,
            132,
            43,
        )
        .await
        .unwrap();
        let mut texte = String::new();
        for _ in 0..40 {
            taper(&app, 1, "stty size\r").await;
            texte = attendre_sortie(&sorties, "43 132").await;
            if texte.contains("43 132") {
                break;
            }
        }
        assert!(texte.contains("43 132"), "nouvelle taille : {texte:?}");
        pty_close(app.handle().clone(), app.state::<SessionStore>(), 1)
            .await
            .unwrap();
    }

    /// Sans identifiant, c'est le premier shell de la liste qui s'ouvre.
    #[tokio::test]
    async fn sans_identifiant_le_shell_par_defaut_s_ouvre() {
        let _maison = with_ssh_config("");
        let Some(premier) = local_shells().await.unwrap().into_iter().next() else {
            return;
        };
        let app = app_de_test();
        let label = ouvrir_sur(&app, 1, None).await.unwrap();
        assert_eq!(label, format!("{} (local)", premier.nom));
        pty_close(app.handle().clone(), app.state::<SessionStore>(), 1)
            .await
            .unwrap();
    }

    /// Le journal des sessions ne reçoit rien d'un terminal local, et l'onglet
    /// n'en apprend aucun état.
    #[tokio::test]
    async fn un_terminal_local_n_entre_pas_dans_le_journal_des_sessions() {
        let _maison = with_ssh_config("");
        let Some(shell) = shell().await else { return };
        let app = app_de_test();
        let etats = ecouter(&app, "journal-etat");
        ouvrir(&app, 1, &shell).await.unwrap();
        let journal = app.state::<SessionStore>().inner.lock().unwrap()[&1]
            .journal
            .clone();
        assert!(journal.lock().unwrap().is_none());
        assert_eq!(*etats.lock().unwrap(), Vec::<serde_json::Value>::new());
        pty_close(app.handle().clone(), app.state::<SessionStore>(), 1)
            .await
            .unwrap();
    }

    /// `exit` dans le shell ferme l'onglet, sans raison de coupure : c'est une
    /// fin normale.
    #[tokio::test]
    async fn quitter_le_shell_ferme_l_onglet_sans_coupure() {
        let _maison = with_ssh_config("");
        let Some(shell) = shell().await else { return };
        let app = app_de_test();
        let fermes = ecouter(&app, "pty-closed");
        ouvrir(&app, 1, &shell).await.unwrap();
        taper(&app, 1, "exit\r").await;
        for _ in 0..200 {
            if !ouverte(&app, 1) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(!ouverte(&app, 1), "l'onglet reste ouvert après exit");
        assert_eq!(*fermes.lock().unwrap(), [serde_json::json!({ "id": 1 })]);
    }

    #[tokio::test]
    async fn un_shell_hors_liste_est_refuse_et_ne_laisse_rien_dans_le_magasin() {
        let _maison = with_ssh_config("");
        let app = app_de_test();
        let e = ouvrir(&app, 1, "/bin/programme-que-la-page-invente")
            .await
            .unwrap_err();
        assert!(e.contains("n'est pas proposé"), "{e}");
        assert!(en_cours_vide(&app));
        assert!(open_sessions(app.state::<SessionStore>()).is_empty());
    }

    /// Onglet fermé pendant l'ouverture : la session n'est pas enregistrée et
    /// le shell lancé ne reste pas derrière.
    #[tokio::test]
    async fn fermer_l_onglet_pendant_l_ouverture_n_enregistre_rien() {
        let _maison = with_ssh_config("");
        let Some(shell) = shell().await else { return };
        let app = app_de_test();
        app.state::<SessionStore>()
            .en_cours
            .lock()
            .unwrap()
            .insert(3);
        pty_close(app.handle().clone(), app.state::<SessionStore>(), 3)
            .await
            .unwrap();
        let e = ouvrir(&app, 3, &shell).await.unwrap_err();
        assert_eq!(e, CONNEXION_ANNULEE);
        assert!(app.state::<SessionStore>().inner.lock().unwrap().is_empty());
        assert!(en_cours_vide(&app));
    }
}
