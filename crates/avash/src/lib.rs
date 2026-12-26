//! Avash : parseur de `~/.ssh/config`, avec sérialisation pour le front.

// Aides de test : pour les tests du crate (`cfg(test)`), et pour ceux
// d'`avash-ui` par la fonctionnalité `outils-de-test`, que seules les
// `[dev-dependencies]` posent. Caché de la documentation : ce n'est pas une API.
#[cfg(any(test, feature = "outils-de-test"))]
#[doc(hidden)]
pub mod testutil;

pub mod annulation;
pub mod avis;
pub mod citations;
pub mod donnees_locales;
pub mod enregistrement;
pub mod folders;
pub mod import;
mod inclus;
pub mod journal;
pub mod journal_commandes;
pub mod keys;
pub(crate) mod known_hosts;
pub mod osinfo;
pub mod rdphost;
pub mod reglages_dossier;
pub mod sante;
pub mod secrets;
pub mod serie;
pub mod sftp;
pub mod snippet;
pub mod ssh;
pub mod systeme_windows;
pub mod terminal_local;
pub mod tunnel;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SshHost {
    pub alias: String,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Dossier de rangement Avash (ex. « prod/web »), vide = racine.
    #[serde(default)]
    pub folder: String,
}

#[must_use]
pub fn ssh_config_path() -> std::path::PathBuf {
    repertoire_personnel()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join(".ssh/config")
}

/// Prend un verrou même empoisonné.
///
/// Aucune section critique du code ne laisse ses données à moitié modifiées :
/// une panique survenue ailleurs sous un verrou ne doit pas condamner toutes
/// les commandes qui le prennent ensuite (`.lock().unwrap()` paniquerait à son
/// tour). Réexporté pour l'interface.
pub trait Verrou<T: ?Sized> {
    /// Le garde du verrou, empoisonné ou non.
    fn verrou(&self) -> std::sync::MutexGuard<'_, T>;
}

impl<T: ?Sized> Verrou<T> for std::sync::Mutex<T> {
    fn verrou(&self) -> std::sync::MutexGuard<'_, T> {
        self.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Le contenu de `~/.ssh/config`, `Include` résolus, lu une fois.
///
/// Les appelants qui résolvent plusieurs hôtes (sonde de santé, rebonds,
/// secret encore utilisé) lisent ce contenu une fois puis appellent
/// [`resoudre_hote_dans`], au lieu de relire le fichier et ses inclus par hôte.
///
/// Un fichier absent est une configuration vide, un fichier présent mais
/// illisible est une erreur, pour que l'interface ne dise pas « aucun hôte »
/// d'une configuration qu'elle n'a pas pu lire.
pub fn configuration_resolue() -> anyhow::Result<String> {
    let path = ssh_config_path();
    let content = match std::fs::read_to_string(&path) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => {
            return Err(anyhow::anyhow!(
                "Impossible de lire {} : {e}",
                path.display()
            ))
        }
    };
    let base = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    Ok(resolve_includes(&content, &base))
}

/// La configuration (`Include` résolus) contient-elle un bloc `Match` ?
///
/// Avash n'évalue pas les conditions de `Match` et n'applique aucune de ses
/// directives : un hôte peut alors être joint avec d'autres réglages qu'avec
/// `ssh`. L'interface le signale.
#[must_use]
pub fn contient_match(content: &str) -> bool {
    content.lines().any(|ligne| {
        let ligne = ligne.trim();
        !ligne.starts_with('#') && decouper_directive(ligne).0.eq_ignore_ascii_case("match")
    })
}

/// Les directives de `~/.ssh/config` qui changent la connexion et qu'Avash
/// n'applique pas, sans doublon, dans l'ordre du fichier.
#[must_use]
pub fn directives_ignorees(content: &str) -> Vec<&'static str> {
    const IGNOREES: [&str; 6] = [
        "CertificateFile",
        "AddressFamily",
        "BindAddress",
        "BindInterface",
        "CanonicalizeHostname",
        "PKCS11Provider",
    ];
    let mut vues = Vec::new();
    for ligne in content.lines().map(str::trim) {
        if ligne.starts_with('#') {
            continue;
        }
        let cle = decouper_directive(ligne).0;
        if let Some(d) = IGNOREES.iter().find(|d| d.eq_ignore_ascii_case(cle)) {
            if !vues.contains(d) {
                vues.push(*d);
            }
        }
    }
    vues
}

/// La configuration commune du poste impose-t-elle une route ou une règle de clé
/// à un hôte quelconque ? Avash ne la lit pas ; l'interface le dit.
#[must_use]
pub fn configuration_commune_imposee() -> bool {
    let chemin = if cfg!(windows) {
        std::env::var_os("ProgramData").map(|d| PathBuf::from(d).join("ssh").join("ssh_config"))
    } else {
        Some(PathBuf::from("/etc/ssh/ssh_config"))
    };
    let Some((chemin, texte)) =
        chemin.and_then(|c| std::fs::read_to_string(&c).ok().map(|t| (c, t)))
    else {
        return false;
    };
    let base = chemin.parent().unwrap_or(Path::new("."));
    impose(&resolve_includes(&texte, base))
}

/// Une directive qui vaut pour n'importe quel hôte change-t-elle la connexion ?
fn impose(content: &str) -> bool {
    directives_de(content, "un-hote.invalid").any(|(cle, valeur)| {
        let valeur = dequote(valeur);
        matches!(
            cle.as_str(),
            "proxyjump" | "proxycommand" | "identityagent" | "port" | "user"
        ) && !valeur.eq_ignore_ascii_case("none")
            || cle == "stricthostkeychecking" && valeur.eq_ignore_ascii_case("yes")
    })
}

/// La configuration (`Include` résolus) inclut-elle, sous un bloc `Host` qui
/// ne vise pas tous les hôtes, un fichier qui déclare des hôtes ?
///
/// Chez OpenSSH, un `Include` écrit dans un bloc (ou en fin de fichier, donc
/// dans le dernier bloc) n'applique le fichier inclus qu'aux hôtes de ce bloc :
/// les hôtes que ce fichier déclare sont inconnus de `ssh`. Avash, lui, les
/// lit comme s'ils étaient inclus en tête. L'interface le signale.
#[must_use]
pub fn contient_include_sous_un_hote(content: &str) -> bool {
    // Pour chaque `Include` ouvert : vise-t-il moins que tous les hôtes ?
    let mut ouverts: Vec<bool> = Vec::new();
    for ligne in content.lines() {
        let ligne = ligne.trim();
        if ligne.starts_with('#') {
            continue;
        }
        let (cle, valeur) = decouper_directive(ligne);
        if cle.eq_ignore_ascii_case(INCLUS_DEBUT) {
            ouverts.push(match contexte_retabli(valeur) {
                Contexte::Host(motifs) => motifs_de(motifs).iter().any(|m| m != "*"),
                // Sous `Match`, la note des blocs `Match` le dit déjà.
                Contexte::Match | Contexte::Global => false,
            });
        } else if cle.eq_ignore_ascii_case(INCLUS_FIN) {
            ouverts.pop();
        } else if cle.eq_ignore_ascii_case("host") && ouverts.iter().any(|v| *v) {
            return true;
        }
    }
    false
}

/// Les hôtes de `~/.ssh/config` (`Include` résolus). Absent : liste vide ;
/// illisible : erreur (voir [`configuration_resolue`]).
pub fn parse_ssh_config() -> anyhow::Result<Vec<SshHost>> {
    configuration_resolue().map(|c| parse_config_str(&c))
}

/// La fiche de `alias` : ce que dit, dans le fichier principal, le bloc que
/// [`update_host`] réécrit. Lue `Include` résolus, elle prendrait les valeurs des
/// fichiers inclus par le bloc et perdrait les lignes écrites après eux, qu'un
/// enregistrement effacerait.
///
/// L'adresse, que la fiche exige, est celle de la connexion quand le bloc ne la
/// dit pas (fichier inclus, second bloc, motif) ; laissée telle quelle, elle n'est
/// pas écrite. Un hôte que l'édition refuse (bloc à plusieurs noms, fichier
/// inclus) se montre tel que la liste le lit.
pub fn fiche_hote(alias: &str) -> anyhow::Result<Option<SshHost>> {
    let conf = configuration_resolue()?;
    let principal = std::fs::read_to_string(ssh_config_path()).unwrap_or_default();
    Ok(fiche_dans(&principal, &conf, alias))
}

/// Les blocs qui ne nomment que `alias`, ceux que l'édition réécrit.
fn blocs_de(content: &str, alias: &str) -> impl Iterator<Item = SshHost> {
    let hote = SshHost {
        alias: alias.to_owned(),
        ..SshHost::default()
    };
    blocs_bruts(content)
        .into_iter()
        .filter(move |b| b.listable && matches!(b.motifs.as_slice(), [m] if *m == hote.alias))
        .map({
            let alias = alias.to_owned();
            move |b| SshHost {
                alias: alias.clone(),
                ..b.hote
            }
        })
}

fn fiche_dans(principal: &str, conf: &str, alias: &str) -> Option<SshHost> {
    let mut siens = blocs_de(principal, alias);
    let Some(mut fiche) = siens.next() else {
        return parse_config_str(conf)
            .into_iter()
            .find(|h| h.alias == alias);
    };
    // L'édition porte le dossier à tous les blocs de l'hôte : le taire ici
    // l'effacerait du second.
    if fiche.folder.is_empty() {
        fiche.folder = siens
            .map(|h| h.folder)
            .find(|d| !d.is_empty())
            .unwrap_or_default();
    }
    if fiche.hostname.is_none() {
        fiche.hostname = resoudre_hote_dans(conf, alias).and_then(|h| h.hostname);
    }
    Some(fiche)
}

/// Profondeur maximale de résolution des `Include`.
///
/// OpenSSH s'arrête à 16 ; on fait de même. Sans borne, deux fichiers qui
/// s'incluent mutuellement boucleraient indéfiniment.
const MAX_INCLUDE_DEPTH: usize = 16;

/// Nombre total de fichiers qu'une résolution d'`Include` accepte de lire.
///
/// La profondeur seule ne borne pas la largeur : trois fichiers de `config.d`
/// qui s'incluent chacun par motif feraient 3^16 lectures et figeraient
/// l'interface à chaque chargement.
const MAX_INCLUDE_FICHIERS: usize = 256;

/// Résout les directives `Include` et rend le contenu aplati.
///
/// Les chemins relatifs sont résolus depuis `~/.ssh`, comme le fait OpenSSH.
/// `~` est développé. Les motifs (`config.d/*`) sont étendus par ordre
/// alphabétique. Un fichier illisible laisse une ligne [`INCLUS_ILLISIBLE`] à sa
/// place : `ssh` refuserait toute la configuration, et la route d'un hôte peut
/// s'y trouver ([`route_refusee`]).
///
/// Chaque fichier n'est inclus qu'une fois par contexte (ce qui coupe les
/// cycles), et au plus `MAX_INCLUDE_FICHIERS` en tout : le même fichier de
/// réglages peut servir sous `Host a` puis sous `Host b`.
///
/// Après le contenu d'un fichier inclus, une ligne [`RETOUR_DE_CONTEXTE`]
/// rend la main au contexte du fichier appelant (global, `Host …` ou `Match`),
/// comme OpenSSH : sans elle, une directive écrite après `Include` tomberait
/// dans le dernier bloc du fichier inclus.
fn resolve_includes(content: &str, base: &Path) -> String {
    let mut deja_inclus = std::collections::HashSet::new();
    resolve_includes_borne(content, base, 0, &mut deja_inclus, "")
}

/// Mot-clé interne de la configuration aplatie : `AvashContexte` (contexte
/// global), `AvashContexte Host <motifs>` ou `AvashContexte Match`. OpenSSH le
/// refuserait (« Bad configuration option ») : aucun fichier valide ne le porte.
const RETOUR_DE_CONTEXTE: &str = "AvashContexte";

/// Mots-clés internes qui encadrent le contenu d'un `Include` écrit dans un
/// bloc (`AvashInclusDebut Host <motifs>` ou `AvashInclusDebut Match` avant,
/// `AvashInclusFin` après). La résolution les ignore ; ils servent à repérer
/// un `Include` qu'OpenSSH n'appliquerait qu'aux hôtes de ce bloc
/// ([`contient_include_sous_un_hote`]).
const INCLUS_DEBUT: &str = "AvashInclusDebut";
const INCLUS_FIN: &str = "AvashInclusFin";

/// Mot-clé interne posé à la place d'un fichier inclus qu'Avash n'a pas lu.
const INCLUS_ILLISIBLE: &str = "AvashInclusIllisible";

/// La marque d'ordre des octets que certains éditeurs mettent en tête.
const MARQUE_D_ORDRE: char = '\u{feff}';

fn signaler_un_inclus(out: &mut String, chemin: &str) {
    // Un nom de fichier peut porter un saut de ligne : il n'ouvre pas de ligne.
    ecrire_directive(out, INCLUS_ILLISIBLE, &citer(&sans_controle(chemin)));
}

/// Les fichiers qu'un `Include` de la configuration (`Include` résolus) désigne
/// et qu'Avash n'a pas pu lire. L'interface les nomme.
#[must_use]
pub fn inclus_illisibles(content: &str) -> Vec<String> {
    let mut vus = Vec::new();
    for ligne in content.lines() {
        let (cle, valeur) = decouper_directive(ligne);
        if cle == INCLUS_ILLISIBLE {
            let chemin = dequote(valeur).into_owned();
            if !vus.contains(&chemin) {
                vus.push(chemin);
            }
        }
    }
    vus
}

/// Un des fichiers de la configuration commence-t-il par une marque d'ordre ?
/// `ssh` refuse alors toute la configuration ; Avash la lit, et le dit.
#[must_use]
pub fn contient_marque_d_ordre(content: &str) -> bool {
    content.lines().any(|l| l.starts_with(MARQUE_D_ORDRE))
}

/// Les `Port` de la configuration qui ne sont pas un nombre (`Port https`), tels
/// qu'écrits. `ssh` les cherche dans la liste des services du poste, qu'Avash ne
/// lit pas : l'hôte n'est pas joint ([`route_refusee`]).
#[must_use]
pub fn ports_incompris(content: &str) -> Vec<String> {
    let mut vus = Vec::new();
    for ligne in content.lines().map(str::trim) {
        let (cle, valeur) = decouper_directive(ligne);
        let valeur = dequote(valeur);
        if cle.eq_ignore_ascii_case("port") && !valeur.is_empty() && lire_port(&valeur).is_none() {
            vus.push(valeur.into_owned());
        }
    }
    vus.sort();
    vus.dedup();
    vus
}

/// Un port écrit qu'Avash ne lit pas : un nom de service (`Port https`), ou un
/// nombre hors bornes, que `ssh` refuse.
fn port_illisible(valeur: &str) -> bool {
    !valeur.is_empty() && lire_port(valeur).is_none()
}

/// Un port écrit en chiffres. OpenSSH refuse « Port 0 » (« Bad port »).
fn lire_port(valeur: &str) -> Option<u16> {
    valeur.parse::<u16>().ok().filter(|p| *p != 0)
}

fn resolve_includes_borne(
    content: &str,
    base: &Path,
    depth: usize,
    deja_inclus: &mut std::collections::HashSet<(PathBuf, String)>,
    contexte_appelant: &str,
) -> String {
    if depth >= MAX_INCLUDE_DEPTH {
        let mut out = content.to_owned() + "\n";
        signaler_un_inclus(&mut out, "Include > 16");
        return out;
    }
    let mut out = String::with_capacity(content.len());
    // Le bloc en cours dans CE fichier, rétabli après chaque fichier inclus : ce que
    // le suivant écrit avant son premier `Host` vaut pour l'appelant, et non pour le
    // dernier bloc du précédent.
    let mut contexte = contexte_appelant.to_owned();
    for raw in content.lines() {
        let (cle, patterns) = decouper_directive(raw.trim());
        if !cle.eq_ignore_ascii_case("include") {
            if cle.eq_ignore_ascii_case("host") {
                contexte = format!("Host {patterns}");
            } else if cle.eq_ignore_ascii_case("match") {
                "Match".clone_into(&mut contexte);
            }
            out.push_str(raw);
            out.push('\n');
            continue;
        }
        let dans_un_bloc = !contexte.is_empty();
        if dans_un_bloc {
            out.push_str(INCLUS_DEBUT);
            out.push(' ');
            out.push_str(&contexte);
            out.push('\n');
        }
        let retablir = |out: &mut String| {
            out.push_str(RETOUR_DE_CONTEXTE);
            if !contexte.is_empty() {
                out.push(' ');
                out.push_str(&contexte);
            }
            out.push('\n');
        };
        for pattern in mots_cites(patterns) {
            let inclus::Cible::Fichiers(chemins) = inclus::trouver(&pattern, base) else {
                signaler_un_inclus(&mut out, &pattern);
                continue;
            };
            for path in chemins {
                if deja_inclus.len() >= MAX_INCLUDE_FICHIERS {
                    signaler_un_inclus(&mut out, &pattern);
                    break;
                }
                let canonique = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                if !deja_inclus.insert((canonique, contexte.clone())) {
                    continue; // déjà inclus dans ce contexte : cycle ou doublon
                }
                // Un octet hors UTF-8 (commentaire en Latin-1) ne cache pas le
                // reste du fichier : `ssh` le lit.
                let lu = std::fs::read(&path);
                if lu
                    .as_ref()
                    .is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound)
                {
                    signaler_un_inclus(&mut out, &path.display().to_string());
                }
                if let Ok(inner) = lu.map(|o| String::from_utf8_lossy(&o).into_owned()) {
                    // Toujours depuis `~/.ssh`, même pour un `Include` écrit
                    // dans un fichier déjà inclus : `ssh` fait ainsi.
                    out.push_str(&resolve_includes_borne(
                        &inner,
                        base,
                        depth + 1,
                        deja_inclus,
                        &contexte,
                    ));
                    out.push('\n');
                    retablir(&mut out);
                }
            }
        }
        if dans_un_bloc {
            out.push_str(INCLUS_FIN);
            out.push('\n');
        }
        retablir(&mut out);
    }
    out
}

