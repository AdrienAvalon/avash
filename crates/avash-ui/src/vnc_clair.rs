//! Consentement à une session VNC sans chiffrement : la question, ses textes
//! et l'accord, côté natif.
//!
//! Même contrat que la sécurité RDP standard (`rdp_standard`) : un accord venu
//! de la webview permettrait à un script d'envoyer le mot de passe d'un bureau
//! enregistré, sous un DES faible, puis toute la session en clair. La boîte
//! est native : la page peut la demander mais pas y répondre, et l'accord
//! reste dans ce processus. Il n'atteint le processus de bureau distant que
//! par `ouvrir_avec`, pour l'hôte de la question, une fois.
//!
//! La boucle locale n'arrive jamais ici : le processus de bureau distant
//! l'exempte lui-même, sur l'adresse qu'il a réellement jointe.

use crate::rdp_standard::{sur_une_ligne, Boite};

/// Marqueur du processus de bureau distant : le serveur VNC n'offre pas de
/// chiffrement, et la session en clair n'a pas été admise.
pub(crate) const MARQUEUR: &str = "[AVASH_VNC_CLAIR]";

/// Ligne que le processus de bureau distant écrit sur sa sortie standard
/// quand la session VNC ouverte est en clair, hors boucle locale.
pub(crate) const SESSION_OUVERTE: &str = "VNC_CLAIR";

/// La question en attente pour un onglet : née de l'échec de `rdp_open` sur
/// le marqueur, jamais d'un argument de la page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Question {
    pub(crate) hote: String,
    pub(crate) port: u16,
}

impl Question {
    /// « hôte:port », la clé de l'accord.
    pub(crate) fn cle(&self) -> String {
        format!("{}:{}", self.hote, self.port)
    }
}

/// L'échec d'une ouverture pose-t-il la question ? Oui si le processus de
/// bureau distant l'a marqué ainsi, en tête de son message. Sa phrase n'est
/// pas reprise : la boîte dit tout elle-même, dans la langue de l'interface.
pub(crate) fn question_depuis_erreur(erreur: &str, hote: &str, port: u16) -> Option<Question> {
    crate::rdp_standard::apres_marqueur_en_tete(erreur, MARQUEUR).map(|_| Question {
        hote: hote.to_owned(),
        port,
    })
}

/// La question : ce qu'une session VNC sans chiffrement expose, dit sans
/// détour, puis la voie recommandée.
pub(crate) fn boite_question(q: &Question, nom: &str, anglais: bool) -> Boite {
    let cle = sur_une_ligne(&q.cle(), 120);
    // Sans fiche, le nom est l'hôte : le dire deux fois n'apprend rien.
    let cible = if nom == q.hote {
        cle
    } else {
        format!("{} ({cle})", sur_une_ligne(nom, 80))
    };
    if anglais {
        Boite::nouvelle(
            "Unencrypted VNC session",
            format!(
                "{cible} offers no encryption: no VeNCrypt with a certificate.\n\n\
                 By continuing, you accept:\n\
                 • that the picture, the keystrokes and the clipboard travel unencrypted: \
                 anyone on the network can read them;\n\
                 • that the password is only protected by a weak DES challenge, which can be \
                 broken from a recording;\n\
                 • an unauthenticated server: nothing proves it is the one answering.\n\n\
                 Recommended instead: open an SSH tunnel to this machine, then connect to \
                 127.0.0.1. Avash asks nothing on that path."
            ),
            "Do not connect",
            "Connect unencrypted",
            "Cancel",
        )
    } else {
        Boite::nouvelle(
            "Session VNC non chiffrée",
            format!(
                "{cible} n'offre aucun chiffrement : pas de VeNCrypt avec certificat.\n\n\
                 En continuant, vous acceptez :\n\
                 • que l'image, les frappes et le presse-papiers circulent en clair : \
                 quiconque est placé sur le réseau peut les lire ;\n\
                 • que le mot de passe ne soit protégé que par un défi DES faible, qui se \
                 casse à partir d'un enregistrement ;\n\
                 • un serveur non authentifié : rien ne prouve que c'est bien lui qui répond.\n\n\
                 Voie recommandée : ouvrez un tunnel SSH vers cette machine, puis \
                 connectez-vous à 127.0.0.1. Avash ne demande rien sur ce chemin."
            ),
            "Ne pas se connecter",
            "Se connecter en clair",
            "Annuler",
        )
    }
}

