// Lecture des sessions d'une intervention (phase 2, tâche 1).

use super::lecture::{charger, lister};
use crate::journal::cles::{self, JeuDeCles, Provenance};
use crate::journal::index::Index;
use crate::journal::{CleMaitresse, Ecrivain, Etat, Evenement};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct Bac(PathBuf);

impl Drop for Bac {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn bac() -> Bac {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "avash-lecture-{}-{}",
        std::process::id(),
        N.fetch_add(1, SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("répertoire temporaire");
    Bac(d)
}

const PROV: Provenance = Provenance::PhraseDePasse;
const JOUR: u64 = 86_400;

/// Le 28 novembre 2026 à 14:30:12 UTC.
fn base() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_795_876_212)
}

fn cle(jeu: &JeuDeCles) -> &CleMaitresse {
    jeu.cle_courante().expect("clé courante")
}

/// Une session close, notée dans l'index, qui parle à `hote`.
fn session(
    dir: &Path,
    jeu: &JeuDeCles,
    index: &mut Index,
    quand: SystemTime,
    hote: &str,
) -> PathBuf {
    let mut e = Ecrivain::creer_fichier(dir, cle(jeu), quand).expect("session");
    index.ouverte(e.id(), e.chemin());
    index.vider().expect("vidage de l'index");
    e.noter(Evenement::Meta {
        ts: crate::journal::ts_iso(quand),
        protocol: "ssh".into(),
        host: hote.into(),
        port: 22,
        user: Some("root".into()),
        alias: format!("alias-{hote}"),
        host_key: None,
        app_version: "0.0.0".into(),
        tz_offset_min: 0,
    });
    e.noter(Evenement::Out {
        t: 1,
        data: "bonjour\r\n".into(),
    });
    e.vider().expect("vidage");
    e.synchroniser().expect("synchronisation");
    index.sceller(e.id(), e.sceau());
    index.vider().expect("vidage de l'index");
    let id = e.id().to_owned();
    let fin = e.clore("closed").expect("clôture");
    index.close(&id, fin.sceau);
    index.vider().expect("vidage de l'index");
    fin.chemin
}

fn trois(d: &Bac, jeu: &JeuDeCles) -> Vec<PathBuf> {
    let mut index = Index::ouvrir(&d.0, jeu, PROV).expect("index");
    ["a.example", "b.example", "c.example"]
        .iter()
        .enumerate()
        .map(|(i, h)| {
            session(
                &d.0,
                jeu,
                &mut index,
                base() + Duration::from_secs(JOUR * i as u64),
                h,
            )
        })
        .collect()
}

fn fichiers(dir: &Path) -> Vec<(PathBuf, u64)> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (e.path(), e.metadata().unwrap().len())
        })
        .collect();
    v.sort();
    v
}

#[test]
fn la_periode_ne_prend_qu_une_session_sur_trois() {
    let d = bac();
    let jeu = cles::ephemere();
    trois(&d, &jeu);
    let de = base() + Duration::from_secs(JOUR - 60);
    let a = base() + Duration::from_secs(JOUR + 60);
    let l = lister(&d.0, &jeu, PROV, de, a).expect("liste");
    assert_eq!(l.len(), 1, "{l:?}");
    assert_eq!(l[0].hote, "b.example");
    assert_eq!(l[0].protocole, "ssh");
    assert_eq!(l[0].utilisateur, "root");
    assert_eq!(l[0].alias, "alias-b.example");
    assert_eq!(l[0].etat, Etat::Intacte);
    let lue = charger(&d.0, &jeu, PROV, std::slice::from_ref(&l[0].id)).expect("chargement");
    let t_fin = lue[0]
        .evenements
        .iter()
        .find_map(|e| match e {
            Evenement::End { t, .. } => Some(*t),
            _ => None,
        })
        .expect("end");
    assert_eq!(
        l[0].fin,
        Some(l[0].ouverture + Duration::from_millis(t_fin))
    );
    let tout = lister(
        &d.0,
        &jeu,
        PROV,
        base(),
        base() + Duration::from_secs(5 * JOUR),
    )
    .expect("liste");
    let hotes: Vec<_> = tout.iter().map(|s| s.hote.as_str()).collect();
    assert_eq!(hotes, ["a.example", "b.example", "c.example"]);
}

#[test]
fn une_session_alteree_est_listee_avec_son_etat() {
    let d = bac();
    let jeu = cles::ephemere();
    let chemins = trois(&d, &jeu);
    let mut octets = std::fs::read(&chemins[1]).unwrap();
    let n = octets.len();
    octets[n - 5] ^= 0xff;
    std::fs::write(&chemins[1], octets).unwrap();
    let l = lister(
        &d.0,
        &jeu,
        PROV,
        base(),
        base() + Duration::from_secs(5 * JOUR),
    )
    .expect("liste");
    assert_eq!(l.len(), 3, "{l:?}");
    assert!(matches!(l[1].etat, Etat::Alteree(_)), "{:?}", l[1].etat);
    assert_eq!(l[0].etat, Etat::Intacte);
}

