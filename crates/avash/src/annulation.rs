//! Annuler une opération sur les hôtes et les dossiers.
//!
//! Supprimer, déplacer ou ranger touche jusqu'à trois fichiers
//! (`~/.ssh/config`, `rdp.yaml`, `folders.yaml`). [`avec_copie`] retient leur
//! contenu avant et après : l'opération passe entière ou pas du tout, et se
//! défait tant que personne d'autre n'a touché à ces fichiers.
//!
//! La copie vit en mémoire seulement : rien de plus n'est écrit sur le disque.

use anyhow::{Context as _, Result};
use std::path::{Path, PathBuf};

/// Une opération à la fois : deux copies entrelacées se déferaient l'une
/// l'autre, et deux lectures suivies de deux écritures perdraient la première.
/// Pris par [`avec_copie`] (donc par `update_host`), et par ce qui lit puis
/// réécrit un fichier hors d'elle : `append_host`, `folders::create`,
/// `rdphost::upsert_host_in` et `modifier_hosts_in`, `snippet` et `tunnel`. Aucune
/// de ces fonctions ne s'appelle donc sous [`avec_copie`], ni l'une par l'autre :
/// le verrou n'est pas réentrant.
pub(crate) static OPERATION: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Le contenu d'un fichier, `None` s'il n'existe pas.
type Contenu = Option<Vec<u8>>;

struct Fichier {
    chemin: PathBuf,
    avant: Contenu,
    apres: Contenu,
}

/// De quoi défaire une opération : les fichiers qu'elle a changés, avant et
/// après elle.
pub struct Copie {
    fichiers: Vec<Fichier>,
}

fn lire(chemin: &Path) -> Result<Contenu> {
    match std::fs::read(chemin) {
        Ok(c) => Ok(Some(c)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("Lecture de {}", chemin.display())),
    }
}

fn remettre(chemin: &Path, contenu: &Contenu) -> Result<()> {
    match contenu {
        Some(c) => crate::ecrire_atomiquement(chemin, c),
        None => match std::fs::remove_file(chemin) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).with_context(|| format!("Suppression de {}", chemin.display()))
            }
            _ => Ok(()),
        },
    }
}

/// Lance `operation` en retenant les fichiers de `chemins`. Si elle échoue,
/// ceux qu'elle avait déjà changés retrouvent leur contenu : un bureau
/// impossible à retirer ne laisse pas les hôtes SSH à moitié supprimés.
///
/// # Errors
/// L'erreur de `operation`, ou celle d'un fichier illisible.
pub fn avec_copie<T>(
    chemins: &[PathBuf],
    operation: impl FnOnce() -> Result<T>,
) -> Result<(T, Copie)> {
    use crate::Verrou as _;
    let _une_seule = OPERATION.verrou();
    let avant = chemins
        .iter()
        .map(|c| lire(c).map(|a| (c.clone(), a)))
        .collect::<Result<Vec<_>>>()?;
    let issue = operation();
    let mut fichiers = Vec::new();
    for (chemin, avant) in avant {
        let apres = lire(&chemin)?;
        if apres != avant {
            fichiers.push(Fichier {
                chemin,
                avant,
                apres,
            });
        }
    }
    match issue {
        Ok(v) => Ok((v, Copie { fichiers })),
        Err(e) => {
            for f in &fichiers {
                if let Err(r) = remettre(&f.chemin, &f.avant) {
                    return Err(e.context(format!(
                        "{} n'a pas retrouvé son contenu ({r:#})",
                        f.chemin.display()
                    )));
                }
            }
            Err(e)
        }
    }
}

impl Copie {
    /// L'opération a-t-elle changé quelque chose ?
    #[must_use]
    pub fn est_vide(&self) -> bool {
        self.fichiers.is_empty()
    }

