//! Les tests de l'écriture des documents.

use super::nettoyage::Profil;
use super::rendu::DocumentRendu;
use super::sortie::{assainir_nom, ecrire_audit, ecrire_dossier, nom_par_defaut};
use std::io::Read as _;
use std::path::PathBuf;
use zeroize::Zeroizing;

const PHRASE: &str = "une phrase de passe du test";

fn bac(nom: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("avash-sortie-{}-{nom}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn doc(images: &[&str]) -> DocumentRendu {
    DocumentRendu {
        md: Zeroizing::new("# Titre\n\nsecret-d-audit-xyz\n".to_owned()),
        images: images
            .iter()
            .map(|n| ((*n).to_owned(), format!("contenu {n}").into_bytes()))
            .collect(),
    }
}

#[test]
fn dossier_neuf_avec_md_et_images() {
    let b = bac("neuf");
    let d = ecrire_dossier(&b, "mon-doc", &doc(&["images/a.svg", "images/b.svg"])).unwrap();
    assert_eq!(d, b.join("mon-doc"));
    assert!(std::fs::read_to_string(d.join("mon-doc.md"))
        .unwrap()
        .contains("Titre"));
    assert_eq!(
        std::fs::read(d.join("images/b.svg")).unwrap(),
        b"contenu images/b.svg"
    );
}

#[test]
fn dossier_existant_refuse_sans_rien_toucher() {
    let b = bac("existant");
    let d = b.join("mon-doc");
    std::fs::create_dir(&d).unwrap();
    std::fs::write(d.join("garde.txt"), "intact").unwrap();
    assert!(ecrire_dossier(&b, "mon-doc", &doc(&["images/a.svg"])).is_err());
    let noms: Vec<_> = std::fs::read_dir(&d).unwrap().collect();
    assert_eq!(noms.len(), 1);
    assert_eq!(
        std::fs::read_to_string(d.join("garde.txt")).unwrap(),
        "intact"
    );
}

#[test]
fn assainissement_des_noms() {
    assert_eq!(assainir_nom("été à Paris"), "t-Paris");
    assert_eq!(assainir_nom("a/b\\c"), "a-b-c");
    assert_eq!(assainir_nom("../../etc"), "etc");
    assert_eq!(assainir_nom(".."), "document");
    assert_eq!(assainir_nom(""), "document");
    assert_eq!(assainir_nom("---"), "document");
    assert_eq!(assainir_nom("a   b"), "a-b");
    assert_eq!(assainir_nom("ok_1.2-3"), "ok_1.2-3");
    assert_eq!(assainir_nom(&"x".repeat(300)).len(), 120);
}

#[test]
fn nom_assaini_ne_sort_pas_du_parent() {
    let b = bac("evasion");
    let d = ecrire_dossier(&b, "../evade", &doc(&[])).unwrap();
    assert_eq!(d, b.join("evade"));
}

#[test]
fn nom_par_defaut_selon_profil_et_machines() {
    let m = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        nom_par_defaut("2026-11-28", &m(&["srv web", "db1"]), Profil::Client),
        "2026-11-28-intervention-srv-web-db1-client"
    );
    assert_eq!(
        nom_par_defaut("2026-11-28", &m(&["a", "b", "c", "d"]), Profil::Audit),
        "2026-11-28-intervention-a-b-c-etc-audit"
    );
    assert_eq!(
        nom_par_defaut("2026-11-28", &[], Profil::Procedure),
        "2026-11-28-intervention-procedure"
    );
}

#[test]
fn noms_d_image_dangereux_refuses_sans_ecrire() {
    for mauvais in [
        "images/../x",
        "images/a/b.svg",
        "../x.svg",
        "x.svg",
        "images/..",
        "images/",
        "/etc/passwd",
        "images/a\\b",
    ] {
        let b = bac("image-mauvaise");
        assert!(
            ecrire_dossier(&b, "d", &doc(&[mauvais])).is_err(),
            "{mauvais}"
        );
        assert_eq!(std::fs::read_dir(&b).unwrap().count(), 0, "{mauvais}");
    }
}

