use super::{parse_config_str, split_proxy_jump};

/// Générateur déterministe (LCG) : une suite rejouable, aucun crate de plus.
struct Graine(u64);
impl Graine {
    fn suivant(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn entre(&mut self, borne: usize) -> usize {
        (self.suivant() as usize) % borne.max(1)
    }
}

const SOUCHE: &str = "\
# Configuration réaliste, avec ce que le parseur sait lire.
Include ~/.ssh/conf.d/*.conf
Host prod
  HostName 10.0.0.7
  User alice
  Port 2222
  IdentityFile ~/.ssh/id_ed25519
  ProxyJump bastion, relais:2200
  #Tags: prod, web
  #Folder: equipes/acme
Host bastion
  HostName bastion.example.net
  User rebond
Match host *.interne
  ProxyJump none
Host *
  ServerAliveInterval 30
";

/// Fragments qui visent les chemins du parseur : mots-clés, séparateurs,
/// commentaires porteurs de sens, valeurs vides, octets hostiles.
const FRAGMENTS: &[&str] = &[
    "Host ",
    "Host\t",
    "Match ",
    "Include ",
    "ProxyJump ",
    "#Tags: ",
    "#Folder: ",
    "Port ",
    "Port 99999",
    "Port 0",
    ":0",
    "\n",
    "\r\n",
    "\0",
    "  ",
    "=",
    "\"",
    "'",
    "\\",
    "\\ ",
    "*",
    "?",
    ",",
    "../",
    "é",
    "\u{feff}",
    "\u{2028}",
    "none",
];

fn muter(graine: &mut Graine, base: &str) -> String {
    let mut octets: Vec<u8> = base.as_bytes().to_vec();
    for _ in 0..=graine.entre(6) {
        match graine.entre(6) {
            0 if !octets.is_empty() => {
                let i = graine.entre(octets.len());
                octets[i] = graine.suivant() as u8;
            }
            1 if !octets.is_empty() => {
                let i = graine.entre(octets.len());
                octets.truncate(i);
            }
            2 => {
                let i = graine.entre(octets.len() + 1);
                let f = FRAGMENTS[graine.entre(FRAGMENTS.len())];
                octets.splice(i..i, f.bytes());
            }
            3 if octets.len() > 2 => {
                let a = graine.entre(octets.len());
                let b = a + graine.entre(octets.len() - a);
                let bloc: Vec<u8> = octets[a..b].to_vec();
                let i = graine.entre(octets.len());
                octets.splice(i..i, bloc);
            }
            4 if octets.len() > 2 => {
                let a = graine.entre(octets.len());
                let b = a + graine.entre(octets.len() - a);
                octets.drain(a..b);
            }
            _ => {
                let i = graine.entre(octets.len() + 1);
                let n = 1 + graine.entre(64);
                octets.splice(i..i, std::iter::repeat_n(b'A', n));
            }
        }
    }
    // Le parseur reçoit une `&str` (conversion lossy des octets mutés). À ne
    // pas confondre avec `read_to_string`, qui n'est PAS lossy : il rend
    // `Err(InvalidData)` sur un octet non UTF-8. Ce banc n'exerce donc que
    // `parse_config_str`, pas le vrai comportement de lecture ; le refus
    // d'un `config` non UTF-8 est couvert par les tests de `save_tests`.
    String::from_utf8_lossy(&octets).into_owned()
}

/// Aucune mutation ne fait paniquer le parseur, et ce qu'il rend reste
/// cohérent : un alias jamais vide, un port jamais nul, des rebonds sans
/// espace autour.
#[test]
fn aucun_fichier_mute_ne_fait_paniquer_le_parseur() {
    let mut graine = Graine(0x5eed_0002_0926);
    let mut hotes_vus = 0usize;
    for _ in 0..2_000 {
        let contenu = muter(&mut graine, SOUCHE);
        let hotes = parse_config_str(&contenu);
        for h in &hotes {
            assert!(!h.alias.is_empty(), "alias vide pour :\n{contenu}");
            assert!(!h.alias.contains(['\n', '\r']), "alias multiligne");
            assert_ne!(h.port, Some(0), "port nul accepté pour :\n{contenu}");
            if let Some(pj) = &h.proxy_jump {
                for hop in split_proxy_jump(pj) {
                    assert_eq!(hop.host.trim(), hop.host, "rebond non rogné : {hop:?}");
                    assert!(
                        !hop.host.starts_with('['),
                        "crochet IPv6 gardé dans l'hôte : {hop:?}"
                    );
                }
            }
        }
        hotes_vus += hotes.len();
    }
    assert!(
        hotes_vus > 0,
        "les mutations ont tué toutes les entrées : test sans portée"
    );
}

/// Remettre à jour les blocs de dossier d'un fichier abîmé ne perd ni n'invente
/// d'hôte, ne change rien hors de ces blocs, et se stabilise tout de suite.
#[test]
fn recomposer_un_fichier_mute_garde_ses_hotes() {
    use crate::reglages_dossier::{extraire, recomposer};
    let souche = SOUCHE.replace(
        "Match host",
        "\n# Avash-Folder-Settings: equipes\nHost prod\n  User commun\n  ForwardAgent yes\n\nMatch host",
    );
    let mut graine = Graine(0x5eed_0022_1226);
    let mut regles = 0usize;
    for _ in 0..4_000 {
        let contenu = muter(&mut graine, &souche);
        let une_fois = recomposer(&contenu);
        assert_eq!(recomposer(&une_fois), une_fois, "instable :\n{contenu}");
        assert_eq!(
            format!("{:?}", parse_config_str(&une_fois)),
            format!("{:?}", parse_config_str(&contenu)),
            "hôtes changés :\n{contenu}"
        );
        let (nu, reglages) = extraire(&contenu);
        regles += reglages.len();
        assert_eq!(extraire(&nu).1, [], "un bloc échappe à l'extraction");
        for ligne in nu.lines().filter(|l| !l.trim().is_empty()) {
            assert!(une_fois.contains(ligne), "ligne perdue : {ligne:?}");
        }
    }
    assert!(
        regles > 1_000,
        "trop peu de blocs mis à l'épreuve : {regles}"
    );
}

/// Ce que le parseur rend se réécrit et se relit : un bloc rendu illisible serait
/// perdu à la prochaine sauvegarde. Mêmes invariants que la cible `config_ssh`.
#[test]
fn un_hote_lu_dans_un_fichier_mute_se_reecrit_et_se_relit() {
    let souche = SOUCHE
        .replace("User alice", r#"User "DOM\\ali'ce""#)
        .replace("id_ed25519", r"ma\ cle")
        .replace("Host prod", "Host \"prod\" 'pre prod' p\\\"r");
    let mut graine = Graine(0x5eed_1224_2026);
    let mut ecrits = 0usize;
    for _ in 0..4_000 {
        let contenu = muter(&mut graine, &souche);
        for h in parse_config_str(&contenu) {
            let bloc = crate::render_host_block(&h);
            let relu = parse_config_str(&bloc);
            assert_eq!(relu.len(), 1, "bloc illisible :\n{bloc}\nde\n{contenu}");
            assert_eq!(relu[0].alias, h.alias, "alias perdu :\n{bloc}");
            if crate::valider_hote(&h).is_err() {
                continue;
            }
            ecrits += 1;
            assert!(bloc.lines().all(crate::guillemets_apparies), "{bloc}");
            // L'écriture rogne les valeurs, vides comprises.
            let rogne = |v: &Option<String>| {
                let v = v.as_deref().map(str::trim).filter(|v| !v.is_empty());
                v.map(str::to_owned)
            };
            assert_eq!(relu[0].user, rogne(&h.user), "{bloc}");
            assert_eq!(relu[0].identity_file, rogne(&h.identity_file), "{bloc}");
            assert_eq!(relu[0].hostname, rogne(&h.hostname), "{bloc}");
        }
    }
    assert!(ecrits > 1_000, "trop peu d'hôtes valides : {ecrits}");
}

/// OpenSSH refuse « Port 0 » (cas trouvé par cargo-fuzz) : un port nul n'est
/// pas un port, ni pour l'hôte ni pour un rebond.
#[test]
fn le_port_zero_n_est_pas_un_port() {
    let hotes = parse_config_str("Host a\n  HostName a.local\n  Port 0\n");
    assert_eq!(hotes.len(), 1);
    assert_eq!(hotes[0].port, None);
    let hops = split_proxy_jump("relais:0, autre:2200");
    assert_eq!(hops.len(), 2);
    assert_eq!(hops[0].host, "relais:0");
    assert_eq!(hops[0].port, None);
    assert_eq!(hops[1].port, Some(2200));
}

/// Les mutations sont rejouables : deux exécutions rendent la même suite.
#[test]
fn la_suite_de_mutations_est_deterministe() {
    let a: Vec<String> = {
        let mut g = Graine(42);
        (0..20).map(|_| muter(&mut g, SOUCHE)).collect()
    };
    let b: Vec<String> = {
        let mut g = Graine(42);
        (0..20).map(|_| muter(&mut g, SOUCHE)).collect()
    };
    assert_eq!(a, b);
}
