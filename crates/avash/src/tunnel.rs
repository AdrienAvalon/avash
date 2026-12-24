//! Tunnels SSH : redirections de port locales (`ssh -L`), distantes
//! (`ssh -R`) et dynamiques SOCKS5 (`ssh -D`).
//!
//! Un tunnel vit sur sa propre connexion SSH, indépendante des onglets de
//! terminal : fermer un onglet ne coupe pas un tunnel, et inversement.
//! Les définitions sont conservées dans `~/.config/avash/tunnels.yaml`.

use crate::ssh::{AvashSession, FinRelais, ForwardCounters, LecteurDeCanal, MESSAGE_CLIENT_MUET};
use crate::Verrou as _;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;

/// Sens d'un tunnel, avec la lettre `ssh` correspondante.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TunnelKind {
    /// `-L` : un port chez nous mène, via le serveur, à une destination.
    Local,
    /// `-R` : un port sur le serveur mène, via nous, à une destination locale.
    Remote,
    /// `-D` : un mandataire SOCKS5 chez nous, sortant par le serveur.
    Dynamic,
}

/// Définition persistante d'un tunnel, rattachée à un hôte de `~/.ssh/config`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelDef {
    pub id: String,
    pub alias: String,
    pub kind: TunnelKind,
    /// Port écouté : chez nous (`-L`, `-D`) ou sur le serveur (`-R`). Jamais
    /// 0 : [`TunnelDef::validate`] le refuse dans les trois sens.
    pub bind_port: u16,
    /// Destination : jointe par le serveur (`-L`) ou chez nous (`-R`).
    /// Sans objet en `-D`.
    #[serde(default)]
    pub target_host: String,
    #[serde(default)]
    pub target_port: u16,
    /// Libellé libre, facultatif.
    #[serde(default)]
    pub name: String,
}

impl TunnelDef {
    /// Crée une définition avec un identifiant neuf.
    #[must_use]
    pub fn new(
        alias: &str,
        kind: TunnelKind,
        bind_port: u16,
        target_host: &str,
        target_port: u16,
        name: &str,
    ) -> Self {
        Self {
            id: format!("t-{:016x}", rand::random::<u64>()),
            alias: alias.to_string(),
            kind,
            bind_port,
            target_host: target_host.trim().to_string(),
            target_port,
            name: name.trim().to_string(),
        }
    }

    /// Refuse une définition incohérente avec un message actionnable.
    pub fn validate(&self) -> Result<()> {
        if self.alias.trim().is_empty() {
            bail!("Le tunnel n'est rattaché à aucun hôte.");
        }
        match self.kind {
            TunnelKind::Dynamic => {
                if self.bind_port == 0 {
                    bail!("Un mandataire SOCKS a besoin d'un port local fixe (ex. 1080).");
                }
            }
            TunnelKind::Local | TunnelKind::Remote => {
                if self.target_host.trim().is_empty() {
                    bail!("L'hôte de destination est vide.");
                }
                if self.target_port == 0 {
                    bail!("Le port de destination est vide.");
                }
                // Un port à 0 n'est valide en SSH qu'en `-R` (le serveur le
                // choisit), et il y serait inutilisable : personne ne saurait
                // où se connecter. OpenSSH refuse lui-même `-L 0:…` et `-D 0`
                // (« Bad local/dynamic forwarding specification »).
                if self.bind_port == 0 {
                    bail!("Le port d'écoute est vide.");
                }
            }
        }
        Ok(())
    }

    /// Résumé lisible, dans le sens du trafic.
    #[must_use]
    pub fn describe(&self) -> String {
        match self.kind {
            TunnelKind::Local => format!(
                "localhost:{} → {} → {}:{}",
                self.bind_port, self.alias, self.target_host, self.target_port
            ),
            TunnelKind::Remote => format!(
                "{}:{} → localhost → {}:{}",
                self.alias, self.bind_port, self.target_host, self.target_port
            ),
            TunnelKind::Dynamic => format!("SOCKS5 localhost:{} → {}", self.bind_port, self.alias),
        }
    }
}

/// Instantané des compteurs, sérialisable pour l'interface.
#[derive(Debug, Clone, Serialize)]
pub struct TunnelSnapshot {
    pub bound_port: u16,
    pub active: u64,
    pub total: u64,
    pub bytes_up: u64,
    pub bytes_down: u64,
    /// La connexion SSH porteuse est-elle encore debout ?
    pub alive: bool,
    pub last_error: Option<String>,
}

