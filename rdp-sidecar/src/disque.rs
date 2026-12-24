//! Redirection de lecteur (canal statique `rdpdr`, MS-RDPEFS) : un dossier du
//! poste, vu du bureau distant comme un lecteur nommé « Avash ».
//!
//! Le serveur pilote tout : il envoie des requêtes d'entrée-sortie (IRP :
//! ouvrir, lire, écrire, énumérer, renommer, supprimer…), le canal les décode
//! (`ironrdp-rdpdr`) et les remet à [`DisqueBackend`], qui ne fait que les
//! passer à un fil dédié. L'accès disque bloque, et la boucle de session ne le
//! doit pas : une lecture de quatre mégaoctets dans la branche qui lit les
//! trames figerait l'affichage. Le fil répond quand il a fini ; le protocole
//! apparie requête et réponse par `completion_id`, pas par ordre, et une
//! réponse différée est permise (FreeRDP travaille ainsi). Comme le canal
//! n'annonce pas `ENABLE_ASYNCIO`, le serveur ne lance jamais deux
//! opérations sur le même fichier en même temps : un seul fil suffit.
//!
//! **Sécurité : c'est le serveur qui choisit les chemins.** Chacun est validé
//! (ni `..`, ni préfixe de disque, ni flux ADS) puis employé RELATIVEMENT au
//! descripteur de la racine partagée, ouvert une fois pour toutes
//! (`cap_std::fs::Dir`) : chaque accès, à l'ouverture comme à chaque usage
//! ultérieur d'une poignée, est résolu sous ce descripteur, et un lien
//! symbolique qui en sortirait est refusé par le système (`openat2` avec
//! `RESOLVE_BENEATH` sous Linux, résolution pas à pas ailleurs). Un lien en
//! dernier composant n'est pas suivi. Un dossier renommé ou supprimé par le
//! serveur met à jour ou périme les poignées ouvertes en dessous : une poignée
//! ne désigne jamais autre chose que ce qu'elle a ouvert, et rien hors du
//! dossier qu'on a donné.

use cap_std::fs::{Dir, Metadata};
use ironrdp::pdu::PduResult;
use ironrdp::rdpdr::backend::RdpdrBackend;
use ironrdp::rdpdr::pdu::efs::{
    Boolean, Characteristics, ClientDriveQueryDirectoryResponse,
    ClientDriveQueryInformationResponse, ClientDriveQueryVolumeInformationResponse,
    ClientDriveSetInformationResponse, CreateDisposition, CreateOptions, DesiredAccess,
    DeviceCloseRequest, DeviceCloseResponse, DeviceControlRequest, DeviceControlResponse,
    DeviceCreateRequest, DeviceCreateResponse, DeviceIoResponse, DeviceReadRequest,
    DeviceReadResponse, DeviceWriteRequest, DeviceWriteResponse, FileAttributeTagInformation,
    FileAttributes, FileBasicInformation, FileBothDirectoryInformation, FileDirectoryInformation,
    FileFsAttributeInformation, FileFsDeviceInformation, FileFsFullSizeInformation,
    FileFsSizeInformation, FileFsVolumeInformation, FileFullDirectoryInformation,
    FileInformationClass, FileInformationClassLevel, FileNamesInformation, FileStandardInformation,
    FileSystemAttributes, FileSystemInformationClass, FileSystemInformationClassLevel, Information,
    NtStatus, ServerDeviceAnnounceResponse, ServerDriveIoRequest, ServerDriveLockControlRequest,
    ServerDriveNotifyChangeDirectoryRequest, ServerDriveQueryDirectoryRequest,
    ServerDriveQueryInformationRequest, ServerDriveQueryVolumeInformationRequest,
    ServerDriveSetInformationRequest,
};
use ironrdp::rdpdr::pdu::esc::{ScardCall, ScardIoCtlCode};
use ironrdp::rdpdr::pdu::RdpdrPdu;
use ironrdp::svc::SvcMessage;
use std::collections::HashMap;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Component, Path, PathBuf};

/// Identifiant du lecteur annoncé au serveur, et son nom sur le bureau distant.
pub(crate) const LECTEUR_ID: u32 = 1;
pub(crate) const LECTEUR_NOM: &str = "Avash";

/// Étiquette du volume, telle que l'explorateur la montre.
const ETIQUETTE_VOLUME: &str = "AVASH";

/// Une lecture plus grosse que ça est découpée : le serveur redemande la
/// suite. Borné, comme tout ce qui vient du serveur.
const LECTURE_MAX: u32 = 4 << 20;

/// Statuts NT que le paquet ne nomme pas (MS-ERREF).
const STATUS_OBJECT_NAME_INVALID: u32 = 0xC000_0033;
const STATUS_OBJECT_PATH_NOT_FOUND: u32 = 0xC000_003A;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_FILE_IS_A_DIRECTORY: u32 = 0xC000_00BA;
const STATUS_TOO_MANY_OPENED_FILES: u32 = 0xC000_011F;
const STATUS_DISK_FULL: u32 = 0xC000_007F;
const STATUS_FILE_DELETED: u32 = 0xC000_0123;

/// Fichiers et dossiers que le serveur peut garder ouverts à la fois.
///
/// Sans borne, un `IRP_MJ_CREATE` en boucle sans fermeture épuiserait les
/// descripteurs de tout le processus. L'Explorateur de Windows en tient
/// quelques dizaines au plus fort d'une copie ; 512 laisse toute la marge.
const OUVERTS_MAX: usize = 512;

/// Longueur maximale d'un motif d'énumération, en caractères : la limite
/// historique d'un chemin Windows (`MAX_PATH`). Sans elle, seuls les 16 Mio
/// du réassemblage le borneraient.
const MOTIF_MAX: usize = 260;

/// Réponses en attente entre le fil du lecteur et la boucle de session.
///
/// Une lecture de 4 Mio se demande en une cinquantaine d'octets : un serveur
/// qui en enchaîne des milliers sans lire son socket mènerait à l'OOM. Bornée,
/// la file arrête le fil : au plus `REPONSES_EN_VOL` × 4 Mio en vol.
const REPONSES_EN_VOL: usize = 8;

/// Requêtes du serveur en attente du fil du lecteur, au plus, et octets
/// d'écriture qu'elles portent.
///
/// La boucle de session décode les requêtes au débit du lien et les confie au
/// fil, qui avance au débit du disque. Sans canal annonçant `ENABLE_ASYNCIO`,
/// un serveur honnête n'en tient que quelques-unes en vol (une par fichier) ;
/// un serveur hostile qui enchaîne des écritures de plusieurs Mio vers un
/// disque lent ferait enfler la file jusqu'à l'OOM. Au-delà, la session est
/// fermée avec un message qui le dit.
const REQUETES_EN_ATTENTE_MAX: usize = 256;
const OCTETS_EN_ATTENTE_MAX: usize = 64 << 20;

/// Délai laissé au système pour résoudre le dossier partagé (voir
/// [`racine_resolue`]).
const DELAI_DOSSIER_PARTAGE: std::time::Duration = std::time::Duration::from_secs(5);

/// La file des réponses du lecteur vers la boucle, bornée (voir
/// [`REPONSES_EN_VOL`]).
pub(crate) type EnvoiReponses = tokio::sync::mpsc::Sender<RdpdrPdu>;
pub(crate) type ReceptionReponses = tokio::sync::mpsc::Receiver<RdpdrPdu>;

pub(crate) fn canal_des_reponses() -> (EnvoiReponses, ReceptionReponses) {
    tokio::sync::mpsc::channel(REPONSES_EN_VOL)
}

/// Résout le dossier partagé par `resoudre`, en au plus `delai`.
///
/// Sur un montage réseau qui ne répond plus (NFS dur, SMB en veille),
/// `canonicalize` bloque sans fin avant même l'annonce à l'interface. La
/// résolution tourne donc dans son propre fil, qui peut rester bloqué dans le
/// noyau, mais ne retient plus la session.
pub(crate) fn racine_resolue<T: Send + 'static>(
    racine: &Path,
    delai: std::time::Duration,
    resoudre: fn(&Path) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let chemin = racine.to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("racine-rdpdr".to_owned())
        .spawn(move || {
            let _ = tx.send(resoudre(&chemin));
        })
        .map_err(|e| anyhow::anyhow!("fil de résolution du dossier partagé : {e}"))?;
    rx.recv_timeout(delai).unwrap_or_else(|_| {
        Err(anyhow::anyhow!(
            "dossier partagé {} injoignable : aucune réponse du système en {delai:?} \
             (montage réseau qui ne répond plus ?)",
            racine.display()
        ))
    })
}

/// Résolution réelle : liens compris, et ce doit être un dossier. Rend aussi
/// le descripteur de la racine, sous lequel tout accès sera fait.
fn resoudre_racine(racine: &Path) -> anyhow::Result<(PathBuf, Dir)> {
    let r = std::fs::canonicalize(racine)
        .map_err(|e| anyhow::anyhow!("dossier partagé {} : {e}", racine.display()))?;
    anyhow::ensure!(
        r.is_dir(),
        "dossier partagé {} : ce n'est pas un dossier",
        r.display()
    );
    let dossier = Dir::open_ambient_dir(&r, cap_std::ambient_authority())
        .map_err(|e| anyhow::anyhow!("dossier partagé {} : {e}", r.display()))?;
    Ok((r, dossier))
}

/// `FILE_CREATED` : le paquet ne connaît que `FILE_SUPERSEDED`, `FILE_OPENED`
/// et `FILE_OVERWRITTEN`, mais un serveur Windows attend cette valeur quand la
/// création a eu lieu (c'est ce que FreeRDP répond, drive_main.c).
const FILE_CREATED: u8 = 0x02;

/// `FILE_DEVICE_DISK` (MS-FSCC 2.5.10).
const FILE_DEVICE_DISK: u32 = 0x0000_0007;

/// Le gestionnaire que le canal appelle : il ne fait que transmettre au fil
/// du lecteur, et ne répond jamais dans l'appel.
#[derive(Debug)]
pub(crate) struct DisqueBackend {
    tx: std::sync::mpsc::Sender<ServerDriveIoRequest>,
    attente: std::sync::Arc<EnAttente>,
}

/// Ce que le fil du lecteur n'a pas encore traité (voir
/// [`REQUETES_EN_ATTENTE_MAX`]).
#[derive(Debug, Default)]
struct EnAttente {
    requetes: std::sync::atomic::AtomicUsize,
    octets: std::sync::atomic::AtomicUsize,
}

/// Octets qu'une requête fait tenir en mémoire jusqu'à son traitement.
fn octets_portes(req: &ServerDriveIoRequest) -> usize {
    match req {
        ServerDriveIoRequest::DeviceWriteRequest(w) => w.write_data.len(),
        _ => 0,
    }
}

ironrdp::core::impl_as_any!(DisqueBackend);

impl RdpdrBackend for DisqueBackend {
    fn handle_server_device_announce_response(
        &mut self,
        pdu: ServerDeviceAnnounceResponse,
    ) -> PduResult<()> {
        if pdu.result_code == NtStatus::SUCCESS {
            eprintln!("lecteur : « {LECTEUR_NOM} » accepté par le serveur");
        } else {
            eprintln!("lecteur : refusé par le serveur ({:?})", pdu.result_code);
        }
        Ok(())
    }

    fn handle_scard_call(
        &mut self,
        _req: DeviceControlRequest<ScardIoCtlCode>,
        _call: ScardCall,
    ) -> PduResult<()> {
        // Aucune carte à puce annoncée : le serveur n'a pas à en parler.
        Ok(())
    }

    fn handle_drive_io_request(&mut self, req: ServerDriveIoRequest) -> PduResult<Vec<SvcMessage>> {
        use std::sync::atomic::Ordering;
        let octets = octets_portes(&req);
        let requetes = self.attente.requetes.load(Ordering::Acquire);
        let en_vol = self.attente.octets.load(Ordering::Acquire);
        if requetes >= REQUETES_EN_ATTENTE_MAX
            || en_vol.saturating_add(octets) > OCTETS_EN_ATTENTE_MAX
        {
            eprintln!(
                "lecteur : {requetes} requêtes et {en_vol} octets d'écriture en attente du disque, \
                 session fermée"
            );
            return Err(ironrdp::pdu::pdu_other_err!(
                "lecteur partagé",
                "le serveur envoie au lecteur partagé plus de requêtes que le poste ne peut en tenir"
            ));
        }
        self.attente.requetes.fetch_add(1, Ordering::AcqRel);
        self.attente.octets.fetch_add(octets, Ordering::AcqRel);
        // Le fil a pu s'arrêter (racine disparue) : la requête reste alors sans
        // réponse, ce que le serveur traite comme un lecteur qui ne répond
        // plus, sans faire tomber la session.
        let _ = self.tx.send(req);
        Ok(Vec::new())
    }
}

/// Démarre le fil du lecteur sur `racine` et rend le gestionnaire à donner au
/// canal. Les réponses partent sur `reponses`, que la boucle de session écrit
/// sur le canal.
pub(crate) fn demarrer(racine: &Path, reponses: EnvoiReponses) -> anyhow::Result<DisqueBackend> {
    let lecteur = Lecteur::nouveau(racine)?;
    let (tx, rx) = std::sync::mpsc::channel::<ServerDriveIoRequest>();
    let attente = std::sync::Arc::new(EnAttente::default());
    let attente_fil = attente.clone();
    std::thread::Builder::new()
        .name("lecteur-rdpdr".to_owned())
        .spawn(move || {
            use std::sync::atomic::Ordering;
            let mut lecteur = lecteur;
            while let Ok(req) = rx.recv() {
                let octets = octets_portes(&req);
                let pdus = lecteur.traiter(req);
                attente_fil.requetes.fetch_sub(1, Ordering::AcqRel);
                attente_fil.octets.fetch_sub(octets, Ordering::AcqRel);
                for pdu in pdus {
                    // Contre-pression de la file bornée (voir REPONSES_EN_VOL).
                    // Fil ordinaire, hors contexte tokio : `blocking_send` est
                    // légitime ici.
                    if reponses.blocking_send(pdu).is_err() {
                        return;
                    }
                }
            }
        })
        .map_err(|e| anyhow::anyhow!("fil du lecteur : {e}"))?;
    Ok(DisqueBackend { tx, attente })
}

/// Un fichier ou un dossier ouvert par le serveur, désigné par son `file_id`.
struct Ouvert {
    /// Chemin RELATIF à la racine partagée (`.` pour la racine elle-même),
    /// toujours employé sous son descripteur. Tenu à jour quand un dossier
    /// parent est renommé par une autre poignée.
    chemin: PathBuf,
    /// L'objet désigné a été supprimé, ou remplacé, par une autre poignée :
    /// son chemin ne désigne plus ce que la poignée a ouvert et n'est plus
    /// employé.
    perime: bool,
    /// Le fichier lui-même ; `None` pour un dossier.
    fichier: Option<std::fs::File>,
    repertoire: bool,
    /// `FileDispositionInformation`, ou `FILE_DELETE_ON_CLOSE` à l'ouverture :
    /// à supprimer quand le serveur fermera.
    supprimer: bool,
    /// Énumération en cours (`IRP_MN_QUERY_DIRECTORY`), servie en flux.
    enumeration: Option<Enumeration>,
}

/// Une énumération de dossier en cours, servie une entrée par requête.
///
/// Une entrée lue, filtrée et servie par requête, comme `FindNextFile` et le
/// lecteur de FreeRDP : un instantané complet d'un dossier de centaines de
/// milliers d'entrées coûterait des centaines de Mio. Pas de tri : MS-RDPEFS
/// n'en promet aucun. La lecture tient un descripteur par poignée, donc au
/// plus `OUVERTS_MAX`.
struct Enumeration {
    /// Le motif de la requête initiale, déjà en minuscules.
    motif: Vec<char>,
    /// `.` et `..` encore à servir, quand le motif les prend.
    speciaux: std::collections::VecDeque<&'static str>,
    /// La lecture du dossier, entrée par entrée.
    lecture: cap_std::fs::ReadDir,
}

impl Enumeration {
    /// L'entrée suivante qui passe le motif, ou `None` à la fin du dossier.
    fn suivante(
        &mut self,
        racine: &Dir,
        dossier: &Path,
    ) -> Result<Option<(String, Metadata)>, NtStatus> {
        if let Some(special) = self.speciaux.pop_front() {
            let meta = racine.metadata(dossier).map_err(statut_io)?;
            return Ok(Some((special.to_owned(), meta)));
        }
        for e in self.lecture.by_ref().filter_map(Result::ok) {
            let nom = e.file_name().to_string_lossy().into_owned();
            // Le motif avant les métadonnées : une entrée écartée ne coûte
            // pas d'appel système de plus.
            if !correspond_en_minuscules(&self.motif, &nom) {
                continue;
            }
            // `metadata` d'une entrée ne suit pas les liens.
            let Ok(meta) = e.metadata() else {
                continue;
            };
            // Seuls fichiers réguliers et dossiers sont exposés, comme dans
            // `preparer_offre` (fichiers.rs) : `ouvrir` refuse le reste.
            if meta.is_file() || meta.is_dir() {
                return Ok(Some((nom, meta)));
            }
        }
        Ok(None)
    }
}

/// L'état du lecteur : la racine et les fichiers ouverts.
pub(crate) struct Lecteur {
    /// Chemin absolu de la racine : ne sert qu'à l'espace libre du volume.
    racine: PathBuf,
    /// Descripteur de la racine : TOUT accès disque passe par lui.
    dossier: Dir,
    ouverts: HashMap<u32, Ouvert>,
    prochain: u32,
}

/// Le chemin relatif qui désigne la racine partagée elle-même.
fn la_racine() -> PathBuf {
    PathBuf::from(".")
}

impl Lecteur {
    /// `racine` doit être un dossier ; elle est résolue et ouverte une fois
    /// pour toutes (liens compris) : chaque chemin sera employé sous elle.
    pub(crate) fn nouveau(racine: &Path) -> anyhow::Result<Self> {
        let (racine, dossier) = racine_resolue(racine, DELAI_DOSSIER_PARTAGE, resoudre_racine)?;
        Ok(Self {
            racine,
            dossier,
            ouverts: HashMap::new(),
            prochain: 1,
        })
    }

    /// Traite une requête du serveur et rend les réponses à lui écrire.
    pub(crate) fn traiter(&mut self, req: ServerDriveIoRequest) -> Vec<RdpdrPdu> {
        match req {
            ServerDriveIoRequest::ServerCreateDriveRequest(r) => vec![self.creer(r)],
            ServerDriveIoRequest::DeviceCloseRequest(r) => vec![self.fermer(r)],
            ServerDriveIoRequest::DeviceReadRequest(r) => vec![self.lire(r)],
            ServerDriveIoRequest::DeviceWriteRequest(r) => vec![self.ecrire(r)],
            ServerDriveIoRequest::ServerDriveQueryInformationRequest(r) => {
                vec![self.informations(r)]
            }
            ServerDriveIoRequest::ServerDriveQueryDirectoryRequest(r) => vec![self.enumerer(r)],
            ServerDriveIoRequest::ServerDriveQueryVolumeInformationRequest(r) => {
                vec![self.volume(r)]
            }
            ServerDriveIoRequest::ServerDriveSetInformationRequest(r) => {
                self.modifier(r).into_iter().collect()
            }
            ServerDriveIoRequest::ServerDriveNotifyChangeDirectoryRequest(r) => {
                vec![Self::surveillance(r)]
            }
            ServerDriveIoRequest::ServerDriveLockControlRequest(r) => vec![Self::verrou(r)],
            ServerDriveIoRequest::DeviceControlRequest(r) => {
                // Aucun contrôle de périphérique n'a de sens pour un dossier :
                // succès sans tampon de sortie, comme FreeRDP.
                vec![DeviceControlResponse::new(r, NtStatus::SUCCESS, None).into()]
            }
        }
    }

    /// `destination` désigne-t-elle `source` sous une autre casse ? Seulement si
    /// aucune entrée du dossier ne porte exactement ce nom : sur un disque
    /// sensible à la casse, ce serait un autre fichier.
    fn meme_a_la_casse_pres(&self, source: &Path, destination: &Path) -> bool {
        let bas = |p: &Path| p.to_string_lossy().to_lowercase();
        if source == destination || bas(source) != bas(destination) {
            return false;
        }
        let parent = destination
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        self.dossier.read_dir(parent).is_ok_and(|entrees| {
            !entrees
                .flatten()
                .any(|e| Some(e.file_name().as_os_str()) == destination.file_name())
        })
    }

    /// Ramène un chemin du serveur (`\dossier\fichier`) à un chemin relatif à
    /// la racine.
    ///
    /// Chaque composant est validé par [`composant_normal`] : ni `.`, ni `..`,
    /// ni deux-points (préfixe de disque ou flux ADS), ni octet nul.
    ///
    /// Le parent doit être un dossier atteint SOUS le descripteur de la racine
    /// (un lien qui en sort est refusé par le système) ; le dernier composant,
    /// lui, n'est pas suivi s'il est un lien : un lien vers `/etc/shadow`
    /// déposé dans le dossier partagé ne donne rien. Ce contrôle n'est pas le
    /// seul rempart : chaque usage ultérieur du chemin repasse par le
    /// descripteur.
    fn resoudre(&self, distant: &str) -> Result<PathBuf, NtStatus> {
        let chemin = chemin_du_serveur(distant)?;
        if chemin == la_racine() {
            return Ok(chemin);
        }
        if let Some(parent) = chemin.parent().filter(|p| !p.as_os_str().is_empty()) {
            match self.dossier.metadata(parent) {
                Ok(m) if m.is_dir() => {}
                Ok(_) => return Err(NtStatus::from(STATUS_OBJECT_PATH_NOT_FOUND)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err(NtStatus::from(STATUS_OBJECT_PATH_NOT_FOUND));
                }
                Err(_) => return Err(NtStatus::ACCESS_DENIED),
            }
        }
        if self
            .dossier
            .symlink_metadata(&chemin)
            .is_ok_and(|m| m.file_type().is_symlink())
        {
            return Err(NtStatus::ACCESS_DENIED);
        }
        Ok(chemin)
    }

    /// Cette poignée désigne-t-elle la racine partagée elle-même ?
    ///
    /// La racine ne doit être ni supprimée ni renommée par le serveur : « rien
    /// d'autre que ce dossier » n'inclut pas le dossier lui-même.
    fn est_la_racine(&self, file_id: u32) -> bool {
        self.ouverts
            .get(&file_id)
            .is_some_and(|o| o.chemin == la_racine())
    }

