//! Tunnels SSH : définitions, démarrage, arrêt, état.

use super::{find_host, Target};
use avash::ssh::AvashSession;
use avash::tunnel::{Tunnel, TunnelDef, TunnelKind, TunnelSnapshot};
use avash::Verrou as _;
use std::collections::HashMap;
use std::sync::Mutex;

/// Tunnels ouverts, par identifiant de définition. Indépendants des onglets.
#[derive(Default)]
pub struct TunnelStore {
    pub inner: Mutex<HashMap<String, Tunnel>>,
    /// Tunnels dont l'ouverture est en cours, et ceux qu'on a arrêtés pendant.
    ///
    /// Pendant la connexion, le magasin ne contient rien pour cet
    /// identifiant : sans ce suivi, deux clics sur « relancer » passeraient
    /// tous deux et le perdant serait écrasé sans `close()` (socket et tâche
    /// survivantes), et un arrêt demandé pendant la connexion serait ignoré.
    ///
    /// `en_cours` porte, pour chaque identifiant, la génération de la dernière
    /// ouverture inscrite : deux « relancer »
    /// peuvent être en vol à la fois, et l'échec du premier ne doit pas effacer
    /// le second.
    pub en_cours: Mutex<HashMap<String, u64>>,
    pub annules: Mutex<std::collections::HashSet<String>>,
}

/// État d'un tunnel ouvert, tel que l'interface l'affiche.
#[derive(serde::Serialize)]
pub struct TunnelStatus {
    pub id: String,
    #[serde(flatten)]
    pub snapshot: TunnelSnapshot,
}

pub(crate) fn parse_kind(kind: &str) -> Result<TunnelKind, String> {
    match kind {
        "local" => Ok(TunnelKind::Local),
        "remote" => Ok(TunnelKind::Remote),
        "dynamic" => Ok(TunnelKind::Dynamic),
        other => Err(format!("Type de tunnel inconnu : {other}")),
    }
}

/// Définitions enregistrées, tous hôtes confondus.
#[tauri::command(async)]
pub fn tunnel_defs() -> Result<Vec<TunnelDef>, String> {
    avash::tunnel::load_defs().map_err(|e| e.to_string())
}

/// Crée (`id` absent) ou modifie une définition.
#[allow(clippy::too_many_arguments)]
#[tauri::command(async)]
pub fn tunnel_def_save(
    id: Option<String>,
    alias: String,
    kind: String,
    bind_port: u16,
    target_host: Option<String>,
    target_port: Option<u16>,
    name: Option<String>,
) -> Result<TunnelDef, String> {
    let kind = parse_kind(&kind)?;
    // L'hôte doit exister : un tunnel vers un alias fantôme échouerait plus
    // tard avec un message moins clair.
    find_host(&alias)?;
    let mut def = TunnelDef::new(
        &alias,
        kind,
        bind_port,
        target_host.as_deref().unwrap_or(""),
        target_port.unwrap_or(0),
        name.as_deref().unwrap_or(""),
    );
    if let Some(id) = id.filter(|i| !i.is_empty()) {
        def.id = id;
    }
    avash::tunnel::upsert_def_in(&avash::tunnel::defs_path(), def.clone())
        .map_err(|e| e.to_string())?;
    Ok(def)
}

/// Supprime une définition ; ferme d'abord le tunnel s'il tourne. Une
/// ouverture en vol est annulée comme par `tunnel_stop` : sans cela, elle
/// installerait un tunnel dont la définition n'existe plus, écoute locale
/// ouverte et aucune ligne pour l'arrêter.
#[tauri::command]
pub async fn tunnel_def_delete(
    tunnels: tauri::State<'_, TunnelStore>,
    id: String,
) -> Result<(), String> {
    let running = {
        let mut inner = tunnels.inner.verrou();
        let t = inner.remove(&id);
        if tunnels.en_cours.verrou().contains_key(&id) {
            tunnels.annules.verrou().insert(id.clone());
        }
        t
    };
    if let Some(t) = running {
        t.close().await;
    }
    avash::tunnel::remove_def_in(&avash::tunnel::defs_path(), &id).map_err(|e| e.to_string())?;
    Ok(())
}

