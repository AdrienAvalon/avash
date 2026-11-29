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

/// Ce qui ferme un bloc de clé privée en cours.
#[derive(Clone, Copy, PartialEq)]
enum Bloc {
    /// `-----END … PRIVATE KEY-----`.
    Pem,
    /// `Private-MAC:` d'un fichier `PuTTY` (`.ppk`).
    Ppk,
}

/// Masque les secrets d'une sortie, ligne par ligne, sans changer le nombre de
/// lignes.
#[must_use]
pub fn masquer_sortie(lignes: &[String]) -> Vec<String> {
    let mut bloc: Option<Bloc> = None;
    // Indentation de la clé d'un scalaire de bloc YAML secret (`password: |`).
    let mut scalaire: Option<usize> = None;
    // Le dernier mot de la ligne d'avant était un jeton coupé par le retour
    // à la ligne du terminal : son début de ligne suivante en fait partie.
    let mut suite_jeton = false;
    lignes
        .iter()
        .map(|ligne| {
            // Blocs de clé : tout, du début à la fin compris. Sans fin,
            // jusqu'à la fin de la sortie.
            let t = ligne.trim_start();
            let debut = if ligne.contains("-----BEGIN") && ligne.contains("PRIVATE KEY") {
                Some(Bloc::Pem)
            } else if t.starts_with("PuTTY-User-Key-File-") || t.starts_with("Private-Lines:") {
                Some(Bloc::Ppk)
            } else {
                None
            };
            let en_cours = bloc.or(debut);
            if let Some(genre) = en_cours {
                let fin = match genre {
                    Bloc::Pem => ligne.contains("-----END") && ligne.contains("PRIVATE KEY"),
                    Bloc::Ppk => t.starts_with("Private-MAC:"),
                };
                bloc = if fin { None } else { Some(genre) };
                suite_jeton = false;
                return MASQUE.to_owned();
            }
            if let Some(indent) = scalaire {
                let marge = ligne.len() - t.len();
                if t.is_empty() || marge > indent {
                    return if t.is_empty() {
                        String::new()
                    } else {
                        MASQUE.to_owned()
                    };
                }
                scalaire = None;
            }
            scalaire = scalaire_secret(ligne);
            let (mut l, fin_jeton) = masquer_ligne(ligne);
            let mut fin_jeton = fin_jeton;
            if suite_jeton && !ligne.starts_with([' ', '\t']) && !ligne.is_empty() {
                let mot = ligne.find([' ', '\t']).unwrap_or(ligne.len());
                // `l` a la même tête que `ligne` tant qu'aucun masque ne
                // l'a touchée : on recalcule depuis l'original en cas de doute.
                l = format!("{MASQUE}{}", masquer_ligne(&ligne[mot..]).0);
                fin_jeton = mot == ligne.len() || fin_jeton;
            }
            suite_jeton = fin_jeton;
            l
        })
        .collect()
}

/// `password: |` (ou `>`) : le bloc de lignes plus indentées qui suit est la
/// valeur. Rend l'indentation de la clé.
fn scalaire_secret(ligne: &str) -> Option<usize> {
    let t = ligne.trim_end();
    let (nom, valeur) = t.rsplit_once(':')?;
    let v = valeur.trim();
    let mut c = v.chars();
    if !matches!(c.next(), Some('|' | '>')) || !c.all(|x| matches!(x, '-' | '+' | '0'..='9')) {
        return None;
    }
    let nom_nu = nom.trim().trim_matches(['"', '\'', '-', ' ']);
    nom_secret(nom_nu, NOMS_SECRETS).then(|| ligne.len() - ligne.trim_start().len())
}

