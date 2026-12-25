//! Cadencement des trames vers l'interface, et suspension de l'affichage chez
//! le serveur quand personne ne regarde le bureau.
//!
//! Tout ici est pur (l'instant est passé en argument) : la boucle demande « que
//! faut-il émettre ? » et « que faut-il dire au serveur ? », et les tests
//! pilotent la machine sans réseau ni horloge.

use crate::trames::{ajouter_rect, nouvelle_taille};
use ironrdp::connector::connection_activation::DisplayUpdateSupport;
use ironrdp::pdu::geometry::InclusiveRectangle;
use ironrdp::pdu::rdp::headers::ShareDataPdu;
use ironrdp::pdu::rdp::refresh_rectangle::RefreshRectanglePdu;
use ironrdp::pdu::rdp::suppress_output::SuppressOutputPdu;
use ironrdp::session::image::DecodedImage;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Filet anti-gel : sans envoi ni ACK de rendu pendant ce délai, voie pleine, une
/// trame de plus est permise plutôt que de figer l'affichage. Il double à chaque
/// recours tant que la page n'a pas rattrapé son retard : une page lente, qui
/// accusera tout, n'est pas inondée.
pub(crate) const ACK_TIMEOUT: Duration = Duration::from_millis(250);

/// Trames parties sans accusé, au plus.
///
/// Une grande image passe par trois processus à la suite (celui-ci, le réseau de
/// la webview, puis la page) : avec une seule en vol, deux attendent toujours
/// le troisième. Deux leur donnent du travail à tous ; davantage ne ferait
/// qu'ajouter du retard entre un geste et son effet.
pub(crate) const EN_VOL_MAX: usize = 2;

/// Combien de temps l'onglet doit rester masqué avant qu'on suspende le
/// serveur : un passage d'onglet au clavier ne doit pas coûter deux PDU et une
/// image complète. Une seconde, comme le conseille `display_suppressed_handle`
/// dans ironrdp-server.
pub(crate) const ANTI_REBOND: Duration = Duration::from_secs(1);

/// Ce qu'il faut dire au serveur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ordre {
    /// Plus personne ne regarde : Suppress Output, mises à jour coupées.
    Suspendre,
    /// Le bureau est de nouveau vu : Suppress Output qui les rétablit, puis
    /// Refresh Rect si le serveur le permet, pour qu'il renvoie l'écran à jour
    /// plutôt que de laisser l'image d'avant la pause.
    Reprendre,
}

/// L'état du cadencement d'une session.
///
/// Au plus deux trames « en vol » (`EN_VOL_MAX`). Les mises à jour qui arrivent
/// pendant leur rendu sont fusionnées (union des rectangles) ; à l'ACK, on envoie
/// l'état le plus récent. Rapide : chaque trame part aussitôt ; lent : on
/// fusionne, jamais de file qui s'accumule.
pub(crate) struct Cadence {
    /// La zone sale, en attente d'envoi.
    dirty: Vec<InclusiveRectangle>,
    /// L'heure d'envoi des trames dont l'accusé n'est pas revenu, la plus
    /// ancienne devant.
    en_vol: VecDeque<Instant>,
    /// Trames parties vers la page depuis l'ouverture du WebSocket. L'accusé dit
    /// combien elle en a peint : ce qui reste en vol se déduit, sans dériver.
    envoyees: u32,
    /// Trames permises par le filet au-delà de `EN_VOL_MAX`.
    accordees: usize,
    filet: Duration,
    /// Dernier envoi ou dernier accusé.
    dernier_signe: Instant,
    /// Onglet masqué (message `[11, 1]`) : le canvas n'est pas à l'écran, on
    /// accumule la zone sale sans rien émettre.
    en_pause: bool,
    /// Depuis quand la pause dure, pour l'anti-rebond.
    pause_depuis: Option<Instant>,
    /// Le Suppress Output de suspension est parti, et pas encore son contraire.
    suspendu: bool,
    /// Ce que le serveur a annoncé dans son ensemble général de capacités.
    affichage: DisplayUpdateSupport,
}

