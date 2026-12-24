//! Clé d'hôte SSH changée : la question, ses textes et le remplacement de
//! l'ancienne clé, côté natif.
//!
//! Une commande de la page qui remplacerait la clé d'un hôte sur simple appel
//! lèverait la vérification pour qui tient à la fois la page et le réseau. Comme pour la
//! sécurité RDP standard (`rdp_standard`), la question naît de l'échec d'une
//! ouverture sur le marqueur du cœur, jamais d'un argument de la page ; la
//! réponse vient d'une boîte native ; le remplacement ne porte que sur l'hôte et
//! le port de la question, une fois, et ne met à la place de l'ancienne clé que
//! celle dont la boîte a montré l'empreinte.

use avash::Verrou as _;
use std::collections::HashMap;
use std::sync::Mutex;

use crate::rdp_standard::{self, Boite};

/// Une question n'attend pas indéfiniment sa réponse.
pub(crate) const VALIDITE: std::time::Duration = std::time::Duration::from_secs(600);

/// Ce qui suit le marqueur dans le message du cœur (`avash::ssh`, refus d'une
/// clé changée). Contrat entre les deux crates : voir le test
/// `la_question_nait_du_message_du_coeur`.
const PREFIXE: &str = " LA CLÉ D'HÔTE A CHANGÉ pour ";
const AVANT_EMPREINTE: &str = "Nouvelle empreinte présentée :\n";
const AVANT_LIGNE: &str = "Ancienne clé : ligne ";

/// La question en attente pour un onglet : l'hôte et le port dont la clé a
/// changé (le serveur visé ou l'un de ses rebonds), tels que le cœur les a
/// écrits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Question {
    pub(crate) hote: String,
    pub(crate) port: u16,
    /// Empreinte SHA-256 de la clé présentée, si le message la portait.
    pub(crate) empreinte: Option<String>,
    /// Ligne de l'ancienne clé dans `~/.ssh/known_hosts`.
    pub(crate) ligne: Option<usize>,
}

/// Une empreinte telle que le cœur l'écrit : `SHA256:` puis du base64.
fn empreinte_valide(e: &str) -> bool {
    e.strip_prefix("SHA256:").is_some_and(|b| {
        !b.is_empty()
            && b.len() <= 64
            && b.bytes()
                .all(|o| o.is_ascii_alphanumeric() || matches!(o, b'+' | b'/' | b'='))
    })
}

/// L'échec d'une ouverture pose-t-il la question ? Oui s'il porte le marqueur
/// du cœur suivi de son texte, qui nomme l'hôte et le port. Un serveur ne peut
/// pas écrire ce marqueur : le cœur le retire de tout texte venu d'en face
/// (`avash::ssh::texte_distant_sur`).
pub(crate) fn question_depuis_erreur(erreur: &str) -> Option<Question> {
    let (_, suite) = erreur.split_once(avash::ssh::HOST_KEY_CHANGED)?;
    let suite = suite.strip_prefix(PREFIXE)?;
    let (cible, reste) = suite.split_once(".\n")?;
    let (hote, port) = cible.rsplit_once(':')?;
    let port = port.parse::<u16>().ok()?;
    if hote.is_empty() || hote.len() > 255 || hote.chars().any(|c| c.is_control() || c == ' ') {
        return None;
    }
    let empreinte = reste
        .split_once(AVANT_EMPREINTE)
        .and_then(|(_, r)| r.lines().next())
        .map(str::trim)
        .filter(|e| empreinte_valide(e))
        .map(str::to_owned);
    let ligne = reste
        .split_once(AVANT_LIGNE)
        .and_then(|(_, r)| r.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|n| n.parse::<usize>().ok());
    Some(Question {
        hote: hote.to_owned(),
        port,
        empreinte,
        ligne,
    })
}

/// Les questions en attente, par onglet. Géré par l'application.
#[derive(Default)]
pub struct QuestionsCleHote {
    inner: Mutex<HashMap<u64, (Question, std::time::Instant)>>,
}

impl QuestionsCleHote {
    /// Retient la question que pose l'échec `erreur` de l'ouverture de
    /// l'onglet `id`, ou oublie celle d'une tentative précédente.
    pub(crate) fn retenir_depuis_erreur(&self, id: u64, erreur: &str) {
        let mut inner = self.inner.verrou();
        match question_depuis_erreur(erreur) {
            Some(q) => {
                inner.insert(id, (q, std::time::Instant::now()));
            }
            None => {
                inner.remove(&id);
            }
        }
    }

