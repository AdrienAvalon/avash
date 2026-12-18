// Format `.avj` : écriture, relecture, et les trois états d'une session
// (intacte, tronquée, altérée).

use super::format::TAILLE_ENTETE;
use super::*;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Un répertoire temporaire propre à chaque test, effacé à la fin.
struct Bac(PathBuf);

impl Bac {
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Bac {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn bac() -> Bac {
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, SeqCst);
    let d = std::env::temp_dir().join(format!("avash-avj-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("répertoire temporaire");
    Bac(d)
}

/// Le 28 novembre 2030 à 14:30:12 UTC.
fn ouverture() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_899_729_012)
}

/// Un écrivain qui accepte `quota` octets (partagé, ajustable) puis renvoie
/// ENOSPC, en gardant ce qu'il a laissé passer : un disque qui se remplit puis
/// se libère, sans dépendre de `/dev/full` (absent sous Windows). Avec un quota
/// illimité, c'est un simple tampon en mémoire.
#[derive(Clone)]
struct Disque {
    quota: Arc<AtomicUsize>,
    ecrit: Arc<Mutex<Vec<u8>>>,
}

impl Disque {
    fn illimite() -> Self {
        Self {
            quota: Arc::new(AtomicUsize::new(usize::MAX)),
            ecrit: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn octets(&self) -> Vec<u8> {
        self.ecrit.lock().unwrap().clone()
    }
}

impl Write for Disque {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let q = self.quota.load(SeqCst);
        if q == 0 {
            return Err(std::io::Error::other("No space left on device"));
        }
        let n = buf.len().min(q);
        self.ecrit.lock().unwrap().extend_from_slice(&buf[..n]);
        self.quota.store(q - n, SeqCst);
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn out(t: u64, data: &str) -> Evenement {
    Evenement::Out {
        t,
        data: data.into(),
    }
}

/// Sept événements de types variés, répartis en trois lots.
fn trois_lots() -> Vec<Vec<Evenement>> {
    vec![
        vec![
            Evenement::Meta {
                ts: "2030-03-14T14:30:12Z".into(),
                protocol: "ssh".into(),
                host: "srv.example".into(),
                port: 22,
                user: Some("root".into()),
                alias: "prod".into(),
                host_key: Some("SHA256:abc".into()),
                app_version: "0.0.0".into(),
                tz_offset_min: 0,
            },
            out(1, "bonjour \u{1b}[1mgras\u{1b}[0m\r\n\"guillemets\"\n"),
            Evenement::In {
                t: 2,
                data: "ls -l\r".into(),
                paste: false,
            },
        ],
        vec![
            Evenement::Resize {
                t: 3,
                cols: 120,
                rows: 40,
            },
            Evenement::Cmd {
                t: 4,
                line: "ls -l".into(),
                cwd: Some("/root".into()),
            },
        ],
        vec![
            Evenement::Exit { t: 5, code: 0 },
            Evenement::Secret {
                t: 6,
                from_seq: 2,
                from_byte: 0,
                to_byte: 5,
                origin: OrigineSecret::NoEcho,
                removed: false,
                not_shown: false,
            },
        ],
    ]
}

/// Écrit une session lot par lot sur un disque en mémoire, la clôt, et rend
/// ses octets avec la clé qui la relit.
fn session(lots: &[Vec<Evenement>]) -> (Vec<u8>, CleMaitresse) {
    let cle = CleMaitresse::aleatoire();
    let disque = Disque::illimite();
    let mut e = Ecrivain::creer(
        Path::new("/nulle-part"),
        &cle,
        ouverture(),
        Box::new(disque.clone()),
    )
    .unwrap();
    for lot in lots {
        for ev in lot {
            e.noter(ev.clone());
        }
        e.vider().unwrap();
    }
    e.clore("closed").unwrap();
    (disque.octets(), cle)
}

/// Les intervalles d'octets de chaque lot (longueur comprise), après l'en-tête.
fn lots(octets: &[u8]) -> Vec<std::ops::Range<usize>> {
    let mut debut = TAILLE_ENTETE;
    let mut v = Vec::new();
    while debut + 4 <= octets.len() {
        let n = u32::from_le_bytes(octets[debut..debut + 4].try_into().unwrap()) as usize;
        let fin = (debut + 4 + n).min(octets.len());
        v.push(debut..fin);
        debut = fin;
    }
    v
}

/// L'identifiant de session que porte l'en-tête, en hexadécimal.
fn id_de_l_entete(octets: &[u8]) -> String {
    data_encoding::HEXLOWER.encode(&octets[78..94])
}

/// Relit des octets sous le nom qu'un écrivain leur aurait donné, dérivé de
/// l'identifiant de session de l'en-tête (même modifié : ce sont alors les
/// données associées de l'en-tête qui doivent le voir, pas le nom).
fn relire_octets(octets: &[u8], cles: &[CleMaitresse]) -> anyhow::Result<Relecture> {
    let nom = if octets.len() >= TAILLE_ENTETE {
        format!("20300314-143012-{}.avj", id_de_l_entete(octets))
    } else {
        "20300314-143012-court.avj".to_owned()
    };
    relire_sous(octets, &nom, cles)
}

fn relire_sous(octets: &[u8], nom: &str, cles: &[CleMaitresse]) -> anyhow::Result<Relecture> {
    let d = bac();
    let chemin = d.path().join(nom);
    std::fs::write(&chemin, octets).unwrap();
    relire(&chemin, cles)
}

fn tous(lots: &[Vec<Evenement>]) -> Vec<Evenement> {
    lots.iter().flatten().cloned().collect()
}

#[test]
fn un_journal_ecrit_se_relit_a_l_identique() {
    let lots_ecrits = trois_lots();
    let (octets, cle) = session(&lots_ecrits);
    // Trois lots d'événements, puis le lot de l'événement `end`.
    assert_eq!(lots(&octets).len(), 4);
    let r = relire_octets(&octets, &[CleMaitresse::aleatoire(), cle]).unwrap();
    assert_eq!(r.etat, Etat::Intacte);
    let attendus = tous(&lots_ecrits);
    assert_eq!(attendus.len(), 7);
    assert_eq!(&r.evenements[..7], &attendus[..]);
    match &r.evenements[7] {
        Evenement::End {
            reason,
            events,
            chain,
            ..
        } => {
            assert_eq!(reason, "closed");
            assert_eq!(*events, 7);
            assert_eq!(chain.len(), 64);
        }
        autre => panic!("dernier événement inattendu : {autre:?}"),
    }
    assert_eq!(r.evenements.len(), 8);
    assert_eq!(r.dernier_sceau.seq, 4);
}

#[test]
fn le_json_des_evenements_est_en_anglais_et_etiquete_par_k() {
    let ligne = serde_json::to_string(&Evenement::In {
        t: 7,
        data: "a".into(),
        paste: true,
    })
    .unwrap();
    assert_eq!(ligne, r#"{"k":"in","t":7,"data":"a","paste":true}"#);
    let ligne = serde_json::to_string(&Evenement::Secret {
        t: 1,
        from_seq: 2,
        from_byte: 3,
        to_byte: 4,
        origin: OrigineSecret::Injected,
        removed: false,
        not_shown: false,
    })
    .unwrap();
    assert!(ligne.contains(r#""k":"secret""#), "{ligne}");
    assert!(ligne.contains(r#""origin":"injected""#), "{ligne}");
    // Un `secret` qui ne fait que marquer s'écrit comme avant la retenue des
    // frappes, sans `removed`.
    assert!(!ligne.contains("removed"), "{ligne}");
}

/// Les événements de la retenue des frappes : `in_held`, `in_text`, et le
/// `secret` qui dit sa saisie retirée. Un `secret` d'un journal d'avant, sans
/// `removed`, se lit comme une marque.
#[test]
fn le_json_des_frappes_retenues_et_la_lecture_d_un_secret_d_avant() {
    let ligne = serde_json::to_string(&Evenement::InHeld {
        t: 7,
        len: 3,
        paste: false,
    })
    .unwrap();
    assert_eq!(ligne, r#"{"k":"in_held","t":7,"len":3,"paste":false}"#);
    let ligne = serde_json::to_string(&Evenement::InText {
        seq: 2,
        data: "ls\r".into(),
    })
    .unwrap();
    assert_eq!(ligne, r#"{"k":"in_text","seq":2,"data":"ls\r"}"#);
    let retire = Evenement::Secret {
        t: 1,
        from_seq: 2,
        from_byte: 0,
        to_byte: 7,
        origin: OrigineSecret::Prompt,
        removed: true,
        not_shown: false,
    };
    let ligne = serde_json::to_string(&retire).unwrap();
    assert_eq!(
        ligne,
        r#"{"k":"secret","t":1,"from_seq":2,"from_byte":0,"to_byte":7,"origin":"prompt","removed":true}"#
    );
    assert_eq!(serde_json::from_str::<Evenement>(&ligne).unwrap(), retire);
    let non_montre = Evenement::Secret {
        t: 1,
        from_seq: 2,
        from_byte: 0,
        to_byte: 7,
        origin: OrigineSecret::Prompt,
        removed: true,
        not_shown: true,
    };
    let ligne = serde_json::to_string(&non_montre).unwrap();
    assert!(
        ligne.ends_with(r#""origin":"prompt","removed":true,"not_shown":true}"#),
        "{ligne}"
    );
    assert_eq!(
        serde_json::from_str::<Evenement>(&ligne).unwrap(),
        non_montre
    );
    let d_avant: Evenement = serde_json::from_str(
        r#"{"k":"secret","t":1,"from_seq":2,"from_byte":0,"to_byte":7,"origin":"no_echo"}"#,
    )
    .unwrap();
    assert_eq!(
        d_avant,
        Evenement::Secret {
            t: 1,
            from_seq: 2,
            from_byte: 0,
            to_byte: 7,
            origin: OrigineSecret::NoEcho,
            removed: false,
            not_shown: false,
        }
    );
}

/// Une session s'écrit en version 2 (frappes retenues), un index en version 1
/// (rien n'y a changé) : une version d'Avash qui ne connaît que la 1 relit
/// encore sa chaîne d'index et refuse les sessions nouvelles par leur
/// version, sans buter sur un événement inconnu.
#[test]
fn une_session_s_ecrit_en_version_2_et_un_index_en_version_1() {
    let (octets, _) = session(&trois_lots());
    assert_eq!(octets[4..6], [2, 0]);
    let d = bac();
    let cle = CleMaitresse::aleatoire();
    let chemin = d.path().join("index.avj");
    drop(Ecrivain::creer_index(&chemin, &cle).unwrap());
    let index = std::fs::read(&chemin).unwrap();
    assert_eq!(index[4..6], [1, 0]);
}

/// Une session écrite en version 1, avant la retenue des frappes, se relit
/// comme avant : intacte, ses frappes dans des `in` entiers. Le fichier est
/// la graine `trois-lots-intact` de la cible de fuzzing `journal_relire`
/// (son premier octet choisit le mode de la cible), écrite sous la clé fixe
/// de cette cible.
#[test]
fn une_session_en_version_1_se_relit_comme_avant() {
    let graine = include_bytes!("../../../../fuzz/seeds/journal_relire/trois-lots-intact");
    let octets = &graine[1..];
    assert_eq!(octets[4..6], [1, 0], "la graine est en version 1");
    let cle = CleMaitresse::nouvelle(*b"avashfuz", [0x5a; 32]);
    let r = relire_octets(octets, std::slice::from_ref(&cle)).unwrap();
    assert_eq!(r.etat, Etat::Intacte);
    assert!(
        r.evenements
            .iter()
            .any(|e| matches!(e, Evenement::In { data, .. } if !data.is_empty())),
        "{:?}",
        r.evenements
    );
    // La lecture brute et la relecture disent la même chose : rien à
    // rassembler dans un journal d'avant.
    let d = bac();
    let chemin = d
        .path()
        .join(format!("20300314-143012-{}.avj", id_de_l_entete(octets)));
    std::fs::write(&chemin, octets).unwrap();
    let brut = relire_brut(&chemin, std::slice::from_ref(&cle)).unwrap();
    assert_eq!(brut.evenements, r.evenements);
}

/// Un fichier écrit avec des frappes retenues se relit en `in` ordinaires, à
/// leur place, le compte de `end` portant sur ce qui est écrit.
#[test]
fn un_journal_aux_frappes_retenues_se_relit_en_in_a_leur_place() {
    let cle = CleMaitresse::nouvelle(*b"retenues", [7; 32]);
    let disque = Disque::illimite();
    let mut e = Ecrivain::creer(
        Path::new("/journal"),
        &cle,
        ouverture(),
        Box::new(disque.clone()),
    )
    .unwrap();
    let ecrits = [
        out(1, "Password: "),
        Evenement::InHeld {
            t: 2,
            len: 8,
            paste: false,
        },
        out(3, "\r\n$ "),
        Evenement::Secret {
            t: 4,
            from_seq: 0,
            from_byte: 0,
            to_byte: 7,
            origin: OrigineSecret::Prompt,
            removed: true,
            not_shown: false,
        },
        Evenement::InText {
            seq: 0,
            data: "*******\r".into(),
        },
    ];
    for ev in &ecrits {
        e.noter(ev.clone());
    }
    e.clore("closed").unwrap();
    let r = relire_octets(&disque.octets(), std::slice::from_ref(&cle)).unwrap();
    assert_eq!(r.etat, Etat::Intacte);
    assert_eq!(
        r.evenements[..4],
        [
            out(1, "Password: "),
            Evenement::In {
                t: 2,
                data: "*******\r".into(),
                paste: false,
            },
            out(3, "\r\n$ "),
            ecrits[3].clone(),
        ]
    );
    assert!(matches!(
        r.evenements.last(),
        Some(Evenement::End { events: 5, .. })
    ));
    assert_eq!(r.evenements.len(), 5);
}

#[test]
fn un_octet_modifie_rend_la_session_alteree() {
    let (mut octets, cle) = session(&trois_lots());
    let l = lots(&octets)[1].clone();
    octets[l.start + 4 + (l.len() - 4) / 2] ^= 0x10;
    let r = relire_octets(&octets, &[cle]).unwrap();
    assert!(matches!(r.etat, Etat::Alteree(_)), "{:?}", r.etat);
    // Ce qui précède l'altération reste lisible.
    assert_eq!(r.evenements, trois_lots()[0]);
}

#[test]
fn deux_lots_inverses_rendent_la_session_alteree() {
    let (octets, cle) = session(&trois_lots());
    let l = lots(&octets);
    let mut v = octets[..l[1].start].to_vec();
    v.extend_from_slice(&octets[l[2].clone()]);
    v.extend_from_slice(&octets[l[1].clone()]);
    v.extend_from_slice(&octets[l[3].clone()]);
    let r = relire_octets(&v, &[cle]).unwrap();
    assert!(matches!(r.etat, Etat::Alteree(_)), "{:?}", r.etat);
}

#[test]
fn un_lot_duplique_rend_la_session_alteree() {
    let (octets, cle) = session(&trois_lots());
    let l = lots(&octets);
    let mut v = octets[..l[2].start].to_vec();
    v.extend_from_slice(&octets[l[1].clone()]);
    v.extend_from_slice(&octets[l[2].start..]);
    let r = relire_octets(&v, &[cle]).unwrap();
    assert!(matches!(r.etat, Etat::Alteree(_)), "{:?}", r.etat);
}

#[test]
fn un_lot_retire_au_milieu_rend_la_session_alteree() {
    let (octets, cle) = session(&trois_lots());
    let l = lots(&octets);
    let mut v = octets[..l[1].start].to_vec();
    v.extend_from_slice(&octets[l[2].start..]);
    let r = relire_octets(&v, &[cle]).unwrap();
    assert!(matches!(r.etat, Etat::Alteree(_)), "{:?}", r.etat);
}

#[test]
fn un_lot_ajoute_apres_la_fin_rend_la_session_alteree() {
    let (octets, cle) = session(&trois_lots());
    let l = lots(&octets);
    let mut v = octets.clone();
    v.extend_from_slice(&octets[l[3].clone()]);
    let r = relire_octets(&v, &[cle]).unwrap();
    assert!(matches!(r.etat, Etat::Alteree(_)), "{:?}", r.etat);
}

#[test]
fn sans_evenement_end_la_session_est_tronquee_et_se_lit_jusqu_au_dernier_lot() {
    let lots_ecrits = trois_lots();
    let (octets, cle) = session(&lots_ecrits);
    let l = lots(&octets);
    let deux_premiers = tous(&lots_ecrits[..2]);

    // Coupé net après le 2e lot : une coupure de courant entre deux vidages.
    let r = relire_octets(&octets[..l[1].end], std::slice::from_ref(&cle)).unwrap();
    assert_eq!(r.etat, Etat::Tronquee);
    assert_eq!(r.evenements, deux_premiers);
    assert_eq!(r.dernier_sceau.seq, 2);

    // Coupé au milieu du 3e lot : un vidage interrompu.
    let milieu = l[2].start + l[2].len() / 2;
    let r = relire_octets(&octets[..milieu], std::slice::from_ref(&cle)).unwrap();
    assert_eq!(r.etat, Etat::Tronquee);
    assert_eq!(r.evenements, deux_premiers);

    // Coupé dans les quatre octets de longueur du 3e lot.
    let r = relire_octets(&octets[..l[2].start + 2], &[cle]).unwrap();
    assert_eq!(r.etat, Etat::Tronquee);
    assert_eq!(r.evenements, deux_premiers);
}

#[test]
fn une_mauvaise_cle_rend_une_erreur_explicite() {
    let (octets, cle) = session(&trois_lots());
    let id = data_encoding::HEXLOWER.encode(&cle.id);
    let erreur = relire_octets(&octets, &[CleMaitresse::aleatoire()]).unwrap_err();
    assert!(format!("{erreur:#}").contains(&id), "{erreur:#}");
}

#[test]
fn une_cle_du_bon_identifiant_mais_fausse_rend_la_session_alteree() {
    let (octets, cle) = session(&trois_lots());
    let fausse = CleMaitresse::nouvelle(cle.id, [7; 32]);
    let r = relire_octets(&octets, &[fausse]).unwrap();
    assert!(matches!(r.etat, Etat::Alteree(_)), "{:?}", r.etat);
    assert_eq!(r.evenements, Vec::<Evenement>::new());
}

/// L'identifiant de session de l'en-tête, authentifié, est comparé à celui du
/// nom : la session Y copiée sous le nom de X ne se relit pas intacte.
#[test]
fn un_fichier_renomme_en_une_autre_session_est_altere() {
    let (x, _) = session(&trois_lots());
    let (y, cle) = session(&trois_lots()[..1]);
    let nom_x = format!("20300314-143012-{}.avj", id_de_l_entete(&x));
    let r = relire_sous(&y, &nom_x, std::slice::from_ref(&cle)).unwrap();
    assert!(matches!(r.etat, Etat::Alteree(_)), "{:?}", r.etat);
    assert_eq!(r.evenements, Vec::<Evenement>::new());
    assert_eq!(r.id, id_de_l_entete(&y));

    // Un nom sans identifiant ne dit pas de quelle session il s'agit.
    let r = relire_sous(&y, "session.avj", std::slice::from_ref(&cle)).unwrap();
    assert!(matches!(r.etat, Etat::Alteree(_)), "{:?}", r.etat);

    // Sous son propre nom, la même session se relit intacte.
    let r = relire_octets(&y, &[cle]).unwrap();
    assert_eq!(r.etat, Etat::Intacte);
    assert_eq!(r.id, id_de_l_entete(&y));
}

/// Un à trois octets ajoutés après `end` ne passent pas pour une longueur
/// coupée, donc une session tronquée.
#[test]
fn quelques_octets_apres_la_fin_rendent_la_session_alteree() {
    let (octets, cle) = session(&trois_lots());
    for n in 1..=5 {
        let mut v = octets.clone();
        v.extend(std::iter::repeat_n(0u8, n));
        let r = relire_octets(&v, std::slice::from_ref(&cle)).unwrap();
        assert!(
            matches!(r.etat, Etat::Alteree(_)),
            "{n} octets : {:?}",
            r.etat
        );
    }
}

/// Chaque champ de l'en-tête est couvert : par les données associées de
/// l'enveloppe (préfixe, identifiant de session, nonce d'enveloppe), ou par
/// une erreur explicite (version, identifiant de clé).
#[test]
fn un_en_tete_modifie_ne_se_relit_jamais_de_travers() {
    let (octets, cle) = session(&trois_lots());
    let modifie = |i: usize| {
        let mut v = octets.clone();
        v[i] ^= 0x01;
        relire_octets(&v, std::slice::from_ref(&cle))
    };
    let version = modifie(4).unwrap_err();
    assert!(format!("{version:#}").contains("version"), "{version:#}");
    let id_cle = modifie(6).unwrap_err();
    assert!(format!("{id_cle:#}").contains("absente"), "{id_cle:#}");
    for (champ, i) in [
        ("nonce d'enveloppe", 14),
        ("clé enveloppée", 30),
        ("préfixe de nonce", 75),
        ("identifiant de session", 80),
    ] {
        let r = modifie(i).unwrap();
        assert!(matches!(r.etat, Etat::Alteree(_)), "{champ} : {:?}", r.etat);
        assert_eq!(r.evenements, Vec::<Evenement>::new(), "{champ}");
    }
}

/// Après un renouvellement mal fait ou un import, deux clés du trousseau
/// peuvent porter le même identifiant : chacune est essayée.
#[test]
fn deux_cles_du_meme_identifiant_sont_essayees_toutes_les_deux() {
    let (octets, cle) = session(&trois_lots());
    let fausse = CleMaitresse::nouvelle(cle.id, [7; 32]);
    let r = relire_octets(&octets, &[fausse, cle]).unwrap();
    assert_eq!(r.etat, Etat::Intacte);
}

/// Les appelants découpent `in` et `out` à
/// 64 Kio ; l'écrivain refuse, sans paniquer, un événement de plus de 16 Mio
/// de JSON et le compte perdu.
#[test]
fn un_evenement_de_plus_de_16_mio_est_refuse_et_compte() {
    let cle = CleMaitresse::aleatoire();
    let disque = Disque::illimite();
    let mut e = Ecrivain::creer(
        Path::new("/nulle-part"),
        &cle,
        ouverture(),
        Box::new(disque.clone()),
    )
    .unwrap();
    e.noter(out(1, "avant"));
    e.noter(out(2, &"x".repeat(16 << 20)));
    assert_eq!(e.evenements_perdus(), 1);
    e.noter(out(3, "apres"));
    e.vider().unwrap();
    e.clore("closed").unwrap();
    let r = relire_octets(&disque.octets(), &[cle]).unwrap();
    assert_eq!(r.etat, Etat::Intacte);
    assert_eq!(r.evenements.len(), 4);
    assert_eq!(r.evenements[0], out(1, "avant"));
    assert_eq!(r.evenements[1], out(3, "apres"));
    assert!(
        matches!(&r.evenements[2], Evenement::Note { text, .. } if text == "1 events lost"),
        "{:?}",
        r.evenements[2]
    );
    for lot in lots(&disque.octets()) {
        assert!(
            lot.len() <= 4 + (1 << 20) + 16,
            "lot de {} octets",
            lot.len()
        );
    }
}

#[test]
fn un_fichier_qui_n_est_pas_un_journal_est_refuse() {
    let erreur = relire_octets(b"pas un journal du tout, mais assez long pour un en-tete .........................................", &[]).unwrap_err();
    assert!(format!("{erreur:#}").contains("AVJ1"), "{erreur:#}");
}

#[cfg(unix)]
#[test]
fn le_fichier_nait_en_0600_dans_un_repertoire_0700() {
    use std::os::unix::fs::PermissionsExt as _;
    let d = bac();
    let racine = d.path().join("journal");
    let cle = CleMaitresse::aleatoire();
    let mut e = Ecrivain::creer_fichier(&racine, &cle, ouverture()).unwrap();
    e.noter(out(1, "x"));
    e.vider().unwrap();
    let chemin = e.chemin().to_path_buf();
    let fin = e.clore("closed").unwrap();
    assert_eq!(fin.chemin, chemin);

    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(chemin.parent().unwrap(), racine.join("2030").join("03"));
    assert_eq!(mode(&racine), 0o700);
    assert_eq!(mode(&racine.join("2030")), 0o700);
    assert_eq!(mode(&racine.join("2030").join("03")), 0o700);
    assert_eq!(mode(&chemin), 0o600);

    let nom = chemin.file_name().unwrap().to_str().unwrap();
    let (prefixe, id) = nom
        .strip_suffix(".avj")
        .unwrap()
        .split_at("20300314-143012-".len());
    assert_eq!(prefixe, "20300314-143012-");
    assert_eq!(id.len(), 32);
    assert!(id
        .bytes()
        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));

    let r = relire(&chemin, &[cle]).unwrap();
    assert_eq!(r.etat, Etat::Intacte);
}

#[test]
fn deux_sessions_ouvertes_dans_la_meme_seconde_ont_deux_fichiers() {
    let d = bac();
    let cle = CleMaitresse::aleatoire();
    let a = Ecrivain::creer_fichier(d.path(), &cle, ouverture()).unwrap();
    let b = Ecrivain::creer_fichier(d.path(), &cle, ouverture()).unwrap();
    assert_ne!(a.chemin(), b.chemin());
    assert_ne!(a.id(), b.id());
}

#[test]
fn rien_du_contenu_ne_se_lit_en_clair_dans_le_fichier() {
    let mut lots_ecrits = trois_lots();
    lots_ecrits[1].push(Evenement::In {
        t: 9,
        data: "motdepasse-temoin-123\r".into(),
        paste: false,
    });
    let (octets, cle) = session(&lots_ecrits);
    let contient = |aiguille: &[u8]| octets.windows(aiguille.len()).any(|w| w == aiguille);
    assert!(!contient(b"motdepasse-temoin-123"));
    assert!(!contient(b"srv.example"));
    assert!(!contient(b"\"k\""));
    assert!(!contient(cle.octets()));
    let r = relire_octets(&octets, &[cle]).unwrap();
    assert_eq!(r.etat, Etat::Intacte);
}

#[test]
fn un_ecrivain_qui_refuse_apres_n_octets_compte_les_evenements_perdus() {
    let cle = CleMaitresse::aleatoire();
    let disque = Disque::illimite();
    let mut e = Ecrivain::creer(
        Path::new("/nulle-part"),
        &cle,
        ouverture(),
        Box::new(disque.clone()),
    )
    .unwrap();
    e.noter(out(1, "avant la panne"));
    e.vider().unwrap();

    // Le disque se remplit au milieu du lot suivant : une partie du lot est
    // passée, le reste attend.
    disque.quota.store(10, SeqCst);
    e.noter(out(2, "pendant la panne"));
    assert!(e.vider().is_err());
    assert_eq!(e.evenements_perdus(), 0);

    // La panne dure : les événements s'accumulent jusqu'au plafond, puis
    // sont jetés et comptés.
    for i in 0..10_003 {
        e.noter(out(3, &format!("en attente {i}")));
    }
    assert_eq!(e.evenements_perdus(), 3);
    assert!(e.vider().is_err());
    assert_eq!(e.evenements_perdus(), 3);

    // Le disque se libère : le lot interrompu se termine, puis ce qui
    // attendait part avec la note des pertes.
    disque.quota.store(usize::MAX, SeqCst);
    e.vider().unwrap();
    e.noter(out(4, "apres la panne"));
    e.vider().unwrap();
    let fin = e.clore("closed").unwrap();
    assert_eq!(fin.evenements_perdus, 3);

    let r = relire_octets(&disque.octets(), &[cle]).unwrap();
    assert_eq!(r.etat, Etat::Intacte);
    let n = r.evenements.len();
    assert_eq!(n, 2 + 10_000 + 1 + 1 + 1);
    assert_eq!(r.evenements[0], out(1, "avant la panne"));
    assert_eq!(r.evenements[1], out(2, "pendant la panne"));
    assert_eq!(r.evenements[2], out(3, "en attente 0"));
    assert!(
        matches!(&r.evenements[n - 3], Evenement::Note { text, .. } if text == "3 events lost"),
        "{:?}",
        r.evenements[n - 3]
    );
    assert_eq!(r.evenements[n - 2], out(4, "apres la panne"));
    assert!(matches!(r.evenements[n - 1], Evenement::End { .. }));
}

#[test]
fn un_disque_plein_a_la_cloture_laisse_une_session_tronquee_lisible() {
    let cle = CleMaitresse::aleatoire();
    let disque = Disque::illimite();
    let mut e = Ecrivain::creer(
        Path::new("/nulle-part"),
        &cle,
        ouverture(),
        Box::new(disque.clone()),
    )
    .unwrap();
    e.noter(out(1, "a"));
    e.vider().unwrap();
    disque.quota.store(7, SeqCst);
    e.noter(out(2, "b"));
    assert!(e.clore("closed").is_err());
    let r = relire_octets(&disque.octets(), &[cle]).unwrap();
    assert_eq!(r.etat, Etat::Tronquee);
    assert_eq!(r.evenements, vec![out(1, "a")]);
}

#[test]
fn le_sceau_suit_les_lots_reellement_ecrits() {
    let cle = CleMaitresse::aleatoire();
    let disque = Disque::illimite();
    let mut e = Ecrivain::creer(
        Path::new("/nulle-part"),
        &cle,
        ouverture(),
        Box::new(disque.clone()),
    )
    .unwrap();
    assert_eq!(
        e.sceau(),
        Sceau {
            seq: 0,
            chain: [0; 32]
        }
    );
    e.noter(out(1, "a"));
    e.vider().unwrap();
    let apres_un = e.sceau();
    assert_eq!(apres_un.seq, 1);
    assert_ne!(apres_un.chain, [0; 32]);
    // Un lot à moitié écrit n'est pas scellé : l'index ne doit pas promettre
    // ce que le disque n'a pas.
    disque.quota.store(3, SeqCst);
    e.noter(out(2, "b"));
    assert!(e.vider().is_err());
    assert_eq!(e.sceau(), apres_un);
    disque.quota.store(usize::MAX, SeqCst);
    e.vider().unwrap();
    assert_eq!(e.sceau().seq, 2);
    let fin = e.clore("closed").unwrap();
    let r = relire_octets(&disque.octets(), &[cle]).unwrap();
    assert_eq!(r.dernier_sceau, fin.sceau);
}

#[test]
fn un_lot_de_plus_d_un_mio_est_decoupe() {
    let cle = CleMaitresse::aleatoire();
    let disque = Disque::illimite();
    let mut e = Ecrivain::creer(
        Path::new("/nulle-part"),
        &cle,
        ouverture(),
        Box::new(disque.clone()),
    )
    .unwrap();
    let kio = "x".repeat(1024);
    for i in 0..3 * 1024 {
        e.noter(out(i, &kio));
    }
    e.vider().unwrap();
    e.clore("closed").unwrap();
    let octets = disque.octets();
    let l = lots(&octets);
    // Au moins trois lots d'événements, plus celui de `end`.
    assert!(l.len() >= 4, "{} lots", l.len());
    for lot in &l {
        // Longueur (4) + clair (au plus 1 Mio) + étiquette GCM (16).
        assert!(
            lot.len() <= 4 + (1 << 20) + 16,
            "lot de {} octets",
            lot.len()
        );
    }
    let r = relire_octets(&octets, &[cle]).unwrap();
    assert_eq!(r.etat, Etat::Intacte);
    assert_eq!(r.evenements.len(), 3 * 1024 + 1);
}

#[test]
fn millis_depuis_compte_en_millisecondes() {
    let debut = std::time::Instant::now()
        .checked_sub(Duration::from_millis(1500))
        .unwrap();
    let t = millis_depuis(debut);
    assert!((1500..60_000).contains(&t), "{t}");
}

/// L'en-tête d'une session neuve, l'entrée du
/// fichier dans son répertoire et celles des répertoires créés pour lui sont
/// synchronisés avant que l'appelant ne note `session_opened` dans l'index.
#[test]
fn la_creation_d_une_session_est_durable_dans_son_repertoire() {
    let d = bac();
    let cle = CleMaitresse::aleatoire();
    let e = Ecrivain::creer_fichier(d.path(), &cle, ouverture()).unwrap();
    let mois = e.chemin().parent().unwrap().to_owned();
    let annee = mois.parent().unwrap().to_owned();
    let vus = super::format::SYNCHRONISATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    for attendu in [e.chemin(), mois.as_path(), annee.as_path(), d.path()] {
        assert!(
            vus.iter().any(|p| p == attendu),
            "{} non synchronisé",
            attendu.display()
        );
    }
}

/// La fabrique de la cible de fuzzing `journal_relire` : un lot au clair
/// quelconque est chiffré et chaîné comme un vrai, donc se déchiffre, et
/// c'est le lecteur JSON Lines qui juge. Sans ce test, la fabrique ne serait
/// compilée que par cargo-fuzz (nightly).
#[test]
fn un_lot_brut_fabrique_pour_le_fuzzing_se_relit_par_le_lecteur_de_lots() {
    let cle = CleMaitresse::aleatoire();
    let disque = Disque::illimite();
    let mut e = Ecrivain::creer(
        Path::new("/nulle-part"),
        &cle,
        ouverture(),
        Box::new(disque.clone()),
    )
    .unwrap();
    e.ecrire_lot_brut(b"{\"k\":\"note\",\"t\":1,\"text\":\"a\"}\n")
        .unwrap();
    let r = relire_octets(&disque.octets(), std::slice::from_ref(&cle)).unwrap();
    assert_eq!(r.etat, Etat::Tronquee, "pas de end : tronquée");
    assert_eq!(r.evenements.len(), 1);
    // Un clair qui n'est pas du JSON passe l'authentification et la chaîne :
    // c'est bien le lecteur des événements qui le refuse.
    e.ecrire_lot_brut(b"pas du json\n").unwrap();
    let r = relire_octets(&disque.octets(), &[cle]).unwrap();
    assert_eq!(r.etat, Etat::Alteree("lot 1 : événement illisible".into()));
    assert_eq!(r.evenements.len(), 1);
}

/// La longueur d'un lot est en clair, non authentifiée : une longueur
/// démesurée devant un fichier creux (qui ne coûte rien sur le disque) ne
/// doit pas faire lire des gigaoctets avant l'authentification. Aucun
/// écrivain ne fait un lot plus gros qu'un événement de 16 Mio.
#[test]
fn une_longueur_de_lot_demesuree_est_alteree_sans_etre_lue() {
    let (octets, cle) = session(&trois_lots());
    let bornes = lots(&octets);
    let mut piege = octets[..bornes[0].end].to_vec();
    piege.extend_from_slice(&u32::MAX.to_le_bytes());
    let dossier = bac();
    let chemin = dossier
        .path()
        .join(format!("20300314-143012-{}.avj", id_de_l_entete(&octets)));
    std::fs::write(&chemin, &piege).unwrap();
    // 64 Mio de zéros, creux : la lecture d'avant les lisait tous.
    std::fs::OpenOptions::new()
        .write(true)
        .open(&chemin)
        .unwrap()
        .set_len(64 << 20)
        .unwrap();
    let relu = relire(&chemin, &[cle]).unwrap();
    assert!(
        matches!(&relu.etat, Etat::Alteree(m) if m.contains("longueur")),
        "{:?}",
        relu.etat
    );
    assert_eq!(relu.evenements, tous(&trois_lots()[..1]));
}
/// L'en-tête d'un `.avj` fait 94 octets, écrits dès l'ouverture, et le premier
/// lot le suit aussitôt : c'est le format des fichiers déjà sur le disque. Un
/// en-tête d'une autre taille s'écrirait et se relirait sans erreur par cette
/// version, et rendrait illisibles toutes les sessions d'avant.
#[test]
fn l_en_tete_fait_94_octets_et_le_premier_lot_le_suit() {
    assert_eq!(TAILLE_ENTETE, 94);
    let cle = CleMaitresse::aleatoire();
    let disque = Disque::illimite();
    let mut e = Ecrivain::creer(
        Path::new("/nulle-part"),
        &cle,
        ouverture(),
        Box::new(disque.clone()),
    )
    .unwrap();
    assert_eq!(disque.octets().len(), 94, "l'en-tête seul, à l'ouverture");
    e.noter(out(1, "x"));
    e.vider().unwrap();
    let octets = disque.octets();
    let n = u32::from_le_bytes(octets[94..98].try_into().unwrap()) as usize;
    assert_eq!(octets.len(), 94 + 4 + n, "un lot, juste après l'en-tête");
}

/// La limite d'un événement est de 16 Mio de JSON, saut de ligne compris :
/// tout juste à la limite il est gardé, un octet de plus il est compté perdu.
#[test]
fn un_evenement_de_16_mio_tout_juste_est_garde() {
    const EVENEMENT_MAX: usize = 16 << 20;
    // Ce que le JSON d'un `out` pèse autour de ses données, et son saut de
    // ligne.
    let enveloppe = serde_json::to_string(&out(1, "")).unwrap().len() + 1;
    let cle = CleMaitresse::aleatoire();
    let mut e = Ecrivain::creer(
        Path::new("/nulle-part"),
        &cle,
        ouverture(),
        Box::new(std::io::sink()),
    )
    .unwrap();
    e.noter(out(1, &"x".repeat(EVENEMENT_MAX - enveloppe)));
    assert_eq!(e.evenements_perdus(), 0, "16 Mio tout juste");
    e.noter(out(1, &"x".repeat(EVENEMENT_MAX - enveloppe + 1)));
    assert_eq!(e.evenements_perdus(), 1, "un octet de plus");
}

/// Le plafond de longueur d'un lot laisse passer tout ce qu'un écrivain peut
/// produire : un événement de 16 Mio seul dans son lot, avec sa chaîne et son
/// étiquette. Devant une fin de fichier coupée, une telle longueur est un
/// vidage interrompu (session tronquée, lisible jusque-là), pas une
/// altération ; le premier octet au-delà du plafond en est une.
#[test]
fn la_longueur_d_un_lot_de_taille_maximale_n_est_pas_une_alteration() {
    const LOT_D_UN_EVENEMENT_MAX: u32 = (16 << 20) + 32 + 16;
    const PLAFOND: u32 = 17 << 20;
    let (octets, cle) = session(&trois_lots());
    let bornes = lots(&octets);
    let relu_avec = |longueur: u32| {
        let mut coupe = octets[..bornes[0].end].to_vec();
        coupe.extend_from_slice(&longueur.to_le_bytes());
        coupe.extend_from_slice(b"le debut d'un lot que la coupure a laisse");
        relire_octets(&coupe, std::slice::from_ref(&cle)).unwrap()
    };
    for longueur in [LOT_D_UN_EVENEMENT_MAX, PLAFOND] {
        let relu = relu_avec(longueur);
        assert_eq!(relu.etat, Etat::Tronquee, "{longueur} octets");
        assert_eq!(relu.evenements, tous(&trois_lots()[..1]));
    }
    let relu = relu_avec(PLAFOND + 1);
    assert!(
        matches!(&relu.etat, Etat::Alteree(m) if m.contains("longueur")),
        "{:?}",
        relu.etat
    );
}

/// Le `Debug` d'un écrivain (journal applicatif, message de panique) dit où
/// il écrit et où il en est, et rien de ce qu'il tient : ni le tampon des
/// frappes en attente, en clair, ni le chiffreur et sa clé de fichier.
#[test]
fn le_debug_d_un_ecrivain_dit_ou_il_en_est_sans_rien_montrer_de_la_session() {
    let cle = CleMaitresse::aleatoire();
    let mut e = Ecrivain::creer(
        Path::new("/nulle-part"),
        &cle,
        ouverture(),
        Box::new(std::io::sink()),
    )
    .unwrap();
    e.noter(out(1, "frappe-en-attente"));
    let vu = format!("{e:?}");
    assert!(vu.starts_with("Ecrivain {"), "{vu}");
    assert!(vu.contains(&format!("-{}.avj", e.id())), "chemin : {vu}");
    assert!(vu.contains("sceau: Sceau {"), "{vu}");
    assert!(vu.contains("perdus: 0"), "{vu}");
    assert!(vu.ends_with(".. }"), "champs cachés non signalés : {vu}");
    for cache in ["frappe-en-attente", "en_cours", "chiffreur", "prefixe"] {
        assert!(!vu.contains(cache), "« {cache} » montré : {vu}");
    }
}

/// Un vidage se découpe en lots pleins : jusqu'à un mébioctet de clair, chaîne
/// comprise, les lignes restent ensemble, et la première qui dépasse ouvre le
/// lot suivant, compté depuis son propre début. Un découpage trop tôt
/// multiplierait les lots (une étiquette et une écriture chacun, toutes les
/// 8 ms) ; un seul octet de trop ferait un lot que la borne ne tient plus.
#[test]
fn un_vidage_se_decoupe_en_lots_pleins_a_l_octet_pres() {
    const LOT_MAX: usize = 1 << 20;
    // Ce que le JSON d'un `out` pèse autour de ses données, et son saut de
    // ligne.
    let enveloppe = serde_json::to_string(&out(1, "")).unwrap().len() + 1;
    let ligne = |octets: usize| out(1, &"x".repeat(octets - enveloppe));
    let longueurs_des_lots = |lignes: &[usize]| {
        let disque = Disque::illimite();
        let mut e = Ecrivain::creer(
            Path::new("/nulle-part"),
            &CleMaitresse::aleatoire(),
            ouverture(),
            Box::new(disque.clone()),
        )
        .unwrap();
        for octets in lignes {
            e.noter(ligne(*octets));
        }
        e.vider().unwrap();
        let octets = disque.octets();
        lots(&octets)
            .iter()
            .map(std::ops::Range::len)
            .collect::<Vec<_>>()
    };
    // Longueur (4) + chaîne (32) + lignes + étiquette GCM (16).
    let lot = |lignes: usize| 4 + 32 + lignes + 16;
    let moitie = (LOT_MAX - 32) / 2;
    let reste = LOT_MAX - 32 - moitie;

    // Deux lignes qui remplissent un lot à l'octet près partent ensemble, et
    // les deux petites qui suivent partagent le lot d'après.
    assert_eq!(
        longueurs_des_lots(&[moitie, reste, 100, 200]),
        [lot(moitie + reste), lot(300)]
    );
    assert_eq!(lot(moitie + reste), 4 + LOT_MAX + 16);
    // Un octet de plus, et la seconde ligne ouvre un autre lot.
    assert_eq!(
        longueurs_des_lots(&[moitie, reste + 1]),
        [lot(moitie), lot(reste + 1)]
    );
}

/// Un écrivain dont une écriture sur deux est interrompue par un signal
/// (`EINTR`), sans rien avoir écrit.
struct Interrompu {
    disque: Disque,
    appels: usize,
}

impl Write for Interrompu {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.appels += 1;
        if self.appels % 2 == 1 {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        self.disque.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Une écriture interrompue par un signal n'est pas une panne du disque :
/// elle est reprise sur place, et le vidage aboutit. Prise pour une erreur,
/// elle ferait dire « journal indisponible » à une session dont le disque va
/// bien.
#[test]
fn une_ecriture_interrompue_par_un_signal_est_reprise() {
    let cle = CleMaitresse::aleatoire();
    let disque = Disque::illimite();
    let mut e = Ecrivain::creer(
        Path::new("/nulle-part"),
        &cle,
        ouverture(),
        Box::new(Interrompu {
            disque: disque.clone(),
            appels: 0,
        }),
    )
    .unwrap();
    e.noter(out(1, "a"));
    e.vider().unwrap();
    assert_eq!(e.sceau().seq, 1);
    e.noter(out(2, "b"));
    e.clore("closed").unwrap();
    let r = relire_octets(&disque.octets(), &[cle]).unwrap();
    assert_eq!(r.etat, Etat::Intacte);
    assert_eq!(r.evenements[..2], [out(1, "a"), out(2, "b")]);
}

/// Le scellement d'un journal vivant synchronise la session par une copie de
/// son descripteur, hors du verrou de l'onglet. Sans cette copie, rien ne
/// serait rendu durable avant que l'index ne note le sceau, et une coupure de
/// courant ferait passer la session pour altérée. Un écrivain injecté n'a
/// pas de fichier à synchroniser.
#[test]
fn le_descripteur_de_synchronisation_est_celui_du_fichier_de_la_session() {
    let d = bac();
    let cle = CleMaitresse::aleatoire();
    let mut e = Ecrivain::creer_fichier(d.path(), &cle, ouverture()).unwrap();
    let copie = e
        .descripteur_de_synchronisation()
        .expect("une session sur fichier a un descripteur à synchroniser");
    assert_eq!(copie.metadata().unwrap().len(), TAILLE_ENTETE as u64);
    // C'est bien le fichier que l'écrivain remplit : il grandit avec lui.
    e.noter(out(1, "x"));
    e.vider().unwrap();
    let taille = std::fs::metadata(e.chemin()).unwrap().len();
    assert!(taille > TAILLE_ENTETE as u64);
    assert_eq!(copie.metadata().unwrap().len(), taille);
    copie.sync_data().unwrap();

    let injecte = Ecrivain::creer(
        Path::new("/nulle-part"),
        &cle,
        ouverture(),
        Box::new(std::io::sink()),
    )
    .unwrap();
    assert!(injecte.descripteur_de_synchronisation().is_none());
}

/// Le nom d'un fichier ne désigne une session que par 32 chiffres
/// hexadécimaux en minuscules : les deux conditions à la fois. Sinon un
/// index archivé (`index-AAAAMMJJ.avj`, une date tout en chiffres) ou un
/// fichier au nom quelconque de 32 caractères passerait pour une session.
#[test]
fn le_nom_ne_porte_un_identifiant_que_de_32_chiffres_hexadecimaux() {
    let id = |nom: &str| {
        super::format::id_du_nom(&Path::new("/journal/2030/03").join(nom)).map(str::to_owned)
    };
    let bon = "0123456789abcdef0123456789abcdef";
    assert_eq!(
        id(&format!("20300314-143012-{bon}.avj")).as_deref(),
        Some(bon)
    );
    // Hexadécimal, mais pas de 32 chiffres.
    assert_eq!(id("index-20300314.avj"), None);
    assert_eq!(id("20300314-143012-abc123.avj"), None);
    assert_eq!(id(&format!("20300314-143012-{bon}0.avj")), None);
    // 32 caractères, mais pas tous des chiffres hexadécimaux en minuscules.
    assert_eq!(
        id("20300314-143012-0123456789ABCDEF0123456789ABCDEF.avj"),
        None
    );
    assert_eq!(
        id("20300314-143012-0123456789abcdef0123456789abcdeg.avj"),
        None
    );
    // Ni tiret, ni extension du journal.
    assert_eq!(id("index.avj"), None);
    assert_eq!(id(&format!("20300314-143012-{bon}.txt")), None);
}

/// Un journal coupé dans son en-tête (plantage à l'ouverture, copie
/// interrompue) porte bien la signature : il est dit incomplet, pas étranger
/// à Avash, et il n'est pas relu avec des zéros à la place de ce qui manque.
/// Sans la signature entière, c'est un fichier qui n'est pas un journal.
#[test]
fn un_en_tete_coupe_est_dit_incomplet_et_non_etranger() {
    let (octets, cle) = session(&trois_lots());
    for n in [4, 5, 6, 50, TAILLE_ENTETE - 1] {
        let erreur = relire_octets(&octets[..n], std::slice::from_ref(&cle))
            .map(|r| r.etat)
            .expect_err("un en-tête coupé ne se relit pas");
        assert!(
            format!("{erreur:#}").contains("en-tête de journal incomplet"),
            "{n} octets : {erreur:#}"
        );
    }
    for n in 0..4 {
        let erreur = relire_octets(&octets[..n], std::slice::from_ref(&cle)).unwrap_err();
        assert!(
            format!("{erreur:#}").contains("AVJ1"),
            "{n} octets : {erreur:#}"
        );
    }
}

/// Un lot authentique qui ne porte que sa chaîne, sans événement, n'est pas
/// une chaîne rompue : la session se relit, et les lots suivants avec elle.
#[test]
fn un_lot_sans_evenement_ne_rompt_pas_la_chaine() {
    let cle = CleMaitresse::aleatoire();
    let disque = Disque::illimite();
    let mut e = Ecrivain::creer(
        Path::new("/nulle-part"),
        &cle,
        ouverture(),
        Box::new(disque.clone()),
    )
    .unwrap();
    e.ecrire_lot_brut(b"").unwrap();
    let r = relire_octets(&disque.octets(), std::slice::from_ref(&cle)).unwrap();
    assert_eq!(r.etat, Etat::Tronquee);
    assert_eq!(r.evenements, Vec::<Evenement>::new());
    assert_eq!(r.dernier_sceau, e.sceau());
    assert_eq!(r.dernier_sceau.seq, 1);

    e.noter(out(1, "a"));
    e.clore("closed").unwrap();
    let r = relire_octets(&disque.octets(), &[cle]).unwrap();
    assert_eq!(r.etat, Etat::Intacte);
    assert_eq!(r.evenements[0], out(1, "a"));
    assert_eq!(r.dernier_sceau.seq, 3);
}

/// Relit une session d'un lot (un `out`) suivie d'un dernier lot dont les
/// lignes sont fournies telles quelles ; `dernier_lot` reçoit l'empreinte du
/// premier lot, celle qu'un `end` honnête cite.
fn relire_avec_un_dernier_lot(dernier_lot: impl FnOnce(&str) -> Vec<Evenement>) -> Relecture {
    let cle = CleMaitresse::aleatoire();
    let disque = Disque::illimite();
    let mut e = Ecrivain::creer(
        Path::new("/nulle-part"),
        &cle,
        ouverture(),
        Box::new(disque.clone()),
    )
    .unwrap();
    e.noter(out(1, "a"));
    e.vider().unwrap();
    let empreinte = data_encoding::HEXLOWER.encode(&e.sceau().chain);
    let mut lignes = Vec::new();
    for ev in dernier_lot(&empreinte) {
        serde_json::to_writer(&mut lignes, &ev).unwrap();
        lignes.push(b'\n');
    }
    e.ecrire_lot_brut(&lignes).unwrap();
    relire_octets(&disque.octets(), &[cle]).unwrap()
}

fn fin(events: u64, chain: &str) -> Evenement {
    Evenement::End {
        t: 9,
        reason: "closed".into(),
        events,
        chain: chain.into(),
    }
}

/// `end` clôt le dernier lot, seul ou en dernier : il compte alors aussi les
/// événements qui le précèdent dans son propre lot. Compté de travers, une
/// session close avec des événements dans le lot de `end` se dirait altérée.
#[test]
fn un_end_en_dernier_de_son_lot_compte_les_evenements_qui_l_y_precedent() {
    let r = relire_avec_un_dernier_lot(|empreinte| vec![out(2, "b"), fin(2, empreinte)]);
    assert_eq!(r.etat, Etat::Intacte);
    assert_eq!(r.evenements[..2], [out(1, "a"), out(2, "b")]);
    assert_eq!(r.evenements.len(), 3);
}

/// Chacune des trois vérifications de `end` suffit à dire la session
/// altérée : sa place (rien après lui), son compte d'événements, et
/// l'empreinte qu'il cite. Si deux devaient manquer ensemble pour qu'on le
/// voie, un événement ajouté après `end`, un compte faux (des événements
/// retirés) ou une empreinte d'une autre histoire se reliraient « intacte ».
#[test]
fn chaque_verification_de_end_suffit_a_dire_la_session_alteree() {
    let alteree = |nom: &str, r: Relecture| {
        assert_eq!(
            r.etat,
            Etat::Alteree("lot 1 : l'événement end ne concorde pas avec la session".into()),
            "{nom}"
        );
        assert_eq!(r.evenements, vec![out(1, "a")], "{nom}");
    };
    alteree(
        "un événement après end",
        relire_avec_un_dernier_lot(|empreinte| vec![fin(1, empreinte), out(2, "b")]),
    );
    alteree(
        "un compte faux",
        relire_avec_un_dernier_lot(|empreinte| vec![fin(5, empreinte)]),
    );
    alteree(
        "une empreinte qui n'est pas celle du lot d'avant",
        relire_avec_un_dernier_lot(|_| vec![fin(1, &"0".repeat(64))]),
    );
    // Le décor est bon : le même `end`, honnête et seul, clôt la session.
    let r = relire_avec_un_dernier_lot(|empreinte| vec![fin(1, empreinte)]);
    assert_eq!(r.etat, Etat::Intacte);
}
