//! Consentement à la sécurité RDP standard (ticket #212) : la question, ses
//! textes et l'accord, côté natif.
//!
//! Relecture adverse du 3 décembre 2026 (M1). La question était une boîte
//! HTML et l'accord un argument de `rdp_open` : un script de la webview
//! pouvait lancer un bureau enregistré, dont le mot de passe est lu ici, en
//! RC4 vers un serveur non authentifié, ou inscrire l'accord dans la fiche,
//! sans que personne ait rien vu. Même remède que pour la réception de
//! fichiers (`rdp_reception`) : la boîte est native, la page peut la demander
//! mais pas y répondre, et l'accord reste dans ce processus. Il n'atteint le
//! processus RDP que par `ouvrir_avec`, pour l'hôte de la question, une fois.

use tauri_plugin_dialog::MessageDialogResult;

/// Marqueur du processus RDP : le serveur ne propose que la sécurité standard.
pub(crate) const MARQUEUR: &str = "[AVASH_RDP_SECURITE_STANDARD]";

/// Ligne que le processus RDP écrit sur sa sortie standard quand la session
/// ouverte est en sécurité standard, sous la clé épinglée.
pub(crate) const SESSION_OUVERTE: &str = "SECURITE_STANDARD";

/// Durée de validité d'un accord entre la boîte et la reconnexion.
pub(crate) const VALIDITE: std::time::Duration = std::time::Duration::from_secs(120);

/// La raison donnée par le processus RDP est montrée telle quelle : bornée.
const RAISON_MAX: usize = 900;

/// La question en attente pour un onglet : née de l'échec de `rdp_open` sur
/// le marqueur, jamais d'un argument de la page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Question {
    pub(crate) hote: String,
    pub(crate) port: u16,
    pub(crate) utilisateur: String,
    /// Ce que le processus RDP explique (le remède côté serveur).
    pub(crate) raison: String,
}

impl Question {
    /// « hôte:port », la clé de l'accord comme celle de l'épinglage.
    pub(crate) fn cle(&self) -> String {
        format!("{}:{}", self.hote, self.port)
    }
}

/// Texte venu d'ailleurs, montré dans une boîte : une ligne, sans caractère
/// de contrôle, bornée.
fn sur_une_ligne(texte: &str, max: usize) -> String {
    let propre: String = texte
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect();
    propre
}

/// L'échec d'une ouverture pose-t-il la question ? Oui si le processus RDP
/// l'a marqué ainsi.
pub(crate) fn question_depuis_erreur(
    erreur: &str,
    hote: &str,
    port: u16,
    utilisateur: &str,
) -> Option<Question> {
    let (_, raison) = erreur.split_once(MARQUEUR)?;
    Some(Question {
        hote: hote.to_owned(),
        port,
        utilisateur: utilisateur.to_owned(),
        raison: sur_une_ligne(raison, RAISON_MAX),
    })
}

/// Les textes d'une boîte à trois boutons. Seul `oui` consent ; `defaut` est
/// le bouton d'Entrée, `fermeture` celui d'Échap et de la fermeture de la
/// fenêtre, et ni l'un ni l'autre ne consentent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Boite {
    pub(crate) titre: String,
    pub(crate) message: String,
    pub(crate) defaut: String,
    pub(crate) oui: String,
    pub(crate) fermeture: String,
}

/// La question : ce que ce mode coûte, dit sans détour, puis le remède côté
/// serveur tel que le processus RDP le donne.
pub(crate) fn boite_question(q: &Question, nom: &str, anglais: bool) -> Boite {
    let nom = sur_une_ligne(nom, 80);
    let cle = sur_une_ligne(&q.cle(), 120);
    if anglais {
        Boite {
            titre: "Standard RDP security".to_owned(),
            message: format!(
                "{nom} ({cle}) only accepts legacy RDP security: neither TLS nor network \
                 authentication (NLA).\n\nBy continuing, you accept:\n\
                 • weak encryption (RC4);\n\
                 • an unauthenticated server: nothing proves it is the one answering;\n\
                 • that someone on the network can read the password and the whole session.\n\n\
                 Avash pins the server's key at this connection and will refuse a different \
                 key afterwards, but nothing protects this first contact. Keep it for a \
                 trusted network.\n\nWhat the remote desktop process reports (in French):\n{}",
                q.raison
            ),
            defaut: "Do not connect".to_owned(),
            oui: "Connect anyway".to_owned(),
            fermeture: "Cancel".to_owned(),
        }
    } else {
        Boite {
            titre: "Sécurité RDP standard".to_owned(),
            message: format!(
                "{nom} ({cle}) n'accepte que l'ancienne sécurité RDP : ni TLS ni \
                 authentification réseau (NLA).\n\nEn continuant, vous acceptez :\n\
                 • un chiffrement faible (RC4) ;\n\
                 • un serveur non authentifié : rien ne prouve que c'est bien lui qui répond ;\n\
                 • que quelqu'un placé sur le réseau puisse lire le mot de passe et toute la \
                 session.\n\n\
                 Avash épingle la clé du serveur à cette connexion et refusera ensuite une clé \
                 différente, mais rien ne protège ce premier contact. À réserver à un réseau \
                 de confiance.\n\nCe que dit le processus de bureau distant :\n{}",
                q.raison
            ),
            defaut: "Ne pas se connecter".to_owned(),
            oui: "Se connecter quand même".to_owned(),
            fermeture: "Annuler".to_owned(),
        }
    }
}

