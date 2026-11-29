//! Le masquage des secrets que la sortie d'une commande affiche (phase 2,
//! tâche 4).
//!
//! Le journal garde tout en clair, mais la procédure et la documentation
//! client sont des documents qu'on remet à quelqu'un : un `cat .env`, un
//! `export GITHUB_TOKEN=ghp_…` rejoué par `history` ou un bloc PEM affiché
//! n'y ont pas leur place. [`crate::journal_commandes::masquer_secrets`]
//! couvre déjà la ligne de commande ; ici on couvre ce que le serveur écrit.
//!
//! Règle de conduite : fermé par défaut. Dans le doute (nom de variable
//! vaguement secret, bloc PEM sans fin), on masque plus, pas moins. Le
//! nombre de lignes ne change jamais : on masque en place, pour que la
//! troncature du rendu reste cohérente.
//!
//! Les lignes arrivent déjà sans séquences ANSI (tâche 2). Tout se fait sur
//! les octets : les délimiteurs sont de l'ASCII, donc chaque coupure tombe
//! sur une frontière de caractère.

use crate::journal_commandes::{masquer_secrets, MASQUE};

/// Fragments qui font d'un nom de variable un secret (`NOM=valeur`).
const NOMS_SECRETS: &[&str] = &[
    "pass",
    "pwd",
    "secret",
    "token",
    "key",
    "credential",
    "auth",
    "api",
];
/// Pour `nom: valeur` (YAML, JSON, en-têtes de journaux) on est plus étroit :
/// `Key: value` ou `Api: v2` seraient trop bavards.
const NOMS_SECRETS_DEUX_POINTS: &[&str] = &["pass", "pwd", "secret", "token", "credential"];
/// Les en-têtes dont toute la valeur est secrète.
const ENTETES: &[&str] = &[
    "proxy-authorization:",
    "authorization:",
    "private-token:",
    "x-api-key:",
    "x-auth-token:",
    "set-cookie:",
    "cookie:",
];
/// Les schémas d'authentification qu'on laisse lisibles.
const SCHEMAS: &[&str] = &["bearer", "basic", "token", "digest", "negotiate"];

/// Masque les secrets d'une sortie, ligne à ligne, sans changer le nombre de
/// lignes.
#[must_use]
pub fn masquer_sortie(lignes: &[String]) -> Vec<String> {
    let mut dans_cle = false;
    lignes
        .iter()
        .map(|ligne| {
            // Bloc PEM : tout, de BEGIN à END compris. Sans END, jusqu'à la
            // fin de la sortie.
            let debut = ligne.contains("-----BEGIN") && ligne.contains("PRIVATE KEY");
            let fin = ligne.contains("-----END") && ligne.contains("PRIVATE KEY");
            if dans_cle || debut {
                dans_cle = !fin && (dans_cle || debut);
                return MASQUE.to_owned();
            }
            masquer_ligne(ligne)
        })
        .collect()
}

fn masquer_ligne(ligne: &str) -> String {
    let l = masquer_secrets(ligne);
    let l = masquer_entetes(&l);
    let l = masquer_urls(&l);
    let l = masquer_jetons(&l);
    masquer_affectations(&l)
}

fn est_nom(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
}

/// Les en-têtes d'authentification : on garde le schéma, on masque le reste
/// de la ligne.
fn masquer_entetes(ligne: &str) -> String {
    let bas = ligne.to_ascii_lowercase();
    let Some((pos, nom)) = ENTETES
        .iter()
        .filter_map(|n| bas.find(n).map(|p| (p, n.len())))
        .min_by_key(|&(p, _)| p)
    else {
        return ligne.to_owned();
    };
    let apres = pos + nom;
    let reste = &ligne[apres..];
    let valeur = reste.trim_start();
    if valeur.is_empty() {
        return ligne.to_owned();
    }
    let espaces = reste.len() - valeur.len();
    let garde = match valeur.split_once(' ') {
        Some((schema, suite))
            if !suite.trim().is_empty()
                && SCHEMAS.contains(&schema.to_ascii_lowercase().as_str()) =>
        {
            schema.len() + 1
        }
        _ => 0,
    };
    format!("{}{}{MASQUE}", &ligne[..apres + espaces], &valeur[..garde])
}

/// `schéma://utilisateur:motdepasse@hôte` devient `schéma://••••@hôte`.
fn masquer_urls(ligne: &str) -> String {
    let mut sortie = String::with_capacity(ligne.len());
    let mut reste = ligne;
    while let Some(p) = reste.find("://") {
        let debut = p + 3;
        sortie.push_str(&reste[..debut]);
        let suite = &reste[debut..];
        let fin = suite
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\'' | '<' | '>')
            })
            .unwrap_or(suite.len());
        let autorite = &suite[..fin];
        match autorite.rfind('@') {
            Some(a) if autorite[..a].find(':').is_some_and(|d| d + 1 < a) => {
                sortie.push_str(MASQUE);
                sortie.push_str(&autorite[a..]);
            }
            _ => sortie.push_str(autorite),
        }
        reste = &suite[fin..];
    }
    sortie.push_str(reste);
    sortie
}