/// Un tunnel ouvert. Se ferme via [`Tunnel::close`] ou à la destruction.
pub struct Tunnel {
    def: TunnelDef,
    bound_port: u16,
    counters: Arc<ForwardCounters>,
    last_error: DerniereErreur,
    session: Arc<AvashSession>,
    /// Boucle d'acceptation (`-L`, `-D`). Aucune en `-R` : c'est le serveur
    /// qui nous ouvre les canaux.
    acceptor: Option<tokio::task::JoinHandle<()>>,
}

impl Tunnel {
    /// Ouvre le tunnel sur une session fraîchement authentifiée.
    pub async fn open(session: AvashSession, def: TunnelDef) -> Result<Self> {
        def.validate()?;
        let session = Arc::new(session);
        let counters = Arc::new(ForwardCounters::default());
        let last_error = Arc::new(std::sync::Mutex::new(None));

        let (bound_port, acceptor) = match def.kind {
            TunnelKind::Remote => {
                let port = session
                    .remote_forward(
                        "localhost",
                        def.bind_port,
                        &def.target_host,
                        def.target_port,
                        counters.clone(),
                    )
                    .await?;
                (port, None)
            }
            TunnelKind::Local | TunnelKind::Dynamic => {
                // Loopback seulement : exposer le tunnel à tout le réseau
                // local serait une surprise dangereuse pour l'utilisateur.
                let listener = TcpListener::bind(("127.0.0.1", def.bind_port))
                    .await
                    .with_context(|| {
                        format!("Impossible d'écouter sur le port local {}", def.bind_port)
                    })?;
                let port = listener.local_addr()?.port();
                let task = tokio::spawn(accept_loop(
                    listener,
                    session.clone(),
                    def.clone(),
                    counters.clone(),
                    last_error.clone(),
                ));
                (port, Some(task))
            }
        };

        Ok(Self {
            def,
            bound_port,
            counters,
            last_error,
            session,
            acceptor,
        })
    }

    #[must_use]
    pub fn def(&self) -> &TunnelDef {
        &self.def
    }

    /// Port réellement écouté. Égal à celui de la définition, qui ne peut pas
    /// valoir 0 (voir [`TunnelDef::validate`]).
    #[must_use]
    pub fn bound_port(&self) -> u16 {
        self.bound_port
    }

    #[must_use]
    pub fn snapshot(&self) -> TunnelSnapshot {
        let alive =
            !self.session.is_closed() && self.acceptor.as_ref().is_none_or(|t| !t.is_finished());
        TunnelSnapshot {
            bound_port: self.bound_port,
            active: self.counters.active.load(Ordering::Relaxed),
            total: self.counters.total.load(Ordering::Relaxed),
            bytes_up: self.counters.bytes_up.load(Ordering::Relaxed),
            bytes_down: self.counters.bytes_down.load(Ordering::Relaxed),
            alive,
            last_error: self.last_error.verrou().as_ref().map(|(_, m)| m.clone()),
        }
    }

    /// Ferme le tunnel et sa connexion SSH.
    ///
    /// La tâche d'écoute est interrompue PUIS attendue : `abort()` ne fait que
    /// demander l'arrêt, la socket d'écoute n'est lâchée qu'au prochain passage
    /// de l'ordonnanceur. Sans l'attente, le port local serait encore pris
    /// (`EADDRINUSE`) juste après `tunnel_stop`, et une relance immédiate
    /// échouerait à l'écoute.
    pub async fn close(mut self) {
        if let Some(task) = self.acceptor.take() {
            task.abort();
            let _ = task.await;
        }
        if self.def.kind == TunnelKind::Remote {
            // Politesse avant de raccrocher : un serveur muet ne la retient pas.
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                self.session
                    .cancel_remote_forward("localhost", self.bound_port),
            )
            .await;
        }
        let _ = self.session.disconnect().await;
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        if let Some(task) = self.acceptor.take() {
            task.abort();
        }
    }
}

/// Délai laissé à un client SOCKS pour négocier sa connexion.
///
/// Un outil local qui ouvre le port sans rien dire (détection automatique de
/// mandataire, scanner) tiendrait sinon sa tâche, sa socket et la session SSH
/// du tunnel pour toujours, même tunnel arrêté. Dix secondes, comme la
/// poignée de main du processus RDP : aucun client SOCKS n'en demande autant.
pub const DELAI_NEGOCIATION_SOCKS: std::time::Duration = std::time::Duration::from_secs(10);

