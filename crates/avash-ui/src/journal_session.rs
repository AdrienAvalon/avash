//! Le journal de session des onglets SSH et série (conception, 6.2, 6.6 et
//! 6.9) : l'état applicatif qui tient le jeu de clés, l'index scellé et les
//! écrivains vivants, et les points d'accroche que le relais de sortie,
//! `pty_write` et `pty_resize` appellent.
//!
//! # Deux règles
//!
//! - **L'enregistrement ne retarde jamais une session.** Chaque onglet a
//!   deux verrous. Le premier, celui de l'onglet ([`JournalOnglet`]), ne
//!   garde qu'une **file d'attente** d'événements en clair et le détecteur de
//!   secrets : `pty_write` et la réception de la sortie n'y font qu'empiler,
//!   et `pty_write` ne prend jamais que lui. Le second, celui du disque,
//!   tient l'écrivain : le vidage le prend, échange la file en O(1) sous le
//!   premier, puis sérialise, chiffre et écrit sous le second seulement.
//!   Relecture de la tâche 5 : avec un seul verrou, une frappe attendait le
//!   chiffrement et le `write(2)` d'un vidage (jusqu'à 64 Mio après une
//!   panne de disque) ou d'un scellement. Tout ce qui attend le disque ou le
//!   trousseau en dehors du vidage (création du fichier, index,
//!   synchronisation, purge, clôture) tourne hors des fils asynchrones.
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
//! Relecture de la tâche 5 : ouvrir l'index persistant sous une clé
//! éphémère tournait le vrai `index.avj` et en écrivait un nouveau qu'aucun
//! lancement suivant ne pourrait relire, une chaîne rompue pour toujours
//! après un seul lancement sans trousseau ; et des sessions illisibles,
//! inconnues de l'index, se seraient mêlées aux autres sans que la purge ne
//! les retire jamais. Les fichiers éphémères de plus de 24 h, illisibles par
//! construction, sont retirés au lancement.
//!
//! # Numérotation des secrets
//!
//! `from_seq` d'un `secret` est le **rang de l'événement `in`** parmi les `in`
//! de la session, compté depuis 0 (non le rang parmi tous les événements) :
//! c'est le numéro passé à `DetecteurSecrets::entree`, et la relecture
//! (phase 2) compte les `in` dans l'ordre pour retrouver les octets. Un `in`
//! jeté faute de place n'est ni compté ni montré au détecteur. Les `secret`,
//! eux, ne sont **jamais** jetés de la file (quelques dizaines d'octets) et
//! partent dans le même vidage que leur `in` ou après lui : l'écrivain les
//! reçoit par tranches qui tiennent sous ses plafonds, il ne jette rien de
//! ce que la file a accepté.

use avash::journal::cles::{self, JeuDeCles, Provenance};
use avash::journal::index::{ErreurIndex, Index};
use avash::journal::secrets_terminal::{DetecteurSecrets, PlageSecrete};
use avash::journal::{self, millis_depuis, Ecrivain, Evenement, OrigineSecret, Sceau};
use avash::Verrou as _;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Manager as _, Runtime};
use zeroize::Zeroizing;

/// Taille maximale des données d'un `in` ou d'un `out` : au-delà, l'entrée
/// est découpée (entre deux caractères) en plusieurs événements. L'écrivain
/// refuse un événement de plus de 16 Mio ; découper bien avant garde aussi
/// des lots de taille régulière (décision du contrôleur, 28 novembre 2026).
pub const MORCEAU_MAX: usize = 64 * 1024;

