//! L'index scellé des sessions (conception, 6.3, paragraphe « index
//! scellé »).
//!
//! La chaîne d'un `.avj` voit tout ce qui change **dans** le fichier, pas sa
//! disparition entière, ni une fin coupée net sur une limite de lot (le
//! fichier se relit alors « tronqué », comme après un plantage). L'index,
//! `index.avj` à la racine du journal, au même format chiffré et chaîné et à
//! l'identifiant de session nul, note l'ouverture de chaque session, un sceau
//! toutes les 60 s ([`Index::sceller`], voir le protocole sur
//! `Ecrivain::sceau`), sa clôture et sa purge. [`verifier`] confronte les
//! fichiers présents à ce qu'il a noté.
//!
//! **Un index par lancement.** L'index n'est jamais rouvert pour y ajouter :
//! reprendre un fichier, c'est réécrire sous sa clé le lot numéro N, alors
//! qu'un lot N a pu exister avant (un vidage interrompu, ou un dernier lot
//! retiré par quelqu'un qui n'a pas la clé). Deux chiffrés AES-GCM sous la même
//! clé et le même nonce livrent le XOR des clairs et la clé d'authentification
//! (GHASH) : de quoi forger des lots d'index. À l'ouverture, l'index du
//! lancement précédent est donc renommé `index-AAAAMMJJ.avj` (suffixe `-2`,
//! `-3`... le même jour) tel quel, et un nouveau commence par un événement
//! `index_opened` qui porte son propre identifiant (128 bits tirés au hasard)
//! et cite le précédent : son nom et son sceau final. Il en va de même quand
//! l'index courant atteint 64 Mio : il est clos (`end`), renommé, et le
//! suivant rappelle son empreinte finale. Les index tournés forment ainsi une
//! chaîne qui part du courant.
//!
//! **Une chaîne élaguable.** Un index par lancement, un sceau par minute et
//! par session active : sans fin, la chaîne aurait grossi pour toujours, et
//! chaque purge ou vérification l'aurait relue en entier (revue finale de la
//! phase 1). La purge retire donc le plus ancien index tourné quand toutes
//! les sessions qu'il a vues s'ouvrir sont purgées et parties, qu'il ne porte
//! aucun `head_mismatch` (une alerte ne part jamais avec le temps), que la
//! date de son nom a dépassé la rétention et au moins 365 jours (voir
//! `purge::ELAGAGE_MIN_JOURS`), qu'il n'est pas celui que nomme la tête du
//! trousseau, et que la chaîne entière est saine. Un index noté retiré mais
//! resté sur le disque est reconnu à sa note et réeffacé plus tard.
//! Avant de l'effacer, elle note dans l'index courant `index_purged`, avec
//! son identifiant et le sceau final que son suivant cite, écrit et
//! synchronisé ; la vérification accepte alors une chaîne qui s'arrête sur
//! lui, et sur lui seul. La note est chiffrée et chaînée sous la clé : qui ne
//! la détient pas ne peut pas en forger une pour couvrir la suppression d'un
//! autre index, qui reste « missing ». Un nom retiré peut être repris par
//! une rotation suivante (le premier nom libre du jour) : la note se
//! reconnaît au nom **et** au sceau, et le nouveau fichier du même nom se
//! relit depuis son propre suivant.
//!
//! **La tête dans le trousseau.** Rien ne scelle l'index courant lui-même :
//! Avash arrêté, quelqu'un sans la clé pouvait le couper juste après son
//! premier lot (ou le supprimer), puis supprimer ou couper toutes les
//! sessions du dernier lancement, et seule une « troncature » restait, sans
//! alerte (relecture de la tâche 3, 28 novembre 2026). Quand le jeu de clés
//! vit dans le trousseau, déjà dans le périmètre de confiance, l'index y
//! range donc sa **tête** (compte [`COMPTE_TETE`]) : identifiant du fichier
//! d'index, heure, et sceau. Pas son nom : `index.avj` aujourd'hui, il en
//! changera en tournant, et une alerte qui désignerait le `index.avj` du
//! lancement suivant montrerait un fichier bien présent. Elle est mise à jour à chaque clôture de
//! session, à chaque rotation et à l'arrêt ([`Index::fermer`]). La
//! vérification signale un index que la chaîne sur le disque n'atteint plus
//! (absent, ou plus court que la tête) ; l'ouverture suivante, qui va
//! remplacer la tête, note d'abord l'écart dans le nouvel index
//! (`head_mismatch`), où il reste visible.
//!
//! **Ce qui reste invisible**, honnêtement :
//! - avec le trousseau : les événements d'index postérieurs à la dernière
//!   tête rangée, soit les ouvertures et sceaux depuis la dernière clôture de
//!   session, la dernière rotation ou le dernier arrêt propre ;
//! - sous phrase de passe ou avec une clé éphémère (pas de trousseau),
//!   aucune ancre hors du disque. Ce qui se voit encore : `index.avj`
//!   supprimé alors que des index tournés existent (`missing`), un index
//!   tourné supprimé, raccourci ou hors de la chaîne, et toute session que
//!   l'index connaît mais que le disque n'a plus. Ce qui ne se voit pas :
//!   l'index courant coupé net sur une limite de lot (donc tout le dernier
//!   lancement, ses sessions supprimées avec lui), le tout premier
//!   `index.avj` supprimé, et un **retour en arrière** de la chaîne : les
//!   index les plus récents supprimés et un ancien tourné renommé en
//!   `index.avj` donnent une chaîne cohérente, simplement plus courte ;
//! - et dans tous les cas, quiconque détient la clé maîtresse peut tout
//!   réécrire (conception, 6.3).
//!
//! **Une seule instance.** L'index tient un verrou exclusif sur
//! `journal.lock` tant qu'il vit : une seconde instance d'Avash reçoit
//! [`ErreurIndex::TenuParUneAutreInstance`] et doit travailler sans journal,
//! au lieu de tourner l'index de la première.

use super::cles::{JeuDeCles, Provenance};
use super::format::{self, creer_repertoires, id_du_nom, synchroniser_repertoire, TAILLE_ENTETE};
use super::{
    millis_depuis, relire, secondes_horodatage, secondes_iso, ts_iso, CleMaitresse, Ecrivain, Etat,
    Evenement, Relecture, Sceau,
};
use anyhow::{bail, Context as _, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// L'identifiant de session de l'index, en hexadécimal : 32 zéros.
pub const ID_INDEX: &str = "00000000000000000000000000000000";
/// Taille à laquelle l'index courant est clos et tourné.
pub const SEUIL_ROTATION: u64 = 64 << 20;
/// Le nom de l'index courant, à la racine du journal.
pub const NOM_INDEX: &str = "index.avj";
/// Le verrou d'instance, à la racine du journal.
pub const FICHIER_VERROU: &str = "journal.lock";
/// Le compte du trousseau (service `avash`) qui garde la tête de l'index. Ni
/// `@` ni `:` : il ne peut pas être celui d'un hôte.
pub const COMPTE_TETE: &str = "journal-index-head";
/// Événements gardés en mémoire quand l'index n'a plus d'écrivain (une
/// rotation qui a échoué, disque plein) : il est recréé au vidage suivant.
const PLAFOND_ATTENTE: usize = 10_000;
/// Écart toléré entre la date du nom d'une session et le `ts` de son `meta`,
/// que l'interface écrit au même moment mais pas du même instant.
const TOLERANCE_META: u64 = 60;

/// Raisons d'alerte au niveau de la chaîne d'index.
const PLUS_COURT_QUE_LA_TETE: &str = "index shorter than the head recorded in the keyring";
const TETE_INTROUVABLE: &str = "no index file carries the id recorded as head in the keyring";

/// Pourquoi [`Index::ouvrir`] ne rend pas d'index.
#[derive(Debug)]
pub enum ErreurIndex {
    /// Une autre instance d'Avash tient déjà le journal : celle-ci doit
    /// travailler sans enregistrer, et le dire.
    TenuParUneAutreInstance,
    /// Tout le reste (répertoire, disque, jeu de clés).
    Autre(anyhow::Error),
}

impl std::fmt::Display for ErreurIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TenuParUneAutreInstance => {
                f.write_str("le journal de session est déjà tenu par une autre instance d'Avash")
            }
            Self::Autre(e) => write!(f, "index du journal : {e:#}"),
        }
    }
}

impl std::error::Error for ErreurIndex {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::TenuParUneAutreInstance => None,
            Self::Autre(e) => Some(e.as_ref()),
        }
    }
}

