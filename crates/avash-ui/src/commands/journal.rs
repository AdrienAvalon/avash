//! Journal des commandes passées dans les sessions SSH : noter, relire,
//! purger, exporter (voir `avash::journal_commandes`).
//!
//! Le front relève la ligne de commande à l'écran et décide si le journal est
//! actif pour l'onglet ; le cœur ajoute ce que la page n'a pas à fournir
//! (l'heure, l'identité de la session, sa cible) et masque les secrets avant
//! d'écrire. Une console série n'est jamais journalisée : le journal est celui
//! des commandes passées en SSH.

use super::SessionStore;
use crate::journal_session::{repertoire_des_sessions, JournalSessions};
use avash::journal::doc::commandes::{fusionner, lire_periode_annulable};
use avash::journal::doc::lecture::LECTURE_ANNULEE;
use avash::journal_commandes as journal;
use avash::Verrou as _;

fn repertoire() -> Result<std::path::PathBuf, String> {
    journal::repertoire().ok_or_else(|| "répertoire de configuration introuvable".to_owned())
}

/// Ce que le journal retient d'une session : son identité, son libellé et où
/// elle est connectée.
fn identite(
    state: &tauri::State<'_, SessionStore>,
    id: u64,
) -> Result<(u64, String, String), String> {
    let store = state.inner.verrou();
    let h = store
        .get(&id)
        .ok_or_else(|| format!("Session {id} inconnue"))?;
    if h.securite.is_none() {
        return Err("Le journal des commandes ne vaut que pour une session SSH.".to_owned());
    }
    let (adresse, port, utilisateur) = &h.cible;
    Ok((
        h.epoch,
        h.label.clone(),
        format!("{utilisateur}@{adresse}:{port}"),
    ))
}

/// Note une commande passée dans l'onglet `id`. Rend `false` quand il n'y
/// avait rien à noter (ligne vide, ou qui commence par une espace).
#[tauri::command(async)]
pub fn journal_noter(
    state: tauri::State<'_, SessionStore>,
    id: u64,
    commande: String,
) -> Result<bool, String> {
    let (s, session, cible) = identite(&state, id)?;
    journal::noter_dans(
        &repertoire()?,
        journal::maintenant(),
        s,
        &session,
        &cible,
        &commande,
    )
    .map_err(|e| format!("{e:#}"))
}

/// Note le code de retour de la dernière commande de l'onglet `id`, quand le
/// shell distant le signale (OSC 133).
#[tauri::command(async)]
pub fn journal_noter_code(
    state: tauri::State<'_, SessionStore>,
    id: u64,
    code: i32,
) -> Result<(), String> {
    let (s, _, _) = identite(&state, id)?;
    journal::noter_code_dans(&repertoire()?, journal::maintenant(), s, code)
        .map_err(|e| format!("{e:#}"))
}

/// Les commandes des anciens fichiers par jour, de la plus récente à la plus
/// ancienne (déjà masquées à l'écriture).
pub(crate) fn anciennes() -> Vec<journal::Entree> {
    journal::repertoire().map_or_default(|d| journal::lire_dans(&d))
}

/// Ce que la fenêtre reçoit : les commandes, et si les journaux de session
/// ont pu être lus (sinon la page le dit, au lieu de montrer une fenêtre
/// silencieusement amputée).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FenetreCommandes {
    pub entrees: Vec<journal::Entree>,
    pub sessions_indisponibles: bool,
    /// Une demande plus récente a remplacé celle-ci : la page l'ignore.
    pub annulee: bool,
}

/// Une lecture longue que la page peut remplacer : la page numérote ses
/// demandes (un compteur propre à son chargement) et se désigne par un
/// identifiant tiré au chargement. Pour une même page, le plus grand numéro
/// vu gagne ; une autre page (rechargement) remplace la précédente. Une
/// lecture dépassée s'arrête à la session suivante au lieu de déchiffrer
/// pour rien (revue finale de la phase 2). Vague 3 : la page numérotait
/// depuis son horloge, et une horloge qui recule rendait toute demande
/// périmée ; l'identifiant de page s'en passe.
pub(crate) fn suivre_demande(
    suivi: &'static std::sync::Mutex<(u64, u64)>,
    page: Option<u64>,
    numero: Option<u64>,
) -> impl Fn() -> bool + Send + Sync + 'static {
    use avash::Verrou as _;
    let cle = page.zip(numero);
    if let Some((p, n)) = cle {
        let mut g = suivi.verrou();
        if g.0 == p {
            g.1 = g.1.max(n);
        } else {
            *g = (p, n);
        }
    }
    move || {
        cle.is_none_or(|(p, n)| {
            let g = suivi.verrou();
            g.0 == p && g.1 <= n
        })
    }
}

