//! Journal de session : un fichier `.avj` par session, chiffré et chaîné, qui
//! garde ce qui s'est passé (sortie, frappes, commandes, codes de retour) pour
//! relire une séance et en tirer un document.
//!
//! Le journal remplace, à terme, l'enregistrement asciicast en clair
//! (`enregistrement`), qui devient un export. Rien n'y est jamais écrit en
//! clair : un `.avj` sans la clé maîtresse ne dit que sa taille et son heure
//! d'ouverture (le nom du fichier).
//!
//! Le contenu des journaux (noms de champs, valeurs de `k`, libellés des
//! notes) est en anglais, pour qu'un journal exporté se lise partout ; le code
//! qui l'entoure reste en français.

pub mod cles;
pub mod doc;
pub mod export_asciicast;
mod format;
pub mod index;
pub mod purge;
pub mod reglages;
pub mod retenue;
pub mod secrets_terminal;

#[cfg(any(test, feature = "outils-de-test"))]
#[doc(hidden)]
pub use format::relire_brut;
pub use format::{millis_depuis, relire, Ecrivain, Etat, FinSession, Relecture, Sceau};

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::SystemTime;
use zeroize::{Zeroize as _, Zeroizing};

/// La racine des journaux de session : `<données>/avash/journal-sessions`.
/// Les sessions vont dans ses sous-répertoires `AAAA/MM/`, l'index et le
/// fichier de clés sous phrase de passe (`keys.avk`) à sa racine.
///
/// Pas `<données>/avash/journal` : ce répertoire tient déjà le journal de
/// l'application (`avash.log`), et la purge, la vérification d'intégrité ou le
/// listage des sessions y trouveraient un fichier qui n'est pas à eux. Le
/// répertoire naît directement sous la base locale (`%LOCALAPPDATA%` sous
/// Windows, voir `donnees_locales`).
#[must_use]
pub fn repertoire() -> Option<PathBuf> {
    crate::donnees_locales::repertoire_de_base().map(|d| d.join("avash").join("journal-sessions"))
}

/// Un instant en UTC ISO 8601 à la milliseconde (`2030-03-14T14:30:12.000Z`),
/// la forme des champs `ts`. Avant l'époque Unix, l'époque elle-même : une
/// horloge déréglée ne doit pas faire paniquer l'enregistrement.
#[must_use]
pub fn ts_iso(t: SystemTime) -> String {
    let d = t.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    let h = crate::enregistrement::horodatage(d.as_secs());
    format!(
        "{}-{}-{}T{}:{}:{}.{:03}Z",
        &h[0..4],
        &h[4..6],
        &h[6..8],
        &h[9..11],
        &h[11..13],
        &h[13..15],
        d.subsec_millis()
    )
}

/// Le décalage de l'heure locale sur UTC à cet instant, en minutes (champ
/// `tz_offset_min` de `meta`) ; 0 quand le système ne le dit pas.
///
/// Aucun crate de dates n'est dans le graphe, et `time` refuse l'heure
/// locale dès qu'il y a plusieurs fils sous Unix (lire le fuseau y appelle
/// `localtime_r`, qui lit l'environnement sans le verrou de la bibliothèque
/// standard). Sous Unix, `date +%z` donne la réponse du système lui-même, DST
/// compris ; sous Windows, `GetTimeZoneInformation`. Elle lance un processus :
/// hors des fils asynchrones, et l'appelant la met en cache (le journal de
/// session la rafraîchit au plus une fois par minute).
#[must_use]
pub fn decalage_local_minutes() -> i32 {
    decalage_du_systeme().unwrap_or_else(|| {
        tracing::warn!("journal : décalage horaire local introuvable, 0 noté");
        0
    })
}

