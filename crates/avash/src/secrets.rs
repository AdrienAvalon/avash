//! Stockage des mots de passe dans le trousseau du système.
//!
//! ⚠️ Pourquoi pas `~/.ssh/config` : ce fichier est en clair, et OpenSSH
//! n'a d'ailleurs aucune directive pour y mettre un mot de passe. L'y écrire
//! reviendrait à le poser en clair sur le disque.
//!
//! Le trousseau du système fait ce travail correctement, et il est déjà là :
//! `KWallet` ou GNOME Keyring sous Linux (via Secret Service), le Gestionnaire
//! d'identifiants sous Windows, le Trousseau sous macOS. Le déverrouillage,
//! le chiffrement et la révocation sont gérés par le système — pas par nous.

use anyhow::{anyhow, Result};
/// Réexporté : l'interface construit ses `ClientAuth` sans dépendre de
/// `zeroize` elle-même (audit du 12 septembre 2026, C-secrets-2).
pub use zeroize::Zeroizing;

/// Nom sous lequel Avash apparaît dans le trousseau.
const SERVICE: &str = "avash";

/// Marque de version des identifiants, en fin de chaîne.
///
/// Ticket #149 : les identifiants des versions précédentes (`user@hôte:port`,
/// et `rdp:…:port` ou `vnc:…:port` pour les bureaux distants) finissent tous
/// par `:<port>`. Un identifiant qui finit par cette marque ne peut donc être
/// confondu avec aucun d'eux, quel que soit l'utilisateur ou l'hôte. Les
/// comptes de bureau distant la portent depuis le ticket #178.
const MARQUE_V2: &str = "/v2";

/// Identifiant d'une entrée : `user@hôte:port/v2`, lisible tel quel dans
/// `KWallet` ou seahorse, ce qui permet de retrouver et révoquer à la main.
///
/// Ticket #149 (revue de `secrets.rs`, session 1) : l'ancien `user@hôte:port`
/// se décodait de plusieurs façons. L'utilisateur « a@b » sur l'hôte « c » et
/// l'utilisateur « a » sur l'hôte « b@c » partageaient l'entrée `a@b@c:22`,
/// donc un mot de passe. Les caractères `%`, `@`, `:`, `[` et `]` de
/// l'utilisateur et de l'hôte sont désormais encodés en `%XX` : le premier `@`
/// sépare l'utilisateur, le `:` suivant le port, et une adresse IPv6 littérale
/// (`2001:db8::1`, avec ou sans crochets) ne coupe plus rien. Les anciennes
/// entrées se relisent par [`charger`] quand elles ne sont pas ambiguës.
#[must_use]
pub fn account_id(user: &str, addr: &str, port: u16) -> String {
    format!("{}@{}:{port}{MARQUE_V2}", encoder(user), encoder(addr))
}

/// Encode en `%XX` les séparateurs de [`account_id`] et le `%` lui-même.
fn encoder(texte: &str) -> String {
    let mut sortie = String::with_capacity(texte.len());
    for c in texte.chars() {
        match c {
            '%' => sortie.push_str("%25"),
            '@' => sortie.push_str("%40"),
            ':' => sortie.push_str("%3A"),
            '[' => sortie.push_str("%5B"),
            ']' => sortie.push_str("%5D"),
            _ => sortie.push(c),
        }
    }
    sortie
}

/// Inverse d'[`encoder`] ; `None` sur un `%` qu'[`encoder`] n'aurait pas écrit.
fn decoder(texte: &str) -> Option<String> {
    let mut sortie = String::with_capacity(texte.len());
    let mut reste = texte;
    while let Some(i) = reste.find('%') {
        sortie.push_str(&reste[..i]);
        let code = reste.get(i + 1..i + 3)?;
        sortie.push(match code {
            "25" => '%',
            "40" => '@',
            "3A" => ':',
            "5B" => '[',
            "5D" => ']',
            _ => return None,
        });
        reste = &reste[i + 3..];
    }
    sortie.push_str(reste);
    Some(sortie)
}

/// Préfixes des comptes de bureau distant, suivis de `:` dans l'identifiant.
const PREFIXES_BUREAU: [&str; 2] = ["rdp", "vnc"];

/// Identifiant d'un compte de bureau distant : `rdp:user@hôte:port/v2` (ou
/// `vnc:…`), encodé comme [`account_id`].
///
/// Ticket #178 : l'ancien `rdp:user@hôte:port` avait le défaut de l'ancien
/// identifiant SSH (ticket #149). L'utilisateur « a@b » sur « c » et
/// l'utilisateur « a » sur « b@c » partageaient `rdp:a@b@c:3389`, donc un mot
/// de passe mémorisé, et une IPv6 littérale se confondait avec ses découpages.
/// Même remède : séparateurs encodés en `%XX`, marque `/v2` en fin. Le préfixe
/// garde son `:` nu, ce qu'aucun identifiant SSH ne peut produire (le `:` d'un
/// utilisateur y est encodé) : un compte SSH et un compte de bureau ne se
/// rencontrent pas plus qu'avant.
#[must_use]
pub(crate) fn account_id_bureau(prefixe: &str, user: &str, addr: &str, port: u16) -> String {
    format!(
        "{prefixe}:{}@{}:{port}{MARQUE_V2}",
        encoder(user),
        encoder(addr)
    )
}

/// L'identifiant qu'une version précédente aurait donné au même compte (SSH
/// ou bureau distant), s'il n'est pas ambigu.
///
/// Ticket #149 : seul un identifiant produit par [`account_id`] (relu à
/// l'identique) en a un. L'ancien `user@hôte:port` n'est rendu que si
/// l'utilisateur n'a ni `@` ni `:` et l'hôte pas de `@` : il n'a alors qu'une
/// lecture (un seul `@`, le port après le DERNIER `:`), et ne ressemble pas à
/// un compte de bureau distant (`rdp:…`, `vnc:…`). Un ancien identifiant
/// ambigu n'est jamais relu : il pourrait être le secret d'un autre compte.
///
/// Ticket #178 : même règle pour un identifiant d'[`account_id_bureau`], dont
/// l'ancienne forme est `rdp:user@hôte:port` ou `vnc:…`. Un compte RDP en
/// `utilisateur@domaine` (UPN) est donc ambigu : son mot de passe est
/// redemandé une fois plutôt que relu d'une entrée qui pourrait être celle
/// d'un autre serveur.
fn ancien_identifiant(account: &str) -> Option<String> {
    let corps = account.strip_suffix(MARQUE_V2)?;
    // Un identifiant SSH v2 ne commence jamais par `rdp:` ni `vnc:` : le `:`
    // de son utilisateur est encodé. La relecture à l'identique, plus bas,
    // le garantit de toute façon.
    let (prefixe, compte) = PREFIXES_BUREAU
        .iter()
        .find_map(|p| Some((Some(*p), corps.strip_prefix(p)?.strip_prefix(':')?)))
        .unwrap_or((None, corps));
    let (user, reste) = compte.split_once('@')?;
    let (addr, port) = reste.split_once(':')?;
    let (user, addr, port) = (decoder(user)?, decoder(addr)?, port.parse::<u16>().ok()?);
    let relu = match prefixe {
        Some(p) => account_id_bureau(p, &user, &addr, port),
        None => account_id(&user, &addr, port),
    };
    if relu != account {
        return None;
    }
    if user.contains(['@', ':']) || addr.contains('@') {
        return None;
    }
    Some(match prefixe {
        Some(p) => format!("{p}:{user}@{addr}:{port}"),
        None => format!("{user}@{addr}:{port}"),
    })
}

