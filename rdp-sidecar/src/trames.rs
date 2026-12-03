//! Trames vers l'interface : zone sale bornée, format binaire des rectangles.

use crate::args::TAILLE_MAX;
use ironrdp::graphics::image_processing::PixelFormat;
use ironrdp::pdu::geometry::InclusiveRectangle;
use ironrdp::session::image::DecodedImage;

/// Nombre maximal de rectangles portés par une trame. `pub(crate)` depuis
/// l'audit du 7 septembre 2026 : `egfx::publier` s'en sert comme seuil au-delà
/// duquel il ne publie que la boîte englobante, puisque c'est de toute façon en
/// ce nombre de rectangles que cette fusion-ci ramène la zone sale.
pub(crate) const RECTS_MAX: usize = 8;

/// `[23]` REPRISE, du processus vers l'interface, sans charge : un nouveau
/// tour de connexion commence (redirection de serveur, ou reprise avec le
/// canal graphique) alors qu'un `[1] CONNECTED` est déjà parti. L'interface
/// repasse l'onglet en « connexion » ; le `[1]` du tour suivant le remet en
/// direct. Audit du 12 septembre 2026 (C-SIL-10) : le type 23 était libre
/// dans les deux sens (voir l'en-tête de `main.rs`).
pub(crate) const REPRISE: u8 = 23;

/// `[24]` SÉCURITÉ STANDARD, du processus vers l'interface, sans charge : la
/// session ouverte est chiffrée en RC4 et le serveur n'est pas authentifié
/// (ticket #212). Suit le `[1] CONNECTED` de chaque tour concerné.
pub(crate) const SECURITE_STANDARD: u8 = 24;

/// Nouvelle taille d'écran annoncée par le serveur : ne remplace l'image que si
/// la taille change vraiment, et dit s'il faut l'annoncer à l'interface.
///
/// Deux chemins annoncent la même nouvelle taille, l'un après l'autre : le
/// canal graphique (`ResetGraphics`) et le chemin classique (`DeactivateAll`
/// après un Display Control accepté). Recréer l'image au second passage la
/// vidait alors que les premières trames de la nouvelle surface y étaient
/// déjà peintes et attendaient un accusé : `dirty.clear()` les jetait, et les
/// rectangles suivants, fusionnés en boîtes englobantes par `ajouter_rect`,
/// emportaient le noir de l'image vide vers l'interface. Rectangle noir
/// persistant entre les icônes de la barre des tâches d'un bureau affiché par
/// un avash Windows dans une session RDP (2026-09-03), confirmé par xfreerdp
/// sur l'écran du poste, alors que le rejeu de l'enregistrement était propre.
///
/// Quand la taille change, l'image repart de l'ancienne étirée, comme
/// l'interface le fait avec son canvas : ce qu'une fusion de rectangles fait
/// fuir avant que le serveur ait tout repeint est alors du contenu plausible,
/// pas du noir.
pub(crate) fn nouvelle_taille(
    image: &mut DecodedImage,
    dirty: &mut Vec<InclusiveRectangle>,
    awaiting_ack: &mut bool,
    largeur: u16,
    hauteur: u16,
) -> bool {
    if (largeur, hauteur) == (image.width(), image.height()) {
        return false;
    }
    // Ceinture-bretelles (audit du 7 septembre 2026) : le canal graphique EGFX
    // annonçait sa taille sans passer par `taille_sure`, si bien qu'`etirer`
    // pouvait allouer largeur×hauteur×4 (17 Gio pour 65535×65535) sur ordre du
    // serveur. On refuse ici toute taille hors du plafond, image intacte, pour
    // que tout appelant présent ou futur du chemin soit borné.
    if largeur == 0 || hauteur == 0 || largeur > TAILLE_MAX || hauteur > TAILLE_MAX {
        return false;
    }
    *image = etirer(image, largeur, hauteur);
    // Une trame en vol à l'ancienne taille n'a plus de sens, et un accusé
    // laissé en suspens gèlerait la reprise.
    dirty.clear();
    *awaiting_ack = false;
    true
}

