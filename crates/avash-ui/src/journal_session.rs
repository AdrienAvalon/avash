//! Le journal de session des onglets SSH et série : l'état applicatif qui tient le jeu de clés, l'index scellé et les
//! écrivains vivants, et les points d'accroche que le relais de sortie,
//! `pty_write` et `pty_resize` appellent.
//!
//! # Deux règles
//!
//! - **L'enregistrement ne retarde jamais une session.** Chaque onglet a
//!   deux verrous. Le premier, celui de l'onglet ([`JournalOnglet`]), ne
//!   garde qu'une **file d'attente** d'événements en clair, le détecteur de
//!   secrets et les frappes retenues jusqu'à leur verdict (voir « Frappes
//!   retenues ») : `pty_write` et la réception de la sortie n'y font qu'empiler,
//!   et `pty_write` ne prend jamais que lui. Le second, celui du disque,
//!   tient l'écrivain : le vidage le prend, échange la file en O(1) sous le
//!   premier, puis sérialise, chiffre et écrit sous le second seulement.
//!   Avec un seul verrou, une frappe attendrait le chiffrement et le
//!   `write(2)` d'un vidage (jusqu'à 64 Mio après une panne de disque) ou
//!   d'un scellement. Tout ce qui attend le disque ou le
//!   trousseau (vidage, création du fichier, index, synchronisation, purge,
//!   clôture) tourne hors des fils asynchrones : le relais de sortie ne fait
//!   que lancer le vidage sur un fil bloquant ([`vider`]), un seul à la fois
//!   par onglet, et un disque qui ne répond plus n'arrête ni le relais ni
//!   les frappes.
//! - **Un échec du journal n'empêche rien.** [`ouvrir_journal`] ne rend jamais
//!   d'erreur et n'attend les clés que [`ATTENTE_GENERATION`] : faute de
//!   journal, l'onglet reçoit un `journal-etat` « alerte » et la session
//!   s'ouvre quand même. Une écriture refusée en cours de route passe
//!   l'onglet en alerte, le vidage suivant réessaie, et l'onglet revient à
//!   son état quand l'écriture reprend.
//!
//! # Le fil du journal
//!
//! Un seul fil (`journal-sessions`) possède l'index : il le charge avec les
//! clés, purge (peu après le lancement puis toutes les 24 h), note les
//! ouvertures et les clôtures que les sessions lui envoient, et scelle toutes
//! les 60 s chaque journal vivant. Un fil plutôt qu'un `Mutex<Index>` : la
//! purge relit toute la chaîne, et une ouverture de session qui aurait
//! attendu ce verrou aurait attendu la purge. Ici, l'ouverture crée son
//! fichier elle-même et envoie la note d'ouverture au fil sans l'attendre.
//!
//! # Sans trousseau
//!
//! Les sessions s'écrivent sous une clé éphémère dans un répertoire à part,
//! `journal-ephemere`, voisin de la racine du journal, **sans index**.
//! Ouvrir l'index persistant sous une clé éphémère romprait sa chaîne pour
//! toujours (aucun lancement suivant ne pourrait le relire), et des sessions
//! illisibles, inconnues de l'index, échapperaient à la purge. Les fichiers éphémères de plus de 24 h, illisibles par
//! construction, sont retirés au lancement.
//!
//! # Frappes retenues
//!
//! Un mot de passe tapé n'est jamais écrit (`avash::journal::retenue`). À
//! l'arrivée d'une frappe, la file ne reçoit qu'un `in_held` (heure,
//! longueur) ; le texte reste en mémoire, sous le verrou de l'onglet, jusqu'à
//! ce que le détecteur ait jugé tous ses octets. Chaque plage qu'il rend y
//! est remplacée par du remplissage avant que le texte ne parte, dans un
//! `in_text`, et son `secret` porte `removed`. La sortie, elle, n'attend
//! jamais : seules les frappes sont retenues, et leur place dans l'ordre des
//! événements est celle du `in_held`.
//!
//! Juste avant de retirer une saisie, la retenue juge, texte en main, si
//! l'écran l'a montrée dans sa zone d'écho : quand il ne l'a pas fait, le
//! `secret` porte `not_shown` (noté une seconde fois si la zone se clôt après
//! le verdict), et les documents n'ont pas à retirer par prudence la commande
//! qui suit chaque mot de passe. Elle garde pour cela, à côté des frappes
//! retenues, une copie bornée de la sortie reçue depuis.
//!
//! Le texte retenu est borné ([`RETENUE_OCTETS_MAX`], et
//! [`RETENUE_EVENEMENTS_MAX`] entrées) : au-delà, rien n'est jeté, le verdict
//! est forcé sur ce qui est retenu (`DetecteurSecrets::trancher` : la ligne
//! ouverte est close là où elle en est, retirée si son écho n'a pas été vu),
//! tout part, et la suite est jugée comme une ligne nouvelle. Une ligne tapée
//! reste retenue tant qu'elle n'est pas validée ; à la clôture de la session,
//! le détecteur tranche ce qui reste et tout part. Un arrêt brutal perd les
//! frappes encore retenues : la relecture les rend comme une saisie retirée.
//!
//! # Numérotation des secrets
//!
//! `from_seq` d'un `secret` est le **rang de l'événement `in_held`** parmi
//! ceux de la session, compté depuis 0 (non le rang parmi tous les
//! événements) : c'est le numéro passé à `DetecteurSecrets::entree`, celui
//! que porte l'`in_text`, et la relecture compte les `in` rassemblés dans
//! l'ordre pour retrouver les octets. Des frappes jetées faute de place ne
//! sont ni comptées ni montrées au détecteur. Les `secret`, eux, ne sont
//! **jamais** jetés de la file (quelques dizaines d'octets) : l'écrivain les
//! reçoit par tranches qui tiennent sous ses plafonds, il ne jette rien de
//! ce que la file a accepté. Un `in_text` jeté (file pleine) ne trahit rien :
//! ses frappes se relisent comme une saisie retirée.

use avash::journal::cles::{self, JeuDeCles, Provenance};
use avash::journal::index::{ErreurIndex, Index};
use avash::journal::retenue::{self, Retenue};
use avash::journal::secrets_terminal::{DetecteurSecrets, PlageSecrete};
use avash::journal::{self, millis_depuis, Ecrivain, Evenement, OrigineSecret, Sceau};
use avash::Verrou as _;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Manager as _, Runtime};

mod cles_a_chaud;
pub use cles_a_chaud::{
    verifier_longueur, EtatDesCles, PhraseDemandee, CLES_EN_ATTENTE, CLE_EPHEMERE,
    FUSION_INACHEVEE, JOURNAL_INDISPONIBLE, PHRASE_MIN,
};
use cles_a_chaud::{Cles, Contexte, OperationCles};

/// Taille maximale des données d'un `in` ou d'un `out` : au-delà, l'entrée
/// est découpée (entre deux caractères) en plusieurs événements. L'écrivain
/// refuse un événement de plus de 16 Mio ; découper bien avant garde aussi
/// des lots de taille régulière.
pub const MORCEAU_MAX: usize = 64 * 1024;
// La relecture ne suit pas un `in_held` plus long que ce que le cœur admet.
const _: () = assert!(MORCEAU_MAX <= retenue::LONGUEUR_MAX);

/// Ce que dit l'onglet d'une seconde instance d'Avash, qui n'enregistre pas.
pub const TENU_PAR_UNE_AUTRE_INSTANCE: &str = "journal tenu par une autre instance d'Avash";

/// Ce que dit l'onglet quand le fichier de la session ne se crée pas à temps.
pub const CREATION_TROP_LENTE: &str =
    "création du journal trop lente (disque qui ne répond pas) : cette session n'est pas enregistrée";

/// Ce que dit l'onglet quand les clés ne sont pas chargées à temps.
pub const EN_ATTENTE_DU_TROUSSEAU: &str =
    "journal en attente du trousseau : cette session n'est pas enregistrée";

/// Ce que disent les onglets encore ouverts quand le journal est arrêté
/// (mise à jour, ou fermeture d'Avash) : une installation qui échoue ou un
/// redémarrage refusé les laisse vivre, ils ne doivent plus se dire « actif ».
pub const JOURNAL_ARRETE: &str =
    "journal arrêté (mise à jour ou fermeture d'Avash) : la suite de cette session n'est pas enregistrée";

/// Raisons de clôture, écrites telles quelles dans l'événement `end` (le
/// contenu des journaux est en anglais).
pub(crate) const RAISON_FERMETURE: &str = "closed";
pub(crate) const RAISON_DECONNEXION: &str = "disconnected";
pub(crate) const RAISON_PANIQUE: &str = "panic";
pub(crate) const RAISON_ANNULATION: &str = "cancelled";
pub(crate) const RAISON_RECHARGEMENT: &str = "page_reloaded";
const RAISON_ARRET: &str = "shutdown";

/// Combien de temps une ouverture de session attend les clés (une boîte de
/// déverrouillage du trousseau restée ouverte au lancement) avant de partir
/// sans journal.
const ATTENTE_GENERATION: Duration = Duration::from_secs(3);
/// Combien de temps une ouverture de session attend la création de son
/// fichier (répertoires, en-tête synchronisé) : un disque réseau qui ne
/// répond plus ne doit pas tenir la session (même esprit que
/// [`ATTENTE_GENERATION`]).
const ATTENTE_CREATION: Duration = Duration::from_secs(3);
const PERIODE_SCELLEMENT: Duration = Duration::from_secs(60);
const PERIODE_PURGE: Duration = Duration::from_hours(24);
/// La purge du lancement attend un peu : elle relit toute la chaîne et tient
/// le fil, et les sessions rouvertes au démarrage doivent entrer dans
/// l'index d'abord.
const PREMIERE_PURGE: Duration = Duration::from_secs(10);
/// À l'arrêt, on attend au plus ce délai que le fil ait clos les journaux et
/// l'index : un disque qui ne répond plus ne doit pas empêcher Avash de
/// quitter (les journaux se reliraient alors « tronqués »).
const DELAI_ARRET: Duration = Duration::from_secs(10);
/// Le décalage horaire de `meta` est relu au plus une fois par minute.
const FRAICHEUR_DECALAGE: Duration = Duration::from_secs(60);
/// Âge au-delà duquel un fichier éphémère laissé par un lancement passé est
/// retiré (il est illisible : sa clé est morte avec ce lancement).
const AGE_EPHEMERES: Duration = Duration::from_hours(24);

