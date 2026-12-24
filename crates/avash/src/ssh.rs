//! Moteur SSH : exécution de commandes et PTY interactif (entrée standard,
//! redimensionnement, vérification stricte de `known_hosts`).

use crate::Verrou as _;
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;

/// Verdict d'une clé d'hôte présentée par un serveur, au regard de `known_hosts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerdictCle {
    /// Rien d'enregistré pour cet hôte : premier contact, la clé est à apprendre.
    PremierContact,
    /// La clé présentée figure parmi celles enregistrées.
    Connue,
    /// Des clés sont enregistrées pour cet hôte, mais aucune ne correspond.
    Changee { ligne: usize },
}

/// Compare la clé présentée à celles enregistrées pour cet hôte.
///
/// **L'algorithme n'entre volontairement pas en compte**, et c'est tout l'objet
/// de cette fonction. `check_known_hosts` de russh répond « hôte inconnu »
/// lorsque l'algorithme diffère :
///
/// ```text
/// match (pubkey.algorithm() == recorded.algorithm(), *pubkey == recorded) {
///     (true, true) => Ok(true), (true, false) => Err(KeyChanged), _ => Ok(false) }
/// ```
///
/// Un intercepteur n'avait donc qu'à annoncer un autre type de clé pour être
/// pris pour un premier contact, appris en silence, puis recevoir le mot de
/// passe. Ici, dès qu'une clé est enregistrée pour l'hôte, **toute clé
/// différente est un changement**, quel qu'en soit l'algorithme.
#[must_use]
pub fn juger_cle_hote(
    enregistrees: &[(usize, russh::keys::PublicKey)],
    presentee: &russh::keys::PublicKey,
) -> VerdictCle {
    let Some((premiere_ligne, _)) = enregistrees.first() else {
        return VerdictCle::PremierContact;
    };
    if enregistrees.iter().any(|(_, k)| k == presentee) {
        VerdictCle::Connue
    } else {
        VerdictCle::Changee {
            ligne: *premiere_ligne,
        }
    }
}

/// `~/.ssh/known_hosts` existe-t-il sans être lisible ?
///
/// russh renvoie une liste vide dès qu'il n'arrive pas à ouvrir le fichier
/// (droits retirés, remplacé par un répertoire, erreur d'E/S), ce que le reste
/// du code prendrait pour « hôte inconnu », et qui ferait accepter n'importe
/// quelle clé. On préfère refuser.
fn known_hosts_illisible() -> Option<String> {
    let chemin = chemin_known_hosts()?; // pas de répertoire personnel : signalé plus loin
    verdict_known_hosts_illisible(&chemin)
}

/// Le verdict à opposer à un `known_hosts` présent mais inexploitable, en
/// nommant la cause : la réparation diffère entre des droits retirés (`chmod`)
/// et un tube nommé, un socket ou un lien vers `/dev/null` (retirer, recréer).
/// `None` pour un fichier absent (premier contact) ou lisible. Seul le `stat`
/// décide : rien n'est ouvert, donc rien ne peut se bloquer.
fn verdict_known_hosts_illisible(chemin: &std::path::Path) -> Option<String> {
    let infos = std::fs::metadata(chemin).ok()?;
    if !infos.is_file() {
        return Some(
            "~/.ssh/known_hosts n'est pas un fichier ordinaire (tube nommé, socket, \
             périphérique ou répertoire) : impossible de vérifier l'identité du \
             serveur. Connexion refusée."
                .into(),
        );
    }
    if fichier_present_mais_illisible(chemin) {
        return Some(
            "~/.ssh/known_hosts existe mais n'est pas lisible (droits du fichier ?) : \
             impossible de vérifier l'identité du serveur. Connexion refusée."
                .into(),
        );
    }
    None
}

/// Le fichier `known_hosts`, résolu une seule fois pour tout le monde.
///
/// russh résout ce chemin avec `std::env::home_dir()`, qui sous Windows lit
/// `USERPROFILE` alors que `dirs::home_dir()` interroge le profil système : les
/// deux peuvent différer, et la vérification porterait sur un autre fichier que
/// celui lu par russh. On lui passe donc le chemin explicitement.
///
/// Public pour que les tests visent le même fichier que le code.
#[must_use]
pub fn chemin_known_hosts() -> Option<std::path::PathBuf> {
    crate::repertoire_personnel().map(|h| h.join(".ssh").join("known_hosts"))
}

/// `chemin` est-il un fichier ORDINAIRE, sur lequel une lecture rend la main ?
///
/// Sous Unix, ouvrir un tube nommé en lecture suspend l'appelant tant qu'aucun
/// écrivain ne se présente. Ces lectures partent de `check_server_key`, un
/// handler async : le fil tokio de la négociation SSH resterait figé sans délai.
///
/// `metadata` (un `stat`) n'ouvre rien. Tout ce qui n'est pas un fichier
/// ordinaire (tube, socket, périphérique, `/dev/null`) est écarté sans être
/// ouvert, et la connexion est refusée plutôt que toute clé acceptée.
fn est_fichier_ordinaire(chemin: &std::path::Path) -> bool {
    std::fs::metadata(chemin).is_ok_and(|infos| infos.is_file())
}

/// Le contenu d'un fichier `known_hosts`, vide s'il est absent.
///
/// Rien n'est ouvert qui ne soit un fichier ordinaire : lire un tube nommé
/// figerait le fil tokio de la négociation. Un fichier présent mais
/// inexploitable est une erreur, que l'appelant oppose à la connexion.
fn lire_known_hosts(chemin: &std::path::Path) -> std::result::Result<String, String> {
    if !chemin.exists() {
        return Ok(String::new());
    }
    if !est_fichier_ordinaire(chemin) {
        return Err(format!(
            "{} n'est pas un fichier ordinaire : impossible de vérifier l'identité \
             du serveur. Connexion refusée.",
            chemin.display()
        ));
    }
    texte_de_known_hosts(chemin).map_err(|e| {
        format!(
            "Lecture de {} impossible ({e}) : impossible de vérifier l'identité du \
             serveur. Connexion refusée.",
            chemin.display()
        )
    })
}

/// Le texte d'un `known_hosts`, dont les clés sont en ASCII. Un commentaire en
/// Latin-1 n'empêche pas de les lire. Les octets nuls se sautent : une coupure de
/// courant en laisse en fin de fichier, et le `>>` de `PowerShell` écrit en UTF-16
/// des lignes que `ssh` ignorerait, mais dont la clé épingle quand même son hôte.
fn texte_de_known_hosts(chemin: &std::path::Path) -> std::io::Result<String> {
    let mut octets = std::fs::read(chemin)?;
    if octets.contains(&0) {
        // La marque d'ordre d'un fichier tout en UTF-16 collerait au premier nom.
        if octets.starts_with(&[0xFF, 0xFE]) || octets.starts_with(&[0xFE, 0xFF]) {
            octets.drain(..2);
        }
        octets.retain(|o| *o != 0);
    }
    Ok(String::from_utf8_lossy(&octets).into_owned())
}

/// Le `known_hosts` commun à tous les comptes, que `ssh(1)` lit aussi. Absent,
/// illisible ou spécial, il est ignoré : il appartient à l'administrateur, et
/// le fichier de l'utilisateur reste vérifié.
fn lire_known_hosts_global() -> (String, String) {
    let Some(chemin) = crate::known_hosts::chemin_global() else {
        return (String::new(), String::new());
    };
    let contenu = if est_fichier_ordinaire(&chemin) {
        texte_de_known_hosts(&chemin).unwrap_or_default()
    } else {
        String::new()
    };
    (contenu, chemin.display().to_string())
}

/// Le chemin et le contenu du `known_hosts` de l'utilisateur, ou le refus à
/// opposer s'il est présent mais inexploitable ou sans répertoire personnel.
fn known_hosts_de_l_utilisateur() -> std::result::Result<(PathBuf, String), String> {
    if let Some(verdict) = known_hosts_illisible() {
        return Err(verdict);
    }
    let chemin = chemin_known_hosts().ok_or_else(|| {
        "Répertoire personnel introuvable : impossible de vérifier l'identité du \
         serveur. Connexion refusée."
            .to_owned()
    })?;
    let contenu = lire_known_hosts(&chemin)?;
    Ok((chemin, contenu))
}

/// Les types de clé déjà enregistrés pour `hote:port`, fichier commun compris.
/// Vide si un fichier ne se lit pas : la vérification le refusera ensuite. Quand
/// les fichiers déclarés remplacent celui de l'utilisateur et connaissent l'hôte,
/// eux seuls comptent : le type négocié doit être celui de la clé qu'ils épinglent.
fn types_de_cle_connus(hote: &str, port: u16, regles: &ReglesSsh) -> Vec<russh::keys::Algorithm> {
    let hote = hote.to_ascii_lowercase();
    let types = |contenu: &str| crate::known_hosts::types_enregistres(contenu, &hote, port);
    let mut connus = types(&lire_known_hosts_global().0);
    for fichier in &regles.autres_known_hosts {
        connus.extend(lire_known_hosts(fichier).map_or_default(|c| types(&c)));
    }
    if !regles.known_hosts_remplace || connus.is_empty() {
        connus.extend(known_hosts_de_l_utilisateur().map_or_default(|(_, c)| types(&c)));
    }
    connus
}

/// Ce que disent les `known_hosts` (celui de l'utilisateur, puis le fichier
/// commun) de la clé présentée par un hôte.
struct Jugement {
    verdict: VerdictCle,
    /// Où une autorité de certification couvre l'hôte, s'il y en a une.
    autorite: Option<String>,
    /// Les clés enregistrées viennent-elles du fichier de l'utilisateur ?
    de_l_utilisateur: bool,
    /// La clé présentée est-elle dans le fichier commun, que
    /// `UserKnownHostsFile` ne remplace pas ?
    connue_du_commun: bool,
    chemin_global: String,
}

impl Jugement {
    /// Désigne la ligne `ligne` du fichier d'où vient le verdict.
    fn ou(&self, ligne: usize) -> String {
        designer(ligne, self.de_l_utilisateur, &self.chemin_global)
    }
}

fn designer(ligne: usize, de_l_utilisateur: bool, chemin_global: &str) -> String {
    if de_l_utilisateur {
        format!("ligne {ligne} de ~/.ssh/known_hosts")
    } else {
        format!("ligne {ligne} de {chemin_global}")
    }
}

/// Juge la clé `cle` présentée par `hote:port` (`hote` en minuscules) au
/// regard de `contenu` (le `known_hosts` de l'utilisateur) et du fichier
/// commun. Rend le refus à opposer pour une clé révoquée ou une ligne
/// illisible ; `affiche` nomme l'hôte dans ces messages.
fn juger_dans_known_hosts(
    contenu: &str,
    hote: &str,
    port: u16,
    affiche: &str,
    cle: &russh::keys::PublicKey,
) -> std::result::Result<Jugement, String> {
    let perso = crate::known_hosts::examiner(contenu, hote, port, cle);
    let (contenu_global, chemin_global) = lire_known_hosts_global();
    let global = crate::known_hosts::examiner(&contenu_global, hote, port, cle);
    let ou = |ligne: Option<usize>, de_l_utilisateur| {
        ligne.map(|l| designer(l, de_l_utilisateur, &chemin_global))
    };
    if let Some(ligne) = ou(perso.revoquee, true).or_else(|| ou(global.revoquee, false)) {
        return Err(format!(
            "La clé présentée par {affiche} est révoquée (@revoked, {ligne}). \
             Connexion refusée."
        ));
    }
    if let Some(ligne) = ou(perso.illisible, true).or_else(|| ou(global.illisible, false)) {
        return Err(format!(
            "Clé illisible pour {affiche} ({ligne}) : impossible de vérifier \
             l'identité du serveur. Connexion refusée."
        ));
    }
    let autorite = ou(perso.autorite, true).or_else(|| ou(global.autorite, false));
    let de_l_utilisateur = !perso.enregistrees.is_empty();
    let connue_du_commun = global.enregistrees.iter().any(|(_, k)| k == cle);
    let mut enregistrees = perso.enregistrees;
    enregistrees.extend(global.enregistrees);
    Ok(Jugement {
        verdict: juger_cle_hote(&enregistrees, cle),
        autorite,
        de_l_utilisateur,
        connue_du_commun,
        chemin_global,
    })
}

/// À qui revient de remplacer une clé d'hôte changée.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Remplacement {
    /// L'utilisateur, dans la boîte native.
    Propose,
    /// L'utilisateur, à la main : `StrictHostKeyChecking yes` le demande.
    ALaMain,
    /// L'administrateur du poste : Avash n'écrit pas dans son fichier.
    Administrateur,
}

/// Le refus d'une clé changée. Le marqueur, qui propose de remplacer l'ancienne,
/// n'y est que si ce remplacement revient à la boîte native.
fn refus_de_cle_changee(cible: &str, empreinte: &str, ou: &str, qui: Remplacement) -> String {
    match qui {
        Remplacement::Propose => format!(
            "{HOST_KEY_CHANGED} LA CLÉ D'HÔTE A CHANGÉ pour {cible}.\n\n\
             Soit le serveur a été réinstallé, soit quelqu'un intercepte la connexion.\n\n\
             Nouvelle empreinte présentée :\n{empreinte}\n\n\
             Ancienne clé : {ou}."
        ),
        Remplacement::ALaMain => format!(
            "LA CLÉ D'HÔTE A CHANGÉ pour {cible}.\n\n\
             Soit le serveur a été réinstallé, soit quelqu'un intercepte la connexion.\n\n\
             Nouvelle empreinte présentée :\n{empreinte}\n\n\
             Ancienne clé : {ou}. `StrictHostKeyChecking yes` demande de la remplacer à la \
             main, une fois la nouvelle vérifiée."
        ),
        Remplacement::Administrateur => format!(
            "LA CLÉ D'HÔTE A CHANGÉ pour {cible}.\n\n\
             Soit le serveur a été réinstallé, soit quelqu'un intercepte la connexion.\n\n\
             Nouvelle empreinte présentée :\n{empreinte}\n\n\
             Ancienne clé : {ou}. Ce fichier est commun aux comptes de cet ordinateur : Avash \
             n'y touche pas, c'est à son administrateur de le corriger."
        ),
    }
}

/// Les clés refusées parce qu'elles en remplacent une autre, le temps que
/// l'utilisateur en décide : (hôte en minuscules, port, clé).
static CLES_REFUSEES: std::sync::Mutex<Vec<(String, u16, russh::keys::PublicKey)>> =
    std::sync::Mutex::new(Vec::new());

fn retenir_cle_refusee(hote: &str, port: u16, cle: &russh::keys::PublicKey) {
    /// Bien plus que d'onglets en attente d'une réponse.
    const MAX: usize = 64;
    let mut refusees = CLES_REFUSEES.verrou();
    let entree = (hote.to_owned(), port, cle.clone());
    refusees.retain(|e| *e != entree);
    if refusees.len() >= MAX {
        refusees.remove(0);
    }
    refusees.push(entree);
}

/// Le fichier est-il là sans qu'on puisse l'ouvrir ?
///
/// Séparé du chemin pour être exerçable sans toucher au `HOME` du processus,
/// que tous les tests partagent. C'est la différence entre refuser une clé
/// qu'on ne peut pas vérifier et l'apprendre en silence.
fn fichier_present_mais_illisible(chemin: &std::path::Path) -> bool {
    // On tente une vraie LECTURE, pas seulement l'ouverture : sous Unix, ouvrir
    // un répertoire réussit (c'est la lecture qui échoue). Un fichier vide se
    // lit sans erreur et n'est pas signalé : c'est un premier contact.
    if !chemin.exists() {
        return false;
    }
    // Écarté AVANT toute ouverture : un tube nommé sans écrivain bloquerait le
    // `File::open` ci-dessous pour toujours.
    if !est_fichier_ordinaire(chemin) {
        return true;
    }
    std::fs::File::open(chemin)
        .and_then(|mut f| {
            use std::io::Read as _;
            let mut octet = [0u8; 1];
            f.read(&mut octet).map(|_| ())
        })
        .is_err()
}

/// `whoami::username()` est faillible (compte système illisible, environnement
/// minimal). Un client SSH a toujours besoin d'un nom : on retombe sur `$USER`,
/// puis sur "user", plutôt que d'échouer.
#[must_use]
pub fn current_username() -> String {
    whoami::username()
        .ok()
        .or_else(|| std::env::var("USER").ok())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "user".to_string())
}

pub const PASSWORD_REQUIRED: &str = "[AVASH_PASSWORD_REQUIRED]";

/// Marqueur d'un mot de passe essayé puis refusé, quand le serveur en accepte
/// encore un : l'interface redemande alors la saisie en disant le refus, comme
/// OpenSSH, et borne elle-même le nombre d'essais. Distinct de
/// [`PASSWORD_REQUIRED`], qui ne naît que sans mot de passe : un refus ne doit
/// pas se lire comme un simple oubli de saisie.
pub const PASSWORD_REFUSED: &str = "[AVASH_PASSWORD_REFUSED]";

/// Marqueur placé en tête du message quand la clé d'hôte a CHANGÉ. L'interface
/// le reconnaît pour proposer d'oublier l'ancienne clé et réessayer.
pub const HOST_KEY_CHANGED: &str = "[AVASH_HOST_KEY_CHANGED]";

/// Longueur maximale d'un texte venu du réseau dans un message d'erreur.
const TEXTE_DISTANT_MAX: usize = 200;

/// Neutralise un texte fourni par la machine d'en face avant de l'insérer dans
/// un message destiné à l'interface.
///
/// Les marqueurs `[AVASH_…]` sont un canal de commande entre le cœur et
/// l'interface (`[AVASH_HOST_KEY_CHANGED]` propose d'oublier une clé d'hôte) :
/// un serveur hostile ne doit pas pouvoir en écrire un dans une invite
/// `keyboard-interactive`, ni envoyer de séquences ANSI au terminal. On coupe
/// donc à l'entrée : caractères de contrôle, marqueurs internes, longueur.
#[must_use]
pub fn texte_distant_sur(brut: &str) -> String {
    let sans_controle: String = brut
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let sans_marqueur = sans_marqueurs_internes(&sans_controle);
    let propre = sans_marqueur.trim();
    if propre.chars().count() <= TEXTE_DISTANT_MAX {
        return propre.to_string();
    }
    let garde: String = propre.chars().take(TEXTE_DISTANT_MAX).collect();
    format!("{}…", garde.trim_end())
}

/// Retire toute séquence `[AVASH_…]`, y compris mal formée : le préfixe seul
/// suffirait à un futur marqueur, on ne le laisse jamais repasser.
///
/// Le retrait se répète jusqu'à ce qu'il n'en reste aucune : retirer un
/// marqueur placé au milieu d'un autre (`[AV[AVASH_X]ASH_…]`) recolle sinon les
/// deux moitiés du second. Chaque passe raccourcit le texte : la boucle finit.
fn sans_marqueurs_internes(texte: &str) -> String {
    const DEBUT: &str = "[AVASH_";
    let mut courant = texte.to_owned();
    while courant.contains(DEBUT) {
        let mut sortie = String::with_capacity(courant.len());
        let mut reste = courant.as_str();
        while let Some(i) = reste.find(DEBUT) {
            sortie.push_str(&reste[..i]);
            let apres = &reste[i + DEBUT.len()..];
            // Un marqueur bien formé se referme sur `]` après des majuscules ;
            // on avale alors le tout. Sinon on n'avale que le préfixe.
            reste = match apres.find(']') {
                Some(j)
                    if apres[..j]
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c == '_') =>
                {
                    &apres[j + 1..]
                }
                _ => apres,
            };
        }
        sortie.push_str(reste);
        courant = sortie;
    }
    courant
}

#[derive(Clone)]
pub struct ClientAuth {
    pub user: String,
    /// Chemin de la clé privée (OpenSSH), la première présentée. Suivent les
    /// autres de `regles`, puis l'agent SSH.
    pub key_path: Option<PathBuf>,
    /// Effacé à sa libération, clones compris : une `String` ordinaire
    /// laisserait le mot de passe dans le tas, donc dans un vidage mémoire ou
    /// sur le swap.
    pub password: Option<zeroize::Zeroizing<String>>,
    pub regles: ReglesSsh,
}

/// Ce que `~/.ssh/config` dit de la vérification et des clés d'un hôte, au-delà
/// de sa fiche (voir [`crate::regles_dans`]).
#[allow(clippy::struct_excessive_bools)] // autant de directives `yes`/`no`
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReglesSsh {
    /// `HostKeyAlias` : le nom sous lequel `known_hosts` porte la clé.
    pub nom_de_cle: Option<String>,
    /// `StrictHostKeyChecking yes` : une clé inconnue se refuse, au lieu d'être
    /// apprise.
    pub cle_connue_exigee: bool,
    /// Les fichiers de `UserKnownHostsFile` autres que celui de l'utilisateur :
    /// une clé épinglée là compte, mais rien ne s'y écrit.
    pub autres_known_hosts: Vec<PathBuf>,
    /// `UserKnownHostsFile` est déclaré sans nommer le fichier de l'utilisateur :
    /// une clé connue de lui seul ne suffit plus devant ce que disent les
    /// fichiers déclarés, comme chez `ssh`.
    pub known_hosts_remplace: bool,
    /// `IdentitiesOnly yes` : l'agent ne présente que les clés déclarées.
    pub identites_seules: bool,
    /// Tous les `IdentityFile` de l'hôte, dans l'ordre : `ssh` les essaie tous,
    /// la fiche n'en montre qu'un.
    pub cles_declarees: Vec<PathBuf>,
    /// Aucun `IdentityFile`, pas même `none` : les clés usuelles de `~/.ssh`
    /// ([`CLES_USUELLES`]) s'essaient, comme chez `ssh`.
    pub cles_usuelles: bool,
    /// `IdentityAgent`.
    pub agent: Agent,
    /// `PubkeyAuthentication no` : aucune clé ne se présente.
    pub sans_cle: bool,
}

/// L'agent SSH d'un hôte.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Agent {
    /// Celui de la session (`SSH_AUTH_SOCK`, ou les agents de Windows).
    #[default]
    DuPoste,
    /// `IdentityAgent <chemin>` : celui de 1Password, de Secretive…
    Socket(PathBuf),
    /// `IdentityAgent none`.
    Aucun,
}

impl Agent {
    /// Ce que désigne une valeur d'`IdentityAgent` : `none`, `SSH_AUTH_SOCK`, une
    /// variable (`$NOM`) ou un chemin.
    pub(crate) fn declare(valeur: &str, chemin: impl Fn(&str) -> PathBuf) -> Self {
        if valeur.eq_ignore_ascii_case("none") {
            return Self::Aucun;
        }
        if valeur == "SSH_AUTH_SOCK" || valeur.is_empty() {
            return Self::DuPoste;
        }
        match valeur.strip_prefix('$').filter(|v| !v.starts_with('{')) {
            Some(nom) => std::env::var_os(nom).map_or(Self::Aucun, |v| Self::Socket(v.into())),
            None => Self::Socket(chemin(valeur)),
        }
    }
}

/// Les clés que `ssh` essaie quand l'hôte n'en déclare aucune, dans son ordre.
/// Celles sur jeton (`_sk`) demandent un geste et passent par l'agent.
const CLES_USUELLES: [&str; 3] = ["id_rsa", "id_ecdsa", "id_ed25519"];

/// Clés présentées au plus devant un mot de passe que le serveur accepte.
/// OpenSSH coupe au sixième refus (`MaxAuthTries`) : restent `password`, puis
/// `keyboard-interactive`, et une marge.
const CLES_AVANT_MOT_DE_PASSE: usize = 3;

/// Où en est une authentification : les clés déjà refusées et ce que le serveur
/// a dit, en refusant, accepter encore.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // des faits indépendants, pas un état
struct Essais {
    presentees: Vec<russh::keys::PublicKey>,
    /// Les méthodes du dernier refus ; vide tant qu'il n'y en a pas eu.
    methodes: Vec<&'static str>,
    /// Le serveur a coupé : plus rien ne se présente sur cette connexion.
    coupe: bool,
    /// Un facteur a été accepté, un autre est attendu : ce n'est pas un refus.
    partiel: bool,
    /// Un mot de passe attend son tour : les clés lui laissent de quoi passer.
    reserve: bool,
    /// Des clés n'ont pas été présentées, pour lui laisser ce tour.
    ecartees: bool,
}

/// Un refus qu'une seconde connexion peut encore renverser.
#[derive(Debug)]
struct RefusRejouable {
    message: String,
    /// Le mot de passe est refusé, mais des clés lui avaient laissé leur tour : les
    /// présenter toutes, sans lui. Sinon, l'inverse : les clés ont fait couper le
    /// serveur avant lui, qui se présente alors seul.
    par_cle: bool,
}

impl std::fmt::Display for RefusRejouable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RefusRejouable {}

/// Ce que la seconde connexion présente, si le refus se rejoue.
fn a_rejouer(refus: &anyhow::Error, auth: &ClientAuth) -> Option<ClientAuth> {
    let refus = refus.downcast_ref::<RefusRejouable>()?;
    let mut seconde = auth.clone();
    if refus.par_cle {
        seconde.password = None;
    } else {
        seconde.regles.sans_cle = true;
    }
    Some(seconde)
}

/// L'issue des deux connexions. Sans mot de passe, un second échec ne dirait que
/// « mot de passe nécessaire » : le premier, qui le dit refusé, vaut mieux.
fn trancher<T>(premier: anyhow::Error, seconde: Result<T>) -> Result<T> {
    let par_cle = premier
        .downcast_ref::<RefusRejouable>()
        .is_some_and(|r| r.par_cle);
    seconde.map_err(|e| if par_cle { premier } else { e })
}

/// Hôte, port, compte, et l'empreinte du mot de passe refusé.
type CleDePerime = (String, u16, String, u64);

/// Les mots de passe refusés par un serveur qu'une clé a ouvert ensuite. Ils ne
/// repartent plus de ce lancement : à chaque onglet et à chaque reconnexion, ils
/// finiraient par bannir l'adresse ou verrouiller le compte. Une empreinte
/// propre à ce processus, jamais le secret.
static PERIMES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<CleDePerime>>> =
    std::sync::LazyLock::new(std::sync::Mutex::default);

fn cle_de_perime(host: &str, port: u16, auth: &ClientAuth) -> Option<CleDePerime> {
    use std::hash::BuildHasher as _;
    static SEL: std::sync::LazyLock<std::collections::hash_map::RandomState> =
        std::sync::LazyLock::new(std::collections::hash_map::RandomState::new);
    let secret = auth.password.as_ref()?;
    Some((
        host.to_owned(),
        port,
        auth.user.clone(),
        SEL.hash_one(secret.as_str()),
    ))
}

/// `auth` sans son mot de passe, si ce serveur l'a déjà refusé.
fn sans_perime(host: &str, port: u16, auth: &ClientAuth) -> Option<ClientAuth> {
    let cle = cle_de_perime(host, port, auth)?;
    PERIMES.verrou().contains(&cle).then(|| {
        let mut auth = auth.clone();
        auth.password = None;
        auth
    })
}

impl Essais {
    /// Une clé de plus a-t-elle un sens ? Pas une déjà refusée, ni quand le
    /// serveur n'en prend plus (il attend le second facteur), ni aux dépens du
    /// mot de passe déjà connu, s'il l'accepte.
    fn admet(&mut self, cle: &russh::keys::PublicKey) -> bool {
        let utile = !self.coupe
            && (self.methodes.is_empty() || self.methodes.contains(&"publickey"))
            && !self.presentee(cle);
        let reserve = self.reserve
            && self.presentees.len() >= CLES_AVANT_MOT_DE_PASSE
            && reclame_un_mot_de_passe(&self.methodes);
        self.ecartees |= utile && reserve;
        utile && !reserve
    }

    fn presentee(&self, cle: &russh::keys::PublicKey) -> bool {
        self.presentees
            .iter()
            .any(|p| p.key_data() == cle.key_data())
    }

    /// Range l'issue d'un essai ; vrai s'il a réussi. Un refus sans méthode, ou
    /// une erreur, vient d'une connexion fermée : russh n'en dit pas plus.
    fn noter<E>(&mut self, issue: std::result::Result<russh::client::AuthResult, E>) -> bool {
        match issue {
            Ok(russh::client::AuthResult::Success) => return true,
            Ok(russh::client::AuthResult::Failure {
                remaining_methods,
                partial_success,
            }) if !remaining_methods.is_empty() => {
                self.partiel |= partial_success;
                self.methodes = remaining_methods.iter().map(<&str>::from).collect();
            }
            _ => self.coupe = true,
        }
        false
    }
}

impl ReglesSsh {
    /// Le nom et le port que cherche `known_hosts` pour `hote:port`. Un
    /// `HostKeyAlias` s'y écrit seul, sans port, comme chez OpenSSH.
    fn sous(&self, hote: &str, port: u16) -> (String, u16) {
        self.nom_de_cle
            .clone()
            .map_or_else(|| (hote.to_owned(), port), |alias| (alias, 22))
    }
}

/// Raison d'un refus de clé d'hôte, partagée entre le handler et l'appelant.
///
/// `check_server_key` ne peut renvoyer qu'un `russh::Error` sans message : sans
/// ce canal, l'utilisateur ne verrait qu'un "Unknown key" opaque.
type HostKeyVerdict = Arc<std::sync::Mutex<Option<String>>>;

/// Temps au-delà duquel des octets envoyés et jamais acquittés font abandonner
/// la connexion TCP d'une session.
///
/// russh vide sa file d'envoi hors de sa boucle d'événements, sans délai : une
/// coupure réseau en plein envoi remplit le tampon du noyau, le keepalive ne
/// part plus, et l'onglet reste muet jusqu'à l'abandon de la pile TCP (environ
/// 924 s sous Linux). L'option n'agit que si des octets attendent leur accusé :
/// une session calme reste jugée par le keepalive (30 s, trois essais). 90 s
/// aligne les deux détections. Seul le premier maillon d'un `ProxyJump` est une
/// socket locale : c'est le seul lien TCP réglable ici.
pub const ABANDON_TCP: std::time::Duration = std::time::Duration::from_secs(90);

/// Pose `ABANDON_TCP` sur la socket d'une session : `TCP_USER_TIMEOUT` sous
/// Linux, `TCP_MAXRT` sous Windows (où l'abandon par défaut, cinq
/// retransmissions, est déjà de l'ordre de la demi-minute : l'option l'aligne
/// sur Linux plutôt qu'elle ne le raccourcit). Ailleurs, rien : macOS n'offre
/// pas d'équivalent public par socket : la fonction n'y échoue jamais, d'où
/// l'exception de clippy sur cette seule plateforme.
#[cfg_attr(
    not(any(target_os = "linux", target_os = "android", windows)),
    allow(clippy::unnecessary_wraps)
)]
fn borner_les_acquittements(socket: &tokio::net::TcpStream) -> std::io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        socket2::SockRef::from(socket).set_tcp_user_timeout(Some(ABANDON_TCP))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket as _;
        use windows_sys::Win32::Networking::WinSock::{
            setsockopt, WSAGetLastError, IPPROTO_TCP, SOCKET, SOCKET_ERROR, TCP_MAXRT,
        };
        // `TCP_MAXRT` se donne en secondes, dans un DWORD (4 octets).
        const LONGUEUR_DWORD: i32 = 4;
        let secondes = u32::try_from(ABANDON_TCP.as_secs()).unwrap_or(u32::MAX);
        let valeur = secondes.to_ne_bytes();
        // SAFETY: la socket vient d'un `TcpStream` vivant, emprunté pour toute
        // la durée de l'appel, donc son descripteur est valide ; le tampon
        // `valeur` vit sur la pile jusqu'au retour et sa longueur (4 octets,
        // un DWORD) est celle que `TCP_MAXRT` attend.
        let rc = unsafe {
            setsockopt(
                socket.as_raw_socket() as SOCKET,
                IPPROTO_TCP,
                TCP_MAXRT,
                valeur.as_ptr(),
                LONGUEUR_DWORD,
            )
        };
        if rc == SOCKET_ERROR {
            // SAFETY: lecture de l'erreur du dernier appel Winsock de ce fil,
            // sans argument ni effet de bord.
            let code = unsafe { WSAGetLastError() };
            return Err(std::io::Error::from_raw_os_error(code));
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
    {
        let _ = socket;
        Ok(())
    }
}

/// Compteurs d'un tunnel, partagés entre le relais et l'interface.
///
/// Atomiques : mis à jour depuis des tâches concurrentes, lus à tout moment
/// par un instantané sans verrou.
#[derive(Debug, Default)]
pub struct ForwardCounters {
    /// Connexions en cours.
    pub active: AtomicU64,
    /// Connexions relayées depuis l'ouverture.
    pub total: AtomicU64,
    /// Octets client -> destination.
    pub bytes_up: AtomicU64,
    /// Octets destination -> client.
    pub bytes_down: AtomicU64,
}

/// Octets reçus d'un canal de tunnel et pas encore remis au client local, au
/// delà desquels la connexion est coupée.
///
/// russh remet chaque `CHANNEL_DATA` sur une file de cent messages en attendant
/// dans la boucle de la session, et rouvre la fenêtre SSH à la réception. Un
/// client local qui ne lit plus gèlerait donc toute la connexion (autres canaux,
/// keepalive). Le canal est lu sans arrêt et ce qui attend le client local est
/// tamponné jusqu'à cette borne (quatre fenêtres de canal) ; au-delà, seule
/// cette connexion est coupée.
pub const RETENUE_MAX_TUNNEL: usize = 8 * 1024 * 1024;

/// Comment s'est terminé le relais d'une connexion de tunnel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinRelais {
    /// Fin ordinaire : les deux côtés ont fini, ou l'un a échoué.
    Normale,
    /// Le client local ne lisait plus et `RETENUE_MAX_TUNNEL` octets
    /// l'attendaient : la connexion a été coupée pour ne pas geler le tunnel.
    ClientMuet,
}

impl ForwardCounters {
    /// Relaie une connexion locale et un canal SSH jusqu'à la fin, en comptant.
    ///
    /// Écrit à la main plutôt que via `copy_bidirectional` : celui-ci ne rend
    /// les volumes qu'à la fin, alors qu'un tunnel porte souvent des
    /// connexions longues (base de données, VNC) que l'interface doit voir
    /// progresser.
    ///
    /// Les deux sens vivent à part, et le canal n'attend jamais le client
    /// local (voir `RETENUE_MAX_TUNNEL`) : la lecture du côté local peut, elle,
    /// s'arrêter, la contre-pression TCP ne gênant que cette connexion.
    /// `lecture` et `canal_w` : les deux moitiés du canal, séparées pour que la
    /// fermeture se distingue de la simple fin d'envoi (voir [`LectureCanal`]).
    /// `local_est_client` : vrai en `-L`/`-D` (le client est sur le poste),
    /// faux en `-R` (le client est chez le serveur), pour ranger les octets
    /// en montants (client vers destination) et descendants.
    pub async fn relay<L, R, W>(
        &self,
        local: &mut L,
        lecture: &mut R,
        canal_w: &mut W,
        local_est_client: bool,
    ) -> FinRelais
    where
        L: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + ?Sized,
        R: LectureCanal,
        W: tokio::io::AsyncWrite + Unpin + ?Sized,
    {
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        self.active.fetch_add(1, Ordering::Relaxed);
        self.total.fetch_add(1, Ordering::Relaxed);
        let (vers_canal_compte, vers_local_compte) = if local_est_client {
            (&self.bytes_up, &self.bytes_down)
        } else {
            (&self.bytes_down, &self.bytes_up)
        };
        let (mut local_r, mut local_w) = tokio::io::split(local);
        // Un échec d'écriture d'un côté, ou un client local muet, arrête tout.
        let arret = tokio::sync::Notify::new();
        let muet = std::sync::atomic::AtomicBool::new(false);
        let retenus = AtomicUsize::new(0);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();

        let vers_canal = async {
            let mut buf = vec![0u8; 32 * 1024];
            loop {
                match local_r.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if canal_w.write_all(&buf[..n]).await.is_err() {
                            arret.notify_one();
                            return;
                        }
                        vers_canal_compte.fetch_add(n as u64, Ordering::Relaxed);
                    }
                }
            }
            // Fin de lecture d'un côté : on signale la fin d'écriture à
            // l'autre, qui répondra par son EOF.
            let _ = canal_w.shutdown().await;
        };
        // Rend `true` si le canal est fermé, et pas seulement fini d'envoyer.
        let lecture_canal = async {
            let tx = tx;
            loop {
                match lecture.lire().await {
                    BlocCanal::Fin => return false,
                    BlocCanal::Ferme => return true,
                    BlocCanal::Octets(octets) => {
                        let n = octets.len();
                        if retenus.fetch_add(n, Ordering::Relaxed) + n > RETENUE_MAX_TUNNEL {
                            muet.store(true, Ordering::Relaxed);
                            arret.notify_one();
                            return false;
                        }
                        if tx.send(octets).is_err() {
                            return false;
                        }
                    }
                }
            }
            // `tx` tombe ici : l'écrivain local videra la file puis fermera.
        };
        let vers_local = async {
            while let Some(octets) = rx.recv().await {
                if local_w.write_all(&octets).await.is_err() {
                    arret.notify_one();
                    return;
                }
                retenus.fetch_sub(octets.len(), Ordering::Relaxed);
                vers_local_compte.fetch_add(octets.len() as u64, Ordering::Relaxed);
            }
            let _ = local_w.shutdown().await;
        };
        tokio::pin!(vers_canal);
        let mut montee_finie = false;
        let ferme = {
            let descente = async { tokio::join!(lecture_canal, vers_local).0 };
            tokio::pin!(descente);
            loop {
                tokio::select! {
                    ferme = &mut descente => break ferme,
                    () = &mut vers_canal, if !montee_finie => montee_finie = true,
                    () = arret.notified() => break true,
                }
            }
        };
        // L'autre côté a fini d'envoyer mais lit encore : l'envoi continue, tant
        // que le canal ne se ferme pas. Fermé, écrire n'a plus de sens : russh
        // jetterait les octets, puis attendrait une fenêtre qui ne se rouvrira pas.
        if !ferme && !montee_finie {
            let fermeture = async { while !matches!(lecture.lire().await, BlocCanal::Ferme) {} };
            tokio::select! {
                () = &mut vers_canal => {}
                () = fermeture => {}
                () = arret.notified() => {}
            }
        }
        self.active.fetch_sub(1, Ordering::Relaxed);
        if muet.load(Ordering::Relaxed) {
            FinRelais::ClientMuet
        } else {
            FinRelais::Normale
        }
    }
}

