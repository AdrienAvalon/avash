//! Ce qu'une écriture réussie doit encore dire : une valeur saisie sans effet, un
//! nom cité ailleurs, un fichier voisin qui n'a pas suivi.
//!
//! L'interface compose la phrase dans sa langue (`web/avis.ts`) ; le cœur ne
//! rend que les faits.

use crate::SshHost;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "genre", rename_all = "kebab-case")]
pub enum Avis {
    /// La valeur saisie est écrite, mais un bloc lu avant en donne une autre.
    SansEffet {
        champ: &'static str,
        voulu: String,
        effectif: String,
    },
    /// Une valeur que l'hôte tenait d'un motif, ou de `%h`, change avec son nom.
    HeritageChange {
        champ: &'static str,
        avant: String,
        apres: String,
    },
    /// La clé a été vidée, mais une autre, écrite plus bas, prend sa place.
    CleSuivante { cle: String },
    /// L'ancien nom est encore cité par ces lignes, qu'Avash ne réécrit pas.
    EncoreCite { nom: String, lignes: Vec<String> },
    /// Un fichier inclus déclare aussi cet hôte : il reste dans la liste.
    ResteDeclare { nom: String },
    /// Les tunnels de l'hôte renommé n'ont pas suivi.
    TunnelsNonSuivis { detail: String },
    /// L'hôte est écrit, mais son dossier n'a pas rejoint le registre.
    DossierNonEnregistre { detail: String },
    /// Le mot de passe mémorisé n'a pas suivi l'hôte modifié.
    SecretNonDeplace { detail: String },
}

/// Les champs qui décident de la machine jointe, par leur directive.
const CHAMPS: [&str; 4] = ["HostName", "User", "Port", "ProxyJump"];

/// La valeur de `champ` que `h` porte, sous la forme où elle se compare.
fn valeur(h: &SshHost, champ: &str) -> Option<String> {
    let v = match champ {
        "HostName" => h.hostname.clone(),
        "User" => h.user.clone(),
        "Port" => h.port.map(|p| p.to_string()),
        "IdentityFile" => h.identity_file.clone(),
        "ProxyJump" => h
            .proxy_jump
            .as_deref()
            .map(|v| crate::normaliser_proxy_jump(v).unwrap_or_else(|_| v.to_owned()))
            // `none` et rien du tout mènent tous deux en direct.
            .filter(|v| v != "none"),
        _ => None,
    };
    v.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// La valeur que la connexion emploie : un port écrit en lettres est dit tel quel.
fn effectif(conf: &str, h: &SshHost, champ: &str) -> Option<String> {
    let port = (champ == "Port")
        .then(|| crate::port_incompris(conf, &h.alias))
        .flatten();
    port.or_else(|| valeur(h, champ))
}

/// Toutes les clés d'un hôte : `IdentityFile` s'accumule, en perdre une compte.
fn cles(conf: &str, alias: &str) -> Option<String> {
    let v: Vec<String> = crate::directives_de(conf, alias)
        .filter(|(cle, _)| cle == "identityfile")
        .map(|(_, v)| crate::dequote(v).into_owned())
        .collect();
    (!v.is_empty()).then(|| v.join(", "))
}

/// La commande par laquelle `ssh` joindrait l'hôte : la perdre avec un nom en
/// ferait une connexion directe.
fn commande(conf: &str, alias: &str) -> Option<String> {
    (crate::mandataire_dans(conf, alias) == Some("ProxyCommand"))
        .then(|| crate::directives_de(conf, alias).find(|(cle, _)| cle == "proxycommand"))?
        .map(|(_, v)| v.to_owned())
}

/// Les valeurs saisies dans `voulu` que `conf` (`Include` résolus) n'emploie pas.
pub(crate) fn sans_effet(conf: &str, voulu: &SshHost) -> Vec<Avis> {
    let alias = voulu.alias.trim();
    let Some(resolu) = crate::resoudre_hote_dans(conf, alias) else {
        return Vec::new();
    };
    let mut voulu = voulu.clone();
    voulu.hostname = voulu
        .hostname
        .map(|v| crate::developper_nom(v.trim(), alias));
    voulu.user = voulu
        .user
        .map(|v| crate::developper_compte(v.trim(), &resolu));
    CHAMPS
        .into_iter()
        .filter_map(|champ| {
            let v = valeur(&voulu, champ)?;
            let e = effectif(conf, &resolu, champ).unwrap_or_default();
            (v != e).then_some(Avis::SansEffet {
                champ,
                voulu: v,
                effectif: e,
            })
        })
        .collect()
}

/// Ce qui change avec le seul nom d'un hôte renommé, là où sa fiche ne change
/// pas : une valeur qu'il tenait d'un motif (`Host web-*`), une adresse écrite
/// avec `%h`.
pub(crate) fn heritage_change(
    (avant, ancien): (&str, &str),
    apres: &str,
    fiche: &SshHost,
    voulu: &SshHost,
) -> Vec<Avis> {
    let (Some(a), Some(b)) = (
        crate::resoudre_hote_dans(avant, ancien),
        crate::resoudre_hote_dans(apres, voulu.alias.trim()),
    ) else {
        return Vec::new();
    };
    CHAMPS
        .into_iter()
        .chain(["IdentityFile", "ProxyCommand"])
        .filter(|c| valeur(fiche, c) == valeur(voulu, c))
        .filter_map(|champ| {
            let lu = |conf: &str, h: &SshHost| match champ {
                "IdentityFile" => cles(conf, &h.alias),
                "ProxyCommand" => commande(conf, &h.alias),
                _ => effectif(conf, h, champ),
            };
            let (avant, apres) = (lu(avant, &a), lu(apres, &b));
            (avant != apres).then(|| Avis::HeritageChange {
                champ,
                avant: avant.unwrap_or_default(),
                apres: apres.unwrap_or_default(),
            })
        })
        .collect()
}
