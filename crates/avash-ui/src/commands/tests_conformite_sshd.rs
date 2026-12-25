//! Conformité contre de vrais serveurs SSH (OpenSSH de plusieurs âges et
//! distributions, Dropbear), par les commandes de l'application.
//!
//! Joués par `scripts/conformite-sshd.sh`, qui démarre les serveurs et pose
//! `CONFORMITE_SSHD_SERVEURS` (`nom|adresse …`) et `CONFORMITE_SSHD_CLE`. Le
//! client `ssh` du poste relit ce qu'Avash a écrit : l'arbitre n'est pas notre
//! propre lecture du protocole.
use super::tests::{app_de_test, with_ssh_config};
use super::*;
use std::fmt::Write as _;
use std::path::Path;
use tauri::Manager as _;

type App = tauri::App<tauri::test::MockRuntime>;

const RACINE: &str = "/home/essai";
/// Les empreintes d'un dossier, dans un ordre et un format communs à GNU et à
/// busybox.
const EMPREINTES: &str = "find . -type f -exec sha256sum {} + | LC_ALL=C sort";

struct Serveur {
    nom: String,
    adresse: String,
}

fn variable(nom: &str) -> String {
    std::env::var(nom).unwrap_or_else(|_| panic!("{nom} absente : scripts/conformite-sshd.sh"))
}

fn serveurs() -> Vec<Serveur> {
    let lus: Vec<_> = variable("CONFORMITE_SSHD_SERVEURS")
        .split_whitespace()
        .map(|s| {
            let (nom, adresse) = s.split_once('|').unwrap();
            Serveur {
                nom: nom.to_owned(),
                adresse: adresse.to_owned(),
            }
        })
        .collect();
    assert!(lus.len() >= 2, "au moins deux serveurs attendus");
    lus
}

/// Chaque serveur sous son nom, et une fois derrière chacun des autres
/// (`cible-par-rebond`), sous un nom que seul le rebond sait résoudre : sans
/// rebond, la connexion échouerait.
fn configuration(serveurs: &[Serveur]) -> String {
    let mut c = format!(
        "Host *\n  User essai\n  IdentityFile {}\n",
        variable("CONFORMITE_SSHD_CLE")
    );
    for s in serveurs {
        let _ = write!(c, "\nHost {}\n  HostName {}\n", s.nom, s.adresse);
        for r in serveurs.iter().filter(|r| r.nom != s.nom) {
            let _ = write!(
                c,
                "\nHost {}-par-{}\n  HostName interne-{}\n  ProxyJump {}\n",
                s.nom, r.nom, s.nom, r.nom
            );
        }
    }
    c
}

/// Une commande par le vrai `ssh` : prépare le décor, et relit le résultat.
fn arbitre(s: &Serveur, commande: &str) -> String {
    let o = std::process::Command::new("ssh")
        .args(["-F", "/dev/null", "-o", "BatchMode=yes", "-o"])
        .args(["StrictHostKeyChecking=no", "-o", "LogLevel=ERROR", "-o"])
        .args(["UserKnownHostsFile=/dev/null", "-i"])
        .arg(variable("CONFORMITE_SSHD_CLE"))
        .arg(format!("essai@{}", s.adresse))
        .arg(commande)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{} : `{commande}` : {}",
        s.nom,
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}

/// Les empreintes d'un dossier du serveur ; une liste vide serait un arbitre
/// sans ses outils, pas un dossier vide.
fn empreintes(s: &Serveur, dossier: &str) -> String {
    let lues = arbitre(s, &format!("cd {dossier} && {EMPREINTES}"));
    assert!(!lues.is_empty(), "{} : {dossier} illisible", s.nom);
    lues
}

fn empreintes_ici(dossier: &Path) -> String {
    let o = std::process::Command::new("sh")
        .args(["-c", EMPREINTES])
        .current_dir(dossier)
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap()
}

