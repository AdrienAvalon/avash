//! Tests des mentions et timbres (tâche 5).

use super::mentions::*;

fn champs() -> ChampsClassification {
    ChampsClassification {
        echeance: "2031-01-01".into(),
        autorite: "DGX/BUR".into(),
        auteur: "A. Martin".into(),
        date_emission: "2026-11-28".into(),
        enregistrement: "N° 42".into(),
        exemplaire: None,
        reference: None,
    }
}

fn mentions(c: Option<(Classification, ChampsClassification)>) -> Mentions {
    Mentions {
        protection: Protection::Aucune,
        classification: c,
        special_france: false,
    }
}

/// Lecteur XML minimal : balises appariées, une seule racine, attributs
/// entre guillemets, aucun `<` ni `&` hors balise ou entité connue.
fn bien_forme(xml: &str) -> Result<(), String> {
    let mut pile: Vec<String> = Vec::new();
    let mut racines = 0;
    let mut i = 0;
    let o = xml.as_bytes();
    while i < o.len() {
        if o[i] == b'<' {
            let fin = xml[i..].find('>').ok_or("balise non fermée")? + i;
            let corps = &xml[i + 1..fin];
            if corps.contains('<') {
                return Err("< dans une balise".into());
            }
            if let Some(nom) = corps.strip_prefix('/') {
                if pile.pop().as_deref() != Some(nom.trim()) {
                    return Err(format!("fermeture inattendue {nom}"));
                }
            } else {
                let auto = corps.ends_with('/');
                let corps = corps.trim_end_matches('/');
                let nom = corps.split_whitespace().next().ok_or("balise vide")?;
                if !corps.matches('"').count().is_multiple_of(2) {
                    return Err("guillemet orphelin".into());
                }
                if pile.is_empty() {
                    racines += 1;
                }
                if !auto {
                    pile.push(nom.to_string());
                }
            }
            i = fin + 1;
        } else if o[i] == b'&' {
            let fin = xml[i..].find(';').ok_or("entité non fermée")? + i;
            let e = &xml[i + 1..fin];
            if !["amp", "lt", "gt", "quot", "apos"].contains(&e) {
                return Err(format!("entité inconnue {e}"));
            }
            i = fin + 1;
        } else {
            if pile.is_empty() && !(o[i] as char).is_whitespace() {
                return Err("texte hors racine".into());
            }
            i += 1;
        }
    }
    if !pile.is_empty() || racines != 1 {
        return Err("structure incorrecte".into());
    }
    Ok(())
}

#[test]
fn libelles_exacts() {
    let mut m = mentions(None);
    m.protection = Protection::DiffusionRestreinte;
    assert_eq!(
        libelle(&m),
        vec![("DIFFUSION RESTREINTE".to_string(), Couleur::Rouge)]
    );
    let m = mentions(Some((Classification::Secret, champs())));
    assert_eq!(libelle(&m), vec![("SECRET".to_string(), Couleur::Rouge)]);
    let m = mentions(Some((Classification::TresSecret, champs())));
    assert_eq!(libelle(&m)[0].0, "TRÈS SECRET");
}

#[test]
fn special_france_vient_apres_en_bleu() {
    let mut m = mentions(Some((Classification::Secret, champs())));
    m.special_france = true;
    assert_eq!(
        libelle(&m),
        vec![
            ("SECRET".to_string(), Couleur::Rouge),
            ("SPÉCIAL FRANCE".to_string(), Couleur::Bleue)
        ]
    );
    let mut m = mentions(None);
    m.special_france = true;
    assert_eq!(
        libelle(&m),
        vec![("SPÉCIAL FRANCE".to_string(), Couleur::Bleue)]
    );
    assert_eq!(libelle(&mentions(None)).len(), 0);
}

#[test]
fn libelle_libre_rouge() {
    let mut m = mentions(None);
    m.protection = Protection::Libre("Confidentiel client".into());
    assert_eq!(
        libelle(&m),
        vec![("Confidentiel client".to_string(), Couleur::Rouge)]
    );
}

