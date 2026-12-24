//! Connexions RDP enregistrees, dans `~/.config/avash/rdp.yaml`.
//!
//! `~/.ssh/config` est propre au SSH (OpenSSH ne connait pas le RDP) : les
//! bureaux distants ont donc leur propre fichier. Le mot de passe, lui, va
//! dans le trousseau systeme (comme pour SSH), sous un identifiant prefixe
//! `rdp:` pour ne pas entrer en collision avec un compte SSH du meme hote.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Le protocole d'un bureau distant. Les deux partagent le fichier, le
/// formulaire, le trousseau et le processus qui les sert ; seul le dialogue
/// avec le serveur change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Protocole {
    #[default]
    Rdp,
    Vnc,
}

impl Protocole {
    /// Port par défaut du protocole.
    #[must_use]
    pub fn port_par_defaut(self) -> u16 {
        match self {
            Protocole::Rdp => 3389,
            Protocole::Vnc => 5900,
        }
    }

    /// Lit « rdp » ou « vnc » ; tout autre texte (ou rien) vaut RDP :
    /// un fichier sans champ `protocole` se relit en RDP.
    #[must_use]
    pub fn depuis(texte: Option<&str>) -> Self {
        match texte.map(str::trim) {
            Some("vnc") => Protocole::Vnc,
            _ => Protocole::Rdp,
        }
    }
}

// Quatre accords indépendants, un champ du fichier chacun : les regrouper
// changerait la forme de `rdp.yaml`.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RdpHost {
    pub id: String,
    /// Libelle affiche ; a defaut, `user@host`.
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub width: u16,
    pub height: u16,
    /// Dossier de rangement Avash (ex. « prod/web »), vide = racine.
    #[serde(default)]
    pub folder: String,
    /// L'utilisateur a accepté que ce serveur se passe d'authentification
    /// réseau (NLA). Faux par défaut, y compris pour un fichier sans ce champ :
    /// on ne relâche jamais une garde en silence.
    #[serde(default)]
    pub sans_nla: bool,
    /// L'utilisateur a accepté les suites TLS héritées du système pour ce
    /// serveur (suites TLS anciennes seulement, sans AES-GCM avec ECDHE). Faux par défaut, fichier antérieur compris : même règle que
    /// `sans_nla`, aucune garde ne se relâche en silence.
    #[serde(default)]
    pub tls_herite: bool,
    /// L'utilisateur a accepté, pour ce serveur et pour toujours, la sécurité
    /// RDP standard : chiffrement RC4, serveur non authentifié. Faux par
    /// défaut, fichier antérieur compris, et absent du fichier tant qu'il est
    /// faux. Cet accord ne vaut que si le serveur retient lui-même
    /// cette sécurité : un serveur qui sait faire TLS ou NLA n'y est jamais
    /// abaissé (voir `connexion::connect` du processus RDP).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub securite_standard: bool,
    /// L'utilisateur a accepté, pour ce serveur et pour toujours, une session
    /// VNC sans chiffrement. Faux par défaut, fichier antérieur compris, et
    /// absent du fichier tant qu'il est faux. Cet accord ne vaut que si le
    /// serveur n'offre pas `VeNCrypt` avec certificat : un serveur qui chiffre,
    /// ou déjà épinglé sous TLS, n'est jamais rétrogradé (voir `vnc` du
    /// processus de bureau distant).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vnc_clair: bool,
    /// RDP sauf mention contraire : un fichier antérieur n'a pas ce champ.
    #[serde(default)]
    pub protocole: Protocole,
    /// Dossier local servi au bureau distant comme lecteur « Avash »
    /// (redirection de lecteur). Absent : rien n'est partagé.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partage: Option<String>,
}

impl RdpHost {
    #[must_use]
    pub fn new(name: &str, host: &str, port: u16, user: &str, width: u16, height: u16) -> Self {
        let host = host.trim().to_string();
        let user = user.trim().to_string();
        let name = {
            let n = name.trim();
            if !n.is_empty() {
                n.to_string()
            } else if user.is_empty() {
                host.clone()
            } else {
                format!("{user}@{host}")
            }
        };
        Self {
            id: format!("r-{:016x}", rand::random::<u64>()),
            name,
            host,
            port,
            user,
            width,
            height,
            folder: String::new(),
            sans_nla: false,
            tls_herite: false,
            securite_standard: false,
            vnc_clair: false,
            protocole: Protocole::Rdp,
            partage: None,
        }
    }

