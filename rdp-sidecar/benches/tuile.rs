//! Micro-banc : le décodage d'une tuile RemoteFX 64×64, étape par étape, sur
//! des tuiles tirées d'un dégradé (une vidéo) et d'un texte (un bureau).
//! Imprime des lignes `BANC {json}` que scripts/banc.mjs récolte.

// Programme de mesure : un décor qui échoue doit s'arrêter net, d'où les
// `expect`, que le lint `expect_used` signalerait.
#![allow(clippy::expect_used)]
use std::hint::black_box;
use std::time::{Duration, Instant};

use ironrdp::graphics::color_conversion::{to_64x64_ycbcr_tile, ycbcr_to_rgba, YCbCrBuffer};
use ironrdp::graphics::image_processing::PixelFormat;
use ironrdp::graphics::{dwt, dwt_extrapolate, quantization, rlgr, subband_reconstruction};
use ironrdp::pdu::codecs::rfx::{EntropyAlgorithm, Quant};

const COTE: usize = 64;
const PIXELS: usize = COTE * COTE;
const PASSES: usize = 20;
const ETAPES: [&str; 5] = ["rlgr", "bandes", "quantification", "ondelettes", "couleurs"];

/// Un dégradé qui change partout, comme la mire du serveur de test.
fn degrade(rang: usize) -> Vec<u8> {
    (0..PIXELS)
        .flat_map(|i| {
            let (x, y) = (i % COTE + rang * 7, i / COTE + rang * 13);
            [(y / 4) as u8, (x / 8 + rang) as u8, (x + y) as u8, 255]
        })
        .collect()
}

/// Des traits sombres sur fond clair : les contours francs d'un texte.
fn texte(rang: usize) -> Vec<u8> {
    (0..PIXELS)
        .flat_map(|i| {
            let (x, y) = (i % COTE, i / COTE);
            let trait_ici = y % 16 < 11 && (x * (3 + rang % 5) + y * (rang % 3)) % 9 < 2;
            let v = if trait_ici { 40 } else { 235 };
            [v, v, v, 255]
        })
        .collect()
}

/// Les trois composantes d'une tuile, encodées comme un serveur le ferait.
fn encoder(pixels: &[u8], quant: &Quant) -> [Vec<u8>; 3] {
    let mut plans = [[0i16; PIXELS]; 3];
    let [y, cb, cr] = &mut plans;
    to_64x64_ycbcr_tile(pixels, 64, 64, 256, PixelFormat::RgbA32, y, cb, cr).expect("conversion");
    let mut temp = [0i16; PIXELS];
    plans.map(|mut plan| {
        dwt::encode(&mut plan, &mut temp);
        quantization::encode(&mut plan, quant);
        subband_reconstruction::encode(&mut plan[4032..]);
        let mut sortie = vec![0u8; PIXELS * 8];
        let taille = rlgr::encode(EntropyAlgorithm::Rlgr3, &plan, &mut sortie).expect("encodage");
        sortie.truncate(taille);
        sortie
    })
}

fn imprimer(cle: &str, temps: &[f64]) {
    let echantillons: Vec<_> = temps.iter().map(|v| format!("{v:.2}")).collect();
    println!(
        r#"BANC {{"cle":"rdp/tuile-{cle}","unite":"µs","sens":"bas","echantillons":[{}]}}"#,
        echantillons.join(",")
    );
}

/// L'inverse extrapolée, celle du RemoteFX progressif de Windows, sur les trois
/// composantes d'une tuile.
fn ondelettes_extrapolees() {
    let mut depart: Vec<i16> = degrade(3)
        .iter()
        .take(PIXELS)
        .map(|&o| i16::from(o) * 16)
        .collect();
    let mut temp = vec![0i16; PIXELS];
    dwt_extrapolate::encode(&mut depart, &mut temp);
    let mut plan = depart.clone();
    let temps: Vec<f64> = (0..PASSES)
        .map(|_| {
            let mut cumul = Duration::ZERO;
            for _ in 0..510 * 3 {
                plan.copy_from_slice(&depart);
                let t = Instant::now();
                dwt_extrapolate::decode(&mut plan, &mut temp);
                cumul += t.elapsed();
                black_box(&plan);
            }
            cumul.as_secs_f64() * 1e6 / 510.0
        })
        .collect();
    imprimer("ondelettes-extrapolees", &temps);
}

fn main() {
    ondelettes_extrapolees();
    let quant = Quant::default();
    for (nom, image) in [
        ("degrade", degrade as fn(usize) -> Vec<u8>),
        ("texte", texte),
    ] {
        let tuiles: Vec<_> = (0..510).map(|i| encoder(&image(i), &quant)).collect();
        let mut temps: [Vec<f64>; 5] = Default::default();
        let mut plans = [[0i16; PIXELS]; 3];
        let mut temp = [0i16; PIXELS];
        let mut rgba = vec![0u8; PIXELS * 4];
        for _ in 0..PASSES {
            let mut cumul = [Duration::ZERO; 5];
            for tuile in &tuiles {
                for (plan, donnees) in plans.iter_mut().zip(tuile) {
                    let t0 = Instant::now();
                    rlgr::decode(EntropyAlgorithm::Rlgr3, donnees, plan).expect("décodage");
                    let t1 = Instant::now();
                    subband_reconstruction::decode(&mut plan[4032..]);
                    let t2 = Instant::now();
                    quantization::decode(plan, &quant);
                    let t3 = Instant::now();
                    dwt::decode(plan, &mut temp);
                    let t4 = Instant::now();
                    for (c, d) in cumul.iter_mut().zip([t1 - t0, t2 - t1, t3 - t2, t4 - t3]) {
                        *c += d;
                    }
                }
                let t = Instant::now();
                let [y, cb, cr] = &plans;
                ycbcr_to_rgba(YCbCrBuffer { y, cb, cr }, &mut rgba).expect("couleurs");
                cumul[4] += t.elapsed();
                black_box(&rgba);
            }
            for (t, c) in temps.iter_mut().zip(cumul) {
                t.push(c.as_secs_f64() * 1e6 / tuiles.len() as f64);
            }
        }
        for (etape, t) in ETAPES.iter().zip(&temps) {
            imprimer(&format!("{nom}-{etape}"), t);
        }
    }
}
