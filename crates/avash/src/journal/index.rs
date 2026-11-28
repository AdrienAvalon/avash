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
//! `previous_index` qui cite son nom et son sceau final. Il en va de même quand
//! l'index courant atteint 64 Mio : il est clos (`end`), renommé, et le
//! suivant rappelle son empreinte finale. Les index tournés forment ainsi une
//! chaîne qui part du courant, et que la purge ne touche jamais.
//!
//! Ce qu'il ne voit pas : la fin coupée net de l'index **courant** lui-même
//! (les 60 dernières secondes au plus), puisque rien ne le scelle à son tour ;
//! et quiconque détient la clé maîtresse peut tout réécrire (conception, 6.3).

use super::cles::JeuDeCles;
use super::format::{self, creer_repertoires, id_du_nom, TAILLE_ENTETE};
use super::{
    millis_depuis, relire, secondes_horodatage, secondes_iso, ts_iso, CleMaitresse, Ecrivain, Etat,
    Evenement, Relecture, Sceau,
};
use anyhow::{bail, Context as _, Result};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// L'identifiant de session de l'index, en hexadécimal : 32 zéros.
pub const ID_INDEX: &str = "00000000000000000000000000000000";
/// Taille à laquelle l'index courant est clos et tourné.
pub const SEUIL_ROTATION: u64 = 64 << 20;
/// Le nom de l'index courant, à la racine du journal.
pub const NOM_INDEX: &str = "index.avj";
/// Événements gardés en mémoire quand l'index n'a plus d'écrivain (une
/// rotation qui a échoué, disque plein) : il est recréé au vidage suivant.
const PLAFOND_ATTENTE: usize = 10_000;
/// Écart toléré entre la date du nom d'une session et le `ts` de son `meta`,
/// que l'interface écrit au même moment mais pas du même instant.
const TOLERANCE_META: u64 = 60;

/// L'écrivain de l'index scellé.
///
/// Les méthodes de notation ne font qu'empiler en mémoire ; [`Index::vider`]
/// écrit, synchronise, et tourne l'index s'il a atteint son seuil. Une
/// écriture refusée n'arrête rien : l'enregistrement d'une session continue
/// sans index (conception, 6.9), et la vérification le dira.
pub struct Index {
    dir: PathBuf,
    /// Toutes les clés du jeu, pour relire l'index précédent en tournant.
    cles: Vec<CleMaitresse>,
    /// La clé sous laquelle s'écrivent les nouveaux index.
    courante: CleMaitresse,
    ecrivain: Option<Ecrivain>,
    en_attente: Vec<Evenement>,
    perdus: u64,
    seuil: u64,
    /// Le sceau final de l'index clos par une rotation, tant qu'il n'est pas
    /// renommé : plus sûr que de le relire.
    fin_connue: Option<Sceau>,
    /// L'index précédent (nom, sceau final) que le prochain doit citer, gardé
    /// d'une tentative de rotation à l'autre.
    lien: Option<(String, Option<Sceau>)>,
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

impl Index {
    /// Ouvre l'index de ce lancement dans `dir`, la racine du journal :
    /// l'index précédent est tourné, le nouveau le cite.
    ///
    /// # Errors
    /// Jeu sans clé courante, répertoire ou fichier impossible à créer.
    pub fn ouvrir(dir: &Path, jeu: &JeuDeCles) -> Result<Index> {
        Self::ouvrir_avec_seuil(dir, jeu, SEUIL_ROTATION)
    }

