//! Les clés maîtresses du journal : où elles vivent, comment elles se
//! sauvegardent et se renouvellent (conception du 28 novembre 2026, 6.3 et
//! 6.9).
//!
//! Un **jeu de clés** est une liste de clés identifiées dont une seule est
//! courante : les nouvelles sessions s'écrivent sous la courante, les
//! anciennes se relisent avec n'importe laquelle du jeu. Renouveler ajoute une
//! courante et garde les autres ; importer ajoute sans jamais remplacer.
//!
//! Trois provenances, dans l'ordre où Avash les essaie :
//!
//! 1. le **trousseau** du système (compte [`COMPTE_TROUSSEAU`] du service
//!    `avash`), qui garde le jeu en JSON clair : le trousseau est le coffre ;
//! 2. une **phrase de passe**, quand le trousseau ne répond pas (Linux sans
//!    Secret Service, Flatpak) : le jeu est chiffré dans `keys.avk` ;
//! 3. une clé **éphémère**, si l'utilisateur refuse la phrase : les sessions
//!    s'enregistrent chiffrées quand même, mais deviennent illisibles à la
//!    fermeture d'Avash.
//!
//! Rien n'est jamais écrit en clair hors du trousseau. Le format de `keys.avk`
//! et de l'export est le même :
//!
//! ```text
//! "AVK1" | sel [16] | m u32 LE (Kio) | t u32 LE | p u32 LE | nonce [12]
//! | AES-256-GCM du JSON du jeu
//!     clé     = Argon2id(phrase, sel, m, t, p), 32 octets
//!     associé = les 44 octets d'en-tête qui précèdent
//! JSON : {"current": hex, "keys": [{"id": hex, "key": hex}]}
//! ```

use super::CleMaitresse;
use aes_gcm::aead::{Aead as _, Payload};
use aes_gcm::{Aes256Gcm, KeyInit as _};
use anyhow::{anyhow, bail, Context as _, Result};
use data_encoding::{HEXLOWER, HEXLOWER_PERMISSIVE};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use zeroize::{Zeroize as _, Zeroizing};

/// Le compte du trousseau (service `avash`) qui garde le jeu de clés. Le nom
/// ne peut pas être celui d'un hôte : les comptes des mots de passe sont de la
/// forme `utilisateur@hôte:port`, celui-ci n'a ni `@` ni `:`.
pub const COMPTE_TROUSSEAU: &str = "journal-keyring";

/// Le fichier du jeu de clés sous phrase de passe, à la racine du journal.
pub const FICHIER_PHRASE: &str = "keys.avk";

const MAGIE: &[u8; 4] = b"AVK1";
const SEL: std::ops::Range<usize> = 4..20;
const M: std::ops::Range<usize> = 20..24;
const T: std::ops::Range<usize> = 24..28;
const P: std::ops::Range<usize> = 28..32;
const NONCE: std::ops::Range<usize> = 32..44;
const TAILLE_ENTETE: usize = 44;
const TAILLE_ETIQUETTE: usize = 16;

/// Argon2id à 64 Mio, 3 passes, 1 voie : la première recommandation de la
/// RFC 9106 pour les postes où 2 Gio sont de trop. La dérivation ne sert qu'à
/// l'ouverture d'Avash, à l'export et à l'import : son coût ne se paie pas
/// pendant une session.
const M_KIO: u32 = 64 * 1024;
const T_PASSES: u32 = 3;
const P_VOIES: u32 = 1;

/// Plafonds acceptés à la lecture. Les paramètres sont lus dans l'en-tête,
/// donc choisis par qui a fabriqué le fichier : sans plafond, un fichier
/// d'import qui réclame 4 Tio de mémoire épuisait la RAM avant même que la
/// phrase soit jugée. Les planchers sont nos propres valeurs : un fichier
/// affaibli (réécrit avec m = 8 Kio) n'est jamais accepté, et une version
/// future pourra monter jusqu'au plafond sans casser cette lecture.
const M_KIO_MAX: u32 = 256 * 1024;
const T_PASSES_MAX: u32 = 16;
const P_VOIES_MAX: u32 = 8;

/// Un `keys.avk` ou un export ne pèse que quelques centaines d'octets par clé ;
/// au-delà de ce plafond, ce n'en est pas un, et on ne le charge pas en entier.
const TAILLE_MAX: u64 = 1 << 20;

