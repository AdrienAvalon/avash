//! Gérer plusieurs hôtes à la fois, et annuler.
//!
//! Supprimer ou ranger un lot passe entier ou pas du tout, et se défait
//! pendant [`DELAI`] (voir `avash::annulation`). Les mots de passe des hôtes
//! supprimés quittent le trousseau tout de suite ; ils restent en mémoire,
//! effacés à leur libération, le temps que dure l'annulation.

use super::{bloquant, identifiant_encore_utilise};
use avash::annulation::{avec_copie, Copie};
use avash::avis::Avis;
use avash::secrets::Zeroizing;
use avash::Verrou as _;
use std::path::PathBuf;
use std::time::Duration;

/// Le temps laissé pour annuler. Au-delà, copies et mots de passe sont effacés.
const DELAI: Duration = Duration::from_secs(30);

struct Annulable {
    id: u64,
    copie: Copie,
    /// Compte du trousseau et mot de passe des hôtes supprimés, ou modifiés.
    secrets: Vec<(String, Zeroizing<String>)>,
    /// Celui qu'une modification a copié sous un nouveau compte, à y reprendre.
    copie_de_secret: Option<(String, Zeroizing<String>)>,
}

/// La dernière opération, seule annulable : défaire une plus ancienne
/// passerait par-dessus celles qui l'ont suivie.
static DERNIERE: std::sync::Mutex<Option<Annulable>> = std::sync::Mutex::new(None);

static SUIVANTE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Ce qu'une opération rend au front.
#[derive(Debug, serde::Serialize)]
pub struct Operation {
    /// Ce qu'attend `operation_annuler` ; absent si rien n'a changé.
    pub id: Option<u64>,
    /// L'opération a réussi, mais un mot de passe n'a pas pu être oublié.
    pub avis: Option<String>,
    /// Ce que l'opération réussie laisse à dire ; la page en compose la phrase.
    pub alertes: Vec<Avis>,
}

fn fichiers() -> Vec<PathBuf> {
    vec![
        avash::ssh_config_path(),
        avash::rdphost::hosts_path(),
        avash::folders::folders_path(),
    ]
}

/// Retient l'opération jusqu'à la suivante, ou [`DELAI`].
pub(crate) fn retenir(
    copie: Copie,
    secrets: Vec<(String, Zeroizing<String>)>,
    copie_de_secret: Option<(String, Zeroizing<String>)>,
) -> Option<u64> {
    if copie.est_vide() {
        return None;
    }
    let id = SUIVANTE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    *DERNIERE.verrou() = Some(Annulable {
        id,
        copie,
        secrets,
        copie_de_secret,
    });
    std::thread::spawn(move || {
        std::thread::sleep(DELAI);
        let mut derniere = DERNIERE.verrou();
        if derniere.as_ref().is_some_and(|a| a.id == id) {
            *derniere = None;
        }
    });
    Some(id)
}

/// Les comptes du trousseau que seuls les hôtes de `alias` et `bureaux`
/// emploient : un compte partagé avec un hôte qui reste n'est pas oublié.
fn comptes_propres(alias: &[String], bureaux: &[String]) -> Vec<String> {
    let mut comptes = Vec::new();
    let conf = avash::configuration_resolue().unwrap_or_default();
    let restants: Vec<avash::SshHost> = avash::parse_config_str(&conf)
        .into_iter()
        .filter(|h| !alias.contains(&h.alias))
        .collect();
    for a in alias {
        for id in super::comptes_a_oublier(&conf, a, alias) {
            if !identifiant_encore_utilise(&conf, &restants, a, &id) {
                comptes.push(id);
            }
        }
    }
    let tous = avash::rdphost::load_hosts().unwrap_or_default();
    let (partent, restent): (Vec<_>, Vec<_>) =
        tous.into_iter().partition(|h| bureaux.contains(&h.id));
    for h in partent {
        let compte = h.compte_trousseau();
        if !restent.iter().any(|r| r.compte_trousseau() == compte) {
            comptes.push(compte);
        }
    }
    comptes.sort();
    comptes.dedup();
    comptes
}

