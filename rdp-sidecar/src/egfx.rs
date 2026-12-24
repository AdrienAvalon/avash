//! Canal graphique EGFX (MS-RDPEGFX).
//!
//! # Pourquoi ce module existe
//!
//! GNOME Remote Desktop, et les serveurs Windows récents quand on le leur
//! demande, n'envoient pas leurs images par les mises à jour bitmap
//! historiques, mais par un **canal dynamique** dédié. Sans lui, la connexion
//! aboutit et l'écran reste vide.
//!
//! IronRDP fournit les *codecs* (`zgfx`, `progressive`, `clearcodec`) mais
//! aucune couche protocole : ni le canal, ni les PDU, ni la gestion des
//! surfaces. C'est ce que ce module apporte.
//!
//! # Ce que le canal transporte
//!
//! Tout le flux est comprimé par ZGFX. Une fois décomprimé, il contient une
//! suite de PDU précédés d'un en-tête commun (identifiant, drapeaux, longueur).

use ironrdp::core as ironrdp_core;
use ironrdp::dvc::{DvcMessage, DvcProcessor};
use ironrdp::pdu::PduResult;

use crate::args::TAILLE_MAX;
use crate::progressif;
use crate::surface::{Cache, Surface, Zone};
use crate::trames::RECTS_MAX;
use crate::verrou::Verrou as _;

/// Trace du canal graphique : évaluée une seule fois, pas à chaque PDU. `var_os`
/// prend le verrou global de l'environnement et parcourt `environ` ; l'appeler
/// des centaines de fois par trame (un PDU par tuile) serait un coût inutile
/// sur le chemin chaud.
static TRACE: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| std::env::var_os("AVASH_EGFX_TRACE").is_some());

/// Nom du canal, imposé par la spécification.
pub const CHANNEL_NAME: &str = "Microsoft::Windows::RDS::Graphics";

// Identifiants de PDU (MS-RDPEGFX 2.2.1.5).
const CMD_WIRE_TO_SURFACE_1: u16 = 0x0001;
const CMD_WIRE_TO_SURFACE_2: u16 = 0x0002;
const CMD_DELETE_ENCODING_CONTEXT: u16 = 0x0003;
const CMD_SOLIDFILL: u16 = 0x0004;
const CMD_SURFACE_TO_SURFACE: u16 = 0x0005;
const CMD_SURFACE_TO_CACHE: u16 = 0x0006;
const CMD_CACHE_TO_SURFACE: u16 = 0x0007;
const CMD_EVICT_CACHE_ENTRY: u16 = 0x0008;
const CMD_CREATE_SURFACE: u16 = 0x0009;
const CMD_DELETE_SURFACE: u16 = 0x000A;
const CMD_START_FRAME: u16 = 0x000B;
const CMD_END_FRAME: u16 = 0x000C;
const CMD_FRAME_ACKNOWLEDGE: u16 = 0x000D;
const CMD_RESET_GRAPHICS: u16 = 0x000E;
const CMD_MAP_SURFACE_TO_OUTPUT: u16 = 0x000F;
const CMD_CACHE_IMPORT_OFFER: u16 = 0x0010;
const CMD_CACHE_IMPORT_REPLY: u16 = 0x0011;
/// RemoteFX Progressive : le seul codec que nous décodions, et celui que GNOME
/// Remote Desktop retient dès lors que le client n'annonce pas H.264.
const CODEC_CAPROGRESSIVE: u16 = 0x0009;
/// ClearCodec : celui que Windows emploie pour l'essentiel de son dessin sur le
/// canal graphique. Il s'appuie sur des caches (glyphes et barres verticales)
/// qui vivent d'une image à l'autre : le décodeur doit durer toute la session,
/// sinon une image sur deux devient illisible.
const CODEC_CLEARCODEC: u16 = 0x0008;
/// Codec planaire de RDP 6, employé pour de petites zones.
const CODEC_PLANAIRE: u16 = 0x000A;
const CODEC_NON_COMPRESSE: u16 = 0x0000;
const CMD_CAPS_ADVERTISE: u16 = 0x0012;
const CMD_CAPS_CONFIRM: u16 = 0x0013;
const CMD_MAP_SURFACE_TO_WINDOW: u16 = 0x0014;
const CMD_QOE_FRAME_ACKNOWLEDGE: u16 = 0x0015;
const CMD_MAP_SURFACE_TO_SCALED_OUTPUT: u16 = 0x0016;
const CMD_MAP_SURFACE_TO_SCALED_WINDOW: u16 = 0x0017;

/// Nomme un identifiant de PDU, pour les traces.
#[must_use]
pub fn nom_pdu(id: u16) -> &'static str {
    match id {
        CMD_WIRE_TO_SURFACE_1 => "WireToSurface1",
        CMD_WIRE_TO_SURFACE_2 => "WireToSurface2",
        CMD_DELETE_ENCODING_CONTEXT => "DeleteEncodingContext",
        CMD_SOLIDFILL => "SolidFill",
        CMD_SURFACE_TO_SURFACE => "SurfaceToSurface",
        CMD_SURFACE_TO_CACHE => "SurfaceToCache",
        CMD_CACHE_TO_SURFACE => "CacheToSurface",
        CMD_EVICT_CACHE_ENTRY => "EvictCacheEntry",
        CMD_CREATE_SURFACE => "CreateSurface",
        CMD_DELETE_SURFACE => "DeleteSurface",
        CMD_START_FRAME => "StartFrame",
        CMD_END_FRAME => "EndFrame",
        CMD_FRAME_ACKNOWLEDGE => "FrameAcknowledge",
        CMD_RESET_GRAPHICS => "ResetGraphics",
        CMD_MAP_SURFACE_TO_OUTPUT => "MapSurfaceToOutput",
        CMD_CACHE_IMPORT_OFFER => "CacheImportOffer",
        CMD_CACHE_IMPORT_REPLY => "CacheImportReply",
        CMD_CAPS_ADVERTISE => "CapsAdvertise",
        CMD_CAPS_CONFIRM => "CapsConfirm",
        CMD_MAP_SURFACE_TO_WINDOW => "MapSurfaceToWindow",
        CMD_QOE_FRAME_ACKNOWLEDGE => "QoeFrameAcknowledge",
        CMD_MAP_SURFACE_TO_SCALED_OUTPUT => "MapSurfaceToScaledOutput",
        CMD_MAP_SURFACE_TO_SCALED_WINDOW => "MapSurfaceToScaledWindow",
        _ => "inconnu",
    }
}

/// Convertit une image BGRA (ordre du protocole RDP) en RGBA opaque, en une
/// allocation dimensionnée d'avance : la taille de sortie est connue à l'octet
/// près. Employé quand la source est empruntée (non compressé).
fn bgra_vers_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(bgra.len());
    for p in bgra.as_chunks::<4>().0 {
        rgba.extend_from_slice(&[p[2], p[1], p[0], 0xFF]);
    }
    rgba
}

/// Même conversion, mais SUR PLACE, quand on possède déjà le tampon (sortie
/// ClearCodec) : on échange rouge et bleu et on force l'opacité, sans allouer un
/// second tampon plein écran par image.
fn bgra_vers_rgba_sur_place(mut bgra: Vec<u8>, taille: usize) -> Vec<u8> {
    bgra.truncate(taille);
    for p in bgra.as_chunks_mut::<4>().0 {
        p.swap(0, 2); // B <-> R
        p[3] = 0xFF; // opaque
    }
    bgra
}

/// Accusé de réception d'une trame (MS-RDPEGFX 2.2.2.13).
///
/// Sans lui, le serveur considère que le client n'arrive plus à suivre et cesse
/// d'envoyer des images au bout de quelques trames.
fn frame_acknowledge(trame: u32, total: u32) -> Vec<u8> {
    let mut m = Vec::with_capacity(20);
    m.extend_from_slice(&CMD_FRAME_ACKNOWLEDGE.to_le_bytes());
    m.extend_from_slice(&0u16.to_le_bytes()); // drapeaux
    m.extend_from_slice(&20u32.to_le_bytes()); // longueur totale
    m.extend_from_slice(&0u32.to_le_bytes()); // profondeur de file : on suit
    m.extend_from_slice(&trame.to_le_bytes());
    m.extend_from_slice(&total.to_le_bytes());
    m
}

/// Détaille le contenu d'un flux RemoteFX Progressive, pour la mise au point.
fn inspecter_progressif(flux: &[u8]) {
    match ironrdp::pdu::codecs::rfx::progressive::decode_progressive_stream(flux) {
        Err(e) => eprintln!("  progressif : illisible ({e})"),
        Ok(blocs) => {
            use ironrdp::pdu::codecs::rfx::progressive::{ProgressiveBlock, ProgressiveTile};
            for b in &blocs {
                match b {
                    ProgressiveBlock::Sync(_) => eprintln!("  bloc Sync"),
                    ProgressiveBlock::Context(c) => eprintln!("  bloc Context {c:?}"),
                    ProgressiveBlock::FrameBegin(f) => eprintln!("  bloc FrameBegin {f:?}"),
                    ProgressiveBlock::FrameEnd(_) => eprintln!("  bloc FrameEnd"),
                    ProgressiveBlock::Region(r) => {
                        let genres = r
                            .tiles
                            .iter()
                            .map(|t| match t {
                                ProgressiveTile::Simple(_) => "simple",
                                ProgressiveTile::First(_) => "first",
                                ProgressiveTile::Upgrade(_) => "upgrade",
                            })
                            .collect::<std::collections::BTreeSet<_>>();
                        // Le drapeau de différence (bit 0) change tout le sens
                        // d'une tuile : ses coefficients s'ajoutent aux précédents.
                        let differences = r
                            .tiles
                            .iter()
                            .filter(|t| match t {
                                ProgressiveTile::Simple(t) => t.flags & 1 != 0,
                                ProgressiveTile::First(t) => t.flags & 1 != 0,
                                ProgressiveTile::Upgrade(_) => false,
                            })
                            .count();
                        eprintln!(
                            "  bloc Region : {} rect {:?}, {} tuiles ({genres:?}, {differences} en différence), \
                             extrapolation {}, {} quantificateurs, {} paliers",
                            r.rects.len(),
                            r.rects
                                .iter()
                                .map(|z| (z.x, z.y, z.width, z.height))
                                .collect::<Vec<_>>(),
                            r.tiles.len(),
                            r.uses_reduce_extrapolate(),
                            r.quant_vals.len(),
                            r.quant_prog_vals.len(),
                        );
                    }
                }
            }
        }
    }
}

