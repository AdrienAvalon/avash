//! Sessions de terminal : magasin, cible, connexion, relais de sortie, commandes PTY, hôtes et exécution ponctuelle.

use super::enregistreur_de;
use crate::journal_session::{self, JournalOnglet};
use crate::machine::Machine;
use avash::secrets::Zeroizing;
use avash::ssh::AvashSession;
use avash::Verrou as _;
use avash::{parse_ssh_config, sftp::SftpHandle, SshHost};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc::Sender;

/// Numéro unique par session ouverte, pour distinguer deux sessions qui
/// partagent le même id d'onglet (le front renumérote à chaque rechargement
/// de fenêtre). Sert à ne pas émettre `pty-closed` depuis une session évincée.
pub(crate) static SESSION_EPOCH: AtomicU64 = AtomicU64::new(1);

/// Message d'annulation volontaire : le front le reconnaît pour ne pas
/// présenter une fermeture d'onglet comme un échec de connexion.
pub const CONNEXION_ANNULEE: &str = "[AVASH_ANNULE]";

#[derive(Default)]
pub struct SessionStore {
    pub inner: Mutex<HashMap<u64, SessionHandle>>,
    /// Onglets fermés AVANT que leur session ne soit enregistrée.
    ///
    /// Une connexion SSH peut durer plusieurs secondes : fermer l'onglet
    /// pendant ce temps appelle `pty_close` sur un identifiant encore inconnu
    /// du magasin. Sans ce relevé, la connexion aboutirait dans le vide et
    /// resterait listée par `open_sessions`.
    pub annules: Mutex<std::collections::HashSet<u64>>,
    /// Connexions réellement en cours d'établissement.
    ///
    /// `pty_close` ne note une annulation que pour une connexion en vol : le
    /// front renumérote ses onglets à chaque rechargement, et un identifiant
    /// resté dans `annules` ferait répondre « connexion annulée » à un onglet
    /// ultérieur.
    pub en_cours: Mutex<std::collections::HashSet<u64>>,
    /// Copies directes (scp chez la source) en cours, par onglet source.
    ///
    /// Une copie directe tient le verrou de la session toute sa durée (voir
    /// `executeur`) : `sftp_of` consulte ce compte et répond tout de suite au
    /// lieu d'attendre la fin de la copie.
    pub copies_directes: Mutex<HashMap<u64, usize>>,
    /// Génération de la page qui possède les onglets, avancée à chaque
    /// chargement de la page (voir `purger_la_page`).
    ///
    /// Le front renumérote ses onglets à chaque rechargement : une connexion
    /// lancée par l'ancienne page et aboutie après s'insérerait sous un
    /// identifiant que la nouvelle page attribue à un autre serveur. Chaque
    /// connexion note donc la génération à son départ ;
    /// `enregistrer_session_de_la_page` refuse celle d'une page disparue.
    pub page: AtomicU64,
}

/// De quoi ouvrir le sous-système SFTP sur la connexion SSH de l'onglet.
///
/// Une fermeture plutôt que la session elle-même : le magasin n'a pas à
/// connaître le transport, et les tests construisent une poignée sans serveur.
pub type OuvreurSftp = std::sync::Arc<
    dyn Fn() -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<SftpHandle, String>> + Send>,
        > + Send
        + Sync,
>;

/// Exécute une commande sur la session d'un onglet ; rend sortie et code. Le
/// second argument est le drapeau d'annulation de la copie directe (voir
/// `run_avec_agent`) : `None` quand la commande n'est pas interruptible.
pub type Executeur = std::sync::Arc<
    dyn Fn(
            String,
            Option<avash::sftp::Annulation>,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<(String, u32), String>> + Send>,
        > + Send
        + Sync,
>;

pub struct SessionHandle {
    /// Identité unique de cette session (voir `SESSION_EPOCH`).
    pub epoch: u64,
    /// Clavier du front → canal SSH
    pub input: Sender<Vec<u8>>,
    /// Resize du front → `window_change` SSH
    pub resize: Sender<(u32, u32)>,
    /// Sous-système SFTP ouvert à la demande, par onglet, sur un canal de la
    /// session du terminal, jamais une seconde connexion.
    pub sftp: Mutex<Option<std::sync::Arc<SftpHandle>>>,
    /// Ouvre ce canal SFTP sur la session vivante.
    pub ouvrir_sftp: OuvreurSftp,
    /// Exécute une commande sur la session vivante, agent SSH redirigé.
    pub executer: Executeur,
    /// Libellé affiché : l'alias, ou `user@hote` pour une saisie directe.
    pub label: String,
    /// Où cette session est connectée, pour qu'un autre hôte puisse la
    /// joindre (copie directe) : adresse, port, utilisateur.
    pub cible: (String, u16, String),
    /// Quelle machine c'est, rebonds et alias de clé compris : `cible` seule
    /// confond deux serveurs de même adresse derrière deux bastions.
    pub machine: Machine,
    /// Enregistrement asciicast en cours, partagé avec le pump qui y écrit
    /// chaque sortie. `None` hors enregistrement.
    pub enregistreur: Enregistrement,
    /// Ce que la poignée de main SSH a établi (clé d'hôte, algorithmes,
    /// authentification), relevé à l'ouverture pour la barre d'état de
    /// l'onglet. `None` pour une console série, qui n'a rien de tout cela.
    pub securite: Option<avash::ssh::SecuriteSession>,
    /// Le journal de session chiffré, toujours actif,
    /// partagé avec le relais qui y note la sortie. `None` dedans quand
    /// l'onglet n'enregistre pas (échec signalé par `journal-etat`).
    pub journal: JournalOnglet,
    /// Pourquoi la connexion est tombée, dit au front avec `pty-closed`.
    /// Jamais remplie pour un port série.
    pub coupure: avash::ssh::CoupurePartagee,
    /// Tombe avec cette poignée : ce qui attend le serveur sous le verrou de la
    /// session lâche prise, et la déconnexion passe (voir [`onglet_ferme`]).
    pub vie: tokio::sync::watch::Sender<()>,
}

/// Se résout quand l'onglet n'est plus.
async fn onglet_ferme(mut vie: tokio::sync::watch::Receiver<()>) {
    while vie.changed().await.is_ok() {}
}

/// L'enregistreur d'un onglet, tenu par le pump et par les commandes.
pub type Enregistrement = std::sync::Arc<Mutex<Option<avash::enregistrement::Enregistreur>>>;

/// Où et comment se connecter.
///
/// Deux origines possibles : un alias de `~/.ssh/config`, ou une saisie
/// directe (adresse, utilisateur, mot de passe ou clé). Les deux chemins
/// produisent le même Target, donc la suite du code ne les distingue pas.
#[derive(Clone)]
pub struct Target {
    pub addr: String,
    pub port: u16,
    pub user: String,
    pub key_path: Option<std::path::PathBuf>,
    /// ⚠️ En mémoire vive uniquement, le temps de la connexion : la cible
    /// n'est pas conservée une fois la session établie. Jamais écrit sur
    /// disque, jamais renvoyé au front, jamais journalisé. Effacé à la
    /// libération : une `String` ordinaire laisserait ses octets dans le tas,
    /// donc dans un vidage mémoire.
    pub password: Option<Zeroizing<String>>,
    /// Libellé affiché : l'alias, ou `user@hote` pour une saisie directe.
    pub label: String,
    /// Chaîne de rebonds (`ProxyJump`), résolue depuis la config. Vide = direct.
    pub jumps: Vec<avash::ssh::Hop>,
    /// `HostKeyAlias`, `StrictHostKeyChecking`, `IdentitiesOnly` de l'hôte.
    pub regles: avash::ssh::ReglesSsh,
    /// Aucun autre hôte déclaré n'a ce compte, cette adresse et ce port (voir
    /// [`Machine::nouvelle`]).
    pub seule: bool,
}

/// `Debug` écrit à la main : un `derive` afficherait le mot de passe en clair
/// dans les traces, les messages de panique et les logs de test.
impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Target")
            .field("addr", &self.addr)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("key_path", &self.key_path)
            .field("password", &self.password.as_ref().map(|_| "<masqué>"))
            .field("label", &self.label)
            .field("jumps", &self.jumps.len())
            .field("regles", &self.regles)
            .field("seule", &self.seule)
            .finish()
    }
}

