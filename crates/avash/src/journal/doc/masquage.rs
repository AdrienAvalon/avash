//! Le masquage des secrets que la sortie d'une commande affiche.
//!
//! Le journal garde tout en clair, mais la procédure et le compte
//! rendu sont des documents destinés à être partagés : un `cat .env`, un
//! `export GITHUB_TOKEN=ghp_…` rejoué par `history` ou un bloc PEM affiché
//! n'y ont pas leur place. [`crate::journal_commandes::masquer_secrets`]
//! couvre déjà la ligne de commande ; ici on couvre ce que le serveur écrit.
//!
//! Règle de conduite : fermé par défaut. Dans le doute (nom de variable
//! vaguement secret, bloc PEM sans fin), on masque plus, pas moins. Le
//! nombre de lignes ne change jamais : on masque en place, pour que la
//! troncature du rendu reste cohérente.
//!
//! Les lignes arrivent déjà sans séquences ANSI. Tout se fait sur
//! les octets : les délimiteurs sont de l'ASCII, donc chaque coupure tombe
//! sur une frontière de caractère.

use crate::journal_commandes::{guillemet_ouvert, masquer_secrets_en_sortie, MASQUE};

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

/// Un terminal coupe un jeton à sa largeur : une ligne plus courte n'est pas
/// une ligne pleine, donc pas le début d'un jeton coupé.
const LARGEUR_PLEINE: usize = 40;

/// Ce qu'on retient d'une ligne à l'autre.
#[derive(Default)]
struct Etat {
    bloc: Option<Bloc>,
    /// Indentation de la clé d'un scalaire de bloc YAML secret
    /// (`password: |`).
    scalaire: Option<usize>,
    /// La ligne d'avant finissait par un secret masqué (ou un début de jeton)
    /// : la suite, coupée par le retour à la ligne du terminal, est au début
    /// de celle-ci.
    suite: bool,
    /// Une URL à identifiants est peut-être coupée : nombre de lignes pleines
    /// depuis celle qui finit par `schéma://utilisateur:début` (celle-ci
    /// comprise), et si ce fragment portait déjà un `:`. Une ligne suivante
    /// qui a un `@` en son premier mot tranche, et on masque en remontant.
    url_attente: Option<(usize, bool)>,
    /// Un fichier `.netrc` est en cours (`machine` ouvre, une ligne blanche
    /// ou étrangère ferme).
    netrc: bool,
    /// La ligne d'avant, pleine, finissait par l'indicateur d'un scalaire de
    /// bloc secret (`password: |-4`) : si rien de plus indenté ne suit, ce
    /// n'était pas un bloc mais le début d'un mot de passe coupé.
    entete_de_bloc_pleine: bool,
    /// La ligne d'avant, brute, si elle était pleine : le terminal a peut-être
    /// coupé un nom de secret à sa fin.
    precedente: Option<String>,
    /// Une chaîne restée ouverte à la fin d'une ligne (son guillemet, et le
    /// nombre de lignes déjà prises) : la suite est masquée jusqu'au
    /// guillemet qui la ferme. Voir [`Etat::poursuivre_la_chaine`].
    guillemet: Option<(char, usize, bool)>,
    /// La ligne d'avant, brute, quelle que soit sa longueur : un en-tête de
    /// clé coupé (`-----BEGIN OPENSSH PRIV` puis `ATE KEY-----`) ne s'ouvre
    /// qu'à deux lignes.
    avant: Option<String>,
}

/// Masque les secrets d'une sortie, ligne par ligne, sans changer le nombre de
/// lignes.
#[must_use]
pub fn masquer_sortie(lignes: &[String]) -> Vec<String> {
    let mut etat = Etat::default();
    let mut sortie: Vec<String> = Vec::with_capacity(lignes.len());
    for ligne in lignes {
        let l = etat.ligne(ligne, &mut sortie);
        sortie.push(l);
    }
    sortie
}

/// Le début de `ligne` qui peut être la suite d'un secret coupé : tout le
/// premier mot, jusqu'au premier blanc, quoi qu'il contienne. S'arrêter au
/// premier fermant (`"`, `}`, `;`…) laisserait fuir, par ses symboles, un mot
/// de passe ASCII coupé par le terminal (banc
/// `banc_des_coupures_aucun_mot_de_passe_ascii_ne_fuit`). Fermé par défaut : la
/// prose qui suit une ligne pleine masquée perd son premier mot (`•••• saved to
/// disk`), un JSON compact toute la ligne.
fn suite_de_jeton(ligne: &str) -> Option<usize> {
    let n = ligne.find(char::is_whitespace).unwrap_or(ligne.len());
    (n > 0).then_some(n)
}

/// La ligne s'arrête-t-elle là où commence (ou continue) une valeur secrète ?
/// `api_key=`, `sshpass -p `, `-p` de mysql au bout d'une ligne pleine : la
/// valeur est au début de la suivante. On le sait en prolongeant la ligne d'un
/// caractère de jeton et en regardant si le masque le prend.
fn valeur_au_bout(ligne: &str, netrc: bool) -> bool {
    masquer_ligne(&format!("{ligne}x"), netrc)
        .0
        .ends_with(MASQUE)
}

