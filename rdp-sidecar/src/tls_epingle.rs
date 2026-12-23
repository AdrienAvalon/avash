//! Le TLS des bureaux distants (RDP et VeNCrypt), sous confiance au premier
//! contact.
//!
//! La CHAÎNE du certificat n'est jugée par aucune autorité : un serveur RDP ou
//! VNC présente presque toujours un certificat auto-signé, et la confiance
//! vient de l'épinglage de sa clé publique, fait par l'appelant après la
//! poignée de main (`empreintes`). Mais la SIGNATURE de la poignée de main est
//! vérifiée ici : elle seule prouve que le pair possède la clé privée du
//! certificat qu'il présente. Un certificat est public ; sans cette preuve, un
//! interposeur rejouerait celui d'un serveur déjà épinglé, l'épinglage dirait
//! « connu », et la session entière passerait par lui.

use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _};
use tokio_rustls::rustls;

/// La chaîne n'est pas jugée, la signature de la poignée de main l'est.
#[derive(Debug)]
struct VerifieSignatureSansChaine {
    algos: rustls::crypto::WebPkiSupportedAlgorithms,
}

impl VerifieSignatureSansChaine {
    fn nouveau() -> Self {
        Self {
            algos: rustls::crypto::aws_lc_rs::default_provider().signature_verification_algorithms,
        }
    }
}

impl rustls::client::danger::ServerCertVerifier for VerifieSignatureSansChaine {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        // La chaîne n'est pas jugée ici : c'est l'épinglage sur la clé publique
        // (juger_certificat, après la poignée de main) qui décide de la confiance.
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algos)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algos)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.algos.supported_schemes()
    }
}

/// La configuration TLS des bureaux distants : signature vérifiée, chaîne
/// laissée à l'épinglage, aucune reprise de session (chaque connexion refait
/// la preuve). Les secrets de session ne sont journalisés (`SSLKEYLOGFILE`)
/// que par un binaire de développement, pour `scripts/tracer-rdp.sh` : un
/// binaire publié (profil release) n'écrit jamais ces secrets, quoi que dise
/// son environnement.
fn configuration() -> rustls::ClientConfig {
    let mut config = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(VerifieSignatureSansChaine::nouveau()))
        .with_no_client_auth();
    config.resumption = rustls::client::Resumption::disabled();
    #[cfg(debug_assertions)]
    {
        config.key_log = Arc::new(rustls::KeyLogFile::new());
    }
    config
}

/// Monte TLS sur `flux` et rend le certificat du serveur, à épingler par
/// l'appelant AVANT tout envoi d'identifiants. `hote` ne sert qu'au SNI : la
/// confiance ne vient pas du nom.
pub(crate) async fn monter<S>(
    flux: S,
    hote: &str,
) -> std::io::Result<(tokio_rustls::client::TlsStream<S>, x509_cert::Certificate)>
where
    S: Unpin + AsyncRead + AsyncWrite,
{
    // Une adresse IP passe aussi ; un nom que rustls refuse (il ne sert qu'au
    // SNI) ne doit pas empêcher de joindre le serveur.
    let nom = rustls::pki_types::ServerName::try_from(hote.to_owned())
        .or_else(|_| rustls::pki_types::ServerName::try_from("bureau.invalid".to_owned()))
        .map_err(std::io::Error::other)?;
    let mut tls = tokio_rustls::TlsConnector::from(Arc::new(configuration()))
        .connect(nom, flux)
        .await?;
    tls.flush().await?;
    let der = tls
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|c| c.first())
        .ok_or_else(|| std::io::Error::other("le serveur n'a présenté aucun certificat"))?;
    let cert = {
        use x509_cert::der::Decode as _;
        x509_cert::Certificate::from_der(der).map_err(std::io::Error::other)?
    };
    Ok((tls, cert))
}

