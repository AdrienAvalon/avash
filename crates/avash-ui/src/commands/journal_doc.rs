//! Commandes de la fenêtre « Générer une doc » (conception 6.8 et 6.14 ;
//! phase 2, tâche 8) : les sessions d'une période, l'aperçu de relecture de
//! la doc client, et la génération d'un document.
//!
//! # Ce qui passe par la page
//!
//! Rien de déchiffré qui ne soit déjà masqué. [`journal_doc_sessions`] ne
//! rend que des résumés (hôte, utilisateur, alias, heures, état) ;
//! [`journal_doc_apercu`] rend les étapes retenues de la procédure ou de la
//! doc client **après** masquage (le même chemin que le document,
//! `avash::journal::doc::rendu::apercu`), et refuse l'audit, dont le contenu
//! est en clair. La génération ne rend que le chemin écrit. Les clés restent
//! dans le fil du journal (`cles_pour_documenter`), le déchiffrement et le
//! rendu tournent hors des fils asynchrones (`bloquant`).
//!
//! # Ce que la page ne décide pas
//!
//! - **Les chemins** : boîtes natives ouvertes ici (contrat K13). La
//!   procédure et la doc client vont dans un dossier neuf, sous le dossier
//!   choisi (par défaut `~/Documents/Avash`) ; l'audit, dans une archive zip
//!   chiffrée seulement.
//! - **La classification** : Secret et Très Secret sont refusés tant que le
//!   réglage natif `classification_activee` est éteint, quoi que la page
//!   envoie.
//! - **La relecture** : la doc client exige l'empreinte de l'aperçu relu, et
//!   des exclusions l'exigent quel que soit le profil. La génération
//!   recalcule l'aperçu des mêmes sessions et refuse si l'empreinte diffère :
//!   une session encore ouverte qui a écrit depuis décalerait les indices, et
//!   une exclusion viserait une autre étape que celle qu'on a retirée.

use super::journal_session::{avec_extension, motif, CHEMIN_NON_ABSOLU};
use crate::journal_session::{repertoire_des_sessions, JournalSessions, JOURNAL_INDISPONIBLE};
use avash::journal::cles::{JeuDeCles, Provenance};
use avash::journal::doc::lecture::{choisir, lister_recouvrant_annulable};
use avash::journal::doc::mentions::{ChampsClassification, Classification, Mentions, Protection};
use avash::journal::doc::modele::{etapes, SessionEtapes};
use avash::journal::doc::nettoyage::{Profil, Reglage};
use avash::journal::doc::rendu::{
    apercu, rendre_sans, Apercu, DocumentRendu, Langue, Options, MOTS_DE_PASSE_PROCEDURE_SEULEMENT,
};
use avash::journal::doc::sortie::{assainir_nom, ecrire_audit, ecrire_dossier, nom_par_defaut};
use avash::journal::{reglages, Etat};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager as _, Runtime};
use zeroize::Zeroizing;

// Les refus, chacun un texte fixe que la page reconnaît à son début et
// traduit (même règle que l'export asciicast).

/// Aucune session cochée.
pub const SELECTION_VIDE: &str = "aucune session sélectionnée : rien n'est écrit";
/// Secret ou Très Secret demandé, réglage éteint.
pub const CLASSIFICATION_DESACTIVEE: &str =
    "les timbres de classification sont désactivés dans les Paramètres";
/// Doc client (ou exclusions) sans relecture.
pub const RELECTURE_EXIGEE: &str = "la doc client se relit avant d'être générée";
/// Les sessions ont changé depuis l'aperçu relu.
pub const RELECTURE_PERIMEE: &str =
    "les sessions ont changé depuis la relecture : relis-les de nouveau";
/// Une période qui finit avant de commencer.
pub const PERIODE_INVERSEE: &str = "la période se termine avant de commencer";
/// L'aperçu de l'audit, demandé par la page.
pub const APERCU_AUDIT: &str =
    "l'audit n'a pas d'aperçu : il ne sort que dans son archive chiffrée";
/// L'audit sans phrase d'archive.
pub const AUDIT_PHRASE_EXIGEE: &str =
    "phrase d'archive exigée : l'audit ne sort que dans une archive chiffrée";
/// L'audit vers un dossier.
pub const AUDIT_EN_ARCHIVE: &str = "l'audit ne s'écrit que dans une archive chiffrée";
/// La procédure ou la doc client vers une archive.
pub const DOC_EN_DOSSIER: &str = "la procédure et la doc client s'écrivent dans un dossier";
/// Des exclusions demandées pour l'audit (même texte que le cœur).
pub const AUDIT_SANS_EXCLUSION: &str = "l'audit garde tout : aucune étape ne s'en retire";
/// Tous les noms proposés sont déjà pris dans le dossier choisi.
pub const NOMS_EPUISES: &str = "trop de documents du même nom dans ce dossier";
/// La sélection pèse plus que [`SELECTION_MAX_OCTETS`].
pub const SELECTION_TROP_LOURDE: &str =
    "sélection trop lourde pour un seul document : choisis moins de sessions";
/// Le vidage d'une session en cours a échoué (disque plein).
pub const VIDAGE_EN_PANNE: &str =
    "écriture du journal refusée : la fin de la session n'est pas sur le disque, document refusé";

/// Le plus de journal chiffré (octets des fichiers de session) qu'un
/// document relit. Les étapes d'une session se construisent une à une et
/// chaque session relue est libérée aussitôt, mais les étapes de toutes les
/// sessions tiennent ensemble en mémoire jusqu'au rendu : sans borne, une
/// sélection d'un an de sessions longues (sorties de `journalctl`, `find /`)
/// faisait grossir l'application sans fin (revue finale de la phase 2).
/// 64 Mio de journal font plusieurs dizaines de milliers de pages.
pub const SELECTION_MAX_OCTETS: u64 = 64 * 1024 * 1024;