#[cfg(unix)]
fn decalage_du_systeme() -> Option<i32> {
    // Par chemin absolu, jamais par le `PATH` : un `date` posé en tête du
    // `PATH` n'a pas à écrire dans le journal. `/bin/date` (macOS, la plupart
    // des Linux), `/usr/bin/date` (Flatpak, Linux sans `/bin` fusionné). Un
    // système qui n'a ni l'un ni l'autre (NixOS) note 0.
    ["/bin/date", "/usr/bin/date"].iter().find_map(|date| {
        let sortie = std::process::Command::new(date)
            .arg("+%z")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        if !sortie.status.success() {
            return None;
        }
        analyser_decalage(String::from_utf8_lossy(&sortie.stdout).trim())
    })
}

#[cfg(windows)]
fn decalage_du_systeme() -> Option<i32> {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    // Valeurs de retour documentées de `GetTimeZoneInformation`.
    const SANS_HEURE_D_ETE: u32 = 0;
    const HEURE_D_HIVER: u32 = 1;
    const HEURE_D_ETE: u32 = 2;
    // SAFETY: `TIME_ZONE_INFORMATION` n'est fait que d'entiers et de tableaux
    // d'entiers (biais, noms UTF-16, `SYSTEMTIME`) : tous ses octets à zéro
    // forment une valeur valide.
    let mut tz: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `tz` est une structure vivante et exclusive, que la fonction ne
    // fait que remplir ; elle ne garde pas le pointeur après son retour.
    let quel = unsafe { GetTimeZoneInformation(&raw mut tz) };
    // Le biais Windows est UTC moins l'heure locale : l'inverse de l'offset.
    let biais = match quel {
        SANS_HEURE_D_ETE => tz.Bias,
        HEURE_D_HIVER => tz.Bias + tz.StandardBias,
        HEURE_D_ETE => tz.Bias + tz.DaylightBias,
        _ => return None,
    };
    Some(-biais)
}

#[cfg(not(any(unix, windows)))]
fn decalage_du_systeme() -> Option<i32> {
    None
}

