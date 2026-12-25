//! La session établie : boucle d'événements, cadencement des trames, redimensionnement, presse-papiers, statistiques.

use crate::acces_local::{etablir_poste, Poste};
use crate::args::{taille_sure, Args};
use crate::cadence::{pdus_de, Cadence, Ordre};
use crate::capture::{run_shot, Graphique};
use crate::connexion::{connect, erreur_de_session, NLA_INDISPONIBLE};
use crate::entrees::{input_ops, lock_sync_event};
use crate::fichiers::{self, Offre, Reception};
use crate::presse_papiers::{
    formats_du_poste, morceau_trop_long, ClipBackend, ClipReq, ListeDifferee, LocalClip, TropLong,
};
use crate::reactivation::{autre_canal, dessin_precoce, Differees};
use crate::son::{Son, SonBackend};
use crate::trames::{
    TamponTrames, CLAVIER_SANS_EQUIVALENT, COPIE_TROP_LONGUE, FIN_VOLONTAIRE, REPRISE,
    SECURITE_STANDARD,
};
use crate::verrou::Verrou as _;
use crate::{egfx, magnetoscope};
use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use ironrdp::cliprdr::pdu::{ClipboardFormat, ClipboardFormatId};
use ironrdp::cliprdr::CliprdrClient;
use ironrdp::connector::connection_activation::ConnectionActivationState;
use ironrdp::connector::Sequence as _;
use ironrdp::core::WriteBuf;
use ironrdp::displaycontrol::pdu::MonitorLayoutEntry;
use ironrdp::dvc::DrdynvcClient;
use ironrdp::graphics::image_processing::PixelFormat;
use ironrdp::input::Database;
use ironrdp::pdu::geometry::InclusiveRectangle;
use ironrdp::session::image::DecodedImage;
use ironrdp::session::{
    ActiveStage, ActiveStageBuilder, ActiveStageOutput, GracefulDisconnectReason,
};
use ironrdp_tokio::FramedWrite as _;
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;

/// Ce que l'interface a dit au processus et qui doit survivre à une reprise :
/// le partage du presse-papiers (`[12]`) et la pause de l'onglet (`[11]`). Et le
/// compte des images envoyées, que la page tient de son côté (`[6]`).
///
/// Créé une fois par `main` et partagé par tous les tours : une redirection ou
/// une reprise ne doit ni réactiver un partage coupé (voir `SECURITY.md`) ni
/// lever la pause.
pub struct EtatInterface {
    pub(crate) partage: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(crate) pause: std::sync::atomic::AtomicBool,
    pub(crate) images: std::sync::atomic::AtomicU32,
}

impl EtatInterface {
    /// L'état au lancement : partage selon `--sans-presse-papiers`, onglet
    /// affiché (l'interface ouvre un bureau au premier plan).
    #[must_use]
    pub fn depuis(args: &Args) -> Self {
        Self {
            partage: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                !args.sans_presse_papiers,
            )),
            pause: std::sync::atomic::AtomicBool::new(false),
            images: std::sync::atomic::AtomicU32::new(0),
        }
    }
}

pub enum Suite {
    /// Rien n'a été dessiné : ce serveur n'a probablement que le canal
    /// graphique, qu'il faut lui offrir : donc se reconnecter.
    ReprendreAvecGraphique,
    /// La session s'est terminée normalement, côté serveur.
    Fini,
    /// L'interface a fermé l'onglet : rien à en déduire sur le serveur.
    FermeeParInterface,
    /// Le serveur nous renvoie ailleurs ; il faut tout refaire avec ce qu'il donne.
    Rediriger(Box<ironrdp::session::redirection::Redirection>),
}

