//! Mémoire des onglets ouverts : ce qui l'était à la dernière fermeture, pour
//! proposer de le rouvrir au lancement suivant.
//!
//! Le front l'écrit à chaque ouverture ou fermeture d'onglet, pas à la sortie
//! de l'application : sous `WebKitGTK`, la fermeture de la fenêtre ne laisse
//! pas toujours le temps à un `beforeunload`, et une mémoire qui manquait la
//! dernière minute mentait. Elle vit dans le répertoire de configuration
//! (`onglets.json`), à côté des bureaux RDP et des snippets : la suite bout en
//! bout le vide avant chaque fichier de scénarios, l'isolation est la même.
//! Y figurent des hôtes déclarés (alias SSH, identifiant de bureau) et, depuis
//! #189 (audit UX du 2 décembre 2026), les connexions directes ouvertes, par
//! leur seul hôte, port et utilisateur : jamais un mot de passe, un chemin de
//! clé ni une phrase de passe. Le type n'a pas de champ pour eux, et serde
//! écarte tout champ inconnu : un secret envoyé par erreur ne touche pas le
//! disque. Rien ne se reconnecte seul : l'accueil propose, l'utilisateur
//! clique, puis saisit le mot de passe.

use serde::{Deserialize, Serialize};

/// Un onglet à rouvrir : un hôte de `~/.ssh/config`, un bureau enregistré, ou
/// une connexion directe (#189).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum OngletMemorise {
    Ssh {
        alias: String,
    },
    Rdp {
        host_id: String,
    },
    /// Hôte, port, utilisateur : rien d'autre, et surtout aucun secret.
    Directe {
        protocole: ProtocoleDirect,
        host: String,
        port: u16,
        user: String,
    },
}

/// Le protocole d'une connexion directe : il choisit la boîte de dialogue et
/// le port par défaut à la réouverture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProtocoleDirect {
    Ssh,
    Rdp,
    Vnc,
}

/// Plus que ça, ce n'est plus une session de travail, c'est un fichier
/// accidentel : on ne rouvrirait pas cent onglets d'un coup.
const ONGLETS_MAX: usize = 32;

/// Part des connexions directes dans la liste : chacune redemande un mot de
/// passe à la réouverture, huit boîtes à la suite suffisent.
const DIRECTES_MAX: usize = 8;

/// Une adresse DNS tient en 253 octets ; 255 laisse la marge d'une IPv6 à
/// zone. Un utilisateur de 256 octets dépasse déjà tout système courant.
const HOTE_MAX: usize = 255;
const UTILISATEUR_MAX: usize = 256;

/// Une connexion directe qu'on peut proposer de rouvrir : adresse non vide,
/// longueurs bornées (en octets, comme le front), aucun caractère de
/// contrôle, port non nul. Ni « @ » ni blanc dans l'adresse, ni « : » dans
/// l'utilisateur : « alice:motdepasse@srv » saisi dans l'adresse était écrit
/// tel quel sur le disque (relecture adverse de #189).
fn directe_valide(host: &str, port: u16, user: &str) -> bool {
    let propre = |s: &str| !s.chars().any(char::is_control);
    !host.is_empty()
        && host.len() <= HOTE_MAX
        && user.len() <= UTILISATEUR_MAX
        && port != 0
        && propre(host)
        && propre(user)
        && !host.contains('@')
        && !host.chars().any(char::is_whitespace)
        && !user.contains(':')
}

/// Ce qui mérite d'être écrit ou relu : les connexions directes valides, au
/// plus [`DIRECTES_MAX`], dans une liste d'au plus [`ONGLETS_MAX`] entrées.
fn retenir(onglets: impl IntoIterator<Item = OngletMemorise>) -> Vec<OngletMemorise> {
    let mut directes = 0;
    onglets
        .into_iter()
        .filter(|o| match o {
            OngletMemorise::Directe {
                host, port, user, ..
            } => {
                directe_valide(host, *port, user) && {
                    directes += 1;
                    directes <= DIRECTES_MAX
                }
            }
            _ => true,
        })
        .take(ONGLETS_MAX)
        .collect()
}

