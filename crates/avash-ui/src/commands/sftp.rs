//! Panneau SFTP : canal sur la session de l'onglet, listing, transferts, dossiers.

use super::SessionStore;
use avash::sftp::SftpHandle;
use avash::Verrou as _;
use tauri::AppHandle;

/// Ouvre (ou réutilise) le canal SFTP d'un onglet, sur la session SSH du
/// terminal. Retourne un Arc partagé avec le store.
pub(crate) async fn sftp_of(
    state: &tauri::State<'_, SessionStore>,
    id: u64,
) -> Result<std::sync::Arc<SftpHandle>, String> {
    // Rapide : déjà ouverte ?
    {
        let store = state.inner.verrou();
        if let Some(h) = store.get(&id) {
            // Un canal tombé (`sftp-server` tué) se remplace, au lieu de faire
            // échouer tout jusqu'à la fermeture de l'onglet.
            let mut canal = h.sftp.verrou();
            canal.take_if(|s| s.mort());
            if let Some(s) = canal.as_ref() {
                return Ok(s.clone());
            }
        }
    }
    // Une copie directe tient le verrou de la session toute sa durée : ouvrir
    // le canal attendrait sa fin. On le dit tout de suite ; le front
    // l'affiche à la place de « Chargement… ».
    if state
        .copies_directes
        .verrou()
        .get(&id)
        .is_some_and(|n| *n > 0)
    {
        return Err(SESSION_OCCUPEE.to_owned());
    }
    // Sinon : un canal de plus sur la session du terminal, puis stockage. Pas
    // de seconde connexion, donc pas de seconde authentification ni de cible à
    // rejouer : le mot de passe n'a pas été gardé.
    let (ouvrir, (hote, port, user)) = {
        let store = state.inner.verrou();
        store
            .get(&id)
            .map(|h| (h.ouvrir_sftp.clone(), h.cible.clone()))
            .ok_or_else(|| format!("Session {id} inconnue"))?
    };
    let fresh = ouvrir().await?;
    // Le serveur que ce canal sert : une carte de reprise ou le marqueur d'un
    // dossier ne valent que pour lui.
    fresh.poser_origine(format!("{user}@{hote}:{port}"));

    // Course : deux commandes SFTP concurrentes sur le même onglet ont pu, le
    // temps de cette ouverture, en obtenir chacune un. On revérifie et on
    // stocke atomiquement sous le verrou ; aucun `await` n'y a lieu (les gardes
    // de Mutex ne sont pas Send). Le canal perdant est fermé ensuite, hors du
    // verrou, sinon il resterait ouvert sur le serveur.
    let (chosen, to_close) = {
        let store = state.inner.verrou();
        match store.get(&id) {
            // Session disparue pendant l'ouverture : on ferme ce qu'on a ouvert.
            None => (None, Some(fresh)),
            Some(h) => {
                let mut slot = h.sftp.verrou();
                if let Some(existing) = slot.as_ref() {
                    // Un autre appel a gagné : on fermera notre connexion.
                    (Some(existing.clone()), Some(fresh))
                } else {
                    let arc = std::sync::Arc::new(fresh);
                    *slot = Some(arc.clone());
                    (Some(arc), None)
                }
            }
        }
    };
    if let Some(f) = to_close {
        if let Err(e) = f.close().await {
            tracing::info!(onglet = id, "canal SFTP en trop mal fermé : {e:#}");
        }
    }
    chosen.ok_or_else(|| format!("Session {id} inconnue"))
}

/// Réponse immédiate de `sftp_of` quand une copie directe occupe la session.
pub(crate) const SESSION_OCCUPEE: &str = "Une copie directe occupe la session de cet onglet : \
     le panneau SFTP sera disponible à sa fin.";

/// Compte une copie directe en cours sur l'onglet source le temps de sa vie :
/// le `Drop` décompte en succès, en erreur comme en annulation.
struct CopieDirecteEnCours<'a> {
    store: &'a SessionStore,
    id: u64,
}

impl<'a> CopieDirecteEnCours<'a> {
    fn inscrire(store: &'a SessionStore, id: u64) -> Self {
        *store.copies_directes.verrou().entry(id).or_default() += 1;
        Self { store, id }
    }
}

impl Drop for CopieDirecteEnCours<'_> {
    fn drop(&mut self) {
        let mut copies = self.store.copies_directes.verrou();
        if let Some(n) = copies.get_mut(&self.id) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                copies.remove(&self.id);
            }
        }
    }
}