/// Le profil, tel que la page l'envoie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProfilDoc {
    Procedure,
    Audit,
    Client,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LangueDoc {
    Fr,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtectionDoc {
    Aucune,
    DiffusionRestreinte,
    Libre,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NiveauDoc {
    Secret,
    TresSecret,
}

/// Les champs de première page d'un document classifié (6.14).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChampsDoc {
    pub echeance: String,
    pub autorite: String,
    pub auteur: String,
    pub date_emission: String,
    pub enregistrement: String,
    /// Très Secret : numéro d'exemplaire.
    pub exemplaire: Option<u32>,
    /// Très Secret : nombre total d'exemplaires.
    pub exemplaires: Option<u32>,
    /// Très Secret : référence du document.
    pub reference: Option<String>,
}

/// Les choix de la fenêtre pour un document.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionsDoc {
    pub profil: ProfilDoc,
    pub langue: LangueDoc,
    #[serde(default)]
    pub reutilisable: bool,
    pub protection: ProtectionDoc,
    /// Le texte d'une protection libre (« Confidentiel client », TLP…).
    #[serde(default)]
    pub protection_texte: String,
    #[serde(default)]
    pub classification: Option<NiveauDoc>,
    #[serde(default)]
    pub champs: ChampsDoc,
    #[serde(default)]
    pub special_france: bool,
    #[serde(default)]
    pub titre: String,
    #[serde(default)]
    pub auteur: String,
    /// Nettoyer (doublons, fautes reprises…). Absent : la valeur par défaut
    /// du profil (procédure non, doc client oui).
    #[serde(default)]
    pub nettoyer: Option<bool>,
    /// Sorties entières. Absent : la valeur par défaut du profil (procédure
    /// oui, doc client non).
    #[serde(default)]
    pub sorties_completes: Option<bool>,
    /// Couleurs des sorties (blocs `<pre>` en HTML). Absent : la valeur par
    /// défaut du profil (procédure oui, doc client non).
    #[serde(default)]
    pub couleurs: Option<bool>,
    /// Procédure : mots de passe en clair. Absent : non (la fenêtre le coche
    /// par défaut, mais rien ne le suppose) ; refusé pour les autres profils,
    /// et confirmé par une boîte native avant l'écriture.
    #[serde(default)]
    pub mots_de_passe: bool,
}

/// Les options du cœur ; refuse la classification si le réglage est éteint.
fn options_coeur(o: OptionsDoc, classification_activee: bool) -> Result<Options, String> {
    if o.classification.is_some() && !classification_activee {
        return Err(CLASSIFICATION_DESACTIVEE.to_owned());
    }
    let protection = match o.protection {
        ProtectionDoc::Aucune => Protection::Aucune,
        ProtectionDoc::DiffusionRestreinte => Protection::DiffusionRestreinte,
        // Rogné : « Confidentiel » et «  Confidentiel  » sont le même
        // timbre (relecture de la tâche 5).
        ProtectionDoc::Libre => Protection::Libre(o.protection_texte.trim().to_owned()),
    };
    let classification = o.classification.map(|n| {
        let c = o.champs;
        let niveau = match n {
            NiveauDoc::Secret => Classification::Secret,
            NiveauDoc::TresSecret => Classification::TresSecret,
        };
        let champs = ChampsClassification {
            echeance: c.echeance,
            autorite: c.autorite,
            auteur: c.auteur,
            date_emission: c.date_emission,
            enregistrement: c.enregistrement,
            exemplaire: c.exemplaire.zip(c.exemplaires),
            reference: c.reference.filter(|r| !r.trim().is_empty()),
        };
        (niveau, champs)
    });
    let profil = match o.profil {
        ProfilDoc::Procedure => Profil::Procedure,
        ProfilDoc::Audit => Profil::Audit,
        ProfilDoc::Client => Profil::Client,
    };
    if o.mots_de_passe && profil != Profil::Procedure {
        return Err(MOTS_DE_PASSE_PROCEDURE_SEULEMENT.to_owned());
    }
    let defaut = Reglage::par_defaut(profil);
    let reglage = Reglage {
        nettoyer: o.nettoyer.unwrap_or(defaut.nettoyer),
        sorties_completes: o.sorties_completes.unwrap_or(defaut.sorties_completes),
        garder_secrets: o.mots_de_passe,
        couleurs: o.couleurs.unwrap_or(defaut.couleurs),
    };
    Ok(Options {
        profil,
        langue: match o.langue {
            LangueDoc::Fr => Langue::Fr,
            LangueDoc::En => Langue::En,
        },
        reutilisable: o.reutilisable,
        mentions: Mentions {
            protection,
            classification,
            special_france: o.special_france,
        },
        titre: o.titre,
        auteur: o.auteur,
        reglage,
    })
}

fn racine(journal: &JournalSessions) -> Result<PathBuf, String> {
    journal
        .racine()
        .map(Path::to_owned)
        .ok_or_else(|| JOURNAL_INDISPONIBLE.to_owned())
}

fn millis(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Une session de la liste : de quoi la reconnaître, rien de son contenu.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SessionDoc {
    pub id: String,
    /// Millisecondes depuis l'époque.
    pub ouverture_ms: u64,
    pub fin_ms: Option<u64>,
    pub protocole: String,
    pub hote: String,
    pub utilisateur: String,
    pub alias: String,
    /// `intacte`, `en_cours` (ouverte dans un onglet : sans `end`, elle se
    /// relirait tronquée), `tronquee` ou `alteree`.
    pub etat: &'static str,
    /// Pour une session altérée, le motif que l'interface explique (voir
    /// `motif`).
    pub motif: Option<&'static str>,
}

/// La liste de la fenêtre, et l'auteur proposé (le nom système).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SessionsDoc {
    pub sessions: Vec<SessionDoc>,
    pub auteur: String,
}

