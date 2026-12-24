use futures::TryStreamExt;
use tokio_stream::wrappers::ReceiverStream;

use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{
        mpsc::{
            channel,
            error::{TryRecvError, TrySendError},
            Receiver, Sender,
        },
        oneshot, Mutex,
    },
};
use tokio_util::compat::*;
use tracing::*;

use crate::{codec, PixelFormat, Rect, VncEncoding, VncError, VncEvent, X11Event};
const CHANNEL_SIZE: usize = 4096;

#[cfg(not(target_arch = "wasm32"))]
use tokio::spawn;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen_futures::spawn_local as spawn;

use super::messages::{jeter, ClientMsg, ServerMsg};

struct ImageRect {
    rect: Rect,
    /// Le numéro de codage tel que reçu ; jugé par [`codage_admis`].
    encoding: u32,
}

impl From<[u8; 12]> for ImageRect {
    fn from(buf: [u8; 12]) -> Self {
        Self {
            rect: Rect {
                x: ((buf[0] as u16) << 8) | buf[1] as u16,
                y: ((buf[2] as u16) << 8) | buf[3] as u16,
                width: ((buf[4] as u16) << 8) | buf[5] as u16,
                height: ((buf[6] as u16) << 8) | buf[7] as u16,
            },
            encoding: ((buf[8] as u32) << 24)
                | ((buf[9] as u32) << 16)
                | ((buf[10] as u32) << 8)
                | (buf[11] as u32),
        }
    }
}

/// Le codage d'un rectangle, s'il fait partie de ceux que le client a
/// annoncés (Raw est toujours admis : la RFC 6143 l'impose à tout client).
///
/// Portage avash : la boucle de lecture décodait tout codage qu'elle
/// connaissait, annoncé ou non, et lisait un codage inconnu comme du Raw. Un
/// serveur atteignait ainsi des décodeurs que le client n'a jamais demandés
/// (Tight, TRLE, curseur), et leurs défauts avec eux.
fn codage_admis(brut: u32, annonces: &[VncEncoding]) -> Result<VncEncoding, VncError> {
    let codage = VncEncoding::try_from(brut)
        .map_err(|n| VncError::General(format!("le serveur emploie un codage inconnu ({n})")))?;
    if codage == VncEncoding::Raw || annonces.contains(&codage) {
        Ok(codage)
    } else {
        Err(VncError::General(format!(
            "le serveur emploie un codage que le client n'a pas annoncé ({codage:?})"
        )))
    }
}

impl ImageRect {
    async fn read<S>(reader: &mut S) -> Result<Self, VncError>
    where
        S: AsyncRead + Unpin,
    {
        let mut rect_buf = [0_u8; 12];
        reader.read_exact(&mut rect_buf).await?;
        Ok(rect_buf.into())
    }
}

/// Plus grande résolution acceptée d'un serveur, dans chaque dimension. Au-delà,
/// le cadre ne tient dans aucune mémoire raisonnable (65535 × 65535 × 4 = 17 Gio)
/// et le client refuse la session plutôt que de la laisser mourir plus loin.
pub const TAILLE_MAX_CADRE: u16 = 8192;

fn resolution_sure(width: u16, height: u16) -> Result<(), VncError> {
    if width == 0 || height == 0 || width > TAILLE_MAX_CADRE || height > TAILLE_MAX_CADRE {
        return Err(VncError::General(format!(
            "le serveur annonce une résolution inacceptable ({width}x{height})"
        )));
    }
    Ok(())
}

/// Un rectangle de mise à jour doit tenir dans le cadre annoncé : les
/// décodeurs allouent à sa taille avant de lire, et le client le peint sans
/// autre garde.
fn rect_dans_le_cadre(rect: &Rect, screen: (u16, u16)) -> Result<(), VncError> {
    let tient = u32::from(rect.x) + u32::from(rect.width) <= u32::from(screen.0)
        && u32::from(rect.y) + u32::from(rect.height) <= u32::from(screen.1);
    if tient {
        Ok(())
    } else {
        Err(VncError::General(format!(
            "rectangle hors du cadre : {}x{} en ({}, {}) pour un cadre de {}x{}",
            rect.width, rect.height, rect.x, rect.y, screen.0, screen.1
        )))
    }
}