/// Un jeu de clés maîtresses : la courante, et toutes celles qui relisent les
/// anciennes sessions.
///
/// Les champs sont publics pour les tests et pour l'état applicatif ; les
/// fonctions de ce module rendent toujours un jeu cohérent (la courante est
/// dans la liste, chaque identifiant n'y figure qu'une fois). Le `Debug` des
/// clés ne montre que leur identifiant.
#[derive(Clone, Debug)]
pub struct JeuDeCles {
    /// Identifiant de la clé sous laquelle s'écrivent les nouvelles sessions.
    pub courante: [u8; 8],
    /// Toutes les clés connues, la courante comprise.
    pub cles: Vec<CleMaitresse>,
}

impl JeuDeCles {
    /// Un jeu neuf d'une seule clé, courante.
    fn neuf() -> Self {
        let cle = CleMaitresse::aleatoire();
        Self {
            courante: cle.id,
            cles: vec![cle],
        }
    }

    /// La clé courante, `None` si le jeu a été rendu incohérent à la main.
    #[must_use]
    pub fn cle_courante(&self) -> Option<&CleMaitresse> {
        self.cles.iter().find(|c| c.id == self.courante)
    }

    fn connait(&self, id: [u8; 8]) -> bool {
        self.cles.iter().any(|c| c.id == id)
    }
}

/// D'où vient le jeu de clés, donc où l'enregistrer après un changement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provenance {
    /// Le trousseau du système.
    Trousseau,
    /// `keys.avk`, sous la phrase de passe du journal.
    PhraseDePasse,
    /// En mémoire seulement : perdu à la fermeture d'Avash.
    Ephemere,
}

/// Ce que rend [`charger_ou_creer`] : le jeu, d'où il vient, et s'il reste un
/// `keys.avk` à fusionner.
#[derive(Debug)]
pub struct Chargement {
    /// Le jeu de clés à utiliser.
    pub jeu: JeuDeCles,
    /// D'où il vient (toujours [`Provenance::Trousseau`] aujourd'hui).
    pub provenance: Provenance,
    /// Vrai quand le jeu vient du trousseau ET qu'un `keys.avk` existe.
    ///
    /// Quand le trousseau est le coffre, `keys.avk` n'existe pas (il n'en est
    /// jamais un miroir) : un `keys.avk` à côté d'un jeu du trousseau est donc
    /// toujours un jeu né pendant une panne du trousseau, sous lequel des
    /// sessions ont pu s'écrire. L'appelant demande la phrase et appelle
    /// [`fusionner_phrase`] ; sans cela, ces sessions resteraient illisibles.
    pub phrase_a_fusionner: bool,
}

/// Pourquoi [`charger_ou_creer`] ne rend pas de jeu.
///
/// Chaque cas appelle une réponse différente de l'appelant, d'où un type
/// plutôt qu'un message : un trousseau absent fait proposer la phrase de
/// passe (6.9) ; un jeu corrompu ne doit surtout pas être remplacé par un neuf
/// (tout l'historique deviendrait illisible) ; un jeu déjà sous phrase de passe
/// se rouvre par elle au lieu d'en créer un second.
#[derive(Debug)]
pub enum ErreurCles {
    /// Le trousseau ne répond pas, refuse l'écriture ou ne garde pas ce qu'on
    /// lui confie.
    TrousseauIndisponible(anyhow::Error),
    /// Le trousseau répond, mais ce qu'il garde sous [`COMPTE_TROUSSEAU`] n'est
    /// pas un jeu de clés lisible.
    JeuCorrompu(anyhow::Error),
    /// Le trousseau est vide mais `keys.avk` existe : le jeu des sessions déjà
    /// écrites est sous phrase de passe. Créer une clé ici en ferait une
    /// seconde courante, sans lien avec la première (Review Focus 5) :
    /// l'appelant demande la phrase, ouvre le jeu par [`ouvrir_par_phrase`],
    /// et peut le passer dans le trousseau par [`fusionner_phrase`].
    ProtegeParPhrase,
    /// Le trousseau est vide, et on ne peut pas savoir si `keys.avk` existe
    /// (droits du répertoire, disque en erreur) : dans le doute, aucune clé
    /// n'est créée.
    FichierInaccessible(anyhow::Error),
}

impl std::fmt::Display for ErreurCles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TrousseauIndisponible(e) => {
                write!(f, "trousseau indisponible pour le journal : {e:#}")
            }
            Self::JeuCorrompu(e) => {
                write!(
                    f,
                    "jeu de clés du journal illisible dans le trousseau : {e:#}"
                )
            }
            Self::ProtegeParPhrase => {
                f.write_str("le jeu de clés du journal est protégé par une phrase de passe")
            }
            Self::FichierInaccessible(e) => {
                write!(f, "fichier de clés du journal inaccessible : {e:#}")
            }
        }
    }
}

