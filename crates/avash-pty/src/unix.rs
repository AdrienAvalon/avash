//! Pseudo-terminal POSIX.
//!
//! Le maître reste chez nous ; l'esclave devient l'entrée, la sortie et la
//! sortie d'erreur du programme, qui ouvre sa propre session et en fait son
//! terminal de contrôle. C'est ce qui donne au shell lancé le contrôle des
//! tâches, `Ctrl+C` et le redimensionnement.

use crate::{Commande, Session, Taille};
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::{Mode, OFlags};
use rustix::io::{Errno, FdFlags};
use rustix::process::{Pid, Resource, Signal};
use rustix::pty::OpenptFlags;
use rustix::termios::Winsize;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Pas de l'attente une fois la session fermée : délai au bout duquel
/// [`Controle::attendre`] voit la fin du programme, puis le force.
const PAS: Duration = Duration::from_millis(50);

/// Pas de [`Controle::attendre`] tant que la session est ouverte. La fin du
/// programme se voit d'abord à la lecture (plus personne ne tient le
/// terminal) ; ce pas ne borne que le cas d'un programme laissé en
/// arrière-plan, qui le tient encore.
const PAS_AU_REPOS: Duration = Duration::from_millis(250);

/// Au-delà de ce numéro, les descripteurs de l'appelant ne sont plus marqués
/// un à un avant le lancement : ils s'attribuent du plus petit au plus grand,
/// et il en faudrait autant d'ouverts pour en trouver un là.
const DESCRIPTEURS_MARQUES: u64 = 65_536;

/// Le dernier des signaux ordinaires, sous Linux comme sous macOS : au-delà
/// viennent les signaux temps réel, qu'aucun lanceur ne fait ignorer.
const DERNIER_SIGNAL: i32 = 31;

/// Sursis laissé au programme entre le raccrochage (`SIGHUP`) et l'arrêt
/// forcé (`SIGKILL`).
const SURSIS: Duration = Duration::from_secs(2);

/// Pas de l'attente de la fin du programme quand la session est abandonnée,
/// après l'arrêt forcé.
const PAS_A_L_ABANDON: Duration = Duration::from_millis(2);

/// Lectures faites d'affilée pour jeter ce qui reste dans le terminal : de
/// quoi le vider, sans s'attarder sur un programme qui écrit sans fin.
const LECTURES_PAR_VIDAGE: usize = 64;

