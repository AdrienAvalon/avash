//! Décodage RemoteFX Progressive (MS-RDPEGFX 2.2.4.2).
//!
//! C'est le codec que GNOME Remote Desktop emploie quand le client n'annonce
//! pas H.264, ce qui est notre cas. IronRDP fournit les briques : l'analyse
//! du flux en blocs, le premier passage d'une composante (RLGR1, delta LL3,
//! déquantification) et la conversion YCbCr. Manquait l'assemblage : parcourir
//! les tuiles, faire la transformée en ondelettes inverse, et reporter le tout
//! dans une surface.
//!
//! Les trois formes de tuile sont traitées. GNOME Remote Desktop n'envoie que
//! des tuiles `simple` ; Windows affine ses images par paliers de qualité :
//! une tuile `first` grossière, puis des `upgrade` qui ajoutent des bits de
//! précision aux coefficients déjà reçus. Sans elles, le bureau s'affiche avec
//! des trous exactement là où le serveur comptait revenir.

use anyhow::{Context, Result};

use crate::surface::{Surface, Zone};
use ironrdp::graphics::color_conversion::{ycbcr_to_rgba, YCbCrBuffer};
use ironrdp::graphics::{dwt, dwt_extrapolate, progressive};
use ironrdp::pdu::codecs::rfx::progressive::{
    decode_progressive_stream, ComponentCodecQuant, ProgressiveBlock, ProgressiveRegion,
    ProgressiveTile,
};

/// Côté d'une tuile, en pixels. Fixé par le codec.
const COTE: usize = 64;
const COEFFS: usize = progressive::COEFFICIENTS_PER_COMPONENT;
/// Sous-bandes d'une composante, dans l'ordre du flux : HL1, LH1, HH1, HL2,
/// LH2, HH2, HL3, LH3, HH3, puis LL3.
const NB_BANDES: usize = progressive::NUM_BANDS;
const LL3: usize = NB_BANDES - 1;
/// Bit 0 des drapeaux d'une tuile simple ou `first` : ses coefficients sont
/// un écart à ajouter à ceux déjà gardés (RFX_TILE_DIFFERENCE).
const DRAPEAU_DIFFERENCE: u8 = 0x01;

/// L'état d'une tuile entre deux paliers de qualité.
///
/// Les coefficients sont conservés dans le domaine des fréquences : la
/// transformée en ondelettes inverse les détruirait, or le palier suivant
/// travaille dessus. On la fait donc sur une copie.
pub(crate) struct EtatTuile {
    coefficients: [Vec<i16>; 3],
    signes: [Vec<i8>; 3],
    /// Position de bit atteinte, par composante puis par bande : quantificateur
    /// de base plus quantificateur progressif du dernier palier (le `yBitPos`
    /// de FreeRDP). Le palier suivant apporte exactement la différence.
    positions: [[u8; NB_BANDES]; 3],
}

impl Default for EtatTuile {
    fn default() -> Self {
        Self {
            coefficients: [vec![0; COEFFS], vec![0; COEFFS], vec![0; COEFFS]],
            signes: [vec![0; COEFFS], vec![0; COEFFS], vec![0; COEFFS]],
            positions: [[0; NB_BANDES]; 3],
        }
    }
}

/// Position de bit de chaque bande : base et progressif s'additionnent.
fn positions(base: &ComponentCodecQuant, prog: &ComponentCodecQuant) -> [u8; NB_BANDES] {
    std::array::from_fn(|b| base.for_band(b).saturating_add(prog.for_band(b)))
}

/// Début et nombre de coefficients de chaque bande dans le tampon d'une
/// composante.
fn bandes(extrapoler: bool) -> [(usize, usize); NB_BANDES] {
    if extrapoler {
        dwt_extrapolate::band_layout().map(|b| (b.offset, b.count()))
    } else {
        // Sans extrapolation, les bandes sont carrées : 32², 16² puis 8².
        let mut debut = 0;
        std::array::from_fn(|b| {
            let nombre = match b {
                0..=2 => 1024,
                3..=5 => 256,
                _ => 64,
            };
            debut += nombre;
            (debut - nombre, nombre)
        })
    }
}

/// Bits lus de gauche à droite ; au-delà de la fin, des zéros, comme le
/// `wBitStream` de FreeRDP.
struct LecteurBits<'a> {
    donnees: &'a [u8],
    position: usize,
}

impl<'a> LecteurBits<'a> {
    fn nouveau(donnees: &'a [u8]) -> Self {
        Self {
            donnees,
            position: 0,
        }
    }

    fn bit(&mut self) -> bool {
        let bit = self
            .donnees
            .get(self.position / 8)
            .is_some_and(|o| (o >> (7 - self.position % 8)) & 1 == 1);
        self.position += 1;
        bit
    }

    fn bits(&mut self, nombre: u32) -> u32 {
        (0..nombre).fold(0, |v, _| (v << 1) | u32::from(self.bit()))
    }

    /// Tous les bits du flux ont-ils été lus ?
    fn epuise(&self) -> bool {
        self.position >= self.donnees.len().saturating_mul(8)
    }
}

/// Le décodeur SRL (« simplified run-length ») d'un palier d'affinage :
/// les coefficients encore nuls y reçoivent leur première valeur.
///
/// Port fidèle de `progressive_rfx_srl_read` de FreeRDP, avec son paramètre
/// adaptatif `kp` (8 au départ), ses séries de zéros et son alternance entre
/// encodage des zéros et encodage unaire. Cet état traverse TOUTES les bandes
/// d'une composante : le flux est un seul ruban, pas dix.
struct LecteurSrl<'a> {
    bits: LecteurBits<'a>,
    kp: u32,
    zeros: u32,
    unaire: bool,
}