/// Les cibles locales des téléchargements en cours, toutes sessions confondues.
static CIBLES_EN_COURS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashSet<std::path::PathBuf>>,
> = std::sync::LazyLock::new(Default::default);

/// La cible locale d'un téléchargement, réservée pour sa durée : un second
/// téléchargement de même nom lancé entre-temps reçoit `nom (2)` au lieu
/// d'écrire dans le même partiel. La réservation tombe avec la garde, en
/// succès, en erreur comme en annulation.
pub(crate) struct CibleReservee(std::path::PathBuf);

impl CibleReservee {
    pub(crate) fn chemin(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for CibleReservee {
    fn drop(&mut self) {
        CIBLES_EN_COURS.verrou().remove(&self.0);
    }
}

/// Le nom de fichier d'un chemin distant. Le chemin distant parle le langage
/// du serveur (séparateur `/`) : `\` n'y sépare rien, même quand le poste est
/// sous Windows. Un chemin sans nom exploitable (`/`, `.`, `..`) ne doit PAS
/// retomber sur le dossier de téléchargement lui-même.
fn nom_distant(remote: &str) -> Result<&str, String> {
    match remote.trim_end_matches('/').rsplit('/').next() {
        Some(nom) if !nom.is_empty() && nom != "." && nom != ".." => Ok(nom),
        _ => Err(format!("Chemin distant sans nom de fichier : {remote}")),
    }
}

/// Ce qu'un chemin local est, faute de session pour en dire plus : libre s'il
/// n'existe pas (un lien symbolique, même cassé, existe).
#[cfg(test)]
pub(crate) fn etat_par_existence(p: &std::path::Path) -> avash::sftp::EtatCible {
    if std::fs::symlink_metadata(p).is_ok() {
        avash::sftp::EtatCible::Prise
    } else {
        avash::sftp::EtatCible::Libre
    }
}

/// Détermine et réserve le chemin local d'un téléchargement.
///
/// Le nom dérive du chemin distant. On choisit un nom local que `etat` ne dit
/// pas pris (`nom (2).ext` sinon) : un téléchargement ne remplace jamais un
/// fichier existant, comme la réception RDP (SECURITY.md), et un dossier ne
/// fusionne pas avec un homonyme local. Un nom que `etat` dit « à reprendre »
/// (partiel ou dossier laissé par un essai interrompu du même téléchargement,
/// même serveur et même chemin distant) est réutilisé : la reprise retombe sur
/// ses partiels. Un nom réservé par un téléchargement en cours est pris.
///
/// La page ne fournit jamais la cible : un chemin venu d'elle permettrait
/// d'écrire ou de créer un fichier n'importe où (`~/.bashrc`,
/// `~/.config/autostart/x.desktop`).
pub(crate) fn local_target(
    remote: &str,
    etat: impl Fn(&std::path::Path) -> avash::sftp::EtatCible,
) -> Result<CibleReservee, String> {
    let name = nom_distant(remote)?;
    // Sous Windows, un nom `C:evil.dll` joint au dossier remplacerait tout le
    // chemin : le nom se vérifie avant la jointure. Un nom que NTFS refuse
    // (`10:00`, `CON`, `a\b`) prend sa transcription (`10%3A00`).
    let local =
        avash::sftp::nom_local_telechargeable(name, cfg!(windows)).map_err(|e| format!("{e:#}"))?;
    let dossier = avash::sftp::default_local_dir();
    std::fs::create_dir_all(&dossier).map_err(|e| format!("{} : {e}", dossier.display()))?;
    let base = dossier.join(local);
    let mut en_cours = CIBLES_EN_COURS.verrou();
    let choisi = chemin_local_libre(&base, |p| {
        !en_cours.contains(p) && etat(p) != avash::sftp::EtatCible::Prise
    });
    en_cours.insert(choisi.clone());
    Ok(CibleReservee(choisi))
}

/// Premier chemin `utilisable` à partir de `base` : `base`, puis `base (2)`,
/// `base (3)`… en glissant le « (n) » avant l'extension.
fn chemin_local_libre(
    base: &std::path::Path,
    utilisable: impl Fn(&std::path::Path) -> bool,
) -> std::path::PathBuf {
    if utilisable(base) {
        return base.to_path_buf();
    }
    let dir = base.parent().unwrap_or_else(|| std::path::Path::new("."));
    let tige = base
        .file_stem()
        .map_or_default(|s| s.to_string_lossy().into_owned());
    let ext = base.extension().map(|e| e.to_string_lossy().into_owned());
    for n in 2..=u32::MAX {
        let nom = match &ext {
            Some(e) => format!("{tige} ({n}).{e}"),
            None => format!("{tige} ({n})"),
        };
        let candidat = dir.join(nom);
        if utilisable(&candidat) {
            return candidat;
        }
    }
    base.to_path_buf() // inatteignable : 2^32 homonymes déjà présents
}

/// Le fichier ou dossier local qu'un téléversement doit lire.
///
/// Un chemin absolu (un relatif viserait le répertoire courant de
/// l'application) et une cible qui existe, pour une erreur nette au lieu d'un
/// échec de lecture au milieu du transfert. La garde contre un chemin inventé
/// par la page est dans `choix_locaux`.
pub(crate) fn local_source(local: &str) -> Result<std::path::PathBuf, String> {
    let chemin = std::path::Path::new(local);
    if !chemin.is_absolute() || !chemin.exists() {
        return Err(format!(
            "Le fichier à envoyer n'existe pas ou n'est pas un chemin absolu : {local}"
        ));
    }
    Ok(chemin.to_path_buf())
}

/// Résout un chemin distant en absolu (`.` → home). Certains serveurs SFTP
/// refusent `read_dir(".")` : on canonicalise d'abord, et le front affiche
/// alors un vrai chemin dans sa barre plutôt qu'un `.` opaque.
#[tauri::command]
pub async fn sftp_realpath(
    state: tauri::State<'_, SessionStore>,
    id: u64,
    path: String,
) -> Result<String, String> {
    let sftp = sftp_of(&state, id).await?;
    Ok(sftp.realpath(&path).await)
}

/// Liste un répertoire distant via SFTP.
#[tauri::command]
pub async fn sftp_list(
    state: tauri::State<'_, SessionStore>,
    id: u64,
    path: String,
) -> Result<Vec<avash::sftp::SftpEntry>, String> {
    let sftp = sftp_of(&state, id).await?;
    sftp.list(&path).await.map_err(|e| e.to_string())
}

/// Les transferts en cours, par identifiant choisi par le front, avec leur
/// drapeau d'annulation. Le front en lance plusieurs à la fois et en annule
/// un sans toucher aux autres.
#[derive(Default)]
pub struct TransfertsStore {
    pub inner: std::sync::Mutex<std::collections::HashMap<u64, avash::sftp::Annulation>>,
}

/// Inscrit un transfert et rend son drapeau d'annulation ; `retirer` l'ôte à
/// la fin de la commande, en succès comme en erreur.
fn inscrire(store: &tauri::State<'_, TransfertsStore>, transfert: u64) -> avash::sftp::Annulation {
    let drapeau: avash::sftp::Annulation = std::sync::Arc::default();
    store.inner.verrou().insert(transfert, drapeau.clone());
    drapeau
}

/// Annule un transfert en cours : ses boucles s'arrêtent entre deux blocs,
/// et ce qui est écrit reste en place avec sa carte de reprise.
#[tauri::command]
#[must_use]
pub fn sftp_annuler(store: tauri::State<'_, TransfertsStore>, transfert: u64) -> bool {
    match store.inner.verrou().get(&transfert) {
        Some(d) => {
            d.store(true, std::sync::atomic::Ordering::Relaxed);
            true
        }
        None => false,
    }
}

fn retirer(store: &tauri::State<'_, TransfertsStore>, transfert: u64) {
    store.inner.verrou().remove(&transfert);
}

/// Rapporte la progression d'un transfert au front, sans le noyer : au plus
/// un événement toutes les 80 ms, plus le dernier.
///
/// `transfert` identifie la ligne dans la file du panneau ; `termines` et
/// `nombre` ne servent qu'aux dossiers.
pub(crate) fn progress_reporter<R: tauri::Runtime>(
    app: &AppHandle<R>,
    id: u64,
    transfert: u64,
    name: &str,
    kind: &str,
) -> impl FnMut(&str, u64, u64, usize, usize) {
    let app = app.clone();
    let name = name.to_string();
    let kind = kind.to_string();
    let mut last: Option<std::time::Instant> = None;
    move |fichier: &str, done, total, termines, nombre| {
        let due = last.is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(80));
        if due || done == total {
            last = Some(std::time::Instant::now());
            super::emettre(
                &app,
                "sftp-progress",
                serde_json::json!({
                    "id": id, "transfert": transfert, "name": name, "kind": kind,
                    "fichier": fichier, "done": done, "total": total,
                    "termines": termines, "nombre": nombre,
                }),
            );
        }
    }
}

/// Télécharge un fichier ou un dossier distant → local (dossier
/// Téléchargements par défaut). Un fichier à moitié reçu reprend là où il
/// s'était arrêté.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn sftp_download<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: tauri::State<'_, SessionStore>,
    transferts: tauri::State<'_, TransfertsStore>,
    id: u64,
    transfert: u64,
    remote: String,
    is_dir: Option<bool>,
) -> Result<String, String> {
    let sftp = sftp_of(&state, id).await?;
    let dossier = is_dir.unwrap_or(false);
    let reservee = local_target(&remote, |p| sftp.etat_cible(p, &remote, dossier))?;
    let local = reservee.chemin().to_string_lossy().into_owned();
    let name = nom_distant(&remote)?.to_owned();
    let mut report = progress_reporter(&app, id, transfert, &name, "download");
    let annulation = inscrire(&transferts, transfert);
    let issue = if dossier {
        sftp.download_dir_bilan(
            &remote,
            std::path::Path::new(&local),
            Some(&annulation),
            |a| {
                report(&a.fichier, a.fait, a.total, a.termines, a.nombre);
            },
        )
        .await
    } else {
        sftp.download_reprise(
            &remote,
            std::path::Path::new(&local),
            Some(&annulation),
            |f, t| {
                report(&name, f, t, 0, 1);
            },
        )
        .await
        .map(|octets| avash::sftp::BilanDossier {
            octets,
            ..Default::default()
        })
    };
    retirer(&transferts, transfert);
    drop(reservee);
    let bilan = issue.map_err(|e| format!("{e:#}"))?;
    Ok(message_de_telechargement(&local, &bilan))
}

