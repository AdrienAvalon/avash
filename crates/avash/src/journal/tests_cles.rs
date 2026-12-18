// Clés maîtresses du journal : trousseau, phrase de passe, clé éphémère,
// export, import et renouvellement.
//
// Tous ces tests passent par `testutil::temp_home`, qui pose
// `AVASH_TROUSSEAU=memoire` et `AVASH_HOME` sous le verrou de l'environnement :
// le trousseau simulé est vierge pour chaque test et aucun ne touche le
// Secret Service de la machine.

use super::cles::{self, ErreurCles, JeuDeCles, Provenance, COMPTE_TROUSSEAU};
use super::*;
use std::path::PathBuf;
use std::time::SystemTime;

/// Une phrase de test : assez longue pour la règle des 12 caractères que
/// l'interface impose, sans valeur ailleurs.
const PHRASE: &str = "cheval agrafe pile correcte";

/// La racine du journal dans le bac à sable du test.
fn racine(garde: &crate::testutil::HomeGuard) -> PathBuf {
    garde.dir().join("journal-sessions")
}

fn ids(jeu: &JeuDeCles) -> Vec<[u8; 8]> {
    jeu.cles.iter().map(|c| c.id).collect()
}

#[test]
fn le_premier_lancement_cree_une_cle_courante_dans_le_trousseau() {
    let garde = crate::testutil::temp_home();
    assert!(
        crate::secrets::charger(COMPTE_TROUSSEAU).unwrap().is_none(),
        "trousseau vierge au départ"
    );
    let cles::Chargement {
        jeu,
        provenance,
        phrase_a_fusionner,
    } = cles::charger_ou_creer(&racine(&garde)).unwrap();
    assert_eq!(provenance, Provenance::Trousseau);
    assert!(!phrase_a_fusionner);
    assert_eq!(jeu.cles.len(), 1, "une seule clé au premier lancement");
    assert_eq!(jeu.cle_courante().unwrap().id, jeu.courante);
    let range = crate::secrets::charger(COMPTE_TROUSSEAU)
        .unwrap()
        .expect("le jeu est rangé dans le trousseau");
    assert!(
        range.contains(&data_encoding::HEXLOWER.encode(&jeu.courante)),
        "le trousseau garde la clé courante"
    );
    assert!(
        !racine(&garde).join("keys.avk").exists(),
        "pas de fichier de clés quand le trousseau répond"
    );
}

#[test]
fn le_second_lancement_retrouve_la_meme() {
    let garde = crate::testutil::temp_home();
    let premier = cles::charger_ou_creer(&racine(&garde)).unwrap().jeu;
    let second = cles::charger_ou_creer(&racine(&garde)).unwrap();
    assert_eq!(second.provenance, Provenance::Trousseau);
    let second = second.jeu;
    assert_eq!(second.courante, premier.courante);
    assert_eq!(ids(&second), ids(&premier));
    assert_eq!(
        second.cle_courante().unwrap().octets(),
        premier.cle_courante().unwrap().octets()
    );
}

#[test]
fn un_export_se_reimporte_avec_la_bonne_phrase() {
    let source = cles::ephemere();
    let export = cles::exporter(&source, PHRASE).unwrap();
    assert!(export.starts_with(b"AVK1"));

    let mut cible = cles::ephemere();
    let ajoutees = cles::importer(&mut cible, &export, PHRASE).unwrap();
    assert_eq!(ajoutees, 1);
    let importee = cible
        .cles
        .iter()
        .find(|c| c.id == source.courante)
        .expect("la clé exportée est dans le jeu");
    assert_eq!(importee.octets(), source.cle_courante().unwrap().octets());
}

#[test]
fn une_mauvaise_phrase_est_refusee_sans_rien_modifier() {
    let source = cles::ephemere();
    let export = cles::exporter(&source, PHRASE).unwrap();
    let mut cible = cles::ephemere();
    let avant = (cible.courante, ids(&cible));
    let e = cles::importer(&mut cible, &export, "une autre phrase de passe")
        .expect_err("une mauvaise phrase est refusée");
    assert!(e.to_string().contains("phrase"), "{e}");
    assert_eq!((cible.courante, ids(&cible)), avant, "rien n'a bougé");

    // Un export abîmé (un octet du chiffré retourné) est refusé de même.
    let mut abime = export.clone();
    let dernier = abime.len() - 1;
    abime[dernier] ^= 1;
    assert!(cles::importer(&mut cible, &abime, PHRASE).is_err());
    assert_eq!((cible.courante, ids(&cible)), avant);
}

#[test]
fn importer_ajoute_sans_remplacer_ni_dupliquer() {
    let mut a = cles::ephemere();
    let b = cles::ephemere();
    let courante_a = a.courante;
    let export_b = cles::exporter(&b, PHRASE).unwrap();

    assert_eq!(cles::importer(&mut a, &export_b, PHRASE).unwrap(), 1);
    assert_eq!(a.cles.len(), 2);
    assert_eq!(a.courante, courante_a, "l'import ne change pas la courante");

    assert_eq!(
        cles::importer(&mut a, &export_b, PHRASE).unwrap(),
        0,
        "réimporter B n'ajoute rien"
    );
    assert_eq!(a.cles.len(), 2);
    assert_eq!(a.courante, courante_a);
}