/// L'image au plus proche voisin dans une autre taille.
pub(crate) fn etirer(image: &DecodedImage, largeur: u16, hauteur: u16) -> DecodedImage {
    let mut nouvelle = DecodedImage::new(PixelFormat::RgbA32, largeur, hauteur);
    let (al, ah) = (usize::from(image.width()), usize::from(image.height()));
    let (nl, nh) = (usize::from(largeur), usize::from(hauteur));
    if al == 0 || ah == 0 || nl == 0 || nh == 0 {
        return nouvelle;
    }
    let src = image.data();
    let mut pixels = Vec::with_capacity(nl * nh * 4);
    for y in 0..nh {
        let sy = y * ah / nh;
        for x in 0..nl {
            let sx = x * al / nl;
            let d = (sy * al + sx) * 4;
            pixels.extend_from_slice(&src[d..d + 4]);
        }
    }
    nouvelle.peindre_rgba(0, 0, largeur, hauteur, &pixels);
    nouvelle
}

#[cfg(test)]
mod tests_nouvelle_taille {
    use super::{etirer, nouvelle_taille};
    use ironrdp::graphics::image_processing::PixelFormat;
    use ironrdp::pdu::geometry::InclusiveRectangle;
    use ironrdp::session::image::DecodedImage;

    fn image_2x2() -> DecodedImage {
        let mut i = DecodedImage::new(PixelFormat::RgbA32, 2, 2);
        i.peindre_rgba(
            0,
            0,
            2,
            2,
            &[1, 1, 1, 255, 2, 2, 2, 255, 3, 3, 3, 255, 4, 4, 4, 255],
        );
        i
    }

    #[test]
    fn une_taille_inchangee_garde_l_image_et_la_zone_sale() {
        // Le cas vu sur le poste : ResetGraphics a déjà redimensionné et peint,
        // puis DeactivateAll annonce la même taille. Rien ne doit bouger.
        let mut image = image_2x2();
        let avant = image.data().to_vec();
        let mut dirty = vec![InclusiveRectangle {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        }];
        let mut attente = true;
        assert!(!nouvelle_taille(&mut image, &mut dirty, &mut attente, 2, 2));
        assert_eq!(image.data(), &avant[..], "l'image a été vidée");
        assert_eq!(dirty.len(), 1, "la zone sale a été jetée");
        assert!(attente);
    }

    #[test]
    fn une_taille_nouvelle_repart_de_l_image_etiree() {
        let mut image = image_2x2();
        let mut dirty = vec![InclusiveRectangle {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        }];
        let mut attente = true;
        assert!(nouvelle_taille(&mut image, &mut dirty, &mut attente, 4, 4));
        assert_eq!((image.width(), image.height()), (4, 4));
        assert!(dirty.is_empty());
        assert!(!attente);
        // Coins : l'ancien pixel (0,0) en haut à gauche, l'ancien (1,1) en bas
        // à droite. Pas de noir.
        let px = |x: usize, y: usize| &image.data()[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4];
        assert_eq!(px(0, 0), [1, 1, 1, 255]);
        assert_eq!(px(3, 3), [4, 4, 4, 255]);
        assert_eq!(px(3, 0), [2, 2, 2, 255]);
        assert!(image.data().chunks(4).all(|p| p[3] == 255 && p[0] != 0));
    }

    #[test]
    fn une_taille_hors_plafond_est_refusee_image_intacte() {
        // Ceinture-bretelles de l'audit du 7 septembre 2026 : le canal graphique
        // EGFX (ResetGraphics) appelait ce chemin sans passer par `taille_sure`,
        // et `etirer` allouait largeur×hauteur×4 (17 Gio pour 65535×65535), tuant
        // le sidecar sur ordre du serveur. La plage 8193..=65535 est le trou que
        // le simple `u16::try_from` laissait passer. On refuse ici toute taille
        // hors du plafond, image intacte, pour protéger tout appelant futur.
        let mut image = image_2x2();
        let avant = image.data().to_vec();
        let mut dirty = vec![InclusiveRectangle {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        }];
        let mut attente = true;
        for (l, h) in [(8193, 8193), (20000, 20000), (65535, 65535), (0, 5)] {
            assert!(
                !nouvelle_taille(&mut image, &mut dirty, &mut attente, l, h),
                "{l}×{h} aurait dû être refusée"
            );
            assert_eq!(
                image.data(),
                &avant[..],
                "l'image a été touchée par {l}×{h}"
            );
            assert_eq!((image.width(), image.height()), (2, 2));
        }
        assert_eq!(dirty.len(), 1, "la zone sale a été jetée");
        assert!(attente);
    }

