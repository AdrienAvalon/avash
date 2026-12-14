//! La retenue des frappes : un mot de passe tapé n'est jamais écrit.
//!
//! Le repérage des secrets ([`super::secrets_terminal`]) ne tranche qu'après
//! coup : à l'Entrée, à la frappe suivante, après 4 Kio de sortie ou à la
//! fermeture. Un journal qui écrirait chaque frappe à son arrivée aurait donc
//! déjà le mot de passe sur le disque quand le verdict tombe, et un fichier
//! chiffré et chaîné ne se réécrit pas. Les frappes sont donc **retenues en
//! mémoire** jusqu'à leur verdict, et la sortie, elle, n'attend jamais :
//!
//! 1. à l'arrivée d'une frappe, l'écrivain note `in_held` (heure, longueur,
//!    collage) **à sa place** dans l'ordre des événements, et garde le texte
//!    ici ([`Retenue::retenir`]) ;
//! 2. chaque plage que le détecteur rend est remplacée dans le texte retenu,
//!    octet pour octet, par [`REMPLISSAGE`] ([`Retenue::retirer`]), et notée
//!    par un `secret` qui porte `removed` ;
//! 3. dès que le détecteur n'attend plus rien d'un événement
//!    (`DetecteurSecrets::premier_indecis`), son texte part dans un `in_text`
//!    ([`Retenue::liberer`]).
//!
//! La relecture remet chaque `in_text` à la place de son `in_held`
//! ([`rassembler`]) : les lecteurs retrouvent des `in` dans l'ordre où les
//! frappes ont été tapées, avec les mêmes rangs et les mêmes décalages
//! d'octets qu'avant, et le remplissage là où était la saisie secrète. La
//! longueur d'une saisie retirée reste lisible (les bornes du `secret` la
//! disaient déjà), son texte ne l'est plus, sous aucune forme.
//!
//! # Ce que l'écran a montré
//!
//! Les documents tirés du journal doivent savoir si une saisie secrète a été
//! affichée (une invite qui renvoie l'écho), pour retirer la sortie ou la
//! commande qui la montre ; ils le savaient en cherchant son texte, qui n'est
//! plus là. La question est donc posée ici, juste avant le retrait, texte en
//! main, avec le rendu et les règles du modèle des documents
//! (`doc::modele::saisie_montree`) : l'écran a-t-il montré la saisie dans sa
//! zone d'écho ? Quand il ne l'a pas fait, le `secret` porte `not_shown`.
//! La retenue garde pour cela, à côté des frappes, la sortie reçue depuis
//! (bornée), et quand la zone d'écho n'est pas close au moment du verdict,
//! une copie des frappes de la ligne le temps qu'elle le soit ([`Guet`]) :
//! une ligne affichée après l'Entrée, 4 Kio de sortie au plus. Tout ce qui
//! empêche de juger (saisie qui ne commence pas sa ligne, texte déjà entamé
//! par un autre retrait, sortie trop longue, trop de saisies guettées) laisse
//! le `secret` sans `not_shown` : fermé par défaut.
//!
//! # Ce qui se perd
//!
//! Le texte retenu ne vit qu'en mémoire. Un arrêt brutal d'Avash perd les
//! frappes qui attendaient leur verdict (la ligne en cours de frappe, les
//! lignes validées sans écho depuis la dernière frappe) : leur `in_held`
//! reste seul, et la relecture le rend comme une saisie retirée, de sa
//! longueur ([`rassembler`]). La sortie n'est jamais retenue : celle que la
//! retenue garde pour juger est une copie, l'événement `out` est déjà parti.
//!
//! # Ce que la retenue ne fait pas
//!
//! Elle retire ce que le détecteur désigne, ni plus ni moins. Un secret qu'il
//! ne reconnaît pas (voir ses faux négatifs) est écrit comme une frappe
//! ordinaire, et ce qu'il marque à tort (ses faux positifs) est retiré comme
//! un secret. Un secret que le serveur **affiche** (écho à une invite, `cat`
//! d'un fichier) reste dans la sortie enregistrée.
//!
//! # Journaux d'avant
//!
//! Un journal écrit avant la retenue porte des `in` entiers et des `secret`
//! sans `removed` : [`rassembler`] n'y touche pas, et les lecteurs le lisent
//! comme avant.

use super::doc::modele::saisie_montree;
use super::secrets_terminal::PlageSecrete;
use super::{Evenement, OrigineSecret};
use std::collections::VecDeque;
use zeroize::{Zeroize as _, Zeroizing};

/// L'octet écrit à la place de chaque octet d'une saisie retirée. Un
/// caractère imprimable d'un octet : la longueur et les décalages des `in` ne
/// bougent pas, et un export qui montre les frappes y montre un masque.
pub const REMPLISSAGE: u8 = b'*';

/// Longueur maximale d'un `in_held` à la relecture : celle du plus gros
/// morceau qu'un appelant note d'un coup (64 Kio). Un `in_held` resté sans
/// son texte est rendu par autant d'octets de remplissage ; au-delà, la
/// longueur annoncée n'est pas d'Avash et n'est pas suivie.
pub const LONGUEUR_MAX: usize = 64 * 1024;