/// Le contexte que rétablit une ligne [`RETOUR_DE_CONTEXTE`].
enum Contexte<'a> {
    /// Hors de tout bloc : les directives valent pour tous les hôtes.
    Global,
    /// Dans un bloc `Host`, de ces motifs.
    Host(&'a str),
    /// Dans un bloc `Match`, dont Avash n'évalue pas les conditions.
    Match,
}

fn contexte_retabli(valeur: &str) -> Contexte<'_> {
    let valeur = valeur.trim();
    if valeur.is_empty() {
        return Contexte::Global;
    }
    let (cle, motifs) = decouper_directive(valeur);
    if cle.eq_ignore_ascii_case("host") {
        Contexte::Host(motifs)
    } else {
        Contexte::Match
    }
}

/// Les arguments d'une valeur, découpés comme `argv_split` d'OpenSSH
/// (`misc.c`) : séparés par des espaces ou des tabulations, sans les guillemets
/// doubles ou simples, qui peuvent ouvrir au milieu d'un mot. `\` ne protège que
/// `\`, `'`, `"` et, hors guillemets, l'espace : `C:\Users\Alice` reste entier.
/// `None` si une citation n'est pas refermée : `ssh` refuse alors le fichier.
fn arguments(valeur: &str) -> Option<Vec<String>> {
    arguments_sous(valeur, cfg!(windows))
}

/// [`arguments`], la plateforme donnée. Sous Windows, les deux barres qui ouvrent
/// un chemin réseau (`\\serveur\partage`) restent deux : réduites à une, elles ne
/// désigneraient plus rien.
fn arguments_sous(valeur: &str, windows: bool) -> Option<Vec<String>> {
    let mut mots = Vec::new();
    let mut car = valeur.chars().peekable();
    loop {
        while car.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
        if car.peek().is_none() {
            return Some(mots);
        }
        let mut mot = String::new();
        let mut guillemet: Option<char> = None;
        while let Some(c) = car.next() {
            match (guillemet, c) {
                (_, '\\') => match car.peek() {
                    Some(&suivant @ ('\\' | '\'' | '"')) => {
                        car.next();
                        let reseau = windows
                            && mot.is_empty()
                            && suivant == '\\'
                            && car
                                .peek()
                                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '?' | '.'));
                        if reseau {
                            mot.push('\\');
                        }
                        mot.push(suivant);
                    }
                    Some(' ') if guillemet.is_none() => {
                        car.next();
                        mot.push(' ');
                    }
                    _ => mot.push('\\'),
                },
                (None, ' ' | '\t') => break,
                (None, '"' | '\'') => guillemet = Some(c),
                (Some(g), _) if c == g => guillemet = None,
                _ => mot.push(c),
            }
        }
        if guillemet.is_some() {
            return None;
        }
        mots.push(mot);
    }
}

/// Les arguments d'une valeur qu'on lit même mal citée : à défaut, ses mots.
fn mots_cites(valeur: &str) -> Vec<String> {
    let mut mots =
        arguments(valeur).unwrap_or_else(|| valeur.split_whitespace().map(str::to_owned).collect());
    mots.retain(|m| !m.is_empty());
    mots
}

/// Les motifs d'une ligne `Host`. Tout ce qui lit, cherche ou réécrit un bloc
/// passe par ici : `Host "web"` et `Host web` déclarent le même hôte.
pub(crate) fn motifs_de(valeur: &str) -> Vec<String> {
    mots_cites(valeur)
}

/// Cette ligne `Host` ne nomme-t-elle que `alias` ?
fn ne_nomme_que(valeur: &str, alias: &str) -> bool {
    matches!(motifs_de(valeur).as_slice(), [seul] if seul == alias)
}

/// Une valeur écrite pour qu'[`arguments`] la relise telle quelle. Une barre
/// oblique inverse n'est doublée que là où elle protégerait la suite :
/// `C:\Users\Alice` et `DOMAINE\alice` s'écrivent tels quels.
fn citer(valeur: &str) -> String {
    let guillemets = valeur.starts_with('#')
        || valeur.contains(|c: char| c.is_whitespace() || matches!(c, '\'' | '"'));
    let mut out = String::with_capacity(valeur.len() + 2);
    let mut reste = valeur;
    if guillemets {
        out.push('"');
    }
    while let Some(c) = reste.chars().next() {
        let barres = reste.len() - reste.trim_start_matches('\\').len();
        if barres > 0 {
            reste = &reste[barres..];
            // En fin de valeur, elle protégerait le guillemet ou l'espace d'une note.
            let double = barres > 1 || reste.is_empty() || reste.starts_with(['\'', '"']);
            out.push_str(&"\\".repeat(if double { 2 * barres } else { 1 }));
            continue;
        }
        if c == '"' {
            out.push('\\');
        }
        out.push(c);
        reste = &reste[c.len_utf8()..];
    }
    if guillemets {
        out.push('"');
    }
    out
}

/// Correspondance de motif minimale : `*` et `?`, sans classes, comme
/// `match_pattern` d'OpenSSH. Un `Include` suit `glob(3)` : voir `inclus`.
///
/// Balayage unique des octets avec un seul point de repli (dernière étoile vue
/// et position à reprendre) : O(n*m). Une version récursive ferait un retour
/// arrière exponentiel sur un motif à plusieurs étoiles (`conf.d/*a*a…*b`)
/// face à un long nom sans correspondance.
///
/// Exposée (fonction pure) pour la cible cargo-fuzz `glob_match_pur`, qui rejoue
/// ce cas pathologique sous `-timeout`.
#[must_use]
pub fn glob_match(pattern: &str, name: &str) -> bool {
    let p = pattern.as_bytes();
    let n = name.as_bytes();
    let (mut pi, mut ni) = (0, 0);
    // `etoile` = index dans `p` de la dernière `*` rencontrée ; `repli` = index
    // dans `n` à partir duquel cette `*` reprendra en avalant un octet de plus.
    let mut etoile: Option<usize> = None;
    let mut repli = 0;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            etoile = Some(pi);
            repli = ni;
            pi += 1;
        } else if let Some(e) = etoile {
            // Pas de correspondance ici : l'étoile avale un octet de plus.
            pi = e + 1;
            repli += 1;
            ni = repli;
        } else {
            return false;
        }
    }
    // Nom épuisé : le reste du motif ne doit être que des étoiles.
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

/// La valeur d'une directive à un argument, telle que `ssh` la lit.
///
/// OpenSSH permet de citer une valeur qui contient une espace
/// (`IdentityFile "~/ma clé"`, `IdentityFile ~/ma\ clé`). Gardées littéralement,
/// ces écritures rendraient la clé (ou le `HostName`) introuvable. Une valeur que
/// `ssh` refuserait (citation ouverte, plusieurs arguments) se lit au mieux :
/// entière, sans la paire de guillemets qui l'entoure.
fn dequote(value: &str) -> std::borrow::Cow<'_, str> {
    let v = value.trim();
    if !v.contains(['"', '\'', '\\']) {
        return v.into();
    }
    match arguments(v).as_deref() {
        Some([seul]) => seul.clone().into(),
        _ => ['"', '\'']
            .iter()
            .find_map(|g| v.strip_prefix(*g)?.strip_suffix(*g))
            .unwrap_or(v)
            .into(),
    }
}

/// La valeur d'un `ProxyJump`. `ssh` la prend brute jusqu'au premier `#`, même
/// collé à un nom, et laisse le shell retirer les guillemets.
fn valeur_de_rebond(brute: &str) -> std::borrow::Cow<'_, str> {
    dequote(brute.split('#').next().unwrap_or_default())
}

/// Découpe une ligne de configuration SSH (déjà rognée à gauche) en mot-clé et
/// valeur, comme `strdelim` d'OpenSSH (`misc.c`, appelé par
/// `process_config_line`) : le mot-clé s'arrête au premier blanc ou `=`, puis
/// on saute les blancs et UN seul `=` entouré de blancs facultatifs.
/// `HostName x`, `HostName=x`, `HostName = x`, `HostName =x` et `HostName= x`
/// sont donc équivalents ; `HostName==x` vaut l'adresse `=x`, comme chez
/// OpenSSH.
///
/// Tous les lecteurs de directives passent par ici : découper sur le seul
/// blanc ferait de `HostName=example.org` le mot-clé inconnu
/// `hostname=example.org` (hôte sans adresse), et un bloc `Host=b` ne serait
/// pas vu comme un bloc.
pub(crate) fn decouper_directive(ligne: &str) -> (&str, &str) {
    let (cle, reste) = decouper_directive_brute(ligne);
    (cle, sans_commentaire_final(reste).trim_end())
}

/// Comme [`decouper_directive`], sans couper le commentaire final de la valeur.
///
/// Comme `process_config_line`, un mot-clé vide au premier découpage (`=Host
/// b`, ` = HostName zz`) se relit une fois dans la suite de la ligne ; vide
/// encore (`==Host b`), la ligne est ignorée. Vérifié par `ssh -G` : `=Host b`
/// ouvre le bloc `b`.
///
/// Une marque d'ordre (U+FEFF) en tête est sautée : sans quoi le premier hôte
/// d'un fichier qui en porte une disparaîtrait ([`contient_marque_d_ordre`]).
fn decouper_directive_brute(ligne: &str) -> (&str, &str) {
    let ligne = ligne.trim_start_matches(MARQUE_D_ORDRE);
    match decouper_un_mot_cle(ligne) {
        ("", reste) if !reste.is_empty() => match decouper_un_mot_cle(reste) {
            ("", _) => ("", ""),
            trouve => trouve,
        },
        trouve => trouve,
    }
}

/// Un passage de `strdelim` : le mot-clé, puis la valeur brute.
fn decouper_un_mot_cle(ligne: &str) -> (&str, &str) {
    // Mot-clé guillemeté (`"User" u1`) : `strdelim` retire les guillemets et
    // ne saute ensuite que les blancs. Sans guillemet fermant, il rend NULL et
    // OpenSSH ignore la ligne.
    if let Some(apres) = ligne.strip_prefix('"') {
        return apres
            .split_once('"')
            .map_or(("", ""), |(cle, reste)| (cle, reste.trim_start()));
    }
    let Some(fin_cle) = ligne.find(|c: char| c.is_whitespace() || c == '=') else {
        return (ligne, "");
    };
    let (cle, reste) = ligne.split_at(fin_cle);
    // Un `=` collé au mot-clé est le séparateur ; sinon on saute les blancs
    // puis au plus un `=`. Un second `=` fait partie de la valeur.
    let reste = reste.strip_prefix('=').map_or_else(
        || {
            let reste = reste.trim_start();
            reste.strip_prefix('=').unwrap_or(reste)
        },
        |apres| apres,
    );
    (cle, reste.trim_start())
}

/// Coupe la valeur d'une directive au commentaire qui la termine.
///
/// OpenSSH lit la ligne en coupant le commentaire (`argv_split` de `misc.c`,
/// `terminate_on_comment`) : un `#` qui OUVRE un mot, hors guillemets doubles
/// ou simples, termine la ligne. `HostName srv # note` vaut donc `srv`.
/// `srv#note` et `"a # b"` restent entiers ; une barre oblique inverse protège
/// ce qu'elle protège dans `argv_split` (voir [`arguments`]), et rien d'autre.
/// Exception d'OpenSSH : les
/// directives qui prennent la fin de ligne brute (`ProxyCommand`,
/// `LocalCommand`, `RemoteCommand`, `KnownHostsCommand`) gardent leur `#`.
/// Avash ne les interprète pas : il les reconduit telles quelles à l'édition.
fn sans_commentaire_final(valeur: &str) -> &str {
    let mut guillemet: Option<char> = None;
    let mut debut_de_mot = true;
    let mut echappe = false;
    for (i, c) in valeur.char_indices() {
        let protege = |s: char| matches!(s, '\\' | '\'' | '"') || (s == ' ' && guillemet.is_none());
        if echappe {
            echappe = false;
            debut_de_mot = false;
            continue;
        }
        match (guillemet, c) {
            (_, '\\') => echappe = valeur[i + 1..].starts_with(protege),
            (Some(g), _) if c == g => guillemet = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => guillemet = Some(c),
            (None, '#') if debut_de_mot => return &valeur[..i],
            _ => {}
        }
        debut_de_mot = guillemet.is_none() && (c == ' ' || c == '\t');
    }
    valeur
}

/// Le commentaire qui termine une ligne de directive (`# note`), s'il y en a
/// un : ce que [`decouper_directive`] retire de la valeur.
fn commentaire_final(ligne: &str) -> Option<&str> {
    let (_, brut) = decouper_directive_brute(ligne.trim_start());
    let valeur = sans_commentaire_final(brut);
    (valeur.len() < brut.len()).then(|| brut[valeur.len()..].trim_end())
}

/// Retient une directive de connexion dans le bloc `h`, si le champ est encore
/// libre.
fn noter_directive(h: &mut SshHost, key: &str, value: &str) {
    // « La première valeur obtenue est retenue » vaut aussi
    // À L'INTÉRIEUR d'un bloc : `User alice` puis `User root`
    // donne « alice », comme `ssh`. On ne remplit donc qu'un
    // champ encore `None`.
    //
    // Une valeur VIDE (`HostName` sans argument, `User ""`) ne
    // compte pas comme première valeur : la retenir masquerait
    // la vraie valeur écrite après, et une adresse vide passe
    // `hostname.unwrap_or(alias)`. Même raison que pour
    // `Port 0` ci-dessous.
    let valeur = if key == "proxyjump" {
        valeur_de_rebond(value)
    } else {
        dequote(value)
    };
    match key {
        "hostname" if h.hostname.is_none() && !valeur.is_empty() => {
            h.hostname = Some(valeur.to_string());
        }
        "user" if h.user.is_none() && !valeur.is_empty() => {
            h.user = Some(valeur.to_string());
        }
        // OpenSSH refuse « Port 0 » (« Bad port ») : un port
        // rejeté ne vaut pas première valeur, on laisse le
        // champ vide, une occurrence valide suivante servira.
        "port" if h.port.is_none() => h.port = lire_port(&valeur),
        "identityfile" if h.identity_file.is_none() && !valeur.is_empty() => {
            h.identity_file = Some(valeur.to_string());
        }
        "proxyjump" if h.proxy_jump.is_none() && !valeur.is_empty() => {
            h.proxy_jump = Some(valeur.to_string());
        }
        _ => {}
    }
}

/// Lit un commentaire de convention Avash dans le bloc `h` : `#Tags: a, b`
/// étiquette l'hôte, `#Folder: chemin` le range. Le premier gagne, comme les
/// directives SSH ; une valeur vide ne compte pas.
fn noter_commentaire_avash(h: &mut SshHost, rest: &str) {
    let rest = rest.trim_start();
    if let Some(list) = rest
        .strip_prefix("Tags:")
        .or_else(|| rest.strip_prefix("tags:"))
    {
        if h.tags.is_empty() {
            h.tags = list
                .split(',')
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect();
        }
    } else if let Some(path) = rest
        .strip_prefix("Folder:")
        .or_else(|| rest.strip_prefix("folder:"))
    {
        if h.folder.is_empty() {
            h.folder = crate::folders::normalize(path);
        }
    }
}

/// Blocs `Host` du fichier, motifs bruts et champs parsés, dans l'ordre.
///
/// L'`alias` de chaque bloc reste vide : [`parse_config_str`] en tire un de
/// chaque motif pour la liste éditable, tandis que [`resoudre_hote_dans`] a
/// besoin de tous les motifs (`!prod *`) pour appliquer les valeurs par défaut
/// d'un bloc à joker.
///
/// Les directives écrites avant le premier `Host` valent pour tous les hôtes,
/// comme chez OpenSSH : elles forment un bloc implicite `Host *`, en tête. Ce
/// bloc, comme ceux que rouvre un retour d'`Include`, n'est pas un hôte de la
/// liste (`listable` faux).
fn blocs_bruts(content: &str) -> Vec<Bloc> {
    let mut hosts: Vec<Bloc> = Vec::new();
    // Bloc implicite du contexte global, ouvert à la première directive.
    let global = || Bloc {
        hote: SshHost {
            ..Default::default()
        },
        motifs: vec!["*".to_owned()],
        listable: false,
        commande: false,
        port_illisible: None,
        de_dossier: false,
    };
    // Le marqueur d'un bloc de réglages de dossier vaut pour le `Host` de la
    // ligne suivante (voir `reglages_dossier::fin_du_bloc`, même règle).
    let mut annonce = false;
    let mut current: Option<Bloc> = None;
    // Dans un bloc `Match`, dont Avash n'évalue pas les conditions.
    let mut ignore = false;
    let mut au_debut = true;

    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() {
            annonce = false;
            continue;
        }
        // Conventions Avash (`#Tags:`, `#Folder:`) : des commentaires pour
        // OpenSSH, lus ici pour le bloc en cours.
        if let Some(rest) = line.strip_prefix('#') {
            annonce = reglages_dossier::dossier_annonce(line).is_some();
            if let Some(h) = current.as_mut() {
                noter_commentaire_avash(&mut h.hote, rest);
            }
            continue;
        }
        let de_dossier = std::mem::take(&mut annonce);
        let (key, value) = decouper_directive(line);
        let (key, value) = (key.to_lowercase(), value.to_string());

        match key.as_str() {
            "host" => {
                if let Some(h) = current.take() {
                    hosts.push(h);
                }
                ignore = false;
                au_debut = false;
                current = Some(Bloc {
                    hote: SshHost::default(),
                    motifs: motifs_de(&value),
                    listable: !de_dossier,
                    commande: false,
                    port_illisible: None,
                    de_dossier,
                });
            }
            // Retour d'un `Include` au contexte du fichier appelant.
            "avashcontexte" => {
                if let Some(h) = current.take() {
                    hosts.push(h);
                }
                au_debut = false;
                match contexte_retabli(&value) {
                    Contexte::Global => {
                        ignore = false;
                        current = Some(global());
                    }
                    Contexte::Host(motifs) => {
                        ignore = false;
                        current = Some(Bloc {
                            hote: SshHost::default(),
                            motifs: motifs_de(motifs),
                            listable: false,
                            commande: false,
                            port_illisible: None,
                            de_dossier: false,
                        });
                    }
                    Contexte::Match => ignore = true,
                }
            }
            // Un bloc `Match` ferme le bloc `Host` courant, sinon ses
            // directives seraient attribuées au dernier hôte rencontré : un
            // `Match exec ...` jamais satisfait changerait l'utilisateur et le
            // port d'un hôte.
            //
            // Avash n'évalue pas les conditions de `Match` (elles dépendent de
            // l'hôte cible, de l'utilisateur courant, voire d'une commande) :
            // on ferme le bloc et on ignore ce qu'il contient, plutôt que de
            // l'appliquer à tort.
            "match" => {
                if let Some(h) = current.take() {
                    hosts.push(h);
                }
                current = None;
                ignore = true;
                au_debut = false;
            }
            _ => {
                if current.is_none() && !ignore && au_debut {
                    current = Some(global());
                }
                if let Some(b) = current.as_mut() {
                    b.noter(&key, &value);
                }
            }
        }
    }
    if let Some(h) = current.take() {
        hosts.push(h);
    }
    hosts
}

