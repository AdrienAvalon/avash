//! SFTP : liste, transferts avec progression, dossiers, renommage,
//! suppression, via russh-sftp sur une session existante.

use anyhow::{anyhow, Context, Result};
use russh_sftp::client::SftpSession;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Taille des blocs de transfert. 64 Kio : au-dessus, le gain est nul ;
/// en dessous, la progression est fine mais les allers-retours coûtent.
const CHUNK: usize = 64 * 1024;

/// Écritures SFTP en vol par fichier (voir `SftpHandle::sous_systeme`).
const ECRITURES_EN_VOL: usize = 16;

/// Ce qu'une requête de lecture peut demander : russh-sftp 4 demande la taille
/// que le serveur annonce (`limits@openssh.com`, 255 Kio chez OpenSSH), bornée
/// par sa taille de paquet (256 Kio), quel que soit le tampon de l'appelant.
const LECTURE_MAX: usize = 256 * 1024;

/// Octets de lecture en vol sur une session SFTP, toutes bandes et tous
/// fichiers confondus.
///
/// russh-sftp exige la réponse de chaque requête dans un délai compté dès son
/// écriture, et le serveur répond dans l'ordre, au débit du lien : trop de
/// lectures en vol font expirer les dernières sur un lien lent. Chaque lecture
/// prend sa part de ce budget avant de partir et la rend à sa réponse, si bien
/// que ce qui attend chez le serveur ne dépasse jamais 2 Mio, soit une fenêtre
/// de canal SSH. Les écritures n'en ont pas besoin : elles ne partent qu'à
/// mesure que la fenêtre SSH du serveur s'ouvre, et le délai de russh-sftp ne
/// court qu'une fois la requête écrite.
const BUDGET_LECTURES: usize = 2 * 1024 * 1024;

/// Délai de réponse d'une requête SFTP, en secondes.
///
/// Les 10 s par défaut de russh-sftp feraient de ce délai un débit plancher
/// (2 Mio en vol en 10 s, 1,7 Mbit/s). À 30 s, le plancher tombe à
/// 0,6 Mbit/s. Un lien mort reste vu par le keepalive SSH (30 s, trois essais)
/// et, en plein envoi, par le délai d'acquittement TCP de la session.
const DELAI_REQUETE_S: u64 = 30;

/// Nom du fichier temporaire d'un téléchargement : `rapport.pdf.part`.
fn chemin_partiel(local: &Path) -> PathBuf {
    let mut nom = local.as_os_str().to_owned();
    nom.push(".part");
    PathBuf::from(nom)
}

/// Promeut le `.part` complet sur sa cible définitive ; si le renommage échoue,
/// garde le `.part` et le dit dans l'erreur.
///
/// Sous Windows, le remplacement échoue si la cible est ouverte ailleurs sans
/// `FILE_SHARE_DELETE` ou porte l'attribut lecture seule. Le transfert est
/// pourtant complet dans le `.part` : on le pointe sans le supprimer, pour
/// qu'aucune donnée ne soit perdue. Le message n'est pas réservé à
/// `cfg(windows)` : tout échec de renommage laisse bien le `.part`, ce qui le
/// rend vérifiable sous Unix (cible qui est un répertoire).
async fn promouvoir_partiel(partiel: &Path, local: &Path) -> Result<()> {
    tokio::fs::rename(partiel, local).await.with_context(|| {
        format!(
            "Renommage vers {} (le fichier complet est dans {})",
            local.display(),
            partiel.display()
        )
    })
}

use super::ssh::AvashSession;

#[derive(Debug, Clone, Serialize)]
pub struct SftpEntry {
    pub name: String,
    pub is_dir: bool,
    /// Fichier régulier ? Distinct de `!is_dir` : un lien symbolique et un
    /// fichier spécial ne sont ni l'un ni l'autre. `parcourir` s'en sert pour
    /// écarter ces entrées d'un transfert récursif.
    pub is_file: bool,
    pub size: u64,
    pub modified: Option<u64>,
}

/// Handle SFTP vivant : le front liste et transfère via ces commandes.
///
/// Possède la session SSH mère quand il l'a reçue (`open`) ; avec `open_on`,
/// elle reste à l'appelant, qui doit la garder vivante.
pub struct SftpHandle {
    pub sftp: SftpSession,
    _session: Option<AvashSession>,
    /// Budget d'octets de lecture en vol de cette session (`BUDGET_LECTURES`).
    lectures: tokio::sync::Semaphore,
}

impl SftpHandle {
    /// Ouvre le sous-système SFTP sur une session (consommée, gardée vivante).
    pub async fn open(mut session: AvashSession) -> Result<Self> {
        let sftp = Self::sous_systeme(&mut session).await?;
        Ok(Self {
            sftp,
            _session: Some(session),
            lectures: tokio::sync::Semaphore::new(BUDGET_LECTURES),
        })
    }

    /// Ouvre le sous-système SFTP sur un canal supplémentaire d'une session
    /// qui reste à l'appelant (celle du terminal, typiquement). Pas de seconde
    /// connexion ni de seconde authentification : le protocole multiplexe les
    /// canaux, et le serveur ne voit qu'une session. Le canal vit tant que la
    /// session vit.
    pub async fn open_on(session: &mut AvashSession) -> Result<Self> {
        let sftp = Self::sous_systeme(session).await?;
        Ok(Self {
            sftp,
            _session: None,
            lectures: tokio::sync::Semaphore::new(BUDGET_LECTURES),
        })
    }

    async fn sous_systeme(session: &mut AvashSession) -> Result<SftpSession> {
        let channel = session.open_sftp_channel().await?;
        // Une lecture à la fois par fichier, seize écritures en vol.
        //
        // Lectures : le parallélisme est déjà fait ici, par bandes, et la
        // reprise repose sur la carte des bandes reçues. La lecture anticipée
        // de russh-sftp ferait déborder une bande sur la suivante et laisserait,
        // après une annulation, des requêtes en vol qui feraient expirer la
        // suivante.
        //
        // Écritures : seize en vol (le défaut de russh-sftp 4) ; une seule
        // limiterait l'envoi à 64 Kio par aller-retour. La reprise d'un envoi
        // n'inscrit sa carte qu'après un `flush`, qui attend tous les accusés :
        // une erreur en plein envoi ne perd que des écritures que la carte ne
        // promettait pas. Test `un_envoi_sous_latence_garde_plusieurs_ecritures_en_vol`.
        //
        // Taille des écritures : russh-sftp 4 préfère 32 Kio par paquet ; on
        // aligne la préférence sur la taille maximale du paquet, le serveur
        // restant maître par `limits@openssh.com` ; les blocs font 64 Kio
        // (`CHUNK`).
        let defaut = russh_sftp::client::Config::default();
        let reglages = russh_sftp::client::Config {
            max_concurrent_reads: 1,
            max_concurrent_writes: ECRITURES_EN_VOL,
            max_write_packet_len: defaut.max_packet_len,
            request_timeout_secs: DELAI_REQUETE_S,
            ..defaut
        };
        SftpSession::new_with_config(channel.into_stream(), reglages)
            .await
            .context("Ouverture sous-système SFTP")
    }