impl From<anyhow::Error> for ErreurIndex {
    fn from(e: anyhow::Error) -> Self {
        Self::Autre(e)
    }
}

/// La tête de l'index rangée dans le trousseau : ce que la chaîne sur le
/// disque doit atteindre au moins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Tete {
    /// Identifiant (`index_opened`) du fichier d'index : seul repère stable,
    /// son nom changeant en tournant.
    pub(super) index: String,
    pub(super) ts: String,
    pub(super) seq: u64,
    pub(super) chain: String,
}

/// La tête rangée, si le jeu vit dans le trousseau et qu'elle s'y lit.
pub(super) fn lire_tete(provenance: Provenance) -> Option<Tete> {
    if provenance != Provenance::Trousseau {
        return None;
    }
    match crate::secrets::charger(COMPTE_TETE) {
        Ok(Some(json)) => match serde_json::from_str(&json) {
            Ok(t) => Some(t),
            Err(e) => {
                tracing::warn!("journal : tête d'index illisible dans le trousseau : {e}");
                None
            }
        },
        Ok(None) => None,
        Err(e) => {
            tracing::warn!("journal : tête d'index inaccessible : {e:#}");
            None
        }
    }
}

/// L'écart entre la tête rangée et ce que le disque a, noté par l'ouverture
/// qui va la remplacer.
#[derive(Debug, Clone)]
struct Ecart {
    index: String,
    /// Le nom de l'index trouvé, absent s'il manque.
    file: Option<String>,
    seq: u64,
    found: Option<u64>,
}

/// Ce que le prochain index doit citer : le précédent (nom, sceau final) et
/// l'écart à la tête, gardés d'une tentative de rotation à l'autre.
#[derive(Debug, Clone, Default)]
struct Lien {
    precedent: Option<(String, Option<Sceau>)>,
    ecart: Option<Ecart>,
}

/// L'écrivain de l'index scellé.
///
/// Les méthodes de notation ne font qu'empiler en mémoire ; [`Index::vider`]
/// écrit, synchronise, range la tête dans le trousseau après une clôture de
/// session, et tourne l'index s'il a atteint son seuil. Une écriture refusée
/// n'arrête rien : l'enregistrement d'une session continue sans index
/// (conception, 6.9), et la vérification le dira. [`Index::vider`] et
/// [`Index::fermer`] parlent au disque et au trousseau : jamais sur le chemin
/// d'une frappe.
pub struct Index {
    dir: PathBuf,
    provenance: Provenance,
    /// Le verrou d'instance, tenu tant que l'index vit.
    _verrou: std::fs::File,
    /// Toutes les clés du jeu, pour relire l'index précédent en tournant.
    cles: Vec<CleMaitresse>,
    /// La clé sous laquelle s'écrivent les nouveaux index.
    courante: CleMaitresse,
    ecrivain: Option<Ecrivain>,
    /// L'identifiant (`index_opened`) de l'index courant.
    id_courant: String,
    en_attente: Vec<Evenement>,
    perdus: u64,
    seuil: u64,
    /// Le sceau final de l'index clos par une rotation, tant qu'il n'est pas
    /// renommé : plus sûr que de le relire.
    fin_connue: Option<Sceau>,
    lien: Option<Lien>,
    /// Vrai jusqu'au premier index publié : seule l'ouverture confronte le
    /// disque à la tête rangée (une rotation en cours de route sait déjà).
    confronter_tete: bool,
    /// Une clôture de session attend que la tête soit rangée.
    tete_due: bool,
    /// Les index tournés déjà notés retirés par ce lancement : une note qui
    /// attend encore son vidage (disque refusé) n'est jamais écrite deux fois.
    deja_retires: HashSet<String>,
    depart: Instant,
}

impl std::fmt::Debug for Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Index")
            .field("dir", &self.dir)
            .field("ecrivain", &self.ecrivain)
            .field("en_attente", &self.en_attente.len())
            .finish_non_exhaustive()
    }
}

/// Prend le verrou d'instance (`journal.lock`, 0600).
fn verrouiller(dir: &Path) -> Result<std::fs::File, ErreurIndex> {
    let chemin = dir.join(FICHIER_VERROU);
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let f = options
        .open(&chemin)
        .with_context(|| format!("ouverture de {}", chemin.display()))?;
    match essayer_le_verrou(&f) {
        Ok(()) => Ok(f),
        Err(std::fs::TryLockError::WouldBlock) => Err(ErreurIndex::TenuParUneAutreInstance),
        // Un système de fichiers sans verrous (NFS sans gestionnaire de
        // verrous, certains partages) : mieux vaut enregistrer sans garde que
        // ne rien enregistrer.
        Err(std::fs::TryLockError::Error(e)) if verrou_impossible_ici(&e) => {
            tracing::warn!(
                "journal : verrou d'instance impossible sur ce système de fichiers, enregistrement sans garde : {e}"
            );
            Ok(f)
        }
        Err(std::fs::TryLockError::Error(e)) => Err(ErreurIndex::Autre(
            anyhow::Error::new(e).context(format!("verrou de {}", chemin.display())),
        )),
    }
}

/// Combien de fois, et à quel intervalle, un verrou occupé est réessayé avant
/// de conclure à une autre instance : une demi-seconde au plus, au lancement.
const ESSAIS_VERROU: u32 = 50;
const ATTENTE_VERROU: Duration = Duration::from_millis(10);

/// `try_lock`, réessayé brièvement tant que le verrou est occupé.
///
/// Un `flock` appartient au descripteur ouvert, et un processus enfant en
/// hérite une copie entre son `fork` et son `exec` (`O_CLOEXEC` ne la ferme
/// qu'à l'`exec`) : un index fermé puis rouvert pendant qu'un autre fil lance
/// un processus (le sidecar RDP, un `ssh`) trouvait son propre verrou encore
/// tenu, et se croyait doublé par une seconde instance. Vu en lançant la
/// suite de tests entière, où d'autres tests lancent des processus en
/// parallèle (relecture de la tâche 3, deuxième tour). Une vraie seconde
/// instance, elle, tient le verrou bien plus longtemps que ces quelques
/// millisecondes.
fn essayer_le_verrou(f: &std::fs::File) -> std::result::Result<(), std::fs::TryLockError> {
    let mut essai = 1;
    loop {
        match f.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) if essai < ESSAIS_VERROU => {
                essai += 1;
                std::thread::sleep(ATTENTE_VERROU);
            }
            autre => return autre,
        }
    }
}

/// Le système de fichiers ne sait pas verrouiller : `Unsupported`, ou
/// `ENOLCK` (NFS sans `lockd`, que Rust ne range dans aucune catégorie
/// stable). `WouldBlock`, lui, n'arrive jamais ici : il dit qu'une autre
/// instance tient le verrou.
pub(super) fn verrou_impossible_ici(e: &std::io::Error) -> bool {
    // Valeur d'`ENOLCK` : 37 sous Linux (hors MIPS, SPARC, où elle diffère et
    // tombe alors dans l'erreur générale), 77 sous macOS et les BSD.
    #[cfg(all(
        any(target_os = "linux", target_os = "android"),
        not(any(target_arch = "mips", target_arch = "mips64", target_arch = "sparc64"))
    ))]
    const ENOLCK: Option<i32> = Some(37);
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    const ENOLCK: Option<i32> = Some(77);
    #[cfg(not(any(
        all(
            any(target_os = "linux", target_os = "android"),
            not(any(target_arch = "mips", target_arch = "mips64", target_arch = "sparc64"))
        ),
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    )))]
    const ENOLCK: Option<i32> = None;
    e.kind() == std::io::ErrorKind::Unsupported || (ENOLCK.is_some() && e.raw_os_error() == ENOLCK)
}

impl Index {
    /// Ouvre l'index de ce lancement dans `dir`, la racine du journal :
    /// prend le verrou d'instance, confronte le disque à la tête rangée
    /// (trousseau seulement), tourne l'index précédent, et publie le nouveau,
    /// qui le cite. `provenance` dit si le jeu vit dans le trousseau, donc si
    /// la tête peut y être rangée.
    ///
    /// # Errors
    /// [`ErreurIndex::TenuParUneAutreInstance`] si une autre instance tient
    /// le journal ; [`ErreurIndex::Autre`] si le jeu n'a pas de clé courante,
    /// ou si le répertoire ou le fichier ne se créent pas.
    pub fn ouvrir(
        dir: &Path,
        jeu: &JeuDeCles,
        provenance: Provenance,
    ) -> Result<Index, ErreurIndex> {
        Self::ouvrir_avec_seuil(dir, jeu, provenance, SEUIL_ROTATION)
    }

