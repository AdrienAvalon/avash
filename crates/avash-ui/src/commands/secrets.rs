//! Mots de passe mémorisés, hôtes déclarés, verrous clavier, ouverture externe.

use super::{find_host, Target};
use avash::secrets::Zeroizing;
use avash::SshHost;
use std::sync::atomic::{AtomicBool, Ordering};

/// Utilisateur effectif d'un hôte pour la clé du trousseau.
///
/// Doit correspondre EXACTEMENT à ce que `Target::from_alias` utilise pour
/// *relire* le mot de passe : un hôte sans directive `User` retombe sur
/// l'utilisateur courant. Sans cette résolution commune, un mot de passe
/// enregistré sous une clé et relu sous une autre ne serait jamais retrouvé.
pub(crate) fn effective_user(user: Option<String>) -> String {
    user.map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(avash::ssh::current_username)
}

/// Un alias autre que `alias_exclu` résout-il encore vers cet identifiant de
/// trousseau ?
///
/// L'identifiant dérive de `user@hôte:port`, jamais de l'alias : deux alias
/// vers le même serveur (motif courant, `web` et `web-via-bastion` avec un
/// `ProxyJump`) partagent l'entrée du trousseau, ce qui est voulu. La
/// résolution reproduit EXACTEMENT `Target::from_alias` (hostname sinon
/// l'alias, port 22 par défaut, utilisateur courant faute de `User`) : la
/// relire autrement retomberait sur le même décalage save/relit qu'évite
/// `effective_user`. Supprimer ou déplacer un alias partagé ne doit pas
/// effacer le mot de passe de l'autre.
///
/// `conf` est la configuration déjà lue par l'appelant : la relire pour
/// chaque alias coûterait O(n²) sur `host_delete` et `host_update`.
#[must_use]
pub(crate) fn identifiant_encore_utilise(
    conf: &str,
    hotes: &[SshHost],
    alias_exclu: &str,
    id: &str,
) -> bool {
    hotes.iter().filter(|h| h.alias != alias_exclu).any(|h| {
        // On résout chaque alias comme `Target::from_alias` (blocs à motif
        // compris) : `Host *` pouvant poser `User`, un alias sans `User`
        // littéral partage l'entrée `alice@…` héritée, pas `courant@…`. S'en
        // tenir aux champs littéraux retomberait sur le décalage save/relit.
        let resolu = avash::resoudre_hote_dans(conf, &h.alias).unwrap_or_else(|| h.clone());
        let (addr, port, user) = super::cible_de(&resolu);
        avash::secrets::account_id(&user, &addr, port) == id
    })
}

/// Décide, quand l'identifiant de trousseau d'un hôte change, s'il faut copier
/// le secret vers le nouvel identifiant et/ou oublier l'ancien.
///
/// `partage_ancien` : un autre alias résout-il encore vers l'ancien identifiant ?
/// `nouveau_occupe` : un mot de passe est-il DÉJÀ mémorisé pour le nouveau ?
///
/// Le secret est indexé par `user@hôte:port`, jamais par alias : il appartient
/// à la cible : repointer `web` (10.0.0.1) vers 10.0.0.2 où `db` a mémorisé
/// son mot de passe ne doit pas l'écraser. On ne copie donc que si la
/// cible est LIBRE (sinon on garde le secret de la cible, correct pour elle), et
/// on n'oublie l'ancien que si on a effectivement copié ailleurs ET qu'aucun
/// autre alias ne le partage (sinon on perdrait le secret d'un jumeau).
#[must_use]
pub(crate) fn plan_deplacement(partage_ancien: bool, nouveau_occupe: bool) -> (bool, bool) {
    let copier = !nouveau_occupe;
    let oublier = copier && !partage_ancien;
    (copier, oublier)
}

/// Exécute un travail bloquant (trousseau, disque, processus) sur le pool
/// bloquant de tokio et rend son résultat.
///
/// Une commande Tauri synchrone s'exécute sur le fil principal, celui qui
/// peint la fenêtre : un `KWallet` qui attend son mot de passe figerait
/// l'interface. `spawn_blocking` plutôt que `command(async)` seul : ce dernier
/// déplace l'appel sur un fil du runtime tokio, qui resterait bloqué d'autant.
pub(crate) async fn bloquant<T: Send + 'static>(
    travail: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(travail)
        .await
        .map_err(|e| format!("Tâche interrompue : {e}"))?
}

