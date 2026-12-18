//! Confiance au serveur (TOFU) : empreinte du certificat, fichier des empreintes, répertoire de configuration.

use anyhow::{Context, Result};

pub(crate) fn server_public_key(cert: &x509_cert::Certificate) -> Result<Vec<u8>> {
    cert.tbs_certificate()
        .subject_public_key_info()
        .subject_public_key
        .as_bytes()
        .context("clé publique non alignée")
        .map(<[u8]>::to_vec)
}

/// Verdict d'un certificat de serveur RDP, au regard des empreintes mémorisées.
#[derive(Debug, PartialEq, Eq)]
pub enum VerdictCert {
    /// Rien de mémorisé pour cet hôte : premier contact.
    PremierContact,
    /// L'empreinte présentée correspond à celle mémorisée.
    Connu,
    /// Une empreinte est mémorisée, mais ce n'est pas celle-ci.
    Change { attendue: String },
}

/// Compare l'empreinte présentée à celle mémorisée pour cet hôte.
///
/// Même modèle que le `known_hosts` de SSH. La chaîne du certificat n'est
/// jugée par aucune autorité (`tls_epingle`) : sans ce verdict, **n'importe
/// quel** certificat passerait, et l'on enchaînerait sur CredSSP/NLA, livrant
/// les identifiants à qui se présente. Le verdict ne vaut que parce que la
/// poignée de main a prouvé la possession de la clé privée.
#[must_use]
pub fn juger_certificat(memorisee: Option<&str>, presentee: &str) -> VerdictCert {
    match memorisee {
        None => VerdictCert::PremierContact,
        Some(m) if m == presentee => VerdictCert::Connu,
        Some(m) => VerdictCert::Change {
            attendue: m.to_owned(),
        },
    }
}

/// Empreinte SHA-256 de la clé publique du serveur, en hexadécimal minuscule.
///
/// On épingle la clé plutôt que le certificat entier : une simple reconduction
/// du certificat, à clé inchangée, ne doit pas déclencher de fausse alerte.
pub(crate) fn empreinte(der: &[u8]) -> String {
    use sha2::Digest as _;
    let condense = sha2::Sha256::digest(der);
    condense.iter().fold(String::new(), |mut acc, o| {
        use std::fmt::Write as _;
        let _ = write!(acc, "{o:02x}");
        acc
    })
}

/// Préfixe de l'empreinte d'une clé RSA de sécurité RDP standard dans
/// `rdp_known_hosts`. Une empreinte de certificat TLS s'écrit nue : les deux
/// sortes de confiance ne se confondent pas, et le fichier dit laquelle un hôte
/// a reçue.
pub(crate) const PREFIXE_RSA: &str = "rsa:";

/// Ce que `rdp_known_hosts` retient d'un hôte.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Epingle {
    /// Rien : premier contact.
    Aucune,
    /// Le certificat d'un canal TLS (avec ou sans NLA).
    Tls(String),
    /// La clé RSA d'un serveur rejoint en sécurité RDP standard, préfixe
    /// compris.
    Rsa(String),
}

/// L'épingle mémorisée pour `cle` (« hôte:port »), et sa sorte.
pub(crate) fn epingle(cle: &str) -> Result<Epingle> {
    Ok(match empreinte_memorisee(cle)? {
        None => Epingle::Aucune,
        Some(e) if e.starts_with(PREFIXE_RSA) => Epingle::Rsa(e),
        Some(e) => Epingle::Tls(e),
    })
}

/// Fichier des empreintes mémorisées, à côté du reste de la configuration.
///
/// Répertoire de configuration, `AVASH_HOME` faisant foi s'il est posé.
///
/// Comme le cœur. Sous Windows, `config_dir()` ignore `HOME` et
/// `XDG_CONFIG_HOME` : sans cette variable, les tests écriraient dans le
/// fichier de confiance de l'utilisateur.
pub(crate) fn repertoire_configuration() -> Option<std::path::PathBuf> {
    if let Some(home) = std::env::var_os("AVASH_HOME") {
        return Some(std::path::PathBuf::from(home).join(".config"));
    }
    dirs::config_dir()
}