    /// Oublie la question de l'onglet `id` (nouvelle ouverture).
    pub(crate) fn oublier(&self, id: u64) {
        self.inner.verrou().remove(&id);
    }

    /// La question en attente pour l'onglet `id`, si elle vaut encore.
    pub(crate) fn question(&self, id: u64) -> Option<Question> {
        self.question_a(id, std::time::Instant::now())
    }

    fn question_a(&self, id: u64, maintenant: std::time::Instant) -> Option<Question> {
        let mut inner = self.inner.verrou();
        inner.retain(|_, (_, posee)| maintenant.duration_since(*posee) <= VALIDITE);
        inner.get(&id).map(|(q, _)| q.clone())
    }

    /// Toutes les questions (rechargement de la page).
    pub(crate) fn vider(&self) {
        self.inner.verrou().clear();
    }
}

/// La boîte : ce que l'accord fait, dit sans détour, et l'empreinte présentée.
/// Seul le bouton du milieu accepte ; Entrée et Échap gardent l'ancienne clé.
pub(crate) fn boite_question(q: &Question, anglais: bool) -> Boite {
    let cible = rdp_standard::sur_une_ligne(&format!("{}:{}", q.hote, q.port), 270);
    let empreinte = q.empreinte.as_deref();
    if anglais {
        let ligne = q.ligne.map_or_else(String::new, |n| {
            format!(" (line {n} of ~/.ssh/known_hosts)")
        });
        Boite::nouvelle(
            "Host key changed",
            format!(
                "The SSH host key of {cible} has changed{ligne}.\n\n\
                 Either the server was reinstalled, or someone is intercepting the \
                 connection. Accepting puts the key below in place of the old one: if \
                 the server then presents yet another key, the connection is refused.\n\n\
                 New fingerprint presented:\n{}\n\n\
                 Only continue if the server's administrator confirmed this change, \
                 fingerprint included.",
                empreinte.unwrap_or("(not read)")
            ),
            "Keep the old key",
            "Accept the new key",
            "Cancel",
        )
    } else {
        let ligne = q.ligne.map_or_else(String::new, |n| {
            format!(" (ligne {n} de ~/.ssh/known_hosts)")
        });
        Boite::nouvelle(
            "Clé d'hôte changée",
            format!(
                "La clé d'hôte SSH de {cible} a changé{ligne}.\n\n\
                 Soit le serveur a été réinstallé, soit quelqu'un intercepte la \
                 connexion. Accepter met la clé ci-dessous à la place de l'ancienne : si \
                 le serveur en présente encore une autre, la connexion sera refusée.\n\n\
                 Nouvelle empreinte présentée :\n{}\n\n\
                 Ne continuez que si l'administrateur du serveur vous a confirmé ce \
                 changement, empreinte comprise.",
                empreinte.unwrap_or("(non lue)")
            ),
            "Garder l'ancienne clé",
            "Accepter la nouvelle clé",
            "Annuler",
        )
    }
}

/// Met la clé que la boîte a montrée à la place de l'ancienne, après l'accord.
pub(crate) fn accepter_la_cle_montree(q: &Question) -> Result<usize, String> {
    let empreinte = q.empreinte.as_deref().unwrap_or_default();
    avash::ssh::accepter_cle_presentee(&q.hote, q.port, empreinte).map_err(|e| format!("{e:#}"))
}

