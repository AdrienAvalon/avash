//! L'export asciicast d'un journal de session (conception 6.1, dernier
//! paragraphe, et 6.8, « Sortie de l'audit »), et l'archive chiffrée que
//! l'audit de la phase 2 reprendra.
//!
//! L'enregistrement asciicast en clair (`enregistrement`) devient un export du
//! journal : `out` donne `"o"`, `resize` donne `"r"`, et `in` donne `"i"`
//! **sur demande seulement**, puisque les mots de passe tapés y figurent. Ce
//! dernier ne sort alors que dans une archive zip chiffrée en AES-256
//! (`WinZip` AE-2), jamais en clair sur le disque.
//!
//! Pourquoi un zip et non un format d'Avash : un auditeur doit pouvoir ouvrir
//! l'archive sans Avash (7-Zip, `PeaZip`, file-roller). En contrepartie, le
//! format dérive sa clé par PBKDF2-HMAC-SHA1 à 1 000 tours, ce que la norme
//! `WinZip` fixe : bien plus faible qu'Argon2id. D'où la phrase de passe de
//! [`PHRASE_MIN`] caractères au moins, exigée ici comme dans l'interface.

use super::{Etat, Evenement, Relecture};
use anyhow::{bail, Context as _, Result};
use std::io::Write as _;
use std::path::Path;
use zeroize::Zeroizing;

/// Longueur minimale de la phrase d'une archive chiffrée, en caractères (et
/// non en octets). La même que celle des clés du journal (`PHRASE_MIN` de
/// l'interface, qui la vérifie avant d'ouvrir la boîte d'enregistrement) :
/// l'interface s'assure à la compilation que les deux concordent.
pub const PHRASE_MIN: usize = 12;

/// La taille d'un terminal dont le journal n'a noté aucune (console série) :
/// celle que prend `asciinema` lui-même faute de mieux.
const TAILLE_PAR_DEFAUT: (u32, u32) = (80, 24);

/// Un tampon d'octets effacé à sa libération, **et à chaque agrandissement** :
/// un `Vec` qui grandit recopie ses octets ailleurs et rend l'ancien bloc au
/// tas sans l'effacer. Ici, chaque agrandissement passe par un bloc neuf, et
/// l'ancien est effacé par son `Zeroizing` avant d'être rendu.
struct TamponEfface(Zeroizing<Vec<u8>>);

impl TamponEfface {
    fn avec_capacite(n: usize) -> Self {
        Self(Zeroizing::new(Vec::with_capacity(n)))
    }
}

