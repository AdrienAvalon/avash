//! Éprouve SFTP contre un sshd OpenSSH en conteneur : dépôt, relecture,
//! effacement. Les tests d'intégration passent par un serveur en mémoire,
//! dont le sous-système SFTP est le nôtre ; celui-ci ne l'est pas.
//!
//! Usage : cargo run -p avash --example `sftp_conformite` -- <port> <user> <mdp>
//!
//! L'hôte vient de `CONFORMITE_HOTE` (127.0.0.1 par défaut ; « docker » dans un job
//! conteneurisé, où les conteneurs de test tournent dans un démon à part).

// Programme d'essai lancé à la main : un décor qui échoue doit s'arrêter net,
// d'où les `unwrap` et `expect`, que le lint `unwrap_used` signalerait.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    let mut a = std::env::args().skip(1);
    let port: u16 = a.next().and_then(|v| v.parse().ok()).unwrap_or(2222);
    let user = a.next().unwrap_or_else(|| "essai".to_owned());
    let mdp = a.next().unwrap_or_else(|| "essai-mot-de-passe".to_owned());

    // Fichier de confiance neuf : le conteneur regénère sa clé d'hôte à chaque
    // construction, sinon un premier contact deviendrait un changement de clé.
    let bac = std::env::temp_dir().join(format!("avash-conf-sftp-{}", std::process::id()));
    std::fs::create_dir_all(bac.join(".ssh")).ok();
    // SAFETY: `#[tokio::main]` a lancé les fils du runtime, mais ils dorment et
    // ne lisent pas l'environnement ; aucun code C (ring, russh) n'a encore
    // démarré, donc aucun `getenv` concurrent. Seule écriture du programme.
    unsafe { std::env::set_var("AVASH_HOME", &bac) };

    let auth = avash::ssh::ClientAuth {
        user,
        key_path: None,
        password: Some(mdp.into()),
        regles: avash::ssh::ReglesSsh::default(),
    };
    let resultat = eprouver(&auth, port).await;
    std::fs::remove_dir_all(&bac).ok();

    match resultat {
        Ok(taille) => {
            println!("  ✓ SFTP : dépôt, relecture ({taille} octets) et effacement");
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("  ✗ SFTP : {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn eprouver(auth: &avash::ssh::ClientAuth, port: u16) -> anyhow::Result<usize> {
    let hote = std::env::var("CONFORMITE_HOTE").unwrap_or_else(|_| "127.0.0.1".to_owned());
    let s = avash::ssh::AvashSession::connect(&hote, port, auth).await?;
    let h = avash::sftp::SftpHandle::open(s).await?;

    // Un contenu qui n'est ni vide ni purement ASCII : les deux cas où un
    // transfert peut sembler fonctionner sans l'être.
    let contenu: Vec<u8> = "conformité SFTP — accents, ligne 1\n\u{0}\u{1}\u{2}binaire\n"
        .bytes()
        .cycle()
        .take(200_000)
        .collect();
    let distant = format!("/tmp/avash-conf-{}.bin", std::process::id());
    let local = std::env::temp_dir().join(format!("avash-conf-{}.bin", std::process::id()));
    std::fs::write(&local, &contenu)?;

    h.upload(&local, &distant).await?;
    let relu = std::env::temp_dir().join(format!("avash-conf-relu-{}.bin", std::process::id()));
    h.download(&distant, &relu).await?;

    let octets = std::fs::read(&relu)?;
    anyhow::ensure!(
        octets == contenu,
        "le fichier relu diffère de l'original ({} contre {} octets)",
        octets.len(),
        contenu.len()
    );

    h.remove(&distant, false).await?;
    anyhow::ensure!(
        h.download(&distant, &relu).await.is_err(),
        "le fichier effacé se télécharge encore"
    );

    std::fs::remove_file(&local).ok();
    std::fs::remove_file(&relu).ok();
    Ok(contenu.len())
}