/// Décrit un flux ClearCodec pour le journal : drapeaux, glyphe, couches et
/// sous-codecs de chaque région.
fn inspecter_clearcodec(flux: &[u8]) {
    use ironrdp::pdu::codecs::clearcodec::{decode_subcodec_layer, ClearCodecBitmapStream};
    let mut src = ironrdp::core::ReadCursor::new(flux);
    match ClearCodecBitmapStream::decode(&mut src) {
        Err(e) => eprintln!("  clearcodec : illisible ({e})"),
        Ok(s) => {
            eprintln!(
                "  clearcodec : drapeaux {:#04x} séquence {} glyphe {:?}{}",
                s.flags,
                s.seq_number,
                s.glyph_index,
                if s.is_glyph_hit() {
                    " (réutilisé)"
                } else {
                    ""
                }
            );
            if let Some(c) = &s.composite {
                eprintln!(
                    "  couches : résiduelle {} octets, bandes {} octets, sous-codecs {} octets",
                    c.residual_data.len(),
                    c.bands_data.len(),
                    c.subcodec_data.len()
                );
                if !c.subcodec_data.is_empty() {
                    match decode_subcodec_layer(c.subcodec_data) {
                        Err(e) => eprintln!("  sous-codecs : illisibles ({e})"),
                        Ok(regions) => {
                            for r in regions {
                                eprintln!(
                                    "  sous-codec {:?} : ({},{}) {}×{} {} octets",
                                    r.codec_id,
                                    r.x_start,
                                    r.y_start,
                                    r.width,
                                    r.height,
                                    r.bitmap_data.len()
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Un PDU EGFX, en-tête retiré, emprunté au segment décompressé.
///
/// Emprunt et non copie : `traiter` ne lit le PDU que par emprunt, une copie
/// ferait repasser tout le flux graphique par l'allocateur.
#[derive(Debug)]
pub struct Pdu<'a> {
    pub id: u16,
    pub charge: &'a [u8],
}

/// Découpe un flux décomprimé en PDU.
///
/// Un segment en contient souvent plusieurs. S'arrêter au premier ferait perdre
/// silencieusement des images.
#[must_use]
pub fn decouper(o: &[u8]) -> Vec<Pdu<'_>> {
    let mut v = Vec::new();
    let mut i = 0usize;
    while i + 8 <= o.len() {
        let id = u16::from_le_bytes([o[i], o[i + 1]]);
        let n = u32::from_le_bytes([o[i + 4], o[i + 5], o[i + 6], o[i + 7]]) as usize;
        // Une longueur mensongère ne doit ni déborder ni faire boucler sans fin.
        if n < 8 || i + n > o.len() {
            break;
        }
        v.push(Pdu {
            id,
            charge: &o[i + 8..i + n],
        });
        i += n;
    }
    v
}

/// Versions de capacités annoncées (MS-RDPEGFX 2.2.3).
/// Versions de capacités graphiques (MS-RDPEGFX 2.2.3), de la plus récente à la
/// plus ancienne, l'ordre dans lequel les serveurs les examinent.
///
/// Les drapeaux disent ce que nous savons faire, et surtout ce que nous ne
/// savons pas : `AVC_DISABLED` sur toutes les versions 10 et suivantes, faute
/// de décodeur H.264. Sans lui, un serveur qui accepte l'une de ces versions
/// enverrait de la vidéo que nous ne saurions pas lire. La 8.1 n'a rien à
/// désactiver : on se contente de ne pas y annoncer `AVC420_ENABLED`.
///
/// La 10.1 est la seule dont le champ de drapeaux n'en est pas un : la
/// spécification y place un champ réservé, que les serveurs ignorent.
///
/// La 10.3 n'est pas annoncée : ses drapeaux n'ont pas `SMALL_CACHE`, et un
/// serveur qui la retiendrait compterait sur le cache de 100 Mo de la
/// spécification, quand le nôtre en garde 16 (`surface::Cache`). Un serveur
/// qui la connaît connaît aussi la 10.2, qu'il retient à sa place.
const CAPS_FLAG_SMALL_CACHE: u32 = 0x0000_0002;
const CAPS_FLAG_AVC_DISABLED: u32 = 0x0000_0020;
const CAPVERSION_8: u32 = 0x0008_0004;
const VERSIONS: &[(u32, u32)] = &[
    (0x000A_0701, CAPS_FLAG_AVC_DISABLED | CAPS_FLAG_SMALL_CACHE), // 10.7
    (0x000A_0600, CAPS_FLAG_AVC_DISABLED | CAPS_FLAG_SMALL_CACHE), // 10.6
    (0x000A_0502, CAPS_FLAG_AVC_DISABLED | CAPS_FLAG_SMALL_CACHE), // 10.5
    (0x000A_0400, CAPS_FLAG_AVC_DISABLED | CAPS_FLAG_SMALL_CACHE), // 10.4
    (0x000A_0200, CAPS_FLAG_AVC_DISABLED | CAPS_FLAG_SMALL_CACHE), // 10.2
    (0x000A_0100, 0),                                              // 10.1
    (0x000A_0002, CAPS_FLAG_AVC_DISABLED | CAPS_FLAG_SMALL_CACHE), // 10.0
    (0x0008_0105, CAPS_FLAG_SMALL_CACHE),                          // 8.1
    (CAPVERSION_8, CAPS_FLAG_SMALL_CACHE),                         // 8.0
];

/// Annonce de capacités du canal graphique (MS-RDPEGFX 2.2.2.1).
///
/// Rien n'est compressé ici : contrairement au sens serveur → client, le serveur
/// lit ce canal sans passer par ZGFX (`rdpgfx_server_receive_pdu` attaque
/// directement l'en-tête). Un segment ZGFX en tête ferait lire n'importe quoi.
pub fn caps_advertise() -> Vec<u8> {
    let mut corps = Vec::with_capacity(2 + VERSIONS.len() * 12);
    corps.extend_from_slice(&u16::try_from(VERSIONS.len()).unwrap_or(0).to_le_bytes());
    for (version, drapeaux) in VERSIONS {
        corps.extend_from_slice(&version.to_le_bytes());
        corps.extend_from_slice(&4u32.to_le_bytes()); // longueur des données
        corps.extend_from_slice(&drapeaux.to_le_bytes());
    }
    let mut m = Vec::with_capacity(corps.len() + 8);
    m.extend_from_slice(&CMD_CAPS_ADVERTISE.to_le_bytes());
    m.extend_from_slice(&0u16.to_le_bytes()); // drapeaux
    m.extend_from_slice(&u32::try_from(corps.len() + 8).unwrap_or(0).to_le_bytes());
    m.extend_from_slice(&corps);
    m
}

/// Ce serveur a-t-il besoin du canal graphique ?
///
/// La question ne peut pas se trancher à l'avance, et se tromper coûte cher
/// dans les deux sens. Un serveur Windows dessine par le chemin classique,
/// mais **le seul fait d'accepter le canal graphique le fait taire** : il tient
/// alors pour acquis que le client dessinera par là, et n'envoie plus rien
/// d'autre. Refuser le canal, à l'inverse, laisse GNOME Remote Desktop sans
/// aucun moyen d'afficher quoi que ce soit.
///
/// Il n'existe pas non plus de signe fiable pour les distinguer d'avance : la
/// redirection de session, tentante, se retrouve aussi devant un serveur
/// Windows qui répartit ses sessions. Alors on observe. On refuse le canal,
/// on attend ; si rien n'est dessiné, on se reconnecte en l'acceptant, et on
/// l'écrit à côté des empreintes de certificats. La lenteur ne se paie qu'une fois par serveur.
///
/// `AVASH_EGFX` tranche à la main si besoin : `toujours` ou `jamais`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Politique {
    /// Canal refusé : on verra bien si le serveur dessine autrement.
    Observer,
    /// Canal accepté : ce serveur a déjà montré qu'il n'a que celui-là.
    Accepter,
}

impl Politique {
    /// Ce que l'on sait de `cle` (« hôte:port »), mémoire et réglage compris.
    #[must_use]
    pub fn pour(cle: &str, memoire: Option<&std::path::Path>) -> Self {
        match std::env::var("AVASH_EGFX").as_deref() {
            Ok("toujours") => return Self::Accepter,
            Ok("jamais") => return Self::Observer,
            _ => {}
        }
        let Some(chemin) = memoire else {
            return Self::Observer;
        };
        match std::fs::read_to_string(chemin) {
            Ok(t) if t.lines().any(|l| l.trim() == cle) => Self::Accepter,
            _ => Self::Observer,
        }
    }
}

/// Retient que `cle` a besoin du canal graphique. Silencieux en cas d'échec :
/// ne pas pouvoir écrire coûte une reconnexion de plus la prochaine fois, ce
/// qui ne justifie pas de refuser la session en cours.
pub fn memoriser(cle: &str, chemin: &std::path::Path) {
    if Politique::pour(cle, Some(chemin)) == Politique::Accepter {
        return;
    }
    // Ajout en O_APPEND plutôt que relecture puis `rename` : deux sidecars
    // mémorisant au même instant des serveurs distincts effaceraient la ligne
    // de l'autre. Un `write_all` unique en O_APPEND est atomique entre processus
    // sur un FS local ; une ligne en double est inoffensive (`Politique::pour`
    // teste `any`).
    if let Some(dir) = chemin.parent() {
        let _ = std::fs::create_dir_all(dir);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    // Un fichier hérité édité à la main sans saut de ligne final collerait
    // notre ligne à la dernière (« autre:3389hote:3389 ») : `Politique::pour`
    // comparant ligne à ligne, ni l'ancienne ni la nouvelle ne correspondraient
    // plus. Comme `memoriser_empreinte`, on préfixe un saut de ligne au besoin.
    let besoin_saut = std::fs::read_to_string(chemin)
        .map(|ancien| !ancien.is_empty() && !ancien.ends_with('\n'))
        .unwrap_or(false);
    use std::io::Write as _;
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    if let Ok(mut fichier) = options.open(chemin) {
        let ligne = if besoin_saut {
            format!("\n{cle}\n")
        } else {
            format!("{cle}\n")
        };
        let _ = fichier.write_all(ligne.as_bytes());
    }
}

/// Identifiant du canal graphique, partagé avec la boucle de session.
///
/// `None` tant que le serveur ne l'a pas créé ; l'annonce est émise puis la
/// case remise à `None`, pour n'annoncer qu'une fois par ouverture.
pub type CanalPartage = std::sync::Arc<std::sync::Mutex<Option<u32>>>;

/// Un morceau d'image décodé, prêt à être peint aux coordonnées de l'écran.
#[derive(Debug)]
pub struct Trame {
    pub x: u16,
    pub y: u16,
    pub largeur: u16,
    pub hauteur: u16,
    pub pixels: Vec<u8>,
}

/// Ce que le canal graphique a produit et que la boucle de session doit reprendre.
///
/// Le décodage a lieu dans le processeur du canal, enfoui dans la pile IronRDP ;
/// la peinture et l'interface appartiennent à la boucle. Cette structure est le
/// seul lien entre les deux.
#[derive(Debug, Default)]
pub struct Sortie {
    pub trames: Vec<Trame>,
    /// Nouvelle taille du bureau, quand le serveur a réinitialisé la scène.
    pub taille: Option<(u16, u16)>,
}

pub type FilePartagee = std::sync::Arc<std::sync::Mutex<Sortie>>;

/// Nombre maximal de surfaces vivantes. `surfaces` accepte 65536 identifiants
/// distincts (u16) ; borner les CÔTÉS d'une surface (`TAILLE_MAX`) ne borne pas
/// leur NOMBRE. Même en allocation paresseuse, chaque `CreateSurface` ajoute un
/// mappage mémoire, et 65536 d'entre eux dépassent `vm.max_map_count` : le
/// sidecar est tué, donc la session. On plafonne comme le cache plafonne ses
/// emplacements (`EMPLACEMENTS_MAX`, surface.rs). Un bureau n'en emploie
/// qu'une poignée ; 64 laisse toute la marge utile.
const SURFACES_MAX: usize = 64;

/// Budget global d'octets de pixels des surfaces vivantes. Le plafond de nombre
/// ne suffit pas seul : 64 surfaces de 8192×8192×4 feraient encore 17 Gio. On
/// borne la somme à 512 Mio (deux écrans 8K), engagés au fur et à mesure des
/// `SolidFill` et images, et rendus à `DeleteSurface`.
///
/// Ce budget ne compte que les PIXELS. L'état des tuiles progressives
/// (`progressif::EtatTuile`, environ 36 Kio par tuile de 64 × 64) s'y ajoute,
/// jusqu'à 1,15 Gio au plafond, ainsi que le tampon planaire, la file des
/// trames et les tampons transitoires du décodage.
const OCTETS_SURFACES_MAX: usize = 512 * 1024 * 1024;

/// Budget de calcul d'un segment : pixels écrits dans les surfaces par un
/// appel à `process`, au plus `TRAVAIL_PAR_AIRE` fois l'aire des surfaces
/// vivantes, plus `TRAVAIL_SOCLE`.
///
/// Les compteurs `u16` du protocole pilotent des recopies proportionnelles à la
/// surface : un `SolidFill` de 65 535 rectangles plein cadre tient en 524 Ko et
/// demanderait des heures d'écriture, dans la tâche qui sert aussi l'interface.
/// Un serveur honnête repeint au plus quelques fois son écran par segment ;
/// au-delà, le segment est abandonné et la session fermée.
const TRAVAIL_PAR_AIRE: usize = 16;
const TRAVAIL_SOCLE: usize = 16 << 20;

/// Octets de pixels d'une surface de `largeur`×`hauteur` (RGBA).
fn octets_surface(largeur: u16, hauteur: u16) -> usize {
    usize::from(largeur) * usize::from(hauteur) * 4
}

/// Budget d'octets de pixels publiés vers la file d'affichage par appel à
/// `process` (un segment ZGFX). Sans lui, un segment de milliers de PDU plein
/// écran empilerait des centaines de gigaoctets dans la file avant que la
/// boucle de session ne la vide (OOM du sidecar).
/// La première zone d'un appel passe toujours (le test précède l'extraction).
/// Au-delà du budget (dès la deuxième zone plein écran en 5K), plus rien ne
/// s'empile : les zones restantes se fusionnent, surface par surface, et leur
/// état final part une seule fois en fin de segment (`publier_restes`).
const OCTETS_PUBLIES_MAX: usize = 64 * 1024 * 1024;

/// Aire d'une zone, en pixels.
fn aire(z: Zone) -> usize {
    usize::from(z.largeur) * usize::from(z.hauteur)
}

/// Boîte englobante d'un ensemble de zones déjà rognées sur leur surface.
/// Au-delà de `RECTS_MAX` zones dans un même PDU, `publier` ne publie qu'elle :
/// la surface porte déjà l'état final de toutes les écritures, et `peindre_egfx!`
/// refusionne de toute façon la zone sale en `RECTS_MAX` rectangles. `None` pour
/// une tranche vide. Les zones étant rognées, `x + largeur` ne dépasse pas
/// `TAILLE_MAX` et tient dans un `u16` ; `saturating_add` garde par défense.
fn boite_englobante(zones: &[Zone]) -> Option<Zone> {
    let mut it = zones.iter();
    let p = it.next()?;
    let (mut x0, mut y0) = (p.x, p.y);
    let mut x1 = p.x.saturating_add(p.largeur);
    let mut y1 = p.y.saturating_add(p.hauteur);
    for z in it {
        x0 = x0.min(z.x);
        y0 = y0.min(z.y);
        x1 = x1.max(z.x.saturating_add(z.largeur));
        y1 = y1.max(z.y.saturating_add(z.hauteur));
    }
    Some(Zone {
        x: x0,
        y: y0,
        largeur: x1 - x0,
        hauteur: y1 - y0,
    })
}

#[derive(Default)]
pub struct Egfx {
    canal: CanalPartage,
    file: FilePartagee,
    surfaces: std::collections::BTreeMap<u16, Surface>,
    /// Somme des octets de pixels des surfaces vivantes, tenue à jour à chaque
    /// `CreateSurface`/`DeleteSurface` pour faire respecter `OCTETS_SURFACES_MAX`
    /// sans reparcourir la table.
    octets_surfaces: usize,
    /// Octets de pixels déjà publiés vers la file pendant l'appel à `process`
    /// courant, remis à zéro au début de chacun. Fait respecter
    /// `OCTETS_PUBLIES_MAX` pour qu'un segment portant beaucoup de zones ou
    /// beaucoup de PDU ne puisse pas faire enfler la file sans limite.
    octets_publies: usize,
    /// Par surface, la boîte englobante de ce qui a été peint au-delà de
    /// `OCTETS_PUBLIES_MAX` dans le segment en cours.
    restes: std::collections::BTreeMap<u16, Zone>,
    cache: Cache,
    planaire: ironrdp::graphics::rdp6::BitmapStreamDecoder,
    clair: ironrdp::graphics::clearcodec::ClearCodecDecoder,
    /// Origine à l'écran de chaque surface (MapSurfaceToOutput).
    origines: std::collections::BTreeMap<u16, (u16, u16)>,
    decodeur: progressif::Decodeur,
    trames_decodees: u32,
    zgfx: ironrdp::graphics::zgfx::Decompressor,
    /// Compte des PDU reçus, par identifiant.
    pub vus: std::collections::BTreeMap<u16, usize>,
    /// Nombre d'appels au décodeur ClearCodec. Sert à prouver, en test, que la
    /// garde « image hors de la surface » (wire_to_surface_1) rejette AVANT de
    /// décoder : la file de trames seule ne distingue pas « refusé avant
    /// décodage » de « décodage échoué ».
    pub decodages_clair: usize,
    /// Pixels écrits dans les surfaces pendant l'appel à `process` courant
    /// (voir [`TRAVAIL_PAR_AIRE`]).
    travail: usize,
    /// `AVASH_RDP_JOURNAL_EGFX` posé : chaque commande est décrite sur stderr.
    /// C'est ainsi qu'on lit ce qu'un serveur a réellement demandé, en regard
    /// d'une bissection du magnétoscope (`--jusqu-a`).
    journal: bool,
    /// Libère la place de canal vivant à la destruction (voir [`Ecouteur`]).
    _place: Option<PlaceDeCanal>,
}

ironrdp::core::impl_as_any!(Egfx);

/// Le canal graphique vivant : sa génération, ou `None`.
type CanalVivant = std::sync::Arc<std::sync::Mutex<Option<u64>>>;

/// Tenue par le processeur d'un canal graphique ; la place se libère quand
/// la bibliothèque le détruit (fermeture du canal, ou remplacement sous le
/// même identifiant), et seulement si elle est encore la sienne.
struct PlaceDeCanal {
    vivant: CanalVivant,
    generation: u64,
}

impl Drop for PlaceDeCanal {
    fn drop(&mut self) {
        if let Ok(mut v) = self.vivant.lock() {
            if *v == Some(self.generation) {
                *v = None;
            }
        }
    }
}

impl Egfx {
    /// Crée le processeur et rend la case partagée qui portera l'identifiant.
    pub fn nouveau() -> (Self, CanalPartage, FilePartagee) {
        let canal = CanalPartage::default();
        let file = FilePartagee::default();
        (
            Self {
                canal: canal.clone(),
                file: file.clone(),
                journal: std::env::var_os("AVASH_RDP_JOURNAL_EGFX").is_some(),
                ..Default::default()
            },
            canal,
            file,
        )
    }

    /// Offre le canal graphique sur `dvc` et rend les deux cases partagées
    /// avec la boucle de session. Par un [`Ecouteur`], pas par
    /// `attach_dynamic_channel` : le canal doit pouvoir être recréé.
    pub fn brancher(dvc: &mut ironrdp::dvc::DrdynvcClient) -> (CanalPartage, FilePartagee) {
        let canal = CanalPartage::default();
        let file = FilePartagee::default();
        dvc.attach_listener(Ecouteur {
            canal: canal.clone(),
            file: file.clone(),
            ..Ecouteur::default()
        });
        (canal, file)
    }

    /// Décrit une commande sur stderr : nom, surfaces, rectangles, codec, ce
    /// qu'il faut pour comprendre une image fausse sans deviner.
    fn journaliser(p: &Pdu<'_>) {
        let c = p.charge;
        let u16le = |i: usize| {
            c.get(i..i + 2)
                .map_or(0, |o| u16::from_le_bytes([o[0], o[1]]))
        };
        let u32le = |i: usize| {
            c.get(i..i + 4)
                .map_or(0, |o| u32::from_le_bytes([o[0], o[1], o[2], o[3]]))
        };
        let rect = |i: usize| {
            format!(
                "[{},{} → {},{}]",
                u16le(i),
                u16le(i + 2),
                u16le(i + 4),
                u16le(i + 6)
            )
        };
        let detail = match p.id {
            CMD_WIRE_TO_SURFACE_1 => format!(
                "surface {} codec {:#06x} format {} rect {} {} octets",
                u16le(0),
                u16le(2),
                c.get(4).copied().unwrap_or(0),
                rect(5),
                u32le(13)
            ),
            CMD_WIRE_TO_SURFACE_2 => format!(
                "surface {} codec {:#06x} contexte {} format {} {} octets",
                u16le(0),
                u16le(2),
                u32le(4),
                c.get(8).copied().unwrap_or(0),
                u32le(9)
            ),
            CMD_DELETE_ENCODING_CONTEXT => format!("surface {} contexte {}", u16le(0), u32le(2)),
            CMD_SOLIDFILL => format!(
                "surface {} couleur {:#010x} {} rect, premier {}",
                u16le(0),
                u32le(2),
                u16le(6),
                rect(8)
            ),
            CMD_SURFACE_TO_SURFACE => format!(
                "de {} vers {} rect {} {} point(s), premier ({},{})",
                u16le(0),
                u16le(2),
                rect(4),
                u16le(12),
                u16le(14),
                u16le(16)
            ),
            CMD_SURFACE_TO_CACHE => format!(
                "surface {} clé {:#x} case {} rect {}",
                u16le(0),
                u64::from(u32le(2)) | (u64::from(u32le(6)) << 32),
                u16le(10),
                rect(12)
            ),
            CMD_CACHE_TO_SURFACE => format!(
                "case {} vers surface {} {} point(s), premier ({},{})",
                u16le(0),
                u16le(2),
                u16le(4),
                u16le(6),
                u16le(8)
            ),
            CMD_EVICT_CACHE_ENTRY => format!("case {}", u16le(0)),
            CMD_CREATE_SURFACE => format!(
                "surface {} {}×{} format {}",
                u16le(0),
                u16le(2),
                u16le(4),
                c.get(6).copied().unwrap_or(0)
            ),
            CMD_DELETE_SURFACE => format!("surface {}", u16le(0)),
            CMD_START_FRAME => format!("horodatage {} trame {}", u32le(0), u32le(4)),
            CMD_END_FRAME => format!("trame {}", u32le(0)),
            CMD_RESET_GRAPHICS => format!("{}×{} {} moniteur(s)", u32le(0), u32le(4), u32le(8)),
            CMD_MAP_SURFACE_TO_OUTPUT => {
                format!("surface {} origine ({},{})", u16le(0), u32le(4), u32le(8))
            }
            _ => format!("{} octets", c.len()),
        };
        eprintln!("egfx {} : {detail}", nom_pdu(p.id));
        if p.id == CMD_WIRE_TO_SURFACE_2 && c.len() > 13 {
            inspecter_progressif(&c[13..]);
        }
        // WireToSurface1 : surface (2), codec (2), format (1), rect (8),
        // longueur (4), puis les données.
        if p.id == CMD_WIRE_TO_SURFACE_1
            && c.len() > 17
            && u16::from_le_bytes([c[2], c[3]]) == CODEC_CLEARCODEC
        {
            inspecter_clearcodec(&c[17..]);
        }
    }

    /// Traite un PDU du serveur. Rend un accusé de trame le cas échéant.
    ///
    /// Public pour que `tests/` et une cible `fuzz/` puissent enchaîner
    /// `decouper` puis ce traitement sur un flux hostile.
    pub fn traiter(&mut self, p: &Pdu<'_>) -> Option<Vec<u8>> {
        if self.journal {
            Self::journaliser(p);
        }
        let c = p.charge;
        match p.id {
            CMD_CREATE_SURFACE if c.len() >= 7 => {
                let id = u16::from_le_bytes([c[0], c[1]]);
                let (l, h) = (
                    u16::from_le_bytes([c[2], c[3]]),
                    u16::from_le_bytes([c[4], c[5]]),
                );
                // Les côtés viennent du réseau : 65535 × 65535 × 4 octets font
                // dix-sept gigaoctets, et l'allocation tuerait le processus,
                // donc la session. Le même plafond que la résolution négociée
                // (`taille_sure`) borne aussi, en aval, l'état des tuiles
                // progressives et le décodage des images ClearCodec.
                if l == 0 || h == 0 || l > TAILLE_MAX || h > TAILLE_MAX {
                    eprintln!("egfx : surface {id} refusée ({l}×{h})");
                    return None;
                }
                // Borner les côtés ne borne ni le nombre de surfaces ni la
                // mémoire totale (65536 identifiants : OOM ou dépassement de
                // `vm.max_map_count`). On refuse au-delà du plafond de nombre ET
                // du budget d'octets.
                let deja = self
                    .surfaces
                    .get(&id)
                    .map_or(0, |s| octets_surface(s.largeur, s.hauteur));
                let apres = self.octets_surfaces - deja + octets_surface(l, h);
                if !self.surfaces.contains_key(&id) && self.surfaces.len() >= SURFACES_MAX {
                    eprintln!("egfx : surface {id} refusée ({SURFACES_MAX} surfaces vivantes)");
                    return None;
                }
                if apres > OCTETS_SURFACES_MAX {
                    eprintln!("egfx : surface {id} refusée (budget mémoire dépassé)");
                    return None;
                }
                self.octets_surfaces = apres;
                self.restes.remove(&id);
                self.surfaces.insert(id, Surface::nouvelle(l, h));
            }
            CMD_DELETE_SURFACE if c.len() >= 2 => {
                let id = u16::from_le_bytes([c[0], c[1]]);
                if let Some(s) = self.surfaces.remove(&id) {
                    self.octets_surfaces -= octets_surface(s.largeur, s.hauteur);
                }
                self.origines.remove(&id);
                self.restes.remove(&id);
            }
            CMD_MAP_SURFACE_TO_OUTPUT if c.len() >= 12 => {
                let id = u16::from_le_bytes([c[0], c[1]]);
                let x = u32::from_le_bytes([c[4], c[5], c[6], c[7]]);
                let y = u32::from_le_bytes([c[8], c[9], c[10], c[11]]);
                // Au-delà de 65535, l'origine ne désigne aucun écran réel : on
                // préfère ignorer la correspondance que peindre n'importe où.
                if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) {
                    self.origines.insert(id, (x, y));
                }
            }
            CMD_RESET_GRAPHICS if c.len() >= 8 => {
                // Le serveur redessine la scène à une nouvelle taille : c'est sa
                // réponse à un redimensionnement demandé par Display Control.
                // Sans la suivre, l'image reste à l'ancienne taille et le bureau
                // s'affiche tronqué dans un cadre qui ne lui correspond plus.
                let l = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                let h = u32::from_le_bytes([c[4], c[5], c[6], c[7]]);
                // Même plafond et même journal que CreateSurface ci-dessus : un
                // ResetGraphics 65535×65535 ferait allouer 17 Gio à `etirer`.
                match (u16::try_from(l), u16::try_from(h)) {
                    (Ok(l), Ok(h)) if l > 0 && h > 0 && l <= TAILLE_MAX && h <= TAILLE_MAX => {
                        self.file.verrou().taille = Some((l, h));
                    }
                    _ => eprintln!("egfx : ResetGraphics refusé ({l}×{h})"),
                }
                // La scène repart de zéro : plus aucun palier en cours n'a de
                // suite, quelle que soit la surface.
                for s in self.surfaces.values_mut() {
                    s.tuiles.oublier();
                }
            }
            CMD_WIRE_TO_SURFACE_1 if c.len() > 17 => self.wire_to_surface_1(c),
            CMD_WIRE_TO_SURFACE_2 if c.len() > 13 => self.decoder_surface(c),
            CMD_SOLIDFILL if c.len() >= 8 => self.solid_fill(c),
            CMD_SURFACE_TO_SURFACE if c.len() >= 14 => self.surface_vers_surface(c),
            CMD_SURFACE_TO_CACHE if c.len() >= 20 => self.surface_vers_cache(c),
            CMD_CACHE_TO_SURFACE if c.len() >= 6 => self.cache_vers_surface(c),
            // Le serveur referme un contexte de codec (surfaceId, puis
            // codecContextId). Ce n'est PAS l'état des tuiles progressives :
            // Windows enchaîne aussitôt un nouveau contexte dont les premières
            // tuiles sont « en différence », relatives aux coefficients gardés
            // pour la surface. FreeRDP l'ignore de même ; l'état vit avec la
            // surface et meurt avec elle.
            CMD_DELETE_ENCODING_CONTEXT => {}
            CMD_EVICT_CACHE_ENTRY if c.len() >= 2 => {
                self.cache.oublier(u16::from_le_bytes([c[0], c[1]]));
            }
            // Une fenêtre distante n'a pas de sens ici : avash affiche la
            // sortie, pas les fenêtres individuelles du bureau. On ignore
            // sciemment, plutôt que de peindre à une origine inventée.
            CMD_MAP_SURFACE_TO_WINDOW
            | CMD_MAP_SURFACE_TO_SCALED_WINDOW
            | CMD_MAP_SURFACE_TO_SCALED_OUTPUT => {}
            CMD_END_FRAME if c.len() >= 4 => {
                let trame = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                self.trames_decodees = self.trames_decodees.wrapping_add(1);
                return Some(frame_acknowledge(trame, self.trames_decodees));
            }
            _ => {}
        }
        None
    }

    /// Publie une zone modifiée d'une surface vers la boucle d'affichage.
    ///
    /// `solid_fill`, `surface_vers_surface` et `cache_vers_surface` acceptent
    /// jusqu'à 65535 rectangles ou points de destination (compteur `u16`) : une
    /// copie par zone demanderait ~530 Gio. Deux gardes, sans effet visible
    /// puisque `peindre_egfx!` refusionne la zone sale en `RECTS_MAX` rectangles :
    /// au-delà de `RECTS_MAX` zones on ne publie que leur boîte englobante (la
    /// surface en porte déjà l'état final), et un budget d'octets par appel à
    /// `process` borne le cumul ; ce qui le dépasse attend `publier_restes`.
    fn publier(&mut self, id: u16, zones: &[Zone]) {
        let Some(surface) = self.surfaces.get(&id) else {
            return;
        };
        let (ox, oy) = self.origines.get(&id).copied().unwrap_or((0, 0));
        let englobante = (zones.len() > RECTS_MAX)
            .then(|| boite_englobante(zones))
            .flatten();
        let a_publier: &[Zone] = match &englobante {
            Some(z) => std::slice::from_ref(z),
            None => zones,
        };
        let mut sortie = self.file.verrou();
        for &z in a_publier {
            if self.octets_publies >= OCTETS_PUBLIES_MAX {
                let reste = self.restes.get(&id).copied().unwrap_or(z);
                if let Some(z) = boite_englobante(&[reste, z]) {
                    self.restes.insert(id, z);
                }
                continue;
            }
            let Some((z, pixels)) = surface.extraire(z) else {
                continue;
            };
            self.octets_publies = self.octets_publies.saturating_add(pixels.len());
            sortie.trames.push(Trame {
                x: ox.saturating_add(z.x),
                y: oy.saturating_add(z.y),
                largeur: z.largeur,
                hauteur: z.hauteur,
                pixels,
            });
        }
    }

    /// Fin de segment : l'état final de ce que le budget a retenu, une trame par
    /// surface. Hors budget, mais borné par les pixels des surfaces vivantes.
    fn publier_restes(&mut self) {
        for (id, z) in std::mem::take(&mut self.restes) {
            self.octets_publies = 0;
            self.publier(id, &[z]);
        }
    }

    /// Image posée directement sur une surface (MS-RDPEGFX 2.2.2.1).
    ///
    /// C'est par là que Windows envoie l'essentiel : `codecId` vaut 0x0008, le
    /// codec planaire de RDP 6, qu'IronRDP sait décoder. Le non compressé est
    /// accepté aussi : un serveur y recourt pour de très petites zones.
    fn wire_to_surface_1(&mut self, c: &[u8]) {
        let id = u16::from_le_bytes([c[0], c[1]]);
        let codec = u16::from_le_bytes([c[2], c[3]]);
        let Some(zone) = Zone::depuis_bords(&c[5..13]) else {
            return;
        };
        let n = u32::from_le_bytes([c[13], c[14], c[15], c[16]]) as usize;
        let Some(donnees) = c.get(17..17 + n) else {
            return;
        };
        let Some(surface) = self.surfaces.get_mut(&id) else {
            return;
        };
        let (l, h) = (usize::from(zone.largeur), usize::from(zone.hauteur));
        // Le rectangle doit tenir dans la surface (MS-RDPEGFX 2.2.2.1 ; FreeRDP
        // refuse de même). Décoder d'abord et rogner ensuite laisserait un
        // serveur faire allouer une image de 8192 × 8192 sur une surface de
        // 64 × 64 : le décodage, ClearCodec en tête avec ses quatre plans
        // NSCodec, se dimensionne sur ce que le serveur annonce.
        if usize::from(zone.x) + l > usize::from(surface.largeur)
            || usize::from(zone.y) + h > usize::from(surface.hauteur)
        {
            eprintln!(
                "egfx : image hors de la surface {id} ({l}×{h} en ({},{}) sur {}×{})",
                zone.x, zone.y, surface.largeur, surface.hauteur
            );
            return;
        }
        let rgba = match codec {
            CODEC_CLEARCODEC => {
                self.decodages_clair += 1;
                let clair = &mut self.clair;
                let issue = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    clair.decode(donnees, zone.largeur, zone.hauteur)
                }));
                match issue {
                    Ok(Ok(v)) if v.len() >= l * h * 4 => bgra_vers_rgba_sur_place(v, l * h * 4),
                    Ok(Err(e)) => {
                        eprintln!("egfx : ClearCodec refusé : {e}");
                        return;
                    }
                    _ => {
                        eprintln!("egfx : ClearCodec illisible ({n} o)");
                        return;
                    }
                }
            }
            CODEC_PLANAIRE => {
                let mut rgb = Vec::new();
                // Le décodeur planaire indexe ses plans à partir de longueurs
                // portées par le flux : on l'isole, comme les autres.
                let planaire = &mut self.planaire;
                let issue = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    planaire.decode_bitmap_stream_to_rgb24(donnees, &mut rgb, l, h)
                }));
                match &issue {
                    Ok(Err(e)) => eprintln!("egfx : planaire refusé : {e}"),
                    Err(_) => eprintln!("egfx : planaire a paniqué"),
                    Ok(Ok(())) if rgb.len() < l * h * 3 => {
                        eprintln!("egfx : planaire court : {} octets pour {l}x{h}", rgb.len())
                    }
                    Ok(Ok(())) => {}
                }
                if !matches!(issue, Ok(Ok(()))) || rgb.len() < l * h * 3 {
                    return;
                }
                let mut v = Vec::with_capacity(l * h * 4);
                for p in rgb.as_chunks::<3>().0.iter().take(l * h) {
                    v.extend_from_slice(&[p[0], p[1], p[2], 0xFF]);
                }
                v
            }
            // Non compressé : les octets arrivent dans l'ordre du protocole,
            // B, G, R puis un octet de remplissage. Les recopier tels quels
            // donnerait une image aux rouges et bleus inversés.
            CODEC_NON_COMPRESSE if donnees.len() >= l * h * 4 => {
                bgra_vers_rgba(&donnees[..l * h * 4])
            }
            _ => {
                eprintln!("egfx : codec {codec:#06x} non pris en charge, image ignorée");
                return;
            }
        };
        let zone = surface.ecrire(zone, &rgba, l * 4);
        if let Some(z) = zone {
            self.travail = self.travail.saturating_add(aire(z));
            self.publier(id, &[z]);
        }
    }

    /// Le budget de calcul du segment en cours (voir [`TRAVAIL_PAR_AIRE`]).
    fn budget_de_travail(&self) -> usize {
        let aire: usize = self
            .surfaces
            .values()
            .map(|s| usize::from(s.largeur) * usize::from(s.hauteur))
            .sum();
        aire.saturating_mul(TRAVAIL_PAR_AIRE)
            .saturating_add(TRAVAIL_SOCLE)
    }

    /// Le budget de calcul du segment est-il épuisé ?
    fn travail_epuise(&self) -> bool {
        self.travail > self.budget_de_travail()
    }

    /// Rectangles d'une seule couleur (MS-RDPEGFX 2.2.2.4).
    fn solid_fill(&mut self, c: &[u8]) {
        let id = u16::from_le_bytes([c[0], c[1]]);
        // RDPGFX_COLOR32 se lit B, G, R, puis un octet ignoré ; nos surfaces
        // sont en RGBA, et opaques.
        let couleur = [c[4], c[3], c[2], 0xFF];
        let n = usize::from(u16::from_le_bytes([c[6], c[7]]));
        let budget = self.budget_de_travail();
        let Some(surface) = self.surfaces.get_mut(&id) else {
            return;
        };
        let mut zones = Vec::new();
        for i in 0..n {
            if self.travail > budget {
                break;
            }
            let d = 8 + i * 8;
            let Some(bords) = c.get(d..d + 8) else { break };
            if let Some(z) = Zone::depuis_bords(bords).and_then(|z| surface.remplir(z, couleur)) {
                self.travail = self.travail.saturating_add(aire(z));
                zones.push(z);
            }
        }
        self.publier(id, &zones);
    }

    /// Un morceau de surface, sa copie comptée au budget : un PDU de 28 octets en
    /// demande autant qu'il veut, sans rien écrire. `None` une fois le budget
    /// épuisé.
    fn extraire_compte(&mut self, id: u16, zone: Zone) -> Option<(Zone, Vec<u8>)> {
        if self.travail_epuise() {
            return None;
        }
        let morceau = self.surfaces.get(&id)?.extraire(zone)?;
        self.travail = self.travail.saturating_add(aire(morceau.0));
        Some(morceau)
    }

    /// Recopie d'une surface vers une autre (MS-RDPEGFX 2.2.2.5).
    fn surface_vers_surface(&mut self, c: &[u8]) {
        let src = u16::from_le_bytes([c[0], c[1]]);
        let dst = u16::from_le_bytes([c[2], c[3]]);
        let Some(zone) = Zone::depuis_bords(&c[4..12]) else {
            return;
        };
        let Some((zone, pixels)) = self.extraire_compte(src, zone) else {
            return;
        };
        let n = usize::from(u16::from_le_bytes([c[12], c[13]]));
        let budget = self.budget_de_travail();
        let Some(surface) = self.surfaces.get_mut(&dst) else {
            return;
        };
        let mut zones = Vec::new();
        for i in 0..n {
            if self.travail > budget {
                break;
            }
            let d = 14 + i * 4;
            let Some(p) = c.get(d..d + 4) else { break };
            let cible = Zone {
                x: u16::from_le_bytes([p[0], p[1]]),
                y: u16::from_le_bytes([p[2], p[3]]),
                largeur: zone.largeur,
                hauteur: zone.hauteur,
            };
            if let Some(z) = surface.ecrire(cible, &pixels, usize::from(zone.largeur) * 4) {
                self.travail = self.travail.saturating_add(aire(z));
                zones.push(z);
            }
        }
        self.publier(dst, &zones);
    }

    /// Dépôt d'un morceau de surface dans le cache (MS-RDPEGFX 2.2.2.6).
    fn surface_vers_cache(&mut self, c: &[u8]) {
        let id = u16::from_le_bytes([c[0], c[1]]);
        let emplacement = u16::from_le_bytes([c[10], c[11]]);
        let Some(zone) = Zone::depuis_bords(&c[12..20]) else {
            return;
        };
        if let Some((z, pixels)) = self.extraire_compte(id, zone) {
            self.cache
                .deposer(emplacement, z.largeur, z.hauteur, pixels);
        }
    }

    /// Reprise d'un morceau depuis le cache (MS-RDPEGFX 2.2.2.7).
    fn cache_vers_surface(&mut self, c: &[u8]) {
        let emplacement = u16::from_le_bytes([c[0], c[1]]);
        let id = u16::from_le_bytes([c[2], c[3]]);
        let n = usize::from(u16::from_le_bytes([c[4], c[5]]));
        if self.travail_epuise() {
            return;
        }
        let Some((largeur, hauteur, pixels)) = self.cache.lire(emplacement).cloned() else {
            return;
        };
        // La copie de l'emplacement compte, même sans destination.
        self.travail = self
            .travail
            .saturating_add(usize::from(largeur) * usize::from(hauteur));
        let budget = self.budget_de_travail();
        let Some(surface) = self.surfaces.get_mut(&id) else {
            return;
        };
        let mut zones = Vec::new();
        for i in 0..n {
            if self.travail > budget {
                break;
            }
            let d = 6 + i * 4;
            let Some(p) = c.get(d..d + 4) else { break };
            let cible = Zone {
                x: u16::from_le_bytes([p[0], p[1]]),
                y: u16::from_le_bytes([p[2], p[3]]),
                largeur,
                hauteur,
            };
            if let Some(z) = surface.ecrire(cible, &pixels, usize::from(largeur) * 4) {
                self.travail = self.travail.saturating_add(aire(z));
                zones.push(z);
            }
        }
        self.publier(id, &zones);
    }

    fn decoder_surface(&mut self, c: &[u8]) {
        let id = u16::from_le_bytes([c[0], c[1]]);
        let codec = u16::from_le_bytes([c[2], c[3]]);
        if codec != CODEC_CAPROGRESSIVE {
            eprintln!("egfx : codec {codec} non pris en charge, image ignorée");
            return;
        }
        let budget = self.budget_de_travail();
        let Some(surface) = self.surfaces.get_mut(&id) else {
            eprintln!("egfx : image pour une surface inconnue ({id})");
            return;
        };
        // Compté tuile par tuile, dans la boucle : une tuile répétée coûte son
        // décodage à chaque fois, et ne donne qu'une zone.
        let issue = self
            .decodeur
            .decoder(&c[13..], surface, &mut self.travail, budget);
        let zones = match issue {
            Ok(z) => z,
            Err(e) => {
                eprintln!("egfx : image illisible ({e:#})");
                return;
            }
        };
        // Le même chemin que toutes les autres commandes, budget et boîte
        // englobante compris : une région porte jusqu'à 65 535 tuiles, et
        // répéter la tuile (0, 0) empilerait un gigaoctet pour un seul PDU. La
        // surface porte déjà l'état final, que `publier` relit par `extraire`.
        self.publier(id, &zones);
    }
}