    /// [`Index::ouvrir`] avec un seuil de rotation choisi (les tests).
    pub(crate) fn ouvrir_avec_seuil(
        dir: &Path,
        jeu: &JeuDeCles,
        provenance: Provenance,
        seuil: u64,
    ) -> Result<Index, ErreurIndex> {
        let courante = jeu
            .cle_courante()
            .context("jeu de clés du journal sans clé courante")?
            .clone();
        creer_repertoires(dir, dir)?;
        let verrou = verrouiller(dir)?;
        let mut index = Index {
            dir: dir.to_owned(),
            provenance,
            _verrou: verrou,
            cles: jeu.cles.clone(),
            courante,
            ecrivain: None,
            id_courant: String::new(),
            en_attente: Vec::new(),
            perdus: 0,
            seuil,
            fin_connue: None,
            lien: None,
            confronter_tete: true,
            tete_due: false,
            deja_retires: HashSet::new(),
            depart: Instant::now(),
        };
        index.demarrer()?;
        Ok(index)
    }

    /// Une session ouverte, dont le fichier est `fichier` (sous la racine).
    /// Son `ts` est la date du nom : elle seule s'y lira à la vérification.
    pub fn ouverte(&mut self, id: &str, fichier: &Path) {
        let ts = date_du_nom(fichier).map_or_else(
            || ts_iso(SystemTime::now()),
            |s| ts_iso(SystemTime::UNIX_EPOCH + Duration::from_secs(s)),
        );
        let file = relatif(&self.dir, fichier);
        self.noter(Evenement::SessionOpened {
            ts,
            id: id.to_owned(),
            file,
        });
    }

    /// Un point de scellement : les lots de la session jusqu'à `s.seq` sont
    /// sur le disque (protocole sur `Ecrivain::sceau`).
    pub fn sceller(&mut self, id: &str, s: Sceau) {
        self.noter(Evenement::Seal {
            ts: ts_iso(SystemTime::now()),
            id: id.to_owned(),
            seq: s.seq,
            chain: data_encoding::HEXLOWER.encode(&s.chain),
        });
    }

    /// Une session close, avec le sceau final que rend `Ecrivain::clore`. Le
    /// vidage suivant range la tête dans le trousseau.
    pub fn close(&mut self, id: &str, s: Sceau) {
        self.noter(Evenement::SessionClosed {
            ts: ts_iso(SystemTime::now()),
            id: id.to_owned(),
            seq: s.seq,
            chain: data_encoding::HEXLOWER.encode(&s.chain),
        });
        self.tete_due = true;
    }

    /// Une session retirée par la purge.
    pub fn purgee(&mut self, id: &str, fichier: &Path) {
        let file = relatif(&self.dir, fichier);
        self.noter(Evenement::Purged {
            ts: ts_iso(SystemTime::now()),
            id: id.to_owned(),
            file,
        });
    }

    /// Un index tourné retiré par la purge : son identifiant, son nom, et le
    /// sceau final que son suivant cite (voir [`lire_chaine`]).
    pub(super) fn index_retire(&mut self, id: &str, file: &str, seq: u64, chain: &str) {
        if !self.deja_retires.insert(format!("{file}\0{seq}\0{chain}")) {
            return;
        }
        self.noter(Evenement::IndexPurged {
            ts: ts_iso(SystemTime::now()),
            id: id.to_owned(),
            file: file.to_owned(),
            seq,
            chain: chain.to_owned(),
        });
    }

    /// Écrit ce qui attend, le synchronise, range la tête si une session
    /// s'est close, et tourne l'index s'il a atteint son seuil. Sans écrivain
    /// (rotation interrompue), en recrée un d'abord.
    ///
    /// # Errors
    /// Écriture, synchronisation ou rotation refusée ; les événements restent
    /// en attente pour le vidage suivant.
    pub fn vider(&mut self) -> Result<()> {
        if self.ecrivain.is_none() {
            self.demarrer()?;
        }
        let Some(e) = self.ecrivain.as_mut() else {
            bail!("index du journal sans écrivain");
        };
        for ev in self.en_attente.drain(..) {
            e.noter(ev);
        }
        if self.perdus > 0 {
            e.noter(Evenement::Note {
                t: millis_depuis(self.depart),
                text: format!("{} index events lost", self.perdus),
            });
            self.perdus = 0;
        }
        e.vider()?;
        e.synchroniser()?;
        let sceau = e.sceau();
        let taille = std::fs::metadata(e.chemin()).map_or(0, |m| m.len());
        // Les notes `index_purged` sont sur le disque : une note jetée par
        // l'écrivain (plafond atteint) pourra donc être réécrite.
        self.deja_retires.clear();
        if std::mem::take(&mut self.tete_due) {
            self.ranger_tete(sceau);
        }
        if taille >= self.seuil {
            self.tourner()?;
        }
        Ok(())
    }

    /// Arrêt propre : vide l'index, le clôt (`end`) et range sa tête finale
    /// dans le trousseau. Le verrou d'instance est rendu au retour.
    ///
    /// # Errors
    /// Écriture ou clôture refusée : l'index reste lisible jusqu'à son
    /// dernier lot complet, et la tête rangée avant reste valable.
    pub fn fermer(mut self) -> Result<()> {
        self.vider()?;
        if let Some(e) = self.ecrivain.take() {
            let fin = e.clore("shutdown")?;
            self.ranger_tete(fin.sceau);
        }
        Ok(())
    }

    fn noter(&mut self, e: Evenement) {
        if let Some(ecrivain) = self.ecrivain.as_mut() {
            ecrivain.noter(e);
        } else if self.en_attente.len() < PLAFOND_ATTENTE {
            self.en_attente.push(e);
        } else {
            self.perdus += 1;
        }
    }

    /// Range dans le trousseau la tête de l'index courant, à `sceau` (déjà
    /// synchronisé). Sans trousseau, rien. Un refus n'arrête rien : la tête
    /// précédente reste, plus ancienne mais vraie.
    fn ranger_tete(&self, sceau: Sceau) {
        if self.provenance != Provenance::Trousseau || self.id_courant.is_empty() {
            return;
        }
        let tete = Tete {
            index: self.id_courant.clone(),
            ts: ts_iso(SystemTime::now()),
            seq: sceau.seq,
            chain: data_encoding::HEXLOWER.encode(&sceau.chain),
        };
        let resultat = serde_json::to_string(&tete)
            .map_err(anyhow::Error::new)
            .and_then(|json| crate::secrets::save(COMPTE_TETE, &json));
        if let Err(e) = resultat {
            tracing::warn!("journal : tête d'index non rangée dans le trousseau : {e:#}");
        }
    }

    /// Clôt l'index courant (`end`) et en commence un autre.
    fn tourner(&mut self) -> Result<()> {
        if let Some(e) = self.ecrivain.take() {
            // Une clôture refusée laisse un index lisible jusqu'à son dernier
            // lot complet : il sera relu pour son sceau en le renommant.
            self.fin_connue = match e.clore("rotated") {
                Ok(fin) => Some(fin.sceau),
                Err(err) => {
                    tracing::warn!("clôture de l'index du journal : {err:#}");
                    None
                }
            };
        }
        self.demarrer()
    }