impl std::error::Error for ErreurCles {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::TrousseauIndisponible(e)
            | Self::JeuCorrompu(e)
            | Self::FichierInaccessible(e) => Some(e.as_ref()),
            Self::ProtegeParPhrase => None,
        }
    }
}

/// Le jeu du trousseau, créé (une clé courante) au premier lancement.
///
/// `dir_journal` est la racine du journal : on n'y écrit rien, on y regarde
/// seulement si `keys.avk` existe, pour ne pas créer une seconde courante à
/// côté d'un jeu sous phrase de passe, et pour signaler un jeu né pendant une
/// panne ([`Chargement::phrase_a_fusionner`]).
///
/// # Errors
/// [`ErreurCles::TrousseauIndisponible`] si le trousseau ne répond pas ou ne
/// garde pas le jeu neuf (la clé tirée est alors oubliée, jamais utilisée) ;
/// [`ErreurCles::JeuCorrompu`] si l'entrée existe mais ne se lit pas (elle
/// n'est pas touchée) ; [`ErreurCles::ProtegeParPhrase`] si le trousseau est
/// vide et que `keys.avk` existe ; [`ErreurCles::FichierInaccessible`] si le
/// trousseau est vide et que la présence de `keys.avk` ne peut être établie.
pub fn charger_ou_creer(dir_journal: &Path) -> Result<Chargement, ErreurCles> {
    let du_trousseau = |jeu| Chargement {
        jeu,
        provenance: Provenance::Trousseau,
        // Un `keys.avk` qu'on ne peut même pas examiner compte comme
        // présent : la fusion demandée dira ce qui ne va pas, là où
        // l'ignorer laisserait ses sessions illisibles sans un mot. Le jeu du
        // trousseau reste utilisable dans tous les cas.
        phrase_a_fusionner: phrase_presente(dir_journal).unwrap_or(true),
    };
    match crate::secrets::charger(COMPTE_TROUSSEAU) {
        Err(e) => Err(ErreurCles::TrousseauIndisponible(e)),
        Ok(Some(json)) => depuis_json(&json)
            .map(du_trousseau)
            .map_err(ErreurCles::JeuCorrompu),
        Ok(None) => {
            match phrase_presente(dir_journal) {
                Ok(false) => {}
                Ok(true) => return Err(ErreurCles::ProtegeParPhrase),
                Err(e) => return Err(ErreurCles::FichierInaccessible(e)),
            }
            let jeu = JeuDeCles::neuf();
            crate::secrets::save(COMPTE_TROUSSEAU, &en_json(&jeu))
                .map_err(ErreurCles::TrousseauIndisponible)?;
            // Relu aussitôt : un trousseau qui accepte l'écriture mais ne la
            // garde pas (collection de session, portefeuille qui se referme)
            // ferait naître une courante neuve à chaque lancement, et chaque
            // session deviendrait illisible au suivant.
            //
            // Limite connue : `save` écrase sans condition, et rien n'empêche
            // deux instances d'Avash de tourner ensemble. Deux instances
            // lancées au même instant sur un trousseau vierge peuvent donc
            // chacune ranger un jeu ; le dernier écrit reste, et les sessions
            // que l'autre instance écrirait sous le sien deviendraient
            // illisibles au lancement suivant. La relecture ne ferme pas cette
            // fenêtre (quelques millisecondes, au tout premier lancement
            // seulement), elle la rétrécit : une instance qui relit après
            // l'écriture de l'autre adopte son jeu.
            match crate::secrets::charger(COMPTE_TROUSSEAU) {
                Ok(Some(relu)) => depuis_json(&relu)
                    .map(du_trousseau)
                    .map_err(ErreurCles::JeuCorrompu),
                Ok(None) => Err(ErreurCles::TrousseauIndisponible(anyhow!(
                    "le trousseau n'a pas gardé le jeu de clés"
                ))),
                Err(e) => Err(ErreurCles::TrousseauIndisponible(e)),
            }
        }
    }
}

/// `keys.avk` existe-t-il ? Seul « introuvable » vaut non : tout ce qui porte
/// ce nom compte (`symlink_metadata` : même un lien cassé), et toute autre
/// erreur (droits, disque) est rendue telle quelle plutôt que prise pour une
/// absence, qui ferait créer une courante concurrente.
fn phrase_presente(dir_journal: &Path) -> Result<bool> {
    let chemin = chemin_phrase(dir_journal);
    match std::fs::symlink_metadata(&chemin) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(anyhow::Error::new(e).context(format!("examen de {}", chemin.display()))),
    }
}