/// Émet une erreur dans la file si la tâche de décodage se termine sans être
/// passée par sa sortie normale (panique d'un décodeur).
struct GardeDecodage {
    tx: Option<Sender<VncEvent>>,
}

impl GardeDecodage {
    fn desarmer(&mut self) {
        self.tx = None;
    }
}

impl Drop for GardeDecodage {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.try_send(VncEvent::Error(
                "le décodage de l'image s'est interrompu (donnée illisible)".to_owned(),
            ));
        }
    }
}

struct VncInner {
    name: String,
    screen: (u16, u16),
    input_ch: Sender<ClientMsg>,
    /// Absent une fois pris par [`VncClient::take_events`].
    output_ch: Option<Receiver<VncEvent>>,
    decoding_stop: Option<oneshot::Sender<()>>,
    net_conn_stop: Option<oneshot::Sender<()>>,
    closed: bool,
    /// Le serveur a envoyé un `ServerCutText` en UTF-8 : le texte du poste
    /// lui part désormais en UTF-8. Posé par la boucle de lecture.
    utf8_vu: Arc<AtomicBool>,
    /// Portage avash : le serveur a annoncé les touches étendues de QEMU.
    touches_qemu: Arc<AtomicBool>,
}

/// The instance of a connected vnc client
///
impl VncInner {
    async fn new<S>(
        mut stream: S,
        shared: bool,
        mut pixel_format: Option<PixelFormat>,
        encodings: Vec<VncEncoding>,
    ) -> Result<Self, VncError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (conn_ch_tx, conn_ch_rx) = channel(CHANNEL_SIZE);
        let (input_ch_tx, input_ch_rx) = channel(CHANNEL_SIZE);
        let (output_ch_tx, output_ch_rx) = channel(CHANNEL_SIZE);
        let (decoding_stop_tx, decoding_stop_rx) = oneshot::channel();
        let (net_conn_stop_tx, net_conn_stop_rx) = oneshot::channel();
        let utf8_vu = Arc::new(AtomicBool::new(false));
        let touches_qemu = Arc::new(AtomicBool::new(false));
        let touches_qemu_lecture = Arc::clone(&touches_qemu);
        // Posé par la boucle réseau quand ELLE met fin au flux : seule cette
        // fin-là est une fermeture, toute autre fin de lecture du décodeur est
        // un défaut à signaler.
        let fin_reseau = Arc::new(AtomicBool::new(false));
        let fin_reseau_vue = fin_reseau.clone();
        let utf8_vu_lecture = Arc::clone(&utf8_vu);

        trace!("client init msg");
        send_client_init(&mut stream, shared).await?;

        trace!("server init msg");
        let (name, (width, height)) =
            read_server_init(&mut stream, &mut pixel_format, &|e| async {
                output_ch_tx.send(e).await?;
                Ok(())
            })
            .await?;

        resolution_sure(width, height)?;

        trace!("client encodings: {:?}", encodings);
        let annonces = encodings.clone();
        send_client_encoding(&mut stream, encodings).await?;

        trace!("Require the first frame");
        input_ch_tx
            .send(ClientMsg::FramebufferUpdateRequest(
                Rect {
                    x: 0,
                    y: 0,
                    width,
                    height,
                },
                0,
            ))
            .await?;