/// Ce qu'il faut dire quand la poignée de main échoue sur le certificat du
/// serveur, ou `None` pour toute autre cause (coupure, protocole, réseau).
///
/// Une signature fausse est le signe d'une interception : le message le dit,
/// au lieu d'un « BadSignature » que personne ne lirait. Une clé ou un
/// algorithme que la vérification ne connaît pas (RSA de moins de 2048 bits,
/// SHA-1) est refusé de même, faute de preuve.
#[must_use]
pub(crate) fn explication(e: &std::io::Error) -> Option<String> {
    let rustls::Error::InvalidCertificate(cause) = e.get_ref()?.downcast_ref::<rustls::Error>()?
    else {
        return None;
    };
    Some(match cause {
        rustls::CertificateError::BadSignature => {
            "Le serveur n'a pas prouvé qu'il possède la clé de son certificat : la \
             signature de la poignée de main TLS est fausse. Quelqu'un intercepte \
             peut-être la connexion. Rien n'a été envoyé, ni identifiant ni empreinte \
             mémorisée."
                .to_owned()
        }
        autre => format!(
            "La preuve que le serveur possède la clé de son certificat n'a pas pu être \
             vérifiée ({autre:?}) : clé trop courte ou algorithme de signature ancien. \
             Rien n'a été envoyé. Un certificat RDP en RSA 2048 bits ou plus, signé en \
             SHA-256, lève ce refus."
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt as _;
    use tokio::net::{TcpListener, TcpStream};

    /// Les deux explications se lisent d'un trait : elles s'affichent dans un
    /// bloc qui garde les blancs.
    #[test]
    fn une_explication_ne_porte_pas_de_blancs_en_trop() {
        for cause in [
            rustls::CertificateError::BadSignature,
            rustls::CertificateError::Expired,
        ] {
            let e = std::io::Error::other(rustls::Error::InvalidCertificate(cause));
            let texte = explication(&e).unwrap();
            assert!(!texte.contains("  "), "{texte}");
        }
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// Une identité auto-signée neuve : (certificat, clé privée).
    fn identite() -> (
        rustls::pki_types::CertificateDer<'static>,
        rustls::pki_types::PrivateKeyDer<'static>,
    ) {
        let cle = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        (
            cle.cert.der().clone(),
            rustls::pki_types::PrivateKeyDer::Pkcs8(cle.signing_key.serialize_der().into()),
        )
    }

    /// Accepte une connexion, tente la poignée de main côté serveur, puis
    /// tient le flux jusqu'à ce que le client raccroche.
    fn accueillir(
        ecoute: TcpListener,
        config: rustls::ServerConfig,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let (tcp, _) = ecoute.accept().await.unwrap();
            if let Ok(mut flux) = tokio_rustls::TlsAcceptor::from(Arc::new(config))
                .accept(tcp)
                .await
            {
                let _ = flux.read(&mut [0u8; 1]).await;
            }
        })
    }

    /// L'interposeur : il présente le certificat d'un serveur connu, qu'il a
    /// relevé sur le réseau, mais signe la poignée de main avec SA clé, n'ayant
    /// pas celle du serveur. Le montage doit échouer : l'appelant n'arrive
    /// jamais à l'épinglage, qui dirait « connu ».
    #[test]
    fn un_certificat_rejoue_sans_sa_cle_privee_est_refuse() {
        runtime().block_on(async {
            let (cert_du_serveur, _) = identite();
            let (_, cle_de_l_interposeur) = identite();
            // `with_single_cert` refuserait une clé étrangère au certificat :
            // l'interposeur, lui, ne s'embarrasse pas de cette cohérence.
            let signature =
                rustls::crypto::aws_lc_rs::sign::any_supported_type(&cle_de_l_interposeur)
                    .unwrap();
            let identite_forgee = rustls::sign::CertifiedKey::new(vec![cert_du_serveur], signature);
            let config = rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_cert_resolver(Arc::new(rustls::sign::SingleCertAndKey::from(
                    identite_forgee,
                )));
            let ecoute = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = ecoute.local_addr().unwrap().port();
            let serveur = accueillir(ecoute, config);
            let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let issue = monter(tcp, "127.0.0.1").await;
            let Err(refus) = issue else {
                panic!("un certificat présenté sans sa clé privée doit faire échouer la poignée de main");
            };
            let dit = explication(&refus).expect("le refus s'explique");
            assert!(dit.contains("intercepte"), "{dit}");
            assert!(dit.contains("Rien n'a été envoyé"), "{dit}");
            serveur.await.unwrap();
        });
    }

    /// Le serveur honnête, certificat auto-signé compris, est accepté, et le
    /// certificat rendu est bien le sien.
    #[test]
    fn un_serveur_qui_possede_sa_cle_est_accepte() {
        runtime().block_on(async {
            let (cert, cle) = identite();
            let config = rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(vec![cert.clone()], cle)
                .unwrap();
            let ecoute = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = ecoute.local_addr().unwrap().port();
            let serveur = accueillir(ecoute, config);
            let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let (flux, rendu) = monter(tcp, "127.0.0.1")
                .await
                .expect("un serveur qui signe avec sa clé est accepté");
            {
                use x509_cert::der::Encode as _;
                assert_eq!(rendu.to_der().unwrap(), cert.as_ref());
            }
            drop(flux);
            serveur.await.unwrap();
        });
    }

    /// Une coupure ou une erreur de réseau n'est pas une affaire de
    /// certificat : pas de faux soupçon d'interception.
    #[test]
    fn une_coupure_n_est_pas_expliquee_comme_une_interception() {
        let coupure = std::io::Error::new(std::io::ErrorKind::ConnectionReset, "connection reset");
        assert!(explication(&coupure).is_none());
        let protocole = std::io::Error::other(rustls::Error::DecryptError);
        assert!(explication(&protocole).is_none());
    }

    /// Certificat RSA-2048 auto-signé jetable (DER), produit par
    /// `scripts/certificats-de-test.sh`. Sert à prouver que le vérificateur rejette une signature qui ne
    /// correspond pas à sa clé publique.
    const CERT_TEST_DER: &[u8] = include_bytes!("tls_epingle_cert_test.der");

    /// L'épinglage porte sur la clé publique : sans vérification de la
    /// signature de `CertificateVerify`, un interposeur rejouerait le
    /// certificat public d'un serveur connu. Une signature bidon sur le
    /// certificat de test DOIT être rejetée.
    #[test]
    fn une_signature_de_poignee_de_main_invalide_est_rejetee() {
        use rustls::client::danger::ServerCertVerifier as _;
        use rustls::internal::msgs::codec::{Codec as _, Reader};
        let verif = VerifieSignatureSansChaine::nouveau();
        let cert = rustls::pki_types::CertificateDer::from(CERT_TEST_DER);
        // Signature RSA-PSS-SHA256 de 256 octets nuls : structurellement
        // plausible, cryptographiquement fausse pour ce certificat. Construite
        // par sa forme filaire (schéma u16 = 0x0804, longueur u16 = 256, puis
        // la signature), le constructeur direct étant privé à rustls.
        let mut filaire = vec![0x08u8, 0x04, 0x01, 0x00];
        filaire.extend(std::iter::repeat_n(0u8, 256));
        let bidon =
            rustls::DigitallySignedStruct::read(&mut Reader::init(&filaire)).expect("DSS filaire");
        assert!(
            verif
                .verify_tls13_signature(b"transcript", &cert, &bidon)
                .is_err(),
            "une signature TLS 1.3 invalide doit être refusée"
        );
        assert!(
            verif
                .verify_tls12_signature(b"transcript", &cert, &bidon)
                .is_err(),
            "une signature TLS 1.2 invalide doit être refusée"
        );
        // Et le vérificateur annonce bien des schémas (sinon rustls n'appelle
        // jamais verify_tls*_signature, et la vérification serait morte).
        assert!(!verif.supported_verify_schemes().is_empty());
    }
}