/// La dernière demande de la fenêtre du journal des commandes.
static DEMANDE_COMMANDES: std::sync::Mutex<(u64, u64)> = std::sync::Mutex::new((0, 0));

/// Les commandes de la fenêtre : les journaux de session des `jours` derniers
/// jours (déchiffrés hors des fils asynchrones, rendus masqués, sans les
/// commandes qui touchent un secret) et les anciens fichiers, fondus en une
/// liste de la plus récente à la plus ancienne (conception 6.11).
///
/// Un journal de session indisponible (pas de clé, seconde instance, lecture
/// en échec) ne vide pas la fenêtre : les anciens fichiers restent lisibles,
/// l'échec est journalisé et signalé à la page. Aucune clé ne traverse :
/// `cles_pour_documenter` reste dans le fil du journal.
pub(crate) async fn fusionnees(
    journal_sessions: &JournalSessions,
    jours: u32,
    page: Option<u64>,
    demande: Option<u64>,
) -> FenetreCommandes {
    let continuer = suivre_demande(&DEMANDE_COMMANDES, page, demande);
    let anciennes = super::bloquant(|| Ok(anciennes()))
        .await
        .unwrap_or_default();
    let a = std::time::SystemTime::now();
    let de = a
        .checked_sub(std::time::Duration::from_secs(
            u64::from(jours.clamp(1, journal::RETENTION_MAX_JOURS)) * 86_400,
        ))
        .unwrap_or(std::time::UNIX_EPOCH);
    let de_secs = de
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    // Les anciens fichiers sont purgés par jour entier : seuls ceux de la
    // période comptent, comme pour les sessions.
    let anciennes: Vec<_> = anciennes.into_iter().filter(|e| e.t >= de_secs).collect();
    let lecture = lire_sessions(journal_sessions, de, a, continuer).await;
    match lecture {
        Ok(l) => FenetreCommandes {
            entrees: fusionner(l.entrees, anciennes, &l.couvertures),
            sessions_indisponibles: false,
            annulee: false,
        },
        Err(e) if e.starts_with(LECTURE_ANNULEE) => FenetreCommandes {
            entrees: Vec::new(),
            sessions_indisponibles: false,
            annulee: true,
        },
        Err(e) => {
            tracing::warn!("journal des commandes : journaux de session illisibles : {e}");
            FenetreCommandes {
                entrees: fusionner(Vec::new(), anciennes, &[]),
                sessions_indisponibles: true,
                annulee: false,
            }
        }
    }
}

/// Les commandes des journaux de session qui recouvrent `[de, a]`.
async fn lire_sessions(
    journal_sessions: &JournalSessions,
    de: std::time::SystemTime,
    a: std::time::SystemTime,
    continuer: impl Fn() -> bool + Send + 'static,
) -> Result<avash::journal::doc::commandes::LecturePeriode, String> {
    let racine = journal_sessions
        .racine()
        .map(std::path::Path::to_owned)
        .ok_or_else(|| crate::journal_session::JOURNAL_INDISPONIBLE.to_owned())?;
    let (jeu, provenance) = journal_sessions.cles_pour_documenter().await?;
    // Une heure de marge à l'avance : une session ouverte juste maintenant.
    let a = a + std::time::Duration::from_secs(3_600);
    super::bloquant(move || {
        let dir = repertoire_des_sessions(&racine, provenance);
        lire_periode_annulable(&dir, &jeu, provenance, de, a, &continuer)
            .map_err(|e| format!("{e:#}"))
    })
    .await
}

/// Les commandes du journal, de la plus récente à la plus ancienne : celles
/// des journaux de session et des anciens fichiers des `jours` derniers jours.
#[tauri::command]
pub async fn journal_lister<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    jours: u32,
    page: Option<u64>,
    demande: Option<u64>,
) -> FenetreCommandes {
    use tauri::Manager as _;
    fusionnees(&app.state::<JournalSessions>(), jours, page, demande).await
}