    /// Prend sur le budget de la session de quoi lire `octets` en une requête
    /// (voir `BUDGET_LECTURES`) ; la part revient au budget quand la garde
    /// tombe, une fois la lecture rendue. Un appel à `read` sur un `File` de
    /// russh-sftp émet au plus une requête : la garde la couvre donc entière.
    /// Le sémaphore n'est jamais fermé ; s'il l'était, on lirait sans budget
    /// plutôt que d'échouer.
    async fn avant_lecture(&self, octets: u64) -> Option<tokio::sync::SemaphorePermit<'_>> {
        let part = usize::try_from(octets).map_or(LECTURE_MAX, |o| o.clamp(1, LECTURE_MAX));
        self.lectures
            .acquire_many(u32::try_from(part).unwrap_or(u32::MAX))
            .await
            .ok()
    }

    /// Liste un répertoire distant.
    pub async fn list(&self, path: &str) -> Result<Vec<SftpEntry>> {
        let entries = self
            .sftp
            .read_dir(path)
            .await
            .with_context(|| format!("Lecture répertoire distant {path}"))?;
        Ok(entries
            .into_iter()
            .map(|e| {
                let m = e.metadata();
                SftpEntry {
                    name: e.file_name(),
                    is_dir: e.file_type().is_dir(),
                    is_file: e.file_type().is_file(),
                    size: m.len(),
                    modified: m.mtime.map(u64::from),
                }
            })
            .collect())
    }

    /// Télécharge un fichier distant → local.
    pub async fn download(&self, remote: &str, local: &Path) -> Result<u64> {
        self.download_with(remote, local, |_, _| {}).await
    }

    /// Téléverse un fichier local → distant.
    pub async fn upload(&self, local: &Path, remote: &str) -> Result<u64> {
        self.upload_with(local, remote, |_, _| {}).await
    }

    /// Téléchargement avec progression : `progress(octets_faits, total)`.
    /// `total` vaut 0 si le serveur ne donne pas la taille.
    ///
    /// Le transfert passe par un fichier `.part` voisin, renommé une fois
    /// complet : `File::create` tronquerait la cible, et une coupure laisserait
    /// à sa place un fichier tronqué portant le bon nom. Tant que le transfert
    /// n'a pas abouti, la cible n'est pas touchée.
    pub async fn download_with(
        &self,
        remote: &str,
        local: &Path,
        progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        cible_locale_nommable(local, cfg!(windows))?;
        let total = self.sftp.metadata(remote).await.map_or(0, |m| m.len());
        self.telecharger_connu(remote, local, total, None, progress)
            .await
    }

    /// [`download_with`](Self::download_with) sur un fichier dont la taille
    /// est déjà lue (0 : inconnue), annulable entre deux blocs. Évite de relire
    /// les attributs, un aller-retour de plus par fichier.
    async fn telecharger_connu(
        &self,
        remote: &str,
        local: &Path,
        total: u64,
        annulation: Option<&Annulation>,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        let partiel = chemin_partiel(local);
        // Taille connue et fichier assez gros : on lit en bandes parallèles.
        if total > (2 * CHUNK) as u64 {
            let recu = self
                .telecharger_en_bandes(remote, &partiel, total, &mut progress)
                .await;
            return match recu {
                Ok(n) => {
                    promouvoir_partiel(&partiel, local).await?;
                    Ok(n)
                }
                Err(e) => {
                    let _ = tokio::fs::remove_file(&partiel).await;
                    Err(e)
                }
            };
        }
        // Le descripteur distant n'est ouvert qu'ici : le chemin en bandes
        // ouvre les siens, et l'ouvrir plus tôt coûterait un aller-retour.
        let mut remote_file = self
            .sftp
            .open(remote)
            .await
            .with_context(|| format!("Ouverture distant {remote}"))?;
        let mut local_file = tokio::fs::File::create(&partiel)
            .await
            .with_context(|| format!("Création local {}", partiel.display()))?;
        let mut buf = vec![0u8; CHUNK];
        let mut done = 0u64;
        // Une taille connue borne ce que le serveur rendra ; inconnue, une
        // requête entière.
        let part = if total > 0 { total } else { LECTURE_MAX as u64 };
        let issue = async {
            loop {
                verifier(annulation)?;
                let garde = self.avant_lecture(part).await;
                let n = remote_file
                    .read(&mut buf)
                    .await
                    .context("Lecture distante")?;
                drop(garde);
                if n == 0 {
                    break;
                }
                local_file
                    .write_all(&buf[..n])
                    .await
                    .context("Écriture locale")?;
                done += n as u64;
                progress(done, total.max(done));
            }
            local_file.flush().await.context("Vidage local")?;
            anyhow::Ok(())
        }
        .await;
        drop(local_file);
        // Un transfert interrompu n'a pas à laisser de trace : ni fichier
        // tronqué à la place de la cible, ni `.part` orphelin.
        if let Err(e) = issue {
            let _ = tokio::fs::remove_file(&partiel).await;
            return Err(e);
        }
        // Un fichier distant rétréci pendant la lecture (journal en rotation)
        // atteint un EOF propre plus tôt : sans ce contrôle, le préfixe serait
        // promu sur la cible, transfert annoncé réussi. On ne contrôle qu'une
        // taille connue (`total > 0`) et on n'exige que `done >= total` : un
        // fichier qui GROSSIT pendant la lecture reste un transfert complet.
        // Le `drop(local_file)` a déjà eu lieu : le `.part` peut être supprimé
        // même sous Windows.
        if total > 0 && done < total {
            let _ = tokio::fs::remove_file(&partiel).await;
            anyhow::bail!(
                "Transfert incomplet : {done} octets reçus sur {total} annoncés \
                 (le fichier distant a changé pendant le transfert)."
            );
        }
        promouvoir_partiel(&partiel, local).await?;
        Ok(done)
    }

    /// Téléchargement en bandes parallèles.
    ///
    /// `File` de russh-sftp n'émet **qu'une** requête `SSH_FXP_READ` à la fois
    /// et attend sa réponse : le débit descendant plafonnerait à
    /// `CHUNK / aller-retour`. La montée, elle, est pipelinée par la
    /// bibliothèque (`ECRITURES_EN_VOL` écritures en vol par fichier).
    ///
    /// Gain mesuré contre un `internal-sftp` d'OpenSSH sur 8 Mio
    /// (`examples/sftp_probe.rs`, latence introduite par un relais) : environ
    /// 6 à 7 × entre 10 et 60 ms d'aller-retour, ~2 × à faible latence.
    ///
    /// Faute d'API publique pour empiler des lectures sur un même descripteur,
    /// on ouvre plusieurs descripteurs sur le même chemin (licite, et bien en
    /// deçà de la limite d'un serveur OpenSSH) et chacun lit sa bande, à son
    /// propre décalage. Les écritures locales ne se recouvrent pas : chaque
    /// bande a son propre descripteur local et son propre intervalle, donc
    /// aucun verrou.
    async fn telecharger_en_bandes(
        &self,
        remote: &str,
        partiel: &Path,
        total: u64,
        progress: &mut impl FnMut(u64, u64),
    ) -> Result<u64> {
        /// Au-delà, on encombre le serveur sans gagner : le lien sature avant.
        const BANDES_MAX: u64 = 8;
        let bandes = (total / (CHUNK as u64)).clamp(1, BANDES_MAX);
        let taille_bande = total.div_ceil(bandes);

        // Le fichier est créé (et vidé) une fois, avant que les bandes n'y
        // écrivent chacune à son décalage.
        tokio::fs::File::create(partiel)
            .await
            .with_context(|| format!("Création local {}", partiel.display()))?;

        // La progression appartient à l'appelant et n'est pas partageable : les
        // bandes annoncent leur avancement, cette tâche-ci le rapporte.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
        let mut travaux = Vec::new();
        for i in 0..bandes {
            let debut = i * taille_bande;
            let fin = ((i + 1) * taille_bande).min(total);
            if debut >= fin {
                break;
            }
            travaux.push(self.une_bande(remote, partiel, debut, fin, tx.clone()));
        }
        drop(tx); // sans quoi la boucle d'annonce n'aurait pas de fin

        let annonces = async {
            let mut fait = 0u64;
            while let Some(n) = rx.recv().await {
                fait += n;
                progress(fait, total);
            }
            fait
        };
        let (issues, fait) = tokio::join!(futures::future::join_all(travaux), annonces);
        for issue in issues {
            issue?;
        }
        // Une bande qui tombe sur une fin de fichier prématurée sort de sa
        // boucle sans erreur : le fichier distant a rétréci en cours de route.
        // Sans ce contrôle, le `.part`, écrit à des décalages disjoints,
        // contiendrait des **zéros au milieu** et serait promu sur la cible.
        anyhow::ensure!(
            fait == total,
            "Transfert incomplet : {fait} octets reçus sur {total} annoncés \
             (le fichier distant a changé pendant le transfert)."
        );
        Ok(fait)
    }

    /// Lit `[debut, fin)` du fichier distant et l'écrit au même décalage local.
    async fn une_bande(
        &self,
        remote: &str,
        partiel: &Path,
        debut: u64,
        fin: u64,
        tx: tokio::sync::mpsc::UnboundedSender<u64>,
    ) -> Result<()> {
        use tokio::io::AsyncSeekExt as _;
        let mut distant = self
            .sftp
            .open(remote)
            .await
            .with_context(|| format!("Ouverture distant {remote}"))?;
        distant
            .seek(std::io::SeekFrom::Start(debut))
            .await
            .context("Positionnement distant")?;
        let mut local = tokio::fs::OpenOptions::new()
            .write(true)
            .open(partiel)
            .await
            .with_context(|| format!("Ouverture local {}", partiel.display()))?;
        local
            .seek(std::io::SeekFrom::Start(debut))
            .await
            .context("Positionnement local")?;

        let mut buf = vec![0u8; CHUNK];
        let mut reste = fin - debut;
        while reste > 0 {
            let vise = usize::try_from(reste.min(CHUNK as u64)).unwrap_or(CHUNK);
            let garde = self.avant_lecture(LECTURE_MAX as u64).await;
            let n = distant
                .read(&mut buf[..vise])
                .await
                .context("Lecture distante")?;
            drop(garde);
            if n == 0 {
                break; // le fichier a rétréci depuis la lecture de sa taille
            }
            local
                .write_all(&buf[..n])
                .await
                .context("Écriture locale")?;
            reste -= n as u64;
            let _ = tx.send(n as u64);
        }
        local.flush().await.context("Vidage local")?;
        Ok(())
    }

    /// Téléversement avec progression.
    pub async fn upload_with(
        &self,
        local: &Path,
        remote: &str,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        let mut local_file = tokio::fs::File::open(local)
            .await
            .with_context(|| format!("Ouverture local {}", local.display()))?;
        let total = local_file.metadata().await.map_or(0, |m| m.len());
        let mut remote_file = self
            .sftp
            .create(remote)
            .await
            .with_context(|| format!("Création distant {remote}"))?;
        let mut buf = vec![0u8; CHUNK];
        let mut done = 0u64;
        loop {
            let n = local_file.read(&mut buf).await.context("Lecture locale")?;
            if n == 0 {
                break;
            }
            remote_file
                .write_all(&buf[..n])
                .await
                .context("Écriture distante")?;
            done += n as u64;
            progress(done, total.max(done));
        }
        remote_file.shutdown().await.context("Fermeture distante")?;
        // Même règle que `download_with` : un fichier local tronqué pendant
        // l'envoi atteint un EOF plus tôt, et le distant recevrait un fichier
        // court annoncé réussi. Taille connue (`total > 0`) et `done >= total`
        // toléré (un fichier local qui grossit reste complet).
        if total > 0 && done < total {
            anyhow::bail!(
                "Envoi incomplet : {done} octets envoyés sur {total} (le fichier local a changé pendant l'envoi)."
            );
        }
        Ok(done)
    }

    /// Chemin absolu correspondant à `path` (`.` → home au login).
    /// En cas d'échec, rend `path` inchangé : mieux vaut tenter la liste que
    /// bloquer l'ouverture du panneau.
    pub async fn realpath(&self, path: &str) -> String {
        self.sftp
            .canonicalize(path)
            .await
            .unwrap_or_else(|_| path.to_string())
    }

    pub async fn mkdir(&self, path: &str) -> Result<()> {
        self.sftp
            .create_dir(path)
            .await
            .with_context(|| format!("Création du dossier {path}"))
    }

    /// Supprime un fichier, ou un dossier **vide** (`is_dir`). Un dossier
    /// plein est refusé par le serveur : on ne fait pas de `rm -rf` implicite.
    pub async fn remove(&self, path: &str, is_dir: bool) -> Result<()> {
        if is_dir {
            self.sftp
                .remove_dir(path)
                .await
                .with_context(|| format!("Suppression du dossier {path} (doit être vide)"))
        } else {
            self.sftp
                .remove_file(path)
                .await
                .with_context(|| format!("Suppression de {path}"))
        }
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<()> {
        self.sftp
            .rename(from, to)
            .await
            .with_context(|| format!("Renommage {from} → {to}"))
    }

    pub async fn close(self) -> Result<()> {
        self.sftp.close().await.map_err(|e| anyhow!(e))
    }
}

// ---------- Transferts : dossiers, reprise, bandes montantes, annulation, relais ----------

/// Annulation coopérative d'un transfert : l'interface la lève, les boucles la
/// lisent entre deux blocs. Ce qui est déjà écrit reste en place, avec sa carte
/// de reprise.
pub type Annulation = std::sync::Arc<std::sync::atomic::AtomicBool>;

/// Où en est un transfert qui peut porter plusieurs fichiers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Avancement {
    /// Le fichier en cours (chemin relatif à la racine du transfert).
    pub fichier: String,
    /// Octets faits et total, tous fichiers confondus.
    pub fait: u64,
    pub total: u64,
    /// Fichiers terminés et nombre de fichiers (les dossiers ne comptent pas).
    pub termines: usize,
    pub nombre: usize,
}

/// Une entrée d'un parcours distant, relative à la racine parcourue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntreeDistante {
    pub chemin: String,
    pub dossier: bool,
    pub taille: u64,
    /// Date de modification lue dans le `READDIR` : avec la taille, de quoi
    /// valider une carte de reprise sans relire les attributs.
    pub mtime: Option<u64>,
}

/// Nombre d'entrées qu'un parcours accepte : un serveur peut annoncer une
/// arborescence sans fin (lien qui boucle), on s'arrête et on le dit.
const ENTREES_MAX: usize = 100_000;

/// Message de l'erreur d'annulation, que l'interface reconnaît.
pub const ANNULE: &str = "Transfert annulé.";

/// Fichiers d'un dossier transférés à la fois.
///
/// Un petit fichier coûte plusieurs allers-retours strictement séquentiels :
/// les passer un à un ferait dépendre un dossier de petits fichiers de la
/// latence, quel que soit le débit. Seize petits fichiers sont en vol ; un gros
/// fichier (en bandes) compte pour `PLACES_GROS_FICHIER`, si bien que quatre
/// gros au plus restent de front : leurs lectures se partagent de toute façon
/// le budget de la session (`BUDGET_LECTURES`), et seize fois huit bandes
/// ouvriraient cent vingt-huit descripteurs chez le serveur pour rien.
const FICHIERS_EN_VOL: usize = 16;

/// Places qu'un gros fichier (plus de deux blocs, donc en bandes ou en
/// reprise) prend parmi les `FICHIERS_EN_VOL` d'un dossier.
const PLACES_GROS_FICHIER: u32 = 4;

/// Places qu'un fichier de `taille` octets prend dans un dossier.
fn places_pour(taille: u64) -> u32 {
    if taille > (2 * CHUNK) as u64 {
        PLACES_GROS_FICHIER
    } else {
        1
    }
}

/// Ce qu'un fichier en vol rapporte à la boucle qui tient la progression.
enum Nouvelle {
    /// Octets de plus pour ce fichier, depuis sa dernière annonce.
    Octets(String, u64),
    /// Fichier terminé ; porte le reliquat entre les annonces et le total rendu.
    Fini(String, u64),
}

/// Traduit l'avancement cumulé d'un fichier (ce que rapportent les transferts
/// d'un fichier) en écarts pour la boucle commune du dossier.
struct Rapporteur {
    nom: String,
    vu: std::sync::atomic::AtomicU64,
    tx: tokio::sync::mpsc::UnboundedSender<Nouvelle>,
}

impl Rapporteur {
    fn nouveau(nom: String, tx: tokio::sync::mpsc::UnboundedSender<Nouvelle>) -> Self {
        Self {
            nom,
            vu: std::sync::atomic::AtomicU64::new(0),
            tx,
        }
    }

    fn avance(&self, cumul: u64) {
        let avant = self
            .vu
            .fetch_max(cumul, std::sync::atomic::Ordering::Relaxed);
        if cumul > avant {
            let _ = self
                .tx
                .send(Nouvelle::Octets(self.nom.clone(), cumul - avant));
        }
    }

