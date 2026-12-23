// Index scellé des sessions, réglages et purge.

use super::cles::{self, JeuDeCles, Provenance};
use super::index::{self, ErreurIndex, EtatSession, Index, ID_INDEX, SEUIL_ROTATION};
use super::purge::{espace_occupe, purger};
use super::reglages::{self, Reglages};
use super::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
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
    let d = std::env::temp_dir().join(format!("avash-idx-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("répertoire temporaire");
    Bac(d)
}

/// Le 28 novembre 2030 à 14:30:12 UTC.
fn ouverture() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_899_729_012)
}

const JOUR: u64 = 86_400;

fn out(t: u64, data: &str) -> Evenement {
    Evenement::Out {
        t,
        data: data.into(),
    }
}

fn cle(jeu: &JeuDeCles) -> &CleMaitresse {
    jeu.cle_courante().expect("clé courante")
}

/// Ouvre une session à `quand` et la note dans l'index, comme le fait
/// l'interface : fichier créé, `ouverte`, index vidé aussitôt.
fn ouvrir_session(dir: &Path, jeu: &JeuDeCles, index: &mut Index, quand: SystemTime) -> Ecrivain {
    let e = Ecrivain::creer_fichier(dir, cle(jeu), quand).expect("session");
    index.ouverte(e.id(), e.chemin());
    index.vider().expect("vidage de l'index");
    e
}

/// Le protocole de scellement documenté sur `Ecrivain::sceau` : la session
/// est vidée et rendue durable, puis l'index note le sceau et se vide.
fn sceller(e: &mut Ecrivain, index: &mut Index) {
    e.vider().expect("vidage");
    e.synchroniser().expect("synchronisation");
    index.sceller(e.id(), e.sceau());
    index.vider().expect("vidage de l'index");
}

/// Une session complète : trois lots, un sceau, la clôture notée.
fn session_close(dir: &Path, jeu: &JeuDeCles, index: &mut Index, quand: SystemTime) -> PathBuf {
    let mut e = ouvrir_session(dir, jeu, index, quand);
    for i in 0..3 {
        e.noter(out(i, "ligne\r\n"));
        e.vider().expect("vidage");
    }
    sceller(&mut e, index);
    let id = e.id().to_owned();
    let fin = e.clore("closed").expect("clôture");
    index.close(&id, fin.sceau);
    index.vider().expect("vidage de l'index");
    fin.chemin
}

fn etat_de<'a>(etats: &'a [EtatSession], fichier: &Path) -> &'a EtatSession {
    etats
        .iter()
        .find(|s| s.fichier == fichier)
        .unwrap_or_else(|| {
            panic!(
                "{} absent de la vérification : {etats:?}",
                fichier.display()
            )
        })
}

/// Les événements de tous les fichiers d'index, du plus ancien au courant.
fn evenements_d_index(dir: &Path, jeu: &JeuDeCles) -> Vec<Evenement> {
    index::lire_evenements(dir, &jeu.cles).expect("relecture de l'index")
}

#[test]
fn une_session_intacte_et_notee_se_verifie_intacte() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let chemin = session_close(d.path(), &jeu, &mut index, ouverture());
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(etats.len(), 1, "{etats:?}");
    let s = etat_de(&etats, &chemin);
    assert_eq!(s.etat, Etat::Intacte);
    assert_eq!(s.ouverture, ouverture());
    assert_eq!(s.octets, std::fs::metadata(&chemin).unwrap().len());
    assert_eq!(
        chemin.file_name().unwrap().to_str().unwrap().len(),
        15 + 1 + 32 + 4
    );
    assert!(chemin.to_str().unwrap().contains(&format!("-{}.avj", s.id)));
}

/// Les Paramètres montrent le nombre de sessions : les fichiers de session
/// comptent, les index (courant et tournés) non.
#[test]
fn le_nombre_de_sessions_ne_compte_pas_les_index() {
    let d = bac();
    assert_eq!(index::nombre_de_sessions(&d.path().join("absent")), 0);
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    assert_eq!(index::nombre_de_sessions(d.path()), 0);
    session_close(d.path(), &jeu, &mut index, ouverture());
    session_close(
        d.path(),
        &jeu,
        &mut index,
        ouverture() + Duration::from_secs(1),
    );
    index.fermer().expect("fermeture");
    let _ = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index tourné");
    assert_eq!(index::nombre_de_sessions(d.path()), 2);
}

#[test]
fn une_session_supprimee_entierement_se_voit() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let chemin = session_close(d.path(), &jeu, &mut index, ouverture());
    std::fs::remove_file(&chemin).unwrap();
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    let s = etat_de(&etats, &chemin);
    assert_eq!(s.etat, Etat::Alteree("missing".into()));
    assert_eq!(s.ouverture, ouverture());
}

/// Écrit `n` lots et rend la taille du fichier après chacun : les limites de
/// lots, où une coupure nette ne laisse aucune trace dans le fichier lui-même.
fn lots(e: &mut Ecrivain, n: u64) -> Vec<u64> {
    (0..n)
        .map(|i| {
            e.noter(out(i, "sortie\r\n"));
            e.vider().expect("vidage");
            std::fs::metadata(e.chemin()).unwrap().len()
        })
        .collect()
}

#[test]
fn une_session_coupee_sur_une_limite_de_lot_apres_un_sceau_se_voit() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let mut e = ouvrir_session(d.path(), &jeu, &mut index, ouverture());
    let limites = lots(&mut e, 3);
    sceller(&mut e, &mut index);
    let chemin = e.chemin().to_owned();
    drop(e);
    // Le dernier lot retiré net : le fichier seul se relit « tronqué », comme
    // après un plantage. Seul le sceau de l'index trahit la coupure.
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(&chemin)
        .unwrap();
    f.set_len(limites[1]).unwrap();
    drop(f);
    assert_eq!(relire(&chemin, &jeu.cles).unwrap().etat, Etat::Tronquee);
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(
        etat_de(&etats, &chemin).etat,
        Etat::Alteree("shorter than last seal".into())
    );
}

#[test]
fn une_session_close_coupee_avant_son_end_se_voit() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let mut e = ouvrir_session(d.path(), &jeu, &mut index, ouverture());
    let limites = lots(&mut e, 2);
    let id = e.id().to_owned();
    let fin = e.clore("closed").unwrap();
    index.close(&id, fin.sceau);
    index.vider().unwrap();
    // Le lot de `end` retiré : la clôture notée dans l'index vaut sceau.
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(&fin.chemin)
        .unwrap();
    f.set_len(limites[1]).unwrap();
    drop(f);
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(
        etat_de(&etats, &fin.chemin).etat,
        Etat::Alteree("shorter than last seal".into())
    );
}

#[test]
fn une_session_coupee_avant_tout_sceau_est_seulement_tronquee() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let mut e = ouvrir_session(d.path(), &jeu, &mut index, ouverture());
    let limites = lots(&mut e, 3);
    let chemin = e.chemin().to_owned();
    drop(e);
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(&chemin)
        .unwrap();
    f.set_len(limites[1]).unwrap();
    drop(f);
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(etat_de(&etats, &chemin).etat, Etat::Tronquee);
}

#[test]
fn une_session_en_cours_au_dela_de_son_sceau_est_tronquee() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let mut e = ouvrir_session(d.path(), &jeu, &mut index, ouverture());
    lots(&mut e, 2);
    sceller(&mut e, &mut index);
    lots(&mut e, 2);
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(etat_de(&etats, e.chemin()).etat, Etat::Tronquee);
}