/// Ce que rend une lecture du canal d'un tunnel.
pub enum BlocCanal {
    Octets(Vec<u8>),
    /// L'autre côté n'enverra plus rien, mais lit encore (`CHANNEL_EOF`).
    Fin,
    /// Le canal est fermé dans les deux sens.
    Ferme,
}

/// La lecture d'un canal, qui distingue la fin d'envoi de la fermeture : à
/// travers `AsyncRead`, les deux se ressemblent.
pub trait LectureCanal: Send {
    fn lire(&mut self) -> impl std::future::Future<Output = BlocCanal> + Send;
}

/// La moitié lecture d'un canal russh. Après un `CHANNEL_EOF`, on continue à
/// l'écouter : c'est là qu'arrive la fermeture.
pub struct LecteurDeCanal(pub russh::ChannelReadHalf);

impl LectureCanal for LecteurDeCanal {
    async fn lire(&mut self) -> BlocCanal {
        loop {
            match self.0.wait().await {
                Some(
                    russh::ChannelMsg::Data { data } | russh::ChannelMsg::ExtendedData { data, .. },
                ) => return BlocCanal::Octets(data.to_vec()),
                Some(russh::ChannelMsg::Eof) => return BlocCanal::Fin,
                Some(russh::ChannelMsg::Close) | None => return BlocCanal::Ferme,
                Some(_) => {}
            }
        }
    }
}

/// Message d'une connexion de tunnel coupée faute de lecteur local.
pub const MESSAGE_CLIENT_MUET: &str = "Une connexion du tunnel a été coupée : son client local ne \
     lisait plus ce que le serveur envoyait (8 Mio en attente). Les autres connexions continuent.";

/// Destination locale d'une redirection distante (`ssh -R`).
struct RemoteTarget {
    host: String,
    port: u16,
    counters: Arc<ForwardCounters>,
}

/// Redirections distantes actives sur une session : port écouté par le
/// serveur -> destination locale à joindre pour chaque connexion.
///
/// Le serveur ouvre lui-même un canal `forwarded-tcpip` à chaque client qui
/// frappe à ce port ; le handler consulte cette table pour savoir vers quelle
/// adresse locale relayer.
type RemoteForwards = Arc<std::sync::Mutex<HashMap<u32, Arc<RemoteTarget>>>>;

/// Relais d'agent (`copy_bidirectional` canal <-> agent local) lancés pendant un
/// `run_avec_agent`, conservés pour être interrompus à la fin de la commande.
///
/// Sans cette poignée, un canal `auth-agent@openssh.com` ouvert par le serveur
/// pendant la commande et gardé ouvert survivrait à `GardeAgent::drop`, et le
/// serveur pourrait faire signer l'agent local au-delà de la commande.
type RelaisAgent = Arc<std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>>;

/// Ce que la vérification de la clé d'hôte a conclu pour une session établie.
/// Une clé changée, révoquée ou invérifiable n'apparaît pas ici : la connexion
/// est refusée avant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum EtatCleHote {
    /// La clé présentée est celle que `known_hosts` connaissait déjà.
    Connue,
    /// Premier contact : la clé vient d'être apprise, personne ne l'a comparée
    /// à une empreinte de référence. C'est le moment où une interception passe
    /// inaperçue, d'où l'intérêt de le montrer.
    PremierContact,
}

/// Issue d'une conversation `keyboard-interactive` menée avec le mot de passe.
enum IssueClavier {
    Reussie,
    /// Refusée ; porte les méthodes que le serveur accepte encore (vide quand
    /// il ne l'a pas dit).
    /// Avec ce que le serveur accepte encore, et si ce facteur-ci était bon.
    Refusee(Vec<&'static str>, bool),
}

/// Le serveur accepte-t-il un mot de passe, directement ou par une invite PAM ?
/// Seule raison de le demander à l'utilisateur.
fn reclame_un_mot_de_passe(methodes: &[&str]) -> bool {
    methodes
        .iter()
        .any(|m| matches!(*m, "password" | "keyboard-interactive"))
}

/// La méthode par laquelle l'authentification a abouti.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MethodeAuth {
    /// Clé privée lue dans un fichier.
    Cle,
    /// Clé détenue par l'agent SSH du poste.
    Agent,
    /// Mot de passe (`password`).
    MotDePasse,
    /// Mot de passe répondu à une invite PAM (`keyboard-interactive`).
    ClavierInteractif,
    /// Aucune : le serveur a ouvert la session sans rien demander (`none`).
    Aucune,
}

/// État de sécurité d'une session SSH établie : ce que le serveur a prouvé, ce
/// qui a réellement été négocié, et comment l'utilisateur s'est authentifié.
/// Rien n'est déduit de la configuration : chaque champ vient de l'échange.
/// Montré dans la barre d'état de la session.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct SecuriteSession {
    /// Verdict de `known_hosts`. `None` tant que la poignée de main n'a pas
    /// atteint la vérification.
    pub cle_hote: Option<EtatCleHote>,
    /// Type de la clé d'hôte présentée (`ssh-ed25519`, `ssh-rsa`…) : celui de
    /// la clé, pas l'algorithme de signature négocié pour elle.
    pub algorithme_cle_hote: String,
    /// Empreinte SHA-256 de la clé d'hôte, au format d'OpenSSH (`SHA256:…`).
    pub empreinte_cle_hote: String,
    /// Cette clé elle-même (`ssh-ed25519 AAAA…`), pour qu'une copie directe
    /// l'exige de la machine que la source joindra. La page n'en a pas l'usage.
    #[serde(skip)]
    pub cle_hote_publique: String,
    /// Échange de clés négocié.
    pub echange_de_cles: String,
    /// Chiffrement négocié.
    pub chiffrement: String,
    /// Code d'authentification des messages, ou `None` quand le chiffrement
    /// l'intègre (AES-GCM, ChaCha20-Poly1305).
    pub integrite: Option<String>,
    /// Méthode d'authentification qui a abouti.
    pub authentification: Option<MethodeAuth>,
    /// Rebonds (`ProxyJump`) dont la clé vient d'être apprise, `hôte:port`. La
    /// cible peut être connue de longue date et le rebond vu pour la première
    /// fois : c'est lui, alors, qui a pu être intercepté, et il a reçu ses
    /// identifiants. Rempli par [`AvashSession::securite`].
    pub rebonds_premier_contact: Vec<String>,
    /// Le mot de passe mémorisé a été refusé, et une clé a ouvert la session.
    pub mot_de_passe_perime: bool,
}

/// Clés d'hôte apprises pendant cette exécution et pas encore montrées comme
/// « premier contact » : `(hôte, port, empreinte SHA-256)`.
///
/// La clé s'écrit dans `known_hosts` pendant l'échange de clés, donc AVANT
/// l'authentification : si une tentative échoue ensuite, ou si la clé est
/// apprise par une commande, un tunnel ou un déploiement de clé, la session
/// suivante la trouverait « connue » sans que personne ait vu le premier
/// contact. Une clé reste donc « premier contact » jusqu'à ce qu'une session
/// l'ait rapportée par [`AvashSession::securite`].
///
/// La liste vit aussi sur disque (`premiers-contacts` dans le répertoire de
/// configuration) pour survivre à une fermeture ou à un autre processus. Le
/// fichier ne décide de rien pour la vérification, qui reste celle de
/// `known_hosts` : le perdre ou le falsifier ne fait que rendre un premier
/// contact muet ou en afficher un de trop. Une écriture qui échoue est
/// journalisée et la mémoire du processus fait le reste.
static CLES_A_MONTRER: std::sync::Mutex<Vec<(String, u16, String)>> =
    std::sync::Mutex::new(Vec::new());

/// Au-delà, les entrées les plus anciennes sortent, du fichier comme de la
/// mémoire : la liste se vide d'elle-même à l'usage, cette borne ne sert qu'à
/// ce qu'un fichier abîmé ou gonflé, ou une longue session, ne coûte rien.
const MAX_CLES_A_MONTRER: usize = 512;

fn chemin_cles_a_montrer() -> Option<PathBuf> {
    Some(
        crate::repertoire_configuration()?
            .join("avash")
            .join("premiers-contacts"),
    )
}

/// Une entrée par ligne : hôte, port et empreinte séparés par une tabulation.
/// Les lignes illisibles sont ignorées.
fn lire_cles_a_montrer(chemin: &std::path::Path) -> Vec<(String, u16, String)> {
    let Ok(texte) = std::fs::read_to_string(chemin) else {
        return Vec::new();
    };
    texte
        .lines()
        .filter_map(|ligne| {
            let mut champs = ligne.split('\t');
            let hote = champs.next()?;
            let port = champs.next()?.parse().ok()?;
            let empreinte = champs.next()?;
            (!hote.is_empty() && !empreinte.is_empty())
                .then(|| (hote.to_owned(), port, empreinte.to_owned()))
        })
        .take(MAX_CLES_A_MONTRER)
        .collect()
}

/// Applique `changer` à la liste du disque et la réécrit si elle a changé.
fn changer_cles_a_montrer(changer: impl FnOnce(&mut Vec<(String, u16, String)>)) {
    let Some(chemin) = chemin_cles_a_montrer() else {
        return;
    };
    let avant = lire_cles_a_montrer(&chemin);
    let mut apres = avant.clone();
    changer(&mut apres);
    if apres.len() > MAX_CLES_A_MONTRER {
        apres.drain(..apres.len() - MAX_CLES_A_MONTRER);
    }
    if apres == avant {
        return;
    }
    let mut texte = String::new();
    for (hote, port, empreinte) in &apres {
        use std::fmt::Write as _;
        // Écrire dans une `String` n'échoue pas.
        let _ = writeln!(texte, "{hote}\t{port}\t{empreinte}");
    }
    if let Err(e) = crate::ecrire_atomiquement(&chemin, texte.as_bytes()) {
        tracing::warn!("premiers contacts à montrer non enregistrés : {e:#}");
    }
}

/// Retient qu'une clé vient d'être apprise et reste à montrer.
fn retenir_cle_a_montrer(hote: &str, port: u16, empreinte: &str) {
    let entree = (hote.to_owned(), port, empreinte.to_owned());
    // Le verrou couvre aussi le fichier : deux connexions simultanées ne se
    // marchent pas dessus dans ce processus.
    let mut cles = CLES_A_MONTRER.verrou();
    if !cles.contains(&entree) {
        cles.push(entree.clone());
    }
    // Même borne que le fichier : sans elle, la liste croîtrait sans fin dans un
    // processus de longue durée, et elle est parcourue à chaque connexion.
    if cles.len() > MAX_CLES_A_MONTRER {
        let surplus = cles.len() - MAX_CLES_A_MONTRER;
        cles.drain(..surplus);
    }
    changer_cles_a_montrer(|liste| {
        if !liste.contains(&entree) {
            liste.push(entree);
        }
    });
}

/// Cette clé a-t-elle été apprise sans avoir encore été montrée ?
fn cle_reste_a_montrer(hote: &str, port: u16, empreinte: &str) -> bool {
    let entree = (hote.to_owned(), port, empreinte.to_owned());
    let cles = CLES_A_MONTRER.verrou();
    cles.contains(&entree)
        || chemin_cles_a_montrer().is_some_and(|c| lire_cles_a_montrer(&c).contains(&entree))
}

/// La clé a été rapportée comme « premier contact » : elle redevient une clé
/// connue pour les sessions suivantes.
fn cle_montree(hote: &str, port: u16, empreinte: &str) {
    let entree = (hote.to_owned(), port, empreinte.to_owned());
    let mut cles = CLES_A_MONTRER.verrou();
    cles.retain(|e| *e != entree);
    changer_cles_a_montrer(|liste| liste.retain(|e| *e != entree));
}

type SecuritePartagee = Arc<std::sync::Mutex<SecuriteSession>>;

/// Un chiffrement qui authentifie lui-même les messages : le code négocié à
/// côté n'est alors pas employé, et l'afficher laisserait croire le contraire.
fn chiffrement_authentifie(nom: &str) -> bool {
    nom.contains("gcm") || nom.contains("poly1305")
}

/// Un algorithme négocié pour chaque sens de la connexion (RFC 4253, 7.1), en
/// un seul libellé : le nom seul quand les deux sens s'accordent, ce qui est
/// le cas ordinaire, sinon chaque nom suivi de son sens (`C→S` du client vers
/// le serveur, `S→C` dans l'autre). `None` : rien dans aucun sens.
fn libelle_par_sens(vers_serveur: Option<&str>, vers_client: Option<&str>) -> Option<String> {
    match (vers_serveur, vers_client) {
        (Some(aller), Some(retour)) if aller == retour => Some(aller.to_owned()),
        (Some(aller), Some(retour)) => Some(format!("{aller} (C→S), {retour} (S→C)")),
        (Some(aller), None) => Some(format!("{aller} (C→S)")),
        (None, Some(retour)) => Some(format!("{retour} (S→C)")),
        (None, None) => None,
    }
}

/// Chiffrement et code d'authentification à montrer pour une session, depuis
/// ce qui a été négocié dans chaque sens. Le code d'un sens n'est retenu que
/// si le chiffrement de ce sens n'authentifie pas lui-même les messages.
fn chiffrement_et_integrite(
    chiffrement_vers_serveur: &str,
    chiffrement_vers_client: &str,
    code_vers_serveur: &str,
    code_vers_client: &str,
) -> (String, Option<String>) {
    let chiffrement = libelle_par_sens(
        Some(chiffrement_vers_serveur),
        Some(chiffrement_vers_client),
    )
    .unwrap_or_default();
    let integrite = libelle_par_sens(
        (!chiffrement_authentifie(chiffrement_vers_serveur)).then_some(code_vers_serveur),
        (!chiffrement_authentifie(chiffrement_vers_client)).then_some(code_vers_client),
    );
    (chiffrement, integrite)
}

/// Ce qui a coupé une session établie. Un shell quitté (`exit`) n'en est pas
/// une.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "genre", rename_all = "kebab-case")]
pub enum Coupure {
    /// Le serveur ne répond plus aux relances (voir `AvashSession::config`).
    Silence,
    /// Le serveur a annoncé la fin ; son message, assaini, peut être vide.
    Serveur { message: String },
    /// Le transport est tombé sans un mot.
    Reseau,
}

/// Remplie quand la connexion tombe, avant que le terminal ne se ferme.
pub type CoupurePartagee = Arc<std::sync::Mutex<Option<Coupure>>>;

impl Coupure {
    fn depuis(raison: &russh::client::DisconnectReason<russh::Error>) -> Self {
        use russh::client::DisconnectReason::{Error, ReceivedDisconnect};
        match raison {
            ReceivedDisconnect(info) => Self::Serveur {
                message: texte_distant_sur(&info.message),
            },
            Error(russh::Error::KeepaliveTimeout) => Self::Silence,
            Error(_) => Self::Reseau,
        }
    }
}

/// Handler d'auth + vérification `known_hosts`.
struct AvashAuth {
    /// Le nom et le port sous lesquels la clé se cherche (voir
    /// [`ReglesSsh::sous`]).
    host: String,
    port: u16,
    cle_connue_exigee: bool,
    autres_known_hosts: Vec<PathBuf>,
    known_hosts_remplace: bool,
    verdict: HostKeyVerdict,
    /// Rempli au fil de la poignée de main, relu par [`AvashSession::securite`].
    securite: SecuritePartagee,
    forwards: RemoteForwards,
    /// L'agent SSH du poste est-il redirigé vers ce serveur en ce moment ?
    /// Levé par `run_avec_agent` le temps d'une commande, jamais autrement :
    /// un serveur qui ouvrirait un canal d'agent hors de ce moment est refusé.
    agent_redirige: Arc<std::sync::atomic::AtomicBool>,
    /// Relais d'agent lancés pour cette session, interrompus à la fin de chaque
    /// commande par `GardeAgent::drop`.
    relais_agent: RelaisAgent,
    coupure: CoupurePartagee,
}

/// Le socket (ou le tube) de l'agent SSH du poste, tel qu'OpenSSH le désigne.
#[cfg(unix)]
async fn ouvrir_agent_local() -> Option<tokio::net::UnixStream> {
    let chemin = std::env::var_os("SSH_AUTH_SOCK")?;
    tokio::net::UnixStream::connect(chemin).await.ok()
}

/// Transports possibles de l'agent SSH du poste sous Windows.
///
/// Défini hors `cfg(windows)` (de la donnée, exerçable partout) pour que
/// le test verrouille l'ordre d'essai sans compiler la couche Windows.
#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
enum TransportAgentWindows {
    /// Tube nommé du service `ssh-agent` d'OpenSSH.
    TubeOpenSsh,
    /// Pageant, l'agent de `PuTTY`.
    Pageant,
}

/// Ordre d'essai des transports de l'agent sous Windows : tube OpenSSH d'abord,
/// puis Pageant. Le MÊME que suivent l'auth (`authenticate_agent`,
/// `agent_has_identities`), et la source unique de l'ordre de la redirection :
/// sinon un poste où seul Pageant tourne s'authentifierait par l'agent mais
/// refuserait le canal `auth-agent@openssh.com` de la copie directe. Type slice
/// (et non tableau fixe) pour que le test constate un ordre incomplet à
/// l'exécution plutôt qu'à la compilation.
#[cfg(any(windows, test))]
const ORDRE_TRANSPORTS_AGENT_WINDOWS: &[TransportAgentWindows] = &[
    TransportAgentWindows::TubeOpenSsh,
    TransportAgentWindows::Pageant,
];

/// Un flux d'octets bidirectionnel vers l'agent, quel que soit son transport.
///
/// `dyn AsyncRead + AsyncWrite` ne se dit pas (deux traits non-auto dans un même
/// objet) : ce trait fourre-tout les réunit pour que le tube OpenSSH et Pageant,
/// de types concrets différents, se rangent dans un même `Box`.
#[cfg(windows)]
trait FluxAgent: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
#[cfg(windows)]
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> FluxAgent for T {}

/// Ouvre le premier transport d'agent disponible, dans l'ordre partagé avec
/// l'auth. Rend un flux BRUT boxé (relayé octet à octet par
/// `copy_bidirectional`), et non l'`AgentClient` de la couche protocole que
/// `connect_pageant` construit : le canal `auth-agent@openssh.com` attend le
/// dialogue d'agent tel quel, pas une couche par-dessus.
#[cfg(windows)]
async fn ouvrir_agent_local() -> Option<Box<dyn FluxAgent>> {
    for transport in ORDRE_TRANSPORTS_AGENT_WINDOWS {
        match transport {
            TransportAgentWindows::TubeOpenSsh => {
                if let Ok(pipe) =
                    tokio::net::windows::named_pipe::ClientOptions::new().open(OPENSSH_AGENT_PIPE)
                {
                    return Some(Box::new(pipe));
                }
            }
            // `PageantStream` est le transport brut de Pageant (celui que russh
            // ouvre lui-même sous `connect_pageant`) : un flux tokio à relayer,
            // pas l'`AgentClient` protocole.
            TransportAgentWindows::Pageant => {
                if let Ok(flux) = pageant::PageantStream::new().await {
                    return Some(Box::new(flux));
                }
            }
        }
    }
    None
}

/// Une clé d'hôte telle qu'un `known_hosts` la porte : son type et son base64.
fn cle_sans_commentaire(cle: &russh::keys::PublicKey) -> String {
    let texte = cle.to_openssh().unwrap_or_default();
    texte.split(' ').take(2).collect::<Vec<_>>().join(" ")
}

/// Ce que les fichiers de `UserKnownHostsFile` savent d'un hôte.
enum Ailleurs {
    Rien,
    /// La clé présentée y est.
    Connue,
    /// D'autres clés y sont ; le refus à montrer si l'hôte est inconnu ailleurs.
    Autre(String),
    /// Une autorité de certification l'y couvre, à cet endroit.
    Autorite(String),
}

impl AvashAuth {
    /// Retient pourquoi la clé est refusée : russh ne rend que « Unknown key ».
    fn refuser(&self, raison: String) -> russh::Error {
        *self.verdict.verrou() = Some(raison);
        russh::Error::UnknownKey
    }

    /// Ce que disent les fichiers de `UserKnownHostsFile`, avec les règles de
    /// `known_hosts` : une clé révoquée, une ligne ou un fichier illisibles se
    /// refusent. La clé trouvée dans l'un d'eux suffit, comme chez `ssh`.
    fn juger_ailleurs(
        &self,
        hote: &str,
        cle: &russh::keys::PublicKey,
    ) -> std::result::Result<Ailleurs, String> {
        let affiche = format!("{}:{}", self.host, self.port);
        let mut dit = Ailleurs::Rien;
        for fichier in &self.autres_known_hosts {
            let nom = fichier.display();
            let lu = lire_known_hosts(fichier)?;
            let vu = crate::known_hosts::examiner(&lu, hote, self.port, cle);
            if let Some(l) = vu.revoquee {
                return Err(format!(
                    "La clé présentée par {affiche} est révoquée (@revoked, ligne {l} de \
                     {nom}). Connexion refusée."
                ));
            }
            if let Some(l) = vu.illisible {
                return Err(format!(
                    "Clé illisible pour {affiche} (ligne {l} de {nom}) : impossible de \
                     vérifier l'identité du serveur. Connexion refusée."
                ));
            }
            if vu.enregistrees.iter().any(|(_, k)| k == cle) {
                dit = Ailleurs::Connue;
            } else if !vu.enregistrees.is_empty() && !matches!(dit, Ailleurs::Connue) {
                dit = Ailleurs::Autre(format!(
                    "La clé présentée par {affiche} n'est pas celle de {nom} \
                     (UserKnownHostsFile). Connexion refusée. Empreinte présentée :\n{}",
                    cle.fingerprint(russh::keys::HashAlg::Sha256)
                ));
            } else if let (Some(l), Ailleurs::Rien) = (vu.autorite, &dit) {
                dit = Ailleurs::Autorite(format!("ligne {l} de {nom}"));
            }
        }
        Ok(dit)
    }

    /// Complète un jugement de ce que disent les fichiers de `UserKnownHostsFile`.
    /// Rend l'autorité qui couvre l'hôte, s'il y en a une ; `None` quand la clé y
    /// est, ce qui suffit ; le refus à montrer sinon.
    #[allow(clippy::option_option)]
    fn confronter(
        &self,
        jugement: &Jugement,
        hote: &str,
        cle: &russh::keys::PublicKey,
    ) -> std::result::Result<Option<Option<String>>, String> {
        let ailleurs = self.juger_ailleurs(hote, cle)?;
        let autorite = jugement.autorite.clone();
        // Connue du seul fichier que `UserKnownHostsFile` remplace.
        let ecartee = self.known_hosts_remplace
            && !jugement.connue_du_commun
            && matches!(jugement.verdict, VerdictCle::Connue);
        Ok(match (&jugement.verdict, ailleurs) {
            (VerdictCle::PremierContact | VerdictCle::Changee { .. }, Ailleurs::Connue) => {
                self.noter_cle_hote(EtatCleHote::Connue, cle);
                None
            }
            (VerdictCle::PremierContact, Ailleurs::Autre(refus)) => return Err(refus),
            // Remplacer la clé de `known_hosts` n'y changerait rien : c'est cet autre
            // fichier qui décide, et le refus le nomme.
            (VerdictCle::Changee { .. }, Ailleurs::Autre(refus)) if self.known_hosts_remplace => {
                return Err(refus);
            }
            (VerdictCle::Connue, Ailleurs::Autre(refus)) if ecartee => return Err(refus),
            (VerdictCle::Connue, Ailleurs::Rien) if ecartee && self.cle_connue_exigee => {
                return Err(format!(
                    "Aucun fichier de `UserKnownHostsFile` ne connaît {}:{}, et \
                     `StrictHostKeyChecking yes` demande de refuser dans ce cas. \
                     Empreinte présentée :\n{}",
                    self.host,
                    self.port,
                    cle.fingerprint(russh::keys::HashAlg::Sha256)
                ));
            }
            (_, Ailleurs::Autorite(ou)) => Some(autorite.or(Some(ou))),
            _ => Some(autorite),
        })
    }

    /// Retient ce que la vérification de la clé d'hôte vient d'établir.
    fn noter_cle_hote(&self, etat: EtatCleHote, cle: &russh::keys::PublicKey) {
        let mut securite = self.securite.verrou();
        securite.cle_hote = Some(etat);
        cle.algorithm()
            .as_str()
            .clone_into(&mut securite.algorithme_cle_hote);
        securite.empreinte_cle_hote = cle.fingerprint(russh::keys::HashAlg::Sha256).to_string();
        securite.cle_hote_publique = cle_sans_commentaire(cle);
    }
}

impl russh::client::Handler for AvashAuth {
    type Error = russh::Error;

    async fn disconnected(
        &mut self,
        raison: russh::client::DisconnectReason<Self::Error>,
    ) -> Result<(), Self::Error> {
        *self.coupure.verrou() = Some(Coupure::depuis(&raison));
        match raison {
            russh::client::DisconnectReason::ReceivedDisconnect(_) => Ok(()),
            russh::client::DisconnectReason::Error(e) => Err(e),
        }
    }

    async fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // Un certificat se valide contre une autorité, pas contre known_hosts.
        // On n'en gère pas encore : refuser vaut mieux qu'accepter à l'aveugle.
        let server_public_key = match server_public_key {
            russh::keys::PublicKeyOrCertificate::PublicKey { key, .. } => key,
            russh::keys::PublicKeyOrCertificate::Certificate(_) => {
                *self.verdict.verrou() = Some(
                    "Ce serveur présente un certificat SSH. Avash ne sait pas \
                     encore les valider et refuse la connexion."
                        .into(),
                );
                return Err(russh::Error::UnknownKey);
            }
        };
        // TOFU (Trust On First Use), avec la distinction que fait OpenSSH :
        // hôte inconnu  -> on apprend la clé (premier contact) ;
        // clé CHANGÉE   -> on refuse, sans jamais réapprendre en silence.
        //
        // La recherche suit les règles d'OpenSSH (casse, motifs, lignes
        // hachées, marqueurs), que russh n'applique pas : voir `known_hosts`.
        // Le nom tel qu'OpenSSH le cherche et l'écrit : en minuscules.
        let hote = self.host.to_ascii_lowercase();
        let lu = known_hosts_de_l_utilisateur().and_then(|(chemin, contenu)| {
            let affiche = format!("{}:{}", self.host, self.port);
            juger_dans_known_hosts(&contenu, &hote, self.port, &affiche, server_public_key)
                .map(|j| (chemin, j))
        });
        let (chemin, jugement) = match lu {
            Ok(x) => x,
            Err(refus) => return Err(self.refuser(refus)),
        };
        let autorite = match self.confronter(&jugement, &hote, server_public_key) {
            Ok(Some(autorite)) => autorite,
            Ok(None) => return Ok(true),
            Err(refus) => return Err(self.refuser(refus)),
        };
        match jugement.verdict.clone() {
            // Hôte connu, clé identique.
            VerdictCle::Connue => {
                // Connue de `known_hosts`, mais peut-être seulement depuis une
                // tentative de cette exécution qui n'a pas abouti (voir
                // `CLES_A_MONTRER`).
                let empreinte = server_public_key
                    .fingerprint(russh::keys::HashAlg::Sha256)
                    .to_string();
                let etat = if cle_reste_a_montrer(&hote, self.port, &empreinte) {
                    EtatCleHote::PremierContact
                } else {
                    EtatCleHote::Connue
                };
                self.noter_cle_hote(etat, server_public_key);
                Ok(true)
            }

            // Une autorité de certification couvre l'hôte : son identité doit
            // venir d'un certificat, qu'Avash ne sait pas valider. Apprendre la
            // clé ordinaire présentée à la place serait croire n'importe qui.
            VerdictCle::PremierContact if autorite.is_some() => {
                *self.verdict.verrou() = Some(format!(
                    "Une autorité de certification (@cert-authority, {}) couvre \
                     {}:{}. Avash ne sait pas valider les certificats d'hôte et \
                     n'apprend pas une clé à leur place. Connexion refusée.",
                    autorite.unwrap_or_default(),
                    self.host,
                    self.port
                ));
                Err(russh::Error::UnknownKey)
            }

            VerdictCle::PremierContact if self.cle_connue_exigee => {
                *self.verdict.verrou() = Some(format!(
                    "Aucune clé n'est connue pour {}:{}, et `StrictHostKeyChecking yes` \
                     demande de refuser dans ce cas. Ajoutez-la à ~/.ssh/known_hosts \
                     après l'avoir vérifiée. Empreinte présentée :\n{}",
                    self.host,
                    self.port,
                    server_public_key.fingerprint(russh::keys::HashAlg::Sha256)
                ));
                Err(russh::Error::UnknownKey)
            }

            // Hôte inconnu : premier contact, on mémorise.
            VerdictCle::PremierContact => {
                // Écriture de known_hosts impossible (`~/.ssh` en lecture seule,
                // dossier synchronisé, fichier en 0444) : on reste fail-closed
                // (là où ssh(1) avertit et continue) mais on pose un verdict qui
                // nomme la cause, au lieu du « Unknown server key » brut de russh.
                if let Err(reason) =
                    apprendre_cle_hote(&chemin, &hote, self.port, server_public_key)
                {
                    *self.verdict.verrou() = Some(reason);
                    return Err(russh::Error::UnknownKey);
                }
                retenir_cle_a_montrer(
                    &hote,
                    self.port,
                    &server_public_key
                        .fingerprint(russh::keys::HashAlg::Sha256)
                        .to_string(),
                );
                self.noter_cle_hote(EtatCleHote::PremierContact, server_public_key);
                Ok(true)
            }

            // La clé d'hôte a changé : réinstallation du serveur, ou interception.
            // Dans le doute on refuse : c'est à l'utilisateur de trancher.
            VerdictCle::Changee { ligne } => {
                let empreinte = server_public_key.fingerprint(russh::keys::HashAlg::Sha256);
                let qui = match (jugement.de_l_utilisateur, self.cle_connue_exigee) {
                    (false, _) => Remplacement::Administrateur,
                    (true, true) => Remplacement::ALaMain,
                    (true, false) => Remplacement::Propose,
                };
                if qui == Remplacement::Propose {
                    retenir_cle_refusee(&hote, self.port, server_public_key);
                }
                *self.verdict.verrou() = Some(refus_de_cle_changee(
                    &format!("{}:{}", self.host, self.port),
                    &empreinte.to_string(),
                    &jugement.ou(ligne),
                    qui,
                ));
                Err(russh::Error::UnknownKey)
            }
        }
    }

    /// Les algorithmes réellement négociés, relevés à la fin de chaque échange
    /// de clés (le premier, puis chaque renouvellement). Le secret partagé que
    /// russh propose ici n'est ni lu ni conservé.
    async fn kex_done(
        &mut self,
        _secret_partage: Option<&[u8]>,
        noms: &russh::Names,
        _session: &mut russh::client::Session,
    ) -> Result<(), Self::Error> {
        let (chiffrement, integrite) = chiffrement_et_integrite(
            noms.client_cipher.as_ref(),
            noms.server_cipher.as_ref(),
            noms.client_mac.as_ref(),
            noms.server_mac.as_ref(),
        );
        let mut securite = self.securite.verrou();
        noms.kex.as_ref().clone_into(&mut securite.echange_de_cles);
        securite.integrite = integrite;
        securite.chiffrement = chiffrement;
        Ok(())
    }

    /// Canal d'agent ouvert par le serveur : relayé vers l'agent local
    /// **seulement** pendant une commande lancée par `run_avec_agent`. Hors de
    /// ce moment, un serveur qui le tente est refusé : l'agent signe avec les
    /// clés locales, et c'est l'utilisateur qui décide quand le prêter.
    ///
    /// La poignée du relais est conservée dans `relais_agent` pour que
    /// `GardeAgent::drop` l'interrompe à la fin de la commande : sans quoi un
    /// canal gardé ouvert par le serveur continuerait de faire signer l'agent.
    /// Interrompre la tâche lâche le flux du canal, dont le `Drop` (russh
    /// `ChannelCloseOnDrop`) envoie `Close` au serveur.
    async fn server_channel_open_agent_forward(
        &mut self,
        channel: russh::Channel<russh::client::Msg>,
        reply: russh::client::ChannelOpenHandle,
        _session: &mut russh::client::Session,
    ) -> Result<(), Self::Error> {
        if !self
            .agent_redirige
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            reply
                .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }
        let Some(mut agent) = ouvrir_agent_local().await else {
            reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        };
        reply.accept().await;
        let handle = tokio::spawn(async move {
            let mut flux = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut flux, &mut agent).await;
        });
        if let Ok(mut relais) = self.relais_agent.lock() {
            // Purge les relais déjà terminés d'eux-mêmes (canal fermé côté
            // serveur) pour ne pas accumuler sur une session longue.
            relais.retain(|h| !h.is_finished());
            relais.push(handle);
        }
        Ok(())
    }

    /// On ne relaie que vers une destination enregistrée par `remote_forward` :
    /// un serveur malveillant ne peut pas nous faire ouvrir une connexion
    /// locale arbitraire.
    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<russh::client::Msg>,
        _connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: russh::client::ChannelOpenHandle,
        _session: &mut russh::client::Session,
    ) -> Result<(), Self::Error> {
        let (dest, port_zero_en_cours) = {
            let f = self.forwards.verrou();
            (f.get(&connected_port).cloned(), f.contains_key(&0))
        };
        if let Some(target) = dest {
            // On accepte AVANT de joindre la destination : le serveur attend une
            // réponse rapide, et un échec local ferme simplement le canal.
            reply.accept().await;
            tokio::spawn(relayer_vers_le_poste(channel, target));
            return Ok(());
        }
        if !port_zero_en_cours {
            reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        }
        // Une demande d'écoute en port 0 peut être en vol : le serveur, qui
        // écoute déjà, peut envoyer une connexion avant que sa réponse (le port
        // alloué) soit enregistrée par `remote_forward`. On attend donc, dans
        // une tâche (ce gestionnaire tourne dans la boucle de la session, celle
        // qui doit livrer la réponse), que ce port soit enregistré. La garde ne
        // change pas : tout port non enregistré est refusé.
        let forwards = self.forwards.clone();
        tokio::spawn(async move {
            match attendre_port_alloue(&forwards, connected_port).await {
                Some(target) => {
                    reply.accept().await;
                    relayer_vers_le_poste(channel, target).await;
                }
                None => reply.reject(russh::ChannelOpenFailure::ConnectFailed).await,
            }
        });
        Ok(())
    }
}

/// Le plus long qu'une connexion arrivée sur un port alloué attend que
/// `remote_forward` l'enregistre. La réponse du serveur suit de près sa
/// connexion : quelques millisecondes en pratique.
const ATTENTE_PORT_ALLOUE: std::time::Duration = std::time::Duration::from_secs(2);