/// `+0130` ou `-0500` (sortie de `date +%z`) en minutes.
#[cfg_attr(not(unix), allow(dead_code))]
fn analyser_decalage(texte: &str) -> Option<i32> {
    let b = texte.as_bytes();
    if b.len() != 5 || !b[1..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let signe = match b[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let heures: i32 = texte[1..3].parse().ok()?;
    let minutes: i32 = texte[3..5].parse().ok()?;
    (heures <= 14 && minutes < 60).then_some(signe * (heures * 60 + minutes))
}

/// Les secondes depuis l'époque d'un `AAAAMMJJ-HHMMSS` (UTC), celui des noms
/// de fichiers. `None` pour toute date qui n'existe pas (30 février compris) :
/// le résultat est reformaté et doit redonner le texte lu.
pub(crate) fn secondes_horodatage(h: &str) -> Option<u64> {
    let b = h.as_bytes();
    if b.len() != 15 || b[8] != b'-' {
        return None;
    }
    let champ = |r: std::ops::Range<usize>| -> Option<u64> {
        let t = h.get(r)?;
        t.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| t.parse().ok())?
    };
    let (annee, mois, jour) = (champ(0..4)?, champ(4..6)?, champ(6..8)?);
    let (heures, minutes, secondes) = (champ(9..11)?, champ(11..13)?, champ(13..15)?);
    if !(1970..=9999).contains(&annee)
        || !(1..=12).contains(&mois)
        || !(1..=31).contains(&jour)
        || heures > 23
        || minutes > 59
        || secondes > 59
    {
        return None;
    }
    // Jours depuis l'époque, l'inverse de `horodatage` (Howard Hinnant).
    let a = annee - u64::from(mois <= 2);
    let ere = a / 400;
    let annee_de_l_ere = a - ere * 400;
    let mois_decale = if mois > 2 { mois - 3 } else { mois + 9 };
    let jour_de_l_annee = (153 * mois_decale + 2) / 5 + jour - 1;
    let jour_de_l_ere =
        annee_de_l_ere * 365 + annee_de_l_ere / 4 - annee_de_l_ere / 100 + jour_de_l_annee;
    let jours = (ere * 146_097 + jour_de_l_ere).checked_sub(719_468)?;
    let total = jours * 86_400 + heures * 3600 + minutes * 60 + secondes;
    (crate::enregistrement::horodatage(total) == h).then_some(total)
}

/// Les secondes depuis l'époque d'un `ts` ([`ts_iso`]) ; la fraction et le
/// `Z` final sont ignorés, seul compte `AAAA-MM-JJTHH:MM:SS`.
pub(crate) fn secondes_iso(ts: &str) -> Option<u64> {
    let b = ts.as_bytes();
    if b.len() < 19
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let compact = format!(
        "{}{}{}-{}{}{}",
        ts.get(0..4)?,
        ts.get(5..7)?,
        ts.get(8..10)?,
        ts.get(11..13)?,
        ts.get(14..16)?,
        ts.get(17..19)?
    );
    secondes_horodatage(&compact)
}

/// Une clé maîtresse du journal : 256 bits et leur identifiant, écrit en
/// clair dans l'en-tête de chaque fichier pour retrouver la bonne clé dans le
/// trousseau sans tout essayer.
///
/// Le trousseau en garde plusieurs (après un renouvellement, les anciennes
/// restent pour relire les vieux journaux) : d'où l'identifiant. La clé, elle,
/// ne quitte cette structure que pour être rangée dans le trousseau.
#[derive(Clone)]
pub struct CleMaitresse {
    /// Identifiant de la clé, tiré au hasard à sa création.
    pub id: [u8; 8],
    cle: OctetsCle,
}

/// Les 32 octets d'une clé, **sur le tas** et effacés à la libération.
///
/// La clé n'est pas tenue en ligne (`Zeroizing<[u8; 32]>`) dans la structure :
/// un déplacement copie les octets et n'efface pas l'ancien emplacement, et
/// chaque `push` qui fait grandir le `Vec<CleMaitresse>` d'un jeu de clés (un
/// renouvellement réalloue à coup sûr, la capacité relue étant exacte)
/// abandonnerait une copie de toutes les clés dans le tas libéré. Dans une
/// boîte, un déplacement ne copie que le pointeur, et l'unique copie est
/// effacée par le `Zeroizing` intérieur avant que la boîte ne rende sa mémoire.
/// (`Zeroizing<Box<..>>` n'existe pas : `zeroize` n'implémente `Zeroize` que
/// pour `Box<[Z]>`.)
pub(crate) type OctetsCle = Box<Zeroizing<[u8; 32]>>;

/// Une clé à zéro, déjà sur le tas, à remplir en place.
// La boîte est tout l'objet (voir `OctetsCle`) : clippy, qui voit un type de
// taille connue rendu en boîte, propose de la retirer.
#[allow(clippy::unnecessary_box_returns)]
pub(crate) fn octets_vierges() -> OctetsCle {
    Box::new(Zeroizing::new([0u8; 32]))
}

impl CleMaitresse {
    /// Une clé connue : relue du trousseau, ou fixée par un test.
    #[must_use]
    pub fn nouvelle(id: [u8; 8], mut cle: [u8; 32]) -> Self {
        let mut boite = octets_vierges();
        boite.copy_from_slice(&cle);
        // La copie reçue par valeur est effacée ; celle de l'appelant reste
        // sous sa responsabilité (les chemins réels passent par `depuis`).
        cle.zeroize();
        Self { id, cle: boite }
    }

    /// Une clé relue d'un jeu déchiffré : décodée directement dans sa boîte
    /// (`octets_vierges`), elle n'a jamais d'autre copie que celle-là.
    pub(crate) fn depuis(id: [u8; 8], cle: OctetsCle) -> Self {
        Self { id, cle }
    }

    /// Une nouvelle clé, identifiant et octets tirés au hasard, tirés
    /// directement dans leur boîte.
    #[must_use]
    pub fn aleatoire() -> Self {
        let mut cle = octets_vierges();
        rand::fill(&mut **cle);
        Self {
            id: rand::random(),
            cle,
        }
    }

    /// Les octets de la clé, pour la ranger dans le trousseau.
    #[must_use]
    pub fn octets(&self) -> &[u8; 32] {
        &self.cle
    }

    /// L'identifiant en hexadécimal, tel que les messages d'erreur le citent.
    #[must_use]
    pub fn id_hex(&self) -> String {
        data_encoding::HEXLOWER.encode(&self.id)
    }
}

// Un `Debug` dérivé imprimerait la clé dans un journal ou un message de
// panique : seul l'identifiant se montre.
impl std::fmt::Debug for CleMaitresse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CleMaitresse")
            .field("id", &self.id_hex())
            .finish_non_exhaustive()
    }
}