        // start the decoding thread
        let garde_tx = output_ch_tx.clone();
        spawn(async move {
            trace!("Decoding thread starts");
            // Portage avash : si la tâche meurt sur une panique, la file se
            // fermait sans erreur, ce que l'appelant prend pour une fin voulue.
            let mut garde = GardeDecodage { tx: Some(garde_tx) };
            let mut conn_ch_rx = {
                let conn_ch_rx = ReceiverStream::new(conn_ch_rx).into_async_read();
                FuturesAsyncReadCompatExt::compat(conn_ch_rx)
            };

            let output_func = |e| async {
                output_ch_tx.send(e).await?;
                Ok(())
            };

            let pf = pixel_format.as_ref().unwrap();
            if let Err(e) = asycn_vnc_read_loop(
                &mut conn_ch_rx,
                pf,
                (width, height),
                &output_func,
                decoding_stop_rx,
                &utf8_vu_lecture,
                &touches_qemu_lecture,
                &annonces,
            )
            .await
            {
                if let VncError::IoError(e) = e {
                    if e.kind() == std::io::ErrorKind::UnexpectedEof
                        && fin_reseau_vue.load(Ordering::Acquire)
                    {
                        // La boucle réseau a fermé le pont : fin de la
                        // connexion, rien à signaler ici.
                    } else {
                        error!("Error occurs during the decoding {:?}", e);
                        let _ = output_func(VncEvent::Error(e.to_string())).await;
                    }
                } else {
                    error!("Error occurs during the decoding {:?}", e);
                    let _ = output_func(VncEvent::Error(e.to_string())).await;
                }
            }
            garde.desarmer();
            trace!("Decoding thread stops");
        });

        // start the traffic process thread
        spawn(async move {
            trace!("Net Connection thread starts");
            let _ = async_connection_process_loop(
                stream,
                input_ch_rx,
                conn_ch_tx,
                net_conn_stop_rx,
                &fin_reseau,
            )
            .await;
            trace!("Net Connection thread stops");
        });

        info!("VNC Client {name} starts");
        Ok(Self {
            name,
            screen: (width, height),
            input_ch: input_ch_tx,
            output_ch: Some(output_ch_rx),
            decoding_stop: Some(decoding_stop_tx),
            net_conn_stop: Some(net_conn_stop_tx),
            closed: false,
            utf8_vu,
            touches_qemu,
        })
    }

    async fn input(&mut self, event: X11Event) -> Result<(), VncError> {
        if self.closed {
            Err(VncError::ClientNotRunning)
        } else {
            let msg = match event {
                X11Event::Refresh => ClientMsg::FramebufferUpdateRequest(
                    Rect {
                        x: 0,
                        y: 0,
                        width: self.screen.0,
                        height: self.screen.1,
                    },
                    1,
                ),
                X11Event::FullRefresh => ClientMsg::FramebufferUpdateRequest(
                    Rect {
                        x: 0,
                        y: 0,
                        width: self.screen.0,
                        height: self.screen.1,
                    },
                    0, // non-incremental: server sends entire framebuffer
                ),
                X11Event::KeyEvent(key) => {
                    match key.scancode.filter(|_| self.touches_qemu.load(Ordering::Relaxed)) {
                        Some(s) => ClientMsg::ToucheQemu(key.keycode, s, key.down),
                        // Une touche sans keysym (touche morte) ne dit rien à un
                        // serveur qui n'attend que lui.
                        None if key.keycode == 0 => return Ok(()),
                        None => ClientMsg::KeyEvent(key.keycode, key.down),
                    }
                }
                X11Event::PointerEvent(mouse) => {
                    ClientMsg::PointerEvent(mouse.position_x, mouse.position_y, mouse.bottons)
                }
                X11Event::CopyText(text) => {
                    // Au-delà de la borne, l'écriture du message échouerait et
                    // sortirait de la boucle réseau. Écarté avant tout codage :
                    // `text.len()` (UTF-8) majore la taille codée, 1252 comme
                    // UTF-8. L'interface prévient l'utilisateur avant d'envoyer.
                    if text.len() > codec::TEXTE_MAX {
                        warn!(
                            "presse-papiers du poste écarté : {} octets, plus que la borne de {}",
                            text.len(),
                            codec::TEXTE_MAX
                        );
                        return Ok(());
                    }
                    ClientMsg::ClientCutText(text, self.utf8_vu.load(Ordering::Relaxed))
                }
            };
            self.input_ch.send(msg).await?;
            Ok(())
        }
    }

    async fn recv_event(&mut self) -> Result<VncEvent, VncError> {
        if self.closed {
            return Err(VncError::ClientNotRunning);
        }
        let Some(output_ch) = self.output_ch.as_mut() else {
            return Err(VncError::ClientNotRunning);
        };
        match output_ch.recv().await {
            Some(e) => Ok(e),
            None => {
                self.closed = true;
                Err(VncError::ClientNotRunning)
            }
        }
    }

    async fn poll_event(&mut self) -> Result<Option<VncEvent>, VncError> {
        if self.closed {
            return Err(VncError::ClientNotRunning);
        }
        let Some(output_ch) = self.output_ch.as_mut() else {
            return Err(VncError::ClientNotRunning);
        };
        match output_ch.try_recv() {
            Err(TryRecvError::Disconnected) => {
                self.closed = true;
                Err(VncError::ClientNotRunning)
            }
            Err(TryRecvError::Empty) => Ok(None),
            Ok(e) => Ok(Some(e)),
        }
    }

    fn take_events(&mut self) -> Option<Receiver<VncEvent>> {
        self.output_ch.take()
    }

    fn set_screen(&mut self, width: u16, height: u16) {
        self.screen = (width, height);
    }

    /// Stop the VNC engine and release resources
    ///
    fn close(&mut self) -> Result<(), VncError> {
        if self.net_conn_stop.is_some() {
            let net_conn_stop: oneshot::Sender<()> = self.net_conn_stop.take().unwrap();
            let _ = net_conn_stop.send(());
        }
        if self.decoding_stop.is_some() {
            let decoding_stop = self.decoding_stop.take().unwrap();
            let _ = decoding_stop.send(());
        }
        self.closed = true;
        Ok(())
    }
}

