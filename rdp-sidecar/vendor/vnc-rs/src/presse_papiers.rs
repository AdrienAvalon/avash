//! Le codage du texte des presse-papiers RFB (`ServerCutText`, `ClientCutText`).
//!
//! RFC 6143 (7.5.6, 7.6.4) le veut en Latin-1. La plupart des serveurs
//! modernes y mettent pourtant de l'UTF-8 (rustvncserver, celui de la suite
//! bout en bout, l'écrit par `text.as_bytes()` et refuse à l'entrée tout ce
//! qui n'est pas de l'UTF-8 valide) : lu octet par octet, « é » arrivait
//! « Ã© » dans le presse-papiers du poste (audit du 2 décembre 2026, #191).
//!
//! Le pseudo-encodage « Extended Clipboard » (UTF-8 compressé par zlib, avec
//! sa négociation de capacités et ses quatre actions) aurait réglé la
//! question pour les seuls serveurs qui le connaissent, mais aucun serveur de
//! test ne le parle et il ouvre un second parseur, compressé, sur une entrée
//! non fiable. Choix retenu, une heuristique bornée :
//!
//! - du serveur : des octets qui forment de l'UTF-8 valide ET contiennent au
//!   moins une séquence multi-octets se lisent en UTF-8, de même qu'un texte
//!   dont la seule faute est une séquence coupée à la fin, si le début montre
//!   déjà de l'UTF-8 (un serveur qui tronque à une borne d'octets) ; tout le
//!   reste en windows-1252, sur-ensemble du Latin-1 de la norme que parlent
//!   UltraVNC et TightVNC sous Windows (« ’ », « “ », « € », « – » entre 0x80
//!   et 0x9F, relecture adverse) ;
//! - vers le serveur : windows-1252 tant que le serveur n'a pas montré qu'il
//!   parle UTF-8, UTF-8 ensuite pour le reste de la session ; et UTF-8 aussi
//!   pour un texte que 1252 ne sait pas écrire (un idéogramme), plutôt que de
//!   l'amputer en « ? » : un serveur Latin-1 strict y lit alors les octets
//!   UTF-8 (« 漢 » devient « æ¼¢ »).
//!
//! Limites (écrites dans SECURITY.md) : un texte 1252 qui se trouve former de
//! l'UTF-8 valide (« Ã© », octets C3 A9, est relu « é ») est mal lu ; un
//! serveur UTF-8 qui n'a encore rien copié d'accentué reçoit du 1252, qu'il
//! peut refuser.

/// Les caractères de windows-1252 entre 0x80 et 0x9F ; `None` pour les cinq
/// positions non définies, qui restent le caractère de contrôle de même code
/// (comme le fait le décodeur WHATWG).
const CP1252_HAUT: [Option<char>; 32] = [
    Some('€'),
    None,
    Some('‚'),
    Some('ƒ'),
    Some('„'),
    Some('…'),
    Some('†'),
    Some('‡'),
    Some('ˆ'),
    Some('‰'),
    Some('Š'),
    Some('‹'),
    Some('Œ'),
    None,
    Some('Ž'),
    None,
    None,
    Some('‘'),
    Some('’'),
    Some('“'),
    Some('”'),
    Some('•'),
    Some('–'),
    Some('—'),
    Some('˜'),
    Some('™'),
    Some('š'),
    Some('›'),
    Some('œ'),
    None,
    Some('ž'),
    Some('Ÿ'),
];

fn depuis_1252(o: u8) -> char {
    match o {
        0x80..=0x9F => CP1252_HAUT[usize::from(o - 0x80)].unwrap_or(char::from(o)),
        _ => char::from(o),
    }
}

fn vers_1252(c: char) -> Option<u8> {
    let code = u32::from(c);
    if code < 0x80 || (0xA0..=0xFF).contains(&code) {
        return u8::try_from(code).ok();
    }
    if let Some(i) = CP1252_HAUT.iter().position(|&x| x == Some(c)) {
        return u8::try_from(0x80 + i).ok();
    }
    // Les cinq positions non définies se réécrivent telles qu'elles ont été lues.
    match code {
        0x81 | 0x8D | 0x8F | 0x90 | 0x9D => u8::try_from(code).ok(),
        _ => None,
    }
}

/// Le texte lu dans un `ServerCutText`, et s'il a été reconnu comme UTF-8.
#[must_use]
pub fn decoder_texte_coupe(octets: &[u8]) -> (String, bool) {
    if !octets.is_ascii() {
        match std::str::from_utf8(octets) {
            Ok(texte) => return (texte.to_owned(), true),
            // Seule faute : une séquence coupée à la fin, et le début montre
            // déjà de l'UTF-8 (sinon « café » en Latin-1, 0xE9 final, passerait).
            Err(e) if e.error_len().is_none() && !octets[..e.valid_up_to()].is_ascii() => {
                return (String::from_utf8_lossy(octets).into_owned(), true);
            }
            Err(_) => {}
        }
    }
    (octets.iter().map(|&o| depuis_1252(o)).collect(), false)
}

/// Les octets d'un `ClientCutText` : UTF-8 si le serveur a montré qu'il le
/// parle, ou si windows-1252 ne sait pas écrire le texte ; windows-1252 sinon.
#[must_use]
pub fn encoder_texte_coupe(texte: &str, utf8: bool) -> Vec<u8> {
    if !utf8 {
        if let Some(octets) = texte.chars().map(vers_1252).collect::<Option<Vec<u8>>>() {
            return octets;
        }
    }
    texte.as_bytes().to_vec()
}