/// La destination enregistrée pour `port` dès qu'elle l'est, tant qu'une
/// demande d'écoute en port 0 est en vol (clé 0 de la table) et au plus
/// [`ATTENTE_PORT_ALLOUE`]. `None` quand la demande est tranchée sans ce port,
/// ou à l'échéance.
async fn attendre_port_alloue(forwards: &RemoteForwards, port: u32) -> Option<Arc<RemoteTarget>> {
    let echeance = tokio::time::Instant::now() + ATTENTE_PORT_ALLOUE;
    loop {
        {
            let f = forwards.verrou();
            if let Some(target) = f.get(&port) {
                return Some(target.clone());
            }
            if !f.contains_key(&0) {
                return None;
            }
        }
        if tokio::time::Instant::now() >= echeance {
            return None;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
}

/// Essaie chaque adresse de `host` à son tour, en partageant le délai : une IPv6
/// qu'un pare-feu avale ne prend pas tout le temps de l'IPv4 qui la suit.
async fn joindre_tcp(
    host: &str,
    port: u16,
    delai: std::time::Duration,
) -> std::io::Result<tokio::net::TcpStream> {
    let adresses: Vec<_> = tokio::net::lookup_host((host, port)).await?.collect();
    let tranche = delai / u32::try_from(adresses.len().max(1)).unwrap_or(1);
    let mut echec = std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        "could not resolve to any address",
    );
    for (i, a) in adresses.iter().enumerate() {
        let essai = tokio::net::TcpStream::connect(a);
        // La dernière garde ce qui reste : l'échéance de l'appelant la borne.
        let issue = if i + 1 == adresses.len() {
            Ok(essai.await)
        } else {
            tokio::time::timeout(tranche, essai).await
        };
        match issue {
            Ok(Ok(s)) => return Ok(s),
            Ok(Err(e)) => echec = e,
            Err(_) => echec = std::io::ErrorKind::TimedOut.into(),
        }
    }
    Err(echec)
}

/// Le plus long qu'une connexion de `-R` attend que sa destination réponde.
const DELAI_DESTINATION: std::time::Duration = std::time::Duration::from_secs(30);

/// La lecture d'un canal, dont le début a pu être lu en avance.
struct LecteurEnAvance {
    avance: std::collections::VecDeque<BlocCanal>,
    retenus: usize,
    /// Le canal est fermé : plus rien à lire en avance.
    ferme: bool,
    canal: LecteurDeCanal,
}

impl LecteurEnAvance {
    /// Lit le canal sans fin et met de côté ce qu'il porte ; rend la main au-delà
    /// de la moitié de `RETENUE_MAX_TUNNEL` : le relais compte ce qu'il en reprend,
    /// et couperait un client pour l'avoir laissé attendre. Annulable entre deux
    /// blocs.
    async fn prendre_de_l_avance(&mut self) {
        while self.retenus <= RETENUE_MAX_TUNNEL / 2 {
            if self.ferme {
                std::future::pending::<()>().await;
            }
            let bloc = self.canal.lire().await;
            match &bloc {
                BlocCanal::Octets(o) => self.retenus += o.len(),
                BlocCanal::Fin => {}
                BlocCanal::Ferme => self.ferme = true,
            }
            self.avance.push_back(bloc);
        }
    }
}

impl LectureCanal for LecteurEnAvance {
    async fn lire(&mut self) -> BlocCanal {
        match self.avance.pop_front() {
            Some(bloc) => bloc,
            None => self.canal.lire().await,
        }
    }
}

/// Relaie un canal `forwarded-tcpip` accepté vers sa destination locale.
///
/// Le canal se lit pendant qu'elle se fait attendre : au-delà de cent messages
/// non lus, russh cesserait de lire toute la connexion.
async fn relayer_vers_le_poste(
    channel: russh::Channel<russh::client::Msg>,
    target: Arc<RemoteTarget>,
) {
    let (lecture, ecriture) = channel.split();
    let mut lecteur = LecteurEnAvance {
        avance: std::collections::VecDeque::new(),
        retenus: 0,
        ferme: false,
        canal: LecteurDeCanal(lecture),
    };
    let connexion = tokio::time::timeout(
        DELAI_DESTINATION,
        joindre_tcp(&target.host, target.port, DELAI_DESTINATION),
    );
    tokio::pin!(connexion);
    // Au plafond de ce qui se lit en avance, on attend sans plus lire : la session
    // se fige alors, le temps que la destination réponde, sans rien perdre.
    let jointe = tokio::select! {
        jointe = &mut connexion => jointe,
        () = lecteur.prendre_de_l_avance() => connexion.await,
    };
    let Some(mut local) = jointe.ok().and_then(std::result::Result::ok) else {
        let _ = ecriture.close().await;
        return;
    };
    // En `-R`, le client est chez le serveur : la machine locale est la
    // destination. Le relais garde le canal lu (voir `RETENUE_MAX_TUNNEL`).
    let fin = target
        .counters
        .relay(&mut local, &mut lecteur, &mut ecriture.make_writer(), false)
        .await;
    let _ = ecriture.close().await;
    if fin == FinRelais::ClientMuet {
        tracing::warn!("{MESSAGE_CLIENT_MUET}");
    }
}

/// L'échec d'un rebond, nommé.
///
/// Un mot de passe manquant ou refusé y perd son marqueur : l'interface
/// demanderait celui de la cible, et l'enverrait à la cible. Le rebond prend le
/// sien dans le trousseau, où une session ouverte sur lui l'a mémorisé.
fn erreur_de_rebond(rebond: &Hop, e: anyhow::Error) -> anyhow::Error {
    let texte = format!("{e:#}");
    let ou = format!("{}@{}:{}", rebond.auth.user, rebond.addr, rebond.port);
    if texte.contains(PASSWORD_REQUIRED) || texte.contains(PASSWORD_REFUSED) {
        return anyhow!(
            "Le rebond {ou} demande un mot de passe{}. Ouvrez d'abord une session sur ce \
             rebond en mémorisant son mot de passe, puis réessayez.",
            if rebond.auth.password.is_some() {
                ", et refuse celui qui est mémorisé"
            } else {
                ", et aucun n'est mémorisé"
            }
        );
    }
    e.context(format!("Rebond {}:{}", rebond.addr, rebond.port))
}

/// Un rebond (bastion) d'une chaîne `ProxyJump`.
#[derive(Clone)]
pub struct Hop {
    pub addr: String,
    pub port: u16,
    pub auth: ClientAuth,
}

pub struct AvashSession {
    session: russh::client::Handle<AvashAuth>,
    /// L'hôte et le port joints, tels que `known_hosts` les nomme.
    hote: String,
    port: u16,
    regles: ReglesSsh,
    securite: SecuritePartagee,
    forwards: RemoteForwards,
    /// Partagé avec le Handler : levé le temps d'un `run_avec_agent`.
    agent_redirige: Arc<std::sync::atomic::AtomicBool>,
    /// Ce serveur a déjà accepté une redirection d'agent sur cette connexion.
    agent_accepte: std::sync::atomic::AtomicBool,
    /// Partagé avec le Handler : relais d'agent en cours, interrompus à la fin
    /// de chaque commande par la garde.
    relais_agent: RelaisAgent,
    /// Partagée avec le Handler, qui y note pourquoi la connexion est tombée.
    coupure: CoupurePartagee,
    /// Rebonds gardés vivants : le transport de cette session passe par leurs
    /// canaux ; les lâcher couperait la connexion.
    jumps: Vec<AvashSession>,
}

/// Tube nommé exposé par l'agent d'OpenSSH pour Windows (service `ssh-agent`).
#[cfg(windows)]
const OPENSSH_AGENT_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";

// L'agent SSH n'a pas le même transport selon la plateforme : socket Unix
// désigné par SSH_AUTH_SOCK sur Unix, tube nommé OpenSSH ou Pageant (PuTTY)
// sous Windows. Les deux fonctions ci-dessous portent donc toute la logique,
// génériques sur le transport ; seules les fonctions de connexion, côté
// appelant, sont spécifiques à la plateforme.

/// L'agent détient-il au moins une identité utilisable ?
async fn agent_porte_une_identite<S>(agent: &mut russh::keys::agent::client::AgentClient<S>) -> bool
where
    S: russh::keys::agent::client::AgentStream + Send + Unpin,
{
    agent
        .request_identities()
        .await
        .is_ok_and(|ids| !ids.is_empty())
}

/// La clé publique d'une clé déclarée, même chiffrée : le fichier `.pub` à côté,
/// l'en-tête du format OpenSSH, qui la porte en clair, ou le fichier lui-même
/// quand `IdentityFile` désigne la clé publique (privée dans l'agent seulement).
fn cle_publique_de(chemin: &Path) -> Option<russh::keys::PublicKey> {
    let mut pub_ = chemin.as_os_str().to_owned();
    pub_.push(".pub");
    russh::keys::load_public_key(PathBuf::from(pub_))
        .ok()
        .or_else(|| {
            russh::keys::PrivateKey::read_openssh_file(chemin)
                .ok()
                .map(|k| k.public_key().clone())
        })
        .or_else(|| russh::keys::load_public_key(chemin).ok())
}

/// Les clés de l'agent dans l'ordre où les présenter : celles que l'hôte déclare
/// d'abord, dans leur ordre, et elles seules si `seules`.
///
/// Un serveur coupe après quelques refus (`MaxAuthTries`, 6 chez OpenSSH) : dans
/// un agent bien garni, la bonne clé n'aurait jamais son tour, ni le mot de passe
/// après elle.
fn ordonner_identites(
    cles: impl Iterator<Item = russh::keys::PublicKey>,
    declarees: &[russh::keys::PublicKey],
    seules: bool,
) -> Vec<russh::keys::PublicKey> {
    let rang = |k: &russh::keys::PublicKey| {
        declarees
            .iter()
            .position(|d| d.key_data() == k.key_data())
            .unwrap_or(usize::MAX)
    };
    let mut cles: Vec<_> = cles.collect();
    if seules {
        cles.retain(|k| rang(k) != usize::MAX);
    }
    cles.sort_by_key(rang);
    cles
}

/// Les clés publiques que `auth` déclare, et si l'agent doit s'y tenir. Un hôte
/// qui n'en déclare aucune a les clés usuelles, comme chez `ssh`.
///
/// `IdentitiesOnly` ne filtre que si chaque clé déclarée se lit : une clé dont on
/// ne sait pas la partie publique (ancien format chiffré, jeton `%d`) serait
/// écartée à tort. Une clé reprise de la cible par un rebond qui n'en déclare pas
/// (`key_path` seul) passe en premier sans exclure les autres.
fn identites_declarees(auth: &ClientAuth) -> (Vec<russh::keys::PublicKey>, bool) {
    let mut usuelles = cles_usuelles(auth);
    // Celles sur jeton passent par l'agent : à ne pas écarter de sa liste.
    if let Some(ssh) = usuelles.first().and_then(|c| c.parent()) {
        let jetons = ["id_ecdsa_sk", "id_ed25519_sk"].map(|nom| ssh.join(nom));
        usuelles.extend(jetons.into_iter().filter(|c| cle_publique_de(c).is_some()));
    }
    let declarees = if auth.regles.cles_declarees.is_empty() {
        &usuelles
    } else {
        &auth.regles.cles_declarees
    };
    if auth.regles.cles_declarees.is_empty() {
        if let Some(repli) = auth.key_path.as_deref().and_then(cle_publique_de) {
            let usuelles = usuelles.iter().filter_map(|c| cle_publique_de(c));
            return (std::iter::once(repli).chain(usuelles).collect(), false);
        }
    }
    let lues: Vec<_> = declarees.iter().map(|c| cle_publique_de(c)).collect();
    let toutes_connues = declarees.iter().zip(&lues).all(|(chemin, lue)| {
        // Un fichier absent n'est pas une clé : `ssh` l'ignore aussi.
        lue.is_some() || (!chemin.exists() && !chemin.to_string_lossy().contains('%'))
    });
    let lues: Vec<_> = lues.into_iter().flatten().collect();
    let seules = auth.regles.identites_seules && toutes_connues && !lues.is_empty();
    (lues, seules)
}

/// Les fichiers de clé à présenter, dans l'ordre : celui de la fiche, puis les
/// autres `IdentityFile` de l'hôte. Un fichier absent parmi ceux-là se passe,
/// comme chez `ssh` ; celui de la fiche, absent, se dit.
fn fichiers_de_cle(auth: &ClientAuth) -> impl Iterator<Item = &Path> {
    let premier = auth.key_path.as_deref();
    premier.into_iter().chain(
        auth.regles
            .cles_declarees
            .iter()
            .map(PathBuf::as_path)
            .filter(move |c| Some(*c) != premier && c.exists()),
    )
}

/// Lit une clé privée ; l'erreur nomme le fichier, pour le message final.
fn charger_cle(chemin: &Path) -> std::result::Result<russh::keys::PrivateKey, String> {
    russh::keys::load_secret_key(chemin, None).map_err(|e| match e {
        russh::keys::Error::KeyIsEncrypted => format!(
            "la clé {} a une phrase de passe : chargez-la dans l'agent SSH (ssh-add)",
            chemin.display()
        ),
        e => format!(
            "la clé {} n'a pas pu être utilisée : {e:#}",
            chemin.display()
        ),
    })
}

/// Présente une clé lue sur le disque. Rend vrai quand le serveur l'accepte.
async fn presenter_cle(
    session: &mut russh::client::Handle<AvashAuth>,
    auth: &ClientAuth,
    cle: russh::keys::PrivateKey,
    essais: &mut Essais,
) -> bool {
    if !essais.admet(cle.public_key()) {
        return false;
    }
    essais.presentees.push(cle.public_key().clone());
    // Pour une clé RSA, `None` demanderait le hash historique SHA-1 (ssh-rsa),
    // refusé par les serveurs OpenSSH récents. On présente donc rsa-sha2-256.
    // Ignoré pour les autres types.
    let hash = matches!(cle.algorithm(), russh::keys::Algorithm::Rsa { .. })
        .then_some(russh::keys::HashAlg::Sha256);
    let cle = russh::keys::PrivateKeyWithHashAlg::new(Arc::new(cle), hash);
    let issue = session.authenticate_publickey(&auth.user, cle).await;
    essais.noter(issue)
}

/// Les clés usuelles présentes dans `~/.ssh`, pour un hôte qui n'en déclare
/// aucune ; aucune sinon.
fn cles_usuelles(auth: &ClientAuth) -> Vec<PathBuf> {
    let foyer = auth
        .regles
        .cles_usuelles
        .then(crate::repertoire_personnel)
        .flatten();
    foyer.map_or_else(Vec::new, |f| {
        CLES_USUELLES
            .iter()
            .map(|nom| f.join(".ssh").join(nom))
            .filter(|c| c.exists())
            .collect()
    })
}

/// Présente chaque identité de l'agent à la session, jusqu'à ce que l'une soit
/// acceptée. L'agent signe le défi : la clé privée ne quitte jamais l'agent.
async fn agent_authentifie<S>(
    session: &mut russh::client::Handle<AvashAuth>,
    auth: &ClientAuth,
    agent: &mut russh::keys::agent::client::AgentClient<S>,
    essais: &mut Essais,
) -> bool
where
    // AgentStream implique AsyncRead + AsyncWrite ; avec Send + Unpin, russh
    // fournit alors automatiquement le signataire attendu par la session.
    S: russh::keys::agent::client::AgentStream + Send + Unpin,
{
    let Ok(identities) = agent.request_identities().await else {
        return false;
    };
    // On ne gère que les clés publiques ; les certificats plus tard.
    let cles = identities.into_iter().filter_map(|id| match id {
        russh::keys::agent::AgentIdentity::PublicKey { key, .. } => Some(key),
        russh::keys::agent::AgentIdentity::Certificate { .. } => None,
    });
    let (declarees, seules) = identites_declarees(auth);
    for key in ordonner_identites(cles, &declarees, seules) {
        if !essais.admet(&key) {
            continue;
        }
        essais.presentees.push(key.clone());
        let hash = matches!(key.algorithm(), russh::keys::Algorithm::Rsa { .. })
            .then_some(russh::keys::HashAlg::Sha256);
        match session
            .authenticate_publickey_with(&auth.user, key, hash, agent)
            .await
        {
            // L'agent n'a pas signé (clé verrouillée, jeton retiré) : le serveur
            // n'a rien refusé, la clé suivante garde sa chance.
            Err(_) if !session.is_closed() => {}
            issue => {
                if essais.noter(issue) {
                    return true;
                }
            }
        }
    }
    false
}

/// Referme la redirection d'agent avec la commande qui l'avait ouverte, même
/// si elle sort en erreur.
struct GardeAgent {
    drapeau: Arc<std::sync::atomic::AtomicBool>,
    relais: RelaisAgent,
}
impl Drop for GardeAgent {
    fn drop(&mut self) {
        self.drapeau
            .store(false, std::sync::atomic::Ordering::Relaxed);
        // Abaisser le drapeau ne suffit pas : il ne gouverne que l'OUVERTURE de
        // nouveaux canaux, pas ceux déjà relayés. On interrompt donc chaque
        // relais : `abort()` (synchrone) lâche le flux du canal, dont le `Drop`
        // envoie `Close` au serveur et referme le lien vers l'agent.
        if let Ok(mut relais) = self.relais.lock() {
            for h in relais.drain(..) {
                h.abort();
            }
        }
    }
}

/// Bras de `tokio::select!` d'une commande annulable : ne se résout que lorsque
/// l'interface lève le drapeau d'annulation. On scrute plutôt qu'on n'attend un
/// `Notify` parce que le drapeau (un `AtomicBool` partagé) est déjà l'outil que
/// tout le reste des transferts consulte.
///
/// Prend l'`Option` et non `&Annulation` : `tokio::select!` évalue l'expression
/// asynchrone de chaque bras même quand sa condition `if` est fausse, donc un
/// `unwrap()` au point d'appel paniquerait sur une commande non annulable. Sans
/// drapeau, ce futur patiente indéfiniment et ne remporte jamais le `select!`.
pub async fn attendre_leve(annulation: Option<&crate::sftp::Annulation>) {
    match annulation {
        Some(a) => {
            while !a.load(Ordering::Relaxed) {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
        None => std::future::pending::<()>().await,
    }
}

/// Bras `tokio::select!` de la boucle d'exécution bornée : ne se résout qu'à
/// l'échéance fournie. Sans échéance (`run` non borné), il patiente
/// indéfiniment et ne remporte jamais le `select!`, comme `attendre_leve`.
async fn attendre_echeance(echeance: Option<tokio::time::Instant>) {
    match echeance {
        Some(t) => tokio::time::sleep_until(t).await,
        None => std::future::pending::<()>().await,
    }
}

/// Délai de garde de l'établissement d'UN maillon SSH : TCP, bannière,
/// échange de clés et authentification, sous une même échéance.
///
/// Sans borne, un hôte filtré laisse « connexion en cours » ~127 s
/// (retransmissions SYN), et un port qui accepte le TCP puis se tait (tarpit,
/// service gelé) pour toujours. 30 s comme le processus RDP, par maillon,
/// surchargeable par `AVASH_SSH_DELAI` (secondes).
const DELAI_CONNEXION_SSH: std::time::Duration = std::time::Duration::from_secs(30);

/// Délai de la question « l'agent SSH porte-t-il une identité ? », posée avant
/// de demander un mot de passe : un agent bloqué ne doit pas figer le
/// formulaire.
const DELAI_AGENT: std::time::Duration = std::time::Duration::from_secs(3);

/// Le délai de connexion en vigueur : `AVASH_SSH_DELAI` s'il vaut un nombre
/// entier de secondes non nul, 30 s sinon.
fn delai_connexion() -> std::time::Duration {
    delai_depuis(std::env::var("AVASH_SSH_DELAI").ok().as_deref())
}

/// Le délai d'ouverture d'un canal sur une session établie : deux fois celui de
/// la connexion. Un serveur lent à préparer le compte (PAM, dossier personnel
/// distant) ou un lien que remplit un transfert y tiennent ; un serveur qui ne
/// répond jamais rend la main.
fn delai_canal() -> std::time::Duration {
    delai_connexion() * 2
}

/// Le délai d'un canal de tunnel : le serveur joint d'abord la destination, et
/// son propre abandon (127 s sous Linux) doit pouvoir arriver.
const DELAI_CANAL_TUNNEL: std::time::Duration = std::time::Duration::from_secs(150);

/// Le plus long qu'on attend la réponse à une demande sur un canal. Au silence,
/// on continue : des serveurs ne répondent jamais.
const DELAI_VERDICT: std::time::Duration = std::time::Duration::from_secs(5);

/// Ce que le serveur répond à la demande qui vient de partir sur ce canal :
/// accordée, refusée, ou canal clos (`None`). Au silence, accordée.
async fn verdict_du_canal(canal: &mut russh::Channel<russh::client::Msg>) -> Option<bool> {
    let reponse = async {
        loop {
            match canal.wait().await {
                Some(russh::ChannelMsg::Success) => break Some(true),
                Some(russh::ChannelMsg::Failure) => break Some(false),
                Some(russh::ChannelMsg::Close | russh::ChannelMsg::Eof) | None => break None,
                // Ajustement de fenêtre, etc. : on attend encore le verdict.
                Some(_) => {}
            }
        }
    };
    tokio::time::timeout(DELAI_VERDICT, reponse)
        .await
        .unwrap_or(Some(true))
}

fn delai_depuis(valeur: Option<&str>) -> std::time::Duration {
    valeur
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|s| *s > 0)
        .map_or(DELAI_CONNEXION_SSH, std::time::Duration::from_secs)
}

/// L'étape d'un maillon qui n'a pas abouti dans le délai : le message dit
/// laquelle, parce que le geste n'est pas le même (hôte éteint, service muet,
/// agent bloqué).
#[derive(Clone, Copy)]
enum Etape {
    Tcp,
    CanalDuRebond,
    Poignee,
    Authentification,
    Terminal,
    Sftp,
    Commande,
    Ecoute,
}

fn message_delai(host: &str, port: u16, delai: std::time::Duration, etape: Etape) -> String {
    let duree = if delai.subsec_millis() == 0 {
        format!("{} s", delai.as_secs())
    } else {
        format!("{} ms", delai.as_millis())
    };
    let pourquoi = match etape {
        Etape::Tcp => "connexion TCP sans réponse : hôte éteint, injoignable, ou pare-feu qui ignore la demande ?",
        Etape::CanalDuRebond => "le rebond n'a pas ouvert le canal vers cet hôte",
        Etape::Poignee => "TCP accepté mais pas de bannière SSH ni d'échange de clés : est-ce bien un serveur SSH ?",
        Etape::Authentification => "l'authentification n'a pas abouti : serveur ou agent SSH bloqué ?",
        Etape::Terminal => "session ouverte, mais le serveur n'a pas ouvert de terminal",
        Etape::Sftp => "le serveur n'a pas ouvert de canal SFTP : il n'en admet peut-être qu'un par session",
        Etape::Commande => "le serveur n'a pas ouvert de canal pour la commande",
        Etape::Ecoute => "le serveur n'a pas répondu à la demande d'écoute",
    };
    format!("{host}:{port} n'a pas répondu en {duree} ({pourquoi}).")
}

/// Borne une question posée à l'agent SSH : sans réponse dans le délai, on le
/// tient pour vide (et on le dit au journal) plutôt que d'attendre sans fin.
async fn borne_agent(
    question: impl std::future::Future<Output = bool>,
    delai: std::time::Duration,
) -> bool {
    if let Ok(reponse) = tokio::time::timeout(delai, question).await {
        reponse
    } else {
        tracing::warn!(
            "L'agent SSH n'a pas répondu en {} ms : on le tient pour vide.",
            delai.as_millis()
        );
        false
    }
}

/// Remet un bloc de sortie au canal du terminal SANS attendre : plein, le bloc
/// est gardé en attente et le pump reste libre de servir le clavier. Rend
/// `false` si le canal est fermé (l'onglet est parti).
fn remettre_sortie(
    out_tx: &mpsc::Sender<Vec<u8>>,
    bloc: Vec<u8>,
    en_attente: &mut Option<Vec<u8>>,
) -> bool {
    match out_tx.try_send(bloc) {
        Ok(()) => true,
        Err(mpsc::error::TrySendError::Full(bloc)) => {
            *en_attente = Some(bloc);
            true
        }
        Err(mpsc::error::TrySendError::Closed(_)) => false,
    }
}

/// Plafond de la sortie GARDÉE d'une commande one-shot.
const PLAFOND_SORTIE: usize = 1024 * 1024;

/// Au-delà du plafond, ce qu'on accepte encore de lire, sans le garder, pour
/// obtenir le vrai code de sortie : 64 Mio ou 2 s, le premier atteint.
const PURGE_MAX_OCTETS: u64 = 64 * 1024 * 1024;
const PURGE_MAX_DUREE: std::time::Duration = std::time::Duration::from_secs(2);

/// L'erreur d'une commande plafonnée dont le code de sortie n'a pas pu être
/// obtenu, pour les appelants qui exigent un code (voir [`Sortie::en_paire`]).
const SORTIE_PLAFONNEE: &str = "La sortie de la commande distante dépasse le plafond de 1 Mio, \
     et son code de sortie n'est pas arrivé : code de sortie inconnu.";

/// Le résultat d'une commande one-shot.
///
/// Le `exit-status` arrive après les données : au plafond de 1 Mio, on garde
/// le début, on le dit (`tronquee`), et on continue de lire SANS garder, dans
/// une borne (`PURGE_MAX_OCTETS`, `PURGE_MAX_DUREE`), pour obtenir le vrai
/// code ; s'il n'arrive pas, `code` vaut `None`, jamais un 0 supposé. La borne
/// protège d'un serveur qui répond `cat /dev/zero` : canal fermé au plus tard
/// 2 s ou 64 Mio après le plafond.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sortie {
    /// Sortie standard et d'erreur mêlées, au plus 1 Mio.
    pub texte: String,
    /// Le code envoyé par le serveur ; `None` seulement quand la sortie a été
    /// tronquée et que le code n'est pas arrivé dans la borne.
    pub code: Option<u32>,
    /// La sortie dépassait 1 Mio : `texte` n'en porte que le début.
    pub tronquee: bool,
}

impl Sortie {
    /// La mention qu'un affichage ajoute à une sortie tronquée.
    pub const MENTION_TRONQUEE: &'static str = "[sortie tronquée : seul le premier Mio est gardé]";

    /// Pour les appelants qui exigent un code : le texte (mention de
    /// troncature ajoutée s'il y a lieu) et le code, ou une erreur quand le
    /// code est inconnu.
    ///
    /// # Errors
    /// Si la sortie a été tronquée sans que le code de sortie arrive.
    pub fn en_paire(self) -> Result<(String, u32)> {
        let Some(code) = self.code else {
            anyhow::bail!(SORTIE_PLAFONNEE);
        };
        let mut texte = self.texte;
        if self.tronquee {
            texte.push('\n');
            texte.push_str(Self::MENTION_TRONQUEE);
            texte.push('\n');
        }
        Ok((texte, code))
    }
}

/// Accumule la sortie d'une commande : octets bruts jusqu'au plafond (décodés
/// une fois à la fin), puis purge bornée.
#[derive(Default)]
struct Collecte {
    octets: Vec<u8>,
    tronquee: bool,
    purges: u64,
    fin_purge: Option<tokio::time::Instant>,
}

impl Collecte {
    /// Reçoit un bloc ; `false` quand la purge a atteint sa borne d'octets.
    fn recevoir(&mut self, data: &[u8]) -> bool {
        if self.tronquee {
            self.purges += data.len() as u64;
        } else {
            let place = PLAFOND_SORTIE - self.octets.len();
            if data.len() <= place {
                self.octets.extend_from_slice(data);
                return true;
            }
            self.octets.extend_from_slice(&data[..place]);
            self.tronquee = true;
            self.fin_purge = Some(tokio::time::Instant::now() + PURGE_MAX_DUREE);
            self.purges = (data.len() - place) as u64;
        }
        self.purges < PURGE_MAX_OCTETS
    }

    /// Le texte gardé. Tronqué, il peut finir au milieu d'un caractère : la
    /// fin incomplète est retirée plutôt que changée en U+FFFD.
    fn texte(&self) -> String {
        let mut octets = &self.octets[..];
        if self.tronquee {
            if let Err(e) = std::str::from_utf8(octets) {
                if e.error_len().is_none() {
                    octets = &octets[..e.valid_up_to()];
                }
            }
        }
        String::from_utf8_lossy(octets).into_owned()
    }
}

/// Les échanges de clés proposés, par ordre de préférence : la liste de russh,
/// avec les trois ECDH sur courbes NIST rangés après Curve25519 et avant
/// Diffie-Hellman, à la place qu'`OpenSSH` leur donne. russh les compile sans
/// les proposer de lui-même, et un serveur qui n'offre qu'eux serait refusé.
fn echanges_preferes() -> Vec<russh::kex::Name> {
    let mut liste = russh::Preferred::DEFAULT.kex.into_owned();
    let avant = liste
        .iter()
        .position(|n| n.as_ref().starts_with("diffie-hellman"))
        .unwrap_or(liste.len());
    liste.splice(
        avant..avant,
        [
            russh::kex::ECDH_SHA2_NISTP256,
            russh::kex::ECDH_SHA2_NISTP384,
            russh::kex::ECDH_SHA2_NISTP521,
        ],
    );
    liste
}

impl AvashSession {
    /// Config russh commune (keepalive : détecte une coupure NAT au lieu de
    /// laisser une session zombie).
    ///
    /// Pas d'`inactivity_timeout` : russh l'applique à toute la vie de la
    /// session, pas à la seule phase qui précède l'authentification, et une
    /// session établie est déjà surveillée par le keepalive (30 s, trois
    /// essais). L'établissement est borné par `DELAI_CONNEXION_SSH`.
    ///
    /// `connus` : les types de clé que `known_hosts` porte déjà pour l'hôte. Ils
    /// passent en tête, comme chez OpenSSH : annoncés dans l'ordre de russh, un
    /// serveur connu par sa clé ECDSA présenterait son Ed25519, prise à tort
    /// pour une clé changée.
    fn config(connus: &[russh::keys::Algorithm]) -> Arc<russh::client::Config> {
        let memes = |a: &russh::keys::Algorithm, b: &russh::keys::Algorithm| match (a, b) {
            // Le hachage est celui de la signature, pas de la clé.
            (russh::keys::Algorithm::Rsa { .. }, russh::keys::Algorithm::Rsa { .. }) => true,
            _ => a == b,
        };
        let mut types = russh::Preferred::DEFAULT.key.into_owned();
        // Tri stable : l'ordre de russh départage le reste.
        types.sort_by_key(|t| !connus.iter().any(|c| memes(c, t)));
        Arc::new(russh::client::Config {
            keepalive_interval: Some(std::time::Duration::from_secs(30)),
            keepalive_max: 3,
            // russh laisse l'algorithme de Nagle actif par défaut. Sur une
            // session interactive, une frappe serait retenue tant que le
            // segment précédent n'est pas acquitté, ce qui retarde l'écho du
            // shell. OpenSSH pose TCP_NODELAY sans condition pour cette raison.
            nodelay: true,
            preferred: russh::Preferred {
                kex: std::borrow::Cow::Owned(echanges_preferes()),
                key: std::borrow::Cow::Owned(types),
                ..russh::Preferred::DEFAULT
            },
            ..Default::default()
        })
    }

    fn handler(
        host: &str,
        port: u16,
        regles: &ReglesSsh,
    ) -> (
        AvashAuth,
        HostKeyVerdict,
        SecuritePartagee,
        RemoteForwards,
        Arc<std::sync::atomic::AtomicBool>,
        RelaisAgent,
        CoupurePartagee,
    ) {
        let verdict: HostKeyVerdict = Arc::new(std::sync::Mutex::new(None));
        let securite: SecuritePartagee = Arc::default();
        let forwards: RemoteForwards = Arc::new(std::sync::Mutex::new(HashMap::new()));
        let agent_redirige = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let relais_agent: RelaisAgent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let coupure = CoupurePartagee::default();
        let handler = AvashAuth {
            host: host.to_string(),
            port,
            cle_connue_exigee: regles.cle_connue_exigee,
            autres_known_hosts: regles.autres_known_hosts.clone(),
            known_hosts_remplace: regles.known_hosts_remplace,
            verdict: verdict.clone(),
            securite: securite.clone(),
            forwards: forwards.clone(),
            agent_redirige: agent_redirige.clone(),
            relais_agent: relais_agent.clone(),
            coupure: coupure.clone(),
        };
        (
            handler,
            verdict,
            securite,
            forwards,
            agent_redirige,
            relais_agent,
            coupure,
        )
    }

    /// L'état de sécurité de cette session, tel que la poignée de main l'a
    /// établi (une copie : un renouvellement de clés ultérieur ne la modifie
    /// pas, il faut la redemander).
    ///
    /// Rapporter un premier contact le solde : la clé redevient « connue » pour
    /// les sessions suivantes (voir `CLES_A_MONTRER`). Les rebonds de la chaîne
    /// sont interrogés de même, et ceux dont la clé vient d'être apprise sont
    /// nommés dans `rebonds_premier_contact`.
    #[must_use]
    pub fn securite(&self) -> SecuriteSession {
        let mut etat = self.securite.verrou().clone();
        if etat.cle_hote == Some(EtatCleHote::PremierContact) {
            let (nom, port) = self.regles.sous(&self.hote, self.port);
            cle_montree(&nom, port, &etat.empreinte_cle_hote);
        }
        etat.rebonds_premier_contact = self
            .jumps
            .iter()
            .filter(|rebond| rebond.securite().cle_hote == Some(EtatCleHote::PremierContact))
            .map(|rebond| format!("{}:{}", rebond.hote, rebond.port))
            .collect();
        etat
    }

    /// Connexion directe (TCP), sans rebond, bornée par le délai de connexion.
    pub async fn connect(host: &str, port: u16, auth: &ClientAuth) -> Result<Self> {
        Self::connect_borne(host, port, auth, delai_connexion()).await
    }

    /// [`connect`](Self::connect) sous un délai explicite. Un mot de passe périmé
    /// ne cache pas la bonne clé : refusé alors que des clés lui avaient laissé
    /// leur tour, une seconde connexion les présente toutes, sans lui.
    async fn connect_borne(
        host: &str,
        port: u16,
        auth: &ClientAuth,
        delai: std::time::Duration,
    ) -> Result<Self> {
        if let Some(sans) = sans_perime(host, port, auth) {
            // La clé n'ouvre plus : le mot de passe, peut-être retapé, sert de
            // nouveau.
            if let Ok(s) = Self::connect_une_fois(host, port, &sans, delai).await {
                return Ok(s);
            }
        }
        let premiere = Self::connect_une_fois(host, port, auth, delai).await;
        let e = match premiere {
            Ok(s) => return Ok(s),
            Err(e) => e,
        };
        let Some(autre) = a_rejouer(&e, auth) else {
            return Err(e);
        };
        let seconde = Self::connect_une_fois(host, port, &autre, delai).await;
        trancher(e, seconde).inspect(|s| s.noter_un_perime(auth, &autre))
    }

    /// Une clé a ouvert après le refus du mot de passe : le retenir, et le dire
    /// dans l'état de la session.
    fn noter_un_perime(&self, premier: &ClientAuth, second: &ClientAuth) {
        if premier.password.is_some() && second.password.is_none() {
            self.marquer_perime(premier);
        }
    }

    fn marquer_perime(&self, auth: &ClientAuth) {
        if let Some(cle) = cle_de_perime(&self.hote, self.port, auth) {
            PERIMES.verrou().insert(cle);
            self.securite.verrou().mot_de_passe_perime = true;
        }
    }

    /// Une connexion : TCP, bannière, échange de clés et authentification
    /// partagent une même échéance.
    async fn connect_une_fois(
        host: &str,
        port: u16,
        auth: &ClientAuth,
        delai: std::time::Duration,
    ) -> Result<Self> {
        let echeance = tokio::time::Instant::now() + delai;
        let socket = match tokio::time::timeout_at(echeance, joindre_tcp(host, port, delai)).await {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                return Err(anyhow::Error::new(e))
                    .with_context(|| format!("Connexion SSH à {host}:{port}"))
            }
            Err(_) => return Err(anyhow!(message_delai(host, port, delai, Etape::Tcp))),
        };
        // Le TCP est ouvert ici (pour le borner) et non par
        // `russh::client::connect` : pas d'algorithme de Nagle sur une session
        // interactive (voir `config`).
        if let Err(e) = socket.set_nodelay(true) {
            tracing::warn!("TCP_NODELAY refusé sur {host}:{port} : {e}");
        }
        if let Err(e) = borner_les_acquittements(&socket) {
            tracing::warn!("Délai d'acquittement TCP refusé sur {host}:{port} : {e}");
        }
        Self::etablir(socket, host, port, auth, delai, echeance, false).await
    }

    /// Bannière, échange de clés et authentification sur un flux déjà ouvert
    /// (TCP direct ou canal d'un rebond), sous l'échéance du maillon.
    async fn etablir<S>(
        flux: S,
        host: &str,
        port: u16,
        auth: &ClientAuth,
        delai: std::time::Duration,
        echeance: tokio::time::Instant,
        via_rebond: bool,
    ) -> Result<Self>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let (nom_de_cle, port_de_cle) = auth.regles.sous(host, port);
        let (handler, verdict, securite, forwards, agent_redirige, relais_agent, coupure) =
            Self::handler(&nom_de_cle, port_de_cle, &auth.regles);
        let config = Self::config(&types_de_cle_connus(&nom_de_cle, port_de_cle, &auth.regles));
        let poignee = russh::client::connect_stream(config, flux, handler);
        let mut session = match tokio::time::timeout_at(echeance, poignee).await {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                // Un refus de clé d'hôte porte un message explicite : on le
                // remonte tel quel plutôt que le "Unknown key" de russh.
                if let Some(reason) = verdict.verrou().take() {
                    return Err(anyhow!(reason));
                }
                let ou = if via_rebond { " via le rebond" } else { "" };
                return Err(e).with_context(|| format!("Connexion SSH à {host}:{port}{ou}"));
            }
            Err(_) => return Err(anyhow!(message_delai(host, port, delai, Etape::Poignee))),
        };
        let mut perime = false;
        let authentification = Self::authenticate(&mut session, auth, &mut perime);
        match tokio::time::timeout_at(echeance, authentification).await {
            Ok(issue) => securite.verrou().authentification = Some(issue?),
            Err(_) => {
                return Err(anyhow!(message_delai(
                    host,
                    port,
                    delai,
                    Etape::Authentification
                )))
            }
        }
        let etablie = Self {
            session,
            hote: host.to_owned(),
            port,
            regles: auth.regles.clone(),
            securite,
            forwards,
            agent_redirige,
            agent_accepte: std::sync::atomic::AtomicBool::default(),
            relais_agent,
            coupure,
            jumps: Vec::new(),
        };
        if perime {
            etablie.marquer_perime(auth);
        }
        Ok(etablie)
    }

    /// Connexion à travers zéro, un ou plusieurs rebonds (`ProxyJump`).
    ///
    /// Chaque rebond est joint par un canal `direct-tcpip` ouvert sur le
    /// précédent : exactement ce que fait `ssh -J`. La clé d'hôte de CHAQUE
    /// maillon est vérifiée (`known_hosts`), pas seulement celle de la cible.
    pub async fn connect_via(
        hops: &[Hop],
        host: &str,
        port: u16,
        auth: &ClientAuth,
    ) -> Result<Self> {
        Self::connect_via_borne(hops, host, port, auth, delai_connexion()).await
    }

    /// [`connect_via`](Self::connect_via) sous un délai explicite, compté par
    /// maillon : chaque rebond et la cible ont chacun le leur.
    async fn connect_via_borne(
        hops: &[Hop],
        host: &str,
        port: u16,
        auth: &ClientAuth,
        delai: std::time::Duration,
    ) -> Result<Self> {
        let Some((first, rest)) = hops.split_first() else {
            return Self::connect_borne(host, port, auth, delai).await;
        };
        let mut chain: Vec<AvashSession> = Vec::new();
        let mut current = Self::connect_borne(&first.addr, first.port, &first.auth, delai)
            .await
            .map_err(|e| erreur_de_rebond(first, e))?;
        for hop in rest {
            let next = current
                .connect_hop(&hop.addr, hop.port, &hop.auth, delai)
                .await
                .map_err(|e| erreur_de_rebond(hop, e))?;
            chain.push(current);
            current = next;
        }
        let mut target = current.connect_hop(host, port, auth, delai).await?;
        chain.push(current);
        target.jumps = chain;
        Ok(target)
    }

    /// [`connect_borne`](Self::connect_borne) à travers le canal de CE rebond.
    async fn connect_hop(
        &self,
        host: &str,
        port: u16,
        auth: &ClientAuth,
        delai: std::time::Duration,
    ) -> Result<Self> {
        if let Some(sans) = sans_perime(host, port, auth) {
            if let Ok(s) = self.connect_hop_une_fois(host, port, &sans, delai).await {
                return Ok(s);
            }
        }
        let premiere = self.connect_hop_une_fois(host, port, auth, delai).await;
        let e = match premiere {
            Ok(s) => return Ok(s),
            Err(e) => e,
        };
        let Some(autre) = a_rejouer(&e, auth) else {
            return Err(e);
        };
        let seconde = self.connect_hop_une_fois(host, port, &autre, delai).await;
        trancher(e, seconde).inspect(|s| s.noter_un_perime(auth, &autre))
    }

    /// Ouvre une session SSH sur `host:port` à travers le canal de CE rebond,
    /// sous le délai du maillon.
    async fn connect_hop_une_fois(
        &self,
        host: &str,
        port: u16,
        auth: &ClientAuth,
        delai: std::time::Duration,
    ) -> Result<Self> {
        let echeance = tokio::time::Instant::now() + delai;
        let ouverture =
            self.session
                .channel_open_direct_tcpip(host, u32::from(port), "127.0.0.1", 0);
        let channel = match tokio::time::timeout_at(echeance, ouverture).await {
            Ok(canal) => {
                canal.with_context(|| format!("Le rebond n'a pas pu joindre {host}:{port}"))?
            }
            Err(_) => {
                return Err(anyhow!(message_delai(
                    host,
                    port,
                    delai,
                    Etape::CanalDuRebond
                )))
            }
        };
        Self::etablir(
            channel.into_stream(),
            host,
            port,
            auth,
            delai,
            echeance,
            true,
        )
        .await
    }

    /// Présente les clés : celles de l'hôte, celles de l'agent, puis les
    /// usuelles. Rend la méthode qui a abouti ; ce qui a empêché de lire un
    /// fichier va dans `raisons`.
    async fn authenticate_cles(
        session: &mut russh::client::Handle<AvashAuth>,
        auth: &ClientAuth,
        essais: &mut Essais,
        raisons: &mut Vec<(PathBuf, String)>,
    ) -> Result<Option<MethodeAuth>> {
        if auth.regles.sans_cle {
            return Ok(None);
        }
        for chemin in fichiers_de_cle(auth) {
            match charger_cle(chemin) {
                Ok(cle) => {
                    if presenter_cle(session, auth, cle, essais).await {
                        return Ok(Some(MethodeAuth::Cle));
                    }
                }
                // La clé n'est pas utilisable ici : on passe à la suivante,
                // comme OpenSSH le fait pour une identité qu'il ne peut pas
                // charger (« no such identity »).
                Err(raison) => raisons.push((chemin.to_owned(), raison)),
            }
        }
        // Agent SSH : comme OpenSSH, on tente les clés chargées dans l'agent
        // (ssh-agent, gpg-agent, Pageant/pipe sous Windows via connect_env).
        // Une clé déverrouillée une fois, ou sur jeton matériel, évite de
        // saisir quoi que ce soit.
        if Self::authenticate_agent(session, auth, essais).await? {
            return Ok(Some(MethodeAuth::Agent));
        }
        // Un mot de passe connu passe avant les clés usuelles, que personne n'a
        // déclarées : trois refus suffisent à un serveur durci pour couper. Encore
        // faut-il que le serveur en prenne un ; `none`, que `ssh` envoie toujours
        // et que sshd ne compte pas en premier, le dit.
        if essais.reserve && essais.methodes.is_empty() && !cles_usuelles(auth).is_empty() {
            let issue = session.authenticate_none(&auth.user).await;
            if let (Err(e), true) = (&issue, essais.presentees.is_empty()) {
                return Err(anyhow!("{e}"));
            }
            if essais.noter(issue) {
                return Ok(Some(MethodeAuth::Aucune));
            }
        }
        if essais.reserve && reclame_un_mot_de_passe(&essais.methodes) {
            return Ok(None);
        }
        Ok(Self::authenticate_cles_usuelles(session, auth, essais, raisons).await)
    }

    /// Après l'agent, qui a présenté les siennes d'abord : une clé usuelle
    /// chiffrée y est souvent chargée.
    async fn authenticate_cles_usuelles(
        session: &mut russh::client::Handle<AvashAuth>,
        auth: &ClientAuth,
        essais: &mut Essais,
        raisons: &mut Vec<(PathBuf, String)>,
    ) -> Option<MethodeAuth> {
        for chemin in cles_usuelles(auth) {
            match charger_cle(&chemin) {
                Ok(cle) => {
                    if presenter_cle(session, auth, cle, essais).await {
                        return Some(MethodeAuth::Cle);
                    }
                }
                Err(raison) => raisons.push((chemin, raison)),
            }
        }
        None
    }

    /// Envoie le mot de passe, par `password` puis par `keyboard-interactive`.
    /// Rend la méthode qui a abouti ; `refuse` dit si le serveur l'a refusé.
    async fn authenticate_mot_de_passe(
        session: &mut russh::client::Handle<AvashAuth>,
        auth: &ClientAuth,
        password: &str,
        essais: &mut Essais,
        refuse: &mut bool,
    ) -> Result<Option<MethodeAuth>> {
        // Un serveur qui ne prend que l'invite PAM compte `password` comme un
        // refus de plus : on ne lui envoie pas ce qu'il dit ne pas accepter.
        let pam_seul = !essais.methodes.is_empty()
            && !essais.methodes.contains(&"password")
            && essais.methodes.contains(&"keyboard-interactive");
        if !pam_seul {
            let issue = session.authenticate_password(&auth.user, password).await;
            if let (Err(e), true) = (&issue, essais.presentees.is_empty()) {
                return Err(anyhow!("{e}"));
            }
            if essais.noter(issue) {
                return Ok(Some(MethodeAuth::MotDePasse));
            }
            // Une coupure juste après des clés refusées : il n'a peut-être pas été
            // lu. Une connexion pour lui seul le dira (`RefusRejouable`).
            if essais.coupe && !essais.presentees.is_empty() {
                return Ok(None);
            }
            *refuse = true;
        }
        // `password` refusé ne veut pas dire « mauvais mot de passe » : un
        // hôte dont PAM mène l'authentification désactive souvent
        // `PasswordAuthentication` et fait conduire la conversation par PAM,
        // en `keyboard-interactive`. OpenSSH bascule de même.
        if !essais.coupe {
            match Self::authenticate_clavier(session, &auth.user, password).await {
                Ok(IssueClavier::Reussie) => return Ok(Some(MethodeAuth::ClavierInteractif)),
                // La dernière réponse du serveur fait foi pour ce qu'il
                // accepte encore.
                Ok(IssueClavier::Refusee(apres, partiel)) => {
                    essais.partiel |= partiel;
                    *refuse = true;
                    if !apres.is_empty() {
                        essais.methodes = apres;
                    }
                }
                // Coupé sur un refus de trop : c'est un refus, sauf si des clés ont
                // pris les essais, comme ci-dessus.
                Err(e) if (*refuse || pam_seul) && e.is::<russh::Error>() => {
                    *refuse = essais.presentees.is_empty() || essais.ecartees;
                    essais.coupe = true;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(None)
    }

    /// `perime` : une clé a ouvert la session après le refus du mot de passe.
    async fn authenticate(
        session: &mut russh::client::Handle<AvashAuth>,
        auth: &ClientAuth,
        perime: &mut bool,
    ) -> Result<MethodeAuth> {
        // Raison pour laquelle une clé n'a pas servi (chiffrée par phrase de
        // passe, format non géré, droits) : gardée pour l'erreur finale, pas
        // fatale en soi. L'agent et le mot de passe restent à essayer.
        let mut raisons: Vec<(PathBuf, String)> = Vec::new();
        let mut essais = Essais {
            reserve: auth.password.is_some(),
            ..Essais::default()
        };
        if let Some(methode) =
            Self::authenticate_cles(session, auth, &mut essais, &mut raisons).await?
        {
            return Ok(methode);
        }
        // Le mot de passe, refusé ou resté sans réponse d'un serveur qui coupe.
        let mut refuse = false;
        if let Some(password) = auth.password.as_ref().filter(|_| !essais.coupe) {
            let issue =
                Self::authenticate_mot_de_passe(session, auth, password, &mut essais, &mut refuse);
            if let Some(methode) = issue.await? {
                return Ok(methode);
            }
            // Refusé : les clés usuelles, mises derrière lui, ont leur tour.
            essais.reserve = false;
            if !auth.regles.sans_cle {
                if let Some(methode) =
                    Self::authenticate_cles_usuelles(session, auth, &mut essais, &mut raisons).await
                {
                    *perime = !essais.partiel;
                    return Ok(methode);
                }
                // Coupé avant la dernière : une autre connexion les présentera.
                essais.ecartees |= essais.coupe && !cles_usuelles(auth).is_empty();
            }
        }
        // Marqueur reconnu par l'interface : elle demande alors le mot de
        // passe et retente, plutôt que d'afficher un échec sans recours.
        // La raison de l'échec de la clé n'apparaît qu'ici, en fin de course,
        // pour ne pas masquer un succès par l'agent ou le mot de passe.
        // Une clé que l'agent a présentée n'a pas manqué : rien à en dire.
        raisons.retain(|(c, _)| cle_publique_de(c).is_none_or(|k| !essais.presentee(&k)));
        let detail_cle = if raisons.is_empty() {
            String::new()
        } else {
            let raisons: Vec<_> = raisons.into_iter().map(|(_, r)| r).collect();
            format!(" ({})", raisons.join(" ; "))
        };
        if auth.password.is_none() {
            // Le mot de passe ne se demande que si le serveur en accepte un,
            // sinon il serait tapé en vain. Comme OpenSSH, une requête `none`
            // obtient la liste des méthodes acceptées ; coupé avant, le serveur
            // l'a dite en refusant la clé d'avant.
            if !essais.coupe {
                let issue = session.authenticate_none(&auth.user).await;
                if let (Err(e), true) = (&issue, essais.presentees.is_empty()) {
                    return Err(anyhow!("{e}"));
                }
                if essais.noter(issue) {
                    return Ok(MethodeAuth::Aucune);
                }
            }
            let methodes = &essais.methodes;
            if !reclame_un_mot_de_passe(methodes) {
                return Err(anyhow!(
                    "Le serveur n'accepte pas de mot de passe pour « {} » ; il propose : {}. \
                     Aucune clé déclarée ni chargée dans l'agent n'a été acceptée.{detail_cle}",
                    auth.user,
                    if methodes.is_empty() {
                        "aucune méthode".to_owned()
                    } else {
                        methodes.join(", ")
                    }
                ));
            }
            return Err(anyhow!(
                "{PASSWORD_REQUIRED} Aucune méthode d'authentification n'a abouti pour « {} ». \
                 Un mot de passe est nécessaire.{detail_cle}",
                auth.user
            ));
        }
        Err(Self::refus_final(auth, &essais, refuse, &detail_cle))
    }

    /// L'erreur d'un mot de passe qui n'a pas ouvert : refusé, ou resté sans tour.
    fn refus_final(
        auth: &ClientAuth,
        essais: &Essais,
        refuse: bool,
        detail_cle: &str,
    ) -> anyhow::Error {
        if !refuse && essais.coupe {
            return anyhow::Error::new(RefusRejouable {
                message: format!(
                    "Le serveur a coupé après {} clés refusées, avant le mot de passe de « {} ». \
                     Déclarez la bonne clé (IdentityFile) et IdentitiesOnly yes, ou \
                     IdentityFile none, pour cet hôte.{detail_cle}",
                    essais.presentees.len(),
                    auth.user
                ),
                par_cle: false,
            });
        }
        let restantes = &essais.methodes;
        let echec = |message: String| {
            if essais.ecartees {
                anyhow::Error::new(RefusRejouable {
                    message,
                    par_cle: true,
                })
            } else {
                anyhow!(message)
            }
        };
        if restantes.is_empty() {
            return echec(format!(
                "Authentification échouée pour {}.{detail_cle}",
                auth.user
            ));
        }
        // Le mot de passe a été refusé et le serveur en prend encore un : une
        // nouvelle saisie a un sens. Sinon (clé seule désormais), redemander
        // ferait taper en vain, et l'échec reste sans marqueur.
        let marqueur = if reclame_un_mot_de_passe(restantes) {
            format!("{PASSWORD_REFUSED} ")
        } else {
            String::new()
        };
        echec(format!(
            "{marqueur}Authentification échouée pour {}. Le serveur propose encore : {}.{detail_cle}",
            auth.user,
            restantes.join(", ")
        ))
    }

    /// Le message d'échec qui nomme l'invite à laquelle Avash ne sait pas
    /// répondre. Extrait de `authenticate_clavier` pour être testable : le
    /// texte de l'invite vient du SERVEUR, donc d'une source non fiable.
    fn message_prompt_non_supporte(prompt: &str) -> String {
        format!(
            "Le serveur demande « {} », qui n'est pas un mot de passe \
             (la réponse s'afficherait en clair). Avash ne sait pas \
             encore répondre à une authentification à plusieurs facteurs.",
            texte_distant_sur(prompt)
        )
    }

    /// Authentification `keyboard-interactive`, en répondant le mot de passe.
    ///
    /// C'est le mécanisme par lequel un serveur délègue la conversation à PAM :
    /// il pose des questions, le client répond. Le cas courant est une invite
    /// unique et masquée (« Password: »), à laquelle on répond le mot de passe
    /// déjà saisi.
    ///
    /// **On ne répond pas à n'importe quoi.** Une invite en clair (`echo`),
    /// c'est-à-dire dont la réponse s'affiche, n'est pas un mot de passe : ce
    /// peut être un code à usage unique, une question de sécurité, un choix de
    /// second facteur. Y envoyer le mot de passe le livrerait en clair à
    /// l'écran du serveur, et n'aboutirait pas. Dans ce cas on renonce en
    /// nommant ce que le serveur demandait, ce qui vaut mieux qu'un échec muet.
    async fn authenticate_clavier(
        session: &mut russh::client::Handle<AvashAuth>,
        user: &str,
        password: &str,
    ) -> Result<IssueClavier> {
        use russh::client::KeyboardInteractiveAuthResponse as Reponse;

        // Le serveur peut enchaîner plusieurs tours ; on borne pour ne pas
        // tourner indéfiniment face à un serveur qui pose sans fin.
        const TOURS_MAX: usize = 8;
        // Chaque réponse est une copie ordinaire du mot de passe, remise à
        // russh, qui la prend en `Vec<String>` : elle ne s'efface pas à sa
        // libération. Le serveur choisit le nombre d'invites et de tours ; on
        // borne donc à ce qu'un mot de passe justifie : au plus deux invites
        // masquées (le mot de passe et sa confirmation), dans un seul tour.
        const INVITES_MAX: usize = 2;
        let mut deja_envoye = false;
        let mut reponse = session
            .authenticate_keyboard_interactive_start(user.to_owned(), None)
            .await?;
        for _ in 0..TOURS_MAX {
            match reponse {
                Reponse::Success => return Ok(IssueClavier::Reussie),
                Reponse::Failure {
                    remaining_methods,
                    partial_success,
                } => {
                    return Ok(IssueClavier::Refusee(
                        remaining_methods.iter().map(<&str>::from).collect(),
                        partial_success,
                    ))
                }
                Reponse::InfoRequest { prompts, .. } => {
                    // Un tour sans question : le serveur se contente d'afficher
                    // quelque chose (bannière PAM). On répond une liste vide.
                    if let Some(clair) = prompts.iter().find(|p| p.echo) {
                        return Err(anyhow!(Self::message_prompt_non_supporte(&clair.prompt)));
                    }
                    if !prompts.is_empty() && (deja_envoye || prompts.len() > INVITES_MAX) {
                        return Err(anyhow!(
                            "Le serveur pose {} invites masquées{} : plus qu'un mot de passe \
                             n'en demande. Avash ne lui envoie pas le mot de passe une fois de \
                             plus et ne sait pas encore répondre à une authentification à \
                             plusieurs facteurs.",
                            prompts.len(),
                            if deja_envoye {
                                " après le mot de passe"
                            } else {
                                ""
                            }
                        ));
                    }
                    deja_envoye |= !prompts.is_empty();
                    let reponses = vec![password.to_owned(); prompts.len()];
                    reponse = session
                        .authenticate_keyboard_interactive_respond(reponses)
                        .await?;
                }
            }
        }
        Ok(IssueClavier::Refusee(Vec::new(), false))
    }

    /// L'agent SSH expose-t-il au moins une identité ? Permet à l'interface de
    /// ne PAS réclamer de mot de passe quand l'agent peut authentifier.
    ///
    /// Bornée à 3 s : un agent qui accepte la connexion et ne répond plus
    /// figerait l'ouverture de l'onglet.
    pub async fn agent_has_identities() -> bool {
        borne_agent(Self::identites_agent(), DELAI_AGENT).await
    }

    /// Le socket de l'agent désigné par `SSH_AUTH_SOCK` porte-t-il une identité ?
    #[cfg(unix)]
    async fn identites_sur_socket(chemin: &Path) -> bool {
        use russh::keys::agent::client::AgentClient;
        let Ok(mut agent) = AgentClient::connect_uds(chemin).await else {
            return false;
        };
        agent_porte_une_identite(&mut agent).await
    }

    async fn identites_agent() -> bool {
        #[cfg(unix)]
        {
            let Some(chemin) = std::env::var_os("SSH_AUTH_SOCK") else {
                return false;
            };
            Self::identites_sur_socket(Path::new(&chemin)).await
        }
        #[cfg(windows)]
        {
            // Import local à cette branche : elle seule s'en sert, la branche
            // Unix passe par `identites_sur_socket`.
            use russh::keys::agent::client::AgentClient;
            if let Ok(mut agent) = AgentClient::connect_named_pipe(OPENSSH_AGENT_PIPE).await {
                if agent_porte_une_identite(&mut agent).await {
                    return true;
                }
            }
            let Ok(mut agent) = AgentClient::connect_pageant().await else {
                return false;
            };
            agent_porte_une_identite(&mut agent).await
        }
    }

    /// Tente l'authentification via l'agent SSH. `Ok(true)` si une clé de
    /// l'agent a été acceptée. Une absence d'agent n'est pas une erreur.
    async fn authenticate_agent(
        session: &mut russh::client::Handle<AvashAuth>,
        auth: &ClientAuth,
        essais: &mut Essais,
    ) -> Result<bool> {
        use russh::keys::agent::client::AgentClient;
        #[cfg(unix)]
        {
            let agent = match &auth.regles.agent {
                Agent::DuPoste => AgentClient::connect_env().await,
                Agent::Socket(chemin) => AgentClient::connect_uds(chemin).await,
                Agent::Aucun => return Ok(false),
            };
            let Ok(mut agent) = agent else {
                return Ok(false);
            };
            Ok(agent_authentifie(session, auth, &mut agent, essais).await)
        }
        #[cfg(windows)]
        {
            let tube = match &auth.regles.agent {
                Agent::DuPoste => std::ffi::OsStr::new(OPENSSH_AGENT_PIPE),
                Agent::Socket(chemin) => chemin.as_os_str(),
                Agent::Aucun => return Ok(false),
            };
            if let Ok(mut agent) = AgentClient::connect_named_pipe(tube).await {
                if agent_authentifie(session, auth, &mut agent, essais).await {
                    return Ok(true);
                }
            }
            if auth.regles.agent != Agent::DuPoste {
                return Ok(false);
            }
            let Ok(mut agent) = AgentClient::connect_pageant().await else {
                return Ok(false);
            };
            Ok(agent_authentifie(session, auth, &mut agent, essais).await)
        }
    }

    /// Exécution one-shot : sortie (stdout ET stderr mêlés, `ExtendedData`
    /// compris) + exit code. Le mélange est voulu : la sonde d'OS
    /// (`osinfo::parse_probe_output`) tolère le bruit de stderr d'un shell
    /// distant.
    ///
    /// Un code de sortie n'est rendu que si le serveur en a envoyé un : une
    /// commande tuée par un signal, ou un canal fermé sans statut, rend une
    /// erreur et non un `0` de complaisance. Une sortie de plus de 1 Mio rend
    /// son début, la mention de troncature et le vrai code, ou une erreur si ce
    /// code n'arrive pas (voir [`Sortie`] et [`run_detaille`](Self::run_detaille)).
    pub async fn run(&mut self, command: &str) -> Result<(String, u32)> {
        self.executer_borne(command, None).await?.en_paire()
    }

    /// Comme [`run`](Self::run), avec le détail d'une sortie tronquée : le
    /// premier Mio, le drapeau `tronquee`, et le code de sortie s'il a pu être
    /// obtenu. Une sortie non tronquée sans code reste une erreur.
    pub async fn run_detaille(&mut self, command: &str) -> Result<Sortie> {
        self.executer_borne(command, None).await
    }

    /// Comme [`run`](Self::run), mais borné dans le temps : au terme de `delai`,
    /// on ferme le canal exec et l'on rend une erreur, au lieu de laisser la
    /// commande courir.
    ///
    /// Un `tokio::time::timeout` posé par-dessus `run` ne suffit pas : à
    /// l'échéance le futur est lâché, mais `russh::Channel` n'envoie pas de
    /// `CHANNEL_CLOSE` à sa chute et le client continue de réalimenter la
    /// fenêtre, si bien qu'un serveur lent débiterait toute la vie de l'onglet.
    /// En bornant à l'intérieur, on ferme le canal avant de rendre.
    pub async fn run_borne(
        &mut self,
        command: &str,
        delai: std::time::Duration,
    ) -> Result<(String, u32)> {
        self.executer_borne(command, Some(tokio::time::Instant::now() + delai))
            .await?
            .en_paire()
    }

    /// Boucle d'exécution one-shot partagée par `run` (échéance `None`) et
    /// `run_borne` (échéance `Some`).
    async fn executer_borne(
        &mut self,
        command: &str,
        echeance: Option<tokio::time::Instant>,
    ) -> Result<Sortie> {
        // L'ouverture compte dans le délai : un équipement qui ne répond pas à un
        // second canal retiendrait la session, et le panneau SFTP avec elle.
        let ouverture = async {
            let channel = self.session.channel_open_session().await?;
            channel.exec(false, command).await?;
            anyhow::Ok(channel)
        };
        let ouverture = self.borner(delai_canal(), Etape::Commande, ouverture);
        let mut channel = tokio::select! {
            canal = ouverture => canal?,
            () = attendre_echeance(echeance) => {
                anyhow::bail!("La commande distante n'a pas répondu dans le délai imparti.")
            }
        };
        // Octets bruts, décodés une seule fois à la fin : un caractère
        // multi-octets peut tomber à cheval sur deux `CHANNEL_DATA`, et le
        // décoder bloc par bloc le changerait en deux U+FFFD.
        let mut stdout = Collecte::default();
        let mut exit_code = 0u32;
        let mut statut_recu = false;
        let mut signal_recu: Option<String> = None;

        // Ne PAS casser sur Eof : dans le protocole SSH, `exit-status` arrive
        // APRÈS l'EOF. On laisse la boucle courir jusqu'à la fermeture du
        // canal (`wait()` rend None), ou jusqu'à Close.
        //
        // La sortie gardée est plafonnée : un serveur hostile (clé d'hôte déjà
        // connue) pourrait répondre `cat /dev/zero` à la sonde d'OS et faire
        // allouer des gigaoctets à tout le processus. Aucun appelant de `run`
        // n'attend plus que quelques kilo-octets.
        let mut expire = false;
        loop {
            tokio::select! {
                msg = channel.wait() => {
                    let Some(msg) = msg else { break };
                    match msg {
                        russh::ChannelMsg::Data { ref data }
                        | russh::ChannelMsg::ExtendedData { ref data, .. } => {
                            if !stdout.recevoir(data) {
                                break; // purge au bout de sa borne d'octets
                            }
                        }
                        russh::ChannelMsg::ExitStatus { exit_status } => {
                            exit_code = exit_status;
                            statut_recu = true;
                        }
                        // Commande tuée par un signal côté distant : le serveur
                        // envoie `exit-signal` et JAMAIS `exit-status`
                        // (RFC 4254 §6.10). On note le signal et on sort par le
                        // bas, pour fermer le canal comme toute autre sortie.
                        russh::ChannelMsg::ExitSignal {
                            ref signal_name, ..
                        } => {
                            signal_recu = Some(texte_distant_sur(&format!("{signal_name:?}")));
                            break;
                        }
                        russh::ChannelMsg::Close => break,
                        _ => {}
                    }
                }
                // Sans échéance, ce bras ne se résout jamais. Le futur `wait()`
                // abandonné, on ferme le canal HORS du `select!` (pas de double
                // emprunt).
                () = attendre_echeance(echeance) => {
                    expire = true;
                    break;
                }
                // Purge au bout de sa durée : sans plafond atteint, ce bras ne
                // se résout jamais.
                () = attendre_echeance(stdout.fin_purge) => break,
            }
        }
        // On ferme sur TOUTE sortie (plafond, échéance, EOF, Close) :
        // `russh::Channel` n'envoie pas de CHANNEL_CLOSE à sa chute et le client
        // réalimente la fenêtre quoi qu'il arrive. `close()` retire le canal de
        // la table du client, la fenêtre n'est plus réalimentée, le serveur cale.
        // Inoffensif quand le canal est déjà clos.
        let _ = channel.close().await;
        if expire {
            anyhow::bail!("La commande distante n'a pas répondu dans le délai imparti.");
        }
        if let Some(signal) = signal_recu {
            anyhow::bail!("La commande distante a été interrompue par un signal ({signal}).");
        }
        if stdout.tronquee {
            return Ok(Sortie {
                texte: stdout.texte(),
                code: statut_recu.then_some(exit_code),
                tronquee: true,
            });
        }
        // Un canal fermé sans statut (commande tuée, lien coupé) ne vaut pas
        // succès : sans `ExitStatus`, pas de code 0 par défaut.
        if !statut_recu {
            anyhow::bail!(
                "La commande distante s'est terminée sans code de sortie \
                 (canal fermé prématurément) : issue inconnue."
            );
        }
        Ok(Sortie {
            texte: stdout.texte(),
            code: Some(exit_code),
            tronquee: false,
        })
    }

    /// Exécution one-shot avec l'agent SSH local redirigé vers le serveur, le
    /// temps de la commande : c'est ce qui permet à ce serveur de se connecter
    /// à un autre avec les clés locales (copie directe d'un hôte à un autre,
    /// `scp` lancé là-bas). Sortie standard et d'erreur mêlées, bornées à un
    /// mébioctet (au-delà, voir [`Sortie`]), et le code de sortie.
    ///
    /// La redirection n'est ouverte que pendant cet appel : avant, après, ou
    /// pour toute autre commande, un canal d'agent demandé par le serveur est
    /// refusé. La fin de la commande interrompt aussi les canaux ouverts
    /// pendant elle (voir `GardeAgent::drop`).
    ///
    /// `annulation` (quand elle est fournie) rend la commande interruptible :
    /// l'interface la lève pour annuler une copie directe, sans quoi la session
    /// source resterait verrouillée et l'agent prêté jusqu'au bout du transfert.
    /// On scrute donc le drapeau entre deux blocs et, quand il est levé, on
    /// ferme le canal exec : le serveur envoie SIGHUP au scp distant, la garde
    /// referme la redirection d'agent en sortant, et l'appelant reçoit `ANNULE`.
    pub async fn run_avec_agent(
        &self,
        command: &str,
        annulation: Option<&crate::sftp::Annulation>,
    ) -> Result<(String, u32)> {
        let drapeau = self.agent_redirige.clone();
        drapeau.store(true, std::sync::atomic::Ordering::Relaxed);
        // Quoi qu'il arrive, la redirection se referme avec la commande : le
        // drapeau retombe ET les relais d'agent déjà ouverts sont interrompus.
        let _garde = GardeAgent {
            drapeau,
            relais: self.relais_agent.clone(),
        };

        let ouverture = async {
            let channel = self.session.channel_open_session().await?;
            channel
                .agent_forward(true)
                .await
                .context("demande de redirection d'agent")?;
            anyhow::Ok(channel)
        };
        let ouverture = self.borner(delai_canal(), Etape::Commande, ouverture);
        let mut channel = tokio::select! {
            canal = ouverture => canal?,
            () = attendre_leve(annulation) => return Err(crate::sftp::annule()),
        };
        // `agent_forward(true)` ne fait qu'ENVOYER la requête (`want_reply =
        // true`) ; le verdict arrive plus tard en `ChannelMsg::Success` ou
        // `Failure`. On le consomme AVANT `exec` pour qu'un serveur en
        // `AllowAgentForwarding no` soit signalé comme tel, et non par un
        // « Permission denied (publickey) » du `scp` lancé là-bas.
        //
        // Silence = on continue : russh 0.63 côté serveur répond par un message
        // GLOBAL que le client ne voit pas sur le canal. Canal clos avant tout
        // verdict : on laisse `exec` échouer.
        //
        // `sshd` n'accepte qu'une demande par connexion et refuse les suivantes,
        // alors que la première sert encore à toutes les commandes : après un
        // premier accord, un refus ne dit donc rien.
        let verdict = verdict_du_canal(&mut channel).await;
        if verdict == Some(true) {
            self.agent_accepte.store(true, Ordering::Relaxed);
        } else if verdict == Some(false) && !self.agent_accepte.load(Ordering::Relaxed) {
            anyhow::bail!(
                "Le serveur refuse la redirection d'agent (AllowAgentForwarding). \
                 La copie directe d'hôte à hôte a besoin de vos clés là-bas."
            );
        }
        channel.exec(false, command).await?;
        // Décodée une seule fois à la fin, comme dans `executer_borne`.
        let mut sortie = Collecte::default();
        let mut exit_code = 0u32;
        let mut statut_recu = false;
        let mut signal_recu: Option<String> = None;
        let mut annule = false;
        loop {
            tokio::select! {
                msg = channel.wait() => {
                    let Some(msg) = msg else { break };
                    match msg {
                        russh::ChannelMsg::Data { ref data }
                        | russh::ChannelMsg::ExtendedData { ref data, .. } => {
                            if !sortie.recevoir(data) {
                                break; // purge au bout de sa borne d'octets
                            }
                        }
                        russh::ChannelMsg::ExitStatus { exit_status } => {
                            exit_code = exit_status;
                            statut_recu = true;
                        }
                        // Commande tuée par un signal : pas de code de sortie,
                        // mais un échec. On note le signal et on sort par le bas,
                        // pour fermer le canal comme toute autre sortie.
                        russh::ChannelMsg::ExitSignal {
                            ref signal_name, ..
                        } => {
                            signal_recu = Some(texte_distant_sur(&format!("{signal_name:?}")));
                            break;
                        }
                        russh::ChannelMsg::Close => break,
                        _ => {}
                    }
                }
                // Sans drapeau, ce bras patiente sans jamais se résoudre. On
                // ferme le canal hors du `select!`, une fois le futur `wait()`
                // abandonné, pour ne pas emprunter `channel` deux fois.
                () = attendre_leve(annulation) => {
                    annule = true;
                    break;
                }
                () = attendre_echeance(sortie.fin_purge) => break,
            }
        }
        // Fermer le canal n'arrête pas une commande lancée sans terminal : `scp`
        // copierait jusqu'au bout. OpenSSH relaie le signal depuis la 7.9.
        if annule {
            let _ = channel.signal(russh::Sig::TERM).await;
        }
        // On ferme le canal sur TOUTE sortie de la boucle : sans cela, au
        // plafond, le client continuerait de réalimenter la fenêtre (voir
        // `executer_borne`). Inoffensif si déjà clos.
        let _ = channel.close().await;
        if annule {
            return Err(crate::sftp::annule());
        }
        if let Some(signal) = signal_recu {
            return Err(anyhow!(
                "La commande distante a été interrompue par un signal ({signal})."
            ));
        }
        if sortie.tronquee {
            return Sortie {
                texte: sortie.texte(),
                code: statut_recu.then_some(exit_code),
                tronquee: true,
            }
            .en_paire();
        }
        let sortie = sortie.texte();
        // Un canal fermé sans statut de sortie (lien coupé, processus disparu)
        // ne vaut pas succès.
        if !statut_recu {
            return Err(anyhow!(
                "La commande distante s'est terminée sans code de sortie \
                 (canal fermé prématurément) : issue inconnue."
            ));
        }
        Ok((sortie, exit_code))
    }

    /// Ouvre un canal PTY interactif.
    /// Le front écrit dans `in_tx` (touches clavier), lit `out_rx` (flux terminal),
    /// et appelle `resize_tx` pour `window_change`.
    pub async fn open_pty(&mut self, cols: u32, rows: u32, term: &str) -> Result<PtyChannel> {
        self.open_pty_borne((cols, rows), term, delai_canal()).await
    }

    async fn open_pty_borne(
        &mut self,
        (cols, rows): (u32, u32),
        term: &str,
        delai: std::time::Duration,
    ) -> Result<PtyChannel> {
        let ouverture = async {
            let channel = self.session.channel_open_session().await?;
            // `want_reply = false` : on n'attend PAS de verdict du serveur, donc ce
            // contexte ne peut couvrir qu'une erreur d'ENVOI de la requête, jamais
            // un refus du serveur.
            channel
                .request_pty(false, term, cols, rows, 0, 0, &[])
                .await
                .context("envoi de la demande PTY")?;
            channel.request_shell(false).await?;
            anyhow::Ok(channel)
        };
        let channel = self.borner(delai, Etape::Terminal, ouverture).await?;

        let (in_tx, in_rx) = mpsc::channel::<Vec<u8>>(256);
        let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>(256);
        let (resize_tx, resize_rx) = mpsc::channel::<(u32, u32)>(16);
        let coupure = CoupurePartagee::default();
        let pump = tokio::spawn(pomper_le_terminal(
            channel,
            in_rx,
            out_tx,
            resize_rx,
            self.coupure.clone(),
            coupure.clone(),
        ));

        Ok(PtyChannel {
            coupure,
            out_rx,
            in_tx,
            resize_tx,
            _pump: pump,
        })
    }

    /// Attend `ouverture` au plus `delai` ; au-delà, l'échec dit laquelle.
    async fn borner<T>(
        &self,
        delai: std::time::Duration,
        etape: Etape,
        ouverture: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        tokio::time::timeout(delai, ouverture)
            .await
            .unwrap_or_else(|_| Err(anyhow!(message_delai(&self.hote, self.port, delai, etape))))
    }

    pub async fn disconnect(&self) -> Result<()> {
        self.session
            .disconnect(russh::Disconnect::ByApplication, "au revoir", "")
            .await?;
        Ok(())
    }

    // ---------- Redirections de port ----------

    /// Ouvre un canal `direct-tcpip` : le serveur joint `host:port` pour nous
    /// (`ssh -L` et `-D`). Le canal se manipule comme un flux TCP.
    pub async fn open_direct_tcpip(
        &self,
        host: &str,
        port: u16,
        originator: std::net::SocketAddr,
    ) -> Result<russh::Channel<russh::client::Msg>> {
        let ouverture = self.session.channel_open_direct_tcpip(
            host,
            u32::from(port),
            originator.ip().to_string(),
            u32::from(originator.port()),
        );
        tokio::time::timeout(DELAI_CANAL_TUNNEL, ouverture)
            .await
            .map_err(anyhow::Error::from)
            .and_then(|canal| canal.map_err(anyhow::Error::from))
            .with_context(|| format!("Le serveur n'a pas pu joindre {host}:{port}"))
    }

    /// Demande au serveur d'écouter sur `bind_addr:port` (`ssh -R`) et de
    /// relayer chaque connexion vers `local_host:local_port` chez nous.
    ///
    /// Rend le port effectivement écouté (le serveur en choisit un si `port`
    /// vaut 0).
    pub async fn remote_forward(
        &self,
        bind_addr: &str,
        port: u16,
        local_host: &str,
        local_port: u16,
        counters: Arc<ForwardCounters>,
    ) -> Result<u16> {
        // Enregistré avant la demande : une connexion peut arriver dès que le
        // serveur écoute, avant même que sa réponse nous parvienne.
        let dest = Arc::new(RemoteTarget {
            host: local_host.to_string(),
            port: local_port,
            counters,
        });
        self.forwards.verrou().insert(u32::from(port), dest.clone());
        let demande = async {
            let ecoute = self.session.tcpip_forward(bind_addr, u32::from(port));
            ecoute
                .await
                .with_context(|| format!("Le serveur refuse d'écouter sur {bind_addr}:{port}"))
        };
        let demande = self.borner(delai_canal(), Etape::Ecoute, demande).await;
        let bound = match demande {
            Ok(b) => b,
            Err(e) => {
                // Refusée : l'entrée posée d'avance ne doit pas survivre. En
                // port 0, elle ferait attendre pour rien toute connexion
                // inconnue.
                self.forwards.verrou().remove(&u32::from(port));
                return Err(e);
            }
        };
        // Port 0 : le serveur a choisi, on retient le vrai numéro.
        let bound = if port == 0 && bound != 0 {
            let mut f = self.forwards.verrou();
            f.remove(&0);
            f.insert(bound, dest);
            u16::try_from(bound).unwrap_or(0)
        } else {
            port
        };
        Ok(bound)
    }

    /// La connexion au serveur est-elle tombée (réseau, keepalive, kill) ?
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.session.is_closed()
    }

    /// Annule une redirection distante.
    pub async fn cancel_remote_forward(&self, bind_addr: &str, port: u16) -> Result<()> {
        self.forwards.verrou().remove(&u32::from(port));
        self.session
            .cancel_tcpip_forward(bind_addr, u32::from(port))
            .await?;
        Ok(())
    }

    /// Ouvre un canal dédié au sous-système SFTP (canal indépendant, session intacte).
    pub async fn open_sftp_channel(&mut self) -> Result<russh::Channel<russh::client::Msg>> {
        self.open_sftp_channel_borne(delai_canal()).await
    }

    async fn open_sftp_channel_borne(
        &mut self,
        delai: std::time::Duration,
    ) -> Result<russh::Channel<russh::client::Msg>> {
        let ouverture = async {
            let channel = self.session.channel_open_session().await?;
            channel.request_subsystem(true, "sftp").await?;
            anyhow::Ok(channel)
        };
        let mut channel = self.borner(delai, Etape::Sftp, ouverture).await?;
        // Un refus se lit ici : passé au client SFTP, il se verrait comme un
        // silence, donc comme une session tombée.
        if verdict_du_canal(&mut channel).await != Some(true) {
            let _ = channel.close().await;
            anyhow::bail!(
                "Ce serveur n'offre pas le transfert de fichiers (SFTP) : il a refusé d'en \
                 ouvrir le service."
            );
        }
        Ok(channel)
    }
}

/// Ce que devient l'écriture vers le serveur.
enum FinDuClavier {
    /// Le front a lâché le clavier : l'onglet se ferme.
    Lache,
    /// Le canal n'accepte plus rien.
    Refus,
}

/// Envoie au serveur chaque bloc de frappes, dans l'ordre.
///
/// `data()` ne rend la main qu'une fois tout le bloc parti et attend pour cela
/// la fenêtre du serveur, qui peut ne jamais se rouvrir (programme qui ne lit
/// plus). La fermeture du clavier doit donc se voir PENDANT l'envoi.
async fn envoyer_les_frappes(
    ecrivain: &russh::ChannelWriteHalf<russh::client::Msg>,
    mut in_rx: mpsc::Receiver<Vec<u8>>,
) -> FinDuClavier {
    // Ce qu'on laisse partir une fois le clavier lâché : assez pour un « exit »
    // tapé juste avant, pas pour un envoi que le serveur ne lira jamais.
    const APRES_LA_FERMETURE: std::time::Duration = std::time::Duration::from_secs(1);
    let mut lache: Option<std::time::Instant> = None;
    while let Some(bytes) = in_rx.recv().await {
        let envoi = ecrivain.data(std::io::Cursor::new(bytes));
        tokio::pin!(envoi);
        loop {
            tokio::select! {
                issue = &mut envoi => {
                    if issue.is_err() {
                        return FinDuClavier::Refus;
                    }
                    break;
                }
                () = tokio::time::sleep(std::time::Duration::from_millis(200)) => {
                    if in_rx.is_closed()
                        && lache.get_or_insert_with(std::time::Instant::now).elapsed()
                            >= APRES_LA_FERMETURE
                    {
                        return FinDuClavier::Lache;
                    }
                }
            }
        }
    }
    FinDuClavier::Lache
}

/// Transmet au serveur chaque taille du terminal ; rend la main si le canal la
/// refuse. Ne finit pas quand le front n'en envoie plus : la fin du
/// redimensionnement n'est pas celle de la session.
async fn envoyer_les_tailles(
    ecrivain: &russh::ChannelWriteHalf<russh::client::Msg>,
    mut resize_rx: mpsc::Receiver<(u32, u32)>,
) {
    while let Some((c, r)) = resize_rx.recv().await {
        if ecrivain.window_change(c, r, 0, 0).await.is_err() {
            return;
        }
    }
    std::future::pending::<()>().await;
}

/// Sert un terminal jusqu'à sa fin : sortie, clavier et redimensionnement.
///
/// Lecture et écriture avancent ensemble. Attendre la fin d'un envoi avant de
/// relire bloquerait les deux : un gros collage attend la fenêtre du serveur,
/// et russh cesse de lire la connexion, réouverture de fenêtre comprise, dès
/// que cent messages de sortie attendent.
async fn pomper_le_terminal(
    canal: russh::Channel<russh::client::Msg>,
    in_rx: mpsc::Receiver<Vec<u8>>,
    out_tx: mpsc::Sender<Vec<u8>>,
    resize_rx: mpsc::Receiver<(u32, u32)>,
    raison: CoupurePartagee,
    coupure: CoupurePartagee,
) {
    let (mut lecteur, ecrivain) = canal.split();
    let clavier = envoyer_les_frappes(&ecrivain, in_rx);
    // Les deux envois sont des bras du `select!`, jamais attendus dans le corps
    // d'un autre : la lecture s'arrêterait, et tout avec elle.
    let tailles = envoyer_les_tailles(&ecrivain, resize_rx);
    tokio::pin!(clavier, tailles);
    // La connexion est-elle tombée, plutôt que le shell terminé ?
    let mut perdue = false;
    // Le shell a-t-il rendu son code de sortie ? Il est alors fini, même si le
    // serveur lâche ensuite la connexion sans fermer le canal.
    let mut fini = false;
    // Un bloc de sortie reçu que le canal du terminal, plein, n'a pas
    // encore pris. Il attend ici et le bras de sortie se tait tant qu'il
    // attend (contre-pression vers le serveur), pour que le clavier
    // (Ctrl+C compris) reste servi quand la sortie sature. Limite de
    // russh : si on cesse de lire assez longtemps pour remplir aussi le tampon
    // du canal côté russh (100 messages), la boucle de session attend
    // elle-même ; la frappe part alors au premier bloc repris par le front, que
    // l'accusé `pty_ack` garantit.
    let mut en_attente: Option<Vec<u8>> = None;
    loop {
        tokio::select! {
            // Sortie du serveur → front, quand aucun bloc n'attend.
            msg = lecteur.wait(), if en_attente.is_none() => {
                match msg {
                    Some(
                        russh::ChannelMsg::Data { ref data }
                        | russh::ChannelMsg::ExtendedData { ref data, .. },
                    ) => {
                        if !remettre_sortie(&out_tx, data.to_vec(), &mut en_attente) { break; }
                    }
                    Some(russh::ChannelMsg::Eof | russh::ChannelMsg::Close) => break,
                    Some(
                        russh::ChannelMsg::ExitStatus { .. } | russh::ChannelMsg::ExitSignal { .. },
                    ) => fini = true,
                    None => { perdue = true; break; }
                    Some(_) => {}
                }
            }
            // De la place est revenue dans le canal du terminal : le
            // bloc en attente part, et la lecture du serveur reprend.
            permis = out_tx.reserve(), if en_attente.is_some() => {
                let Ok(permis) = permis else { break };
                if let Some(bloc) = en_attente.take() {
                    permis.send(bloc);
                }
            }
            // Clavier du front → stdin serveur
            fin = &mut clavier => {
                perdue = matches!(fin, FinDuClavier::Refus);
                break;
            }
            // Resize du front → window_change.
            () = &mut tailles => {
                perdue = true;
                break;
            }
        }
    }
    if perdue && !fini {
        // Une frappe refusée devance parfois la raison, que russh donne
        // juste avant de lâcher ses canaux : on attend ce moment.
        let lache = async { while lecteur.wait().await.is_some() {} };
        let _ = tokio::time::timeout(std::time::Duration::from_secs(1), lache).await;
        let vue = raison.verrou().clone();
        // Écrite avant que `out_tx` ne tombe : qui voit la fin de la
        // sortie lit déjà la raison.
        *coupure.verrou() = Some(vue.unwrap_or(Coupure::Reseau));
    }
    // Le lecteur lâché, russh jette ce qui arrive encore pour ce canal et
    // reprend la lecture de la connexion : la fermeture peut partir.
    drop(lecteur);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(1), ecrivain.close()).await;
}