/// Un import qui porte une clé de même identifiant mais d'octets différents
/// est refusé en bloc : garder l'une ou l'autre en silence rendrait illisibles
/// les journaux écrits sous l'autre.
#[test]
fn un_import_qui_contredit_une_cle_connue_est_refuse() {
    let mut a = cles::ephemere();
    let imposteur = JeuDeCles {
        courante: a.courante,
        cles: vec![CleMaitresse::nouvelle(a.courante, [7; 32])],
    };
    let export = cles::exporter(&imposteur, PHRASE).unwrap();
    let avant = a.cle_courante().unwrap().octets().to_owned();
    assert!(cles::importer(&mut a, &export, PHRASE).is_err());
    assert_eq!(a.cles.len(), 1);
    assert_eq!(a.cle_courante().unwrap().octets(), &avant);
}

#[test]
fn renouveler_garde_les_anciennes_pour_relire() {
    let bac = crate::testutil::temp_home();
    let dir = racine(&bac);
    let mut jeu = cles::ephemere();
    let ancienne = jeu.courante;

    let mut e =
        Ecrivain::creer_fichier(&dir, jeu.cle_courante().unwrap(), SystemTime::now()).unwrap();
    e.noter(Evenement::Note {
        t: 0,
        text: "before renewal".into(),
    });
    let chemin = e.chemin().to_path_buf();
    e.clore("closed").unwrap();

    cles::renouveler(&mut jeu);
    assert_ne!(jeu.courante, ancienne, "une nouvelle clé courante");
    assert_eq!(jeu.cles.len(), 2, "l'ancienne reste");
    assert!(jeu.cles.iter().any(|c| c.id == ancienne));

    let relu = relire(&chemin, &jeu.cles).unwrap();
    assert_eq!(relu.etat, Etat::Intacte);
    assert!(relu.evenements.iter().any(|e| matches!(
        e,
        Evenement::Note { text, .. } if text == "before renewal"
    )));
}

/// `keys.avk` naît par un lien physique, une
/// entrée de répertoire qu'une coupure de courant perd tant que la racine
/// n'est pas synchronisée, alors que des sessions s'écrivent déjà sous la clé.
#[test]
fn la_creation_de_keys_avk_est_durable_dans_la_racine() {
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    cles::creer_par_phrase(&dir, PHRASE).unwrap();
    let vus = super::format::SYNCHRONISATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        vus.iter().any(|p| p == &dir),
        "{} non synchronisé après le lien de keys.avk",
        dir.display()
    );
}

#[test]
fn keys_avk_nait_en_0600_et_ne_contient_pas_la_cle_en_clair() {
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    let jeu = cles::creer_par_phrase(&dir, PHRASE).unwrap();
    let chemin = dir.join("keys.avk");
    let contenu = std::fs::read(&chemin).unwrap();
    assert!(contenu.starts_with(b"AVK1"));

    let cle = jeu.cle_courante().unwrap().octets();
    let hex = data_encoding::HEXLOWER.encode(cle);
    assert!(
        !contenu.windows(32).any(|w| w == cle),
        "les octets de la clé n'apparaissent pas"
    );
    assert!(
        !contenu.windows(hex.len()).any(|w| w == hex.as_bytes()),
        "son hexadécimal non plus"
    );
    assert!(
        !contenu
            .windows(PHRASE.len())
            .any(|w| w == PHRASE.as_bytes()),
        "ni la phrase de passe"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&chemin).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "keys.avk en 0600");
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "la racine du journal en 0700");
    }

    let relu = cles::ouvrir_par_phrase(&dir, PHRASE).unwrap();
    assert_eq!(relu.courante, jeu.courante);
    assert_eq!(relu.cle_courante().unwrap().octets(), cle);
    let e = cles::ouvrir_par_phrase(&dir, "pas la bonne phrase").expect_err("mauvaise phrase");
    assert!(e.to_string().contains("phrase de passe incorrecte"), "{e}");
    assert!(
        cles::creer_par_phrase(&dir, PHRASE).is_err(),
        "un second keys.avk n'écrase jamais le premier"
    );
}