    /// Ce que le prochain index citera : tourne l'index courant s'il existe,
    /// retrouve le précédent sinon, et, à l'ouverture, confronte le disque à
    /// la tête rangée.
    fn preparer_lien(&mut self) -> Result<Lien> {
        let tete = if self.confronter_tete {
            lire_tete(self.provenance)
        } else {
            None
        };
        let courant = self.dir.join(NOM_INDEX);
        let mut tous: Option<BTreeMap<String, Lu>> = None;
        // Le précédent, et ce qu'on en a relu : (identifiant, sceau sur le disque).
        let mut relu: Option<(Option<String>, Sceau)> = None;
        let precedent = if std::fs::symlink_metadata(&courant).is_ok() {
            let nom = ranger(&self.dir, &courant)?;
            let lu = lire_index_nomme(&self.dir, &nom, &self.cles, false).ok();
            relu = lu.as_ref().map(|l| (l.id.clone(), l.sceau));
            let sceau = self.fin_connue.take().or(lu.map(|l| l.sceau));
            Some((nom, sceau))
        } else {
            // Pas d'index courant : premier lancement, plantage entre le
            // renommage et la publication du suivant, ou index supprimé (que
            // la vérification signalera). La tête de la chaîne restante la
            // reprend.
            self.fin_connue = None;
            let fichiers = lire_tous(&self.dir, &self.cles, false);
            let choix = tete_probable(&fichiers, tete.as_ref());
            let precedent = choix.map(|nom| {
                let lu = fichiers.get(&nom).and_then(|l| l.as_ref().ok());
                relu = lu.map(|l| (l.id.clone(), l.sceau));
                (nom, lu.map(|l| l.sceau))
            });
            tous = Some(fichiers);
            precedent
        };
        let ecart = tete.and_then(|t| {
            let trouve = match &relu {
                Some((Some(id), sceau)) if *id == t.index => {
                    precedent.as_ref().map(|(n, _)| (n.clone(), sceau.seq))
                }
                _ => {
                    let fichiers =
                        tous.get_or_insert_with(|| lire_tous(&self.dir, &self.cles, false));
                    chercher_index(fichiers, &t.index)
                }
            };
            match trouve {
                Some((_, seq)) if seq >= t.seq => None,
                Some((nom, seq)) => Some(Ecart {
                    index: t.index,
                    file: Some(nom),
                    seq: t.seq,
                    found: Some(seq),
                }),
                None => Some(Ecart {
                    index: t.index,
                    file: None,
                    seq: t.seq,
                    found: None,
                }),
            }
        });
        if let Some(e) = &ecart {
            tracing::warn!(
                "journal : l'index {} ({:?}) n'atteint plus la tête rangée dans le trousseau (lot {}, trouvé {:?})",
                e.index,
                e.file,
                e.seq,
                e.found
            );
        }
        Ok(Lien { precedent, ecart })
    }

    /// Tourne l'index courant s'il existe, puis publie le nouveau, qui cite
    /// le précédent en premier événement.
    ///
    /// Le nouvel index naît sous un nom temporaire (`index.avj.tmp-*`, que
    /// rien ne relit) et ne devient `index.avj` qu'une fois son
    /// `index_opened` écrit et synchronisé : un plantage entre les deux ne
    /// laisse pas un index vide en tête, qui aurait coupé la chaîne (le
    /// lancement suivant l'aurait tourné sans rien à citer, et tous les index
    /// d'avant seraient apparus « hors de la chaîne »).
    fn demarrer(&mut self) -> Result<()> {
        if self.lien.is_none() {
            self.lien = Some(self.preparer_lien()?);
        }
        let courant = self.dir.join(NOM_INDEX);
        let tmp = self
            .dir
            .join(format!("{NOM_INDEX}.tmp-{:016x}", rand::random::<u64>()));
        let id = data_encoding::HEXLOWER.encode(&rand::random::<[u8; 16]>());
        let lien = self.lien.clone().unwrap_or_default();
        let publie = (|| -> Result<Ecrivain> {
            let mut e = Ecrivain::creer_index(&tmp, &self.courante)?;
            let (previous, sceau) = lien
                .precedent
                .clone()
                .map_or((None, None), |(n, s)| (Some(n), s));
            e.noter(Evenement::IndexOpened {
                ts: ts_iso(SystemTime::now()),
                index: id.clone(),
                previous,
                seq: sceau.map(|s| s.seq),
                chain: sceau.map(|s| data_encoding::HEXLOWER.encode(&s.chain)),
            });
            if let Some(ec) = &lien.ecart {
                e.noter(Evenement::HeadMismatch {
                    ts: ts_iso(SystemTime::now()),
                    index: ec.index.clone(),
                    file: ec.file.clone(),
                    seq: ec.seq,
                    found: ec.found,
                });
            }
            e.vider()?;
            e.synchroniser()?;
            if !deplacer_sans_ecraser(&tmp, &courant)? {
                bail!(
                    "{} est apparu pendant la rotation : une autre instance d'Avash écrit-elle ce journal ?",
                    courant.display()
                );
            }
            e.renomme(courant.clone());
            Ok(e)
        })();
        match publie {
            Ok(e) => {
                synchroniser_repertoire(&self.dir);
                let sceau = e.sceau();
                self.ecrivain = Some(e);
                self.id_courant = id;
                self.lien = None;
                self.confronter_tete = false;
                self.ranger_tete(sceau);
                Ok(())
            }
            Err(err) => {
                let _ = std::fs::remove_file(&tmp);
                Err(err)
            }
        }
    }
}