/// Deux sessions ouvertes dans la même seconde sur le même hôte ne partagent ni
/// fichier ni entrée d'index.
#[test]
fn deux_sessions_dans_la_meme_seconde_ont_deux_fichiers_et_deux_entrees() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let mut a = ouvrir_session(d.path(), &jeu, &mut index, ouverture());
    let mut b = ouvrir_session(d.path(), &jeu, &mut index, ouverture());
    assert_ne!(a.chemin(), b.chemin());
    assert_ne!(a.id(), b.id());
    // Écritures entrelacées, comme deux onglets actifs en même temps.
    for i in 0..3 {
        a.noter(out(i, "a\r\n"));
        b.noter(out(i, "b\r\n"));
        a.vider().unwrap();
        b.vider().unwrap();
    }
    sceller(&mut a, &mut index);
    sceller(&mut b, &mut index);
    let (ida, idb) = (a.id().to_owned(), b.id().to_owned());
    let fa = a.clore("closed").unwrap();
    let fb = b.clore("closed").unwrap();
    index.close(&ida, fa.sceau);
    index.close(&idb, fb.sceau);
    index.vider().unwrap();

    let ouvertes: Vec<String> = evenements_d_index(d.path(), &jeu)
        .iter()
        .filter_map(|e| match e {
            Evenement::SessionOpened { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ouvertes, vec![ida.clone(), idb.clone()]);

    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(etats.len(), 2, "{etats:?}");
    assert_eq!(etat_de(&etats, &fa.chemin).etat, Etat::Intacte);
    assert_eq!(etat_de(&etats, &fb.chemin).etat, Etat::Intacte);
    for (chemin, attendu) in [(&fa.chemin, "a\r\n"), (&fb.chemin, "b\r\n")] {
        let r = relire(chemin, &jeu.cles).unwrap();
        assert!(r.evenements.iter().all(|e| match e {
            Evenement::Out { data, .. } => data == attendu,
            _ => true,
        }));
    }
}

#[test]
fn une_session_absente_de_l_index_se_voit() {
    let d = bac();
    let jeu = cles::ephemere();
    let _index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let mut e = Ecrivain::creer_fichier(d.path(), cle(&jeu), ouverture()).unwrap();
    e.noter(out(0, "x"));
    let fin = e.clore("closed").unwrap();
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(
        etat_de(&etats, &fin.chemin).etat,
        Etat::Alteree("not in index".into())
    );
}

/// Le nom (date comprise) n'est pas authentifié : une session déplacée à une
/// autre date, même identifiant, doit se voir.
#[test]
fn une_session_renommee_a_une_autre_date_se_voit() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let chemin = session_close(d.path(), &jeu, &mut index, ouverture());
    let nom = chemin.file_name().unwrap().to_str().unwrap();
    let nouveau = chemin.with_file_name(nom.replacen("20300314-143012", "20300313-143012", 1));
    std::fs::rename(&chemin, &nouveau).unwrap();
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(
        etat_de(&etats, &nouveau).etat,
        Etat::Alteree("renamed".into())
    );
    assert_eq!(
        etat_de(&etats, &chemin).etat,
        Etat::Alteree("missing".into())
    );
}

#[test]
fn une_meta_qui_contredit_la_date_du_nom_se_voit() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let mut e = ouvrir_session(d.path(), &jeu, &mut index, ouverture());
    e.noter(Evenement::Meta {
        // Une semaine avant le nom du fichier.
        ts: "2030-03-07T14:30:12.000Z".into(),
        protocol: "ssh".into(),
        host: "srv".into(),
        port: 22,
        user: None,
        alias: "srv".into(),
        host_key: None,
        app_version: "0".into(),
        tz_offset_min: 0,
    });
    let id = e.id().to_owned();
    let fin = e.clore("closed").unwrap();
    index.close(&id, fin.sceau);
    index.vider().unwrap();
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(
        etat_de(&etats, &fin.chemin).etat,
        Etat::Alteree("renamed".into())
    );
}

#[test]
fn une_meta_a_la_date_du_nom_reste_intacte() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let mut e = ouvrir_session(d.path(), &jeu, &mut index, ouverture());
    e.noter(Evenement::Meta {
        ts: ts_iso(ouverture() + Duration::from_millis(1500)),
        protocol: "ssh".into(),
        host: "srv".into(),
        port: 22,
        user: None,
        alias: "srv".into(),
        host_key: None,
        app_version: "0".into(),
        tz_offset_min: 0,
    });
    let id = e.id().to_owned();
    let fin = e.clore("closed").unwrap();
    index.close(&id, fin.sceau);
    index.vider().unwrap();
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(etat_de(&etats, &fin.chemin).etat, Etat::Intacte);
}

/// Un plantage entre la création du fichier et l'écriture de son en-tête laisse
/// un `.avj` vide.
#[test]
fn un_fichier_vide_ouvert_et_jamais_scelle_est_tronque() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let e = ouvrir_session(d.path(), &jeu, &mut index, ouverture());
    let chemin = e.chemin().to_owned();
    drop(e);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&chemin)
        .unwrap()
        .set_len(0)
        .unwrap();
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(etat_de(&etats, &chemin).etat, Etat::Tronquee);
}

#[test]
fn un_fichier_vide_deja_scelle_ou_inconnu_est_altere() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let mut e = ouvrir_session(d.path(), &jeu, &mut index, ouverture());
    lots(&mut e, 1);
    sceller(&mut e, &mut index);
    let scelle = e.chemin().to_owned();
    drop(e);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&scelle)
        .unwrap()
        .set_len(0)
        .unwrap();
    let mois = scelle.parent().unwrap();
    let inconnu = mois.join(format!("20300314-143012-{}.avj", "ab".repeat(16)));
    std::fs::File::create(&inconnu).unwrap();
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(
        etat_de(&etats, &scelle).etat,
        Etat::Alteree("empty file".into())
    );
    assert_eq!(
        etat_de(&etats, &inconnu).etat,
        Etat::Alteree("empty file".into())
    );
}

#[test]
fn les_fichiers_qui_ne_sont_pas_des_sessions_sont_ignores() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let chemin = session_close(d.path(), &jeu, &mut index, ouverture());
    drop(index);
    // Une relance tourne l'index : `index-AAAAMMJJ.avj` apparaît à la racine.
    let _index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    for nom in [
        "keys.avk",
        "keys.avk.tmp-0123456789abcdef",
        "journal.yaml",
        "journal.yaml.tmp-0123456789abcdef",
    ] {
        std::fs::write(d.path().join(nom), b"pas une session").unwrap();
    }
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(etats.len(), 1, "{etats:?}");
    assert_eq!(etat_de(&etats, &chemin).etat, Etat::Intacte);
}

#[test]
fn une_relance_tourne_l_index_et_garde_la_chaine() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let premiere = session_close(d.path(), &jeu, &mut index, ouverture());
    drop(index);
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index relancé");
    let seconde = session_close(
        d.path(),
        &jeu,
        &mut index,
        ouverture() + Duration::from_secs(60),
    );
    let tournes: Vec<String> = std::fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with("index-"))
        .collect();
    assert_eq!(tournes.len(), 1, "{tournes:?}");
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(etats.len(), 2, "{etats:?}");
    assert_eq!(etat_de(&etats, &premiere).etat, Etat::Intacte);
    assert_eq!(etat_de(&etats, &seconde).etat, Etat::Intacte);
}

#[test]
fn un_index_tourne_supprime_se_voit() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let premiere = session_close(d.path(), &jeu, &mut index, ouverture());
    drop(index);
    let _index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index relancé");
    let tourne = std::fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("index-")
        })
        .expect("index tourné");
    std::fs::remove_file(&tourne).unwrap();
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    let idx = etat_de(&etats, &tourne);
    assert_eq!(idx.id, ID_INDEX);
    assert_eq!(idx.etat, Etat::Alteree("missing".into()));
    // Ce qu'il notait est perdu avec lui.
    assert_eq!(
        etat_de(&etats, &premiere).etat,
        Etat::Alteree("not in index".into())
    );
}

/// La fin de chaque lot d'un `.avj`, en octets depuis le début du fichier.
fn limites_de_lots(chemin: &Path) -> Vec<u64> {
    let octets = std::fs::read(chemin).unwrap();
    let mut pos = super::format::TAILLE_ENTETE;
    let mut limites = vec![pos as u64];
    while pos + 4 <= octets.len() {
        let n = u32::from_le_bytes(octets[pos..pos + 4].try_into().unwrap()) as usize;
        pos += 4 + n;
        limites.push(pos as u64);
    }
    limites
}

#[test]
fn un_index_tourne_raccourci_se_voit() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let _ = session_close(d.path(), &jeu, &mut index, ouverture());
    drop(index);
    let _index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index relancé");
    let tourne = std::fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("index-")
        })
        .expect("index tourné");
    // Le dernier lot de l'ancien index retiré net : la chaîne d'index le
    // voit, puisque le suivant a noté son sceau final.
    let r = index::relire_index(&tourne, &jeu.cles).unwrap();
    assert!(r.dernier_sceau.seq >= 2);
    let limites = limites_de_lots(&tourne);
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(&tourne)
        .unwrap();
    f.set_len(limites[limites.len() - 2]).unwrap();
    drop(f);
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    let idx = etat_de(&etats, &tourne);
    assert_eq!(idx.id, ID_INDEX);
    assert_eq!(
        idx.etat,
        Etat::Alteree("does not match the seal recorded by the next index".into())
    );
}

