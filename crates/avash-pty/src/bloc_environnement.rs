//! Bloc d'environnement de Windows : les variables d'un programme, chacune
//! sous la forme `NOM=valeur` terminée par un zéro, le tout terminé par un
//! zéro de plus.

use std::io;

const EGAL: u16 = b'=' as u16;

/// Compose le bloc à partir de variables déjà triées.
///
/// Windows garde dans l'environnement de chaque processus des variables
/// cachées dont le nom commence par `=` (`=C:` retient le dossier courant du
/// lecteur `C:`) : elles passent telles quelles. Partout ailleurs dans un
/// nom, `=` est le séparateur.
///
/// # Errors
///
/// Un nom vide, un `=` ailleurs qu'en tête d'un nom, ou un caractère nul :
/// le bloc dirait autre chose que ce que l'appelant a demandé.
pub(crate) fn composer(
    variables: impl Iterator<Item = (Vec<u16>, Vec<u16>)>,
) -> io::Result<Vec<u16>> {
    let mut bloc = Vec::new();
    for (nom, valeur) in variables {
        let apres_la_tete = nom.get(1..).unwrap_or_default();
        if nom.is_empty()
            || nom == [EGAL]
            || nom.contains(&0)
            || apres_la_tete.contains(&EGAL)
            || valeur.contains(&0)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "variable d'environnement invalide",
            ));
        }
        bloc.extend(nom);
        bloc.push(EGAL);
        bloc.extend(valeur);
        bloc.push(0);
    }
    // Un bloc vide se termine quand même par deux zéros.
    if bloc.is_empty() {
        bloc.push(0);
    }
    bloc.push(0);
    Ok(bloc)
}

#[cfg(test)]
mod tests {
    use super::composer;

    fn large(texte: &str) -> Vec<u16> {
        texte.encode_utf16().collect()
    }

    fn bloc(variables: &[(&str, &str)]) -> std::io::Result<String> {
        composer(variables.iter().map(|(n, v)| (large(n), large(v))))
            .map(|b| String::from_utf16_lossy(&b))
    }

    #[test]
    fn chaque_variable_finit_par_un_zero_et_le_bloc_par_un_de_plus() {
        assert_eq!(
            bloc(&[("A", "1"), ("PATH", "C:\\x;C:\\y")]).unwrap(),
            "A=1\0PATH=C:\\x;C:\\y\0\0"
        );
        assert_eq!(bloc(&[]).unwrap(), "\0\0");
        assert_eq!(bloc(&[("VIDE", "")]).unwrap(), "VIDE=\0\0");
    }

    #[test]
    fn les_variables_cachees_de_windows_passent_telles_quelles() {
        // Présentes dans tout processus lancé depuis une invite de commandes
        // ou l'Explorateur : les refuser empêcherait tout lancement.
        assert_eq!(
            bloc(&[("=::", "::\\"), ("=C:", "C:\\Users\\x"), ("A", "b=c")]).unwrap(),
            "=::=::\\\0=C:=C:\\Users\\x\0A=b=c\0\0"
        );
    }

    #[test]
    fn un_nom_qui_changerait_de_sens_est_refuse() {
        for (nom, valeur) in [
            ("", "x"),
            ("=", "x"),
            ("A=B", "x"),
            ("=A=B", "x"),
            ("A\0B", "x"),
            ("A", "x\0y"),
        ] {
            assert!(bloc(&[(nom, valeur)]).is_err(), "{nom:?}={valeur:?}");
        }
    }
}
