//! Santé des hôtes : un serveur est-il joignable, sans ouvrir de session ?
//!
//! Une connexion TCP jusqu'au port SSH ou RDP, bornée dans le temps, puis
//! refermée aussitôt : pas d'authentification, pas de bannière lue. C'est ce
//! que voit un `nc -z`, ni plus ni moins, mais depuis la liste. Un hôte
//! derrière un rebond ou un `ProxyCommand` n'est pas sondé : ce n'est pas lui
//! qu'on joindrait en direct.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// Ce qu'une sonde a vu.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "etat", rename_all = "lowercase")]
pub enum Sante {
    /// Le port a répondu, en autant de millisecondes.
    Joignable { latence_ms: u64 },
    /// Refus, délai dépassé, réseau absent : la raison en clair.
    Injoignable { raison: String },
    /// Le nom ne se résout pas.
    Inconnu { raison: String },
}

/// Délai par défaut : au-delà, un serveur qui ne répond pas n'est pas « lent »,
/// il est absent, et une liste de cinquante hôtes ne doit pas figer. Il borne
/// chaque phase (résolution du nom, puis connexion), soit un pire cas de deux
/// fois ce délai par hôte quand le DNS traîne sans jamais répondre.
pub const DELAI_DEFAUT: Duration = Duration::from_millis(1500);

/// Sonde `hote:port`. Le nom est résolu ici ; une adresse littérale passe
/// telle quelle.
pub async fn sonder(hote: &str, port: u16, delai: Duration) -> Sante {
    async fn resoudre(hote: &str, port: u16) -> std::io::Result<Vec<SocketAddr>> {
        Ok(tokio::net::lookup_host((hote, port)).await?.collect())
    }
    sonder_avec(resoudre(hote, port), delai).await
}

/// Cœur testable de `sonder` : la résolution du nom est injectée, ce qui permet
/// de simuler un résolveur qui n'aboutit jamais (`lookup_host` prend un `&str`
/// et n'est pas simulable en l'état).
///
/// La résolution est bornée par `delai` : `lookup_host` est un `getaddrinfo`
/// bloquant, et un résolveur injoignable (portail captif, tunnel coupé) le fait
/// attendre 20 s ou plus. Elle a son propre budget, distinct de celui du
/// `connect`, pour qu'un DNS lent ne fasse pas passer un hôte vivant pour
/// injoignable ; la latence affichée compte à partir du `connect`.
///
/// Le `timeout` n'annule pas le `getaddrinfo` sous-jacent : avec un DNS mort et
/// beaucoup d'hôtes, le pool bloquant de tokio peut se remplir.
async fn sonder_avec<R>(resolveur: R, delai: Duration) -> Sante
where
    R: std::future::Future<Output = std::io::Result<Vec<SocketAddr>>>,
{
    let adresses = match tokio::time::timeout(delai, resolveur).await {
        Err(_) => {
            return Sante::Inconnu {
                raison: "résolution du nom trop longue".into(),
            }
        }
        Ok(Err(e)) => {
            return Sante::Inconnu {
                raison: e.to_string(),
            }
        }
        Ok(Ok(a)) => a,
    };
    if adresses.is_empty() {
        return Sante::Inconnu {
            raison: "aucune adresse".into(),
        };
    }
    // Second chronomètre : la phase de connexion a son propre budget `delai` et
    // la latence se mesure à partir d'ici. Les adresses (au plus
    // `ADRESSES_MAX`) sont essayées de front et la première qui répond gagne :
    // essayées l'une après l'autre, une première adresse muette (IPv6 filtrée
    // sans réponse) prendrait tout le délai, et un hôte joignable en IPv4
    // serait dit injoignable.
    let depart = Instant::now();
    let mut essais = tokio::task::JoinSet::new();
    for adresse in adresses.into_iter().take(ADRESSES_MAX) {
        essais.spawn(async move { tokio::net::TcpStream::connect(adresse).await.map(drop) });
    }
    let mut derniere = String::from("délai dépassé");
    let echeance = tokio::time::Instant::now() + delai;
    loop {
        match tokio::time::timeout_at(echeance, essais.join_next()).await {
            Ok(Some(Ok(Ok(())))) => {
                return Sante::Joignable {
                    latence_ms: u64::try_from(depart.elapsed().as_millis()).unwrap_or(u64::MAX),
                }
            }
            Ok(Some(Ok(Err(e)))) => derniere = e.to_string(),
            Ok(Some(Err(e))) => derniere = e.to_string(),
            Ok(None) => break,
            Err(_) => {
                "délai dépassé".clone_into(&mut derniere);
                break;
            }
        }
    }
    // Les essais encore en vol sont abandonnés à la chute du `JoinSet`.
    Sante::Injoignable { raison: derniere }
}