#[test]
fn l_index_qui_depasse_64_mio_tourne_en_gardant_la_chaine() {
    assert_eq!(SEUIL_ROTATION, 64 << 20);
    let d = bac();
    let jeu = cles::ephemere();
    let mut index =
        Index::ouvrir_avec_seuil(d.path(), &jeu, Provenance::Ephemere, 2_000).expect("index");
    let mut e = ouvrir_session(d.path(), &jeu, &mut index, ouverture());
    for _ in 0..30 {
        lots(&mut e, 1);
        sceller(&mut e, &mut index);
    }
    let id = e.id().to_owned();
    let fin = e.clore("closed").unwrap();
    index.close(&id, fin.sceau);
    index.vider().unwrap();

    let tournes: Vec<PathBuf> = std::fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("index-")
        })
        .collect();
    assert!(tournes.len() >= 2, "{tournes:?}");
    let jour = crate::enregistrement::horodatage(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )[..8]
        .to_owned();
    assert!(tournes
        .iter()
        .any(|p| p.file_name().unwrap().to_str().unwrap() == format!("index-{jour}.avj")));

    // Le premier événement du courant rappelle l'empreinte finale du
    // précédent, qui est clos.
    let courant = index::relire_index(&d.path().join("index.avj"), &jeu.cles).unwrap();
    let Evenement::IndexOpened {
        previous: Some(file),
        seq,
        chain,
        ..
    } = &courant.evenements[0]
    else {
        panic!("premier événement : {:?}", courant.evenements[0]);
    };
    let precedent = index::relire_index(&d.path().join(file), &jeu.cles).unwrap();
    assert_eq!(precedent.etat, Etat::Intacte);
    assert_eq!(*seq, Some(precedent.dernier_sceau.seq));
    assert_eq!(
        chain.as_deref(),
        Some(
            data_encoding::HEXLOWER
                .encode(&precedent.dernier_sceau.chain)
                .as_str()
        )
    );

    // Les sceaux répartis sur plusieurs fichiers d'index valent toujours.
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(etats.len(), 1, "{etats:?}");
    assert_eq!(etat_de(&etats, &fin.chemin).etat, Etat::Intacte);
}

#[test]
fn l_index_porte_l_identifiant_nul_et_se_relit() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let _ = session_close(d.path(), &jeu, &mut index, ouverture());
    let r = index::relire_index(&d.path().join("index.avj"), &jeu.cles).unwrap();
    assert_eq!(r.id, ID_INDEX);
    assert_eq!(ID_INDEX, "0".repeat(32));
    assert_eq!(r.etat, Etat::Tronquee, "l'index courant reste ouvert");
    assert!(r
        .evenements
        .iter()
        .any(|e| matches!(e, Evenement::Seal { .. })));
    // Le contenu est en anglais, champs et étiquettes compris.
    let json = serde_json::to_string(&r.evenements[0]).unwrap();
    assert!(json.starts_with(r#"{"k":"index_opened","ts":""#), "{json}");
    assert!(
        !json.contains("previous"),
        "le premier index ne cite personne : {json}"
    );
    let json = serde_json::to_string(&r.evenements[1]).unwrap();
    assert!(
        json.starts_with(r#"{"k":"session_opened","ts":""#),
        "{json}"
    );
}

#[test]
fn la_purge_retire_les_vieilles_sessions_et_le_note_dans_l_index() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let maintenant = ouverture();
    let vieille = session_close(
        d.path(),
        &jeu,
        &mut index,
        maintenant - Duration::from_secs(400 * JOUR),
    );
    let recente = session_close(
        d.path(),
        &jeu,
        &mut index,
        maintenant - Duration::from_secs(10 * JOUR),
    );
    let n = purger(d.path(), &mut index, 365, maintenant).expect("purge");
    assert_eq!(n, 1);
    assert!(!vieille.exists());
    assert!(recente.exists());
    // Son répertoire de mois, vide, part avec elle.
    assert!(!vieille.parent().unwrap().exists());
    let purgees: Vec<String> = evenements_d_index(d.path(), &jeu)
        .iter()
        .filter_map(|e| match e {
            Evenement::Purged { file, .. } => Some(file.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(purgees.len(), 1);
    // L'index note le chemin relatif avec des « / » sur tous les systèmes ;
    // sous Windows, le chemin du fichier en porte des « \ ».
    assert!(
        vieille
            .to_str()
            .unwrap()
            .replace('\\', "/")
            .ends_with(&purgees[0]),
        "{purgees:?}"
    );
}

#[test]
fn une_session_purgee_n_est_pas_alteree() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let maintenant = ouverture();
    let vieille = session_close(
        d.path(),
        &jeu,
        &mut index,
        maintenant - Duration::from_secs(400 * JOUR),
    );
    let recente = session_close(d.path(), &jeu, &mut index, maintenant);
    purger(d.path(), &mut index, 365, maintenant).expect("purge");
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert!(etats.iter().all(|s| s.fichier != vieille), "{etats:?}");
    assert_eq!(etats.len(), 1, "{etats:?}");
    assert_eq!(etat_de(&etats, &recente).etat, Etat::Intacte);
}

/// La date du nom n'est pas authentifiée : une session récente renommée à
/// une vieille date ne doit pas être effacée (et notée purgée) pour autant.
#[test]
fn une_session_renommee_a_une_vieille_date_n_est_pas_purgee() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let maintenant = ouverture();
    let chemin = session_close(d.path(), &jeu, &mut index, maintenant);
    let nom = chemin.file_name().unwrap().to_str().unwrap();
    let ancien = chemin.with_file_name(nom.replacen("20300314", "20200314", 1));
    std::fs::rename(&chemin, &ancien).unwrap();
    assert_eq!(purger(d.path(), &mut index, 365, maintenant).unwrap(), 0);
    assert!(ancien.exists());
}

/// L'index courant, les clés et les réglages restent ; l'index tourné du
/// premier lancement, sans session et échu, est élagué, et la chaîne reste
/// saine.
#[test]
fn la_purge_ne_touche_ni_aux_cles_ni_a_l_index_courant_ni_aux_reglages() {
    let d = bac();
    let jeu = cles::ephemere();
    let index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    drop(index);
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index relancé");
    let maintenant = SystemTime::now() + Duration::from_secs(20 * 365 * JOUR);
    for nom in ["keys.avk", "journal.yaml"] {
        std::fs::write(d.path().join(nom), b"x").unwrap();
    }
    let vieux_tmp = d.path().join("keys.avk.tmp-0123456789abcdef");
    let tmp_recent = d.path().join("keys.avk.tmp-fedcba9876543210");
    std::fs::write(&vieux_tmp, b"x").unwrap();
    std::fs::write(&tmp_recent, b"x").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&vieux_tmp)
        .unwrap()
        .set_modified(maintenant - Duration::from_secs(2 * JOUR))
        .unwrap();
    std::fs::File::options()
        .write(true)
        .open(&tmp_recent)
        .unwrap()
        .set_modified(maintenant - Duration::from_secs(3600))
        .unwrap();
    let avant: Vec<String> = std::fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with("index"))
        .collect();
    assert_eq!(avant.len(), 2, "{avant:?}");

    assert_eq!(purger(d.path(), &mut index, 30, maintenant).unwrap(), 0);
    for nom in ["keys.avk", "journal.yaml", index::NOM_INDEX] {
        assert!(d.path().join(nom).exists(), "{nom}");
    }
    assert!(
        avant
            .iter()
            .all(|n| n == index::NOM_INDEX || !d.path().join(n).exists()),
        "l'index tourné vide et échu est élagué : {avant:?}"
    );
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert!(raisons_d_index(&etats).is_empty(), "{etats:?}");
    assert!(!vieux_tmp.exists(), "temporaire orphelin de plus d'un jour");
    assert!(
        tmp_recent.exists(),
        "temporaire d'une écriture peut-être en cours"
    );
}

#[test]
fn l_espace_occupe_compte_tous_les_fichiers_du_journal() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let chemin = session_close(d.path(), &jeu, &mut index, ouverture());
    std::fs::write(d.path().join("keys.avk"), [0u8; 100]).unwrap();
    let attendu = std::fs::metadata(&chemin).unwrap().len()
        + std::fs::metadata(d.path().join("index.avj")).unwrap().len()
        + 100;
    assert_eq!(espace_occupe(d.path()), attendu);
    assert_eq!(espace_occupe(&d.path().join("absent")), 0);
}