/// L'auteur proposé par défaut : le nom de l'utilisateur du système
/// (conception 6.8, « nom système, modifiable »).
fn auteur_systeme() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default()
}

/// Jusqu'où avant la période on cherche une session encore active : un mois,
/// comme le journal des commandes.
const RETOUR_MAX: Duration = Duration::from_hours(30 * 24);

/// La dernière demande de liste de la fenêtre « Générer une doc ».
static DEMANDE_SESSIONS: std::sync::Mutex<(u64, u64)> = std::sync::Mutex::new((0, 0));

/// Les sessions qui recouvrent `[de_ms, a_ms]`.
#[cfg(test)]
pub(crate) async fn sessions_de(
    journal: &JournalSessions,
    de_ms: u64,
    a_ms: u64,
) -> Result<SessionsDoc, String> {
    sessions_de_avec(journal, de_ms, a_ms, None, HashSet::new).await
}

/// [`sessions_de`], la demande numérotée par la page (une plus récente
/// arrête celle-ci) et les sessions ouvertes dans un onglet (`en_cours`).
pub(crate) async fn sessions_de_avec(
    journal: &JournalSessions,
    de_ms: u64,
    a_ms: u64,
    demande: Option<(u64, u64)>,
    en_cours: impl FnOnce() -> HashSet<String> + Send + 'static,
) -> Result<SessionsDoc, String> {
    if de_ms > a_ms {
        return Err(PERIODE_INVERSEE.to_owned());
    }
    let continuer = super::journal::suivre_demande(
        &DEMANDE_SESSIONS,
        demande.map(|d| d.0),
        demande.map(|d| d.1),
    );
    let dir = racine(journal)?;
    let attente = journal.cles_pour_documenter();
    let (jeu, provenance) = attente.await?;
    super::bloquant(move || {
        // Les verrous des onglets et de leur disque se prennent ici, hors
        // des fils asynchrones : un vidage en cours tient celui du disque
        // (vague 2 de la revue finale).
        let en_cours = en_cours();
        let de = UNIX_EPOCH + Duration::from_millis(de_ms);
        let a = UNIX_EPOCH + Duration::from_millis(a_ms);
        // Les sessions qui **recouvrent** la période, pas seulement celles
        // qui s'y ouvrent : un SSH ouvert hier et encore actif aujourd'hui a
        // des commandes dans la journée (relecture de la tâche 8).
        let resumes = lister_recouvrant_annulable(
            &repertoire_des_sessions(&dir, provenance),
            &jeu,
            provenance,
            de,
            a,
            RETOUR_MAX,
            &continuer,
        )
        .map_err(|e| format!("{e:#}"))?;
        drop(jeu);
        let sessions = resumes
            .into_iter()
            .map(|r| {
                let (etat, motif) = match &r.etat {
                    Etat::Intacte => ("intacte", None),
                    Etat::Tronquee if en_cours.contains(&r.id) => ("en_cours", None),
                    Etat::Tronquee => ("tronquee", None),
                    Etat::Alteree(raison) => ("alteree", Some(motif(&r.id, raison))),
                };
                SessionDoc {
                    ouverture_ms: millis(r.ouverture),
                    fin_ms: r.fin.map(millis),
                    protocole: r.protocole,
                    hote: r.hote,
                    utilisateur: r.utilisateur,
                    alias: r.alias,
                    id: r.id,
                    etat,
                    motif,
                }
            })
            .collect();
        Ok(SessionsDoc {
            sessions,
            auteur: auteur_systeme(),
        })
    })
    .await
}

/// Ce qui se fait avant de relire les sessions choisies : vider sur le
/// disque la file des onglets qui les écrivent encore, et rendre les
/// identifiants des sessions en cours. Revue finale de la phase 2 : une
/// session ouverte était relue sans ce que sa file tenait encore (jusqu'à
/// plusieurs secondes de commandes), et se disait « tronquée ».
pub(crate) type Vider = Box<dyn FnOnce() -> Result<HashSet<String>, String> + Send + 'static>;

/// Rien à vider : aucun onglet (tests, appel sans fenêtre).
#[cfg(test)]
pub(crate) fn sans_onglet() -> Vider {
    Box::new(|| Ok(HashSet::new()))
}

/// Les onglets de ce lancement dont la session est encore ouverte.
fn onglets_vivants<R: Runtime>(app: &AppHandle<R>) -> Vec<crate::journal_session::JournalOnglet> {
    use avash::Verrou as _;
    app.try_state::<super::SessionStore>().map_or_default(|s| {
        s.inner
            .verrou()
            .values()
            .map(|h| h.journal.clone())
            .collect()
    })
}

/// Les identifiants des sessions ouvertes dans un onglet.
fn sessions_en_cours<R: Runtime>(app: &AppHandle<R>) -> HashSet<String> {
    onglets_vivants(app)
        .iter()
        .filter_map(crate::journal_session::id_de_session)
        .collect()
}

/// Vide la file d'un onglet ; `false` si l'onglet s'est fermé entre le
/// relevé et le vidage (sa clôture a écrit `end` : la session n'est plus en
/// cours, rien à refuser ; vague 2 de la revue finale).
fn vider_un_onglet<R: Runtime>(
    app: &AppHandle<R>,
    j: &crate::journal_session::JournalOnglet,
) -> Result<bool, String> {
    match crate::journal_session::vider_pour_export(app, j) {
        Ok(_) => Ok(true),
        Err(e) if e == crate::journal_session::ONGLET_NON_ENREGISTRE => Ok(false),
        Err(e) if e == crate::journal_session::EXPORT_EN_PANNE => Err(VIDAGE_EN_PANNE.to_owned()),
        Err(e) => Err(e),
    }
}