fn supprimer(
    alias: &[String],
    bureaux: &[String],
    dossier: Option<&str>,
) -> Result<Operation, String> {
    // Lus avant : après, ces hôtes n'existent plus et leurs comptes non plus.
    let comptes = comptes_propres(alias, bureaux);
    let (alertes, copie) = avec_copie(&fichiers(), || {
        avash::rdphost::remove_hosts_in(&avash::rdphost::hosts_path(), bureaux)?;
        let alertes = avash::remove_hosts(alias)?;
        if let Some(d) = dossier {
            avash::folders::remove_in(&avash::folders::folders_path(), d)?;
            avash::reglages_dossier::oublier_at(&avash::ssh_config_path(), d)?;
        }
        Ok(alertes)
    })
    .map_err(|e| format!("{e:#}"))?;
    // Les secrets ne partent qu'une fois les hôtes supprimés.
    let mut secrets = Vec::new();
    let mut echecs = 0;
    for compte in comptes {
        if let Some(mdp) = avash::secrets::load(&compte) {
            secrets.push((compte.clone(), Zeroizing::new(mdp)));
        }
        if let Err(e) = avash::secrets::forget(&compte) {
            tracing::warn!("secret non oublié après suppression d'un hôte : {e:#}");
            echecs += 1;
        }
    }
    Ok(Operation {
        id: retenir(copie, secrets, None),
        avis: (echecs > 0).then(|| {
            "Hôtes supprimés, mais un mot de passe mémorisé n'a pas pu être oublié.".to_owned()
        }),
        alertes,
    })
}

/// Ce qui passe par ces hôtes : la page le dit avant de les supprimer.
#[tauri::command]
pub async fn hotes_cites(alias: Vec<String>) -> Result<avash::citations::Citations, String> {
    bloquant(move || avash::citations::citations(&alias).map_err(|e| format!("{e:#}"))).await
}

/// Supprime des hôtes SSH (par alias) et des bureaux (par identifiant).
#[tauri::command]
pub async fn hotes_supprimer(
    alias: Vec<String>,
    bureaux: Vec<String>,
) -> Result<Operation, String> {
    bloquant(move || supprimer(&alias, &bureaux, None)).await
}

/// Range des hôtes SSH et des bureaux dans un dossier ; vide, ils en sortent.
#[tauri::command]
pub async fn hotes_ranger(
    alias: Vec<String>,
    bureaux: Vec<String>,
    dossier: String,
) -> Result<Operation, String> {
    bloquant(move || {
        let ((), copie) = avec_copie(&fichiers(), || {
            avash::folders::ranger(
                &avash::ssh_config_path(),
                &avash::rdphost::hosts_path(),
                &avash::folders::folders_path(),
                &alias,
                &bureaux,
                &dossier,
            )
        })
        .map_err(|e| format!("{e:#}"))?;
        Ok(Operation {
            id: retenir(copie, Vec::new(), None),
            avis: None,
            alertes: Vec::new(),
        })
    })
    .await
}

/// Supprime un dossier et ses sous-dossiers. Ses hôtes reviennent à la racine,
/// ou partent avec lui si `avec_hotes`.
#[tauri::command]
pub async fn dossier_supprimer(chemin: String, avec_hotes: bool) -> Result<Operation, String> {
    bloquant(move || {
        let chemin = avash::folders::normalize(&chemin);
        if chemin.is_empty() {
            return Err("Dossier invalide.".to_owned());
        }
        if avec_hotes {
            let dedans = |d: &str| avash::folders::is_under(&avash::folders::normalize(d), &chemin);
            let conf = avash::configuration_resolue().map_err(|e| format!("{e:#}"))?;
            // Résolus, comme dans la liste : un hôte dont le bloc porte un `Include`
            // a son dossier derrière lui. `remove_hosts` le refuse en le disant.
            let alias: Vec<String> = avash::hotes_resolus(&conf)
                .into_iter()
                .filter(|h| dedans(&h.folder))
                .map(|h| h.alias)
                .collect();
            let bureaux: Vec<String> = avash::rdphost::load_hosts()
                .map_err(|e| format!("{e:#}"))?
                .into_iter()
                .filter(|h| dedans(&h.folder))
                .map(|h| h.id)
                .collect();
            return supprimer(&alias, &bureaux, Some(&chemin));
        }
        let (_, copie) = avec_copie(&fichiers(), || {
            avash::folders::delete_core(
                &avash::ssh_config_path(),
                &avash::rdphost::hosts_path(),
                &avash::folders::folders_path(),
                &chemin,
            )
        })
        .map_err(|e| format!("{e:#}"))?;
        Ok(Operation {
            id: retenir(copie, Vec::new(), None),
            avis: None,
            alertes: Vec::new(),
        })
    })
    .await
}