/// Où l'on note les serveurs qui n'ont que le canal graphique pour dessiner.
pub fn chemin_canal_graphique() -> Option<std::path::PathBuf> {
    Some(
        repertoire_configuration()?
            .join("avash")
            .join("rdp_canal_graphique"),
    )
}

/// Sans répertoire de configuration, on **échoue** au lieu de retomber sur le
/// répertoire courant : y semer un fichier de confiance le rendrait inopérant
/// au prochain lancement depuis ailleurs : chaque serveur redeviendrait un
/// premier contact, en silence.
fn chemin_empreintes() -> anyhow::Result<std::path::PathBuf> {
    Ok(repertoire_configuration()
        .context("répertoire de configuration introuvable (HOME/XDG_CONFIG_HOME)")?
        .join("avash")
        .join("rdp_known_hosts"))
}

/// Empreinte mémorisée pour `hote:port`, s'il y en a une.
///
/// Rend `Ok(None)` UNIQUEMENT quand le fichier n'existe pas (aucun contact
/// mémorisé). Toute autre erreur (droits, fichier réenregistré en UTF-16 ou
/// Latin-1) est PROPAGÉE : la réduire à « rien de mémorisé » ferait accepter
/// l'empreinte présentée, et désarmerait le TOFU.
pub(crate) fn empreinte_memorisee(cle: &str) -> Result<Option<String>> {
    let chemin = chemin_empreintes()?;
    match std::fs::read(&chemin) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("lecture de {}", chemin.display())),
        Ok(octets) => {
            let contenu =
                String::from_utf8(octets).context("rdp_known_hosts n'est pas en UTF-8")?;
            chercher_empreinte(&contenu, cle)
        }
    }
}

/// Cherche l'empreinte de `cle` dans le contenu d'un fichier d'empreintes.
///
/// Séparée de la lecture pour être exerçable : c'est ici que se joue la
/// différence entre « ce serveur est connu » et « premier contact », donc entre
/// refuser un imposteur et l'accepter.
///
/// Le fichier se retouche à la main (les messages de changement de certificat
/// y invitent) : une marque d'ordre d'octets en tête (éditeur, PowerShell 5),
/// des espaces ou tabulations autour de la clé, une autre casse dans le nom
/// d'hôte ne doivent pas faire manquer la ligne, ce qui ferait de ce serveur
/// un premier contact et ré-épinglerait en silence la clé présentée. Une ligne
/// non vide qui ne s'analyse pas (hors commentaire `#`) est un refus, pas une
/// ligne à ignorer : on ne sait pas quel serveur elle protégeait.
fn chercher_empreinte(contenu: &str, cle: &str) -> Result<Option<String>> {
    let contenu = contenu.strip_prefix('\u{feff}').unwrap_or(contenu);
    for (n, l) in contenu.lines().enumerate() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let (h, e) = l
            .split_once(char::is_whitespace)
            .with_context(|| format!("rdp_known_hosts, ligne {} illisible : « {l} »", n + 1))?;
        if h.eq_ignore_ascii_case(cle) {
            return Ok(Some(e.trim().to_owned()));
        }
    }
    Ok(None)
}

