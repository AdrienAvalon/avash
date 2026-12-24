//! Import de sessions depuis `PuTTY` et `MobaXterm`.
//!
//! Les deux formats sont lisibles :
//!
//! - **`PuTTY`** range une session par fichier `clé=valeur` dans
//!   `~/.putty/sessions/` (nom de fichier encodé en `%XX`), ou par clé de
//!   registre sous `HKCU\Software\SimonTatham\PuTTY\Sessions` sous Windows,
//!   avec les mêmes noms de valeurs (`HostName`, `PortNumber`, `UserName`,
//!   `PublicKeyFile`, `Protocol`).
//! - **`MobaXterm`** garde tout dans `MobaXterm.ini`, sections `[Bookmarks]` et
//!   `[Bookmarks_N]` (dossier dans `SubRep`), une ligne par session :
//!   `Nom=#109#0%hôte%port%utilisateur%…` pour SSH ; le champ 14 porte la clé
//!   privée. Les autres types (`#91` RDP, `#98` telnet) sont comptés, pas
//!   repris.
//!
//! Rien ici n'écrit : on rend des candidats, l'interface les montre, et
//! `append_host` fait le reste. Les clés `.ppk` ne sont pas reprises (OpenSSH
//! ne les lit pas), et le candidat le dit.

use crate::SshHost;
use std::path::{Path, PathBuf};

/// D'où vient une session importable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Putty,
    MobaXterm,
}

/// Une session lue chez un autre outil, prête à être proposée.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SessionImportee {
    pub source: Source,
    /// Le nom tel que l'outil d'origine l'affiche.
    pub nom_origine: String,
    pub host: SshHost,
    /// Clé `PuTTY` (`.ppk`) attachée à la session : convertible avec `puttygen`
    /// au moment d'écrire, si l'outil est présent.
    #[serde(default)]
    pub ppk: Option<String>,
    /// Ce qui n'a pas pu être repris (clé `.ppk`, mandataire…), en clair.
    #[serde(default)]
    pub remarques: Vec<String>,
}

/// Un bureau RDP lu chez un autre outil (`MobaXterm`), prêt à être proposé.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BureauImporte {
    pub source: Source,
    pub nom_origine: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    #[serde(default)]
    pub folder: String,
}

/// Bilan d'une lecture : les sessions reprises, et ce qui a été laissé.
#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct Lecture {
    pub sessions: Vec<SessionImportee>,
    /// Bureaux RDP (`MobaXterm` `#91`).
    pub bureaux: Vec<BureauImporte>,
    /// Sessions d'un autre protocole (telnet, série…), non reprises.
    pub ignorees: usize,
}

// ---------- Alias ----------

/// Transforme un nom de session en alias acceptable pour `~/.ssh/config` :
/// pas d'espace, de joker ni de saut de ligne. Les espaces deviennent des
/// tirets, le reste des caractères interdits est retiré.
#[must_use]
pub fn alias_depuis_nom(nom: &str) -> String {
    let mut alias = String::new();
    for c in nom.trim().chars() {
        match c {
            c if c.is_whitespace() => alias.push('-'),
            '*' | '?' | '!' | '\n' | '\r' | '\0' | '"' | '\'' | '\\' => {}
            c => alias.push(c),
        }
    }
    // Deux tirets à la suite ne disent rien de plus qu'un seul.
    while alias.contains("--") {
        alias = alias.replace("--", "-");
    }
    alias.trim_matches('-').to_string()
}

/// Un alias qui n'entre en collision avec aucun de ceux déjà pris : le nom
/// tel quel, sinon `nom-2`, `nom-3`…
#[must_use]
pub fn alias_libre(base: &str, pris: &[String]) -> String {
    let base = if base.is_empty() { "importe" } else { base };
    // Sans tenir compte de la casse, comme `append_host` (`alias_deja_declare`) :
    // `prod` à côté de `Prod` serait refusé à l'écriture au lieu d'être renommé.
    let libre = |candidat: &str| !pris.iter().any(|p| p.eq_ignore_ascii_case(candidat));
    if libre(base) {
        return base.to_string();
    }
    // Pour n alias pris, `nom-2` … `nom-(n+2)` font n+1 candidats distincts :
    // l'un au moins est libre, la boucle s'arrête toujours. Écrit ainsi plutôt
    // qu'un `find(…).expect(…)` sur un intervalle fini (lint `unwrap_used`).
    let mut n: usize = 2;
    loop {
        let candidat = format!("{base}-{n}");
        if libre(&candidat) {
            return candidat;
        }
        n += 1;
    }
}

/// Rend la clé à écrire dans `IdentityFile`, ou `None` si c'est une `.ppk` :
/// celle-ci est rendue à part, pour conversion.
fn clé_reprise(
    chemin: &str,
    remarques: &mut Vec<String>,
    ppk: &mut Option<String>,
) -> Option<String> {
    let chemin = chemin.trim();
    if chemin.is_empty() {
        return None;
    }
    if chemin.to_ascii_lowercase().ends_with(".ppk") {
        remarques.push(remarque_ppk(chemin, puttygen_disponible(), cfg!(windows)));
        *ppk = Some(chemin.to_string());
        return None;
    }
    Some(chemin.to_string())
}

/// La remarque à porter pour une clé `.ppk`, selon qu'on saura la convertir et
/// la plateforme. Isolée en fonction pure pour être vérifiable partout.
///
/// Sous Windows, `puttygen_disponible()` rend `false` sans sonder (voir plus
/// bas), mais le MSI a posé `PuTTYgen` en version graphique : la remarque
/// renvoie vers la conversion manuelle, pas vers une installation.
fn remarque_ppk(chemin: &str, convertible: bool, sur_windows: bool) -> String {
    if convertible {
        format!("Clé PuTTY ({chemin}) : sera convertie au format OpenSSH avec puttygen à l'import.")
    } else if sur_windows {
        format!(
            "Clé PuTTY non reprise ({chemin}) : OpenSSH ne lit pas le format .ppk ; convertissez-la avec PuTTYgen (Conversions → Export OpenSSH key) puis renseignez-la."
        )
    } else {
        format!(
            "Clé PuTTY non reprise ({chemin}) : OpenSSH ne lit pas le format .ppk ; installez puttygen pour la convertir à l'import."
        )
    }
}