impl Target {
    /// Résout un alias déclaré dans `~/.ssh/config`.
    pub(crate) fn from_alias(alias: &str) -> Result<Self, String> {
        Self::depuis_alias(alias).map(|(t, _)| t)
    }

    /// Comme `from_alias`, et rend aussi la panne du trousseau s'il y en a eu
    /// une. Le mot de
    /// passe est alors absent, comme sans entrée, et l'interface le demandera ;
    /// mais l'appelant peut dire POURQUOI au lieu de redemander « sans raison ».
    pub(crate) fn depuis_alias(alias: &str) -> Result<(Self, Option<String>), String> {
        // `resoudre_hote_dans` (et non `find_host`) : la connexion doit appliquer
        // les valeurs par défaut d'un bloc à motif (`Host *`), comme `ssh <alias>`.
        // `find_host` reste brut pour le formulaire d'édition, qui ne doit pas
        // matérialiser les valeurs héritées dans le bloc littéral. La
        // configuration, `Include` compris, est lue UNE fois pour la cible et
        // ses rebonds.
        let conf = avash::configuration_resolue().map_err(|e| format!("{e:#}"))?;
        let host = avash::resoudre_hote_dans(&conf, alias)
            .ok_or_else(|| format!("Hôte introuvable : {alias}"))?;
        // Un ProxyCommand désigne une route qu'Avash ne prend pas : refuser,
        // plutôt que joindre `HostName` en direct par une autre route.
        if let Some(refus) = avash::route_refusee(&conf, alias) {
            return Err(refus);
        }
        let (addr, port, user) = cible_de(&host);
        // Mot de passe déjà mémorisé ? Le trousseau evite de le redemander.
        // Une absence n'est pas une erreur : l'interface fera la saisie.
        let regles = avash::regles_dans(&conf, &host.alias);
        let nom = regles.nom_de_cle.as_deref();
        let (password, panne) = match charger_sous(&conf, nom, &user, &addr, port) {
            Ok(p) => (p, None),
            Err(e) => (None, Some(e)),
        };
        let key_path = regles.cles_declarees.first().cloned();
        let mut jumps = avash::rebonds_dans(&conf, host.proxy_jump.as_deref(), key_path.as_ref())?;
        // Un rebond à mot de passe prend le sien, mémorisé en ouvrant une session
        // sur lui. Une panne du trousseau est déjà dite pour la cible.
        for r in &mut jumps {
            let nom = r.auth.regles.nom_de_cle.as_deref();
            r.auth.password = charger_sous(&conf, nom, &r.auth.user, &r.addr, r.port)
                .ok()
                .flatten();
        }
        let seule = ancien_compte(&conf, &user, &addr, port, &[]).is_some();
        let t = Self {
            seule,
            port,
            user,
            key_path,
            password,
            label: host.alias.clone(),
            addr,
            jumps,
            regles,
        };
        Ok((t, panne))
    }

    /// L'identifiant de trousseau d'un alias (`user@hôte:port`), résolu comme
    /// `from_alias` mais SANS lire le trousseau : supprimer ou modifier un hôte
    /// n'a besoin que de la clé, et une lecture peut ouvrir la boîte de
    /// déverrouillage du portefeuille pour rien.
    pub(crate) fn identifiant(conf: &str, alias: &str) -> Option<String> {
        let host = avash::resoudre_hote_dans(conf, alias)?;
        Some(compte_de(conf, &host))
    }

    /// Connexion saisie à la main, sans passer par `~/.ssh/config`.
    pub(crate) fn manual(
        addr: String,
        port: Option<u16>,
        user: String,
        password: Option<String>,
        key_path: Option<String>,
    ) -> Result<Self, String> {
        let addr = addr.trim().to_string();
        if addr.is_empty() {
            return Err("L'adresse du serveur est vide.".into());
        }
        let user = user.trim().to_string();
        if user.is_empty() {
            return Err("Le nom d'utilisateur est vide.".into());
        }
        let key_path = key_path
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
            .map(|k| avash::developper_tilde(&k));
        // Une clé inexistante donnerait une erreur d'authentification obscure ;
        // autant le dire tout de suite et nommer le chemin fautif.
        if let Some(k) = &key_path {
            if !k.exists() {
                return Err(format!("Clé introuvable : {}", k.display()));
            }
        }
        let password = password.filter(|p| !p.is_empty()).map(Zeroizing::new);
        if password.is_none() && key_path.is_none() {
            return Err("Renseignez un mot de passe ou une clé privée.".into());
        }
        let port = port.unwrap_or(22);
        Ok(Self {
            label: format!("{user}@{addr}"),
            addr,
            port,
            user,
            key_path,
            password,
            jumps: Vec::new(),
            regles: avash::ssh::ReglesSsh::default(),
            seule: false,
        })
    }

    /// Applique un mot de passe saisi, sans effacer celui du trousseau.
    ///
    /// Une saisie absente (cas normal d'un hôte déjà connu) ne remplace pas le
    /// mot de passe mémorisé par `None`.
    pub(crate) fn override_password(&mut self, typed: Option<String>) {
        if let Some(p) = typed.filter(|p| !p.is_empty()) {
            self.password = Some(Zeroizing::new(p));
        }
    }

    /// La machine que cette cible désigne.
    pub(crate) fn machine(&self) -> Machine {
        Machine::nouvelle(
            &self.user,
            &self.addr,
            self.port,
            self.regles.nom_de_cle.as_deref(),
            &self.jumps,
            self.seule,
        )
    }

    pub(crate) fn auth(&self) -> avash::ssh::ClientAuth {
        avash::ssh::ClientAuth {
            user: self.user.clone(),
            key_path: self.key_path.clone(),
            password: self.password.clone(),
            regles: self.regles.clone(),
        }
    }
}

/// L'identifiant de trousseau d'un hôte résolu. Un `HostKeyAlias` y entre : c'est
/// le moyen usuel de distinguer deux machines de même adresse privée derrière
/// deux bastions, et le mot de passe de l'une ne doit pas partir à l'autre.
pub(crate) fn compte_de(conf: &str, host: &SshHost) -> String {
    let (addr, port, user) = cible_de(host);
    let regles = avash::regles_dans(conf, &host.alias);
    compte_sous(regles.nom_de_cle.as_deref(), &user, &addr, port)
}

/// Le mot de passe d'une machine. Celui qu'une version précédente rangeait sans
/// le `HostKeyAlias` sert encore, si aucun autre hôte n'a la même adresse.
fn charger_sous(
    conf: &str,
    nom_de_cle: Option<&str>,
    user: &str,
    addr: &str,
    port: u16,
) -> Result<Option<zeroize::Zeroizing<String>>, String> {
    let lire = |compte: String| avash::secrets::charger(&compte).map_err(|e| format!("{e:#}"));
    let lu = lire(compte_sous(nom_de_cle, user, addr, port))?;
    if lu.is_some() || nom_de_cle.is_none() {
        return Ok(lu);
    }
    ancien_compte(conf, user, addr, port, &[]).map_or(Ok(None), lire)
}

/// Le compte d'avant le `HostKeyAlias`, quand un hôte au plus répond à cette
/// adresse, ce port et ce compte : partagé, on ne sait pas à qui il est. Les hôtes
/// qui `partent` ensemble ne comptent que pour un.
pub(crate) fn ancien_compte(
    conf: &str,
    user: &str,
    addr: &str,
    port: u16,
    partent: &[String],
) -> Option<String> {
    let au_plus = usize::from(partent.is_empty());
    let memes = avash::hotes_resolus(conf)
        .iter()
        .filter(|h| !partent.contains(&h.alias))
        .map(cible_de)
        .filter(|(a, p, u)| (a.as_str(), *p, u.as_str()) == (addr, port, user))
        .count();
    (memes <= au_plus).then(|| avash::secrets::account_id(user, addr, port))
}

/// Les comptes du trousseau à oublier avec cet hôte : le sien, et celui d'avant
/// le `HostKeyAlias`. `partent` : les hôtes supprimés avec lui.
pub(crate) fn comptes_a_oublier(conf: &str, alias: &str, partent: &[String]) -> Vec<String> {
    let Some(host) = avash::resoudre_hote_dans(conf, alias) else {
        return Vec::new();
    };
    let (addr, port, user) = cible_de(&host);
    let mut comptes = vec![compte_de(conf, &host)];
    comptes.extend(ancien_compte(conf, &user, &addr, port, partent));
    comptes.dedup();
    comptes
}

