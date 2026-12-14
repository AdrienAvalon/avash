//! Intégration RDP côté Tauri : lance le sidecar `avash-rdp` (isolé de russh),
//! qui sert lui-même le bureau à la webview via un WebSocket local **binaire**
//! (vrai `ArrayBuffer` : pas de base64, pas de JSON, débit maximal). Avash ne
//! fait que gérer le cycle de vie du sidecar et transmettre le point de
//! connexion (port + jeton) au front.

use avash::Verrou as _;
use std::collections::HashMap;
use std::sync::Mutex;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Child;

use crate::rdp_reception;
use crate::rdp_standard;
use crate::vnc_clair;

/// Sessions RDP vivantes, par id d'onglet.
#[derive(Default)]
pub struct RdpStore {
    pub inner: Mutex<HashMap<u64, Child>>,
    /// L'entrée standard de chaque sidecar, gardée ouverte après le mot de
    /// passe : c'est par là que lui sont annoncés les chemins que l'utilisateur
    /// désigne (voir `commands::choix_locaux`), seuls chemins qu'il acceptera
    /// d'offrir au distant. Verrou tokio : on écrit dedans en asynchrone.
    pub stdins: tokio::sync::Mutex<HashMap<u64, tokio::process::ChildStdin>>,
    /// Dernières lignes de diagnostic du sidecar, par session.
    pub journaux: Mutex<HashMap<u64, std::sync::Arc<Mutex<std::collections::VecDeque<String>>>>>,
    /// Le journal d'une session est-il complet ? Vrai quand l'erreur standard
    /// du sidecar s'est fermée, c'est-à-dire quand il a fini d'écrire (voir
    /// `rdp_diagnostic`).
    pub journaux_finis: Mutex<HashMap<u64, std::sync::Arc<std::sync::atomic::AtomicBool>>>,
    /// Ce que chaque sidecar annonce sur sa sortie standard : le dernier lot
    /// de fichiers que le distant a copiés, en attente du consentement natif
    /// (voir `rdp_reception`). Un état neuf par processus, comme le journal.
    pub(crate) sorties: Mutex<HashMap<u64, std::sync::Arc<Mutex<rdp_reception::Sortie>>>>,
    /// Les dossiers de réception que l'application a créés pour un lot
    /// accordé : les seuls que `rdp_ouvrir_dossier` ouvre.
    pub(crate) dossiers_recus: Mutex<Vec<std::path::PathBuf>>,
    /// Les boîtes de consentement natives de toute l'application : celle qui
    /// est ouverte, et les refus récents par cible (voir `reserver_boite`).
    pub(crate) boites: Mutex<EtatBoites>,
    /// La question de sécurité RDP standard en attente pour un onglet : posée
    /// par l'échec de son `rdp_open` sur le marqueur du processus RDP, jamais
    /// par la page (voir `rdp_standard`).
    pub(crate) questions_standard: Mutex<HashMap<u64, rdp_standard::Question>>,
    /// Les accords donnés dans la boîte native, par « hôte:port », à usage
    /// unique : la prochaine ouverture vers cet hôte le consomme.
    pub(crate) accords_standard: Mutex<HashMap<String, rdp_standard::Accord>>,
    /// La question du VNC en clair en attente pour un onglet, née comme celle
    /// de la sécurité RDP standard (voir `vnc_clair`).
    pub(crate) questions_vnc_clair: Mutex<HashMap<u64, vnc_clair::Question>>,
    /// Les accords au VNC en clair donnés dans la boîte native, par
    /// « hôte:port », à usage unique.
    pub(crate) accords_vnc_clair: Mutex<HashMap<String, vnc_clair::Accord>>,
}

/// L'état des boîtes de consentement natives de l'application.
///
/// Tenu pour toute l'application et par cible, jamais par onglet : le numéro
/// d'onglet est un entier que la page choisit, et un script qui en changerait
/// ouvrirait autant de boîtes qu'il veut.
#[derive(Default)]
pub(crate) struct EtatBoites {
    /// Une boîte de consentement est ouverte, quelle que soit sa question.
    ouverte: bool,
    /// Par cible (« réception », « hôte:port »…) : l'instant du dernier refus
    /// et le nombre de refus consécutifs.
    refus: HashMap<String, (std::time::Instant, u32)>,
}

/// Répit après un premier « Annuler » avant qu'une nouvelle boîte puisse
/// s'ouvrir pour la même cible. Il double à chaque refus consécutif.
pub(crate) const REPIT_APRES_REFUS: std::time::Duration = std::time::Duration::from_secs(3);

/// Le répit ne dépasse pas cette durée, quel que soit le nombre de refus.
const REPIT_MAX: std::time::Duration = std::time::Duration::from_secs(60);

/// Le répit après `refus` refus consécutifs pour une même cible.
fn repit(refus: u32) -> std::time::Duration {
    let facteur = 1u32 << refus.saturating_sub(1).min(5);
    (REPIT_APRES_REFUS * facteur).min(REPIT_MAX)
}

/// La boîte de consentement de l'application, tenue ouverte : libérée à la
/// sortie de portée, avec le répit si l'utilisateur a refusé.
pub(crate) struct GardeBoite<'a> {
    state: &'a RdpStore,
    cible: String,
    refusee: bool,
}

impl GardeBoite<'_> {
    /// L'utilisateur a refusé : le répit commencera à la libération.
    pub(crate) fn refusee(&mut self) {
        self.refusee = true;
    }
}

impl Drop for GardeBoite<'_> {
    fn drop(&mut self) {
        let mut boites = self.state.boites.verrou();
        boites.ouverte = false;
        if self.refusee {
            let n = boites.refus.get(&self.cible).map_or(0, |(_, n)| *n);
            boites.refus.insert(
                std::mem::take(&mut self.cible),
                (std::time::Instant::now(), n.saturating_add(1)),
            );
        } else {
            boites.refus.remove(&self.cible);
        }
    }
}

/// Réserve la boîte de consentement de l'application pour la cible `cible`
/// à l'instant `maintenant`.
///
/// Un script de la page pourrait rappeler une commande de consentement en
/// boucle et empiler les boîtes natives jusqu'au clic las. Une seule boîte à
/// la fois pour toute l'application, et un répit après un « Annuler » pour la
/// même cible, qui double à chaque refus consécutif (`repit`).
pub(crate) fn reserver_boite<'a>(
    state: &'a RdpStore,
    cible: &str,
    maintenant: std::time::Instant,
) -> Result<GardeBoite<'a>, String> {
    let mut boites = state.boites.verrou();
    if boites.ouverte {
        return Err("Une confirmation est déjà ouverte : répondez-y d'abord.".to_owned());
    }
    if let Some((quand, n)) = boites.refus.get(cible) {
        if maintenant < *quand + repit(*n) {
            return Err("Refusé à l'instant : attendez quelques secondes.".to_owned());
        }
    }
    boites.ouverte = true;
    Ok(GardeBoite {
        state,
        cible: cible.to_owned(),
        refusee: false,
    })
}

/// Les trois boutons de la boîte, dans l'ordre : « Ne pas recevoir » d'abord,
/// qui est le bouton par défaut sous Windows et macOS (Entrée), « Recevoir »
/// au milieu, « Annuler » en dernier. « Annuler » tient la place « cancel »,
/// celle que le greffon rend pour la croix, Échap et Alt+F4 : avec deux
/// boutons, « Recevoir » y serait, et fermer la boîte accepterait.
fn boutons_consentement(
    oui: &str,
    non: &str,
    anglais: bool,
) -> tauri_plugin_dialog::MessageDialogButtons {
    let refus = if anglais {
        "Do not receive"
    } else {
        "Ne pas recevoir"
    };
    tauri_plugin_dialog::MessageDialogButtons::YesNoCancelCustom(
        refus.to_owned(),
        oui.to_owned(),
        non.to_owned(),
    )
}

/// Le texte d'une boîte native, tel qu'on peut le confier au greffon. Sous
/// GTK, `rfd` passe la description comme chaîne de FORMAT à
/// `gtk_message_dialog_format_secondary_text` : un `%` venu d'un nom de
/// fichier distant ou d'un hôte (`fe80::1%eth0`) y ferait lire des arguments
/// qui n'existent pas. On les double là, et là seulement (Windows et macOS
/// affichent le texte tel quel). Un octet nul, lui, ferait paniquer la
/// conversion en chaîne C : il est retiré partout.
pub(crate) fn texte_de_boite(texte: &str) -> String {
    let sans_nul = texte.replace('\0', "");
    if cfg!(any(windows, target_os = "macos")) {
        sans_nul
    } else {
        sans_nul.replace('%', "%%")
    }
}

/// La réponse de la boîte accepte-t-elle ? Seul le bouton « Recevoir », par
/// son libellé exact : Échap, la fermeture, Entrée sur le bouton par défaut
/// ou toute autre réponse refusent (la page voit les frappes du canevas).
fn accepte(resultat: &tauri_plugin_dialog::MessageDialogResult, oui: &str) -> bool {
    matches!(resultat, tauri_plugin_dialog::MessageDialogResult::Custom(c) if c == oui)
}

/// Point de connexion WebSocket renvoyé au front.
#[derive(serde::Serialize)]
pub struct RdpConn {
    pub port: u16,
    pub token: String,
}

/// Chemin du processus RDP, ou `None` s'il est introuvable.
///
/// **Aucun repli relatif** : résolu depuis le répertoire courant (`/tmp`, un
/// partage), il ferait exécuter un binaire déposé par un autre compte, qui
/// recevrait le mot de passe RDP. Mieux vaut une erreur nommée qu'un chemin
/// deviné.
pub(crate) fn sidecar_path() -> Option<std::path::PathBuf> {
    sidecar_path_depuis(
        std::env::var_os("AVASH_RDP_BIN"),
        std::env::current_exe().ok(),
    )
}

/// La décision de `sidecar_path`, sans lire l'environnement : `var` est la
/// valeur d'`AVASH_RDP_BIN`, `exe` le chemin de l'application.
///
/// Pure pour que les tests passent les valeurs en argument : un `set_var`
/// courrait contre les autres tests qui lisent l'environnement en parallèle.
pub(crate) fn sidecar_path_depuis(
    var: Option<std::ffi::OsString>,
    exe: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    if let Some(p) = var {
        let p = std::path::PathBuf::from(p);
        // Même une variable d'environnement doit désigner un chemin absolu :
        // relative, elle rouvrirait exactement la porte qu'on vient de fermer.
        return p.is_absolute().then_some(p);
    }
    // Sous Windows l'exécutable porte une extension (avash-rdp.exe).
    let nom = format!("avash-rdp{}", std::env::consts::EXE_SUFFIX);
    if let Some(exe) = exe {
        if let Some(dir) = exe.parent() {
            // À côté de l'exe (installation / bundle / version portable).
            let side = dir.join(&nom);
            if side.exists() {
                return Some(side);
            }
            // En développement seulement : le sidecar est un projet séparé, et
            // l'on remonte de target/debug/ jusqu'à la racine du dépôt. `root`
            // vient de `current_exe()`, donc absolu. En release ce chemin n'a
            // rien à faire là : pour une installation dans ~/.local/bin il
            // désignerait ~/rdp-sidecar/target/release/, un emplacement
            // imprévu à qui l'on écrit le mot de passe.
            //
            // Le `cfg` porte sur tout le bloc, `root` compris : sinon, variable
            // inutilisée en release, invisible à clippy qui compile en debug.
            #[cfg(debug_assertions)]
            if let Some(root) = dir.parent().and_then(std::path::Path::parent) {
                let devside = root.join("rdp-sidecar/target/release").join(&nom);
                if devside.exists() && devside.is_absolute() {
                    return Some(devside);
                }
            }
        }
    }
    None
}

/// Ce que le front demande pour ouvrir un bureau, regroupé : `ouvrir_avec`
/// reçoit ainsi un seul objet, que les tests construisent sans IPC.
pub(crate) struct Demande {
    pub id: u64,
    pub host: String,
    pub port: Option<u16>,
    pub user: String,
    /// Mot de passe saisi à l'instant, ou vide pour le lire au trousseau.
    /// Effacé de la mémoire à la libération, pour ne pas séjourner dans le tas.
    pub password: zeroize::Zeroizing<String>,
    pub width: u16,
    pub height: u16,
    pub echelle: u32,
    pub options: Options,
    pub partage: Option<String>,
}

/// Délai de garde de l'annonce « PORT JETON » du sidecar.
///
/// Le sidecar borne sa connexion (10 s puis 25 s), mais pas ce qui la précède
/// (dossier partagé sur un montage réseau lent, `localectl status` muet).
/// Soixante secondes couvrent largement ses propres délais, reprise comprise.
const DELAI_ANNONCE: std::time::Duration = std::time::Duration::from_secs(60);

/// Un mot de passe qui peut partir sur l'entrée standard du sidecar.
///
/// Ce canal est lu ligne à ligne : le mot de passe d'abord, puis des lignes
/// `AUTORISE <chemin>` qui désignent les seuls fichiers que le bureau distant
/// peut recevoir. Un saut de ligne dans le mot de passe ferait de la suite une
/// désignation (`~/.ssh/id_ed25519` offert au serveur). Le refus tombe avant
/// tout lancement et avant tout enregistrement.
fn mot_de_passe_transmissible(password: &str) -> Result<(), String> {
    if password.contains(['\n', '\r', '\0']) {
        return Err(
            "Le mot de passe ne peut contenir ni saut de ligne ni caractère nul.".to_owned(),
        );
    }
    Ok(())
}

/// Le dossier partagé demandé est-il un choix de l'utilisateur pour ce
/// bureau ?
///
/// Le dossier servi au bureau distant (lecture, écriture, suppression) ne peut
/// pas être une chaîne libre de la page : un script de la webview partagerait
/// tout `~`. Deux sources font foi : la boîte de sélection native de
/// dossiers (`choisir_fichiers_locaux` en mode dossier, retenue dans
/// `ChoixLocaux` comme dossier partagé, et liée au premier serveur qui s'en
/// sert), et le dossier déjà enregistré dans `rdp.yaml` pour ce même bureau
/// (adresse, port et utilisateur), qui avait lui-même été désigné ainsi. Un
/// fichier ou dossier désigné pour un envoi (boîte de fichiers, dépôt) ne
/// vaut pas dossier partagé.
fn partage_designe(
    choix: &crate::commands::ChoixLocaux,
    enregistres: &[RdpHost],
    host: &str,
    port: u16,
    user: &str,
    partage: &str,
) -> bool {
    enregistres
        .iter()
        .any(|h| fiche_de(h, host, port, user) && h.partage.as_deref() == Some(partage))
        || choix.partage_pour(std::path::Path::new(partage), (host, port, user))
}

/// Lance le sidecar et renvoie le WebSocket (port + jeton) qu'il annonce.
/// Ouvre un bureau distant.
///
/// `password` est le mot de passe saisi à l'instant, s'il y en a un. Vide pour
/// un bureau enregistré : le secret est alors lu **ici**, côté natif, et ne
/// traverse jamais l'IPC, comme pour SSH.
///
/// `sans_nla` : l'utilisateur a accepté de se passer d'authentification réseau
/// pour ce serveur. Refusé par défaut : décision explicite, jamais un repli
/// silencieux.
///
/// `tls_herite` : l'utilisateur a accepté les suites TLS héritées du système
/// pour ce serveur (suites TLS anciennes seulement, voir le module
/// `tls_herite` du processus RDP). Même règle : refusé par défaut, décision
/// explicite, retenue par serveur.
///
/// La sécurité RDP standard (RC4, serveur non authentifié) n'est PAS une
/// option de la page : son accord se donne dans une boîte native
/// (`rdp_accord_securite_standard`) ou vient de la fiche du bureau, et c'est
/// ici qu'il est lu (`accord_standard_pour`).
///
/// `vnc` : le serveur parle RFB. Même processus, même canal local ; le port
/// par défaut devient 5900 et l'utilisateur peut être vide.
///
/// Une session VNC sans chiffrement n'est pas non plus une option de la
/// page : même boîte native (`rdp_accord_vnc_clair`), même lecture ici
/// (`accord_vnc_clair_pour`).
///
/// `partage` : le dossier servi au
/// bureau distant n'est accepté que s'il a été désigné par la boîte native
/// (`invoke("choisir_fichiers_locaux", { titre, dossiers: true })`, qui le
/// retient) ou s'il est celui que `rdp.yaml` enregistre déjà pour ce bureau.
/// Signature vue du front :
/// `invoke("rdp_open", { id, host, port, user, password, width, height,
/// desktopScaleFactor, options: { sansNla, tlsHerite, vnc, sansSon,
/// sansPressePapiers }, partage })`.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn rdp_open<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    id: u64,
    host: String,
    port: Option<u16>,
    user: String,
    password: String,
    width: u16,
    height: u16,
    // Échelle DPI (`devicePixelRatio` × 100) annoncée au serveur RDP quand la
    // définition est négociée en pixels physiques (HiDPI). Transmise telle
    // quelle au sidecar par `--scale`.
    desktop_scale_factor: u32,
    options: Options,
    partage: Option<String>,
) -> Result<RdpConn, String> {
    let demande = Demande {
        id,
        host,
        port,
        user,
        password: zeroize::Zeroizing::new(password),
        width,
        height,
        echelle: desktop_scale_factor,
        options,
        partage,
    };
    ouvrir_avec(&app, sidecar_path(), demande).await
}

/// Tout `rdp_open` après la résolution du binaire : les tests y passent un
/// sidecar factice (un script) sans toucher à `AVASH_RDP_BIN`.
pub(crate) async fn ouvrir_avec<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    bin: Option<std::path::PathBuf>,
    d: Demande,
) -> Result<RdpConn, String> {
    use tauri::Manager as _;
    let state = app.state::<RdpStore>();
    let id = d.id;
    let (protocole, port, partage) = controler(app, &d).await?;
    let Some(bin) = bin else {
        return Err(
            "Le processus RDP (avash-rdp) est introuvable à côté de l'application. \
             Réinstallez Avash, ou indiquez son chemin absolu dans AVASH_RDP_BIN."
                .to_owned(),
        );
    };
    let (standard, cle_accordee, clair, a_inscrire) =
        accords_pour(&state, protocole, &d, port).await;
    let mut cmd = commande_sidecar(
        &bin,
        &d,
        port,
        partage.as_deref(),
        standard,
        cle_accordee.as_deref(),
        clair,
    );
    let compte = rdphost::keyring_account_pour(protocole, &d.user, &d.host, port);
    let password = mot_de_passe_a_transmettre(app, d.password, compte).await?;

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Lancement du sidecar RDP impossible : {e}"))?;
    let pid = child.id();

    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    // Enregistré AVANT tout point de sortie. La connexion RDP (TLS + NLA) peut
    // durer plusieurs secondes ; si l'utilisateur ferme l'onglet pendant ce
    // temps, `rdp_close` doit trouver l'enfant pour le tuer, sinon il survit
    // (session authentifiée ouverte, invisible de l'interface).
    if let Some(mut old) = state.inner.verrou().insert(id, child) {
        let _ = old.start_kill();
        // Le diagnostic de la session remplacée part avec elle : pendant la
        // connexion de la nouvelle, `rdp_diagnostic` rendrait sinon les lignes
        // de l'ancienne, `Error:` comprise.
        state.journaux.verrou().remove(&id);
        state.journaux_finis.verrou().remove(&id);
        state.sorties.verrou().remove(&id);
    }

    // À partir d'ici, toute sortie en erreur doit emporter l'enfant enregistré.
    let (Some(mut stdin), Some(stdout), Some(mut stderr)) = (stdin, stdout, stderr) else {
        return Err(echec(&state, id, pid, "Flux du sidecar RDP indisponibles.".into()).await);
    };

    // Mot de passe transmis par stdin plutôt qu'en argument : évite sa fuite via
    // /proc/<pid>/cmdline, lisible par les autres utilisateurs locaux. Deux
    // écritures plutôt qu'un `format!` : pas de copie du secret hors de son
    // `Zeroizing`.
    {
        use tokio::io::AsyncWriteExt as _;
        let envoi = async {
            stdin.write_all(password.as_bytes()).await?;
            stdin.write_all(b"\n").await
        };
        if let Err(e) = envoi.await {
            return Err(echec(
                &state,
                id,
                pid,
                format!("Envoi du mot de passe au sidecar : {e}"),
            )
            .await);
        }
    }
    drop(password);
    // Gardée ouverte : les désignations de fichiers passeront par là.
    state.stdins.lock().await.insert(id, stdin);

    let annonce = match tokio::time::timeout(DELAI_ANNONCE, lire_annonce(stdout, &mut stderr)).await
    {
        Ok(r) => r,
        Err(_) => Err(format!(
            "Le processus de bureau distant n'a pas annoncé sa connexion en {} s : abandon.",
            DELAI_ANNONCE.as_secs()
        )),
    };
    let (port, token, suite) = match annonce {
        Ok(v) => v,
        Err(e) if e == ARRET_MUET => {
            // Rien sur stderr : le chargeur du système a pu refuser le
            // processus avant sa première ligne. Son code de sortie le dit.
            if let Some(statut) = code_de_sortie(&state, id, pid).await {
                return Err(tuer(&state, id, expliquer_code_de_sortie(statut)).await);
            }
            return Err(echec(&state, id, pid, e).await);
        }
        Err(e) => {
            // Le serveur ne propose que la sécurité RDP standard : la question
            // se retient ici, pour la boîte native, avec l'hôte de CETTE
            // ouverture. La page ne pourra que demander qu'elle soit posée.
            retenir_question(&state, protocole, id, (&d.host, port, &d.user), &e);
            return Err(echec(&state, id, pid, e).await);
        }
    };

    // L'utilisateur a-t-il fermé l'onglet pendant la connexion ? `rdp_close` a
    // alors retiré et tué notre enfant : on ne prétend pas avoir ouvert une
    // session, et le front n'affiche pas d'erreur trompeuse.
    // Vérifié sous le verrou des enfants, au moment même d'inscrire le
    // journal et l'état de sortie (voir `suivre_diagnostic`).
    if !suivre_diagnostic(&state, id, pid, stderr)
        || !suivre_sortie(
            &state,
            id,
            pid,
            &d.host,
            suite,
            a_inscrire,
            emetteur_accords(app, id),
        )
    {
        return Err(CONNEXION_ANNULEE.into());
    }
    Ok(RdpConn { port, token })
}

/// Les accords que cette ouverture passe au sidecar (sécurité RDP standard
/// et sa clé, VNC en clair), et ceux qui restent à inscrire dans la fiche.
/// Oublie au passage la question restée d'une tentative précédente de cet
/// onglet : seule celle de CETTE ouverture pourra être posée.
async fn accords_pour(
    state: &RdpStore,
    protocole: rdphost::Protocole,
    d: &Demande,
    port: u16,
) -> (
    rdp_standard::Passe,
    Option<String>,
    vnc_clair::Passe,
    AInscrire,
) {
    let maintenant = std::time::Instant::now();
    let (standard, cle_accordee) = if matches!(protocole, rdphost::Protocole::Rdp) {
        accord_standard_pour(state, &d.host, port, &d.user, maintenant).await
    } else {
        (rdp_standard::Passe::Aucun, None)
    };
    let clair = if matches!(protocole, rdphost::Protocole::Vnc) {
        accord_vnc_clair_pour(state, &d.host, port, maintenant).await
    } else {
        vnc_clair::Passe::Aucun
    };
    state.questions_standard.verrou().remove(&d.id);
    state.questions_vnc_clair.verrou().remove(&d.id);
    let a_inscrire = AInscrire {
        standard: matches!(standard, rdp_standard::Passe::Frais { toujours: true })
            .then(|| (d.host.clone(), port, d.user.clone())),
        vnc_clair: matches!(clair, vnc_clair::Passe::Frais { toujours: true })
            .then(|| (d.host.clone(), port)),
    };
    (standard, cle_accordee, clair, a_inscrire)
}