/// `puttygen` est-il utilisable pour convertir une `.ppk` en clé `OpenSSH` ?
///
/// Sous Windows, le MSI `PuTTY` ne pose sur le PATH que `puttygen.exe`,
/// sous-système graphique (`WinMain`) : `puttygen --version` y ouvrirait une
/// boîte de dialogue modale par session `.ppk`. On ne sonde donc pas et on rend
/// `false` (l'interface renvoie vers la conversion manuelle de `PuTTYgen`). Sous
/// Unix, on sonde `puttygen --version` une seule fois par exécution (mémoïsé).
#[must_use]
pub fn puttygen_disponible() -> bool {
    #[cfg(windows)]
    {
        false
    }
    #[cfg(not(windows))]
    {
        static DISPO: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *DISPO.get_or_init(|| {
            std::process::Command::new("puttygen")
                .arg("--version")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
    }
}

/// Un chemin qu'un outil externe ne peut pas lire comme une option : un chemin
/// relatif reçoit `./` en tête (`-x.ppk` devient `./-x.ppk`). `puttygen` ne
/// connaît pas `--` (il le refuse comme une option inconnue) : c'est la seule
/// protection sûre.
fn chemin_non_option(chemin: &Path) -> PathBuf {
    if chemin.is_absolute() || chemin.starts_with(".") {
        chemin.to_path_buf()
    } else {
        Path::new(".").join(chemin)
    }
}

/// Convertit une clé `PuTTY` en clé privée OpenSSH, écrite en 0600 dans `dir`
/// sous le nom de la `.ppk` sans son extension (`cle.ppk` → `cle`). Refuse
/// d'écraser une clé existante. Une `.ppk` protégée par phrase de passe ne se
/// convertit pas ainsi, et échoue aussitôt avec un message qui le dit.
pub fn convertir_ppk(ppk: &Path, dir: &Path) -> anyhow::Result<PathBuf> {
    use anyhow::Context as _;
    let tige = ppk
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .context("nom de clé illisible")?;
    std::fs::create_dir_all(dir).with_context(|| format!("création de {}", dir.display()))?;
    let dest = dir.join(tige);
    // `symlink_metadata` plutôt qu'`exists` : `puttygen` écrirait la clé à travers
    // un lien pendant posé sous ce nom, hors de `dir`.
    if std::fs::symlink_metadata(&dest).is_ok() {
        anyhow::bail!("{} existe déjà : la clé n'est pas écrasée", dest.display());
    }
    // `puttygen` lit la phrase de passe sur le terminal de contrôle, pas sur
    // son entrée standard : lancé d'un terminal, l'import bloquerait sur
    // « Enter passphrase to load key ». Une phrase de passe lue dans un fichier
    // vide vaut « aucune » : une clé en clair se convertit, une clé protégée
    // échoue aussitôt (« wrong passphrase »), quel que soit le mode de lancement.
    let vide = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut cmd = std::process::Command::new("puttygen");
    cmd.arg(chemin_non_option(ppk))
        .args(["--old-passphrase", vide])
        .args(["-O", "private-openssh", "-o"])
        .arg(chemin_non_option(&dest))
        .stdin(std::process::Stdio::null());
    // Ceinture Windows, comme le sidecar RDP (rdp.rs) : si ce chemin y était
    // atteint, ne pas laisser `puttygen` ouvrir une fenêtre.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let sortie = cmd.output().context("lancement de puttygen")?;
    if !sortie.status.success() {
        let erreur = String::from_utf8_lossy(&sortie.stderr);
        if erreur.contains("passphrase") {
            anyhow::bail!(
                "{} est protégée par une phrase de passe : convertissez-la à la main \
                 (`puttygen {} -O private-openssh -o <clé>`, ou PuTTYgen), puis \
                 désignez la clé OpenSSH obtenue.",
                ppk.display(),
                ppk.display()
            );
        }
        anyhow::bail!("puttygen a refusé {} : {}", ppk.display(), erreur.trim());
    }
    // Bretelles : ne jamais rendre une clé « convertie » si le fichier n'a pas
    // été écrit, quel que soit le code de sortie.
    if !dest.exists() {
        anyhow::bail!("puttygen n'a produit aucune clé pour {}", ppk.display());
    }
    crate::restreindre_au_proprietaire(&dest);
    Ok(dest)
}

// ---------- PuTTY ----------

/// Reconstitue les octets d'un nom de session `PuTTY` échappé en `%XX`
/// (`prod%20web` → `prod web`). Le choix de l'encodage pour les relire diffère
/// selon la source (fichier Unix en UTF-8, registre Windows en page ANSI),
/// d'où cette partie commune isolée.
///
/// Travaille octet par octet : découper la chaîne à `i + 1..i + 3` paniquerait
/// sur un `%` suivi d'un caractère multi-octets (`x%é`). Seuls deux chiffres
/// hexadécimaux forment une séquence (`u8::from_str_radix` accepte `%+2`).
fn octets_depuis_nom_putty(nom: &str) -> Vec<u8> {
    let chiffre = |b: u8| {
        char::from(b)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    };
    let octets = nom.as_bytes();
    let mut out = Vec::with_capacity(octets.len());
    let mut i = 0;
    while i < octets.len() {
        if octets[i] == b'%' && i + 2 < octets.len() {
            if let (Some(h), Some(l)) = (chiffre(octets[i + 1]), chiffre(octets[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(octets[i]);
        i += 1;
    }
    out
}

/// Décode un nom de fichier de session `PuTTY` (`prod%20web` → `prod web`).
///
/// Pour `~/.putty/sessions` : `PuTTY` sous Unix échappe des octets UTF-8
/// (`café` → `caf%C3%A9`), qu'on relit donc en UTF-8. Le registre Windows
/// suit une autre convention (voir `decoder_nom_putty_windows`).
#[must_use]
pub fn decoder_nom_putty(nom: &str) -> String {
    String::from_utf8_lossy(&octets_depuis_nom_putty(nom)).into_owned()
}

/// Décode un nom de session `PuTTY` lu dans le registre Windows.
///
/// Le `mungestr` de `PuTTY` échappe les octets > 0x7E des noms dans la page ANSI
/// courante (`CP_ACP`), pas en UTF-8 : en locale française, `café` devient
/// `caf%E9` (0xE9 = « é » en CP1252), que l'UTF-8 relirait `caf\u{FFFD}`. On
/// décode donc avec `MultiByteToWideChar(CP_ACP)`. Hors Windows, repli UTF-8 (le
/// registre n'y est pas lu ; `parse_reg_query` rejette tout alias mojibaké).
#[must_use]
pub fn decoder_nom_putty_windows(nom: &str) -> String {
    let octets = octets_depuis_nom_putty(nom);
    #[cfg(windows)]
    {
        page_de_code::decoder(&octets, page_de_code::CP_ACP)
    }
    #[cfg(not(windows))]
    {
        String::from_utf8_lossy(&octets).into_owned()
    }
}

/// FFI minimale vers `MultiByteToWideChar` (kernel32), sans nouvelle
/// dépendance : convertir des octets d'une page de code Windows en UTF-16.
///
/// `reg query` écrit dans la page de code OEM de la console (850 en locale
/// française), pas en UTF-8, et `mungestr` échappe les noms dans la page ANSI.
/// Deux pages distinctes sont donc en jeu, d'où le paramètre.
#[cfg(windows)]
mod page_de_code {
    /// Page ANSI courante : noms de session échappés par `mungestr`.
    pub const CP_ACP: u32 = 0;
    /// Page OEM de la console : sortie de `reg query`.
    pub const CP_OEMCP: u32 = 1;

    #[link(name = "kernel32")]
    extern "system" {
        fn MultiByteToWideChar(
            code_page: u32,
            flags: u32,
            octets: *const u8,
            n_octets: i32,
            large: *mut u16,
            n_large: i32,
        ) -> i32;
    }

    /// Décode `octets` selon `page`. En cas d'échec de l'API (octet invalide,
    /// entrée vide), repli sur un décodage UTF-8 permissif plutôt que de perdre
    /// la donnée.
    #[must_use]
    pub fn decoder(octets: &[u8], page: u32) -> String {
        let Ok(n) = i32::try_from(octets.len()) else {
            return String::from_utf8_lossy(octets).into_owned();
        };
        if n == 0 {
            return String::new();
        }
        // Premier appel : longueur nécessaire en unités UTF-16.
        // SAFETY: octets est une tranche valide de n octets (n vérifié non nul
        // et représentable en i32 juste au-dessus) ; avec un tampon NULL et une
        // capacité 0, l'API ne fait que compter et n'écrit rien.
        let besoin =
            unsafe { MultiByteToWideChar(page, 0, octets.as_ptr(), n, std::ptr::null_mut(), 0) };
        let Ok(besoin) = usize::try_from(besoin) else {
            return String::from_utf8_lossy(octets).into_owned();
        };
        if besoin == 0 {
            return String::from_utf8_lossy(octets).into_owned();
        }
        let mut tampon = vec![0u16; besoin];
        let Ok(cap) = i32::try_from(besoin) else {
            return String::from_utf8_lossy(octets).into_owned();
        };
        // SAFETY: même entrée et mêmes drapeaux que l'appel de comptage, donc
        // même besoin ; tampon contient exactement cap == besoin unités u16
        // initialisées, et l'API n'écrit jamais au-delà de cap (d'où la
        // troncature à `ecrits`, toujours <= cap).
        let ecrits =
            unsafe { MultiByteToWideChar(page, 0, octets.as_ptr(), n, tampon.as_mut_ptr(), cap) };
        match usize::try_from(ecrits) {
            Ok(ecrits) if ecrits != 0 => {
                tampon.truncate(ecrits);
                String::from_utf16_lossy(&tampon)
            }
            _ => String::from_utf8_lossy(octets).into_owned(),
        }
    }
}

/// Lit une session `PuTTY` depuis ses paires `clé=valeur` (fichier
/// `~/.putty/sessions/<nom>`). Rend `None` si ce n'est pas une session SSH ou
/// si l'hôte manque.
#[must_use]
pub fn parse_putty_session(nom: &str, contenu: &str) -> Option<SessionImportee> {
    let paires = contenu.lines().filter_map(|l| {
        let (k, v) = l.split_once('=')?;
        Some((k.trim(), v.trim()))
    });
    session_putty_depuis(nom, paires)
}

/// Le cœur commun aux deux supports (fichier, registre).
fn session_putty_depuis<'a>(
    nom: &str,
    paires: impl Iterator<Item = (&'a str, &'a str)>,
) -> Option<SessionImportee> {
    let mut hostname = None;
    let mut port = None;
    let mut user = None;
    let mut cle = None;
    let mut protocole = None;
    let mut mandataire = None;
    for (k, v) in paires {
        match k {
            "HostName" => hostname = Some(v.to_string()),
            "PortNumber" => port = v.parse::<u16>().ok().filter(|p| *p != 0),
            "UserName" => user = Some(v.to_string()),
            "PublicKeyFile" => cle = Some(v.to_string()),
            "Protocol" => protocole = Some(v.to_ascii_lowercase()),
            "ProxyMethod" => mandataire = v.parse::<u32>().ok(),
            _ => {}
        }
    }
    // « Default Settings » n'est pas une session ; un protocole autre que SSH
    // ne nous concerne pas.
    if nom == "Default Settings" || protocole.as_deref().is_some_and(|p| p != "ssh") {
        return None;
    }
    let hostname = hostname.filter(|h| !h.is_empty())?;
    let mut remarques = Vec::new();
    // PuTTY accepte `user@hôte` dans le champ hôte.
    let (user, hostname) = match hostname.split_once('@') {
        Some((u, h)) if user.as_deref().is_none_or(str::is_empty) => {
            (Some(u.to_string()).filter(|u| !u.is_empty()), h.to_string())
        }
        _ => (user, hostname),
    };
    // « alice@ » : un utilisateur sans hôte n'est pas une session.
    if hostname.is_empty() {
        return None;
    }
    if mandataire.is_some_and(|m| m != 0) {
        remarques.push("Mandataire PuTTY non repris : à traduire en ProxyJump à la main.".into());
    }
    // Un nom qui ne laisse aucun alias (vide, blancs, « %20 » seul dans le
    // registre) ne peut pas devenir une entrée de ~/.ssh/config.
    let alias = alias_depuis_nom(nom);
    if alias.is_empty() {
        return None;
    }
    let mut ppk = None;
    let identity_file = cle.and_then(|c| clé_reprise(&c, &mut remarques, &mut ppk));
    Some(SessionImportee {
        source: Source::Putty,
        nom_origine: nom.to_string(),
        host: SshHost {
            alias,
            hostname: Some(hostname),
            user: user.filter(|u| !u.is_empty()),
            port: port.filter(|p| *p != 0),
            identity_file,
            ..SshHost::default()
        },
        ppk,
        remarques,
    })
}

/// Taille maximale d'un fichier de sessions lu à l'import. Un `MobaXterm.ini`
/// de plusieurs milliers de sessions pèse quelques centaines de Kio.
const TAILLE_IMPORT_MAX: u64 = 16 * 1024 * 1024;

/// Lit un fichier d'import : fichier ordinaire seulement (un tube nommé
/// bloquerait l'analyse sans fin), et borné à [`TAILLE_IMPORT_MAX`].
fn lire_borne(chemin: &std::path::Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let infos = std::fs::metadata(chemin)?;
    if !infos.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{} n'est pas un fichier ordinaire", chemin.display()),
        ));
    }
    if infos.len() > TAILLE_IMPORT_MAX {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "{} dépasse {} Mio : ce n'est pas un fichier de sessions",
                chemin.display(),
                TAILLE_IMPORT_MAX / (1024 * 1024)
            ),
        ));
    }
    let mut octets = Vec::new();
    std::fs::File::open(chemin)?
        .take(TAILLE_IMPORT_MAX + 1)
        .read_to_end(&mut octets)?;
    Ok(octets)
}