impl Cadence {
    /// Une session neuve. `en_pause` vient du tour précédent quand il y en a
    /// un (redirection, reprise avec le canal graphique) : un onglet quitté
    /// avant la reprise doit rester en pause après elle. `envoyees` en vient
    /// aussi : la page continue son compte sur le même WebSocket.
    pub(crate) fn nouvelle(
        affichage: DisplayUpdateSupport,
        en_pause: bool,
        envoyees: u32,
        maintenant: Instant,
    ) -> Self {
        Self {
            dirty: Vec::new(),
            en_vol: VecDeque::with_capacity(EN_VOL_MAX + 1),
            envoyees,
            accordees: 0,
            filet: ACK_TIMEOUT,
            dernier_signe: maintenant,
            en_pause,
            pause_depuis: en_pause.then_some(maintenant),
            suspendu: false,
            affichage,
        }
    }

    /// Une mise à jour décodée : sa zone rejoint celle à envoyer.
    pub(crate) fn ajouter(&mut self, r: &InclusiveRectangle) {
        ajouter_rect(&mut self.dirty, r);
    }

    /// La zone à émettre maintenant, s'il y en a une et que la voie est libre.
    /// Rendre une zone vaut envoi : la trame est désormais en vol.
    pub(crate) fn a_emettre(&mut self, maintenant: Instant) -> Option<Vec<InclusiveRectangle>> {
        if self.voie_pleine() || self.en_pause || self.dirty.is_empty() {
            return None;
        }
        self.noter_envoi(maintenant);
        Some(std::mem::take(&mut self.dirty))
    }

    fn voie_pleine(&self) -> bool {
        self.en_vol.len() >= EN_VOL_MAX + self.accordees
    }

    fn noter_envoi(&mut self, maintenant: Instant) {
        self.en_vol.push_back(maintenant);
        self.envoyees = self.envoyees.wrapping_add(1);
        self.dernier_signe = maintenant;
    }

    /// L'accusé de rendu de la page : `peintes` images depuis l'ouverture du
    /// WebSocket, ou une de plus sans ce compte. Rend le temps écoulé depuis
    /// l'envoi de la dernière d'entre elles, en millisecondes (latence de bout en
    /// bout, attente derrière la trame précédente comprise), ou `None` si
    /// l'accusé n'apprend rien : une trame d'avant la reprise, par exemple.
    pub(crate) fn accuse(&mut self, peintes: Option<u32>, maintenant: Instant) -> Option<f32> {
        let en_vol = u32::try_from(self.en_vol.len()).unwrap_or(u32::MAX);
        let deja = self.envoyees.wrapping_sub(en_vol);
        let neuves = peintes.map_or(1, |p| p.wrapping_sub(deja));
        if neuves == 0 || neuves > en_vol {
            return None;
        }
        let neuves = usize::try_from(neuves).ok()?;
        let envoi = self.en_vol.drain(..neuves).next_back()?;
        self.dernier_signe = maintenant;
        self.accordees = self.accordees.saturating_sub(neuves);
        if self.en_vol.len() < EN_VOL_MAX {
            self.accordees = 0;
            self.filet = ACK_TIMEOUT;
        }
        Some(maintenant.saturating_duration_since(envoi).as_secs_f32() * 1000.0)
    }

    /// `trames::nouvelle_taille`. Les trames parties à l'ancienne restent en vol :
    /// la page les peint et les accuse comme les autres.
    pub(crate) fn nouvelle_taille(
        &mut self,
        image: &mut DecodedImage,
        largeur: u16,
        hauteur: u16,
    ) -> bool {
        nouvelle_taille(image, &mut self.dirty, largeur, hauteur)
    }

    /// `[11]` : l'onglet passe à l'arrière-plan (`true`) ou revient.
    pub(crate) fn pause(&mut self, pause: bool, maintenant: Instant) -> Option<Ordre> {
        if pause {
            if !self.en_pause {
                self.pause_depuis = Some(maintenant);
            }
            self.en_pause = true;
            return None;
        }
        self.lever_pause()
    }

    /// `[9]` : l'onglet a été réaffiché et son canvas peut être vide. L'image
    /// entière part hors cadencement ; la zone sale qu'elle couvre est oubliée.
    /// Un REFRESH ne s'obtient qu'en revenant au premier plan : il lève la
    /// pause, si bien que le flux ne peut pas rester gelé si l'interface
    /// oubliait de la lever explicitement.
    pub(crate) fn rafraichir(&mut self, maintenant: Instant) -> Option<Ordre> {
        self.dirty.clear();
        self.noter_envoi(maintenant);
        self.lever_pause()
    }