    /// Le même bureau, en VNC.
    #[must_use]
    pub fn en(mut self, protocole: Protocole) -> Self {
        self.protocole = protocole;
        self
    }

    /// Identifiant du mot de passe de ce bureau dans le trousseau.
    #[must_use]
    pub fn compte_trousseau(&self) -> String {
        keyring_account_pour(self.protocole, &self.user, &self.host, self.port)
    }

    pub fn validate(&self) -> Result<()> {
        if self.host.trim().is_empty() {
            bail!("L'adresse du serveur RDP est vide.");
        }
        // Le fichier d'empreintes `rdp_known_hosts` est en « clé empreinte »,
        // découpé au premier espace. Une adresse contenant une espace produit
        // une ligne qu'on ne retrouve jamais : chaque connexion redevient un
        // premier contact et le TOFU est neutralisé en silence. Un saut de
        // ligne permettrait d'y écrire une ligne arbitraire.
        if self.host.contains([' ', '\t', '\n', '\r', '\0']) {
            bail!("L'adresse du serveur RDP contient un caractère interdit (espace ou saut de ligne).");
        }
        // L'authentification VNC classique n'a qu'un mot de passe : le nom
        // d'utilisateur y est facultatif.
        if self.protocole == Protocole::Rdp && self.user.trim().is_empty() {
            bail!("L'utilisateur RDP est vide.");
        }
        Ok(())
    }
}

/// Identifiant trousseau d'un compte RDP (distinct des comptes SSH).
#[must_use]
pub fn keyring_account(user: &str, host: &str, port: u16) -> String {
    keyring_account_pour(Protocole::Rdp, user, host, port)
}

/// Identifiant trousseau d'un compte de bureau distant, préfixé par son
/// protocole : un serveur VNC et un serveur RDP sur la même machine n'ont
/// pas le même mot de passe.
///
/// La forme `rdp:user@hôte:port` est ambiguë dès qu'un `@` ou un `:` (IPv6)
/// entre dans l'utilisateur ou l'hôte : elle est encodée et marquée `/v2` par
/// [`crate::secrets`], qui migre les anciennes entrées non ambiguës.
#[must_use]
pub fn keyring_account_pour(protocole: Protocole, user: &str, host: &str, port: u16) -> String {
    let prefixe = match protocole {
        Protocole::Rdp => "rdp",
        Protocole::Vnc => "vnc",
    };
    crate::secrets::account_id_bureau(prefixe, user.trim(), host.trim(), port)
}

/// `~/.config/avash/rdp.yaml`
#[must_use]
pub fn hosts_path() -> PathBuf {
    crate::repertoire_configuration()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("avash")
        .join("rdp.yaml")
}

pub fn load_hosts() -> Result<Vec<RdpHost>> {
    load_hosts_from(&hosts_path())
}

/// Toutes les entrées désérialisables du fichier, entrées invalides comprises
/// (adresse à espace, RDP sans utilisateur), dans leur ordre d'origine. Un
/// fichier absent n'est pas une erreur : c'est l'etat initial.
///
/// Les ÉCRIVAINS (`upsert_host_in`, `remove_host_in`, `folders::remap_rdp`,
/// `folders::ranger`, [`modifier_hosts_in`]) relisent par ici : filtrer à
/// la lecture détruirait les entrées invalides à la réécriture suivante, et
/// laisserait leur mot de passe orphelin dans le trousseau. L'affichage passe
/// par `load_hosts_from`, qui les écarte.
pub fn load_hosts_brut_from(path: &Path) -> Result<Vec<RdpHost>> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("Lecture de {}", path.display())),
    };
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_saphyr::from_str(&text).with_context(|| format!("{} est illisible", path.display()))
}

/// Les bureaux AFFICHABLES : la lecture brute débarrassée des entrées qu'on
/// refuse de servir. Une adresse à espace ou à saut de ligne casserait la clé
/// du fichier d'empreintes RDP, donc le TOFU, sans que rien ne le signale ;
/// un RDP sans utilisateur ne peut pas se connecter. Le listing et la sonde de
/// santé passent par ici ; `rdp_open` revalide de son côté.
pub fn load_hosts_from(path: &Path) -> Result<Vec<RdpHost>> {
    Ok(load_hosts_brut_from(path)?
        .into_iter()
        .filter(|h| h.validate().is_ok())
        .collect())
}