    fn ouvert(&mut self, file_id: u32) -> Result<&mut Ouvert, NtStatus> {
        self.ouverts
            .get_mut(&file_id)
            .ok_or_else(|| NtStatus::from(STATUS_INVALID_HANDLE))
    }

    /// Le chemin d'une poignée, s'il désigne encore ce qu'elle a ouvert.
    fn chemin_de(o: &Ouvert) -> Result<&Path, NtStatus> {
        if o.perime {
            Err(NtStatus::from(STATUS_FILE_DELETED))
        } else {
            Ok(&o.chemin)
        }
    }

    /// Les AUTRES poignées dont le chemin est `chemin` ou passe sous lui.
    fn poignees_sous<'a>(
        ouverts: &'a mut HashMap<u32, Ouvert>,
        sauf: u32,
        chemin: &'a Path,
    ) -> impl Iterator<Item = &'a mut Ouvert> + 'a {
        ouverts
            .iter_mut()
            .filter(move |(id, o)| **id != sauf && !o.perime && o.chemin.starts_with(chemin))
            .map(|(_, o)| o)
    }

    fn creer(&mut self, req: DeviceCreateRequest) -> RdpdrPdu {
        let io = req.device_io_request.clone();
        let (statut, file_id, information) = match self.ouvrir(&req) {
            Ok((id, info)) => (NtStatus::SUCCESS, id, info),
            Err(s) => (s, 0, Information::FILE_OPENED),
        };
        DeviceCreateResponse {
            device_io_reply: DeviceIoResponse::new(io, statut),
            file_id,
            information,
        }
        .into()
    }

    /// `IRP_MJ_CREATE` : ouvre ou crée, selon la disposition demandée.
    fn ouvrir(&mut self, req: &DeviceCreateRequest) -> Result<(u32, Information), NtStatus> {
        // Refusé AVANT tout accès au disque : ni descripteur pris, ni dossier
        // créé pour une poignée qu'on ne pourrait pas enregistrer.
        if self.ouverts.len() >= OUVERTS_MAX {
            return Err(NtStatus::from(STATUS_TOO_MANY_OPENED_FILES));
        }
        let chemin = self.resoudre(&req.path)?;
        // Sans suivre un lien : `resoudre` les refuse déjà, et un lien glissé
        // depuis n'est ni un fichier ni un dossier ici, donc refusé plus bas.
        let existant = self.dossier.symlink_metadata(&chemin).ok();
        let veut_dossier = req
            .create_options
            .contains(CreateOptions::FILE_DIRECTORY_FILE);
        // Un fichier temporaire s'ouvre ainsi : le serveur compte sur nous pour le
        // retirer. Jamais la racine, et seulement avec le droit de supprimer
        // (MS-SMB2 2.2.13 l'exige), sinon l'option est ignorée.
        let supprimer = req
            .create_options
            .contains(CreateOptions::FILE_DELETE_ON_CLOSE)
            && chemin != la_racine()
            && req.desired_access.intersects(
                DesiredAccess::DELETE | DesiredAccess::GENERIC_ALL | DesiredAccess::MAXIMUM_ALLOWED,
            );
        // Un bit d'écriture explicitement demandé : le refuser si le fichier ne
        // l'accorde pas. `MAXIMUM_ALLOWED` en est tenu à part (voir plus bas).
        let ecriture_explicite = req.desired_access.intersects(
            DesiredAccess::GENERIC_WRITE
                | DesiredAccess::GENERIC_ALL
                | DesiredAccess::FILE_WRITE_DATA_OR_FILE_ADD_FILE
                | DesiredAccess::FILE_APPEND_DATA_OR_FILE_ADD_SUBDIRECTORY,
        );
        // `MAXIMUM_ALLOWED` (MS-SMB2 2.2.13.1) demande « le plus haut niveau
        // d'accès possible » : on tente donc l'écriture, mais on saura y renoncer
        // sur un fichier non inscriptible sans échouer (voir l'ouverture).
        let ecriture =
            ecriture_explicite || req.desired_access.contains(DesiredAccess::MAXIMUM_ALLOWED);
        let existe = existant.is_some();
        let est_dossier = existant.as_ref().is_some_and(Metadata::is_dir);
        let disposition = req.create_disposition;

        // Un dossier : rien à tronquer, rien à ouvrir, il existe ou on le crée.
        if veut_dossier || (existe && est_dossier) {
            let information = match disposition {
                CreateDisposition::FILE_OPEN => {
                    if !existe {
                        return Err(NtStatus::NO_SUCH_FILE);
                    }
                    if !est_dossier {
                        return Err(NtStatus::NOT_A_DIRECTORY);
                    }
                    Information::FILE_OPENED
                }
                CreateDisposition::FILE_CREATE => {
                    if existe {
                        return Err(NtStatus::OBJECT_NAME_COLLISION);
                    }
                    self.dossier.create_dir(&chemin).map_err(statut_io)?;
                    Information::from_bits_retain(FILE_CREATED)
                }
                CreateDisposition::FILE_OPEN_IF => {
                    if existe {
                        if !est_dossier {
                            return Err(NtStatus::NOT_A_DIRECTORY);
                        }
                        Information::FILE_OPENED
                    } else {
                        self.dossier.create_dir(&chemin).map_err(statut_io)?;
                        Information::from_bits_retain(FILE_CREATED)
                    }
                }
                _ => return Err(NtStatus::from(STATUS_FILE_IS_A_DIRECTORY)),
            };
            return Ok((
                self.enregistrer(Ouvert {
                    chemin,
                    perime: false,
                    fichier: None,
                    repertoire: true,
                    supprimer,
                    enumeration: None,
                }),
                information,
            ));
        }

        // `open(O_RDONLY)` sur une FIFO attend un écrivain et figerait l'unique
        // fil du lecteur. `stat` ne bloque pas : seuls fichier régulier et
        // dossier (traité plus haut) sont ouverts, le reste est refusé avant.
        if existant.as_ref().is_some_and(|m| !m.is_file()) {
            return Err(NtStatus::ACCESS_DENIED);
        }

        let mut options = cap_std::fs::OpenOptions::new();
        options.read(true).write(ecriture);
        // Défense en profondeur : O_NOFOLLOW ne suit jamais un
        // lien en dernier composant (déjà refusé par `resoudre`) et O_NONBLOCK
        // évite qu'une FIFO ayant échappé au filtre ci-dessus ne bloque le fil.
        // Sur un fichier régulier ces drapeaux n'ont aucun effet sur la lecture.
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt as _;
            options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
        }
        let information = match disposition {
            CreateDisposition::FILE_OPEN => {
                if !existe {
                    return Err(NtStatus::NO_SUCH_FILE);
                }
                Information::FILE_OPENED
            }
            CreateDisposition::FILE_CREATE => {
                if existe {
                    return Err(NtStatus::OBJECT_NAME_COLLISION);
                }
                options.write(true).create_new(true);
                Information::from_bits_retain(FILE_CREATED)
            }
            CreateDisposition::FILE_OPEN_IF => {
                if existe {
                    Information::FILE_OPENED
                } else {
                    options.write(true).create(true);
                    Information::from_bits_retain(FILE_CREATED)
                }
            }
            CreateDisposition::FILE_OVERWRITE => {
                if !existe {
                    return Err(NtStatus::NO_SUCH_FILE);
                }
                options.write(true).truncate(true);
                Information::FILE_OVERWRITTEN
            }
            CreateDisposition::FILE_OVERWRITE_IF => {
                options.write(true).create(true).truncate(true);
                if existe {
                    Information::FILE_OVERWRITTEN
                } else {
                    Information::from_bits_retain(FILE_CREATED)
                }
            }
            CreateDisposition::FILE_SUPERSEDE => {
                options.write(true).create(true).truncate(true);
                Information::FILE_SUPERSEDED
            }
            _ => return Err(NtStatus::from(STATUS_OBJECT_NAME_INVALID)),
        };
        // Une simple ouverture (sans création ni troncature) : le repli en
        // lecture seule ci-dessous n'a de sens que là ; ailleurs (`FILE_CREATE`,
        // `FILE_OVERWRITE`…) l'écriture est intrinsèque et son refus est légitime.
        let ouverture_simple = matches!(disposition, CreateDisposition::FILE_OPEN)
            || (matches!(disposition, CreateDisposition::FILE_OPEN_IF) && existe);
        let ouvrir = |options: &cap_std::fs::OpenOptions| {
            self.dossier
                .open_with(&chemin, options)
                .map(cap_std::fs::File::into_std)
        };
        let fichier = match ouvrir(&options) {
            Ok(f) => f,
            // `MAXIMUM_ALLOWED` (MS-SMB2 2.2.13.1) veut « le plus haut accès
            // possible », donc la lecture sur un 0444, comme winpr (FreeRDP).
            // S'il est le seul bit d'écriture, on retente en lecture seule ; un
            // vrai droit d'écriture (`GENERIC_WRITE`…) reste refusé.
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                if ecriture_explicite || !ouverture_simple {
                    return Err(NtStatus::ACCESS_DENIED);
                }
                options.write(false);
                ouvrir(&options).map_err(statut_io)?
            }
            Err(e) => return Err(statut_io(e)),
        };
        Ok((
            self.enregistrer(Ouvert {
                chemin,
                perime: false,
                fichier: Some(fichier),
                repertoire: false,
                supprimer,
                enumeration: None,
            }),
            information,
        ))
    }

    fn enregistrer(&mut self, o: Ouvert) -> u32 {
        // Zéro n'est jamais un identifiant : c'est celui des échecs.
        let mut id = self.prochain;
        while id == 0 || self.ouverts.contains_key(&id) {
            id = id.wrapping_add(1);
        }
        self.prochain = id.wrapping_add(1);
        self.ouverts.insert(id, o);
        id
    }

    fn fermer(&mut self, req: DeviceCloseRequest) -> RdpdrPdu {
        let io = req.device_io_request;
        let statut = match self.ouverts.remove(&io.file_id) {
            Some(o) => {
                // Le fichier, et une énumération inachevée qui tient le dossier
                // ouvert, sont lâchés AVANT la suppression : Windows refuse de
                // supprimer ce qui est ouvert.
                let Ouvert {
                    chemin,
                    perime,
                    fichier,
                    repertoire,
                    supprimer,
                    enumeration,
                } = o;
                drop(fichier);
                drop(enumeration);
                if supprimer && perime {
                    // Ce chemin désigne désormais autre chose : rien à
                    // supprimer au nom de cette poignée.
                    NtStatus::SUCCESS
                } else if supprimer {
                    let issue = if repertoire {
                        self.dossier.remove_dir(&chemin)
                    } else {
                        self.dossier.remove_file(&chemin)
                    };
                    if issue.is_ok() {
                        // Les autres poignées sur ce nom désignaient l'objet
                        // supprimé : un objet créé plus tard sous le même nom
                        // n'est pas le leur.
                        for autre in Self::poignees_sous(&mut self.ouverts, io.file_id, &chemin) {
                            autre.perime = true;
                        }
                    }
                    issue.map_or_else(statut_io, |()| NtStatus::SUCCESS)
                } else {
                    NtStatus::SUCCESS
                }
            }
            None => NtStatus::from(STATUS_INVALID_HANDLE),
        };
        DeviceCloseResponse {
            device_io_response: DeviceIoResponse::new(io, statut),
        }
        .into()
    }

    fn lire(&mut self, req: DeviceReadRequest) -> RdpdrPdu {
        let io = req.device_io_request.clone();
        let (statut, read_data) = match self.lire_bloc(&req) {
            Ok(d) => (NtStatus::SUCCESS, d),
            Err(s) => (s, Vec::new()),
        };
        DeviceReadResponse {
            device_io_reply: DeviceIoResponse::new(io, statut),
            read_data,
        }
        .into()
    }

    fn lire_bloc(&mut self, req: &DeviceReadRequest) -> Result<Vec<u8>, NtStatus> {
        let o = self.ouvert(req.device_io_request.file_id)?;
        let Some(f) = o.fichier.as_mut() else {
            return Err(NtStatus::from(STATUS_FILE_IS_A_DIRECTORY));
        };
        f.seek(SeekFrom::Start(req.offset)).map_err(statut_io)?;
        let voulu = req.length.min(LECTURE_MAX) as usize;
        let mut tampon = vec![0u8; voulu];
        let mut lu = 0;
        // Jusqu'au compte ou à la fin du fichier : le redirecteur de Windows
        // prend une lecture courte pour la fin du fichier.
        while lu < voulu {
            match f.read(&mut tampon[lu..]) {
                Ok(0) => break,
                Ok(n) => lu += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(statut_io(e)),
            }
        }
        // À la fin du fichier, un succès sans octet, comme `ReadFile` et donc
        // comme FreeRDP : c'est ce que le redirecteur de Windows sait lire.
        tampon.truncate(lu);
        Ok(tampon)
    }

    fn ecrire(&mut self, req: DeviceWriteRequest) -> RdpdrPdu {
        let io = req.device_io_request.clone();
        let statut = match self.ecrire_bloc(&req) {
            Ok(()) => NtStatus::SUCCESS,
            Err(s) => s,
        };
        let length = if statut == NtStatus::SUCCESS {
            u32::try_from(req.write_data.len()).unwrap_or(u32::MAX)
        } else {
            0
        };
        DeviceWriteResponse {
            device_io_reply: DeviceIoResponse::new(io, statut),
            length,
        }
        .into()
    }

    fn ecrire_bloc(&mut self, req: &DeviceWriteRequest) -> Result<(), NtStatus> {
        let Self {
            racine, ouverts, ..
        } = self;
        let o = ouverts
            .get_mut(&req.device_io_request.file_id)
            .ok_or_else(|| NtStatus::from(STATUS_INVALID_HANDLE))?;
        let Some(f) = o.fichier.as_mut() else {
            return Err(NtStatus::from(STATUS_FILE_IS_A_DIRECTORY));
        };
        let fin = u64::try_from(req.write_data.len())
            .ok()
            .and_then(|n| req.offset.checked_add(n))
            .ok_or_else(|| NtStatus::from(STATUS_DISK_FULL))?;
        borne_par_l_espace_libre(f, fin, racine)?;
        f.seek(SeekFrom::Start(req.offset)).map_err(statut_io)?;
        f.write_all(&req.write_data).map_err(statut_io)
    }

    fn informations(&mut self, req: ServerDriveQueryInformationRequest) -> RdpdrPdu {
        let io = req.device_io_request.clone();
        let (statut, buffer) = match self.informations_de(&req) {
            Ok(b) => (NtStatus::SUCCESS, Some(b)),
            Err(s) => (s, None),
        };
        ClientDriveQueryInformationResponse {
            device_io_response: DeviceIoResponse::new(io, statut),
            buffer,
        }
        .into()
    }

    fn informations_de(
        &mut self,
        req: &ServerDriveQueryInformationRequest,
    ) -> Result<FileInformationClass, NtStatus> {
        let Self {
            dossier, ouverts, ..
        } = self;
        let o = ouverts
            .get(&req.device_io_request.file_id)
            .ok_or_else(|| NtStatus::from(STATUS_INVALID_HANDLE))?;
        // Un fichier se décrit par son descripteur ; un dossier par son
        // chemin, sous la racine.
        let meta = match o.fichier.as_ref() {
            Some(f) => Metadata::from_file(f).map_err(statut_io)?,
            None => dossier.metadata(Self::chemin_de(o)?).map_err(statut_io)?,
        };
        let nom = nom_de(&o.chemin);
        let classe = match req.file_info_class_lvl {
            FileInformationClassLevel::FILE_BASIC_INFORMATION => {
                FileInformationClass::Basic(basique(&meta, &nom))
            }
            FileInformationClassLevel::FILE_STANDARD_INFORMATION => {
                FileInformationClass::Standard(FileStandardInformation {
                    allocation_size: allocation(&meta),
                    end_of_file: taille(&meta),
                    number_of_links: 1,
                    delete_pending: booleen(o.supprimer),
                    directory: booleen(meta.is_dir()),
                })
            }
            FileInformationClassLevel::FILE_ATTRIBUTE_TAG_INFORMATION => {
                FileInformationClass::AttributeTag(FileAttributeTagInformation {
                    file_attributes: attributs(&meta, &nom),
                    reparse_tag: 0,
                })
            }
            _ => return Err(NtStatus::NOT_SUPPORTED),
        };
        Ok(classe)
    }

    fn enumerer(&mut self, req: ServerDriveQueryDirectoryRequest) -> RdpdrPdu {
        let io = req.device_io_request.clone();
        let (statut, buffer) = match self.entree_suivante(&req) {
            Ok(b) => (NtStatus::SUCCESS, Some(b)),
            Err(s) => (s, None),
        };
        ClientDriveQueryDirectoryResponse {
            device_io_reply: DeviceIoResponse::new(io, statut),
            buffer,
        }
        .into()
    }

    /// `IRP_MN_QUERY_DIRECTORY` : une entrée par requête, comme FreeRDP. La
    /// première requête (`initial_query`) fixe le motif ; `.` et `..` ouvrent
    /// la liste quand le motif les prend, c'est ce que l'explorateur attend.
    fn entree_suivante(
        &mut self,
        req: &ServerDriveQueryDirectoryRequest,
    ) -> Result<FileInformationClass, NtStatus> {
        let Self {
            dossier, ouverts, ..
        } = self;
        let o = ouverts
            .get_mut(&req.device_io_request.file_id)
            .ok_or_else(|| NtStatus::from(STATUS_INVALID_HANDLE))?;
        if !o.repertoire {
            return Err(NtStatus::NOT_A_DIRECTORY);
        }
        let chemin = Self::chemin_de(o)?.to_path_buf();
        if req.initial_query != 0 {
            let motif = req
                .path
                .rsplit(['\\', '/'])
                .next()
                .filter(|m| !m.is_empty())
                .unwrap_or("*");
            // Refusé avant de lire le dossier (MOTIF_MAX), puis converti en
            // minuscules une seule fois, et non pour chaque entrée.
            if motif.chars().count() > MOTIF_MAX {
                return Err(NtStatus::from(STATUS_OBJECT_NAME_INVALID));
            }
            let motif: Vec<char> = motif.to_lowercase().chars().collect();
            // Une nouvelle requête initiale relâche la lecture précédente
            // avant d'en ouvrir une autre.
            o.enumeration = None;
            let lecture = dossier.read_dir(&chemin).map_err(statut_io)?;
            let speciaux = [".", ".."]
                .into_iter()
                .filter(|s| correspond_en_minuscules(&motif, s))
                .collect();
            o.enumeration = Some(Enumeration {
                motif,
                speciaux,
                lecture,
            });
        }
        let suivante = match o.enumeration.as_mut() {
            Some(en) => en.suivante(dossier, &chemin)?,
            None => None,
        };
        let Some((nom, meta)) = suivante else {
            // Liste épuisée : la lecture et son descripteur sont relâchés sans
            // attendre la fermeture, que le serveur peut repousser sans fin.
            o.enumeration = None;
            return Err(if req.initial_query != 0 {
                NtStatus::NO_SUCH_FILE
            } else {
                NtStatus::NO_MORE_FILES
            });
        };
        let m = &meta;
        let attrs = attributs(m, &nom);
        let classe = match req.file_info_class_lvl {
            FileInformationClassLevel::FILE_BOTH_DIRECTORY_INFORMATION => {
                FileInformationClass::BothDirectory(FileBothDirectoryInformation::new(
                    creation(m),
                    acces(m),
                    modification(m),
                    modification(m),
                    taille(m),
                    attrs,
                    nom,
                ))
            }
            FileInformationClassLevel::FILE_FULL_DIRECTORY_INFORMATION => {
                FileInformationClass::FullDirectory(FileFullDirectoryInformation::new(
                    creation(m),
                    acces(m),
                    modification(m),
                    modification(m),
                    taille(m),
                    attrs,
                    nom,
                ))
            }
            FileInformationClassLevel::FILE_DIRECTORY_INFORMATION => {
                FileInformationClass::Directory(FileDirectoryInformation::new(
                    creation(m),
                    acces(m),
                    modification(m),
                    modification(m),
                    taille(m),
                    attrs,
                    nom,
                ))
            }
            FileInformationClassLevel::FILE_NAMES_INFORMATION => {
                FileInformationClass::Names(FileNamesInformation::new(nom))
            }
            _ => return Err(NtStatus::NOT_SUPPORTED),
        };
        Ok(classe)
    }

    fn volume(&mut self, req: ServerDriveQueryVolumeInformationRequest) -> RdpdrPdu {
        let io = req.device_io_request.clone();
        let (statut, buffer) = match self.volume_de(&req) {
            Ok(b) => (NtStatus::SUCCESS, Some(b)),
            Err(s) => (s, None),
        };
        ClientDriveQueryVolumeInformationResponse::new(io, statut, buffer).into()
    }

    fn volume_de(
        &mut self,
        req: &ServerDriveQueryVolumeInformationRequest,
    ) -> Result<FileSystemInformationClass, NtStatus> {
        self.ouvert(req.device_io_request.file_id)?;
        let espace = espace_disque(&self.racine);
        let classe = match req.fs_info_class_lvl {
            FileSystemInformationClassLevel::FILE_FS_VOLUME_INFORMATION => {
                let meta = self.dossier.dir_metadata().map_err(statut_io)?;
                FileSystemInformationClass::FileFsVolumeInformation(FileFsVolumeInformation {
                    volume_creation_time: creation(&meta),
                    volume_serial_number: serie_du_volume(&self.racine),
                    supports_objects: Boolean::False,
                    volume_label: ETIQUETTE_VOLUME.to_owned(),
                })
            }
            FileSystemInformationClassLevel::FILE_FS_SIZE_INFORMATION => {
                FileSystemInformationClass::FileFsSizeInformation(FileFsSizeInformation {
                    total_alloc_units: espace.total_unites,
                    available_alloc_units: espace.libres_unites,
                    sectors_per_alloc_unit: espace.secteurs_par_unite,
                    bytes_per_sector: espace.octets_par_secteur,
                })
            }
            FileSystemInformationClassLevel::FILE_FS_FULL_SIZE_INFORMATION => {
                FileSystemInformationClass::FileFsFullSizeInformation(FileFsFullSizeInformation {
                    total_alloc_units: espace.total_unites,
                    caller_available_alloc_units: espace.libres_unites,
                    actual_available_alloc_units: espace.libres_unites,
                    sectors_per_alloc_unit: espace.secteurs_par_unite,
                    bytes_per_sector: espace.octets_par_secteur,
                })
            }
            FileSystemInformationClassLevel::FILE_FS_ATTRIBUTE_INFORMATION => {
                // NTFS, pas FAT32 : l'explorateur refuse de copier plus de
                // quatre gigaoctets vers ce qu'il croit être du FAT32.
                FileSystemInformationClass::FileFsAttributeInformation(FileFsAttributeInformation {
                    file_system_attributes: FileSystemAttributes::FILE_CASE_SENSITIVE_SEARCH
                        | FileSystemAttributes::FILE_CASE_PRESERVED_NAMES
                        | FileSystemAttributes::FILE_UNICODE_ON_DISK,
                    max_component_name_len: 255,
                    file_system_name: "NTFS".to_owned(),
                })
            }
            FileSystemInformationClassLevel::FILE_FS_DEVICE_INFORMATION => {
                FileSystemInformationClass::FileFsDeviceInformation(FileFsDeviceInformation {
                    device_type: FILE_DEVICE_DISK,
                    characteristics: Characteristics::FILE_REMOTE_DEVICE,
                })
            }
            _ => return Err(NtStatus::NOT_SUPPORTED),
        };
        Ok(classe)
    }

    fn modifier(&mut self, req: ServerDriveSetInformationRequest) -> Option<RdpdrPdu> {
        let statut = match self.modifier_selon(&req) {
            Ok(()) => NtStatus::SUCCESS,
            Err(s) => s,
        };
        ClientDriveSetInformationResponse::new(&req, statut)
            .ok()
            .map(Into::into)
    }

    fn modifier_selon(&mut self, req: &ServerDriveSetInformationRequest) -> Result<(), NtStatus> {
        let file_id = req.device_io_request.file_id;
        match &req.set_buffer {
            FileInformationClass::Basic(b) => {
                let Self {
                    dossier, ouverts, ..
                } = self;
                let o = ouverts
                    .get(&file_id)
                    .ok_or_else(|| NtStatus::from(STATUS_INVALID_HANDLE))?;
                // La lecture seule, et la date de modification : sans elle, une
                // copie prend l'heure courante et `robocopy` recommence tout à
                // chaque passage. 0 et -1 veulent dire « ne pas toucher ».
                let lecture_seule = b
                    .file_attributes
                    .contains(FileAttributes::FILE_ATTRIBUTE_READONLY);
                // Un dossier, racine comprise, n'est jamais touché : sous
                // Windows, l'attribut n'empêche pas d'y créer (l'Explorateur
                // le pose pour personnaliser un dossier), sous Unix retirer
                // l'écriture interdirait toute création dedans.
                let Some(f) = o.fichier.as_ref() else {
                    return Ok(());
                };
                let date = u64::try_from(b.last_write_time)
                    .ok()
                    .and_then(crate::fichiers::depuis_filetime);
                if let Some(date) = date {
                    let _ = f.set_modified(date);
                }
                if !b.file_attributes.is_empty() {
                    if let Ok(meta) = f.metadata() {
                        let mut droits = meta.permissions();
                        if droits.readonly() != lecture_seule {
                            // Sous Unix, `set_readonly(false)` fait
                            // `mode |= 0o222` et ouvrirait l'écriture à tous
                            // (lint `permissions_set_readonly_false`) : seul le
                            // bit du propriétaire change. Windows garde
                            // `set_readonly`.
                            #[cfg(unix)]
                            {
                                use std::os::unix::fs::PermissionsExt as _;
                                let mode = droits.mode();
                                droits.set_mode(if lecture_seule {
                                    mode & !0o200
                                } else {
                                    mode | 0o200
                                });
                            }
                            #[cfg(windows)]
                            droits.set_readonly(lecture_seule);
                            // Par le descripteur tenu ; à défaut (Windows ne
                            // change pas les attributs d'une poignée ouverte
                            // en lecture seule), par le chemin, sous la racine.
                            if f.set_permissions(droits.clone()).is_err() && !o.perime {
                                let _ = dossier.set_permissions(
                                    &o.chemin,
                                    cap_std::fs::Permissions::from_std(droits),
                                );
                            }
                        }
                    }
                }
                Ok(())
            }
            FileInformationClass::EndOfFile(e) => {
                let Self {
                    racine, ouverts, ..
                } = self;
                let f = ouverts
                    .get_mut(&file_id)
                    .ok_or_else(|| NtStatus::from(STATUS_INVALID_HANDLE))?
                    .fichier
                    .as_mut()
                    .ok_or_else(|| NtStatus::from(STATUS_FILE_IS_A_DIRECTORY))?;
                let longueur = u64::try_from(e.end_of_file)
                    .map_err(|_| NtStatus::from(STATUS_OBJECT_NAME_INVALID))?;
                borne_par_l_espace_libre(f, longueur, racine)?;
                f.set_len(longueur).map_err(statut_io)
            }
            FileInformationClass::Allocation(a) => {
                let o = self.ouvert(file_id)?;
                let f = o
                    .fichier
                    .as_mut()
                    .ok_or_else(|| NtStatus::from(STATUS_FILE_IS_A_DIRECTORY))?;
                let longueur = u64::try_from(a.allocation_size)
                    .map_err(|_| NtStatus::from(STATUS_OBJECT_NAME_INVALID))?;
                // L'allocation n'agrandit jamais le fichier : Windows la pose
                // avant d'écrire, le contenu grandit ensuite de lui-même. Plus
                // petite que la fin de fichier, elle la ramène (MS-FSCC 2.4.4,
                // comme FreeRDP).
                let actuelle = f.metadata().map_err(statut_io)?.len();
                if longueur < actuelle {
                    f.set_len(longueur).map_err(statut_io)?;
                }
                Ok(())
            }
            FileInformationClass::Disposition(d) => {
                let supprimer = d.delete_pending != 0;
                if supprimer && self.est_la_racine(file_id) {
                    return Err(NtStatus::ACCESS_DENIED);
                }
                let Self {
                    dossier, ouverts, ..
                } = self;
                let o = ouverts
                    .get_mut(&file_id)
                    .ok_or_else(|| NtStatus::from(STATUS_INVALID_HANDLE))?;
                if supprimer && o.perime {
                    return Err(NtStatus::from(STATUS_FILE_DELETED));
                }
                if supprimer && o.repertoire {
                    let vide = dossier
                        .read_dir(&o.chemin)
                        .map_err(statut_io)?
                        .next()
                        .is_none();
                    if !vide {
                        return Err(NtStatus::DIRECTORY_NOT_EMPTY);
                    }
                }
                o.supprimer = supprimer;
                Ok(())
            }
            FileInformationClass::Rename(r) => {
                if self.est_la_racine(file_id) {
                    return Err(NtStatus::ACCESS_DENIED);
                }
                let destination = self.resoudre(&r.file_name)?;
                let source = Self::chemin_de(self.ouvert(file_id)?)?.to_path_buf();
                // Sur un disque insensible à la casse, `rapport.txt` renommé en
                // `Rapport.txt` trouve sa destination prise, par lui-même.
                let existe = self.dossier.symlink_metadata(&destination).is_ok()
                    && !self.meme_a_la_casse_pres(&source, &destination);
                if existe && r.replace_if_exists == Boolean::False {
                    return Err(NtStatus::OBJECT_NAME_COLLISION);
                }
                if destination == source {
                    return Ok(());
                }
                // Remplacer ce qu'une autre poignée tient ouvert lui ferait
                // désigner un autre objet : refusé, comme Windows refuse de
                // remplacer un fichier ouvert sans partage de suppression.
                if existe
                    && Self::poignees_sous(&mut self.ouverts, file_id, &destination)
                        .next()
                        .is_some()
                {
                    return Err(NtStatus::ACCESS_DENIED);
                }
                self.dossier
                    .rename(&source, &self.dossier, &destination)
                    .map_err(statut_io)?;
                // La poignée renommée et celles ouvertes en dessous suivent :
                // leur chemin désigne toujours ce qu'elles ont ouvert.
                for o in self.ouverts.values_mut() {
                    if o.perime {
                        continue;
                    }
                    if let Ok(reste) = o.chemin.strip_prefix(&source) {
                        o.chemin = if reste.as_os_str().is_empty() {
                            destination.clone()
                        } else {
                            destination.join(reste)
                        };
                    }
                }
                Ok(())
            }
            _ => Err(NtStatus::NOT_SUPPORTED),
        }
    }

    /// `IRP_MN_NOTIFY_CHANGE_DIRECTORY` : pas de surveillance, dit franchement
    /// (l'explorateur se rabat alors sur ses propres rafraîchissements).
    fn surveillance(req: ServerDriveNotifyChangeDirectoryRequest) -> RdpdrPdu {
        DeviceCloseResponse {
            device_io_response: DeviceIoResponse::new(
                req.device_io_request,
                NtStatus::NOT_SUPPORTED,
            ),
        }
        .into()
    }

    /// `IRP_MJ_LOCK_CONTROL` : aucun verrou n'est tenu, tout est accordé,
    /// comme FreeRDP. La réponse a la forme d'une complétion sans corps.
    fn verrou(req: ServerDriveLockControlRequest) -> RdpdrPdu {
        DeviceCloseResponse {
            device_io_response: DeviceIoResponse::new(req.device_io_request, NtStatus::SUCCESS),
        }
        .into()
    }
}