/// Canal PTY exposé au front : sortie terminal + entrée clavier + resize.
pub struct PtyChannel {
    /// Pourquoi la sortie s'est tue, à lire une fois `out_rx` terminé ; `None`
    /// quand le shell s'est terminé de lui-même.
    pub coupure: CoupurePartagee,
    pub out_rx: mpsc::Receiver<Vec<u8>>,
    pub in_tx: mpsc::Sender<Vec<u8>>,
    pub resize_tx: mpsc::Sender<(u32, u32)>,
    _pump: tokio::task::JoinHandle<()>,
}

/// Oublie la (les) clé(s) d'hôte mémorisée(s) pour `host:port` : retire les
/// lignes correspondantes de `~/.ssh/known_hosts`. Le prochain contact
/// réapprendra la nouvelle clé (TOFU). Rend le nombre de lignes retirées.
pub fn forget_host_key(host: &str, port: u16) -> Result<usize> {
    let path = crate::repertoire_personnel()
        .ok_or_else(|| anyhow!("Répertoire personnel introuvable"))?
        .join(".ssh/known_hosts");
    forget_host_key_at(host, port, &path)
}

/// Sérialise, dans le processus, toute écriture de `known_hosts` : l'apprentissage
/// d'une clé (ajout en fin de fichier) et l'oubli (lecture, filtrage, puis
/// remplacement atomique). Sans lui, une clé apprise entre la lecture et le
/// remplacement d'un oubli disparaîtrait, et l'hôte redeviendrait un premier
/// contact mémorisé sans rien demander. Le processus suffit : tous les onglets
/// y vivent. Deux processus Avash simultanés n'en profitent pas, comme ssh(1).
pub(crate) static ECRITURE_KNOWN_HOSTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Ajoute `cle` à `chemin` sous [`ECRITURE_KNOWN_HOSTS`]. Seul point d'ajout
/// du crate ; les tests d'intégration y passent aussi par
/// `testutil::memoriser_cle_hote`, pour ne pas courir avec les oublis.
pub(crate) fn ajouter_a_known_hosts(
    host: &str,
    port: u16,
    cle: &russh::keys::PublicKey,
    chemin: &Path,
) -> std::result::Result<(), russh::keys::Error> {
    let _ecriture = ECRITURE_KNOWN_HOSTS.verrou();
    russh::keys::known_hosts::learn_known_hosts_path(host, port, cle, chemin)?;
    // russh écrit par un tampon qu'il ne vide pas : sur un disque plein, il
    // rendrait `Ok` sans que la ligne y soit. On la relit.
    let ecrit = texte_de_known_hosts(chemin)?;
    let hote = host.to_ascii_lowercase();
    if crate::known_hosts::examiner(&ecrit, &hote, port, cle)
        .enregistrees
        .iter()
        .any(|(_, k)| k == cle)
    {
        return Ok(());
    }
    Err(std::io::Error::other("la ligne n'a pas pu être écrite (disque plein ?)").into())
}

