//! Test différentiel : la lecture de `~/.ssh/config` par Avash, comparée à
//! celle d'OpenSSH (`ssh -G -F <fichier> <hôte>`, qui affiche les réglages
//! retenus sans rien contacter).
//!
//! Pour chaque hôte d'un jeu de configurations, on compare ce qu'Avash utilise
//! pour se connecter (nom d'hôte, port, utilisateur, clé, rebonds) à ce
//! qu'OpenSSH retiendrait. Les seuls écarts admis sont listés cas par cas, avec
//! leur raison ; un écart listé qui ne se produit plus fait aussi échouer le
//! test, pour que la liste reste exacte.
//!
//! Sans `ssh` sur la machine, le test le dit et s'arrête ; en CI (variable
//! `CI` posée), son absence est un échec.
//!
//! Sous Unix seulement : les chemins des fichiers d'essai y sont ceux que
//! `Include` et `ssh -G` comprennent tels quels.
#![cfg(unix)]
use super::{adresse_de, resolve_includes, resoudre_hote_dans, resoudre_maillon_dans, SshHost};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Un champ comparé.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Champ {
    HostName,
    Port,
    User,
    IdentityFile,
    ProxyJump,
}

const CHAMPS: [Champ; 5] = [
    Champ::HostName,
    Champ::Port,
    Champ::User,
    Champ::IdentityFile,
    Champ::ProxyJump,
];

/// Comment Avash atteint l'hôte.
#[derive(Clone, Copy)]
enum Acces {
    /// Hôte de la liste : il a un bloc `Host` littéral (`resoudre_hote_dans`).
    Liste,
    /// Maillon d'une chaîne `ProxyJump`, résolu par les seuls motifs s'il n'a
    /// pas de bloc à lui (`resoudre_maillon_dans`).
    Maillon,
}

struct Hote {
    alias: &'static str,
    acces: Acces,
    /// Écarts admis : (champ, raison). Chacun doit se produire.
    ecarts: &'static [(Champ, &'static str)],
}

struct Cas {
    nom: &'static str,
    /// `{INCLUS}` y est remplacé par le chemin absolu du fichier `inclus`.
    config: &'static str,
    inclus: Option<&'static str>,
    hotes: &'static [Hote],
}

const MATCH_IGNORE: &str = "Avash n'applique pas les directives des blocs Match";
const INCLUDE_CONDITIONNEL: &str =
    "Avash n'applique pas un Include écrit dans un bloc comme une inclusion conditionnelle";