/// Plafonds de la file d'un onglet, pour les événements autres que `secret` :
/// pendant une panne de disque, la file n'est plus vidée, et au-delà les
/// événements sont jetés, comptés, et signalés par une note.
const FILE_EVENEMENTS_MAX: usize = 10_000;
const FILE_OCTETS_MAX: usize = 32 << 20;
/// Plafond du texte des frappes retenues en attente de leur verdict. Une
/// ligne validée est jugée au plus tard à la frappe suivante : seule une
/// ligne unique de plusieurs mébioctets (un collage sans retour à la ligne)
/// l'atteint, et son verdict est alors forcé (`forcer_le_verdict`).
const RETENUE_OCTETS_MAX: usize = 8 << 20;
/// Plafond du nombre d'entrées retenues : des milliers de touches tapées une
/// à une sans Entrée (une touche tenue dans `less`).
const RETENUE_EVENEMENTS_MAX: usize = 4_096;
/// L'écrivain reçoit la file par tranches, chacune vidée avant la suivante :
/// il n'atteint jamais ses propres plafonds (10 000 événements, 64 Mio
/// sérialisés), donc ne jette rien. 4 Mio de données, même échappées en JSON
/// (au pire six octets par octet de contrôle), tiennent sous 64 Mio.
const TRANCHE_EVENEMENTS: usize = 4_096;
const TRANCHE_OCTETS: usize = 4 << 20;

/// Le journal d'un onglet, partagé entre la poignée de session (frappes,
/// redimensionnements), le relais (sortie) et le fil du journal
/// (scellement). `None` : l'onglet n'enregistre pas, ou plus.
pub type JournalOnglet = Arc<Mutex<Option<JournalVivant>>>;

/// L'état d'enregistrement d'un onglet, tel que l'événement `journal-etat`
/// le porte au front.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EtatJournal {
    /// Enregistré, sous une clé qui survivra au lancement.
    Actif,
    /// En défaut : rien n'est enregistré, ou une écriture est refusée.
    Alerte,
    /// Enregistré sous une clé éphémère : illisible après la fermeture.
    Ephemere,
    /// Journal sans objet ici (application sans journal de session).
    Inactif,
    /// Enregistrement coupé par l'utilisateur, pour toutes les sessions ou
    /// pour cet hôte : rien de la session n'est écrit.
    Coupe,
}

/// La charge de `journal-etat`.
#[derive(Clone, serde::Serialize)]
struct ChargeEtat {
    id: u64,
    etat: EtatJournal,
    detail: Option<String>,
}

/// Un état à annoncer : onglet, état, détail.
type Changement = (u64, EtatJournal, Option<String>);

fn signaler<R: Runtime>(
    app: &AppHandle<R>,
    onglet: u64,
    etat: EtatJournal,
    detail: Option<String>,
) {
    crate::commands::emettre(
        app,
        "journal-etat",
        ChargeEtat {
            id: onglet,
            etat,
            detail,
        },
    );
}

/// La place qu'un événement occupe dans la file (ses données ; le reste est
/// borné).
///
/// Tout champ que l'appelant remplit compte : un `cmd` porte jusqu'à 128 Kio
/// (ligne et répertoire de 64 Kio chacun). Le sous-compter laisserait un
/// front en rafale déborder la file et les plafonds de l'écrivain, qui
/// jetterait la suite, `secret` compris.
fn taille(e: &Evenement) -> usize {
    match e {
        Evenement::In { data, .. }
        | Evenement::InText { data, .. }
        | Evenement::Out { data, .. } => data.len() + 64,
        Evenement::Cmd { line, cwd, .. } => line.len() + cwd.as_ref().map_or(0, String::len) + 64,
        Evenement::Note { text, .. } => text.len() + 64,
        Evenement::Marker { ts, title, .. } => ts.len() + title.len() + 64,
        Evenement::Meta {
            host,
            alias,
            user,
            host_key,
            ..
        } => {
            host.len()
                + alias.len()
                + user.as_ref().map_or(0, String::len)
                + host_key.as_ref().map_or(0, String::len)
                + 256
        }
        _ => 128,
    }
}

/// Le journal vivant d'une session, côté onglet : la file et le détecteur.
pub struct JournalVivant {
    /// Événements en clair en attente du prochain vidage, dans l'ordre.
    attente: Vec<Evenement>,
    /// Événements autres que `secret` dans la file, et leur place.
    dans_la_file: usize,
    octets: usize,
    /// Événements jetés, file pleine, depuis le dernier vidage.
    jetes: u64,
    detecteur: DetecteurSecrets,
    /// Le texte des frappes dont le verdict n'est pas tombé (voir « Frappes
    /// retenues »).
    retenue: Retenue,
    /// Rang du prochain `in_held` (voir « Numérotation des secrets »).
    seq_in: u64,
    depart: Instant,
    /// L'écrivain, derrière le verrou du disque.
    disque: Arc<Mutex<Disque>>,
    /// Un vidage lancé par le relais tourne (voir [`vider`]).
    vidage_en_cours: Arc<std::sync::atomic::AtomicBool>,
    /// Session sous la clé éphémère, hors de l'index persistant. Retenu par
    /// la session elle-même : après la bascule vers la phrase de passe (voir
    /// `cles_a_chaud`), le fil tient un index durable, et une session née
    /// éphémère ne doit pas y entrer (l'index noterait un fichier qu'il ne
    /// connaît pas et que l'arrêt retire).
    ephemere: bool,
}

/// Le journal vivant d'une session, côté disque : l'écrivain, ce qu'il n'a
/// pas encore reçu d'un vidage interrompu, et l'état de l'onglet.
struct Disque {
    /// `None` une fois clos.
    ecrivain: Option<Ecrivain>,
    /// Événements pris de la file et pas encore remis à l'écrivain (une
    /// tranche a échoué) : remis en premier, avant toute nouvelle file.
    reste: VecDeque<Evenement>,
    onglet: u64,
    /// L'état annoncé à l'ouverture, auquel l'onglet revient après une panne.
    etat: EtatJournal,
    detail: Option<String>,
    /// Une écriture a été refusée et n'a pas encore réussi depuis.
    en_panne: bool,
}

impl JournalVivant {
    fn nouveau(ecrivain: Ecrivain, onglet: u64, etat: EtatJournal, detail: Option<String>) -> Self {
        Self {
            attente: Vec::new(),
            dans_la_file: 0,
            octets: 0,
            jetes: 0,
            detecteur: DetecteurSecrets::new(),
            retenue: Retenue::new(),
            seq_in: 0,
            // Le zéro des `t` est celui de l'écrivain (son `end` compris), et
            // non l'instant, quelques millisecondes plus tard, où la création
            // du fichier rend la main.
            depart: ecrivain.depart(),
            ephemere: false,
            vidage_en_cours: Arc::default(),
            disque: Arc::new(Mutex::new(Disque {
                ecrivain: Some(ecrivain),
                reste: VecDeque::new(),
                onglet,
                etat,
                detail,
                en_panne: false,
            })),
        }
    }

    /// Met un événement (autre que `secret`) dans la file ; rend faux s'il a
    /// été jeté, file pleine.
    fn mettre(&mut self, e: Evenement) -> bool {
        let place = taille(&e);
        if self.dans_la_file >= FILE_EVENEMENTS_MAX || self.octets + place > FILE_OCTETS_MAX {
            self.jetes += 1;
            return false;
        }
        self.dans_la_file += 1;
        self.octets += place;
        self.attente.push(e);
        true
    }

    /// Retire la plage du texte retenu, puis note son `secret`, qui n'est
    /// jamais jeté. Le texte est encore retenu quand le verdict tombe : il
    /// part ensuite sans la saisie, et le `secret` le dit (`removed`).
    fn mettre_plage(&mut self, t: u64, p: PlageSecrete) {
        let retrait = self.retenue.retirer(&p);
        if !retrait.retiree {
            // La retenue jusqu'au verdict l'exclut ; le `secret` reste alors
            // une marque, que les lecteurs traitent comme avant.
            tracing::warn!("journal de session : plage secrète hors des frappes retenues");
        }
        self.noter_secret(t, p, retrait.retiree, retrait.non_montree);
    }

    /// `not_shown` : l'écran n'a pas montré la saisie retirée dans sa zone
    /// d'écho, jugé texte en main avant le retrait (`Retenue::retirer`) ou
    /// une fois la zone close (`Retenue::sortie`).
    fn noter_secret(&mut self, t: u64, p: PlageSecrete, removed: bool, not_shown: bool) {
        self.attente.push(Evenement::Secret {
            t,
            from_seq: p.from_seq,
            from_byte: p.from_byte,
            to_byte: p.to_byte,
            origin: p.origine,
            removed,
            not_shown,
        });
    }

    /// La retenue est pleine : le détecteur tranche tout de suite ce qu'il
    /// attendait encore (la ligne ouverte est close là où elle en est : sans
    /// écho vu, c'est un secret, retiré), et tout le texte retenu part. La
    /// suite de la ligne sera jugée comme une ligne nouvelle.
    fn forcer_le_verdict(&mut self, t: u64) {
        for p in self.detecteur.trancher() {
            self.mettre_plage(t, p);
        }
        self.liberer_les_frappes_jugees();
    }

