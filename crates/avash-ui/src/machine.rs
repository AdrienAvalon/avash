//! Quelle machine sert un onglet : ce qui distingue deux serveurs de même
//! adresse privée, chacun derrière son bastion.
//!
//! L'accord de prêt de l'agent et l'origine d'une reprise SFTP s'y rapportent :
//! ce qui vaut pour l'une ne doit pas valoir pour l'autre.

use avash::ssh::Hop;

/// Une machine jointe par un onglet.
#[derive(Clone, Debug, Default)]
pub struct Machine {
    /// `root@10.0.0.5:22 (site-a) via root@bastion-a:22`.
    nom: String,
    /// L'origine que la 0.25.2 lui donnait (`root@10.0.0.5:22`), quand aucun
    /// autre hôte déclaré ne la partage : partagée, on ne sait plus à qui est une
    /// reprise qui la porte.
    ancienne_origine: Option<String>,
    /// Est-elle jointe à travers un rebond ?
    pub(crate) par_rebond: bool,
}

/// `compte@adresse:port`, suivi du `HostKeyAlias` s'il y en a un.
fn maillon(user: &str, addr: &str, port: u16, nom_de_cle: Option<&str>) -> String {
    let alias = nom_de_cle.map_or_else(String::new, |n| format!(" ({n})"));
    format!("{user}@{addr}:{port}{alias}")
}

impl Machine {
    /// `seule` : aucun autre hôte déclaré n'a ce compte, cette adresse et ce port.
    pub(crate) fn nouvelle(
        user: &str,
        addr: &str,
        port: u16,
        nom_de_cle: Option<&str>,
        rebonds: &[Hop],
        seule: bool,
    ) -> Self {
        let mut nom = maillon(user, addr, port, nom_de_cle);
        for r in rebonds {
            let nom_de_cle = r.auth.regles.nom_de_cle.as_deref();
            nom.push_str(" via ");
            nom.push_str(&maillon(&r.auth.user, &r.addr, r.port, nom_de_cle));
        }
        Self {
            nom,
            ancienne_origine: seule.then(|| maillon(user, addr, port, None)),
            par_rebond: !rebonds.is_empty(),
        }
    }

    /// Ce qui la distingue de toute autre, lisible dans une boîte.
    pub(crate) fn nom(&self) -> &str {
        &self.nom
    }

    /// Son nom dans une carte de reprise. Le préfixe l'écarte des origines de la
    /// 0.25.2, où deux machines de même adresse avaient la même.
    pub(crate) fn origine(&self) -> String {
        format!("machine {}", self.nom)
    }

    pub(crate) fn ancienne_origine(&self) -> Option<&str> {
        self.ancienne_origine.as_deref()
    }
}

/// L'adresse désigne-t-elle la machine qui la joint ? Dite à un autre hôte, elle
/// le désignerait, lui.
pub(crate) fn est_bouclage(adresse: &str) -> bool {
    let nue = adresse.trim_start_matches('[').trim_end_matches(']');
    let nue = nue.trim_end_matches('.').to_ascii_lowercase();
    if let Ok(ip) = nue.parse::<std::net::IpAddr>() {
        let ip = ip.to_canonical();
        return ip.is_loopback() || ip.is_unspecified();
    }
    nue == "localhost"
        || nue.starts_with("localhost.")
        || nue.ends_with(".localhost")
        || matches!(nue.as_str(), "ip6-localhost" | "ip6-loopback" | "0")
        // Les formes abrégées que `ssh` accepte : `127.1`.
        || (nue.starts_with("127.") && nue.bytes().all(|o| o.is_ascii_digit() || o == b'.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_adresse_de_bouclage_se_reconnait_sous_toutes_ses_formes() {
        for oui in [
            "127.0.0.1",
            "127.1",
            "127.0.1.1",
            "localhost",
            "LOCALHOST.",
            "localhost.localdomain",
            "vm.localhost",
            "::1",
            "[::1]",
            "::ffff:127.0.0.1",
            "0.0.0.0",
            "::",
        ] {
            assert!(est_bouclage(oui), "{oui}");
        }
        for non in [
            "10.0.0.5",
            "127.exemple.fr",
            "localhosts.fr",
            "2001:db8::1",
            "srv",
        ] {
            assert!(!est_bouclage(non), "{non}");
        }
    }

    #[test]
    fn deux_machines_de_meme_adresse_ont_deux_noms() {
        let hop = |addr: &str| Hop {
            addr: addr.into(),
            port: 22,
            auth: avash::ssh::ClientAuth {
                user: "root".into(),
                key_path: None,
                password: None,
                regles: avash::ssh::ReglesSsh::default(),
            },
        };
        let m = |alias, rebonds: &[Hop]| {
            Machine::nouvelle("root", "10.0.0.5", 22, alias, rebonds, false)
        };
        let toutes = [
            m(None, &[]),
            m(Some("site-a"), &[]),
            m(None, &[hop("bastion-a")]),
            m(None, &[hop("bastion-b")]),
            m(Some("site-a"), &[hop("bastion-a")]),
        ];
        let noms: std::collections::HashSet<_> = toutes.iter().map(Machine::nom).collect();
        assert_eq!(noms.len(), toutes.len(), "{noms:?}");
        assert_eq!(
            toutes[4].nom(),
            "root@10.0.0.5:22 (site-a) via root@bastion-a:22"
        );
        // Une origine nouvelle ne se confond jamais avec une ancienne.
        let seule = Machine::nouvelle("root", "10.0.0.5", 22, None, &[], true);
        assert_eq!(seule.ancienne_origine(), Some("root@10.0.0.5:22"));
        assert_ne!(seule.origine(), "root@10.0.0.5:22");
        assert_eq!(toutes[0].ancienne_origine(), None);
    }
}
