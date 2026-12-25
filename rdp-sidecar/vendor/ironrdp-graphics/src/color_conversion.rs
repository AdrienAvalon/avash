use std::io;

use yuv::{
    BufferStoreMut, YuvError, YuvPlanarImage, YuvPlanarImageMut, rdp_abgr_to_yuv444, rdp_argb_to_yuv444,
    rdp_bgra_to_yuv444, rdp_rgba_to_yuv444, rdp_yuv444_to_argb,
};

use crate::image_processing::PixelFormat;

/// Borne des trois composantes Y, Cb et Cr confiées à `yuv`.
///
/// `yuv` calcule `y + 4096` sur un i16, puis `(y + 4096) × 65 536` et des
/// produits par les coefficients (jusqu'à 115 993 pour le bleu) sur un i32, sans
/// contrôle : une luminance ou des chrominances hostiles le font déborder (trouvé
/// par cargo-fuzz, cible egfx_progressif). Panique en debug, couleurs fausses en
/// release.
///
/// Un pixel valide vaut `(composante − 128) × 32`, soit [-4096, 4095] : ±8192
/// en laisse le double, de quoi couvrir les écarts de quantification, et garde
/// chaque calcul de `yuv` sous 1,8 × 10⁹, loin de la limite de l'i32. Une valeur
/// au-delà ne vient que d'un flux hostile ou corrompu, et elle est saturée.
const BORNE_COMPOSANTE: i16 = 8191;

/// La composante telle quelle, ou une copie saturée dans
/// [-`BORNE_COMPOSANTE` - 1, `BORNE_COMPOSANTE`] : la copie ne se paie que sur
/// un flux hostile.
fn composante_bornee(c: &[i16]) -> std::borrow::Cow<'_, [i16]> {
    let dans_la_borne = |v: i16| (-BORNE_COMPOSANTE - 1..=BORNE_COMPOSANTE).contains(&v);
    if c.iter().all(|&v| dans_la_borne(v)) {
        std::borrow::Cow::Borrowed(c)
    } else {
        std::borrow::Cow::Owned(
            c.iter()
                .map(|&v| v.clamp(-BORNE_COMPOSANTE - 1, BORNE_COMPOSANTE))
                .collect(),
        )
    }
}

// FIXME: used for the test suite, we may want to drop it
pub fn ycbcr_to_argb(input: YCbCrBuffer<'_>, output: &mut [u8]) -> io::Result<()> {
    let y = composante_bornee(input.y);
    let cb = composante_bornee(input.cb);
    let cr = composante_bornee(input.cr);
    let len = u32::try_from(output.len()).map_err(io::Error::other)?;
    let width = len / 4;
    let planar = YuvPlanarImage {
        y_plane: &y,
        y_stride: width,
        u_plane: &cb,
        u_stride: width,
        v_plane: &cr,
        v_stride: width,
        width,
        height: 1,
    };
    rdp_yuv444_to_argb(&planar, output, len).map_err(io::Error::other)
}

/// Portage Avash : `yuv` décode RemoteFX pixel par pixel (seul son encodage est
/// vectorisé). Ici, le même calcul se fait par blocs de taille connue, ce que
/// le compilateur vectorise. Les tests le comparent à `yuv`, à l'octet près.
pub fn ycbcr_to_rgba(input: YCbCrBuffer<'_>, output: &mut [u8]) -> io::Result<()> {
    let pixels = output.len() / 4;
    if input.y.len() < pixels || input.cb.len() < pixels || input.cr.len() < pixels {
        return Err(io::Error::other("YCbCr component shorter than the output"));
    }

    let (sortie, _) = output.as_chunks_mut::<4>();
    for (((sortie, y), cb), cr) in sortie
        .chunks_mut(BLOC)
        .zip(input.y.chunks(BLOC))
        .zip(input.cb.chunks(BLOC))
        .zip(input.cr.chunks(BLOC))
    {
        for (((pixel, &y), &cb), &cr) in sortie.iter_mut().zip(y).zip(cb).zip(cr) {
            *pixel = pixel_rgba(y, cb, cr);
        }
    }

    Ok(())
}