impl<'a> LecteurSrl<'a> {
    fn nouveau(donnees: &'a [u8]) -> Self {
        Self {
            bits: LecteurBits::nouveau(donnees),
            kp: 8,
            zeros: 0,
            unaire: false,
        }
    }

    /// Valeur du prochain coefficient nul : zéro, ou une grandeur signée sur
    /// `nb_bits` bits.
    ///
    /// Au-delà du flux, les bits lus valent zéro : une série de zéros reste
    /// une série de zéros (c'est ainsi qu'un flux légitime se termine), mais
    /// une grandeur unaire ne s'achève jamais. Elle est refusée dès que le
    /// flux est épuisé : sinon un palier de trente bits ferait tourner la
    /// boucle 2^30 fois pour un seul octet reçu.
    fn lire(&mut self, nb_bits: u32) -> Result<i16> {
        if self.zeros > 0 {
            self.zeros -= 1;
            return Ok(0);
        }
        let k = self.kp / 8;
        if !self.unaire {
            if !self.bits.bit() {
                // Une série d'au moins 2^k zéros : celui-ci, puis les suivants.
                self.zeros = (1u32 << k) - 1;
                self.kp = (self.kp + 4).min(80);
                return Ok(0);
            }
            // Moins de 2^k zéros, comptés sur k bits, puis une valeur.
            self.unaire = true;
            self.zeros = self.bits.bits(k);
            if self.zeros > 0 {
                self.zeros -= 1;
                return Ok(0);
            }
        }
        self.unaire = false;
        let negatif = self.bits.bit();
        self.kp = self.kp.saturating_sub(6);
        let grandeur = if nb_bits == 1 {
            1
        } else {
            // Unaire : autant de zéros que la grandeur dépasse 1, borné par ce
            // que `nb_bits` peut représenter.
            let max = (1u32 << nb_bits) - 1;
            let mut g = 1;
            while g < max {
                anyhow::ensure!(
                    !self.bits.epuise(),
                    "flux SRL épuisé au milieu d'une grandeur"
                );
                if self.bits.bit() {
                    break;
                }
                g += 1;
            }
            g
        };
        let grandeur = i16::try_from(grandeur).unwrap_or(i16::MAX);
        Ok(if negatif { -grandeur } else { grandeur })
    }
}

/// Applique un palier d'affinage à une composante d'une tuile.
///
/// Réécrit d'après `progressive_rfx_upgrade_component` de FreeRDP, la
/// référence : le flux SRL et le flux brut sont chacun un ruban continu sur
/// toutes les bandes, `kp` part de 8, et LL3 est lue en brut. Un décodeur qui
/// repart du début à chaque bande fait lire aux bandes suivantes les bits des
/// précédentes (blocs flous, carrés gris).
///
/// Chaque bande apporte `nb_bits` bits de précision de plus, la différence
/// entre la position de bit du palier précédent et celle-ci ; la valeur lue
/// se place au-dessus du quantificateur de base (`position − 1`). Les
/// coefficients déjà non nuls reçoivent leur grandeur en brut, avec le signe
/// connu ; les nuls passent par le SRL ; LL3 est lue entièrement en brut.
fn affiner(
    srl: &[u8],
    brut: &[u8],
    base: &ComponentCodecQuant,
    prog: &ComponentCodecQuant,
    extrapoler: bool,
    etat: &mut EtatTuile,
    composante: usize,
) -> Result<()> {
    let mut lecteur_srl = LecteurSrl::nouveau(srl);
    let mut lecteur_brut = LecteurBits::nouveau(brut);
    let nouvelles = positions(base, prog);
    let coefficients = &mut etat.coefficients[composante];
    let signes = &mut etat.signes[composante];
    let positions_atteintes = &mut etat.positions[composante];
    for (b, (debut, nombre)) in bandes(extrapoler).into_iter().enumerate() {
        let nb_bits =
            u32::from(positions_atteintes[b].checked_sub(nouvelles[b]).context(
                "palier d'affinage qui recule : moins de précision qu'au palier précédent",
            )?);
        // Les coefficients sont des i16 : un palier n'apporte jamais plus de
        // quinze bits de précision. Au-delà, le flux est forgé.
        anyhow::ensure!(
            nb_bits <= 15,
            "palier d'affinage de {nb_bits} bits, au-delà de la précision d'un coefficient"
        );
        positions_atteintes[b] = nouvelles[b];
        if nb_bits == 0 {
            continue;
        }
        let decalage = u32::from(nouvelles[b].saturating_sub(1));
        let (coefficients, signes) = (
            coefficients
                .get_mut(debut..debut + nombre)
                .context("bande hors du tampon")?,
            signes
                .get_mut(debut..debut + nombre)
                .context("bande hors du tampon")?,
        );
        for (c, s) in coefficients.iter_mut().zip(signes.iter_mut()) {
            let valeur = if b == LL3 || *s > 0 {
                i32::try_from(lecteur_brut.bits(nb_bits)).unwrap_or(i32::MAX)
            } else if *s < 0 {
                -i32::try_from(lecteur_brut.bits(nb_bits)).unwrap_or(i32::MAX)
            } else {
                let v = lecteur_srl.lire(nb_bits)?;
                *s = i8::try_from(v.signum()).unwrap_or(0);
                i32::from(v)
            };
            *c = i16::try_from(i32::from(*c) + (valeur << decalage)).unwrap_or(if valeur < 0 {
                i16::MIN
            } else {
                i16::MAX
            });
        }
    }
    Ok(())
}

