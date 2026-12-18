//! Le format `.avj` : un en-tête en clair, puis des lots chiffrés et chaînés.
//!
//! ```text
//! en-tête (94 octets, en clair)
//!   "AVJ1" | version u16 LE (2 : session, 1 : index) | id de clé maîtresse [8]
//!   | nonce d'enveloppe [12] | clé de fichier enveloppée [32 + 16]
//!   | préfixe de nonce [4] | id de session [16]
//! lot (répété)
//!   longueur du chiffré u32 LE | chiffré AES-256-GCM
//!     clé     = clé de fichier
//!     nonce   = préfixe | numéro de lot u64 BE
//!     associé = id de session | numéro de lot u64 BE
//!     clair   = SHA-256 du clair du lot précédent (zéros au premier) [32]
//!               | événements en JSON Lines
//! ```
//!
//! La version 2 est celle des sessions dont les frappes sont retenues jusqu'au
//! verdict du repérage des secrets (événements `in_held` et `in_text`, voir
//! `retenue`) ; la version 1, celle des sessions qui écrivaient chaque frappe
//! à son arrivée, se relit toujours. Les index, qui n'ont pas changé, restent
//! en version 1 : une version d'Avash qui ne connaît pas la 2 relit encore sa
//! chaîne d'index, et refuse les sessions nouvelles en disant leur version
//! inconnue, plutôt que de buter sur un événement qu'elle ne connaît pas.
//!
//! Le numéro de lot entre dans le nonce et dans les données associées : un lot
//! déplacé, dupliqué, retiré ou venu d'un autre fichier ne se déchiffre plus.
//! La chaîne SHA-256 relie chaque lot au précédent, et l'événement `end` porte
//! l'empreinte finale : une session close se reconnaît intacte, une session
//! sans `end` tronquée (plantage, coupure de courant), et tout le reste altéré.
//! Ce que la chaîne d'un fichier ne voit pas (un fichier disparu, une fin
//! coupée net sur une limite de lot) relève de l'index scellé, qui s'appuie
//! sur [`Sceau`].

use super::{CleFichier, CleMaitresse, Evenement};
use aes_gcm::aead::{AeadInOut as _, Payload};
use aes_gcm::{aead::Aead as _, Aes256Gcm, KeyInit as _};
use anyhow::{anyhow, bail, Context as _, Result};
use sha2::Digest as _;
use std::collections::VecDeque;
use std::io::{Read as _, Write};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};
use zeroize::{Zeroize as _, Zeroizing};

const MAGIE: &[u8; 4] = b"AVJ1";
/// L'identifiant de session de l'index scellé : nul, fixe, pour qu'un index se
/// reconnaisse à son en-tête authentifié et qu'une session renommée en
/// `index.avj` (ou l'inverse) ne se relise pas comme l'autre.
pub(crate) const SESSION_INDEX: [u8; 16] = [0; 16];
/// La version des sessions écrites : frappes retenues (`in_held`, `in_text`).
const VERSION_SESSION: u16 = 2;
/// La version des index, et des sessions écrites avant la retenue des frappes.
const VERSION_INDEX: u16 = 1;
/// Taille de l'en-tête en clair.
pub(crate) const TAILLE_ENTETE: usize = 4 + 2 + 8 + 12 + (32 + 16) + 4 + 16;
// Bornes des champs dans l'en-tête.
const ID_CLE: std::ops::Range<usize> = 6..14;
const NONCE_ENVELOPPE: std::ops::Range<usize> = 14..26;
const CLE_ENVELOPPEE: std::ops::Range<usize> = 26..74;
const PREFIXE: std::ops::Range<usize> = 74..78;
const SESSION: std::ops::Range<usize> = 78..94;

/// Au-delà d'un mébioctet de clair, un vidage part en plusieurs lots : un
/// `cat` d'un gros fichier ou un long collage ne doit pas faire un lot géant
/// à chiffrer d'un coup, ni à tenir entier en mémoire à la relecture.
const LOT_MAX: usize = 1 << 20;
/// Événements gardés en attente d'écriture au plus (disque plein, écriture
/// refusée) ; au-delà, ils sont jetés et comptés, et une note le dit.
const PLAFOND_EVENEMENTS: usize = 10_000;
/// Même plafond en octets de JSON : dix mille blocs d'un `cat` pèseraient des
/// centaines de mégaoctets pendant une panne de disque.
const PLAFOND_OCTETS: usize = 64 << 20;
/// Taille maximale d'un événement en JSON : les appelants découpent `in` et
/// `out` à 64 Kio avant de les noter ; un événement plus gros est refusé et
/// compté perdu, ce qui borne aussi tout lot loin sous les 4 Gio de son champ
/// de longueur.
const EVENEMENT_MAX: usize = 16 << 20;
/// Au-delà, le tampon d'attente est rendu au lieu d'être gardé d'un vidage à
/// l'autre : une rafale passée ne doit pas immobiliser 64 Mio pour toute la
/// session.
const CAPACITE_GARDEE: usize = 2 * LOT_MAX;
/// Longueur chiffrée d'un lot au plus : un événement de [`EVENEMENT_MAX`]
/// seul dans son lot, la chaîne et l'étiquette, avec une large marge. La
/// longueur d'un lot est en clair et non authentifiée : au-delà, ce n'est pas
/// un lot écrit par Avash, et on ne le lit pas.
const LOT_CHIFFRE_MAX: u32 = (EVENEMENT_MAX + LOT_MAX) as u32;

/// Où en est la chaîne : le nombre de lots écrits, et l'empreinte SHA-256 du
/// clair du dernier (zéros tant qu'aucun lot n'est écrit). L'index scellé en
/// note un toutes les minutes ; une relecture qui s'arrête avant le dernier
/// sceau noté trahit une fin retirée.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sceau {
    /// Nombre de lots écrits en entier (le dernier porte le numéro `seq - 1`).
    pub seq: u64,
    /// SHA-256 du clair du dernier de ces lots.
    pub chain: [u8; 32],
}

/// Ce que la clôture laisse : où, jusqu'où, et ce qui a manqué.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinSession {
    pub chemin: PathBuf,
    /// Le sceau après le lot de l'événement `end`.
    pub sceau: Sceau,
    /// Événements écrits avant `end`, notes de l'application comprises.
    pub evenements: u64,
    /// Événements jetés pendant une panne d'écriture.
    pub evenements_perdus: u64,
}