/// Vide la file des onglets dont la session est parmi `ids` (voir
/// [`Vider`]) ; un vidage refusé (disque plein) refuse le document plutôt
/// que de le rendre sans la fin de la session.
fn vider_les_onglets<R: Runtime>(app: &AppHandle<R>, ids: &[String]) -> Vider {
    let onglets = onglets_vivants(app);
    let app = app.clone();
    let ids = ids.to_vec();
    Box::new(move || {
        let mut en_cours = HashSet::new();
        for j in onglets {
            let Some(id) = crate::journal_session::id_de_session(&j) else {
                continue;
            };
            if ids.contains(&id) && !vider_un_onglet(&app, &j)? {
                continue;
            }
            en_cours.insert(id);
        }
        Ok(en_cours)
    })
}

/// « Générer une doc » : les sessions d'une période (`de_ms` à `a_ms`, en
/// millisecondes depuis l'époque), sans contenu.
#[tauri::command]
pub async fn journal_doc_sessions<R: Runtime>(
    app: AppHandle<R>,
    de_ms: u64,
    a_ms: u64,
    page: Option<u64>,
    demande: Option<u64>,
) -> Result<SessionsDoc, String> {
    let demande = page.zip(demande);
    let h = app.clone();
    let en_cours = move || sessions_en_cours(&h);
    sessions_de_avec(
        &app.state::<JournalSessions>(),
        de_ms,
        a_ms,
        demande,
        en_cours,
    )
    .await
}

/// Charge et met en étapes les sessions `ids` (hors des fils asynchrones),
/// **une à une** : chaque session relue est libérée dès ses étapes faites.
/// La sélection est choisie sur l'index avant tout déchiffrement, et refusée
/// au-delà de [`SELECTION_MAX_OCTETS`]. Une session tronquée qu'un onglet
/// écrit encore (`en_cours`) est dite en cours.
fn lire_sessions(
    dir: &Path,
    jeu: &JeuDeCles,
    provenance: Provenance,
    ids: &[String],
    en_cours: &HashSet<String>,
) -> Result<Vec<SessionEtapes>, String> {
    let choisies = choisir(
        &repertoire_des_sessions(dir, provenance),
        jeu,
        provenance,
        ids,
    )
    .map_err(|e| format!("{e:#}"))?;
    let poids: u64 = choisies.iter().map(|s| s.octets).sum();
    if poids > SELECTION_MAX_OCTETS {
        return Err(format!(
            "{SELECTION_TROP_LOURDE} ({} Mio de journal, {} Mio au plus)",
            poids.div_ceil(1024 * 1024),
            SELECTION_MAX_OCTETS / (1024 * 1024)
        ));
    }
    Ok(choisies
        .into_iter()
        .map(|s| {
            let mut lue = s.lire(jeu);
            lue.resume.en_cours =
                lue.resume.etat == Etat::Tronquee && en_cours.contains(&lue.resume.id);
            etapes(&lue)
        })
        .collect())
}

/// L'aperçu de relecture de la procédure ou de la doc client, déjà masqué.
#[cfg(test)]
pub(crate) async fn apercu_de(
    journal: &JournalSessions,
    ids: Vec<String>,
    options: OptionsDoc,
) -> Result<Apercu, String> {
    apercu_de_avec(journal, ids, options, sans_onglet()).await
}

/// [`apercu_de`], après le vidage des onglets des sessions choisies.
pub(crate) async fn apercu_de_avec(
    journal: &JournalSessions,
    ids: Vec<String>,
    options: OptionsDoc,
    vider: Vider,
) -> Result<Apercu, String> {
    if ids.is_empty() {
        return Err(SELECTION_VIDE.to_owned());
    }
    if options.profil == ProfilDoc::Audit {
        return Err(APERCU_AUDIT.to_owned());
    }
    let dir = racine(journal)?;
    let attente = journal.cles_pour_documenter();
    let (jeu, provenance) = attente.await?;
    super::bloquant(move || {
        let o = options_coeur(options, reglages::lire(&dir).classification_activee)?;
        let en_cours = vider()?;
        let sessions = lire_sessions(&dir, &jeu, provenance, &ids, &en_cours)?;
        drop(jeu);
        apercu(&sessions, &o).map_err(|e| format!("{e:#}"))
    })
    .await
}

/// L'écran de relecture avant la doc client : les étapes, repères et
/// problèmes retenus, **déjà masqués**, chacun avec son indice, et
/// l'empreinte à rendre à la génération.
#[tauri::command]
pub async fn journal_doc_apercu<R: Runtime>(
    app: AppHandle<R>,
    ids: Vec<String>,
    options: OptionsDoc,
) -> Result<Apercu, String> {
    let vider = vider_les_onglets(&app, &ids);
    apercu_de_avec(&app.state::<JournalSessions>(), ids, options, vider).await
}

/// Un document rendu en mémoire, en attente de son chemin.
pub(crate) struct DocumentPrepare {
    doc: DocumentRendu,
    nom: String,
    profil: Profil,
}

