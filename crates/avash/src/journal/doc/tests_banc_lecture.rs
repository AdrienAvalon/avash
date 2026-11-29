// Banc de la lecture du journal (revue finale de la phase 2) : un an de
// sessions, la liste de la fenêtre « Générer une doc » sur un mois, le
// chargement de cinq sessions et le journal des commandes sur l'année.
//
// Ignoré par défaut (il écrit environ 2 000 sessions chiffrées) ; à lancer en
// release : `cargo test --release -p avash --lib banc_lecture -- --ignored
// --nocapture`. La revue a trouvé une lecture quadratique : chaque liste
// passait par la vérification complète, qui déchiffre tout le journal, et le
// journal des commandes recommençait à chaque lot de huit sessions.

use super::commandes::lire_periode;
use super::lecture::{charger, lister};
use crate::journal::cles::{self, Provenance};
use crate::journal::index::Index;
use crate::journal::{Ecrivain, Evenement};
use std::time::{Duration, Instant, SystemTime};

const PROV: Provenance = Provenance::PhraseDePasse;

#[test]
#[ignore = "banc : environ 2 000 sessions chiffrées, à lancer en release"]
fn banc_lecture_d_un_an_de_sessions() {
    let n: u64 = std::env::var("AVASH_BANC_SESSIONS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2_000);
    let dir = std::env::temp_dir().join(format!("avash-banc-lecture-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("répertoire");
    let jeu = cles::ephemere();
    let cle = jeu.cle_courante().expect("clé");
    let mut index = Index::ouvrir(&dir, &jeu, PROV).expect("index");
    let maintenant = SystemTime::now();
    let an = Duration::from_hours(365 * 24);
    let debut_an = maintenant - an;
    let ecriture = Instant::now();
    for i in 0..n {
        let quand = debut_an + an / u32::try_from(n).unwrap_or(1) * u32::try_from(i).unwrap_or(0);
        let mut e = Ecrivain::creer_fichier(&dir, cle, quand).expect("session");
        index.ouverte(e.id(), e.chemin());
        e.noter(Evenement::Meta {
            ts: crate::journal::ts_iso(quand),
            protocol: "ssh".into(),
            host: format!("srv-{}", i % 40),
            port: 22,
            user: Some("root".into()),
            alias: String::new(),
            host_key: None,
            app_version: "0.0.0".into(),
            tz_offset_min: 60,
        });
        for k in 0..10u64 {
            let t = 1_000 * (k + 1);
            let ligne = format!("systemctl status service-{k}");
            e.noter(Evenement::Out {
                t,
                data: "root@srv:~# ".into(),
            });
            for c in ligne.chars() {
                e.noter(Evenement::In {
                    t,
                    data: c.to_string(),
                    paste: false,
                });
                e.noter(Evenement::Out {
                    t,
                    data: c.to_string(),
                });
            }
            e.noter(Evenement::In {
                t,
                data: "\r".into(),
                paste: false,
            });
            e.noter(Evenement::Cmd {
                t: t + 1,
                line: ligne,
                cwd: Some("/root".into()),
            });
            e.noter(Evenement::Out {
                t: t + 2,
                data: "\r\n● service actif\r\n".into(),
            });
        }
        e.vider().expect("vidage");
        let id = e.id().to_owned();
        let fin = e.clore("closed").expect("clôture");
        index.close(&id, fin.sceau);
        if i % 100 == 99 {
            index.vider().expect("index");
        }
    }
    index.vider().expect("index");
    drop(index);
    eprintln!("banc : {n} sessions écrites en {:?}", ecriture.elapsed());

    let mois = Duration::from_hours(30 * 24);
    let t = Instant::now();
    let liste = lister(&dir, &jeu, PROV, maintenant - mois, maintenant).expect("liste");
    let duree_liste = t.elapsed();
    let ids: Vec<String> = liste.iter().take(5).map(|r| r.id.clone()).collect();
    let t = Instant::now();
    let lues = charger(&dir, &jeu, PROV, &ids).expect("chargement");
    let duree_charge = t.elapsed();
    if std::env::var_os("AVASH_BANC_DETAIL").is_some() {
        detail(&dir, &jeu);
    }
    let t = Instant::now();
    let periode = lire_periode(&dir, &jeu, PROV, debut_an, maintenant).expect("période");
    let duree_periode = t.elapsed();
    eprintln!(
        "banc : liste d'un mois ({} sessions) {duree_liste:?} ; chargement de {} sessions \
         {duree_charge:?} ; journal des commandes sur un an ({} commandes) {duree_periode:?}",
        liste.len(),
        lues.len(),
        periode.entrees.len()
    );
    assert_ne!(liste.len(), 0);
    assert_eq!(lues.len(), ids.len());
    assert_ne!(periode.entrees.len(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Le temps de chaque phase, session par session (`AVASH_BANC_DETAIL`).
fn detail(dir: &std::path::Path, jeu: &crate::journal::cles::JeuDeCles) {
    let t = Instant::now();
    let rel = super::lecture::relever(dir, jeu, PROV).expect("relevé");
    eprintln!("détail : relevé {:?}", t.elapsed());
    let (mut tl, mut te, mut tc) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
    for s in &rel {
        let t = Instant::now();
        let lue = s.lire(jeu);
        tl += t.elapsed();
        let t = Instant::now();
        let et = super::modele::etapes(&lue);
        te += t.elapsed();
        let t = Instant::now();
        let _ = super::commandes::entrees_de(&et);
        tc += t.elapsed();
    }
    eprintln!("détail (toutes) : lecture {tl:?}, étapes {te:?}, entrées {tc:?}");
}