const CAS: &[Cas] = &[
    Cas {
        nom: "motifs, négations, valeurs globales et première valeur retenue",
        config: "\
User globale
Port=2201
Host web web2
  HostName Web.Example.COM
  IdentityFile ~/.ssh/k1
  IdentityFile ~/.ssh/k2
Host db
  Port 2222
  User = dbuser
Host *.int !db.int
  ProxyJump bastion
  IdentityFile \"/chemin/cle avec espace\"
Host db.int
  HostName 10.0.0.5
Host web.int
  HostName web-interne.example
Host bastion
  HostName bastion.example
  User admin
",
        inclus: None,
        hotes: &[
            Hote {
                alias: "web",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "web2",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "db",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "db.int",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "web.int",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "bastion",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "autre.int",
                acces: Acces::Maillon,
                ecarts: &[],
            },
        ],
    },
    Cas {
        nom: "casse des alias, guillemets, signe égal et chaîne de rebonds",
        config: "\
Host prod
  User produser
  Port 2022
Host PROD
  HostName prod-majuscules.example
Host q
  HostName \"q.example\"
  User=\"quser\"
  User second
  Port 2024
  Port 2025
  ProxyJump saut1,admin@saut2:2200
Host *
  Port 2200
  User defaut
",
        inclus: None,
        hotes: &[
            Hote {
                alias: "prod",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "PROD",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "q",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "saut1",
                acces: Acces::Maillon,
                ecarts: &[],
            },
        ],
    },
    Cas {
        nom: "Include au milieu d'un bloc, contexte rétabli après",
        config: "\
Host a
  HostName a.example
  Include {INCLUS}
  Port 2022
Host c
  HostName c.example
",
        inclus: Some(
            "\
User inclus
Host b
  HostName b.example
  Port 2023
",
        ),
        hotes: &[
            Hote {
                alias: "a",
                acces: Acces::Liste,
                ecarts: &[],
            },
            // Chez OpenSSH, un Include écrit dans un bloc est conditionnel :
            // sous `Host a`, le `Host b` inclus ne vaut jamais pour `b`. Avash
            // applique le fichier inclus à tous les hôtes.
            Hote {
                alias: "b",
                acces: Acces::Liste,
                ecarts: &[
                    (Champ::HostName, INCLUDE_CONDITIONNEL),
                    (Champ::Port, INCLUDE_CONDITIONNEL),
                ],
            },
            Hote {
                alias: "c",
                acces: Acces::Liste,
                ecarts: &[],
            },
        ],
    },
    Cas {
        nom: "Include écrit en fin de fichier, donc dans le dernier bloc",
        config: "\
Host principal
  HostName principal.example

Include {INCLUS}
",
        inclus: Some(
            "\
Host perso
  HostName perso.example
",
        ),
        hotes: &[
            Hote {
                alias: "principal",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "perso",
                acces: Acces::Liste,
                ecarts: &[(Champ::HostName, INCLUDE_CONDITIONNEL)],
            },
        ],
    },
    Cas {
        nom: "HostName posé par un motif, jeton %h, valeurs citées",
        config: "\
Host web1 web2
  HostName %h.example.com
Host api1
  User deploy
Host api*
  HostName %h.prod.example.com
Host cite
  HostName cite%%x.example
  Port \"2222\"
  User 'bob'
Host rebond?
  HostName %h.sauts.example
",
        inclus: None,
        hotes: &[
            Hote {
                alias: "web1",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "api1",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "cite",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "rebond1",
                acces: Acces::Maillon,
                ecarts: &[],
            },
        ],
    },
    Cas {
        nom: "le même fichier inclus sous deux hôtes",
        config: "\
Host a
  HostName a.example
  Include {INCLUS}
Host b
  HostName b.example
  Include {INCLUS}
Host c
  HostName c.example
",
        inclus: Some("User deploy\nPort 2222\nProxyJump bastion\n"),
        hotes: &[
            Hote {
                alias: "a",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "b",
                acces: Acces::Liste,
                ecarts: &[],
            },
            Hote {
                alias: "c",
                acces: Acces::Liste,
                ecarts: &[],
            },
        ],
    },
    Cas {
        nom: "blocs Match : leurs directives ne sont pas appliquées",
        config: "\
Host db
  HostName db.example
Match originalhost db
  User matchuser
  Port 2022
Host web
  HostName web.example
  User webuser
Match all
  IdentityFile ~/.ssh/cle_match
  ProxyJump saut
",
        inclus: None,
        hotes: &[
            Hote {
                alias: "db",
                acces: Acces::Liste,
                ecarts: &[
                    (Champ::User, MATCH_IGNORE),
                    (Champ::Port, MATCH_IGNORE),
                    (Champ::IdentityFile, MATCH_IGNORE),
                    (Champ::ProxyJump, MATCH_IGNORE),
                ],
            },
            Hote {
                alias: "web",
                acces: Acces::Liste,
                ecarts: &[
                    (Champ::IdentityFile, MATCH_IGNORE),
                    (Champ::ProxyJump, MATCH_IGNORE),
                ],
            },
        ],
    },
];

/// Les clés qu'OpenSSH essaie quand aucune `IdentityFile` ne s'applique.
fn cle_par_defaut_d_openssh(chemin: &str) -> bool {
    chemin
        .strip_prefix("~/.ssh/id_")
        .is_some_and(|reste| !reste.contains('/'))
}