#[cfg(test)]
mod tests_presse_papiers {
    use super::{decoder_texte_coupe, encoder_texte_coupe};

    /// #191 : les octets UTF-8 d'un serveur moderne (« é », « € », un
    /// idéogramme) se lisent tels quels, plus en « Ã© ».
    #[test]
    fn de_l_utf8_valide_et_multi_octets_se_lit_en_utf8() {
        assert_eq!(
            decoder_texte_coupe("été € 漢".as_bytes()),
            ("été € 漢".to_owned(), true)
        );
    }

    /// Un serveur fidèle à la norme envoie du Latin-1 : 0xE9 seul n'est pas de
    /// l'UTF-8 valide, il reste « é ».
    #[test]
    fn du_latin1_qui_n_est_pas_de_l_utf8_reste_du_latin1() {
        assert_eq!(
            decoder_texte_coupe(&[b'c', 0xE9, b'!']),
            ("cé!".to_owned(), false)
        );
        // Une séquence tronquée en fin de texte non plus.
        assert_eq!(decoder_texte_coupe(&[b'a', 0xC3]), ("aÃ".to_owned(), false));
    }

    /// De l'ASCII pur ne dit rien de l'encodage du serveur : il ne bascule pas
    /// la session en UTF-8.
    #[test]
    fn l_ascii_ne_prouve_pas_l_utf8() {
        assert_eq!(decoder_texte_coupe(b"abc"), ("abc".to_owned(), false));
        assert_eq!(decoder_texte_coupe(b""), (String::new(), false));
    }

    /// La limite de l'heuristique, verrouillée pour qu'elle reste écrite : du
    /// Latin-1 qui forme de l'UTF-8 valide est relu en UTF-8.
    #[test]
    fn la_limite_du_latin1_qui_ressemble_a_de_l_utf8_est_assumee() {
        assert_eq!(decoder_texte_coupe(&[0xC3, 0xA9]), ("é".to_owned(), true));
    }

    /// Vers le serveur : windows-1252 par défaut, UTF-8 une fois que le
    /// serveur l'a montré.
    #[test]
    fn le_texte_part_en_1252_puis_en_utf8_quand_le_serveur_l_a_montre() {
        assert_eq!(encoder_texte_coupe("é€", false), vec![0xE9, 0x80]);
        assert_eq!(encoder_texte_coupe("é€", true), "é€".as_bytes());
    }

    /// Aller-retour : ce qui a été lu se réécrit à l'identique dans le même
    /// codage (la propriété que la cible de fuzz `vnc_texte_coupe` éprouve).
    #[test]
    fn un_texte_lu_se_reecrit_a_l_identique_dans_son_codage() {
        for octets in [
            &b"abc"[..],
            &[0xE9, 0xFF, 0x80],
            "déjà".as_bytes(),
            &[0xC3, 0x28],
        ] {
            let (texte, utf8) = decoder_texte_coupe(octets);
            assert_eq!(encoder_texte_coupe(&texte, utf8), octets);
        }
    }

    /// Relecture adverse de #191 : UltraVNC et TightVNC sous Windows envoient
    /// leur presse-papiers en windows-1252, dont 0x80 à 0x9F portent « € »,
    /// « ’ », « “ », « ” », « – ». Lus en Latin-1, ils devenaient des
    /// caractères de contrôle invisibles.
    #[test]
    fn le_repli_se_lit_en_windows_1252() {
        let (texte, utf8) = decoder_texte_coupe(&[
            0x93, b'a', 0x94, b' ', 0x92, b' ', 0x80, b' ', 0x96, b' ', 0xE9,
        ]);
        assert_eq!(texte, "“a” ’ € – é");
        assert!(!utf8);
        // Les cinq octets que 1252 ne définit pas restent ce qu'ils sont.
        assert_eq!(decoder_texte_coupe(&[0x81, 0x8D]).0, "\u{81}\u{8D}");
    }

    /// Un serveur qui tronque son texte à une borne d'octets coupe parfois
    /// une séquence UTF-8 en fin de texte : c'est encore de l'UTF-8 (la
    /// séquence coupée se marque « � »), pourvu que le début en montre déjà.
    /// Un Latin-1 qui finit par « é » (0xE9, octet de tête UTF-8) n'en est pas.
    #[test]
    fn une_sequence_utf8_coupee_en_fin_de_texte_reste_de_l_utf8() {
        let mut coupe = "déjà vu".as_bytes().to_vec();
        coupe.extend_from_slice(&"€".as_bytes()[..2]);
        assert_eq!(
            decoder_texte_coupe(&coupe),
            ("déjà vu\u{FFFD}".to_owned(), true)
        );
        assert_eq!(
            decoder_texte_coupe(&[b'c', b'a', b'f', 0xE9]),
            ("café".to_owned(), false)
        );
    }

    /// Vers le serveur : un texte que windows-1252 ne sait pas écrire part en
    /// UTF-8 plutôt que d'être amputé en « ? » ; un serveur Latin-1 strict y
    /// lira les octets UTF-8 (« ’ » écrit en 1252 passe, « 漢 » devient
    /// « æ¼¢ »).
    #[test]
    fn un_texte_hors_de_1252_part_en_utf8() {
        assert_eq!(encoder_texte_coupe("’ €", false), vec![0x92, b' ', 0x80]);
        assert_eq!(encoder_texte_coupe("漢 é", false), "漢 é".as_bytes());
    }
}
