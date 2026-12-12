//! Les commandes que le shell dit avoir lancées (OSC 133 `C` … `D`), et celle
//! de chaque `cmd`.
//!
//! Le modèle borne la sortie d'une étape par des événements : de l'Entrée de
//! la commande à l'Entrée de la suivante. Cela suffit tant qu'on tape une
//! commande après la fin de la précédente. Une commande tapée **en avance**
//! (pendant que la précédente tourne encore) casse les deux bornes :
//!
//! - son Entrée part avant la fin de la précédente, dont la fin de sortie
//!   tombe alors dans la fenêtre de la suivante, où le rendu ne garde que
//!   ce qui suit son `C` : `termine` de `sleep 3; echo termine` disparaîtrait
//!   du document ;
//! - deux commandes d'avance sont lancées coup sur coup, et le shell écrit
//!   leurs deux sorties d'un bloc, dans un seul `out`, avant que leurs `cmd`
//!   ne soient notées : la seconde n'aurait plus de sortie.
//!
//! Avec les marqueurs, on sait mieux : chaque lancement va de son `C` au
//! premier `D`, `A` ou `B` qui le suit, à l'octet près, et chaque `cmd` a le
//! sien. Le modèle s'en sert quand la fenêtre par événements ne tombe pas
//! dessus ([`super::modele`], « Sortie »), et compte les lancements restés
//! sans `cmd` : une commande que le front n'a pas su relever est dite dans le
//! document, plutôt qu'omise en silence.
//!
//! Les marqueurs viennent du serveur : rien ici ne décide de ce qui est
//! secret. Un serveur qui en invente fausse des sorties et un compteur, pas
//! davantage.

use super::super::secrets_terminal::SuiviEcranAlterne;
use super::super::Evenement;

/// Au-delà, un marqueur sans fin n'en est pas un (le contenu d'une chaîne OSC
/// est borné de même par xterm.js).
const MARQUEUR_MAX: usize = 2048;

/// Un marqueur OSC 133 lu en entier dans un `out`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Marque {
    /// La place de son `out` parmi les événements.
    pub ev: usize,
    /// L'octet de l'`out` qui suit sa fin (BEL ou `ESC \`).
    pub fin: usize,
    /// `A`, `B`, `C` ou `D`.
    pub genre: u8,
    /// L'écran alterné était tenu au début de son `out` (tmux, dont le shell
    /// du dedans écrit ses propres marqueurs : le front n'y note rien).
    pub alterne: bool,
}

/// Une commande lancée : de son `C` à sa fin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Lancement {
    pub c: Marque,
    /// Le premier `D`, `A` ou `B` après `c` ; `None` : pas encore finie à la
    /// fin du journal.
    pub fin: Option<Marque>,
}

/// Les marqueurs OSC 133 des `out`, dans l'ordre. Un marqueur coupé entre
/// deux `out` n'est pas vu : la sortie de sa commande reste bornée par les
/// événements.
pub(super) fn marques(evenements: &[Evenement]) -> Vec<Marque> {
    let mut v = Vec::new();
    let mut ecran = SuiviEcranAlterne::default();
    for (ev, e) in evenements.iter().enumerate() {
        let Evenement::Out { data, .. } = e else {
            continue;
        };
        let alterne = ecran.pris();
        ecran.sortie(data);
        let octets = data.as_bytes();
        for (i, motif) in data.match_indices("133;") {
            if !(data[..i].ends_with("\x1b]") || data[..i].ends_with('\u{9d}')) {
                continue;
            }
            let apres = i + motif.len();
            let Some(&genre) = octets.get(apres) else {
                continue;
            };
            if !matches!(genre, b'A'..=b'D') {
                continue;
            }
            if let Some(fin) = fin_de_chaine(octets, apres + 1) {
                v.push(Marque {
                    ev,
                    fin,
                    genre,
                    alterne,
                });
            }
        }
    }
    v
}