/// Un bloc de la configuration aplatie.
struct Bloc {
    hote: SshHost,
    /// Les motifs de sa ligne `Host`, sans leurs guillemets.
    motifs: Vec<String>,
    /// Faux pour le bloc implicite du contexte global et pour un bloc rouvert
    /// après un `Include` : ni l'un ni l'autre n'est un hôte de la liste.
    listable: bool,
    /// Un `ProxyCommand`, `none` compris, y vient avant tout `ProxyJump` :
    /// OpenSSH ignore alors les `ProxyJump` qui suivent.
    commande: bool,
    /// Un `Port https` y vient avant tout port en chiffres : il l'emporte chez
    /// `ssh`, la fiche ne doit pas montrer le suivant.
    port_illisible: Option<String>,
    /// Le bloc de réglages d'un dossier : il nomme des hôtes sans les déclarer.
    de_dossier: bool,
}

impl Bloc {
    fn noter(&mut self, key: &str, value: &str) {
        // Avash n'écrit jamais de `HostName` dans un bloc de dossier : c'est un
        // hôte, derrière un marqueur resté seul.
        if key == "hostname" && self.de_dossier {
            self.de_dossier = false;
            self.listable = true;
        }
        if key == "proxycommand" && self.hote.proxy_jump.is_none() && !value.is_empty() {
            self.commande = true;
        }
        if key == "port" && self.hote.port.is_none() {
            let port = dequote(value);
            if port_illisible(&port) {
                self.port_illisible = Some(port.into_owned());
            }
            if self.port_illisible.is_some() {
                return;
            }
        }
        noter_directive(&mut self.hote, key, value);
    }
}

/// Parse `~/.ssh/config` en liste ÉDITABLE : un hôte par alias littéral, les
/// blocs à joker (`Host *`, `Host !prod`) écartés, car ils ne désignent pas un
/// hôte connectable. Leurs valeurs par défaut sont appliquées à la résolution
/// ([`resoudre_hote`]), pas ici, pour que la liste et le formulaire d'édition
/// ne montrent que ce que l'utilisateur a écrit dans le bloc.
#[must_use]
pub fn parse_config_str(content: &str) -> Vec<SshHost> {
    let mut expanded = Vec::new();
    for b in blocs_bruts(content).into_iter().filter(|b| b.listable) {
        for alias in b.motifs {
            expanded.push(SshHost {
                alias,
                ..b.hote.clone()
            });
        }
    }
    // Un alias qui commence par `#` ou contient une espace ne s'écrit qu'entre
    // guillemets : la fiche le refuserait (`validate_alias`), et `ssh` refuse
    // l'espace dans un nom demandé. La liste ne le propose pas.
    expanded.retain(|h| {
        !h.alias
            .contains(|c: char| matches!(c, '*' | '?') || c.is_whitespace())
            && !h.alias.starts_with(['!', '#'])
    });
    expanded
}

/// Un bloc `Host` s'applique-t-il à `alias` ? (sémantique OpenSSH)
///
/// Le bloc s'applique si au moins un motif positif correspond ET qu'aucun motif
/// de négation `!` ne correspond : un `!motif` qui matche annule tout le bloc,
/// un bloc de négations seules ne matche jamais. La comparaison porte sur
/// l'alias tapé, pas sur le `HostName`, et **distingue la casse**.
///
/// OpenSSH (`match_cfg_line`) compare l'alias tel quel ; seul le `HostName`
/// final est abaissé. Sous `Host prod` (User, Port) puis `Host PROD`
/// (`HostName`), `ssh -G PROD` n'applique que le second bloc.
fn bloc_s_applique(motifs: &[String], alias: &str) -> bool {
    let mut positif = false;
    for jeton in motifs {
        if let Some(negatif) = jeton.strip_prefix('!') {
            if glob_match(negatif, alias) {
                return false;
            }
        } else if glob_match(jeton, alias) {
            positif = true;
        }
    }
    positif
}

/// Résout un alias en appliquant les valeurs par défaut posées par les blocs à
/// motif (`Host *`, `Host *.interne`…), comme le fait `ssh <alias>`.
///
/// On reproduit « la première valeur obtenue est retenue » d'OpenSSH : parcours
/// des blocs dans l'ordre du fichier, en ne remplissant qu'un champ encore
/// `None`. Un `Host *` placé en fin de fichier (disposition recommandée par le
/// man) ne peut donc pas écraser un bloc littéral placé avant. Les conventions
/// Avash `tags` et `folder`, elles, restent propres au bloc littéral. Comme
/// chez OpenSSH `IdentityFile` s'accumule et toutes les clés sont tentées alors
/// que [`SshHost`] n'en garde qu'une, « première valeur » est ici une
/// approximation acceptable.
///
/// Rend `None` si aucun bloc littéral ne déclare exactement `alias` : ce n'est
/// pas un hôte connu d'Avash.
#[must_use]
pub fn resoudre_hote_dans(content: &str, alias: &str) -> Option<SshHost> {
    let (resolu, trouve) = resoudre_avec_motifs(content, alias);
    trouve.then_some(resolu)
}

/// Un maillon `ProxyJump` résolu comme OpenSSH le ferait : son bloc littéral
/// s'il en a un, et dans tous les cas les blocs à motif qui le visent.
///
/// `ssh -G db.test` sous `Host *.test` applique user, port et clé du motif.
/// Sans bloc littéral, `hostname` reste vide : le maillon est alors l'adresse
/// elle-même.
#[must_use]
pub fn resoudre_maillon_dans(content: &str, hote: &str) -> SshHost {
    resoudre_avec_motifs(content, hote).0
}

/// La directive de mandataire (`ProxyJump` ou `ProxyCommand`) qui s'applique
/// à `hote`, s'il y en a une : la première valeur rencontrée gagne, comme chez
/// OpenSSH, et `none` n'en est pas une. `ProxyJump none` n'écarte que les
/// `ProxyJump` suivants, un `ProxyCommand` écrit plus bas s'applique encore ;
/// `ProxyCommand none` écarte les deux. Les lignes avant le premier `Host`
/// valent pour tous les hôtes ; un bloc `Match`, dont Avash n'évalue pas les
/// conditions, est ignoré.
///
/// Chez OpenSSH, un rebond dont le bloc porte son propre mandataire passe par
/// ce mandataire ; Avash ne sait pas chaîner ainsi, et le joindre en direct
/// prendrait une autre route. Ce repérage permet de refuser plutôt.
#[must_use]
pub fn mandataire_dans(content: &str, hote: &str) -> Option<&'static str> {
    let mut sans_rebond = false;
    for (cle, valeur) in directives_de(content, hote) {
        match cle.as_str() {
            "proxyjump" if sans_rebond => {}
            "proxyjump" if valeur_de_rebond(valeur).eq_ignore_ascii_case("none") => {
                sans_rebond = true;
            }
            "proxyjump" => return Some("ProxyJump"),
            "proxycommand" => {
                return (!valeur.eq_ignore_ascii_case("none")).then_some("ProxyCommand");
            }
            _ => {}
        }
    }
    None
}

/// Les directives qui s'appliquent à `hote`, dans l'ordre du fichier, mots-clés
/// en minuscules, valeurs telles qu'écrites, les vides écartées. La première d'un mot-clé l'emporte. Les
/// blocs `Match` n'y sont pas : Avash n'évalue pas leurs conditions. Un
/// `ProxyCommand` garde sa fin de ligne entière, `#` et guillemets compris, que
/// `ssh` passe au shell.
fn directives_de<'a>(
    content: &'a str,
    hote: &'a str,
) -> impl Iterator<Item = (String, &'a str)> + 'a {
    let mut s_applique = true;
    content.lines().filter_map(move |brute| {
        let ligne = brute.trim();
        if ligne.is_empty() || ligne.starts_with('#') {
            return None;
        }
        let (cle, valeur) = decouper_directive(ligne);
        let cle = cle.to_ascii_lowercase();
        match cle.as_str() {
            "host" => s_applique = bloc_s_applique(&motifs_de(valeur), hote),
            "match" => s_applique = false,
            "proxycommand" => {
                let commande = decouper_directive_brute(ligne).1;
                return (s_applique && !commande.is_empty()).then_some((cle, commande));
            }
            "avashcontexte" => {
                s_applique = match contexte_retabli(valeur) {
                    Contexte::Global => true,
                    Contexte::Host(motifs) => bloc_s_applique(&motifs_de(motifs), hote),
                    Contexte::Match => false,
                };
            }
            _ => {
                return (s_applique && !dequote(valeur).is_empty()).then_some((cle, valeur));
            }
        }
        None
    })
}

/// Ce que la configuration dit de la vérification et des clés de `hote` :
/// `HostKeyAlias`, `StrictHostKeyChecking`, `UserKnownHostsFile`,
/// `IdentitiesOnly` et tous ses `IdentityFile`, qui s'accumulent.
#[must_use]
pub fn regles_dans(content: &str, hote: &str) -> ssh::ReglesSsh {
    regles_pour(content, hote, None, None)
}

/// [`regles_dans`] avec le compte et le port qu'un maillon de `ProxyJump` écrit
/// lui-même : les jetons `%r` et `%p` les prennent, comme chez `ssh`.
fn regles_pour(
    content: &str,
    hote: &str,
    compte: Option<&str>,
    port: Option<u16>,
) -> ssh::ReglesSsh {
    let (mut nom, mut stricte, mut seules, mut fichiers) = (None, None, None, None);
    let mut cles_declarees = Vec::new();
    let mut cles_usuelles = true;
    let mut agent = None;
    let mut sans_cle = None;
    let mut resolu = resoudre_avec_motifs(content, hote).0;
    resolu.user = compte.map(str::to_owned).or(resolu.user);
    resolu.port = port.or(resolu.port);
    // `%k` est le `HostKeyAlias`, où qu'il soit écrit.
    let nom_k = directives_de(content, hote)
        .find(|(cle, _)| cle == "hostkeyalias")
        .map_or_else(|| hote.to_owned(), |(_, v)| dequote(v).into_owned());
    for (cle, brute) in directives_de(content, hote) {
        let valeur = dequote(brute);
        let oui = || valeur.eq_ignore_ascii_case("yes") || valeur.eq_ignore_ascii_case("true");
        match cle.as_str() {
            "hostkeyalias" => {
                nom.get_or_insert_with(|| valeur.to_string());
            }
            "stricthostkeychecking" => {
                stricte.get_or_insert_with(oui);
            }
            "identitiesonly" => {
                seules.get_or_insert_with(oui);
            }
            "identityfile" => {
                cles_usuelles = false;
                if !valeur.eq_ignore_ascii_case("none") {
                    cles_declarees.push(developper_chemin(&valeur, &resolu, &nom_k));
                }
            }
            "pubkeyauthentication" => {
                sans_cle.get_or_insert_with(|| {
                    valeur.eq_ignore_ascii_case("no") || valeur.eq_ignore_ascii_case("false")
                });
            }
            "identityagent" => {
                agent.get_or_insert_with(|| {
                    ssh::Agent::declare(&valeur, |v| developper_chemin(v, &resolu, &nom_k))
                });
            }
            "userknownhostsfile" => {
                fichiers.get_or_insert_with(|| fichiers_known_hosts(brute, &resolu, &nom_k));
            }
            _ => {}
        }
    }
    ssh::ReglesSsh {
        nom_de_cle: nom,
        cle_connue_exigee: stricte.unwrap_or(false),
        known_hosts_remplace: fichiers.as_ref().is_some_and(|(_, le_sien)| !le_sien),
        autres_known_hosts: fichiers.map_or_default(|(autres, _)| autres),
        identites_seules: seules.unwrap_or(false),
        cles_declarees,
        cles_usuelles,
        agent: agent.unwrap_or_default(),
        sans_cle: sans_cle.unwrap_or(false),
    }
}

/// Les fichiers d'un `UserKnownHostsFile`, sauf celui de l'utilisateur, déjà lu,
/// et `/dev/null` (`NUL` sous Windows), l'usage pour n'en avoir aucun ; puis si
/// celui de l'utilisateur y est nommé.
fn fichiers_known_hosts(valeur: &str, hote: &SshHost, nom_k: &str) -> (Vec<PathBuf>, bool) {
    let le_sien = ssh::chemin_known_hosts();
    let nul = |c: &Path| {
        c == Path::new("/dev/null") || (cfg!(windows) && c.as_os_str().eq_ignore_ascii_case("nul"))
    };
    let (siens, mut autres): (Vec<_>, Vec<_>) = mots_cites(valeur)
        .iter()
        .filter(|m| !m.eq_ignore_ascii_case("none"))
        .map(|m| developper_chemin(m, hote, nom_k))
        .partition(|c| Some(c) == le_sien.as_ref());
    autres.retain(|c| !nul(c));
    (autres, !siens.is_empty())
}

/// Refus d'une cible qu'Avash ne saurait joindre par la route que `ssh`
/// prendrait : un `ProxyCommand` s'applique à elle. Avash ne lance pas de
/// commande mandataire, et ouvrir `HostName:Port` en direct serait une autre
/// route, peut-être vers une autre machine du réseau local, qui recevrait la
/// clé, voire le mot de passe. De même si une route a pu se trouver dans un
/// fichier non lu, ou si le port n'est pas compris. Rend le message à opposer,
/// ou `None`.
///
/// Un `ProxyJump` n'est pas refusé : il se suit par [`rebonds_dans`].
#[must_use]
pub fn route_refusee(content: &str, alias: &str) -> Option<String> {
    if mandataire_dans(content, alias) == Some("ProxyCommand") {
        return Some(format!(
            "L'hôte « {alias} » passe par un ProxyCommand dans ~/.ssh/config : Avash \
             ne lance pas de commande mandataire, et ne le joindra pas en direct par \
             une autre route. Remplacez-le par ProxyJump, ou utilisez ssh pour cet hôte."
        ));
    }
    inclus_non_lu(content, alias).or_else(|| port_refuse(content, alias))
}

/// Le refus d'un hôte à qui s'applique un `Include` qu'Avash n'a pas lu.
fn inclus_non_lu(content: &str, alias: &str) -> Option<String> {
    let (_, chemin) = directives_de(content, alias)
        .find(|(cle, _)| cle.eq_ignore_ascii_case(INCLUS_ILLISIBLE))?;
    let chemin = dequote(chemin);
    Some(format!(
        "Un fichier inclus par ~/.ssh/config n'a pas pu être lu : {chemin}. Il peut donner \
         une autre route à l'hôte « {alias} » : Avash ne le joindra pas sans l'avoir lu."
    ))
}

/// Le refus d'un hôte dont le `Port` n'est pas un nombre : `ssh` en viserait un
/// autre que 22.
fn port_refuse(content: &str, alias: &str) -> Option<String> {
    let port = port_incompris(content, alias)?;
    Some(format!(
        "Le port de l'hôte « {alias} » est écrit « {port} » dans ~/.ssh/config : Avash n'y \
         lit qu'un numéro de 1 à 65535, pas un nom de service."
    ))
}

/// Le premier `Port` qui s'applique à `alias`, s'il n'est pas un nombre.
fn port_incompris(content: &str, alias: &str) -> Option<String> {
    let (_, port) = directives_de(content, alias).find(|(cle, _)| cle == "port")?;
    let port = dequote(port);
    lire_port(&port).is_none().then(|| port.into_owned())
}

/// Adresse, port et utilisateur effectifs d'un hôte résolu : le nom d'hôte
/// sinon l'alias, le port 22 par défaut, l'utilisateur courant faute de `User`.
#[must_use]
pub fn adresse_de(h: &SshHost) -> (String, u16, String) {
    (
        h.hostname.clone().unwrap_or_else(|| h.alias.clone()),
        h.port.unwrap_or(22),
        h.user.clone().unwrap_or_else(ssh::current_username),
    )
}

/// Résout une chaîne `ProxyJump` en rebonds concrets, comme OpenSSH : chaque
/// maillon `[user@]hote[:port]` est la destination `ssh -l user -p port hote`,
/// où `hote` se résout dans `content` (blocs à motif compris) et où
/// l'utilisateur et le port explicites du maillon priment. Faute de clé
/// propre, un rebond reprend `cle_de_repli` (celle de la cible). Un premier
/// maillon qui a lui-même un mandataire est refusé : le joindre en direct serait
/// une autre route. Les suivants passent par celui qui les précède, quoi que
/// dise leur bloc : `ssh` les joint par `-J`, qui prime sur le fichier.
pub fn rebonds_dans(
    content: &str,
    proxy_jump: Option<&str>,
    cle_de_repli: Option<&PathBuf>,
) -> Result<Vec<ssh::Hop>, String> {
    let Some(spec) = proxy_jump else {
        return Ok(Vec::new());
    };
    split_proxy_jump(spec)
        .into_iter()
        .enumerate()
        .map(|(rang, maillon)| {
            let mandataire = (rang == 0)
                .then(|| mandataire_dans(content, &maillon.host))
                .flatten();
            if let Some(directive) = mandataire {
                return Err(format!(
                    "Le rebond « {} » a lui-même un {directive} dans ~/.ssh/config : \
                     Avash ne sait pas encore passer par le mandataire d'un rebond, et ne \
                     le joindra pas en direct par une autre route. Mettez ce mandataire dans \
                     la chaîne ProxyJump de l'hôte, avant ce rebond.",
                    maillon.host
                ));
            }
            let refus = inclus_non_lu(content, &maillon.host).or_else(|| {
                maillon
                    .port
                    .is_none()
                    .then(|| port_refuse(content, &maillon.host))
                    .flatten()
            });
            if let Some(refus) = refus {
                return Err(refus);
            }
            let h = resoudre_maillon_dans(content, &maillon.host);
            let (addr, port, user) = adresse_de(&h);
            let regles = regles_pour(
                content,
                &maillon.host,
                maillon.user.as_deref(),
                maillon.port,
            );
            let key_path = regles.cles_declarees.first().or(cle_de_repli).cloned();
            Ok(ssh::Hop {
                addr,
                port: maillon.port.unwrap_or(port),
                auth: ssh::ClientAuth {
                    user: maillon.user.clone().unwrap_or(user),
                    key_path,
                    password: None,
                    regles,
                },
            })
        })
        .collect()
}

/// Résolution commune : l'hôte résolu, et s'il a un bloc littéral.
fn resoudre_avec_motifs(content: &str, alias: &str) -> (SshHost, bool) {
    resoudre_dans_les_blocs(&blocs_bruts(content), alias)
}

/// Les hôtes de [`parse_config_str`], chacun avec les réglages qu'une connexion
/// emploiera (dossier et blocs à motif compris), en une seule lecture.
#[must_use]
pub fn hotes_resolus(content: &str) -> Vec<SshHost> {
    let blocs = blocs_bruts(content);
    // Un fichier inclus à deux endroits déclare deux fois les mêmes hôtes.
    let mut vus = std::collections::HashSet::new();
    parse_config_str(content)
        .into_iter()
        .filter(|h| vus.insert(h.alias.clone()))
        .map(|h| match resoudre_dans_les_blocs(&blocs, &h.alias) {
            (resolu, true) => resolu,
            // `Host prod !prod` : la négation annule le bloc de l'hôte.
            (_, false) => h,
        })
        .collect()
}

fn resoudre_dans_les_blocs(blocs: &[Bloc], alias: &str) -> (SshHost, bool) {
    let mut resolu = SshHost {
        alias: alias.to_string(),
        ..Default::default()
    };
    let mut trouve = false;
    let mut commande_d_abord = false;
    for Bloc {
        hote: bloc,
        motifs,
        commande,
        de_dossier,
        ..
    } in blocs
    {
        if !bloc_s_applique(motifs, alias) {
            continue;
        }
        // Un bloc qui liste EXACTEMENT cet alias est son bloc littéral : lui
        // seul en fait un hôte de la liste et porte ses conventions Avash.
        if !de_dossier && motifs.iter().any(|motif| motif == alias) {
            trouve = true;
            if resolu.tags.is_empty() {
                resolu.tags.clone_from(&bloc.tags);
            }
            if resolu.folder.is_empty() {
                resolu.folder.clone_from(&bloc.folder);
            }
        }
        if resolu.hostname.is_none() {
            resolu.hostname.clone_from(&bloc.hostname);
        }
        if resolu.user.is_none() {
            resolu.user.clone_from(&bloc.user);
        }
        if resolu.port.is_none() {
            resolu.port = bloc.port;
        }
        if resolu.identity_file.is_none() {
            resolu.identity_file.clone_from(&bloc.identity_file);
        }
        if resolu.proxy_jump.is_none() {
            commande_d_abord |= *commande;
            if !commande_d_abord {
                resolu.proxy_jump.clone_from(&bloc.proxy_jump);
            }
        }
    }
    // `HostName` n'admet que `%h`, le nom demandé, et `%%`.
    if let Some(nom) = &mut resolu.hostname {
        *nom = developper_nom(nom, alias);
    }
    resolu.user = resolu
        .user
        .as_deref()
        .map(|u| developper_compte(u, &resolu));
    (resolu, trouve)
}

/// Un `User` tel que `ssh` (10.0 et suivants) le développe pour `hote`.
fn developper_compte(brut: &str, hote: &SshHost) -> String {
    if !brut.contains(['%', '$']) {
        return brut.to_owned();
    }
    let (adresse, port, _) = adresse_de(hote);
    developper_jetons(&developper_variables(brut), |j| match j {
        'd' => repertoire_personnel().map(|p| p.display().to_string()),
        'h' => Some(adresse.clone()),
        'n' => Some(hote.alias.clone()),
        'p' => Some(port.to_string()),
        'u' => Some(ssh::current_username()),
        _ => None,
    })
}

fn developper_nom(nom: &str, alias: &str) -> String {
    developper_jetons(nom, |j| (j == 'h').then(|| alias.to_owned()))
}

/// Remplace les jetons `%x` d'une valeur, `%%` compris. Un jeton que `valeur_de`
/// ne connaît pas reste tel quel : le nom ou le fichier ne se trouvera pas, au
/// lieu d'en désigner un autre.
fn developper_jetons(texte: &str, valeur_de: impl Fn(char) -> Option<String>) -> String {
    let mut sortie = String::with_capacity(texte.len());
    let mut car = texte.chars();
    while let Some(c) = car.next() {
        if c != '%' {
            sortie.push(c);
            continue;
        }
        match car.next() {
            Some('%') => sortie.push('%'),
            Some(j) => match valeur_de(j) {
                Some(v) => sortie.push_str(&v),
                None => sortie.extend(['%', j]),
            },
            None => sortie.push('%'),
        }
    }
    sortie
}

/// Un chemin de `IdentityFile`, `UserKnownHostsFile` ou `IdentityAgent`, tel que
/// `ssh` le développe pour `hote` : `~`, `${VARIABLE}`, puis les jetons.
fn developper_chemin(brut: &str, hote: &SshHost, nom_k: &str) -> PathBuf {
    let texte = developper_variables(brut);
    let (adresse, port, compte) = adresse_de(hote);
    let texte = developper_jetons(&texte, |j| match j {
        'd' => repertoire_personnel().map(|p| p.display().to_string()),
        'h' => Some(adresse.clone()),
        'n' => Some(hote.alias.clone()),
        'k' => Some(nom_k.to_owned()),
        'p' => Some(port.to_string()),
        'r' => Some(compte.clone()),
        'u' => Some(ssh::current_username()),
        _ => None,
    });
    developper_tilde(&texte)
}

/// Remplace `${VARIABLE}` ; celles qui n'existent pas restent telles quelles.
fn developper_variables(brut: &str) -> String {
    let mut texte = String::with_capacity(brut.len());
    let mut reste = brut;
    while let Some((avant, apres)) = reste.split_once("${") {
        let Some((nom, suite)) = apres.split_once('}') else {
            break;
        };
        texte.push_str(avant);
        match std::env::var(nom) {
            Ok(v) => texte.push_str(&v),
            Err(_) => texte.extend(["${", nom, "}"]),
        }
        reste = suite;
    }
    texte.push_str(reste);
    texte
}

/// Comme [`resoudre_hote_dans`], en lisant `~/.ssh/config` (Include résolus).
/// Pour plusieurs hôtes, lire [`configuration_resolue`] une fois.
#[must_use]
pub fn resoudre_hote(alias: &str) -> Option<SshHost> {
    resoudre_hote_dans(&configuration_resolue().ok()?, alias)
}

#[cfg(test)]
#[path = "tests_lib/tests.rs"]
mod tests;

/// Un maillon d'une chaîne `ProxyJump`, tel qu'écrit dans `~/.ssh/config`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HopSpec {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
}