/// Le nom par défaut : la date locale de la première session, les machines
/// (sauf procédure réutilisable, que son nom ne doit pas trahir) et le
/// profil.
fn nom_du_document(sessions: &[SessionEtapes], profil: Profil, reutilisable: bool) -> String {
    let premiere = sessions.iter().min_by_key(|s| s.resume.ouverture);
    let date = premiere.map_or_else(String::new, |s| {
        let secondes = i64::try_from(millis(s.resume.ouverture) / 1000).unwrap_or(0)
            + i64::from(s.resume.decalage_min.unwrap_or(0)) * 60;
        let h = avash::enregistrement::horodatage(u64::try_from(secondes.max(0)).unwrap_or(0));
        let part = |r: std::ops::Range<usize>| h.get(r).unwrap_or("00").to_owned();
        format!("{}-{}-{}", part(0..4), part(4..6), part(6..8))
    });
    let mut machines: Vec<String> = Vec::new();
    if !(reutilisable && profil != Profil::Audit) {
        for s in sessions {
            let m = if s.resume.alias.is_empty() {
                s.resume.hote.clone()
            } else {
                s.resume.alias.clone()
            };
            if !m.is_empty() && !machines.contains(&m) {
                machines.push(m);
            }
        }
    }
    nom_par_defaut(&date, &machines, profil)
}

/// Relit les sessions, vérifie la relecture et rend le document en mémoire.
/// Rien n'est écrit : le chemin vient ensuite (boîte native).
#[cfg(test)]
pub(crate) async fn preparer_document(
    journal: &JournalSessions,
    ids: Vec<String>,
    options: OptionsDoc,
    exclusions: Vec<u32>,
    empreinte: Option<String>,
) -> Result<DocumentPrepare, String> {
    preparer_document_avec(journal, ids, options, exclusions, empreinte, sans_onglet()).await
}

/// [`preparer_document`], après le vidage des onglets des sessions choisies.
pub(crate) async fn preparer_document_avec(
    journal: &JournalSessions,
    ids: Vec<String>,
    options: OptionsDoc,
    exclusions: Vec<u32>,
    empreinte: Option<String>,
    vider: Vider,
) -> Result<DocumentPrepare, String> {
    if ids.is_empty() {
        return Err(SELECTION_VIDE.to_owned());
    }
    let dir = racine(journal)?;
    let attente = journal.cles_pour_documenter();
    let (jeu, provenance) = attente.await?;
    super::bloquant(move || {
        let o = options_coeur(options, reglages::lire(&dir).classification_activee)?;
        // L'audit d'abord : il n'a ni relecture ni exclusion, le refus doit
        // dire pourquoi plutôt que réclamer une relecture qui n'existe pas.
        if o.profil == Profil::Audit && !exclusions.is_empty() {
            return Err(AUDIT_SANS_EXCLUSION.to_owned());
        }
        if (o.profil == Profil::Client || !exclusions.is_empty()) && empreinte.is_none() {
            return Err(RELECTURE_EXIGEE.to_owned());
        }
        let en_cours = vider()?;
        let sessions = lire_sessions(&dir, &jeu, provenance, &ids, &en_cours)?;
        drop(jeu);
        if let Some(attendue) = &empreinte {
            let relu = apercu(&sessions, &o).map_err(|e| format!("{e:#}"))?;
            if &relu.empreinte != attendue {
                return Err(RELECTURE_PERIMEE.to_owned());
            }
        }
        let doc = rendre_sans(&sessions, &o, &exclusions).map_err(|e| format!("{e:#}"))?;
        Ok(DocumentPrepare {
            doc,
            nom: nom_du_document(&sessions, o.profil, o.reutilisable),
            profil: o.profil,
        })
    })
    .await
}

/// Où écrire un document.
pub(crate) enum Cible {
    /// Le dossier parent : le document y prend un dossier neuf.
    Dossier(PathBuf),
    /// Le fichier de l'archive chiffrée de l'audit.
    Archive(PathBuf),
}

/// Au plus tant de suffixes essayés (`-2`, `-3`…) quand le nom est pris.
const SUFFIXES_MAX: u32 = 99;

/// Écrit la procédure ou la doc client dans un dossier neuf de `parent` :
/// si le nom par défaut est pris (deux générations le même jour), `-2`,
/// `-3`… Jamais d'écrasement : `ecrire_dossier` refuse un dossier existant.
fn ecrire_dans_un_dossier_neuf(
    parent: &Path,
    nom: &str,
    doc: &DocumentRendu,
) -> Result<PathBuf, String> {
    // Le suffixe doit tenir dans les 120 caractères d'un nom assaini.
    let base: String = assainir_nom(nom).chars().take(112).collect();
    for n in 1..=SUFFIXES_MAX {
        let candidat = if n == 1 {
            base.clone()
        } else {
            format!("{base}-{n}")
        };
        if std::fs::symlink_metadata(parent.join(assainir_nom(&candidat))).is_ok() {
            continue;
        }
        return ecrire_dossier(parent, &candidat, doc).map_err(|e| format!("{e:#}"));
    }
    Err(NOMS_EPUISES.to_owned())
}

/// Écrit le document préparé ; rend le chemin écrit (le dossier, ou
/// l'archive).
pub(crate) async fn ecrire_document(
    prepare: DocumentPrepare,
    cible: Cible,
    phrase: Option<Zeroizing<String>>,
) -> Result<String, String> {
    super::bloquant(move || {
        let DocumentPrepare { doc, nom, profil } = prepare;
        match (profil, cible) {
            (Profil::Audit, Cible::Dossier(_)) => Err(AUDIT_EN_ARCHIVE.to_owned()),
            (Profil::Audit, Cible::Archive(chemin)) => {
                if !chemin.is_absolute() {
                    return Err(CHEMIN_NON_ABSOLU.to_owned());
                }
                let phrase = phrase.ok_or(AUDIT_PHRASE_EXIGEE)?;
                ecrire_audit(&chemin, &doc, &phrase).map_err(|e| format!("{e:#}"))?;
                Ok(chemin.display().to_string())
            }
            (_, Cible::Archive(_)) => Err(DOC_EN_DOSSIER.to_owned()),
            (_, Cible::Dossier(parent)) => {
                if !parent.is_absolute() {
                    return Err(CHEMIN_NON_ABSOLU.to_owned());
                }
                let dossier = ecrire_dans_un_dossier_neuf(&parent, &nom, &doc)?;
                Ok(dossier.display().to_string())
            }
        }
    })
    .await
}

