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
/// passent dans `problemes`. `omises_secret` est la part de `omises` retirée
/// parce qu'elle touche un secret : le document dit les deux (0.18.0, les
/// étapes secrètes disparaissaient sans un mot, et le mainteneur a cru à une
/// commande perdue).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nettoye {
    pub etapes: Vec<Etape>,
    pub problemes: Vec<Etape>,
    pub omises: usize,
    pub omises_secret: usize,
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

// `&` seul (arrière-plan) et le saut de ligne enchaînent une autre commande
// (relecture de la tâche 3, revue finale de la phase 2) ; `&` couvre `&&`.
const OPERATEURS: [&str; 9] = [";", "&", "||", "|", ">", "<", "`", "$(", "\n"];

/// Ce que le nettoyage fait, choisi dans la fenêtre « Générer une doc »
/// (décisions du mainteneur du 30 novembre 2026). Par défaut, la procédure
/// garde tout, dans l'ordre et en entier ; la doc client est nettoyée et
/// tronquée (voir [`Reglage::par_defaut`]).
/// Quatre cases indépendantes de la fenêtre, d'où quatre booléens.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reglage {
    /// Retirer les doublons, les fautes reprises, les échecs repris et (doc
    /// client) la consultation pure ; les échecs sans reprise passent dans
    /// les problèmes. Sans lui, tout reste à sa place, échecs compris.
    pub nettoyer: bool,
    /// Garder les sorties entières (sans lui : 20 lignes pour la procédure,
    /// 5 pour la doc client et les problèmes, « … N lignes omises »).
    pub sorties_completes: bool,
    /// Procédure avec les mots de passe en clair : les étapes qui touchent
    /// un secret restent. Jamais pour la doc client (refusé au rendu).
    pub garder_secrets: bool,
    /// Rendre les couleurs des sorties (blocs `<pre>` en HTML, voir
    /// [`super::couleurs`]) ; sans elles, des blocs de code ordinaires.
    pub couleurs: bool,
}

impl Reglage {
    /// Les valeurs par défaut de la fenêtre : la procédure ni nettoyée ni
    /// tronquée, la doc client nettoyée et tronquée ; aucun secret gardé
    /// (l'option se demande, elle n'est jamais supposée).
    #[must_use]
    pub fn par_defaut(profil: Profil) -> Self {
        let client = profil == Profil::Client;
        Reglage {
            nettoyer: client,
            sorties_completes: !client,
            garder_secrets: false,
            couleurs: profil == Profil::Procedure,
        }
    }

    /// Le comportement d'avant les options : nettoyé et tronqué.
    #[must_use]
    pub fn nettoye() -> Self {
        Reglage {
            nettoyer: true,
            sorties_completes: false,
            garder_secrets: false,
            couleurs: false,
        }
    }
}

/// Nettoie les étapes selon le profil, nettoyage complet et sorties
/// tronquées (voir [`nettoyer_avec`]).
#[must_use]
pub fn nettoyer(e: &[Etape], profil: Profil) -> Nettoye {
    nettoyer_avec(e, profil, Reglage::nettoye())
}

/// Nettoie les étapes selon le profil et le réglage. Une étape secrète est
/// toujours retirée (et comptée) sauf `garder_secrets`, quel que soit le
/// reste du réglage.
#[must_use]
pub fn nettoyer_avec(e: &[Etape], profil: Profil, r: Reglage) -> Nettoye {
    if profil == Profil::Audit {
        return Nettoye {
            etapes: e.to_vec(),
            problemes: Vec::new(),
            omises: 0,
            omises_secret: 0,
        };
    }
    let mut omises = 0;
    let mut omises_secret = 0;
    // 1. Secrets (les repères restent) et consultation pure du client ;
    //    2. commandes identiques consécutives, sur la même machine et au même
    //    code : une seule étape. Une étape secrète retirée coupe la suite :
    //    on ne fusionne jamais de part et d'autre.
    let mut sans_doublon: Vec<&Etape> = Vec::new();
    let mut coupure = false;
    for etape in e {
        let repere = etape.repere.is_some();
        if !repere && etape.retiree_secret && !r.garder_secrets {
            omises += 1;
            omises_secret += 1;
            coupure = true;
            continue;
        }
        if !r.nettoyer {
            sans_doublon.push(etape);
            continue;
        }
        if !repere && profil == Profil::Client && est_consultation(etape) {
            omises += 1;
            continue;
        }
        let doublon = !coupure
            && sans_doublon.last().is_some_and(|prec| {
                etape.commande.is_some()
                    && prec.commande == etape.commande
                    && prec.machine == etape.machine
                    && prec.code == etape.code
            });
        if doublon {
            omises += 1;
        } else {
            sans_doublon.push(etape);
        }
        coupure = false;
    }
    // 3. Échecs repris (retirés) ou non (problèmes).
    let limite = if r.sorties_completes {
        usize::MAX
    } else if profil == Profil::Client {
        LIGNES_CLIENT
    } else {
        LIGNES_PROCEDURE
    };
    let limite_probleme = if r.sorties_completes {
        usize::MAX
    } else {
        LIGNES_PROBLEME
    };
    let mut etapes = Vec::new();
    let mut problemes = Vec::new();
    for (i, etape) in sans_doublon.iter().enumerate() {
        // Sans nettoyage, un échec reste à sa place, dans l'ordre : rien
        // n'est déplacé ni retiré.
        if !r.nettoyer || !est_echec(etape) {
            etapes.push(tronquee(etape, limite, true));
        } else if est_reprise(&sans_doublon, i) {
            omises += 1;
        } else {
            problemes.push(tronquee(etape, limite_probleme, false));
        }
    }
    Nettoye {
        etapes,
        problemes,
        omises,
        omises_secret,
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
        .filter(|s| s.machine == suite[i].machine)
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
    // Un opérateur du shell cache une autre action (`cd /x && make`) ou une
    // écriture (`cat > f`) : ce n'est plus de la consultation pure.
    if OPERATEURS.iter().any(|o| cmd.contains(o)) {
        return false;
    }
    CONSULTATION.contains(&programme(cmd).as_str())
}

/// Copie l'étape avec la sortie tronquée à `limite` lignes ; `mention`
/// garde le début et ajoute « … N lignes omises » à la fin ; sinon garde la
/// fin, la mention en tête.
fn tronquee(e: &Etape, limite: usize, mention: bool) -> Etape {
    let mut c = e.clone();
    if c.sortie.len() > limite {
        let omises = c.sortie.len() - limite;
        // Les styles suivent leurs lignes ; la mention n'en a pas.
        let styles = c.couleurs.len() == c.sortie.len();
        if mention {
            c.sortie.truncate(limite);
            c.sortie.push(format!("… {omises} lignes omises"));
            if styles {
                c.couleurs.truncate(limite);
                c.couleurs.push(Vec::new());
            }
        } else {
            // Problème : l'erreur est le plus souvent en fin de sortie.
            c.sortie.drain(..omises);
            c.sortie.insert(0, format!("… {omises} lignes omises"));
            if styles {
                c.couleurs.drain(..omises);
                c.couleurs.insert(0, Vec::new());
            }
        }
        if !styles {
            c.couleurs.clear();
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