/// Pose, dans une boîte NATIVE, la question de la clé d'hôte changée pour
/// l'onglet `id`, dont l'ouverture vient d'échouer sur le marqueur du cœur.
/// Rend `true` si l'utilisateur a accepté la nouvelle clé, et qu'elle a pris la
/// place de l'ancienne : la page peut alors rappeler l'ouverture.
///
/// La page peut demander la boîte, pas y répondre : ni l'hôte, ni le texte,
/// ni la réponse ne viennent d'elle. Une boîte de consentement à la fois pour
/// toute l'application, et un répit après un refus (`rdp::reserver_boite`).
/// La question ne sert qu'une fois, quelle que soit la réponse.
#[tauri::command]
pub async fn ssh_accord_cle_changee<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    id: u64,
    anglais: Option<bool>,
) -> Result<bool, String> {
    use tauri::Manager as _;
    let questions = app.state::<QuestionsCleHote>();
    let q = questions
        .question(id)
        .ok_or("Aucune clé d'hôte changée n'est en attente pour cet onglet.")?;
    let rdp = app.state::<crate::rdp::RdpStore>();
    let mut garde = crate::rdp::reserver_boite(
        &rdp,
        &format!("clé {}:{}", q.hote, q.port),
        std::time::Instant::now(),
    )?;
    let boite = boite_question(&q, anglais == Some(true));
    let reponse = crate::rdp::montrer_boite(&app, &boite).await;
    questions.oublier(id);
    if rdp_standard::lire_question(&boite, &reponse).is_some() {
        garde.refusee();
        return Ok(false);
    }
    drop(garde);
    crate::commands::bloquant(move || accepter_la_cle_montree(&q)).await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le message tel que le cœur l'écrit (`avash::ssh`, verdict
    /// `VerdictCle::Changee`), précédé du contexte d'un rebond.
    fn message(hote_port: &str) -> String {
        format!(
            "Rebond bastion:22: {} LA CLÉ D'HÔTE A CHANGÉ pour {hote_port}.\n\n\
             Soit le serveur a été réinstallé, soit quelqu'un intercepte la connexion.\n\n\
             Nouvelle empreinte présentée :\nSHA256:q5lI0pX0v2ShtDx3Hm4p8vV3cU6zz3iXy4YtWm7Fq9k\n\n\
             Ancienne clé : ligne 7 de ~/.ssh/known_hosts.",
            avash::ssh::HOST_KEY_CHANGED
        )
    }

    #[test]
    fn la_question_nait_du_message_du_coeur() {
        let q = question_depuis_erreur(&message("10.0.0.7:2222")).unwrap();
        assert_eq!(
            q,
            Question {
                hote: "10.0.0.7".into(),
                port: 2222,
                empreinte: Some("SHA256:q5lI0pX0v2ShtDx3Hm4p8vV3cU6zz3iXy4YtWm7Fq9k".into()),
                ligne: Some(7),
            }
        );
        let v6 = question_depuis_erreur(&message("fe80::1:22")).unwrap();
        assert_eq!((v6.hote.as_str(), v6.port), ("fe80::1", 22));
        let nom = question_depuis_erreur(&message("srv.essai.invalid:22")).unwrap();
        assert_eq!(nom.hote, "srv.essai.invalid");
    }

    #[test]
    fn sans_le_texte_du_coeur_aucune_question() {
        assert!(question_depuis_erreur("Connexion refusée").is_none());
        assert!(question_depuis_erreur("[AVASH_HOST_KEY_CHANGED] la clé a changé").is_none());
        assert!(question_depuis_erreur(&message("sans-port")).is_none());
        assert!(question_depuis_erreur(&message("a b:22")).is_none());
        // Une empreinte abîmée ne passe pas dans la boîte.
        let abimee = message("h:22").replace("SHA256:q5lI", "SHA256:<b>");
        assert_eq!(question_depuis_erreur(&abimee).unwrap().empreinte, None);
    }

    #[test]
    fn une_question_par_onglet_qui_expire_et_se_vide() {
        let q = QuestionsCleHote::default();
        q.retenir_depuis_erreur(1, &message("10.0.0.7:22"));
        assert_eq!(q.question(1).unwrap().hote, "10.0.0.7");
        assert!(q.question(2).is_none());
        // Un autre échec sur le même onglet l'oublie.
        q.retenir_depuis_erreur(1, "mot de passe refusé");
        assert!(q.question(1).is_none());
        q.retenir_depuis_erreur(1, &message("10.0.0.7:22"));
        let tard = std::time::Instant::now() + VALIDITE + std::time::Duration::from_secs(1);
        assert!(
            q.question_a(1, tard).is_none(),
            "question expirée encore servie"
        );
        q.retenir_depuis_erreur(3, &message("10.0.0.7:22"));
        q.vider();
        assert!(q.question(3).is_none());
    }

    #[test]
    fn la_boite_dit_ce_que_l_accord_fait_et_refuse_par_defaut() {
        use tauri_plugin_dialog::MessageDialogResult as R;
        let q = question_depuis_erreur(&message("10.0.0.7:22")).unwrap();
        for anglais in [false, true] {
            let b = boite_question(&q, anglais);
            let texte = b.texte();
            assert!(texte.contains("10.0.0.7:22"), "{texte}");
            assert!(texte.contains("SHA256:q5lI0pX0"), "{texte}");
            assert!(
                texte.contains(if anglais {
                    "is refused"
                } else {
                    "sera refusée"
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
                R::Yes,
                R::Cancel,
            ] {
                assert!(
                    rdp_standard::lire_question(&b, &refus).is_some(),
                    "{refus:?}"
                );
            }
            assert!(b.oui != b.defaut && b.oui != b.fermeture && b.defaut != b.fermeture);
        }
    }
}
