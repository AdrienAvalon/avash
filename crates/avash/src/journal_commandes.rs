//! Journal des commandes passées dans les sessions SSH.
//!
//! Ce qui est noté, c'est la ligne de commande telle que le terminal
//! l'affichait au moment où elle est partie, relevée par le front
//! (`web/journal-commandes.ts`) : la commande réellement exécutée, complétion
//! et rappel d'historique compris, et jamais un mot de passe tapé à l'invite
//! de `sudo`, qui ne s'affiche pas. Les frappes brutes ne sont pas notées.
//!
//! Le journal est **coupé par défaut**. Il tient dans
//! `<config>/avash/journal-commandes/`, un fichier par jour (temps universel)
//! au format JSON Lines, né en 0600 dans un répertoire 0700, et purgé au-delà
//! d'une durée réglable ([`RETENTION_DEFAUT_JOURS`] par défaut).
//!
//! Une ligne est soit une commande, soit le code de retour d'une commande
//! précédente de la même session (quand le shell distant envoie les
//! marqueurs OSC 133, le code arrive à la fin de la commande, parfois des
//! heures après) : le journal n'est jamais réécrit, seulement prolongé.
//!
//! Avant d'écrire, [`masquer_secrets`] remplace les secrets écrits en clair
//! dans la commande elle-même (`mysql -p<mot de passe>`, `export GITHUB_TOKEN=…`,
//! en-tête `Authorization:`, identifiants dans une URL). C'est une heuristique
//! : SECURITY.md dit ce qu'elle couvre et ce qu'elle ne couvre pas.

mod usuelles;

use anyhow::{Context, Result};
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// Durée de conservation par défaut, en jours.
pub const RETENTION_DEFAUT_JOURS: u32 = 90;
/// Durée de conservation la plus courte qu'on accepte (celle que propose la
/// fenêtre du journal) : une purge demandée en deçà est refusée.
pub const RETENTION_MIN_JOURS: u32 = 30;
/// Durée de conservation la plus longue qu'on accepte : dix ans.
pub const RETENTION_MAX_JOURS: u32 = 3650;
/// Une commande plus longue est tronquée : un journal n'a pas à garder un
/// collage de plusieurs mégaoctets.
pub const COMMANDE_MAX: usize = 4096;
/// Ce qui remplace un secret repéré dans une commande.
pub const MASQUE: &str = "••••";
/// Le nombre de commandes rendues au plus à la fenêtre du journal.
pub const LECTURE_MAX: usize = 20_000;

/// Une commande du journal, telle que la fenêtre la montre.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Entree {
    /// Quand elle est partie, en secondes depuis l'époque.
    pub t: u64,
    /// L'identité de la session qui l'a passée : deux onglets ouverts sur le
    /// même hôte ne se mélangent pas.
    pub s: u64,
    /// Le libellé de l'onglet : l'alias de l'hôte, ou `user@hôte`.
    pub session: String,
    /// Où la session est connectée : `utilisateur@adresse:port`.
    pub cible: String,
    pub commande: String,
    /// Le code de retour, si le shell distant l'a signalé (OSC 133).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
    /// Le répertoire courant annoncé par le serveur (OSC 7), seulement pour
    /// une commande tirée d'un journal de session ; masqué comme dans les
    /// documents. Donnée non fiable, affichée telle quelle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// Une ligne du fichier : une commande, ou le code d'une commande précédente
/// de la même session.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Ligne {
    t: u64,
    s: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cible: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    commande: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    code: Option<i32>,
}

/// Le répertoire du journal : `<config>/avash/journal-commandes`, et sous
/// Windows `%LOCALAPPDATA%\avash\journal-commandes`, hors du profil itinérant
/// (voir `donnees_locales`).
#[must_use]
pub fn repertoire() -> Option<PathBuf> {
    crate::donnees_locales::repertoire_de_base().map(|c| c.join("avash").join("journal-commandes"))
}

/// Secondes depuis l'époque.
#[must_use]
pub fn maintenant() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Le fichier du jour (temps universel) d'un instant : `2030-03-10.jsonl`.
#[must_use]
pub fn nom_du_jour(secondes: u64) -> String {
    let h = crate::enregistrement::horodatage(secondes);
    format!("{}-{}-{}.jsonl", &h[0..4], &h[4..6], &h[6..8])
}

/// Le jour d'un nom de fichier du journal, en jours depuis l'époque ; `None`
/// pour un fichier qui n'en est pas un. Seuls ces noms-là sont lus et purgés :
/// un fichier posé à la main dans le répertoire n'est jamais effacé.
#[must_use]
pub fn jour_du_nom(nom: &str) -> Option<i64> {
    let date = nom.strip_suffix(".jsonl")?;
    let b = date.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let chiffres = |r: std::ops::Range<usize>| -> Option<i64> {
        let s = &date[r];
        s.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse().ok())?
    };
    let (a, m, j) = (chiffres(0..4)?, chiffres(5..7)?, chiffres(8..10)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&j) {
        return None;
    }
    Some(jours_depuis_epoque(a, m, j))
}

/// Jours depuis le 1er janvier 1970 d'une date civile (algorithme de Howard
/// Hinnant, l'inverse de celui de [`crate::enregistrement::horodatage`]).
fn jours_depuis_epoque(annee: i64, mois: i64, jour: i64) -> i64 {
    let a = if mois <= 2 { annee - 1 } else { annee };
    let ere = a.div_euclid(400);
    let annee_de_l_ere = a - ere * 400;
    let m = if mois > 2 { mois - 3 } else { mois + 9 };
    let jour_de_l_annee = (153 * m + 2) / 5 + jour - 1;
    let jour_de_l_ere =
        annee_de_l_ere * 365 + annee_de_l_ere / 4 - annee_de_l_ere / 100 + jour_de_l_annee;
    ere * 146_097 + jour_de_l_ere - 719_468
}