/// Pixels convertis d'un coup.
const BLOC: usize = 64;

// Coefficients de `yuv` (rdp_yuv444_to_rgba), en 16.16.
const CR_VERS_R: i32 = 91_915;
const CB_VERS_G: i32 = 22_526;
const CR_VERS_G: i32 = 46_818;
const CB_VERS_B: i32 = 115_992;

#[inline(always)]
fn pixel_rgba(y: i16, cb: i16, cr: i16) -> [u8; 4] {
    let borner = |v: i16| i32::from(v.clamp(-BORNE_COMPOSANTE - 1, BORNE_COMPOSANTE));
    let (y, cb, cr) = ((borner(y) + 4096) << 16, borner(cb), borner(cr));
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "ramené entre 0 et 255 juste avant"
    )]
    let octet = |v: i32| (v >> 21).clamp(0, 255) as u8;
    [
        octet(y + CR_VERS_R * cr),
        octet(y - CR_VERS_G * cr - CB_VERS_G * cb),
        octet(y + CB_VERS_B * cb),
        255,
    ]
}

/// # Panics
///
/// - Panics if `width` > 64.
/// - Panics if `height` > 64.
#[allow(clippy::too_many_arguments)]
pub fn to_64x64_ycbcr_tile(
    input: &[u8],
    width: u32,
    height: u32,
    stride: u32,
    format: PixelFormat,
    y: &mut [i16; 64 * 64],
    cb: &mut [i16; 64 * 64],
    cr: &mut [i16; 64 * 64],
) -> Result<(), YuvError> {
    assert!(width <= 64);
    assert!(height <= 64);

    let y_plane = BufferStoreMut::Borrowed(y);
    let u_plane = BufferStoreMut::Borrowed(cb);
    let v_plane = BufferStoreMut::Borrowed(cr);
    let mut plane = YuvPlanarImageMut {
        y_plane,
        y_stride: 64,
        u_plane,
        u_stride: 64,
        v_plane,
        v_stride: 64,
        width,
        height,
    };

    match format {
        PixelFormat::RgbA32 | PixelFormat::RgbX32 => rdp_rgba_to_yuv444(&mut plane, input, stride),
        PixelFormat::ARgb32 | PixelFormat::XRgb32 => rdp_argb_to_yuv444(&mut plane, input, stride),
        PixelFormat::BgrA32 | PixelFormat::BgrX32 => rdp_bgra_to_yuv444(&mut plane, input, stride),
        PixelFormat::ABgr32 | PixelFormat::XBgr32 => rdp_abgr_to_yuv444(&mut plane, input, stride),
    }
}

/// Convert a 15-bit RDP color (RGB555) to RGB. Input value should be represented in
/// little-endian format.
///
/// Layout: `[0, R4:R0, G4:G0, B4:B0]` -- MSB unused, 5 bits per channel.
pub fn rdp_15bit_to_rgb(color: u16) -> [u8; 3] {
    #[allow(clippy::missing_panics_doc, reason = "unreachable panic (checked integer underflow)")]
    let out = {
        let r = u8::try_from(((((color >> 10) & 0x1f) * 527) + 23) >> 6).expect("max possible value is 255");
        let g = u8::try_from(((((color >> 5) & 0x1f) * 527) + 23) >> 6).expect("max possible value is 255");
        let b = u8::try_from((((color & 0x1f) * 527) + 23) >> 6).expect("max possible value is 255");
        [r, g, b]
    };

    out
}