/// Le plus de lignes pleines qu'on garde pour une URL peut-être coupée.
const URL_LIGNES_MAX: usize = 32;

impl Etat {
    fn ligne(&mut self, brute: &str, sortie: &mut [String]) -> String {
        // Le nom coupé (`api_ke` puis `y=…`) : la ligne se lit recollée à la
        // fin de la précédente, et la suite du traitement part de ce qui en
        // revient à cette ligne (déjà en partie masqué). Le recollage peut
        // aussi manger un contexte (`--password` recollé à `  password:
        // hunter2` prend `password:` pour sa valeur) : `recoller` compare avec
        // la ligne masquée seule et ne garde en clair que ce que les deux
        // laissent en clair. Les blocs de clé et les scalaires se lisent sur
        // la ligne brute : recollée à `DB_PASSWORD=`, la ligne `-----BEGIN…`
        // deviendrait `••••` et toute la clé passerait.
        let precedente = self.precedente.take();
        let avant = self.avant.replace(brute.to_owned());
        // Un en-tête de clé coupé entre deux lignes n'ouvrirait aucun bloc,
        // et toute la clé passerait. On teste la
        // ligne d'avant recollée telle quelle à celle-ci ; si l'en-tête y
        // est, la ligne d'avant est masquée en remontant et le bloc s'ouvre.
        if self.bloc.is_none() && ouvre_un_bloc(brute).is_none() {
            if let Some(genre) = avant
                .filter(|a| ouvre_un_bloc(a).is_none())
                .and_then(|a| ouvre_un_bloc(&format!("{a}{brute}")))
            {
                if let Some(l) = sortie.last_mut() {
                    MASQUE.clone_into(l);
                }
                self.bloc = Some(genre);
            }
        }
        let recollee = precedente
            .filter(|_| self.bloc.is_none() && ouvre_un_bloc(brute).is_none())
            .and_then(|p| recoller(&p, brute, self.netrc));
        let ligne = recollee.as_deref().unwrap_or(brute);
        let sortie_ligne = self.ligne_seule(brute, ligne, sortie);
        if brute.chars().count() >= LARGEUR_PLEINE {
            self.precedente = Some(brute.to_owned());
        }
        sortie_ligne
    }