/// La commande telle qu'elle sera notée, ou `None` s'il n'y a rien à noter.
///
/// Les caractères de contrôle sont retirés (une tabulation et un saut de
/// ligne deviennent une espace) : rien de ce qui est relu dans la fenêtre ne
/// doit pouvoir y jouer une séquence. Le saut de ligne vient d'une commande
/// de plusieurs lignes que le capteur note entière (here-doc, suite par `\`,
/// collage encadré) : ses lignes restent séparées. Une commande qui commence
/// par une espace n'est pas notée,
/// comme le fait `HISTCONTROL=ignorespace` : c'est le moyen de passer une
/// commande sans trace. Les secrets repérés sont masqués, puis la commande est
/// tronquée à [`COMMANDE_MAX`] caractères.
#[must_use]
pub fn preparer(commande: &str) -> Option<String> {
    if commande.starts_with([' ', '\t']) {
        return None;
    }
    let propre: String = commande
        .chars()
        .map(|c| if c == '\t' || c == '\n' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    let propre = propre.trim_end();
    if propre.trim().is_empty() {
        return None;
    }
    let masque = masquer_secrets(propre);
    if masque.chars().count() > COMMANDE_MAX {
        let mut court: String = masque.chars().take(COMMANDE_MAX).collect();
        court.push('…');
        return Some(court);
    }
    Some(masque)
}

/// Ouvre (ou crée) le fichier du jour en ajout, 0600 dans un répertoire 0700.
fn ouvrir_le_jour(dir: &Path, secondes: u64) -> Result<std::fs::File> {
    std::fs::create_dir_all(dir).with_context(|| format!("création de {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let chemin = dir.join(nom_du_jour(secondes));
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let fichier = options
        .open(&chemin)
        .with_context(|| format!("ouverture de {}", chemin.display()))?;
    // `mode` ne vaut qu'à la création : un fichier du jour retrouvé plus
    // ouvert (copié d'ailleurs, restauré d'une sauvegarde) est refermé.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fichier.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    Ok(fichier)
}

/// Écrit une ligne d'un seul `write` : en mode ajout, deux sessions qui notent
/// en même temps ne s'entrelacent pas au milieu d'une ligne.
fn ecrire_ligne(dir: &Path, ligne: &Ligne) -> Result<()> {
    let mut texte = serde_json::to_string(ligne)?;
    texte.push('\n');
    let mut f = ouvrir_le_jour(dir, ligne.t)?;
    f.write_all(texte.as_bytes())
        .context("écriture dans le journal des commandes")
}

/// Note une commande dans le journal de `dir`. Rend `false` quand il n'y
/// avait rien à noter (voir [`preparer`]).
pub fn noter_dans(
    dir: &Path,
    t: u64,
    s: u64,
    session: &str,
    cible: &str,
    commande: &str,
) -> Result<bool> {
    let Some(commande) = preparer(commande) else {
        return Ok(false);
    };
    ecrire_ligne(
        dir,
        &Ligne {
            t,
            s,
            session: Some(session.chars().filter(|c| !c.is_control()).collect()),
            cible: Some(cible.chars().filter(|c| !c.is_control()).collect()),
            commande: Some(commande),
            code: None,
        },
    )?;
    Ok(true)
}

/// Note le code de retour de la dernière commande de la session `s`.
pub fn noter_code_dans(dir: &Path, t: u64, s: u64, code: i32) -> Result<()> {
    ecrire_ligne(
        dir,
        &Ligne {
            t,
            s,
            session: None,
            cible: None,
            commande: None,
            code: Some(code),
        },
    )
}

/// Les fichiers du journal de `dir`, avec leur jour, du plus ancien au plus
/// récent.
fn fichiers(dir: &Path) -> Vec<(i64, PathBuf)> {
    let Ok(entrees) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<(i64, PathBuf)> = entrees
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let nom = e.file_name();
            Some((jour_du_nom(nom.to_str()?)?, e.path()))
        })
        .collect();
    v.sort();
    v
}

/// Y a-t-il au moins un fichier du journal des commandes en clair dans `dir` ?
#[must_use]
pub fn existe_dans(dir: &Path) -> bool {
    !fichiers(dir).is_empty()
}

/// Les commandes du journal de `dir`, de la plus récente à la plus ancienne,
/// [`LECTURE_MAX`] au plus. Une ligne illisible (fichier tronqué par une
/// coupure, retouché à la main) est sautée, pas fatale.
#[must_use]
pub fn lire_dans(dir: &Path) -> Vec<Entree> {
    let mut entrees: Vec<Entree> = Vec::new();
    // Dernière commande de chaque session encore sans code : c'est à elle
    // qu'un code qui suit se rattache.
    let mut ouvertes: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
    for (_, chemin) in fichiers(dir) {
        let Ok(texte) = std::fs::read_to_string(&chemin) else {
            continue;
        };
        for ligne in texte.lines() {
            let Ok(l) = serde_json::from_str::<Ligne>(ligne) else {
                continue;
            };
            if let Some(commande) = l.commande {
                ouvertes.insert(l.s, entrees.len());
                entrees.push(Entree {
                    t: l.t,
                    s: l.s,
                    session: l.session.unwrap_or_default(),
                    cible: l.cible.unwrap_or_default(),
                    commande,
                    code: None,
                    cwd: None,
                });
            } else if let Some(code) = l.code {
                if let Some(i) = ouvertes.remove(&l.s) {
                    entrees[i].code = Some(code);
                }
            }
        }
    }
    entrees.reverse();
    entrees.truncate(LECTURE_MAX);
    entrees
}

/// Efface les fichiers du journal plus vieux que `jours` jours (le jour en
/// cours compte pour un) et rend le nombre de fichiers effacés.
///
/// # Errors
/// Durée sous [`RETENTION_MIN_JOURS`] (rien n'est effacé : une page fautive
/// ne vide pas le journal), ou effacement refusé.
pub fn purger_dans(dir: &Path, jours: u32, maintenant: u64) -> Result<usize> {
    if jours < RETENTION_MIN_JOURS {
        anyhow::bail!(
            "durée de conservation de {jours} jours refusée ({RETENTION_MIN_JOURS} au moins)"
        );
    }
    let jours = jours.min(RETENTION_MAX_JOURS);
    let aujourd_hui = i64::try_from(maintenant / 86_400).unwrap_or(i64::MAX);
    let limite = aujourd_hui - i64::from(jours);
    let mut effaces = 0;
    for (jour, chemin) in fichiers(dir) {
        if jour <= limite {
            std::fs::remove_file(&chemin)
                .with_context(|| format!("effacement de {}", chemin.display()))?;
            effaces += 1;
        }
    }
    Ok(effaces)
}

/// Le journal en texte, pour l'export : une commande par ligne, la plus
/// ancienne d'abord, l'heure locale donnée par `decalage_minutes` (minutes à
/// ajouter au temps universel ; `+60` pour UTC+1).
#[must_use]
pub fn en_texte(entrees: &[Entree], decalage_minutes: i32) -> String {
    use std::fmt::Write as _;
    let decalage = i64::from(decalage_minutes.clamp(-14 * 60, 14 * 60));
    let signe = if decalage < 0 { '-' } else { '+' };
    let fuseau = format!(
        "{signe}{:02}:{:02}",
        decalage.abs() / 60,
        decalage.abs() % 60
    );
    let mut sortie = String::new();
    for e in entrees.iter().rev() {
        let local = i64::try_from(e.t).unwrap_or(0) + decalage * 60;
        let h = crate::enregistrement::horodatage(u64::try_from(local.max(0)).unwrap_or(0));
        let code = e.code.map_or(String::new(), |c| format!(" [{c}]"));
        let _ = writeln!(
            sortie,
            "{}-{}-{} {}:{}:{}{fuseau}  {} ({}){code}  {}",
            &h[0..4],
            &h[4..6],
            &h[6..8],
            &h[9..11],
            &h[11..13],
            &h[13..15],
            e.session,
            e.cible,
            e.commande
        );
    }
    sortie
}

// ---------- Masquage des secrets écrits dans une commande ----------

/// Les commandes de la famille MySQL, où `-pSECRET` (collé) est le mot de
/// passe. Ailleurs, `-p` veut dire autre chose (`mkdir -p`, `ssh -p 22`).
const CLIENTS_MYSQL: &[&str] = &[
    "mysql",
    "mariadb",
    "mysqldump",
    "mariadb-dump",
    "mysqladmin",
    "mariadb-admin",
    "mysqlimport",
    "mariadb-import",
    "mysqlshow",
    "mariadb-show",
    "mysqlcheck",
    "mariadb-check",
    "mysqlbinlog",
    "mariadb-binlog",
    "mysqlpump",
    "mysqlslap",
    "mariadb-slap",
];

/// Un nom (variable ou option) qui désigne un secret.
fn nom_de_secret(nom: &str) -> bool {
    let n = nom.to_ascii_lowercase().replace('-', "_");
    if n == "pwd" || n == "oldpwd" {
        return false; // le répertoire courant, pas un mot de passe
    }
    [
        "pass",
        "pwd",
        "token",
        "secret",
        "authkey",
        "auth_key",
        "api_key",
        "apikey",
        "credential",
        "private_key",
    ]
    .iter()
    .any(|m| n.contains(m))
}

/// `ENCRYPTION_KEY`, `RAILS_MASTER_KEY` : une variable d'environnement qui porte
/// une clé. En capitales seulement : `--ssl-key=chemin` est un fichier.
fn variable_de_cle(nom: &str) -> bool {
    nom.ends_with("_KEY")
        && !nom.ends_with("PUBLIC_KEY")
        && !nom.ends_with("SSH_KEY")
        && !nom.contains(|c: char| c.is_ascii_lowercase())
}

/// Une option au nom de secret qui ne prend pas le secret en argument :
/// `--password-stdin`, `--password-file`, `--no-password`, `--ask-pass`.
fn option_sans_valeur_secrete(nom: &str) -> bool {
    let n = nom.to_ascii_lowercase().replace('-', "_");
    n.starts_with("no_")
        || n.starts_with("ask")
        || ["file", "stdin", "prompt", "fd", "env", "cmd", "command"]
            .iter()
            .any(|f| n.ends_with(f))
}

/// Les mots d'une commande avec leur position, les guillemets respectés : un
/// mot entre guillemets peut contenir des espaces. Les opérateurs du shell
/// hors guillemets (`;`, `&`, `&&`, `|`, `||`, `>`, `>>`, `2>`, `&>`, `2>&1`,
/// `<`, `<<`…) sont des mots à part, même collés : sinon `htpasswd -b f bob
/// X;ls` ou `… X>/dev/null` feraient du mot de passe un mot `X;ls` ou du `>`
/// le dernier argument, et le mot de passe passerait en clair. `prose` : une
/// sortie, où une apostrophe entre deux lettres (`can't`, `l'hôte`) n'ouvre
/// pas de chaîne, sans quoi elle avalerait le reste de la ligne en un seul
/// mot, `--password=…` compris. Une sortie ne coupe pas aux opérateurs : un
/// mot de passe affiché n'y est pas entre guillemets, et `-p 3)1#p;L,?b`
/// coupé au `;` laisserait `L,?b` en clair ; le mot entier est masqué, fermé
/// par défaut.
fn mots(commande: &str, lecture: Lecture) -> Vec<(usize, usize)> {
    let (prose, operateurs) = (lecture != Lecture::Shell, lecture != Lecture::Prose);
    let mut v = Vec::new();
    let mut debut: Option<usize> = None;
    let mut guillemet: Option<char> = None;
    let mut echappe = false;
    let octets = commande.as_bytes();
    let mut precedent: Option<char> = None;
    let mut iter = commande.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        let avant = precedent.replace(c);
        if echappe {
            echappe = false;
            continue;
        }
        match (guillemet, c) {
            (_, '\\') if guillemet != Some('\'') => {
                echappe = true;
                debut.get_or_insert(i);
            }
            (Some(g), c) if c == g => guillemet = None,
            (Some(_), _) => {}
            // Après un `=` du même mot (`PASS=a'b c'`), ou dans une option
            // (`-p'a b'`), l'apostrophe est une vraie chaîne : la règle de
            // prose la laisserait ouverte sur la fin du mot de passe.
            (None, '\'')
                if prose
                    && avant.is_some_and(char::is_alphanumeric)
                    && iter.peek().is_some_and(|&(_, d)| d.is_alphanumeric())
                    && !debut.is_some_and(|d| {
                        commande[d..i].contains('=') || commande[d..i].starts_with('-')
                    }) =>
            {
                debut.get_or_insert(i);
            }
            (None, '\'' | '"') => {
                guillemet = Some(c);
                debut.get_or_insert(i);
            }
            (None, ';' | '&' | '|' | '<' | '>') if operateurs => {
                // Un mot fait seulement de chiffres devant `<` ou `>` est le
                // descripteur de la redirection (`2>`), comme pour bash.
                let depart = match debut.take() {
                    Some(d)
                        if matches!(c, '<' | '>')
                            && octets[d..i].iter().all(u8::is_ascii_digit) =>
                    {
                        d
                    }
                    Some(d) => {
                        v.push((d, i));
                        i
                    }
                    None => i,
                };
                let fin = fin_d_operateur(octets, i);
                v.push((depart, fin));
                while iter.peek().is_some_and(|&(j, _)| j < fin) {
                    precedent = iter.next().map(|(_, d)| d);
                }
            }
            (None, c) if c.is_whitespace() => {
                if let Some(d) = debut.take() {
                    v.push((d, i));
                }
            }
            (None, _) => {
                debut.get_or_insert(i);
            }
        }
    }
    if let Some(d) = debut {
        v.push((d, commande.len()));
    }
    v
}

