//! Le journal de session des onglets SSH et série (conception, 6.2, 6.6 et
//! 6.9) : l'état applicatif qui tient le jeu de clés, l'index scellé et les
//! écrivains vivants, et les points d'accroche que le relais de sortie,
//! `pty_write` et `pty_resize` appellent.
//!
//! # Deux règles
//!
//! - **L'enregistrement ne retarde jamais une session.** Sur le chemin d'une
//!   frappe (`pty_write`) et de la sortie (le relais), on ne fait que noter en
//!   mémoire sous le verrou court de l'onglet ; le vidage chiffré part au
//!   rythme des messages du terminal, au même point que l'enregistreur
//!   asciicast (contrat K4), et n'écrit que dans le cache du système. Tout ce
//!   qui attend le disque ou le trousseau (création du fichier, index,
//!   synchronisation, purge, clôture) tourne hors des fils asynchrones : dans
//!   `spawn_blocking` pour l'ouverture, dans le fil du journal pour le reste.
//! - **Un échec du journal n'empêche rien.** [`ouvrir_journal`] ne rend jamais
//!   d'erreur : faute de journal, l'onglet reçoit un `journal-etat` « alerte »
//!   et la session s'ouvre quand même. Une écriture refusée en cours de route
//!   passe l'onglet en alerte, l'écrivain réessaie au vidage suivant, et
//!   l'onglet revient à son état quand l'écriture reprend.
//!
//! # Le fil du journal
//!
//! Un seul fil (`journal-sessions`) possède l'index : il le charge au
//! lancement avec les clés, purge (au lancement puis toutes les 24 h), note
//! les ouvertures et les clôtures que les sessions lui envoient, et scelle
//! toutes les 60 s chaque journal vivant. Un fil plutôt qu'un `Mutex<Index>` :
//! la purge relit toute la chaîne, et une ouverture de session qui aurait
//! attendu ce verrou aurait attendu la purge. Ici, l'ouverture crée son
//! fichier elle-même et envoie la note d'ouverture au fil sans l'attendre.
//!
//! # Numérotation des secrets
//!
//! `from_seq` d'un `secret` est le **rang de l'événement `in`** parmi les `in`
//! de la session, compté depuis 0 (non le rang parmi tous les événements) :
//! c'est le numéro passé à `DetecteurSecrets::entree`, et la relecture
//! (phase 2) compte les `in` dans l'ordre pour retrouver les octets. Un `in`
//! jeté faute de place (disque plein, plafond atteint) n'est pas compté et
//! n'est pas montré au détecteur : il n'est pas dans le fichier, la
//! numérotation de ceux qui y sont reste juste.

use avash::journal::cles::{self, JeuDeCles};
use avash::journal::index::{ErreurIndex, Index};
use avash::journal::secrets_terminal::{DetecteurSecrets, PlageSecrete};
use avash::journal::{self, millis_depuis, Ecrivain, Evenement, OrigineSecret, Sceau};
use avash::Verrou as _;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Manager as _, Runtime};

/// Taille maximale des données d'un `in` ou d'un `out` : au-delà, l'entrée
/// est découpée (entre deux caractères) en plusieurs événements. L'écrivain
/// refuse un événement de plus de 16 Mio ; découper bien avant garde aussi
/// des lots de taille régulière (décision du contrôleur, 28 novembre 2026).
pub const MORCEAU_MAX: usize = 64 * 1024;

/// Ce que dit l'onglet d'une seconde instance d'Avash, qui n'enregistre pas.
pub const TENU_PAR_UNE_AUTRE_INSTANCE: &str = "journal tenu par une autre instance d'Avash";

/// Raisons de clôture, écrites telles quelles dans l'événement `end` (le
/// contenu des journaux est en anglais).
pub(crate) const RAISON_FERMETURE: &str = "closed";
pub(crate) const RAISON_DECONNEXION: &str = "disconnected";
pub(crate) const RAISON_PANIQUE: &str = "panic";
pub(crate) const RAISON_ANNULATION: &str = "cancelled";
pub(crate) const RAISON_RECHARGEMENT: &str = "page_reloaded";
const RAISON_ARRET: &str = "shutdown";

const PERIODE_SCELLEMENT: Duration = Duration::from_secs(60);
const PERIODE_PURGE: Duration = Duration::from_hours(24);
/// À l'arrêt, on attend au plus ce délai que le fil ait clos les journaux et
/// l'index : un disque qui ne répond plus ne doit pas empêcher Avash de
/// quitter (les journaux se reliraient alors « tronqués »).
const DELAI_ARRET: Duration = Duration::from_secs(10);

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

