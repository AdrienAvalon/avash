//! Les formes courantes où le mot de passe n'est ni collé à son nom par un `=`
//! ni l'argument d'une option longue : `$password = "…"` (PowerShell),
//! `ConvertTo-SecureString "…"`, `set -gx NOM …` et `setx NOM …`,
//! `IDENTIFIED BY '…'` (SQL), `plink -pw …`.

use super::{
    allure_d_option, mots, nom_de_secret, nu, redirection, variable_de_cle, Lecture, Plage, MASQUE,
};

/// Les plages à masquer. `sortie` : un texte affiché, où `set password …` est
/// une phrase et non une commande.
pub(super) fn plages(commande: &str, sortie: bool) -> Vec<Plage> {
    let mut plages = Vec::new();
    egal_espace(commande, &mut plages);
    chaine_securisee(commande, &mut plages);
    sql(commande, &mut plages);
    if !sortie {
        par_mots(commande, &mut plages);
        par_programme(commande, &mut plages);
    }
    plages.sort_by_key(|p| p.0);
    // Deux règles peuvent viser la même valeur (`SET PASSWORD = '…'`).
    plages.dedup_by(|b, a| {
        let chevauche = b.0 < a.1;
        if chevauche {
            a.1 = a.1.max(b.1);
        }
        chevauche
    });
    plages
}

fn est_nom(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | ':')
}

fn secret(nom: &str) -> bool {
    nom_de_secret(nom) || variable_de_cle(nom)
}

/// L'intérieur de la chaîne qui s'ouvre au début de `texte`, une barre oblique
/// inverse devant le guillemet admise (`\"…\"`) ; bornes relatives à `texte`.
fn chaine(texte: &str) -> Option<(usize, usize)> {
    let saut = usize::from(texte.starts_with('\\'));
    let guillemet = texte[saut..]
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\''))?;
    let debut = saut + 1;
    let fin = texte[debut..]
        .find(guillemet)
        .map_or(texte.len(), |k| debut + k);
    let fin = fin - usize::from(saut == 1 && texte[debut..fin].ends_with('\\'));
    (fin > debut).then_some((debut, fin))
}

fn fin_de_mot(texte: &str) -> usize {
    texte
        .find(|c: char| c.is_whitespace() || matches!(c, ';' | '"' | '\'' | '|' | '&' | ')'))
        .unwrap_or(texte.len())
}

fn saute_blancs(texte: &str, i: usize) -> usize {
    texte.len() - texte[i..].trim_start().len()
}

/// `NOM = valeur`, avec un blanc d'un côté au moins du `=`. Sans aucun blanc,
/// `affectation_secrete` s'en charge.
fn egal_espace(commande: &str, plages: &mut Vec<Plage>) {
    for (i, _) in commande.match_indices('=') {
        let avant = commande[..i].trim_end();
        // `$x += "…"`, `"$x" = "…"` : le nom est derrière.
        let avant = avant.strip_suffix('+').map_or(avant, str::trim_end);
        let avant = avant.trim_end_matches(['"', '\'', '}']);
        let nom = &avant[avant.rfind(|c| !est_nom(c)).map_or(0, |k| {
            k + avant[k..].chars().next().map_or(1, char::len_utf8)
        })..];
        if nom.is_empty() || !secret(nom) {
            continue;
        }
        let variable = avant[..avant.len() - nom.len()].ends_with(['$', '{']);
        let colle_avant = !commande[..i].ends_with(char::is_whitespace);
        let debut = saute_blancs(commande, i + 1);
        let colle_apres = debut == i + 1;
        if colle_avant && (colle_apres || !variable) {
            continue;
        }
        let valeur = &commande[debut..];
        if let Some((d, f)) = chaine(valeur) {
            plages.push((debut + d, debut + f, MASQUE.to_owned()));
            continue;
        }
        // Sans guillemets : une variable ou une commande n'est pas un secret, et
        // PowerShell n'écrit ainsi que des nombres.
        let fin = fin_de_mot(valeur);
        let premier = valeur.chars().next();
        let litteral = premier.is_some_and(|c| {
            if variable {
                c.is_ascii_digit()
            } else {
                !matches!(c, '$' | '(' | '-' | '=' | '`' | '<' | '>')
            }
        });
        if litteral && !colle_apres && fin > 0 {
            plages.push((debut, debut + fin, MASQUE.to_owned()));
        }
    }
}