/// La fin de l'opérateur du shell qui commence en `i` : le plus long de
/// `;;`, `&&`, `||`, `|&`, `&>>`, `&>`, `>>`, `>|`, `<<<`, `<<-`, `<<`, `<>`,
/// et `>&N`, `<&N`, `>&-` (duplication de descripteur, complète en un mot).
fn fin_d_operateur(o: &[u8], i: usize) -> usize {
    let a = |k: usize| o.get(i + k).copied();
    let mut fin = i + 1;
    match (o[i], a(1), a(2)) {
        (b';', Some(b';'), _)
        | (b'&', Some(b'&'), _)
        | (b'|', Some(b'|' | b'&'), _)
        | (b'>', Some(b'>' | b'|'), _)
        | (b'<', Some(b'>'), _) => fin = i + 2,
        (b'&', Some(b'>'), Some(b'>')) | (b'<', Some(b'<'), Some(b'<' | b'-')) => fin = i + 3,
        (b'&', Some(b'>'), _) | (b'<', Some(b'<'), _) => fin = i + 2,
        (b'>' | b'<', Some(b'&'), _) => {
            fin = i + 2;
            while o.get(fin).is_some_and(|b| b.is_ascii_digit() || *b == b'-') {
                fin += 1;
            }
        }
        _ => {}
    }
    fin
}

/// Le mot est-il un opérateur de redirection (`>`, `2>>`, `&>`, `<`,
/// `2>&1`) ? Et sa cible est-elle le mot suivant (redirection nue) ?
fn redirection(mot: &str) -> Option<bool> {
    let r = mot.trim_start_matches(|c: char| c.is_ascii_digit());
    let r = r.strip_prefix('&').unwrap_or(r);
    if !r.starts_with(['<', '>']) {
        return None;
    }
    // `>&2` porte sa cible ; `>&` seul (forme `>& fichier`) l'attend.
    Some(r.find('&').is_none_or(|p| p + 1 == r.len()))
}