/// Ce que la barre d'état dit d'un téléchargement réussi.
///
/// Sous Windows, une entrée qu'NTFS ne peut pas nommer est écartée au lieu de
/// faire échouer tout le dossier ; le message le dit, avec les premiers noms,
/// pour que rien ne manque en silence. En français, comme les messages
/// d'erreur du cœur.
fn message_de_telechargement(local: &str, bilan: &avash::sftp::BilanDossier) -> String {
    use std::fmt::Write as _;
    let n = bilan.octets;
    let mut message = format!("{local} ({n} octets)");
    // Un nom transcrit pour Windows se dit, avec ce qu'il est
    // devenu, pour qu'on le retrouve.
    if !bilan.transcrits.is_empty() {
        let noms = liste(
            bilan
                .transcrits
                .iter()
                .map(|(distant, local)| format!("{distant} → {local}"))
                .collect(),
        );
        let _ = write!(
            message,
            " ; {} nom(s) transcrit(s) pour Windows : {noms}",
            bilan.transcrits.len()
        );
    }
    if !bilan.ecartes.is_empty() {
        let noms = liste(bilan.ecartes.clone());
        let _ = write!(
            message,
            " ; {} élément(s) non téléchargé(s), nom que ce disque ne peut pas créer \
             ou qu'il confond avec un autre : {noms}",
            bilan.ecartes.len()
        );
    }
    if !bilan.differents.is_empty() {
        let noms = liste(bilan.differents.clone());
        let _ = write!(
            message,
            " ; {} fichier(s) déjà là et différent(s) de ceux du serveur, gardé(s) : {noms}",
            bilan.differents.len()
        );
    }
    dire_le_reste(&mut message, &bilan.liens, &bilan.refuses);
    message
}

