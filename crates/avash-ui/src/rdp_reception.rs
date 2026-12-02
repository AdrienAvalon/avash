//! Réception des fichiers copiés sur un bureau distant, côté natif : le
//! consentement de l'utilisateur et le dossier d'arrivée.
//!
//! Relecture adverse du 2 décembre 2026, tour 1 : le consentement ne vivait
//! que dans la page, et le processus RDP démarrait la réception sur n'importe
//! quel message `[16]` du WebSocket. Un script de la webview, qui atteint ce
//! WebSocket avec le jeton, acceptait donc à la place de l'utilisateur. Le
//! processus annonce désormais chaque lot au parent sur sa sortie standard
//! (`FICHIERS <json>`), canal que la page n'atteint pas ; le parent montre la
//! liste dans une boîte native et, seulement sur « Recevoir », écrit
//! `ACCORD <lot> <dossier>` sur l'entrée standard du processus, qui ne reçoit
//! rien d'autre. Même règle que l'offre (`AUTORISE`) et que le contrat K13 :
//! la décision et les chemins viennent du natif.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Un élément d'un lot, tel que le processus RDP l'annonce.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub(crate) struct ElementLot {
    pub(crate) chemin: String,
    pub(crate) taille: u64,
    pub(crate) dossier: bool,
}

/// Un lot de fichiers que le distant a copiés : son numéro, le nombre et la
/// taille de ses éléments, et les premiers d'entre eux.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub(crate) struct Lot {
    #[serde(rename = "lot")]
    pub(crate) numero: u64,
    pub(crate) nombre: u64,
    pub(crate) octets: u64,
    pub(crate) fichiers: Vec<ElementLot>,
}

/// Ce que le parent sait de la sortie standard d'un sidecar : l'hôte de la
/// session et le dernier lot annoncé, pas encore accordé.
#[derive(Debug, Default)]
pub(crate) struct Sortie {
    pub(crate) hote: String,
    pub(crate) lot: Option<Lot>,
}

/// Une ligne de la sortie standard du sidecar est-elle l'annonce d'un lot ?
#[must_use]
pub(crate) fn lot_depuis_ligne(ligne: &str) -> Option<Lot> {
    serde_json::from_str(ligne.strip_prefix("FICHIERS ")?).ok()
}

/// Le dossier sous lequel les lots arrivent, choisi par l'application.
pub(crate) fn base_reception() -> Result<PathBuf, String> {
    let sous_avash_home = std::env::var_os("AVASH_HOME").is_some_and(|v| !v.is_empty());
    // Sous `AVASH_HOME`, tout reste sous ce toit : `dirs::download_dir()`
    // ignore la variable (cinquième passage Windows de la suite, 05/09/2026).
    let telechargements = if sous_avash_home {
        None
    } else {
        dirs::download_dir()
    };
    base_depuis(telechargements, avash::repertoire_personnel())
}

/// La décision de [`base_reception`], sans lire l'environnement.
pub(crate) fn base_depuis(
    telechargements: Option<PathBuf>,
    maison: Option<PathBuf>,
) -> Result<PathBuf, String> {
    if let Some(t) = telechargements {
        return Ok(t);
    }
    let maison = maison.ok_or("Répertoire personnel introuvable : réception refusée.")?;
    Ok(["Téléchargements", "Downloads"]
        .iter()
        .map(|n| maison.join(n))
        .find(|d| d.is_dir())
        .unwrap_or(maison))
}

/// Le dossier où recevoir un lot sous `base`.
pub(crate) fn creer_dossier_de_lot(
    base: &Path,
    _hote: &str,
    _secondes: u64,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(base).map_err(|e| format!("Création de {} : {e}", base.display()))?;
    Ok(base.to_path_buf())
}

/// Noms montrés dans la boîte de consentement, au plus.
const NOMS_MONTRES: usize = 10;

/// Un nom venu du serveur, rendu inoffensif pour la boîte native : les
/// caractères de contrôle et les marques de direction (qui feraient lire
/// « malwareexe.txt » pour « malware\u{202E}txt.exe ») deviennent « � ». Le
/// processus RDP refuse de toute façon ces fichiers à l'arrivée.
fn affichable(nom: &str) -> String {
    nom.chars()
        .map(|c| {
            let trompeur = c.is_control()
                || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{061C}' | '\u{FEFF}');
            if trompeur {
                '\u{FFFD}'
            } else {
                c
            }
        })
        .collect()
}

/// Une taille lisible, en unités binaires.
fn taille_lisible(octets: u64, anglais: bool) -> String {
    const UNITES_FR: [&str; 5] = ["o", "Kio", "Mio", "Gio", "Tio"];
    const UNITES_EN: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let unites = if anglais { UNITES_EN } else { UNITES_FR };
    let mut valeur = octets;
    let mut reste = 0u64;
    let mut i = 0;
    while valeur >= 1024 && i < unites.len() - 1 {
        reste = valeur % 1024;
        valeur /= 1024;
        i += 1;
    }
    if i == 0 {
        format!("{valeur} {}", unites[0])
    } else {
        let dixiemes = reste * 10 / 1024;
        let sep = if anglais { '.' } else { ',' };
        format!("{valeur}{sep}{dixiemes} {}", unites[i])
    }
}