/// `NOM=valeur` quand le nom désigne un secret, où que l'affectation soit
/// dans le mot : en tête (`PGPASSWORD=…`), après une option
/// (`--from-literal=password=…`, `--env=MYSQL_ROOT_PASSWORD=…`), en clé à
/// points (`auth.postgresPassword=…`, `-Ddb.password=…`), après `$env:`, ou
/// dans une chaîne entre guillemets (`"host=db password=…"`). Le nom est la
/// suite de lettres, chiffres, `_`, `.` et `-` collée à gauche du `=`. Hors
/// guillemets, la valeur court jusqu'à la fin du mot (`PASS=a'b c'` part
/// entier) ; dans une chaîne, jusqu'au blanc ou au guillemet qui la ferme.
/// Rend le mot, valeurs masquées, ou `None` s'il n'y avait rien à masquer.
///
/// Le nom peut porter des guillemets ou des barres obliques inverses
/// (`"DB_PASSWORD"=…`, `DB_PASS\WORD=…`) : le shell les retire.
fn affectation_secrete(mot: &str) -> Option<String> {
    let octets = mot.as_bytes();
    let mut sortie = String::new();
    let mut recopie = 0;
    let mut guillemet: Option<u8> = None;
    let mut i = 0;
    while i < octets.len() {
        let b = octets[i];
        match (guillemet, b) {
            (None, b'"' | b'\'') => guillemet = Some(b),
            (Some(q), _) if b == q => guillemet = None,
            (_, b'=') => {
                let debut_nom = mot[..i]
                    .char_indices()
                    .rev()
                    .find(|&(_, c)| {
                        !(c.is_ascii_alphanumeric()
                            || matches!(c, '_' | '.' | '-' | '"' | '\'' | '\\'))
                    })
                    .map_or(0, |(k, c)| k + c.len_utf8());
                let nom = mot[debut_nom..i].replace(['"', '\'', '\\'], "");
                let nom = nom.trim_start_matches('-');
                let debut = i + 1;
                let fin = match guillemet {
                    // Dans une chaîne : jusqu'au blanc ou à son guillemet.
                    Some(q) => mot[debut..]
                        .find(|c: char| c.is_whitespace() || c as u32 == u32::from(q))
                        .map_or(mot.len(), |k| debut + k),
                    None => mot.len(),
                };
                if !nom.is_empty()
                    && (nom_de_secret(nom) || variable_de_cle(nom))
                    && fin > debut
                    && debut > recopie
                {
                    sortie.push_str(&mot[recopie..debut]);
                    sortie.push_str(&masquer_valeur(&mot[debut..fin]));
                    recopie = fin;
                    if guillemet.is_none() {
                        break;
                    }
                    i = fin;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    (recopie > 0).then(|| {
        sortie.push_str(&mot[recopie..]);
        sortie
    })
}

/// `-h`, `--host=db.example.org`, `-uroot` : un mot qui ressemble à une
/// option, pas à un mot de passe à symboles.
fn allure_d_option(brut: &str) -> bool {
    // La première lettre après les tirets : `-6…` d'un jeton coupé juste
    // après `-6` ne doit pas passer pour une option.
    brut.strip_prefix('-').is_some_and(|r| {
        r.trim_start_matches('-')
            .starts_with(|c: char| c.is_ascii_alphabetic())
            && r.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '-' | '=' | '_' | '.' | '/' | ':')
            })
    })
}

/// Masque une valeur en gardant ses guillemets : `"abc"` devient `"••••"`.
fn masquer_valeur(valeur: &str) -> String {
    match valeur.chars().next() {
        Some(q @ ('"' | '\'')) if valeur.len() >= 2 && valeur.ends_with(q) => {
            format!("{q}{MASQUE}{q}")
        }
        _ => MASQUE.to_owned(),
    }
}

/// Le mot sans guillemets autour, pour le reconnaître.
fn nu(mot: &str) -> &str {
    mot.trim_matches(['"', '\''])
}

/// Masque, dans un mot, la partie mot de passe d'une URL
/// `schéma://utilisateur:motdepasse@hôte`.
fn masquer_url(mot: &str) -> Option<String> {
    let debut = mot.find("://")? + 3;
    let reste = &mot[debut..];
    let fin_autorite = reste
        .find(['/', '?', '#', '"', '\''])
        .unwrap_or(reste.len());
    let autorite = &reste[..fin_autorite];
    let arobase = autorite.rfind('@')?;
    let deux_points = autorite[..arobase].find(':')?;
    if deux_points + 1 == arobase {
        return None; // `user:@hôte` : rien à cacher
    }
    Some(format!(
        "{}{}{}",
        &mot[..=debut + deux_points],
        MASQUE,
        &mot[debut + arobase..]
    ))
}

/// Masque ce qui suit un en-tête d'authentification dans un mot :
/// `"Authorization: Bearer abc"` devient `"Authorization: Bearer ••••"`.
fn masquer_entete(mot: &str) -> Option<String> {
    let bas = mot.to_ascii_lowercase();
    let (pos, nom) = [
        "authorization:",
        "proxy-authorization:",
        "private-token:",
        "x-api-key:",
        "x-auth-token:",
        "x-vault-token:",
        "cookie:",
    ]
    .iter()
    .find_map(|n| bas.find(n).map(|p| (p, n.len())))?;
    let apres = pos + nom;
    let fin = mot.len() - usize::from(mot.ends_with(['"', '\'']) && pos > 0);
    let valeur = &mot[apres..fin];
    let espaces = valeur.len() - valeur.trim_start().len();
    let valeur = valeur.trim_start();
    // Le schéma (`Bearer`, `Basic`…) dit de quoi il s'agit sans rien livrer.
    let garde = match valeur.split_once(' ') {
        Some((schema, reste))
            if !reste.trim().is_empty()
                && ["bearer", "basic", "token", "digest", "negotiate"]
                    .contains(&schema.to_ascii_lowercase().as_str()) =>
        {
            schema.len() + 1
        }
        _ => 0,
    };
    if valeur.len() == garde {
        return None;
    }
    Some(format!(
        "{}{}{}{}",
        &mot[..apres + espaces],
        &valeur[..garde],
        MASQUE,
        &mot[fin..]
    ))
}

/// Remplace par [`MASQUE`] les secrets écrits en clair dans une commande.
///
/// Couvert : `NOM=valeur` quand le nom désigne un secret (`PGPASSWORD=…`,
/// `export GITHUB_TOKEN=…`), les options `--password=…`, `--token …` et
/// semblables, `-pSECRET` des clients MySQL, `sshpass -p SECRET`, `-u
/// utilisateur:motdepasse` et `--user …` de `curl`, les en-têtes
/// `Authorization:` et apparentés, les identifiants dans une URL. Pas couvert :
/// un secret passé sans nom qui le désigne (`echo motdepasse | sudo -S …`,
/// argument positionnel), que rien ne distingue d'un mot ordinaire.
///
/// Une chaîne entre guillemets passée à un programme qui l'exécute (`ssh
/// hôte '…'`, `sh -c '…'`, `bash -c`, `su -c`, `sudo sh -c`) est masquée
/// comme une commande, sans quoi `ssh h 'mysql -pSECRET'` passerait en clair.
///
/// Les jetons au format connu ([`crate::journal::doc::masquage`] : GitHub,
/// GitLab, Vault, AWS…) sont masqués ensuite partout dans la commande, comme
/// dans une sortie : en argument nu ou en nom d'utilisateur d'une URL.
#[must_use]
pub fn masquer_secrets(commande: &str) -> String {
    let m = masquer(commande, false, 0);
    crate::journal::doc::masquage::masquer_jetons(&m).0
}

/// [`masquer_secrets`] pour une ligne de SORTIE : une apostrophe entre deux
/// lettres (`can't`, `l'hôte`) n'y ouvre pas de chaîne : dans une sortie
/// `can't connect, use --password=…`, tout ce qui suit l'apostrophe
/// deviendrait sinon un seul mot et l'option passerait en clair.
///
/// Une vraie chaîne collée à des lettres (`-p'S3cret'`, `PASS=a'b c'`) se lit
/// alors comme de la prose. La ligne se lit donc deux fois, avec et sans la règle de prose, et l'on
/// masque l'union des deux ([`union_des_plages`]) ; la lisibilité de la prose
/// ne reste que là où les deux lectures s'accordent.
#[must_use]
pub fn masquer_secrets_en_sortie(ligne: &str) -> String {
    masquer(ligne, true, 0)
}

/// Les programmes qui exécutent une chaîne qu'on leur passe : la chaîne est
/// une commande, à masquer comme telle.
const LANCEURS: &[&str] = &[
    "ssh", "sh", "bash", "zsh", "dash", "ksh", "mksh", "fish", "su", "sudo", "doas", "runuser",
    "eval",
];
/// Au-delà, une chaîne imbriquée est masquée entière (fermé par défaut) :
/// chaque niveau relit la chaîne, un emboîtement pathologique deviendrait
/// quadratique.
const PROFONDEUR_MAX: usize = 4;

/// Le mot `mot`, passé à un [`LANCEURS`] du segment et qui porte des
/// guillemets, masqué comme une commande. Une chaîne simple (`'…'`, ou
/// `"…"` sans échappement) se masque en place. Sinon, on lit la **valeur du
/// mot pour le shell** ([`valeur_shell`] : segments collés `'a'"b"c`,
/// `'\''`, `$'…'`, guillemet ouvert en milieu de mot ou jamais fermé) ; si
/// elle cache quelque chose, le mot entier est masqué (fermé par défaut,
/// faute de pouvoir remettre les guillemets à leur place). Regarder le texte
/// brut laisserait passer ces formes.
fn masquer_chaine_de_commande(
    mot: &str,
    segment: &Segment,
    prose: bool,
    profondeur: usize,
) -> Option<String> {
    if !mot.contains(['\'', '"']) || !segment.contient(LANCEURS) {
        return None;
    }
    if profondeur >= PROFONDEUR_MAX {
        return Some(masquer_valeur(mot));
    }
    let q = mot.chars().next().filter(|c| matches!(c, '\'' | '"'));
    if let Some(q) = q {
        let dedans = mot.get(1..mot.len() - 1).unwrap_or("");
        let simple = mot.len() >= 2
            && mot.ends_with(q)
            && !dedans.contains(q)
            && !(q == '"' && dedans.contains('\\'));
        if simple {
            let m = masquer(dedans, prose, profondeur + 1);
            return (m != dedans).then(|| format!("{q}{m}{q}"));
        }
    }
    let valeur = valeur_shell(mot);
    (masquer(&valeur, prose, profondeur + 1) != valeur).then(|| masquer_valeur(mot))
}

/// La valeur d'un mot pour le shell : guillemets simples littéraux,
/// guillemets doubles avec `\"`, `\\`, `\$`, `` \` ``, `$'…'` à la manière de
/// bash (`\n`, `\t`, `\'`, `\\`), barre oblique inverse hors guillemets. Un
/// guillemet jamais fermé court jusqu'au bout du mot.
fn valeur_shell(mot: &str) -> String {
    let mut v = String::with_capacity(mot.len());
    let mut it = mot.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' => v.extend(it.next()),
            '\'' => {
                for d in it.by_ref() {
                    if d == '\'' {
                        break;
                    }
                    v.push(d);
                }
            }
            '"' => {
                while let Some(d) = it.next() {
                    match d {
                        '"' => break,
                        '\\' if it
                            .peek()
                            .is_some_and(|e| matches!(e, '"' | '\\' | '$' | '`')) =>
                        {
                            v.extend(it.next());
                        }
                        _ => v.push(d),
                    }
                }
            }
            '$' if it.peek() == Some(&'\'') => {
                it.next();
                while let Some(d) = it.next() {
                    match d {
                        '\'' => break,
                        '\\' => match it.next() {
                            Some('n') => v.push('\n'),
                            Some('t') => v.push('\t'),
                            Some(e) => v.push(e),
                            None => {}
                        },
                        _ => v.push(d),
                    }
                }
            }
            _ => v.push(c),
        }
    }
    v
}