#[test]
fn les_reglages_absents_valent_30_jours_sur_un_journal_neuf() {
    let d = bac();
    assert_eq!(reglages::lire(d.path()).retention_jours, 30);
    assert_eq!(Reglages::default().retention_jours, 30);
    // Un fichier illisible ne fait pas tomber la rétention à zéro.
    std::fs::write(d.path().join("journal.yaml"), "retention_days: [oups\n").unwrap();
    assert_eq!(reglages::lire(d.path()).retention_jours, 30);
}

/// Un journal qui porte déjà des sessions sans `journal.yaml` vient d'une
/// version qui gardait un an : fichier absent ou abîmé, la purge ne se
/// raccourcit pas.
#[test]
fn un_journal_d_avant_sans_fichier_garde_un_an() {
    let d = bac();
    std::fs::create_dir_all(d.path().join("2026")).unwrap();
    std::fs::write(d.path().join("2026").join("s.avj"), b"x").unwrap();
    assert_eq!(reglages::lire(d.path()), Reglages::d_avant());
    // Abîmé, il ne dit plus si l'on avait coupé l'enregistrement, ni pour quels
    // hôtes : rien ne s'enregistre, et le fichier reste à réparer.
    let abime = "record_sessions: false\nunrecorded_hosts: prod-db\n";
    std::fs::write(d.path().join("journal.yaml"), abime).unwrap();
    let lu = reglages::lire(d.path());
    assert_eq!(lu.retention_jours, 365);
    assert!(!lu.enregistre("prod-db") && !lu.enregistre("web"));
    reglages::figer_l_existant(d.path()).unwrap();
    assert_eq!(
        std::fs::read_to_string(d.path().join("journal.yaml")).unwrap(),
        abime
    );
}

/// Au lancement, les défauts d'avant d'un journal qui en dépend sont écrits :
/// la dernière session purgée, ils tiennent encore. Un journal neuf, ou un
/// fichier qui dit déjà tout, n'est pas touché.
#[test]
fn les_defauts_d_avant_sont_figes_une_fois() {
    let neuf = bac();
    reglages::figer_l_existant(neuf.path()).unwrap();
    assert!(!neuf.path().join("journal.yaml").exists());

    let d = bac();
    let session = d.path().join("s.avj");
    std::fs::write(&session, b"x").unwrap();
    reglages::figer_l_existant(d.path()).unwrap();
    std::fs::remove_file(&session).unwrap();
    assert_eq!(reglages::lire(d.path()), Reglages::d_avant());

    // Une clé qui manque : le fichier d'une version d'avant, complété.
    let partiel = bac();
    std::fs::write(partiel.path().join("journal.yaml"), "retention_days: 90\n").unwrap();
    reglages::figer_l_existant(partiel.path()).unwrap();
    let texte = std::fs::read_to_string(partiel.path().join("journal.yaml")).unwrap();
    assert!(texte.contains("record_sessions: true"), "{texte}");
    assert!(texte.contains("retention_days: 90"), "{texte}");

    // Un fichier complet n'est pas réécrit, même coupé et à 30 jours.
    let complet = bac();
    let dit = "record_sessions: false\nretention_days: 30\n# à la main\n";
    std::fs::write(complet.path().join("journal.yaml"), dit).unwrap();
    reglages::figer_l_existant(complet.path()).unwrap();
    assert_eq!(
        std::fs::read_to_string(complet.path().join("journal.yaml")).unwrap(),
        dit
    );
}

#[test]
fn une_retention_hors_bornes_est_ramenee() {
    let d = bac();
    for (ecrit, lu) in [
        ("0", 30),
        ("-5", 30),
        ("29", 30),
        ("30", 30),
        ("3650", 3650),
        ("3651", 3650),
        ("99999999999", 3650),
    ] {
        std::fs::write(
            d.path().join("journal.yaml"),
            format!("retention_days: {ecrit}\n"),
        )
        .unwrap();
        assert_eq!(reglages::lire(d.path()).retention_jours, lu, "{ecrit}");
    }
}

#[test]
fn les_reglages_ecrits_se_relisent() {
    let d = bac();
    reglages::ecrire(
        d.path(),
        &Reglages {
            retention_jours: 90,
            ..Reglages::default()
        },
    )
    .unwrap();
    assert_eq!(reglages::lire(d.path()).retention_jours, 90);
    let texte = std::fs::read_to_string(d.path().join("journal.yaml")).unwrap();
    assert!(texte.contains("retention_days: 90"), "{texte}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(d.path().join("journal.yaml"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // Une valeur hors bornes est ramenée avant d'être écrite.
    reglages::ecrire(
        d.path(),
        &Reglages {
            retention_jours: 10,
            ..Reglages::default()
        },
    )
    .unwrap();
    assert_eq!(reglages::lire(d.path()).retention_jours, 30);
}

/// Un `journal.yaml` qui porte une clé inconnue se relit sans erreur, rétention
/// gardée, et la clé inconnue disparaît à la prochaine écriture. Une clé
/// inconnue au contenu imbriqué ne fait pas non plus tomber la rétention.
#[test]
fn une_cle_inconnue_de_journal_yaml_est_ignoree_puis_effacee() {
    let d = bac();
    let chemin = d.path().join("journal.yaml");
    std::fs::write(&chemin, "retention_days: 90\ncle_inconnue_enabled: true\n").unwrap();
    assert_eq!(
        reglages::lire(d.path()),
        Reglages {
            retention_jours: 90,
            ..Reglages::d_avant()
        }
    );
    reglages::ecrire(d.path(), &reglages::lire(d.path())).unwrap();
    let texte = std::fs::read_to_string(&chemin).unwrap();
    assert!(!texte.contains("cle_inconnue"), "{texte}");
    assert!(texte.contains("retention_days: 90"), "{texte}");
    std::fs::write(
        &chemin,
        "reglage_inconnu:\n  niveau: inconnu\n  liste: [1, 2]\nretention_days: 120\n",
    )
    .unwrap();
    assert_eq!(reglages::lire(d.path()).retention_jours, 120);
}

/// L'enregistrement est coupé par défaut sur un journal neuf. Le fichier
/// d'une version qui n'avait pas d'interrupteur enregistrait : rien ne change
/// pour qui met à jour.
#[test]
fn l_enregistrement_est_coupe_par_defaut_sauf_journal_d_avant() {
    let d = bac();
    assert!(!reglages::lire(d.path()).enregistre("web"));
    std::fs::write(d.path().join("journal.yaml"), "retention_days: 90\n").unwrap();
    let r = reglages::lire(d.path());
    assert!(r.enregistrer && r.hotes_non_enregistres.is_empty());
    assert!(r.enregistre("web"));
    // Sans la durée : un an, comme avant.
    std::fs::write(d.path().join("journal.yaml"), "record_sessions: false\n").unwrap();
    assert_eq!(reglages::lire(d.path()).retention_jours, 365);
}

/// Coupé pour tous, ou pour un hôte seulement : la décision se relit telle
/// qu'elle a été écrite, et l'exception d'un hôte n'en touche aucun autre.
#[test]
fn l_interrupteur_et_les_hotes_non_enregistres_se_relisent() {
    let d = bac();
    let mut r = Reglages {
        enregistrer: true,
        ..Reglages::default()
    };
    r.hotes_non_enregistres.insert("prod".to_owned());
    reglages::ecrire(d.path(), &r).unwrap();
    let lu = reglages::lire(d.path());
    assert_eq!(lu, r);
    assert!(!lu.enregistre("prod"));
    assert!(lu.enregistre("prod2"));
    assert!(lu.enregistre("autre"));
    let texte = std::fs::read_to_string(d.path().join("journal.yaml")).unwrap();
    assert!(texte.contains("record_sessions: true"), "{texte}");
    assert!(texte.contains("prod"), "{texte}");

    r.enregistrer = false;
    reglages::ecrire(d.path(), &r).unwrap();
    let lu = reglages::lire(d.path());
    assert!(!lu.enregistre("autre"));
    assert!(!lu.enregistre("prod"));
    // La durée de conservation n'a pas bougé.
    assert_eq!(lu.retention_jours, reglages::RETENTION_DEFAUT);
}

/// Un alias vide, à caractère de contrôle ou démesuré, écrit à la main, est
/// écarté à la lecture comme à l'écriture ; le reste du fichier tient.
#[test]
fn un_alias_impossible_est_ecarte_sans_perdre_le_reste() {
    let d = bac();
    let long = "a".repeat(reglages::ALIAS_MAX + 1);
    std::fs::write(
        d.path().join("journal.yaml"),
        format!(
            "retention_days: 90\nrecord_sessions: false\nunrecorded_hosts:\n  - \"\"\n  - \"a\\u0007b\"\n  - {long}\n  - bon\n"
        ),
    )
    .unwrap();
    let r = reglages::lire(d.path());
    assert_eq!(r.retention_jours, 90);
    assert!(!r.enregistrer);
    assert_eq!(r.hotes_non_enregistres.iter().collect::<Vec<_>>(), ["bon"]);
    assert!(!reglages::alias_valide("x\ny"));
    assert!(reglages::alias_valide("serveur-1"));
}

#[test]
fn synchroniser_rend_la_session_durable_et_ne_fait_rien_en_memoire() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut e = Ecrivain::creer_fichier(d.path(), cle(&jeu), ouverture()).unwrap();
    e.noter(out(0, "x"));
    e.vider().unwrap();
    e.synchroniser().unwrap();
    let mut m =
        Ecrivain::creer(d.path(), cle(&jeu), ouverture(), Box::new(std::io::sink())).unwrap();
    m.noter(out(0, "x"));
    m.vider().unwrap();
    m.synchroniser().unwrap();
}

