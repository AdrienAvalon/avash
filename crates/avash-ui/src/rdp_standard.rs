//! Consentement à la sécurité RDP standard : la question, ses textes et
//! l'accord, côté natif.
//!
//! Un accord venu de la webview permettrait à un script d'envoyer le mot de
//! passe d'un bureau enregistré en RC4 vers un serveur non authentifié. Comme
//! pour la réception de fichiers (`rdp_reception`), la boîte est native : la
//! page peut la demander mais pas y répondre, et l'accord reste dans ce
//! processus. Il n'atteint le processus RDP que par `ouvrir_avec`, pour l'hôte
//! de la question, une fois.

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
    /// Taille de la clé RSA du serveur, en bits, si le processus RDP l'a lue.
    pub(crate) bits: Option<u32>,
    /// Empreinte de cette clé (« rsa:<hex> ») : l'accord portera sur elle.
    pub(crate) empreinte: Option<String>,
}

impl Question {
    /// « hôte:port », la clé de l'accord comme celle de l'épinglage.
    pub(crate) fn cle(&self) -> String {
        format!("{}:{}", self.hote, self.port)
    }
}

/// Texte venu d'ailleurs, montré dans une boîte : une ligne, sans caractère
/// de contrôle, bornée.
pub(crate) fn sur_une_ligne(texte: &str, max: usize) -> String {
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

/// Ce qui suit `marqueur` quand il ouvre le message d'erreur (après un
/// éventuel « Error: »), ou `None`. Un marqueur au milieu du message vient
/// d'un texte repris, du serveur par exemple : il ne vaut rien.
pub(crate) fn apres_marqueur_en_tete<'a>(erreur: &'a str, marqueur: &str) -> Option<&'a str> {
    let tete = erreur.trim_start();
    let tete = tete.strip_prefix("Error:").map_or(tete, str::trim_start);
    tete.strip_prefix(marqueur)
}

/// L'échec d'une ouverture pose-t-il la question ? Oui si le processus RDP
/// l'a marqué ainsi, en tête de son message.
pub(crate) fn question_depuis_erreur(
    erreur: &str,
    hote: &str,
    port: u16,
    utilisateur: &str,
) -> Option<Question> {
    let suite = apres_marqueur_en_tete(erreur, MARQUEUR)?;
    // Juste après le marqueur, le processus RDP donne ce qu'il a lu de la clé
    // du serveur : `cle=<bits>` et `empreinte=rsa:<hex>`. Le reste est sa
    // phrase. Des jetons absents ou mal formés ne valent rien, sans plus.
    let mut bits = None;
    let mut empreinte = None;
    let mut raison = suite.trim_start();
    while let Some((jeton, reste)) = raison.split_once(char::is_whitespace) {
        if let Some(v) = jeton.strip_prefix("cle=") {
            bits = v.parse::<u32>().ok();
        } else if let Some(v) = jeton.strip_prefix("empreinte=") {
            empreinte = empreinte_valide(v).then(|| v.to_owned());
        } else {
            break;
        }
        raison = reste.trim_start();
    }
    Some(Question {
        hote: hote.to_owned(),
        port,
        utilisateur: utilisateur.to_owned(),
        raison: sur_une_ligne(raison, RAISON_MAX),
        bits,
        empreinte,
    })
}

/// Une empreinte de clé RSA telle que le processus RDP l'écrit : « rsa: »
/// puis soixante-quatre chiffres hexadécimaux. Elle repart vers lui en
/// argument : rien d'autre ne passe.
pub(crate) fn empreinte_valide(e: &str) -> bool {
    e.strip_prefix("rsa:")
        .is_some_and(|h| h.len() == 64 && h.bytes().all(|o| o.is_ascii_hexdigit()))
}

/// En dessous, une clé RSA se factorise à la portée de beaucoup : la boîte
/// le dit.
const BITS_SURS: u32 = 1024;

