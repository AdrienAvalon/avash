//! Traces de diagnostic (`AVASH_RDP_TRACE`) : jamais le mot de passe.
//!
//! Trois barrières, de la plus proche de la source à la plus large :
//!
//! - le connecteur porté ne trace d'un `TsRequest` que sa forme (voir
//!   `vendor/README.md`) ;
//! - les traces de `sspi` sont coupées quel que soit le filtre demandé
//!   ([`cible_muette`]) : ce paquet instrumente ses fonctions avec leurs
//!   arguments et leur valeur de retour, dont les identifiants encodés avant
//!   chiffrement (le mot de passe en UTF-16) et les tampons à sceller ;
//! - l'écrivain du fichier ([`Ecrivain`]) retire toute ligne où il reconnaît
//!   le mot de passe sous une forme usuelle. C'est un filet, pas la
//!   correction : une ligne retirée désigne une fuite à fermer à sa source.

use std::fmt::Write as _;
use std::io::Write;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

/// Ce qui remplace une ligne où le mot de passe a été reconnu.
pub const LIGNE_RETIREE: &str = "[ligne de trace retirée : elle contenait le mot de passe]\n";

/// L'écrivain des traces de ce processus, s'il y en a un : c'est par lui que
/// [`interdire`] fait connaître le mot de passe, lu après l'ouverture des
/// traces.
static ECRIVAIN: OnceLock<Arc<Ecrivain<std::fs::File>>> = OnceLock::new();

/// Les cibles dont rien n'est tracé, quel que soit le filtre : `sspi` et ses
/// modules. Leurs étendues portent en champs les arguments des fonctions
/// (tampons en clair avant scellement) et leurs événements la valeur de retour
/// (identifiants encodés) ; un filtre `trace` suffisait à les écrire.
#[must_use]
pub fn cible_muette(cible: &str) -> bool {
    cible == "sspi" || cible.starts_with("sspi::")
}

/// Écrit les traces dans `sortie`, sauf les lignes où paraît un secret
/// déclaré par [`Ecrivain::interdire`].
///
/// Un seul descripteur, partagé sous verrou : le dupliquer à chaque événement
/// pourrait échouer et paniquer, descripteurs épuisés.
pub struct Ecrivain<S> {
    sortie: Mutex<S>,
    interdits: RwLock<Vec<zeroize::Zeroizing<Vec<u8>>>>,
}

impl<S: Write> Ecrivain<S> {
    pub fn new(sortie: S) -> Self {
        Self {
            sortie: Mutex::new(sortie),
            interdits: RwLock::new(Vec::new()),
        }
    }

    /// Déclare un secret : plus aucune ligne ne le portera, ni tel quel, ni en
    /// UTF-16LE, ni sous les formes qu'un `Debug` donne à ses octets (liste
    /// décimale, hexadécimal). Un secret vide ne déclare rien.
    pub fn interdire(&self, secret: &str) {
        if secret.is_empty() {
            return;
        }
        let mut interdits = self
            .interdits
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        for forme in formes(secret) {
            if !interdits.iter().any(|connue| **connue == *forme) {
                interdits.push(forme);
            }
        }
    }

    fn porte_un_secret(&self, ligne: &[u8]) -> bool {
        self.interdits
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|forme| contient(ligne, forme))
    }
}

/// Les formes sous lesquelles un secret peut paraître dans une trace.
fn formes(secret: &str) -> Vec<zeroize::Zeroizing<Vec<u8>>> {
    let utf8 = zeroize::Zeroizing::new(secret.as_bytes().to_vec());
    let utf16: zeroize::Zeroizing<Vec<u8>> = zeroize::Zeroizing::new(
        secret
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<u8>>(),
    );
    let mut formes = Vec::new();
    // `{:?}` d'une chaîne échappe les guillemets, les barres obliques
    // inverses et les caractères de contrôle.
    let echappee = secret.escape_debug().to_string();
    if echappee != secret {
        formes.push(zeroize::Zeroizing::new(echappee.into_bytes()));
    }
    for octets in [&utf8, &utf16] {
        let decimal = octets
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let hexa = octets.iter().fold(String::new(), |mut s, o| {
            // Écrire dans une chaîne n'échoue pas.
            let _ = write!(s, "{o:02x}");
            s
        });
        formes.push(zeroize::Zeroizing::new(hexa.to_uppercase().into_bytes()));
        formes.push(zeroize::Zeroizing::new(hexa.into_bytes()));
        formes.push(zeroize::Zeroizing::new(decimal.into_bytes()));
    }
    formes.push(utf8);
    formes.push(utf16);
    formes
}

