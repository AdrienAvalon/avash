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
}

impl<T> From<tokio::sync::mpsc::error::SendError<T>> for VncError {
    fn from(_value: tokio::sync::mpsc::error::SendError<T>) -> Self {
        VncError::General("Channel closed".to_string())
    }
}