/// Sortie gardée à côté des frappes retenues, pour juger si l'écran a montré
/// une saisie (voir [`Retenue::retirer`]) : au-delà, on ne juge plus (fermé
/// par défaut), la sortie elle-même est déjà dans le journal.
const SORTIE_GARDEE_MAX: usize = 64 * 1024;
/// Saisies retirées dont la zone d'écho n'est pas encore close, au plus.
const GUETS_MAX: usize = 8;
/// Sortie reçue par un guet au-delà de laquelle il est jugé même sans retour
/// à la ligne : la borne de recherche de la zone d'écho (4 Kio) est passée.
const GUET_SANS_LIGNE_MAX: usize = 4096;

/// Les frappes d'un événement `in_held`, en attente de leur verdict.
struct Retenu {
    seq: u64,
    texte: Zeroizing<String>,
    /// La sortie reçue après ces frappes et avant les suivantes, bloc par
    /// bloc : la zone d'écho d'une saisie s'arrête au bloc qui clôt sa ligne,
    /// comme à la relecture du journal, où chaque bloc est un `out`.
    sortie: Vec<Zeroizing<String>>,
    /// Un retrait a déjà remplacé une partie de ce texte, ou sa sortie n'a
    /// pas été gardée en entier : il ne dit plus ce que l'écran a pu montrer.
    incomplet: bool,
}

/// Une saisie retirée dont la zone d'écho n'est pas close : les frappes de sa
/// ligne, telles que tapées, et la sortie reçue depuis, gardées en mémoire le
/// temps de savoir si l'écran la montre (une ligne affichée, 4 Kio au plus).
struct Guet {
    plage: PlageSecrete,
    /// La même, comptée depuis le premier `in` de `evenements`.
    locale: PlageSecrete,
    evenements: Vec<Evenement>,
    recus: usize,
}

/// Ce que [`Retenue::retirer`] a fait d'une plage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retrait {
    /// Toute la plage était encore retenue : son texte ne sera pas écrit, le
    /// `secret` peut porter `removed`.
    pub retiree: bool,
    /// L'écran ne l'a pas montrée dans sa zone d'écho, déjà close : le
    /// `secret` peut porter `not_shown`. Faux quand la zone n'est pas close
    /// ([`Retenue::sortie`] le dira plus tard) ou qu'on ne peut pas le dire.
    pub non_montree: bool,
}

/// Les frappes retenues d'une session, dans l'ordre de leur rang.
///
/// Sans entrée-sortie : l'appelant la tient sous le verrou de l'onglet, à côté
/// du détecteur.
#[derive(Default)]
pub struct Retenue {
    frappes: VecDeque<Retenu>,
    octets: usize,
    sortie_gardee: usize,
    /// Le dernier octet des frappes déjà libérées : la saisie qui suit
    /// commence-t-elle une ligne ?
    avant: Option<u8>,
    guets: Vec<Guet>,
}

// Le texte retenu peut être un mot de passe : jamais dans une trace.
impl std::fmt::Debug for Retenue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Retenue")
            .field("evenements", &self.frappes.len())
            .field("octets", &self.octets)
            .field("guets", &self.guets.len())
            .finish_non_exhaustive()
    }
}

impl Retenue {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Les octets de frappes retenus : l'appelant borne ce qu'il confie.
    #[must_use]
    pub fn octets(&self) -> usize {
        self.octets
    }

    /// Le nombre d'événements retenus, que l'appelant borne aussi.
    #[must_use]
    pub fn evenements(&self) -> usize {
        self.frappes.len()
    }

    /// Garde le texte de l'événement de rang `seq`. Les rangs sont confiés
    /// dans l'ordre, sans trou.
    pub fn retenir(&mut self, seq: u64, texte: &str) {
        // Copié dans un tampon de la bonne taille, qui ne grandira pas : le
        // texte n'a jamais d'autre copie que celle-ci, effacée à sa libération.
        self.octets += texte.len();
        self.frappes.push_back(Retenu {
            seq,
            texte: copie_effacee(texte),
            sortie: Vec::new(),
            incomplet: false,
        });
    }

    /// Reçoit un bloc de sortie : gardé à côté des frappes retenues, et
    /// montré aux saisies retirées dont la zone d'écho n'est pas close. Rend
    /// celles que cette sortie permet de dire non montrées : leur `secret` se
    /// note une seconde fois, avec `not_shown`.
    ///
    /// À appeler **avant** de passer le même bloc au détecteur : un verdict
    /// qu'il déclenche se juge avec lui.
    pub fn sortie(&mut self, data: &str) -> Vec<PlageSecrete> {
        if let Some(dernier) = self.frappes.back_mut() {
            if self.sortie_gardee + data.len() <= SORTIE_GARDEE_MAX {
                dernier.sortie.push(copie_effacee(data));
                self.sortie_gardee += data.len();
            } else {
                dernier.incomplet = true;
            }
        }
        let mut non_montrees = Vec::new();
        let saut = data.contains('\n');
        self.guets.retain_mut(|g| {
            g.evenements.push(Evenement::Out {
                t: 0,
                data: data.to_owned(),
            });
            g.recus += data.len();
            // La zone ne se clôt que sur un retour à la ligne, ou se perd
            // passé la borne : inutile de la rejuger à chaque écho.
            if !saut && g.recus < GUET_SANS_LIGNE_MAX {
                return true;
            }
            match saisie_montree(&g.evenements, &g.locale, false) {
                None => true,
                Some(montree) => {
                    if !montree {
                        non_montrees.push(g.plage);
                    }
                    false
                }
            }
        });
        non_montrees
    }

