//! Relecture d'un journal de session `.avj` (en-tête, lots chiffrés et
//! chaînés, événements en JSON Lines), sous une clé maîtresse fixe.
//!
//! Le premier octet choisit le mode :
//! - pair : le reste est le fichier tel quel. Le fuzzer ne sait pas forger
//!   une étiquette AES-GCM, ce mode secoue donc l'en-tête, les longueurs de
//!   lot, la troncature et l'altération (graines : un journal authentique de
//!   trois lots, le même tronqué, le même altéré) ;
//! - impair : le reste, coupé aux octets 0xFF (jamais dans un texte UTF-8),
//!   devient autant de lots **authentiques** dont le clair est celui du
//!   fuzzer : c'est alors le lecteur JSON Lines d'un lot et les contrôles de
//!   l'événement `end` qui sont secoués.
//!
//! Ce qui doit tenir : aucune panique ; jamais plus de deux événements par
//! ligne non vide au clair (des frappes retenues restées sans leur texte,
//! `in_held` seul, se relisent en un `in` et un `secret`) ; « intacte »
//! seulement si le dernier événement est `end` ; en mode impair, la relecture n'échoue jamais (en-tête et clé sont
//! bons : tout défaut est un état, pas une erreur).
#![no_main]

use avash::journal::{relire, CleMaitresse, Ecrivain, Etat, Evenement};
use libfuzzer_sys::fuzz_target;
use std::io::Write;
use std::sync::{Arc, Mutex};

/// La clé de toutes les entrées : les graines ont été écrites sous elle.
fn cle() -> CleMaitresse {
    CleMaitresse::nouvelle(*b"avashfuz", [0x5a; 32])
}

/// Un disque en mémoire partagé avec l'écrivain.
#[derive(Clone, Default)]
struct Tampon(Arc<Mutex<Vec<u8>>>);

impl Write for Tampon {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Un répertoire propre au processus : libFuzzer appelle la cible en
/// boucle dans un seul processus, un fichier par entrée suffit.
fn bac() -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("avash-fuzz-relire-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn relire_sous(nom: &str, octets: &[u8], lignes_max: usize, authentique: bool) {
    let chemin = bac().join(nom);
    std::fs::write(&chemin, octets).unwrap();
    let r = relire(&chemin, &[cle()]);
    let _ = std::fs::remove_file(&chemin);
    match r {
        Ok(r) => {
            assert!(
                r.evenements.len() <= 2 * lignes_max,
                "plus de deux événements par ligne"
            );
            if r.etat == Etat::Intacte {
                assert!(
                    matches!(r.evenements.last(), Some(Evenement::End { .. })),
                    "intacte sans end final"
                );
            }
        }
        Err(e) => assert!(!authentique, "en-tête authentique refusé : {e:#}"),
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&mode, reste)) = data.split_first() else {
        return;
    };
    if mode % 2 == 0 {
        // Le nom porte l'identifiant de session de l'en-tête (octets 78 à 94),
        // comme l'aurait nommé l'écrivain : sans quoi tout fichier, graines
        // comprises, s'arrêterait à la comparaison du nom.
        let nom = match reste.get(78..94) {
            Some(id) => format!("20300101-000000-{}.avj", data_encoding_hex(id)),
            None => "20300101-000000-court.avj".to_owned(),
        };
        // Le clair d'un lot est au plus aussi long que son chiffré, et un
        // événement fait au moins deux octets (`{}` refusé, ligne comprise) :
        // la moitié du fichier borne largement ce qui peut en sortir.
        relire_sous(&nom, reste, reste.len() / 2, false);
        return;
    }
    let tampon = Tampon::default();
    let mut e = Ecrivain::creer(
        std::path::Path::new("/nulle-part"),
        &cle(),
        std::time::SystemTime::UNIX_EPOCH,
        Box::new(tampon.clone()),
    )
    .unwrap();
    let mut lignes = 0;
    for lot in reste.split(|&b| b == 0xff) {
        lignes += lot.split(|&b| b == b'\n').filter(|l| !l.is_empty()).count();
        e.ecrire_lot_brut(lot).unwrap();
    }
    let nom = e.chemin().file_name().unwrap().to_str().unwrap().to_owned();
    let octets = tampon.0.lock().unwrap().clone();
    relire_sous(&nom, &octets, lignes, true);
});

/// L'hexadécimal minuscule des noms de fichiers.
fn data_encoding_hex(octets: &[u8]) -> String {
    use std::fmt::Write as _;
    octets.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}