/// Un mot (suite de caractères de nom) est-il un jeton connu ?
fn est_jeton(mot: &str) -> bool {
    let b = mot.as_bytes();
    let alnum_de = |s: &[u8]| {
        s.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    };
    if mot.len() >= 20
        && mot.starts_with("gh")
        && matches!(b[2], b'p' | b'o' | b'u' | b's' | b'r')
        && b[3] == b'_'
    {
        return true;
    }
    if mot.starts_with("github_pat_") && mot.len() >= 11 + 16 {
        return true;
    }
    if mot.starts_with("glpat-") && mot.len() >= 6 + 16 {
        return true;
    }
    if (mot.starts_with("AKIA") || mot.starts_with("ASIA"))
        && mot.len() >= 20
        && b[4..20]
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return true;
    }
    if mot.len() >= 15
        && mot.starts_with("xox")
        && matches!(b[3], b'a' | b'b' | b'p' | b'r')
        && b[4] == b'-'
    {
        return true;
    }
    if mot.starts_with("sk-") && mot.len() >= 3 + 20 && alnum_de(&b[3..]) {
        return true;
    }
    // JWT : en-tête.charge.signature, les deux premiers en base64 de `{"`.
    if mot.starts_with("eyJ") {
        let mut p = mot.split('.');
        if let (Some(_), Some(c), Some(_), None) = (p.next(), p.next(), p.next(), p.next()) {
            return c.starts_with("eyJ");
        }
    }
    false
}

fn masquer_jetons(ligne: &str) -> String {
    let b = ligne.as_bytes();
    let mut sortie = String::with_capacity(ligne.len());
    let mut i = 0;
    while i < b.len() {
        if est_nom(b[i]) {
            let mut j = i;
            while j < b.len() && est_nom(b[j]) {
                j += 1;
            }
            let mot = &ligne[i..j];
            sortie.push_str(if est_jeton(mot) { MASQUE } else { mot });
            i = j;
        } else {
            // Un caractère entier : on ne coupe pas un caractère multi-octet.
            let n = ligne[i..].chars().next().map_or(1, char::len_utf8);
            sortie.push_str(&ligne[i..i + n]);
            i += n;
        }
    }
    sortie
}

fn nom_secret(nom: &str, liste: &[&str]) -> bool {
    let n = nom.to_ascii_lowercase();
    // `PWD` est le répertoire courant, pas un mot de passe.
    n != "pwd" && n != "oldpwd" && liste.iter().any(|f| n.contains(f))
}

/// `NOM=valeur` (et `nom: valeur`) quand le nom désigne un secret : le nom
/// reste, la valeur est masquée.
fn masquer_affectations(ligne: &str) -> String {
    let oct = ligne.as_bytes();
    let mut sortie = String::with_capacity(ligne.len());
    let mut copie = 0; // ce qui précède est déjà dans `sortie`
    let mut pos = 0;
    while pos < oct.len() {
        let sep = oct[pos];
        if sep != b'=' && sep != b':' || pos < copie {
            pos += 1;
            continue;
        }
        if sep == b':' && oct[pos + 1..].starts_with(b"//") {
            pos += 1;
            continue;
        }
        // Le nom, à gauche : après des espaces et une guillemet fermante.
        let mut fin_nom = pos;
        while fin_nom > copie && matches!(oct[fin_nom - 1], b' ' | b'\t') {
            fin_nom -= 1;
        }
        if fin_nom > copie && matches!(oct[fin_nom - 1], b'"' | b'\'') {
            fin_nom -= 1;
        }
        let mut debut_nom = fin_nom;
        while debut_nom > copie && est_nom(oct[debut_nom - 1]) {
            debut_nom -= 1;
        }
        let liste = if sep == b'=' {
            NOMS_SECRETS
        } else {
            NOMS_SECRETS_DEUX_POINTS
        };
        if debut_nom == fin_nom || !nom_secret(&ligne[debut_nom..fin_nom], liste) {
            pos += 1;
            continue;
        }
        // La valeur, à droite.
        let mut debut_val = pos + 1;
        while debut_val < oct.len() && matches!(oct[debut_val], b' ' | b'\t') {
            debut_val += 1;
        }
        if debut_val >= oct.len() {
            break;
        }
        let (fin, guillemet) = if matches!(oct[debut_val], b'"' | b'\'') {
            let guil = oct[debut_val];
            match oct[debut_val + 1..].iter().position(|&c| c == guil) {
                Some(rang) => (debut_val + 1 + rang + 1, Some((guil as char, true))),
                None => (oct.len(), Some((guil as char, false))),
            }
        } else {
            let rang = oct[debut_val..]
                .iter()
                .position(|&c| matches!(c, b' ' | b'\t'));
            (rang.map_or(oct.len(), |rang| debut_val + rang), None)
        };
        sortie.push_str(&ligne[copie..debut_val]);
        match guillemet {
            Some((guil, true)) => {
                sortie.push(guil);
                sortie.push_str(MASQUE);
                sortie.push(guil);
            }
            Some((guil, false)) => {
                sortie.push(guil);
                sortie.push_str(MASQUE);
            }
            None => sortie.push_str(MASQUE),
        }
        copie = fin;
        pos = fin;
    }
    sortie.push_str(&ligne[copie..]);
    sortie
}