/// Nombre d'adresses d'un même nom essayées de front.
const ADRESSES_MAX: usize = 8;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn un_port_qui_ecoute_est_joignable_avec_sa_latence() {
        let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = ecoute.local_addr().unwrap().port();
        let s = sonder("127.0.0.1", port, DELAI_DEFAUT).await;
        assert!(
            matches!(s, Sante::Joignable { latence_ms } if latence_ms < 1000),
            "{s:?}"
        );
    }

    #[tokio::test]
    async fn un_port_ferme_est_injoignable_avec_la_raison() {
        // Un port réservé mais qui n'écoute pas : le système refuse la
        // connexion et aucun test voisin ne peut le reprendre (un port libéré
        // juste avant la sonde pourrait l'être, sous macOS).
        let reserve = tokio::net::TcpSocket::new_v4().unwrap();
        reserve.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let port = reserve.local_addr().unwrap().port();
        let s = sonder("127.0.0.1", port, DELAI_DEFAUT).await;
        drop(reserve);
        assert!(
            matches!(&s, Sante::Injoignable { raison } if !raison.is_empty()),
            "{s:?}"
        );
    }

    #[tokio::test]
    async fn un_nom_inconnu_est_dit_inconnu() {
        let s = sonder("hote-qui-n-existe-pas.invalid", 22, DELAI_DEFAUT).await;
        assert!(matches!(s, Sante::Inconnu { .. }), "{s:?}");
    }

    /// Une adresse non routable ne doit pas figer : le délai borne la sonde.
    #[tokio::test]
    async fn le_delai_borne_une_adresse_muette() {
        let depart = Instant::now();
        let s = sonder("192.0.2.1", 22, Duration::from_millis(300)).await;
        assert!(!matches!(s, Sante::Joignable { .. }), "{s:?}");
        assert!(
            depart.elapsed() < Duration::from_secs(3),
            "{:?}",
            depart.elapsed()
        );
    }

    /// Un résolveur qui n'aboutit jamais rend `Inconnu` dans le budget imparti,
    /// au lieu de figer la liste.
    #[tokio::test]
    async fn une_resolution_qui_ne_repond_pas_est_bornee() {
        let delai = Duration::from_millis(200);
        let depart = Instant::now();
        let s = sonder_avec(
            std::future::pending::<std::io::Result<Vec<SocketAddr>>>(),
            delai,
        )
        .await;
        assert!(matches!(s, Sante::Inconnu { .. }), "{s:?}");
        assert!(depart.elapsed() < 2 * delai, "{:?}", depart.elapsed());
    }

    /// Résolution et connexion ont chacune leur budget : une résolution qui
    /// prend presque tout le délai, puis un port qui écoute, rend `Joignable`.
    #[tokio::test]
    async fn une_resolution_lente_puis_un_hote_qui_ecoute_reste_joignable() {
        let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let adresse = ecoute.local_addr().unwrap();
        let delai = Duration::from_millis(200);
        let resolveur = async move {
            // La résolution consomme presque tout le délai : avec un
            // chronomètre unique, il ne resterait rien pour le `connect`.
            tokio::time::sleep(Duration::from_millis(190)).await;
            Ok(vec![adresse])
        };
        let s = sonder_avec(resolveur, delai).await;
        assert!(matches!(s, Sante::Joignable { .. }), "{s:?}");
    }

    /// Nom à double pile dont la première adresse est muette (IPv6 filtrée
    /// sans réponse) : la seconde, qui écoute, doit être essayée dans le délai.
    #[tokio::test]
    async fn une_premiere_adresse_muette_n_empeche_pas_la_seconde() {
        let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let vivante = ecoute.local_addr().unwrap();
        let muette: SocketAddr = "192.0.2.1:22".parse().unwrap();
        let s = sonder_avec(
            async move { Ok(vec![muette, vivante]) },
            Duration::from_millis(400),
        )
        .await;
        assert!(matches!(s, Sante::Joignable { .. }), "{s:?}");
    }

    #[test]
    fn la_sante_se_serialise_avec_son_etat_en_clair() {
        let j = serde_json::to_string(&Sante::Joignable { latence_ms: 12 }).unwrap();
        assert_eq!(j, r#"{"etat":"joignable","latence_ms":12}"#);
    }
}
