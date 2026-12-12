//! Port série : la console d'un commutateur, d'un routeur, d'une carte, dans un
//! onglet comme les autres.
//!
//! Le port est lu et écrit par deux fils d'exécution bloquants (la
//! bibliothèque ne connaît pas l'asynchrone) qui parlent au reste de
//! l'application par les mêmes canaux qu'une session SSH : le clavier entre
//! par `in_tx`, la sortie ressort par `out_rx`. Lâcher `in_tx` ferme le port :
//! le fil d'écriture s'arrête, lève le drapeau, le fil de lecture le voit à sa
//! prochaine échéance et s'en va, ce qui ferme `out_rx` et termine le pump.

use anyhow::{anyhow, Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Un port série présent sur la machine.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PortSerie {
    pub chemin: String,
    /// Ce que le système en dit (fabricant, produit USB), ou rien.
    pub description: String,
}

/// Les vitesses proposées, celles que l'on rencontre en pratique ; une autre
/// valeur reste acceptée par `ouvrir`.
pub const VITESSES: &[u32] = &[
    9600, 19_200, 38_400, 57_600, 115_200, 230_400, 460_800, 921_600,
];

/// Les ports série de la machine, triés par chemin.
///
/// Une énumération qui échoue (droits sur `/dev`, erreur de `serialport`) rend
/// une erreur, pas une liste vide que le formulaire lirait « aucun port série ».
pub fn lister_ports() -> Result<Vec<PortSerie>> {
    ports_depuis(serialport::available_ports())
}

/// Le cœur de [`lister_ports`], sur le résultat d'une énumération : de quoi
/// éprouver le cas d'échec sans casser `/dev`.
fn ports_depuis(
    enumeration: serialport::Result<Vec<serialport::SerialPortInfo>>,
) -> Result<Vec<PortSerie>> {
    let mut ports: Vec<PortSerie> = enumeration
        .map_err(|e| anyhow!("Énumération des ports série impossible : {e}"))?
        .into_iter()
        .map(|p| PortSerie {
            description: match &p.port_type {
                serialport::SerialPortType::UsbPort(u) => {
                    [u.manufacturer.as_deref(), u.product.as_deref()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" ")
                }
                serialport::SerialPortType::BluetoothPort => "Bluetooth".to_owned(),
                serialport::SerialPortType::PciPort => "PCI".to_owned(),
                serialport::SerialPortType::Unknown => String::new(),
            },
            chemin: p.port_name,
        })
        .collect();
    ports.sort_by(|a, b| a.chemin.cmp(&b.chemin));
    ports.dedup_by(|a, b| a.chemin == b.chemin);
    Ok(ports)
}

/// Ce que l'on vérifie d'un chemin avant d'ouvrir : quelque chose qui
/// ressemble à un port, pas un fichier quelconque du disque.
fn chemin_plausible(chemin: &str) -> bool {
    if chemin.is_empty() || chemin.contains('\0') {
        return false;
    }
    #[cfg(windows)]
    {
        let c = chemin.trim_start_matches(r"\\.\");
        // Sur les octets, pas sur des tranches de `str` : le chemin vient d'un
        // champ libre, et `c[..3]` panique quand l'octet 3 tombe au milieu d'un
        // caractère (« COé »).
        let b = c.as_bytes();
        b.len() > 3 && b[..3].eq_ignore_ascii_case(b"com") && b[3..].iter().all(u8::is_ascii_digit)
    }
    #[cfg(not(windows))]
    {
        // Par sa cible réelle : un lien vers /dev/pts/N (socat, udev) est un
        // port, un fichier ordinaire n'en est pas un.
        std::fs::canonicalize(chemin).is_ok_and(|reel| reel.starts_with("/dev/"))
    }
}

/// Une session ouverte : ses canaux et de quoi la décrire.
pub struct SessionSerie {
    pub in_tx: tokio::sync::mpsc::Sender<Vec<u8>>,
    pub out_rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    pub label: String,
}

/// Ouvre `chemin` à `vitesse` bauds, 8 bits, sans parité, un bit d'arrêt, sans
/// contrôle de flux (le réglage des consoles série), et lance les deux fils.
pub fn ouvrir(chemin: &str, vitesse: u32) -> Result<SessionSerie> {
    if !chemin_plausible(chemin) {
        return Err(anyhow!("« {chemin} » n'est pas un port série."));
    }
    if vitesse == 0 {
        return Err(anyhow!("La vitesse doit être un nombre de bauds non nul."));
    }
    let port = serialport::new(chemin, vitesse)
        .data_bits(serialport::DataBits::Eight)
        .parity(serialport::Parity::None)
        .stop_bits(serialport::StopBits::One)
        .flow_control(serialport::FlowControl::None)
        // Une lecture rend la main régulièrement : c'est là que le fil de
        // lecture regarde si on lui a demandé de partir.
        .timeout(Duration::from_millis(50))
        .open()
        .with_context(|| format!("Ouverture de {chemin} impossible"))?;
    let mut ecriture = port
        .try_clone()
        .with_context(|| format!("Port {chemin} : second descripteur impossible"))?;
    let mut lecture = port;
    let arret = Arc::new(AtomicBool::new(false));
    let (in_tx, mut in_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
    let (out_tx, out_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);

    let arret_ecriture = arret.clone();
    std::thread::Builder::new()
        .name("serie-ecriture".into())
        .spawn(move || {
            use std::io::Write as _;
            // Le fil d'écriture ne doit jamais rester bloqué : il tient un
            // descripteur du port, donc son verrou exclusif, et un port qui ne
            // se referme pas ne se rouvre plus. D'où :
            // - pas de `flush`, qui attend sans délai que tout soit émis
            //   (`tcdrain`) ; le pilote émet de lui-même ce qu'il a reçu ;
            // - un octet par `write` : chaque appel attend que le port soit
            //   prêt (délai du port), et un terminal prêt accepte au moins un
            //   octet sans bloquer, alors qu'un bloc plus grand que la place
            //   libre bloque le `write` jusqu'à ce que l'équipement lise ;
            // - un délai dépassé n'arrête pas la session (l'équipement peut
            //   lire plus tard) ; on repart, sauf si la session se ferme.
            // Les débits série (115 200 bauds, 11 Kio/s) rendent négligeable le
            // coût d'un appel par octet.
            let fermee = |in_rx: &tokio::sync::mpsc::Receiver<Vec<u8>>| {
                arret_ecriture.load(Ordering::Relaxed) || in_rx.is_closed()
            };
            'session: while let Some(octets) = in_rx.blocking_recv() {
                let mut reste = octets.as_slice();
                while let Some(octet) = reste.first() {
                    match ecriture.write(std::slice::from_ref(octet)) {
                        Ok(0) => break 'session,
                        Ok(_) => reste = &reste[1..],
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::TimedOut
                                    | std::io::ErrorKind::WouldBlock
                                    | std::io::ErrorKind::Interrupted
                            ) =>
                        {
                            if fermee(&in_rx) {
                                break 'session;
                            }
                        }
                        Err(_) => break 'session,
                    }
                }
            }
            arret_ecriture.store(true, Ordering::Relaxed);
        })
        .context("fil d'écriture série")?;

    std::thread::Builder::new()
        .name("serie-lecture".into())
        .spawn(move || {
            use std::io::Read as _;
            let mut tampon = [0u8; 4096];
            // Le fil part aussi quand la sortie n'a plus de lecteur (onglet
            // fermé), et le dit au fil d'écriture, qui lâche alors le port même
            // face à un équipement qui ne lit plus.
            while !arret.load(Ordering::Relaxed) && !out_tx.is_closed() {
                match lecture.read(&mut tampon) {
                    Ok(0) => break,
                    Ok(n) => {
                        if out_tx.blocking_send(tampon[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            arret.store(true, Ordering::Relaxed);
        })
        .context("fil de lecture série")?;

    Ok(SessionSerie {
        in_tx,
        out_rx,
        label: format!("{chemin} @ {vitesse}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_chemin_hors_de_dev_n_est_pas_un_port() {
        #[cfg(not(windows))]
        {
            assert!(chemin_plausible("/dev/null"), "un nœud de /dev");
            assert!(!chemin_plausible("/etc/passwd"));
            assert!(!chemin_plausible("/dev/inexistant-avash"));
            assert!(!chemin_plausible(""));
            assert!(ouvrir("/etc/passwd", 9600).is_err());
            // Un lien vers /dev vaut sa cible : c'est ainsi que socat et udev
            // nomment un port.
            let lien =
                std::env::temp_dir().join(format!("avash-serie-lien-{}", std::process::id()));
            let _ = std::fs::remove_file(&lien);
            std::os::unix::fs::symlink("/dev/null", &lien).unwrap();
            assert!(chemin_plausible(lien.to_str().unwrap()));
            let _ = std::fs::remove_file(&lien);
        }
        #[cfg(windows)]
        {
            assert!(chemin_plausible("COM3"));
            assert!(chemin_plausible(r"\\.\COM12"));
            assert!(!chemin_plausible(r"C:\Windows\notepad.exe"));
            // Un chemin non ASCII dont l'octet 3 tombe au milieu d'un caractère
            // ne panique pas : il est refusé.
            assert!(!chemin_plausible("COé"));
            assert!(!chemin_plausible("abé"));
            assert!(!chemin_plausible("COMx"));
        }
        assert!(ouvrir("/dev/null", 0).is_err(), "vitesse nulle refusée");
    }

    /// Une énumération qui échoue (droits sur `/dev`, erreur de `serialport`)
    /// n'est pas une machine sans port.
    #[test]
    fn une_enumeration_en_erreur_ne_vaut_pas_zero_port() {
        let e = ports_depuis(Err(serialport::Error::new(
            serialport::ErrorKind::Unknown,
            "lecture de /dev refusée",
        )))
        .unwrap_err();
        assert!(e.to_string().contains("lecture de /dev refusée"), "{e}");
        let port = |nom: &str| serialport::SerialPortInfo {
            port_name: nom.into(),
            port_type: serialport::SerialPortType::Unknown,
        };
        let ports = ports_depuis(Ok(vec![
            port("/dev/ttyUSB1"),
            port("/dev/ttyUSB0"),
            port("/dev/ttyUSB1"),
        ]))
        .unwrap();
        let chemins: Vec<&str> = ports.iter().map(|p| p.chemin.as_str()).collect();
        assert_eq!(
            chemins,
            ["/dev/ttyUSB0", "/dev/ttyUSB1"],
            "triés, sans doublon"
        );
        assert_eq!(ports_depuis(Ok(Vec::new())).unwrap(), [] as [PortSerie; 0]);
    }

    /// Un pseudo-terminal : le maître, possédé (fermé à sa chute), et
    /// l'esclave par son chemin, que la session rouvre elle-même.
    ///
    /// Par `nix` (types possédants, `ptsname_r` réentrant) plutôt que par la FFI
    /// libc : `ptsname(3)` rend un tampon statique non réentrant.
    #[cfg(target_os = "linux")]
    fn pty() -> (nix::pty::PtyMaster, String) {
        use nix::fcntl::OFlag;
        let maitre = nix::pty::posix_openpt(OFlag::O_RDWR | OFlag::O_NOCTTY).expect("posix_openpt");
        nix::pty::grantpt(&maitre).expect("grantpt");
        nix::pty::unlockpt(&maitre).expect("unlockpt");
        let nom = nix::pty::ptsname_r(&maitre).expect("ptsname_r");
        (maitre, nom)
    }

    /// Ce qui est écrit ressort par le maître du pseudo-terminal, et ce que
    /// le maître écrit arrive par `out_rx` ; fermer `in_tx` termine tout.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn une_session_lit_et_ecrit_sur_un_pseudo_terminal() {
        use std::io::{Read as _, Write as _};
        let (mut maitre, esclave) = pty();
        let SessionSerie {
            in_tx,
            mut out_rx,
            label,
        } = ouvrir(&esclave, 115_200).unwrap();
        assert_eq!(label, format!("{esclave} @ 115200"));

        in_tx.send(b"show version\r".to_vec()).await.unwrap();
        let mut recu = Vec::new();
        let mut tampon = [0u8; 64];
        while !recu.ends_with(b"\r") {
            let n = maitre.read(&mut tampon).unwrap();
            assert!(n > 0);
            recu.extend_from_slice(&tampon[..n]);
        }
        assert_eq!(recu, b"show version\r");

        maitre.write_all(b"equipement-test v1\r\n").unwrap();
        let mut sortie = Vec::new();
        while !sortie.ends_with(b"\r\n") {
            let bloc = tokio::time::timeout(Duration::from_secs(5), out_rx.recv())
                .await
                .expect("sortie attendue")
                .expect("canal vivant");
            sortie.extend_from_slice(&bloc);
        }
        assert_eq!(sortie, b"equipement-test v1\r\n");

        drop(in_tx);
        // Le fil de lecture part à sa prochaine échéance : le canal se ferme.
        let fin = tokio::time::timeout(Duration::from_secs(5), async {
            while out_rx.recv().await.is_some() {}
        })
        .await;
        assert!(
            fin.is_ok(),
            "la session ne s'est pas arrêtée après la fermeture du clavier"
        );
        drop(maitre);
    }

    /// Un équipement qui ne lit plus (le maître du pseudo-terminal ne lit
    /// rien) et un gros collage : fermer l'onglet (lâcher `in_tx` et `out_rx`)
    /// libère quand même le port, qui se rouvre aussitôt.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn fermer_libere_le_port_meme_si_l_ecriture_est_bloquee() {
        let (maitre, esclave) = pty();
        let SessionSerie { in_tx, out_rx, .. } = ouvrir(&esclave, 115_200).unwrap();
        for _ in 0..16 {
            in_tx.send(vec![b'x'; 64 * 1024]).await.unwrap();
        }
        // Laisse le fil d'écriture remplir le tampon du terminal et s'y bloquer.
        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(in_tx);
        drop(out_rx);
        let echeance = std::time::Instant::now() + Duration::from_secs(2);
        let rouvert = loop {
            match ouvrir(&esclave, 115_200) {
                Ok(s) => break Ok(s),
                Err(_) if std::time::Instant::now() < echeance => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(e) => break Err(e),
            }
        };
        assert!(
            rouvert.is_ok(),
            "le port reste tenu après la fermeture : {:#}",
            rouvert.err().unwrap()
        );
        drop(maitre);
    }
}
