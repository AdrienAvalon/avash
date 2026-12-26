//! Ligne de commande de Windows : un seul texte, que le programme lancé
//! redécoupe en arguments. Les règles sont celles de `CommandLineToArgvW` et
//! de la bibliothèque C de Microsoft ; se tromper d'une barre oblique, c'est
//! laisser un argument en devenir deux.

use std::io;

const GUILLEMET: u16 = b'"' as u16;
const ANTISLASH: u16 = b'\\' as u16;

fn doit_etre_cite(argument: &[u16]) -> bool {
    argument.is_empty()
        || argument
            .iter()
            .any(|&c| c == u16::from(b' ') || c == u16::from(b'\t') || c == GUILLEMET)
}

/// Ajoute `argument` à `ligne`, entre guillemets s'il le faut.
///
/// Devant un guillemet, chaque barre oblique inverse est doublée et le
/// guillemet échappé ; ailleurs les barres obliques se lisent telles quelles.
///
/// # Errors
///
/// Un caractère nul terminerait la ligne à l'insu de l'appelant.
pub(crate) fn ajouter(ligne: &mut Vec<u16>, argument: &[u16]) -> io::Result<()> {
    if argument.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "caractère nul dans un argument",
        ));
    }
    if !ligne.is_empty() {
        ligne.push(u16::from(b' '));
    }
    let cite = doit_etre_cite(argument);
    if cite {
        ligne.push(GUILLEMET);
    }
    let mut antislashs = 0_usize;
    for &c in argument {
        if c == ANTISLASH {
            antislashs += 1;
        } else {
            if c == GUILLEMET {
                // Les barres qui précèdent, doublées, puis celle qui échappe.
                ligne.extend(std::iter::repeat_n(ANTISLASH, antislashs + 1));
            }
            antislashs = 0;
        }
        ligne.push(c);
    }
    if cite {
        // Des barres finales toucheraient le guillemet fermant.
        ligne.extend(std::iter::repeat_n(ANTISLASH, antislashs));
        ligne.push(GUILLEMET);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ligne(arguments: &[&str]) -> String {
        let mut l = Vec::new();
        for a in arguments {
            let large: Vec<u16> = a.encode_utf16().collect();
            ajouter(&mut l, &large).unwrap();
        }
        String::from_utf16(&l).unwrap()
    }

    #[test]
    fn un_argument_simple_reste_tel_quel() {
        assert_eq!(
            ligne(&[r"C:\Windows\System32\cmd.exe", "/c", "ver"]),
            r"C:\Windows\System32\cmd.exe /c ver"
        );
    }

    #[test]
    fn un_espace_demande_des_guillemets() {
        assert_eq!(
            ligne(&[r"C:\Program Files\Avash\avash-shell.exe"]),
            r#""C:\Program Files\Avash\avash-shell.exe""#
        );
    }

    #[test]
    fn un_argument_vide_reste_un_argument() {
        assert_eq!(ligne(&["a", "", "b"]), r#"a "" b"#);
    }

    #[test]
    fn un_guillemet_est_echappe() {
        assert_eq!(ligne(&[r#"dire "oui""#]), r#""dire \"oui\"""#);
    }

    #[test]
    fn les_barres_devant_un_guillemet_sont_doublees() {
        assert_eq!(ligne(&[r#"a\\"b"#]), r#""a\\\\\"b""#);
    }

    #[test]
    fn les_barres_finales_d_un_argument_cite_sont_doublees() {
        assert_eq!(ligne(&[r"C:\Mes documents\"]), r#""C:\Mes documents\\""#);
    }

    #[test]
    fn les_barres_finales_d_un_argument_simple_restent() {
        assert_eq!(ligne(&[r"C:\dossier\"]), r"C:\dossier\");
    }

    #[test]
    fn un_caractere_nul_est_refuse() {
        let mut l = Vec::new();
        assert!(ajouter(&mut l, &[u16::from(b'a'), 0, u16::from(b'b')]).is_err());
    }
}