/// Convert a 16-bit RDP color (RGB565) to RGB. Input value should be represented in
/// little-endian format.
pub fn rdp_16bit_to_rgb(color: u16) -> [u8; 3] {
    #[allow(clippy::missing_panics_doc, reason = "unreachable panic (checked integer underflow)")]
    let out = {
        let r = u8::try_from(((((color >> 11) & 0x1f) * 527) + 23) >> 6).expect("max possible value is 255");
        let g = u8::try_from(((((color >> 5) & 0x3f) * 259) + 33) >> 6).expect("max possible value is 255");
        let b = u8::try_from((((color & 0x1f) * 527) + 23) >> 6).expect("max possible value is 255");
        [r, g, b]
    };

    out
}

#[derive(Debug)]
pub struct YCbCrBuffer<'a> {
    pub y: &'a [i16],
    pub cb: &'a [i16],
    pub cr: &'a [i16],
}

impl Iterator for YCbCrBuffer<'_> {
    type Item = YCbCr;

    fn next(&mut self) -> Option<Self::Item> {
        if !self.y.is_empty() && !self.cb.is_empty() && !self.cr.is_empty() {
            let y = self.y[0];
            let cb = self.cb[0];
            let cr = self.cr[0];

            self.y = &self.y[1..];
            self.cb = &self.cb[1..];
            self.cr = &self.cr[1..];

            Some(YCbCr { y, cb, cr })
        } else {
            None
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct YCbCr {
    pub y: i16,
    pub cb: i16,
    pub cr: i16,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

#[cfg(test)]
mod tests_luminance_hostile {
    use yuv::rdp_yuv444_to_rgba;

    use super::*;

    /// Trouvé par cargo-fuzz (cible egfx_progressif) : `yuv` calcule `y + 4096` sur
    /// un i16, et une luminance hostile au-delà de 28 671 débordait (panique en debug,
    /// couleurs fausses en release).
    #[test]
    fn une_luminance_hostile_ne_fait_pas_paniquer_la_conversion() {
        let y = [i16::MAX; 4];
        let c = [0i16; 4];
        let mut sortie = [0u8; 16];
        ycbcr_to_rgba(YCbCrBuffer { y: &y, cb: &c, cr: &c }, &mut sortie).expect("conversion");
        assert_eq!(&sortie[..3], &[255, 255, 255], "luminance saturée : blanc");
        let mut argb = [0u8; 16];
        ycbcr_to_argb(YCbCrBuffer { y: &y, cb: &c, cr: &c }, &mut argb).expect("conversion");
    }

    /// Trouvé par cargo-fuzz (même cible) : borner la seule luminance ne suffit pas.
    /// `yuv` calcule ensuite `(y + 4096) × 65536 − 46 819 × cr − 22 526 × cb` sur un
    /// i32 ; une luminance juste sous l'ancienne borne et des chrominances extrêmes le
    /// font déborder (ligne du vert, panique en debug).
    #[test]
    fn des_chrominances_hostiles_ne_font_pas_paniquer_la_conversion() {
        for (y, c) in [
            (28_671, i16::MIN),
            (28_671, i16::MAX),
            (i16::MIN, i16::MAX),
            (i16::MAX, i16::MIN),
            (i16::MAX, i16::MAX),
            (i16::MIN, i16::MIN),
        ] {
            let y = [y; 4];
            let c = [c; 4];
            let mut sortie = [0u8; 16];
            ycbcr_to_rgba(YCbCrBuffer { y: &y, cb: &c, cr: &c }, &mut sortie).expect("conversion");
            let mut argb = [0u8; 16];
            ycbcr_to_argb(YCbCrBuffer { y: &y, cb: &c, cr: &c }, &mut argb).expect("conversion");
        }
    }

    #[test]
    fn une_luminance_valide_n_est_pas_touchee() {
        let y: Vec<i16> = (0..64).map(|i| i * 40 - 1200).collect();
        let c: Vec<i16> = (0..64).map(|i| i * 3 - 90).collect();
        assert!(matches!(composante_bornee(&y), std::borrow::Cow::Borrowed(_)));
        assert!(matches!(composante_bornee(&c), std::borrow::Cow::Borrowed(_)));
        let mut sortie = vec![0u8; 256];
        ycbcr_to_rgba(YCbCrBuffer { y: &y, cb: &c, cr: &c }, &mut sortie).expect("conversion");
        let planar = YuvPlanarImage {
            y_plane: &y,
            y_stride: 64,
            u_plane: &c,
            u_stride: 64,
            v_plane: &c,
            v_stride: 64,
            width: 64,
            height: 1,
        };
        let mut attendu = vec![0u8; 256];
        rdp_yuv444_to_rgba(&planar, &mut attendu, 256).expect("référence");
        assert_eq!(sortie, attendu);
    }

    /// Le calcul par blocs rend les octets exacts de `yuv` : chaque composante sur
    /// toute son étendue admise contre les valeurs clés des deux autres, puis un
    /// tirage sur les trois à la fois, valeurs hors borne comprises.
    #[test]
    fn la_conversion_par_blocs_rend_les_octets_de_yuv() {
        fn comparer(y: &[i16], cb: &[i16], cr: &[i16]) {
            let largeur = u32::try_from(y.len()).expect("largeur");
            let mut obtenu = vec![0u8; y.len() * 4];
            ycbcr_to_rgba(YCbCrBuffer { y, cb, cr }, &mut obtenu).expect("conversion");
            // `yuv` ne supporte pas les valeurs hors borne : saturées d'abord.
            let (y, cb, cr) = (composante_bornee(y), composante_bornee(cb), composante_bornee(cr));
            let planar = YuvPlanarImage {
                y_plane: &y,
                y_stride: largeur,
                u_plane: &cb,
                u_stride: largeur,
                v_plane: &cr,
                v_stride: largeur,
                width: largeur,
                height: 1,
            };
            let mut attendu = vec![0u8; y.len() * 4];
            rdp_yuv444_to_rgba(&planar, &mut attendu, largeur * 4).expect("référence");
            assert!(obtenu == attendu, "octets différents de ceux de yuv");
        }

        let etendue: Vec<i16> = (-BORNE_COMPOSANTE - 1..=BORNE_COMPOSANTE).collect();
        for a in [-8192, -4096, -1, 0, 1, 1777, 4095, 8191] {
            for b in [-8192, -4096, -1, 0, 1, 1777, 4095, 8191] {
                let (a, b) = (vec![a; etendue.len()], vec![b; etendue.len()]);
                comparer(&etendue, &a, &b);
                comparer(&a, &etendue, &b);
                comparer(&a, &b, &etendue);
            }
        }

        let mut graine = 0x1357_9BDF_0246_8ACE_u64;
        for tour in 0..200 {
            let plans: [Vec<i16>; 3] = std::array::from_fn(|_| {
                (0..4099)
                    .map(|_| {
                        graine ^= graine >> 12;
                        graine ^= graine << 25;
                        graine ^= graine >> 27;
                        let o = graine.wrapping_mul(0x2545_F491_4F6C_DD1D).to_le_bytes();
                        i16::from_le_bytes([o[6], o[7]]) >> (tour % 4)
                    })
                    .collect()
            });
            comparer(&plans[0], &plans[1], &plans[2]);
        }
    }

    /// Une composante trop courte est refusée, au lieu de laisser des pixels de
    /// la tuile d'avant à l'écran.
    #[test]
    fn une_composante_trop_courte_est_refusee() {
        let (y, c) = ([0i16; 8], [0i16; 7]);
        let mut sortie = [0u8; 32];
        assert!(ycbcr_to_rgba(YCbCrBuffer { y: &y, cb: &c, cr: &y }, &mut sortie).is_err());
        assert!(ycbcr_to_rgba(YCbCrBuffer { y: &c, cb: &y, cr: &y }, &mut sortie).is_err());
        assert!(ycbcr_to_rgba(YCbCrBuffer { y: &y, cb: &y, cr: &c }, &mut sortie).is_err());
    }
}