/// L'ouverture d'un tunnel en vol, inscrite dans `en_cours` le temps de la
/// connexion.
///
/// La garde retire l'identifiant sur tous les chemins de sortie, échec et
/// abandon de la commande compris : sinon `en_cours` décrirait une ouverture
/// disparue et un `tunnel_stop` noterait une annulation pour rien. Le chemin
/// réussi la désarme sous le verrou
/// où il retire lui-même l'identifiant, pour ne pas effacer, en sortant,
/// l'ouverture d'un « relancer » arrivé entre-temps.
pub(crate) struct OuvertureEnCours<'a> {
    store: &'a TunnelStore,
    id: &'a str,
    generation: u64,
    en_vol: bool,
}

/// Générations des ouvertures de tunnel, uniques sur toute la vie du processus.
static GENERATION_OUVERTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl<'a> OuvertureEnCours<'a> {
    /// Inscrit une ouverture neuve, qui devient la dernière pour `id` ;
    /// l'annulation d'une ouverture précédente ne la vise pas. À appeler sous
    /// le verrou `inner` quand l'appelant le tient (ordre des verrous : `inner`,
    /// `en_cours`, `annules`).
    pub(crate) fn inscrire(store: &'a TunnelStore, id: &'a str) -> Self {
        let generation = GENERATION_OUVERTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        store.en_cours.verrou().insert(id.to_owned(), generation);
        store.annules.verrou().remove(id);
        Self {
            store,
            id,
            generation,
            en_vol: true,
        }
    }

    /// Un arrêt a-t-il été demandé depuis (l'appelant tient `inner`) ? Une
    /// ouverture plus récente déjà close a pu emporter la demande qui visait
    /// celle-ci : elle est dépassée, et ne doit rien installer.
    pub(crate) fn arretee(&self) -> bool {
        self.store.en_cours.verrou().get(self.id).is_none()
            || self.store.annules.verrou().contains(self.id)
    }

    /// Clôt l'ouverture (l'appelant tient `inner`) : si elle est la dernière
    /// inscrite, retire l'identifiant et consomme l'annulation ; sinon, une
    /// ouverture plus récente reste en vol et garde les deux. Rend `true` si
    /// un arrêt a été demandé pendant l'ouverture.
    pub(crate) fn clore(&mut self) -> bool {
        self.en_vol = false;
        let arretee = self.arretee();
        let mut en_cours = self.store.en_cours.verrou();
        if en_cours.get(self.id) == Some(&self.generation) {
            en_cours.remove(self.id);
            self.store.annules.verrou().remove(self.id);
        }
        arretee
    }
}

impl Drop for OuvertureEnCours<'_> {
    fn drop(&mut self) {
        if self.en_vol {
            let _inner = self.store.inner.verrou();
            self.clore();
        }
    }
}

const ARRETE_PENDANT_L_OUVERTURE: &str = "Tunnel arrêté pendant l'ouverture.";

