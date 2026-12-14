//! Le rendu Markdown des documents tirés des sessions
//! (`journal::doc::rendu::rendre`) : les commandes, les sorties, les titres
//! de repère et les répertoires viennent du serveur ou de l'utilisateur, et
//! doivent rester dans leur bloc ou dans leur ligne quoi qu'ils contiennent
//! (clôtures d'accents graves, HTML, retours à la ligne, adresses à
//! anonymiser).
//!
//! L'entrée : un premier octet d'options (langue, réutilisable, bandeau,
//! nettoyage, sorties entières, mots de passe en clair, couleurs),
//! puis une suite d'étapes. Un octet de contrôle `b` dit le genre (`b % 4` :
//! 0 commande, 1 repère, 2 commande qui touche un secret, 3 changement de
//! machine) et la longueur (`b >> 2`, de 0 à 62 ; 63 annonce une longueur sur
//! les deux octets suivants) ; viennent ensuite les octets du bloc, lus en
//! UTF-8 avec remplacement. Pour une commande, le texte avant le premier
//! NUL est la commande, la suite sa sortie (une ligne par `\n`), son premier
//! octet donne le code de retour et un `\x01` dans la commande en fait un
//! répertoire annoncé.
//!
//! Avec les couleurs, chaque caractère d'une sortie reçoit un style tiré de
//! sa place (couleur de palette ou directe, gras), et un octet sur deux de la
//! commande la fait passer pour une application plein écran.
//!
//! Ce qui doit tenir, pour les trois profils, réutilisable ou non : aucune
//! panique ; chaque bloc de code ou `<pre>` ouvert est refermé ; hors des
//! blocs, aucune ligne ne commence par `#` sans être un titre posé par le
//! rendu (`# `, `## `, `### `, `#### `) ni par une balise HTML autre que
//! `<pre>` ; dans un `<pre>`, aucune balise autre que les `<span style>` du
//! rendu ; aucun ESC nulle part.
#![no_main]

use avash::journal::doc::couleurs::{Couleur, Style};
use avash::journal::doc::lecture::ResumeSession;
use avash::journal::doc::bandeau::Bandeau;
use avash::journal::doc::modele::{Etape, SaisieSecrete, SessionEtapes};
use avash::journal::doc::nettoyage::{Profil, Reglage};
use avash::journal::doc::rendu::{rendre, Langue, Options};
use avash::journal::{Etat, OrigineSecret};
use libfuzzer_sys::fuzz_target;
use std::time::{Duration, UNIX_EPOCH};
use zeroize::Zeroizing;

fn session(machine: &str, rang: u64, etat: Etat) -> SessionEtapes {
    SessionEtapes {
        resume: ResumeSession {
            id: format!("s{rang}"),
            ouverture: UNIX_EPOCH + Duration::from_secs(1_899_723_600 + rang * 60),
            fin: None,
            protocole: "ssh".into(),
            hote: format!("{machine}.example"),
            utilisateur: "ada".into(),
            alias: machine.into(),
            decalage_min: (rang % 2 == 0).then_some(60),
            etat,
            en_cours: false,
        },
        etapes: Vec::new(),
        plages_secretes: Vec::new(),
        saisies_secretes: Vec::new(),
        sans_releve: 0,
    }
}

/// Les balises qu'un `<pre>` du rendu peut porter, retirées de `l` : il ne
/// doit plus rester de `<`.
fn sans_balises_du_rendu(l: &str) -> String {
    let mut reste = l.replace("</span>", "");
    while let Some(i) = reste.find("<span style=\"") {
        let Some(fin) = reste[i..].find("\">") else {
            break;
        };
        let style = &reste[i + 13..i + fin];
        assert!(
            style
                .split(';')
                .all(|d| d == "font-weight:bold" || (d.len() == 13 && d.starts_with("color:#") && d[7..].chars().all(|c| c.is_ascii_hexdigit()))),
            "style inattendu : {style:?}"
        );
        reste.replace_range(i..i + fin + 2, "");
    }
    reste
}

/// Les blocs de code sont tous refermés, et aucun titre n'est injecté.
fn verifier(md: &str) {
    assert!(!md.contains('\x1b'), "ESC dans le document");
    let mut ouvert: Option<usize> = None;
    let mut pre = false;
    for l in md.lines() {
        if pre {
            if l == "</pre>" {
                pre = false;
            } else {
                assert!(!sans_balises_du_rendu(l).contains('<'), "balise injectée dans un <pre> : {l:?}");
            }
            continue;
        }
        let n = l.chars().take_while(|&c| c == '`').count();
        match ouvert {
            None if l == "<pre>" => pre = true,
            None if n >= 3 => ouvert = Some(n),
            Some(m) if n >= m && l[n..].trim().is_empty() => ouvert = None,
            Some(_) => {}
            None => {
                assert!(!l.starts_with('<'), "HTML hors d'un bloc : {l:?}");
                if l.starts_with('#') {
                    let diese = l.chars().take_while(|&c| c == '#').count();
                    assert!(
                        (1..=4).contains(&diese) && l[diese..].starts_with(' '),
                        "titre injecté : {l:?}"
                    );
                }
            }
        }
    }
    assert!(ouvert.is_none(), "bloc de code jamais refermé");
    assert!(!pre, "<pre> jamais refermé");
}