/// La seconde boîte, pour un bureau enregistré : retenir l'accord ou non.
/// Ici `oui` est « toujours », `defaut` « pour cette fois » ; `fermeture`
/// renonce à la connexion.
pub(crate) fn boite_retenir(nom: &str, anglais: bool) -> Boite {
    let nom = sur_une_ligne(nom, 80);
    if anglais {
        Boite::nouvelle(
            "Remember this consent?",
            format!(
                "Remember it for “{nom}”?\n\n“Always for this desktop” is only recorded once \
                 the session has actually opened unencrypted. It never applies to a server \
                 that offers encryption, and it can be withdrawn in the desktop's entry."
            ),
            "This time only",
            "Always for this desktop",
            "Cancel",
        )
    } else {
        Boite::nouvelle(
            "Retenir cet accord ?",
            format!(
                "Le retenir pour « {nom} » ?\n\n« Toujours pour ce bureau » ne s'inscrit qu'une \
                 fois la session réellement ouverte en clair. Il ne vaut jamais pour un \
                 serveur qui offre le chiffrement, et il se retire dans la fiche du bureau."
            ),
            "Pour cette fois",
            "Toujours pour ce bureau",
            "Annuler",
        )
    }
}

/// Un accord donné dans la boîte native, pour un hôte, à usage unique.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Accord {
    pub(crate) toujours: bool,
    pub(crate) donne: std::time::Instant,
}

impl Accord {
    /// L'accord vaut-il encore à cet instant ?
    pub(crate) fn valable(&self, maintenant: std::time::Instant) -> bool {
        maintenant.duration_since(self.donne) <= crate::rdp_standard::VALIDITE
    }
}

/// Ce que `rdp_open` passe au processus de bureau distant pour cette
/// ouverture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Passe {
    /// Rien : le refus par défaut.
    #[default]
    Aucun,
    /// L'accord vient d'être donné dans la boîte native.
    Frais { toujours: bool },
    /// La fiche du bureau porte l'accord (« toujours pour ce bureau »).
    Memorise,
}