fn compte_sous(nom_de_cle: Option<&str>, user: &str, addr: &str, port: u16) -> String {
    match nom_de_cle {
        Some(nom) => avash::secrets::account_id(user, &format!("{nom}/{addr}"), port),
        None => avash::secrets::account_id(user, addr, port),
    }
}

/// Adresse, port et utilisateur effectifs d'un hôte résolu : le nom d'hôte
/// sinon l'alias, le port 22 par défaut, l'utilisateur courant faute de `User`.
/// Une seule définition pour la connexion et pour l'identifiant du trousseau :
/// deux lectures divergentes casseraient « mémoriser » (hôte sans `User`).
pub(crate) fn cible_de(h: &SshHost) -> (String, u16, String) {
    (
        h.hostname.clone().unwrap_or_else(|| h.alias.clone()),
        h.port.unwrap_or(22),
        h.user.clone().unwrap_or_else(avash::ssh::current_username),
    )
}

pub(crate) fn find_host(alias: &str) -> Result<SshHost, String> {
    parse_ssh_config()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|h| h.alias == alias)
        .ok_or_else(|| format!("Hôte introuvable : {alias}"))
}

/// Liste les hôtes de ~/.ssh/config, avec les réglages qu'emploiera la
/// connexion : ceux du bloc, puis du dossier et des motifs. `host_get` rend les
/// seules valeurs propres à l'hôte, pour sa fiche.
///
/// Hors du fil principal : sur un disque lent ou distant, la lecture de la
/// configuration et de ses `Include` gèlerait la fenêtre au démarrage.
#[tauri::command(async)]
pub fn list_hosts() -> Result<Vec<SshHost>, String> {
    avash::configuration_resolue()
        .map(|c| avash::hotes_resolus(&c))
        .map_err(|e| e.to_string())
}

/// Ce que l'interface signale sous la liste des hôtes : les dispositions de
/// `~/.ssh/config` (`Include` résolus) qu'Avash ne lit pas comme `ssh`.
// Des constats indépendants, un drapeau chacun, que la page lit par leur nom.
#[allow(clippy::struct_excessive_bools)]
#[derive(serde::Serialize, Default, Debug, PartialEq, Eq)]
pub struct AvertissementsConfig {
    /// Un bloc `Match`, dont Avash n'applique pas les directives.
    pub blocs_match: bool,
    /// Un `Include` écrit sous un bloc `Host` déclare des hôtes, que `ssh`
    /// ignore et qu'Avash lit.
    pub include_sous_un_hote: bool,
    /// Directives de la configuration qu'Avash n'applique pas.
    pub directives_ignorees: Vec<&'static str>,
    /// Fichiers inclus qu'Avash n'a pas pu lire : une route peut s'y trouver.
    pub inclus_illisibles: Vec<String>,
    /// Un fichier commence par une marque d'ordre : `ssh` refuse le tout.
    pub marque_d_ordre: bool,
    /// Les `Port` écrits en lettres, qu'Avash ne traduit pas en numéro.
    pub ports_en_lettres: Vec<String>,
    /// La configuration commune du poste impose un réglage qu'Avash ne lit pas.
    pub configuration_commune: bool,
}

/// Les avertissements de `~/.ssh/config`. Une configuration illisible n'en
/// donne aucun : `list_hosts` dit déjà l'erreur.
#[tauri::command(async)]
#[must_use]
pub fn config_ssh_avertissements() -> AvertissementsConfig {
    avash::configuration_resolue().map_or_else(
        |_| AvertissementsConfig::default(),
        |c| AvertissementsConfig {
            blocs_match: avash::contient_match(&c),
            include_sous_un_hote: avash::contient_include_sous_un_hote(&c),
            directives_ignorees: avash::directives_ignorees(&c),
            inclus_illisibles: avash::inclus_illisibles(&c),
            marque_d_ordre: avash::contient_marque_d_ordre(&c),
            ports_en_lettres: avash::ports_incompris(&c),
            configuration_commune: avash::configuration_commune_imposee(),
        },
    )
}

/// Exécution one-shot (écho de test / commandes rapides).
#[tauri::command]
pub async fn run_command(alias: String, command: String) -> Result<String, String> {
    let target = super::bloquant(move || Target::from_alias(&alias)).await?;
    let mut session =
        AvashSession::connect_via(&target.jumps, &target.addr, target.port, &target.auth())
            .await
            .map_err(|e| e.to_string())?;
    let resultat = session
        .run_detaille(&command)
        .await
        .map_err(|e| e.to_string())?;
    session.disconnect().await.map_err(|e| e.to_string())?;
    // Une sortie tronquée le dit, et un code inconnu aussi.
    let mention = if resultat.tronquee {
        format!("\n{}", avash::ssh::Sortie::MENTION_TRONQUEE)
    } else {
        String::new()
    };
    let code = resultat.code.map_or_else(
        || "code de sortie inconnu".to_owned(),
        |c| format!("exit {c}"),
    );
    Ok(format!("{}{mention}\n[{code}]", resultat.texte))
}

/// Décodeur UTF-8 incrémental pour la sortie d'un PTY.
///
/// Le flux arrive par blocs arbitraires : un caractère multi-octets (accent,
/// caractère de tableau, emoji) peut tomber à cheval sur deux blocs.
/// `String::from_utf8_lossy` appliquée bloc par bloc le remplacerait par un
/// U+FFFD. On conserve donc la fin incomplète pour la recoller au bloc suivant.
#[derive(Default)]
pub struct Utf8Stream {
    pub(crate) carry: Vec<u8>,
}

impl Utf8Stream {
    /// Consomme un bloc et rend le texte décodable maintenant.
    ///
    /// Tout le tampon est parcouru, chaque séquence invalide devient U+FFFD au
    /// fil de l'eau, et `carry` ne garde qu'une séquence multi-octets TRONQUÉE
    /// en fin de bloc (au plus 3 octets). Différer davantage ferait gonfler
    /// `carry` sans borne sur un flux binaire (coût O(n²)).
    pub fn push(&mut self, chunk: &[u8]) -> String {
        // Chemin rapide : sans reliquat
        // et sur un bloc valide, cas de presque tous les blocs, on décode
        // directement, sans recopier le bloc dans `carry`.
        if self.carry.is_empty() {
            if let Ok(s) = std::str::from_utf8(chunk) {
                return s.to_owned();
            }
        }
        self.carry.extend_from_slice(chunk);
        let mut out = String::new();
        let mut consumed = 0; // octets de `carry` déjà traités
        loop {
            let (valid, error_len) = match std::str::from_utf8(&self.carry[consumed..]) {
                Ok(s) => {
                    out.push_str(s);
                    self.carry.clear();
                    return out;
                }
                // `Utf8Error` ne retient pas le tampon : on en sort les indices,
                // ce qui libère l'emprunt avant de muter `carry`.
                Err(e) => (e.valid_up_to(), e.error_len()),
            };
            if let Ok(s) = std::str::from_utf8(&self.carry[consumed..consumed + valid]) {
                out.push_str(s);
            }
            let Some(len) = error_len else {
                // Séquence tronquée en toute fin : on ne garde qu'elle.
                self.carry.drain(..consumed + valid);
                return out;
            };
            // Octet(s) réellement invalide(s) au milieu du bloc : un U+FFFD, et
            // on poursuit le décodage du reste dans le même appel.
            out.push('\u{FFFD}');
            consumed += valid + len;
        }
    }
}

/// Cet id d'onglet porte-t-il désormais une session plus récente que `epoch` ?
///
/// Le front renumérote ses onglets à chaque rechargement de fenêtre : un id
/// peut donc être réattribué alors que l'ancienne session vit encore ; fermer
/// alors l'ancienne fermerait le nouvel onglet.
///
/// `clore_session` fait ce test SOUS le même verrou que le retrait. Cette
/// fonction ne sert qu'aux tests, qui vérifient l'invariant d'éviction à part.
#[cfg(test)]
pub(crate) fn is_superseded<R: tauri::Runtime>(app: &AppHandle<R>, sid: u64, epoch: u64) -> bool {
    use tauri::Manager as _;
    app.state::<SessionStore>()
        .inner
        .verrou()
        .get(&sid)
        .is_some_and(|h| h.epoch != epoch)
}

