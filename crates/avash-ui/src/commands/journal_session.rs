//! Commandes du journal de session : arrêt avant
//! une mise à jour, réglages, clés et vérification.
//!
//! Aucune ne rend au front une clé ni le contenu d'un journal : les clés
//! restent dans le fil du journal (`journal_session::JournalSessions`), et
//! l'export sort chiffré par la phrase de passe, droit dans le fichier choisi
//! par la boîte native. Les phrases de passe arrivent du front en clair (le
//! seul chemin qui existe), et sont aussitôt tenues en `Zeroizing`.
//!
//! Les chemins d'export et d'import viennent de boîtes ouvertes ici, côté
//! natif, et non d'un chemin passé par la page (le front n'a pas
//! `dialog:allow-save`) : un script
//! de la webview ne peut ni écrire où il veut, ni lire un fichier qu'on n'a
//! pas désigné.

use super::SessionStore;
use crate::journal_session::{JournalOnglet, JournalSessions, PhraseDemandee};
use avash::journal::cles::Provenance;
use avash::journal::index::{self, ID_INDEX};
use avash::journal::{self, purge, reglages, Etat};
use avash::Verrou as _;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager as _, Runtime};
use zeroize::Zeroizing;

/// Clôt tous les journaux de session ouverts (`end` « shutdown ») puis
/// l'index, et ne rend la main qu'une fois fait.
///
/// Sous Windows, `update.install()` lance l'installeur puis quitte par
/// `std::process::exit`, sans `RunEvent::Exit` ; `relaunch()` ailleurs fait
/// de même. Les sessions ouvertes se reliraient « tronquées » et l'index
/// resterait sans clôture. Le front
/// l'appelle donc après avoir fermé ses onglets et avant d'installer ou de
/// redémarrer. Sans danger à rejouer : `RunEvent::Exit` le refait à vide. Si
/// l'installation échoue ensuite, Avash continue, ses sessions suivantes
/// s'écrivent hors index (l'onglet le dit) jusqu'au prochain lancement.
#[tauri::command]
pub async fn journal_arreter<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    super::bloquant(move || {
        app.state::<crate::journal_session::JournalSessions>()
            .arreter();
        Ok(())
    })
    .await
}

/// Ce que la section « Journal des sessions » des Paramètres affiche.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ReglagesJournal {
    pub retention_jours: u32,
    /// L'enregistrement des sessions, pour toutes les connexions.
    pub enregistrer: bool,
    /// Les alias dont les sessions ne sont jamais enregistrées.
    pub hotes_non_enregistres: Vec<String>,
    pub espace_octets: u64,
    /// `trousseau`, `phrase` ou `ephemere`.
    pub provenance: &'static str,
    pub sessions: u64,
    /// La phrase de passe à demander : `creer`, `ouvrir`, `fusionner`, ou
    /// rien.
    pub phrase: Option<PhraseDemandee>,
    /// Une autre instance tient le journal : clés en lecture seule.
    pub seconde_instance: bool,
    /// L'alerte des onglets qui s'ouvrent (index indisponible, par exemple),
    /// `None` si l'enregistrement va bien.
    pub alerte: Option<String>,
}

/// Le nom de la provenance, tel que le front le reçoit.
fn nom_provenance(p: Provenance) -> &'static str {
    match p {
        Provenance::Trousseau => "trousseau",
        Provenance::PhraseDePasse => "phrase",
        Provenance::Ephemere => "ephemere",
    }
}

fn racine(journal: &JournalSessions) -> Result<PathBuf, String> {
    journal
        .racine()
        .map(Path::to_owned)
        .ok_or_else(|| crate::journal_session::JOURNAL_INDISPONIBLE.to_owned())
}

