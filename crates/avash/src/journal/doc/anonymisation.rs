//! La procédure réutilisable (conception 6.8) : les noms d'hôtes, les
//! alias, les adresses IP et les noms d'utilisateurs de l'intervention sont
//! remplacés par `<SERVER_n>`, `<IP_n>`, `<USER_n>`.
//!
//! - **Ce qu'on cherche** : l'hôte, l'alias et l'utilisateur de chaque
//!   session (le nom court d'un hôte complet, `web01` pour
//!   `web01.client.fr`, et le compte d'un `DOMAINE\compte` ou d'un
//!   `compte@domaine`), plus **toute adresse IPv4 ou IPv6 écrite** dans un
//!   texte, même absente des sessions : `ping`, `ip addr`, un fichier de
//!   configuration montrent d'autres machines de l'intervention (fermé par
//!   défaut).
//! - **Mot entier** : un nom n'est remplacé que s'il n'est ni précédé ni
//!   suivi d'une lettre, d'un chiffre, de `_` ou de `-` (`ada` reste dans
//!   `adapter`). Le point n'est pas une frontière pour un nom
//!   (`srv-web.local` devient `<SERVER_1>.local`), mais il l'est pour une
//!   adresse (`1.10.0.0.1` n'en contient pas). Le deux-points en est une :
//!   `inet addr:10.0.0.5` (ifconfig) et `::ffff:10.0.0.5:22` (netstat) ne
//!   laissent rien passer (relecture de la tâche 6).
//! - **Casse** : comparée sans la casse ASCII (les noms d'hôtes l'ignorent,
//!   les comptes Windows aussi).
//! - **Numérotation** : à la première apparition, dans l'ordre où le rendu
//!   appelle [`Anonymiseur::morceaux`], qui suit l'ordre du document.
//!
//! Inactif (audit, procédure ordinaire), il rend le texte tel quel.

use super::modele::SessionEtapes;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Genre {
    Serveur,
    Ip,
    Utilisateur,
}

impl Genre {
    fn prefixe(self) -> &'static str {
        match self {
            Genre::Serveur => "SERVER",
            Genre::Ip => "IP",
            Genre::Utilisateur => "USER",
        }
    }

    fn rang(self) -> usize {
        match self {
            Genre::Serveur => 0,
            Genre::Ip => 1,
            Genre::Utilisateur => 2,
        }
    }
}

struct Entite {
    genre: Genre,
    valeur: String,
    marque: Option<String>,
}

/// Un morceau de texte anonymisé : du texte venu de la source, ou une marque
/// (`<SERVER_1>`), que le rendu écrit à part (en code dans le texte libre).
pub(super) enum Morceau {
    Texte(Zeroizing<String>),
    Marque(String),
}

/// Remplace hôtes, adresses et utilisateurs par des marques numérotées à leur
/// première apparition (voir le module).
pub(super) struct Anonymiseur {
    actif: bool,
    entites: Vec<Entite>,
    /// Textes cherchés et leur entité, du plus long au plus court.
    cherches: Vec<(String, usize)>,
    compteurs: [usize; 3],
    /// Les entités dans l'ordre où leur marque a été donnée.
    ordre: Vec<usize>,
}

impl Anonymiseur {
    pub(super) fn nouveau(sessions: &[SessionEtapes], actif: bool) -> Self {
        let mut a = Anonymiseur {
            actif,
            entites: Vec::new(),
            cherches: Vec::new(),
            compteurs: [0; 3],
            ordre: Vec::new(),
        };
        if !actif {
            return a;
        }
        for s in sessions {
            a.connaitre_hote(&s.resume.hote);
            a.connaitre_hote(&s.resume.alias);
            let u = s.resume.utilisateur.trim();
            if !u.is_empty() {
                let e = a.entite(Genre::Utilisateur, u);
                a.chercher(u, e);
                // `DOMAINE\compte` (RDP) et `compte@domaine` : le compte seul
                // paraît aussi (invite, chemins).
                for partie in [u.rsplit('\\').next(), u.split('@').next()]
                    .into_iter()
                    .flatten()
                {
                    if partie != u && !partie.is_empty() {
                        a.chercher(partie, e);
                    }
                }
            }
        }
        a.cherches
            .sort_by(|x, y| y.0.len().cmp(&x.0.len()).then_with(|| x.1.cmp(&y.1)));
        a
    }

