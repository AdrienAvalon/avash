//! Pseudo-console de Windows (`ConPTY`).
//!
//! Deux tubes relient l'application à la pseudo-console : l'un porte ce que
//! l'on tape, l'autre ce que le programme affiche. Le programme se crée
//! attaché à la pseudo-console par une liste d'attributs de démarrage.
//!
//! Durée de vie, dans l'ordre que Windows impose :
//! - les bouts de tube remis à la pseudo-console se ferment chez nous dès le
//!   programme créé, sans quoi la fin de la session ne se verrait jamais ;
//! - la sortie ne se termine pas à la mort du programme mais à la fermeture
//!   de la pseudo-console : [`Controle::attendre`] puis [`Controle::fermer`]
//!   se font depuis un autre fil que celui qui lit, et ce fil lit jusqu'au
//!   bout, la fermeture pouvant encore émettre un dernier écran.
//!
//! La pseudo-console date de Windows 10 1809 (Windows Server 2019). Ses trois
//! fonctions sont cherchées à l'exécution : importées à l'édition de liens,
//! elles empêcheraient toute l'application de démarrer sur un Windows plus
//! ancien, qui n'y perd ici que le terminal local.

use crate::bloc_environnement;
use crate::ligne_de_commande;
use crate::{Commande, Session, Taille};
use std::collections::BTreeMap;
use std::ffi::{c_void, OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::ptr;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Console::{COORD, HPCON};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
    InitializeProcThreadAttributeList, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject, CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT, INFINITE,
    PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

fn coord(taille: Taille) -> COORD {
    // Bornée à `Taille::MAX` (1000) : tient dans un entier signé de 16 bits.
    COORD {
        X: i16::try_from(taille.colonnes()).unwrap_or(i16::MAX),
        Y: i16::try_from(taille.lignes()).unwrap_or(i16::MAX),
    }
}

fn echec(quoi: &str, resultat: i32) -> io::Error {
    io::Error::other(format!("{quoi} : 0x{resultat:08X}"))
}

/// Un tube anonyme : (bout de lecture, bout d'écriture).
fn tube() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let mut lecture: HANDLE = ptr::null_mut();
    let mut ecriture: HANDLE = ptr::null_mut();
    // SAFETY : deux emplacements valides pour les poignées rendues ; pas
    // d'attributs de sécurité, donc des poignées non héritables.
    if unsafe { CreatePipe(&raw mut lecture, &raw mut ecriture, ptr::null(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY : poignées neuves, que personne d'autre ne détient.
    Ok(unsafe {
        (
            OwnedHandle::from_raw_handle(lecture),
            OwnedHandle::from_raw_handle(ecriture),
        )
    })
}

/// `CreatePseudoConsole`, `ResizePseudoConsole` et `ClosePseudoConsole`,
/// telles que `kernel32.dll` les exporte.
type Creer = unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> i32;
type Redimensionner = unsafe extern "system" fn(HPCON, COORD) -> i32;
type Fermer = unsafe extern "system" fn(HPCON);

/// Les fonctions de la pseudo-console, trouvées dans `kernel32.dll`.
struct Api {
    creer: Creer,
    redimensionner: Redimensionner,
    fermer: Fermer,
}

/// Ce que dit un Windows qui n'a pas de pseudo-console.
const SANS_PSEUDO_CONSOLE: &str =
    "ce Windows n'a pas de pseudo-console (Windows 10 1809 ou Windows Server 2019 au moins)";

/// Les fonctions de la pseudo-console, cherchées une fois.
fn api() -> io::Result<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(chercher_api)
        .as_ref()
        .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, SANS_PSEUDO_CONSOLE))
}