    #[test]
    fn etirer_supporte_les_reductions_et_les_tailles_nulles() {
        let image = image_2x2();
        let petite = etirer(&image, 1, 1);
        assert_eq!(petite.data(), [1, 1, 1, 255]);
        let vide = etirer(&image, 0, 3);
        assert_eq!((vide.width(), vide.height()), (0, 3));
        let depuis_vide = etirer(&DecodedImage::new(PixelFormat::RgbA32, 0, 0), 2, 1);
        assert_eq!(depuis_vide.data().len(), 8);
    }
}

/// En-tête d'un rectangle dans le message : x, y, largeur, hauteur (u16).
const ENTETE_RECT: usize = 8;

/// Ajoute un rectangle à la zone sale, en ne fusionnant que si c'est rentable.
///
/// L'ancienne version gardait une **union englobante** : deux petites zones aux
/// coins opposés donnaient un rectangle plein écran. Mesuré contre un vrai xrdp,
/// sur une session animée : 7,94 Mo envoyés pour 4,35 Mo utiles, soit 1,8 fois
/// trop dès que trois zones se rejoignaient.
///
/// La règle est arithmétique, pas heuristique : on ne fusionne que si l'union
/// coûte moins cher que les deux rectangles séparés, en-têtes compris. Deux
/// zones voisines fusionnent donc ; deux zones opposées, jamais.
///
/// Au-delà de `RECTS_MAX`, il faut bien céder : on fusionne alors la paire dont
/// l'union gaspille le moins. Une trame ne peut pas porter un nombre illimité
/// de rectangles.
pub(crate) fn ajouter_rect(zone: &mut Vec<InclusiveRectangle>, r: &InclusiveRectangle) {
    // saturating_sub : un rectangle dégénéré (right < left, top > bottom) compte
    // pour une aire nulle plutôt que de faire déborder la soustraction — panique
    // en debug, enroulement en release. Un tel rectangle vient d'un codage vide
    // (Raw de largeur ou hauteur nulle en x>0), écarté à la source par la garde
    // de vnc.rs, mais `ajouter_rect` reste robuste par lui-même, comme la boucle
    // RECTS_MAX plus bas. Trouvé par l'audit du 7 septembre 2026.
    let aire = |a: &InclusiveRectangle| {
        (u64::from(a.right) + 1).saturating_sub(u64::from(a.left))
            * (u64::from(a.bottom) + 1).saturating_sub(u64::from(a.top))
    };
    let union = |a: &InclusiveRectangle, b: &InclusiveRectangle| InclusiveRectangle {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    };
    let cout = |a: &InclusiveRectangle| aire(a) * 4 + ENTETE_RECT as u64;

    for e in zone.iter_mut() {
        let fusion = union(e, r);
        if cout(&fusion) <= cout(e) + cout(r) {
            *e = fusion;
            return;
        }
    }
    zone.push(r.clone());
    while zone.len() > RECTS_MAX {
        let mut choix = (u64::MAX, 0usize, 1usize);
        for i in 0..zone.len() {
            for j in (i + 1)..zone.len() {
                // saturating_sub : deux rectangles qui SE CHEVAUCHENT ont une union
                // plus petite que la somme de leurs aires — la soustraction brute
                // débordait (panique en debug/test, enroulement silencieux en
                // release, où la valeur ~u64::MAX n'était alors jamais choisie et la
                // paire chevauchante ne fusionnait jamais). Saturé à 0, une paire
                // qui se recouvre devient au contraire la moins coûteuse à fusionner
                // — exactement ce qu'on veut.
                let perte = aire(&union(&zone[i], &zone[j]))
                    .saturating_sub(aire(&zone[i]) + aire(&zone[j]));
                if perte < choix.0 {
                    choix = (perte, i, j);
                }
            }
        }
        let (_, i, j) = choix;
        zone[i] = union(&zone[i], &zone[j]);
        zone.remove(j);
    }
}