/// Les réglages du journal, l'espace qu'il occupe et d'où vient sa clé.
pub(crate) async fn reglages_de(journal: &JournalSessions) -> Result<ReglagesJournal, String> {
    let dir = racine(journal)?;
    let attente = journal.etat_des_cles();
    let cles = attente.await?;
    let (r, espace_octets, sessions) = super::bloquant(move || {
        Ok((
            reglages::lire(&dir),
            purge::espace_occupe(&dir),
            index::nombre_de_sessions(&dir),
        ))
    })
    .await?;
    Ok(ReglagesJournal {
        retention_jours: r.retention_jours,
        enregistrer: r.enregistrer,
        hotes_non_enregistres: r.hotes_non_enregistres.into_iter().collect(),
        espace_octets,
        provenance: nom_provenance(cles.provenance),
        sessions,
        phrase: cles.phrase,
        seconde_instance: cles.seconde_instance,
        alerte: cles.alerte,
    })
}

#[tauri::command]
pub async fn journal_reglages<R: Runtime>(app: AppHandle<R>) -> Result<ReglagesJournal, String> {
    reglages_de(&app.state::<JournalSessions>()).await
}

/// Change la durée de conservation et rend celle retenue, ramenée dans ses
/// bornes (30 jours à 10 ans) : la page n'a pas à écrire n'importe quoi dans
/// un réglage de sécurité. La purge suivante (au lancement, puis chaque jour)
/// l'applique.
pub(crate) async fn retention_de(journal: &JournalSessions, jours: u32) -> Result<u32, String> {
    let dir = racine(journal)?;
    let jours = jours.clamp(reglages::RETENTION_MIN, reglages::RETENTION_MAX);
    let verrou = journal.verrou_reglages();
    super::bloquant(move || {
        // Relire d'abord, sous le verrou : un réglage ajouté plus tard dans
        // `journal.yaml` ne doit pas revenir à sa valeur par défaut parce
        // qu'on change la durée, ni une écriture simultanée se perdre.
        let _seul = verrou.verrou();
        let mut r = reglages::lire(&dir);
        r.retention_jours = jours;
        reglages::ecrire(&dir, &r).map_err(|e| format!("{e:#}"))?;
        Ok(reglages::lire(&dir).retention_jours)
    })
    .await
}

#[tauri::command]
pub async fn journal_retention<R: Runtime>(app: AppHandle<R>, jours: u32) -> Result<u32, String> {
    retention_de(&app.state::<JournalSessions>(), jours).await
}

/// Ce que l'interrupteur vise : toutes les sessions, ou celles d'un alias.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Portee {
    Toutes,
    Hote(String),
}

/// L'enregistrement, pour cette portée, tel que les réglages le disent.
fn enregistre_pour(r: &reglages::Reglages, portee: &Portee) -> bool {
    match portee {
        Portee::Toutes => r.enregistrer,
        Portee::Hote(a) => !r.hotes_non_enregistres.contains(a),
    }
}

/// Coupe ou reprend l'enregistrement pour `portee`, et rend l'état retenu.
///
/// Couper s'écrit aussitôt. Reprendre passe d'abord par `consentir` (la boîte
/// native, voir `reprise_journal`) : refusé, rien ne change. Le changement
/// vaut pour les sessions qui s'ouvrent ensuite ; une session ouverte garde
/// l'état de son ouverture.
pub(crate) async fn enregistrement_de<F, Fut>(
    journal: &JournalSessions,
    portee: Portee,
    actif: bool,
    consentir: F,
) -> Result<bool, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let dir = racine(journal)?;
    if let Portee::Hote(a) = &portee {
        if !reglages::alias_valide(a) {
            return Err("alias impossible à retenir pour le journal".to_owned());
        }
    }
    let lu = dir.clone();
    let p = portee.clone();
    let avant = super::bloquant(move || Ok(enregistre_pour(&reglages::lire(&lu), &p))).await?;
    if avant == actif {
        return Ok(actif);
    }
    if actif && !consentir().await {
        return Ok(false);
    }
    let verrou = journal.verrou_reglages();
    super::bloquant(move || {
        // Relire sous le verrou : la durée de conservation et les autres
        // exceptions restent telles quelles.
        let _seul = verrou.verrou();
        let mut r = reglages::lire(&dir);
        match &portee {
            Portee::Toutes => r.enregistrer = actif,
            Portee::Hote(a) if actif => {
                r.hotes_non_enregistres.remove(a);
            }
            Portee::Hote(a) => {
                if r.hotes_non_enregistres.len() >= reglages::HOTES_MAX {
                    return Err("trop d'hôtes non enregistrés".to_owned());
                }
                r.hotes_non_enregistres.insert(a.clone());
            }
        }
        reglages::ecrire(&dir, &r).map_err(|e| format!("{e:#}"))?;
        Ok(enregistre_pour(&reglages::lire(&dir), &portee))
    })
    .await
}