impl std::io::Write for TamponEfface {
    fn write(&mut self, octets: &[u8]) -> std::io::Result<usize> {
        let besoin = self.0.len() + octets.len();
        if besoin > self.0.capacity() {
            let mut neuf = Zeroizing::new(Vec::with_capacity(besoin.max(self.0.capacity() * 2)));
            neuf.extend_from_slice(&self.0);
            // L'ancien bloc est effacé ici, à la libération de son `Zeroizing`.
            self.0 = neuf;
        }
        self.0.extend_from_slice(octets);
        Ok(octets.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// L'en-tête asciicast v2, par emprunts : le titre n'est pas recopié.
#[derive(serde::Serialize)]
struct Entete<'a> {
    version: u8,
    width: u32,
    height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    timestamp: Option<u64>,
    title: &'a str,
    env: Environnement,
}

#[derive(serde::Serialize)]
struct Environnement {
    #[serde(rename = "TERM")]
    term: &'static str,
    #[serde(rename = "SHELL")]
    shell: &'static str,
}

/// Convertit une session relue en asciicast v2 : en-tête tiré de `meta` et du
/// premier `resize`, `"o"` pour chaque `out`, `"r"` pour chaque `resize`, et
/// `"i"` pour chaque `in` seulement si `avec_frappes`. Le reste (`secret`,
/// `cmd`, `exit`, `note`, `end`) n'a pas d'équivalent asciicast et n'est pas
/// repris : un `secret` ne fait que désigner des octets d'un `in`, qui ne
/// sortent pas sans les frappes.
///
/// Le texte rendu est effacé à sa libération : avec les frappes, il porte les
/// mots de passe en clair ; sans elles, ce que l'écran a montré. Il naît sans
/// copie intermédiaire (chaque ligne est sérialisée droit dans le tampon).
///
/// # Errors
/// Un journal altéré (on n'exporte pas une session dont le contenu n'est plus
/// garanti), ou qui ne commence pas par `meta`. Une session tronquée (encore
/// ouverte, ou close par un plantage) s'exporte jusqu'à son dernier lot.
pub fn vers_asciicast(relecture: &Relecture, avec_frappes: bool) -> Result<Zeroizing<String>> {
    if let Etat::Alteree(raison) = &relecture.etat {
        bail!("journal de session altéré ({raison}) : export refusé");
    }
    let Some(Evenement::Meta {
        ts, alias, host, ..
    }) = relecture.evenements.first()
    else {
        bail!("le journal ne commence pas par meta : ce n'est pas une session");
    };
    let (width, height) = relecture
        .evenements
        .iter()
        .find_map(|e| match e {
            Evenement::Resize { cols, rows, .. } => Some((*cols, *rows)),
            _ => None,
        })
        .unwrap_or(TAILLE_PAR_DEFAUT);
    // Une estimation large : la sortie, plus l'échappement et une trentaine
    // d'octets de cadre par ligne. Le tampon grandit au-delà sans rien laisser.
    let estimation: usize = relecture
        .evenements
        .iter()
        .map(|e| match e {
            Evenement::Out { data, .. } | Evenement::In { data, .. } => {
                data.len() + data.len() / 8 + 32
            }
            _ => 32,
        })
        .sum();
    let mut tampon = TamponEfface::avec_capacite(estimation + 256);
    serde_json::to_writer(
        &mut tampon,
        &Entete {
            version: 2,
            width,
            height,
            timestamp: super::secondes_iso(ts),
            title: if alias.is_empty() { host } else { alias },
            env: Environnement {
                term: "xterm-256color",
                shell: "",
            },
        },
    )?;
    tampon.write_all(b"\n")?;
    // Les heures ne reculent jamais : `asciinema play` attend des instants
    // croissants, et deux sources (relais de sortie, frappes) notent chacune
    // leur heure sous le verrou de l'onglet, sans garantie d'ordre stricte.
    let mut dernier = 0u64;
    let mut ligne = |tampon: &mut TamponEfface, t: u64, genre: &str, donnee: &str| -> Result<()> {
        dernier = dernier.max(t);
        // Millisecondes en secondes : exact jusqu'à 2^53 ms, soit 285 000 ans.
        #[allow(clippy::cast_precision_loss)]
        let secondes = dernier as f64 / 1000.0;
        serde_json::to_writer(&mut *tampon, &(secondes, genre, donnee))?;
        tampon.write_all(b"\n")?;
        Ok(())
    };
    for e in &relecture.evenements {
        match e {
            Evenement::Out { t, data } if !data.is_empty() => ligne(&mut tampon, *t, "o", data)?,
            Evenement::In { t, data, .. } if avec_frappes && !data.is_empty() => {
                ligne(&mut tampon, *t, "i", data)?;
            }
            Evenement::Resize { t, cols, rows } => {
                ligne(&mut tampon, *t, "r", &format!("{cols}x{rows}"))?;
            }
            _ => {}
        }
    }
    // Le bloc passe tel quel du `Vec` à la `String` (aucune copie), et la
    // `String` est à son tour effacée à sa libération.
    let octets = std::mem::take(&mut *tampon.0);
    let texte = String::from_utf8(octets).map_err(|e| {
        // Impossible (serde_json n'écrit que de l'UTF-8) ; effacé quand même.
        let mut octets = e.into_bytes();
        zeroize::Zeroize::zeroize(&mut octets);
        anyhow::anyhow!("asciicast mal formé")
    })?;
    Ok(Zeroizing::new(texte))
}

/// Un nom de fichier d'archive qui reste dans le répertoire d'extraction :
/// relatif, séparé par `/`, sans composant vide, `.` ni `..`. Un extracteur
/// prudent les refuse déjà, mais un nom comme `../x` dans une archive d'Avash
/// serait une faute de l'appelant (la phase 2 y range `images/…`).
fn nom_valide(nom: &str) -> bool {
    !nom.is_empty()
        && !nom.starts_with('/')
        && !nom.contains('\\')
        && nom
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..")
}

/// Écrit dans `chemin` une archive zip dont chaque fichier est compressé
/// (deflate) puis chiffré en AES-256 (`WinZip` AE-2) sous `phrase`. Réutilisée
/// par l'audit de la phase 2 (`audit.md`, `audit.pdf`, `images/`).
///
/// **Rien en clair sur le disque** : l'archive est construite en mémoire, et
/// seuls ses octets chiffrés sont écrits, en une fois, par
/// [`crate::ecrire_atomiquement`] : un temporaire créé en 0600 par
/// `create_new` dans le même répertoire, synchronisé, puis renommé sur
/// `chemin`. Renommé plutôt que créé directement à sa place : la boîte
/// d'enregistrement a pu désigner un fichier existant, dont l'utilisateur a
/// accepté le remplacement, et un export interrompu ne doit pas l'avoir
/// tronqué. Les tampons internes de deflate, eux, ne sont pas effacés (la
/// bibliothèque ne le permet pas) : le clair y passe en mémoire seulement.
///
/// AE-2 et non AE-1 : AE-1 garde le CRC-32 du clair, qui en dit trop sur un
/// petit fichier (un mot de passe seul se retrouve par force brute du CRC).
/// La crate `zip` passe d'elle-même en AE-1 au-delà de 20 octets quand elle
/// peut revenir en arrière dans le fichier ; l'archive est donc écrite en
/// flux (`new_stream`), où elle garde AE-2 et un CRC nul.
///
/// Les entrées portent 0600 et la date par défaut du format (1980) : ni
/// droits larges à l'extraction, ni heure de l'intervention en clair.
///
/// # Errors
/// Phrase de moins de [`PHRASE_MIN`] caractères, aucun fichier, nom invalide,
/// ou écriture refusée.
pub fn ecrire_archive_chiffree(
    chemin: &Path,
    fichiers: &[(&str, &[u8])],
    phrase: &str,
) -> Result<()> {
    if phrase.chars().count() < PHRASE_MIN {
        bail!("phrase de passe trop courte : {PHRASE_MIN} caractères au moins");
    }
    if fichiers.is_empty() {
        bail!("archive sans fichier");
    }
    if let Some((nom, _)) = fichiers.iter().find(|(nom, _)| !nom_valide(nom)) {
        bail!("nom de fichier invalide dans l'archive : {nom:?}");
    }
    let mut zip = zip::ZipWriter::new_stream(Vec::new());
    for (nom, contenu) in fichiers {
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o600)
            .large_file(contenu.len() as u64 >= u64::from(u32::MAX))
            .with_aes_encryption(zip::AesMode::Aes256, phrase);
        zip.start_file(*nom, options)
            .with_context(|| format!("archive : {nom}"))?;
        zip.write_all(contenu)
            .with_context(|| format!("archive : {nom}"))?;
    }
    let archive = zip
        .finish()
        .context("archive : répertoire central")?
        .into_inner();
    crate::ecrire_atomiquement(chemin, &archive)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::{OrigineSecret, Sceau};
    use std::io::Read as _;
    use std::path::PathBuf;

    const PHRASE: &str = "une phrase de passe du test";

    fn bac(nom: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("avash-export-cast-{}-{nom}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn meta() -> Evenement {
        Evenement::Meta {
            ts: "2026-11-28T14:30:12.345Z".into(),
            protocol: "ssh".into(),
            host: "srv-web.exemple".into(),
            port: 22,
            user: Some("ada".into()),
            alias: "srv-web".into(),
            host_key: Some("SHA256:abc".into()),
            app_version: "0.17.1".into(),
            tz_offset_min: 60,
        }
    }

    /// Une session où l'on tape un mot de passe à un `sudo` (marqué secret
    /// par le détecteur), puis une commande ordinaire.
    fn session(etat: Etat) -> Relecture {
        Relecture {
            etat,
            id: "00".repeat(16),
            evenements: vec![
                meta(),
                Evenement::Resize {
                    t: 0,
                    cols: 132,
                    rows: 43,
                },
                Evenement::Out {
                    t: 10,
                    data: "$ ".into(),
                },
                Evenement::In {
                    t: 1_000,
                    data: "sudo -v\r".into(),
                    paste: false,
                },
                Evenement::Out {
                    t: 1_010,
                    data: "sudo -v\r\n[sudo] password for ada: ".into(),
                },
                Evenement::In {
                    t: 2_000,
                    data: "Mot-De-Passe-Sentinelle\r".into(),
                    paste: false,
                },
                Evenement::Secret {
                    t: 2_100,
                    from_seq: 1,
                    from_byte: 0,
                    to_byte: 23,
                    origin: OrigineSecret::NoEcho,
                },
                Evenement::Cmd {
                    t: 2_200,
                    line: "sudo -v".into(),
                    cwd: None,
                },
                Evenement::Exit { t: 2_300, code: 0 },
                Evenement::Resize {
                    t: 2_500,
                    cols: 100,
                    rows: 30,
                },
                Evenement::Note {
                    t: 2_600,
                    text: "3 events lost".into(),
                },
                Evenement::Out {
                    t: 2_750,
                    data: "\r\n$ ".into(),
                },
            ],
            dernier_sceau: Sceau::default(),
        }
    }

    /// Conception 6.1 : sans les frappes, l'export ne porte que la sortie et
    /// les redimensionnements, même quand la session contient des `secret`
    /// (le mot de passe tapé ne doit sortir sous aucune forme).
    #[test]
    fn l_export_sans_frappes_ne_contient_aucun_evenement_i() {
        let cast = vers_asciicast(&session(Etat::Intacte), false).unwrap();
        let (entete, evenements) = crate::enregistrement::relire(&cast).expect("asciicast v2");
        assert_eq!(entete["version"], 2);
        assert!(
            evenements.iter().all(|(_, k, _)| k != "i"),
            "{evenements:?}"
        );
        assert!(!cast.contains("Mot-De-Passe-Sentinelle"), "{}", *cast);
        assert!(!cast.contains("sudo -v\\r\""), "frappe sortie : {}", *cast);
        let genres: Vec<&str> = evenements.iter().map(|(_, k, _)| k.as_str()).collect();
        assert_eq!(genres, ["r", "o", "o", "r", "o"]);
    }

    /// Avec les frappes, les `in` deviennent des `"i"`, dans l'ordre, et le
    /// tout se relit comme un asciicast v2 (le parseur de `enregistrement`,
    /// celui qui valide déjà l'enregistreur) : en-tête tiré de `meta` et du
    /// premier `resize`, heures en secondes.
    #[test]
    fn l_export_avec_frappes_contient_les_i_et_se_relit_avec_asciinema() {
        let cast = vers_asciicast(&session(Etat::Tronquee), true).unwrap();
        let (entete, evenements) = crate::enregistrement::relire(&cast).expect("asciicast v2");
        assert_eq!(entete["version"], 2);
        assert_eq!(entete["width"], 132);
        assert_eq!(entete["height"], 43);
        // 2026-11-28T14:30:12Z en secondes Unix.
        assert_eq!(entete["timestamp"], 1_795_876_212_u64);
        assert_eq!(entete["title"], "srv-web");
        assert_eq!(entete["env"]["TERM"], "xterm-256color");
        let attendus: Vec<(f64, &str, &str)> = vec![
            (0.0, "r", "132x43"),
            (0.01, "o", "$ "),
            (1.0, "i", "sudo -v\r"),
            (1.01, "o", "sudo -v\r\n[sudo] password for ada: "),
            (2.0, "i", "Mot-De-Passe-Sentinelle\r"),
            (2.5, "r", "100x30"),
            (2.75, "o", "\r\n$ "),
        ];
        assert_eq!(evenements.len(), attendus.len(), "{evenements:?}");
        for ((t, k, d), (ta, ka, da)) in evenements.iter().zip(&attendus) {
            assert!((t - ta).abs() < 1e-9, "{t} ≠ {ta}");
            assert_eq!((k.as_str(), d.as_str()), (*ka, *da));
        }
        // Chaque ligne est une ligne JSON complète : rien ne déborde sur la
        // suivante (un `\n` de la sortie est échappé).
        assert_eq!(cast.lines().count(), attendus.len() + 1);
        assert!(cast.ends_with('\n'));
    }

    /// Sans `resize` (console série), l'en-tête prend 80x24, et les heures
    /// ne reculent jamais même si deux événements sont notés dans le désordre.
    #[test]
    fn sans_resize_l_en_tete_prend_80x24_et_les_heures_ne_reculent_pas() {
        let r = Relecture {
            etat: Etat::Intacte,
            id: String::new(),
            evenements: vec![
                meta(),
                Evenement::Out {
                    t: 500,
                    data: "a".into(),
                },
                Evenement::Out {
                    t: 400,
                    data: "b".into(),
                },
            ],
            dernier_sceau: Sceau::default(),
        };
        let cast = vers_asciicast(&r, false).unwrap();
        let (entete, evenements) = crate::enregistrement::relire(&cast).unwrap();
        assert_eq!(
            (entete["width"].as_u64(), entete["height"].as_u64()),
            (Some(80), Some(24))
        );
        assert!(
            evenements.windows(2).all(|p| p[0].0 <= p[1].0),
            "{evenements:?}"
        );
    }

    /// Une session altérée ne s'exporte pas : son contenu n'est plus garanti.
    #[test]
    fn une_session_alteree_ne_s_exporte_pas() {
        let e = vers_asciicast(
            &session(Etat::Alteree("lot 3 : chaîne rompue".into())),
            false,
        )
        .unwrap_err();
        assert!(format!("{e:#}").contains("altéré"), "{e:#}");
    }

    /// Le contenu d'un octet aléatoire par octet : incompressible, deflate le
    /// range tel quel dans un bloc « stocké », si bien qu'une archive qui ne
    /// chiffrerait pas le laisserait lisible dans ses octets.
    fn incompressible() -> Vec<u8> {
        let mut v = vec![0u8; 8192];
        rand::fill(&mut v[..]);
        v
    }

    /// L'en-tête local de chaque fichier : signature `PK\3\4`, puis le CRC à
    /// l'octet 14 ; AE-2 le met à zéro (le CRC du clair en dirait trop).
    fn crc_des_en_tetes_locaux(archive: &[u8]) -> Vec<u32> {
        archive
            .windows(4)
            .enumerate()
            .filter(|(_, w)| *w == b"PK\x03\x04")
            .map(|(i, _)| u32::from_le_bytes(archive[i + 14..i + 18].try_into().unwrap()))
            .collect()
    }

    /// Conception 6.8 : l'archive ne laisse rien lire de son contenu, se
    /// rouvre avec la phrase en redonnant exactement le `.cast`, et refuse
    /// une autre phrase. Son champ AES dit AE-2 (`0x9901`, version 2,
    /// « AE », AES-256), et aucun CRC du clair n'y figure.
    #[test]
    fn l_archive_chiffree_ne_contient_rien_en_clair_et_se_rouvre_avec_la_phrase() {
        let dir = bac("archive");
        let chemin = dir.join("srv-web.zip");
        let cast = vers_asciicast(&session(Etat::Intacte), true).unwrap();
        let aleatoire = incompressible();
        ecrire_archive_chiffree(
            &chemin,
            &[
                ("srv-web.cast", cast.as_bytes()),
                ("images/01-aleatoire.bin", &aleatoire),
            ],
            PHRASE,
        )
        .unwrap();
        let octets = std::fs::read(&chemin).unwrap();

        for fenetre in aleatoire.chunks(32) {
            assert!(
                !octets.windows(fenetre.len()).any(|w| w == fenetre),
                "un morceau du clair est dans l'archive"
            );
        }
        for motif in [
            "Mot-De-Passe-Sentinelle",
            "password for ada",
            "srv-web.exemple",
        ] {
            assert!(
                !octets.windows(motif.len()).any(|w| w == motif.as_bytes()),
                "{motif} en clair dans l'archive"
            );
        }
        let ae2_aes256 = [0x01, 0x99, 0x07, 0x00, 0x02, 0x00, b'A', b'E', 0x03];
        let champs = octets
            .windows(ae2_aes256.len())
            .filter(|w| *w == ae2_aes256)
            .count();
        // Deux fichiers, chacun dans son en-tête local et dans le répertoire.
        assert_eq!(champs, 4, "champ AES AE-2 / AES-256 attendu partout");
        assert_eq!(crc_des_en_tetes_locaux(&octets), [0, 0]);

        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&octets)).unwrap();
        let mut relu = Vec::new();
        zip.by_name_decrypt("srv-web.cast", PHRASE.as_bytes())
            .unwrap()
            .read_to_end(&mut relu)
            .unwrap();
        assert_eq!(relu, cast.as_bytes());
        let mut relu = Vec::new();
        zip.by_name_decrypt("images/01-aleatoire.bin", PHRASE.as_bytes())
            .unwrap()
            .read_to_end(&mut relu)
            .unwrap();
        assert_eq!(relu, aleatoire);
        assert!(zip.by_name("srv-web.cast").is_err(), "lu sans phrase");
        let autre = zip.by_name_decrypt("srv-web.cast", b"une autre phrase de passe");
        assert!(
            autre.is_err_and(|e| matches!(e, zip::result::ZipError::InvalidPassword)),
            "une autre phrase a ouvert l'archive"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&chemin).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// La phrase est la seule protection d'une archive dont la clé se dérive
    /// en 1 000 tours de PBKDF2 : trop courte, rien n'est écrit.
    #[test]
    fn une_phrase_trop_courte_n_ecrit_aucune_archive() {
        let dir = bac("courte");
        let chemin = dir.join("a.zip");
        // 11 caractères, mais 13 octets : la longueur se compte en caractères.
        let e = ecrire_archive_chiffree(&chemin, &[("a.cast", b"x")], "ééabcdefghi").unwrap_err();
        assert!(format!("{e:#}").contains("trop courte"), "{e:#}");
        assert!(!chemin.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Un nom qui sortirait du répertoire d'extraction (`..`, absolu) ou une
    /// archive vide sont refusés avant toute écriture.
    #[test]
    fn un_nom_qui_sort_de_l_archive_est_refuse() {
        let dir = bac("noms");
        let chemin = dir.join("a.zip");
        for nom in [
            "../a.cast",
            "/etc/a.cast",
            "a\\..\\b",
            "",
            "images//a.png",
            "./a",
        ] {
            assert!(
                ecrire_archive_chiffree(&chemin, &[(nom, b"x")], PHRASE).is_err(),
                "{nom:?} accepté"
            );
        }
        assert!(ecrire_archive_chiffree(&chemin, &[], PHRASE).is_err());
        assert!(!chemin.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