    /// Met dans la file le texte des frappes que le détecteur a fini de juger,
    /// les plages qu'il vient de rendre une fois retirées. Un texte jeté, file
    /// pleine, est compté ; ses frappes se reliront comme une saisie retirée.
    fn liberer_les_frappes_jugees(&mut self) {
        for e in self.retenue.liberer(self.detecteur.premier_indecis()) {
            self.mettre(e);
        }
    }

    /// Prend la file (échange en O(1)), suivie de la note des événements
    /// jetés s'il y en a : ils l'ont été après tout ce qu'elle contient.
    fn prendre(&mut self) -> Vec<Evenement> {
        let mut lot = std::mem::take(&mut self.attente);
        self.dans_la_file = 0;
        self.octets = 0;
        if self.jetes > 0 {
            lot.push(Evenement::Note {
                t: millis_depuis(self.depart),
                text: format!("{} events lost", self.jetes),
            });
            self.jetes = 0;
        }
        lot
    }

    /// Clôt le fichier : verdicts de secrets encore en attente, file, puis
    /// `end`. Rend l'identifiant et le sceau final, `None` si la clôture a
    /// échoué (le fichier se relira « tronqué »).
    fn clore(self, raison: &str) -> Option<(String, Sceau)> {
        self.clore_et_compter(raison)
            .map(|(id, sceau, _)| (id, sceau))
    }

    /// [`JournalVivant::clore`], qui rend aussi le nombre d'événements que
    /// l'écrivain a dû jeter (ses plafonds atteints).
    fn clore_et_compter(mut self, raison: &str) -> Option<(String, Sceau, u64)> {
        let t = millis_depuis(self.depart);
        for p in self.detecteur.fin() {
            self.mettre_plage(t, p);
        }
        // Plus aucune sortie ne viendra : les saisies retirées dont la zone
        // d'écho restait ouverte sont jugées sur ce qui a été reçu.
        for p in self.retenue.fin() {
            self.noter_secret(t, p, true, true);
        }
        // Plus rien n'attend de verdict : tout le texte retenu part, hors
        // plafond de la file (il est déjà borné par celui de la retenue).
        let reste = self.retenue.liberer(None);
        self.attente.extend(reste);
        let mut lot = Some(self.prendre());
        let mut disque = self.disque.verrou();
        // Deux passes, toutes deux par tranches : `ecrire` ne prend la file
        // que si le reste d'un vidage interrompu est passé. Sinon, la file
        // remise d'un bloc dépasserait les plafonds de l'écrivain, et le
        // `secret` différé (en dernier) tomberait après son `in` déjà écrit.
        let mut ecrit = disque.ecrire(|| lot.take().unwrap_or_default());
        if ecrit.is_ok() && lot.is_some() {
            ecrit = disque.ecrire(|| lot.take().unwrap_or_default());
        }
        let Disque {
            ecrivain, reste, ..
        } = &mut *disque;
        let mut ecrivain = ecrivain.take()?;
        if let Err(e) = ecrit {
            tracing::warn!("journal de session : dernier vidage refusé : {e}");
            remettre_sans_trahir(
                &mut ecrivain,
                reste.drain(..).chain(lot.into_iter().flatten()),
            );
        }
        let id = ecrivain.id().to_owned();
        match ecrivain.clore(raison) {
            Ok(fin) => {
                if fin.evenements_perdus > 0 {
                    tracing::warn!(
                        "journal de session {id} : {} événement(s) perdu(s) pendant une panne d'écriture",
                        fin.evenements_perdus
                    );
                }
                Some((id, fin.sceau, fin.evenements_perdus))
            }
            Err(e) => {
                tracing::warn!(
                    "journal de session {id} : clôture impossible, il se relira « tronqué » : {e:#}"
                );
                None
            }
        }
    }

    /// Clôture sans index, pour les tests unitaires du découpage.
    #[cfg(test)]
    #[cfg(unix)]
    pub(crate) fn clore_pour_test(self) {
        assert!(self.clore("closed").is_some(), "clôture refusée");
    }

    /// Clôture sans index, qui rend ce que l'écrivain a jeté (tests).
    #[cfg(test)]
    #[cfg(unix)]
    pub(crate) fn clore_et_compter_pour_test(self) -> u64 {
        self.clore_et_compter("closed").expect("clôture refusée").2
    }
}

/// À la clôture, le disque a refusé : ce qui n'est pas parti est remis à
/// l'écrivain (`clore` réessaie d'écrire) sans jamais pouvoir trahir un
/// secret. L'écrivain tient au plus une tranche en attente, loin de son
/// plafond ; mais le texte d'une frappe peut y être déjà, et le `secret` qui
/// dit ce qui en a été retiré ici. Seuls les `secret` passent donc, tout le
/// reste est écarté et compté dans une note (des `resize` remis en nombre
/// suffiraient à faire tomber le `secret` sous le plafond) : un `secret`
/// dont les frappes ne sont pas écrites ne désigne rien, et des frappes dont
/// le texte est écarté se relisent comme une saisie retirée. Les frappes
/// écartées étant les dernières, la numérotation de celles du fichier ne
/// bouge pas.
fn remettre_sans_trahir(ecrivain: &mut Ecrivain, evenements: impl Iterator<Item = Evenement>) {
    let mut ecartes = 0u64;
    for e in evenements {
        if matches!(e, Evenement::Secret { .. }) {
            ecrivain.noter(e);
        } else {
            ecartes += 1;
        }
    }
    if ecartes > 0 {
        ecrivain.noter(Evenement::Note {
            t: millis_depuis(ecrivain.depart()),
            text: format!("{ecartes} events lost"),
        });
    }
}

impl Disque {
    /// Écrit ce que l'écrivain tient déjà, puis le reste d'un vidage
    /// interrompu, puis la file (prise par `prendre` seulement si tout ce qui
    /// précède est passé), par tranches vidées une à une.
    fn ecrire(&mut self, prendre: impl FnOnce() -> Vec<Evenement>) -> Result<(), String> {
        let Some(e) = self.ecrivain.as_mut() else {
            return Ok(());
        };
        e.vider().map_err(|err| format!("{err:#}"))?;
        if self.reste.is_empty() {
            self.reste.extend(prendre());
        }
        while !self.reste.is_empty() {
            let (mut n, mut octets) = (0, 0);
            while n < TRANCHE_EVENEMENTS && octets < TRANCHE_OCTETS {
                let Some(ev) = self.reste.pop_front() else {
                    break;
                };
                n += 1;
                octets += taille(&ev);
                e.noter(ev);
            }
            e.vider().map_err(|err| format!("{err:#}"))?;
        }
        Ok(())
    }

    /// [`Disque::ecrire`], et le changement d'état à annoncer, s'il y en a un.
    fn vider(&mut self, prendre: impl FnOnce() -> Vec<Evenement>) -> Option<Changement> {
        match self.ecrire(prendre) {
            Err(e) if !self.en_panne => {
                self.en_panne = true;
                tracing::warn!(onglet = self.onglet, "journal de session : {e}");
                Some((
                    self.onglet,
                    EtatJournal::Alerte,
                    Some(format!("écriture du journal refusée, Avash réessaie : {e}")),
                ))
            }
            Ok(()) if self.en_panne => {
                self.en_panne = false;
                tracing::info!(
                    onglet = self.onglet,
                    "journal de session : écriture reprise"
                );
                Some((self.onglet, self.etat, self.detail.clone()))
            }
            _ => None,
        }
    }
}

/// Un onglet sur un écrivain choisi par le test.
#[cfg(test)]
#[cfg(unix)]
pub(crate) fn onglet_de_test(ecrivain: Ecrivain) -> JournalOnglet {
    Arc::new(Mutex::new(Some(JournalVivant::nouveau(
        ecrivain,
        0,
        EtatJournal::Actif,
        None,
    ))))
}

/// Découpe `s` en morceaux d'au plus [`MORCEAU_MAX`] octets, entre deux
/// caractères.
fn morceaux(mut s: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if s.is_empty() {
            return None;
        }
        let mut fin = s.len().min(MORCEAU_MAX);
        // Un caractère fait au plus 4 octets : `fin` ne descend jamais à 0.
        while !s.is_char_boundary(fin) {
            fin -= 1;
        }
        let (morceau, reste) = s.split_at(fin);
        s = reste;
        Some(morceau)
    })
}