impl Drop for VncInner {
    fn drop(&mut self) {
        info!("VNC Client {} stops", self.name);
        let _ = self.close();
    }
}

pub struct VncClient {
    inner: Arc<Mutex<VncInner>>,
}

impl VncClient {
    pub(super) async fn new<S>(
        stream: S,
        shared: bool,
        pixel_format: Option<PixelFormat>,
        encodings: Vec<VncEncoding>,
    ) -> Result<Self, VncError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        Ok(Self {
            inner: Arc::new(Mutex::new(
                VncInner::new(stream, shared, pixel_format, encodings).await?,
            )),
        })
    }

    /// Input a `X11Event` from the frontend
    ///
    pub async fn input(&self, event: X11Event) -> Result<(), VncError> {
        self.inner.lock().await.input(event).await
    }

    /// Receive a `VncEvent` from the engine
    /// This function will block until a `VncEvent` is received
    ///
    pub async fn recv_event(&self) -> Result<VncEvent, VncError> {
        self.inner.lock().await.recv_event().await
    }

    /// polling `VncEvent` from the engine and give it to the client
    ///
    pub async fn poll_event(&self) -> Result<Option<VncEvent>, VncError> {
        self.inner.lock().await.poll_event().await
    }

    /// Stop the VNC engine and release resources
    ///
    pub async fn close(&self) -> Result<(), VncError> {
        self.inner.lock().await.close()
    }

    /// Détache la file des événements du serveur.
    ///
    /// `recv_event` garde le verrou du client pendant toute son attente : une
    /// tâche qui y attend une image empêche toute autre d'envoyer une frappe
    /// ou un mouvement de souris par `input`, jusqu'à ce qu'un événement
    /// arrive. Avec la file en main, l'appelant attend les événements sans
    /// verrou et n'appelle `input` que pour écrire. Après cet appel,
    /// `recv_event` et `poll_event` rendent `ClientNotRunning` ; un second
    /// appel rend `None`.
    pub async fn take_events(&self) -> Option<Receiver<VncEvent>> {
        self.inner.lock().await.take_events()
    }

    /// Nouvelle taille du cadre, annoncée par le serveur (pseudo-codage
    /// DesktopSize). Les demandes de mise à jour (`X11Event::Refresh`)
    /// couvrent le cadre entier : sans cet appel elles gardaient la taille du
    /// début de session, et rien n'arrivait plus au-delà après un
    /// agrandissement.
    pub async fn set_screen(&self, width: u16, height: u16) {
        self.inner.lock().await.set_screen(width, height);
    }
}