fn contient(ligne: &[u8], forme: &[u8]) -> bool {
    !forme.is_empty() && ligne.windows(forme.len()).any(|fenetre| fenetre == forme)
}

/// `tracing` remet chaque événement en un seul appel, déjà mis en forme : la
/// ligne est jugée entière, puis écrite ou remplacée.
impl<S: Write> Write for &Ecrivain<S> {
    fn write(&mut self, ligne: &[u8]) -> std::io::Result<usize> {
        let ecrite = if self.porte_un_secret(ligne) {
            LIGNE_RETIREE.as_bytes()
        } else {
            ligne
        };
        self.sortie
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .write_all(ecrite)?;
        Ok(ligne.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.sortie
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .flush()
    }
}

/// Ouvre les traces du processus vers `fichier`, au filtre demandé par
/// `AVASH_RDP_TRACE`. À n'appeler qu'une fois.
pub fn installer(filtre: &str, fichier: std::fs::File) {
    let ecrivain = Arc::new(Ecrivain::new(fichier));
    let _ = ECRIVAIN.set(Arc::clone(&ecrivain));
    // La coupure de `sspi` est une couche à part, hors du filtre de
    // l'utilisateur : une directive plus précise que la nôtre
    // (`sspi::credssp=trace`) l'emporterait dans un même filtre.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(filtre))
        .with_ansi(false)
        .with_writer(ecrivain)
        .finish()
        .with(tracing_subscriber::filter::filter_fn(|meta| {
            !cible_muette(meta.target())
        }))
        .try_init();
}

/// Déclare le mot de passe à l'écrivain des traces, dès qu'il est lu. Sans
/// trace ouverte, ne fait rien et n'en garde aucune copie.
pub fn interdire(secret: &str) {
    if let Some(ecrivain) = ECRIVAIN.get() {
        ecrivain.interdire(secret);
    }
}

#[cfg(test)]
mod tests {
    use super::{cible_muette, Ecrivain, LIGNE_RETIREE};
    use std::io::Write as _;

    fn ecrit(secret: &str, lignes: &[&[u8]]) -> Vec<u8> {
        let e = Ecrivain::new(Vec::new());
        e.interdire(secret);
        for l in lignes {
            (&e).write_all(l).unwrap();
        }
        let sortie = e.sortie.lock().unwrap().clone();
        sortie
    }

    #[test]
    fn sspi_est_muet_et_lui_seul() {
        for cible in ["sspi", "sspi::credssp::ts_request", "sspi::ntlm"] {
            assert!(cible_muette(cible), "{cible}");
        }
        for cible in ["ironrdp_connector::credssp", "sspinner", "avash_rdp"] {
            assert!(!cible_muette(cible), "{cible}");
        }
    }

    #[test]
    fn une_ligne_sans_secret_passe_telle_quelle() {
        let lu = ecrit("Zx9!Secret", &[b"DEBUG connexion: Send\n", b"suite\n"]);
        assert_eq!(lu, b"DEBUG connexion: Send\nsuite\n");
    }

    #[test]
    fn chaque_forme_du_secret_retire_sa_ligne() {
        let secret = "Zx9!Se\"cret";
        let utf16: Vec<u8> = secret.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let hexa = |o: &[u8]| o.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let formes: Vec<Vec<u8>> = vec![
            secret.as_bytes().to_vec(),
            format!("{secret:?}").into_bytes(),
            utf16.clone(),
            format!("{:?}", secret.as_bytes()).into_bytes(),
            format!("{utf16:?}").into_bytes(),
            hexa(secret.as_bytes()).into_bytes(),
            hexa(&utf16).into_bytes(),
            hexa(&utf16).to_uppercase().into_bytes(),
        ];
        for forme in formes {
            let mut ligne = b"TRACE return=Ok(".to_vec();
            ligne.extend_from_slice(&forme);
            ligne.extend_from_slice(b")\n");
            let lu = ecrit(secret, &[b"avant\n", &ligne, b"apres\n"]);
            assert_eq!(
                String::from_utf8_lossy(&lu),
                format!("avant\n{LIGNE_RETIREE}apres\n"),
                "forme non reconnue : {}",
                String::from_utf8_lossy(&forme)
            );
        }
    }

    /// Avant la lecture du mot de passe, et pour un mot de passe vide, rien
    /// n'est retiré.
    #[test]
    fn sans_secret_declare_rien_n_est_retire() {
        assert_eq!(ecrit("", &[b"0, 0, 0\n"]), b"0, 0, 0\n");
    }
}