fn winsize(taille: Taille) -> Winsize {
    Winsize {
        ws_row: taille.lignes(),
        ws_col: taille.colonnes(),
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

pub(crate) fn lancer(commande: &Commande, taille: Taille) -> io::Result<Session> {
    // `CLOEXEC` dès l'ouverture là où le système le permet : un autre fil qui
    // lance un programme au même instant n'hérite pas du maître.
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "netbsd"
    ))]
    let drapeaux = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "netbsd"
    )))]
    let drapeaux = OpenptFlags::RDWR | OpenptFlags::NOCTTY;
    let maitre = rustix::pty::openpt(drapeaux)?;
    rustix::io::fcntl_setfd(&maitre, FdFlags::CLOEXEC)?;
    // Sans blocage : lecture et écriture attendent par `poll`, que la
    // fermeture réveille. Une écriture bloquée (programme qui ne lit pas) ne
    // retiendrait sinon ni son fil ni la session.
    let drapeaux = rustix::fs::fcntl_getfl(&maitre)?;
    rustix::fs::fcntl_setfl(&maitre, drapeaux | OFlags::NONBLOCK)?;
    rustix::pty::grantpt(&maitre)?;
    rustix::pty::unlockpt(&maitre)?;
    let nom = rustix::pty::ptsname(&maitre, Vec::new())?;
    // `NOCTTY` : l'esclave ne doit pas devenir notre terminal de contrôle,
    // seulement celui du programme lancé.
    let esclave = rustix::fs::open(
        nom.as_c_str(),
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    // Sur l'esclave : macOS refuse de régler la taille d'un maître dont
    // l'esclave n'a jamais été ouvert.
    rustix::termios::tcsetwinsize(&esclave, winsize(taille))?;

    let mut cmd = Command::new(&commande.programme);
    cmd.args(&commande.arguments);
    for nom in &commande.sans {
        cmd.env_remove(nom);
    }
    cmd.envs(commande.environnement.iter().map(|(n, v)| (n, v)));
    if let Some(dossier) = &commande.dossier {
        cmd.current_dir(dossier);
    }
    cmd.stdin(Stdio::from(esclave.try_clone()?));
    cmd.stdout(Stdio::from(esclave.try_clone()?));
    cmd.stderr(Stdio::from(esclave));
    // Lue ici, pas dans l'enfant : la limite ne change pas entre les deux.
    let marques = descripteurs_a_marquer();
    // SAFETY : la fermeture s'exécute dans le processus enfant, entre `fork`
    // et `exec`, où seul ce qui est sûr vis-à-vis des signaux est permis.
    // Elle ne fait que des appels système, sans allocation ni verrou :
    // ouvrir une session, prendre l'entrée standard (déjà l'esclave, la
    // bibliothèque standard ayant fait ses redirections avant) pour terminal
    // de contrôle, puis marquer « fermé au lancement » tout autre descripteur
    // hérité de l'appelant. Une bibliothèque de l'application peut en avoir
    // ouvert sans cette marque : le programme ne doit en recevoir aucun.
    // Avant cela, chaque signal retrouve son comportement par défaut, comme
    // dans tout terminal : un signal que l'application ignore (lancée par
    // `nohup`, elle ignore le raccrochage) le resterait dans le shell et dans
    // tout ce qu'il lance, qui survivrait alors à la fermeture de l'onglet.
    unsafe {
        cmd.pre_exec(move || {
            for signal in 1..=DERNIER_SIGNAL {
                // `SIGKILL` et `SIGSTOP` refusent, sans autre effet.
                libc::signal(signal, libc::SIG_DFL);
            }
            rustix::process::setsid()?;
            rustix::process::ioctl_tiocsctty(rustix::stdio::stdin())?;
            for numero in 3..marques {
                // Un numéro sans descripteur est refusé par le système, sans
                // autre effet ; l'emprunt ne dure que l'appel.
                let descripteur = BorrowedFd::borrow_raw(numero);
                let _ = rustix::io::fcntl_setfd(descripteur, FdFlags::CLOEXEC);
            }
            Ok(())
        });
    }
    // Tout ce qui peut échouer se prépare avant le lancement : après lui, un
    // échec laisserait un programme sans personne pour l'arrêter.
    let (reveil_lu, reveil) = tube_de_reveil()?;
    let arret = Arc::new(AtomicBool::new(false));
    let lecteur = Lecteur {
        maitre: maitre.try_clone()?,
        reveil: reveil_lu.try_clone()?,
        arret: Arc::clone(&arret),
        reliquat: RELIQUAT,
    };
    let ecrivain = Ecrivain {
        maitre: maitre.try_clone()?,
        reveil: reveil_lu,
        arret: Arc::clone(&arret),
    };
    let enfant = cmd.spawn()?;
    // `cmd` garde ses copies de l'esclave : les lâcher, sinon le maître ne
    // verrait jamais la fin du programme.
    drop(cmd);
    let controle = Controle(Arc::new(Interne {
        maitre,
        enfant: Mutex::new(enfant),
        arret,
        reveil,
    }));
    Ok(Session {
        lecteur,
        ecrivain,
        controle,
    })
}

/// Jusqu'à quel numéro marquer les descripteurs hérités : la limite du
/// processus, plafonnée.
fn descripteurs_a_marquer() -> i32 {
    let limite = rustix::process::getrlimit(Resource::Nofile)
        .current
        .unwrap_or(DESCRIPTEURS_MARQUES)
        .min(DESCRIPTEURS_MARQUES);
    i32::try_from(limite).unwrap_or(i32::MAX)
}