/// L'état d'une session relue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Etat {
    /// Close par un `end` dont la chaîne et le compte concordent.
    Intacte,
    /// Pas de `end` : un plantage ou une coupure, lisible jusqu'au dernier
    /// lot complet.
    Tronquee,
    /// Un lot qui ne se déchiffre pas, une chaîne rompue, un `end` qui ne
    /// concorde pas ; la raison dit lequel.
    Alteree(String),
}

/// Une session relue : son état, ses événements jusqu'au dernier lot valide,
/// et le sceau de ce lot.
#[derive(Debug)]
pub struct Relecture {
    pub etat: Etat,
    /// L'identifiant de session de l'en-tête, en hexadécimal.
    pub id: String,
    pub evenements: Vec<Evenement>,
    pub dernier_sceau: Sceau,
}

/// Millisecondes écoulées depuis `ouverture`, pour le champ `t`.
#[must_use]
pub fn millis_depuis(ouverture: Instant) -> u64 {
    u64::try_from(ouverture.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Un lot chiffré, prêt à écrire, et le sceau qu'il donnera une fois écrit.
struct LotChiffre {
    octets: Vec<u8>,
    sceau: Sceau,
}

/// L'écrivain d'une session.
///
/// [`Ecrivain::noter`] ne fait que sérialiser en mémoire : il est appelé sur
/// le chemin des frappes et de la sortie, qui ne doit jamais attendre le
/// disque. [`Ecrivain::vider`] chiffre ce qui attend et l'écrit, au rythme où
/// l'interface émet vers le terminal (au plus toutes les 8 ms).
///
/// Une écriture refusée (disque plein) n'arrête rien. Le lot à moitié écrit
/// est gardé et **repris là où il s'est arrêté** au vidage suivant : écrire un
/// nouveau lot après des octets partiels rendrait le reste du fichier
/// illisible, une session altérée au lieu d'une lacune signalée. Pendant la
/// panne, les événements s'accumulent jusqu'au plafond, les suivants sont
/// comptés, et une note « N events lost » les signale dès que l'écriture
/// reprend.
pub struct Ecrivain {
    sortie: Box<dyn Write + Send>,
    chemin: PathBuf,
    id: String,
    session: [u8; 16],
    prefixe: [u8; 4],
    /// Dans une boîte : le calendrier de clé AES (dérivé de la clé de fichier)
    /// et la clé GHASH, tenus en ligne, seraient recopiés à chaque déplacement
    /// de l'écrivain (rendu par valeur, rangé dans l'état de l'onglet), sans
    /// que l'ancienne copie soit effacée. Une boîte ne déplace que son
    /// pointeur ; l'unique copie est effacée par `zeroize` à la libération.
    chiffreur: Box<Aes256Gcm>,
    /// Le fichier sous-jacent quand il y en a un (une copie du descripteur),
    /// pour [`Ecrivain::synchroniser`] ; `None` sur un écrivain injecté.
    synchro: Option<std::fs::File>,
    depart: Instant,
    /// Événements sérialisés en attente de chiffrement, une ligne chacun.
    en_cours: Zeroizing<Vec<u8>>,
    en_cours_n: u64,
    /// Numéro du prochain lot chiffré et chaîne du dernier chiffré.
    seq: u64,
    chaine: [u8; 32],
    /// Lots chiffrés pas encore écrits en entier, et octets déjà écrits du
    /// premier.
    file: VecDeque<LotChiffre>,
    ecrits_du_premier: usize,
    /// Le sceau du dernier lot écrit en entier.
    sceau: Sceau,
    evenements_chiffres: u64,
    perdus: u64,
    perdus_a_signaler: u64,
}

impl std::fmt::Debug for Ecrivain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ecrivain")
            .field("chemin", &self.chemin)
            .field("sceau", &self.sceau)
            .field("perdus", &self.perdus)
            .finish_non_exhaustive()
    }
}

/// Le nom et l'emplacement d'une session : `AAAA/MM/AAAAMMJJ-HHMMSS-<id>.avj`
/// sous `dir`, en UTC. Ni l'hôte ni l'utilisateur : un listage du répertoire
/// ne doit rien en dire.
fn emplacement(dir: &Path, ouverture: SystemTime, id: &str) -> PathBuf {
    let secondes = ouverture
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let horodatage = crate::enregistrement::horodatage(secondes);
    dir.join(&horodatage[0..4])
        .join(&horodatage[4..6])
        .join(format!("{horodatage}-{id}.avj"))
}

/// Une écriture dans un tampon effacé qui ne laisse pas de copie derrière
/// elle : un `Vec` qui grandit libère l'ancienne allocation sans l'effacer, et
/// les frappes en clair y resteraient. On double donc la capacité à la main, en
/// recopiant dans un nouveau tampon effacé, et l'ancien s'efface en partant.
/// Au-delà de `limite` octets, l'écriture est refusée : la sérialisation d'un
/// événement trop gros s'arrête là, sans avoir tout recopié.
struct Efface<'a> {
    tampon: &'a mut Zeroizing<Vec<u8>>,
    limite: usize,
}

impl Write for Efface<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let besoin = self.tampon.len() + buf.len();
        if besoin > self.limite {
            return Err(std::io::Error::other("événement de journal trop gros"));
        }
        if besoin > self.tampon.capacity() {
            let mut neuf =
                Zeroizing::new(Vec::with_capacity(besoin.max(2 * self.tampon.capacity())));
            neuf.extend_from_slice(self.tampon);
            *self.tampon = neuf;
        }
        self.tampon.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn nonce(prefixe: [u8; 4], seq: u64) -> aes_gcm::aead::Nonce<Aes256Gcm> {
    let mut n = [0u8; 12];
    n[..4].copy_from_slice(&prefixe);
    n[4..].copy_from_slice(&seq.to_be_bytes());
    n.into()
}

fn associe(session: &[u8; 16], seq: u64) -> [u8; 24] {
    let mut a = [0u8; 24];
    a[..16].copy_from_slice(session);
    a[16..].copy_from_slice(&seq.to_be_bytes());
    a
}