impl Clone for VncClient {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

async fn send_client_init<S>(stream: &mut S, shared: bool) -> Result<(), VncError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    trace!("Send shared flag: {}", shared);
    stream.write_u8(shared as u8).await?;
    Ok(())
}

async fn read_server_init<S, F, Fut>(
    stream: &mut S,
    pf: &mut Option<PixelFormat>,
    output_func: &F,
) -> Result<(String, (u16, u16)), VncError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    F: Fn(VncEvent) -> Fut,
    Fut: Future<Output = Result<(), VncError>>,
{
    // +--------------+--------------+------------------------------+
    // | No. of bytes | Type [Value] | Description                  |
    // +--------------+--------------+------------------------------+
    // | 2            | U16          | framebuffer-width in pixels  |
    // | 2            | U16          | framebuffer-height in pixels |
    // | 16           | PIXEL_FORMAT | server-pixel-format          |
    // | 4            | U32          | name-length                  |
    // | name-length  | U8 array     | name-string                  |
    // +--------------+--------------+------------------------------+

    let screen_width = stream.read_u16().await?;
    let screen_height = stream.read_u16().await?;
    let mut send_our_pf = false;

    output_func(VncEvent::SetResolution(
        (screen_width, screen_height).into(),
    ))
    .await?;

    let pixel_format = PixelFormat::read(stream).await?;
    if pf.is_none() {
        output_func(VncEvent::SetPixelFormat(pixel_format)).await?;
        let _ = pf.insert(pixel_format);
    } else {
        send_our_pf = true;
    }

    let name_len = stream.read_u32().await?;
    // La longueur du nom du bureau (name-length, u32 du fil) passe par
    // `codec::tampon`, comme le texte du presse-papiers : allouée directement,
    // une annonce de 0xFFFFFFFF réclamerait 4 Gio avant de lire un octet.
    let mut name_buf = codec::tampon_texte(name_len as usize)?;
    stream.read_exact(&mut name_buf).await?;
    let name = String::from_utf8_lossy(&name_buf).into_owned();

    if send_our_pf {
        trace!("Send customized pixel format {:#?}", pf);
        ClientMsg::SetPixelFormat(*pf.as_ref().unwrap())
            .write(stream)
            .await?;
    }
    Ok((name, (screen_width, screen_height)))
}

async fn send_client_encoding<S>(
    stream: &mut S,
    encodings: Vec<VncEncoding>,
) -> Result<(), VncError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    ClientMsg::SetEncodings(encodings).write(stream).await?;
    Ok(())
}