/// Déplace `de` en `vers` sans jamais écraser : `false` si `vers` existe
/// déjà. Un lien physique échoue sur un nom pris, là où `rename` remplacerait
/// un index (donc tout ce qu'il notait).
fn deplacer_sans_ecraser(de: &Path, vers: &Path) -> Result<bool> {
    match std::fs::hard_link(de, vers) {
        Ok(()) => {
            std::fs::remove_file(de).with_context(|| format!("retrait de {}", de.display()))?;
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(_) => {
            // Système de fichiers sans liens physiques (FAT, certains
            // partages) : renommage, une fois la cible vue libre. Le verrou
            // d'instance garantit qu'Avash seul écrit ici.
            if std::fs::symlink_metadata(vers).is_ok() {
                return Ok(false);
            }
            std::fs::rename(de, vers)
                .with_context(|| format!("renommage de {} en {}", de.display(), vers.display()))?;
            Ok(true)
        }
    }
}

/// Renomme l'index courant en `index-AAAAMMJJ.avj` (date du jour, UTC), ou
/// `index-AAAAMMJJ-N.avj` si le nom est pris, sans jamais écraser.
fn ranger(dir: &Path, courant: &Path) -> Result<String> {
    let secondes = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let jour = crate::enregistrement::horodatage(secondes)[..8].to_owned();
    for n in 1..=10_000u32 {
        let nom = if n == 1 {
            format!("index-{jour}.avj")
        } else {
            format!("index-{jour}-{n}.avj")
        };
        if deplacer_sans_ecraser(courant, &dir.join(&nom))? {
            synchroniser_repertoire(dir);
            return Ok(nom);
        }
    }
    bail!("plus de nom libre pour tourner l'index du journal aujourd'hui")
}

/// Un nom d'index tourné, tel qu'un `index_opened` peut le citer : un nom
/// simple à la racine, jamais un chemin.
fn est_nom_tourne(nom: &str) -> bool {
    nom.len() <= 64
        && nom.starts_with("index-")
        && Path::new(nom).extension().is_some_and(|x| x == "avj")
        && !nom.contains(['/', '\\', ':'])
}

/// L'ordre de rotation qu'un nom `index-AAAAMMJJ[-N].avj` porte : la date,
/// puis le rang **numérique** (`-10` après `-9`, que l'ordre des chaînes
/// inversait). Un nom hors de cette forme passe avant tous les autres.
pub(super) fn ordre_du_nom(nom: &str) -> (String, u32) {
    let coeur = nom
        .strip_prefix("index-")
        .and_then(|n| n.strip_suffix(".avj"))
        .unwrap_or("");
    let (date, rang) = coeur.split_once('-').unwrap_or((coeur, "1"));
    if date.len() != 8 || !date.bytes().all(|c| c.is_ascii_digit()) {
        return (String::new(), 0);
    }
    (date.to_owned(), rang.parse().unwrap_or(0))
}

/// Les index tournés présents à la racine.
fn tournes(dir: &Path) -> Vec<String> {
    let Ok(lecture) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    lecture
        .filter_map(std::result::Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| est_nom_tourne(n))
        .collect()
}

/// Relit un fichier d'index (identifiant de session nul).
///
/// # Errors
/// Fichier illisible, pas un journal, clé absente du jeu.
pub fn relire_index(chemin: &Path, cles: &[CleMaitresse]) -> Result<Relecture> {
    format::relire_index(chemin, cles)
}

/// Un fichier d'index relu, ou la raison pour laquelle il ne se relit pas.
type Lu = std::result::Result<LuIndex, String>;

/// Un index tourné que la purge a retiré, tel qu'un index plus récent l'a
/// noté (`index_purged`).
#[derive(Debug, Clone)]
struct IndexRetire {
    file: String,
    seq: u64,
    chain: String,
}

/// Ce qu'un fichier d'index dit de lui-même.
///
/// Ses événements ne sont gardés que sur demande ([`lire_evenements`]) : la
/// vérification et la purge n'en tirent que ce résumé, fichier par fichier,
/// et ne tiennent jamais toute la chaîne en mémoire (revue finale de la
/// phase 1 : un `Vec` de tous les événements de tous les index, relu à
/// chaque purge et à chaque vérification, grossissait sans fin).
struct LuIndex {
    etat: Etat,
    /// Son identifiant, de son `index_opened`.
    id: Option<String>,
    /// Le précédent qu'il cite : nom, et sceau final noté.
    precedent: Option<(String, Option<u64>, Option<String>)>,
    sceau: Sceau,
    /// Ce qu'il sait des sessions, dans son ordre.
    registre: HashMap<String, Trace>,
    /// Ses `head_mismatch` : identifiant cherché, fichier trouvé.
    ecarts: Vec<(String, Option<String>)>,
    /// Ses `index_purged`.
    retires: Vec<IndexRetire>,
    /// Ses événements, seulement si l'appelant les a demandés.
    evenements: Vec<Evenement>,
}

fn lire_index_nomme(dir: &Path, nom: &str, cles: &[CleMaitresse], garder: bool) -> Lu {
    let mut r = relire_index(&dir.join(nom), cles).map_err(|e| format!("unreadable: {e:#}"))?;
    let evenements = std::mem::take(&mut r.evenements);
    let (id, precedent) = match evenements.first() {
        Some(Evenement::IndexOpened {
            index,
            previous,
            seq,
            chain,
            ..
        }) => (
            Some(index.clone()),
            previous.clone().map(|p| (p, *seq, chain.clone())),
        ),
        _ => (None, None),
    };
    let mut registre = HashMap::new();
    let mut ecarts = Vec::new();
    let mut retires = Vec::new();
    for e in &evenements {
        noter_au_registre(&mut registre, e);
        match e {
            Evenement::HeadMismatch { index, file, .. } => {
                ecarts.push((index.clone(), file.clone()));
            }
            Evenement::IndexPurged {
                file, seq, chain, ..
            } => retires.push(IndexRetire {
                file: file.clone(),
                seq: *seq,
                chain: chain.clone(),
            }),
            _ => {}
        }
    }
    Ok(LuIndex {
        etat: r.etat.clone(),
        id,
        precedent,
        sceau: r.dernier_sceau,
        registre,
        ecarts,
        retires,
        evenements: if garder { evenements } else { Vec::new() },
    })
}

/// Tous les fichiers d'index de la racine (le courant et les tournés), relus
/// (événements gardés si `garder`).
fn lire_tous(dir: &Path, cles: &[CleMaitresse], garder: bool) -> BTreeMap<String, Lu> {
    let mut noms = tournes(dir);
    if std::fs::symlink_metadata(dir.join(NOM_INDEX)).is_ok() {
        noms.push(NOM_INDEX.to_owned());
    }
    noms.into_iter()
        .map(|n| {
            let lu = lire_index_nomme(dir, &n, cles, garder);
            (n, lu)
        })
        .collect()
}

/// Le fichier d'index qui porte l'identifiant `id`, et son sceau sur le disque.
fn chercher_index(fichiers: &BTreeMap<String, Lu>, id: &str) -> Option<(String, u64)> {
    fichiers.iter().find_map(|(nom, lu)| {
        let lu = lu.as_ref().ok()?;
        (lu.id.as_deref() == Some(id)).then(|| (nom.clone(), lu.sceau.seq))
    })
}

/// La tête de la chaîne quand `index.avj` manque : l'index que nomme la tête
/// du trousseau s'il est là ; sinon un index tourné qu'aucun autre ne cite
/// (le dernier dans l'ordre des rotations s'il y en a plusieurs) ; à défaut,
/// le dernier dans cet ordre. Ni l'heure de modification ni l'ordre des
/// chaînes : `-10` passait avant `-9`.
fn tete_probable(fichiers: &BTreeMap<String, Lu>, tete: Option<&Tete>) -> Option<String> {
    if let Some(t) = tete {
        if let Some((nom, _)) = chercher_index(fichiers, &t.index) {
            if nom != NOM_INDEX {
                return Some(nom);
            }
        }
    }
    let cites: HashSet<&str> = fichiers
        .values()
        .filter_map(|lu| {
            lu.as_ref()
                .ok()?
                .precedent
                .as_ref()
                .map(|(n, _, _)| n.as_str())
        })
        .collect();
    let tournes = || fichiers.keys().filter(|n| n.as_str() != NOM_INDEX);
    tournes()
        .filter(|n| !cites.contains(n.as_str()))
        .max_by_key(|n| ordre_du_nom(n))
        .or_else(|| tournes().max_by_key(|n| ordre_du_nom(n)))
        .cloned()
}

/// Un fichier d'index de la chaîne, tel que la purge en a besoin pour juger
/// s'il peut partir.
#[derive(Debug)]
pub(super) struct Maillon {
    pub(super) nom: String,
    pub(super) id: Option<String>,
    /// Le sceau final que son suivant a noté en le citant, s'il l'a noté en
    /// entier (et qu'il concorde avec le disque : sinon la chaîne a un
    /// problème).
    pub(super) sceau_cite: Option<(u64, String)>,
    /// Il porte un `head_mismatch` : une alerte qui ne doit jamais partir
    /// avec lui.
    pub(super) ecarts: bool,
    /// Les sessions qu'il a vues s'ouvrir : identifiant et fichier relatif.
    pub(super) sessions: Vec<(String, String)>,
}

/// La chaîne des index relue, et ce qui n'y va pas (fichiers d'index
/// manquants, altérés, hors de la chaîne, en retard sur la tête).
pub(super) struct Chaine {
    /// Les événements de la chaîne, du plus ancien au courant, puis ceux des
    /// index lisibles hors de la chaîne ; vide si l'appelant ne les a pas
    /// demandés.
    evenements: Vec<Evenement>,
    /// Ce que l'index sait de chaque session, tiré des mêmes fichiers dans le
    /// même ordre : une chaîne rompue ne doit pas rendre inconnues toutes les
    /// sessions d'avant (relecture de la tâche 3).
    pub(super) registre: HashMap<String, Trace>,
    pub(super) problemes: Vec<EtatSession>,
    /// Les index de la chaîne, du plus ancien au courant.
    pub(super) maillons: Vec<Maillon>,
    /// Les index notés retirés (`index_purged`, nom et sceau concordants)
    /// mais encore sur le disque, tous ceux d'un même élagage, reconnus en
    /// remontant depuis le lien où la chaîne s'arrête tant que chacun se
    /// relit sous la clé, sans altération, au sceau de sa note (voir
    /// `reconnaitre_les_restes`) : effacement refusé (antivirus ou indexeur
    /// sous Windows), plantage entre la note et l'effacement, ou note écrite
    /// par un vidage ultérieur. Ni alerte ni nouvelle note : la purge suivante
    /// réessaie de les effacer. Un fichier remis altéré n'est pas reconnu, et
    /// se signale « not in index chain ».
    pub(super) restes: Vec<String>,
    /// L'identifiant de l'index que nomme la tête du trousseau, si elle a été
    /// lue : jamais élagué.
    pub(super) tete_index: Option<String>,
}

fn probleme(chemin: PathBuf, raison: impl Into<String>) -> EtatSession {
    let meta = std::fs::symlink_metadata(&chemin).ok();
    EtatSession {
        id: ID_INDEX.to_owned(),
        ouverture: meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .unwrap_or(SystemTime::UNIX_EPOCH),
        octets: meta.map_or(0, |m| m.len()),
        fichier: chemin,
        etat: Etat::Alteree(raison.into()),
    }
}

/// Le sceau final d'un index tel que son suivant l'a noté (`seq`, `chain`).
type SceauNote = (Option<u64>, Option<String>);

/// Remonte la chaîne des index depuis le courant, en suivant les
/// `index_opened`, et confronte le tout à la tête rangée. `garder` : rendre
/// aussi les événements (sinon seuls le registre et les maillons).
///
/// Un index cité qui manque arrête la chaîne sans alerte **seulement** si un
/// index plus récent (déjà relu en remontant) a noté son retrait par la
/// purge (`index_purged`) avec le sceau même que son suivant cite : les deux
/// sont authentifiés sous la clé, quelqu'un qui ne la détient pas ne peut ni
/// forger la note, ni la faire concorder avec un autre fichier. Toute autre
/// lacune reste « missing ».
pub(super) fn lire_chaine(
    dir: &Path,
    cles: &[CleMaitresse],
    tete: Option<&Tete>,
    garder: bool,
) -> Chaine {
    let mut fichiers = lire_tous(dir, cles, garder);
    let mut problemes = Vec::new();
    let ids: HashMap<String, (String, u64)> = fichiers
        .iter()
        .filter_map(|(nom, lu)| {
            let lu = lu.as_ref().ok()?;
            Some((lu.id.clone()?, (nom.clone(), lu.sceau.seq)))
        })
        .collect();
    let (morceaux, vus, restes) = remonter(dir, &mut fichiers, tete, &mut problemes);
    let mut registre: HashMap<String, Trace> = HashMap::new();
    let mut evenements = Vec::new();
    let mut ecarts = Vec::new();
    let mut maillons = Vec::with_capacity(morceaux.len());
    for Morceau { nom, lu, cite } in morceaux.into_iter().rev() {
        let LuIndex {
            id,
            registre: r,
            ecarts: e,
            evenements: ev,
            ..
        } = lu;
        let sessions = r
            .iter()
            .filter_map(|(id, t)| t.ouverte.as_ref().map(|(_, f)| (id.clone(), f.clone())))
            .collect();
        maillons.push(Maillon {
            nom,
            id,
            sceau_cite: cite,
            ecarts: !e.is_empty(),
            sessions,
        });
        fusionner(&mut registre, r);
        evenements.extend(ev);
        ecarts.extend(e);
    }
    for (nom, lu) in fichiers {
        if vus.contains(&nom) {
            continue;
        }
        problemes.push(probleme(dir.join(&nom), "not in index chain"));
        if let Ok(lu) = lu {
            fusionner(&mut registre, lu.registre);
            evenements.extend(lu.evenements);
            ecarts.extend(lu.ecarts);
        }
    }
    // Les écarts notés par une ouverture, et la tête rangée confrontée au
    // disque d'aujourd'hui.
    // Un index introuvable n'a pas de fichier à montrer : l'alerte désigne la
    // racine du journal et cite l'identifiant cherché.
    let introuvable = |id: &str| probleme(dir.to_owned(), format!("{TETE_INTROUVABLE} ({id})"));
    for (index, file) in &ecarts {
        problemes.push(match file {
            Some(f) => probleme(dir.join(f), PLUS_COURT_QUE_LA_TETE),
            None => introuvable(index),
        });
    }
    if let Some(t) = tete {
        match ids.get(&t.index) {
            Some((_, seq)) if *seq >= t.seq => {}
            Some((nom, _)) => problemes.push(probleme(dir.join(nom), PLUS_COURT_QUE_LA_TETE)),
            None => problemes.push(introuvable(&t.index)),
        }
    }
    Chaine {
        evenements,
        registre,
        problemes,
        maillons,
        restes,
        tete_index: tete.map(|t| t.index.clone()),
    }
}

/// `nom`, cité au sceau `cite`, est-il noté retiré (`index_purged` au même
/// nom et au même sceau) ?
fn est_note_retire(retires: &[IndexRetire], nom: &str, cite: Option<&(u64, String)>) -> bool {
    cite.is_some_and(|(seq, chain)| {
        retires
            .iter()
            .any(|r| r.file == nom && r.seq == *seq && r.chain == *chain)
    })
}

/// La chaîne s'arrête sur `nom`, noté retiré au sceau `cite` : chacun des
/// index notés retirés mais encore sur le disque est reconnu, en remontant
/// tant que le précédent est lui aussi noté retiré au sceau cité.
///
/// Un fichier n'est reconnu que s'il se relit sous le jeu de clés, sans
/// altération, et que son sceau final est celui de la note : c'est alors bien
/// l'index retiré (effacement refusé par un antivirus ou un indexeur sous
/// Windows, plantage entre la note et l'effacement, note écrite par un vidage
/// ultérieur), compté comme vu, sans alerte, et la purge suivante réessaie
/// de l'effacer (`Chaine::restes`). Revue ciblée de la vague finale : un
/// élagage retire plusieurs index d'un coup, et seul le plus récent était
/// reconnu ; les plus anciens se lisaient « not in index chain » pour
/// toujours et suspendaient l'élagage. Un fichier absent arrête la
/// remontée (il est parti) ; un fichier altéré ou d'un autre sceau aussi, et
/// il reste hors de la chaîne, donc signalé. Un fichier du même nom mais d'un
/// autre sceau (un nom repris par une rotation suivante) a déjà été relu
/// depuis son propre suivant.
fn reconnaitre_les_restes(
    fichiers: &mut BTreeMap<String, Lu>,
    retires: &[IndexRetire],
    vus: &mut HashSet<String>,
    restes: &mut Vec<String>,
    mut nom: String,
    mut cite: Option<(u64, String)>,
) {
    while est_note_retire(retires, &nom, cite.as_ref()) {
        let Some((seq, chain)) = cite.take() else {
            return;
        };
        let precedent = match fichiers.get(&nom) {
            Some(Ok(lu))
                if !matches!(lu.etat, Etat::Alteree(_))
                    && lu.sceau.seq == seq
                    && data_encoding::HEXLOWER.encode(&lu.sceau.chain) == chain =>
            {
                lu.precedent.clone()
            }
            _ => return,
        };
        if !vus.insert(nom.clone()) {
            return;
        }
        fichiers.remove(&nom);
        restes.push(nom);
        match precedent {
            Some((p, Some(s), Some(c))) if est_nom_tourne(&p) => {
                nom = p;
                cite = Some((s, c));
            }
            _ => return,
        }
    }
}

/// Un index relu en remontant la chaîne, avec le sceau final que son suivant
/// cite (en entier : `seq` et `chain`).
struct Morceau {
    nom: String,
    lu: LuIndex,
    cite: Option<(u64, String)>,
}

/// Remonte la chaîne depuis le courant (ou la tête probable) en suivant les
/// `index_opened`, retire de `fichiers` ce qu'elle visite, note ses
/// problèmes ; rend les index visités, du courant au plus ancien, leurs
/// noms, et les index notés retirés mais encore présents (voir
/// [`Chaine::restes`]).
fn remonter(
    dir: &Path,
    fichiers: &mut BTreeMap<String, Lu>,
    tete: Option<&Tete>,
    problemes: &mut Vec<EtatSession>,
) -> (Vec<Morceau>, HashSet<String>, Vec<String>) {
    let mut morceaux = Vec::new();
    let mut restes = Vec::new();
    let mut retires: Vec<IndexRetire> = Vec::new();
    let mut vus: HashSet<String> = HashSet::new();
    let mut suivant: Option<(String, Option<SceauNote>)> = if fichiers.contains_key(NOM_INDEX) {
        Some((NOM_INDEX.to_owned(), None))
    } else {
        let t = tete_probable(fichiers, tete);
        if t.is_some() || tete.is_some() {
            problemes.push(probleme(dir.join(NOM_INDEX), "missing"));
        }
        t.map(|n| (n, None))
    };
    while let Some((nom, attendu)) = suivant.take() {
        let chemin = dir.join(&nom);
        let cite = match &attendu {
            Some((Some(seq), Some(chain))) => Some((*seq, chain.clone())),
            _ => None,
        };
        // Retiré par la purge, au sceau même que son suivant cite : la chaîne
        // s'arrête là. Vu avant le fichier du même nom, qui peut exister : un
        // index tourné plus tard le même jour reprend le premier nom libre,
        // et il est relu depuis son propre suivant (sans quoi la chaîne se
        // lisait « index chain loops », vu en écrivant les tests de
        // l'élagage).
        if est_note_retire(&retires, &nom, cite.as_ref()) {
            reconnaitre_les_restes(fichiers, &retires, &mut vus, &mut restes, nom, cite);
            break;
        }
        if !vus.insert(nom.clone()) {
            problemes.push(probleme(chemin, "index chain loops"));
            break;
        }
        let lu = match fichiers.remove(&nom) {
            None => {
                problemes.push(probleme(chemin, "missing"));
                break;
            }
            Some(Err(raison)) => {
                problemes.push(probleme(chemin, raison));
                break;
            }
            Some(Ok(lu)) => lu,
        };
        if let Etat::Alteree(raison) = &lu.etat {
            problemes.push(probleme(chemin.clone(), raison.clone()));
        } else if let Some((seq, chain)) = attendu {
            // Le suivant a noté le sceau final de celui-ci en tournant : un
            // index tourné raccourci (ou rallongé) depuis ne le redonne plus.
            let hex = data_encoding::HEXLOWER.encode(&lu.sceau.chain);
            if seq.is_some_and(|s| s != lu.sceau.seq) || chain.is_some_and(|c| c != hex) {
                problemes.push(probleme(
                    chemin.clone(),
                    "does not match the seal recorded by the next index",
                ));
            }
        }
        retires.extend(lu.retires.iter().cloned());
        suivant = match &lu.precedent {
            Some((p, seq, chain)) if est_nom_tourne(p) => {
                Some((p.clone(), Some((*seq, chain.clone()))))
            }
            Some(_) => {
                problemes.push(probleme(chemin, "invalid previous index name"));
                None
            }
            None => None,
        };
        morceaux.push(Morceau { nom, lu, cite });
    }
    (morceaux, vus, restes)
}

/// Tous les événements d'index : la chaîne du plus ancien au courant, puis
/// les index lisibles hors de la chaîne ([`verifier`] signale ce qui manque).
/// Tout est en mémoire à la fois : pour les tests et les outils, jamais pour
/// la purge ni la vérification, qui ne gardent que le registre.
///
/// # Errors
/// Aucune aujourd'hui ; le type laisse la place à une lecture qui échoue.
pub fn lire_evenements(dir: &Path, cles: &[CleMaitresse]) -> Result<Vec<Evenement>> {
    Ok(lire_chaine(dir, cles, None, true).evenements)
}

/// Ce que l'index sait d'une session.
#[derive(Debug, Default, Clone)]
pub(super) struct Trace {
    /// De `session_opened` : la date d'ouverture (secondes, `None` si son
    /// `ts` ne se lit pas) et le fichier relatif.
    pub(super) ouverte: Option<(Option<u64>, String)>,
    /// Le plus avancé des sceaux notés (`seal` et `session_closed`).
    pub(super) sceau: Option<(u64, String)>,
    /// De `session_closed` : la date de clôture (secondes), la plus tardive
    /// notée. Sert à écarter une session sans la déchiffrer.
    pub(super) fermee: Option<u64>,
    pub(super) purgee: bool,
}

/// Ajoute un événement d'index au registre : la première ouverture notée, le
/// sceau le plus avancé (le dernier noté à égalité), la purge.
fn noter_au_registre(r: &mut HashMap<String, Trace>, e: &Evenement) {
    match e {
        Evenement::SessionOpened { ts, id, file } => {
            let t = r.entry(id.clone()).or_default();
            if t.ouverte.is_none() {
                t.ouverte = Some((secondes_iso(ts), file.clone()));
            }
        }
        Evenement::Seal { id, seq, chain, .. }
        | Evenement::SessionClosed { id, seq, chain, .. } => {
            let t = r.entry(id.clone()).or_default();
            if t.sceau.as_ref().is_none_or(|(s, _)| seq >= s) {
                t.sceau = Some((*seq, chain.clone()));
            }
            if let Evenement::SessionClosed { ts, .. } = e {
                if let Some(f) = secondes_iso(ts) {
                    t.fermee = Some(t.fermee.map_or(f, |g| g.max(f)));
                }
            }
        }
        Evenement::Purged { id, .. } => r.entry(id.clone()).or_default().purgee = true,
        _ => {}
    }
}

/// Le registre tiré d'une suite d'événements d'index (tests).
#[cfg(test)]
pub(super) fn registre(evenements: &[Evenement]) -> HashMap<String, Trace> {
    let mut r = HashMap::new();
    for e in evenements {
        noter_au_registre(&mut r, e);
    }
    r
}

/// Verse dans `ancien` le registre d'un index plus récent : mêmes règles que
/// [`noter_au_registre`], comme si ses événements suivaient.
fn fusionner(ancien: &mut HashMap<String, Trace>, recent: HashMap<String, Trace>) {
    for (id, t) in recent {
        let a = ancien.entry(id).or_default();
        if a.ouverte.is_none() {
            a.ouverte = t.ouverte;
        }
        if let Some((seq, chain)) = t.sceau {
            if a.sceau.as_ref().is_none_or(|(s, _)| seq >= *s) {
                a.sceau = Some((seq, chain));
            }
        }
        a.purgee |= t.purgee;
        if let Some(f) = t.fermee {
            a.fermee = Some(a.fermee.map_or(f, |g| g.max(f)));
        }
    }
}

/// La chaîne des index, telle que la purge la juge : registre, maillons et
/// problèmes, sans les événements.
///
/// La tête du trousseau est lue et confrontée comme à la vérification :
/// l'index qu'elle nomme n'est jamais élagué, et une chaîne en deçà d'elle a
/// un problème, qui suspend tout élagage.
pub(super) fn chaine_du_journal(dir: &Path, index: &Index) -> Chaine {
    let tete = lire_tete(index.provenance);
    lire_chaine(dir, &index.cles, tete.as_ref(), false)
}
/// L'état d'un fichier du journal à la vérification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtatSession {
    /// Identifiant de session (hexadécimal) ; [`ID_INDEX`] pour un fichier
    /// d'index en défaut, vide pour un `.avj` au nom inattendu.
    pub id: String,
    pub fichier: PathBuf,
    /// L'ouverture notée par l'index, à défaut la date du nom.
    pub ouverture: SystemTime,
    pub etat: Etat,
    pub octets: u64,
}

