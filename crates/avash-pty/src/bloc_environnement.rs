//! Bloc d'environnement de Windows : les variables d'un programme, chacune
//! sous la forme `NOM=valeur` terminée par un zéro, le tout terminé par un
//! zéro de plus.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io;

const EGAL: u16 = b'=' as u16;

/// La clé sous laquelle Windows range un nom de variable : il les compare
/// sans égard à la casse, caractère par caractère. Une majuscule qui
/// s'écrirait en plusieurs caractères (`ß`) laisse donc le sien inchangé :
/// `Straße` et `STRASSE` restent deux variables.
fn cle(nom: &OsStr) -> String {
    nom.to_string_lossy()
        .chars()
        .map(|c| {
            let mut majuscule = c.to_uppercase();
            match (majuscule.next(), majuscule.next()) {
                (Some(seule), None) => seule,
                _ => c,
            }
        })
        .collect()
}

/// Un nom que [`composer`] accepte : non vide, sans zéro, et sans `=`
/// ailleurs qu'en tête.
fn nom_valide(nom: &OsStr) -> bool {
    let nom = nom.to_string_lossy();
    !nom.is_empty() && nom != "=" && !nom.contains('\0') && !nom.chars().skip(1).any(|c| c == '=')
}

/// Les variables du programme, dans l'ordre que Windows attend (trié par
/// nom, sans égard à la casse) : celles de l'appelant (`heritees`), moins
/// `sans`, plus `ajouts`, qui remplacent une variable de même nom. Chaque
/// variable garde l'écriture de son nom.
///
/// Une variable héritée au nom invalide est laissée de côté plutôt que de
/// faire échouer le lancement : elle ne vient pas de l'appelant, et le
/// programme ne pourrait de toute façon pas la lire.
pub(crate) fn fusionner(
    heritees: impl Iterator<Item = (OsString, OsString)>,
    sans: &[OsString],
    ajouts: &[(OsString, OsString)],
) -> Vec<(OsString, OsString)> {
    let mut variables: BTreeMap<String, (OsString, OsString)> = heritees
        .filter(|(nom, _)| nom_valide(nom))
        .map(|(nom, valeur)| (cle(&nom), (nom, valeur)))
        .collect();
    for nom in sans {
        variables.remove(&cle(nom));
    }
    for (nom, valeur) in ajouts {
        variables.insert(cle(nom), (nom.clone(), valeur.clone()));
    }
    variables.into_values().collect()
}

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
    use super::{composer, fusionner};
    use std::ffi::OsString;

    fn paires(variables: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        variables
            .iter()
            .map(|(n, v)| (OsString::from(n), OsString::from(v)))
            .collect()
    }

    fn fusion(heritees: &[(&str, &str)], sans: &[&str], ajouts: &[(&str, &str)]) -> Vec<String> {
        let sans: Vec<OsString> = sans.iter().map(OsString::from).collect();
        fusionner(paires(heritees).into_iter(), &sans, &paires(ajouts))
            .into_iter()
            .map(|(n, v)| format!("{}={}", n.to_string_lossy(), v.to_string_lossy()))
            .collect()
    }

    #[test]
    fn les_noms_se_comparent_sans_egard_a_la_casse_et_gardent_leur_ecriture() {
        // Retrait et remplacement visent `Path` quel que soit son habit ; le
        // tri ne tient pas compte de la casse.
        assert_eq!(
            fusion(
                &[
                    ("Path", "C:\\x"),
                    ("windir", "C:\\W"),
                    ("AVASH_X", "1"),
                    ("b", "2")
                ],
                &["avash_x"],
                &[("PATH", "C:\\y"), ("TERM", "xterm")],
            ),
            ["b=2", "PATH=C:\\y", "TERM=xterm", "windir=C:\\W"]
        );
        // Sans retrait ni ajout, tout passe, trié.
        assert_eq!(fusion(&[("b", "1"), ("A", "2")], &[], &[]), ["A=2", "b=1"]);
    }

    #[test]
    fn une_majuscule_a_plusieurs_lettres_ne_confond_pas_deux_variables() {
        assert_eq!(
            fusion(&[("Straße", "1"), ("STRASSE", "2")], &[], &[]).len(),
            2
        );
        // Retirer l'une laisse l'autre.
        assert_eq!(
            fusion(&[("Straße", "1"), ("STRASSE", "2")], &["strasse"], &[]),
            ["Straße=1"]
        );
    }

    #[test]
    fn une_variable_heritee_au_nom_invalide_est_laissee_de_cote() {
        let variables = fusion(
            &[
                ("", "x"),
                ("=", "x"),
                ("A=B", "x"),
                ("=C:", "C:\\x"),
                ("BON", "1"),
            ],
            &[],
            &[],
        );
        assert_eq!(variables, ["=C:=C:\\x", "BON=1"]);
        // Ce qui reste compose toujours un bloc.
        let large = |t: &OsString| t.to_string_lossy().encode_utf16().collect::<Vec<u16>>();
        let restantes = fusionner(paires(&[("A=B", "x"), ("BON", "1")]).into_iter(), &[], &[]);
        assert!(composer(restantes.iter().map(|(n, v)| (large(n), large(v)))).is_ok());
    }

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