/// `ssh -G` : clé (en minuscules) -> valeurs, dans l'ordre.
fn ssh_g(fichier: &Path, alias: &str) -> HashMap<String, Vec<String>> {
    let sortie = Command::new("ssh")
        .arg("-G")
        .arg("-F")
        .arg(fichier)
        .arg(alias)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .expect("ssh -G");
    assert!(
        sortie.status.success(),
        "ssh -G {alias} a échoué : {}",
        String::from_utf8_lossy(&sortie.stderr)
    );
    let mut champs: HashMap<String, Vec<String>> = HashMap::new();
    for ligne in String::from_utf8_lossy(&sortie.stdout).lines() {
        if let Some((cle, valeur)) = ligne.split_once(' ') {
            champs
                .entry(cle.to_ascii_lowercase())
                .or_default()
                .push(valeur.to_owned());
        }
    }
    champs
}

/// Ce qu'Avash et OpenSSH retiennent pour `champ`, s'ils diffèrent.
fn ecart(
    champ: Champ,
    avash: &SshHost,
    ssh: &HashMap<String, Vec<String>>,
) -> Option<(String, String)> {
    let premier = |cle: &str| ssh.get(cle).and_then(|v| v.first()).cloned();
    let (hote, port, user) = adresse_de(avash);
    let (de_avash, de_ssh) = match champ {
        // OpenSSH abaisse le nom d'hôte final ; un nom DNS ne distingue pas la
        // casse.
        Champ::HostName => (hote.to_lowercase(), premier("hostname").unwrap_or_default()),
        Champ::Port => (port.to_string(), premier("port").unwrap_or_default()),
        Champ::User => (user, premier("user").unwrap_or_default()),
        Champ::ProxyJump => (
            avash.proxy_jump.clone().unwrap_or_default(),
            premier("proxyjump").unwrap_or_default(),
        ),
        Champ::IdentityFile => {
            let cles = ssh.get("identityfile").cloned().unwrap_or_default();
            match &avash.identity_file {
                // Avash essaie la première clé retenue ; OpenSSH les essaie
                // toutes, dans l'ordre : la première doit être la même.
                Some(cle) => (cle.clone(), cles.first().cloned().unwrap_or_default()),
                // Sans clé, Avash passe par l'agent et les clés usuelles ;
                // OpenSSH liste ses clés par défaut : pas d'écart, sauf si une
                // clé écrite dans la configuration s'applique.
                None if cles.iter().all(|c| cle_par_defaut_d_openssh(c)) => return None,
                None => (String::new(), cles.join(", ")),
            }
        }
    };
    (de_avash != de_ssh).then_some((de_avash, de_ssh))
}

