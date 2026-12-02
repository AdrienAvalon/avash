//! Le texte d'un presse-papiers VNC (`ServerCutText`) tel que le serveur
//! l'envoie, lu par `vnc::presse_papiers` (#191) : UTF-8 quand les octets en
//! sont et portent au moins une séquence multi-octets, Latin-1 sinon. Puis le
//! chemin inverse, celui d'un `ClientCutText`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use vnc::presse_papiers::{decoder_texte_coupe, encoder_texte_coupe};

fuzz_target!(|octets: &[u8]| {
    let (texte, utf8) = decoder_texte_coupe(octets);
    // UTF-8 seulement s'il y a des octets hors ASCII et qu'ils en forment.
    assert_eq!(utf8, !octets.is_ascii() && std::str::from_utf8(octets).is_ok());
    // Un caractère par octet en Latin-1, jamais plus d'octets en UTF-8.
    if utf8 {
        assert_eq!(texte.len(), octets.len());
    } else {
        assert_eq!(texte.chars().count(), octets.len());
    }
    // Aller-retour : réécrit dans son codage, le texte redonne ses octets.
    assert_eq!(encoder_texte_coupe(&texte, utf8), octets);
    // Vers un serveur Latin-1, un octet par caractère, toujours.
    assert_eq!(encoder_texte_coupe(&texte, false).len(), texte.chars().count());
});