/// Nombre de tuiles dont on garde l'état : celui d'une surface au plafond de
/// résolution (8192 / 64 au carré), l'état des tuiles simples compris. Une
/// tuile hors de la surface n'en reçoit aucun, si bien qu'un serveur ne peut
/// faire enfler la mémoire qu'à hauteur de la surface qu'il a déclarée, elle-
/// même bornée à la création. Un écran 8K compte 8160 tuiles.
const TUILES_MAX: usize = (8192 / COTE) * (8192 / COTE);

/// L'état progressif d'UNE surface : les coefficients de ses tuiles, indexés
/// par leur position dans la grille.
///
/// Il vit dans la surface, pas dans le décodeur, comme chez FreeRDP : quand
/// Windows remplace la sienne (après un écran fixe, à chaque
/// redimensionnement), les tuiles de la nouvelle surface n'ont rien à
/// voir avec celles de l'ancienne à la même position. Et il survit à
/// `DeleteEncodingContext` : les tuiles « en différence » du contexte suivant
/// s'ajoutent à ces coefficients-là.
#[derive(Default)]
pub struct Tuiles {
    pub(crate) etats: std::collections::BTreeMap<(u16, u16), EtatTuile>,
}

impl Tuiles {
    /// La scène repart de zéro (`ResetGraphics`) : plus aucune tuile n'a de
    /// suite, ni palier d'affinage ni différence.
    pub fn oublier(&mut self) {
        self.etats.clear();
    }
}

impl std::fmt::Debug for Tuiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Tuiles({} en cours d'affinage)", self.etats.len())
    }
}

/// Tampons de travail, réutilisés d'une tuile à l'autre.
///
/// Un décodage de tuile allouerait sinon 3 × 4096 i16 plus un tampon de
/// sortie à chaque fois, soixante fois par trame en 1024×768.
pub struct Decodeur {
    composantes: [Vec<i16>; 3],
    temp: Vec<i16>,
    tuile: Vec<u8>,
}

impl Default for Decodeur {
    fn default() -> Self {
        Self {
            composantes: [vec![0; COEFFS], vec![0; COEFFS], vec![0; COEFFS]],
            temp: vec![0; COEFFS],
            tuile: vec![0; COTE * COTE * 4],
        }
    }
}

impl std::fmt::Debug for Decodeur {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Decodeur(progressif)")
    }
}