fn chercher_api() -> Option<Api> {
    let bibliotheque: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
    // SAFETY : nom terminé par un nul ; `kernel32.dll` est chargée dans tout
    // processus et ne se décharge pas.
    let module = unsafe { GetModuleHandleW(bibliotheque.as_ptr()) };
    if module.is_null() {
        return None;
    }
    // SAFETY : module valide, noms terminés par un nul.
    let (creer, redimensionner, fermer) = unsafe {
        (
            GetProcAddress(module, c"CreatePseudoConsole".as_ptr().cast())?,
            GetProcAddress(module, c"ResizePseudoConsole".as_ptr().cast())?,
            GetProcAddress(module, c"ClosePseudoConsole".as_ptr().cast())?,
        )
    };
    // SAFETY : chaque adresse est celle de la fonction de ce nom, dont le
    // type ci-dessus reprend la signature documentée.
    Some(unsafe {
        Api {
            creer: std::mem::transmute::<unsafe extern "system" fn() -> isize, Creer>(creer),
            redimensionner: std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                Redimensionner,
            >(redimensionner),
            fermer: std::mem::transmute::<unsafe extern "system" fn() -> isize, Fermer>(fermer),
        }
    })
}

/// La pseudo-console, fermée quand on la lâche.
struct Console {
    poignee: HPCON,
    api: &'static Api,
}

impl Drop for Console {
    fn drop(&mut self) {
        // SAFETY : poignée rendue par `CreatePseudoConsole`, fermée une seule
        // fois puisque `Console` ne se copie pas.
        unsafe { (self.api.fermer)(self.poignee) };
    }
}

/// La liste d'attributs de démarrage qui attache le programme à la
/// pseudo-console. Garde sa mémoire tant que `CreateProcessW` en a besoin.
struct Attributs {
    // Mots machine, pour l'alignement que Windows attend.
    memoire: Vec<usize>,
}

impl Attributs {
    fn pour(console: &Console) -> io::Result<Self> {
        let mut octets: usize = 0;
        // SAFETY : premier appel, sans liste, qui ne fait que rendre la
        // taille nécessaire (il échoue par construction).
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &raw mut octets) };
        if octets == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut memoire = vec![0_usize; octets.div_ceil(size_of::<usize>())];
        // SAFETY : la mémoire fait au moins `octets` octets.
        if unsafe {
            InitializeProcThreadAttributeList(memoire.as_mut_ptr().cast(), 1, 0, &raw mut octets)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // La liste est initialisée : à partir d'ici, c'est `Drop` qui la
        // libère. Déplacer le vecteur ne déplace pas sa mémoire.
        let mut attributs = Self { memoire };
        // SAFETY : liste initialisée ci-dessus. Pour cet attribut, la valeur
        // est la poignée de pseudo-console elle-même, pas un pointeur vers
        // elle ; Windows la copie.
        let pose = unsafe {
            UpdateProcThreadAttribute(
                attributs.liste(),
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                console.poignee as *const c_void,
                size_of::<HPCON>(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if pose == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(attributs)
    }

    fn liste(&mut self) -> *mut c_void {
        self.memoire.as_mut_ptr().cast()
    }
}

impl Drop for Attributs {
    fn drop(&mut self) {
        // SAFETY : liste initialisée par `InitializeProcThreadAttributeList`
        // (un échec de cette initialisation ne passe pas par ici).
        unsafe { DeleteProcThreadAttributeList(self.liste()) };
    }
}

fn large(texte: &OsStr) -> Vec<u16> {
    texte.encode_wide().collect()
}

fn large_termine(texte: &OsStr) -> io::Result<Vec<u16>> {
    let mut l = large(texte);
    if l.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "caractère nul dans un chemin",
        ));
    }
    l.push(0);
    Ok(l)
}

/// Le bloc d'environnement du programme, ou `None` pour hériter du nôtre tel
/// quel.
///
/// Windows compare les noms de variables sans égard à la casse et attend le
/// bloc trié : les noms sont rangés en majuscules.
fn environnement(commande: &Commande) -> io::Result<Option<Vec<u16>>> {
    if commande.environnement.is_empty() && commande.sans.is_empty() {
        return Ok(None);
    }
    let cle = |nom: &OsStr| nom.to_string_lossy().to_uppercase();
    let mut variables: BTreeMap<String, (OsString, OsString)> = std::env::vars_os()
        .map(|(nom, valeur)| (cle(&nom), (nom, valeur)))
        .collect();
    for nom in &commande.sans {
        variables.remove(&cle(nom));
    }
    for (nom, valeur) in &commande.environnement {
        variables.insert(cle(nom), (nom.clone(), valeur.clone()));
    }
    bloc_environnement::composer(
        variables
            .into_values()
            .map(|(nom, valeur)| (large(&nom), large(&valeur))),
    )
    .map(Some)
}