/// Ce que la boîte ajoute pour une clé courte : l'épinglage n'y peut rien.
fn avertissement_cle_courte(bits: Option<u32>, anglais: bool) -> String {
    match bits {
        Some(b) if b < BITS_SURS && anglais => format!(
            "\n\nThis server's RSA key is only {b} bits long. Such a key can be broken: \
             anyone who records the traffic can have every session decrypted later, \
             password included. Pinning does not help against that."
        ),
        Some(b) if b < BITS_SURS => format!(
            "\n\nLa clé RSA de ce serveur ne fait que {b} bits. Une clé si courte se \
             casse : qui enregistre le trafic pourra déchiffrer chaque session après \
             coup, mot de passe compris, et l'épinglage n'y change rien."
        ),
        _ => String::new(),
    }
}

/// La question peut-elle être posée ? Seulement si le processus RDP a lu la
/// clé du serveur : l'accord porte sur elle, et il n'autorise un premier
/// contact que pour elle. Sans empreinte (marqueur sans jetons, jetons
/// abîmés), l'accord porterait sur n'importe quelle clé : pas de boîte.
pub(crate) fn posable(q: &Question) -> Result<(), String> {
    if q.empreinte.is_some() {
        Ok(())
    } else {
        Err(
            "Le processus de bureau distant n'a pas pu lire la clé de ce serveur : \
             la question de la sécurité RDP standard ne peut pas être posée. Réessayez."
                .to_owned(),
        )
    }
}

/// Les textes d'une boîte à trois boutons. Seul `oui` consent ; `defaut` est
/// le bouton d'Entrée, `fermeture` celui d'Échap et de la fermeture de la
/// fenêtre, et ni l'un ni l'autre ne consentent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Boite {
    pub(crate) titre: String,
    /// Privé à dessein : le texte ne sort d'ici que par [`Boite::texte`].
    message: String,
    pub(crate) defaut: String,
    pub(crate) oui: String,
    pub(crate) fermeture: String,
}

impl Boite {
    /// Une boîte d'un autre consentement au même contrat (`vnc_clair`).
    pub(crate) fn nouvelle(
        titre: &str,
        message: String,
        defaut: &str,
        oui: &str,
        fermeture: &str,
    ) -> Self {
        Self {
            titre: titre.to_owned(),
            message,
            defaut: defaut.to_owned(),
            oui: oui.to_owned(),
            fermeture: fermeture.to_owned(),
        }
    }

    /// Le message tel qu'on peut le confier au greffon de dialogue. Il porte
    /// le nom de la fiche, l'hôte et la raison donnée par le processus RDP :
    /// du texte venu d'ailleurs. Sous GTK la description est une chaîne de
    /// format ; `texte_de_boite` y double les `%` et retire les octets
    /// nuls. Le champ `message` est privé pour qu'aucune boîte ne le montre
    /// sans passer par ici.
    pub(crate) fn texte(&self) -> String {
        crate::rdp::texte_de_boite(&self.message)
    }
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
                 trusted network.{}\n\nWhat the remote desktop process reports (in French):\n{}",
                avertissement_cle_courte(q.bits, true),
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
                 de confiance.{}\n\nCe que dit le processus de bureau distant :\n{}",
                avertissement_cle_courte(q.bits, false),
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
    /// L'empreinte de la clé que la boîte a montrée : l'accord porte sur
    /// elle, et le processus RDP refusera toute autre clé.
    pub(crate) empreinte: Option<String>,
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