/// Le préfixe d'un maillon écrit en URI (`ssh://user@host:port`), en minuscules
/// seulement, comme chez OpenSSH.
const PREFIXE_URI: &str = "ssh://";

/// Remplace les `%XX` d'un compte écrit dans un URI.
fn decoder_uri(texte: &str) -> String {
    let mut octets = Vec::with_capacity(texte.len());
    let mut reste = texte.as_bytes();
    while let [premier, suite @ ..] = reste {
        let code = suite
            .get(..2)
            .filter(|_| *premier == b'%')
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        octets.push(code.unwrap_or(*premier));
        reste = &suite[if code.is_some() { 2 } else { 0 }..];
    }
    String::from_utf8_lossy(&octets).into_owned()
}

/// Découpe une valeur `ProxyJump` (`a,b`, `user@host:port`, `ssh://…`, un alias…) en
/// maillons, dans l'ordre. Ne résout rien : la résolution (alias -> hôte)
/// se fait ensuite avec la config.
#[must_use]
pub fn split_proxy_jump(spec: &str) -> Vec<HopSpec> {
    spec.split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("none"))
        .map(|token| {
            let uri = token.strip_prefix(PREFIXE_URI);
            let token = uri.map_or(token, |u| u.trim_end_matches('/'));
            // Chaque morceau est rogné : `user @hote :port` n'est pas une
            // syntaxe valide, mais un fichier édité à la main peut la
            // contenir, et une espace collée au nom d'hôte rendrait un rebond
            // introuvable sans que le message ne le laisse voir.
            // Le dernier `@` sépare, comme chez OpenSSH : un compte peut en
            // porter un (`ada@domaine@bastion`).
            let (user, rest) = match token.rsplit_once('@') {
                Some((u, r)) => (Some(u.trim()).filter(|u| !u.is_empty()), r.trim()),
                None => (None, token),
            };
            // Dans un URI, ce qui suit un `;` n'est pas du compte, qui peut porter
            // un `@` écrit `%40`.
            let user = user.map(|u| match uri {
                Some(_) => decoder_uri(u.split(';').next().unwrap_or(u)),
                None => u.to_owned(),
            });
            // `host:port`. Une IPv6 littérale s'écrit entre crochets
            // (`[2001:db8::1]:2222`) : c'est la seule syntaxe qu'OpenSSH
            // accepte en ProxyJump, et la seule découpable sans ambiguïté (une
            // IPv6 nue partage le `:` avec le port). Les crochets sont retirés
            // comme le fait `cleanhostname` d'OpenSSH (russh ne lit pas
            // `"[2001:db8::1]"`), et on ne lit un `:port` que derrière `]`.
            // Hors crochets, on ne coupe que si la partie après le dernier `:`
            // est un port : zéro n'en est pas un, le morceau reste entier et la
            // résolution le dira introuvable plutôt que de viser le port 0.
            let (host, port) = if let Some(reste) = rest.strip_prefix('[') {
                match reste.split_once(']') {
                    Some((hote, apres)) => {
                        let port = apres
                            .strip_prefix(':')
                            .and_then(|p| p.trim().parse::<u16>().ok())
                            .filter(|p| *p != 0);
                        (hote.trim().to_string(), port)
                    }
                    // Crochet ouvrant sans fermant : morceau malformé. On retire
                    // quand même le `[` de tête (russh ne sait pas le lire, et
                    // l'invariant « pas de crochet dans l'hôte » doit tenir, y
                    // compris pour la cible fuzz) ; la résolution refusera cet
                    // hôte de toute façon.
                    None => (reste.trim().to_string(), None),
                }
            } else {
                match rest.rsplit_once(':') {
                    Some((h, p))
                        if !h.trim().is_empty()
                            && p.trim().parse::<u16>().is_ok_and(|p| p != 0) =>
                    {
                        (h.trim().to_string(), p.trim().parse::<u16>().ok())
                    }
                    _ => (rest.to_string(), None),
                }
            };
            // Filet de sécurité : aucun crochet ne doit subsister dans l'hôte,
            // y compris pour des entrées à crochets imbriqués (`[[h]:22`),
            // comme `cleanhostname` d'OpenSSH. On re-rogne APRÈS le retrait :
            // un crochet en bord collé à une espace (`] a`) la mettrait à
            // découvert (invariants « pas de crochet » et « hôte rogné »,
            // tenus par la cible de fuzz).
            let host = host.replace(['[', ']'], "").trim().to_string();
            HopSpec { user, host, port }
        })
        .filter(|h| !h.host.is_empty())
        .collect()
}

/// Séparateur de ligne à réémettre pour préserver la fin de ligne du fichier.
///
/// `content.lines()` retire `\r\n` : sans cela, une édition convertirait TOUT
/// un fichier CRLF (Bloc-notes) en LF et remplirait le `git diff` d'un dépôt
/// de dotfiles. Sur un fichier déjà mixte on suit la fin de la PREMIÈRE ligne
/// plutôt qu'un `contains("\r\n")` qui basculerait tout en CRLF. Un fichier
/// sans `\n` (une seule ligne, ou vide) reste en LF.
fn fin_de_ligne(content: &str) -> &'static str {
    match content.find('\n') {
        Some(i) if i > 0 && content.as_bytes()[i - 1] == b'\r' => "\r\n",
        _ => "\n",
    }
}

/// Dit si `alias` est déjà déclaré dans la configuration SSH, `Include` résolus.
///
/// Vérifier le seul fichier principal manquerait les alias d'un fichier
/// inclus : OpenSSH retenant la PREMIÈRE occurrence, un second bloc écrit dans
/// `~/.ssh/config` resterait sans effet. Contrôle commun à `append_host` et
/// `update_host`. `principal` sert de repli quand la configuration complète
/// est illisible.
fn alias_deja_declare(alias: &str, principal: &str) -> bool {
    let pris = |hotes: &[SshHost]| hotes.iter().any(|h| h.alias.eq_ignore_ascii_case(alias));
    parse_ssh_config().map_or_else(|_| pris(&parse_config_str(principal)), |hotes| pris(&hotes))
}

/// Crée au besoin le dossier de `path` (`~/.ssh`), réservé à son propriétaire.
fn preparer_dossier_ssh(path: &std::path::Path) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| anyhow::anyhow!("Création de {} : {e}", parent.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    Ok(())
}

/// Pose les droits `0600` sur `path`. Sans effet hors d'Unix.
fn reserver_au_proprietaire(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Ajoute un hôte à `~/.ssh/config`, et rend ce qu'il faut en dire (une valeur
/// saisie qu'un bloc lu avant remplace).
///
/// Le fichier standard plutôt qu'un format propre à Avash : l'hôte enregistré
/// sert aussi à `ssh`, `scp`, `rsync` et tout l'écosystème. Aucun mot de passe
/// n'y est écrit (le fichier est en clair) : la voie sans saisie est une clé.
pub fn append_host(host: &SshHost) -> anyhow::Result<Vec<avis::Avis>> {
    use Verrou as _;

    let _une_seule = annulation::OPERATION.verrou();
    let alias = host.alias.trim();
    validate_host(host)?;

    let path = ssh_config_path();
    preparer_dossier_ssh(&path)?;

    // Seul `NotFound` (fichier absent) vaut `""` : un fichier existant mais
    // illisible (non UTF-8, commentaire Latin-1 d'un vieil éditeur) cru vide
    // fausserait le contrôle d'unicité et collerait le bloc au dernier octet,
    // soudant `Host x` à la directive précédente.
    let existing = match std::fs::read_to_string(&path) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(anyhow::anyhow!("Lecture de {} : {e}", path.display())),
    };
    // Unicité vérifiée sur la configuration COMPLÈTE, Include résolus (voir
    // `alias_deja_declare`), avec repli sur le fichier principal.
    if alias_deja_declare(alias, &existing) {
        return Err(anyhow::anyhow!(
            "Un hôte « {alias} » est déjà déclaré dans votre configuration SSH."
        ));
    }

    let (marque, existing) = separer_marque_d_ordre(&existing);
    let (nu, reglages) = reglages_dossier::extraire(existing);
    let motifs = reglages_dossier::debut_des_motifs_de_fin(&nu);
    let place = |ou: Option<usize>| {
        if ou.is_none() && reglages.is_empty() {
            let bloc = bloc_a_ajouter(existing, fin_de_ligne(existing), host);
            return marque.to_owned() + existing + &bloc;
        }
        // OpenSSH garde la première valeur lue : après `Host *`, le nouvel hôte
        // perdrait les siennes. Il se place donc avant les motifs qui terminent
        // le fichier, et les réglages de dossier restent entre les deux.
        let (avant, apres) = nu.split_at(ou.unwrap_or(nu.len()));
        let fin = fin_de_ligne(&nu);
        let mut complet = avant.to_owned() + &bloc_a_ajouter(avant, fin, host);
        if !apres.is_empty() && !apres.starts_with(['\n', '\r']) {
            complet.push_str(fin);
        }
        complet.push_str(apres);
        marque.to_owned() + &reglages_dossier::poser(&complet, &reglages, path.parent())
    };
    let base = path.parent().unwrap_or(Path::new("."));
    let avis_de = |texte: &str| avis::sans_effet(&resolve_includes(texte, base), host);
    let mut complet = place(motifs);
    let mut avis = avis_de(&complet);
    // Un motif placé en tête l'emporterait encore : l'hôte passe devant lui, si
    // cela suffit. Rien d'autre ne bouge.
    if !avis.is_empty() {
        if let Some(debut) = reglages_dossier::debut_des_premiers_motifs(&nu) {
            let devant = place(Some(debut));
            let reste = avis_de(&devant);
            if reste.len() < avis.len() {
                (complet, avis) = (devant, reste);
            }
        }
    }
    // Jamais d'écriture en fin de fichier : coupée en route, elle laisserait une
    // directive tronquée, et `ssh` refuserait tout le fichier.
    ecrire_atomiquement(&path, complet.as_bytes())?;
    reserver_au_proprietaire(&path);
    Ok(avis)
}