/// Trousseau simulé en mémoire, activé par `AVASH_TROUSSEAU=memoire`.
///
/// Trouvé par l'audit du 7 septembre 2026 : `keyring = "4"` active par défaut
/// `zbus-secret-service` sous Linux, donc chaque `save`/`load`/`sonder`/`forget`
/// est un aller-retour D-Bus vers le vrai Secret Service. Les tests d'`avash-ui`
/// qui passent par `Target::from_alias` (donc `load`) ou par le diagnostic
/// (`sonder`) interrogeaient ainsi le trousseau réel du poste : `with_ssh_config`
/// et `temp_home` isolent `~/.ssh`, pas le trousseau. Poste avec `KWallet` fermé,
/// la suite ouvrait la boîte de déverrouillage ou attendait le délai D-Bus ; et
/// une entrée réelle `deploy@10.0.0.1:2222` remontait un mot de passe fantôme
/// qui faisait échouer `assert!(t.password.is_none())`.
///
/// La dérogation `AVASH_TROUSSEAU=memoire` remplace le trousseau par cette table.
/// Les entrées sont préfixées par `AVASH_HOME` : chaque bac à sable de test a son
/// trousseau vierge, comme il a déjà son `~/.ssh` vierge. Les helpers de test
/// (`testutil::temp_home`, `with_ssh_config` côté interface) posent la variable
/// sous le verrou `HOME_LOCK`, à côté d'`AVASH_HOME`.
static MEMOIRE: std::sync::Mutex<std::collections::BTreeMap<String, String>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Vrai quand le trousseau est simulé en mémoire.
///
/// Le test se fait dans chaque fonction publique, AVANT tout `keyring::Entry::new`
/// (et donc avant `entry()`) : le premier appel à ce constructeur déclenche un
/// `LazyLock` global qui ouvre déjà la connexion D-Bus. Court-circuiter en amont
/// garantit qu'aucun trousseau réel n'est touché sous ce mode.
fn en_memoire() -> bool {
    std::env::var_os("AVASH_TROUSSEAU").is_some_and(|v| v == "memoire")
}

/// Vrai quand le trousseau est simulé EN PANNE (`AVASH_TROUSSEAU=panne`) : tout
/// accès rend une erreur, comme un Secret Service absent ou un portefeuille
/// dont l'ouverture est refusée. Contrat K1 de l'audit du 12 septembre 2026
/// (C-SIL-8) : sans ce mode, le chemin « trousseau en erreur » n'était
/// jouable par aucun test, faute de pouvoir casser le vrai trousseau.
fn en_panne() -> bool {
    std::env::var_os("AVASH_TROUSSEAU").is_some_and(|v| v == "panne")
}

/// Vrai quand le trousseau est simulé OUBLIEUX (`AVASH_TROUSSEAU=oublieux`) :
/// toute écriture est acceptée puis perdue, toute lecture répond « aucune
/// entrée ». Réservé aux tests, comme `memoire` et `panne` : c'est un
/// portefeuille qui se referme, ou une collection de session qui ne survit
/// pas, et qu'aucun test ne pouvait jouer avec le vrai trousseau. Ajouté par
/// la relecture de la tâche 2 du journal de session (28 novembre 2026) pour
/// vérifier que la clé du journal, relue après son rangement, ne naît pas à
/// nouveau à chaque lancement.
fn oublieux() -> bool {
    std::env::var_os("AVASH_TROUSSEAU").is_some_and(|v| v == "oublieux")
}

fn panne() -> anyhow::Error {
    anyhow!("Trousseau en panne (simulée par AVASH_TROUSSEAU=panne).")
}

/// Verrou de la table mémoire, tolérant à l'empoisonnement (un test qui panique
/// ne doit pas figer les suivants).
fn memoire() -> std::sync::MutexGuard<'static, std::collections::BTreeMap<String, String>> {
    MEMOIRE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Clé de la table mémoire, préfixée par le bac à sable (`AVASH_HOME`) pour que
/// deux tests n'y partagent rien.
fn cle_memoire(account: &str) -> String {
    let home = std::env::var("AVASH_HOME").unwrap_or_default();
    format!("{home}\u{0}{account}")
}

/// Vrai quand les tests ont le droit d'atteindre le VRAI trousseau du poste :
/// `AVASH_TESTS_TROUSSEAU_REEL=1`, que seule la chaîne d'intégration pose.
///
/// Ticket #180 : des tests de ce module écrivent exprès dans le vrai
/// trousseau (isolement du backend mémoire, migration Windows), et d'autres
/// l'interrogent. `check.sh` et le crochet pre-commit détournent le bus de
/// session, mais un `cargo test` nu l'atteignait : trousseau verrouillé, une
/// demande de déverrouillage s'ouvrait à l'écran et le test l'attendait sans
/// limite (1 h 08 le 3 décembre 2026). La même variable que les deux portes.
#[cfg(any(test, feature = "outils-de-test"))]
fn trousseau_reel_permis() -> bool {
    std::env::var_os("AVASH_TESTS_TROUSSEAU_REEL").is_some_and(|v| v == "1")
}

/// Refuse, dans un binaire de test, tout accès au vrai trousseau hors
/// dérogation (ticket #180). Appelé avant chaque appel à `keyring` : le test
/// passe alors par sa branche « trousseau inaccessible », celle d'un poste
/// sans Secret Service, sans avoir ouvert de connexion D-Bus.
///
/// Compilé sous `cfg(test)` et sous la fonctionnalité `outils-de-test`, que
/// seules les `[dev-dependencies]` posent : les tests d'`avash-ui` et les
/// exemples du cœur sont couverts aussi. Relevé sur un faux bus de session :
/// le diagnostic sondait le vrai trousseau, et les tâches de fond du journal
/// de session l'atteignaient entre deux tests, une fois leur bac à sable
/// rendu. Jamais dans un binaire publié, qui n'a pas cette fonctionnalité
/// (garde `scripts/tests/tests-hors-trousseau-du-poste.sh`).
#[cfg(any(test, feature = "outils-de-test"))]
fn refuser_hors_derogation() -> Result<()> {
    if trousseau_reel_permis() {
        return Ok(());
    }
    Err(anyhow!(
        "Trousseau inaccessible : un binaire de test n'atteint le vrai trousseau que sous \
         AVASH_TESTS_TROUSSEAU_REEL=1."
    ))
}

#[cfg(not(windows))]
fn entry(account: &str) -> Result<keyring::Entry> {
    #[cfg(any(test, feature = "outils-de-test"))]
    refuser_hors_derogation()?;
    keyring::Entry::new(SERVICE, account).map_err(|e| anyhow!("Trousseau inaccessible : {e}"))
}