#[test]
fn l_horodatage_iso_est_en_utc_a_la_milliseconde() {
    assert_eq!(ts_iso(ouverture()), "2030-03-14T14:30:12.000Z");
    assert_eq!(
        ts_iso(ouverture() + Duration::from_millis(1_234)),
        "2030-03-14T14:30:13.234Z"
    );
    assert_eq!(ts_iso(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
}

// La tête de l'index dans le trousseau, le verrou d'instance, la purge qui ne
// se fie pas au nom.

/// Les raisons d'alerte au niveau des fichiers d'index.
fn raisons_d_index(etats: &[EtatSession]) -> Vec<String> {
    etats
        .iter()
        .filter(|s| s.id == ID_INDEX)
        .filter_map(|s| match &s.etat {
            Etat::Alteree(r) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

const PLUS_COURT: &str = "index shorter than the head recorded in the keyring";
const INTROUVABLE: &str = "no index file carries the id recorded as head in the keyring";

/// Une alerte « tête introuvable » : elle cite l'identifiant cherché et
/// désigne la racine du journal, pas un fichier qui existe.
fn tete_introuvable(etats: &[EtatSession], dir: &Path) -> bool {
    etats.iter().any(|s| {
        s.id == ID_INDEX
            && s.fichier == dir
            && matches!(&s.etat, Etat::Alteree(r) if r.starts_with(INTROUVABLE))
    })
}

/// Avash arrêté, quelqu'un sans la clé coupe l'index courant juste après son
/// premier lot et supprime une session du dernier lancement : sans la tête du
/// trousseau, il ne resterait rien à voir.
#[test]
fn couper_l_index_courant_apres_son_premier_lot_se_voit() {
    let garde = crate::testutil::temp_home();
    let dir = garde.dir().join("journal-sessions");
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(&dir, &jeu, Provenance::Trousseau).expect("index");
    let chemin = session_close(&dir, &jeu, &mut index, ouverture());
    drop(index);
    let courant = dir.join("index.avj");
    let limites = limites_de_lots(&courant);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&courant)
        .unwrap()
        .set_len(limites[1])
        .unwrap();
    std::fs::remove_file(&chemin).unwrap();

    let etats = index::verifier(&dir, &jeu, Provenance::Trousseau).unwrap();
    assert!(
        raisons_d_index(&etats).contains(&PLUS_COURT.to_owned()),
        "{etats:?}"
    );
    // Sans trousseau, la fenêtre aveugle est tout le dernier lancement : rien.
    let sans = index::verifier(&dir, &jeu, Provenance::Ephemere).unwrap();
    assert!(sans.is_empty(), "{sans:?}");

    // La relance remplace la tête, mais l'écart est noté avant, dans l'index.
    let index = Index::ouvrir(&dir, &jeu, Provenance::Trousseau).expect("relance");
    let etats = index::verifier(&dir, &jeu, Provenance::Trousseau).unwrap();
    assert!(
        raisons_d_index(&etats).contains(&PLUS_COURT.to_owned()),
        "{etats:?}"
    );
    drop(index);
}

#[test]
fn supprimer_l_index_courant_se_voit() {
    let garde = crate::testutil::temp_home();
    let dir = garde.dir().join("journal-sessions");
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(&dir, &jeu, Provenance::Trousseau).expect("index");
    let chemin = session_close(&dir, &jeu, &mut index, ouverture());
    drop(index);
    std::fs::remove_file(dir.join("index.avj")).unwrap();
    std::fs::remove_file(&chemin).unwrap();

    let etats = index::verifier(&dir, &jeu, Provenance::Trousseau).unwrap();
    assert!(tete_introuvable(&etats, &dir), "{etats:?}");

    let index = Index::ouvrir(&dir, &jeu, Provenance::Trousseau).expect("relance");
    let etats = index::verifier(&dir, &jeu, Provenance::Trousseau).unwrap();
    assert!(tete_introuvable(&etats, &dir), "{etats:?}");
    drop(index);
}

#[test]
fn un_arret_propre_puis_des_relances_restent_sains() {
    let garde = crate::testutil::temp_home();
    let dir = garde.dir().join("journal-sessions");
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(&dir, &jeu, Provenance::Trousseau).expect("index");
    let a = session_close(&dir, &jeu, &mut index, ouverture());
    index.fermer().expect("arrêt propre");
    // L'index fermé est clos par `end`.
    assert_eq!(
        index::relire_index(&dir.join("index.avj"), &jeu.cles)
            .unwrap()
            .etat,
        Etat::Intacte
    );
    let mut index = Index::ouvrir(&dir, &jeu, Provenance::Trousseau).expect("relance");
    let b = session_close(
        &dir,
        &jeu,
        &mut index,
        ouverture() + Duration::from_secs(60),
    );
    // Un plantage, cette fois : la tête de la dernière clôture reste vraie.
    drop(index);
    let index = Index::ouvrir(&dir, &jeu, Provenance::Trousseau).expect("relance");
    let etats = index::verifier(&dir, &jeu, Provenance::Trousseau).unwrap();
    assert_eq!(etats.len(), 2, "{etats:?}");
    assert_eq!(etat_de(&etats, &a).etat, Etat::Intacte);
    assert_eq!(etat_de(&etats, &b).etat, Etat::Intacte);
    let tete = crate::secrets::charger(index::COMPTE_TETE)
        .unwrap()
        .expect("tête rangée");
    assert!(
        tete.contains("\"seq\":1"),
        "la tête suit l'index publié : {}",
        tete.as_str()
    );
    drop(index);
}

/// Deux instances d'Avash sur le même journal : la seconde aurait tourné
/// l'index de la première.
#[test]
fn une_seconde_instance_ne_prend_pas_le_journal() {
    let d = bac();
    let jeu = cles::ephemere();
    let premiere = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let seconde = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere);
    assert!(
        matches!(seconde, Err(ErreurIndex::TenuParUneAutreInstance)),
        "{seconde:?}"
    );
    drop(premiere);
    Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("verrou rendu");
}

/// Un index tourné abîmé ne rend pas inconnues les sessions qu'il notait : la
/// purge les daterait sinon par leur nom, choisi par l'attaquant, les
/// effacerait et écrirait un `purged` authentifié.
#[test]
fn un_index_tourne_abime_ne_fait_pas_purger_par_la_date_du_nom() {
    let d = bac();
    let jeu = cles::ephemere();
    let maintenant = ouverture();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let recente = session_close(
        d.path(),
        &jeu,
        &mut index,
        maintenant - Duration::from_secs(10 * JOUR),
    );
    drop(index);
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("relance");
    let tourne = std::fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("index-")
        })
        .expect("index tourné");
    let mut octets = std::fs::read(&tourne).unwrap();
    octets[super::format::TAILLE_ENTETE + 4 + 3] ^= 0x40;
    std::fs::write(&tourne, &octets).unwrap();
    let nom = recente.file_name().unwrap().to_str().unwrap().to_owned();
    let vieillie = recente.with_file_name(format!("20201128{}", &nom[8..]));
    std::fs::rename(&recente, &vieillie).unwrap();

    assert_eq!(purger(d.path(), &mut index, 365, maintenant).unwrap(), 0);
    assert!(
        vieillie.exists(),
        "une session inconnue de l'index n'est jamais purgée"
    );
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).unwrap();
    assert!(
        etats
            .iter()
            .any(|s| s.fichier == tourne && s.id == ID_INDEX),
        "{etats:?}"
    );
    assert_eq!(
        etat_de(&etats, &vieillie).etat,
        Etat::Alteree("not in index".into())
    );
}