impl Decodeur {
    /// Décode un flux progressif dans `surface` et rend les zones modifiées.
    ///
    /// Le décodage proprement dit est isolé derrière `catch_unwind` : les
    /// bibliothèques sous-jacentes (entropie RLGR, conversion YCbCr) indexent
    /// des tampons d'après des valeurs du serveur, et le fuzzing y a trouvé des
    /// paniques qui feraient tomber tout le processus. Une image illisible doit
    /// rester une image illisible.
    ///
    /// Les tampons manipulés ne sont que des pixels et des coefficients : une
    /// interruption au milieu laisse au pire une tuile à moitié peinte, jamais
    /// un état incohérent.
    ///
    /// `travail` reçoit les pixels décodés et recopiés, tuile par tuile ; passé
    /// `budget`, le décodage s'arrête là et l'appelant abandonne le segment.
    pub fn decoder(
        &mut self,
        flux: &[u8],
        surface: &mut Surface,
        travail: &mut usize,
        budget: usize,
    ) -> Result<Vec<Zone>> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.decoder_interne(flux, surface, travail, budget)
        }))
        .unwrap_or_else(|_| {
            anyhow::bail!("Le décodeur s'est interrompu sur cette image : flux corrompu.")
        })
    }

    fn decoder_interne(
        &mut self,
        flux: &[u8],
        surface: &mut Surface,
        travail: &mut usize,
        budget: usize,
    ) -> Result<Vec<Zone>> {
        let blocs = decode_progressive_stream(flux)
            .map_err(|e| anyhow::anyhow!("{e}"))
            .context("analyse du flux progressif")?;
        let mut zones = Vec::new();
        for bloc in &blocs {
            if let ProgressiveBlock::Region(region) = bloc {
                self.decoder_region(region, surface, &mut zones, travail, budget)?;
            }
        }
        Ok(zones)
    }

    fn decoder_region(
        &mut self,
        region: &ProgressiveRegion<'_>,
        surface: &mut Surface,
        zones: &mut Vec<Zone>,
        travail: &mut usize,
        budget: usize,
    ) -> Result<()> {
        let extrapoler = region.uses_reduce_extrapolate();
        let quant = |i: u8| -> Result<ComponentCodecQuant> {
            region
                .quant_vals
                .get(usize::from(i))
                .copied()
                .context("indice de quantification hors table")
        };
        // Le palier de qualité désigne un jeu de quantificateurs progressifs.
        // Son absence n'est pas une erreur : une tuile simple n'en a pas.
        let palier = |q: u8| -> [ComponentCodecQuant; 3] {
            region
                .quant_prog_vals
                .get(usize::from(q))
                .map_or([ComponentCodecQuant::LOSSLESS; 3], |p| {
                    [p.y_quant, p.cb_quant, p.cr_quant]
                })
        };
        let rects = rectangles_peints(region, surface);

        for tuile in &region.tiles {
            if *travail > budget {
                return Ok(());
            }
            *travail = travail.saturating_add(COEFFS);
            let (x_idx, y_idx) = match tuile {
                ProgressiveTile::Simple(t) => (t.x_idx, t.y_idx),
                ProgressiveTile::First(t) => (t.x_idx, t.y_idx),
                ProgressiveTile::Upgrade(t) => (t.x_idx, t.y_idx),
            };
            match tuile {
                // Une tuile simple est un premier palier sans suite prévue :
                // même chemin, quantificateur progressif sans perte.
                ProgressiveTile::Simple(t) => {
                    let bases = [
                        quant(t.quant_idx_y)?,
                        quant(t.quant_idx_cb)?,
                        quant(t.quant_idx_cr)?,
                    ];
                    self.premier_palier(
                        surface,
                        (x_idx, y_idx),
                        &bases,
                        &[ComponentCodecQuant::LOSSLESS; 3],
                        [t.y_data, t.cb_data, t.cr_data],
                        t.flags & DRAPEAU_DIFFERENCE != 0,
                        extrapoler,
                    )?;
                }
                ProgressiveTile::First(t) => {
                    let bases = [
                        quant(t.quant_idx_y)?,
                        quant(t.quant_idx_cb)?,
                        quant(t.quant_idx_cr)?,
                    ];
                    self.premier_palier(
                        surface,
                        (x_idx, y_idx),
                        &bases,
                        &palier(t.quality),
                        [t.y_data, t.cb_data, t.cr_data],
                        t.flags & DRAPEAU_DIFFERENCE != 0,
                        extrapoler,
                    )?;
                }
                ProgressiveTile::Upgrade(t) => {
                    // Palier suivant : sans le premier, il n'y a rien à affiner.
                    let Some(etat) = surface.tuiles.etats.get_mut(&(x_idx, y_idx)) else {
                        continue;
                    };
                    // Le palier porte ses propres indices de base : FreeRDP
                    // les relit à chaque fois (et s'étonne s'ils changent).
                    let bases = [
                        quant(t.quant_idx_y)?,
                        quant(t.quant_idx_cb)?,
                        quant(t.quant_idx_cr)?,
                    ];
                    let prog = palier(t.quality);
                    let srl = [t.y_srl_data, t.cb_srl_data, t.cr_srl_data];
                    let brut = [t.y_raw_data, t.cb_raw_data, t.cr_raw_data];
                    for n in 0..3 {
                        affiner(srl[n], brut[n], &bases[n], &prog[n], extrapoler, etat, n)
                            .context("palier d'affinage d'une composante")?;
                        self.composantes[n].copy_from_slice(&etat.coefficients[n]);
                    }
                }
            }
            // La transformée détruit les coefficients : elle ne travaille donc
            // que sur la copie de travail, jamais sur l'état conservé.
            for n in 0..3 {
                if extrapoler {
                    dwt_extrapolate::decode(&mut self.composantes[n], &mut self.temp);
                } else {
                    dwt::decode(&mut self.composantes[n], &mut self.temp);
                }
            }
            let [y, cb, cr] = &self.composantes;
            ycbcr_to_rgba(
                YCbCrBuffer {
                    y: &y[..COEFFS],
                    cb: &cb[..COEFFS],
                    cr: &cr[..COEFFS],
                },
                &mut self.tuile,
            )
            .map_err(|e| anyhow::anyhow!("{e}"))
            .context("conversion YCbCr")?;
            let recopies = reporter(&self.tuile, x_idx, y_idx, &rects, surface, zones);
            // Des rectangles qui se recouvrent font recopier la même tuile
            // plusieurs fois ; une fois est déjà comptée avec le décodage.
            *travail = travail.saturating_add(recopies.saturating_sub(COEFFS));
        }
        Ok(())
    }

    /// Premier palier d'une tuile, simple ou `first` : décode les trois
    /// composantes, fixe l'état gardé pour la surface et laisse dans les
    /// tampons de travail les coefficients à transformer.
    ///
    /// Une tuile « en différence » (bit 0 de ses drapeaux, MS-RDPEGFX
    /// 2.2.4.2.1.4.2) ne porte que l'écart avec les coefficients déjà gardés
    /// pour cette position : on l'y ajoute, comme `progressive_rfx_dwt_2d_
    /// decode` de FreeRDP. La prendre pour une image complète rend l'écart lui-
    /// même (carré gris uniforme). Windows en envoie dès qu'il rouvre un
    /// contexte de codec sur une surface qui a déjà servi.
    ///
    /// Les signes gardés sont ceux de l'écart, pas de la somme : c'est ce que
    /// FreeRDP fait, et le palier d'affinage suivant lit ses flux d'après eux.
    #[allow(clippy::too_many_arguments)]
    fn premier_palier(
        &mut self,
        surface: &mut Surface,
        cle: (u16, u16),
        bases: &[ComponentCodecQuant; 3],
        prog: &[ComponentCodecQuant; 3],
        flux: [&[u8]; 3],
        difference: bool,
        extrapoler: bool,
    ) -> Result<()> {
        // Une tuile hors de la surface ne se peint pas (`reporter` l'ignore)
        // et ne mérite pas d'état : ses coordonnées viennent du réseau, et
        // chaque état pèse trente-six kilooctets.
        if usize::from(cle.0) * COTE >= usize::from(surface.largeur)
            || usize::from(cle.1) * COTE >= usize::from(surface.hauteur)
        {
            return Ok(());
        }
        let etats = &mut surface.tuiles.etats;
        if etats.len() >= TUILES_MAX && !etats.contains_key(&cle) {
            anyhow::bail!("Trop de tuiles en cours d'affinage : {} .", etats.len());
        }
        let etat = etats.entry(cle).or_default();
        for n in 0..3 {
            // Le décodeur entropique ne réécrit pas forcément tout le tampon :
            // ce qui n'est pas dans le flux vaut zéro, pas la tuile d'avant.
            self.composantes[n].fill(0);
            progressive::decode_first_pass(
                flux[n],
                &bases[n],
                &prog[n],
                extrapoler,
                &mut self.composantes[n],
                &mut etat.signes[n],
            )
            .map_err(|e| anyhow::anyhow!("{e}"))
            .context("premier palier d'une composante")?;
            if difference {
                for (c, d) in etat.coefficients[n].iter_mut().zip(&self.composantes[n]) {
                    *c = c.saturating_add(*d);
                }
                self.composantes[n].copy_from_slice(&etat.coefficients[n]);
            } else {
                etat.coefficients[n].copy_from_slice(&self.composantes[n]);
            }
            etat.positions[n] = positions(&bases[n], &prog[n]);
        }
        Ok(())
    }
}

