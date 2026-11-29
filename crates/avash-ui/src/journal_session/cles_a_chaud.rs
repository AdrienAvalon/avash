//! Les clés, à chaud (tâche 6) : le jeu de clés vivant que tient le fil du
//! journal, et les opérations que les commandes des Paramètres lui confient.
//! Sous-module de `journal_session` (il en voit les éléments privés : la
//! génération, l'index, l'envoi des ordres).

use super::{
    persistante, Ecriture, Generation, JournalSessions, Ordre, TENU_PAR_UNE_AUTRE_INSTANCE,
};
use avash::journal::cles::{self, JeuDeCles, Provenance};
use avash::journal::index::Index;
use avash::Verrou as _;
use std::path::Path;
use std::sync::Arc;
use zeroize::Zeroizing;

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

/// Ce que dit une fusion dont les clés sont rangées mais dont `keys.avk`
/// est resté : le début du message, que le front reconnaît.
pub const FUSION_INACHEVEE: &str =
    "clés fusionnées dans le trousseau, mais keys.avk n'a pas pu être retiré";

fn fusion_inachevee(n: usize) -> String {
    format!("{FUSION_INACHEVEE} : {n} clé(s) ajoutée(s), le fichier resté se fusionnera de nouveau sans rien ajouter")
}

/// Ce que disent les commandes quand le fil n'a pas encore chargé les clés
/// (boîte de déverrouillage du trousseau restée ouverte au lancement) : même
/// esprit qu'`EN_ATTENTE_DU_TROUSSEAU` pour les onglets, une réponse au lieu
/// d'une attente sans borne.
pub const CLES_EN_ATTENTE: &str = "journal en attente du trousseau";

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
pub(super) struct Cles {
    pub(super) jeu: JeuDeCles,
    pub(super) provenance: Provenance,
    /// La phrase de `keys.avk` sous [`Provenance::PhraseDePasse`] :
    /// `cles::enregistrer` en a besoin pour réécrire le fichier après un
    /// import ou un renouvellement. Tenue en `Zeroizing`, jamais écrite.
    pub(super) phrase: Option<Zeroizing<String>>,
    /// Le jeu vient du trousseau et un `keys.avk` attend d'y être fusionné.
    pub(super) phrase_a_fusionner: bool,
    /// Clé éphémère parce que le trousseau, vide, laisse un `keys.avk` : la
    /// phrase ouvre ce fichier, puis le jeu passe dans le trousseau.
    pub(super) protege_par_phrase: bool,
    /// Une autre instance tient le journal : ce lancement n'enregistre pas,
    /// et ne touche pas au jeu, que l'autre instance range aussi (deux jeux
    /// divergents, le dernier rangé effacerait les clés de l'autre).
    pub(super) seconde_instance: bool,
}

/// Ce que le fil prête à une opération sur les clés.
pub(super) struct Contexte<'a> {
    pub(super) dir: &'a Path,
    pub(super) cles: &'a mut Cles,
    pub(super) index: &'a mut Option<Index>,
    pub(super) tx_gen: &'a tokio::sync::watch::Sender<Option<Arc<Generation>>>,
}