/// Le guillemet que le mot laisse ouvert, s'il y en a un (même règles que
/// [`valeur_shell`]).
fn guillemet_laisse_ouvert(mot: &str) -> Option<(char, usize)> {
    let mut ouvert: Option<(char, usize)> = None;
    let mut it = mot.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        match (ouvert.map(|o| o.0), c) {
            (None | Some('"' | '$'), '\\') => {
                it.next();
            }
            (None, '$') if it.peek().is_some_and(|&(_, d)| d == '\'') => {
                it.next();
                ouvert = Some(('$', i));
            }
            (None, '\'' | '"') => ouvert = Some((c, i)),
            (Some('$'), '\'') => ouvert = None,
            (Some(q), d) if q == d => ouvert = None,
            _ => {}
        }
    }
    ouvert.map(|(q, i)| (if q == '$' { '\'' } else { q }, i))
}

/// Une chaîne laissée ouverte à la fin d'une ligne.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuillemetOuvert {
    /// Le guillemet qui la fermera.
    pub guillemet: char,
    /// Sa place dans la ligne (octets).
    pub position: usize,
    /// Un [`LANCEURS`] la précède dans son segment.
    pub lanceur: bool,
    /// La lecture en prose la voit ouverte aussi : ce n'est pas une
    /// apostrophe entre deux lettres (`can't`).
    pub en_prose: bool,
}

/// La chaîne qu'une ligne laisse ouverte à sa fin : une ligne d'historique
/// ou de `set -x` coupée par le terminal (`ssh h 'mysql` puis ` -pX'`), un
/// mot de passe entre guillemets à espaces coupé (`password: "correct ho`).
/// Les documents masquent la suite jusqu'au guillemet fermant. Lue en prose
/// d'abord (`can't stop: ssh h 'mysql -pX` : pour le shell, l'apostrophe de
/// `can't` ferme à `'mysql`, et rien ne reste ouvert), puis par le shell.
#[must_use]
pub fn guillemet_ouvert(ligne: &str) -> Option<GuillemetOuvert> {
    for lecture in [Lecture::Prose, Lecture::Shell] {
        let mut segment = Segment::default();
        for (d, f) in mots(ligne, lecture) {
            let mot = &ligne[d..f];
            if matches!(mot, "|" | ";" | ";;" | "&&" | "||" | "&" | "|&") {
                segment.vider();
                continue;
            }
            let ouvert = if lecture == Lecture::Prose {
                ouverte_en_prose(mot)
            } else {
                guillemet_laisse_ouvert(mot)
            };
            if let Some((guillemet, decalage)) = ouvert {
                return Some(GuillemetOuvert {
                    guillemet,
                    position: d + decalage,
                    lanceur: segment.contient(LANCEURS),
                    en_prose: lecture == Lecture::Prose,
                });
            }
            pousser_programme(&mut segment, mot);
        }
    }
    None
}

/// Note le programme que nomme `mot` dans le segment : un mot qui n'est ni
/// une option ni une affectation, ou le programme derrière l'affectation
/// d'un chemin en tête de segment. Un mot qui porte des guillemets ou des
/// barres obliques inverses est noté aussi sous sa valeur pour le shell :
/// `my\sql` et `"my"sql` lancent `mysql`.
fn pousser_programme(segment: &mut Segment, mot: &str) {
    let brut = nu(mot);
    if mot.contains(['"', '\'', '\\']) {
        let valeur = valeur_shell(mot);
        if valeur != brut {
            noter_programme(segment, &valeur);
        }
    }
    noter_programme(segment, brut);
}

fn noter_programme(segment: &mut Segment, brut: &str) {
    if brut.starts_with('-') {
        return;
    }
    if let Some(p) = programme_d_affectation(brut, segment.est_vide()) {
        segment.noter(p);
    } else if !brut.contains('=') {
        // `C:\…\mysql.exe` sous PowerShell ou cmd : même programme que
        // `mysql`.
        let nom = brut
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(brut)
            .to_ascii_lowercase();
        let nom = nom.strip_suffix(".exe").map_or(nom.clone(), str::to_owned);
        segment.noter(nom);
    }
}

/// Les programmes vus dans le segment en cours, en ensemble : avec une liste,
/// une ligne énorme de mots tous différents (48 Kio de `x b `) rendrait le
/// masquage quadratique.
#[derive(Default)]
struct Segment {
    programmes: std::collections::HashSet<String>,
}

impl Segment {
    fn noter(&mut self, p: String) {
        self.programmes.insert(p);
    }

    fn contient(&self, noms: &[&str]) -> bool {
        noms.iter().any(|n| self.programmes.contains(*n))
    }

    fn est_vide(&self) -> bool {
        self.programmes.is_empty()
    }

    fn vider(&mut self) {
        self.programmes.clear();
    }
}

/// La chaîne qui reste ouverte en fin de texte, quand une apostrophe entre
/// deux lettres (hors d'une affectation ou d'une option) n'ouvre rien : son
/// guillemet et sa place.
fn ouverte_en_prose(ligne: &str) -> Option<(char, usize)> {
    let car: Vec<(usize, char)> = ligne.char_indices().collect();
    let mut ouvert: Option<(char, usize)> = None;
    let mut echappe = false;
    let mut debut_mot = 0;
    for (k, &(i, c)) in car.iter().enumerate() {
        if echappe {
            echappe = false;
            continue;
        }
        let avant = k.checked_sub(1).map(|a| car[a].1);
        match (ouvert.map(|o| o.0), c) {
            (None | Some('"'), '\\') => echappe = true,
            (Some(g), d) if d == g => ouvert = None,
            (Some(_), _) => {}
            (None, '\'')
                if avant.is_some_and(char::is_alphanumeric)
                    && car.get(k + 1).is_some_and(|&(_, d)| d.is_alphanumeric())
                    && !ligne[debut_mot..i].contains('=')
                    && !ligne[debut_mot..i].starts_with('-') => {}
            (None, '\'' | '"') => ouvert = Some((c, i)),
            (None, w) if w.is_whitespace() => debut_mot = i + w.len_utf8(),
            _ => {}
        }
    }
    ouvert
}

/// `COMMAND=/usr/bin/mysql` en tête de segment (journal de `sudo`) : le
/// programme derrière l'affectation d'un chemin.
fn programme_d_affectation(brut: &str, en_tete: bool) -> Option<String> {
    let (nom, valeur) = brut.split_once('=')?;
    let nom_ok = !nom.is_empty()
        && nom.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !nom.starts_with(|c: char| c.is_ascii_digit());
    (en_tete && nom_ok && valeur.starts_with('/')).then(|| {
        valeur
            .rsplit('/')
            .next()
            .unwrap_or(valeur)
            .to_ascii_lowercase()
    })
}

/// Les lectures d'une ligne : celle du shell (apostrophes = chaînes, coupure
/// aux opérateurs), la prose (apostrophe entre deux lettres = texte, pas de
/// coupure : un mot de passe affiché n'est pas entre guillemets), et la prose
/// coupée aux opérateurs (`it's down;mysql -pX` : ni le shell, qui ouvre une
/// chaîne à l'apostrophe, ni la prose, qui lit `down;mysql`, ne voient le
/// programme).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lecture {
    Shell,
    Prose,
    ProseAuxOperateurs,
}

fn masquer(commande: &str, prose: bool, profondeur: usize) -> String {
    let lectures: &[Lecture] = if prose {
        &[Lecture::Shell, Lecture::Prose, Lecture::ProseAuxOperateurs]
    } else {
        &[Lecture::Shell]
    };
    // Chaque lecture se fait aussi sur la ligne dont les guillemets jamais
    // fermés sont blanchis : une ligne qui commence par un guillemet
    // orphelin (fin d'une chaîne sur plusieurs lignes, guillemet égaré du
    // serveur : `' && sshpass -p X`) ouvrirait une chaîne qui avalerait le
    // reste, programme compris. Les positions sont
    // les mêmes (un guillemet devient une espace) : les plages s'unissent.
    let sans = sans_guillemets_orphelins(commande);
    let mut union: Option<Vec<Plage>> = None;
    for texte in std::iter::once(commande).chain(sans.as_deref()) {
        for &lecture in lectures {
            let autre = plages_masquees(texte, lecture, prose, profondeur);
            union = Some(match union {
                Some(u) if u == autre => u,
                Some(u) => union_des_plages(u, autre),
                None => autre,
            });
        }
    }
    let mut plages = union.unwrap_or_default();
    let distantes = plages_de_ssh(commande, prose, profondeur);
    if !distantes.is_empty() {
        plages = union_des_plages(plages, distantes);
    }
    let usuelles = usuelles::plages(commande, prose);
    if !usuelles.is_empty() {
        plages = union_des_plages(plages, usuelles);
    }
    recoudre(commande, plages)
}