pub(crate) fn lancer(commande: &Commande, taille: Taille) -> io::Result<Session> {
    let api = api()?;
    let programme = large_termine(commande.programme.as_os_str())?;
    let mut ligne = Vec::new();
    ligne_de_commande::ajouter(&mut ligne, &large(commande.programme.as_os_str()))?;
    for argument in &commande.arguments {
        ligne_de_commande::ajouter(&mut ligne, &large(argument))?;
    }
    ligne.push(0);
    let bloc = environnement(commande)?;
    let dossier = commande
        .dossier
        .as_ref()
        .map(|d| large_termine(d.as_os_str()))
        .transpose()?;

    // Ce que l'on tape : nous écrivons, la pseudo-console lit.
    let (entree_console, entree) = tube()?;
    // Ce qui s'affiche : la pseudo-console écrit, nous lisons.
    let (sortie, sortie_console) = tube()?;
    let mut hpc: HPCON = 0;
    // SAFETY : deux poignées de tube valides, un emplacement valide pour la
    // poignée rendue.
    let resultat = unsafe {
        (api.creer)(
            coord(taille),
            entree_console.as_raw_handle(),
            sortie_console.as_raw_handle(),
            0,
            &raw mut hpc,
        )
    };
    if resultat < 0 {
        return Err(echec("création de la pseudo-console", resultat));
    }
    let console = Console { poignee: hpc, api };
    let mut attributs = match Attributs::pour(&console) {
        Ok(a) => a,
        Err(e) => {
            // Même ordre qu'à l'échec du lancement, plus bas.
            drop(sortie);
            return Err(e);
        }
    };

    // SAFETY : structure de données simples, dont tous les champs acceptent
    // zéro.
    let mut demarrage: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    demarrage.StartupInfo.cb = u32::try_from(size_of::<STARTUPINFOEXW>()).unwrap_or(0);
    // Entrées et sorties standard explicitement invalides : sans cela, un
    // programme pourrait hériter de celles de l'application (redirigées vers
    // un journal, par exemple) au lieu de la pseudo-console.
    demarrage.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    demarrage.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
    demarrage.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
    demarrage.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
    demarrage.lpAttributeList = attributs.liste();
    // SAFETY : idem.
    let mut processus: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY : tous les pointeurs désignent des tampons terminés par zéro qui
    // vivent jusqu'au retour de l'appel ; la ligne de commande est modifiable
    // comme l'API l'exige ; le nom du programme est donné à part, en chemin
    // absolu, pour que Windows ne le cherche nulle part ; aucune poignée
    // n'est héritée.
    let cree = unsafe {
        CreateProcessW(
            programme.as_ptr(),
            ligne.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            bloc.as_ref().map_or(ptr::null(), |b| b.as_ptr().cast()),
            dossier.as_ref().map_or(ptr::null(), Vec::as_ptr),
            &raw const demarrage.StartupInfo,
            &raw mut processus,
        )
    };
    if cree == 0 {
        let erreur = io::Error::last_os_error();
        // Notre bout de lecture d'abord : avant Windows 11 24H2, fermer la
        // pseudo-console attend que sa sortie soit lue, et plus personne ne
        // la lira.
        drop(sortie);
        return Err(erreur);
    }
    // SAFETY : poignées neuves rendues par `CreateProcessW`. Celle du fil
    // principal ne nous sert pas : la lâcher la ferme.
    let (processus, _fil) = unsafe {
        (
            OwnedHandle::from_raw_handle(processus.hProcess),
            OwnedHandle::from_raw_handle(processus.hThread),
        )
    };
    // La pseudo-console a ses propres copies : fermer les nôtres, pour que la
    // lecture voie la fin de la session.
    drop(entree_console);
    drop(sortie_console);
    drop(attributs);

    Ok(Session {
        lecteur: Lecteur(File::from(sortie)),
        ecrivain: Ecrivain(File::from(entree)),
        controle: Controle(Arc::new(Interne {
            console: Mutex::new(Some(console)),
            processus,
        })),
    })
}