/// Les premiers noms d'une liste, les suivants résumés par « … ».
fn liste(noms: Vec<String>) -> String {
    const MONTRES: usize = 5;
    let total = noms.len();
    let mut texte = noms
        .into_iter()
        .take(MONTRES)
        .collect::<Vec<_>>()
        .join(", ");
    if total > MONTRES {
        texte.push_str(", …");
    }
    texte
}

/// Les liens qu'un transfert de dossier n'a pas pris : un dossier fait de liens
/// (`sites-enabled`, `letsencrypt/live`) arriverait sinon vide, en silence.
fn dire_le_reste(message: &mut String, liens: &[String], refuses: &[String]) {
    use std::fmt::Write as _;
    if !liens.is_empty() {
        let noms = liste(liens.to_vec());
        let _ = write!(
            message,
            " ; {} lien(s) ou fichier(s) spécial(aux) non copié(s) : {noms}",
            liens.len()
        );
    }
    if !refuses.is_empty() {
        let noms = liste(refuses.to_vec());
        let _ = write!(
            message,
            " ; {} élément(s) laissé(s), accès refusé ou disparu(s) : {noms}",
            refuses.len()
        );
    }
}

/// Téléverse un fichier ou un dossier local dans un dossier distant, sous son
/// propre nom. Rend le chemin distant créé, suivi de ce qui n'est pas parti. Un fichier à moitié envoyé
/// reprend là où il s'était arrêté.
#[tauri::command]
pub async fn sftp_upload(
    app: AppHandle,
    state: tauri::State<'_, SessionStore>,
    transferts: tauri::State<'_, TransfertsStore>,
    id: u64,
    transfert: u64,
    local: String,
    remote_dir: String,
) -> Result<String, String> {
    // Désigné par l'utilisateur, absolu, existant : voir `choix_locaux`. Le
    // registre est pris sur l'application plutôt qu'en paramètre : clippy borne
    // les commandes à sept arguments, et celle-ci les a déjà.
    let local_path = {
        use tauri::Manager as _;
        super::source_autorisee(&app.state::<super::ChoixLocaux>(), &local)?
    };
    let name = local_path
        .file_name()
        .ok_or_else(|| format!("Nom de fichier illisible : {local}"))?
        .to_string_lossy()
        .into_owned();
    let remote = remote_join(&remote_dir, &name);
    let sftp = sftp_of(&state, id).await?;
    let mut report = progress_reporter(&app, id, transfert, &name, "upload");
    let annulation = inscrire(&transferts, transfert);
    let issue = if local_path.is_dir() {
        sftp.upload_dir_bilan(&local_path, &remote, Some(&annulation), |a| {
            report(&a.fichier, a.fait, a.total, a.termines, a.nombre);
        })
        .await
        .map(|b| (b.liens, b.refuses, b.ecartes))
    } else {
        // Envoi de fichier unitaire : on refuse d'écraser une cible du même nom,
        // sauf reprise d'un envoi interrompu.
        sftp.upload_reprise(&local_path, &remote, true, Some(&annulation), |f, t| {
            report(&name, f, t, 0, 1);
        })
        .await
        .map(|_| (Vec::new(), Vec::new(), Vec::new()))
    };
    retirer(&transferts, transfert);
    let (liens, refuses, ecartes) = issue.map_err(|e| format!("{e:#}"))?;
    let mut message = remote.clone();
    dire_le_reste(&mut message, &liens, &refuses);
    let restes = sftp.restes_de(&remote);
    if !restes.is_empty() {
        use std::fmt::Write as _;
        let n = restes.len();
        let _ = write!(
            message,
            " ; {n} fichier(s) provisoire(s) que le serveur refuse de retirer : {}",
            liste(restes)
        );
    }
    if !ecartes.is_empty() {
        use std::fmt::Write as _;
        let n = ecartes.len();
        let _ = write!(
            message,
            " ; {n} élément(s) au nom non UTF-8, non envoyé(s) : {}",
            liste(ecartes)
        );
    }
    Ok(message)
}