/// Le trousseau a-t-il déjà été signalé en panne pendant ce lancement ?
/// Géré par l'application : un avertissement par lancement, pas un par
/// connexion.
#[derive(Default)]
pub struct TrousseauSignale(AtomicBool);

/// Prévient le front, une fois par lancement, que le trousseau ne répond pas :
/// les mots de passe mémorisés seront redemandés, et l'utilisateur sait
/// pourquoi, au lieu de confondre la panne avec « pas de mot de passe ».
pub(crate) fn signaler_trousseau_indisponible<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    erreur: &str,
) {
    use tauri::Manager as _;
    tracing::warn!("trousseau indisponible : {erreur}");
    let deja = app
        .try_state::<TrousseauSignale>()
        .is_some_and(|s| s.0.swap(true, Ordering::AcqRel));
    if !deja {
        super::emettre(
            app,
            "trousseau-indisponible",
            serde_json::json!({ "message": message_trousseau(erreur) }),
        );
    }
}

/// Ce que l'utilisateur lit quand le trousseau ne répond pas.
fn message_trousseau(erreur: &str) -> String {
    format!(
        "Le trousseau du système ne répond pas ({erreur}). \
         Les mots de passe mémorisés ne peuvent pas être relus : saisissez-les."
    )
}

/// Relit un secret du trousseau hors des fils du runtime : un portefeuille
/// verrouillé fait attendre l'appel jusqu'à la réponse de l'utilisateur, ce
/// qui ne doit occuper ni le fil de la fenêtre ni un fil du runtime tokio.
///
/// `Ok(None)` : aucune entrée. `Err` : le trousseau est en panne ; l'événement
/// `trousseau-indisponible` est parti (une fois par lancement) et le message
/// demande la saisie.
pub(crate) async fn charger_secret<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    compte: String,
) -> Result<Option<Zeroizing<String>>, String> {
    let lu = bloquant(move || Ok(avash::secrets::charger(&compte))).await?;
    lu.map_err(|e| {
        let m = format!("{e:#}");
        signaler_trousseau_indisponible(app, &m);
        message_trousseau(&m)
    })
}

#[tauri::command]
pub async fn password_save(
    addr: String,
    port: Option<u16>,
    user: Option<String>,
    password: String,
) -> Result<(), String> {
    let password = Zeroizing::new(password);
    bloquant(move || {
        let id = avash::secrets::account_id(&effective_user(user), addr.trim(), port.unwrap_or(22));
        avash::secrets::save(&id, &password).map_err(|e| format!("{e:#}"))
    })
    .await
}

// Oublier une clé d'hôte n'est pas une commande de la page : la question
// naît d'un refus constaté et se pose dans une boîte native
// (`cle_hote::ssh_accord_cle_changee`).

/// Oublie un mot de passe mémorisé.
#[tauri::command]
pub async fn password_forget(
    addr: String,
    port: Option<u16>,
    user: Option<String>,
) -> Result<(), String> {
    bloquant(move || {
        let id = avash::secrets::account_id(&effective_user(user), addr.trim(), port.unwrap_or(22));
        avash::secrets::forget(&id).map_err(|e| format!("{e:#}"))
    })
    .await
}

/// Un mot de passe est-il déjà mémorisé pour cet hôte ?
///
/// Un trousseau en panne répond « non » et le signale.
#[tauri::command]
pub async fn password_known<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    addr: String,
    port: Option<u16>,
    user: Option<String>,
) -> bool {
    let id = avash::secrets::account_id(&effective_user(user), addr.trim(), port.unwrap_or(22));
    matches!(charger_secret(&app, id).await, Ok(Some(_)))
}

/// Ouvre une URL dans le navigateur du système, jamais dans la webview.
///
/// Un lien cliquable du terminal ne doit pas naviguer dans la fenêtre Avash :
/// celle-ci a accès à `invoke`. On délègue au système, et on n'ouvre que des
/// schémas sûrs.
///
/// `open::that` attend le lanceur du système (`xdg-open`), qui peut bloquer :
/// hors du fil principal.
#[tauri::command]
pub async fn open_external(url: String) -> Result<(), String> {
    bloquant(move || ouvrir_url(&url)).await
}