/// Une opération envoyée au fil ; elle porte sa réponse.
pub(super) type OperationCles = Box<dyn FnOnce(&mut Contexte<'_>) + Send>;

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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtatDesCles {
    pub provenance: Provenance,
    pub phrase: Option<PhraseDemandee>,
    pub seconde_instance: bool,
    /// Le détail que reçoivent les onglets qui s'ouvrent quand la génération
    /// en vigueur est en alerte (index indisponible, seconde instance) :
    /// après une bascule, le front dit ce qu'elle a vraiment donné.
    pub alerte: Option<String>,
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
        let alerte = self
            .tx_gen
            .borrow()
            .as_ref()
            .filter(|g| g.etat == super::EtatJournal::Alerte)
            .and_then(|g| g.detail.clone());
        EtatDesCles {
            provenance: self.cles.provenance,
            phrase,
            seconde_instance: self.cles.seconde_instance,
            alerte,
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
        let avant = self.cles.jeu.cles.len();
        match cles::fusionner_phrase(&mut self.cles.jeu, self.dir, phrase) {
            Ok(n) => {
                self.cles.phrase_a_fusionner = false;
                self.publier_jeu();
                Ok(n)
            }
            // Fusion à moitié faite (relecture de la tâche 6) : le trousseau
            // tient déjà le jeu fusionné, et `jeu` aussi, mais `keys.avk`
            // n'a pas pu être retiré. Le jeu neuf est publié quand même ; le
            // fichier resté se fusionnera de nouveau sans rien ajouter, et
            // l'utilisateur le sait.
            Err(e) if self.cles.jeu.cles.len() != avant => {
                self.publier_jeu();
                Err(format!(
                    "{} ({e:#})",
                    fusion_inachevee(self.cles.jeu.cles.len() - avant)
                ))
            }
            Err(e) => Err(format!("{e:#}")),
        }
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
        // Sans répertoire, le fil ne démarre jamais : l'ordre attendrait pour
        // toujours dans la file.
        let ordres = self
            .dir
            .as_ref()
            .and_then(|_| self.ordres.verrou().as_ref().cloned());
        let mut generation = self.generation.clone();
        let attente = self.attente;
        async move {
            let indisponible = || JOURNAL_INDISPONIBLE.to_owned();
            let ordres = ordres.ok_or_else(indisponible)?;
            // Le fil publie sa première génération une fois les clés
            // chargées ; tant qu'il attend le trousseau, l'ordre attendrait
            // derrière. On ne l'envoie qu'une fois les clés là : envoyé puis
            // abandonné, il serait joué plus tard (une phrase posée alors que
            // l'interface a dit « en attente »).
            match tokio::time::timeout(attente, generation.wait_for(Option::is_some)).await {
                Ok(Ok(_)) => {}
                Ok(Err(_)) => return Err(indisponible()),
                Err(_) => return Err(CLES_EN_ATTENTE.to_owned()),
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            ordres
                .send(Ordre::Cles(Box::new(move |ctx| {
                    let _ = tx.send(operation(ctx));
                })))
                .map_err(|_| indisponible())?;
            rx.await.unwrap_or_else(|_| Err(indisponible()))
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

    /// Une copie du jeu, pour relire le journal d'un onglet à exporter (hors
    /// du fil, comme la vérification). Elle reste côté natif : la commande
    /// d'export ne rend au front que le chemin écrit. Acceptée sous clé
    /// éphémère, dont le jeu relit les sessions de ce lancement.
    ///
    /// Limite connue : une session ouverte sous la clé éphémère **avant** que
    /// la phrase de passe ne soit posée à chaud ne se relit plus, le jeu
    /// éphémère ayant été remplacé ; son export le dit (clé absente).
    pub fn cles_pour_exporter(
        &self,
    ) -> impl std::future::Future<Output = Result<JeuDeCles, String>> + Send + 'static {
        self.demander(|ctx| Ok(ctx.cles.jeu.clone()))
    }

    /// Une copie du jeu et sa provenance, pour relire les sessions d'une
    /// intervention et en tirer les documents (hors du fil, comme la
    /// vérification). Elle reste côté natif : les commandes des documents ne
    /// rendent au front que des résumés et un aperçu déjà masqué. Acceptée
    /// sous clé éphémère, qui relit les sessions de ce lancement (dans leur
    /// répertoire à part, voir `repertoire_des_sessions`).
    pub fn cles_pour_documenter(
        &self,
    ) -> impl std::future::Future<Output = Result<(JeuDeCles, Provenance), String>> + Send + 'static
    {
        self.demander(|ctx| Ok((ctx.cles.jeu.clone(), ctx.cles.provenance)))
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