/// Accepte les connexions locales et les relaie dans un canal SSH chacune.
///
/// Les relais vivent dans un `JoinSet` que cette boucle détient : quand le
/// tunnel s'arrête (`close`, ou sa destruction), la tâche d'écoute est
/// interrompue, le `JoinSet` tombe avec elle et interrompt tous ses relais,
/// qui lâchent leur socket et leur part de la session.
///
/// Au plus [`RELAIS_MAX`] connexions sont relayées à la fois : au-delà, les
/// suivantes attendent dans la file du système qu'une place se libère, au
/// lieu d'épuiser les descripteurs du processus.
async fn accept_loop(
    listener: TcpListener,
    session: Arc<AvashSession>,
    def: TunnelDef,
    counters: Arc<ForwardCounters>,
    last_error: DerniereErreur,
) {
    let places = Arc::new(tokio::sync::Semaphore::new(RELAIS_MAX));
    let mut relais = tokio::task::JoinSet::new();
    loop {
        let accepte = tokio::select! {
            a = async {
                let place = places.clone().acquire_owned().await;
                (place, accepter_avec_reprise(|| listener.accept(), &last_error).await)
            } => a,
            // Les relais finis sont ramassés au fil de l'eau : un tunnel
            // ouvert des jours n'accumule pas leurs issues.
            Some(_) = relais.join_next(), if !relais.is_empty() => continue,
        };
        let (Ok(place), (stream, peer)) = accepte else {
            break; // sémaphore fermé : jamais, il n'est fermé nulle part
        };
        let session = session.clone();
        let def = def.clone();
        let counters = counters.clone();
        let last_error = last_error.clone();
        relais.spawn(async move {
            let _place = place;
            let issue = relay_one(stream, peer, &session, &def, &counters).await;
            noter_issue(&mut last_error.verrou(), issue, std::time::Instant::now());
        });
    }
}

/// Nombre de connexions relayées à la fois par un tunnel d'écoute.
const RELAIS_MAX: usize = 256;

/// Attend une connexion de `accepter`, en reprenant après une erreur.
///
/// Les erreurs d'`accept` d'une socket d'écoute sont passagères (`EMFILE`,
/// `ENFILE`, `ECONNABORTED`, `ENOBUFS`) : sortir de la boucle tuerait le
/// tunnel et tous ses relais pour une connexion ratée. L'erreur est notée,
/// puis l'écoute reprend après une pause qui croît jusqu'à une seconde.
async fn accepter_avec_reprise<F, Fut, T>(mut accepter: F, last_error: &DerniereErreur) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = std::io::Result<T>>,
{
    let mut pause = std::time::Duration::from_millis(50);
    loop {
        match accepter().await {
            Ok(x) => return x,
            Err(e) => {
                *last_error.verrou() = Some((
                    std::time::Instant::now(),
                    format!("Connexion locale refusée : {e}"),
                ));
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(std::time::Duration::from_secs(1));
            }
        }
    }
}

/// La dernière erreur d'un tunnel, avec l'instant où elle est survenue.
type DerniereErreur = Arc<std::sync::Mutex<Option<(std::time::Instant, String)>>>;

/// Le moins longtemps qu'une erreur reste affichée avant qu'une connexion
/// réussie ne l'efface.
const ERREUR_VISIBLE_AU_MOINS: std::time::Duration = std::time::Duration::from_secs(60);

/// Retient l'issue d'une connexion relayée dans la dernière erreur du tunnel.
///
/// Une connexion relayée jusqu'au bout efface l'erreur, pour qu'une panne
/// passagère ne reste pas affichée sur un tunnel qui marche, mais pas avant
/// [`ERREUR_VISIBLE_AU_MOINS`] : l'effacer aussitôt cacherait la coupure d'un
/// client muet derrière la réussite d'une connexion voisine (voir
/// `un_client_local_muet_ne_gele_pas_les_autres_connexions_du_tunnel`).
fn noter_issue(
    derniere: &mut Option<(std::time::Instant, String)>,
    issue: Result<()>,
    maintenant: std::time::Instant,
) {
    match issue {
        Err(e) => *derniere = Some((maintenant, e.to_string())),
        Ok(()) => {
            if derniere.as_ref().is_some_and(|(quand, _)| {
                maintenant.saturating_duration_since(*quand) >= ERREUR_VISIBLE_AU_MOINS
            }) {
                *derniere = None;
            }
        }
    }
}