/// Rend la ligne masquée, et si son dernier mot est un jeton masqué qui
/// touche la fin de la ligne (donc peut-être coupé par le terminal).
fn masquer_ligne(ligne: &str) -> (String, bool) {
    let l = masquer_secrets(ligne);
    let l = masquer_entetes(&l);
    let l = masquer_urls(&l);
    let l = masquer_netrc(&l);
    let l = masquer_pgpass(&l);
    let (l, fin) = masquer_jetons(&l);
    (masquer_affectations(&l), fin)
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

/// `schéma://utilisateur:motdepasse@hôte` devient `schéma://••••@hôte`. Le mot
/// de passe peut contenir un `/` : on prend le dernier `@` du mot, sauf si ce
/// qui précède ressemble à `hôte:port/chemin` ou à un chemin.
fn masquer_urls(ligne: &str) -> String {
    let mut sortie = String::with_capacity(ligne.len());
    let mut reste = ligne;
    while let Some(p) = reste.find("://") {
        let debut = p + 3;
        sortie.push_str(&reste[..debut]);
        let suite = &reste[debut..];
        let fin = suite
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
            .unwrap_or(suite.len());
        let segment = &suite[..fin];
        let creds = segment.rfind('@').filter(|&a| {
            let Some(d) = segment[..a].find(':') else {
                return false;
            };
            let utilisateur = &segment[..d];
            let apres = &segment[d + 1..a];
            let port = apres.split('/').next().unwrap_or("");
            let est_port =
                !port.is_empty() && port.bytes().all(|c| c.is_ascii_digit()) && apres.contains('/');
            !utilisateur.contains(['/', '?', '#']) && !est_port && d + 1 < a
        });
        if let Some(a) = creds {
            sortie.push_str(MASQUE);
            sortie.push_str(&segment[a..]);
        } else {
            sortie.push_str(segment);
        }
        reste = &suite[fin..];
    }
    sortie.push_str(reste);
    sortie
}

/// `.netrc` : `machine h login bob password hunter2`. Le mot de passe (et le
/// compte) est le mot qui suit `password`, `passwd` ou `account`.
fn masquer_netrc(ligne: &str) -> String {
    let mots: Vec<&str> = ligne.split_whitespace().collect();
    if !mots.iter().any(|m| matches!(*m, "machine" | "default")) {
        return ligne.to_owned();
    }
    let mut sortie = String::with_capacity(ligne.len());
    let mut reste = ligne;
    let mut masquer_le_suivant = false;
    while !reste.is_empty() {
        let blancs = reste.len() - reste.trim_start().len();
        sortie.push_str(&reste[..blancs]);
        reste = &reste[blancs..];
        let n = reste.find([' ', '\t']).unwrap_or(reste.len());
        let mot = &reste[..n];
        if masquer_le_suivant && !mot.is_empty() {
            sortie.push_str(MASQUE);
            masquer_le_suivant = false;
        } else {
            sortie.push_str(mot);
            masquer_le_suivant = matches!(
                mot.to_ascii_lowercase().as_str(),
                "password" | "passwd" | "account"
            );
        }
        reste = &reste[n..];
    }
    sortie
}

/// `.pgpass` : `hôte:port:base:utilisateur:motdepasse`, le mot de passe pouvant
/// porter des `:` protégés par `\`. On masque tout après le quatrième `:`.
fn masquer_pgpass(ligne: &str) -> String {
    if ligne.contains([' ', '\t']) {
        return ligne.to_owned();
    }
    let mut vus = 0;
    let mut precedent_echappe = false;
    let mut seps = [0usize; 4];
    for (i, c) in ligne.char_indices() {
        if c == ':' && !precedent_echappe {
            seps[vus] = i;
            vus += 1;
            if vus == 4 {
                break;
            }
        }
        precedent_echappe = c == '\\' && !precedent_echappe;
    }
    if vus < 4 || seps[3] + 1 >= ligne.len() {
        return ligne.to_owned();
    }
    let hote = &ligne[..seps[0]];
    let port = &ligne[seps[0] + 1..seps[1]];
    if hote.is_empty()
        || hote.bytes().all(|c| c.is_ascii_digit())
        || !(port == "*" || (!port.is_empty() && port.bytes().all(|c| c.is_ascii_digit())))
    {
        return ligne.to_owned();
    }
    format!("{}{MASQUE}", &ligne[..=seps[3]])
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
    // Stripe, Vault, clé Google.
    if (mot.starts_with("sk_live_") || mot.starts_with("rk_live_")) && mot.len() >= 8 + 16 {
        return true;
    }
    if mot.starts_with("hvs.") && mot.len() >= 4 + 20 {
        return true;
    }
    if mot.starts_with("AIza") && mot.len() >= 39 {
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

/// Un caractère de base64 (standard ou URL), `=` compris.
fn est_base64(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'_' | b'-')
}

/// Masque les jetons connus. Rend aussi si le dernier mot de la ligne en est
/// un et touche la fin de la ligne.
fn masquer_jetons(ligne: &str) -> (String, bool) {
    let b = ligne.as_bytes();
    let mut sortie = String::with_capacity(ligne.len());
    let mut i = 0;
    let mut fin_masquee = false;
    while i < b.len() {
        if est_nom(b[i]) {
            let mut j = i;
            while j < b.len() && est_nom(b[j]) {
                j += 1;
            }
            let mot = &ligne[i..j];
            // « -----BEGIN » en base64 (secret Kubernetes, clé sur une ligne)
            // et JSON en base64 sans point (`.dockerconfigjson`) : on prend
            // toute la suite de base64, `+`, `/` et `=` compris.
            let base64 = mot.starts_with("LS0tLS1CRUdJTi")
                || (mot.starts_with("eyJ") && mot.len() >= 20 && !mot.contains('.'));
            if base64 {
                while j < b.len() && est_base64(b[j]) {
                    j += 1;
                }
            }
            if base64 || est_jeton(mot) {
                sortie.push_str(MASQUE);
                fin_masquee = j == b.len();
            } else {
                sortie.push_str(mot);
                fin_masquee = false;
            }
            i = j;
        } else {
            // Un caractère entier : on ne coupe pas un caractère multi-octet.
            let n = ligne[i..].chars().next().map_or(1, char::len_utf8);
            sortie.push_str(&ligne[i..i + n]);
            i += n;
            fin_masquee = false;
        }
    }
    (sortie, fin_masquee)
}

fn nom_secret(nom: &str, liste: &[&str]) -> bool {
    let n = nom.to_ascii_lowercase();
    liste.iter().any(|f| n.contains(f))
}

/// Où finit la valeur qui commence en `debut`, et sa guillemet (`true` si elle
/// est fermée). Entre guillemets : à la guillemet fermante, sans compter celles
/// qu'une barre oblique protège. Sinon : à la fin de la ligne si `longue` (un
/// mot de passe peut avoir des espaces), ou à la `,` / `}` d'un JSON ; ou au
/// premier blanc.
fn fin_de_valeur(
    oct: &[u8],
    debut: usize,
    longue: bool,
    json: bool,
) -> (usize, Option<(char, bool)>) {
    let premier = oct[debut];
    if matches!(premier, b'"' | b'\'') {
        let mut k = debut + 1;
        while k < oct.len() {
            if oct[k] == b'\\' {
                k += 2;
            } else if oct[k] == premier {
                return (k + 1, Some((premier as char, true)));
            } else {
                k += 1;
            }
        }
        return (oct.len(), Some((premier as char, false)));
    }
    let rang = if longue && json {
        oct[debut..].iter().position(|&c| matches!(c, b',' | b'}'))
    } else if longue {
        None
    } else {
        oct[debut..].iter().position(|&c| matches!(c, b' ' | b'\t'))
    };
    (rang.map_or(oct.len(), |r| debut + r), None)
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
        let espace_avant = fin_nom < pos;
        let nom_entre_guillemets = fin_nom > copie && matches!(oct[fin_nom - 1], b'"' | b'\'');
        if nom_entre_guillemets {
            fin_nom -= 1;
        }
        let mut debut_nom = fin_nom;
        while debut_nom > copie && est_nom(oct[debut_nom - 1]) {
            debut_nom -= 1;
        }
        let nom = &ligne[debut_nom..fin_nom];
        if debut_nom == fin_nom || !nom_secret(nom, NOMS_SECRETS) {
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
        // Indicateur de scalaire de bloc YAML : la valeur est sur les lignes
        // suivantes (`scalaire_secret`).
        if sep == b':' && scalaire_secret(ligne).is_some() {
            break;
        }
        // Le schéma d'un en-tête reste lisible : `Authorization: Bearer ••••`.
        if sep == b':' {
            let reste = &ligne[debut_val..];
            if let Some((schema, suite)) = reste.split_once(' ') {
                if !suite.trim().is_empty()
                    && SCHEMAS.contains(&schema.to_ascii_lowercase().as_str())
                {
                    debut_val += schema.len() + 1;
                }
            }
        }
        // Le répertoire courant, pas un mot de passe : `PWD` en capitales,
        // suivi d'un chemin. `Pwd=` d'une chaîne de connexion est un secret.
        if matches!(nom, "PWD" | "OLDPWD") && matches!(oct[debut_val], b'/' | b'~') {
            pos += 1;
            continue;
        }
        let espace_autour = espace_avant || debut_val > pos + 1;
        let (fin, guillemet) = fin_de_valeur(
            oct,
            debut_val,
            sep == b':' || espace_autour,
            nom_entre_guillemets,
        );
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
        copie = fin.min(oct.len());
        pos = copie;
    }
    sortie.push_str(&ligne[copie..]);
    sortie
}
