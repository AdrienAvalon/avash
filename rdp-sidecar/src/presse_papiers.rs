//! Presse-papiers (CLIPRDR) : le dos d'IronRDP, relié à la boucle de session par un canal.

use ironrdp::cliprdr::backend::CliprdrBackend;
use ironrdp::cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardFormatName, ClipboardGeneralCapabilityFlags,
    FileContentsRequest, FileContentsResponse, FileDescriptor, FormatDataRequest,
    FormatDataResponse, LockDataId, OwnedFileContentsResponse, OwnedFormatDataResponse,
};
use ironrdp::core::IntoOwned;

/// Plafond d'un texte du presse-papiers distant relayé à l'interface : au-delà,
/// la webview gèle à le recevoir puis à l'écrire. Partagé par RDP et VNC.
pub(crate) const TEXTE_VERS_INTERFACE_MAX: usize = 8 * 1024 * 1024;

/// Presse-papiers local partagé (texte), alimenté par le front, servi au serveur.
pub(crate) type LocalClip = std::sync::Arc<std::sync::Mutex<Option<String>>>;

/// Requêtes du backend CLIPRDR vers la boucle principale. Le backend est
/// encapsulé dans l'ActiveStage et ne peut pas la rappeler : il passe par ce
/// canal, la boucle exécute l'action SVC correspondante.
#[derive(Debug)]
pub(crate) enum ClipReq {
    /// Annoncer au serveur qu'on a du texte (initiate_copy).
    Advertise,
    /// Servir des données réclamées par le serveur (submit_format_data).
    ServeData(OwnedFormatDataResponse),
    /// Réclamer au serveur les données d'un format (initiate_paste).
    RequestPaste(ClipboardFormatId),
    /// Texte reçu du serveur → à pousser vers le presse-papiers du poste.
    RemoteText(String),
    /// Le presse-papiers distant a changé (nouvelle FormatList, quel que soit
    /// le format annoncé) : toute liste de fichiers offerte auparavant est
    /// caduque, ses verrous côté serveur vont expirer. La boucle l'oublie et
    /// demande au front d'effacer la pastille, sauf réception en cours.
    PressePapiersDistantChange,
    /// Le distant a copié des fichiers : leur liste (chemins partiellement
    /// assainis par IronRDP, revalidés composant par composant à la réception,
    /// cf. `fichiers::composant_sur`) et le verrou posé sur son presse-papiers,
    /// à porter dans les requêtes de contenu.
    FichiersDistants(Vec<FileDescriptor>, Option<u32>),
    /// Un morceau de fichier demandé au distant est arrivé (`None` : refus).
    ContenuRecu(u32, Option<Vec<u8>>),
    /// Le distant réclame un morceau d'un fichier que le poste lui a offert.
    ServirContenu(FileContentsRequest),
    /// Même requête, mais le partage est coupé : la réponse d'erreur est déjà
    /// prête, la boucle n'a plus qu'à l'écrire sur le canal CLIPRDR. Sans elle,
    /// le distant attendrait son `stream_id` jusqu'à son propre délai d'attente.
    RefuserContenu(OwnedFileContentsResponse),
    /// Le distant verrouille (ou libère) la liste offerte : la boucle garde une
    /// copie de l'offre sous cet identifiant, servie même si l'offre change.
    Verrou(LockDataId),
    Deverrou(LockDataId),
}