pub async fn executer(
    args: &Args,
    redirection: Option<Box<ironrdp::session::redirection::Redirection>>,
    poste: &mut Option<Poste>,
    graphique: egfx::Politique,
    dessine: &std::sync::atomic::AtomicBool,
    etat: &EtatInterface,
) -> Result<Suite> {
    // Un poste déjà établi signifie qu'un tour précédent a annoncé `[1]
    // CONNECTED` : celui-ci est une redirection ou une reprise avec le canal
    // graphique, qui refait toute la connexion (jusqu'à 35 s). On le dit à
    // l'interface AVANT de rouvrir quoi que ce soit, sans quoi l'onglet se
    // dirait connecté devant un canvas noir. Le `[1]` de ce tour-ci le remettra
    // en direct.
    if let Some(p) = poste.as_mut() {
        p.sink
            .send(Message::Binary(vec![REPRISE].into()))
            .await
            .context("annonce de la reprise")?;
    }
    let local_text: LocalClip = std::sync::Arc::new(std::sync::Mutex::new(None));
    let (clip_tx, mut clip_rx) = tokio::sync::mpsc::unbounded_channel::<ClipReq>();
    // Le réglage de l'utilisateur, passé au lancement puis par `[12]`, gardé
    // d'un tour à l'autre (voir `EtatInterface`).
    let partage_clip = etat.partage.clone();
    let clip_backend = ClipBackend {
        partage: partage_clip.clone(),
        local_text: local_text.clone(),
        tx: clip_tx.clone(),
    };
    // Le son : le canal n'est offert que si l'utilisateur ne l'a pas coupé.
    let (son_tx, mut son_rx) = tokio::sync::mpsc::unbounded_channel::<Son>();
    // Le lecteur partagé : son fil répond sur `disque_rx`, la boucle écrit. Il
    // impose le canal son (muet s'il est coupé), voir `SonBackend::muet`.
    let (disque_tx, mut disque_rx) = crate::disque::canal_des_reponses();
    let disque_backend = match &args.lecteur {
        Some(dossier) => Some(crate::disque::demarrer(
            std::path::Path::new(dossier),
            disque_tx,
        )?),
        None => None,
    };
    let son_backend = if !args.sans_son {
        Some(SonBackend::new(son_tx))
    } else if disque_backend.is_some() {
        Some(SonBackend::muet())
    } else {
        None
    };
    let formats_son = crate::son::formats();
    // Une tentative de connexion doit être BORNÉE : un serveur qui annonce NLA
    // sans jamais mener CredSSP à son terme laisserait l'onglet figé.
    const DELAI_CONNEXION: Duration = Duration::from_secs(25);
    let (result, mut framed, canal_egfx, file_egfx) = match tokio::time::timeout(
        DELAI_CONNEXION,
        connect(
            args,
            clip_backend,
            son_backend,
            disque_backend,
            redirection.as_deref(),
            graphique,
        ),
    )
    .await
    {
        Ok(r) => r?,
        Err(_) if !args.sans_nla => anyhow::bail!(
            "{NLA_INDISPONIBLE} L'authentification réseau (NLA) n'a pas abouti \
             en {} s. Certains serveurs annoncent NLA sans savoir le mener à \
             bien, c'est le cas de plusieurs versions de xrdp.",
            DELAI_CONNEXION.as_secs()
        ),
        Err(_) => anyhow::bail!(
            "Le serveur n'a pas répondu en {} s.",
            DELAI_CONNEXION.as_secs()
        ),
    };
    let (w, h) = taille_sure(result.desktop_size.width, result.desktop_size.height)?;
    let activation_factory = result.activation_factory;
    let mut affichage = result.display_updates;
    eprintln!("connecté : {w}x{h}");
    if std::env::var_os("AVASH_EGFX_TRACE").is_some() {
        eprintln!(
            "affichage : suspension {}, rafraîchissement {}",
            affichage.suppress_output, affichage.refresh_rect
        );
    }
    let mut image = DecodedImage::new(PixelFormat::RgbA32, w, h);
    let (io_channel_id, user_channel_id) = (result.io_channel_id, result.user_channel_id);
    let (message_channel_id, share_id) = (result.message_channel_id, result.share_id);
    let canal_dvc = result
        .static_channels
        .get_channel_id_by_type::<DrdynvcClient>();
    let canal_clip = result
        .static_channels
        .get_channel_id_by_type::<CliprdrClient>();
    if std::env::var_os("AVASH_EGFX_TRACE").is_some() {
        eprintln!("canaux statiques : dvc={canal_dvc:?} clip={canal_clip:?} io={io_channel_id} user={user_channel_id}");
    }
    let mut active = ActiveStageBuilder {
        static_channels: result.static_channels,
        user_channel_id: result.user_channel_id,
        io_channel_id: result.io_channel_id,
        message_channel_id: result.message_channel_id,
        share_id: result.share_id,
        compression_type: result.compression_type,
        enable_server_pointer: result.enable_server_pointer,
        pointer_software_rendering: result.pointer_software_rendering,
    }
    .build();

    // Magnétoscope : capture le dialogue du serveur pour le rejouer plus tard,
    // sans réseau. Voir magnetoscope.rs : c'est ce qui transforme un serveur
    // observé une fois en fixture permanente.
    let mut magneto = match args.enregistrer.as_deref() {
        Some(chemin) => {
            let entete = magnetoscope::Entete {
                largeur: w,
                hauteur: h,
                io: io_channel_id,
                utilisateur: user_channel_id,
                message: message_channel_id,
                partage: share_id,
                compression: 0,
                canal_dvc: canal_dvc.unwrap_or(0),
                canal_clip: canal_clip.unwrap_or(0),
            };
            let e =
                magnetoscope::Enregistreur::nouveau(chemin, &entete, args.plafond_enregistrement)?;
            eprintln!(
                "enregistrement : {} (0600, plafond {} octets)",
                e.chemin.display(),
                args.plafond_enregistrement
            );
            Some(e)
        }
        None => None,
    };

    if let Some(path) = args.shot.clone() {
        return run_shot(
            &mut active,
            &mut image,
            &mut framed,
            &path,
            magneto.as_mut(),
            &Graphique {
                canal: &canal_egfx,
                file: &file_egfx,
                dessine,
            },
        )
        .await;
    }

    // Serveur WebSocket local : un seul client (Avash), jeton obligatoire.
    // Établi au premier passage seulement : une redirection de serveur rappelle
    // cette fonction, et rouvrir un port neuf laisserait l'interface parler dans
    // le vide, attachée à l'ancien.
    let Poste { sink, stream, .. } = etablir_poste(poste).await?;

    // CONNECTED [1][w][h]
    let mut hello = vec![1u8];
    hello.extend_from_slice(&w.to_le_bytes());
    hello.extend_from_slice(&h.to_le_bytes());
    sink.send(Message::Binary(hello.into())).await?;
    // SÉCURITÉ STANDARD [24] : la session est chiffrée en RC4 et le serveur
    // n'est pas authentifié. L'interface en marque l'onglet tant qu'elle vit.
    // Dit par le processus, d'après le transport réellement monté, et non
    // d'après l'option reçue : un serveur revenu à TLS ne porte pas la marque.
    if framed.get_inner().0.est_standard() {
        sink.send(Message::Binary(vec![SECURITE_STANDARD].into()))
            .await?;
        // Et au parent, sur la sortie standard : c'est sur cette ligne, donc
        // une fois la session réellement ouverte sous la clé épinglée, qu'il
        // inscrit un accord « toujours pour cet hôte » dans la fiche du
        // bureau.
        annoncer_session_standard(&mut std::io::stdout());
    }

    // CLAVIER SANS ÉQUIVALENT [28] : le serveur a reçu la disposition de base.
    if let Some(variante) = crate::args::SANS_EQUIVALENT.get() {
        let mut m = vec![CLAVIER_SANS_EQUIVALENT];
        m.extend_from_slice(variante.as_bytes());
        sink.send(Message::Binary(m.into())).await?;
    }

    let mut db = Database::new();

    // --- Cadencement adaptatif sur ACK (anti-lag), pause et suspension -----
    // Voir cadence.rs. La pause retient l'envoi à la page et suspend aussi le
    // serveur quand il l'annonce, pour ne pas décoder un bureau invisible.
    // Voir `TamponTrames`.
    let mut tampon = TamponTrames::default();
    let mut cadence = Cadence::nouvelle(
        affichage,
        etat.pause.load(std::sync::atomic::Ordering::Relaxed),
        etat.images.load(std::sync::atomic::Ordering::Relaxed),
        Instant::now(),
    );
    // Une demande de taille ([5]) est partie, l'interface attend un [1]. Un serveur
    // qui plafonne la définition garde la sienne : sans réponse, l'interface
    // redemanderait, et chaque demande relance une réactivation.
    let mut taille_demandee = false;
    // Le serveur dessine-t-il par le chemin classique ? Voir ATTENTE_EGFX.
    let mut dessin_classique = false;
    let mut silence: Option<Instant> = None;
    // Métriques (fenêtre ~1 s) : fps, débit, latence de bout en bout.
    let (mut stat_frames, mut stat_bytes): (u32, u64) = (0, 0);
    let mut lat_ms: f32 = 0.0;
    let mut stat_window = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ticks: u32 = 0;

    // --- Fichiers par le presse-papiers (voir fichiers.rs) -------------------
    // Ce que le distant a copié (liste et verrou), en attente que l'utilisateur
    // demande à recevoir ; la réception en cours ; l'offre du poste, et ses
    // copies verrouillées par le distant (servies même si l'offre change).
    let mut fichiers_distants: Option<fichiers::Distants> = None;
    // Un tour neuf (reconnexion, redirection) : rien de ce que le parent a
    // accordé au tour précédent ne vaut pour ce qui sera annoncé.
    fichiers::ACCORDS.vider();
    let mut reception: Option<Reception> = None;
    let mut liste_differee = ListeDifferee::default();
    let mut offre: Option<std::sync::Arc<Offre>> = None;
    // Une offre déposée pendant que le canal du presse-papiers n'était pas
    // prêt (juste après un collage, le temps que la bibliothèque termine son
    // échange) : retentée au tic suivant, jusqu'à DELAI_CANAL_PRET.
    let mut offre_en_attente: Option<(std::sync::Arc<Offre>, Instant)> = None;
    let mut offres_verrouillees: std::collections::HashMap<u32, std::sync::Arc<Offre>> =
        std::collections::HashMap::new();
    // Chaque réception prend ses identifiants de flux dans une plage à elle :
    // une réponse tardive d'une réception passée ne peut pas en usurper une.
    let mut plage_flux: u32 = 1;

    // Envoie la zone accumulée si la voie est libre. `sink`/`image`/compteurs
    // viennent du scope englobant (macro non hygiénique volontairement).
    #[allow(clippy::items_after_statements)]
    macro_rules! flush_dirty {
        () => {
            if let Some(zones) = cadence.a_emettre(Instant::now()) {
                let msg = tampon.frames(&image, &zones);
                etat.images
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                stat_bytes += msg.len() as u64;
                stat_frames += 1;
                sink.send(Message::Binary(msg))
                    .await
                    .context("envoi frame")?;
            }
        };
    }

    // Porte un ordre au serveur (suspendre ou rétablir ses mises à jour
    // d'affichage), pour un bureau de la taille de l'image.
    #[allow(clippy::items_after_statements)]
    macro_rules! ordonner {
        ($ordre:expr) => {{
            let ordre: Option<Ordre> = $ordre;
            if let Some(o) = ordre {
                if std::env::var_os("AVASH_EGFX_TRACE").is_some() {
                    eprintln!("affichage : {o:?}");
                }
                for pdu in pdus_de(o, image.width(), image.height(), affichage) {
                    let mut buf = WriteBuf::new();
                    active
                        .encode_static(&mut buf, pdu)
                        .context("encodage suspension")?;
                    framed
                        .write_all(buf.filled())
                        .await
                        .context("écriture suspension")?;
                }
            }
        }};
    }

    // Récolte les trames décodées par le canal graphique et les peint dans
    // l'image. EGFX décode dans ses propres surfaces : sans ce report, la
    // session est parfaitement fonctionnelle et l'écran reste noir.
    #[allow(clippy::items_after_statements)]
    macro_rules! peindre_egfx {
        () => {{
            let sortie = std::mem::take(&mut *file_egfx.verrou());
            if let Some((nl, nh)) = sortie.taille {
                let attendue = std::mem::take(&mut taille_demandee);
                if cadence.nouvelle_taille(&mut image, nl, nh) || attendue {
                    let mut hello = vec![1u8];
                    hello.extend_from_slice(&nl.to_le_bytes());
                    hello.extend_from_slice(&nh.to_le_bytes());
                    sink.send(Message::Binary(hello.into()))
                        .await
                        .context("nouvelle taille")?;
                }
            }
            if !sortie.trames.is_empty() {
                dessine.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            for t in sortie.trames {
                // L'origine d'une surface EGFX vient du serveur
                // (`MapSurfaceToOutput`, jusqu'à 65535), sans lien avec la taille
                // du bureau : une trame hors de l'image est ignorée, sinon le
                // rectangle est borné à l'image, pour que `frames_msg` ne
                // découpe pas `data` hors du tampon.
                if t.x >= image.width() || t.y >= image.height() {
                    continue;
                }
                image.peindre_rgba(t.x, t.y, t.largeur, t.hauteur, &t.pixels);
                cadence.ajouter(&InclusiveRectangle {
                    left: t.x,
                    top: t.y,
                    right: t
                        .x
                        .saturating_add(t.largeur)
                        .saturating_sub(1)
                        .min(image.width().saturating_sub(1)),
                    bottom: t
                        .y
                        .saturating_add(t.hauteur)
                        .saturating_sub(1)
                        .min(image.height().saturating_sub(1)),
                });
            }
            flush_dirty!();
        }};
    }

    // Envoie au serveur les messages d'un canal statique (ici CLIPRDR).
    #[allow(clippy::items_after_statements)]
    macro_rules! send_svc {
        ($msgs:expr) => {{
            let bytes = active
                .process_svc_processor_messages($msgs)
                .context("encodage SVC")?;
            framed.write_all(&bytes).await.context("écriture SVC")?;
        }};
    }
    // Un message JSON vers l'interface (fichiers par le presse-papiers).
    #[allow(clippy::items_after_statements)]
    macro_rules! envoyer_json {
        ($code:expr, $valeur:expr) => {{
            let mut m = vec![$code];
            m.extend_from_slice(
                serde_json::to_string(&$valeur)
                    .unwrap_or_default()
                    .as_bytes(),
            );
            sink.send(Message::Binary(m.into()))
                .await
                .context("envoi fichiers")?;
        }};
    }
    // Les requêtes de contenu d'une réception, vers le serveur.
    #[allow(clippy::items_after_statements)]
    // Une requête que le canal refuse compte son fichier en échec au lieu
    // d'être perdue en silence (voir `fichiers::preparer_requetes`).
    macro_rules! demander_contenus {
        ($reqs:expr) => {{
            let a_envoyer = match reception.as_mut() {
                Some(r) => {
                    fichiers::preparer_requetes(r, $reqs, |req| {
                        active
                            .get_svc_processor_mut::<CliprdrClient>()
                            .and_then(|c| c.request_file_contents(req).ok())
                    })
                    .await
                }
                None => Vec::new(),
            };
            for msgs in a_envoyer {
                send_svc!(msgs);
            }
        }};
    }
    // Où en est la réception ; et, quand elle est finie, son bilan.
    #[allow(clippy::items_after_statements)]
    macro_rules! suivre_reception {
        () => {{
            if let Some(r) = reception.as_ref() {
                envoyer_json!(17u8, r.progression());
            }
            // `take_if` plutôt qu'un `take().expect(…)` sous un test séparé
            // (lint `unwrap_used`).
            if let Some(r) = reception.take_if(|r| r.terminee()) {
                {
                    let p = r.progression();
                    plage_flux = plage_flux.wrapping_add(1 << 20).max(1);
                    envoyer_json!(
                        18u8,
                        serde_json::json!({
                            "sens": "reception",
                            "dossier": r.dossier().to_string_lossy(),
                            "fichiers": p.termines,
                            "octets": p.fait,
                            "erreurs": r.erreurs(),
                        })
                    );
                }
                // Des fichiers copiés là-bas entre-temps se proposent maintenant.
                let format = liste_differee
                    .reprendre()
                    .filter(|_| partage_clip.load(std::sync::atomic::Ordering::Relaxed));
                if let Some(format) = format {
                    let msgs = active
                        .get_svc_processor_mut::<CliprdrClient>()
                        .and_then(|c| c.initiate_paste(format).ok());
                    if let Some(msgs) = msgs {
                        send_svc!(msgs);
                    }
                }
            }
        }};
    }

    loop {
        tokio::select! {
            biased;
            msg = stream.next() => {
                match msg {
                    Some(Ok(Message::Binary(b))) if b.first() == Some(&5) && b.len() >= 5 => {
                        // RESIZE : demande au serveur de re-rendre à la nouvelle
                        // taille via Display Control. Sans effet tant que le canal
                        // n'a pas reçu ses capacités (encode_resize renvoie None).
                        let rw = u16::from_le_bytes([b[1], b[2]]);
                        let rh = u16::from_le_bytes([b[3], b[4]]);
                        let (aw, ah) = MonitorLayoutEntry::adjust_display_size(u32::from(rw), u32::from(rh));
                        // Hors de ces bornes, l'encodage échouerait et fermerait la
                        // session ; un message sans échelle n'en change pas.
                        let echelle = b
                            .get(5..7)
                            .map(|e| u32::from(u16::from_le_bytes([e[0], e[1]])))
                            .filter(|e| (100..=500).contains(e));
                        if let Some(res) = active.encode_resize(aw, ah, echelle, None) {
                            let bytes = res.context("encodage resize")?;
                            framed.write_all(&bytes).await.context("écriture resize")?;
                            taille_demandee = true;
                        }
                    }
                    Some(Ok(Message::Binary(b))) if b.first() == Some(&6) => {
                        // ACK de rendu : RTT de bout en bout, lissé.
                        let peintes = b.get(1..5).and_then(|o| o.try_into().ok()).map(u32::from_le_bytes);
                        if let Some(rtt) = cadence.accuse(peintes, Instant::now()) {
                            lat_ms = if lat_ms == 0.0 { rtt } else { lat_ms.mul_add(0.8, rtt * 0.2) };
                        }
                        flush_dirty!();
                    }
                    Some(Ok(Message::Binary(b))) if b.first() == Some(&8) => {
                        // Presse-papiers du poste : on mémorise le texte et on
                        // l'annonce au serveur (collage possible dans le distant).
                        // Le même texte renvoyé (l'interface le pousse à chaque
                        // retour sur l'onglet) n'est pas réannoncé : une annonce
                        // remplace la liste de fichiers offerte, et l'utilisateur
                        // n'a rien copié de neuf.
                        if partage_clip.load(std::sync::atomic::Ordering::Relaxed) {
                            if let Ok(text) = std::str::from_utf8(&b[1..]) {
                                let inchange = local_text
                                    .lock()
                                    .is_ok_and(|g| g.as_deref() == Some(text));
                                if !(inchange && offre.is_some()) {
                                    if let Ok(mut g) = local_text.lock() {
                                        *g = Some(text.to_owned());
                                    }
                                    offre = None;
                                    // Annoncé ici même, pas par `clip_tx` : la
                                    // boucle sert le WebSocket en priorité
                                    // (`biased`), et le Ctrl+V qui suit ce
                                    // message pourrait passer avant l'annonce.
                                    let msgs = active.get_svc_processor_mut::<CliprdrClient>().and_then(|c| {
                                        c.initiate_copy(&[ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)]).ok()
                                    });
                                    if let Some(msgs) = msgs {
                                        send_svc!(msgs);
                                    }
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Binary(b))) if b.first() == Some(&16) => {
                        // RECEVOIR : signal de départ. Le consentement et le
                        // dossier viennent de l'accord du parent pour ce lot
                        // (`fichiers::Accords`), jamais du message.
                        // Partage coupé depuis l'arrivée de la liste : rien ne
                        // se reçoit.
                        let refus = refus_de_reception(
                            partage_clip.load(std::sync::atomic::Ordering::Relaxed),
                            fichiers_distants.is_some(),
                        );
                        if reception.is_some() {
                            // Déjà en cours : son propre bilan répondra.
                        } else if let Some(refus) = refus {
                            // Dit, sinon la pastille resterait sur « en cours ».
                            envoyer_json!(18u8, refus);
                        } else if let Some(distants) = fichiers_distants.as_ref() {
                            match fichiers::demande_de_reception(&b[1..], distants, &fichiers::ACCORDS, plage_flux).await {
                                Ok(mut r) => {
                                    let reqs = r.demarrer().await;
                                    reception = Some(r);
                                    demander_contenus!(reqs);
                                    suivre_reception!();
                                }
                                Err(e) => {
                                    eprintln!("avash-rdp : réception refusée : {e}");
                                    envoyer_json!(
                                        18u8,
                                        serde_json::json!({ "sens": "reception", "fichiers": 0, "octets": 0, "erreurs": [e] })
                                    );
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Binary(b))) if b.first() == Some(&19)
                        && !partage_clip.load(std::sync::atomic::Ordering::Relaxed) =>
                    {
                        // Partage coupé : rien n'est annoncé au serveur, pas
                        // même la liste des noms ; une offre en attente tombe.
                        offre_en_attente = None;
                        if let Some(refus) = refus_d_offre(false) {
                            envoyer_json!(18u8, refus);
                        }
                    }
                    Some(Ok(Message::Binary(b))) if b.first() == Some(&19) => {
                        // OFFRIR : des fichiers du poste, déposés sur le bureau,
                        // à annoncer au distant ; il en demandera le contenu
                        // quand l'utilisateur collera là-bas.
                        let chemins: Vec<std::path::PathBuf> =
                            serde_json::from_slice::<Vec<String>>(&b[1..])
                                .unwrap_or_default()
                                .into_iter()
                                .map(std::path::PathBuf::from)
                                .filter(|p| p.is_absolute())
                                .collect();
                        match fichiers::preparer_offre(&chemins, &fichiers::DESIGNATIONS).await {
                            Ok(o) => {
                                let o = std::sync::Arc::new(o);
                                let msgs = active
                                    .get_svc_processor_mut::<CliprdrClient>()
                                    .map(|c| c.initiate_file_copy(o.descripteurs()));
                                match msgs {
                                    Some(Ok(msgs)) => {
                                        send_svc!(msgs);
                                        envoyer_json!(
                                            18u8,
                                            serde_json::json!({
                                                "sens": "offre",
                                                "fichiers": o.fichiers.len(),
                                                "octets": o.taille_totale(),
                                                "erreurs": Vec::<String>::new(),
                                                "ecartes": o.ecartes,
        "liens": o.liens,
                                            })
                                        );
                                        offre = Some(o);
                                    }
                                    // Le canal n'est pas encore revenu à l'état prêt :
                                    // c'est le cas d'un fichier offert dans la foulée
                                    // d'une réception (« clipboard channel is not in
                                    // Ready state »). L'offre attend le
                                    // canal au lieu d'échouer ; l'accusé partira alors.
                                    Some(Err(e)) if canal_pas_pret(&e) => {
                                        offre_en_attente = Some((o, Instant::now()));
                                    }
                                    Some(Err(e)) => envoyer_json!(18u8, accuse_offre_echec(&e.to_string())),
                                    None => envoyer_json!(
                                        18u8,
                                        accuse_offre_echec("le canal du presse-papiers n'est pas ouvert")
                                    ),
                                }
                            }
                            Err(e) => envoyer_json!(
                                18u8,
                                serde_json::json!({ "sens": "offre", "fichiers": 0, "octets": 0, "erreurs": [format!("{e:#}")] })
                            ),
                        }
                    }
                    Some(Ok(Message::Binary(b))) if b.first() == Some(&12) && b.len() >= 2 => {
                        // CLIPBOARD : 0 = l'utilisateur a coupé le partage.
                        partage_clip.store(b[1] != 0, std::sync::atomic::Ordering::Relaxed);
                    }
                    Some(Ok(Message::Binary(b))) if b.first() == Some(&11) && b.len() >= 2 => {
                        // PAUSE : 1 = l'onglet est passé à l'arrière-plan. La
                        // suspension du serveur attend l'anti-rebond (au tic) ;
                        // la reprise, elle, part aussitôt.
                        etat.pause.store(b[1] != 0, std::sync::atomic::Ordering::Relaxed);
                        ordonner!(cadence.pause(b[1] != 0, Instant::now()));
                        flush_dirty!();
                    }
                    Some(Ok(Message::Binary(b))) if b.first() == Some(&9) => {
                        // REFRESH : l'onglet a été réaffiché et son canvas peut être
                        // vide ; on renvoie l'image entière, hors cadencement.
                        let full = InclusiveRectangle {
                            left: 0,
                            top: 0,
                            right: image.width().saturating_sub(1),
                            bottom: image.height().saturating_sub(1),
                        };
                        let msg = tampon.frame(&image, &full);
                        etat.images.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        stat_bytes += msg.len() as u64;
                        stat_frames += 1;
                        sink.send(Message::Binary(msg)).await.context("envoi refresh")?;
                        // Lève la pause (voir `Cadence::rafraichir`) et, si le
                        // serveur était suspendu, le relance : l'image gardée
                        // part d'abord, le serveur la remplace aussitôt après.
                        etat.pause.store(false, std::sync::atomic::Ordering::Relaxed);
                        ordonner!(cadence.rafraichir(Instant::now()));
                    }
                    Some(Ok(Message::Binary(b))) => {
                        // [10] ne décrit pas une frappe mais l'état des verrous :
                        // il produit son événement directement, sans passer par
                        // la base d'état des touches.
                        let events: Vec<_> = if b.first() == Some(&10) && b.len() >= 2 {
                            vec![lock_sync_event(b[1])]
                        } else {
                            db.apply(input_ops(&b)).into_vec()
                        };
                        for o in active.process_fastpath_input(&mut image, &events)? {
                            if let ActiveStageOutput::ResponseFrame(f) = o {
                                framed.write_all(&f).await.context("écriture entrée")?;
                            }
                        }
                    }
                    Some(Err(e)) => {
                        eprintln!("canal local rompu : {e}");
                        break;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                }
            }
            _ = tick.tick() => {
                // Une offre de fichiers qui attendait que le canal du
                // presse-papiers soit prêt : ce sont les PDU reçus entre deux
                // tics qui l'y ramènent. Passé le délai, l'erreur est dite.
                if let Some((o, depuis)) = offre_en_attente.take() {
                    // Partage coupé entre-temps : l'offre tombe sans partir.
                    if let Some(refus) =
                        refus_d_offre(partage_clip.load(std::sync::atomic::Ordering::Relaxed))
                    {
                        envoyer_json!(18u8, refus);
                    } else {
                    let msgs = active
                        .get_svc_processor_mut::<CliprdrClient>()
                        .map(|c| c.initiate_file_copy(o.descripteurs()));
                    match msgs {
                        Some(Ok(msgs)) => {
                            send_svc!(msgs);
                            envoyer_json!(
                                18u8,
                                serde_json::json!({
                                    "sens": "offre",
                                    "fichiers": o.fichiers.len(),
                                    "octets": o.taille_totale(),
                                    "erreurs": Vec::<String>::new(),
                                    "ecartes": o.ecartes,
        "liens": o.liens,
                                })
                            );
                            offre = Some(o);
                        }
                        Some(Err(e)) if canal_pas_pret(&e) && depuis.elapsed() < DELAI_CANAL_PRET => {
                            offre_en_attente = Some((o, depuis));
                        }
                        Some(Err(e)) => envoyer_json!(18u8, accuse_offre_echec(&e.to_string())),
                        None => envoyer_json!(
                            18u8,
                            accuse_offre_echec("le canal du presse-papiers n'est pas ouvert")
                        ),
                    }
                    }
                }
                // Annonce des capacités graphiques, à chaque ouverture du canal
                // et dans une écriture qui lui est propre (voir `egfx::start`).
                // Sans condition sur le dessin classique : un pointeur dessiné
                // par le poste compte comme tel, et un canal rouvert après un
                // redimensionnement (voir `egfx::Ecouteur`) attendrait sinon
                // une annonce qui ne viendrait jamais.
                if let Some((id, pdu)) = egfx::annonce_a_emettre(&canal_egfx) {
                    eprintln!("egfx : annonce des capacités sur le canal {id}");
                    let bytes = active
                        .process_svc_processor_messages(egfx::lot_dvc(id, pdu)?)
                        .context("encodage egfx")?;
                    framed.write_all(&bytes).await.context("écriture egfx")?;
                }
                // Canal refusé et rien de dessiné : ce serveur n'a que
                // celui-là, il faut reprendre en le lui accordant.
                const ATTENTE_EGFX: Duration = Duration::from_secs(4);
                if !dessin_classique {
                    let depuis = *silence.get_or_insert_with(Instant::now);
                    if graphique == egfx::Politique::Observer && depuis.elapsed() >= ATTENTE_EGFX {
                        return Ok(Suite::ReprendreAvecGraphique);
                    }
                }
                // Un ACK perdu ne doit pas geler l'écran (au-delà du délai, la
                // webview est considérée libre), et un bureau masqué depuis
                // assez longtemps suspend le serveur.
                ordonner!(cadence.tic(
                    Instant::now(),
                    dessine.load(std::sync::atomic::Ordering::Relaxed)
                ));
                flush_dirty!();
                // Toutes les cinq secondes, IronRDP libère les verrous de
                // presse-papiers expirés et clôt les transferts sans réponse.
                ticks = ticks.wrapping_add(1);
                if ticks.is_multiple_of(50) {
                    let msgs = active
                        .get_svc_processor_mut::<CliprdrClient>()
                        .and_then(|c| c.drive_timeouts().ok());
                    if let Some(msgs) = msgs {
                        send_svc!(msgs);
                    }
                }
                if stat_window.elapsed() >= Duration::from_secs(1) {
                    let secs = stat_window.elapsed().as_secs_f32();
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
                    let fps = (stat_frames as f32 / secs).round() as u16;
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
                    let kbps = ((stat_bytes as f32 / 1024.0) / secs).round() as u32;
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let lat = lat_ms.round() as u16;
                    // STATS [7] fps:u16 kbps:u32 lat_ms:u16
                    let mut m = vec![7u8];
                    m.extend_from_slice(&fps.to_le_bytes());
                    m.extend_from_slice(&kbps.to_le_bytes());
                    m.extend_from_slice(&lat.to_le_bytes());
                    sink.send(Message::Binary(m.into())).await.ok();
                    stat_frames = 0;
                    stat_bytes = 0;
                    stat_window = Instant::now();
                }
            }
            Some(son) = son_rx.recv() => {
                // Ondes et volume vers l'interface, tels que le canal les a
                // reçus ; un bloc hors format ou hors borne est ignoré.
                let m = match son {
                    Son::Onde { format_no, ts, pcm } => crate::son::message_onde(&formats_son, format_no, ts, &pcm),
                    Son::Volume { gauche, droit } => Some(crate::son::message_volume(gauche, droit)),
                };
                if let Some(m) = m {
                    sink.send(Message::Binary(m.into())).await.context("envoi son")?;
                }
            }
            Some(pdu) = disque_rx.recv() => {
                // Une réponse du lecteur, prête : le fil a fini son accès
                // disque, on l'écrit sur le canal RDPDR.
                send_svc!(ironrdp::svc::SvcProcessorMessages::<ironrdp::rdpdr::Rdpdr>::new(
                    vec![ironrdp::svc::SvcMessage::from(pdu)]
                ));
            }
            Some(req) = clip_rx.recv() => {
                match req {
                    ClipReq::Advertise => {
                        let msgs = active
                            .get_svc_processor_mut::<CliprdrClient>()
                            .and_then(|c| c.initiate_copy(&formats_du_poste(&local_text)).ok());
                        if let Some(msgs) = msgs {
                            send_svc!(msgs);
                        }
                    }
                    ClipReq::RequestPaste(fmt) => {
                        let msgs = liste_differee
                            .demander(fmt, reception.is_some())
                            .and_then(|fmt| {
                                active
                                    .get_svc_processor_mut::<CliprdrClient>()?
                                    .initiate_paste(fmt)
                                    .ok()
                            });
                        if let Some(msgs) = msgs {
                            send_svc!(msgs);
                        }
                    }
                    ClipReq::ServeData(resp) => {
                        let msgs = active
                            .get_svc_processor_mut::<CliprdrClient>()
                            .and_then(|c| c.submit_format_data(resp).ok());
                        if let Some(msgs) = msgs {
                            send_svc!(msgs);
                        }
                    }
                    ClipReq::RemoteText(text) => {
                        // CLIPBOARD [8] vers le front : le distant a copié du texte.
                        let mut m = vec![8u8];
                        m.extend_from_slice(text.as_bytes());
                        sink.send(Message::Binary(m.into())).await.context("envoi presse-papiers")?;
                    }
                    ClipReq::TexteTropLong => {
                        sink.send(Message::Binary(vec![COPIE_TROP_LONGUE].into()))
                            .await
                            .context("envoi copie trop longue")?;
                    }
                    ClipReq::PressePapiersDistantChange => {
                        liste_differee.oublier();
                        // Le distant a changé son presse-papiers : la liste de
                        // fichiers offerte est caduque. On l'oublie et on efface
                        // la pastille du front, sauf réception en cours (ses
                        // verrous sont gardés en grâce, sa progression reste).
                        if let Some(r) = reception.as_mut().filter(|r| r.sans_verrou()) {
                            // Rien ne tient l'ancienne liste chez le distant : la
                            // suite viendrait des fichiers qu'on vient d'y copier.
                            r.interrompre("le presse-papiers distant a changé pendant la réception");
                            suivre_reception!();
                        }
                        if presse_papiers_distant_a_change(&mut fichiers_distants, reception.is_some()) {
                            // Le parent oublie le lot, les accords en attente
                            // sont effacés.
                            {
                                use std::io::Write as _;
                                let mut sortie = std::io::stdout().lock();
                                let _ = writeln!(sortie, "{}", fichiers::rendre_caduc(&fichiers::ACCORDS));
                                let _ = sortie.flush();
                            }
                            // PRESSE-PAPIERS DISTANT VIDÉ [14] : le front efface
                            // `s.fichiers` et la pastille (si aucune réception).
                            sink.send(Message::Binary(vec![14u8].into()))
                                .await
                                .context("envoi presse-papiers distant vidé")?;
                        }
                    }
                    ClipReq::FichiersDistants(liste, data_id) => {
                        // Le distant a copié des fichiers : l'interface le montre,
                        // l'utilisateur décide. Rien n'est téléchargé d'ici.
                        // Le parent l'apprend par la sortie standard, canal que la
                        // page n'atteint pas : c'est lui qui demandera le
                        // consentement, dans une boîte native, et qui rendra
                        // l'accord de ce lot.
                        // Numéro unique dans le processus, empreinte de la liste,
                        // accords en attente oubliés (`fichiers::annoncer_lot`).
                        let octets = fichiers::octets_annonces(&liste);
                        let distants = fichiers::annoncer_lot(&fichiers::ACCORDS, liste, data_id);
                        {
                            use std::io::Write as _;
                            let mut sortie = std::io::stdout().lock();
                            let _ = writeln!(sortie, "{}", fichiers::ligne_lot(&distants));
                            let _ = sortie.flush();
                        }
                        envoyer_json!(
                            15u8,
                            serde_json::json!({
                                "fichiers": fichiers::annonce(&distants.liste),
                                "octets": octets,
                            })
                        );
                        fichiers_distants = Some(distants);
                    }
                    ClipReq::ContenuRecu(flux, donnees) => {
                        if let Some(r) = reception.as_mut() {
                            let reqs = r.recevoir(flux, donnees.as_deref()).await;
                            demander_contenus!(reqs);
                            suivre_reception!();
                        }
                    }
                    ClipReq::ServirContenu(req) => {
                        // Le distant colle : il demande un morceau d'un fichier
                        // offert, de la copie verrouillée si le verrou est nommé.
                        let source = req
                            .data_id
                            .and_then(|id| offres_verrouillees.get(&id).cloned())
                            .or_else(|| offre.clone());
                        let reponse = match source {
                            Some(o) => o.servir(&req).await,
                            None => ironrdp::cliprdr::pdu::FileContentsResponse::new_error(req.stream_id),
                        };
                        let msgs = active
                            .get_svc_processor_mut::<CliprdrClient>()
                            .and_then(|c| c.submit_file_contents(reponse).ok());
                        if let Some(msgs) = msgs {
                            send_svc!(msgs);
                        }
                    }
                    ClipReq::RefuserContenu(reponse) => {
                        // Le partage a été coupé entre-temps : le dos CLIPRDR a
                        // préparé le refus, on le fait juste partir pour que le
                        // distant ne reste pas suspendu à son flux.
                        let msgs = active
                            .get_svc_processor_mut::<CliprdrClient>()
                            .and_then(|c| c.submit_file_contents(reponse).ok());
                        if let Some(msgs) = msgs {
                            send_svc!(msgs);
                        }
                    }
                    ClipReq::Verrou(id) => {
                        // Au plus cent copies : un distant qui verrouille sans fin
                        // ne fait pas grossir la mémoire.
                        if let Some(o) = offre.as_ref() {
                            if offres_verrouillees.len() < 100 {
                                offres_verrouillees.insert(id.0, o.clone());
                            }
                        }
                    }
                    ClipReq::Deverrou(id) => {
                        offres_verrouillees.remove(&id.0);
                    }
                }
            }
            read = framed.read_pdu() => {
                let (action, payload) = read.map_err(|e| {
                    // Même événement, même message : une coupure en pleine session
                    // n'affiche pas le code brut du système. Voir
                    // session_close_par_le_serveur.
                    let t = format!("{e} {e:?}");
                    erreur_de_session(&t, anyhow::Error::new(e).context("lecture PDU"))
                })?;
                if let Some(m) = magneto.as_mut() {
                    m.ajouter(action, &payload);
                }
                if let Some(morceau) = morceau_trop_long(action, &payload, canal_clip) {
                    if morceau == TropLong::Fin {
                        let _ = clip_tx.send(ClipReq::TexteTropLong);
                    }
                    continue;
                }
                // Un ultimatum que la session n'attendait pas remonte en erreur
                // de décodage : c'est pourtant le serveur qui raccroche.
                let sorties = active.process(&mut image, action, &payload).map_err(|e| {
                    let e = anyhow::Error::new(e);
                    erreur_de_session(&format!("{e:#} {e:?}"), e)
                })?;
                peindre_egfx!();
                for o in sorties {
                    match o {
                        ActiveStageOutput::ResponseFrame(f) => framed.write_all(&f).await.context("écriture réponse")?,
                        ActiveStageOutput::GraphicsUpdate(rect) => {
                            dessin_classique = true;
                            dessine.store(true, std::sync::atomic::Ordering::Relaxed);
                            cadence.ajouter(&rect);
                            flush_dirty!();
                        }
                        ActiveStageOutput::Terminate(raison) => {
                            // Le protocole a transmis la cause de la fin et le
                            // sidecar l'a décodée : on la journalise pour que le
                            // journal de 32 lignes repris par l'interface
                            // (`suivre_diagnostic`) l'affiche dans l'incrustation
                            // « Connexion RDP fermée ».
                            eprintln!("{}", motif_terminaison(&raison));
                            // Une fin voulue par l'utilisateur n'est pas une
                            // erreur : l'interface ne l'affiche pas comme telle.
                            if fin_volontaire(&raison) {
                                sink.send(Message::Binary(vec![FIN_VOLONTAIRE].into())).await.ok();
                            }
                            return Ok(Suite::Fini);
                        }
                        ActiveStageOutput::Redirection(r) => return Ok(Suite::Rediriger(r)),
                        ActiveStageOutput::DeactivateAll => {
                            // Le serveur a accepté le changement de résolution : dérouler
                            // la séquence désactivation/réactivation pour renégocier.
                            let mut buf = WriteBuf::new();
                            let mut seq = activation_factory.create();
                            // Ce que le serveur dessine avant d'avoir fini (xrdp
                            // à sa mire de connexion) attend la nouvelle image :
                            // voir `reactivation`.
                            let mut differees = Differees::default();
                            // Hors du `select!` : ni l'interface ni le tic ne sont
                            // servis pendant la réactivation. Elle a donc un délai,
                            // comme la connexion : un serveur qui désactive puis se
                            // tait ne fige pas l'onglet sans fin.
                            let echeance = tokio::time::Instant::now() + DELAI_REACTIVATION;
                            // GNOME Remote Desktop, après une redirection, raccroche
                            // ici quand le canal graphique lui manque.
                            let (size, affichage_neuf) = loop {
                                buf.clear();
                                let ecrit = if seq.next_pdu_hint().is_some() {
                                    let (action, trame) = avant(echeance, framed.read_pdu())
                                        .await?
                                        .map_err(|e| reactivation(e.into()))?;
                                    if let Some(morceau) = morceau_trop_long(action, &trame, canal_clip) {
                                        if morceau == TropLong::Fin {
                                            let _ = clip_tx.send(ClipReq::TexteTropLong);
                                        }
                                        continue;
                                    }
                                    if dessin_precoce(action, &trame) || autre_canal(action, &trame, io_channel_id) {
                                        differees.garder(action, &trame).map_err(reactivation)?;
                                        continue;
                                    }
                                    seq.step(&trame, &mut buf).map_err(|e| reactivation(e.into()))?
                                } else {
                                    seq.step_no_input(&mut buf).map_err(|e| reactivation(e.into()))?
                                };
                                if ecrit.size().is_some() {
                                    framed.write_all(buf.filled()).await.map_err(|e| reactivation(e.into()))?;
                                }
                                if let ConnectionActivationState::Finalized { desktop_size, share_id, display_updates, .. } =
                                    seq.connection_activation_state()
                                {
                                    active.set_share_id(share_id);
                                    break (desktop_size, display_updates);
                                }
                            };
                            affichage = affichage_neuf;
                            let (nw, nh) = taille_sure(size.width, size.height)?;
                            // Sur un serveur qui dessine par le canal graphique, le
                            // ResetGraphics est déjà passé par là : l'image est à la
                            // bonne taille et porte les premières trames de la
                            // nouvelle surface. La recréer ici les effacerait : voir
                            // `nouvelle_taille`. Sur le chemin classique, la taille
                            // change vraiment et le serveur renvoie un
                            // rafraîchissement complet.
                            let attendue = std::mem::take(&mut taille_demandee);
                            if cadence.nouvelle_taille(&mut image, nw, nh) || attendue {
                                // Annonce la nouvelle taille à Avash (réutilise CONNECTED [1][w][h]).
                                let mut msg = vec![1u8];
                                msg.extend_from_slice(&nw.to_le_bytes());
                                msg.extend_from_slice(&nh.to_le_bytes());
                                sink.send(Message::Binary(msg.into())).await.context("annonce resize")?;
                            }
                            // L'image est à sa taille : le dessin mis de côté s'y applique.
                            for (action, trame) in differees.rendre() {
                                for sortie in active.process(&mut image, action, &trame)? {
                                    match sortie {
                                        ActiveStageOutput::ResponseFrame(f) => {
                                            framed.write_all(&f).await.context("écriture réponse")?;
                                        }
                                        ActiveStageOutput::GraphicsUpdate(rect) => {
                                            dessin_classique = true;
                                            dessine.store(true, std::sync::atomic::Ordering::Relaxed);
                                            cadence.ajouter(&rect);
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            // Le canal graphique était peut-être du lot : ses trames
                            // attendent dans leur file, et rien d'autre ne viendra
                            // forcément les en sortir.
                            peindre_egfx!();
                            flush_dirty!();
                            // Après la taille : le PDU porte celle du bureau.
                            ordonner!(cadence.reactivation(affichage));
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    // La boucle ne s'arrête d'elle-même que sur la fermeture de l'interface.
    Ok(Suite::FermeeParInterface)
}

/// Une erreur de la séquence de réactivation, rendue sous `FermeeParLeServeur`
/// quand c'est le serveur qui a raccroché.
fn reactivation(e: anyhow::Error) -> anyhow::Error {
    let e = e.context("réactivation");
    erreur_de_session(&format!("{e:#} {e:?}"), e)
}

/// Délai d'une séquence de réactivation (après un changement de résolution),
/// le même que celui de la connexion.
const DELAI_REACTIVATION: Duration = Duration::from_secs(25);

/// `f`, s'il aboutit avant `echeance` ; sinon l'erreur qui dit que le serveur
/// n'a pas achevé la réactivation.
async fn avant<T>(
    echeance: tokio::time::Instant,
    f: impl std::future::Future<Output = T>,
) -> Result<T> {
    tokio::time::timeout_at(echeance, f).await.map_err(|_| {
        anyhow::anyhow!(
            "Le serveur n'a pas achevé la réactivation de l'affichage (changement de \
             résolution) en {} s : la session est fermée.",
            DELAI_REACTIVATION.as_secs()
        )
    })
}

/// Combien de temps une offre de fichiers attend que le canal du
/// presse-papiers revienne à l'état prêt. Un échange de collage se termine en
/// quelques PDU ; trois secondes couvrent un serveur lent sans faire croire à
/// l'utilisateur que sa copie est partie.
const DELAI_CANAL_PRET: Duration = Duration::from_secs(3);

/// Ligne de la sortie standard qui dit au parent : session ouverte en
/// sécurité RDP standard. Doit rester identique à celle que l'application
/// attend (`rdp_standard::SESSION_OUVERTE`).
pub const LIGNE_SESSION_STANDARD: &str = "SECURITE_STANDARD";

fn annoncer_session_standard(sortie: &mut impl std::io::Write) {
    // Un parent qui ne lit plus (application fermée) ne doit pas faire
    // tomber la session : l'écriture échouée est sans conséquence ici.
    let _ = writeln!(sortie, "{LIGNE_SESSION_STANDARD}");
    let _ = sortie.flush();
}

/// « clipboard channel is not in Ready state » : la bibliothèque ne dit son
/// état que par ce message (l'énumération est privée). C'est le seul refus
/// qui vaille une attente ; les autres sont définitifs.
fn canal_pas_pret(e: &impl std::fmt::Display) -> bool {
    e.to_string().contains("not in Ready state")
}

/// Une nouvelle FormatList du distant : son presse-papiers a changé, quel que
/// soit le format copié. La liste de fichiers précédemment offerte n'est plus
/// valable (ses verrous côté serveur passent en `Expired`) : on l'oublie pour
/// ne pas proposer une réception qui finirait sur « le distant a refusé de
/// servir ». Sauf réception en cours : IronRDP garde alors ses verrous en
/// période de grâce pour que le téléchargement survive au changement de
/// presse-papiers (cf. `lib.rs` « Do NOT clear sent_file_contents_requests
/// here ») ; on ne touche ni la liste ni la pastille de progression tant
/// qu'elle tourne. Un serveur sans verrou n'offre pas cette grâce : l'appelant y
/// interrompt d'abord la réception.
///
/// Rend `true` quand la pastille du front doit être effacée (aucune réception
/// en cours).
fn presse_papiers_distant_a_change<T>(fichiers: &mut Option<T>, reception_en_cours: bool) -> bool {
    if reception_en_cours {
        return false;
    }
    *fichiers = None;
    true
}

/// L'accusé d'une offre qui n'a pas abouti, tel que le front l'attend.
fn accuse_offre_echec(erreur: &str) -> serde_json::Value {
    serde_json::json!({ "sens": "offre", "fichiers": 0, "octets": 0, "erreurs": [erreur] })
}

/// L'accusé d'échec d'une offre de fichiers quand le partage du
/// presse-papiers est coupé, ou `None` s'il est ouvert. Coupé, rien ne part
/// au serveur, pas même la liste des noms (SECURITY.md : « ni annoncé ni
/// réclamé »).
fn refus_d_offre(partage: bool) -> Option<serde_json::Value> {
    (!partage).then(|| {
        accuse_offre_echec(
            "le partage du presse-papiers est coupé : rien n'est offert au bureau distant",
        )
    })
}

/// Le bilan d'une réception demandée (`[16]`) alors qu'il n'y a rien à recevoir :
/// le distant a copié autre chose pendant que la boîte de l'application
/// attendait, ou le partage est coupé. `None` quand elle peut commencer.
fn refus_de_reception(partage: bool, une_liste: bool) -> Option<serde_json::Value> {
    let raison = if !partage {
        "le partage du presse-papiers est coupé"
    } else if !une_liste {
        "le bureau distant a copié autre chose entre-temps"
    } else {
        return None;
    };
    Some(
        serde_json::json!({ "sens": "reception", "fichiers": 0, "octets": 0, "erreurs": [raison] }),
    )
}

/// L'annonce de capacités graphiques à écrire, s'il y en a une.
///
/// Rendue prête à l'emploi : le PDU est déjà encadré pour le canal statique.
pub(crate) fn annonce_egfx(
    active: &mut ActiveStage,
    g: &Graphique<'_>,
) -> Result<Option<(u32, Vec<u8>)>> {
    let Some((id, pdu)) = egfx::annonce_a_emettre(g.canal) else {
        return Ok(None);
    };
    let bytes = active
        .process_svc_processor_messages(egfx::lot_dvc(id, pdu)?)
        .context("encodage egfx")?;
    Ok(Some((id, bytes)))
}

/// Le motif d'un `Terminate` serveur, en français, pour le journal affiché par
/// l'interface. Le vendor ne rend que de l'anglais (`description()`), on traduit
/// donc les deux variantes connues ; `Other` porte une description déjà décodée
/// (raison MCS ou ErrorInfo) qu'on relaie telle quelle.
///
/// Sans lui, une déconnexion par un administrateur, une limite d'inactivité ou
/// une autre ouverture de session ressemblerait à une coupure réseau.
fn motif_terminaison(raison: &GracefulDisconnectReason) -> String {
    let cause = match raison {
        GracefulDisconnectReason::UserInitiated => {
            "déconnexion demandée par l'utilisateur".to_owned()
        }
        GracefulDisconnectReason::ServerInitiated => {
            "déconnexion décidée par le serveur".to_owned()
        }
        GracefulDisconnectReason::Other(description) => description.clone(),
    };
    format!("Le serveur a mis fin à la session : {cause}")
}

/// La session s'arrête-t-elle parce que l'utilisateur l'a quittée lui-même ?
///
/// Windows dit pourquoi par un `ErrorInfo` (MS-RDPBCGR 2.2.5.1.1) : fermeture
/// de session (`ERRINFO_LOGOFF_BY_USER`) ou « Déconnecter » du menu Démarrer
/// (`ERRINFO_RPC_INITIATED_DISCONNECT_BYUSER`). Le vendor n'en garde que la
/// description : on la compare à celle des codes retenus. Un ultimatum MCS
/// « demandé par l'utilisateur » compte aussi. Tout le reste (limite
/// d'inactivité, éviction par un administrateur, autre ouverture de session,
/// arrêt du serveur) reste une fin imprévue, dite à l'utilisateur.
fn fin_volontaire(raison: &GracefulDisconnectReason) -> bool {
    use ironrdp::pdu::rdp::server_error_info::{ErrorInfo, ProtocolIndependentCode};
    match raison {
        GracefulDisconnectReason::UserInitiated => true,
        GracefulDisconnectReason::ServerInitiated => false,
        GracefulDisconnectReason::Other(description) => [
            ProtocolIndependentCode::LogoffByUser,
            ProtocolIndependentCode::RpcInitiatedDisconnectByuser,
        ]
        .into_iter()
        .any(|code| *description == ErrorInfo::ProtocolIndependentCode(code).description()),
    }
}

#[cfg(test)]
mod tests_fin_volontaire {
    use super::fin_volontaire;
    use ironrdp::pdu::rdp::server_error_info::{ErrorInfo, ProtocolIndependentCode};
    use ironrdp::session::GracefulDisconnectReason;

    fn par_code(code: ProtocolIndependentCode) -> GracefulDisconnectReason {
        GracefulDisconnectReason::Other(ErrorInfo::ProtocolIndependentCode(code).description())
    }

    #[test]
    fn fermer_sa_session_ou_se_deconnecter_est_une_fin_volontaire() {
        assert!(fin_volontaire(&par_code(
            ProtocolIndependentCode::LogoffByUser
        )));
        assert!(fin_volontaire(&par_code(
            ProtocolIndependentCode::RpcInitiatedDisconnectByuser
        )));
        assert!(fin_volontaire(&GracefulDisconnectReason::UserInitiated));
    }

    #[test]
    fn une_fin_imposee_par_le_serveur_reste_imprevue() {
        for code in [
            ProtocolIndependentCode::IdleTimeout,
            ProtocolIndependentCode::LogonTimeout,
            ProtocolIndependentCode::RpcInitiatedDisconnect,
            ProtocolIndependentCode::RpcInitiatedLogoff,
            ProtocolIndependentCode::DisconnectedByOtherconnection,
            ProtocolIndependentCode::ServerDeniedConnection,
        ] {
            assert!(!fin_volontaire(&par_code(code)), "{code:?}");
        }
        assert!(!fin_volontaire(&GracefulDisconnectReason::ServerInitiated));
        assert!(!fin_volontaire(&GracefulDisconnectReason::Other(
            String::new()
        )));
    }
}

#[cfg(test)]
mod tests_motif_terminaison {
    use super::motif_terminaison;
    use ironrdp::session::GracefulDisconnectReason;

    /// Chaque variante doit produire une phrase non vide qui nomme la fin de session ; `Other` doit
    /// relayer la description décodée par le sidecar (limite d'inactivité,
    /// éviction par un administrateur, autre ouverture de session…).
    #[test]
    fn chaque_raison_donne_un_motif_lisible() {
        let u = motif_terminaison(&GracefulDisconnectReason::UserInitiated);
        let s = motif_terminaison(&GracefulDisconnectReason::ServerInitiated);
        let o = motif_terminaison(&GracefulDisconnectReason::Other(
            "The disconnection was initiated by the server administration tool.".to_owned(),
        ));
        for m in [&u, &s, &o] {
            assert!(
                m.contains("Le serveur a mis fin à la session"),
                "motif muet : {m}"
            );
        }
        // Les deux variantes connues sont traduites (pas l'anglais du vendor).
        assert!(u.contains("utilisateur"));
        assert!(s.contains("serveur"));
        // `Other` relaie la description décodée sans la perdre.
        assert!(o.contains("server administration tool"));
    }
}

#[cfg(test)]
mod tests_presse_papiers_distant {
    use super::presse_papiers_distant_a_change;

    /// Des fichiers puis un mot copiés sur le distant : une nouvelle FormatList
    /// hors réception oublie la liste (verrous expirés) et efface la pastille.
    #[test]
    fn un_changement_hors_reception_oublie_la_liste_et_efface_la_pastille() {
        let mut fichiers = Some(("liste", 42u32));
        assert!(presse_papiers_distant_a_change(&mut fichiers, false));
        assert!(fichiers.is_none());
    }

    /// Réception en cours : IronRDP garde ses verrous en période de grâce pour
    /// que le téléchargement survive au changement de presse-papiers. On ne
    /// touche alors ni la liste ni la pastille de progression.
    #[test]
    fn une_reception_en_cours_preserve_la_liste_et_la_pastille() {
        let mut fichiers = Some(("liste", 42u32));
        assert!(!presse_papiers_distant_a_change(&mut fichiers, true));
        assert!(fichiers.is_some());
    }
}

#[cfg(test)]
mod tests_offre_en_attente {
    use super::*;

    /// Un `[16]` qui n'a rien à recevoir reçoit un bilan d'échec, sans dossier :
    /// l'interface quitte « en cours » au lieu d'attendre sans fin.
    #[test]
    fn une_reception_sans_liste_ou_partage_coupe_est_refusee_et_dite() {
        for (partage, liste) in [(true, false), (false, true), (false, false)] {
            let refus = refus_de_reception(partage, liste).expect("un refus");
            assert_eq!(refus["sens"], "reception");
            assert!(refus.get("dossier").is_none());
            assert!(!refus["erreurs"][0].as_str().unwrap().is_empty());
        }
        assert!(refus_de_reception(true, true).is_none());
    }

    /// Partage du presse-papiers coupé : une offre de fichiers est refusée
    /// avec un accusé, ouvert elle passe.
    #[test]
    fn une_offre_partage_coupe_n_annonce_rien() {
        let refus = refus_d_offre(false).expect("partage coupé : refus");
        assert_eq!(
            (refus["sens"].as_str(), refus["fichiers"].as_u64()),
            (Some("offre"), Some(0))
        );
        assert!(refus["erreurs"][0].as_str().unwrap().contains("coupé"));
        assert!(refus_d_offre(true).is_none());
    }

    /// Le refus « pas prêt » de la bibliothèque est reconnu, et lui seul.
    /// Une offre déposée dans la foulée d'une réception attend le canal au
    /// lieu d'échouer.
    #[test]
    fn seul_le_refus_pas_pret_vaut_une_attente() {
        assert!(canal_pas_pret(
            &"[initiate_file_copy] other (clipboard channel is not in Ready state)"
        ));
        assert!(!canal_pas_pret(
            &"[initiate_file_copy] other (file list too long)"
        ));
        assert!(!canal_pas_pret(&""));
        let accuse = accuse_offre_echec("le canal du presse-papiers n'est pas ouvert");
        assert_eq!(accuse["sens"], "offre");
        assert_eq!(accuse["fichiers"], 0);
        assert_eq!(
            accuse["erreurs"][0],
            "le canal du presse-papiers n'est pas ouvert"
        );
    }
}

#[cfg(test)]
mod tests_reprise_annoncee {
    use super::executer;
    use crate::acces_local::Poste;
    use futures_util::StreamExt as _;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::Message;

    type Interface = tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >;

    /// Un poste déjà établi, comme au second tour d'une redirection : l'écoute
    /// locale, et la WebSocket de l'interface acceptée de l'autre côté.
    async fn poste_etabli() -> (Poste, Interface) {
        let ecoute = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = ecoute.local_addr().unwrap().port();
        let interface = tokio::spawn(async move {
            tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/"))
                .await
                .expect("poignée WebSocket de l'interface")
                .0
        });
        let (tcp, _) = ecoute.accept().await.unwrap();
        let ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let (sink, stream) = ws.split();
        let poste = Poste {
            _listener: ecoute,
            sink,
            stream,
        };
        (poste, interface.await.unwrap())
    }

    /// Un port où personne n'écoute : la connexion RDP y échoue aussitôt.
    fn port_ferme() -> u16 {
        let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        l.local_addr().unwrap().port()
    }

    /// Une redirection ou une reprise refait toute la connexion alors que
    /// l'interface a déjà reçu `[1] CONNECTED` : chaque tour qui suit le premier
    /// commence par `[23] REPRISE`, avant même d'ouvrir le TCP.
    #[tokio::test]
    async fn la_reprise_annonce_son_debut() {
        let (poste, mut interface) = poste_etabli().await;
        let mut poste = Some(poste);
        let port = port_ferme().to_string();
        let args = crate::args::parse_args_de(
            &[
                "--host",
                "127.0.0.1",
                "--port",
                &port,
                "-u",
                "x",
                "--sans-son",
            ],
            "p",
        )
        .unwrap();
        let dessine = std::sync::atomic::AtomicBool::new(false);
        let etat = super::EtatInterface::depuis(&args);
        let issue = executer(
            &args,
            None,
            &mut poste,
            crate::egfx::Politique::Accepter,
            &dessine,
            &etat,
        )
        .await;
        assert!(issue.is_err(), "personne n'écoute sur ce port");
        // Fermer le poste ferme la WebSocket : la lecture ne peut pas attendre.
        drop(poste);
        let premier = interface.next().await;
        assert!(
            matches!(&premier, Some(Ok(Message::Binary(b))) if b.as_ref() == [23u8]),
            "le tour de reprise doit s'annoncer par [23] : {premier:?}"
        );
    }
}

#[cfg(test)]
mod tests_etat_interface {
    use super::EtatInterface;
    use std::sync::atomic::Ordering;

    fn args(drapeaux: &[&str]) -> crate::args::Args {
        let mut v = vec!["--host", "h", "-u", "x"];
        v.extend_from_slice(drapeaux);
        crate::args::parse_args_de(&v, "p").unwrap()
    }

    /// Coupé au lancement, le partage l'est avant même la première connexion.
    #[test]
    fn le_partage_coupe_au_lancement_l_est_des_le_premier_tour() {
        assert!(!EtatInterface::depuis(&args(&["--sans-presse-papiers"]))
            .partage
            .load(Ordering::Relaxed));
        assert!(EtatInterface::depuis(&args(&[]))
            .partage
            .load(Ordering::Relaxed));
    }

    /// Le dos du presse-papiers d'un tour neuf lit le même drapeau que celui
    /// que `[12]` a coupé au tour d'avant : une reprise ne le rallume pas.
    #[test]
    fn le_partage_coupe_survit_a_une_reprise() {
        let etat = EtatInterface::depuis(&args(&[]));
        let tour_1 = etat.partage.clone();
        tour_1.store(false, Ordering::Relaxed); // [12, 0] reçu au premier tour
        drop(tour_1);
        let tour_2 = etat.partage.clone();
        assert!(!tour_2.load(Ordering::Relaxed));
    }
}

#[cfg(test)]
mod tests_session_standard {
    use super::{annoncer_session_standard, LIGNE_SESSION_STANDARD};

    /// C'est sur cette ligne de
    /// la sortie standard, exacte et seule sur sa ligne, que l'application
    /// inscrit un accord « toujours pour cet hôte » : elle est un contrat
    /// entre les deux programmes, comme `FICHIERS_CADUC`.
    #[test]
    fn la_session_standard_s_annonce_au_parent_par_une_ligne_exacte() {
        let mut sortie = Vec::new();
        annoncer_session_standard(&mut sortie);
        assert_eq!(sortie, b"SECURITE_STANDARD\n");
        assert_eq!(LIGNE_SESSION_STANDARD, "SECURITE_STANDARD");
    }
}

#[cfg(test)]
mod tests_delai_reactivation {
    use super::{avant, DELAI_REACTIVATION};
    use std::time::Duration;

    /// Un serveur qui désactive puis se tait : la lecture de la réactivation
    /// rend une erreur à l'échéance, au lieu de figer l'onglet. L'échéance de
    /// la session est celle de la connexion.
    #[tokio::test]
    async fn une_reactivation_muette_rend_une_erreur_dans_le_delai() {
        assert_eq!(DELAI_REACTIVATION, Duration::from_secs(25));
        let echeance = tokio::time::Instant::now() + Duration::from_millis(50);
        let issue = tokio::time::timeout(
            Duration::from_secs(5),
            avant(echeance, std::future::pending::<std::io::Result<()>>()),
        )
        .await
        .expect("l'échéance n'a pas été tenue");
        let e = issue.expect_err("une attente sans fin");
        assert!(e.to_string().contains("réactivation"), "{e}");
        // Ce qui arrive à temps passe tel quel.
        let rendu = avant(tokio::time::Instant::now() + DELAI_REACTIVATION, async {
            7
        })
        .await
        .unwrap();
        assert_eq!(rendu, 7);
    }
}