/// Emballe un PDU du canal graphique en messages prêts pour la couche statique.
pub fn lot_dvc(
    id: u32,
    pdu: Vec<u8>,
) -> ironrdp::core::EncodeResult<ironrdp::svc::SvcProcessorMessages<ironrdp::dvc::DrdynvcClient>> {
    Ok(ironrdp::svc::SvcProcessorMessages::new(
        ironrdp::dvc::encode_dvc_messages(
            id,
            vec![Box::new(Brut(pdu)) as ironrdp::dvc::DvcMessage],
            ironrdp::svc::ChannelFlags::empty(),
        )?,
    ))
}

/// Le PDU d'annonce à émettre, une fois le canal ouvert, et une seule par
/// ouverture.
pub fn annonce_a_emettre(canal: &CanalPartage) -> Option<(u32, Vec<u8>)> {
    let id = canal.verrou().take()?;
    Some((id, caps_advertise()))
}

/// Ouvre le canal graphique autant de fois que le serveur le crée.
///
/// Un canal enregistré par `with_dynamic_channel` ne s'ouvre qu'une fois : le
/// processeur est cédé à la première création, puis détruit à la fermeture.
/// Or xrdp 0.10 ferme le canal graphique quand il redimensionne une session
/// neuve (Display Control), puis le recrée après la réactivation : refusé
/// (`NO_LISTENER`), il ne dessine plus rien et l'image reste figée sur
/// l'ancienne taille. Chaque création reçoit donc un processeur neuf (zgfx,
/// surfaces et cache repartent de zéro, comme le serveur), branché sur les
/// mêmes cases que la boucle de session.
///
/// Un seul canal graphique vit à la fois. Chaque processeur porte ses caches
/// et ses budgets (512 Mio de surfaces, 16 Mio de cache) : sans cette borne,
/// des milliers de `CREATE_REQ` sous des identifiants distincts, une
/// soixantaine d'octets chacune, multiplieraient ces plafonds jusqu'à l'OOM.
/// Une création sous un autre identifiant pendant qu'un canal vit est refusée
/// (la bibliothèque répond alors au serveur qu'aucun écouteur ne la prend) ;
/// une recréation après fermeture, ou sous le même identifiant (la
/// bibliothèque remplace alors l'ancien processeur), est accordée.
#[derive(Default)]
pub struct Ecouteur {
    canal: CanalPartage,
    file: FilePartagee,
    vivant: CanalVivant,
    /// Identifiant (côté serveur) et génération du dernier canal accordé.
    dernier: Option<(u32, u64)>,
    generations: u64,
}

