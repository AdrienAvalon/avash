//! Les chemins locaux que l'utilisateur a désignés, et rien d'autre.
//!
//! Exiger un chemin absolu et existant ne suffit pas (`~/.ssh/id_ed25519`
//! l'est) : un script hostile dans la webview pourrait envoyer n'importe quel
//! fichier lisible, par `sftp_upload` comme par l'offre de fichiers au bureau
//! distant.
//!
//! Ce que le front sait d'un fichier à envoyer, il le tient de deux gestes de
//! l'utilisateur que le natif voit passer : la boîte de sélection, ouverte ici
//! plutôt que par le greffon JavaScript, et le dépôt d'un fichier sur la
//! fenêtre, que tao signale au natif avant la webview. Les deux retiennent le
//! chemin désigné ; un envoi n'accepte ensuite que ce qui a été retenu. Un
//! script qui invente un chemin n'a jamais été vu le désigner : refus.
//!
//! Une désignation porte son objet. Un fichier ou dossier choisi pour être
//! envoyé (boîte de fichiers, dépôt) ne vaut que pour un envoi : lecture
//! seule, au gré de l'utilisateur. Un dossier choisi pour être partagé avec
//! un bureau distant (boîte de dossiers) est servi en lecture, écriture et
//! suppression : il ne vaut que comme dossier partagé, et seulement pour le
//! premier serveur qui s'en sert ; un autre serveur exige de le choisir de
//! nouveau.

use avash::Verrou as _;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Le serveur auquel un dossier partagé est lié : hôte, port, utilisateur.
type Serveur = (String, u16, String);

/// Les chemins désignés depuis le lancement de l'application. On ne les oublie
/// pas : l'utilisateur renvoie volontiers le même fichier deux fois, et un
/// chemin qu'il a choisi une fois ne redevient pas secret.
#[derive(Default)]
pub struct ChoixLocaux {
    /// Désignés pour un envoi (SFTP, offre de fichiers au bureau distant).
    inner: Mutex<HashSet<PathBuf>>,
    /// Désignés comme dossier partagé, et le serveur qui s'en est servi le
    /// premier (`None` : pas encore servi).
    partages: Mutex<HashMap<PathBuf, Option<Serveur>>>,
    /// Désignés dans la boîte de l'import (fichier `MobaXterm`, dossier de
    /// sessions `PuTTY`) : les seuls que `import_scan` lit.
    imports: Mutex<HashSet<PathBuf>>,
    /// Les clés `PuTTY` qu'une analyse de l'import a rendues : les seules
    /// que `import_apply` fait convertir.
    cles_ppk: Mutex<HashSet<PathBuf>>,
}

impl ChoixLocaux {
    /// Retient des chemins désignés par l'utilisateur pour un envoi.
    pub fn retenir(&self, chemins: impl IntoIterator<Item = PathBuf>) {
        self.inner.verrou().extend(chemins);
    }

    /// Retient des dossiers désignés par l'utilisateur pour être partagés
    /// avec un bureau distant. Une nouvelle désignation délie le dossier du
    /// serveur qui s'en servait.
    pub fn retenir_partages(&self, chemins: impl IntoIterator<Item = PathBuf>) {
        self.partages
            .verrou()
            .extend(chemins.into_iter().map(|c| (c, None)));
    }

    /// Ce chemin a-t-il été désigné pour un envoi, tel quel, par
    /// l'utilisateur ? L'égalité est stricte : la boîte de sélection et le
    /// dépôt rendent des chemins absolus et canoniques, que le front repasse
    /// sans les toucher.
    #[must_use]
    pub fn designe(&self, chemin: &Path) -> bool {
        self.inner.verrou().contains(chemin)
    }

    /// Retient un fichier ou dossier choisi dans la boîte de l'import.
    pub(crate) fn retenir_import(&self, chemin: PathBuf) {
        self.imports.verrou().insert(chemin);
    }

    /// Ce chemin a-t-il été choisi dans la boîte de l'import ?
    #[must_use]
    pub(crate) fn import_designe(&self, chemin: &Path) -> bool {
        self.imports.verrou().contains(chemin)
    }

    /// Retient les clés `PuTTY` qu'une analyse de l'import a rendues.
    pub(crate) fn retenir_cles_ppk(&self, cles: impl IntoIterator<Item = PathBuf>) {
        self.cles_ppk.verrou().extend(cles);
    }