fn chemin() -> Result<std::path::PathBuf, String> {
    avash::repertoire_configuration()
        .map(|d| d.join("avash").join("onglets.json"))
        .ok_or_else(|| "Répertoire de configuration introuvable.".to_owned())
}

/// Écrit la liste (atomiquement, en 0600) ; une liste vide retire le fichier.
#[tauri::command(async)]
pub fn onglets_memoriser(onglets: Vec<OngletMemorise>) -> Result<(), String> {
    let chemin = chemin()?;
    let liste = retenir(onglets);
    if liste.is_empty() {
        return match std::fs::remove_file(&chemin) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        };
    }
    let json = serde_json::to_vec_pretty(&liste).map_err(|e| e.to_string())?;
    if let Some(parent) = chemin.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    avash::ecrire_atomiquement(&chemin, &json).map_err(|e| e.to_string())
}

/// La liste mémorisée ; un fichier absent ou illisible vaut « rien » : on ne
/// bloque pas un lancement pour une mémoire cassée.
#[tauri::command(async)]
#[must_use]
pub fn onglets_memorises() -> Vec<OngletMemorise> {
    let Ok(chemin) = chemin() else {
        return Vec::new();
    };
    std::fs::read(&chemin)
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<OngletMemorise>>(&b).ok())
        .map_or_else(Vec::new, retenir)
}

#[cfg(test)]
mod tests_onglets {
    use super::{onglets_memoriser, onglets_memorises, OngletMemorise};
    use crate::commands::tests::with_ssh_config;

    /// Aller-retour : ce qui est écrit se relit dans l'ordre, une liste vide
    /// efface, et l'absence de fichier vaut « rien ».
    #[test]
    fn la_memoire_se_relit_dans_l_ordre_et_s_efface_sur_une_liste_vide() {
        let _g = with_ssh_config("");
        assert_eq!(onglets_memorises(), [] as [OngletMemorise; 0]);
        let liste = vec![
            OngletMemorise::Ssh {
                alias: "web-1".into(),
            },
            OngletMemorise::Rdp {
                host_id: "b7".into(),
            },
            OngletMemorise::Ssh {
                alias: "db-1".into(),
            },
        ];
        onglets_memoriser(liste.clone()).unwrap();
        assert_eq!(onglets_memorises(), liste);
        onglets_memoriser(Vec::new()).unwrap();
        assert_eq!(onglets_memorises(), [] as [OngletMemorise; 0]);
        // Effacer deux fois ne se plaint pas.
        onglets_memoriser(Vec::new()).unwrap();
    }

    /// Un fichier corrompu ou trop long ne bloque rien : rien à rouvrir, ou
    /// seulement les premiers.
    #[test]
    fn une_memoire_cassee_vaut_rien_et_une_trop_longue_est_tronquee() {
        let _g = with_ssh_config("");
        let chemin = avash::repertoire_configuration()
            .unwrap()
            .join("avash")
            .join("onglets.json");
        std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
        std::fs::write(&chemin, b"{pas du json").unwrap();
        assert_eq!(onglets_memorises(), [] as [OngletMemorise; 0]);
        let trop: Vec<OngletMemorise> = (0..100)
            .map(|i| OngletMemorise::Ssh {
                alias: format!("h{i}"),
            })
            .collect();
        onglets_memoriser(trop).unwrap();
        assert_eq!(onglets_memorises().len(), super::ONGLETS_MAX);
    }

    /// #189 : une connexion directe se retient par son hôte, son port et son
    /// utilisateur. Un secret glissé dans l'objet par le front (mot de passe,
    /// chemin de clé, phrase de passe) n'a pas de champ où atterrir : il
    /// n'est jamais écrit dans `onglets.json`.
    #[test]
    fn une_connexion_directe_se_retient_sans_aucun_secret() {
        let _g = with_ssh_config("");
        // Valeurs factices composées à l'exécution : écrites en clair à côté
        // de leur clé, elles font sonner les détecteurs de secrets du dépôt.
        let marque = "s3cret";
        let recu: Vec<OngletMemorise> = serde_json::from_value(serde_json::json!([{
            "kind": "directe", "protocole": "ssh", "host": "203.0.113.9", "port": 2222, "user": "deploy",
            "password": format!("{marque}-mdp"),
            "key_path": format!("/home/moi/.ssh/id_{marque}"),
            "passphrase": format!("{marque}-phrase"),
        }]))
        .unwrap();
        onglets_memoriser(recu).unwrap();
        let chemin = avash::repertoire_configuration()
            .unwrap()
            .join("avash")
            .join("onglets.json");
        let ecrit = std::fs::read_to_string(&chemin).unwrap();
        assert!(
            !ecrit.contains("s3cret"),
            "un secret est arrivé sur le disque : {ecrit}"
        );
        assert_eq!(
            onglets_memorises(),
            [OngletMemorise::Directe {
                protocole: super::ProtocoleDirect::Ssh,
                host: "203.0.113.9".into(),
                port: 2222,
                user: "deploy".into(),
            }]
        );
    }