/// Les frappes (ou un collage, `paste`) envoyées à la session, notées avant
/// l'envoi dans le canal : un `in_held` dans la file, le texte en retenue
/// jusqu'au verdict du détecteur (voir « Frappes retenues »). `secret` : un
/// secret qu'Avash injecterait lui-même (aucun appel du front ne le pose) ;
/// toute l'entrée est retirée et couverte par un `secret` « injected ». Ni
/// entrée-sortie ni sérialisation : le verrou de l'onglet, une copie en
/// retenue, le détecteur.
pub(crate) fn noter_entree(journal: &JournalOnglet, data: &str, paste: bool, secret: bool) {
    let mut garde = journal.verrou();
    let Some(v) = garde.as_mut() else {
        return;
    };
    let t = millis_depuis(v.depart);
    // Les premières frappes notées et les octets notés depuis elles : la
    // plage d'un secret injecté, et si tous ses morceaux ont été retirés. Les
    // morceaux jetés n'y sont pas, et ne sont pas comptés : ceux qui restent
    // sont consécutifs dans la numérotation.
    let mut couverte: Option<(u64, u64, bool)> = None;
    for morceau in morceaux(data) {
        // La retenue pleine ne jette rien : des frappes jetées ne seraient
        // pas montrées au détecteur, qui n'apprendrait jamais la fin de la
        // ligne et ne libérerait plus rien de la session. Le verdict est forcé
        // sur ce qui est retenu, tout part, et la suite reprend normalement.
        if v.retenue.octets() + morceau.len() > RETENUE_OCTETS_MAX
            || v.retenue.evenements() >= RETENUE_EVENEMENTS_MAX
        {
            v.forcer_le_verdict(t);
        }
        if !v.mettre(Evenement::InHeld {
            t,
            len: morceau.len() as u64,
            paste,
        }) {
            continue;
        }
        let seq = v.seq_in;
        v.seq_in += 1;
        v.retenue.retenir(seq, morceau);
        if secret {
            // Retiré morceau par morceau, avant que rien ne puisse partir.
            let retrait = v.retenue.retirer(&PlageSecrete {
                from_seq: seq,
                from_byte: 0,
                to_byte: morceau.len() as u64,
                origine: OrigineSecret::Injected,
            });
            let c = couverte.get_or_insert((seq, 0, true));
            c.1 += morceau.len() as u64;
            c.2 &= retrait.retiree;
        }
        for p in v.detecteur.entree(seq, morceau) {
            v.mettre_plage(t, p);
        }
        v.liberer_les_frappes_jugees();
    }
    if let Some((from_seq, to_byte, removed)) = couverte {
        v.noter_secret(
            t,
            PlageSecrete {
                from_seq,
                from_byte: 0,
                to_byte,
                origine: OrigineSecret::Injected,
            },
            removed,
            false,
        );
    }
}

/// La sortie reçue de la session, au point où l'enregistreur asciicast la
/// reçoit (avant le regroupement). Le détecteur la voit en entier, même
/// quand la file est pleine : c'est elle qui dit si une frappe a eu son
/// écho.
pub(crate) fn noter_sortie(journal: &JournalOnglet, texte: &str) {
    let mut garde = journal.verrou();
    let Some(v) = garde.as_mut() else {
        return;
    };
    let t = millis_depuis(v.depart);
    for morceau in morceaux(texte) {
        v.mettre(Evenement::Out {
            t,
            data: morceau.to_owned(),
        });
        // La retenue voit la sortie avant le détecteur : un verdict que ce
        // bloc déclenche se juge avec lui. Elle rend les saisies déjà
        // retirées que ce bloc permet de dire non montrées.
        for p in v.retenue.sortie(morceau) {
            v.noter_secret(t, p, true, true);
        }
        for p in v.detecteur.sortie(morceau) {
            v.mettre_plage(t, p);
        }
    }
    // Un verdict différé a pu tomber sur cette sortie (4 Kio après une
    // Entrée, écran alterné rendu, invite du shell).
    v.liberer_les_frappes_jugees();
}

/// Une nouvelle taille de terminal.
pub(crate) fn noter_redimension(journal: &JournalOnglet, cols: u32, rows: u32) {
    if let Some(v) = journal.verrou().as_mut() {
        let t = millis_depuis(v.depart);
        v.mettre(Evenement::Resize { t, cols, rows });
    }
}

/// Une note de l'application (en anglais, comme tout le contenu).
pub(crate) fn noter_note(journal: &JournalOnglet, texte: &str) {
    if let Some(v) = journal.verrou().as_mut() {
        let t = millis_depuis(v.depart);
        v.mettre(Evenement::Note {
            t,
            text: texte.to_owned(),
        });
    }
}

/// Une ligne de commande que le front a lue à l'écran, avec le répertoire
/// courant s'il est connu (OSC 7). C'est une annotation : les octets de la
/// commande sont déjà dans les `in`. Bornée comme un `in` (un front fautif ne
/// doit pas pouvoir remplir un lot), sans E/S : file d'attente seulement.
pub(crate) fn noter_commande(journal: &JournalOnglet, ligne: &str, cwd: Option<&str>) {
    if let Some(v) = journal.verrou().as_mut() {
        let t = millis_depuis(v.depart);
        v.mettre(Evenement::Cmd {
            t,
            line: morceaux(ligne).next().unwrap_or_default().to_owned(),
            cwd: cwd.and_then(|c| morceaux(c).next()).map(str::to_owned),
        });
    }
}

/// Longueur maximale d'un titre de repère, en caractères : un titre, pas un
/// collage (un front fautif ou un collage par erreur ne remplit pas la file).
pub const REPERE_MAX: usize = 200;

/// Ce qu'est devenu un repère.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Repere {
    Note,
    /// Le titre est vide une fois rogné.
    Vide,
    /// L'onglet n'enregistre pas, ou plus.
    SansJournal,
    /// La file de l'onglet est pleine (disque en panne qui ne la vide plus) :
    /// le repère est jeté et compté, comme tout événement de trop.
    FilePleine,
}

/// Un repère posé à la main (Ctrl+Maj+M) : le titre des étapes qui suivent
/// dans les documents. Rogné (blancs, touches de
/// contrôle remplacées par une espace) et borné à [`REPERE_MAX`] caractères ;
/// sans E/S, comme [`noter_commande`].
pub(crate) fn noter_repere(journal: &JournalOnglet, titre: &str) -> Repere {
    let propre: String = titre
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let propre: String = propre.trim().chars().take(REPERE_MAX).collect();
    let propre = propre.trim_end();
    if propre.is_empty() {
        return Repere::Vide;
    }
    let mut garde = journal.verrou();
    let Some(v) = garde.as_mut() else {
        return Repere::SansJournal;
    };
    let t = millis_depuis(v.depart);
    let mis = v.mettre(Evenement::Marker {
        t,
        ts: journal::ts_iso(SystemTime::now()),
        title: propre.to_owned(),
    });
    if mis {
        Repere::Note
    } else {
        Repere::FilePleine
    }
}

/// Le code de retour de la dernière commande (OSC 133 `D`).
pub(crate) fn noter_code(journal: &JournalOnglet, code: i32) {
    if let Some(v) = journal.verrou().as_mut() {
        let t = millis_depuis(v.depart);
        v.mettre(Evenement::Exit { t, code });
    }
}

/// Prend la file de l'onglet (sous son verrou, un instant).
fn prendre_la_file(journal: &JournalOnglet) -> Vec<Evenement> {
    journal
        .verrou()
        .as_mut()
        .map_or_else(Vec::new, JournalVivant::prendre)
}

/// Vide la file de l'onglet sous le verrou du disque ; rend le changement
/// d'état et ce que `relever` lit du disque une fois vidé, sous le même
/// verrou (le sceau atteint pour le scellement, le chemin et la panne pour
/// l'export). `None` sans journal. Le verrou de l'onglet n'est pris qu'un
/// instant, pour échanger la file : jamais pendant l'écriture.
fn vider_le_disque<T>(
    journal: &JournalOnglet,
    relever: impl FnOnce(&Disque) -> T,
) -> Option<(Option<Changement>, T)> {
    let disque = journal.verrou().as_ref().map(|v| v.disque.clone())?;
    let mut d = disque.verrou();
    let changement = d.vider(|| prendre_la_file(journal));
    Some((changement, relever(&d)))
}

/// L'identifiant de la session que l'onglet écrit, tant qu'elle est
/// ouverte : la fenêtre « Générer un document » reconnaît ainsi une session en
/// cours (sans `end`, elle se relirait « tronquée ») et la vide avant de la
/// relire.
pub(crate) fn id_de_session(journal: &JournalOnglet) -> Option<String> {
    let disque = journal.verrou().as_ref().map(|v| v.disque.clone())?;
    let d = disque.verrou();
    d.ecrivain.as_ref().map(|e| e.id().to_owned())
}

/// Le sceau atteint par l'écrivain d'un disque, s'il n'est pas clos.
fn sceau_du(d: &Disque) -> Option<Sceau> {
    d.ecrivain.as_ref().map(Ecrivain::sceau)
}

/// Chiffre et écrit ce qui attend, sur le fil appelant (bloquant). Une
/// écriture refusée passe l'onglet en alerte ; la première qui réussit
/// ensuite l'en sort.
pub(crate) fn vider_maintenant<R: Runtime>(app: &AppHandle<R>, journal: &JournalOnglet) {
    if let Some((Some((onglet, etat, detail)), ())) = vider_le_disque(journal, |_| ()) {
        signaler(app, onglet, etat, detail);
    }
}

/// Remet le drapeau d'un vidage à faux, même si le vidage panique.
struct FinDeVidage(Arc<std::sync::atomic::AtomicBool>);

