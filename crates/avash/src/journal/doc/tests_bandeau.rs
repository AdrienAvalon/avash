//! Tests du bandeau des documents et des bornes des champs libres.

use super::bandeau::*;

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
fn le_bandeau_par_defaut_est_vide_et_sans_libelle() {
    assert_eq!(Bandeau::default(), Bandeau::Aucun);
    assert_eq!(libelle(&Bandeau::Aucun), None);
    assert!(valider(&Bandeau::Aucun).is_ok());
}

#[test]
fn le_texte_libre_est_le_libelle() {
    let b = Bandeau::Texte("Brouillon".into());
    assert_eq!(libelle(&b), Some("Brouillon"));
}

#[test]
fn bandeau_gris_bien_forme() {
    let svg = bandeau_svg("PROJET ATLAS");
    bien_forme(&svg).unwrap();
    assert!(svg.contains(&format!("fill=\"{FOND}\"")));
    assert!(svg.contains(&format!("stroke=\"{BORDURE}\"")));
    assert!(svg.contains(&format!("fill=\"{ENCRE}\"")));
    assert!(svg.contains("text-anchor=\"middle\""));
    assert!(svg.contains(">PROJET ATLAS</text>"));
}

#[test]
fn bandeau_plus_large_pour_texte_plus_long() {
    let largeur = |s: &str| -> u32 {
        let a = s.split("width=\"").nth(1).unwrap();
        a.split('"').next().unwrap().parse().unwrap()
    };
    assert!(largeur(&bandeau_svg("PROJET ATLAS")) > largeur(&bandeau_svg("ATLAS")));
}

#[test]
fn injection_echappee() {
    let s = bandeau_svg("</text><script>alert(1)</script>&\"'");
    assert!(!s.contains("<script"));
    assert!(s.contains("&lt;/text&gt;&lt;script&gt;"));
    bien_forme(&s).unwrap();
}

#[test]
fn caracteres_de_controle_neutralises_dans_le_svg() {
    let s = bandeau_svg("A\u{0}B\u{1b}C\nD");
    assert!(s.contains(">A B C D</text>"));
    bien_forme(&s).unwrap();
}

#[test]
fn texte_libre_refuse() {
    let essai = |t: &str| valider(&Bandeau::Texte(t.to_string()));
    assert!(essai("Brouillon:v2").is_ok());
    assert!(essai(&"é".repeat(TEXTE_LIBRE_MAX)).is_ok());
    assert!(essai(&"é".repeat(TEXTE_LIBRE_MAX + 1)).is_err());
    assert!(essai("").is_err());
    assert!(essai("  \t ").is_err());
    assert!(essai("a\nb").is_err());
    assert!(essai("a\u{7}b").is_err());
}

#[test]
fn les_champs_sont_bornes_et_sans_controle_bidirectionnel() {
    // La page envoie ce qu'elle veut. Le titre et l'auteur sont bornés à 200 caractères, et un
    // contrôle bidirectionnel (« Trojan Source ») ou un non-caractère y est
    // refusé comme un caractère de contrôle, dans le bandeau aussi.
    assert!(valider(&Bandeau::Texte("Projet\u{200F}exemple".into())).is_err());
    assert!(valider(&Bandeau::Texte("Projet\u{FFFE}".into())).is_err());
    assert!(borner("titre", &"x".repeat(CHAMP_MAX)).is_ok());
    assert!(borner("titre", &"x".repeat(CHAMP_MAX + 1)).is_err());
    assert!(borner("auteur", "Ada\u{202D}").is_err());
    assert!(borner("auteur", "A.\u{2066}Martin").is_err());
    assert!(borner_longueur("titre", &"é".repeat(CHAMP_MAX + 1)).is_err());
    // Le SVG ne porte jamais ces caractères, quoi qu'on lui passe.
    for c in ['\u{202E}', '\u{2067}', '\u{FFFF}', '\u{061C}'] {
        let svg = bandeau_svg(&format!("A{c}B"));
        assert!(!svg.contains(c), "{c:?} dans {svg}");
    }
}