/// Ce que le programme affiche.
pub struct Lecteur(File);

impl Read for Lecteur {
    /// Rend 0 quand la pseudo-console est fermée.
    fn read(&mut self, tampon: &mut [u8]) -> io::Result<usize> {
        match self.0.read(tampon) {
            // Tube rompu : la pseudo-console a fermé son bout, c'est la fin.
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(0),
            autre => autre,
        }
    }
}

/// Ce que l'on tape.
pub struct Ecrivain(File);

impl Write for Ecrivain {
    fn write(&mut self, octets: &[u8]) -> io::Result<usize> {
        self.0.write(octets)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Ce qu'un programme a pour s'arrêter après la fermeture de sa
/// pseudo-console, en millisecondes.
const DELAI_D_ARRET_MS: u32 = 2000;

struct Interne {
    console: Mutex<Option<Console>>,
    processus: OwnedHandle,
}

impl Drop for Interne {
    fn drop(&mut self) {
        // Fermer la pseudo-console arrête ce qui y est attaché ; le programme
        // lui-même est arrêté s'il vit encore, pour ne rien laisser derrière.
        drop(
            self.console
                .get_mut()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
        // SAFETY : poignée de processus valide, que nous détenons.
        unsafe { TerminateProcess(self.processus.as_raw_handle(), 1) };
    }
}

/// Taille, attente de la fin et fermeture. Se partage entre fils.
#[derive(Clone)]
pub struct Controle(Arc<Interne>);

impl Controle {
    /// Donne à la pseudo-console sa nouvelle taille. Sans effet une fois la
    /// session fermée.
    ///
    /// # Errors
    ///
    /// Windows refuse la taille.
    pub fn redimensionner(&self, taille: Taille) -> io::Result<()> {
        let console = self
            .0
            .console
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(console) = console.as_ref() else {
            return Ok(());
        };
        // SAFETY : poignée valide tant que le verrou la garde en place.
        let resultat = unsafe { (console.api.redimensionner)(console.poignee, coord(taille)) };
        if resultat < 0 {
            return Err(echec("redimensionnement de la pseudo-console", resultat));
        }
        Ok(())
    }

    /// Attend la fin du programme et rend son code de sortie.
    ///
    /// La sortie, elle, ne se termine qu'à [`Controle::fermer`].
    ///
    /// # Errors
    ///
    /// Windows ne sait plus rien du programme.
    pub fn attendre(&self) -> io::Result<Option<i32>> {
        let processus = self.0.processus.as_raw_handle();
        // SAFETY : poignée de processus valide, que `self` garde en vie.
        if unsafe { WaitForSingleObject(processus, INFINITE) } != WAIT_OBJECT_0 {
            return Err(io::Error::last_os_error());
        }
        let mut code: u32 = 0;
        // SAFETY : idem, et un emplacement valide pour le code.
        if unsafe { GetExitCodeProcess(processus, &raw mut code) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // Les codes de Windows sont des entiers non signés de 32 bits : les
        // rendre tels quels, réinterprétés, garde les codes d'erreur système
        // (`0xC000013A` pour `Ctrl+C`) reconnaissables.
        Ok(Some(i32::from_ne_bytes(code.to_ne_bytes())))
    }

    /// Ferme la pseudo-console : ce qui y est attaché s'arrête et le lecteur
    /// rend 0. Un programme qui tourne encore deux secondes après est arrêté
    /// de force, comme sous Unix. Sans effet la seconde fois.
    ///
    /// Peut attendre que la sortie soit lue, puis ces deux secondes : à
    /// appeler depuis un autre fil que celui du lecteur.
    pub fn fermer(&self) {
        let console = self
            .0
            .console
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(console) = console else {
            return;
        };
        drop(console);
        let processus = self.0.processus.as_raw_handle();
        // SAFETY : poignée de processus valide, que `self` garde en vie.
        unsafe {
            if WaitForSingleObject(processus, DELAI_D_ARRET_MS) != WAIT_OBJECT_0 {
                TerminateProcess(processus, 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{lancer, Commande, Taille};
    use std::io::{Read as _, Write as _};
    use std::path::PathBuf;

    fn cmd() -> PathBuf {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
            .join("System32")
            .join("cmd.exe")
    }

    /// Lit jusqu'à la fin dans un fil, pendant que le fil d'essai attend le
    /// programme puis ferme la session, comme le fait le cœur.
    fn derouler(commande: &Commande) -> (String, Option<i32>) {
        let s = lancer(commande, Taille::bornee(120, 30)).unwrap();
        let mut lecteur = s.lecteur;
        let lecture = std::thread::spawn(move || {
            let mut octets = Vec::new();
            lecteur.read_to_end(&mut octets).unwrap();
            String::from_utf8_lossy(&octets).into_owned()
        });
        let code = s.controle.attendre().unwrap();
        s.controle.fermer();
        (lecture.join().unwrap(), code)
    }

    #[test]
    fn le_programme_ecrit_dans_la_pseudo_console() {
        let mut c = Commande::nouvelle(cmd());
        c.arguments = vec!["/d".into(), "/c".into(), "echo avash-pty-ok".into()];
        let (sortie, code) = derouler(&c);
        assert!(sortie.contains("avash-pty-ok"), "sortie : {sortie:?}");
        assert_eq!(code, Some(0));
    }

    #[test]
    fn le_code_de_sortie_est_rendu() {
        let mut c = Commande::nouvelle(cmd());
        c.arguments = vec!["/d".into(), "/c".into(), "exit 7".into()];
        assert_eq!(derouler(&c).1, Some(7));
    }

    #[test]
    fn l_environnement_s_ajoute_et_se_retire() {
        let mut c = Commande::nouvelle(cmd());
        c.arguments = vec![
            "/d".into(),
            "/c".into(),
            "echo a=%AVASH_PTY_AJOUT% t=%TEMP%".into(),
        ];
        c.environnement = vec![("AVASH_PTY_AJOUT".into(), "la".into())];
        c.sans = vec!["TEMP".into()];
        let (sortie, _) = derouler(&c);
        // Une variable absente reste écrite telle quelle par `cmd`.
        assert!(sortie.contains("a=la t=%TEMP%"), "sortie : {sortie:?}");
    }

    #[test]
    fn ce_que_l_on_tape_arrive_au_programme() {
        let mut c = Commande::nouvelle(cmd());
        c.arguments = vec!["/d".into(), "/q".into()];
        let s = lancer(&c, Taille::bornee(120, 30)).unwrap();
        let mut lecteur = s.lecteur;
        let lecture = std::thread::spawn(move || {
            let mut octets = Vec::new();
            lecteur.read_to_end(&mut octets).unwrap();
            String::from_utf8_lossy(&octets).into_owned()
        });
        let mut ecrivain = s.ecrivain;
        ecrivain.write_all(b"echo tape-%OS%\r\nexit 3\r\n").unwrap();
        let code = s.controle.attendre().unwrap();
        s.controle.fermer();
        let sortie = lecture.join().unwrap();
        assert!(sortie.contains("tape-Windows_NT"), "sortie : {sortie:?}");
        assert_eq!(code, Some(3));
    }

    #[test]
    fn fermer_arrete_un_programme_qui_dure() {
        let c = Commande::nouvelle(cmd());
        let s = lancer(&c, Taille::bornee(80, 24)).unwrap();
        let mut lecteur = s.lecteur;
        let lecture = std::thread::spawn(move || {
            let mut octets = Vec::new();
            let _ = lecteur.read_to_end(&mut octets);
        });
        s.controle.redimensionner(Taille::bornee(100, 40)).unwrap();
        s.controle.fermer();
        assert!(s.controle.attendre().is_ok());
        lecture.join().unwrap();
        // Après la fermeture, redimensionner ne fait plus rien et ne casse rien.
        s.controle.redimensionner(Taille::bornee(90, 20)).unwrap();
    }

    #[test]
    fn un_programme_introuvable_est_une_erreur() {
        let c = Commande::nouvelle("C:\\nulle\\part\\shell.exe");
        assert!(lancer(&c, Taille::bornee(80, 24)).is_err());
    }
}