    fn fini(&self, n: u64) {
        let vu = self.vu.load(std::sync::atomic::Ordering::Relaxed);
        let _ = self
            .tx
            .send(Nouvelle::Fini(self.nom.clone(), n.saturating_sub(vu)));
    }
}

/// L'erreur est-elle (au fond) une annulation ?
fn est_annule(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.to_string() == ANNULE)
}

/// Ce qu'un fichier en vol rend en erreur : l'annulation telle quelle (que
/// l'interface reconnaît), toute autre erreur avec le nom du fichier.
fn avec_le_fichier(e: anyhow::Error, nom: &str) -> anyhow::Error {
    if est_annule(&e) {
        anyhow!(ANNULE)
    } else {
        e.context(nom.to_owned())
    }
}

/// Transfère les `fichiers` d'un dossier, `FICHIERS_EN_VOL` à la fois, et tient
/// la progression commune.
///
/// Chaque fichier reçoit un drapeau d'arrêt levé à la première erreur, ou dès
/// que l'utilisateur annule : ceux qui sont en vol s'arrêtent à leur prochain
/// bloc et nettoient derrière eux (partiel retiré, ou gardé avec sa carte de
/// reprise pour un gros fichier), ceux qui n'étaient pas partis ne partent pas.
/// On attend qu'ils aient tous rendu la main avant de répondre, et l'erreur
/// rendue est la vraie cause, pas l'« annulé » des fichiers qu'elle a arrêtés.
async fn en_vol<T, F, Fut>(
    fichiers: Vec<(T, u32)>,
    total: u64,
    annulation: Option<&Annulation>,
    mut progress: impl FnMut(Avancement),
    un_fichier: F,
) -> Result<u64>
where
    F: Fn(T, Annulation, tokio::sync::mpsc::UnboundedSender<Nouvelle>) -> Fut,
    Fut: std::future::Future<Output = Result<u64>>,
{
    use futures::StreamExt as _;
    use std::sync::atomic::Ordering::Relaxed;
    verifier(annulation)?;
    let nombre = fichiers.len();
    let arret: Annulation = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fini = std::sync::atomic::AtomicBool::new(false);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Nouvelle>();
    let arret_des_fichiers = arret.clone();
    // Chaque fichier porte ses places (voir `places_pour`) : seize petits ou
    // quatre gros à la fois. Le sémaphore est équitable : un gros fichier qui
    // attend ses places ne se fait pas doubler sans fin par les petits.
    let places = tokio::sync::Semaphore::new(FICHIERS_EN_VOL);
    let places = &places;
    let un_fichier = &un_fichier;
    let travaux = futures::stream::iter(fichiers)
        .map(move |(f, poids)| {
            let arret = arret_des_fichiers.clone();
            let tx = tx.clone();
            async move {
                let _place = places.acquire_many(poids).await.ok();
                un_fichier(f, arret, tx).await
            }
        })
        .buffer_unordered(FICHIERS_EN_VOL);
    let consommer = async {
        // Le flux (et le dernier émetteur d'annonces qu'il tient) meurt à la
        // fin de ce bloc : la boucle d'annonces peut alors s'arrêter.
        let mut travaux = std::pin::pin!(travaux);
        let mut cause: Option<anyhow::Error> = None;
        while let Some(issue) = travaux.next().await {
            if let Err(e) = issue {
                arret.store(true, Relaxed);
                let remplacer = match &cause {
                    None => true,
                    Some(c) => est_annule(c) && !est_annule(&e),
                };
                if remplacer {
                    cause = Some(e);
                }
            }
        }
        fini.store(true, Relaxed);
        cause
    };
    let annonces = async {
        let (mut fait, mut termines) = (0u64, 0usize);
        while let Some(nouvelle) = rx.recv().await {
            let fichier = match nouvelle {
                Nouvelle::Octets(nom, n) => {
                    fait += n;
                    nom
                }
                Nouvelle::Fini(nom, reliquat) => {
                    fait += reliquat;
                    termines += 1;
                    nom
                }
            };
            // Un fichier qui grossit pendant le transfert fait passer `fait`
            // au-delà du total compté au parcours. Le total suit alors ce qui
            // passe : la progression ne dépasse jamais 100 %.
            progress(Avancement {
                fichier,
                fait,
                total: total.max(fait),
                termines,
                nombre,
            });
        }
        fait
    };
    // L'annulation de l'utilisateur, recopiée sur le drapeau des fichiers.
    let miroir = async {
        let Some(a) = annulation else { return };
        while !fini.load(Relaxed) {
            if a.load(Relaxed) {
                arret.store(true, Relaxed);
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    };
    let (cause, fait, ()) = tokio::join!(consommer, annonces, miroir);
    match cause {
        Some(e) => Err(e),
        None => Ok(fait),
    }
}

fn verifier(annulation: Option<&Annulation>) -> Result<()> {
    if annulation.is_some_and(|a| a.load(std::sync::atomic::Ordering::Relaxed)) {
        anyhow::bail!(ANNULE);
    }
    Ok(())
}

fn chemin_reprise(partiel: &Path) -> PathBuf {
    let mut nom = partiel.as_os_str().to_owned();
    nom.push(".reprise");
    PathBuf::from(nom)
}

/// Carte de reprise d'un transfert en bandes : ce que le fichier fait, quand,
/// et les bandes déjà complètes. Écrite à côté du `.part` ; effacée avec lui.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
struct Reprise {
    taille: u64,
    mtime: Option<u64>,
    /// Bandes complètes, `[debut, fin)`.
    faites: Vec<(u64, u64)>,
    /// Chemin distant que cette carte vise (envoi seulement ; `None` en
    /// téléchargement, où la carte est repérée par le `.part` local).
    /// `default` de serde : une vieille carte sans ce champ se relit encore, et
    /// vaut alors pour aucune cible.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cible: Option<String>,
}

impl Reprise {
    fn lire(chemin: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(chemin).ok()?).ok()
    }
    /// Écrit la carte. Un échec n'arrête pas le transfert (il n'y perd rien
    /// grâce à `vaut_pour` et à `part_assez_long`), mais il est journalisé pour
    /// expliquer une relance qui repart de zéro.
    fn ecrire(&self, chemin: &Path) {
        let ecrit = serde_json::to_vec(self)
            .map_err(anyhow::Error::from)
            .and_then(|json| crate::ecrire_atomiquement(chemin, &json));
        if let Err(e) = ecrit {
            tracing::warn!(
                "Carte de reprise {} non écrite : {e:#}. Une relance repartira de zéro \
                 pour ce fichier.",
                chemin.display()
            );
        }
    }
    /// Cette carte vaut-elle pour un fichier de cette taille et de cette date ?
    fn vaut_pour(&self, taille: u64, mtime: Option<u64>) -> bool {
        self.taille == taille && self.mtime == mtime
    }
    /// Cette carte d'envoi vise-t-elle bien ce chemin distant ?
    ///
    /// Sans cette garde, une carte `.envoi.reprise` laissée par un envoi
    /// interrompu servirait à un autre envoi du même fichier local vers un
    /// chemin différent, et grefferait la queue du fichier au milieu d'un
    /// fichier distant sans rapport. La carte porte donc sa cible et ne vaut
    /// que pour elle.
    fn vise(&self, remote: &str) -> bool {
        self.cible.as_deref() == Some(remote)
    }
}

/// Octets envoyés au moins entre deux points de contrôle d'un envoi.
const POINT_DE_CONTROLE: u64 = 4 * 1024 * 1024;
/// Temps au moins entre deux points de contrôle d'un envoi.
const CADENCE_POINT_DE_CONTROLE: std::time::Duration = std::time::Duration::from_secs(2);

/// Faut-il poser un point de contrôle d'envoi, `octets` envoyés et `ecoule`
/// passé depuis le précédent (ou le départ, `premier`) ?
///
/// Un point de contrôle vide la file d'écritures puis attend le
/// `fsync@openssh.com` du serveur, pendant quoi rien ne part : un tous les
/// 4 Mio coûterait une part notable du débit sur un lien rapide. Cadencé au
/// temps, il garde la promesse de la carte (une coupure ne coûte que quelques
/// secondes) sans freiner. Les 4 Mio restent un plancher : sur un lien lent,
/// pas de `fsync` distant pour quelques kilo-octets. Le PREMIER point tombe
/// toujours à 4 Mio : sans carte, un envoi interrompu ne se relance pas (le
/// distant partiel existe, l'écrasement est refusé), et cette fenêtre ne doit
/// pas s'allonger sur un lien rapide.
fn point_de_controle_du(octets: u64, ecoule: std::time::Duration, premier: bool) -> bool {
    octets >= POINT_DE_CONTROLE && (premier || ecoule >= CADENCE_POINT_DE_CONTROLE)
}

/// Les bandes d'un fichier : `[debut, fin)`, au plus `BANDES_MAX`.
fn bandes(total: u64) -> Vec<(u64, u64)> {
    const BANDES_MAX: u64 = 8;
    let n = (total / (CHUNK as u64)).clamp(1, BANDES_MAX);
    let taille = total.div_ceil(n);
    (0..n)
        .map(|i| (i * taille, ((i + 1) * taille).min(total)))
        .filter(|(d, f)| d < f)
        .collect()
}

/// Les événements qu'une bande rapporte à la tâche qui tient la progression.
enum Bande {
    Octets(u64),
    Finie(u64, u64),
}

impl SftpHandle {
    /// Parcourt un dossier distant, dossiers d'abord, puis fichiers, en
    /// profondeur ; les chemins sont relatifs à `racine`.
    pub async fn parcourir(&self, racine: &str) -> Result<Vec<EntreeDistante>> {
        let mut entrees = Vec::new();
        let mut a_visiter = vec![String::new()];
        while let Some(rel) = a_visiter.pop() {
            let chemin = if rel.is_empty() {
                racine.to_owned()
            } else {
                joindre(racine, &rel)
            };
            for e in self.list(&chemin).await? {
                if e.name == "." || e.name == ".." {
                    continue;
                }
                // Le nom vient du serveur : un « ../x » ou un « a/b » y
                // deviendrait un chemin qui sort du dossier de réception (ou
                // du dossier cible, pour un relais). On s'arrête, plutôt que
                // d'ignorer une entrée d'un serveur qui ment.
                //
                // La règle NTFS (« : », noms réservés…) ne s'applique pas ici :
                // un relais entre deux serveurs n'écrit rien en local. Elle ne
                // vaut que pour le téléchargement, sans arrêter le dossier
                // (`noms_locaux`). La règle d'évasion, elle, reste commune.
                anyhow::ensure!(
                    nom_sans_evasion(&e.name),
                    "Le serveur annonce une entrée au nom interdit sous {chemin} : {:?}",
                    e.name
                );
                // Liens symboliques et fichiers spéciaux : ignorés, comme
                // `scp -r` sans `-L`, symétriquement à `upload_dir_with`.
                // `list` déduit le type d'un `lstat` : un lien a `is_dir` faux,
                // et le traiter en fichier ferait échouer tout le dossier (lien
                // vers un dossier, lien cassé), voire créer un fichier vide.
                if !e.is_dir && !e.is_file {
                    continue;
                }
                anyhow::ensure!(
                    entrees.len() < ENTREES_MAX,
                    "Plus de {ENTREES_MAX} entrées sous {racine} : le parcours s'arrête."
                );
                let rel_e = if rel.is_empty() {
                    e.name.clone()
                } else {
                    format!("{rel}/{}", e.name)
                };
                if e.is_dir {
                    a_visiter.push(rel_e.clone());
                }
                entrees.push(EntreeDistante {
                    chemin: rel_e,
                    dossier: e.is_dir,
                    taille: if e.is_dir { 0 } else { e.size },
                    mtime: e.modified,
                });
            }
        }
        // Les dossiers d'abord, du moins profond au plus profond : chacun
        // existe avant ce qu'il contient.
        entrees.sort_by(|a, b| {
            b.dossier
                .cmp(&a.dossier)
                .then(
                    a.chemin
                        .matches('/')
                        .count()
                        .cmp(&b.chemin.matches('/').count()),
                )
                .then(a.chemin.cmp(&b.chemin))
        });
        Ok(entrees)
    }

    /// Télécharge un dossier distant entier dans `local` (créé), fichier par
    /// fichier, chacun repris s'il l'avait été à moitié. Rend les octets
    /// reçus ; une entrée que le système de fichiers local ne peut pas nommer
    /// est écartée (voir [`download_dir_bilan`](Self::download_dir_bilan)) et
    /// signalée au journal.
    pub async fn download_dir_with(
        &self,
        remote_dir: &str,
        local: &Path,
        annulation: Option<&Annulation>,
        progress: impl FnMut(Avancement),
    ) -> Result<u64> {
        let bilan = self
            .download_dir_bilan(remote_dir, local, annulation, progress)
            .await?;
        if !bilan.ecartes.is_empty() {
            tracing::warn!(
                "{} : {} entrée(s) non téléchargée(s), nom impossible sur ce système : {:?}",
                remote_dir,
                bilan.ecartes.len(),
                bilan.ecartes
            );
        }
        Ok(bilan.octets)
    }

    /// Comme [`download_dir_with`](Self::download_dir_with), avec la liste
    /// des entrées écartées, pour que l'interface la montre.
    pub async fn download_dir_bilan(
        &self,
        remote_dir: &str,
        local: &Path,
        annulation: Option<&Annulation>,
        progress: impl FnMut(Avancement),
    ) -> Result<BilanDossier> {
        // La racine elle-même, que l'écartement des entrées ne voit pas.
        cible_locale_nommable(local, cfg!(windows))?;
        let NomsLocaux {
            gardees: entrees,
            ecartes,
            transcrits,
        } = noms_locaux(self.parcourir(remote_dir).await?, cfg!(windows));
        let total: u64 = entrees.iter().map(|(e, _)| e.taille).sum();
        tokio::fs::create_dir_all(local)
            .await
            .with_context(|| format!("Création de {}", local.display()))?;
        // Les dossiers d'abord, dans l'ordre du parcours (chacun avant ce qu'il
        // contient) ; les fichiers ensuite, plusieurs à la fois.
        for (_, chemin_local) in entrees.iter().filter(|(e, _)| e.dossier) {
            verifier(annulation)?;
            let cible = local.join(chemin_local.replace('/', std::path::MAIN_SEPARATOR_STR));
            tokio::fs::create_dir_all(&cible)
                .await
                .with_context(|| format!("Création de {}", cible.display()))?;
        }
        let fichiers: Vec<(&(EntreeDistante, String), u32)> = entrees
            .iter()
            .filter(|(e, _)| !e.dossier)
            .map(|paire| (paire, places_pour(paire.0.taille)))
            .collect();
        en_vol(
            fichiers,
            total,
            annulation,
            progress,
            move |(e, chemin_local), arret, tx| async move {
                verifier(Some(&arret))?;
                let cible = local.join(chemin_local.replace('/', std::path::MAIN_SEPARATOR_STR));
                let suivi = Rapporteur::nouveau(e.chemin.clone(), tx);
                // La taille et la date viennent du parcours (`READDIR`) : pas
                // de `STAT` de plus par fichier.
                let n = self
                    .download_reprise_connu(
                        &joindre(remote_dir, &e.chemin),
                        &cible,
                        e.taille,
                        e.mtime,
                        Some(&arret),
                        |f, _| suivi.avance(f),
                    )
                    .await
                    .map_err(|err| avec_le_fichier(err, &e.chemin))?;
                suivi.fini(n);
                Ok(n)
            },
        )
        .await
        .map(|octets| BilanDossier {
            octets,
            ecartes,
            transcrits,
        })
    }

    /// Téléverse un dossier local entier sous `remote_dir` (créé), fichier par
    /// fichier, chacun repris s'il l'avait été à moitié.
    pub async fn upload_dir_with(
        &self,
        local: &Path,
        remote_dir: &str,
        annulation: Option<&Annulation>,
        progress: impl FnMut(Avancement),
    ) -> Result<u64> {
        // Parcours local : dossiers d'abord, fichiers ensuite, chemins relatifs.
        let mut dossiers: Vec<PathBuf> = vec![PathBuf::new()];
        let mut fichiers: Vec<(PathBuf, u64)> = Vec::new();
        let mut pile = vec![PathBuf::new()];
        while let Some(rel) = pile.pop() {
            let mut lecture = tokio::fs::read_dir(local.join(&rel))
                .await
                .with_context(|| format!("Lecture de {}", local.join(&rel).display()))?;
            while let Some(e) = lecture.next_entry().await? {
                anyhow::ensure!(
                    dossiers.len() + fichiers.len() < ENTREES_MAX,
                    "Plus de {ENTREES_MAX} entrées sous {} : l'envoi s'arrête.",
                    local.display()
                );
                let m = e.metadata().await?;
                let rel_e = rel.join(e.file_name());
                if m.is_dir() {
                    dossiers.push(rel_e.clone());
                    pile.push(rel_e);
                } else if m.is_file() {
                    fichiers.push((rel_e, m.len()));
                }
                // Liens et fichiers spéciaux : ignorés, comme scp -r sans -L.
            }
        }
        dossiers.sort();
        fichiers.sort();
        let total: u64 = fichiers.iter().map(|(_, t)| *t).sum();
        for d in &dossiers {
            verifier(annulation)?;
            let chemin = joindre(remote_dir, &rel_texte(d));
            // Un dossier déjà présent n'est pas une erreur : on continue dedans.
            if self.sftp.metadata(&chemin).await.is_err() {
                self.mkdir(&chemin).await?;
            }
        }
        // Les dossiers sont créés ci-dessus, dans l'ordre ; les fichiers
        // partent plusieurs à la fois.
        en_vol(
            fichiers.iter().map(|f| (f, places_pour(f.1))).collect(),
            total,
            annulation,
            progress,
            move |(rel, _): &(PathBuf, u64), arret, tx| async move {
                verifier(Some(&arret))?;
                let nom = rel_texte(rel);
                let suivi = Rapporteur::nouveau(nom.clone(), tx);
                let n = self
                    .upload_reprise(
                        &local.join(rel),
                        &joindre(remote_dir, &nom),
                        // Fusion volontaire : un fichier déjà présent est
                        // remplacé, comme une resynchronisation de dossier
                        // l'attend.
                        false,
                        Some(&arret),
                        |f, _| suivi.avance(f),
                    )
                    .await
                    .map_err(|err| avec_le_fichier(err, &nom))?;
                suivi.fini(n);
                Ok(n)
            },
        )
        .await
    }

    /// Téléchargement d'un fichier, annulable et repris là où il s'était
    /// arrêté : les bandes déjà complètes (carte `.part.reprise`) ne sont pas
    /// redemandées, pour peu que le fichier distant ait encore la même taille
    /// et la même date. Un fichier trop petit pour les bandes repart de zéro.
    pub async fn download_reprise(
        &self,
        remote: &str,
        local: &Path,
        annulation: Option<&Annulation>,
        progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        cible_locale_nommable(local, cfg!(windows))?;
        let meta = self.sftp.metadata(remote).await.ok();
        let total = meta
            .as_ref()
            .map_or(0, russh_sftp::protocol::FileAttributes::len);
        let mtime = meta.as_ref().and_then(|m| m.mtime).map(u64::from);
        self.download_reprise_connu(remote, local, total, mtime, annulation, progress)
            .await
    }

    /// [`download_reprise`](Self::download_reprise) sur un fichier dont la
    /// taille et la date sont déjà lues (taille 0 : inconnue), lues dans le
    /// `READDIR` du parcours : pas de `STAT` de plus par fichier.
    async fn download_reprise_connu(
        &self,
        remote: &str,
        local: &Path,
        total: u64,
        mtime: Option<u64>,
        annulation: Option<&Annulation>,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        if total <= (2 * CHUNK) as u64 {
            verifier(annulation)?;
            // La taille lue ci-dessus sert telle quelle.
            return self
                .telecharger_connu(remote, local, total, annulation, progress)
                .await;
        }
        let partiel = chemin_partiel(local);
        let carte = chemin_reprise(&partiel);
        let mut deja = Reprise::lire(&carte)
            .filter(|r| r.vaut_pour(total, mtime) && partiel.exists())
            .unwrap_or_default();
        // Chaque bande est rendue durable avant d'être annoncée (voir
        // `une_bande_annulable`) ; à la reprise, on refuse encore une carte dont
        // le `.part` est plus court que la plus grande bande dite faite (ou dont
        // la métadonnée est illisible) : on repart de zéro, comme pour une carte
        // périmée. Garde partielle : un `.part` de la bonne longueur mais troué
        // n'est pas rattrapé ici (il faudrait un condensé par bande).
        let plus_grande_fin = deja.faites.iter().map(|(_, f)| *f).max().unwrap_or(0);
        let part_assez_long = tokio::fs::metadata(&partiel)
            .await
            .is_ok_and(|m| m.len() >= plus_grande_fin);
        if !part_assez_long {
            deja.faites.clear();
        }
        if deja.faites.is_empty() {
            tokio::fs::File::create(&partiel)
                .await
                .with_context(|| format!("Création local {}", partiel.display()))?;
        }
        let mut reprise = Reprise {
            taille: total,
            mtime,
            faites: deja.faites,
            cible: None,
        };
        let deja_fait: u64 = reprise.faites.iter().map(|(d, f)| f - d).sum();
        progress(deja_fait, total);

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Bande>();
        let mut travaux = Vec::new();
        for (debut, fin) in bandes(total) {
            if reprise.faites.contains(&(debut, fin)) {
                continue;
            }
            travaux.push(self.une_bande_annulable(
                remote,
                &partiel,
                debut,
                fin,
                annulation,
                tx.clone(),
            ));
        }
        drop(tx);
        let annonces = async {
            let mut fait = deja_fait;
            while let Some(ev) = rx.recv().await {
                match ev {
                    Bande::Octets(n) => {
                        fait += n;
                        progress(fait, total);
                    }
                    Bande::Finie(d, f) => {
                        reprise.faites.push((d, f));
                        reprise.ecrire(&carte);
                    }
                }
            }
            fait
        };
        let (issues, fait) = tokio::join!(futures::future::join_all(travaux), annonces);
        for issue in issues {
            issue?;
        }
        anyhow::ensure!(
            fait == total,
            "Transfert incomplet : {fait} octets reçus sur {total} annoncés \
             (le fichier distant a changé pendant le transfert)."
        );
        let _ = tokio::fs::remove_file(&carte).await;
        promouvoir_partiel(&partiel, local).await?;
        Ok(fait)
    }

    /// Une bande, qui s'arrête entre deux blocs si le transfert est annulé et
    /// annonce sa fin pour la carte de reprise.
    async fn une_bande_annulable(
        &self,
        remote: &str,
        partiel: &Path,
        debut: u64,
        fin: u64,
        annulation: Option<&Annulation>,
        tx: tokio::sync::mpsc::UnboundedSender<Bande>,
    ) -> Result<()> {
        use tokio::io::AsyncSeekExt as _;
        let mut distant = self
            .sftp
            .open(remote)
            .await
            .with_context(|| format!("Ouverture distant {remote}"))?;
        distant
            .seek(std::io::SeekFrom::Start(debut))
            .await
            .context("Positionnement distant")?;
        let mut local = tokio::fs::OpenOptions::new()
            .write(true)
            .open(partiel)
            .await
            .with_context(|| format!("Ouverture local {}", partiel.display()))?;
        local
            .seek(std::io::SeekFrom::Start(debut))
            .await
            .context("Positionnement local")?;
        let mut buf = vec![0u8; CHUNK];
        let mut reste = fin - debut;
        while reste > 0 {
            verifier(annulation)?;
            let vise = usize::try_from(reste.min(CHUNK as u64)).unwrap_or(CHUNK);
            let garde = self.avant_lecture(LECTURE_MAX as u64).await;
            let n = distant
                .read(&mut buf[..vise])
                .await
                .context("Lecture distante")?;
            drop(garde);
            if n == 0 {
                break;
            }
            local
                .write_all(&buf[..n])
                .await
                .context("Écriture locale")?;
            reste -= n as u64;
            let _ = tx.send(Bande::Octets(n as u64));
        }
        local.flush().await.context("Vidage local")?;
        if reste == 0 {
            // La carte de reprise est écrite avec un `fsync`, mais `flush`
            // (tokio) n'en fait pas : sans ce `sync_data`, une coupure pourrait
            // laisser la carte promettre une bande absente du disque. On rend
            // donc la bande durable AVANT d'en annoncer la fin ; une erreur d'E/S
            // fait échouer la bande plutôt que de la déclarer faite à tort.
            local.sync_data().await.context("Synchronisation local")?;
            let _ = tx.send(Bande::Finie(debut, fin));
        }
        Ok(())
    }

    /// Où reprendre un envoi (octet `deja`, 0 = départ), et refus d'un
    /// écrasement silencieux.
    ///
    /// `create(remote)` TRONQUE une cible du même nom : un envoi unitaire
    /// refuse donc d'écraser une cible qui existe déjà, SAUF quand c'est la
    /// reprise d'un envoi interrompu vers ce même chemin (carte
    /// `.envoi.reprise` valable, donc `deja > 0`). L'envoi de DOSSIER fusionne
    /// volontairement dans une arborescence déjà là (`refuser_ecrasement =
    /// false`), comme une resynchronisation.
    async fn plan_envoi(
        &self,
        remote: &str,
        carte: &Path,
        total: u64,
        mtime: Option<u64>,
        refuser_ecrasement: bool,
    ) -> Result<u64> {
        // Le `STAT` distant ne sert qu'à valider une carte (le distant porte-t-il
        // encore ces octets ?) et à refuser un écrasement. La carte locale se lit
        // d'abord : sans carte candidate, un envoi de dossier évite cet
        // aller-retour ; le refus d'écrasement d'un envoi unitaire garde le sien.
        let candidate = Reprise::lire(carte)
            .filter(|r| r.vaut_pour(total, mtime) && r.vise(remote))
            .and_then(|r| r.faites.first().map(|(_, fin)| *fin))
            .filter(|fin| *fin > 0 && *fin < total);
        if candidate.is_none() && !refuser_ecrasement {
            return Ok(0);
        }
        let distant = self.sftp.metadata(remote).await.ok();
        let distant_len = distant
            .as_ref()
            .map_or(0, russh_sftp::protocol::FileAttributes::len);
        let deja = candidate.filter(|fin| *fin <= distant_len).unwrap_or(0);
        if refuser_ecrasement && deja == 0 && distant.is_some() {
            // Une carte qui promet plus d'octets que le distant n'en porte encore
            // (fichier réécrit plus court côté serveur) ne vaut plus : la cause est
            // nommée plutôt que de tomber sur le refus générique ci-dessous. Le
            // distant reste intact, l'écraser reste le choix de l'utilisateur.
            if let Some(fin) = candidate {
                anyhow::bail!(
                    "Le fichier distant « {remote} » a raccourci depuis l'envoi \
                     interrompu ({distant_len} octets, la reprise en attendait {fin}) : \
                     reprise impossible, et envoi refusé pour ne pas l'écraser. \
                     Supprimez-le ou renommez-le sur le serveur pour renvoyer le \
                     fichier en entier."
                );
            }
            anyhow::bail!(
                "Le fichier distant « {remote} » existe déjà : envoi refusé pour ne pas l'écraser."
            );
        }
        Ok(deja)
    }

    /// Téléversement d'un fichier, annulable, repris là où il s'était arrêté.
    ///
    /// Un seul descripteur, **pas** de bandes : `File` de russh-sftp tient
    /// déjà `ECRITURES_EN_VOL` écritures en vol : des descripteurs
    /// supplémentaires n'apporteraient qu'un gain marginal.
    ///
    /// La reprise : une carte `<local>.envoi.reprise` note, à chaque point de
    /// contrôle (voir `point_de_controle_du`, après un vidage), ce qui est
    /// sûrement écrit chez le distant, avec la taille et la date du
    /// fichier local. Relancer le même envoi repart de là, si le fichier n'a
    /// pas changé et si le distant porte encore au moins ces octets.
    pub async fn upload_reprise(
        &self,
        local: &Path,
        remote: &str,
        refuser_ecrasement: bool,
        annulation: Option<&Annulation>,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        use russh_sftp::protocol::OpenFlags;
        use tokio::io::AsyncSeekExt as _;

        let meta = tokio::fs::metadata(local)
            .await
            .with_context(|| format!("Lecture de {}", local.display()))?;
        let total = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        let mut carte = local.as_os_str().to_owned();
        carte.push(".envoi.reprise");
        let carte = PathBuf::from(carte);
        // Reprise éventuelle et refus d'un écrasement silencieux (voir
        // `plan_envoi`) : `deja` est l'octet où l'envoi doit reprendre.
        let deja = self
            .plan_envoi(remote, &carte, total, mtime, refuser_ecrasement)
            .await?;
        if total <= (2 * CHUNK) as u64 {
            verifier(annulation)?;
            return self.upload_with(local, remote, progress).await;
        }

        let mut source = tokio::fs::File::open(local)
            .await
            .with_context(|| format!("Ouverture local {}", local.display()))?;
        let mut distant = if deja > 0 {
            // On reprend : le fichier distant existe et porte déjà `deja` octets.
            let mut f = self
                .sftp
                .open_with_flags(remote, OpenFlags::WRITE)
                .await
                .with_context(|| format!("Ouverture distant {remote}"))?;
            source
                .seek(std::io::SeekFrom::Start(deja))
                .await
                .context("Positionnement local")?;
            f.seek(std::io::SeekFrom::Start(deja))
                .await
                .context("Positionnement distant")?;
            f
        } else {
            self.sftp
                .create(remote)
                .await
                .with_context(|| format!("Création distant {remote}"))?
        };
        let mut reprise = Reprise {
            taille: total,
            mtime,
            faites: vec![(0, deja)],
            cible: Some(remote.to_string()),
        };
        let mut fait = deja;
        let mut dernier_point = deja;
        let mut dernier_instant = std::time::Instant::now();
        progress(fait, total);
        let mut buf = vec![0u8; CHUNK];
        let envoi = async {
            loop {
                verifier(annulation)?;
                let n = source.read(&mut buf).await.context("Lecture locale")?;
                if n == 0 {
                    break;
                }
                distant
                    .write_all(&buf[..n])
                    .await
                    .context("Écriture distante")?;
                fait += n as u64;
                progress(fait, total.max(fait));
                if point_de_controle_du(
                    fait - dernier_point,
                    dernier_instant.elapsed(),
                    dernier_point == deja,
                ) {
                    // Vidé, donc sûrement chez le distant : la carte peut le dire.
                    distant.flush().await.context("Vidage distant")?;
                    dernier_point = fait;
                    dernier_instant = std::time::Instant::now();
                    reprise.faites = vec![(0, fait)];
                    reprise.ecrire(&carte);
                }
            }
            distant.shutdown().await.context("Fermeture distante")?;
            anyhow::Ok(())
        }
        .await;
        if let Err(e) = envoi {
            // Ce qui a été vidé est acquis ; on l'inscrit pour la reprise. Une
            // annulation vide d'abord : tout ce qui est parti compte.
            if e.to_string().contains(ANNULE) && distant.flush().await.is_ok() {
                reprise.faites = vec![(0, fait)];
                reprise.ecrire(&carte);
            }
            return Err(e);
        }
        // Seul un fichier plus court que prévu est incomplet : un fichier qui
        // a GROSSI pendant l'envoi (journal vivant) est parti en entier. Même
        // règle qu'`upload_with` et le téléchargement.
        anyhow::ensure!(
            fait >= total,
            "Envoi incomplet : {fait} octets envoyés sur {total} (le fichier local a changé pendant l'envoi)."
        );
        let _ = tokio::fs::remove_file(&carte).await;
        Ok(fait)
    }

    /// Ce qu'il faut vérifier avant qu'un seul octet ne parte en relais, et le
    /// partiel qui recevra la copie chez la cible (avec la taille de la source).
    async fn preparer_relais(
        &self,
        remote: &str,
        cible: &SftpHandle,
        remote_cible: &str,
        refuser_ecrasement: bool,
    ) -> Result<(u64, String)> {
        // On lit d'abord les attributs (erreur propagée : un lien cassé ne doit
        // pas donner `total = 0` et une cible vide annoncée réussie), puis on
        // s'assure que la source S'OUVRE, sans rien créer chez la cible : une
        // source lisible par `stat` mais pas par `open` tronquerait sinon une
        // cible existante avant d'échouer.
        let total = self
            .sftp
            .metadata(remote)
            .await
            .with_context(|| format!("Lecture des attributs de {remote}"))?
            .len();
        {
            let sonde = self
                .sftp
                .open(remote)
                .await
                .with_context(|| format!("Ouverture distant {remote}"))?;
            drop(sonde); // les bandes rouvrent leur propre descripteur
        }
        let partiel = format!("{remote_cible}.part");
        // `create(remote_cible)` TRONQUE un fichier du même nom chez la cible :
        // une copie unitaire refuse d'écraser une cible qui existe déjà ; la
        // copie de DOSSIER fusionne (`refuser_ecrasement = false`), comme
        // l'envoi.
        if refuser_ecrasement && cible.sftp.metadata(remote_cible).await.is_ok() {
            anyhow::bail!(
                "Le fichier « {remote_cible} » existe déjà chez la cible : copie refusée pour ne pas l'écraser."
            );
        }
        // Le même garde-fou couvre le partiel : le `create` ci-dessous le
        // TRONQUE, et un `.part` laissé par une promotion ratée porte les seuls
        // octets complets. Une copie qui promet de ne rien écraser ne peut pas
        // l'effacer au passage.
        if refuser_ecrasement && cible.sftp.metadata(&partiel).await.is_ok() {
            anyhow::bail!(
                "Une copie interrompue de « {remote_cible} » attend encore chez la cible, dans « {partiel} » : copie refusée pour ne pas l'écraser."
            );
        }
        // On écrit dans un partiel qu'on ne promeut qu'une fois tous les octets
        // arrivés : créer la cible d'emblée la tronquerait, et un relais
        // interrompu laisserait à sa place un fragment troué (les bandes
        // écrivent à des décalages disjoints), sans carte de reprise pour le
        // rattraper.
        cible
            .sftp
            .create(&partiel)
            .await
            .with_context(|| format!("Création distant {partiel}"))?
            .shutdown()
            .await
            .context("Fermeture distante")?;
        Ok((total, partiel))
    }

    /// Promeut un partiel distant sur son nom définitif, chez le serveur qui le
    /// porte. `SSH_FXP_RENAME` refuse une cible existante sur la plupart des
    /// serveurs (OpenSSH), là où un `rename` POSIX remplace sans broncher : on
    /// tente donc d'abord le renommage (atomique quand le serveur le veut
    /// bien, sans le moindre instant où le fichier manque) et l'on n'écarte
    /// celui en place qu'après son refus. Si le renommage échoue quand même,
    /// on dit où sont les octets plutôt que de les jeter : ils sont complets
    /// dans le partiel.
    async fn promouvoir_distant(&self, partiel: &str, cible: &str) -> Result<()> {
        if self.sftp.metadata(cible).await.is_ok() {
            if self.sftp.rename(partiel, cible).await.is_ok() {
                return Ok(());
            }
            self.sftp.remove_file(cible).await.with_context(|| {
                format!("Remplacement de {cible} (la copie complète est dans {partiel})")
            })?;
        }
        self.sftp.rename(partiel, cible).await.with_context(|| {
            format!("Renommage vers {cible} (la copie complète est dans {partiel})")
        })
    }

    /// Copie un fichier de ce serveur vers un autre, sans rien écrire en
    /// local : les octets ne font que traverser, par bandes, chaque bande
    /// avec son descripteur de lecture ici et son descripteur d'écriture
    /// là-bas.
    ///
    /// Comme le téléchargement, la copie passe par un `.part` chez la cible :
    /// interrompue, elle ne laisse rien, et le fichier qu'elle remplace reste
    /// entier jusqu'au dernier octet reçu.
    pub async fn relayer_vers(
        &self,
        remote: &str,
        cible: &SftpHandle,
        remote_cible: &str,
        refuser_ecrasement: bool,
        annulation: Option<&Annulation>,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        use russh_sftp::protocol::OpenFlags;
        use tokio::io::AsyncSeekExt as _;
        let (total, partiel) = self
            .preparer_relais(remote, cible, remote_cible, refuser_ecrasement)
            .await?;
        if total == 0 {
            cible.promouvoir_distant(&partiel, remote_cible).await?;
            return Ok(0);
        }
        let partiel_ref: &str = &partiel;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
        let travaux: Vec<_> = bandes(total)
            .into_iter()
            .map(|(debut, fin)| {
                let tx = tx.clone();
                async move {
                    let mut source = self
                        .sftp
                        .open(remote)
                        .await
                        .with_context(|| format!("Ouverture distant {remote}"))?;
                    source
                        .seek(std::io::SeekFrom::Start(debut))
                        .await
                        .context("Positionnement source")?;
                    let mut dest = cible
                        .sftp
                        .open_with_flags(partiel_ref, OpenFlags::WRITE)
                        .await
                        .with_context(|| format!("Ouverture distant {partiel_ref}"))?;
                    dest.seek(std::io::SeekFrom::Start(debut))
                        .await
                        .context("Positionnement cible")?;
                    let mut buf = vec![0u8; CHUNK];
                    let mut reste = fin - debut;
                    while reste > 0 {
                        verifier(annulation)?;
                        let vise = usize::try_from(reste.min(CHUNK as u64)).unwrap_or(CHUNK);
                        let garde = self.avant_lecture(LECTURE_MAX as u64).await;
                        let n = source
                            .read(&mut buf[..vise])
                            .await
                            .context("Lecture source")?;
                        drop(garde);
                        if n == 0 {
                            break;
                        }
                        dest.write_all(&buf[..n]).await.context("Écriture cible")?;
                        reste -= n as u64;
                        let _ = tx.send(n as u64);
                    }
                    dest.shutdown().await.context("Fermeture cible")?;
                    anyhow::Ok(())
                }
            })
            .collect();
        drop(tx);
        let annonces = async {
            let mut fait = 0u64;
            while let Some(n) = rx.recv().await {
                fait += n;
                progress(fait, total);
            }
            fait
        };
        let (issues, fait) = tokio::join!(futures::future::join_all(travaux), annonces);
        let souci = issues.into_iter().find_map(Result::err).or_else(|| {
            (fait != total).then(|| {
                anyhow!(
                    "Copie incomplète : {fait} octets sur {total} (le fichier source a changé pendant la copie)."
                )
            })
        });
        if let Some(e) = souci {
            // Rien ne doit rester qui puisse se faire passer pour une copie
            // complète, ni encombrer la cible : le partiel s'en va avec l'échec.
            let _ = cible.sftp.remove_file(&partiel).await;
            return Err(e);
        }
        cible.promouvoir_distant(&partiel, remote_cible).await?;
        Ok(fait)
    }

    /// Copie un dossier entier de ce serveur vers un autre, sans passer par le
    /// disque local.
    pub async fn relayer_dir_vers(
        &self,
        remote_dir: &str,
        cible: &SftpHandle,
        remote_cible: &str,
        annulation: Option<&Annulation>,
        progress: impl FnMut(Avancement),
    ) -> Result<u64> {
        let entrees = self.parcourir(remote_dir).await?;
        let total: u64 = entrees.iter().map(|e| e.taille).sum();
        if cible.sftp.metadata(remote_cible).await.is_err() {
            cible.mkdir(remote_cible).await?;
        }
        // Les dossiers d'abord, dans l'ordre ; les fichiers ensuite, plusieurs
        // à la fois.
        for e in entrees.iter().filter(|e| e.dossier) {
            verifier(annulation)?;
            let chez_cible = joindre(remote_cible, &e.chemin);
            if cible.sftp.metadata(&chez_cible).await.is_err() {
                cible.mkdir(&chez_cible).await?;
            }
        }
        let fichiers: Vec<(&EntreeDistante, u32)> = entrees
            .iter()
            .filter(|e| !e.dossier)
            .map(|e| (e, places_pour(e.taille)))
            .collect();
        en_vol(
            fichiers,
            total,
            annulation,
            progress,
            move |e, arret, tx| async move {
                verifier(Some(&arret))?;
                let suivi = Rapporteur::nouveau(e.chemin.clone(), tx);
                let n = self
                    .relayer_vers(
                        &joindre(remote_dir, &e.chemin),
                        cible,
                        &joindre(remote_cible, &e.chemin),
                        // Fusion volontaire dans l'arborescence cible déjà là ;
                        // le fichier correspondant déjà présent n'est remplacé
                        // qu'une fois sa relève complète (partiel promu),
                        // jamais avant.
                        false,
                        Some(&arret),
                        |f, _| suivi.avance(f),
                    )
                    .await
                    .map_err(|err| avec_le_fichier(err, &e.chemin))?;
                suivi.fini(n);
                Ok(n)
            },
        )
        .await
    }
}

/// Ce qu'un téléchargement de dossier a fait.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BilanDossier {
    /// Octets reçus.
    pub octets: u64,
    /// Entrées écartées (chemins relatifs à la racine), parce que le disque
    /// local ne peut pas les nommer ; ce qu'elles contiennent l'est aussi.
    pub ecartes: Vec<String>,
    /// Noms transcrits pour le disque local : chemin distant, puis chemin
    /// local, relatifs à la racine.
    pub transcrits: Vec<(String, String)>,
}