/// Mémorise l'empreinte d'un hôte au premier contact.
pub(crate) fn memoriser_empreinte(cle: &str, empreinte: &str) -> anyhow::Result<()> {
    let chemin = chemin_empreintes()?;
    if let Some(dir) = chemin.parent() {
        std::fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    // On relit d'abord l'existant pour refuser un fichier non UTF-8 sans y
    // toucher, et pour savoir s'il faut préfixer un saut de ligne.
    let besoin_saut = match std::fs::read(&chemin) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e).with_context(|| format!("lecture de {}", chemin.display())),
        Ok(octets) => {
            let contenu =
                String::from_utf8(octets).context("rdp_known_hosts n'est pas en UTF-8")?;
            !contenu.is_empty() && !contenu.ends_with('\n')
        }
    };
    // On AJOUTE la ligne en O_APPEND : une réécriture complète perdrait une
    // empreinte quand deux sidecars mémorisent en même temps. Un `write_all`
    // unique en O_APPEND est atomique entre processus sur un FS local. Une
    // seconde ligne pour le même hôte est inoffensive : la première fait foi.
    use std::io::Write as _;
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut fichier = options
        .open(&chemin)
        .with_context(|| format!("ouverture de {}", chemin.display()))?;
    let ligne = if besoin_saut {
        format!("\n{cle} {empreinte}\n")
    } else {
        format!("{cle} {empreinte}\n")
    };
    fichier
        .write_all(ligne.as_bytes())
        .with_context(|| format!("écriture de {}", chemin.display()))
}

#[cfg(test)]
mod tests_certificat {
    use super::{juger_certificat, VerdictCert};

    #[test]
    fn rien_de_memorise_donne_un_premier_contact() {
        assert_eq!(juger_certificat(None, "aa"), VerdictCert::PremierContact);
    }

    #[test]
    fn la_meme_empreinte_est_reconnue() {
        assert_eq!(juger_certificat(Some("aa"), "aa"), VerdictCert::Connu);
    }

    /// Sans ce verdict, n'importe quel certificat serait accepté, puis
    /// CredSSP livrerait les identifiants.
    #[test]
    fn une_empreinte_differente_est_un_changement() {
        assert_eq!(
            juger_certificat(Some("aa"), "bb"),
            VerdictCert::Change {
                attendue: "aa".into()
            }
        );
    }
}