/// Retient, pour la boîte native, la question que pose l'échec `e` de cette
/// ouverture. Chaque marqueur ne vaut que pour son protocole (la raison d'un
/// échec peut porter du texte venu du serveur), et seulement en tête du
/// message (voir `question_depuis_erreur`).
fn retenir_question(
    state: &RdpStore,
    protocole: rdphost::Protocole,
    id: u64,
    (hote, port, utilisateur): (&str, u16, &str),
    e: &str,
) {
    match protocole {
        rdphost::Protocole::Rdp => {
            if let Some(q) = rdp_standard::question_depuis_erreur(e, hote, port, utilisateur) {
                state.questions_standard.verrou().insert(id, q);
            }
        }
        rdphost::Protocole::Vnc => {
            if let Some(q) = vnc_clair::question_depuis_erreur(e, hote, port) {
                state.questions_vnc_clair.verrou().insert(id, q);
            }
        }
    }
}

/// Les contrôles d'avant lancement : mot de passe transmissible, dossier
/// partagé désigné, adresse valide. Rend le protocole, le port et le dossier.
async fn controler<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    d: &Demande,
) -> Result<(rdphost::Protocole, u16, Option<String>), String> {
    use tauri::Manager as _;
    mot_de_passe_transmissible(&d.password)?;
    // Seul le protocole se décide ici ; les autres choix partent tels quels au
    // processus (`drapeaux`).
    let protocole = if d.options.vnc {
        rdphost::Protocole::Vnc
    } else {
        rdphost::Protocole::Rdp
    };
    let port = d.port.unwrap_or(protocole.port_par_defaut());
    // Le dossier partagé doit exister ici, avant de lancer quoi que ce soit :
    // le sidecar le refuserait aussi, mais après la connexion, et l'utilisateur
    // verrait un bureau qui se ferme au lieu d'un message.
    let partage = dossier_partage(d.partage.clone())?;
    if let Some(p) = &partage {
        let enregistres = lire_bureaux_bruts().await;
        if !partage_designe(
            &app.state::<crate::commands::ChoixLocaux>(),
            &enregistres,
            &d.host,
            port,
            &d.user,
            p,
        ) {
            return Err(format!(
                "Le dossier à partager « {p} » n'a pas été choisi par la boîte de sélection : \
                 choisissez-le avec le bouton « Choisir… » de la fiche du bureau."
            ));
        }
    }
    // L'adresse vient du front et arrive telle quelle jusqu'à la clé du fichier
    // d'empreintes : une connexion manuelle ou un ancien rdp.yaml ne passent pas
    // par l'enregistrement, et une espace dans l'adresse suffit à casser
    // `rdp_known_hosts`, donc à désarmer le TOFU en silence.
    avash::rdphost::RdpHost::new("", &d.host, port, &d.user, d.width, d.height)
        .en(protocole)
        .validate()
        .map_err(|e| format!("{e:#}"))?;
    Ok((protocole, port, partage))
}

/// Le mot de passe à écrire sur l'entrée standard : la saisie, sinon celui du
/// trousseau. Un trousseau en panne rend une erreur qui demande la saisie :
/// un mot de passe vide ferait refuser la connexion comme un mauvais.
async fn mot_de_passe_a_transmettre<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    saisi: zeroize::Zeroizing<String>,
    compte: String,
) -> Result<zeroize::Zeroizing<String>, String> {
    if !saisi.is_empty() {
        return Ok(saisi);
    }
    match crate::commands::charger_secret(app, compte).await? {
        Some(p) => {
            // Un secret mémorisé passe par la même garde que la saisie : le
            // trousseau peut contenir une valeur écrite hors de cette garde.
            mot_de_passe_transmissible(&p)?;
            Ok(p)
        }
        None => Ok(saisi),
    }
}

/// La ligne de commande du sidecar. Jamais le mot de passe : il part par
/// l'entrée standard.
fn commande_sidecar(
    bin: &std::path::Path,
    d: &Demande,
    port: u16,
    partage: Option<&str>,
    standard: rdp_standard::Passe,
    cle_accordee: Option<&str>,
    clair: vnc_clair::Passe,
) -> tokio::process::Command {
    use std::process::Stdio;
    let mut cmd = tokio::process::Command::new(bin);
    cmd.args([
        "--host",
        &d.host,
        "--port",
        &port.to_string(),
        "-u",
        &d.user,
        "--width",
        &d.width.to_string(),
        "--height",
        &d.height.to_string(),
        "--scale",
        &d.echelle.to_string(),
    ])
    // Le son du bureau distant se coupe dans la palette : le processus
    // n'annonce alors pas le canal, plutôt que de recevoir pour rien.
    .args(drapeaux(d.options, partage))
    // L'accord pour la sécurité RDP standard ne vient jamais des options de
    // la page : voir `accord_standard_pour`.
    .args(standard.drapeau())
    // L'accord donné dans la boîte porte sur la clé qu'elle a montrée.
    .args(
        cle_accordee
            .filter(|e| rdp_standard::empreinte_valide(e))
            .map(|e| ["--cle-rdp-standard", e])
            .into_iter()
            .flatten(),
    )
    // Même règle pour le VNC en clair : voir `accord_vnc_clair_pour`.
    .args(clair.drapeau())
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    // `tokio::process::Command` ne tue pas l'enfant à la libération : une
    // application fermée sans `rdp_close` laisserait une session RDP
    // authentifiée ouverte, invisible, jusqu'à l'expiration côté serveur.
    .kill_on_drop(true);

    // Sous Windows, lancer un programme console ouvre une fenêtre noire à chaque
    // connexion RDP. CREATE_NO_WINDOW l'en empêche : le sidecar reste invisible,
    // ses flux restant redirigés vers nous.
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Les bureaux de `rdp.yaml`, lus hors des fils du runtime (disque, parfois
/// lent ou distant) ; un fichier illisible vaut « aucun ».
async fn lire_bureaux_bruts() -> Vec<RdpHost> {
    tokio::task::spawn_blocking(|| {
        rdphost::load_hosts_brut_from(&rdphost::hosts_path()).unwrap_or_default()
    })
    .await
    .unwrap_or_default()
}

/// Sortie en erreur d'une ouverture : tue NOTRE sidecar et rend le message, ou
/// rend `CONNEXION_ANNULEE` si l'onglet a été fermé entre-temps.
///
/// Onglet fermé pendant TLS + NLA : `rdp_close` tue l'enfant et l'annonce
/// reçoit une fin de flux, qui doit rendre le marqueur et non « arrêté sans se
/// connecter ». Seul l'enfant de cette ouverture (`pid`) est retiré : une
/// seconde ouverture sous le même identifiant garde le sien.
async fn echec(state: &RdpStore, id: u64, pid: Option<u32>, msg: String) -> String {
    let (present, notre) = {
        let inner = state.inner.verrou();
        let c = inner.get(&id);
        (c.is_some(), c.is_some_and(|c| c.id() == pid))
    };
    if !notre {
        // Fermé par l'utilisateur, ou évincé par une ouverture plus récente
        // sous le même onglet : ce n'est pas un échec à montrer.
        let _ = present;
        return CONNEXION_ANNULEE.to_owned();
    }
    tuer(state, id, msg).await
}

/// Garde les dernières lignes que le sidecar écrit sur son erreur standard.
///
/// `stderr` reste lu toute la session : une panique ou une erreur du sidecar
/// en cours de route garde ainsi son message.
///
/// Un tampon neuf par sidecar, jamais repris : le lecteur d'un sidecar
/// remplacé écrit encore jusqu'à la fin de son flux, et ses lignes ne doivent
/// pas se mêler au diagnostic du nouveau.
///
/// Rend `false`, sans rien inscrire, si l'enfant enregistré sous `id` n'est
/// plus le processus `pid` (onglet fermé, ou session remplacée entre-temps).
/// La vérification et l'inscription se font sous le verrou des enfants : un
/// `rdp_close` entre les deux laisserait un journal orphelin.
fn suivre_diagnostic(
    state: &RdpStore,
    id: u64,
    pid: Option<u32>,
    flux: tokio::process::ChildStderr,
) -> bool {
    let journal = std::sync::Arc::new(Mutex::new(std::collections::VecDeque::new()));
    let fini = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let enfants = state.inner.verrou();
        if enfants.get(&id).is_none_or(|c| c.id() != pid) {
            return false;
        }
        state.journaux.verrou().insert(id, journal.clone());
        state.journaux_finis.verrou().insert(id, fini.clone());
    }
    tokio::spawn(async move {
        let mut sorties = BufReader::new(flux).lines();
        while let Ok(Some(l)) = sorties.next_line().await {
            let mut g = journal.verrou();
            if g.len() == JOURNAL_MAX {
                g.pop_front();
            }
            g.push_back(l);
        }
        fini.store(true, std::sync::atomic::Ordering::Release);
    });
    true
}

/// Lit l'annonce « PORT JETON » que le sidecar imprime quand il est prêt.
///
/// S'il s'arrête avant (authentification, TLS, NLA…), on remonte la dernière
/// ligne de son diagnostic plutôt qu'un message générique.
/// Les lignes de la sortie standard du sidecar qui suivent l'annonce.
type SuiteSortie = tokio::io::Lines<BufReader<tokio::process::ChildStdout>>;

async fn lire_annonce(
    stdout: tokio::process::ChildStdout,
    stderr: &mut tokio::process::ChildStderr,
) -> Result<(u16, String, SuiteSortie), String> {
    let mut lines = BufReader::new(stdout).lines();
    let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? else {
        let mut diag = String::new();
        let _ = stderr.read_to_string(&mut diag).await;
        return Err(message_arret(&diag));
    };
    let (port, jeton) = analyser_annonce(&line)?;
    Ok((port, jeton, lines))
}

/// Analyse la ligne « PORT JETON » émise par le sidecar. Pure et testée : c'est
/// par elle que passe l'ouverture d'une session : un port hors `u16` ou un jeton
/// manquant doivent être rejetés clairement, pas produire une connexion sans
/// authentification.
fn analyser_annonce(ligne: &str) -> Result<(u16, String), String> {
    let mut it = ligne.split_whitespace();
    let port = it
        .next()
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| "Port WebSocket illisible.".to_owned())?;
    let token = it
        .next()
        .map(str::to_owned)
        .ok_or_else(|| "Jeton WebSocket manquant.".to_owned())?;
    Ok((port, token))
}

/// Message d'erreur quand le sidecar s'arrête sans annoncer de port : on remonte
/// la DERNIÈRE ligne de son diagnostic (« authentification refusée », « TLS »…)
/// plutôt qu'un générique, seul moyen pour l'utilisateur d'apprendre la cause.
fn message_arret(diag: &str) -> String {
    let diag = diag.trim();
    // Une erreur du processus commence par « Error: » et peut tenir sur
    // plusieurs lignes (un certificat qui change en fait cinq, empreintes
    // comprises) : on la rend entière, pas seulement sa dernière ligne.
    // Seul un « Error: » en début de ligne ouvre le bloc : celui qu'un texte
    // du serveur porterait au milieu d'une ligne n'en fait pas commencer un,
    // et un marqueur qui le suivrait ne se retrouve pas en tête du message.
    let debut = diag
        .match_indices("Error: ")
        .map(|(i, _)| i)
        .filter(|&i| i == 0 || diag[..i].ends_with('\n'))
        .last();
    if let Some(debut) = debut {
        let bloc = diag[debut + "Error: ".len()..].trim();
        if !bloc.is_empty() {
            return bloc.to_owned();
        }
    }
    let msg = diag.lines().last().unwrap_or("").trim();
    if msg.is_empty() {
        ARRET_MUET.to_owned()
    } else {
        msg.to_owned()
    }
}

/// Le message d'un sidecar arrêté sans rien écrire, que `ouvrir_avec` précise
/// par son code de sortie quand il l'obtient.
const ARRET_MUET: &str = "Le sidecar RDP s'est arrêté sans se connecter.";

/// Le statut de sortie de NOTRE enfant, attendu au plus une seconde ; l'enfant
/// mort est alors retiré du magasin. `None` s'il vit encore, s'il n'est plus le
/// nôtre (onglet fermé, ouverture plus récente sous le même identifiant) ou
/// s'il est illisible.
async fn code_de_sortie(
    state: &RdpStore,
    id: u64,
    pid: Option<u32>,
) -> Option<std::process::ExitStatus> {
    for _ in 0..20 {
        {
            let mut inner = state.inner.verrou();
            let enfant = inner.get_mut(&id).filter(|c| c.id() == pid)?;
            if let Ok(Some(statut)) = enfant.try_wait() {
                inner.remove(&id);
                return Some(statut);
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    None
}

/// Ce que dit le code de sortie d'un sidecar mort sans un mot.
///
/// Un processus refusé par le chargeur (DLL VCRUNTIME140 absente,
/// 0xC0000135) meurt sans écrire : son code est la seule cause lisible.
/// Sous Windows, ce sont des NTSTATUS ; sous
/// Linux, 127 est le code du chargeur dynamique qui ne trouve pas une
/// bibliothèque, et un signal dit qui a arrêté le processus.
fn expliquer_code_de_sortie(statut: std::process::ExitStatus) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        if let Some(signal) = statut.signal() {
            return format!("{ARRET_MUET} Il a été arrêté par le signal {signal}.");
        }
    }
    let Some(code) = statut.code() else {
        return ARRET_MUET.to_owned();
    };
    // Les NTSTATUS se lisent en hexadécimal non signé, comme Windows les écrit.
    let brut = u32::from_ne_bytes(code.to_ne_bytes());
    let cause = match brut {
        0xC000_0135 => {
            Some("une bibliothèque (DLL) dont il dépend est introuvable sur cet ordinateur")
        }
        0xC000_007B => Some("Windows refuse son image (architecture ou fichier abîmé)"),
        0xC000_0142 => Some("l'initialisation d'une bibliothèque (DLL) a échoué"),
        0xC000_0428 => Some("Windows a refusé sa signature"),
        127 if cfg!(unix) => {
            Some("le système n'a pas trouvé une bibliothèque partagée dont il dépend")
        }
        _ => None,
    };
    match cause {
        Some(c) if brut > 0xFFFF => format!("{ARRET_MUET} Au lancement, {c} (code 0x{brut:08X})."),
        Some(c) => format!("{ARRET_MUET} Au lancement, {c} (code {code})."),
        None if brut > 0xFFFF => format!("{ARRET_MUET} Code de sortie 0x{brut:08X}."),
        None => format!("{ARRET_MUET} Code de sortie {code}."),
    }
}

/// Les accords « toujours » donnés pour cette ouverture, pas encore inscrits
/// dans la fiche : ils ne le seront que si le sidecar annonce la session
/// ouverte dans le mode consenti (voir `suivre_sortie`).
#[derive(Debug, Default)]
pub(crate) struct AInscrire {
    /// Sécurité RDP standard : hôte, port, utilisateur.
    standard: Option<(String, u16, String)>,
    /// VNC en clair : hôte, port.
    vnc_clair: Option<(String, u16)>,
}

/// Lit la sortie standard du sidecar après l'annonce, jusqu'à sa fin.
///
/// Elle porte les lots de fichiers que le distant a copiés (`FICHIERS
/// <json>`), que la boîte native de consentement montre. La lire jusqu'au
/// bout garde aussi le tube ouvert, sans quoi l'écriture du sidecar
/// échouerait. Un état neuf par sidecar : celui d'un sidecar remplacé n'est
/// plus lu (même règle que le journal), et rien ne s'inscrit pour un onglet dont l'enfant n'est plus
/// `pid` (vérifié sous le verrou des enfants, comme `suivre_diagnostic`).
fn suivre_sortie(
    state: &RdpStore,
    id: u64,
    pid: Option<u32>,
    hote: &str,
    mut lignes: SuiteSortie,
    a_inscrire: AInscrire,
    emetteur: Emetteur,
) -> bool {
    let sortie = std::sync::Arc::new(Mutex::new(rdp_reception::Sortie {
        hote: hote.to_owned(),
        lot: None,
        accord_a_inscrire: a_inscrire.standard,
        vnc_clair_a_inscrire: a_inscrire.vnc_clair,
    }));
    {
        let enfants = state.inner.verrou();
        if enfants.get(&id).is_none_or(|c| c.id() != pid) {
            return false;
        }
        state.sorties.verrou().insert(id, sortie.clone());
    }
    tokio::spawn(async move {
        while let Ok(Some(l)) = lignes.next_line().await {
            if let Some(lot) = rdp_reception::lot_depuis_ligne(&l) {
                sortie.verrou().lot = Some(lot);
            } else if l == rdp_standard::SESSION_OUVERTE {
                // La session est ouverte en sécurité standard, sous la clé
                // épinglée : c'est maintenant, et seulement maintenant, qu'un
                // accord « toujours pour cet hôte » entre dans la fiche. Pris
                // une fois : une reprise de la session ne le rejoue pas.
                let a_inscrire = sortie.verrou().accord_a_inscrire.take();
                if let Some((hote, port, utilisateur)) = a_inscrire {
                    let issue = tokio::task::spawn_blocking(move || {
                        inscrire_securite_standard(&hote, port, &utilisateur, true)
                    })
                    .await;
                    signaler_si_non_inscrit(&emetteur, "sécurité RDP standard", issue);
                }
            } else if l == vnc_clair::SESSION_OUVERTE {
                // La session VNC est ouverte en clair, hors boucle locale :
                // même instant d'inscription, même prise unique.
                let a_inscrire = sortie.verrou().vnc_clair_a_inscrire.take();
                if let Some((hote, port)) = a_inscrire {
                    let issue =
                        tokio::task::spawn_blocking(move || inscrire_vnc_clair(&hote, port, true))
                            .await;
                    signaler_si_non_inscrit(&emetteur, "VNC en clair", issue);
                }
            } else if l == "FICHIERS_CADUC" {
                // Le distant a changé son presse-papiers : plus rien à
                // proposer.
                sortie.verrou().lot = None;
            }
        }
    });
    true
}

/// Ce qui prévient la page qu'un accord « toujours » n'a pas pu s'inscrire.
pub(crate) type Emetteur = Box<dyn Fn(String) + Send + Sync>;

/// L'émetteur de l'onglet `id` : l'événement `rdp-accord-non-inscrit`.
fn emetteur_accords<R: tauri::Runtime>(app: &tauri::AppHandle<R>, id: u64) -> Emetteur {
    let app = app.clone();
    Box::new(move |message| {
        crate::commands::emettre(
            &app,
            "rdp-accord-non-inscrit",
            serde_json::json!({ "id": id, "message": message }),
        );
    })
}

/// Un accord « toujours » qui ne s'est pas inscrit dans la fiche (fichier en
/// lecture seule, disque plein, fiche renommée entre-temps) se dit : au
/// journal de l'application, avec sa cause, et à la page, qui l'affiche. Sans
/// cela la question reviendrait à la connexion suivante sans explication.
/// Rend le message, s'il y en a un.
fn signaler_si_non_inscrit(
    emetteur: &Emetteur,
    quoi: &str,
    issue: Result<Result<usize, String>, tokio::task::JoinError>,
) -> Option<String> {
    let cause = match issue {
        Ok(Ok(n)) if n > 0 => return None,
        Ok(Ok(_)) => "aucune fiche ne correspond plus à ce bureau".to_owned(),
        Ok(Err(e)) => e,
        Err(e) => format!("tâche interrompue : {e}"),
    };
    tracing::warn!("accord « {quoi} » non inscrit dans la fiche : {cause}");
    let message = format!(
        "L'accord « toujours » ({quoi}) n'a pas pu être retenu dans la fiche du bureau : \
         {cause}. La question reviendra à la prochaine connexion."
    );
    emetteur(message.clone());
    Some(message)
}

/// Le lot en attente de l'onglet `id` et l'hôte de sa session.
fn lot_en_attente(state: &RdpStore, id: u64) -> Option<(rdp_reception::Lot, String)> {
    let sortie = state.sorties.verrou().get(&id).cloned()?;
    let g = sortie.verrou();
    Some((g.lot.clone()?, g.hote.clone()))
}

/// Consomme le lot `lot` de l'onglet `id` s'il est toujours le dernier
/// annoncé : un accord ne sert qu'une fois, et pas pour une copie que le
/// distant a remplacée pendant que la boîte était ouverte.
fn prendre_lot(state: &RdpStore, id: u64, lot: u64) -> bool {
    let Some(sortie) = state.sorties.verrou().get(&id).cloned() else {
        return false;
    };
    let mut g = sortie.verrou();
    if g.lot.as_ref().is_some_and(|l| l.numero == lot) {
        g.lot = None;
        true
    } else {
        false
    }
}

/// Écrit l'accord du lot `lot` (numéro et empreinte), à recevoir dans `dossier`, sur l'entrée
/// standard du sidecar de l'onglet `id`.
pub(crate) async fn accorder(
    state: &RdpStore,
    id: u64,
    lot: &rdp_reception::Lot,
    dossier: &std::path::Path,
) -> Result<(), String> {
    use tokio::io::AsyncWriteExt as _;
    let ligne = rdp_reception::ligne_accord(lot, dossier).ok_or_else(|| {
        format!(
            "Le dossier {} ne peut pas être transmis au processus de bureau distant.",
            dossier.display()
        )
    })?;
    let mut stdins = state.stdins.lock().await;
    let stdin = stdins
        .get_mut(&id)
        .ok_or("La session de bureau distant est fermée.")?;
    let envoi = async {
        stdin.write_all(ligne.as_bytes()).await?;
        stdin.flush().await
    };
    envoi
        .await
        .map_err(|e| format!("Accord non transmis au processus de bureau distant : {e}"))
}

/// [`accorder`], et si l'accord ne part pas, retire le dossier neuf du lot,
/// encore vide.
pub(crate) async fn accorder_ou_retirer(
    state: &RdpStore,
    id: u64,
    lot: &rdp_reception::Lot,
    dossier: &std::path::Path,
) -> Result<(), String> {
    let issue = accorder(state, id, lot, dossier).await;
    if issue.is_err() {
        let _ = tokio::fs::remove_dir(dossier).await;
    }
    issue
}

/// Recevoir les fichiers que le distant a copiés : la boîte native montre la
/// liste (noms, nombre, taille, destination) et, sur « Recevoir » seulement,
/// le dossier du lot est créé et l'accord écrit au sidecar. Rend `true` si
/// l'utilisateur a accepté ; la page envoie alors son `[16]`, simple signal
/// de départ. Native et non dans la page : un script de la webview peut
/// appeler cette commande, pas répondre à la boîte à la place de
/// l'utilisateur.
#[tauri::command]
pub async fn rdp_recevoir_fichiers<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    id: u64,
    anglais: Option<bool>,
) -> Result<bool, String> {
    use tauri::Manager as _;
    use tauri_plugin_dialog::{DialogExt as _, MessageDialogKind};
    let state = app.state::<RdpStore>();
    let (lot, hote) = lot_en_attente(&state, id).ok_or("Aucun fichier distant à recevoir.")?;
    let mut garde = reserver_boite(
        &state,
        &format!("réception {hote}"),
        std::time::Instant::now(),
    )?;
    let base = crate::commands::bloquant(rdp_reception::base_reception).await?;
    let (titre, texte, oui, non) =
        rdp_reception::texte_consentement(&lot, &hote, &base.join("Avash"), anglais == Some(true));
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .message(texte_de_boite(&texte))
        .title(titre)
        .kind(MessageDialogKind::Info)
        .buttons(boutons_consentement(&oui, &non, anglais == Some(true)))
        .show_with_result(move |r| {
            let _ = tx.send(r);
        });
    let accord = rx.await.is_ok_and(|r| accepte(&r, &oui));
    if !accord {
        garde.refusee();
        return Ok(false);
    }
    if !prendre_lot(&state, id, lot.numero) {
        return Err(
            "La copie du bureau distant a changé pendant la confirmation : recommencez.".to_owned(),
        );
    }
    let secondes = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let dossier = crate::commands::bloquant(move || {
        rdp_reception::creer_dossier_de_lot(&base, &hote, secondes)
    })
    .await?;
    accorder_ou_retirer(&state, id, &lot, &dossier).await?;
    retenir_dossier_recu(&state, dossier);
    Ok(true)
}