/// Le tube qui réveille la lecture et l'écriture à la fermeture : son bout
/// de lecture devient lisible, et le reste (personne ne le vide).
///
/// « Fermé au lancement » dès sa création là où le système le permet : un
/// programme lancé au même instant par un autre fil de l'application n'en
/// hérite pas.
fn tube_de_reveil() -> io::Result<(OwnedFd, OwnedFd)> {
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "netbsd"
    ))]
    let tube = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC)?;
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "netbsd"
    )))]
    let tube = {
        let (lu, ecrit) = rustix::pipe::pipe()?;
        rustix::io::fcntl_setfd(&lu, FdFlags::CLOEXEC)?;
        rustix::io::fcntl_setfd(&ecrit, FdFlags::CLOEXEC)?;
        (lu, ecrit)
    };
    Ok(tube)
}

/// Ce que `poll` dit d'un descripteur prêt, fermé de l'autre côté ou en
/// erreur : dans les trois cas, l'appel suivant ne bloquera pas.
const PRET: PollFlags = PollFlags::IN
    .union(PollFlags::OUT)
    .union(PollFlags::HUP)
    .union(PollFlags::ERR);

/// Ce que le programme affiche.
pub struct Lecteur {
    maitre: OwnedFd,
    reveil: OwnedFd,
    arret: Arc<AtomicBool>,
    /// Ce qui se lit encore une fois la session fermée, en octets.
    reliquat: usize,
}

/// Quantité de sortie déjà émise qui se lit encore après la fermeture : de
/// quoi vider le tampon du terminal, pas davantage. Bornée : un programme
/// laissé en arrière-plan qui écrit sans fin ne doit pas tenir la session
/// ouverte. En octets et non en durée : un lecteur ralenti par celui qui
/// consomme sa sortie ne perd pas la fin de ce que le programme a écrit.
const RELIQUAT: usize = 256 * 1024;

