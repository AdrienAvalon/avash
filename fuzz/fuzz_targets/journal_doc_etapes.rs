//! La mise en étapes d'une session relue (`journal::doc::modele::etapes`) :
//! le nettoyage de ce que le serveur a affiché (séquences ANSI, retours
//! chariot, OSC 133), le rejeu du repérage des secrets et le rattachement des
//! frappes, du code et de la sortie à chaque commande. La sortie est choisie
//! par le serveur, les `secret` par un journal qu'on ne relit pas forcément
//! intact (plages inversées, débordantes, hors des `in`).
//!
//! L'entrée est une suite de blocs. Un octet de contrôle `b` dit le genre
//! (`b % 8` : 0 et 7 `out`, 1 `in`, 2 `in` collé, 3 `cmd`, 4 `exit`, 5
//! `marker`, 6 `secret`) et la longueur (`b >> 3`, de 0 à 30 ; 31 annonce une
//! longueur sur les deux octets suivants) ; viennent ensuite les octets du
//! bloc, lus en UTF-8 avec remplacement. Pour un `secret`, ses cinq
//! premiers octets donnent `from_seq`, `from_byte`, `to_byte`, l'origine et
//! `removed` (saisie retirée du journal) ; pour un `exit`, le premier donne
//! le code.
//!
//! Ce qui doit tenir : aucune panique ; une étape par `cmd` et par `marker` ;
//! aucune ligne de sortie ne garde un caractère de contrôle (ESC, CR, LF) ;
//! les plages rendues comprennent toutes celles du journal et toutes celles
//! du rejeu.
#![no_main]

use avash::journal::doc::lecture::{ResumeSession, SessionLue};
use avash::journal::doc::modele::{etapes, plages_recalculees};
use avash::journal::{Etat, Evenement, OrigineSecret};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut evenements = Vec::new();
    let mut attendues = 0usize;
    let mut i = 0;
    let mut t = 0u64;
    while i < data.len() {
        let b = data[i];
        i += 1;
        let mut n = usize::from(b >> 3);
        if n == 31 {
            let Some(l) = data.get(i..i + 2) else { break };
            n = usize::from(u16::from_le_bytes([l[0], l[1]]));
            i += 2;
        }
        let bloc = &data[i..(i + n).min(data.len())];
        i += bloc.len();
        t += 1;
        let texte = String::from_utf8_lossy(bloc).into_owned();
        let octet = |k: usize| u64::from(bloc.get(k).copied().unwrap_or(0));
        evenements.push(match b % 8 {
            1 | 2 => Evenement::In {
                t,
                data: texte,
                paste: b % 8 == 2,
            },
            3 => {
                attendues += 1;
                Evenement::Cmd {
                    t,
                    line: texte,
                    cwd: None,
                }
            }
            4 => Evenement::Exit {
                t,
                code: i32::from(bloc.first().copied().unwrap_or(0)),
            },
            5 => {
                attendues += 1;
                Evenement::Marker {
                    t,
                    ts: String::new(),
                    title: texte,
                }
            }
            6 => Evenement::Secret {
                t,
                from_seq: octet(0),
                from_byte: octet(1),
                to_byte: octet(2),
                origin: match octet(3) % 3 {
                    0 => OrigineSecret::NoEcho,
                    1 => OrigineSecret::Prompt,
                    _ => OrigineSecret::Injected,
                },
                // Une saisie dite retirée du journal, sur n'importe quels
                // octets : le modèle n'en tire alors aucun texte.
                removed: octet(4) % 2 == 1,
                not_shown: false,
            },
            _ => Evenement::Out { t, data: texte },
        });
    }
    let session = SessionLue {
        resume: ResumeSession {
            id: String::new(),
            ouverture: std::time::SystemTime::UNIX_EPOCH,
            fin: None,
            protocole: "ssh".into(),
            hote: "h".into(),
            utilisateur: "u".into(),
            alias: String::new(),
            decalage_min: None,
            etat: Etat::Intacte,
            en_cours: false,
        },
        evenements,
    };
    let s = etapes(&session);
    assert_eq!(s.etapes.len(), attendues, "une étape par cmd et par marker");
    for e in &s.etapes {
        for l in &e.sortie {
            assert!(
                !l.chars().any(char::is_control),
                "caractère de contrôle resté dans {l:?}"
            );
        }
    }
    for p in plages_recalculees(&session.evenements) {
        assert!(
            s.plages_secretes.contains(&p),
            "plage recalculée perdue : {p:?}"
        );
    }
    for e in &session.evenements {
        if let Evenement::Secret {
            from_seq,
            from_byte,
            to_byte,
            ..
        } = e
        {
            assert!(
                s.plages_secretes.iter().any(|p| p.from_seq == *from_seq
                    && p.from_byte == *from_byte
                    && p.to_byte == *to_byte),
                "plage du journal perdue"
            );
        }
    }
});
