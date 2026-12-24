//! Les fichiers que désigne un `Include` de `~/.ssh/config`, comme OpenSSH les
//! trouve : `~`, `${VARIABLE}`, jetons, puis `glob(3)`.

use std::path::{Component, Path, PathBuf};

/// Ce que désigne un motif d'`Include`.
pub(crate) enum Cible {
    /// Les fichiers trouvés, dans l'ordre où `ssh` les lit. Aucun : `ssh` ne dit
    /// rien non plus.
    Fichiers(Vec<PathBuf>),
    /// Avash ne sait pas quel fichier `ssh` lirait (`~autre/`, `%h`).
    Inconnue,
}

/// Développe un motif d'`Include` en liste de fichiers existants. `base` est
/// `~/.ssh`, d'où part un chemin relatif.
pub(crate) fn trouver(motif: &str, base: &Path) -> Cible {
    let Some(motif) = developper(motif) else {
        return Cible::Inconnue;
    };
    let Some(motif) = motif else {
        // Une variable absente : `ssh` ignore cet `Include`.
        return Cible::Fichiers(Vec::new());
    };
    // `~moi/` vaut `~/`. Le dossier d'un autre compte n'est pas connu d'ici.
    let moi = format!("~{}/", crate::ssh::current_username());
    let personnel = motif
        .strip_prefix("~/")
        .or_else(|| motif.strip_prefix(&moi))
        .or_else(|| cfg!(windows).then(|| motif.strip_prefix("~\\")).flatten());
    let chemin = if let Some(reste) = personnel {
        crate::repertoire_personnel()
            .unwrap_or_else(|| base.to_path_buf())
            .join(reste)
    } else if motif.starts_with('~') {
        return Cible::Inconnue;
    } else {
        // Un chemin absolu remplace la base.
        base.join(&motif)
    };
    Cible::Fichiers(fichiers(&chemin))
}

/// Remplace `${VARIABLE}` et les jetons qui ne dépendent pas de l'hôte (`%d`,
/// `%u`, `%%`). `None` s'il en reste un autre ; `Some(None)` si une variable
/// n'existe pas.
#[allow(clippy::option_option)]
fn developper(motif: &str) -> Option<Option<String>> {
    if !motif.contains(['%', '$']) {
        return Some(Some(motif.to_owned()));
    }
    let mut texte = String::new();
    let mut reste = motif;
    while let Some((avant, apres)) = reste.split_once("${") {
        let (nom, suite) = apres.split_once('}')?;
        let Ok(valeur) = std::env::var(nom) else {
            return Some(None);
        };
        texte.push_str(avant);
        texte.push_str(&valeur);
        reste = suite;
    }
    texte.push_str(reste);
    let inconnu = std::cell::Cell::new(false);
    let texte = crate::developper_jetons(&texte, |j| match j {
        'd' => crate::repertoire_personnel().map(|p| p.display().to_string()),
        'u' => Some(crate::ssh::current_username()),
        _ => {
            inconnu.set(true);
            None
        }
    });
    (!inconnu.get()).then_some(Some(texte))
}

fn fichiers(chemin: &Path) -> Vec<PathBuf> {
    // Un motif peut porter sur un répertoire (`sites/*/config`) : on développe
    // composant par composant, à la main plutôt que d'ajouter une dépendance de
    // glob pour ce seul usage.
    let composants: Vec<_> = chemin.components().collect();
    let mut trouves = vec![PathBuf::new()];
    for (i, c) in composants.iter().enumerate() {
        let motif = c.as_os_str().to_string_lossy();
        // Un préfixe Windows (`\\?\C:`) porte un `?` qui n'est pas un joker.
        let joker = matches!(c, Component::Normal(_)) && motif.contains(['*', '?', '[', '\\']);
        if !joker {
            for p in &mut trouves {
                p.push(c);
            }
            continue;
        }
        let dernier = i + 1 == composants.len();
        let motif = Motif::lire(&motif);
        trouves = trouves
            .iter()
            .filter_map(|dir| std::fs::read_dir(dir).ok())
            .flatten()
            .filter_map(std::result::Result::ok)
            .filter(|e| motif.convient(&e.file_name().to_string_lossy()))
            .map(|e| e.path())
            .filter(|p| dernier || p.is_dir())
            .collect();
        if !dernier {
            trier(&mut trouves);
            trouves.truncate(crate::MAX_INCLUDE_FICHIERS);
        }
    }
    trouves.retain(|p| p.is_file());
    trier(&mut trouves);
    trouves
}