/// Nombre de lignes de diagnostic gardées par session. De quoi expliquer une
/// fin de session sans laisser un serveur bavard remplir la mémoire.
const JOURNAL_MAX: usize = 32;

/// Les journaux de toutes les sessions, pour le diagnostic exporté : l'identifiant
/// de session et ses dernières lignes, dans l'ordre des identifiants.
pub(crate) fn journaux(state: &RdpStore) -> Vec<(u64, String)> {
    let mut tous: Vec<(u64, String)> = state
        .journaux
        .verrou()
        .iter()
        .map(|(id, j)| {
            let lignes: Vec<String> = j.verrou().iter().cloned().collect();
            (*id, lignes.join("\n"))
        })
        .collect();
    tous.sort_by_key(|(id, _)| *id);
    tous
}

/// Dernières lignes écrites par le sidecar d'une session.
///
/// L'interface les joint au message de fermeture : sans elles, un onglet RDP
/// qui meurt en cours de route ne dit rien de la raison.
///
/// `attendre_fin` : attendre, au plus `ATTENTE_FIN_JOURNAL`, que le sidecar ait
/// fini d'écrire : la ligne « Error: … » d'une fin en erreur s'écrit au retour
/// de `main`, après la fermeture de la WebSocket, et une lecture immédiate (ou
/// un `rdp_close` juste après) la manquerait.
#[tauri::command]
pub async fn rdp_diagnostic(
    state: tauri::State<'_, RdpStore>,
    id: u64,
    attendre_fin: Option<bool>,
) -> Result<String, String> {
    if attendre_fin == Some(true) {
        let fini = state.journaux_finis.verrou().get(&id).cloned();
        if let Some(fini) = fini {
            let limite = std::time::Instant::now() + ATTENTE_FIN_JOURNAL;
            while !fini.load(std::sync::atomic::Ordering::Acquire)
                && std::time::Instant::now() < limite
            {
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        }
    }
    Ok(lire_journal(&state, id))
}

/// Le temps qu'un sidecar dont la WebSocket s'est fermée met, au plus, à écrire
/// sa raison et à sortir. Au-delà, on lit ce qu'il y a.
const ATTENTE_FIN_JOURNAL: std::time::Duration = std::time::Duration::from_secs(2);

fn lire_journal(state: &RdpStore, id: u64) -> String {
    state
        .journaux
        .verrou()
        .get(&id)
        .map_or_default(|j| j.verrou().iter().cloned().collect::<Vec<_>>().join("\n"))
}

/// Message d'annulation volontaire : le front le reconnaît pour ne pas
/// présenter une fermeture d'onglet comme un échec de connexion.
pub const CONNEXION_ANNULEE: &str = "[AVASH_RDP_ANNULE]";

/// Le serveur ne sait pas faire de NLA. L'interface le reconnaît pour proposer
/// de se connecter quand même, en expliquant ce que cela coûte. Doit rester
/// identique au marqueur émis par le processus RDP.
pub const NLA_INDISPONIBLE: &str = "[AVASH_RDP_SANS_NLA]";

/// Le serveur ne propose que la sécurité RDP standard (RC4, serveur non
/// authentifié). L'interface le reconnaît pour expliquer ce que cela coûte et
/// demander s'il faut continuer. Doit rester identique au marqueur émis par le
/// processus RDP (`securite_standard::MARQUEUR`).
pub const SECURITE_STANDARD_SEULE: &str = "[AVASH_RDP_SECURITE_STANDARD]";

/// Tue le sidecar enregistré sous `id` et rend le message d'erreur tel quel.
///
/// `tokio::process::Command` ne tue pas l'enfant à la libération : sans cela,
/// une sortie en erreur après le `spawn` abandonnerait un processus vivant.
/// L'entrée standard gardée pour les désignations part avec lui.
async fn tuer(state: &RdpStore, id: u64, msg: String) -> String {
    if let Some(mut child) = state.inner.verrou().remove(&id) {
        let _ = child.start_kill();
    }
    state.journaux.verrou().remove(&id);
    state.journaux_finis.verrou().remove(&id);
    state.sorties.verrou().remove(&id);
    state.stdins.lock().await.remove(&id);
    msg
}

/// Ouvre dans le gestionnaire de fichiers le dossier où des fichiers venus
/// d'un bureau distant ont été reçus. Le chemin vient du processus RDP, par
/// l'interface : on n'ouvre qu'un dossier qui existe, jamais un fichier (un
/// fichier reçu ne doit pas s'exécuter d'un clic sur une notification).
#[tauri::command]
pub async fn rdp_ouvrir_dossier(
    state: tauri::State<'_, RdpStore>,
    chemin: String,
) -> Result<(), String> {
    let p = dossier_ouvrable(&state, &chemin)?;
    crate::commands::bloquant(move || {
        if !p.is_dir() {
            return Err(format!("{} n'est pas un dossier existant.", p.display()));
        }
        open::that(&p).map_err(|e| format!("Ouverture impossible : {e}"))
    })
    .await
}

/// Le dossier que `rdp_ouvrir_dossier` accepte de confier au gestionnaire de
/// fichiers, ou le refus : un dossier de réception que l'application a
/// elle-même créé pour un lot accordé, tel quel.
///
/// Jamais un dossier que la page nomme (`~/.ssh`, un partage réseau qui
/// déclenche une connexion sortante, un dossier piégé de `.desktop`).
fn dossier_ouvrable(state: &RdpStore, chemin: &str) -> Result<std::path::PathBuf, String> {
    let p = std::path::PathBuf::from(chemin);
    if !state.dossiers_recus.verrou().contains(&p) {
        return Err(format!(
            "{chemin} n'est pas un dossier de réception créé par Avash."
        ));
    }
    Ok(p)
}

/// Dossiers de réception retenus pour `rdp_ouvrir_dossier`, au plus : les
/// plus anciens sortent de la liste.
const DOSSIERS_RECUS_MAX: usize = 64;

/// Retient un dossier de réception que l'application vient de créer.
fn retenir_dossier_recu(state: &RdpStore, dossier: std::path::PathBuf) {
    let mut g = state.dossiers_recus.verrou();
    if g.len() == DOSSIERS_RECUS_MAX {
        g.remove(0);
    }
    g.push(dossier);
}

/// Délai laissé au processus RDP pour sortir de lui-même une fois son entrée
/// standard fermée, avant d'être tué.
const DELAI_SORTIE_PROPRE: std::time::Duration = std::time::Duration::from_secs(1);

/// Arrête un processus RDP dont l'onglet se ferme : son entrée standard est
/// fermée, ce qui le fait sortir de lui-même après avoir retiré ses fichiers
/// temporaires (`.part`) ; passé `DELAI_SORTIE_PROPRE`, il est tué. Sans
/// entrée standard à fermer, il est tué aussitôt.
///
/// L'attente se fait sur un fil à part : `rdp_close` rend la main tout de
/// suite, et un processus qui ne sort pas ne bloque rien.
fn arreter(mut enfant: Child, entree: Option<tokio::process::ChildStdin>) {
    let Some(entree) = entree else {
        let _ = enfant.start_kill();
        return;
    };
    drop(entree);
    let lance = std::thread::Builder::new()
        .name("avash-rdp-arret".into())
        .spawn(move || {
            let fin = std::time::Instant::now() + DELAI_SORTIE_PROPRE;
            while std::time::Instant::now() < fin {
                if !matches!(enfant.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let _ = enfant.start_kill();
        });
    // Fil refusé par le système : la fermeture, et l'enfant qu'elle tient,
    // sont libérées ici ; `kill_on_drop` le tue.
    drop(lance);
}

#[tauri::command]
pub fn rdp_close(state: tauri::State<'_, RdpStore>, id: u64) -> Result<(), String> {
    if let Some(child) = state.inner.verrou().remove(&id) {
        // Commande synchrone : un « try » sur le verrou tokio suffit, l'entrée
        // standard n'est tenue que le temps d'une annonce. Prise, elle part
        // avec le processus, tué sans délai.
        let entree = state
            .stdins
            .try_lock()
            .ok()
            .and_then(|mut stdins| stdins.remove(&id));
        arreter(child, entree);
    }
    state.journaux.verrou().remove(&id);
    state.journaux_finis.verrou().remove(&id);
    state.sorties.verrou().remove(&id);
    state.questions_standard.verrou().remove(&id);
    state.questions_vnc_clair.verrou().remove(&id);
    Ok(())
}

// ---------- Connexions RDP enregistrées ----------

use avash::rdphost::{self, RdpHost};

#[tauri::command(async)]
pub fn rdp_hosts() -> Result<Vec<RdpHost>, String> {
    rdphost::load_hosts().map_err(|e| e.to_string())
}

/// Un bureau autre que celui d'`id_exclu` utilise-t-il encore ce compte de
/// trousseau ?
///
/// Le compte dérive de `protocole:user@host:port`, jamais de l'`id` du bureau :
/// deux bureaux vers le même serveur (que l'import repère lui-même comme
/// doublons) partagent l'entrée. Avant d'oublier ou de déplacer le secret, on
/// vérifie qu'aucun autre bureau ne le réclame.
#[must_use]
fn compte_encore_utilise(hosts: &[RdpHost], id_exclu: &str, compte: &str) -> bool {
    hosts
        .iter()
        .filter(|h| h.id != id_exclu)
        .any(|h| h.compte_trousseau() == compte)
}

/// Les choix indépendants transmis au processus RDP, chacun sous décision de
/// l'utilisateur ou de la palette. Un seul objet plutôt que quatre booléens
/// positionnels : deux d'entre eux ne peuvent plus s'intervertir sans que ça
/// se voie, ni dans l'appel ni dans le JSON venu du front (`options`).
// Quatre choix binaires réellement indépendants, chacun nommé : un type par
// choix n'apporterait qu'une couche, et un jeu de drapeaux resterait des bools.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    /// L'utilisateur a accepté de se passer d'authentification réseau.
    pub sans_nla: bool,
    /// L'utilisateur a accepté les suites TLS héritées du système.
    pub tls_herite: bool,
    /// Le serveur parle RFB (VNC) plutôt que RDP.
    pub vnc: bool,
    /// Le son du bureau distant est coupé dans la palette.
    pub sans_son: bool,
    /// Le partage du presse-papiers est coupé. Passé au lancement, il vaut dès
    /// la première connexion et pour chaque reprise, avant le message `[12]`
    /// de la page. Absent du JSON, il vaut « non coupé ».
    #[serde(default)]
    pub sans_presse_papiers: bool,
}

/// Les options du sidecar, dans l'ordre : chacune n'apparaît que demandée.
fn drapeaux(options: Options, partage: Option<&str>) -> Vec<String> {
    let Options {
        sans_nla,
        tls_herite,
        vnc,
        sans_son,
        sans_presse_papiers,
    } = options;
    let mut v = Vec::new();
    if sans_nla {
        v.push("--sans-nla".to_owned());
    }
    if tls_herite {
        v.push("--tls-herite".to_owned());
    }
    if vnc {
        v.push("--vnc".to_owned());
    }
    if sans_son {
        v.push("--sans-son".to_owned());
    }
    if sans_presse_papiers {
        v.push("--sans-presse-papiers".to_owned());
    }
    if let Some(p) = partage {
        v.push("--lecteur".to_owned());
        v.push(p.to_owned());
    }
    v
}

/// Annonce des chemins désignés par l'utilisateur à un sidecar, une ligne
/// `AUTORISE <chemin>` par chemin. Un chemin qui porte lui-même un saut de
/// ligne ne peut pas s'écrire sur ce protocole ligne à ligne : il n'est pas
/// annoncé, donc jamais offert, ce qui est le côté sûr.
pub(crate) async fn annoncer_dans(
    puits: &mut (impl tokio::io::AsyncWrite + Unpin),
    chemins: &[std::path::PathBuf],
) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt as _;
    for chemin in chemins {
        let texte = chemin.to_string_lossy();
        if texte.contains(['\n', '\r']) {
            continue;
        }
        puits
            .write_all(format!("AUTORISE {texte}\n").as_bytes())
            .await?;
    }
    puits.flush().await
}

/// Annonce des chemins désignés à tous les sidecars en cours. Un sidecar dont
/// l'entrée standard ne répond plus est en train de mourir : son entrée est
/// retirée, `rdp_close` fera le reste.
pub(crate) async fn annoncer_designations(store: &RdpStore, chemins: &[std::path::PathBuf]) {
    if chemins.is_empty() {
        return;
    }
    let mut stdins = store.stdins.lock().await;
    let mut morts = Vec::new();
    for (id, stdin) in stdins.iter_mut() {
        if annoncer_dans(stdin, chemins).await.is_err() {
            morts.push(*id);
        }
    }
    for id in morts {
        stdins.remove(&id);
    }
}

#[cfg(test)]
mod tests_designations {
    use super::annoncer_dans;
    use std::path::PathBuf;

    /// Le format que lit le sidecar (`fichiers::designation_depuis_ligne`) :
    /// une ligne par chemin, préfixée. Un chemin qui contient un saut de ligne
    /// casserait le protocole : il est tu, jamais tronqué ni découpé.
    #[tokio::test]
    async fn les_designations_partent_une_par_ligne() {
        let mut puits: Vec<u8> = Vec::new();
        annoncer_dans(
            &mut puits,
            &[
                PathBuf::from("/home/a/rapport.pdf"),
                PathBuf::from("/home/a/piège\nAUTORISE /etc/shadow"),
                PathBuf::from("/home/a/photos"),
            ],
        )
        .await
        .unwrap();
        assert_eq!(
            String::from_utf8(puits).unwrap(),
            "AUTORISE /home/a/rapport.pdf\nAUTORISE /home/a/photos\n"
        );
    }
}

#[cfg(test)]
mod tests_drapeaux {
    use super::{drapeaux, Options};

    /// Un `options` sans le champ du
    /// presse-papiers (scénario de test) reste lisible, partage
    /// non coupé ; avec, il est lu.
    #[test]
    fn le_partage_coupe_se_lit_des_options_du_front() {
        let sans: Options = serde_json::from_str(
            r#"{"sansNla":false,"tlsHerite":false,"vnc":false,"sansSon":false}"#,
        )
        .unwrap();
        assert!(!sans.sans_presse_papiers);
        let coupe: Options = serde_json::from_str(
            r#"{"sansNla":false,"tlsHerite":false,"vnc":false,"sansSon":false,"sansPressePapiers":true}"#,
        )
        .unwrap();
        assert_eq!(drapeaux(coupe, None), ["--sans-presse-papiers"]);
    }

    /// Rien de demandé, rien de passé ; tout demandé, tout passé, le dossier
    /// après son drapeau.
    #[test]
    fn les_drapeaux_du_sidecar_suivent_les_options() {
        assert_eq!(drapeaux(Options::default(), None), [] as [String; 0]);
        let tout = Options {
            sans_nla: true,
            tls_herite: true,
            vnc: true,
            sans_son: true,
            sans_presse_papiers: true,
        };
        assert_eq!(
            drapeaux(tout, Some("/srv/partage")),
            [
                "--sans-nla",
                "--tls-herite",
                "--vnc",
                "--sans-son",
                "--sans-presse-papiers",
                "--lecteur",
                "/srv/partage"
            ]
        );
        let sans_son = Options {
            sans_son: true,
            ..Options::default()
        };
        assert_eq!(drapeaux(sans_son, None), ["--sans-son"]);
        // Le TLS hérité seul, sans renoncer à NLA : les deux choix sont distincts.
        let herite = Options {
            tls_herite: true,
            ..Options::default()
        };
        assert_eq!(drapeaux(herite, None), ["--tls-herite"]);
    }

    /// L'accord pour la sécurité RDP standard se donne dans une boîte native, côté Rust : la page ne
    /// peut pas le passer elle-même à `rdp_open`. Un script de la webview
    /// qui pose `securiteStandard` dans ses options n'obtient rien.
    #[test]
    fn la_page_ne_peut_pas_passer_l_accord_de_securite_standard() {
        let forge: Options = serde_json::from_str(
            r#"{"sansNla":false,"tlsHerite":false,"vnc":false,"sansSon":false,"securiteStandard":true,"securiteStandardMemorisee":true}"#,
        )
        .unwrap();
        let passes = drapeaux(forge, None);
        assert!(
            !passes
                .iter()
                .any(|d| d.starts_with("--securite-rdp-standard")),
            "la page a fait passer l'accord au processus RDP : {passes:?}"
        );
    }

    /// Même règle pour le VNC en clair : aucun champ des options ne le porte,
    /// et un script de la webview qui en invente un n'obtient rien.
    #[test]
    fn la_page_ne_peut_pas_passer_l_accord_au_vnc_en_clair() {
        let forge: Options = serde_json::from_str(
            r#"{"sansNla":false,"tlsHerite":false,"vnc":true,"sansSon":false,"vncClair":true,"vncClairMemorise":true}"#,
        )
        .unwrap();
        assert_eq!(drapeaux(forge, None), ["--vnc"]);
    }

    /// Le marqueur est un contrat entre trois programmes (processus RDP,
    /// natif, page) : sa valeur ne bouge pas.
    #[test]
    fn le_marqueur_de_securite_standard_est_celui_du_processus_rdp() {
        assert_eq!(
            super::SECURITE_STANDARD_SEULE,
            "[AVASH_RDP_SECURITE_STANDARD]"
        );
    }
}

/// Le dossier partagé tel que l'interface le donne : vide vaut « rien », et
/// tout le reste doit être un dossier existant, en chemin absolu.
fn dossier_partage(partage: Option<String>) -> Result<Option<String>, String> {
    let partage = partage
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty());
    if let Some(p) = &partage {
        let chemin = std::path::Path::new(p);
        if !chemin.is_absolute() || !chemin.is_dir() {
            return Err(format!(
                "Le dossier à partager n'existe pas ou n'est pas un chemin absolu : {p}"
            ));
        }
    }
    Ok(partage)
}

/// Ce que `rdp_host_save` rend au front : la fiche enregistrée, et ce qui
/// n'a pas suivi (le mot de passe mémorisé, trousseau en panne).
#[derive(Debug, serde::Serialize)]
pub struct FicheEnregistree {
    #[serde(flatten)]
    pub fiche: RdpHost,
    /// Le bureau est enregistré, mais ceci n'a pas pu se faire.
    pub avertissement: Option<String>,
}

/// Crée (`id` absent) ou modifie une connexion RDP enregistrée.
///
/// `protocole` : « rdp » (défaut) ou « vnc ».
///
/// Si le compte du trousseau change (hôte, port, utilisateur ou protocole),
/// le mot de passe mémorisé suit la fiche, sauf `reprendre_mot_de_passe:
/// false` (l'utilisateur vient d'en saisir un). S'il partirait vers un autre
/// serveur (hôte, port ou protocole changés), seulement après l'accord donné
/// dans une boîte native : la page ne choisit ni l'ancien compte ni le
/// nouveau, le natif les tient de la fiche enregistrée et de celle-ci.
// Une commande Tauri reflète les champs de la fiche, un par argument.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn rdp_host_save<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    id: Option<String>,
    name: String,
    host: String,
    port: u16,
    user: String,
    width: u16,
    height: u16,
    folder: Option<String>,
    protocole: Option<String>,
    partage: Option<String>,
    reprendre_mot_de_passe: Option<bool>,
    anglais: Option<bool>,
) -> Result<FicheEnregistree, String> {
    use tauri::Manager as _;
    let (fiche, ancienne) = enregistrer_fiche(
        &app.state::<crate::commands::ChoixLocaux>(),
        id,
        name,
        host,
        port,
        user,
        width,
        height,
        folder,
        protocole,
        partage,
    )?;
    let avertissement = match ancienne {
        Some(ancienne) if reprendre_mot_de_passe != Some(false) => {
            suivre_mot_de_passe(&app, &ancienne, &fiche, anglais == Some(true))
                .await
                .err()
        }
        _ => None,
    };
    Ok(FicheEnregistree {
        fiche,
        avertissement,
    })
}

/// L'enregistrement de la fiche, sans le trousseau. Rend la fiche
/// enregistrée et celle qu'elle remplace, s'il y en avait une.
// Les champs de la fiche, un par argument, comme la commande.
#[allow(clippy::too_many_arguments)]
pub(crate) fn enregistrer_fiche(
    choix: &crate::commands::ChoixLocaux,
    id: Option<String>,
    name: String,
    host: String,
    port: u16,
    user: String,
    width: u16,
    height: u16,
    folder: Option<String>,
    protocole: Option<String>,
    partage: Option<String>,
) -> Result<(RdpHost, Option<RdpHost>), String> {
    let mut h = RdpHost::new(&name, &host, port, &user, width, height)
        .en(rdphost::Protocole::depuis(protocole.as_deref()));
    if let Some(id) = id.filter(|i| !i.is_empty()) {
        h.id = id;
    }
    h.folder = avash::folders::normalize(&folder.unwrap_or_default());
    // Le dossier partagé est vérifié à l'enregistrement, pas seulement à la
    // connexion : une faute de frappe se voit tout de suite, dans la fiche.
    h.partage = dossier_partage(partage)?;
    let ancienne = rdphost::load_hosts_brut_from(&rdphost::hosts_path())
        .ok()
        .and_then(|tous| tous.into_iter().find(|x| x.id == h.id));
    // L'accord pour la sécurité RDP standard porte sur un serveur et un
    // compte : il survit à une modification qui n'y touche pas (renommer,
    // ranger, partager un dossier) et tombe dès que l'hôte, le port ou
    // l'utilisateur change. Il ne se DONNE jamais ici : la fiche ne reçoit
    // aucun argument pour cela, seule la boîte native l'inscrit.
    h.securite_standard = ancienne
        .as_ref()
        .is_some_and(|x| x.securite_standard && fiche_de(x, &h.host, h.port, &h.user));
    // Même règle pour l'accord au VNC en clair : il porte sur un serveur, et
    // tombe si l'hôte, le port ou le protocole change.
    h.vnc_clair = matches!(h.protocole, rdphost::Protocole::Vnc)
        && ancienne
            .as_ref()
            .is_some_and(|x| x.vnc_clair && fiche_vnc_de(x, &h.host, h.port));
    // « Sans NLA » et « TLS hérité » portent sur ce que le serveur sait
    // faire : ils survivent à une modification qui garde le serveur (même
    // hôte, même port, même protocole) et tombent sinon.
    if let Some(x) = ancienne.as_ref().filter(|x| meme_serveur(x, &h)) {
        h.sans_nla = x.sans_nla;
        h.tls_herite = x.tls_herite;
    }
    // Le dossier servi au bureau distant vient de la boîte de sélection
    // native (désigné pour un partage, et pour ce serveur s'il a déjà servi),
    // ou reste celui que la fiche portait déjà pour ce même serveur et ce
    // même compte : une chaîne libre de la page partagerait `~` entier avec
    // le serveur d'un script hostile, et un dossier ne suit pas une fiche
    // qu'on repointe vers un autre serveur sans être choisi de nouveau.
    if let Some(p) = &h.partage {
        let deja = ancienne
            .as_ref()
            .filter(|x| fiche_de(x, &h.host, h.port, &h.user))
            .and_then(|x| x.partage.as_deref());
        if deja != Some(p.as_str())
            && !choix.partage_pour(std::path::Path::new(p), (&h.host, h.port, &h.user))
        {
            return Err(format!(
                "Le dossier à partager « {p} » n'a pas été choisi par la boîte de sélection \
                 pour ce bureau : utilisez le bouton « Choisir… »."
            ));
        }
    }
    rdphost::upsert_host_in(&rdphost::hosts_path(), h.clone()).map_err(|e| e.to_string())?;
    Ok((h, ancienne))
}

/// Deux fiches visent-elles le même serveur (hôte, port, protocole) ?
fn meme_serveur(a: &RdpHost, b: &RdpHost) -> bool {
    a.protocole == b.protocole && a.host == b.host && a.port == b.port
}