/// Intersecte un rectangle avec les bornes de l'image, ou `None` s'il n'en
/// touche rien.
///
/// Défense en profondeur de l'audit du 7 septembre 2026 : une surface EGFX
/// mappée hors du bureau (`MapSurfaceToOutput` accepte une origine jusqu'à
/// 65535, une surface va jusqu'à 8192×8192 quelle que soit la taille négociée)
/// faisait entrer dans la zone sale un rectangle hors de l'image. Le découpage
/// `data[start..start + w*4]` de `frame_msg`/`frames_msg` sortait alors du
/// tampon à une ligne plus basse et tuait le sidecar (code 101) sur ordre d'un
/// serveur hostile. Le test d'origine (`r.left >= iw`) est indispensable : se
/// contenter de plafonner `right`/`bottom` laisserait passer un rectangle
/// entièrement à droite ou en bas, dégénéré et toujours hors du tampon.
fn clamp_a_l_image(r: &InclusiveRectangle, image: &DecodedImage) -> Option<InclusiveRectangle> {
    let (iw, ih) = (image.width(), image.height());
    if iw == 0 || ih == 0 || r.left >= iw || r.top >= ih || r.right < r.left || r.bottom < r.top {
        return None;
    }
    Some(InclusiveRectangle {
        left: r.left,
        top: r.top,
        right: r.right.min(iw - 1),
        bottom: r.bottom.min(ih - 1),
    })
}

/// Zone sale -> message binaire. Un seul rectangle garde la forme historique
/// `[2]` ; plusieurs empruntent `[13]`, qui porte leur nombre. Une trame, un
/// accusé de rendu : le cadencement reste exact. La session passe par
/// `TamponTrames` ; cette forme sert de référence aux tests.
#[cfg(test)]
pub(crate) fn frames_msg(image: &DecodedImage, zone: &[InclusiveRectangle]) -> Vec<u8> {
    let mut m = Vec::new();
    ecrire_frames(&mut m, image, zone);
    m
}

/// Un rectangle de l'image -> message `[2]` (référence des tests, comme
/// `frames_msg`).
#[cfg(test)]
pub(crate) fn frame_msg(image: &DecodedImage, r: &InclusiveRectangle) -> Vec<u8> {
    let mut m = Vec::new();
    ecrire_frame(&mut m, image, r);
    m
}

/// Le tampon des messages d'image d'une session, réutilisé d'une image à
/// l'autre.
///
/// Trouvé par l'audit du 27 novembre 2026 (PR-9) : chaque image allouait un
/// `Vec` neuf à la taille du message, 8,3 Mo en 1080p, puis le libérait. Sous
/// Windows, un bloc de cette taille passe par `VirtualAlloc` et retourne au
/// système à la libération : à 25 images par seconde, environ 200 Mo/s de
/// pages à remettre à zéro par le noyau. Le message part en `Bytes` découpé
/// dans ce tampon ; une fois écrit par tungstenite (qui le recopie dans son
/// propre tampon d'écriture), la référence tombe et l'allocation revient au
/// `reserve` de l'image suivante.
#[derive(Default)]
pub(crate) struct TamponTrames {
    tampon: bytes::BytesMut,
}

impl TamponTrames {
    /// Voir `frames_msg`.
    pub(crate) fn frames(
        &mut self,
        image: &DecodedImage,
        zone: &[InclusiveRectangle],
    ) -> bytes::Bytes {
        ecrire_frames(&mut self.tampon, image, zone);
        self.tampon.split().freeze()
    }

    /// Voir `frame_msg`.
    pub(crate) fn frame(&mut self, image: &DecodedImage, r: &InclusiveRectangle) -> bytes::Bytes {
        ecrire_frame(&mut self.tampon, image, r);
        self.tampon.split().freeze()
    }
}