/// Pont entre le canal CLIPRDR et le presse-papiers du poste (via le front) :
/// texte (CF_UNICODETEXT) et fichiers (FileGroupDescriptorW par flux).
#[derive(Debug)]
pub(crate) struct ClipBackend {
    pub(crate) local_text: LocalClip,
    pub(crate) tx: tokio::sync::mpsc::UnboundedSender<ClipReq>,
    /// Le partage de presse-papiers est-il autorisé ? Piloté par l'interface
    /// (message `[12]`), dans les **deux** sens : un bureau hostile pourrait
    /// sinon remplacer le presse-papiers du poste et faire coller sa propre
    /// commande dans un terminal local.
    pub(crate) partage: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

ironrdp::core::impl_as_any!(ClipBackend);

impl ClipBackend {
    pub(crate) fn partage_actif(&self) -> bool {
        self.partage.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// La session s'est ouverte par NLA. xrdp n'en a pas, et rend tel quel le texte
/// reçu : un CRLF y ferait des `^M` et des lignes doublées dans un terminal. Un
/// processus ne tient qu'une session.
pub(crate) static PAR_NLA: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Le texte du poste, pour le serveur : Windows veut des fins de ligne en CRLF
/// (sans elles, son vieux Bloc-notes colle tout sur une ligne), xrdp le texte seul.
fn pour_le_bureau(texte: String, par_nla: bool) -> String {
    if par_nla {
        en_crlf(&texte)
    } else {
        texte
    }
}

fn en_crlf(texte: &str) -> String {
    texte.replace("\r\n", "\n").replace('\n', "\r\n")
}

/// Le texte du bureau tel que le poste l'attend : des LF, sauf sous Windows.
fn du_bureau(texte: String) -> String {
    if cfg!(windows) {
        texte
    } else {
        texte.replace("\r\n", "\n")
    }
}

#[cfg(test)]
#[test]
fn les_fins_de_ligne_suivent_celui_qui_colle() {
    assert_eq!(pour_le_bureau("a\nb\r\nc".into(), true), "a\r\nb\r\nc");
    assert_eq!(pour_le_bureau("a\nb".into(), false), "a\nb");
    #[cfg(not(windows))]
    assert_eq!(du_bureau("a\r\nb".into()), "a\nb");
}

/// Le format « liste de fichiers » parmi ceux qu'annonce le distant, s'il y est.
pub(crate) fn format_liste_de_fichiers(formats: &[ClipboardFormat]) -> Option<ClipboardFormatId> {
    formats
        .iter()
        .find(|f| {
            f.name
                .as_ref()
                .is_some_and(|n| n.value() == ClipboardFormatName::FILE_LIST.value())
        })
        .map(|f| f.id)
}

impl CliprdrBackend for ClipBackend {
    #[allow(clippy::unnecessary_literal_bound)]
    fn temporary_directory(&self) -> &str {
        "."
    }
    /// Les fichiers passent en flux (`STREAM_FILECLIP_ENABLED`), le distant
    /// peut verrouiller notre liste (`CAN_LOCK_CLIPDATA`), les fichiers de
    /// plus de 2 Gio ont droit à leur position (`HUGE_FILE_SUPPORT_ENABLED`),
    /// et jamais de chemin absolu dans une liste (`FILECLIP_NO_FILE_PATHS`).
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED
            | ClipboardGeneralCapabilityFlags::CAN_LOCK_CLIPDATA
            | ClipboardGeneralCapabilityFlags::HUGE_FILE_SUPPORT_ENABLED
            | ClipboardGeneralCapabilityFlags::FILECLIP_NO_FILE_PATHS
    }
    fn on_ready(&mut self) {
        if self.partage_actif() && self.local_text.lock().is_ok_and(|t| t.is_some()) {
            let _ = self.tx.send(ClipReq::Advertise);
        }
    }
    fn on_request_format_list(&mut self) {
        if self.partage_actif() {
            let _ = self.tx.send(ClipReq::Advertise);
        }
    }
    fn on_process_negotiated_capabilities(&mut self, _caps: ClipboardGeneralCapabilityFlags) {}
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        if !self.partage_actif() {
            return; // on ne réclame même pas les données au serveur
        }
        // Une nouvelle FormatList : le presse-papiers distant a changé, quel
        // que soit le format qui suit. Toute liste de fichiers déjà offerte est
        // caduque (verrous bientôt expirés). On le signale AVANT de réclamer le
        // nouveau contenu, pour que la boucle invalide la liste puis la remette
        // si c'est encore une liste de fichiers : sinon, après une copie de
        // texte ou d'image, la pastille « N fichiers copiés » resterait.
        let _ = self.tx.send(ClipReq::PressePapiersDistantChange);
        // Des fichiers : on demande leur liste (noms et tailles, quelques
        // kilooctets), jamais leur contenu ; c'est l'utilisateur qui décide de
        // recevoir, depuis l'interface. Du texte : on le demande tel quel.
        if let Some(id) = format_liste_de_fichiers(formats) {
            let _ = self.tx.send(ClipReq::RequestPaste(id));
        } else if formats
            .iter()
            .any(|f| f.id == ClipboardFormatId::CF_UNICODETEXT)
        {
            let _ = self
                .tx
                .send(ClipReq::RequestPaste(ClipboardFormatId::CF_UNICODETEXT));
        }
    }
    fn on_format_data_request(&mut self, req: FormatDataRequest) {
        let resp = if self.partage_actif() && req.format == ClipboardFormatId::CF_UNICODETEXT {
            match self.local_text.lock().ok().and_then(|t| t.clone()) {
                Some(text) => {
                    let par_nla = PAR_NLA.load(std::sync::atomic::Ordering::Relaxed);
                    FormatDataResponse::new_unicode_string(&pour_le_bureau(text, par_nla))
                        .into_owned()
                }
                None => FormatDataResponse::new_error().into_owned(),
            }
        } else {
            FormatDataResponse::new_error().into_owned()
        };
        let _ = self.tx.send(ClipReq::ServeData(resp));
    }
    fn on_format_data_response(&mut self, resp: FormatDataResponse<'_>) {
        if !resp.is_error() {
            if let Ok(text) = resp.to_unicode_string() {
                let text = du_bureau(text);
                // Plafond de TRANSMISSION au front (8 Mio) : on ne pousse pas un
                // presse-papiers déraisonnable vers l'interface. La borne
                // d'allocation est en amont, dans `ironrdp-svc` (dechunkify,
                // REASSEMBLAGE_MAX à 16 Mio) : ici, `text` est déjà décodé.
                if text.len() <= TEXTE_VERS_INTERFACE_MAX {
                    let _ = self.tx.send(ClipReq::RemoteText(text));
                }
            }
        }
    }
    fn on_remote_file_list(&mut self, files: &[FileDescriptor], clip_data_id: Option<u32>) {
        if self.partage_actif() {
            let _ = self
                .tx
                .send(ClipReq::FichiersDistants(files.to_vec(), clip_data_id));
        }
    }
    fn on_file_contents_request(&mut self, req: FileContentsRequest) {
        // Partage coupé : on répond quand même, par une erreur, comme le fait
        // `on_format_data_request` pour le texte : abandonner la requête
        // laisserait le distant attendre son `stream_id` jusqu'à son délai.
        let req = if self.partage_actif() {
            ClipReq::ServirContenu(req)
        } else {
            ClipReq::RefuserContenu(FileContentsResponse::new_error(req.stream_id).into_owned())
        };
        let _ = self.tx.send(req);
    }
    fn on_file_contents_response(&mut self, resp: FileContentsResponse<'_>) {
        let donnees = (!resp.is_error()).then(|| resp.data().to_vec());
        let _ = self
            .tx
            .send(ClipReq::ContenuRecu(resp.stream_id(), donnees));
    }
    fn on_lock(&mut self, id: LockDataId) {
        let _ = self.tx.send(ClipReq::Verrou(id));
    }
    fn on_unlock(&mut self, id: LockDataId) {
        let _ = self.tx.send(ClipReq::Deverrou(id));
    }
}

#[cfg(test)]
mod tests_formats {
    use super::format_liste_de_fichiers;
    use ironrdp::cliprdr::pdu::{ClipboardFormat, ClipboardFormatId, ClipboardFormatName};