async fn asycn_vnc_read_loop<S, F, Fut>(
    stream: &mut S,
    pf: &PixelFormat,
    mut screen: (u16, u16),
    output_func: &F,
    mut stop_ch: oneshot::Receiver<()>,
    utf8_vu: &AtomicBool,
    touches_qemu: &AtomicBool,
    annonces: &[VncEncoding],
) -> Result<(), VncError>
where
    S: AsyncRead + Unpin,
    F: Fn(VncEvent) -> Fut,
    Fut: Future<Output = Result<(), VncError>>,
{
    let mut raw_decoder = codec::RawDecoder::new();
    let mut zrle_decoder = codec::ZrleDecoder::new();
    let mut tight_decoder = codec::TightDecoder::new();
    let mut trle_decoder = codec::TrleDecoder::new();
    let mut cursor = codec::CursorDecoder::new();

    // main decoding loop
    while let Err(oneshot::error::TryRecvError::Empty) = stop_ch.try_recv() {
        let server_msg = ServerMsg::read(stream).await?;
        trace!("Server message got: {:?}", server_msg);
        match server_msg {
            ServerMsg::FramebufferUpdate(rect_num) => {
                for _ in 0..rect_num {
                    let rect = ImageRect::read(stream).await?;
                    let codage = codage_admis(rect.encoding, annonces)?;

                    // Les pseudo-codages ne décrivent pas une zone du cadre
                    // (taille de bureau, curseur, fin de liste) ; tout le
                    // reste doit tenir dedans avant qu'un décodeur n'alloue.
                    let pseudo = matches!(
                        codage,
                        VncEncoding::DesktopSizePseudo
                            | VncEncoding::CursorPseudo
                            | VncEncoding::LastRectPseudo
                            | VncEncoding::TouchesQemuPseudo
                    );
                    if !pseudo {
                        rect_dans_le_cadre(&rect.rect, screen)?;
                    }

                    match codage {
                        VncEncoding::Raw => {
                            raw_decoder
                                .decode(pf, &rect.rect, stream, output_func)
                                .await?;
                        }
                        VncEncoding::CopyRect => {
                            let source_x = stream.read_u16().await?;
                            let source_y = stream.read_u16().await?;
                            let mut src_rect = rect.rect;
                            src_rect.x = source_x;
                            src_rect.y = source_y;
                            output_func(VncEvent::Copy(rect.rect, src_rect)).await?;
                        }
                        VncEncoding::Tight => {
                            tight_decoder
                                .decode(pf, &rect.rect, stream, output_func)
                                .await?;
                        }
                        VncEncoding::Trle => {
                            trle_decoder
                                .decode(pf, &rect.rect, stream, output_func)
                                .await?;
                        }
                        VncEncoding::Zrle => {
                            zrle_decoder
                                .decode(pf, &rect.rect, stream, output_func)
                                .await?;
                        }
                        VncEncoding::CursorPseudo => {
                            cursor.decode(pf, &rect.rect, stream, output_func).await?;
                        }
                        VncEncoding::DesktopSizePseudo => {
                            resolution_sure(rect.rect.width, rect.rect.height)?;
                            screen = (rect.rect.width, rect.rect.height);
                            output_func(VncEvent::SetResolution(
                                (rect.rect.width, rect.rect.height).into(),
                            ))
                            .await?;
                        }
                        VncEncoding::LastRectPseudo => {
                            break;
                        }
                        VncEncoding::TouchesQemuPseudo => {
                            touches_qemu.store(true, Ordering::Relaxed);
                        }
                    }
                }
                // Fin de la mise à jour, quel que soit son contenu. Émis même à
                // zéro rectangle ou quand le lot n'a porté qu'un pseudo-rectangle
                // DesktopSize : c'est le seul moment où le client sait que sa
                // demande en vol est honorée et qu'il peut en émettre une autre.
                // Sans ça, une mise à jour sans pixel (changement de résolution
                // d'un invité QEMU/Xvnc) le laisserait attendre une image à jamais.
                output_func(VncEvent::UpdateDone).await?;
            }
            // SetColorMapEntries,
            ServerMsg::Bell => {
                output_func(VncEvent::Bell).await?;
            }
            ServerMsg::ServerCutText(octets) => {
                // UTF-8 reconnu : la session parle UTF-8, dans les deux sens.
                // Jamais rabattue ensuite : un texte ASCII ne prouve rien.
                let (text, utf8) = crate::presse_papiers::decoder_texte_coupe(&octets);
                if utf8 {
                    utf8_vu.store(true, Ordering::Relaxed);
                }
                output_func(VncEvent::Text(text)).await?;
            }
            ServerMsg::TexteTropLong(len) => {
                output_func(VncEvent::TexteTropLong).await?;
                jeter(stream, len).await?;
            }
        }
    }
    Ok(())
}

