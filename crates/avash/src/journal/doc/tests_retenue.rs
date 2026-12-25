// La retenue des frappes (`journal::retenue`) éprouvée sur les sessions
// enregistrées de `rejeux/` : ce que bash, zsh, fish, PowerShell, cmd et tmux
// écrivent vraiment, avec un mot de passe tapé dans chacune. Chaque session
// est écrite comme le fait l'onglet (frappes retenues, plages du détecteur
// retirées, texte libéré une fois jugé), puis relue.

use super::modele::{plages_recalculees, SessionEtapes};
use super::tests_rejeux::{evenements, session_de};
use crate::journal::retenue::{rassembler, Retenue, REMPLISSAGE};
use crate::journal::secrets_terminal::{DetecteurSecrets, PlageSecrete};
use crate::journal::Evenement;

/// Chaque session enregistrée et les mots de passe qui y sont tapés.
const SESSIONS: [(&str, &[&str]); 17] = [
    ("bash", &["Temoin-Mdp-71"]),
    ("bash133", &["Temoin-Mdp-71"]),
    ("zsh", &["Temoin-Mdp-71"]),
    ("fish", &["Temoin-Mdp-71"]),
    ("avance-bash", &["Sudo-Temoin-42"]),
    ("avance-bash-nu", &["Sudo-Temoin-42"]),
    ("avance-bash-fin", &["Sudo-Temoin-42"]),
    ("avance-zsh", &["Sudo-Temoin-42"]),
    ("avance-fish", &["Sudo-Temoin-42"]),
    ("corpus-bash", &["Sudo-Temoin-42"]),
    ("corpus-zsh", &["Sudo-Temoin-42"]),
    ("corpus-fish", &["Sudo-Temoin-42"]),
    ("corpus-pwsh", &["Saisie-Temoin-73", "Code-Inconnu-64"]),
    ("corpus-cmd", &["Saisie-Temoin-73"]),
    ("corpus-tmux", &["Code-Temoin-58"]),
    ("corpus-fish-inconnue", &["Cle-Temoin-37"]),
    ("corpus-less", &[]),
];

fn secret(t: u64, p: PlageSecrete, removed: bool, not_shown: bool) -> Evenement {
    Evenement::Secret {
        t,
        from_seq: p.from_seq,
        from_byte: p.from_byte,
        to_byte: p.to_byte,
        origin: p.origine,
        removed,
        not_shown,
    }
}

/// Applique les plages que le détecteur vient de rendre, puis libère ce qu'il
/// a jugé (tout, à la fermeture) : ce que fait l'onglet sous son verrou.
fn juger(
    d: &DetecteurSecrets,
    r: &mut Retenue,
    ecrits: &mut Vec<Evenement>,
    t: u64,
    plages: Vec<PlageSecrete>,
    fin: bool,
) {
    for p in plages {
        let retrait = r.retirer(&p);
        ecrits.push(secret(t, p, retrait.retiree, retrait.non_montree));
    }
    if fin {
        ecrits.extend(r.fin().into_iter().map(|p| secret(t, p, true, true)));
    }
    let indecis = if fin { None } else { d.premier_indecis() };
    ecrits.extend(r.liberer(indecis));
}

/// Les événements que le journal écrirait pour cette session, dans l'ordre.
fn ecrire(session: &[Evenement]) -> Vec<Evenement> {
    let mut d = DetecteurSecrets::new();
    let mut r = Retenue::new();
    let mut ecrits = Vec::new();
    let mut seq = 0u64;
    for e in session {
        match e {
            Evenement::In { t, data, paste } => {
                ecrits.push(Evenement::InHeld {
                    t: *t,
                    len: data.len() as u64,
                    paste: *paste,
                });
                r.retenir(seq, data);
                let plages = d.entree(seq, data);
                seq += 1;
                juger(&d, &mut r, &mut ecrits, *t, plages, false);
            }
            Evenement::Out { t, data } => {
                ecrits.push(e.clone());
                let non_montrees = r.sortie(data);
                ecrits.extend(non_montrees.into_iter().map(|p| secret(*t, p, true, true)));
                let plages = d.sortie(data);
                juger(&d, &mut r, &mut ecrits, *t, plages, false);
            }
            autre => ecrits.push(autre.clone()),
        }
    }
    let plages = d.fin();
    juger(&d, &mut r, &mut ecrits, 0, plages, true);
    assert_eq!(r.octets(), 0, "tout part à la fermeture");
    ecrits
}

/// Le clair que le fichier porterait pour ces événements : une ligne JSON
/// chacun. Un fichier ne fait que grandir : ce qui n'est pas dans le tout
/// n'a été écrit à aucun moment.
fn clair(evenements: &[Evenement]) -> String {
    let mut s = String::new();
    for e in evenements {
        s.push_str(&serde_json::to_string(e).expect("json"));
        s.push('\n');
    }
    s
}

