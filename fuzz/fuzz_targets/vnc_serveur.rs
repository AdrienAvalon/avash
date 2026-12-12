//! Un serveur VNC hostile, du premier octet à la dernière image : la version,
//! la liste des types de sécurité, le défi, l'initialisation (taille, format
//! de pixel, nom), puis des mises à jour (Raw, ZRLE, CopyRect, taille de
//! bureau, texte du presse-papiers). Tout cela est lu par le client `vnc-rs`
//! porté dans `rdp-sidecar/vendor/`, dont les bornes (`tampon`, rectangle dans
//! le cadre, résolution) sont nos ajouts : c'est ce qu'on veut voir tenir.
//!
//! Le serveur est scénarisé dans un tampon (`tokio::io::duplex`) : le client
//! écrit dans le vide et lit ce que le fuzzer a produit. Le côté serveur est
//! fermé aussitôt, ce qui termine les lectures « jusqu'à la fin du flux ».
//!
//! Le premier octet choisit le client, comme le processus RDP peut le monter :
//! `0` sans TLS (le client ne choisit jamais VeNCrypt), `1` avec un monteur
//! TLS « identité » (la négociation VeNCrypt, ses versions et ses sous-types
//! sont lus, le flux restant en clair dans le tampon), `2` le même en refusant
//! le clair (`refuser_clair`), `3` le même pour un serveur déjà épinglé
//! (`exiger_tls`). Le reste est le flux du serveur.
#![no_main]

use libfuzzer_sys::fuzz_target;
use std::sync::OnceLock;
use tokio::io::AsyncWriteExt as _;
use vnc::{PixelFormat, TlsUpgrader, VncConnector, VncEncoding, VncEvent};

/// « Passer sous TLS » sans rien changer au flux : la négociation VeNCrypt se
/// joue jusqu'au bout sans pair TLS (voir `tests_hostiles.rs` du client).
fn monteur_identite() -> TlsUpgrader<tokio::io::DuplexStream> {
    Box::new(|flux| {
        Box::pin(async move { Ok(flux) })
            as std::pin::Pin<
                Box<
                    dyn std::future::Future<Output = Result<tokio::io::DuplexStream, vnc::VncError>>
                        + Send
                        + Sync,
                >,
            >
    })
}

fn moteur() -> &'static tokio::runtime::Runtime {
    static M: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    M.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("moteur tokio")
    })
}

fuzz_target!(|data: &[u8]| {
    let Some((&choix, script)) = data.split_first() else {
        return;
    };
    let script = script.to_vec();
    moteur().block_on(async move {
        let (client, mut serveur) = tokio::io::duplex(1 << 20);
        // Le script tient dans le tampon (max_len de fuzz.sh) : l'écriture
        // n'attend personne, puis le serveur raccroche.
        let _ = serveur.write_all(&script).await;
        drop(serveur);
        let mut connecteur =
            VncConnector::new(client).set_auth_method(async { Ok("secret".to_owned()) });
        if choix % 4 != 0 {
            connecteur = connecteur.set_tls_upgrader(monteur_identite());
        }
        if choix % 4 == 2 {
            connecteur = connecteur.refuser_clair(true);
        }
        if choix % 4 == 3 {
            connecteur = connecteur.exiger_tls(Some("vnc:essai.invalid:5900".to_owned()));
        }
        let connexion = connecteur
            .add_encoding(VncEncoding::Zrle)
            .add_encoding(VncEncoding::CopyRect)
            .add_encoding(VncEncoding::Raw)
            .add_encoding(VncEncoding::DesktopSizePseudo)
            .set_pixel_format(PixelFormat::rgba())
            .build()
            .expect("un codage est déclaré");
        let delai = std::time::Duration::from_secs(2);
        let Ok(Ok(etat)) = tokio::time::timeout(delai, connexion.try_start()).await else {
            return;
        };
        let Ok(vnc) = etat.finish() else {
            return;
        };
        let Some(mut evenements) = vnc.take_events().await else {
            return;
        };
        // Tout ce que le serveur a envoyé, jusqu'à la fin du flux ou une
        // erreur ; une image acceptée a exactement ses pixels.
        let _ = tokio::time::timeout(delai, async {
            while let Some(e) = evenements.recv().await {
                match e {
                    VncEvent::RawImage(rect, pixels) => {
                        assert_eq!(
                            pixels.len(),
                            usize::from(rect.width) * usize::from(rect.height) * 4,
                            "image acceptée de la mauvaise taille"
                        );
                    }
                    VncEvent::Error(_) => break,
                    _ => {}
                }
            }
        })
        .await;
        let _ = vnc.close().await;
    });
});