/// Coupe ou reprend l'enregistrement de toutes les sessions ; reprendre se
/// confirme dans une boîte native.
#[tauri::command]
pub async fn journal_enregistrement<R: Runtime>(
    app: AppHandle<R>,
    actif: bool,
    anglais: Option<bool>,
) -> Result<bool, String> {
    let anglais = anglais == Some(true);
    let boite = app.clone();
    enregistrement_de(
        &app.state::<JournalSessions>(),
        Portee::Toutes,
        actif,
        || async move { crate::reprise_journal::consentir(&boite, None, anglais).await },
    )
    .await
}

/// Coupe ou reprend l'enregistrement des sessions d'un hôte ; reprendre se
/// confirme dans une boîte native.
#[tauri::command]
pub async fn journal_enregistrement_hote<R: Runtime>(
    app: AppHandle<R>,
    alias: String,
    actif: bool,
    anglais: Option<bool>,
) -> Result<bool, String> {
    let anglais = anglais == Some(true);
    let boite = app.clone();
    let nom = alias.clone();
    enregistrement_de(
        &app.state::<JournalSessions>(),
        Portee::Hote(alias),
        actif,
        || async move { crate::reprise_journal::consentir(&boite, Some(&nom), anglais).await },
    )
    .await
}

/// Un hôte renommé garde son exception : le nouvel alias la reçoit, l'ancien
/// la garde aussi. Une exception ne disparaît que par la boîte native de
/// reprise : supprimer, renommer puis recréer un hôte ne rallume pas son
/// enregistrement. N'échoue jamais (au pire, l'avertissement au journal de
/// l'application).
pub(crate) async fn suivre_renommage(journal: &JournalSessions, ancien: &str, nouveau: &str) {
    if ancien == nouveau || !reglages::alias_valide(nouveau) {
        return;
    }
    let Ok(dir) = racine(journal) else {
        return;
    };
    let verrou = journal.verrou_reglages();
    let (ancien, nouveau) = (ancien.to_owned(), nouveau.to_owned());
    let fait = super::bloquant(move || {
        let _seul = verrou.verrou();
        let mut r = reglages::lire(&dir);
        if r.hotes_non_enregistres.contains(&ancien) && r.hotes_non_enregistres.insert(nouveau) {
            reglages::ecrire(&dir, &r).map_err(|e| format!("{e:#}"))?;
        }
        Ok(())
    })
    .await;
    if let Err(e) = fait {
        tracing::warn!(
            "journal : exception d'enregistrement non reportée sur l'hôte renommé : {e}"
        );
    }
}

/// Le fichier choisi dans la boîte native d'enregistrement (`sauver`) ou
/// d'ouverture ; `None` si l'utilisateur renonce.
async fn choisir<R: Runtime>(app: &AppHandle<R>, sauver: bool) -> Result<Option<PathBuf>, String> {
    use tauri_plugin_dialog::DialogExt as _;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let boite = app
        .dialog()
        .file()
        .add_filter("Clé du journal Avash", &["avk"]);
    if sauver {
        boite
            .set_file_name("avash-cle-journal.avk")
            .save_file(move |c| {
                let _ = tx.send(c);
            });
    } else {
        boite.pick_file(move |c| {
            let _ = tx.send(c);
        });
    }
    let choisi = rx
        .await
        .map_err(|_| "La boîte de sélection de fichier s'est fermée sans répondre.".to_owned())?;
    Ok(choisi.and_then(|f| f.into_path().ok()))
}