    fn lever_pause(&mut self) -> Option<Ordre> {
        self.en_pause = false;
        self.pause_depuis = None;
        // Seul un serveur réellement suspendu reçoit l'ordre contraire : un
        // Suppress Output inattendu n'a pas à partir chez un serveur qui ne
        // l'a jamais annoncé.
        std::mem::take(&mut self.suspendu).then_some(Ordre::Reprendre)
    }

    /// Le tic de 100 ms de la boucle. Permet une trame de plus si la page se tait,
    /// et suspend le serveur quand l'onglet est masqué depuis assez longtemps.
    ///
    /// `dessine` : une première image a été reçue. Suspendre avant risque une
    /// surface jamais initialisée (voir `display_suppressed_handle` dans
    /// ironrdp-server), et `ATTENTE_EGFX` prendrait le bureau pour un serveur muet.
    pub(crate) fn tic(&mut self, maintenant: Instant, dessine: bool) -> Option<Ordre> {
        if self.voie_pleine()
            && !self.en_pause
            && !self.dirty.is_empty()
            && maintenant.saturating_duration_since(self.dernier_signe) > self.filet
        {
            self.accordees += 1;
            self.filet = self.filet.saturating_mul(2);
            self.dernier_signe = maintenant;
        }
        let assez_longtemps = self
            .pause_depuis
            .is_some_and(|d| maintenant.saturating_duration_since(d) >= ANTI_REBOND);
        if self.en_pause
            && assez_longtemps
            && dessine
            && !self.suspendu
            && self.affichage.suppress_output
        {
            self.suspendu = true;
            return Some(Ordre::Suspendre);
        }
        None
    }

    /// Le serveur a déroulé une désactivation et une réactivation (changement
    /// de résolution) et y a pu annoncer un autre ensemble de capacités. Un
    /// serveur suspendu est suspendu de nouveau : rien ne dit qu'il a gardé
    /// l'état d'avant la réactivation, et le PDU est sans effet s'il l'a gardé.
    /// Un serveur qui ne l'annonce plus ne le reçoit plus.
    pub(crate) fn reactivation(&mut self, affichage: DisplayUpdateSupport) -> Option<Ordre> {
        self.affichage = affichage;
        if !affichage.suppress_output {
            self.suspendu = false;
            return None;
        }
        self.suspendu.then_some(Ordre::Suspendre)
    }
}

/// Les PDU qui portent un ordre au serveur, pour un bureau de cette taille.
pub(crate) fn pdus_de(
    ordre: Ordre,
    largeur: u16,
    hauteur: u16,
    affichage: DisplayUpdateSupport,
) -> Vec<ShareDataPdu> {
    let bureau = InclusiveRectangle {
        left: 0,
        top: 0,
        right: largeur.saturating_sub(1),
        bottom: hauteur.saturating_sub(1),
    };
    match ordre {
        Ordre::Suspendre => vec![ShareDataPdu::SuppressOutput(SuppressOutputPdu {
            desktop_rect: None,
        })],
        Ordre::Reprendre => {
            let mut v = vec![ShareDataPdu::SuppressOutput(SuppressOutputPdu {
                desktop_rect: Some(bureau.clone()),
            })];
            if affichage.refresh_rect {
                v.push(ShareDataPdu::RefreshRectangle(RefreshRectanglePdu {
                    areas_to_refresh: vec![bureau],
                }));
            }
            v
        }
    }
}

#[cfg(test)]
mod tests {
    //! Pause d'un bureau masqué : retenir l'envoi à la page ne suffit pas, le
    //! serveur doit cesser d'envoyer, sinon le processus continue de décoder.
    use super::*;
    use ironrdp::graphics::image_processing::PixelFormat;

    const TOUT: DisplayUpdateSupport = DisplayUpdateSupport {
        suppress_output: true,
        refresh_rect: true,
    };
    const RIEN: DisplayUpdateSupport = DisplayUpdateSupport {
        suppress_output: false,
        refresh_rect: false,
    };

    fn rect(l: u16, t: u16, r: u16, b: u16) -> InclusiveRectangle {
        InclusiveRectangle {
            left: l,
            top: t,
            right: r,
            bottom: b,
        }
    }