impl Drop for FinDeVidage {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Le vidage au rythme des messages du terminal (même point que le vidage de
/// l'enregistreur), appelé par le relais de sortie depuis un fil asynchrone :
/// il ne fait que lancer [`vider_maintenant`] sur un fil bloquant, sans
/// attendre. Un seul vidage par onglet à la fois : tant qu'il tourne (disque
/// lent ou qui ne répond plus), les messages suivants ne lancent rien, la
/// file attend sous ses plafonds, et le vidage en cours la reprend avant de
/// finir.
pub(crate) fn vider<R: Runtime>(app: &AppHandle<R>, journal: &JournalOnglet) {
    use std::sync::atomic::Ordering::SeqCst;
    let Some(drapeau) = journal.verrou().as_ref().map(|v| v.vidage_en_cours.clone()) else {
        return;
    };
    if drapeau.swap(true, SeqCst) {
        return;
    }
    let (app, journal) = (app.clone(), journal.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let mut fin = FinDeVidage(drapeau);
        loop {
            vider_maintenant(&app, &journal);
            drop(fin);
            // Ce qui est arrivé pendant l'écriture, sans autre message du
            // terminal pour le vider : repris ici, sauf si un autre vidage
            // vient de partir.
            let reste = journal
                .verrou()
                .as_ref()
                .is_some_and(|v| !v.attente.is_empty());
            let Some(d) = journal.verrou().as_ref().map(|v| v.vidage_en_cours.clone()) else {
                return;
            };
            if !reste || d.swap(true, SeqCst) {
                return;
            }
            fin = FinDeVidage(d);
        }
    });
}

/// Ce que dit un export demandé sur un onglet qui n'enregistre pas (journal
/// en alerte dès l'ouverture, seconde instance, onglet déjà clos).
pub const ONGLET_NON_ENREGISTRE: &str = "cet onglet n'est pas enregistré dans le journal";

/// Ce que dit un export dont le vidage préalable est refusé (disque plein).
pub const EXPORT_EN_PANNE: &str =
    "écriture du journal refusée : la fin de la session n'est pas sur le disque, export refusé";

/// Vide la file de l'onglet sur le disque, **sous le verrou du disque**, et
/// rend le chemin de son fichier : l'export relit le fichier ensuite, et sans
/// ce vidage il manquerait ce que la file tenait encore. Bloquant (chiffrement et écriture) : hors des fils
/// asynchrones. Le verrou de l'onglet n'est pris qu'un instant, comme au
/// vidage ordinaire.
///
/// # Errors
/// [`ONGLET_NON_ENREGISTRE`] sans journal ; une écriture refusée (disque
/// plein), plutôt qu'un export auquel manqueraient les derniers événements.
pub(crate) fn vider_pour_export<R: Runtime>(
    app: &AppHandle<R>,
    journal: &JournalOnglet,
) -> Result<PathBuf, String> {
    let (changement, (chemin, en_panne)) = vider_le_disque(journal, |d| {
        (
            d.ecrivain.as_ref().map(|e| e.chemin().to_owned()),
            d.en_panne,
        )
    })
    .ok_or(ONGLET_NON_ENREGISTRE)?;
    if let Some((onglet, etat, detail)) = changement {
        signaler(app, onglet, etat, detail);
    }
    if en_panne {
        return Err(EXPORT_EN_PANNE.to_owned());
    }
    chemin.ok_or_else(|| ONGLET_NON_ENREGISTRE.to_owned())
}

/// Clôt le journal de l'onglet : le retire tout de suite (rien ne s'y note
/// plus), puis le confie au fil du journal, qui écrit `end` et le note dans
/// l'index. Sans fil (arrêté), la clôture se fait sur un fil à part, sans
/// index. Sans effet sur un onglet déjà clos : la fermeture de l'onglet, la
/// fin du relais et la garde de panique peuvent toutes l'appeler.
pub(crate) fn clore<R: Runtime>(app: &AppHandle<R>, journal: &JournalOnglet, raison: &str) {
    let Some(vivant) = journal.verrou().take() else {
        return;
    };
    let ordre = Ordre::Clore {
        vivant: Box::new(vivant),
        raison: raison.to_owned(),
    };
    let refus = match app.try_state::<JournalSessions>() {
        Some(s) => s.envoyer(ordre).err(),
        None => Some(ordre),
    };
    if let Some(Ordre::Clore { vivant, raison }) = refus {
        let lance = std::thread::Builder::new()
            .name("journal-cloture".into())
            .spawn(move || {
                vivant.clore(&raison);
            });
        if let Err(e) = lance {
            tracing::warn!(
                "journal de session : clôture impossible, il se relira « tronqué » : {e}"
            );
        }
    }
}

/// Construit l'événement `meta` d'une session ; `ts` et `tz_offset_min` sont
/// posés par [`ouvrir_journal`], à l'heure exacte de création du fichier.
pub(crate) fn meta(
    protocol: &str,
    host: &str,
    port: u32,
    user: Option<&str>,
    alias: &str,
    host_key: Option<String>,
) -> Evenement {
    Evenement::Meta {
        ts: String::new(),
        protocol: protocol.to_owned(),
        host: host.to_owned(),
        port,
        user: user.map(str::to_owned),
        alias: alias.to_owned(),
        host_key,
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        tz_offset_min: 0,
    }
}

/// Ouvre le journal d'une session qui vient de s'établir, et annonce son
/// état à l'onglet (`journal-etat`). N'échoue jamais : en cas d'erreur,
/// l'onglet est en alerte et le journal rendu vide.
///
/// Attend au plus [`ATTENTE_GENERATION`] que les clés soient chargées (au
/// lancement, par le fil du journal) ; au-delà, la session part sans
/// journal et l'onglet le dit.
pub(crate) async fn ouvrir_journal<R: Runtime>(
    app: &AppHandle<R>,
    onglet: u64,
    meta: Evenement,
) -> JournalOnglet {
    let journal = JournalOnglet::default();
    let Some(etat) = app.try_state::<JournalSessions>() else {
        signaler(app, onglet, EtatJournal::Inactif, None);
        return journal;
    };
    // L'interrupteur, relu à chaque ouverture : un changement vaut pour les
    // sessions qui s'ouvrent ensuite, jamais pour une session déjà ouverte.
    // Coupé, rien n'est créé ni écrit, pas même l'ouverture (`meta`).
    if !enregistrement_voulu(&etat, &meta).await {
        signaler(app, onglet, EtatJournal::Coupe, None);
        return journal;
    }
    let generation = match tokio::time::timeout(etat.attente, etat.generation()).await {
        Ok(Some(g)) => g,
        Ok(None) => {
            signaler(
                app,
                onglet,
                EtatJournal::Alerte,
                Some("journal des sessions arrêté".to_owned()),
            );
            return journal;
        }
        Err(_) => {
            tracing::warn!(onglet, "{EN_ATTENTE_DU_TROUSSEAU}");
            signaler(
                app,
                onglet,
                EtatJournal::Alerte,
                Some(EN_ATTENTE_DU_TROUSSEAU.to_owned()),
            );
            return journal;
        }
    };
    let Some(ecriture) = generation.ecriture.clone() else {
        signaler(app, onglet, generation.etat, generation.detail.clone());
        return journal;
    };
    let sortie = etat.sortie_injectee();
    let decalage = etat.decalage.clone();
    let mut creation =
        tokio::task::spawn_blocking(move || creer(&ecriture, &decalage, meta, sortie));
    let Ok(cree) = tokio::time::timeout(etat.attente_creation, &mut creation).await else {
        tracing::warn!(onglet, "{CREATION_TROP_LENTE}");
        signaler(
            app,
            onglet,
            EtatJournal::Alerte,
            Some(CREATION_TROP_LENTE.to_owned()),
        );
        clore_une_creation_tardive(app.clone(), creation, generation.ephemere);
        return journal;
    };
    let ecrivain = match cree {
        Ok(Ok(e)) => e,
        Ok(Err(e)) => {
            tracing::warn!(onglet, "journal de session impossible à créer : {e}");
            signaler(
                app,
                onglet,
                EtatJournal::Alerte,
                Some(format!("journal de la session impossible à créer : {e}")),
            );
            return journal;
        }
        Err(e) => {
            signaler(
                app,
                onglet,
                EtatJournal::Alerte,
                Some(format!("journal de la session impossible à créer : {e}")),
            );
            return journal;
        }
    };
    let id = ecrivain.id().to_owned();
    let chemin = ecrivain.chemin().to_owned();
    let synchro = ecrivain.descripteur_de_synchronisation();
    let (mut etat_onglet, mut detail) = (generation.etat, generation.detail.clone());
    let mut vivant = JournalVivant::nouveau(ecrivain, onglet, etat_onglet, detail.clone());
    vivant.ephemere = generation.ephemere;
    let disque = vivant.disque.clone();
    *journal.verrou() = Some(vivant);
    // Toujours au fil, même hors index (clé éphémère, index indisponible) :
    // il scelle, clôt à l'arrêt, et retire alors les fichiers éphémères.
    let ouverte = Ordre::Ouverte {
        id,
        chemin,
        synchro,
        journal: journal.clone(),
        ephemere: generation.ephemere,
    };
    if etat.envoyer(ouverte).is_err() {
        // Plus de fil (arrêt en cours) : la session s'enregistre, mais hors
        // de l'index et sans scellement ; dit quand même.
        etat_onglet = EtatJournal::Alerte;
        detail = Some("index du journal arrêté : session enregistrée hors index".to_owned());
        let mut d = disque.verrou();
        d.etat = etat_onglet;
        d.detail.clone_from(&detail);
    }
    signaler(app, onglet, etat_onglet, detail);
    journal
}

/// L'utilisateur veut-il que cette session soit enregistrée ? Lit
/// `journal.yaml` (interrupteur général, puis exception de l'alias). Sans
/// répertoire de journal, la suite dira elle-même l'alerte.
async fn enregistrement_voulu(etat: &JournalSessions, meta: &Evenement) -> bool {
    let Some(dir) = etat.racine().map(Path::to_owned) else {
        return true;
    };
    let alias = match meta {
        Evenement::Meta { alias, .. } => alias.clone(),
        _ => String::new(),
    };
    tokio::task::spawn_blocking(move || avash::journal::reglages::lire(&dir).enregistre(&alias))
        .await
        // Une lecture qui panique ne coupe rien en silence : l'utilisateur a
        // choisi d'enregistrer tant qu'il ne l'a pas coupé.
        .unwrap_or(true)
}

/// Une création abandonnée finit tout de même un jour : son fichier entre
/// dans l'index et se clôt aussitôt (« cancelled »), plutôt que de rester un
/// `.avj` inconnu que la vérification dirait « not in index ». Rien n'y est
/// noté d'autre que son `meta` : la session est partie sans lui.
fn clore_une_creation_tardive<R: Runtime>(
    app: AppHandle<R>,
    creation: tokio::task::JoinHandle<Result<Ecrivain, String>>,
    ephemere: bool,
) {
    tauri::async_runtime::spawn(async move {
        let Ok(Ok(ecrivain)) = creation.await else {
            return;
        };
        let Some(etat) = app.try_state::<JournalSessions>() else {
            return;
        };
        let id = ecrivain.id().to_owned();
        let chemin = ecrivain.chemin().to_owned();
        let synchro = ecrivain.descripteur_de_synchronisation();
        let mut vivant = JournalVivant::nouveau(ecrivain, 0, EtatJournal::Alerte, None);
        vivant.ephemere = ephemere;
        let journal: JournalOnglet = Arc::new(Mutex::new(Some(vivant)));
        let _ = etat.envoyer(Ordre::Ouverte {
            id,
            chemin,
            synchro,
            journal: journal.clone(),
            ephemere,
        });
        clore(&app, &journal, RAISON_ANNULATION);
    });
}

/// Le décalage horaire local, relu au plus une fois par minute : un
/// processus `date` par ouverture de session coûterait pour rien.
fn decalage_en_cache(cache: &Mutex<Option<(Instant, i32)>>) -> i32 {
    let mut c = cache.verrou();
    match *c {
        Some((quand, minutes)) if quand.elapsed() < FRAICHEUR_DECALAGE => minutes,
        _ => {
            let minutes = journal::decalage_local_minutes();
            *c = Some((Instant::now(), minutes));
            minutes
        }
    }
}

/// Crée le fichier de la session et y note `meta` (hors des fils
/// asynchrones : répertoires, en-tête synchronisé, `date` pour le fuseau).
fn creer(
    ecriture: &Ecriture,
    decalage: &Mutex<Option<(Instant, i32)>>,
    mut meta: Evenement,
    sortie: Option<Box<dyn std::io::Write + Send>>,
) -> Result<Ecrivain, String> {
    let minutes = decalage_en_cache(decalage);
    let ouverture = SystemTime::now();
    // `meta.ts` est la date du nom du fichier, à la milliseconde près :
    // l'index les compare (60 s de tolérance) à la vérification.
    if let Evenement::Meta {
        ts, tz_offset_min, ..
    } = &mut meta
    {
        *ts = journal::ts_iso(ouverture);
        *tz_offset_min = minutes;
    }
    let cle = ecriture
        .jeu
        .cle_courante()
        .ok_or("jeu de clés du journal sans clé courante")?;
    let mut e = match sortie {
        Some(s) => Ecrivain::creer(&ecriture.dir, cle, ouverture, s),
        None => Ecrivain::creer_fichier(&ecriture.dir, cle, ouverture),
    }
    .map_err(|e| format!("{e:#}"))?;
    e.noter(meta);
    // Un refus ici n'est pas une raison de renoncer : l'écrivain garde le
    // lot, et le premier vidage du relais réessaie et passe l'onglet en
    // alerte s'il échoue encore.
    if let Err(err) = e.vider() {
        tracing::warn!("journal de session : premier vidage refusé : {err:#}");
    }
    Ok(e)
}

/// Où et sous quelle clé les sessions de ce lancement s'écrivent.
#[derive(Clone)]
struct Ecriture {
    dir: PathBuf,
    jeu: Arc<JeuDeCles>,
}

/// Ce que le fil du journal publie une fois les clés et l'index chargés.
///
/// Le fil la remplace à chaud quand le jeu change (phrase de passe posée,
/// clé renouvelée ou importée, fusion : voir « Les clés, à chaud ») : les
/// sessions déjà ouvertes gardent leur écrivain (la clé de leur fichier y
/// est), seules les suivantes changent.
struct Generation {
    /// `None` : ce lancement n'enregistre pas (seconde instance, pas de
    /// répertoire, ou application sans journal).
    ecriture: Option<Ecriture>,
    /// Sessions sous clé éphémère : illisibles après ce lancement, retirées
    /// à son arrêt propre.
    ephemere: bool,
    /// L'état annoncé aux onglets qui s'ouvrent.
    etat: EtatJournal,
    detail: Option<String>,
}

/// Les ordres que reçoit le fil du journal.
enum Ordre {
    /// Une session vient de créer son fichier : la noter dans l'index et la
    /// sceller désormais avec les autres.
    Ouverte {
        id: String,
        chemin: PathBuf,
        synchro: Option<std::fs::File>,
        journal: JournalOnglet,
        /// Fichier sous clé éphémère, à retirer à l'arrêt propre.
        ephemere: bool,
    },
    /// Clore ce journal et le noter clos dans l'index.
    Clore {
        vivant: Box<JournalVivant>,
        raison: String,
    },
    /// Une opération sur le jeu de clés (Paramètres, phrase de passe) : le
    /// fil la joue entre deux ordres, puisqu'il possède le jeu et l'index.
    Cles(OperationCles),
    /// Tout ce qui précède est traité (tests).
    #[cfg(test)]
    Calme(tokio::sync::oneshot::Sender<()>),
    /// Clore les journaux encore vivants, puis l'index, et s'arrêter.
    Arreter,
}

/// Fabrique d'écrivains injectés (tests du disque plein).
#[cfg(test)]
pub(crate) type FabriqueDeSortie = Box<dyn Fn() -> Box<dyn std::io::Write + Send> + Send + Sync>;

/// L'horloge de la purge : l'heure du système, ou avancée par un test.
type Horloge = Arc<dyn Fn() -> SystemTime + Send + Sync>;

/// Les échéances du fil.
#[derive(Clone, Copy)]
struct Periodes {
    sceau: Duration,
    purge: Duration,
    premiere_purge: Duration,
}

/// L'état applicatif du journal de session.
pub struct JournalSessions {
    dir: Option<PathBuf>,
    generation: tokio::sync::watch::Receiver<Option<Arc<Generation>>>,
    /// L'émetteur de la génération et le récepteur des ordres, en attendant
    /// que [`JournalSessions::demarrer`] les confie au fil.
    a_demarrer: Mutex<Option<DemarrageEnAttente>>,
    ordres: Mutex<Option<mpsc::Sender<Ordre>>>,
    /// Le fil signale ici qu'il a fini (arrêt).
    fin: Mutex<Option<mpsc::Receiver<()>>>,
    /// Tenu pendant tout l'arrêt : un second appel attend que le premier ait
    /// fini au lieu de rendre la main sur un arrêt en cours.
    arret: Mutex<()>,
    attente: Duration,
    attente_creation: Duration,
    periodes: Periodes,
    horloge: Horloge,
    decalage: Arc<Mutex<Option<(Instant, i32)>>>,
    /// Tenu pendant chaque relecture-écriture de `journal.yaml` : deux
    /// commandes simultanées ne doivent pas se reprendre l'une l'autre ce
    /// qu'elles viennent d'écrire.
    reglages: Arc<Mutex<()>>,
    #[cfg(test)]
    sortie_injectee: Mutex<Option<FabriqueDeSortie>>,
}

type DemarrageEnAttente = (
    tokio::sync::watch::Sender<Option<Arc<Generation>>>,
    mpsc::Receiver<Ordre>,
);

impl JournalSessions {
    /// Le journal d'un lancement dans `dir` (la racine du journal,
    /// `avash::journal::repertoire()`). `None` : pas de répertoire de
    /// données, les onglets le disent en alerte.
    #[must_use]
    pub fn nouveau(dir: Option<PathBuf>) -> Self {
        let immediate = dir.is_none().then(|| Generation {
            ecriture: None,
            ephemere: false,
            etat: EtatJournal::Alerte,
            detail: Some("aucun répertoire de données : sessions non enregistrées".to_owned()),
        });
        Self::avec(dir, immediate)
    }