/// Sonde le système distant et émet `host-os` (le front affiche son logo).
/// Un canal exec à part, borné dans le temps ; la sortie du PTY s'accumule
/// dans son propre canal pendant ce temps, rien n'est perdu.
///
/// La session est tenue le temps de la sonde : une ouverture de panneau SFTP
/// demandée pendant ces quelques centaines de millisecondes attend son tour.
///
/// Le délai est passé À `run_borne`, non posé par-dessus avec un `timeout` :
/// un `timeout` externe laisserait le canal ouvert à l'échéance, et un serveur
/// lent continuerait d'inonder la session de l'onglet. En bornant à
/// l'intérieur, `run_borne` ferme le canal avant de rendre, ce qui
/// coupe le flux ; le verrou de session reste pris DANS la fonction bornée, il
/// est donc bien relâché à l'échéance.
async fn probe_and_emit_os<R: tauri::Runtime>(
    app: AppHandle<R>,
    sid: u64,
    label: String,
    session: SessionPartagee,
) {
    let probe = session
        .lock()
        .await
        .run_borne(
            avash::osinfo::PROBE_COMMAND,
            std::time::Duration::from_secs(4),
        )
        .await;
    match probe {
        Ok((out, _)) => {
            if let Some(os) = avash::osinfo::parse_probe_output(&out) {
                emettre(
                    &app,
                    "host-os",
                    serde_json::json!({ "id": sid, "label": label, "os": os }),
                );
            }
        }
        // Sans logo, rien ne dit pourquoi : le journal le garde.
        Err(e) => tracing::info!(
            onglet = sid,
            "sonde du système distant sans réponse : {e:#}"
        ),
    }
}

/// Émet un événement vers le front ; un refus est journalisé au lieu d'être
/// avalé : un `let _ = app.emit(..)` perdrait en silence une sortie de
/// terminal ou une fermeture d'onglet.
pub(crate) fn emettre<R: tauri::Runtime, S: serde::Serialize + Clone>(
    app: &AppHandle<R>,
    evenement: &str,
    charge: S,
) {
    if let Err(e) = app.emit(evenement, charge) {
        tracing::warn!("événement « {evenement} » non émis : {e}");
    }
}

/// Annonce la fin d'une session et la retire du magasin, pour que « envoyer à
/// toutes les sessions » ne propose pas un serveur déjà déconnecté.
///
/// Rien n'est fait si cet identifiant porte déjà une session plus récente : on
/// fermerait le nouvel onglet. Le test d'époque et le retrait tiennent le même
/// verrou : séparés, `enregistrer_session` pourrait insérer entre les deux une
/// session plus récente, qui serait retirée à la place de l'ancienne.
pub(crate) fn clore_session<R: tauri::Runtime>(app: &AppHandle<R>, sid: u64, epoch: u64) {
    clore_session_avec(app, sid, epoch, true);
}

/// `clore_session`, avec ou sans finalisation de l'enregistrement : pendant le
/// déroulement d'une panique (garde `FinDeSession`), écrire dans le fichier
/// pourrait paniquer une seconde fois, ce qui interrompt le processus entier.
fn clore_session_avec<R: tauri::Runtime>(
    app: &AppHandle<R>,
    sid: u64,
    epoch: u64,
    finaliser: bool,
) {
    use tauri::Manager as _;
    let store = app.state::<SessionStore>();
    let retire = {
        let mut inner = store.inner.verrou();
        // Cet id porte-t-il déjà une session plus récente ? Si oui, on la laisse.
        if inner.get(&sid).is_some_and(|h| h.epoch != epoch) {
            return;
        }
        inner.remove(&sid)
    };
    // La poignée retirée est finalisée puis lâchée HORS du verrou (comme
    // `enregistrer_session`) : son `Drop` ferme des canaux et pourrait
    // retoucher le magasin. On n'annonce `pty-closed` que si l'on a réellement
    // retiré quelque chose : sinon on fermerait un onglet qu'on n'a pas fermé.
    if let Some(h) = retire {
        if finaliser {
            finaliser_enregistrement(app, sid, &h.enregistreur);
        }
        let mut charge = serde_json::json!({ "id": sid });
        if let Some(coupure) = h.coupure.verrou().take() {
            charge["coupure"] = serde_json::json!(coupure);
        }
        emettre(app, "pty-closed", charge);
    }
}

/// Garde de fin de session, posée en tête de la tâche du relais.
///
/// tokio avale la panique d'une tâche détachée : sans cette garde, une panique
/// du relais laisserait la poignée dans le magasin (onglet « connecté » sans
/// session). Le `Drop` s'exécute aussi pendant le déroulement de pile : la
/// fermeture part quel que soit le chemin de sortie.
struct FinDeSession<R: tauri::Runtime> {
    app: AppHandle<R>,
    sid: u64,
    epoch: u64,
    /// Le journal de la session, clos lui aussi quel que soit le chemin de
    /// sortie : sans cela, une panique du relais laisserait le fichier sans
    /// `end` (relu « tronqué ») et le fil du journal le scellerait encore.
    journal: JournalOnglet,
    active: bool,
}

impl<R: tauri::Runtime> Drop for FinDeSession<R> {
    fn drop(&mut self) {
        if self.active {
            let panique = std::thread::panicking();
            if panique {
                tracing::error!(
                    onglet = self.sid,
                    "le relais de l'onglet a paniqué : onglet fermé"
                );
            }
            // Sans entrée-sortie ici : le journal part au fil du journal,
            // une écriture pendant le déroulement d'une panique pourrait
            // paniquer une seconde fois.
            let raison = if panique {
                journal_session::RAISON_PANIQUE
            } else {
                journal_session::RAISON_DECONNEXION
            };
            journal_session::clore(&self.app, &self.journal, raison);
            clore_session_avec(&self.app, self.sid, self.epoch, !panique);
        }
    }
}

/// Lance la tâche qui relaie la sortie d'une session vers le front, avec à
/// côté `a_cote` (la sonde d'OS en SSH), puis ferme l'onglet et enfin attend
/// `deconnexion`. La garde `FinDeSession` ferme l'onglet même si le relais
/// panique. Commun aux sessions SSH et série.
///
/// Le journal de session est clos dès la fin du relais, avant la
/// déconnexion (qui peut attendre une copie directe des minutes durant), et
/// indépendamment du magasin : une session évincée par une plus récente sous
/// le même identifiant ne passe pas par `clore_session`, son journal doit
/// pourtant recevoir son `end`.
pub(crate) fn lancer_relais<R, A, D>(
    app: AppHandle<R>,
    sid: u64,
    epoch: u64,
    out_rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    (enregistreur, journal): (Enregistrement, JournalOnglet),
    a_cote: A,
    deconnexion: D,
) -> tokio::task::JoinHandle<()>
where
    R: tauri::Runtime,
    A: std::future::Future<Output = ()> + Send + 'static,
    D: std::future::Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        let mut garde = FinDeSession {
            app: app.clone(),
            sid,
            epoch,
            journal: journal.clone(),
            active: true,
        };
        tokio::join!(
            a_cote,
            relayer_sortie(&app, sid, out_rx, enregistreur, journal.clone())
        );
        journal_session::clore(&app, &journal, journal_session::RAISON_DECONNEXION);
        // Fin normale : `fermer_onglet_apres_pump` ferme l'onglet AVANT la
        // déconnexion ; la garde n'a plus rien à faire.
        garde.active = false;
        fermer_onglet_apres_pump(&app, sid, epoch, deconnexion).await;
    })
}

/// Ferme l'onglet une fois le pump terminé : retrait du magasin et `pty-closed`
/// d'abord, envoi du paquet SSH `disconnect` ensuite.
///
/// Dans l'ordre inverse, une copie directe (scp) en cours, qui tient le
/// verrou asynchrone de la session (voir `executeur`), retarderait la
/// fermeture de plusieurs minutes. `clore_session` ne touche que le verrou
/// synchrone du magasin : l'onglet se ferme tout de suite, la copie va
/// jusqu'à son terme, puis le `disconnect` part.
pub(crate) async fn fermer_onglet_apres_pump<R: tauri::Runtime>(
    app: &AppHandle<R>,
    sid: u64,
    epoch: u64,
    deconnexion: impl std::future::Future<Output = ()>,
) {
    clore_session(app, sid, epoch);
    deconnexion.await;
}