/// Exporte le jeu de clés, chiffré par `phrase`, dans `chemin` (0600, écrit
/// d'un seul tenant), et rend le chemin écrit.
pub(crate) async fn exporter_vers(
    journal: &JournalSessions,
    chemin: PathBuf,
    phrase: Zeroizing<String>,
) -> Result<String, String> {
    if !chemin.is_absolute() {
        return Err(CHEMIN_NON_ABSOLU.to_owned());
    }
    let attente = journal.exporter_cles(phrase);
    let donnees = attente.await?;
    super::bloquant(move || {
        avash::ecrire_atomiquement(&chemin, &donnees).map_err(|e| format!("{e:#}"))?;
        Ok(chemin.display().to_string())
    })
    .await
}

/// « Exporter la clé du journal » : la boîte d'enregistrement, puis l'export
/// chiffré. `None` si l'utilisateur renonce. La longueur de la phrase est
/// jugée avant la boîte, pour ne pas faire choisir un fichier pour rien.
#[tauri::command]
pub async fn journal_cle_exporter<R: Runtime>(
    app: AppHandle<R>,
    phrase: String,
) -> Result<Option<String>, String> {
    let phrase = Zeroizing::new(phrase);
    crate::journal_session::verifier_longueur(&phrase)?;
    let Some(chemin) = choisir(&app, true).await? else {
        return Ok(None);
    };
    exporter_vers(&app.state::<JournalSessions>(), chemin, phrase)
        .await
        .map(Some)
}

/// Un export de clés pèse quelques centaines d'octets par clé : au-delà, ce
/// n'en est pas un, et on ne le charge pas en entier.
const EXPORT_MAX: u64 = 1 << 20;

fn lire_export(chemin: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let f = std::fs::File::open(chemin)
        .map_err(|e| format!("ouverture de {} : {e}", chemin.display()))?;
    let mut donnees = Vec::new();
    f.take(EXPORT_MAX + 1)
        .read_to_end(&mut donnees)
        .map_err(|e| format!("lecture de {} : {e}", chemin.display()))?;
    if donnees.len() as u64 > EXPORT_MAX {
        return Err(format!(
            "{} est trop gros pour un export de clés",
            chemin.display()
        ));
    }
    Ok(donnees)
}

/// Importe les clés de l'export `chemin` ; rend combien sont nouvelles.
pub(crate) async fn importer_depuis(
    journal: &JournalSessions,
    chemin: PathBuf,
    phrase: Zeroizing<String>,
) -> Result<usize, String> {
    let donnees = super::bloquant(move || lire_export(&chemin)).await?;
    let attente = journal.importer_cles(donnees, phrase);
    attente.await
}

/// « Importer une clé » : la phrase de l'export, puis la boîte d'ouverture.
/// `None` si l'utilisateur renonce ; sinon le nombre de clés ajoutées (zéro
/// si l'export ne contient que des clés déjà connues).
#[tauri::command]
pub async fn journal_cle_importer<R: Runtime>(
    app: AppHandle<R>,
    phrase: String,
) -> Result<Option<usize>, String> {
    let phrase = Zeroizing::new(phrase);
    let Some(chemin) = choisir(&app, false).await? else {
        return Ok(None);
    };
    importer_depuis(&app.state::<JournalSessions>(), chemin, phrase)
        .await
        .map(Some)
}