/// Ce qu'un parcours devient sur le disque local : les entrées gardées,
/// chacune avec son chemin local, celles qu'on écarte, et les noms transcrits.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct NomsLocaux {
    pub gardees: Vec<(EntreeDistante, String)>,
    pub ecartes: Vec<String>,
    pub transcrits: Vec<(String, String)>,
}

/// Donne à chaque entrée d'un parcours un chemin que le disque local peut
/// créer (`windows` : la règle NTFS s'applique).
///
/// Les noms à deux-points sont courants sous Linux (messages d'un Maildir
/// `1700000000.M1P2.hote:2,S`, horodatages ISO `sauvegarde-10:00.tar`) : ils
/// sont transcrits comme le fait `WinSCP` ([`transcrire_pour_windows`] :
/// `10:00` devient `10%3A00`) et listés dans le bilan. Une transcription qui
/// tomberait sur le nom d'une autre entrée du parcours (casse ignorée, comme
/// NTFS) est écartée, donc rien n'écrase rien ; un nom sans transcription sûre
/// l'est aussi. Une entrée écartée est rendue une fois, sans le contenu d'un
/// dossier écarté, qui part avec lui. La règle d'évasion de dossier (`..`,
/// `/`, `\`, NUL) n'est pas ici : elle arrête toujours le parcours, partout.
pub(crate) fn noms_locaux(entrees: Vec<EntreeDistante>, windows: bool) -> NomsLocaux {
    // Premier passage : le chemin local de chaque entrée, s'il en a un.
    let candidats: Vec<Option<String>> = entrees
        .iter()
        .map(|e| {
            e.chemin
                .split('/')
                .map(|nom| {
                    if windows {
                        transcrire_pour_windows(nom)
                    } else {
                        Some(nom.to_owned())
                    }
                })
                .collect::<Option<Vec<_>>>()
                .map(|parties| parties.join("/"))
        })
        .collect();
    // Chaque chemin local, tel que le disque le compare : sous Windows, NTFS
    // passe chaque caractère en majuscule (sa table `$UpCase`), si bien que
    // `ς` et `σ`, ou `README` et `readme`, désignent le même fichier ; deux
    // entrées qui y tombent ensemble se marcheraient dessus. Une seule
    // l'obtient : la première qui porte son nom tel quel, à défaut la première
    // transcrite ; les autres sont écartées. Un parcours peut compter cent
    // mille entrées (un Maildir) : pas de recherche quadratique.
    let cle = |c: &str| if windows { cle_ntfs(c) } else { c.to_owned() };
    let mut elus: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, (e, c)) in entrees.iter().zip(&candidats).enumerate() {
        let Some(c) = c else { continue };
        let tel_quel = *c == e.chemin;
        elus.entry(cle(c))
            .and_modify(|elu| {
                let elu_tel_quel =
                    candidats[*elu].as_deref() == Some(entrees[*elu].chemin.as_str());
                if tel_quel && !elu_tel_quel {
                    *elu = i;
                }
            })
            .or_insert(i);
    }
    let mut sortie = NomsLocaux::default();
    let mut ecartes_vus = std::collections::HashSet::new();
    for (i, (e, candidat)) in entrees.into_iter().zip(candidats).enumerate() {
        // Sous un dossier déjà écarté : part avec lui, sans être redit.
        if ancetres(&e.chemin).any(|a| ecartes_vus.contains(a)) {
            continue;
        }
        let local = match candidat {
            Some(local) if elus[&cle(&local)] == i => local,
            // Pas de transcription sûre, ou un autre a déjà ce nom.
            _ => {
                ecartes_vus.insert(e.chemin.clone());
                sortie.ecartes.push(e.chemin);
                continue;
            }
        };
        let nom_distant = e.chemin.rsplit('/').next().unwrap_or_default();
        let nom_local = local.rsplit('/').next().unwrap_or_default();
        if nom_distant != nom_local {
            sortie.transcrits.push((e.chemin.clone(), local.clone()));
        }
        sortie.gardees.push((e, local));
    }
    sortie
}