/// Ferme proprement l'enregistrement d'un onglet qu'on quitte, et signale au
/// front si le fichier est resté incomplet.
///
/// Le `Drop` d'un `BufWriter` avale l'erreur de vidage : on appelle
/// `arreter()` explicitement pour la récupérer.
pub(crate) fn finaliser_enregistrement<R: tauri::Runtime>(
    app: &AppHandle<R>,
    sid: u64,
    enregistreur: &Enregistrement,
) {
    let pris = enregistreur.verrou().take();
    if let Some(e) = pris {
        let chemin = e.chemin().display().to_string();
        if let Err(err) = e.arreter() {
            signaler_echec_enregistrement(app, sid, chemin, format!("{err:#}"));
        }
    }
}

/// Enregistre la session, ou signale qu'on l'a annulée entre-temps.
///
/// Le test d'annulation et l'insertion se font **sous le même verrou**.
/// Séparés, un `pty_close` glissé entre les deux laisserait une session SSH
/// établie sans onglet, toujours listée par `open_sessions`. `pty_close` prend
/// les verrous dans le même ordre.
#[cfg(test)]
pub(crate) fn enregistrer_session(
    state: &tauri::State<'_, SessionStore>,
    id: u64,
    handle: SessionHandle,
) -> Result<(), String> {
    enregistrer_session_de_la_page(state, id, page_courante(state), handle)
}

/// La génération de page en cours (voir `SessionStore::page`), à relever au
/// départ d'une connexion.
pub(crate) fn page_courante(state: &SessionStore) -> u64 {
    state.page.load(Ordering::Acquire)
}

/// Inscrit une ouverture dès qu'elle est demandée : la lecture du trousseau peut
/// attendre longtemps un portefeuille à déverrouiller, et un onglet fermé pendant
/// ce temps doit l'annuler comme pendant la connexion. Rend la génération de la
/// page qui la demande.
pub(crate) fn inscrire_ouverture(state: &SessionStore, id: u64) -> u64 {
    // Sous le verrou que `purger_la_page` tient : la page ne change pas ici.
    let _inner = state.inner.verrou();
    state.en_cours.verrou().insert(id);
    page_courante(state)
}

/// Retire une ouverture qui n'aboutira pas, et l'annulation qui la visait : un
/// onglet qui hériterait de cet identifiant se verrait répondre « annulée ». Page
/// rechargée entre-temps, l'un et l'autre décrivent déjà la nouvelle.
fn abandonner_ouverture(state: &SessionStore, id: u64, page: u64) {
    let _inner = state.inner.verrou();
    if page_courante(state) == page {
        state.en_cours.verrou().remove(&id);
        state.annules.verrou().remove(&id);
    }
}

/// L'onglet a-t-il été fermé, ou la page rechargée, depuis l'inscription ?
fn ouverture_annulee(state: &SessionStore, id: u64, page: u64) -> bool {
    let _inner = state.inner.verrou();
    page_courante(state) != page || state.annules.verrou().contains(&id)
}

/// `enregistrer_session` pour une connexion partie sous la génération `page`.
///
/// Si la page a été rechargée entre-temps, la session est refusée comme une
/// annulation : aucun onglet ne l'attend plus, et son identifiant appartient
/// désormais à la nouvelle page. Le test se fait sous le verrou du magasin,
/// que `purger_la_page` tient aussi pour avancer la génération : une session
/// ne peut pas s'insérer entre la purge et le changement de génération.
/// `en_cours` et `annules` ne sont pas touchés dans ce cas : la purge les a
/// vidés, et ce qu'ils contiennent désormais appartient à la nouvelle page.
pub(crate) fn enregistrer_session_de_la_page(
    state: &SessionStore,
    id: u64,
    page: u64,
    handle: SessionHandle,
) -> Result<(), String> {
    let evicted = {
        let mut inner = state.inner.verrou();
        if page_courante(state) != page {
            return Err(CONNEXION_ANNULEE.to_owned());
        }
        state.en_cours.verrou().remove(&id);
        if state.annules.verrou().remove(&id) {
            return Err(CONNEXION_ANNULEE.to_owned());
        }
        inner.insert(id, handle)
    };
    // L'évincé est libéré hors du verrou : le lâcher ferme ses canaux et
    // termine son pump.
    drop(evicted);
    Ok(())
}

/// Établit la session SSH et son canal PTY. Extrait d'`open_on_target` pour que
/// tous ses chemins d'échec passent par un seul point de nettoyage.
async fn etablir(
    target: &Target,
    cols: u32,
    rows: u32,
) -> Result<(AvashSession, avash::ssh::PtyChannel), String> {
    // `{e:#}` et non `to_string()` : un `anyhow::Error` n'affiche par `Display`
    // que son contexte externe. Or `connect_via` enrobe l'échec d'un rebond
    // d'un « Rebond hôte:port », ce qui enterre les marqueurs
    // `[AVASH_HOST_KEY_CHANGED]` / `[AVASH_PASSWORD_REQUIRED]` / `[AVASH_PASSWORD_REFUSED]` posés par la
    // couche SSH, que l'interface repère par inclusion. Le format alterné
    // déroule toute la chaîne, marqueur compris.
    let mut session =
        AvashSession::connect_via(&target.jumps, &target.addr, target.port, &target.auth())
            .await
            .map_err(|e| format!("{e:#}"))?;
    let pty = session
        .open_pty(cols, rows, "xterm-256color")
        .await
        .map_err(|e| format!("{e:#}"))?;
    Ok((session, pty))
}

/// La session SSH d'un onglet, partagée entre le pump du terminal, qui la
/// garde vivante et la ferme à la fin, et le panneau SFTP, qui y ouvre son
/// canal. Un verrou asynchrone : le relais des octets ne le tient jamais.
/// Ouvrir un canal ou lancer la sonde d'OS ne le tient qu'un instant ; une
/// commande à agent redirigé (copie directe) le tient en revanche toute sa
/// durée, ce qui sérialise ces commandes (voir `executeur`). La fermeture de
/// l'onglet, elle, ne passe jamais par ce verrou (voir
/// `fermer_onglet_apres_pump`).
pub(crate) type SessionPartagee = std::sync::Arc<tokio::sync::Mutex<AvashSession>>;

/// Le canal SFTP de l'onglet s'ouvrira sur cette session-là. Un serveur qui tarde
/// à l'ouvrir ne retient pas la fermeture de l'onglet.
pub(crate) fn ouvreur_sftp(
    session: &SessionPartagee,
    vie: tokio::sync::watch::Receiver<()>,
) -> OuvreurSftp {
    let session = session.clone();
    std::sync::Arc::new(move || {
        let (session, vie) = (session.clone(), vie.clone());
        Box::pin(async move {
            let ouverture = async {
                let mut garde = session.lock().await;
                SftpHandle::open_on(&mut garde)
                    .await
                    .map_err(|e| format!("{e:#}"))
            };
            tokio::select! {
                issue = ouverture => issue,
                () = onglet_ferme(vie) => {
                    Err("L'onglet s'est fermé avant l'ouverture de SFTP.".to_owned())
                }
            }
        })
    })
}