/// Le dossier où les boîtes s'ouvrent : `~/Documents/Avash` (conception
/// 6.8) s'il existe, sinon le dossier personnel. Rien n'est créé à
/// l'ouverture d'une boîte (relecture de la tâche 8) : l'utilisateur crée
/// son dossier s'il le veut, depuis la boîte même.
fn dossier_par_defaut<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    let avash = app.path().document_dir().ok().map(|d| d.join("Avash"));
    avash
        .filter(|d| d.is_dir())
        .or_else(|| app.path().home_dir().ok().filter(|d| d.is_dir()))
}

/// La variable de la suite bout en bout qui remplace la boîte native du
/// dossier (procédure et doc client), qu'aucun pilote de la suite ne sait
/// conduire. Elle ne vaut jamais pour l'audit, dont l'archive passe toujours
/// par la boîte. Un binaire publié la lit, comme `AVASH_TROUSSEAU`, et ne
/// doit jamais la voir posée (`SECURITY.md`).
pub(crate) const DOSSIER_E2E: &str = "AVASH_E2E_DOSSIER_DOC";

/// Refus d'une valeur de [`DOSSIER_E2E`] inutilisable.
pub(crate) const DOSSIER_E2E_INVALIDE: &str =
    "AVASH_E2E_DOSSIER_DOC ne désigne pas un dossier absolu existant";

/// La cible imposée par [`DOSSIER_E2E`] (valeur `valeur`), s'il est posé :
/// jamais pour l'audit. Fermé : une valeur vide, relative ou qui ne désigne
/// pas un dossier existant est une erreur, pas un retour discret à la boîte
/// (une variable de test mal posée doit se voir).
pub(crate) fn cible_e2e(
    audit: bool,
    valeur: Option<&std::ffi::OsStr>,
) -> Result<Option<Cible>, String> {
    let Some(v) = valeur.filter(|_| !audit) else {
        return Ok(None);
    };
    let chemin = PathBuf::from(v);
    if !chemin.is_absolute() || !chemin.is_dir() {
        return Err(DOSSIER_E2E_INVALIDE.to_owned());
    }
    Ok(Some(Cible::Dossier(chemin)))
}

/// Le dossier choisi pour la procédure ou la doc client, ou le fichier de
/// l'archive de l'audit (proposé sous `nom.zip`) ; `None` si l'utilisateur
/// renonce.
async fn choisir_cible<R: Runtime>(
    app: &AppHandle<R>,
    nom: &str,
    audit: bool,
) -> Result<Option<Cible>, String> {
    use tauri_plugin_dialog::DialogExt as _;
    if let Some(c) = cible_e2e(audit, std::env::var_os(DOSSIER_E2E).as_deref())? {
        tracing::warn!("{DOSSIER_E2E} posée : document écrit sans boîte native (variable de test)");
        return Ok(Some(c));
    }
    let h = app.clone();
    let defaut = super::bloquant(move || Ok(dossier_par_defaut(&h))).await?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut boite = app.dialog().file();
    if let Some(d) = defaut {
        boite = boite.set_directory(d);
    }
    if audit {
        boite
            .add_filter("Archive zip chiffrée (AES-256)", &["zip"])
            .set_file_name(format!("{nom}.zip"))
            .save_file(move |c| {
                let _ = tx.send(c);
            });
    } else {
        boite.pick_folder(move |c| {
            let _ = tx.send(c);
        });
    }
    let choisi = rx
        .await
        .map_err(|_| "La boîte de choix du fichier s'est fermée sans répondre.".to_owned())?;
    let Some(chemin) = choisi.and_then(|f| f.into_path().ok()) else {
        return Ok(None);
    };
    Ok(Some(if audit {
        Cible::Archive(avec_extension(chemin, "zip")?)
    } else {
        Cible::Dossier(chemin)
    }))
}

/// Le texte de la boîte qui confirme une procédure aux mots de passe en
/// clair, dans la langue du document : titre, message, bouton qui accepte,
/// bouton qui renonce. Le message dit tout ce qui passe en clair, pas
/// seulement les mots de passe tapés (relecture adverse de la 0.18.1, M1) ;
/// `reutilisable` y ajoute l'avertissement du modèle réutilisable (M2,
/// décision du mainteneur : les deux restent combinables).
pub(crate) fn avertissement_mots_de_passe(
    langue: LangueDoc,
    reutilisable: bool,
) -> (&'static str, String, &'static str, &'static str) {
    let (titre, texte, reutil, oui, non) = match langue {
        LangueDoc::Fr => (
            "Mots de passe en clair",
            "Ce document contiendra en clair, sur le disque, dans un fichier Markdown lisible par quiconque y accède : les mots de passe tapés, les secrets injectés (mots de passe du trousseau, snippets secrets), les jetons et mots de passe écrits dans les commandes (ils ne sont plus masqués) et les secrets affichés dans les sorties. Ne le diffusez pas. Pour une procédure sans eux, décochez « Inclure les mots de passe (en clair) ».",
            " « Réutilisable » est coché aussi : les hôtes, adresses et utilisateurs sont remplacés par des marques, mais pas les secrets, qui restent ceux de cette session dans un document fait pour être repris ailleurs.",
            "Écrire avec les mots de passe",
            "Annuler",
        ),
        LangueDoc::En => (
            "Passwords in clear text",
            "This document will contain, in clear text, on disk, in a Markdown file readable by anyone who can access it: the typed passwords, the injected secrets (keyring passwords, secret snippets), the tokens and passwords written in commands (they are no longer masked) and the secrets shown in outputs. Do not distribute it. For a procedure without them, untick “Include passwords (in clear text)”.",
            " “Reusable” is ticked too: hosts, addresses and users are replaced by placeholders, but not the secrets, which stay those of this session in a document meant to be reused elsewhere.",
            "Write with the passwords",
            "Cancel",
        ),
    };
    let mut message = texte.to_owned();
    if reutilisable {
        message.push_str(reutil);
    }
    (titre, message, oui, non)
}