#[test]
fn charger_rend_les_evenements_dans_l_ordre_chronologique() {
    let d = bac();
    let jeu = cles::ephemere();
    trois(&d, &jeu);
    let tout = lister(
        &d.0,
        &jeu,
        PROV,
        base(),
        base() + Duration::from_secs(5 * JOUR),
    )
    .expect("liste");
    let ids = vec![tout[2].id.clone(), tout[0].id.clone()];
    let lues = charger(&d.0, &jeu, PROV, &ids).expect("chargement");
    assert_eq!(lues.len(), 2);
    assert_eq!(lues[0].resume.hote, "a.example");
    assert_eq!(lues[1].resume.hote, "c.example");
    // Le décalage horaire de `meta` date les étapes des documents (tâche 6).
    assert_eq!(lues[0].resume.decalage_min, Some(0));
    assert!(lues[0]
        .evenements
        .iter()
        .any(|e| matches!(e, Evenement::Out { data, .. } if data == "bonjour\r\n")));
}

#[test]
fn un_identifiant_inconnu_est_refuse() {
    let d = bac();
    let jeu = cles::ephemere();
    trois(&d, &jeu);
    let faux = "f".repeat(32);
    let e = charger(&d.0, &jeu, PROV, std::slice::from_ref(&faux)).expect_err("refus");
    assert!(format!("{e:#}").contains(&faux), "{e:#}");
}

#[test]
fn lire_n_ecrit_rien_sur_le_disque() {
    let d = bac();
    let jeu = cles::ephemere();
    trois(&d, &jeu);
    let avant = fichiers(&d.0);
    let tout = lister(
        &d.0,
        &jeu,
        PROV,
        base(),
        base() + Duration::from_secs(5 * JOUR),
    )
    .expect("liste");
    let ids: Vec<String> = tout.iter().map(|s| s.id.clone()).collect();
    charger(&d.0, &jeu, PROV, &ids).expect("chargement");
    assert_eq!(fichiers(&d.0), avant);
}

#[test]
fn une_session_indexee_dont_le_fichier_manque_est_listee_vide_et_alteree() {
    let d = bac();
    let jeu = cles::ephemere();
    let chemins = trois(&d, &jeu);
    std::fs::remove_file(&chemins[1]).unwrap();
    let l = lister(
        &d.0,
        &jeu,
        PROV,
        base(),
        base() + Duration::from_secs(5 * JOUR),
    )
    .expect("liste");
    assert_eq!(l.len(), 3, "{l:?}");
    assert!(matches!(l[1].etat, Etat::Alteree(_)), "{:?}", l[1].etat);
    assert!(l[1].hote.is_empty() && l[1].protocole.is_empty() && l[1].fin.is_none());
}

/// Une session éphémère : répertoire à part, sans index, clé en mémoire.
fn ephemere(dir: &Path, jeu: &JeuDeCles, quand: SystemTime, hote: &str, clore: bool) -> PathBuf {
    let mut e = Ecrivain::creer_fichier(dir, cle(jeu), quand).expect("session");
    e.noter(Evenement::Meta {
        ts: crate::journal::ts_iso(quand),
        protocol: "ssh".into(),
        host: hote.into(),
        port: 22,
        user: None,
        alias: String::new(),
        host_key: None,
        app_version: "0.0.0".into(),
        tz_offset_min: 0,
    });
    e.vider().expect("vidage");
    if clore {
        e.clore("closed").expect("clôture").chemin
    } else {
        // Un plantage : pas de `end`, le fichier se relit tronqué.
        let chemin = e.chemin().to_owned();
        drop(e);
        chemin
    }
}

#[test]
fn les_sessions_ephemeres_se_listent_sans_index() {
    let d = bac();
    let jeu = cles::ephemere();
    ephemere(&d.0, &jeu, base(), "a.example", true);
    ephemere(
        &d.0,
        &jeu,
        base() + Duration::from_secs(JOUR),
        "b.example",
        false,
    );
    let garbage = d.0.join(format!("20261130-143012-{}.avj", "0".repeat(32)));
    std::fs::write(&garbage, b"pas un journal").unwrap();
    assert!(!d.0.join("index.avj").exists());
    let l = lister(
        &d.0,
        &jeu,
        Provenance::Ephemere,
        base(),
        base() + Duration::from_secs(5 * JOUR),
    )
    .expect("liste");
    assert_eq!(l.len(), 3, "{l:?}");
    assert_eq!(
        (l[0].hote.as_str(), &l[0].etat),
        ("a.example", &Etat::Intacte)
    );
    assert_eq!(l[0].ouverture, base());
    assert!(l[0].fin.is_some());
    assert_eq!(
        (l[1].hote.as_str(), &l[1].etat),
        ("b.example", &Etat::Tronquee)
    );
    assert!(l[1].fin.is_none());
    // Illisible : listée vide, avec son état.
    assert!(matches!(l[2].etat, Etat::Alteree(_)), "{:?}", l[2].etat);
    assert!(l[2].hote.is_empty() && l[2].fin.is_none());
    let ids = vec![l[0].id.clone(), l[1].id.clone()];
    let lues = charger(&d.0, &jeu, Provenance::Ephemere, &ids).expect("chargement");
    assert_eq!(lues.len(), 2);
    assert!(lues[0].evenements.len() >= 2);
}