/// Une chaîne rompue (index du milieu supprimé) ne doit pas rendre inconnues
/// les sessions des index plus anciens, qui restent lisibles.
#[test]
fn un_index_hors_de_la_chaine_garde_ses_sessions_connues() {
    let d = bac();
    let jeu = cles::ephemere();
    let maintenant = ouverture();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let vieille = session_close(
        d.path(),
        &jeu,
        &mut index,
        maintenant - Duration::from_secs(400 * JOUR),
    );
    drop(index);
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("relance");
    let recente = session_close(d.path(), &jeu, &mut index, maintenant);
    drop(index);
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("relance");
    // Le second tourné (rang le plus haut) est celui du deuxième lancement.
    let mut tournes: Vec<String> = std::fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with("index-"))
        .collect();
    tournes.sort_by_key(|n| index::ordre_du_nom(n));
    assert_eq!(tournes.len(), 2, "{tournes:?}");
    std::fs::remove_file(d.path().join(&tournes[1])).unwrap();

    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).unwrap();
    assert_eq!(etat_de(&etats, &vieille).etat, Etat::Intacte);
    assert_eq!(
        etat_de(&etats, &recente).etat,
        Etat::Alteree("not in index".into())
    );
    assert_eq!(
        etat_de(&etats, &d.path().join(&tournes[1])).etat,
        Etat::Alteree("missing".into())
    );
    assert_eq!(
        etat_de(&etats, &d.path().join(&tournes[0])).etat,
        Etat::Alteree("not in index chain".into())
    );
    // La vieille session, connue par l'index orphelin, se purge toujours ;
    // la récente, inconnue, reste.
    assert_eq!(purger(d.path(), &mut index, 365, maintenant).unwrap(), 1);
    assert!(!vieille.exists());
    assert!(recente.exists());
}

#[test]
fn un_ts_illisible_n_est_pas_une_date_de_1970() {
    let evenements = vec![Evenement::SessionOpened {
        ts: "pas une date".into(),
        id: "ab".repeat(16),
        file: "2030/03/x.avj".into(),
    }];
    let r = index::registre(&evenements);
    let t = r.get(&"ab".repeat(16)).expect("trace");
    assert_eq!(t.ouverte.as_ref().map(|(s, _)| *s), Some(None));
}

#[test]
fn l_ordre_des_rotations_est_numerique() {
    let o = index::ordre_du_nom;
    assert!(o("index-20300314-10.avj") > o("index-20300314-9.avj"));
    assert!(o("index-20300314-2.avj") > o("index-20300314.avj"));
    assert!(o("index-20300315.avj") > o("index-20300314-99.avj"));
    assert!(o("index-n-importe-quoi.avj") < o("index-20300314.avj"));
}

/// Sans `index.avj`, la tête de la chaîne se retrouve parmi douze index tournés
/// le même jour : `-10` et `-11` ne passent pas avant `-9`.
#[test]
fn sans_index_courant_la_chaine_repart_du_dernier_tourne() {
    let d = bac();
    let jeu = cles::ephemere();
    for _ in 0..12 {
        drop(Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index"));
    }
    std::fs::remove_file(d.path().join("index.avj")).unwrap();
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).unwrap();
    assert_eq!(
        raisons_d_index(&etats),
        vec!["missing".to_owned()],
        "{etats:?}"
    );
    // L'ouverture suivante cite ce même dernier tourné : chaîne entière.
    drop(Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("relance"));
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).unwrap();
    assert!(etats.is_empty(), "{etats:?}");
}

/// Plusieurs lancements, puis un retour en arrière de la chaîne : les index les
/// plus récents retirés, un ancien tourné renommé en `index.avj`. La chaîne qui
/// reste est cohérente ; seule la tête du trousseau la sait trop courte.
fn trois_lancements(dir: &Path, jeu: &JeuDeCles) -> Vec<PathBuf> {
    let mut sessions = Vec::new();
    for i in 0..3u64 {
        let mut index = Index::ouvrir(dir, jeu, Provenance::Trousseau).expect("index");
        sessions.push(session_close(
            dir,
            jeu,
            &mut index,
            ouverture() + Duration::from_secs(60 * i),
        ));
        index.fermer().expect("arrêt propre");
    }
    sessions
}

/// Les index tournés, du plus ancien au plus récent.
fn tournes_par_ordre(dir: &Path) -> Vec<String> {
    let mut t: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with("index-"))
        .collect();
    t.sort_by_key(|n| index::ordre_du_nom(n));
    t
}

#[test]
fn un_retour_en_arriere_de_la_chaine_se_voit_par_la_tete() {
    let garde = crate::testutil::temp_home();
    let dir = garde.dir().join("journal-sessions");
    let jeu = cles::ephemere();
    let sessions = trois_lancements(&dir, &jeu);
    let tournes = tournes_par_ordre(&dir);
    assert_eq!(tournes.len(), 2, "{tournes:?}");
    // Le troisième lancement (index.avj) et le deuxième retirés, avec leurs
    // sessions ; le premier tourné remis en tête.
    std::fs::remove_file(dir.join("index.avj")).unwrap();
    std::fs::remove_file(dir.join(&tournes[1])).unwrap();
    std::fs::rename(dir.join(&tournes[0]), dir.join("index.avj")).unwrap();
    for s in &sessions[1..] {
        std::fs::remove_file(s).unwrap();
    }

    // Sans ancre hors du disque, la chaîne raccourcie paraît saine.
    let sans = index::verifier(&dir, &jeu, Provenance::Ephemere).unwrap();
    assert_eq!(sans.len(), 1, "{sans:?}");
    assert_eq!(etat_de(&sans, &sessions[0]).etat, Etat::Intacte);

    let etats = index::verifier(&dir, &jeu, Provenance::Trousseau).unwrap();
    assert!(tete_introuvable(&etats, &dir), "{etats:?}");
    // La relance note l'écart avant de remplacer la tête.
    let index = Index::ouvrir(&dir, &jeu, Provenance::Trousseau).expect("relance");
    let etats = index::verifier(&dir, &jeu, Provenance::Trousseau).unwrap();
    assert!(tete_introuvable(&etats, &dir), "{etats:?}");
    drop(index);
}

#[test]
fn un_retour_en_arriere_qui_garde_les_index_recents_sous_d_autres_noms_se_voit() {
    let garde = crate::testutil::temp_home();
    let dir = garde.dir().join("journal-sessions");
    let jeu = cles::ephemere();
    trois_lancements(&dir, &jeu);
    let tournes = tournes_par_ordre(&dir);
    // Les deux récents gardés, mais sous des noms d'index tournés plus
    // anciens ; le premier remis en tête.
    std::fs::rename(dir.join("index.avj"), dir.join("index-20200102.avj")).unwrap();
    std::fs::rename(dir.join(&tournes[1]), dir.join("index-20200101.avj")).unwrap();
    std::fs::rename(dir.join(&tournes[0]), dir.join("index.avj")).unwrap();

    for provenance in [Provenance::Ephemere, Provenance::Trousseau] {
        let etats = index::verifier(&dir, &jeu, provenance).unwrap();
        for nom in ["index-20200101.avj", "index-20200102.avj"] {
            assert_eq!(
                etat_de(&etats, &dir.join(nom)).etat,
                Etat::Alteree("not in index chain".into()),
                "{provenance:?} : {etats:?}"
            );
        }
    }
    // Cachés hors des noms d'index, ils ne se voient plus que par la tête.
    std::fs::rename(dir.join("index-20200102.avj"), dir.join("sauvegarde.bak")).unwrap();
    std::fs::rename(dir.join("index-20200101.avj"), dir.join("autre.bak")).unwrap();
    let etats = index::verifier(&dir, &jeu, Provenance::Trousseau).unwrap();
    assert!(tete_introuvable(&etats, &dir), "{etats:?}");
}