/// La marque d'ordre qui ouvre `content`, s'il y en a une, et la suite : les
/// réécritures la remettent en tête, elles ne la déplacent ni ne la retirent.
pub(crate) fn separer_marque_d_ordre(content: &str) -> (&str, &str) {
    let marque = if content.starts_with(MARQUE_D_ORDRE) {
        MARQUE_D_ORDRE.len_utf8()
    } else {
        0
    };
    content.split_at(marque)
}

/// Le bloc de `host`, précédé de ce qui le sépare de `existing`.
///
/// `fin` est la fin de ligne du fichier : `render_host_block` produit du LF, on
/// convertit le bloc, sans quoi un `~/.ssh/config` en CRLF deviendrait mixte.
fn bloc_a_ajouter(existing: &str, fin: &str, host: &SshHost) -> String {
    let mut block = String::new();
    // Une ligne vide avant le bloc, sauf si le fichier est vide ou en finit
    // déjà par une : sinon le `Host` se colle à la directive précédente et
    // en devient une sous-directive. La détection tient compte du CRLF (une
    // ligne vide de fin y vaut `\r\n\r\n`).
    let finit_par_ligne_vide = existing.ends_with("\n\n") || existing.ends_with("\r\n\r\n");
    if !existing.is_empty() && !finit_par_ligne_vide {
        if !existing.ends_with('\n') {
            block.push('\n');
        }
        block.push('\n');
    }
    block.push_str(&render_host_block(host));
    if fin == "\r\n" {
        block = block.replace('\n', "\r\n");
    }
    block
}

/// Si `alias` figure dans un bloc `Host` à plusieurs noms (`Host a b`), rend la
/// liste d'alias telle qu'écrite (« a b ») ; sinon `None`.
///
/// La détection suit `parse_config_str` : mot-clé insensible à la casse,
/// séparateur blanc ou `=` (`HoSt\ta b` et `Host=a b` comptent). La comparaison de
/// l'alias est exacte, comme celle qui décide `in_target`/`matche` dans les
/// éditeurs de blocs.
fn bloc_multi_alias_citant(content: &str, alias: &str) -> Option<String> {
    for line in content.lines() {
        let (key, value) = decouper_directive(line.trim_start());
        if !key.eq_ignore_ascii_case("host") {
            continue;
        }
        let noms = motifs_de(value);
        if noms.len() > 1 && noms.iter().any(|n| n == alias) {
            return Some(noms.join(" "));
        }
    }
    None
}

/// Message d'échec quand un alias visé n'a pas pu être édité en place.
///
/// `set_host_folder_at`, `remove_host` et `update_host` refusent d'éditer un
/// bloc à plusieurs alias (on ne saurait où poser le marqueur ni quel bloc
/// réécrire sans changer le sens pour les autres noms). L'hôte est pourtant
/// listé (`parse_config_str` éclate `Host a b`) : le message dit pourquoi, et
/// ne garde « introuvable » que si aucun bloc ne cite l'alias.
fn erreur_alias_non_editable(content: &str, alias: &str, path: &std::path::Path) -> anyhow::Error {
    if let Some(bloc) = bloc_multi_alias_citant(content, alias) {
        anyhow::anyhow!("Le bloc « Host {bloc} » a plusieurs alias : rangez-le à la main.")
    } else {
        anyhow::anyhow!("Hôte « {alias} » introuvable dans {}.", path.display())
    }
}

/// Refuse de retirer ou de renommer un hôte qu'un bloc à plusieurs noms cite
/// aussi : il resterait dans la liste, sans son adresse, et l'ouvrir viserait le
/// nom lui-même.
fn refuser_un_nom_partage(content: &str, alias: &str) -> anyhow::Result<()> {
    if blocs_de(content, alias).next().is_none() {
        return Ok(()); // l'édition dira pourquoi elle ne peut rien
    }
    bloc_multi_alias_citant(content, alias).map_or(Ok(()), |bloc| {
        Err(anyhow::anyhow!(
            "« {alias} » est aussi nommé par la ligne « Host {bloc} » de ~/.ssh/config : \
             retirez-le d'abord de cette ligne."
        ))
    })
}

/// Vrai si un morceau de ligne (fin de ligne comprise) est une ligne vide.
fn ligne_vide(morceau: &str) -> bool {
    morceau.trim().is_empty()
}

/// Une ligne du fichier sans sa fin de ligne (`\n` ou `\r\n`).
fn sans_fin_de_ligne(morceau: &str) -> &str {
    let l = morceau.strip_suffix('\n').unwrap_or(morceau);
    l.strip_suffix('\r').unwrap_or(l)
}

/// Rend le tampon de `remove_host` derrière le bloc retiré : ses lignes vides
/// de tête partent si ce qui précède finit déjà par une ligne vide (ou si le
/// bloc ouvrait le fichier), car elles sont le séparateur devenu orphelin.
fn vider_tampon<'a>(out: &mut Vec<&'a str>, tampon: &mut Vec<&'a str>) {
    let mut lignes = tampon.drain(..).peekable();
    if out.last().is_none_or(|l| ligne_vide(l)) {
        while lignes.next_if(|l| ligne_vide(l)).is_some() {}
    }
    out.extend(lignes);
}

/// Supprime un hôte de `~/.ssh/config`, en préservant tout le reste.
///
/// On retire le bloc `Host <alias>` et ses directives indentées, jusqu'au
/// prochain `Host`/`Match` ou la fin du fichier. Les commentaires et les
/// autres hôtes de l'utilisateur restent intacts.
pub fn remove_host(alias: &str) -> anyhow::Result<Vec<avis::Avis>> {
    remove_hosts(&[alias])
}

/// Supprime plusieurs hôtes de `~/.ssh/config` en UNE réécriture atomique :
/// tous partent, ou aucun (alias introuvable, déclaré par un `Include`, ou dans
/// un bloc à plusieurs noms). Rend les noms qu'un fichier inclus déclare encore.
///
/// # Errors
/// Si le fichier est illisible ou inscriptible, ou un alias non supprimable.
pub fn remove_hosts<A: AsRef<str>>(alias: &[A]) -> anyhow::Result<Vec<avis::Avis>> {
    if alias.is_empty() {
        return Ok(Vec::new());
    }
    let path = ssh_config_path();
    let lu = std::fs::read_to_string(&path)
        .map_err(|e| anyhow::anyhow!("Lecture de {} : {e}", path.display()))?;
    let (sortie, ()) = reglages_dossier::autour(&lu, &path, |nu, _| {
        let mut content = nu.to_owned();
        // Un hôte déclaré en deux blocs figure deux fois dans une liste : le
        // premier passage retire les deux.
        let mut faits = std::collections::HashSet::new();
        for a in alias {
            let a = a.as_ref().trim();
            if a.is_empty() {
                return Err(anyhow::anyhow!("Nom d'hôte vide."));
            }
            if !faits.insert(a) {
                continue;
            }
            if let Some(ligne) = include_du_bloc(&content, a) {
                return Err(include_emporte(&format!("Host {a}"), ligne));
            }
            refuser_un_nom_partage(&content, a)?;
            content = sans_hote(&content, a)
                .ok_or_else(|| erreur_alias_non_editable(&content, a, &path))?;
        }
        Ok((content, ()))
    })?;
    ecrire_atomiquement(&path, sortie.as_bytes())?;
    reserver_au_proprietaire(&path);
    let conf = resolve_includes(&sortie, path.parent().unwrap_or(Path::new(".")));
    Ok(alias
        .iter()
        .filter_map(|a| reste_declare(&conf, a.as_ref().trim()))
        .collect())
}

/// L'avis d'un nom que la configuration (`Include` résolus) déclare encore.
fn reste_declare(conf: &str, alias: &str) -> Option<avis::Avis> {
    parse_config_str(conf)
        .iter()
        .any(|h| h.alias == alias)
        .then(|| avis::Avis::ResteDeclare {
            nom: alias.to_owned(),
        })
}

/// La ligne `Include` écrite dans un bloc de `alias`, si elle existe.
fn include_du_bloc<'a>(content: &'a str, alias: &str) -> Option<&'a str> {
    let mut dedans = false;
    for l in content.lines() {
        let (cle, valeur) = decouper_directive(l.trim_start());
        if cle.eq_ignore_ascii_case("host") {
            dedans = ne_nomme_que(valeur, alias);
        } else if cle.eq_ignore_ascii_case("match") {
            dedans = false;
        } else if dedans && cle.eq_ignore_ascii_case("include") {
            return Some(l.trim());
        }
    }
    None
}

/// Le refus de supprimer un bloc qui porte un `Include`. Emporté avec lui, il
/// ferait disparaître tous les hôtes qu'il amène ; laissé sur place, il
/// passerait sous le bloc précédent, et `ssh` l'appliquerait à un autre hôte.
/// Seul l'utilisateur sait où il doit aller.
pub(crate) fn include_emporte(bloc: &str, ligne: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "« {ligne} » est écrit sous « {bloc} » dans ~/.ssh/config : le supprimer ferait \
         disparaître les hôtes de cet Include. Déplacez d'abord cette ligne en tête du fichier."
    )
}

/// `content` sans le bloc de `alias`, ou `None` si aucun bloc ne porte ce seul
/// nom.
fn sans_hote(content: &str, alias: &str) -> Option<String> {
    // Chaque ligne garde SA fin de ligne (`split_inclusive`) et le fichier se
    // réécrit morceau par morceau : les lignes conservées restent à l'octet
    // près, fichier mixte LF/CRLF ou sans saut de ligne final compris.
    let mut out: Vec<&str> = Vec::with_capacity(content.len() / 16);
    let mut skipping = false;
    let mut removed = false;
    // Les lignes vides et commentaires libres qui SUIVENT le bloc annoncent
    // souvent le bloc suivant (« # Staging » avant `Host staging`) : mis en
    // tampon, ils sont réémis au prochain `Host`/`Match` ou en fin de fichier,
    // mais jetés avec le bloc dès qu'une directive du bloc sauté suit. Les
    // marqueurs Avash `#Tags:`/`#Folder:` appartiennent au bloc et partent avec
    // lui.
    //
    // Si ce qui précède le bloc finit déjà par une ligne vide (ou si le bloc
    // ouvrait le fichier), les lignes vides de tête du tampon sont le
    // séparateur devenu orphelin : elles seules partent. Les autres suites de
    // lignes vides du fichier ne sont pas touchées.
    let mut tampon: Vec<&str> = Vec::new();
    for morceau in content.split_inclusive('\n') {
        let line = sans_fin_de_ligne(morceau);
        let trimmed = line.trim_start();
        let (key, value) = decouper_directive(trimmed);
        let key_lower = key.to_lowercase();

        if key_lower == "host" {
            // Un bloc Host commence : on saute celui qui matche exactement.
            // Les alias multiples (`Host a b`) : on ne retire que si l'alias
            // visé est le seul du bloc, sinon on toucherait aux autres.
            let matche = ne_nomme_que(value, alias);
            // Ce que le tampon gardait annonçait ce nouveau bloc (ou la fin du
            // bloc précédent non supprimé) : on le rend avant de décider.
            vider_tampon(&mut out, &mut tampon);
            skipping = matche;
            if matche {
                removed = true;
                continue;
            }
        } else if key_lower == "match" {
            vider_tampon(&mut out, &mut tampon);
            skipping = false;
        }
        if skipping {
            if trimmed.is_empty()
                || (trimmed.starts_with('#') && !is_tags_comment(line) && !is_folder_comment(line))
            {
                // Vide ou commentaire libre : peut annoncer le bloc suivant.
                tampon.push(morceau);
            } else {
                // Directive du bloc sauté (marqueur Avash compris) : ce qui était
                // en tampon lui était intérieur, on le jette avec.
                tampon.clear();
            }
            continue;
        }
        out.push(morceau);
    }
    if skipping && tampon.iter().all(|l| ligne_vide(l)) {
        // Le bloc retiré était le dernier, et rien d'autre que des lignes vides
        // ne le suit. Le séparateur qui le PRÉCÉDAIT ne sépare plus rien : il
        // part, et ce qui suivait le bloc (la fin du fichier) reste.
        while out.last().is_some_and(|l| ligne_vide(l)) {
            out.pop();
        }
        out.append(&mut tampon);
    } else {
        // Bloc cible en fin de fichier suivi de commentaires, ou tampon vide :
        // ce qu'il garde n'appartient pas au bloc supprimé.
        vider_tampon(&mut out, &mut tampon);
    }

    removed.then(|| out.concat())
}