/// Le chemin relatif à la racine partagée qu'un chemin du serveur
/// (`\dossier\fichier`) désigne, sans encore toucher au disque : `.` pour la
/// racine elle-même, sinon des composants tous validés par
/// [`composant_normal`]. Public pour la cible de fuzzing `chemins_distants`.
///
/// # Errors
///
/// `STATUS_OBJECT_NAME_INVALID` pour un composant refusé, `ACCESS_DENIED` si
/// le chemin reconstitué n'est pas fait que de composants ordinaires.
pub fn chemin_du_serveur(distant: &str) -> Result<PathBuf, NtStatus> {
    let composants: Vec<&str> = distant
        .split(['\\', '/'])
        .filter(|c| !c.is_empty())
        .collect();
    if composants.iter().any(|c| !composant_normal(c)) {
        return Err(NtStatus::from(STATUS_OBJECT_NAME_INVALID));
    }
    if composants.is_empty() {
        return Ok(la_racine());
    }
    let chemin: PathBuf = composants.iter().collect();
    // Défense en profondeur : un chemin relatif fait d'autant de composants
    // normaux qu'on en a validé. `composant_normal` l'assure déjà, mais c'est
    // le point où un composant piégé (préfixe de disque « C: » sous Windows)
    // remplacerait le chemin.
    if chemin.is_absolute()
        || chemin.components().count() != composants.len()
        || !chemin
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(NtStatus::ACCESS_DENIED);
    }
    Ok(chemin)
}

/// Un composant de chemin acceptable : exactement un [`Component::Normal`],
/// sans deux-points ni octet nul.
///
/// Sous Windows, `PathBuf::push` d'un préfixe de disque sans racine (« C: »,
/// « C:nom ») REMPLACE le chemin et sortirait de la racine partagée. Les
/// deux-points couvrent aussi les flux ADS (« nom:flux »).
///
/// Ni nom réservé de Windows (`CON`, `aux.txt`, `COM1`…), ni nom finissant par
/// un point ou une espace : sous le préfixe `\\?\` de la racine canonicalisée,
/// ils deviennent des fichiers NTFS que l'Explorateur ne sait pas supprimer.
fn composant_normal(c: &str) -> bool {
    if c.contains(':')
        || c.contains('\0')
        || c.ends_with(['.', ' '])
        || ironrdp::cliprdr::is_windows_device_name(c)
    {
        return false;
    }
    let mut composants = Path::new(c).components();
    matches!(
        (composants.next(), composants.next()),
        (Some(Component::Normal(_)), None)
    )
}

/// Traduit une erreur du poste en statut NT, comme FreeRDP (drive_file.c).
fn statut_io(e: std::io::Error) -> NtStatus {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::NotFound => NtStatus::NO_SUCH_FILE,
        K::PermissionDenied => NtStatus::ACCESS_DENIED,
        K::AlreadyExists => NtStatus::OBJECT_NAME_COLLISION,
        K::NotADirectory => NtStatus::NOT_A_DIRECTORY,
        K::IsADirectory => NtStatus::from(STATUS_FILE_IS_A_DIRECTORY),
        K::DirectoryNotEmpty => NtStatus::DIRECTORY_NOT_EMPTY,
        _ => NtStatus::UNSUCCESSFUL,
    }
}

fn booleen(b: bool) -> Boolean {
    if b {
        Boolean::True
    } else {
        Boolean::False
    }
}

fn nom_de(chemin: &Path) -> String {
    chemin
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Heure Windows : centaines de nanosecondes depuis le 1er janvier 1601.
fn heure_windows(t: std::io::Result<std::time::SystemTime>) -> i64 {
    const ECART_1601_1970: i64 = 11_644_473_600;
    let Ok(t) = t else { return 0 };
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => (i64::try_from(d.as_secs()).unwrap_or(i64::MAX / 10_000_000) + ECART_1601_1970)
            .saturating_mul(10_000_000)
            .saturating_add(i64::from(d.subsec_nanos() / 100)),
        Err(_) => 0,
    }
}

fn creation(m: &Metadata) -> i64 {
    // Sans date de création (ext4 sans statx, réseau), celle de modification
    // vaut mieux qu'un zéro que l'explorateur affiche en 1601.
    let c = heure_windows(m.created().map(cap_std::time::SystemTime::into_std));
    if c == 0 {
        modification(m)
    } else {
        c
    }
}

fn modification(m: &Metadata) -> i64 {
    heure_windows(m.modified().map(cap_std::time::SystemTime::into_std))
}

fn acces(m: &Metadata) -> i64 {
    heure_windows(m.accessed().map(cap_std::time::SystemTime::into_std))
}

fn taille(m: &Metadata) -> i64 {
    if m.is_dir() {
        0
    } else {
        i64::try_from(m.len()).unwrap_or(i64::MAX)
    }
}

/// Taille allouée : arrondie au bloc de 4 Kio, ce que Windows affiche comme
/// « taille sur le disque ».
fn allocation(m: &Metadata) -> i64 {
    let t = taille(m);
    t.saturating_add(4095) / 4096 * 4096
}

fn basique(m: &Metadata, nom: &str) -> FileBasicInformation {
    FileBasicInformation {
        creation_time: creation(m),
        last_access_time: acces(m),
        last_write_time: modification(m),
        change_time: modification(m),
        file_attributes: attributs(m, nom),
    }
}

/// Attributs Windows d'une entrée du poste : dossier ou archive, lecture
/// seule d'après les droits, caché pour les fichiers à point (convention
/// Unix, que l'explorateur applique alors comme sur un partage Samba).
fn attributs(m: &Metadata, nom: &str) -> FileAttributes {
    let mut a = if m.is_dir() {
        FileAttributes::FILE_ATTRIBUTE_DIRECTORY
    } else {
        FileAttributes::FILE_ATTRIBUTE_ARCHIVE
    };
    if m.permissions().readonly() {
        a |= FileAttributes::FILE_ATTRIBUTE_READONLY;
    }
    if nom.starts_with('.') && nom != "." && nom != ".." {
        a |= FileAttributes::FILE_ATTRIBUTE_HIDDEN;
    }
    a
}

/// Correspondance de motif DOS (`*`, `?`), sans tenir compte de la casse :
/// c'est ainsi que le serveur Windows filtre une énumération.
///
/// Public pour que `tests/` et une cible `fuzz/` puissent l'éprouver sur des
/// motifs adverses.
#[must_use]
pub fn correspond(motif: &str, nom: &str) -> bool {
    let motif: Vec<char> = motif.to_lowercase().chars().collect();
    correspond_en_minuscules(&motif, nom)
}

/// [`correspond`] pour un motif déjà converti en minuscules : l'énumération le
/// convertit une fois pour toutes ses entrées, au lieu d'une fois par entrée.
fn correspond_en_minuscules(m: &[char], nom: &str) -> bool {
    // Le motif vient du serveur : une récursion naïve sur `*` coûterait
    // C(n+k, k) appels pour k étoiles et figerait le fil du lecteur.
    // Algorithme itératif type `fnmatch` (point de reprise sur la dernière
    // `*`) : coût O(n·m), sans retour arrière exponentiel.
    let n: Vec<char> = nom.to_lowercase().chars().collect();
    let (mut i, mut j) = (0, 0);
    // Dernière `*` rencontrée et position dans le nom où reprendre après elle.
    let (mut derniere_etoile, mut reprise) = (None, 0);
    while j < n.len() {
        // L'étoile du motif d'abord : comparée comme un littéral, elle
        // correspondrait à un `*` du nom et n'absorberait plus rien.
        if i < m.len() && m[i] == '*' {
            derniere_etoile = Some(i);
            reprise = j;
            i += 1;
        } else if i < m.len() && (m[i] == '?' || m[i].eq_ignore_ascii_case(&n[j])) {
            i += 1;
            j += 1;
        } else if let Some(e) = derniere_etoile {
            // Le littéral qui suivait la `*` a échoué : l'étoile absorbe un
            // caractère de plus et on repart de juste après elle.
            i = e + 1;
            reprise += 1;
            j = reprise;
        } else {
            return false;
        }
    }
    // Le nom est épuisé : le motif ne peut plus contenir que des `*`.
    while i < m.len() && m[i] == '*' {
        i += 1;
    }
    i == m.len()
}

/// Octets libres sur le volume qui porte `racine` (l'estimation de repli
/// d'[`espace_inconnu`] si le système ne répond pas).
pub(crate) fn octets_libres(racine: &Path) -> u64 {
    let e = espace_disque(racine);
    u64::try_from(e.libres_unites)
        .unwrap_or(0)
        .saturating_mul(u64::from(e.secteurs_par_unite))
        .saturating_mul(u64::from(e.octets_par_secteur))
}

/// Refuse d'étendre `f` jusqu'à `fin` au-delà de sa taille actuelle plus
/// l'espace libre du volume.
///
/// La position d'écriture et la fin de fichier sont des `u64` du serveur : un
/// seul `EndOfFile = 2^40` remplirait un disque NTFS ou laisserait un énorme
/// fichier creux sur ext4. Au-delà de l'espace libre, on répond « disque
/// plein », que le redirecteur de Windows sait afficher.
fn borne_par_l_espace_libre(f: &std::fs::File, fin: u64, racine: &Path) -> Result<(), NtStatus> {
    let actuelle = f.metadata().map_err(statut_io)?.len();
    if fin > actuelle && fin - actuelle > octets_libres(racine) {
        return Err(NtStatus::from(STATUS_DISK_FULL));
    }
    Ok(())
}

/// Numéro de série du volume : dérivé de la racine, stable d'une session à
/// l'autre (Windows s'en sert pour reconnaître un lecteur).
fn serie_du_volume(racine: &Path) -> u32 {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    racine.hash(&mut h);
    u32::try_from(h.finish() & 0xFFFF_FFFF).unwrap_or(0x4156_4148)
}

/// Ce que le système dit de l'espace du volume qui porte la racine.
struct Espace {
    total_unites: i64,
    libres_unites: i64,
    secteurs_par_unite: u32,
    octets_par_secteur: u32,
}

// Les champs de `statvfs` n'ont pas le même type d'une plateforme à l'autre
// (u64 sous Linux, u32 sous macOS pour les compteurs de blocs) : la
// conversion est nécessaire là, superflue ici, et clippy ne voit qu'ici.
#[cfg(unix)]
#[allow(clippy::useless_conversion)]
fn espace_disque(racine: &Path) -> Espace {
    use std::os::unix::ffi::OsStrExt as _;
    let chemin = std::ffi::CString::new(racine.as_os_str().as_bytes());
    // SAFETY: statvfs n'a que des champs entiers (compteurs, identifiant,
    // drapeaux, réserve) : tout à zéro est une valeur valide, écrasée par
    // l'appel qui suit.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    let ok = chemin.as_ref().is_ok_and(|c| {
        // SAFETY: c est une CString vivante pour l'appel (chemin terminé par
        // NUL) et s une locale valide en écriture ; ses champs ne sont lus
        // que si l'appel a rendu 0.
        unsafe { libc::statvfs(c.as_ptr(), &raw mut s) == 0 }
    });
    if !ok || s.f_frsize == 0 {
        return espace_inconnu();
    }
    // Unité d'allocation = bloc du système de fichiers, en secteurs de 512.
    let bloc = u64::from(s.f_frsize);
    Espace {
        total_unites: i64::try_from(u64::from(s.f_blocks)).unwrap_or(i64::MAX),
        libres_unites: i64::try_from(u64::from(s.f_bavail)).unwrap_or(i64::MAX),
        secteurs_par_unite: u32::try_from(bloc / 512).unwrap_or(8).max(1),
        octets_par_secteur: 512,
    }
}

#[cfg(windows)]
fn espace_disque(racine: &Path) -> Espace {
    use std::os::windows::ffi::OsStrExt as _;
    let mut chemin: Vec<u16> = racine.as_os_str().encode_wide().collect();
    chemin.push(0);
    let (mut libres, mut total, mut libres_total) = (0u64, 0u64, 0u64);
    // SAFETY: chemin est terminé par un 0 (poussé juste au-dessus) et vit pour
    // l'appel ; les trois pointeurs désignent des u64 locaux, valides en
    // écriture.
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            chemin.as_ptr(),
            &raw mut libres,
            &raw mut total,
            &raw mut libres_total,
        )
    } != 0;
    if !ok {
        return espace_inconnu();
    }
    Espace {
        total_unites: i64::try_from(total / 4096).unwrap_or(i64::MAX),
        libres_unites: i64::try_from(libres / 4096).unwrap_or(i64::MAX),
        secteurs_par_unite: 8,
        octets_par_secteur: 512,
    }
}