fn ouvrir_url(url: &str) -> Result<(), String> {
    let url = url.trim();
    // Whitelist stricte : ni file://, ni javascript:, ni schéma inconnu.
    let ok = ["http://", "https://", "mailto:", "ftp://"]
        .iter()
        .any(|p| url.starts_with(p));
    if !ok {
        return Err(format!("Schéma d'URL non autorisé : {url}"));
    }
    open::that(url).map_err(|e| format!("Ouverture impossible : {e}"))
}

/// Supprime un hôte de `~/.ssh/config` et oublie son mot de passe mémorisé.
#[tauri::command]
pub async fn host_delete(alias: String) -> Result<(), String> {
    bloquant(move || supprimer_hote(&alias)).await
}

fn supprimer_hote(alias: &str) -> Result<(), String> {
    // On résout la cible AVANT de supprimer (après, l'hôte n'existe plus et on
    // ne saurait plus quel identifiant du trousseau oublier), mais on n'oublie
    // le secret qu'APRÈS le succès de la suppression : un hôte déclaré via
    // `Include`, que remove_host ne sait pas retirer, garde son mot de passe.
    let identifiant = avash::configuration_resolue()
        .ok()
        .and_then(|conf| Target::identifiant(&conf, alias));
    avash::remove_host(alias).map_err(|e| format!("{e:#}"))?;
    if let Some(id) = identifiant {
        // Un autre alias peut résoudre vers le même identifiant de trousseau
        // (deux alias vers user@hôte:port partagent l'entrée). On ne l'oublie
        // que si plus aucun alias ne le réclame.
        let conf = avash::configuration_resolue().unwrap_or_default();
        let hotes = avash::parse_config_str(&conf);
        if !identifiant_encore_utilise(&conf, &hotes, alias, &id) {
            if let Err(e) = avash::secrets::forget(&id) {
                // L'hôte est supprimé ; le secret orphelin reste au trousseau.
                // Le journal le garde.
                tracing::warn!("secret orphelin non oublié après suppression d'un hôte : {e:#}");
            }
        }
    }
    Ok(())
}

/// Renvoie les champs d'un hôte pour pré-remplir le formulaire d'édition.
#[tauri::command(async)]
pub fn host_get(alias: String) -> Result<SshHost, String> {
    find_host(&alias)
}

/// Modifie un hôte enregistré. Si l'identifiant de trousseau change, le mot
/// de passe mémorisé est déplacé vers le nouveau ; si c'est l'adresse ou le
/// port qui change, seulement après l'accord donné dans une boîte native
/// (voir `suivi_secret`).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn host_update<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    old_alias: String,
    alias: String,
    addr: String,
    port: Option<u16>,
    user: Option<String>,
    key_path: Option<String>,
    proxy_jump: Option<String>,
    tags: Option<String>,
    folder: Option<String>,
    anglais: Option<bool>,
) -> Result<(), String> {
    let host = SshHost {
        alias: alias.trim().to_string(),
        hostname: Some(addr.trim().to_string()).filter(|a| !a.is_empty()),
        user: user.map(|u| u.trim().to_string()).filter(|u| !u.is_empty()),
        port,
        identity_file: key_path
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty()),
        proxy_jump: proxy_jump
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty()),
        tags: tags
            .unwrap_or_default()
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect(),
        folder: avash::folders::normalize(&folder.unwrap_or_default()),
    };
    let (ancien, nouveau) = (old_alias.trim().to_owned(), host.alias.clone());
    let suivi = bloquant(move || modifier_hote(old_alias.trim(), &host)).await?;
    // L'exception d'enregistrement du journal suit l'hôte renommé (voir
    // `suivre_renommage`) : renommer ne rallume pas l'enregistrement.
    if let Some(journal) =
        tauri::Manager::try_state::<crate::journal_session::JournalSessions>(&app)
    {
        super::journal_session::suivre_renommage(&journal, &ancien, &nouveau).await;
    }
    let Some(suivi) = suivi else {
        return Ok(());
    };
    if suivi.consentement
        && !crate::suivi_secret::consentir(
            &app,
            &suivi.ancien,
            &suivi.nouveau,
            anglais == Some(true),
        )
        .await
    {
        // Refusé : le secret reste sous l'ancien compte, la connexion
        // suivante redemandera le mot de passe.
        return Ok(());
    }
    bloquant(move || deplacer_secret(&suivi)).await
}