/// L'ordre de `glob(3)` : les chemins entiers, octet par octet. Celui de `Path`
/// compare composant par composant et mettrait `a/x` avant `a-b/x`.
fn trier(chemins: &mut [PathBuf]) {
    chemins.sort_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
}

/// Un motif de `glob(3)` pour un nom de fichier : `*`, `?`, `[a-z]`, `[!a-z]`,
/// `[[:digit:]]`, et `\` devant un caractère pris tel quel.
struct Motif(Vec<Jeton>);

enum Jeton {
    Etoile,
    Un,
    Lettre(char),
    Classe { sauf: bool, dans: Vec<Portee> },
}

enum Portee {
    De(char, char),
    Nommee(fn(&char) -> bool),
}

impl Motif {
    fn lire(motif: &str) -> Self {
        let c: Vec<char> = motif.chars().collect();
        let mut jetons = Vec::new();
        let mut i = 0;
        while i < c.len() {
            let (jeton, apres) = match c[i] {
                '*' => (Jeton::Etoile, i + 1),
                '?' => (Jeton::Un, i + 1),
                '\\' if i + 1 < c.len() => (Jeton::Lettre(c[i + 1]), i + 2),
                // Un crochet que rien ne referme est une lettre comme une autre.
                '[' => classe(&c, i).unwrap_or((Jeton::Lettre('['), i + 1)),
                autre => (Jeton::Lettre(autre), i + 1),
            };
            jetons.push(jeton);
            i = apres;
        }
        Self(jetons)
    }

    /// Même balayage que [`crate::glob_match`] : un seul point de repli, donc
    /// jamais de retour arrière exponentiel.
    fn convient(&self, nom: &str) -> bool {
        // Un fichier caché ne se trouve que par un motif qui commence par un
        // point : une vieille copie `.web.conf.sauve` n'est pas lue par `*`.
        if nom.starts_with('.') && !matches!(self.0.first(), Some(Jeton::Lettre('.'))) {
            return false;
        }
        let (p, n): (_, Vec<char>) = (&self.0, nom.chars().collect());
        let (mut pi, mut ni) = (0, 0);
        let mut etoile: Option<usize> = None;
        let mut repli = 0;
        while ni < n.len() {
            if matches!(p.get(pi), Some(Jeton::Etoile)) {
                etoile = Some(pi);
                repli = ni;
                pi += 1;
            } else if p.get(pi).is_some_and(|j| j.accepte(n[ni])) {
                pi += 1;
                ni += 1;
            } else if let Some(e) = etoile {
                pi = e + 1;
                repli += 1;
                ni = repli;
            } else {
                return false;
            }
        }
        p[pi..].iter().all(|j| matches!(j, Jeton::Etoile))
    }
}

impl Jeton {
    fn accepte(&self, c: char) -> bool {
        match self {
            Jeton::Etoile => false,
            Jeton::Un => true,
            Jeton::Lettre(l) => *l == c,
            Jeton::Classe { sauf, dans } => {
                *sauf
                    != dans.iter().any(|p| match p {
                        Portee::De(a, b) => (*a..=*b).contains(&c),
                        Portee::Nommee(est) => est(&c),
                    })
            }
        }
    }
}