/// Le bloc que `remplacer_bloc` réécrit, pendant qu'il en lit les lignes.
struct BlocCible<'a> {
    /// Ce que porte la fiche.
    host: SshHost,
    /// Directives qu'Avash ne régénère pas : reconduites après le bloc réécrit,
    /// au lieu d'être perdues.
    preserves: Vec<&'a str>,
    /// Pour chaque `Include` du bloc, combien de `preserves` vont jusqu'à lui.
    /// OpenSSH retient la première valeur lue : une directive écrite après un
    /// `Include` doit y rester, sans quoi elle l'emporterait sur le fichier inclus.
    includes: Vec<usize>,
    /// Les directives régénérées déjà lues, et combien d'`Include` précèdent leur
    /// première valeur, celle qui compte. Aucun si la fiche la change : derrière
    /// un `Include`, la nouvelle pourrait rester sans effet.
    rangs: Vec<(String, usize)>,
    /// Lignes vides et commentaires libres en attente. À la FIN du bloc ils
    /// séparent/annoncent le bloc suivant (« # Staging » avant `Host staging`)
    /// et doivent lui rester ; suivis d'une autre directive du bloc, ils lui sont
    /// intérieurs (commentaires reconduits, lignes vides régénérées). Sans ce
    /// tampon, le bloc réécrit se collerait au suivant.
    tampon: Vec<&'a str>,
    /// Les commentaires de fin de ligne des lignes que `render_host_block`
    /// régénère (`Host prod # note`, `HostName srv # note`), par mot-clé en
    /// minuscules : reposés sur la directive régénérée, ou seuls si le champ a
    /// été vidé.
    commentaires: Vec<(String, &'a str)>,
    /// Les lignes régénérées dont la valeur ne change pas, par mot-clé : elles
    /// restent à l'octet près. Une valeur citée ou échappée autrement que ne
    /// l'écrirait Avash se relit ainsi comme avant, sous Windows aussi.
    intactes: Vec<(String, &'a str)>,
    /// OpenSSH essaie toutes les clés d'un hôte : la fiche n'en montre que la
    /// première, les autres se reconduisent.
    cle_vue: bool,
    /// Le premier `Port` du bloc est un nom de service.
    port_opaque: bool,
    /// Un rebond sans effet est resté derrière sa commande.
    rebond_garde: bool,
    /// Le retrait de la première directive du bloc, repris par les autres.
    retrait: Option<&'a str>,
}

impl<'a> BlocCible<'a> {
    /// `morceau` : la ligne `Host`, sa fin de ligne comprise.
    fn nouveau(host: &SshHost, morceau: &'a str) -> Self {
        let ligne_host = sans_fin_de_ligne(morceau);
        let valeur = decouper_directive(ligne_host.trim_start()).1;
        let garde = arguments(valeur).is_some() && ne_nomme_que(valeur, host.alias.trim());
        Self {
            host: host.clone(),
            preserves: Vec::new(),
            includes: Vec::new(),
            rangs: Vec::new(),
            tampon: Vec::new(),
            commentaires: commentaire_final(ligne_host)
                .filter(|_| !garde)
                .map(|c| ("host".to_owned(), c))
                .into_iter()
                .collect(),
            intactes: garde
                .then(|| ("host".to_owned(), morceau))
                .into_iter()
                .collect(),
            cle_vue: false,
            port_opaque: false,
            rebond_garde: false,
            retrait: None,
        }
    }

    /// Une ligne du bloc, sa fin de ligne comprise.
    fn lire(&mut self, morceau: &'a str) {
        let line = sans_fin_de_ligne(morceau);
        let trimmed = line.trim_start();
        if trimmed.is_empty()
            || (trimmed.starts_with('#') && !is_tags_comment(line) && !is_folder_comment(line))
        {
            // Vide ou commentaire libre : en attente, on ne tranche entre
            // « intérieur » et « annonce du bloc suivant » qu'à la ligne d'après.
            self.tampon.push(morceau);
            return;
        }
        // Directive (ou marqueur Avash) : le bloc continue, donc le tampon lui
        // est intérieur (commentaires reconduits, vides jetés).
        self.preserves
            .extend(self.tampon.drain(..).filter(|l| !ligne_vide(l)));
        self.retrait
            .get_or_insert(&line[..line.len() - trimmed.len()]);
        let valeur = decouper_directive(trimmed).1;
        let cle = cle_de_ligne(line);
        let cle_de_plus = cle == "identityfile"
            && !valeur.is_empty()
            && std::mem::replace(&mut self.cle_vue, true);
        let rebond = cle == "proxyjump"
            && !self.rangs.iter().any(|(k, _)| *k == cle)
            && self.rebond_sans_effet(valeur);
        if rebond {
            self.host.proxy_jump = None;
            self.rebond_garde = true;
        }
        // La clé que la fiche vient de choisir, déjà écrite plus bas : une fois
        // suffit. Si la fiche n'a rien choisi, la répétition reste.
        let doublon = cle_de_plus
            && !self.intactes.iter().any(|(k, _)| *k == cle)
            && self.host.identity_file.as_deref() == Some(&*dequote(valeur));
        // Un port qu'Avash ne comprend pas, et que la fiche montre vide : lui et
        // ceux qui le suivent restent.
        if cle == "port" && port_illisible(&dequote(valeur)) {
            self.port_opaque = !self.rangs.iter().any(|(k, _)| *k == cle);
        }
        let port_garde = cle == "port" && self.port_opaque && self.host.port.is_none();
        // Une seconde valeur est sans effet, mais l'utilisateur l'a écrite. Elle
        // ne part qu'avec la première : seule, elle prendrait sa place.
        let seconde = cle != "identityfile"
            && self.rangs.iter().any(|(k, _)| *k == cle)
            && self.garde_une_valeur(&cle)
            || cle == "proxyjump" && self.rebond_garde;
        if (cle_de_plus && !doublon)
            || rebond
            || port_garde
            || seconde
            || !directive_regeneree(line)
        {
            self.preserves.push(morceau);
            if cle == "include" {
                self.includes.push(self.preserves.len());
            }
            return;
        }
        let premiere = !self.rangs.iter().any(|(k, _)| *k == cle);
        let garde = premiere && self.inchangee(&cle, line);
        if garde && lue_par_ssh(&cle, valeur) {
            self.intactes.push((cle.clone(), morceau));
        } else if let Some(c) =
            commentaire_final(line).filter(|_| !line.trim_start().starts_with('#'))
        {
            // La clé choisie garde sa note, qui passe avant celle de l'ancienne.
            let ou = if doublon { 0 } else { self.commentaires.len() };
            self.commentaires.insert(ou, (cle.clone(), c));
        }
        if premiere {
            // Les conventions d'Avash passent devant un `Include`, comme toujours.
            let place = garde && !cle.starts_with('#');
            self.rangs
                .push((cle, if place { self.includes.len() } else { 0 }));
        }
    }

    /// La fiche donne-t-elle encore une valeur à la directive `cle` ?
    fn garde_une_valeur(&self, cle: &str) -> bool {
        let h = &self.host;
        let dite = |v: &Option<String>| v.as_deref().is_some_and(|v| !v.trim().is_empty());
        match cle {
            "hostname" => dite(&h.hostname),
            "user" => dite(&h.user),
            "port" => h.port.is_some(),
            "proxyjump" => dite(&h.proxy_jump),
            MARQUE_TAGS => h.tags.iter().any(|t| !t.trim().is_empty()),
            MARQUE_DOSSIER => !h.folder.trim().is_empty(),
            _ => false,
        }
    }

    /// La fiche garde-t-elle à la directive `cle` la valeur écrite ?
    fn inchangee(&self, cle: &str, ligne: &str) -> bool {
        let brute = decouper_directive(ligne.trim_start()).1;
        // La fiche rogne ses champs : une espace de bord citée n'en fait pas une
        // autre valeur.
        let ecrite = dequote(brute);
        let ecrite = ecrite.trim();
        let h = &self.host;
        let meme = |v: &Option<String>| v.as_deref().is_some_and(|v| v.trim() == ecrite);
        // Les conventions d'Avash sont des commentaires : elles se relisent
        // comme dans la liste.
        let mut lu = SshHost::default();
        if let Some(reste) = ligne.trim_start().strip_prefix('#') {
            noter_commentaire_avash(&mut lu, reste);
        }
        match cle {
            "hostname" => meme(&h.hostname),
            "user" => meme(&h.user),
            "port" => h.port.is_some_and(|p| ecrite.parse() == Ok(p)),
            "identityfile" => meme(&h.identity_file),
            "proxyjump" => h.proxy_jump.as_deref().is_some_and(|v| {
                let lu = |v: &str| normaliser_proxy_jump(v).unwrap_or_else(|_| v.trim().to_owned());
                lu(&valeur_de_rebond(brute)) == lu(v)
            }),
            MARQUE_TAGS => !lu.tags.is_empty() && h.tags.iter().map(|t| t.trim()).eq(&lu.tags),
            MARQUE_DOSSIER => {
                !lu.folder.is_empty() && h.folder.trim().trim_matches('/') == lu.folder
            }
            _ => false,
        }
    }

    /// Entre `ProxyCommand` et `ProxyJump`, OpenSSH retient le premier : un
    /// rebond écrit après une commande reste derrière elle, sauf si la fiche le
    /// change.
    fn rebond_sans_effet(&self, ecrit: &str) -> bool {
        let lu = |v: &str| normaliser_proxy_jump(v).unwrap_or_else(|_| v.trim().to_owned());
        self.host
            .proxy_jump
            .as_deref()
            .is_some_and(|v| lu(&valeur_de_rebond(ecrit)) == lu(v))
            && self.preserves.iter().any(|l| {
                decouper_directive(l.trim_start())
                    .0
                    .eq_ignore_ascii_case("proxycommand")
            })
    }

    /// Écrit le bloc régénéré (commentaires de fin de ligne reposés), ses
    /// directives préservées, puis le tampon de fin (séparateur et commentaire
    /// annonçant le bloc suivant). Un `Include` coupe le bloc : chaque directive
    /// reste du côté où elle était, une directive neuve passe devant.
    fn emettre(mut self, out: &mut String, fin: &str) {
        let retrait = self.retrait.filter(|r| !r.is_empty()).unwrap_or("    ");
        let rendu = render_host_block(&self.host);
        let rang = |l: &str| {
            let cle = cle_de_ligne(l);
            self.rangs
                .iter()
                .find(|(k, _)| *k == cle)
                .map_or(0, |(_, r)| *r)
        };
        let mut lignes: Vec<(usize, &str)> = rendu.lines().map(|l| (rang(l), l)).collect();
        lignes.sort_by_key(|(r, _)| *r);
        let mut ecrites = 0;
        let mut passes = 0;
        for (r, l) in lignes {
            while passes < r {
                let borne = self.includes[passes];
                out.extend(self.preserves[ecrites..borne].iter().copied());
                ecrites = borne;
                passes += 1;
            }
            let cle = cle_de_ligne(l);
            if let Some((_, brute)) = self.intactes.iter().find(|(k, _)| *k == cle) {
                out.push_str(brute);
                if !brute.ends_with('\n') {
                    out.push_str(fin);
                }
                continue;
            }
            if let Some(directive) = l.strip_prefix("    ") {
                out.push_str(retrait);
                out.push_str(directive);
            } else {
                out.push_str(l);
            }
            if let Some(i) = self.commentaires.iter().position(|(k, _)| *k == cle) {
                out.push(' ');
                out.push_str(self.commentaires.remove(i).1);
            }
            out.push_str(fin);
        }
        for (_, c) in self.commentaires {
            out.push_str(retrait);
            out.push_str(c);
            out.push_str(fin);
        }
        for l in self.preserves.drain(ecrites..).chain(self.tampon) {
            out.push_str(l);
        }
    }
}

/// Les conventions d'Avash, nommées comme des mots-clés par [`cle_de_ligne`].
const MARQUE_TAGS: &str = "#tags";
const MARQUE_DOSSIER: &str = "#folder";

/// Le mot-clé d'une ligne, en minuscules.
fn cle_de_ligne(ligne: &str) -> String {
    if is_tags_comment(ligne) {
        MARQUE_TAGS.to_owned()
    } else if is_folder_comment(ligne) {
        MARQUE_DOSSIER.to_owned()
    } else {
        decouper_directive(ligne.trim_start()).0.to_lowercase()
    }
}

/// `ssh` lit-il cette valeur ? Sinon la ligne ne se garde pas telle quelle : une
/// seule qu'il refuse, et il rejette tout le fichier.
pub(crate) fn lue_par_ssh(cle: &str, brute: &str) -> bool {
    match cle {
        MARQUE_TAGS | MARQUE_DOSSIER => true,
        "proxyjump" => {
            let v = valeur_de_rebond(brute);
            normaliser_proxy_jump(&v).is_ok_and(|n| n == *v)
        }
        _ => matches!(arguments(brute).as_deref(), Some([_])),
    }
}

/// Modifie un hôte de `~/.ssh/config` : remplace son bloc, en préservant sa
/// position et tout le reste du fichier. Voir [`modifier_hote`].
pub fn update_host(old_alias: &str, host: &SshHost) -> anyhow::Result<Vec<avis::Avis>> {
    modifier_hote(old_alias, host).map(|(avis, _)| avis)
}

/// Modifie un hôte de `~/.ssh/config`, et rend ce qu'il faut en dire et de quoi
/// défaire l'opération.
///
/// Si l'alias change, l'ancien bloc est retiré et le nouveau écrit à la même
/// place. On refuse de renommer vers un alias déjà pris (hors l'hôte modifié
/// lui-même). Les blocs à alias multiples ne sont pas modifiables ici, pour la
/// même raison que la suppression.
///
/// Un nouveau nom suit partout où l'ancien est cité, dans la même opération : les
/// `ProxyJump` du fichier et des dossiers, les négations `Host * !nom`, les
/// tunnels. Ce qui vit dans un fichier inclus est dit, pas réécrit.
pub fn modifier_hote(
    old_alias: &str,
    host: &SshHost,
) -> anyhow::Result<(Vec<avis::Avis>, annulation::Copie)> {
    let (ancien, nouveau) = (old_alias.trim(), host.alias.trim());
    let tunnels = tunnel::defs_path();
    let mut fichiers = vec![ssh_config_path()];
    // Des tunnels illisibles ne retiennent pas l'hôte : l'avis le dit.
    let lisible = |c: &Path| match std::fs::read(c) {
        Ok(_) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    if ancien != nouveau && lisible(&tunnels) {
        fichiers.push(tunnels.clone());
    }
    annulation::avec_copie(&fichiers, || {
        let mut avis = reecrire_hote(ancien, host)?;
        if ancien != nouveau {
            if let Err(e) = tunnel::renommer_hote_in(&tunnels, ancien, nouveau) {
                avis.push(avis::Avis::TunnelsNonSuivis {
                    detail: format!("{e:#}"),
                });
            }
        }
        Ok(avis)
    })
}

/// [`modifier_hote`] pour `~/.ssh/config` seul, sous le verrou de l'appelant.
fn reecrire_hote(ancien: &str, host: &SshHost) -> anyhow::Result<Vec<avis::Avis>> {
    validate_host(host)?;
    let nouveau = host.alias.trim();
    let renomme = nouveau != ancien;

    let path = ssh_config_path();
    let content = std::fs::read_to_string(&path)
        .map_err(|e| anyhow::anyhow!("Lecture de {} : {e}", path.display()))?;
    let base = path.parent().unwrap_or(Path::new("."));
    let conf = resolve_includes(&content, base);

    // Renommage vers un alias existant (autre que celui qu'on modifie) : refus,
    // sur la configuration COMPLÈTE et non sur le seul fichier principal (voir
    // `alias_deja_declare`). Changer la seule casse d'un nom reste permis, sauf
    // si un autre hôte porte déjà l'autre écriture.
    let pris = |h: &SshHost| h.alias != ancien && h.alias.eq_ignore_ascii_case(nouveau);
    if renomme && parse_config_str(&conf).iter().any(pris) {
        return Err(anyhow::anyhow!("Un hôte « {nouveau} » existe déjà."));
    }

    let suivi = if renomme {
        citations::suivre(&content, ancien, nouveau)?
    } else {
        content.clone()
    };
    let reecrire = |voulu: &SshHost| -> anyhow::Result<String> {
        let (sortie, ()) = reglages_dossier::autour(&suivi, &path, |nu, _| {
            if renomme {
                refuser_un_nom_partage(nu, ancien)?;
            }
            remplacer_bloc(nu, ancien, voulu)
                .map(|s| (s, ()))
                .ok_or_else(|| erreur_alias_non_editable(nu, ancien, &path))
        })?;
        Ok(sortie)
    };
    let mut fiche = fiche_dans(&content, &conf, ancien).unwrap_or_default();
    // Un hôte qui se cite lui-même suit aussi : la fiche porte encore l'ancien nom.
    let mut host = host.clone();
    if renomme && host.proxy_jump == fiche.proxy_jump {
        host.proxy_jump = host
            .proxy_jump
            .map(|v| citations::suivre_rebond(&v, ancien, nouveau));
        fiche.proxy_jump.clone_from(&host.proxy_jump);
    }
    let host = &host;
    let mut sortie = reecrire(host)?;
    // L'adresse que la fiche montrait sans que le bloc la dise (fichier inclus,
    // second bloc, motif) ne s'écrit pas si elle vaut encore sans cela.
    let adresse = host.hostname.as_deref().map(str::trim);
    let empruntee = blocs_de(&content, ancien)
        .next()
        .is_some_and(|b| b.hostname.is_none());
    if empruntee && adresse.is_some() && fiche.hostname.as_deref() == adresse {
        let sans = reecrire(&SshHost {
            hostname: None,
            ..host.clone()
        })?;
        let lue = resoudre_hote_dans(&resolve_includes(&sans, base), nouveau);
        if lue.is_some_and(|h| h.hostname.as_deref() == adresse) {
            sortie = sans;
        }
    }
    ecrire_atomiquement(&path, sortie.as_bytes())?;
    reserver_au_proprietaire(&path);

    let apres = resolve_includes(&sortie, base);
    let mut avis = avis::sans_effet(&apres, host);
    if fiche.identity_file.is_some() && host.identity_file.is_none() {
        let suivante = blocs_de(&sortie, nouveau)
            .next()
            .and_then(|h| h.identity_file);
        avis.extend(suivante.map(|cle| avis::Avis::CleSuivante { cle }));
    }
    if renomme {
        if fiche.folder == host.folder.trim().trim_matches('/') {
            let change = avis::heritage_change((&conf, ancien), &apres, &fiche, host);
            avis.extend(change);
        }
        let lignes = citations::lignes_restantes(&apres, ancien);
        if !lignes.is_empty() {
            avis.push(avis::Avis::EncoreCite {
                nom: ancien.to_owned(),
                lignes,
            });
        }
        avis.extend(reste_declare(&apres, ancien));
    }
    Ok(avis)
}

/// `content` où le bloc de `old_alias` est devenu celui de `host`, à la même
/// place ; `None` si aucun bloc ne porte ce seul nom.
///
/// Seul le premier bloc est réécrit : c'est lui que la fiche montre. OpenSSH
/// fusionne les suivants, qui gardent donc leurs lignes ; ils ne suivent que le
/// nom et le dossier, s'ils changent.
fn remplacer_bloc(content: &str, old_alias: &str, host: &SshHost) -> Option<String> {
    let mut host = host.clone();
    let dossier = host.folder.trim().trim_matches('/').to_owned();
    let siens: Vec<String> = blocs_de(content, old_alias).map(|h| h.folder).collect();
    let range = siens.iter().find(|d| !d.is_empty());
    let meme_dossier = *range.unwrap_or(&String::new()) == dossier;
    if let (true, Some(premier)) = (meme_dossier, siens.first()) {
        // Dit par un autre bloc seulement, il y reste.
        host.folder.clone_from(premier);
    }
    let host = &host;
    // Comme `remove_host`, chaque ligne conservée garde SA fin de ligne
    // (`split_inclusive`) ; seul le bloc régénéré prend celle du fichier
    // (`fin_de_ligne`).
    let fin = fin_de_ligne(content);
    let mut out = String::with_capacity(content.len() + 64);
    let mut replaced = false;
    let mut suivants = false;
    let mut cible: Option<BlocCible> = None;
    for morceau in content.split_inclusive('\n') {
        let line = sans_fin_de_ligne(morceau);
        let (key, value) = decouper_directive(line.trim_start());
        let est_host = key.eq_ignore_ascii_case("host");
        // Un nouveau bloc met fin au bloc cible : on l'émet d'abord.
        if est_host || key.eq_ignore_ascii_case("match") {
            if let Some(bloc) = cible.take() {
                bloc.emettre(&mut out, fin);
            }
        }
        if let Some(bloc) = &mut cible {
            bloc.lire(morceau);
        } else if est_host && ne_nomme_que(value, old_alias) {
            if replaced {
                suivants = true;
                if host.alias.trim() == old_alias {
                    out.push_str(morceau);
                } else {
                    out.push_str(&ligne_host_renommee(morceau, host.alias.trim()));
                }
            } else {
                replaced = true;
                cible = Some(BlocCible::nouveau(host, morceau));
            }
        } else {
            out.push_str(morceau);
        }
    }
    // Bloc cible en fin de fichier : rien après lui ne l'a émis.
    if let Some(bloc) = cible {
        bloc.emettre(&mut out, fin);
    }

    if !replaced {
        return None;
    }
    // Pas de compaction globale des lignes vides : le bloc est réécrit à sa
    // place et le tampon rend tel quel le séparateur qui le suivait.
    //
    // Un fichier sans saut de ligne final n'en gagne pas quand son dernier bloc
    // est régénéré (ou qu'une ligne reconduite se retrouve en dernier après
    // lui).
    if !content.is_empty() && !content.ends_with('\n') {
        if let Some(sans) = out.strip_suffix('\n') {
            let longueur = sans.strip_suffix('\r').unwrap_or(sans).len();
            out.truncate(longueur);
        }
    }
    if suivants && !meme_dossier {
        out = ranger_dans(&out, &[(host.alias.trim(), &dossier)]).0;
    }
    Some(out)
}

/// La ligne `Host` d'un bloc renommé, son commentaire et sa fin de ligne
/// gardés.
fn ligne_host_renommee(morceau: &str, alias: &str) -> String {
    let ligne = sans_fin_de_ligne(morceau);
    let mut out = String::new();
    ecrire_directive(&mut out, "Host", alias);
    out.truncate(out.trim_end().len());
    if let Some(c) = commentaire_final(ligne) {
        out.push(' ');
        out.push_str(c);
    }
    out.push_str(&morceau[ligne.len()..]);
    out
}

/// Vrai si la ligne est un commentaire `#Tags:` d'Avash.
fn is_tags_comment(line: &str) -> bool {
    line.trim_start().strip_prefix('#').is_some_and(|r| {
        let r = r.trim_start();
        r.strip_prefix("Tags:")
            .or_else(|| r.strip_prefix("tags:"))
            .is_some()
    })
}

/// Une ligne du bloc `Host` que `render_host_block` régénère déjà, et qu'il ne
/// faut donc pas reconduire telle quelle lors d'un `update_host` : on
/// dupliquerait la directive. Tout le reste (directives qu'Avash ne gère pas :
/// `ForwardAgent`, `LocalForward`, `IdentitiesOnly`, `Ciphers`… et les
/// commentaires libres) est au contraire à préserver.
fn directive_regeneree(line: &str) -> bool {
    let t = line.trim_start();
    if t.is_empty() {
        return true; // les lignes vides internes au bloc sont régénérées
    }
    if is_folder_comment(line) || is_tags_comment(line) {
        return true;
    }
    let (mot, _) = decouper_directive(t);
    matches!(
        mot.to_ascii_lowercase().as_str(),
        "hostname" | "user" | "port" | "identityfile" | "proxyjump"
    )
}

/// Vrai si la ligne est un commentaire `#Folder:` d'Avash.
fn is_folder_comment(line: &str) -> bool {
    line.trim_start().strip_prefix('#').is_some_and(|r| {
        let r = r.trim_start();
        r.strip_prefix("Folder:")
            .or_else(|| r.strip_prefix("folder:"))
            .is_some()
    })
}

/// Émet un bloc accumulé ; pour un bloc à ranger, retire l'ancienne ligne
/// `#Folder:` et insère la nouvelle après la dernière directive (avant les
/// éventuelles lignes vides de fin de bloc). Toute autre ligne est rendue à
/// l'octet près, fin de ligne comprise ; la ligne insérée prend la fin de
/// ligne du fichier (`fin`).
fn flush_folder_block(out: &mut String, block: &mut Vec<&str>, folder: Option<&str>, fin: &str) {
    let mut lignes: Vec<std::borrow::Cow<'_, str>> =
        block.drain(..).map(std::borrow::Cow::Borrowed).collect();
    if let Some(folder) = folder {
        lignes.retain(|l| !is_folder_comment(l));
        if !folder.is_empty() {
            // Un commentaire à la marge annonce le bloc suivant : le marqueur se
            // pose avant lui.
            let last = lignes.iter().rposition(|l| reglages_dossier::utile(l));
            let pos = last.map_or(lignes.len(), |i| i + 1);
            // La ligne qui précède, dernière du fichier sans saut final,
            // reçoit le sien : sans lui, `#Folder:` s'y collerait.
            if let Some(avant) = pos.checked_sub(1).and_then(|i| lignes.get_mut(i)) {
                if !avant.ends_with('\n') {
                    avant.to_mut().push_str(fin);
                }
            }
            lignes.insert(pos, format!("    #Folder: {folder}{fin}").into());
        }
    }
    for l in lignes {
        out.push_str(&l);
    }
}

/// Range plusieurs hôtes en une passe sur `content` : chaque alias de
/// `changements` reçoit son dossier (vide : retiré). Rend le texte réécrit et
/// les alias introuvables, que [`set_host_folder_at`] et les opérations de
/// dossier traitent chacun à leur manière.
fn ranger_dans<'a>(content: &str, changements: &[(&'a str, &str)]) -> (String, Vec<&'a str>) {
    let fin = fin_de_ligne(content);
    let mut out = String::with_capacity(content.len() + 32 * changements.len());
    let mut block: Vec<&str> = Vec::new();
    let mut cible: Option<&str> = None;
    let mut trouves = std::collections::HashSet::new();
    for line in content.split_inclusive('\n') {
        let (key, value) = decouper_directive(line.trim_start());
        let key_lower = key.to_lowercase();
        if key_lower == "host" || key_lower == "match" {
            flush_folder_block(&mut out, &mut block, cible, fin);
            cible = None;
            if key_lower == "host" {
                if let [seul] = motifs_de(value).as_slice() {
                    if let Some((a, f)) = changements.iter().find(|(a, _)| *a == seul.as_str()) {
                        trouves.insert(*a);
                        cible = Some(*f);
                    }
                }
            }
        }
        block.push(line);
    }
    flush_folder_block(&mut out, &mut block, cible, fin);
    let manquants = changements
        .iter()
        .map(|(a, _)| *a)
        .filter(|a| !trouves.contains(a))
        .collect();
    (out, manquants)
}