/// Le compte d'une fiche tel que la boîte le montre.
fn libelle_compte(h: &RdpHost) -> String {
    let proto = match h.protocole {
        rdphost::Protocole::Rdp => "RDP",
        rdphost::Protocole::Vnc => "VNC",
    };
    if h.user.is_empty() {
        format!("{proto} {}:{}", h.host, h.port)
    } else {
        format!("{proto} {}@{}:{}", h.user, h.host, h.port)
    }
}

/// Fait suivre le mot de passe mémorisé de `ancienne` vers `fiche`, qui la
/// remplace. Rien si le compte ne change pas, s'il n'y a rien à déplacer, ou
/// si le nouveau compte porte déjà un secret (il appartient à ce serveur).
/// Vers un autre serveur, seulement après l'accord de la boîte native.
async fn suivre_mot_de_passe<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    ancienne: &RdpHost,
    fiche: &RdpHost,
    anglais: bool,
) -> Result<(), String> {
    let (ancien, nouveau) = (ancienne.compte_trousseau(), fiche.compte_trousseau());
    if ancien == nouveau {
        return Ok(());
    }
    let (a, n) = (ancien.clone(), nouveau.clone());
    let a_deplacer = crate::commands::bloquant(move || {
        let present = avash::secrets::charger(&a)
            .map_err(|e| mot_de_passe_non_deplace(&e))?
            .is_some();
        let occupe = avash::secrets::charger(&n)
            .map_err(|e| mot_de_passe_non_deplace(&e))?
            .is_some();
        Ok(present && !occupe)
    })
    .await?;
    if !a_deplacer {
        return Ok(());
    }
    if !meme_serveur(ancienne, fiche)
        && !crate::suivi_secret::consentir(
            app,
            &libelle_compte(ancienne),
            &libelle_compte(fiche),
            anglais,
        )
        .await
    {
        // Refusé : le secret reste sous l'ancien compte, la connexion
        // suivante redemandera le mot de passe.
        return Ok(());
    }
    crate::commands::bloquant(move || deplacer_mot_de_passe(&ancien, &nouveau)).await
}

fn mot_de_passe_non_deplace(e: &dyn std::fmt::Display) -> String {
    format!("Bureau enregistré, mais le mot de passe mémorisé n'a pas pu être déplacé : {e:#}")
}

/// Range un bureau RDP dans un dossier (déplacement).
#[tauri::command(async)]
pub fn rdp_host_set_folder(id: String, folder: String) -> Result<(), String> {
    // Liste brute : ranger un bureau ne doit pas effacer du fichier les autres
    // entrées invalides. `rdp_open` revalide, donc
    // toucher une entrée invalide existante est sans danger.
    let mut all =
        rdphost::load_hosts_brut_from(&rdphost::hosts_path()).map_err(|e| e.to_string())?;
    let norm = avash::folders::normalize(&folder);
    let h = all
        .iter_mut()
        .find(|h| h.id == id)
        .ok_or("Bureau RDP introuvable.")?;
    h.folder.clone_from(&norm);
    rdphost::save_hosts_to(&rdphost::hosts_path(), &all).map_err(|e| e.to_string())?;
    if !norm.is_empty() {
        avash::folders::create(&norm).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Supprime une connexion enregistrée et oublie son mot de passe. Rend un
/// avertissement si le bureau est supprimé mais que son mot de passe n'a pas
/// pu être oublié.
#[tauri::command]
pub async fn rdp_host_delete(id: String) -> Result<Option<String>, String> {
    crate::commands::bloquant(move || supprimer_bureau(&id)).await
}

fn supprimer_bureau(id: &str) -> Result<Option<String>, String> {
    // Compte du trousseau AVANT suppression : après, le bureau n'existe plus et
    // on ne saurait plus lequel oublier.
    let compte = rdphost::load_hosts().ok().and_then(|hosts| {
        hosts
            .iter()
            .find(|h| h.id == id)
            .map(RdpHost::compte_trousseau)
    });
    // On supprime d'abord, on n'oublie le secret qu'après le succès (comme côté
    // SSH : dans l'autre ordre, un échec perdrait quand même le mot de passe),
    // et seulement si aucun autre bureau vers le même user@host:port ne
    // partage ce compte.
    let restants =
        rdphost::remove_host_in(&rdphost::hosts_path(), id).map_err(|e| e.to_string())?;
    if let Some(compte) = compte {
        if !compte_encore_utilise(&restants, id, &compte) {
            // Le bureau est supprimé ; un trousseau qui refuse l'oubli laisse
            // le secret en place, ce que l'utilisateur doit savoir : un bureau
            // recréé vers la même cible le retrouverait.
            if let Err(e) = avash::secrets::forget(&compte) {
                tracing::warn!("secret non oublié après suppression d'un bureau : {e:#}");
                return Ok(Some(format!(
                    "Bureau supprimé, mais son mot de passe mémorisé n'a pas pu être oublié : {e:#}"
                )));
            }
        }
    }
    Ok(None)
}

/// Le compte du trousseau d'un bureau, d'après le protocole que le front
/// nomme (« rdp » par défaut, « vnc »).
fn compte(protocole: Option<&str>, user: &str, host: &str, port: u16) -> String {
    rdphost::keyring_account_pour(rdphost::Protocole::depuis(protocole), user, host, port)
}

#[tauri::command]
pub async fn rdp_password_save(
    host: String,
    port: u16,
    user: String,
    password: String,
    protocole: Option<String>,
) -> Result<(), String> {
    let password = zeroize::Zeroizing::new(password);
    // Même garde qu'à l'ouverture : un mot de passe à saut de
    // ligne dormirait au trousseau, puis `rdp_open` le relirait et l'écrirait
    // sur l'entrée standard du sidecar, désignations piégées comprises.
    mot_de_passe_transmissible(&password)?;
    let id = compte(protocole.as_deref(), &user, &host, port);
    crate::commands::bloquant(move || {
        avash::secrets::save(&id, &password).map_err(|e| format!("{e:#}"))
    })
    .await
}

#[tauri::command]
#[must_use]
/// Un mot de passe est-il mémorisé pour ce bureau ?
///
/// Ne renvoie **que** l'existence, jamais le secret : celui-ci reste côté natif
/// et n'entre pas dans le tas de la webview, comme pour SSH (`password_known`).
pub async fn rdp_password_known<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    host: String,
    port: u16,
    user: String,
    protocole: Option<String>,
) -> bool {
    let compte = compte(protocole.as_deref(), &user, &host, port);
    matches!(
        crate::commands::charger_secret(&app, compte).await,
        Ok(Some(_))
    )
}

/// Déplace le secret d'un compte vers un autre lors d'une modification de
/// bureau (`rdp_host_save`, qui tient les deux comptes de la fiche). Pas une
/// commande : la page ne choisit ni l'un ni l'autre.
///
/// Le secret ne quitte pas le processus natif. Un nouveau compte déjà pourvu
/// garde le sien (il appartient à ce serveur) ; un trousseau en panne le dit
/// au lieu de passer pour « rien à déplacer ».
fn deplacer_mot_de_passe(ancien: &str, nouveau: &str) -> Result<(), String> {
    let Some(secret) = avash::secrets::charger(ancien).map_err(|e| mot_de_passe_non_deplace(&e))?
    else {
        return Ok(()); // rien à déplacer
    };
    if avash::secrets::charger(nouveau)
        .map_err(|e| mot_de_passe_non_deplace(&e))?
        .is_some()
    {
        return Ok(());
    }
    avash::secrets::save(nouveau, &secret).map_err(|e| mot_de_passe_non_deplace(&e))?;
    // L'oubli n'a lieu qu'après une écriture réussie (l'inverse perdrait le
    // secret si le trousseau refusait la nouvelle entrée) et seulement si aucun
    // autre bureau ne partage encore l'ancien compte. Le bureau édité a déjà été
    // enregistré avec le nouveau compte, donc il ne compte plus pour l'ancien.
    let partage =
        rdphost::load_hosts().is_ok_and(|hosts| compte_encore_utilise(&hosts, "", ancien));
    if partage {
        Ok(())
    } else {
        avash::secrets::forget(ancien).map_err(|e| format!("{e:#}"))
    }
}

/// Retient qu'un serveur ne sait pas faire de NLA, après accord de l'utilisateur.
///
/// Sans cela il faudrait redonner cet accord à chaque connexion. Le choix est
/// par serveur, jamais global : accepter pour un xrdp mal configuré ne doit pas
/// relâcher la garde pour les autres.
#[tauri::command(async)]
pub fn rdp_host_set_sans_nla(id: String, valeur: bool) -> Result<(), String> {
    let chemin = avash::rdphost::hosts_path();
    // Liste brute : basculer le NLA d'un bureau ne doit pas effacer du fichier
    // les autres entrées invalides.
    let mut tous = avash::rdphost::load_hosts_brut_from(&chemin).map_err(|e| format!("{e:#}"))?;
    let Some(h) = tous.iter_mut().find(|h| h.id == id) else {
        return Err(format!("Bureau RDP inconnu : {id}"));
    };
    h.sans_nla = valeur;
    avash::rdphost::save_hosts_to(&chemin, &tous).map_err(|e| format!("{e:#}"))
}

/// Retient qu'un serveur n'a que des suites TLS héritées, après accord de
/// l'utilisateur. Même règle que `rdp_host_set_sans_nla` : par serveur, jamais
/// global, et sans effacer les autres entrées du fichier.
#[tauri::command(async)]
pub fn rdp_host_set_tls_herite(id: String, valeur: bool) -> Result<(), String> {
    let chemin = avash::rdphost::hosts_path();
    let mut tous = avash::rdphost::load_hosts_brut_from(&chemin).map_err(|e| format!("{e:#}"))?;
    let Some(h) = tous.iter_mut().find(|h| h.id == id) else {
        return Err(format!("Bureau RDP inconnu : {id}"));
    };
    h.tls_herite = valeur;
    avash::rdphost::save_hosts_to(&chemin, &tous).map_err(|e| format!("{e:#}"))
}

/// Retire l'accord « toujours pour cet hôte » de la sécurité RDP standard
/// d'un bureau, et de ses jumelles. Retirer ne demande aucune confirmation :
/// c'est revenir au refus par défaut. Il n'existe pas de commande pour le
/// donner.
///
/// L'accord porte sur un trio (hôte, port, utilisateur) : il s'inscrit dans
/// toutes les fiches qui le partagent et se lit dans n'importe laquelle
/// (`accord_standard_pour`) : le retirer de la seule fiche décochée le
/// laisserait valoir par une autre.
#[tauri::command(async)]
pub fn rdp_host_retirer_securite_standard(id: String) -> Result<(), String> {
    let chemin = avash::rdphost::hosts_path();
    let mut tous = avash::rdphost::load_hosts_brut_from(&chemin).map_err(|e| format!("{e:#}"))?;
    let Some(fiche) = tous.iter().find(|h| h.id == id) else {
        return Err(format!("Bureau RDP inconnu : {id}"));
    };
    let (hote, port, utilisateur) = (fiche.host.clone(), fiche.port, fiche.user.clone());
    for h in &mut tous {
        if h.id == id || fiche_de(h, &hote, port, &utilisateur) {
            h.securite_standard = false;
        }
    }
    avash::rdphost::save_hosts_to(&chemin, &tous).map_err(|e| format!("{e:#}"))
}

/// Un bureau enregistré est-il celui de cette connexion ? Même hôte, même
/// port, même utilisateur, en RDP : l'accord d'une fiche ne vaut pas pour une
/// autre, ni pour une connexion directe sous un autre compte.
fn fiche_de(h: &RdpHost, hote: &str, port: u16, utilisateur: &str) -> bool {
    matches!(h.protocole, rdphost::Protocole::Rdp)
        && h.host == hote
        && h.port == port
        && h.user == utilisateur
}

/// Inscrit (ou retire) l'accord « toujours pour cet hôte » dans les fiches
/// de cette connexion. Rend le nombre de fiches touchées. Pas une commande :
/// la page ne peut pas l'appeler.
pub(crate) fn inscrire_securite_standard(
    hote: &str,
    port: u16,
    utilisateur: &str,
    valeur: bool,
) -> Result<usize, String> {
    let chemin = avash::rdphost::hosts_path();
    let mut tous = avash::rdphost::load_hosts_brut_from(&chemin).map_err(|e| format!("{e:#}"))?;
    let mut touchees = 0;
    for h in tous
        .iter_mut()
        .filter(|h| fiche_de(h, hote, port, utilisateur))
    {
        h.securite_standard = valeur;
        touchees += 1;
    }
    if touchees > 0 {
        avash::rdphost::save_hosts_to(&chemin, &tous).map_err(|e| format!("{e:#}"))?;
    }
    Ok(touchees)
}

/// Un bureau enregistré est-il celui de cette connexion VNC ? Même hôte, même
/// port, en VNC. L'utilisateur n'entre pas en compte : l'authentification VNC
/// classique n'en a pas, et l'accord porte sur ce que le serveur ne chiffre
/// pas.
fn fiche_vnc_de(h: &RdpHost, hote: &str, port: u16) -> bool {
    matches!(h.protocole, rdphost::Protocole::Vnc) && h.host == hote && h.port == port
}

/// Retire l'accord « toujours pour ce bureau » au VNC en clair d'un bureau,
/// et de ses jumelles (même hôte, même port) : le retirer de la seule fiche
/// décochée le laisserait valoir par une autre. Aucune confirmation : c'est
/// revenir au refus par défaut. Il n'existe pas de commande pour le donner.
#[tauri::command(async)]
pub fn rdp_host_retirer_vnc_clair(id: String) -> Result<(), String> {
    let chemin = avash::rdphost::hosts_path();
    let mut tous = avash::rdphost::load_hosts_brut_from(&chemin).map_err(|e| format!("{e:#}"))?;
    let Some(fiche) = tous.iter().find(|h| h.id == id) else {
        return Err(format!("Bureau VNC inconnu : {id}"));
    };
    let (hote, port) = (fiche.host.clone(), fiche.port);
    for h in &mut tous {
        if h.id == id || fiche_vnc_de(h, &hote, port) {
            h.vnc_clair = false;
        }
    }
    avash::rdphost::save_hosts_to(&chemin, &tous).map_err(|e| format!("{e:#}"))
}

/// Inscrit (ou retire) l'accord « toujours pour ce bureau » au VNC en clair
/// dans les fiches de cette connexion. Rend le nombre de fiches touchées. Pas
/// une commande : la page ne peut pas l'appeler.
pub(crate) fn inscrire_vnc_clair(hote: &str, port: u16, valeur: bool) -> Result<usize, String> {
    let chemin = avash::rdphost::hosts_path();
    let mut tous = avash::rdphost::load_hosts_brut_from(&chemin).map_err(|e| format!("{e:#}"))?;
    let mut touchees = 0;
    for h in tous.iter_mut().filter(|h| fiche_vnc_de(h, hote, port)) {
        h.vnc_clair = valeur;
        touchees += 1;
    }
    if touchees > 0 {
        avash::rdphost::save_hosts_to(&chemin, &tous).map_err(|e| format!("{e:#}"))?;
    }
    Ok(touchees)
}

/// Ce que cette ouverture passe au processus de bureau distant pour le VNC en
/// clair : l'accord donné à l'instant dans la boîte native pour cet hôte,
/// consommé ici, sinon celui de la fiche du bureau, sinon rien.
async fn accord_vnc_clair_pour(
    state: &RdpStore,
    hote: &str,
    port: u16,
    maintenant: std::time::Instant,
) -> vnc_clair::Passe {
    let frais = {
        let mut accords = state.accords_vnc_clair.verrou();
        accords.retain(|_, a| a.valable(maintenant));
        accords.remove(&format!("{hote}:{port}"))
    };
    if let Some(a) = frais {
        return vnc_clair::Passe::Frais {
            toujours: a.toujours,
        };
    }
    let memorise = lire_bureaux_bruts()
        .await
        .iter()
        .any(|h| h.vnc_clair && fiche_vnc_de(h, hote, port));
    if memorise {
        vnc_clair::Passe::Memorise
    } else {
        vnc_clair::Passe::Aucun
    }
}

/// Retient la décision prise dans la boîte native pour la question `q` du
/// VNC en clair. Rend vrai si une ouverture peut être retentée.
pub(crate) fn retenir_decision_vnc_clair(
    state: &RdpStore,
    q: &vnc_clair::Question,
    decision: rdp_standard::Decision,
    maintenant: std::time::Instant,
) -> bool {
    let toujours = match decision {
        rdp_standard::Decision::Refus => {
            state.accords_vnc_clair.verrou().remove(&q.cle());
            return false;
        }
        rdp_standard::Decision::UneFois => false,
        rdp_standard::Decision::Toujours => true,
    };
    // « Toujours » n'est PAS inscrit ici : il ne le sera que si la session
    // s'ouvre réellement en clair (voir `suivre_sortie`). Un serveur joint
    // sous VeNCrypt malgré l'accord ne laisse rien dans la fiche.
    state.accords_vnc_clair.verrou().insert(
        q.cle(),
        vnc_clair::Accord {
            toujours,
            donne: maintenant,
        },
    );
    true
}

/// Pose, dans une boîte NATIVE, la question du VNC en clair pour l'onglet
/// `id`, dont l'ouverture vient d'échouer sur le marqueur du processus de
/// bureau distant. Rend `true` si l'utilisateur a accepté : la page peut alors
/// rappeler `rdp_open`, qui trouvera l'accord ici, côté natif.
///
/// Même contrat que `rdp_accord_securite_standard` : la page peut demander la
/// boîte, pas y répondre ; une boîte à la fois par onglet, un répit après un
/// refus.
#[tauri::command]
pub async fn rdp_accord_vnc_clair<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    id: u64,
    anglais: Option<bool>,
) -> Result<bool, String> {
    use tauri::Manager as _;
    let state = app.state::<RdpStore>();
    let anglais = anglais == Some(true);
    let q = state
        .questions_vnc_clair
        .verrou()
        .get(&id)
        .cloned()
        .ok_or("Aucune question de VNC en clair n'est en attente pour ce bureau.")?;
    let mut garde = reserver_boite(
        &state,
        &format!("vnc {}", q.cle()),
        std::time::Instant::now(),
    )?;
    let fiche = lire_bureaux_bruts()
        .await
        .into_iter()
        .find(|h| fiche_vnc_de(h, &q.hote, q.port));
    let nom = fiche.as_ref().map_or(q.hote.as_str(), |h| h.name.as_str());
    let question = vnc_clair::boite_question(&q, nom, anglais);
    let reponse = montrer_boite(&app, &question).await;
    let decision = match rdp_standard::lire_question(&question, &reponse) {
        Some(d) => d,
        // Consenti. Une fiche existe : retenir l'accord, ou non ?
        None if fiche.is_some() => {
            let retenir = vnc_clair::boite_retenir(nom, anglais);
            let reponse = montrer_boite(&app, &retenir).await;
            rdp_standard::lire_retenir(&retenir, &reponse)
        }
        None => rdp_standard::Decision::UneFois,
    };
    // La question a reçu sa réponse : elle ne se rejoue pas.
    state.questions_vnc_clair.verrou().remove(&id);
    if decision == rdp_standard::Decision::Refus {
        garde.refusee();
    }
    Ok(retenir_decision_vnc_clair(
        &state,
        &q,
        decision,
        std::time::Instant::now(),
    ))
}

/// Ce que cette ouverture passe au processus RDP pour la sécurité standard.
///
/// Un accord donné à l'instant dans la boîte native, pour cet hôte et cet
/// utilisateur, est consommé ici : il ne sert qu'une fois. À défaut, l'accord
/// inscrit dans la fiche du bureau, que le processus RDP n'honore que sous
/// la clé épinglée. Sinon rien, et le serveur sera refusé avec la question.
async fn accord_standard_pour(
    state: &RdpStore,
    hote: &str,
    port: u16,
    utilisateur: &str,
    maintenant: std::time::Instant,
) -> (rdp_standard::Passe, Option<String>) {
    let cle = format!("{hote}:{port}");
    let frais = {
        let mut accords = state.accords_standard.verrou();
        accords.retain(|_, a| maintenant.duration_since(a.donne) <= rdp_standard::VALIDITE);
        match accords.get(&cle) {
            Some(a) if a.valable(utilisateur, maintenant) => accords.remove(&cle),
            _ => None,
        }
    };
    if let Some(a) = frais {
        return (
            rdp_standard::Passe::Frais {
                toujours: a.toujours,
            },
            a.empreinte,
        );
    }
    let memorise = lire_bureaux_bruts()
        .await
        .iter()
        .any(|h| h.securite_standard && fiche_de(h, hote, port, utilisateur));
    if memorise {
        (rdp_standard::Passe::Memorise, None)
    } else {
        (rdp_standard::Passe::Aucun, None)
    }
}

/// Montre une boîte native à trois boutons et rend la réponse.
///
/// L'ordre des boutons est une affaire de sécurité. Le premier est celui
/// d'Entrée ; le dernier est celui que le greffon rend pour Échap et pour la
/// fermeture de la fenêtre (sous GTK, la fermeture arrive comme « Cancel » et
/// le greffon la traduit par le libellé du troisième bouton). Ni l'un ni
/// l'autre ne doit consentir : seul le bouton du milieu le fait, par un clic.
///
/// Sans le greffon de dialogue (application de test), aucune boîte ne
/// s'ouvre et la réponse est un refus.
pub(crate) async fn montrer_boite<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    boite: &rdp_standard::Boite,
) -> tauri_plugin_dialog::MessageDialogResult {
    use tauri::Manager as _;
    use tauri_plugin_dialog::{DialogExt as _, MessageDialogButtons, MessageDialogKind};
    if app.try_state::<tauri_plugin_dialog::Dialog<R>>().is_none() {
        return tauri_plugin_dialog::MessageDialogResult::Cancel;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .message(boite.texte())
        .title(boite.titre.clone())
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::YesNoCancelCustom(
            boite.defaut.clone(),
            boite.oui.clone(),
            boite.fermeture.clone(),
        ))
        .show_with_result(move |r| {
            let _ = tx.send(r);
        });
    rx.await
        .unwrap_or(tauri_plugin_dialog::MessageDialogResult::Cancel)
}

/// Retient la décision prise dans la boîte native pour la question `q`.
/// Rend vrai si une ouverture peut être retentée.
pub(crate) fn retenir_decision(
    state: &RdpStore,
    q: &rdp_standard::Question,
    decision: rdp_standard::Decision,
    maintenant: std::time::Instant,
) -> bool {
    // Un accord ne se retient que lié à une clé : sans empreinte, rien.
    if rdp_standard::posable(q).is_err() {
        state.accords_standard.verrou().remove(&q.cle());
        return false;
    }
    let toujours = match decision {
        rdp_standard::Decision::Refus => {
            state.accords_standard.verrou().remove(&q.cle());
            return false;
        }
        rdp_standard::Decision::UneFois => false,
        rdp_standard::Decision::Toujours => true,
    };
    // « Toujours » n'est PAS inscrit ici : il ne le sera que si la session
    // s'ouvre réellement en sécurité standard, sous la clé épinglée (voir
    // `suivre_sortie`) : inscrit dès le clic, il survivrait à une reconnexion
    // refusée par l'épinglage.
    state.accords_standard.verrou().insert(
        q.cle(),
        rdp_standard::Accord {
            utilisateur: q.utilisateur.clone(),
            toujours,
            donne: maintenant,
            empreinte: q.empreinte.clone(),
        },
    );
    true
}