/// Les données associées de l'enveloppe : tout l'en-tête sauf l'enveloppe
/// elle-même. Changer la version, l'identifiant de clé, le préfixe ou l'id de
/// session d'un en-tête le rend illisible au lieu de le faire relire de
/// travers.
fn associe_enveloppe(entete: &[u8; TAILLE_ENTETE]) -> Vec<u8> {
    let mut a = entete[..NONCE_ENVELOPPE.start].to_vec();
    a.extend_from_slice(&entete[PREFIXE.start..]);
    a
}

fn chiffreur(cle: &[u8; 32]) -> Aes256Gcm {
    Aes256Gcm::new(cle.into())
}

impl Ecrivain {
    /// Ouvre une session sur un écrivain quelconque : les tests y rejouent un
    /// disque plein. `dir` ne sert qu'à calculer [`Ecrivain::chemin`].
    pub fn creer(
        dir: &Path,
        maitresse: &CleMaitresse,
        ouverture: SystemTime,
        sortie: Box<dyn Write + Send>,
    ) -> Result<Ecrivain> {
        let session: [u8; 16] = rand::random();
        let id = data_encoding::HEXLOWER.encode(&session);
        let chemin = emplacement(dir, ouverture, &id);
        Self::demarrer(sortie, None, chemin, id, session, maitresse)
    }

    /// Ouvre une session dans `dir` (la racine du journal) : le fichier naît
    /// en 0600 sous `AAAA/MM/`, répertoires en 0700.
    pub fn creer_fichier(
        dir: &Path,
        maitresse: &CleMaitresse,
        ouverture: SystemTime,
    ) -> Result<Ecrivain> {
        let session: [u8; 16] = rand::random();
        let id = data_encoding::HEXLOWER.encode(&session);
        let chemin = emplacement(dir, ouverture, &id);
        let mois = chemin
            .parent()
            .context("chemin de journal sans répertoire")?
            .to_owned();
        let mois = mois.as_path();
        let annee = mois.parent().unwrap_or(dir);
        let annee_existait = annee.exists();
        let mois_existait = mois.exists();
        creer_repertoires(dir, mois)?;
        let e = Self::creer_a(chemin, id, session, maitresse)?;
        // L'en-tête est synchronisé par `creer_a` ; reste l'entrée du fichier
        // dans son répertoire, et celle des répertoires créés pour lui. Sans
        // quoi l'appelant noterait `session_opened` dans l'index (synchronisé,
        // lui) pour un fichier qu'une coupure de courant peut faire
        // disparaître, et la session passerait pour supprimée.
        synchroniser_repertoire(mois);
        if !mois_existait {
            synchroniser_repertoire(annee);
        }
        if !annee_existait {
            synchroniser_repertoire(dir);
        }
        Ok(e)
    }

    /// L'écrivain d'un index scellé (`index.avj`, voir `index`) : même format,
    /// identifiant de session nul, fichier créé à `chemin` (qui ne doit pas
    /// exister), répertoire déjà là.
    pub(crate) fn creer_index(chemin: &Path, maitresse: &CleMaitresse) -> Result<Ecrivain> {
        Self::creer_a(
            chemin.to_owned(),
            data_encoding::HEXLOWER.encode(&SESSION_INDEX),
            SESSION_INDEX,
            maitresse,
        )
    }

    fn creer_a(
        chemin: PathBuf,
        id: String,
        session: [u8; 16],
        maitresse: &CleMaitresse,
    ) -> Result<Ecrivain> {
        let mut options = std::fs::OpenOptions::new();
        // `create_new` : deux sessions ne partagent jamais un fichier (l'id est
        // de 128 bits aléatoires, mais on n'écrase rien sur la foi d'un tirage).
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let fichier = options
            .open(&chemin)
            .with_context(|| format!("création de {}", chemin.display()))?;
        let synchro = fichier.try_clone().ok();
        Self::demarrer(
            Box::new(fichier),
            synchro,
            chemin.clone(),
            id,
            session,
            maitresse,
        )
        .and_then(|mut e| e.synchroniser().map(|()| e))
        .inspect_err(|_| {
            // Un en-tête incomplet ne se relirait jamais : autant ne rien
            // laisser qu'un fichier qui fait croire à une session.
            let _ = std::fs::remove_file(&chemin);
        })
    }

    fn demarrer(
        mut sortie: Box<dyn Write + Send>,
        synchro: Option<std::fs::File>,
        chemin: PathBuf,
        id: String,
        session: [u8; 16],
        maitresse: &CleMaitresse,
    ) -> Result<Ecrivain> {
        let cle = CleFichier::aleatoire();
        let prefixe: [u8; 4] = rand::random();
        let nonce_enveloppe: [u8; 12] = rand::random();

        let mut entete = [0u8; TAILLE_ENTETE];
        entete[..4].copy_from_slice(MAGIE);
        let version = if session == SESSION_INDEX {
            VERSION_INDEX
        } else {
            VERSION_SESSION
        };
        entete[4..6].copy_from_slice(&version.to_le_bytes());
        entete[ID_CLE].copy_from_slice(&maitresse.id);
        entete[NONCE_ENVELOPPE].copy_from_slice(&nonce_enveloppe);
        entete[PREFIXE].copy_from_slice(&prefixe);
        entete[SESSION].copy_from_slice(&session);
        let enveloppe = chiffreur(maitresse.octets())
            .encrypt(
                &nonce_enveloppe.into(),
                Payload {
                    msg: cle.octets(),
                    aad: &associe_enveloppe(&entete),
                },
            )
            .map_err(|_| anyhow!("enveloppe de la clé de fichier impossible"))?;
        entete[CLE_ENVELOPPEE].copy_from_slice(&enveloppe);

        sortie
            .write_all(&entete)
            .and_then(|()| sortie.flush())
            .with_context(|| format!("écriture de l'en-tête de {}", chemin.display()))?;

        Ok(Ecrivain {
            sortie,
            chemin,
            id,
            session,
            prefixe,
            chiffreur: Box::new(chiffreur(cle.octets())),
            synchro,
            depart: Instant::now(),
            en_cours: Zeroizing::new(Vec::new()),
            en_cours_n: 0,
            seq: 0,
            chaine: [0; 32],
            file: VecDeque::new(),
            ecrits_du_premier: 0,
            sceau: Sceau::default(),
            evenements_chiffres: 0,
            perdus: 0,
            perdus_a_signaler: 0,
        })
    }