/// Le journal vivant d'une session.
pub struct JournalVivant {
    ecrivain: Ecrivain,
    detecteur: DetecteurSecrets,
    /// Rang du prochain `in` (voir « Numérotation des secrets »).
    seq_in: u64,
    depart: Instant,
    /// L'onglet, pour `journal-etat`.
    onglet: u64,
    /// L'état annoncé à l'ouverture, auquel l'onglet revient après une panne.
    etat: EtatJournal,
    detail: Option<String>,
    /// Une écriture a été refusée et n'a pas encore réussi depuis.
    en_panne: bool,
    /// Des `secret` jetés faute de place (plafond de l'écrivain atteint
    /// pendant une panne) : leur `in`, lui, a pu entrer juste avant. Ils sont
    /// renotés après le prochain vidage réussi plutôt que perdus, sans quoi
    /// le mot de passe resterait lisible en clair dans le journal.
    secrets_en_souffrance: Vec<Evenement>,
}

impl JournalVivant {
    fn nouveau(ecrivain: Ecrivain, onglet: u64, etat: EtatJournal, detail: Option<String>) -> Self {
        Self {
            // Le zéro des `t` est celui de l'écrivain (son `end` compris), et
            // non l'instant, quelques millisecondes plus tard, où la création
            // du fichier rend la main.
            depart: ecrivain.depart(),
            ecrivain,
            detecteur: DetecteurSecrets::new(),
            seq_in: 0,
            onglet,
            etat,
            detail,
            en_panne: false,
            secrets_en_souffrance: Vec::new(),
        }
    }

    /// Note un événement ; rend faux s'il a été jeté (plafond atteint).
    fn noter(&mut self, e: Evenement) -> bool {
        let avant = self.ecrivain.evenements_perdus();
        self.ecrivain.noter(e);
        self.ecrivain.evenements_perdus() == avant
    }

    fn noter_secret(&mut self, e: Evenement) {
        if !self.noter(e.clone()) {
            self.secrets_en_souffrance.push(e);
        }
    }

    fn noter_plage(&mut self, t: u64, p: PlageSecrete) {
        self.noter_secret(Evenement::Secret {
            t,
            from_seq: p.from_seq,
            from_byte: p.from_byte,
            to_byte: p.to_byte,
            origin: p.origine,
        });
    }

    fn reprendre_secrets(&mut self) {
        for e in std::mem::take(&mut self.secrets_en_souffrance) {
            self.noter_secret(e);
        }
    }