/// La boîte native qui confirme, à chaque génération, une procédure aux
/// mots de passe en clair (décision du mainteneur, 30 novembre 2026). Native
/// et non dans la page : un script de la page seul ne peut pas l'accepter,
/// comme il ne peut pas choisir le dossier (contrat K13). La suite bout en
/// bout, qu'aucun pilote ne fait cliquer dans une boîte native, la passe
/// quand [`DOSSIER_E2E`] est posée (variable de test, jamais dans un binaire
/// publié : `SECURITY.md`).
async fn confirmer_mots_de_passe<R: Runtime>(
    app: &AppHandle<R>,
    langue: LangueDoc,
    reutilisable: bool,
) -> Result<bool, String> {
    use tauri_plugin_dialog::{DialogExt as _, MessageDialogButtons, MessageDialogKind};
    if std::env::var_os(DOSSIER_E2E).is_some() {
        tracing::warn!("{DOSSIER_E2E} posée : procédure aux mots de passe écrite sans confirmation native (variable de test)");
        return Ok(true);
    }
    let (titre, texte, oui, non) = avertissement_mots_de_passe(langue, reutilisable);
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .message(crate::rdp::texte_de_boite(&texte))
        .title(titre)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            oui.to_owned(),
            non.to_owned(),
        ))
        .show(move |ok| {
            let _ = tx.send(ok);
        });
    Ok(rx.await.unwrap_or(false))
}

/// « Générer » : rend le document en mémoire, puis ouvre la boîte native
/// (un dossier pour la procédure et la doc client, une archive `.zip` pour
/// l'audit) et l'écrit. `exclusions` et `empreinte` viennent de l'écran de
/// relecture (doc client) ; `phrase` est celle de l'archive de l'audit
/// (16 caractères au moins, jugée avant tout). `None` si l'utilisateur
/// renonce à la boîte.
#[tauri::command]
pub async fn journal_doc_generer<R: Runtime>(
    app: AppHandle<R>,
    ids: Vec<String>,
    options: OptionsDoc,
    exclusions: Vec<u32>,
    empreinte: Option<String>,
    phrase: Option<String>,
) -> Result<Option<String>, String> {
    let phrase = phrase.map(Zeroizing::new);
    if ids.is_empty() {
        return Err(SELECTION_VIDE.to_owned());
    }
    let audit = options.profil == ProfilDoc::Audit;
    let phrase = if audit {
        let p = phrase.ok_or(AUDIT_PHRASE_EXIGEE)?;
        avash::journal::export_asciicast::verifier_phrase_archive(&p)
            .map_err(|e| format!("{e:#}"))?;
        Some(p)
    } else {
        None
    };
    // Refusée avant toute boîte (relecture adverse de la 0.18.1, F5) : une
    // requête forgée qui demande les mots de passe en clair pour la doc
    // client ou l'audit ne doit pas faire paraître la boîte de confirmation
    // d'une procédure, qu'un clic distrait accepterait. `options_coeur` le
    // refuse de nouveau plus loin.
    if options.mots_de_passe && options.profil != ProfilDoc::Procedure {
        return Err(MOTS_DE_PASSE_PROCEDURE_SEULEMENT.to_owned());
    }
    if options.mots_de_passe
        && !confirmer_mots_de_passe(&app, options.langue, options.reutilisable).await?
    {
        return Ok(None);
    }
    let vider = vider_les_onglets(&app, &ids);
    let prepare = preparer_document_avec(
        &app.state::<JournalSessions>(),
        ids,
        options,
        exclusions,
        empreinte,
        vider,
    )
    .await?;
    let Some(cible) = choisir_cible(&app, &prepare.nom, audit).await? else {
        return Ok(None);
    };
    ecrire_document(prepare, cible, phrase).await.map(Some)
}

#[cfg(test)]
mod tests_options {
    use super::*;

    #[test]
    fn un_onglet_ferme_avant_son_vidage_est_saute_pas_refuse() {
        let app = tauri::test::mock_app();
        let ferme = crate::journal_session::JournalOnglet::default();
        assert_eq!(vider_un_onglet(app.handle(), &ferme), Ok(false));
    }

    #[test]
    fn le_texte_de_protection_libre_est_rogne() {
        // Relecture de la tâche 5, portée à la revue finale de la phase 2 :
        // «  TLP:AMBER  » et « TLP:AMBER » sont le même timbre.
        let o: OptionsDoc = serde_json::from_value(serde_json::json!({
            "profil": "procedure",
            "langue": "fr",
            "protection": "libre",
            "protection_texte": "  TLP:AMBER \t",
        }))
        .unwrap();
        let c = options_coeur(o, false).unwrap();
        assert_eq!(c.mentions.protection, Protection::Libre("TLP:AMBER".into()));
    }

    fn lire(v: serde_json::Value) -> OptionsDoc {
        serde_json::from_value(v).unwrap()
    }