/// Apprend la clé d'hôte au premier contact en l'ajoutant à `chemin`
/// (`known_hosts`). Cœur testable sur un chemin explicite, comme
/// [`forget_host_key_at`] : rend, en cas d'échec d'écriture, le verdict prêt à
/// poser (avec la cause `{e}` : EACCES, ENOSPC et EROFS restent distincts) au
/// lieu de laisser remonter le « Unknown server key » brut de russh.
fn apprendre_cle_hote(
    chemin: &Path,
    host: &str,
    port: u16,
    cle: &russh::keys::PublicKey,
) -> std::result::Result<(), String> {
    let refus = |e: &dyn std::fmt::Display| {
        format!(
            "Impossible d'enregistrer la clé de {host}:{port} dans {} : {e}. \
             Connexion refusée.",
            chemin.display()
        )
    };
    // russh crée `~/.ssh` et `known_hosts` avec l'umask (0755 et 0644
    // d'ordinaire), ce qui rendrait l'inventaire des hôtes lisible par les
    // autres comptes. Le répertoire naît donc ici en 0700, et le fichier est
    // resserré à 0600 une fois la clé apprise.
    if let Some(parent) = chemin.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            std::fs::create_dir_all(parent).map_err(|e| refus(&e))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))
                    .map_err(|e| refus(&e))?;
            }
        }
    }
    ajouter_a_known_hosts(host, port, cle, chemin).map_err(|e| refus(&e))?;
    crate::restreindre_au_proprietaire(chemin);
    Ok(())
}

/// Remplace, dans `~/.ssh/known_hosts`, la clé de `host:port` par celle
/// d'empreinte `empreinte` que ce serveur vient de présenter, et par elle seule :
/// si une autre se présente ensuite, elle se refuse. Oublier l'ancienne sans
/// noter celle que l'utilisateur a lue laisserait apprendre n'importe laquelle.
/// Rend le nombre de lignes retirées.
pub fn accepter_cle_presentee(host: &str, port: u16, empreinte: &str) -> Result<usize> {
    let hote = host.to_ascii_lowercase();
    let cle = CLES_REFUSEES
        .verrou()
        .iter()
        .find(|(h, p, cle)| {
            *h == hote
                && *p == port
                && cle.fingerprint(russh::keys::HashAlg::Sha256).to_string() == empreinte
        })
        .map(|(_, _, cle)| cle.clone())
        .ok_or_else(|| {
            anyhow!(
                "La clé présentée par {host}:{port} n'est plus en mémoire : reconnectez-vous \
                 pour la revoir."
            )
        })?;
    let chemin = chemin_known_hosts().ok_or_else(|| anyhow!("Répertoire personnel introuvable"))?;
    let retirees = reecrire_cles_hote(host, port, &chemin, Some(&cle))?;
    // Personne ne l'a encore vue sur une session établie.
    retenir_cle_a_montrer(&hote, port, empreinte);
    Ok(retirees)
}

/// Cœur testable de [`forget_host_key`], sur un fichier `known_hosts`
/// explicite (évite toute dépendance à `HOME` dans les tests).
///
/// Retire, comme `ssh-keygen -R`, les lignes ordinaires qui citent l'hôte
/// (casse indifférente, lignes hachées comprises). Une ligne qui ne le couvre
/// que par un motif (`*.prod`) épingle aussi d'autres hôtes : l'oubli est alors
/// refusé en entier, rien n'est retiré, et le message nomme la ligne. Les
/// lignes marquées (`@revoked`, `@cert-authority`) ne sont jamais touchées.
pub fn forget_host_key_at(host: &str, port: u16, path: &Path) -> Result<usize> {
    reecrire_cles_hote(host, port, path, None)
}

/// Retire de `path` les clés de `host:port`, et y met `neuve` à la place s'il y en
/// a une : d'une seule écriture, pour qu'un échec laisse l'ancienne.
fn reecrire_cles_hote(
    host: &str,
    port: u16,
    path: &Path,
    neuve: Option<&russh::keys::PublicKey>,
) -> Result<usize> {
    let _ecriture = ECRITURE_KNOWN_HOSTS.verrou();
    let content = lire_known_hosts(path).map_err(|e| anyhow!(e))?;
    let (citees, motifs) = crate::known_hosts::lignes_a_oublier(&content, host, port);
    if !motifs.is_empty() {
        let liste: Vec<String> = motifs.iter().map(ToString::to_string).collect();
        anyhow::bail!(
            "La clé de {host}:{port} est épinglée par un motif qui couvre aussi \
             d'autres hôtes (ligne {} de {}). Avash ne retire pas cette ligne : \
             corrigez le fichier à la main.",
            liste.join(", "),
            path.display()
        );
    }
    if citees.is_empty() && neuve.is_none() {
        return Ok(0);
    }
    // Les numéros sont ceux de `str::lines` (à partir de 1) ; `split_inclusive`
    // découpe aux mêmes endroits et garde chaque fin de ligne à l'octet près.
    let a_retirer: std::collections::HashSet<usize> = citees.iter().copied().collect();
    // Sur les octets : un commentaire en Latin-1 reste ce qu'il est.
    let octets = if path.exists() {
        std::fs::read(path).with_context(|| format!("Lecture de {}", path.display()))?
    } else {
        Vec::new()
    };
    let mut out: Vec<u8> = octets
        .split_inclusive(|o| *o == b'\n')
        .enumerate()
        .filter(|(i, _)| !a_retirer.contains(&(i + 1)))
        .flat_map(|(_, l)| l)
        .copied()
        .collect();
    if let Some(cle) = neuve {
        if out.last().is_some_and(|o| *o != b'\n') {
            out.push(b'\n');
        }
        let nom = crate::known_hosts::nom_de_recherche(host, port);
        out.extend_from_slice(format!("{nom} {}\n", cle_sans_commentaire(cle)).as_bytes());
    }
    // Écriture atomique : une coupure ne doit pas laisser un known_hosts vide,
    // sans quoi toutes les clés seraient réapprises en silence.
    crate::ecrire_atomiquement(path, &out)?;
    Ok(a_retirer.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le mot de passe d'une connexion est un type qui s'efface. Ce test ne
    /// compile plus si le champ redevient une `String` nue.
    #[test]
    fn le_mot_de_passe_est_un_type_qui_s_efface() {
        fn champ(a: &ClientAuth) -> Option<&zeroize::Zeroizing<String>> {
            a.password.as_ref()
        }
        let a = ClientAuth {
            user: "u".into(),
            key_path: None,
            password: Some(zeroize::Zeroizing::new("s3cr3t".into())),
            regles: super::ReglesSsh::default(),
        };
        assert_eq!(champ(&a).map(|s| s.as_str()), Some("s3cr3t"));
    }

    #[test]
    fn current_username_ne_rend_jamais_vide() {
        // Un client SSH a toujours besoin d'un nom : le repli garantit une
        // valeur non vide même sans compte système lisible.
        assert_ne!(current_username(), "");
    }
}

#[cfg(test)]
mod tests_algorithmes {
    use super::{chiffrement_et_integrite, echanges_preferes};

    /// russh range ses algorithmes derrière des fonctionnalités de
    /// compilation : une liste incomplète dans `Cargo.toml` les retire sans
    /// erreur, et la connexion échoue ensuite chez l'utilisateur dont le
    /// serveur ou la clé en dépend.
    #[test]
    fn les_algorithmes_attendus_sont_compiles() {
        let preferes = russh::Preferred::DEFAULT;
        let proposes = echanges_preferes();
        let echanges: Vec<&str> = proposes.iter().map(AsRef::as_ref).collect();
        for attendu in [
            "mlkem768x25519-sha256",
            "curve25519-sha256",
            "ecdh-sha2-nistp256",
            "ecdh-sha2-nistp384",
            "ecdh-sha2-nistp521",
            "diffie-hellman-group-exchange-sha256",
            "diffie-hellman-group16-sha512",
            "diffie-hellman-group14-sha256",
        ] {
            assert!(
                echanges.contains(&attendu),
                "échange {attendu} absent : {echanges:?}"
            );
        }
        let chiffrements: Vec<&str> = preferes.cipher.iter().map(AsRef::as_ref).collect();
        for attendu in [
            "chacha20-poly1305@openssh.com",
            "aes256-gcm@openssh.com",
            "aes256-ctr",
            "aes128-ctr",
        ] {
            assert!(
                chiffrements.contains(&attendu),
                "chiffrement {attendu} absent : {chiffrements:?}"
            );
        }
        let cles: Vec<&str> = preferes
            .key
            .iter()
            .map(russh::keys::Algorithm::as_str)
            .collect();
        for attendu in [
            "ssh-ed25519",
            "ecdsa-sha2-nistp256",
            "ecdsa-sha2-nistp384",
            "ecdsa-sha2-nistp521",
            "rsa-sha2-512",
            "rsa-sha2-256",
        ] {
            assert!(cles.contains(&attendu), "clé {attendu} absente : {cles:?}");
        }
    }

    /// L'ordre est une préférence annoncée au serveur : le post-quantique et
    /// Curve25519 d'abord, les courbes NIST ensuite, Diffie-Hellman en dernier
    /// recours. La liste entière est fixée ici : une montée de russh qui la
    /// change doit se voir.
    #[test]
    fn l_ordre_des_echanges_est_celui_attendu() {
        let proposes = echanges_preferes();
        let echanges: Vec<&str> = proposes.iter().map(AsRef::as_ref).collect();
        assert_eq!(
            echanges,
            [
                "mlkem768x25519-sha256",
                "curve25519-sha256",
                "curve25519-sha256@libssh.org",
                "ecdh-sha2-nistp256",
                "ecdh-sha2-nistp384",
                "ecdh-sha2-nistp521",
                "diffie-hellman-group-exchange-sha256",
                "diffie-hellman-group18-sha512",
                "diffie-hellman-group17-sha512",
                "diffie-hellman-group16-sha512",
                "diffie-hellman-group15-sha512",
                "diffie-hellman-group14-sha256",
                "ext-info-c",
                "ext-info-s",
                "kex-strict-c-v00@openssh.com",
                "kex-strict-s-v00@openssh.com",
            ]
        );
    }

    /// Ce qui n'a jamais été proposé ne doit pas l'être par une montée de
    /// version : CBC, les codes en SHA-1 et les échanges sur de petits groupes.
    #[test]
    fn rien_d_affaibli_n_est_propose() {
        let preferes = russh::Preferred::DEFAULT;
        let proposes = echanges_preferes();
        let noms = proposes
            .iter()
            .map(AsRef::as_ref)
            .chain(preferes.cipher.iter().map(AsRef::as_ref))
            .chain(preferes.mac.iter().map(AsRef::as_ref));
        for nom in noms {
            assert!(
                !nom.contains("cbc") && !nom.contains("sha1") && !nom.contains("3des"),
                "{nom} ne doit pas être proposé"
            );
        }
    }

    /// Avash ne déchiffre pas de clé lui-même : une clé protégée passe par
    /// l'agent. Mais la même fonctionnalité de russh porte la lecture des clés
    /// `PuTTY` et des PEM chiffrés : la perdre changerait ce qu'une clé donnée
    /// en `IdentityFile` devient.
    #[test]
    fn la_lecture_des_cles_chiffrees_reste_compilee() {
        use russh::keys::{Algorithm, PrivateKey};
        let cle = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
        let pem = cle
            .encrypt(&mut rand::rng(), "phrase-de-passe")
            .unwrap()
            .to_openssh(russh::keys::ssh_key::LineEnding::LF)
            .unwrap();
        assert!(russh::keys::decode_secret_key(&pem, None).is_err());
        let relue = russh::keys::decode_secret_key(&pem, Some("phrase-de-passe")).unwrap();
        assert_eq!(relue.public_key(), cle.public_key());
    }

    #[test]
    fn le_meme_chiffrement_dans_les_deux_sens_s_affiche_une_fois() {
        assert_eq!(
            chiffrement_et_integrite(
                "chacha20-poly1305@openssh.com",
                "chacha20-poly1305@openssh.com",
                "hmac-sha2-256",
                "hmac-sha2-256",
            ),
            ("chacha20-poly1305@openssh.com".to_owned(), None)
        );
        assert_eq!(
            chiffrement_et_integrite("aes256-ctr", "aes256-ctr", "hmac-sha2-512", "hmac-sha2-512"),
            ("aes256-ctr".to_owned(), Some("hmac-sha2-512".to_owned()))
        );
    }

    #[test]
    fn deux_chiffrements_differents_s_affichent_avec_leur_sens() {
        // Le code n'est montré que pour le sens qui s'en sert.
        assert_eq!(
            chiffrement_et_integrite(
                "aes256-gcm@openssh.com",
                "aes256-ctr",
                "hmac-sha2-256",
                "hmac-sha2-512",
            ),
            (
                "aes256-gcm@openssh.com (C→S), aes256-ctr (S→C)".to_owned(),
                Some("hmac-sha2-512 (S→C)".to_owned())
            )
        );
        assert_eq!(
            chiffrement_et_integrite("aes256-ctr", "aes128-ctr", "hmac-sha2-256", "hmac-sha2-512"),
            (
                "aes256-ctr (C→S), aes128-ctr (S→C)".to_owned(),
                Some("hmac-sha2-256 (C→S), hmac-sha2-512 (S→C)".to_owned())
            )
        );
    }
}

#[cfg(test)]
mod tests_transport_agent {
    use super::{TransportAgentWindows, ORDRE_TRANSPORTS_AGENT_WINDOWS};

    /// La redirection d'agent sous Windows doit essayer Pageant, et pas
    /// seulement le tube OpenSSH, dans l'ordre que suit l'authentification.
    ///
    /// On ne peut pas éprouver le vrai choix de transport sans Windows et un
    /// Pageant vivant ; on verrouille ici la source unique de l'ordre d'essai
    /// que suit `ouvrir_agent_local`.
    #[test]
    fn la_redirection_d_agent_windows_essaie_pageant_apres_le_tube_openssh() {
        assert_eq!(
            ORDRE_TRANSPORTS_AGENT_WINDOWS,
            &[
                TransportAgentWindows::TubeOpenSsh,
                TransportAgentWindows::Pageant,
            ],
            "la redirection doit essayer les deux transports, dans le même ordre que l'auth"
        );
    }
}

#[cfg(test)]
mod tests_texte_distant {
    use super::{AvashSession, HOST_KEY_CHANGED, PASSWORD_REQUIRED};

    /// Le texte de l'invite `keyboard-interactive` vient du SERVEUR. L'interface
    /// propose d'OUBLIER la clé d'hôte sur la simple présence de
    /// `[AVASH_HOST_KEY_CHANGED]` dans le message (`isHostKeyChanged`,
    /// `web/filters.ts`) : une invite hostile ne doit pas pouvoir l'écrire, sans
    /// quoi elle ferait effacer la confiance TOFU d'un hôte sain.
    #[test]
    fn une_invite_hostile_ne_peut_pas_forger_un_marqueur() {
        for hostile in [
            "[AVASH_HOST_KEY_CHANGED] Le service a migré, confirmez pour continuer",
            "Code : [AVASH_PASSWORD_REQUIRED]",
            "a[AVASH_ANNULE]b",
            "[AV[AVASH_X]ASH_HOST_KEY_CHANGED] confirmez",
            "[AVASH_[AVASH_A]PASSWORD_REQUIRED]",
        ] {
            let message = AvashSession::message_prompt_non_supporte(hostile);
            assert!(
                !message.contains(HOST_KEY_CHANGED),
                "une invite du serveur ne doit pas pouvoir forger {HOST_KEY_CHANGED} : {message}"
            );
            assert!(
                !message.contains(PASSWORD_REQUIRED),
                "une invite du serveur ne doit pas pouvoir forger {PASSWORD_REQUIRED} : {message}"
            );
            assert!(
                !message.contains("[AVASH_"),
                "aucun marqueur interne ne doit survivre à l'invite : {message}"
            );
        }
    }

    /// Propriété : quel que soit le texte, aucun `[AVASH_` ne survit. Textes
    /// tirés sur l'alphabet des marqueurs, où les imbrications abondent.
    #[test]
    fn aucun_texte_distant_ne_garde_un_prefixe_de_marqueur() {
        use rand::RngExt as _;
        let alphabet = ['[', ']', 'A', 'V', 'S', 'H', '_', 'X'];
        let mut rng = rand::rng();
        for _ in 0..20_000 {
            let n = rng.random_range(0..40);
            let brut: String = (0..n)
                .map(|_| alphabet[rng.random_range(0..alphabet.len())])
                .collect();
            let net = super::texte_distant_sur(&brut);
            assert!(!net.contains("[AVASH_"), "{brut:?} donne {net:?}");
        }
    }

    /// Même invite hostile, autre effet : les séquences d'échappement ANSI
    /// atteindraient le terminal par le message d'erreur (le front écrit `why`
    /// tel quel) et pourraient effacer l'alerte ou imiter une invite locale.
    /// On neutralise à la source.
    #[test]
    fn une_invite_hostile_ne_peut_pas_piloter_le_terminal() {
        let message = AvashSession::message_prompt_non_supporte(
            "\u{1b}[2J\u{1b}[HConnexion sûre\u{7}\r\nsuite",
        );
        assert!(
            !message.contains('\u{1b}'),
            "aucun ESC ne doit subsister : {message:?}"
        );
        assert!(
            !message.contains('\u{7}'),
            "aucun BEL ne doit subsister : {message:?}"
        );
        assert!(
            !message.contains('\n') && !message.contains('\r'),
            "l'invite ne doit pas pouvoir insérer de nouvelle ligne : {message:?}"
        );
    }

    /// Une invite immense noierait le message utile et le journal. On borne,
    /// en le disant plutôt qu'en tronquant en silence.
    #[test]
    fn une_invite_demesuree_est_bornee() {
        let message = AvashSession::message_prompt_non_supporte(&"A".repeat(10_000));
        assert!(
            message.len() < 600,
            "le message doit rester lisible, longueur {}",
            message.len()
        );
        assert!(
            message.contains('…'),
            "la troncature doit se voir : {message}"
        );
    }

    /// Le cas normal ne doit pas être abîmé : une invite ordinaire reste
    /// lisible, accents compris.
    #[test]
    fn une_invite_ordinaire_reste_intacte() {
        let message = AvashSession::message_prompt_non_supporte("  Code à usage unique :  ");
        assert!(
            message.contains("« Code à usage unique : »"),
            "l'invite normale doit rester telle quelle : {message}"
        );
    }
}

#[cfg(test)]
mod tests_known_hosts_illisible {
    use super::{fichier_present_mais_illisible, verdict_known_hosts_illisible};
    // Ces deux-là ne servent qu'aux tests `#[cfg(unix)]` ci-dessous (tube nommé,
    // répertoire en lecture seule) : sous Windows, l'import serait inutilisé.
    #[cfg(unix)]
    use super::{apprendre_cle_hote, lire_known_hosts};

    /// Quand `~/.ssh` (ou `known_hosts`) n'est pas inscriptible,
    /// `learn_known_hosts_path` échoue en EACCES au premier contact : le verdict
    /// doit citer `known_hosts` et l'échec d'enregistrement.
    ///
    /// Répertoire scratch en 0o500, et non le HOME virtuel partagé du processus,
    /// dont le `.ssh` sert aux autres tests parallèles. `#[cfg(unix)]` : sous
    /// Windows un répertoire en lecture seule n'empêche pas la création d'un
    /// fichier.
    #[test]
    #[cfg(unix)]
    fn un_known_hosts_inecrivable_donne_un_verdict_clair() {
        use russh::keys::{Algorithm, PrivateKey};
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::temp_home();
        let repertoire = dir.dir().join("ssh-lecture-seule");
        std::fs::create_dir(&repertoire).unwrap();
        let chemin = repertoire.join("known_hosts");
        std::fs::set_permissions(&repertoire, std::fs::Permissions::from_mode(0o500)).unwrap();
        // En root (conteneur de CI), CAP_DAC_OVERRIDE ignore les droits et
        // l'écriture réussirait : on constate le cas plutôt que d'exiger une
        // erreur que le noyau ne produira pas.
        let droits_appliques = std::fs::File::create(repertoire.join("sonde")).is_err();
        let cle = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)
            .unwrap()
            .public_key()
            .clone();
        let resultat = apprendre_cle_hote(&chemin, "srv", 22, &cle);
        // Restaurer les droits pour que le nettoyage du répertoire temporaire
        // puisse retirer son contenu.
        std::fs::set_permissions(&repertoire, std::fs::Permissions::from_mode(0o700)).unwrap();
        if !droits_appliques {
            eprintln!("droits non appliqués (root ?) : cas sans objet ici");
            return;
        }
        let message = resultat.expect_err("l'écriture dans un répertoire 0o500 doit échouer");
        assert!(
            message.contains("known_hosts") && message.contains("enregistrer"),
            "le verdict doit nommer known_hosts et l'échec d'enregistrement : {message}"
        );
    }

    /// russh rend une liste vide dès qu'il n'arrive pas à ouvrir le fichier,
    /// ce que le reste du code prendrait pour « hôte inconnu », donc pour un
    /// premier contact : **n'importe quelle clé serait acceptée et apprise**.
    #[test]
    fn un_fichier_absent_n_est_pas_un_probleme() {
        let dir = crate::testutil::temp_home();
        assert!(!fichier_present_mais_illisible(
            &dir.dir().join("jamais-cree")
        ));
    }

    #[test]
    fn un_fichier_lisible_n_est_pas_un_probleme() {
        let dir = crate::testutil::temp_home();
        let p = dir.dir().join("known_hosts");
        std::fs::write(&p, "srv ssh-ed25519 AAAA\n").unwrap();
        assert!(!fichier_present_mais_illisible(&p));
    }

    /// Droits retirés : présent, mais impossible à ouvrir.
    #[test]
    #[cfg(unix)]
    fn un_fichier_aux_droits_retires_est_signale() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::temp_home();
        let p = dir.dir().join("known_hosts");
        std::fs::write(&p, "srv ssh-ed25519 AAAA\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o000)).unwrap();
        // En root (conteneur de CI), CAP_DAC_OVERRIDE ouvre un fichier 0o000
        // sans broncher : on constate le cas plutôt que d'exiger une erreur que
        // le noyau ne produira pas.
        let droits_appliques = std::fs::File::open(&p).is_err();
        let verdict = fichier_present_mais_illisible(&p);
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        if !droits_appliques {
            eprintln!("droits non appliqués (root ?) : cas sans objet ici");
            return;
        }
        assert!(verdict, "un known_hosts illisible doit être signalé");
    }

    /// Remplacé par un répertoire : `exists()` est vrai, l'ouverture échoue.
    #[test]
    fn un_repertoire_a_la_place_du_fichier_est_signale() {
        let dir = crate::testutil::temp_home();
        let p = dir.dir().join("known_hosts");
        std::fs::create_dir(&p).unwrap();
        // Sous Unix, ouvrir un répertoire réussit ; c'est la LECTURE qui échoue.
        // La fonction doit donc le signaler comme « présent mais illisible »,
        // pour qu'un known_hosts remplacé par un répertoire refuse la connexion
        // au lieu de la traiter comme un premier contact.
        assert!(p.exists());
        assert!(
            fichier_present_mais_illisible(&p),
            "un répertoire à la place du fichier doit être signalé"
        );
    }

    /// Sous Unix, ouvrir un tube nommé en lecture seule sans écrivain suspend
    /// l'appelant indéfiniment : `check_server_key` tournant sur le runtime
    /// tokio, un `~/.ssh/known_hosts` devenu tube gèlerait l'onglet de
    /// connexion sans erreur ni délai.
    ///
    /// Le fil séparé n'est pas de la décoration : sans lui, l'échec serait un
    /// test qui ne rend jamais la main plutôt qu'un test rouge.
    #[test]
    #[cfg(unix)]
    fn un_tube_nomme_a_la_place_du_fichier_est_signale_sans_bloquer() {
        let dir = crate::testutil::temp_home();
        let p = dir.dir().join("known_hosts");
        creer_tube_nomme(&p);
        assert!(p.exists(), "le tube nommé doit être vu comme présent");
        let cible = p.clone();
        let verdict = sous_delai(move || fichier_present_mais_illisible(&cible))
            .expect("l'inspection d'un known_hosts en tube nommé ne doit pas se bloquer");
        assert!(
            verdict,
            "un tube nommé à la place du fichier doit être signalé comme illisible"
        );
    }

    /// Même cas, par l'autre porte : `lire_known_hosts` lit le fichier entier
    /// pendant la négociation ; il ne doit pas se bloquer sur un tube nommé, et
    /// le refuse en le nommant.
    #[test]
    #[cfg(unix)]
    fn la_lecture_de_known_hosts_ne_se_bloque_pas_sur_un_tube_nomme() {
        let dir = crate::testutil::temp_home();
        let ssh = dir.dir().join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        let chemin = ssh.join("known_hosts");
        creer_tube_nomme(&chemin);
        let lecture = sous_delai(move || lire_known_hosts(&chemin))
            .expect("la lecture de known_hosts ne doit pas se bloquer sur un tube nommé");
        let refus = lecture.expect_err("un tube nommé n'est pas un known_hosts");
        assert!(refus.contains("fichier ordinaire"), "{refus}");
    }

    /// Rend le résultat de `travail`, ou `None` s'il n'a pas rendu la main dans
    /// le délai. Le fil resté bloqué est abandonné : le processus de test
    /// l'emportera en sortant.
    #[cfg(unix)]
    /// Le verdict nomme la cause : le geste de réparation n'est pas le même
    /// pour un tube nommé ou un `known_hosts` pointé sur `/dev/null` que pour
    /// un fichier aux droits retirés.
    #[test]
    #[cfg(unix)]
    fn le_verdict_nomme_un_known_hosts_qui_n_est_pas_un_fichier_ordinaire() {
        let dir = crate::testutil::temp_home();
        let p = dir.dir().join("known_hosts");
        creer_tube_nomme(&p);
        let cible = p.clone();
        let verdict = sous_delai(move || verdict_known_hosts_illisible(&cible))
            .expect("le verdict d'un tube nommé ne doit pas se bloquer");
        let message =
            verdict.expect("un tube nommé à la place du fichier doit produire un verdict");
        assert!(
            message.contains("n'est pas un fichier ordinaire"),
            "le verdict doit nommer la cause : {message}"
        );
    }

    /// Même verdict, autre cause : un fichier ordinaire dont les droits ont été
    /// retirés. Le message parle de droits, pas de fichier spécial.
    #[test]
    #[cfg(unix)]
    fn le_verdict_distingue_un_fichier_ordinaire_aux_droits_retires() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::temp_home();
        let p = dir.dir().join("known_hosts");
        std::fs::write(&p, "srv ssh-ed25519 AAAA\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o000)).unwrap();
        // En root (conteneur de CI), CAP_DAC_OVERRIDE ignore les droits : le cas
        // n'existe pas pour lui, on le constate au lieu d'exiger l'impossible.
        let droits_appliques = std::fs::File::open(&p).is_err();
        let verdict = verdict_known_hosts_illisible(&p);
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        if !droits_appliques {
            eprintln!("droits non appliqués (root ?) : cas sans objet ici");
            return;
        }
        let message = verdict.expect("un fichier aux droits retirés doit produire un verdict");
        assert!(
            message.contains("droits"),
            "le verdict doit parler des droits : {message}"
        );
        assert!(
            !message.contains("fichier ordinaire"),
            "un fichier ordinaire ne doit pas être décrit comme spécial : {message}"
        );
    }

    /// Absent (premier contact) ou lisible : aucun verdict, la vérification
    /// suit son cours.
    #[test]
    fn aucun_verdict_pour_un_known_hosts_absent_ou_lisible() {
        let dir = crate::testutil::temp_home();
        let p = dir.dir().join("known_hosts");
        assert!(verdict_known_hosts_illisible(&p).is_none());
        std::fs::write(&p, "").unwrap();
        assert!(verdict_known_hosts_illisible(&p).is_none());
    }

    /// Borne un appel qui pourrait bloquer (tube nommé, fichier illisible) ;
    /// n'a de sens que pour les tests `#[cfg(unix)]` qui l'appellent.
    #[cfg(unix)]
    fn sous_delai<T: Send + 'static>(travail: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (envoi, reception) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = envoi.send(travail());
        });
        reception
            .recv_timeout(std::time::Duration::from_secs(5))
            .ok()
    }

    /// `mkfifo(3)` : il n'y a pas de tube nommé dans la bibliothèque standard.
    /// Par `nix` plutôt qu'un bloc `unsafe` de FFI libc : son `mkfifo`
    /// construit lui-même le chemin terminé par un octet nul.
    #[cfg(unix)]
    fn creer_tube_nomme(chemin: &std::path::Path) {
        use nix::sys::stat::Mode;
        nix::unistd::mkfifo(chemin, Mode::S_IRUSR | Mode::S_IWUSR)
            .unwrap_or_else(|e| panic!("mkfifo a échoué sur {} : {e}", chemin.display()));
    }
}