impl Passe {
    /// Le drapeau du processus de bureau distant. Frais ou mémorisé, l'accord
    /// est le même : il n'y a pas de clé de serveur à laquelle le lier.
    pub(crate) fn drapeau(self) -> Option<&'static str> {
        match self {
            Passe::Aucun => None,
            Passe::Frais { .. } | Passe::Memorise => Some("--vnc-clair"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rdp_standard::{lire_question, lire_retenir, Decision, VALIDITE};
    use tauri_plugin_dialog::MessageDialogResult as R;

    fn question() -> Question {
        question_depuis_erreur(
            "Error: [AVASH_VNC_CLAIR] Ce serveur VNC n'offre pas de chiffrement.",
            "10.0.0.7",
            5900,
        )
        .unwrap()
    }

    /// Contrats avec le processus de bureau distant : le marqueur de son
    /// refus, et la ligne par laquelle il annonce une session ouverte en
    /// clair (`vnc::MARQUEUR_CLAIR`, `vnc::LIGNE_SESSION_CLAIR`).
    #[test]
    fn les_contrats_avec_le_processus_de_bureau_distant_ne_bougent_pas() {
        assert_eq!(MARQUEUR, "[AVASH_VNC_CLAIR]");
        assert_eq!(SESSION_OUVERTE, "VNC_CLAIR");
    }

    #[test]
    fn la_question_ne_nait_que_du_marqueur() {
        assert!(question_depuis_erreur("Error: Mot de passe VNC refusé.", "h", 1).is_none());
        assert!(question_depuis_erreur("[AVASH_RDP_SECURITE_STANDARD] x", "h", 1).is_none());
        assert!(
            question_depuis_erreur(&format!("Le serveur dit : {MARQUEUR} x"), "h", 1).is_none()
        );
        assert_eq!(question().cle(), "10.0.0.7:5900");
    }

    /// Sans fiche, le nom transmis est l'hôte : l'adresse n'est dite qu'une
    /// fois.
    #[test]
    fn sans_fiche_l_adresse_n_est_pas_repetee() {
        let fr = boite_question(&question(), "10.0.0.7", false).texte();
        assert!(
            fr.contains("10.0.0.7:5900 n'offre aucun chiffrement"),
            "{fr}"
        );
        assert!(!fr.contains("10.0.0.7 ("), "{fr}");
    }

    /// Ce que la boîte doit dire sans détour, dans les deux langues : rien
    /// n'est chiffré, le mot de passe n'a qu'un DES faible, et le tunnel SSH
    /// vers 127.0.0.1 est la voie recommandée.
    #[test]
    fn la_boite_dit_ce_que_l_on_expose_et_recommande_le_tunnel() {
        let fr = boite_question(&question(), "ecran-atelier", false).texte();
        for attendu in [
            "ecran-atelier (10.0.0.7:5900)",
            "l'image, les frappes et le presse-papiers circulent en clair",
            "DES faible",
            "serveur non authentifié",
            "tunnel SSH",
            "127.0.0.1",
        ] {
            assert!(fr.contains(attendu), "{attendu:?} absent de {fr}");
        }
        let en = boite_question(&question(), "ecran-atelier", true).texte();
        for attendu in [
            "the picture, the keystrokes and the clipboard travel unencrypted",
            "weak DES",
            "unauthenticated server",
            "SSH tunnel",
            "127.0.0.1",
        ] {
            assert!(en.contains(attendu), "{attendu:?} absent de {en}");
        }
        // Un nom de bureau hostile ne casse pas la boîte.
        let piege = boite_question(&question(), "a\n\n\nb\x07", false).texte();
        assert!(piege.starts_with("a b (10.0.0.7:5900)"), "{piege}");
    }

    /// Sous GTK, la description d'une boîte est une chaîne de format : le nom
    /// de la fiche et l'hôte (`fe80::1%eth0`) viennent d'ailleurs, aucun `%`
    /// nu ne doit atteindre le greffon.
    #[test]
    fn le_texte_des_boites_ne_porte_aucun_format() {
        let q = Question {
            hote: "fe80::1%eth0".to_owned(),
            port: 5900,
        };
        for anglais in [false, true] {
            for b in [
                boite_question(&q, "bureau %s à 50%", anglais),
                boite_retenir("bureau %s à 50%", anglais),
            ] {
                if cfg!(any(windows, target_os = "macos")) {
                    assert!(b.texte().contains("50%"));
                } else {
                    assert!(
                        !b.texte().replace("%%", "").contains('%'),
                        "un % nu atteindrait GTK : {:?}",
                        b.texte()
                    );
                }
            }
        }
    }

    /// Seul le bouton du milieu consent. Entrée (bouton par défaut), Échap et
    /// la fermeture de la fenêtre, ou toute réponse inattendue, refusent.
    #[test]
    fn seul_le_bouton_explicite_consent() {
        for anglais in [false, true] {
            let b = boite_question(&question(), "x", anglais);
            assert_eq!(lire_question(&b, &R::Custom(b.oui.clone())), None);
            for refus in [
                R::Custom(b.defaut.clone()),
                R::Custom(b.fermeture.clone()),
                R::Custom("Toujours pour ce bureau".to_owned()),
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
            assert!(b.oui != b.defaut && b.oui != b.fermeture && b.defaut != b.fermeture);
        }
    }

    #[test]
    fn retenir_l_accord_demande_un_clic_explicite_sur_toujours() {
        let b = boite_retenir("ecran-atelier", false);
        assert!(b
            .texte()
            .contains("une fois la session réellement ouverte en clair"));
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
    fn un_accord_ne_vaut_que_deux_minutes_et_passe_par_un_seul_drapeau() {
        let t0 = std::time::Instant::now();
        let a = Accord {
            toujours: false,
            donne: t0,
        };
        assert!(a.valable(t0 + VALIDITE));
        assert!(!a.valable(t0 + VALIDITE + std::time::Duration::from_secs(1)));
        assert_eq!(Passe::Aucun.drapeau(), None);
        assert_eq!(
            Passe::Frais { toujours: true }.drapeau(),
            Some("--vnc-clair")
        );
        assert_eq!(Passe::Memorise.drapeau(), Some("--vnc-clair"));
    }
}
