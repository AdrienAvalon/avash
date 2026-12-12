//! Un mot de passe mémorisé qui suivrait sa fiche vers un autre serveur.
//!
//! Le trousseau est indexé par compte (`utilisateur@hôte:port`). Modifier
//! l'adresse d'un hôte SSH ou d'un bureau distant déplace le secret vers le
//! nouveau compte, et la connexion suivante l'envoie à ce serveur. Quand
//! l'adresse, le port ou le protocole change, ce déplacement se décide dans
//! une boîte NATIVE : un script de la page qui repointerait une fiche ferait
//! sinon partir le mot de passe chez le serveur de son choix. Changer
//! seulement l'utilisateur, sur le même serveur, déplace sans question.

use crate::rdp_standard::{self, Boite};

/// La boîte : l'ancien compte, le nouveau, et ce que « reprendre » fait.
pub(crate) fn boite(ancien: &str, nouveau: &str, anglais: bool) -> Boite {
    let ancien = rdp_standard::sur_une_ligne(ancien, 300);
    let nouveau = rdp_standard::sur_une_ligne(nouveau, 300);
    if anglais {
        Boite::nouvelle(
            "Reuse the saved password?",
            format!(
                "A password is saved for {ancien}.\n\nThis entry now points to {nouveau}. \
                 If you reuse the password, Avash will send it to that server at the next \
                 connection.\n\nOnly reuse it if this is the same server under a new \
                 address. Otherwise the password will be asked for again."
            ),
            "Do not reuse",
            "Reuse the password",
            "Cancel",
        )
    } else {
        Boite::nouvelle(
            "Reprendre le mot de passe mémorisé ?",
            format!(
                "Un mot de passe est mémorisé pour {ancien}.\n\nCette fiche vise désormais \
                 {nouveau}. Si vous le reprenez, Avash l'enverra à ce serveur à la prochaine \
                 connexion.\n\nNe le reprenez que s'il s'agit du même serveur sous une autre \
                 adresse. Sinon, le mot de passe sera redemandé."
            ),
            "Ne pas le reprendre",
            "Reprendre le mot de passe",
            "Annuler",
        )
    }
}

/// Demande, dans une boîte native, si le mot de passe mémorisé pour `ancien`
/// peut servir pour `nouveau`. Rend `true` sur le seul bouton « reprendre ».
///
/// Toute autre issue refuse : Entrée, Échap, une boîte déjà ouverte, un refus
/// récent pour ce compte, ou l'absence du greffon de dialogue.
pub(crate) async fn consentir<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    ancien: &str,
    nouveau: &str,
    anglais: bool,
) -> bool {
    use tauri::Manager as _;
    let Some(rdp) = app.try_state::<crate::rdp::RdpStore>() else {
        return false;
    };
    let mut garde = match crate::rdp::reserver_boite(
        &rdp,
        &format!("secret {nouveau}"),
        std::time::Instant::now(),
    ) {
        Ok(g) => g,
        Err(e) => {
            tracing::info!("mot de passe mémorisé non repris : {e}");
            return false;
        }
    };
    let question = boite(ancien, nouveau, anglais);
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
    fn la_boite_nomme_les_deux_comptes_et_refuse_par_defaut() {
        use tauri_plugin_dialog::MessageDialogResult as R;
        for anglais in [false, true] {
            let b = boite("admin@10.0.0.5:22", "admin@essai.invalid:22", anglais);
            let texte = b.texte();
            assert!(texte.contains("admin@10.0.0.5:22"), "{texte}");
            assert!(texte.contains("admin@essai.invalid:22"), "{texte}");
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
        // Un nom venu d'ailleurs ne casse pas la boîte.
        let b = boite("a\n\n\nb", "c\x07d", false);
        assert!(b.texte().contains("a b") && b.texte().contains("cd"));
    }

    /// Sans greffon de dialogue, la réponse est un refus : aucune issue
    /// imprévue ne fait suivre le secret.
    #[tokio::test]
    async fn sans_boite_le_secret_ne_suit_pas() {
        let app = crate::commands::tests::app_de_test();
        assert!(!consentir(app.handle(), "a@h:22", "a@autre:22", false).await);
    }
}