/// Verrou des tests qui posent `AVASH_HOME` : la variable est globale au
/// processus et `cargo test` fait tourner les tests en parallèle ; sans lui,
/// le test du montage VeNCrypt pourrait lire le bac à sable d'un autre test.
#[cfg(test)]
pub(crate) static VERROU_AVASH_HOME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `AVASH_HOME` posé sur un répertoire jetable le temps d'un test, sous
/// [`VERROU_AVASH_HOME`], et remis en place à la sortie, même sur panique.
///
/// Garde unique pour le motif « sauvegarder, poser, restaurer », sûr même sur
/// panique. Les champs se détruisent dans l'ordre de déclaration :
/// `_verrou` en dernier, si bien que la restauration du `Drop` se fait encore
/// sous le verrou.
///
/// **Tout test qui initialise une pile TLS (rcgen, rustls, native-tls) commence
/// par `BacAvashHome::poser`** : voir le commentaire de sûreté ci-dessous.
#[cfg(test)]
pub(crate) struct BacAvashHome {
    chemin: std::path::PathBuf,
    precedent: Option<std::ffi::OsString>,
    _verrou: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl BacAvashHome {
    /// Prend le verrou, vide `temp_dir()/avash-<nom>-<pid>` et y pointe
    /// `AVASH_HOME`. Le dossier n'est pas créé : au test de le faire s'il en a
    /// besoin.
    pub(crate) fn poser(nom: &str) -> Self {
        let verrou = VERROU_AVASH_HOME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let chemin = std::env::temp_dir().join(format!("avash-{nom}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&chemin);
        let precedent = std::env::var_os("AVASH_HOME");
        // SAFETY: sous VERROU_AVASH_HOME, qui sérialise tous les tests écrivant
        // cette variable. Les lecteurs Rust passent par std::env (verrou interne
        // de la std). Les lecteurs C du binaire de test, aws-lc (OPENSSL_ia32cap)
        // et l'OpenSSL embarqué de native-tls (OPENSSL_CONF), ne lisent
        // l'environnement qu'à leur initialisation : tout test qui les initialise
        // (rcgen, rustls, native-tls) le fait après poser(), donc sous ce même
        // verrou. Tout nouveau test qui touche à TLS doit commencer par
        // BacAvashHome::poser().
        unsafe { std::env::set_var("AVASH_HOME", &chemin) };
        Self {
            chemin,
            precedent,
            _verrou: verrou,
        }
    }

    pub(crate) fn chemin(&self) -> &std::path::Path {
        &self.chemin
    }

    /// Le fichier de confiance (`rdp_known_hosts`) sous ce foyer.
    pub(crate) fn fichier_de_confiance(&self) -> std::path::PathBuf {
        self.chemin
            .join(".config")
            .join("avash")
            .join("rdp_known_hosts")
    }
}

#[cfg(test)]
impl Drop for BacAvashHome {
    fn drop(&mut self) {
        match self.precedent.take() {
            // SAFETY: même invariant que dans `poser` ; `_verrou` n'est rendu
            // qu'après ce corps (ordre de destruction des champs).
            Some(v) => unsafe { std::env::set_var("AVASH_HOME", v) },
            // SAFETY: idem, sous le verrou encore tenu.
            None => unsafe { std::env::remove_var("AVASH_HOME") },
        }
        let _ = std::fs::remove_dir_all(&self.chemin);
    }
}

#[cfg(test)]
mod tests_fichier_empreintes {
    use super::chercher_empreinte;

    /// Ne rien trouver vaut « premier contact », donc acceptation et
    /// mémorisation : toute entrée que la recherche rate revient à désarmer le
    /// TOFU pour cet hôte, en silence. Ces cas-là méritaient un test.
    #[test]
    fn une_entree_presente_est_retrouvee() {
        let contenu = "a:3389 aaaa\nsrv.exemple:3389 bbbb\nz:3389 cccc\n";
        assert_eq!(
            chercher_empreinte(contenu, "srv.exemple:3389")
                .unwrap()
                .as_deref(),
            Some("bbbb")
        );
        // Dernière ligne sans saut de ligne final.
        assert_eq!(
            chercher_empreinte("x:1 dd", "x:1").unwrap().as_deref(),
            Some("dd")
        );
    }

    #[test]
    fn un_fichier_vide_ou_abime_ne_fait_pas_trouver_n_importe_quoi() {
        for contenu in ["", "\n\n", "  \n", "# commentaire\n"] {
            assert_eq!(
                chercher_empreinte(contenu, "srv:3389").unwrap(),
                None,
                "{contenu:?}"
            );
        }
        // Une ligne qui ne s'analyse pas : on ne sait pas quel serveur elle
        // protégeait, la lecture est refusée plutôt que tenue pour vide.
        assert!(chercher_empreinte("ligne-sans-espace\n", "srv:3389").is_err());
    }

    /// Une ligne retouchée à la main (marque d'ordre d'octets, tabulation,
    /// espaces en tête, autre casse) est toujours trouvée : jamais un premier
    /// contact silencieux pour un serveur connu.
    #[test]
    fn une_ligne_retouchee_a_la_main_est_toujours_trouvee() {
        for (contenu, cle) in [
            ("\u{feff}srv:3389 aa\n", "srv:3389"),
            ("srv:3389\taa\n", "srv:3389"),
            ("   srv:3389   aa  \r\n", "srv:3389"),
            ("Srv.Exemple:3389 aa\n", "srv.exemple:3389"),
            ("vnc:srv:5900 aa\n", "VNC:SRV:5900"),
        ] {
            assert_eq!(
                chercher_empreinte(contenu, cle).unwrap().as_deref(),
                Some("aa"),
                "{contenu:?}"
            );
        }
    }

    #[test]
    fn une_cle_voisine_ne_correspond_pas() {
        let contenu = "srv.exemple:3389 bbbb\n";
        for cle in [
            "srv.exemple:3390",
            "srv.exemple",
            "srv.exemple:33890",
            "rv.exemple:3389",
        ] {
            assert_eq!(chercher_empreinte(contenu, cle).unwrap(), None, "{cle}");
        }
    }

    /// `AVASH_HOME` détourne le fichier de confiance vers le bac à sable : sous
    /// Windows, `config_dir()` ignore `HOME`.
    #[test]
    fn avash_home_detourne_le_fichier_de_confiance() {
        let bac = super::BacAvashHome::poser("rdp");
        let sous_bac = crate::empreintes::chemin_empreintes().expect("un chemin");
        assert!(
            sous_bac.starts_with(bac.chemin()),
            "le fichier de confiance doit suivre AVASH_HOME, or il pointe sur {sous_bac:?}"
        );
        assert!(sous_bac.ends_with("rdp_known_hosts"));
    }

    /// Deux entrées pour le même hôte : c'est la première qui fait foi, et elle
    /// doit être trouvée, sans quoi une ligne ajoutée en fin de fichier
    /// masquerait l'empreinte d'origine.
    #[test]
    fn la_premiere_entree_fait_foi() {
        let contenu = "srv:3389 originale\nsrv:3389 ajoutee\n";
        assert_eq!(
            chercher_empreinte(contenu, "srv:3389").unwrap().as_deref(),
            Some("originale")
        );
    }

    /// Un `rdp_known_hosts` non-UTF-8 refuse la connexion au lieu de désarmer le
    /// TOFU, et ne se fait pas écraser : cas d'un fichier édité à la main puis
    /// réenregistré en UTF-16 ou Latin-1.
    #[test]
    fn un_rdp_known_hosts_non_utf8_refuse_au_lieu_de_desarmer_le_tofu() {
        use super::{empreinte_memorisee, memoriser_empreinte};
        let _bac = super::BacAvashHome::poser("rdp-utf8");
        let chemin = super::chemin_empreintes().expect("un chemin");
        std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
        // Une entrée légitime, suivie d'un octet non UTF-8 (0xFF) comme en
        // laisserait un ré-enregistrement en UTF-16/Latin-1.
        let octets_abimes = b"srv.exemple:3389 aaaa\n\xff\n";
        std::fs::write(&chemin, octets_abimes).unwrap();

        // Lecture : erreur explicite, jamais « rien de mémorisé ».
        let lu = empreinte_memorisee("srv.exemple:3389");
        assert!(
            lu.is_err(),
            "un fichier non-UTF-8 doit être une erreur, pas Ok(None) : {lu:?}"
        );

        // Mémorisation : erreur AUSSI, et le fichier n'est pas écrasé.
        let ecrit = memoriser_empreinte("autre.hote:3389", "bbbb");
        assert!(
            ecrit.is_err(),
            "on ne réécrit pas un fichier qu'on n'a pas su lire : {ecrit:?}"
        );
        assert_eq!(
            std::fs::read(&chemin).unwrap(),
            octets_abimes,
            "l'empreinte d'origine et le contenu abîmé restent intacts"
        );
    }

    /// Plusieurs sidecars `avash-rdp` mémorisant un premier contact au même
    /// instant ne doivent perdre aucune empreinte : un hôte perdu redeviendrait
    /// un premier contact, TOFU désarmé en silence.
    #[test]
    fn des_premiers_contacts_simultanes_survivent_tous() {
        use super::{chemin_empreintes, chercher_empreinte, memoriser_empreinte};
        let _bac = super::BacAvashHome::poser("rdp-conc");
        const N: usize = 16;
        // Tous les fils s'élancent ensemble (barrière) pour maximiser le
        // recouvrement des lectures-écritures, comme des sidecars lancés à la
        // suite.
        let depart = std::sync::Arc::new(std::sync::Barrier::new(N));
        let fils: Vec<_> = (0..N)
            .map(|i| {
                let depart = std::sync::Arc::clone(&depart);
                std::thread::spawn(move || {
                    depart.wait();
                    memoriser_empreinte(&format!("hote{i}:3389"), &format!("fp{i}"))
                        .expect("mémorisation");
                })
            })
            .collect();
        for f in fils {
            f.join().expect("fil terminé");
        }
        let chemin = chemin_empreintes().expect("un chemin");
        let contenu = std::fs::read_to_string(&chemin).expect("lecture");
        for i in 0..N {
            assert_eq!(
                chercher_empreinte(&contenu, &format!("hote{i}:3389"))
                    .unwrap()
                    .as_deref(),
                Some(format!("fp{i}").as_str()),
                "empreinte de hote{i} perdue ; fichier :\n{contenu}"
            );
        }
    }

    /// Un fichier de confiance illisible n'est pas « rien de mémorisé » : seule
    /// son absence l'est. Le réduire à un premier contact ferait accepter et
    /// épingler l'empreinte présentée. Un dossier à la place du fichier donne,
    /// sur toutes les plateformes, une erreur de lecture qui n'est pas
    /// « introuvable ».
    #[test]
    fn un_fichier_de_confiance_illisible_refuse_au_lieu_de_desarmer_le_tofu() {
        use super::{empreinte_memorisee, memoriser_empreinte};
        let _bac = super::BacAvashHome::poser("rdp-illisible");
        // Absent : aucun contact mémorisé, et ce n'est pas une erreur.
        assert_eq!(empreinte_memorisee("srv.exemple:3389").unwrap(), None);

        let chemin = super::chemin_empreintes().expect("un chemin");
        std::fs::create_dir_all(&chemin).unwrap();
        let lu = empreinte_memorisee("srv.exemple:3389");
        assert!(
            lu.is_err(),
            "une lecture en échec doit être une erreur, pas Ok(None) : {lu:?}"
        );

        // La mémorisation s'arrête à la lecture : elle n'ouvre pas en écriture
        // un fichier qu'elle n'a pas su relire.
        let ecrit = memoriser_empreinte("srv.exemple:3389", "aaaa")
            .expect_err("on ne mémorise pas dans un fichier illisible");
        assert!(
            format!("{ecrit:#}").contains("lecture de"),
            "l'échec doit venir de la relecture, pas de l'ouverture : {ecrit:#}"
        );
    }

    /// Une empreinte ajoutée tient sur sa propre ligne, sans ligne vide en
    /// trop : collée à la précédente, elle en changerait l'empreinte lue et
    /// resterait elle-même introuvable, deux serveurs redevenant des premiers
    /// contacts.
    #[test]
    fn une_empreinte_ajoutee_tient_sur_sa_propre_ligne() {
        use super::memoriser_empreinte;
        let _bac = super::BacAvashHome::poser("rdp-saut");
        let chemin = super::chemin_empreintes().expect("un chemin");
        std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
        for (existant, attendu) in [
            ("", "b:3389 bbbb\n"),
            ("a:3389 aaaa", "a:3389 aaaa\nb:3389 bbbb\n"),
            ("a:3389 aaaa\n", "a:3389 aaaa\nb:3389 bbbb\n"),
        ] {
            std::fs::write(&chemin, existant).unwrap();
            memoriser_empreinte("b:3389", "bbbb").unwrap();
            assert_eq!(
                std::fs::read_to_string(&chemin).unwrap(),
                attendu,
                "fichier de départ : {existant:?}"
            );
        }
    }

    /// Le registre des serveurs sans autre voie que le canal graphique suit
    /// `AVASH_HOME`, comme le fichier de confiance : ailleurs, un test écrirait
    /// dans la configuration de l'utilisateur.
    #[test]
    fn le_registre_du_canal_graphique_suit_avash_home() {
        let bac = super::BacAvashHome::poser("rdp-canal");
        assert_eq!(
            super::chemin_canal_graphique(),
            Some(
                bac.chemin()
                    .join(".config")
                    .join("avash")
                    .join("rdp_canal_graphique")
            )
        );
    }
}
