use thiserror::Error;

#[non_exhaustive]
#[derive(Debug, Error)]
pub enum VncError {
    #[error("Auth is required but no password provided")]
    NoPassword,
    #[error("No VNC encoding selected")]
    NoEncoding,
    #[error("Unknown VNC security type: {0}")]
    InvalidSecurityTyep(u8),
    #[error("Wrong password")]
    WrongPassword,
    #[error("Connect error with unknown reason")]
    ConnectError,
    #[error("Unknown pixel format")]
    WrongPixelFormat,
    #[error("Unkonw server message")]
    WrongServerMessage,
    #[error("Image data cannot be decoded correctly")]
    InvalidImageData,
    #[error("The VNC client isn't started. Or it is already closed")]
    ClientNotRunning,
    #[error(transparent)]
    IoError(#[from] std::io::Error),
    #[error("VNC Error with message: {0}")]
    General(String),
    /// VeNCrypt choisi, mais le serveur n'y propose que du TLS anonyme
    /// (portage avash). `clair_offert` dit si la liste des types de sécurité
    /// portait aussi un type RFB classique : l'appelant peut alors se
    /// reconnecter sans VeNCrypt, le protocole ne permettant pas de revenir
    /// en arrière sur la même connexion.
    #[error(
        "Le serveur VeNCrypt ne propose aucun sous-type X.509 : les sous-types \
         TLS anonymes (sans certificat) ne prouvent pas à qui l'on parle, et ce \
         client ne les accepte pas."
    )]
    VeNCryptSansX509 { clair_offert: bool },
    /// La session se poursuivrait en RFB clair et l'appelant l'a interdit
    /// (`refuser_clair`, portage avash). Rendue avant de choisir le type de
    /// sécurité : ni réponse au défi ni `ClientInit` ne sont partis.
    #[error("Le serveur n'offre pas de chiffrement, et la session en clair n'est pas admise.")]
    ClairRefuse,
    /// Le serveur refuse la connexion et donne une raison (portage avash).
    /// Ce texte vient du serveur, lu en clair avant tout chiffrement : il est
    /// encadré pour ne jamais passer pour un message du client, réduit à une
    /// ligne sans caractère de contrôle ni crochet (aucun marqueur ne peut s'y
    /// glisser) et tronqué. Se construit par [`VncError::refus_serveur`].
    #[error("{}", texte_du_refus(.0))]
    RefusServeur(String),
}

/// Longueur maximale, en caractères, d'une raison de refus montrée.
const RAISON_AFFICHEE_MAX: usize = 200;

fn texte_du_refus(raison: &str) -> String {
    if raison.is_empty() {
        "Le serveur a refusé la connexion sans donner de raison.".to_owned()
    } else {
        format!("Le serveur a refusé la connexion. Il dit : « {raison} »")
    }
}

impl VncError {
    /// Le refus d'un serveur, sa raison nettoyée (voir [`VncError::RefusServeur`]).
    pub fn refus_serveur(brute: &str) -> Self {
        let mut propre = String::new();
        let mut espace = false;
        for c in brute.chars() {
            let c = match c {
                '[' => '(',
                ']' => ')',
                c if c.is_control() || c.is_whitespace() => ' ',
                c => c,
            };
            if c == ' ' {
                if espace || propre.is_empty() {
                    continue;
                }
                espace = true;
            } else {
                espace = false;
            }
            propre.push(c);
        }
        let mut propre = propre.trim_end().to_owned();
        if propre.chars().count() > RAISON_AFFICHEE_MAX {
            propre = propre.chars().take(RAISON_AFFICHEE_MAX).collect::<String>() + "…";
        }
        VncError::RefusServeur(propre)
    }
}

impl<T> From<tokio::sync::mpsc::error::SendError<T>> for VncError {
    fn from(_value: tokio::sync::mpsc::error::SendError<T>) -> Self {
        VncError::General("Channel closed".to_string())
    }
}