/// Relaie une connexion locale : négociation SOCKS si besoin, puis canal SSH.
async fn relay_one(
    mut stream: tokio::net::TcpStream,
    peer: std::net::SocketAddr,
    session: &AvashSession,
    def: &TunnelDef,
    counters: &ForwardCounters,
) -> Result<()> {
    let (host, port) = match def.kind {
        TunnelKind::Local => (def.target_host.clone(), def.target_port),
        TunnelKind::Dynamic => socks5_borne(&mut stream, DELAI_NEGOCIATION_SOCKS).await?,
        TunnelKind::Remote => unreachable!("un tunnel distant n'a pas de boucle d'acceptation"),
    };
    let channel = match session.open_direct_tcpip(&host, port, peer).await {
        Ok(c) => c,
        Err(e) => {
            if def.kind == TunnelKind::Dynamic {
                // 0x05 : connexion refusée. Le client SOCKS affiche une
                // erreur claire au lieu d'attendre.
                let _ = stream.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await;
            }
            return Err(e);
        }
    };
    if def.kind == TunnelKind::Dynamic {
        // Succès, adresse liée sans importance pour un client CONNECT.
        stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    }
    let (lecture, ecriture) = channel.split();
    let fin = counters
        .relay(
            &mut stream,
            &mut LecteurDeCanal(lecture),
            &mut ecriture.make_writer(),
            true,
        )
        .await;
    let _ = ecriture.close().await;
    if fin == FinRelais::ClientMuet {
        bail!("{MESSAGE_CLIENT_MUET}");
    }
    Ok(())
}

/// [`socks5_handshake`] sous `delai` (`DELAI_NEGOCIATION_SOCKS` en service) ;
/// un client muet au-delà est une erreur, et sa connexion se ferme.
pub async fn socks5_borne<S>(s: &mut S, delai: std::time::Duration) -> Result<(String, u16)>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    tokio::time::timeout(delai, socks5_handshake(s))
        .await
        .map_err(|_| {
            anyhow!(
                "Client SOCKS muet : aucune négociation en {} ms, connexion fermée",
                delai.as_millis()
            )
        })?
}

/// Négocie une requête SOCKS5 `CONNECT` (RFC 1928) sans authentification.
///
/// Rend la destination demandée ; la réponse finale (succès ou refus) est
/// envoyée par l'appelant une fois le canal SSH tenté.
pub async fn socks5_handshake<S>(s: &mut S) -> Result<(String, u16)>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    // Salutation : version, méthodes proposées.
    let mut head = [0u8; 2];
    s.read_exact(&mut head).await?;
    if head[0] != 5 {
        bail!(
            "Client SOCKS version {} : seul SOCKS5 est pris en charge",
            head[0]
        );
    }
    let mut methods = vec![0u8; usize::from(head[1])];
    s.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        s.write_all(&[5, 0xFF]).await?;
        bail!("Le client SOCKS exige une authentification");
    }
    s.write_all(&[5, 0]).await?;

    // Requête : version, commande, réservé, type d'adresse.
    let mut req = [0u8; 4];
    s.read_exact(&mut req).await?;
    if req[1] != 1 {
        s.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        bail!(
            "Commande SOCKS {} non prise en charge (seul CONNECT l'est)",
            req[1]
        );
    }
    let host = match req[3] {
        1 => {
            let mut a = [0u8; 4];
            s.read_exact(&mut a).await?;
            std::net::Ipv4Addr::from(a).to_string()
        }
        3 => {
            let mut len = [0u8; 1];
            s.read_exact(&mut len).await?;
            let mut name = vec![0u8; usize::from(len[0])];
            s.read_exact(&mut name).await?;
            String::from_utf8(name).map_err(|_| anyhow!("Nom d'hôte SOCKS illisible"))?
        }
        4 => {
            let mut a = [0u8; 16];
            s.read_exact(&mut a).await?;
            std::net::Ipv6Addr::from(a).to_string()
        }
        other => {
            s.write_all(&[5, 8, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            bail!("Type d'adresse SOCKS {other} inconnu");
        }
    };
    let mut p = [0u8; 2];
    s.read_exact(&mut p).await?;
    Ok((host, u16::from_be_bytes(p)))
}

// ---------- Persistance des définitions ----------

/// `~/.config/avash/tunnels.yaml`
#[must_use]
pub fn defs_path() -> PathBuf {
    crate::repertoire_configuration()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("avash")
        .join("tunnels.yaml")
}

pub fn load_defs() -> Result<Vec<TunnelDef>> {
    load_defs_from(&defs_path())
}

pub fn save_defs(defs: &[TunnelDef]) -> Result<()> {
    save_defs_to(&defs_path(), defs)
}

/// Un fichier absent n'est pas une erreur : c'est l'état initial.
pub fn load_defs_from(path: &Path) -> Result<Vec<TunnelDef>> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("Lecture de {}", path.display())),
    };
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_saphyr::from_str(&text).with_context(|| format!("{} est illisible", path.display()))
}