/// Ce que dit l'onglet d'une seconde instance d'Avash, qui n'enregistre pas.
pub const TENU_PAR_UNE_AUTRE_INSTANCE: &str = "journal tenu par une autre instance d'Avash";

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
/// sans journal (relecture de la tâche 5 : l'attente était sans borne).
const ATTENTE_GENERATION: Duration = Duration::from_secs(3);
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
fn taille(e: &Evenement) -> usize {
    match e {
        Evenement::In { data, .. } | Evenement::Out { data, .. } => data.len() + 64,
        Evenement::Meta { host, alias, .. } => host.len() + alias.len() + 256,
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
    /// Rang du prochain `in` (voir « Numérotation des secrets »).
    seq_in: u64,
    depart: Instant,
    /// L'écrivain, derrière le verrou du disque.
    disque: Arc<Mutex<Disque>>,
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
            seq_in: 0,
            // Le zéro des `t` est celui de l'écrivain (son `end` compris), et
            // non l'instant, quelques millisecondes plus tard, où la création
            // du fichier rend la main.
            depart: ecrivain.depart(),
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

    /// Un `secret` n'est jamais jeté : son `in` est peut-être déjà dans la
    /// file, et sans lui le mot de passe serait lisible en clair.
    fn mettre_plage(&mut self, t: u64, p: PlageSecrete) {
        self.attente.push(Evenement::Secret {
            t,
            from_seq: p.from_seq,
            from_byte: p.from_byte,
            to_byte: p.to_byte,
            origin: p.origine,
        });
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
    fn clore(mut self, raison: &str) -> Option<(String, Sceau)> {
        let t = millis_depuis(self.depart);
        for p in self.detecteur.fin() {
            self.mettre_plage(t, p);
        }
        let mut lot = Some(self.prendre());
        let mut disque = self.disque.verrou();
        // Deux passes, toutes deux par tranches : `ecrire` ne prend la file
        // que si le reste d'un vidage interrompu est passé. Deuxième relecture
        // de la tâche 5 : la file était sinon remise d'un bloc, au-delà des
        // plafonds de l'écrivain, et le `secret` différé (en dernier) tombait
        // alors que son `in` était déjà écrit.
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
                Some((id, fin.sceau))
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
    pub(crate) fn clore_pour_test(self) {
        assert!(self.clore("closed").is_some(), "clôture refusée");
    }
}

/// À la clôture, le disque a refusé : ce qui n'est pas parti est remis à
/// l'écrivain (`clore` réessaie d'écrire) sans jamais pouvoir trahir un
/// secret. L'écrivain tient au plus une tranche en attente, loin de son
/// plafond ; mais l'`in` d'un mot de passe peut y être déjà, et son `secret`
/// ici. Seuls les `secret` passent donc, tout le reste est écarté et compté
/// dans une note (des `resize` remis en nombre suffisaient à faire tomber le
/// `secret` sous le plafond) : un `secret` dont l'`in` n'est pas écrit ne
/// masque rien, alors qu'un `in` écrit sans son `secret` serait lisible en
/// clair. Les `in` écartés étant les derniers, la numérotation de ceux du
/// fichier ne bouge pas.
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
/// l'envoi dans le canal. `secret` : Avash injecte un secret (mot de passe
/// enregistré, snippet secret), toute l'entrée est couverte par un `secret`
/// « injected ». Ni entrée-sortie ni sérialisation : le verrou de l'onglet,
/// une copie dans la file, le détecteur.
pub(crate) fn noter_entree(journal: &JournalOnglet, data: &str, paste: bool, secret: bool) {
    let mut garde = journal.verrou();
    let Some(v) = garde.as_mut() else {
        return;
    };
    let t = millis_depuis(v.depart);
    // Le premier `in` noté et les octets notés depuis lui : la plage d'un
    // secret injecté. Les morceaux jetés n'y sont pas, et ne sont pas
    // comptés : ceux qui restent sont consécutifs dans la numérotation.
    let mut couverte: Option<(u64, u64)> = None;
    for morceau in morceaux(data) {
        if !v.mettre(Evenement::In {
            t,
            data: morceau.to_owned(),
            paste,
        }) {
            continue;
        }
        let seq = v.seq_in;
        v.seq_in += 1;
        let c = couverte.get_or_insert((seq, 0));
        c.1 += morceau.len() as u64;
        for p in v.detecteur.entree(seq, morceau) {
            v.mettre_plage(t, p);
        }
    }
    if let (true, Some((from_seq, to_byte))) = (secret, couverte) {
        v.attente.push(Evenement::Secret {
            t,
            from_seq,
            from_byte: 0,
            to_byte,
            origin: OrigineSecret::Injected,
        });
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
        for p in v.detecteur.sortie(morceau) {
            v.mettre_plage(t, p);
        }
    }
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

/// Prend la file de l'onglet (sous son verrou, un instant).
fn prendre_la_file(journal: &JournalOnglet) -> Vec<Evenement> {
    journal
        .verrou()
        .as_mut()
        .map_or_else(Vec::new, JournalVivant::prendre)
}

/// Vide la file de l'onglet sous le verrou du disque ; rend le changement
/// d'état et le sceau atteint. Le verrou de l'onglet n'est pris qu'un
/// instant, pour échanger la file : jamais pendant l'écriture.
fn vider_le_disque(journal: &JournalOnglet) -> Option<(Option<Changement>, Option<Sceau>)> {
    let disque = journal.verrou().as_ref().map(|v| v.disque.clone())?;
    let mut d = disque.verrou();
    let changement = d.vider(|| prendre_la_file(journal));
    Some((changement, d.ecrivain.as_ref().map(Ecrivain::sceau)))
}

/// Chiffre et écrit ce qui attend, au rythme des messages du terminal (même
/// point que le vidage de l'enregistreur, contrat K4). Une écriture refusée
/// passe l'onglet en alerte ; la première qui réussit ensuite l'en sort.
pub(crate) fn vider<R: Runtime>(app: &AppHandle<R>, journal: &JournalOnglet) {
    if let Some((Some((onglet, etat, detail)), _)) = vider_le_disque(journal) {
        signaler(app, onglet, etat, detail);
    }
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
    let cree = tokio::task::spawn_blocking(move || creer(&ecriture, &decalage, meta, sortie)).await;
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
    let vivant = JournalVivant::nouveau(ecrivain, onglet, etat_onglet, detail.clone());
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

/// Le décalage horaire local, relu au plus une fois par minute : un
/// processus `date` par ouverture de session était un coût pour rien.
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
    periodes: Periodes,
    horloge: Horloge,
    decalage: Arc<Mutex<Option<(Instant, i32)>>>,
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
            periodes: Periodes {
                sceau: PERIODE_SCELLEMENT,
                purge: PERIODE_PURGE,
                premiere_purge: PREMIERE_PURGE,
            },
            horloge: Arc::new(SystemTime::now),
            decalage: Arc::new(Mutex::new(None)),
            #[cfg(test)]
            sortie_injectee: Mutex::new(None),
        }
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

    /// Horloge de la purge choisie (tests).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn avec_horloge(mut self, horloge: Horloge) -> Self {
        self.horloge = horloge;
        self
    }

    /// Les sessions suivantes s'écrivent dans ce que rend `fabrique`, et non
    /// dans un fichier (tests du disque plein).
    #[cfg(test)]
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
        if let Err(e) = lance {
            tracing::error!("journal de session : fil impossible à lancer : {e}");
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
    // À chaque lancement, trousseau ou non : un lancement normal laissait
    // sinon les restes éphémères d'une panne passée pour toujours (deuxième
    // relecture de la tâche 5).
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
            // éphémère, hors de l'index persistant, et l'onglet le dit (6.9).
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
        // relit, la vérification la signale, et rien n'est perdu (6.9).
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
            prochain_sceau = maintenant + periodes.sceau;
        }
        if maintenant >= prochaine_purge {
            if let Some(i) = index.as_mut() {
                purger(dir, i, horloge());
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
        let Some((changement, Some(sceau))) = vider_le_disque(&s.journal) else {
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
        sceaux.push((id.clone(), sceau));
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

fn purger(dir: &Path, index: &mut Index, maintenant: SystemTime) {
    let retention = journal::reglages::lire(dir).retention_jours;
    match journal::purge::purger(dir, index, retention, maintenant) {
        Ok(0) => {}
        Ok(n) => tracing::info!("journal : {n} session(s) de plus de {retention} jours retirée(s)"),
        Err(e) => tracing::warn!("journal : purge impossible : {e:#}"),
    }
}

// ---------- Les clés, à chaud (tâche 6) ----------
//
// Le fil possède le jeu de clés vivant comme il possède l'index : les
// commandes des Paramètres (export, import, renouvellement, phrase de passe,
// fusion) lui envoient leur opération et attendent sa réponse, sans jamais
// tenir un verrou que le fil prendrait aussi. Une opération qui change le
// jeu le range d'abord là d'où il vient (`cles::enregistrer`), puis publie
// une nouvelle génération : les sessions suivantes s'écrivent sous le jeu
// neuf, celles en cours gardent la clé de leur fichier.
//
// Limite connue : l'index de ce lancement reste sous la clé courante de son
// ouverture jusqu'au lancement suivant (un renouvellement ne le rouvre pas,
// ce qui le tournerait au milieu d'une session et relâcherait un instant le
// verrou d'instance). L'ancienne clé, gardée dans le jeu, le relit.

/// Longueur minimale d'une phrase de passe du journal, en caractères (et non
/// en octets : « é » compte pour un). Exigée à la création de `keys.avk` et à
/// l'export ; à l'ouverture, à l'import et à la fusion, la phrase est celle
/// d'un fichier déjà écrit, que seul son déchiffrement juge.
pub const PHRASE_MIN: usize = 12;

/// Ce que disent les commandes quand le journal des sessions ne tourne pas.
pub const JOURNAL_INDISPONIBLE: &str = "journal des sessions indisponible";

/// Le refus d'une opération qui suppose une clé durable, sous clé éphémère.
pub const CLE_EPHEMERE: &str =
    "le journal tourne sous une clé éphémère : définis d'abord sa phrase de passe";

/// Refuse une phrase de passe trop courte pour être créée ou exportée.
///
/// # Errors
/// Moins de [`PHRASE_MIN`] caractères.
pub fn verifier_longueur(phrase: &str) -> Result<(), String> {
    if phrase.chars().count() < PHRASE_MIN {
        return Err(format!(
            "phrase de passe trop courte : {PHRASE_MIN} caractères au moins"
        ));
    }
    Ok(())
}

/// Le jeu de clés vivant, tenu par le fil, et ce qu'il faut pour le ranger.
struct Cles {
    jeu: JeuDeCles,
    provenance: Provenance,
    /// La phrase de `keys.avk` sous [`Provenance::PhraseDePasse`] :
    /// `cles::enregistrer` en a besoin pour réécrire le fichier après un
    /// import ou un renouvellement. Tenue en `Zeroizing`, jamais écrite.
    phrase: Option<Zeroizing<String>>,
    /// Le jeu vient du trousseau et un `keys.avk` attend d'y être fusionné.
    phrase_a_fusionner: bool,
    /// Clé éphémère parce que le trousseau, vide, laisse un `keys.avk` : la
    /// phrase ouvre ce fichier, puis le jeu passe dans le trousseau.
    protege_par_phrase: bool,
    /// Une autre instance tient le journal : ce lancement n'enregistre pas,
    /// et ne touche pas au jeu, que l'autre instance range aussi (deux jeux
    /// divergents, le dernier rangé effacerait les clés de l'autre).
    seconde_instance: bool,
}

/// Ce que le fil prête à une opération sur les clés.
struct Contexte<'a> {
    dir: &'a Path,
    cles: &'a mut Cles,
    index: &'a mut Option<Index>,
    tx_gen: &'a tokio::sync::watch::Sender<Option<Arc<Generation>>>,
}

/// Une opération envoyée au fil ; elle porte sa réponse.
type OperationCles = Box<dyn FnOnce(&mut Contexte<'_>) + Send>;

/// La phrase de passe que les Paramètres doivent demander, s'il y en a une.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PhraseDemandee {
    /// Pas de `keys.avk` : en créer un (phrase saisie deux fois).
    Creer,
    /// `keys.avk` existe : l'ouvrir par sa phrase.
    Ouvrir,
    /// Un `keys.avk` né pendant une panne du trousseau attend la fusion.
    Fusionner,
}

/// L'état du jeu de clés, tel que les Paramètres le montrent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EtatDesCles {
    pub provenance: Provenance,
    pub phrase: Option<PhraseDemandee>,
    pub seconde_instance: bool,
}

impl Contexte<'_> {
    /// Refuse une opération qui change le jeu, ou qui suppose une clé
    /// durable.
    fn durable(&self) -> Result<(), String> {
        if self.cles.seconde_instance {
            return Err(TENU_PAR_UNE_AUTRE_INSTANCE.to_owned());
        }
        if self.cles.provenance == Provenance::Ephemere {
            return Err(CLE_EPHEMERE.to_owned());
        }
        Ok(())
    }

    fn etat(&self) -> EtatDesCles {
        let phrase = match self.cles.provenance {
            _ if self.cles.seconde_instance => None,
            Provenance::Ephemere => {
                match std::fs::symlink_metadata(self.dir.join(cles::FICHIER_PHRASE)) {
                    Ok(_) => Some(PhraseDemandee::Ouvrir),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        Some(PhraseDemandee::Creer)
                    }
                    // Présence inconnue (droits, disque) : rien à proposer, une
                    // création risquerait de doubler un jeu existant.
                    Err(_) => None,
                }
            }
            Provenance::Trousseau if self.cles.phrase_a_fusionner => {
                Some(PhraseDemandee::Fusionner)
            }
            Provenance::Trousseau | Provenance::PhraseDePasse => None,
        };
        EtatDesCles {
            provenance: self.cles.provenance,
            phrase,
            seconde_instance: self.cles.seconde_instance,
        }
    }

    /// Range `jeu` là d'où il vient, puis en fait le jeu vivant et le publie.
    fn adopter(&mut self, jeu: JeuDeCles) -> Result<(), String> {
        cles::enregistrer(
            &jeu,
            &self.cles.provenance,
            self.dir,
            self.cles.phrase.as_deref().map(String::as_str),
        )
        .map_err(|e| format!("{e:#}"))?;
        self.cles.jeu = jeu;
        self.publier_jeu();
        Ok(())
    }

    /// Republie la génération en vigueur sous le jeu vivant : même état
    /// annoncé, même répertoire, nouvelle clé courante.
    fn publier_jeu(&self) {
        let actuelle = self.tx_gen.borrow().clone();
        let Some(g) = actuelle else {
            return;
        };
        let Some(e) = g.ecriture.as_ref().filter(|_| !g.ephemere) else {
            return;
        };
        self.tx_gen.send_replace(Some(Arc::new(Generation {
            ecriture: Some(Ecriture {
                dir: e.dir.clone(),
                jeu: Arc::new(self.cles.jeu.clone()),
            }),
            ephemere: false,
            etat: g.etat,
            detail: g.detail.clone(),
        })));
    }

    fn exporter(&self, phrase: &str) -> Result<Vec<u8>, String> {
        self.durable()?;
        verifier_longueur(phrase)?;
        cles::exporter(&self.cles.jeu, phrase).map_err(|e| format!("{e:#}"))
    }

    fn importer(&mut self, donnees: &[u8], phrase: &str) -> Result<usize, String> {
        self.durable()?;
        let mut jeu = self.cles.jeu.clone();
        let n = cles::importer(&mut jeu, donnees, phrase).map_err(|e| format!("{e:#}"))?;
        if n > 0 {
            self.adopter(jeu)?;
        }
        Ok(n)
    }

    fn renouveler(&mut self) -> Result<(), String> {
        self.durable()?;
        let mut jeu = self.cles.jeu.clone();
        cles::renouveler(&mut jeu);
        self.adopter(jeu)
    }

    fn fusionner(&mut self, phrase: &str) -> Result<usize, String> {
        if self.cles.seconde_instance {
            return Err(TENU_PAR_UNE_AUTRE_INSTANCE.to_owned());
        }
        if !(self.cles.provenance == Provenance::Trousseau && self.cles.phrase_a_fusionner) {
            return Err("aucun keys.avk n'attend d'être fusionné".to_owned());
        }
        let n = cles::fusionner_phrase(&mut self.cles.jeu, self.dir, phrase)
            .map_err(|e| format!("{e:#}"))?;
        self.cles.phrase_a_fusionner = false;
        self.publier_jeu();
        Ok(n)
    }

    /// Pose la phrase de passe d'un lancement sans trousseau : ouvre
    /// `keys.avk` s'il existe, le crée sinon, puis ouvre l'index persistant
    /// et publie une génération durable. Les sessions déjà ouvertes finissent
    /// sous la clé éphémère (leur écrivain la tient) ; les suivantes
    /// s'écrivent dans la racine du journal, sous l'index.
    fn definir_phrase(&mut self, phrase: Zeroizing<String>) -> Result<Provenance, String> {
        if self.cles.provenance != Provenance::Ephemere {
            return Err("le journal a déjà une clé durable".to_owned());
        }
        let present = match std::fs::symlink_metadata(self.dir.join(cles::FICHIER_PHRASE)) {
            Ok(_) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(format!("{} inaccessible : {e}", cles::FICHIER_PHRASE)),
        };
        let (jeu, provenance, gardee) = if present {
            let mut jeu =
                cles::ouvrir_par_phrase(self.dir, &phrase).map_err(|e| format!("{e:#}"))?;
            if self.cles.protege_par_phrase {
                // Le trousseau répond mais était vide : le jeu y passe, et
                // `keys.avk` disparaît (`fusionner_phrase` sans clé à ajouter).
                // S'il refuse, le jeu reste sous phrase de passe.
                match cles::fusionner_phrase(&mut jeu, self.dir, &phrase) {
                    Ok(_) => (jeu, Provenance::Trousseau, None),
                    Err(e) => {
                        tracing::warn!("journal : passage du jeu dans le trousseau refusé : {e:#}");
                        (jeu, Provenance::PhraseDePasse, Some(phrase))
                    }
                }
            } else {
                (jeu, Provenance::PhraseDePasse, Some(phrase))
            }
        } else {
            verifier_longueur(&phrase)?;
            let jeu = cles::creer_par_phrase(self.dir, &phrase).map_err(|e| format!("{e:#}"))?;
            (jeu, Provenance::PhraseDePasse, Some(phrase))
        };
        let (generation, index) = persistante(self.dir, &jeu, provenance);
        *self.index = index;
        *self.cles = Cles {
            seconde_instance: generation.ecriture.is_none(),
            jeu,
            provenance,
            phrase: gardee,
            phrase_a_fusionner: false,
            protege_par_phrase: false,
        };
        self.tx_gen.send_replace(Some(Arc::new(generation)));
        tracing::info!("journal : clé durable posée à chaud ({provenance:?})");
        Ok(provenance)
    }
}

impl JournalSessions {
    /// La racine du journal, `None` sans répertoire de données.
    #[must_use]
    pub fn racine(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Confie `operation` au fil et rend sa réponse. Le futur rendu ne
    /// garde aucun emprunt de `self` : une commande peut l'attendre après
    /// avoir rendu l'état de l'application.
    fn demander<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Contexte<'_>) -> Result<T, String> + Send + 'static,
    ) -> impl std::future::Future<Output = Result<T, String>> + Send + 'static {
        let (tx, rx) = tokio::sync::oneshot::channel();
        // Sans répertoire, le fil ne démarre jamais : l'ordre attendrait pour
        // toujours dans la file.
        let envoye = self.dir.is_some()
            && self
                .envoyer(Ordre::Cles(Box::new(move |ctx| {
                    let _ = tx.send(operation(ctx));
                })))
                .is_ok();
        async move {
            if !envoye {
                return Err(JOURNAL_INDISPONIBLE.to_owned());
            }
            rx.await
                .unwrap_or_else(|_| Err(JOURNAL_INDISPONIBLE.to_owned()))
        }
    }

    /// L'état du jeu de clés.
    pub fn etat_des_cles(
        &self,
    ) -> impl std::future::Future<Output = Result<EtatDesCles, String>> + Send + 'static {
        self.demander(|ctx| Ok(ctx.etat()))
    }

    /// Une copie du jeu et sa provenance, pour la vérification (qui relit
    /// tout le journal hors du fil). Refusée sous clé éphémère : elle ne relit
    /// rien de ce qui est sur le disque.
    pub fn cles_pour_verifier(
        &self,
    ) -> impl std::future::Future<Output = Result<(JeuDeCles, Provenance), String>> + Send + 'static
    {
        self.demander(|ctx| {
            if ctx.cles.provenance == Provenance::Ephemere {
                return Err(CLE_EPHEMERE.to_owned());
            }
            Ok((ctx.cles.jeu.clone(), ctx.cles.provenance))
        })
    }

    /// Le jeu chiffré sous `phrase` (format `AVK1`), prêt à écrire.
    pub fn exporter_cles(
        &self,
        phrase: Zeroizing<String>,
    ) -> impl std::future::Future<Output = Result<Vec<u8>, String>> + Send + 'static {
        self.demander(move |ctx| ctx.exporter(&phrase))
    }

    /// Ajoute au jeu les clés d'un export ; rend combien sont nouvelles.
    pub fn importer_cles(
        &self,
        donnees: Vec<u8>,
        phrase: Zeroizing<String>,
    ) -> impl std::future::Future<Output = Result<usize, String>> + Send + 'static {
        self.demander(move |ctx| ctx.importer(&donnees, &phrase))
    }

    /// Une clé courante neuve ; les anciennes restent pour relire.
    pub fn renouveler_cle(
        &self,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
        // La méthode seule, que clippy propose, ne vaut pas pour toute durée
        // de vie du contexte (`FnOnce` pas assez général) : la fermeture, si.
        #[allow(clippy::redundant_closure_for_method_calls)]
        self.demander(|ctx| ctx.renouveler())
    }

    /// Pose la phrase de passe d'un lancement sans trousseau.
    pub fn definir_phrase(
        &self,
        phrase: Zeroizing<String>,
    ) -> impl std::future::Future<Output = Result<Provenance, String>> + Send + 'static {
        self.demander(move |ctx| ctx.definir_phrase(phrase))
    }

    /// Fusionne dans le jeu du trousseau le `keys.avk` né pendant une panne.
    pub fn fusionner(
        &self,
        phrase: Zeroizing<String>,
    ) -> impl std::future::Future<Output = Result<usize, String>> + Send + 'static {
        self.demander(move |ctx| ctx.fusionner(&phrase))
    }
}
