//! Le repérage des mots de passe tapés au terminal (`DetecteurSecrets`),
//! nourri d'un entrelacement quelconque de frappes et de sortie : ce que le
//! serveur renvoie est choisi par lui, ce qui est tapé ou collé par
//! n'importe qui.
//!
//! L'entrée est une suite de blocs. Un octet de contrôle `b` dit le sens
//! (`b & 1` : 1 frappes, 0 sortie) et la longueur (`b >> 1`, de 0 à 126 ;
//! 127 annonce une longueur sur les deux octets suivants, pour les longues
//! lignes et les collages) ; viennent ensuite les octets du bloc, lus en
//! UTF-8 avec remplacement comme le fait l'interface. `fin` clôt la suite.
//!
//! Ce qui doit tenir : aucune panique ; chaque plage rendue tient dans les
//! frappes qu'elle désigne (non vide, dans les événements `in` notés depuis
//! `from_seq`) ; la mémoire retenue entre deux appels reste bornée par une
//! constante et par le **dernier** bloc de frappes (ses lignes attendent leur
//! verdict), jamais par la durée de la session ni par un collage passé.
#![no_main]

use avash::journal::secrets_terminal::{DetecteurSecrets, PlageSecrete};
use libfuzzer_sys::fuzz_target;

/// Les tampons du détecteur : ligne affichée (16 Kio) et ce qu'un CR vient
/// de vider, texte tapé (8 Kio), sortie gardée après une Entrée (4 Kio),
/// chacun avec la marge de capacité d'un `String` qui double. Le dernier bloc
/// de frappes compte pour les lignes closes d'un collage, dont chacune attend
/// son verdict (quelques dizaines d'octets par ligne de deux caractères) ;
/// une fois tranchées, leur place est rendue.
const BORNE_FIXE: usize = 256 * 1024;

fn verifier(plages: &[PlageSecrete], tailles_in: &[(u64, u64)], seq: u64) {
    for p in plages {
        assert!(p.from_seq <= seq, "plage venue du futur");
        assert!(p.from_byte < p.to_byte, "plage vide ou inversée : {p:?}");
        // `to_byte` se compte sur la concaténation des `in` notés depuis
        // `from_seq` (événement compris).
        let depuis: u64 = tailles_in
            .iter()
            .filter(|(s, _)| *s >= p.from_seq)
            .map(|(_, n)| n)
            .sum();
        assert!(
            tailles_in.iter().any(|(s, _)| *s == p.from_seq),
            "plage sur un événement qui n'est pas un in : {p:?}"
        );
        assert!(
            p.to_byte <= depuis,
            "plage hors des frappes : {p:?} > {depuis}"
        );
    }
}

fuzz_target!(|data: &[u8]| {
    let mut d = DetecteurSecrets::new();
    // Numéros d'événements comme ceux du journal : sorties et frappes
    // partagent la numérotation.
    let mut seq = 0u64;
    let mut tailles_in: Vec<(u64, u64)> = Vec::new();
    let mut derniere_entree = 0usize;
    let mut i = 0;
    while i < data.len() {
        let b = data[i];
        i += 1;
        let mut n = usize::from(b >> 1);
        if n == 127 {
            let Some(l) = data.get(i..i + 2) else { break };
            n = usize::from(u16::from_le_bytes([l[0], l[1]]));
            i += 2;
        }
        let bloc = &data[i..(i + n).min(data.len())];
        i += bloc.len();
        let texte = String::from_utf8_lossy(bloc);
        let plages = if b & 1 == 1 {
            derniere_entree = texte.len();
            tailles_in.push((seq, texte.len() as u64));
            d.entree(seq, &texte)
        } else {
            d.sortie(&texte)
        };
        verifier(&plages, &tailles_in, seq);
        seq += 1;
        let retenus = d.octets_retenus();
        assert!(
            retenus <= BORNE_FIXE + 64 * derniere_entree,
            "{retenus} octets retenus (dernier bloc de frappes : {derniere_entree})"
        );
    }
    let plages = d.fin();
    verifier(&plages, &tailles_in, seq);
});