/// Un NFS sans gestionnaire de verrous rend `ENOLCK` : le journal continue
/// sans garde au lieu de s'éteindre. Le verrou tenu par une autre instance,
/// lui, n'est pas une erreur de cette sorte.
#[test]
fn un_systeme_sans_verrous_n_eteint_pas_le_journal() {
    use std::io::{Error, ErrorKind};
    assert!(index::verrou_impossible_ici(&Error::from(
        ErrorKind::Unsupported
    )));
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let enolck = if cfg!(target_os = "linux") { 37 } else { 77 };
        assert!(index::verrou_impossible_ici(&Error::from_raw_os_error(
            enolck
        )));
    }
    assert!(!index::verrou_impossible_ici(&Error::from(
        ErrorKind::WouldBlock
    )));
    assert!(!index::verrou_impossible_ici(&Error::from(
        ErrorKind::PermissionDenied
    )));
}

/// Dans 400 jours, à partir d'aujourd'hui : les index tournés aujourd'hui
/// (leur nom porte la date du jour réel) sont alors échus.
fn dans_400_jours() -> SystemTime {
    SystemTime::now() + Duration::from_secs(400 * JOUR)
}

/// Un lancement : une session close ouverte à `quand`, puis l'arrêt.
fn un_lancement(dir: &Path, jeu: &JeuDeCles, quand: SystemTime) -> PathBuf {
    let mut index = Index::ouvrir(dir, jeu, Provenance::Ephemere).expect("index");
    let s = session_close(dir, jeu, &mut index, quand);
    index.fermer().expect("arrêt propre");
    s
}

/// Un index par lancement, jamais retiré, ferait grossir la chaîne sans fin. Un
/// index tourné dont toutes les sessions sont purgées part à la purge, noté
/// `index_purged` dans le courant, et la vérification reste saine.
#[test]
fn la_purge_elague_un_index_tourne_dont_toutes_les_sessions_sont_parties() {
    let d = bac();
    let jeu = cles::ephemere();
    let vieille = un_lancement(d.path(), &jeu, SystemTime::now());
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let tournes = tournes_par_ordre(d.path());
    assert_eq!(tournes.len(), 1, "{tournes:?}");
    let recente = session_close(d.path(), &jeu, &mut index, dans_400_jours());
    assert_eq!(
        purger(d.path(), &mut index, 365, dans_400_jours()).unwrap(),
        1
    );
    assert!(!vieille.exists());
    assert!(recente.exists());
    assert!(
        !d.path().join(&tournes[0]).exists(),
        "l'index tourné sans session restante est retiré"
    );
    let notes: Vec<String> = evenements_d_index(d.path(), &jeu)
        .iter()
        .filter_map(|e| match e {
            Evenement::IndexPurged { file, .. } => Some(file.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(notes, [tournes[0].clone()]);
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(etats.len(), 1, "{etats:?}");
    assert_eq!(etat_de(&etats, &recente).etat, Etat::Intacte);
    // Et après une relance, qui tourne l'index qui porte la note.
    drop(index);
    let _index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("relance");
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert!(raisons_d_index(&etats).is_empty(), "{etats:?}");
    assert_eq!(etat_de(&etats, &recente).etat, Etat::Intacte);
}

/// L'élagage ne couvre que ce qu'il a noté : après lui, un index tourné
/// supprimé à la main (ses sessions encore là) se voit toujours.
#[test]
fn apres_un_elagage_un_index_tourne_supprime_se_voit_encore() {
    let d = bac();
    let jeu = cles::ephemere();
    un_lancement(d.path(), &jeu, SystemTime::now());
    let gardee = un_lancement(d.path(), &jeu, dans_400_jours());
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let avant = tournes_par_ordre(d.path());
    assert_eq!(avant.len(), 2, "{avant:?}");
    purger(d.path(), &mut index, 365, dans_400_jours()).unwrap();
    assert_eq!(
        tournes_par_ordre(d.path()),
        [avant[1].clone()],
        "seul le plus ancien part"
    );
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert!(raisons_d_index(&etats).is_empty(), "{etats:?}");
    std::fs::remove_file(d.path().join(&avant[1])).unwrap();
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(
        etat_de(&etats, &d.path().join(&avant[1])).etat,
        Etat::Alteree("missing".into())
    );
    assert_eq!(
        etat_de(&etats, &gardee).etat,
        Etat::Alteree("not in index".into())
    );
}

/// Une note `index_purged` ne couvre un index manquant que si elle porte le
/// sceau même que son suivant cite. Forger une note demande la clé (elle est
/// chiffrée et chaînée dans l'index courant) ; même écrite par le détenteur
/// de la clé avec un autre sceau, elle ne cache pas la suppression.
#[test]
fn une_note_d_elagage_au_mauvais_sceau_ne_cache_pas_une_suppression() {
    let d = bac();
    let jeu = cles::ephemere();
    let session = un_lancement(d.path(), &jeu, dans_400_jours());
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let tourne = tournes_par_ordre(d.path()).remove(0);
    let id = evenements_d_index(d.path(), &jeu)
        .iter()
        .find_map(|e| match e {
            Evenement::IndexOpened {
                index,
                previous: None,
                ..
            } => Some(index.clone()),
            _ => None,
        })
        .expect("identifiant du premier index");
    index.index_retire(&id, &tourne, 1, &"0".repeat(64));
    index.vider().unwrap();
    std::fs::remove_file(d.path().join(&tourne)).unwrap();
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(
        etat_de(&etats, &d.path().join(&tourne)).etat,
        Etat::Alteree("missing".into())
    );
    assert_eq!(
        etat_de(&etats, &session).etat,
        Etat::Alteree("not in index".into())
    );
}

/// La purge n'efface pas une session encore en cours d'écriture dont
/// l'ouverture dépasse la rétention (une console laissée ouverte des
/// semaines) : les sessions que le fil écrit encore ne partent jamais.
#[test]
fn la_purge_ne_retire_jamais_une_session_en_cours() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let maintenant = ouverture();
    let mut vivante = ouvrir_session(
        d.path(),
        &jeu,
        &mut index,
        maintenant - Duration::from_secs(400 * JOUR),
    );
    sceller(&mut vivante, &mut index);
    let en_cours: std::collections::HashSet<String> =
        std::iter::once(vivante.id().to_owned()).collect();
    let n = super::purge::purger_sauf(d.path(), &mut index, 365, maintenant, &en_cours).unwrap();
    assert_eq!(n, 0);
    assert!(vivante.chemin().exists());
    assert!(!evenements_d_index(d.path(), &jeu)
        .iter()
        .any(|e| matches!(e, Evenement::Purged { .. })));
}

/// Le nombre de notes `index_purged` dans la chaîne.
fn notes_d_elagage(dir: &Path, jeu: &JeuDeCles) -> usize {
    evenements_d_index(dir, jeu)
        .iter()
        .filter(|e| matches!(e, Evenement::IndexPurged { .. }))
        .count()
}

/// Un index noté retiré dont l'effacement est refusé (antivirus ou indexeur
/// sous Windows ; ici, une racine en lecture seule) ne doit pas se lire « not
/// in index chain » pour toujours ni suspendre tout élagage. Il est reconnu à
/// sa note, sans alerte, et la purge suivante l'efface sans écrire de seconde
/// note.
#[cfg(unix)]
#[test]
fn un_index_note_retire_mais_reste_sur_le_disque_est_reefface_sans_alerte() {
    use std::os::unix::fs::PermissionsExt as _;
    let d = bac();
    let jeu = cles::ephemere();
    un_lancement(d.path(), &jeu, SystemTime::now());
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let tourne = tournes_par_ordre(d.path()).remove(0);
    let droits =
        |m| std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(m)).unwrap();
    droits(0o500);
    let n = purger(d.path(), &mut index, 365, dans_400_jours());
    droits(0o700);
    assert_eq!(n.unwrap(), 1);
    assert!(d.path().join(&tourne).exists(), "l'effacement a été refusé");
    assert_eq!(notes_d_elagage(d.path(), &jeu), 1);
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert!(raisons_d_index(&etats).is_empty(), "{etats:?}");
    purger(d.path(), &mut index, 365, dans_400_jours()).unwrap();
    assert!(
        !d.path().join(&tourne).exists(),
        "réeffacé à la purge suivante"
    );
    assert_eq!(notes_d_elagage(d.path(), &jeu), 1, "aucune seconde note");
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert!(raisons_d_index(&etats).is_empty(), "{etats:?}");
}

/// Même cas par un plantage entre la note et l'effacement : simulé en
/// remettant le fichier après l'élagage. La chaîne reste saine, et la purge
/// suivante l'efface.
#[test]
fn un_plantage_apres_la_note_d_elagage_laisse_une_chaine_saine() {
    let d = bac();
    let jeu = cles::ephemere();
    un_lancement(d.path(), &jeu, SystemTime::now());
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let tourne = tournes_par_ordre(d.path()).remove(0);
    let copie = std::fs::read(d.path().join(&tourne)).unwrap();
    purger(d.path(), &mut index, 365, dans_400_jours()).unwrap();
    assert!(!d.path().join(&tourne).exists());
    std::fs::write(d.path().join(&tourne), &copie).unwrap();
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert!(raisons_d_index(&etats).is_empty(), "{etats:?}");
    purger(d.path(), &mut index, 365, dans_400_jours()).unwrap();
    assert!(
        !d.path().join(&tourne).exists(),
        "réeffacé à la purge suivante"
    );
    assert_eq!(notes_d_elagage(d.path(), &jeu), 1);
}

/// `journal.yaml` n'est pas authentifié.
/// Une conservation forgée à 30 jours fait purger les vieilles sessions
/// (purge notée), mais l'index qui porte cette trace reste au moins un an.
#[test]
fn un_index_de_moins_d_un_an_n_est_jamais_elague_meme_a_30_jours() {
    let d = bac();
    let jeu = cles::ephemere();
    let vieille = un_lancement(d.path(), &jeu, SystemTime::now());
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let tourne = tournes_par_ordre(d.path()).remove(0);
    let dans_40_jours = SystemTime::now() + Duration::from_secs(40 * JOUR);
    assert_eq!(purger(d.path(), &mut index, 30, dans_40_jours).unwrap(), 1);
    assert!(
        !vieille.exists(),
        "la session de plus de 30 jours est purgée"
    );
    assert!(d.path().join(&tourne).exists(), "l'index de 40 jours reste");
    assert_eq!(notes_d_elagage(d.path(), &jeu), 0);
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert!(raisons_d_index(&etats).is_empty(), "{etats:?}");
}

/// L'index que nomme la tête du trousseau n'est jamais élagué, même échu et
/// sans session restante : ici la tête est restée sur le lancement
/// précédent (un rangement refusé par le trousseau).
#[test]
fn l_index_que_nomme_la_tete_n_est_jamais_elague() {
    let garde = crate::testutil::temp_home();
    let dir = garde.dir().join("journal-sessions");
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(&dir, &jeu, Provenance::Trousseau).expect("index");
    let vieille = session_close(&dir, &jeu, &mut index, SystemTime::now());
    index.fermer().expect("arrêt propre");
    let tete = crate::secrets::charger(index::COMPTE_TETE)
        .unwrap()
        .expect("tête rangée");
    let mut index = Index::ouvrir(&dir, &jeu, Provenance::Trousseau).expect("relance");
    crate::secrets::save(index::COMPTE_TETE, &tete).unwrap();
    let tourne = tournes_par_ordre(&dir).remove(0);
    assert_eq!(purger(&dir, &mut index, 365, dans_400_jours()).unwrap(), 1);
    assert!(!vieille.exists());
    assert!(dir.join(&tourne).exists(), "l'index de la tête reste");
    assert_eq!(notes_d_elagage(&dir, &jeu), 0);
    let etats = index::verifier(&dir, &jeu, Provenance::Trousseau).unwrap();
    assert!(raisons_d_index(&etats).is_empty(), "{etats:?}");
}

/// Un même élagage retire plusieurs index tournés d'un coup, et leur effacement
/// est refusé (racine en lecture seule) : tous sont reconnus à leur note, sans
/// quoi les plus anciens se liraient « not in index chain » pour toujours et
/// suspendraient l'élagage ; tous sont effacés à la purge suivante.
#[cfg(unix)]
fn plusieurs_index_notes_retires_restes_sur_le_disque(lancements: usize) {
    use std::os::unix::fs::PermissionsExt as _;
    let d = bac();
    let jeu = cles::ephemere();
    for _ in 0..lancements {
        un_lancement(d.path(), &jeu, SystemTime::now());
    }
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let tournes = tournes_par_ordre(d.path());
    assert_eq!(tournes.len(), lancements, "{tournes:?}");
    let droits =
        |m| std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(m)).unwrap();
    droits(0o500);
    let n = purger(d.path(), &mut index, 365, dans_400_jours());
    droits(0o700);
    assert_eq!(n.unwrap(), lancements);
    assert!(
        tournes.iter().all(|t| d.path().join(t).exists()),
        "effacements refusés"
    );
    assert_eq!(notes_d_elagage(d.path(), &jeu), lancements);
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert!(raisons_d_index(&etats).is_empty(), "{etats:?}");
    purger(d.path(), &mut index, 365, dans_400_jours()).unwrap();
    let restants: Vec<_> = tournes
        .iter()
        .filter(|t| d.path().join(t).exists())
        .collect();
    assert!(restants.is_empty(), "{restants:?}");
    assert_eq!(
        notes_d_elagage(d.path(), &jeu),
        lancements,
        "aucune seconde note"
    );
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert!(raisons_d_index(&etats).is_empty(), "{etats:?}");
}

