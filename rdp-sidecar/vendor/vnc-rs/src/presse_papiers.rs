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
//!   moins une séquence multi-octets se lisent en UTF-8 ; tout le reste en
//!   Latin-1, comme le veut la norme ;
//! - vers le serveur : Latin-1 tant que le serveur n'a pas montré qu'il parle
//!   UTF-8, UTF-8 ensuite, pour le reste de la session.
//!
//! Limite (écrite dans SECURITY.md) : un texte Latin-1 qui se trouve former de
//! l'UTF-8 valide (« Ã© », octets C3 A9, est relu « é ») est mal lu ; en
//! français courant, une majuscule accentuée suivie d'un signe de
//! ponctuation ou d'un symbole n'arrive guère. Un serveur UTF-8 qui n'a encore
//! rien copié d'accentué reçoit du Latin-1, qu'il peut refuser.

/// Le texte lu dans un `ServerCutText`, et s'il a été reconnu comme UTF-8.
#[must_use]
pub fn decoder_texte_coupe(octets: &[u8]) -> (String, bool) {
    if !octets.is_ascii() {
        if let Ok(texte) = std::str::from_utf8(octets) {
            return (texte.to_owned(), true);
        }
    }
    (octets.iter().map(|&o| char::from(o)).collect(), false)
}

/// Les octets d'un `ClientCutText` : UTF-8 si le serveur a montré qu'il le
/// parle, sinon Latin-1 (ce qui n'y a pas de place devient « ? »).
#[must_use]
pub fn encoder_texte_coupe(texte: &str, utf8: bool) -> Vec<u8> {
    if utf8 {
        texte.as_bytes().to_vec()
    } else {
        texte
            .chars()
            .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
            .collect()
    }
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

    /// Vers le serveur : Latin-1 par défaut (« ? » pour ce qui n'y tient
    /// pas), UTF-8 une fois que le serveur l'a montré.
    #[test]
    fn le_texte_part_en_latin1_puis_en_utf8_quand_le_serveur_l_a_montre() {
        assert_eq!(encoder_texte_coupe("é€", false), vec![0xE9, b'?']);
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
}