/// Sous Windows, chaque entrée est écrite en persistance « Local Machine ».
///
/// Audit du 27 novembre 2026 (WI-11), choix du mainteneur : « tout en local ».
/// Sans modificateur, le magasin Windows de `keyring` crée des identifiants
/// génériques `CRED_PERSIST_ENTERPRISE` : sur un profil itinérant de domaine,
/// les mots de passe SSH et RDP suivaient l'utilisateur sur tous les postes où
/// il ouvre une session, et partaient (chiffrés par DPAPI) dans le profil du
/// serveur de fichiers. `CRED_PERSIST_LOCAL_MACHINE` les garde sur ce poste.
/// La persistance ne s'applique qu'à l'écriture : les entrées existantes sont
/// réécrites une fois par [`migrer_vers_la_persistance_locale`].
#[cfg(windows)]
fn entry(account: &str) -> Result<keyring::Entry> {
    entree_locale(account, None)
}

/// Une entrée `avash` en persistance locale ; `cible` reprend tel quel le nom
/// d'un identifiant existant, pour le réécrire à la même place.
#[cfg(windows)]
fn entree_locale(account: &str, cible: Option<&str>) -> Result<keyring::Entry> {
    #[cfg(any(test, feature = "outils-de-test"))]
    refuser_hors_derogation()?;
    // Le premier appel initialise le magasin par défaut de `keyring` (une
    // seule fois pour le processus) ; le cœur s'en sert ensuite.
    keyring::Entry::store_status()
        .as_ref()
        .map_err(|e| anyhow!("Trousseau inaccessible : {e}"))?;
    let mut modificateurs = std::collections::HashMap::from([("persistence", "Local")]);
    if let Some(c) = cible {
        modificateurs.insert("target", c);
    }
    let inner = keyring_core::Entry::new_with_modifiers(SERVICE, account, &modificateurs)
        .map_err(|e| anyhow!("Trousseau inaccessible : {e}"))?;
    Ok(keyring::Entry { inner })
}

/// Une entrée doit-elle être réécrite en persistance locale ? Toute autre
/// persistance que « Local » (« Enterprise », celle d'avant ; « Session »
/// n'est jamais écrite par Avash) part du poste ou s'y perd. Pure, pour être
/// testée partout.
#[must_use]
pub fn a_rendre_locale<S: std::hash::BuildHasher>(
    attributs: &std::collections::HashMap<String, String, S>,
) -> bool {
    attributs
        .get("persistence")
        .is_some_and(|p| !p.eq_ignore_ascii_case("Local"))
}

/// Réécrit en persistance « Local Machine » les mots de passe d'Avash
/// rangés en « Enterprise » par les versions précédentes, et rend leur nombre.
///
/// Sans perte : le secret est relu puis réécrit sous le **même** nom
/// d'identifiant ; `CredWriteW` remplace l'identifiant d'un seul tenant, et un
/// échec laisse l'ancien intact. Sans danger à rejouer : une entrée déjà
/// locale est laissée. Ne touche que les identifiants dont le nom finit par
/// `.avash` (forme `utilisateur@hôte:port/v2.avash` du magasin, ou sans `/v2`
/// pour une entrée d'avant les tickets #149 et #178).
///
/// # Errors
/// Si le trousseau est inaccessible ou si une réécriture échoue ; les entrées
/// déjà traitées le restent.
#[cfg(windows)]
pub fn migrer_vers_la_persistance_locale() -> Result<usize> {
    if en_memoire() || en_panne() || oublieux() {
        return Ok(0);
    }
    #[cfg(any(test, feature = "outils-de-test"))]
    refuser_hors_derogation()?;
    keyring::Entry::store_status()
        .as_ref()
        .map_err(|e| anyhow!("Trousseau inaccessible : {e}"))?;
    let motif = std::collections::HashMap::from([("pattern", r"\.avash$")]);
    let trouvees = keyring_core::Entry::search(&motif)
        .map_err(|e| anyhow!("Recherche dans le trousseau impossible : {e}"))?;
    let mut rendues = 0;
    for ancienne in trouvees {
        let attributs = ancienne
            .get_attributes()
            .map_err(|e| anyhow!("Lecture dans le trousseau impossible : {e}"))?;
        if !a_rendre_locale(&attributs) {
            continue;
        }
        let (Some(cible), Some(compte)) = (attributs.get("target_name"), attributs.get("username"))
        else {
            continue;
        };
        let secret = Zeroizing::new(
            ancienne
                .get_secret()
                .map_err(|e| anyhow!("Lecture dans le trousseau impossible : {e}"))?,
        );
        entree_locale(compte, Some(cible))?
            .set_secret(&secret)
            .map_err(|e| anyhow!("Écriture dans le trousseau impossible : {e}"))?;
        rendues += 1;
    }
    Ok(rendues)
}

/// Enregistre un mot de passe.
pub fn save(account: &str, password: &str) -> Result<()> {
    if password.is_empty() {
        return Err(anyhow!("Mot de passe vide."));
    }
    // Audit du 12 septembre 2026 (C-secrets-1) : le mot de passe d'un bureau
    // distant part sur l'entrée standard du processus RDP, dont le protocole
    // est « une ligne = un message » (le mot de passe, puis des lignes
    // `AUTORISE <chemin>`). Un saut de ligne mémorisé ici injectait donc des
    // désignations de fichiers que l'utilisateur n'avait jamais choisis, et
    // l'octet nul tronque la chaîne côté C. Aucun mot de passe réel n'en porte.
    if password.contains(['\n', '\r', '\0']) {
        return Err(anyhow!(
            "Mot de passe refusé : il contient un saut de ligne ou un octet nul."
        ));
    }
    save_brut(account, password)?;
    // Ticket #149 : la nouvelle entrée est écrite, l'ancienne (s'il y en a une
    // non ambiguë) n'a plus d'objet. La laisser la ferait renaître après un
    // `forget` du nouvel identifiant.
    if let Some(ancien) = ancien_identifiant(account) {
        if let Err(e) = forget_brut(&ancien) {
            tracing::warn!("ancienne entrée du trousseau non retirée : {e:#}");
        }
    }
    Ok(())
}

/// Écrit l'entrée `account` telle quelle, sans migration.
fn save_brut(account: &str, password: &str) -> Result<()> {
    if en_panne() {
        return Err(panne());
    }
    if oublieux() {
        return Ok(());
    }
    if en_memoire() {
        memoire().insert(cle_memoire(account), password.to_owned());
        return Ok(());
    }
    entry(account)?
        .set_password(password)
        .map_err(|e| anyhow!("Écriture dans le trousseau impossible : {e}"))
}

/// Relit un mot de passe : `Ok(None)` s'il n'y a pas d'entrée (ce n'est pas
/// une erreur), `Err` pour toute autre réponse du trousseau (absent,
/// verrouillé, refusé, délai D-Bus).
///
/// Contrat K1 de l'audit du 12 septembre 2026 (C-SIL-8) : `load` ramenait
/// toute erreur à « pas de mot de passe ». L'interface redemandait alors le
/// mot de passe sans dire pourquoi, et le chemin RDP partait même avec un mot
/// de passe vide, refusé par le serveur comme un mauvais mot de passe. Les
/// appelants qui doivent distinguer les deux cas passent par ici.
///
/// Le secret rendu s'efface à sa libération (C-secrets-2) : il ne reste pas
/// dans le tas, donc pas dans un vidage mémoire.
///
/// Ticket #149 : sans entrée sous `account`, une entrée laissée par une
/// version précédente sous l'ancien identifiant (seulement s'il n'est pas
/// ambigu, voir [`ancien_identifiant`]) est relue, puis déplacée : écrite sous
/// le nouvel identifiant d'abord, oubliée ensuite par [`save`]. Un échec de
/// l'écriture laisse l'ancienne en place et rend tout de même le secret.
pub fn charger(account: &str) -> Result<Option<Zeroizing<String>>> {
    if let Some(secret) = charger_brut(account)? {
        return Ok(Some(secret));
    }
    let Some(ancien) = ancien_identifiant(account) else {
        return Ok(None);
    };
    let Some(secret) = charger_brut(&ancien)? else {
        return Ok(None);
    };
    if let Err(e) = save(account, &secret) {
        tracing::warn!("ancienne entrée du trousseau relue mais non déplacée : {e:#}");
    }
    Ok(Some(secret))
}