/// Toutes les sessions d'un répertoire `~/.putty/sessions`.
#[must_use]
pub fn putty_sessions_dans(dir: &Path) -> Lecture {
    let mut lecture = Lecture::default();
    let Ok(entrees) = std::fs::read_dir(dir) else {
        return lecture;
    };
    let mut fichiers: Vec<_> = entrees.flatten().map(|e| e.path()).collect();
    fichiers.sort();
    for chemin in fichiers {
        // Un nom de fichier hors UTF-8 ne donne pas d'alias sûr : la session
        // est comptée, pas sautée en silence.
        let Some(nom) = chemin.file_name().and_then(|n| n.to_str()) else {
            lecture.ignorees += 1;
            continue;
        };
        // Un fichier venu de Windows peut être en page CP1252 : même décodage
        // que `MobaXterm.ini` (UTF-8, sinon page ANSI sous Windows, permissif
        // ailleurs). Un fichier illisible compte comme ignoré.
        let Ok(octets) = lire_borne(&chemin) else {
            lecture.ignorees += 1;
            continue;
        };
        let contenu = texte_mobaxterm(&octets);
        let nom = decoder_nom_putty(nom);
        match parse_putty_session(&nom, &contenu) {
            // Un champ repris dans `~/.ssh/config` qui n'a pas pu être décodé
            // (U+FFFD du décodage permissif) donnerait un hôte, un compte ou
            // une clé faux : la session est comptée, pas importée, comme une
            // session mal décodée du registre (`parse_reg_query`).
            Some(s) if session_mal_decodee(&s) => lecture.ignorees += 1,
            Some(s) => lecture.sessions.push(s),
            None if nom != "Default Settings" => lecture.ignorees += 1,
            None => {}
        }
    }
    lecture
}

/// Une session dont un champ repris porte un caractère de remplacement.
fn session_mal_decodee(s: &SessionImportee) -> bool {
    let h = &s.host;
    [
        Some(h.alias.as_str()),
        h.hostname.as_deref(),
        h.user.as_deref(),
        h.identity_file.as_deref(),
        // Le chemin d'une clé `.ppk` aussi : la conversion viserait un fichier
        // qui n'existe pas.
        s.ppk.as_deref(),
    ]
    .into_iter()
    .flatten()
    .any(|champ| champ.contains('\u{fffd}'))
}

/// Emplacement des sessions `PuTTY` sous Unix.
#[must_use]
pub fn repertoire_putty() -> Option<std::path::PathBuf> {
    crate::repertoire_personnel().map(|h| h.join(".putty").join("sessions"))
}

/// Lit la sortie de `reg query HKCU\Software\SimonTatham\PuTTY\Sessions /s`,
/// telle que Windows l'imprime : une ligne par clé, puis ses valeurs
/// indentées (`Nom    REG_SZ    valeur`, `REG_DWORD` en hexadécimal).
#[must_use]
pub fn parse_reg_query(sortie: &str) -> Lecture {
    let mut lecture = Lecture::default();
    let mut courante: Option<(String, Vec<(String, String)>)> = None;
    let clore = |courante: &mut Option<(String, Vec<(String, String)>)>, lecture: &mut Lecture| {
        if let Some((nom, paires)) = courante.take() {
            let paires: Vec<(&str, &str)> = paires
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            match session_putty_depuis(&nom, paires.into_iter()) {
                // Filet : si le décodage d'un nom (page ANSI) ou d'une valeur
                // (page OEM) a échoué, ignorer la session plutôt qu'écrire un
                // alias, un hôte, un compte ou une clé mojibakés dans
                // ~/.ssh/config (même règle que `putty_sessions_dans`).
                Some(s) if session_mal_decodee(&s) => lecture.ignorees += 1,
                Some(s) => lecture.sessions.push(s),
                None if nom != "Default Settings" => lecture.ignorees += 1,
                None => {}
            }
        }
    };
    for ligne in sortie.lines() {
        if ligne.is_empty() {
            continue;
        }
        if !ligne.starts_with(' ') {
            clore(&mut courante, &mut lecture);
            // La clé racine elle-même n'a pas de nom de session.
            let Some((_, nom)) = ligne.rsplit_once("\\Sessions\\") else {
                continue;
            };
            courante = Some((decoder_nom_putty_windows(nom.trim()), Vec::new()));
            continue;
        }
        let Some((_, paires)) = courante.as_mut() else {
            continue;
        };
        let champs: Vec<&str> = ligne.trim().splitn(3, "    ").collect();
        if champs.len() < 3 {
            continue;
        }
        let (nom, kind, valeur) = (champs[0].trim(), champs[1].trim(), champs[2].trim());
        let valeur = if kind == "REG_DWORD" {
            u32::from_str_radix(valeur.trim_start_matches("0x"), 16)
                .map_or_default(|v| v.to_string())
        } else {
            valeur.to_string()
        };
        paires.push((nom.to_string(), valeur));
    }
    clore(&mut courante, &mut lecture);
    lecture
}