/// Pose, dans une boîte NATIVE, la question de la sécurité RDP standard pour
/// l'onglet `id`, dont l'ouverture vient d'échouer sur le marqueur du
/// processus RDP. Rend `true` si l'utilisateur a accepté : la page peut alors
/// rappeler `rdp_open`, qui trouvera l'accord ici, côté natif.
///
/// La page peut demander la boîte, pas y répondre : ni l'hôte, ni le texte,
/// ni la réponse ne viennent d'elle. Une boîte à la fois par onglet, et un répit après un refus, comme
/// pour la réception de fichiers.
#[tauri::command]
pub async fn rdp_accord_securite_standard<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    id: u64,
    anglais: Option<bool>,
) -> Result<bool, String> {
    use tauri::Manager as _;
    let state = app.state::<RdpStore>();
    let anglais = anglais == Some(true);
    let q = state
        .questions_standard
        .verrou()
        .get(&id)
        .cloned()
        .ok_or("Aucune question de sécurité RDP standard n'est en attente pour ce bureau.")?;
    // Pas de boîte sans la clé sur laquelle l'accord portera.
    rdp_standard::posable(&q)?;
    let mut garde = reserver_boite(
        &state,
        &format!("standard {}@{}", q.utilisateur, q.cle()),
        std::time::Instant::now(),
    )?;
    let fiche = lire_bureaux_bruts()
        .await
        .into_iter()
        .find(|h| fiche_de(h, &q.hote, q.port, &q.utilisateur));
    let nom = fiche.as_ref().map_or(q.hote.as_str(), |h| h.name.as_str());
    let question = rdp_standard::boite_question(&q, nom, anglais);
    let reponse = montrer_boite(&app, &question).await;
    let decision = match rdp_standard::lire_question(&question, &reponse) {
        Some(d) => d,
        // Consenti. Une fiche existe : retenir l'accord, ou non ?
        None if fiche.is_some() => {
            let retenir = rdp_standard::boite_retenir(nom, anglais);
            let reponse = montrer_boite(&app, &retenir).await;
            rdp_standard::lire_retenir(&retenir, &reponse)
        }
        None => rdp_standard::Decision::UneFois,
    };
    // La question a reçu sa réponse : elle ne se rejoue pas.
    state.questions_standard.verrou().remove(&id);
    if decision == rdp_standard::Decision::Refus {
        garde.refusee();
    }
    Ok(retenir_decision(
        &state,
        &q,
        decision,
        std::time::Instant::now(),
    ))
}

#[tauri::command]
pub async fn rdp_password_forget(
    host: String,
    port: u16,
    user: String,
    protocole: Option<String>,
) -> Result<(), String> {
    let id = compte(protocole.as_deref(), &user, &host, port);
    crate::commands::bloquant(move || avash::secrets::forget(&id).map_err(|e| format!("{e:#}")))
        .await
}

#[cfg(test)]
mod tests_chemin_sidecar {
    use super::sidecar_path_depuis;
    use std::ffi::OsString;
    use std::path::PathBuf;

    /// Le chemin rendu est absolu, ou rien : un repli relatif se résoudrait
    /// depuis le répertoire courant, et l'application, lancée depuis un
    /// répertoire où un autre compte peut écrire, exécuterait un binaire
    /// déposé là en lui confiant le mot de passe RDP.
    ///
    /// La décision est pure : pas de `set_var` en test, donc pas de course
    /// avec les autres tests du binaire qui lisent l'environnement.
    #[test]
    fn le_chemin_rendu_n_est_jamais_relatif() {
        let exe = std::env::current_exe().ok();
        assert!(
            sidecar_path_depuis(None, exe.clone()).is_none_or(|p| p.is_absolute()),
            "le repli ne doit pas dépendre du répertoire courant"
        );
        // Une variable d'environnement relative rouvrirait la même porte.
        assert_eq!(
            sidecar_path_depuis(Some(OsString::from("avash-rdp")), exe),
            None,
            "AVASH_RDP_BIN relative doit être refusée"
        );
        // Sans exécutable connu, rien n'est deviné.
        assert_eq!(sidecar_path_depuis(None, None), None);
    }