/// Exécute une commande sur la session de l'onglet, avec l'agent SSH du
/// poste redirigé le temps de la commande (copie directe d'un hôte à un
/// autre).
///
/// Le verrou de la session est tenu pendant TOUTE la commande, à dessein :
/// `agent_redirige` est un booléen partagé que la garde de `run_avec_agent`
/// remet à faux en sortant, et deux commandes concurrentes se couperaient
/// l'agent. La fermeture de l'onglet n'attend pas ce verrou (voir
/// `fermer_onglet_apres_pump`).
///
/// `accord` : les accords de prêt de l'agent et le nom de la machine de cette
/// session. Sans accord donné pour lui dans la boîte native
/// (`pret_agent::ssh_accord_pret_agent`), la commande est refusée avant
/// toute redirection, quoi que la page ait demandé.
pub(crate) fn executeur(
    session: &SessionPartagee,
    accord: Option<(crate::pret_agent::AccordsAgent, String)>,
) -> Executeur {
    let session = session.clone();
    std::sync::Arc::new(move |commande: String, annulation| {
        let session = session.clone();
        let accorde = accord.as_ref().is_some_and(|(a, cle)| a.accorde(cle));
        Box::pin(async move {
            if !accorde {
                return Err(crate::pret_agent::REFUS.to_owned());
            }
            // Une autre copie peut tenir la session longtemps : « Annuler » agit
            // aussi sur celle qui attend son tour.
            let garde = tokio::select! {
                g = session.lock() => g,
                () = avash::ssh::attendre_leve(annulation.as_ref()) => {
                    return Err(avash::sftp::ANNULE.to_owned());
                }
            };
            garde
                .run_avec_agent(&commande, annulation.as_ref())
                .await
                .map_err(|e| format!("{e:#}"))
        })
    })
}

/// Nombre de messages `pty-output` émis et non encore accusés par le front,
/// au-delà duquel le relais cesse de lire sa source.
const EN_VOL_MAX: u64 = 4;

/// Sans accusé pendant ce délai, le relais reprend quand même : un front qui
/// n'accuse jamais (écouteur perdu, page défaillante) retombe à un débit
/// plancher au lieu de geler l'onglet.
const FILET: std::time::Duration = std::time::Duration::from_millis(250);

/// Fenêtre de regroupement de la sortie : au plus un message par fenêtre.
const COALESCE: std::time::Duration = std::time::Duration::from_millis(8);

/// Au-delà de ce volume en attente, on émet sans attendre la fenêtre. C'est
/// aussi le plus petit lot (voir `prochain_lot`).
pub(crate) const FLUSH_BYTES: usize = 16 * 1024;

/// Le plus grand lot : ce qu'un message emporte au plus de ce qui attend déjà, à
/// un bloc du canal près. Au-delà, le débit ne gagne presque plus rien et les
/// images de la page s'espacent.
pub(crate) const LOT_MAX: usize = 128 * 1024;

/// L'attente d'un accusé jusqu'à laquelle le lot grandit, et celle à partir de
/// laquelle il diminue. Quatre messages au plus sont en vol : elles bornent ce que
/// la page a devant elle quand une frappe arrive.
pub(crate) const ATTENTE_COURTE: std::time::Duration = std::time::Duration::from_millis(15);
pub(crate) const ATTENTE_LONGUE: std::time::Duration = std::time::Duration::from_millis(30);

/// Le lot suivant, d'après l'attente du dernier accusé (`None` : le filet a
/// joué).
///
/// Chaque message coûte un passage dans la page, quelle que soit sa taille : un
/// gros volume va plus vite en gros lots. Mais sur un front lent, ou partagé entre
/// plusieurs onglets qui défilent, un gros lot retarde l'écho des frappes et use le
/// `FILET` pour rien. Le lot double donc tant que l'accusé vient vite, diminue
/// quand il tarde, et repart du plus petit quand il manque.
pub(crate) fn prochain_lot(lot: usize, attente: Option<std::time::Duration>) -> usize {
    match attente {
        None => FLUSH_BYTES,
        Some(d) if d > ATTENTE_LONGUE => (lot / 2).max(FLUSH_BYTES),
        Some(d) if d > ATTENTE_COURTE => lot,
        Some(_) => (lot * 2).min(LOT_MAX),
    }
}

/// Les accusés de réception du front, par onglet.
///
/// Un `emit` Tauri n'a ni accusé ni borne : sous un flux continu, le relais
/// pousserait plus vite que xterm.js n'écrit, la file de la webview
/// gonflerait, et Ctrl+C mettrait des secondes à revenir.
#[derive(Default)]
pub struct Accuses {
    inner: Mutex<HashMap<u64, std::sync::Arc<Accuse>>>,
}

/// L'état d'accusé d'un relais : le plus grand `seq` accusé, et de quoi
/// réveiller le relais qui attend.
#[derive(Default)]
pub(crate) struct Accuse {
    dernier: AtomicU64,
    reveil: tokio::sync::Notify,
}

impl Accuse {
    fn dernier(&self) -> u64 {
        self.dernier.load(Ordering::Acquire)
    }
}

/// Le front a écrit le message `seq` de l'onglet `id` dans son terminal.
///
/// Synchrone à dessein : l'appel est fréquent, ne touche qu'à la mémoire, et
/// n'a pas à payer un saut de fil. Un accusé pour un onglet inconnu (fermé
/// entre-temps) est ignoré sans erreur.
#[tauri::command]
pub fn pty_ack(accuses: tauri::State<'_, Accuses>, id: u64, seq: u64) {
    let a = accuses.inner.verrou().get(&id).cloned();
    if let Some(a) = a {
        a.dernier.fetch_max(seq, Ordering::AcqRel);
        a.reveil.notify_one();
    }
}

/// Le message `pty-output` : sérialisé par emprunt, sans recopier le tampon
/// dans une `serde_json::Value` (un `json!` en ferait une copie de plus).
#[derive(Clone, serde::Serialize)]
struct SortiePty<'a> {
    id: u64,
    data: &'a str,
    seq: u64,
}

/// Prévient le front qu'un enregistrement est condamné.
fn signaler_echec_enregistrement<R: tauri::Runtime>(
    app: &AppHandle<R>,
    sid: u64,
    chemin: String,
    erreur: String,
) {
    tracing::warn!(onglet = sid, "enregistrement interrompu : {erreur}");
    emettre(
        app,
        "enregistrement-erreur",
        serde_json::json!({ "id": sid, "chemin": chemin, "erreur": erreur }),
    );
}

/// Applique `op` à l'enregistreur de l'onglet s'il y en a un ; une écriture
/// refusée (disque plein) le retire et prévient le front, qui éteint le voyant.
fn dans_l_enregistrement<R: tauri::Runtime>(
    app: &AppHandle<R>,
    sid: u64,
    enregistreur: &Enregistrement,
    op: impl FnOnce(&mut avash::enregistrement::Enregistreur) -> Result<(), String>,
) {
    let echec = {
        let mut slot = enregistreur.verrou();
        let mut echec = None;
        if let Some(e) = slot.as_mut() {
            if let Err(err) = op(e) {
                echec = Some((e.chemin().display().to_string(), err));
            }
        }
        if echec.is_some() {
            *slot = None;
        }
        echec
    };
    if let Some((chemin, erreur)) = echec {
        signaler_echec_enregistrement(app, sid, chemin, erreur);
    }
}

/// Attend que moins de `EN_VOL_MAX` messages soient sans accusé, ou que le `FILET`
/// joue, et règle le lot d'après cette attente. Rend la main aussitôt si la place
/// est libre.
async fn attendre_une_place(a: &Accuse, seq: u64, filet: &mut u64, lot: &mut usize) {
    if seq.saturating_sub(a.dernier().max(*filet)) < EN_VOL_MAX {
        return;
    }
    let debut = tokio::time::Instant::now();
    let mut accusee = true;
    while seq.saturating_sub(a.dernier().max(*filet)) >= EN_VOL_MAX {
        if tokio::time::timeout_at(debut + FILET, a.reveil.notified())
            .await
            .is_err()
        {
            // Passé le filet sans accusé : on absout les messages envoyés
            // jusqu'ici pour ne pas rester bloqué. `filet` remis à 0 laisserait
            // la condition du `while` vraie pour toujours (boucle active) sans
            // aucun accusé.
            *filet = seq;
            accusee = false;
        }
    }
    *lot = prochain_lot(*lot, accusee.then(|| debut.elapsed()));
}