/// Au-delà de ce nombre de rectangles dans une région, on n'en garde que la
/// boîte englobante : chaque tuile est confrontée à chaque rectangle, et un
/// serveur peut en annoncer 65 535 pour autant de tuiles.
const RECTS_REGION_MAX: usize = 1024;

/// Les rectangles de la région, rognés sur la surface : seule leur surface est
/// mise à jour (MS-RDPEGFX 2.2.4.2.1.4, et `update_tiles` de FreeRDP). Une
/// tuile qui ne les remplit pas porte, hors d'eux, des coefficients nuls : xrdp
/// n'y encode rien, et YCbCr nul se décode en vert.
fn rectangles_peints(region: &ProgressiveRegion<'_>, surface: &Surface) -> Vec<Zone> {
    let rects: Vec<Zone> = region
        .rects
        .iter()
        .filter_map(|r| {
            Zone {
                x: r.x,
                y: r.y,
                largeur: r.width,
                hauteur: r.height,
            }
            .rognee(surface.largeur, surface.hauteur)
        })
        .collect();
    let rects = dedoublonner(rects);
    if rects.len() <= RECTS_REGION_MAX {
        return rects;
    }
    let x0 = rects.iter().map(|z| z.x).min().unwrap_or(0);
    let y0 = rects.iter().map(|z| z.y).min().unwrap_or(0);
    // Rognées sur la surface : `x + largeur` tient dans un u16.
    let x1 = rects.iter().map(|z| z.x + z.largeur).max().unwrap_or(0);
    let y1 = rects.iter().map(|z| z.y + z.hauteur).max().unwrap_or(0);
    vec![Zone {
        x: x0,
        y: y0,
        largeur: x1 - x0,
        hauteur: y1 - y0,
    }]
}

/// Les rectangles d'une région, chacun une seule fois : un serveur qui répète
/// le même rectangle ferait reporter chaque tuile autant de fois.
fn dedoublonner(mut rects: Vec<Zone>) -> Vec<Zone> {
    rects.sort_unstable_by_key(|z| (z.y, z.x, z.hauteur, z.largeur));
    rects.dedup();
    rects
}

/// Zones peintes retenues pour un flux avant de les fusionner en leur boîte
/// englobante. `publier` (egfx.rs) n'en publie de toute façon que la boîte
/// au-delà de `RECTS_MAX` ; sans cette borne, 65 535 tuiles répétées sur 1024
/// rectangles empileraient des dizaines de millions de zones.
const ZONES_REPORTEES_MAX: usize = 64;

/// Ajoute une zone peinte, en fusionnant tout en une boîte englobante quand la
/// liste atteint [`ZONES_REPORTEES_MAX`].
fn ajouter_zone(zones: &mut Vec<Zone>, z: Zone) {
    if zones.contains(&z) {
        return;
    }
    if zones.len() < ZONES_REPORTEES_MAX {
        zones.push(z);
        return;
    }
    // Zones rognées sur la surface : `x + largeur` tient dans un u16.
    let (mut x0, mut y0) = (z.x, z.y);
    let (mut x1, mut y1) = (z.x + z.largeur, z.y + z.hauteur);
    for p in zones.iter() {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x + p.largeur);
        y1 = y1.max(p.y + p.hauteur);
    }
    zones.clear();
    zones.push(Zone {
        x: x0,
        y: y0,
        largeur: x1 - x0,
        hauteur: y1 - y0,
    });
}