/// `chemin` relatif à `dir`, séparé par `/` quel que soit le système : la
/// forme du champ `file` de l'index.
pub(super) fn relatif(dir: &Path, chemin: &Path) -> String {
    match chemin.strip_prefix(dir) {
        Ok(r) => r
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => chemin.to_string_lossy().into_owned(),
    }
}

/// La date (secondes, UTC) et l'identifiant d'un nom de session
/// `AAAAMMJJ-HHMMSS-<id>.avj`.
pub(super) fn analyser_nom(chemin: &Path) -> Option<(u64, &str)> {
    let id = id_du_nom(chemin)?;
    let nom = chemin.file_name()?.to_str()?;
    let date = nom.get(..15)?;
    (nom.len() == 15 + 1 + 32 + 4).then_some(())?;
    Some((secondes_horodatage(date)?, id))
}

fn date_du_nom(chemin: &Path) -> Option<u64> {
    analyser_nom(chemin).map(|(s, _)| s)
}

/// Les `.avj` de session sous `dir` : tous, à toute profondeur, sauf les
/// fichiers d'index de la racine. `keys.avk`, ses temporaires et
/// `journal.yaml` ne sont pas des `.avj` ; les liens symboliques ne sont pas
/// suivis.
///
/// # Errors
/// La racine illisible (absente : aucune session).
pub(super) fn fichiers_de_session(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut pile = vec![dir.to_owned()];
    let mut trouves = Vec::new();
    while let Some(rep) = pile.pop() {
        let lecture = match std::fs::read_dir(&rep) {
            Ok(l) => l,
            Err(e) if rep == dir && e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Vec::new());
            }
            Err(e) if rep == dir => {
                return Err(anyhow::Error::new(e).context(format!("lecture de {}", dir.display())));
            }
            Err(e) => {
                tracing::warn!("journal : {} illisible : {e}", rep.display());
                continue;
            }
        };
        for entree in lecture.filter_map(std::result::Result::ok) {
            let Ok(genre) = entree.file_type() else {
                continue;
            };
            let chemin = entree.path();
            if genre.is_dir() {
                pile.push(chemin);
            } else if genre.is_file()
                && chemin.extension().is_some_and(|x| x == "avj")
                && !(rep == dir && est_nom_d_index(&entree.file_name().to_string_lossy()))
            {
                trouves.push(chemin);
            }
        }
    }
    Ok(trouves)
}