/// Fusionne dans le jeu du trousseau celui de `keys.avk`, né pendant une
/// panne du trousseau ([`Chargement::phrase_a_fusionner`]), et rend le nombre
/// de clés ajoutées.
///
/// Scénario (relecture de la tâche 2) : un jeu A est dans le trousseau ; le
/// trousseau tombe ; l'utilisateur pose une phrase, un jeu B naît dans
/// `keys.avk` et des sessions s'écrivent sous B ; le trousseau revient et
/// rend A. Sans fusion, les sessions sous B devenaient illisibles en silence.
///
/// La courante du jeu du trousseau reste la courante. Le jeu fusionné est
/// rangé dans le trousseau et relu pour vérification ; `keys.avk` n'est
/// supprimé qu'ensuite, et `jeu` n'est remplacé que si le trousseau a gardé
/// la fusion. Sert aussi à passer dans le trousseau un jeu ouvert par
/// [`ouvrir_par_phrase`] après [`ErreurCles::ProtegeParPhrase`] : aucune clé
/// n'est alors ajoutée, mais `keys.avk` disparaît.
///
/// # Errors
/// Phrase incorrecte ou `keys.avk` illisible, clé contradictoire, trousseau
/// qui refuse ou ne garde pas le jeu (dans ces cas `jeu` et `keys.avk` sont
/// intacts), ou suppression de `keys.avk` impossible (le trousseau tient
/// alors déjà le jeu fusionné, et `jeu` aussi : la fusion se rejouera sans
/// rien ajouter).
pub fn fusionner_phrase(jeu: &mut JeuDeCles, dir_journal: &Path, phrase: &str) -> Result<usize> {
    let sous_phrase = ouvrir_par_phrase(dir_journal, phrase)?;
    let mut fusion = jeu.clone();
    let n = ajouter(&mut fusion, sous_phrase)?;
    ranger_et_verifier(&fusion)?;
    *jeu = fusion;
    let chemin = chemin_phrase(dir_journal);
    std::fs::remove_file(&chemin)
        .with_context(|| format!("suppression de {} après la fusion", chemin.display()))?;
    Ok(n)
}

/// Ouvre `keys.avk` par la phrase de passe.
///
/// # Errors
/// Fichier absent ou illisible, phrase incorrecte, fichier abîmé ou jeu
/// incohérent.
pub fn ouvrir_par_phrase(dir_journal: &Path, phrase: &str) -> Result<JeuDeCles> {
    let chemin = chemin_phrase(dir_journal);
    let donnees = lire_borne(&chemin)?;
    // Pas de `context` ici : son `Display` ne montrerait que le chemin, et
    // l'interface doit pouvoir dire « phrase incorrecte » tel quel.
    let json = dechiffrer(&donnees, phrase)?;
    depuis_json(&json)
}