#[cfg(test)]
mod tests_cle_hote {
    use super::{juger_cle_hote, VerdictCle};
    use russh::keys::{Algorithm, PrivateKey, PublicKey};

    fn cle(algo: Algorithm) -> PublicKey {
        PrivateKey::random(&mut rand::rng(), algo)
            .unwrap()
            .public_key()
            .clone()
    }

    #[test]
    fn rien_d_enregistre_donne_un_premier_contact() {
        let presentee = cle(Algorithm::Ed25519);
        assert_eq!(juger_cle_hote(&[], &presentee), VerdictCle::PremierContact);
    }

    #[test]
    fn la_meme_cle_est_reconnue() {
        let k = cle(Algorithm::Ed25519);
        assert_eq!(juger_cle_hote(&[(3, k.clone())], &k), VerdictCle::Connue);
    }

    #[test]
    fn une_autre_cle_du_meme_algorithme_est_un_changement() {
        let enregistree = cle(Algorithm::Ed25519);
        let presentee = cle(Algorithm::Ed25519);
        assert_eq!(
            juger_cle_hote(&[(7, enregistree)], &presentee),
            VerdictCle::Changee { ligne: 7 }
        );
    }

    /// Un intercepteur qui annonce un AUTRE algorithme ne doit pas être pris pour un premier contact. `check_known_hosts` de
    /// russh répond « hôte inconnu » dès que l'algorithme diffère.
    #[test]
    fn une_cle_d_un_autre_algorithme_est_un_changement_pas_un_premier_contact() {
        let enregistree = cle(Algorithm::Ed25519);
        let presentee = cle(Algorithm::Rsa { hash: None });
        let verdict = juger_cle_hote(&[(2, enregistree)], &presentee);
        assert_ne!(
            verdict,
            VerdictCle::PremierContact,
            "un algorithme différent ne doit JAMAIS passer pour un premier contact"
        );
        assert_eq!(verdict, VerdictCle::Changee { ligne: 2 });
    }

    #[test]
    fn une_correspondance_parmi_plusieurs_suffit() {
        // Un hôte peut légitimement publier plusieurs clés (une par algorithme).
        let a = cle(Algorithm::Ed25519);
        let b = cle(Algorithm::Ed25519);
        assert_eq!(
            juger_cle_hote(&[(1, a), (2, b.clone())], &b),
            VerdictCle::Connue
        );
    }
}

#[cfg(test)]
mod tests_garde_agent {
    use super::{GardeAgent, RelaisAgent};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    /// Un canal `auth-agent@openssh.com` ouvert par le serveur PENDANT
    /// `run_avec_agent`, puis gardé ouvert, ne doit pas survivre à la fin de la
    /// commande : la chute de `GardeAgent` interrompt un relais encore vivant
    /// (aucun EOF de part et d'autre), ce qui lâche le flux du canal et envoie
    /// `Close` au serveur.
    ///
    /// Test unitaire plutôt qu'intégration : `SSH_AUTH_SOCK` est global au
    /// processus et toute la suite le pointe sur un socket absent ; y brancher
    /// un vrai agent le temps d'un test ferait courir les tests parallèles. On
    /// éprouve donc directement la garde, qui possède les relais.
    #[tokio::test]
    async fn la_garde_interrompt_les_relais_d_agent_a_la_fin_de_la_commande() {
        let drapeau = Arc::new(AtomicBool::new(true));
        let relais: RelaisAgent = Arc::new(std::sync::Mutex::new(Vec::new()));

        // Un relais qui ne se termine jamais seul : deux tubes en mémoire dont
        // les pairs sont gardés ouverts (aucun EOF), comme un canal d'agent que
        // le serveur laisse ouvert.
        //
        // `tx` est capturé par la tâche : dès qu'elle est interrompue, `tx`
        // tombe et le récepteur se résout (Ok ou erreur, peu importe). Un relais
        // non interrompu garderait `tx`, et le `timeout` ci-dessous échouerait.
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let (mut a, _pair_a) = tokio::io::duplex(64);
        let (mut b, _pair_b) = tokio::io::duplex(64);
        let handle = tokio::spawn(async move {
            let _tx = tx;
            let _ = tokio::io::copy_bidirectional(&mut a, &mut b).await;
        });
        relais.lock().unwrap().push(handle);

        // Fin de la commande : la garde tombe. Elle doit abaisser le drapeau ET
        // interrompre le relais encore vivant.
        let garde = GardeAgent {
            drapeau: drapeau.clone(),
            relais: relais.clone(),
        };
        drop(garde);

        assert!(
            !drapeau.load(Ordering::Relaxed),
            "la garde doit abaisser le drapeau de redirection d'agent"
        );
        tokio::time::timeout(Duration::from_secs(2), rx)
            .await
            .expect(
                "le relais doit être interrompu à la chute de la garde, pas survivre à la commande",
            )
            .ok();
        assert!(
            relais.lock().unwrap().is_empty(),
            "la garde doit vider la liste des relais pour ne pas les accumuler"
        );
    }
}

#[cfg(test)]
mod tests_delai {
    // `borne_agent` ne sert qu'au test de l'agent muet, qui est Unix seulement
    // (socket de SSH_AUTH_SOCK) : sous Windows, l'import serait inutilisé.
    #[cfg(unix)]
    use super::borne_agent;
    use super::{delai_depuis, AvashSession, ClientAuth, DELAI_CONNEXION_SSH};
    use std::time::{Duration, Instant};

    #[test]
    fn le_delai_de_connexion_se_regle_par_l_environnement() {
        assert_eq!(delai_depuis(None), DELAI_CONNEXION_SSH);
        assert_eq!(delai_depuis(Some("5")), Duration::from_secs(5));
        assert_eq!(delai_depuis(Some(" 2 ")), Duration::from_secs(2));
        for invalide in ["", "0", "-3", "abc", "1.5"] {
            assert_eq!(
                delai_depuis(Some(invalide)),
                DELAI_CONNEXION_SSH,
                "{invalide:?}"
            );
        }
    }

    /// Un port qui accepte le TCP et ne dit jamais rien (tarpit, service gelé).
    async fn serveur_muet() -> u16 {
        let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = ecoute.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut gardees = Vec::new();
            while let Ok((flux, _)) = ecoute.accept().await {
                gardees.push(flux);
            }
        });
        port
    }

    /// Sans délai, un serveur muet laisserait l'onglet sur « connexion en
    /// cours » pour toujours.
    #[tokio::test]
    async fn un_serveur_muet_fait_echouer_la_connexion_ssh_en_temps_borne() {
        let port = serveur_muet().await;
        let auth = ClientAuth {
            user: "u".into(),
            key_path: None,
            password: None,
            regles: super::ReglesSsh::default(),
        };
        let debut = Instant::now();
        let issue =
            AvashSession::connect_borne("127.0.0.1", port, &auth, Duration::from_millis(400)).await;
        let Err(e) = issue else {
            panic!("un serveur muet ne doit pas donner de session")
        };
        assert!(
            debut.elapsed() < Duration::from_secs(3),
            "{:?}",
            debut.elapsed()
        );
        let e = e.to_string();
        assert!(
            e.contains(&format!("127.0.0.1:{port}")),
            "l'hôte est nommé : {e}"
        );
        assert!(e.contains("bannière"), "l'étape est nommée : {e}");
    }

    /// Le délai vaut par maillon : un rebond joignable qui ouvre son canal vers
    /// une cible muette échoue lui aussi en temps borné, en nommant la cible.
    #[tokio::test]
    async fn un_rebond_vers_un_serveur_muet_echoue_en_temps_borne() {
        use crate::testutil::serveur_ssh::{lancer_serveur, temp_key_path};
        let _garde = crate::testutil::temp_home(); // known_hosts du bac à sable
        let rebond = lancer_serveur().await;
        let muet = serveur_muet().await;
        let auth = ClientAuth {
            user: "testuser".into(),
            key_path: Some(temp_key_path()),
            password: None,
            regles: super::ReglesSsh::default(),
        };
        let hop = super::Hop {
            addr: "127.0.0.1".into(),
            port: rebond.port,
            auth: auth.clone(),
        };
        let debut = Instant::now();
        let issue = AvashSession::connect_via_borne(
            &[hop],
            "127.0.0.1",
            muet,
            &auth,
            Duration::from_millis(800),
        )
        .await;
        let Err(e) = issue else {
            panic!("une cible muette ne doit pas donner de session")
        };
        assert!(
            debut.elapsed() < Duration::from_secs(4),
            "{:?}",
            debut.elapsed()
        );
        let e = format!("{e:#}");
        assert!(
            e.contains(&format!("127.0.0.1:{muet}")),
            "la cible est nommée : {e}"
        );
        assert!(e.contains("bannière"), "{e}");
    }

    /// Un agent SSH qui accepte la connexion et ne répond plus ne fige pas la
    /// question des identités : elle rend « aucune » dans le délai.
    #[cfg(unix)]
    #[tokio::test]
    async fn un_agent_muet_ne_fige_pas_la_question_des_identites() {
        let dir = std::env::temp_dir().join(format!("avash-agent-muet-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let chemin = dir.join("agent.sock");
        let ecoute = tokio::net::UnixListener::bind(&chemin).unwrap();
        tokio::spawn(async move {
            let mut gardees = Vec::new();
            while let Ok((flux, _)) = ecoute.accept().await {
                gardees.push(flux);
            }
        });
        let debut = Instant::now();
        let reponse = borne_agent(
            AvashSession::identites_sur_socket(&chemin),
            Duration::from_millis(300),
        )
        .await;
        assert!(!reponse, "un agent muet ne porte aucune identité");
        assert!(
            debut.elapsed() < Duration::from_secs(2),
            "{:?}",
            debut.elapsed()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests_apprentissage {
    /// Sur un profil neuf, russh crée `~/.ssh` et `known_hosts` avec l'umask :
    /// le cœur doit les resserrer en 0700 et 0600.
    #[cfg(unix)]
    #[test]
    fn la_cle_apprise_sur_un_profil_neuf_laisse_ssh_en_0700_et_known_hosts_en_0600() {
        use std::os::unix::fs::PermissionsExt as _;
        let garde = crate::testutil::temp_home();
        let ssh = garde.dir().join(".ssh");
        let chemin = ssh.join("known_hosts");
        assert!(!ssh.exists(), "le décor : un profil sans ~/.ssh");
        let cle =
            russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
                .unwrap()
                .public_key()
                .clone();
        super::apprendre_cle_hote(&chemin, "srv", 22, &cle).unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&ssh), 0o700, "~/.ssh");
        assert_eq!(mode(&chemin), 0o600, "known_hosts");
    }

    /// `forget_host_key_at` lit `known_hosts` puis le remplace par sa copie
    /// filtrée ; une clé apprise entre les deux ne doit pas disparaître, sans
    /// quoi l'hôte redeviendrait inconnu et une interception à la connexion
    /// suivante passerait inaperçue. Dans l'application : oublier la clé d'un
    /// hôte dans un onglet pendant qu'un autre en joint un nouveau.
    #[test]
    fn une_cle_apprise_pendant_un_oubli_n_est_jamais_perdue() {
        const N: u16 = 150;
        let garde = crate::testutil::temp_home();
        let chemin = garde.dir().join("known_hosts");
        let cle = || {
            russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
                .unwrap()
                .public_key()
                .clone()
        };
        // Le décor : N clés à oublier, une par port, pour que chaque oubli
        // réécrive vraiment le fichier.
        for port in 1..=N {
            super::apprendre_cle_hote(&chemin, "oublie", port, &cle()).unwrap();
        }
        std::thread::scope(|s| {
            s.spawn(|| {
                for port in 1..=N {
                    super::forget_host_key_at("oublie", port, &chemin).unwrap();
                }
            });
            s.spawn(|| {
                for port in 1..=N {
                    super::apprendre_cle_hote(&chemin, "appris", port, &cle()).unwrap();
                }
            });
        });
        let perdues: Vec<u16> = (1..=N)
            .filter(|&p| {
                russh::keys::known_hosts::known_host_keys_path("appris", p, &chemin)
                    .unwrap()
                    .is_empty()
            })
            .collect();
        assert_eq!(perdues, [] as [u16; 0], "clés apprises perdues (ports)");
    }
}

#[cfg(test)]
mod tests_collecte {
    use super::{Collecte, PLAFOND_SORTIE, PURGE_MAX_OCTETS};

    /// Le premier Mio est gardé à l'octet près, un caractère coupé par le
    /// plafond est retiré plutôt que changé en U+FFFD, et la purge s'arrête à
    /// sa borne d'octets.
    #[test]
    fn la_collecte_garde_le_premier_mio_et_borne_la_purge() {
        let mut c = Collecte::default();
        assert!(c.recevoir(&vec![b'a'; PLAFOND_SORTIE - 1]));
        assert!(c.recevoir("éé".as_bytes()), "la purge continue");
        assert!(c.tronquee);
        assert_eq!(c.octets.len(), PLAFOND_SORTIE);
        let texte = c.texte();
        assert_eq!(texte.len(), PLAFOND_SORTIE - 1, "le « é » coupé est retiré");
        assert!(!texte.contains('\u{fffd}'));
        let bloc = vec![0u8; 1024 * 1024];
        let mut tours = 0u64;
        while c.recevoir(&bloc) {
            tours += 1;
            assert!(
                tours <= PURGE_MAX_OCTETS / (1024 * 1024),
                "purge sans borne"
            );
        }
        assert_eq!(c.octets.len(), PLAFOND_SORTIE, "rien de plus n'est gardé");
    }
}

#[cfg(test)]
mod tests_premiers_contacts {
    use super::{
        chemin_cles_a_montrer, cle_montree, cle_reste_a_montrer, lire_cles_a_montrer,
        retenir_cle_a_montrer, CLES_A_MONTRER, MAX_CLES_A_MONTRER,
    };
    use crate::Verrou;

    /// La mémoire des clés apprises mais jamais montrées survit au processus :
    /// fermer Avash après une tentative ratée ne doit pas rendre la clé
    /// « connue ».
    #[test]
    fn une_cle_a_montrer_survit_a_la_fermeture_d_avash() {
        let _g = crate::testutil::temp_home();
        retenir_cle_a_montrer("srv.exemple", 2222, "SHA256:abc");
        // Un autre lancement : la mémoire du processus est vide, le disque non.
        CLES_A_MONTRER.verrou().clear();
        assert!(cle_reste_a_montrer("srv.exemple", 2222, "SHA256:abc"));
        // Ni un autre port, ni une autre clé du même hôte.
        assert!(!cle_reste_a_montrer("srv.exemple", 22, "SHA256:abc"));
        assert!(!cle_reste_a_montrer("srv.exemple", 2222, "SHA256:autre"));

        cle_montree("srv.exemple", 2222, "SHA256:abc");
        assert!(!cle_reste_a_montrer("srv.exemple", 2222, "SHA256:abc"));
        let chemin = chemin_cles_a_montrer().unwrap();
        assert_eq!(lire_cles_a_montrer(&chemin), Vec::new());
    }

    /// La liste en mémoire est bornée à `MAX_CLES_A_MONTRER` entrées comme le
    /// fichier : les plus anciennes sortent.
    #[test]
    fn la_liste_en_memoire_des_cles_a_montrer_est_bornee() {
        let _g = crate::testutil::temp_home();
        CLES_A_MONTRER.verrou().clear();
        let n = MAX_CLES_A_MONTRER + 10;
        for i in 0..n {
            retenir_cle_a_montrer(&format!("h{i}.exemple"), 22, "SHA256:x");
        }
        let cles = CLES_A_MONTRER.verrou().clone();
        CLES_A_MONTRER.verrou().clear();
        assert_eq!(cles.len(), MAX_CLES_A_MONTRER);
        assert_eq!(cles[0].0, "h10.exemple", "les plus anciennes sortent");
        assert_eq!(
            cles[MAX_CLES_A_MONTRER - 1].0,
            format!("h{}.exemple", n - 1)
        );
    }

    #[test]
    fn un_fichier_abime_ne_fait_ni_paniquer_ni_inventer_une_entree() {
        let _g = crate::testutil::temp_home();
        let chemin = chemin_cles_a_montrer().unwrap();
        std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
        std::fs::write(
            &chemin,
            "sans-tabulation\nhote\tpas-un-port\tSHA256:x\n\t22\tSHA256:x\nbon\t22\tSHA256:y\nhote\t22\t\n",
        )
        .unwrap();
        assert_eq!(
            lire_cles_a_montrer(&chemin),
            vec![("bon".to_owned(), 22, "SHA256:y".to_owned())]
        );
        assert!(cle_reste_a_montrer("bon", 22, "SHA256:y"));
        assert!(!cle_reste_a_montrer("hote", 22, ""));
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "android")))]
mod tests_abandon_tcp {
    /// La socket d'une session porte un délai d'acquittement
    /// (`TCP_USER_TIMEOUT`), relu ici par `getsockopt` : sans lui, une coupure
    /// en plein envoi figerait l'onglet jusqu'à l'abandon TCP du noyau.
    #[tokio::test]
    async fn la_socket_d_une_session_porte_un_delai_d_acquittement() {
        let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = ecoute.local_addr().unwrap().port();
        let socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        assert_eq!(
            socket2::SockRef::from(&socket).tcp_user_timeout().unwrap(),
            None,
            "le défaut du noyau, avant réglage"
        );
        super::borner_les_acquittements(&socket).unwrap();
        assert_eq!(
            socket2::SockRef::from(&socket).tcp_user_timeout().unwrap(),
            Some(super::ABANDON_TCP)
        );
    }
}

#[cfg(test)]
mod tests_marqueurs_internes {
    use super::sans_marqueurs_internes;

    /// Un marqueur bien formé disparaît en entier, crochet fermant compris, et
    /// le texte qui l'entoure reste à l'octet près : un reste (`ANNULE]`, `]`)
    /// dans le message ferait douter de ce que le serveur a vraiment écrit.
    #[test]
    fn un_marqueur_bien_forme_est_retire_en_entier() {
        assert_eq!(sans_marqueurs_internes("a[AVASH_ANNULE]b"), "ab");
        // Le tiret bas fait partie du nom d'un marqueur.
        assert_eq!(sans_marqueurs_internes("x[AVASH_HOST_KEY_CHANGED]y"), "xy");
        assert_eq!(sans_marqueurs_internes("[AVASH_X]"), "");
    }

    /// Ce qui suit le préfixe sans être un nom de marqueur n'est pas avalé
    /// jusqu'au premier crochet fermant : seul le préfixe tombe. Sinon un
    /// serveur ferait disparaître à l'affichage une partie de son invite.
    #[test]
    fn un_prefixe_sans_nom_de_marqueur_ne_fait_tomber_que_lui() {
        assert_eq!(sans_marqueurs_internes("[AVASH_code] reste"), "code] reste");
        assert_eq!(sans_marqueurs_internes("[AVASH_ sans fin"), " sans fin");
    }
}

#[cfg(test)]
mod tests_retenue_tunnel {
    use super::{
        AvashSession, FinRelais, ForwardCounters, MESSAGE_CLIENT_MUET, RETENUE_MAX_TUNNEL,
    };
    use std::pin::Pin;
    use std::sync::atomic::Ordering;
    use std::task::{Context, Poll};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    /// La retenue vaut quatre fenêtres de canal, et le message montré à
    /// l'utilisateur annonce la même quantité : une borne plus basse couperait
    /// des connexions saines, une plus haute laisserait enfler la mémoire.
    #[test]
    fn la_retenue_vaut_quatre_fenetres_de_canal_et_le_message_la_dit() {
        let fenetre = AvashSession::config(&[]).window_size as usize;
        assert_eq!(RETENUE_MAX_TUNNEL, 4 * fenetre);
        let annonce = format!("({} Mio en attente)", RETENUE_MAX_TUNNEL / (1024 * 1024));
        assert!(
            MESSAGE_CLIENT_MUET.contains(&annonce),
            "{MESSAGE_CLIENT_MUET}"
        );
    }

    /// Le côté canal d'un relais : `reste` octets à servir, puis la fin de
    /// flux, annoncée par `epuisee` au moment où le relais la lit. Ce qu'on lui
    /// écrit est jeté.
    struct Source {
        reste: usize,
        prochain_bloc: usize,
        epuisee: Option<tokio::sync::oneshot::Sender<()>>,
    }

    impl tokio::io::AsyncRead for Source {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
            tampon: &mut tokio::io::ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            if self.reste == 0 {
                if let Some(signal) = self.epuisee.take() {
                    let _ = signal.send(());
                }
                return Poll::Ready(Ok(()));
            }
            let n = self.reste.min(self.prochain_bloc).min(tampon.remaining());
            tampon.initialize_unfilled_to(n);
            tampon.advance(n);
            self.reste -= n;
            self.prochain_bloc = usize::MAX;
            Poll::Ready(Ok(()))
        }
    }

    /// Un `AsyncRead` lu comme un canal : sa fin est une fermeture, ou une simple
    /// fin d'envoi suivie d'un silence.
    struct Lu<R> {
        flux: R,
        fermeture: bool,
        fini: bool,
    }

    impl<R: tokio::io::AsyncRead + Unpin + Send> super::LectureCanal for Lu<R> {
        async fn lire(&mut self) -> super::BlocCanal {
            if self.fini {
                std::future::pending::<()>().await;
            }
            let mut buf = vec![0u8; 32 * 1024];
            match self.flux.read(&mut buf).await {
                Ok(n) if n > 0 => {
                    buf.truncate(n);
                    super::BlocCanal::Octets(buf)
                }
                _ if self.fermeture => super::BlocCanal::Ferme,
                _ => {
                    self.fini = true;
                    super::BlocCanal::Fin
                }
            }
        }
    }

    /// Tampon du côté local, plus petit que le premier bloc servi : la remise
    /// de ce bloc ne s'achève pas tant que personne ne lit en face, et rien
    /// n'est donc retranché de la retenue avant ce moment.
    const TAMPON_LOCAL: usize = 4096;

    /// Relaie `total` octets venus du canal vers un côté local qui ne lit rien
    /// tant que le canal n'est pas épuisé, puis lit tout. Rend l'issue du
    /// relais, les octets comptés vers le côté local et ceux qu'il a reçus.
    async fn relayer_vers_un_lecteur_qui_tarde(
        total: usize,
        premier_bloc: usize,
    ) -> (FinRelais, u64, usize) {
        assert!(premier_bloc > TAMPON_LOCAL, "le décor : un bloc qui attend");
        let (epuisee, canal_epuise) = tokio::sync::oneshot::channel();
        let source = Source {
            reste: total,
            prochain_bloc: premier_bloc,
            epuisee: Some(epuisee),
        };
        let (mut local, mut en_face) = tokio::io::duplex(TAMPON_LOCAL);
        let lecteur = tokio::spawn(async move {
            // Point de synchronisation : le relais a lu tout le canal, ou a
            // rendu la main (la source tombe alors avec son signal).
            let _ = canal_epuise.await;
            let _ = en_face.shutdown().await;
            let mut recus = 0usize;
            let mut tampon = vec![0u8; 64 * 1024];
            while let Ok(n) = en_face.read(&mut tampon).await {
                if n == 0 {
                    break;
                }
                recus += n;
            }
            recus
        });
        let compteurs = ForwardCounters::default();
        let mut lecture = Lu {
            flux: source,
            fermeture: true,
            fini: false,
        };
        let fin = compteurs
            .relay(&mut local, &mut lecture, &mut tokio::io::sink(), true)
            .await;
        drop(local);
        drop(lecture);
        let recus = lecteur.await.unwrap();
        (fin, compteurs.bytes_down.load(Ordering::Relaxed), recus)
    }

    /// L'écriture vers un canal : `reste` octets passent, puis plus rien tant
    /// que `rouverte` n'est pas levé.
    struct Fenetre {
        reste: usize,
        recus: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        rouverte: Option<Pin<Box<tokio::time::Sleep>>>,
    }

    impl tokio::io::AsyncWrite for Fenetre {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            let ouverte = self
                .rouverte
                .as_mut()
                .is_some_and(|s| std::future::Future::poll(s.as_mut(), cx).is_ready());
            if ouverte {
                self.reste = usize::MAX;
                self.rouverte = None;
            }
            let n = buf.len().min(self.reste);
            if n == 0 {
                return Poll::Pending;
            }
            if self.reste != usize::MAX {
                self.reste -= n;
            }
            self.recus.fetch_add(n, Ordering::Relaxed);
            Poll::Ready(Ok(n))
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    /// Relaie 1 Mio du poste vers un canal qui n'envoie rien, et dont la fenêtre
    /// se bloque en route. Rend ce que l'écriture du poste a donné, et les octets
    /// reçus en face.
    async fn envoyer_vers(fermeture: bool, rouverte_apres: Option<u64>) -> (bool, usize) {
        let (mut local, mut poste) = tokio::io::duplex(TAMPON_LOCAL);
        let envoi = tokio::spawn(async move {
            let ecrit = poste.write_all(&vec![7u8; 1024 * 1024]).await.is_ok();
            ecrit && poste.shutdown().await.is_ok()
        });
        let compteurs = ForwardCounters::default();
        let recus = std::sync::Arc::default();
        let mut lecture = Lu {
            flux: tokio::io::empty(),
            fermeture,
            fini: false,
        };
        let mut ecriture = Fenetre {
            reste: 100_000,
            recus: std::sync::Arc::clone(&recus),
            rouverte: rouverte_apres
                .map(|ms| Box::pin(tokio::time::sleep(std::time::Duration::from_millis(ms)))),
        };
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            compteurs.relay(&mut local, &mut lecture, &mut ecriture, true),
        )
        .await
        .expect("le relais ne finit pas");
        drop(local);
        assert_eq!(compteurs.active.load(Ordering::Relaxed), 0);
        (envoi.await.unwrap(), recus.load(Ordering::Relaxed))
    }

    /// La destination meurt pendant un envoi : la connexion locale est coupée
    /// au lieu de rester bloquée et de garder sa place dans le tunnel.
    #[tokio::test]
    async fn un_envoi_vers_un_canal_ferme_ne_bloque_pas_le_poste() {
        let (abouti, _) = envoyer_vers(true, None).await;
        assert!(!abouti, "l'écriture du poste doit échouer");
    }

    /// Une destination qui n'a rien à dire mais lit toujours (`nc -l > fichier`
    /// sans entrée) reçoit tout, même après un long silence du réseau.
    #[tokio::test]
    async fn un_canal_a_moitie_ferme_recoit_tout_malgre_une_pause() {
        let (abouti, recus) = envoyer_vers(false, Some(600)).await;
        assert!(abouti);
        assert_eq!(recus, 1024 * 1024);
    }

    /// Exactement la retenue permise en attente : la connexion n'est pas
    /// coupée, et tout arrive une fois le lecteur revenu. Couper à la borne
    /// même ferait tomber une connexion qui n'a rien dépassé.
    #[tokio::test]
    async fn une_retenue_egale_a_la_borne_ne_coupe_pas_la_connexion() {
        let (fin, comptes, recus) =
            relayer_vers_un_lecteur_qui_tarde(RETENUE_MAX_TUNNEL, 32 * 1024).await;
        assert_eq!(fin, FinRelais::Normale);
        assert_eq!(comptes, RETENUE_MAX_TUNNEL as u64);
        assert_eq!(recus, RETENUE_MAX_TUNNEL);
    }

    /// Un octet de plus que la retenue permise : la connexion est coupée, même
    /// si le total en attente n'est jamais passé par la borne exacte (premier
    /// bloc impair). Sans cela, un lecteur local arrêté ferait enfler la
    /// mémoire sans limite.
    #[tokio::test]
    async fn un_octet_au_dela_de_la_retenue_coupe_la_connexion() {
        let (fin, _, _) = relayer_vers_un_lecteur_qui_tarde(RETENUE_MAX_TUNNEL + 1, 5000).await;
        assert_eq!(fin, FinRelais::ClientMuet);
    }
}

#[cfg(test)]
mod tests_purge_de_la_collecte {
    use super::{Collecte, PLAFOND_SORTIE};

    const MIO: usize = 1024 * 1024;

    /// Passé le plafond, la lecture continue sans rien garder pendant 64 Mio,
    /// pour atteindre le vrai code de sortie, et s'arrête là à l'octet près :
    /// plus tôt, des commandes bavardes perdraient leur code ; plus tard, un
    /// serveur qui débite sans fin tiendrait la session. Seul ce qui dépasse le
    /// plafond compte dans ces 64 Mio.
    #[test]
    fn la_purge_s_arrete_a_soixante_quatre_mio_au_dela_du_plafond() {
        let mut c = Collecte::default();
        assert!(c.recevoir(&vec![b'a'; PLAFOND_SORTIE - 10]));
        // Le bloc qui franchit le plafond : dix octets gardés, six purgés.
        assert!(c.recevoir(&[b'b'; 16]));
        assert!(c.tronquee);
        assert_eq!(c.purges, 6, "seul le dépassement compte dans la purge");
        let bloc = vec![0u8; MIO];
        for i in 0..63 {
            assert!(c.recevoir(&bloc), "bloc {i} : la purge s'arrête trop tôt");
        }
        assert!(
            c.recevoir(&bloc[..MIO - 7]),
            "à un octet de la borne, la purge continue"
        );
        assert!(!c.recevoir(&[0]), "à 64 Mio purgés, la lecture s'arrête");
        assert_eq!(c.octets.len(), PLAFOND_SORTIE, "rien de plus n'est gardé");
    }
}