/// Un chemin tel que NTFS le compare : chaque caractère passé en majuscule,
/// sauf ceux dont la majuscule tient en plusieurs caractères (`ß`), que NTFS
/// laisse tels quels.
fn cle_ntfs(chemin: &str) -> String {
    chemin
        .chars()
        .map(|c| {
            let mut haut = c.to_uppercase();
            match (haut.next(), haut.next()) {
                (Some(h), None) => h,
                _ => c,
            }
        })
        .collect()
}

/// Les préfixes stricts d'un chemin relatif : `a/b/c` donne `a`, puis `a/b`.
fn ancetres(chemin: &str) -> impl Iterator<Item = &str> {
    chemin.match_indices('/').map(move |(i, _)| &chemin[..i])
}

/// Le nom qu'un fichier distant prend sur un disque Windows : lui-même s'il
/// s'y crée tel quel, sinon sa transcription à la manière de `WinSCP`, ou
/// `None` s'il n'en a pas de sûre.
///
/// Chaque caractère que NTFS refuse (`< > : " | ? *`, contrôle) devient `%XX`
/// (octets UTF-8 en hexadécimal majuscule), comme le point ou l'espace final
/// qu'il retirerait, et la première lettre d'un nom de périphérique (`CON`
/// devient `%43ON`). Dans un nom transcrit, le `%` lui-même devient `%25` : la
/// transcription se relit sans ambiguïté. Un nom qui se crée déjà tel quel
/// n'est jamais touché, `%` compris. Le résultat repasse par les deux gardes
/// (évasion et NTFS) : un `C:x` devient `C%3Ax` et reste dans son dossier.
#[must_use]
pub fn transcrire_pour_windows(nom: &str) -> Option<String> {
    use std::fmt::Write as _;
    if !nom_sans_evasion(nom) {
        return None;
    }
    if nom_representable_localement(nom, true) {
        return Some(nom.to_owned());
    }
    let reserve = nom_reserve_windows(nom);
    let total = nom.chars().count();
    let mut sortie = String::with_capacity(nom.len() + 8);
    for (i, c) in nom.chars().enumerate() {
        let coder = matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '%')
            || u32::from(c) < 0x20
            || (i + 1 == total && matches!(c, '.' | ' '))
            || (i == 0 && reserve);
        if coder {
            let mut octets = [0u8; 4];
            for o in c.encode_utf8(&mut octets).bytes() {
                let _ = write!(sortie, "%{o:02X}");
            }
        } else {
            sortie.push(c);
        }
    }
    // Chaque caractère codé triple : un nom de plus de 255 unités UTF-16 est
    // écarté plutôt que de faire échouer tout le dossier.
    (sortie.encode_utf16().count() <= 255
        && nom_sans_evasion(&sortie)
        && nom_representable_localement(&sortie, true))
    .then_some(sortie)
}

