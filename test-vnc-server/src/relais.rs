//! Relais devant le serveur RFB, pour que l'arrêt du serveur de test soit une
//! fermeture propre.
//!
//! La bibliothèque tient elle-même les connexions de ses pairs. Si le
//! processus meurt pendant qu'il reste des octets reçus et pas encore lus
//! (un pair demande des mises à jour d'écran en continu), le noyau envoie une
//! réinitialisation (RST) au lieu d'une fermeture (FIN). Le scénario « le
//! serveur s'arrête proprement » voyait alors, de temps en temps, une coupure.
//!
//! Ce relais tient les connexions à sa place. À l'arrêt, il cesse d'écouter,
//! ferme son côté d'écriture vers chaque pair (FIN), puis lit et jette ce qui
//! arrive encore jusqu'à ce que le pair ferme à son tour : plus rien ne reste
//! non lu, et le noyau n'a aucune raison de réinitialiser.

use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinSet;

/// Ce qu'on laisse à un pair pour fermer après notre FIN. Un pair qui ne
/// ferme pas (figé, ou qui ne lit plus) ne retient pas l'arrêt au-delà.
const DELAI_DE_FERMETURE: Duration = Duration::from_secs(2);

/// Relaie chaque connexion reçue sur `ecoute` vers le serveur RFB local du
/// port `interne`, jusqu'à ce que `arret` passe à `true`. Rend la main une
/// fois chaque pair fermé proprement.
pub async fn ecouter(ecoute: TcpListener, interne: u16, mut arret: watch::Receiver<bool>) {
    let mut connexions = JoinSet::new();
    let pour_chaque_pair = arret.clone();
    loop {
        tokio::select! {
            accepte = ecoute.accept() => {
                let Ok((pair, _)) = accepte else { continue };
                connexions.spawn(relayer(pair, interne, pour_chaque_pair.clone()));
            }
            // L'émetteur lâché vaut un arrêt : plus personne ne le demandera.
            _ = arret.wait_for(|a| *a) => break,
        }
    }
    // Le port est rendu avant d'attendre les pairs : le serveur suivant du
    // même scénario peut s'y mettre tout de suite.
    drop(ecoute);
    while connexions.join_next().await.is_some() {}
}

async fn relayer(mut pair: TcpStream, interne: u16, mut arret: watch::Receiver<bool>) {
    let Ok(mut serveur) = TcpStream::connect(("127.0.0.1", interne)).await else {
        return;
    };
    // Les messages RFB sont petits et attendus tout de suite, dans les deux sens.
    let _ = pair.set_nodelay(true);
    let _ = serveur.set_nodelay(true);
    let arrete = tokio::select! {
        _ = tokio::io::copy_bidirectional(&mut pair, &mut serveur) => false,
        _ = arret.wait_for(|a| *a) => true,
    };
    if arrete {
        fermer_proprement(pair).await;
    }
}

/// FIN vers le pair, puis lecture jusqu'à sa propre fermeture.
async fn fermer_proprement(mut pair: TcpStream) {
    if pair.shutdown().await.is_err() {
        return;
    }
    let mut jete = [0_u8; 4096];
    let _ = tokio::time::timeout(DELAI_DE_FERMETURE, async {
        while matches!(pair.read(&mut jete).await, Ok(n) if n > 0) {}
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::ecouter;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::watch;

    /// Un « serveur RFB » qui ne lit jamais : tout ce que le pair envoie reste
    /// en attente, le pire cas pour une fermeture.
    async fn serveur_sourd() -> (u16, tokio::task::JoinHandle<()>) {
        let ecoute = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = ecoute.local_addr().unwrap().port();
        let tache = tokio::spawn(async move {
            let mut gardees = Vec::new();
            while let Ok((c, _)) = ecoute.accept().await {
                gardees.push(c);
            }
        });
        (port, tache)
    }

    /// Un pair qui écrit sans arrêt voit une fin de flux à l'arrêt du relais,
    /// jamais une réinitialisation. Répété : sans la fermeture propre, la
    /// réinitialisation dépend de l'instant et ne se montre pas à chaque fois.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn l_arret_est_une_fin_de_flux_pour_un_pair_qui_ecrit_sans_arret() {
        for essai in 0..25 {
            let (interne, sourd) = serveur_sourd().await;
            let ecoute = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let port = ecoute.local_addr().unwrap().port();
            let (arreter, arret) = watch::channel(false);
            let relais = tokio::spawn(ecouter(ecoute, interne, arret));

            let pair = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let (mut lecture, mut ecriture) = pair.into_split();
            let bavard = tokio::spawn(async move {
                let demande = [3_u8, 1, 0, 0, 0, 0, 2, 128, 1, 224].repeat(50);
                while ecriture.write_all(&demande).await.is_ok() {}
            });
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            arreter.send(true).unwrap();

            let mut tampon = [0_u8; 1024];
            let fin = loop {
                match lecture.read(&mut tampon).await {
                    Ok(0) => break Ok(()),
                    Ok(_) => {}
                    Err(e) => break Err(e),
                }
            };
            assert!(
                fin.is_ok(),
                "essai {essai} : {fin:?} au lieu d'une fin de flux"
            );
            // Le pair ferme à son tour : le relais rend la main sans attendre
            // son délai.
            bavard.abort();
            drop(lecture);
            tokio::time::timeout(std::time::Duration::from_secs(1), relais)
                .await
                .expect("le relais attend encore après la fermeture du pair")
                .unwrap();
            sourd.abort();
        }
    }

    /// Le port d'écoute est rendu dès l'arrêt, avant que les pairs aient
    /// fermé : le scénario relance un serveur sur le même port aussitôt.
    #[tokio::test]
    async fn le_port_est_rendu_des_l_arret() {
        let (interne, sourd) = serveur_sourd().await;
        let ecoute = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = ecoute.local_addr().unwrap().port();
        let (arreter, arret) = watch::channel(false);
        let relais = tokio::spawn(ecouter(ecoute, interne, arret));
        // Un pair qui ne ferme pas : le relais l'attend, son délai durant.
        let _pair = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        arreter.send(true).unwrap();
        let mut repris = None;
        for _ in 0..50 {
            if let Ok(l) = TcpListener::bind(("127.0.0.1", port)).await {
                repris = Some(l);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(repris.is_some(), "port {port} encore pris après l'arrêt");
        assert!(
            !relais.is_finished(),
            "le relais devait encore attendre son pair"
        );
        relais.abort();
        sourd.abort();
    }
}