/// `ConvertTo-SecureString [-String] "…" [-AsPlainText -Force]`, ou la valeur
/// envoyée par un tube.
fn chaine_securisee(commande: &str, plages: &mut Vec<Plage>) {
    const NOM: &str = "convertto-securestring";
    let bas = commande.to_ascii_lowercase();
    for (i, _) in bas.match_indices(NOM) {
        let mut p = saute_blancs(commande, i + NOM.len());
        // Il en a trois ; au-delà, une ligne hostile se relirait sans fin.
        for _ in 0..4 {
            if !commande[p..].starts_with('-') {
                break;
            }
            p += fin_de_mot(&commande[p..]);
            p = saute_blancs(commande, p);
        }
        let suite = &commande[p..];
        if let Some((d, f)) = chaine(suite) {
            plages.push((p + d, p + f, MASQUE.to_owned()));
        } else if suite.starts_with(|c: char| c.is_alphanumeric()) {
            plages.push((p, p + fin_de_mot(suite), MASQUE.to_owned()));
        }
        let Some(tube) = commande[..i].trim_end().strip_suffix('|') else {
            continue;
        };
        let source = tube.trim_end();
        if let Some(q) = source.chars().last().filter(|c| matches!(c, '"' | '\'')) {
            let fin = source.len() - 1;
            if let Some(debut) = source[..fin].rfind(q).filter(|d| d + 1 < fin) {
                plages.push((debut + 1, fin, MASQUE.to_owned()));
            }
        }
    }
}

/// `IDENTIFIED BY '…'`, `IDENTIFIED WITH … BY '…'`, `PASSWORD '…'`,
/// `SET PASSWORD FOR … = '…'`.
fn sql(commande: &str, plages: &mut Vec<Plage>) {
    let bas = commande.to_ascii_lowercase();
    let isole = |i: usize, fin: usize| {
        !bas[..i].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            && !bas[fin..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
    };
    for (i, m) in bas.match_indices("identified") {
        if !isole(i, i + m.len()) {
            continue;
        }
        let Some(by) = bas[i..].find(" by ").map(|k| i + k + 4) else {
            continue;
        };
        // Un autre ordre SQL commence avant ce `by`.
        if bas[i..by].contains(';') {
            continue;
        }
        let p = saute_blancs(commande, by);
        let suite = &commande[p..];
        if let Some((d, f)) = chaine(suite) {
            plages.push((p + d, p + f, MASQUE.to_owned()));
        } else if !bas[p..].starts_with("password") && fin_de_mot(suite) > 0 {
            plages.push((p, p + fin_de_mot(suite), MASQUE.to_owned()));
        }
    }
    for (i, m) in bas.match_indices("password") {
        let fin = i + m.len();
        if !isole(i, fin) {
            continue;
        }
        let mut p = saute_blancs(commande, fin);
        if bas[p..].starts_with("for ") {
            let Some(egal) = bas[p..].find('=') else {
                continue;
            };
            p += egal;
        }
        while commande[p..].starts_with(['=', '(']) {
            p = saute_blancs(commande, p + 1);
        }
        // `"password" 'fichier'` : ce guillemet ferme, il n'ouvre pas. Et
        // `password='…'`, collé, est une affectation déjà lue.
        let colle = commande[fin..].starts_with('=')
            && !commande[fin + 1..].starts_with(char::is_whitespace);
        // `"password " fichier` : le guillemet ferme aussi, une espace plus loin.
        let guillemet = commande[p..].trim_start_matches('\\').chars().next();
        let ferme = matches!(guillemet, Some('"' | '\''))
            && super::guillemet_ouvert(&commande[..i])
                .is_some_and(|g| g.en_prose && Some(g.guillemet) == guillemet)
            && !commande[p..].starts_with('\\');
        if p == fin || colle || ferme {
            continue;
        }
        if let Some((d, f)) = chaine(&commande[p..]) {
            plages.push((p + d, p + f, MASQUE.to_owned()));
        }
    }
}

/// Le nom d'un programme, sans chemin ni `.exe`.
fn programme(mot: &str) -> String {
    let nom = nu(mot).rsplit(['/', '\\']).next().unwrap_or_default();
    let nom = nom.to_ascii_lowercase();
    nom.strip_suffix(".exe").map_or(nom.clone(), str::to_owned)
}

/// L'option courte qui porte le mot de passe de `programme`.
fn option_de(programme: &str) -> Option<&'static str> {
    match programme {
        "plink" | "pscp" | "psftp" | "putty" | "kitty" => Some("-pw"),
        "ldapsearch" | "ldapmodify" | "ldapadd" | "ldapdelete" | "ldapwhoami" | "ldappasswd"
        | "ldapcompare" | "ldapmodrdn" => Some("-w"),
        "sqlcmd" | "bcp" | "osql" => Some("-P"),
        _ => None,
    }
}