/// Après un import ou un renouvellement sous phrase de passe, `enregistrer`
/// réécrit `keys.avk` (toujours en 0600) et la relecture voit le nouveau jeu.
#[test]
fn enregistrer_sous_phrase_reecrit_keys_avk() {
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    let mut jeu = cles::creer_par_phrase(&dir, PHRASE).unwrap();
    cles::renouveler(&mut jeu);
    cles::enregistrer(&jeu, &Provenance::PhraseDePasse, &dir, Some(PHRASE)).unwrap();
    let relu = cles::ouvrir_par_phrase(&dir, PHRASE).unwrap();
    assert_eq!(relu.courante, jeu.courante);
    assert_eq!(ids(&relu), ids(&jeu));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(dir.join("keys.avk"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert!(
        cles::enregistrer(&jeu, &Provenance::PhraseDePasse, &dir, None).is_err(),
        "sans phrase, rien ne s'écrit"
    );
}

/// Le mode `AVASH_TROUSSEAU=panne` de `secrets.rs` joue le Secret Service
/// absent.
#[test]
fn un_trousseau_en_echec_rend_trousseau_indisponible() {
    let garde = crate::testutil::temp_home();
    garde.poser("AVASH_TROUSSEAU", Some("panne"));
    let e = cles::charger_ou_creer(&racine(&garde)).expect_err("trousseau en panne");
    assert!(matches!(e, ErreurCles::TrousseauIndisponible(_)), "{e:?}");
    assert!(
        !racine(&garde).join("keys.avk").exists(),
        "rien n'est écrit en clair ni ailleurs"
    );
}

/// Un jeu illisible dans le trousseau n'est pas un trousseau indisponible :
/// le remplacer par un neuf rendrait tout l'historique illisible.
#[test]
fn un_jeu_corrompu_n_est_pas_un_trousseau_indisponible() {
    let garde = crate::testutil::temp_home();
    crate::secrets::save(COMPTE_TROUSSEAU, "{\"current\":\"zz\"}").unwrap();
    let e = cles::charger_ou_creer(&racine(&garde)).expect_err("jeu corrompu");
    assert!(matches!(e, ErreurCles::JeuCorrompu(_)), "{e:?}");
    assert_eq!(
        crate::secrets::charger(COMPTE_TROUSSEAU)
            .unwrap()
            .as_deref()
            .map(String::as_str),
        Some("{\"current\":\"zz\"}"),
        "le jeu corrompu n'est pas écrasé"
    );
}

/// Le trousseau échoue au premier lancement, puis revient.
///
/// Sans phrase de passe (clé éphémère refusée à la persistance), le retour du
/// trousseau crée un jeu, un seul, et le lancement suivant le retrouve. Avec
/// une phrase de passe posée pendant la panne, le retour du trousseau ne crée
/// PAS une seconde clé courante à côté de `keys.avk` : il demande la phrase,
/// et le jeu ouvert passe dans le trousseau tel quel par `fusionner_phrase`,
/// qui retire `keys.avk`.
#[test]
fn le_trousseau_qui_revient_ne_cree_pas_une_seconde_cle_courante() {
    // Panne sans phrase : clé éphémère, rien de persisté.
    {
        let garde = crate::testutil::temp_home();
        let dir = racine(&garde);
        garde.poser("AVASH_TROUSSEAU", Some("panne"));
        assert!(matches!(
            cles::charger_ou_creer(&dir),
            Err(ErreurCles::TrousseauIndisponible(_))
        ));
        let eph = cles::ephemere();
        cles::enregistrer(&eph, &Provenance::Ephemere, &dir, None).unwrap();
        garde.poser("AVASH_TROUSSEAU", Some("memoire"));
        let un = cles::charger_ou_creer(&dir).unwrap().jeu;
        let deux = cles::charger_ou_creer(&dir).unwrap().jeu;
        assert_eq!(un.cles.len(), 1);
        assert_eq!(deux.courante, un.courante, "une seule courante");
        assert_ne!(un.courante, eph.courante, "l'éphémère ne survit pas");
        // Le trousseau simulé est une table du processus, indexée par
        // `AVASH_HOME` : le bloc suivant, sur le même fil, retrouverait ce
        // jeu sous le même bac à sable.
        crate::secrets::forget(COMPTE_TROUSSEAU).unwrap();
    }
    // Panne avec phrase : keys.avk tient le jeu ; le trousseau revient vide.
    {
        let garde = crate::testutil::temp_home();
        let dir = racine(&garde);
        garde.poser("AVASH_TROUSSEAU", Some("panne"));
        assert!(cles::charger_ou_creer(&dir).is_err());
        let sous_phrase = cles::creer_par_phrase(&dir, PHRASE).unwrap();

        garde.poser("AVASH_TROUSSEAU", Some("memoire"));
        let e = cles::charger_ou_creer(&dir).expect_err("keys.avk existe : pas de nouvelle clé");
        assert!(matches!(e, ErreurCles::ProtegeParPhrase), "{e:?}");
        assert!(
            crate::secrets::charger(COMPTE_TROUSSEAU).unwrap().is_none(),
            "aucun jeu concurrent n'est né dans le trousseau"
        );

        // L'appelant ouvre keys.avk et passe le jeu dans le trousseau.
        let mut ouvert = cles::ouvrir_par_phrase(&dir, PHRASE).unwrap();
        assert_eq!(
            cles::fusionner_phrase(&mut ouvert, &dir, PHRASE).unwrap(),
            0
        );
        assert!(!dir.join("keys.avk").exists(), "keys.avk retiré");
        let charge = cles::charger_ou_creer(&dir).unwrap();
        assert_eq!(charge.provenance, Provenance::Trousseau);
        assert!(!charge.phrase_a_fusionner);
        let jeu = charge.jeu;
        assert_eq!(jeu.cles.len(), 1, "un seul jeu, une seule clé");
        assert_eq!(jeu.courante, sous_phrase.courante, "la même courante");
        assert_eq!(
            jeu.cle_courante().unwrap().octets(),
            sous_phrase.cle_courante().unwrap().octets()
        );
    }
}

#[test]
fn une_cle_ephemere_ne_touche_ni_trousseau_ni_disque() {
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    let jeu = cles::ephemere();
    assert_eq!(jeu.cles.len(), 1);
    assert_eq!(jeu.cle_courante().unwrap().id, jeu.courante);
    cles::enregistrer(&jeu, &Provenance::Ephemere, &dir, Some(PHRASE)).unwrap();
    assert!(crate::secrets::charger(COMPTE_TROUSSEAU).unwrap().is_none());
    assert!(!dir.exists());
}

/// Un en-tête qui réclame une mémoire Argon2 démesurée (fichier d'import
/// fabriqué) est refusé avant tout calcul, au lieu d'épuiser la RAM.
#[test]
fn un_export_aux_parametres_demesures_est_refuse() {
    let jeu = cles::ephemere();
    let mut export = cles::exporter(&jeu, PHRASE).unwrap();
    // m (u32 LE) suit la magie et le sel : octets 20..24.
    export[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut cible = cles::ephemere();
    let e = cles::importer(&mut cible, &export, PHRASE).expect_err("paramètres refusés");
    assert!(e.to_string().contains("Argon2"), "{e}");
    assert!(cles::importer(&mut cible, b"AVK1", PHRASE).is_err());
    assert!(cles::importer(&mut cible, b"", PHRASE).is_err());
}

#[test]
fn le_debug_d_un_jeu_ne_montre_pas_les_cles() {
    let jeu = JeuDeCles {
        courante: [1; 8],
        cles: vec![CleMaitresse::nouvelle([1; 8], [0xab; 32])],
    };
    let vu = format!("{jeu:?}");
    assert!(!vu.contains("abab"), "{vu}");
    assert!(!vu.contains("171, 171"), "{vu}");
}

#[test]
fn la_racine_du_journal_de_session_n_est_pas_celle_du_journal_applicatif() {
    let garde = crate::testutil::temp_home();
    let r = repertoire().unwrap();
    assert!(r.ends_with("avash/journal-sessions"), "{}", r.display());
    assert!(r.starts_with(garde.dir()));
}

/// Un jeu A est dans le trousseau, le trousseau
/// tombe, une phrase est posée (jeu B dans `keys.avk`) et une session s'écrit
/// sous B ; le trousseau revient et rend A. Le chargement le signale, et la
/// fusion rend lisibles les sessions des deux jeux, sous une seule courante
/// (celle de A), puis retire `keys.avk`.
#[test]
fn un_jeu_ne_pendant_une_panne_se_fusionne_au_retour_du_trousseau() {
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    let session = |jeu: &JeuDeCles, texte: &str| {
        let mut e =
            Ecrivain::creer_fichier(&dir, jeu.cle_courante().unwrap(), SystemTime::now()).unwrap();
        e.noter(Evenement::Note {
            t: 0,
            text: texte.into(),
        });
        let chemin = e.chemin().to_path_buf();
        e.clore("closed").unwrap();
        chemin
    };
    let a = cles::charger_ou_creer(&dir).unwrap().jeu;
    let sous_a = session(&a, "under A");

    garde.poser("AVASH_TROUSSEAU", Some("panne"));
    assert!(cles::charger_ou_creer(&dir).is_err());
    let b = cles::creer_par_phrase(&dir, PHRASE).unwrap();
    let sous_b = session(&b, "under B");

    garde.poser("AVASH_TROUSSEAU", Some("memoire"));
    let charge = cles::charger_ou_creer(&dir).unwrap();
    assert!(
        charge.phrase_a_fusionner,
        "keys.avk à côté du jeu du trousseau"
    );
    let mut jeu = charge.jeu;
    assert_eq!(jeu.courante, a.courante);
    assert!(
        relire(&sous_b, &jeu.cles).is_err(),
        "avant la fusion, la session sous B est illisible"
    );

    // Une mauvaise phrase ne touche à rien.
    assert!(cles::fusionner_phrase(&mut jeu, &dir, "pas la bonne phrase").is_err());
    assert_eq!(jeu.cles.len(), 1);
    assert!(dir.join("keys.avk").exists());

    assert_eq!(cles::fusionner_phrase(&mut jeu, &dir, PHRASE).unwrap(), 1);
    assert_eq!(jeu.courante, a.courante, "la courante du trousseau reste");
    assert_eq!(jeu.cles.len(), 2);
    assert!(
        !dir.join("keys.avk").exists(),
        "keys.avk retiré après la fusion"
    );
    for (chemin, texte) in [(&sous_a, "under A"), (&sous_b, "under B")] {
        let relu = relire(chemin, &jeu.cles).unwrap();
        assert_eq!(relu.etat, Etat::Intacte);
        assert!(relu.evenements.iter().any(|e| matches!(
            e,
            Evenement::Note { text, .. } if text == texte
        )));
    }

    let suivant = cles::charger_ou_creer(&dir).unwrap();
    assert!(!suivant.phrase_a_fusionner);
    assert_eq!(suivant.jeu.courante, a.courante, "une seule courante");
    assert_eq!(suivant.jeu.cles.len(), 2);
    for chemin in [&sous_a, &sous_b] {
        assert_eq!(
            relire(chemin, &suivant.jeu.cles).unwrap().etat,
            Etat::Intacte
        );
    }
}

/// Un trousseau qui accepte l'écriture puis la perd (portefeuille qui se
/// referme, collection de session) : la relecture qui suit le rangement le
/// voit, au lieu de rendre une clé qui ne survivra pas au lancement.
#[test]
fn un_trousseau_qui_oublie_ce_qu_on_lui_confie_est_indisponible() {
    let garde = crate::testutil::temp_home();
    garde.poser("AVASH_TROUSSEAU", Some("oublieux"));
    let e = cles::charger_ou_creer(&racine(&garde)).expect_err("trousseau oublieux");
    assert!(
        matches!(&e, ErreurCles::TrousseauIndisponible(m) if m.to_string().contains("pas gardé")),
        "{e:?}"
    );
    // Même vérification au rangement d'un jeu renouvelé.
    let mut jeu = cles::ephemere();
    cles::renouveler(&mut jeu);
    assert!(cles::enregistrer(&jeu, &Provenance::Trousseau, &racine(&garde), None).is_err());
}

/// Quand le trousseau est le coffre, `keys.avk` n'existe pas : `enregistrer`
/// sous `Trousseau` n'en écrit jamais, même si une phrase est passée.
#[test]
fn enregistrer_dans_le_trousseau_n_ecrit_jamais_keys_avk() {
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    let mut jeu = cles::charger_ou_creer(&dir).unwrap().jeu;
    cles::renouveler(&mut jeu);
    cles::enregistrer(&jeu, &Provenance::Trousseau, &dir, Some(PHRASE)).unwrap();
    assert!(!dir.join("keys.avk").exists());
    let relu = cles::charger_ou_creer(&dir).unwrap();
    assert_eq!(relu.jeu.courante, jeu.courante);
    assert!(!relu.phrase_a_fusionner);
}

/// Seul « introuvable » vaut absence de `keys.avk` : un répertoire qu'on ne
/// peut pas examiner ne fait pas créer une courante concurrente.
#[cfg(unix)]
#[test]
fn un_keys_avk_impossible_a_examiner_n_est_pas_pris_pour_une_absence() {
    use std::os::unix::fs::PermissionsExt as _;
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    // En root, les droits ne s'appliquent pas : rien à vérifier.
    let root = std::fs::read_dir(&dir).is_ok();
    let r = cles::charger_ou_creer(&dir);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    if root {
        return;
    }
    assert!(
        matches!(r, Err(ErreurCles::FichierInaccessible(_))),
        "{r:?}"
    );
    assert!(
        crate::secrets::charger(COMPTE_TROUSSEAU).unwrap().is_none(),
        "aucune clé créée dans le doute"
    );
}

/// `keys.avk` naît par un temporaire lié sous son nom : il ne reste ensuite
/// que lui dans la racine, et une seconde création ne laisse pas de
/// temporaire derrière elle.
#[test]
fn creer_par_phrase_ne_laisse_aucun_temporaire() {
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    cles::creer_par_phrase(&dir, PHRASE).unwrap();
    assert!(cles::creer_par_phrase(&dir, PHRASE).is_err());
    let noms: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(noms, vec![std::ffi::OsString::from("keys.avk")]);
}

/// Les planchers Argon2 : un fichier réécrit avec des paramètres affaiblis
/// (m = 8 Kio, ou t = 1) est refusé avant tout calcul, même avec la bonne
/// phrase.
#[test]
fn un_export_aux_parametres_affaiblis_est_refuse() {
    let jeu = cles::ephemere();
    let export = cles::exporter(&jeu, PHRASE).unwrap();
    // m (u32 LE) aux octets 20..24, t aux octets 24..28.
    for (plage, valeur) in [(20..24, 8u32), (24..28, 1u32)] {
        let mut affaibli = export.clone();
        affaibli[plage].copy_from_slice(&valeur.to_le_bytes());
        let mut cible = cles::ephemere();
        let e = cles::importer(&mut cible, &affaibli, PHRASE).expect_err("paramètres affaiblis");
        assert!(e.to_string().contains("hors des bornes"), "{e}");
        assert_eq!(cible.cles.len(), 1);
    }
}

/// Les lecteurs ouverts à la cible de fuzzing `journal_cles` : le JSON d'un
/// jeu fait l'aller-retour, et un `AVK1` scellé sous une clé dérivée se
/// rouvre sous elle, pas sous une autre. Sans ce test, ces fonctions ne
/// seraient compilées que par cargo-fuzz.
#[test]
fn les_lecteurs_du_fuzzing_relisent_ce_que_le_jeu_ecrit() {
    use super::cles::pour_fuzzing::{jeu_depuis_json, jeu_en_json, ouvrir_avk1, sceller_avk1};
    let mut jeu = cles::ephemere();
    cles::renouveler(&mut jeu);
    let json = jeu_en_json(&jeu);
    let relu = jeu_depuis_json(&json).unwrap();
    assert_eq!(relu.courante, jeu.courante);
    assert_eq!(ids(&relu), ids(&jeu));
    let avk = sceller_avk1(&json, &[3; 32]).unwrap();
    assert_eq!(ids(&ouvrir_avk1(&avk, &[3; 32]).unwrap()), ids(&jeu));
    assert!(ouvrir_avk1(&avk, &[4; 32]).is_err(), "autre clé : refus");
    // L'en-tête est vérifié avant tout : des paramètres affaiblis sont
    // refusés même quand la clé est la bonne.
    let mut affaibli = avk.clone();
    affaibli[20..24].copy_from_slice(&8u32.to_le_bytes());
    assert!(ouvrir_avk1(&affaibli, &[3; 32]).is_err());
}

/// Renouveler la clé sous phrase de passe réécrit `keys.avk` par renommage :
/// une entrée de répertoire, qu'une coupure de courant perd tant que la
/// racine n'est pas synchronisée, alors que les sessions suivantes
/// s'écrivent déjà sous la clé neuve.
#[test]
fn un_renouvellement_sous_phrase_est_durable_dans_la_racine() {
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    let mut jeu = cles::creer_par_phrase(&dir, PHRASE).unwrap();
    super::format::SYNCHRONISATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .retain(|p| p != &dir);
    cles::renouveler(&mut jeu);
    cles::enregistrer(&jeu, &Provenance::PhraseDePasse, &dir, Some(PHRASE)).unwrap();
    let vus = super::format::SYNCHRONISATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(
        vus.iter().any(|p| p == &dir),
        "{} non synchronisé après la réécriture de keys.avk",
        dir.display()
    );
}

/// La phrase saisie pour ouvrir `keys.avk` alors que le trousseau répond mais
/// est vide fait passer le jeu dans le trousseau. Un trousseau qui l'accepte
/// et le rend dans la foulée, mais l'oublie à la session suivante
/// (collection de session), ne doit pas coûter le seul fichier qui gardait
/// les clés : au lancement suivant, le jeu se rouvre encore par la phrase.
#[test]
fn un_trousseau_qui_oublie_au_lancement_suivant_ne_coute_pas_keys_avk() {
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    let origine = cles::creer_par_phrase(&dir, PHRASE).unwrap();
    assert!(matches!(
        cles::charger_ou_creer(&dir),
        Err(ErreurCles::ProtegeParPhrase)
    ));
    let mut jeu = cles::ouvrir_par_phrase(&dir, PHRASE).unwrap();
    cles::fusionner_phrase(&mut jeu, &dir, PHRASE).unwrap();
    // Le trousseau garde le jeu le temps de cette session : `keys.avk` n'est
    // plus là, rien n'est à fusionner.
    let charge = cles::charger_ou_creer(&dir).unwrap();
    assert!(!charge.phrase_a_fusionner);
    assert!(!dir.join("keys.avk").exists());
    // Session suivante : le trousseau a tout oublié.
    crate::secrets::forget(COMPTE_TROUSSEAU).unwrap();
    assert!(matches!(
        cles::charger_ou_creer(&dir),
        Err(ErreurCles::ProtegeParPhrase)
    ));
    let relu = cles::ouvrir_par_phrase(&dir, PHRASE).unwrap();
    assert_eq!(relu.courante, origine.courante);
    assert_eq!(ids(&relu), ids(&origine));
}

/// La copie gardée après la fusion est retirée quand le trousseau a tenu le
/// jeu sur la durée, et pas avant.
#[test]
fn la_copie_d_une_fusion_part_quand_le_trousseau_a_tenu_un_mois() {
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    cles::creer_par_phrase(&dir, PHRASE).unwrap();
    let mut jeu = cles::ouvrir_par_phrase(&dir, PHRASE).unwrap();
    cles::fusionner_phrase(&mut jeu, &dir, PHRASE).unwrap();
    let copie = dir.join(cles::FICHIER_FUSIONNE);
    cles::charger_ou_creer(&dir).unwrap();
    assert!(copie.exists(), "gardée tant que le trousseau n'a pas tenu");
    let vieux = SystemTime::now() - std::time::Duration::from_hours(31 * 24);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&copie)
        .unwrap()
        .set_modified(vieux)
        .unwrap();
    cles::charger_ou_creer(&dir).unwrap();
    assert!(!copie.exists(), "retirée quand le trousseau a tenu un mois");
}

/// Le Gestionnaire d'identification de Windows plafonne un secret à 2 560
/// octets d'UTF-16, soit 1 280 caractères : le jeu entier en une entrée n'y
/// tenait plus au-delà de douze clés, et « Renouveler la clé » était refusé.
/// Vingt renouvellements : chaque entrée rangée reste sous le plafond, et le
/// jeu se relit entier.
#[test]
fn un_jeu_de_vingt_cles_se_range_dans_le_trousseau() {
    const PLAFOND_WINDOWS: usize = 1280;
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    let mut jeu = cles::charger_ou_creer(&dir).unwrap().jeu;
    for _ in 0..20 {
        cles::renouveler(&mut jeu);
        cles::enregistrer(&jeu, &Provenance::Trousseau, &dir, None).unwrap();
    }
    assert_eq!(jeu.cles.len(), 21);
    // Les entrées rangées : la tête, et les parties qu'elle nomme.
    let tete = crate::secrets::charger(COMPTE_TROUSSEAU).unwrap().unwrap();
    let mut entrees = vec![tete.to_string()];
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&tete) {
        if let (Some(n), Some(g)) = (v["parts"].as_u64(), v["gen"].as_str()) {
            for k in 0..n {
                let partie = crate::secrets::charger(&format!("{COMPTE_TROUSSEAU}.{g}.{k}"))
                    .unwrap()
                    .expect("partie rangée");
                entrees.push(partie.to_string());
            }
        }
    }
    for e in &entrees {
        assert!(
            e.encode_utf16().count() <= PLAFOND_WINDOWS,
            "entrée de {} caractères",
            e.len()
        );
    }
    let relu = cles::charger_ou_creer(&dir).unwrap().jeu;
    assert_eq!(relu.courante, jeu.courante);
    assert_eq!(ids(&relu), ids(&jeu));
    // Un jeu redevenu petit (trousseau réécrit à la main, import ailleurs) :
    // les parties d'avant sont retirées.
    let petit = cles::ephemere();
    cles::enregistrer(&petit, &Provenance::Trousseau, &dir, None).unwrap();
    let v: serde_json::Value = serde_json::from_str(&tete).unwrap();
    let g = v["gen"].as_str().unwrap();
    assert!(
        crate::secrets::charger(&format!("{COMPTE_TROUSSEAU}.{g}.0"))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        cles::charger_ou_creer(&dir).unwrap().jeu.courante,
        petit.courante
    );
}
/// La copie gardée après une fusion tient trente jours pleins : un trousseau
/// de session (portefeuille provisoire, collection qui se vide à la
/// déconnexion) a alors eu le temps d'oublier le jeu. Retirée au bout de
/// quelques heures ou de deux jours, elle coûterait le seul fichier qui
/// garde encore les clés.
#[test]
fn la_copie_d_une_fusion_tient_trente_jours_pleins() {
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    cles::creer_par_phrase(&dir, PHRASE).unwrap();
    let mut jeu = cles::ouvrir_par_phrase(&dir, PHRASE).unwrap();
    cles::fusionner_phrase(&mut jeu, &dir, PHRASE).unwrap();
    let copie = dir.join(cles::FICHIER_FUSIONNE);
    let vieillir = |heures: u64| {
        std::fs::OpenOptions::new()
            .write(true)
            .open(&copie)
            .unwrap()
            .set_modified(SystemTime::now() - std::time::Duration::from_hours(heures))
            .unwrap();
    };
    vieillir(29 * 24);
    cles::charger_ou_creer(&dir).unwrap();
    assert!(copie.exists(), "gardée à vingt-neuf jours");
    vieillir(30 * 24 + 1);
    cles::charger_ou_creer(&dir).unwrap();
    assert!(!copie.exists(), "retirée passé trente jours");
}

/// Un export annonce dans son en-tête les paramètres Argon2id du format :
/// 64 Mio, 3 passes, 1 voie. Une mémoire plus faible écrite là rendrait la
/// phrase de passe bien moins chère à essayer hors ligne, sans qu'aucune
/// relecture ne s'en aperçoive (l'en-tête écrit est aussi le plancher relu).
#[test]
fn un_export_porte_les_parametres_argon2_du_format() {
    let export = cles::exporter(&cles::ephemere(), PHRASE).unwrap();
    let champ = |r: std::ops::Range<usize>| u32::from_le_bytes(export[r].try_into().unwrap());
    assert_eq!(champ(20..24), 64 * 1024, "mémoire, en Kio");
    assert_eq!(champ(24..28), 3, "passes");
    assert_eq!(champ(28..32), 1, "voies");
}

/// Deux clés sous un même identifiant dans un jeu relu (trousseau réécrit à
/// la main, export fabriqué) : la relecture d'une session choisit sa clé par
/// cet identifiant, le jeu est donc refusé plutôt que chargé avec une clé
/// masquée par l'autre.
#[test]
fn un_jeu_qui_porte_deux_fois_le_meme_identifiant_est_refuse() {
    use super::cles::pour_fuzzing::jeu_depuis_json;
    let id = "0101010101010101";
    let json = format!(
        "{{\"current\":\"{id}\",\"keys\":[{{\"id\":\"{id}\",\"key\":\"{}\"}},\
         {{\"id\":\"{id}\",\"key\":\"{}\"}}]}}",
        "aa".repeat(32),
        "bb".repeat(32)
    );
    let e = jeu_depuis_json(&json).expect_err("identifiant en double");
    assert!(e.to_string().contains("en double"), "{e:#}");
}

/// Chaque refus de `charger_ou_creer` se lit dans le journal applicatif : le
/// message dit lequel des quatre cas s'est produit et cite sa cause, qui
/// reste aussi accessible par `source` pour qui remonte la chaîne d'erreurs.
#[test]
fn chaque_erreur_de_cles_dit_son_cas_et_garde_sa_cause() {
    let cause = || anyhow::anyhow!("cause-temoin");
    for (e, attendu) in [
        (
            ErreurCles::TrousseauIndisponible(cause()),
            "trousseau indisponible",
        ),
        (
            ErreurCles::JeuCorrompu(cause()),
            "illisible dans le trousseau",
        ),
        (
            ErreurCles::FichierInaccessible(cause()),
            "fichier de clés du journal inaccessible",
        ),
    ] {
        let texte = e.to_string();
        assert!(texte.contains(attendu), "{texte}");
        assert!(texte.contains("cause-temoin"), "cause absente : {texte}");
        let source = std::error::Error::source(&e).expect("la cause reste accessible");
        assert_eq!(source.to_string(), "cause-temoin");
    }
    let e = ErreurCles::ProtegeParPhrase;
    assert!(e.to_string().contains("phrase de passe"), "{e}");
    assert!(std::error::Error::source(&e).is_none());
}

/// Racine du journal devenue impossible à examiner (droits retirés) alors que
/// le trousseau tient le jeu : `keys.avk` compte comme présent, la fusion
/// demandée dira ce qui ne va pas, là où le croire absent laisserait ses
/// sessions illisibles sans un mot. Et si le trousseau revient vide, l'erreur
/// nomme la copie qu'on n'a pas pu examiner.
#[cfg(unix)]
#[test]
fn une_racine_impossible_a_examiner_ne_fait_pas_croire_keys_avk_absent() {
    use std::os::unix::fs::PermissionsExt as _;
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    let jeu = cles::charger_ou_creer(&dir).unwrap().jeu;
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    // En root, les droits ne s'appliquent pas : rien à vérifier.
    let root = std::fs::read_dir(&dir).is_ok();
    let avec_trousseau = cles::charger_ou_creer(&dir);
    crate::secrets::forget(COMPTE_TROUSSEAU).unwrap();
    let trousseau_vide = cles::charger_ou_creer(&dir);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    if root {
        return;
    }
    let charge = avec_trousseau.expect("le jeu du trousseau reste utilisable");
    assert_eq!(charge.jeu.courante, jeu.courante);
    assert!(
        charge.phrase_a_fusionner,
        "un keys.avk qu'on ne peut pas examiner compte comme présent"
    );
    match trousseau_vide {
        Err(ErreurCles::FichierInaccessible(e)) => {
            let texte = format!("{e:#}");
            assert!(texte.contains(cles::FICHIER_FUSIONNE), "{texte}");
        }
        autre => panic!("refus attendu, la copie nommée : {autre:?}"),
    }
}

/// Un `keys.avk` déjà là n'est jamais écrasé, et le refus dit pourquoi : le
/// jeu existe et s'ouvre par sa phrase. Une erreur d'écriture brute ferait
/// croire à une panne de disque.
#[test]
fn creer_par_phrase_dit_que_le_jeu_existe_deja() {
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    let premier = cles::creer_par_phrase(&dir, PHRASE).unwrap();
    let e = cles::creer_par_phrase(&dir, "une autre phrase de passe")
        .expect_err("keys.avk existe déjà");
    let texte = format!("{e:#}");
    assert!(texte.contains("existe déjà"), "{texte}");
    assert!(texte.contains("phrase de passe"), "{texte}");
    let relu = cles::ouvrir_par_phrase(&dir, PHRASE).unwrap();
    assert_eq!(relu.courante, premier.courante, "le premier jeu est intact");
}

/// La tête d'un jeu coupé en parties nomme leur génération, qui entre dans le
/// nom des entrées lues puis retirées du trousseau : seule une génération de
/// huit chiffres hexadécimaux est suivie. Une tête qui en porte une autre
/// n'est pas une tête, donc un jeu illisible, même si des entrées existent
/// sous ce nom.
#[test]
fn une_tete_a_la_generation_mal_formee_n_est_pas_suivie() {
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    let json = cles::pour_fuzzing::jeu_en_json(&cles::ephemere());
    for generation in ["zzzzzzzz", "abc", "0123456789abcdef"] {
        crate::secrets::save(&format!("{COMPTE_TROUSSEAU}.{generation}.0"), &json).unwrap();
        crate::secrets::save(
            COMPTE_TROUSSEAU,
            &format!("{{\"parts\":1,\"gen\":\"{generation}\"}}"),
        )
        .unwrap();
        let r = cles::charger_ou_creer(&dir);
        assert!(
            matches!(r, Err(ErreurCles::JeuCorrompu(_))),
            "génération « {generation} » : {r:?}"
        );
    }
}

/// Un jeu de `n` clés aux identifiants tous distincts, la première
/// courante.
fn jeu_de(n: u16) -> JeuDeCles {
    let cles: Vec<CleMaitresse> = (0..n)
        .map(|i| {
            let [haut, bas] = i.to_be_bytes();
            CleMaitresse::nouvelle([haut, bas, 0, 0, 0, 0, 0, 1], [bas; 32])
        })
        .collect();
    JeuDeCles {
        courante: cles[0].id,
        cles,
    }
}

/// Le trousseau tient un jeu jusqu'à soixante-quatre parties, pas une de
/// moins ; au-delà, le rangement est refusé AVANT toute écriture : le jeu
/// d'avant reste entier dans le trousseau, au lieu d'une tête que la
/// relecture ne saurait plus suivre.
#[test]
fn le_trousseau_tient_soixante_quatre_parties_et_refuse_la_suivante_sans_rien_perdre() {
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    // 39 + 99 n caractères de JSON : 63 993 pour 646 clés (64 parties de
    // mille), 64 092 pour 647 (65 parties).
    let plein = jeu_de(646);
    cles::enregistrer(&plein, &Provenance::Trousseau, &dir, None).unwrap();
    let tete = crate::secrets::charger(COMPTE_TROUSSEAU).unwrap().unwrap();
    assert!(tete.starts_with("{\"parts\":64,"), "{}", *tete);
    let e = cles::enregistrer(&jeu_de(647), &Provenance::Trousseau, &dir, None)
        .expect_err("soixante-cinq parties");
    assert!(e.to_string().contains("trop grand"), "{e:#}");
    let relu = cles::charger_ou_creer(&dir).unwrap().jeu;
    assert_eq!(relu.courante, plein.courante);
    assert_eq!(ids(&relu), ids(&plein), "le jeu d'avant est intact");
}

/// Un `keys.avk` de plus d'un mébioctet n'en est pas un : il est refusé pour
/// sa taille, sans être chargé ni tronqué en silence. Au plafond exactement,
/// il est lu en entier et c'est son contenu qui est jugé.
#[test]
fn un_keys_avk_demesure_est_refuse_pour_sa_taille() {
    const PLAFOND: usize = 1 << 20;
    let garde = crate::testutil::temp_home();
    let dir = racine(&garde);
    std::fs::create_dir_all(&dir).unwrap();
    let chemin = dir.join(cles::FICHIER_PHRASE);
    std::fs::write(&chemin, vec![0u8; PLAFOND + 1]).unwrap();
    let e = cles::ouvrir_par_phrase(&dir, PHRASE).expect_err("trop gros");
    assert!(format!("{e:#}").contains("trop gros"), "{e:#}");
    std::fs::write(&chemin, vec![0u8; PLAFOND]).unwrap();
    let e = cles::ouvrir_par_phrase(&dir, PHRASE).expect_err("pas un AVK1");
    let texte = format!("{e:#}");
    assert!(!texte.contains("trop gros"), "{texte}");
    assert!(texte.contains("AVK1"), "{texte}");
}

/// Le JSON du jeu s'écrit dans un tampon réservé d'avance à sa taille : une
/// réallocation en cours d'écriture abandonnerait dans le tas un tampon non
/// effacé, clés en hexadécimal comprises. La capacité relue est celle
/// réservée (40 caractères fixes, 99 par clé), le JSON y tient.
#[test]
fn le_json_d_un_jeu_tient_dans_le_tampon_reserve_d_avance() {
    use super::cles::pour_fuzzing::jeu_en_json;
    for n in [1u16, 2, 12] {
        let json = jeu_en_json(&jeu_de(n));
        let n = usize::from(n);
        assert_eq!(json.len(), 39 + 99 * n, "{n} clés");
        assert_eq!(json.capacity(), 40 + 99 * n, "{n} clés");
    }
}

/// Le plus petit `AVK1` possible (en-tête et étiquette, clair vide) passe le
/// contrôle de l'en-tête et c'est son contenu qui est jugé ; un octet de
/// moins, ce n'est plus un fichier de clés, et rien n'en est déchiffré.
#[test]
fn un_avk1_trop_court_pour_son_etiquette_n_est_pas_dechiffre() {
    use super::cles::pour_fuzzing::{ouvrir_avk1, sceller_avk1};
    let avk = sceller_avk1("", &[3; 32]).unwrap();
    assert_eq!(avk.len(), 44 + 16, "en-tête et étiquette");
    let e = ouvrir_avk1(&avk, &[3; 32]).expect_err("clair vide");
    assert!(e.to_string().contains("JSON"), "{e:#}");
    let e = ouvrir_avk1(&avk[..avk.len() - 1], &[3; 32]).expect_err("trop court");
    assert!(e.to_string().contains("AVK1"), "{e:#}");
}