/// Écrit dans `m`, à sa suite, le message d'une zone (voir `frames_msg`).
fn ecrire_frames<B: bytes::BufMut + Reserver>(
    m: &mut B,
    image: &DecodedImage,
    zone: &[InclusiveRectangle],
) {
    // Chaque rectangle est borné à l'image d'abord (voir `clamp_a_l_image`) :
    // ceux qui n'en touchent rien sont jetés, si bien que tout appelant de
    // `ajouter_rect` est couvert et non seulement le chemin EGFX.
    let rects: Vec<InclusiveRectangle> = zone
        .iter()
        .filter_map(|r| clamp_a_l_image(r, image))
        .collect();
    if let [seul] = rects.as_slice() {
        return ecrire_frame(m, image, seul);
    }
    let iw = usize::from(image.width());
    let data = image.data();
    // Capacité calculée d'avance : 2 octets d'en-tête + par rectangle 8 octets de
    // géométrie et w*h*4 de pixels. Sans elle, le tampon repartait de 1 octet et
    // doublait ~20 fois sur un message plein écran (plusieurs Mo), recopiant tout
    // le contenu déjà écrit à chaque fois.
    let capacite = 2 + rects
        .iter()
        .map(|r| {
            let (w, h) = (
                usize::from(r.right - r.left + 1),
                usize::from(r.bottom - r.top + 1),
            );
            8 + w * h * 4
        })
        .sum::<usize>();
    m.reserver(capacite);
    m.put_u8(13);
    m.put_u8(u8::try_from(rects.len()).unwrap_or(u8::MAX));
    for r in &rects {
        let (x, y) = (r.left, r.top);
        let (w, h) = (r.right - r.left + 1, r.bottom - r.top + 1);
        m.put_slice(&x.to_le_bytes());
        m.put_slice(&y.to_le_bytes());
        m.put_slice(&w.to_le_bytes());
        m.put_slice(&h.to_le_bytes());
        for row in 0..usize::from(h) {
            let start = ((usize::from(y) + row) * iw + usize::from(x)) * 4;
            m.put_slice(&data[start..start + usize::from(w) * 4]);
        }
    }
}

/// Écrit dans `m`, à sa suite, le message d'un rectangle (voir `frame_msg`).
fn ecrire_frame<B: bytes::BufMut + Reserver>(
    m: &mut B,
    image: &DecodedImage,
    r: &InclusiveRectangle,
) {
    // Borné à l'image d'abord (voir `clamp_a_l_image`) : un rectangle hors du
    // bureau donne une trame vide plutôt qu'un découpage hors tampon.
    let Some(r) = clamp_a_l_image(r, image) else {
        m.put_slice(&[2, 0, 0, 0, 0, 0, 0, 0, 0]);
        return;
    };
    let iw = usize::from(image.width());
    let data = image.data();
    let (x, y) = (r.left, r.top);
    let (w, h) = (r.right - r.left + 1, r.bottom - r.top + 1);
    m.reserver(9 + usize::from(w) * usize::from(h) * 4);
    m.put_u8(2);
    m.put_slice(&x.to_le_bytes());
    m.put_slice(&y.to_le_bytes());
    m.put_slice(&w.to_le_bytes());
    m.put_slice(&h.to_le_bytes());
    for row in 0..usize::from(h) {
        let start = ((usize::from(y) + row) * iw + usize::from(x)) * 4;
        m.put_slice(&data[start..start + usize::from(w) * 4]);
    }
}

/// Réserver d'avance, pour un `Vec` comme pour un `BytesMut` : `BufMut` ne le
/// sait pas.
trait Reserver {
    fn reserver(&mut self, n: usize);
}

impl Reserver for Vec<u8> {
    fn reserver(&mut self, n: usize) {
        self.reserve(n);
    }
}

impl Reserver for bytes::BytesMut {
    fn reserver(&mut self, n: usize) {
        self.reserve(n);
    }
}

#[cfg(test)]
mod tests_zone_sale {
    use super::{ajouter_rect, RECTS_MAX};
    use ironrdp::pdu::geometry::InclusiveRectangle;

    fn r(l: u16, t: u16, ri: u16, b: u16) -> InclusiveRectangle {
        InclusiveRectangle {
            left: l,
            top: t,
            right: ri,
            bottom: b,
        }
    }