    fn apres(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    #[test]
    fn en_pause_aucune_trame_ne_part_et_la_zone_sale_s_accumule() {
        let t0 = Instant::now();
        let mut c = Cadence::nouvelle(TOUT, false, 0, t0);
        assert_eq!(c.pause(true, t0), None);
        c.ajouter(&rect(0, 0, 9, 9));
        c.ajouter(&rect(100, 100, 109, 109));
        assert!(c.a_emettre(t0).is_none(), "aucune trame en pause");
        assert_eq!(c.dirty.len(), 2, "les deux zones attendent la reprise");
    }

    #[test]
    fn a_la_reprise_une_seule_trame_couvre_les_zones_accumulees() {
        let t0 = Instant::now();
        let mut c = Cadence::nouvelle(TOUT, true, 0, t0);
        c.ajouter(&rect(0, 0, 9, 9));
        c.ajouter(&rect(5, 5, 19, 19));
        c.pause(false, t0);
        let zones = c.a_emettre(t0).expect("la reprise émet");
        assert!(!zones.is_empty());
        assert!(c.a_emettre(t0).is_none(), "plus rien à émettre");
    }

    /// Deux trames en vol bloquent la troisième : ce qui arrive ensuite se fusionne
    /// et part au premier accusé.
    #[test]
    fn deux_trames_en_vol_bloquent_la_troisieme_jusqu_a_un_accuse() {
        let t0 = Instant::now();
        let mut c = Cadence::nouvelle(TOUT, false, 0, t0);
        c.ajouter(&rect(0, 0, 9, 9));
        assert!(c.a_emettre(t0).is_some());
        c.ajouter(&rect(20, 20, 29, 29));
        assert!(c.a_emettre(apres(t0, 10)).is_some(), "une seconde part");
        c.ajouter(&rect(40, 40, 49, 49));
        c.ajouter(&rect(140, 140, 149, 149));
        assert!(c.a_emettre(apres(t0, 20)).is_none(), "voie occupée");
        assert_eq!(c.accuse(Some(1), apres(t0, 40)), Some(40.0));
        let zones = c.a_emettre(apres(t0, 41)).expect("l'accusé libère la voie");
        assert_eq!(zones.len(), 2, "tout ce qui attendait part ensemble");
        assert_eq!(c.accuse(Some(2), apres(t0, 60)), Some(50.0));
    }

    /// Le compte de la page fait foi : un accusé perdu est rattrapé par le suivant,
    /// un accusé d'avant la reprise, répété ou impossible n'ouvre rien.
    #[test]
    fn seul_un_accuse_qui_apprend_quelque_chose_libere_la_voie() {
        let t0 = Instant::now();
        // Trois trames d'un tour précédent, que la page n'a pas toutes peintes.
        let mut c = Cadence::nouvelle(TOUT, false, 3, t0);
        for ms in [0, 10] {
            c.ajouter(&rect(0, 0, 9, 9));
            assert!(c.a_emettre(apres(t0, ms)).is_some());
        }
        for peintes in [0, 2, 3, 6, u32::MAX] {
            assert_eq!(c.accuse(Some(peintes), apres(t0, 20)), None, "{peintes}");
        }
        assert_eq!(c.en_vol.len(), 2);
        assert_eq!(c.accuse(Some(5), apres(t0, 30)), Some(20.0), "les deux");
        assert!(c.en_vol.is_empty());
        assert_eq!(c.accuse(None, apres(t0, 30)), None, "rien en vol");
    }

    #[test]
    fn le_compte_des_trames_passe_le_tour_du_u32() {
        let t0 = Instant::now();
        let mut c = Cadence::nouvelle(TOUT, false, u32::MAX, t0);
        for _ in 0..2 {
            c.ajouter(&rect(0, 0, 9, 9));
            assert!(c.a_emettre(t0).is_some());
        }
        assert_eq!(c.accuse(Some(0), apres(t0, 5)), Some(5.0));
        assert_eq!(c.accuse(None, apres(t0, 6)), Some(6.0), "sans compte : une");
        assert!(c.en_vol.is_empty());
    }

    /// Joue `duree` ms d'un écran sali en continu devant une page qui peint une
    /// image en `peinture` ms (ou jamais), une à la fois. `incident` agit à chaque
    /// tour. Rend les images envoyées, et la plus longue file vue par la page.
    fn jouer(
        duree: u64,
        peinture: Option<u64>,
        mut incident: impl FnMut(u64, &mut Cadence) -> bool,
    ) -> (u32, usize) {
        let t0 = Instant::now();
        let mut c = Cadence::nouvelle(TOUT, false, 0, t0);
        let (mut file, mut peintes, mut libre_a, mut pire) = (0usize, 0u32, 0u64, 0usize);
        for ms in 0..duree {
            let maintenant = apres(t0, ms);
            if file > 0 && ms >= libre_a {
                if let Some(p) = peinture {
                    if libre_a > 0 {
                        file -= 1;
                        peintes += 1;
                        c.accuse(Some(peintes), maintenant);
                    }
                    libre_a = if file > 0 { ms + p } else { 0 };
                }
            }
            if incident(ms, &mut c) {
                file += 1;
            }
            if ms % 16 == 0 {
                c.ajouter(&rect(0, 0, 9, 9));
            }
            if ms % 100 == 0 {
                c.tic(maintenant, true);
            }
            if c.a_emettre(maintenant).is_some() {
                file += 1;
            }
            if file > 0 && libre_a == 0 {
                libre_a = ms + peinture.unwrap_or(0);
            }
            pire = pire.max(file);
        }
        (c.envoyees, pire)
    }

    /// Ni un changement de taille ni un rafraîchissement complet n'ajoute une image
    /// à demeure dans la file de la page.
    #[test]
    fn la_file_de_la_page_reste_bornee_apres_tailles_et_rafraichissements() {
        let mut image = DecodedImage::new(PixelFormat::RgbA32, 8, 8);
        let mut taille = 8;
        let (_, pire) = jouer(10_000, Some(50), |ms, c| {
            if ms % 1000 == 520 {
                taille = 24 - taille;
                assert!(c.nouvelle_taille(&mut image, taille, taille));
            }
            false
        });
        assert_eq!(pire, 2, "changements de taille");

        let t0 = Instant::now();
        let (_, pire) = jouer(10_000, Some(50), |ms, c| {
            let rafraichi = ms % 1000 == 520;
            if rafraichi {
                c.rafraichir(apres(t0, ms));
            }
            rafraichi
        });
        assert_eq!(pire, 3, "l'image entière, une seule en plus");
    }

    #[test]
    fn une_page_lente_n_est_pas_inondee() {
        for peinture in [300, 500, 1500] {
            let (_, pire) = jouer(60_000, Some(peinture), |_, _| false);
            assert!(pire <= 4, "{peinture} ms par image : {pire} en file");
        }
    }

    /// Une page qui n'accuse rien reçoit encore des images, de plus en plus
    /// espacées.
    #[test]
    fn une_page_muette_ne_gele_pas_et_ne_se_remplit_pas() {
        let (envoyees, _) = jouer(60_000, None, |_, _| false);
        assert!(
            (5..=12).contains(&envoyees),
            "{envoyees} images en une minute"
        );
    }

    #[test]
    fn un_refresh_leve_la_pause_meme_sans_message_de_reprise() {
        let t0 = Instant::now();
        let mut c = Cadence::nouvelle(TOUT, false, 0, t0);
        c.pause(true, t0);
        c.ajouter(&rect(0, 0, 9, 9));
        c.rafraichir(apres(t0, 10));
        assert!(!c.en_pause);
        assert!(c.dirty.is_empty(), "l'image entière couvre la zone sale");
        assert_eq!(c.en_vol.len(), 1, "l'image entière est en vol");
    }

    /// `[11, 1]`, puis l'anti-rebond écoulé, produit
    /// exactement une suspension, et la reprise exactement une reprise.
    #[test]
    fn un_bureau_masque_suspend_le_serveur_une_seule_fois_apres_l_anti_rebond() {
        let t0 = Instant::now();
        let mut c = Cadence::nouvelle(TOUT, false, 0, t0);
        c.pause(true, t0);
        assert_eq!(c.tic(apres(t0, 500), true), None, "trop tôt : anti-rebond");
        assert_eq!(c.tic(apres(t0, 1000), true), Some(Ordre::Suspendre));
        assert_eq!(c.tic(apres(t0, 1100), true), None, "une seule fois");
        assert_eq!(c.tic(apres(t0, 5000), true), None);
        assert_eq!(c.pause(false, apres(t0, 6000)), Some(Ordre::Reprendre));
        assert_eq!(c.pause(false, apres(t0, 6100)), None, "reprise unique");
    }

    #[test]
    fn un_passage_bref_sur_un_autre_onglet_ne_suspend_rien() {
        let t0 = Instant::now();
        let mut c = Cadence::nouvelle(TOUT, false, 0, t0);
        c.pause(true, t0);
        c.tic(apres(t0, 300), true);
        assert_eq!(c.pause(false, apres(t0, 400)), None);
        // Une nouvelle pause repart de zéro : l'ancienne ne compte pas.
        c.pause(true, apres(t0, 900));
        assert_eq!(c.tic(apres(t0, 1500), true), None);
        assert_eq!(c.tic(apres(t0, 1900), true), Some(Ordre::Suspendre));
    }

    /// MS-RDPBCGR interdit le PDU à un serveur qui ne l'annonce pas : on s'en
    /// tient alors au seul envoi à la page retenu.
    #[test]
    fn un_serveur_qui_n_annonce_pas_la_capacite_n_est_jamais_suspendu() {
        let t0 = Instant::now();
        let mut c = Cadence::nouvelle(RIEN, false, 0, t0);
        c.pause(true, t0);
        assert_eq!(c.tic(apres(t0, 5000), true), None);
        assert_eq!(c.pause(false, apres(t0, 6000)), None);
    }

    #[test]
    fn rien_n_est_suspendu_avant_la_premiere_image() {
        let t0 = Instant::now();
        let mut c = Cadence::nouvelle(TOUT, true, 0, t0);
        assert_eq!(
            c.tic(apres(t0, 5000), false),
            None,
            "pas d'image : pas de suspension"
        );
        assert_eq!(c.tic(apres(t0, 5100), true), Some(Ordre::Suspendre));
    }

    #[test]
    fn un_refresh_reprend_un_serveur_suspendu() {
        let t0 = Instant::now();
        let mut c = Cadence::nouvelle(TOUT, true, 0, t0);
        assert_eq!(c.tic(apres(t0, 1000), true), Some(Ordre::Suspendre));
        assert_eq!(c.rafraichir(apres(t0, 2000)), Some(Ordre::Reprendre));
    }

    #[test]
    fn une_reactivation_resuspend_un_serveur_suspendu_et_oublie_celui_qui_ne_l_annonce_plus() {
        let t0 = Instant::now();
        let mut c = Cadence::nouvelle(TOUT, true, 0, t0);
        assert_eq!(c.reactivation(TOUT), None, "pas encore suspendu");
        assert_eq!(c.tic(apres(t0, 1000), true), Some(Ordre::Suspendre));
        assert_eq!(c.reactivation(TOUT), Some(Ordre::Suspendre));
        assert_eq!(c.reactivation(RIEN), None);
        assert_eq!(
            c.pause(false, apres(t0, 2000)),
            None,
            "plus rien à reprendre"
        );
    }

    #[test]
    fn les_pdus_disent_la_suspension_puis_la_reprise_et_le_rafraichissement() {
        let s = pdus_de(Ordre::Suspendre, 1920, 1080, TOUT);
        assert!(matches!(
            s.as_slice(),
            [ShareDataPdu::SuppressOutput(SuppressOutputPdu {
                desktop_rect: None
            })]
        ));
        let r = pdus_de(Ordre::Reprendre, 1920, 1080, TOUT);
        let plein = rect(0, 0, 1919, 1079);
        match r.as_slice() {
            [ShareDataPdu::SuppressOutput(SuppressOutputPdu {
                desktop_rect: Some(a),
            }), ShareDataPdu::RefreshRectangle(RefreshRectanglePdu { areas_to_refresh })] => {
                assert_eq!(a, &plein);
                assert_eq!(areas_to_refresh.as_slice(), [plein]);
            }
            autre => panic!("reprise inattendue : {autre:?}"),
        }
        // Sans Refresh Rect annoncé, la reprise seule.
        let sans = DisplayUpdateSupport {
            suppress_output: true,
            refresh_rect: false,
        };
        assert_eq!(pdus_de(Ordre::Reprendre, 1920, 1080, sans).len(), 1);
    }
}