/// Relit l'entrée `account` telle quelle, sans migration.
fn charger_brut(account: &str) -> Result<Option<Zeroizing<String>>> {
    if en_panne() {
        return Err(panne());
    }
    if oublieux() {
        return Ok(None);
    }
    if en_memoire() {
        return Ok(memoire()
            .get(&cle_memoire(account))
            .cloned()
            .map(Zeroizing::new));
    }
    match entry(account)?.get_password() {
        Ok(p) => Ok(Some(Zeroizing::new(p))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(anyhow!("Lecture dans le trousseau impossible : {e}")),
    }
}

/// Relit un mot de passe. `None` si aucune entrée **ou si le trousseau est en
/// erreur** : c'est `charger(..).ok().flatten()`, gardé pour les appelants
/// pour qui « demander la saisie » suffit dans les deux cas. Ceux qui doivent
/// le dire à l'utilisateur passent par [`charger`].
#[must_use]
pub fn load(account: &str) -> Option<String> {
    charger(account).ok().flatten().map(|s| String::clone(&s))
}

/// Dit si le trousseau répond, sans rien y écrire ni y lire de réel.
///
/// Pour le diagnostic exporté : « mot de passe redemandé à chaque fois » vient
/// presque toujours d'un trousseau absent (pas de Secret Service dans la
/// session, `KWallet` fermé), que `load` masque à dessein. On interroge une
/// entrée qui n'existe pas : un trousseau vivant répond « aucune entrée », un
/// trousseau absent ou verrouillé répond autre chose, et c'est cette réponse
/// qu'on rapporte.
pub fn sonder() -> Result<()> {
    if en_panne() {
        return Err(panne());
    }
    // Backend mémoire ou oublieux : il répond toujours, il n'y a pas de
    // trousseau système à sonder.
    if en_memoire() || oublieux() {
        return Ok(());
    }
    match entry("diagnostic-sonde")?.get_password() {
        Ok(_) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(anyhow!("{e}")),
    }
}

/// Oublie un mot de passe. Ne se plaint pas s'il n'y en avait pas.
///
/// Ticket #149 : l'ancienne entrée du même compte part aussi, sans quoi
/// [`charger`] la ferait renaître sous le nouvel identifiant. Elle part
/// AVANT la nouvelle (relecture adverse) : dans l'ordre inverse, un échec sur
/// l'ancienne laissait celle-ci seule, et le chargement suivant la recopiait
/// sous le nouvel identifiant. Un échec laisse ainsi les deux entrées en place
/// et remonte : rien n'est oublié à moitié.
pub fn forget(account: &str) -> Result<()> {
    if let Some(ancien) = ancien_identifiant(account) {
        forget_brut(&ancien)?;
    }
    forget_brut(account)
}

/// Oublis qui échouent, par clé de la table mémoire : seul moyen de jouer en
/// test l'échec d'une suppression parmi deux (relecture du ticket #149).
#[cfg(test)]
static ECHECS_OUBLI: std::sync::Mutex<std::collections::BTreeSet<String>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Oublie l'entrée `account` telle quelle, sans migration.
fn forget_brut(account: &str) -> Result<()> {
    if en_panne() {
        return Err(panne());
    }
    if oublieux() {
        return Ok(());
    }
    #[cfg(test)]
    if en_memoire()
        && ECHECS_OUBLI
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(&cle_memoire(account))
    {
        return Err(anyhow!(
            "Suppression dans le trousseau impossible (échec simulé)."
        ));
    }
    if en_memoire() {
        memoire().remove(&cle_memoire(account));
        return Ok(());
    }
    match entry(account)?.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(anyhow!("Suppression dans le trousseau impossible : {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Audit du 27 novembre 2026 (WI-11) : seules les entrées qui ne sont pas
    /// déjà en persistance locale sont réécrites ; une entrée sans attribut de
    /// persistance (autre magasin) n'est pas touchée.
    #[test]
    fn seules_les_entrees_itinerantes_sont_rendues_locales() {
        let avec =
            |p: &str| std::collections::HashMap::from([("persistence".to_owned(), p.to_owned())]);
        assert!(a_rendre_locale(&avec("Enterprise")));
        assert!(a_rendre_locale(&avec("Session")));
        assert!(!a_rendre_locale(&avec("Local")));
        assert!(!a_rendre_locale(&avec("local")));
        assert!(!a_rendre_locale(&std::collections::HashMap::new()));
    }

    /// Ticket #180 : un `cargo test` nu, sans le détour du bus que posent
    /// `check.sh` et le crochet pre-commit, atteignait le vrai trousseau du
    /// poste (demande de déverrouillage à l'écran, 1 h 08 d'attente le
    /// 3 décembre 2026). Sans la dérogation `AVASH_TESTS_TROUSSEAU_REEL=1`,
    /// aucun accès de ce binaire de test ne va plus jusqu'à `keyring` : il est
    /// refusé avant, comme sur un poste sans trousseau.
    #[test]
    fn sans_derogation_un_test_n_atteint_pas_le_vrai_trousseau() {
        let garde = crate::testutil::temp_home();
        garde.poser("AVASH_TROUSSEAU", None);
        garde.poser("AVASH_TESTS_TROUSSEAU_REEL", None);
        let refus = |e: anyhow::Error| {
            let e = format!("{e:#}");
            assert!(e.contains("AVASH_TESTS_TROUSSEAU_REEL"), "{e}");
            assert!(e.contains("Trousseau inaccessible"), "{e}");
        };
        refus(entry("derogation@exemple:22").map(|_| ()).unwrap_err());
        refus(save("derogation@exemple:22", "factice").unwrap_err());
        refus(charger("derogation@exemple:22").map(|_| ()).unwrap_err());
        refus(forget("derogation@exemple:22").unwrap_err());
        refus(sonder().unwrap_err());
        // Toute autre valeur que « 1 » ne vaut pas dérogation.
        garde.poser("AVASH_TESTS_TROUSSEAU_REEL", Some("0"));
        refus(sonder().unwrap_err());
    }

    /// Délai accordé à un test qui parle au vrai trousseau. Un trousseau qui
    /// répond le fait en millisecondes ; le constat Windows du ticket #181
    /// ajoute deux secondes, et l'attente des verrous quelques autres.
    const DELAI_TROUSSEAU_REEL: std::time::Duration = std::time::Duration::from_secs(120);

    /// Joue `f` dans un fil à part et rend son résultat, ou `None` s'il n'a
    /// pas fini au bout de `delai` (le fil est alors abandonné). Une panique
    /// de `f` remonte telle quelle.
    fn dans_le_delai<T: Send + 'static>(
        delai: std::time::Duration,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let (envoi, reception) = std::sync::mpsc::channel();
        let fil = std::thread::spawn(move || {
            let _ = envoi.send(f());
        });
        match reception.recv_timeout(delai) {
            Ok(rendu) => Some(rendu),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
            // Émetteur lâché sans envoi : `f` a paniqué.
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => match fil.join() {
                Err(panique) => std::panic::resume_unwind(panique),
                Ok(()) => unreachable!("fil fini sans résultat ni panique"),
            },
        }
    }

    /// Joue contre le VRAI trousseau le corps d'un test, sous délai borné.
    ///
    /// Ticket #180 : un trousseau verrouillé ouvre une demande à l'écran et
    /// l'appel ne revient pas. Passé [`DELAI_TROUSSEAU_REEL`], le binaire de
    /// test s'arrête en le disant. Il s'arrête plutôt que de faire échouer ce
    /// seul test : le fil figé tient le verrou de l'environnement, que les
    /// autres tests attendraient sans fin. Le message part droit sur la
    /// sortie d'erreur, que le harnais ne capture pas hors des macros.
    fn sous_delai(nom: &str, f: impl FnOnce() + Send + 'static) {
        if dans_le_delai(DELAI_TROUSSEAU_REEL, f).is_none() {
            use std::io::Write as _;
            let _ = writeln!(
                std::io::stderr(),
                "\n✗ {nom} : le trousseau du poste n'a pas répondu en {} s (verrouillé ?). \
                 Arrêt des tests : sans AVASH_TESTS_TROUSSEAU_REEL=1, ils ne le touchent pas.",
                DELAI_TROUSSEAU_REEL.as_secs()
            );
            std::process::exit(1);
        }
    }

    /// La dérogation, lue sous le verrou de l'environnement : le test
    /// `sans_derogation_un_test_n_atteint_pas_le_vrai_trousseau` la retire le
    /// temps de son passage, et un voisin qui la lirait à ce moment-là se
    /// croirait sauté, en silence, dans la chaîne d'intégration.
    fn derogation_accordee() -> bool {
        let _verrou = crate::testutil::verrou_environnement();
        trousseau_reel_permis()
    }

    /// Ticket #180 : le délai borné rend la main quand le corps se fige, rend
    /// le résultat quand il finit, et laisse remonter une panique.
    #[test]
    fn un_acces_fige_est_abandonne_au_delai() {
        let court = std::time::Duration::from_millis(50);
        let (liberer, attente) = std::sync::mpsc::channel::<()>();
        assert_eq!(
            dans_le_delai(court, move || {
                // Figé tant que le test ne le libère pas.
                let _ = attente.recv();
            }),
            None
        );
        drop(liberer);
        // Les deux corps qui finissent ont un délai large : sous 50 ms, un
        // exécuteur Windows chargé ne lançait pas toujours le fil à temps, et
        // la panique arrivait après un `None` (vu en CI le 5 décembre 2026,
        // PR #241 : « vue » imprimé, puis « doit remonter »). Le délai n'est
        // attendu en entier que si le défaut revient.
        let large = std::time::Duration::from_secs(60);
        assert_eq!(dans_le_delai(large, || 7), Some(7));
        let panique = std::panic::catch_unwind(|| dans_le_delai(large, || panic!("vue")));
        assert!(panique.is_err(), "une panique du corps doit remonter");
    }

    /// Sérialise les tests qui écrivent dans le VRAI trousseau du poste.
    ///
    /// Ticket #181 : ils sont deux, et ils se voyaient. Le test d'isolement
    /// plante son entrée (itinérante sous Windows, nom en `.avash`) AVANT de
    /// prendre le verrou de l'environnement, puis l'attend ; le test de la
    /// migration, qui tient ce verrou, réécrit toute entrée `.avash`
    /// itinérante du magasin, donc aussi celle du voisin : son « au moins une
    /// entrée rendue locale » était vrai sans la sienne, et il pouvait lire
    /// une entrée que le voisin supprimait. Les journaux de la CI le
    /// montrent : dans 87 passages Windows sur 89, le test d'isolement finit
    /// après celui de la migration. Pris AVANT le verrou de l'environnement,
    /// dans les deux tests (même ordre, pas d'étreinte).
    static TROUSSEAU_REEL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn verrou_trousseau_reel() -> std::sync::MutexGuard<'static, ()> {
        TROUSSEAU_REEL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Ce que le Gestionnaire d'identifiants dit de `compte`, pour qu'un échec
    /// du test de la migration parle (ticket #181).
    ///
    /// Sur les exécuteurs Windows de GitHub, une entrée qu'on vient d'écrire
    /// en « Local » se relit parfois « Enterprise » (15 échecs relevés du
    /// 27 novembre au 3 décembre 2026, après la migration comme après un
    /// simple `save`), jamais dans la VM Windows 11 du mainteneur. Aucun
    /// autre fil du binaire de test n'écrit cette entrée : la cause est hors
    /// de ce que la lecture du code établit. Le constat relève de quoi
    /// trancher au prochain échec :
    ///
    /// - huit relectures espacées de 250 ms (persistance et valeur, parmi
    ///   les valeurs factices `connues`) : un retard se résorbe, un état
    ///   durable non ; une valeur d'avant dit qu'une ancienne copie
    ///   itinérante est relue ;
    /// - l'énumération des identifiants `.avash`, telle que `CredEnumerateW`
    ///   la rend (persistance comprise) : deux identifiants de même nom, ou
    ///   un voisin inattendu, s'y voient ;
    /// - les fichiers des deux magasins du profil (`%APPDATA%` itinérant,
    ///   `%LOCALAPPDATA%` local), noms opaques, tailles et âges.
    #[cfg(windows)]
    fn constat_du_trousseau(compte: &str, connues: &[&str]) -> String {
        use std::fmt::Write as _;
        let mut constat = String::from("relectures (toutes les 250 ms) :");
        for essai in 0..8 {
            if essai > 0 {
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            let lue = entry(compte).and_then(|e| {
                let persistance = e
                    .inner
                    .get_attributes()
                    .map(|a| a.get("persistence").cloned().unwrap_or_default())
                    .map_err(|e| anyhow!("attributs : {e}"))?;
                let valeur = match e.get_password() {
                    Ok(v) if connues.contains(&v.as_str()) => v,
                    Ok(v) => format!("valeur inconnue de {} octets", v.len()),
                    Err(e) => format!("valeur illisible : {e}"),
                };
                Ok(format!("{persistance} « {valeur} »"))
            });
            let ecrit = match lue {
                Ok(l) => write!(constat, " [{l}]"),
                Err(e) => write!(constat, " [erreur : {e:#}]"),
            };
            ecrit.unwrap();
        }
        constat.push_str(" ; identifiants .avash énumérés :");
        let motif = std::collections::HashMap::from([("pattern", r"\.avash$")]);
        match keyring_core::Entry::search(&motif) {
            Ok(trouvees) => {
                for e in trouvees {
                    write!(constat, " {e:?}").unwrap();
                }
            }
            Err(e) => write!(constat, " énumération impossible : {e}").unwrap(),
        }
        for variable in ["APPDATA", "LOCALAPPDATA"] {
            let Some(racine) = std::env::var_os(variable) else {
                write!(constat, " ; {variable} absent").unwrap();
                continue;
            };
            let dossier = std::path::Path::new(&racine).join(r"Microsoft\Credentials");
            write!(constat, " ; {} :", dossier.display()).unwrap();
            match std::fs::read_dir(&dossier) {
                Ok(fichiers) => {
                    for f in fichiers.flatten() {
                        let (taille, age) = f.metadata().map_or((0, None), |m| {
                            (m.len(), m.modified().ok().and_then(|t| t.elapsed().ok()))
                        });
                        write!(
                            constat,
                            " {} ({taille} octets, modifié il y a {age:?})",
                            f.file_name().to_string_lossy()
                        )
                        .unwrap();
                    }
                }
                Err(e) => write!(constat, " illisible : {e}").unwrap(),
            }
        }
        constat
    }

    /// Exige la persistance `voulue` pour `compte` ; sinon l'échec porte le
    /// [`constat_du_trousseau`]. Aucune relance ne rattrape le verdict : les
    /// relectures du constat ne servent qu'à le décrire.
    #[cfg(windows)]
    #[track_caller]
    fn exiger_la_persistance(compte: &str, voulue: &str, etape: &str, connues: &[&str]) {
        let lue = entry(compte)
            .and_then(|e| {
                e.inner
                    .get_attributes()
                    .map_err(|e| anyhow!("attributs : {e}"))
            })
            .map(|a| a.get("persistence").cloned());
        let conforme = matches!(&lue, Ok(Some(p)) if p == voulue);
        assert!(
            conforme,
            "{etape} : persistance lue {lue:?}, voulue « {voulue} » ; {}",
            constat_du_trousseau(compte, connues)
        );
    }

    /// Sur le vrai Gestionnaire d'identifiants (exécuteur Windows de la CI) :
    /// une entrée écrite en « Enterprise » par une version précédente passe en
    /// « Local », avec le même secret, et une nouvelle écriture naît locale.
    #[cfg(windows)]
    #[test]
    fn une_entree_itinerante_devient_locale_sans_perdre_son_secret() {
        // Valeurs factices en constantes : écrites à côté de « password »,
        // elles passaient pour un secret aux yeux de GitGuardian (27 novembre
        // 2026).
        const VALEUR: &str = "valeur-d-essai-itinerante";
        const NEUVE: &str = "neuf";
        const CONNUES: &[&str] = &[VALEUR, NEUVE];
        if !derogation_accordee() {
            eprintln!("sauté : écrit dans le vrai trousseau (AVASH_TESTS_TROUSSEAU_REEL=1)");
            return;
        }
        sous_delai(
            "une_entree_itinerante_devient_locale_sans_perdre_son_secret",
            || {
                let _reel = verrou_trousseau_reel();
                let verrou = crate::testutil::verrou_environnement();
                let avant = std::env::var_os("AVASH_TROUSSEAU");
                crate::testutil::poser_variable(&verrou, "AVASH_TROUSSEAU", None);
                let compte = format!("migration-{}@test.invalid:22", std::process::id());
                let ancienne = keyring::Entry::new(SERVICE, &compte).unwrap();
                ancienne.set_password(VALEUR).unwrap();
                exiger_la_persistance(&compte, "Enterprise", "écriture d'avant", CONNUES);

                let rendues = migrer_vers_la_persistance_locale().unwrap();
                assert!(rendues >= 1, "aucune entrée rendue locale");

                assert_eq!(entry(&compte).unwrap().get_password().unwrap(), VALEUR);
                exiger_la_persistance(
                    &compte,
                    "Local",
                    &format!("après la migration ({rendues} entrée(s) rendue(s) locale(s))"),
                    CONNUES,
                );
                // Rejouée, elle n'a plus rien à faire pour cette entrée.
                let rejouees = migrer_vers_la_persistance_locale().unwrap();
                exiger_la_persistance(
                    &compte,
                    "Local",
                    &format!(
                        "après la migration rejouée ({rejouees} entrée(s) rendue(s) locale(s))"
                    ),
                    CONNUES,
                );
                save(&compte, NEUVE).unwrap();
                exiger_la_persistance(&compte, "Local", "après une nouvelle écriture", CONNUES);
                assert_eq!(entry(&compte).unwrap().get_password().unwrap(), NEUVE);
                forget(&compte).unwrap();
                crate::testutil::poser_variable(&verrou, "AVASH_TROUSSEAU", avant.as_deref());
            },
        );
    }

    #[test]
    fn account_id_est_lisible_dans_le_trousseau() {
        // Ce libelle s'affiche tel quel dans KWallet : il doit permettre de
        // reconnaitre et revoquer une entree a la main.
        assert_eq!(account_id("root", "10.0.0.1", 22), "root@10.0.0.1:22/v2");
        assert_eq!(account_id("deploy", "srv", 2222), "deploy@srv:2222/v2");
    }

    /// Ticket #149 (revue de `secrets.rs`, session 1) : `user@addr:port`
    /// se décodait de plusieurs façons. L'utilisateur « a@b » sur l'hôte « c »
    /// et l'utilisateur « a » sur l'hôte « b@c » partageaient l'entrée
    /// `a@b@c:22`, donc le même mot de passe.
    #[test]
    fn deux_contextes_distincts_n_ont_jamais_le_meme_identifiant() {
        assert_ne!(account_id("a@b", "c", 22), account_id("a", "b@c", 22));
        assert_ne!(account_id("a:1", "c", 22), account_id("a", "1:c", 22));
        assert_ne!(account_id("u", "h:1", 22), account_id("u", "h", 1));
        assert_ne!(account_id("a%40b", "c", 22), account_id("a@b", "c", 22));
        // Une adresse IPv6 littérale, avec ou sans crochets, reste distincte
        // de ses découpages possibles.
        assert_ne!(
            account_id("root", "2001:db8::1", 22),
            account_id("root", "2001:db8:", 1)
        );
        assert_ne!(
            account_id("root", "[2001:db8::1]", 22),
            account_id("root", "2001:db8::1", 22)
        );
        // Aucun nouvel identifiant n'a la forme `…:<port>` des anciens (ni
        // des comptes RDP et VNC) : un ancien ne peut jamais être relu comme
        // un nouveau.
        for id in [
            account_id("root", "10.0.0.1", 22),
            account_id("root", "2001:db8::1", 22),
            account_id("v2", "x", 22),
        ] {
            let (_, fin) = id.rsplit_once(':').unwrap();
            assert!(fin.parse::<u16>().is_err(), "{id}");
        }
    }

    /// Ticket #149 : une entrée écrite par une version précédente sous
    /// l'ancien identifiant non ambigu est retrouvée, puis déplacée sous le
    /// nouveau (écrite d'abord, l'ancienne oubliée ensuite).
    #[test]
    fn une_ancienne_entree_non_ambigue_migre_vers_le_nouvel_identifiant() {
        let _g = crate::testutil::temp_home(); // AVASH_TROUSSEAU=memoire
        for (user, addr, ancien) in [
            ("deploy", "10.0.0.1", "deploy@10.0.0.1:22"),
            ("root", "2001:db8::1", "root@2001:db8::1:22"),
        ] {
            save(ancien, "ancien-secret").unwrap();
            let id = account_id(user, addr, 22);
            assert_eq!(
                charger(&id).unwrap().as_deref().map(String::as_str),
                Some("ancien-secret"),
                "{ancien}"
            );
            assert!(
                charger(ancien).unwrap().is_none(),
                "ancienne entrée oubliée après migration : {ancien}"
            );
            assert_eq!(
                charger(&id).unwrap().as_deref().map(String::as_str),
                Some("ancien-secret"),
                "nouvelle entrée écrite : {id}"
            );
        }
    }

    /// Ticket #149 : un ancien identifiant AMBIGU n'est jamais relu, sous
    /// aucun des contextes qu'il pourrait désigner : le secret de l'un ne doit
    /// pas servir à l'autre.
    #[test]
    fn un_ancien_identifiant_ambigu_n_est_jamais_relu() {
        let _g = crate::testutil::temp_home();
        save("a@b@c:22", "secret-de-qui").unwrap();
        assert!(charger(&account_id("a@b", "c", 22)).unwrap().is_none());
        assert!(charger(&account_id("a", "b@c", 22)).unwrap().is_none());
        // Un utilisateur à deux-points pourrait se lire comme un compte RDP
        // (`rdp:adm@h:3389`) : jamais relu non plus.
        save("rdp:adm@h:3389", "secret-rdp").unwrap();
        assert!(charger(&account_id("rdp:adm", "h", 3389))
            .unwrap()
            .is_none());
        assert_eq!(
            charger("rdp:adm@h:3389")
                .unwrap()
                .as_deref()
                .map(String::as_str),
            Some("secret-rdp"),
            "le compte RDP reste intact"
        );
    }

    /// Ticket #149 : oublier un mot de passe oublie aussi l'ancienne entrée,
    /// sans quoi la migration la ferait renaître au chargement suivant.
    #[test]
    fn oublier_emporte_aussi_l_ancienne_entree() {
        let _g = crate::testutil::temp_home();
        save("deploy@srv:2222", "ancien").unwrap();
        let id = account_id("deploy", "srv", 2222);
        forget(&id).unwrap();
        assert!(charger(&id).unwrap().is_none());
        assert!(charger("deploy@srv:2222").unwrap().is_none());
        // Et une nouvelle écriture retire l'ancienne, qui ne pourrait plus
        // qu'être relue à tort après un `forget`.
        save("deploy@srv:2222", "ancien").unwrap();
        save(&id, "neuf").unwrap();
        assert!(charger("deploy@srv:2222").unwrap().is_none());
        assert_eq!(
            charger(&id).unwrap().as_deref().map(String::as_str),
            Some("neuf")
        );
    }

    /// Relecture adverse du ticket #149 : `forget` oubliait la nouvelle entrée
    /// puis l'ancienne. Si la seconde suppression échouait, l'ancienne
    /// survivait seule et `charger` la faisait renaître sous le nouvel
    /// identifiant au chargement suivant : « oublier » n'avait rien oublié.
    /// L'ancienne part donc d'abord ; un échec laisse les deux en place et le
    /// dit.
    #[test]
    fn un_oubli_qui_echoue_ne_fait_pas_renaitre_l_ancienne_entree() {
        let _g = crate::testutil::temp_home();
        let id = account_id("deploy", "srv", 22);
        save("deploy@srv:22", "ancien").unwrap();
        save_brut(&id, "neuf").unwrap();
        ECHECS_OUBLI
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(cle_memoire("deploy@srv:22"));
        let e = forget(&id);
        ECHECS_OUBLI
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        assert!(e.is_err(), "l'échec doit être dit");
        assert_eq!(
            charger_brut(&id).unwrap().as_deref().map(String::as_str),
            Some("neuf"),
            "la nouvelle entrée ne doit pas partir seule"
        );
    }

    /// Le garde du mot de passe vide doit être vérifié SUR SON MESSAGE.
    ///
    /// Un simple `is_err()` passait pour la mauvaise raison : sans trousseau —
    /// le cas de l'intégration continue — `entry()` échoue de toute façon, et
    /// supprimer le garde laissait le test vert.
    #[test]
    fn save_refuse_un_mot_de_passe_vide() {
        let e = save("avash-test-vide", "").unwrap_err().to_string();
        assert!(
            e.contains("Mot de passe vide"),
            "refusé pour la mauvaise raison : {e}"
        );
    }

    /// Trouvé par l'audit du 7 septembre 2026 : avec un Secret Service actif
    /// (ici ksecretd/KWallet), `secrets::load` lisait le trousseau réel du
    /// poste, même sous `temp_home`/`with_ssh_config` qui n'isolent que
    /// `~/.ssh`. On plante une entrée directement dans le vrai trousseau (hors
    /// backend mémoire), puis on vérifie que, sous `AVASH_TROUSSEAU=memoire`,
    /// `load` ne la voit pas : le bac à sable démarre trousseau vierge.
    ///
    /// Avant le correctif, `load(compte)` ramenait « mdp-du-poste » et
    /// l'assertion échouait ; c'est exactement ce qui faisait tomber
    /// `assert!(t.password.is_none())` d'`avash-ui` sur un poste portant une
    /// entrée `deploy@10.0.0.1:2222`.
    ///
    /// Ticket #180 : il écrit dans le vrai trousseau, donc ne se joue que sous
    /// `AVASH_TESTS_TROUSSEAU_REEL=1` (la chaîne d'intégration), et sous délai.
    #[test]
    fn le_backend_memoire_isole_du_trousseau_reel_du_poste() {
        if !derogation_accordee() {
            eprintln!("sauté : écrit dans le vrai trousseau (AVASH_TESTS_TROUSSEAU_REEL=1)");
            return;
        }
        sous_delai(
            "le_backend_memoire_isole_du_trousseau_reel_du_poste",
            || {
                // Tenu de la plantation au ménage : l'entrée plantée ne doit pas être
                // vue du test de la migration Windows (ticket #181).
                let _reel = verrou_trousseau_reel();
                let compte = "avash-audit-isolation-2026-09-07@exemple:22";
                // Plante dans le VRAI trousseau, sans passer par le backend mémoire.
                let Ok(e) = keyring::Entry::new(SERVICE, compte) else {
                    return; // pas de trousseau accessible (CI) : rien à isoler
                };
                if e.set_password("mdp-du-poste").is_err() {
                    return; // trousseau présent mais non inscriptible : idem
                }
                {
                    let _g = crate::testutil::temp_home(); // pose AVASH_TROUSSEAU=memoire
                    assert!(
                        load(compte).is_none(),
                        "le backend mémoire ne doit jamais voir une entrée du trousseau réel"
                    );
                }
                // Ménage systématique de l'entrée plantée.
                let _ = e.delete_credential();
            },
        );
    }

    /// Sous le backend mémoire, le cycle save/load/forget est déterministe et
    /// ne touche aucun trousseau système : utilisable même en CI sans Secret
    /// Service, là où `save` échouait faute de démon.
    #[test]
    fn le_backend_memoire_fait_un_cycle_save_load_forget() {
        let _g = crate::testutil::temp_home(); // pose AVASH_TROUSSEAU=memoire
        let compte = "cycle@exemple:22";
        assert!(
            load(compte).is_none(),
            "trousseau vierge à l'entrée du bac à sable"
        );
        save(compte, "secret").unwrap();
        assert_eq!(load(compte).as_deref(), Some("secret"));
        forget(compte).unwrap();
        assert!(load(compte).is_none(), "oublié après forget");
        sonder().unwrap();
    }

    /// Contrat K1 de l'audit du 12 septembre 2026 (C-SIL-8) : `charger`
    /// distingue « aucune entrée » (`Ok(None)`) d'un trousseau en panne
    /// (`Err`), là où `load` confond les deux en `None` et fait redemander un
    /// mot de passe sans dire que le trousseau est tombé. Le mode
    /// `AVASH_TROUSSEAU=panne` rejoue la panne sans Secret Service.
    #[test]
    fn charger_distingue_l_absence_d_une_panne_du_trousseau() {
        let garde = crate::testutil::temp_home(); // AVASH_TROUSSEAU=memoire
        let compte = "k1@exemple:22";
        assert!(
            charger(compte).unwrap().is_none(),
            "absence : Ok(None), pas une erreur"
        );
        save(compte, "secret").unwrap();
        assert_eq!(
            charger(compte).unwrap().as_deref().map(String::as_str),
            Some("secret")
        );
        garde.poser("AVASH_TROUSSEAU", Some("panne"));
        let e = charger(compte).expect_err("un trousseau en panne est une erreur");
        assert!(e.to_string().contains("panne"), "{e}");
        assert!(
            load(compte).is_none(),
            "load reste charger().ok().flatten()"
        );
        assert!(save(compte, "autre").is_err(), "tout accès échoue en panne");
        assert!(forget(compte).is_err());
        assert!(sonder().is_err());
    }

    /// Le mode `oublieux` accepte toute écriture et n'en garde rien : c'est ce
    /// qui le distingue de `panne` (erreur) et de `memoire` (garde tout).
    #[test]
    fn le_trousseau_oublieux_accepte_puis_perd_l_ecriture() {
        let garde = crate::testutil::temp_home();
        garde.poser("AVASH_TROUSSEAU", Some("oublieux"));
        let compte = "oubli@exemple:22";
        save(compte, "secret").unwrap();
        assert!(charger(compte).unwrap().is_none(), "rien n'est gardé");
        forget(compte).unwrap();
        sonder().unwrap();
    }

    /// Audit du 12 septembre 2026 (C-secrets-2) : le secret relu est un type
    /// qui s'efface à sa libération. Ce test ne compile plus si `charger`
    /// revient à une `String` nue : c'est là son seul objet.
    ///
    /// Trouvé par la CI Linux du 12 septembre 2026 : un exécuteur sans session
    /// D-Bus ni trousseau système (headless) fait légitimement échouer l'appel
    /// réel (K1 : un service injoignable est une erreur, pas une entrée
    /// absente) ; on ne juge donc pas le verdict, seulement l'absence de
    /// panique.
    #[test]
    fn le_secret_relu_est_un_type_qui_s_efface() {
        let signature: fn(&str) -> Result<Option<zeroize::Zeroizing<String>>> = charger;
        // Ticket #180 : hors dérogation l'appel est refusé avant `keyring` ;
        // sous dérogation il interroge le vrai trousseau, donc sous délai.
        sous_delai("le_secret_relu_est_un_type_qui_s_efface", move || {
            // Sous le verrou : un voisin retire la dérogation le temps de
            // son passage, et l'appel doit la lire stable.
            let _verrou = crate::testutil::verrou_environnement();
            let _ = signature("absent@exemple:22");
        });
    }

    /// Audit du 12 septembre 2026 (C-secrets-1) : le protocole stdin du
    /// processus RDP est « une ligne = un message ». Un mot de passe mémorisé
    /// avec un saut de ligne y injectait des lignes `AUTORISE <chemin>`, donc
    /// désignait au distant un fichier que l'utilisateur n'avait pas choisi.
    /// Le trousseau refuse ces caractères dès l'écriture.
    #[test]
    fn save_refuse_un_secret_a_saut_de_ligne_ou_octet_nul() {
        let _g = crate::testutil::temp_home();
        for piege in ["x\nAUTORISE /etc/passwd", "x\ry", "x\0y"] {
            let e = save("piege@exemple:22", piege).unwrap_err().to_string();
            assert!(
                e.contains("saut de ligne"),
                "refusé pour la mauvaise raison : {e}"
            );
        }
        assert!(load("piege@exemple:22").is_none(), "rien n'a été écrit");
    }

    #[test]
    fn load_rend_none_sur_une_entree_inexistante() {
        // Sous le verrou de l'environnement : un test voisin peut poser
        // AVASH_TROUSSEAU (mode `panne`, audit du 12 septembre 2026), et ce
        // test lit la variable pour choisir son trousseau.
        // Ticket #180 : hors dérogation l'appel est refusé avant `keyring` ;
        // sous dérogation il interroge le vrai trousseau, donc sous délai.
        sous_delai("load_rend_none_sur_une_entree_inexistante", || {
            let _verrou = crate::testutil::verrou_environnement();
            // Et surtout : ne panique pas si aucun trousseau ne tourne (CI).
            assert!(load("avash-entree-qui-n-existe-pas-xyz").is_none());
        });
    }

    /// Idempotence : une entrée absente n'est pas une erreur.
    ///
    /// Le test n'affirmait rien — le `Result` était jeté — et n'appelait qu'une
    /// fois, alors que c'est le bras `Err(NoEntry) => Ok(())` qui est visé.
    ///
    /// Il ne peut pas exiger `is_ok()` sans condition : sans démon de trousseau
    /// — le cas de l'intégration continue — `entry()` échoue avant même
    /// d'atteindre ce bras, et l'échec est alors LÉGITIME. Ce qu'on affirme,
    /// c'est que « pas d'entrée » ne remonte jamais comme une erreur : le seul
    /// échec toléré est l'inaccessibilité du trousseau lui-même.
    #[test]
    fn forget_ne_se_plaint_pas_sur_une_entree_absente() {
        // Voir `load_rend_none_sur_une_entree_inexistante` : sans le verrou,
        // ce test voyait le mode `panne` posé par un voisin (vu le 12 septembre
        // 2026 à l'ajout de ce mode).
        // Ticket #180 : hors dérogation l'appel est refusé avant `keyring`
        // (c'est la branche « trousseau inaccessible ») ; sous dérogation il
        // interroge le vrai trousseau, donc sous délai.
        sous_delai("forget_ne_se_plaint_pas_sur_une_entree_absente", || {
            let _verrou = crate::testutil::verrou_environnement();
            let compte = "avash-entree-qui-n-existe-pas-xyz";
            match forget(compte) {
                // Trousseau présent : le second appel doit passer aussi.
                Ok(()) => assert!(forget(compte).is_ok(), "l'absence n'est pas une erreur"),
                Err(e) => {
                    let msg = e.to_string();
                    assert!(
                        msg.contains("Trousseau inaccessible"),
                        "seule l'absence de trousseau est un échec acceptable ici : {msg}"
                    );
                }
            }
        });
    }
}