/// Recopie une tuile 64×64 dans la surface, sur sa seule intersection avec les
/// rectangles de la région, et ajoute à `zones` ce qui a été peint. Rend le
/// nombre de pixels recopiés.
///
/// Une surface dont les côtés ne sont pas multiples de 64 reçoit des tuiles qui
/// débordent : les recopier sans rogner écrirait dans la ligne suivante et
/// produirait une image en escalier. Les rectangles, eux, sont déjà rognés sur
/// la surface (`rectangles_peints`).
fn reporter(
    tuile: &[u8],
    x_idx: u16,
    y_idx: u16,
    rects: &[Zone],
    surface: &mut Surface,
    zones: &mut Vec<Zone>,
) -> usize {
    let (Some(x0), Some(y0)) = (
        x_idx.checked_mul(COTE as u16),
        y_idx.checked_mul(COTE as u16),
    ) else {
        return 0;
    };
    let bornes = Zone {
        x: x0,
        y: y0,
        largeur: COTE as u16,
        hauteur: COTE as u16,
    };
    let sl = usize::from(surface.largeur);
    let mut recopies = 0;
    for z in rects.iter().filter_map(|r| r.intersection(bornes)) {
        let (dx, dy) = (usize::from(z.x - x0), usize::from(z.y - y0));
        let largeur = usize::from(z.largeur) * 4;
        for ligne in 0..usize::from(z.hauteur) {
            let src = ((dy + ligne) * COTE + dx) * 4;
            let dst = ((usize::from(z.y) + ligne) * sl + usize::from(z.x)) * 4;
            surface.pixels[dst..dst + largeur].copy_from_slice(&tuile[src..src + largeur]);
        }
        ajouter_zone(zones, z);
        recopies += usize::from(z.largeur) * usize::from(z.hauteur);
    }
    recopies
}

#[cfg(test)]
mod tests {
    use super::{
        affiner, bandes, positions, reporter, ComponentCodecQuant, EtatTuile, LecteurSrl, Surface,
        Zone, COEFFS, COTE, LL3, NB_BANDES,
    };

    /// Quantificateur uniforme : la même valeur sur les dix bandes.
    fn uniforme(v: u8) -> ComponentCodecQuant {
        ComponentCodecQuant {
            ll3: v,
            hl3: v,
            lh3: v,
            hh3: v,
            hl2: v,
            lh2: v,
            hh2: v,
            hl1: v,
            lh1: v,
            hh1: v,
        }
    }

    #[test]
    fn le_lecteur_srl_suit_freerdp() {
        // Déroulé à la main d'après `progressive_rfx_srl_read`, kp = 8 (k = 1) :
        //   « 0 »            une série de 2^1 zéros (celui-ci et le suivant), kp → 12
        //   « 1 » puis « 1 »  moins de deux zéros, en l'occurrence un
        //   « 0 » « 0 0 1 »   signe +, grandeur unaire 3 sur 3 bits, kp → 6 (k = 0)
        //   « 1 » « 1 » « 1 »  aucun zéro, signe −, grandeur 1
        // Soit 0110 0011 11 : 0x63 0xC0.
        let mut l = LecteurSrl::nouveau(&[0x63, 0xC0]);
        let lus: Vec<i16> = (0..5).map(|_| l.lire(3).unwrap()).collect();
        assert_eq!(lus, [0, 0, 0, 3, -1]);
        // Au-delà du flux, des zéros : jamais de lecture hors du tampon.
        assert_eq!(l.lire(3).unwrap(), 0);
    }

    #[test]
    fn les_bandes_d_un_palier_lisent_le_meme_ruban_a_la_suite() {
        // Le flux brut est un ruban continu sur toutes les bandes. Ici HL1
        // (1023 coefficients connus, lus en brut) puis LL3 (81, toujours en
        // brut) reçoivent un bit chacun ; le ruban porte 1023 zéros puis 81 uns.
        // Un décodeur qui repart du début donnerait des zéros à LL3.
        let mut brut = vec![0u8; 127];
        brut.push(0x01);
        brut.extend(std::iter::repeat_n(0xFF, 10));
        let mut etat = EtatTuile::default();
        let (premiere, n_premiere) = bandes(true)[0];
        etat.signes[0][premiere..premiere + n_premiere].fill(1);
        let base = uniforme(6);
        let mut precedent = uniforme(0);
        precedent.hl1 = 1;
        precedent.ll3 = 1;
        etat.positions[0] = positions(&base, &precedent);
        affiner(&[], &brut, &base, &uniforme(0), true, &mut etat, 0).expect("palier lisible");
        let (derniere, n_derniere) = bandes(true)[LL3];
        // Un bit à la position 6 (base + progressif − 1 = 5) vaut 32.
        assert!(etat.coefficients[0][derniere..derniere + n_derniere]
            .iter()
            .all(|&c| c == 32));
        assert!(etat.coefficients[0][..n_premiere].iter().all(|&c| c == 0));
        assert_eq!(etat.positions[0], [6; NB_BANDES]);
    }

    #[test]
    fn un_palier_qui_recule_est_refuse() {
        // Moins de précision qu'au palier précédent n'a pas de sens : FreeRDP
        // refuse la tuile, nous aussi, sans rien lire.
        let base = uniforme(6);
        let mut etat = EtatTuile::default();
        etat.positions[0] = positions(&base, &uniforme(0));
        assert!(affiner(&[], &[], &base, &uniforme(2), true, &mut etat, 0).is_err());
    }

