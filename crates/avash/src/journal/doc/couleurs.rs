//! Les couleurs des sorties dans les documents (option « Couleurs »).
//!
//! Le modèle ([`super::modele`]) rend chaque sortie en texte brut, et garde à
//! côté, caractère par caractère, le [`Style`] que les séquences SGR du
//! serveur lui donnaient : couleur du texte (SGR 30 à 37, 90 à 97, `38;5;n`,
//! `38;2;r;g;b`, 39 pour la couleur par défaut), gras (1, 22) et remise à
//! zéro (0). Tout le reste (fond, souligné, inversé, formes à deux-points)
//! est retiré.
//!
//! # Sûreté
//!
//! - **Le masquage passe sur le texte brut**, jamais sur le HTML : les règles
//!   de [`super::masquage`] et de `masquer_secrets` ne changent pas. Les
//!   styles sont ensuite **réalignés** sur le texte masqué
//!   ([`realigner`]) : seul ce qui est resté identique au début et à la fin
//!   de la ligne garde sa couleur ; ce que le masquage ou l'anonymisation a
//!   remplacé n'en a aucune, et un masque (`••••`) ou une marque
//!   (`<SERVER_1>`) n'est jamais coupé par un changement de style. Un style
//!   ne porte qu'une couleur et un gras : ni texte ni longueur du serveur n'y
//!   entrent, il ne peut rien dire d'un secret masqué.
//! - **Le HTML est fermé** : `<pre>` et `<span style="…">` seulement, les
//!   valeurs de style écrites par nous (`#rrggbb`, `font-weight:bold`), le
//!   texte échappé (`&`, `<`, `>`, `"`, `'`). Aucun caractère de contrôle,
//!   ESC compris, n'atteint le document : le modèle les a déjà retirés, et
//!   [`ligne_html`] les remplace encore par `?` (cible cargo-fuzz
//!   `journal_couleurs`).
//! - Un bloc `<pre>` est un bloc HTML de type 1 en `CommonMark` : rien n'y est
//!   lu comme du Markdown, et il ne finit qu'à la ligne qui porte `</pre>`,
//!   qu'une sortie échappée ne peut pas écrire.
//!
//! GitHub retire les attributs `style` à l'affichage : la sortie y reste
//! lisible, sans couleurs. VS Code, Obsidian et Typora les montrent.

use std::fmt::Write as _;

/// Une couleur de texte : une des 256 de la palette du terminal, ou une
/// couleur directe (`38;2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Couleur {
    Palette(u8),
    Directe(u8, u8, u8),
}

/// Le style d'un caractère de sortie. `Style::default()` : texte ordinaire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Style {
    pub couleur: Option<Couleur>,
    pub gras: bool,
}