impl ironrdp::dvc::DvcChannelListener for Ecouteur {
    fn channel_name(&self) -> &str {
        CHANNEL_NAME
    }

    fn create(&mut self, channel_id: u32) -> Option<Box<dyn DvcProcessor>> {
        let mut vivant = self.vivant.lock().ok()?;
        if let Some(g) = *vivant {
            // Seul le remplacement du canal vivant, sous son identifiant, passe.
            if self.dernier != Some((channel_id, g)) {
                eprintln!("egfx : second canal graphique refusé (id {channel_id})");
                return None;
            }
        }
        self.generations += 1;
        let generation = self.generations;
        *vivant = Some(generation);
        self.dernier = Some((channel_id, generation));
        Some(Box::new(Egfx {
            canal: self.canal.clone(),
            file: self.file.clone(),
            journal: std::env::var_os("AVASH_RDP_JOURNAL_EGFX").is_some(),
            _place: Some(PlaceDeCanal {
                vivant: self.vivant.clone(),
                generation,
            }),
            ..Default::default()
        }))
    }
}

impl DvcProcessor for Egfx {
    fn channel_name(&self) -> &str {
        CHANNEL_NAME
    }

    /// Ouverture du canal, et délibérément aucun message en retour.
    ///
    /// Ce que `start` renvoie part dans le *même* envoi que la réponse de
    /// création du canal. Or GNOME Remote Desktop, via FreeRDP, ne lit ce canal
    /// qu'une fois celui-ci déclaré prêt : une annonce glissée dans cette
    /// écriture reste en file, et le serveur ferme la session sur un
    /// `BadCapabilities` trompeur. Comme FreeRDP, l'annonce part dans une
    /// écriture séparée (`annonce_a_emettre`, appelé depuis la boucle de session).
    fn start(&mut self, channel_id: u32) -> PduResult<Vec<DvcMessage>> {
        eprintln!("egfx : canal ouvert (id {channel_id})");
        *self.canal.verrou() = Some(channel_id);
        Ok(Vec::new())
    }