    /// #189 : la part des connexions directes est bornée, et une cible
    /// invalide (adresse vide ou démesurée, utilisateur démesuré, port nul)
    /// n'est ni écrite ni relue.
    #[test]
    fn les_connexions_directes_sont_bornees_et_validees() {
        let _g = with_ssh_config("");
        let directe = |host: &str, port: u16, user: &str| OngletMemorise::Directe {
            protocole: super::ProtocoleDirect::Rdp,
            host: host.into(),
            port,
            user: user.into(),
        };
        let mut liste: Vec<OngletMemorise> = (0..20)
            .map(|i| directe("10.0.0.9", 3000 + i, "moi"))
            .collect();
        liste.push(OngletMemorise::Ssh {
            alias: "web-1".into(),
        });
        liste.push(directe("", 3389, "moi"));
        liste.push(directe(&"h".repeat(256), 3389, "moi"));
        liste.push(directe("10.0.0.9", 3389, &"u".repeat(257)));
        liste.push(directe("10.0.0.9", 0, "moi"));
        onglets_memoriser(liste).unwrap();
        let relu = onglets_memorises();
        let directes = relu
            .iter()
            .filter(|o| matches!(o, OngletMemorise::Directe { .. }))
            .count();
        assert_eq!(directes, super::DIRECTES_MAX);
        assert!(relu.contains(&OngletMemorise::Ssh {
            alias: "web-1".into()
        }));
        // Un fichier modifié à la main n'y échappe pas : la relecture filtre aussi.
        let chemin = avash::repertoire_configuration()
            .unwrap()
            .join("avash")
            .join("onglets.json");
        std::fs::write(
            &chemin,
            br#"[{"kind":"directe","protocole":"vnc","host":"","port":5900,"user":""},
                 {"kind":"directe","protocole":"vnc","host":"vm","port":5900,"user":""}]"#,
        )
        .unwrap();
        assert_eq!(
            onglets_memorises(),
            [OngletMemorise::Directe {
                protocole: super::ProtocoleDirect::Vnc,
                host: "vm".into(),
                port: 5900,
                user: String::new(),
            }]
        );
    }

    /// Relecture adverse de #189 : « alice:motdepasse@srv » saisi dans
    /// l'adresse était accepté et écrit sur le disque. Une adresse porteuse
    /// de « @ » ou d'un blanc, un utilisateur porteur de « : » ne sont ni
    /// écrits ni relus ; la borne de longueur se compte en octets, des deux
    /// côtés.
    #[test]
    fn une_cible_qui_porte_un_identifiant_n_est_jamais_retenue() {
        let _g = with_ssh_config("");
        let directe = |host: &str, user: &str| OngletMemorise::Directe {
            protocole: super::ProtocoleDirect::Ssh,
            host: host.into(),
            port: 22,
            user: user.into(),
        };
        onglets_memoriser(vec![
            directe("alice:motdepasse@srv", "alice"),
            directe("srv motdepasse", "alice"),
            directe("srv\u{a0}x", "alice"),
            directe("srv", "alice:motdepasse"),
            directe(&"é".repeat(128), "alice"),
        ])
        .unwrap();
        assert_eq!(onglets_memorises(), [] as [OngletMemorise; 0]);
        onglets_memoriser(vec![directe(&"é".repeat(127), "alice")]).unwrap();
        assert_eq!(onglets_memorises().len(), 1);
    }
}