    pub(super) fn actif(&self) -> bool {
        self.actif
    }

    /// La table de correspondance : (marque, valeur réelle), dans l'ordre
    /// des marques.
    pub(super) fn table(&self) -> impl Iterator<Item = (&str, &str)> {
        self.ordre.iter().map(|&i| {
            let e = &self.entites[i];
            (e.marque.as_deref().unwrap_or(""), e.valeur.as_str())
        })
    }

    fn connaitre_hote(&mut self, hote: &str) {
        let h = hote.trim();
        if h.is_empty() {
            return;
        }
        if let Some(ip) = ip_seule(h) {
            // L'adresse est aussi cherchée comme un nom, sous sa forme écrite
            // et sa forme canonique : le repérage des adresses la trouve
            // déjà, mais un nom connu ne dépend pas de ses règles.
            let canonique = ip.to_canonical().to_string();
            let e = self.entite(Genre::Ip, &canonique);
            let ecrite = h.trim_start_matches('[').trim_end_matches(']').to_owned();
            self.chercher(&ecrite, e);
            self.chercher(&canonique, e);
            return;
        }
        let e = self.entite(Genre::Serveur, h);
        self.chercher(h, e);
        // `web01.client.fr` : l'invite montre `web01`.
        if let Some((court, _)) = h.split_once('.') {
            if court.chars().count() >= 2 && !court.chars().all(|c| c.is_ascii_digit()) {
                self.chercher(court, e);
            }
        }
    }

    fn entite(&mut self, genre: Genre, valeur: &str) -> usize {
        if let Some(i) = self
            .entites
            .iter()
            .position(|e| e.genre == genre && e.valeur.eq_ignore_ascii_case(valeur))
        {
            return i;
        }
        self.entites.push(Entite {
            genre,
            valeur: valeur.to_owned(),
            marque: None,
        });
        self.entites.len() - 1
    }

    fn chercher(&mut self, texte: &str, entite: usize) {
        if !self
            .cherches
            .iter()
            .any(|(t, _)| t.eq_ignore_ascii_case(texte))
        {
            self.cherches.push((texte.to_owned(), entite));
        }
    }

    fn marque(&mut self, i: usize) -> String {
        if let Some(m) = &self.entites[i].marque {
            return m.clone();
        }
        let genre = self.entites[i].genre;
        self.compteurs[genre.rang()] += 1;
        let m = format!("<{}_{}>", genre.prefixe(), self.compteurs[genre.rang()]);
        self.entites[i].marque = Some(m.clone());
        self.ordre.push(i);
        m
    }

    /// `texte` anonymisé, d'un seul tenant (blocs de code).
    pub(super) fn appliquer(&mut self, texte: &str) -> Zeroizing<String> {
        if !self.actif {
            return Zeroizing::new(texte.to_owned());
        }
        let mut r = Zeroizing::new(String::with_capacity(texte.len() + 16));
        for m in self.morceaux(texte) {
            match m {
                Morceau::Texte(t) => r.push_str(&t),
                Morceau::Marque(m) => r.push_str(&m),
            }
        }
        r
    }