    fn process(&mut self, _channel_id: u32, charge: &[u8]) -> PduResult<Vec<DvcMessage>> {
        // Budget de publication remis à zéro à chaque segment : un segment
        // portant beaucoup de PDU ne peut pas
        // faire enfler la file au-delà d'`OCTETS_PUBLIES_MAX`, quel que soit
        // le nombre de PDU que `decouper` en tire.
        self.octets_publies = 0;
        self.travail = 0;
        // Même précaution que dans le décodeur d'images : la décompression ZGFX
        // lit des longueurs et des index de fenêtre fournis par le serveur, et
        // le fuzzing par mutation y a trouvé une panique. Un serveur, même
        // simplement défaillant, ne doit pas pouvoir arrêter le processus et
        // toutes ses sessions.
        let mut clair = Vec::new();
        let zgfx = &mut self.zgfx;
        let lu = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            zgfx.decompress(charge, &mut clair)
        }));
        if !matches!(lu, Ok(Ok(_))) {
            eprintln!("egfx : segment illisible ({} o)", charge.len());
            return Ok(Vec::new());
        }
        let mut reponses: Vec<DvcMessage> = Vec::new();
        for p in decouper(&clair) {
            *self.vus.entry(p.id).or_insert(0) += 1;
            if *TRACE {
                let tete: String = p
                    .charge
                    .iter()
                    .take(20)
                    .map(|o| format!("{o:02x}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                eprintln!(
                    "egfx : {} [{:#06x}] ({} o) {tete}",
                    nom_pdu(p.id),
                    p.id,
                    p.charge.len()
                );
                if p.id == CMD_WIRE_TO_SURFACE_2 && p.charge.len() > 13 {
                    inspecter_progressif(&p.charge[13..]);
                }
            }
            if let Some(accuse) = self.traiter(&p) {
                reponses.push(Box::new(Brut(accuse)));
            }
            if self.travail_epuise() {
                eprintln!(
                    "egfx : segment abandonné, {} pixels écrits pour un budget de {}",
                    self.travail,
                    self.budget_de_travail()
                );
                return Err(ironrdp::pdu::pdu_other_err!(
                    "canal graphique",
                    "le serveur demande un travail de dessin démesuré"
                ));
            }
        }
        self.publier_restes();
        Ok(reponses)
    }
}

/// Message déjà encodé, à émettre tel quel.
#[derive(Debug)]
struct Brut(Vec<u8>);

impl ironrdp_core::Encode for Brut {
    fn encode(&self, dst: &mut ironrdp_core::WriteCursor<'_>) -> ironrdp_core::EncodeResult<()> {
        ironrdp_core::ensure_size!(in: dst, size: self.0.len());
        dst.write_slice(&self.0);
        Ok(())
    }
    fn name(&self) -> &'static str {
        "egfx"
    }
    fn size(&self) -> usize {
        self.0.len()
    }
}

impl ironrdp::dvc::DvcEncode for Brut {}