/// Les sessions `PuTTY` du registre Windows, par `reg query`.
#[cfg(windows)]
#[must_use]
pub fn putty_sessions_registre() -> Lecture {
    // Par son chemin dans System32 et sans console (voir `systeme_windows`).
    let sortie = crate::systeme_windows::commande("reg")
        .args(["query", r"HKCU\Software\SimonTatham\PuTTY\Sessions", "/s"])
        .stdin(std::process::Stdio::null())
        .output();
    match sortie {
        // `reg query` écrit dans la page de code OEM de la console, pas en
        // UTF-8 : relue en UTF-8, tout octet non ASCII d'une valeur
        // (`PublicKeyFile=C:\Users\alice\clé.ppk`, `UserName`) deviendrait
        // U+FFFD, et la conversion de clé viserait un chemin inexistant.
        Ok(o) if o.status.success() => {
            parse_reg_query(&page_de_code::decoder(&o.stdout, page_de_code::CP_OEMCP))
        }
        _ => Lecture::default(),
    }
}

// ---------- MobaXterm ----------

/// Le chemin d'une clé tel que `MobaXterm` l'écrit : `_CurrentDrive_` pour le
/// lecteur d'où il tourne, antislashs Windows.
///
/// `MobaXterm` portable tourne souvent d'une clé USB ou d'un `D:` : le lecteur
/// est celui du fichier lu (voir [`lecteur_de`]), pas `C` en dur.
fn chemin_moba(brut: &str, lecteur: &str) -> String {
    brut.replace("_CurrentDrive_", lecteur).trim().to_string()
}

/// La lettre du lecteur d'un chemin Windows (`D:\Outils\MobaXterm.ini` donne
/// `D`), `C` à défaut. Lue dans le texte du chemin pour être testée partout.
#[must_use]
pub fn lecteur_de(chemin: &std::path::Path) -> String {
    let texte = chemin.to_string_lossy();
    let texte = texte.strip_prefix(r"\\?\").unwrap_or(&texte);
    let mut car = texte.chars();
    match (car.next(), car.next()) {
        (Some(l), Some(':')) if l.is_ascii_alphabetic() => l.to_ascii_uppercase().to_string(),
        _ => "C".to_owned(),
    }
}

/// Le texte d'un fichier `MobaXterm` : UTF-8 s'il l'est (marque d'ordre
/// retirée), sinon la page ANSI du système sous Windows.
///
/// Un fichier écrit dans la page ANSI ne doit pas être ignoré au premier nom de
/// session accentué. Hors Windows, aucune page ANSI n'a de sens : décodage
/// UTF-8 permissif, qui garde les sessions et remplace l'octet en cause.
#[must_use]
pub fn texte_mobaxterm(octets: &[u8]) -> String {
    let octets = octets.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(octets);
    match std::str::from_utf8(octets) {
        Ok(t) => t.to_owned(),
        #[cfg(windows)]
        Err(_) => page_de_code::decoder(octets, page_de_code::CP_ACP),
        #[cfg(not(windows))]
        Err(_) => String::from_utf8_lossy(octets).into_owned(),
    }
}

/// Lit un `MobaXterm.ini` ou un export `.mxtsessions` sur le disque : texte
/// décodé par [`texte_mobaxterm`], lecteur courant déduit de son chemin.
///
/// # Errors
/// Si le fichier ne se lit pas.
pub fn lire_mobaxterm(chemin: &std::path::Path) -> std::io::Result<Lecture> {
    let octets = lire_borne(chemin)?;
    Ok(parse_mobaxterm_ini_sur(
        &texte_mobaxterm(&octets),
        &lecteur_de(chemin),
    ))
}

/// Bureau RDP `MobaXterm` (`#91#`) : hôte, port, utilisateur aux mêmes places
/// que pour une session SSH.
fn bureau_moba(nom: &str, hostname: &str, champs: &[&str], dossier: &str) -> BureauImporte {
    BureauImporte {
        source: Source::MobaXterm,
        nom_origine: nom.to_string(),
        name: nom.to_string(),
        host: hostname.to_string(),
        port: champs
            .get(2)
            .and_then(|p| p.trim().parse::<u16>().ok())
            .filter(|p| *p != 0)
            .unwrap_or(3389),
        user: champs.get(3).map_or_default(|s| s.trim()).to_string(),
        folder: dossier.to_string(),
    }
}

/// Lit un `MobaXterm.ini` (ou un export `.mxtsessions`, même forme), le
/// lecteur courant de `MobaXterm` étant `C`.
#[must_use]
pub fn parse_mobaxterm_ini(contenu: &str) -> Lecture {
    parse_mobaxterm_ini_sur(contenu, "C")
}

/// [`parse_mobaxterm_ini`], `_CurrentDrive_` valant `lecteur`.
#[must_use]
pub fn parse_mobaxterm_ini_sur(contenu: &str, lecteur: &str) -> Lecture {
    let mut lecture = Lecture::default();
    let mut dans_signets = false;
    let mut dossier = String::new();
    for ligne in contenu.lines() {
        let ligne = ligne.trim_end_matches('\r');
        if let Some(section) = ligne.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            dans_signets = section == "Bookmarks" || section.starts_with("Bookmarks_");
            dossier.clear();
            continue;
        }
        if !dans_signets || ligne.trim().is_empty() {
            continue;
        }
        let Some((nom, valeur)) = ligne.split_once('=') else {
            continue;
        };
        match nom {
            "SubRep" => dossier = crate::folders::normalize(&valeur.replace('\\', "/")),
            "ImgNum" => {}
            _ => {
                let Some(reste) = valeur.strip_prefix('#') else {
                    continue;
                };
                let Some((type_session, champs)) = reste.split_once('#') else {
                    continue;
                };
                let champs: Vec<&str> = champs.split('#').next().unwrap_or("").split('%').collect();
                let hostname = champs.get(1).map_or_default(|s| s.trim());
                if hostname.is_empty() {
                    lecture.ignorees += 1;
                    continue;
                }
                let nom = nom.trim();
                // Un nom vide, ou qui ne laisse aucun alias, ne peut devenir ni
                // une entrée de ~/.ssh/config ni un bureau.
                if nom.is_empty() || alias_depuis_nom(nom).is_empty() {
                    lecture.ignorees += 1;
                    continue;
                }
                if type_session == "91" {
                    let bureau = bureau_moba(nom, hostname, &champs, &dossier);
                    // Même règle que pour les sessions : un champ mal décodé
                    // donnerait un bureau, un compte ou un dossier faux.
                    if [&bureau.name, &bureau.host, &bureau.user, &bureau.folder]
                        .iter()
                        .any(|c| c.contains('\u{fffd}'))
                    {
                        lecture.ignorees += 1;
                    } else {
                        lecture.bureaux.push(bureau);
                    }
                    continue;
                }
                if type_session != "109" {
                    lecture.ignorees += 1;
                    continue;
                }
                let mut remarques = Vec::new();
                let mut ppk = None;
                let identity_file = champs
                    .get(14)
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| chemin_moba(s, lecteur))
                    .and_then(|c| clé_reprise(&c, &mut remarques, &mut ppk));
                if champs
                    .get(19)
                    .is_some_and(|p| p.trim() != "0" && !p.trim().is_empty())
                {
                    remarques.push(
                        "Mandataire MobaXterm non repris : à traduire en ProxyJump à la main."
                            .into(),
                    );
                }
                let session = SessionImportee {
                    source: Source::MobaXterm,
                    nom_origine: nom.to_string(),
                    host: SshHost {
                        alias: alias_depuis_nom(nom),
                        hostname: Some(hostname.to_string()),
                        user: champs
                            .get(3)
                            .map(|s| s.trim())
                            .filter(|s| !s.is_empty())
                            .map(str::to_string),
                        port: champs
                            .get(2)
                            .and_then(|p| p.trim().parse::<u16>().ok())
                            .filter(|p| *p != 0),
                        identity_file,
                        folder: dossier.clone(),
                        ..SshHost::default()
                    },
                    ppk,
                    remarques,
                };
                // Hors Windows, un fichier en page ANSI se décode avec des
                // U+FFFD : la session est comptée, pas importée, comme pour
                // `PuTTY` (`session_mal_decodee`).
                if session_mal_decodee(&session) || session.host.folder.contains('\u{fffd}') {
                    lecture.ignorees += 1;
                } else {
                    lecture.sessions.push(session);
                }
            }
        }
    }
    lecture
}