    /// Sous GTK, la description d'une boîte est une chaîne de format.
    /// Le nom de la fiche, l'hôte (`fe80::1%eth0`) et la raison viennent
    /// d'ailleurs : aucun `%` nu ne doit atteindre le greffon, dans la
    /// question comme dans la boîte « retenir ».
    #[test]
    fn le_texte_des_boites_passe_par_texte_de_boite() {
        let q = question_depuis_erreur(
            "Error: [AVASH_RDP_SECURITE_STANDARD] cle=2048 empreinte=rsa:ab Remède à 100%s : %n",
            "fe80::1%eth0",
            3389,
            "moi",
        )
        .unwrap();
        for anglais in [false, true] {
            for b in [
                boite_question(&q, "bureau %s à 50%", anglais),
                boite_retenir("bureau %s à 50%", anglais),
            ] {
                assert!(
                    b.message.contains('%'),
                    "le piège doit être dans le message"
                );
                assert_eq!(b.texte(), crate::rdp::texte_de_boite(&b.message));
                if cfg!(any(windows, target_os = "macos")) {
                    assert_eq!(b.texte(), b.message);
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
        // Un marqueur qui n'ouvre pas le message vient d'un texte repris (du
        // serveur) : il ne pose pas la question.
        assert!(question_depuis_erreur(
            &format!("Le serveur dit : {MARQUEUR} cle=2048 x"),
            "h",
            1,
            "u"
        )
        .is_none());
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
        let fr = boite_question(&question(), "bureau-standard", false);
        for attendu in [
            "bureau-standard (10.0.0.7:3389)",
            "chiffrement faible (RC4)",
            "serveur non authentifié",
            "lire le mot de passe et toute la session",
            "adduser xrdp ssl-cert",
        ] {
            assert!(fr.message.contains(attendu), "{attendu:?} absent");
        }
        let en = boite_question(&question(), "bureau-standard", true);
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

    /// L'épinglage ne protège pas
    /// d'une clé courte : factorisée, elle permet de relire après coup tout
    /// ce qui a été capturé. La boîte le dit quand la clé du serveur fait
    /// moins de 1024 bits (512 pour un Windows), dans les deux langues, et se
    /// tait pour une clé de 2048 bits.
    #[test]
    fn la_boite_dit_qu_une_cle_courte_laisse_dechiffrer_apres_coup() {
        let courte = question_depuis_erreur(
            "Error: [AVASH_RDP_SECURITE_STANDARD] cle=512 empreinte=rsa:00ffaabbccddeeff00112233445566778899aabbccddeeff0011223344556677 Ce serveur…",
            "10.0.0.7",
            3389,
            "moi",
        )
        .unwrap();
        assert_eq!(courte.bits, Some(512));
        assert_eq!(
            courte.empreinte.as_deref(),
            Some("rsa:00ffaabbccddeeff00112233445566778899aabbccddeeff0011223344556677")
        );
        // Une empreinte mal formée ne repartira jamais en argument.
        let piege = question_depuis_erreur(
            "[AVASH_RDP_SECURITE_STANDARD] cle=abc empreinte=--sans-nla Ce serveur…",
            "h",
            1,
            "u",
        )
        .unwrap();
        assert_eq!((piege.bits, piege.empreinte), (None, None));
        assert!(
            courte.raison.starts_with("Ce serveur"),
            "{:?}",
            courte.raison
        );
        let fr = boite_question(&courte, "bureau-cle-courte", false).message;
        for attendu in [
            "512 bits",
            "déchiffr",
            "après coup",
            "l'épinglage n'y change rien",
        ] {
            assert!(fr.contains(attendu), "{attendu:?} absent de {fr}");
        }
        let en = boite_question(&courte, "bureau-cle-courte", true).message;
        for attendu in ["512 bits", "decrypted later", "Pinning does not help"] {
            assert!(en.contains(attendu), "{attendu:?} absent de {en}");
        }
        let longue = question_depuis_erreur(
            "[AVASH_RDP_SECURITE_STANDARD] cle=2048 empreinte=rsa:00ffaabbccddeeff00112233445566778899aabbccddeeff0011223344556677 Ce serveur…",
            "h",
            1,
            "u",
        )
        .unwrap();
        assert!(!boite_question(&longue, "x", false)
            .message
            .contains("après coup"));
        // Sans jetons dans l'annonce, la question reste posable.
        assert_eq!(question().bits, None);
    }

    /// Un marqueur sans empreinte de clé
    /// (processus RDP plus ancien, jetons abîmés ou retirés en route) ne
    /// permet pas de lier l'accord à une clé : la boîte ne s'ouvre pas.
    #[test]
    fn sans_empreinte_de_cle_la_question_ne_se_pose_pas() {
        let sans = question();
        assert_eq!(sans.empreinte, None);
        let refus = posable(&sans).unwrap_err();
        assert!(refus.contains("clé"), "{refus}");
        let avec = question_depuis_erreur(
            "[AVASH_RDP_SECURITE_STANDARD] cle=2048 empreinte=rsa:00ffaabbccddeeff00112233445566778899aabbccddeeff0011223344556677 Ce serveur…",
            "h",
            1,
            "u",
        )
        .unwrap();
        assert_eq!(posable(&avec), Ok(()));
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
        let b = boite_retenir("bureau-standard", false);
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
            empreinte: None,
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