    /// Le distant choisit l'identifiant de son format de liste : seul le nom
    /// « FileGroupDescriptorW » le désigne.
    #[test]
    fn la_liste_de_fichiers_se_reconnait_a_son_nom() {
        let formats = [
            ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT),
            ClipboardFormat::new(ClipboardFormatId::new(0xC0A1))
                .with_name(ClipboardFormatName::FILE_LIST),
        ];
        assert_eq!(
            format_liste_de_fichiers(&formats),
            Some(ClipboardFormatId::new(0xC0A1))
        );
        assert_eq!(format_liste_de_fichiers(&formats[..1]), None);
    }
}

#[cfg(test)]
mod tests_partage_coupe {
    use super::{ClipBackend, ClipReq, LocalClip};
    use ironrdp::cliprdr::backend::CliprdrBackend;
    use ironrdp::cliprdr::pdu::{FileContentsFlags, FileContentsRequest};

    fn backend(partage: bool) -> (ClipBackend, tokio::sync::mpsc::UnboundedReceiver<ClipReq>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let dos = ClipBackend {
            local_text: LocalClip::default(),
            tx,
            partage: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(partage)),
        };
        (dos, rx)
    }

    fn requete(stream_id: u32) -> FileContentsRequest {
        FileContentsRequest {
            stream_id,
            index: 0,
            flags: FileContentsFlags::RANGE,
            position: 0,
            requested_size: 1024,
            data_id: None,
        }
    }

    /// Partage coupé pendant que le distant colle des fichiers : sa requête
    /// reçoit une erreur, comme le chemin texte, au lieu de rester sans réponse.
    #[test]
    fn le_partage_coupe_refuse_le_contenu_au_lieu_de_se_taire() {
        let (mut dos, mut rx) = backend(false);
        dos.on_file_contents_request(requete(42));
        let recu = rx
            .try_recv()
            .expect("le partage coupé doit répondre, pas abandonner la requête");
        match recu {
            ClipReq::RefuserContenu(resp) => {
                assert!(resp.is_error(), "la réponse doit signaler l'échec");
                assert_eq!(resp.stream_id(), 42, "sur le flux demandé");
            }
            autre => panic!("attendu un refus explicite, reçu {autre:?}"),
        }
    }

    /// Le garde-fou ne doit pas non plus manger le cas normal : partage actif,
    /// la requête part bien vers la boucle qui lit le fichier offert.
    #[test]
    fn le_partage_actif_transmet_toujours_la_requete_de_contenu() {
        let (mut dos, mut rx) = backend(true);
        dos.on_file_contents_request(requete(7));
        match rx.try_recv().expect("la requête doit être transmise") {
            ClipReq::ServirContenu(req) => assert_eq!(req.stream_id, 7),
            autre => panic!("attendu ServirContenu, reçu {autre:?}"),
        }
    }
}