/// Ouvre un tunnel. `password` suit la même convention que `pty_open` : les
/// marqueurs `PASSWORD_REQUIRED` (aucun mot de passe) et `PASSWORD_REFUSED`
/// (mot de passe refusé, le serveur en prend encore un) dans l'erreur invitent
/// l'interface à le demander puis à réessayer.
#[tauri::command]
pub async fn tunnel_start<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    tunnels: tauri::State<'_, TunnelStore>,
    id: String,
    password: Option<String>,
) -> Result<TunnelStatus, String> {
    // Inscrite avant la lecture du trousseau, qui peut attendre longtemps un
    // portefeuille à déverrouiller : arrêter le tunnel pendant ce temps l'annule.
    // Tout chemin qui sort sans l'installer retire l'ouverture en vol.
    let mut ouverture = {
        let _inner = tunnels.inner.verrou();
        OuvertureEnCours::inscrire(&tunnels, &id)
    };
    // Définitions (disque) et cible (trousseau) hors des fils du runtime.
    let cherche = id.clone();
    let (def, mut target, panne) = super::bloquant(move || {
        let def = avash::tunnel::load_defs()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|d| d.id == cherche)
            .ok_or_else(|| format!("Tunnel inconnu : {cherche}"))?;
        let (target, panne) = Target::depuis_alias(&def.alias)?;
        Ok((def, target, panne))
    })
    .await?;
    if let Some(m) = panne {
        super::signaler_trousseau_indisponible(&app, &m);
    }
    target.override_password(password);
    // Un tunnel déjà ouvert (ou mort) sous cet id est remplacé : c'est le
    // geste « relancer » de l'interface.
    let previous = {
        let mut inner = tunnels.inner.verrou();
        if ouverture.arretee() {
            // La garde reprend `inner` en tombant.
            drop(inner);
            return Err(ARRETE_PENDANT_L_OUVERTURE.to_owned());
        }
        inner.remove(&id)
    };
    if let Some(t) = previous {
        t.close().await;
    }
    // Par les rebonds, comme tous les autres chemins (open_on_target, run_command,
    // sftp_of) : un hôte en ProxyJump n'est pas joignable en direct.
    let session =
        AvashSession::connect_via(&target.jumps, &target.addr, target.port, &target.auth())
            .await
            // `{e:#}` : derrière un rebond, le contexte « Rebond hôte:port »
            // cacherait sinon le marqueur que l'interface guette.
            .map_err(|e| format!("{e:#}"))?;
    let tunnel = Tunnel::open(session, def)
        .await
        .map_err(|e| e.to_string())?;
    let snapshot = tunnel.snapshot();
    // Arrêt demandé pendant la connexion : on ferme ce qu'on vient d'ouvrir
    // plutôt que de l'installer contre la volonté de l'utilisateur. Et un
    // évincé (deux « relancer » simultanés) est fermé, pas seulement lâché.
    let evince = {
        let mut inner = tunnels.inner.verrou();
        if ouverture.clore() {
            Some(tunnel) // arrêté entre-temps : à fermer, pas à installer
        } else {
            inner.insert(id.clone(), tunnel)
        }
    };
    drop(ouverture);
    if let Some(t) = evince {
        t.close().await;
        if !tunnels.inner.verrou().contains_key(&id) {
            return Err(ARRETE_PENDANT_L_OUVERTURE.to_owned());
        }
    }
    Ok(TunnelStatus { id, snapshot })
}

#[tauri::command]
pub async fn tunnel_stop(tunnels: tauri::State<'_, TunnelStore>, id: String) -> Result<(), String> {
    let t = {
        let mut inner = tunnels.inner.verrou();
        let t = inner.remove(&id);
        // Une ouverture est en cours : on note l'arrêt pour que `tunnel_start` le
        // voie en arrivant, au lieu d'installer un tunnel que l'utilisateur vient
        // d'arrêter. Même si l'ancien, qu'elle relance, tourne encore.
        if tunnels.en_cours.verrou().contains_key(&id) {
            tunnels.annules.verrou().insert(id.clone());
        }
        t
    };
    if let Some(t) = t {
        t.close().await;
    }
    Ok(())
}

/// État de tous les tunnels ouverts (les morts inclus, marqués `alive: false`,
/// jusqu'à ce que l'utilisateur les relance ou les arrête).
#[tauri::command]
#[must_use]
pub fn tunnel_status(tunnels: tauri::State<'_, TunnelStore>) -> Vec<TunnelStatus> {
    tunnels
        .inner
        .verrou()
        .iter()
        .map(|(id, t)| TunnelStatus {
            id: id.clone(),
            snapshot: t.snapshot(),
        })
        .collect()
}

#[cfg(test)]
mod tests_suppression {
    use super::{tunnel_def_delete, OuvertureEnCours, TunnelStore};
    use crate::commands::tests::{app_de_test, with_ssh_config};
    use tauri::Manager as _;

    /// Supprimer une définition
    /// pendant l'ouverture de son tunnel annule celle-ci : `tunnel_start`
    /// fermera ce qu'il ouvre au lieu de l'installer sans définition.
    #[tokio::test]
    async fn une_definition_supprimee_pendant_l_ouverture_n_installe_rien() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        let store = app.state::<TunnelStore>();
        let mut ouverture = OuvertureEnCours::inscrire(&store, "t1");
        let _ = tunnel_def_delete(app.state::<TunnelStore>(), "t1".into()).await;
        assert!(
            ouverture.clore(),
            "l'ouverture en vol installera un tunnel sans définition"
        );
    }
}