    #[test]
    fn deux_zones_voisines_fusionnent() {
        // Côte à côte : l'union ne coûte pas plus que les deux séparés.
        let mut z = Vec::new();
        ajouter_rect(&mut z, &r(0, 0, 9, 9));
        ajouter_rect(&mut z, &r(10, 0, 19, 9));
        assert_eq!(z.len(), 1, "deux zones contiguës doivent n'en faire qu'une");
        assert_eq!((z[0].left, z[0].right), (0, 19));
    }

    #[test]
    fn deux_coins_opposes_ne_fusionnent_pas() {
        // C'est LE cas qui envoyait un plein écran pour deux poussières.
        let mut z = Vec::new();
        ajouter_rect(&mut z, &r(0, 0, 9, 9));
        ajouter_rect(&mut z, &r(1200, 700, 1209, 709));
        assert_eq!(z.len(), 2, "deux coins opposés doivent rester séparés");
    }

    #[test]
    fn un_rectangle_inclus_disparait_dans_le_sien() {
        let mut z = Vec::new();
        ajouter_rect(&mut z, &r(0, 0, 99, 99));
        ajouter_rect(&mut z, &r(10, 10, 19, 19));
        assert_eq!(z.len(), 1);
        assert_eq!((z[0].right, z[0].bottom), (99, 99));
    }

    #[test]
    fn le_nombre_de_rectangles_reste_borne() {
        // Une trame ne peut pas porter un nombre illimité de zones : au-delà du
        // plafond, la paire la moins coûteuse fusionne.
        let mut z = Vec::new();
        for i in 0..40u16 {
            let x = i * 30;
            ajouter_rect(&mut z, &r(x, x, x + 5, x + 5));
        }
        assert!(
            z.len() <= RECTS_MAX,
            "zone non bornée : {} rectangles",
            z.len()
        );
    }

    #[test]
    fn des_rectangles_qui_se_chevauchent_au_dela_du_plafond_ne_paniquent_pas() {
        // Bug corrigé : le choix de la paire à fusionner calculait
        // aire(union) - aire(a) - aire(b) ; pour deux rectangles qui se recouvrent,
        // l'union est plus petite que la somme → soustraction u64 négative, panique
        // en debug/test. Il faut PLUS de RECTS_MAX rectangles, dont certains se
        // chevauchent, pour entrer dans la boucle de fusion fautive.
        let mut z = Vec::new();
        for i in 0..(RECTS_MAX as u16 + 4) {
            // Des rectangles largement recouvrants (pas seulement inclus l'un dans
            // l'autre, sinon ils fusionneraient avant d'atteindre la boucle).
            ajouter_rect(&mut z, &r(i * 3, i * 3, i * 3 + 40, i * 3 + 40));
        }
        assert!(z.len() <= RECTS_MAX, "zone non bornée : {}", z.len());
    }

    #[test]
    fn la_zone_couvre_toujours_tout_ce_qui_a_ete_signale() {
        // Propriété essentielle : on peut fusionner, jamais PERDRE un pixel sale.
        let mut z = Vec::new();
        let entrees = [
            r(5, 5, 9, 9),
            r(700, 400, 720, 420),
            r(1200, 10, 1210, 20),
            r(300, 300, 305, 305),
        ];
        for e in &entrees {
            ajouter_rect(&mut z, e);
        }
        for e in &entrees {
            assert!(
                z.iter().any(|c| c.left <= e.left
                    && c.top <= e.top
                    && c.right >= e.right
                    && c.bottom >= e.bottom),
                "le rectangle {e:?} n'est couvert par aucune zone"
            );
        }
    }
}

#[cfg(test)]
mod tests_tampon_trames {
    use super::{frame_msg, frames_msg, TamponTrames};
    use ironrdp::graphics::image_processing::PixelFormat;
    use ironrdp::pdu::geometry::InclusiveRectangle;
    use ironrdp::session::image::DecodedImage;

    fn r(l: u16, t: u16, ri: u16, b: u16) -> InclusiveRectangle {
        InclusiveRectangle {
            left: l,
            top: t,
            right: ri,
            bottom: b,
        }
    }