/// La classe ouverte en `c[debut]`, et le rang qui la suit.
fn classe(c: &[char], debut: usize) -> Option<(Jeton, usize)> {
    let mut i = debut + 1;
    let sauf = matches!(c.get(i), Some('!' | '^'));
    i += usize::from(sauf);
    let premier = i;
    let mut dans = Vec::new();
    loop {
        match *c.get(i)? {
            ']' if i > premier => return Some((Jeton::Classe { sauf, dans }, i + 1)),
            '[' if c.get(i + 1) == Some(&':') => {
                let fin =
                    (i + 2..c.len().saturating_sub(1)).find(|&f| c[f] == ':' && c[f + 1] == ']')?;
                let nom: String = c[i + 2..fin].iter().collect();
                dans.push(Portee::Nommee(nommee(&nom)?));
                i = fin + 2;
            }
            _ => {
                let (de, apres) = lettre(c, i)?;
                let borne = (c.get(apres) == Some(&'-') && c.get(apres + 1) != Some(&']'))
                    .then(|| lettre(c, apres + 1))
                    .flatten();
                let (a, apres) = borne.unwrap_or((de, apres));
                dans.push(Portee::De(de, a));
                i = apres;
            }
        }
    }
}

/// Une lettre d'une classe, `\` compris.
fn lettre(c: &[char], i: usize) -> Option<(char, usize)> {
    match c.get(i)? {
        '\\' => Some((*c.get(i + 1)?, i + 2)),
        l => Some((*l, i + 1)),
    }
}

fn nommee(nom: &str) -> Option<fn(&char) -> bool> {
    Some(match nom {
        "digit" => char::is_ascii_digit,
        "alpha" => char::is_ascii_alphabetic,
        "alnum" => char::is_ascii_alphanumeric,
        "lower" => char::is_ascii_lowercase,
        "upper" => char::is_ascii_uppercase,
        "punct" => char::is_ascii_punctuation,
        "xdigit" => char::is_ascii_hexdigit,
        "space" => char::is_ascii_whitespace,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_motif_d_include_se_lit_comme_glob() {
        let oui = |m: &str, n: &str| assert!(Motif::lire(m).convient(n), "{m} doit prendre {n}");
        let non = |m: &str, n: &str| assert!(!Motif::lire(m).convient(n), "{m} prend {n}");
        oui("[0-9]*.conf", "10-web.conf");
        non("[0-9]*.conf", "web.conf");
        oui("[!0-9]*", "web");
        oui("[^0-9]*", "web");
        non("[!0-9]*", "1web");
        oui("[]a]x", "]x");
        oui("[a-]x", "-x");
        oui("[[:digit:][:upper:]]?", "7é");
        oui("[", "[");
        oui("a[b", "a[b");
        oui(r"\*x", "*x");
        non(r"\*x", "ax");
        oui("*", "web.conf");
        non("*", ".web.conf.sauve");
        non("?web", ".web");
        non("[.]web", ".web");
        oui(".*", ".web");
        non("*.conf", "web.conf~");
    }

    #[test]
    fn l_ordre_est_celui_des_chemins_entiers() {
        let mut v = [PathBuf::from("a/x"), PathBuf::from("a-b/x")];
        trier(&mut v);
        assert_eq!(v, [PathBuf::from("a-b/x"), PathBuf::from("a/x")]);
    }

    /// Un jeton qu'Avash ne développe pas ici est dit, pas passé sous silence.
    #[test]
    fn un_motif_qu_on_ne_sait_pas_suivre_est_inconnu() {
        let base = Path::new("/nulle/part");
        for m in ["%h.conf", "~autre/conf", "${NON_FERMEE"] {
            assert!(matches!(trouver(m, base), Cible::Inconnue), "{m}");
        }
        for m in [
            "absent",
            "~/absent-avash",
            "%d/absent-avash",
            "${AVASH_ABSENTE}/x",
            "a%%b",
        ] {
            assert!(
                matches!(trouver(m, base), Cible::Fichiers(f) if f.is_empty()),
                "{m}"
            );
        }
        // `~moi/` vaut `~/`.
        let moi = format!("~{}/absent-avash", crate::ssh::current_username());
        assert!(matches!(trouver(&moi, base), Cible::Fichiers(f) if f.is_empty()));
    }
}