    /// Met un événement en attente. Jamais d'entrée-sortie : appelé sur le
    /// chemin d'une frappe.
    pub fn noter(&mut self, e: Evenement) {
        if self.en_cours_n >= PLAFOND_EVENEMENTS as u64 || self.en_cours.len() >= PLAFOND_OCTETS {
            self.perdus += 1;
            self.perdus_a_signaler += 1;
            return;
        }
        self.ajouter(&e);
    }

    fn ajouter(&mut self, e: &Evenement) {
        let avant = self.en_cours.len();
        let mut tampon = Efface {
            tampon: &mut self.en_cours,
            limite: avant + EVENEMENT_MAX,
        };
        // Seul un événement de plus de `EVENEMENT_MAX` fait échouer la
        // sérialisation (ces types n'ont pas de clé de table non textuelle) :
        // on retire la ligne entamée, en l'effaçant, et on compte l'événement
        // perdu plutôt que de corrompre le lot ou de paniquer.
        if serde_json::to_writer(&mut tampon, e).is_err() || tampon.write_all(b"\n").is_err() {
            tampon.tampon[avant..].zeroize();
            tampon.tampon.truncate(avant);
            self.perdus += 1;
            self.perdus_a_signaler += 1;
            return;
        }
        self.en_cours_n += 1;
    }

    /// Chiffre ce qui attend et l'écrit. Une erreur laisse l'écrivain en état
    /// de reprendre : le prochain appel termine d'abord le lot interrompu.
    pub fn vider(&mut self) -> Result<()> {
        self.ecrire_file()?;
        if self.perdus_a_signaler > 0 {
            let note = Evenement::Note {
                t: millis_depuis(self.depart),
                text: format!("{} events lost", self.perdus_a_signaler),
            };
            self.perdus_a_signaler = 0;
            self.ajouter(&note);
        }
        self.chiffrer_en_cours()?;
        self.ecrire_file()
    }

    /// Rend durable ce qui est écrit (`sync_data`) : après [`Ecrivain::vider`],
    /// les lots ne sont que dans le cache du système, qu'une coupure de
    /// courant perd. Sans effet sur un écrivain injecté (tests).
    ///
    /// # Errors
    /// La synchronisation refusée par le système (disque retiré, erreur
    /// d'entrée-sortie différée).
    pub fn synchroniser(&mut self) -> Result<()> {
        if let Some(f) = &self.synchro {
            #[cfg(test)]
            noter_synchronisation(&self.chemin);
            f.sync_data()
                .with_context(|| format!("synchronisation de {}", self.chemin.display()))?;
        }
        Ok(())
    }

    /// Clôt la session par un événement `end`, et la rend durable : l'index
    /// note ensuite le sceau final, qu'une coupure de courant ne doit pas
    /// faire passer pour une fin retirée. Une erreur laisse un fichier
    /// lisible, qui se relira « tronqué ».
    pub fn clore(mut self, reason: &str) -> Result<FinSession> {
        self.vider()?;
        let evenements = self.evenements_chiffres;
        let fin = Evenement::End {
            t: millis_depuis(self.depart),
            reason: reason.to_owned(),
            events: evenements,
            chain: data_encoding::HEXLOWER.encode(&self.chaine),
        };
        // `end` part seul dans le dernier lot : son empreinte `chain` est alors
        // celle du lot qui le précède, celle que le clair de son propre lot
        // porte en tête, et la relecture n'a qu'à comparer les deux.
        self.ajouter(&fin);
        self.chiffrer_en_cours()?;
        self.ecrire_file()?;
        self.synchroniser()?;
        Ok(FinSession {
            chemin: self.chemin.clone(),
            sceau: self.sceau,
            evenements,
            evenements_perdus: self.perdus,
        })
    }

    /// Découpe ce qui attend en lots d'au plus [`LOT_MAX`] octets de clair
    /// (une ligne plus grande part seule) et les chiffre dans la file.
    fn chiffrer_en_cours(&mut self) -> Result<()> {
        if self.en_cours.is_empty() {
            return Ok(());
        }
        let mut tampon = std::mem::take(&mut self.en_cours);
        self.evenements_chiffres += std::mem::take(&mut self.en_cours_n);
        let mut debut = 0;
        while debut < tampon.len() {
            let mut fin = debut;
            while fin < tampon.len() {
                let fin_ligne = tampon[fin..]
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(tampon.len(), |p| fin + p + 1);
                if fin > debut && 32 + (fin_ligne - debut) > LOT_MAX {
                    break;
                }
                fin = fin_ligne;
            }
            self.chiffrer_lot(&tampon[debut..fin])?;
            debut = fin;
        }
        // Le tampon garde sa capacité d'un vidage à l'autre (une allocation
        // par vidage, toutes les 8 ms, pour rien). Seule la partie utilisée
        // est effacée : le reste de la capacité l'a été au vidage précédent,
        // ou n'a jamais servi. Après une rafale, il est rendu (et effacé en
        // entier par `Zeroizing`).
        if tampon.capacity() <= CAPACITE_GARDEE {
            tampon.as_mut_slice().zeroize();
            tampon.clear();
            self.en_cours = tampon;
        }
        Ok(())
    }

    fn chiffrer_lot(&mut self, lignes: &[u8]) -> Result<()> {
        let mut clair = Zeroizing::new(Vec::with_capacity(32 + lignes.len()));
        clair.extend_from_slice(&self.chaine);
        clair.extend_from_slice(lignes);
        let chiffre = self
            .chiffreur
            .encrypt(
                &nonce(self.prefixe, self.seq),
                Payload {
                    msg: &clair,
                    aad: &associe(&self.session, self.seq),
                },
            )
            .map_err(|_| anyhow!("chiffrement du lot {} impossible", self.seq))?;
        // Impossible depuis `EVENEMENT_MAX` (un lot fait au plus 1 Mio, ou un
        // seul événement de 16 Mio) ; vérifié quand même plutôt que tronqué.
        let longueur = u32::try_from(chiffre.len()).context("lot de journal de plus de 4 Gio")?;
        let mut octets = Vec::with_capacity(4 + chiffre.len());
        octets.extend_from_slice(&longueur.to_le_bytes());
        octets.extend_from_slice(&chiffre);
        self.chaine = sha2::Sha256::digest(&*clair).into();
        self.seq += 1;
        self.file.push_back(LotChiffre {
            octets,
            sceau: Sceau {
                seq: self.seq,
                chain: self.chaine,
            },
        });
        Ok(())
    }

