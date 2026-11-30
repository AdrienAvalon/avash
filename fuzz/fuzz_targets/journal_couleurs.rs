//! Les couleurs des sorties dans les documents (`journal::doc::couleurs`,
//! option « Couleurs » de la 0.18.1) : une sortie quelconque du serveur
//! (séquences SGR complètes, coupées, à deux-points, paramètres immenses,
//! CR, effacements, HTML, contrôles) passe par l'écran virtuel du modèle,
//! qui garde le style de chaque caractère, puis par le convertisseur en
//! HTML.
//!
//! Ce qui doit tenir : aucune panique ; une ligne HTML par ligne rendue ;
//! aucun caractère de contrôle (ESC compris) dans le HTML ; seules des
//! balises `<span style="…">` aux valeurs du rendu (`color:#rrggbb`,
//! `font-weight:bold`) et leurs `</span>`, équilibrées ; balises retirées et
//! entités décodées, le texte est exactement celui de la ligne rendue.
//! Puis le réalignement des styles sur un texte réécrit (un masque `••••` au
//! milieu) : autant de styles que de caractères, et aucun sur le masque.
#![no_main]

use avash::journal::doc::couleurs::{ligne_html, realigner, sortie_html, Style};
use avash::journal::doc::modele::lignes_stylees;
use libfuzzer_sys::fuzz_target;

/// Le texte d'une ligne HTML du convertisseur, balises vérifiées et retirées.
fn texte(html: &str) -> String {
    let mut t = String::new();
    let mut reste = html;
    let mut profondeur = 0usize;
    while let Some(i) = reste.find('<') {
        t.push_str(&reste[..i]);
        reste = &reste[i..];
        if let Some(r) = reste.strip_prefix("</span>") {
            assert!(profondeur > 0, "</span> sans ouverture : {html:?}");
            profondeur -= 1;
            reste = r;
            continue;
        }
        let r = reste
            .strip_prefix("<span style=\"")
            .unwrap_or_else(|| panic!("balise inattendue : {html:?}"));
        let fin = r.find("\">").expect("balise fermée");
        for decl in r[..fin].split(';') {
            let ok = decl == "font-weight:bold"
                || (decl.len() == 13
                    && decl.starts_with("color:#")
                    && decl[7..].chars().all(|c| c.is_ascii_hexdigit()));
            assert!(ok, "style inattendu : {decl:?}");
        }
        assert_eq!(profondeur, 0, "span imbriqués : {html:?}");
        profondeur += 1;
        reste = &r[fin + 2..];
    }
    assert_eq!(profondeur, 0, "span jamais fermé : {html:?}");
    t.push_str(reste);
    assert!(!t.contains('>'), "« > » non échappé : {html:?}");
    t.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fuzz_target!(|data: &[u8]| {
    let sortie = String::from_utf8_lossy(data);
    let (lignes, html) = sortie_html(&sortie);
    assert_eq!(lignes.len(), html.len());
    for (l, h) in lignes.iter().zip(&html) {
        assert!(!h.chars().any(char::is_control), "contrôle dans {h:?}");
        assert_eq!(&texte(h), l, "texte perdu ou ajouté : {h:?}");
    }
    let (lignes, styles) = lignes_stylees(&sortie);
    for (l, s) in lignes.iter().zip(&styles) {
        assert_eq!(l.chars().count(), s.len(), "un style par caractère : {l:?}");
        // Un masque au milieu de la ligne.
        let n = l.chars().count();
        let milieu: String = l.chars().take(n / 2).chain("••••".chars()).chain(l.chars().skip(n / 2 + n / 4)).collect();
        let r = realigner(l, s, &milieu);
        assert_eq!(r.len(), milieu.chars().count());
        let debut = n / 2;
        for k in debut..debut + 4 {
            assert_eq!(r[k], Style::default(), "le masque a un style : {milieu:?}");
        }
        let _ = ligne_html(&milieu, &r);
    }
});
