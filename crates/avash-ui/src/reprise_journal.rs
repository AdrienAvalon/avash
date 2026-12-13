//! Reprendre l'enregistrement des sessions, coupé par l'utilisateur.
//!
//! Couper l'enregistrement (pour toutes les sessions ou pour un hôte) ne
//! demande rien : c'est le choix le plus discret. Le reprendre se décide dans
//! une boîte NATIVE : un script de la page ne doit pas pouvoir rallumer en
//! silence l'enregistrement des frappes, mots de passe tapés compris, que
//! l'utilisateur a coupé.

use crate::rdp_standard::{self, Boite};

/// Pour qui l'enregistrement reprendrait : toutes les sessions, ou un hôte.
pub(crate) fn boite(alias: Option<&str>, anglais: bool) -> Boite {
    let alias = alias.map(|a| rdp_standard::sur_une_ligne(a, 200));
    if anglais {
        let (titre, qui) = match &alias {
            Some(a) => (
                "Record this host's sessions again?",
                format!("The sessions of “{a}”"),
            ),
            None => (
                "Record sessions again?",
                "The SSH and serial sessions".to_owned(),
            ),
        };
        Boite::nouvelle(
            titre,
            format!(
                "{qui} opened from now on will be recorded again on this computer, \
                 encrypted, keystrokes included (typed passwords are marked, not removed).\
                 \n\nSessions already open do not change."
            ),
            "Keep it off",
            "Record again",
            "Cancel",
        )
    } else {
        let (titre, qui) = match &alias {
            Some(a) => (
                "Reprendre l'enregistrement de cet hôte ?",
                format!("Les sessions de « {a} »"),
            ),
            None => (
                "Reprendre l'enregistrement des sessions ?",
                "Les sessions SSH et série".to_owned(),
            ),
        };
        Boite::nouvelle(
            titre,
            format!(
                "{qui} qui s'ouvriront ensuite seront de nouveau enregistrées sur cet \
                 ordinateur, chiffrées, frappes comprises (les mots de passe tapés sont \
                 marqués, pas retirés).\n\nLes sessions déjà ouvertes ne changent pas."
            ),
            "Laisser coupé",
            "Reprendre l'enregistrement",
            "Annuler",
        )
    }
}

/// Demande dans une boîte native si l'enregistrement reprend. Rend `true` sur
/// le seul bouton « reprendre » ; toute autre issue (Entrée, Échap, une boîte
/// déjà ouverte, un refus récent, pas de greffon de dialogue) laisse coupé.
pub(crate) async fn consentir<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    alias: Option<&str>,
    anglais: bool,
) -> bool {
    use tauri::Manager as _;
    let Some(rdp) = app.try_state::<crate::rdp::RdpStore>() else {
        return false;
    };
    let cible = format!("journal {}", alias.unwrap_or("*"));
    let mut garde = match crate::rdp::reserver_boite(&rdp, &cible, std::time::Instant::now()) {
        Ok(g) => g,
        Err(e) => {
            tracing::info!("enregistrement non repris : {e}");
            return false;
        }
    };
    let question = boite(alias, anglais);
    let reponse = crate::rdp::montrer_boite(app, &question).await;
    let oui = rdp_standard::lire_question(&question, &reponse).is_none();
    if !oui {
        garde.refusee();
    }
    oui
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_boite_nomme_l_hote_et_refuse_par_defaut() {
        use tauri_plugin_dialog::MessageDialogResult as R;
        for anglais in [false, true] {
            for alias in [None, Some("prod-web")] {
                let b = boite(alias, anglais);
                if let Some(a) = alias {
                    assert!(b.texte().contains(a), "{}", b.texte());
                }
                assert_eq!(
                    rdp_standard::lire_question(&b, &R::Custom(b.oui.clone())),
                    None
                );
                for refus in [
                    R::Custom(b.defaut.clone()),
                    R::Custom(b.fermeture.clone()),
                    R::Ok,
                    R::Yes,
                    R::Cancel,
                ] {
                    assert!(
                        rdp_standard::lire_question(&b, &refus).is_some(),
                        "{refus:?}"
                    );
                }
            }
        }
        // Un alias venu d'ailleurs ne casse pas la boîte.
        assert!(boite(Some("a\n\n\nb\x07"), false).texte().contains("a b"));
    }

    /// Sans greffon de dialogue, la réponse est un refus : l'enregistrement
    /// reste coupé.
    #[tokio::test]
    async fn sans_boite_l_enregistrement_reste_coupe() {
        let app = crate::commands::tests::app_de_test();
        assert!(!consentir(app.handle(), None, false).await);
        assert!(!consentir(app.handle(), Some("prod"), true).await);
    }
}