/// Ecriture atomique : un plantage en cours d'ecriture ne tronque pas le fichier.
pub fn save_hosts_to(path: &Path, hosts: &[RdpHost]) -> Result<()> {
    crate::ecrire_atomiquement(path, serde_saphyr::to_string(&hosts)?.as_bytes())
}

pub fn upsert_host_in(path: &Path, host: RdpHost) -> Result<Vec<RdpHost>> {
    // On refuse toujours d'écrire une entrée NEUVE invalide ; mais on relit la
    // liste BRUTE (entrées invalides comprises), sans quoi la réécriture
    // effacerait un bureau déjà présent et invalide (édition à la main, par
    // exemple) ; et le contrôle d'unicité d'`id` doit porter sur la liste brute.
    use crate::Verrou as _;
    host.validate()?;
    let _une_seule = crate::annulation::OPERATION.verrou();
    let mut all = load_hosts_brut_from(path)?;
    poser_host(&mut all, host)?;
    save_hosts_to(path, &all)?;
    Ok(all)
}

/// Pose un bureau valide dans la liste, à la place de celui du même `id`.
///
/// # Errors
/// Si le bureau est invalide.
pub fn poser_host(all: &mut Vec<RdpHost>, host: RdpHost) -> Result<()> {
    host.validate()?;
    match all.iter_mut().find(|h| h.id == host.id) {
        Some(slot) => *slot = host,
        None => all.push(host),
    }
    Ok(())
}

/// Change des bureaux déjà enregistrés, en une lecture et une écriture sous le
/// verrou : deux accords donnés ensemble ne se perdent pas l'un l'autre. La liste
/// est brute (voir [`load_hosts_brut_from`]) ; rien n'est écrit si rien ne
/// change. Un `modifier` qui échoue le rend dans `T`, sans toucher à la liste.
///
/// # Errors
/// Si le fichier est illisible ou inscriptible.
pub fn modifier_hosts_in<T>(
    path: &Path,
    modifier: impl FnOnce(&mut Vec<RdpHost>) -> T,
) -> Result<T> {
    use crate::Verrou as _;
    let _une_seule = crate::annulation::OPERATION.verrou();
    let mut all = load_hosts_brut_from(path)?;
    let avant = all.clone();
    let rendu = modifier(&mut all);
    if all != avant {
        save_hosts_to(path, &all)?;
    }
    Ok(rendu)
}

pub fn remove_host_in(path: &Path, id: &str) -> Result<Vec<RdpHost>> {
    remove_hosts_in(path, &[id])
}

