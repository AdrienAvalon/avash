//! Les deux fonctions qui changent un nom dicté par le serveur RDP en chemin
//! du poste : `disque::chemin_du_serveur` (lecteur partagé, un chemin
//! `\dossier\fichier` d'une requête d'entrée-sortie) et
//! `fichiers::chemin_local_annonce` (réception de fichiers, le chemin relatif
//! et le nom d'un descripteur du presse-papiers).
//!
//! Le flux est lu en UTF-8 (avec remplacement) ; un octet NUL sépare le chemin
//! relatif du nom pour la réception, et le tout sert de chemin au lecteur.
#![no_main]

use libfuzzer_sys::fuzz_target;
use std::path::{Component, Path};

/// Un chemin sûr : relatif, fait de composants ordinaires seulement.
fn sous_la_racine(p: &Path) -> bool {
    !p.is_absolute() && p.components().all(|c| matches!(c, Component::Normal(_)))
}

fuzz_target!(|data: &[u8]| {
    let texte = String::from_utf8_lossy(data);
    if let Ok(p) = avash_rdp::disque::chemin_du_serveur(&texte) {
        // `.` désigne la racine partagée elle-même.
        assert!(
            p == Path::new(".") || sous_la_racine(&p),
            "lecteur : {texte:?} donne {p:?}"
        );
        for c in p.components() {
            let c = c.as_os_str().to_string_lossy();
            assert!(!c.contains(':') && !c.contains('\0'), "lecteur : composant {c:?}");
        }
    }
    let (relatif, nom) = match texte.split_once('\0') {
        Some((r, n)) => (Some(r), n),
        None => (None, texte.as_ref()),
    };
    if let Some(p) = avash_rdp::fichiers::chemin_local_annonce(relatif, nom) {
        assert!(sous_la_racine(&p), "réception : {relatif:?} / {nom:?} donne {p:?}");
        assert!(p.components().count() >= 1);
    }
});