/// La seconde boîte, pour un bureau enregistré : retenir l'accord ou non.
/// Ici `oui` est « toujours », `defaut` « pour cette fois » ; `fermeture`
/// renonce à la connexion.
pub(crate) fn boite_retenir(nom: &str, anglais: bool) -> Boite {
    let nom = sur_une_ligne(nom, 80);
    if anglais {
        Boite {
            titre: "Remember this consent?".to_owned(),
            message: format!(
                "Remember it for “{nom}”?\n\n“Always for this host” is only recorded once the \
                 session has actually opened, and only holds for the server key pinned at \
                 this connection. It can be withdrawn in the desktop's entry."
            ),
            defaut: "This time only".to_owned(),
            oui: "Always for this host".to_owned(),
            fermeture: "Cancel".to_owned(),
        }
    } else {
        Boite {
            titre: "Retenir cet accord ?".to_owned(),
            message: format!(
                "Le retenir pour « {nom} » ?\n\n« Toujours pour cet hôte » ne s'inscrit qu'une \
                 fois la session réellement ouverte, et ne vaut que pour la clé du serveur \
                 épinglée à cette connexion. Il se retire dans la fiche du bureau."
            ),
            defaut: "Pour cette fois".to_owned(),
            oui: "Toujours pour cet hôte".to_owned(),
            fermeture: "Annuler".to_owned(),
        }
    }
}

/// La réponse est-elle exactement ce bouton ? Par son libellé, comme pour la
/// réception de fichiers : toute autre réponse (Entrée, Échap, fermeture de
/// la fenêtre, réponse inattendue du système) n'est pas lui.
fn est(resultat: &MessageDialogResult, libelle: &str) -> bool {
    matches!(resultat, MessageDialogResult::Custom(c) if c == libelle)
}

/// Ce que l'utilisateur a décidé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Refus,
    UneFois,
    Toujours,
}

/// Lit la réponse à la question. `None` : il a consenti, et la seconde boîte
/// (retenir ou non) reste à poser s'il y a une fiche.
pub(crate) fn lire_question(boite: &Boite, reponse: &MessageDialogResult) -> Option<Decision> {
    if est(reponse, &boite.oui) {
        None
    } else {
        Some(Decision::Refus)
    }
}

/// Lit la réponse à « retenir cet accord ? ».
pub(crate) fn lire_retenir(boite: &Boite, reponse: &MessageDialogResult) -> Decision {
    if est(reponse, &boite.oui) {
        Decision::Toujours
    } else if est(reponse, &boite.defaut) {
        Decision::UneFois
    } else {
        Decision::Refus
    }
}

/// Un accord donné dans la boîte native, pour un hôte, à usage unique.
#[derive(Debug, Clone)]
pub(crate) struct Accord {
    pub(crate) utilisateur: String,
    pub(crate) toujours: bool,
    pub(crate) donne: std::time::Instant,
}

impl Accord {
    /// L'accord vaut-il encore, pour cet utilisateur, à cet instant ?
    pub(crate) fn valable(&self, utilisateur: &str, maintenant: std::time::Instant) -> bool {
        self.utilisateur == utilisateur && maintenant.duration_since(self.donne) <= VALIDITE
    }
}

/// Ce que `rdp_open` passe au processus RDP pour cette ouverture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Passe {
    /// Rien : le refus par défaut.
    #[default]
    Aucun,
    /// L'accord vient d'être donné dans la boîte native.
    Frais { toujours: bool },
    /// La fiche du bureau porte l'accord (« toujours pour cet hôte »).
    Memorise,
}