const SAMBA: &[&str] = &["smbclient", "rpcclient", "net", "smbget", "smbmap", "wmic"];
const BUREAUX: &[&str] = &[
    "xfreerdp",
    "xfreerdp3",
    "wlfreerdp",
    "sdl-freerdp",
    "wfreerdp",
];

fn par_mots(commande: &str, plages: &mut Vec<Plage>) {
    let positions = mots(commande, Lecture::Shell);
    let texte = |k: usize| &commande[positions[k].0..positions[k].1];
    let separateur = |m: &str| matches!(m, "|" | ";" | ";;" | "&&" | "||" | "&" | "|&");
    let mut option = None;
    let (mut samba, mut bureau) = (false, false);
    let mut i = 0;
    while i < positions.len() {
        let mot = texte(i);
        let (debut, fin) = positions[i];
        let suivant = (i + 1 < positions.len()).then(|| texte(i + 1));
        i += 1;
        if separateur(mot) {
            option = None;
            (samba, bureau) = (false, false);
            continue;
        }
        let nom = programme(mot);
        option = option_de(&nom).or(option);
        samba |= SAMBA.contains(&nom.as_str());
        bureau |= BUREAUX.contains(&nom.as_str());
        if let Some(reste) = option.and_then(|o| mot.strip_prefix(o)) {
            if !reste.is_empty() && option != Some("-pw") {
                plages.push((fin - reste.len(), fin, MASQUE.to_owned()));
            } else if reste.is_empty() && suivant.is_some_and(|s| !separateur(s)) {
                plages.push((positions[i].0, positions[i].1, MASQUE.to_owned()));
                i += 1;
            }
            continue;
        }
        if samba && !mot.starts_with("//") {
            if let Some(p) = mot.find('%').filter(|p| p + 1 < mot.len()) {
                plages.push((debut + p + 1, fin, MASQUE.to_owned()));
            }
        }
        if bureau && mot.len() > 3 && (mot.starts_with("/p:") || mot.starts_with("/gp:")) {
            let p = mot.find(':').map_or(0, |p| p + 1);
            plages.push((debut + p, fin, MASQUE.to_owned()));
        }
        if nom == "set" || nom == "setx" {
            i = valeur_de_set(commande, &positions, i, plages);
        }
    }
}

/// Comment une option porte le mot de passe de son programme.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Forme {
    /// `-P X`, `-PX`, ou en fin de groupe : `-rP X`.
    Suit,
    /// `-p X`, mais `-p` seul demande le mot de passe à l'invite.
    SuitOuInvite,
    /// `-pX` seulement : séparé, ce qui suit est un argument.
    Collee,
}

/// Les options d'une lettre qui portent un mot de passe, chez les programmes où
/// elles ne veulent rien dire d'autre.
fn options_de_tete(tete: &str) -> &'static [(char, Forme)] {
    match tete {
        "mongo" | "mongosh" | "mongodump" | "mongorestore" | "mongoexport" | "mongoimport" => {
            &[('p', Forme::SuitOuInvite)]
        }
        "twine" | "psexec" | "psexec64" => &[('p', Forme::Suit)],
        "zip" | "unzip" | "ipmitool" => &[('P', Forme::Suit)],
        "7z" | "7za" | "7zr" | "7zz" => &[('p', Forme::Collee)],
        "ssh-keygen" => &[('N', Forme::Suit), ('P', Forme::Suit)],
        _ => &[],
    }
}

