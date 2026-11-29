//! Nettoyage des étapes d'une session selon le profil du document
//! (conception du 28 novembre 2026, 6.8, « Nettoyage »).
//!
//! L'audit garde tout, dans l'ordre, y compris les étapes qui touchent un
//! secret : c'est le relevé complet, qui ne sort que dans l'archive chiffrée.
//! La procédure et la doc client, elles, ne reprennent jamais une étape
//! `retiree_secret`, ni dans les étapes ni dans les problèmes.

use super::modele::Etape;

/// Le profil du document à produire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profil {
    Procedure,
    Audit,
    Client,
}

/// Le résultat du nettoyage.
///
/// `omises` compte les étapes retirées (reprises, doublons, consultation pure
/// du profil client, secrets) ; les échecs sans reprise ne sont pas omis, ils
/// passent dans `problemes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nettoye {
    pub etapes: Vec<Etape>,
    pub problemes: Vec<Etape>,
    pub omises: usize,
}

/// Lignes de sortie gardées pour une étape de la procédure.
const LIGNES_PROCEDURE: usize = 20;
/// Lignes de sortie gardées pour une étape de la doc client.
const LIGNES_CLIENT: usize = 5;
/// Lignes de sortie gardées pour un problème.
const LIGNES_PROBLEME: usize = 5;
/// Fenêtre de recherche d'une reprise, en commandes.
const FENETRE_REPRISE: usize = 3;
/// Distance d'édition au plus proche d'une reprise.
const DISTANCE_MAX: usize = 2;

const CONSULTATION: [&str; 10] = [
    "ls", "cd", "pwd", "clear", "history", "cat", "less", "more", "top", "htop",
];

/// Nettoie les étapes selon le profil.
#[must_use]
pub fn nettoyer(e: &[Etape], profil: Profil) -> Nettoye {
    if profil == Profil::Audit {
        return Nettoye {
            etapes: e.to_vec(),
            problemes: Vec::new(),
            omises: 0,
        };
    }
    let mut omises = 0;
    // 1. Secrets (les repères restent) et consultation pure du client.
    let mut gardees: Vec<&Etape> = Vec::new();
    for etape in e {
        let repere = etape.repere.is_some();
        let retire = !repere
            && (etape.retiree_secret || (profil == Profil::Client && est_consultation(etape)));
        if retire {
            omises += 1;
        } else {
            gardees.push(etape);
        }
    }
    // 2. Commandes identiques consécutives au même code : une seule étape.
    let mut sans_doublon: Vec<&Etape> = Vec::new();
    for etape in gardees {
        let doublon = sans_doublon.last().is_some_and(|prec| {
            etape.commande.is_some() && prec.commande == etape.commande && prec.code == etape.code
        });
        if doublon {
            omises += 1;
        } else {
            sans_doublon.push(etape);
        }
    }
    // 3. Échecs repris (retirés) ou non (problèmes).
    let limite = if profil == Profil::Client {
        LIGNES_CLIENT
    } else {
        LIGNES_PROCEDURE
    };
    let mut etapes = Vec::new();
    let mut problemes = Vec::new();
    for (i, etape) in sans_doublon.iter().enumerate() {
        if !est_echec(etape) {
            etapes.push(tronquee(etape, limite, true));
        } else if est_reprise(&sans_doublon, i) {
            omises += 1;
        } else {
            problemes.push(tronquee(etape, LIGNES_PROBLEME, false));
        }
    }
    Nettoye {
        etapes,
        problemes,
        omises,
    }
}

fn est_echec(e: &Etape) -> bool {
    e.commande.is_some() && e.code.is_some_and(|c| c != 0)
}

/// Une commande en échec est « reprise » si l'une des 3 commandes suivantes
/// lui ressemble. Les repères ne comptent pas comme des commandes.
fn est_reprise(suite: &[&Etape], i: usize) -> bool {
    let Some(cmd) = suite[i].commande.as_deref() else {
        return false;
    };
    let est_127 = suite[i].code == Some(127);
    suite[i + 1..]
        .iter()
        .filter_map(|s| s.commande.as_deref())
        .take(FENETRE_REPRISE)
        .any(|suivante| {
            distance_bornee(cmd, suivante, DISTANCE_MAX) <= DISTANCE_MAX
                || (est_127 && {
                    let a = programme(cmd);
                    !a.is_empty() && a == programme(suivante)
                })
        })
}

fn est_consultation(e: &Etape) -> bool {
    let Some(cmd) = e.commande.as_deref() else {
        return false;
    };
    let prog = programme(cmd);
    if !CONSULTATION.contains(&prog.as_str()) {
        return false;
    }
    // `cat` redirigé crée ou complète un fichier : ce n'est pas une lecture.
    !(prog == "cat" && cmd.contains('>'))
}

/// Copie l'étape avec la sortie tronquée à `limite` lignes ; `mention`
/// ajoute « … N lignes omises ».
fn tronquee(e: &Etape, limite: usize, mention: bool) -> Etape {
    let mut c = e.clone();
    if c.sortie.len() > limite {
        let omises = c.sortie.len() - limite;
        c.sortie.truncate(limite);
        if mention {
            c.sortie.push(format!("… {omises} lignes omises"));
        }
    }
    c
}

/// Premier mot de la commande, après `sudo` (et ses options) et
/// `env`/`VAR=valeur`.
fn programme(cmd: &str) -> String {
    let mut mots = cmd.split_whitespace().peekable();
    while let Some(mot) = mots.peek().copied() {
        let affectation = mot.contains('=') && !mot.starts_with('=') && !mot.starts_with('-');
        if mot == "env" || affectation {
            mots.next();
        } else if mot == "sudo" {
            mots.next();
            while let Some(opt) = mots.peek().copied() {
                if !opt.starts_with('-') {
                    break;
                }
                mots.next();
                if matches!(
                    opt,
                    "-u" | "-g" | "-h" | "-p" | "-C" | "-D" | "-R" | "-T" | "-U"
                ) {
                    mots.next();
                }
            }
        } else if mot.starts_with('-') && mot.len() > 1 {
            // Option d'`env` (`-i`) : on la passe.
            mots.next();
        } else {
            break;
        }
    }
    let mot = mots.next().unwrap_or("");
    mot.rsplit('/').next().unwrap_or("").to_owned()
}

/// Distance de Levenshtein sur les caractères, bornée : renvoie `max + 1`
/// dès que la distance dépasse `max`.
fn distance_bornee(a: &str, b: &str, max: usize) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > max {
        return max + 1;
    }
    let mut ligne: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut precedent = ligne[0];
        ligne[0] = i + 1;
        let mut minimum = ligne[0];
        for (j, cb) in b.iter().enumerate() {
            let cout = usize::from(ca != cb);
            let courant = (precedent + cout).min(ligne[j] + 1).min(ligne[j + 1] + 1);
            precedent = ligne[j + 1];
            ligne[j + 1] = courant;
            minimum = minimum.min(courant);
        }
        if minimum > max {
            return max + 1;
        }
    }
    ligne[b.len()].min(max + 1)
}