    /// Décisions du mainteneur du 30 novembre 2026 : sans case envoyée, la
    /// procédure n'est ni nettoyée ni tronquée, la doc client l'est ; les
    /// mots de passe en clair ne se supposent jamais.
    #[test]
    fn sans_option_chaque_profil_prend_ses_valeurs_par_defaut() {
        let procedure = options_coeur(
            lire(
                serde_json::json!({"profil": "procedure", "langue": "fr", "protection": "aucune"}),
            ),
            false,
        )
        .unwrap();
        assert_eq!(
            procedure.reglage,
            Reglage {
                nettoyer: false,
                sorties_completes: true,
                garder_secrets: false,
                couleurs: true,
            }
        );
        let client = options_coeur(
            lire(serde_json::json!({"profil": "client", "langue": "fr", "protection": "aucune"})),
            false,
        )
        .unwrap();
        assert_eq!(
            client.reglage,
            Reglage {
                nettoyer: true,
                sorties_completes: false,
                garder_secrets: false,
                couleurs: false,
            }
        );
        let choisi = options_coeur(
            lire(serde_json::json!({
                "profil": "procedure", "langue": "fr", "protection": "aucune",
                "nettoyer": true, "sorties_completes": false, "mots_de_passe": true,
                "couleurs": false,
            })),
            false,
        )
        .unwrap();
        assert_eq!(
            choisi.reglage,
            Reglage {
                nettoyer: true,
                sorties_completes: false,
                garder_secrets: true,
                couleurs: false,
            }
        );
    }

    /// La doc client est remise à un tiers : ses secrets restent masqués,
    /// quoi que la page envoie ; l'audit les a déjà, chiffré.
    #[test]
    fn les_mots_de_passe_en_clair_sont_refuses_hors_de_la_procedure() {
        for profil in ["client", "audit"] {
            let r = options_coeur(
                lire(serde_json::json!({
                    "profil": profil, "langue": "fr", "protection": "aucune", "mots_de_passe": true,
                })),
                false,
            );
            assert_eq!(
                r.err().as_deref(),
                Some(MOTS_DE_PASSE_PROCEDURE_SEULEMENT),
                "{profil}"
            );
        }
    }

    #[test]
    fn la_boite_des_mots_de_passe_parle_la_langue_du_document() {
        let (_, fr, oui, _) = avertissement_mots_de_passe(LangueDoc::Fr, false);
        assert!(
            fr.contains("en clair") && fr.contains("mots de passe"),
            "{fr}"
        );
        assert!(oui.contains("mots de passe"));
        let (_, en, _, _) = avertissement_mots_de_passe(LangueDoc::En, false);
        assert!(
            en.contains("in clear text") && en.contains("passwords"),
            "{en}"
        );
    }

    /// Relecture adverse de la 0.18.1 (M1) : l'option ne met pas en clair
    /// que les mots de passe tapés. Les secrets injectés (mots de passe du
    /// trousseau, snippets secrets), les jetons des commandes (le masquage
    /// est coupé) et les secrets affichés dans les sorties le sont aussi :
    /// la boîte le dit, dans les deux langues.
    #[test]
    fn la_boite_dit_tout_ce_qui_passe_en_clair() {
        let (_, fr, _, _) = avertissement_mots_de_passe(LangueDoc::Fr, false);
        for mot in [
            "tapés",
            "trousseau",
            "snippets secrets",
            "jetons",
            "sorties",
        ] {
            assert!(fr.contains(mot), "{mot} : {fr}");
        }
        let (_, en, _, _) = avertissement_mots_de_passe(LangueDoc::En, false);
        for mot in ["typed", "keyring", "secret snippets", "tokens", "outputs"] {
            assert!(en.contains(mot), "{mot} : {en}");
        }
    }

    /// Décision du mainteneur (relecture adverse de la 0.18.1, M2) :
    /// « Réutilisable » et les mots de passe en clair restent combinables,
    /// mais la boîte ajoute un avertissement quand les deux sont cochés : un
    /// modèle à réutiliser porte alors les secrets de la session d'origine.
    #[test]
    fn la_boite_avertit_de_plus_quand_la_procedure_est_reutilisable() {
        for langue in [LangueDoc::Fr, LangueDoc::En] {
            let (_, seul, _, _) = avertissement_mots_de_passe(langue, false);
            let (_, avec, _, _) = avertissement_mots_de_passe(langue, true);
            assert!(avec.starts_with(seul.as_str()), "{avec}");
            assert!(avec.len() > seul.len());
        }
        let (_, fr, _, _) = avertissement_mots_de_passe(LangueDoc::Fr, true);
        assert!(fr.contains("Réutilisable"), "{fr}");
        let (_, en, _, _) = avertissement_mots_de_passe(LangueDoc::En, true);
        assert!(en.contains("Reusable"), "{en}");
    }

    /// Relecture adverse de la 0.18.1 (F5) : une requête forgée par la page
    /// (doc client ou audit avec les mots de passe en clair) est refusée
    /// avant toute boîte native. La boîte n'est pas installée dans l'appli de
    /// test : l'atteindre ferait paniquer la commande au lieu de la refuser.
    #[tokio::test]
    async fn une_requete_forgee_est_refusee_sans_boite_native() {
        for profil in ["client", "audit"] {
            let app = tauri::test::mock_app();
            let r = journal_doc_generer(
                app.handle().clone(),
                vec!["0123456789abcdef".into()],
                lire(serde_json::json!({
                    "profil": profil, "langue": "fr", "protection": "aucune", "mots_de_passe": true,
                })),
                Vec::new(),
                None,
                Some("une phrase de passe assez longue".into()),
            )
            .await;
            assert_eq!(
                r.err().as_deref(),
                Some(MOTS_DE_PASSE_PROCEDURE_SEULEMENT),
                "{profil}"
            );
        }
    }
}