/// Quand le système ne répond pas : un volume d'un téraoctet à moitié libre,
/// plutôt que zéro, qui ferait refuser toute copie.
fn espace_inconnu() -> Espace {
    Espace {
        total_unites: 1 << 28,
        libres_unites: 1 << 27,
        secteurs_par_unite: 8,
        octets_par_secteur: 512,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironrdp::rdpdr::pdu::efs::{
        DeviceIoRequest, FileAllocationInformation, FileDispositionInformation,
        FileEndOfFileInformation, FileRenameInformation, MajorFunction, MinorFunction,
        SharedAccess,
    };

    fn bac(nom: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("avash-disque-{}-{nom}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn io(file_id: u32, completion_id: u32, majeure: MajorFunction) -> DeviceIoRequest {
        DeviceIoRequest {
            device_id: LECTEUR_ID,
            file_id,
            completion_id,
            major_function: majeure,
            minor_function: MinorFunction::from(0),
        }
    }

    fn demande_creation(
        chemin: &str,
        disposition: CreateDisposition,
        dossier: bool,
        ecriture: bool,
    ) -> ServerDriveIoRequest {
        let mut acces = DesiredAccess::GENERIC_READ;
        if ecriture {
            acces |= DesiredAccess::GENERIC_WRITE;
        }
        ServerDriveIoRequest::ServerCreateDriveRequest(DeviceCreateRequest {
            device_io_request: io(0, 1, MajorFunction::Create),
            desired_access: acces,
            allocation_size: 0,
            file_attributes: FileAttributes::empty(),
            shared_access: SharedAccess::empty(),
            create_disposition: disposition,
            create_options: if dossier {
                CreateOptions::FILE_DIRECTORY_FILE
            } else {
                CreateOptions::empty()
            },
            path: chemin.to_owned(),
        })
    }

    /// Ouvre et rend (statut, `file_id`, information).
    fn ouvrir(
        l: &mut Lecteur,
        chemin: &str,
        disposition: CreateDisposition,
        dossier: bool,
        ecriture: bool,
    ) -> (NtStatus, u32, u8) {
        let mut r = l.traiter(demande_creation(chemin, disposition, dossier, ecriture));
        match r.pop() {
            Some(RdpdrPdu::DeviceCreateResponse(c)) => {
                (c.device_io_reply.io_status, c.file_id, c.information.bits())
            }
            _ => panic!("une réponse de création"),
        }
    }

    fn fermer(l: &mut Lecteur, file_id: u32) -> NtStatus {
        let mut r = l.traiter(ServerDriveIoRequest::DeviceCloseRequest(
            DeviceCloseRequest {
                device_io_request: io(file_id, 2, MajorFunction::Close),
            },
        ));
        match r.pop() {
            Some(RdpdrPdu::DeviceCloseResponse(c)) => c.device_io_response.io_status,
            _ => panic!("une réponse de fermeture"),
        }
    }

    fn lire(l: &mut Lecteur, file_id: u32, offset: u64, length: u32) -> (NtStatus, Vec<u8>) {
        let mut r = l.traiter(ServerDriveIoRequest::DeviceReadRequest(DeviceReadRequest {
            device_io_request: io(file_id, 3, MajorFunction::Read),
            length,
            offset,
        }));
        match r.pop() {
            Some(RdpdrPdu::DeviceReadResponse(c)) => (c.device_io_reply.io_status, c.read_data),
            _ => panic!("une réponse de lecture"),
        }
    }

    fn ecrire(l: &mut Lecteur, file_id: u32, offset: u64, data: &[u8]) -> (NtStatus, u32) {
        let mut r = l.traiter(ServerDriveIoRequest::DeviceWriteRequest(
            DeviceWriteRequest {
                device_io_request: io(file_id, 4, MajorFunction::Write),
                offset,
                write_data: data.to_vec(),
            },
        ));
        match r.pop() {
            Some(RdpdrPdu::DeviceWriteResponse(c)) => (c.device_io_reply.io_status, c.length),
            _ => panic!("une réponse d'écriture"),
        }
    }

    fn enumerer(
        l: &mut Lecteur,
        file_id: u32,
        motif: &str,
        initial: bool,
    ) -> Result<String, NtStatus> {
        let mut r = l.traiter(ServerDriveIoRequest::ServerDriveQueryDirectoryRequest(
            ServerDriveQueryDirectoryRequest {
                device_io_request: io(file_id, 5, MajorFunction::DirectoryControl),
                file_info_class_lvl: FileInformationClassLevel::FILE_BOTH_DIRECTORY_INFORMATION,
                initial_query: u8::from(initial),
                path: motif.to_owned(),
            },
        ));
        match r.pop() {
            Some(RdpdrPdu::ClientDriveQueryDirectoryResponse(c)) => {
                if c.device_io_reply.io_status == NtStatus::SUCCESS {
                    match c.buffer {
                        Some(FileInformationClass::BothDirectory(b)) => Ok(b.file_name),
                        _ => panic!("une entrée BothDirectory"),
                    }
                } else {
                    Err(c.device_io_reply.io_status)
                }
            }
            _ => panic!("une réponse d'énumération"),
        }
    }

    fn modifier(l: &mut Lecteur, file_id: u32, classe: FileInformationClass) -> NtStatus {
        let mut r = l.traiter(ServerDriveIoRequest::ServerDriveSetInformationRequest(
            ServerDriveSetInformationRequest {
                device_io_request: io(file_id, 6, MajorFunction::SetInformation),
                set_buffer: classe,
            },
        ));
        match r.pop() {
            Some(pdu @ RdpdrPdu::ClientDriveSetInformationResponse(_)) => {
                // On rend le vrai io_status, pour éprouver les refus
                // (OBJECT_NAME_COLLISION, DIRECTORY_NOT_EMPTY…) : encoder le
                // PDU, sauter les 4 octets du SharedHeader, décoder
                // DeviceIoResponse, comme test-rdp-server.
                let octets = ironrdp::core::encode_vec(&pdu).expect("encodage de la réponse");
                let mut src = ironrdp::core::ReadCursor::new(&octets);
                let _ = src.read_u32();
                DeviceIoResponse::decode(&mut src)
                    .expect("en-tête de réponse")
                    .io_status
            }
            None => panic!("une réponse de modification"),
            _ => panic!("une réponse de modification"),
        }
    }

    /// `..`, un lien qui sort, un chemin absolu déguisé : rien ne passe.
    #[test]
    fn un_chemin_qui_sort_de_la_racine_est_refuse() {
        let d = bac("hors");
        std::fs::write(d.join("dedans.txt"), b"ok").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        for mauvais in [
            "\\..\\dedans.txt",
            "\\a\\..\\..\\etc\\passwd",
            "\\.\\dedans.txt",
            "\\C:",
            "\\C:.gitconfig",
            "\\D:",
        ] {
            let (s, id, _) = ouvrir(&mut l, mauvais, CreateDisposition::FILE_OPEN, false, false);
            assert_ne!(s, NtStatus::SUCCESS, "{mauvais}");
            assert_eq!(id, 0);
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", d.join("lien")).unwrap();
            let (s, _, _) = ouvrir(&mut l, "\\lien", CreateDisposition::FILE_OPEN, true, false);
            assert_eq!(
                s,
                NtStatus::ACCESS_DENIED,
                "un lien en dernier composant n'est pas suivi"
            );
            let (s, _, _) = ouvrir(
                &mut l,
                "\\lien\\hostname",
                CreateDisposition::FILE_OPEN,
                false,
                false,
            );
            assert_eq!(
                s,
                NtStatus::ACCESS_DENIED,
                "un lien traversé qui sort de la racine"
            );
        }
        // Ce qui est dedans passe, avec ou sans barre de tête, barres mêlées.
        let (s, id, info) = ouvrir(
            &mut l,
            "dedans.txt",
            CreateDisposition::FILE_OPEN,
            false,
            false,
        );
        assert_eq!(
            (s, info),
            (NtStatus::SUCCESS, Information::FILE_OPENED.bits())
        );
        assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Retirer la lecture seule (`FileBasicInformation` sans
    /// `FILE_ATTRIBUTE_READONLY`) n'ouvre l'écriture qu'au propriétaire : 0444
    /// devient 0644, pas 0666 comme avec `set_readonly(false)`.
    #[cfg(unix)]
    #[test]
    fn retirer_la_lecture_seule_n_ouvre_que_le_bit_proprietaire() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = bac("lecture-seule");
        let chemin = d.join("budget.ods");
        std::fs::write(&chemin, b"donnees").unwrap();
        std::fs::set_permissions(&chemin, std::fs::Permissions::from_mode(0o444)).unwrap();

        let mut l = Lecteur::nouveau(&d).unwrap();
        let (s, id, _) = ouvrir(
            &mut l,
            "budget.ods",
            CreateDisposition::FILE_OPEN,
            false,
            false,
        );
        assert_eq!(s, NtStatus::SUCCESS);

        // Le serveur pousse les attributs sans READONLY (ARCHIVE seul).
        let meta = Metadata::from_just_metadata(std::fs::metadata(&chemin).unwrap());
        let mut b = basique(&meta, "budget.ods");
        b.file_attributes = FileAttributes::FILE_ATTRIBUTE_ARCHIVE;
        assert_eq!(
            modifier(&mut l, id, FileInformationClass::Basic(b)),
            NtStatus::SUCCESS
        );

        let mode = std::fs::metadata(&chemin).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o644,
            "seul le propriétaire regagne l'écriture, pas le groupe ni les autres"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Ouvre avec un `DesiredAccess` précis (le helper `ouvrir` ne connaît que
    /// lecture / lecture-écriture) ; rend (statut, `file_id`, information).
    /// Seuls les tests `#[cfg(unix)]` des droits POSIX s'en servent.
    #[cfg(unix)]
    fn ouvrir_acces(
        l: &mut Lecteur,
        chemin: &str,
        acces: DesiredAccess,
        disposition: CreateDisposition,
    ) -> (NtStatus, u32, u8) {
        let mut r = l.traiter(ServerDriveIoRequest::ServerCreateDriveRequest(
            DeviceCreateRequest {
                device_io_request: io(0, 1, MajorFunction::Create),
                desired_access: acces,
                allocation_size: 0,
                file_attributes: FileAttributes::empty(),
                shared_access: SharedAccess::empty(),
                create_disposition: disposition,
                create_options: CreateOptions::empty(),
                path: chemin.to_owned(),
            },
        ));
        match r.pop() {
            Some(RdpdrPdu::DeviceCreateResponse(c)) => {
                (c.device_io_reply.io_status, c.file_id, c.information.bits())
            }
            _ => panic!("une réponse de création"),
        }
    }

    /// `MAXIMUM_ALLOWED` + `FILE_OPEN` sur un 0444 ouvre en lecture (MS-SMB2
    /// 2.2.13.1, comme winpr/FreeRDP) au lieu de refuser. Le cas « aucun
    /// accès » (0000) reste ACCESS_DENIED.
    #[cfg(unix)]
    #[test]
    fn maximum_allowed_ouvre_en_lecture_un_fichier_sans_ecriture() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = bac("maximum-allowed");
        let lisible = d.join("lisible.txt");
        std::fs::write(&lisible, b"contenu").unwrap();
        std::fs::set_permissions(&lisible, std::fs::Permissions::from_mode(0o444)).unwrap();
        let interdit = d.join("interdit.txt");
        std::fs::write(&interdit, b"secret").unwrap();
        std::fs::set_permissions(&interdit, std::fs::Permissions::from_mode(0o000)).unwrap();

        let mut l = Lecteur::nouveau(&d).unwrap();

        // Un 0444 : MAXIMUM_ALLOWED + FILE_OPEN ouvre en lecture, sans refus.
        let (s, id, info) = ouvrir_acces(
            &mut l,
            "\\lisible.txt",
            DesiredAccess::MAXIMUM_ALLOWED,
            CreateDisposition::FILE_OPEN,
        );
        assert_eq!(
            (s, info),
            (NtStatus::SUCCESS, Information::FILE_OPENED.bits()),
            "un 0444 ouvert avec MAXIMUM_ALLOWED doit s'ouvrir, pas être refusé"
        );
        assert_ne!(id, 0);
        let (sl, data) = lire(&mut l, id, 0, 7);
        assert_eq!((sl, data), (NtStatus::SUCCESS, b"contenu".to_vec()));
        assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);

        // Un droit d'écriture explicite sur ce même 0444 reste refusé, sauf
        // pour root, que CAP_DAC_OVERRIDE laisse écrire (exécuteur de CI en
        // conteneur).
        // SAFETY: geteuid n'a ni argument ni précondition et ne peut pas échouer.
        if unsafe { libc::geteuid() } != 0 {
            let (s, id, _) = ouvrir_acces(
                &mut l,
                "\\lisible.txt",
                DesiredAccess::GENERIC_READ | DesiredAccess::GENERIC_WRITE,
                CreateDisposition::FILE_OPEN,
            );
            assert_eq!(s, NtStatus::ACCESS_DENIED, "GENERIC_WRITE sur un 0444");
            assert_eq!(id, 0);
        }

        // Un 0000 : aucun accès, même MAXIMUM_ALLOWED n'ouvre rien. (root
        // outrepasse les droits Unix : on ne l'affirme que pour un compte
        // ordinaire, sinon le fichier serait réellement lisible.)
        // SAFETY: geteuid n'a ni argument ni précondition et ne peut pas échouer.
        if unsafe { libc::geteuid() } != 0 {
            let (s, id, _) = ouvrir_acces(
                &mut l,
                "\\interdit.txt",
                DesiredAccess::MAXIMUM_ALLOWED,
                CreateDisposition::FILE_OPEN,
            );
            assert_eq!(s, NtStatus::ACCESS_DENIED, "aucun droit -> refus");
            assert_eq!(id, 0);
        }

        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un dernier composant porteur d'un préfixe de disque (« C: », « C:nom »)
    /// ou d'un flux ADS (« nom:flux ») sortirait de la racine sous Windows,
    /// où `PathBuf::push` d'un préfixe sans racine REMPLACE le chemin. La
    /// validation doit les refuser sur toute plateforme.
    #[test]
    fn un_prefixe_de_disque_ou_un_flux_ads_est_refuse() {
        let d = bac("prefixe-disque");
        let l = Lecteur::nouveau(&d).unwrap();
        for mauvais in [
            "\\C:",
            "\\C:..",
            "\\C:nom",
            "\\D:",
            "\\C:.gitconfig",
            "\\fichier:flux",
        ] {
            assert!(l.resoudre(mauvais).is_err(), "{mauvais} doit être refusé");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Créer, écrire, fermer, rouvrir, lire : l'aller-retour complet, avec les
    /// informations que l'explorateur demande entre-temps.
    #[test]
    fn creer_ecrire_puis_relire_font_l_aller_retour() {
        let d = bac("aller-retour");
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (s, id, info) = ouvrir(
            &mut l,
            "\\neuf.txt",
            CreateDisposition::FILE_CREATE,
            false,
            true,
        );
        assert_eq!((s, info), (NtStatus::SUCCESS, FILE_CREATED));
        assert_eq!(ecrire(&mut l, id, 0, b"bonjour "), (NtStatus::SUCCESS, 8));
        assert_eq!(ecrire(&mut l, id, 8, b"le monde"), (NtStatus::SUCCESS, 8));
        // Recréer par-dessus est refusé, rouvrir « si besoin » ouvre.
        let (s, _, _) = ouvrir(
            &mut l,
            "\\neuf.txt",
            CreateDisposition::FILE_CREATE,
            false,
            true,
        );
        assert_eq!(s, NtStatus::OBJECT_NAME_COLLISION);
        assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);

        let (s, id, info) = ouvrir(
            &mut l,
            "\\neuf.txt",
            CreateDisposition::FILE_OPEN_IF,
            false,
            false,
        );
        assert_eq!(
            (s, info),
            (NtStatus::SUCCESS, Information::FILE_OPENED.bits())
        );
        assert_eq!(
            lire(&mut l, id, 0, 7),
            (NtStatus::SUCCESS, b"bonjour".to_vec())
        );
        assert_eq!(
            lire(&mut l, id, 8, 100),
            (NtStatus::SUCCESS, b"le monde".to_vec())
        );
        assert_eq!(
            lire(&mut l, id, 16, 100),
            (NtStatus::SUCCESS, Vec::new()),
            "fin de fichier : succès sans octet"
        );
        // Les informations : standard dit la taille, basique les attributs.
        let mut r = l.traiter(ServerDriveIoRequest::ServerDriveQueryInformationRequest(
            ServerDriveQueryInformationRequest {
                device_io_request: io(id, 7, MajorFunction::QueryInformation),
                file_info_class_lvl: FileInformationClassLevel::FILE_STANDARD_INFORMATION,
            },
        ));
        match r.pop() {
            Some(RdpdrPdu::ClientDriveQueryInformationResponse(c)) => match c.buffer {
                Some(FileInformationClass::Standard(st)) => {
                    assert_eq!(st.end_of_file, 16);
                    assert_eq!(st.directory, Boolean::False);
                }
                _ => panic!("une information standard"),
            },
            _ => panic!("une réponse d'information"),
        }
        assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
        // Un identifiant inconnu ne fait rien, et le dit.
        assert_eq!(fermer(&mut l, 99), NtStatus::from(STATUS_INVALID_HANDLE));
        assert_eq!(
            std::fs::read(d.join("neuf.txt")).unwrap(),
            b"bonjour le monde"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `.` et `..` ouvrent la liste, les entrées suivent (dans l'ordre du
    /// système de fichiers, d'où le tri ici), un motif
    /// filtre, et la fin se dit `NO_MORE_FILES` ; un motif sans rien donne
    /// `NO_SUCH_FILE` dès la première requête.
    #[test]
    fn l_enumeration_suit_le_motif_et_dit_quand_c_est_fini() {
        let d = bac("enumeration");
        std::fs::write(d.join("b.log"), b"").unwrap();
        std::fs::write(d.join("A.txt"), b"xyz").unwrap();
        std::fs::create_dir(d.join("sous")).unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (s, id, _) = ouvrir(&mut l, "\\", CreateDisposition::FILE_OPEN, true, false);
        assert_eq!(s, NtStatus::SUCCESS);
        let mut noms = vec![enumerer(&mut l, id, "\\*", true).unwrap()];
        while let Ok(n) = enumerer(&mut l, id, "\\*", false) {
            noms.push(n);
        }
        noms[2..].sort();
        assert_eq!(noms, [".", "..", "A.txt", "b.log", "sous"]);
        assert_eq!(
            enumerer(&mut l, id, "\\*", false),
            Err(NtStatus::NO_MORE_FILES)
        );
        assert_eq!(enumerer(&mut l, id, "\\*.TXT", true).unwrap(), "A.txt");
        assert_eq!(
            enumerer(&mut l, id, "\\*.TXT", false),
            Err(NtStatus::NO_MORE_FILES)
        );
        assert_eq!(
            enumerer(&mut l, id, "\\rien*", true),
            Err(NtStatus::NO_SUCH_FILE)
        );
        // Énumérer un fichier n'a pas de sens.
        let (_, f, _) = ouvrir(
            &mut l,
            "\\A.txt",
            CreateDisposition::FILE_OPEN,
            false,
            false,
        );
        assert_eq!(
            enumerer(&mut l, f, "\\*", true),
            Err(NtStatus::NOT_A_DIRECTORY)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Supprimer passe par la disposition puis la fermeture ; renommer par
    /// `FileRenameInformation`, qui refuse d'écraser sans qu'on le lui dise.
    /// `FILE_DELETE_ON_CLOSE` : un fichier temporaire ouvert ainsi disparaît à
    /// la fermeture, pas avant ; la racine partagée, elle, reste.
    #[test]
    fn un_fichier_ouvert_pour_disparaitre_est_supprime_a_la_fermeture() {
        let d = bac("a-la-fermeture");
        std::fs::write(d.join("garde.txt"), b"x").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let ouvrir_avec = |l: &mut Lecteur, chemin: &str, disposition, dossier, suppression| {
            let mut demande = match demande_creation(chemin, disposition, dossier, true) {
                ServerDriveIoRequest::ServerCreateDriveRequest(r) => r,
                _ => unreachable!(),
            };
            if suppression {
                demande.desired_access |= DesiredAccess::DELETE;
            }
            demande.create_options |= CreateOptions::FILE_DELETE_ON_CLOSE;
            match l
                .traiter(ServerDriveIoRequest::ServerCreateDriveRequest(demande))
                .pop()
            {
                Some(RdpdrPdu::DeviceCreateResponse(c)) => {
                    assert_eq!(c.device_io_reply.io_status, NtStatus::SUCCESS, "{chemin}");
                    c.file_id
                }
                _ => panic!("une réponse de création"),
            }
        };
        let creer = CreateDisposition::FILE_CREATE;
        let h = ouvrir_avec(&mut l, "\\~tmp1234.tmp", creer, false, true);
        assert!(
            d.join("~tmp1234.tmp").exists(),
            "présent tant qu'il est ouvert"
        );
        assert_eq!(fermer(&mut l, h), NtStatus::SUCCESS);
        assert!(!d.join("~tmp1234.tmp").exists(), "supprimé à la fermeture");

        let h = ouvrir_avec(&mut l, "\\tmp", creer, true, true);
        assert_eq!(fermer(&mut l, h), NtStatus::SUCCESS);
        assert!(!d.join("tmp").exists(), "un dossier vide aussi");

        // Sans le droit de supprimer, l'option ne vaut rien ; ni sur la racine.
        let existant = CreateDisposition::FILE_OPEN;
        let h = ouvrir_avec(&mut l, "\\garde.txt", existant, false, false);
        assert_eq!(fermer(&mut l, h), NtStatus::SUCCESS);
        assert!(d.join("garde.txt").exists());
        let _ = std::fs::remove_file(d.join("garde.txt"));
        let h = ouvrir_avec(&mut l, "\\", existant, true, true);
        assert_eq!(fermer(&mut l, h), NtStatus::SUCCESS);
        assert!(d.exists(), "la racine partagée reste");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn supprimer_et_renommer_passent_par_set_information() {
        let d = bac("modifier");
        std::fs::write(d.join("un.txt"), b"1").unwrap();
        std::fs::write(d.join("deux.txt"), b"2").unwrap();
        std::fs::create_dir(d.join("plein")).unwrap();
        std::fs::write(d.join("plein").join("x"), b"").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();

        let (_, id, _) = ouvrir(
            &mut l,
            "\\un.txt",
            CreateDisposition::FILE_OPEN,
            false,
            true,
        );
        let collision = modifier(
            &mut l,
            id,
            FileInformationClass::Rename(FileRenameInformation {
                replace_if_exists: Boolean::False,
                file_name: "\\deux.txt".to_owned(),
            }),
        );
        assert_eq!(
            collision,
            NtStatus::OBJECT_NAME_COLLISION,
            "renommer vers un nom existant sans replace_if_exists refuse"
        );
        assert!(
            d.join("un.txt").exists(),
            "rien n'a bougé sans replace_if_exists"
        );
        assert_eq!(
            modifier(
                &mut l,
                id,
                FileInformationClass::Rename(FileRenameInformation {
                    replace_if_exists: Boolean::True,
                    file_name: "\\trois.txt".to_owned(),
                }),
            ),
            NtStatus::SUCCESS,
            "renommer avec replace_if_exists aboutit"
        );
        assert!(!d.join("un.txt").exists() && d.join("trois.txt").exists());
        modifier(
            &mut l,
            id,
            FileInformationClass::EndOfFile(FileEndOfFileInformation { end_of_file: 0 }),
        );
        assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
        assert_eq!(std::fs::metadata(d.join("trois.txt")).unwrap().len(), 0);

        let (_, id, _) = ouvrir(
            &mut l,
            "\\deux.txt",
            CreateDisposition::FILE_OPEN,
            false,
            true,
        );
        modifier(
            &mut l,
            id,
            FileInformationClass::Disposition(FileDispositionInformation { delete_pending: 1 }),
        );
        assert!(
            d.join("deux.txt").exists(),
            "la suppression attend la fermeture"
        );
        assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
        assert!(!d.join("deux.txt").exists());

        // Un dossier plein ne se supprime pas ; vidé, si.
        let (_, id, _) = ouvrir(&mut l, "\\plein", CreateDisposition::FILE_OPEN, true, false);
        assert_eq!(
            modifier(
                &mut l,
                id,
                FileInformationClass::Disposition(FileDispositionInformation { delete_pending: 1 }),
            ),
            NtStatus::DIRECTORY_NOT_EMPTY,
            "un dossier plein refuse la suppression"
        );
        assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
        assert!(
            d.join("plein").exists(),
            "DIRECTORY_NOT_EMPTY ne pose pas la suppression"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// MS-FSCC 2.4.4 : une allocation inférieure à la fin de fichier la ramène,
    /// une allocation supérieure n'agrandit rien (Windows la pose avant
    /// d'écrire).
    #[test]
    fn l_allocation_inferieure_tronque_mais_superieure_n_agrandit_pas() {
        let d = bac("allocation");
        std::fs::write(d.join("f.txt"), b"0123456789").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();

        let (_, id, _) = ouvrir(&mut l, "\\f.txt", CreateDisposition::FILE_OPEN, false, true);

        // Allocation supérieure à la fin de fichier : aucun agrandissement.
        modifier(
            &mut l,
            id,
            FileInformationClass::Allocation(FileAllocationInformation {
                allocation_size: 4096,
            }),
        );
        assert_eq!(
            std::fs::metadata(d.join("f.txt")).unwrap().len(),
            10,
            "une allocation plus grande que la fin de fichier n'agrandit pas"
        );

        // Allocation inférieure à la fin de fichier : elle la ramène.
        modifier(
            &mut l,
            id,
            FileInformationClass::Allocation(FileAllocationInformation { allocation_size: 4 }),
        );
        assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
        assert_eq!(
            std::fs::metadata(d.join("f.txt")).unwrap().len(),
            4,
            "une allocation plus petite que la fin de fichier tronque le contenu"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Le volume se présente comme un disque distant NTFS avec de la place.
    #[test]
    fn le_volume_se_presente_en_ntfs_distant() {
        let d = bac("volume");
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (_, id, _) = ouvrir(&mut l, "\\", CreateDisposition::FILE_OPEN, true, false);
        let demande = |niveau| {
            ServerDriveIoRequest::ServerDriveQueryVolumeInformationRequest(
                ServerDriveQueryVolumeInformationRequest {
                    device_io_request: io(id, 9, MajorFunction::QueryVolumeInformation),
                    fs_info_class_lvl: niveau,
                },
            )
        };
        assert!(matches!(
            l.traiter(demande(
                FileSystemInformationClassLevel::FILE_FS_VOLUME_INFORMATION
            ))
            .pop(),
            Some(RdpdrPdu::ClientDriveQueryVolumeInformationResponse(_))
        ));
        assert!(matches!(
            l.traiter(demande(
                FileSystemInformationClassLevel::FILE_FS_ATTRIBUTE_INFORMATION
            ))
            .pop(),
            Some(RdpdrPdu::ClientDriveQueryVolumeInformationResponse(_))
        ));
        let espace = espace_disque(&d);
        assert!(espace.total_unites > 0 && espace.octets_par_secteur == 512);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Le gestionnaire du canal ne répond jamais dans l'appel : la réponse
    /// vient du fil, avec le bon `completion_id`.
    #[test]
    fn le_gestionnaire_repond_par_le_fil_et_non_dans_l_appel() {
        let d = bac("fil");
        std::fs::write(d.join("f"), b"contenu").unwrap();
        let (tx, mut rx) = canal_des_reponses();
        let mut backend = demarrer(&d, tx).unwrap();
        let immediat = backend
            .handle_drive_io_request(demande_creation(
                "\\f",
                CreateDisposition::FILE_OPEN,
                false,
                false,
            ))
            .unwrap();
        assert!(immediat.is_empty());
        let reponse = rx.blocking_recv().expect("une réponse par le fil");
        match reponse {
            RdpdrPdu::DeviceCreateResponse(c) => {
                assert_eq!(c.device_io_reply.completion_id, 1);
                assert_eq!(c.device_io_reply.io_status, NtStatus::SUCCESS);
                assert_ne!(c.file_id, 0);
            }
            _ => panic!("une réponse de création"),
        }
        assert!(
            Lecteur::nouveau(&d.join("absent")).is_err(),
            "une racine absente est refusée"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Une FIFO dans le dossier partagé ne doit pas figer le fil du lecteur :
    /// `open(O_RDONLY)` attendrait un écrivain. L'ouverture tourne sur un fil à
    /// part avec un délai, et doit rendre `ACCESS_DENIED`.
    #[cfg(unix)]
    #[test]
    fn une_fifo_dans_le_dossier_partage_ne_bloque_pas_le_lecteur() {
        use std::os::unix::ffi::OsStrExt as _;
        use std::os::unix::fs::FileTypeExt as _;
        let d = bac("fifo");
        let tube = d.join("essai.pipe");
        let nom = std::ffi::CString::new(tube.as_os_str().as_bytes()).unwrap();
        // SAFETY: nom est une CString vivante pour l'appel (chemin terminé par
        // NUL, sans NUL intérieur) ; mkfifo ne conserve pas le pointeur.
        let cree = unsafe { libc::mkfifo(nom.as_ptr(), 0o644) };
        assert_eq!(cree, 0, "création de la FIFO");
        assert!(
            std::fs::symlink_metadata(&tube)
                .unwrap()
                .file_type()
                .is_fifo(),
            "c'est bien une FIFO"
        );

        // Cinq secondes : si `open` attend un écrivain, `recv_timeout` expire.
        let d_fil = d.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut l = Lecteur::nouveau(&d_fil).unwrap();
            let r = ouvrir(
                &mut l,
                "\\essai.pipe",
                CreateDisposition::FILE_OPEN,
                false,
                false,
            );
            let _ = tx.send(r);
        });
        match rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok((s, id, _)) => {
                assert_eq!(s, NtStatus::ACCESS_DENIED, "une FIFO se refuse");
                assert_eq!(id, 0, "aucun descripteur ouvert");
            }
            Err(_) => panic!("ouvrir a bloqué sur la FIFO : le fil du lecteur est figé"),
        }

        // Elle ne figure pas non plus dans l'énumération, comme dans une offre.
        let mut l = Lecteur::nouveau(&d).unwrap();
        std::fs::write(d.join("clair.txt"), b"ok").unwrap();
        let (_, id, _) = ouvrir(&mut l, "\\", CreateDisposition::FILE_OPEN, true, false);
        let mut noms = vec![enumerer(&mut l, id, "\\*", true).unwrap()];
        while let Ok(n) = enumerer(&mut l, id, "\\*", false) {
            noms.push(n);
        }
        assert!(
            !noms.contains(&"essai.pipe".to_owned()),
            "la FIFO n'est pas exposée : {noms:?}"
        );
        assert!(noms.contains(&"clair.txt".to_owned()), "le régulier l'est");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Motifs DOS : `*` et `?`, casse ignorée.
    #[test]
    fn le_motif_dos_ignore_la_casse() {
        assert!(correspond("*", "n'importe"));
        assert!(correspond("*.TXT", "notes.txt"));
        assert!(!correspond("*.txt", "notes.md"));
        assert!(correspond("n?tes.*", "Notes.md"));
        assert!(correspond("*", ".."));
        assert!(!correspond("a*", ".."));
        assert!(correspond("", ""));
        // Plusieurs étoiles concordantes doivent toujours passer.
        assert!(correspond("a**b", "axyzb"));
        assert!(correspond("**", "n'importe"));
    }

    /// Un fichier dont le nom commence par `*` (permis ailleurs que sous
    /// Windows) reste dans l'énumération : l'étoile du motif n'est pas prise
    /// pour celle du nom.
    #[test]
    fn une_etoile_dans_le_nom_ne_consomme_pas_celle_du_motif() {
        assert!(correspond("*", "*notes.txt"));
        assert!(correspond("*.txt", "*notes.txt"));
        assert!(correspond("*", "a*b"));
        assert!(correspond("a*b", "a*xb"));
        assert!(!correspond("*.md", "*notes.txt"));
    }

    /// Un motif à plusieurs étoiles suivi d'un littéral absent (`********z`)
    /// doit rendre `false` aussitôt, sans retour arrière exponentiel. Évalué
    /// sur un fil à part avec un délai.
    #[test]
    fn un_motif_multi_etoiles_non_concordant_ne_fige_pas_le_lecteur() {
        let nom = "a".repeat(120);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // Huit étoiles : C(128, 8) ≈ 1,4·10¹² appels en récursion naïve.
            let _ = tx.send(correspond("********z", &nom));
        });
        match rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(r) => assert!(!r, "le littéral z absent : aucune correspondance"),
            Err(_) => panic!("`correspond` s'est figé : retour arrière exponentiel du motif"),
        }
    }

    /// Les dates passent en heure Windows ; la taille allouée s'arrondit au bloc.
    #[test]
    fn dates_et_tailles_sont_traduites() {
        let epoch = heure_windows(Ok(std::time::UNIX_EPOCH));
        assert_eq!(epoch, 116_444_736_000_000_000);
        assert_eq!(heure_windows(Err(std::io::Error::other("sans date"))), 0);
        let d = bac("dates");
        std::fs::write(d.join("f"), vec![0u8; 5000]).unwrap();
        let m = Metadata::from_just_metadata(std::fs::metadata(d.join("f")).unwrap());
        assert_eq!(taille(&m), 5000);
        assert_eq!(allocation(&m), 8192);
        assert!(creation(&m) > epoch && modification(&m) > epoch);
        assert!(attributs(&m, "f").contains(FileAttributes::FILE_ATTRIBUTE_ARCHIVE));
        assert!(attributs(&m, ".cache").contains(FileAttributes::FILE_ATTRIBUTE_HIDDEN));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Le nombre de fichiers et dossiers ouverts est borné (`OUVERTS_MAX`).
    /// Des dossiers ici : ils comptent sans prendre de descripteur, ce qui
    /// garde ce test sans effet sur ses voisins.
    #[test]
    fn le_lecteur_refuse_la_cinq_cent_treizieme_ouverture_sans_fermeture() {
        let d = bac("ouverts-max");
        std::fs::create_dir(d.join("sous")).unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        for n in 0..OUVERTS_MAX {
            let (s, id, _) = ouvrir(&mut l, "\\sous", CreateDisposition::FILE_OPEN, true, false);
            assert_eq!(s, NtStatus::SUCCESS, "ouverture {n}");
            assert_ne!(id, 0);
        }
        let (s, id, _) = ouvrir(&mut l, "\\sous", CreateDisposition::FILE_OPEN, true, false);
        assert_eq!(s, NtStatus::from(STATUS_TOO_MANY_OPENED_FILES));
        assert_eq!(id, 0, "un échec ne donne pas d'identifiant");
        assert_eq!(l.ouverts.len(), OUVERTS_MAX);
        // Une fermeture rend une place.
        let premier = *l.ouverts.keys().next().unwrap();
        assert_eq!(fermer(&mut l, premier), NtStatus::SUCCESS);
        let (s, _, _) = ouvrir(&mut l, "\\sous", CreateDisposition::FILE_OPEN, true, false);
        assert_eq!(s, NtStatus::SUCCESS);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Une liste épuisée ne retient plus rien, sans attendre la fermeture du
    /// dossier.
    #[test]
    fn l_instantane_d_enumeration_est_libere_a_la_fin() {
        let d = bac("instantane");
        for n in ["a", "b", "c"] {
            std::fs::write(d.join(n), b"x").unwrap();
        }
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (s, id, _) = ouvrir(&mut l, "\\", CreateDisposition::FILE_OPEN, true, false);
        assert_eq!(s, NtStatus::SUCCESS);
        let mut vus = vec![enumerer(&mut l, id, "\\*", true).unwrap()];
        loop {
            match enumerer(&mut l, id, "\\*", false) {
                Ok(n) => vus.push(n),
                Err(s) => {
                    assert_eq!(s, NtStatus::NO_MORE_FILES);
                    break;
                }
            }
        }
        assert!(vus.iter().any(|n| n == "c"), "{vus:?}");
        assert!(
            l.ouverts[&id].enumeration.is_none(),
            "la lecture du dossier survit à la fin de la liste"
        );
        // Une requête de plus reste une fin de liste.
        assert_eq!(
            enumerer(&mut l, id, "\\*", false),
            Err(NtStatus::NO_MORE_FILES)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Entrées d'énumération que le lecteur garde en mémoire pour `id`.
    fn entrees_retenues(l: &Lecteur, id: u32) -> usize {
        l.ouverts[&id]
            .enumeration
            .as_ref()
            .map_or(0, |e| e.speciaux.len())
    }

    /// `IRP_MN_QUERY_DIRECTORY` se sert en flux : le lecteur ne retient jamais
    /// plus que `.` et `..` en attente, et chaque entrée sort une seule fois.
    #[test]
    fn l_enumeration_d_un_grand_dossier_ne_retient_pas_tout_le_dossier() {
        const N: usize = 3000;
        let d = bac("grand-dossier");
        for n in 0..N {
            std::fs::write(d.join(format!("f{n:05}")), b"").unwrap();
        }
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (s, id, _) = ouvrir(&mut l, "\\", CreateDisposition::FILE_OPEN, true, false);
        assert_eq!(s, NtStatus::SUCCESS);
        let mut vus = std::collections::HashSet::new();
        vus.insert(enumerer(&mut l, id, "\\*", true).unwrap());
        let mut pic = entrees_retenues(&l, id);
        loop {
            match enumerer(&mut l, id, "\\*", false) {
                Ok(n) => assert!(vus.insert(n.clone()), "{n} sort deux fois"),
                Err(s) => {
                    assert_eq!(s, NtStatus::NO_MORE_FILES);
                    break;
                }
            }
            pic = pic.max(entrees_retenues(&l, id));
        }
        assert!(pic <= 2, "le lecteur a retenu {pic} entrées d'un coup");
        assert_eq!(vus.len(), N + 2, "chaque entrée, plus . et ..");
        assert!(vus.contains(".") && vus.contains(".."));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un dossier supprimé au milieu d'une énumération disparaît quand même :
    /// la lecture est lâchée avant la suppression, ce que Windows exige. Ce
    /// test ne peut échouer que sous Windows.
    #[test]
    fn un_dossier_supprime_en_cours_d_enumeration_disparait_sous_windows() {
        let d = bac("enumeration-supprimee");
        std::fs::create_dir(d.join("vide")).unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (s, id, _) = ouvrir(&mut l, "\\vide", CreateDisposition::FILE_OPEN, true, true);
        assert_eq!(s, NtStatus::SUCCESS);
        assert_eq!(enumerer(&mut l, id, "\\*", true).unwrap(), ".");
        assert!(l.ouverts[&id].enumeration.is_some(), "énumération en cours");
        assert_eq!(
            modifier(
                &mut l,
                id,
                FileInformationClass::Disposition(FileDispositionInformation { delete_pending: 1 }),
            ),
            NtStatus::SUCCESS
        );
        assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
        assert!(
            !d.join("vide").exists(),
            "le dossier survit à sa suppression"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Noms réservés de Windows (`CON`, `aux.txt`, `COM1`) et noms finissant
    /// par un point ou une espace sont refusés : sous le préfixe `\\?\`, ils
    /// deviendraient des fichiers NTFS que l'Explorateur ne sait pas supprimer.
    #[test]
    fn un_nom_reserve_windows_ou_a_fin_blanche_est_refuse_par_le_lecteur() {
        let d = bac("reserves");
        let l = Lecteur::nouveau(&d).unwrap();
        for p in [
            "\\CON",
            "\\aux.txt",
            "\\nom.",
            "\\nom ",
            "\\CON ",
            "\\com1.log",
            "\\LPT9",
        ] {
            assert!(l.resoudre(p).is_err(), "{p:?} accepté");
        }
        // Un nom qui commence comme un périphérique n'en est pas un.
        assert!(l.resoudre("\\console.txt").is_ok());
        assert!(l.resoudre("\\nom.txt").is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Une fin de fichier au-delà de l'espace libre est refusée. Quatre
    /// tébioctets : plus que l'espace libre d'un poste de test, moins que la
    /// taille maximale d'un fichier ext4, pour que ce soit la borne qui refuse.
    #[test]
    fn une_fin_de_fichier_au_dela_de_l_espace_libre_est_refusee() {
        let d = bac("fin-de-fichier");
        std::fs::write(d.join("f"), b"contenu").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (s, id, _) = ouvrir(&mut l, "\\f", CreateDisposition::FILE_OPEN, false, true);
        assert_eq!(s, NtStatus::SUCCESS);
        let demesure: i64 = 1 << 42;
        let s = modifier(
            &mut l,
            id,
            FileInformationClass::EndOfFile(FileEndOfFileInformation {
                end_of_file: demesure,
            }),
        );
        assert_ne!(s, NtStatus::SUCCESS, "fin de fichier démesurée acceptée");
        assert_eq!(std::fs::metadata(d.join("f")).unwrap().len(), 7);
        let (s, n) = ecrire(&mut l, id, 1 << 42, b"x");
        assert_ne!(s, NtStatus::SUCCESS, "écriture à 4 Tio acceptée");
        assert_eq!(n, 0);
        assert_eq!(std::fs::metadata(d.join("f")).unwrap().len(), 7);
        // Contrôle : ce qui tient dans l'espace libre passe toujours.
        let s = modifier(
            &mut l,
            id,
            FileInformationClass::EndOfFile(FileEndOfFileInformation { end_of_file: 4096 }),
        );
        assert_eq!(s, NtStatus::SUCCESS);
        assert_eq!(std::fs::metadata(d.join("f")).unwrap().len(), 4096);
        assert_eq!(ecrire(&mut l, id, 8192, b"x"), (NtStatus::SUCCESS, 1));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Le motif d'énumération est borné à `MOTIF_MAX` : un motif de 16 Mio sur
    /// un grand dossier occuperait le fil du lecteur des heures.
    #[test]
    fn un_motif_demesure_est_refuse_avant_l_enumeration() {
        let d = bac("motif");
        std::fs::write(d.join("f"), b"x").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (_, id, _) = ouvrir(&mut l, "\\", CreateDisposition::FILE_OPEN, true, false);
        let motif = format!("\\{}", "a".repeat(10_000));
        assert_eq!(
            enumerer(&mut l, id, &motif, true),
            Err(NtStatus::from(STATUS_OBJECT_NAME_INVALID))
        );
        // 260 caractères, la limite historique d'un chemin Windows, passent.
        let motif = format!("\\f{}", "*".repeat(259));
        assert_eq!(enumerer(&mut l, id, &motif, true), Ok("f".to_owned()));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// La racine partagée, même vide, ne se supprime ni ne se renomme : le
    /// serveur ne peut pas retirer le dossier même qu'on lui prête.
    #[test]
    fn la_racine_partagee_ne_se_supprime_pas() {
        let d = bac("racine");
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (s, id, _) = ouvrir(&mut l, "\\", CreateDisposition::FILE_OPEN, true, false);
        assert_eq!(s, NtStatus::SUCCESS);
        assert_eq!(
            modifier(
                &mut l,
                id,
                FileInformationClass::Disposition(FileDispositionInformation { delete_pending: 1 }),
            ),
            NtStatus::ACCESS_DENIED
        );
        assert_eq!(
            modifier(
                &mut l,
                id,
                FileInformationClass::Rename(FileRenameInformation {
                    replace_if_exists: Boolean::True,
                    file_name: "\\ailleurs".to_owned(),
                }),
            ),
            NtStatus::ACCESS_DENIED
        );
        assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
        assert!(d.is_dir(), "la racine partagée a disparu");
        assert!(!d.join("ailleurs").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// La file des réponses est bornée : face à un serveur qui enchaîne les
    /// lectures de 4 Mio sans lire son socket, le fil s'arrête et la mémoire en
    /// vol plafonne à quelques réponses.
    #[test]
    fn un_serveur_qui_ne_lit_plus_ne_fait_pas_enfler_le_lecteur() {
        let d = bac("contre-pression");
        std::fs::write(d.join("gros"), vec![7u8; LECTURE_MAX as usize]).unwrap();
        let (tx, mut rx) = canal_des_reponses();
        let mut backend = demarrer(&d, tx).unwrap();
        backend
            .handle_drive_io_request(demande_creation(
                "\\gros",
                CreateDisposition::FILE_OPEN,
                false,
                false,
            ))
            .unwrap();
        let Some(RdpdrPdu::DeviceCreateResponse(c)) = rx.blocking_recv() else {
            panic!("une réponse de création")
        };
        for _ in 0..30 {
            backend
                .handle_drive_io_request(ServerDriveIoRequest::DeviceReadRequest(
                    DeviceReadRequest {
                        device_io_request: io(c.file_id, 3, MajorFunction::Read),
                        length: LECTURE_MAX,
                        offset: 0,
                    },
                ))
                .unwrap();
        }
        // On attend que le fil ait rempli ce qu'il peut, puis on vérifie qu'il
        // s'est arrêté là : personne ne lit la file, comme un serveur muet.
        let debut = std::time::Instant::now();
        while rx.len() < REPONSES_EN_VOL && debut.elapsed() < std::time::Duration::from_secs(10) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(
            rx.len() <= REPONSES_EN_VOL,
            "{} réponses de 4 Mio empilées sans lecteur",
            rx.len()
        );
        drop(rx);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// La résolution du dossier partagé a un délai : un montage réseau mort,
    /// simulé ici par une résolution qui dort, ne fige pas la connexion.
    #[test]
    fn un_dossier_partage_injoignable_est_signale_en_temps_borne() {
        fn montage_mort(_: &Path) -> anyhow::Result<PathBuf> {
            std::thread::sleep(std::time::Duration::from_secs(3));
            Ok(PathBuf::from("/"))
        }
        let debut = std::time::Instant::now();
        let issue = racine_resolue(
            Path::new("/mnt/partage"),
            std::time::Duration::from_millis(100),
            montage_mort,
        );
        assert!(
            debut.elapsed() < std::time::Duration::from_secs(2),
            "attendu {:?}",
            debut.elapsed()
        );
        let Err(e) = issue else {
            panic!("un dossier injoignable a été accepté")
        };
        let m = format!("{e:#}");
        assert!(
            m.contains("injoignable") && m.contains("/mnt/partage"),
            "{m}"
        );
    }

    fn renommer(l: &mut Lecteur, file_id: u32, vers: &str, remplacer: bool) -> NtStatus {
        modifier(
            l,
            file_id,
            FileInformationClass::Rename(FileRenameInformation {
                replace_if_exists: if remplacer {
                    Boolean::True
                } else {
                    Boolean::False
                },
                file_name: vers.to_owned(),
            }),
        )
    }

    fn supprimer_a_la_fermeture(l: &mut Lecteur, file_id: u32) -> NtStatus {
        modifier(
            l,
            file_id,
            FileInformationClass::Disposition(FileDispositionInformation { delete_pending: 1 }),
        )
    }

    /// Tous les noms d'une énumération, jusqu'à la fin ou au premier refus.
    #[cfg(not(windows))]
    fn tous_les_noms(l: &mut Lecteur, file_id: u32) -> Vec<String> {
        let mut noms = Vec::new();
        let mut initial = true;
        while let Ok(n) = enumerer(l, file_id, "\\*", initial) {
            noms.push(n);
            initial = false;
            assert!(noms.len() < 1000, "énumération sans fin");
        }
        noms
    }

    /// Un dossier témoin hors de la racine, qu'aucune opération ne doit
    /// atteindre, et la racine partagée qui contient un lien vers lui dans un
    /// sous-dossier.
    #[cfg(unix)]
    fn racine_avec_un_lien_vers_un_temoin(nom: &str) -> (PathBuf, PathBuf) {
        let d = bac(nom);
        let racine = d.join("partage");
        let temoin = d.join("temoin");
        std::fs::create_dir_all(racine.join("p")).unwrap();
        std::fs::create_dir_all(&temoin).unwrap();
        std::fs::write(temoin.join("secret.txt"), b"secret").unwrap();
        std::fs::write(temoin.join("autre.txt"), b"autre").unwrap();
        std::os::unix::fs::symlink(&temoin, racine.join("p").join("lien")).unwrap();
        (racine, temoin)
    }

    /// Le témoin n'a pas bougé : mêmes fichiers, même contenu, mêmes droits.
    #[cfg(unix)]
    fn temoin_intact(temoin: &Path) {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            std::fs::read(temoin.join("secret.txt")).ok().as_deref(),
            Some(&b"secret"[..]),
            "le fichier témoin hors de la racine a été supprimé ou déplacé"
        );
        let mode = std::fs::metadata(temoin.join("secret.txt"))
            .unwrap()
            .permissions()
            .mode();
        assert_ne!(mode & 0o200, 0, "les droits du témoin ont changé");
        assert!(temoin.join("autre.txt").exists());
    }

    /// Une poignée dont un dossier parent est renommé par le serveur ne doit
    /// jamais agir hors de la racine, même si son ancien chemin désigne
    /// désormais un lien vers l'extérieur.
    #[cfg(unix)]
    #[test]
    fn une_poignee_dont_le_parent_est_renomme_ne_sort_pas_de_la_racine() {
        let (racine, temoin) = racine_avec_un_lien_vers_un_temoin("parent-renomme");
        let mut l = Lecteur::nouveau(&racine).unwrap();
        let (_, h1, _) = ouvrir(&mut l, "\\q", CreateDisposition::FILE_CREATE, true, false);
        let (_, h2, _) = ouvrir(
            &mut l,
            "\\q\\lien",
            CreateDisposition::FILE_CREATE,
            true,
            false,
        );
        let (_, h4, _) = ouvrir(
            &mut l,
            "\\q\\lien\\secret.txt",
            CreateDisposition::FILE_CREATE,
            false,
            true,
        );
        assert!(h1 != 0 && h2 != 0 && h4 != 0);

        // Le serveur tente de substituer `p` (qui porte le lien) à `q`.
        let _ = renommer(&mut l, h1, "\\q2", false);
        let (_, h3, _) = ouvrir(&mut l, "\\p", CreateDisposition::FILE_OPEN, true, false);
        let _ = renommer(&mut l, h3, "\\q", false);

        let noms = tous_les_noms(&mut l, h2);
        assert!(
            !noms.iter().any(|n| n == "autre.txt"),
            "l'énumération a listé le témoin : {noms:?}"
        );
        let b = FileBasicInformation {
            creation_time: 0,
            last_access_time: 0,
            last_write_time: 0,
            change_time: 0,
            file_attributes: FileAttributes::FILE_ATTRIBUTE_READONLY,
        };
        let _ = modifier(&mut l, h4, FileInformationClass::Basic(b));
        let _ = renommer(&mut l, h4, "\\vol.txt", true);
        let _ = supprimer_a_la_fermeture(&mut l, h4);
        let _ = fermer(&mut l, h4);
        temoin_intact(&temoin);
        let _ = std::fs::remove_dir_all(racine.parent().unwrap());
    }

    /// Même substitution faite par un autre processus du poste : le serveur
    /// ne la commande pas, mais ses poignées restent confinées à la racine.
    #[cfg(unix)]
    #[test]
    fn une_poignee_perimee_par_un_renommage_local_reste_dans_la_racine() {
        let (racine, temoin) = racine_avec_un_lien_vers_un_temoin("renommage-local");
        let mut l = Lecteur::nouveau(&racine).unwrap();
        let (_, h1, _) = ouvrir(&mut l, "\\q", CreateDisposition::FILE_CREATE, true, false);
        let (_, h2, _) = ouvrir(
            &mut l,
            "\\q\\lien",
            CreateDisposition::FILE_CREATE,
            true,
            false,
        );
        let (_, h4, _) = ouvrir(
            &mut l,
            "\\q\\lien\\secret.txt",
            CreateDisposition::FILE_CREATE,
            false,
            true,
        );
        assert!(h1 != 0 && h2 != 0 && h4 != 0);
        std::fs::rename(racine.join("q"), racine.join("q2")).unwrap();
        std::fs::rename(racine.join("p"), racine.join("q")).unwrap();

        let noms = tous_les_noms(&mut l, h2);
        assert!(
            !noms.iter().any(|n| n == "autre.txt"),
            "l'énumération a listé le témoin : {noms:?}"
        );
        let b = FileBasicInformation {
            creation_time: 0,
            last_access_time: 0,
            last_write_time: 0,
            change_time: 0,
            file_attributes: FileAttributes::FILE_ATTRIBUTE_READONLY,
        };
        let _ = modifier(&mut l, h4, FileInformationClass::Basic(b));
        temoin_intact(&temoin);
        assert_ne!(renommer(&mut l, h4, "\\vol.txt", true), NtStatus::SUCCESS);
        temoin_intact(&temoin);
        let _ = supprimer_a_la_fermeture(&mut l, h4);
        let _ = fermer(&mut l, h4);
        temoin_intact(&temoin);
        let _ = std::fs::remove_dir_all(racine.parent().unwrap());
    }

    /// Renommer un dossier fait suivre les poignées ouvertes en dessous : elles
    /// désignent toujours ce qu'elles ont ouvert, pas ce qui prend l'ancien nom.
    /// Sous Windows, le système refuse de renommer un dossier dont un fichier
    /// est ouvert : le renommage échoue, et rien ne sort de la racine.
    #[cfg(not(windows))]
    #[test]
    fn renommer_un_dossier_fait_suivre_les_poignees_ouvertes_en_dessous() {
        let d = bac("dossier-tenu");
        std::fs::create_dir(d.join("a")).unwrap();
        std::fs::write(d.join("a").join("f.txt"), b"f").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (_, ha, _) = ouvrir(&mut l, "\\a", CreateDisposition::FILE_OPEN, true, false);
        let (_, hf, _) = ouvrir(
            &mut l,
            "\\a\\f.txt",
            CreateDisposition::FILE_OPEN,
            false,
            false,
        );
        assert_eq!(renommer(&mut l, ha, "\\b", false), NtStatus::SUCCESS);
        // Un nouveau `a\f.txt` prend l'ancien nom.
        std::fs::create_dir(d.join("a")).unwrap();
        std::fs::write(d.join("a").join("f.txt"), b"nouveau").unwrap();
        assert_eq!(supprimer_a_la_fermeture(&mut l, hf), NtStatus::SUCCESS);
        assert_eq!(fermer(&mut l, hf), NtStatus::SUCCESS);
        assert!(
            !d.join("b").join("f.txt").exists(),
            "le fichier ouvert est supprimé"
        );
        assert_eq!(
            std::fs::read(d.join("a").join("f.txt")).unwrap(),
            b"nouveau",
            "le nouveau venu sous l'ancien nom n'est pas touché"
        );
        assert_eq!(tous_les_noms(&mut l, ha), vec![".", ".."]);
        assert_eq!(fermer(&mut l, ha), NtStatus::SUCCESS);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Une poignée dont le nom a été supprimé par une autre ne touche pas
    /// l'objet créé ensuite sous ce nom ; remplacer un fichier tenu ouvert par
    /// une autre poignée est refusé.
    #[test]
    fn une_poignee_ne_suit_pas_son_nom_vers_un_autre_objet() {
        let d = bac("poignee-perimee");
        std::fs::write(d.join("x.txt"), b"x").unwrap();
        std::fs::write(d.join("y.txt"), b"y").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let ouvrir_x =
            |l: &mut Lecteur| ouvrir(l, "\\x.txt", CreateDisposition::FILE_OPEN, false, true).1;
        let h1 = ouvrir_x(&mut l);
        let h2 = ouvrir_x(&mut l);
        let (_, hy, _) = ouvrir(&mut l, "\\y.txt", CreateDisposition::FILE_OPEN, false, true);
        assert_eq!(
            renommer(&mut l, hy, "\\x.txt", true),
            NtStatus::ACCESS_DENIED,
            "x.txt est tenu par deux autres poignées"
        );
        assert!(d.join("y.txt").exists());
        assert_eq!(supprimer_a_la_fermeture(&mut l, h1), NtStatus::SUCCESS);
        assert_eq!(fermer(&mut l, h1), NtStatus::SUCCESS);
        assert!(!d.join("x.txt").exists());
        std::fs::write(d.join("x.txt"), b"nouveau").unwrap();
        assert_ne!(supprimer_a_la_fermeture(&mut l, h2), NtStatus::SUCCESS);
        assert_ne!(renommer(&mut l, h2, "\\z.txt", true), NtStatus::SUCCESS);
        assert_eq!(fermer(&mut l, h2), NtStatus::SUCCESS);
        assert_eq!(std::fs::read(d.join("x.txt")).unwrap(), b"nouveau");
        assert_eq!(fermer(&mut l, hy), NtStatus::SUCCESS);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// La destination d'un renommage vient du serveur : elle est jugée comme
    /// un chemin d'ouverture, et rien ne bouge quand elle sort de la racine.
    #[test]
    fn renommer_vers_l_exterieur_de_la_racine_est_refuse() {
        let base = bac("renommer-dehors");
        let d = base.join("partage");
        let dehors = base.join("dehors");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::create_dir_all(&dehors).unwrap();
        std::fs::write(d.join("source.txt"), b"s").unwrap();
        std::fs::create_dir(d.join("a")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&dehors, d.join("lien")).unwrap();
            std::fs::write(dehors.join("cible.txt"), b"c").unwrap();
            std::os::unix::fs::symlink(dehors.join("cible.txt"), d.join("lienfichier")).unwrap();
        }
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (_, id, _) = ouvrir(
            &mut l,
            "\\source.txt",
            CreateDisposition::FILE_OPEN,
            false,
            true,
        );
        let mut destinations = vec!["\\..\\x", "\\a\\..\\..\\x", "\\C:x", "\\..\\dehors\\x"];
        if cfg!(unix) {
            destinations.extend(["\\lien\\x", "\\lienfichier"]);
        }
        for vers in destinations {
            assert_ne!(
                renommer(&mut l, id, vers, true),
                NtStatus::SUCCESS,
                "{vers}"
            );
            assert!(d.join("source.txt").exists(), "{vers} : la source a bougé");
        }
        assert!(std::fs::read_dir(&dehors)
            .unwrap()
            .filter_map(Result::ok)
            .all(|e| e.file_name() == "cible.txt"));
        assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Fil du lecteur bloqué (personne ne lit ses réponses), le serveur
    /// enchaîne les écritures de 1 Mio : la file des requêtes ne dépasse pas
    /// sa borne, la session est refusée avant.
    #[test]
    fn un_serveur_qui_inonde_de_requetes_ne_fait_pas_enfler_la_file() {
        let d = bac("inondation");
        let (tx, rx) = canal_des_reponses();
        let mut backend = demarrer(&d, tx).unwrap();
        let mut acceptees = 0usize;
        let mut refusee = false;
        for i in 0..200u32 {
            let req = ServerDriveIoRequest::DeviceWriteRequest(DeviceWriteRequest {
                device_io_request: io(1, i, MajorFunction::Write),
                offset: 0,
                write_data: vec![0u8; 1 << 20],
            });
            if backend.handle_drive_io_request(req).is_err() {
                refusee = true;
                break;
            }
            acceptees += 1;
        }
        assert!(
            refusee,
            "{acceptees} écritures de 1 Mio mises en file sans borne"
        );
        // Le fil en a traité quelques-unes avant de bloquer sur ses réponses.
        assert!(
            acceptees <= (OCTETS_EN_ATTENTE_MAX >> 20) + REPONSES_EN_VOL + 2,
            "{acceptees} acceptées"
        );
        drop(rx);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `READONLY` posé sur un dossier, racine comprise, ne retire pas
    /// l'écriture : sous Windows l'attribut n'empêche pas d'y créer, sous Unix
    /// le poste ne pourrait plus rien y écrire.
    #[cfg(unix)]
    #[test]
    fn la_lecture_seule_sur_un_dossier_ne_change_pas_ses_droits() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = bac("dossier-lecture-seule");
        std::fs::create_dir(d.join("sous")).unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        for chemin in ["\\", "\\sous"] {
            let (s, id, _) = ouvrir(&mut l, chemin, CreateDisposition::FILE_OPEN, true, false);
            assert_eq!(s, NtStatus::SUCCESS);
            let b = FileBasicInformation {
                creation_time: 0,
                last_access_time: 0,
                last_write_time: 0,
                change_time: 0,
                file_attributes: FileAttributes::FILE_ATTRIBUTE_READONLY
                    | FileAttributes::FILE_ATTRIBUTE_DIRECTORY,
            };
            assert_eq!(
                modifier(&mut l, id, FileInformationClass::Basic(b)),
                NtStatus::SUCCESS
            );
            assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
        }
        for dossier in [d.clone(), d.join("sous")] {
            let mode = std::fs::metadata(&dossier).unwrap().permissions().mode();
            assert_ne!(
                mode & 0o200,
                0,
                "{} est passé en lecture seule",
                dossier.display()
            );
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un gestionnaire sans fil derrière lui, avec `requetes` requêtes et
    /// `octets` octets d'écriture déjà en attente : les bornes de la file se
    /// jugent ainsi à l'unité près, sans dépendre de la vitesse du disque.
    fn gestionnaire_charge(
        requetes: usize,
        octets: usize,
    ) -> (
        DisqueBackend,
        std::sync::mpsc::Receiver<ServerDriveIoRequest>,
    ) {
        use std::sync::atomic::Ordering;
        let (tx, rx) = std::sync::mpsc::channel();
        let attente = std::sync::Arc::new(EnAttente::default());
        attente.requetes.store(requetes, Ordering::Release);
        attente.octets.store(octets, Ordering::Release);
        (DisqueBackend { tx, attente }, rx)
    }

    fn demande_ecriture(octets: usize) -> ServerDriveIoRequest {
        ServerDriveIoRequest::DeviceWriteRequest(DeviceWriteRequest {
            device_io_request: io(1, 4, MajorFunction::Write),
            offset: 0,
            write_data: vec![0u8; octets],
        })
    }

    /// La file des requêtes accepte tout jusqu'à ses bornes, et rien au-delà :
    /// trop basse, une copie ordinaire fermerait la session ; trop haute, un
    /// serveur hostile ferait enfler la mémoire. Une requête refusée n'est ni
    /// comptée ni confiée au fil.
    #[test]
    fn la_file_des_requetes_tient_jusqu_a_sa_borne_et_pas_au_dela() {
        use std::sync::atomic::Ordering;
        // Une écriture ordinaire sur une file vide passe, et elle est comptée.
        let (mut g, rx) = gestionnaire_charge(0, 0);
        assert!(g.handle_drive_io_request(demande_ecriture(1 << 20)).is_ok());
        assert_eq!(g.attente.requetes.load(Ordering::Acquire), 1);
        assert_eq!(g.attente.octets.load(Ordering::Acquire), 1 << 20);
        assert_eq!(rx.try_iter().count(), 1, "la requête est confiée au fil");

        // Octets : pile à la borne c'est accepté, un octet de plus est refusé.
        let (mut g, rx) = gestionnaire_charge(0, OCTETS_EN_ATTENTE_MAX.saturating_sub(10));
        assert!(
            g.handle_drive_io_request(demande_ecriture(10)).is_ok(),
            "une écriture qui atteint la borne sans la dépasser"
        );
        assert_eq!(
            g.attente.octets.load(Ordering::Acquire),
            OCTETS_EN_ATTENTE_MAX
        );
        assert!(
            g.handle_drive_io_request(demande_ecriture(1)).is_err(),
            "un octet au-delà de la borne"
        );
        assert_eq!(
            g.attente.octets.load(Ordering::Acquire),
            OCTETS_EN_ATTENTE_MAX,
            "une requête refusée n'est pas comptée"
        );
        assert_eq!(g.attente.requetes.load(Ordering::Acquire), 1);
        assert_eq!(rx.try_iter().count(), 1, "seule la requête acceptée part");

        // Requêtes : la dernière place est donnée, la suivante refusée.
        let (mut g, rx) = gestionnaire_charge(REQUETES_EN_ATTENTE_MAX - 1, 0);
        assert!(g.handle_drive_io_request(demande_ecriture(0)).is_ok());
        assert!(g.handle_drive_io_request(demande_ecriture(0)).is_err());
        assert_eq!(
            g.attente.requetes.load(Ordering::Acquire),
            REQUETES_EN_ATTENTE_MAX
        );
        assert_eq!(rx.try_iter().count(), 1);
    }

    /// Le journal dit vrai sur le sort du lecteur : « accepté » seulement si
    /// le serveur l'a accepté. C'est la seule trace qu'a l'utilisateur quand
    /// le lecteur n'apparaît pas sur le bureau distant. Le message part sur
    /// l'erreur standard : le test se relance lui-même pour la lire.
    #[test]
    fn le_journal_dit_si_le_serveur_a_accepte_le_lecteur() {
        const CAS: &str = "AVASH_ESSAI_ANNONCE_DU_LECTEUR";
        if let Ok(cas) = std::env::var(CAS) {
            let (mut g, _rx) = gestionnaire_charge(0, 0);
            let result_code = if cas == "accepte" {
                NtStatus::SUCCESS
            } else {
                NtStatus::ACCESS_DENIED
            };
            g.handle_server_device_announce_response(ServerDeviceAnnounceResponse {
                device_id: LECTEUR_ID,
                result_code,
            })
            .unwrap();
            return;
        }
        // Le nom du test pour libtest : le chemin du module sans le crate.
        let nom = format!(
            "{}::le_journal_dit_si_le_serveur_a_accepte_le_lecteur",
            module_path!().split_once("::").unwrap().1
        );
        for (cas, attendu, exclu) in [
            ("accepte", "accepté par le serveur", "refusé"),
            ("refuse", "refusé par le serveur", "accepté"),
        ] {
            let sortie = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &nom, "--nocapture", "--test-threads=1"])
                .env(CAS, cas)
                .output()
                .unwrap();
            let journal = String::from_utf8_lossy(&sortie.stderr);
            assert!(sortie.status.success(), "{cas} : {journal}");
            assert!(
                journal.contains(attendu) && !journal.contains(exclu),
                "{cas} : {journal}"
            );
        }
    }

    /// Un parent qui n'est pas un dossier, ou qui n'existe pas, donne « chemin
    /// introuvable » : le serveur ne doit ni croire qu'un fichier se traverse
    /// comme un dossier, ni prendre une absence pour un refus d'accès.
    #[test]
    fn un_parent_qui_n_est_pas_un_dossier_donne_chemin_introuvable() {
        let d = bac("parent-pas-dossier");
        std::fs::write(d.join("f.txt"), b"x").unwrap();
        std::fs::create_dir(d.join("sous")).unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let introuvable = NtStatus::from(STATUS_OBJECT_PATH_NOT_FOUND);
        assert_eq!(l.resoudre("\\f.txt\\x"), Err(introuvable));
        assert_eq!(l.resoudre("\\absent\\x"), Err(introuvable));
        assert_eq!(
            l.resoudre("\\sous\\x"),
            Ok(Path::new("sous").join("x")),
            "sous un vrai dossier, le chemin est rendu relatif à la racine"
        );
        // Et rien n'est créé sous un fichier pris pour un dossier.
        let (s, id, _) = ouvrir(
            &mut l,
            "\\f.txt\\x",
            CreateDisposition::FILE_CREATE,
            false,
            true,
        );
        assert_eq!((s, id), (introuvable, 0));
        assert_eq!(std::fs::read(d.join("f.txt")).unwrap(), b"x");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `FILE_OPEN_IF` sur un dossier l'ouvre s'il existe et le crée sinon
    /// (c'est ainsi que l'Explorateur fait « Nouveau dossier »), mais un
    /// fichier qui porte ce nom n'est jamais rendu comme un dossier, et une
    /// disposition d'écrasement ne s'applique pas à un dossier.
    #[test]
    fn ouvrir_un_dossier_si_besoin_l_ouvre_ou_le_cree() {
        let d = bac("dossier-si-besoin");
        std::fs::create_dir(d.join("la")).unwrap();
        std::fs::write(d.join("fichier"), b"x").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();

        let (s, id, info) = ouvrir(&mut l, "\\la", CreateDisposition::FILE_OPEN_IF, true, false);
        assert_eq!(
            (s, info),
            (NtStatus::SUCCESS, Information::FILE_OPENED.bits())
        );
        assert!(l.ouverts[&id].repertoire);

        let (s, id, info) = ouvrir(
            &mut l,
            "\\neuf",
            CreateDisposition::FILE_OPEN_IF,
            true,
            false,
        );
        assert_eq!((s, info), (NtStatus::SUCCESS, FILE_CREATED));
        assert_ne!(id, 0);
        assert!(d.join("neuf").is_dir(), "le dossier absent est créé");

        let (s, id, _) = ouvrir(
            &mut l,
            "\\fichier",
            CreateDisposition::FILE_OPEN_IF,
            true,
            false,
        );
        assert_eq!((s, id), (NtStatus::NOT_A_DIRECTORY, 0));
        assert!(d.join("fichier").is_file());

        let (s, id, _) = ouvrir(
            &mut l,
            "\\la",
            CreateDisposition::FILE_OVERWRITE_IF,
            true,
            false,
        );
        assert_eq!((s, id), (NtStatus::from(STATUS_FILE_IS_A_DIRECTORY), 0));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Les dispositions qui écrasent (`FILE_OVERWRITE`, `FILE_OVERWRITE_IF`,
    /// `FILE_SUPERSEDE`) vident le fichier et disent au serveur ce qui s'est
    /// passé ; `FILE_OVERWRITE` ne crée jamais ce qui n'existe pas. Sans elles,
    /// enregistrer par-dessus un fichier du lecteur échouerait.
    #[test]
    fn les_dispositions_d_ecrasement_vident_le_fichier_et_le_disent() {
        let d = bac("ecrasement");
        let mut l = Lecteur::nouveau(&d).unwrap();
        // (disposition, information sur un existant, information sur un absent
        // ou `None` si l'absent doit être refusé).
        let cas = [
            (
                CreateDisposition::FILE_OVERWRITE,
                Information::FILE_OVERWRITTEN.bits(),
                None,
            ),
            (
                CreateDisposition::FILE_OVERWRITE_IF,
                Information::FILE_OVERWRITTEN.bits(),
                Some(FILE_CREATED),
            ),
            (
                CreateDisposition::FILE_SUPERSEDE,
                Information::FILE_SUPERSEDED.bits(),
                Some(Information::FILE_SUPERSEDED.bits()),
            ),
        ];
        for (n, (disposition, sur_existant, sur_absent)) in cas.into_iter().enumerate() {
            let existant = format!("plein{n}.txt");
            std::fs::write(d.join(&existant), b"ancien contenu").unwrap();
            let (s, id, info) = ouvrir(&mut l, &format!("\\{existant}"), disposition, false, true);
            assert_eq!(
                (s, info),
                (NtStatus::SUCCESS, sur_existant),
                "{disposition:?}"
            );
            assert_eq!(
                std::fs::metadata(d.join(&existant)).unwrap().len(),
                0,
                "{disposition:?} vide le fichier"
            );
            assert_eq!(ecrire(&mut l, id, 0, b"neuf"), (NtStatus::SUCCESS, 4));
            assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
            assert_eq!(std::fs::read(d.join(&existant)).unwrap(), b"neuf");

            let absent = format!("absent{n}.txt");
            let (s, id, info) = ouvrir(&mut l, &format!("\\{absent}"), disposition, false, true);
            match sur_absent {
                Some(attendue) => {
                    assert_eq!((s, info), (NtStatus::SUCCESS, attendue), "{disposition:?}");
                    assert!(d.join(&absent).is_file(), "{disposition:?} crée l'absent");
                    assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
                }
                None => {
                    assert_eq!((s, id), (NtStatus::NO_SUCH_FILE, 0), "{disposition:?}");
                    assert!(!d.join(&absent).exists(), "{disposition:?} ne crée rien");
                }
            }
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Chacun des quatre droits d'écriture que le serveur peut demander donne
    /// une poignée qui écrit, et aucun n'est rabattu en lecture sur un fichier
    /// protégé : un droit oublié laisserait le serveur croire à une ouverture
    /// en écriture dont chaque écriture échouerait ensuite. La lecture seule,
    /// elle, ne donne jamais une poignée inscriptible.
    #[cfg(unix)]
    #[test]
    fn chaque_droit_d_ecriture_ouvre_en_ecriture_et_la_lecture_seule_non() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = bac("droits-ecriture");
        std::fs::write(d.join("f.txt"), b"abc").unwrap();
        std::fs::write(d.join("fige.txt"), b"fige").unwrap();
        std::fs::set_permissions(d.join("fige.txt"), std::fs::Permissions::from_mode(0o444))
            .unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        // SAFETY: geteuid n'a ni argument ni précondition et ne peut pas échouer.
        let ordinaire = unsafe { libc::geteuid() } != 0;
        for droit in [
            DesiredAccess::GENERIC_WRITE,
            DesiredAccess::GENERIC_ALL,
            DesiredAccess::FILE_WRITE_DATA_OR_FILE_ADD_FILE,
            DesiredAccess::FILE_APPEND_DATA_OR_FILE_ADD_SUBDIRECTORY,
        ] {
            let (s, id, _) = ouvrir_acces(
                &mut l,
                "\\f.txt",
                droit.clone(),
                CreateDisposition::FILE_OPEN,
            );
            assert_eq!(s, NtStatus::SUCCESS, "{droit:?}");
            assert_eq!(
                ecrire(&mut l, id, 0, b"X"),
                (NtStatus::SUCCESS, 1),
                "{droit:?} doit donner une poignée qui écrit"
            );
            assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
            // root écrit malgré les droits (CAP_DAC_OVERRIDE) : le refus ne
            // s'affirme que pour un compte ordinaire.
            if ordinaire {
                let (s, id, _) = ouvrir_acces(
                    &mut l,
                    "\\fige.txt",
                    droit.clone(),
                    CreateDisposition::FILE_OPEN,
                );
                assert_eq!(
                    (s, id),
                    (NtStatus::ACCESS_DENIED, 0),
                    "{droit:?} sur un 0444 n'est pas rabattu en lecture"
                );
            }
        }
        let (s, id, _) = ouvrir_acces(
            &mut l,
            "\\f.txt",
            DesiredAccess::GENERIC_READ,
            CreateDisposition::FILE_OPEN,
        );
        assert_eq!(s, NtStatus::SUCCESS);
        let (s, n) = ecrire(&mut l, id, 0, b"Y");
        assert_ne!(s, NtStatus::SUCCESS, "écriture par une poignée de lecture");
        assert_eq!(n, 0);
        assert_eq!(std::fs::read(d.join("f.txt")).unwrap(), b"Xbc");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Défense en profondeur contre une FIFO glissée entre le contrôle et
    /// l'ouverture : le descripteur est ouvert sans blocage, sinon l'unique
    /// fil du lecteur attendrait un écrivain sans fin.
    #[cfg(unix)]
    #[test]
    fn un_fichier_est_ouvert_sans_blocage() {
        use std::os::fd::AsRawFd as _;
        let d = bac("sans-blocage");
        std::fs::write(d.join("f"), b"x").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (s, id, _) = ouvrir(&mut l, "\\f", CreateDisposition::FILE_OPEN, false, false);
        assert_eq!(s, NtStatus::SUCCESS);
        let f = l.ouverts[&id].fichier.as_ref().unwrap();
        // SAFETY: F_GETFL lit les drapeaux d'un descripteur vivant (tenu par
        // `f`), sans argument de plus ni effet sur lui.
        let drapeaux = unsafe { libc::fcntl(f.as_raw_fd(), libc::F_GETFL) };
        assert!(drapeaux >= 0, "lecture des drapeaux du descripteur");
        assert_ne!(
            drapeaux & libc::O_NONBLOCK,
            0,
            "le fichier est ouvert en mode bloquant"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `MAXIMUM_ALLOWED` ne se replie en lecture que pour une simple
    /// ouverture : écraser un fichier sans droit d'écriture reste un refus
    /// d'accès franc, que Windows sait afficher, et le fichier garde son
    /// contenu.
    #[cfg(unix)]
    #[test]
    fn maximum_allowed_n_ecrase_pas_un_fichier_sans_ecriture() {
        use std::os::unix::fs::PermissionsExt as _;
        // root écrit malgré les droits : rien à affirmer pour lui.
        // SAFETY: geteuid n'a ni argument ni précondition et ne peut pas échouer.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let d = bac("maximum-allowed-ecrasement");
        std::fs::write(d.join("fige.txt"), b"contenu").unwrap();
        std::fs::set_permissions(d.join("fige.txt"), std::fs::Permissions::from_mode(0o444))
            .unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        for disposition in [
            CreateDisposition::FILE_OVERWRITE,
            CreateDisposition::FILE_OVERWRITE_IF,
            CreateDisposition::FILE_SUPERSEDE,
        ] {
            let (s, id, _) = ouvrir_acces(
                &mut l,
                "\\fige.txt",
                DesiredAccess::MAXIMUM_ALLOWED,
                disposition,
            );
            assert_eq!((s, id), (NtStatus::ACCESS_DENIED, 0), "{disposition:?}");
            assert_eq!(std::fs::read(d.join("fige.txt")).unwrap(), b"contenu");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un échec d'ouverture qui n'est pas un refus de droits garde son vrai
    /// statut : maquillé en « accès refusé », il enverrait l'utilisateur
    /// chercher un problème de droits qui n'existe pas. Ici, un nom plus long
    /// que ce que le système de fichiers accepte.
    #[cfg(unix)]
    #[test]
    fn un_echec_d_ouverture_sans_rapport_avec_les_droits_n_est_pas_un_acces_refuse() {
        let d = bac("nom-trop-long");
        let mut l = Lecteur::nouveau(&d).unwrap();
        let nom = format!("\\{}", "n".repeat(300));
        let (s, id, _) = ouvrir(&mut l, &nom, CreateDisposition::FILE_CREATE, false, true);
        assert_eq!((s, id), (NtStatus::UNSUCCESSFUL, 0));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Quand le compteur d'identifiants a fait le tour, ni zéro (l'identifiant
    /// des échecs) ni celui d'une poignée encore ouverte ne sont attribués :
    /// le serveur agirait sinon sur un autre fichier que celui qu'il a ouvert.
    #[test]
    fn un_identifiant_n_est_jamais_zero_ni_celui_d_une_poignee_ouverte() {
        let d = bac("identifiants");
        std::fs::create_dir(d.join("sous")).unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let ouvrir_sous =
            |l: &mut Lecteur| ouvrir(l, "\\sous", CreateDisposition::FILE_OPEN, true, false).1;
        let premier = ouvrir_sous(&mut l);
        assert_ne!(premier, 0);

        // Le compteur retombe sur une poignée vivante : elle n'est pas écrasée.
        l.prochain = premier;
        let second = ouvrir_sous(&mut l);
        assert!(second != 0 && second != premier);
        assert_eq!(l.ouverts.len(), 2);

        // Le dernier identifiant possible, puis le tour : zéro est sauté.
        l.prochain = u32::MAX;
        assert_eq!(ouvrir_sous(&mut l), u32::MAX);
        let apres_le_tour = ouvrir_sous(&mut l);
        assert_ne!(apres_le_tour, 0);
        assert!(apres_le_tour != premier && apres_le_tour != second);
        assert_eq!(l.ouverts.len(), 4);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Une erreur de lecture du poste est rendue au serveur, ni avalée ni
    /// retentée sans fin : l'unique fil du lecteur resterait sinon figé sur un
    /// fichier illisible. L'erreur vient ici d'un descripteur ouvert en
    /// écriture seule ; la lecture tourne sur un fil à part, avec un délai.
    #[test]
    fn une_erreur_de_lecture_est_rendue_au_lieu_d_etre_retentee_sans_fin() {
        let d = bac("lecture-en-erreur");
        std::fs::write(d.join("f"), b"contenu").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let fichier = std::fs::File::options()
            .write(true)
            .open(d.join("f"))
            .unwrap();
        let id = l.enregistrer(Ouvert {
            chemin: PathBuf::from("f"),
            perime: false,
            fichier: Some(fichier),
            repertoire: false,
            supprimer: false,
            enumeration: None,
        });
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(lire(&mut l, id, 0, 4));
        });
        match rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok((s, data)) => {
                assert_ne!(s, NtStatus::SUCCESS, "une lecture en erreur dite réussie");
                assert!(data.is_empty());
            }
            Err(_) => panic!("la lecture en erreur est retentée sans fin : le fil est figé"),
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    fn informations(
        l: &mut Lecteur,
        file_id: u32,
        niveau: FileInformationClassLevel,
    ) -> Result<FileInformationClass, NtStatus> {
        let mut r = l.traiter(ServerDriveIoRequest::ServerDriveQueryInformationRequest(
            ServerDriveQueryInformationRequest {
                device_io_request: io(file_id, 7, MajorFunction::QueryInformation),
                file_info_class_lvl: niveau,
            },
        ));
        match r.pop() {
            Some(RdpdrPdu::ClientDriveQueryInformationResponse(c)) => {
                if c.device_io_response.io_status == NtStatus::SUCCESS {
                    Ok(c.buffer.expect("un succès porte ses informations"))
                } else {
                    Err(c.device_io_response.io_status)
                }
            }
            _ => panic!("une réponse d'information"),
        }
    }

    /// Les informations basiques et d'attributs sont servies, avec les
    /// attributs du fichier ouvert et de son nom : l'Explorateur les demande
    /// pour chaque fichier, et un fichier à point y est caché.
    #[test]
    fn les_informations_basiques_et_d_attributs_decrivent_le_fichier_ouvert() {
        let d = bac("informations");
        std::fs::write(d.join(".cache"), b"x").unwrap();
        std::fs::create_dir(d.join("sous")).unwrap();
        std::fs::write(d.join("sous").join("clair.txt"), b"x").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let ouvrir_fichier =
            |l: &mut Lecteur, c: &str| ouvrir(l, c, CreateDisposition::FILE_OPEN, false, false).1;
        let cache = ouvrir_fichier(&mut l, "\\.cache");
        let clair = ouvrir_fichier(&mut l, "\\sous\\clair.txt");
        let archive_cachee =
            FileAttributes::FILE_ATTRIBUTE_ARCHIVE | FileAttributes::FILE_ATTRIBUTE_HIDDEN;
        let meta = Metadata::from_just_metadata(std::fs::metadata(d.join(".cache")).unwrap());

        match informations(
            &mut l,
            cache,
            FileInformationClassLevel::FILE_BASIC_INFORMATION,
        ) {
            Ok(FileInformationClass::Basic(b)) => {
                assert_eq!(b.file_attributes, archive_cachee);
                assert_eq!(b.last_write_time, modification(&meta));
                assert_eq!(b.change_time, modification(&meta));
            }
            autre => panic!("une information basique : {autre:?}"),
        }
        assert_eq!(
            informations(
                &mut l,
                cache,
                FileInformationClassLevel::FILE_ATTRIBUTE_TAG_INFORMATION
            ),
            Ok(FileInformationClass::AttributeTag(
                FileAttributeTagInformation {
                    file_attributes: archive_cachee,
                    reparse_tag: 0,
                }
            ))
        );
        match informations(
            &mut l,
            clair,
            FileInformationClassLevel::FILE_BASIC_INFORMATION,
        ) {
            Ok(FileInformationClass::Basic(b)) => {
                assert_eq!(b.file_attributes, FileAttributes::FILE_ATTRIBUTE_ARCHIVE);
            }
            autre => panic!("une information basique : {autre:?}"),
        }
        // Une classe qu'on ne sert pas, une poignée inconnue : dit franchement.
        assert_eq!(
            informations(
                &mut l,
                clair,
                FileInformationClassLevel::FILE_NAMES_INFORMATION
            ),
            Err(NtStatus::NOT_SUPPORTED)
        );
        assert_eq!(
            informations(
                &mut l,
                9999,
                FileInformationClassLevel::FILE_BASIC_INFORMATION
            ),
            Err(NtStatus::from(STATUS_INVALID_HANDLE))
        );
        // Le nom d'une poignée est son dernier composant ; la racine n'en a pas.
        assert_eq!(nom_de(&Path::new("sous").join("clair.txt")), "clair.txt");
        assert_eq!(nom_de(&la_racine()), "");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Première entrée d'une énumération, dans la classe `niveau`.
    fn premiere_entree(
        l: &mut Lecteur,
        file_id: u32,
        motif: &str,
        niveau: FileInformationClassLevel,
    ) -> Result<FileInformationClass, NtStatus> {
        let mut r = l.traiter(ServerDriveIoRequest::ServerDriveQueryDirectoryRequest(
            ServerDriveQueryDirectoryRequest {
                device_io_request: io(file_id, 5, MajorFunction::DirectoryControl),
                file_info_class_lvl: niveau,
                initial_query: 1,
                path: motif.to_owned(),
            },
        ));
        match r.pop() {
            Some(RdpdrPdu::ClientDriveQueryDirectoryResponse(c)) => {
                if c.device_io_reply.io_status == NtStatus::SUCCESS {
                    Ok(c.buffer.expect("un succès porte son entrée"))
                } else {
                    Err(c.device_io_reply.io_status)
                }
            }
            _ => panic!("une réponse d'énumération"),
        }
    }

    /// L'énumération répond dans la classe que le serveur demande, pas
    /// seulement dans celle de l'Explorateur : `dir` et d'autres programmes du
    /// redirecteur lisent les autres, et resteraient sans liste.
    #[test]
    fn l_enumeration_repond_dans_la_classe_demandee() {
        let d = bac("enumeration-classes");
        std::fs::write(d.join("seul.txt"), b"12345").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (_, id, _) = ouvrir(&mut l, "\\", CreateDisposition::FILE_OPEN, true, false);
        let meta = Metadata::from_just_metadata(std::fs::metadata(d.join("seul.txt")).unwrap());

        match premiere_entree(
            &mut l,
            id,
            "\\seul.txt",
            FileInformationClassLevel::FILE_FULL_DIRECTORY_INFORMATION,
        ) {
            Ok(FileInformationClass::FullDirectory(e)) => {
                assert_eq!(e.file_name, "seul.txt");
                assert_eq!(e.end_of_file, 5);
                assert_eq!(e.file_attributes, FileAttributes::FILE_ATTRIBUTE_ARCHIVE);
                assert_eq!(e.last_write_time, modification(&meta));
            }
            autre => panic!("une entrée FullDirectory : {autre:?}"),
        }
        match premiere_entree(
            &mut l,
            id,
            "\\seul.txt",
            FileInformationClassLevel::FILE_DIRECTORY_INFORMATION,
        ) {
            Ok(FileInformationClass::Directory(e)) => {
                assert_eq!(e.file_name, "seul.txt");
                assert_eq!(e.end_of_file, 5);
                assert_eq!(e.file_attributes, FileAttributes::FILE_ATTRIBUTE_ARCHIVE);
                assert_eq!(e.last_write_time, modification(&meta));
            }
            autre => panic!("une entrée Directory : {autre:?}"),
        }
        match premiere_entree(
            &mut l,
            id,
            "\\seul.txt",
            FileInformationClassLevel::FILE_NAMES_INFORMATION,
        ) {
            Ok(FileInformationClass::Names(e)) => assert_eq!(e.file_name, "seul.txt"),
            autre => panic!("une entrée Names : {autre:?}"),
        }
        assert_eq!(
            premiere_entree(
                &mut l,
                id,
                "\\seul.txt",
                FileInformationClassLevel::FILE_BASIC_INFORMATION
            ),
            Err(NtStatus::NOT_SUPPORTED)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    fn volume(
        l: &mut Lecteur,
        file_id: u32,
        niveau: FileSystemInformationClassLevel,
    ) -> Result<FileSystemInformationClass, NtStatus> {
        let mut r = l.traiter(
            ServerDriveIoRequest::ServerDriveQueryVolumeInformationRequest(
                ServerDriveQueryVolumeInformationRequest {
                    device_io_request: io(file_id, 9, MajorFunction::QueryVolumeInformation),
                    fs_info_class_lvl: niveau,
                },
            ),
        );
        match r.pop() {
            Some(RdpdrPdu::ClientDriveQueryVolumeInformationResponse(c)) => {
                if c.device_io_reply.io_status == NtStatus::SUCCESS {
                    Ok(c.buffer.expect("un succès porte ses informations"))
                } else {
                    Err(c.device_io_reply.io_status)
                }
            }
            _ => panic!("une réponse de volume"),
        }
    }

    /// Chaque classe d'information de volume est servie, avec ses valeurs
    /// exactes : sans elles Windows ne monte pas le lecteur, et des attributs
    /// de système de fichiers faux (casse, Unicode) lui feraient abîmer les
    /// noms ou refuser une grosse copie.
    #[test]
    fn le_volume_repond_a_chaque_classe_avec_ses_valeurs_exactes() {
        let d = bac("volume-classes");
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (_, id, _) = ouvrir(&mut l, "\\", CreateDisposition::FILE_OPEN, true, false);

        match volume(
            &mut l,
            id,
            FileSystemInformationClassLevel::FILE_FS_VOLUME_INFORMATION,
        ) {
            Ok(FileSystemInformationClass::FileFsVolumeInformation(v)) => {
                assert_eq!(v.volume_label, "AVASH");
                assert_eq!(v.volume_serial_number, serie_du_volume(&l.racine));
                assert_eq!(v.supports_objects, Boolean::False);
                assert!(
                    v.volume_creation_time > heure_windows(Ok(std::time::UNIX_EPOCH)),
                    "la date du volume est celle de la racine, pas 1601"
                );
            }
            autre => panic!("une information de volume : {autre:?}"),
        }
        assert_eq!(
            volume(
                &mut l,
                id,
                FileSystemInformationClassLevel::FILE_FS_ATTRIBUTE_INFORMATION
            ),
            Ok(FileSystemInformationClass::FileFsAttributeInformation(
                FileFsAttributeInformation {
                    file_system_attributes: FileSystemAttributes::FILE_CASE_SENSITIVE_SEARCH
                        | FileSystemAttributes::FILE_CASE_PRESERVED_NAMES
                        | FileSystemAttributes::FILE_UNICODE_ON_DISK,
                    max_component_name_len: 255,
                    file_system_name: "NTFS".to_owned(),
                }
            ))
        );
        assert_eq!(
            volume(
                &mut l,
                id,
                FileSystemInformationClassLevel::FILE_FS_DEVICE_INFORMATION
            ),
            Ok(FileSystemInformationClass::FileFsDeviceInformation(
                FileFsDeviceInformation {
                    device_type: 7,
                    characteristics: Characteristics::FILE_REMOTE_DEVICE,
                }
            ))
        );
        // L'espace : le total et la taille d'unité sont ceux du volume (les
        // unités libres bougent d'un instant à l'autre sur un poste vivant).
        let espace = espace_disque(&l.racine);
        match volume(
            &mut l,
            id,
            FileSystemInformationClassLevel::FILE_FS_SIZE_INFORMATION,
        ) {
            Ok(FileSystemInformationClass::FileFsSizeInformation(t)) => {
                assert_eq!(t.total_alloc_units, espace.total_unites);
                assert_eq!(t.sectors_per_alloc_unit, espace.secteurs_par_unite);
                assert_eq!(t.bytes_per_sector, 512);
                assert!(t.available_alloc_units <= t.total_alloc_units);
            }
            autre => panic!("une information de taille : {autre:?}"),
        }
        match volume(
            &mut l,
            id,
            FileSystemInformationClassLevel::FILE_FS_FULL_SIZE_INFORMATION,
        ) {
            Ok(FileSystemInformationClass::FileFsFullSizeInformation(t)) => {
                assert_eq!(t.total_alloc_units, espace.total_unites);
                assert_eq!(t.sectors_per_alloc_unit, espace.secteurs_par_unite);
                assert_eq!(t.bytes_per_sector, 512);
                assert!(t.caller_available_alloc_units <= t.total_alloc_units);
            }
            autre => panic!("une information de taille complète : {autre:?}"),
        }
        // Une classe qu'on ne sert pas, une poignée inconnue : dit franchement.
        assert_eq!(
            volume(
                &mut l,
                id,
                FileSystemInformationClassLevel::FILE_FS_LABEL_INFORMATION
            ),
            Err(NtStatus::NOT_SUPPORTED)
        );
        assert_eq!(
            volume(
                &mut l,
                9999,
                FileSystemInformationClassLevel::FILE_FS_VOLUME_INFORMATION
            ),
            Err(NtStatus::from(STATUS_INVALID_HANDLE))
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// La racine a été déplacée par le poste en cours de session : son chemin
    /// ne répond plus, et le lecteur annonce l'estimation de repli (un
    /// téraoctet à moitié libre) plutôt qu'un volume plein qui ferait refuser
    /// toute copie. Les valeurs sont connues : chaque champ se vérifie.
    #[cfg(unix)]
    #[test]
    fn une_racine_deplacee_annonce_l_espace_de_repli() {
        let d = bac("racine-deplacee");
        let ailleurs = bac("racine-deplacee-ailleurs");
        let racine = d.join("partage");
        std::fs::create_dir(&racine).unwrap();
        let mut l = Lecteur::nouveau(&racine).unwrap();
        let (_, id, _) = ouvrir(&mut l, "\\", CreateDisposition::FILE_OPEN, true, false);
        std::fs::rename(&racine, ailleurs.join("partage")).unwrap();

        assert_eq!(
            volume(
                &mut l,
                id,
                FileSystemInformationClassLevel::FILE_FS_SIZE_INFORMATION
            ),
            Ok(FileSystemInformationClass::FileFsSizeInformation(
                FileFsSizeInformation {
                    total_alloc_units: 1 << 28,
                    available_alloc_units: 1 << 27,
                    sectors_per_alloc_unit: 8,
                    bytes_per_sector: 512,
                }
            ))
        );
        assert_eq!(
            volume(
                &mut l,
                id,
                FileSystemInformationClassLevel::FILE_FS_FULL_SIZE_INFORMATION
            ),
            Ok(FileSystemInformationClass::FileFsFullSizeInformation(
                FileFsFullSizeInformation {
                    total_alloc_units: 1 << 28,
                    caller_available_alloc_units: 1 << 27,
                    actual_available_alloc_units: 1 << 27,
                    sectors_per_alloc_unit: 8,
                    bytes_per_sector: 512,
                }
            ))
        );
        assert_eq!(octets_libres(&l.racine), 1 << 39, "512 Gio libres");
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&ailleurs);
    }

    /// L'espace annoncé est celui du volume qui porte la racine, d'après le
    /// système : une estimation de repli prise à tort, ou une unité
    /// d'allocation fausse, et Windows refuserait une copie qui tient ou en
    /// accepterait une qui ne tient pas.
    // Mêmes écarts de types entre plateformes que dans `espace_disque`.
    #[cfg(unix)]
    #[allow(clippy::useless_conversion)]
    #[test]
    fn l_espace_annonce_est_celui_du_volume_de_la_racine() {
        use std::os::unix::ffi::OsStrExt as _;
        let d = bac("espace");
        let chemin = std::ffi::CString::new(d.as_os_str().as_bytes()).unwrap();
        // SAFETY: statvfs n'a que des champs entiers : tout à zéro est une
        // valeur valide, écrasée par l'appel qui suit.
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: chemin est une CString vivante pour l'appel et s une locale
        // valide en écriture.
        let rendu = unsafe { libc::statvfs(chemin.as_ptr(), &raw mut s) };
        assert_eq!(rendu, 0, "statvfs du dossier d'essai");

        let e = espace_disque(&d);
        assert_eq!(
            e.total_unites,
            i64::try_from(u64::from(s.f_blocks)).unwrap()
        );
        assert_eq!(e.octets_par_secteur, 512);
        assert_eq!(
            u64::from(e.secteurs_par_unite) * 512,
            u64::from(s.f_frsize),
            "une unité d'allocation vaut un bloc du système de fichiers"
        );
        assert!(e.libres_unites <= e.total_unites);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// La borne d'espace libre se juge à l'octet : ce qui tient exactement
    /// dans l'espace libre passe, un octet de plus est « disque plein », et
    /// raccourcir un fichier n'est jamais refusé. L'espace libre est ici
    /// l'estimation de repli d'une racine qui ne répond pas, donc connu.
    #[test]
    fn la_borne_d_espace_libre_se_juge_a_l_octet_pres() {
        let d = bac("borne-espace");
        std::fs::write(d.join("f"), b"contenu").unwrap();
        let f = std::fs::File::open(d.join("f")).unwrap();
        let muette = d.join("racine-absente");
        let e = espace_disque(&muette);
        assert_eq!(
            (
                e.total_unites,
                e.libres_unites,
                e.secteurs_par_unite,
                e.octets_par_secteur
            ),
            (1 << 28, 1 << 27, 8, 512),
            "sans réponse du système : un téraoctet à moitié libre"
        );
        let libres: u64 = 1 << 39;
        assert_eq!(octets_libres(&muette), libres);

        assert_eq!(borne_par_l_espace_libre(&f, 7 + libres, &muette), Ok(()));
        assert_eq!(
            borne_par_l_espace_libre(&f, 7 + libres + 1, &muette),
            Err(NtStatus::from(STATUS_DISK_FULL))
        );
        assert_eq!(borne_par_l_espace_libre(&f, 7, &muette), Ok(()));
        assert_eq!(borne_par_l_espace_libre(&f, 0, &muette), Ok(()));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Sous Unix seulement, comme les tests qui s'en servent.
    #[cfg(unix)]
    fn attributs_pousses(file_attributes: FileAttributes) -> FileInformationClass {
        FileInformationClass::Basic(FileBasicInformation {
            creation_time: 0,
            last_access_time: 0,
            last_write_time: 0,
            change_time: 0,
            file_attributes,
        })
    }

    /// Poser la lecture seule ne retire que l'écriture du propriétaire : les
    /// autres bits de droits du fichier du poste (lecture, groupe, autres) ne
    /// sont ni ajoutés ni retirés par un attribut venu du serveur.
    #[cfg(unix)]
    #[test]
    fn poser_la_lecture_seule_ne_retire_que_l_ecriture_du_proprietaire() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = bac("poser-lecture-seule");
        let mut l = Lecteur::nouveau(&d).unwrap();
        for (avant, apres) in [(0o644, 0o444), (0o664, 0o464)] {
            let chemin = d.join(format!("f{avant:o}"));
            std::fs::write(&chemin, b"x").unwrap();
            std::fs::set_permissions(&chemin, std::fs::Permissions::from_mode(avant)).unwrap();
            let (s, id, _) = ouvrir(
                &mut l,
                &format!("\\f{avant:o}"),
                CreateDisposition::FILE_OPEN,
                false,
                false,
            );
            assert_eq!(s, NtStatus::SUCCESS);
            assert_eq!(
                modifier(
                    &mut l,
                    id,
                    attributs_pousses(FileAttributes::FILE_ATTRIBUTE_READONLY)
                ),
                NtStatus::SUCCESS
            );
            let mode = std::fs::metadata(&chemin).unwrap().permissions().mode() & 0o7777;
            assert_eq!(mode, apres, "{avant:o} est devenu {mode:o}");
            assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Les attributs poussés par une poignée vont au fichier qu'elle a ouvert,
    /// par son descripteur, et jamais à un autre fichier venu prendre son nom
    /// entre-temps (ici, un renommage fait par le poste).
    #[cfg(unix)]
    #[test]
    fn la_lecture_seule_ne_touche_pas_le_nouveau_venu_sous_le_nom_de_la_poignee() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = bac("lecture-seule-nouveau-venu");
        std::fs::write(d.join("a.txt"), b"ouvert").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (s, id, _) = ouvrir(
            &mut l,
            "\\a.txt",
            CreateDisposition::FILE_OPEN,
            false,
            false,
        );
        assert_eq!(s, NtStatus::SUCCESS);
        std::fs::rename(d.join("a.txt"), d.join("b.txt")).unwrap();
        std::fs::write(d.join("a.txt"), b"nouveau venu").unwrap();
        let ouvert = std::fs::Permissions::from_mode(0o644);
        std::fs::set_permissions(d.join("a.txt"), ouvert.clone()).unwrap();
        std::fs::set_permissions(d.join("b.txt"), ouvert).unwrap();

        assert_eq!(
            modifier(
                &mut l,
                id,
                attributs_pousses(FileAttributes::FILE_ATTRIBUTE_READONLY)
            ),
            NtStatus::SUCCESS
        );
        let mode = |nom: &str| std::fs::metadata(d.join(nom)).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode("b.txt"),
            0o444,
            "le fichier ouvert, sous son nouveau nom"
        );
        assert_eq!(mode("a.txt"), 0o644, "le nouveau venu n'est pas touché");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Quand le descripteur refuse le changement de droits, le chemin de la
    /// poignée prend le relais (c'est le cas de Windows pour une poignée en
    /// lecture seule), sauf si la poignée est périmée : son chemin désigne
    /// alors un autre objet, qu'elle ne doit pas toucher. Le refus du
    /// descripteur s'obtient ici par `O_PATH`, que `fchmod` n'accepte pas.
    #[cfg(target_os = "linux")]
    #[test]
    fn le_chemin_relaie_un_descripteur_qui_refuse_sauf_pour_une_poignee_perimee() {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        let d = bac("relais-par-le-chemin");
        let mut l = Lecteur::nouveau(&d).unwrap();
        for (nom, perime, attendu) in [("vivante.txt", false, 0o444), ("perimee.txt", true, 0o644)]
        {
            let chemin = d.join(nom);
            std::fs::write(&chemin, b"x").unwrap();
            std::fs::set_permissions(&chemin, std::fs::Permissions::from_mode(0o644)).unwrap();
            let fichier = std::fs::File::options()
                .read(true)
                .custom_flags(libc::O_PATH)
                .open(&chemin)
                .unwrap();
            let id = l.enregistrer(Ouvert {
                chemin: PathBuf::from(nom),
                perime,
                fichier: Some(fichier),
                repertoire: false,
                supprimer: false,
                enumeration: None,
            });
            assert_eq!(
                modifier(
                    &mut l,
                    id,
                    attributs_pousses(FileAttributes::FILE_ATTRIBUTE_READONLY)
                ),
                NtStatus::SUCCESS
            );
            let mode = std::fs::metadata(&chemin).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, attendu, "{nom} : {mode:o}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// La date que Windows pose à la fin d'une copie est gardée ; 0 et -1 ne
    /// touchent à rien.
    #[cfg(unix)]
    #[test]
    fn une_copie_garde_la_date_que_windows_lui_donne() {
        let d = bac("date-copie");
        let chemin = d.join("f.txt");
        std::fs::write(&chemin, b"x").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (s, id, _) = ouvrir(&mut l, "\\f.txt", CreateDisposition::FILE_OPEN, false, true);
        assert_eq!(s, NtStatus::SUCCESS);
        let quand = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        for last_write_time in [(1_000_000_000 + 11_644_473_600) * 10_000_000, 0, -1] {
            let pousse = FileInformationClass::Basic(FileBasicInformation {
                creation_time: 0,
                last_access_time: 0,
                last_write_time,
                change_time: 0,
                file_attributes: FileAttributes::empty(),
            });
            assert_eq!(modifier(&mut l, id, pousse), NtStatus::SUCCESS);
            let lue = std::fs::metadata(&chemin).unwrap().modified().unwrap();
            assert_eq!(lue, quand, "{last_write_time}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Une allocation égale à la taille du fichier ne le touche pas : Windows
    /// la pousse à chaque copie, et la date de modification du fichier du
    /// poste n'a pas à en être réécrite. (Sous Linux, `ftruncate` à la même
    /// taille change cette date : c'est ce qui rend l'écart visible.)
    #[cfg(target_os = "linux")]
    #[test]
    fn une_allocation_egale_a_la_taille_ne_reecrit_pas_la_date_du_fichier() {
        let d = bac("allocation-egale");
        let chemin = d.join("f.txt");
        std::fs::write(&chemin, b"0123456789").unwrap();
        let ancienne = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        std::fs::File::options()
            .write(true)
            .open(&chemin)
            .unwrap()
            .set_modified(ancienne)
            .unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (s, id, _) = ouvrir(&mut l, "\\f.txt", CreateDisposition::FILE_OPEN, false, true);
        assert_eq!(s, NtStatus::SUCCESS);
        assert_eq!(
            modifier(
                &mut l,
                id,
                FileInformationClass::Allocation(FileAllocationInformation {
                    allocation_size: 10
                }),
            ),
            NtStatus::SUCCESS
        );
        assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
        let meta = std::fs::metadata(&chemin).unwrap();
        assert_eq!(meta.len(), 10);
        assert_eq!(
            meta.modified().unwrap(),
            ancienne,
            "le fichier a été retaillé pour rien"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Renommer en remplaçant un fichier que personne ne tient ouvert aboutit :
    /// c'est ce que fait un enregistrement « par fichier temporaire puis
    /// renommage ». Seul un fichier tenu par une autre poignée est protégé.
    #[test]
    fn renommer_en_remplacant_un_fichier_que_personne_ne_tient_aboutit() {
        let d = bac("renommer-remplacer");
        std::fs::write(d.join("neuf.tmp"), b"neuf").unwrap();
        std::fs::write(d.join("doc.txt"), b"ancien").unwrap();
        let mut l = Lecteur::nouveau(&d).unwrap();
        let (_, id, _) = ouvrir(
            &mut l,
            "\\neuf.tmp",
            CreateDisposition::FILE_OPEN,
            false,
            true,
        );
        assert_eq!(renommer(&mut l, id, "\\doc.txt", true), NtStatus::SUCCESS);
        assert_eq!(fermer(&mut l, id), NtStatus::SUCCESS);
        assert_eq!(std::fs::read(d.join("doc.txt")).unwrap(), b"neuf");
        assert!(!d.join("neuf.tmp").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Changer seulement la casse d'un nom n'est pas une collision, sauf si un
    /// autre fichier porte exactement ce nom (disque sensible à la casse).
    #[test]
    fn un_changement_de_casse_n_est_pas_une_collision() {
        let d = bac("renommer-casse");
        std::fs::create_dir(d.join("sous")).unwrap();
        std::fs::write(d.join("sous").join("rapport.txt"), b"r").unwrap();
        let l = Lecteur::nouveau(&d).unwrap();
        let (de, vers) = (Path::new("sous/rapport.txt"), Path::new("sous/Rapport.txt"));
        assert!(l.meme_a_la_casse_pres(de, vers));
        assert!(!l.meme_a_la_casse_pres(de, de));
        assert!(!l.meme_a_la_casse_pres(de, Path::new("sous/autre.txt")));
        // Là où les deux noms coexistent, ce sont deux fichiers.
        std::fs::write(d.join("sous").join("Rapport.txt"), b"R").unwrap();
        let deux = std::fs::read_dir(d.join("sous")).unwrap().count() == 2;
        assert_eq!(l.meme_a_la_casse_pres(de, vers), !deux);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Chaque erreur du poste garde son statut précis : c'est lui que Windows
    /// montre à l'utilisateur (« introuvable », « existe déjà », « le dossier
    /// n'est pas vide »), et un « échec » générique ne lui dirait rien.
    #[test]
    fn les_erreurs_du_poste_gardent_leur_statut_precis() {
        use std::io::ErrorKind as K;
        for (genre, attendu) in [
            (K::NotFound, NtStatus::NO_SUCH_FILE),
            (K::PermissionDenied, NtStatus::ACCESS_DENIED),
            (K::AlreadyExists, NtStatus::OBJECT_NAME_COLLISION),
            (K::NotADirectory, NtStatus::NOT_A_DIRECTORY),
            (K::IsADirectory, NtStatus::from(STATUS_FILE_IS_A_DIRECTORY)),
            (K::DirectoryNotEmpty, NtStatus::DIRECTORY_NOT_EMPTY),
            (K::Other, NtStatus::UNSUCCESSFUL),
        ] {
            assert_eq!(statut_io(std::io::Error::from(genre)), attendu, "{genre:?}");
        }
    }

    /// Les dates servies sont celles du fichier, à la centaine de
    /// nanosecondes : date d'accès comprise, et la date de création n'est
    /// remplacée par celle de modification que si le système n'en donne pas.
    /// L'Explorateur trie et synchronise d'après elles.
    #[test]
    fn les_dates_servies_sont_celles_du_fichier() {
        let seconde = std::time::UNIX_EPOCH + std::time::Duration::new(1, 123_456_700);
        assert_eq!(
            heure_windows(Ok(seconde)),
            116_444_736_000_000_000 + 10_000_000 + 1_234_567
        );

        let d = bac("dates-du-fichier");
        let chemin = d.join("f");
        std::fs::write(&chemin, b"x").unwrap();
        let lu = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_500_000_000);
        // Modification posée un jour après maintenant : macOS ramène la date
        // de création à une date de modification plus ancienne qu'elle.
        let demain = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 86_400;
        let ecrit = std::time::UNIX_EPOCH + std::time::Duration::from_secs(demain);
        std::fs::File::options()
            .write(true)
            .open(&chemin)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_accessed(lu)
                    .set_modified(ecrit),
            )
            .unwrap();
        let m = Metadata::from_just_metadata(std::fs::metadata(&chemin).unwrap());
        let ecrit_windows = 116_444_736_000_000_000 + i64::try_from(demain).unwrap() * 10_000_000;
        assert_eq!(acces(&m), 131_444_736_000_000_000);
        assert_eq!(modification(&m), ecrit_windows);
        // Le fichier vient d'être créé : sa date de création, quand le système
        // en donne une, n'est pas la date de modification qu'on lui a posée.
        match m.created() {
            Ok(cree) => {
                let cree = heure_windows(Ok(cree.into_std()));
                assert_eq!(creation(&m), cree);
                assert_ne!(cree, ecrit_windows);
            }
            Err(_) => assert_eq!(creation(&m), ecrit_windows),
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Les attributs d'une entrée sont exacts, sans drapeau de trop : un
    /// fichier ordinaire n'est ni caché ni en lecture seule, `.` et `..` ne
    /// sont pas cachés (l'Explorateur cacherait le dossier courant), et la
    /// lecture seule s'ajoute au type au lieu de le remplacer.
    #[test]
    fn les_attributs_d_une_entree_sont_exacts() {
        let d = bac("attributs-exacts");
        std::fs::write(d.join("f"), b"x").unwrap();
        let fichier = Metadata::from_just_metadata(std::fs::metadata(d.join("f")).unwrap());
        let dossier = Metadata::from_just_metadata(std::fs::metadata(&d).unwrap());
        let archive = FileAttributes::FILE_ATTRIBUTE_ARCHIVE;
        let repertoire = FileAttributes::FILE_ATTRIBUTE_DIRECTORY;
        let cache = FileAttributes::FILE_ATTRIBUTE_HIDDEN;
        assert_eq!(attributs(&fichier, "f"), archive);
        assert_eq!(
            attributs(&fichier, ".cache"),
            archive.clone() | cache.clone()
        );
        assert_eq!(attributs(&dossier, "sous"), repertoire);
        assert_eq!(attributs(&dossier, "."), repertoire);
        assert_eq!(attributs(&dossier, ".."), repertoire);
        assert_eq!(attributs(&dossier, ".git"), repertoire | cache);

        let mut droits = std::fs::metadata(d.join("f")).unwrap().permissions();
        droits.set_readonly(true);
        std::fs::set_permissions(d.join("f"), droits).unwrap();
        let fige = Metadata::from_just_metadata(std::fs::metadata(d.join("f")).unwrap());
        assert_eq!(
            attributs(&fige, "f"),
            archive | FileAttributes::FILE_ATTRIBUTE_READONLY
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un nom du poste peut contenir une étoile (Unix le permet) : après un
    /// littéral manqué, le motif reprend juste après sa propre étoile, sans
    /// la confondre avec celle du nom.
    #[test]
    fn une_etoile_dans_le_nom_ne_trompe_pas_la_reprise_du_motif() {
        assert!(correspond("*?", "a*"));
    }

    /// Le numéro de série du volume distingue deux racines et reste le même
    /// d'une session à l'autre pour une même racine : Windows s'en sert pour
    /// reconnaître un lecteur, et le même numéro pour tous les confondrait.
    #[test]
    fn le_numero_de_serie_distingue_les_racines_et_reste_stable() {
        let a = serie_du_volume(Path::new("/srv/partage-a"));
        let b = serie_du_volume(Path::new("/srv/partage-b"));
        assert_eq!(a, serie_du_volume(Path::new("/srv/partage-a")));
        assert_ne!(a, b);
    }
}