/// « Renouveler la clé » (après une fuite) : une courante neuve pour les
/// sessions suivantes, les anciennes gardées pour relire.
#[tauri::command]
pub async fn journal_cle_renouveler<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    let attente = app.state::<JournalSessions>().renouveler_cle();
    attente.await
}

/// Sans trousseau : pose la phrase de passe (crée ou ouvre `keys.avk`). Les
/// sessions suivantes sont enregistrées durablement ; celles déjà ouvertes
/// finissent sous la clé éphémère.
#[tauri::command]
pub async fn journal_phrase_definir<R: Runtime>(
    app: AppHandle<R>,
    phrase: String,
) -> Result<(), String> {
    let attente = app
        .state::<JournalSessions>()
        .definir_phrase(Zeroizing::new(phrase));
    attente.await.map(|_| ())
}

/// Le trousseau est revenu et un `keys.avk` né pendant sa panne attend :
/// fusionne ses clés dans le jeu du trousseau ; rend combien sont nouvelles.
#[tauri::command]
pub async fn journal_fusionner<R: Runtime>(
    app: AppHandle<R>,
    phrase: String,
) -> Result<usize, String> {
    let attente = app
        .state::<JournalSessions>()
        .fusionner(Zeroizing::new(phrase));
    attente.await
}

/// Une session telle que la vérification la juge, pour les Paramètres.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SessionVerifiee {
    /// Identifiant de session ; [`ID_INDEX`] pour un fichier d'index.
    pub id: String,
    /// Le nom du fichier, sans son chemin.
    pub fichier: String,
    /// L'ouverture, en UTC ISO 8601.
    pub ouverture: String,
    /// `intacte`, `tronquee` ou `alteree`.
    pub etat: &'static str,
    /// Pour une session altérée, la raison ramenée à un motif que l'interface
    /// traduit (voir [`motif`]).
    pub motif: Option<&'static str>,
    /// La raison brute, en anglais, pour le détail.
    pub raison: Option<String>,
    pub octets: u64,
}

/// La raison d'une altération (en anglais, écrite par le cœur) ramenée à un
/// motif que l'interface explique en clair, en français comme en anglais.
/// Un fichier renommé à la main, par exemple, apparaît « altéré » : sans
/// explication, on croirait le journal forcé.
#[must_use]
pub fn motif(id: &str, raison: &str) -> &'static str {
    if id == ID_INDEX {
        "index"
    } else {
        avash::journal::index::motif_d_alteration(raison)
    }
}