/// La clé d'un seul fichier : 256 bits tirés à l'ouverture de la session,
/// enveloppés par la clé maîtresse dans l'en-tête. Une clé par fichier borne
/// les dégâts d'une fuite (le processus RDP, qui écrit son propre fichier,
/// recevra celle-ci et jamais la maîtresse) et rend toute réutilisation de
/// nonce impossible d'un fichier à l'autre.
///
/// Sur le tas comme la clé maîtresse ([`OctetsCle`]) : elle sort de
/// `desenvelopper` par valeur, et un déplacement d'octets en ligne en aurait
/// laissé une copie sur la pile.
pub struct CleFichier(OctetsCle);

impl CleFichier {
    pub(crate) fn aleatoire() -> Self {
        let mut cle = octets_vierges();
        rand::fill(&mut **cle);
        Self(cle)
    }

    pub(crate) fn depuis(cle: OctetsCle) -> Self {
        Self(cle)
    }

    pub(crate) fn octets(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::fmt::Debug for CleFichier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CleFichier(..)")
    }
}

/// D'où vient un secret repéré dans les frappes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrigineSecret {
    /// Tapé à une invite sans écho (`sudo`, `passwd`).
    NoEcho,
    /// Tapé à une invite reconnue (« Password: »).
    Prompt,
    /// Injecté par Avash lui-même (aucun chemin d'injection ne l'emploie).
    Injected,
}