    /// [`Index::ouvrir`] avec un seuil de rotation choisi (les tests).
    pub(crate) fn ouvrir_avec_seuil(dir: &Path, jeu: &JeuDeCles, seuil: u64) -> Result<Index> {
        let courante = jeu
            .cle_courante()
            .context("jeu de clés du journal sans clé courante")?
            .clone();
        creer_repertoires(dir, dir)?;
        let mut index = Index {
            dir: dir.to_owned(),
            cles: jeu.cles.clone(),
            courante,
            ecrivain: None,
            en_attente: Vec::new(),
            perdus: 0,
            seuil,
            fin_connue: None,
            lien: None,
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

    /// Une session close, avec le sceau final que rend `Ecrivain::clore`.
    pub fn close(&mut self, id: &str, s: Sceau) {
        self.noter(Evenement::SessionClosed {
            ts: ts_iso(SystemTime::now()),
            id: id.to_owned(),
            seq: s.seq,
            chain: data_encoding::HEXLOWER.encode(&s.chain),
        });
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

    /// Écrit ce qui attend, le synchronise, et tourne l'index s'il a atteint
    /// son seuil. Sans écrivain (rotation interrompue), en recrée un d'abord.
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
        let taille = std::fs::metadata(e.chemin()).map_or(0, |m| m.len());
        if taille >= self.seuil {
            self.tourner()?;
        }
        Ok(())
    }

    /// Les clés connues de l'index (celles du jeu reçu à l'ouverture).
    pub(crate) fn cles(&self) -> &[CleMaitresse] {
        &self.cles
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

    /// Tourne l'index courant s'il existe, puis publie le nouveau, qui cite
    /// le précédent en premier événement.
    ///
    /// Le nouvel index naît sous un nom temporaire (`index.avj.tmp-*`, que
    /// rien ne relit) et ne devient `index.avj` qu'une fois son
    /// `previous_index` écrit et synchronisé : un plantage entre les deux ne
    /// laisse pas un index vide en tête, qui aurait coupé la chaîne (le
    /// lancement suivant l'aurait tourné sans rien à citer, et tous les index
    /// d'avant seraient apparus « hors de la chaîne »).
    fn demarrer(&mut self) -> Result<()> {
        let courant = self.dir.join(NOM_INDEX);
        if std::fs::symlink_metadata(&courant).is_ok() {
            let nom = ranger(&self.dir, &courant)?;
            let sceau = self
                .fin_connue
                .take()
                .or_else(|| sceau_final(&self.dir.join(&nom), &self.cles));
            self.lien = Some((nom, sceau));
        } else if self.lien.is_none() {
            // Pas d'index courant : premier lancement, plantage entre le
            // renommage et la publication du suivant, ou index supprimé (que
            // la vérification signalera, ses sessions n'étant plus notées). Le
            // dernier tourné, s'il y en a un, reprend la tête de la chaîne.
            self.fin_connue = None;
            self.lien = dernier_tourne(&self.dir).map(|nom| {
                let sceau = sceau_final(&self.dir.join(&nom), &self.cles);
                (nom, sceau)
            });
        }
        let tmp = self
            .dir
            .join(format!("{NOM_INDEX}.tmp-{:016x}", rand::random::<u64>()));
        let publie = (|| -> Result<Ecrivain> {
            let mut e = Ecrivain::creer_index(&tmp, &self.courante)?;
            if let Some((file, sceau)) = &self.lien {
                e.noter(Evenement::PreviousIndex {
                    ts: ts_iso(SystemTime::now()),
                    file: file.clone(),
                    seq: sceau.map(|s| s.seq),
                    chain: sceau.map(|s| data_encoding::HEXLOWER.encode(&s.chain)),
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
                self.ecrivain = Some(e);
                self.lien = None;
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
            // partages) : renommage, une fois la cible vue libre. Avash seul
            // écrit ici, d'où la course acceptée.
            if std::fs::symlink_metadata(vers).is_ok() {
                return Ok(false);
            }
            std::fs::rename(de, vers)
                .with_context(|| format!("renommage de {} en {}", de.display(), vers.display()))?;
            Ok(true)
        }
    }
}

/// Le sceau final d'un index, `None` s'il ne se relit pas.
fn sceau_final(chemin: &Path, cles: &[CleMaitresse]) -> Option<Sceau> {
    match relire_index(chemin, cles) {
        Ok(r) => Some(r.dernier_sceau),
        Err(e) => {
            tracing::warn!("index du journal {} illisible : {e:#}", chemin.display());
            None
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

/// Rend durable un renommage ou une création dans `dir` (au mieux : sous
/// Windows, un répertoire ne s'ouvre pas ainsi, et NTFS journalise déjà ses
/// métadonnées).
fn synchroniser_repertoire(dir: &Path) {
    #[cfg(unix)]
    if let Err(e) = std::fs::File::open(dir).and_then(|f| f.sync_all()) {
        tracing::warn!("synchronisation de {} : {e}", dir.display());
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Un nom d'index tourné, tel qu'un `previous_index` peut le citer : un nom
/// simple à la racine, jamais un chemin.
fn est_nom_tourne(nom: &str) -> bool {
    nom.len() <= 64
        && nom.starts_with("index-")
        && Path::new(nom).extension().is_some_and(|x| x == "avj")
        && !nom.contains(['/', '\\', ':'])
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

/// Le plus récemment écrit des index tournés.
fn dernier_tourne(dir: &Path) -> Option<String> {
    tournes(dir)
        .into_iter()
        .filter_map(|n| {
            let m = std::fs::metadata(dir.join(&n))
                .and_then(|m| m.modified())
                .ok()?;
            Some((m, n))
        })
        .max()
        .map(|(_, n)| n)
}

/// Relit un fichier d'index (identifiant de session nul).
///
/// # Errors
/// Fichier illisible, pas un journal, clé absente du jeu.
pub fn relire_index(chemin: &Path, cles: &[CleMaitresse]) -> Result<Relecture> {
    format::relire_index(chemin, cles)
}

/// La chaîne des index relue, du plus ancien au courant, et ce qui n'y va
/// pas (fichiers d'index manquants, altérés, hors de la chaîne).
struct Chaine {
    evenements: Vec<Evenement>,
    problemes: Vec<EtatSession>,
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
/// `previous_index`.
fn lire_chaine(dir: &Path, cles: &[CleMaitresse]) -> Chaine {
    let mut problemes = Vec::new();
    let mut fichiers: Vec<Vec<Evenement>> = Vec::new();
    let mut vus: HashSet<String> = HashSet::new();
    let courant = dir.join(NOM_INDEX);
    let mut suivant: Option<(String, Option<SceauNote>)> =
        if std::fs::symlink_metadata(&courant).is_ok() {
            Some((NOM_INDEX.to_owned(), None))
        } else {
            let tete = dernier_tourne(dir);
            if tete.is_some() {
                problemes.push(probleme(courant, "missing"));
            }
            tete.map(|n| (n, None))
        };
    while let Some((nom, attendu)) = suivant.take() {
        let chemin = dir.join(&nom);
        if !vus.insert(nom) {
            problemes.push(probleme(chemin, "index chain loops"));
            break;
        }
        if std::fs::symlink_metadata(&chemin).is_err() {
            problemes.push(probleme(chemin, "missing"));
            break;
        }
        let r = match relire_index(&chemin, cles) {
            Ok(r) => r,
            Err(e) => {
                problemes.push(probleme(chemin, format!("unreadable: {e:#}")));
                break;
            }
        };
        if let Etat::Alteree(raison) = &r.etat {
            problemes.push(probleme(chemin.clone(), raison.clone()));
        } else if let Some((seq, chain)) = attendu {
            // Le suivant a noté le sceau final de celui-ci en tournant : un
            // index tourné raccourci (ou rallongé) depuis ne le redonne plus.
            let hex = data_encoding::HEXLOWER.encode(&r.dernier_sceau.chain);
            if seq.is_some_and(|s| s != r.dernier_sceau.seq) || chain.is_some_and(|c| c != hex) {
                problemes.push(probleme(
                    chemin.clone(),
                    "does not match the seal recorded by the next index",
                ));
            }
        }
        suivant = match r.evenements.first() {
            Some(Evenement::PreviousIndex {
                file, seq, chain, ..
            }) => {
                if est_nom_tourne(file) {
                    Some((file.clone(), Some((*seq, chain.clone()))))
                } else {
                    problemes.push(probleme(chemin, "invalid previous index name"));
                    None
                }
            }
            _ => None,
        };
        fichiers.push(r.evenements);
    }
    for nom in tournes(dir) {
        if !vus.contains(&nom) {
            problemes.push(probleme(dir.join(nom), "not in index chain"));
        }
    }
    Chaine {
        evenements: fichiers.into_iter().rev().flatten().collect(),
        problemes,
    }
}

/// Tous les événements de la chaîne d'index, du plus ancien au courant
/// (index manquants ou altérés passés : [`verifier`] les signale).
///
/// # Errors
/// Aucune aujourd'hui ; le type laisse la place à une lecture qui échoue.
pub fn lire_evenements(dir: &Path, cles: &[CleMaitresse]) -> Result<Vec<Evenement>> {
    Ok(lire_chaine(dir, cles).evenements)
}

/// Ce que l'index sait d'une session.
#[derive(Debug, Default)]
pub(super) struct Trace {
    /// Date d'ouverture (secondes) et fichier relatif, de `session_opened`.
    pub(super) ouverte: Option<(u64, String)>,
    /// Le plus avancé des sceaux notés (`seal` et `session_closed`).
    pub(super) sceau: Option<(u64, String)>,
    pub(super) purgee: bool,
}

/// Ce que l'index sait de chaque session, par identifiant.
pub(super) fn registre(evenements: &[Evenement]) -> HashMap<String, Trace> {
    let mut r: HashMap<String, Trace> = HashMap::new();
    for e in evenements {
        match e {
            Evenement::SessionOpened { ts, id, file } => {
                let t = r.entry(id.clone()).or_default();
                if t.ouverte.is_none() {
                    t.ouverte = Some((secondes_iso(ts).unwrap_or(0), file.clone()));
                }
            }
            Evenement::Seal { id, seq, chain, .. }
            | Evenement::SessionClosed { id, seq, chain, .. } => {
                let t = r.entry(id.clone()).or_default();
                if t.sceau.as_ref().is_none_or(|(s, _)| seq >= s) {
                    t.sceau = Some((*seq, chain.clone()));
                }
            }
            Evenement::Purged { id, .. } => r.entry(id.clone()).or_default().purgee = true,
            _ => {}
        }
    }
    r
}

/// Le registre des sessions tiré de toute la chaîne d'index.
pub(super) fn registre_du_journal(dir: &Path, cles: &[CleMaitresse]) -> HashMap<String, Trace> {
    registre(&lire_chaine(dir, cles).evenements)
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

fn est_nom_d_index(nom: &str) -> bool {
    nom == NOM_INDEX || est_nom_tourne(nom)
}

/// Vérifie tout le journal : chaque session présente contre l'index, chaque
/// session notée contre le disque, et la chaîne des index elle-même.
///
/// Une session de l'index dont le fichier manque (et non purgée) est
/// « altérée » (`missing`) ; un fichier plus court que son dernier sceau
/// aussi (`shorter than last seal`), comme un fichier absent de l'index (`not
/// in index`) ou dont le nom ne concorde plus avec l'ouverture notée
/// (`renamed`). Un fichier d'index n'apparaît que s'il est en défaut, sous
/// l'identifiant [`ID_INDEX`]. Le résultat est trié par ouverture.
///
/// # Errors
/// La racine du journal illisible.
pub fn verifier(dir: &Path, jeu: &JeuDeCles) -> Result<Vec<EtatSession>> {
    let chaine = lire_chaine(dir, &jeu.cles);
    let registre = registre(&chaine.evenements);
    let mut etats = chaine.problemes;
    let mut presents: HashSet<String> = HashSet::new();
    for chemin in fichiers_de_session(dir)? {
        let octets = std::fs::metadata(&chemin).map_or(0, |m| m.len());
        let rel = relatif(dir, &chemin);
        let Some((date_nom, id)) = analyser_nom(&chemin) else {
            etats.push(EtatSession {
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
        let ouverture =
            SystemTime::UNIX_EPOCH + Duration::from_secs(ouverte.map_or(date_nom, |(s, _)| *s));
        let etat = if octets < TAILLE_ENTETE as u64 {
            // Un plantage entre la création du fichier et l'écriture (ou la
            // synchronisation) de son en-tête : seulement « tronquée » si
            // l'index l'a vue s'ouvrir et n'a jamais rien scellé d'elle.
            if ouverte.is_some() && trace.is_some_and(|t| t.sceau.is_none()) {
                Etat::Tronquee
            } else if octets == 0 {
                Etat::Alteree("empty file".into())
            } else {
                Etat::Alteree("incomplete header".into())
            }
        } else {
            match relire(&chemin, &jeu.cles) {
                Ok(r) => juger(&r, trace, &rel, date_nom),
                Err(e) => Etat::Alteree(format!("unreadable: {e:#}")),
            }
        };
        presents.insert(rel);
        etats.push(EtatSession {
            id,
            fichier: chemin,
            ouverture,
            etat,
            octets,
        });
    }
    for (id, t) in &registre {
        let Some((ts, file)) = &t.ouverte else {
            continue;
        };
        if t.purgee || presents.contains(file) {
            continue;
        }
        etats.push(EtatSession {
            id: id.clone(),
            fichier: file.split('/').fold(dir.to_owned(), |p, c| p.join(c)),
            ouverture: SystemTime::UNIX_EPOCH + Duration::from_secs(*ts),
            etat: Etat::Alteree("missing".into()),
            octets: 0,
        });
    }
    etats.sort_by(|a, b| (a.ouverture, &a.fichier).cmp(&(b.ouverture, &b.fichier)));
    Ok(etats)
}

/// L'état d'une session relue, confronté à ce que l'index en a noté.
fn juger(r: &Relecture, trace: Option<&Trace>, rel: &str, date_nom: u64) -> Etat {
    let Some((ts, file)) = trace.and_then(|t| t.ouverte.as_ref()) else {
        return Etat::Alteree("not in index".into());
    };
    // Le nom n'est pas authentifié, l'index et le `meta` le sont : une
    // session déplacée ou renommée à une autre date (pour échapper à la
    // purge, ou brouiller une chronologie) se voit ici.
    if file != rel || *ts != date_nom {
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