/// Les programmes devant la commande qu'ils lancent.
const PREFIXES: &[&str] = &[
    "sudo", "doas", "env", "nohup", "time", "command", "exec", "nice", "winpty",
];

/// Les mots de passe portés par une option qui n'a ce sens que chez un programme
/// donné. Il doit être celui que la commande lance, et non un mot de plus : `-p`
/// est un port pour `ssh` et `docker run`, quel que soit le nom de l'hôte ou du
/// conteneur.
fn par_programme(commande: &str, plages: &mut Vec<Plage>) {
    let positions = mots(commande, Lecture::Shell);
    let texte = |k: usize| &commande[positions[k].0..positions[k].1];
    let mut debut = 0;
    while debut < positions.len() {
        let fin = (debut..positions.len())
            .find(|&k| matches!(texte(k), "|" | ";" | ";;" | "&&" | "||" | "&" | "|&"))
            .unwrap_or(positions.len());
        if let Some(rang) = rang_de_tete(debut, fin, &texte) {
            let segment = &positions[rang..fin];
            segment_de_programme(commande, segment, plages);
        }
        debut = fin + 1;
    }
}

/// Le rang du programme qu'un segment lance : après les affectations, `sudo -u
/// root`, `docker exec -it conteneur` ou `kubectl exec pod --`.
fn rang_de_tete<'a>(debut: usize, fin: usize, texte: &impl Fn(usize) -> &'a str) -> Option<usize> {
    let mut k = debut;
    while k < fin {
        let mot = nu(texte(k));
        let nom = programme(mot);
        if PREFIXES.contains(&nom.as_str()) {
            k += 1;
            while k < fin && texte(k).starts_with('-') {
                let avec_valeur: &[&str] = match nom.as_str() {
                    "sudo" => &["-u", "-g", "-h", "-p", "-C", "-D", "-R", "-T", "-r", "-t"],
                    "doas" | "env" => &["-u", "-C"],
                    "nice" => &["-n"],
                    _ => &[],
                };
                k += if avec_valeur.contains(&texte(k)) {
                    2
                } else {
                    1
                };
            }
        } else if matches!(
            nom.as_str(),
            "docker" | "podman" | "nerdctl" | "kubectl" | "oc"
        ) {
            let exec = (k + 1..fin).find(|&j| texte(j) == "exec");
            let Some(exec) = exec else { return Some(k) };
            if let Some(tirets) = (exec..fin).find(|&j| texte(j) == "--") {
                k = tirets + 1;
                continue;
            }
            k = exec + 1;
            while k < fin && texte(k).starts_with('-') {
                let valeur = matches!(texte(k), "-e" | "-u" | "-w" | "-n" | "-c");
                k += if valeur { 2 } else { 1 };
            }
            k += 1; // le conteneur
        } else if mot.contains('=') && !mot.starts_with('-') {
            k += 1;
        } else {
            return Some(k);
        }
    }
    None
}

