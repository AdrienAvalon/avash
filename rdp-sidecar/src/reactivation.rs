//! Ce que le serveur dessine pendant une réactivation, avant d'en avoir fini.
//!
//! Un changement de taille accepté se déroule en trois temps : Deactivate All,
//! échange des capacités, finalisation (Synchronize, Control, Font Map). La
//! bibliothèque n'y attend que ces PDU-là et tient tout autre pour une faute :
//! « unexpected server message », session fermée.
//!
//! xrdp, tant qu'il montre sa mire de connexion, n'attend pas : il redessine la
//! mire à la nouvelle taille dès son Demand Active, et ses Update PDU arrivent
//! au milieu de la finalisation (xrdp 0.9.21.1 : mise à jour d'image
//! `Update([1, 0, 4, 0, …])`). Une fois la session ouverte, le serveur X de
//! xrdp attend la fin de la séquence.
//!
//! Ces trames ne sont pas une faute, mstsc et FreeRDP les prennent. On les
//! met de côté et on les applique une fois l'image à sa nouvelle taille : les
//! jeter laisserait la mire blanche jusqu'au prochain dessin du serveur.

use ironrdp::pdu::rdp::headers::ShareDataPdu;
use ironrdp::pdu::Action;

/// Plafond de ce qu'une réactivation met de côté. Une mire de 8192×8192 en
/// 32 bits tient en 256 Mio non compressés, mais xrdp compresse et une
/// réactivation dure quelques dizaines de millisecondes : 32 Mio couvrent
/// largement un écran repeint, et un serveur qui ne finirait jamais sa
/// réactivation ne remplit pas la mémoire du poste.
const OCTETS_MAX: usize = 32 * 1024 * 1024;

/// Cette trame, reçue pendant une réactivation, est-elle du dessin (image ou
/// pointeur) plutôt qu'un PDU de la séquence ? Toute trame du chemin rapide en
/// est : la séquence ne parle que le chemin lent.
pub(crate) fn dessin_precoce(action: Action, trame: &[u8]) -> bool {
    if action == Action::FastPath {
        return true;
    }
    let Ok(ctx) = ironrdp::pdu::mcs::decode_send_data_indication(trame) else {
        return false;
    };
    // Un Demand Active n'est pas un Data PDU : le décodage échoue, la trame
    // va à la séquence.
    let Ok(ctx) = ironrdp::pdu::rdp::headers::decode_share_data(ctx) else {
        return false;
    };
    matches!(ctx.pdu, ShareDataPdu::Update(_) | ShareDataPdu::Pointer(_))
}

/// Cette trame vient-elle d'un autre canal que celui des entrées-sorties (son,
/// presse-papiers, lecteur partagé, canaux dynamiques) ? Un serveur n'a pas à
/// les taire pendant une réactivation, et la séquence, qui lit un en-tête Share
/// Control sans regarder le canal, fermerait la session dessus.
pub(crate) fn autre_canal(action: Action, trame: &[u8], entrees_sorties: u16) -> bool {
    action == Action::X224
        && ironrdp::pdu::mcs::decode_send_data_indication(trame)
            .is_ok_and(|ctx| ctx.channel_id != entrees_sorties)
}

/// Les trames mises de côté pendant une réactivation, dans l'ordre.
#[derive(Default)]
pub(crate) struct Differees {
    trames: Vec<(Action, Vec<u8>)>,
    octets: usize,
}

impl Differees {
    /// Garde une trame, ou refuse quand le plafond est atteint.
    pub(crate) fn garder(&mut self, action: Action, trame: &[u8]) -> anyhow::Result<()> {
        self.octets = self.octets.saturating_add(trame.len());
        anyhow::ensure!(
            self.octets <= OCTETS_MAX,
            "le serveur dessine sans finir sa réactivation (plus de {} Mio reçus)",
            OCTETS_MAX / (1024 * 1024)
        );
        self.trames.push((action, trame.to_vec()));
        Ok(())
    }