#[cfg(test)]
mod tests_reglages_de_session {
    use super::{attendre_leve, borne_agent, AvashSession};
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    #[test]
    fn chaque_raison_de_russh_a_sa_coupure() {
        use super::Coupure;
        use russh::client::{DisconnectReason, RemoteDisconnectInfo};
        let erreur = |e| Coupure::depuis(&DisconnectReason::Error(e));
        assert_eq!(erreur(russh::Error::KeepaliveTimeout), Coupure::Silence);
        assert_eq!(erreur(russh::Error::HUP), Coupure::Reseau);
        let annonce = DisconnectReason::ReceivedDisconnect(RemoteDisconnectInfo {
            reason_code: russh::Disconnect::ByApplication,
            message: "[AVASH_HOST_KEY_CHANGED] fin".into(),
            lang_tag: String::new(),
        });
        let Coupure::Serveur { message } = Coupure::depuis(&annonce) else {
            panic!("une fin annoncée vient du serveur");
        };
        assert!(
            message.ends_with("fin") && !message.contains("[AVASH_"),
            "{message}"
        );
    }

    /// Sans keepalive, une session coupée par un NAT resterait ouverte à
    /// l'écran sans jamais échouer ; avec l'algorithme de Nagle, chaque frappe
    /// attendrait l'accusé de la précédente.
    #[test]
    fn la_configuration_surveille_la_session_et_ne_retient_pas_les_frappes() {
        let config = AvashSession::config(&[]);
        assert_eq!(config.keepalive_interval, Some(Duration::from_secs(30)));
        assert_eq!(config.keepalive_max, 3);
        assert!(config.nodelay);
        assert_eq!(
            config.inactivity_timeout, None,
            "une session calme ne doit pas être fermée d'office"
        );
    }

    /// Une commande lancée avec un drapeau d'annulation ne s'interrompt que si
    /// ce drapeau est levé : sinon toute copie directe d'hôte à hôte serait
    /// annulée dès son départ.
    #[tokio::test]
    async fn une_annulation_non_levee_n_interrompt_rien() {
        let annulation = crate::sftp::Annulation::default();
        let attente = attendre_leve(Some(&annulation));
        tokio::pin!(attente);
        assert!(
            futures::poll!(attente.as_mut()).is_pending(),
            "drapeau baissé : l'attente ne doit pas se résoudre"
        );
        annulation.store(true, Ordering::Relaxed);
        tokio::time::timeout(Duration::from_secs(5), attente)
            .await
            .expect("drapeau levé : l'attente doit se résoudre");

        let sans_drapeau = attendre_leve(None);
        tokio::pin!(sans_drapeau);
        assert!(futures::poll!(sans_drapeau.as_mut()).is_pending());
    }

    /// La borne posée sur une question à l'agent ne change pas la réponse
    /// arrivée à temps : sinon un agent chargé passerait pour vide, et le mot
    /// de passe serait demandé à qui n'en a pas besoin.
    #[tokio::test]
    async fn une_reponse_de_l_agent_arrivee_a_temps_est_rendue_telle_quelle() {
        assert!(borne_agent(async { true }, Duration::from_secs(5)).await);
        assert!(!borne_agent(async { false }, Duration::from_secs(5)).await);
    }
}

#[cfg(test)]
mod tests_jugement_known_hosts {
    use super::{
        apprendre_cle_hote, chemin_known_hosts, forget_host_key, juger_dans_known_hosts,
        known_hosts_de_l_utilisateur, known_hosts_illisible, lire_known_hosts_global, VerdictCle,
    };

    /// Hôte réservé aux essais (RFC 2606), qu'aucun fichier commun ne cite.
    const HOTE: &str = "avash-essai.invalid";

    fn cle() -> russh::keys::PublicKey {
        russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
            .unwrap()
            .public_key()
            .clone()
    }

    /// Le fichier commun consulté est celui du système, avec son contenu, et
    /// c'est son chemin que le jugement retient : une clé révoquée ou changée
    /// par l'administrateur y est cherchée, et le refus nomme ce fichier.
    #[test]
    fn le_fichier_commun_lu_est_celui_du_systeme() {
        let attendu = crate::known_hosts::chemin_global();
        let (contenu, chemin) = lire_known_hosts_global();
        assert_eq!(
            chemin,
            attendu.as_ref().map_or_default(|c| c.display().to_string())
        );
        let sur_disque = attendu
            .filter(|c| c.is_file())
            .and_then(|c| std::fs::read_to_string(c).ok())
            .unwrap_or_default();
        assert_eq!(contenu, sur_disque);
        // Le jugement lit le même fichier commun. Sur un poste où il porte une
        // ligne qui refuse tout hôte (clé révoquée à joker, ligne illisible),
        // il n'y a pas de verdict à examiner : ce n'est pas ce que ce test garde.
        if let Ok(jugement) = juger_dans_known_hosts("", HOTE, 22, HOTE, &cle()) {
            assert_eq!(jugement.chemin_global, chemin);
            assert!(!jugement.de_l_utilisateur, "rien n'est enregistré");
        }
    }

    /// Une clé changée désigne le fichier où l'ancienne est enregistrée : c'est
    /// la ligne que l'utilisateur ira lire avant de décider. Nommer le fichier
    /// commun pour une ligne du sien l'enverrait chercher au mauvais endroit.
    #[test]
    fn une_cle_changee_designe_le_fichier_de_l_utilisateur() {
        let contenu = format!("{HOTE} {}\n", cle().to_openssh().unwrap());
        let Ok(jugement) = juger_dans_known_hosts(&contenu, HOTE, 22, HOTE, &cle()) else {
            panic!("une clé changée est un verdict, pas un refus de lecture")
        };
        assert_eq!(jugement.verdict, VerdictCle::Changee { ligne: 1 });
        assert_eq!(jugement.ou(1), "ligne 1 de ~/.ssh/known_hosts");
    }

    /// Un `known_hosts` remplacé par un répertoire ne se lit pas : la connexion
    /// est refusée en nommant la cause, au lieu de prendre l'hôte pour un
    /// premier contact.
    #[test]
    fn un_known_hosts_devenu_repertoire_est_refuse_en_le_nommant() {
        let _garde = crate::testutil::temp_home();
        assert_eq!(known_hosts_illisible(), None, "absent : premier contact");
        let chemin = chemin_known_hosts().unwrap();
        std::fs::create_dir_all(&chemin).unwrap();
        let verdict = known_hosts_illisible().expect("un répertoire n'est pas un known_hosts");
        assert!(
            verdict.starts_with("~/.ssh/known_hosts n'est pas un fichier ordinaire"),
            "{verdict}"
        );
        assert_eq!(known_hosts_de_l_utilisateur(), Err(verdict));
    }

    /// L'oubli demandé par l'interface porte sur le `known_hosts` du profil :
    /// toutes les clés de l'hôte en sortent, leur nombre est rendu, et les
    /// autres hôtes restent. Un compte faux ferait dire « rien à oublier »
    /// alors que la clé changée vient d'être retirée, ou l'inverse.
    #[test]
    fn l_oubli_retire_du_profil_toutes_les_cles_de_l_hote_et_les_compte() {
        let _garde = crate::testutil::temp_home();
        let chemin = chemin_known_hosts().unwrap();
        apprendre_cle_hote(&chemin, "oubli.exemple", 22, &cle()).unwrap();
        apprendre_cle_hote(&chemin, "oubli.exemple", 22, &cle()).unwrap();
        apprendre_cle_hote(&chemin, "garde.exemple", 22, &cle()).unwrap();
        assert_eq!(forget_host_key("oubli.exemple", 22).unwrap(), 2);
        let reste = std::fs::read_to_string(&chemin).unwrap();
        assert!(!reste.contains("oubli.exemple"), "{reste}");
        assert!(reste.contains("garde.exemple"), "{reste}");
        assert_eq!(forget_host_key("oubli.exemple", 22).unwrap(), 0);
    }

    /// Le répertoire créé pour recevoir `known_hosts` naît fermé aux autres
    /// comptes, où qu'il soit : il porte l'inventaire des hôtes joints.
    ///
    /// `#[cfg(unix)]` : droits POSIX, et masque de création fixé le temps de
    /// l'appel pour que le défaut (0755) soit le même partout.
    #[cfg(unix)]
    #[test]
    fn le_repertoire_cree_pour_known_hosts_nait_ferme_aux_autres_comptes() {
        use nix::sys::stat::{umask, Mode};
        use std::os::unix::fs::PermissionsExt as _;

        /// Rétablit le masque de création d'avant, même si l'appel panique.
        struct MasqueDAvant(Mode);
        impl Drop for MasqueDAvant {
            fn drop(&mut self) {
                umask(self.0);
            }
        }

        let garde = crate::testutil::temp_home();
        // Hors de `~/.ssh` : rien d'autre ne resserre ce répertoire après coup.
        let repertoire = garde.dir().join("hotes-ailleurs");
        let chemin = repertoire.join("known_hosts");
        let appris = {
            let _masque = MasqueDAvant(umask(Mode::from_bits_truncate(0o022)));
            apprendre_cle_hote(&chemin, "srv", 22, &cle())
        };
        appris.unwrap();
        let mode = std::fs::metadata(&repertoire).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
}

#[cfg(test)]
mod tests_borne_des_premiers_contacts {
    use super::{
        changer_cles_a_montrer, chemin_cles_a_montrer, retenir_cle_a_montrer, CLES_A_MONTRER,
        MAX_CLES_A_MONTRER,
    };
    use crate::Verrou as _;

    fn entree(i: usize) -> (String, u16, String) {
        (format!("h{i}.exemple"), 22, "SHA256:x".to_owned())
    }

    /// Les hôtes du fichier, ligne à ligne, sans la lecture bornée du cœur.
    fn hotes_du_fichier() -> Vec<String> {
        std::fs::read_to_string(chemin_cles_a_montrer().unwrap())
            .unwrap()
            .lines()
            .map(|ligne| ligne.split('\t').next().unwrap_or_default().to_owned())
            .collect()
    }

    /// Le fichier des premiers contacts ne dépasse jamais sa borne, quel que
    /// soit le nombre d'entrées ajoutées d'un coup, et ce sont les plus
    /// anciennes qui sortent : un fichier qui enfle serait relu à chaque
    /// connexion, et perdre les plus récentes tairait un premier contact.
    #[test]
    fn le_fichier_des_premiers_contacts_ne_depasse_jamais_sa_borne() {
        let _g = crate::testutil::temp_home();
        CLES_A_MONTRER.verrou().clear();
        changer_cles_a_montrer(|liste| liste.extend((0..MAX_CLES_A_MONTRER + 5).map(entree)));
        let hotes = hotes_du_fichier();
        assert_eq!(hotes.len(), MAX_CLES_A_MONTRER);
        assert_eq!(hotes[0], "h5.exemple", "les plus anciennes sortent");

        // Le cas de tous les jours : un fichier plein reçoit une clé de plus.
        retenir_cle_a_montrer("nouveau.exemple", 22, "SHA256:x");
        CLES_A_MONTRER.verrou().clear();
        let hotes = hotes_du_fichier();
        assert_eq!(hotes.len(), MAX_CLES_A_MONTRER);
        assert_eq!(hotes[0], "h6.exemple");
        assert_eq!(hotes[MAX_CLES_A_MONTRER - 1], "nouveau.exemple");
    }

    /// Une liste en mémoire qui aurait débordé revient à sa borne en un seul
    /// ajout. `retenir_cle_a_montrer` seul ne la fait pas déborder de plus
    /// d'une entrée ; le test garde le calcul du surplus pour le jour où un
    /// autre chemin y ajouterait.
    #[test]
    fn une_liste_en_memoire_qui_a_deborde_revient_a_sa_borne_en_un_ajout() {
        let _g = crate::testutil::temp_home();
        {
            let mut cles = CLES_A_MONTRER.verrou();
            cles.clear();
            cles.extend((0..MAX_CLES_A_MONTRER + 5).map(entree));
        }
        retenir_cle_a_montrer("nouveau.exemple", 22, "SHA256:x");
        let cles = std::mem::take(&mut *CLES_A_MONTRER.verrou());
        assert_eq!(cles.len(), MAX_CLES_A_MONTRER);
        assert_eq!(cles[0].0, "h6.exemple", "les plus anciennes sortent");
        assert_eq!(cles[MAX_CLES_A_MONTRER - 1].0, "nouveau.exemple");
    }
}

/// Serveur SSH réduit pour les issues que celui de `testutil` ne joue pas :
/// refus d'authentification aux méthodes choisies, conversation PAM à
/// plusieurs tours, canaux ouverts par le serveur vers le poste.
#[cfg(test)]
mod serveur_a_scenarios {
    use russh::server::{Auth, Msg, Server as _, Session};
    use russh::{Channel, ChannelId, MethodKind, MethodSet};
    use std::collections::HashMap;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// Le seul compte dont la clé est acceptée, quelle qu'elle soit.
    pub(super) const COMPTE_A_CLE: &str = "a-cle";
    /// Le compte qui n'accepte que `Observe::cle_acceptee`.
    pub(super) const COMPTE_A_UNE_CLE: &str = "a-une-cle";
    /// Refus après lesquels le serveur coupe : `MaxAuthTries` d'OpenSSH.
    pub(super) const REFUS_MAX: usize = 6;
    /// La réponse que les conversations PAM attendent.
    pub(super) const REPONSE_ATTENDUE: &str = "le-bon";
    /// Commande : le serveur ouvre deux canaux d'agent vers le poste, les garde
    /// ouverts, et répond `agents:<nombre accepté>`.
    pub(super) const DEUX_CANAUX_D_AGENT: &str = "deux canaux d'agent";
    /// Préfixe de commande, suivi d'un port : le serveur y « reçoit » une
    /// connexion, qu'il présente au poste par un canal `forwarded-tcpip`. Il
    /// répond `relaye:<écho reçu>` après avoir envoyé `hello`, ou `refus`.
    pub(super) const CONNEXION_SUR: &str = "connexion sur ";

    /// Préfixe de commande, suivi d'un port : une connexion « reçue » dont le
    /// client envoie quatre cents petits blocs sans rien lire. Répond `envoye`.
    pub(super) const ENVOI_BAVARD: &str = "envoi bavard sur ";

    /// Préfixe de commande, suivi d'un port : une connexion « reçue » dont le
    /// client envoie 12 Mio d'un trait, puis finit. Répond `envoye`.
    pub(super) const GROS_ENVOI: &str = "gros envoi sur ";

    /// Ce que le serveur a vu, lisible par le test qui l'a lancé.
    #[derive(Clone, Default)]
    pub(super) struct Observe {
        /// Les réponses reçues à chaque tour de `keyboard-interactive`.
        pub reponses: Arc<Mutex<Vec<Vec<String>>>>,
        /// Combien de fois la méthode `password` a servi.
        pub mots_de_passe: Arc<Mutex<usize>>,
        /// Les annulations d'écoute reçues : adresse et port.
        pub annulations: Arc<Mutex<Vec<(String, u32)>>>,
        /// Les clés présentées, refusées ou non, dans l'ordre.
        pub cles: Arc<Mutex<Vec<russh::keys::PublicKey>>>,
        /// La clé qu'accepte le compte [`COMPTE_A_UNE_CLE`].
        pub cle_acceptee: Arc<Mutex<Option<russh::keys::PublicKey>>>,
        /// Rang du premier canal de session dont l'ouverture reste sans
        /// réponse ; aucun à 0.
        pub muet_au_canal: Arc<std::sync::atomic::AtomicUsize>,
        /// Les canaux ouverts vers le poste, jamais refermés d'ici.
        canaux_d_agent: Arc<Mutex<Vec<Channel<Msg>>>>,
    }

    pub(super) struct ServeurAScenarios {
        pub port: u16,
        pub observe: Observe,
    }

    struct Usine(Observe);

    impl russh::server::Server for Usine {
        type Handler = Connexion;
        fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Connexion {
            Connexion {
                observe: self.0.clone(),
                tours: 0,
                ouverts: 0,
                canaux: HashMap::new(),
            }
        }
    }

    struct Connexion {
        observe: Observe,
        /// Tours de `keyboard-interactive` déjà joués sur cette connexion.
        tours: usize,
        /// Canaux de session demandés sur cette connexion.
        ouverts: usize,
        canaux: HashMap<ChannelId, Channel<Msg>>,
    }

    /// Un refus qui dit ce que le serveur accepte encore.
    fn refus_vers(methodes: &[MethodKind]) -> Auth {
        Auth::Reject {
            proceed_with_methods: Some(MethodSet::from(methodes)),
            partial_success: false,
        }
    }

    /// Un tour de conversation : autant d'invites masquées que de libellés.
    fn invites(libelles: &[&'static str]) -> Auth {
        let prompts: Vec<(std::borrow::Cow<'static, str>, bool)> =
            libelles.iter().map(|l| ((*l).into(), false)).collect();
        Auth::Partial {
            name: "PAM".into(),
            instructions: "".into(),
            prompts: prompts.into(),
        }
    }

    impl russh::server::Handler for Connexion {
        type Error = russh::Error;

        async fn auth_publickey(
            &mut self,
            user: &str,
            cle: russh::server::VerifiedPublicKey<'_>,
        ) -> Result<Auth, Self::Error> {
            self.observe
                .cles
                .lock()
                .unwrap()
                .push(cle.public_key.clone());
            let attendue = self.observe.cle_acceptee.lock().unwrap();
            let bonne = user == COMPTE_A_CLE
                || (user == COMPTE_A_UNE_CLE
                    && attendue
                        .as_ref()
                        .is_some_and(|a| a.key_data() == cle.public_key.key_data()));
            Ok(match user {
                _ if bonne => Auth::Accept,
                // `PasswordAuthentication no` : le mot de passe passe par PAM.
                "pam-seul" => refus_vers(&[MethodKind::PublicKey, MethodKind::KeyboardInteractive]),
                _ => Auth::reject(),
            })
        }

        /// Le mot de passe simple est toujours refusé : c'est ce qui mène à la
        /// conversation. Deux comptes disent en plus ce qu'ils acceptent encore.
        async fn auth_password(&mut self, user: &str, _: &str) -> Result<Auth, Self::Error> {
            *self.observe.mots_de_passe.lock().unwrap() += 1;
            match user {
                "dernier-mot" | "invites-sans-fin" => Ok(refus_vers(&[
                    MethodKind::Password,
                    MethodKind::KeyboardInteractive,
                ])),
                _ => Ok(Auth::reject()),
            }
        }

        async fn auth_keyboard_interactive<'a>(
            &'a mut self,
            user: &str,
            _: &str,
            response: Option<russh::server::Response<'a>>,
        ) -> Result<Auth, Self::Error> {
            let recues: Option<Vec<String>> = response.map(|reponses| {
                reponses
                    .map(|r| String::from_utf8_lossy(&r).into_owned())
                    .collect()
            });
            let bonne = recues.as_deref() == Some(&[REPONSE_ATTENDUE.to_owned()][..]);
            if let Some(recues) = recues {
                self.observe.reponses.lock().unwrap().push(recues);
            }
            let tour = self.tours;
            self.tours += 1;
            Ok(match (user, tour) {
                // Après ce refus, le serveur ne prend plus que la clé.
                ("dernier-mot", _) => refus_vers(&[MethodKind::PublicKey]),
                // Des tours sans question, sans jamais conclure.
                ("invites-sans-fin", _) => invites(&[]),
                // Une seconde invite masquée après la première réponse.
                ("deux-tours", 0) => invites(&["Password: "]),
                ("deux-tours", 1) => invites(&["Code : "]),
                ("deux-tours", _) => Auth::Accept,
                // Une bannière sans question, puis l'invite du mot de passe.
                ("banniere", 0) => invites(&[]),
                ("banniere", 1) => invites(&["Password: "]),
                ("banniere", _) if bonne => Auth::Accept,
                _ => Auth::reject(),
            })
        }

        async fn channel_open_session(
            &mut self,
            channel: Channel<Msg>,
            reply: russh::server::ChannelOpenHandle,
            _: &mut Session,
        ) -> Result<(), Self::Error> {
            self.ouverts += 1;
            let muet = self.observe.muet_au_canal.load(Ordering::Relaxed);
            if muet != 0 && self.ouverts >= muet {
                // Lâchée, elle répondrait un refus.
                std::mem::forget(reply);
                return Ok(());
            }
            reply.accept().await;
            self.canaux.insert(channel.id(), channel);
            Ok(())
        }

        /// Pas de `Subsystem sftp` dans la configuration de ce serveur.
        async fn subsystem_request(
            &mut self,
            id: ChannelId,
            _: &str,
            session: &mut Session,
        ) -> Result<(), Self::Error> {
            session.channel_failure(id)
        }

        async fn agent_request(
            &mut self,
            channel: ChannelId,
            session: &mut Session,
        ) -> Result<bool, Self::Error> {
            let _ = session.channel_success(channel);
            Ok(true)
        }

        async fn exec_request(
            &mut self,
            id: ChannelId,
            commande: &[u8],
            session: &mut Session,
        ) -> Result<(), Self::Error> {
            let canal = self.canaux.remove(&id);
            let _ = session.channel_success(id);
            let commande = String::from_utf8_lossy(commande).into_owned();
            let poignee = session.handle();
            let observe = self.observe.clone();
            // Dans une tâche : ouvrir un canal depuis ce gestionnaire attendrait
            // une confirmation que la boucle de la session, occupée ici, ne
            // peut pas lire.
            tokio::spawn(async move {
                let sortie = if commande == DEUX_CANAUX_D_AGENT {
                    let mut acceptes = 0;
                    for _ in 0..2 {
                        if let Ok(canal_d_agent) = poignee.channel_open_agent().await {
                            observe.canaux_d_agent.lock().unwrap().push(canal_d_agent);
                            acceptes += 1;
                        }
                    }
                    format!("agents:{acceptes}")
                } else if let Some(port) = commande
                    .strip_prefix(CONNEXION_SUR)
                    .and_then(|p| p.parse::<u32>().ok())
                {
                    match poignee
                        .channel_open_forwarded_tcpip("localhost", port, "10.9.8.7", 5555)
                        .await
                    {
                        Ok(mut relaye) => {
                            let _ = relaye.data(&b"hello"[..]).await;
                            let mut echo = Vec::new();
                            while echo.len() < 5 {
                                match relaye.wait().await {
                                    Some(russh::ChannelMsg::Data { data }) => {
                                        echo.extend_from_slice(&data);
                                    }
                                    Some(russh::ChannelMsg::Close) | None => break,
                                    Some(_) => {}
                                }
                            }
                            let _ = relaye.close().await;
                            format!("relaye:{}", String::from_utf8_lossy(&echo))
                        }
                        Err(_) => "refus".to_owned(),
                    }
                } else if let Some(port) = commande
                    .strip_prefix(ENVOI_BAVARD)
                    .and_then(|p| p.parse::<u32>().ok())
                {
                    let relaye = poignee
                        .channel_open_forwarded_tcpip("localhost", port, "10.9.8.7", 5555)
                        .await
                        .unwrap();
                    for _ in 0..400 {
                        let _ = relaye.data(&b"petit bloc"[..]).await;
                    }
                    observe.canaux_d_agent.lock().unwrap().push(relaye);
                    "envoye".to_owned()
                } else if let Some(port) = commande
                    .strip_prefix(GROS_ENVOI)
                    .and_then(|p| p.parse::<u32>().ok())
                {
                    let relaye = poignee
                        .channel_open_forwarded_tcpip("localhost", port, "10.9.8.7", 5555)
                        .await
                        .unwrap();
                    let (mut lecture, ecriture) = relaye.split();
                    tokio::spawn(async move { while lecture.wait().await.is_some() {} });
                    let bloc = vec![7u8; 32 * 1024];
                    for _ in 0..384 {
                        let _ = ecriture.data(&bloc[..]).await;
                    }
                    let _ = ecriture.eof().await;
                    "envoye".to_owned()
                } else {
                    format!("inconnue:{commande}")
                };
                let _ = poignee.data(id, sortie.into_bytes()).await;
                let _ = poignee.eof(id).await;
                let _ = poignee.exit_status_request(id, 0).await;
                let _ = poignee.close(id).await;
                drop(canal);
            });
            Ok(())
        }

        /// L'écoute est accordée sans rien écouter : les connexions « reçues »
        /// viennent de la commande [`CONNEXION_SUR`].
        async fn tcpip_forward(
            &mut self,
            _: &str,
            _: &mut u32,
            _: &mut Session,
        ) -> Result<bool, Self::Error> {
            Ok(true)
        }

        async fn cancel_tcpip_forward(
            &mut self,
            address: &str,
            port: u32,
            _: &mut Session,
        ) -> Result<bool, Self::Error> {
            self.observe
                .annulations
                .lock()
                .unwrap()
                .push((address.to_owned(), port));
            Ok(true)
        }
    }

    /// Démarre le serveur sur un port libre de 127.0.0.1, avec une clé d'hôte
    /// tirée pour lui.
    pub(super) async fn lancer() -> ServeurAScenarios {
        lancer_durci(REFUS_MAX).await
    }

    /// [`lancer`], avec un `MaxAuthTries` choisi.
    pub(super) async fn lancer_durci(refus_max: usize) -> ServeurAScenarios {
        let cle =
            russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
                .unwrap();
        let config = Arc::new(russh::server::Config {
            keys: vec![cle],
            // Un refus ne coûte pas sa seconde d'attente : ces scénarios en
            // enchaînent plusieurs.
            auth_rejection_time: Duration::ZERO,
            auth_rejection_time_initial: Some(Duration::ZERO),
            max_auth_attempts: refus_max,
            ..Default::default()
        });
        let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = ecoute.local_addr().unwrap().port();
        let observe = Observe::default();
        let mut usine = Usine(observe.clone());
        tokio::spawn(async move {
            let _ = usine.run_on_socket(config, &ecoute).await;
        });
        ServeurAScenarios { port, observe }
    }
}

#[cfg(test)]
mod tests_conversation_pam {
    use super::serveur_a_scenarios::{lancer, REPONSE_ATTENDUE};
    use super::{AvashSession, ClientAuth, MethodeAuth, PASSWORD_REFUSED};

    /// Tente une connexion par mot de passe seul (ni clé, ni agent du poste)
    /// sous le profil du garde. Rend l'issue et les réponses que le serveur a
    /// reçues, tour par tour, pendant la conversation.
    async fn tenter(
        garde: &crate::testutil::HomeGuard,
        compte: &str,
    ) -> (anyhow::Result<AvashSession>, Vec<Vec<String>>) {
        garde.poser("SSH_AUTH_SOCK", None);
        let serveur = lancer().await;
        let auth = ClientAuth {
            user: compte.into(),
            key_path: None,
            password: Some(zeroize::Zeroizing::new(REPONSE_ATTENDUE.to_owned())),
            regles: super::ReglesSsh::default(),
        };
        let issue = AvashSession::connect("127.0.0.1", serveur.port, &auth).await;
        let reponses = serveur.observe.reponses.lock().unwrap().clone();
        (issue, reponses)
    }

    /// Quand le refus de la conversation dit autre chose que celui du mot de
    /// passe, c'est lui qui fait foi : ici le serveur ne prend plus que la clé,
    /// et redemander un mot de passe le ferait taper en vain.
    #[tokio::test]
    async fn la_derniere_reponse_du_serveur_dit_ce_qu_il_accepte_encore() {
        let garde = crate::testutil::temp_home();
        let (issue, _) = tenter(&garde, "dernier-mot").await;
        let Err(e) = issue else {
            panic!("le refus doit remonter")
        };
        let e = format!("{e:#}");
        assert!(!e.contains("[AVASH_"), "aucune nouvelle saisie : {e}");
        assert!(
            e.ends_with("Le serveur propose encore : publickey."),
            "le message dit ce que le serveur propose en dernier : {e}"
        );
    }

    /// Une conversation qui ne conclut jamais est abandonnée sans rien dire de
    /// ce que le serveur accepte : c'est alors le refus du mot de passe qui
    /// parle, et la nouvelle saisie reste proposée.
    #[tokio::test]
    async fn une_conversation_sans_fin_laisse_parler_le_refus_du_mot_de_passe() {
        let garde = crate::testutil::temp_home();
        let (issue, reponses) = tenter(&garde, "invites-sans-fin").await;
        let Err(e) = issue else {
            panic!("une conversation sans fin n'ouvre pas de session")
        };
        let e = format!("{e:#}");
        assert!(e.starts_with(PASSWORD_REFUSED), "{e}");
        assert!(e.contains("keyboard-interactive"), "{e}");
        assert!(
            reponses.iter().all(Vec::is_empty),
            "aucune invite, aucune copie du mot de passe : {reponses:?}"
        );
        assert_eq!(reponses.len(), 8, "la conversation est bornée à huit tours");
    }

    /// Le mot de passe répond à un tour d'invites, pas à deux : un serveur qui
    /// repose une invite masquée après l'avoir reçu demande autre chose (un
    /// second facteur), et ne doit pas en recevoir une copie de plus.
    #[tokio::test]
    async fn le_mot_de_passe_n_est_pas_renvoye_a_un_second_tour_d_invites() {
        let garde = crate::testutil::temp_home();
        let (issue, reponses) = tenter(&garde, "deux-tours").await;
        let Err(e) = issue else {
            panic!("le second tour ne doit pas être honoré")
        };
        let e = format!("{e:#}");
        assert!(e.contains("après le mot de passe"), "{e}");
        assert_eq!(
            reponses,
            [[REPONSE_ATTENDUE.to_owned()]],
            "une seule copie, au premier tour"
        );
    }

    /// Un tour sans question (bannière PAM) n'est pas un envoi du mot de
    /// passe : l'invite qui le suit est honorée, sans quoi un serveur qui
    /// affiche un avis avant de demander le mot de passe serait injoignable.
    #[tokio::test]
    async fn une_banniere_sans_question_ne_compte_pas_pour_un_envoi() {
        let garde = crate::testutil::temp_home();
        let (issue, reponses) = tenter(&garde, "banniere").await;
        let session = match issue {
            Ok(session) => session,
            Err(e) => panic!("l'invite après la bannière doit être honorée : {e:#}"),
        };
        assert_eq!(
            session.securite().authentification,
            Some(MethodeAuth::ClavierInteractif)
        );
        assert_eq!(
            reponses,
            [Vec::new(), vec![REPONSE_ATTENDUE.to_owned()]],
            "rien à la bannière, le mot de passe à l'invite"
        );
    }
}

#[cfg(test)]
mod tests_redirection_distante {
    use super::serveur_a_scenarios::{lancer, ServeurAScenarios, COMPTE_A_CLE, CONNEXION_SUR};
    #[cfg(target_os = "linux")]
    use super::serveur_a_scenarios::{ENVOI_BAVARD, GROS_ENVOI};
    use super::{AvashSession, ClientAuth, ForwardCounters, MESSAGE_CLIENT_MUET};
    use std::sync::atomic::Ordering;
    use std::sync::Arc;

    /// Le port que le serveur est prié d'écouter (il n'écoute rien pour de bon).
    const PORT_DISTANT: u16 = 7022;

    /// Un service du poste qui renvoie ce qu'il reçoit, et raccroche à la fin
    /// de flux.
    async fn service_echo() -> u16 {
        let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = ecoute.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut flux, _)) = ecoute.accept().await {
                tokio::spawn(async move {
                    let (mut lecture, mut ecriture) = flux.split();
                    let _ = tokio::io::copy(&mut lecture, &mut ecriture).await;
                });
            }
        });
        port
    }

    async fn session_sur(serveur: &ServeurAScenarios) -> AvashSession {
        let auth = ClientAuth {
            user: COMPTE_A_CLE.into(),
            key_path: Some(crate::testutil::serveur_ssh::temp_key_path()),
            password: None,
            regles: super::ReglesSsh::default(),
        };
        AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .unwrap()
    }

    /// Une connexion relayée par une redirection distante et qui finit bien
    /// n'annonce pas de coupure : l'avertissement « lecteur local muet » dans
    /// le journal enverrait chercher une panne qui n'existe pas.
    #[test]
    fn un_relais_distant_qui_finit_bien_n_annonce_aucune_coupure() {
        let _garde = crate::testutil::temp_home();
        // Tout le scénario sur ce fil : les avertissements du relais, émis
        // depuis une tâche, y sont alors captés.
        let (compteurs, journal) = crate::testutil::avertissements_pendant(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    let serveur = lancer().await;
                    let mut session = session_sur(&serveur).await;
                    let echo = service_echo().await;
                    let compteurs = Arc::new(ForwardCounters::default());
                    session
                        .remote_forward(
                            "localhost",
                            PORT_DISTANT,
                            "127.0.0.1",
                            echo,
                            compteurs.clone(),
                        )
                        .await
                        .unwrap();
                    let (sortie, _) = session
                        .run(&format!("{CONNEXION_SUR}{PORT_DISTANT}"))
                        .await
                        .unwrap();
                    assert_eq!(sortie, "relaye:hello");
                    // Le relais finit après la réponse : on attend son état, sous
                    // une échéance.
                    let echeance = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
                    while compteurs.total.load(Ordering::Relaxed) != 1
                        || compteurs.active.load(Ordering::Relaxed) != 0
                    {
                        assert!(
                            tokio::time::Instant::now() < echeance,
                            "le relais n'a pas fini : {compteurs:?}"
                        );
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                    compteurs
                })
        });
        // En `-R`, ce qui vient du serveur monte vers le service du poste.
        assert_eq!(compteurs.bytes_up.load(Ordering::Relaxed), 5);
        assert_eq!(compteurs.bytes_down.load(Ordering::Relaxed), 5);
        assert!(
            !journal.iter().any(|l| l.contains(MESSAGE_CLIENT_MUET)),
            "une fin ordinaire n'est pas une coupure : {journal:?}"
        );
    }

    /// Une destination qui ne répond pas ne fige que ses connexions : ce que leur
    /// client envoie se lit pendant l'attente, et la session sert encore.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn une_destination_muette_ne_fige_pas_la_session() {
        let _garde = crate::testutil::temp_home();
        // Une file d'écoute pleine : Linux y ignore les demandes suivantes.
        let sourde =
            socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
        let locale: std::net::SocketAddr = ([127, 0, 0, 1], 0).into();
        sourde.bind(&locale.into()).unwrap();
        sourde.listen(0).unwrap();
        let sourde: std::net::TcpListener = sourde.into();
        let port = sourde.local_addr().unwrap().port();
        let mut bouchons = Vec::new();
        let court = std::time::Duration::from_millis(200);
        while let Ok(Ok(b)) =
            tokio::time::timeout(court, tokio::net::TcpStream::connect(("127.0.0.1", port))).await
        {
            bouchons.push(b);
        }

        let serveur = lancer().await;
        let mut session = session_sur(&serveur).await;
        session
            .remote_forward("localhost", PORT_DISTANT, "127.0.0.1", port, Arc::default())
            .await
            .unwrap();
        // Bien moins que `DELAI_DESTINATION`, qui finirait par tout débloquer.
        let attente = std::time::Duration::from_secs(5);
        let bavard = format!("{ENVOI_BAVARD}{PORT_DISTANT}");
        for (commande, attendu) in [(bavard.as_str(), "envoye"), ("reste", "inconnue:reste")] {
            let reponse = tokio::time::timeout(attente, session.run(commande)).await;
            let (sortie, _) = reponse.expect("la session ne répond plus").unwrap();
            assert_eq!(sortie, attendu);
        }
    }

    /// Une destination lente à accepter reçoit tout, même au-delà de ce qui se
    /// lit en avance.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn une_destination_lente_recoit_un_gros_envoi() {
        use tokio::io::AsyncReadExt as _;
        let _garde = crate::testutil::temp_home();
        let sourde =
            socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
        let locale: std::net::SocketAddr = ([127, 0, 0, 1], 0).into();
        sourde.bind(&locale.into()).unwrap();
        sourde.listen(0).unwrap();
        let sourde: std::net::TcpListener = sourde.into();
        let port = sourde.local_addr().unwrap().port();
        let mut bouchons = Vec::new();
        let court = std::time::Duration::from_millis(200);
        while let Ok(Ok(b)) =
            tokio::time::timeout(court, tokio::net::TcpStream::connect(("127.0.0.1", port))).await
        {
            bouchons.push(b);
        }
        drop(bouchons);

        let serveur = lancer().await;
        let mut session = session_sur(&serveur).await;
        session
            .remote_forward("localhost", PORT_DISTANT, "127.0.0.1", port, Arc::default())
            .await
            .unwrap();
        let recu = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let compte = recu.clone();
        // La file ne se vide qu'après deux secondes et demie : la demande de
        // connexion, ignorée d'abord, passe à sa relance.
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
            sourde.set_nonblocking(true).unwrap();
            let ecoute = tokio::net::TcpListener::from_std(sourde).unwrap();
            while let Ok((mut s, _)) = ecoute.accept().await {
                let compte = compte.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 64 * 1024];
                    while let Ok(n @ 1..) = s.read(&mut buf).await {
                        compte.fetch_add(n, Ordering::Relaxed);
                    }
                });
            }
        });
        let commande = format!("{GROS_ENVOI}{PORT_DISTANT}");
        let _ = tokio::time::timeout(std::time::Duration::from_secs(30), session.run(&commande))
            .await
            .expect("la session ne répond plus");
        let voulu = 384 * 32 * 1024;
        for _ in 0..150 {
            if recu.load(Ordering::Relaxed) == voulu {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert_eq!(recu.load(Ordering::Relaxed), voulu);
    }

    /// Ce que le client a envoyé pendant l'attente, et sa fermeture même, arrivent
    /// à la destination dans l'ordre.
    #[tokio::test]
    async fn ce_qui_est_lu_en_avance_arrive_a_la_destination() {
        use super::{BlocCanal, LecteurDeCanal, LecteurEnAvance, LectureCanal as _};
        let _garde = crate::testutil::temp_home();
        let serveur = lancer().await;
        let session = session_sur(&serveur).await;
        let canal = session.session.channel_open_session().await.unwrap();
        canal.exec(false, "abc").await.unwrap();
        let mut lecteur = LecteurEnAvance {
            avance: std::collections::VecDeque::new(),
            retenus: 0,
            ferme: false,
            canal: LecteurDeCanal(canal.split().0),
        };
        let attente = std::time::Duration::from_secs(5);
        tokio::select! {
            () = lecteur.prendre_de_l_avance() => panic!("rien ne déborde"),
            () = tokio::time::sleep(attente / 10) => {}
        }
        assert!(lecteur.ferme, "la commande est finie");
        let mut recu = Vec::new();
        while let BlocCanal::Octets(o) = lecteur.lire().await {
            recu.extend_from_slice(&o);
        }
        assert_eq!(recu, b"inconnue:abc");
        assert!(matches!(lecteur.lire().await, BlocCanal::Ferme));
    }

    /// Une redirection annulée l'est des deux côtés : le serveur est prié de
    /// ne plus écouter, et une connexion qu'il présenterait encore sur ce port
    /// est refusée au lieu d'atteindre le service du poste.
    #[tokio::test]
    async fn une_redirection_annulee_n_est_plus_relayee() {
        let _garde = crate::testutil::temp_home();
        let serveur = lancer().await;
        let mut session = session_sur(&serveur).await;
        let echo = service_echo().await;
        let ecoute = session
            .remote_forward("localhost", PORT_DISTANT, "127.0.0.1", echo, Arc::default())
            .await
            .unwrap();
        assert_eq!(ecoute, PORT_DISTANT);
        let commande = format!("{CONNEXION_SUR}{PORT_DISTANT}");
        let (avant, _) = session.run(&commande).await.unwrap();
        assert_eq!(avant, "relaye:hello", "le décor : la redirection relaie");

        session
            .cancel_remote_forward("localhost", PORT_DISTANT)
            .await
            .unwrap();
        assert_eq!(
            *serveur.observe.annulations.lock().unwrap(),
            [("localhost".to_owned(), u32::from(PORT_DISTANT))]
        );
        let (apres, _) = session.run(&commande).await.unwrap();
        assert_eq!(apres, "refus");
    }
}

