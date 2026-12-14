//! Bibliothèque du sidecar RDP/VNC : les modules que `main.rs` orchestre,
//! rendus atteignables depuis l'extérieur du crate.
//!
//! Exposer une bibliothèque permet à `tests/` et à `fuzz/` de piloter les
//! parseurs (cadrage EGFX, motifs RDPDR, chemins CLIPRDR, entrées) par leur
//! frontière publique ; `main.rs` n'en est qu'un appelant.

// Mêmes tolérances stylistiques que le binaire, pour les modules de la bibliothèque :
// noms de produits en prose (doc_markdown), fonctions longues de décodage
// (too_many_lines) et coordonnées/RGBA aux noms courts idiomatiques.
#![allow(
    clippy::doc_markdown,
    clippy::too_many_lines,
    clippy::many_single_char_names
)]

pub mod acces_local;
pub mod args;
pub mod cadence;
pub mod capture;
pub mod connexion;
pub mod disque;
pub mod egfx;
pub mod empreintes;
pub mod entrees;
pub mod fichiers;
pub mod magnetoscope;
pub mod presse_papiers;
pub mod progressif;
pub mod reactivation;
pub mod securite_standard;
pub mod session;
pub mod son;
pub mod surface;
pub mod tls_epingle;
pub mod tls_herite;
pub mod traces;
pub mod trames;
pub mod verrou;
pub mod vnc;
pub mod vnc_tls;