/// Le nombre de fichiers de session sous `dir` (index exclus), pour les
/// Paramètres : un simple compte sur le disque, sans rien relire ni
/// déchiffrer. Une racine illisible compte pour zéro.
#[must_use]
pub fn nombre_de_sessions(dir: &Path) -> u64 {
    fichiers_de_session(dir).map_or(0, |f| f.len() as u64)
}

fn est_nom_d_index(nom: &str) -> bool {
    nom == NOM_INDEX || est_nom_tourne(nom)
}

/// Vérifie tout le journal : chaque session présente contre l'index, chaque
/// session notée contre le disque, la chaîne des index elle-même et, quand
/// le jeu vit dans le trousseau (`provenance`), la tête qui y est rangée.
///
/// Une session de l'index dont le fichier manque (et non purgée) est
/// « altérée » (`missing`) ; un fichier plus court que son dernier sceau
/// aussi (`shorter than last seal`), comme un fichier absent de l'index (`not
/// in index`) ou dont le nom ne concorde plus avec l'ouverture notée
/// (`renamed`). Un fichier d'index n'apparaît que s'il est en défaut, sous
/// l'identifiant [`ID_INDEX`] : manquant, altéré, hors de la chaîne, ou en
/// deçà de la tête du trousseau. Le résultat est trié par ouverture.
///
/// # Errors
/// La racine du journal illisible.
pub fn verifier(dir: &Path, jeu: &JeuDeCles, provenance: Provenance) -> Result<Vec<EtatSession>> {
    let Releve {
        candidates,
        problemes: mut etats,
    } = relever(dir, jeu, provenance)?;
    for c in candidates {
        let (etat, _) = c.juger(jeu);
        etats.push(EtatSession {
            id: c.id,
            fichier: c.fichier,
            ouverture: c.ouverture,
            etat,
            octets: c.octets,
        });
    }
    etats.sort_by(|a, b| (a.ouverture, &a.fichier).cmp(&(b.ouverture, &b.fichier)));
    Ok(etats)
}