#[cfg(unix)]
#[test]
fn deux_index_notes_retires_restes_sur_le_disque_sont_tous_reconnus() {
    plusieurs_index_notes_retires_restes_sur_le_disque(2);
}

#[cfg(unix)]
#[test]
fn trois_index_notes_retires_restes_sur_le_disque_sont_tous_reconnus() {
    plusieurs_index_notes_retires_restes_sur_le_disque(3);
}

/// Un index retiré remis avec une queue altérée n'est pas reconnu à sa note :
/// un reste n'est reconnu que s'il se relit intact ; altéré, il se signale.
#[test]
fn un_index_retire_remis_avec_une_queue_alteree_se_signale() {
    let d = bac();
    let jeu = cles::ephemere();
    un_lancement(d.path(), &jeu, SystemTime::now());
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let tourne = tournes_par_ordre(d.path()).remove(0);
    let mut copie = std::fs::read(d.path().join(&tourne)).unwrap();
    purger(d.path(), &mut index, 365, dans_400_jours()).unwrap();
    copie.extend_from_slice(&[0x41; 200]);
    std::fs::write(d.path().join(&tourne), &copie).unwrap();
    let r = index::relire_index(&d.path().join(&tourne), &jeu.cles).unwrap();
    assert!(matches!(r.etat, Etat::Alteree(_)), "{:?}", r.etat);
    let etats = index::verifier(d.path(), &jeu, Provenance::Ephemere).expect("vérification");
    assert_eq!(
        etat_de(&etats, &d.path().join(&tourne)).etat,
        Etat::Alteree("not in index chain".into())
    );
    // Et l'élagage est suspendu : le fichier altéré n'est pas effacé.
    purger(d.path(), &mut index, 365, dans_400_jours()).unwrap();
    assert!(d.path().join(&tourne).exists());
}

/// L'ensemble des notes déjà émises se vide. Avant le vidage, une note n'est
/// pas émise deux fois ; une fois sur le disque, la même note peut l'être à
/// nouveau (celle qu'un plafond de l'écrivain aurait jetée serait réécrite).
#[test]
fn une_note_d_elagage_se_reecrit_apres_un_vidage_reussi() {
    let d = bac();
    let jeu = cles::ephemere();
    let mut index = Index::ouvrir(d.path(), &jeu, Provenance::Ephemere).expect("index");
    let chain = "0".repeat(64);
    index.index_retire("ab", "index-20300101.avj", 3, &chain);
    index.index_retire("ab", "index-20300101.avj", 3, &chain);
    index.vider().unwrap();
    assert_eq!(
        notes_d_elagage(d.path(), &jeu),
        1,
        "pas deux fois avant le vidage"
    );
    index.index_retire("ab", "index-20300101.avj", 3, &chain);
    index.vider().unwrap();
    assert_eq!(
        notes_d_elagage(d.path(), &jeu),
        2,
        "réécrite après le vidage"
    );
}