impl Style {
    /// Applique une séquence SGR (`CSI … m`) de paramètres `p` ; `p` vide vaut
    /// une remise à zéro, comme `CSI m`.
    pub(super) fn sgr(&mut self, p: &[u16]) {
        if p.is_empty() {
            *self = Style::default();
            return;
        }
        let mut i = 0;
        while i < p.len() {
            match p[i] {
                0 => *self = Style::default(),
                1 => self.gras = true,
                22 => self.gras = false,
                n @ 30..=37 => self.couleur = Some(Couleur::Palette((n - 30) as u8)),
                39 => self.couleur = None,
                n @ 90..=97 => self.couleur = Some(Couleur::Palette((n - 90 + 8) as u8)),
                38 | 48 | 58 => {
                    // Couleur étendue : ses paramètres sont avalés, même pour
                    // le fond (48) et le soulignement (58) qu'on ne rend pas,
                    // sans quoi `48;5;1` passerait pour du gras.
                    let texte = p[i] == 38;
                    match p.get(i + 1) {
                        Some(5) => {
                            if let (true, Some(&n)) = (texte, p.get(i + 2)) {
                                if let Ok(n) = u8::try_from(n) {
                                    self.couleur = Some(Couleur::Palette(n));
                                }
                            }
                            i += 2;
                        }
                        Some(2) => {
                            if let (true, Some(&[r, g, b])) = (texte, p.get(i + 2..i + 5)) {
                                if let (Ok(r), Ok(g), Ok(b)) =
                                    (u8::try_from(r), u8::try_from(g), u8::try_from(b))
                                {
                                    self.couleur = Some(Couleur::Directe(r, g, b));
                                }
                            }
                            i += 4;
                        }
                        // Forme inconnue : on ne sait pas combien avaler, le
                        // reste de la séquence est ignoré.
                        _ => return,
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn css(self) -> Option<String> {
        let mut css = String::new();
        if let Some(c) = self.couleur {
            let (r, g, b) = rgb(c);
            let _ = write!(css, "color:#{r:02x}{g:02x}{b:02x}");
        }
        if self.gras {
            if !css.is_empty() {
                css.push(';');
            }
            css.push_str("font-weight:bold");
        }
        (!css.is_empty()).then_some(css)
    }
}

/// Les 16 couleurs de base, celles de xterm.
const BASE: [(u8, u8, u8); 16] = [
    (0x00, 0x00, 0x00),
    (0xcd, 0x00, 0x00),
    (0x00, 0xcd, 0x00),
    (0xcd, 0xcd, 0x00),
    (0x00, 0x00, 0xee),
    (0xcd, 0x00, 0xcd),
    (0x00, 0xcd, 0xcd),
    (0xe5, 0xe5, 0xe5),
    (0x7f, 0x7f, 0x7f),
    (0xff, 0x00, 0x00),
    (0x00, 0xff, 0x00),
    (0xff, 0xff, 0x00),
    (0x5c, 0x5c, 0xff),
    (0xff, 0x00, 0xff),
    (0x00, 0xff, 0xff),
    (0xff, 0xff, 0xff),
];

/// La couleur en rouge, vert, bleu : palette de xterm (16 de base, cube
/// 6×6×6, 24 gris).
#[must_use]
pub fn rgb(c: Couleur) -> (u8, u8, u8) {
    match c {
        Couleur::Directe(r, g, b) => (r, g, b),
        Couleur::Palette(n) if n < 16 => BASE[usize::from(n)],
        Couleur::Palette(n) if n < 232 => {
            let k = n - 16;
            let niveau = |v: u8| if v == 0 { 0 } else { 55 + 40 * v };
            (niveau(k / 36), niveau((k / 6) % 6), niveau(k % 6))
        }
        Couleur::Palette(n) => {
            let g = 8 + 10 * (n - 232);
            (g, g, g)
        }
    }
}

/// Les styles de `avant` (un style par caractère) réalignés sur `apres`, le
/// même texte après masquage ou anonymisation : le début et la fin restés
/// identiques gardent leur style, le milieu remplacé n'en a pas. Une marque
/// (`••••`, `<SERVER_1>`) que ce début ou cette fin entamerait est rendue
/// entière au milieu : un style ne la coupe jamais.
#[must_use]
pub fn realigner(avant: &str, styles: &[Style], apres: &str) -> Vec<Style> {
    let a: Vec<char> = avant.chars().collect();
    let b: Vec<char> = apres.chars().collect();
    let mut sortie = vec![Style::default(); b.len()];
    if styles.len() != a.len() {
        return sortie;
    }
    let mut debut = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let reste = a.len().min(b.len()) - debut;
    let mut fin = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(reste)
        .take_while(|(x, y)| x == y)
        .count();
    if a.len() != b.len() || debut != a.len() {
        for m in marques(&b) {
            // La marque entamée par le début ou par la fin : ils s'arrêtent
            // avant elle.
            if m.start < debut && debut < m.end {
                debut = m.start;
            }
            let depuis_la_fin = b.len() - fin;
            if m.start < depuis_la_fin && depuis_la_fin < m.end {
                fin = b.len() - m.end;
            }
        }
    }
    sortie[..debut].copy_from_slice(&styles[..debut]);
    let (fa, fb) = (a.len() - fin, b.len() - fin);
    sortie[fb..].copy_from_slice(&styles[fa..]);
    sortie
}

/// Les marques du masquage et de l'anonymisation dans `texte`, en indices
/// de caractères : une suite de `•`, et `<MOT_n>` (majuscules, chiffres).
fn marques(texte: &[char]) -> Vec<std::ops::Range<usize>> {
    let mut v = Vec::new();
    let mut i = 0;
    while i < texte.len() {
        if texte[i] == '•' {
            let debut = i;
            while i < texte.len() && texte[i] == '•' {
                i += 1;
            }
            v.push(debut..i);
            continue;
        }
        if texte[i] == '<' {
            let mut j = i + 1;
            while j < texte.len()
                && (texte[j].is_ascii_uppercase() || texte[j] == '_' || texte[j].is_ascii_digit())
            {
                j += 1;
            }
            if j < texte.len() && texte[j] == '>' && j > i + 1 {
                v.push(i..j + 1);
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    v
}

/// Échappe un caractère pour le HTML ; un caractère de contrôle, un contrôle
/// bidirectionnel ou un non-caractère ([`super::bandeau::interdit`]) devient
/// `?`, comme partout ailleurs dans le document.
fn echapper(c: char, html: &mut String) {
    match c {
        '&' => html.push_str("&amp;"),
        '<' => html.push_str("&lt;"),
        '>' => html.push_str("&gt;"),
        '"' => html.push_str("&quot;"),
        '\'' => html.push_str("&#39;"),
        c if super::bandeau::interdit(c) => html.push('?'),
        c => html.push(c),
    }
}

/// Une ligne en HTML : le texte échappé, chaque suite de même style dans un
/// `<span style="…">` (rien autour du texte ordinaire). Des styles en
/// nombre différent des caractères : la ligne sort sans couleur.
#[must_use]
pub fn ligne_html(texte: &str, styles: &[Style]) -> String {
    let n = texte.chars().count();
    let mut html = String::with_capacity(texte.len() + 16);
    let mut ouvert: Option<Style> = None;
    for (k, c) in texte.chars().enumerate() {
        let style = if styles.len() == n {
            styles[k]
        } else {
            Style::default()
        };
        if ouvert != Some(style) {
            if ouvert.is_some_and(|s| s.css().is_some()) {
                html.push_str("</span>");
            }
            if let Some(css) = style.css() {
                let _ = write!(html, "<span style=\"{css}\">");
            }
            ouvert = Some(style);
        }
        echapper(c, &mut html);
    }
    if ouvert.is_some_and(|s| s.css().is_some()) {
        html.push_str("</span>");
    }
    html
}

/// Une ligne porte-t-elle au moins un caractère stylé ?
#[must_use]
pub fn a_du_style(styles: &[Style]) -> bool {
    styles.iter().any(|s| *s != Style::default())
}

/// Le bloc `<pre>` de `lignes`, chacune avec ses styles.
pub(super) fn bloc_pre<'a>(md: &mut String, lignes: impl Iterator<Item = (&'a str, &'a [Style])>) {
    md.push_str("<pre>\n");
    for (texte, styles) in lignes {
        md.push_str(&ligne_html(texte, styles));
        md.push('\n');
    }
    md.push_str("</pre>\n\n");
}

/// Le HTML d'une sortie brute du serveur : les lignes que le modèle en tire
/// (séquences retirées, CR et effacements appliqués), chacune en HTML. Pour
/// la cible cargo-fuzz `journal_couleurs` : elle vérifie que le texte de ce
/// HTML, balises retirées et entités décodées, est exactement celui des
/// lignes, et qu'aucun caractère de contrôle n'en sort.
#[doc(hidden)]
#[must_use]
pub fn sortie_html(sortie: &str) -> (Vec<String>, Vec<String>) {
    let (lignes, styles) = super::modele::lignes_stylees(sortie);
    let html = lignes
        .iter()
        .zip(&styles)
        .map(|(l, s)| ligne_html(l, s))
        .collect();
    (lignes, html)
}
