//! Terminal local : un shell du poste dans un onglet comme les autres.
//!
//! Le shell tourne dans un pseudo-terminal (`avash_pty`) et parle au reste de
//! l'application par les mêmes canaux qu'une session SSH ou série : le
//! clavier entre par `in_tx`, la sortie ressort par `out_rx`, la taille par
//! `resize_tx`.
//!
//! La page ne choisit jamais un programme : elle reçoit la liste des shells
//! que le poste propose ([`lister`]) et en rend l'identifiant ([`ouvrir`]),
//! que l'on recherche dans cette même liste. Aucun chemin, aucun argument ne
//! vient d'elle.
//!
//! Fin de session. Lâcher `in_tx` (onglet fermé) arrête le fil d'écriture,
//! qui ferme la session : le shell reçoit le raccrochage. Quand le shell
//! finit, de lui-même ou ainsi, le fil d'attente ferme la session à son tour,
//! le fil de lecture rend ce qui restait à lire puis s'en va, ce qui ferme
//! `out_rx` et termine le relais.

use anyhow::{anyhow, Context, Result};
use avash_pty::{Commande, Taille};
use serde::Serialize;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Un shell que le poste propose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShellLocal {
    /// Ce que la page rend pour l'ouvrir.
    pub id: String,
    /// Le nom affiché : `zsh`, `PowerShell 7`, `WSL Ubuntu`.
    pub nom: String,
    /// Celui que l'on propose d'abord : le shell de l'utilisateur.
    pub defaut: bool,
}

/// Un shell et de quoi le lancer.
#[derive(Debug, Clone)]
struct Lancement {
    shell: ShellLocal,
    programme: PathBuf,
    arguments: Vec<OsString>,
    /// Ce que ce shell reçoit en plus de l'environnement commun.
    environnement: Vec<(OsString, OsString)>,
}

impl Lancement {
    fn nouveau(id: impl Into<String>, nom: impl Into<String>, programme: PathBuf) -> Self {
        Self {
            shell: ShellLocal {
                id: id.into(),
                nom: nom.into(),
                defaut: false,
            },
            programme,
            arguments: Vec::new(),
            environnement: Vec::new(),
        }
    }

    fn avec(mut self, arguments: &[&str]) -> Self {
        self.arguments = arguments.iter().map(OsString::from).collect();
        self
    }

    fn dans(mut self, environnement: &[(&str, &str)]) -> Self {
        self.environnement = environnement
            .iter()
            .map(|(nom, valeur)| (OsString::from(nom), OsString::from(valeur)))
            .collect();
        self
    }
}

/// Une session ouverte : ses canaux et de quoi la décrire.
pub struct SessionLocale {
    pub in_tx: tokio::sync::mpsc::Sender<Vec<u8>>,
    pub out_rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    pub resize_tx: tokio::sync::mpsc::Sender<(u32, u32)>,
    /// Le libellé de l'onglet : le nom du shell, suivi de « (local) ». Un
    /// alias d'hôte ne porte pas d'espace : ce libellé ne se confond avec
    /// aucun, ni dans le journal ni dans la protection des dossiers.
    pub label: String,
}

/// Les shells que le poste propose, celui de l'utilisateur en tête.
#[must_use]
pub fn lister() -> Vec<ShellLocal> {
    lancements(true).into_iter().map(|l| l.shell).collect()
}

/// Ce que dit [`ouvrir`] quand le poste ne propose aucun shell (paquet
/// Flatpak, par exemple).
pub const AUCUN_SHELL: &str = "Aucun shell de ce poste n'est accessible à cette installation.";

/// Le poste propose-t-il au moins un shell ? Sans interroger WSL, qui peut
/// tarder et ne vient jamais seul.
#[must_use]
pub fn propose_un_shell() -> bool {
    !lancements(false).is_empty()
}