/// La place du guillemet qu'une ligne laisse ouvert (règles du shell), s'il
/// y en a un.
fn position_guillemet_ouvert(ligne: &str) -> Option<usize> {
    let mut ouvert: Option<(char, usize)> = None;
    let mut echappe = false;
    for (i, c) in ligne.char_indices() {
        if echappe {
            echappe = false;
            continue;
        }
        match (ouvert, c) {
            (None | Some(('"', _)), '\\') => echappe = true,
            (None, '\'' | '"') => ouvert = Some((c, i)),
            (Some((q, _)), d) if d == q => ouvert = None,
            _ => {}
        }
    }
    ouvert.map(|(_, i)| i)
}

/// La ligne, ses guillemets jamais fermés remplacés par des espaces ; `None`
/// si elle n'en a pas.
fn sans_guillemets_orphelins(ligne: &str) -> Option<String> {
    let mut b = ligne.to_owned();
    let mut change = false;
    for _ in 0..8 {
        let Some(p) = position_guillemet_ouvert(&b) else {
            break;
        };
        b.replace_range(p..=p, " ");
        change = true;
    }
    change.then_some(b)
}

/// Les options de `ssh` qui prennent une valeur.
const SSH_AVEC_VALEUR: &str = "BbcDEeFIiJLlmOopQRSWw";

/// `ssh` recolle ses arguments par des espaces et le shell distant relit le
/// tout : `ssh h "my"'sql' -pX` exécute `mysql -pX`, `ssh h 'echo a; mysql'
/// -pX` aussi. Quand un mot de la commande
/// distante porte un guillemet ou une barre oblique inverse, la commande
/// distante est recomposée (valeurs pour le shell, jointes par une espace)
/// et masquée comme une commande ; si elle cache un secret, toute la
/// commande distante part.
fn plages_de_ssh(commande: &str, prose: bool, profondeur: usize) -> Vec<Plage> {
    let positions = mots(commande, Lecture::Shell);
    let texte = |k: usize| &commande[positions[k].0..positions[k].1];
    let separateur = |m: &str| matches!(m, "|" | ";" | ";;" | "&&" | "||" | "&" | "|&");
    let mut plages = Vec::new();
    let mut i = 0;
    while i < positions.len() {
        if nu(texte(i)).rsplit('/').next() != Some("ssh") {
            i += 1;
            continue;
        }
        // Les options, puis l'hôte.
        let mut j = i + 1;
        while j < positions.len() && texte(j).starts_with('-') && texte(j).len() > 1 {
            let options = &texte(j)[1..];
            let valeur_suit = options
                .char_indices()
                .find(|&(_, c)| SSH_AVEC_VALEUR.contains(c))
                .is_some_and(|(k, c)| k + c.len_utf8() == options.len());
            j += if valeur_suit { 2 } else { 1 };
        }
        let debut = j + 1;
        let mut fin = debut;
        while fin < positions.len() && !separateur(texte(fin)) {
            fin += 1;
        }
        // Un seul mot : `masquer_chaine_de_commande` le lit déjà (en place
        // quand c'est une chaîne simple).
        if fin >= debut + 2 && (debut..fin).any(|k| texte(k).contains(['\'', '"', '\\'])) {
            let distante: Vec<String> = (debut..fin).map(|k| valeur_shell(texte(k))).collect();
            let distante = distante.join(" ");
            let cache = profondeur >= PROFONDEUR_MAX
                || masquer(&distante, prose, profondeur + 1) != distante;
            if cache {
                plages.push((positions[debut].0, positions[fin - 1].1, MASQUE.to_owned()));
            }
        }
        i = fin.max(i + 1);
    }
    plages
}

/// Les plages de `commande` à remplacer, et leur remplacement, dans l'ordre.
/// `sortie` : le texte est affiché par le serveur, pas tapé.
fn plages_masquees(
    commande: &str,
    lecture: Lecture,
    sortie: bool,
    profondeur: usize,
) -> Vec<Plage> {
    let prose = lecture != Lecture::Shell;
    let positions = mots(commande, lecture);
    let textes: Vec<&str> = positions.iter().map(|&(d, f)| &commande[d..f]).collect();
    let mut remplacements: Vec<Option<String>> = vec![None; textes.len()];
    // Les programmes vus dans le segment en cours (jusqu'au prochain `|`, `;`,
    // `&&`, `||`) : `sudo -u root mysql -pX` est une commande mysql même si
    // son premier mot est `sudo`.
    let mut segment = Segment::default();
    let dans = |segment: &Segment, noms: &[&str]| segment.contient(noms);
    // Le mot suivant est la valeur d'une option secrète ; `Some(true)` quand
    // c'est un `utilisateur:motdepasse` dont l'utilisateur reste lisible.
    // Le second booléen : la valeur est obligatoire (`sshpass -p`, `curl -u`),
    // le mot suivant l'est même s'il commence par `-`.
    let mut valeur_suivante: Option<(bool, bool)> = None;
    // La même attente, reportée au-delà de la cible d'une redirection : le
    // rang du mot où elle reprend.
    let mut reportee: Option<(usize, (bool, bool))> = None;
    // `htpasswd -b fichier utilisateur SECRET` : le mot de passe est le
    // dernier argument du segment, connu seulement à sa fin.
    let mut htpasswd = Htpasswd::default();
    for (i, mot) in textes.iter().enumerate() {
        let brut = nu(mot);
        // Les séparateurs se lisent sur le mot brut : `";"` entre guillemets
        // est un argument, pas une fin de commande.
        if matches!(*mot, "|" | ";" | ";;" | "&&" | "||" | "&" | "|&") {
            valeur_suivante = None;
            reportee = None;
            segment.vider();
            std::mem::take(&mut htpasswd).masquer(&textes, &mut remplacements);
            continue;
        }
        // Avant tout `continue` : `htpasswd` compte ses arguments par rang,
        // un mot sauté décalerait le mot de passe.
        htpasswd.voir(mot, brut, i);
        if let Some((_, attente)) = reportee.take_if(|r| r.0 == i) {
            valeur_suivante = Some(attente);
        }
        if let Some((utilisateur_lisible, obligatoire)) = valeur_suivante.take() {
            // Une redirection juste après l'option : ni elle ni son
            // fichier (lu comme tout autre mot) ne sont la valeur, qui peut
            // encore venir après eux. Dans une sortie, rien ne dit que `>`
            // soit un opérateur : il peut y ouvrir un mot de passe.
            if let Some(nue) = redirection(mot).filter(|_| !sortie) {
                let rang = i + if nue { 2 } else { 1 };
                reportee = Some((rang, (utilisateur_lisible, obligatoire)));
                continue;
            }
            // Une option qui suit n'est pas la valeur attendue (`mysql
            // --password -h db` demande le mot de passe à l'invite), sauf si
            // la valeur est obligatoire : `sshpass -p -{|x` passe `-{|x`. Un
            // mot qui n'a pas l'allure d'une option est masqué : un mot de
            // passe peut commencer par `-`.
            if obligatoire || !allure_d_option(brut) {
                remplacements[i] = Some(match brut.split_once(':') {
                    Some((user, _)) if utilisateur_lisible => format!("{user}:{MASQUE}"),
                    _ => masquer_valeur(mot),
                });
                // La valeur supposée est peut-être un programme (`outil
                // --token > f mysql -pX`) : ses options se masquent aussi.
                pousser_programme(&mut segment, mot);
                continue;
            }
        }
        if let Some(m) = masquer_chaine_de_commande(mot, &segment, prose, profondeur) {
            remplacements[i] = Some(m);
            continue;
        }
        if let Some(m) = masquer_noms(mot, sortie) {
            remplacements[i] = Some(masquer_le_reste(&segment, mot, m));
            continue;
        }
        pousser_programme(&mut segment, mot);
        let curl = dans(&segment, &["curl"]);
        // Options longues : `--password=x`, `--password x`, `--user u:p`.
        if let Some(option) = brut.strip_prefix("--") {
            match option.split_once('=') {
                Some(("user" | "proxy-user", valeur)) if curl => {
                    if valeur.contains(':') {
                        remplacements[i] = Some(masquer_user_de_curl(mot, valeur));
                    }
                    continue;
                }
                Some((nom, valeur)) if nom_de_secret(nom) && !valeur.is_empty() => {
                    let pos = mot.find('=').map_or(0, |p| p + 1);
                    remplacements[i] =
                        Some(format!("{}{}", &mot[..pos], masquer_valeur(&mot[pos..])));
                    continue;
                }
                None if nom_de_secret(option) && !option_sans_valeur_secrete(option) => {
                    valeur_suivante = Some((false, false));
                    continue;
                }
                None if matches!(option, "user" | "proxy-user") && curl => {
                    valeur_suivante = Some((true, true));
                    continue;
                }
                _ => {}
            }
        }
        match option_courte_du_mot(&segment, mot).or_else(|| option_longue_a_un_tiret(mot)) {
            Some(Courte::Masquer(r)) => {
                remplacements[i] = Some(r);
                continue;
            }
            Some(Courte::ValeurSuivante(utilisateur_lisible, obligatoire)) => {
                valeur_suivante = Some((utilisateur_lisible, obligatoire));
                continue;
            }
            None => {}
        }
        if let Some(m) = masquer_entete(mot) {
            remplacements[i] = Some(m);
            continue;
        }
        if let Some(m) = masquer_url(mot) {
            remplacements[i] = Some(m);
        }
    }
    htpasswd.masquer(&textes, &mut remplacements);
    positions
        .into_iter()
        .zip(remplacements)
        .filter_map(|((d, f), r)| r.map(|r| (d, f, r)))
        .collect()
}