    /// Fermeture de la session : plus aucune sortie ne viendra. Rend les
    /// saisies retirées encore guettées que ce qui a été reçu ne montre pas.
    pub fn fin(&mut self) -> Vec<PlageSecrete> {
        self.guets
            .drain(..)
            .filter(|g| saisie_montree(&g.evenements, &g.locale, true) == Some(false))
            .map(|g| g.plage)
            .collect()
    }

    /// Remplace les octets de `plage` par [`REMPLISSAGE`] dans le texte
    /// retenu, et dit ce qu'il en est ([`Retrait`]).
    ///
    /// Avant de la remplacer, la saisie est jugée texte en main : l'écran
    /// l'a-t-il montrée dans sa zone d'écho (`saisie_montree`, les règles du
    /// modèle des documents) ? Une fois retirée, plus personne ne pourra le
    /// dire, et la génération des documents retirerait par prudence la
    /// commande qui suit chaque mot de passe. Le jugement n'est tenté que
    /// si la saisie commence sa ligne et si tout ce qui la suit est retenu,
    /// intact et de taille raisonnable ; sinon, rien n'est dit (fermé par
    /// défaut). Si sa zone n'est pas close, la saisie est guettée
    /// ([`Retenue::sortie`], [`Retenue::fin`]).
    ///
    /// Une plage dont une partie est déjà partie (ce que la retenue jusqu'au
    /// verdict exclut) n'est pas dite retirée : son `secret` reste une simple
    /// marque, comme dans les journaux d'avant.
    pub fn retirer(&mut self, plage: &PlageSecrete) -> Retrait {
        let rien = Retrait {
            retiree: false,
            non_montree: false,
        };
        let Some(premier) = self.frappes.front().map(|r| r.seq) else {
            return rien;
        };
        // Les décalages de la plage se comptent depuis son premier événement :
        // s'il est déjà parti, rien ne se situe plus.
        let Some(saut) = plage
            .from_seq
            .checked_sub(premier)
            .and_then(|n| usize::try_from(n).ok())
        else {
            return rien;
        };
        let (montree, guet) = self.juger(plage, saut);
        let de = plage.from_byte;
        let jusqu_a = plage.to_byte;
        let mut cumul = 0u64;
        for r in self.frappes.iter_mut().skip(saut) {
            if cumul >= jusqu_a {
                break;
            }
            let avant = cumul;
            cumul += r.texte.len() as u64;
            if cumul <= de {
                continue;
            }
            let debut = usize::try_from(de.saturating_sub(avant)).unwrap_or(usize::MAX);
            let fin = usize::try_from(jusqu_a.min(cumul) - avant).unwrap_or(usize::MAX);
            remplir(&mut r.texte, debut, fin);
            r.incomplet = true;
        }
        // Une plage vide ne retire rien et ne manque de rien.
        let retiree = cumul >= jusqu_a;
        // Seule une saisie retirée en entier est guettée : pour les autres,
        // personne n'attend le verdict, et le texte n'a pas à rester.
        if let (true, Some(guet)) = (retiree, guet) {
            self.guets.push(guet);
        }
        Retrait {
            retiree,
            non_montree: retiree && montree == Some(false),
        }
    }