impl std::fmt::Debug for Egfx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Egfx").field("vus", &self.vus).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::{annonce_a_emettre, caps_advertise, decouper, CAPVERSION_8, CMD_CAPS_ADVERTISE};
    use crate::verrou::Verrou;

    #[test]
    fn plusieurs_pdu_dans_un_segment_sont_tous_rendus() {
        // S'arrêter au premier ferait perdre des images sans le moindre signe.
        let mut o = Vec::new();
        for (id, n) in [(0x000Bu16, 12usize), (0x0001, 20), (0x000C, 12)] {
            o.extend_from_slice(&id.to_le_bytes());
            o.extend_from_slice(&0u16.to_le_bytes());
            o.extend_from_slice(&u32::try_from(n).unwrap().to_le_bytes());
            o.extend(std::iter::repeat_n(0u8, n - 8));
        }
        let v = decouper(&o);
        assert_eq!(v.len(), 3);
        assert_eq!(v[1].charge.len(), 12);
    }

    #[test]
    fn une_longueur_mensongere_arrete_le_decoupage() {
        let mut o = 0x0001u16.to_le_bytes().to_vec();
        o.extend_from_slice(&0u16.to_le_bytes());
        o.extend_from_slice(&u32::MAX.to_le_bytes());
        o.extend_from_slice(&[0; 4]);
        assert!(decouper(&o).is_empty());
    }

    #[test]
    fn une_longueur_nulle_ne_fait_pas_boucler() {
        let mut o = 0x0001u16.to_le_bytes().to_vec();
        o.extend_from_slice(&0u16.to_le_bytes());
        o.extend_from_slice(&0u32.to_le_bytes());
        assert!(decouper(&o).is_empty());
    }

    #[test]
    fn l_annonce_de_capacites_est_bien_formee() {
        let m = caps_advertise();
        assert_eq!(u16::from_le_bytes([m[0], m[1]]), CMD_CAPS_ADVERTISE);
        let longueur = u32::from_le_bytes([m[4], m[5], m[6], m[7]]) as usize;
        assert_eq!(
            longueur,
            m.len(),
            "la longueur annoncée doit couvrir le PDU entier"
        );
        let jeux = usize::from(u16::from_le_bytes([m[8], m[9]]));
        assert_eq!(longueur, 10 + jeux * 12, "un jeu fait douze octets");
        // Aucune version 10 ou plus ne doit être annoncée sans avoir désactivé
        // H.264 : un serveur qui la retiendrait enverrait de la vidéo que nous
        // ne savons pas décoder, et l'écran resterait vide.
        for i in 0..jeux {
            let d = 10 + i * 12;
            let version = u32::from_le_bytes([m[d], m[d + 1], m[d + 2], m[d + 3]]);
            let drapeaux = u32::from_le_bytes([m[d + 8], m[d + 9], m[d + 10], m[d + 11]]);
            if version >= 0x000A_0002 && version != 0x000A_0100 {
                assert!(
                    drapeaux & 0x0000_0020 != 0,
                    "la version {version:#010x} annoncée sans AVC_DISABLED"
                );
            }
        }
        assert!(
            (0..jeux).any(|i| {
                let d = 10 + i * 12;
                u32::from_le_bytes([m[d], m[d + 1], m[d + 2], m[d + 3]]) == CAPVERSION_8
            }),
            "la version 8 reste annoncée : c'est celle des serveurs les plus anciens"
        );
    }

    #[test]
    fn l_annonce_n_est_emise_qu_une_fois() {
        // Réannoncer ses capacités en cours de session est une violation du
        // protocole que GNOME Remote Desktop sanctionne par une fermeture.
        let canal = super::CanalPartage::default();
        assert!(
            annonce_a_emettre(&canal).is_none(),
            "aucun canal, rien à dire"
        );
        *canal.verrou() = Some(7);
        assert_eq!(annonce_a_emettre(&canal).map(|(id, _)| id), Some(7));
        assert!(annonce_a_emettre(&canal).is_none(), "la case est vidée");
    }

    /// xrdp 0.10.6 (Fedora 45), sur une session neuve redimensionnée : il ferme
    /// le canal graphique, réactive, puis le recrée sous le même identifiant.
    /// Refusée (`NO_LISTENER`, 0xC0000001), la recréation laissait l'image
    /// figée sur l'ancienne taille.
    #[test]
    fn le_canal_graphique_se_rouvre_apres_une_fermeture() {
        use ironrdp::svc::SvcProcessor as _;
        let mut dvc = ironrdp::dvc::DrdynvcClient::new();
        let (canal, file) = super::Egfx::brancher(&mut dvc);
        let mut creation = vec![0x10, 1]; // Create Request, canal 1
        creation.extend_from_slice(super::CHANNEL_NAME.as_bytes());
        creation.push(0);
        // Le dernier PDU rendu est la réponse : en-tête, canal, statut (i32).
        let statut = |dvc: &mut ironrdp::dvc::DrdynvcClient| {
            let r = dvc.process(&creation).expect("création traitée");
            let o = r
                .last()
                .expect("réponse")
                .encode_unframed_pdu()
                .expect("encodage");
            assert_eq!(&o[..2], &[0x10, 1], "réponse de création du canal 1");
            u32::from_le_bytes([o[2], o[3], o[4], o[5]])
        };
        dvc.process(&[0x50, 0, 1, 0]).expect("capacités");
        assert_eq!(statut(&mut dvc), 0, "première ouverture acceptée");
        assert_eq!(annonce_a_emettre(&canal).map(|(id, _)| id), Some(1));
        dvc.process(&[0x40, 1]).expect("fermeture");
        assert_eq!(statut(&mut dvc), 0, "réouverture acceptée");
        assert_eq!(
            annonce_a_emettre(&canal).map(|(id, _)| id),
            Some(1),
            "le canal rouvert s'annonce de nouveau"
        );
        // Le processeur neuf dessine dans la file de la session : un
        // ResetGraphics (segment ZGFX unique, non compressé) y arrive.
        let mut reset = vec![0x30, 1, 0xE0, 0x04];
        reset.extend_from_slice(&[0x0E, 0, 0, 0, 20, 0, 0, 0]);
        reset.extend_from_slice(&[0x32, 0x05, 0, 0, 0x9E, 0x03, 0, 0, 0, 0, 0, 0]);
        dvc.process(&reset).expect("données du canal rouvert");
        assert_eq!(file.verrou().taille, Some((1330, 926)));
    }

    #[test]
    fn les_identifiants_suivent_la_specification() {
        // Ancrés sur MS-RDPEGFX 2.2.2 et vérifiés contre une capture de FreeRDP :
        // l'annonce porte 0x0012. 0x0011 (CacheImportReply) donnerait un PDU
        // bien formé que le serveur ignorerait, puis un « BadCapabilities ».
        assert_eq!(super::CMD_CAPS_ADVERTISE, 0x0012);
        assert_eq!(super::CMD_CAPS_CONFIRM, 0x0013);
        assert_eq!(super::nom_pdu(0x0012), "CapsAdvertise");
        assert_eq!(super::nom_pdu(0x000B), "StartFrame");
        assert_eq!(super::nom_pdu(0x000E), "ResetGraphics");
        assert_eq!(caps_advertise()[0], 0x12, "premier octet du PDU émis");
    }

    #[test]
    fn le_canal_graphique_ne_s_accorde_qu_apres_l_avoir_appris() {
        use super::{memoriser, Politique};
        let dossier = std::env::temp_dir().join(format!("avash-egfx-{}", std::process::id()));
        let memoire = dossier.join("rdp_canal_graphique");
        let _ = std::fs::remove_dir_all(&dossier);

        // Par défaut on refuse : accepter le canal suffit à faire taire un
        // serveur Windows, qui dessinerait pourtant très bien sans lui.
        assert_eq!(
            Politique::pour("hote:3389", Some(&memoire)),
            Politique::Observer
        );
        assert_eq!(Politique::pour("hote:3389", None), Politique::Observer);

        memoriser("hote:3389", &memoire);
        assert_eq!(
            Politique::pour("hote:3389", Some(&memoire)),
            Politique::Accepter
        );

        // Un autre serveur n'hérite de rien, pas même d'un préfixe commun.
        assert_eq!(
            Politique::pour("hote:33890", Some(&memoire)),
            Politique::Observer
        );
        assert_eq!(
            Politique::pour("autre:3389", Some(&memoire)),
            Politique::Observer
        );

        // Retenir deux fois n'écrit qu'une ligne : le fichier ne gonfle pas à
        // chaque connexion.
        memoriser("hote:3389", &memoire);
        memoriser("autre:3389", &memoire);
        let lignes = std::fs::read_to_string(&memoire).unwrap();
        assert_eq!(lignes.lines().filter(|l| *l == "hote:3389").count(), 1);
        assert_eq!(
            Politique::pour("autre:3389", Some(&memoire)),
            Politique::Accepter
        );

        let _ = std::fs::remove_dir_all(&dossier);
    }

    /// Un `rdp_canal_graphique` édité à la main sans saut de ligne final ne
    /// doit pas faire coller la nouvelle clé à la dernière ligne, ce qui
    /// perdrait l'ancienne comme la nouvelle (« autre:3389hote:3389 » ne
    /// correspond plus à aucune ligne pour `Politique::pour`).
    #[test]
    fn un_fichier_sans_saut_de_ligne_final_n_avale_pas_la_derniere_entree() {
        use super::{memoriser, Politique};
        let dossier =
            std::env::temp_dir().join(format!("avash-egfx-sansnl-{}", std::process::id()));
        let memoire = dossier.join("rdp_canal_graphique");
        let _ = std::fs::remove_dir_all(&dossier);
        std::fs::create_dir_all(&dossier).unwrap();
        // Une entrée héritée SANS saut de ligne final, comme la laisserait un
        // éditeur qui n'en pose pas après avoir retiré une ligne.
        std::fs::write(&memoire, b"autre:3389").unwrap();

        memoriser("hote:3389", &memoire);

        // La nouvelle entrée est apprise...
        assert_eq!(
            Politique::pour("hote:3389", Some(&memoire)),
            Politique::Accepter,
            "la nouvelle clé collée à la dernière ligne n'est jamais apprise ; fichier :\n{}",
            std::fs::read_to_string(&memoire).unwrap()
        );
        // ...et l'entrée héritée survit.
        assert_eq!(
            Politique::pour("autre:3389", Some(&memoire)),
            Politique::Accepter,
            "l'entrée héritée est perdue ; fichier :\n{}",
            std::fs::read_to_string(&memoire).unwrap()
        );

        let _ = std::fs::remove_dir_all(&dossier);
    }

    /// Plusieurs sidecars retenant au même instant que des serveurs DISTINCTS
    /// n'ont que le canal graphique (deux onglets RDP ouverts à la suite,
    /// restauration d'un groupe) ne doivent en perdre aucun : une relecture
    /// suivie d'un `rename` effacerait la ligne de l'autre, l'ajout en O_APPEND
    /// les garde toutes.
    #[test]
    fn des_memorisations_simultanees_survivent_toutes() {
        use super::{memoriser, Politique};
        let dossier = std::env::temp_dir().join(format!("avash-egfx-conc-{}", std::process::id()));
        let memoire = dossier.join("rdp_canal_graphique");
        let _ = std::fs::remove_dir_all(&dossier);
        std::fs::create_dir_all(&dossier).unwrap();

        const N: usize = 16;
        // Barrière : tous les fils écrivent ensemble pour recouvrir au maximum
        // les lectures-écritures. Avec un `rename`, plusieurs lignes manqueraient.
        let depart = std::sync::Arc::new(std::sync::Barrier::new(N));
        let fils: Vec<_> = (0..N)
            .map(|i| {
                let depart = std::sync::Arc::clone(&depart);
                let memoire = memoire.clone();
                std::thread::spawn(move || {
                    depart.wait();
                    memoriser(&format!("hote{i}:3389"), &memoire);
                })
            })
            .collect();
        for f in fils {
            f.join().expect("fil terminé");
        }

        let contenu = std::fs::read_to_string(&memoire).expect("lecture");
        for i in 0..N {
            assert_eq!(
                Politique::pour(&format!("hote{i}:3389"), Some(&memoire)),
                Politique::Accepter,
                "serveur hote{i} perdu ; fichier :\n{contenu}"
            );
        }

        let _ = std::fs::remove_dir_all(&dossier);
    }

    /// Fabrique un PDU du canal graphique à partir de sa charge utile.
    fn pdu(id: u16, charge: &[u8]) -> super::Pdu<'_> {
        super::Pdu { id, charge }
    }

    /// Un bloc du flux progressif (MS-RDPEGFX 2.2.4.2) : type, longueur
    /// totale, corps.
    fn bloc(genre: u16, corps: &[u8]) -> Vec<u8> {
        let mut b = genre.to_le_bytes().to_vec();
        b.extend_from_slice(&u32::try_from(6 + corps.len()).unwrap().to_le_bytes());
        b.extend_from_slice(corps);
        b
    }

    /// Un flux RemoteFX Progressive d'une région de `tuiles` tuiles simples,
    /// toutes en (0, 0), quatre octets nuls par composante (le décodeur refuse
    /// une tuile vide) : 34 octets par tuile, et pourtant une zone de 64×64
    /// chacune.
    fn flux_progressif(tuiles: u16) -> Vec<u8> {
        flux_progressif_en(&vec![(0, 0); usize::from(tuiles)])
    }

    /// Le même flux, une tuile simple par position `(x_idx, y_idx)` donnée, sous
    /// un rectangle de région qui les couvre toutes.
    fn flux_progressif_en(positions: &[(u16, u16)]) -> Vec<u8> {
        let fin = |f: fn(&(u16, u16)) -> u16| positions.iter().map(f).max().unwrap_or(0) * 64 + 64;
        flux_progressif_sous(positions, [0, 0, fin(|p| p.0), fin(|p| p.1)])
    }

    /// Le même flux, sous un seul rectangle de région `[x, y, largeur, hauteur]`.
    fn flux_progressif_sous(positions: &[(u16, u16)], rect: [u16; 4]) -> Vec<u8> {
        let mut f = bloc(0xCCC0, &[0xCA, 0xAC, 0xCC, 0xCA, 0x00, 0x01]); // SYNC
        f.extend(bloc(0xCCC3, &[0, 0x40, 0, 0])); // CONTEXT, tuiles de 64
        f.extend(bloc(0xCCC1, &[0, 0, 0, 0, 1, 0])); // FRAME_BEGIN, une région
        let tuile = |x: u16, y: u16| {
            let mut t = vec![0, 0, 0]; // quantificateurs
            t.extend_from_slice(&x.to_le_bytes());
            t.extend_from_slice(&y.to_le_bytes());
            t.push(0); // drapeaux
            t.extend_from_slice(&[4, 0, 4, 0, 4, 0, 0, 0]); // longueurs Y, Cb, Cr, queue
            t.extend_from_slice(&[0; 12]); // quatre octets nuls par composante
            bloc(0xCCC5, &t)
        };
        let tuiles: Vec<u8> = positions.iter().flat_map(|&(x, y)| tuile(x, y)).collect();
        let mut region = vec![0x40, 1, 0, 1, 0, 0]; // 64, un rectangle, un quantificateur
        region.extend_from_slice(&u16::try_from(positions.len()).unwrap().to_le_bytes());
        region.extend_from_slice(&u32::try_from(tuiles.len()).unwrap().to_le_bytes());
        for v in rect {
            region.extend_from_slice(&v.to_le_bytes());
        }
        region.extend_from_slice(&[0x66; 5]);
        region.extend_from_slice(&tuiles);
        f.extend(bloc(0xCCC4, &region));
        f.extend(bloc(0xCCC2, &[])); // FRAME_END
        f
    }

    /// Le chemin RemoteFX Progressive (`decoder_surface`) passe par le budget et
    /// la boîte englobante de `publier` : une région porte jusqu'à 65 535 tuiles
    /// de 22 octets, et répéter la tuile (0, 0) empilerait 16 Kio par répétition.
    #[test]
    fn une_image_progressive_aux_tuiles_repetees_reste_dans_le_budget() {
        let (mut e, _canal, file) = super::Egfx::nouveau();
        e.traiter(&pdu(super::CMD_CREATE_SURFACE, &[1, 0, 64, 0, 64, 0, 0x20]));
        let flux = flux_progressif(2_000);
        let mut c = vec![1, 0];
        c.extend_from_slice(&super::CODEC_CAPROGRESSIVE.to_le_bytes());
        c.extend_from_slice(&[0, 0, 0, 0, 0x20]); // contexte, format
        c.extend_from_slice(&u32::try_from(flux.len()).unwrap().to_le_bytes());
        c.extend_from_slice(&flux);
        e.traiter(&pdu(super::CMD_WIRE_TO_SURFACE_2, &c));
        let trames = std::mem::take(&mut file.verrou().trames);
        assert!(!trames.is_empty(), "l'image n'a pas été décodée");
        assert!(
            trames.len() <= crate::trames::RECTS_MAX,
            "{} trames pour une seule tuile répétée",
            trames.len()
        );
        let octets: usize = trames.iter().map(|t| t.pixels.len()).sum();
        assert!(octets <= super::OCTETS_PUBLIES_MAX, "{octets} octets");
    }

    /// xrdp 0.10.6 (Fedora 45) met à jour une bande de 27 lignes par une ligne
    /// de tuiles de 64 : sous la bande, les tuiles ne portent que des
    /// coefficients nuls, du vert une fois décodés. Seul le rectangle de la
    /// région doit être peint et publié ; le reste de la surface ne bouge pas.
    #[test]
    fn une_image_progressive_ne_deborde_pas_de_sa_region() {
        let (mut e, _canal, file) = super::Egfx::nouveau();
        e.traiter(&pdu(super::CMD_CREATE_SURFACE, &[1, 0, 64, 0, 64, 0, 0x20]));
        // Fond rouge, pour voir ce que la tuile écraserait.
        e.traiter(&pdu(
            super::CMD_SOLIDFILL,
            &[1, 0, 0, 0, 0xFF, 0, 1, 0, 0, 0, 0, 0, 64, 0, 64, 0],
        ));
        std::mem::take(&mut file.verrou().trames);
        let flux = flux_progressif_sous(&[(0, 0)], [0, 0, 64, 27]);
        let mut c = vec![1, 0];
        c.extend_from_slice(&super::CODEC_CAPROGRESSIVE.to_le_bytes());
        c.extend_from_slice(&[0, 0, 0, 0, 0x20]);
        c.extend_from_slice(&u32::try_from(flux.len()).unwrap().to_le_bytes());
        c.extend_from_slice(&flux);
        e.traiter(&pdu(super::CMD_WIRE_TO_SURFACE_2, &c));
        let trames = std::mem::take(&mut file.verrou().trames);
        assert_eq!(trames.len(), 1, "une seule zone publiée");
        assert_eq!(
            (
                trames[0].x,
                trames[0].y,
                trames[0].largeur,
                trames[0].hauteur
            ),
            (0, 0, 64, 27),
            "la zone publiée est le rectangle de la région"
        );
        let s = &e.surfaces[&1];
        let px = |y: usize| &s.pixels[y * 64 * 4..][..4];
        assert_ne!(px(26), &[0xFF, 0, 0, 0xFF], "la région est peinte");
        assert_eq!(px(27), &[0xFF, 0, 0, 0xFF], "sous la région, le fond reste");
        assert_eq!(px(63), &[0xFF, 0, 0, 0xFF]);
    }

    /// Une image progressive ne donne pas une allocation par tuile 64×64 : au-delà
    /// de `RECTS_MAX` zones, `publier` n'émet qu'une boîte englobante, donc une
    /// seule allocation. Une ligne de vingt tuiles part en une zone.
    #[test]
    fn les_tuiles_d_une_meme_ligne_sont_publiees_en_une_zone() {
        let (mut e, _canal, file) = super::Egfx::nouveau();
        let largeur = (20u16 * 64).to_le_bytes();
        e.traiter(&pdu(
            super::CMD_CREATE_SURFACE,
            &[1, 0, largeur[0], largeur[1], 64, 0, 0x20],
        ));
        let ligne: Vec<(u16, u16)> = (0..20).map(|x| (x, 0)).collect();
        let flux = flux_progressif_en(&ligne);
        let mut c = vec![1, 0];
        c.extend_from_slice(&super::CODEC_CAPROGRESSIVE.to_le_bytes());
        c.extend_from_slice(&[0, 0, 0, 0, 0x20]);
        c.extend_from_slice(&u32::try_from(flux.len()).unwrap().to_le_bytes());
        c.extend_from_slice(&flux);
        e.traiter(&pdu(super::CMD_WIRE_TO_SURFACE_2, &c));
        let trames = std::mem::take(&mut file.verrou().trames);
        assert_eq!(
            trames.len(),
            1,
            "une zone par tuile au lieu d'une par ligne"
        );
        let t = &trames[0];
        assert_eq!((t.x, t.y, t.largeur, t.hauteur), (0, 0, 20 * 64, 64));
        assert_eq!(t.pixels.len(), 20 * 64 * 64 * 4);
    }

    #[test]
    fn le_cache_de_surfaces_depose_puis_repose_a_plusieurs_endroits() {
        // Le compteur de points de destination est un entier SEIZE bits. Lu sur
        // huit, il vaudrait presque toujours zéro et rien ne serait peint.
        let (mut e, _canal, file) = super::Egfx::nouveau();
        // Surface 0, 8x4.
        e.traiter(&pdu(0x0009, &[0, 0, 8, 0, 4, 0, 0x20]));
        // Un rectangle rouge en 0,0 → 2,2.
        e.traiter(&pdu(
            0x0004,
            &[
                0, 0, /* B G R X */ 0, 0, 255, 0, /* rects */ 1, 0, 0, 0, 0, 0, 2, 0, 2,
                0,
            ],
        ));
        // Ce carré part au cache, emplacement 7.
        let mut vers_cache = vec![0, 0]; // surfaceId
        vers_cache.extend_from_slice(&[0; 8]); // cacheKey
        vers_cache.extend_from_slice(&[7, 0]); // emplacement
        vers_cache.extend_from_slice(&[0, 0, 0, 0, 2, 0, 2, 0]); // rect
        e.traiter(&pdu(0x0006, &vers_cache));
        file.verrou().trames.clear();

        // …puis revient à DEUX endroits. Le compteur vaut 2 sur seize bits.
        let depuis_cache = [7, 0, 0, 0, 2, 0, 4, 0, 0, 0, 6, 0, 2, 0];
        e.traiter(&pdu(0x0007, &depuis_cache));
        let trames = std::mem::take(&mut file.verrou().trames);
        assert_eq!(trames.len(), 2, "deux points de destination, deux zones");
        assert_eq!((trames[0].x, trames[0].y), (4, 0));
        assert_eq!((trames[1].x, trames[1].y), (6, 2));
        assert_eq!(
            trames[0].pixels[..4],
            [255, 0, 0, 255],
            "le rouge a survécu"
        );
    }

    #[test]
    fn un_remplissage_uni_prend_la_couleur_dans_le_bon_ordre() {
        // RDPGFX_COLOR32 se lit B, G, R : recopier tel quel donnerait un bleu
        // là où le serveur demande un rouge.
        let (mut e, _canal, file) = super::Egfx::nouveau();
        e.traiter(&pdu(0x0009, &[0, 0, 4, 0, 4, 0, 0x20]));
        e.traiter(&pdu(
            0x0004,
            &[0, 0, 0x10, 0x20, 0x30, 0xFF, 1, 0, 0, 0, 0, 0, 4, 0, 4, 0],
        ));
        let trames = std::mem::take(&mut file.verrou().trames);
        assert_eq!(trames.len(), 1);
        assert_eq!(trames[0].pixels[..4], [0x30, 0x20, 0x10, 0xFF]);
    }

    #[test]
    fn reset_graphics_suit_la_nouvelle_taille_et_ecarte_l_absurde() {
        // Le magnétoscope rejoue des sessions à taille fixe : ce chemin (la
        // réponse du serveur à un redimensionnement) n'y est jamais exercé.
        let (mut e, _canal, file) = super::Egfx::nouveau();
        // 1920 x 1200 (u32 little-endian).
        e.traiter(&pdu(
            super::CMD_RESET_GRAPHICS,
            &[128, 7, 0, 0, 176, 4, 0, 0],
        ));
        assert_eq!(file.verrou().taille, Some((1920, 1200)));
        // Une dimension nulle est ignorée : l'ancienne taille demeure.
        e.traiter(&pdu(super::CMD_RESET_GRAPHICS, &[0, 0, 0, 0, 176, 4, 0, 0]));
        assert_eq!(file.verrou().taille, Some((1920, 1200)));
        // Au-delà de 65535, try_from échoue : pas de panique, taille inchangée.
        e.traiter(&pdu(super::CMD_RESET_GRAPHICS, &[0, 0, 1, 0, 0, 0, 1, 0]));
        assert_eq!(file.verrou().taille, Some((1920, 1200)));
        // La plage 8193..=65535 passe `u16::try_from` mais dépasse le plafond
        // 8192 de CreateSurface : sans garde, `etirer` allouerait 17 Gio sur
        // ordre du serveur. 8193×8193 (0x2001 en u32 LE) doit être écarté.
        e.traiter(&pdu(super::CMD_RESET_GRAPHICS, &[1, 32, 0, 0, 1, 32, 0, 0]));
        assert_eq!(file.verrou().taille, Some((1920, 1200)));
        // 20000×20000 (0x4E20) : encore 1,6 Gio et 400 M d'itérations, écarté aussi.
        e.traiter(&pdu(
            super::CMD_RESET_GRAPHICS,
            &[0x20, 0x4E, 0, 0, 0x20, 0x4E, 0, 0],
        ));
        assert_eq!(file.verrou().taille, Some((1920, 1200)));
    }

    #[test]
    fn end_frame_accuse_la_trame_et_incremente_le_compteur() {
        // Un accusé de fin de trame mal formé fait cesser le serveur d'envoyer
        // des images (session figée après N trames), sans erreur visible.
        let (mut e, _canal, _file) = super::Egfx::nouveau();
        let a = e
            .traiter(&pdu(super::CMD_END_FRAME, &[5, 0, 0, 0]))
            .expect("EndFrame doit produire un accusé");
        assert_eq!(a.len(), 20);
        assert_eq!(
            u16::from_le_bytes([a[0], a[1]]),
            super::CMD_FRAME_ACKNOWLEDGE
        );
        assert_eq!(&a[12..16], &[5, 0, 0, 0], "identifiant de trame renvoyé");
        assert_eq!(&a[16..20], &[1, 0, 0, 0], "première trame décodée");
        let b = e
            .traiter(&pdu(super::CMD_END_FRAME, &[9, 0, 0, 0]))
            .expect("EndFrame doit produire un accusé");
        assert_eq!(&b[12..16], &[9, 0, 0, 0]);
        assert_eq!(&b[16..20], &[2, 0, 0, 0], "compteur incrémenté");
    }

    #[test]
    fn surface_vers_surface_recopie_vers_plusieurs_points() {
        // SurfaceToSurface (défilement, très employé par Windows) a la même forme
        // que le cache : n rectangles lus par décalage, zone source extraite une fois.
        let (mut e, _canal, file) = super::Egfx::nouveau();
        // Deux surfaces 8x4.
        e.traiter(&pdu(0x0009, &[0, 0, 8, 0, 4, 0, 0x20])); // surface 0 (source)
        e.traiter(&pdu(0x0009, &[1, 0, 8, 0, 4, 0, 0x20])); // surface 1 (cible)
                                                            // Un carré rouge 2x2 en 0,0 sur la surface 0.
        e.traiter(&pdu(
            0x0004,
            &[
                0, 0, /* B G R X */ 0, 0, 255, 0, 1, 0, 0, 0, 0, 0, 2, 0, 2, 0,
            ],
        ));
        file.verrou().trames.clear();
        // src=0, dst=1, bords [0,0,2,2], 2 destinations : (4,0) et (6,2).
        let mut c = vec![0, 0, 1, 0]; // src, dst
        c.extend_from_slice(&[0, 0, 0, 0, 2, 0, 2, 0]); // bords
        c.extend_from_slice(&[2, 0]); // n = 2
        c.extend_from_slice(&[4, 0, 0, 0]); // (4,0)
        c.extend_from_slice(&[6, 0, 2, 0]); // (6,2)
        e.traiter(&pdu(super::CMD_SURFACE_TO_SURFACE, &c));
        let trames = std::mem::take(&mut file.verrou().trames);
        assert_eq!(trames.len(), 2, "deux destinations, deux zones peintes");
        assert_eq!((trames[0].x, trames[0].y), (4, 0));
        assert_eq!((trames[1].x, trames[1].y), (6, 2));
        assert_eq!(
            trames[0].pixels[..4],
            [255, 0, 0, 255],
            "le rouge a survécu"
        );
    }

    #[test]
    fn une_commande_pour_une_surface_inconnue_ne_fait_rien() {
        // Tout vient du réseau : un identifiant de surface inventé ne doit ni
        // paniquer, ni produire d'image.
        let (mut e, _canal, file) = super::Egfx::nouveau();
        e.traiter(&pdu(
            0x0004,
            &[9, 9, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 4, 0, 4, 0],
        ));
        e.traiter(&pdu(0x0007, &[3, 0, 9, 9, 1, 0, 0, 0, 0, 0]));
        e.traiter(&pdu(0x000A, &[9, 9]));
        assert!(file.verrou().trames.is_empty());
    }

    #[test]
    fn une_surface_deraisonnable_est_refusee() {
        // 65535 × 65535 × 4 octets : dix-sept gigaoctets demandés par deux
        // champs venus du réseau. La surface n'existe pas, et rien ne s'y peint.
        let (mut e, _canal, file) = super::Egfx::nouveau();
        e.traiter(&pdu(0x0009, &[1, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0x21]));
        e.traiter(&pdu(0x0009, &[2, 0, 0, 0, 64, 0, 0x21]));
        assert!(
            e.surfaces.is_empty(),
            "aucune de ces surfaces n'est acceptable"
        );
        e.traiter(&pdu(
            0x0004,
            &[1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 4, 0, 4, 0],
        ));
        assert!(file.verrou().trames.is_empty());
        // Le plafond de la résolution négociée reste, lui, une surface légitime.
        e.traiter(&pdu(0x0009, &[3, 0, 0, 0x20, 0, 0x20, 0x21]));
        assert!(e.surfaces.contains_key(&3));
    }

    #[test]
    fn trop_de_surfaces_vivantes_sont_refusees() {
        // Borner les CÔTÉS d'une surface (une_surface_deraisonnable_est_refusee)
        // ne borne pas leur NOMBRE : 65536 identifiants finiraient par dépasser
        // vm.max_map_count, ce qui tuerait le sidecar.
        let (mut e, _canal, _file) = super::Egfx::nouveau();
        let cree = |e: &mut super::Egfx, id: u16| {
            let [a, b] = id.to_le_bytes();
            e.traiter(&pdu(0x0009, &[a, b, 1, 0, 1, 0, 0x20]));
        };
        let max = u16::try_from(super::SURFACES_MAX).unwrap();
        // SURFACES_MAX surfaces 1×1 : toutes acceptées.
        for id in 0..max {
            cree(&mut e, id);
        }
        assert_eq!(e.surfaces.len(), super::SURFACES_MAX);
        // Un identifiant de plus est refusé : la table ne grossit plus.
        cree(&mut e, max);
        assert_eq!(e.surfaces.len(), super::SURFACES_MAX, "le plafond tient");
        assert!(
            !e.surfaces.contains_key(&max),
            "la surface en trop n'existe pas"
        );
        // Recréer un identifiant déjà présent n'ouvre pas de nouvelle place.
        cree(&mut e, 0);
        assert_eq!(e.surfaces.len(), super::SURFACES_MAX);
        // Supprimer une surface libère une place : la suivante repasse.
        e.traiter(&pdu(0x000A, &[0, 0]));
        assert_eq!(e.surfaces.len(), super::SURFACES_MAX - 1);
        cree(&mut e, max);
        assert!(
            e.surfaces.contains_key(&max),
            "une place libérée est réutilisable"
        );
    }

    #[test]
    fn le_budget_memoire_des_surfaces_est_borne() {
        // Le plafond de nombre ne suffit pas seul : 64 surfaces de 8192² feraient
        // 16 Gio. On borne la somme des
        // octets de pixels ; DeleteSurface la rend. Une surface pleine de 8192²
        // vaut 256 Mio, le budget de 512 Mio en tient deux (deux écrans 8K) mais
        // pas une troisième.
        let (mut e, _canal, _file) = super::Egfx::nouveau();
        let cote = super::TAILLE_MAX.to_le_bytes();
        let cree = |e: &mut super::Egfx, id: u16| {
            let [a, b] = id.to_le_bytes();
            e.traiter(&pdu(
                0x0009,
                &[a, b, cote[0], cote[1], cote[0], cote[1], 0x20],
            ));
        };
        cree(&mut e, 1);
        cree(&mut e, 2);
        assert!(
            e.surfaces.contains_key(&1) && e.surfaces.contains_key(&2),
            "deux 8192² tiennent dans les 512 Mio du budget"
        );
        // La troisième porterait le total au-delà de 512 Mio : refusée.
        cree(&mut e, 3);
        assert!(
            !e.surfaces.contains_key(&3),
            "la troisième dépasse le budget mémoire"
        );
        // Rendre l'une libère le budget : une nouvelle 8192² repasse.
        e.traiter(&pdu(0x000A, &[1, 0]));
        cree(&mut e, 3);
        assert!(
            e.surfaces.contains_key(&3),
            "le budget rendu est réutilisable"
        );
    }

    #[test]
    fn une_image_hors_de_la_surface_est_refusee_avant_decodage() {
        // Surface de 64 × 64. Chaque cas est discriminant : un flux ClearCodec
        // invalide échouerait de toute façon, garde ou non.
        let (mut e, _canal, file) = super::Egfx::nouveau();
        e.traiter(&pdu(0x0009, &[1, 0, 64, 0, 64, 0, 0x21]));

        // Une image NON COMPRESSÉE de 128 × 64 sur cette surface. Sans la garde,
        // `donnees.len() >= l*h*4` tient et `surface.ecrire` la rognerait à 64 × 64
        // en publiant une trame ; la garde la refuse et la file reste vide.
        let charge = 128 * 64 * 4u32;
        let mut hors = vec![1, 0, 0x00, 0x00, 0x20];
        hors.extend_from_slice(&[0, 0, 0, 0, 128, 0, 64, 0]);
        hors.extend_from_slice(&charge.to_le_bytes());
        hors.extend(std::iter::repeat_n(0x7Fu8, charge as usize));
        e.traiter(&pdu(0x0001, &hors));
        assert!(
            file.verrou().trames.is_empty(),
            "une image plus large que la surface ne doit rien peindre"
        );

        // La même garde protège le décodeur ClearCodec, qui se dimensionne sur la
        // taille annoncée par le serveur (SECURITY.md). On prouve qu'il n'est PAS
        // appelé quand la zone déborde : le compteur reste à zéro. Sans la garde,
        // la branche ClearCodec serait atteinte et le compteur passerait à un.
        let mut clair = vec![1, 0, 0x08, 0x00, 0x20];
        clair.extend_from_slice(&[0, 0, 0, 0, 128, 0, 64, 0]);
        clair.extend_from_slice(&4u32.to_le_bytes());
        clair.extend_from_slice(&[0xFF; 4]);
        e.traiter(&pdu(0x0001, &clair));
        assert_eq!(
            e.decodages_clair, 0,
            "le décodeur ClearCodec ne doit pas être appelé pour une image hors surface"
        );

        // Cas positif : une image 32 × 32 en (0,0), non compressée, produit
        // exactement une trame aux bonnes dimensions.
        let charge = 32 * 32 * 4u32;
        let mut dedans = vec![1, 0, 0x00, 0x00, 0x20];
        dedans.extend_from_slice(&[0, 0, 0, 0, 32, 0, 32, 0]);
        dedans.extend_from_slice(&charge.to_le_bytes());
        dedans.extend(std::iter::repeat_n(0x7Fu8, charge as usize));
        e.traiter(&pdu(0x0001, &dedans));
        let trames = std::mem::take(&mut file.verrou().trames);
        assert_eq!(trames.len(), 1, "une image qui tient est peinte");
        assert_eq!(
            (trames[0].largeur, trames[0].hauteur),
            (32, 32),
            "aux dimensions annoncées"
        );
    }

    #[test]
    fn un_solid_fill_a_n_rectangles_ne_fait_pas_enfler_la_file() {
        // SolidFill accepte jusqu'à 65535 rectangles (compteur u16). Ici mille
        // rectangles couvrant une petite surface : seule la boîte englobante est
        // publiée, donc au plus RECTS_MAX trames.
        let (mut e, _canal, file) = super::Egfx::nouveau();
        // Surface 64×64.
        e.traiter(&pdu(0x0009, &[0, 0, 64, 0, 64, 0, 0x20]));
        // SolidFill rouge : surface 0, couleur B,G,R,X = 0,0,255,0, n = 1000
        // rectangles identiques couvrant tout (bords gauche,haut,droite,bas).
        let n = 1000u16;
        let mut c = vec![0, 0, 0, 0, 255, 0];
        c.extend_from_slice(&n.to_le_bytes());
        for _ in 0..n {
            c.extend_from_slice(&[0, 0, 0, 0, 64, 0, 64, 0]);
        }
        e.traiter(&pdu(super::CMD_SOLIDFILL, &c));
        let trames = std::mem::take(&mut file.verrou().trames);
        assert!(
            trames.len() <= super::RECTS_MAX,
            "mille rectangles ne doivent pas faire mille trames : {}",
            trames.len()
        );
        assert_eq!(
            trames.len(),
            1,
            "un seul PDU se résume à sa boîte englobante"
        );
        assert_eq!(
            (trames[0].largeur, trames[0].hauteur),
            (64, 64),
            "la boîte englobante couvre toute la surface"
        );
        assert_eq!(
            trames[0].pixels[..4],
            [255, 0, 0, 255],
            "et porte bien le rouge demandé"
        );
    }

    #[test]
    fn le_cumul_des_zones_publiees_est_borne_dans_un_segment() {
        // Un segment ZGFX peut porter des milliers de PDU, chacun un SolidFill
        // d'UN seul rectangle plein écran : la boîte englobante n'y change rien,
        // c'est le cumul inter-PDU qui doit être borné. On simule le segment en
        // enchaînant les PDU sans repasser par `process` (qui remet le budget à
        // zéro). Surface 2048×2048 = 16 Mio la copie ; le budget de 64 Mio en
        // laisse passer quatre, puis plus rien, quel que soit le nombre de PDU.
        let (mut e, _canal, file) = super::Egfx::nouveau();
        let cote = 2048u16.to_le_bytes();
        e.traiter(&pdu(
            0x0009,
            &[0, 0, cote[0], cote[1], cote[0], cote[1], 0x20],
        ));
        let plein = {
            let mut c = vec![0, 0, 0, 0, 255, 0, 1, 0];
            c.extend_from_slice(&[0, 0, 0, 0, cote[0], cote[1], cote[0], cote[1]]);
            c
        };
        for _ in 0..8 {
            e.traiter(&pdu(super::CMD_SOLIDFILL, &plein));
        }
        let trames = std::mem::take(&mut file.verrou().trames);
        assert_eq!(
            trames.len(),
            4,
            "quatre copies de 16 Mio épuisent le budget de 64 Mio, le reste est écarté"
        );
        assert_eq!(
            e.octets_publies,
            super::OCTETS_PUBLIES_MAX,
            "le budget est exactement atteint puis tenu"
        );
    }

    /// Un segment ZGFX d'un seul tenant, non compressé, fait de ces PDU.
    fn segment(pdus: &[(u16, &[u8])]) -> Vec<u8> {
        let mut o = vec![0xE0, 0x04];
        for (id, c) in pdus {
            o.extend_from_slice(&id.to_le_bytes());
            o.extend_from_slice(&0u16.to_le_bytes());
            o.extend_from_slice(&u32::try_from(8 + c.len()).unwrap().to_le_bytes());
            o.extend_from_slice(c);
        }
        o
    }

    /// Un bureau en 5K puis en 8K, peint trois fois dans le même segment : le
    /// budget de publication est dépassé dès la deuxième fois, et l'écran doit
    /// quand même finir dans l'état de la surface.
    #[test]
    fn au_dela_du_budget_l_ecran_finit_dans_l_etat_de_la_surface() {
        use ironrdp::dvc::DvcProcessor as _;
        for (l, h) in [(5120u16, 2880u16), (7680, 4320)] {
            let (mut e, _canal, file) = super::Egfx::nouveau();
            let mut creer = vec![1, 0];
            creer.extend_from_slice(&l.to_le_bytes());
            creer.extend_from_slice(&h.to_le_bytes());
            creer.push(0x20);
            let remplir = |bgr: [u8; 3], bords: [u16; 4]| {
                let mut c = vec![1, 0, bgr[0], bgr[1], bgr[2], 0, 1, 0];
                c.extend(bords.iter().flat_map(|v| v.to_le_bytes()));
                c
            };
            let fond = remplir([0, 0, 0], [0, 0, l, h]);
            let bureau = remplir([200, 100, 50], [0, 0, l, h]);
            let fenetre = remplir([255, 255, 255], [100, 100, 900, 700]);
            e.process(
                1,
                &segment(&[
                    (super::CMD_CREATE_SURFACE, &creer),
                    (super::CMD_SOLIDFILL, &fond),
                    (super::CMD_SOLIDFILL, &bureau),
                    (super::CMD_SOLIDFILL, &fenetre),
                ]),
            )
            .expect("segment honnête");
            let mut ecran = ironrdp::session::image::DecodedImage::new(
                ironrdp::graphics::image_processing::PixelFormat::RgbA32,
                l,
                h,
            );
            for t in std::mem::take(&mut file.verrou().trames) {
                ecran.peindre_rgba(t.x, t.y, t.largeur, t.hauteur, &t.pixels);
            }
            assert!(
                ecran.data() == e.surfaces[&1].pixels.as_slice(),
                "{l}x{h} : l'écran n'a pas l'état final de la surface"
            );
            // Rien ne reste dû au segment suivant.
            e.process(1, &segment(&[])).expect("segment vide");
            assert!(file.verrou().trames.is_empty());
        }
    }

    /// Des tuiles répétées à la même place, ou recopiées sur des rectangles qui
    /// se recouvrent, ne donnent qu'une zone mais coûtent chacune leur décodage :
    /// le budget de dessin les compte, et le segment est refusé.
    #[test]
    fn des_tuiles_repetees_epuisent_le_budget_de_travail() {
        use ironrdp::dvc::DvcProcessor as _;
        let (mut e, _canal, _file) = super::Egfx::nouveau();
        e.traiter(&pdu(super::CMD_CREATE_SURFACE, &[1, 0, 64, 0, 64, 0, 0x20]));
        let budget = e.budget_de_travail();
        let image = |tuiles: u16| {
            let flux = flux_progressif(tuiles);
            let mut c = vec![1, 0];
            c.extend_from_slice(&super::CODEC_CAPROGRESSIVE.to_le_bytes());
            c.extend_from_slice(&[0, 0, 0, 0, 0x20]);
            c.extend_from_slice(&u32::try_from(flux.len()).unwrap().to_le_bytes());
            c.extend_from_slice(&flux);
            c
        };
        let a_l_aise = image(100);
        assert!(e
            .process(1, &segment(&[(super::CMD_WIRE_TO_SURFACE_2, &a_l_aise)]))
            .is_ok());
        assert_eq!(e.travail, 100 * 64 * 64, "une tuile compte ses pixels");
        let demesure = image(5_000);
        e.travail = 0;
        e.traiter(&pdu(super::CMD_WIRE_TO_SURFACE_2, &demesure));
        assert!(e.travail > budget, "{} pour {budget}", e.travail);
        assert!(
            e.travail <= budget + 2 * 64 * 64,
            "le décodage ne s'est pas arrêté au budget : {} pour {budget}",
            e.travail
        );
    }

    /// Un seul canal graphique vit à la fois : un serveur qui enchaîne les
    /// `CREATE_REQ` sous des identifiants distincts n'obtient pas un
    /// processeur complet (caches, surfaces, budgets) par requête.
    #[test]
    fn un_second_canal_graphique_vivant_est_refuse() {
        use ironrdp::dvc::DvcChannelListener as _;
        let mut ecouteur = super::Ecouteur::default();
        let premier = ecouteur.create(1);
        assert!(premier.is_some(), "le premier canal est accordé");
        assert!(
            ecouteur.create(2).is_none(),
            "un second canal graphique vivant est refusé"
        );
        let mut vivants = 0;
        for id in 3..1003 {
            if let Some(c) = ecouteur.create(id) {
                vivants += 1;
                std::mem::forget(c);
            }
        }
        assert_eq!(vivants, 0, "mille créations : aucune de plus");
        // Le canal fermé (processeur libéré), le serveur peut le recréer : xrdp
        // le fait à chaque redimensionnement.
        drop(premier);
        let second = ecouteur.create(7);
        assert!(second.is_some(), "recréé après fermeture");
        // Recréé sous le MÊME identifiant sans fermeture : la bibliothèque
        // remplace l'ancien processeur, qu'on libère après le nouveau.
        let remplacant = ecouteur.create(7);
        assert!(
            remplacant.is_some(),
            "remplacement sous le même identifiant"
        );
        drop(second);
        assert!(
            ecouteur.create(8).is_none(),
            "le remplaçant vit toujours : un autre identifiant est refusé"
        );
        drop(remplacant);
        assert!(ecouteur.create(8).is_some());
    }

    /// Des dépôts au cache et des recopies sans destination ne dessinent rien,
    /// mais copient : ils épuisent le budget comme un dessin.
    #[test]
    fn les_copies_sans_dessin_sont_bornees_en_travail() {
        let (mut e, _, _) = super::Egfx::nouveau();
        let mut creer = vec![1, 0];
        creer.extend_from_slice(&1024u16.to_le_bytes());
        creer.extend_from_slice(&1024u16.to_le_bytes());
        creer.push(0x20);
        e.traiter(&pdu(super::CMD_CREATE_SURFACE, &creer));
        let bords: Vec<u8> = [0u16, 0, 1024, 1024]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let mut depot = vec![1, 0]; // surface
        depot.extend_from_slice(&[0; 8]); // clé du cache
        depot.extend_from_slice(&1u16.to_le_bytes()); // emplacement
        depot.extend_from_slice(&bords);
        let mut recopie = vec![1, 0, 1, 0]; // source, destination
        recopie.extend_from_slice(&bords);
        recopie.extend_from_slice(&0u16.to_le_bytes()); // aucune destination
        let budget = e.budget_de_travail();
        for (nom, commande, corps) in [
            ("dépôt", super::CMD_SURFACE_TO_CACHE, &depot),
            ("recopie", super::CMD_SURFACE_TO_SURFACE, &recopie),
        ] {
            e.travail = 0;
            for _ in 0..200 {
                e.traiter(&pdu(commande, corps));
            }
            assert!(e.travail > budget, "{nom} : rien de compté");
            assert!(e.travail <= budget + 1024 * 1024, "{nom} : {}", e.travail);
        }
    }

    /// Un `SolidFill` de 65 535 rectangles plein cadre (524 Ko) : le travail
    /// s'arrête au budget du segment, et le segment est refusé.
    #[test]
    fn un_solid_fill_de_65535_rectangles_plein_cadre_est_borne_en_travail() {
        use ironrdp::dvc::DvcProcessor as _;
        let (mut e, _, _) = super::Egfx::nouveau();
        let mut creer = vec![1, 0];
        creer.extend_from_slice(&1024u16.to_le_bytes());
        creer.extend_from_slice(&1024u16.to_le_bytes());
        creer.push(0x20);
        e.traiter(&pdu(super::CMD_CREATE_SURFACE, &creer));
        let mut remplir = vec![1, 0, 0x10, 0x20, 0x30, 0, 0xFF, 0xFF];
        for _ in 0..u16::MAX {
            for v in [0u16, 0, 1024, 1024] {
                remplir.extend_from_slice(&v.to_le_bytes());
            }
        }
        let budget = e.budget_de_travail();
        let debut = std::time::Instant::now();
        e.traiter(&pdu(super::CMD_SOLIDFILL, &remplir));
        assert!(
            e.travail <= budget + 1024 * 1024,
            "{} pixels écrits pour un budget de {budget}",
            e.travail
        );
        assert!(debut.elapsed() < std::time::Duration::from_secs(30));

        // Par `process`, le même PDU fait refuser le segment.
        let mut segment = super::CMD_SOLIDFILL.to_le_bytes().to_vec();
        segment.extend_from_slice(&0u16.to_le_bytes());
        segment.extend_from_slice(&u32::try_from(8 + remplir.len()).unwrap().to_le_bytes());
        segment.extend_from_slice(&remplir);
        let mut zgfx = vec![0xE0, 0x04]; // segment unique, non compressé
        zgfx.extend_from_slice(&segment);
        assert!(
            e.process(1, &zgfx).is_err(),
            "le segment démesuré est refusé"
        );
    }

    /// Un segment ZGFX tronqué fait paniquer le décompresseur porté
    /// (indexation de bits) : la panique reste confinée au segment, le
    /// processus et la session continuent, et le segment suivant est traité.
    #[test]
    fn une_panique_zgfx_reste_confinee() {
        use ironrdp::dvc::DvcProcessor as _;
        const TRONQUE: [u8; 3] = [0xE0, 0x24, 0xA5];
        // Contrôle : ce segment fait bien paniquer la bibliothèque.
        let nu = std::panic::catch_unwind(|| {
            let mut sortie = Vec::new();
            let _ = ironrdp::graphics::zgfx::Decompressor::new().decompress(&TRONQUE, &mut sortie);
        });
        assert!(
            nu.is_err(),
            "le segment de contrôle ne panique plus : en trouver un autre"
        );

        let (mut e, _, file) = super::Egfx::nouveau();
        e.traiter(&pdu(super::CMD_CREATE_SURFACE, &[1, 0, 64, 0, 64, 0, 0x20]));
        let rendu = e.process(1, &TRONQUE).expect("la panique est confinée");
        assert!(rendu.is_empty());

        let remplir = [1u8, 0, 0x10, 0x20, 0x30, 0, 1, 0, 0, 0, 0, 0, 8, 0, 8, 0];
        let mut segment = vec![0xE0, 0x04];
        segment.extend_from_slice(&super::CMD_SOLIDFILL.to_le_bytes());
        segment.extend_from_slice(&0u16.to_le_bytes());
        segment.extend_from_slice(&u32::try_from(8 + remplir.len()).unwrap().to_le_bytes());
        segment.extend_from_slice(&remplir);
        e.process(1, &segment).expect("segment suivant");
        assert!(
            !file.verrou().trames.is_empty(),
            "le SolidFill qui suit la panique n'a rien peint"
        );
    }
}
