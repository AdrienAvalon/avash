//! Fuzzing par mutation déterministe de l'assemblage propre au sidecar, piloté
//! depuis l'EXTÉRIEUR du crate par sa bibliothèque `avash_rdp`.
//!
//! Couvre le cadrage EGFX (`egfx::decouper` puis `Egfx::traiter`) et la
//! correspondance de motifs RDPDR (`disque::correspond`). Garde rapide et
//! déterministe, que les cibles `fuzz/` guidées par la couverture prolongent.

// L'aide `encadrer` construit ses segments par `unwrap`, que
// `allow-unwrap-in-tests` ne couvre pas hors d'une fonction `#[test]`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use avash_rdp::disque::correspond;
use avash_rdp::egfx::{decouper, Egfx, Pdu};

/// Encadre une commande EGFX dans un en-tête filaire (id, réservé, longueur
/// totale) tel que `decouper` l'attend, pour reconstituer un vrai segment.
fn encadrer(id: u16, charge: &[u8]) -> Vec<u8> {
    let total = u32::try_from(charge.len() + 8).unwrap();
    let mut o = Vec::with_capacity(charge.len() + 8);
    o.extend_from_slice(&id.to_le_bytes());
    o.extend_from_slice(&[0, 0]); // réservé
    o.extend_from_slice(&total.to_le_bytes());
    o.extend_from_slice(charge);
    o
}

/// Plafond des octets publiés par segment (`OCTETS_PUBLIES_MAX` d'egfx.rs).
const OCTETS_PUBLIES_MAX: usize = 64 * 1024 * 1024;

/// Un segment de départ dont CHAQUE commande est vivante : elle passe les
/// gardes de `traiter` et peint quelque chose sur la surface 1 (64 × 64).
fn graine_vivante() -> Vec<u8> {
    let mut g = Vec::new();
    // WireToSurface1, non compressé (codec 0), 4 × 4 en (0, 0), 64 octets.
    let mut w = vec![1, 0, 0x00, 0x00, 0x20, 0, 0, 0, 0, 4, 0, 4, 0];
    w.extend_from_slice(&64u32.to_le_bytes());
    w.extend_from_slice(&[0x7F; 64]);
    g.extend_from_slice(&encadrer(0x0001, &w));
    // SolidFill : surface 1, une couleur, un rectangle 8 × 8 en (8, 8).
    g.extend_from_slice(&encadrer(
        0x0004,
        &[1, 0, 0x10, 0x20, 0x30, 0, 1, 0, 8, 0, 8, 0, 16, 0, 16, 0],
    ));
    // SurfaceToSurface : (0, 0)-(8, 8) de la surface 1 vers (16, 16).
    g.extend_from_slice(&encadrer(
        0x0005,
        &[1, 0, 1, 0, 0, 0, 0, 0, 8, 0, 8, 0, 1, 0, 16, 0, 16, 0],
    ));
    // SurfaceToCache : (0, 0)-(8, 8) de la surface 1 dans l'emplacement 3.
    let mut c = vec![1, 0];
    c.extend_from_slice(&[0xAB; 8]); // clé de cache
    c.extend_from_slice(&[3, 0, 0, 0, 0, 0, 8, 0, 8, 0]);
    g.extend_from_slice(&encadrer(0x0006, &c));
    // CacheToSurface : emplacement 3 vers la surface 1, en (32, 32).
    g.extend_from_slice(&encadrer(0x0007, &[3, 0, 1, 0, 1, 0, 32, 0, 32, 0]));
    g
}

/// Rejoue `flux` et rend ce qui a été publié : nombre de trames et octets.
fn rejouer(e: &mut Egfx, file: &avash_rdp::egfx::FilePartagee, flux: &[u8]) -> (usize, usize) {
    for pdu in decouper(flux) {
        e.traiter(&pdu);
    }
    let mut sortie = file.lock().unwrap();
    let trames = sortie.trames.len();
    let octets = sortie.trames.drain(..).map(|t| t.pixels.len()).sum();
    (trames, octets)
}

#[test]
fn un_flux_egfx_hostile_ne_fait_pas_paniquer_le_traitement() {
    // Une surface 64 × 64 créée en tête, comme la cible `fuzz/` :
    // `data → decouper → traiter`. Les côtés, codecs, rectangles et
    // longueurs venant tous du réseau, aucune mutation ne doit paniquer, ni
    // faire publier plus que le budget d'un segment (les gardes
    // octets_surfaces / octets_publies / SURFACES_MAX doivent tenir).
    let (mut e, _canal, file) = Egfx::nouveau();
    // CreateSurface(id = 1, 64 × 64, format 0x21).
    e.traiter(&Pdu {
        id: 0x0009,
        charge: &[1, 0, 64, 0, 64, 0, 0x21],
    });
    let graine = graine_vivante();

    // Contrôle positif : la graine intacte peint par ses cinq commandes. Une
    // graine que les gardes rejettent d'emblée ne prouverait rien.
    let (trames, _) = rejouer(&mut e, &file, &graine);
    assert!(
        trames >= 4,
        "la graine non mutée ne produit que {trames} trames"
    );

    let mut etat = 0x2545_1623u32;
    let mut prochain = || {
        // Générateur xorshift : reproductible, sans dépendance.
        etat ^= etat << 13;
        etat ^= etat >> 17;
        etat ^= etat << 5;
        etat
    };

    for _ in 0..2000 {
        let mut flux = graine.clone();
        // Deux à cinq octets retournés par tour, à des positions tirées.
        let n = 2 + (prochain() as usize % 4);
        for _ in 0..n {
            if flux.is_empty() {
                break;
            }
            let pos = prochain() as usize % flux.len();
            flux[pos] ^= (prochain() & 0xFF) as u8;
        }
        let (_, octets) = rejouer(&mut e, &file, &flux);
        // `traiter` sans `process` ne remet pas le budget à zéro : il borne
        // tout ce tour, pas seulement un segment.
        assert!(
            octets <= OCTETS_PUBLIES_MAX,
            "{octets} octets publiés en un tour"
        );
    }
}

#[test]
fn un_motif_rdpdr_multi_etoiles_ne_fige_pas_l_appelant_externe() {
    // Le motif que le serveur envoie pour filtrer une énumération de dossier.
    // `a*a*a*…*b` contre une chaîne de « a » sans « b » est exponentiel pour
    // une récursion sans mémoïsation : que ce test rende la main prouve la
    // terminaison, et le résultat reste correct.
    let motif: String = std::iter::repeat_n("a*", 40)
        .chain(std::iter::once("b"))
        .collect();
    let nom = "a".repeat(200);
    assert!(
        !correspond(&motif, &nom),
        "aucun « b » : pas de correspondance"
    );

    // Contrôle positif : le même motif concorde dès qu'un « b » clôt le nom.
    let nom_ok = format!("{}b", "a".repeat(200));
    assert!(correspond(&motif, &nom_ok));
}