    /// `brute` décide de ce qui tient à la mise en page (ligne pleine, blanc
    /// en tête) ; `ligne` est le texte à masquer.
    fn ligne_seule(&mut self, brute: &str, ligne: &str, sortie: &mut [String]) -> String {
        let pleine = brute.chars().count() >= LARGEUR_PLEINE;
        let sans_blanc = !brute.starts_with(char::is_whitespace);
        // L'attente d'une URL coupée se tranche avant tout le reste, sur
        // chaque ligne : une ligne de bloc ou de scalaire qui n'est pas une
        // ligne du milieu la referme, et le compte des lignes reste juste pour
        // remonter.
        let arobase = self.trancher_url(ligne, sortie, pleine, sans_blanc);
        let t = brute.trim_start();
        // Blocs de clé : tout, du début à la fin compris. Sans fin, jusqu'à
        // la fin de la sortie.
        if let Some(genre) = self.bloc.or_else(|| ouvre_un_bloc(brute)) {
            let fin = match genre {
                Bloc::Pem => brute.contains("-----END") && brute.contains("PRIVATE KEY"),
                Bloc::Ppk => t.starts_with("Private-MAC:"),
            };
            self.bloc = if fin { None } else { Some(genre) };
            *self = Etat {
                bloc: self.bloc,
                url_attente: self.url_attente,
                ..Etat::default()
            };
            return MASQUE.to_owned();
        }
        let entete_pleine = std::mem::take(&mut self.entete_de_bloc_pleine);
        if let Some(indent) = self.scalaire {
            let marge = brute.len() - t.len();
            if t.is_empty() {
                self.suite = false;
                return String::new();
            }
            if marge > indent {
                // Une ligne pleine du scalaire est peut-être coupée : sa
                // suite revient en colonne 0, hors du scalaire.
                self.suite = pleine;
                return MASQUE.to_owned();
            }
            self.scalaire = None;
            // `password: |-4` au bout d'une ligne pleine, puis une ligne qui
            // n'est pas plus indentée : un mot de passe qui commence par
            // `|-4`, coupé par le terminal (banc des coupures). On masque
            // l'indicateur en remontant, et la suite ici.
            if entete_pleine {
                if let Some(l) = sortie.last_mut() {
                    if let Some(p) = l.rfind(':') {
                        l.truncate(p + 1);
                        l.push(' ');
                        l.push_str(MASQUE);
                    }
                }
                self.suite = true;
            }
        }
        // Ce qui, au début de la ligne, est la suite d'un secret coupé : déjà
        // masqué (`tete`), le reste de la ligne reprend le chemin ordinaire.
        let mut tete = "";
        let mut corps = ligne;
        // Ce qui reste de la ligne après le guillemet qui ferme une chaîne
        // venue de la ligne d'avant : c'est lui qu'on relit pour savoir si
        // une autre chaîne reste ouverte (le guillemet fermant, relu seul,
        // en ouvrirait une).
        let mut ferme = false;
        if let Some((q, n, lanceur)) = self.guillemet.take() {
            let Some(p) = fermeture(ligne, q) else {
                // Toute la ligne est dans la chaîne.
                if n < URL_LIGNES_MAX {
                    self.guillemet = Some((q, n + 1, lanceur));
                }
                self.suite = false;
                return MASQUE.to_owned();
            };
            // Le guillemet fermant compte dans le masque : relu en tête du
            // reste, il en ouvrirait une nouvelle qui avalerait toute la ligne.
            // Et le premier mot, si la suite d'un jeton coupé le prend aussi.
            let apres = p + q.len_utf8();
            let fin = if self.suite && sans_blanc {
                suite_de_jeton(ligne).map_or(apres, |n| n.max(apres))
            } else {
                apres
            };
            tete = MASQUE;
            corps = &ligne[fin..];
            ferme = true;
            self.suite = false;
        }
        if let Some(a) = arobase.filter(|_| !ferme) {
            tete = MASQUE;
            corps = &ligne[a..];
            self.suite = false;
        }
        // La suite d'un jeton coupé par le retour à la ligne du terminal.
        if self.suite && tete.is_empty() && sans_blanc {
            if let Some(n) = suite_de_jeton(ligne) {
                tete = MASQUE;
                corps = &ligne[n..];
            }
        }
        self.scalaire = scalaire_secret(brute);
        self.entete_de_bloc_pleine = self.scalaire.is_some() && pleine;
        let netrc_ouvert = self.netrc;
        self.netrc = netrc_suite(ligne, netrc_ouvert);
        let (l, fin_jeton) = masquer_ligne(corps, netrc_ouvert);
        let sortie_ligne = format!("{tete}{l}");
        // Un masque suivi seulement d'un guillemet (`'••••'`) peut aussi être
        // coupé : le guillemet fermant faisait partie du mot de passe
        // (`'OS+H…og'L?gj/`, banc des coupures).
        let finit_masque = sortie_ligne.trim_end_matches(['"', '\'']).ends_with(MASQUE);
        self.suite = fin_jeton || (pleine && (finit_masque || valeur_au_bout(corps, netrc_ouvert)));
        if self.url_attente.is_none() && pleine {
            self.url_attente = url_coupee(ligne).map(|deux| (1, deux));
        }
        self.poursuivre_la_chaine(corps, &sortie_ligne, pleine);
        sortie_ligne
    }

    /// Une chaîne reste-t-elle ouverte à la fin de la ligne ? Une ligne
    /// d'historique ou de `set -x` coupée par le terminal après un lanceur (`ssh h
    /// 'mysql` puis ` -pX' && ls`), ou un mot de passe entre guillemets à espaces
    /// coupé (`password: "correct ho` puis `rse battery staple"`), laisseraient la
    /// suite en clair. On la masque jusqu'au guillemet fermant quand un lanceur
    /// ouvre la chaîne, ou quand la ligne finit sur un masque (la chaîne est la
    /// valeur d'un secret). Une apostrophe de prose seule (`it's fine`) n'ouvre
    /// rien.
    fn poursuivre_la_chaine(&mut self, reste: &str, sortie_ligne: &str, pleine: bool) {
        if self.guillemet.is_some() {
            return;
        }
        if let Some(g) = guillemet_ouvert(reste) {
            // Pas sur 32 lignes de prose après une ligne qui finit sur un
            // masque. Après un lanceur ; sinon, une vraie chaîne (vue
            // ouverte en prose aussi) dont la valeur secrète a été masquée
            // (le texte qui suit son guillemet n'est plus dans la sortie :
            // `"••••`, ou `••••` quand le masque a pris le guillemet), ou au
            // bout d'une ligne pleine que le terminal a coupée.
            let fin = sortie_ligne.trim_end();
            // Par la place du guillemet, pas en cherchant le texte qui le
            // suit (un premier morceau court, `"pass`, peut se retrouver
            // ailleurs dans la ligne). Le masque final de la sortie
            // commence-t-il au guillemet ouvert ou avant ? Quand le début de
            // la ligne n'est pas intact jusqu'au guillemet (un autre secret
            // masqué avant), on suppose que oui : fermé par défaut.
            let avant = &reste[..g.position.min(reste.len())];
            let valeur = fin.ends_with(MASQUE)
                && (!sortie_ligne.starts_with(avant)
                    || fin
                        .rfind(MASQUE)
                        .is_some_and(|m| m + MASQUE.len() > avant.len()));
            if g.lanceur || (g.en_prose && (valeur || (pleine && fin.ends_with(MASQUE)))) {
                self.guillemet = Some((g.guillemet, 1, g.lanceur));
            }
        }
    }