    /// Audit du 27 novembre 2026, PR-9 : le message d'une image est le même
    /// qu'avant, et l'allocation de l'image d'avant sert à la suivante dès que
    /// son message est parti.
    #[test]
    fn le_tampon_des_trames_rend_les_memes_octets_et_se_reutilise() {
        let image = DecodedImage::new(PixelFormat::RgbA32, 64, 32);
        let mut t = TamponTrames::default();
        let plein = r(0, 0, 63, 31);
        let a = t.frame(&image, &plein);
        assert_eq!(a.as_ref(), frame_msg(&image, &plein).as_slice());
        let adresse = a.as_ptr();
        drop(a); // tungstenite a écrit le message : la référence tombe
        let b = t.frame(&image, &plein);
        assert_eq!(b.as_ptr(), adresse, "même allocation, pas de nouvelle");
        drop(b);
        let zone = [r(0, 0, 3, 3), r(40, 20, 50, 30)];
        assert_eq!(
            t.frames(&image, &zone).as_ref(),
            frames_msg(&image, &zone).as_slice()
        );
        // Hors de l'image : la trame vide, comme avant.
        assert_eq!(
            t.frame(&image, &r(100, 100, 101, 101)).as_ref(),
            [2, 0, 0, 0, 0, 0, 0, 0, 0]
        );
    }
}

#[cfg(test)]
mod tests_trames {
    use super::{frame_msg, frames_msg};
    use crate::entrees::mouse_button;
    use ironrdp::graphics::image_processing::PixelFormat;
    use ironrdp::pdu::geometry::InclusiveRectangle;
    use ironrdp::session::image::DecodedImage;

    fn image_numerotee(l: u16, h: u16) -> DecodedImage {
        // Chaque pixel porte sa position : un rectangle mal découpé se voit.
        let mut image = DecodedImage::new(PixelFormat::RgbA32, l, h);
        let pixels: Vec<u8> = (0..usize::from(l) * usize::from(h))
            .flat_map(|i| [(i % 256) as u8, (i / 256) as u8, 0xAA, 0xFF])
            .collect();
        image.peindre_rgba(0, 0, l, h, &pixels);
        image
    }

    fn r(l: u16, t: u16, ri: u16, b: u16) -> InclusiveRectangle {
        InclusiveRectangle {
            left: l,
            top: t,
            right: ri,
            bottom: b,
        }
    }

    /// Le format binaire est le contrat avec l'interface (`ws.onmessage`) : un
    /// octet de type, quatre u16 petit-boutiens, puis les pixels ligne par
    /// ligne. Aucun test ne le fixait.
    #[test]
    fn une_trame_simple_porte_sa_geometrie_et_ses_pixels() {
        let image = image_numerotee(8, 4);
        let m = frame_msg(&image, &r(2, 1, 4, 2)); // 3 × 2 pixels
        assert_eq!(m[0], 2);
        assert_eq!(&m[1..9], &[2, 0, 1, 0, 3, 0, 2, 0]);
        assert_eq!(m.len(), 9 + 3 * 2 * 4);
        // Premier pixel copié = position (2,1) = indice 1*8+2 = 10.
        assert_eq!(&m[9..13], &[10, 0, 0xAA, 0xFF]);
        // Première ligne complète : indices 10, 11, 12 ; puis 18, 19, 20.
        assert_eq!(m[9 + 3 * 4], 18, "la seconde ligne suit le pas de l'image");
    }

    #[test]
    fn un_seul_rectangle_garde_la_forme_historique() {
        let image = image_numerotee(8, 4);
        let zone = [r(0, 0, 1, 1)];
        assert_eq!(frames_msg(&image, &zone), frame_msg(&image, &zone[0]));
    }

    #[test]
    fn plusieurs_rectangles_sont_concatenes_avec_leur_compte() {
        let image = image_numerotee(8, 4);
        let zone = [r(0, 0, 1, 0), r(6, 3, 7, 3)]; // 2×1 chacun
        let m = frames_msg(&image, &zone);
        assert_eq!(m[0], 13);
        assert_eq!(m[1], 2, "nombre de rectangles");
        assert_eq!(m.len(), 2 + 2 * (8 + 2 * 4));
        assert_eq!(&m[2..10], &[0, 0, 0, 0, 2, 0, 1, 0]);
        assert_eq!(&m[10..14], &[0, 0, 0xAA, 0xFF]);
        let second = 2 + 8 + 8;
        assert_eq!(&m[second..second + 8], &[6, 0, 3, 0, 2, 0, 1, 0]);
        // (6,3) = indice 3*8+6 = 30.
        assert_eq!(&m[second + 8..second + 12], &[30, 0, 0xAA, 0xFF]);
    }