#[cfg(test)]
mod tests_cle_changee {
    use super::{
        known_hosts_illisible, lire_known_hosts, reecrire_cles_hote, refus_de_cle_changee,
        Remplacement,
    };

    fn cle() -> russh::keys::PublicKey {
        russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
            .unwrap()
            .public_key()
            .clone()
    }

    /// Une clé épinglée par l'administrateur ne se remplace pas d'ici : le refus
    /// nomme son fichier et ne propose rien.
    #[test]
    fn une_cle_du_fichier_commun_ne_se_propose_pas_au_remplacement() {
        let refus = |ou, qui| refus_de_cle_changee("srv:22", "SHA256:abc", ou, qui);
        let commun = refus(
            "ligne 4 de /etc/ssh/ssh_known_hosts",
            Remplacement::Administrateur,
        );
        assert!(!commun.contains("[AVASH_"), "{commun}");
        assert!(commun.contains("ligne 4 de /etc/ssh/ssh_known_hosts"));
        assert!(commun.contains("administrateur"), "{commun}");
        let perso = refus("ligne 4 de ~/.ssh/known_hosts", Remplacement::Propose);
        assert!(perso.starts_with(super::HOST_KEY_CHANGED), "{perso}");
    }

    /// Un commentaire en Latin-1 n'arrête pas les connexions, et l'oubli d'une clé
    /// le laisse tel quel. Des octets nuls en fin de fichier, ou des lignes en
    /// UTF-16, ne font ni refuser les hôtes connus, ni passer un hôte épinglé pour
    /// inconnu.
    #[test]
    fn un_known_hosts_en_latin_1_en_utf_16_ou_fini_par_des_nuls_se_lit() {
        let garde = crate::testutil::temp_home();
        let chemin = garde.dir().join("known_hosts");
        let ligne = |h: &str| format!("{h} {}", super::cle_sans_commentaire(&cle()));
        let (a, b) = (ligne("srv-a"), ligne("srv-b"));
        let mut octets = b"# cl\xE9s du bureau\n".to_vec();
        octets.extend_from_slice(format!("{a}\n{b}\n").as_bytes());
        std::fs::write(&chemin, &octets).unwrap();
        assert!(lire_known_hosts(&chemin).unwrap().contains(&a));
        assert!(known_hosts_illisible().is_none());
        assert_eq!(reecrire_cles_hote("srv-a", 22, &chemin, None).unwrap(), 1);
        let mut attendu = b"# cl\xE9s du bureau\n".to_vec();
        attendu.extend_from_slice(format!("{b}\n").as_bytes());
        assert_eq!(std::fs::read(&chemin).unwrap(), attendu);

        let utf16: Vec<u8> = b.encode_utf16().flat_map(u16::to_le_bytes).collect();
        std::fs::write(&chemin, [&[0xFF, 0xFE][..], &utf16].concat()).unwrap();
        assert_eq!(lire_known_hosts(&chemin).unwrap(), b);

        // Une fin en UTF-16 derrière de l'ASCII, puis les nuls d'une coupure.
        let octets = [a.as_bytes(), b"\n", &utf16, b"\n", &[0; 200]].concat();
        std::fs::write(&chemin, octets).unwrap();
        assert_eq!(lire_known_hosts(&chemin).unwrap(), format!("{a}\n{b}\n"));
        assert_eq!(reecrire_cles_hote("srv-b", 22, &chemin, None).unwrap(), 1);
        let reste = std::fs::read(&chemin).unwrap();
        assert!(reste.starts_with(format!("{a}\n").as_bytes()), "{reste:?}");
        assert!(lire_known_hosts(&chemin).unwrap().trim_end().ends_with(&a));
    }
}

#[cfg(test)]
mod tests_canaux_muets {
    use super::serveur_a_scenarios::{lancer, ServeurAScenarios, COMPTE_A_CLE};
    use super::{AvashSession, ClientAuth};
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    const COURT: Duration = Duration::from_millis(200);

    async fn session_sur(serveur: &ServeurAScenarios) -> AvashSession {
        let auth = ClientAuth {
            user: COMPTE_A_CLE.into(),
            key_path: Some(crate::testutil::serveur_ssh::temp_key_path()),
            password: None,
            regles: super::ReglesSsh::default(),
        };
        AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .unwrap()
    }

    /// Un serveur qui authentifie puis n'ouvre pas le canal demandé fait échouer
    /// l'ouverture, avec l'étape en cause, au lieu de faire attendre sans fin. La
    /// session, elle, sert encore.
    #[tokio::test]
    async fn un_canal_que_le_serveur_n_ouvre_pas_rend_la_main() {
        let _garde = crate::testutil::temp_home();
        let serveur = lancer().await;
        serveur.observe.muet_au_canal.store(1, Ordering::Relaxed);
        let mut session = session_sur(&serveur).await;
        let e = session.open_pty_borne((80, 24), "xterm", COURT).await;
        let e = e.err().expect("aucun terminal ne s'ouvre").to_string();
        assert!(e.contains("200 ms") && e.contains("terminal"), "{e}");
        let e = session.open_sftp_channel_borne(COURT).await.unwrap_err();
        assert!(e.to_string().contains("canal SFTP"), "{e}");
        assert!(!session.is_closed());
    }

    /// « Annuler » agit même pendant l'ouverture du canal d'une copie directe.
    #[tokio::test]
    async fn une_commande_s_annule_avant_l_ouverture_de_son_canal() {
        let _garde = crate::testutil::temp_home();
        let serveur = lancer().await;
        serveur.observe.muet_au_canal.store(1, Ordering::Relaxed);
        let session = session_sur(&serveur).await;
        let annulation = crate::sftp::Annulation::default();
        annulation.store(true, Ordering::Relaxed);
        let commande = session.run_avec_agent("scp", Some(&annulation));
        let e = tokio::time::timeout(Duration::from_secs(5), commande)
            .await
            .expect("l'annulation n'est pas lue")
            .unwrap_err();
        assert_eq!(e.to_string(), crate::sftp::ANNULE);
    }

    /// Un serveur sans SFTP le refuse sur le canal : cela se dit tout de suite,
    /// sans attendre un délai ni laisser croire la session tombée.
    #[tokio::test]
    async fn un_serveur_sans_sftp_se_dit_tout_de_suite() {
        let _garde = crate::testutil::temp_home();
        let serveur = lancer().await;
        let mut session = session_sur(&serveur).await;
        let ouverture = crate::sftp::SftpHandle::open_on(&mut session);
        let issue = tokio::time::timeout(super::DELAI_VERDICT, ouverture)
            .await
            .expect("le refus n'est pas lu");
        let e = issue.err().expect("SFTP est refusé").to_string();
        assert!(e.contains("n'offre pas"), "{e}");
        assert!(session.run("reste").await.is_ok(), "la session sert encore");
    }
}

/// Unix seulement : l'agent du poste s'y joint par le socket que désigne
/// `SSH_AUTH_SOCK`, que ces tests ouvrent eux-mêmes. Sous Windows il passe par
/// un tube nommé au nom fixe ou par Pageant, qu'un test ne peut pas tenir.
#[cfg(test)]
#[cfg(unix)]
mod tests_agent_du_poste {
    use super::serveur_a_scenarios::{
        lancer, lancer_durci, COMPTE_A_CLE, COMPTE_A_UNE_CLE, DEUX_CANAUX_D_AGENT, REFUS_MAX,
    };
    use super::{AvashSession, ClientAuth, MethodeAuth, PASSWORD_REFUSED, PASSWORD_REQUIRED};
    use std::path::Path;
    use std::time::Duration;
    use tokio::io::AsyncReadExt as _;

    /// Un agent SSH en mémoire à l'écoute sur `chemin`, chargé de `cles` clés
    /// tirées pour lui.
    async fn lancer_agent(chemin: &Path, cles: usize) {
        use russh::keys::agent::client::AgentClient;
        let ecoute = tokio::net::UnixListener::bind(chemin).unwrap();
        let connexions = futures::stream::poll_fn(move |cx| {
            ecoute
                .poll_accept(cx)
                .map(|issue| Some(issue.map(|(flux, _)| flux)))
        });
        tokio::spawn(async move {
            let _ = russh::keys::agent::server::serve(connexions, ()).await;
        });
        let mut depot = AgentClient::connect_uds(chemin).await.unwrap();
        for _ in 0..cles {
            let cle =
                russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
                    .unwrap();
            depot.add_identity(&cle, &[]).await.unwrap();
        }
    }

    /// Ni clé déclarée ni mot de passe : seul l'agent peut authentifier.
    fn par_l_agent_seul(compte: &str) -> ClientAuth {
        ClientAuth {
            user: compte.into(),
            key_path: None,
            password: None,
            regles: super::ReglesSsh::default(),
        }
    }

    /// La clé que l'hôte déclare passe devant toutes celles de l'agent, et reste
    /// seule sous `IdentitiesOnly`, même chiffrée et sans fichier `.pub`.
    #[test]
    fn la_cle_declaree_se_presente_en_premier() {
        use super::{cle_publique_de, ordonner_identites};
        let cles: Vec<_> = (0..8)
            .map(|_| {
                russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
                    .unwrap()
            })
            .collect();
        let publiques: Vec<_> = cles.iter().map(|k| k.public_key().clone()).collect();
        let garde = crate::testutil::temp_home();
        let chemin = garde.dir().join("id_chiffree");
        let chiffree = cles[6].encrypt(&mut rand::rng(), "phrase").unwrap();
        std::fs::write(
            &chemin,
            chiffree
                .to_openssh(russh::keys::ssh_key::LineEnding::LF)
                .unwrap(),
        )
        .unwrap();
        let designee = cle_publique_de(&chemin).expect("l'en-tête porte la clé publique");
        let ordre = |d: &[_], seules| ordonner_identites(publiques.iter().cloned(), d, seules);
        let tout = ordre(std::slice::from_ref(&designee), false);
        assert_eq!(tout[0].key_data(), publiques[6].key_data());
        assert_eq!(tout.len(), 8);
        assert_eq!(tout[1..7], publiques[..6], "les autres gardent leur ordre");
        let deux = ordre(&[designee, publiques[1].clone()], true);
        assert_eq!(deux.len(), 2, "toutes les clés déclarées, elles seules");
        assert_eq!(deux[1].key_data(), publiques[1].key_data());
        assert_eq!(ordre(&[], false), publiques);
        assert!(cle_publique_de(&garde.dir().join("absente")).is_none());
        // Le `.pub` d'à côté suffit (clé sur jeton, privée absente).
        std::fs::write(
            garde.dir().join("jeton.pub"),
            publiques[2].to_openssh().unwrap(),
        )
        .unwrap();
        assert_eq!(
            cle_publique_de(&garde.dir().join("jeton"))
                .unwrap()
                .key_data(),
            publiques[2].key_data()
        );
    }

    /// `IdentitiesOnly` ne filtre que sur les clés que l'hôte déclare et qu'on
    /// sait lire ; la clé qu'un rebond reprend de sa cible n'exclut personne.
    #[test]
    fn identitiesonly_ne_filtre_que_sur_des_cles_lues() {
        use super::identites_declarees;
        let garde = crate::testutil::temp_home();
        let cle = |nom: &str| {
            let k =
                russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
                    .unwrap();
            let chemin = garde.dir().join(nom);
            std::fs::write(&chemin, k.public_key().to_openssh().unwrap()).unwrap();
            chemin
        };
        // `IdentityFile` peut désigner la clé publique elle-même.
        let (a, b) = (cle("a.pub"), cle("b.pub"));
        let opaque = garde.dir().join("ancienne");
        std::fs::write(&opaque, "-----BEGIN RSA PRIVATE KEY-----").unwrap();
        let mut auth = par_l_agent_seul("x");
        auth.regles.identites_seules = true;
        auth.key_path = Some(a.clone());
        let (lues, seules) = identites_declarees(&auth);
        assert_eq!((lues.len(), seules), (1, false), "clé de repli d'un rebond");
        auth.regles.cles_declarees = vec![a.clone(), b, garde.dir().join("absente")];
        let (lues, seules) = identites_declarees(&auth);
        assert_eq!((lues.len(), seules), (2, true));
        auth.regles.cles_declarees = vec![a, opaque];
        assert!(
            !identites_declarees(&auth).1,
            "une clé illisible n'écarte rien"
        );
    }

    /// Écrit une clé neuve, sans phrase de passe, et rend sa partie publique.
    fn poser_cle(chemin: &std::path::Path) -> russh::keys::PublicKey {
        let k = russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
            .unwrap();
        std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
        std::fs::write(
            chemin,
            k.to_openssh(russh::keys::ssh_key::LineEnding::LF).unwrap(),
        )
        .unwrap();
        k.public_key().clone()
    }

    /// Chaque `IdentityFile` se présente depuis le disque, pas le premier seul ;
    /// un fichier absent se passe, et aucune clé ne se présente deux fois.
    #[tokio::test]
    async fn toutes_les_cles_declarees_s_essaient_depuis_le_disque() {
        let garde = crate::testutil::temp_home();
        garde.poser("SSH_AUTH_SOCK", None);
        let (a, b) = (garde.dir().join("cle_a"), garde.dir().join("cle_b"));
        let premiere = poser_cle(&a);
        let seconde = poser_cle(&b);
        let serveur = lancer().await;
        *serveur.observe.cle_acceptee.lock().unwrap() = Some(seconde.clone());
        let mut auth = par_l_agent_seul(COMPTE_A_UNE_CLE);
        auth.key_path = Some(a.clone());
        auth.regles.cles_declarees = vec![a, garde.dir().join("absente"), b];
        let session = AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .expect("la seconde clé déclarée est la bonne");
        assert_eq!(session.securite().authentification, Some(MethodeAuth::Cle));
        assert_eq!(*serveur.observe.cles.lock().unwrap(), [premiere, seconde]);
    }

    /// Sans `IdentityFile`, les clés usuelles de `~/.ssh` s'essaient comme chez
    /// `ssh`, mot de passe mémorisé ou non ; jamais quand l'hôte en déclare une.
    #[tokio::test]
    async fn sans_cle_declaree_les_cles_usuelles_s_essaient() {
        let garde = crate::testutil::temp_home();
        garde.poser("SSH_AUTH_SOCK", None);
        let usuelle = poser_cle(&garde.dir().join(".ssh/id_ed25519"));
        let serveur = lancer().await;
        *serveur.observe.cle_acceptee.lock().unwrap() = Some(usuelle);
        let mut auth = par_l_agent_seul(COMPTE_A_UNE_CLE);
        auth.regles = crate::regles_dans("Host db\n    User x\n", "db");
        let session = AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .expect("~/.ssh/id_ed25519 ouvre la session");
        assert_eq!(session.securite().authentification, Some(MethodeAuth::Cle));

        serveur.observe.cles.lock().unwrap().clear();
        for conf in ["IdentityFile none", "IdentityFile ~/.ssh/autre"] {
            auth.regles = crate::regles_dans(&format!("Host db\n    {conf}\n"), "db");
            let e = AvashSession::connect("127.0.0.1", serveur.port, &auth)
                .await
                .err()
                .expect(conf);
            assert!(format!("{e:#}").starts_with(PASSWORD_REQUIRED), "{e:#}");
        }
        assert!(serveur.observe.cles.lock().unwrap().is_empty());
        // Un mot de passe périmé, mémorisé avant l'installation de la clé.
        auth.regles = crate::regles_dans("Host db\n    User x\n", "db");
        auth.password = Some(zeroize::Zeroizing::new("non".into()));
        let session = AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .expect("la clé passe avant le mot de passe");
        assert_eq!(session.securite().authentification, Some(MethodeAuth::Cle));
    }

    /// `IdentitiesOnly` sans `IdentityFile` s'en tient aux clés usuelles : celles
    /// d'un agent bien garni ne se présentent pas. Sans lui, la clé usuelle que
    /// l'agent porte passe devant les autres.
    #[tokio::test]
    async fn les_cles_usuelles_valent_des_cles_declarees_pour_l_agent() {
        use russh::keys::agent::client::AgentClient;
        let garde = crate::testutil::temp_home();
        let agent = garde.dir().join("agent.sock");
        lancer_agent(&agent, REFUS_MAX + 2).await;
        garde.poser("SSH_AUTH_SOCK", agent.to_str());
        let chemin = garde.dir().join(".ssh/id_ed25519");
        let usuelle = poser_cle(&chemin);
        let serveur = lancer().await;
        *serveur.observe.cle_acceptee.lock().unwrap() = Some(usuelle.clone());
        let mut auth = par_l_agent_seul(COMPTE_A_UNE_CLE);
        auth.regles = crate::regles_dans("Host db\n    IdentitiesOnly yes\n", "db");
        let session = AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .expect("la clé usuelle, seule présentée");
        assert_eq!(session.securite().authentification, Some(MethodeAuth::Cle));

        let privee = russh::keys::load_secret_key(&chemin, None).unwrap();
        let mut depot = AgentClient::connect_uds(&agent).await.unwrap();
        depot.add_identity(&privee, &[]).await.unwrap();
        auth.regles = crate::regles_dans("", "db");
        let session = AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .expect("la neuvième clé de l'agent passe en premier");
        assert_eq!(
            session.securite().authentification,
            Some(MethodeAuth::Agent)
        );
        assert_eq!(
            *serveur.observe.cles.lock().unwrap(),
            [usuelle.clone(), usuelle]
        );
    }

    /// Quel que soit le nombre de clés déclarées, un bon mot de passe ouvre la
    /// session, et un mauvais se dit refusé (l'interface le redemande) au lieu
    /// d'une erreur de canal fermé.
    #[tokio::test]
    async fn le_mot_de_passe_a_son_tour_derriere_les_cles_declarees() {
        use super::serveur_a_scenarios::REPONSE_ATTENDUE;
        use super::PASSWORD_REFUSED;
        let garde = crate::testutil::temp_home();
        garde.poser("SSH_AUTH_SOCK", None);
        let serveur = lancer().await;
        let mut auth = par_l_agent_seul("banniere");
        for n in 1..=REFUS_MAX + 2 {
            let chemin = garde.dir().join(format!("cle_{n}"));
            poser_cle(&chemin);
            auth.regles.cles_declarees.push(chemin);
            auth.key_path = auth.regles.cles_declarees.first().cloned();
            auth.password = None;
            let e = AvashSession::connect("127.0.0.1", serveur.port, &auth).await;
            let e = format!("{:#}", e.err().expect("aucune clé n'est acceptée"));
            assert!(e.starts_with(PASSWORD_REQUIRED), "{n} clés : {e}");
            auth.password = Some(zeroize::Zeroizing::new("mauvais".into()));
            let e = AvashSession::connect("127.0.0.1", serveur.port, &auth).await;
            let e = format!("{:#}", e.err().expect("mauvais mot de passe"));
            assert!(e.starts_with(PASSWORD_REFUSED), "{n} clés : {e}");
            auth.password = Some(zeroize::Zeroizing::new(REPONSE_ATTENDUE.into()));
            let session = AvashSession::connect("127.0.0.1", serveur.port, &auth).await;
            assert!(session.is_ok(), "{n} clés, bon mot de passe");
        }
    }

    /// Un agent bien garni et des clés usuelles n'épuisent pas les essais du
    /// serveur : le mot de passe se demande encore, au lieu d'une coupure.
    #[tokio::test]
    async fn trop_de_cles_refusees_laissent_demander_le_mot_de_passe() {
        for dans_l_agent in [2, 3, REFUS_MAX - 1, REFUS_MAX, REFUS_MAX + 2] {
            let garde = crate::testutil::temp_home();
            let agent = garde.dir().join("agent.sock");
            lancer_agent(&agent, dans_l_agent).await;
            garde.poser("SSH_AUTH_SOCK", agent.to_str());
            for nom in ["id_rsa", "id_ecdsa", "id_ed25519"] {
                poser_cle(&garde.dir().join(".ssh").join(nom));
            }
            let serveur = lancer().await;
            let mut auth = par_l_agent_seul("sans-cle");
            auth.regles = crate::regles_dans("", "db");
            let e = AvashSession::connect("127.0.0.1", serveur.port, &auth)
                .await
                .err()
                .expect("aucune clé n'est acceptée");
            assert!(
                format!("{e:#}").starts_with(PASSWORD_REQUIRED),
                "{dans_l_agent} clés : {e:#}"
            );
        }
    }

    /// `MaxAuthTries 3` : trois clés usuelles, que personne n'a déclarées, ne
    /// prennent pas la place du mot de passe connu ; refusé, elles ont leur tour.
    #[tokio::test]
    async fn les_cles_usuelles_passent_apres_un_mot_de_passe_connu() {
        use super::serveur_a_scenarios::REPONSE_ATTENDUE;
        let garde = crate::testutil::temp_home();
        garde.poser("SSH_AUTH_SOCK", None);
        let mut derniere = None;
        for nom in ["id_rsa", "id_ecdsa", "id_ed25519"] {
            derniere = Some(poser_cle(&garde.dir().join(".ssh").join(nom)));
        }
        let serveur = lancer_durci(3).await;
        let mut auth = par_l_agent_seul("banniere");
        auth.regles = crate::regles_dans("", "db");
        auth.password = Some(zeroize::Zeroizing::new(REPONSE_ATTENDUE.into()));
        AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .expect("le mot de passe a son tour");
        assert!(serveur.observe.cles.lock().unwrap().is_empty());

        // Périmé, il ne cache pas la bonne clé, même au bout de la liste.
        let serveur = lancer_durci(4).await;
        *serveur.observe.cle_acceptee.lock().unwrap() = derniere;
        auth.user = COMPTE_A_UNE_CLE.into();
        auth.password = Some(zeroize::Zeroizing::new("perime".into()));
        let session = AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .expect("la clé ouvre, malgré un mot de passe périmé");
        assert!(session.securite().mot_de_passe_perime);

        // Dit une fois, puis plus jamais présenté : à chaque reconnexion, il
        // finirait par faire bannir l'adresse.
        *serveur.observe.mots_de_passe.lock().unwrap() = 0;
        let session = AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .unwrap();
        assert!(!session.securite().mot_de_passe_perime);
        assert_eq!(*serveur.observe.mots_de_passe.lock().unwrap(), 0);
        // La clé retirée, il ressert : il a pu être rétabli, ou retapé.
        *serveur.observe.cle_acceptee.lock().unwrap() = None;
        assert!(AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .is_err());
        assert!(*serveur.observe.mots_de_passe.lock().unwrap() > 0);
    }

    /// Autant de clés déclarées que le serveur admet de refus : il coupe avant le
    /// mot de passe, qui se présente alors seul, sur une seconde connexion.
    #[tokio::test]
    async fn des_cles_qui_font_couper_laissent_le_mot_de_passe_se_presenter() {
        use super::serveur_a_scenarios::REPONSE_ATTENDUE;
        let garde = crate::testutil::temp_home();
        garde.poser("SSH_AUTH_SOCK", None);
        let mut auth = par_l_agent_seul("banniere");
        for n in 0..3 {
            let chemin = garde.dir().join(format!("cle_{n}"));
            poser_cle(&chemin);
            auth.regles.cles_declarees.push(chemin);
        }
        auth.key_path = auth.regles.cles_declarees.first().cloned();
        for (saisi, ouvre) in [(REPONSE_ATTENDUE, true), ("mauvais", false)] {
            let serveur = lancer_durci(3).await;
            auth.password = Some(zeroize::Zeroizing::new(saisi.into()));
            let issue = AvashSession::connect("127.0.0.1", serveur.port, &auth).await;
            match issue {
                Ok(_) => assert!(ouvre),
                Err(e) => {
                    assert!(!ouvre, "{e:#}");
                    assert!(format!("{e:#}").starts_with(PASSWORD_REFUSED), "{e:#}");
                }
            }
        }
    }

    /// Un mot de passe périmé, refusé, ne cache pas la cinquième clé déclarée : une
    /// seconde connexion les présente toutes. Aucune bonne, l'erreur est la
    /// première, qui redemande le mot de passe.
    #[tokio::test]
    async fn un_mot_de_passe_perime_ne_cache_pas_une_cle() {
        let garde = crate::testutil::temp_home();
        garde.poser("SSH_AUTH_SOCK", None);
        let mut auth = par_l_agent_seul(COMPTE_A_UNE_CLE);
        let mut derniere = None;
        for n in 0..5 {
            let chemin = garde.dir().join(format!("cle_{n}"));
            derniere = Some(poser_cle(&chemin));
            auth.regles.cles_declarees.push(chemin);
        }
        auth.key_path = auth.regles.cles_declarees.first().cloned();
        auth.password = Some(zeroize::Zeroizing::new("perime".into()));
        let serveur = lancer().await;
        let e = AvashSession::connect("127.0.0.1", serveur.port, &auth).await;
        let e = format!("{:#}", e.err().expect("aucune n'est bonne"));
        assert!(e.starts_with(PASSWORD_REFUSED), "{e}");
        *serveur.observe.cle_acceptee.lock().unwrap() = derniere;
        let session = AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .expect("la cinquième clé");
        assert_eq!(session.securite().authentification, Some(MethodeAuth::Cle));
    }

    /// Un serveur qui ne prend que l'invite PAM et coupe sur ce refus redemande
    /// le mot de passe, comme les autres.
    #[tokio::test]
    async fn un_refus_par_pam_qui_coupe_redemande_le_mot_de_passe() {
        let garde = crate::testutil::temp_home();
        garde.poser("SSH_AUTH_SOCK", None);
        let serveur = lancer_durci(4).await;
        let mut auth = par_l_agent_seul("pam-seul");
        for n in 0..3 {
            let chemin = garde.dir().join(format!("cle_{n}"));
            poser_cle(&chemin);
            auth.regles.cles_declarees.push(chemin);
        }
        auth.key_path = auth.regles.cles_declarees.first().cloned();
        auth.password = Some(zeroize::Zeroizing::new("mauvais".into()));
        let e = AvashSession::connect("127.0.0.1", serveur.port, &auth).await;
        let e = format!("{:#}", e.err().expect("mauvais mot de passe"));
        assert!(e.starts_with(PASSWORD_REFUSED), "{e}");
    }

    /// Le mot de passe saisi a son tour, même devant un agent bien garni.
    #[tokio::test]
    async fn un_agent_bien_garni_laisse_son_tour_au_mot_de_passe() {
        use super::serveur_a_scenarios::REPONSE_ATTENDUE;
        let garde = crate::testutil::temp_home();
        let agent = garde.dir().join("agent.sock");
        lancer_agent(&agent, REFUS_MAX + 2).await;
        garde.poser("SSH_AUTH_SOCK", agent.to_str());
        let serveur = lancer().await;
        let mut auth = par_l_agent_seul("banniere");
        auth.password = Some(zeroize::Zeroizing::new(REPONSE_ATTENDUE.into()));
        let session = AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .expect("le mot de passe est bon");
        assert_eq!(
            session.securite().authentification,
            Some(MethodeAuth::ClavierInteractif)
        );
    }

    /// Une clé déjà refusée depuis le disque ne se représente pas par l'agent.
    #[tokio::test]
    async fn une_cle_refusee_du_disque_ne_revient_pas_par_l_agent() {
        use russh::keys::agent::client::AgentClient;
        let garde = crate::testutil::temp_home();
        let agent = garde.dir().join("agent.sock");
        lancer_agent(&agent, 1).await;
        garde.poser("SSH_AUTH_SOCK", agent.to_str());
        let chemin = garde.dir().join("cle_a");
        let publique = poser_cle(&chemin);
        let privee = russh::keys::load_secret_key(&chemin, None).unwrap();
        let mut depot = AgentClient::connect_uds(&agent).await.unwrap();
        depot.add_identity(&privee, &[]).await.unwrap();
        let serveur = lancer().await;
        let mut auth = par_l_agent_seul("sans-cle");
        auth.key_path = Some(chemin);
        assert!(AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .is_err());
        let vues = serveur.observe.cles.lock().unwrap().clone();
        assert_eq!(vues.len(), 2, "la clé du disque, puis l'autre de l'agent");
        assert_eq!(vues.iter().filter(|k| **k == publique).count(), 1);
    }

    /// La question « l'agent porte-t-il une identité ? » suit ce que l'agent
    /// détient : un agent chargé évite de réclamer un mot de passe, un agent
    /// vide ne doit pas le faire croire inutile.
    #[tokio::test]
    async fn la_question_des_identites_suit_ce_que_l_agent_detient() {
        let garde = crate::testutil::temp_home();
        let charge = garde.dir().join("charge.sock");
        let vide = garde.dir().join("vide.sock");
        lancer_agent(&charge, 1).await;
        lancer_agent(&vide, 0).await;
        assert!(AvashSession::identites_sur_socket(&charge).await);
        assert!(!AvashSession::identites_sur_socket(&vide).await);

        garde.poser("SSH_AUTH_SOCK", charge.to_str());
        assert!(AvashSession::identites_agent().await);
        assert!(AvashSession::agent_has_identities().await);
        garde.poser("SSH_AUTH_SOCK", vide.to_str());
        assert!(!AvashSession::identites_agent().await);
        assert!(!AvashSession::agent_has_identities().await);
    }

    /// Une clé détenue par l'agent ouvre la session sans rien saisir, et
    /// l'état de sécurité dit que c'est l'agent qui a authentifié.
    #[tokio::test]
    async fn une_cle_de_l_agent_ouvre_la_session_sans_rien_saisir() {
        let garde = crate::testutil::temp_home();
        let agent = garde.dir().join("agent.sock");
        lancer_agent(&agent, 1).await;
        garde.poser("SSH_AUTH_SOCK", agent.to_str());
        let serveur = lancer().await;
        let session =
            AvashSession::connect("127.0.0.1", serveur.port, &par_l_agent_seul(COMPTE_A_CLE))
                .await
                .expect("l'agent porte une clé que le serveur accepte");
        assert_eq!(
            session.securite().authentification,
            Some(MethodeAuth::Agent)
        );
    }

    /// Un agent dont le serveur refuse toutes les clés n'authentifie rien : la
    /// connexion échoue et réclame le mot de passe, au lieu de rendre une
    /// session que le serveur n'a pas ouverte.
    #[tokio::test]
    async fn un_agent_dont_le_serveur_refuse_les_cles_n_ouvre_rien() {
        let garde = crate::testutil::temp_home();
        let agent = garde.dir().join("agent.sock");
        lancer_agent(&agent, 2).await;
        garde.poser("SSH_AUTH_SOCK", agent.to_str());
        let serveur = lancer().await;
        let issue =
            AvashSession::connect("127.0.0.1", serveur.port, &par_l_agent_seul("sans-cle")).await;
        let Err(e) = issue else {
            panic!("aucune clé de l'agent n'est acceptée : pas de session")
        };
        let e = format!("{e:#}");
        assert!(e.starts_with(PASSWORD_REQUIRED), "{e}");
    }

    /// Tous les canaux d'agent ouverts par le serveur pendant une commande se
    /// ferment avec elle, le premier comme le dernier : un canal resté ouvert
    /// laisserait le serveur faire signer l'agent du poste après la commande.
    #[tokio::test]
    async fn les_canaux_d_agent_d_une_commande_se_ferment_tous_avec_elle() {
        let garde = crate::testutil::temp_home();
        // Un agent qui ne répond rien, mais dont chaque connexion fermée par
        // le poste se signale.
        let chemin = garde.dir().join("agent.sock");
        let ecoute = tokio::net::UnixListener::bind(&chemin).unwrap();
        let (fermee, mut fermees) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((mut flux, _)) = ecoute.accept().await {
                let fermee = fermee.clone();
                tokio::spawn(async move {
                    let mut tampon = [0u8; 64];
                    while matches!(flux.read(&mut tampon).await, Ok(n) if n > 0) {}
                    let _ = fermee.send(());
                });
            }
        });
        garde.poser("SSH_AUTH_SOCK", chemin.to_str());
        let serveur = lancer().await;
        // Par la clé : l'agent, muet, n'est pas consulté pour s'authentifier.
        let auth = ClientAuth {
            user: COMPTE_A_CLE.into(),
            key_path: Some(crate::testutil::serveur_ssh::temp_key_path()),
            password: None,
            regles: super::ReglesSsh::default(),
        };
        let session = AvashSession::connect("127.0.0.1", serveur.port, &auth)
            .await
            .unwrap();

        let (sortie, _) = session
            .run_avec_agent(DEUX_CANAUX_D_AGENT, None)
            .await
            .unwrap();
        assert_eq!(sortie, "agents:2", "l'agent est prêté pendant la commande");
        for rang in 1..=2 {
            tokio::time::timeout(Duration::from_secs(5), fermees.recv())
                .await
                .unwrap_or_else(|_| panic!("canal d'agent {rang} sur 2 encore ouvert"));
        }
        assert!(session.relais_agent.lock().unwrap().is_empty());
    }
}