    /// La suite d'un mot de passe d'URL coupé : `…://u:déb` puis `ut@hôte`.
    /// Si le premier mot de la ligne la termine (un `@`), on masque en
    /// remontant et on rend la position du `@`. Sinon, une ligne pleine sans
    /// blanc est une ligne du milieu et prolonge l'attente ; toute autre ligne
    /// la referme.
    fn trancher_url(
        &mut self,
        ligne: &str,
        sortie: &mut [String],
        pleine: bool,
        sans_blanc: bool,
    ) -> Option<usize> {
        let (n, deux) = self.url_attente.take()?;
        let mot = ligne.split(char::is_whitespace).next().unwrap_or("");
        let arobase = mot
            .rfind('@')
            .filter(|&a| sans_blanc && (deux || mot[..a].contains(':')));
        if arobase.is_some() {
            // On remonte : la ligne du fragment garde `schéma://`, celles du
            // milieu sont toutes du mot de passe.
            let premiere = sortie.len().saturating_sub(n);
            for (i, l) in sortie[premiere..].iter_mut().enumerate() {
                if i == 0 {
                    if let Some(p) = l.rfind("://") {
                        l.truncate(p + 3);
                        l.push_str(MASQUE);
                    }
                } else {
                    MASQUE.clone_into(l);
                }
            }
        } else if sans_blanc && !ligne.contains(char::is_whitespace) && pleine && n < URL_LIGNES_MAX
        {
            self.url_attente = Some((n + 1, deux));
        }
        arobase
    }
}