    /// Juge si l'écran a montré la saisie `plage`, qui commence à la frappe
    /// retenue d'indice `saut`, avant qu'elle ne soit remplacée. `None` :
    /// zone d'écho pas encore close ; le guet rendu avec lui est à poser si
    /// la saisie est retirée. `Some(true)` aussi quand le jugement n'est pas
    /// tenté.
    fn juger(&self, plage: &PlageSecrete, saut: usize) -> (Option<bool>, Option<Guet>) {
        let sans_jugement = (Some(true), None);
        // Un secret injecté par Avash n'a pas de ligne tapée à juger.
        if plage.origine == OrigineSecret::Injected {
            return sans_jugement;
        }
        // La saisie commence sa ligne : sinon ce qui la précède sur la ligne,
        // peut-être déjà parti, change ce que l'écran montre.
        let precedent = match usize::try_from(plage.from_byte) {
            Ok(0) => match saut.checked_sub(1) {
                Some(k) => self
                    .frappes
                    .get(k)
                    .and_then(|r| r.texte.as_bytes().last().copied()),
                None => self.avant,
            },
            Ok(n) => self
                .frappes
                .get(saut)
                .and_then(|r| r.texte.as_bytes().get(n - 1).copied()),
            Err(_) => return sans_jugement,
        };
        if !matches!(precedent, None | Some(b'\r' | b'\n' | 0x03)) {
            return sans_jugement;
        }
        let mut taille = 0usize;
        for r in self.frappes.iter().skip(saut) {
            if r.incomplet {
                return sans_jugement;
            }
            taille += r.texte.len() + r.sortie.iter().map(|s| s.len()).sum::<usize>();
        }
        if taille > LONGUEUR_MAX + SORTIE_GARDEE_MAX {
            return sans_jugement;
        }
        let mut evenements = Vec::new();
        for r in self.frappes.iter().skip(saut) {
            evenements.push(Evenement::In {
                t: 0,
                data: r.texte.as_str().to_owned(),
                paste: false,
            });
            for bloc in &r.sortie {
                evenements.push(Evenement::Out {
                    t: 0,
                    data: bloc.as_str().to_owned(),
                });
            }
        }
        let locale = PlageSecrete {
            from_seq: 0,
            ..*plage
        };
        match saisie_montree(&evenements, &locale, false) {
            None if self.guets.len() >= GUETS_MAX => sans_jugement,
            None => (
                None,
                Some(Guet {
                    plage: *plage,
                    locale,
                    evenements,
                    recus: 0,
                }),
            ),
            verdict => (verdict, None),
        }
    }

    /// Les événements `in_text` des frappes dont le rang précède `indecis`
    /// (toutes, s'il est `None`), dans l'ordre : leur sort est définitif.
    pub fn liberer(&mut self, indecis: Option<u64>) -> Vec<Evenement> {
        let mut liberes = Vec::new();
        while let Some(r) = self.frappes.front() {
            if indecis.is_some_and(|rang| r.seq >= rang) {
                break;
            }
            let Some(r) = self.frappes.pop_front() else {
                break;
            };
            self.octets -= r.texte.len();
            self.sortie_gardee -= r.sortie.iter().map(|s| s.len()).sum::<usize>();
            if let Some(&dernier) = r.texte.as_bytes().last() {
                self.avant = Some(dernier);
            }
            liberes.push(Evenement::InText {
                seq: r.seq,
                // Une copie de plus, à la taille exacte ; celle de la retenue
                // est effacée en partant, celle-ci avec son événement.
                data: r.texte.as_str().to_owned(),
            });
        }
        liberes
    }
}

/// Une copie de `texte` dans un tampon à sa taille, effacé à sa libération.
fn copie_effacee(texte: &str) -> Zeroizing<String> {
    let mut copie = Zeroizing::new(String::with_capacity(texte.len()));
    copie.push_str(texte);
    copie
}

/// Remplace `texte[debut..fin]` par autant d'octets de remplissage. Les
/// bornes sont ramenées dans le texte et écartées jusqu'aux limites de
/// caractères : un caractère entamé part en entier, et la longueur en octets
/// ne change pas.
fn remplir(texte: &mut String, debut: usize, fin: usize) {
    let mut debut = debut.min(texte.len());
    let mut fin = fin.min(texte.len());
    while !texte.is_char_boundary(debut) {
        debut -= 1;
    }
    while !texte.is_char_boundary(fin) {
        fin += 1;
    }
    if debut >= fin {
        return;
    }
    // En place : les octets remplacés sont écrasés, aucune copie du texte ne
    // part au tas (la longueur, donc la capacité, ne change pas).
    let masque = char::from(REMPLISSAGE).to_string().repeat(fin - debut);
    texte.replace_range(debut..fin, &masque);
}

/// Autant d'octets de remplissage que `len` en annonce, au plus
/// [`LONGUEUR_MAX`].
fn remplissage(len: u64) -> String {
    let n = usize::try_from(len).map_or(LONGUEUR_MAX, |n| n.min(LONGUEUR_MAX));
    String::from_utf8(vec![REMPLISSAGE; n]).unwrap_or_default()
}