    /// Vide l'écrivain ; rend le changement d'état à annoncer, s'il y en a un.
    fn vider(&mut self) -> Option<(u64, EtatJournal, Option<String>)> {
        let r = self.ecrivain.vider();
        if r.is_ok() {
            self.reprendre_secrets();
        }
        match r {
            Err(e) if !self.en_panne => {
                self.en_panne = true;
                tracing::warn!(onglet = self.onglet, "journal de session : {e:#}");
                Some((
                    self.onglet,
                    EtatJournal::Alerte,
                    Some(format!(
                        "écriture du journal refusée, Avash réessaie : {e:#}"
                    )),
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

    /// Clôt le fichier : verdicts de secrets encore en attente, puis `end`.
    /// Rend l'identifiant et le sceau final, `None` si la clôture a échoué
    /// (le fichier se relira « tronqué »).
    fn clore(mut self, raison: &str) -> Option<(String, Sceau)> {
        let t = millis_depuis(self.depart);
        for p in self.detecteur.fin() {
            self.noter_plage(t, p);
        }
        // Les secrets en souffrance n'entrent qu'une fois l'attente vidée :
        // renotés avant, ils retombaient sur le plafond et partaient pour de
        // bon. Un refus ici n'empêche rien, `clore` réessaie.
        if self.ecrivain.vider().is_ok() {
            self.reprendre_secrets();
        }
        let id = self.ecrivain.id().to_owned();
        match self.ecrivain.clore(raison) {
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
/// « injected ». Aucune entrée-sortie : un verrou court, de la sérialisation.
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
        if !v.noter(Evenement::In {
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
            v.noter_plage(t, p);
        }
    }
    if let (true, Some((from_seq, to_byte))) = (secret, couverte) {
        v.noter_secret(Evenement::Secret {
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
/// quand l'écrivain jette faute de place : c'est elle qui dit si une frappe
/// a eu son écho.
pub(crate) fn noter_sortie(journal: &JournalOnglet, texte: &str) {
    let mut garde = journal.verrou();
    let Some(v) = garde.as_mut() else {
        return;
    };
    let t = millis_depuis(v.depart);
    for morceau in morceaux(texte) {
        v.noter(Evenement::Out {
            t,
            data: morceau.to_owned(),
        });
        for p in v.detecteur.sortie(morceau) {
            v.noter_plage(t, p);
        }
    }
}

/// Une nouvelle taille de terminal.
pub(crate) fn noter_redimension(journal: &JournalOnglet, cols: u32, rows: u32) {
    let mut garde = journal.verrou();
    if let Some(v) = garde.as_mut() {
        let t = millis_depuis(v.depart);
        v.noter(Evenement::Resize { t, cols, rows });
    }
}

/// Chiffre et écrit ce qui attend, au rythme des messages du terminal (même
/// point que le vidage de l'enregistreur, contrat K4). Une écriture refusée
/// passe l'onglet en alerte ; la première qui réussit ensuite l'en sort.
pub(crate) fn vider<R: Runtime>(app: &AppHandle<R>, journal: &JournalOnglet) {
    let changement = journal.verrou().as_mut().and_then(JournalVivant::vider);
    if let Some((onglet, etat, detail)) = changement {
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
/// Attend que les clés soient chargées (au lancement, par le fil du
/// journal) : c'est le seul moment où l'ouverture d'une session peut
/// attendre le trousseau, comme elle l'attend déjà pour le mot de passe de
/// l'hôte.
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
    let Some(generation) = etat.generation().await else {
        signaler(
            app,
            onglet,
            EtatJournal::Alerte,
            Some("journal des sessions arrêté".to_owned()),
        );
        return journal;
    };
    let Some(ecriture) = generation.ecriture.clone() else {
        signaler(app, onglet, generation.etat, generation.detail.clone());
        return journal;
    };
    let sortie = etat.sortie_injectee();
    let cree = tokio::task::spawn_blocking(move || creer(&ecriture, meta, sortie)).await;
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
    *journal.verrou() = Some(JournalVivant::nouveau(
        ecrivain,
        onglet,
        etat_onglet,
        detail.clone(),
    ));
    let ouverte = Ordre::Ouverte {
        id,
        chemin,
        synchro,
        journal: journal.clone(),
    };
    if etat.envoyer(ouverte).is_err() {
        // Plus de fil : la session s'enregistre, mais hors de l'index, et
        // sans scellement. Rare (arrêt en cours) ; dit quand même.
        etat_onglet = EtatJournal::Alerte;
        detail = Some("index du journal arrêté : session enregistrée hors index".to_owned());
        if let Some(v) = journal.verrou().as_mut() {
            v.etat = etat_onglet;
            v.detail.clone_from(&detail);
        }
    }
    signaler(app, onglet, etat_onglet, detail);
    journal
}

/// Crée le fichier de la session et y note `meta` (hors des fils
/// asynchrones : répertoires, en-tête synchronisé, `date` pour le fuseau).
fn creer(
    ecriture: &Ecriture,
    mut meta: Evenement,
    sortie: Option<Box<dyn std::io::Write + Send>>,
) -> Result<Ecrivain, String> {
    let ouverture = SystemTime::now();
    // `meta.ts` est la date du nom du fichier, à la milliseconde près :
    // l'index les compare (60 s de tolérance) à la vérification.
    if let Evenement::Meta {
        ts, tz_offset_min, ..
    } = &mut meta
    {
        *ts = journal::ts_iso(ouverture);
        *tz_offset_min = journal::decalage_local_minutes();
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
/// La tâche 6 (phrase de passe du journal) remplacera la génération à chaud :
/// le fil fermera l'index éphémère, rouvrira celui du jeu sous phrase et
/// publiera une nouvelle génération ; les sessions déjà ouvertes gardent leur
/// écrivain (la clé de leur fichier y est), seules les suivantes changent.
struct Generation {
    /// `None` : ce lancement n'enregistre pas (seconde instance, pas de
    /// répertoire, ou application sans journal).
    ecriture: Option<Ecriture>,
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
    },
    /// Clore ce journal et le noter clos dans l'index.
    Clore {
        vivant: Box<JournalVivant>,
        raison: String,
    },
    /// Tout ce qui précède est traité (tests).
    #[cfg(test)]
    Calme(tokio::sync::oneshot::Sender<()>),
    /// Clore les journaux encore vivants, puis l'index, et s'arrêter.
    Arreter,
}

/// Fabrique d'écrivains injectés (tests du disque plein).
#[cfg(test)]
pub(crate) type FabriqueDeSortie = Box<dyn Fn() -> Box<dyn std::io::Write + Send> + Send + Sync>;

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
    periodes: (Duration, Duration),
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
            periodes: (PERIODE_SCELLEMENT, PERIODE_PURGE),
            #[cfg(test)]
            sortie_injectee: Mutex::new(None),
        }
    }

    /// Périodes de scellement et de purge choisies (tests).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn avec_periodes(mut self, scellement: Duration, purge: Duration) -> Self {
        self.periodes = (scellement, purge);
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
        let lance = std::thread::Builder::new()
            .name("journal-sessions".into())
            .spawn(move || {
                travailler(&app, &dir, &tx_gen, &ordres, periodes);
                let _ = tx_fin.send(());
            });
        // Le fil n'a pas pu naître : son émetteur de génération est tombé
        // avec lui, et chaque ouverture de session le verra (alerte).
        if let Err(e) = lance {
            tracing::error!("journal de session : fil impossible à lancer : {e}");
        }
    }

    /// Arrêt de l'application : clôt les journaux encore ouverts, puis
    /// l'index, et attend que ce soit fait (au plus [`DELAI_ARRET`]). Les
    /// clôtures demandées après passent par un fil à part, sans index.
    pub fn arreter(&self) {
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

/// Charge les clés et ouvre l'index : la génération à publier, et l'index.
fn initialiser(dir: &Path) -> (Generation, Option<Index>) {
    let (jeu, provenance, etat, detail) = match cles::charger_ou_creer(dir) {
        Ok(c) => {
            if c.phrase_a_fusionner {
                // Des sessions écrites pendant une panne du trousseau attendent
                // la phrase de passe pour être relues (tâche 6).
                tracing::warn!("journal : keys.avk attend sa phrase de passe pour être fusionné");
            }
            (c.jeu, c.provenance, EtatJournal::Actif, None)
        }
        Err(e) => {
            // Rien n'est jamais écrit en clair : sans le trousseau, une clé
            // éphémère, et l'onglet le dit (6.9). La saisie de la phrase de
            // passe arrive avec la tâche 6.
            tracing::warn!("journal : {e} ; clé éphémère pour ce lancement");
            (
                cles::ephemere(),
                cles::Provenance::Ephemere,
                EtatJournal::Ephemere,
                Some(format!(
                    "{e} : clé éphémère, les sessions de ce lancement seront illisibles après la fermeture d'Avash"
                )),
            )
        }
    };
    let ecriture = Some(Ecriture {
        dir: dir.to_owned(),
        jeu: Arc::new(jeu.clone()),
    });
    match Index::ouvrir(dir, &jeu, provenance) {
        Ok(index) => (
            Generation {
                ecriture,
                etat,
                detail,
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
/// pour la synchroniser hors du verrou, et le dernier sceau noté.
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
    (periode_sceau, periode_purge): (Duration, Duration),
) {
    let (generation, mut index) = initialiser(dir);
    tx_gen.send_replace(Some(Arc::new(generation)));
    if let Some(i) = index.as_mut() {
        purger(dir, i);
    }
    let mut suivies: HashMap<String, Suivie> = HashMap::new();
    let mut prochain_sceau = Instant::now() + periode_sceau;
    let mut prochaine_purge = Instant::now() + periode_purge;
    loop {
        let echeance = prochain_sceau.min(prochaine_purge);
        match ordres.recv_timeout(echeance.saturating_duration_since(Instant::now())) {
            Ok(Ordre::Ouverte {
                id,
                chemin,
                synchro,
                journal,
            }) => {
                if let Some(i) = index.as_mut() {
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
                suivies.remove(vivant.ecrivain.id());
                clore_dans_l_index(*vivant, &raison, index.as_mut());
            }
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
            prochain_sceau = maintenant + periode_sceau;
        }
        if maintenant >= prochaine_purge {
            if let Some(i) = index.as_mut() {
                purger(dir, i);
            }
            prochaine_purge = maintenant + periode_purge;
        }
    }
    for (_, s) in suivies.drain() {
        let pris = s.journal.verrou().take();
        if let Some(v) = pris {
            clore_dans_l_index(v, RAISON_ARRET, index.as_mut());
        }
    }
    if let Some(i) = index {
        if let Err(e) = i.fermer() {
            tracing::warn!("journal : fermeture de l'index : {e:#}");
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
/// vivant est vidé sous son verrou, son sceau relevé, puis synchronisé
/// **hors du verrou** par la copie de son descripteur ; ensuite seulement le
/// sceau entre dans l'index, puis l'index est vidé.
fn sceller<R: Runtime>(
    app: &AppHandle<R>,
    suivies: &mut HashMap<String, Suivie>,
    index: Option<&mut Index>,
) {
    let mut sceaux = Vec::new();
    for (id, s) in suivies.iter_mut() {
        let (sceau, changement) = {
            let mut garde = s.journal.verrou();
            let Some(v) = garde.as_mut() else {
                continue;
            };
            let changement = v.vider();
            (v.ecrivain.sceau(), changement)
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

fn purger(dir: &Path, index: &mut Index) {
    let retention = journal::reglages::lire(dir).retention_jours;
    match journal::purge::purger(dir, index, retention, SystemTime::now()) {
        Ok(0) => {}
        Ok(n) => tracing::info!("journal : {n} session(s) de plus de {retention} jours retirée(s)"),
        Err(e) => tracing::warn!("journal : purge impossible : {e:#}"),
    }
}
