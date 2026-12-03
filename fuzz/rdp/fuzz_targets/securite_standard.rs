//! Sécurité RDP standard (MS-RDPBCGR §5.3, ticket #212) : ce que le processus
//! RDP lit d'un serveur qui n'est **pas authentifié** dans ce mode. Tout octet
//! ici vient donc de n'importe qui : le certificat et sa clé RSA (deux formes,
//! propriétaire et chaîne X.509), la réponse MCS qui les porte, puis chaque
//! PDU de la session, dont les longueurs, les drapeaux de l'en-tête de
//! sécurité et la signature sont lus avant tout déchiffrement.
//!
//! Le premier octet choisit le chemin, le reste est la charge :
//!
//! - 0 : le certificat du serveur (`lire_certificat`) ;
//! - 1 : la réponse MCS, reçue par un transcodeur neuf (jugement du
//!   chiffrement, certificat, épinglage) ;
//! - 2 : des PDU du serveur, reçus par une session déjà chiffrée ;
//! - 3 : des PDU du client, émis par cette même session.
//!
//! La session des modes 2 et 3 est montée sous des clés fixes (celles des
//! tests, aléas 00..1f et 80..9f) : une graine chiffrée sous ces clés passe la
//! vérification de signature, et la mutation atteint ce qu'il y a derrière.
//! Rien ne doit paniquer, et ce qui est rendu à IronRDP reste borné par ce
//! qui est entré.
#![no_main]

use avash_rdp::securite_standard::{deriver_cles, lire_certificat, longueur_pdu, Transcodeur};
use libfuzzer_sys::fuzz_target;

/// Canal d'entrée-sortie des graines (celui des tests du module).
const CANAL_ES: u16 = 1003;

fn aleas() -> ([u8; 32], [u8; 32]) {
    let mut client = [0u8; 32];
    let mut serveur = [0u8; 32];
    for i in 0..32u8 {
        client[usize::from(i)] = i;
        serveur[usize::from(i)] = 0x80 + i;
    }
    (client, serveur)
}

/// Joue une suite de PDU, découpée comme le fait `FluxStandard`, jusqu'au
/// premier refus (qui ferme la session, comme en vrai).
fn jouer(mut flux: &[u8], mut traiter: impl FnMut(&[u8], &mut Vec<u8>) -> bool) {
    let mut sortie = Vec::new();
    while let Ok(Some(longueur)) = longueur_pdu(flux) {
        if flux.len() < longueur {
            break;
        }
        let (pdu, reste) = flux.split_at(longueur);
        sortie.clear();
        if !traiter(pdu, &mut sortie) {
            break;
        }
        // Chiffrer ajoute au plus un PDU d'échange de clé (module de 4096
        // bits) et quelques octets d'en-tête ; déchiffrer n'ajoute rien.
        assert!(
            sortie.len() <= pdu.len() + 1024,
            "sortie démesurée : {} octets pour {} entrés",
            sortie.len(),
            pdu.len()
        );
        flux = reste;
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&mode, charge)) = data.split_first() else {
        return;
    };
    let (client, serveur) = aleas();
    match mode % 4 {
        0 => {
            if let Ok(cle) = lire_certificat(charge) {
                // Une clé acceptée tient dans les bornes annoncées, et le
                // chiffrement de l'aléa rend la taille du module plus huit.
                assert!((64..=512).contains(&cle.module.len()));
                assert_eq!(cle.chiffrer_alea(&client).len(), cle.module.len() + 8);
            }
        }
        1 => {
            let mut t = Transcodeur::nouveau(client, Box::new(|_| Ok(())));
            let mut sortie = Vec::new();
            if t.recevoir(charge, &mut sortie).is_ok() {
                assert_eq!(sortie, charge, "la réponse MCS passe intacte ou pas du tout");
            } else {
                assert!(sortie.is_empty());
            }
        }
        2 => {
            let mut t = Transcodeur::de_banc(&deriver_cles(&client, &serveur), CANAL_ES);
            jouer(charge, |pdu, sortie| t.recevoir(pdu, sortie).is_ok());
        }
        _ => {
            let mut t = Transcodeur::de_banc(&deriver_cles(&client, &serveur), CANAL_ES);
            jouer(charge, |pdu, sortie| t.emettre(pdu, sortie).is_ok());
        }
    }
});