/// Ouvre un shell dans un pseudo-terminal de la taille donnée, et lance ses
/// fils.
///
/// `id` est un identifiant rendu par [`lister`]. Sans lui, c'est le shell que
/// le poste propose d'abord : il se trouve sans interroger WSL, qui peut
/// tarder et ne vient jamais en tête.
pub fn ouvrir(id: Option<&str>, colonnes: u32, lignes: u32) -> Result<SessionLocale> {
    let place = Place::prendre(&TERMINAUX_OUVERTS, TERMINAUX_AU_PLUS)
        .ok_or_else(|| anyhow!(TROP_DE_TERMINAUX))?;
    let lancement = match id {
        Some(id) => lancements(id.starts_with(PREFIXE_WSL))
            .into_iter()
            .find(|l| l.shell.id == id)
            .ok_or_else(|| anyhow!("Ce shell n'est pas proposé sur ce poste."))?,
        None => lancements(false)
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!(AUCUN_SHELL))?,
    };
    let mut commande = Commande::nouvelle(lancement.programme.clone());
    commande.arguments = lancement.arguments;
    let (mut ajouts, sans) = environnement_du_shell(std::env::vars_os());
    ajouts.extend(lancement.environnement);
    commande.environnement = ajouts;
    commande.sans = sans;
    // Le dossier personnel, comme un terminal ouvert depuis le bureau ; à
    // défaut, celui de l'application.
    commande.dossier = crate::repertoire_personnel().filter(|d| d.is_dir());
    let session = avash_pty::lancer(&commande, Taille::bornee(colonnes, lignes))
        .map_err(|e| erreur_de_lancement(e, &lancement.shell.nom, cfg!(windows)))?;
    let (in_tx, in_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
    let (out_tx, out_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
    let (resize_tx, resize_rx) = tokio::sync::mpsc::channel::<(u32, u32)>(8);
    lancer_fils(session, place, in_rx, out_tx, resize_rx)?;
    Ok(SessionLocale {
        in_tx,
        out_rx,
        resize_tx,
        label: libelle(&lancement.shell.nom),
    })
}

/// Le nombre de terminaux locaux ouverts à la fois. Chacun tient un
/// programme, un pseudo-terminal et quatre fils : une page qui en demanderait
/// sans fin ne doit pas épuiser le poste.
const TERMINAUX_AU_PLUS: usize = 32;

/// Ce que dit [`ouvrir`] au-delà de [`TERMINAUX_AU_PLUS`].
pub const TROP_DE_TERMINAUX: &str =
    "Trop de terminaux locaux ouverts : fermez-en un pour en ouvrir un autre.";

/// Les terminaux locaux ouverts en ce moment.
static TERMINAUX_OUVERTS: AtomicUsize = AtomicUsize::new(0);

/// Une place parmi les terminaux ouverts, rendue quand on la lâche : à la fin
/// du shell, ou si la session n'a pas pu s'ouvrir.
struct Place(&'static AtomicUsize);

impl Place {
    /// Prend une place dans `compteur`, s'il en reste sous `au_plus`.
    fn prendre(compteur: &'static AtomicUsize, au_plus: usize) -> Option<Self> {
        let mut prises = compteur.load(Ordering::Acquire);
        loop {
            if prises >= au_plus {
                return None;
            }
            match compteur.compare_exchange_weak(
                prises,
                prises + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(Self(compteur)),
                Err(vues) => prises = vues,
            }
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Ce que dit [`ouvrir`] sur un Windows sans pseudo-console.
const WINDOWS_TROP_ANCIEN: &str =
    "Le terminal local demande Windows 10 1809 ou Windows Server 2019 au moins.";

/// L'échec du lancement, dit pour l'utilisateur : sous Windows, l'absence de
/// pseudo-console n'est pas une panne du shell.
fn erreur_de_lancement(erreur: std::io::Error, shell: &str, windows: bool) -> anyhow::Error {
    if windows && erreur.kind() == std::io::ErrorKind::Unsupported {
        return anyhow!(WINDOWS_TROP_ANCIEN);
    }
    anyhow::Error::new(erreur).context(format!("Le shell {shell} n'a pas démarré"))
}

/// Le libellé d'onglet d'un shell.
fn libelle(nom: &str) -> String {
    format!("{nom} (local)")
}

/// Les quatre fils d'une session : écriture, lecture, taille, attente de la
/// fin. Lecture et écriture sont bloquantes, chacune dans son fil, comme le
/// demande une pseudo-console.
///
/// Si l'un d'eux ne se lance pas, la session est fermée : le shell ne reste
/// pas derrière, sans onglet.
fn lancer_fils(
    session: avash_pty::Session,
    place: Place,
    in_rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    out_tx: tokio::sync::mpsc::Sender<Vec<u8>>,
    resize_rx: tokio::sync::mpsc::Receiver<(u32, u32)>,
) -> Result<()> {
    let controle = session.controle.clone();
    demarrer_fils(session, place, in_rx, out_tx, resize_rx).inspect_err(|_| controle.fermer())
}

fn demarrer_fils(
    session: avash_pty::Session,
    place: Place,
    mut in_rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    out_tx: tokio::sync::mpsc::Sender<Vec<u8>>,
    mut resize_rx: tokio::sync::mpsc::Receiver<(u32, u32)>,
) -> Result<()> {
    let avash_pty::Session {
        mut lecteur,
        mut ecrivain,
        controle,
    } = session;

    let fil = |nom: &str| std::thread::Builder::new().name(nom.to_owned());

    // Le fil d'attente d'abord : s'il manque, rien ne fermerait la session à
    // la fin du shell. Il tient la place de la session jusqu'à cette fin ;
    // s'il ne se lance pas, elle est rendue avec lui.
    let attente = controle.clone();
    fil("local-attente")
        .spawn(move || {
            let _place = place;
            let _ = attente.attendre();
            attente.fermer();
        })
        .context("fil d'attente du terminal local")?;

    let ecriture = controle.clone();
    fil("local-ecriture")
        .spawn(move || {
            use std::io::Write as _;
            while let Some(octets) = in_rx.blocking_recv() {
                if ecrivain.write_all(&octets).is_err() {
                    break;
                }
            }
            // Plus de clavier (onglet fermé) ou plus de shell : fermer.
            ecriture.fermer();
        })
        .context("fil d'écriture du terminal local")?;

    let lecture = controle.clone();
    fil("local-lecture")
        .spawn(move || {
            use std::io::Read as _;
            let mut tampon = [0_u8; 8192];
            loop {
                match lecteur.read(&mut tampon) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        // Plus de lecteur (onglet fermé) : fermer la session.
                        if out_tx.blocking_send(tampon[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
            // Le lecteur d'abord : sous Windows, fermer la pseudo-console
            // peut attendre que sa sortie soit lue, et ce fil ne la lit plus.
            drop(lecteur);
            lecture.fermer();
        })
        .context("fil de lecture du terminal local")?;

    fil("local-taille")
        .spawn(move || {
            while let Some((colonnes, lignes)) = resize_rx.blocking_recv() {
                if let Err(e) = controle.redimensionner(Taille::bornee(colonnes, lignes)) {
                    tracing::info!(erreur = %e, "redimensionnement du terminal local refusé");
                }
            }
            // Plus d'onglet. Ce fil ne fait aucune entrée-sortie : il voit
            // la fin même quand l'écriture attend un shell qui ne lit pas.
            controle.fermer();
        })
        .context("fil de taille du terminal local")?;
    Ok(())
}

/// Variables que l'application pose pour elle-même et qu'un shell ne doit pas
/// recevoir : elles changeraient le comportement des programmes qu'on y lance.
const PROPRES_A_L_APPLICATION: &[&str] = &[
    "WEBKIT_DISABLE_DMABUF_RENDERER",
    "WEBKIT_DISABLE_COMPOSITING_MODE",
    "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
];

/// Préfixe des variables qui règlent Avash lui-même (trousseau simulé,
/// variables de la suite bout en bout). Aucune ne passe au shell : un Avash
/// lancé depuis lui ne doit pas hériter d'un réglage, encore moins d'un
/// accord. Sans tenir compte de la casse, comme Windows.
const PREFIXE_D_AVASH: &str = "AVASH_";

/// `nom` est-il une variable d'Avash ([`PREFIXE_D_AVASH`]) ?
fn variable_d_avash(nom: &OsStr) -> bool {
    nom.as_encoded_bytes()
        .get(..PREFIXE_D_AVASH.len())
        .is_some_and(|tete| tete.eq_ignore_ascii_case(PREFIXE_D_AVASH.as_bytes()))
}

/// Variables que le lanceur d'une `AppImage` pose pour faire tourner
/// l'application sur ses propres bibliothèques.
const PROPRES_A_L_APPIMAGE: &[&str] = &[
    "APPDIR",
    "APPIMAGE",
    "ARGV0",
    "OWD",
    "GTK_DATA_PREFIX",
    "GTK_THEME",
    "GDK_BACKEND",
    "GI_TYPELIB_PATH",
    "GTK_EXE_PREFIX",
    "GTK_PATH",
    "GTK_IM_MODULE_FILE",
    "GDK_PIXBUF_MODULE_FILE",
    "GIO_EXTRA_MODULES",
    "PYTHONHOME",
    "PYTHONDONTWRITEBYTECODE",
    "GSTREAMER_VERSION",
    "GST_REGISTRY_REUSE_PLUGIN_SCANNER",
    // Posée par la relance du démarrage, pour `WebKit`.
    "LD_PRELOAD",
];

/// Listes de dossiers en tête desquelles le lanceur d'une `AppImage` met
/// ceux de l'image : on les en retire, le reste est celui du système.
const LISTES_DE_L_APPIMAGE: &[&str] = &[
    "PATH",
    "LD_LIBRARY_PATH",
    "XDG_DATA_DIRS",
    "GSETTINGS_SCHEMA_DIR",
    "PYTHONPATH",
    "PERLLIB",
    "QT_PLUGIN_PATH",
    "GST_PLUGIN_SYSTEM_PATH",
    "GST_PLUGIN_SYSTEM_PATH_1_0",
];

/// Le système pour lequel l'environnement se compose.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Systeme {
    Linux,
    Macos,
    Windows,
}

impl Systeme {
    const fn courant() -> Self {
        if cfg!(target_os = "macos") {
            Self::Macos
        } else if cfg!(unix) {
            Self::Linux
        } else {
            Self::Windows
        }
    }
}

/// L'environnement du shell : ce qu'on ajoute à celui de l'application, et ce
/// qu'on en retire.
///
/// On ajoute le type de terminal. On retire ce que l'application pose pour
/// elle-même et, lancée depuis une `AppImage`, ce que son lanceur a posé : un
/// programme du système lancé depuis ce shell ne doit ni charger les
/// bibliothèques de l'image ni trouver ses programmes avant ceux du système.
fn environnement_du_shell(
    variables: impl Iterator<Item = (OsString, OsString)>,
) -> (Vec<(OsString, OsString)>, Vec<OsString>) {
    environnement_pour(variables, Systeme::courant())
}

fn environnement_pour(
    variables: impl Iterator<Item = (OsString, OsString)>,
    systeme: Systeme,
) -> (Vec<(OsString, OsString)>, Vec<OsString>) {
    let variables: Vec<(OsString, OsString)> = variables.collect();
    let valeur = |nom: &str| {
        variables
            .iter()
            .find(|(n, _)| n == nom)
            .map(|(_, v)| v.clone())
    };
    let mut ajouts: Vec<(OsString, OsString)> = Vec::new();
    let mut sans: Vec<OsString> = PROPRES_A_L_APPLICATION.iter().map(OsString::from).collect();
    sans.extend(
        variables
            .iter()
            .map(|(nom, _)| nom)
            .filter(|nom| variable_d_avash(nom))
            .cloned(),
    );
    if systeme != Systeme::Windows {
        ajouts.push(("TERM".into(), "xterm-256color".into()));
        ajouts.push(("COLORTERM".into(), "truecolor".into()));
    }
    // Une application lancée depuis le Finder n'a aucune locale, et un shell
    // de connexion n'en pose pas : sans jeu de caractères, les accents
    // s'affichent en codes. L'UTF-8 seulement si rien n'est choisi.
    if systeme == Systeme::Macos
        && ["LC_ALL", "LC_CTYPE", "LANG"]
            .iter()
            .all(|nom| valeur(nom).is_none_or(|v| v.is_empty()))
    {
        ajouts.push(("LANG".into(), "en_US.UTF-8".into()));
    }
    if let Some(image) = valeur("APPDIR").filter(|v| !v.is_empty()) {
        let image = Path::new(&image);
        sans.extend(
            PROPRES_A_L_APPIMAGE
                .iter()
                .filter(|nom| valeur(nom).is_some())
                .map(OsString::from),
        );
        for nom in LISTES_DE_L_APPIMAGE {
            let Some(liste) = valeur(nom) else { continue };
            // Une entrée vide désigne le dossier courant : le lanceur en
            // laisse une quand la variable n'existait pas avant lui.
            let gardes: Vec<PathBuf> = std::env::split_paths(&liste)
                .filter(|d| !d.as_os_str().is_empty() && !d.starts_with(image))
                .collect();
            match std::env::join_paths(gardes) {
                Ok(reste) if reste == liste => {}
                Ok(reste) if !reste.is_empty() => ajouts.push(((*nom).into(), reste)),
                _ => sans.push((*nom).into()),
            }
        }
        // Toute autre variable qui pointe dans l'image (un greffon du
        // lanceur que ces listes ne connaissent pas) : mêmes retraits.
        for (nom, liste) in &variables {
            let connue = nom.to_str().is_some_and(|n| {
                PROPRES_A_L_APPIMAGE.contains(&n) || LISTES_DE_L_APPIMAGE.contains(&n)
            });
            if connue || sans.contains(nom) {
                continue;
            }
            let entrees: Vec<PathBuf> = std::env::split_paths(liste).collect();
            if !entrees.iter().any(|d| d.starts_with(image)) {
                continue;
            }
            let gardes = entrees
                .into_iter()
                .filter(|d| !d.as_os_str().is_empty() && !d.starts_with(image));
            match std::env::join_paths(gardes) {
                Ok(reste) if !reste.is_empty() => ajouts.push((nom.clone(), reste)),
                _ => sans.push(nom.clone()),
            }
        }
    }
    (ajouts, sans)
}

/// Le début de l'identifiant d'une distribution WSL.
const PREFIXE_WSL: &str = "wsl:";

/// Les shells à proposer, dans l'ordre d'affichage. `avec_wsl` : interroger
/// WSL pour ses distributions, ce qui peut prendre un instant.
fn lancements(avec_wsl: bool) -> Vec<Lancement> {
    let incorpore = std::env::current_exe().ok().and_then(|application| {
        shell_incorpore(application.parent()?, &|p| {
            #[cfg(unix)]
            return executable(p);
            #[cfg(not(unix))]
            return p.is_file();
        })
    });
    avec_le_shell_incorpore(shells_du_poste(avec_wsl), incorpore)
}

/// L'identifiant et le nom du shell livré avec Avash.
const ID_INCORPORE: &str = "avash-shell";
const NOM_INCORPORE: &str = "Shell Avash";

/// Le shell livré avec Avash, s'il est à côté de l'application : là où le
/// paquet pose aussi le processus RDP, et nulle part ailleurs. Ni variable
/// d'environnement ni dossier courant ne le désignent.
///
/// Il ne lit aucun fichier de démarrage du poste (ceux d'un autre shell, écrits
/// pour lui) et n'écrit rien : `HISTFILE` vide, l'historique reste en mémoire
/// le temps de l'onglet. L'invite vient de `PS1`, qu'il lit à son lancement.
fn shell_incorpore(dossier: &Path, existe: &dyn Fn(&Path) -> bool) -> Option<Lancement> {
    let programme = dossier.join(format!("{ID_INCORPORE}{}", std::env::consts::EXE_SUFFIX));
    (programme.is_absolute() && existe(&programme)).then(|| {
        Lancement::nouveau(ID_INCORPORE, NOM_INCORPORE, programme)
            .avec(&["--norc", "--noprofile", "--no-config"])
            .dans(&[("PS1", r"\u@\h:\w\$ "), ("HISTFILE", "")])
    })
}

/// Range le shell incorporé après ceux du poste et avant les distributions
/// WSL. Il n'est proposé d'abord que si le poste n'en offre aucun autre.
fn avec_le_shell_incorpore(
    mut lancements: Vec<Lancement>,
    incorpore: Option<Lancement>,
) -> Vec<Lancement> {
    let Some(mut incorpore) = incorpore else {
        return lancements;
    };
    incorpore.shell.defaut = lancements.is_empty();
    let rang = lancements
        .iter()
        .position(|l| l.shell.id.starts_with(PREFIXE_WSL))
        .unwrap_or(lancements.len());
    lancements.insert(rang, incorpore);
    lancements
}

/// Les shells que le poste lui-même propose.
fn shells_du_poste(avec_wsl: bool) -> Vec<Lancement> {
    #[cfg(unix)]
    {
        // WSL n'existe que sous Windows.
        let _ = avec_wsl;
        let dans_un_bac = std::env::var_os("FLATPAK_ID").is_some();
        let etc_shells = std::fs::read_to_string("/etc/shells").unwrap_or_default();
        shells_unix(
            std::env::var_os("SHELL").as_deref(),
            &etc_shells,
            dans_un_bac,
            cfg!(target_os = "macos"),
            &executable,
        )
    }
    #[cfg(windows)]
    {
        let systeme = crate::systeme_windows::repertoire();
        let distributions = if avec_wsl {
            distributions_wsl(&systeme)
        } else {
            Vec::new()
        };
        shells_windows(&systeme, &distributions, &|p| p.is_file())
    }
}

/// Un fichier ordinaire que quelqu'un a le droit d'exécuter.
#[cfg(unix)]
fn executable(chemin: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(chemin).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Programmes de `/etc/shells` qui ne sont pas des shells où travailler.
#[cfg(unix)]
const PAS_DES_SHELLS: &[&str] = &[
    "nologin",
    "false",
    "true",
    "sync",
    "git-shell",
    "rbash",
    "tmux",
    "screen",
    "systemd-home-fallback-shell",
];

/// Les shells d'un poste Unix : celui de l'utilisateur (`SHELL`), puis ceux
/// de `/etc/shells`, chacun une seule fois.
///
/// Dans un bac à sable Flatpak, les shells visibles sont ceux du bac, pas
/// ceux du poste : on n'en propose aucun plutôt que de laisser croire le
/// contraire.
///
/// Sous macOS le shell est lancé en shell de connexion, comme le fait le
/// Terminal du système : une application graphique n'y reçoit pas le `PATH`
/// de l'utilisateur, que seul un shell de connexion reconstruit.
#[cfg(unix)]
fn shells_unix(
    shell_utilisateur: Option<&OsStr>,
    etc_shells: &str,
    dans_un_bac: bool,
    connexion: bool,
    executable: &dyn Fn(&Path) -> bool,
) -> Vec<Lancement> {
    if dans_un_bac {
        return Vec::new();
    }
    let mut lancements: Vec<Lancement> = Vec::new();
    let proposer = |chemin: PathBuf, lancements: &mut Vec<Lancement>| {
        let Some(nom) = chemin.file_name().and_then(OsStr::to_str) else {
            return;
        };
        if !chemin.is_absolute() || PAS_DES_SHELLS.contains(&nom) || !executable(&chemin) {
            return;
        }
        // `/bin/bash` et `/usr/bin/bash` sont souvent le même fichier, et
        // `/etc/shells` les cite tous deux : un par nom suffit. Par nom, pas
        // par fichier : `/bin/sh` est d'ordinaire un lien vers `dash` ou
        // `bash`, qu'il ne doit pas faire disparaître de la liste.
        if lancements.iter().any(|l| l.shell.nom == nom) {
            return;
        }
        let Some(texte) = chemin.to_str() else {
            return;
        };
        let mut lancement = Lancement::nouveau(texte, nom, chemin.clone());
        if connexion {
            lancement = lancement.avec(&["-l"]);
        }
        lancements.push(lancement);
    };
    let candidats = shell_utilisateur.map(PathBuf::from).into_iter().chain(
        etc_shells
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(PathBuf::from),
    );
    for chemin in candidats {
        // `sh` n'est proposé que s'il est le shell de l'utilisateur, ou faute
        // de mieux (plus bas).
        let est_sh = chemin.file_name() == Some(OsStr::new("sh"));
        if est_sh && shell_utilisateur != Some(chemin.as_os_str()) {
            continue;
        }
        proposer(chemin, &mut lancements);
    }
    // Sans rien de tout cela, il reste le shell que tout Unix a.
    if lancements.is_empty() {
        proposer(PathBuf::from("/bin/sh"), &mut lancements);
    }
    if let Some(premier) = lancements.first_mut() {
        premier.shell.defaut = true;
    }
    lancements
}

/// Distributions WSL que l'on ne propose pas : les machines de service de
/// Docker Desktop, où il n'y a rien à faire à la main.
#[cfg(any(windows, test))]
const WSL_DE_SERVICE: &[&str] = &["docker-desktop", "docker-desktop-data"];

/// Les noms rendus par `wsl.exe --list --quiet` : du texte UTF-16, un nom
/// par ligne.
#[cfg(any(windows, test))]
fn noms_wsl(sortie: &[u8]) -> Vec<String> {
    let unites: Vec<u16> = sortie
        .as_chunks::<2>()
        .0
        .iter()
        .map(|paire| u16::from_le_bytes(*paire))
        .collect();
    String::from_utf16_lossy(&unites)
        .lines()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\0'))
        .filter(|nom| {
            // Un nom de distribution : lettres, chiffres, point, tiret,
            // souligné. Tout autre texte est un message de `wsl.exe` (aucune
            // distribution installée, composant absent), pas un nom.
            // Jamais de tiret en tête : `wsl.exe` y lirait une option.
            !nom.is_empty()
                && !nom.starts_with('-')
                && nom.len() <= 64
                && nom
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                && !WSL_DE_SERVICE.contains(nom)
        })
        .map(str::to_owned)
        .collect()
}

/// Les distributions WSL installées. Vide si WSL n'est pas là, ne répond pas
/// à temps, échoue ou n'a aucune distribution.
///
/// La réponse vaut quelques secondes : la liste des shells se demande sans
/// accord, et chaque question lance `wsl.exe`. Une page qui la poserait en
/// boucle n'en lance qu'un à la fois, puis relit la réponse.
#[cfg(windows)]
fn distributions_wsl(systeme: &Path) -> Vec<String> {
    use std::sync::{Mutex, PoisonError};
    use std::time::{Duration, Instant};

    const VALIDITE: Duration = Duration::from_secs(5);
    static DERNIERE: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);

    // Le verrou est tenu pendant la question : les demandes simultanées
    // attendent la réponse au lieu de lancer chacune leur `wsl.exe`.
    let mut derniere = DERNIERE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((quand, noms)) = derniere.as_ref() {
        if quand.elapsed() < VALIDITE {
            return noms.clone();
        }
    }
    let noms = interroger_wsl(systeme);
    *derniere = Some((Instant::now(), noms.clone()));
    noms
}

/// Demande à `wsl.exe` ses distributions.
#[cfg(windows)]
fn interroger_wsl(systeme: &Path) -> Vec<String> {
    use std::io::Read as _;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    if !systeme.join("wsl.exe").is_file() {
        return Vec::new();
    }
    let Ok(mut enfant) = crate::systeme_windows::commande("wsl")
        .args(["--list", "--quiet"])
        // Posée, cette variable fait répondre `wsl.exe` en UTF-8 au lieu de
        // l'UTF-16 que `noms_wsl` attend.
        .env_remove("WSL_UTF8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Vec::new();
    };
    // `wsl.exe` peut tarder (service à réveiller) : pas plus de trois
    // secondes pour une liste, qui tient de loin dans le tampon du tube.
    let limite = Instant::now() + Duration::from_secs(3);
    loop {
        match enfant.try_wait() {
            Ok(Some(etat)) if etat.success() => break,
            Ok(None) if Instant::now() < limite => std::thread::sleep(Duration::from_millis(50)),
            // Échec, délai passé ou attente impossible : pas de liste.
            _ => {
                let _ = enfant.kill();
                let _ = enfant.wait();
                return Vec::new();
            }
        }
    }
    let mut sortie = Vec::new();
    if let Some(mut tube) = enfant.stdout.take() {
        let _ = tube.read_to_end(&mut sortie);
    }
    noms_wsl(&sortie)
}

/// Les shells d'un poste Windows : `PowerShell` 7 s'il est installé, Windows
/// `PowerShell`, l'invite de commandes (`cmd`), Git Bash s'il est installé, puis une
/// entrée par distribution WSL.
///
/// Tous les chemins partent du répertoire système que Windows donne, jamais
/// d'une variable d'environnement que l'utilisateur ou un programme aurait
/// pu changer.
#[cfg(any(windows, test))]
fn shells_windows(
    systeme: &Path,
    distributions: &[String],
    existe: &dyn Fn(&Path) -> bool,
) -> Vec<Lancement> {
    // `C:\Windows\System32` : le lecteur du système est deux crans plus haut.
    let programmes = systeme
        .ancestors()
        .nth(2)
        .map(|racine| racine.join("Program Files"));
    let mut lancements: Vec<Lancement> = Vec::new();
    let mut proposer = |lancement: Lancement| {
        if existe(&lancement.programme) {
            lancements.push(lancement);
        }
    };
    if let Some(programmes) = &programmes {
        proposer(
            Lancement::nouveau(
                "pwsh",
                "PowerShell 7",
                programmes.join("PowerShell").join("7").join("pwsh.exe"),
            )
            .avec(&["-NoLogo"]),
        );
    }
    proposer(
        Lancement::nouveau(
            "powershell",
            "Windows PowerShell",
            systeme
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe"),
        )
        .avec(&["-NoLogo"]),
    );
    proposer(Lancement::nouveau("cmd", "cmd", systeme.join("cmd.exe")));
    if let Some(programmes) = &programmes {
        proposer(
            Lancement::nouveau(
                "git-bash",
                "Git Bash",
                programmes.join("Git").join("bin").join("bash.exe"),
            )
            .avec(&["--login", "-i"]),
        );
    }
    let wsl = systeme.join("wsl.exe");
    for distribution in distributions {
        proposer(
            Lancement::nouveau(
                format!("{PREFIXE_WSL}{distribution}"),
                format!("WSL {distribution}"),
                wsl.clone(),
            )
            // `~` : le dossier personnel de la distribution, pas le dossier
            // Windows d'où l'on vient. En tête, et non `--cd ~` : le
            // `wsl.exe` livré avec Windows (Windows 10, Windows Server 2022)
            // ne connaît pas `--cd` et ne lit `~` qu'en premier argument.
            .avec(&["~", "--distribution", distribution]),
        );
    }
    if let Some(premier) = lancements.first_mut() {
        premier.shell.defaut = true;
    }
    lancements
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tout_executable(_: &Path) -> bool {
        true
    }

    fn ids(lancements: &[Lancement]) -> Vec<&str> {
        lancements.iter().map(|l| l.shell.id.as_str()).collect()
    }

    #[cfg(unix)]
    #[test]
    fn le_shell_de_l_utilisateur_vient_en_tete() {
        let l = shells_unix(
            Some(OsStr::new("/usr/bin/zsh")),
            "# commentaire\n/bin/sh\n/bin/bash\n/usr/bin/zsh\n",
            false,
            false,
            &tout_executable,
        );
        assert_eq!(ids(&l), ["/usr/bin/zsh", "/bin/bash"]);
        assert!(l[0].shell.defaut);
        assert!(!l[1].shell.defaut);
        assert_eq!(l[0].shell.nom, "zsh");
        assert_eq!(l[0].arguments, Vec::<OsString>::new());
    }

    #[cfg(unix)]
    #[test]
    fn un_shell_cite_deux_fois_n_apparait_qu_une_fois() {
        let l = shells_unix(
            None,
            "/bin/bash\n/usr/bin/bash\n/bin/rbash\n/usr/sbin/nologin\n/usr/bin/tmux\n",
            false,
            false,
            &tout_executable,
        );
        assert_eq!(ids(&l), ["/bin/bash"]);
    }

    #[cfg(unix)]
    #[test]
    fn sans_rien_d_autre_il_reste_sh() {
        let l = shells_unix(None, "", false, false, &tout_executable);
        assert_eq!(ids(&l), ["/bin/sh"]);
        assert!(l[0].shell.defaut);
    }

    #[test]
    fn un_windows_sans_pseudo_console_le_dit_sans_accuser_le_shell() {
        let sans = || std::io::Error::new(std::io::ErrorKind::Unsupported, "absente");
        assert_eq!(
            format!("{:#}", erreur_de_lancement(sans(), "cmd", true)),
            WINDOWS_TROP_ANCIEN
        );
        assert_eq!(
            format!("{:#}", erreur_de_lancement(sans(), "bash", false)),
            "Le shell bash n'a pas démarré: absente"
        );
    }

    #[cfg(unix)]
    #[test]
    fn sh_reste_propose_quand_c_est_le_shell_de_l_utilisateur() {
        let l = shells_unix(
            Some(OsStr::new("/bin/sh")),
            "/bin/sh\n/usr/bin/sh\n/bin/bash\n/usr/bin/systemd-home-fallback-shell\n",
            false,
            false,
            &tout_executable,
        );
        assert_eq!(ids(&l), ["/bin/sh", "/bin/bash"]);
    }

    /// Sur le vrai système : `/bin/sh` est d'ordinaire un lien vers `dash` ou
    /// `bash`. Dédoublonner par fichier faisait prendre à `sh` la place de sa
    /// cible, puis `sh` était retiré : le shell désigné disparaissait.
    #[cfg(unix)]
    #[test]
    fn sh_ne_fait_pas_disparaitre_le_shell_qu_il_designe() {
        let Ok(etc_shells) = std::fs::read_to_string("/etc/shells") else {
            return;
        };
        let proposes = shells_unix(None, &etc_shells, false, false, &executable);
        let noms: Vec<&str> = proposes.iter().map(|l| l.shell.nom.as_str()).collect();
        for ligne in etc_shells.lines().map(str::trim) {
            let chemin = Path::new(ligne);
            let Some(nom) = chemin.file_name().and_then(OsStr::to_str) else {
                continue;
            };
            if ligne.starts_with('#')
                || !chemin.is_absolute()
                || nom == "sh"
                || PAS_DES_SHELLS.contains(&nom)
                || !executable(chemin)
            {
                continue;
            }
            assert!(noms.contains(&nom), "{nom} manque : {noms:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn un_shell_absent_ou_relatif_n_est_pas_propose() {
        let l = shells_unix(
            Some(OsStr::new("zsh")),
            "/opt/absent/fish\n/bin/bash\n",
            false,
            false,
            &|p| p != Path::new("/opt/absent/fish"),
        );
        assert_eq!(ids(&l), ["/bin/bash"]);
    }

    #[cfg(unix)]
    #[test]
    fn dans_un_bac_a_sable_aucun_shell_du_bac_n_est_propose() {
        assert!(shells_unix(
            Some(OsStr::new("/bin/bash")),
            "/bin/bash\n",
            true,
            false,
            &tout_executable
        )
        .is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn sous_macos_le_shell_est_un_shell_de_connexion() {
        let l = shells_unix(
            Some(OsStr::new("/bin/zsh")),
            "",
            false,
            true,
            &tout_executable,
        );
        assert_eq!(l[0].arguments, [OsString::from("-l")]);
    }

    fn utf16(texte: &str) -> Vec<u8> {
        texte.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn les_distributions_wsl_se_lisent_en_utf16() {
        let sortie = utf16("\u{feff}Ubuntu\r\nDebian-12\r\ndocker-desktop\r\n\r\n");
        assert_eq!(noms_wsl(&sortie), ["Ubuntu", "Debian-12"]);
    }

    #[test]
    fn un_message_de_wsl_n_est_pas_une_distribution() {
        let sortie =
            utf16("Le Sous-système Windows pour Linux n'a aucune distribution installée.\r\n");
        assert_eq!(noms_wsl(&sortie), Vec::<String>::new());
        assert_eq!(noms_wsl(&utf16("Ubuntu & calc\r\n")), Vec::<String>::new());
        // Un tiret en tête serait lu par `wsl.exe` comme une option.
        assert_eq!(
            noms_wsl(&utf16("--exec\r\n-u\r\nDebian-12\r\n")),
            ["Debian-12"]
        );
    }

    #[test]
    fn un_poste_windows_propose_ses_shells_et_ses_distributions() {
        let systeme = Path::new("C:/Windows/System32");
        let l = shells_windows(systeme, &["Ubuntu".to_owned()], &|p| {
            !p.ends_with("pwsh.exe") && !p.ends_with("bash.exe")
        });
        assert_eq!(ids(&l), ["powershell", "cmd", "wsl:Ubuntu"]);
        assert!(l[0].shell.defaut);
        assert_eq!(l[2].shell.nom, "WSL Ubuntu");
        assert_eq!(libelle(&l[2].shell.nom), "WSL Ubuntu (local)");
        assert_eq!(l[2].programme, systeme.join("wsl.exe"));
        assert_eq!(
            l[2].arguments,
            ["~", "--distribution", "Ubuntu"].map(OsString::from)
        );
    }

    #[test]
    fn powershell_7_passe_devant_s_il_est_installe() {
        let systeme = Path::new("C:/Windows/System32");
        let l = shells_windows(systeme, &[], &tout_executable);
        assert_eq!(ids(&l), ["pwsh", "powershell", "cmd", "git-bash"]);
        assert_eq!(
            l[0].programme,
            Path::new("C:/Program Files/PowerShell/7/pwsh.exe")
        );
        assert!(l[0].shell.defaut);
    }

    #[test]
    fn le_shell_incorpore_ne_se_trouve_qu_a_cote_de_l_application() {
        let dossier = std::env::temp_dir().join("avash-installe");
        let attendu = dossier.join(format!("avash-shell{}", std::env::consts::EXE_SUFFIX));
        let l = shell_incorpore(&dossier, &|p| p == attendu).unwrap();
        assert_eq!(l.shell.id, "avash-shell");
        assert_eq!(libelle(&l.shell.nom), "Shell Avash (local)");
        assert_eq!(l.programme, attendu);
        // Absent du paquet, il n'est pas proposé ; un dossier relatif se
        // lirait depuis le dossier courant : jamais.
        assert!(shell_incorpore(&dossier, &|_| false).is_none());
        assert!(shell_incorpore(Path::new("ici"), &tout_executable).is_none());
        assert!(shell_incorpore(Path::new(""), &tout_executable).is_none());
    }

    #[test]
    fn le_shell_incorpore_ne_lit_ni_n_ecrit_aucun_fichier_du_poste() {
        let l = shell_incorpore(&std::env::temp_dir(), &tout_executable).unwrap();
        assert_eq!(
            l.arguments,
            ["--norc", "--noprofile", "--no-config"].map(OsString::from)
        );
        // `HISTFILE` vide : aucun fichier d'historique. Sans la variable, le
        // shell en écrirait un dans le dossier personnel.
        assert!(l
            .environnement
            .contains(&(OsString::from("HISTFILE"), OsString::new())));
        assert!(l.environnement.iter().any(|(nom, _)| nom == "PS1"));
    }

    #[test]
    fn le_shell_incorpore_vient_apres_ceux_du_poste_et_avant_wsl() {
        let incorpore = || shell_incorpore(&std::env::temp_dir(), &tout_executable);
        let systeme = Path::new("C:/Windows/System32");
        let poste = shells_windows(systeme, &["Ubuntu".to_owned()], &|p| {
            !p.ends_with("pwsh.exe") && !p.ends_with("bash.exe")
        });
        let l = avec_le_shell_incorpore(poste.clone(), incorpore());
        assert_eq!(ids(&l), ["powershell", "cmd", "avash-shell", "wsl:Ubuntu"]);
        // Le shell du poste reste celui que l'on propose d'abord.
        assert_eq!(
            l.iter().map(|l| l.shell.defaut).collect::<Vec<_>>(),
            [true, false, false, false]
        );
        // Sans shell livré, la liste du poste est rendue telle quelle.
        assert_eq!(
            ids(&avec_le_shell_incorpore(poste, None)),
            ["powershell", "cmd", "wsl:Ubuntu"]
        );
        // Seul, il est proposé d'abord : un poste sans aucun shell en a un.
        let seul = avec_le_shell_incorpore(Vec::new(), incorpore());
        assert_eq!(ids(&seul), ["avash-shell"]);
        assert!(seul[0].shell.defaut);
    }

    fn env(paires: &[(&str, &str)]) -> impl Iterator<Item = (OsString, OsString)> {
        paires
            .iter()
            .map(|(n, v)| (OsString::from(n), OsString::from(v)))
            .collect::<Vec<_>>()
            .into_iter()
    }

    fn noms(liste: &[OsString]) -> Vec<&str> {
        liste.iter().filter_map(|n| n.to_str()).collect()
    }

    #[test]
    fn aucune_variable_d_avash_ne_passe_au_shell() {
        for systeme in [Systeme::Linux, Systeme::Macos, Systeme::Windows] {
            let (ajouts, sans) = environnement_pour(
                env(&[
                    ("PATH", "/usr/bin"),
                    ("AVASH_E2E_TERMINAL_LOCAL", "1"),
                    ("AVASH_TROUSSEAU", "memoire"),
                    ("avash_e2e_dossier_doc", "/tmp/x"),
                    // Ni le préfixe seul au milieu d'un nom, ni un nom voisin.
                    ("MON_AVASH_X", "1"),
                    ("AVASHX", "1"),
                ]),
                systeme,
            );
            let sans = noms(&sans);
            for nom in [
                "AVASH_E2E_TERMINAL_LOCAL",
                "AVASH_TROUSSEAU",
                "avash_e2e_dossier_doc",
            ] {
                assert!(sans.contains(&nom), "{nom} passerait au shell");
            }
            assert!(!sans.contains(&"MON_AVASH_X") && !sans.contains(&"AVASHX"));
            assert!(!sans.contains(&"PATH"));
            assert!(ajouts.iter().all(|(nom, _)| !variable_d_avash(nom)));
        }
    }

    #[test]
    fn les_terminaux_ouverts_sont_plafonnes_et_une_fin_rend_sa_place() {
        static COMPTEUR: AtomicUsize = AtomicUsize::new(0);
        let mut places: Vec<Place> = (0..3)
            .map(|_| Place::prendre(&COMPTEUR, 3).expect("place libre"))
            .collect();
        assert!(Place::prendre(&COMPTEUR, 3).is_none(), "plafond dépassé");
        assert_eq!(
            COMPTEUR.load(Ordering::Acquire),
            3,
            "un refus ne compte pas"
        );
        drop(places.pop());
        assert_eq!(COMPTEUR.load(Ordering::Acquire), 2);
        let reprise = Place::prendre(&COMPTEUR, 3);
        assert!(reprise.is_some(), "la place rendue ne se reprend pas");
        drop(reprise);
        assert_eq!(COMPTEUR.load(Ordering::Acquire), 2);
    }

    #[test]
    fn hors_appimage_seules_les_variables_de_l_application_partent() {
        let (ajouts, sans) = environnement_pour(
            env(&[
                ("PATH", "/usr/bin"),
                ("GTK_THEME", "Adwaita:dark"),
                ("LD_LIBRARY_PATH", "/opt/lib"),
                ("PYTHONHOME", "/opt/python"),
            ]),
            Systeme::Linux,
        );
        assert_eq!(noms(&sans), PROPRES_A_L_APPLICATION);
        assert_eq!(
            ajouts,
            [
                ("TERM".into(), "xterm-256color".into()),
                ("COLORTERM".into(), "truecolor".into())
            ]
        );
        // Windows n'a pas de type de terminal à annoncer.
        let (ajouts, _) = environnement_pour(env(&[("PATH", "C:/x")]), Systeme::Windows);
        assert_eq!(ajouts, Vec::<(OsString, OsString)>::new());
    }

    #[test]
    fn sous_macos_un_shell_sans_locale_recoit_l_utf_8() {
        let lang = |paires: &[(&str, &str)]| {
            environnement_pour(env(paires), Systeme::Macos)
                .0
                .into_iter()
                .find(|(n, _)| n == "LANG")
                .map(|(_, v)| v)
        };
        assert_eq!(lang(&[("PATH", "/usr/bin")]), Some("en_US.UTF-8".into()));
        assert_eq!(lang(&[("LANG", "")]), Some("en_US.UTF-8".into()));
        // Une locale déjà choisie se garde, quelle que soit la variable.
        for choisie in ["LANG", "LC_ALL", "LC_CTYPE"] {
            assert_eq!(lang(&[(choisie, "fr_FR.UTF-8")]), None, "{choisie}");
        }
        // Linux pose la sienne à l'ouverture de session.
        let (ajouts, _) = environnement_pour(env(&[("PATH", "/usr/bin")]), Systeme::Linux);
        assert!(!ajouts.iter().any(|(n, _)| n == "LANG"));
    }

    #[cfg(unix)]
    #[test]
    fn depuis_une_appimage_les_listes_de_dossiers_perdent_ceux_de_l_image() {
        let image = "/tmp/.mount_Avash1";
        let (ajouts, sans) = environnement_pour(
            env(&[
                ("APPDIR", image),
                (
                    "PATH",
                    "/tmp/.mount_Avash1/usr/bin/:/tmp/.mount_Avash1/usr/sbin/:/usr/local/bin:/usr/bin",
                ),
                // Le lanceur ajoute l'ancienne valeur, vide ici : l'entrée
                // vide qui reste désignerait le dossier courant.
                (
                    "LD_LIBRARY_PATH",
                    "/tmp/.mount_Avash1/usr/lib/:/tmp/.mount_Avash1/lib64/:",
                ),
                ("PYTHONHOME", "/tmp/.mount_Avash1/usr/"),
                ("PYTHONDONTWRITEBYTECODE", "1"),
                (
                    "PYTHONPATH",
                    "/tmp/.mount_Avash1/usr/share/pyshared/:/home/u/py",
                ),
                (
                    "GSETTINGS_SCHEMA_DIR",
                    "/tmp/.mount_Avash1/usr/share/glib-2.0/schemas/:",
                ),
                ("QT_PLUGIN_PATH", "/usr/lib/qt/plugins"),
                // Un greffon du lanceur que les listes ne nomment pas.
                (
                    "GST_PLUGIN_SCANNER_1_0",
                    "/tmp/.mount_Avash1/usr/lib/gstreamer1.0/gst-plugin-scanner",
                ),
                ("GREFFON_INCONNU", "/opt/outil:/tmp/.mount_Avash1/usr/greffon"),
                ("EDITOR", "vim"),
            ]),
            Systeme::Linux,
        );
        let sans = noms(&sans);
        assert!(ajouts.contains(&("GREFFON_INCONNU".into(), "/opt/outil".into())));
        assert!(!sans.contains(&"EDITOR") && !ajouts.iter().any(|(n, _)| n == "EDITOR"));
        for nom in [
            "LD_LIBRARY_PATH",
            "PYTHONHOME",
            "PYTHONDONTWRITEBYTECODE",
            "GSETTINGS_SCHEMA_DIR",
            "GST_PLUGIN_SCANNER_1_0",
        ] {
            assert!(sans.contains(&nom), "{nom} devait partir : {sans:?}");
        }
        assert!(ajouts.contains(&("PATH".into(), "/usr/local/bin:/usr/bin".into())));
        assert!(ajouts.contains(&("PYTHONPATH".into(), "/home/u/py".into())));
        // Sans rien de l'image, la variable reste telle qu'elle est.
        assert!(!sans.contains(&"QT_PLUGIN_PATH"));
        assert!(!ajouts.iter().any(|(n, _)| n == "QT_PLUGIN_PATH"));
    }

    #[cfg(unix)]
    #[test]
    fn depuis_une_appimage_le_shell_ne_recoit_rien_de_l_image() {
        let (ajouts, sans) = environnement_du_shell(env(&[
            ("APPDIR", "/tmp/.mount_Avash1"),
            ("APPIMAGE", "/home/u/Avash.AppImage"),
            ("GTK_PATH", "/tmp/.mount_Avash1/usr/lib/gtk-3.0"),
            ("LD_PRELOAD", "/usr/lib/libwayland-client.so.0"),
            (
                "XDG_DATA_DIRS",
                "/tmp/.mount_Avash1/usr/share:/usr/share:/usr/local/share",
            ),
        ]));
        let sans = noms(&sans);
        for nom in ["APPDIR", "APPIMAGE", "GTK_PATH", "LD_PRELOAD"] {
            assert!(sans.contains(&nom), "{nom} devait partir : {sans:?}");
        }
        // Absente de l'environnement, elle n'a pas à être retirée.
        assert!(!sans.contains(&"GIO_EXTRA_MODULES"));
        assert!(ajouts.contains(&("XDG_DATA_DIRS".into(), "/usr/share:/usr/local/share".into())));
    }

    #[test]
    fn des_dossiers_de_donnees_tous_dans_l_image_sont_retires() {
        let (ajouts, sans) = environnement_du_shell(env(&[
            ("APPDIR", "/tmp/.mount_Avash1"),
            ("XDG_DATA_DIRS", "/tmp/.mount_Avash1/usr/share"),
        ]));
        assert!(noms(&sans).contains(&"XDG_DATA_DIRS"));
        assert!(!ajouts.iter().any(|(n, _)| n == "XDG_DATA_DIRS"));
    }

    #[test]
    fn un_identifiant_inconnu_est_refuse() {
        let Err(e) = ouvrir(Some("/bin/programme-que-la-page-invente"), 80, 24) else {
            panic!("un shell hors liste a été lancé");
        };
        assert!(e.to_string().contains("n'est pas proposé"), "{e}");
    }

    /// Sans identifiant, le shell que le poste propose d'abord s'ouvre, sous
    /// le libellé qu'aucun alias d'hôte ne peut porter.
    #[cfg(unix)]
    #[tokio::test]
    async fn sans_identifiant_le_shell_par_defaut_s_ouvre() {
        let Some(defaut) = lister().into_iter().next() else {
            return;
        };
        assert!(defaut.defaut);
        let mut s = ouvrir(None, 80, 24).unwrap();
        assert_eq!(s.label, format!("{} (local)", defaut.nom));
        s.in_tx
            .send(b"echo marque | tr a-z A-Z\n".to_vec())
            .await
            .unwrap();
        let vu = lire_jusqu_a(&mut s.out_rx, "MARQUE").await;
        assert!(vu.contains("MARQUE"), "{vu:?}");
    }

    /// Lit la sortie jusqu'à y trouver `attendu`, ou jusqu'à sa fin.
    #[cfg(unix)]
    async fn lire_jusqu_a(
        out_rx: &mut tokio::sync::mpsc::Receiver<Vec<u8>>,
        attendu: &str,
    ) -> String {
        let mut vu = String::new();
        let lecture = async {
            while let Some(octets) = out_rx.recv().await {
                vu.push_str(&String::from_utf8_lossy(&octets));
                if vu.contains(attendu) {
                    break;
                }
            }
        };
        let _ = tokio::time::timeout(std::time::Duration::from_secs(20), lecture).await;
        vu
    }

    /// Une session sur `/bin/sh`, sans passer par la liste du poste : l'essai
    /// ne dépend ni du shell de qui le lance ni de `/etc/shells`.
    #[cfg(unix)]
    fn session_sh() -> SessionLocale {
        let mut commande = Commande::nouvelle("/bin/sh");
        commande.environnement = vec![("PS1".into(), "pret> ".into())];
        let session = avash_pty::lancer(&commande, Taille::bornee(100, 30)).unwrap();
        let (in_tx, in_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
        let (out_tx, out_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
        let (resize_tx, resize_rx) = tokio::sync::mpsc::channel::<(u32, u32)>(8);
        let place = Place::prendre(&TERMINAUX_OUVERTS, TERMINAUX_AU_PLUS).unwrap();
        lancer_fils(session, place, in_rx, out_tx, resize_rx).unwrap();
        SessionLocale {
            in_tx,
            out_rx,
            resize_tx,
            label: "sh".into(),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn une_session_lit_ecrit_et_change_de_taille() {
        let mut s = session_sh();
        let vu = lire_jusqu_a(&mut s.out_rx, "pret> ").await;
        assert!(vu.contains("pret> "), "pas d'invite : {vu:?}");
        s.in_tx.send(b"stty size\n".to_vec()).await.unwrap();
        let vu = lire_jusqu_a(&mut s.out_rx, "30 100").await;
        assert!(vu.contains("30 100"), "taille de départ : {vu:?}");
        s.resize_tx.send((120, 40)).await.unwrap();
        // Le redimensionnement passe par un autre fil : le redemander tant
        // qu'il n'est pas vu.
        let mut vu = String::new();
        for _ in 0..50 {
            s.in_tx.send(b"stty size\n".to_vec()).await.unwrap();
            vu = lire_jusqu_a(&mut s.out_rx, "pret> ").await;
            if vu.contains("40 120") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(vu.contains("40 120"), "nouvelle taille : {vu:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn la_fin_du_shell_ferme_la_sortie_apres_son_dernier_mot() {
        let mut s = session_sh();
        let _ = lire_jusqu_a(&mut s.out_rx, "pret> ").await;
        s.in_tx
            .send(b"echo dernier-mot; exit\n".to_vec())
            .await
            .unwrap();
        let mut vu = String::new();
        let fin = tokio::time::timeout(std::time::Duration::from_secs(20), async {
            while let Some(octets) = s.out_rx.recv().await {
                vu.push_str(&String::from_utf8_lossy(&octets));
            }
        })
        .await;
        assert!(fin.is_ok(), "la sortie ne se ferme pas : {vu:?}");
        // Deux fois : l'écho de la frappe, puis la sortie de la commande.
        assert!(vu.matches("dernier-mot").count() >= 2, "sortie : {vu:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn lacher_le_clavier_arrete_le_shell() {
        let mut s = session_sh();
        let _ = lire_jusqu_a(&mut s.out_rx, "pret> ").await;
        s.in_tx.send(b"echo \"pid=$$\"\n".to_vec()).await.unwrap();
        let vu = lire_jusqu_a(&mut s.out_rx, "pret> ").await;
        let pid: i32 = vu
            .split("pid=")
            .last()
            .and_then(|r| r.split_once(['\r', '\n']))
            .and_then(|(n, _)| n.parse().ok())
            .unwrap_or_else(|| panic!("numéro du shell introuvable : {vu:?}"));
        drop(s.in_tx);
        let fin = tokio::time::timeout(std::time::Duration::from_secs(20), async {
            while s.out_rx.recv().await.is_some() {}
        })
        .await;
        assert!(fin.is_ok(), "la sortie ne se ferme pas");
        // La sortie se ferme dès le raccrochage ; le shell, lui, finit et est
        // récolté par le fil d'attente dans l'instant qui suit.
        let proc = std::path::PathBuf::from(format!("/proc/{pid}"));
        if cfg!(target_os = "linux") {
            for _ in 0..100 {
                if !proc.exists() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            assert!(!proc.exists(), "le shell survit à l'onglet");
        }
    }
    /// Une commande qui ne lit pas son entrée, un collage qui remplit le
    /// terminal : l'écriture attend. Fermer l'onglet raccroche quand même le
    /// shell, qui n'exécutera pas le collage plus tard.
    #[cfg(unix)]
    #[tokio::test]
    async fn fermer_l_onglet_raccroche_meme_avec_un_collage_en_attente() {
        let mut s = session_sh();
        let _ = lire_jusqu_a(&mut s.out_rx, "pret> ").await;
        s.in_tx.send(b"echo \"pid=$$\"\n".to_vec()).await.unwrap();
        let vu = lire_jusqu_a(&mut s.out_rx, "pret> ").await;
        let pid: i32 = vu
            .split("pid=")
            .last()
            .and_then(|r| r.split_once(['\r', '\n']))
            .and_then(|(n, _)| n.parse().ok())
            .unwrap_or_else(|| panic!("numéro du shell introuvable : {vu:?}"));
        // Sans écho : rien ne revient, le fil de lecture n'a rien à envoyer
        // et ne verrait pas, lui, que l'onglet est parti.
        s.in_tx
            .send(b"stty -echo; sleep 600\n".to_vec())
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let collage = b"echo ne-doit-jamais-tourner\n".repeat(4096);
        for _ in 0..8 {
            let _ = s.in_tx.try_send(collage.clone());
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        drop(s);
        if cfg!(target_os = "linux") {
            let proc = std::path::PathBuf::from(format!("/proc/{pid}"));
            for _ in 0..100 {
                if !proc.exists() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            assert!(!proc.exists(), "le shell survit à l'onglet");
        }
    }
}