/// Le texte des frappes écrites, mis bout à bout dans l'ordre d'écriture :
/// celui des `in` d'un journal d'avant la retenue, celui des `in_text`
/// depuis. Les sessions sont enregistrées une frappe par événement : un mot
/// de passe ne s'y lit qu'une fois les textes recollés.
fn texte_des_frappes(evenements: &[Evenement]) -> String {
    evenements
        .iter()
        .filter_map(|e| match e {
            Evenement::In { data, .. } | Evenement::InText { data, .. } => Some(data.as_str()),
            _ => None,
        })
        .collect()
}

/// Ce que l'écran a montré, et ce que l'interface en a relevé (`cmd`) : un
/// secret que le serveur affiche y reste, la retenue ne porte que sur les
/// frappes.
fn texte_affiche(evenements: &[Evenement]) -> String {
    evenements
        .iter()
        .filter_map(|e| match e {
            Evenement::Out { data, .. } => Some(data.as_str()),
            Evenement::Cmd { line, .. } => Some(line.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Les morceaux d'un mot de passe qu'on ne veut pas plus lire que lui : ses
/// deux moitiés, et lui-même.
fn morceaux(secret: &str) -> [&str; 3] {
    let (a, b) = secret.split_at(secret.len() / 2);
    [secret, a, b]
}

/// Aucune session enregistrée n'écrit le mot de passe qu'on y tape : ni
/// entier ni par moitié dans le texte des frappes, et nulle part dans le
/// clair du fichier quand le serveur ne l'a pas lui-même affiché. Le même
/// contrôle, appliqué aux frappes telles que le journal les écrivait avant la
/// retenue, trouve chaque mot de passe : il échoue sur l'ancien comportement.
#[test]
fn aucune_session_enregistree_n_ecrit_le_mot_de_passe_tape() {
    for (nom, secrets) in SESSIONS {
        let session = evenements(nom);
        let ecrits = ecrire(&session);
        let frappes = texte_des_frappes(&ecrits);
        let tout = clair(&ecrits);
        let affiche = texte_affiche(&session);
        for secret in secrets {
            for m in morceaux(secret) {
                assert!(!frappes.contains(m), "{nom} : {m} écrit avec les frappes");
                if !affiche.contains(m) {
                    assert!(!tout.contains(m), "{nom} : {m} écrit");
                }
            }
            // Contrôle négatif : écrites sans retenue, les frappes le portent.
            assert!(
                texte_des_frappes(&session).contains(secret),
                "{nom} : le contrôle ne verrait pas {secret} dans un journal d'avant"
            );
        }
        // Chaque plage a été retirée avant que ses frappes ne partent : le
        // détecteur n'en rend aucune sur des frappes déjà libérées.
        for e in &ecrits {
            if let Evenement::Secret { removed, .. } = e {
                assert!(*removed, "{nom} : {e:?}");
            }
        }
        assert!(
            !ecrits.iter().any(|e| matches!(e, Evenement::In { .. })),
            "{nom} : des frappes écrites sans retenue"
        );
    }
}

/// Les frappes d'origine, les octets des plages `removed` remplacés par le
/// remplissage : calculé ici sans la retenue, sur tous les `in` mis bout à
/// bout.
fn frappes_attendues(session: &[Evenement], ecrits: &[Evenement]) -> Vec<String> {
    let mut frappes: Vec<Vec<u8>> = session
        .iter()
        .filter_map(|e| match e {
            Evenement::In { data, .. } => Some(data.clone().into_bytes()),
            _ => None,
        })
        .collect();
    for e in ecrits {
        let Evenement::Secret {
            from_seq,
            from_byte,
            to_byte,
            ..
        } = e
        else {
            continue;
        };
        let mut position = 0u64;
        for f in frappes.iter_mut().skip(usize::try_from(*from_seq).unwrap()) {
            for octet in f.iter_mut() {
                if (*from_byte..*to_byte).contains(&position) {
                    *octet = REMPLISSAGE;
                }
                position += 1;
            }
        }
    }
    frappes
        .into_iter()
        .map(|f| String::from_utf8(f).expect("le remplissage garde un texte valide"))
        .collect()
}

/// Relue, chaque session rend ses événements à leur place : la sortie, les
/// commandes et les codes tels quels, dans le même ordre, et les frappes au
/// même rang, de la même longueur, la saisie secrète en moins. Rien de ce qui
/// n'est pas une plage du détecteur n'est perdu.
#[test]
fn relue_chaque_session_garde_tout_sauf_la_saisie_secrete() {
    for (nom, _) in SESSIONS {
        let session = evenements(nom);
        let ecrits = ecrire(&session);
        let attendues = frappes_attendues(&session, &ecrits);
        let mut relus = ecrits;
        rassembler(&mut relus);
        relus.retain(|e| !matches!(e, Evenement::Secret { .. }));
        assert_eq!(relus.len(), session.len(), "{nom}");
        let mut rang = 0;
        for (relu, origine) in relus.iter().zip(&session) {
            match (relu, origine) {
                (
                    Evenement::In { t, data, paste },
                    Evenement::In {
                        t: t0,
                        data: d0,
                        paste: p0,
                    },
                ) => {
                    assert_eq!((t, paste), (t0, p0), "{nom}, frappe {rang}");
                    assert_eq!(data.len(), d0.len(), "{nom}, frappe {rang}");
                    assert_eq!(data, &attendues[rang], "{nom}, frappe {rang}");
                    rang += 1;
                }
                _ => assert_eq!(relu, origine, "{nom}"),
            }
        }
        assert_eq!(rang, attendues.len(), "{nom}");
    }
}

/// Le rejeu du détecteur sur une session relue, remplissage compris,
/// retrouve les plages que le journal a notées : la numérotation et les
/// décalages n'ont pas bougé.
#[test]
fn le_rejeu_d_une_session_relue_retrouve_les_plages_notees() {
    for (nom, _) in SESSIONS {
        let session = evenements(nom);
        let mut attendues = plages_recalculees(&session);
        attendues.sort_by_key(|p| (p.from_seq, p.from_byte, p.to_byte));
        let mut journal = ecrire(&session);
        rassembler(&mut journal);
        let mut ecrites: Vec<PlageSecrete> = journal
            .iter()
            .filter_map(|e| match e {
                Evenement::Secret {
                    from_seq,
                    from_byte,
                    to_byte,
                    origin,
                    ..
                } => Some(PlageSecrete {
                    from_seq: *from_seq,
                    from_byte: *from_byte,
                    to_byte: *to_byte,
                    origine: *origin,
                }),
                _ => None,
            })
            .collect();
        // Un `secret` noté une seconde fois (`not_shown`) désigne la même plage.
        ecrites.sort_by_key(|p| (p.from_seq, p.from_byte, p.to_byte));
        ecrites.dedup();
        assert_eq!(ecrites, attendues, "{nom}");
        for p in plages_recalculees(&journal) {
            assert!(
                ecrites.iter().any(|n| n.from_seq == p.from_seq
                    && n.from_byte <= p.from_byte
                    && p.to_byte <= n.to_byte),
                "{nom} : {p:?} hors des plages notées {ecrites:?}"
            );
        }
    }
}

/// Les documents d'une session aux saisies retirées : aucune saisie ne porte
/// de texte, chacune dit sa longueur, et les commandes gardées sont celles
/// que gardait le même journal écrit avec le texte marqué.
///
/// C'est le jugement fait à l'écriture qui le permet (`saisie_montree`,
/// `not_shown`) : sans lui, chaque saisie retirée serait un secret au texte
/// inconnu, et la commande tapée après chaque mot de passe partirait des
/// documents. Seule exception dans ces sessions : la saisie que l'écran a
/// affichée.
#[test]
fn les_documents_d_une_session_relue_n_ont_plus_le_texte_des_saisies() {
    for (nom, secrets) in SESSIONS {
        let session = evenements(nom);
        let avant = session_de(session.clone());
        let mut relus = ecrire(&session);
        rassembler(&mut relus);
        let apres = session_de(relus);
        assert_eq!(
            apres.saisies_secretes.len(),
            avant.saisies_secretes.len(),
            "{nom}"
        );
        for (s, s0) in apres.saisies_secretes.iter().zip(&avant.saisies_secretes) {
            assert!(s.texte.is_empty(), "{nom} : {s:?}");
            assert_eq!(s.retires, Some(s0.texte.len() as u64), "{nom}");
            assert_eq!(s0.retires, None, "{nom}");
        }
        for secret in secrets {
            assert!(
                avant
                    .saisies_secretes
                    .iter()
                    .any(|s| s.texte.contains(secret)),
                "{nom} : {secret} absent des saisies d'un journal d'avant"
            );
        }
        let gardees = |s: &SessionEtapes| -> Vec<String> {
            s.etapes
                .iter()
                .filter(|e| !e.retiree_secret)
                .filter_map(|e| e.commande.clone())
                .collect()
        };
        let (g_avant, g_apres) = (gardees(&avant), gardees(&apres));
        assert_eq!(avant.etapes.len(), apres.etapes.len(), "{nom}");
        for c in &g_apres {
            assert!(g_avant.contains(c), "{nom} : {c} gardée seulement après");
        }
        let perdues: Vec<&str> = g_avant
            .iter()
            .filter(|c| !g_apres.contains(c))
            .map(String::as_str)
            .collect();
        // Sous cmd.exe, `set /p x=Password:` affiche la saisie : rien ne la
        // dit non montrée, et la commande tapée après elle part.
        let attendues: &[&str] = if nom == "corpus-cmd" {
            &["echo fin"]
        } else {
            &[]
        };
        assert_eq!(perdues, attendues, "{nom}");
    }
}