fuzz_target!(|data: &[u8]| {
    let Some((&options, mut reste)) = data.split_first() else {
        return;
    };
    let mut sessions = vec![session("srv-a", 0, Etat::Intacte)];
    let mut t = 0u64;
    while let Some((&b, suite)) = reste.split_first() {
        reste = suite;
        let mut n = usize::from(b >> 2);
        if n == 63 {
            let Some(l) = reste.get(..2) else { break };
            n = usize::from(u16::from_le_bytes([l[0], l[1]]));
            reste = &reste[2..];
        }
        let bloc = &reste[..n.min(reste.len())];
        reste = &reste[bloc.len()..];
        t += 1000;
        let texte = String::from_utf8_lossy(bloc).into_owned();
        let courante = sessions.last_mut().expect("au moins une session");
        let machine = courante.resume.alias.clone();
        match b % 4 {
            3 => {
                let rang = sessions.len() as u64;
                let etat = match bloc.first().copied().unwrap_or(0) % 3 {
                    0 => Etat::Intacte,
                    1 => Etat::Tronquee,
                    _ => Etat::Alteree(texte.clone()),
                };
                sessions.push(session(&texte, rang, etat));
            }
            1 => courante.etapes.push(Etape {
                t,
                machine,
                commande: None,
                cwd: None,
                code: None,
                sortie: Vec::new(),
                couleurs: Vec::new(),
                plein_ecran: false,
                repere: Some(texte),
                collage: false,
                retiree_secret: bloc.first().is_some_and(|x| x % 2 == 1),
            }),
            genre => {
                let (commande, sortie) = texte.split_once('\0').unwrap_or((&texte, ""));
                let (commande, cwd) = match commande.split_once('\x01') {
                    Some((c, d)) => (c.to_owned(), Some(d.to_owned())),
                    None => (commande.to_owned(), None),
                };
                let secret = genre == 2;
                if secret {
                    courante.saisies_secretes.push(SaisieSecrete {
                        t,
                        origine: OrigineSecret::NoEcho,
                        texte: Zeroizing::new(commande.clone()),
                        retires: None,
                    });
                }
                courante.etapes.push(Etape {
                    t,
                    machine,
                    commande: Some(commande),
                    cwd,
                    code: bloc.first().map(|&c| i32::from(c % 4)),
                    couleurs: if options & 128 != 0 {
                        sortie
                            .split('\n')
                            .map(|l| {
                                l.chars()
                                    .enumerate()
                                    .map(|(k, _)| Style {
                                        couleur: match k % 3 {
                                            0 => None,
                                            1 => Some(Couleur::Palette((k * 37) as u8)),
                                            _ => Some(Couleur::Directe(k as u8, 0x80, 0xff)),
                                        },
                                        gras: k % 4 == 0,
                                    })
                                    .collect()
                            })
                            .collect()
                    } else {
                        Vec::new()
                    },
                    plein_ecran: bloc.get(1).is_some_and(|x| x % 2 == 1),
                    sortie: sortie.split('\n').map(str::to_owned).collect(),
                    repere: None,
                    collage: false,
                    retiree_secret: secret,
                });
            }
        }
    }
    // Le bandeau reprend un morceau de l'entrée : son texte, borné et
    // filtré comme le fait la page, finit dans le texte de remplacement de
    // l'image, où il ne doit rien injecter.
    let bandeau = if options & 4 == 0 {
        Bandeau::Aucun
    } else {
        let texte: String = sessions
            .last()
            .map(|s| s.resume.alias.as_str())
            .unwrap_or("")
            .chars()
            .filter(|&c| !avash::journal::doc::bandeau::interdit(c))
            .take(avash::journal::doc::bandeau::TEXTE_LIBRE_MAX)
            .collect();
        if texte.trim().is_empty() {
            Bandeau::Aucun
        } else {
            Bandeau::Texte(texte)
        }
    };
    for profil in [Profil::Procedure, Profil::CompteRendu, Profil::Audit] {
        let o = Options {
            profil,
            langue: if options & 1 == 0 { Langue::Fr } else { Langue::En },
            reutilisable: options & 2 != 0,
            bandeau: bandeau.clone(),
            titre: String::new(),
            auteur: "auteur".into(),
            // Les options de la fenêtre : nettoyage,
            // sorties entières, mots de passe en clair (procédure seulement,
            // refusés ailleurs).
            reglage: Reglage {
                nettoyer: options & 16 != 0,
                sorties_completes: options & 32 != 0,
                garder_secrets: options & 64 != 0 && profil == Profil::Procedure,
                couleurs: options & 128 != 0,
            },
        };
        let d = rendre(&sessions, &o).expect("un bandeau valide et une session au moins");
        verifier(&d.md);
    }
});