/// Le déplacement du mot de passe mémorisé qu'appelle une modification
/// d'hôte : de quel compte vers lequel, s'il faut oublier l'ancien, et si une
/// boîte native doit d'abord l'accorder.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Suivi {
    pub(crate) ancien: String,
    pub(crate) nouveau: String,
    pub(crate) oublier: bool,
    /// L'adresse ou le port change : le secret partirait vers un autre
    /// serveur.
    pub(crate) consentement: bool,
}

/// Adresse, port et utilisateur effectifs d'un alias, résolus comme
/// `Target::from_alias`.
fn cible_resolue(conf: &str, alias: &str) -> Option<(String, u16, String)> {
    avash::resoudre_hote_dans(conf, alias).map(|h| super::cible_de(&h))
}

/// Modifie l'hôte, puis dit si et comment le mot de passe mémorisé doit
/// suivre. Ne déplace rien : c'est `deplacer_secret`, après l'accord s'il en
/// faut un.
pub(crate) fn modifier_hote(old_alias: &str, host: &SshHost) -> Result<Option<Suivi>, String> {
    // Cible AVANT modification : l'identifiant du trousseau dérive de
    // user@addr:port, pas de l'alias. Changer l'adresse ou l'utilisateur doit
    // déplacer le secret, sinon il resterait orphelin sous l'ancien
    // identifiant.
    let avant = avash::configuration_resolue()
        .ok()
        .and_then(|conf| cible_resolue(&conf, old_alias));

    avash::update_host(old_alias, host).map_err(|e| format!("{e:#}"))?;

    let Some((ancienne_adresse, ancien_port, ancien_user)) = avant else {
        return Ok(None);
    };
    let conf = avash::configuration_resolue().unwrap_or_default();
    let Some((adresse, port, user)) = cible_resolue(&conf, host.alias.trim()) else {
        return Ok(None);
    };
    let ancien = avash::secrets::account_id(&ancien_user, &ancienne_adresse, ancien_port);
    let nouveau = avash::secrets::account_id(&user, &adresse, port);
    if nouveau == ancien {
        return Ok(None);
    }
    // Un trousseau en panne n'est pas confondu avec « rien à déplacer ».
    // L'hôte est modifié ; on dit que le secret n'a pas suivi.
    let present = avash::secrets::charger(&ancien)
        .map_err(|e| pas_deplace(&e))?
        .is_some();
    if !present {
        return Ok(None);
    }
    // La cible peut DÉJÀ porter un mot de passe : repointer un hôte vers un
    // serveur où un autre hôte a mémorisé le sien ne doit pas l'écraser (le
    // secret est indexé par user@hôte:port, il appartient à la cible). Et
    // l'ancien ne s'oublie que si aucun autre alias ne le partage : deux alias
    // vers le même serveur le partagent, changer le port de l'un ne doit pas
    // l'effacer pour l'autre.
    let nouveau_occupe = avash::secrets::charger(&nouveau)
        .map_err(|e| pas_deplace(&e))?
        .is_some();
    let hotes = avash::parse_config_str(&conf);
    let partage_ancien = identifiant_encore_utilise(&conf, &hotes, host.alias.trim(), &ancien);
    let (copier, oublier) = plan_deplacement(partage_ancien, nouveau_occupe);
    if !copier {
        return Ok(None);
    }
    Ok(Some(Suivi {
        ancien,
        nouveau,
        oublier,
        consentement: ancienne_adresse != adresse || ancien_port != port,
    }))
}

fn pas_deplace(e: &dyn std::fmt::Display) -> String {
    format!("Hôte modifié, mais le mot de passe mémorisé n'a pas pu être déplacé : {e:#}")
}

/// Copie le secret vers le nouveau compte, puis oublie l'ancien si le plan
/// le dit. L'oubli n'a lieu qu'après une écriture réussie : un trousseau
/// verrouillé ou un D-Bus absent ne doit pas faire perdre le mot de passe.
pub(crate) fn deplacer_secret(suivi: &Suivi) -> Result<(), String> {
    let Some(secret) = avash::secrets::charger(&suivi.ancien).map_err(|e| pas_deplace(&e))? else {
        return Ok(());
    };
    avash::secrets::save(&suivi.nouveau, &secret)
        .map_err(|e| format!("Le mot de passe mémorisé n'a pas pu être déplacé : {e:#}"))?;
    if suivi.oublier {
        if let Err(e) = avash::secrets::forget(&suivi.ancien) {
            tracing::warn!("ancien secret non oublié après déplacement : {e:#}");
        }
    }
    Ok(())
}