/// Les réglages SSH d'un dossier, ce qu'il tient de ses parents et les hôtes
/// concernés.
#[tauri::command]
pub async fn dossier_reglages(chemin: String) -> Result<avash::reglages_dossier::Etat, String> {
    bloquant(move || {
        avash::reglages_dossier::etat_at(&avash::ssh_config_path(), &chemin)
            .map_err(|e| format!("{e:#}"))
    })
    .await
}

/// Définit les réglages SSH d'un dossier ; une valeur vide les retire. Aucun
/// mot de passe mémorisé ne bouge : il reste celui du compte qui l'a reçu.
#[tauri::command]
pub async fn dossier_regler(
    chemin: String,
    user: String,
    key_path: String,
    proxy_jump: String,
) -> Result<Operation, String> {
    bloquant(move || regler(&chemin, &user, &key_path, &proxy_jump)).await
}

fn regler(chemin: &str, user: &str, cle: &str, rebond: &str) -> Result<Operation, String> {
    let (suivante, copie) = avec_copie(&fichiers(), || {
        avash::reglages_dossier::regler_at(&avash::ssh_config_path(), chemin, user, cle, rebond)
    })
    .map_err(|e| format!("{e:#}"))?;
    Ok(Operation {
        id: retenir(copie, Vec::new(), None),
        avis: None,
        alertes: suivante.into_iter().collect(),
    })
}

/// Défait l'opération `id`, si c'est encore la dernière. Rend ce qui n'a pas pu
/// revenir avec les fichiers : un mot de passe.
#[tauri::command]
pub async fn operation_annuler(id: u64) -> Result<Option<String>, String> {
    bloquant(move || annuler(id)).await
}

fn annuler(id: u64) -> Result<Option<String>, String> {
    let Some(op) = DERNIERE.verrou().take_if(|a| a.id == id) else {
        return Err(
            "Trop tard pour annuler : le délai est passé, ou une autre opération a suivi."
                .to_owned(),
        );
    };
    op.copie.defaire().map_err(|e| format!("{e:#}"))?;
    if let Some((compte, mdp)) = &op.copie_de_secret {
        reprendre_un_secret(compte, mdp);
    }
    let mut perdus = 0;
    for (compte, mdp) in &op.secrets {
        // Un mot de passe mémorisé depuis est plus récent : il reste.
        if matches!(avash::secrets::charger(compte), Ok(Some(_))) {
            continue;
        }
        if let Err(e) = avash::secrets::save(compte, mdp) {
            tracing::warn!("mot de passe non rendu au trousseau après une annulation : {e:#}");
            perdus += 1;
        }
    }
    // Les fichiers sont revenus : ce n'est pas un échec, sans quoi la page croirait
    // l'hôte resté sous son nouveau nom.
    Ok((perdus > 0).then(|| {
        "Hôtes rétablis, mais un mot de passe n'a pas pu être rendu au trousseau : il sera redemandé."
            .to_owned()
    }))
}

/// Retire du trousseau la copie qu'une modification annulée y avait faite, sauf si
/// son mot de passe a changé depuis. Le compte n'en avait pas : un autre hôte qui
/// l'emploie ne perd rien, et enverrait sinon celui d'un autre serveur.
fn reprendre_un_secret(compte: &str, mdp: &str) {
    let intact = matches!(avash::secrets::charger(compte), Ok(Some(lu)) if lu.as_str() == mdp);
    if intact {
        if let Err(e) = avash::secrets::forget(compte) {
            tracing::warn!("mot de passe copié non repris après une annulation : {e:#}");
        }
    }
}

#[cfg(test)]
#[path = "tests_gestion.rs"]
mod tests;
