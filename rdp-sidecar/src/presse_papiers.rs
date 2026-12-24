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

/// Plus long message du canal du presse-papiers : la borne de réassemblage
/// d'`ironrdp-svc` (`REASSEMBLAGE_MAX`), qui rend au-delà une erreur fatale à la
/// session. Il suffit pour cela de copier là-bas un grand journal : le texte est
/// réclamé d'office, et voyage en UTF-16.
const MESSAGE_MAX: u32 = 16 * 1024 * 1024;

/// Un morceau d'un message trop long du presse-papiers, à écarter avant la
/// bibliothèque.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TropLong {
    /// La suite arrive.
    Suite,
    /// Le dernier morceau : c'est le moment de le dire à l'interface.
    Fin,
}

/// Cette trame porte-t-elle un morceau d'un message trop long du canal
/// `presse_papiers` ? Chaque morceau redit la longueur du message entier
/// (MS-RDPBCGR 2.2.6.1.1) : rien à retenir d'une trame à l'autre. Les autres
/// canaux gardent l'erreur, un message pareil n'y a pas de cause honnête.
pub(crate) fn morceau_trop_long(
    action: ironrdp::pdu::Action,
    trame: &[u8],
    presse_papiers: Option<u16>,
) -> Option<TropLong> {
    use ironrdp::pdu::rdp::vc::{ChannelControlFlags, ChannelPduHeader};
    if action != ironrdp::pdu::Action::X224 {
        return None;
    }
    let ctx = ironrdp::pdu::mcs::decode_send_data_indication(trame).ok()?;
    if Some(ctx.channel_id) != presse_papiers {
        return None;
    }
    let entete: ChannelPduHeader = ironrdp::core::decode(ctx.user_data).ok()?;
    (entete.length > MESSAGE_MAX).then(|| {
        if entete.flags.contains(ChannelControlFlags::FLAG_LAST) {
            TropLong::Fin
        } else {
            TropLong::Suite
        }
    })
}

/// Les formats que le poste annonce à la connexion : du texte s'il en a donné
/// un, rien sinon. Annoncer un texte qu'on n'a pas remplace le presse-papiers
/// d'une session reprise par une promesse que rien ne tient.
pub(crate) fn formats_du_poste(texte: &LocalClip) -> Vec<ClipboardFormat> {
    if texte.lock().is_ok_and(|t| t.is_some()) {
        vec![ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)]
    } else {
        Vec::new()
    }
}

/// La liste de fichiers que le distant a copiée pendant une réception, pas
/// encore réclamée.
///
/// IronRDP contrôle chaque requête de contenu contre la dernière liste REÇUE,
/// sans regarder le verrou qu'elle nomme : réclamer la seconde liste ferait
/// refuser la suite de la première. Tant qu'elle n'est pas réclamée, il n'a
/// aucune liste à opposer, et le verrou suffit au serveur pour servir la bonne.
#[derive(Debug, Default)]
pub(crate) struct ListeDifferee(Option<ClipboardFormatId>);

impl ListeDifferee {
    /// Le format à réclamer tout de suite, ou `None` quand il attend la fin de la
    /// réception. Le texte ne touche pas à la liste : il n'attend jamais.
    pub(crate) fn demander(
        &mut self,
        format: ClipboardFormatId,
        reception_en_cours: bool,
    ) -> Option<ClipboardFormatId> {
        if reception_en_cours && format != ClipboardFormatId::CF_UNICODETEXT {
            self.0 = Some(format);
            return None;
        }
        Some(format)
    }

    /// Le distant a copié autre chose : la liste en attente n'existe plus.
    pub(crate) fn oublier(&mut self) {
        self.0 = None;
    }

    /// La réception est finie : le format à réclamer maintenant, s'il y en a un.
    pub(crate) fn reprendre(&mut self) -> Option<ClipboardFormatId> {
        self.0.take()
    }
}

/// Presse-papiers local partagé (texte), alimenté par le front, servi au serveur.
pub(crate) type LocalClip = std::sync::Arc<std::sync::Mutex<Option<String>>>;