    /// `texte` découpé en texte et en marques.
    pub(super) fn morceaux(&mut self, texte: &str) -> Vec<Morceau> {
        if !self.actif {
            return vec![Morceau::Texte(Zeroizing::new(texte.to_owned()))];
        }
        let mut v = Vec::new();
        let mut courant = Zeroizing::new(String::with_capacity(texte.len()));
        let mut i = 0;
        let mut precedent: Option<char> = None;
        while i < texte.len() {
            let reste = &texte[i..];
            if !precedent.is_some_and(est_mot) {
                let trouve = self.connu(reste).or_else(|| {
                    if precedent == Some('.') {
                        return None;
                    }
                    let (n, ip) = ip_en_tete(reste)?;
                    // `::ffff:10.0.0.5` est la même machine que `10.0.0.5`.
                    Some((n, self.entite(Genre::Ip, &ip.to_canonical().to_string())))
                });
                if let Some((n, e)) = trouve {
                    if !courant.is_empty() {
                        v.push(Morceau::Texte(std::mem::replace(
                            &mut courant,
                            Zeroizing::new(String::new()),
                        )));
                    }
                    v.push(Morceau::Marque(self.marque(e)));
                    precedent = reste[..n].chars().next_back();
                    i += n;
                    continue;
                }
            }
            let Some(c) = reste.chars().next() else {
                break;
            };
            courant.push(c);
            precedent = Some(c);
            i += c.len_utf8();
        }
        if !courant.is_empty() {
            v.push(Morceau::Texte(courant));
        }
        v
    }

    /// Le plus long nom connu en tête de `reste`, en mot entier.
    fn connu(&self, reste: &str) -> Option<(usize, usize)> {
        self.cherches.iter().find_map(|(t, e)| {
            let n = t.len();
            let tete = reste.as_bytes().get(..n)?;
            if !tete.eq_ignore_ascii_case(t.as_bytes()) {
                return None;
            }
            // Les octets égaux (à la casse ASCII près) à une chaîne UTF-8
            // valide finissent sur une frontière de caractère.
            let apres = reste.get(n..)?.chars().next();
            (!apres.is_some_and(est_mot)).then_some((n, *e))
        })
    }
}

/// Un caractère qui prolonge un nom (pour la frontière de mot).
fn est_mot(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// `texte` est une adresse IP, entre crochets ou non.
fn ip_seule(texte: &str) -> Option<IpAddr> {
    let t = texte
        .strip_prefix('[')
        .and_then(|t| t.strip_suffix(']'))
        .unwrap_or(texte);
    t.parse().ok()
}

/// Une adresse IP en tête de `reste`, en mot entier : sa longueur en octets.
fn ip_en_tete(reste: &str) -> Option<(usize, IpAddr)> {
    let fin_de_mot = |n: usize| {
        !reste[n..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    };
    // IPv6 : la plus longue suite de chiffres hexadécimaux, `:` et `.`
    // (forme `::ffff:10.0.0.1`), puis ses préfixes coupés avant un `:`, du
    // plus long au plus court : `::ffff:10.0.0.5:22` (netstat) est une
    // adresse suivie de son port.
    let n6 = reste
        .bytes()
        .take_while(|b| b.is_ascii_hexdigit() || *b == b':' || *b == b'.')
        .count();
    let entier = &reste[..n6];
    let mut fins: Vec<usize> = vec![n6];
    fins.extend(entier.rmatch_indices(':').map(|(k, _)| k));
    for fin in fins {
        let c = entier[..fin].trim_end_matches('.');
        if c.matches(':').count() >= 2 && c.bytes().any(|b| b.is_ascii_hexdigit()) {
            if let Ok(ip) = c.parse::<Ipv6Addr>() {
                if fin_de_mot(c.len()) {
                    return Some((c.len(), IpAddr::V6(ip)));
                }
            }
        }
    }
    // IPv4 : chiffres et points, sans le point final d'une phrase.
    let n4 = reste
        .bytes()
        .take_while(|b| b.is_ascii_digit() || *b == b'.')
        .count();
    let c = reste[..n4].trim_end_matches('.');
    if let Ok(ip) = c.parse::<Ipv4Addr>() {
        let suite = &reste[c.len()..];
        // `10.0.0.1.5` n'est pas une adresse suivie de `.5`.
        let prolonge = suite.starts_with('.')
            && suite[1..]
                .chars()
                .next()
                .is_some_and(|x| x.is_ascii_digit());
        if fin_de_mot(c.len()) && !prolonge {
            return Some((c.len(), IpAddr::V4(ip)));
        }
    }
    None
}