    /// Cette clé `PuTTY` a-t-elle été rendue par une analyse ?
    #[must_use]
    pub(crate) fn cle_ppk_vue(&self, chemin: &Path) -> bool {
        self.cles_ppk.verrou().contains(chemin)
    }

    /// Ce dossier peut-il être partagé avec ce serveur ? Oui s'il a été
    /// désigné comme dossier partagé et qu'aucun autre serveur ne s'en est
    /// servi depuis : le premier qui s'en sert le lie.
    #[must_use]
    pub fn partage_pour(
        &self,
        chemin: &Path,
        (hote, port, utilisateur): (&str, u16, &str),
    ) -> bool {
        let mut partages = self.partages.verrou();
        let Some(lie) = partages.get_mut(chemin) else {
            return false;
        };
        if let Some((h, p, u)) = lie {
            return h == hote && *p == port && u == utilisateur;
        }
        *lie = Some((hote.to_owned(), port, utilisateur.to_owned()));
        true
    }
}

/// Le fichier ou dossier local qu'un envoi peut lire : désigné par
/// l'utilisateur, absolu et existant, dans cet ordre de vérification. La garde
/// d'existence reste celle de `local_source` : un chemin choisi puis supprimé
/// avant l'envoi donne une erreur nette.
pub(crate) fn source_autorisee(choix: &ChoixLocaux, local: &str) -> Result<PathBuf, String> {
    let chemin = super::sftp::local_source(local)?;
    if !choix.designe(&chemin) {
        return Err(format!(
            "Le fichier « {local} » n'a pas été désigné par la boîte de sélection ni déposé sur la fenêtre : envoi refusé."
        ));
    }
    Ok(chemin)
}

/// Parmi des chemins désignés par l'utilisateur, ceux qui sont des dossiers : la
/// page demande avant d'en fusionner un, pas avant d'envoyer un fichier.
#[tauri::command(async)]
#[must_use]
pub fn dossiers_designes(
    choix: tauri::State<'_, ChoixLocaux>,
    chemins: Vec<String>,
) -> Vec<String> {
    chemins
        .into_iter()
        .filter(|c| source_autorisee(&choix, c).is_ok_and(|p| p.is_dir()))
        .collect()
}

/// Ouvre la boîte de sélection native et rend les chemins choisis, après les
/// avoir retenus ici. Des fichiers (`dossiers: false`) sont retenus pour un
/// envoi et annoncés aux processus de bureau distant en cours, qui appliquent
/// la même règle à leurs offres de fichiers. Des dossiers (`dossiers: true`)
/// sont retenus comme dossiers partagés seulement.
///
/// Le dialogue est lancé par son rappel (pas sa variante bloquante) : la
/// commande est asynchrone et n'a pas à immobiliser un fil du runtime pendant
/// que l'utilisateur parcourt ses dossiers.
#[tauri::command]
pub async fn choisir_fichiers_locaux(
    app: tauri::AppHandle,
    choix: tauri::State<'_, ChoixLocaux>,
    rdp: tauri::State<'_, crate::rdp::RdpStore>,
    titre: String,
    dossiers: bool,
) -> Result<Vec<String>, String> {
    use tauri_plugin_dialog::DialogExt as _;
    let boite = app.dialog().file().set_title(titre);
    let (tx, rx) = tokio::sync::oneshot::channel();
    if dossiers {
        boite.pick_folders(move |c| {
            let _ = tx.send(c);
        });
    } else {
        boite.pick_files(move |c| {
            let _ = tx.send(c);
        });
    }
    let choisis = rx
        .await
        .map_err(|_| "La boîte de sélection s'est fermée sans répondre.".to_owned())?;
    let chemins: Vec<PathBuf> = choisis
        .unwrap_or_default()
        .into_iter()
        .filter_map(|f| f.into_path().ok())
        .collect();
    if dossiers {
        // Le front n'ouvre la boîte de dossiers que pour le dossier partagé
        // d'un bureau : ce choix-là ne vaut pas envoi.
        choix.retenir_partages(chemins.iter().cloned());
    } else {
        designer(&choix, &rdp, chemins.clone()).await;
    }
    Ok(chemins
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect())
}

/// Un geste de désignation, d'où qu'il vienne : retenu ici, annoncé aux
/// processus de bureau distant en cours.
pub(crate) async fn designer(
    choix: &ChoixLocaux,
    rdp: &crate::rdp::RdpStore,
    chemins: Vec<PathBuf>,
) {
    choix.retenir(chemins.iter().cloned());
    crate::rdp::annoncer_designations(rdp, &chemins).await;
}