/// Crée un jeu neuf sous phrase de passe dans `keys.avk` (0600, racine du
/// journal en 0700).
///
/// Le fichier est d'abord écrit en entier dans un temporaire 0600, puis lié
/// sous son nom par `hard_link`, qui échoue si le nom est pris : jamais
/// d'écrasement, et jamais de `keys.avk` vide. Relecture de la tâche 2 : écrit
/// directement par `create_new`, un plantage entre la création et l'écriture
/// laissait un `keys.avk` vide, donc `ProtegeParPhrase` à chaque lancement
/// sans aucun jeu lisible derrière. Un plantage laisse au pire un
/// `keys.avk.tmp-*` orphelin, chiffré, que rien ne lit.
///
/// # Errors
/// Phrase vide, `keys.avk` déjà présent (il n'est jamais écrasé : c'est le jeu
/// des sessions déjà écrites, il se rouvre par [`ouvrir_par_phrase`]), ou
/// échec d'écriture (rien n'est alors laissé sous le nom `keys.avk`).
pub fn creer_par_phrase(dir_journal: &Path, phrase: &str) -> Result<JeuDeCles> {
    let jeu = JeuDeCles::neuf();
    let donnees = exporter(&jeu, phrase)?;
    super::format::creer_repertoires(dir_journal, dir_journal)?;
    let chemin = chemin_phrase(dir_journal);
    let tmp = dir_journal.join(format!(
        "{FICHIER_PHRASE}.tmp-{:016x}",
        rand::random::<u64>()
    ));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let ecrit = options.open(&tmp).and_then(|mut f| {
        use std::io::Write as _;
        f.write_all(&donnees).and_then(|()| f.sync_all())
    });
    if let Err(e) = ecrit {
        let _ = std::fs::remove_file(&tmp);
        return Err(anyhow::Error::new(e).context(format!("écriture de {}", tmp.display())));
    }
    let lie = std::fs::hard_link(&tmp, &chemin);
    let _ = std::fs::remove_file(&tmp);
    match lie {
        Ok(()) => {
            // Le lien est une entrée de répertoire : sans synchroniser la
            // racine, une coupure de courant juste après pouvait perdre
            // `keys.avk` alors que des sessions s'écrivaient déjà sous sa clé,
            // donc illisibles pour toujours (revue finale de la phase 1).
            super::format::synchroniser_repertoire(dir_journal);
            Ok(jeu)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => bail!(
            "{} existe déjà : le jeu de clés s'ouvre par sa phrase de passe",
            chemin.display()
        ),
        Err(e) => Err(anyhow::Error::new(e).context(format!("création de {}", chemin.display()))),
    }
}

/// Un jeu d'une seule clé, gardé en mémoire et nulle part ailleurs.
#[must_use]
pub fn ephemere() -> JeuDeCles {
    JeuDeCles::neuf()
}

/// Le jeu chiffré par une phrase de passe, au format `AVK1` (celui de
/// `keys.avk`) : « Exporter la clé du journal ».
///
/// # Errors
/// Phrase vide, jeu incohérent (pas de courante) ou échec de la dérivation.
pub fn exporter(jeu: &JeuDeCles, phrase: &str) -> Result<Vec<u8>> {
    if jeu.cle_courante().is_none() {
        bail!("jeu de clés sans clé courante");
    }
    chiffrer(&en_json(jeu), phrase)
}

/// Ajoute à `jeu` les clés d'un export, et rend combien sont nouvelles.
///
/// Une clé déjà présente (même identifiant, mêmes octets) n'est pas
/// dupliquée, et la courante ne change pas : importer sert à relire des
/// journaux écrits ailleurs ou avant une perte, pas à changer de clé
/// d'écriture.
///
/// # Errors
/// Phrase incorrecte, export abîmé ou incohérent, ou clé de même identifiant
/// mais d'octets différents. Dans tous les cas, `jeu` n'est pas modifié.
pub fn importer(jeu: &mut JeuDeCles, donnees: &[u8], phrase: &str) -> Result<usize> {
    let json = dechiffrer(donnees, phrase)?;
    ajouter(jeu, depuis_json(&json)?)
}

/// Le cœur de [`importer`] et de [`fusionner_phrase`] : tout est vérifié avant
/// que `jeu` ne change.
fn ajouter(jeu: &mut JeuDeCles, autre: JeuDeCles) -> Result<usize> {
    let mut nouvelles = Vec::new();
    for cle in autre.cles {
        match jeu.cles.iter().find(|c| c.id == cle.id) {
            Some(connue) if connue.octets() == cle.octets() => {}
            // Deux clés sous un même identifiant : garder l'une ou l'autre en
            // silence rendrait illisibles les journaux écrits sous l'autre, et
            // la relecture choisit la clé par cet identifiant.
            Some(_) => bail!(
                "l'export contient une clé {} différente de celle du jeu : import refusé",
                cle.id_hex()
            ),
            None => nouvelles.push(cle),
        }
    }
    let n = nouvelles.len();
    jeu.cles.extend(nouvelles);
    Ok(n)
}

/// Fait d'une clé neuve la courante et garde les anciennes pour relire
/// (« Renouveler la clé », après une fuite). L'appelant enregistre ensuite le
/// jeu par [`enregistrer`].
pub fn renouveler(jeu: &mut JeuDeCles) {
    let cle = loop {
        let c = CleMaitresse::aleatoire();
        if !jeu.connait(c.id) {
            break c;
        }
    };
    jeu.courante = cle.id;
    jeu.cles.push(cle);
}

/// Range le jeu là d'où il vient, après un import ou un renouvellement.
///
/// - `Trousseau` : réécrit l'entrée du trousseau, puis la relit pour
///   vérifier qu'il l'a gardée ; `phrase` est ignorée et `keys.avk` n'est
///   jamais écrit. Quand le trousseau est le coffre, `keys.avk` n'existe pas :
///   un miroir divergerait au premier renouvellement, et un `keys.avk` à côté
///   d'un jeu du trousseau ne pourrait plus signifier « jeu né pendant une
///   panne, à fusionner » ([`Chargement::phrase_a_fusionner`]).
/// - `PhraseDePasse` : réécrit `keys.avk` (atomiquement, en 0600) sous
///   `phrase`, obligatoire.
/// - `Ephemere` : rien, par définition.
///
/// # Errors
/// Trousseau en échec, phrase absente ou vide sous `PhraseDePasse`, jeu
/// incohérent, ou échec d'écriture.
pub fn enregistrer(
    jeu: &JeuDeCles,
    provenance: &Provenance,
    dir_journal: &Path,
    phrase: Option<&str>,
) -> Result<()> {
    match provenance {
        Provenance::Ephemere => Ok(()),
        Provenance::Trousseau => ranger_et_verifier(jeu),
        Provenance::PhraseDePasse => {
            let p = phrase.context("phrase de passe requise pour réécrire keys.avk")?;
            reecrire_fichier(jeu, dir_journal, p)
        }
    }
}

/// Range `jeu` dans le trousseau et vérifie, en le relisant, que le trousseau
/// rend bien ce jeu-là (un trousseau qui accepte sans garder, ou qu'une autre
/// instance a réécrit entre-temps, est une erreur).
fn ranger_et_verifier(jeu: &JeuDeCles) -> Result<()> {
    if jeu.cle_courante().is_none() {
        bail!("jeu de clés sans clé courante");
    }
    crate::secrets::save(COMPTE_TROUSSEAU, &en_json(jeu))?;
    let relu = crate::secrets::charger(COMPTE_TROUSSEAU)?
        .ok_or_else(|| anyhow!("le trousseau n'a pas gardé le jeu de clés"))?;
    if !meme_jeu(&depuis_json(&relu)?, jeu) {
        bail!("le trousseau rend un autre jeu de clés que celui qui vient d'y être rangé");
    }
    Ok(())
}

/// Même courante, mêmes clés (identifiants et octets), dans n'importe quel
/// ordre.
fn meme_jeu(a: &JeuDeCles, b: &JeuDeCles) -> bool {
    a.courante == b.courante
        && a.cles.len() == b.cles.len()
        && a.cles.iter().all(|c| {
            b.cles
                .iter()
                .any(|d| d.id == c.id && d.octets() == c.octets())
        })
}

fn reecrire_fichier(jeu: &JeuDeCles, dir_journal: &Path, phrase: &str) -> Result<()> {
    let donnees = exporter(jeu, phrase)?;
    super::format::creer_repertoires(dir_journal, dir_journal)?;
    // Écriture par temporaire 0600 puis renommage : une coupure au milieu
    // laisse l'ancien `keys.avk` entier, jamais un fichier tronqué.
    crate::ecrire_atomiquement(&chemin_phrase(dir_journal), &donnees)
}

fn chemin_phrase(dir_journal: &Path) -> PathBuf {
    dir_journal.join(FICHIER_PHRASE)
}

fn lire_borne(chemin: &Path) -> Result<Vec<u8>> {
    use std::io::Read as _;
    let f = std::fs::File::open(chemin)
        .with_context(|| format!("ouverture de {}", chemin.display()))?;
    let mut donnees = Vec::new();
    f.take(TAILLE_MAX + 1)
        .read_to_end(&mut donnees)
        .with_context(|| format!("lecture de {}", chemin.display()))?;
    if donnees.len() as u64 > TAILLE_MAX {
        bail!("{} est trop gros pour un fichier de clés", chemin.display());
    }
    Ok(donnees)
}

/// Le JSON du jeu, écrit directement dans un tampon qui s'efface : ni
/// `serde_json` ni un `format!` ne laissent de copie des clés en hexadécimal
/// dans le tas. La capacité est réservée d'avance pour qu'aucune
/// réallocation n'abandonne un ancien tampon non effacé.
fn en_json(jeu: &JeuDeCles) -> Zeroizing<String> {
    // `{"current":"` + 16 + `","keys":[` + `]}` = 40 ; par clé,
    // `{"id":"` + 16 + `","key":"` + 64 + `"}` + `,` = 99.
    let capacite = 40 + 99 * jeu.cles.len();
    let mut s = Zeroizing::new(String::with_capacity(capacite));
    s.push_str("{\"current\":\"");
    HEXLOWER.encode_append(&jeu.courante, &mut s);
    s.push_str("\",\"keys\":[");
    for (i, c) in jeu.cles.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str("{\"id\":\"");
        HEXLOWER.encode_append(&c.id, &mut s);
        s.push_str("\",\"key\":\"");
        HEXLOWER.encode_append(c.octets(), &mut s);
        s.push_str("\"}");
    }
    s.push_str("]}");
    debug_assert!(s.len() <= capacite, "le tampon du JSON a été réalloué");
    s
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JeuLu {
    current: String,
    keys: Vec<CleLue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CleLue {
    id: String,
    key: String,
}

impl Drop for CleLue {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}

/// Relit et valide un jeu : au moins une clé, des identifiants uniques de
/// 8 octets, des clés de 32 octets, une courante présente dans la liste.
fn depuis_json(json: &str) -> Result<JeuDeCles> {
    let lu: JeuLu = serde_json::from_str(json).map_err(|e| {
        // Le message de `serde_json` cite parfois le texte fautif : on n'en
        // garde que la position, le texte pouvant être une clé.
        anyhow!(
            "JSON du jeu de clés invalide (ligne {}, colonne {})",
            e.line(),
            e.column()
        )
    })?;
    if lu.keys.is_empty() {
        bail!("jeu de clés vide");
    }
    let mut jeu = JeuDeCles {
        courante: [0; 8],
        cles: Vec::with_capacity(lu.keys.len()),
    };
    hex_fixe(&lu.current, &mut jeu.courante).context("identifiant de la clé courante")?;
    for c in &lu.keys {
        let mut id = [0u8; 8];
        hex_fixe(&c.id, &mut id).context("identifiant de clé")?;
        if jeu.connait(id) {
            bail!("identifiant de clé en double : {}", HEXLOWER.encode(&id));
        }
        let mut cle = super::octets_vierges();
        hex_fixe(&c.key, &mut cle).context("clé")?;
        jeu.cles.push(CleMaitresse::depuis(id, cle));
    }
    if jeu.cle_courante().is_none() {
        bail!("la clé courante n'est pas dans le jeu");
    }
    Ok(jeu)
}

/// Décode exactement `N` octets d'hexadécimal, sans citer l'entrée dans
/// l'erreur (ce peut être une clé).
fn hex_fixe<const N: usize>(s: &str, sortie: &mut [u8; N]) -> Result<()> {
    if HEXLOWER_PERMISSIVE.decode_len(s.len()).ok() != Some(N) {
        bail!(
            "longueur hexadécimale inattendue ({} caractères, {} attendus)",
            s.len(),
            2 * N
        );
    }
    HEXLOWER_PERMISSIVE
        .decode_mut(s.as_bytes(), sortie)
        .map_err(|_| anyhow!("hexadécimal invalide"))?;
    Ok(())
}

/// La clé dérivée naît sur le tas ([`super::OctetsCle`]) : rendue par valeur,
/// une clé en ligne aurait pu laisser une copie sur la pile.
fn deriver(phrase: &str, sel: &[u8], m: u32, t: u32, p: u32) -> Result<super::OctetsCle> {
    let params = argon2::Params::new(m, t, p, Some(32))
        .map_err(|e| anyhow!("paramètres Argon2 refusés : {e}"))?;
    let mut cle = super::octets_vierges();
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
        .hash_password_into(phrase.as_bytes(), sel, &mut **cle)
        .map_err(|e| anyhow!("dérivation Argon2 impossible : {e}"))?;
    Ok(cle)
}

fn chiffrer(json: &str, phrase: &str) -> Result<Vec<u8>> {
    if phrase.is_empty() {
        bail!("phrase de passe vide");
    }
    let sel: [u8; 16] = rand::random();
    let entete = entete_neuf(&sel);
    let cle = deriver(phrase, &sel, M_KIO, T_PASSES, P_VOIES)?;
    sceller(json, &entete, &cle)
}

/// Un en-tête `AVK1` aux paramètres d'Argon2 d'aujourd'hui, nonce neuf.
fn entete_neuf(sel: &[u8; 16]) -> [u8; TAILLE_ENTETE] {
    let nonce: [u8; 12] = rand::random();
    let mut entete = [0u8; TAILLE_ENTETE];
    entete[..4].copy_from_slice(MAGIE);
    entete[SEL].copy_from_slice(sel);
    entete[M].copy_from_slice(&M_KIO.to_le_bytes());
    entete[T].copy_from_slice(&T_PASSES.to_le_bytes());
    entete[P].copy_from_slice(&P_VOIES.to_le_bytes());
    entete[NONCE].copy_from_slice(&nonce);
    entete
}

/// Chiffre le JSON du jeu sous la clé déjà dérivée, l'en-tête en données
/// associées.
fn sceller(json: &str, entete: &[u8; TAILLE_ENTETE], cle: &[u8; 32]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&entete[NONCE]);
    let chiffre = Aes256Gcm::new(cle.into())
        .encrypt(
            &nonce.into(),
            Payload {
                msg: json.as_bytes(),
                aad: entete,
            },
        )
        .map_err(|_| anyhow!("chiffrement du jeu de clés impossible"))?;
    let mut sortie = Vec::with_capacity(TAILLE_ENTETE + chiffre.len());
    sortie.extend_from_slice(entete);
    sortie.extend_from_slice(&chiffre);
    Ok(sortie)
}

fn lire_u32(donnees: &[u8], r: std::ops::Range<usize>) -> u32 {
    let mut o = [0u8; 4];
    o.copy_from_slice(&donnees[r]);
    u32::from_le_bytes(o)
}

fn dechiffrer(donnees: &[u8], phrase: &str) -> Result<Zeroizing<String>> {
    let (m, t, p) = parametres_lus(donnees)?;
    let cle = deriver(phrase, &donnees[SEL], m, t, p)?;
    ouvrir(donnees, &cle)
}

/// Les paramètres d'Argon2 d'un en-tête `AVK1`, vérifiés avant toute
/// dérivation : ils sont choisis par qui a fabriqué le fichier.
fn parametres_lus(donnees: &[u8]) -> Result<(u32, u32, u32)> {
    if donnees.len() < TAILLE_ENTETE + TAILLE_ETIQUETTE || &donnees[..4] != MAGIE {
        bail!("ce n'est pas un fichier de clés du journal d'Avash (AVK1)");
    }
    let (m, t, p) = (
        lire_u32(donnees, M),
        lire_u32(donnees, T),
        lire_u32(donnees, P),
    );
    if !(M_KIO..=M_KIO_MAX).contains(&m)
        || !(T_PASSES..=T_PASSES_MAX).contains(&t)
        || !(P_VOIES..=P_VOIES_MAX).contains(&p)
    {
        bail!("paramètres Argon2 hors des bornes acceptées (m = {m} Kio, t = {t}, p = {p})");
    }
    Ok((m, t, p))
}

/// Déchiffre un `AVK1` dont l'en-tête est déjà vérifié, sous la clé dérivée.
fn ouvrir(donnees: &[u8], cle: &[u8; 32]) -> Result<Zeroizing<String>> {
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&donnees[NONCE]);
    let clair = Zeroizing::new(
        Aes256Gcm::new(cle.into())
            .decrypt(
                &nonce.into(),
                Payload {
                    msg: &donnees[TAILLE_ENTETE..],
                    aad: &donnees[..TAILLE_ENTETE],
                },
            )
            // Une mauvaise phrase et un fichier abîmé sont indiscernables par
            // construction (AES-GCM authentifie les deux d'un coup).
            .map_err(|_| anyhow!("phrase de passe incorrecte, ou fichier de clés abîmé"))?,
    );
    let texte = std::str::from_utf8(&clair).context("jeu de clés déchiffré illisible")?;
    Ok(Zeroizing::new(texte.to_owned()))
}