    /// Écrit la file, en reprenant le premier lot là où une erreur l'avait
    /// laissé.
    fn ecrire_file(&mut self) -> Result<()> {
        while let Some(lot) = self.file.front() {
            while self.ecrits_du_premier < lot.octets.len() {
                match self.sortie.write(&lot.octets[self.ecrits_du_premier..]) {
                    Ok(0) => bail!(
                        "écriture du journal {} impossible : rien n'a été écrit",
                        self.chemin.display()
                    ),
                    Ok(n) => self.ecrits_du_premier += n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => {
                        return Err(anyhow::Error::new(e)
                            .context(format!("écriture du journal {}", self.chemin.display())));
                    }
                }
            }
            self.sceau = lot.sceau;
            self.ecrits_du_premier = 0;
            self.file.pop_front();
        }
        self.sortie
            .flush()
            .with_context(|| format!("vidage du journal {}", self.chemin.display()))
    }

    /// Chiffre et écrit `lignes` telles quelles comme un lot (chaîne et
    /// numérotation comprises), sans passer par la sérialisation des
    /// événements : la cible de fuzzing `journal_relire` fabrique ainsi des
    /// lots authentiques dont le clair est quelconque, pour que le lecteur
    /// JSON Lines d'un lot soit secoué et pas seulement l'en-tête (le fuzzer
    /// ne sait pas forger une étiquette AES-GCM). Jamais dans un binaire
    /// publié : `cfg(fuzzing)` n'est posé que par cargo-fuzz.
    ///
    /// # Errors
    /// Celles de l'écriture.
    #[cfg(any(test, fuzzing))]
    #[doc(hidden)]
    pub fn ecrire_lot_brut(&mut self, lignes: &[u8]) -> Result<()> {
        self.chiffrer_lot(lignes)?;
        self.ecrire_file()
    }

    /// L'identifiant de session, en hexadécimal : celui du nom du fichier.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Où la session s'écrit.
    #[must_use]
    pub fn chemin(&self) -> &Path {
        &self.chemin
    }

    /// Le fichier a changé de nom sous l'écrivain (l'index, publié après son
    /// premier lot) : [`Ecrivain::chemin`] le suit.
    pub(crate) fn renomme(&mut self, chemin: PathBuf) {
        self.chemin = chemin;
    }

    /// Le sceau du dernier lot écrit en entier : un lot à moitié écrit (disque
    /// plein) n'y compte pas.
    ///
    /// « Écrit » veut dire remis au système, pas encore sur le disque : un
    /// sceau noté dans l'index alors que ses lots ne sont qu'en cache ferait
    /// passer une coupure de courant pour une fin retirée (« altérée »).
    /// D'où le protocole de scellement, toutes les 60 s : [`Ecrivain::vider`]
    /// puis [`Ecrivain::synchroniser`] la session, **ensuite**
    /// `Index::sceller` avec ce sceau, puis `Index::vider` (qui synchronise
    /// l'index). La clôture, elle, synchronise d'elle-même avant de rendre
    /// son sceau final à `Index::close`.
    #[must_use]
    pub fn sceau(&self) -> Sceau {
        self.sceau
    }

    /// Événements jetés depuis l'ouverture, faute d'avoir pu écrire.
    #[must_use]
    pub fn evenements_perdus(&self) -> u64 {
        self.perdus
    }

    /// L'instant d'ouverture, origine des champs `t` : un appelant qui note
    /// ses événements avec leur heure (`millis_depuis`) part du même zéro que
    /// l'`end` de l'écrivain.
    #[must_use]
    pub fn depart(&self) -> Instant {
        self.depart
    }

    /// Une copie du descripteur du fichier, pour rendre durable ce qui est
    /// écrit **sans tenir l'écrivain** : le scellement d'un journal vivant
    /// (toutes les 60 s) vide l'écrivain sous le verrou de l'onglet, relève
    /// son sceau, puis synchronise par cette copie une fois le verrou rendu.
    /// `sync_data` peut prendre des centaines de millisecondes sur un disque
    /// chargé, et la frappe suivante attendrait ce verrou. `None` sur un
    /// écrivain injecté (tests), ou si le système refuse la copie.
    #[must_use]
    pub fn descripteur_de_synchronisation(&self) -> Option<std::fs::File> {
        self.synchro.as_ref().and_then(|f| f.try_clone().ok())
    }
}

/// Les chemins synchronisés (fichiers et répertoires), pour que les tests
/// voient la durabilité qu'aucune assertion sur le contenu ne montre.
#[cfg(test)]
pub(crate) static SYNCHRONISATIONS: std::sync::Mutex<Vec<PathBuf>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn noter_synchronisation(chemin: &Path) {
    SYNCHRONISATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(chemin.to_owned());
}

/// Rend durable une création ou un renommage dans `dir` (au mieux : sous
/// Windows, un répertoire ne s'ouvre pas ainsi, et NTFS journalise déjà ses
/// métadonnées).
pub(super) fn synchroniser_repertoire(dir: &Path) {
    #[cfg(test)]
    noter_synchronisation(dir);
    #[cfg(unix)]
    if let Err(e) = std::fs::File::open(dir).and_then(|f| f.sync_all()) {
        tracing::warn!("synchronisation de {} : {e}", dir.display());
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Crée `mois` et ses parents jusqu'à `racine` en 0700, et resserre ceux qui
/// existaient déjà : le journal ne regarde que son propriétaire.
pub(super) fn creer_repertoires(racine: &Path, mois: &Path) -> Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        b.mode(0o700);
    }
    b.create(mois)
        .with_context(|| format!("création de {}", mois.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut r = Some(mois);
        while let Some(p) = r {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700))
                .with_context(|| format!("droits de {}", p.display()))?;
            if p == racine {
                break;
            }
            r = p.parent();
        }
    }
    #[cfg(not(unix))]
    let _ = racine;
    Ok(())
}

/// Lit au plus `buf.len()` octets ; rend combien, moins seulement en fin de
/// fichier.
fn lire_jusqu_a(r: &mut impl std::io::Read, buf: &mut [u8]) -> Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(anyhow::Error::new(e).context("lecture du journal")),
        }
    }
    Ok(n)
}

