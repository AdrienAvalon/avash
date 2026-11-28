//! Commandes du journal de session (conception 6.3 et 6.6) : arrêt avant
//! une mise à jour, réglages, clés et vérification.
//!
//! Aucune ne rend au front une clé ni le contenu d'un journal : les clés
//! restent dans le fil du journal (`journal_session::JournalSessions`), et
//! l'export sort chiffré par la phrase de passe, droit dans le fichier choisi
//! par la boîte native. Les phrases de passe arrivent du front en clair (le
//! seul chemin qui existe), et sont aussitôt tenues en `Zeroizing`.
//!
//! Les chemins d'export et d'import viennent de boîtes ouvertes ici, côté
//! natif, et non d'un chemin passé par la page (contrat K13 de l'audit du
//! 12 septembre 2026, qui a retiré `dialog:allow-save` au front) : un script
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
/// Relecture de la tâche 5 : sous Windows, `update.install()` lance
/// l'installeur puis quitte par `std::process::exit`, sans `RunEvent::Exit` ;
/// `relaunch()` ailleurs fait de même. Les sessions encore ouvertes s'y
/// relisaient « tronquées » et l'index restait sans clôture. Le front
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
    let (retention_jours, espace_octets, sessions) = super::bloquant(move || {
        Ok((
            reglages::lire(&dir).retention_jours,
            purge::espace_occupe(&dir),
            index::nombre_de_sessions(&dir),
        ))
    })
    .await?;
    Ok(ReglagesJournal {
        retention_jours,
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
    super::bloquant(move || {
        reglages::ecrire(
            &dir,
            &reglages::Reglages {
                retention_jours: jours,
            },
        )
        .map_err(|e| format!("{e:#}"))?;
        Ok(reglages::lire(&dir).retention_jours)
    })
    .await
}

#[tauri::command]
pub async fn journal_retention<R: Runtime>(app: AppHandle<R>, jours: u32) -> Result<u32, String> {
    retention_de(&app.state::<JournalSessions>(), jours).await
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
        .map_err(|_| "La boîte de choix du fichier s'est fermée sans répondre.".to_owned())?;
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
        return Err("Le chemin de l'export doit être absolu.".to_owned());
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
    } else if raison == "missing" {
        "manquante"
    } else if raison == "renamed" || raison.contains("ne porte pas l'identifiant") {
        "renommee"
    } else if raison.starts_with("not in index") {
        "hors_index"
    } else if raison.contains("absente du trousseau") {
        "cle_absente"
    } else if raison.contains("seal") {
        "sceau"
    } else if raison == "empty file" || raison == "incomplete header" {
        "entete"
    } else if raison == "unexpected file name" {
        "nom"
    } else {
        "illisible"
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
/// l'onglet seulement (conception 6.2).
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