    /// Rend les trames gardées, dans l'ordre de leur arrivée.
    pub(crate) fn rendre(self) -> Vec<(Action, Vec<u8>)> {
        self.trames
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironrdp::core::encode_vec;
    use ironrdp::pdu::mcs::SendDataIndication;
    use ironrdp::pdu::x224::X224;
    use std::borrow::Cow;

    /// Types de Data PDU (MS-RDPBCGR 2.2.8.1.1.1.2, `pduType2`).
    const UPDATE: u8 = 2;
    const CONTROL: u8 = 20;
    const POINTER: u8 = 27;

    /// Un son ou un morceau de presse-papiers pendant un redimensionnement attend
    /// son tour ; ce que la séquence attend, sur son canal, lui revient.
    #[test]
    fn un_autre_canal_pendant_la_reactivation_attend_son_tour() {
        let son = encode_vec(&X224(SendDataIndication {
            initiator_id: 1002,
            channel_id: 1005,
            user_data: Cow::Owned(vec![4, 0, 0, 0, 3, 0, 0, 0, 7, 0, 0, 0]),
        }))
        .expect("indication MCS");
        assert!(!dessin_precoce(Action::X224, &son));
        assert!(autre_canal(Action::X224, &son, 1003));
        let controle = trame_serveur(CONTROL, &[4, 0, 0, 0, 0, 0, 0, 0]);
        assert!(!autre_canal(Action::X224, &controle, 1003));
        assert!(!autre_canal(Action::X224, &[3, 0, 0, 4], 1003));
    }

    /// Une trame du serveur sur le canal d'entrées-sorties : en-têtes Share
    /// Control et Share Data écrits à la main (la bibliothèque sait décoder un
    /// Update PDU, pas l'encoder), puis l'enveloppe MCS et X.224.
    fn trame_serveur(type2: u8, charge: &[u8]) -> Vec<u8> {
        let total = u16::try_from(18 + charge.len()).expect("trame de test courte");
        let mut d = Vec::new();
        d.extend_from_slice(&total.to_le_bytes()); // totalLength
        d.extend_from_slice(&0x0017u16.to_le_bytes()); // Data PDU, version 1
        d.extend_from_slice(&1002u16.to_le_bytes()); // pduSource
        d.extend_from_slice(&0x0001_03eau32.to_le_bytes()); // shareId
        d.extend_from_slice(&[0, 1]); // remplissage, streamId
        d.extend_from_slice(&(total - 14).to_le_bytes()); // uncompressedLength
        d.extend_from_slice(&[type2, 0]); // pduType2, pas de compression
        d.extend_from_slice(&0u16.to_le_bytes()); // compressedLength
        d.extend_from_slice(charge);
        encode_vec(&X224(SendDataIndication {
            initiator_id: 1002,
            channel_id: 1003,
            user_data: Cow::Owned(d),
        }))
        .expect("indication MCS")
    }

    /// Mire de xrdp 0.9.21.1 repeinte par un Update PDU en pleine
    /// finalisation (mise à jour d'image, quatre rectangles).
    #[test]
    fn l_image_que_xrdp_repeint_pendant_la_finalisation_est_du_dessin() {
        let mire = trame_serveur(UPDATE, &[1, 0, 4, 0, 136, 1, 86, 1]);
        assert!(dessin_precoce(Action::X224, &mire));
        let pointeur = trame_serveur(POINTER, &[1, 0, 0, 0]);
        assert!(dessin_precoce(Action::X224, &pointeur));
    }

    /// Les PDU que la séquence attend lui reviennent : les mettre de côté
    /// laisserait la réactivation attendre sans fin.
    #[test]
    fn un_pdu_de_la_sequence_n_est_pas_du_dessin() {
        // Control (Cooperate) : action 4, grantId 0, controlId 0.
        let controle = trame_serveur(CONTROL, &[4, 0, 0, 0, 0, 0, 0, 0]);
        assert!(
            ironrdp::pdu::rdp::headers::decode_share_data(
                ironrdp::pdu::mcs::decode_send_data_indication(&controle).expect("indication")
            )
            .is_ok(),
            "la trame de test doit se décoder, sinon le refus ne prouve rien"
        );
        assert!(!dessin_precoce(Action::X224, &controle));
        // Ni une trame qui ne se décode pas : à la séquence de dire sa faute.
        assert!(!dessin_precoce(Action::X224, &[3, 0, 0, 4]));
        assert!(!dessin_precoce(Action::X224, &[]));
    }

    #[test]
    fn toute_trame_du_chemin_rapide_est_du_dessin() {
        assert!(dessin_precoce(Action::FastPath, &[0, 5, 1, 2, 3]));
    }

    #[test]
    fn les_trames_gardees_reviennent_dans_l_ordre() {
        let mut d = Differees::default();
        d.garder(Action::X224, &[1]).expect("sous le plafond");
        d.garder(Action::FastPath, &[2, 2])
            .expect("sous le plafond");
        assert_eq!(
            d.rendre(),
            vec![(Action::X224, vec![1]), (Action::FastPath, vec![2, 2])]
        );
    }

    /// Un serveur qui dessine sans jamais finir ne remplit pas la mémoire.
    #[test]
    fn au_dela_du_plafond_la_reactivation_est_refusee() {
        let mut d = Differees::default();
        let bloc = vec![0u8; 1024 * 1024];
        for _ in 0..32 {
            d.garder(Action::X224, &bloc).expect("sous le plafond");
        }
        let refus = d
            .garder(Action::X224, &[0])
            .expect_err("au-delà du plafond");
        assert!(
            refus.to_string().contains("sans finir sa réactivation"),
            "{refus}"
        );
    }
}