    #[test]
    fn une_tuile_hors_de_la_surface_ne_laisse_aucun_etat() {
        // Les indices de tuile viennent du réseau : sur une surface de 64 × 64,
        // la tuile (5, 0) ne se peint pas et ne doit pas non plus coûter ses
        // trente-six kilooctets d'état, sinon un serveur remplit la mémoire à
        // coups de coordonnées inventées.
        use ironrdp::graphics::progressive::encode_first_pass;
        let base = uniforme(6);
        let mut composante = vec![40i16; COEFFS];
        let mut donnees = vec![0u8; 4 * COEFFS];
        let n = encode_first_pass(&mut composante, &mut donnees, &base, &uniforme(0), true)
            .expect("encodage");
        let flux = &donnees[..n];
        let mut d = super::Decodeur::default();
        let mut s = Surface::nouvelle(64, 64);
        for cle in [(5, 0), (0, 9), (u16::MAX, u16::MAX)] {
            d.premier_palier(
                &mut s,
                cle,
                &[base; 3],
                &[uniforme(0); 3],
                [flux; 3],
                false,
                true,
            )
            .expect("ignorée sans erreur");
        }
        assert!(s.tuiles.etats.is_empty());
        d.premier_palier(
            &mut s,
            (0, 0),
            &[base; 3],
            &[uniforme(0); 3],
            [flux; 3],
            false,
            true,
        )
        .expect("dans la surface");
        assert_eq!(s.tuiles.etats.len(), 1);
    }

    #[test]
    fn une_tuile_en_difference_s_ajoute_aux_coefficients_gardes() {
        // Tuiles `first` en différence après un `DeleteEncodingContext` : prises
        // pour des images complètes, elles rendraient l'écart lui-même.
        use ironrdp::graphics::progressive::encode_first_pass;
        let base = uniforme(6);
        let prog = uniforme(0);
        let mut composante = vec![40i16; COEFFS];
        let mut donnees = vec![0u8; 4 * COEFFS];
        let n = encode_first_pass(&mut composante, &mut donnees, &base, &prog, true)
            .expect("encodage d'une composante unie");
        let flux = &donnees[..n];
        let mut d = super::Decodeur::default();
        let mut s = Surface::nouvelle(64, 64);
        let premier = |d: &mut super::Decodeur, s: &mut Surface, difference: bool| {
            d.premier_palier(
                s,
                (0, 0),
                &[base; 3],
                &[prog; 3],
                [flux; 3],
                difference,
                true,
            )
            .expect("premier palier");
            s.tuiles.etats[&(0, 0)].coefficients[0].clone()
        };
        let seul = premier(&mut d, &mut s, false);
        assert!(seul.iter().any(|&c| c != 0), "la composante n'est pas vide");
        // Une image complète remplace ; une différence s'ajoute.
        assert_eq!(premier(&mut d, &mut s, false), seul);
        let double = premier(&mut d, &mut s, true);
        assert!(double
            .iter()
            .zip(&seul)
            .all(|(&deux, &un)| deux == un.saturating_mul(2)));
        // Et les tampons de travail, ceux que la transformée va lire, portent
        // bien la somme.
        assert_eq!(d.composantes[0], double);
    }

    /// Peint une tuile avec, pour seul rectangle de région, toute la surface.
    fn peindre(tuile: &[u8], x: u16, y: u16, s: &mut Surface) -> Vec<Zone> {
        let tout = Zone {
            x: 0,
            y: 0,
            largeur: s.largeur,
            hauteur: s.hauteur,
        };
        let mut zones = Vec::new();
        reporter(tuile, x, y, &[tout], s, &mut zones);
        zones
    }

    #[test]
    fn une_tuile_de_bord_est_rognee_et_non_debordante() {
        // 100 de large : la deuxième colonne de tuiles n'a que 36 pixels utiles.
        let mut s = Surface::nouvelle(100, 70);
        let tuile = vec![0xABu8; COTE * COTE * 4];
        assert_eq!(
            peindre(&tuile, 1, 0, &mut s),
            [Zone {
                x: 64,
                y: 0,
                largeur: 36,
                hauteur: 64
            }]
        );
        // Le dernier pixel de la première ligne est peint…
        assert_eq!(s.pixels[(99) * 4], 0xAB);
        // …et le premier de la deuxième ligne ne l'est pas par débordement.
        assert_eq!(s.pixels[(100) * 4], 0x00);
    }

    /// Des rectangles qui se recouvrent font recopier la même tuile plusieurs
    /// fois : chaque recopie compte, pas seulement la zone finale.
    #[test]
    fn chaque_recopie_d_une_tuile_est_comptee() {
        let mut s = Surface::nouvelle(64, 64);
        let tuile = vec![0x22u8; COTE * COTE * 4];
        let rect = |hauteur| Zone {
            x: 0,
            y: 0,
            largeur: 64,
            hauteur,
        };
        let rects = [rect(62), rect(63), rect(64)];
        let n = reporter(&tuile, 0, 0, &rects, &mut s, &mut Vec::new());
        assert_eq!(n, 64 * (62 + 63 + 64));
        assert_eq!(reporter(&tuile, 9, 0, &rects, &mut s, &mut Vec::new()), 0);
    }

    #[test]
    fn une_tuile_hors_surface_est_ignoree() {
        // Un serveur qui annonce une tuile au-delà de la surface ne doit pas
        // faire paniquer le client : c'est une entrée venue du réseau.
        let mut s = Surface::nouvelle(64, 64);
        let tuile = vec![0xFFu8; COTE * COTE * 4];
        assert!(peindre(&tuile, 5, 0, &mut s).is_empty());
        assert!(peindre(&tuile, 0, 9, &mut s).is_empty());
        assert!(peindre(&tuile, u16::MAX, u16::MAX, &mut s).is_empty());
        assert!(s.pixels.iter().all(|&o| o == 0));
    }

    #[test]
    fn la_hauteur_est_rognee_comme_la_largeur() {
        let mut s = Surface::nouvelle(64, 70);
        let tuile = vec![0x11u8; COTE * COTE * 4];
        let z = peindre(&tuile, 0, 1, &mut s);
        assert_eq!(z.len(), 1, "tuile dans la surface");
        assert_eq!(z[0].hauteur, 6, "70 - 64 lignes utiles");
        assert_eq!(s.pixels.len(), 64 * 70 * 4);
    }