/// Relaie la sortie du terminal vers le front, regroupée, vers
/// l'enregistrement s'il y en a un, et vers le journal de session.
///
/// Les blocs arrivant du canal SSH sont souvent minuscules (1, 4, 38,
/// 101 octets) et chacun coûterait un message JSON, un aller-retour IPC
/// et une écriture xterm. On les regroupe donc : au plus un message par
/// fenêtre de `COALESCE`, un gros volume partant sans attendre.
///
/// Regroupement en DÉBUT de fenêtre : un bloc qui arrive après une fenêtre
/// calme part aussitôt, sinon chaque écho de frappe paierait la fenêtre
/// entière ; ce qui suit dans la fenêtre attend son échéance et part en un
/// seul message.
///
/// Contre-pression : chaque message porte un `seq` croissant ;
/// au-delà de `EN_VOL_MAX` messages non accusés par `pty_ack`, le relais cesse
/// de lire sa source, ce qui remonte jusqu'au canal SSH, jusqu'à un accusé ou
/// jusqu'au `FILET`. Ce qui s'est accumulé pendant l'attente part ensuite d'un
/// coup, dans la limite du lot (`prochain_lot`).
pub(crate) async fn relayer_sortie<R: tauri::Runtime>(
    app2: &AppHandle<R>,
    sid: u64,
    mut out_rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    enregistreur: Enregistrement,
    journal: JournalOnglet,
) {
    use tauri::Manager as _;
    // Sans magasin d'accusés (tests, moteur factice), pas de contre-pression.
    let accuse: Option<std::sync::Arc<Accuse>> = app2.try_state::<Accuses>().map(|a| {
        let neuf = std::sync::Arc::new(Accuse::default());
        a.inner.verrou().insert(sid, neuf.clone());
        neuf
    });
    let mut decoder = Utf8Stream::default();
    let mut buffer = String::new();
    let mut derniere: Option<tokio::time::Instant> = None;
    let mut deadline: Option<tokio::time::Instant> = None;
    let mut seq: u64 = 0;
    // Messages tenus pour accusés par le filet, faute d'accusé du front.
    let mut filet: u64 = 0;
    let mut lot = FLUSH_BYTES;

    let emettre_tampon = |buffer: &mut String, seq: &mut u64| {
        *seq += 1;
        emettre(
            app2,
            "pty-output",
            SortiePty {
                id: sid,
                data: buffer,
                seq: *seq,
            },
        );
        buffer.clear();
        // L'enregistreur ne vide pas son tampon à chaque ligne ;
        // on le vide au rythme des messages du terminal.
        dans_l_enregistrement(app2, sid, &enregistreur, |e| {
            e.vider().map_err(|err| err.to_string())
        });
        // Même rythme pour le journal de session : il chiffre et écrit ce
        // qui attend, dans le cache du système (jamais de synchronisation
        // ici, voir `journal_session`).
        journal_session::vider(app2, &journal);
    };

    loop {
        if let Some(a) = &accuse {
            attendre_une_place(a, seq, &mut filet, &mut lot).await;
        }
        // Tant que le tampon attend, on borne l'attente à l'échéance :
        // sans cela un octet isolé resterait bloqué jusqu'au suivant.
        let recu = match deadline {
            Some(d) => {
                if let Ok(v) = tokio::time::timeout_at(d, out_rx.recv()).await {
                    v
                } else {
                    if !buffer.is_empty() {
                        emettre_tampon(&mut buffer, &mut seq);
                        derniere = Some(tokio::time::Instant::now());
                    }
                    deadline = None;
                    continue;
                }
            }
            None => out_rx.recv().await,
        };

        // Le bloc reçu, puis ceux qui attendent déjà, sans jamais en attendre
        // un de plus.
        let Some(mut bytes) = recu else { break };
        loop {
            let text = decoder.push(&bytes);
            // Vide : séquence UTF-8 encore incomplète.
            if !text.is_empty() {
                // L'enregistrement reçoit le texte bloc par bloc, avant le
                // regroupement.
                dans_l_enregistrement(app2, sid, &enregistreur, |e| {
                    e.sortie(&text).map_err(|err| format!("{err:#}"))
                });
                journal_session::noter_sortie(&journal, &text);
                buffer.push_str(&text);
            }
            if buffer.len() >= lot {
                break;
            }
            let Ok(suite) = out_rx.try_recv() else { break };
            bytes = suite;
        }
        if buffer.is_empty() {
            continue;
        }

        let maintenant = tokio::time::Instant::now();
        let fenetre_calme = derniere.is_none_or(|t| maintenant >= t + COALESCE);
        if buffer.len() >= FLUSH_BYTES || fenetre_calme {
            emettre_tampon(&mut buffer, &mut seq);
            derniere = Some(maintenant);
            deadline = None;
        } else if deadline.is_none() {
            deadline = derniere.map(|t| t + COALESCE);
        }
    }
    // Ne pas perdre ce qui restait au moment de la fermeture.
    if !buffer.is_empty() {
        emettre_tampon(&mut buffer, &mut seq);
    }
    if let (Some(a), Some(accuses)) = (&accuse, app2.try_state::<Accuses>()) {
        let mut inner = accuses.inner.verrou();
        if inner
            .get(&sid)
            .is_some_and(|x| std::sync::Arc::ptr_eq(x, a))
        {
            inner.remove(&sid);
        }
    }
}

/// Ouvre une session PTY et démarre le pump out → événements Tauri `pty-output`.
/// `page` : ce que [`inscrire_ouverture`] a rendu pour elle.
async fn open_on_target<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: &tauri::State<'_, SessionStore>,
    (id, page): (u64, u64),
    target: Target,
    cols: u32,
    rows: u32,
) -> Result<String, String> {
    use tauri::Manager as _;
    // La question d'une clé d'hôte changée ne vaut que pour la tentative qui
    // l'a posée (voir `cle_hote`).
    let questions = app.try_state::<crate::cle_hote::QuestionsCleHote>();
    if let Some(q) = &questions {
        q.oublier(id);
    }
    let (session, pty) = match etablir(&target, cols, rows).await {
        Ok(v) => v,
        Err(e) => {
            // Page rechargée pendant la connexion : l'identifiant est désormais à
            // la nouvelle.
            if page_courante(state) != page {
                return Err(e);
            }
            // Clé d'hôte changée : la question se retient ici, côté natif,
            // avec l'hôte que le cœur a nommé. La page ne pourra que demander
            // qu'elle soit posée (`ssh_accord_cle_changee`).
            if let Some(q) = &questions {
                q.retenir_depuis_erreur(id, &e);
            }
            abandonner_ouverture(state, id, page);
            return Err(e);
        }
    };

    let input = pty.in_tx.clone();
    let resize = pty.resize_tx.clone();
    let out_rx = pty.out_rx;
    let coupure = pty.coupure;
    let sid = id;

    // ⚠️ ENREGISTRER AVANT DE LANCER LE PUMP.
    //
    // Dès l'ouverture, le shell distant interroge le terminal (DA1, couleur de
    // fond, position du curseur) et attend les réponses avant d'afficher son
    // invite. xterm.js y répond par `pty_write`, qui cherche la session dans ce
    // store : si le pump émettait avant l'insertion, ces réponses seraient
    // perdues et le shell resterait bloqué.
    //
    // Le front renumérote ses onglets à chaque rechargement de fenêtre, alors
    // que le backend garde ses sessions : sans éviction, l'ancien pump
    // continuerait d'émettre sous le même id. Lâcher le SessionHandle ferme
    // ses canaux et termine ce pump.
    let label = target.label.clone();
    let label_for_event = label.clone();
    // L'onglet a-t-il été fermé pendant que l'on se connectait ? Si oui, on
    // n'enregistre rien : lâcher `input`/`resize` ferme les canaux, le pump
    // s'arrête et la session SSH se referme d'elle-même.
    let epoch = SESSION_EPOCH.fetch_add(1, Ordering::Relaxed);
    // Adresse, port, utilisateur : ce qu'un autre hôte doit savoir pour
    // joindre celui-ci (copie directe), sans le mot de passe.
    let cible = (target.addr.clone(), target.port, target.user.clone());
    let machine = target.machine();
    let securite = session.securite();
    let meta = journal_session::meta(
        "ssh",
        &target.addr,
        u32::from(target.port),
        Some(&target.user),
        &target.label,
        Some(securite.empreinte_cle_hote.clone()),
    );
    // La cible (mot de passe compris) n'est pas conservée : la session
    // établie suffit à tout ce qui suit, panneau SFTP inclus. Lâchée AVANT
    // l'attente du journal, qui peut durer (clés en cours de chargement).
    drop(target);
    // Le journal s'ouvre AVANT l'enregistrement de la session et le relais,
    // pour que la toute première sortie (l'invite) y soit. Il ne peut pas
    // échouer : au pire l'onglet est en alerte.
    let journal = journal_session::ouvrir_journal(&app, id, meta).await;
    // La taille demandée au serveur pour le pseudo-terminal, notée d'emblée :
    // l'export asciicast tire son en-tête du premier `resize`, et
    // un terminal jamais redimensionné n'en aurait aucun, donc un en-tête en
    // 80x24 qui ne serait pas le sien.
    journal_session::noter_redimension(&journal, cols, rows);
    let session: SessionPartagee = std::sync::Arc::new(tokio::sync::Mutex::new(session));
    let enregistreur: Enregistrement = std::sync::Arc::new(Mutex::new(None));
    let (vie, vue) = tokio::sync::watch::channel(());
    let enregistre = enregistrer_session_de_la_page(
        state,
        id,
        page,
        SessionHandle {
            securite: Some(securite),
            epoch,
            input,
            resize,
            sftp: Mutex::new(None),
            ouvrir_sftp: ouvreur_sftp(&session, vue.clone()),
            executer: executeur(
                &session,
                app.try_state::<crate::pret_agent::AccordsAgent>()
                    .map(|a| (a.inner().clone(), machine.nom().to_owned())),
            ),
            label: label.clone(),
            cible,
            machine,
            enregistreur: enregistreur.clone(),
            journal: journal.clone(),
            coupure,
            vie,
        },
    );
    if let Err(e) = enregistre {
        // Onglet fermé pendant la connexion : le journal ne garde que
        // l'ouverture, et se clôt comme tel.
        journal_session::clore(&app, &journal, journal_session::RAISON_ANNULATION);
        return Err(e);
    }

    // Pump out → event front ; la session vit dans le pump.
    //
    // La sonde d'OS tourne EN MÊME TEMPS que le relais, pas avant lui : elle
    // coûte plusieurs allers-retours (jusqu'à quatre secondes de délai de
    // garde), pendant lesquels le terminal resterait noir.
    //
    // La session distante terminée (exit, coupure, kill), on retire l'onglet
    // et on émet `pty-closed` AVANT d'envoyer le `disconnect` SSH, qui peut
    // attendre une copie directe encore en cours (voir
    // `fermer_onglet_apres_pump`). Le garde d'époque de `clore_session` évite
    // de fermer un onglet plus récent réattribué au même id.
    let sonde = {
        let sonde = probe_and_emit_os(app.clone(), sid, label_for_event, session.clone());
        async move {
            tokio::select! {
                () = sonde => {}
                () = onglet_ferme(vue) => {}
            }
        }
    };
    let deconnexion = async move {
        let _ = session.lock().await.disconnect().await;
    };
    let _pump = lancer_relais(
        app,
        sid,
        epoch,
        out_rx,
        (enregistreur, journal),
        sonde,
        deconnexion,
    );

    Ok(label)
}