/// Remet les frappes d'une session relue dans la forme que les lecteurs
/// connaissent : chaque `in_held` devient un `in` à la même place, avec le
/// texte de son `in_text` (qui disparaît de la liste). Les rangs des `in` et
/// les décalages des `secret` ne bougent pas.
///
/// Un `in_held` sans `in_text` (session coupée avant le verdict, événement
/// perdu, texte d'une longueur qui ne concorde pas) devient un `in` fait de
/// remplissage, suivi d'un `secret` `removed` qui le couvre : ce qui a été
/// tapé là est inconnu, et les documents le traitent comme une saisie
/// retirée (fermé par défaut). Un `in_text` sans `in_held` à son rang est
/// écarté.
///
/// Sans `in_held` ni `in_text` (journal d'avant la retenue, index), la liste
/// n'est pas touchée.
pub fn rassembler(evenements: &mut Vec<Evenement>) {
    if !evenements
        .iter()
        .any(|e| matches!(e, Evenement::InHeld { .. } | Evenement::InText { .. }))
    {
        return;
    }
    // La place de chaque `in` et `in_held`, à son rang.
    let places: Vec<usize> = evenements
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, Evenement::In { .. } | Evenement::InHeld { .. }))
        .map(|(i, _)| i)
        .collect();
    // Le texte de chaque `in_held` : pris de son `in_text`, qui reste vide.
    for i in 0..evenements.len() {
        let Evenement::InText { seq, data } = &mut evenements[i] else {
            continue;
        };
        let Some(&place) = usize::try_from(*seq).ok().and_then(|s| places.get(s)) else {
            continue;
        };
        let mut texte = std::mem::take(data);
        let cible = &mut evenements[place];
        match cible {
            Evenement::InHeld { t, len, paste } if *len == texte.len() as u64 => {
                *cible = Evenement::In {
                    t: *t,
                    data: texte,
                    paste: *paste,
                };
            }
            // Pas de retenue à ce rang, ou une longueur qui ne concorde pas :
            // le texte est écarté, effacé.
            _ => texte.zeroize(),
        }
    }
    let anciens = std::mem::take(evenements);
    evenements.reserve(anciens.len());
    let mut rang = 0u64;
    for e in anciens {
        match &e {
            Evenement::InText { .. } => {}
            Evenement::InHeld { t, len, paste } => {
                let data = remplissage(*len);
                let to_byte = data.len() as u64;
                evenements.push(Evenement::In {
                    t: *t,
                    data,
                    paste: *paste,
                });
                evenements.push(Evenement::Secret {
                    t: *t,
                    from_seq: rang,
                    from_byte: 0,
                    to_byte,
                    origin: OrigineSecret::NoEcho,
                    removed: true,
                    not_shown: false,
                });
                rang += 1;
            }
            Evenement::In { .. } => {
                rang += 1;
                evenements.push(e);
            }
            _ => evenements.push(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::secrets_terminal::DetecteurSecrets;

    fn plage(from_seq: u64, from_byte: u64, to_byte: u64) -> PlageSecrete {
        PlageSecrete {
            from_seq,
            from_byte,
            to_byte,
            origine: OrigineSecret::NoEcho,
        }
    }

    fn textes(liberes: &[Evenement]) -> Vec<(u64, &str)> {
        liberes
            .iter()
            .map(|e| match e {
                Evenement::InText { seq, data } => (*seq, data.as_str()),
                autre => panic!("{autre:?}"),
            })
            .collect()
    }

    #[test]
    fn une_plage_retiree_devient_du_remplissage_de_la_meme_longueur() {
        let mut r = Retenue::new();
        r.retenir(0, "ls\r");
        r.retenir(1, "hunter2\r");
        assert_eq!(r.octets(), 11);
        assert!(r.retirer(&plage(1, 0, 7)).retiree);
        let liberes = r.liberer(None);
        assert_eq!(textes(&liberes), [(0, "ls\r"), (1, "*******\r")]);
        assert_eq!(r.octets(), 0);
    }

    /// Une saisie tapée touche par touche : la plage part du premier
    /// événement et court sur les suivants.
    #[test]
    fn une_plage_repartie_sur_plusieurs_evenements_est_retiree_partout() {
        let mut r = Retenue::new();
        for (seq, c) in ["x", "s", "3", "c", "\r"].iter().enumerate() {
            r.retenir(seq as u64, c);
        }
        assert!(r.retirer(&plage(1, 0, 3)).retiree);
        assert_eq!(
            textes(&r.liberer(None)),
            [(0, "x"), (1, "*"), (2, "*"), (3, "*"), (4, "\r")]
        );
    }

    /// Un caractère de plusieurs octets part en entier, sans changer la
    /// longueur en octets ni rendre le texte invalide.
    #[test]
    fn le_remplissage_garde_la_longueur_en_octets() {
        let mut r = Retenue::new();
        r.retenir(0, "aé€b\r");
        assert!(r.retirer(&plage(0, 1, 6)).retiree);
        assert_eq!(textes(&r.liberer(None)), [(0, "a*****b\r")]);
        // Une borne au milieu d'un caractère l'emporte en entier.
        r.retenir(1, "é€");
        assert!(r.retirer(&plage(1, 1, 3)).retiree);
        assert_eq!(textes(&r.liberer(None)), [(1, "*****")]);
    }

    #[test]
    fn seuls_les_rangs_juges_sont_liberes() {
        let mut r = Retenue::new();
        r.retenir(0, "a");
        r.retenir(1, "b");
        r.retenir(2, "c");
        assert_eq!(textes(&r.liberer(Some(2))), [(0, "a"), (1, "b")]);
        assert_eq!(r.liberer(Some(2)), vec![]);
        assert_eq!(r.octets(), 1);
        assert_eq!(textes(&r.liberer(None)), [(2, "c")]);
    }

    /// Une plage dont le début est déjà parti n'est pas dite retirée.
    #[test]
    fn une_plage_deja_liberee_n_est_pas_dite_retiree() {
        let mut r = Retenue::new();
        assert!(!r.retirer(&plage(0, 0, 3)).retiree);
        r.retenir(0, "abc");
        r.retenir(1, "def");
        drop(r.liberer(Some(1)));
        assert!(!r.retirer(&plage(0, 0, 3)).retiree);
        // Une plage qui déborde de ce qui est retenu non plus, mais ce qui
        // reste d'elle est retiré quand même.
        assert!(!r.retirer(&plage(1, 0, 9)).retiree);
        assert_eq!(textes(&r.liberer(None)), [(1, "***")]);
    }

    fn held(t: u64, len: u64) -> Evenement {
        Evenement::InHeld {
            t,
            len,
            paste: false,
        }
    }

    fn texte(seq: u64, data: &str) -> Evenement {
        Evenement::InText {
            seq,
            data: data.into(),
        }
    }

    fn sortie(data: &str) -> Evenement {
        Evenement::Out {
            t: 0,
            data: data.into(),
        }
    }

    fn frappe(t: u64, data: &str) -> Evenement {
        Evenement::In {
            t,
            data: data.into(),
            paste: false,
        }
    }

    #[test]
    fn la_relecture_remet_chaque_texte_a_la_place_de_ses_frappes() {
        let secret = Evenement::Secret {
            t: 9,
            from_seq: 1,
            from_byte: 0,
            to_byte: 3,
            origin: OrigineSecret::Prompt,
            removed: true,
            not_shown: false,
        };
        let mut e = vec![
            held(1, 3),
            sortie("ls\r\nPassword: "),
            texte(0, "ls\r"),
            held(2, 4),
            sortie("\r\n$ "),
            secret.clone(),
            texte(1, "***\r"),
        ];
        rassembler(&mut e);
        assert_eq!(
            e,
            [
                frappe(1, "ls\r"),
                sortie("ls\r\nPassword: "),
                frappe(2, "***\r"),
                sortie("\r\n$ "),
                secret,
            ]
        );
    }

    /// Des frappes restées sans leur texte (session coupée avant le verdict)
    /// se relisent comme une saisie retirée, de leur longueur.
    #[test]
    fn des_frappes_sans_leur_texte_se_relisent_comme_une_saisie_retiree() {
        let mut e = vec![held(1, 2), texte(0, "ls"), held(5, 3), sortie("x")];
        rassembler(&mut e);
        assert_eq!(
            e,
            [
                frappe(1, "ls"),
                frappe(5, "***"),
                Evenement::Secret {
                    t: 5,
                    from_seq: 1,
                    from_byte: 0,
                    to_byte: 3,
                    origin: OrigineSecret::NoEcho,
                    removed: true,
                    not_shown: false,
                },
                sortie("x"),
            ]
        );
    }

    /// Un texte d'une autre longueur que ses frappes, d'un rang sans retenue
    /// ou donné deux fois n'est pas suivi ; une longueur démesurée est bornée.
    #[test]
    fn un_texte_qui_ne_concorde_pas_est_ecarte() {
        let mut e = vec![
            held(0, 2),
            texte(0, "abc"),
            texte(7, "zz"),
            frappe(1, "d"),
            texte(1, "e"),
            held(2, 1),
            texte(2, "f"),
            texte(2, "g"),
            held(3, u64::MAX),
        ];
        rassembler(&mut e);
        let entrees: Vec<&str> = e
            .iter()
            .filter_map(|e| match e {
                Evenement::In { data, .. } => Some(data.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(entrees[..3], ["**", "d", "f"]);
        assert_eq!(entrees[3].len(), LONGUEUR_MAX);
        assert!(!e
            .iter()
            .any(|e| matches!(e, Evenement::InHeld { .. } | Evenement::InText { .. })));
    }

    /// Un journal d'avant la retenue n'est pas touché.
    #[test]
    fn un_journal_d_avant_la_retenue_n_est_pas_touche() {
        let avant = vec![
            frappe(1, "hunter2\r"),
            Evenement::Secret {
                t: 2,
                from_seq: 0,
                from_byte: 0,
                to_byte: 7,
                origin: OrigineSecret::NoEcho,
                removed: false,
                not_shown: false,
            },
            sortie("\r\n$ "),
        ];
        let mut e = avant.clone();
        rassembler(&mut e);
        assert_eq!(e, avant);
    }

    fn secret(p: PlageSecrete, removed: bool, not_shown: bool) -> Evenement {
        Evenement::Secret {
            t: 0,
            from_seq: p.from_seq,
            from_byte: p.from_byte,
            to_byte: p.to_byte,
            origin: p.origine,
            removed,
            not_shown,
        }
    }

    /// Applique les plages que le détecteur vient de rendre, puis libère ce
    /// qu'il a jugé (tout, à la fermeture).
    fn juger(
        d: &DetecteurSecrets,
        r: &mut Retenue,
        ecrits: &mut Vec<Evenement>,
        plages: Vec<PlageSecrete>,
        fin: bool,
    ) {
        for p in plages {
            let retrait = r.retirer(&p);
            ecrits.push(secret(p, retrait.retiree, retrait.non_montree));
        }
        if fin {
            ecrits.extend(r.fin().into_iter().map(|p| secret(p, true, true)));
        }
        let indecis = if fin { None } else { d.premier_indecis() };
        ecrits.extend(r.liberer(indecis));
    }

    /// Le fil d'une session, comme l'écrivain le tient : chaque frappe est
    /// retenue, chaque plage du détecteur retirée, et seul ce que le
    /// détecteur a jugé part. Rend les événements dans l'ordre d'écriture.
    fn session(pas: &[(bool, &str)]) -> Vec<Evenement> {
        let mut d = DetecteurSecrets::new();
        let mut r = Retenue::new();
        let mut ecrits = Vec::new();
        let mut seq = 0u64;
        for &(entree, data) in pas {
            if entree {
                ecrits.push(held(0, data.len() as u64));
                r.retenir(seq, data);
                let plages = d.entree(seq, data);
                seq += 1;
                juger(&d, &mut r, &mut ecrits, plages, false);
            } else {
                ecrits.push(sortie(data));
                let non_montrees = r.sortie(data);
                ecrits.extend(non_montrees.into_iter().map(|p| secret(p, true, true)));
                let plages = d.sortie(data);
                juger(&d, &mut r, &mut ecrits, plages, false);
            }
        }
        let plages = d.fin();
        juger(&d, &mut r, &mut ecrits, plages, true);
        assert_eq!(r.octets(), 0, "tout est parti à la fermeture");
        ecrits
    }

    /// Ce que le fichier porterait : chaque événement sérialisé, bout à bout.
    fn octets_ecrits(ecrits: &[Evenement]) -> Vec<u8> {
        let mut octets = Vec::new();
        for e in ecrits {
            serde_json::to_writer(&mut octets, e).unwrap();
            octets.push(b'\n');
        }
        octets
    }

    fn contient(octets: &[u8], motif: &str) -> bool {
        octets.windows(motif.len()).any(|w| w == motif.as_bytes())
    }

    /// `sudo`, tapé touche par touche : le mot de passe n'est dans aucun
    /// octet écrit, à aucun moment, et les commandes y sont entières.
    #[test]
    fn un_mot_de_passe_tape_a_sudo_n_est_jamais_ecrit() {
        let mut pas: Vec<(bool, &str)> = vec![(false, "$ ")];
        for c in ["s", "u", "d", "o", " ", "-", "v"] {
            pas.push((true, c));
            pas.push((false, c));
        }
        pas.push((true, "\r"));
        pas.push((false, "\r\n[sudo] password for ada: "));
        for c in ["S", "3", "s", "a", "m", "e", "!"] {
            pas.push((true, c));
        }
        pas.push((true, "\r"));
        pas.push((false, "\r\n$ "));
        for c in ["l", "s"] {
            pas.push((true, c));
            pas.push((false, c));
        }
        pas.push((true, "\r"));
        pas.push((false, "\r\na b\r\n$ "));
        let ecrits = session(&pas);
        // À chaque instant de l'écriture, pas seulement à la fin.
        for n in 0..=ecrits.len() {
            let octets = octets_ecrits(&ecrits[..n]);
            for motif in ["S3same!", "S3s", "ame!", "3same"] {
                assert!(
                    !contient(&octets, motif),
                    "{motif} écrit après {n} événements"
                );
            }
            // Aucun `in` entier n'est écrit : les frappes ne partent que jugées.
            assert!(!contient(&octets, "\"k\":\"in\""));
        }
        let mut relus = ecrits;
        rassembler(&mut relus);
        let frappes: String = relus
            .iter()
            .filter_map(|e| match e {
                Evenement::In { data, .. } => Some(data.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(frappes, "sudo -v\r*******\rls\r");
        let secrets: Vec<&Evenement> = relus
            .iter()
            .filter(|e| matches!(e, Evenement::Secret { .. }))
            .collect();
        // Le verdict tombe à l'Entrée, avant que la zone d'écho ne soit
        // close ; la ligne affichée ensuite (`$ ls`) ne montre pas la saisie,
        // et le `secret` est noté une seconde fois, `not_shown`.
        let plage = PlageSecrete {
            from_seq: 8,
            from_byte: 0,
            to_byte: 7,
            origine: OrigineSecret::Prompt,
        };
        assert_eq!(
            secrets,
            [&secret(plage, true, false), &secret(plage, true, true)]
        );
    }

    /// Une saisie que l'écran affiche (une invite reconnue, avec écho) est
    /// retirée des frappes, mais jamais dite non montrée : les documents la
    /// tiendront pour un secret au texte inconnu.
    #[test]
    fn une_saisie_affichee_par_l_ecran_n_est_pas_dite_non_montree() {
        let mut pas: Vec<(bool, &str)> = vec![(false, "PIN: ")];
        for c in ["8", "1", "3", "5"] {
            pas.push((true, c));
            pas.push((false, c));
        }
        pas.push((true, "\r"));
        pas.push((false, "\r\nrefuse\r\n$ "));
        let ecrits = session(&pas);
        let secrets: Vec<&Evenement> = ecrits
            .iter()
            .filter(|e| matches!(e, Evenement::Secret { .. }))
            .collect();
        assert_eq!(
            secrets,
            [&secret(
                PlageSecrete {
                    from_seq: 0,
                    from_byte: 0,
                    to_byte: 4,
                    origine: OrigineSecret::Prompt,
                },
                true,
                false
            )]
        );
        assert!(!contient(&octets_ecrits(&sans_sortie(&ecrits)), "8135"));
    }

    fn sans_sortie(evenements: &[Evenement]) -> Vec<Evenement> {
        evenements
            .iter()
            .filter(|e| !matches!(e, Evenement::Out { .. }))
            .cloned()
            .collect()
    }

    /// L'écho tardif d'une saisie collée d'un coup (frappes et Entrée dans le
    /// même événement, l'écho ne vient qu'après) : la zone d'écho se clôt sur
    /// la ligne qui la montre, et rien ne la dit non montrée.
    #[test]
    fn un_echo_tardif_empeche_de_dire_la_saisie_non_montree() {
        let ecrits = session(&[
            (false, "Password: "),
            (true, "Tr0ub4dor\r"),
            (false, "Tr0ub4dor\r\n$ "),
        ]);
        assert!(ecrits.contains(&secret(
            PlageSecrete {
                from_seq: 0,
                from_byte: 0,
                to_byte: 9,
                origine: OrigineSecret::Prompt,
            },
            true,
            false
        )));
        assert!(
            !ecrits.iter().any(|e| matches!(
                e,
                Evenement::Secret {
                    not_shown: true,
                    ..
                }
            )),
            "{ecrits:?}"
        );
    }

    /// Une saisie qui ne commence pas sa ligne (une touche de contrôle la
    /// précède, déjà partie) n'est pas jugée : rien ne la dit non montrée.
    #[test]
    fn une_saisie_qui_ne_commence_pas_sa_ligne_n_est_pas_jugee() {
        let ecrits = session(&[
            (false, "Password: "),
            (true, "\t"),
            (true, "Zx9!kQ\r"),
            (false, "\r\nrefuse\r\n$ "),
        ]);
        assert!(
            !ecrits.iter().any(|e| matches!(
                e,
                Evenement::Secret {
                    not_shown: true,
                    ..
                }
            )),
            "{ecrits:?}"
        );
        assert!(!contient(&octets_ecrits(&ecrits), "Zx9"));
    }

    /// Une saisie sans écho à une invite inconnue : le verdict ne tombe qu'à
    /// la frappe suivante, et rien n'est écrit d'elle avant lui.
    #[test]
    fn une_saisie_sans_echo_au_verdict_differe_n_est_jamais_ecrite() {
        let ecrits = session(&[
            (false, "Code : "),
            (true, "Zx9!kQ\r"),
            (false, "\r\nrefuse\r\n$ "),
            (true, "ls\r"),
            (false, "ls\r\n$ "),
        ]);
        for n in 0..=ecrits.len() {
            let octets = octets_ecrits(&ecrits[..n]);
            assert!(!contient(&octets, "Zx9"), "écrit après {n} événements");
            assert!(!contient(&octets, "kQ"), "écrit après {n} événements");
        }
        let mut relus = ecrits;
        rassembler(&mut relus);
        assert!(relus.contains(&frappe(0, "******\r")), "{relus:?}");
        assert!(relus.contains(&frappe(0, "ls\r")), "{relus:?}");
    }

    /// Une commande et son mot de passe collés d'un coup, dans le même
    /// événement : seul le mot de passe est retiré, la commande reste.
    #[test]
    fn dans_un_collage_seule_la_saisie_secrete_est_retiree() {
        let ecrits = session(&[
            (false, "$ "),
            (true, "sudo -v\rTr0ub4dor\r"),
            (false, "sudo -v\r\n[sudo] password for ada: \r\n$ "),
        ]);
        for n in 0..=ecrits.len() {
            let octets = octets_ecrits(&ecrits[..n]);
            assert!(!contient(&octets, "Tr0ub4dor"), "après {n} événements");
            assert!(!contient(&octets, "ub4"), "après {n} événements");
        }
        let mut relus = ecrits;
        rassembler(&mut relus);
        assert!(
            relus.contains(&frappe(0, "sudo -v\r*********\r")),
            "{relus:?}"
        );
    }

    /// Une ligne encore ouverte à la fermeture (tapée sans Entrée, sans écho)
    /// est tranchée par `fin` avant de partir.
    #[test]
    fn une_saisie_ouverte_a_la_fermeture_est_retiree() {
        // Une saisie d'essai, assemblée ici, que le test cherche dans le
        // fichier écrit.
        let saisie = ["Zx9", "!kQ"].concat();
        let ecrits = session(&[(false, "Password: "), (true, saisie.as_str())]);
        let octets = octets_ecrits(&ecrits);
        assert!(!contient(&octets, "Zx9"));
        let mut relus = ecrits;
        rassembler(&mut relus);
        assert!(relus.contains(&frappe(0, "******")), "{relus:?}");
    }
}