/// Range un hôte dans un dossier (commentaire `#Folder:`), en **place** :
/// seule la ligne `#Folder:` du bloc est ajoutée/remplacée/retirée, toutes les
/// autres lignes sont préservées à l'octet près (contrairement à `update_host`).
///
/// # Errors
/// Si le fichier est illisible/inscriptible, ou l'alias introuvable.
pub fn set_host_folder(alias: &str, folder: &str) -> anyhow::Result<()> {
    set_host_folder_at(&ssh_config_path(), alias, folder)
}

/// Comme [`set_host_folder`], sur un chemin explicite (testable).
///
/// # Errors
/// Si le fichier est illisible/inscriptible, ou l'alias introuvable.
pub fn set_host_folder_at(path: &std::path::Path, alias: &str, folder: &str) -> anyhow::Result<()> {
    let alias = alias.trim();
    let folder = folder.trim().trim_matches('/');
    validate_config_value("Folder", folder)?;
    let content = std::fs::read_to_string(path)
        .map_err(|e| anyhow::anyhow!("Lecture de {} : {e}", path.display()))?;
    let (sortie, ()) = reglages_dossier::autour(&content, path, |nu, _| {
        let (sortie, manquants) = ranger_dans(nu, &[(alias, folder)]);
        if manquants.is_empty() {
            Ok((sortie, ()))
        } else {
            Err(erreur_alias_non_editable(nu, alias, path))
        }
    })?;
    ecrire_atomiquement(path, sortie.as_bytes())?;
    Ok(())
}

/// Range plusieurs hôtes en UNE réécriture atomique de `path` : tous les
/// changements passent, ou aucun. Rend les alias introuvables (blocs à alias
/// multiples compris), qui ne sont pas touchés. `regler` adapte dans la même
/// écriture les réglages des dossiers, d'après les hôtes une fois rangés. Rien n'est écrit si rien ne change.
///
/// # Errors
/// Si le fichier est illisible ou inscriptible, ou un dossier invalide.
pub(crate) fn ranger_hotes_at(
    path: &std::path::Path,
    changements: &[(String, String)],
    regler: impl FnOnce(&mut Vec<reglages_dossier::Reglages>, &[SshHost]),
) -> anyhow::Result<Vec<String>> {
    let normalises: Vec<(&str, &str)> = changements
        .iter()
        .map(|(a, f)| (a.trim(), f.trim().trim_matches('/')))
        .collect();
    for (_, f) in &normalises {
        validate_config_value("Folder", f)?;
    }
    let content = std::fs::read_to_string(path)
        .map_err(|e| anyhow::anyhow!("Lecture de {} : {e}", path.display()))?;
    let (sortie, manquants) = reglages_dossier::autour(&content, path, |nu, reglages| {
        let (sortie, manquants) = ranger_dans(nu, &normalises);
        regler(reglages, &parse_config_str(&sortie));
        Ok((sortie, manquants.into_iter().map(str::to_owned).collect()))
    })?;
    if sortie != content {
        ecrire_atomiquement(path, sortie.as_bytes())?;
    }
    Ok(manquants)
}

/// Écrit `<mot-clé> <valeur>`, ou `<mot-clé> = <valeur>` quand la valeur
/// commence par `=`.
///
/// Le parseur saute un `=` séparateur comme OpenSSH : `Host =b` se relit `b`.
/// Un alias `=b`, légitime chez OpenSSH (`Host a =b`), perdrait son `=` à la
/// réécriture. Le `=` explicite est sauté à sa place, et `ssh -G` lit bien
/// `Host = =b` comme le motif `=b`.
fn ecrire_directive(out: &mut String, cle: &str, valeur: &str) {
    use std::fmt::Write as _;
    let sep = if valeur.starts_with('=') { " = " } else { " " };
    let _ = writeln!(out, "{cle}{sep}{valeur}");
}

/// Rend un bloc `Host` au format OpenSSH.
#[must_use]
pub fn render_host_block(host: &SshHost) -> String {
    rendre_bloc(&citer(host.alias.trim()), host)
}

/// [`render_host_block`], la ligne `Host` portant `motifs`, déjà cités.
fn rendre_bloc(motifs: &str, host: &SshHost) -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    ecrire_directive(&mut out, "Host", motifs);
    if let Some(v) = host.hostname.as_deref().filter(|v| !v.trim().is_empty()) {
        ecrire_directive(&mut out, "    HostName", &citer(v.trim()));
    }
    if let Some(v) = host.user.as_deref().filter(|v| !v.trim().is_empty()) {
        // `o'brien` : sans guillemets, l'apostrophe ouvre une citation jamais
        // refermée et OpenSSH rejette TOUTE la configuration.
        ecrire_directive(&mut out, "    User", &citer(v.trim()));
    }
    // 22 compris : tu, il laisserait le port d'un motif (`Host *`) l'emporter.
    if let Some(p) = host.port {
        let _ = writeln!(out, "    Port {p}");
    }
    if let Some(v) = host
        .identity_file
        .as_deref()
        .filter(|v| !v.trim().is_empty())
    {
        // Un chemin avec une espace (typique sous Windows : `C:\Users\Alice
        // Exemple\…`) ou une apostrophe (`C:\Users\O'Brien\…`) doit être
        // guillemeté, sinon OpenSSH lit « extra arguments » ou « invalid
        // quotes » et rejette TOUTE la configuration.
        ecrire_directive(&mut out, "    IdentityFile", &citer(v.trim()));
    }
    if let Some(v) = &host.proxy_jump {
        let v = normaliser_proxy_jump(v).unwrap_or_else(|_| v.trim().to_owned());
        if !v.is_empty() {
            ecrire_directive(&mut out, "    ProxyJump", &v);
        }
    }
    let clean: Vec<&str> = host
        .tags
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .collect();
    if !clean.is_empty() {
        let _ = writeln!(out, "    #Tags: {}", clean.join(", "));
    }
    let folder = host.folder.trim().trim_matches('/');
    if !folder.is_empty() {
        let _ = writeln!(out, "    #Folder: {folder}");
    }
    out
}

/// Développe un chemin commençant par `~/` (ou valant `~`) en chemin absolu
/// dans le répertoire personnel, comme le fait OpenSSH pour `IdentityFile`.
///
/// `~/.ssh/id_ed25519` est la forme courante des configurations écrites à la
/// main : laissé littéral, le fichier de clé serait introuvable. On développe
/// à la RÉSOLUTION, jamais au parseur ni à l'écriture, pour que le fichier
/// conserve `~/` et reste lisible par `ssh`. Un chemin sans tilde de tête est
/// rendu inchangé. Le séparateur Windows `~\` est traité comme `~/`.
#[must_use]
pub fn developper_tilde(chemin: &str) -> PathBuf {
    if chemin == "~" {
        if let Some(home) = repertoire_personnel() {
            return home;
        }
    } else if let Some(rest) = chemin
        .strip_prefix("~/")
        .or_else(|| chemin.strip_prefix("~\\"))
    {
        if let Some(home) = repertoire_personnel() {
            return home.join(rest);
        }
    }
    PathBuf::from(chemin)
}

/// Répertoire personnel de l'utilisateur, avec un point d'entrée unique.
///
/// Deux raisons de ne pas appeler `repertoire_personnel()` directement partout.
///
/// **La cohérence avec russh.** Sous Windows, `repertoire_personnel()` interroge
/// `SHGetKnownFolderPath(FOLDERID_Profile)` alors que `std::env::home_dir()`,
/// dont russh se sert pour `known_hosts`, consulte d'abord `USERPROFILE`. Les
/// deux peuvent différer, ce qui viderait de sens la vérification de clé
/// d'hôte. Tout passe donc par ici, et les chemins `known_hosts` sont donnés
/// explicitement à russh.
///
/// **L'isolation des tests.** Windows ignore `HOME` : `AVASH_HOME` sert de
/// dérogation explicite, honorée sur toutes les plateformes. Ce n'est pas une
/// porte dérobée : qui peut poser une variable d'environnement dans le
/// processus peut déjà beaucoup plus.
#[must_use]
pub fn repertoire_personnel() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("AVASH_HOME") {
        let p = std::path::PathBuf::from(p);
        if !p.as_os_str().is_empty() {
            return Some(p);
        }
    }
    dirs::home_dir()
}

/// Répertoire de configuration d'Avash (`~/.config/avash` ou son équivalent).
///
/// Suit `AVASH_HOME` quand il est posé, pour que les tests isolent aussi les
/// fichiers d'état (dossiers, bureaux RDP, snippets, tunnels).
#[must_use]
pub fn repertoire_configuration() -> Option<std::path::PathBuf> {
    if std::env::var_os("AVASH_HOME").is_some() {
        return repertoire_personnel().map(|h| h.join(".config"));
    }
    dirs::config_dir()
}

/// Écrit un fichier de configuration **atomiquement** et sans fenêtre lisible.
///
/// 1. `std::fs::write` tronque le fichier **puis** écrit : une coupure entre
///    les deux (disque plein, arrêt brutal) laisserait un fichier vide. Pour
///    `~/.ssh/config` c'est toute la configuration SSH de l'utilisateur ; pour
///    `rdp_known_hosts`, sans empreintes, chaque serveur redevient un « premier
///    contact » et tout certificat est réaccepté.
/// 2. Le temporaire naît en 0600, pas avec l'umask : `snippets.yaml`, qui peut
///    contenir des commandes d'administration avec un jeton, ne doit jamais
///    être lisible par les autres comptes, même brièvement.
///
/// Le temporaire est créé dans le **même répertoire** que la cible, sans quoi
/// `rename` franchirait un point de montage et échouerait.
///
/// # Errors
/// Si le répertoire, l'écriture, la synchronisation ou le renommage échouent.
pub fn ecrire_atomiquement(path: &std::path::Path, contenu: &[u8]) -> anyhow::Result<()> {
    ecrire_atomiquement_tire(path, contenu, &mut rand::random::<u64>)
}

/// Le nom du temporaire d'une écriture de `path` : `<nom>.tmp-<suffixe>`, dans
/// le même répertoire (sans quoi `rename` franchirait un point de montage).
fn nom_temporaire(path: &std::path::Path, suffixe: u64) -> std::path::PathBuf {
    let mut nom = path.file_name().unwrap_or_default().to_owned();
    nom.push(format!(".tmp-{suffixe:016x}"));
    path.with_file_name(nom)
}

/// [`ecrire_atomiquement`], avec le tirage des suffixes du temporaire fourni
/// (aléatoire en production, choisi par les tests).
fn ecrire_atomiquement_tire(
    path: &std::path::Path,
    contenu: &[u8],
    tirer: &mut dyn FnMut() -> u64,
) -> anyhow::Result<()> {
    use std::io::Write as _;
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            // Seul un répertoire que CET appel crée est resserré à 0700 : en
            // resserrer un existant passerait /tmp en 0700 (tests lancés en
            // root) ou rendrait ~/Documents privé après un export.
            #[cfg(unix)]
            let existait = dir.exists();
            std::fs::create_dir_all(dir)
                .map_err(|e| anyhow::anyhow!("Création de {} : {e}", dir.display()))?;
            #[cfg(unix)]
            if !existait {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
            }
        }
    }
    // Un renommage remplace le **lien** symbolique au lieu d'écrire dans sa
    // cible : un `~/.ssh/config` pointant vers un dépôt de dotfiles deviendrait
    // un fichier ordinaire et le dépôt orphelin. On écrit donc dans la cible
    // réelle. `canonicalize` échoue si le fichier n'existe pas encore : c'est
    // alors le chemin demandé qui convient.
    let resolu = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = resolu.as_path();

    // Écrire par renommage remplace la cible même si **elle** est en lecture
    // seule : seul le droit d'écriture du répertoire compte. Un utilisateur qui
    // a délibérément passé son ~/.ssh/config en 0400 ne s'attend pas à le voir
    // réécrit ; on refuse plutôt que de passer outre.
    #[cfg(unix)]
    if let Ok(meta) = std::fs::metadata(path) {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o200 == 0 {
            return Err(anyhow::anyhow!("{} est en lecture seule.", path.display()));
        }
    }
    // Le temporaire est unique par APPEL, pas seulement par processus :
    // `folders::rename_core` réécrit ~/.ssh/config une fois par hôte, et une
    // autre commande peut y toucher au même moment ; deux appels sur le même
    // `.tmp` mêleraient les deux contenus.
    //
    // Le suffixe est tiré au hasard et `create_new` (O_CREAT|O_EXCL) refuse
    // tout nom déjà pris, lien symbolique compris, sans jamais le suivre
    // (POSIX : EEXIST « regardless of the contents of the symbolic link ») :
    // dans un répertoire partagé (/tmp), un autre compte ne peut pas poser un
    // lien `<nom>.tmp-…` vers un fichier de la victime. Un nom pris fait tirer
    // un autre suffixe.
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut ouvert = None;
    for _ in 0..64 {
        let candidat = nom_temporaire(path, tirer());
        match options.open(&candidat) {
            Ok(f) => {
                ouvert = Some((candidat, f));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                return Err(anyhow::anyhow!("Écriture de {} : {e}", candidat.display()));
            }
        }
    }
    let (tmp, mut f) = ouvert.ok_or_else(|| {
        anyhow::anyhow!(
            "Écriture de {} : aucun nom temporaire libre après 64 essais.",
            path.display()
        )
    })?;
    let ecrire = |f: &mut std::fs::File| -> std::io::Result<()> {
        f.write_all(contenu)?;
        // Sans cette synchronisation, le renommage peut être visible avant le
        // contenu : on retrouverait un fichier de la bonne taille, rempli de
        // zéros, après une coupure de courant.
        f.sync_all()
    };
    let ecrit = ecrire(&mut f);
    drop(f);
    if let Err(e) = ecrit {
        let _ = std::fs::remove_file(&tmp);
        return Err(anyhow::anyhow!("Écriture de {} : {e}", tmp.display()));
    }
    insister(tenu_un_instant, || remplacer(&tmp, path)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        anyhow::anyhow!("Renommage vers {} : {e}", path.display())
    })?;
    restreindre_au_proprietaire(path);
    Ok(())
}