/// Une session du journal telle que l'index et le disque la décrivent, **sans
/// avoir déchiffré son fichier** : de quoi la retenir ou l'écarter par son
/// ouverture, sa clôture ou son identifiant, puis la juger ([`Candidate::juger`])
/// en ne relisant son fichier qu'une fois.
///
/// Revue finale de la phase 2 du journal : chaque liste (fenêtre des
/// documents, journal des commandes, par lots de huit) passait par
/// [`verifier`], qui déchiffre **tout** le journal, puis relisait les sessions
/// retenues : quadratique sur un an de sessions.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub id: String,
    pub fichier: PathBuf,
    /// L'ouverture notée par l'index, à défaut la date du nom.
    pub ouverture: SystemTime,
    /// La clôture notée par l'index (`session_closed`), à la seconde ;
    /// absente d'une session encore ouverte ou tronquée.
    pub fermee: Option<SystemTime>,
    /// La taille du fichier sur le disque.
    pub octets: u64,
    jugement: Jugement,
}

#[derive(Debug, Clone)]
enum Jugement {
    /// Connu sans relire : fichier manquant, en-tête incomplet.
    Fixe(Etat),
    /// À confronter à la relecture du fichier.
    Relire {
        trace: Option<Trace>,
        rel: String,
        date_nom: u64,
    },
}

impl Candidate {
    /// L'état de la session, et sa relecture quand le fichier se relit : la
    /// même que celle qui a servi au jugement, à réutiliser.
    #[must_use]
    pub fn juger(&self, jeu: &JeuDeCles) -> (Etat, Option<Relecture>) {
        match &self.jugement {
            Jugement::Fixe(etat) => (etat.clone(), None),
            Jugement::Relire {
                trace,
                rel,
                date_nom,
            } => match relire(&self.fichier, &jeu.cles) {
                Ok(r) => (juger(&r, trace.as_ref(), rel, *date_nom), Some(r)),
                Err(e) => (Etat::Alteree(format!("unreadable: {e:#}")), None),
            },
        }
    }
}

/// Le relevé du journal : les sessions à juger, et ce qui est déjà en défaut
/// sans rien relire (fichiers d'index, noms inattendus).
#[derive(Debug, Clone)]
pub struct Releve {
    pub candidates: Vec<Candidate>,
    pub problemes: Vec<EtatSession>,
}

/// Lit la chaîne des index et liste le disque, sans déchiffrer aucune
/// session : voir [`Candidate`].
///
/// # Errors
/// La racine du journal illisible.
pub fn relever(dir: &Path, jeu: &JeuDeCles, provenance: Provenance) -> Result<Releve> {
    let tete = lire_tete(provenance);
    let Chaine {
        registre,
        problemes,
        ..
    } = lire_chaine(dir, &jeu.cles, tete.as_ref(), false);
    let mut releve = Releve {
        candidates: Vec::new(),
        problemes,
    };
    let seconde = |s: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(s);
    let mut presents: HashSet<String> = HashSet::new();
    for chemin in fichiers_de_session(dir)? {
        let octets = std::fs::metadata(&chemin).map_or(0, |m| m.len());
        let rel = relatif(dir, &chemin);
        let Some((date_nom, id)) = analyser_nom(&chemin) else {
            releve.problemes.push(EtatSession {
                id: String::new(),
                fichier: chemin,
                ouverture: SystemTime::UNIX_EPOCH,
                etat: Etat::Alteree("unexpected file name".into()),
                octets,
            });
            continue;
        };
        let id = id.to_owned();
        let trace = registre.get(&id);
        let ouverte = trace.and_then(|t| t.ouverte.as_ref());
        let ouverture = seconde(ouverte.and_then(|(s, _)| *s).unwrap_or(date_nom));
        let jugement = if octets < TAILLE_ENTETE as u64 {
            // Un plantage entre la création du fichier et l'écriture (ou la
            // synchronisation) de son en-tête : seulement « tronquée » si
            // l'index l'a vue s'ouvrir et n'a jamais rien scellé d'elle.
            Jugement::Fixe(
                if ouverte.is_some() && trace.is_some_and(|t| t.sceau.is_none()) {
                    Etat::Tronquee
                } else if octets == 0 {
                    Etat::Alteree("empty file".into())
                } else {
                    Etat::Alteree("incomplete header".into())
                },
            )
        } else {
            Jugement::Relire {
                trace: trace.cloned(),
                rel: rel.clone(),
                date_nom,
            }
        };
        presents.insert(rel);
        releve.candidates.push(Candidate {
            id,
            fichier: chemin,
            ouverture,
            fermee: trace.and_then(|t| t.fermee).map(seconde),
            octets,
            jugement,
        });
    }
    for (id, t) in &registre {
        let Some((ts, file)) = &t.ouverte else {
            continue;
        };
        if t.purgee || presents.contains(file) {
            continue;
        }
        releve.candidates.push(Candidate {
            id: id.clone(),
            fichier: file.split('/').fold(dir.to_owned(), |p, c| p.join(c)),
            ouverture: seconde(ts.unwrap_or(0)),
            fermee: t.fermee.map(seconde),
            octets: 0,
            jugement: Jugement::Fixe(Etat::Alteree("missing".into())),
        });
    }
    Ok(releve)
}

/// La raison d'une altération (en anglais, écrite par la vérification) ramenée
/// à un motif fixe : `manquante`, `renommee`, `hors_index`, `cle_absente`,
/// `sceau`, `entete`, `nom` ou `illisible`. L'interface l'explique en clair,
/// et les documents ne citent que lui : la raison brute peut porter un chemin
/// local ou le texte d'une erreur du système (revue finale de la phase 2 du
/// journal, `Etat::Alteree` recopié tel quel dans la doc client).
#[must_use]
pub fn motif_d_alteration(raison: &str) -> &'static str {
    if raison == "missing" {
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

/// L'état d'une session relue, confronté à ce que l'index en a noté.
fn juger(r: &Relecture, trace: Option<&Trace>, rel: &str, date_nom: u64) -> Etat {
    let Some((ts, file)) = trace.and_then(|t| t.ouverte.as_ref()) else {
        return Etat::Alteree("not in index".into());
    };
    // Le nom n'est pas authentifié, l'index et le `meta` le sont : une
    // session déplacée ou renommée à une autre date (pour échapper à la
    // purge, ou brouiller une chronologie) se voit ici.
    if file != rel || *ts != Some(date_nom) {
        return Etat::Alteree("renamed".into());
    }
    if let Some(Evenement::Meta { ts, .. }) = r.evenements.first() {
        if secondes_iso(ts).is_some_and(|m| m.abs_diff(date_nom) > TOLERANCE_META) {
            return Etat::Alteree("renamed".into());
        }
    }
    if let Etat::Alteree(_) = r.etat {
        return r.etat.clone();
    }
    if let Some((seq, chain)) = trace.and_then(|t| t.sceau.as_ref()) {
        if r.dernier_sceau.seq < *seq {
            return Etat::Alteree("shorter than last seal".into());
        }
        if r.dernier_sceau.seq == *seq
            && data_encoding::HEXLOWER.encode(&r.dernier_sceau.chain) != *chain
        {
            return Etat::Alteree("does not match its last seal".into());
        }
    }
    r.etat.clone()
}