    /// Une variable absolue est prise telle quelle ; sinon, le binaire posé à
    /// côté de l'application est trouvé, extension comprise.
    #[test]
    fn la_variable_absolue_puis_le_voisin_de_l_executable() {
        let absolu = std::env::temp_dir().join("ailleurs").join("avash-rdp");
        assert_eq!(
            sidecar_path_depuis(Some(absolu.clone().into_os_string()), None),
            Some(absolu)
        );
        let dir = std::env::temp_dir().join(format!(
            "avash-sidecar-voisin-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let nom = format!("avash-rdp{}", std::env::consts::EXE_SUFFIX);
        let exe: PathBuf = dir.join("avash-ui");
        assert_eq!(sidecar_path_depuis(None, Some(exe.clone())), None);
        std::fs::write(dir.join(&nom), b"").unwrap();
        assert_eq!(sidecar_path_depuis(None, Some(exe)), Some(dir.join(&nom)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests_ouverture {
    use super::{rdp_close, rdp_diagnostic, rdp_open, RdpStore};
    use crate::commands::tests::app_de_test;
    use tauri::Manager as _;

    /// L'adresse arrive du front telle quelle jusqu'à la clé du fichier
    /// d'empreintes : une espace suffit à désarmer le TOFU en silence. Elle
    /// doit être refusée AVANT tout lancement de processus.
    #[tokio::test]
    async fn une_adresse_a_espace_est_refusee_avant_de_lancer_quoi_que_ce_soit() {
        let app = app_de_test();
        let issue = rdp_open(
            app.handle().clone(),
            1,
            "hote avec espace".into(),
            None,
            "u".into(),
            "p".into(),
            800,
            600,
            100,
            super::Options::default(),
            None,
        )
        .await;
        let Err(e) = issue else {
            panic!("une adresse à espace a été acceptée")
        };
        assert!(e.contains("caractère interdit"), "{e}");
        assert!(app.state::<RdpStore>().inner.lock().unwrap().is_empty());
    }

    /// Un dossier partagé qui n'existe pas, ou un chemin relatif, est refusé
    /// avant de lancer le sidecar : l'utilisateur lit la raison dans la
    /// fiche, pas un bureau qui se ferme.
    #[tokio::test]
    async fn un_dossier_partage_absent_est_refuse_avant_de_lancer_quoi_que_ce_soit() {
        let app = app_de_test();
        for dossier in ["/ce/dossier/n/existe/pas", "relatif/partage"] {
            let issue = rdp_open(
                app.handle().clone(),
                3,
                "hote".into(),
                None,
                "u".into(),
                "p".into(),
                800,
                600,
                100,
                super::Options::default(),
                Some(dossier.to_owned()),
            )
            .await;
            let Err(e) = issue else {
                panic!("un dossier absent a été accepté : {dossier}")
            };
            assert!(e.contains("dossier à partager"), "{e}");
        }
        assert!(app.state::<RdpStore>().inner.lock().unwrap().is_empty());
    }

    /// En VNC l'utilisateur est facultatif : ce n'est pas lui qui doit
    /// arrêter la connexion. L'adresse, elle, reste contrôlée.
    #[tokio::test]
    async fn en_vnc_un_utilisateur_vide_ne_bloque_pas_mais_l_adresse_reste_controlee() {
        let app = app_de_test();
        let issue = rdp_open(
            app.handle().clone(),
            2,
            "hote avec espace".into(),
            None,
            String::new(),
            "p".into(),
            800,
            600,
            100,
            super::Options {
                vnc: true,
                ..super::Options::default()
            },
            None,
        )
        .await;
        let Err(e) = issue else {
            panic!("une adresse à espace a été acceptée en VNC")
        };
        assert!(
            e.contains("caractère interdit"),
            "utilisateur vide refusé avant l'adresse : {e}"
        );
    }

    /// L'entrée standard du sidecar est « une ligne, un message » : un mot de
    /// passe à saut de ligne ferait de la suite une désignation `AUTORISE`.
    /// Le refus doit tomber avant tout lancement de processus.
    #[tokio::test]
    async fn un_mot_de_passe_a_saut_de_ligne_est_refuse_avant_de_lancer_le_sidecar() {
        let app = app_de_test();
        for piege in ["x\nAUTORISE /etc/passwd", "x\rAUTORISE /etc/passwd", "x\0y"] {
            let issue = rdp_open(
                app.handle().clone(),
                1,
                "hote".into(),
                None,
                "u".into(),
                piege.into(),
                800,
                600,
                100,
                super::Options::default(),
                None,
            )
            .await;
            let Err(e) = issue else {
                panic!("un mot de passe piégé a été accepté : {piege:?}")
            };
            assert!(e.contains("saut de ligne"), "{e}");
        }
        assert!(app.state::<RdpStore>().inner.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn fermer_ou_diagnostiquer_une_session_inconnue_ne_casse_rien() {
        let app = app_de_test();
        assert!(rdp_close(app.state::<RdpStore>(), 42).is_ok());
        assert_eq!(
            rdp_diagnostic(app.state::<RdpStore>(), 42, None)
                .await
                .unwrap(),
            ""
        );
    }
}

#[cfg(test)]
mod tests_code_de_sortie {
    use super::{expliquer_code_de_sortie, ARRET_MUET};

    #[cfg(unix)]
    fn statut(code: i32) -> std::process::ExitStatus {
        use std::os::unix::process::ExitStatusExt as _;
        std::process::ExitStatus::from_raw((code & 0xff) << 8)
    }
    #[cfg(windows)]
    fn statut(code: i32) -> std::process::ExitStatus {
        use std::os::windows::process::ExitStatusExt as _;
        std::process::ExitStatus::from_raw(u32::from_ne_bytes(code.to_ne_bytes()))
    }

    /// Les codes du chargeur Windows se
    /// traduisent ; un code inconnu reste dit tel quel.
    #[cfg(windows)]
    #[test]
    fn les_codes_du_chargeur_windows_se_traduisent() {
        let m = expliquer_code_de_sortie(statut(i32::from_ne_bytes(0xC000_0135_u32.to_ne_bytes())));
        assert!(m.contains("DLL") && m.contains("0xC0000135"), "{m}");
        let inconnu = expliquer_code_de_sortie(statut(3));
        assert!(
            inconnu.starts_with(ARRET_MUET) && inconnu.contains('3'),
            "{inconnu}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn un_code_de_sortie_se_dit_toujours() {
        use std::os::unix::process::ExitStatusExt as _;
        let m = expliquer_code_de_sortie(statut(127));
        assert!(
            m.starts_with(ARRET_MUET) && m.contains("bibliothèque partagée"),
            "{m}"
        );
        let inconnu = expliquer_code_de_sortie(statut(3));
        assert!(inconnu.contains("Code de sortie 3"), "{inconnu}");
        let tue = expliquer_code_de_sortie(std::process::ExitStatus::from_raw(9));
        assert!(tue.contains("signal 9"), "{tue}");
    }
}

#[cfg(test)]
mod tests_annonce {
    use super::{
        analyser_annonce, message_arret, rdphost, retenir_question, RdpStore,
        SECURITE_STANDARD_SEULE,
    };

    #[test]
    fn une_annonce_valide_donne_port_et_jeton() {
        assert_eq!(
            analyser_annonce("5000 abcdef0123456789"),
            Ok((5000, "abcdef0123456789".to_owned()))
        );
        // Espaces multiples tolérés (split_whitespace).
        assert_eq!(
            analyser_annonce("  42   jeton  "),
            Ok((42, "jeton".to_owned()))
        );
    }

    #[test]
    fn un_port_illisible_est_refuse() {
        // Hors u16, non numérique, ou vide : jamais une connexion silencieuse.
        assert!(analyser_annonce("70000 jeton").is_err()); // > 65535
        assert!(analyser_annonce("pas-un-port jeton").is_err());
        assert!(analyser_annonce("").is_err());
    }

    #[test]
    fn un_jeton_manquant_est_refuse() {
        // Un port seul, sans jeton, ne doit pas ouvrir de session non authentifiée.
        let e = analyser_annonce("5000").unwrap_err();
        assert!(e.contains("Jeton"), "message inattendu : {e}");
    }

    #[test]
    fn l_arret_remonte_la_derniere_ligne_du_diagnostic() {
        // C'est le seul chemin par lequel l'utilisateur apprend la vraie cause.
        assert_eq!(
            message_arret("connexion…\nauthentification refusée"),
            "authentification refusée"
        );
        // Diagnostic vide : message générique plutôt qu'une chaîne vide.
        assert_eq!(
            message_arret("   \n  "),
            "Le sidecar RDP s'est arrêté sans se connecter."
        );
        // Une erreur sur plusieurs lignes (certificat changé) revient entière,
        // pas réduite à sa dernière ligne (cas de VeNCrypt).
        assert_eq!(
            message_arret("connexion…\nError: Le certificat a changé.\n\nEmpreinte : abc\nRetirez la ligne.\n"),
            "Le certificat a changé.\n\nEmpreinte : abc\nRetirez la ligne."
        );
    }

    /// Un texte venu du serveur, repris au milieu d'une ligne d'erreur, ne
    /// fait pas commencer le bloc : seul un `Error: ` en début de ligne,
    /// celui qu'écrit le processus RDP, en ouvre un. Un marqueur glissé par
    /// le serveur ne se retrouve donc jamais en tête du message.
    #[test]
    fn un_error_au_milieu_d_une_ligne_n_ouvre_pas_de_bloc() {
        let m = message_arret(&format!(
            "Error: Le serveur dit : « Error: {SECURITE_STANDARD_SEULE} cle=2048 x »"
        ));
        assert!(
            m.starts_with("Le serveur dit"),
            "bloc ouvert au milieu d'une ligne : {m}"
        );
    }

    /// Le marqueur de la sécurité RDP standard ne pose de question que pour
    /// une ouverture RDP, et seulement en tête du message ; celui du VNC en
    /// clair, que pour une ouverture VNC.
    #[test]
    fn un_marqueur_ne_vaut_que_pour_son_protocole_et_en_tete() {
        let state = RdpStore::default();
        let cible = ("h", 3389, "u");
        let standard = format!("{SECURITE_STANDARD_SEULE} cle=2048 Ce serveur…");
        retenir_question(&state, rdphost::Protocole::Vnc, 1, cible, &standard);
        assert!(
            state.questions_standard.lock().unwrap().is_empty(),
            "marqueur RDP retenu pour une ouverture VNC"
        );
        let clair = format!(
            "{} Ce serveur VNC ne chiffre rien.",
            crate::vnc_clair::MARQUEUR
        );
        retenir_question(&state, rdphost::Protocole::Rdp, 2, cible, &clair);
        assert!(state.questions_vnc_clair.lock().unwrap().is_empty());
        let au_milieu = format!("Le serveur dit : {standard}");
        retenir_question(&state, rdphost::Protocole::Rdp, 3, cible, &au_milieu);
        assert!(
            state.questions_standard.lock().unwrap().is_empty(),
            "marqueur retenu au milieu du message"
        );
        retenir_question(&state, rdphost::Protocole::Rdp, 4, cible, &standard);
        assert!(state.questions_standard.lock().unwrap().contains_key(&4));
        let clair_au_milieu = format!("Le serveur dit : {clair}");
        retenir_question(&state, rdphost::Protocole::Vnc, 5, cible, &clair_au_milieu);
        assert!(state.questions_vnc_clair.lock().unwrap().is_empty());
        retenir_question(&state, rdphost::Protocole::Vnc, 6, cible, &clair);
        assert!(state.questions_vnc_clair.lock().unwrap().contains_key(&6));
    }
}

#[cfg(test)]
mod tests_compte_partage {
    use super::*;

    fn bureau(id: &str, host: &str, port: u16, user: &str) -> RdpHost {
        let mut h = RdpHost::new("", host, port, user, 0, 0);
        h.id = id.to_string();
        h
    }

    #[test]
    fn deux_bureaux_vers_le_meme_serveur_partagent_le_compte() {
        // Le compte du trousseau dérive de `rdp:user@host:port`, jamais de l'`id` du bureau. Deux bureaux vers
        // le même serveur partagent l'entrée ; supprimer l'un ne doit pas oublier
        // le mot de passe tant que l'autre le réclame.
        let a = bureau("a", "srv", 3389, "admin");
        let b = bureau("b", "srv", 3389, "admin");
        let compte = a.compte_trousseau();
        let restants = vec![b];
        assert!(
            compte_encore_utilise(&restants, "a", &compte),
            "le bureau b réclame encore le compte : ne pas l'oublier"
        );
    }

    #[test]
    fn un_seul_bureau_vers_le_serveur_laisse_oublier_le_compte() {
        let a = bureau("a", "srv", 3389, "admin");
        let compte = a.compte_trousseau();
        let restants = vec![a];
        assert!(
            !compte_encore_utilise(&restants, "a", &compte),
            "plus aucun autre bureau : le compte est orphelin"
        );
    }

    #[test]
    fn un_port_different_ne_partage_pas_le_compte() {
        let a = bureau("a", "srv", 3389, "admin");
        let b = bureau("b", "srv", 3390, "admin");
        let compte = a.compte_trousseau();
        assert!(
            !compte_encore_utilise(&[b], "a", &compte),
            "port 3390 distinct : compte différent"
        );
    }
}

#[cfg(test)]
mod tests_placement_attributs {
    /// Un attribut (`#[allow(...)]`, `#[tauri::command]`…) glissé entre deux
    /// lignes `///` sépare un bloc de doc de son item, que rustdoc rattache
    /// alors à l'item voisin. La règle : l'attribut précède tous les `///` de
    /// l'item. Ce garde relit le source ; aucun test de comportement ne le voit.
    #[test]
    fn aucun_attribut_intercale_entre_deux_blocs_de_doc() {
        let lignes: Vec<&str> = include_str!("rdp.rs").lines().collect();
        let precedent_non_vide = |i: usize| (0..i).rev().find(|&j| !lignes[j].trim().is_empty());
        let suivant_non_vide =
            |i: usize| (i + 1..lignes.len()).find(|&j| !lignes[j].trim().is_empty());

        let mut fautes = Vec::new();
        for (i, ligne) in lignes.iter().enumerate() {
            if !ligne.trim().starts_with("#[") {
                continue;
            }
            let avant_est_doc =
                precedent_non_vide(i).is_some_and(|j| lignes[j].trim().starts_with("///"));
            let apres_est_doc =
                suivant_non_vide(i).is_some_and(|j| lignes[j].trim().starts_with("///"));
            if avant_est_doc && apres_est_doc {
                fautes.push(i + 1); // ligne 1-indexée, comme un éditeur l'affiche
            }
        }
        assert!(
            fautes.is_empty(),
            "attribut(s) intercalé(s) entre deux blocs `///`, ligne(s) {fautes:?} : \
             l'attribut doit précéder tous les `///` de l'item"
        );
    }
}

/// Tests de `ouvrir_avec` avec un sidecar factice (`tests/fixtures/sidecar-factice.sh`).
///
/// Le script factice rejoue le contrat « mot de passe par l'entrée standard »
/// (SECURITY.md) et les chemins d'échec du sidecar (mort avant l'annonce,
/// annonce illisible, onglet fermé pendant la connexion).
// `cfg(test)` seul d'abord, la plateforme ensuite : clippy ne reconnaît pas
// `cfg(all(test, …))` comme un module de test (`allow-unwrap-in-tests`).
#[cfg(test)]
#[cfg(unix)]
mod tests_sidecar_factice {
    use super::{
        accorder, enregistrer_fiche, lot_en_attente, ouvrir_avec, prendre_lot, rdp_close,
        rdp_diagnostic, rdp_host_delete, rdp_ouvrir_dossier, rdp_password_forget,
        rdp_password_known, rdp_password_save, Demande, Options, RdpStore, CONNEXION_ANNULEE,
    };
    use crate::commands::tests::{app_de_test, with_ssh_config};
    use crate::commands::ChoixLocaux;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use tauri::Manager as _;

    static SUITE: AtomicU64 = AtomicU64::new(0);

    /// L'empreinte de clé que le processus RDP factice dit avoir lue : la
    /// question et l'accord de sécurité RDP standard portent sur elle.
    const CLE_MONTREE: &str =
        "rsa:5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

    /// Annonce un port et un jeton après avoir lu le mot de passe, écrit une
    /// erreur, puis attend (remplacé par `sleep` : tuer le shell tue l'attente).
    const ANNONCE_PUIS_ATTENTE: &str = "IFS= read -r mdp\n\
        printf '%s' \"$mdp\" > \"$D/stdin\"\n\
        echo '5000 jeton-factice'\n\
        echo 'Error: coupure simulée' >&2\n\
        exec sleep 30\n";

    // Tout scénario LIT le mot de passe avant de finir (`IFS= read -r mdp`),
    // même pour échouer aussitôt. Un sidecar factice qui sort sans lire fait
    // parfois échouer l'envoi du mot de passe par un tube rompu, avant que le
    // parent ait lu son erreur : `ouvrir_avec` rend alors « Envoi du mot de
    // passe au sidecar : Broken pipe » au lieu du message attendu, par
    // intermittence. Le vrai processus RDP lit toujours son entrée standard
    // en premier.

    /// Le dossier d'un scénario : son nom sert d'adresse au sidecar factice.
    struct Factice {
        hote: String,
        dir: PathBuf,
    }

    impl Factice {
        fn nouveau(scenario: &str) -> Self {
            let n = SUITE.fetch_add(1, Ordering::Relaxed);
            let hote = format!("factice-{}-{n}", std::process::id());
            let dir = std::env::temp_dir().join(&hote);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("scenario.sh"), scenario).unwrap();
            Self { hote, dir }
        }

        fn bin() -> PathBuf {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sidecar-factice.sh")
        }

        fn lire(&self, nom: &str) -> Option<String> {
            std::fs::read_to_string(self.dir.join(nom)).ok()
        }

        fn demande(&self, id: u64, password: &str) -> Demande {
            Demande {
                id,
                host: self.hote.clone(),
                port: Some(3389),
                user: "admin".into(),
                password: zeroize::Zeroizing::new(password.to_owned()),
                width: 800,
                height: 600,
                echelle: 100,
                options: Options::default(),
                partage: None,
            }
        }
    }

    impl Drop for Factice {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Le processus `pid` est-il encore vivant (ni disparu, ni zombie) ?
    #[cfg(target_os = "linux")]
    fn vivant(pid: u32) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| {
            let etat = s
                .rsplit_once(')')
                .and_then(|(_, reste)| reste.trim_start().chars().next());
            !matches!(etat, Some('Z' | 'X'))
        })
    }

    /// Attend (au plus deux secondes) que `pid` meure.
    #[cfg(target_os = "linux")]
    async fn mort_sous_deux_secondes(pid: u32) -> bool {
        for _ in 0..40 {
            if !vivant(pid) {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        false
    }

    fn vide(app: &tauri::App<tauri::test::MockRuntime>) -> bool {
        let s = app.state::<RdpStore>();
        let vide = s.inner.lock().unwrap().is_empty()
            && s.journaux.lock().unwrap().is_empty()
            && s.journaux_finis.lock().unwrap().is_empty()
            && s.sorties.lock().unwrap().is_empty();
        vide && s.stdins.try_lock().is_ok_and(|g| g.is_empty())
    }

    /// La raison d'une fin en erreur
    /// s'écrit APRÈS la fermeture de la WebSocket, quand le journal porte déjà
    /// « connecté ». Une lecture qui attend la fin du sidecar la trouve ; une
    /// lecture immédiate ne la voit pas encore.
    #[tokio::test]
    async fn la_raison_ecrite_apres_la_fermeture_se_lit_en_attendant_la_fin() {
        let f = Factice::nouveau(
            "IFS= read -r mdp\necho '5000 j'\necho 'connecté : 800x600' >&2\n\
             sleep 0.4\necho 'Error: Le serveur a fermé la connexion.' >&2\nexit 1\n",
        );
        let app = app_de_test();
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let tot = rdp_diagnostic(app.state::<RdpStore>(), 1, None)
            .await
            .unwrap();
        assert!(!tot.contains("Error:"), "pas encore écrite : {tot:?}");
        let lu = rdp_diagnostic(app.state::<RdpStore>(), 1, Some(true))
            .await
            .unwrap();
        assert!(lu.contains("connecté : 800x600"), "{lu:?}");
        assert!(lu.contains("Le serveur a fermé la connexion."), "{lu:?}");
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
        assert!(vide(&app));
    }

    /// L'attente est bornée : un sidecar qui ne finit pas n'empêche pas de lire
    /// ce qu'il a déjà écrit.
    #[tokio::test]
    async fn l_attente_de_la_fin_du_journal_est_bornee() {
        let f = Factice::nouveau(ANNONCE_PUIS_ATTENTE);
        let app = app_de_test();
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .unwrap();
        let debut = std::time::Instant::now();
        let lu = rdp_diagnostic(app.state::<RdpStore>(), 1, Some(true))
            .await
            .unwrap();
        assert!(debut.elapsed() < super::ATTENTE_FIN_JOURNAL + std::time::Duration::from_secs(1));
        assert!(lu.contains("coupure simulée"), "{lu:?}");
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
    }

    /// Un sidecar mort au chargement, sans une ligne : son code de sortie dit
    /// la cause (ici 127, le chargeur dynamique sans sa bibliothèque).
    #[cfg(unix)]
    #[tokio::test]
    async fn un_sidecar_mort_sans_un_mot_est_explique_par_son_code_de_sortie() {
        let f = Factice::nouveau("IFS= read -r mdp\nexit 127\n");
        let app = app_de_test();
        let e = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .err()
            .unwrap();
        assert!(e.contains("bibliothèque partagée"), "{e}");
        assert!(e.contains("127"), "{e}");
        assert!(vide(&app));
    }

    /// Le contrat de SECURITY.md : un bureau enregistré ouvre sans que son mot
    /// de passe ne traverse l'IPC (champ vide, relu au trousseau côté natif),
    /// et le secret part par l'entrée standard, jamais sur la ligne de
    /// commande, lisible dans `/proc/<pid>/cmdline` par les autres comptes.
    #[tokio::test]
    async fn le_mot_de_passe_part_par_l_entree_standard_jamais_en_argument() {
        let _g = with_ssh_config("");
        let f = Factice::nouveau(ANNONCE_PUIS_ATTENTE);
        let app = app_de_test();
        rdp_password_save(f.hote.clone(), 3389, "admin".into(), "s3cr3t".into(), None)
            .await
            .unwrap();
        let conn = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, ""))
            .await
            .unwrap();
        assert_eq!((conn.port, conn.token.as_str()), (5000, "jeton-factice"));
        assert_eq!(f.lire("stdin").as_deref(), Some("s3cr3t"));
        let argv = f.lire("argv").unwrap();
        assert!(!argv.contains("s3cr3t"), "{argv}");
        let attendu = format!(
            "--host\n{}\n--port\n3389\n-u\nadmin\n--width\n800\n--height\n600\n--scale\n100\n",
            f.hote
        );
        assert_eq!(argv, attendu);
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
        assert!(vide(&app));
    }

    /// Une saisie à l'instant prime sur ce que le trousseau garde.
    #[tokio::test]
    async fn un_mot_de_passe_saisi_prime_sur_le_trousseau() {
        let _g = with_ssh_config("");
        let f = Factice::nouveau(ANNONCE_PUIS_ATTENTE);
        let app = app_de_test();
        rdp_password_save(f.hote.clone(), 3389, "admin".into(), "ancien".into(), None)
            .await
            .unwrap();
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "tape"))
            .await
            .unwrap();
        assert_eq!(f.lire("stdin").as_deref(), Some("tape"));
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
    }

    /// Les choix de la palette et le dossier partagé (désigné) arrivent au
    /// processus, dans l'ordre : le test de `drapeaux` prouve l'ordre, celui-ci
    /// prouve qu'ils sont passés.
    #[tokio::test]
    async fn les_options_arrivent_au_sidecar_dans_l_ordre() {
        let _g = with_ssh_config("");
        let f = Factice::nouveau(ANNONCE_PUIS_ATTENTE);
        let app = app_de_test();
        let partage = f.dir.join("partage");
        std::fs::create_dir_all(&partage).unwrap();
        app.state::<ChoixLocaux>()
            .retenir_partages([partage.clone()]);
        let mut d = f.demande(1, "p");
        d.options = Options {
            sans_nla: true,
            tls_herite: true,
            vnc: true,
            sans_son: true,
            sans_presse_papiers: true,
        };
        d.partage = Some(partage.display().to_string());
        ouvrir_avec(app.handle(), Some(Factice::bin()), d)
            .await
            .unwrap();
        let argv = f.lire("argv").unwrap();
        let fin = format!(
            "--sans-nla\n--tls-herite\n--vnc\n--sans-son\n--sans-presse-papiers\n--lecteur\n{}\n",
            partage.display()
        );
        assert!(argv.ends_with(&fin), "{argv}");
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
    }

    /// Un sidecar qui meurt avant son annonce : l'utilisateur lit SA dernière
    /// erreur, et rien ne reste dans le magasin (enfant, journal, entrée
    /// standard).
    #[tokio::test]
    async fn un_sidecar_mort_avant_l_annonce_remonte_sa_derniere_erreur_et_ne_laisse_rien() {
        let f = Factice::nouveau(
            "IFS= read -r mdp\necho 'Error: authentification refusée' >&2\nexit 1\n",
        );
        let app = app_de_test();
        let e = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .err()
            .unwrap();
        assert!(e.contains("authentification refusée"), "{e}");
        assert!(vide(&app));
    }

    /// Une annonce qui n'est pas « PORT JETON » : refus nommé, enfant tué.
    #[tokio::test]
    async fn une_annonce_illisible_tue_le_sidecar() {
        let f = Factice::nouveau("IFS= read -r mdp\necho bidule\nexec sleep 30\n");
        let app = app_de_test();
        let e = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .err()
            .unwrap();
        assert_eq!(e, "Port WebSocket illisible.");
        assert!(vide(&app));
    }

    /// Ce que le sidecar écrit après l'ouverture reste lisible pour le message
    /// de fermeture, même une fois mort ; fermer l'onglet l'efface.
    #[tokio::test]
    async fn les_dernieres_lignes_du_sidecar_sont_lisibles_apres_sa_mort() {
        let f = Factice::nouveau(
            "IFS= read -r mdp\necho '5000 j'\necho 'Error: coupure simulée' >&2\nexit 0\n",
        );
        let app = app_de_test();
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .unwrap();
        let mut lu = String::new();
        for _ in 0..40 {
            lu = rdp_diagnostic(app.state::<RdpStore>(), 1, None)
                .await
                .unwrap();
            if lu.contains("coupure simulée") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(lu.contains("coupure simulée"), "{lu:?}");
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
        assert_eq!(
            rdp_diagnostic(app.state::<RdpStore>(), 1, None)
                .await
                .unwrap(),
            ""
        );
    }

    /// Un serveur bavard ne remplit pas la mémoire : trente-deux lignes, les
    /// plus récentes.
    #[tokio::test]
    async fn le_journal_du_sidecar_est_borne_a_trente_deux_lignes() {
        let f = Factice::nouveau(
            "IFS= read -r mdp\necho '5000 j'\n\
             i=1; while [ $i -le 100 ]; do echo \"ligne $i\" >&2; i=$((i+1)); done\n\
             exec sleep 30\n",
        );
        let app = app_de_test();
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .unwrap();
        let mut lu = String::new();
        for _ in 0..40 {
            lu = rdp_diagnostic(app.state::<RdpStore>(), 1, None)
                .await
                .unwrap();
            if lu.ends_with("ligne 100") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let lignes: Vec<&str> = lu.lines().collect();
        assert_eq!(lignes.len(), 32, "{lu}");
        assert_eq!(lignes.first(), Some(&"ligne 69"));
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
    }

    /// Onglet fermé pendant la connexion : le front doit recevoir le marqueur
    /// d'annulation, pas « le sidecar s'est arrêté sans se connecter ».
    #[tokio::test]
    async fn fermer_l_onglet_pendant_la_connexion_rend_le_marqueur_d_annulation() {
        let f = Factice::nouveau("IFS= read -r mdp\n: > \"$D/lu\"\nexec sleep 30\n");
        let app = app_de_test();
        let h = app.handle().clone();
        let d = f.demande(1, "p");
        let tache = tokio::spawn(async move { ouvrir_avec(&h, Some(Factice::bin()), d).await });
        for _ in 0..100 {
            if f.lire("lu").is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(
            f.lire("lu").is_some(),
            "le sidecar factice n'a pas lu le mot de passe"
        );
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
        let issue = tache.await.unwrap();
        assert_eq!(issue.err().as_deref(), Some(CONNEXION_ANNULEE));
        assert!(vide(&app));
    }

    /// Deux ouvertures sous le même onglet : la seconde remplace la première,
    /// qui est tuée, pas abandonnée.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn deux_ouvertures_sous_le_meme_id_tuent_la_premiere() {
        let f = Factice::nouveau(ANNONCE_PUIS_ATTENTE);
        let app = app_de_test();
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .unwrap();
        let premier = app.state::<RdpStore>().inner.lock().unwrap()[&1]
            .id()
            .unwrap();
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .unwrap();
        let second = app.state::<RdpStore>().inner.lock().unwrap()[&1]
            .id()
            .unwrap();
        assert_ne!(premier, second);
        assert_eq!(app.state::<RdpStore>().inner.lock().unwrap().len(), 1);
        assert!(
            mort_sous_deux_secondes(premier).await,
            "le premier sidecar survit"
        );
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
        assert!(mort_sous_deux_secondes(second).await);
    }

    /// Fermer l'onglet ferme d'abord l'entrée standard du processus RDP et
    /// lui laisse le temps de sortir : il retire alors ses fichiers de
    /// travail (`.part`) au lieu de les laisser sur le disque sous un
    /// `kill`. Un processus qui n'en tient pas compte (ici `sleep`) est tué
    /// passé le délai.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn fermer_l_onglet_laisse_le_processus_sortir_proprement() {
        let f = Factice::nouveau(
            "IFS= read -r mdp\necho '5000 j'\n\
             while IFS= read -r ligne; do :; done\n\
             : > \"$D/sortie-propre\"\nexit 0\n",
        );
        let app = app_de_test();
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .unwrap();
        let pid = app.state::<RdpStore>().inner.lock().unwrap()[&1]
            .id()
            .unwrap();
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
        assert!(vide(&app), "l'onglet fermé garde un état");
        assert!(mort_sous_deux_secondes(pid).await, "le sidecar survit");
        assert!(
            f.lire("sortie-propre").is_some(),
            "le sidecar a été tué sans voir la fin de son entrée standard"
        );
    }

    /// Une seconde session ouverte sous le même onglet ne reprend pas le
    /// tampon de diagnostic de la première : une ligne `Error:` de l'ancien
    /// sidecar, écrite avant comme après le remplacement (ici par un
    /// sous-processus qui garde son erreur standard), ne doit pas contrefaire
    /// la raison de la nouvelle session.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn le_diagnostic_d_une_session_remplacee_ne_se_mele_pas_au_nouveau() {
        let f = Factice::nouveau(
            "IFS= read -r mdp\n\
             if [ ! -e \"$D/premier\" ]; then\n\
               : > \"$D/premier\"\n\
               echo '5000 j'\n\
               echo 'Error: avant, de la première session' >&2\n\
               ( i=0; while [ ! -e \"$D/second\" ] && [ $i -lt 250 ]; do sleep 0.02; i=$((i+1)); done; sleep 0.2;\n\
                 echo 'Error: après, de la première session' >&2; : > \"$D/tard\" ) &\n\
               exec sleep 30\n\
             fi\n\
             echo '5000 j'\n\
             echo 'connecté : seconde session' >&2\n\
             : > \"$D/second\"\n\
             exec sleep 30\n",
        );
        let app = app_de_test();
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .unwrap();
        // La ligne de la première session est bien lue avant le remplacement.
        for _ in 0..40 {
            let lu = rdp_diagnostic(app.state::<RdpStore>(), 1, None)
                .await
                .unwrap();
            if lu.contains("avant") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .unwrap();
        // Le sous-processus attend la seconde session au plus 250 tours de
        // 20 ms : il ne survit pas au test si celui-ci échoue avant.
        // Attendre que l'ancien processus ait écrit sa ligne tardive, puis
        // laisser au lecteur le temps de la consommer.
        for _ in 0..100 {
            if f.lire("tard").is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(
            f.lire("tard").is_some(),
            "la ligne tardive n'a pas été écrite"
        );
        let mut lu = String::new();
        for _ in 0..20 {
            lu = rdp_diagnostic(app.state::<RdpStore>(), 1, None)
                .await
                .unwrap();
            if lu.contains("seconde session") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let lu_final = rdp_diagnostic(app.state::<RdpStore>(), 1, None)
            .await
            .unwrap();
        assert!(lu.contains("seconde session"), "{lu:?}");
        assert!(
            !lu_final.contains("première session"),
            "lignes de l'ancien sidecar mêlées : {lu_final:?}"
        );
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
    }

    /// La vérification « l'enfant est-il toujours le nôtre ? » et
    /// l'inscription du journal (et de l'état de sortie) se font d'un seul
    /// tenant : un sidecar qui n'est pas celui de l'onglet n'inscrit rien.
    #[tokio::test]
    async fn un_sidecar_qui_n_est_plus_celui_de_l_onglet_n_inscrit_pas_de_journal() {
        let app = app_de_test();
        let state = app.state::<RdpStore>();
        let mut enfant = tokio::process::Command::new("sh")
            .args(["-c", "exec sleep 5"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let pid = enfant.id();
        let stderr = enfant.stderr.take().unwrap();
        let stdout = enfant.stdout.take().unwrap();
        // L'onglet 1 a été fermé : aucun enfant enregistré sous cet id.
        assert!(!super::suivre_diagnostic(&state, 1, pid, stderr));
        assert!(!super::suivre_sortie(
            &state,
            1,
            pid,
            "h",
            tokio::io::AsyncBufReadExt::lines(tokio::io::BufReader::new(stdout)),
            super::AInscrire::default(),
            Box::new(|_| {}),
        ));
        assert!(
            state.journaux.lock().unwrap().is_empty() && state.sorties.lock().unwrap().is_empty(),
            "journal inscrit pour un onglet fermé"
        );
        let _ = enfant.start_kill();
    }

    /// Un accord « toujours »
    /// qui ne s'inscrit pas se dit à la page, avec sa cause ; inscrit, rien.
    #[tokio::test]
    async fn un_accord_non_inscrit_se_dit_a_la_page() {
        let recus = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let r = recus.clone();
        let emetteur: super::Emetteur = Box::new(move |m| r.lock().unwrap().push(m));
        assert_eq!(
            super::signaler_si_non_inscrit(&emetteur, "x", Ok(Ok(1))),
            None
        );
        let m = super::signaler_si_non_inscrit(
            &emetteur,
            "sécurité RDP standard",
            Ok(Err("rdp.yaml : lecture seule".into())),
        )
        .unwrap();
        assert!(
            m.contains("lecture seule") && m.contains("sécurité RDP standard"),
            "{m}"
        );
        assert!(super::signaler_si_non_inscrit(&emetteur, "VNC en clair", Ok(Ok(0))).is_some());
        assert_eq!(recus.lock().unwrap().len(), 2);
    }

    /// Un enfant lâché
    /// sans `rdp_close` (magasin libéré à la sortie de l'application) doit
    /// mourir avec sa poignée, sinon la session RDP authentifiée survit.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn un_sidecar_lache_sans_rdp_close_est_tue() {
        let f = Factice::nouveau(ANNONCE_PUIS_ATTENTE);
        let app = app_de_test();
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .unwrap();
        let enfant = app
            .state::<RdpStore>()
            .inner
            .lock()
            .unwrap()
            .remove(&1)
            .unwrap();
        let pid = enfant.id().unwrap();
        drop(enfant);
        assert!(
            mort_sous_deux_secondes(pid).await,
            "le sidecar lâché survit"
        );
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
    }

    /// Un sidecar qui n'annonce jamais rien (montage réseau lent, `localectl`
    /// bloqué) ne laisse pas l'onglet sur « connexion » sans fin. Temps figé : les soixante secondes passent d'un
    /// coup, le processus réel dort toujours.
    #[tokio::test(start_paused = true)]
    async fn l_annonce_du_sidecar_est_bornee() {
        let f = Factice::nouveau("IFS= read -r mdp\nexec sleep 30\n");
        let app = app_de_test();
        let e = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .err()
            .unwrap();
        assert!(e.contains("60 s"), "{e}");
        assert!(vide(&app));
    }

    /// Un dossier existant mais jamais désigné par la boîte native est refusé
    /// avant tout lancement ; celui que la fiche du bureau porte déjà passe.
    #[tokio::test]
    async fn un_dossier_partage_non_designe_est_refuse_avant_de_lancer_quoi_que_ce_soit() {
        let _g = with_ssh_config("");
        let f = Factice::nouveau(ANNONCE_PUIS_ATTENTE);
        let app = app_de_test();
        let partage = f.dir.join("maison");
        std::fs::create_dir_all(&partage).unwrap();
        let mut d = f.demande(1, "p");
        d.partage = Some(partage.display().to_string());
        let e = ouvrir_avec(app.handle(), Some(Factice::bin()), d)
            .await
            .err()
            .unwrap();
        assert!(e.contains("boîte de sélection"), "{e}");
        assert!(f.lire("argv").is_none(), "le sidecar a été lancé");
        assert!(vide(&app));
        // Une fiche enregistrée pour ce bureau avec ce dossier fait foi.
        let mut fiche = avash::rdphost::RdpHost::new("b", &f.hote, 3389, "admin", 800, 600);
        fiche.partage = Some(partage.display().to_string());
        avash::rdphost::upsert_host_in(&avash::rdphost::hosts_path(), fiche).unwrap();
        let mut d = f.demande(1, "p");
        d.partage = Some(partage.display().to_string());
        ouvrir_avec(app.handle(), Some(Factice::bin()), d)
            .await
            .unwrap();
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
    }

    /// Un trousseau en panne ne fait pas partir le sidecar avec un mot de
    /// passe vide (que le serveur refuserait par « `LOGON_FAILURE` ») : la
    /// commande demande la saisie, et le front est prévenu une fois.
    #[tokio::test]
    async fn rdp_open_ne_part_pas_avec_un_mot_de_passe_vide_faute_de_trousseau() {
        let _g = crate::commands::tests::with_trousseau_en_panne("");
        let f = Factice::nouveau(ANNONCE_PUIS_ATTENTE);
        let app = app_de_test();
        let signales = crate::commands::tests::ecouter(&app, "trousseau-indisponible");
        for _ in 0..2 {
            let e = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, ""))
                .await
                .err()
                .unwrap();
            assert!(e.contains("trousseau"), "{e}");
            assert!(e.contains("saisis"), "{e}");
        }
        assert!(f.lire("argv").is_none(), "le sidecar a été lancé");
        assert!(vide(&app));
        assert_eq!(signales.lock().unwrap().len(), 1);
    }

    /// L'accord « toujours pour cet hôte » de la sécurité RDP
    /// standard vaut pour les fiches de cette connexion (même hôte, même port,
    /// même utilisateur, en RDP), pas pour leurs voisines, et n'en donne aucun
    /// autre.
    #[test]
    fn l_accord_de_securite_standard_vaut_par_bureau() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        let enregistrer = |id: &str, hote: &str, utilisateur: &str| {
            enregistrer_fiche(
                &app.state::<ChoixLocaux>(),
                Some(id.into()),
                id.into(),
                hote.into(),
                3389,
                utilisateur.into(),
                800,
                600,
                None,
                None,
                None,
            )
            .unwrap();
        };
        let bureau = |id: &str| {
            avash::rdphost::load_hosts()
                .unwrap()
                .into_iter()
                .find(|h| h.id == id)
                .unwrap()
        };
        enregistrer("b1", "srv-1", "admin");
        enregistrer("b2", "srv-2", "admin");
        enregistrer("b3", "srv-1", "une-autre");
        assert!(!bureau("b1").securite_standard, "refusé par défaut");

        assert_eq!(
            super::inscrire_securite_standard("srv-1", 3389, "admin", true),
            Ok(1)
        );
        let b1 = bureau("b1");
        assert!(b1.securite_standard);
        assert!(
            !b1.sans_nla && !b1.tls_herite,
            "un accord n'en donne pas un autre"
        );
        assert!(!bureau("b2").securite_standard, "ni à un autre bureau");
        assert!(
            !bureau("b3").securite_standard,
            "ni au même hôte sous un autre compte"
        );
        assert_eq!(
            super::inscrire_securite_standard("inconnu", 3389, "admin", true),
            Ok(0)
        );
        assert_eq!(
            super::inscrire_securite_standard("srv-1", 3389, "admin", false),
            Ok(1)
        );
        assert!(!bureau("b1").securite_standard);
    }

    /// L'accord survit à une modification de la fiche qui ne touche ni
    /// l'hôte, ni le port, ni l'utilisateur, tombe dès que l'un d'eux change
    /// (il porte sur ce serveur-là), et se retire par une commande à part,
    /// que la fiche propose.
    #[test]
    fn l_accord_survit_a_un_renommage_tombe_si_le_serveur_change_et_se_retire() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        let enregistrer = |nom: &str, hote: &str, port: u16, utilisateur: &str| {
            enregistrer_fiche(
                &app.state::<ChoixLocaux>(),
                Some("b1".into()),
                nom.into(),
                hote.into(),
                port,
                utilisateur.into(),
                800,
                600,
                None,
                None,
                None,
            )
            .unwrap();
        };
        let accord = || {
            avash::rdphost::load_hosts()
                .unwrap()
                .iter()
                .any(|h| h.id == "b1" && h.securite_standard)
        };
        let donner = |hote: &str, port: u16, utilisateur: &str| {
            assert_eq!(
                super::inscrire_securite_standard(hote, port, utilisateur, true),
                Ok(1)
            );
        };
        enregistrer("vieux", "srv-1", 3389, "admin");
        donner("srv-1", 3389, "admin");
        enregistrer("bureau renommé", "srv-1", 3389, "admin");
        assert!(accord(), "un simple renommage a effacé l'accord");
        enregistrer("vieux", "srv-2", 3389, "admin");
        assert!(!accord(), "l'accord a suivi vers un autre hôte");
        donner("srv-2", 3389, "admin");
        enregistrer("vieux", "srv-2", 3390, "admin");
        assert!(!accord(), "l'accord a suivi vers un autre port");
        donner("srv-2", 3390, "admin");
        enregistrer("vieux", "srv-2", 3390, "une-autre");
        assert!(!accord(), "l'accord a suivi vers un autre utilisateur");
        // Et il se retire par sa commande, sans toucher au reste de la fiche.
        donner("srv-2", 3390, "une-autre");
        super::rdp_host_retirer_securite_standard("b1".into()).unwrap();
        assert!(!accord());
        assert!(super::rdp_host_retirer_securite_standard("inconnu".into()).is_err());
        let b1 = avash::rdphost::load_hosts().unwrap().remove(0);
        assert_eq!(
            (b1.name.as_str(), b1.host.as_str(), b1.port),
            ("vieux", "srv-2", 3390)
        );
    }

    /// L'accord s'inscrit dans toutes les fiches d'un même hôte, port et
    /// utilisateur, et se lit dans n'importe laquelle : le retrait porte donc
    /// sur le même trio, sans quoi une jumelle le ferait encore valoir.
    #[tokio::test]
    async fn retirer_l_accord_d_une_fiche_le_retire_de_ses_jumelles() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        let state = app.state::<RdpStore>();
        let enregistrer = |id: &str, utilisateur: &str| {
            enregistrer_fiche(
                &app.state::<ChoixLocaux>(),
                Some(id.into()),
                id.into(),
                "srv-1".into(),
                3389,
                utilisateur.into(),
                800,
                600,
                None,
                None,
                None,
            )
            .unwrap();
        };
        let accord = |id: &str| {
            avash::rdphost::load_hosts()
                .unwrap()
                .iter()
                .any(|h| h.id == id && h.securite_standard)
        };
        enregistrer("b1", "admin");
        enregistrer("b2", "admin");
        enregistrer("b3", "une-autre");
        assert_eq!(
            super::inscrire_securite_standard("srv-1", 3389, "admin", true),
            Ok(2)
        );
        assert_eq!(
            super::inscrire_securite_standard("srv-1", 3389, "une-autre", true),
            Ok(1)
        );
        super::rdp_host_retirer_securite_standard("b1".into()).unwrap();
        assert!(!accord("b1"));
        assert!(!accord("b2"), "l'accord vaut encore par la fiche jumelle");
        let t = std::time::Instant::now();
        let (passe, _) = super::accord_standard_pour(&state, "srv-1", 3389, "admin", t).await;
        assert_eq!(passe, crate::rdp_standard::Passe::Aucun);
        // L'accord d'un autre compte sur le même serveur n'est pas touché.
        assert!(accord("b3"));
    }

    /// Le processus RDP ne reçoit
    /// l'accord que de ce côté-ci : après une décision prise dans la boîte
    /// native, pour l'hôte de la question, et une seule fois. La question
    /// elle-même naît de l'échec de l'ouverture, pas d'un argument de la page.
    #[tokio::test]
    async fn l_accord_ne_passe_au_processus_rdp_qu_apres_la_boite_native_et_une_fois() {
        use crate::rdp_standard::{Decision, MARQUEUR};
        use avash::Verrou as _;
        let _g = with_ssh_config("");
        let f = Factice::nouveau(&format!(
            "IFS= read -r mdp\necho 'Error: {MARQUEUR} cle=2048 empreinte={CLE_MONTREE} Ce serveur ne parle que la sécurité standard.' >&2\nexit 1\n"
        ));
        let app = app_de_test();
        let state = app.state::<RdpStore>();
        let passe = |argv: &str| {
            argv.lines()
                .any(|l| l.starts_with("--securite-rdp-standard"))
        };

        // Première ouverture : refusée, sans drapeau, et la question est née.
        let e = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .err()
            .unwrap();
        assert!(e.contains(MARQUEUR), "{e}");
        assert!(!passe(&f.lire("argv").unwrap()));
        let q = state.questions_standard.verrou().get(&1).cloned().unwrap();
        assert_eq!(
            (q.hote.as_str(), q.port, q.utilisateur.as_str()),
            (f.hote.as_str(), 3389, "admin")
        );

        // Refus dans la boîte : rien n'est retenu, rien ne passe.
        let t = std::time::Instant::now();
        assert!(!super::retenir_decision(&state, &q, Decision::Refus, t));
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(2, "p")).await;
        assert!(!passe(&f.lire("argv").unwrap()));

        // Accord « pour cette fois » : il passe à l'ouverture suivante…
        assert!(super::retenir_decision(&state, &q, Decision::UneFois, t));
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(3, "p")).await;
        let argv = f.lire("argv").unwrap();
        assert!(
            argv.lines().any(|l| l == "--securite-rdp-standard"),
            "{argv}"
        );
        assert!(
            argv.contains(&format!(
                "--securite-rdp-standard\n--cle-rdp-standard\n{CLE_MONTREE}\n"
            )),
            "l'accord porte sur la clé montrée : {argv}"
        );
        // … et une seule fois.
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(4, "p")).await;
        assert!(
            !passe(&f.lire("argv").unwrap()),
            "l'accord a servi deux fois"
        );

        // Sans clé montrée (marqueur sans jetons), aucun accord ne se
        // retient, même sur un « oui » : rien ne passe.
        let mut sans_cle = q.clone();
        sans_cle.empreinte = None;
        assert!(!super::retenir_decision(
            &state,
            &sans_cle,
            Decision::UneFois,
            t
        ));
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(7, "p")).await;
        assert!(!passe(&f.lire("argv").unwrap()), "accord sans clé passé");

        // Un accord pour cet hôte ne vaut pas pour un autre utilisateur.
        assert!(super::retenir_decision(&state, &q, Decision::UneFois, t));
        let mut autre = f.demande(5, "p");
        autre.user = "une-autre".into();
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), autre).await;
        assert!(!passe(&f.lire("argv").unwrap()));
        // Ni passé son délai.
        let vieux = t
            .checked_sub(crate::rdp_standard::VALIDITE * 2)
            .unwrap_or(t);
        if vieux != t {
            state.accords_standard.verrou().clear();
            assert!(super::retenir_decision(
                &state,
                &q,
                Decision::UneFois,
                vieux
            ));
            let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(6, "p")).await;
            assert!(!passe(&f.lire("argv").unwrap()), "un accord périmé a servi");
        }
    }

    /// « Toujours pour cet hôte » ne s'inscrit dans la fiche qu'une fois la
    /// session réellement ouverte en sécurité standard, sous la clé épinglée :
    /// c'est le processus RDP qui le dit, sur sa sortie standard. Une
    /// reconnexion refusée par l'épinglage n'inscrit rien.
    #[tokio::test]
    async fn toujours_ne_s_inscrit_qu_apres_une_session_ouverte_en_securite_standard() {
        use crate::rdp_standard::{Decision, MARQUEUR};
        use avash::Verrou as _;
        let _g = with_ssh_config("");
        let f = Factice::nouveau(&format!(
            "IFS= read -r mdp\necho 'Error: {MARQUEUR} cle=2048 empreinte={CLE_MONTREE} standard seule.' >&2\nexit 1\n"
        ));
        let scenario = |texte: &str| std::fs::write(f.dir.join("scenario.sh"), texte).unwrap();
        let app = app_de_test();
        let state = app.state::<RdpStore>();
        enregistrer_fiche(
            &app.state::<ChoixLocaux>(),
            Some("b1".into()),
            "b".into(),
            f.hote.clone(),
            3389,
            "admin".into(),
            800,
            600,
            None,
            None,
            None,
        )
        .unwrap();
        let inscrit = || {
            avash::rdphost::load_hosts()
                .unwrap()
                .iter()
                .any(|h| h.id == "b1" && h.securite_standard)
        };
        let consentir = |id: u64| {
            let q = state.questions_standard.verrou().get(&id).cloned().unwrap();
            let t = std::time::Instant::now();
            assert!(super::retenir_decision(&state, &q, Decision::Toujours, t));
        };

        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p")).await;
        consentir(1);
        assert!(!inscrit(), "inscrit dès le clic, avant toute session");

        // La reconnexion échoue (clé changée, hôte connu en TLS…) : rien.
        scenario("IFS= read -r mdp\necho 'Error: La clé RSA de h:3389 a changé.' >&2\nexit 1\n");
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(2, "p")).await;
        assert!(!inscrit(), "inscrit alors que la connexion a échoué");

        // La session s'ouvre, mais en TLS (le serveur a été réparé) : rien.
        scenario(&format!(
            "IFS= read -r mdp\necho 'Error: {MARQUEUR} cle=2048 empreinte={CLE_MONTREE} standard seule.' >&2\nexit 1\n"
        ));
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(3, "p")).await;
        consentir(3);
        scenario("IFS= read -r mdp\necho '5000 jeton-factice'\nexec sleep 30\n");
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(4, "p"))
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(
            !inscrit(),
            "inscrit pour une session qui n'est pas en sécurité standard"
        );
        rdp_close(app.state::<RdpStore>(), 4).unwrap();

        // La session s'ouvre en sécurité standard : le processus RDP le dit,
        // et alors seulement l'accord entre dans la fiche.
        scenario(&format!(
            "IFS= read -r mdp\necho 'Error: {MARQUEUR} cle=2048 empreinte={CLE_MONTREE} standard seule.' >&2\nexit 1\n"
        ));
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(5, "p")).await;
        consentir(5);
        scenario(
            "IFS= read -r mdp\necho '5000 jeton-factice'\necho 'SECURITE_STANDARD'\nexec sleep 30\n",
        );
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(6, "p"))
            .await
            .unwrap();
        let debut = std::time::Instant::now();
        while !inscrit() && debut.elapsed() < std::time::Duration::from_secs(5) {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(
            inscrit(),
            "session ouverte en sécurité standard, accord non inscrit"
        );
        rdp_close(app.state::<RdpStore>(), 6).unwrap();
    }

    /// L'accord inscrit dans la fiche passe comme accord MÉMORISÉ : le
    /// processus RDP ne l'honore que sous la clé épinglée.
    #[tokio::test]
    async fn l_accord_de_la_fiche_passe_comme_accord_memorise() {
        let _g = with_ssh_config("");
        let f = Factice::nouveau(ANNONCE_PUIS_ATTENTE);
        let app = app_de_test();
        enregistrer_fiche(
            &app.state::<ChoixLocaux>(),
            Some("b1".into()),
            "b".into(),
            f.hote.clone(),
            3389,
            "admin".into(),
            800,
            600,
            None,
            None,
            None,
        )
        .unwrap();
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .unwrap();
        assert!(!f.lire("argv").unwrap().contains("--securite-rdp-standard"));
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
        assert_eq!(
            super::inscrire_securite_standard(&f.hote, 3389, "admin", true),
            Ok(1)
        );
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(2, "p"))
            .await
            .unwrap();
        let argv = f.lire("argv").unwrap();
        assert!(
            argv.lines()
                .any(|l| l == "--securite-rdp-standard-memorisee"),
            "{argv}"
        );
        assert!(
            !argv.lines().any(|l| l == "--securite-rdp-standard"),
            "{argv}"
        );
        rdp_close(app.state::<RdpStore>(), 2).unwrap();
    }

    /// Une demande d'ouverture VNC vers le sidecar factice.
    fn demande_vnc(f: &Factice, id: u64) -> Demande {
        Demande {
            port: Some(5900),
            user: String::new(),
            options: Options {
                vnc: true,
                ..Options::default()
            },
            ..f.demande(id, "p")
        }
    }

    /// Enregistre une fiche VNC `id` vers `hote:port`.
    fn fiche_vnc(app: &tauri::App<tauri::test::MockRuntime>, id: &str, hote: &str, port: u16) {
        enregistrer_fiche(
            &app.state::<ChoixLocaux>(),
            Some(id.into()),
            id.into(),
            hote.into(),
            port,
            String::new(),
            0,
            0,
            None,
            Some("vnc".into()),
            None,
        )
        .unwrap();
    }

    fn vnc_clair_inscrit(id: &str) -> bool {
        avash::rdphost::load_hosts()
            .unwrap()
            .iter()
            .any(|h| h.id == id && h.vnc_clair)
    }

    /// Le refus marqué du processus de bureau distant.
    fn refus_vnc_clair() -> String {
        format!(
            "IFS= read -r mdp\necho 'Error: {} Ce serveur VNC ne chiffre rien.' >&2\nexit 1\n",
            crate::vnc_clair::MARQUEUR
        )
    }

    /// Le processus de bureau distant ne reçoit `--vnc-clair` que de ce
    /// côté-ci : après une décision prise dans la boîte native, pour l'hôte
    /// de la question, une seule fois, et dans son délai. La question naît de
    /// l'échec d'une ouverture VNC, pas d'un argument de la page.
    #[tokio::test]
    async fn l_accord_au_vnc_en_clair_ne_passe_qu_apres_la_boite_native_et_une_fois() {
        use crate::rdp_standard::Decision;
        use crate::vnc_clair::MARQUEUR;
        use avash::Verrou as _;
        let _g = with_ssh_config("");
        let f = Factice::nouveau(&refus_vnc_clair());
        let app = app_de_test();
        let state = app.state::<RdpStore>();
        let passe = |argv: &str| argv.lines().any(|l| l == "--vnc-clair");

        // Première ouverture : refusée, sans drapeau, et la question est née.
        let e = ouvrir_avec(app.handle(), Some(Factice::bin()), demande_vnc(&f, 1))
            .await
            .err()
            .unwrap();
        assert!(e.contains(MARQUEUR), "{e}");
        assert!(!passe(&f.lire("argv").unwrap()));
        let q = state.questions_vnc_clair.verrou().get(&1).cloned().unwrap();
        assert_eq!((q.hote.as_str(), q.port), (f.hote.as_str(), 5900));

        // Refus dans la boîte : rien n'est retenu, rien ne passe.
        let t = std::time::Instant::now();
        assert!(!super::retenir_decision_vnc_clair(
            &state,
            &q,
            Decision::Refus,
            t
        ));
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), demande_vnc(&f, 2)).await;
        assert!(!passe(&f.lire("argv").unwrap()));

        // Accord « pour cette fois » : il passe à l'ouverture suivante…
        assert!(super::retenir_decision_vnc_clair(
            &state,
            &q,
            Decision::UneFois,
            t
        ));
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), demande_vnc(&f, 3)).await;
        assert!(passe(&f.lire("argv").unwrap()));
        // … et une seule fois.
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), demande_vnc(&f, 4)).await;
        assert!(
            !passe(&f.lire("argv").unwrap()),
            "l'accord a servi deux fois"
        );

        // Il ne vaut ni pour un autre port, ni pour une ouverture RDP vers le
        // même hôte, qui ne le consomme pas non plus.
        assert!(super::retenir_decision_vnc_clair(
            &state,
            &q,
            Decision::UneFois,
            t
        ));
        let mut autre_port = demande_vnc(&f, 5);
        autre_port.port = Some(5901);
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), autre_port).await;
        assert!(!passe(&f.lire("argv").unwrap()));
        let mut en_rdp = f.demande(6, "p");
        en_rdp.port = Some(5900);
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), en_rdp).await;
        assert!(!passe(&f.lire("argv").unwrap()));
        assert!(
            !state.questions_vnc_clair.verrou().contains_key(&6),
            "un échec RDP qui cite le marqueur a posé la question du VNC en clair"
        );
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), demande_vnc(&f, 7)).await;
        assert!(passe(&f.lire("argv").unwrap()), "accord perdu en route");

        // Ni passé son délai.
        let vieux = t
            .checked_sub(crate::rdp_standard::VALIDITE * 2)
            .unwrap_or(t);
        if vieux != t {
            assert!(super::retenir_decision_vnc_clair(
                &state,
                &q,
                Decision::UneFois,
                vieux
            ));
            let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), demande_vnc(&f, 8)).await;
            assert!(!passe(&f.lire("argv").unwrap()), "un accord périmé a servi");
        }
    }

    /// « Toujours pour ce bureau » ne s'inscrit dans la fiche qu'une fois la
    /// session réellement ouverte en clair : c'est le processus de bureau
    /// distant qui le dit, sur sa sortie standard. Un serveur joint sous
    /// `VeNCrypt` malgré l'accord n'inscrit rien.
    #[tokio::test]
    async fn toujours_ne_s_inscrit_qu_apres_une_session_vnc_ouverte_en_clair() {
        use crate::rdp_standard::Decision;
        use avash::Verrou as _;
        let _g = with_ssh_config("");
        let f = Factice::nouveau(&refus_vnc_clair());
        let scenario = |texte: &str| std::fs::write(f.dir.join("scenario.sh"), texte).unwrap();
        let app = app_de_test();
        let state = app.state::<RdpStore>();
        fiche_vnc(&app, "v1", &f.hote, 5900);
        let consentir = |id: u64| {
            let q = state
                .questions_vnc_clair
                .verrou()
                .get(&id)
                .cloned()
                .unwrap();
            let t = std::time::Instant::now();
            assert!(super::retenir_decision_vnc_clair(
                &state,
                &q,
                Decision::Toujours,
                t
            ));
        };

        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), demande_vnc(&f, 1)).await;
        consentir(1);
        assert!(
            !vnc_clair_inscrit("v1"),
            "inscrit dès le clic, avant toute session"
        );

        // La session s'ouvre, mais chiffrée (le serveur offre VeNCrypt) : rien.
        scenario("IFS= read -r mdp\necho '5000 jeton-factice'\nexec sleep 30\n");
        ouvrir_avec(app.handle(), Some(Factice::bin()), demande_vnc(&f, 2))
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(
            !vnc_clair_inscrit("v1"),
            "inscrit pour une session qui n'est pas en clair"
        );
        rdp_close(app.state::<RdpStore>(), 2).unwrap();

        // La session s'ouvre en clair : le processus le dit, et alors
        // seulement l'accord entre dans la fiche.
        scenario(&refus_vnc_clair());
        let _ = ouvrir_avec(app.handle(), Some(Factice::bin()), demande_vnc(&f, 3)).await;
        consentir(3);
        scenario("IFS= read -r mdp\necho '5000 jeton-factice'\necho 'VNC_CLAIR'\nexec sleep 30\n");
        ouvrir_avec(app.handle(), Some(Factice::bin()), demande_vnc(&f, 4))
            .await
            .unwrap();
        let debut = std::time::Instant::now();
        while !vnc_clair_inscrit("v1") && debut.elapsed() < std::time::Duration::from_secs(5) {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(
            vnc_clair_inscrit("v1"),
            "session ouverte en clair, accord non inscrit"
        );
        rdp_close(app.state::<RdpStore>(), 4).unwrap();

        // Sans accord « toujours », la même annonce n'inscrit rien.
        assert_eq!(super::inscrire_vnc_clair(&f.hote, 5900, false), Ok(1));
        ouvrir_avec(app.handle(), Some(Factice::bin()), demande_vnc(&f, 5))
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(!vnc_clair_inscrit("v1"), "inscrit sans accord « toujours »");
        rdp_close(app.state::<RdpStore>(), 5).unwrap();
    }

    /// L'accord de la fiche passe le drapeau à chaque ouverture VNC vers ce
    /// serveur ; il vaut par bureau (hôte et port, en VNC), survit à un
    /// renommage, tombe si le serveur ou le protocole change, et se retire,
    /// jumelles comprises, par la commande que la fiche propose.
    #[tokio::test]
    async fn l_accord_au_vnc_en_clair_de_la_fiche_vaut_par_bureau_et_se_retire() {
        let _g = with_ssh_config("");
        let f = Factice::nouveau(ANNONCE_PUIS_ATTENTE);
        let app = app_de_test();
        let passe = || f.lire("argv").unwrap().lines().any(|l| l == "--vnc-clair");
        fiche_vnc(&app, "v1", &f.hote, 5900);
        fiche_vnc(&app, "v2", &f.hote, 5900);
        fiche_vnc(&app, "v3", &f.hote, 5901);
        fiche_vnc(&app, "v4", "un-autre-hote", 5900);
        // Une fiche RDP vers le même hôte et le même port n'est pas concernée.
        enregistrer_fiche(
            &app.state::<ChoixLocaux>(),
            Some("r1".into()),
            "r1".into(),
            f.hote.clone(),
            5900,
            "admin".into(),
            800,
            600,
            None,
            None,
            None,
        )
        .unwrap();
        assert!(!vnc_clair_inscrit("v1"), "refusé par défaut");
        ouvrir_avec(app.handle(), Some(Factice::bin()), demande_vnc(&f, 1))
            .await
            .unwrap();
        assert!(!passe(), "drapeau passé sans accord");
        rdp_close(app.state::<RdpStore>(), 1).unwrap();

        assert_eq!(super::inscrire_vnc_clair(&f.hote, 5900, true), Ok(2));
        assert!(vnc_clair_inscrit("v1") && vnc_clair_inscrit("v2"));
        assert!(!vnc_clair_inscrit("v3"), "ni à un autre port");
        assert!(!vnc_clair_inscrit("v4"), "ni à un autre hôte");
        assert!(!vnc_clair_inscrit("r1"), "ni à une fiche RDP");
        let v1 = avash::rdphost::load_hosts()
            .unwrap()
            .into_iter()
            .find(|h| h.id == "v1")
            .unwrap();
        assert!(
            !v1.securite_standard && !v1.sans_nla && !v1.tls_herite,
            "un accord n'en donne pas un autre"
        );
        assert_eq!(super::inscrire_vnc_clair("inconnu", 5900, true), Ok(0));

        ouvrir_avec(app.handle(), Some(Factice::bin()), demande_vnc(&f, 2))
            .await
            .unwrap();
        assert!(passe(), "l'accord de la fiche n'a pas passé le drapeau");
        rdp_close(app.state::<RdpStore>(), 2).unwrap();
        // Vers un autre port du même hôte : rien.
        let mut autre_port = demande_vnc(&f, 3);
        autre_port.port = Some(5901);
        ouvrir_avec(app.handle(), Some(Factice::bin()), autre_port)
            .await
            .unwrap();
        assert!(!passe());
        rdp_close(app.state::<RdpStore>(), 3).unwrap();

        // Renommer la fiche garde l'accord ; changer de port le fait tomber ;
        // repasser la fiche en RDP aussi.
        let enregistrer = |id: &str, nom: &str, port: u16, protocole: &str| {
            enregistrer_fiche(
                &app.state::<ChoixLocaux>(),
                Some(id.into()),
                nom.into(),
                f.hote.clone(),
                port,
                "admin".into(),
                0,
                0,
                None,
                Some(protocole.into()),
                None,
            )
            .unwrap();
        };
        enregistrer("v1", "renommée", 5900, "vnc");
        assert!(vnc_clair_inscrit("v1"), "perdu au renommage");
        enregistrer("v1", "renommée", 5902, "vnc");
        assert!(!vnc_clair_inscrit("v1"), "gardé pour un autre serveur");
        assert_eq!(super::inscrire_vnc_clair(&f.hote, 5902, true), Ok(1));
        enregistrer("v1", "renommée", 5902, "rdp");
        assert!(!vnc_clair_inscrit("v1"), "gardé après le passage en RDP");

        // Le retrait vaut pour les jumelles, et rien ne permet de donner.
        fiche_vnc(&app, "v5", &f.hote, 5900);
        assert_eq!(super::inscrire_vnc_clair(&f.hote, 5900, true), Ok(2));
        super::rdp_host_retirer_vnc_clair("v5".into()).unwrap();
        assert!(!vnc_clair_inscrit("v5") && !vnc_clair_inscrit("v2"));
        assert!(super::rdp_host_retirer_vnc_clair("inconnu".into()).is_err());
        ouvrir_avec(app.handle(), Some(Factice::bin()), demande_vnc(&f, 4))
            .await
            .unwrap();
        assert!(!passe(), "drapeau passé après le retrait");
        rdp_close(app.state::<RdpStore>(), 4).unwrap();
    }

    /// Même règle à l'enregistrement de la fiche : désigné, ou inchangé.
    #[test]
    fn le_dossier_partage_d_une_fiche_doit_etre_designe_ou_inchange() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        let base = avash::repertoire_personnel().unwrap();
        let (choisi, autre) = (base.join("choisi"), base.join("autre"));
        std::fs::create_dir_all(&choisi).unwrap();
        std::fs::create_dir_all(&autre).unwrap();
        let enregistrer = |partage: &PathBuf| {
            enregistrer_fiche(
                &app.state::<ChoixLocaux>(),
                Some("b1".into()),
                "b".into(),
                "srv".into(),
                3389,
                "admin".into(),
                800,
                600,
                None,
                None,
                Some(partage.display().to_string()),
            )
        };
        let e = enregistrer(&choisi).unwrap_err();
        assert!(e.contains("boîte de sélection"), "{e}");
        app.state::<ChoixLocaux>()
            .retenir_partages([choisi.clone()]);
        enregistrer(&choisi).unwrap();
        // Une autre application (état neuf) : le dossier inchangé passe, un
        // autre dossier jamais désigné non.
        let neuve = app_de_test();
        enregistrer_fiche(
            &neuve.state::<ChoixLocaux>(),
            Some("b1".into()),
            "b".into(),
            "srv".into(),
            3389,
            "admin".into(),
            800,
            600,
            None,
            None,
            Some(choisi.display().to_string()),
        )
        .unwrap();
        assert!(enregistrer_fiche(
            &neuve.state::<ChoixLocaux>(),
            Some("b1".into()),
            "b".into(),
            "srv".into(),
            3389,
            "admin".into(),
            800,
            600,
            None,
            None,
            Some(autre.display().to_string()),
        )
        .is_err());
    }

    /// Le trousseau ne garde pas un mot de passe qui ouvrirait
    /// le protocole de l'entrée standard.
    #[tokio::test]
    async fn un_mot_de_passe_a_saut_de_ligne_ne_se_memorise_pas() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        let e = rdp_password_save(
            "srv".into(),
            3389,
            "admin".into(),
            "x\nAUTORISE /etc/passwd".into(),
            None,
        )
        .await
        .unwrap_err();
        assert!(e.contains("saut de ligne"), "{e}");
        assert!(
            !rdp_password_known(
                app.handle().clone(),
                "srv".into(),
                3389,
                "admin".into(),
                None
            )
            .await
        );
    }

    /// RDP et VNC vers le même serveur ont deux comptes distincts.
    #[tokio::test]
    async fn le_mot_de_passe_rdp_se_memorise_se_relit_et_s_oublie_par_protocole() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        let connu = |proto: &'static str| {
            rdp_password_known(
                app.handle().clone(),
                "srv".into(),
                3389,
                "admin".into(),
                Some(proto.into()),
            )
        };
        rdp_password_save(
            "srv".into(),
            3389,
            "admin".into(),
            "a".into(),
            Some("rdp".into()),
        )
        .await
        .unwrap();
        assert!(connu("rdp").await);
        assert!(!connu("vnc").await);
        rdp_password_forget("srv".into(), 3389, "admin".into(), Some("rdp".into()))
            .await
            .unwrap();
        assert!(!connu("rdp").await);
    }

    fn fiche(app: &tauri::App<tauri::test::MockRuntime>, id: &str, host: &str) {
        enregistrer_fiche(
            &app.state::<ChoixLocaux>(),
            Some(id.into()),
            id.into(),
            host.into(),
            3389,
            "admin".into(),
            800,
            600,
            None,
            None,
            None,
        )
        .unwrap();
    }

    async fn connu(app: &tauri::App<tauri::test::MockRuntime>, host: &str) -> bool {
        rdp_password_known(
            app.handle().clone(),
            host.into(),
            3389,
            "admin".into(),
            None,
        )
        .await
    }

    /// Déplacer le secret d'un bureau modifié (après l'accord de la boîte
    /// native) : copié vers le nouveau compte, l'ancien n'est oublié que si
    /// plus aucun bureau ne le partage.
    #[tokio::test]
    async fn deplacer_le_mot_de_passe_d_un_bureau_n_oublie_l_ancien_que_s_il_est_orphelin() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        fiche(&app, "a", "srv");
        fiche(&app, "b", "srv");
        rdp_password_save("srv".into(), 3389, "admin".into(), "s".into(), None)
            .await
            .unwrap();
        fiche(&app, "a", "srv2");
        let deplacer = |de: &str, vers: &str| {
            super::deplacer_mot_de_passe(
                &super::compte(None, "admin", de, 3389),
                &super::compte(None, "admin", vers, 3389),
            )
        };
        deplacer("srv", "srv2").unwrap();
        assert!(connu(&app, "srv2").await);
        assert!(
            connu(&app, "srv").await,
            "« b » partage encore l'ancien compte"
        );
        // Seul bureau vers srv3 : déplacé vers srv4, l'ancien est oublié.
        fiche(&app, "c", "srv3");
        rdp_password_save("srv3".into(), 3389, "admin".into(), "t".into(), None)
            .await
            .unwrap();
        fiche(&app, "c", "srv4");
        deplacer("srv3", "srv4").unwrap();
        assert!(connu(&app, "srv4").await);
        assert!(!connu(&app, "srv3").await);
    }

    /// `rdp_host_save` d'une fiche existante, avec les champs donnés.
    async fn resauver(
        app: &tauri::App<tauri::test::MockRuntime>,
        id: &str,
        host: &str,
        user: &str,
        reprendre: Option<bool>,
    ) -> super::FicheEnregistree {
        super::rdp_host_save(
            app.handle().clone(),
            Some(id.into()),
            id.into(),
            host.into(),
            3389,
            user.into(),
            800,
            600,
            None,
            None,
            None,
            reprendre,
            None,
        )
        .await
        .unwrap()
    }

    /// Un script de la page qui
    /// repointe un bureau vers son serveur n'emporte pas le mot de passe
    /// mémorisé : le natif tient les deux comptes, et vers un autre serveur
    /// il faut l'accord de la boîte native (aucune dans l'application de
    /// test : refus). Le secret reste sous l'ancien compte.
    #[tokio::test]
    async fn le_mot_de_passe_ne_suit_pas_vers_un_autre_hote_sans_accord() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        fiche(&app, "a", "srv");
        rdp_password_save("srv".into(), 3389, "admin".into(), "s".into(), None)
            .await
            .unwrap();
        let r = resauver(&app, "a", "essai.invalid", "admin", None).await;
        assert_eq!(r.fiche.host, "essai.invalid");
        assert_eq!(r.avertissement, None);
        assert!(
            !connu(&app, "essai.invalid").await,
            "le mot de passe a suivi vers un serveur choisi par la page"
        );
        assert!(connu(&app, "srv").await, "secret perdu");
    }

    /// Même serveur, autre utilisateur : le secret suit sans question ; et
    /// `reprendre_mot_de_passe: false` (mot de passe saisi) n'y touche pas.
    #[tokio::test]
    async fn changer_d_utilisateur_sur_le_meme_bureau_deplace_sans_question() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        let compte = |u: &str| super::compte(None, u, "srv", 3389);
        fiche(&app, "a", "srv");
        rdp_password_save("srv".into(), 3389, "admin".into(), "s".into(), None)
            .await
            .unwrap();
        resauver(&app, "a", "srv", "root", None).await;
        assert!(avash::secrets::charger(&compte("root")).unwrap().is_some());
        assert!(avash::secrets::charger(&compte("admin")).unwrap().is_none());
        resauver(&app, "a", "srv", "autre", Some(false)).await;
        assert!(avash::secrets::charger(&compte("autre")).unwrap().is_none());
        assert!(avash::secrets::charger(&compte("root")).unwrap().is_some());
    }

    /// Un nouveau compte qui
    /// porte déjà un mot de passe le garde : il appartient à ce serveur.
    #[test]
    fn deplacer_vers_un_compte_deja_pourvu_ne_l_ecrase_pas() {
        let _g = with_ssh_config("");
        let (a, b) = (
            super::compte(None, "adm", "srv1", 3389),
            super::compte(None, "adm", "srv2", 3389),
        );
        avash::secrets::save(&a, "P1").unwrap();
        avash::secrets::save(&b, "P2").unwrap();
        super::deplacer_mot_de_passe(&a, &b).unwrap();
        assert_eq!(avash::secrets::charger(&b).unwrap().unwrap().as_str(), "P2");
        assert_eq!(avash::secrets::charger(&a).unwrap().unwrap().as_str(), "P1");
    }

    /// Un trousseau en panne
    /// n'est pas confondu avec « rien à déplacer » : le déplacement le dit, et
    /// `rdp_host_save` rend la fiche avec un avertissement.
    #[tokio::test]
    async fn deplacer_sous_trousseau_en_panne_le_dit() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        fiche(&app, "a", "srv");
        crate::commands::tests::poser_variable("AVASH_TROUSSEAU", Some("panne".as_ref()));
        let e = super::deplacer_mot_de_passe(
            &super::compte(None, "adm", "srv1", 3389),
            &super::compte(None, "adm", "srv2", 3389),
        )
        .unwrap_err();
        assert!(e.contains("n'a pas pu être déplacé"), "{e}");
        let r = resauver(&app, "a", "srv", "root", None).await;
        assert_eq!(r.fiche.user, "root");
        assert!(
            r.avertissement
                .is_some_and(|a| a.contains("n'a pas pu être déplacé")),
            "panne passée sous silence"
        );
    }

    /// Supprimer un bureau
    /// quand le trousseau refuse l'oubli le dit, au lieu de laisser le secret
    /// en place en silence.
    #[tokio::test]
    async fn supprimer_un_bureau_sous_trousseau_en_panne_le_signale() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        fiche(&app, "a", "srv");
        crate::commands::tests::poser_variable("AVASH_TROUSSEAU", Some("panne".as_ref()));
        let avertissement = rdp_host_delete("a".into()).await.unwrap();
        assert!(
            avertissement.is_some_and(|a| a.contains("n'a pas pu être oublié")),
            "oubli du secret échoué en silence"
        );
        assert_eq!(avash::rdphost::load_hosts().unwrap(), Vec::new());
    }

    /// Renommer un bureau garde
    /// « sans NLA » et « TLS hérité » ; changer d'hôte les retire.
    #[test]
    fn renommer_un_bureau_garde_sans_nla_et_tls_herite_et_changer_d_hote_les_retire() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        let enregistrer = |hote: &str, nom: &str| {
            enregistrer_fiche(
                &app.state::<ChoixLocaux>(),
                Some("b1".into()),
                nom.into(),
                hote.into(),
                3389,
                "admin".into(),
                800,
                600,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let lire = || {
            avash::rdphost::load_hosts_brut_from(&avash::rdphost::hosts_path())
                .unwrap()
                .into_iter()
                .find(|h| h.id == "b1")
                .unwrap()
        };
        enregistrer("srv", "b");
        super::rdp_host_set_sans_nla("b1".into(), true).unwrap();
        super::rdp_host_set_tls_herite("b1".into(), true).unwrap();
        enregistrer("srv", "renommé");
        let h = lire();
        assert!(h.sans_nla && h.tls_herite, "accords perdus au renommage");
        enregistrer("autre", "renommé");
        let h = lire();
        assert!(
            !h.sans_nla && !h.tls_herite,
            "accords gardés vers un autre serveur"
        );
    }

    /// Le dossier partagé ne suit pas une fiche qu'on repointe vers un autre
    /// serveur : sur une application neuve (aucune désignation), il faut le
    /// choisir de nouveau, et l'ouverture vers cet autre serveur le refuse.
    #[tokio::test]
    async fn le_dossier_partage_ne_suit_pas_une_fiche_qui_change_de_serveur() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        let dossier = avash::repertoire_personnel().unwrap().join("partage");
        std::fs::create_dir_all(&dossier).unwrap();
        app.state::<ChoixLocaux>()
            .retenir_partages([dossier.clone()]);
        let enregistrer = |app: &tauri::App<tauri::test::MockRuntime>, hote: &str, user: &str| {
            enregistrer_fiche(
                &app.state::<ChoixLocaux>(),
                Some("b1".into()),
                "b".into(),
                hote.into(),
                3389,
                user.into(),
                800,
                600,
                None,
                None,
                Some(dossier.display().to_string()),
            )
        };
        enregistrer(&app, "srv", "admin").unwrap();
        let neuve = app_de_test();
        // Même serveur : inchangé, accepté.
        enregistrer(&neuve, "srv", "admin").unwrap();
        let e = enregistrer(&neuve, "essai.invalid", "x").unwrap_err();
        assert!(e.contains("boîte de sélection"), "{e}");
        let f = Factice::nouveau(ANNONCE_PUIS_ATTENTE);
        let mut d = f.demande(1, "p");
        d.host = "essai.invalid".into();
        d.partage = Some(dossier.display().to_string());
        let e = ouvrir_avec(neuve.handle(), Some(Factice::bin()), d)
            .await
            .err()
            .unwrap();
        assert!(e.contains("boîte de sélection"), "{e}");
        assert!(f.lire("argv").is_none(), "le processus RDP a été lancé");
    }

    /// Une désignation porte son
    /// objet : un dossier déposé sur la fenêtre (envoi) ne sert pas de
    /// lecteur redirigé ; un dossier choisi pour un partage ne vaut que pour
    /// le premier serveur qui s'en sert.
    #[test]
    fn une_designation_vaut_pour_son_objet_et_son_premier_serveur() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        let choix = app.state::<ChoixLocaux>();
        let dossier = avash::repertoire_personnel().unwrap().join("projets");
        std::fs::create_dir_all(&dossier).unwrap();
        let p = dossier.display().to_string();
        choix.retenir([dossier.clone()]);
        assert!(!super::partage_designe(
            &choix,
            &[],
            "essai.invalid",
            3389,
            "x",
            &p
        ));
        assert!(enregistrer_fiche(
            &choix,
            Some("b1".into()),
            "b".into(),
            "srv".into(),
            3389,
            "admin".into(),
            800,
            600,
            None,
            None,
            Some(p.clone()),
        )
        .is_err());
        choix.retenir_partages([dossier.clone()]);
        assert!(super::partage_designe(
            &choix,
            &[],
            "srv",
            3389,
            "admin",
            &p
        ));
        assert!(super::partage_designe(
            &choix,
            &[],
            "srv",
            3389,
            "admin",
            &p
        ));
        assert!(
            !super::partage_designe(&choix, &[], "essai.invalid", 3389, "admin", &p),
            "le dossier choisi pour un bureau sert à un autre"
        );
        // Le choisir de nouveau le délie.
        choix.retenir_partages([dossier.clone()]);
        assert!(super::partage_designe(
            &choix,
            &[],
            "essai.invalid",
            3389,
            "admin",
            &p
        ));
        // Choisi pour un partage, il ne vaut pas envoi.
        assert!(choix.designe(&dossier), "désigné plus haut comme envoi");
        let autre = avash::repertoire_personnel()
            .unwrap()
            .join("seulement-partage");
        choix.retenir_partages([autre.clone()]);
        assert!(!choix.designe(&autre));
    }

    /// Supprimer un bureau n'oublie son secret que s'il est le dernier à s'en
    /// servir.
    #[tokio::test]
    async fn supprimer_un_bureau_n_oublie_son_secret_que_s_il_est_orphelin() {
        let _g = with_ssh_config("");
        let app = app_de_test();
        fiche(&app, "a", "srv");
        fiche(&app, "b", "srv");
        rdp_password_save("srv".into(), 3389, "admin".into(), "s".into(), None)
            .await
            .unwrap();
        rdp_host_delete("a".into()).await.unwrap();
        assert!(connu(&app, "srv").await);
        rdp_host_delete("b".into()).await.unwrap();
        assert!(!connu(&app, "srv").await);
    }

    /// Le lot que le
    /// sidecar annonce sur sa sortie standard est retenu pour la boîte native,
    /// avec l'hôte de la session ; l'accord part sur son entrée standard, une
    /// ligne `ACCORD <lot> <empreinte> <dossier>`, et ne sert qu'une fois, pour le dernier
    /// lot annoncé seulement. Fermer l'onglet oublie le lot.
    #[tokio::test]
    async fn le_lot_annonce_par_le_sidecar_attend_l_accord_natif() {
        let f = Factice::nouveau(
            "IFS= read -r mdp\n\
             echo '5000 j'\n\
             echo 'FICHIERS {\"lot\":4,\"empreinte\":\"0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f\",\"nombre\":1,\"octets\":3,\"fichiers\":[{\"chemin\":\"a.txt\",\"taille\":3,\"dossier\":false}]}'\n\
             while IFS= read -r l; do printf '%s\\n' \"$l\" >> \"$D/suite\"; done\n",
        );
        let app = app_de_test();
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .unwrap();
        let state = app.state::<RdpStore>();
        let mut attendu = None;
        for _ in 0..100 {
            attendu = lot_en_attente(&state, 1);
            if attendu.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let (lot, hote) = attendu.expect("le lot annoncé n'a pas été retenu");
        assert_eq!((lot.numero, lot.nombre, lot.octets), (4, 1, 3));
        assert_eq!(hote, f.hote);
        let dossier = f.dir.join("recus");
        accorder(&state, 1, &lot, &dossier).await.unwrap();
        let mut lu = String::new();
        for _ in 0..100 {
            lu = f.lire("suite").unwrap_or_default();
            if !lu.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(
            lu,
            format!("ACCORD 4 {} {}\n", "0f".repeat(32), dossier.display())
        );
        assert!(!prendre_lot(&state, 1, 5), "un autre lot ne se prend pas");
        assert!(prendre_lot(&state, 1, 4));
        assert!(!prendre_lot(&state, 1, 4), "un lot ne se prend qu'une fois");
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
        assert!(lot_en_attente(&state, 1).is_none());
    }

    /// Un script de la page ne peut pas empiler les boîtes natives en
    /// rappelant une commande de consentement en boucle, ni en changeant de
    /// numéro d'onglet : une seule boîte à la fois pour toute l'application,
    /// et un répit après « Annuler » pour la même cible, qui double à chaque
    /// refus consécutif.
    #[tokio::test]
    async fn une_seule_boite_de_consentement_a_la_fois_et_un_repit_apres_refus() {
        let app = app_de_test();
        let state = app.state::<RdpStore>();
        let t0 = std::time::Instant::now();
        let mut garde = super::reserver_boite(&state, "srv:3389", t0).expect("première boîte");
        assert!(
            super::reserver_boite(&state, "srv:3389", t0).is_err(),
            "deux boîtes pour une cible"
        );
        assert!(
            super::reserver_boite(&state, "autre:3389", t0).is_err(),
            "deux boîtes ouvertes à la fois"
        );
        garde.refusee();
        drop(garde);
        let apres = std::time::Instant::now();
        assert!(
            super::reserver_boite(&state, "srv:3389", apres).is_err(),
            "pas de répit après « Annuler »"
        );
        // Une autre cible n'attend pas le répit de la première.
        drop(super::reserver_boite(&state, "autre:3389", apres).expect("autre cible"));
        let plus_tard = apres + super::REPIT_APRES_REFUS;
        let mut garde = super::reserver_boite(&state, "srv:3389", plus_tard).expect("répit écoulé");
        // Second refus consécutif : le répit double.
        garde.refusee();
        drop(garde);
        let apres = std::time::Instant::now();
        assert!(
            super::reserver_boite(&state, "srv:3389", apres + super::REPIT_APRES_REFUS).is_err()
        );
        drop(
            super::reserver_boite(&state, "srv:3389", apres + super::REPIT_APRES_REFUS * 2)
                .expect("répit doublé écoulé"),
        );
        // Une réponse qui n'est pas un refus remet le compte à zéro.
        drop(super::reserver_boite(&state, "srv:3389", std::time::Instant::now()).unwrap());
        assert_eq!(super::repit(1), super::REPIT_APRES_REFUS);
        assert_eq!(super::repit(40), super::REPIT_MAX);
    }

    /// La page voit les frappes du canevas ; Entrée ne doit pas accepter.
    /// « Recevoir » n'est jamais le premier bouton (celui par défaut sous
    /// Windows et macOS), et seule la réponse exacte « Recevoir » accepte :
    /// Échap, la fermeture ou toute autre réponse refusent.
    /// Sous GTK la description est une chaîne de format ; un `%` venu
    /// du distant y est doublé, et un octet nul est retiré partout.
    #[test]
    fn le_texte_d_une_boite_ne_porte_ni_format_ni_octet_nul() {
        let rendu = super::texte_de_boite("a%s%n\0b 100% fe80::1%eth0");
        assert!(!rendu.contains('\0'));
        if cfg!(any(windows, target_os = "macos")) {
            assert_eq!(rendu, "a%s%nb 100% fe80::1%eth0");
        } else {
            assert_eq!(rendu, "a%%s%%nb 100%% fe80::1%%eth0");
            assert!(!rendu.replace("%%", "").contains('%'));
        }
    }

    #[test]
    fn seule_la_reponse_recevoir_accepte_la_reception() {
        use tauri_plugin_dialog::MessageDialogResult as R;
        let (oui, non) = ("Recevoir", "Annuler");
        assert!(super::accepte(&R::Custom(oui.to_owned()), oui));
        for r in [R::Ok, R::Cancel, R::Yes, R::No, R::Custom(non.to_owned())] {
            assert!(!super::accepte(&r, oui), "{r:?} accepte");
        }
        // « Recevoir » ne doit jamais tenir la place « cancel » (celle de la
        // croix et d'Échap), ni la première (Entrée sous Windows et macOS).
        for anglais in [false, true] {
            let tauri_plugin_dialog::MessageDialogButtons::YesNoCancelCustom(
                premier,
                milieu,
                ferme,
            ) = super::boutons_consentement(oui, non, anglais)
            else {
                panic!("trois boutons attendus");
            };
            assert_eq!(milieu, oui, "« Recevoir » au milieu");
            assert_eq!(ferme, non, "la fermeture vaut « Annuler »");
            assert_ne!(premier, oui, "Entrée ne reçoit pas");
            for refus in [&premier, &ferme] {
                assert!(!super::accepte(&R::Custom(refus.clone()), oui));
            }
        }
    }

    /// Quand le distant
    /// change son presse-papiers, le lot annoncé est caduc ; le processus le
    /// dit (`FICHIERS_CADUC`) et le parent l'oublie, au lieu de proposer
    /// encore une boîte pour une copie qui n'existe plus.
    #[tokio::test]
    async fn un_lot_rendu_caduc_par_le_sidecar_est_oublie() {
        let f = Factice::nouveau(
            "IFS= read -r mdp\n\
             echo '5000 j'\n\
             echo 'FICHIERS {\"lot\":4,\"empreinte\":\"00\",\"nombre\":1,\"octets\":3,\"fichiers\":[]}'\n\
             while [ ! -e \"$D/vu\" ]; do sleep 0.02; done\n\
             echo 'FICHIERS_CADUC'\n\
             exec sleep 30\n",
        );
        let app = app_de_test();
        ouvrir_avec(app.handle(), Some(Factice::bin()), f.demande(1, "p"))
            .await
            .unwrap();
        let state = app.state::<RdpStore>();
        for _ in 0..100 {
            if lot_en_attente(&state, 1).is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(lot_en_attente(&state, 1).is_some(), "lot non retenu");
        std::fs::write(f.dir.join("vu"), b"").unwrap();
        let mut oublie = false;
        for _ in 0..100 {
            if lot_en_attente(&state, 1).is_none() {
                oublie = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(oublie, "lot caduc encore proposé");
        rdp_close(app.state::<RdpStore>(), 1).unwrap();
    }

    /// Si l'accord ne part pas (session fermée entre-temps), le
    /// dossier neuf du lot, encore vide, ne reste pas sur le disque.
    #[tokio::test]
    async fn un_accord_qui_ne_part_pas_ne_laisse_pas_de_dossier_vide() {
        let app = app_de_test();
        let state = app.state::<RdpStore>();
        let d = std::env::temp_dir().join(format!("avash-accord-rate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let lot = crate::rdp_reception::Lot {
            numero: 1,
            empreinte: "0f".repeat(32),
            nombre: 1,
            caches: 0,
            octets: 1,
            tailles_inconnues: 0,
            fichiers: Vec::new(),
        };
        assert!(super::accorder_ou_retirer(&state, 9, &lot, &d)
            .await
            .is_err());
        assert!(!d.exists(), "dossier vide laissé après un accord manqué");
    }

    /// Un fichier reçu ne s'ouvre pas d'un clic : seul un dossier existant, en
    /// chemin absolu, est confié au gestionnaire de fichiers.
    #[tokio::test]
    async fn rdp_ouvrir_dossier_refuse_un_fichier_et_un_chemin_relatif() {
        let app = app_de_test();
        for chemin in ["/etc/passwd", "relatif"] {
            // Même désignés : un fichier ou un chemin relatif ne s'ouvre pas.
            app.state::<RdpStore>()
                .dossiers_recus
                .lock()
                .unwrap()
                .push(PathBuf::from(chemin));
            let e = rdp_ouvrir_dossier(app.state::<RdpStore>(), chemin.into())
                .await
                .unwrap_err();
            assert!(e.contains("dossier"), "{e}");
        }
    }

    /// La commande n'ouvre que les dossiers de réception que l'application a
    /// elle-même créés, jamais un dossier que la page nomme (`~/.ssh`, un
    /// partage réseau, un dossier piégé de `.desktop`).
    #[tokio::test]
    async fn seul_un_dossier_de_reception_cree_par_l_application_s_ouvre() {
        let app = app_de_test();
        let state = app.state::<RdpStore>();
        let quelconque = std::env::temp_dir();
        assert!(
            super::dossier_ouvrable(&state, &quelconque.display().to_string()).is_err(),
            "un dossier nommé par la page s'ouvre"
        );
        state
            .dossiers_recus
            .lock()
            .unwrap()
            .push(quelconque.clone());
        assert_eq!(
            super::dossier_ouvrable(&state, &quelconque.display().to_string()),
            Ok(quelconque)
        );
    }
}