/// Sous Windows, un antivirus, l'indexation ou une synchronisation ouvre un
/// fichier dès qu'il change, et le remplacer échoue tant qu'il est ouvert : accès
/// refusé (5), partage (32), verrou (33), ancien fichier impossible à retirer (1175).
fn tenu_un_instant(e: &std::io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33 | 1175))
}

/// Refait `geste` tant que son échec est de ceux qui passent (`passager`), un peu
/// plus d'une demi-seconde au plus.
fn insister<T>(
    passager: impl Fn(&std::io::Error) -> bool,
    mut geste: impl FnMut() -> std::io::Result<T>,
) -> std::io::Result<T> {
    for pause in [10, 20, 40, 80, 160, 320] {
        match geste() {
            Err(e) if passager(&e) => {
                std::thread::sleep(std::time::Duration::from_millis(pause));
            }
            issue => return issue,
        }
    }
    geste()
}

/// Met `neuf` à la place de `cible`. Sous Windows, `ReplaceFileW` garde la liste
/// d'accès de l'ancien fichier : un `~/.ssh/config` restreint à la main prendrait
/// sinon les droits de son dossier, et `ssh.exe` le refuserait. Le renommage sert
/// quand la cible n'existe pas ou que le volume ne sait pas remplacer.
fn remplacer(neuf: &std::path::Path, cible: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    if cible.exists() {
        use std::os::windows::ffi::OsStrExt as _;
        use windows_sys::Win32::Storage::FileSystem::{
            ReplaceFileW, REPLACEFILE_IGNORE_MERGE_ERRORS,
        };
        let large = |p: &std::path::Path| -> Vec<u16> {
            p.as_os_str().encode_wide().chain(Some(0)).collect()
        };
        let (vers, de) = (large(cible), large(neuf));
        // SAFETY: les deux chaînes sont terminées par un zéro et vivent pendant
        // l'appel ; les pointeurs nuls sont ceux que l'API documente comme
        // facultatifs ou réservés.
        let fait = unsafe {
            ReplaceFileW(
                vers.as_ptr(),
                de.as_ptr(),
                std::ptr::null(),
                REPLACEFILE_IGNORE_MERGE_ERRORS,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        if fait != 0 {
            return Ok(());
        }
    }
    std::fs::rename(neuf, cible)
}

/// Restreint un fichier de configuration à son seul propriétaire.
///
/// Ces fichiers ne contiennent pas de mot de passe (ceux-ci vivent dans le
/// trousseau), mais l'inventaire des hôtes : bureaux RDP, tunnels, dossiers,
/// snippets, donc utilisateurs, hôtes internes, ports et commandes
/// d'administration. Sans effet sous Windows, où les droits viennent des ACL
/// du profil.
pub fn restreindre_au_proprietaire(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        // Le répertoire, lui, n'est resserré que s'il est à Avash : resserrer
        // le parent de TOUT fichier écrit rendrait ~/Documents privé après un
        // export, ou /tmp inaccessible pour des tests lancés en root.
        if let Some(parent) = path.parent() {
            if est_un_repertoire_d_avash(parent) {
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// `~/.ssh` et `~/.config/avash` (avec ses sous-répertoires, dont les
/// enregistrements) : les seuls répertoires qu'Avash s'autorise à resserrer,
/// parce qu'il les tient pour siens. Comparés une fois résolus, pour qu'un
/// `~/.ssh` en lien symbolique vers un dépôt de dotfiles compte aussi.
#[cfg(unix)]
fn est_un_repertoire_d_avash(dir: &std::path::Path) -> bool {
    let reel = |p: std::path::PathBuf| std::fs::canonicalize(&p).unwrap_or(p);
    let dir = reel(dir.to_path_buf());
    let ssh = repertoire_personnel().map(|h| reel(h.join(".ssh")));
    let config = repertoire_configuration().map(|c| reel(c.join("avash")));
    ssh.is_some_and(|s| s == dir) || config.is_some_and(|c| dir.starts_with(c))
}

/// Remplace par une espace tout caractère de contrôle d'un texte avant de
/// l'imprimer sur un terminal.
///
/// Pendant du refus à l'écriture, pour le chemin de lecture : un
/// `~/.ssh/config` piégé par un autre outil (import maison, éditeur, dotfiles
/// partagés) rejouerait sinon la séquence à chaque `avash list`.
#[must_use]
pub fn sans_controle(texte: &str) -> String {
    texte
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Refuse tout caractère de contrôle dans une valeur destinée à
/// `~/.ssh/config`.
///
/// Le saut de ligne ouvre une directive arbitraire (`ProxyCommand` compris) ;
/// le reste du plan C0 passerait vers le terminal à chaque `avash list` (un
/// `HostName srv\x1b]0;PWNED\x07` venu d'un export `PuTTY` hostile). La
/// tabulation tombe avec le reste : elle sépare la clé de la valeur pour
/// OpenSSH, aucun champ n'en a l'usage.
fn validate_config_value(label: &str, value: &str) -> anyhow::Result<()> {
    if let Some(c) = value.chars().find(|c| c.is_control()) {
        return Err(anyhow::anyhow!(
            "{label} contient un caractère interdit (contrôle U+{:04X}).",
            c as u32
        ));
    }
    // Un guillemet double casserait le round-trip : on s'en sert pour entourer
    // une valeur à espace, et OpenSSH le traite comme délimiteur de citation.
    if value.contains('"') {
        return Err(anyhow::anyhow!(
            "{label} ne doit pas contenir de guillemet double."
        ));
    }
    Ok(())
}

/// Refuse un mot qui commence par `#` dans une valeur écrite sans guillemets.
///
/// OpenSSH coupe la ligne au `#` qui ouvre un mot (`argv_split`) : `Host #prod`
/// est un commentaire (hôte invisible), `User #root` vaut « Missing argument »
/// et fait rejeter TOUT le fichier par `ssh`, `IdentityFile #cle` perd la clé.
/// Un `#` au milieu d'un mot (`a#b`) reste une valeur ordinaire. `ProxyJump`
/// passe ici maillon par maillon (`validate_proxy_jump`), ce qui couvre
/// `bastion,#relais`.
fn refuser_diese_en_tete(label: &str, value: &str) -> anyhow::Result<()> {
    if value.split_whitespace().any(|mot| mot.starts_with('#')) {
        return Err(anyhow::anyhow!(
            "{label} : un mot ne doit pas commencer par « # », qu'OpenSSH lirait \
             comme le début d'un commentaire : « {value} »"
        ));
    }
    Ok(())
}

/// Comme [`validate_config_value`], en refusant aussi l'espace : pour un champ
/// où rien de légitime n'en contient (`HostName`, `User`, `ProxyJump`). OpenSSH
/// rejetterait toute la configuration.
fn validate_config_value_sans_espace(label: &str, value: &str) -> anyhow::Result<()> {
    validate_config_value(label, value)?;
    refuser_diese_en_tete(label, value)?;
    if value.contains(char::is_whitespace) {
        return Err(anyhow::anyhow!(
            "{label} ne doit pas contenir d'espace : « {value} »"
        ));
    }
    Ok(())
}

/// Refuse ce qu'un shell exécuterait dans `HostName`, `User` et `ProxyJump`.
///
/// `ssh` passe ces valeurs au shell quand un `ProxyCommand` emploie `%h` ou
/// `%r`. Il refuse ces caractères sur sa ligne de commande (`valid_hostname`,
/// `valid_ruser`), pas dans le fichier : un export de sessions piégé y ferait
/// exécuter `x$(…)` au prochain `ssh`, `git` ou `scp`.
fn refuser_shell(label: &str, value: &str, interdits: &str) -> anyhow::Result<()> {
    if value.starts_with('-') || value.contains(|c| interdits.contains(c)) {
        return Err(anyhow::anyhow!(
            "{label} contient un caractère qu'un shell exécuterait, ou commence par un \
             tiret : « {value} »"
        ));
    }
    Ok(())
}

/// Les caractères que `ssh` refuse dans un nom d'hôte et dans un compte. `$`
/// seul passe dans un compte (`gmsa$`), `\` aussi (`DOMAINE\alice`).
const SHELL_HOTE: &str = "`$\\;&<>|(){}";
const SHELL_COMPTE: &str = "`;&<>|(){}";

/// Refuse l'apostrophe là où rien de légitime n'en contient (alias,
/// `HostName`, `ProxyJump`) : écrite sans guillemets, elle ouvre une citation
/// qu'OpenSSH ne voit jamais refermée, et `ssh` rejette TOUT le fichier
/// (« invalid quotes »), pour tous les hôtes.
fn refuser_apostrophe(label: &str, value: &str) -> anyhow::Result<()> {
    if value.contains('\'') {
        return Err(anyhow::anyhow!(
            "{label} ne doit pas contenir d'apostrophe : « {value} »"
        ));
    }
    Ok(())
}

/// Une valeur `ProxyJump` telle que `ssh` l'accepte, ou pourquoi elle ne peut
/// pas l'être.
///
/// `ssh` refuse TOUT le fichier pour une chaîne qu'il ne sait pas lire
/// (« Invalid `ProxyJump` ») : une espace après la virgule, un maillon vide, un
/// port hors de 1 à 65535, une IPv6 sans crochets. L'espace et les maillons
/// vides se retirent (« bastion, relais:2200 » s'écrit `bastion,relais:2200`) ;
/// le reste est refusé, avec l'espace à l'intérieur d'un maillon : `ssh`
/// résoudrait « saut » seul dans « saut un.invalid » et prendrait la suite pour
/// une commande.
fn normaliser_proxy_jump(value: &str) -> anyhow::Result<String> {
    validate_config_value("ProxyJump", value)?;
    if value.trim().eq_ignore_ascii_case("none") {
        return Ok("none".to_owned());
    }
    let mut maillons = Vec::new();
    for maillon in value.split(',').map(str::trim).filter(|m| !m.is_empty()) {
        validate_config_value_sans_espace("ProxyJump", maillon)?;
        refuser_apostrophe("ProxyJump", maillon)?;
        if maillon.contains('#') {
            anyhow::bail!("ProxyJump : « {maillon} » contient un « # », où ssh coupe la valeur.");
        }
        let (compte, hote) = maillon.rsplit_once('@').unwrap_or(("", maillon));
        refuser_shell("ProxyJump", compte, SHELL_COMPTE)?;
        refuser_shell("ProxyJump", hote, SHELL_HOTE)?;
        if !maillon_lisible(maillon) {
            return Err(anyhow::anyhow!(
                "ProxyJump : « {maillon} » n'est pas un rebond. Forme attendue : \
                 hôte, utilisateur@hôte ou utilisateur@hôte:port, une IPv6 entre crochets."
            ));
        }
        maillons.push(maillon);
    }
    Ok(maillons.join(","))
}

/// `[utilisateur@]hôte[:port]`, l'IPv6 entre crochets.
fn maillon_lisible(maillon: &str) -> bool {
    let maillon = match maillon.strip_prefix(PREFIXE_URI) {
        // `ssh` refuse une IPv6 dans un URI.
        Some(uri) if uri.contains('[') => return false,
        Some(uri) => uri.trim_end_matches('/'),
        None => maillon,
    };
    let (user, reste) = maillon
        .rsplit_once('@')
        .map_or((None, maillon), |(u, r)| (Some(u), r));
    let (hote, port) = if let Some(crochet) = reste.strip_prefix('[') {
        let Some((hote, apres)) = crochet.split_once(']') else {
            return false;
        };
        if apres.is_empty() {
            (hote, None)
        } else if let Some(port) = apres.strip_prefix(':') {
            (hote, Some(port))
        } else {
            return false;
        }
    } else {
        reste
            .split_once(':')
            .map_or((reste, None), |(h, p)| (h, Some(p)))
    };
    user != Some("")
        && !hote.is_empty()
        && !hote.contains(['/', '\\', '[', ']'])
        && !hote.eq_ignore_ascii_case("none")
        && port.is_none_or(|p| {
            p.bytes().all(|c| c.is_ascii_digit()) && p.parse::<u16>().is_ok_and(|p| p != 0)
        })
}

/// Les règles qu'un hôte doit respecter pour être écrit dans `~/.ssh/config`
/// (celles d'`append_host` et d'`update_host`), exposées aux cibles de fuzz
/// d'import : tout candidat accepté doit se réécrire et se relire tel quel.
///
/// # Errors
/// Le premier champ refusé, nommé.
pub fn valider_hote(host: &SshHost) -> anyhow::Result<()> {
    validate_host(host)
}

/// Les guillemets d'une ligne de `~/.ssh/config` sont-ils appariés, au sens
/// d'`argv_split` d'OpenSSH (`misc.c`) : `\` protège `\`, `'` et `"`, et toute
/// citation ouverte se referme. Sinon `ssh` rejette TOUT le fichier
/// (« invalid quotes »). Invariant des cibles de fuzz et des tests d'écriture.
///
/// Une ligne dont le premier mot commence par `#` est un commentaire : `ssh`
/// l'écarte avant d'en découper les arguments (`process_config_line_depth`),
/// ses guillemets ne comptent pas (`#Folder: Equipe/O'Brien`).
#[must_use]
pub fn guillemets_apparies(ligne: &str) -> bool {
    if ligne.trim_start_matches([' ', '\t']).starts_with('#') {
        return true;
    }
    let mut guillemet: Option<char> = None;
    let mut car = ligne.chars().peekable();
    while let Some(c) = car.next() {
        if c == '\\' && matches!(car.peek(), Some('\\' | '\'' | '"')) {
            car.next();
            continue;
        }
        match (guillemet, c) {
            (Some(g), _) if c == g => guillemet = None,
            (None, '"' | '\'') => guillemet = Some(c),
            _ => {}
        }
    }
    guillemet.is_none()
}

/// Valide tous les champs d'un hôte avant écriture.
fn validate_host(host: &SshHost) -> anyhow::Result<()> {
    validate_alias(host.alias.trim())?;
    if let Some(v) = &host.hostname {
        validate_config_value_sans_espace("HostName", v)?;
        refuser_apostrophe("HostName", v)?;
        refuser_shell("HostName", v.trim(), SHELL_HOTE)?;
    }
    if let Some(v) = &host.user {
        // L'apostrophe passe (`o'brien`) : elle est guillemetée à l'écriture.
        validate_config_value_sans_espace("User", v)?;
        refuser_shell("User", v.trim(), SHELL_COMPTE)?;
    }
    if let Some(v) = &host.identity_file {
        // IdentityFile peut contenir une espace ou une apostrophe (chemin
        // Windows) : on la guillemète à l'écriture. Restent refusés le
        // guillemet et les caractères de contrôle.
        validate_config_value("IdentityFile", v)?;
        refuser_diese_en_tete("IdentityFile", v)?;
    }
    if let Some(v) = &host.proxy_jump {
        normaliser_proxy_jump(v)?;
    }
    for t in &host.tags {
        validate_config_value("Tags", t)?;
    }
    validate_config_value("Folder", &host.folder)?;
    Ok(())
}

fn validate_alias(alias: &str) -> anyhow::Result<()> {
    if alias.is_empty() {
        return Err(anyhow::anyhow!("Le nom de l'hôte est vide."));
    }
    // Un saut de ligne permettrait d'injecter n'importe quelle directive
    // dans la configuration SSH, y compris ProxyCommand. Les autres codes de
    // contrôle tombent avec lui : l'alias finit sur la ligne `Host`, que le
    // terminal relit à chaque `avash list`.
    if let Some(c) = alias.chars().find(|c| c.is_control()) {
        return Err(anyhow::anyhow!(
            "Nom d'hôte invalide : caractère interdit (contrôle U+{:04X}).",
            c as u32
        ));
    }
    if alias.contains(char::is_whitespace) {
        return Err(anyhow::anyhow!(
            "Le nom d'hôte ne doit pas contenir d'espace : « {alias} »"
        ));
    }
    refuser_diese_en_tete("Le nom d'hôte", alias)?;
    // Un guillemet ou une apostrophe ouvre une citation qu'OpenSSH ne voit
    // jamais refermée : `ssh` rejetterait tout le fichier.
    if alias.contains(['"', '\'']) {
        return Err(anyhow::anyhow!(
            "Le nom d'hôte ne doit contenir ni guillemet ni apostrophe : « {alias} »"
        ));
    }
    // `Host *` s'appliquerait à toutes les connexions.
    if alias.contains(['*', '?', '!']) {
        return Err(anyhow::anyhow!(
            "Le nom d'hôte ne doit pas contenir de joker (* ? !)."
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests_lib/tests_ecriture_atomique.rs"]
mod tests_ecriture_atomique;

#[cfg(test)]
#[path = "tests_lib/save_tests.rs"]
mod save_tests;

#[cfg(test)]
#[path = "tests_lib/tests_lignes_gardees.rs"]
mod tests_lignes_gardees;

/// Test différentiel : la lecture de `~/.ssh/config` comparée à `ssh -G`.
#[cfg(test)]
#[path = "tests_lib/tests_ssh_g.rs"]
mod tests_ssh_g;

#[cfg(test)]
#[path = "tests_lib/tests_comme_ssh.rs"]
mod tests_comme_ssh;

/// Tirage au hasard, lecture et écriture jugées par `ssh -G`.
#[cfg(test)]
#[path = "tests_lib/tests_tirage.rs"]
mod tests_tirage;

/// Fuzzing par mutation du parseur `~/.ssh/config`.
///
/// C'est la surface d'entrée la plus exposée du cœur : un fichier que
/// l'utilisateur édite à la main, qu'un outil tiers réécrit, ou qu'un dépôt de
/// dotfiles fournit. Le même principe que pour le processus RDP : muter un
/// contenu authentique atteint des chemins que des octets aléatoires ne
/// touchent jamais, parce que le tout premier `Host` filtre déjà tout ce qui ne
/// ressemble pas à une configuration.
#[cfg(test)]
#[path = "tests_lib/tests_mutation.rs"]
mod tests_mutation;