/// Les secrets d'un segment dont le premier mot est le programme.
fn segment_de_programme(commande: &str, segment: &[(usize, usize)], plages: &mut Vec<Plage>) {
    let texte = |k: usize| &commande[segment[k].0..segment[k].1];
    let nom = programme(texte(0));
    let mut masquer = |k: usize, saut: usize| {
        let (d, f) = segment[k];
        // Une valeur vide (`ssh-keygen -N ''`) ne cache rien, et le dire est utile.
        if !nu(&commande[d + saut..f]).is_empty() {
            plages.push((d + saut, f, MASQUE.to_owned()));
        }
    };
    let valeur = |k: usize| k < segment.len() && redirection(texte(k)).is_none();
    let options = match nom.as_str() {
        "az" if (1..segment.len()).any(|k| texte(k) == "login") => &[('p', Forme::Suit)][..],
        autre => options_de_tete(autre),
    };
    let mut k = 1;
    while k < segment.len() {
        let mot = texte(k);
        k += 1;
        match nom.as_str() {
            // Un fichier (`-b cookies.txt`) n'a pas de `=`.
            "curl" => {
                let suit = mot == "--cookie" || court(mot, 'b', "sSkLfivIgG") == Some(mot.len());
                if suit && valeur(k) && texte(k).contains('=') {
                    masquer(k, 0);
                    k += 1;
                } else if let Some(p) = mot
                    .strip_prefix("--cookie=")
                    .or_else(|| court(mot, 'b', "sSkLfivIgG").map(|p| &mot[p..]))
                    .filter(|v| v.contains('='))
                {
                    masquer(k - 1, mot.len() - p.len());
                }
                continue;
            }
            "wmic" | "cmdkey" => {
                let bas = mot.to_ascii_lowercase();
                if let Some(o) = ["/password:", "/pass:"]
                    .iter()
                    .find(|o| bas.starts_with(*o))
                {
                    masquer(k - 1, o.len());
                }
                continue;
            }
            "mysqladmin" | "mariadb-admin" => {
                if mot == "password" && valeur(k) && !allure_d_option(texte(k)) {
                    masquer(k, 0);
                    k += 1;
                }
                continue;
            }
            // Équipements réseau : `enable secret [level 15] [5] X`.
            "enable" => {
                if k == 2 && matches!(mot, "secret" | "password") && valeur(segment.len() - 1) {
                    if segment.len() > 2 {
                        masquer(segment.len() - 1, 0);
                    }
                    return;
                }
                continue;
            }
            _ => {}
        }
        for &(lettre, forme) in options {
            let Some(p) = court(mot, lettre, "").or_else(|| {
                // `zip -rP X` : la lettre finit un groupe.
                (forme == Forme::Suit && groupe_fini_par(mot, lettre)).then_some(mot.len())
            }) else {
                continue;
            };
            if p < mot.len() {
                masquer(k - 1, p);
            } else if valeur(k)
                && match forme {
                    Forme::Suit => true,
                    Forme::SuitOuInvite => !allure_d_option(texte(k)),
                    Forme::Collee => false,
                }
            {
                masquer(k, 0);
                k += 1;
            }
            break;
        }
    }
}

/// Où commence la valeur collée à l'option `lettre` dans `mot` (sa fin si rien
/// n'est collé), des lettres de `drapeaux` admises devant elle.
fn court(mot: &str, lettre: char, drapeaux: &str) -> Option<usize> {
    let groupe = mot.strip_prefix('-').filter(|g| !g.starts_with('-'))?;
    let p = groupe.find(|c| !drapeaux.contains(c))?;
    groupe[p..].starts_with(lettre).then_some(p + 2)
}

fn groupe_fini_par(mot: &str, lettre: char) -> bool {
    mot.strip_prefix('-').is_some_and(|g| {
        g.ends_with(lettre) && g.len() > 1 && g.chars().all(|c| c.is_ascii_alphabetic())
    })
}

/// Après `set` (fish, `aws configure set`) ou `setx` : ce qui suit un nom de
/// secret, jusqu'à la fin de la commande. Rend le rang où la lecture reprend.
fn valeur_de_set(
    commande: &str,
    positions: &[(usize, usize)],
    debut: usize,
    plages: &mut Vec<Plage>,
) -> usize {
    let texte = |k: usize| &commande[positions[k].0..positions[k].1];
    let option = |m: &str| m.starts_with('-') && !m.contains('=');
    let mut i = debut;
    while i < positions.len() && option(texte(i)) {
        i += 1;
    }
    let nomme = i < positions.len() && {
        let nom = nu(texte(i));
        !nom.is_empty() && nom.chars().all(est_nom) && secret(nom)
    };
    if !nomme {
        return debut;
    }
    i += 1;
    while i < positions.len() {
        let mot = texte(i);
        if matches!(mot, "|" | ";" | ";;" | "&&" | "||" | "&" | "|&") || redirection(mot).is_some()
        {
            break;
        }
        if mot != "=" && !option(mot) {
            plages.push((positions[i].0, positions[i].1, MASQUE.to_owned()));
        }
        i += 1;
    }
    i
}