/// Le nom local d'un fichier ou d'un dossier téléchargé à la racine d'un
/// transfert : le nom distant, transcrit sous Windows s'il le faut, vérifié
/// AVANT d'être joint au dossier local.
///
/// # Errors
/// Si le nom sort du dossier, ou s'il n'a pas de transcription sûre.
pub fn nom_local_telechargeable(nom: &str, windows: bool) -> Result<String> {
    let local = if windows {
        transcrire_pour_windows(nom)
    } else {
        Some(nom.to_owned())
    };
    let Some(local) = local else {
        return nom_distant_telechargeable(nom, windows).map(|()| nom.to_owned());
    };
    nom_distant_telechargeable(&local, windows)?;
    Ok(local)
}
/// Un nom qu'on peut créer tel quel sur le disque local. Sous Windows
/// (`windows`), NTFS refuse `< > : " | ? *` et les caractères de contrôle,
/// retire un point ou une espace final (et retombe sur un autre nom), et lit
/// CON, NUL, COM1… comme des périphériques. Pure, la plateforme en paramètre :
/// la règle se teste partout.
pub(crate) fn nom_representable_localement(nom: &str, windows: bool) -> bool {
    !windows
        || !(piege_ntfs(nom)
            || nom.contains(['<', '>', '"', '|', '?', '*'])
            || nom.chars().any(|c| u32::from(c) < 0x20))
}