/// Ce qu'une copie d'hôte à hôte a fait : le chemin créé chez la cible, et
/// les entrées d'un dossier qu'elle n'a pas copiées (nom qui porte `\`, que
/// la cible lirait peut-être comme un séparateur, ou nom réservé aux partiels
/// d'Avash).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CopieFaite {
    pub cible: String,
    pub ecartes: Vec<String>,
    /// Liens symboliques et fichiers spéciaux du dossier, non copiés.
    pub liens: Vec<String>,
    /// Éléments refusés par les droits, ou disparus pendant la copie.
    pub refuses: Vec<String>,
}

/// Copie un fichier ou un dossier d'une session vers une autre.
///
/// Par défaut, les octets traversent le poste sans y être écrits (relais par
/// bandes, un descripteur de lecture ici, un d'écriture là-bas). En mode
/// `direct`, c'est l'hôte source qui envoie lui-même, par `scp` lancé chez lui
/// avec l'agent SSH du poste redirigé le temps de la commande : rien ne passe
/// par le poste, mais l'hôte source doit joindre l'hôte cible, et le poste lui
/// prête ses clés ce temps-là. La clé de l'hôte cible y est acceptée au premier
/// contact et refusée si elle change, comme ici.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn sftp_copier_vers<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: tauri::State<'_, SessionStore>,
    transferts: tauri::State<'_, TransfertsStore>,
    id: u64,
    transfert: u64,
    remote: String,
    is_dir: bool,
    id_cible: u64,
    remote_dir_cible: String,
    direct: bool,
) -> Result<CopieFaite, String> {
    let name = nom_distant(&remote)
        .map_err(|_| format!("Chemin distant sans nom : {remote}"))?
        .to_owned();
    let chez_cible = remote_join(&remote_dir_cible, &name);
    if direct {
        // scp chez la source, vers la cible, avec l'agent du poste prêté.
        let (executer, cible) = {
            let store = state.inner.verrou();
            let src = store
                .get(&id)
                .ok_or_else(|| format!("Session {id} inconnue"))?;
            let dst = store
                .get(&id_cible)
                .ok_or_else(|| format!("Session {id_cible} inconnue"))?;
            (src.executer.clone(), dst.cible.clone())
        };
        let (hote, port, user) = cible;
        // `scp -r conf …:/srv/conf` rangerait dans un `/srv/conf` déjà là : on vise
        // son parent. Et un fichier du même nom se refuse, comme en relais.
        let vise = if is_dir {
            // Vide ou « . » : le dossier personnel, qu'un `scp` d'avant la 9.0
            // refuserait sous un nom vide.
            match remote_join(&remote_dir_cible, "") {
                vide if vide.is_empty() => ".".to_owned(),
                dossier => dossier,
            }
        } else {
            // Une cible sans SFTP ne se vérifie pas : scp n'en a pas besoin.
            let sftp = sftp_of(&state, id_cible).await.ok();
            let prise = match &sftp {
                Some(s) => s.existe(&chez_cible).await,
                None => false,
            };
            if prise {
                return Err(format!(
                    "Le fichier « {chez_cible} » existe déjà chez la cible : copie refusée \
                     pour ne pas l'écraser. S'il vient d'une copie coupée, supprimez-le."
                ));
            }
            chez_cible.clone()
        };
        // Gardes sur les chemins et l'adresse, et shell de l'hôte cible : voir
        // `commande_copie_directe`.
        let (commande, mode_sftp) = commande_copie_directe(&remote, &user, &hote, port, &vise)?;
        // Le transfert est inscrit pour que « Annuler » agisse : le drapeau
        // passe à `run_avec_agent`, qui coupe le scp distant quand il est
        // levé ; `retirer` l'ôte en succès comme en erreur.
        let annulation = inscrire(&transferts, transfert);
        let occupe = CopieDirecteEnCours::inscrire(&state, id);
        let issue = executer(commande, Some(annulation)).await;
        drop(occupe);
        retirer(&transferts, transfert);
        let (sortie, code) = issue?;
        if code != 0 {
            let detail = sortie.trim();
            if mode_sftp && (detail.contains("unknown option") || detail.contains("illegal option"))
            {
                return Err(SCP_SANS_MODE_SFTP.to_owned());
            }
            return Err(format!(
                "scp chez la source a rendu le code {code}{}",
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(" : {detail}")
                }
            ));
        }
        return Ok(CopieFaite {
            cible: chez_cible,
            ecartes: Vec::new(),
            liens: Vec::new(),
            refuses: Vec::new(),
        });
    }
    let source = sftp_of(&state, id).await?;
    let cible = sftp_of(&state, id_cible).await?;
    let mut report = progress_reporter(&app, id, transfert, &name, "copie");
    let annulation = inscrire(&transferts, transfert);
    let issue = if is_dir {
        source
            .relayer_dir_bilan(&remote, &cible, &chez_cible, Some(&annulation), |a| {
                report(&a.fichier, a.fait, a.total, a.termines, a.nombre);
            })
            .await
            .map(|b| (b.ecartes, b.liens, b.refuses))
    } else {
        source
            .relayer_vers(
                &remote,
                &cible,
                &chez_cible,
                // Copie d'un fichier unitaire : ne pas écraser une cible du même
                // nom. Le dossier, lui, fusionne.
                true,
                Some(&annulation),
                |f, t| {
                    report(&name, f, t, 0, 1);
                },
            )
            .await
            .map(|_| (Vec::new(), Vec::new(), Vec::new()))
    };
    retirer(&transferts, transfert);
    let (ecartes, liens, refuses) = issue.map_err(|e| format!("{e:#}"))?;
    Ok(CopieFaite {
        cible: chez_cible,
        ecartes,
        liens,
        refuses,
    })
}