#[test]
fn timbre_valide_couleurs_et_police() {
    let rouge = timbre_svg("DIFFUSION RESTREINTE", Couleur::Rouge);
    bien_forme(&rouge).unwrap();
    assert!(rouge.contains("#E30613"));
    assert!(rouge.contains("stroke-width=\"2.5\""));
    assert!(rouge.contains("font-family=\"Arial, Helvetica, sans-serif\" font-weight=\"bold\""));
    assert!(rouge.contains("font-size=\"18\""));
    assert!(rouge.contains("text-anchor=\"middle\""));
    assert!(rouge.contains(">DIFFUSION RESTREINTE</text>"));
    let bleu = timbre_svg("SPÉCIAL FRANCE", Couleur::Bleue);
    bien_forme(&bleu).unwrap();
    assert!(bleu.contains("#1F3FBF") && !bleu.contains("#E30613"));
    assert!(bleu.contains("SPÉCIAL FRANCE"));
}

#[test]
fn timbre_plus_large_pour_texte_plus_long() {
    let largeur = |s: &str| -> u32 {
        let a = s.split("width=\"").nth(1).unwrap();
        a.split('"').next().unwrap().parse().unwrap()
    };
    assert!(
        largeur(&timbre_svg("TRÈS SECRET", Couleur::Rouge))
            > largeur(&timbre_svg("SECRET", Couleur::Rouge))
    );
}

#[test]
fn injection_echappee() {
    let s = timbre_svg("</text><script>alert(1)</script>&\"'", Couleur::Rouge);
    assert!(!s.contains("<script"));
    assert!(s.contains("&lt;/text&gt;&lt;script&gt;"));
    bien_forme(&s).unwrap();
}

#[test]
fn caracteres_de_controle_neutralises_dans_le_svg() {
    let s = timbre_svg("A\u{0}B\u{1b}C\nD", Couleur::Rouge);
    assert!(s.contains(">A B C D</text>"));
    bien_forme(&s).unwrap();
}

#[test]
fn couverture_phrase_legale_et_cadre() {
    for c in [Classification::Secret, Classification::TresSecret] {
        let s = timbre_couverture_svg(c);
        bien_forme(&s).unwrap();
        assert!(s.contains("stroke-width=\"3\""));
        assert!(s.contains("font-size=\"6\""));
        assert!(s.contains(
            ">Toute personne qui détient ce document sans avoir qualité pour le connaître tombe sous le coup des dispositions du code pénal réprimant les atteintes au secret de la défense nationale</text>"
        ));
    }
    assert!(timbre_couverture_svg(Classification::TresSecret).contains(">TRÈS SECRET</text>"));
}

#[test]
fn valider_cas_simples() {
    assert!(valider(&mentions(None)).is_ok());
    let mut m = mentions(None);
    m.protection = Protection::DiffusionRestreinte;
    m.special_france = true;
    assert!(valider(&m).is_ok());
    assert!(valider(&mentions(Some((Classification::Secret, champs())))).is_ok());
}

#[test]
fn texte_libre_refuse() {
    let essai = |t: &str| {
        let mut m = mentions(None);
        m.protection = Protection::Libre(t.to_string());
        valider(&m)
    };
    assert!(essai("TLP:AMBER").is_ok());
    assert!(essai(&"é".repeat(60)).is_ok());
    assert!(essai(&"é".repeat(61)).is_err());
    assert!(essai("").is_err());
    assert!(essai("  \t ").is_err());
    assert!(essai("a\nb").is_err());
    assert!(essai("a\u{7}b").is_err());
}

#[test]
fn classification_champs_obligatoires() {
    type Retouche = fn(&mut ChampsClassification);
    let retouches: [Retouche; 5] = [
        |c| c.echeance = String::new(),
        |c| c.autorite = "  ".into(),
        |c| c.auteur = String::new(),
        |c| c.date_emission = String::new(),
        |c| c.enregistrement = String::new(),
    ];
    for r in retouches {
        let mut c = champs();
        r(&mut c);
        assert!(valider(&mentions(Some((Classification::Secret, c)))).is_err());
    }
}