fn ssh_present() -> bool {
    Command::new("ssh")
        .arg("-V")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Un dossier temporaire propre au test, retiré à la fin.
struct Dossier(PathBuf);

impl Drop for Dossier {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn la_lecture_d_avash_suit_celle_d_openssh() {
    if !ssh_present() {
        assert!(
            std::env::var_os("CI").is_none(),
            "ssh absent en CI : le test différentiel contre `ssh -G` ne peut pas tourner"
        );
        eprintln!("ssh absent : test différentiel contre `ssh -G` non joué");
        return;
    }
    let dossier =
        Dossier(std::env::temp_dir().join(format!("avash-ssh-g-{:016x}", rand::random::<u64>())));
    std::fs::create_dir_all(&dossier.0).expect("dossier temporaire");
    let mut problemes = Vec::new();
    for (n, cas) in CAS.iter().enumerate() {
        let inclus = dossier.0.join(format!("inclus-{n}"));
        if let Some(texte) = cas.inclus {
            std::fs::write(&inclus, texte).expect("fichier inclus");
        }
        let config = cas
            .config
            .replace("{INCLUS}", &inclus.display().to_string());
        let fichier = dossier.0.join(format!("config-{n}"));
        std::fs::write(&fichier, &config).expect("configuration");
        // Avash lit la configuration Include résolus, comme
        // `configuration_resolue`.
        let contenu = resolve_includes(&config, &dossier.0);
        for hote in cas.hotes {
            let avash = match hote.acces {
                Acces::Liste => {
                    let Some(h) = resoudre_hote_dans(&contenu, hote.alias) else {
                        problemes.push(format!(
                            "[{}] {} : absent de la liste d'Avash",
                            cas.nom, hote.alias
                        ));
                        continue;
                    };
                    h
                }
                Acces::Maillon => resoudre_maillon_dans(&contenu, hote.alias),
            };
            let ssh = ssh_g(&fichier, hote.alias);
            for champ in CHAMPS {
                let admis = hote.ecarts.iter().find(|(c, _)| *c == champ);
                match (ecart(champ, &avash, &ssh), admis) {
                    (Some((a, o)), None) => problemes.push(format!(
                        "[{}] {} {champ:?} : Avash « {a} », OpenSSH « {o} »",
                        cas.nom, hote.alias
                    )),
                    (None, Some((_, raison))) => problemes.push(format!(
                        "[{}] {} {champ:?} : écart admis (« {raison} ») qui ne se produit plus",
                        cas.nom, hote.alias
                    )),
                    _ => {}
                }
            }
        }
    }
    assert!(
        problemes.is_empty(),
        "écarts avec `ssh -G` :\n{}",
        problemes.join("\n")
    );
}

/// Une chaîne `ProxyJump` qu'Avash écrit est une chaîne que `ssh` lit : une
/// seule valeur refusée, et `ssh` rejette tout le fichier, pour tous les hôtes.
#[test]
fn ssh_accepte_tout_proxy_jump_qu_avash_ecrit() {
    let dir = std::env::temp_dir().join(format!("avash-pj-{}", rand::random::<u64>()));
    std::fs::create_dir_all(&dir).unwrap();
    let fichier = dir.join("config");
    let ecrit = |valeur: &str| {
        let hote = SshHost {
            alias: "cible".into(),
            proxy_jump: Some(valeur.into()),
            ..SshHost::default()
        };
        super::valider_hote(&hote)
            .ok()
            .map(|()| super::render_host_block(&hote))
    };
    for valeur in [
        "bastion, deploy@10.0.0.1:2222",
        "a,,b",
        " , a",
        ",",
        "none",
        "NONE",
        "ada@domaine@bastion",
        "u@[2001:db8::1]:2222",
        "[2001:db8::1]",
        "h:65535",
        "ssh://h",
        "ssh://ada%40domaine@h:2222",
        "a,ssh://b/",
    ] {
        let bloc = ecrit(valeur).unwrap_or_else(|| panic!("« {valeur} » refusé"));
        std::fs::write(&fichier, &bloc).unwrap();
        let sortie = match Command::new("ssh")
            .args(["-G", "-F"])
            .arg(&fichier)
            .arg("cible")
            .stdin(Stdio::null())
            .output()
        {
            Ok(s) => s,
            Err(e) => {
                assert!(std::env::var_os("CI").is_none(), "ssh absent en CI : {e}");
                return;
            }
        };
        assert!(sortie.status.success(), "ssh refuse :\n{bloc}");
    }
    for valeur in [
        "h:99999",
        "h:0",
        "h:x",
        "h:",
        "user@",
        "@h",
        "a b",
        "2001:db8::1",
        "[::1",
        "[::1]x",
        "h/x",
        "ssh://[::1]:22",
        "ssh://h:0",
        "h#x",
        "a,none",
        "a,b:0",
    ] {
        assert!(ecrit(valeur).is_none(), "« {valeur} » accepté");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `ProxyCommand none` lu avant un `ProxyJump` : connexion directe, comme `ssh`.
#[test]
fn proxycommand_none_ecarte_le_rebond_qui_suit() {
    let conf = "Host a\n  ProxyCommand none\n\nHost b\n  User u\n\nHost a b\n  ProxyJump saut\n";
    let saut = |alias| resoudre_hote_dans(conf, alias).unwrap().proxy_jump;
    assert_eq!(saut("a"), None);
    assert_eq!(saut("b").as_deref(), Some("saut"));
}