/// Le refus d'un scp qui ne connaît pas `-s`.
const SCP_SANS_MODE_SFTP: &str = "Le scp de l'hôte source ne connaît pas le mode SFTP \
     (`scp -s`, OpenSSH 8.7 et suivants), nécessaire pour ce nom : il contient des \
     caractères que le shell de l'hôte cible interpréterait. Copie directe refusée ; \
     décochez « copie directe » pour copier par le poste.";

/// Un chemin que le shell de l'hôte cible lit tel quel : lettres, chiffres et
/// `. _ - + , = @ % / :`. Rien qui cite, sépare, redirige, substitue ou
/// développe (espace, apostrophe, `` ` ``, `$`, `;`, `|`, `&`, `<`, `>`,
/// `*`, `?`, `[`, `~`, `\`, `!`, `#`…), et aucun caractère de contrôle.
fn chemin_sur_pour_shell(chemin: &str) -> bool {
    !chemin.is_empty()
        && chemin
            .chars()
            .all(|c| c.is_alphanumeric() || "._-+,=@%/:".contains(c))
}

/// La commande `scp` qu'exécute l'hôte source pour une copie directe, et si
/// elle est en mode SFTP (`-s`).
///
/// Les chemins et l'adresse deviennent des arguments de scp chez la source :
/// un chemin qui commence par « - » y serait lu comme une option, quelle que
/// soit la mise entre apostrophes (qui ne parle qu'au shell). Le marqueur
/// « -- » clôt les options, et l'on refuse en plus ce qui y ressemble ;
/// l'utilisateur et l'hôte restent dans l'alphabet d'un nom de compte et d'une
/// adresse, une adresse IPv6 entre crochets.
///
/// `citer` protège du shell de l'hôte SOURCE. Avec le protocole scp historique
/// (OpenSSH antérieur à 9.0), le chemin placé après `hôte:` est en plus repassé
/// au shell de l'hôte CIBLE (`scp -t <chemin>`, CVE-2020-15778) : un nom piégé
/// y exécuterait une commande, avec l'agent du poste prêté. Un chemin cible qui
/// n'est pas sûr pour ce shell part donc en mode SFTP (`-s`, OpenSSH 8.7 et
/// suivants), qui n'ouvre aucun shell chez la cible ; un scp plus ancien le
/// refuse, et la copie avec lui (`SCP_SANS_MODE_SFTP`). Un chemin sûr garde la
/// commande d'avant, qui marche avec tous les scp.
fn commande_copie_directe(
    remote: &str,
    user: &str,
    hote: &str,
    port: u16,
    chez_cible: &str,
) -> Result<(String, bool), String> {
    if remote.starts_with('-') || chez_cible.starts_with('-') {
        return Err("Un chemin ne peut pas commencer par « - » pour une copie directe.".into());
    }
    if piege_windows(remote) {
        return Err(
            "Ce nom contient des caractères qu'un shell Windows exécuterait : \
             passez par la copie relayée par ce poste."
                .into(),
        );
    }
    let sain = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-:[]@".contains(c))
    };
    // Une adresse IPv6 littérale va entre crochets : sans eux, scp coupe
    // l'hôte au premier « : » (`2001:db8::7` deviendrait l'hôte `2001`), et la
    // source, l'agent du poste prêté, joindrait une autre machine. Des
    // crochets qui ne bordent pas toute l'adresse ne sont pas une adresse.
    let nu = hote
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(hote);
    if !sain(user) || !sain(nu) || nu.contains(['[', ']']) {
        return Err(format!(
            "Utilisateur ou adresse de la cible inattendus pour scp : {user}@{hote}"
        ));
    }
    let hote = if nu.contains(':') {
        format!("[{nu}]")
    } else {
        nu.to_owned()
    };
    let mode_sftp = !chemin_sur_pour_shell(chez_cible);
    let commande = format!(
        "scp {}-rpq -o BatchMode=yes -o StrictHostKeyChecking=accept-new -P {port} -- {} {}@{}:{}",
        if mode_sftp { "-s " } else { "" },
        citer(remote),
        citer(user),
        citer(&hote),
        citer(chez_cible)
    );
    Ok((commande, mode_sftp))
}