/// L'octet qui suit la fin de la chaîne OSC ouverte avant `depuis` : après
/// BEL, `ESC \` ou ST ; sur un ESC d'une autre séquence, qui l'interrompt
/// (comme dans xterm.js et dans le rendu). `None` si la chaîne ne finit pas
/// dans cet `out`.
fn fin_de_chaine(octets: &[u8], depuis: usize) -> Option<usize> {
    let limite = octets.len().min(depuis + MARQUEUR_MAX);
    let mut i = depuis;
    while i < limite {
        match octets[i] {
            0x07 | 0x18 | 0x1a => return Some(i + 1),
            0x1b if octets.get(i + 1) == Some(&b'\\') => return Some(i + 2),
            0x1b => return Some(i),
            // ST sur 8 bits, en UTF-8.
            0xc2 if octets.get(i + 1) == Some(&0x9c) => return Some(i + 2),
            _ => i += 1,
        }
    }
    None
}

/// Les lancements, dans l'ordre. Un `C` dans un lancement ouvert le continue
/// (bash écrit PS0 avant chaque ligne d'un collage de plusieurs lignes) ; une
/// fin sans lancement ouvert est une invite redessinée.
pub(super) fn lancements(marques: &[Marque]) -> Vec<Lancement> {
    let mut v: Vec<Lancement> = Vec::new();
    let mut ouvert = false;
    for &m in marques {
        if m.genre == b'C' {
            if !ouvert {
                v.push(Lancement { c: m, fin: None });
                ouvert = true;
            }
        } else if ouvert {
            if let Some(l) = v.last_mut() {
                l.fin = Some(m);
            }
            ouvert = false;
        }
    }
    v
}

/// Ce qu'il faut savoir d'une `cmd` pour lui trouver son lancement.
#[derive(Debug, Clone, Copy)]
pub(super) struct Reperes {
    /// La place de la `cmd` parmi les événements.
    pub indice: usize,
    /// L'événement de l'Entrée de sa ligne (à défaut, le début de ses
    /// frappes) : son lancement ne peut pas le précéder.
    pub entree: usize,
}

