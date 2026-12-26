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

    /// Les règles ci-dessus, vérifiées par Windows lui-même : chaque argument
    /// se relit tel qu'il a été donné. (Le nom du programme, en tête, suit
    /// d'autres règles : il n'est ici qu'un chemin.)
    #[cfg(windows)]
    #[test]
    fn windows_relit_chaque_argument_tel_qu_il_a_ete_donne() {
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::UI::Shell::CommandLineToArgvW;

        let cas: &[&[&str]] = &[
            &[r"C:\Windows\System32\cmd.exe", "/c", "ver"],
            &[r"C:\Program Files\Avash\avash-shell.exe", "", "b"],
            &[
                "prog",
                r#"dire "oui""#,
                r#"a\\"b"#,
                r"C:\Mes documents\",
                r"C:\dossier\",
                r"\",
                r#"""#,
                "a\tb",
                r#"x\\\"y z\\"#,
                "--distribution",
                "Debian-12",
            ],
        ];
        for arguments in cas {
            let mut ligne: Vec<u16> = Vec::new();
            for argument in *arguments {
                let large: Vec<u16> = argument.encode_utf16().collect();
                ajouter(&mut ligne, &large).unwrap();
            }
            ligne.push(0);
            let mut nombre = 0_i32;
            // SAFETY : la ligne finit par un zéro et vit pendant l'appel ; le
            // tableau rendu est libéré plus bas.
            let relus = unsafe { CommandLineToArgvW(ligne.as_ptr(), &raw mut nombre) };
            assert!(!relus.is_null(), "ligne refusée par Windows");
            let lus: Vec<String> = (0..usize::try_from(nombre).unwrap())
                .map(|rang| {
                    // SAFETY : `nombre` pointeurs valides, chacun vers un
                    // texte terminé par un zéro.
                    unsafe {
                        let texte = *relus.add(rang);
                        let mut longueur = 0;
                        while *texte.add(longueur) != 0 {
                            longueur += 1;
                        }
                        String::from_utf16(std::slice::from_raw_parts(texte, longueur)).unwrap()
                    }
                })
                .collect();
            // SAFETY : rendu par `CommandLineToArgvW`, libéré une seule fois.
            unsafe { LocalFree(relus.cast()) };
            assert_eq!(lus, *arguments);
        }
    }

    #[test]
    fn un_caractere_nul_est_refuse() {
        let mut l = Vec::new();
        assert!(ajouter(&mut l, &[u16::from(b'a'), 0, u16::from(b'b')]).is_err());
    }
}