    /// Remet les fichiers comme avant l'opération.
    ///
    /// Refuse, sans rien écrire, si l'un d'eux a changé depuis : une
    /// modification faite entre-temps (ici, dans un éditeur, par un autre
    /// outil) serait perdue.
    ///
    /// # Errors
    /// Si un fichier a changé, est illisible ou inscriptible.
    pub fn defaire(&self) -> Result<()> {
        use crate::Verrou as _;
        let _une_seule = OPERATION.verrou();
        for f in &self.fichiers {
            if lire(&f.chemin)? != f.apres {
                anyhow::bail!(
                    "{} a changé depuis : annuler effacerait cette modification.",
                    f.chemin.display()
                );
            }
        }
        for (i, f) in self.fichiers.iter().enumerate() {
            if let Err(e) = remettre(&f.chemin, &f.avant) {
                // Rien à moitié : ceux déjà remis reprennent leur état d'avant
                // l'annulation.
                for g in &self.fichiers[..i] {
                    if let Err(r) = remettre(&g.chemin, &g.apres) {
                        tracing::warn!("annulation inachevée : {r:#}");
                    }
                }
                return Err(e);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Bac(PathBuf);
    impl Bac {
        fn nouveau() -> Self {
            let d =
                std::env::temp_dir().join(format!("avash-annul-{:016x}", rand::random::<u64>()));
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
        fn fichier(&self, nom: &str, contenu: Option<&str>) -> PathBuf {
            let c = self.0.join(nom);
            if let Some(t) = contenu {
                std::fs::write(&c, t).unwrap();
            }
            c
        }
    }
    impl Drop for Bac {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn texte(c: &Path) -> Option<String> {
        std::fs::read_to_string(c).ok()
    }

    /// Un fichier changé, un créé, un supprimé, un intact : tout revient.
    #[test]
    fn defaire_remet_chaque_fichier_comme_avant() {
        let b = Bac::nouveau();
        let change = b.fichier("a", Some("avant"));
        let cree = b.fichier("b", None);
        let parti = b.fichier("c", Some("là"));
        let intact = b.fichier("d", Some("pareil"));
        let tous = [change.clone(), cree.clone(), parti.clone(), intact.clone()];
        let (rendu, copie) = avec_copie(&tous, || {
            std::fs::write(&change, "après")?;
            std::fs::write(&cree, "neuf")?;
            std::fs::remove_file(&parti)?;
            Ok(7)
        })
        .unwrap();
        assert_eq!(rendu, 7);
        assert!(!copie.est_vide());
        copie.defaire().unwrap();
        assert_eq!(texte(&change).as_deref(), Some("avant"));
        assert_eq!(texte(&cree), None);
        assert_eq!(texte(&parti).as_deref(), Some("là"));
        assert_eq!(texte(&intact).as_deref(), Some("pareil"));
    }

    /// Une opération qui échoue à mi-chemin ne laisse rien derrière elle.
    #[test]
    fn un_echec_a_mi_chemin_ne_laisse_rien() {
        let b = Bac::nouveau();
        let a = b.fichier("a", Some("avant"));
        let c = b.fichier("b", None);
        let r = avec_copie(&[a.clone(), c.clone()], || -> Result<()> {
            std::fs::write(&a, "à moitié")?;
            std::fs::write(&c, "neuf")?;
            anyhow::bail!("la suite a échoué")
        });
        assert!(r.is_err_and(|e| format!("{e:#}").contains("la suite a échoué")));
        assert_eq!(texte(&a).as_deref(), Some("avant"));
        assert_eq!(texte(&c), None);
    }

    /// Un fichier modifié depuis n'est pas écrasé, et les autres non plus : pas
    /// d'annulation à moitié.
    #[test]
    fn un_fichier_modifie_depuis_n_est_pas_ecrase() {
        let b = Bac::nouveau();
        let a = b.fichier("a", Some("a0"));
        let c = b.fichier("b", Some("b0"));
        let ((), copie) = avec_copie(&[a.clone(), c.clone()], || {
            std::fs::write(&a, "a1")?;
            std::fs::write(&c, "b1")?;
            Ok(())
        })
        .unwrap();
        std::fs::write(&c, "écrit par un éditeur").unwrap();
        let e = copie.defaire().unwrap_err();
        assert!(format!("{e:#}").contains("a changé depuis"), "{e:#}");
        assert_eq!(texte(&a).as_deref(), Some("a1"));
        assert_eq!(texte(&c).as_deref(), Some("écrit par un éditeur"));
    }

    #[test]
    fn une_operation_sans_effet_donne_une_copie_vide() {
        let b = Bac::nouveau();
        let a = b.fichier("a", Some("a0"));
        let ((), copie) = avec_copie(&[a], || Ok(())).unwrap();
        assert!(copie.est_vide());
        copie.defaire().unwrap();
    }
}