/// Des noms qu'un shell ou un protocole lirait de travers, un fichier vide, un
/// fichier de plusieurs bandes.
fn arbre(racine: &Path) {
    std::fs::create_dir_all(racine.join("sous dossier/profond")).unwrap();
    for (nom, contenu) in [
        ("simple.txt", "un"),
        ("l'été à $5 `x`.txt", "deux"),
        ("-tiret", "trois"),
        ("esp ace ", "quatre"),
        ("vide", ""),
        ("sous dossier/profond/é;è&.sh", "cinq"),
    ] {
        std::fs::write(racine.join(nom), contenu).unwrap();
    }
    let gros: Vec<u8> = (0..6_000_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    std::fs::write(racine.join("gros.bin"), gros).unwrap();
}

async fn ouvrir(app: &App, id: u64, alias: &str) {
    let ouverture = pty_open(
        app.handle().clone(),
        app.state::<SessionStore>(),
        id,
        alias.to_owned(),
        None,
        80,
        24,
    );
    tokio::time::timeout(std::time::Duration::from_secs(30), ouverture)
        .await
        .unwrap_or_else(|_| panic!("{alias} : ouverture sans fin"))
        .unwrap_or_else(|e| panic!("{alias} : {e}"));
}

async fn copier(app: &App, de: u64, dossier: &str, vers: u64, direct: bool) -> Result<(), String> {
    let copie = sftp_copier_vers(
        app.handle().clone(),
        app.state::<SessionStore>(),
        app.state::<TransfertsStore>(),
        de,
        de * 100 + vers,
        dossier.to_owned(),
        true,
        vers,
        format!("{RACINE}/recu"),
        direct,
    );
    let faite = tokio::time::timeout(std::time::Duration::from_secs(60), copie)
        .await
        .expect("copie sans fin")?;
    assert!(
        faite.refuses.is_empty() && faite.ecartes.is_empty(),
        "copie incomplète : refusés {:?}, écartés {:?}",
        faite.refuses,
        faite.ecartes
    );
    Ok(())
}

/// Un dossier envoyé, relu par `ssh`, puis rapporté, y compris après une
/// coupure franche ; la même machine jointe par chaque rebond.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "contre de vrais sshd : scripts/conformite-sshd.sh"]
async fn conformite_sshd_transferts_et_rebonds() {
    let serveurs = serveurs();
    let _g = with_ssh_config(&configuration(&serveurs));
    let ici = std::env::temp_dir().join(format!("avash-sshd-{}", std::process::id()));
    let source = ici.join("arbre");
    arbre(&source);
    let attendu = empreintes_ici(&source);
    let app = app_de_test();
    for (i, s) in (1..).zip(&serveurs) {
        ouvrir(&app, i, &s.nom).await;
        let sftp = sftp_of(&app.state::<SessionStore>(), i).await.unwrap();
        arbitre(s, "rm -rf arbre");
        let distant = format!("{RACINE}/arbre");
        let bilan = sftp
            .upload_dir_bilan(&source, &distant, None, |_| {})
            .await
            .unwrap_or_else(|e| panic!("{} : envoi : {e:#}", s.nom));
        assert!(bilan.refuses.is_empty(), "{} : {bilan:?}", s.nom);
        assert_eq!(
            empreintes(s, "arbre"),
            attendu,
            "{} : dossier envoyé",
            s.nom
        );

        let retour = ici.join(format!("retour-{}", s.nom));
        // Coupé net dès les premiers octets reçus, sans rien prévenir.
        let recu = tokio::sync::Notify::new();
        tokio::select! {
            biased;
            () = recu.notified() => {}
            r = sftp.download_dir_bilan(&distant, &retour, None, |_| recu.notify_one()) => {
                panic!("{} : fini avant la coupure : {r:?}", s.nom)
            }
        }
        assert_ne!(
            empreintes_ici(&retour),
            attendu,
            "{} : rien à reprendre",
            s.nom
        );
        let bilan = sftp
            .download_dir_bilan(&distant, &retour, None, |_| {})
            .await
            .unwrap_or_else(|e| panic!("{} : retour : {e:#}", s.nom));
        assert!(bilan.refuses.is_empty(), "{} : {bilan:?}", s.nom);
        assert_eq!(empreintes_ici(&retour), attendu, "{} : retour", s.nom);
        println!("  ✓ {} : dossier envoyé, coupé, repris", s.nom);
    }
    let mut id = 100;
    for s in &serveurs {
        for r in serveurs.iter().filter(|r| r.nom != s.nom) {
            id += 1;
            ouvrir(&app, id, &format!("{}-par-{}", s.nom, r.nom)).await;
            let sftp = sftp_of(&app.state::<SessionStore>(), id).await.unwrap();
            let vus = sftp.list(&format!("{RACINE}/arbre")).await.unwrap();
            assert_eq!(vus.len(), 7, "{} par {} : {vus:?}", s.nom, r.nom);
        }
        println!("  ✓ {} : joint par chacun des autres", s.nom);
    }
    let _ = std::fs::remove_dir_all(&ici);
}

/// Chaque serveur copie un dossier à chaque autre. La copie directe réussit
/// depuis un OpenSSH 8.5 ou suivant ; ailleurs elle se refuse sans rien écrire,
/// et la copie par le poste prend le relais.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "contre de vrais sshd : scripts/conformite-sshd.sh"]
async fn conformite_sshd_copies_entre_hotes() {
    let serveurs = serveurs();
    let _g = with_ssh_config(&configuration(&serveurs));
    let app = app_de_test();
    let mut attendu = String::new();
    for (i, s) in (1..).zip(&serveurs) {
        arbitre(
            s,
            "rm -rf lot; mkdir -p 'lot/a b'; echo un > lot/un; echo deux > \"lot/a b/l'été\"; \
             head -c 3000000 /dev/zero > lot/gros",
        );
        attendu = empreintes(s, "lot");
        ouvrir(&app, i, &s.nom).await;
        let nom = app.state::<SessionStore>().inner.lock().unwrap()[&i]
            .machine
            .nom()
            .to_owned();
        app.state::<crate::pret_agent::AccordsAgent>().accorder(nom);
    }
    let mut directes = 0;
    for (i, source) in (1..).zip(&serveurs) {
        // La version que la source annonce elle-même, pas une liste d'ici.
        let version = arbitre(source, "ssh -V 2>&1");
        let recente = version
            .strip_prefix("OpenSSH_")
            .and_then(|v| v.split('p').next()?.parse::<f32>().ok())
            .is_some_and(|v| v >= 8.5);
        for (j, cible) in (1..).zip(&serveurs) {
            if i == j {
                continue;
            }
            let trajet = format!("{} vers {}", source.nom, cible.nom);
            arbitre(cible, "rm -rf recu; mkdir recu");
            let lot = format!("{RACINE}/lot");
            let directe = copier(&app, i, &lot, j, true).await;
            if recente {
                directe.unwrap_or_else(|e| panic!("{trajet} : {e}"));
                directes += 1;
            } else {
                let refus = directe.expect_err(&trajet);
                assert!(refus.contains("OpenSSH 8.5"), "{trajet} : {refus}");
                assert_eq!(arbitre(cible, "ls -A recu"), "", "{trajet} : refus");
                copier(&app, i, &lot, j, false)
                    .await
                    .unwrap_or_else(|e| panic!("{trajet}, par le poste : {e}"));
            }
            assert_eq!(empreintes(cible, "recu/lot"), attendu, "{trajet}");
        }
        println!(
            "  ✓ {} : copie {} vers chacun des autres",
            source.nom,
            if recente { "directe" } else { "par le poste" }
        );
    }
    assert!(directes > 0, "aucune copie directe éprouvée");
}