/// Relit une session avec l'une des clés maîtresses connues.
///
/// Rend une erreur quand le fichier ne peut pas être relu du tout (ce n'est
/// pas un journal, version inconnue, clé absente du trousseau) ; sinon une
/// [`Relecture`] dont l'état dit si la session est intacte, tronquée ou
/// altérée, avec les événements jusqu'au dernier lot valide.
pub fn relire(chemin: &Path, cles: &[CleMaitresse]) -> Result<Relecture> {
    relire_attendu(chemin, cles, id_du_nom(chemin))
}

/// Relit un index scellé : même format, identifiant de session nul, que son
/// nom (`index.avj`, `index-AAAAMMJJ.avj`) ne porte pas.
pub(crate) fn relire_index(chemin: &Path, cles: &[CleMaitresse]) -> Result<Relecture> {
    let attendu = data_encoding::HEXLOWER.encode(&SESSION_INDEX);
    relire_attendu(chemin, cles, Some(&attendu))
}

/// [`relire`], l'identifiant de session attendu fourni (`None` : un nom qui
/// n'en porte aucun, donc altéré). Les frappes retenues à l'écriture sont
/// rassemblées ([`super::retenue::rassembler`]) une fois les lots vérifiés :
/// le compte de `end` porte sur les événements tels qu'écrits.
fn relire_attendu(
    chemin: &Path,
    cles: &[CleMaitresse],
    attendu: Option<&str>,
) -> Result<Relecture> {
    let mut relecture = relire_tel_qu_ecrit(chemin, cles, attendu)?;
    super::retenue::rassembler(&mut relecture.evenements);
    Ok(relecture)
}

/// Les événements d'une session **tels qu'écrits**, sans rassembler les
/// frappes retenues : pour les tests qui vérifient ce que le fichier porte
/// vraiment, `in_text` en double ou discordants compris, que la relecture
/// ordinaire écarte.
///
/// # Errors
/// Celles de [`relire`].
#[cfg(any(test, feature = "outils-de-test"))]
#[doc(hidden)]
pub fn relire_brut(chemin: &Path, cles: &[CleMaitresse]) -> Result<Relecture> {
    relire_tel_qu_ecrit(chemin, cles, id_du_nom(chemin))
}

/// La relecture des lots, événements tels qu'écrits.
fn relire_tel_qu_ecrit(
    chemin: &Path,
    cles: &[CleMaitresse],
    attendu: Option<&str>,
) -> Result<Relecture> {
    let fichier = std::fs::File::open(chemin)
        .with_context(|| format!("ouverture de {}", chemin.display()))?;
    let mut r = std::io::BufReader::new(fichier);
    let (entete, candidates) = lire_entete(&mut r, chemin, cles)?;

    let mut relecture = Relecture {
        etat: Etat::Tronquee,
        id: data_encoding::HEXLOWER.encode(&entete[SESSION]),
        evenements: Vec::new(),
        dernier_sceau: Sceau::default(),
    };
    // Plusieurs clés peuvent porter le même identifiant (import, trousseau
    // reconstruit) : chacune est essayée, l'authentification de l'enveloppe
    // dit laquelle est la bonne.
    let Some(cle) = candidates
        .iter()
        .find_map(|maitresse| desenvelopper(&entete, maitresse))
    else {
        relecture.etat = Etat::Alteree(
            "la clé de fichier ne se déchiffre pas : en-tête modifié, ou clé \
             maîtresse du même identifiant mais différente"
                .into(),
        );
        return Ok(relecture);
    };
    // L'identifiant de session de l'en-tête est authentifié, celui du nom ne
    // l'est pas : sans cette comparaison, la session Y copiée sous le nom de X
    // se relirait intacte avec le contenu de Y. L'index scellé désigne les
    // sessions par leur nom.
    if attendu != Some(relecture.id.as_str()) {
        relecture.etat = Etat::Alteree(format!(
            "le nom du fichier ne porte pas l'identifiant de sa session ({})",
            relecture.id
        ));
        return Ok(relecture);
    }
    let chiffreur = chiffreur(cle.octets());
    let mut prefixe = [0u8; 4];
    prefixe.copy_from_slice(&entete[PREFIXE]);
    let mut session = [0u8; 16];
    session.copy_from_slice(&entete[SESSION]);

    let mut fin_vue = false;
    loop {
        let mut longueur = [0u8; 4];
        let lus = lire_jusqu_a(&mut r, &mut longueur)?;
        let seq = relecture.dernier_sceau.seq;
        // Après `end`, le moindre octet est une altération, même trop court
        // pour une longueur : il passerait sinon pour un vidage interrompu.
        if fin_vue && lus > 0 {
            relecture.etat = Etat::Alteree(format!("données après l'événement end (lot {seq})"));
            return Ok(relecture);
        }
        match lus {
            0 => break,
            4 => {}
            // Une longueur coupée : le dernier vidage interrompu.
            _ => return Ok(relecture),
        }
        let n = u32::from_le_bytes(longueur);
        // Une longueur démesurée devant un fichier creux ferait lire des
        // gigaoctets avant que l'authentification n'échoue : refusée avant
        // toute lecture.
        if n > LOT_CHIFFRE_MAX {
            relecture.etat =
                Etat::Alteree(format!("lot {seq} : longueur invraisemblable ({n} octets)"));
            return Ok(relecture);
        }
        // `take` plutôt qu'une allocation de `n` octets : une longueur
        // modifiée ne fait pas réserver d'un coup, la lecture s'arrête à la fin
        // du fichier.
        let mut lot = Zeroizing::new(Vec::new());
        std::io::Read::by_ref(&mut r)
            .take(u64::from(n))
            .read_to_end(&mut lot)
            .context("lecture du journal")?;
        if lot.len() < n as usize {
            return Ok(relecture);
        }
        if chiffreur
            .decrypt_in_place(&nonce(prefixe, seq), &associe(&session, seq), &mut *lot)
            .is_err()
        {
            relecture.etat = Etat::Alteree(format!(
                "lot {seq} : authentification impossible (lot modifié, déplacé, dupliqué ou retiré)"
            ));
            return Ok(relecture);
        }
        let clair: &[u8] = &lot;
        if clair.len() < 32 || clair[..32] != relecture.dernier_sceau.chain {
            relecture.etat = Etat::Alteree(format!("lot {seq} : chaîne rompue"));
            return Ok(relecture);
        }
        let precedents = relecture.evenements.len() as u64;
        let mut evenements =
            match evenements_du_lot(clair, seq, precedents, &relecture.dernier_sceau) {
                Ok((evenements, fin)) => {
                    fin_vue = fin;
                    evenements
                }
                Err(raison) => {
                    relecture.etat = Etat::Alteree(raison);
                    return Ok(relecture);
                }
            };
        relecture.evenements.append(&mut evenements);
        relecture.dernier_sceau = Sceau {
            seq: seq + 1,
            chain: sha2::Sha256::digest(clair).into(),
        };
    }
    if fin_vue {
        relecture.etat = Etat::Intacte;
    }
    Ok(relecture)
}

