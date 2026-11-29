//! Le masquage des secrets dans les sorties des documents de session
//! (`journal::doc::masquage::masquer_sortie`). Une sortie vient du serveur
//! distant, donc de n'importe quoi : lignes énormes, UTF-8 coupé, guillemets
//! jamais fermés, blocs PEM sans fin.
//!
//! Ce qui doit tenir : aucune panique ; autant de lignes en sortie qu'en
//! entrée (le rendu tronque par numéro de ligne) ; une ligne n'enfle pas plus
//! que ne le veut un masque (12 octets) par octet d'entrée.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let texte = String::from_utf8_lossy(data);
    let entree: Vec<String> = texte.split('\n').map(str::to_owned).collect();
    let sortie = avash::journal::doc::masquage::masquer_sortie(&entree);
    assert_eq!(sortie.len(), entree.len(), "nombre de lignes modifié");
    for (e, s) in entree.iter().zip(&sortie) {
        assert!(s.len() <= 12 * e.len() + 12, "ligne démesurée : {} -> {}", e.len(), s.len());
    }
});