/// Relit tout le journal et juge chaque session (hors du fil du journal et
/// des fils asynchrones : la vérification déchiffre chaque fichier).
pub(crate) async fn verifier_tout(
    journal: &JournalSessions,
) -> Result<Vec<SessionVerifiee>, String> {
    let dir = racine(journal)?;
    let attente = journal.cles_pour_verifier();
    let (jeu, provenance) = attente.await?;
    super::bloquant(move || {
        let etats = index::verifier(&dir, &jeu, provenance).map_err(|e| format!("{e:#}"))?;
        Ok(etats
            .into_iter()
            .map(|s| {
                let (etat, motif, raison) = match s.etat {
                    Etat::Intacte => ("intacte", None, None),
                    Etat::Tronquee => ("tronquee", None, None),
                    Etat::Alteree(r) => ("alteree", Some(motif(&s.id, &r)), Some(r)),
                };
                SessionVerifiee {
                    fichier: s
                        .fichier
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                    id: s.id,
                    ouverture: journal::ts_iso(s.ouverture),
                    etat,
                    motif,
                    raison,
                    octets: s.octets,
                }
            })
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn journal_verifier<R: Runtime>(
    app: AppHandle<R>,
) -> Result<Vec<SessionVerifiee>, String> {
    verifier_tout(&app.state::<JournalSessions>()).await
}

/// Le journal de l'onglet `id`, ou l'erreur que rendent aussi `pty_write` et
/// `pty_resize` pour un onglet fermé entre-temps.
fn journal_de(state: &SessionStore, id: u64) -> Result<JournalOnglet, String> {
    state
        .inner
        .verrou()
        .get(&id)
        .map(|h| h.journal.clone())
        .ok_or_else(|| format!("Session {id} inconnue"))
}

/// Une commande que le front a lue à l'écran (OSC 133 ou position du
/// curseur), avec le répertoire courant annoncé par OSC 7 s'il est connu.
/// Annotation du journal de session : aucune E/S ici, la file d'attente de
/// l'onglet seulement.
#[tauri::command]
pub async fn journal_session_cmd(
    state: tauri::State<'_, SessionStore>,
    id: u64,
    ligne: String,
    cwd: Option<String>,
) -> Result<(), String> {
    let journal = journal_de(&state, id)?;
    crate::journal_session::noter_commande(&journal, &ligne, cwd.as_deref());
    Ok(())
}

/// Ce que dit un repère dont le titre est vide une fois rogné.
pub const REPERE_VIDE: &str = "le titre du repère est vide";

/// Ce que dit un repère jeté parce que la file de l'onglet est pleine (le
/// disque ne la vide plus) : l'onglet enregistre encore, autre chose que
/// « non enregistré ».
pub const REPERE_FILE_PLEINE: &str = "file du journal pleine (écriture en panne) : repère non noté";

/// Note le repère `titre` dans le journal de l'onglet.
///
/// # Errors
/// [`REPERE_VIDE`], ou l'onglet n'enregistre pas (plus).
pub(crate) fn repere_dans(journal: &JournalOnglet, titre: &str) -> Result<(), String> {
    use crate::journal_session::Repere;
    match crate::journal_session::noter_repere(journal, titre) {
        Repere::Note => Ok(()),
        Repere::Vide => Err(REPERE_VIDE.to_owned()),
        Repere::SansJournal => Err(crate::journal_session::ONGLET_NON_ENREGISTRE.to_owned()),
        Repere::FilePleine => Err(REPERE_FILE_PLEINE.to_owned()),
    }
}

/// Ctrl+Maj+M : un repère dans le journal de l'onglet `id_onglet`, le titre
/// des étapes qui suivent dans les documents. File
/// d'attente seulement, aucune E/S.
#[tauri::command]
pub async fn journal_repere(
    state: tauri::State<'_, SessionStore>,
    id_onglet: u64,
    titre: String,
) -> Result<(), String> {
    let journal =
        journal_de(&state, id_onglet).map_err(|_| format!("{ONGLET_INCONNU} ({id_onglet})"))?;
    repere_dans(&journal, &titre)
}

/// Le code de retour de la dernière commande de l'onglet `id` (OSC 133 `D`).
#[tauri::command]
pub async fn journal_session_exit(
    state: tauri::State<'_, SessionStore>,
    id: u64,
    code: i32,
) -> Result<(), String> {
    let journal = journal_de(&state, id)?;
    crate::journal_session::noter_code(&journal, code);
    Ok(())
}

// Les refus de l'export, chacun un texte fixe que le front reconnaît à son
// début et traduit. Le détail variable (un chemin) vient après.

/// Ce que dit un export avec les frappes demandé sans phrase de passe.
pub const PHRASE_EXIGEE: &str =
    "phrase de passe exigée : les frappes ne sortent que dans une archive chiffrée";

/// L'onglet n'existe plus (fermé entre le clic et l'export).
pub const ONGLET_INCONNU: &str = "onglet inconnu ou déjà fermé";

/// Le chemin complété de son extension désigne un fichier existant, que la
/// boîte n'a pas fait confirmer.
pub const FICHIER_EXISTANT: &str = "ce fichier existe déjà";

/// Un chemin d'export relatif (la boîte native n'en rend jamais).
pub const CHEMIN_NON_ABSOLU: &str = "Le chemin de l'export doit être absolu.";

/// La clé de la session n'est plus dans le jeu : en pratique, une session
/// ouverte sous la clé éphémère avant que la phrase de passe ne soit posée à
/// chaud (voir `cles_pour_exporter`).
pub const CLE_DE_SESSION_ABSENTE: &str = "la clé de cette session n'est plus disponible";

/// Le nom du `.cast` dans l'archive. Neutre : les noms d'une archive zip ne
/// sont pas chiffrés, ils se lisent sans la phrase.
pub const NOM_DANS_L_ARCHIVE: &str = "session.cast";

/// La phrase retenue pour un export : obligatoire avec les frappes (elles
/// peuvent porter des mots de passe, qui ne sortent que chiffrés), et de 16
/// caractères au moins (une archive zip dérive sa clé par 1 000 tours de
/// PBKDF2, contre Argon2id pour les clés du journal) ; sans les frappes,
/// ignorée (et effacée).
///
/// # Errors
/// Frappes demandées sans phrase, ou phrase trop courte.
pub(crate) fn phrase_d_export(
    avec_frappes: bool,
    phrase: Option<String>,
) -> Result<Option<Zeroizing<String>>, String> {
    let phrase = phrase.map(Zeroizing::new);
    if !avec_frappes {
        return Ok(None);
    }
    let phrase = phrase.ok_or(PHRASE_EXIGEE)?;
    avash::journal::export_asciicast::verifier_phrase_archive(&phrase)
        .map_err(|e| format!("{e:#}"))?;
    Ok(Some(phrase))
}

/// Le journal et le libellé de l'onglet `id` (le libellé nomme le fichier
/// proposé par la boîte d'enregistrement).
fn journal_et_libelle(state: &SessionStore, id: u64) -> Result<(JournalOnglet, String), String> {
    state
        .inner
        .verrou()
        .get(&id)
        .map(|h| (h.journal.clone(), h.label.clone()))
        .ok_or_else(|| format!("{ONGLET_INCONNU} ({id})"))
}

/// Le fichier choisi pour un export asciicast, `.cast` en clair ou `.zip`
/// chiffré ; `None` si l'utilisateur renonce.
async fn choisir_export<R: Runtime>(
    app: &AppHandle<R>,
    libelle: &str,
    chiffre: bool,
) -> Result<Option<PathBuf>, String> {
    use tauri_plugin_dialog::DialogExt as _;
    let nom = avash::enregistrement::nom_de_fichier(
        libelle,
        &avash::enregistrement::horodatage(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        ),
    );
    let (tx, rx) = tokio::sync::oneshot::channel();
    let boite = app.dialog().file();
    let boite = if chiffre {
        boite
            .add_filter("Archive zip chiffrée (AES-256)", &["zip"])
            .set_file_name(
                nom.strip_suffix(".cast")
                    .map_or_else(|| nom.clone(), |base| format!("{base}.zip")),
            )
    } else {
        boite
            .add_filter("Enregistrement asciicast", &["cast"])
            .set_file_name(nom)
    };
    boite.save_file(move |c| {
        let _ = tx.send(c);
    });
    let choisi = rx
        .await
        .map_err(|_| "La boîte de sélection de fichier s'est fermée sans répondre.".to_owned())?;
    Ok(choisi.and_then(|f| f.into_path().ok()))
}

/// L'extension attendue posée sur le chemin choisi : la boîte de GTK ne
/// l'ajoute pas d'elle-même. Un chemin ainsi complété n'a pas été confirmé
/// par la boîte : s'il désigne un fichier existant, on refuse plutôt que de
/// l'écraser sans l'avoir demandé.
pub(crate) fn avec_extension(chemin: PathBuf, extension: &str) -> Result<PathBuf, String> {
    if chemin
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case(extension))
    {
        return Ok(chemin);
    }
    let mut complet = chemin.into_os_string();
    complet.push(".");
    complet.push(extension);
    let complet = PathBuf::from(complet);
    if std::fs::symlink_metadata(&complet).is_ok() {
        return Err(format!("{FICHIER_EXISTANT} : {}", complet.display()));
    }
    Ok(complet)
}

/// Exporte le journal de l'onglet dans `chemin` : vidage de sa file sur le
/// disque, relecture du fichier sous les clés du fil, conversion, écriture.
/// Avec une phrase, une archive chiffrée qui contient le `.cast` avec les
/// frappes ; sans elle, le `.cast` de la sortie seule, en clair comme
/// l'enregistrement manuel. Rend le chemin écrit.
pub(crate) async fn exporter_asciicast_vers<R: Runtime>(
    app: &AppHandle<R>,
    onglet: JournalOnglet,
    chemin: PathBuf,
    phrase: Option<Zeroizing<String>>,
) -> Result<String, String> {
    if !chemin.is_absolute() {
        return Err(CHEMIN_NON_ABSOLU.to_owned());
    }
    let h = app.clone();
    let source =
        super::bloquant(move || crate::journal_session::vider_pour_export(&h, &onglet)).await?;
    let attente = app.state::<JournalSessions>().cles_pour_exporter();
    let jeu = attente.await?;
    super::bloquant(move || {
        let relecture = journal::relire(&source, &jeu.cles).map_err(|e| {
            let e = format!("{e:#}");
            if e.contains("absente du trousseau") {
                format!("{CLE_DE_SESSION_ABSENTE} ({e})")
            } else {
                e
            }
        })?;
        drop(jeu);
        let cast = avash::journal::export_asciicast::vers_asciicast(&relecture, phrase.is_some())
            .map_err(|e| format!("{e:#}"))?;
        drop(relecture);
        match phrase {
            Some(p) => avash::journal::export_asciicast::ecrire_archive_chiffree(
                &chemin,
                &[(NOM_DANS_L_ARCHIVE, cast.as_bytes())],
                &p,
            ),
            None => avash::ecrire_atomiquement(&chemin, cast.as_bytes()),
        }
        .map_err(|e| format!("{e:#}"))?;
        Ok(chemin.display().to_string())
    })
    .await
}

/// « Générer une phrase forte » de l'export avec les frappes : 120 bits tirés
/// du générateur du système (`phrase_forte`). Rendue une fois au front, qui
/// la montre et la passe à l'export ; Avash ne la retient nulle part.
#[tauri::command]
pub async fn journal_phrase_generer() -> Result<String, String> {
    avash::journal::export_asciicast::phrase_forte()
        .map(|p| p.to_string())
        .map_err(|e| format!("{e:#}"))
}

/// « Exporter en asciicast » du menu du terminal : la boîte native
/// d'enregistrement (aucun chemin ne vient de la page), puis
/// l'export du journal de l'onglet. `avec_frappes` : les frappes y sont, mots
/// de passe compris, et ne sortent que dans une archive zip chiffrée par
/// `phrase` (obligatoire, 16 caractères au moins, jugée avant la boîte).
/// `None` si l'utilisateur renonce.
#[tauri::command]
pub async fn journal_exporter_asciicast<R: Runtime>(
    app: AppHandle<R>,
    state: tauri::State<'_, SessionStore>,
    id_onglet: u64,
    avec_frappes: bool,
    phrase: Option<String>,
) -> Result<Option<String>, String> {
    let phrase = phrase_d_export(avec_frappes, phrase)?;
    let (onglet, libelle) = journal_et_libelle(&state, id_onglet)?;
    if onglet.verrou().is_none() {
        return Err(crate::journal_session::ONGLET_NON_ENREGISTRE.to_owned());
    }
    let Some(chemin) = choisir_export(&app, &libelle, phrase.is_some()).await? else {
        return Ok(None);
    };
    let chemin = avec_extension(chemin, if phrase.is_some() { "zip" } else { "cast" })?;
    exporter_asciicast_vers(&app, onglet, chemin, phrase)
        .await
        .map(Some)
}