    /// xrdp 0.10.6 (Fedora 45) : une région de 1010 × 27 porte une ligne de
    /// tuiles de 64 de haut, nulles sous la ligne 27. Peintes en entier, ces
    /// 37 lignes de YCbCr nul recouvraient le bureau d'une bande verte.
    #[test]
    fn une_tuile_ne_peint_que_les_rectangles_de_sa_region() {
        let mut s = Surface::nouvelle(128, 64);
        let mut tuile = vec![0u8; COTE * COTE * 4];
        for (i, px) in tuile.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            // Chaque pixel porte sa ligne : on vérifie aussi le décalage.
            px.copy_from_slice(&[u8::try_from(i / COTE).unwrap(), 1, 2, 3]);
        }
        let rects = [
            Zone {
                x: 0,
                y: 0,
                largeur: 128,
                hauteur: 27,
            },
            Zone {
                x: 10,
                y: 40,
                largeur: 4,
                hauteur: 2,
            },
        ];
        let mut zones = Vec::new();
        reporter(&tuile, 0, 0, &rects, &mut s, &mut zones);
        assert_eq!(
            zones,
            [
                Zone {
                    x: 0,
                    y: 0,
                    largeur: 64,
                    hauteur: 27
                },
                Zone {
                    x: 10,
                    y: 40,
                    largeur: 4,
                    hauteur: 2
                }
            ]
        );
        let px = |x: usize, y: usize| &s.pixels[(y * 128 + x) * 4..][..4];
        assert_eq!(px(63, 26), &[26, 1, 2, 3], "dernière ligne du rectangle");
        assert_eq!(px(0, 27), &[0; 4], "sous le rectangle : intact");
        assert_eq!(px(64, 0), &[0; 4], "hors de la tuile : intact");
        assert_eq!(px(12, 41), &[41, 1, 2, 3], "second rectangle, bon décalage");
        assert_eq!(px(14, 41), &[0; 4]);
    }

    #[test]
    fn un_flux_illisible_rend_une_erreur_et_ne_fait_pas_tomber_le_processus() {
        // Le décodage repose sur des bibliothèques qui indexent des tampons
        // d'après des valeurs du serveur (paniques trouvées par le fuzzing) :
        // sans le filet, un serveur arrêterait le processus et toutes ses sessions.
        let mut d = super::Decodeur::default();
        let mut s = Surface::nouvelle(64, 64);
        for flux in [
            vec![],
            vec![0xFF; 3],
            vec![0xAA; 64],
            (0..512u16).map(|i| (i % 251) as u8).collect(),
        ] {
            // Refusé, ou lu sans rien produire : dans les deux cas l'appel rend
            // la main, et aucun pixel n'est peint à partir de n'importe quoi.
            let zones = d
                .decoder(&flux, &mut s, &mut 0, usize::MAX)
                .unwrap_or_default();
            assert!(zones.is_empty(), "du bruit ne peut pas produire une image");
        }
        assert!(s.pixels.iter().all(|&o| o == 0), "la surface reste intacte");
    }

    /// Un palier de trente bits sur un flux SRL épuisé : la boucle unaire
    /// s'arrête à la fin des données au lieu de tourner 2^30 fois.
    #[test]
    fn un_palier_de_trente_bits_sur_un_flux_epuise_rend_la_main() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // « 1 » : moins de deux zéros ; « 0 » : aucun ; « 0 » : signe + ;
            // puis le flux s'arrête au milieu de la grandeur unaire.
            let mut l = LecteurSrl::nouveau(&[0x80]);
            let lu = format!("{:?}", l.lire(30));
            let _ = tx.send(lu);
        });
        let lu = rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("la lecture SRL a tourné plus d'une seconde");
        assert!(lu.contains("Err"), "flux épuisé non signalé : {lu}");
    }

    /// Un palier qui ajoute plus de quinze bits à une composante (les
    /// coefficients sont des i16) est refusé avant toute lecture.
    #[test]
    fn un_palier_de_plus_de_quinze_bits_est_refuse() {
        let mut etat = EtatTuile::default();
        etat.positions[0] = [30; NB_BANDES];
        let issue = affiner(&[0x80], &[], &uniforme(0), &uniforme(0), true, &mut etat, 0);
        assert!(issue.is_err());
    }

    /// Mille rectangles identiques et des tuiles répétées : la liste des
    /// zones peintes reste bornée.
    #[test]
    fn mille_rectangles_et_des_tuiles_repetees_ne_font_pas_enfler_les_zones() {
        let mut s = Surface::nouvelle(64, 64);
        let tuile = vec![0u8; COTE * COTE * 4];
        let rects = vec![
            Zone {
                x: 0,
                y: 0,
                largeur: 1,
                hauteur: 1,
            };
            1024
        ];
        let rects = super::dedoublonner(rects);
        let mut zones = Vec::new();
        for _ in 0..1000 {
            reporter(&tuile, 0, 0, &rects, &mut s, &mut zones);
        }
        assert!(
            zones.len() <= 16,
            "{} zones pour un seul pixel peint",
            zones.len()
        );
        assert!(zones
            .iter()
            .all(|z| z.x == 0 && z.y == 0 && z.largeur == 1 && z.hauteur == 1));
    }
}