/// Les valeurs que leur nom désigne comme secrètes : corps JSON, puis
/// affectations. Dans une sortie, le JSON a son propre masquage
/// ([`crate::journal::doc::masquage`]), qui sait qu'il court sur des lignes.
fn masquer_noms(mot: &str, sortie: bool) -> Option<String> {
    match masquer_json(mot).filter(|_| !sortie) {
        Some(m) => Some(affectation_secrete(&m).unwrap_or(m)),
        None => affectation_secrete(mot),
    }
}

/// `-storepass SECRET` (`keytool`), `-passin SECRET` (`openssl`), `-Password
/// SECRET` ou `-Password:SECRET` (PowerShell) : une option longue à un seul
/// tiret. Se lit après [`option_courte_du_mot`], qui connaît les outils MySQL,
/// dont la valeur se colle à `-p`.
fn option_longue_a_un_tiret(mot: &str) -> Option<Courte> {
    let option = nu(mot).strip_prefix('-').filter(|o| !o.starts_with('-'))?;
    let fin = option
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_')))
        .unwrap_or(option.len());
    let (nom, reste) = option.split_at(fin);
    let bas = nom.to_ascii_lowercase();
    // `-PassThru`, `-passive` : pas des mots de passe.
    if !nom_de_secret(nom)
        || option_sans_valeur_secrete(nom)
        || bas.starts_with("passthru")
        || bas.starts_with("passiv")
    {
        return None;
    }
    match reste.chars().next() {
        None => Some(Courte::ValeurSuivante(false, false)),
        Some(':') if reste.len() > 1 => {
            let pos = mot.find(':').map_or(mot.len(), |p| p + 1);
            Some(Courte::Masquer(format!(
                "{}{}",
                &mot[..pos],
                masquer_valeur(&mot[pos..])
            )))
        }
        _ => None,
    }
}

/// Les valeurs des noms de secret d'un corps JSON passé en argument
/// (`curl -d '{"password":"…"}'`), masquées ; `None` s'il n'y en a pas.
///
/// Le guillemet du JSON s'écrit `"` dans une chaîne simple et `\"` dans une
/// chaîne double : la valeur se ferme par celui qui l'ouvre, non échappé. Une
/// valeur jamais refermée est masquée jusqu'au bout.
fn masquer_json(mot: &str) -> Option<String> {
    let mut sortie = String::new();
    let mut recopie = 0;
    for (deux_points, _) in mot.match_indices(':') {
        if deux_points < recopie {
            continue;
        }
        let avant = mot[..deux_points].trim_end();
        let Some(avant) = avant.strip_suffix('"') else {
            continue;
        };
        let avant = avant.strip_suffix('\\').unwrap_or(avant);
        let nom = avant.rsplit('"').next().unwrap_or_default();
        if !nom_de_secret(nom) || option_sans_valeur_secrete(nom) {
            continue;
        }
        let blancs = mot[deux_points + 1..].len() - mot[deux_points + 1..].trim_start().len();
        let debut = deux_points + 1 + blancs;
        let valeur = &mot[debut..];
        let (ouvre, fin) = if let Some(v) = valeur.strip_prefix("\\\"") {
            (2, fin_de_chaine_json(v, "\\\"").map(|f| f + 2))
        } else if let Some(v) = valeur.strip_prefix('"') {
            (1, fin_de_chaine_json(v, "\"").map(|f| f + 1))
        } else {
            let nue =
                valeur.find(|c: char| c.is_whitespace() || matches!(c, ',' | '}' | ']' | '\''));
            (0, nue)
        };
        let fin = fin.unwrap_or(valeur.len());
        if fin <= ouvre {
            continue; // une valeur vide
        }
        sortie.push_str(&mot[recopie..debut + ouvre]);
        sortie.push_str(MASQUE);
        recopie = debut + fin;
    }
    (recopie > 0).then(|| sortie + &mot[recopie..])
}

/// Où se ferme la chaîne JSON `texte`, ouverte par `guillemet` (`"` ou `\"`).
fn fin_de_chaine_json(texte: &str, guillemet: &str) -> Option<usize> {
    let octets = texte.as_bytes();
    let mut i = 0;
    while i < octets.len() {
        if texte.is_char_boundary(i) && texte[i..].starts_with(guillemet) {
            return Some(i);
        }
        // Une barre oblique inverse protège ce qui la suit : `\"` dans une
        // chaîne simple. Dans une chaîne double elle s'écrit `\\`, et ce qu'elle
        // protège prend deux octets (`\\\"`, `\\\\`) ou un seul (`\\n`). Un `"` nu y
        // ferme la chaîne du shell, que `\"` peut prolonger : on passe les deux.
        i += match octets[i] {
            b'\\' if guillemet.len() == 2 && octets.get(i + 1) == Some(&b'\\') => {
                if matches!(octets.get(i + 2), Some(b'\\' | b'"')) {
                    4
                } else {
                    3
                }
            }
            b'\\' => 2,
            _ => 1,
        };
    }
    None
}

/// Un mot dont une affectation est déjà masquée (`masque`) peut en cacher
/// une seconde ailleurs : `-pSECRET"NOM"=…` d'un client MySQL, `"Authorization:
/// …; token=…"`, `https://ada:SECRET@h/?token=…`.
fn masquer_le_reste(segment: &Segment, mot: &str, masque: String) -> String {
    if let Some(Courte::Masquer(r)) = option_courte_du_mot(segment, mot) {
        return r;
    }
    let m = masquer_entete(&masque).unwrap_or(masque);
    masquer_url(&m).unwrap_or(m)
}

/// `--user=ada:SECRET` de `curl` : l'utilisateur et le guillemet fermant
/// restent.
fn masquer_user_de_curl(mot: &str, valeur: &str) -> String {
    let user = valeur.split_once(':').map_or("", |(u, _)| u);
    let pos = mot.find('=').map_or(0, |p| p + 1);
    let q = if mot.ends_with(['"', '\'']) {
        &mot[mot.len() - 1..]
    } else {
        ""
    };
    format!("{}{user}:{MASQUE}{q}", &mot[..pos])
}

/// L'option courte secrète que porte `mot`, tel qu'il est écrit, puis tel que
/// le programme le reçoit (`mysql -"pX"`, `\-pX`).
fn option_courte_du_mot(segment: &Segment, mot: &str) -> Option<Courte> {
    let mysql = segment.contient(CLIENTS_MYSQL);
    let (sshpass, curl) = (segment.contient(&["sshpass"]), segment.contient(&["curl"]));
    let lire = |texte: &str| {
        option_du_programme(segment, texte).or_else(|| option_courte(texte, mysql, sshpass, curl))
    };
    lire(nu(mot)).or_else(|| {
        mot.contains(['"', '\'', '\\'])
            .then(|| valeur_shell(mot))
            .and_then(|v| lire(&v))
    })
}