/// Ouvre une session sur un hôte déclaré dans `~/.ssh/config`.
///
/// `password` sert au second essai : un hôte sans `IdentityFile` n'a aucun
/// moyen de s'authentifier, l'interface redemande alors la saisie.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn pty_open<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: tauri::State<'_, SessionStore>,
    id: u64,
    alias: String,
    password: Option<String>,
    cols: u32,
    rows: u32,
) -> Result<String, String> {
    let page = inscrire_ouverture(&state, id);
    // Le trousseau se lit hors des fils du runtime ; une panne est signalée
    // une fois par lancement.
    let lue = super::bloquant(move || Target::depuis_alias(&alias)).await;
    if ouverture_annulee(&state, id, page) {
        abandonner_ouverture(&state, id, page);
        return Err(CONNEXION_ANNULEE.to_owned());
    }
    let (mut target, panne) = lue.inspect_err(|_| abandonner_ouverture(&state, id, page))?;
    if let Some(m) = panne {
        super::signaler_trousseau_indisponible(&app, &m);
    }
    target.override_password(password);
    open_on_target(app, &state, (id, page), target, cols, rows).await
}

/// Ouvre une session sur une adresse saisie à la main, sans `~/.ssh/config`.
///
/// Le mot de passe ne sert qu'à la connexion et n'est pas conservé ensuite :
/// le panneau SFTP ouvre son canal sur la session établie. Il n'est ni écrit
/// sur disque, ni renvoyé au front, ni journalisé.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn pty_open_manual<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: tauri::State<'_, SessionStore>,
    id: u64,
    addr: String,
    port: Option<u16>,
    user: String,
    password: Option<String>,
    key_path: Option<String>,
    cols: u32,
    rows: u32,
) -> Result<String, String> {
    let target = Target::manual(addr, port, user, password, key_path)?;
    let page = inscrire_ouverture(&state, id);
    open_on_target(app, &state, (id, page), target, cols, rows).await
}

/// Écrit le clavier du front dans le canal PTY.
///
/// La frappe est notée au journal de session avant l'envoi, sous le seul
/// verrou court de l'onglet. `secret: Some(true)` : un secret qu'Avash
/// injecterait lui-même, que le journal couvrirait d'un `secret` « injected »
/// (aucun appel du front ne le pose). `None` vaut `false`.
#[tauri::command]
pub async fn pty_write(
    state: tauri::State<'_, SessionStore>,
    id: u64,
    data: String,
    secret: Option<bool>,
) -> Result<(), String> {
    let poignee = {
        let store = state.inner.verrou();
        store.get(&id).map(|h| (h.input.clone(), h.journal.clone()))
    };
    // Sans cette erreur, une frappe adressée à une session fermée serait
    // perdue et le front croirait l'avoir transmise.
    let (input, journal) = poignee.ok_or_else(|| format!("Session {id} inconnue"))?;
    journal_session::noter_entree(&journal, &data, false, secret.unwrap_or(false));
    if let Err(e) = input.send(data.into_bytes()).await {
        // Notée avant l'envoi, la frappe n'est pas arrivée : le journal le
        // dit, sinon il montrerait une saisie que le serveur n'a jamais vue.
        journal_session::noter_note(&journal, "keystrokes not delivered");
        return Err(e.to_string());
    }
    Ok(())
}

/// L'état de sécurité de la session d'un onglet, pour sa barre d'état : clé
/// d'hôte connue ou apprise à l'instant, algorithmes négociés, méthode
/// d'authentification. `None` quand l'onglet n'est pas une session SSH
/// (console série) ou n'existe plus. Rien de secret n'y figure : une empreinte
/// de clé publique et des noms d'algorithmes.
///
/// `async` : la commande prend le verrou du magasin de sessions, qu'une
/// ouverture de session peut tenir ; sur le fil principal, elle figerait la
/// fenêtre le temps de l'obtenir (garde
/// `commandes-trousseau-hors-fil-principal.sh`, que seul `./check.sh` joue).
#[tauri::command(async)]
#[must_use]
pub fn session_securite(
    state: tauri::State<'_, SessionStore>,
    id: u64,
) -> Option<avash::ssh::SecuriteSession> {
    state
        .inner
        .verrou()
        .get(&id)
        .and_then(|h| h.securite.clone())
}

/// Redimensionne le PTY (resize fenêtre / onglet) : `window_change` SSH.
#[tauri::command]
pub async fn pty_resize<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: tauri::State<'_, SessionStore>,
    id: u64,
    cols: u32,
    rows: u32,
) -> Result<(), String> {
    let poignee = {
        let store = state.inner.verrou();
        store
            .get(&id)
            .map(|h| (h.resize.clone(), h.journal.clone()))
    };
    let (resize, journal) = poignee.ok_or_else(|| format!("Session {id} inconnue"))?;
    if let Err(e) = resize.send((cols, rows)).await {
        // Le relais est déjà parti : la fermeture de l'onglet suit.
        tracing::info!(onglet = id, "redimensionnement sans destinataire : {e}");
    }
    journal_session::noter_redimension(&journal, cols, rows);
    if let Some(e) = enregistreur_de(&state, id) {
        // Même traitement que le pump : un redimensionnement écrit lui aussi
        // dans l'enregistrement, une écriture refusée doit le condamner et être
        // signalée, sinon `pty_resize` continuerait d'écrire dans un
        // enregistreur déjà mort.
        dans_l_enregistrement(&app, id, &e, |enr| {
            enr.redimension(cols, rows)
                .map_err(|err| format!("{err:#}"))
        });
    }
    Ok(())
}