/// Refuse la cible locale d'un fichier unique dont le nom ne se crée pas tel
/// quel sur le disque local (`windows` : la règle NTFS s'applique).
///
/// L'interface nomme la cible d'après le nom distant : sous Windows, `cur:x`
/// (Maildir) s'écrirait dans le flux de données alternatif `x` d'un fichier
/// `cur`, invisible de l'explorateur, et `CON` dans le périphérique console.
/// Même règle que le dossier (`nom_representable_localement`), mais ici il n'y
/// a rien d'autre à faire arriver : on refuse et on dit pourquoi.
pub(crate) fn cible_locale_nommable(local: &Path, windows: bool) -> Result<()> {
    // Un chemin relatif ici est le signe d'une jointure détournée (sous
    // Windows, `dossier.join("C:x")` rend `C:x`, relatif au lecteur) ; jamais
    // une cible légitime.
    anyhow::ensure!(
        local.is_absolute(),
        "Cible de téléchargement inattendue ({}) : un chemin absolu est exigé, rien \
         n'est écrit.",
        local.display()
    );
    let Some(nom) = local.file_name().and_then(|n| n.to_str()) else {
        return Ok(());
    };
    if !nom_representable_localement(nom, windows) {
        anyhow::bail!(
            "Le nom « {nom} » ne peut pas être créé tel quel sous Windows (caractère \
             interdit, nom réservé ou point final) : téléchargement refusé, rien \
             n'est écrit. Renommez le fichier sur le serveur pour le récupérer."
        );
    }
    Ok(())
}

/// Le nom distant d'un fichier ou d'un dossier qu'on télécharge à la racine
/// d'un transfert, vérifié AVANT d'être joint au dossier local.
///
/// Sous Windows, joindre `C:evil.dll` au dossier de téléchargement remplace
/// tout le chemin (préfixe de lecteur), et vérifier le seul dernier composant
/// de la cible (`evil.dll`) le laisserait sortir du dossier. Règle d'évasion
/// (`nom_sans_evasion`) partout, règle NTFS sous `windows`.
///
/// # Errors
/// Si le nom sort du dossier ou ne peut pas être créé tel quel.
pub fn nom_distant_telechargeable(nom: &str, windows: bool) -> Result<()> {
    if !nom_sans_evasion(nom) || !nom_representable_localement(nom, windows) {
        anyhow::bail!(
            "Le nom distant « {nom} » ne peut pas être créé tel quel dans le dossier \
             de téléchargement (séparateur, lecteur, caractère interdit sous Windows \
             ou nom réservé) : téléchargement refusé, rien n'est écrit."
        );
    }
    Ok(())
}

/// Les pièges NTFS d'un nom que le reste du chemin ne voit pas : flux de
/// données alternatif (« : »), point ou espace final retiré, nom réservé.
fn piege_ntfs(nom: &str) -> bool {
    nom.contains(':') || nom.ends_with('.') || nom.ends_with(' ') || nom_reserve_windows(nom)
}

/// Un nom qui ne fait pas sortir du dossier où on le recopie : un seul
/// composant, sans séparateur ni octet nul, ni `.` ni `..`. Commun à toutes les
/// plateformes et à tous les transferts (voir `parcourir`).
pub(crate) fn nom_sans_evasion(nom: &str) -> bool {
    !nom.is_empty() && nom != "." && nom != ".." && !nom.contains(['/', '\\', '\0'])
}

/// Un nom d'entrée qu'on accepte de recopier tel quel sous un dossier, et
/// plus largement un nom de fichier qu'on accepte de créer : un seul
/// composant, sans séparateur ni octet nul, ni `.` ni `..`. Un serveur SFTP
/// peut annoncer n'importe quoi et un nom de clé vient de l'utilisateur ;
/// c'est ici que ça s'arrête.
///
/// Sous Windows on écarte en plus les pièges NTFS que le reste du chemin ne
/// voit pas : « cle:pro » désigne le flux de données alternatif « pro » du
/// fichier « cle », invisible du panneau. Les noms réservés (CON, NUL,
/// COM1…) désignent un périphérique et non un fichier, et un point ou une
/// espace final est retiré par le système, ce qui fait retomber sur un autre
/// nom.
pub(crate) fn nom_d_entree_sur(nom: &str) -> bool {
    nom_sans_evasion(nom) && !(cfg!(windows) && piege_ntfs(nom))
}