/// Un événement du journal, une ligne JSON étiquetée par `k`.
///
/// Les heures `t` sont en millisecondes depuis l'ouverture de la session
/// ([`millis_depuis`]), `ts` en UTC ISO 8601 ([`ts_iso`]). D'autres
/// variantes (`key`, `shot`, `xfer`) peuvent s'ajouter : l'énumération est `non_exhaustive` pour que le code hors du cœur ne s'en
/// croie pas le catalogue complet. Les variantes de l'index scellé
/// (`session_opened` à `index_purged`) ne s'écrivent que dans les fichiers
/// d'index.
///
/// Le contenu (sortie affichée, frappes) est effacé de
/// la mémoire quand l'événement est libéré ; en contrepartie, ses champs ne
/// se déplacent pas hors de lui (un `Drop` l'interdit), ils se lisent par
/// référence ou se clonent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Evenement {
    /// L'ouverture : à qui l'on parle, depuis quelle version, à quelle heure.
    Meta {
        ts: String,
        protocol: String,
        host: String,
        /// Le port TCP, ou le débit d'une console série (`host` est alors le
        /// chemin du port). `u32` et non `u16` : un débit de 115 200 bauds ne
        /// tient pas dans un port.
        port: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user: Option<String>,
        alias: String,
        /// Empreinte de la clé d'hôte (SSH) ou du certificat (RDP).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host_key: Option<String>,
        app_version: String,
        /// Décalage de l'heure locale sur UTC, en minutes.
        tz_offset_min: i32,
    },
    /// Ce que le terminal a reçu et affiché.
    Out { t: u64, data: String },
    /// Ce que les frappes ou un collage ont envoyé. Les journaux écrits avant
    /// la retenue des frappes portent leur texte ici, mots de passe compris ;
    /// depuis, l'écrivain note `in_held` puis `in_text`, que la relecture
    /// rassemble en `in` (voir [`retenue`]).
    In { t: u64, data: String, paste: bool },
    /// Des frappes reçues dont le texte est retenu en mémoire jusqu'au
    /// verdict du repérage des secrets : `len` octets, à cette place dans
    /// l'ordre des événements. Compte comme un `in` dans la numérotation.
    InHeld { t: u64, len: u64, paste: bool },
    /// Le texte des frappes du `in_held` de rang `seq` (parmi les `in` et
    /// `in_held`), une fois jugé : les saisies secrètes y sont remplacées,
    /// octet pour octet, par [`retenue::REMPLISSAGE`].
    InText { seq: u64, data: String },
    /// Un intervalle d'octets d'un `in` repéré comme un secret. `removed` :
    /// ces octets n'ont pas été écrits, le journal ne porte à leur place que
    /// le remplissage ; absent des journaux qui gardaient le texte marqué.
    /// `not_shown` : avant de retirer la saisie, l'écriture a vérifié que
    /// l'écran ne l'a pas montrée dans sa zone d'écho (voir
    /// [`doc::modele`]) ; il vient parfois après coup, dans un second
    /// `secret` de la même plage, quand la zone se clôt après le verdict.
    Secret {
        t: u64,
        from_seq: u64,
        from_byte: u64,
        to_byte: u64,
        origin: OrigineSecret,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        removed: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        not_shown: bool,
    },
    /// Une ligne de commande lue à l'écran, avec le répertoire courant (OSC 7).
    Cmd {
        t: u64,
        line: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
    },
    /// Le code de retour de la dernière commande (OSC 133 `D`).
    Exit { t: u64, code: i32 },
    /// Une nouvelle taille de terminal (ou de bureau).
    Resize { t: u64, cols: u32, rows: u32 },
    /// Un événement de l'application (« 12 events lost », réglage changé).
    Note { t: u64, text: String },
    /// Un repère posé à la main : le titre d'une étape de la séance, par
    /// Ctrl+Maj+M dans un terminal (`journal_repere`).
    /// Les documents en font un titre au-dessus des étapes qui suivent.
    Marker { t: u64, ts: String, title: String },
    /// La fermeture : raison, nombre d'événements qui la précèdent, et
    /// l'empreinte SHA-256 (hexadécimale) du clair du dernier lot avant
    /// celui qui la porte.
    End {
        t: u64,
        reason: String,
        events: u64,
        chain: String,
    },
    /// Index : une session ouverte. `file` est le chemin du `.avj` sous la
    /// racine du journal, séparé par `/` ; `ts` est la date de son nom.
    SessionOpened {
        ts: String,
        id: String,
        file: String,
    },
    /// Index : un point de scellement, le sceau ([`Sceau`]) d'une session dont
    /// les lots jusqu'à `seq` sont sur le disque. `chain` en hexadécimal.
    Seal {
        ts: String,
        id: String,
        seq: u64,
        chain: String,
    },
    /// Index : une session close, avec le sceau final (lot de `end` compris).
    SessionClosed {
        ts: String,
        id: String,
        seq: u64,
        chain: String,
    },
    /// Index : une session retirée par la purge (rétention échue).
    Purged {
        ts: String,
        id: String,
        file: String,
    },
    /// Index : premier événement de chaque fichier d'index. `index` est son
    /// identifiant propre (128 bits tirés au hasard, en hexadécimal), celui
    /// que la tête du trousseau désigne. Quand il en suit un autre (tourné à
    /// 64 Mio ou à la relance d'Avash), `previous` est le nom de l'ancien à la
    /// racine du journal, `seq` et `chain` son sceau final, absents quand
    /// l'ancien ne se relisait pas au moment de tourner (clé manquante,
    /// fichier abîmé) : la vérification le signale alors elle-même.
    IndexOpened {
        ts: String,
        index: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        previous: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seq: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chain: Option<String>,
    },
    /// Index : à l'ouverture, la chaîne sur le disque n'atteignait plus la
    /// tête rangée dans le trousseau. `index` est l'identifiant que nommait
    /// la tête, `file` le nom de cet index s'il a été trouvé, `seq` le sceau
    /// que la tête promettait, `found` le nombre de lots trouvés (`file` et
    /// `found` absents : aucun index ne porte plus cet identifiant). Noté
    /// avant que la tête ne soit remplacée, pour que l'alerte survive à la
    /// relance.
    HeadMismatch {
        ts: String,
        index: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<String>,
        seq: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        found: Option<u64>,
    },
    /// Index : un fichier d'index tourné retiré par la purge, toutes ses
    /// sessions purgées. `id` est son identifiant (`index_opened`), `file` son
    /// nom à la racine, `seq` et `chain` son sceau final, celui que son
    /// suivant cite : la vérification accepte une chaîne qui s'arrête sur un
    /// index manquant **seulement** s'il est noté ici avec ce sceau. Écrit dans
    /// l'index courant, sous la clé : quelqu'un qui ne la détient pas ne peut
    /// pas en forger un pour couvrir une suppression.
    IndexPurged {
        ts: String,
        id: String,
        file: String,
        seq: u64,
        chain: String,
    },
}