/// L'identifiant de session que porte le nom `AAAAMMJJ-HHMMSS-<id>.avj`.
pub(crate) fn id_du_nom(chemin: &Path) -> Option<&str> {
    let nom = chemin.file_name()?.to_str()?.strip_suffix(".avj")?;
    let (_, id) = nom.rsplit_once('-')?;
    (id.len() == 32 && id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))).then_some(id)
}

/// L'en-tête d'un journal, et les clés maîtresses qui portent son
/// identifiant de clé (au moins une).
fn lire_entete<'c>(
    r: &mut impl std::io::Read,
    chemin: &Path,
    cles: &'c [CleMaitresse],
) -> Result<([u8; TAILLE_ENTETE], Vec<&'c CleMaitresse>)> {
    let mut entete = [0u8; TAILLE_ENTETE];
    let lus = lire_jusqu_a(r, &mut entete)?;
    if lus < 4 || &entete[..4] != MAGIE {
        bail!(
            "{} n'est pas un journal de session Avash (signature AVJ1 absente)",
            chemin.display()
        );
    }
    if lus < TAILLE_ENTETE {
        bail!("{} : en-tête de journal incomplet", chemin.display());
    }
    let version = u16::from_le_bytes([entete[4], entete[5]]);
    if version != VERSION_SESSION && version != VERSION_INDEX {
        bail!(
            "{} : version {version} du format de journal inconnue",
            chemin.display()
        );
    }
    let id = &entete[ID_CLE];
    let candidates: Vec<&CleMaitresse> = cles.iter().filter(|c| c.id == id).collect();
    if candidates.is_empty() {
        bail!(
            "{} est chiffré par la clé du journal {}, absente du trousseau : \
             il ne se relit qu'avec elle (importer la clé exportée)",
            chemin.display(),
            data_encoding::HEXLOWER.encode(id)
        );
    }
    Ok((entete, candidates))
}

/// Les événements du clair d'un lot (chaîne déjà vérifiée), et si le lot
/// porte l'événement `end`. `precedents` compte les événements des lots
/// d'avant, `sceau` est celui du lot d'avant. Une erreur donne la raison de
/// l'altération.
fn evenements_du_lot(
    clair: &[u8],
    seq: u64,
    precedents: u64,
    sceau: &Sceau,
) -> std::result::Result<(Vec<Evenement>, bool), String> {
    let lignes: Vec<&[u8]> = clair[32..]
        .split(|&b| b == b'\n')
        .filter(|l| !l.is_empty())
        .collect();
    let mut evenements = Vec::with_capacity(lignes.len());
    let mut fin = false;
    for (i, ligne) in lignes.iter().enumerate() {
        let e = serde_json::from_slice::<Evenement>(ligne)
            .map_err(|_| format!("lot {seq} : événement illisible"))?;
        if let Evenement::End { events, chain, .. } = &e {
            // `end` clôt le dernier lot, seul ou en dernier : il compte ce qui
            // le précède et cite l'empreinte du lot d'avant, celle que son
            // propre lot porte en tête.
            let attendue = data_encoding::HEXLOWER.encode(&sceau.chain);
            if i + 1 != lignes.len()
                || *events != precedents + evenements.len() as u64
                || *chain != attendue
            {
                return Err(format!(
                    "lot {seq} : l'événement end ne concorde pas avec la session"
                ));
            }
            fin = true;
        }
        evenements.push(e);
    }
    Ok((evenements, fin))
}

/// La clé de fichier, si l'enveloppe se déchiffre sous `maitresse`.
fn desenvelopper(entete: &[u8; TAILLE_ENTETE], maitresse: &CleMaitresse) -> Option<CleFichier> {
    let mut tampon = Zeroizing::new(entete[CLE_ENVELOPPEE].to_vec());
    let mut nonce_enveloppe = [0u8; 12];
    nonce_enveloppe.copy_from_slice(&entete[NONCE_ENVELOPPE]);
    chiffreur(maitresse.octets())
        .decrypt_in_place(
            &nonce_enveloppe.into(),
            &associe_enveloppe(entete),
            &mut *tampon,
        )
        .ok()?;
    let mut cle = super::octets_vierges();
    cle.copy_from_slice(tampon.get(..32)?);
    Some(CleFichier::depuis(cle))
}
/// Ce que seul ce module voit : le tampon d'attente de l'écrivain et son
/// écriture effacée. Les tests du format sont dans `tests_format.rs`.
#[cfg(test)]
mod tests_internes {
    use super::*;

    fn ecrire(tampon: &mut Zeroizing<Vec<u8>>, octets: &[u8]) {
        Efface {
            tampon,
            limite: 1 << 10,
        }
        .write_all(octets)
        .unwrap();
    }

    /// Le tampon des frappes en clair ne grandit jamais par la réallocation
    /// de `Vec`, qui libère l'ancienne zone sans l'effacer : il est recopié
    /// dans un tampon neuf, l'ancien s'effaçant en partant. La trace visible
    /// en est la capacité, celle que ce code réserve (le besoin, ou le double
    /// de la capacité d'avant) et non celle que `Vec` aurait choisie.
    #[test]
    fn le_tampon_efface_grandit_par_un_tampon_neuf_a_la_capacite_choisie() {
        let mut tampon = Zeroizing::new(Vec::new());
        ecrire(&mut tampon, b"abc");
        assert_eq!(tampon.capacity(), 3, "le besoin, au premier octet");
        ecrire(&mut tampon, b"d");
        assert_eq!(tampon.capacity(), 6, "puis le double");
        ecrire(&mut tampon, b"ef");
        assert_eq!(tampon.capacity(), 6, "plein tout juste : rien ne bouge");
        ecrire(&mut tampon, &[b'x'; 20]);
        assert_eq!(tampon.capacity(), 26, "le besoin quand il passe le double");
        assert_eq!(&tampon[..6], b"abcdef");
        assert_eq!(tampon.len(), 26);
    }

