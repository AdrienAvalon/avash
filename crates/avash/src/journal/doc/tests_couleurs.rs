// Option « Couleurs » des documents : le modèle garde le style SGR
// de chaque caractère de sortie, le masquage passe sur le texte brut, et le
// rendu réaligne les styles autour de ce qui a été masqué.

use super::couleurs::{ligne_html, realigner, rgb, sortie_html, Couleur, Style};
use super::modele::lignes_stylees;

const ROUGE: Style = Style {
    couleur: Some(Couleur::Palette(1)),
    gras: false,
};
const GRAS: Style = Style {
    couleur: None,
    gras: true,
};

#[test]
fn les_sequences_sgr_donnent_couleur_et_gras_le_reste_est_retire() {
    let (lignes, styles) = lignes_stylees(
        "\x1b[31mR\x1b[0m\x1b[1mG\x1b[22mn\x1b[4;7;41mx\x1b[m\x1b[38;5;208mo\x1b[39m\x1b[38;2;1;2;3md\x1b[m\x1b[48;5;1mf\x1b[38:5:2mc\r\n",
    );
    assert_eq!(lignes, ["RGnxodfc"]);
    let s = &styles[0];
    assert_eq!(s[0], ROUGE);
    assert_eq!(s[1], GRAS);
    assert_eq!(s[2], Style::default());
    // Souligné, inversé, fond : retirés, le style ne change pas.
    assert_eq!(s[3], Style::default());
    assert_eq!(s[4].couleur, Some(Couleur::Palette(208)));
    assert_eq!(s[5].couleur, Some(Couleur::Directe(1, 2, 3)));
    // `48;5;1` : le 1 est la couleur du fond, pas du gras.
    assert_eq!(s[6], Style::default());
    // La forme à deux-points n'est pas lue.
    assert_eq!(s[7], Style::default());
}

#[test]
fn les_styles_suivent_les_reecritures_de_la_ligne() {
    // `ls --color` : remise à zéro puis couleur ; un CR réécrit par-dessus.
    let (lignes, styles) = lignes_stylees("ab\x1b[32mcd\x1b[0m\rX\r\n");
    assert_eq!(lignes, ["Xbcd"]);
    assert_eq!(styles[0][0], Style::default());
    assert_eq!(styles[0][2].couleur, Some(Couleur::Palette(2)));
    // Espaces de fin retirés : les styles aussi.
    let (lignes, styles) = lignes_stylees("\x1b[31mok   \x1b[0m\r\n");
    assert_eq!(lignes, ["ok"]);
    assert_eq!(styles[0].len(), 2);
}

/// Un vecteur de styles par ligne : vide pour une ligne sans style (des
/// séquences mal formées n'en donnent aucun), un style par caractère sinon.
#[test]
fn une_ligne_sans_style_n_a_aucun_style_une_ligne_stylee_un_par_caractere() {
    let (lignes, styles) = lignes_stylees(
        "fin\x1b[38;5;\x1b[38;2;999;1;2m\x1b[48;5;1mfond\x1b[38:5:2mcolon\r\nab\x1b[32mcd\r\n",
    );
    assert_eq!(lignes, ["finfondcolon", "abcd"]);
    assert_eq!(styles.len(), lignes.len());
    assert!(styles[0].is_empty(), "{:?}", styles[0]);
    assert_eq!(styles[1].len(), 4);
    assert_eq!(styles[1][2].couleur, Some(Couleur::Palette(2)));
    // Rendu et réalignement acceptent la ligne sans style.
    assert_eq!(ligne_html(&lignes[0], &styles[0]), "finfondcolon");
    assert_eq!(
        realigner(&lignes[0], &styles[0], "fin••••colon"),
        [Style::default(); 12]
    );
}

#[test]
fn la_palette_est_celle_de_xterm() {
    assert_eq!(rgb(Couleur::Palette(1)), (0xcd, 0, 0));
    assert_eq!(rgb(Couleur::Palette(12)), (0x5c, 0x5c, 0xff));
    assert_eq!(rgb(Couleur::Palette(208)), (0xff, 0x87, 0x00));
    assert_eq!(rgb(Couleur::Palette(244)), (0x80, 0x80, 0x80));
}

#[test]
fn le_html_echappe_tout_et_n_ouvre_que_des_span_de_style() {
    let texte = "<b>&\"'\x1b";
    let html = ligne_html(texte, &[ROUGE; 7]);
    assert_eq!(
        html,
        "<span style=\"color:#cd0000\">&lt;b&gt;&amp;&quot;&#39;?</span>"
    );
    // Des styles qui ne suivent pas le texte : pas de couleur du tout.
    assert_eq!(ligne_html("<x>", &[ROUGE]), "&lt;x&gt;");
    let (_, html) = sortie_html("\x1b[1;35m</pre><script>\x1b[0m\r\n");
    assert_eq!(
        html,
        ["<span style=\"color:#cd00cd;font-weight:bold\">&lt;/pre&gt;&lt;script&gt;</span>"]
    );
}

/// Le masquage remplace un secret au milieu d'une ligne colorée : le début
/// et la fin gardent leurs styles, le masque n'en a aucun, et aucun style ne
/// coupe une marque.
#[test]
fn realigner_garde_les_bords_et_ne_colore_jamais_un_masque() {
    let avant = "token=Abc123 ok";
    let mut styles = vec![ROUGE; avant.chars().count()];
    styles[13] = GRAS;
    let apres = "token=•••• ok";
    let s = realigner(avant, &styles, apres);
    assert_eq!(s.len(), apres.chars().count());
    assert!(s[..6].iter().all(|x| *x == ROUGE), "{s:?}");
    assert!(s[6..10].iter().all(|x| *x == Style::default()), "{s:?}");
    assert_eq!(s[11], GRAS);
    // Le secret commençait par le caractère du masque : le début commun
    // entamerait la marque, il s'arrête avant elle.
    let avant = "k=•x9 fin";
    let s = realigner(avant, &[ROUGE; 9], "k=•••• fin");
    assert!(s[2..6].iter().all(|x| *x == Style::default()), "{s:?}");
    // Anonymisation : `<SERVER_1>` sans style, même si la fin commune
    // l'entame (`>` d'origine).
    let s = realigner("srv-web>", &[ROUGE; 8], "<SERVER_1>");
    assert!(s.iter().all(|x| *x == Style::default()), "{s:?}");
}

/// Les contrôles bidirectionnels (U+202E, U+2066 à U+2069) d'une sortie
/// colorée ne passent pas dans un bloc `<pre>` : le texte s'afficherait
/// retourné dans un document fait pour être relu et rejoué.
#[test]
fn un_controle_bidirectionnel_ne_passe_pas_dans_un_bloc_pre() {
    for bidi in [
        '\u{202E}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}', '\u{200F}', '\u{200E}',
        '\u{061C}',
    ] {
        let html = ligne_html(&format!("ok{bidi}x"), &[ROUGE, ROUGE, ROUGE, ROUGE]);
        assert!(!html.contains(bidi), "{bidi:?} : {html}");
        let (_, html) = sortie_html(&format!("\x1b[31mok{bidi}x\x1b[0m\r\n"));
        assert!(
            html.iter().all(|h| !h.contains(bidi)),
            "{bidi:?} : {html:?}"
        );
    }
}
