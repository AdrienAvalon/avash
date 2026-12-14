//! La retenue des frappes du journal de session (`journal::retenue`) derrière
//! le repérage des mots de passe tapés (`DetecteurSecrets`), nourris du même
//! entrelacement quelconque de frappes et de sortie, comme le fait l'onglet :
//! chaque frappe est retenue, chaque plage que le détecteur rend est retirée
//! du texte retenu, et seul ce qu'il a fini de juger est libéré.
//!
//! L'entrée a la forme de la cible `journal_secrets_terminal` : une suite de
//! blocs, un octet de contrôle `b` qui dit le sens (`b & 1` : 1 frappes, 0
//! sortie) et la longueur (`b >> 1`, de 0 à 126 ; 127 annonce une longueur
//! sur les deux octets suivants), puis les octets du bloc, lus en UTF-8 avec
//! remplacement.
//!
//! Ce qui doit tenir : aucune panique ; **toute plage rendue par le
//! détecteur est retirée** (ses frappes sont encore retenues quand le verdict
//! tombe : aucune n'est partie avant lui) ; une plage dite non montrée à
//! l'écran en est une que le détecteur a rendue ; les textes libérés portent
//! les rangs dans l'ordre, sans trou ; chaque texte libéré est **l'original,
//! les octets des plages remplacés par le remplissage** et rien d'autre, de
//! la même longueur ; à la fermeture, plus rien n'est retenu ; et la
//! relecture (`rassembler`) rend ces mêmes textes à la place des frappes.
#![no_main]

use avash::journal::retenue::{Retenue, REMPLISSAGE};
use avash::journal::secrets_terminal::{DetecteurSecrets, PlageSecrete};
use avash::journal::Evenement;
use libfuzzer_sys::fuzz_target;

/// Ce que la session a écrit et ce qu'il faut pour le vérifier.
#[derive(Default)]
struct Session {
    detecteur: DetecteurSecrets,
    retenue: Retenue,
    /// Le texte de chaque frappe, tel que tapé, à son rang.
    tapes: Vec<String>,
    /// Les plages rendues par le détecteur.
    plages: Vec<PlageSecrete>,
    /// Les textes libérés, dans l'ordre.
    liberes: Vec<(u64, String)>,
    /// Les événements tels que le journal les écrirait.
    ecrits: Vec<Evenement>,
}

impl Session {
    fn juger(&mut self, plages: Vec<PlageSecrete>, fin: bool) {
        for p in plages {
            let retrait = self.retenue.retirer(&p);
            assert!(retrait.retiree, "plage rendue après ses frappes : {p:?}");
            self.ecrits.push(Evenement::Secret {
                t: 0,
                from_seq: p.from_seq,
                from_byte: p.from_byte,
                to_byte: p.to_byte,
                origin: p.origine,
                removed: true,
                not_shown: retrait.non_montree,
            });
            self.plages.push(p);
        }
        if fin {
            let non_montrees = self.retenue.fin();
            self.verifier_les_non_montrees(&non_montrees);
        }
        let indecis = if fin {
            None
        } else {
            self.detecteur.premier_indecis()
        };
        for e in self.retenue.liberer(indecis) {
            if let Evenement::InText { seq, data } = &e {
                self.liberes.push((*seq, data.clone()));
            }
            self.ecrits.push(e);
        }
    }

    fn verifier_les_non_montrees(&self, non_montrees: &[PlageSecrete]) {
        for p in non_montrees {
            assert!(
                self.plages.contains(p),
                "saisie dite non montrée sans avoir été rendue : {p:?}"
            );
        }
    }

    /// Le texte de chaque frappe, les octets des plages rendues remplacés par
    /// le remplissage : calculé ici octet par octet, sans la retenue.
    fn attendus(&self) -> Vec<Vec<u8>> {
        let mut attendus: Vec<Vec<u8>> = self.tapes.iter().map(|t| t.clone().into_bytes()).collect();
        for p in &self.plages {
            let mut position = 0u64;
            let depuis = usize::try_from(p.from_seq).unwrap();
            for texte in attendus.iter_mut().skip(depuis) {
                for octet in texte.iter_mut() {
                    if (p.from_byte..p.to_byte).contains(&position) {
                        *octet = REMPLISSAGE;
                    }
                    position += 1;
                }
            }
        }
        attendus
    }
}

fuzz_target!(|data: &[u8]| {
    let mut s = Session::default();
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
        let texte = String::from_utf8_lossy(bloc).into_owned();
        if b & 1 == 1 {
            let seq = s.tapes.len() as u64;
            s.ecrits.push(Evenement::InHeld {
                t: 0,
                len: texte.len() as u64,
                paste: false,
            });
            s.retenue.retenir(seq, &texte);
            let plages = s.detecteur.entree(seq, &texte);
            s.tapes.push(texte);
            s.juger(plages, false);
        } else {
            s.ecrits.push(Evenement::Out {
                t: 0,
                data: texte.clone(),
            });
            // La retenue voit la sortie avant le détecteur, comme l'onglet.
            let non_montrees = s.retenue.sortie(&texte);
            s.verifier_les_non_montrees(&non_montrees);
            let plages = s.detecteur.sortie(&texte);
            s.juger(plages, false);
        }
    }
    let plages = s.detecteur.fin();
    s.juger(plages, true);

    assert_eq!(s.retenue.octets(), 0, "des octets restent retenus");
    assert_eq!(s.retenue.evenements(), 0, "des frappes restent retenues");
    assert_eq!(s.liberes.len(), s.tapes.len(), "une frappe n'a pas été libérée");
    let attendus = s.attendus();
    for (rang, (seq, texte)) in s.liberes.iter().enumerate() {
        assert_eq!(*seq, rang as u64, "rangs libérés dans le désordre");
        assert_eq!(
            texte.as_bytes(),
            attendus[rang].as_slice(),
            "le texte libéré n'est pas l'original masqué (frappe {rang})"
        );
    }
    // La relecture remet chaque texte à la place de ses frappes.
    let mut relus = s.ecrits;
    avash::journal::retenue::rassembler(&mut relus);
    let frappes: Vec<&[u8]> = relus
        .iter()
        .filter_map(|e| match e {
            Evenement::In { data, .. } => Some(data.as_bytes()),
            _ => None,
        })
        .collect();
    assert_eq!(frappes.len(), attendus.len());
    for (relue, attendue) in frappes.iter().zip(&attendus) {
        assert_eq!(relue, &attendue.as_slice(), "relecture différente");
    }
});