    /// Le tampon d'attente sert d'un vidage à l'autre (un vidage toutes les
    /// 8 ms : pas d'allocation à chaque fois) tant qu'il tient en deux lots,
    /// et il est rendu après une rafale plus grosse, pour ne pas immobiliser
    /// sa mémoire jusqu'à la fin de la session.
    #[test]
    fn le_tampon_d_attente_est_garde_jusqu_a_deux_lots_et_rendu_apres_une_rafale() {
        let sortie = |n: usize| Evenement::Out {
            t: 0,
            data: "x".repeat(n),
        };
        let mut e = Ecrivain::creer(
            Path::new("/nulle-part"),
            &CleMaitresse::aleatoire(),
            SystemTime::UNIX_EPOCH,
            Box::new(std::io::sink()),
        )
        .unwrap();
        e.noter(sortie(600 << 10));
        let capacite = e.en_cours.capacity();
        assert!(
            capacite > LOT_MAX + 2 && capacite <= 2 * LOT_MAX,
            "le décor : un tampon de plus d'un lot et d'au plus deux ({capacite})"
        );
        e.vider().unwrap();
        assert!(e.en_cours.is_empty());
        assert_eq!(
            e.en_cours.capacity(),
            capacite,
            "gardé pour le vidage suivant"
        );

        e.noter(sortie(3 << 20));
        assert!(e.en_cours.capacity() > 2 * LOT_MAX, "le décor : une rafale");
        e.vider().unwrap();
        assert_eq!(e.en_cours.capacity(), 0, "rendu après la rafale");
    }

    /// Un lecteur qui rejoue une suite de réponses, puis la fin de fichier,
    /// et compte les lectures qu'on lui demande.
    struct Lecteur {
        reponses: VecDeque<std::io::Result<&'static [u8]>>,
        appels: usize,
    }

    impl Lecteur {
        fn nouveau(reponses: impl IntoIterator<Item = std::io::Result<&'static [u8]>>) -> Self {
            Self {
                reponses: reponses.into_iter().collect(),
                appels: 0,
            }
        }
    }

    impl std::io::Read for Lecteur {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.appels += 1;
            match self.reponses.pop_front() {
                None => Ok(0),
                Some(Err(e)) => Err(e),
                Some(Ok(octets)) => {
                    let n = octets.len().min(buf.len());
                    buf[..n].copy_from_slice(&octets[..n]);
                    if n < octets.len() {
                        self.reponses.push_front(Ok(&octets[n..]));
                    }
                    Ok(n)
                }
            }
        }
    }

    /// Une lecture interrompue par un signal (`EINTR`) est reprise sur place :
    /// prise pour une erreur, elle rendrait un journal sain illisible le
    /// temps d'un signal. Et le tampon une fois plein, plus rien n'est
    /// demandé au fichier : une lecture de plus irait chercher (ou attendre)
    /// des octets qui ne sont pas ceux de ce champ.
    #[test]
    fn une_lecture_interrompue_est_reprise_et_s_arrete_au_tampon_plein() {
        let mut lecteur = Lecteur::nouveau([
            Ok(&b"AV"[..]),
            Err(std::io::ErrorKind::Interrupted.into()),
            Ok(&b"J1suite"[..]),
        ]);
        let mut tampon = [0u8; 4];
        assert_eq!(lire_jusqu_a(&mut lecteur, &mut tampon).unwrap(), 4);
        assert_eq!(&tampon, b"AVJ1");
        assert_eq!(lecteur.appels, 3, "aucune lecture une fois le tampon plein");

        // La suite attend toujours son lecteur, jusqu'à la fin du fichier.
        let mut tampon = [0u8; 8];
        assert_eq!(lire_jusqu_a(&mut lecteur, &mut tampon).unwrap(), 5);
        assert_eq!(&tampon[..5], b"suite");
    }

    /// Toute autre erreur de lecture remonte : avalée, elle ferait passer un
    /// disque qui lâche pour une fin de fichier, donc une session altérée
    /// pour une session seulement tronquée.
    #[test]
    fn une_erreur_de_lecture_remonte_au_lieu_d_etre_reprise() {
        let mut lecteur = Lecteur::nouveau([
            Ok(&b"AV"[..]),
            Err(std::io::Error::other("disque retiré")),
            Ok(&b"J1"[..]),
        ]);
        let mut tampon = [0u8; 4];
        let erreur = lire_jusqu_a(&mut lecteur, &mut tampon).unwrap_err();
        let erreur = format!("{erreur:#}");
        assert!(erreur.contains("lecture du journal"), "{erreur}");
        assert!(erreur.contains("disque retiré"), "{erreur}");
    }

    /// Un lot authentique (bonne clé, bon numéro) qui ne cite pas l'empreinte
    /// du lot d'avant rompt la chaîne, quelle que soit sa taille : la session
    /// est altérée à cet endroit et se lit jusqu'au lot précédent. Sans cette
    /// comparaison, seule l'authentification de chaque lot tiendrait, et
    /// l'empreinte finale de `end` ne prouverait plus rien de ce qui précède.
    #[test]
    fn un_lot_authentique_qui_ne_cite_pas_le_precedent_rompt_la_chaine() {
        let dir = std::env::temp_dir().join(format!("avash-avj-chaine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cle = CleMaitresse::aleatoire();
        let mut e = Ecrivain::creer_fichier(&dir, &cle, SystemTime::UNIX_EPOCH).unwrap();
        e.noter(Evenement::Out {
            t: 1,
            data: "a".into(),
        });
        e.vider().unwrap();
        // L'écrivain oublie où en est sa chaîne : le lot suivant est chiffré
        // et numéroté comme il faut, mais cite une autre empreinte.
        e.chaine[0] ^= 1;
        e.ecrire_lot_brut(b"{\"k\":\"out\",\"t\":2,\"data\":\"b\"}\n")
            .unwrap();
        let relu = relire(e.chemin(), &[cle]);
        let _ = std::fs::remove_dir_all(&dir);
        let relu = relu.unwrap();
        assert_eq!(relu.etat, Etat::Alteree("lot 1 : chaîne rompue".into()));
        assert_eq!(relu.evenements.len(), 1);
        assert_eq!(relu.dernier_sceau.seq, 1);
    }
}