    /// Un journal qui n'enregistre rien, sans fil (tests des autres modules).
    #[cfg(test)]
    pub(crate) fn inactif() -> Self {
        Self::avec(
            None,
            Some(Generation {
                ecriture: None,
                ephemere: false,
                etat: EtatJournal::Inactif,
                detail: None,
            }),
        )
    }

    fn avec(dir: Option<PathBuf>, immediate: Option<Generation>) -> Self {
        let (tx_gen, rx_gen) = tokio::sync::watch::channel(None);
        if let Some(g) = immediate {
            tx_gen.send_replace(Some(Arc::new(g)));
        }
        let (tx, rx) = mpsc::channel();
        Self {
            dir,
            generation: rx_gen,
            a_demarrer: Mutex::new(Some((tx_gen, rx))),
            ordres: Mutex::new(Some(tx)),
            fin: Mutex::new(None),
            arret: Mutex::new(()),
            attente: ATTENTE_GENERATION,
            attente_creation: ATTENTE_CREATION,
            periodes: Periodes {
                sceau: PERIODE_SCELLEMENT,
                purge: PERIODE_PURGE,
                premiere_purge: PREMIERE_PURGE,
            },
            horloge: Arc::new(SystemTime::now),
            decalage: Arc::new(Mutex::new(None)),
            reglages: Arc::new(Mutex::new(())),
            #[cfg(test)]
            sortie_injectee: Mutex::new(None),
        }
    }

    /// [`Self::nouveau`] sur `dir`, l'enregistrement activé comme le ferait
    /// l'utilisateur (un an de conservation), si `journal.yaml` ne dit rien
    /// encore : les tests qui enregistrent.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn enregistrant(dir: PathBuf) -> Self {
        if !dir.join(journal::reglages::FICHIER_REGLAGES).exists() {
            let _ = std::fs::create_dir_all(&dir);
            let _ = journal::reglages::ecrire(&dir, &journal::reglages::Reglages::d_avant());
        }
        Self::nouveau(Some(dir))
    }