/// La place du guillemet `q` qui ferme la chaîne venue de la ligne d'avant
/// (un `"` précédé d'une barre oblique inverse est échappé). Entre
/// apostrophes, `''` (YAML), `'\''` et `'"'"'` (shell) ferment puis
/// reprennent aussitôt : ce n'est pas la fin (`ssh h 'cd /x &&` puis
/// `echo '\''a'\'' ; mysql -p…'` ; et sans lanceur, `password: 'my pass`
/// puis `phrase it''s hidden word'`).
/// Le pire cas est un léger excès de masque.
fn fermeture(ligne: &str, q: char) -> Option<usize> {
    let oct = ligne.as_bytes();
    let mut echappe = false;
    let mut i = 0;
    while i < oct.len() {
        let c = oct[i];
        if echappe {
            echappe = false;
        } else if c == b'\\' && q == '"' {
            echappe = true;
        } else if q == '\'' && c == b'\'' {
            match reprise_d_apostrophe(&oct[i..]) {
                Some(n) => {
                    i += n;
                    continue;
                }
                None => return Some(i),
            }
        } else if q == '"' && c == b'"' {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// La longueur d'une apostrophe échappée qui commence à `o[0]` (une
/// apostrophe) : `'\''` et `'"'"'` du shell, `''` de YAML.
fn reprise_d_apostrophe(o: &[u8]) -> Option<usize> {
    [&b"'\\''"[..], &b"'\"'\"'"[..], &b"''"[..]]
        .into_iter()
        .find(|r| o.starts_with(r))
        .map(<[u8]>::len)
}

/// La ligne brute ouvre-t-elle un bloc de clé ?
fn ouvre_un_bloc(brute: &str) -> Option<Bloc> {
    let t = brute.trim_start();
    if brute.contains("-----BEGIN") && brute.contains("PRIVATE KEY") {
        Some(Bloc::Pem)
    } else if t.starts_with("PuTTY-User-Key-File-") || t.starts_with("Private-Lines:") {
        Some(Bloc::Ppk)
    } else {
        None
    }
}

/// Le plus de mots de la ligne d'avant qu'on recolle quand la ligne entière
/// mord sur le masque : assez pour `sshpass -p` ou `curl -u`.
const MOTS_RECOLLES: usize = 3;

/// La ligne d'avant était pleine : on masque `ligne` recollée à toute la
/// précédente (le programme, `mysqldump`, peut être au début), puis à ses
/// trois derniers mots, puis moins, tant que le masque mord sur le début
/// recollé, et on rend ce qui revient à `ligne`, s'il y a du nouveau.
/// `api_ke` + `y=Zq9…` donne `y=••••`, `--token` + ` glrt-…` donne ` ••••`.
fn recoller(precedente: &str, ligne: &str, netrc: bool) -> Option<String> {
    // Une ligne qui ouvre sur un nom de la liste fermée (`Author:` d'un `git
    // log` après la ligne `commit <empreinte>`) commence un champ : recollée
    // à l'empreinte, elle formerait un faux nom secret.
    let nom = ligne
        .trim_start()
        .split([':', '='])
        .next()
        .unwrap_or("")
        .trim_end();
    if NOMS_JAMAIS.contains(&nom) || nom == "Public key" {
        return None;
    }
    let debuts: Vec<usize> = precedente
        .char_indices()
        .filter(|&(i, c)| {
            !c.is_whitespace()
                && precedente[..i]
                    .chars()
                    .next_back()
                    .is_none_or(char::is_whitespace)
        })
        .map(|(i, _)| i)
        .collect();
    let mut essais = vec![0];
    essais.extend(
        (1..=MOTS_RECOLLES.min(debuts.len()))
            .rev()
            .map(|k| debuts[debuts.len() - k]),
    );
    essais.dedup();
    for debut in essais {
        let prefixe = &precedente[debut..];
        let (m, _) = masquer_ligne(&format!("{prefixe}{ligne}"), netrc);
        if let Some(reste) = m.strip_prefix(prefixe) {
            if reste == ligne {
                return None;
            }
            let seule = masquer_ligne(ligne, netrc).0;
            return Some(intersection_en_clair(reste, &seule));
        }
    }
    None
}

/// Les morceaux en clair d'un texte masqué : ses mots, coupés aux masques.
fn morceaux_en_clair(texte: &str) -> impl Iterator<Item = &str> {
    texte
        .split_whitespace()
        .flat_map(|m| m.split(MASQUE))
        .filter(|m| !m.is_empty())
}

/// Deux masquages de la même ligne (`recollee` à la précédente, `seule`) : si
/// le recollé ne montre rien que la ligne seule ne montre, on le garde (il
/// masque plus). Sinon, fermé par défaut, on part de la ligne seule et on
/// masque chacun de ses mots dont un morceau n'est pas en clair dans le
/// recollé : ne reste en clair que ce que les deux laissent en clair.
fn intersection_en_clair(recollee: &str, seule: &str) -> String {
    if morceaux_en_clair(recollee).all(|m| seule.contains(m)) {
        return recollee.to_owned();
    }
    let mut sortie = String::with_capacity(seule.len());
    let mut reste = seule;
    while !reste.is_empty() {
        let blancs = reste.len() - reste.trim_start().len();
        sortie.push_str(&reste[..blancs]);
        reste = &reste[blancs..];
        let n = reste.find(char::is_whitespace).unwrap_or(reste.len());
        let mot = &reste[..n];
        if morceaux_en_clair(mot).all(|m| recollee.contains(m)) {
            sortie.push_str(mot);
        } else {
            sortie.push_str(MASQUE);
        }
        reste = &reste[n..];
    }
    sortie
}

/// La ligne finit par `schéma://utilisateur:début` ou `schéma://début` sans
/// `@` : un identifiant d'URL que le terminal a peut-être coupé (ou un
/// `hôte:port`, qu'on ne distingue pas d'ici : la ligne suivante tranche, par
/// la présence d'un `@`). Fermé par défaut : un `/` ne l'exclut pas. Rend si le
/// fragment porte déjà un `:`.
fn url_coupee(ligne: &str) -> Option<bool> {
    let mot = ligne.split(char::is_whitespace).next_back().unwrap_or("");
    let (_, reste) = mot.split_once("://")?;
    if reste.contains('@') {
        return None;
    }
    match reste.split_once(':') {
        // Coupée juste après le `:` : le mot de passe est tout entier sur la
        // ligne suivante.
        Some(_) => Some(true),
        None => (!reste.is_empty() && !reste.contains('/')).then_some(false),
    }
}

/// Les mots (en tête de ligne) d'un fichier `.netrc`.
const MOTS_NETRC: &[&str] = &[
    "machine", "default", "login", "password", "passwd", "account", "macdef", "port",
];

fn premier_mot_netrc(ligne: &str) -> String {
    ligne
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Le fichier `.netrc` est-il ouvert après cette ligne ?
fn netrc_suite(ligne: &str, ouvert: bool) -> bool {
    let a_machine = ligne
        .split_whitespace()
        .any(|m| matches!(m, "machine" | "default"));
    a_machine || (ouvert && MOTS_NETRC.contains(&premier_mot_netrc(ligne).as_str()))
}

/// Les noms qui ne sont jamais masqués dans `nom: valeur`, exacts : ils
/// contiennent un fragment secret (`auth`, `api`) sans rien cacher
/// (`apiVersion` de Kubernetes, `Author` d'un `git log`, la directive
/// `AuthenticationMethods` de sshd, `Passed` d'un bilan de tests). `Public key` s'y ajoute, géré à part.
const NOMS_JAMAIS: &[&str] = &["apiVersion", "Author", "AuthenticationMethods", "Passed"];

/// La valeur est-elle l'indicateur d'un scalaire de bloc YAML (`|`, `>-`),
/// peut-être suivi d'un commentaire (`|  # note`) ?
fn est_indicateur_de_bloc(valeur: &str) -> bool {
    // Un indicateur fait au plus trois caractères (`|9-`) : on n'en lit pas
    // davantage. Chercher le blanc qui le suit dans tout le reste de la ligne,
    // à chaque `:` d'une ligne de JSON compact, rendait le masquage
    // quadratique.
    let v = valeur.trim_start();
    let mut fin = v.len();
    for (k, (i, c)) in v.char_indices().enumerate() {
        if c.is_whitespace() {
            fin = i;
            break;
        }
        if k >= 3 {
            return false;
        }
    }
    let (indicateur, reste) = (&v[..fin], &v[fin..]);
    let mut c = indicateur.chars();
    // YAML : au plus un chiffre d'indentation (1 à 9) et un indicateur de
    // fin (`+`, `-`). `>72` n'en est pas un : c'était un mot de passe coupé
    // par le terminal, gardé en clair comme l'en-tête d'un bloc (banc des
    // coupures).
    let reste_ind: Vec<char> = indicateur.chars().skip(1).collect();
    let chiffres = reste_ind.iter().filter(|x| x.is_ascii_digit()).count();
    let fins = reste_ind.iter().filter(|x| matches!(x, '-' | '+')).count();
    matches!(c.next(), Some('|' | '>'))
        && c.all(|x| matches!(x, '-' | '+' | '1'..='9'))
        && chiffres <= 1
        && fins <= 1
        && (reste.trim().is_empty() || reste.trim_start().starts_with('#'))
}

/// `password: |` (ou `>`) : le bloc de lignes plus indentées qui suit est la
/// valeur. Rend l'indentation de la clé.
fn scalaire_secret(ligne: &str) -> Option<usize> {
    // La clé est avant le premier `:` suivi de l'indicateur ; un commentaire
    // peut porter d'autres `:`.
    let (pos, _) = ligne
        .match_indices(':')
        .find(|(p, _)| est_indicateur_de_bloc(&ligne[p + 1..]))?;
    let nom_nu = ligne[..pos].trim().trim_matches(['"', '\'', '-', ' ']);
    nom_secret(nom_nu, NOMS_SECRETS).then(|| ligne.len() - ligne.trim_start().len())
}

/// Rend la ligne masquée, et si son dernier mot est un jeton (ou un début de
/// jeton) masqué qui touche la fin de la ligne : peut-être coupé par le
/// terminal.
fn masquer_ligne(ligne: &str, netrc: bool) -> (String, bool) {
    let l = masquer_secrets_en_sortie(ligne);
    let l = masquer_entetes(&l);
    let l = masquer_urls(&l);
    let l = masquer_netrc(&l, netrc);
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

/// `schéma://utilisateur:motdepasse@hôte` devient `schéma://••••@hôte`. Fermé
/// par défaut : dès que le texte entre `://` et le dernier `@` du mot contient
/// un `:`, c'est des identifiants, même si le mot de passe porte un `/`.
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
        let creds = segment
            .rfind('@')
            .filter(|&a| segment[..a].find(':').is_some_and(|d| d + 1 < a));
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

/// `.netrc` : `machine h login bob password hunter2`, sur une ligne ou sur
/// plusieurs (`netrc` dit qu'un fichier est ouvert). Le mot de passe (et le
/// compte) est le mot qui suit `password`, `passwd` ou `account` ; hors d'un
/// `.netrc` reconnu, seulement quand ce mot ouvre la ligne.
fn masquer_netrc(ligne: &str, netrc: bool) -> String {
    let premier = premier_mot_netrc(ligne);
    let actif = netrc
        || ligne
            .split_whitespace()
            .any(|m| matches!(m, "machine" | "default"));
    if !actif
        && (!matches!(premier.as_str(), "password" | "passwd" | "account")
            // `Password for ada: …` est une étiquette : son masquage vient
            // avec les affectations, et `for` n'est pas un mot de passe.
            || ligne.split_once(':').is_some_and(|(nom, valeur)| {
                let nom = nom.to_lowercase();
                let mots: Vec<&str> = mots_d_etiquette(&nom).take(6).collect();
                mots.len() > 1
                    && (!valeur.trim().is_empty() || LIAISONS.contains(&mots[1]))
                    && nomme_un_mot_de_passe(&mots[1..])
            }))
    {
        return ligne.to_owned();
    }
    let mut sortie = String::with_capacity(ligne.len());
    let mut reste = ligne;
    let mut masquer_le_suivant = false;
    while !reste.is_empty() {
        let blancs = reste.len() - reste.trim_start().len();
        sortie.push_str(&reste[..blancs]);
        reste = &reste[blancs..];
        let n = reste.find(char::is_whitespace).unwrap_or(reste.len());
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
    // La forme se lit sur les quatre premiers champs ; le cinquième, le mot
    // de passe, peut porter des blancs et des `\:`.
    let tete = &ligne[..seps[3]];
    let hote = &ligne[..seps[0]];
    let port = &ligne[seps[0] + 1..seps[1]];
    if tete.contains(char::is_whitespace)
        || hote.is_empty()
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
            if c.starts_with("eyJ") {
                return true;
            }
        }
        // Un JWT dont la charge est sur la ligne suivante n'a que deux
        // segments, voire un : c'est quand même du base64 de JSON.
        return mot.len() >= 20;
    }
    false
}

/// Les débuts de jetons : un mot qui en commence un et touche la fin de la
/// ligne est peut-être un jeton coupé par le terminal.
const DEBUTS_JETONS: &[&str] = &[
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "AKIA",
    "ASIA",
    "xoxa-",
    "xoxb-",
    "xoxp-",
    "xoxr-",
    "sk-",
    "sk_live_",
    "rk_live_",
    "hvs.",
    "AIza",
    "eyJ",
    "LS0tLS1CRUdJTi",
];

/// Un caractère de base64 (standard ou URL), `=` compris.
fn est_base64(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'_' | b'-')
}

/// Masque les jetons connus. Rend aussi si le dernier mot de la ligne en est
/// un et touche la fin de la ligne. Sert aussi aux commandes
/// ([`crate::journal_commandes::masquer_secrets`]).
pub(crate) fn masquer_jetons(ligne: &str) -> (String, bool) {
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
            let debut_coupe = j == b.len() && DEBUTS_JETONS.iter().any(|d| mot.starts_with(d));
            if base64 || debut_coupe || est_jeton(mot) {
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

/// Les mots qui, à eux seuls, annoncent un mot de passe dans une étiquette.
const MOTS_DE_PASSE: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "passcode",
    "passwort",
    "kennwort",
    "contraseña",
    "clave",
    "senha",
    "parola",
    "wachtwoord",
];
/// Ce qui peut suivre le mot de passe dans son étiquette, avant un nom
/// (`Password for ada:`, `Mot de passe de l'utilisateur ada :`).
const LIAISONS: &[&str] = &["for", "of", "pour", "de", "du", "para", "für", "von", "per"];
/// `Password 2:`, `New password (again):`.
const REPRISES: &[&str] = &["again", "repeat", "confirmation", "encore", "bis"];
/// Ce qui, devant `key` ou `code`, en fait un secret (`Unseal Key 1:`).
const CLES_SECRETES: &[&str] = &[
    "unseal",
    "recovery",
    "backup",
    "root",
    "secret",
    "private",
    "access",
    "api",
    "encryption",
    "master",
    "shared",
    "license",
];
/// Ce qui, derrière « clé » ou « clé de », en fait un secret.
const CLES_SECRETES_FR: &[&str] = &[
    "privée",
    "secrète",
    "partagée",
    "prépartagée",
    "maître",
    "api",
    "accès",
    "chiffrement",
    "déchiffrement",
    "descellement",
    "récupération",
    "secours",
    "licence",
];
/// Ce qu'on lit d'une étiquette, en octets avant ses deux-points : elle est
/// courte, et relire tout le début de la ligne à chaque `:` rendrait le
/// masquage quadratique.
const ETIQUETTE_MAX: usize = 96;

/// Les mots d'une étiquette (en minuscules), sans leurs parenthèses, crochets
/// et guillemets.
fn mots_d_etiquette(bas: &str) -> impl Iterator<Item = &str> {
    bas.split_whitespace()
        .map(|m| m.trim_matches(['(', ')', '[', ']', '"', '\'']))
        .filter(|m| !m.is_empty())
}

/// Le numéro d'une étiquette (`Unseal Key 1`) : deux chiffres au plus, un
/// nombre plus long est peut-être un code.
fn est_un_numero(mot: &str) -> bool {
    mot.len() <= 2 && mot.bytes().all(|c| c.is_ascii_digit())
}

/// `suite`, les mots entre `password` et les deux-points, laisse-t-elle la
/// valeur être ce mot de passe ? (`for ada`, `(again)`, `2`, rien ; mais pas
/// `expires` ni `change`.)
fn nomme_un_mot_de_passe(suite: &[&str]) -> bool {
    (suite.len() <= 3 && suite.first().is_some_and(|m| LIAISONS.contains(m)))
        || suite
            .iter()
            .all(|m| est_un_numero(m) || REPRISES.contains(m))
}

/// Le texte qui précède des deux-points finit-il par l'étiquette d'un secret ?
/// Le mot collé aux deux-points ne suffit pas : `Unseal Key 1`, `Password for
/// ada`, `Clé de chiffrement`. Une étiquette qui parle d'un secret sans le
/// donner (`Last password change`, `Clé publique`) n'en est pas une.
fn etiquette_secrete(avant: &str) -> bool {
    let mut debut = avant.len().saturating_sub(ETIQUETTE_MAX);
    while !avant.is_char_boundary(debut) {
        debut += 1;
    }
    let bas = avant[debut..].to_lowercase();
    let mots: Vec<&str> = mots_d_etiquette(&bas).collect();
    let passe = mots.iter().enumerate().rposition(|(i, m)| {
        MOTS_DE_PASSE.contains(m) || (*m == "passe" && i > 0 && mots[i - 1] == "de")
    });
    if passe.is_some_and(|p| nomme_un_mot_de_passe(&mots[p + 1..])) {
        return true;
    }
    let sans_numero = match mots.split_last() {
        Some((dernier, reste)) if est_un_numero(dernier) => reste,
        _ => &mots[..],
    };
    match sans_numero {
        [.., genre, "key" | "code"] => CLES_SECRETES.contains(genre),
        [.., "clé" | "clef", quoi] | [.., "clé" | "clef", "de", quoi] => {
            let quoi = quoi
                .strip_prefix("d'")
                .or_else(|| quoi.strip_prefix("d’"))
                .unwrap_or(quoi);
            CLES_SECRETES_FR.contains(&quoi)
        }
        _ => false,
    }
}

/// Les extensions dont le nom, suivi d'un numéro de ligne, est un fichier
/// cité par un compilateur ou par `grep -n`.
const EXTENSIONS_CITEES: &[&str] = &[
    "c", "cc", "cfg", "conf", "cpp", "cs", "css", "env", "go", "h", "hpp", "html", "ini", "java",
    "js", "json", "jsx", "kt", "log", "lua", "md", "php", "pl", "py", "rb", "rs", "sh", "sql",
    "swift", "tf", "toml", "ts", "tsx", "txt", "xml", "yaml", "yml",
];

/// `auth.go:42:` : un nom de fichier, puis un numéro de ligne collé et suivi
/// de deux-points ou de la fin.
fn cite_une_ligne(nom: &str, apres: &[u8]) -> bool {
    let chiffres = apres.iter().take_while(|c| c.is_ascii_digit()).count();
    nom.rsplit_once('.')
        .is_some_and(|(_, e)| EXTENSIONS_CITEES.contains(&e))
        && (1..=7).contains(&chiffres)
        && matches!(apres.get(chiffres), None | Some(b':'))
}

/// `DB_PASSWORD=correct horse` seul sur sa ligne (ou après `export`) : un
/// fichier de variables, dont la valeur a des espaces et pas de guillemets.
/// `reste` suit le premier mot de la valeur. Une option, un chemin, une autre
/// affectation, un opérateur ou un commentaire y disent plutôt une commande
/// (`PGPASSWORD=… psql -h db`) : seul le premier mot est alors la valeur.
fn valeur_a_espaces(avant: &str, reste: &str) -> bool {
    matches!(avant.trim(), "" | "export")
        && !reste.trim().is_empty()
        && reste.split_whitespace().all(|m| {
            !m.starts_with(['-', '#']) && !m.contains(['=', '/', ';', '&', '|', '<', '>', '$'])
        })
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
            } else if let Some(n) = (premier == b'\'')
                .then(|| reprise_d_apostrophe(&oct[k..]))
                .flatten()
            {
                // `''` (YAML), `'\''` et `'"'"'` (shell) : une apostrophe
                // dans la valeur, pas sa fin (`password: 'don''t panic now'`).
                k += n;
            } else if oct[k] == premier {
                // Collé à la suite (`'a'b`, une seule valeur pour le shell,
                // ou un guillemet qui faisait partie du mot de passe) : tout
                // le mot part, banc des coupures.
                let apres = k + 1;
                // Un fermant de structure (`"}`, `",`) ne clôt la valeur que
                // suivi d'une fin, d'un blanc ou d'une autre structure :
                // `"…"}v9EK` est encore le mot de passe.
                let structure = |c: &u8| matches!(c, b',' | b'}' | b']' | b';' | b')');
                let fin_nette = |c: Option<&u8>| {
                    c.is_none_or(|c| {
                        c.is_ascii_whitespace()
                            || structure(c)
                            || matches!(c, b'"' | b'\'' | b'{' | b'[')
                    })
                };
                let colle = oct.get(apres).is_some_and(|c| {
                    !c.is_ascii_whitespace() && (!structure(c) || !fin_nette(oct.get(apres + 1)))
                });
                if colle {
                    let fin = oct[apres..]
                        .iter()
                        .position(u8::is_ascii_whitespace)
                        .map_or(oct.len(), |r| apres + r);
                    return (fin, None);
                }
                return (apres, Some((premier as char, true)));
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
        // `public key:` : seuls les 7 octets avant le nom comptent (recopier
        // tout le début de la ligne à chaque séparateur rendait le masquage
        // quadratique sur une longue ligne).
        let public =
            || debut_nom >= 7 && oct[debut_nom - 7..debut_nom].eq_ignore_ascii_case(b"public ");
        let nom_simple = debut_nom < fin_nom
            && nom_secret(nom, NOMS_SECRETS)
            && !(sep == b':'
                && (NOMS_JAMAIS.contains(&nom)
                    || (nom == "key" && public())
                    || cite_une_ligne(nom, &oct[pos + 1..])));
        if !(nom_simple || sep == b':' && etiquette_secrete(&ligne[copie..pos])) {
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
        if sep == b':' && est_indicateur_de_bloc(&ligne[debut_val..]) {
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
        let (mut fin, guillemet) = fin_de_valeur(
            oct,
            debut_val,
            sep == b':' || espace_autour,
            nom_entre_guillemets,
        );
        if sep == b'='
            && !matches!(oct[debut_val], b'"' | b'\'')
            && valeur_a_espaces(&ligne[..debut_nom], &ligne[fin.min(oct.len())..])
        {
            fin = oct.len();
        }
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
