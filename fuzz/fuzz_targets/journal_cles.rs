//! Le jeu de clés maîtresses du journal de session : le JSON que garde le
//! trousseau (non authentifié : le trousseau est le coffre, mais une autre
//! application du poste peut y écrire) et le format `AVK1` de `keys.avk` et
//! des exports (venu d'ailleurs à l'import).
//!
//! Argon2id coûte 64 Mio et des dizaines de millisecondes par essai, et ses
//! paramètres ne descendent pas sous ce plancher : le fuzzing passe la
//! dérivation (qui n'est pas notre code) et prend une clé déjà dérivée. Le
//! premier octet choisit le mode :
//! - 0 : le reste est un `AVK1` tel quel (en-tête, bornes des paramètres,
//!   déchiffrement, UTF-8, JSON) ;
//! - 1 : le reste est le JSON du jeu, scellé en un `AVK1` authentique puis
//!   rouvert : le lecteur JSON est atteint derrière le déchiffrement ;
//! - autre : le reste est le JSON du jeu, lu directement.
//!
//! Ce qui doit tenir : aucune panique ; un jeu accepté a une courante qui
//! est dans la liste, des identifiants uniques, et fait l'aller-retour par
//! son propre JSON à l'identique.
#![no_main]

use avash::journal::cles::pour_fuzzing::{jeu_depuis_json, jeu_en_json, ouvrir_avk1, sceller_avk1};
use avash::journal::cles::JeuDeCles;
use libfuzzer_sys::fuzz_target;

const CLE: [u8; 32] = [0xa5; 32];

fn verifier(jeu: &JeuDeCles) {
    assert!(jeu.cle_courante().is_some(), "courante absente du jeu");
    for (i, c) in jeu.cles.iter().enumerate() {
        assert!(
            jeu.cles[..i].iter().all(|d| d.id != c.id),
            "identifiant en double"
        );
    }
    let relu = jeu_depuis_json(&jeu_en_json(jeu)).expect("le JSON écrit ne se relit pas");
    assert_eq!(
        relu.courante, jeu.courante,
        "courante changée à l'aller-retour"
    );
    assert_eq!(
        relu.cles.len(),
        jeu.cles.len(),
        "clés perdues à l'aller-retour"
    );
    for (a, b) in relu.cles.iter().zip(&jeu.cles) {
        assert!(
            a.id == b.id && a.octets() == b.octets(),
            "clé changée à l'aller-retour"
        );
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&mode, reste)) = data.split_first() else {
        return;
    };
    let lu = match mode {
        0 => ouvrir_avk1(reste, &CLE),
        1 => {
            let json = String::from_utf8_lossy(reste);
            let avk = sceller_avk1(&json, &CLE).expect("scellement impossible");
            let lu = ouvrir_avk1(&avk, &CLE);
            // Le scellement authentique ne change pas le verdict du JSON.
            assert_eq!(
                lu.is_ok(),
                jeu_depuis_json(&json).is_ok(),
                "verdict changé par AVK1"
            );
            lu
        }
        _ => jeu_depuis_json(&String::from_utf8_lossy(reste)),
    };
    if let Ok(jeu) = lu {
        verifier(&jeu);
    }
});