impl Drop for Evenement {
    fn drop(&mut self) {
        // Les frappes portent les mots de passe tapés, la sortie ce que
        // l'écran a montré : effacés à la libération, comme les lots
        // déchiffrés, plutôt que laissés dans le tas jusqu'à réutilisation.
        match self {
            Self::Meta {
                ts,
                protocol,
                host,
                user,
                alias,
                host_key,
                app_version,
                ..
            } => {
                ts.zeroize();
                protocol.zeroize();
                host.zeroize();
                user.zeroize();
                alias.zeroize();
                host_key.zeroize();
                app_version.zeroize();
            }
            Self::Out { data, .. } | Self::In { data, .. } | Self::InText { data, .. } => {
                data.zeroize();
            }
            Self::Cmd { line, cwd, .. } => {
                line.zeroize();
                cwd.zeroize();
            }
            Self::Note { text, .. } => text.zeroize(),
            // Le titre est tapé par l'utilisateur : il peut nommer une personne,
            // un serveur, voire coller par erreur ce qu'il ne fallait pas.
            Self::Marker { ts, title, .. } => {
                ts.zeroize();
                title.zeroize();
            }
            Self::End { reason, chain, .. } => {
                reason.zeroize();
                chain.zeroize();
            }
            // L'index ne porte rien de secret : des noms de fichiers, qu'un
            // listage du répertoire montre déjà, et des empreintes SHA-256.
            Self::Secret { .. }
            | Self::InHeld { .. }
            | Self::Exit { .. }
            | Self::Resize { .. }
            | Self::SessionOpened { .. }
            | Self::Seal { .. }
            | Self::SessionClosed { .. }
            | Self::Purged { .. }
            | Self::IndexOpened { .. }
            | Self::HeadMismatch { .. }
            | Self::IndexPurged { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests_decalage {
    use super::analyser_decalage;

    /// Le décalage de `meta` vient de `date +%z` sous Unix : les formes du
    /// système se lisent, le reste est refusé plutôt que mal lu.
    #[test]
    fn un_decalage_de_date_se_lit_en_minutes() {
        assert_eq!(analyser_decalage("+0100"), Some(60));
        assert_eq!(analyser_decalage("+0530"), Some(330));
        assert_eq!(analyser_decalage("-0930"), Some(-570));
        assert_eq!(analyser_decalage("+0000"), Some(0));
        for faux in [
            "", "0100", "+01:00", "+1", "+0160", "+1500", "x0100", "+01a0",
        ] {
            assert_eq!(analyser_decalage(faux), None, "{faux:?}");
        }
    }

    /// Le décalage local est celui d'un fuseau réel (entre −12 h et +14 h).
    #[test]
    fn le_decalage_du_poste_est_plausible() {
        let m = super::decalage_local_minutes();
        assert!((-12 * 60..=14 * 60).contains(&m), "{m}");
    }
}

#[cfg(test)]
mod tests_cles;
#[cfg(test)]
mod tests_format;
#[cfg(test)]
mod tests_index;