impl Read for Lecteur {
    /// Rend 0 quand le programme a fini (plus personne ne tient l'esclave) ou
    /// quand la session est fermée, même si un programme laissé en arrière-plan
    /// tient encore le terminal. Ce que le programme a écrit avant de finir
    /// est rendu d'abord.
    fn read(&mut self, tampon: &mut [u8]) -> io::Result<usize> {
        let aussitot = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        loop {
            let ferme = self.arret.load(Ordering::Relaxed);
            let pret = if ferme {
                if self.reliquat == 0 {
                    return Ok(0);
                }
                // Fermée : seulement ce qui est déjà là.
                let mut fds = [PollFd::new(&self.maitre, PollFlags::IN)];
                match poll(&mut fds, Some(&aussitot)) {
                    Ok(0) => return Ok(0),
                    Ok(_) => true,
                    Err(Errno::INTR) => continue,
                    Err(e) => return Err(e.into()),
                }
            } else {
                // Ouverte : jusqu'à ce que le programme écrive, finisse, ou
                // que la session se ferme.
                let mut fds = [
                    PollFd::new(&self.maitre, PollFlags::IN),
                    PollFd::new(&self.reveil, PollFlags::IN),
                ];
                match poll(&mut fds, None) {
                    Ok(_) => fds[0].revents().intersects(PRET),
                    Err(Errno::INTR) => continue,
                    Err(e) => return Err(e.into()),
                }
            };
            match rustix::io::read(&self.maitre, &mut *tampon) {
                Ok(n) => {
                    if ferme {
                        self.reliquat = self.reliquat.saturating_sub(n);
                    }
                    return Ok(n);
                }
                // Linux répond « erreur d'entrée-sortie » quand l'esclave n'a
                // plus de détenteur : c'est la fin, pas une panne.
                Err(Errno::IO) => return Ok(0),
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) if ferme => return Ok(0),
                Err(Errno::AGAIN) => {
                    // Réveil par la fermeture : le tour suivant la voit. Sur
                    // un système où `poll` ne saurait rien dire d'un
                    // terminal, ne pas tourner à vide.
                    if !pret && !self.arret.load(Ordering::Relaxed) {
                        std::thread::sleep(PAS);
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

/// Ce que l'on tape.
pub struct Ecrivain {
    maitre: OwnedFd,
    reveil: OwnedFd,
    arret: Arc<AtomicBool>,
}

impl Write for Ecrivain {
    /// Attend que le terminal ait de la place. Une fois la session fermée,
    /// rend une erreur au lieu d'attendre : un programme qui ne lit pas ce
    /// qu'on lui tape ne retient pas l'écriture au-delà de la fermeture.
    fn write(&mut self, octets: &[u8]) -> io::Result<usize> {
        loop {
            if self.arret.load(Ordering::Relaxed) {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "session fermée"));
            }
            match rustix::io::write(&self.maitre, octets) {
                Ok(n) => return Ok(n),
                Err(Errno::INTR) => continue,
                Err(Errno::AGAIN) => {}
                Err(e) => return Err(e.into()),
            }
            // Terminal plein : jusqu'à ce qu'il se vide ou que la session
            // se ferme.
            let mut fds = [
                PollFd::new(&self.maitre, PollFlags::OUT),
                PollFd::new(&self.reveil, PollFlags::IN),
            ];
            match poll(&mut fds, None) {
                Ok(_) => {
                    let pret = fds[0].revents().intersects(PRET);
                    if !pret && !self.arret.load(Ordering::Relaxed) {
                        std::thread::sleep(PAS);
                    }
                }
                Err(Errno::INTR) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Interne {
    maitre: OwnedFd,
    enfant: Mutex<Child>,
    arret: Arc<AtomicBool>,
    /// Bout d'écriture du tube de réveil.
    reveil: OwnedFd,
}

impl Interne {
    /// Marque la session fermée et réveille la lecture et l'écriture.
    /// Rend vrai la première fois.
    fn arreter(&self) -> bool {
        if self.arret.swap(true, Ordering::Relaxed) {
            return false;
        }
        // Un octet, jamais vidé : le tube reste lisible pour tous.
        let _ = rustix::io::write(&self.reveil, &[1]);
        true
    }

    /// Jette ce que le terminal garde à lire.
    ///
    /// Sous macOS, un programme ne finit pas tant que ce qu'il a écrit attend
    /// d'être lu : le système l'y retient, arrêt forcé compris. Une fois la
    /// session fermée, plus personne ne lit ; sans ce vidage, la fin ne
    /// viendrait jamais.
    fn vider(&self) {
        let mut tampon = [0_u8; 4096];
        for _ in 0..LECTURES_PAR_VIDAGE {
            match rustix::io::read(&self.maitre, &mut tampon) {
                Ok(n) if n > 0 => {}
                Err(Errno::INTR) => {}
                // Plus rien pour l'instant, ou plus de terminal.
                _ => break,
            }
        }
    }

    /// Envoie `signal` au groupe du programme, s'il vit encore.
    ///
    /// Sous le verrou et après `try_wait` : tant que l'enfant n'a pas été
    /// récolté, son numéro ne peut pas avoir été repris par un autre
    /// processus.
    fn signaler(&self, signal: Signal) {
        let mut enfant = self.enfant.lock().unwrap_or_else(PoisonError::into_inner);
        if matches!(enfant.try_wait(), Ok(None)) {
            if let Some(pid) = i32::try_from(enfant.id()).ok().and_then(Pid::from_raw) {
                // Chef de session, donc chef de son groupe. Un shell
                // interactif range chaque tâche dans un groupe à elle : c'est
                // lui qui leur transmet le raccrochage, et le système qui
                // raccroche le premier plan quand le chef de session finit.
                let _ = rustix::process::kill_process_group(pid, signal);
            }
        }
    }
}

impl Drop for Interne {
    fn drop(&mut self) {
        self.arreter();
        self.signaler(Signal::HUP);
        self.signaler(Signal::KILL);
        // Le programme lui-même, si son groupe n'a pas reçu le signal.
        let _ = self
            .enfant
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .kill();
        // Récolter l'enfant : sans cela il resterait un processus défunt
        // jusqu'à la fin de l'application. En vidant le terminal, pour que
        // sa fin vienne (voir `vider`).
        loop {
            let enfant = self
                .enfant
                .get_mut()
                .unwrap_or_else(PoisonError::into_inner);
            if !matches!(enfant.try_wait(), Ok(None)) {
                break;
            }
            self.vider();
            std::thread::sleep(PAS_A_L_ABANDON);
        }
    }
}

/// Taille, attente de la fin et fermeture. Se partage entre fils.
#[derive(Clone)]
pub struct Controle(Arc<Interne>);

impl Controle {
    /// Donne au terminal sa nouvelle taille ; le programme au premier plan en
    /// est prévenu (`SIGWINCH`).
    ///
    /// # Errors
    ///
    /// Le système refuse le réglage.
    pub fn redimensionner(&self, taille: Taille) -> io::Result<()> {
        rustix::termios::tcsetwinsize(self.0.maitre.as_fd(), winsize(taille))?;
        Ok(())
    }

    /// Attend la fin du programme et rend son code de sortie, ou `None` s'il
    /// a été arrêté par un signal.
    ///
    /// Après [`Controle::fermer`], un programme qui ignore le raccrochage est
    /// arrêté de force au bout de deux secondes, et ce qu'il écrit encore est
    /// jeté.
    ///
    /// # Errors
    ///
    /// Le système ne sait plus rien du programme.
    pub fn attendre(&self) -> io::Result<Option<i32>> {
        let mut ferme_depuis: Option<Instant> = None;
        loop {
            {
                let mut enfant = self.0.enfant.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(etat) = enfant.try_wait()? {
                    return Ok(etat.code());
                }
            }
            if self.0.arret.load(Ordering::Relaxed) {
                let depuis = *ferme_depuis.get_or_insert_with(Instant::now);
                if depuis.elapsed() >= SURSIS {
                    self.0.signaler(Signal::KILL);
                }
                // Fermée avant la fin du programme : ce qu'il écrit encore
                // n'a plus de lecteur.
                self.0.vider();
            }
            std::thread::sleep(if ferme_depuis.is_some() {
                PAS
            } else {
                PAS_AU_REPOS
            });
        }
    }

    /// Ferme la session : le lecteur rend 0 et le programme reçoit le
    /// raccrochage, comme à la fermeture d'une fenêtre de terminal. Sans
    /// effet la seconde fois.
    pub fn fermer(&self) {
        if self.0.arreter() {
            self.0.signaler(Signal::HUP);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{lancer, Commande, Taille};
    use std::io::{Read as _, Write as _};
    use std::time::{Duration, Instant};

    fn sh(script: &str) -> Commande {
        let mut c = Commande::nouvelle("/bin/sh");
        c.arguments = vec!["-c".into(), script.into()];
        c
    }

    fn tout_lire(lecteur: &mut crate::Lecteur) -> String {
        let mut octets = Vec::new();
        lecteur.read_to_end(&mut octets).unwrap();
        String::from_utf8_lossy(&octets).into_owned()
    }

    /// Attend la fin du programme puis ferme la session, comme le fait le fil
    /// d'attente de l'application, et rend le code de sortie.
    fn attendre_puis_fermer(controle: &crate::Controle) -> std::sync::mpsc::Receiver<Option<i32>> {
        let controle = controle.clone();
        let (fini, attendu) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let code = controle.attendre().unwrap();
            controle.fermer();
            let _ = fini.send(code);
        });
        attendu
    }

    /// Lit toute la sortie et rend aussi le code de sortie.
    ///
    /// Sous Linux la fin du programme se voit sans rien lire : la sortie est
    /// alors lue après la fermeture, ce que l'essai veut montrer. Ailleurs
    /// (macOS), un programme ne finit qu'une fois sa sortie lue : la lecture
    /// commence sans attendre la fin.
    fn lire_apres_la_fin(s: &mut crate::Session) -> (String, Option<i32>) {
        let fin = attendre_puis_fermer(&s.controle);
        let avant = fin.recv_timeout(Duration::from_millis(500)).ok();
        assert!(
            avant.is_some() || !cfg!(target_os = "linux"),
            "sous Linux, la fin se voit avant toute lecture"
        );
        let sortie = tout_lire(&mut s.lecteur);
        let code = avant.unwrap_or_else(|| fin.recv_timeout(Duration::from_secs(5)).unwrap());
        (sortie, code)
    }

    #[test]
    fn le_programme_voit_un_terminal_a_la_bonne_taille() {
        let mut s = lancer(
            &sh("test -t 0 && test -t 1 && stty size"),
            Taille::bornee(132, 43),
        )
        .unwrap();
        let sortie = tout_lire(&mut s.lecteur);
        assert_eq!(sortie.trim(), "43 132", "sortie : {sortie:?}");
        assert_eq!(s.controle.attendre().unwrap(), Some(0));
    }

    #[test]
    fn le_code_de_sortie_est_rendu() {
        let mut s = lancer(&sh("exit 7"), Taille::bornee(80, 24)).unwrap();
        let _ = tout_lire(&mut s.lecteur);
        assert_eq!(s.controle.attendre().unwrap(), Some(7));
    }

    #[test]
    fn ce_que_l_on_tape_arrive_au_programme() {
        let mut s = lancer(
            &sh("read ligne; echo \"lu:$ligne\""),
            Taille::bornee(80, 24),
        )
        .unwrap();
        s.ecrivain.write_all(b"bonjour\n").unwrap();
        let sortie = tout_lire(&mut s.lecteur);
        assert!(sortie.contains("lu:bonjour"), "sortie : {sortie:?}");
    }

    #[test]
    fn l_environnement_s_ajoute_et_se_retire() {
        // `HOME` est hérité de l'appelant, sauf à le retirer.
        let mut c = sh("echo \"a=${AVASH_PTY_AJOUT-absent} h=${HOME-absent}\"");
        c.environnement = vec![("AVASH_PTY_AJOUT".into(), "là".into())];
        c.sans = vec!["HOME".into()];
        let mut s = lancer(&c, Taille::bornee(80, 24)).unwrap();
        let sortie = tout_lire(&mut s.lecteur);
        assert!(sortie.contains("a=là h=absent"), "sortie : {sortie:?}");
    }

    #[test]
    fn le_programme_est_chef_de_sa_session_et_tient_son_terminal() {
        // `/dev/tty` ne s'ouvre que pour qui a un terminal de contrôle. Le
        // numéro de session se demande au système, d'ici : `ps` ne le rend
        // pas partout.
        let mut s = lancer(
            &sh("if ( : </dev/tty ) 2>/dev/null; then echo \"tty:$$\"; else echo \"sans:$$\"; fi; read fin"),
            Taille::bornee(80, 24),
        )
        .unwrap();
        let mut vu = String::new();
        let mut tampon = [0_u8; 64];
        let numero = loop {
            let n = s.lecteur.read(&mut tampon).unwrap();
            assert!(n > 0, "fin avant le numéro du programme : {vu:?}");
            vu.push_str(&String::from_utf8_lossy(&tampon[..n]));
            if let Some((numero, _)) = vu
                .split_once(':')
                .and_then(|(_, r)| r.split_once(['\r', '\n']))
            {
                break numero.to_owned();
            }
        };
        assert!(
            vu.starts_with("tty:"),
            "pas de terminal de contrôle : {vu:?}"
        );
        let programme = rustix::process::Pid::from_raw(numero.parse().unwrap()).unwrap();
        assert_eq!(rustix::process::getsid(Some(programme)).unwrap(), programme);
        s.ecrivain.write_all(b"\n").unwrap();
        let _ = tout_lire(&mut s.lecteur);
    }

    #[test]
    fn le_redimensionnement_atteint_le_programme() {
        let mut s = lancer(
            &sh("trap 'stty size; exit 0' WINCH; echo pret; while :; do sleep 0.05; done"),
            Taille::bornee(80, 24),
        )
        .unwrap();
        let mut tampon = [0_u8; 64];
        let n = s.lecteur.read(&mut tampon).unwrap();
        assert!(String::from_utf8_lossy(&tampon[..n]).contains("pret"));
        s.controle.redimensionner(Taille::bornee(100, 30)).unwrap();
        let sortie = tout_lire(&mut s.lecteur);
        assert!(sortie.contains("30 100"), "sortie : {sortie:?}");
    }

    #[test]
    fn fermer_arrete_un_programme_qui_dure() {
        let mut s = lancer(&sh("sleep 600"), Taille::bornee(80, 24)).unwrap();
        let debut = Instant::now();
        s.controle.fermer();
        assert_eq!(s.controle.attendre().unwrap(), None, "arrêté par un signal");
        assert_eq!(s.lecteur.read(&mut [0_u8; 8]).unwrap(), 0);
        assert!(
            debut.elapsed() < Duration::from_secs(2),
            "raccrochage suivi d'effet"
        );
    }

    #[test]
    fn fermer_vient_a_bout_d_un_programme_sourd_au_raccrochage() {
        let mut s = lancer(
            &sh("trap '' HUP; echo pret; while :; do sleep 0.05; done"),
            Taille::bornee(80, 24),
        )
        .unwrap();
        let mut tampon = [0_u8; 64];
        let _ = s.lecteur.read(&mut tampon).unwrap();
        s.controle.fermer();
        let debut = Instant::now();
        assert_eq!(s.controle.attendre().unwrap(), None);
        assert!(debut.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn la_sortie_d_un_programme_fini_se_lit_apres_la_fermeture() {
        let mut s = lancer(&sh("echo dernier-mot"), Taille::bornee(80, 24)).unwrap();
        let (sortie, code) = lire_apres_la_fin(&mut s);
        assert_eq!(code, Some(0));
        assert!(sortie.contains("dernier-mot"), "sortie : {sortie:?}");
    }

    #[test]
    fn un_programme_bavard_en_arriere_plan_ne_tient_pas_la_session() {
        // Sourd au raccrochage, il survit à la fermeture (comme derrière
        // `nohup` dans n'importe quel terminal) et écrit sans fin. La lecture
        // s'arrête quand même.
        let mut s = lancer(
            &sh("(trap '' HUP; while :; do echo bruit; done) & echo \"pid=$!\"; wait"),
            Taille::bornee(80, 24),
        )
        .unwrap();
        let mut vu = String::new();
        let mut tampon = [0_u8; 256];
        let bavard = loop {
            let n = s.lecteur.read(&mut tampon).unwrap();
            assert!(n > 0, "fin avant le numéro du bavard : {vu:?}");
            vu.push_str(&String::from_utf8_lossy(&tampon[..n]));
            let numero = vu
                .split("pid=")
                .nth(1)
                .and_then(|r| r.split_once(['\r', '\n']));
            if let Some((numero, _)) = numero {
                break rustix::process::Pid::from_raw(numero.parse().unwrap()).unwrap();
            }
        };
        s.controle.fermer();
        let debut = Instant::now();
        while s.lecteur.read(&mut tampon).unwrap() > 0 {}
        let duree = debut.elapsed();
        // Le bavard de l'essai : l'arrêter pour de bon, quoi qu'il arrive.
        let _ = rustix::process::kill_process(bavard, rustix::process::Signal::KILL);
        assert!(
            duree < Duration::from_secs(3),
            "lecture sans fin : {duree:?}"
        );
    }

    #[test]
    fn un_programme_en_arriere_plan_ne_retient_pas_la_fin_du_shell() {
        // Muet, il tient le terminal ouvert : la lecture ne verrait jamais la
        // fin. C'est l'attente qui la voit, et la fermeture qui rend la main.
        let mut s = lancer(
            &sh("sleep 600 & echo parti; exit 3"),
            Taille::bornee(80, 24),
        )
        .unwrap();
        let debut = Instant::now();
        let (sortie, code) = lire_apres_la_fin(&mut s);
        assert_eq!(code, Some(3));
        assert!(sortie.contains("parti"), "sortie : {sortie:?}");
        assert!(debut.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn fermer_rend_la_main_a_une_ecriture_que_personne_ne_lit() {
        // Sourd au raccrochage et sans lecture : le terminal se remplit et
        // l'écriture attend. Personne ne lit non plus ce qu'il renvoie.
        let s = lancer(
            &sh("trap '' HUP; while :; do sleep 0.05; done"),
            Taille::bornee(80, 24),
        )
        .unwrap();
        let mut ecrivain = s.ecrivain;
        let (fini, attendu) = std::sync::mpsc::channel();
        let fil = std::thread::spawn(move || {
            let lignes = b"une ligne que personne ne lira\n".repeat(64 * 1024);
            let _ = fini.send(ecrivain.write_all(&lignes).is_err());
        });
        // L'écriture n'aboutit pas d'elle-même.
        assert!(attendu.recv_timeout(Duration::from_millis(300)).is_err());
        s.controle.fermer();
        let refusee = attendu.recv_timeout(Duration::from_secs(1));
        assert_eq!(refusee, Ok(true), "écriture retenue après la fermeture");
        fil.join().unwrap();
    }

    #[test]
    fn le_programme_n_herite_d_aucun_descripteur_de_l_appelant() {
        use std::os::fd::AsRawFd as _;
        // Ouvert sans la marque « fermé au lancement », comme le ferait une
        // bibliothèque peu soigneuse.
        let fuite = rustix::fs::open(
            "/dev/null",
            rustix::fs::OFlags::RDONLY,
            rustix::fs::Mode::empty(),
        )
        .unwrap();
        let numero = fuite.as_raw_fd();
        let mut s = lancer(
            &sh(&format!(
                "if ( : <&{numero} ) 2>/dev/null; then echo ouvert; else echo absent; fi"
            )),
            Taille::bornee(80, 24),
        )
        .unwrap();
        let sortie = tout_lire(&mut s.lecteur);
        assert!(sortie.contains("absent"), "sortie : {sortie:?}");
        drop(fuite);
    }

    #[test]
    fn un_programme_introuvable_est_une_erreur() {
        assert!(lancer(
            &Commande::nouvelle("/nulle/part/shell"),
            Taille::bornee(80, 24)
        )
        .is_err());
    }

    #[test]
    fn un_signal_que_l_appelant_ignore_ne_l_est_pas_dans_le_programme() {
        // Comme une application lancée par `nohup` : elle ignore le
        // raccrochage, et tout ce qu'elle lance en hérite.
        // SAFETY : comportement d'un signal du processus d'essai, remis plus
        // bas ; aucun essai ne compte recevoir `SIGHUP` lui-même.
        let avant = unsafe { libc::signal(libc::SIGHUP, libc::SIG_IGN) };
        let session = lancer(&sh("kill -HUP $$; echo survit"), Taille::bornee(80, 24));
        // SAFETY : la valeur rendue par l'appel précédent.
        unsafe { libc::signal(libc::SIGHUP, avant) };
        let mut s = session.unwrap();
        let (texte, _) = lire_apres_la_fin(&mut s);
        assert!(
            !texte.contains("survit"),
            "le programme ignore le raccrochage : {texte:?}"
        );
    }

    #[test]
    fn lacher_la_session_ne_laisse_ni_le_programme_ni_son_groupe() {
        // Sourds au raccrochage, le programme comme le processus qu'il a
        // lancé dans son groupe : seul l'arrêt forcé du groupe en vient à
        // bout.
        let script = "trap '' HUP; sleep 600 & echo \"$$ $!\"; wait";
        let s = lancer(&sh(script), Taille::bornee(80, 24)).unwrap();
        let mut lecteur = s.lecteur;
        let mut texte = String::new();
        let mut tampon = [0_u8; 64];
        while !texte.contains('\n') {
            let n = lecteur.read(&mut tampon).unwrap();
            assert_ne!(n, 0, "fin avant les numéros : {texte:?}");
            texte.push_str(&String::from_utf8_lossy(&tampon[..n]));
        }
        let numeros: Vec<i32> = texte
            .split_whitespace()
            .map(|n| n.parse().unwrap())
            .collect();
        let [programme, fils] = numeros[..] else {
            panic!("deux numéros attendus : {texte:?}");
        };
        let vivant = |numero: i32| {
            rustix::process::test_kill_process(rustix::process::Pid::from_raw(numero).unwrap())
                .is_ok()
        };
        assert!(vivant(programme) && vivant(fils));
        drop(s.controle);
        drop(s.ecrivain);
        assert!(!vivant(programme), "le programme survit à la session");
        // Orphelin, le fils est récolté par le système : l'affaire d'un
        // instant, pas de l'appel.
        let limite = Instant::now() + Duration::from_secs(5);
        while vivant(fils) && Instant::now() < limite {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!vivant(fils), "un processus du groupe survit à la session");
    }
}