/// Écriture atomique : un plantage en pleine écriture ne laisse pas un
/// fichier tronqué qui perdrait tous les tunnels.
pub fn save_defs_to(path: &Path, defs: &[TunnelDef]) -> Result<()> {
    crate::ecrire_atomiquement(path, serde_saphyr::to_string(&defs)?.as_bytes())
}

/// Ajoute ou remplace (même `id`) une définition.
pub fn upsert_def_in(path: &Path, def: TunnelDef) -> Result<Vec<TunnelDef>> {
    def.validate()?;
    let _une_seule = crate::annulation::OPERATION.verrou();
    let mut defs = load_defs_from(path)?;
    match defs.iter_mut().find(|d| d.id == def.id) {
        Some(slot) => *slot = def,
        None => defs.push(def),
    }
    save_defs_to(path, &defs)?;
    Ok(defs)
}

pub fn remove_def_in(path: &Path, id: &str) -> Result<Vec<TunnelDef>> {
    let _une_seule = crate::annulation::OPERATION.verrou();
    let mut defs = load_defs_from(path)?;
    defs.retain(|d| d.id != id);
    save_defs_to(path, &defs)?;
    Ok(defs)
}

/// Les tunnels d'un hôte renommé suivent son nom. Le fichier n'est pas touché si
/// aucun n'en dépend. L'appelant tient le verrou d'`annulation`.
pub(crate) fn renommer_hote_in(path: &Path, ancien: &str, nouveau: &str) -> Result<()> {
    let mut defs = load_defs_from(path)?;
    let mut change = false;
    for d in defs.iter_mut().filter(|d| d.alias == ancien) {
        nouveau.clone_into(&mut d.alias);
        change = true;
    }
    if change {
        save_defs_to(path, &defs)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(kind: TunnelKind) -> TunnelDef {
        TunnelDef::new("prod", kind, 8080, "db.interne", 5432, "")
    }

    fn temp_file() -> PathBuf {
        std::env::temp_dir().join(format!(
            "avash-tunnels-{}-{:?}.yaml",
            std::process::id(),
            std::thread::current().id()
        ))
    }

    #[test]
    fn deux_definitions_ont_des_identifiants_distincts() {
        assert_ne!(def(TunnelKind::Local).id, def(TunnelKind::Local).id);
    }

    #[test]
    fn validation_refuse_une_destination_vide_sauf_en_socks() {
        let mut d = def(TunnelKind::Local);
        d.target_host = "  ".into();
        assert!(d.validate().is_err());
        let mut d = def(TunnelKind::Dynamic);
        d.target_host = String::new();
        d.target_port = 0;
        assert!(d.validate().is_ok(), "SOCKS n'a pas de destination fixe");
    }

    /// Un port 0 est refusé dans les trois sens, `-D` compris : OpenSSH le
    /// refuse aussi (`ssh -G -D 0 h` : « Bad dynamic forwarding specification
    /// '0' »), et un mandataire dont le port change à chaque démarrage
    /// obligerait à reconfigurer le navigateur.
    #[test]
    fn validation_refuse_un_port_d_ecoute_a_zero() {
        for kind in [TunnelKind::Local, TunnelKind::Remote, TunnelKind::Dynamic] {
            let mut d = def(kind);
            d.bind_port = 0;
            assert!(d.validate().is_err(), "{kind:?}");
        }
    }

    /// Une connexion réussie efface la dernière erreur, mais seulement une
    /// fois celle-ci restée visible une minute ; une nouvelle erreur la
    /// remplace aussitôt.
    #[test]
    fn une_connexion_reussie_efface_l_erreur_apres_l_avoir_laissee_voir() {
        use super::{noter_issue, ERREUR_VISIBLE_AU_MOINS};
        let t0 = std::time::Instant::now();
        let mut derniere = None;
        noter_issue(&mut derniere, Err(anyhow::anyhow!("refusée")), t0);
        let message = |d: &Option<(std::time::Instant, String)>| d.as_ref().map(|(_, m)| m.clone());
        noter_issue(
            &mut derniere,
            Ok(()),
            t0 + std::time::Duration::from_secs(1),
        );
        assert_eq!(
            message(&derniere).as_deref(),
            Some("refusée"),
            "encore fraîche"
        );
        noter_issue(&mut derniere, Ok(()), t0 + ERREUR_VISIBLE_AU_MOINS);
        assert_eq!(message(&derniere), None, "le tunnel marche : effacée");
        noter_issue(
            &mut derniere,
            Err(anyhow::anyhow!("client muet")),
            t0 + ERREUR_VISIBLE_AU_MOINS * 2,
        );
        assert_eq!(message(&derniere).as_deref(), Some("client muet"));
    }

    #[test]
    fn description_suit_le_sens_du_trafic() {
        assert_eq!(
            def(TunnelKind::Local).describe(),
            "localhost:8080 → prod → db.interne:5432"
        );
        assert_eq!(
            def(TunnelKind::Remote).describe(),
            "prod:8080 → localhost → db.interne:5432"
        );
        assert_eq!(
            def(TunnelKind::Dynamic).describe(),
            "SOCKS5 localhost:8080 → prod"
        );
    }

    #[test]
    fn fichier_absent_donne_une_liste_vide() {
        let p = temp_file();
        let _ = std::fs::remove_file(&p);
        assert_eq!(load_defs_from(&p).unwrap(), [] as [TunnelDef; 0]);
    }

    #[test]
    fn upsert_puis_remove_font_l_aller_retour_yaml() {
        let p = temp_file();
        let _ = std::fs::remove_file(&p);
        let a = def(TunnelKind::Local);
        let mut b = def(TunnelKind::Dynamic);
        b.name = "proxy bureau".into();
        upsert_def_in(&p, a.clone()).unwrap();
        let defs = upsert_def_in(&p, b.clone()).unwrap();
        assert_eq!(defs, vec![a.clone(), b.clone()]);

        // Remplacement par id : pas de doublon.
        let mut a2 = a.clone();
        a2.bind_port = 9090;
        let defs = upsert_def_in(&p, a2.clone()).unwrap();
        assert_eq!(defs, vec![a2.clone(), b.clone()]);
        assert_eq!(load_defs_from(&p).unwrap(), defs, "relecture identique");

        let defs = remove_def_in(&p, &a2.id).unwrap();
        assert_eq!(defs, vec![b]);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn upsert_refuse_une_definition_invalide_sans_toucher_au_fichier() {
        let p = temp_file();
        let _ = std::fs::remove_file(&p);
        let mut d = def(TunnelKind::Local);
        d.target_port = 0;
        assert!(upsert_def_in(&p, d).is_err());
        assert!(!p.exists(), "rien ne doit etre ecrit");
    }

    #[test]
    fn yaml_ancien_sans_champs_optionnels_reste_lisible() {
        // Compatibilité : un fichier écrit par une version sans `name` ni
        // destination (SOCKS) doit encore se charger.
        let p = temp_file();
        std::fs::write(
            &p,
            "- id: t-1\n  alias: prod\n  kind: dynamic\n  bind_port: 1080\n",
        )
        .unwrap();
        let defs = load_defs_from(&p).unwrap();
        assert_eq!(defs[0].kind, TunnelKind::Dynamic);
        assert_eq!(defs[0].target_host, "");
        let _ = std::fs::remove_file(&p);
    }

    #[tokio::test]
    async fn socks5_connect_par_nom_de_domaine() {
        let (mut client, mut server) = tokio::io::duplex(256);
        let task = tokio::spawn(async move { socks5_handshake(&mut server).await });
        client.write_all(&[5, 1, 0]).await.unwrap();
        let mut rep = [0u8; 2];
        client.read_exact(&mut rep).await.unwrap();
        assert_eq!(rep, [5, 0]);
        let mut req = vec![5, 1, 0, 3, 11];
        req.extend_from_slice(b"example.org");
        req.extend_from_slice(&443u16.to_be_bytes());
        client.write_all(&req).await.unwrap();
        let (host, port) = task.await.unwrap().unwrap();
        assert_eq!((host.as_str(), port), ("example.org", 443));
    }

    #[tokio::test]
    async fn socks5_connect_par_ipv4() {
        let (mut client, mut server) = tokio::io::duplex(256);
        let task = tokio::spawn(async move { socks5_handshake(&mut server).await });
        client.write_all(&[5, 1, 0]).await.unwrap();
        let mut rep = [0u8; 2];
        client.read_exact(&mut rep).await.unwrap();
        client
            .write_all(&[5, 1, 0, 1, 10, 0, 0, 7, 0x1F, 0x90])
            .await
            .unwrap();
        let (host, port) = task.await.unwrap().unwrap();
        assert_eq!((host.as_str(), port), ("10.0.0.7", 8080));
    }

    #[tokio::test]
    async fn socks5_refuse_un_client_exigeant_une_authentification() {
        let (mut client, mut server) = tokio::io::duplex(256);
        let task = tokio::spawn(async move { socks5_handshake(&mut server).await });
        // Seule méthode proposée : 0x02 (user/pass).
        client.write_all(&[5, 1, 2]).await.unwrap();
        let mut rep = [0u8; 2];
        client.read_exact(&mut rep).await.unwrap();
        assert_eq!(rep, [5, 0xFF], "aucune methode acceptable");
        assert!(task.await.unwrap().is_err());
    }

    /// Un client SOCKS muet est coupé après le délai de négociation. Éprouvé
    /// à 50 ms (le service en laisse dix secondes) ; un client qui parle à
    /// temps passe.
    #[tokio::test]
    async fn une_connexion_socks_muette_est_coupee_apres_le_delai() {
        let delai = std::time::Duration::from_millis(50);
        let (_client, mut server) = tokio::io::duplex(256);
        let depart = std::time::Instant::now();
        let e = socks5_borne(&mut server, delai)
            .await
            .expect_err("la négociation muette doit expirer");
        assert!(e.to_string().contains("SOCKS muet"), "{e:#}");
        assert!(depart.elapsed() >= delai);
        assert_eq!(DELAI_NEGOCIATION_SOCKS, std::time::Duration::from_secs(10));

        let (mut client, mut server) = tokio::io::duplex(256);
        let negociation = tokio::spawn(async move {
            socks5_borne(&mut server, std::time::Duration::from_secs(5)).await
        });
        client.write_all(&[5, 1, 0]).await.unwrap();
        let mut rep = [0u8; 2];
        client.read_exact(&mut rep).await.unwrap();
        client
            .write_all(&[5, 1, 0, 1, 10, 0, 0, 7, 0x1F, 0x90])
            .await
            .unwrap();
        let (host, port) = negociation.await.unwrap().unwrap();
        assert_eq!((host.as_str(), port), ("10.0.0.7", 8080));
    }

    #[tokio::test]
    async fn socks4_est_refuse() {
        let (mut client, mut server) = tokio::io::duplex(256);
        let task = tokio::spawn(async move { socks5_handshake(&mut server).await });
        client
            .write_all(&[4, 1, 0, 80, 1, 2, 3, 4, 0])
            .await
            .unwrap();
        assert!(task.await.unwrap().is_err());
    }

    /// Une erreur passagère d'`accept` (descripteurs épuisés) ne tue pas le
    /// tunnel : elle est notée, et l'écoute reprend jusqu'à la connexion
    /// suivante.
    #[tokio::test]
    async fn une_erreur_passagere_d_accept_ne_tue_pas_l_ecoute() {
        let erreur: DerniereErreur = Arc::new(std::sync::Mutex::new(None));
        let mut essais = 0;
        let accepte = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            accepter_avec_reprise(
                || {
                    essais += 1;
                    let n = essais;
                    async move {
                        if n <= 3 {
                            Err(std::io::Error::from_raw_os_error(24)) // EMFILE
                        } else {
                            Ok(n)
                        }
                    }
                },
                &erreur,
            ),
        )
        .await
        .expect("l'écoute doit reprendre après l'erreur");
        assert_eq!(accepte, 4);
        let note = erreur.verrou().clone().map_or_default(|(_, m)| m);
        assert!(note.contains("Connexion locale refusée"), "{note}");
    }
}