#[test]
fn tres_secret_exige_exemplaire_et_reference() {
    let essai = |ex, re: Option<&str>| {
        let mut c = champs();
        c.exemplaire = ex;
        c.reference = re.map(str::to_string);
        valider(&mentions(Some((Classification::TresSecret, c))))
    };
    assert!(essai(Some((1, 3)), Some("REF-1")).is_ok());
    assert!(essai(Some((3, 3)), Some("REF-1")).is_ok());
    assert!(essai(None, Some("REF-1")).is_err());
    assert!(essai(Some((1, 3)), None).is_err());
    assert!(essai(Some((1, 3)), Some(" ")).is_err());
    assert!(essai(Some((0, 3)), Some("R")).is_err());
    assert!(essai(Some((4, 3)), Some("R")).is_err());
}

#[test]
fn classification_avec_protection_refusee() {
    for p in [
        Protection::DiffusionRestreinte,
        Protection::Libre("X".into()),
    ] {
        let mut m = mentions(Some((Classification::Secret, champs())));
        m.protection = p;
        assert!(valider(&m).is_err());
    }
    // Spécial France reste combinable avec la classification.
    let mut m = mentions(Some((Classification::Secret, champs())));
    m.special_france = true;
    assert!(valider(&m).is_ok());
}

#[test]
fn special_france_seul_est_refuse() {
    // Décision du contrôleur (revue finale de la phase 2) : « Spécial
    // France » complète un niveau de classification ou la Diffusion
    // Restreinte (IGI 1300) ; seul, ou avec un texte libre, il est refusé.
    let mut m = mentions(None);
    m.special_france = true;
    let e = valider(&m).unwrap_err().to_string();
    assert!(e.contains("Spécial France"), "{e}");
    m.protection = Protection::Libre("TLP:AMBER".into());
    assert!(valider(&m).is_err());
    m.protection = Protection::DiffusionRestreinte;
    assert!(valider(&m).is_ok());
    let mut m = mentions(Some((Classification::Secret, champs())));
    m.special_france = true;
    assert!(valider(&m).is_ok());
}

#[test]
fn les_champs_sont_bornes_et_sans_controle_bidirectionnel() {
    // Revue de la tâche 5 et revue finale de la phase 2 : la page envoie ce
    // qu'elle veut. Un champ de première page est borné à 200 caractères,
    // et un contrôle bidirectionnel (« Trojan Source ») ou un non-caractère
    // y est refusé comme un caractère de contrôle.
    let essai = |f: &dyn Fn(&mut ChampsClassification)| {
        let mut c = champs();
        f(&mut c);
        valider(&mentions(Some((Classification::Secret, c))))
    };
    assert!(essai(&|c| c.autorite = "é".repeat(CHAMP_MAX)).is_ok());
    assert!(essai(&|c| c.autorite = "é".repeat(CHAMP_MAX + 1)).is_err());
    assert!(essai(&|c| c.enregistrement = "N°\u{202E}24".into()).is_err());
    assert!(essai(&|c| c.auteur = "A.\u{2066}Martin".into()).is_err());
    assert!(essai(&|c| c.echeance = "2031\u{FFFE}".into()).is_err());
    let mut m = mentions(None);
    m.protection = Protection::Libre("TLP\u{200F}AMBER".into());
    assert!(valider(&m).is_err());
    assert!(borner("titre", &"x".repeat(CHAMP_MAX)).is_ok());
    assert!(borner("titre", &"x".repeat(CHAMP_MAX + 1)).is_err());
    assert!(borner("auteur", "Ada\u{202D}").is_err());
    // Le SVG ne porte jamais ces caractères, quoi qu'on lui passe.
    for c in ['\u{202E}', '\u{2067}', '\u{FFFF}', '\u{061C}'] {
        let svg = timbre_svg(&format!("A{c}B"), Couleur::Rouge);
        assert!(!svg.contains(c), "{c:?} dans {svg}");
    }
}