/// Les clients dont une option courte porte le mot de passe, hors MySQL,
/// `sshpass` et `curl` : `docker login -p` (et `podman`, `nerdctl`) et
/// `redis-cli -a`. Rend l'option et les options courtes qui prennent une
/// valeur. Ailleurs, `-p` et `-a` veulent dire autre chose (`docker run -p
/// 80:80`, `ls -a`).
fn option_secrete_du_programme(segment: &Segment) -> Option<(char, &'static str)> {
    let a = |noms: &[&str]| segment.contient(noms);
    if a(&["docker", "podman", "nerdctl"]) && a(&["login"]) {
        Some(('p', "u"))
    } else if a(&["redis-cli", "valkey-cli", "keydb-cli"]) {
        Some(('a', "hpsunridD"))
    } else {
        None
    }
}

/// L'option secrète de [`option_secrete_du_programme`], seule (`-p`, la
/// valeur suit) ou collée (`-pSECRET`).
fn option_du_programme(segment: &Segment, brut: &str) -> Option<Courte> {
    let (cible, avec_valeur) = option_secrete_du_programme(segment)?;
    let pos = dans_le_groupe(brut, &[cible], avec_valeur)?;
    Some(if pos < brut.len() {
        Courte::Masquer(format!("{}{MASQUE}", &brut[..pos]))
    } else {
        Courte::ValeurSuivante(false, true)
    })
}

/// `htpasswd -b` (`-nb`, `-bB`…) prend le mot de passe en argument, par rang :
/// `fichier utilisateur MOT`, ou `utilisateur MOT` avec `-n`, et non le dernier
/// argument (`htpasswd -b f bob MOT > /dev/null`). Les redirections et leur
/// cible ne sont pas des arguments ; tout argument au-delà du rang du mot de
/// passe est masqué aussi (fermé par défaut).
#[derive(Default)]
struct Htpasswd {
    /// Une option du groupe porte `b`.
    lot: bool,
    /// Une option du groupe porte `n` : pas de fichier.
    sans_fichier: bool,
    /// Les arguments qui ne sont pas des options, dans l'ordre ; `None` tant
    /// que `htpasswd` n'est pas vu dans le segment.
    positionnels: Option<Vec<usize>>,
    /// Le mot suivant n'est pas un argument : la valeur de `-C` ou `-r`, ou
    /// la cible d'une redirection nue.
    sauter: bool,
}

impl Htpasswd {
    fn voir(&mut self, mot: &str, brut: &str, i: usize) {
        let Some(positionnels) = self.positionnels.as_mut() else {
            if brut.rsplit('/').next() == Some("htpasswd") {
                self.positionnels = Some(Vec::new());
            }
            return;
        };
        if std::mem::take(&mut self.sauter) {
            return;
        }
        if let Some(nue) = redirection(mot) {
            self.sauter = nue;
            return;
        }
        match brut.strip_prefix('-') {
            Some(g)
                if positionnels.is_empty()
                    && !g.is_empty()
                    && g.chars().all(|c| c.is_ascii_alphanumeric()) =>
            {
                self.lot |= g.contains('b');
                self.sans_fichier |= g.contains('n');
                // `-C 10`, `-r 1000` : la valeur suit, sauf collée (`-C10`).
                if let Some(p) = g.find(['C', 'r']) {
                    self.sauter = p + 1 == g.len();
                }
            }
            _ => positionnels.push(i),
        }
    }

    fn masquer(self, textes: &[&str], remplacements: &mut [Option<String>]) {
        let (true, Some(positionnels)) = (self.lot, self.positionnels) else {
            return;
        };
        let rang = if self.sans_fichier { 1 } else { 2 };
        for &d in positionnels.iter().skip(rang) {
            remplacements[d] = Some(masquer_valeur(textes[d]));
        }
    }
}

/// Ce qu'une option courte demande au masquage.
enum Courte {
    /// Le mot entier, secret masqué.
    Masquer(String),
    /// Le mot suivant est la valeur secrète ; `true` quand c'est un
    /// `utilisateur:motdepasse` dont l'utilisateur reste lisible. Le second
    /// booléen : la valeur est obligatoire, même si elle commence par `-`.
    ValeurSuivante(bool, bool),
}

/// Les options courtes de `curl` qui prennent une valeur : dans un groupe
/// (`-sko fichier`), ce qui suit l'une d'elles est sa valeur, pas d'autres
/// options.
const CURL_AVEC_VALEUR: &str = "AbcCdDeEFHKmoPQrtTuUwxXyYz";
/// Les options courtes des clients MySQL qui prennent une valeur.
const MYSQL_AVEC_VALEUR: &str = "DehOPSu";
/// Les options courtes de `sshpass` qui prennent une valeur.
const SSHPASS_AVEC_VALEUR: &str = "dfP";

/// Dans un groupe d'options courtes (`-su`, `-vpSECRET`), la position qui suit
/// la première des `cibles`, si aucune option à valeur ne la précède.
fn dans_le_groupe(brut: &str, cibles: &[char], avec_valeur: &str) -> Option<usize> {
    let groupe = brut.strip_prefix('-').filter(|g| !g.starts_with('-'))?;
    for (i, c) in groupe.char_indices() {
        if cibles.contains(&c) {
            return Some(1 + i + c.len_utf8());
        }
        if avec_valeur.contains(c) || !c.is_ascii_alphanumeric() {
            return None;
        }
    }
    None
}

/// Les options courtes qui portent un mot de passe, seules ou dans un groupe :
/// `-pSECRET` des clients MySQL (`-vpSECRET`), `sshpass -p SECRET` et
/// `-pSECRET`, `curl -u u:p`, `-uu:p`, `-su u:p` et `-U` (mandataire), formes
/// collées et groupées comprises. `-p` seul d'un client MySQL et `-uutilisateur`
/// sans `:` demandent le mot de passe à l'invite : rien à cacher.
fn option_courte(brut: &str, mysql: bool, sshpass: bool, curl: bool) -> Option<Courte> {
    if mysql {
        if let Some(pos) = dans_le_groupe(brut, &['p'], MYSQL_AVEC_VALEUR) {
            if pos < brut.len() {
                return Some(Courte::Masquer(format!("{}{MASQUE}", &brut[..pos])));
            }
        }
    }
    if sshpass {
        if let Some(pos) = dans_le_groupe(brut, &['p'], SSHPASS_AVEC_VALEUR) {
            return Some(if pos < brut.len() {
                Courte::Masquer(format!("{}{MASQUE}", &brut[..pos]))
            } else {
                Courte::ValeurSuivante(false, true)
            });
        }
    }
    if curl {
        if let Some(pos) = dans_le_groupe(brut, &['u', 'U'], CURL_AVEC_VALEUR) {
            if pos == brut.len() {
                return Some(Courte::ValeurSuivante(true, true));
            }
            if let Some((user, _)) = brut[pos..].split_once(':') {
                return Some(Courte::Masquer(format!("{}{user}:{MASQUE}", &brut[..pos])));
            }
        }
    }
    None
}

/// La commande avec ses mots remplacés, le reste (espaces, séparateurs) tel quel.
/// Une plage d'octets `[début, fin)` et ce qui la remplace.
type Plage = (usize, usize, String);

fn recoudre(commande: &str, plages: Vec<Plage>) -> String {
    let mut sortie = String::with_capacity(commande.len());
    let mut curseur = 0;
    for (debut, fin, r) in plages {
        sortie.push_str(&commande[curseur..debut]);
        sortie.push_str(&r);
        curseur = fin;
    }
    sortie.push_str(&commande[curseur..]);
    sortie
}

/// L'union de deux masquages de la même ligne : une plage que l'un masque
/// et l'autre non est masquée ; deux plages qui se chevauchent sans être
/// identiques deviennent un seul masque qui les couvre toutes deux (fermé par
/// défaut : on ne sait pas laquelle garde en clair ce que l'autre cache).
fn union_des_plages(a: Vec<Plage>, b: Vec<Plage>) -> Vec<Plage> {
    let mut toutes: Vec<Plage> = a.into_iter().chain(b).collect();
    toutes.sort_by_key(|p| (p.0, std::cmp::Reverse(p.1)));
    let mut fusion: Vec<Plage> = Vec::with_capacity(toutes.len());
    for p in toutes {
        match fusion.last_mut() {
            Some(d) if p.0 < d.1 => {
                if (p.0, p.1, &p.2) != (d.0, d.1, &d.2) {
                    d.1 = d.1.max(p.1);
                    MASQUE.clone_into(&mut d.2);
                }
            }
            _ => fusion.push(p),
        }
    }
    fusion
}

#[cfg(test)]
#[path = "tests_lib/tests_journal_commandes.rs"]
mod tests;