/// Le lancement de chaque `cmd` (son rang dans `lancements`), et ceux qui
/// n'en ont pas.
///
/// Le front note une `cmd` au `C` de sa commande : son lancement est le
/// dernier dont le `C` est écrit avant elle, après l'Entrée de sa ligne. Les
/// `cmd` sont servies de la dernière à la première : quand le shell lance
/// deux commandes tapées en avance dans un même `out`, leurs deux `cmd`
/// suivent ce bloc, et la seconde prend le second lancement, la première le
/// premier. Une `cmd` notée avant son `C` (la première d'une session, lue à
/// son écho quand le front ne sait pas encore que le shell écrit des
/// marqueurs) prend le premier lancement libre qui la suit, avant la `cmd`
/// suivante.
///
/// `ecartees` : l'événement de l'Entrée de chaque ligne tapée précédée d'une
/// espace, dans l'ordre. Un lancement dont le `C` suit une telle Entrée,
/// postérieure ou égale à celle de la `cmd`, peut être celui de la ligne
/// écartée : il n'est donné à cette `cmd` en aucun cas (sa sortie ne doit
/// sortir nulle part ; fermé par défaut, la `cmd` garde alors la sortie de
/// sa fenêtre).
pub(super) fn attribuer(
    lancements: &[Lancement],
    cmds: &[Reperes],
    ecartees: &[usize],
) -> (Vec<Option<usize>>, Vec<bool>) {
    let mut pris = vec![false; lancements.len()];
    let mut v = vec![None; cmds.len()];
    let admis = |r: &Reperes, n: usize| {
        let c = lancements[n].c.ev;
        let premiere = ecartees.partition_point(|&e| e < r.entree);
        ecartees.get(premiere).is_none_or(|&e| e >= c)
    };
    for (k, r) in cmds.iter().enumerate().rev() {
        let avant = lancements.partition_point(|l| l.c.ev < r.indice);
        let libre = (0..avant)
            .rev()
            .take_while(|&n| lancements[n].c.ev >= r.entree)
            .find(|&n| !pris[n] && admis(r, n));
        if let Some(n) = libre {
            pris[n] = true;
            v[k] = Some(n);
        }
    }
    for (k, r) in cmds.iter().enumerate() {
        if v[k].is_some() {
            continue;
        }
        let limite = cmds.get(k + 1).map_or(usize::MAX, |s| s.indice);
        let apres = lancements.partition_point(|l| l.c.ev < r.indice);
        let libre = (apres..lancements.len())
            .take_while(|&n| lancements[n].c.ev < limite)
            .find(|&n| !pris[n] && admis(r, n));
        if let Some(n) = libre {
            pris[n] = true;
            v[k] = Some(n);
        }
    }
    (v, pris)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sortie(data: &str) -> Evenement {
        Evenement::Out {
            t: 0,
            data: data.into(),
        }
    }

    fn frappe(data: &str) -> Evenement {
        Evenement::In {
            t: 0,
            data: data.into(),
            paste: false,
        }
    }

    #[test]
    fn un_lancement_va_de_son_c_a_la_premiere_fin_a_l_octet_pres() {
        let ev = [
            sortie("\x1b]133;D;0\x07$ ls\r\n\x1b]133;C\x07a b\r\n\x1b]133;D;0\x07$ "),
            frappe("x"),
            sortie("x\r\n\x1b]133;C\x1b\\"),
            sortie("suite\r\n\x1b]133;A\x07"),
        ];
        let l = lancements(&marques(&ev));
        assert_eq!(l.len(), 2, "{l:?}");
        // Le premier : tout dans le premier `out`, sa sortie entre ses octets.
        let (c, fin) = (l[0].c, l[0].fin.expect("fin"));
        assert_eq!((c.ev, fin.ev), (0, 0));
        let Evenement::Out { data, .. } = &ev[0] else {
            unreachable!()
        };
        assert!(data[c.fin..fin.fin].starts_with("a b\r\n"), "{data:?}");
        // Le second : ouvert dans un `out` (fini par `ESC \`), clos par `A`
        // dans le suivant.
        assert_eq!((l[1].c.ev, l[1].fin.map(|m| m.ev)), (2, Some(3)));
    }

    #[test]
    fn un_c_dans_un_lancement_ouvert_le_continue() {
        // bash, collage de plusieurs lignes : PS0 avant chacune.
        let ev = [sortie(
            "\x1b]133;C\x07un\r\n\x1b]133;C\x07deux\r\n\x1b]133;D;0\x07",
        )];
        let l = lancements(&marques(&ev));
        assert_eq!(l.len(), 1, "{l:?}");
        assert!(l[0].fin.is_some());
    }

    #[test]
    fn un_marqueur_coupe_ou_d_un_autre_genre_n_est_pas_vu() {
        let ev = [
            sortie("\x1b]133;C"),
            sortie("\x07texte \x1b]133;Z\x07 133;C\x07 \x1b]1337;C\x07"),
        ];
        assert_eq!(marques(&ev), Vec::new());
    }

    #[test]
    fn deux_commandes_lancees_dans_un_meme_bloc_ont_chacune_le_leur() {
        // `sleep 3`, puis `echo trois` et `echo quatre` tapées en avance : le
        // shell écrit tout d'un bloc, les deux `cmd` suivent.
        let ev = [
            sortie("\x1b]133;C\x07"),
            frappe("echo trois\r"),
            frappe("echo quatre\r"),
            sortie(
                "\x1b]133;D;0\x07$ echo trois\r\n\x1b]133;C\x07trois\r\n\x1b]133;D;0\x07$ echo quatre\r\n\x1b]133;C\x07quatre\r\n\x1b]133;D;0\x07$ ",
            ),
        ];
        let l = lancements(&marques(&ev));
        assert_eq!(l.len(), 3);
        let cmds = [
            Reperes {
                indice: 4,
                entree: 1,
            },
            Reperes {
                indice: 5,
                entree: 2,
            },
        ];
        let (v, pris) = attribuer(&l, &cmds, &[]);
        assert_eq!(v, vec![Some(1), Some(2)]);
        // Le `sleep` du début n'a pas de `cmd` ici : il reste libre.
        assert_eq!(pris, vec![false, true, true]);
    }

    #[test]
    fn une_cmd_notee_avant_son_c_prend_le_lancement_qui_la_suit() {
        let ev = [
            frappe("ls\r"),
            sortie("ls\r\n"),
            // La `cmd` est ici (indice 2), son `C` après.
            frappe(""),
            sortie("\x1b]133;C\x07a\r\n\x1b]133;D;0\x07"),
            sortie("\x1b]133;C\x07b\r\n\x1b]133;D;0\x07"),
        ];
        let l = lancements(&marques(&ev));
        let (v, pris) = attribuer(
            &l,
            &[Reperes {
                indice: 2,
                entree: 0,
            }],
            &[],
        );
        assert_eq!(v, vec![Some(0)]);
        assert_eq!(pris, vec![true, false]);
    }
}