/// Un argument pour le shell distant, entre apostrophes, une apostrophe
/// intérieure fermée, échappée et rouverte : `it's` → `'it'\''s'`. La barre
/// inverse aussi : fish la lit entre apostrophes, et `\'` y fermerait la citation.
pub(crate) fn citer(s: &str) -> String {
    let mut cite = String::with_capacity(s.len() + 2);
    cite.push('\'');
    for c in s.chars() {
        if matches!(c, '\'' | '\\') {
            cite.push_str("'\\");
            cite.push(c);
        }
        cite.push(if matches!(c, '\'' | '\\') { '\'' } else { c });
    }
    cite.push('\'');
    cite
}

/// Un chemin rendu par un serveur Windows (`/C:/…`), qu'un shell Windows
/// interpréterait malgré les apostrophes.
fn piege_windows(chemin: &str) -> bool {
    let nu = chemin.strip_prefix('/').unwrap_or(chemin).as_bytes();
    let lecteur = nu.len() > 1 && nu[0].is_ascii_alphabetic() && nu[1] == b':';
    lecteur && chemin.contains(|c| "&|<>^%!\"'`$();".contains(c))
}

/// Concatène un dossier distant et un nom, comme le fait le front.
pub(crate) fn remote_join(dir: &str, name: &str) -> String {
    if dir.is_empty() || dir == "." {
        return name.to_string();
    }
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

#[tauri::command]
pub async fn sftp_mkdir(
    state: tauri::State<'_, SessionStore>,
    id: u64,
    path: String,
) -> Result<(), String> {
    let sftp = sftp_of(&state, id).await?;
    sftp.mkdir(&path).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn sftp_remove(
    state: tauri::State<'_, SessionStore>,
    id: u64,
    path: String,
    is_dir: bool,
) -> Result<(), String> {
    let sftp = sftp_of(&state, id).await?;
    sftp.remove(&path, is_dir).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn sftp_rename(
    state: tauri::State<'_, SessionStore>,
    id: u64,
    from: String,
    to: String,
) -> Result<(), String> {
    let sftp = sftp_of(&state, id).await?;
    sftp.rename(&from, &to).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests_message {
    use super::message_de_telechargement;
    use avash::sftp::BilanDossier;

    /// Un dossier dont des entrées ont été
    /// écartées le dit, avec les cinq premiers noms et leur nombre.
    #[test]
    fn un_telechargement_dit_ce_qu_il_a_ecarte() {
        let propre = BilanDossier {
            octets: 12,
            ..Default::default()
        };
        assert_eq!(message_de_telechargement("/d", &propre), "/d (12 octets)");
        let bilan = BilanDossier {
            octets: 3,
            ecartes: (0..7).map(|i| format!("m{i}:2,S")).collect(),
            ..Default::default()
        };
        let m = message_de_telechargement("/d", &bilan);
        assert!(m.contains("7 élément(s) non téléchargé(s)"), "{m}");
        assert!(
            m.contains("m0:2,S, m1:2,S") && m.contains("m4:2,S, …"),
            "{m}"
        );
        assert!(!m.contains("m5:2,S"), "{m}");
    }

    /// Les noms transcrits pour Windows se disent, avec ce
    /// qu'ils sont devenus.
    #[test]
    fn un_telechargement_dit_ce_qu_il_a_transcrit() {
        let bilan = BilanDossier {
            octets: 5,
            transcrits: vec![("cur:x".to_owned(), "cur%3Ax".to_owned())],
            ..Default::default()
        };
        assert_eq!(
            message_de_telechargement("/d", &bilan),
            "/d (5 octets) ; 1 nom(s) transcrit(s) pour Windows : cur:x → cur%3Ax"
        );
    }
}

#[cfg(test)]
mod tests_citer {
    use super::citer;

    /// Le chemin part dans une commande shell chez la source : une apostrophe
    /// ou un espace dans un nom de fichier ne doit ni casser la commande ni en
    /// injecter une autre.
    #[test]
    fn citer_rend_le_shell_inoffensif() {
        assert_eq!(citer("simple"), "'simple'");
        assert_eq!(citer("avec espace"), "'avec espace'");
        assert_eq!(citer("l'apostrophe"), "'l'\\''apostrophe'");
        assert_eq!(citer("$(rm -rf /)"), "'$(rm -rf /)'");
    }
}
