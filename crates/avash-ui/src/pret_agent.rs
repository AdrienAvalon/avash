//! Prêt de l'agent SSH du poste à un hôte source (copie directe) : l'accord,
//! côté natif.
//!
//! Pendant une copie directe, l'hôte source fait signer l'agent du poste : il
//! peut alors s'authentifier partout où les clés de l'utilisateur ouvrent,
//! machines absentes d'Avash comprises. Ce prêt ne se décide pas par un
//! booléen de la page : il s'accorde dans une boîte NATIVE, pour un hôte
//! source (voir [`crate::machine`]), jusqu'à la fermeture d'Avash. L'exécuteur des
//! commandes à agent prêté (`commands::executeur`) refuse toute commande pour
//! un hôte sans cet accord, quoi que la page demande.

use avash::Verrou as _;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use crate::rdp_standard::{self, Boite};

/// Les hôtes sources (le nom de leur [`crate::machine::Machine`]) auxquels l'utilisateur a accepté de
/// prêter l'agent, pour la durée du processus. Géré par l'application ;
/// l'exécuteur de chaque session en garde une copie.
#[derive(Default, Clone)]
pub struct AccordsAgent(Arc<Mutex<HashSet<String>>>);

impl AccordsAgent {
    /// L'agent peut-il être prêté à cet hôte ?
    #[must_use]
    pub(crate) fn accorde(&self, cle: &str) -> bool {
        self.0.verrou().contains(cle)
    }

    /// Retient l'accord donné dans la boîte native. Pas une commande.
    pub(crate) fn accorder(&self, cle: String) {
        self.0.verrou().insert(cle);
    }
}

/// Ce que rend l'exécuteur quand l'agent n'a pas été prêté à cet hôte.
pub(crate) const REFUS: &str =
    "Copie directe refusée : le prêt de l'agent SSH à cet hôte n'a pas été accordé.";

/// La boîte : ce que le prêt permet à l'hôte source, dit sans détour.
pub(crate) fn boite(source: &str, anglais: bool) -> Boite {
    let source = rdp_standard::sur_une_ligne(source, 300);
    if anglais {
        Boite::nouvelle(
            "Lend the SSH agent?",
            format!(
                "A direct copy runs scp on {source}, which then authenticates with your \
                 workstation's SSH agent.\n\nWhile a command runs, this server can use your \
                 keys to sign in anywhere they open, including machines unknown to Avash. \
                 Only accept for a server you administer.\n\nThe consent holds for this host \
                 until Avash is closed."
            ),
            "Do not lend",
            "Lend the agent",
            "Cancel",
        )
    } else {
        Boite::nouvelle(
            "Prêter l'agent SSH ?",
            format!(
                "Une copie directe lance scp sur {source}, qui s'authentifie alors avec \
                 l'agent SSH du poste.\n\nPendant chaque commande, ce serveur peut se servir \
                 de vos clés pour se connecter partout où elles ouvrent, y compris sur des \
                 machines inconnues d'Avash. N'acceptez que pour un serveur que vous \
                 administrez.\n\nL'accord vaut pour cet hôte jusqu'à la fermeture d'Avash."
            ),
            "Ne pas prêter",
            "Prêter l'agent",
            "Annuler",
        )
    }
}

/// Demande, dans une boîte NATIVE, le prêt de l'agent du poste à l'hôte de
/// la session `id` (la source d'une copie directe). Rend `true` si l'accord
/// est donné ou l'était déjà pour cet hôte.
///
/// La page peut demander la boîte, pas y répondre ; une boîte de
/// consentement à la fois et un répit après un refus (`rdp::reserver_boite`).
///
/// `id_cible` : une copie directe qui sera refusée se dit avant la question.
#[tauri::command]
pub async fn ssh_accord_pret_agent<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: tauri::State<'_, crate::commands::SessionStore>,
    id: u64,
    id_cible: Option<u64>,
    anglais: Option<bool>,
) -> Result<bool, String> {
    use tauri::Manager as _;
    let cle = {
        let store = state.inner.verrou();
        let session = |id: u64| {
            store
                .get(&id)
                .ok_or_else(|| format!("Session {id} inconnue"))
        };
        if let Some(cible) = id_cible {
            crate::commands::cle_exigee(session(cible)?)?;
        }
        session(id)?.machine.nom().to_owned()
    };
    let accords = app.state::<AccordsAgent>();
    if accords.accorde(&cle) {
        return Ok(true);
    }
    let rdp = app.state::<crate::rdp::RdpStore>();
    let mut garde =
        crate::rdp::reserver_boite(&rdp, &format!("agent {cle}"), std::time::Instant::now())?;
    let question = boite(&cle, anglais == Some(true));
    let reponse = crate::rdp::montrer_boite(&app, &question).await;
    if rdp_standard::lire_question(&question, &reponse).is_some() {
        garde.refusee();
        return Ok(false);
    }
    accords.accorder(cle);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::tests::{app_de_test, poignee};
    use crate::commands::{enregistrer_session, SessionStore};
    use crate::machine::Machine;
    use tauri::Manager as _;

    #[test]
    fn la_boite_dit_ce_que_le_pret_permet_et_refuse_par_defaut() {
        use tauri_plugin_dialog::MessageDialogResult as R;
        for anglais in [false, true] {
            let b = boite("admin@10.0.0.5:22", anglais);
            let texte = b.texte();
            assert!(texte.contains("admin@10.0.0.5:22"), "{texte}");
            assert!(
                texte.contains(if anglais {
                    "anywhere they open"
                } else {
                    "partout où elles ouvrent"
                }),
                "{texte}"
            );
            assert_eq!(
                rdp_standard::lire_question(&b, &R::Custom(b.oui.clone())),
                None
            );
            for refus in [
                R::Custom(b.defaut.clone()),
                R::Custom(b.fermeture.clone()),
                R::Ok,
                R::Cancel,
            ] {
                assert!(
                    rdp_standard::lire_question(&b, &refus).is_some(),
                    "{refus:?}"
                );
            }
        }
    }

    /// Sans boîte native (application de test : refus), l'accord n'est pas
    /// donné ; une fois donné, il vaut pour cet hôte et pour lui seul.
    #[tokio::test]
    async fn le_pret_de_l_agent_ne_s_accorde_que_dans_la_boite_native() {
        let app = app_de_test();
        let mut h = poignee(1);
        h.machine = Machine::nouvelle("admin", "10.0.0.5", 22, None, &[], false);
        enregistrer_session(&app.state::<SessionStore>(), 1, h).unwrap();
        let demander = |id, cible| {
            ssh_accord_pret_agent(
                app.handle().clone(),
                app.state::<SessionStore>(),
                id,
                cible,
                None,
            )
        };
        assert!(!demander(1, None).await.unwrap());
        let accords = app.state::<AccordsAgent>();
        assert!(!accords.accorde("admin@10.0.0.5:22"));
        accords.accorder("admin@10.0.0.5:22".to_owned());
        assert!(demander(1, None).await.unwrap());
        assert!(demander(9, None).await.is_err());
        // Une machine de même adresse, derrière un bastion : une autre question.
        let mut autre = poignee(2);
        autre.machine = Machine::nouvelle("admin", "10.0.0.5", 22, Some("site-b"), &[], false);
        enregistrer_session(&app.state::<SessionStore>(), 2, autre).unwrap();
        assert_ne!(demander(2, None).await, Ok(true));
        // Une copie que la cible fera refuser se dit sans poser la question.
        let e = demander(1, Some(2)).await.unwrap_err();
        assert!(e.contains("clé d'hôte"), "{e}");
    }
}
