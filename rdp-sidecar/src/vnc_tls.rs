//! VeNCrypt : le VNC sous TLS, avec la même confiance au premier contact que
//! le RDP.
//!
//! Le client VNC porté sait négocier VeNCrypt (sous-types X.509) mais ne monte
//! pas TLS lui-même : il rend le flux à un « monteur » que ce module fournit.
//! Le flux est un `MaybeTls`, en clair jusqu'à l'accord, chiffré ensuite, du
//! même type avant et après pour que le client n'en sache rien. La CHAÎNE du
//! certificat n'est pas jugée par une autorité (comme pour le RDP), mais la
//! signature de la poignée de main l'est (`tls_epingle`), sans quoi l'épinglage
//! serait contournable, et le certificat est épinglé : sa clé publique est mémorisée
//! au premier contact sous `vnc:<hôte>:<port>` dans le fichier des
//! empreintes, et un changement refuse la connexion avant que le mot de passe
//! ne parte.

use crate::empreintes::{
    empreinte, empreinte_memorisee, juger_certificat, memoriser_empreinte, server_public_key,
    VerdictCert,
};
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

/// Le flux du client VNC : TCP en clair, ou TLS par-dessus une fois VeNCrypt
/// négocié. Un seul type, pour que le client porté garde le sien.
pub(crate) enum MaybeTls {
    Clair(TcpStream),
    Tls(Box<tokio_rustls::client::TlsStream<TcpStream>>),
}