#[test]
fn echec_en_cours_d_ecriture_nettoie_tout() {
    // Une image en double : `create_new` échoue après l'écriture du md et de
    // la première image, le dossier doit disparaître.
    let b = bac("nettoyage");
    assert!(ecrire_dossier(&b, "d", &doc(&["images/a.svg", "images/a.svg"])).is_err());
    assert_eq!(std::fs::read_dir(&b).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn droits_0600_et_0700() {
    use std::os::unix::fs::PermissionsExt;
    let b = bac("droits");
    let d = ecrire_dossier(&b, "d", &doc(&["images/a.svg"])).unwrap();
    let mode = |p: PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(d.clone()), 0o700);
    assert_eq!(mode(d.join("images")), 0o700);
    assert_eq!(mode(d.join("d.md")), 0o600);
    assert_eq!(mode(d.join("images/a.svg")), 0o600);
}

#[test]
fn audit_se_rouvre_avec_la_phrase_et_rien_en_clair() {
    let b = bac("audit");
    let chemin = b.join("audit.zip");
    ecrire_audit(&chemin, &doc(&["images/a.svg"]), PHRASE).unwrap();
    // Seule l'archive est sur le disque : pas de temporaire, pas de md.
    let noms: Vec<_> = std::fs::read_dir(&b)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(noms, vec![std::ffi::OsString::from("audit.zip")]);
    let octets = std::fs::read(&chemin).unwrap();
    assert!(!octets.windows(8).any(|w| w == b"secret-d"));
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&octets)).unwrap();
    assert_eq!(zip.len(), 2);
    let mut texte = String::new();
    zip.by_name_decrypt("audit.md", PHRASE.as_bytes())
        .unwrap()
        .read_to_string(&mut texte)
        .unwrap();
    assert!(texte.contains("secret-d-audit-xyz"));
    let mut img = Vec::new();
    zip.by_name_decrypt("images/a.svg", PHRASE.as_bytes())
        .unwrap()
        .read_to_end(&mut img)
        .unwrap();
    assert_eq!(img, b"contenu images/a.svg");
}

#[test]
fn audit_phrase_courte_refusee() {
    let b = bac("audit-courte");
    let chemin = b.join("audit.zip");
    assert!(ecrire_audit(&chemin, &doc(&[]), "trop courte").is_err());
    assert!(!chemin.exists());
}

#[test]
fn audit_existant_refuse_et_intact() {
    let b = bac("audit-existant");
    let chemin = b.join("audit.zip");
    std::fs::write(&chemin, "avant").unwrap();
    assert!(ecrire_audit(&chemin, &doc(&[]), PHRASE).is_err());
    assert_eq!(std::fs::read_to_string(&chemin).unwrap(), "avant");
}

#[test]
fn noms_reserves_de_windows_prefixes() {
    assert_eq!(assainir_nom("CON"), "_CON");
    assert_eq!(assainir_nom("nul.md"), "_nul.md");
    assert_eq!(assainir_nom("Com1"), "_Com1");
    assert_eq!(assainir_nom("lpt9.txt"), "_lpt9.txt");
    assert_eq!(assainir_nom("COM0"), "COM0");
    assert_eq!(assainir_nom("console"), "console");
}

#[test]
fn nom_d_image_avec_deux_points_refuse() {
    let b = bac("image-ads");
    assert!(ecrire_dossier(&b, "d", &doc(&["images/a:flux"])).is_err());
    assert_eq!(std::fs::read_dir(&b).unwrap().count(), 0);
}

#[test]
fn audit_nom_d_image_invalide_refuse_sans_ecrire() {
    let b = bac("audit-image");
    let chemin = b.join("audit.zip");
    assert!(ecrire_audit(&chemin, &doc(&["images/../x"]), PHRASE).is_err());
    assert!(!chemin.exists());
}

#[test]
fn audit_phrase_courte_laisse_un_chemin_existant_intact() {
    let b = bac("audit-courte-existant");
    let chemin = b.join("audit.zip");
    std::fs::write(&chemin, "avant").unwrap();
    assert!(ecrire_audit(&chemin, &doc(&[]), "courte").is_err());
    assert_eq!(std::fs::read_to_string(&chemin).unwrap(), "avant");
}

#[cfg(unix)]
#[test]
fn audit_lien_pendant_refuse_et_intact() {
    let b = bac("audit-lien");
    let cible = b.join("cible.zip");
    let lien = b.join("lien.zip");
    std::os::unix::fs::symlink(&cible, &lien).unwrap();
    assert!(ecrire_audit(&lien, &doc(&[]), PHRASE).is_err());
    assert!(!cible.exists(), "la cible du lien a été créée");
    assert_eq!(std::fs::read_link(&lien).unwrap(), cible);
}

#[test]
fn audit_parent_absent_erreur_claire_sans_creation() {
    let b = bac("audit-sans-parent");
    let chemin = b.join("absent").join("audit.zip");
    let e = ecrire_audit(&chemin, &doc(&[]), PHRASE).unwrap_err();
    assert!(format!("{e:#}").contains("audit.zip"));
    assert!(!b.join("absent").exists());
}

#[cfg(unix)]
#[test]
fn audit_archive_en_0600() {
    use std::os::unix::fs::PermissionsExt;
    let b = bac("audit-droits");
    let chemin = b.join("audit.zip");
    ecrire_audit(&chemin, &doc(&[]), PHRASE).unwrap();
    assert_eq!(
        std::fs::metadata(&chemin).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn audit_le_repertoire_de_l_archive_est_synchronise() {
    // Relecture de la tâche 7, portée à la revue finale de la phase 2 : le
    // fichier était synchronisé, pas l'entrée de son répertoire.
    let b = bac("audit-repertoire");
    let chemin = b.join("audit.zip");
    ecrire_audit(&chemin, &doc(&[]), PHRASE).unwrap();
    let notees = crate::journal::format::SYNCHRONISATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(notees.iter().any(|p| p == &b), "{notees:?}");
}