    /// Régression de l'audit du 7 septembre 2026 : une surface EGFX mappée hors
    /// du bureau (`MapSurfaceToOutput` accepte jusqu'à 65535, une surface va
    /// jusqu'à 8192×8192 quelle que soit la taille négociée) poussait dans la
    /// zone sale un rectangle hors de l'image. `peindre_rgba` tronque bien, mais
    /// le découpage `data[start..start + w*4]` de `frame_msg`/`frames_msg`
    /// sortait du tampon à une ligne plus basse et tuait le sidecar (code 101)
    /// sur ordre d'un serveur hostile. Chaque rectangle est désormais borné à
    /// l'image avant le découpage.
    #[test]
    fn une_trame_egfx_hors_ecran_ne_fait_pas_paniquer_frame_msg() {
        let image = image_numerotee(1280, 800);
        // Entièrement hors du bureau 1280×800 : le scénario CreateSurface(2000×
        // 2000) → MapSurfaceToOutput(0,0) → SolidFill (1500,700)-(1899,799).
        let hors = r(1500, 700, 1899, 799);
        // frame_msg (chemin d'un seul rectangle, [2]) : trame vide, pas de panique.
        let m = frame_msg(&image, &hors);
        assert_eq!(m[0], 2);
        assert_eq!(
            &m[1..9],
            &[0, 0, 0, 0, 0, 0, 0, 0],
            "un rectangle hors écran doit donner une trame vide"
        );
        assert_eq!(m.len(), 9);
        // frames_msg (chemin [13]) : un rectangle valide et un rectangle hors
        // écran ne laissent passer que le premier, sans panique.
        let m = frames_msg(&image, &[r(0, 0, 1, 1), hors.clone()]);
        assert_eq!(m, frame_msg(&image, &r(0, 0, 1, 1)));
        // Deux rectangles hors écran : message [13] sans rectangle, jamais de panique.
        let m = frames_msg(&image, &[hors.clone(), r(2000, 0, 2001, 1)]);
        assert_eq!(m[0], 13);
        assert_eq!(m[1], 0);
    }

    /// Variante partielle : un rectangle dont l'origine est dans le bureau mais
    /// qui déborde à droite ou en bas est tronqué à l'image, pas refusé.
    #[test]
    fn une_trame_egfx_debordante_est_tronquee_a_l_image() {
        let image = image_numerotee(1280, 800);
        // 500 pixels de large depuis x=1000, sur la dernière ligne : la variante
        // sans surface géante du même défaut.
        let m = frame_msg(&image, &r(1000, 799, 1499, 799));
        assert_eq!(m[0], 2);
        // x=1000 (0x03E8), y=799 (0x031F), largeur ramenée à 1280-1000=280
        // (0x0118), hauteur 1.
        assert_eq!(&m[1..9], &[0xE8, 0x03, 0x1F, 0x03, 0x18, 0x01, 1, 0]);
        assert_eq!(m.len(), 9 + 280 * 4);
    }

    #[test]
    fn les_boutons_de_souris_suivent_la_convention_du_front() {
        use ironrdp::input::MouseButton;
        // 0 = gauche (et tout inconnu), 1 = milieu, 2 = droit — l'ordre de
        // `MouseEvent.button` du navigateur, transmis tel quel.
        assert_eq!(mouse_button(0), MouseButton::Left);
        assert_eq!(mouse_button(1), MouseButton::Middle);
        assert_eq!(mouse_button(2), MouseButton::Right);
        assert_eq!(mouse_button(3), MouseButton::X1);
        assert_eq!(mouse_button(4), MouseButton::X2);
        assert_eq!(mouse_button(200), MouseButton::Left);
    }
}