impl AsyncRead for MaybeTls {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            MaybeTls::Clair(s) => Pin::new(s).poll_read(cx, buf),
            MaybeTls::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for MaybeTls {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            MaybeTls::Clair(s) => Pin::new(s).poll_write(cx, buf),
            MaybeTls::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            MaybeTls::Clair(s) => Pin::new(s).poll_flush(cx),
            MaybeTls::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            MaybeTls::Clair(s) => Pin::new(s).poll_shutdown(cx),
            MaybeTls::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

/// Le monteur que le client VNC appelle : TLS, puis le certificat est jugé.
pub(crate) fn monteur(hote: &str, port: u16) -> vnc::TlsUpgrader<MaybeTls> {
    let hote = hote.to_owned();
    Box::new(move |flux: MaybeTls| {
        Box::pin(async move {
            let MaybeTls::Clair(tcp) = flux else {
                return Err(vnc::VncError::General(
                    "VeNCrypt demandé sur un flux déjà chiffré".to_owned(),
                ));
            };
            monter(tcp, &hote, port)
                .await
                .map(|s| MaybeTls::Tls(Box::new(s)))
                .map_err(|e| vnc::VncError::General(format!("{e:#}")))
        })
    })
}

/// La clé d'un serveur VNC dans `rdp_known_hosts` : `vnc:<hôte>:<port>`.
///
/// Une seule construction, pour l'écriture de l'épingle comme pour sa lecture
/// (`vnc::exige_tls_pour`) : si les deux divergeaient, un serveur épinglé ne
/// serait plus retrouvé et redeviendrait joignable en clair, en silence.
pub(crate) fn cle_vnc(hote: &str, port: u16) -> String {
    format!("vnc:{hote}:{port}")
}

/// Monte TLS sur `tcp`, puis applique le TOFU sur la clé publique du serveur.
async fn monter(
    tcp: TcpStream,
    hote: &str,
    port: u16,
) -> anyhow::Result<tokio_rustls::client::TlsStream<TcpStream>> {
    use anyhow::Context as _;
    // La signature de la poignée de main est vérifiée, la chaîne ne l'est pas
    // (voir `tls_epingle`) : le VNC n'a pas de liaison de canal comme CredSSP,
    // un certificat rejoué livrerait le mot de passe.
    let (flux, cert) = match crate::tls_epingle::monter(tcp, hote).await {
        Ok(monte) => monte,
        Err(e) => {
            if let Some(dit) = crate::tls_epingle::explication(&e) {
                anyhow::bail!("{dit}");
            }
            return Err(anyhow::Error::new(e).context("passage TLS (VeNCrypt)"));
        }
    };
    let presentee = empreinte(&server_public_key(&cert)?);
    let cle = cle_vnc(hote, port);
    // Un fichier de confiance illisible (droits, ou UTF-8 invalide) est un refus
    // explicite, pas un « premier contact » : voir `empreinte_memorisee`.
    let memorisee =
        empreinte_memorisee(&cle).context("fichier de confiance illisible, connexion refusée")?;
    match juger_certificat(memorisee.as_deref(), &presentee) {
        VerdictCert::Connu => {}
        VerdictCert::PremierContact => memoriser_empreinte(&cle, &presentee)
            .context("mémorisation de l'empreinte du serveur VNC")?,
        VerdictCert::Change { attendue } => anyhow::bail!(
            "Le certificat de {cle} a changé.\n\nSoit le serveur a été réinstallé, \
             soit quelqu'un intercepte la connexion.\n\nEmpreinte présentée : {presentee}\n\
             Empreinte attendue  : {attendue}\n\nSi le changement est légitime, retirez \
             la ligne « {cle} » de rdp_known_hosts."
        ),
    }
    Ok(flux)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::io::AsyncReadExt as _;
    use tokio::net::TcpListener;
    use tokio_rustls::rustls;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// Un serveur TLS jetable : un certificat auto-signé neuf par appel, donc
    /// deux appels donnent deux empreintes.
    fn serveur_tls() -> Arc<rustls::ServerConfig> {
        let cle = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        let cert = cle.cert.der().clone();
        let prive = rustls::pki_types::PrivateKeyDer::Pkcs8(cle.signing_key.serialize_der().into());
        Arc::new(
            rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(vec![cert], prive)
                .unwrap(),
        )
    }

    /// Accepte la prochaine connexion, monte TLS côté serveur, puis tient le
    /// flux jusqu'à ce que le client raccroche. Une poignée de main qui
    /// échoue n'est pas une panique : c'est au client de le dire.
    fn accueillir(
        ecoute: &Arc<TcpListener>,
        config: Arc<rustls::ServerConfig>,
    ) -> tokio::task::JoinHandle<()> {
        let ecoute = Arc::clone(ecoute);
        tokio::spawn(async move {
            let (tcp, _) = ecoute.accept().await.unwrap();
            if let Ok(mut flux) = tokio_rustls::TlsAcceptor::from(config).accept(tcp).await {
                let _ = flux.read(&mut [0u8; 1]).await;
            }
        })
    }

    /// Le cas complet, tel que la suite bout en bout le joue contre le serveur
    /// de test : premier contact mémorisé, même certificat reconnu sans rien
    /// réécrire, certificat changé refusé avec les deux empreintes, et
    /// l'empreinte d'origine reste celle du fichier.
    #[test]
    fn le_montage_epingle_le_certificat_et_refuse_qu_il_change() {
        let bac = crate::empreintes::BacAvashHome::poser("vnc-tls");
        runtime().block_on(async {
            let ecoute = Arc::new(TcpListener::bind("127.0.0.1:0").await.unwrap());
            let port = ecoute.local_addr().unwrap().port();
            let origine = serveur_tls();
            let remplacant = serveur_tls();

            let serveur = accueillir(&ecoute, Arc::clone(&origine));
            let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            monter(tcp, "127.0.0.1", port)
                .await
                .expect("le premier contact est accepté");
            serveur.await.unwrap();
            let contenu = std::fs::read_to_string(bac.fichier_de_confiance()).unwrap();
            assert!(
                contenu.starts_with(&format!("vnc:127.0.0.1:{port} ")),
                "l'empreinte est mémorisée sous la clé VNC : {contenu:?}"
            );

            let serveur = accueillir(&ecoute, origine);
            let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            monter(tcp, "127.0.0.1", port)
                .await
                .expect("le même certificat est reconnu");
            serveur.await.unwrap();
            assert_eq!(
                std::fs::read_to_string(bac.fichier_de_confiance()).unwrap(),
                contenu,
                "un serveur connu ne fait rien réécrire"
            );

            let serveur = accueillir(&ecoute, remplacant);
            let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let refus = monter(tcp, "127.0.0.1", port)
                .await
                .expect_err("un certificat changé est refusé");
            serveur.await.unwrap();
            let msg = format!("{refus:#}");
            for attendu in [
                "a changé",
                "Empreinte présentée",
                "Empreinte attendue",
                "rdp_known_hosts",
            ] {
                assert!(msg.contains(attendu), "{attendu:?} absent de {msg:?}");
            }
            assert_eq!(
                std::fs::read_to_string(bac.fichier_de_confiance()).unwrap(),
                contenu,
                "le refus ne touche pas à l'empreinte d'origine"
            );
        });
    }

    /// Un serveur qui accepte puis raccroche sans parler TLS : le montage
    /// échoue proprement, sans panique, et le message dit VeNCrypt.
    #[test]
    fn un_serveur_qui_ne_parle_pas_tls_fait_echouer_le_montage() {
        runtime().block_on(async {
            let ecoute = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = ecoute.local_addr().unwrap().port();
            let serveur = tokio::spawn(async move {
                let (tcp, _) = ecoute.accept().await.unwrap();
                drop(tcp);
            });
            let client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let issue = monteur("127.0.0.1", port)(MaybeTls::Clair(client)).await;
            serveur.await.unwrap();
            let Err(vnc::VncError::General(msg)) = issue else {
                panic!("un TLS sans serveur TLS doit échouer");
            };
            assert!(msg.contains("VeNCrypt"), "{msg}");
        });
    }

    /// La clé d'épinglage porte le protocole : un serveur RDP et un serveur VNC
    /// sur la même adresse ne partagent pas leur empreinte.
    #[test]
    fn la_cle_d_epinglage_distingue_le_vnc() {
        assert_eq!(cle_vnc("h", 5901), "vnc:h:5901");
        assert_ne!(cle_vnc("h", 3389), format!("{}:{}", "h", 3389));
    }

    /// Le lien entre l'épingle écrite par le montage TLS et l'exigence de TLS
    /// des connexions suivantes : sans épingle, rien n'est exigé ; après un
    /// premier contact VeNCrypt, TLS l'est ; un fichier de confiance illisible
    /// est un refus, jamais un « rien d'épinglé ».
    #[test]
    fn une_epingle_vnc_ecrite_exige_tls_ensuite() {
        let bac = crate::empreintes::BacAvashHome::poser("vnc-exige-tls");
        runtime().block_on(async {
            let ecoute = Arc::new(TcpListener::bind("127.0.0.1:0").await.unwrap());
            let port = ecoute.local_addr().unwrap().port();
            let a = crate::args::parse_args_de(
                &[
                    "--host",
                    "127.0.0.1",
                    "--port",
                    &port.to_string(),
                    "-u",
                    "essai",
                    "--vnc",
                ],
                "",
            )
            .unwrap();
            assert!(!crate::vnc::exige_tls_pour(&a).unwrap(), "rien d'épinglé");

            let serveur = accueillir(&ecoute, serveur_tls());
            let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            monter(tcp, "127.0.0.1", port)
                .await
                .expect("premier contact");
            serveur.await.unwrap();
            assert!(
                crate::vnc::exige_tls_pour(&a).unwrap(),
                "épinglé : TLS exigé"
            );

            std::fs::write(bac.fichier_de_confiance(), [0xff, 0xfe, 0x00]).unwrap();
            assert!(crate::vnc::exige_tls_pour(&a).is_err(), "illisible : refus");
        });
    }

    /// Monte TLS côté client vers `port` et rend le flux tel que le client
    /// VNC le tient.
    async fn flux_tls(port: u16) -> MaybeTls {
        let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        MaybeTls::Tls(Box::new(monter(tcp, "127.0.0.1", port).await.unwrap()))
    }

    /// Ferme en écriture la socket qui porte le flux, sans passer par TLS :
    /// ce qui attendrait encore dans les tampons de TLS n'en sort pas, et le
    /// serveur voit la fin du flux au lieu de l'attendre.
    async fn fermer_la_socket(flux: &mut MaybeTls) {
        use tokio::io::AsyncWriteExt as _;
        let tcp = match flux {
            MaybeTls::Clair(tcp) => tcp,
            MaybeTls::Tls(tls) => tls.get_mut().0,
        };
        // Déjà fermée quand TLS vient de le faire : sans conséquence.
        let _ = tcp.shutdown().await;
    }

    /// Fermer le flux chiffré prévient le serveur que la session finit là
    /// (`close_notify`). Sans cet avis, le serveur ne distingue pas une fin
    /// d'une coupure faite par quelqu'un placé sur le réseau, et rustls la
    /// lui rend comme une erreur.
    #[test]
    fn la_fermeture_du_flux_tls_previent_le_serveur() {
        use tokio::io::AsyncWriteExt as _;
        let _bac = crate::empreintes::BacAvashHome::poser("vnc-fermeture");
        runtime().block_on(async {
            let ecoute = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = ecoute.local_addr().unwrap().port();
            let config = serveur_tls();
            let serveur = tokio::spawn(async move {
                let (tcp, _) = ecoute.accept().await.unwrap();
                let mut flux = tokio_rustls::TlsAcceptor::from(config)
                    .accept(tcp)
                    .await
                    .unwrap();
                let mut recu = Vec::new();
                flux.read_to_end(&mut recu).await.map(|_| recu)
            });
            let mut flux = flux_tls(port).await;
            flux.write_all(b"au revoir").await.unwrap();
            flux.shutdown().await.unwrap();
            fermer_la_socket(&mut flux).await;
            let recu = serveur
                .await
                .unwrap()
                .expect("le serveur voit une fin de session, pas une coupure");
            assert_eq!(recu, b"au revoir");
        });
    }

    /// Vider le flux chiffré pousse vers la socket ce que TLS gardait en
    /// tampon. Quand la socket est pleine, une écriture « aboutie » peut
    /// n'être encore que chez TLS : sans vidage, le serveur ne la verrait
    /// jamais et le client VNC attendrait sans fin la réponse à une requête
    /// qui n'est pas partie.
    #[test]
    fn le_vidage_du_flux_tls_pousse_ce_que_tls_gardait_en_tampon() {
        use tokio::io::AsyncWriteExt as _;
        let _bac = crate::empreintes::BacAvashHome::poser("vnc-vidage");
        runtime().block_on(async {
            let ecoute = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = ecoute.local_addr().unwrap().port();
            let config = serveur_tls();
            let (dire_le_total, total_dit) = tokio::sync::oneshot::channel::<usize>();
            let serveur = tokio::spawn(async move {
                let (tcp, _) = ecoute.accept().await.unwrap();
                let mut flux = tokio_rustls::TlsAcceptor::from(config)
                    .accept(tcp)
                    .await
                    .unwrap();
                // Rien n'est lu tant que le client n'a pas rempli la socket.
                let total = total_dit.await.unwrap();
                let mut recu = vec![0u8; total];
                flux.read_exact(&mut recu).await.map(|_| recu)
            });
            let mut flux = flux_tls(port).await;
            // Écrire tant que l'écriture aboutit sur-le-champ : la socket se
            // remplit, puis le tampon de TLS ; la première écriture qui
            // devrait attendre arrête la boucle.
            let bloc = [0x5Au8; 16 * 1024];
            let mut total = 0usize;
            loop {
                let ecrit = std::future::poll_fn(|cx| {
                    Poll::Ready(Pin::new(&mut flux).poll_write(cx, &bloc))
                })
                .await;
                match ecrit {
                    Poll::Ready(n) => {
                        let n = n.unwrap();
                        assert!(n > 0, "une écriture aboutie n'a rien pris");
                        total += n;
                    }
                    Poll::Pending => break,
                }
                assert!(total < 64 << 20, "la socket ne se remplit jamais");
            }
            dire_le_total.send(total).unwrap();
            flux.flush().await.unwrap();
            fermer_la_socket(&mut flux).await;
            let recu = serveur
                .await
                .unwrap()
                .expect("tout ce qui a été écrit avant le vidage arrive au serveur");
            assert_eq!(recu.len(), total);
            assert!(recu.iter().all(|o| *o == 0x5A));
        });
    }

    /// Fermer le flux en clair ferme la socket en écriture : plus rien ne
    /// part derrière, et le serveur voit la fin de ce qui a été écrit.
    #[test]
    fn la_fermeture_du_flux_en_clair_ferme_la_socket_en_ecriture() {
        use tokio::io::AsyncWriteExt as _;
        runtime().block_on(async {
            let ecoute = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = ecoute.local_addr().unwrap().port();
            let client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let (mut cote_serveur, _) = ecoute.accept().await.unwrap();
            let mut flux = MaybeTls::Clair(client);
            flux.write_all(b"fin").await.unwrap();
            flux.flush().await.unwrap();
            flux.shutdown().await.unwrap();
            assert!(
                flux.write_all(b"encore").await.is_err(),
                "une écriture est partie après la fermeture"
            );
            let mut recu = Vec::new();
            cote_serveur.read_to_end(&mut recu).await.unwrap();
            assert_eq!(recu, b"fin");
        });
    }
}
