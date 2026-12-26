//! Pseudo-terminal local : un programme du poste lancé dans un terminal.
//!
//! Sous Unix, un pseudo-terminal POSIX dont le programme devient le chef de
//! session ; sous Windows, une pseudo-console (`ConPTY`). Dans les deux cas
//! l'appelant reçoit un lecteur (ce que le programme affiche), un écrivain
//! (ce que l'on tape) et un contrôle (taille, attente de la fin, fermeture).
//!
//! Lecture et écriture sont bloquantes : chacune se sert depuis son propre
//! fil, comme Windows le demande pour une pseudo-console et comme le cœur
//! le fait déjà pour un port série.
//!
//! Le programme se désigne par un chemin absolu, jamais par un nom à
//! chercher : rien de ce qui traîne dans le dossier courant ou dans `PATH`
//! ne peut se glisser à sa place.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::{Controle, Ecrivain, Lecteur};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{Controle, Ecrivain, Lecteur};

#[cfg(any(windows, test))]
mod bloc_environnement;
#[cfg(any(windows, test))]
mod ligne_de_commande;

/// Le programme à lancer.
#[derive(Debug, Clone)]
pub struct Commande {
    /// Chemin absolu du programme.
    pub programme: PathBuf,
    /// Arguments, sans le nom du programme.
    pub arguments: Vec<OsString>,
    /// Variables ajoutées ou remplacées ; le reste vient de l'appelant.
    pub environnement: Vec<(OsString, OsString)>,
    /// Variables retirées de l'environnement hérité.
    pub sans: Vec<OsString>,
    /// Dossier de départ ; celui de l'appelant si absent.
    pub dossier: Option<PathBuf>,
}

impl Commande {
    #[must_use]
    pub fn nouvelle(programme: impl Into<PathBuf>) -> Self {
        Self {
            programme: programme.into(),
            arguments: Vec::new(),
            environnement: Vec::new(),
            sans: Vec::new(),
            dossier: None,
        }
    }
}

/// Taille du terminal, en cellules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Taille {
    colonnes: u16,
    lignes: u16,
}

impl Taille {
    /// Plus grande dimension acceptée : au-delà, ce n'est plus une fenêtre
    /// mais une erreur de calcul, et la pseudo-console de Windows range ses
    /// dimensions dans des entiers signés de 16 bits.
    pub const MAX: u16 = 1000;

    /// Ramène chaque dimension entre 1 et [`Taille::MAX`].
    #[must_use]
    pub fn bornee(colonnes: u32, lignes: u32) -> Self {
        let borne = |n: u32| u16::try_from(n.clamp(1, u32::from(Self::MAX))).unwrap_or(Self::MAX);
        Self {
            colonnes: borne(colonnes),
            lignes: borne(lignes),
        }
    }

    #[must_use]
    pub fn colonnes(self) -> u16 {
        self.colonnes
    }

    #[must_use]
    pub fn lignes(self) -> u16 {
        self.lignes
    }
}

/// Un programme en cours dans son pseudo-terminal.
pub struct Session {
    /// Ce que le programme affiche. Rend 0 quand il n'y a plus rien à lire.
    pub lecteur: Lecteur,
    /// Ce que l'on tape.
    pub ecrivain: Ecrivain,
    pub controle: Controle,
}

/// Lance `commande` dans un pseudo-terminal de la taille donnée.
///
/// # Errors
///
/// Chemin relatif, octet nul dans un argument, pseudo-terminal refusé par le
/// système, ou programme impossible à lancer.
pub fn lancer(commande: &Commande, taille: Taille) -> io::Result<Session> {
    if !commande.programme.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "le programme se désigne par un chemin absolu",
        ));
    }
    #[cfg(unix)]
    {
        unix::lancer(commande, taille)
    }
    #[cfg(windows)]
    {
        windows::lancer(commande, taille)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_taille_est_bornee() {
        let t = Taille::bornee(0, 5_000_000);
        assert_eq!((t.colonnes(), t.lignes()), (1, Taille::MAX));
        let t = Taille::bornee(120, 40);
        assert_eq!((t.colonnes(), t.lignes()), (120, 40));
    }

    #[test]
    fn un_chemin_relatif_est_refuse() {
        let Err(e) = lancer(&Commande::nouvelle("sh"), Taille::bornee(80, 24)) else {
            panic!("un chemin relatif a été accepté");
        };
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
    }
}