/// Retire plusieurs bureaux en une écriture, et rend ceux qui restent.
pub fn remove_hosts_in<A: AsRef<str>>(path: &Path, ids: &[A]) -> Result<Vec<RdpHost>> {
    // Liste brute : retirer un bureau ne doit pas emporter au passage les
    // autres entrées invalides.
    let mut all = load_hosts_brut_from(path)?;
    let avant = all.len();
    all.retain(|h| !ids.iter().any(|id| id.as_ref() == h.id));
    // Rien à retirer : ne pas créer ni réécrire le fichier pour autant.
    if all.len() != avant {
        save_hosts_to(path, &all)?;
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        std::env::temp_dir().join(format!(
            "avash-rdp-{}-{:?}.yaml",
            std::process::id(),
            std::thread::current().id()
        ))
    }

    #[test]
    fn new_derive_le_nom_et_un_id_unique() {
        let a = RdpHost::new("", "10.0.0.1", 3389, "admin", 1280, 800);
        assert_eq!(a.name, "admin@10.0.0.1");
        let b = RdpHost::new("Prod", " 10.0.0.1 ", 3389, "admin", 1280, 800);
        assert_eq!(b.name, "Prod");
        assert_eq!(b.host, "10.0.0.1", "hote rogne");
        assert_ne!(a.id, b.id);
    }

    #[test]
    fn keyring_account_prefixe_rdp() {
        // Lisible tel quel dans KWallet ou seahorse, pour révoquer à la main.
        assert_eq!(
            keyring_account("adm", "10.0.0.1", 3389),
            "rdp:adm@10.0.0.1:3389/v2"
        );
    }

    /// `rdp:{user}@{hôte}:{port}` se décode de plusieurs façons : « a@b » sur
    /// « c » et « a » sur « b@c » partageraient `rdp:a@b@c:3389`, donc un mot
    /// de passe ; une adresse IPv6 littérale se confondrait avec ses découpages.
    #[test]
    fn deux_bureaux_distincts_n_ont_jamais_le_meme_compte() {
        for p in [Protocole::Rdp, Protocole::Vnc] {
            let id = |user: &str, host: &str, port: u16| keyring_account_pour(p, user, host, port);
            assert_ne!(id("a@b", "c", 3389), id("a", "b@c", 3389));
            assert_ne!(id("a:1", "c", 3389), id("a", "1:c", 3389));
            assert_ne!(id("u", "h:1", 3389), id("u", "h", 1));
            assert_ne!(id("a%40b", "c", 3389), id("a@b", "c", 3389));
            assert_ne!(id("u", "2001:db8::1", 3389), id("u", "2001:db8:", 1));
            assert_ne!(id("u", "[2001:db8::1]", 3389), id("u", "2001:db8::1", 3389));
            // Aucun nouvel identifiant n'a la forme `…:<port>` des anciens :
            // un ancien ne peut jamais être relu comme un nouveau.
            for compte in [id("adm", "10.0.0.1", 3389), id("", "2001:db8::1", 5900)] {
                let (_, fin) = compte.rsplit_once(':').unwrap();
                assert!(fin.parse::<u16>().is_err(), "{compte}");
            }
        }
        // Ni un compte SSH : l'utilisateur SSH « rdp:adm » ne tombe pas sur
        // le compte RDP « adm », rangé sous le même service du trousseau.
        assert_ne!(
            keyring_account("adm", "h", 3389),
            crate::secrets::account_id("rdp:adm", "h", 3389)
        );
        assert_ne!(
            keyring_account("adm", "h", 3389),
            keyring_account_pour(Protocole::Vnc, "adm", "h", 3389)
        );
    }

    /// Un mot de passe mémorisé sous l'ancien format d'identifiant est
    /// retrouvé s'il n'a qu'une lecture, puis déplacé
    /// sous le nouveau (écrit d'abord, l'ancien oublié ensuite).
    #[test]
    fn un_ancien_compte_de_bureau_non_ambigu_migre() {
        let _g = crate::testutil::temp_home(); // AVASH_TROUSSEAU=memoire
        for (protocole, user, host, port, ancien) in [
            (
                Protocole::Rdp,
                "adm",
                "10.0.0.1",
                3389,
                "rdp:adm@10.0.0.1:3389",
            ),
            (
                Protocole::Rdp,
                r"CORP\adm",
                "2001:db8::1",
                3389,
                r"rdp:CORP\adm@2001:db8::1:3389",
            ),
            (Protocole::Vnc, "", "10.0.0.9", 5900, "vnc:@10.0.0.9:5900"),
        ] {
            crate::secrets::save(ancien, "ancien-secret").unwrap();
            let compte = keyring_account_pour(protocole, user, host, port);
            assert_eq!(
                crate::secrets::load(&compte).as_deref(),
                Some("ancien-secret"),
                "{ancien}"
            );
            assert!(
                crate::secrets::load(ancien).is_none(),
                "ancienne entrée oubliée après migration : {ancien}"
            );
            assert_eq!(
                crate::secrets::load(&compte).as_deref(),
                Some("ancien-secret"),
                "nouvelle entrée écrite : {compte}"
            );
            // Oublier emporte aussi une ancienne entrée revenue entre-temps,
            // sans quoi la migration la ferait renaître.
            crate::secrets::save(ancien, "revenu").unwrap();
            crate::secrets::forget(&compte).unwrap();
            assert!(crate::secrets::load(&compte).is_none(), "{compte}");
            assert!(crate::secrets::load(ancien).is_none(), "{ancien}");
        }
    }

    /// Un ancien identifiant AMBIGU n'est jamais relu, sous
    /// aucun des bureaux qu'il pourrait désigner : le mot de passe de l'un ne
    /// doit pas partir vers le serveur de l'autre. Il est redemandé.
    #[test]
    fn un_ancien_compte_de_bureau_ambigu_n_est_jamais_relu() {
        let _g = crate::testutil::temp_home();
        for p in [Protocole::Rdp, Protocole::Vnc] {
            let prefixe = if p == Protocole::Rdp { "rdp" } else { "vnc" };
            let id = |user: &str, host: &str, port: u16| keyring_account_pour(p, user, host, port);
            crate::secrets::save(&format!("{prefixe}:a@b@c:3389"), "secret-de-qui").unwrap();
            assert!(crate::secrets::load(&id("a@b", "c", 3389)).is_none());
            assert!(crate::secrets::load(&id("a", "b@c", 3389)).is_none());
            crate::secrets::save(&format!("{prefixe}:a:1@c:3389"), "secret-de-qui").unwrap();
            assert!(crate::secrets::load(&id("a:1", "c", 3389)).is_none());
        }
        // Un ancien compte RDP n'est pas relu comme un compte VNC, ni
        // l'inverse, ni comme un compte SSH.
        crate::secrets::save("rdp:adm@h:3389", "secret-rdp").unwrap();
        assert!(
            crate::secrets::load(&keyring_account_pour(Protocole::Vnc, "adm", "h", 3389)).is_none()
        );
        assert!(crate::secrets::load(&crate::secrets::account_id("adm", "h", 3389)).is_none());
        assert_eq!(
            crate::secrets::load(&keyring_account("adm", "h", 3389)).as_deref(),
            Some("secret-rdp")
        );
    }

    /// Le fichier d'empreintes RDP est en « clé empreinte », découpé au
    /// premier espace : une adresse à espace produit une ligne qu'on ne
    /// retrouve jamais, donc un premier contact perpétuel : le TOFU cesse de
    /// protéger sans que rien ne le dise. Un saut de ligne permettrait d'y
    /// écrire une ligne arbitraire.
    #[test]
    fn validate_refuse_une_adresse_qui_casserait_les_empreintes() {
        for mauvais in [
            "hote avec espace",
            "hote\tab",
            "hote\nautre 0000",
            "hote\rx",
        ] {
            let mut h = RdpHost::new("", "10.0.0.1", 3389, "u", 0, 0);
            h.host = mauvais.to_owned();
            assert!(
                h.validate().is_err(),
                "adresse acceptée alors qu'elle casse rdp_known_hosts : {mauvais:?}"
            );
        }
        // Une adresse normale reste acceptée (IPv6 littéral compris).
        let mut ok = RdpHost::new("", "x", 3389, "u", 0, 0);
        ok.host = "[2001:db8::1]".to_owned();
        assert!(ok.validate().is_ok());
    }

    #[test]
    fn validate_refuse_hote_ou_user_vide() {
        assert!(RdpHost::new("x", " ", 3389, "u", 1, 1).validate().is_err());
        assert!(RdpHost::new("x", "h", 3389, " ", 1, 1).validate().is_err());
        assert!(RdpHost::new("x", "h", 3389, "u", 1, 1).validate().is_ok());
    }

    /// L'authentification VNC classique n'a qu'un mot de passe : un bureau
    /// VNC sans utilisateur est valide, et son nom par défaut est l'adresse.
    #[test]
    fn un_bureau_vnc_se_passe_d_utilisateur() {
        let v = RdpHost::new("", "10.0.0.9", 5900, "", 0, 0).en(Protocole::Vnc);
        assert!(v.validate().is_ok());
        assert_eq!(v.name, "10.0.0.9");
        assert_eq!(v.compte_trousseau(), "vnc:@10.0.0.9:5900/v2");
        // Même adresse, même port : un compte RDP et un compte VNC ne se
        // marchent pas dessus dans le trousseau.
        let r = RdpHost::new("", "10.0.0.9", 5900, "", 0, 0);
        assert_ne!(r.compte_trousseau(), v.compte_trousseau());
        assert!(r.validate().is_err(), "le RDP exige un utilisateur");
    }

    /// Un fichier sans champ `protocole` se relit en RDP, et un fichier avec
    /// le champ le garde.
    #[test]
    fn le_protocole_est_rdp_par_defaut_et_survit_a_l_aller_retour() {
        let ancien =
            "- id: r-1\n  name: A\n  host: h\n  port: 3389\n  user: u\n  width: 0\n  height: 0\n";
        let lus: Vec<RdpHost> = serde_saphyr::from_str(ancien).unwrap();
        assert_eq!(lus[0].protocole, Protocole::Rdp);
        let v = RdpHost::new("V", "h", 5900, "", 0, 0).en(Protocole::Vnc);
        let texte = serde_saphyr::to_string(&std::slice::from_ref(&v)).unwrap();
        assert!(texte.contains("protocole: vnc"), "{texte}");
        let relus: Vec<RdpHost> = serde_saphyr::from_str(&texte).unwrap();
        assert_eq!(relus, vec![v]);
        assert_eq!(Protocole::depuis(Some("vnc")), Protocole::Vnc);
        assert_eq!(Protocole::depuis(Some("autre")), Protocole::Rdp);
        assert_eq!(Protocole::depuis(None), Protocole::Rdp);
        assert_eq!(Protocole::Vnc.port_par_defaut(), 5900);
    }

    #[test]
    fn persistance_aller_retour() {
        let p = temp();
        let _ = std::fs::remove_file(&p);
        assert_eq!(load_hosts_from(&p).unwrap(), [] as [RdpHost; 0]);
        let a = RdpHost::new("A", "10.0.0.1", 3389, "u", 1280, 800);
        let mut b = RdpHost::new("B", "10.0.0.2", 3390, "v", 1920, 1080);
        upsert_host_in(&p, a.clone()).unwrap();
        let all = upsert_host_in(&p, b.clone()).unwrap();
        assert_eq!(all, vec![a.clone(), b.clone()]);
        assert_eq!(load_hosts_from(&p).unwrap(), all, "relecture identique");
        // Remplacement par id ; le dossier partagé survit à l'aller-retour, et
        // n'apparaît dans le fichier que pour le bureau qui en a un.
        b.width = 2560;
        b.partage = Some("/srv/echange".to_owned());
        let all = upsert_host_in(&p, b.clone()).unwrap();
        assert_eq!(all, vec![a.clone(), b.clone()]);
        assert_eq!(
            load_hosts_from(&p).unwrap(),
            all,
            "le dossier partagé est relu"
        );
        let brut = std::fs::read_to_string(&p).unwrap();
        assert_eq!(brut.matches("partage").count(), 1, "{brut}");
        let all = remove_host_in(&p, &a.id).unwrap();
        assert_eq!(all, vec![b]);
        let _ = std::fs::remove_file(&p);
    }

    /// L'accord pour la sécurité RDP standard est faux pour un
    /// fichier sans ce champ, ne s'écrit pas tant qu'il est faux (le fichier
    /// garde la forme qu'il a sans l'accord), et survit à
    /// l'aller-retour une fois donné.
    #[test]
    fn l_accord_de_securite_standard_est_faux_par_defaut_et_se_relit() {
        let p = temp();
        let _ = std::fs::remove_file(&p);
        let mut h = RdpHost::new("vieux", "10.0.0.7", 3389, "u", 1280, 800);
        assert!(!h.securite_standard);
        save_hosts_to(&p, std::slice::from_ref(&h)).unwrap();
        let texte = std::fs::read_to_string(&p).unwrap();
        assert!(
            !texte.contains("securite_standard"),
            "un accord jamais donné ne s'écrit pas : {texte}"
        );
        assert!(!load_hosts_from(&p).unwrap()[0].securite_standard);
        h.securite_standard = true;
        save_hosts_to(&p, std::slice::from_ref(&h)).unwrap();
        let relu = load_hosts_from(&p).unwrap();
        assert!(relu[0].securite_standard);
        assert!(
            !relu[0].sans_nla && !relu[0].tls_herite,
            "un accord n'en donne pas un autre"
        );
        let _ = std::fs::remove_file(&p);
    }

    /// Même règle pour l'accord au VNC en clair : faux pour un fichier sans
    /// ce champ, absent du fichier tant qu'il est faux, relu une fois donné,
    /// et sans effet sur les autres accords.
    #[test]
    fn l_accord_au_vnc_en_clair_est_faux_par_defaut_et_se_relit() {
        let p = temp();
        let _ = std::fs::remove_file(&p);
        let mut h = RdpHost::new("ecran", "10.0.0.7", 5900, "", 0, 0).en(Protocole::Vnc);
        assert!(!h.vnc_clair);
        save_hosts_to(&p, std::slice::from_ref(&h)).unwrap();
        let texte = std::fs::read_to_string(&p).unwrap();
        assert!(
            !texte.contains("vnc_clair"),
            "un accord jamais donné ne s'écrit pas : {texte}"
        );
        assert!(!load_hosts_from(&p).unwrap()[0].vnc_clair);
        h.vnc_clair = true;
        save_hosts_to(&p, std::slice::from_ref(&h)).unwrap();
        let relu = load_hosts_from(&p).unwrap();
        assert!(relu[0].vnc_clair);
        assert!(
            !relu[0].securite_standard && !relu[0].sans_nla && !relu[0].tls_herite,
            "un accord n'en donne pas un autre"
        );
        let _ = std::fs::remove_file(&p);
    }

    /// Écrit un `rdp.yaml` avec un bureau valide A et un bureau invalide B
    /// (adresse à espace, comme en laisserait une édition à la main). `save_hosts_to` ne
    /// valide pas, donc le fichier peut légitimement contenir B.
    fn ecrire_a_et_b_invalide(p: &Path) -> (RdpHost, RdpHost) {
        let a = RdpHost::new("A", "10.0.0.1", 3389, "u", 1280, 800);
        let mut b = RdpHost::new("B", "x", 3389, "u", 1280, 800);
        b.host = "srv 01".to_owned(); // adresse à espace : invalide
        b.folder = "prod".to_owned();
        b.sans_nla = true;
        assert!(b.validate().is_err(), "B doit bien être invalide");
        save_hosts_to(p, &[a.clone(), b.clone()]).unwrap();
        (a, b)
    }

    /// Un ajout ou une suppression n'efface pas une entrée invalide du fichier :
    /// la lecture brute conserve B, seul le listing affichable l'écarte.
    #[test]
    fn une_entree_invalide_n_est_pas_effacee_par_un_upsert() {
        let p = temp();
        let _ = std::fs::remove_file(&p);
        let (a, b) = ecrire_a_et_b_invalide(&p);

        // L'utilisateur ajoute C par la fiche RDP.
        let c = RdpHost::new("C", "10.0.0.3", 3389, "w", 1280, 800);
        upsert_host_in(&p, c.clone()).unwrap();

        // B figure encore dans le fichier brut, intacte et à sa place.
        assert_eq!(
            load_hosts_brut_from(&p).unwrap(),
            vec![a.clone(), b.clone(), c.clone()],
            "B effacée ou déplacée par l'upsert"
        );
        // ... mais le listing affichable ne montre pas B (adresse cassée).
        assert_eq!(load_hosts_from(&p).unwrap(), vec![a.clone(), c.clone()]);

        // remove_host_in ne l'emporte pas non plus.
        remove_host_in(&p, &a.id).unwrap();
        assert_eq!(
            load_hosts_brut_from(&p).unwrap(),
            vec![b, c],
            "B effacée par la suppression de A"
        );
        let _ = std::fs::remove_file(&p);
    }

    /// Une entrée invalide
    /// garde sa PLACE (les écritures ne réordonnent pas le fichier), et le
    /// contrôle d'unicité d'`id` porte sur la liste BRUTE (un upsert d'un `id`
    /// présent seulement parmi les écartées remplace l'entrée au lieu de créer
    /// un doublon d'`id`).
    #[test]
    fn une_entree_invalide_garde_sa_place_et_son_id_apres_upsert() {
        let p = temp();
        let _ = std::fs::remove_file(&p);
        let (_, b) = ecrire_a_et_b_invalide(&p);
        let id_b = b.id.clone();

        // 1. Ajouter C garde B au milieu, pas rejetée en fin de fichier.
        let c = RdpHost::new("C", "10.0.0.3", 3389, "w", 0, 0);
        upsert_host_in(&p, c).unwrap();
        let noms: Vec<_> = load_hosts_brut_from(&p)
            .unwrap()
            .into_iter()
            .map(|h| h.name)
            .collect();
        assert_eq!(noms, ["A", "B", "C"], "B a changé de place");

        // 2. Un upsert de l'id de B (invisible dans la liste filtrée) remplace
        // B au lieu de créer un doublon d'id.
        let mut remplacant = RdpHost::new("B corrigé", "10.0.0.2", 3389, "u", 0, 0);
        remplacant.id = id_b.clone();
        upsert_host_in(&p, remplacant).unwrap();
        let brut = load_hosts_brut_from(&p).unwrap();
        assert_eq!(
            brut.iter().filter(|h| h.id == id_b).count(),
            1,
            "doublon d'id créé : le contrôle d'unicité a raté l'entrée écartée"
        );
        assert_eq!(brut[1].id, id_b);
        assert_eq!(
            brut[1].name, "B corrigé",
            "le remplacement a changé de place"
        );
        let _ = std::fs::remove_file(&p);
    }
}