/// Vrai si `nom` est un nom de périphérique réservé par Windows (CON, PRN,
/// AUX, NUL, COM1-9, LPT1-9), quelle que soit la casse et même suivi d'une
/// extension : `com1.txt` désigne toujours le port série, pas un fichier.
/// Le calcul ne dépend pas du système hôte, ce qui rend la règle testable
/// partout ; l'appel n'est fait que sous Windows.
pub(crate) fn nom_reserve_windows(nom: &str) -> bool {
    // Le radical est la partie avant le premier point (con.txt -> con), puis
    // débarrassée des espaces finaux, que Windows retire aussi.
    let radical = nom.split('.').next().unwrap_or(nom).trim_end_matches(' ');
    let haut = radical.to_ascii_uppercase();
    // COM0 à COM9 et LPT0 à LPT9, plus les chiffres en exposant ¹ ² ³ que
    // Windows lit aussi comme des chiffres.
    let numero = haut
        .strip_prefix("COM")
        .or_else(|| haut.strip_prefix("LPT"));
    // CONIN$ et CONOUT$ : la console, pour l'API Win32.
    matches!(
        haut.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || numero.is_some_and(|n| {
        matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
            || matches!(n, "\u{b9}" | "\u{b2}" | "\u{b3}")
    })
}

/// Concatène un dossier distant et un chemin relatif (séparateur `/`).
fn joindre(dir: &str, rel: &str) -> String {
    if dir.is_empty() || dir == "." {
        rel.to_owned()
    } else if dir.ends_with('/') {
        format!("{dir}{rel}")
    } else {
        format!("{dir}/{rel}")
    }
}

/// Un chemin relatif local en texte à séparateurs `/`, tel que le distant le veut.
fn rel_texte(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Résolveur de chemin de téléchargement local par défaut.
///
/// Le repli passe par `repertoire_personnel()`, le point d'entrée unique du
/// crate, et non par `dirs::home_dir()` : sous `AVASH_HOME` (les tests, ou une
/// installation qui isole sa configuration), tout reste sous ce toit.
/// `dirs::download_dir()` ignore la variable et, sous Windows, rendrait le
/// dossier Téléchargements de l'utilisateur, hors du bac à sable des tests. Le
/// sous-dossier des téléchargements y est pris s'il existe, le foyer sinon.
#[must_use]
pub fn default_local_dir() -> PathBuf {
    if std::env::var_os("AVASH_HOME").is_some_and(|v| !v.is_empty()) {
        if let Some(foyer) = crate::repertoire_personnel() {
            return ["Téléchargements", "Downloads"]
                .iter()
                .map(|n| foyer.join(n))
                .find(|d| d.is_dir())
                .unwrap_or(foyer);
        }
    }
    dirs::download_dir()
        .or_else(crate::repertoire_personnel)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests_bandes {
    use super::{bandes, joindre, point_de_controle_du, rel_texte, Reprise, CHUNK};

    /// Passé le premier point de contrôle d'envoi (toujours à 4 Mio), il faut
    /// deux secondes ET 4 Mio depuis le précédent : ni un lien rapide freiné
    /// par un `fsync` distant à chaque fraction de seconde, ni un lien lent qui
    /// en paierait un pour quelques octets.
    #[test]
    fn le_point_de_controle_suit_le_temps_et_non_les_octets() {
        use std::time::Duration;
        const MIO: u64 = 1024 * 1024;
        let deux_s = Duration::from_secs(2);
        assert!(point_de_controle_du(4 * MIO, deux_s, false));
        assert!(point_de_controle_du(
            400 * MIO,
            Duration::from_secs(5),
            false
        ));
        assert!(
            !point_de_controle_du(400 * MIO, Duration::from_millis(1999), false),
            "un lien rapide ne vide pas sa file à chaque fraction de seconde"
        );
        assert!(
            !point_de_controle_du(4 * MIO - 1, Duration::from_secs(60), false),
            "un lien lent ne paie pas un fsync distant pour quelques octets"
        );
        assert!(
            point_de_controle_du(4 * MIO, Duration::ZERO, true),
            "le premier point tombe à 4 Mio, sans attendre"
        );
        assert!(!point_de_controle_du(4 * MIO - 1, Duration::ZERO, true));
    }

    /// Une carte de reprise qui ne s'écrit pas (répertoire devenu fichier,
    /// disque plein) est nommée au journal.
    #[test]
    fn une_carte_de_reprise_non_ecrite_est_signalee_au_journal() {
        let dir = std::env::temp_dir().join(format!("avash-carte-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fichier"), b"x").unwrap();
        // Le parent de la carte est un fichier : impossible d'y écrire.
        let carte = dir.join("fichier").join("x.part.reprise");
        let ((), journal) =
            crate::testutil::avertissements_pendant(|| Reprise::default().ecrire(&carte));
        assert!(
            journal.iter().any(|l| l.contains("x.part.reprise")),
            "le journal nomme la carte : {journal:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Les bandes couvrent exactement le fichier, sans trou ni recouvrement,
    /// et il n'y en a jamais plus de huit.
    #[test]
    fn les_bandes_couvrent_le_fichier_sans_trou() {
        for total in [
            1u64,
            CHUNK as u64,
            3 * CHUNK as u64 + 17,
            100 * CHUNK as u64,
        ] {
            let b = bandes(total);
            assert!(!b.is_empty() && b.len() <= 8, "{total} : {b:?}");
            assert_eq!(b[0].0, 0);
            assert_eq!(b.last().unwrap().1, total);
            for w in b.windows(2) {
                assert_eq!(w[0].1, w[1].0, "trou ou recouvrement : {w:?}");
            }
        }
        assert_eq!(bandes(0), [] as [(u64, u64); 0]);
    }

    /// Une carte ne vaut que pour le même fichier : même taille, même date.
    #[test]
    fn une_carte_ne_vaut_que_pour_le_meme_fichier() {
        let r = Reprise {
            taille: 10,
            mtime: Some(5),
            faites: vec![(0, 5)],
            cible: None,
        };
        assert!(r.vaut_pour(10, Some(5)));
        assert!(!r.vaut_pour(11, Some(5)));
        assert!(!r.vaut_pour(10, Some(6)));
        assert!(!r.vaut_pour(10, None));
    }

    /// Une carte d'envoi ne vaut que pour la cible distante qu'elle porte :
    /// une carte laissée par un envoi interrompu vers `/a/backup.sql` ne doit
    /// pas servir à un envoi vers `/b/backup.sql`, sous peine de greffer la
    /// queue du fichier au milieu d'un fichier distant sans rapport.
    #[test]
    fn une_carte_d_envoi_ne_vaut_que_pour_la_meme_cible_distante() {
        let r = Reprise {
            taille: 10,
            mtime: Some(5),
            faites: vec![(0, 4)],
            cible: Some("/a/backup.sql".into()),
        };
        assert!(r.vise("/a/backup.sql"));
        assert!(!r.vise("/b/backup.sql"), "chemin distant différent");
        // Une vieille carte sans cible enregistrée ne vaut pour aucun envoi :
        // mieux vaut repartir de zéro que se greffer sur un fichier inconnu.
        let ancienne = Reprise {
            cible: None,
            ..r.clone()
        };
        assert!(!ancienne.vise("/a/backup.sql"));
    }

    /// Un serveur hostile qui nomme une entrée « ../évasion » ferait écrire
    /// hors du dossier local.
    #[test]
    fn un_nom_d_entree_qui_sort_du_dossier_est_refuse() {
        use super::nom_d_entree_sur;
        assert!(nom_d_entree_sur("rapport.md"));
        assert!(nom_d_entree_sur("..rapport"));
        assert!(!nom_d_entree_sur(".."));
        assert!(!nom_d_entree_sur("."));
        assert!(!nom_d_entree_sur(""));
        assert!(!nom_d_entree_sur("../evasion"));
        assert!(!nom_d_entree_sur("a/b"));
        assert!(!nom_d_entree_sur("a\\b"));
        assert!(!nom_d_entree_sur("nul\0"));
    }

    /// La règle d'évasion vaut partout et pour tout transfert ; la règle NTFS
    /// ne vaut que pour un disque Windows, sans arrêter le dossier.
    #[test]
    fn un_nom_a_deux_points_n_est_ecarte_que_du_disque_windows() {
        use super::{nom_representable_localement, nom_sans_evasion};
        for nom in [
            "1700000000.M1P2.hote:2,S",
            "sauvegarde-10:00.tar",
            "CON",
            "a?b",
            "fin.",
        ] {
            assert!(nom_sans_evasion(nom), "{nom} ne sort pas du dossier");
            assert!(nom_representable_localement(nom, false), "{nom} sous Linux");
            assert!(
                !nom_representable_localement(nom, true),
                "{nom} sous Windows"
            );
        }
        assert!(nom_representable_localement("rapport.md", true));
        assert!(!nom_sans_evasion(".."));
        assert!(!nom_sans_evasion("a\\b"));
    }

    /// Le téléchargement d'un fichier unique applique la même garde que celui
    /// d'un dossier (`nom_representable_localement`) : sous Windows, `cur:x`
    /// (Maildir) s'écrirait dans un flux de données alternatif invisible, et
    /// `CON` dans le périphérique console. La cible est refusée, avec un
    /// message qui dit pourquoi.
    #[test]
    fn un_fichier_unique_au_nom_impossible_sous_windows_est_refuse() {
        use super::cible_locale_nommable;
        let dossier = std::env::temp_dir().join("telechargements");
        for nom in ["cur:x", "CON", "nul.txt", "a?b", "fin."] {
            let e = cible_locale_nommable(&dossier.join(nom), true)
                .expect_err(nom)
                .to_string();
            assert!(e.contains(nom) && e.contains("Windows"), "{nom} : {e}");
            cible_locale_nommable(&dossier.join(nom), false)
                .unwrap_or_else(|e| panic!("{nom} hors Windows : {e}"));
        }
        cible_locale_nommable(&dossier.join("rapport.md"), true).unwrap();
    }

    /// Sous Windows, un nom distant `C:evil.dll` joint au dossier de
    /// téléchargement remplace tout le chemin (préfixe de lecteur). Le nom
    /// distant se vérifie donc AVANT la jointure, règle de la plateforme en
    /// paramètre pour que le cas se teste partout, et la cible doit rester un
    /// chemin absolu.
    #[test]
    fn un_nom_distant_a_prefixe_de_lecteur_ne_sort_pas_du_dossier() {
        use super::{cible_locale_nommable, nom_distant_telechargeable};
        for nom in [
            "C:evil.dll",
            "D:x",
            "c:",
            "cur:x",
            "COM0",
            "LPT0",
            "COM\u{b9}",
            "lpt\u{b3}.txt",
        ] {
            let e = nom_distant_telechargeable(nom, true)
                .expect_err(nom)
                .to_string();
            assert!(e.contains(nom), "{nom} : {e}");
        }
        for nom in ["..", ".", "", "a/b", "a\\b"] {
            assert!(nom_distant_telechargeable(nom, false).is_err(), "{nom:?}");
            assert!(nom_distant_telechargeable(nom, true).is_err(), "{nom:?}");
        }
        nom_distant_telechargeable("C:evil.dll", false).unwrap();
        nom_distant_telechargeable("rapport.md", true).unwrap();
        // Ce qu'une jointure à préfixe aurait produit : un chemin relatif au
        // lecteur, jamais une cible acceptable.
        assert!(cible_locale_nommable(std::path::Path::new("evil.dll"), false).is_err());
    }

    fn entree(chemin: &str, dossier: bool) -> super::EntreeDistante {
        super::EntreeDistante {
            chemin: chemin.to_owned(),
            dossier,
            taille: 1,
            mtime: None,
        }
    }

    /// Un dossier Maildir arrive entier sous Windows, ses noms transcrits et
    /// listés ; hors Windows, rien ne change.
    #[test]
    fn un_dossier_transcrit_ce_que_windows_ne_sait_pas_nommer() {
        use super::noms_locaux;
        let parcours = vec![
            entree("Maildir", true),
            entree("Maildir/cur:x", true),
            entree("a.txt", false),
            entree("Maildir/1.M1:2,S", false),
            entree("Maildir/cur:x/y", false),
            entree("Maildir/propre", false),
        ];
        let n = noms_locaux(parcours.clone(), true);
        let locaux: Vec<&str> = n.gardees.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(
            locaux,
            [
                "Maildir",
                "Maildir/cur%3Ax",
                "a.txt",
                "Maildir/1.M1%3A2,S",
                "Maildir/cur%3Ax/y",
                "Maildir/propre"
            ]
        );
        assert_eq!(n.ecartes, Vec::<String>::new());
        assert_eq!(
            n.transcrits,
            [
                ("Maildir/cur:x".to_owned(), "Maildir/cur%3Ax".to_owned()),
                (
                    "Maildir/1.M1:2,S".to_owned(),
                    "Maildir/1.M1%3A2,S".to_owned()
                ),
            ]
        );
        let tels_quels = noms_locaux(parcours.clone(), false);
        let distants: Vec<_> = parcours
            .iter()
            .map(|e| (e.clone(), e.chemin.clone()))
            .collect();
        assert_eq!(tels_quels.gardees, distants);
        assert!(tels_quels.ecartes.is_empty() && tels_quels.transcrits.is_empty());
    }

    /// Une transcription ne doit jamais écraser une autre entrée. `a:b`, qui
    /// deviendrait `a%3Ab` à côté d'un vrai `A%3AB` (NTFS ignore la casse), est
    /// écarté avec son contenu ; le voisin arrive intact.
    #[test]
    fn une_transcription_qui_tomberait_sur_un_voisin_est_ecartee() {
        use super::noms_locaux;
        let parcours = vec![
            entree("A%3AB", false),
            entree("a:b", true),
            entree("a:b/dedans", false),
            entree("sauvegarde-10:00.tar", false),
        ];
        let n = noms_locaux(parcours, true);
        let locaux: Vec<&str> = n.gardees.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(locaux, ["A%3AB", "sauvegarde-10%3A00.tar"]);
        assert_eq!(n.ecartes, ["a:b"]);
    }

    /// NTFS compare en majuscules. Deux noms que Linux distingue mais que NTFS
    /// confond ne s'écrasent pas : le premier gardé tel quel l'emporte, l'autre
    /// est écarté et signalé.
    #[test]
    fn deux_noms_que_ntfs_confond_ne_s_ecrasent_pas() {
        use super::noms_locaux;
        let parcours = vec![
            entree("README", false),
            entree("readme", false),
            entree("x:ας", false),
            entree("x%3Aασ", false),
            entree("Straße", false),
        ];
        let n = noms_locaux(parcours.clone(), true);
        let locaux: Vec<&str> = n.gardees.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(locaux, ["README", "x%3Aασ", "Straße"]);
        assert_eq!(n.ecartes, ["readme", "x:ας"]);
        // Hors Windows, la casse distingue : tout arrive.
        assert_eq!(noms_locaux(parcours, false).gardees.len(), 5);
    }

    /// Un nom qui dépasserait 255 unités une fois transcrit est écarté, au lieu
    /// de faire échouer le dossier.
    #[test]
    fn une_transcription_trop_longue_est_ecartee() {
        use super::transcrire_pour_windows;
        let long = ":".repeat(90);
        assert_eq!(transcrire_pour_windows(&long), None);
        assert_eq!(
            transcrire_pour_windows(&":".repeat(85)).map(|t| t.len()),
            Some(255)
        );
        assert_eq!(
            transcrire_pour_windows("CONIN$").as_deref(),
            Some("%43ONIN$")
        );
    }

    /// La transcription suit `WinSCP`, ne touche jamais un nom qui se crée tel
    /// quel, se relit sans ambiguïté, et son résultat passe les deux gardes
    /// (un préfixe de lecteur ne sort plus du dossier).
    #[test]
    fn la_transcription_rend_un_nom_que_windows_accepte() {
        use super::{nom_distant_telechargeable, transcrire_pour_windows};
        for (nom, attendu) in [
            ("rapport.md", "rapport.md"),
            ("100%.txt", "100%.txt"),
            ("sauvegarde-10:00.tar", "sauvegarde-10%3A00.tar"),
            ("1700000000.M1P2.hote:2,S", "1700000000.M1P2.hote%3A2,S"),
            ("a?b*c", "a%3Fb%2Ac"),
            ("50%:x", "50%25%3Ax"),
            ("fin.", "fin%2E"),
            ("fin ", "fin%20"),
            ("CON", "%43ON"),
            ("nul.txt", "%6Eul.txt"),
            ("COM\u{b9}", "%43OM\u{b9}"),
            ("C:evil.dll", "C%3Aevil.dll"),
            ("tab\tici", "tab%09ici"),
        ] {
            let t = transcrire_pour_windows(nom).unwrap_or_else(|| panic!("{nom:?}"));
            assert_eq!(t, attendu, "{nom:?}");
            nom_distant_telechargeable(&t, true).unwrap_or_else(|e| panic!("{nom:?} : {e}"));
        }
        for nom in ["..", ".", "", "a/b", "a\\b"] {
            assert_eq!(transcrire_pour_windows(nom), None, "{nom:?}");
        }
    }

    /// Le fichier ou le dossier téléchargé à la racine prend lui aussi son nom
    /// transcrit sous Windows, au lieu d'être refusé.
    #[test]
    fn la_racine_d_un_telechargement_prend_son_nom_transcrit() {
        use super::nom_local_telechargeable;
        assert_eq!(nom_local_telechargeable("cur:x", true).unwrap(), "cur%3Ax");
        assert_eq!(nom_local_telechargeable("cur:x", false).unwrap(), "cur:x");
        assert_eq!(
            nom_local_telechargeable("C:evil.dll", true).unwrap(),
            "C%3Aevil.dll"
        );
        for nom in ["..", "a/b", "a\\b", ""] {
            assert!(nom_local_telechargeable(nom, true).is_err(), "{nom:?}");
            assert!(nom_local_telechargeable(nom, false).is_err(), "{nom:?}");
        }
    }
    #[test]
    fn joindre_et_rel_texte_parlent_le_langage_du_distant() {
        assert_eq!(joindre("/srv", "a/b"), "/srv/a/b");
        assert_eq!(joindre("/srv/", "a"), "/srv/a");
        assert_eq!(joindre(".", "a"), "a");
        assert_eq!(rel_texte(std::path::Path::new("a/b/c.txt")), "a/b/c.txt");
        assert_eq!(rel_texte(std::path::Path::new("")), "");
    }
}