/// Portage avash : lecture et écriture avancent chacune de leur côté. La boucle
/// attendait la fin de l'écriture d'un message avant de relire : un grand texte
/// collé pendant que le serveur envoie une grande image les bloquait tous les
/// deux, chacun attendant que l'autre lise.
async fn async_connection_process_loop<S>(
    stream: S,
    mut input_ch: Receiver<ClientMsg>,
    conn_ch: Sender<std::io::Result<Vec<u8>>>,
    mut stop_ch: oneshot::Receiver<()>,
    fin_reseau: &AtomicBool,
) -> Result<(), VncError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut lecture, mut ecriture) = tokio::io::split(stream);
    // Rend l'erreur qui l'arrête. Sans plus de message à écrire (client lâché),
    // elle ne finit pas : la lecture décide seule de la fin.
    let ecrire = async {
        while let Some(msg) = input_ch.recv().await {
            let ecrit = match msg.write(&mut ecriture).await {
                Ok(()) => ecriture.flush().await,
                Err(VncError::IoError(e)) => Err(e),
                Err(autre) => Err(std::io::Error::other(autre.to_string())),
            };
            if let Err(e) = ecrit {
                return e;
            }
        }
        std::future::pending().await
    };
    tokio::pin!(ecrire);

    let mut buffer = [0; 65535];
    let mut pending = 0;
    // Ce que le décodeur reçoit en fin de boucle : une fin de flux propre, ou
    // l'erreur de lecture qui a coupé la connexion, pour qu'il ne prenne pas
    // une coupure pour une fermeture voulue par le serveur.
    let mut fin = std::io::Error::from(std::io::ErrorKind::UnexpectedEof);

    // main traffic loop
    loop {
        if pending > 0 {
            match conn_ch.try_send(Ok(buffer[0..pending].to_owned())) {
                Err(TrySendError::Full(_message)) => (),
                Err(TrySendError::Closed(_message)) => break,
                Ok(()) => pending = 0,
            }
        }

        tokio::select! {
            _ = &mut stop_ch => break,
            // Portage avash : un morceau en attente (file vers le décodeur
            // pleine) n'était repris qu'à la prochaine entrée du poste ; la
            // boucle attend désormais aussi qu'une place se libère.
            permis = conn_ch.reserve(), if pending > 0 => {
                match permis {
                    Ok(permis) => {
                        permis.send(Ok(buffer[0..pending].to_owned()));
                        pending = 0;
                    }
                    Err(_) => break,
                }
            }
            result = lecture.read(&mut buffer), if pending == 0 => {
                match result {
                    Ok(nread) => {
                        if nread > 0 {
                            match conn_ch.try_send(Ok(buffer[0..nread].to_owned())) {
                                Err(TrySendError::Full(_message)) => pending = nread,
                                Err(TrySendError::Closed(_message)) => break,
                                Ok(()) => ()
                            }
                        } else {
                            // According to the tokio's Doc
                            // https://docs.rs/tokio/latest/tokio/io/trait.AsyncRead.html
                            // if nread == 0, then EOF is reached
                            trace!("Net Connection EOF detected");
                            break;
                        }
                    }
                    Err(e) => {
                        error!("{}", e.to_string());
                        fin = e;
                        break;
                    }
                }
            }
            e = &mut ecrire => {
                fin = e;
                break;
            }
        }
    }

    // notify the decoding thread
    fin_reseau.store(true, Ordering::Release);
    let _ = conn_ch.send(Err(fin)).await;

    Ok(())
}

#[cfg(test)]
mod tests_garde_decodage {
    use super::GardeDecodage;
    use crate::VncEvent;

    /// Une tâche de décodage qui meurt sans passer par sa sortie (panique)
    /// laisse une erreur dans la file ; une sortie normale, rien.
    #[tokio::test]
    async fn une_tache_de_decodage_interrompue_laisse_une_erreur() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        let tache = tokio::spawn({
            let tx = tx.clone();
            async move {
                let _garde = GardeDecodage { tx: Some(tx) };
                panic!("décodeur fautif simulé");
            }
        });
        assert!(tache.await.is_err());
        assert!(matches!(rx.recv().await, Some(VncEvent::Error(_))));