    /// Périodes de scellement et de purge, et délai de la première purge,
    /// choisis (tests).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn avec_periodes(
        mut self,
        sceau: Duration,
        purge: Duration,
        premiere: Duration,
    ) -> Self {
        self.periodes = Periodes {
            sceau,
            purge,
            premiere_purge: premiere,
        };
        self
    }

    /// Attente des clés choisie (tests).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn avec_attente(mut self, attente: Duration) -> Self {
        self.attente = attente;
        self
    }

    /// Attente de la création du fichier choisie (tests).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn avec_attente_creation(mut self, attente: Duration) -> Self {
        self.attente_creation = attente;
        self
    }

    /// Horloge de la purge choisie (tests).
    #[cfg(test)]
    #[cfg(unix)]
    #[must_use]
    pub(crate) fn avec_horloge(mut self, horloge: Horloge) -> Self {
        self.horloge = horloge;
        self
    }

    /// Les sessions suivantes s'écrivent dans ce que rend `fabrique`, et non
    /// dans un fichier (tests du disque plein).
    #[cfg(test)]
    #[cfg(unix)]
    pub(crate) fn injecter_sortie(&self, fabrique: FabriqueDeSortie) {
        *self.sortie_injectee.verrou() = Some(fabrique);
    }

    #[cfg(test)]
    fn sortie_injectee(&self) -> Option<Box<dyn std::io::Write + Send>> {
        self.sortie_injectee.verrou().as_ref().map(|f| f())
    }

    #[cfg(not(test))]
    #[allow(clippy::unused_self)] // jumeau de la version de test
    fn sortie_injectee(&self) -> Option<Box<dyn std::io::Write + Send>> {
        None
    }

    /// Lance le fil du journal : clés, index, purge, puis les ordres. Sans
    /// effet sans répertoire, ou s'il est déjà lancé.
    pub fn demarrer<R: Runtime>(&self, app: AppHandle<R>) {
        let Some(dir) = self.dir.clone() else {
            return;
        };
        let Some((tx_gen, ordres)) = self.a_demarrer.verrou().take() else {
            return;
        };
        let (tx_fin, rx_fin) = mpsc::channel();
        *self.fin.verrou() = Some(rx_fin);
        let periodes = self.periodes;
        let horloge = self.horloge.clone();
        let lance = std::thread::Builder::new()
            .name("journal-sessions".into())
            .spawn(move || {
                travailler(&app, &dir, &tx_gen, &ordres, periodes, &*horloge);
                let _ = tx_fin.send(());
            });
        // Le fil n'a pas pu naître : son émetteur de génération est tombé
        // avec lui, et chaque ouverture de session le verra (alerte).
        if let Err(e) = &lance {
            tracing::error!("journal de session : fil impossible à lancer : {e}");
        }
        #[cfg(test)]
        if lance.is_ok() {
            self.attendre_les_cles();
        }
    }

    /// Sous les tests, les clés se chargent avant que `demarrer` rende la
    /// main : un test court finirait sinon avant son fil, qui chargerait ou
    /// créerait ses clés plus tard sous le bac à sable et le trousseau simulé
    /// du test suivant (variables d'environnement du processus), en
    /// concurrence avec le fil de celui-ci. Deux jeux au même compte, le
    /// dernier écrit gagnerait, et les sessions de l'autre ne se reliraient
    /// plus (« clé absente du trousseau »). L'application, elle, n'attend pas le
    /// trousseau pour s'afficher.
    #[cfg(test)]
    fn attendre_les_cles(&self) {
        let echeance = Instant::now() + Duration::from_secs(10);
        while self.generation.borrow().is_none() && Instant::now() < echeance {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Arrêt : clôt les journaux encore ouverts (`end` « shutdown »), puis
    /// l'index, et ne rend la main qu'une fois fait (au plus [`DELAI_ARRET`]).
    /// Idempotent : un second appel attend la fin du premier, puis ne fait
    /// rien. Appelé à la sortie (`RunEvent::Exit`) et, par la commande
    /// `journal_arreter`, avant une mise à jour, qui quitte sans passer par
    /// là. Les clôtures demandées après passent par un fil à part, sans
    /// index.
    pub fn arreter(&self) {
        let _une_seule_fois = self.arret.verrou();
        let Some(tx) = self.ordres.verrou().take() else {
            return;
        };
        if tx.send(Ordre::Arreter).is_err() {
            return;
        }
        drop(tx);
        if let Some(fin) = self.fin.verrou().take() {
            if fin.recv_timeout(DELAI_ARRET).is_err() {
                tracing::warn!(
                    "journal de session : arrêt inachevé, des sessions se reliront « tronquées »"
                );
            }
        }
    }

    /// Le verrou des relectures-écritures de `journal.yaml`, à prendre hors
    /// des fils asynchrones (dans `bloquant`).
    pub(crate) fn verrou_reglages(&self) -> Arc<Mutex<()>> {
        self.reglages.clone()
    }

    /// Attend que le fil ait traité tout ce qu'on lui a envoyé (tests).
    #[cfg(test)]
    pub(crate) async fn attendre_le_calme(&self) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if self.envoyer(Ordre::Calme(tx)).is_ok() {
            let _ = rx.await;
        }
    }

    fn envoyer(&self, ordre: Ordre) -> Result<(), Ordre> {
        match self.ordres.verrou().as_ref() {
            Some(tx) => tx.send(ordre).map_err(|e| e.0),
            None => Err(ordre),
        }
    }

    /// La génération publiée par le fil, une fois les clés chargées ; `None`
    /// si le fil est mort sans rien publier.
    async fn generation(&self) -> Option<Arc<Generation>> {
        let mut rx = self.generation.clone();
        let g = rx.wait_for(Option::is_some).await.ok()?;
        g.clone()
    }
}

/// Le répertoire où relire les sessions sous `provenance` : la racine du
/// journal, ou, sous clé éphémère, le répertoire voisin des sessions de ce
/// lancement (les seules que cette clé relit).
pub(crate) fn repertoire_des_sessions(dir: &Path, provenance: Provenance) -> PathBuf {
    if provenance == Provenance::Ephemere {
        repertoire_ephemere(dir)
    } else {
        dir.to_owned()
    }
}

/// Le répertoire des sessions sous clé éphémère, voisin de la racine du
/// journal (voir « Sans trousseau »).
fn repertoire_ephemere(dir: &Path) -> PathBuf {
    dir.parent()
        .map_or_else(|| dir.join("ephemere"), |p| p.join("journal-ephemere"))
}

/// Retire les fichiers éphémères d'un lancement passé (plus de
/// [`AGE_EPHEMERES`]) : leur clé est morte avec lui. Plus jeunes, ils peuvent
/// appartenir à une autre instance en cours.
fn nettoyer_ephemeres(dir: &Path) {
    let mut pile = vec![dir.to_owned()];
    while let Some(rep) = pile.pop() {
        let Ok(lecture) = std::fs::read_dir(&rep) else {
            continue;
        };
        for entree in lecture.flatten() {
            let chemin = entree.path();
            let Ok(genre) = entree.file_type() else {
                continue;
            };
            if genre.is_dir() {
                pile.push(chemin);
            } else if genre.is_file()
                && chemin.extension().is_some_and(|x| x == "avj")
                && entree
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|m| m.elapsed().ok())
                    .is_some_and(|age| age > AGE_EPHEMERES)
            {
                if let Err(e) = std::fs::remove_file(&chemin) {
                    tracing::warn!("journal : {} non retiré : {e}", chemin.display());
                }
            }
        }
    }
}

/// Charge les clés et ouvre l'index : la génération à publier, l'index, et
/// le jeu que le fil garde pour les opérations des Paramètres.
fn initialiser(dir: &Path) -> (Generation, Option<Index>, Cles) {
    // À chaque lancement, trousseau ou non : un lancement normal laisserait
    // sinon les restes éphémères d'une panne passée pour toujours.
    let ephemere = repertoire_ephemere(dir);
    nettoyer_ephemeres(&ephemere);
    match cles::charger_ou_creer(dir) {
        Ok(c) => {
            if c.phrase_a_fusionner {
                // Des sessions écrites pendant une panne du trousseau attendent
                // la phrase de passe pour être relues : le front la demande au
                // lancement et appelle `journal_fusionner`.
                tracing::warn!("journal : keys.avk attend sa phrase de passe pour être fusionné");
            }
            let (generation, index) = persistante(dir, &c.jeu, c.provenance);
            let cles = Cles {
                seconde_instance: generation.ecriture.is_none(),
                jeu: c.jeu,
                provenance: c.provenance,
                phrase: None,
                phrase_a_fusionner: c.phrase_a_fusionner,
                protege_par_phrase: false,
            };
            (generation, index, cles)
        }
        Err(e) => {
            // Rien n'est jamais écrit en clair : sans le trousseau, une clé
            // éphémère, hors de l'index persistant, et l'onglet le dit.
            // Le front propose alors la phrase de passe (`journal_phrase_definir`),
            // qui bascule à chaud les sessions suivantes vers `keys.avk`.
            tracing::warn!("journal : {e} ; clé éphémère pour ce lancement");
            let jeu = cles::ephemere();
            let generation = Generation {
                ecriture: Some(Ecriture {
                    dir: ephemere,
                    jeu: Arc::new(jeu.clone()),
                }),
                ephemere: true,
                etat: EtatJournal::Ephemere,
                detail: Some(format!(
                    "{e} : clé éphémère, les sessions de ce lancement seront illisibles après la fermeture d'Avash"
                )),
            };
            let cles = Cles {
                jeu,
                provenance: Provenance::Ephemere,
                phrase: None,
                phrase_a_fusionner: false,
                protege_par_phrase: matches!(e, cles::ErreurCles::ProtegeParPhrase),
                seconde_instance: false,
            };
            (generation, None, cles)
        }
    }
}