/// Reste-t-il des anciens fichiers de journal ? L'interrupteur de l'ancien
/// journal ne se montre que tant qu'il y en a (ou qu'il est allumé).
#[must_use]
#[tauri::command(async)]
pub fn journal_anciens_fichiers() -> bool {
    journal::repertoire().is_some_and(|d| journal::existe_dans(&d))
}

/// Efface les jours plus vieux que `jours` ; rend le nombre de fichiers
/// effacés. Appelée au démarrage et quand la durée de conservation change.
#[tauri::command(async)]
pub fn journal_purger(jours: u32) -> Result<usize, String> {
    let Some(dir) = journal::repertoire() else {
        return Ok(0);
    };
    journal::purger_dans(&dir, jours, journal::maintenant()).map_err(|e| format!("{e:#}"))
}

/// Ouvre la boîte « Enregistrer sous » native, écrit le journal en texte à
/// l'endroit choisi et rend le chemin écrit ; `None` si l'utilisateur a
/// annulé. Comme pour le diagnostic (contrat K13), le chemin vient de la boîte
/// native, jamais de la page. `decalage_minutes` donne l'heure locale.
#[tauri::command]
pub async fn journal_exporter<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    decalage_minutes: i32,
    jours: u32,
) -> Result<Option<String>, String> {
    use tauri::Manager as _;
    use tauri_plugin_dialog::DialogExt as _;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_file_name("avash-journal-des-commandes.txt")
        .add_filter("Texte", &["txt"])
        .save_file(move |c| {
            let _ = tx.send(c);
        });
    let choisi = rx
        .await
        .map_err(|_| "La boîte d'enregistrement s'est fermée sans répondre.".to_owned())?;
    let Some(chemin) = choisi.and_then(|f| f.into_path().ok()) else {
        return Ok(None);
    };
    // Ce que la fenêtre montre, ni plus ni moins : déjà masqué.
    let entrees = fusionnees(&app.state::<JournalSessions>(), jours, None, None)
        .await
        .entrees;
    super::bloquant(move || ecrire_export(&chemin, &entrees, decalage_minutes))
        .await
        .map(Some)
}

/// Écrit l'export du journal à `chemin`, en 0600 et d'un seul tenant, et rend
/// le chemin écrit. Séparé de la boîte de dialogue pour être testé.
pub(crate) fn ecrire_export(
    chemin: &std::path::Path,
    entrees: &[journal::Entree],
    decalage_minutes: i32,
) -> Result<String, String> {
    if !chemin.is_absolute() {
        return Err("Le chemin de l'export doit être absolu.".to_owned());
    }
    avash::ecrire_atomiquement(
        chemin,
        journal::en_texte(entrees, decalage_minutes).as_bytes(),
    )
    .map_err(|e| e.to_string())?;
    Ok(chemin.display().to_string())
}

/// Ouvre le répertoire du journal dans le gestionnaire de fichiers, en le
/// créant (0700) s'il n'existe pas encore. `open::that` attend le lanceur du
/// système : hors du fil principal (C-SIL-7).
#[tauri::command]
pub async fn journal_ouvrir_dossier() -> Result<String, String> {
    super::bloquant(|| {
        let dir = repertoire()?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{e:#}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        open::that(&dir).map_err(|e| format!("Ouverture impossible : {e}"))?;
        Ok(dir.display().to_string())
    })
    .await
}

#[cfg(test)]
mod tests_demande {
    use super::*;

    #[test]
    fn la_plus_recente_demande_gagne_meme_arrivee_la_premiere() {
        // Vague 2 de la revue finale : la dernière arrivée gagnait ; deux
        // demandes croisées sur le fil laissaient gagner la plus ancienne.
        // Vague 3 : une autre page (rechargement) repart de zéro sans que ses
        // demandes passent pour périmées.
        static C: std::sync::Mutex<(u64, u64)> = std::sync::Mutex::new((0, 0));
        let recente = suivre_demande(&C, Some(7), Some(20));
        let ancienne = suivre_demande(&C, Some(7), Some(10));
        assert!(recente());
        assert!(!ancienne());
        let sans = suivre_demande(&C, None, None);
        assert!(sans());
        let rechargee = suivre_demande(&C, Some(9), Some(1));
        assert!(rechargee() && !recente());
        let suivante = suivre_demande(&C, Some(9), Some(2));
        assert!(suivante() && !rechargee());
    }
}