/// Requêtes du backend CLIPRDR vers la boucle principale. Le backend est
/// encapsulé dans l'ActiveStage et ne peut pas la rappeler : il passe par ce
/// canal, la boucle exécute l'action SVC correspondante.
#[derive(Debug)]
pub(crate) enum ClipReq {
    /// Annoncer au serveur ce qu'a le poste (initiate_copy), voir
    /// [`formats_du_poste`].
    Advertise,
    /// Servir des données réclamées par le serveur (submit_format_data).
    ServeData(OwnedFormatDataResponse),
    /// Réclamer au serveur les données d'un format (initiate_paste).
    RequestPaste(ClipboardFormatId),
    /// Texte reçu du serveur → à pousser vers le presse-papiers du poste.
    RemoteText(String),
    /// Texte reçu du serveur, trop long pour l'interface : écarté, et dit.
    TexteTropLong,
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
                } else {
                    let _ = self.tx.send(ClipReq::TexteTropLong);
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

#[cfg(test)]
mod tests_du_canal {
    use super::*;
    use crate::fichiers::{self, Reception};
    use ironrdp::cliprdr::pdu::{ClipboardPdu, FormatList, FormatListResponse, PackedFileList};
    use ironrdp::cliprdr::CliprdrClient;
    use ironrdp::core::encode_vec;
    use ironrdp::pdu::mcs::SendDataIndication;
    use ironrdp::pdu::x224::X224;
    use ironrdp::pdu::Action;
    use ironrdp::svc::SvcProcessor as _;

    type Demandes = tokio::sync::mpsc::UnboundedReceiver<ClipReq>;

    /// Le canal du presse-papiers tel que la session le monte, prêt.
    fn canal() -> (CliprdrClient, Demandes) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut c = CliprdrClient::new(Box::new(ClipBackend {
            local_text: LocalClip::default(),
            tx,
            partage: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
        }));
        dit(&mut c, &ClipboardPdu::MonitorReady);
        dit(
            &mut c,
            &ClipboardPdu::FormatListResponse(FormatListResponse::Ok),
        );
        (c, rx)
    }

    fn dit(c: &mut CliprdrClient, p: &ClipboardPdu<'_>) {
        c.process(&encode_vec(p).unwrap()).unwrap();
    }

    fn format_de_liste() -> ClipboardFormatId {
        ClipboardFormatId::new(0xC0A1)
    }

    /// Le distant copie des fichiers ; ce que le dos en demande.
    fn copier_la_bas(c: &mut CliprdrClient) {
        let formats =
            [ClipboardFormat::new(format_de_liste()).with_name(ClipboardFormatName::FILE_LIST)];
        dit(
            c,
            &ClipboardPdu::FormatList(FormatList::new_unicode(&formats, true).unwrap()),
        );
    }

    /// La liste réclamée arrive : celle que la session présente, et son verrou.
    fn servir_la_liste(
        c: &mut CliprdrClient,
        rx: &mut Demandes,
        fichiers: &[(&str, u64)],
    ) -> (Vec<FileDescriptor>, Option<u32>) {
        c.initiate_paste(format_de_liste()).unwrap();
        let liste = PackedFileList {
            files: fichiers
                .iter()
                .map(|(n, t)| FileDescriptor::new(*n).with_file_size(*t))
                .collect(),
        };
        dit(
            c,
            &ClipboardPdu::FormatDataResponse(FormatDataResponse::new_file_list(&liste).unwrap()),
        );
        while let Ok(r) = rx.try_recv() {
            if let ClipReq::FichiersDistants(l, v) = r {
                return (l, v);
            }
        }
        panic!("aucune liste");
    }

    /// Une seconde copie de fichiers là-bas, plus petite, pendant une réception :
    /// la première va à son terme, puis la seconde se réclame.
    #[tokio::test]
    async fn une_seconde_copie_laisse_finir_la_reception_en_cours() {
        let (mut c, mut rx) = canal();
        let morceau = u64::from(fichiers::MORCEAU);
        copier_la_bas(&mut c);
        let (liste, verrou) =
            servir_la_liste(&mut c, &mut rx, &[("a.txt", 5), ("film.mkv", 10 * morceau)]);
        assert!(verrou.is_some());
        let d = std::env::temp_dir().join(format!("avash-seconde-copie-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut r = Reception::nouvelle(d.clone(), liste, verrou, 1);
        let mut differee = ListeDifferee::default();
        let mut file: std::collections::VecDeque<_> = r.demarrer().await.into();
        let mut servies = 0;
        while let Some(q) = file.pop_front() {
            if servies == 3 {
                copier_la_bas(&mut c);
                // Le dos réclame par la session, qui retient la demande.
                while let Ok(demande) = rx.try_recv() {
                    if let ClipReq::RequestPaste(f) = demande {
                        if let Some(f) = differee.demander(f, !r.terminee()) {
                            c.initiate_paste(f).unwrap();
                            servir_la_liste(&mut c, &mut rx, &[("note.txt", 12)]);
                        }
                    }
                }
            }
            let (flux, n) = (q.stream_id, q.requested_size as usize);
            c.request_file_contents(q).expect("la requête part");
            servies += 1;
            file.extend(r.recevoir(flux, Some(&vec![7u8; n])).await);
        }
        assert!(r.terminee());
        assert!(r.erreurs().is_empty(), "{:?}", r.erreurs());
        assert_eq!(
            std::fs::metadata(d.join("film.mkv")).unwrap().len(),
            10 * morceau
        );
        // La seconde liste se propose à son tour, sous son propre verrou.
        assert_eq!(differee.reprendre(), Some(format_de_liste()));
        let (seconde, autre) = servir_la_liste(&mut c, &mut rx, &[("note.txt", 12)]);
        assert_eq!(seconde[0].name, "note.txt");
        assert_ne!(autre, verrou);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Seule une liste de fichiers attend, et une copie plus récente l'annule.
    #[test]
    fn seule_une_liste_de_fichiers_attend_la_fin_d_une_reception() {
        let mut l = ListeDifferee::default();
        let texte = ClipboardFormatId::CF_UNICODETEXT;
        assert_eq!(l.demander(texte, true), Some(texte));
        assert_eq!(
            l.demander(format_de_liste(), false),
            Some(format_de_liste())
        );
        assert_eq!(l.reprendre(), None);
        assert_eq!(l.demander(format_de_liste(), true), None);
        l.oublier();
        assert_eq!(l.reprendre(), None);
    }

    /// Les trames d'une réponse de presse-papiers de `caracteres` lettres, en
    /// morceaux de 1600 octets, comme un serveur les envoie.
    fn trames(caracteres: usize) -> Vec<Vec<u8>> {
        let pdu = encode_vec(&ClipboardPdu::FormatDataResponse(
            FormatDataResponse::new_unicode_string(&"a".repeat(caracteres)),
        ))
        .unwrap();
        let total = u32::try_from(pdu.len()).unwrap();
        let n = pdu.chunks(1600).count();
        pdu.chunks(1600)
            .enumerate()
            .map(|(i, m)| {
                let drapeaux = 0x10u32 | u32::from(i == 0) | (u32::from(i + 1 == n) << 1);
                let mut o = total.to_le_bytes().to_vec();
                o.extend_from_slice(&drapeaux.to_le_bytes());
                o.extend_from_slice(m);
                encode_vec(&X224(SendDataIndication {
                    initiator_id: 1002,
                    channel_id: 1005,
                    user_data: std::borrow::Cow::Owned(o),
                }))
                .unwrap()
            })
            .collect()
    }

    /// Un grand texte copié là-bas est écarté morceau par morceau et se dit, au
    /// lieu de fermer la session ; à la borne même, la bibliothèque le prend.
    #[test]
    fn un_texte_trop_long_copie_la_bas_est_ecarte_sans_fermer_la_session() {
        // Huit octets d'en-tête et deux de fin : le message fait 16 Mio juste.
        let a_la_borne = (MESSAGE_MAX as usize - 10) / 2;
        let (c, mut rx) = canal();
        let mut voie = ironrdp::svc::StaticVirtualChannel::new(c);
        while rx.try_recv().is_ok() {}
        let mut servir = |caracteres| {
            let mut fins = 0;
            for t in trames(caracteres) {
                match morceau_trop_long(Action::X224, &t, Some(1005)) {
                    Some(TropLong::Fin) => fins += 1,
                    Some(TropLong::Suite) => {}
                    None => {
                        let ctx = ironrdp::pdu::mcs::decode_send_data_indication(&t).unwrap();
                        voie.process(ctx.user_data).expect("la session vit");
                    }
                }
            }
            fins
        };
        assert_eq!(servir(a_la_borne), 0);
        assert_eq!(servir(a_la_borne + 1), 1, "écarté, et dit une fois");
        assert_eq!(servir(3), 0, "le canal sert toujours");
        assert!(matches!(rx.try_recv(), Ok(ClipReq::RemoteText(t)) if t.len() == a_la_borne));
        assert!(matches!(rx.try_recv(), Ok(ClipReq::RemoteText(t)) if t == "aaa"));
    }

    /// Un texte accentué passe le canal et dépasse ce que l'interface prend : il
    /// se dit aussi, au lieu de disparaître.
    #[test]
    fn un_texte_trop_long_pour_l_interface_se_dit() {
        let (mut c, mut rx) = canal();
        while rx.try_recv().is_ok() {}
        let texte = "é".repeat(TEXTE_VERS_INTERFACE_MAX / 2 + 1);
        dit(
            &mut c,
            &ClipboardPdu::FormatDataResponse(FormatDataResponse::new_unicode_string(&texte)),
        );
        assert!(matches!(rx.try_recv(), Ok(ClipReq::TexteTropLong)));
        assert!(rx.try_recv().is_err());
    }

    /// Les autres canaux, et le chemin rapide, ne sont pas du ressort de ce tri.
    #[test]
    fn le_tri_ne_regarde_que_le_canal_du_presse_papiers() {
        let t = &trames(9_000_000)[0];
        let trie = |a, canal| morceau_trop_long(a, t, canal);
        assert_eq!(trie(Action::X224, Some(1005)), Some(TropLong::Suite));
        assert_eq!(trie(Action::X224, Some(1004)), None);
        assert_eq!(trie(Action::X224, None), None);
        assert_eq!(trie(Action::FastPath, Some(1005)), None);
    }

    /// Un poste qui n'a donné aucun texte n'en annonce pas : une session xrdp
    /// reprise garde son presse-papiers.
    #[test]
    fn sans_texte_du_poste_rien_n_est_annonce() {
        let texte = LocalClip::default();
        assert!(formats_du_poste(&texte).is_empty());
        *texte.lock().unwrap() = Some("x".to_owned());
        let formats = formats_du_poste(&texte);
        assert_eq!(formats.len(), 1);
        assert_eq!(formats[0].id, ClipboardFormatId::CF_UNICODETEXT);
        // La liste vide se code : la poignée du canal aboutit sans texte.
        let mut c = canal().0;
        assert!(c
            .initiate_copy(&formats_du_poste(&LocalClip::default()))
            .is_ok());
    }
}