/// Une seconde instance retente le verrou de l'index à chaque scellement :
/// lancée pendant que la première finissait de s'arrêter, elle
/// n'enregistrerait sinon rien de tout son lancement. Le jeu est relu
/// d'abord, l'autre instance a pu le renouveler. Les onglets déjà ouverts
/// restent sans journal ; les sessions ouvertes ensuite sont enregistrées.
fn reprendre_le_verrou(
    dir: &Path,
    cles: &mut Cles,
    index: &mut Option<Index>,
    tx_gen: &tokio::sync::watch::Sender<Option<Arc<Generation>>>,
) {
    let jeu = match cles.provenance {
        Provenance::Trousseau => match cles::charger_ou_creer(dir) {
            Ok(c) if c.provenance == Provenance::Trousseau => c.jeu,
            _ => return,
        },
        Provenance::PhraseDePasse => {
            let Some(phrase) = cles.phrase.as_ref() else {
                return;
            };
            match cles::ouvrir_par_phrase(dir, phrase) {
                Ok(jeu) => jeu,
                Err(_) => return,
            }
        }
        Provenance::Ephemere => return,
    };
    let (generation, nouvel_index) = persistante(dir, &jeu, cles.provenance);
    if generation.ecriture.is_none() {
        return;
    }
    tracing::info!("journal : l'autre instance est partie, ce lancement enregistre");
    *index = nouvel_index;
    cles.jeu = jeu;
    cles.seconde_instance = false;
    tx_gen.send_replace(Some(Arc::new(generation)));
}

/// Ouvre l'index persistant sous `jeu` : la génération qui en découle (au
/// lancement, ou à chaud quand la phrase de passe est posée), et l'index.
fn persistante(dir: &Path, jeu: &JeuDeCles, provenance: Provenance) -> (Generation, Option<Index>) {
    let ecriture = Some(Ecriture {
        dir: dir.to_owned(),
        jeu: Arc::new(jeu.clone()),
    });
    match Index::ouvrir(dir, jeu, provenance) {
        Ok(index) => (
            Generation {
                ecriture,
                ephemere: false,
                etat: EtatJournal::Actif,
                detail: None,
            },
            Some(index),
        ),
        Err(ErreurIndex::TenuParUneAutreInstance) => {
            tracing::warn!(
                "journal : {TENU_PAR_UNE_AUTRE_INSTANCE}, ce lancement n'enregistre pas"
            );
            (
                Generation {
                    ecriture: None,
                    ephemere: false,
                    etat: EtatJournal::Alerte,
                    detail: Some(TENU_PAR_UNE_AUTRE_INSTANCE.to_owned()),
                },
                None,
            )
        }
        // Sans index, on enregistre quand même : une session hors index se
        // relit, la vérification la signale, et rien n'est perdu.
        Err(ErreurIndex::Autre(e)) => {
            tracing::warn!("journal : index indisponible : {e:#}");
            (
                Generation {
                    ecriture,
                    ephemere: false,
                    etat: EtatJournal::Alerte,
                    detail: Some(format!(
                        "index du journal indisponible, sessions enregistrées hors index : {e:#}"
                    )),
                },
                None,
            )
        }
    }
}

/// Une session suivie par le fil : son journal, la copie de son descripteur
/// pour la synchroniser hors des verrous, et le dernier sceau noté.
struct Suivie {
    journal: JournalOnglet,
    synchro: Option<std::fs::File>,
    scellee: Sceau,
    /// Hors index (clé éphémère) : scellée sur le disque, jamais dans
    /// l'index, même devenu durable par la bascule à chaud.
    ephemere: bool,
}

/// Le fil du journal.
fn travailler<R: Runtime>(
    app: &AppHandle<R>,
    dir: &Path,
    tx_gen: &tokio::sync::watch::Sender<Option<Arc<Generation>>>,
    ordres: &mpsc::Receiver<Ordre>,
    periodes: Periodes,
    horloge: &(dyn Fn() -> SystemTime + Send + Sync),
) {
    // Un journal d'avant garde ses défauts, écrits une fois pour toutes.
    if let Err(e) = journal::reglages::figer_l_existant(dir) {
        tracing::warn!("journal : réglages d'avant non écrits : {e:#}");
    }
    let (generation, mut index, mut cles) = initialiser(dir);
    tx_gen.send_replace(Some(Arc::new(generation)));
    let mut suivies: HashMap<String, Suivie> = HashMap::new();
    let mut ephemeres: Vec<PathBuf> = Vec::new();
    let mut prochain_sceau = Instant::now() + periodes.sceau;
    let mut prochaine_purge = Instant::now() + periodes.premiere_purge;
    loop {
        let echeance = prochain_sceau.min(prochaine_purge);
        match ordres.recv_timeout(echeance.saturating_duration_since(Instant::now())) {
            Ok(Ordre::Ouverte {
                id,
                chemin,
                synchro,
                journal,
                ephemere,
            }) => {
                if ephemere {
                    ephemeres.push(chemin);
                } else if let Some(i) = index.as_mut() {
                    i.ouverte(&id, &chemin);
                    vider_index(i);
                }
                suivies.insert(
                    id,
                    Suivie {
                        journal,
                        synchro,
                        scellee: Sceau::default(),
                        ephemere,
                    },
                );
            }
            Ok(Ordre::Clore { vivant, raison }) => {
                // L'identifiant est celui de l'écrivain, derrière le verrou
                // du disque ; seule la suivie qui pointe vers ce journal part.
                suivies.retain(|_, s| {
                    s.journal
                        .verrou()
                        .as_ref()
                        .is_some_and(|v| !Arc::ptr_eq(&v.disque, &vivant.disque))
                });
                clore_dans_l_index(*vivant, &raison, index.as_mut());
            }
            Ok(Ordre::Cles(operation)) => operation(&mut Contexte {
                dir,
                cles: &mut cles,
                index: &mut index,
                tx_gen,
            }),
            #[cfg(test)]
            Ok(Ordre::Calme(tx)) => {
                let _ = tx.send(());
            }
            Ok(Ordre::Arreter) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let maintenant = Instant::now();
        if maintenant >= prochain_sceau {
            sceller(app, &mut suivies, index.as_mut());
            if cles.seconde_instance {
                reprendre_le_verrou(dir, &mut cles, &mut index, tx_gen);
            }
            prochain_sceau = maintenant + periodes.sceau;
        }
        if maintenant >= prochaine_purge {
            if let Some(i) = index.as_mut() {
                // Les sessions que ce fil écrit encore ne sont jamais purgées,
                // si vieille que soit leur ouverture.
                let en_cours = suivies.keys().cloned().collect();
                purger(dir, i, horloge(), &en_cours);
            }
            prochaine_purge = maintenant + periodes.purge;
        }
    }
    for (_, s) in suivies.drain() {
        let pris = s.journal.verrou().take();
        if let Some(v) = pris {
            let onglet = v.disque.verrou().onglet;
            clore_dans_l_index(v, RAISON_ARRET, index.as_mut());
            signaler(
                app,
                onglet,
                EtatJournal::Alerte,
                Some(JOURNAL_ARRETE.to_owned()),
            );
        }
    }
    if let Some(i) = index {
        if let Err(e) = i.fermer() {
            tracing::warn!("journal : fermeture de l'index : {e:#}");
        }
    }
    // Clos (descripteurs rendus, ce qui compte sous Windows), les fichiers
    // éphémères de ce lancement partent : leur clé meurt avec le processus.
    for chemin in ephemeres {
        match std::fs::remove_file(&chemin) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!("journal : {} non retiré : {e}", chemin.display()),
        }
    }
}

fn vider_index(index: &mut Index) {
    if let Err(e) = index.vider() {
        tracing::warn!(
            "journal : écriture de l'index refusée, nouvel essai au prochain vidage : {e:#}"
        );
    }
}

fn clore_dans_l_index(vivant: JournalVivant, raison: &str, index: Option<&mut Index>) {
    let index = index.filter(|_| !vivant.ephemere);
    if let (Some((id, sceau)), Some(i)) = (vivant.clore(raison), index) {
        i.close(&id, sceau);
        vider_index(i);
    }
}

/// Le protocole de scellement (voir `Ecrivain::sceau`) : chaque journal
/// vivant est vidé (sous le verrou du disque), son sceau relevé, puis
/// synchronisé **hors des verrous** par la copie de son descripteur ;
/// ensuite seulement le sceau entre dans l'index, puis l'index est vidé.
fn sceller<R: Runtime>(
    app: &AppHandle<R>,
    suivies: &mut HashMap<String, Suivie>,
    index: Option<&mut Index>,
) {
    let mut sceaux = Vec::new();
    for (id, s) in suivies.iter_mut() {
        let Some((changement, Some(sceau))) = vider_le_disque(&s.journal, sceau_du) else {
            continue;
        };
        if let Some((onglet, etat, detail)) = changement {
            signaler(app, onglet, etat, detail);
        }
        // Rien de neuf depuis le dernier sceau : l'index n'a pas à grossir
        // d'une ligne par minute et par session inactive.
        if sceau == s.scellee {
            continue;
        }
        if let Some(f) = &s.synchro {
            if let Err(e) = f.sync_data() {
                // Un sceau sur des lots qui ne sont pas sur le disque ferait
                // passer une coupure de courant pour une fin retirée.
                tracing::warn!("journal de session {id} : synchronisation refusée : {e}");
                continue;
            }
        }
        s.scellee = sceau;
        if !s.ephemere {
            sceaux.push((id.clone(), sceau));
        }
    }
    if let Some(i) = index {
        if !sceaux.is_empty() {
            for (id, sceau) in sceaux {
                i.sceller(&id, sceau);
            }
            vider_index(i);
        }
    }
}

fn purger(
    dir: &Path,
    index: &mut Index,
    maintenant: SystemTime,
    en_cours: &std::collections::HashSet<String>,
) {
    let retention = journal::reglages::lire(dir).retention_jours;
    match journal::purge::purger_sauf(dir, index, retention, maintenant, en_cours) {
        Ok(0) => {}
        Ok(n) => tracing::info!("journal : {n} session(s) de plus de {retention} jours retirée(s)"),
        Err(e) => tracing::warn!("journal : purge impossible : {e:#}"),
    }
}