/// Le titre, le texte et les deux boutons de la boîte de consentement.
pub(crate) fn texte_consentement(
    lot: &Lot,
    destination: &Path,
    anglais: bool,
) -> (String, String, String, String) {
    let mut liste = String::new();
    for e in lot.fichiers.iter().take(NOMS_MONTRES) {
        let suffixe = if e.dossier { "/" } else { "" };
        let _ = writeln!(liste, "  {}{suffixe}", affichable(&e.chemin));
    }
    let montres = u64::try_from(lot.fichiers.len().min(NOMS_MONTRES)).unwrap_or(u64::MAX);
    let autres = lot.nombre.saturating_sub(montres);
    let taille = taille_lisible(lot.octets, anglais);
    let dest = affichable(&destination.display().to_string());
    if anglais {
        if autres > 0 {
            let _ = writeln!(liste, "  … and {autres} more");
        }
        (
            "Receive files from the remote desktop?".to_owned(),
            format!(
                "{} item(s), {taille}:\n{liste}\nThey will be written into a new folder under:\n{dest}\n\nNothing has been downloaded yet, and an existing file is never overwritten.",
                lot.nombre
            ),
            "Receive".to_owned(),
            "Cancel".to_owned(),
        )
    } else {
        if autres > 0 {
            let _ = writeln!(liste, "  … et {autres} autre(s)");
        }
        (
            "Recevoir les fichiers du bureau distant ?".to_owned(),
            format!(
                "{} élément(s), {taille} :\n{liste}\nIls seront écrits dans un nouveau dossier sous :\n{dest}\n\nRien n'a encore été téléchargé, et un fichier déjà présent n'est jamais écrasé.",
                lot.nombre
            ),
            "Recevoir".to_owned(),
            "Annuler".to_owned(),
        )
    }
}

/// La ligne d'accord à écrire sur l'entrée standard du sidecar, ou `None`
/// si le dossier ne peut pas s'écrire sur ce protocole ligne à ligne.
#[must_use]
pub(crate) fn ligne_accord(lot: u64, dossier: &Path) -> Option<String> {
    let texte = dossier.to_str()?;
    if texte.contains(['\n', '\r']) || !dossier.is_absolute() {
        return None;
    }
    Some(format!("ACCORD {lot} {texte}\n"))
}

#[cfg(test)]
mod tests {
    use super::{
        affichable, ligne_accord, lot_depuis_ligne, taille_lisible, texte_consentement, Lot,
    };
    use std::path::PathBuf;

    /// Le format que le processus RDP écrit (`fichiers::ligne_lot`) ; toute
    /// autre ligne de sa sortie standard n'est pas un lot.
    #[test]
    fn un_lot_se_lit_sur_la_sortie_du_sidecar() {
        let l = lot_depuis_ligne(
            r#"FICHIERS {"lot":3,"nombre":2,"octets":9,"fichiers":[{"chemin":"d","taille":0,"dossier":true},{"chemin":"d/a.txt","taille":9,"dossier":false}]}"#,
        )
        .unwrap();
        assert_eq!(
            (l.numero, l.nombre, l.octets, l.fichiers.len()),
            (3, 2, 9, 2)
        );
        assert!(lot_depuis_ligne("5000 jeton").is_none());
        assert!(lot_depuis_ligne("FICHIERS {pas du json").is_none());
    }

    /// La boîte native montre les premiers noms, neutralisés, et compte le
    /// reste ; un contrôle de direction ne ment pas sur l'extension.
    #[test]
    fn la_boite_de_consentement_montre_la_liste_sans_se_laisser_tromper() {
        let fichiers = (0..12)
            .map(|n| super::ElementLot {
                chemin: if n == 0 {
                    "malware\u{202E}txt.exe".to_owned()
                } else {
                    format!("f{n}")
                },
                taille: 1,
                dossier: false,
            })
            .collect();
        let lot = Lot {
            numero: 1,
            nombre: 40,
            octets: 3 * 1024 * 1024 / 2,
            fichiers,
        };
        let (_, texte, oui, _) = texte_consentement(&lot, &PathBuf::from("/home/a/Avash"), false);
        assert!(texte.contains("40 élément(s), 1,5 Mio"), "{texte}");
        assert!(texte.contains("malware\u{FFFD}txt.exe"), "{texte}");
        assert!(!texte.contains('\u{202E}'));
        assert!(
            texte.contains("f9") && !texte.contains("f10"),
            "dix noms au plus"
        );
        assert!(texte.contains("… et 30 autre(s)"), "{texte}");
        assert!(texte.contains("/home/a/Avash"));
        assert_eq!(oui, "Recevoir");
        assert_eq!(affichable("a\nb"), "a\u{FFFD}b");
        assert_eq!(taille_lisible(512, true), "512 B");
    }

    /// Un dossier qui casserait le protocole ligne à ligne, ou relatif, ne
    /// s'accorde pas.
    #[test]
    fn l_accord_s_ecrit_sur_une_ligne_et_refuse_un_dossier_piege() {
        let absolu = std::env::temp_dir().join("Avash").join("h-1");
        assert_eq!(
            ligne_accord(4, &absolu),
            Some(format!("ACCORD 4 {}\n", absolu.display()))
        );
        assert_eq!(ligne_accord(4, &absolu.join("x\nAUTORISE /etc")), None);
        assert_eq!(ligne_accord(4, &PathBuf::from("relatif")), None);
    }
}
