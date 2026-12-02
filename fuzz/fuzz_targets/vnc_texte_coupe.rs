//! Le texte d'un presse-papiers VNC (`ServerCutText`) tel que le serveur
//! l'envoie, lu par `vnc::presse_papiers` (#191) : UTF-8 quand les octets en
//! sont et portent au moins une séquence multi-octets (ou n'ont pour faute
//! qu'une séquence coupée à la fin, après de l'UTF-8), windows-1252 sinon.
//! Puis le chemin inverse, celui d'un `ClientCutText`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use vnc::presse_papiers::{decoder_texte_coupe, encoder_texte_coupe};

fuzz_target!(|octets: &[u8]| {
    let (texte, utf8) = decoder_texte_coupe(octets);
    let coupe = match std::str::from_utf8(octets) {
        Ok(_) => false,
        Err(e) => e.error_len().is_none() && !octets[..e.valid_up_to()].is_ascii(),
    };
    // UTF-8 exactement dans ces deux cas.
    assert_eq!(utf8, (!octets.is_ascii() && std::str::from_utf8(octets).is_ok()) || coupe);
    if utf8 && !coupe {
        assert_eq!(texte.len(), octets.len());
    } else if !utf8 {
        // Un caractère par octet en windows-1252.
        assert_eq!(texte.chars().count(), octets.len());
    }
    // Aller-retour : réécrit dans son codage, le texte redonne ses octets
    // (sauf la séquence coupée, devenue « � »).
    if !coupe {
        assert_eq!(encoder_texte_coupe(&texte, utf8), octets);
    }
    // Vers le serveur, jamais plus d'octets que l'UTF-8 du texte : la borne
    // vérifiée sur `texte.len()` avant de coder tient toujours.
    assert!(encoder_texte_coupe(&texte, false).len() <= texte.len());
});