/// Les lecteurs du jeu de clés, ouverts à la cible de fuzzing `journal_cles`
/// (et aux tests). Le JSON du jeu n'est pas authentifié quand il vient du
/// trousseau, et un `AVK1` d'import vient de n'importe où. Argon2 (64 Mio par
/// essai) rendrait le fuzzing inutile : ces fonctions prennent la clé déjà
/// dérivée, et la dérivation elle-même n'est pas de notre code. Jamais dans
/// un binaire publié : `cfg(fuzzing)` n'est posé que par cargo-fuzz.
#[cfg(any(test, fuzzing))]
#[doc(hidden)]
pub mod pour_fuzzing {
    use super::{JeuDeCles, Result, Zeroizing};

    /// [`super::depuis_json`] : le JSON d'un jeu, validé.
    ///
    /// # Errors
    /// JSON invalide ou jeu incohérent.
    pub fn jeu_depuis_json(json: &str) -> Result<JeuDeCles> {
        super::depuis_json(json)
    }

    /// [`super::en_json`] : le JSON d'un jeu.
    #[must_use]
    pub fn jeu_en_json(jeu: &JeuDeCles) -> Zeroizing<String> {
        super::en_json(jeu)
    }

    /// Un `AVK1` lu comme à l'import, la dérivation de la phrase remplacée
    /// par `cle` : en-tête et bornes, déchiffrement, UTF-8, JSON.
    ///
    /// # Errors
    /// Celles de l'import.
    pub fn ouvrir_avk1(donnees: &[u8], cle: &[u8; 32]) -> Result<JeuDeCles> {
        super::parametres_lus(donnees)?;
        super::depuis_json(&super::ouvrir(donnees, cle)?)
    }

    /// Un `AVK1` authentique de `json` sous `cle`, aux paramètres
    /// d'aujourd'hui : le contenu chiffré est alors celui du fuzzer.
    ///
    /// # Errors
    /// Le chiffrement refusé.
    pub fn sceller_avk1(json: &str, cle: &[u8; 32]) -> Result<Vec<u8>> {
        let sel: [u8; 16] = rand::random();
        super::sceller(json, &super::entete_neuf(&sel), cle)
    }
}