impl Passe {
    /// Le drapeau du processus RDP.
    pub(crate) fn drapeau(self) -> Option<&'static str> {
        match self {
            Passe::Aucun => None,
            Passe::Frais { .. } => Some("--securite-rdp-standard"),
            Passe::Memorise => Some("--securite-rdp-standard-memorisee"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question() -> Question {
        question_depuis_erreur(
            "Error: [AVASH_RDP_SECURITE_STANDARD] Ce serveur n'accepte que l'ancienne \
             sécurité RDP.\n\n\x1b[2JLe vrai remède : adduser xrdp ssl-cert",
            "10.0.0.7",
            3389,
            "moi",
        )
        .unwrap()
    }

    /// Contrats avec le processus RDP : le marqueur de son refus, et la
    /// ligne par laquelle il annonce une session ouverte en sécurité
    /// standard (`session::LIGNE_SESSION_STANDARD`).
    #[test]
    fn les_contrats_avec_le_processus_rdp_ne_bougent_pas() {
        assert_eq!(MARQUEUR, "[AVASH_RDP_SECURITE_STANDARD]");
        assert_eq!(SESSION_OUVERTE, "SECURITE_STANDARD");
    }

    #[test]
    fn la_question_ne_nait_que_du_marqueur_et_sa_raison_est_nettoyee() {
        assert!(question_depuis_erreur("Error: mot de passe refusé", "h", 1, "u").is_none());
        assert!(question_depuis_erreur("[AVASH_RDP_SANS_NLA] pas de NLA", "h", 1, "u").is_none());
        let q = question();
        assert_eq!(q.cle(), "10.0.0.7:3389");
        assert!(q.raison.contains("adduser xrdp ssl-cert"));
        assert!(
            !q.raison.contains('\n') && !q.raison.contains('\x1b'),
            "{:?}",
            q.raison
        );
        let longue = format!("{MARQUEUR} {}", "x".repeat(5000));
        assert_eq!(
            question_depuis_erreur(&longue, "h", 1, "u")
                .unwrap()
                .raison
                .chars()
                .count(),
            RAISON_MAX
        );
    }

    /// Les trois faits que la boîte doit dire sans détour, dans les deux
    /// langues, avec le remède côté serveur.
    #[test]
    fn la_boite_dit_ce_que_l_on_perd() {
        let fr = boite_question(&question(), "vieux-xrdp", false);
        for attendu in [
            "vieux-xrdp (10.0.0.7:3389)",
            "chiffrement faible (RC4)",
            "serveur non authentifié",
            "lire le mot de passe et toute la session",
            "adduser xrdp ssl-cert",
        ] {
            assert!(fr.message.contains(attendu), "{attendu:?} absent");
        }
        let en = boite_question(&question(), "vieux-xrdp", true);
        for attendu in [
            "weak encryption (RC4)",
            "unauthenticated server",
            "read the password and the whole session",
        ] {
            assert!(en.message.contains(attendu), "{attendu:?} absent");
        }
        // Un nom de bureau hostile ne casse pas la boîte.
        let piege = boite_question(&question(), "a\n\n\nb\x07", false);
        assert!(piege.message.starts_with("a b (10.0.0.7:3389)"));
    }

    /// Seul le bouton du milieu consent. Entrée (bouton par défaut), Échap et
    /// la fermeture de la fenêtre (que le greffon rend par le libellé du
    /// bouton de fermeture), ou toute réponse inattendue, refusent.
    #[test]
    fn seul_le_bouton_explicite_consent() {
        use MessageDialogResult as R;
        let b = boite_question(&question(), "x", false);
        assert_eq!(lire_question(&b, &R::Custom(b.oui.clone())), None);
        for refus in [
            R::Custom(b.defaut.clone()),
            R::Custom(b.fermeture.clone()),
            R::Custom("Toujours pour cet hôte".to_owned()),
            R::Cancel,
            R::Ok,
            R::Yes,
            R::No,
        ] {
            assert_eq!(
                lire_question(&b, &refus),
                Some(Decision::Refus),
                "{refus:?}"
            );
        }
        // Les trois libellés sont distincts : aucun ne peut passer pour un autre.
        assert!(b.oui != b.defaut && b.oui != b.fermeture && b.defaut != b.fermeture);
    }

    #[test]
    fn retenir_l_accord_demande_un_clic_explicite_sur_toujours() {
        use MessageDialogResult as R;
        let b = boite_retenir("vieux-xrdp", false);
        assert!(b.message.contains("une fois la session réellement ouverte"));
        assert_eq!(
            lire_retenir(&b, &R::Custom(b.oui.clone())),
            Decision::Toujours
        );
        assert_eq!(
            lire_retenir(&b, &R::Custom(b.defaut.clone())),
            Decision::UneFois
        );
        for refus in [
            R::Custom(b.fermeture.clone()),
            R::Cancel,
            R::Ok,
            R::Yes,
            R::No,
        ] {
            assert_eq!(lire_retenir(&b, &refus), Decision::Refus, "{refus:?}");
        }
        assert!(b.oui != b.defaut && b.oui != b.fermeture && b.defaut != b.fermeture);
    }

    #[test]
    fn un_accord_ne_vaut_que_pour_son_utilisateur_et_deux_minutes() {
        let t0 = std::time::Instant::now();
        let a = Accord {
            utilisateur: "moi".to_owned(),
            toujours: false,
            donne: t0,
        };
        assert!(a.valable("moi", t0 + VALIDITE));
        assert!(!a.valable("moi", t0 + VALIDITE + std::time::Duration::from_secs(1)));
        assert!(!a.valable("un-autre", t0));
        assert_eq!(Passe::Aucun.drapeau(), None);
        assert_eq!(
            Passe::Frais { toujours: true }.drapeau(),
            Some("--securite-rdp-standard")
        );
        assert_eq!(
            Passe::Memorise.drapeau(),
            Some("--securite-rdp-standard-memorisee")
        );
    }
}