        let mut garde = GardeDecodage { tx: Some(tx) };
        garde.desarmer();
        drop(garde);
        assert!(rx.try_recv().is_err(), "sortie normale : aucune erreur");
    }
}

#[cfg(test)]
mod tests_reprise_de_l_envoi {
    use super::async_connection_process_loop;
    use std::sync::atomic::AtomicBool;
    use tokio::io::AsyncWriteExt as _;

    /// File vers le décodeur d'une seule place : le décodeur lit en retard,
    /// et tout arrive quand même, sans qu'aucune entrée du poste ne réveille
    /// la boucle réseau.
    #[tokio::test]
    async fn un_envoi_en_attente_reprend_sans_entree_du_poste() {
        let (client, mut serveur) = tokio::io::duplex(16);
        let (conn_tx, mut conn_rx) = tokio::sync::mpsc::channel(1);
        let (_input_tx, input_rx) = tokio::sync::mpsc::channel(1);
        let (_stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        let fin = std::sync::Arc::new(AtomicBool::new(false));
        let fin_boucle = fin.clone();
        tokio::spawn(async move {
            let _ = async_connection_process_loop(client, input_rx, conn_tx, stop_rx, &fin_boucle).await;
        });
        let ecrit: Vec<u8> = (0..64u8).collect();
        let a_ecrire = ecrit.clone();
        tokio::spawn(async move {
            for morceau in a_ecrire.chunks(16) {
                serveur.write_all(morceau).await.unwrap();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            std::mem::forget(serveur);
        });
        // Le décodeur prend du retard : la file d'une place déborde.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let mut recu = Vec::new();
        while recu.len() < ecrit.len() {
            match tokio::time::timeout(std::time::Duration::from_secs(2), conn_rx.recv()).await {
                Ok(Some(Ok(m))) => recu.extend(m),
                autre => panic!("{} octets sur {} reçus : {autre:?}", recu.len(), ecrit.len()),
            }
        }
        assert_eq!(recu, ecrit);
    }
}


#[cfg(test)]
mod tests_ecriture_et_lecture {
    use super::{async_connection_process_loop, ClientMsg};
    use std::sync::atomic::AtomicBool;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    /// Un serveur qui ne relit qu'après avoir tout envoyé, et un grand texte
    /// collé pendant ce temps : la lecture continue sous l'écriture, et les deux
    /// aboutissent.
    #[tokio::test]
    async fn un_grand_collage_n_arrete_pas_la_lecture() {
        const IMAGE: usize = 1 << 20;
        let (client, mut serveur) = tokio::io::duplex(4096);
        let (conn_tx, mut conn_rx) = tokio::sync::mpsc::channel(4);
        let (input_tx, input_rx) = tokio::sync::mpsc::channel(1);
        let (_stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let fin = AtomicBool::new(false);
            let _ = async_connection_process_loop(client, input_rx, conn_tx, stop_rx, &fin).await;
        });
        let texte = "x".repeat(IMAGE);
        input_tx
            .send(ClientMsg::ClientCutText(texte, false))
            .await
            .unwrap();
        // Le collage est en route, son tampon plein, avant que l'image parte.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let echange = async {
            let ecrire = async {
                serveur.write_all(&vec![9u8; IMAGE]).await.unwrap();
                // Type, remplissage et longueur (8 octets), puis le texte.
                let mut colle = vec![0u8; 8 + IMAGE];
                serveur.read_exact(&mut colle).await.unwrap();
                assert_eq!((colle[0], colle[8 + IMAGE - 1]), (6, b'x'));
            };
            let lire = async {
                let mut recu = 0;
                while recu < IMAGE {
                    recu += conn_rx.recv().await.unwrap().unwrap().len();
                }
            };
            tokio::join!(ecrire, lire);
        };
        tokio::time::timeout(std::time::Duration::from_secs(10), echange)
            .await
            .expect("collage et image se bloquent l'un l'autre");
    }
}