/// Emplacements habituels de `MobaXterm.ini` (Windows) ; sous Unix, l'outil
/// n'existe pas et le fichier est à désigner.
#[must_use]
pub fn chemins_mobaxterm() -> Vec<std::path::PathBuf> {
    let mut v = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        v.push(
            std::path::PathBuf::from(appdata)
                .join("MobaXterm")
                .join("MobaXterm.ini"),
        );
    }
    if let Some(docs) = dirs::document_dir() {
        v.push(docs.join("MobaXterm").join("MobaXterm.ini"));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_nom_de_session_devient_un_alias_sur() {
        assert_eq!(alias_depuis_nom("prod web"), "prod-web");
        assert_eq!(alias_depuis_nom("  serveur  *test?  "), "serveur-test");
        assert_eq!(
            alias_depuis_nom("a\nb"),
            "a-b",
            "un saut de ligne vaut un espace"
        );
        assert_eq!(
            alias_libre("prod", &["prod".into(), "prod-2".into()]),
            "prod-3"
        );
        assert_eq!(alias_libre("", &[]), "importe");
    }

    #[test]
    fn le_nom_de_fichier_putty_est_decode() {
        assert_eq!(decoder_nom_putty("prod%20web"), "prod web");
        assert_eq!(decoder_nom_putty("Default%20Settings"), "Default Settings");
        assert_eq!(
            decoder_nom_putty("100%"),
            "100%",
            "un % isolé reste tel quel"
        );
        assert_eq!(decoder_nom_putty("caf%C3%A9"), "café");
        // Un « % » suivi d'un caractère multi-octets ne doit pas faire
        // paniquer le découpage de chaîne.
        assert_eq!(decoder_nom_putty("x%é"), "x%é");
        assert_eq!(decoder_nom_putty("x%éy"), "x%éy");
        assert_eq!(decoder_nom_putty("%\u{fffd}\u{fffd}"), "%\u{fffd}\u{fffd}");
        // Deux chiffres hexadécimaux, rien d'autre : « %+2 » n'est pas 0x02.
        assert_eq!(decoder_nom_putty("a%+2"), "a%+2");
        assert_eq!(decoder_nom_putty("fin%2"), "fin%2");
    }

    /// Sous Windows, `mungestr` échappe les octets > 0x7E des noms dans la page
    /// ANSI, pas en UTF-8 (`café` → `caf%E9`, 0xE9 = « é » en CP1252). La
    /// reconstitution d'octets est commune aux deux plateformes ; c'est le
    /// décodage qui diffère : relus en UTF-8, ces octets donnent un mojibaké.
    #[test]
    fn les_octets_d_un_nom_ansi_sont_reconstitues() {
        assert_eq!(
            octets_depuis_nom_putty("caf%E9"),
            vec![b'c', b'a', b'f', 0xE9]
        );
        assert_eq!(octets_depuis_nom_putty("prod%20web"), b"prod web".to_vec());
        // Relu en UTF-8, l'octet 0xE9 seul est invalide : mojibaké.
        assert_eq!(decoder_nom_putty("caf%E9"), "caf\u{fffd}");
    }

    #[test]
    fn une_session_putty_donne_un_hote_complet() {
        let s = parse_putty_session(
            "prod web",
            "HostName=10.0.0.7\nPortNumber=2222\nUserName=alice\nProtocol=ssh\nPublicKeyFile=/home/a/.ssh/id_ed25519\nTermType=xterm\n",
        )
        .unwrap();
        assert_eq!(s.source, Source::Putty);
        assert_eq!(s.host.alias, "prod-web");
        assert_eq!(s.host.hostname.as_deref(), Some("10.0.0.7"));
        assert_eq!(s.host.port, Some(2222));
        assert_eq!(s.host.user.as_deref(), Some("alice"));
        assert_eq!(
            s.host.identity_file.as_deref(),
            Some("/home/a/.ssh/id_ed25519")
        );
        assert_eq!(s.remarques, [] as [String; 0]);
    }

    #[test]
    fn putty_ppk_et_mandataire_sont_signales_pas_repris() {
        let s = parse_putty_session(
            "bastion",
            "HostName=alice@bastion.example.net\nProtocol=ssh\nPublicKeyFile=C:\\Users\\a\\cle.ppk\nProxyMethod=5\n",
        )
        .unwrap();
        assert_eq!(s.host.user.as_deref(), Some("alice"), "user@hôte de PuTTY");
        assert_eq!(s.host.hostname.as_deref(), Some("bastion.example.net"));
        assert!(s.host.identity_file.is_none());
        assert_eq!(
            s.ppk.as_deref(),
            Some("C:\\Users\\a\\cle.ppk"),
            "la ppk est gardée pour conversion"
        );
        assert_eq!(s.remarques.len(), 2, "{:?}", s.remarques);
        assert!(
            s.remarques
                .iter()
                .any(|r| r.contains(".ppk") || r.contains("puttygen")),
            "{:?}",
            s.remarques
        );
    }

    /// Sous Windows, `puttygen.exe` est graphique et n'est pas sondé : la
    /// remarque renvoie vers la conversion manuelle depuis `PuTTYgen`, pas vers
    /// une installation.
    #[test]
    fn la_remarque_ppk_renvoie_a_puttygen_graphique_sous_windows() {
        let w = remarque_ppk("C:\\a\\cle.ppk", false, true);
        assert!(w.contains("PuTTYgen"), "{w}");
        assert!(w.contains("Export OpenSSH"), "{w}");
        assert!(
            !w.contains("installez"),
            "le message « installez puttygen » n'a pas de sens sous Windows : {w}"
        );
        let u = remarque_ppk("/a/cle.ppk", false, false);
        assert!(
            u.contains("installez puttygen"),
            "hors Windows, la remarque garde le conseil d'installation : {u}"
        );
        let c = remarque_ppk("/a/cle.ppk", true, false);
        assert!(
            c.contains("sera convertie"),
            "clé convertible : remarque de conversion, quelle que soit la plateforme : {c}"
        );
    }

    /// Sous Windows, on ne sonde jamais `puttygen` (fenêtre modale bloquante,
    /// une par session `.ppk` au scan) : `puttygen_disponible()` rend `false`
    /// d'emblée. Ne s'exécute que sous Windows.
    #[cfg(windows)]
    #[test]
    fn puttygen_n_est_jamais_sonde_sous_windows() {
        assert!(
            !puttygen_disponible(),
            "sous Windows, la sonde graphique est proscrite : rendre false sans lancer puttygen"
        );
    }

    #[test]
    fn putty_ignore_les_reglages_par_defaut_et_les_autres_protocoles() {
        assert!(parse_putty_session("Default Settings", "HostName=x\n").is_none());
        assert!(parse_putty_session("telnet", "HostName=x\nProtocol=telnet\n").is_none());
        assert!(parse_putty_session("vide", "Protocol=ssh\n").is_none());
        // Un nom qui ne laisse aucun alias n'est pas une session.
        assert!(parse_putty_session("   ", "HostName=h.local\nProtocol=ssh\n").is_none());
        assert!(parse_putty_session("", "HostName=h.local\n").is_none());
        let reg = parse_reg_query(
            "HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\   \r\n    HostName    REG_SZ    10.0.0.7\r\n",
        );
        assert!(reg.sessions.is_empty());
        // « user@ » laisse un hôte vide : pas une session.
        assert!(parse_putty_session("sans-hote", "HostName=alice@\nProtocol=ssh\n").is_none());
        let s = parse_putty_session("sans-user", "HostName=@h.local\nPortNumber=0\n").unwrap();
        assert_eq!(s.host.hostname.as_deref(), Some("h.local"));
        assert_eq!(s.host.user, None);
        assert_eq!(s.host.port, None, "port 0 n'est pas un port");
    }

    #[test]
    fn un_repertoire_putty_est_parcouru_dans_l_ordre() {
        let dir = std::env::temp_dir().join(format!("avash-putty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Default%20Settings"), "HostName=\n").unwrap();
        std::fs::write(dir.join("b%20serveur"), "HostName=b.local\nProtocol=ssh\n").unwrap();
        std::fs::write(dir.join("a"), "HostName=a.local\n").unwrap();
        std::fs::write(dir.join("serie"), "Protocol=serial\nSerialLine=COM1\n").unwrap();
        let l = putty_sessions_dans(&dir);
        let noms: Vec<&str> = l.sessions.iter().map(|s| s.nom_origine.as_str()).collect();
        assert_eq!(noms, vec!["a", "b serveur"]);
        assert_eq!(l.ignorees, 1, "la session série est comptée, pas reprise");
        assert!(putty_sessions_dans(&dir.join("absent")).sessions.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Le chemin d'une clé `.ppk` mal décodé ne doit pas entrer dans la session
    /// (la conversion viserait un fichier qui n'existe pas), et un fichier de
    /// session au NOM hors UTF-8 est compté, pas sauté.
    #[cfg(unix)]
    #[test]
    fn une_cle_ppk_ou_un_nom_de_session_illisibles_sont_comptes() {
        use std::os::unix::ffi::OsStrExt as _;
        let dir = std::env::temp_dir().join(format!("avash-putty-ppk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("cle"),
            b"HostName=cle.local\nPublicKeyFile=/home/caf\xe9/cle.ppk\nProtocol=ssh\n",
        )
        .unwrap();
        // APFS (macOS) refuse à la création un nom de fichier hors UTF-8
        // (EILSEQ) : ce cas-là ne peut exister que sur les autres Unix.
        let nom_hors_utf8 = std::fs::write(
            dir.join(std::ffi::OsStr::from_bytes(b"s\xe9ance")),
            b"HostName=seance.local\nProtocol=ssh\n",
        )
        .is_ok();
        assert!(
            nom_hors_utf8 || cfg!(target_os = "macos"),
            "nom hors UTF-8 refusé ailleurs que sur macOS"
        );
        let l = putty_sessions_dans(&dir);
        assert!(l.sessions.is_empty(), "{:?}", l.sessions);
        assert_eq!(
            l.ignorees,
            1 + usize::from(nom_hors_utf8),
            "chaque session illisible est comptée"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Fichier de session `PuTTY` en page CP1252. Un octet hors UTF-8 dans un
    /// champ qu'on ne reprend pas (titre de fenêtre) ne coûte pas la session ;
    /// dans un champ repris (utilisateur), la session ne s'importe pas avec un
    /// U+FFFD dans `~/.ssh/config`, mais le bilan la compte.
    #[test]
    fn une_session_putty_hors_utf8_n_est_plus_perdue_en_silence() {
        let dir = std::env::temp_dir().join(format!("avash-putty-cp1252-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("chateau"),
            b"HostName=chateau.local\nWinTitle=Ch\xe2teau\nProtocol=ssh\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("eleve"),
            b"HostName=eleve.local\nUserName=\xe9l\xe8ve\nProtocol=ssh\n",
        )
        .unwrap();
        let l = putty_sessions_dans(&dir);
        let noms: Vec<&str> = l.sessions.iter().map(|s| s.nom_origine.as_str()).collect();
        #[cfg(not(windows))]
        {
            assert_eq!(noms, vec!["chateau"]);
            assert_eq!(l.ignorees, 1, "la session illisible est comptée");
        }
        #[cfg(windows)]
        {
            assert_eq!(noms, vec!["chateau", "eleve"]);
            assert_eq!(l.sessions[1].host.user.as_deref(), Some("élève"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn la_sortie_de_reg_query_est_relue() {
        let sortie = "\r\nHKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\r\n\r\nHKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\prod%20web\r\n    HostName    REG_SZ    10.0.0.7\r\n    PortNumber    REG_DWORD    0x8ae\r\n    UserName    REG_SZ    alice\r\n    Protocol    REG_SZ    ssh\r\n    PublicKeyFile    REG_SZ    C:\\Users\\a\\cle.ppk\r\n\r\nHKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Default%20Settings\r\n    HostName    REG_SZ    \r\n\r\nHKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\raw\r\n    HostName    REG_SZ    203.0.113.4\r\n    Protocol    REG_SZ    raw\r\n";
        let l = parse_reg_query(sortie);
        assert_eq!(l.sessions.len(), 1, "{l:?}");
        let s = &l.sessions[0];
        assert_eq!(s.nom_origine, "prod web");
        assert_eq!(s.host.port, Some(2222), "REG_DWORD hexadécimal");
        assert_eq!(s.host.user.as_deref(), Some("alice"));
        assert!(s.host.identity_file.is_none());
        assert_eq!(l.ignorees, 1);
    }

    /// `mungestr` échappe en page ANSI : une session « café » (`caf%E9`) ne doit
    /// pas devenir l'alias `caf\u{FFFD}`. Sous Windows, le nom passe par
    /// `decoder_nom_putty_windows` ; ailleurs, faute de page ANSI, le filet de
    /// `parse_reg_query` ignore la session plutôt que d'écrire un alias mojibaké.
    #[test]
    fn un_nom_de_registre_non_ascii_ne_donne_jamais_un_alias_mojibake() {
        let sortie = "HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\caf%E9\r\n    HostName    REG_SZ    10.0.0.7\r\n    Protocol    REG_SZ    ssh\r\n";
        let l = parse_reg_query(sortie);
        assert!(
            l.sessions
                .iter()
                .all(|s| !s.host.alias.contains('\u{fffd}')),
            "aucun alias importé ne doit contenir U+FFFD : {l:?}"
        );
        // Sous Windows, la session est reprise (nom décodé « café ») ; ailleurs,
        // faute de page ANSI, elle est ignorée plutôt que mojibakée.
        #[cfg(windows)]
        {
            assert_eq!(l.sessions.len(), 1, "{l:?}");
            assert_eq!(l.sessions[0].host.alias, "café");
        }
        #[cfg(not(windows))]
        {
            assert!(l.sessions.is_empty(), "{l:?}");
            assert_eq!(l.ignorees, 1, "{l:?}");
        }
    }

    /// Une valeur de registre que le décodage n'a pas su lire (U+FFFD) donnerait
    /// un hôte, un compte ou une clé faux : la session est comptée, pas reprise,
    /// comme pour `~/.putty/sessions` et `MobaXterm.ini`.
    #[test]
    fn une_valeur_de_registre_mal_decodee_ecarte_la_session() {
        let cle = "HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\";
        let sortie = format!(
            "{cle}hote\r\n    HostName    REG_SZ    essai\u{fffd}.invalid\r\n\r\n\
             {cle}compte\r\n    HostName    REG_SZ    127.0.0.1\r\n    UserName    REG_SZ    al\u{fffd}ce\r\n\r\n\
             {cle}cle\r\n    HostName    REG_SZ    127.0.0.1\r\n    PublicKeyFile    REG_SZ    C:\\Users\\\u{fffd}\\cle.ppk\r\n\r\n\
             {cle}saine\r\n    HostName    REG_SZ    127.0.0.1\r\n    UserName    REG_SZ    alice\r\n"
        );
        let l = parse_reg_query(&sortie);
        let noms: Vec<_> = l.sessions.iter().map(|s| s.host.alias.as_str()).collect();
        assert_eq!(noms, ["saine"], "{l:?}");
        assert_eq!(l.ignorees, 3, "{l:?}");
    }

    /// `reg query` imprime dans la page OEM de la console et `mungestr` échappe les
    /// noms en page ANSI. La FFI vers `MultiByteToWideChar` doit relire ces octets
    /// sans U+FFFD. Test fixé sur la page 1252 (Windows-1252) pour être indépendant
    /// de la locale.
    #[cfg(windows)]
    #[test]
    fn une_page_de_code_windows_est_decodee_sans_mojibake() {
        assert_eq!(page_de_code::decoder(b"caf\xe9", 1252), "café");
        // La moitié « clé » du défaut : un chemin de valeur relu intact.
        assert_eq!(
            page_de_code::decoder(b"C:\\Users\\\xc9lodie\\cle.ppk", 1252),
            "C:\\Users\\Élodie\\cle.ppk"
        );
        assert_eq!(page_de_code::decoder(b"", 1252), "");
    }

    /// Les cas limites que le fuzzing ne peut PAS atteindre pour cette
    /// fonction, et qu'il faut donc écrire à la main.
    ///
    /// La cible `fuzz/reg_query` tourne sur Linux, où `decoder_nom_putty_windows`
    /// prend sa branche `cfg(not(windows))` : la FFI, ses deux appels de
    /// dimensionnement et sa troncature UTF-16 ne sont exercés qu'ici, sous
    /// Windows.
    #[cfg(windows)]
    #[test]
    fn le_decodage_de_page_de_code_tient_les_cas_limites() {
        // Une entrée longue : le premier appel dimensionne, le second remplit.
        // Une erreur de capacité entre les deux se verrait ici, pas sur « café ».
        let long = vec![b'\xe9'; 4096];
        let decode = page_de_code::decoder(&long, 1252);
        assert_eq!(
            decode.chars().count(),
            4096,
            "chaque octet doit rendre un caractère, sans troncature"
        );
        assert!(
            decode.chars().all(|c| c == 'é'),
            "le contenu ne doit pas être abîmé sur une entrée longue"
        );

        // Un octet non attribué dans la page 1252 (0x81) : l'API échoue ou rend
        // un caractère de remplacement, mais la fonction ne doit ni paniquer ni
        // rendre une chaîne vide silencieuse.
        let bizarre = page_de_code::decoder(b"a\x81b", 1252);
        assert!(
            bizarre.contains('a') && bizarre.contains('b'),
            "les octets valides autour d'un octet douteux doivent survivre : {bizarre:?}"
        );

        // Un seul octet, et un octet nul au milieu : deux entrées que
        // l'exploration aléatoire trouverait en premier.
        assert_eq!(page_de_code::decoder(b"\xe9", 1252), "é");
        assert_eq!(page_de_code::decoder(b"a\x00b", 1252).chars().count(), 3);
    }

    const MOBA: &str = "[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\nBanc=#109#0%192.0.2.40%22%alice%\r\nBureau=#91#4%10.0.0.9%3389%alice%...\r\n\r\n[Bookmarks_1]\r\nSubRep=Equipes\\Acme\r\nImgNum=41\r\nweb acme=#109#0%web.acme.example%2222%%%-1%-1%%%%%0%0%0%_CurrentDrive_:\\Users\\a\\.ssh\\id_ed25519%%-1%0%0%0%%1080%%0%0%1%#MobaFont%10#0# #-1\r\n";

    /// `_CurrentDrive_` est le lecteur
    /// d'où tourne `MobaXterm` (portable sur `D:` ou une clé), pas `C`.
    #[test]
    fn le_lecteur_courant_de_mobaxterm_est_celui_du_fichier_lu() {
        assert_eq!(
            lecteur_de(std::path::Path::new(r"D:\Outils\MobaXterm.ini")),
            "D"
        );
        assert_eq!(
            lecteur_de(std::path::Path::new(r"\\?\e:\Moba\MobaXterm.ini")),
            "E"
        );
        assert_eq!(
            lecteur_de(std::path::Path::new("/home/ada/MobaXterm.ini")),
            "C"
        );
        let l = parse_mobaxterm_ini_sur(MOBA, "D");
        let cle = l
            .sessions
            .iter()
            .find_map(|s| s.host.identity_file.clone())
            .expect("la session à clé");
        assert!(cle.starts_with(r"D:\Users"), "{cle}");
    }

    /// Un fichier hors UTF-8 (page ANSI, nom de session accentué) n'est pas
    /// ignoré : ses sessions arrivent ; sous Windows, l'accent est décodé.
    #[test]
    fn un_ini_mobaxterm_en_page_ansi_n_est_plus_ignore() {
        let octets = b"[Bookmarks]\r\nSubRep=\r\nr\xe9seau=#109#0%10.0.0.1%22%ada%\r\n";
        let l = parse_mobaxterm_ini(&texte_mobaxterm(octets));
        // Sous Windows, la page ANSI décode le nom ; ailleurs, le décodage
        // permissif laisserait un U+FFFD dans l'alias : la session est alors
        // comptée parmi les ignorées, pas importée sous un nom faux.
        #[cfg(windows)]
        {
            assert_eq!(l.sessions.len(), 1, "{l:?}");
            assert_eq!(l.sessions[0].nom_origine, "réseau");
        }
        #[cfg(not(windows))]
        assert_eq!((l.sessions.len(), l.ignorees), (0, 1), "{l:?}");
        // La marque d'ordre UTF-8 d'un fichier enregistré par le Bloc-notes
        // n'entre pas dans le nom de la première section.
        let bom = texte_mobaxterm(b"\xEF\xBB\xBF[Bookmarks]\r\nh=#109#0%10.0.0.2%22%u%\r\n");
        assert_eq!(parse_mobaxterm_ini(&bom).sessions.len(), 1);
    }

    #[test]
    fn un_ini_mobaxterm_donne_les_sessions_ssh_avec_leur_dossier() {
        let l = parse_mobaxterm_ini(MOBA);
        assert_eq!(l.sessions.len(), 2, "{l:?}");
        assert_eq!(l.ignorees, 0, "{l:?}");
        assert_eq!(
            l.bureaux.len(),
            1,
            "le bureau RDP est repris, pas seulement compté"
        );
        let b = &l.bureaux[0];
        assert_eq!(
            (
                b.name.as_str(),
                b.host.as_str(),
                b.port,
                b.user.as_str(),
                b.folder.as_str()
            ),
            ("Bureau", "10.0.0.9", 3389, "alice", "")
        );
        let d = &l.sessions[0];
        assert_eq!(d.source, Source::MobaXterm);
        assert_eq!(
            (
                d.host.alias.as_str(),
                d.host.hostname.as_deref(),
                d.host.port,
                d.host.user.as_deref()
            ),
            ("Banc", Some("192.0.2.40"), Some(22), Some("alice"))
        );
        assert_eq!(d.host.folder, "");
        let w = &l.sessions[1];
        assert_eq!(w.nom_origine, "web acme");
        assert_eq!(w.host.alias, "web-acme");
        assert_eq!(w.host.port, Some(2222));
        assert!(w.host.user.is_none());
        assert_eq!(w.host.folder, "Equipes/Acme");
        assert_eq!(
            w.host.identity_file.as_deref(),
            Some("C:\\Users\\a\\.ssh\\id_ed25519")
        );
    }

    /// Un test qui ne peut pas se jouer faute d'outil le dit, et échoue si la
    /// chaîne exige l'outil (`AVASH_EXIGER_PUTTYGEN`, posée par les jobs Linux
    /// qui installent `putty-tools`) : un test vert sans rien avoir éprouvé ne
    /// prouve rien.
    #[cfg(unix)]
    fn test_non_joue(raison: &str) {
        assert!(
            std::env::var_os("AVASH_EXIGER_PUTTYGEN").is_none(),
            "{raison}, alors que AVASH_EXIGER_PUTTYGEN est posée : test non joué"
        );
        eprintln!("TEST NON JOUÉ : {raison}");
    }

    /// `puttygen` lit la phrase de passe sur le terminal de contrôle, pas sur
    /// son entrée standard (`Stdio::null()` n'y change rien) : sans
    /// `--old-passphrase` vide, l'import d'une `.ppk` protégée bloquerait sur
    /// « Enter passphrase to load key ». Le test rejoue la conversion sous le
    /// terminal de contrôle que `script` ouvre : elle doit échouer vite et
    /// clairement.
    #[cfg(target_os = "linux")]
    #[test]
    fn une_ppk_protegee_echoue_sans_attendre_le_terminal() {
        use std::process::{Command, Stdio};
        let script = Command::new("script")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if !puttygen_disponible() || !script.is_ok_and(|s| s.success()) {
            test_non_joue("puttygen ou script absent : blocage au terminal non testé ici");
            return;
        }
        let dir = std::env::temp_dir().join(format!("avash-ppk-protegee-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let phrase = dir.join("phrase");
        std::fs::write(&phrase, "secret\n").unwrap();
        let ppk = dir.join("protegee.ppk");
        let gen = Command::new("puttygen")
            .args(["-t", "ed25519", "-q", "--new-passphrase"])
            .arg(&phrase)
            .arg("-o")
            .arg(&ppk)
            .stdin(Stdio::null())
            .status()
            .unwrap();
        assert!(gen.success());
        let exe = std::env::current_exe().unwrap();
        let commande = format!(
            "'{}' --exact import::tests::sous_terminal_une_ppk_protegee_echoue --ignored --nocapture",
            exe.display()
        );
        let mut enfant = Command::new("script")
            .args(["-qec", &commande, "/dev/null"])
            .env("AVASH_TEST_PPK_PROTEGEE", &ppk)
            .env("AVASH_TEST_PPK_DEST", dir.join("ssh"))
            // Un tube tenu ouvert sans rien y écrire : `script` ne transmet jamais de fin
            // de fichier au terminal, qui reste muet. (Avec `/dev/null`, `script` envoie un
            // ^D et `puttygen` échoue après avoir quand même affiché son invite.)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let debut = std::time::Instant::now();
        let statut = loop {
            if let Some(statut) = enfant.try_wait().unwrap() {
                break statut;
            }
            if debut.elapsed() > std::time::Duration::from_secs(10) {
                let _ = enfant.kill();
                let _ = enfant.wait();
                let _ = std::fs::remove_dir_all(&dir);
                panic!("la conversion attend la phrase de passe sur le terminal");
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        let sortie = enfant.wait_with_output().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let terminal = String::from_utf8_lossy(&sortie.stdout);
        assert!(
            statut.success(),
            "{terminal}{}",
            String::from_utf8_lossy(&sortie.stderr)
        );
        assert!(
            !terminal.contains("Enter passphrase"),
            "puttygen a demandé la phrase de passe au terminal : {terminal}"
        );
    }

    /// Moitié du test précédent, lancée par lui sous un terminal de contrôle :
    /// sans les variables qu'il pose, elle n'a rien à faire.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "lancé sous un terminal par une_ppk_protegee_echoue_sans_attendre_le_terminal"]
    fn sous_terminal_une_ppk_protegee_echoue() {
        let (Some(ppk), Some(dest)) = (
            std::env::var_os("AVASH_TEST_PPK_PROTEGEE"),
            std::env::var_os("AVASH_TEST_PPK_DEST"),
        ) else {
            return;
        };
        let e = convertir_ppk(Path::new(&ppk), Path::new(&dest))
            .unwrap_err()
            .to_string();
        assert!(e.contains("phrase de passe"), "{e}");
    }

    /// Conversion réelle d'une clé `PuTTY`, quand `puttygen` est là : la clé
    /// OpenSSH naît en 0600 sous le nom de la `.ppk`, et n'écrase jamais.
    #[cfg(unix)]
    #[test]
    fn une_ppk_se_convertit_avec_puttygen_quand_il_est_present() {
        if !puttygen_disponible() {
            test_non_joue("puttygen absent : conversion non testée ici");
            return;
        }
        let dir = std::env::temp_dir().join(format!("avash-ppk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ppk = dir.join("cle-test.ppk");
        // Sans `--new-passphrase`, puttygen demande une phrase de passe au
        // terminal ; un fichier vide vaut « aucune ».
        let gen = std::process::Command::new("puttygen")
            .args(["-t", "ed25519", "-q", "--new-passphrase", "/dev/null", "-o"])
            .arg(&ppk)
            .stdin(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(gen.success());
        let dest = convertir_ppk(&ppk, &dir.join("ssh")).unwrap();
        assert_eq!(dest.file_name().unwrap(), "cle-test");
        let contenu = std::fs::read_to_string(&dest).unwrap();
        assert!(
            contenu.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"),
            "{contenu}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let e = convertir_ppk(&ppk, &dir.join("ssh"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("existe déjà"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Un lien pendant sous le nom de la clé est refusé avant tout lancement de
    /// `puttygen` : la clé naîtrait à l'autre bout du lien.
    #[cfg(unix)]
    #[test]
    fn une_ppk_ne_s_ecrit_pas_a_travers_un_lien_pendant() {
        let dir = std::env::temp_dir().join(format!("avash-ppk-lien-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ssh")).unwrap();
        std::os::unix::fs::symlink(dir.join("ailleurs"), dir.join("ssh/cle")).unwrap();
        let e = convertir_ppk(&dir.join("cle.ppk"), &dir.join("ssh"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("existe déjà"), "{e}");
        assert!(!dir.join("ailleurs").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn un_ini_sans_signets_ne_donne_rien() {
        let l = parse_mobaxterm_ini(
            "[Misc]\nTruc=1\n[Bookmarks]\nSubRep=\nImgNum=42\nVide=#109#0%%22%%\n",
        );
        assert!(l.sessions.is_empty());
        assert_eq!(l.ignorees, 1);
    }

    /// Une ligne « \r=#109#… » ou «  =#91#… » ne donne ni session ni bureau
    /// sans nom.
    #[test]
    fn moba_ignore_les_entrees_sans_nom() {
        let l =
            parse_mobaxterm_ini("[Bookmarks]\n\r=#109#0%h.local%22%u\n =#91#4%h.local%3389%u\n");
        assert!(l.sessions.is_empty());
        assert!(l.bureaux.is_empty());
        assert_eq!(l.ignorees, 2);
    }

    /// `append_host` refuse un alias qui ne diffère d'un existant que par la
    /// casse : l'analyse doit donc le juger pris et renommer.
    #[test]
    fn un_alias_qui_ne_differe_que_par_la_casse_est_renomme() {
        let pris = vec!["Prod".to_owned(), "web-2".to_owned()];
        assert_eq!(alias_libre("prod", &pris), "prod-2");
        assert_eq!(
            alias_libre("Web", &["WEB".to_owned(), "Web-2".to_owned()]),
            "Web-3"
        );
    }

    /// Hors Windows, un `MobaXterm.ini` en page ANSI ne doit pas donner
    /// d'alias, d'utilisateur ni de clé faits de U+FFFD : la session est
    /// comptée, pas importée, comme pour `PuTTY`.
    #[cfg(not(windows))]
    #[test]
    fn un_ini_ansi_hors_windows_ne_donne_aucun_champ_mojibake() {
        let octets = b"[Bookmarks]\r\nSubRep=\r\nr\xe9seau=#109#0%10.0.0.1%22%h\xe9l\xe8ne%\r\n\
                       bureau=#91#4%10.0.0.2%3389%h\xe9l\xe8ne%\r\nsain=#109#0%10.0.0.3%22%ada%\r\n";
        let l = parse_mobaxterm_ini(&texte_mobaxterm(octets));
        let tout = format!("{l:?}");
        assert!(!tout.contains('\u{fffd}'), "{tout}");
        assert_eq!(l.sessions.len(), 1, "{l:?}");
        assert_eq!(l.ignorees, 2, "{l:?}");
    }

    /// Un tube nommé dans le répertoire de sessions `PuTTY` ne bloque pas
    /// l'analyse : seules les entrées ordinaires de taille raisonnable se
    /// lisent.
    #[cfg(unix)]
    #[test]
    fn un_tube_nomme_dans_le_repertoire_putty_est_ignore_sans_bloquer() {
        let _h = crate::testutil::temp_home();
        let dossier = repertoire_putty().unwrap();
        std::fs::create_dir_all(&dossier).unwrap();
        std::fs::write(dossier.join("sain"), "HostName=10.0.0.1\nProtocol=ssh\n").unwrap();
        let tube = dossier.join("tube");
        let ok = std::process::Command::new("mkfifo")
            .arg(&tube)
            .status()
            .unwrap();
        assert!(ok.success());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(putty_sessions_dans(&dossier).ignorees);
        });
        let ignorees = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("l'analyse ne doit pas se bloquer sur un tube nommé");
        assert_eq!(ignorees, 1);
    }

    /// Le chemin d'une `.ppk` venu d'un fichier tiers n'est jamais passé à
    /// `puttygen` sous une forme qui commence par `-`.
    #[test]
    fn un_chemin_de_cle_n_est_jamais_lu_comme_une_option() {
        for brut in ["-O.ppk", "--help", "cle.ppk", "dossier/-x.ppk"] {
            let sur = chemin_non_option(Path::new(brut));
            assert!(!sur.to_string_lossy().starts_with('-'), "{brut} → {sur:?}");
        }
        let absolu = std::env::temp_dir().join("-x.ppk");
        assert_eq!(chemin_non_option(&absolu), absolu);
    }
}
