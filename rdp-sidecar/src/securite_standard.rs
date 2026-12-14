//! Sécurité RDP standard (MS-RDPBCGR §5.3) : RC4 et échange de clé RSA, sans
//! TLS ni authentification du serveur.
//!
//! Certains serveurs xrdp ne retiennent que cette sécurité-là. Avash la parle
//! comme un mode **dégradé**, sur consentement explicite
//! (`--securite-rdp-standard`) et seulement après que le serveur l'a retenue
//! de lui-même (voir `connexion`).
//!
//! Ce que ce mode ne protège pas, et que rien ici ne peut réparer :
//!
//! - le serveur n'est pas authentifié. Sa clé RSA voyage en clair dans un
//!   « certificat » que n'importe qui peut fabriquer (le certificat
//!   propriétaire est signé par une clé privée publiée dans la
//!   spécification, §5.3.3.1.1). Quelqu'un placé sur le réseau peut donc se
//!   faire passer pour lui, lire le mot de passe et toute la session. Seul
//!   garde-fou : la clé est épinglée au premier contact (`connexion`), un
//!   imposteur arrivé APRÈS est refusé ;
//! - RC4 est un chiffrement affaibli, et le « MAC » (MD5 et SHA-1 sur une
//!   clé partagée) ne couvre ni l'ordre ni les en-têtes des paquets.
//!
//! Seul RC4 à 128 bits est accepté. Les variantes à 40 et 56 bits, l'absence
//! de chiffrement et le niveau « bas » (le serveur n'y chiffre pas ce qu'il
//! envoie) sont refusés avec une explication ; la variante FIPS (3DES) aussi,
//! faute de pouvoir l'éprouver contre un vrai serveur.
//!
//! IronRDP ne connaît pas cette sécurité : toute sa pile suppose un transport
//! déjà chiffré. Plutôt que de la remanier, ce module se glisse **entre** elle
//! et la socket (`FluxStandard`) et transcode chaque PDU : ce qu'IronRDP émet
//! en clair est chiffré et signé avant de partir, ce qui arrive est vérifié,
//! déchiffré et rendu sous la forme qu'IronRDP attendrait sur un canal TLS.
//! Le transcodeur (`Transcodeur`) est une machine d'états sans entrée-sortie :
//! c'est elle que les tests et la cible de fuzzing pilotent.

use ironrdp::core::{decode, encode_vec};
use ironrdp::pdu::gcc::{EncryptionLevel, EncryptionMethod};
use ironrdp::pdu::mcs::{self, McsMessage};
use ironrdp::pdu::x224::{X224Data, X224};
use md5::Md5;
use num_bigint::BigUint;
use sha1::{Digest as _, Sha1};
use std::borrow::Cow;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// Marqueur reconnu par l'interface : le serveur ne propose que la sécurité
/// RDP standard. Elle explique ce que cela coûte et demande s'il faut
/// continuer. Même principe que `NLA_INDISPONIBLE`.
pub const MARQUEUR: &str = "[AVASH_RDP_SECURITE_STANDARD]";

/// Refus motivé : le message, en français, est celui que l'utilisateur lira.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refus(pub String);

impl std::fmt::Display for Refus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refus {}

fn refus<T>(message: impl Into<String>) -> Result<T, Refus> {
    Err(Refus(message.into()))
}

// ---------------------------------------------------------------------------
// RC4
// ---------------------------------------------------------------------------

/// RC4, tel que la spécification le demande (§5.3.6.1 renvoie à Schneier,
/// §17.1). Écrit ici plutôt que repris du paquet ironrdp-pdu porté, où il est
/// privé, alloue à chaque appel et panique sur une clé vide. Vérifié contre
/// les vecteurs de la RFC 6229.
///
/// La table vaut la clé : elle est effacée à la libération.
#[derive(Clone, zeroize::Zeroize, zeroize::ZeroizeOnDrop)]
pub struct Rc4 {
    i: u8,
    j: u8,
    s: [u8; 256],
}

impl Rc4 {
    /// Prépare la table de substitution. Une clé vide donnerait une division
    /// par zéro : les appelants passent toujours seize octets, la garde rend
    /// la fonction totale.
    #[must_use]
    pub fn nouveau(cle: &[u8]) -> Self {
        let mut s = [0u8; 256];
        for (i, o) in s.iter_mut().enumerate() {
            // `i` parcourt 0..256 : la troncature est l'identité.
            #[allow(clippy::cast_possible_truncation)]
            {
                *o = i as u8;
            }
        }
        if !cle.is_empty() {
            let mut j = 0u8;
            for i in 0..256usize {
                j = j.wrapping_add(s[i]).wrapping_add(cle[i % cle.len()]);
                s.swap(i, usize::from(j));
            }
        }
        Self { i: 0, j: 0, s }
    }

    /// Chiffre ou déchiffre sur place (la même opération).
    pub fn appliquer(&mut self, donnees: &mut [u8]) {
        for o in donnees {
            self.i = self.i.wrapping_add(1);
            self.j = self.j.wrapping_add(self.s[usize::from(self.i)]);
            self.s.swap(usize::from(self.i), usize::from(self.j));
            let k = self.s[usize::from(
                self.s[usize::from(self.i)].wrapping_add(self.s[usize::from(self.j)]),
            )];
            *o ^= k;
        }
    }
}

// ---------------------------------------------------------------------------
// Clés de session (§5.3.5.1) et signature (§5.3.6.1)
// ---------------------------------------------------------------------------

/// Taille des aléas client et serveur (§5.3.4).
pub const TAILLE_ALEA: usize = 32;

/// Nombre de paquets chiffrés avec une même clé avant son renouvellement
/// (§5.3.7.1).
pub const PAQUETS_PAR_CLE: u32 = 4096;

const PAD1: [u8; 40] = [0x36; 40];
const PAD2: [u8; 48] = [0x5C; 48];

/// Les trois clés de 128 bits tirées des deux aléas. Effacées de la mémoire
/// à la libération.
#[derive(Clone, PartialEq, Eq, zeroize::Zeroize, zeroize::ZeroizeOnDrop)]
pub struct Cles {
    /// Clé de signature, commune aux deux sens.
    pub mac: [u8; 16],
    /// Clé initiale de ce que le client envoie.
    pub chiffrement: [u8; 16],
    /// Clé initiale de ce que le client reçoit.
    pub dechiffrement: [u8; 16],
}

/// `SaltedHash(S, I) = MD5(S + SHA(I + S + ClientRandom + ServerRandom))`.
fn hachage_sale(
    secret: &[u8],
    etiquette: &[u8],
    alea_client: &[u8; TAILLE_ALEA],
    alea_serveur: &[u8; TAILLE_ALEA],
) -> [u8; 16] {
    // nosemgrep: rust.lang.security.insecure-hashes.insecure-hashes -- imposé par le protocole (MS-RDPBCGR §5.3.5)
    let sha = Sha1::new()
        .chain_update(etiquette)
        .chain_update(secret)
        .chain_update(alea_client)
        .chain_update(alea_serveur)
        .finalize();
    // nosemgrep: rust.lang.security.insecure-hashes.insecure-hashes -- imposé par le protocole (MS-RDPBCGR §5.3.5)
    Md5::new()
        .chain_update(secret)
        .chain_update(sha)
        .finalize()
        .into()
}

/// Trois hachages salés mis bout à bout : la forme commune du secret maître
/// (étiquettes « A », « BB », « CCC ») et du bloc de clés (« X », « YY »,
/// « ZZZ »).
fn trois_hachages(
    secret: &[u8],
    etiquettes: [&[u8]; 3],
    alea_client: &[u8; TAILLE_ALEA],
    alea_serveur: &[u8; TAILLE_ALEA],
) -> [u8; 48] {
    let mut bloc = [0u8; 48];
    for (morceau, etiquette) in bloc.as_chunks_mut::<16>().0.iter_mut().zip(etiquettes) {
        *morceau = hachage_sale(secret, etiquette, alea_client, alea_serveur);
    }
    bloc
}

/// Dérive les clés de session à 128 bits (§5.3.5.1, « Non-FIPS »).
#[must_use]
pub fn deriver_cles(alea_client: &[u8; TAILLE_ALEA], alea_serveur: &[u8; TAILLE_ALEA]) -> Cles {
    // PreMasterSecret = First192Bits(ClientRandom) + First192Bits(ServerRandom)
    // Les secrets intermédiaires sont effacés en sortant d'ici.
    let mut premaitre = zeroize::Zeroizing::new([0u8; 48]);
    premaitre[..24].copy_from_slice(&alea_client[..24]);
    premaitre[24..].copy_from_slice(&alea_serveur[..24]);
    let maitre = zeroize::Zeroizing::new(trois_hachages(
        &premaitre[..],
        [b"A", b"BB", b"CCC"],
        alea_client,
        alea_serveur,
    ));
    let bloc = zeroize::Zeroizing::new(trois_hachages(
        &maitre[..],
        [b"X", b"YY", b"ZZZ"],
        alea_client,
        alea_serveur,
    ));
    // FinalHash(K) = MD5(K + ClientRandom + ServerRandom)
    let finale = |k: &[u8]| -> [u8; 16] {
        // nosemgrep: rust.lang.security.insecure-hashes.insecure-hashes -- imposé par le protocole (MS-RDPBCGR §5.3.5)
        Md5::new()
            .chain_update(k)
            .chain_update(alea_client)
            .chain_update(alea_serveur)
            .finalize()
            .into()
    };
    let mut mac = [0u8; 16];
    mac.copy_from_slice(&bloc[..16]);
    Cles {
        mac,
        // Le client déchiffre avec le deuxième tiers, chiffre avec le troisième.
        dechiffrement: finale(&bloc[16..32]),
        chiffrement: finale(&bloc[32..48]),
    }
}

/// Signature d'un bloc en clair (§5.3.6.1) ; avec `compteur`, la variante
/// salée par le nombre de chiffrements déjà faits (§5.3.6.1.1), que le serveur
/// annonce par `SEC_SECURE_CHECKSUM`.
#[must_use]
pub fn signer(cle_mac: &[u8; 16], donnees: &[u8], compteur: Option<u32>) -> [u8; 8] {
    // DataLength est un entier de 32 bits : un bloc ne dépasse jamais un PDU
    // (65 535 octets), la saturation n'est là que pour rendre la fonction
    // totale.
    let longueur = u32::try_from(donnees.len()).unwrap_or(u32::MAX);
    // nosemgrep: rust.lang.security.insecure-hashes.insecure-hashes -- imposé par le protocole (MS-RDPBCGR §5.3.5)
    let mut sha = Sha1::new()
        .chain_update(cle_mac)
        .chain_update(PAD1)
        .chain_update(longueur.to_le_bytes())
        .chain_update(donnees);
    if let Some(c) = compteur {
        sha.update(c.to_le_bytes());
    }
    // nosemgrep: rust.lang.security.insecure-hashes.insecure-hashes -- imposé par le protocole (MS-RDPBCGR §5.3.5)
    let md5 = Md5::new()
        .chain_update(cle_mac)
        .chain_update(PAD2)
        .chain_update(sha.finalize())
        .finalize();
    let mut signature = [0u8; 8];
    signature.copy_from_slice(&md5[..8]);
    signature
}

/// Comparaison sans sortie anticipée.
fn egales(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Renouvelle une clé (§5.3.7.1) : `initiale` est la clé du début de session,
/// `courante` celle qui vient de servir 4096 fois.
#[must_use]
pub fn renouveler_cle(initiale: &[u8; 16], courante: &[u8; 16]) -> [u8; 16] {
    // nosemgrep: rust.lang.security.insecure-hashes.insecure-hashes -- imposé par le protocole (MS-RDPBCGR §5.3.5)
    let sha = Sha1::new()
        .chain_update(initiale)
        .chain_update(PAD1)
        .chain_update(courante)
        .finalize();
    // nosemgrep: rust.lang.security.insecure-hashes.insecure-hashes -- imposé par le protocole (MS-RDPBCGR §5.3.5)
    let mut cle: [u8; 16] = Md5::new()
        .chain_update(initiale)
        .chain_update(PAD2)
        .chain_update(sha)
        .finalize()
        .into();
    // La clé temporaire se chiffre elle-même.
    let mut rc4 = Rc4::nouveau(&cle);
    rc4.appliquer(&mut cle);
    cle
}

/// Un sens de circulation : sa clé, sa table RC4 et ses compteurs. Effacé
/// à la libération.
#[derive(Clone, zeroize::Zeroize, zeroize::ZeroizeOnDrop)]
pub struct Sens {
    initiale: [u8; 16],
    courante: [u8; 16],
    rc4: Rc4,
    /// Paquets passés sous la clé courante.
    depuis_la_cle: u32,
    /// Paquets passés depuis le début : le sel de la signature salée.
    total: u32,
}

impl Sens {
    #[must_use]
    pub fn nouveau(cle: [u8; 16]) -> Self {
        Self {
            initiale: cle,
            courante: cle,
            rc4: Rc4::nouveau(&cle),
            depuis_la_cle: 0,
            total: 0,
        }
    }

    /// Nombre de paquets déjà traités dans ce sens.
    #[must_use]
    pub fn total(&self) -> u32 {
        self.total
    }

    /// Chiffre ou déchiffre un paquet sur place, en renouvelant la clé quand
    /// elle a servi 4096 fois. Rend vrai si la clé vient d'être renouvelée.
    pub fn appliquer(&mut self, donnees: &mut [u8]) -> bool {
        let renouvelee = self.depuis_la_cle >= PAQUETS_PAR_CLE;
        if renouvelee {
            self.courante = renouveler_cle(&self.initiale, &self.courante);
            self.rc4 = Rc4::nouveau(&self.courante);
            self.depuis_la_cle = 0;
        }
        self.rc4.appliquer(donnees);
        self.depuis_la_cle += 1;
        self.total = self.total.wrapping_add(1);
        renouvelee
    }
}

// ---------------------------------------------------------------------------
// Clé publique du serveur (§2.2.1.4.3.1) et chiffrement de l'aléa (§5.3.4.1)
// ---------------------------------------------------------------------------

/// Bornes de la clé RSA du serveur, en octets de module. 512 bits est ce
/// qu'envoient les serveurs Windows (certificat propriétaire) et les vieux
/// xrdp : c'est faible, et le mode entier est annoncé comme tel. Au-delà de
/// 4096 bits, rien de légitime : la borne évite qu'un serveur hostile fasse
/// calculer une exponentiation démesurée.
const MODULE_MIN: usize = 64;
const MODULE_MAX: usize = 512;

/// Taille maximale du certificat que le serveur peut annoncer (celle
/// qu'ironrdp-pdu impose déjà au bloc de sécurité : 1024 octets ne suffisent
/// pas à une chaîne X.509, on borne donc ici, plus large).
const CERTIFICAT_MAX: usize = 16 * 1024;

/// Clé publique RSA du serveur, octets de poids faible en tête comme sur le
/// fil, sans zéros de remplissage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleRsa {
    pub module: Vec<u8>,
    pub exposant: Vec<u8>,
}

fn sans_zeros_de_tete_petit_boutien(mut o: Vec<u8>) -> Vec<u8> {
    while o.last() == Some(&0) {
        o.pop();
    }
    o
}

impl CleRsa {
    /// Valide les bornes : taille du module, exposant impair d'au moins 3.
    fn valider(module: Vec<u8>, exposant: Vec<u8>) -> Result<Self, Refus> {
        let module = sans_zeros_de_tete_petit_boutien(module);
        let exposant = sans_zeros_de_tete_petit_boutien(exposant);
        if module.len() < MODULE_MIN || module.len() > MODULE_MAX {
            return refus(format!(
                "Le serveur présente une clé RSA de {} bits, hors des bornes acceptées \
                 (512 à 4096 bits).",
                module.len() * 8
            ));
        }
        // Un module pair n'est pas un module RSA ; un exposant de 1 renverrait
        // l'aléa en clair, un exposant pair n'est pas inversible.
        let exposant_valide = !exposant.is_empty()
            && exposant.len() <= 8
            && exposant[0] & 1 == 1
            && !(exposant.len() == 1 && exposant[0] < 3);
        if module[0] & 1 == 0 || !exposant_valide {
            return refus("Le serveur présente une clé RSA invalide (module ou exposant).");
        }
        Ok(Self { module, exposant })
    }

    /// Taille de la clé, en bits.
    #[must_use]
    pub fn bits(&self) -> usize {
        // `valider` a retiré les zéros de tête : le dernier octet est non nul.
        let tete = self
            .module
            .last()
            .map_or(0, |o| 8 - o.leading_zeros() as usize);
        self.module.len().saturating_sub(1) * 8 + tete
    }

    /// Octets épinglés au premier contact : la clé entière, sous une
    /// étiquette qui la sépare des clés de certificats TLS.
    #[must_use]
    pub fn octets_epingles(&self) -> Vec<u8> {
        let mut o = b"avash-rdp-standard-rsa\0".to_vec();
        o.extend_from_slice(
            &u32::try_from(self.exposant.len())
                .unwrap_or(0)
                .to_le_bytes(),
        );
        o.extend_from_slice(&self.exposant);
        o.extend_from_slice(&self.module);
        o
    }

    /// Chiffre l'aléa client (§5.3.4.1) : RSA brut, sans bourrage, entiers en
    /// petit-boutien ; le résultat fait la taille du module, suivi de huit
    /// octets nuls.
    #[must_use]
    pub fn chiffrer_alea(&self, alea: &[u8; TAILLE_ALEA]) -> Vec<u8> {
        let n = BigUint::from_bytes_le(&self.module);
        let e = BigUint::from_bytes_le(&self.exposant);
        let m = BigUint::from_bytes_le(alea);
        let mut c = m.modpow(&e, &n).to_bytes_le();
        c.resize(self.module.len() + 8, 0);
        c
    }
}

/// Lecteur borné : chaque lecture vérifie ce qui reste.
struct Lecteur<'a>(&'a [u8]);

impl<'a> Lecteur<'a> {
    fn octets(&mut self, n: usize) -> Result<&'a [u8], Refus> {
        if self.0.len() < n {
            return refus("Le certificat du serveur est tronqué.");
        }
        let (tete, reste) = self.0.split_at(n);
        self.0 = reste;
        Ok(tete)
    }

    fn u16(&mut self) -> Result<u16, Refus> {
        let o = self.octets(2)?;
        Ok(u16::from_le_bytes([o[0], o[1]]))
    }

    fn u32(&mut self) -> Result<u32, Refus> {
        let o = self.octets(4)?;
        Ok(u32::from_le_bytes([o[0], o[1], o[2], o[3]]))
    }

    fn taille(&mut self) -> Result<usize, Refus> {
        usize::try_from(self.u32()?).or_else(|_| refus("Le certificat du serveur est invalide."))
    }
}

/// Lit le certificat du bloc de sécurité du serveur (`serverCertificate`,
/// §2.2.1.4.3.1) et en tire la clé RSA. Deux formes : le certificat
/// propriétaire (§2.2.1.4.3.1.1) et la chaîne X.509 (MS-RDPELE §2.2.1.4.2).
///
/// Rien n'est vérifié au-delà de la forme : la signature du certificat
/// propriétaire se fait avec une clé privée publiée dans la spécification, et
/// la chaîne X.509 d'un serveur de licences ne dit rien de l'identité du
/// serveur. L'authentification n'existe pas dans ce mode ; seul l'épinglage
/// de la clé rendue ici protège les connexions suivantes.
///
/// # Errors
///
/// Rend un refus motivé si le certificat est tronqué, d'une forme inconnue,
/// ou si la clé sort des bornes.
pub fn lire_certificat(certificat: &[u8]) -> Result<CleRsa, Refus> {
    if certificat.len() > CERTIFICAT_MAX {
        return refus("Le certificat du serveur est démesuré.");
    }
    let mut l = Lecteur(certificat);
    // Le bit de poids fort dit seulement « certificat temporaire ».
    match l.u32()? & 0x7FFF_FFFF {
        1 => lire_certificat_proprietaire(&mut l),
        2 => lire_chaine_x509(&mut l),
        v => refus(format!(
            "Le certificat du serveur est d'une forme inconnue (version {v})."
        )),
    }
}

/// `PROPRIETARYSERVERCERTIFICATE`, après `dwVersion`.
fn lire_certificat_proprietaire(l: &mut Lecteur<'_>) -> Result<CleRsa, Refus> {
    const SIGNATURE_RSA: u32 = 1;
    const ECHANGE_RSA: u32 = 1;
    const BLOB_CLE_RSA: u16 = 0x0006;
    const MAGIE_RSA1: u32 = 0x3141_5352;
    if l.u32()? != SIGNATURE_RSA || l.u32()? != ECHANGE_RSA {
        return refus("Le certificat du serveur annonce un algorithme inconnu.");
    }
    if l.u16()? != BLOB_CLE_RSA {
        return refus("Le certificat du serveur ne porte pas de clé RSA.");
    }
    let taille_blob = usize::from(l.u16()?);
    let mut blob = Lecteur(l.octets(taille_blob)?);
    if blob.u32()? != MAGIE_RSA1 {
        return refus("Le certificat du serveur ne porte pas de clé RSA.");
    }
    // keylen compte le module ET ses huit octets nuls de remplissage.
    let taille_cle = blob.taille()?;
    let _bits = blob.u32()?;
    let _taille_donnees = blob.u32()?;
    let exposant = blob.octets(4)?.to_vec();
    let Some(taille_module) = taille_cle.checked_sub(8) else {
        return refus("Le certificat du serveur porte une clé RSA invalide.");
    };
    let module = blob.octets(taille_module)?.to_vec();
    // La signature qui suit n'authentifie rien (clé privée publique) : elle
    // n'est pas lue.
    CleRsa::valider(module, exposant)
}

/// `X509_CERTIFICATE_CHAIN`, après `dwVersion` : le dernier certificat est
/// celui du serveur.
fn lire_chaine_x509(l: &mut Lecteur<'_>) -> Result<CleRsa, Refus> {
    use x509_cert::der::Decode as _;
    const CERTIFICATS_MAX: u32 = 16;
    let nombre = l.u32()?;
    if nombre == 0 || nombre > CERTIFICATS_MAX {
        return refus("La chaîne de certificats du serveur est invalide.");
    }
    let mut dernier: &[u8] = &[];
    for _ in 0..nombre {
        let taille = l.taille()?;
        dernier = l.octets(taille)?;
    }
    let certificat = x509_cert::Certificate::from_der(dernier)
        .or_else(|_| refus("Le certificat X.509 du serveur est illisible."))?;
    // Les certificats des serveurs de terminaux annoncent leur clé RSA sous
    // un identifiant d'algorithme inhabituel : on lit la clé elle-même, une
    // `RSAPublicKey` PKCS#1, sans regarder l'identifiant.
    let spki = certificat
        .tbs_certificate()
        .subject_public_key_info()
        .subject_public_key
        .raw_bytes();
    let (module, exposant) = lire_rsa_pkcs1(spki).ok_or_else(|| {
        Refus("Le certificat X.509 du serveur ne porte pas de clé RSA.".to_owned())
    })?;
    // DER est gros-boutien, le fil RDP petit-boutien.
    CleRsa::valider(
        module.iter().rev().copied().collect(),
        exposant.iter().rev().copied().collect(),
    )
}

/// Lit un élément DER (étiquette attendue, longueur définie) et rend son
/// contenu et la suite.
fn element_der(o: &[u8], etiquette: u8) -> Option<(&[u8], &[u8])> {
    let (&t, reste) = o.split_first()?;
    if t != etiquette {
        return None;
    }
    let (&l0, reste) = reste.split_first()?;
    let (taille, reste) = if l0 & 0x80 == 0 {
        (usize::from(l0), reste)
    } else {
        let n = usize::from(l0 & 0x7F);
        if n == 0 || n > 2 || reste.len() < n {
            return None;
        }
        let taille = reste[..n]
            .iter()
            .fold(0usize, |acc, b| (acc << 8) | usize::from(*b));
        (taille, &reste[n..])
    };
    (reste.len() >= taille).then(|| reste.split_at(taille))
}

/// `RSAPublicKey ::= SEQUENCE { modulus INTEGER, publicExponent INTEGER }`.
fn lire_rsa_pkcs1(o: &[u8]) -> Option<(&[u8], &[u8])> {
    let (sequence, _) = element_der(o, 0x30)?;
    let (module, reste) = element_der(sequence, 0x02)?;
    let (exposant, _) = element_der(reste, 0x02)?;
    Some((module, exposant))
}

// ---------------------------------------------------------------------------
// Transcodage des PDU
// ---------------------------------------------------------------------------

/// Drapeaux de l'en-tête de sécurité (`TS_SECURITY_HEADER`, §2.2.8.1.1.2.1).
mod drapeau {
    pub const EXCHANGE_PKT: u16 = 0x0001;
    pub const TRANSPORT_REQ: u16 = 0x0002;
    pub const TRANSPORT_RSP: u16 = 0x0004;
    pub const ENCRYPT: u16 = 0x0008;
    pub const INFO_PKT: u16 = 0x0040;
    pub const LICENSE_PKT: u16 = 0x0080;
    /// Le serveur demande que les PDU de licence du client soient chiffrés.
    pub const LICENSE_ENCRYPT_CS: u16 = 0x0200;
    pub const REDIRECTION_PKT: u16 = 0x0400;
    pub const SECURE_CHECKSUM: u16 = 0x0800;
    pub const AUTODETECT_REQ: u16 = 0x1000;
    pub const AUTODETECT_RSP: u16 = 0x2000;
    pub const HEARTBEAT: u16 = 0x4000;
}

/// PDU du serveur qui gardent un en-tête de sécurité même sous TLS : IronRDP
/// l'attend, on le lui rend (sans les drapeaux de chiffrement).
const ENTETE_GARDE_SERVEUR: u16 =
    drapeau::LICENSE_PKT | drapeau::TRANSPORT_REQ | drapeau::AUTODETECT_REQ | drapeau::HEARTBEAT;

/// PDU du client qu'IronRDP émet déjà avec un en-tête de sécurité.
const ENTETE_PRESENT_CLIENT: u16 = drapeau::INFO_PKT
    | drapeau::LICENSE_PKT
    | drapeau::TRANSPORT_RSP
    | drapeau::AUTODETECT_RSP
    | drapeau::HEARTBEAT;

/// Drapeaux du premier octet d'un PDU fast-path (bits 6 et 7), les mêmes en
/// entrée (§2.2.8.1.2) et en sortie (§2.2.9.1.2).
const FASTPATH_SIGNATURE_SALEE: u8 = 0x40;
const FASTPATH_CHIFFRE: u8 = 0x80;

/// Taille de l'en-tête TPKT et longueur maximale d'un PDU fast-path.
const TPKT_ENTETE: usize = 4;
const FASTPATH_MAX: usize = 0x7FFF;

/// Longueur du prochain PDU d'un tampon : `None` s'il manque des octets pour
/// le savoir.
///
/// # Errors
///
/// Refuse un premier octet qui n'est ni un TPKT ni un PDU fast-path, et une
/// longueur plus courte que son propre en-tête.
pub fn longueur_pdu(tampon: &[u8]) -> Result<Option<usize>, Refus> {
    let Some(&premier) = tampon.first() else {
        return Ok(None);
    };
    if premier == 0x03 {
        if tampon.len() < TPKT_ENTETE {
            return Ok(None);
        }
        let longueur = usize::from(u16::from_be_bytes([tampon[2], tampon[3]]));
        if longueur < TPKT_ENTETE {
            return refus("Le flux RDP est corrompu (longueur TPKT invalide).");
        }
        return Ok(Some(longueur));
    }
    if premier & 0x03 != 0 {
        return refus("Le flux RDP est corrompu (en-tête inconnu).");
    }
    let Some(&l1) = tampon.get(1) else {
        return Ok(None);
    };
    let (longueur, entete) = if l1 & 0x80 == 0 {
        (usize::from(l1), 2)
    } else {
        let Some(&l2) = tampon.get(2) else {
            return Ok(None);
        };
        ((usize::from(l1 & 0x7F) << 8) | usize::from(l2), 3)
    };
    if longueur < entete {
        return refus("Le flux RDP est corrompu (longueur fast-path invalide).");
    }
    Ok(Some(longueur))
}

/// Écrit l'en-tête d'un PDU fast-path (premier octet et longueur totale) pour
/// `corps` octets de contenu.
fn entete_fastpath(premier: u8, corps: usize, sortie: &mut Vec<u8>) -> Result<(), Refus> {
    // La longueur compte son propre en-tête, d'un ou deux octets de longueur.
    let courte = corps + 2;
    if courte < 0x80 {
        sortie.push(premier);
        // Vérifié à l'instant : tient sur sept bits.
        sortie.push(u8::try_from(courte).unwrap_or(0x7F));
        return Ok(());
    }
    let longue = corps + 3;
    if longue > FASTPATH_MAX {
        return refus("PDU fast-path trop long pour être chiffré.");
    }
    sortie.push(premier);
    sortie.push(0x80 | u8::try_from(longue >> 8).unwrap_or(0x7F));
    sortie.push(u8::try_from(longue & 0xFF).unwrap_or(0xFF));
    Ok(())
}

/// Ce que le serveur a annoncé dans sa réponse MCS, une fois jugé acceptable.
struct Annonce {
    alea_serveur: [u8; TAILLE_ALEA],
    cle: CleRsa,
    canal_es: u16,
    canal_messages: Option<u16>,
}

/// Session chiffrée établie. La clé de signature et les deux sens sont
/// effacés à la libération.
#[derive(zeroize::Zeroize, zeroize::ZeroizeOnDrop)]
struct Actif {
    cle_mac: [u8; 16],
    emission: Sens,
    reception: Sens,
    canal_es: u16,
    canal_messages: Option<u16>,
    /// Le serveur a demandé des PDU de licence chiffrés (`LICENSE_ENCRYPT_CS`).
    licence_chiffree: bool,
    /// Le serveur a déjà envoyé des données chiffrées : l'échange de licence,
    /// seul moment où du clair est admis, est derrière nous.
    licence_close: bool,
    /// `AVASH_RDP_STANDARD_TRACE` : dire sur la sortie d'erreur chaque
    /// renouvellement de clé (aucun secret). La conformité s'en sert pour
    /// prouver, contre un vrai serveur, que la session y survit.
    trace: bool,
}

enum Etat {
    /// La réponse MCS du serveur (aléa, certificat) n'est pas encore passée.
    AttenteReponse,
    /// Le serveur est jugé ; l'échange de clé part avec le premier envoi de
    /// données du client.
    AttenteEchange(Box<Annonce>),
    Actif(Box<Actif>),
}

/// Jugement de la clé du serveur à la réception de sa réponse MCS :
/// épinglage. Reçoit la clé et rend le message du refus.
pub type Epinglage = Box<dyn FnMut(&CleRsa) -> Result<(), String> + Send + Sync>;

/// La machine d'états qui chiffre ce qu'IronRDP émet et déchiffre ce que le
/// serveur envoie. Elle reçoit des PDU entiers (voir `longueur_pdu`) et
/// n'effectue aucune entrée-sortie.
///
/// L'aléa client, dont dérivent toutes les clés, est effacé à la libération ;
/// l'état d'une session établie (`Actif`) l'est de son côté.
#[derive(zeroize::ZeroizeOnDrop)]
pub struct Transcodeur {
    #[zeroize(skip)]
    etat: Etat,
    alea_client: [u8; TAILLE_ALEA],
    #[zeroize(skip)]
    epinglage: Epinglage,
}

/// Juge le niveau et la méthode de chiffrement retenus par le serveur
/// (§2.2.1.4.3). Seul RC4 à 128 bits, dans les deux sens, passe.
///
/// # Errors
///
/// Rend le refus motivé, avec le réglage à changer côté serveur.
pub fn juger_chiffrement(methode: EncryptionMethod, niveau: EncryptionLevel) -> Result<(), Refus> {
    const REMEDE: &str = "Sur un xrdp, réglez `crypt_level=high` dans /etc/xrdp/xrdp.ini ; \
                          mieux, rendez-lui TLS, qui rend ce réglage sans objet.";
    if methode.is_empty() || niveau == EncryptionLevel::None {
        return refus(format!(
            "Ce serveur ne chiffre pas la session (aucun chiffrement RDP, `crypt_level=none`) : \
             le mot de passe partirait en clair. Avash refuse. {REMEDE}"
        ));
    }
    if methode == EncryptionMethod::BIT_40 || methode == EncryptionMethod::BIT_56 {
        let bits = if methode == EncryptionMethod::BIT_40 {
            40
        } else {
            56
        };
        return refus(format!(
            "Ce serveur impose un chiffrement RC4 à {bits} bits (`crypt_level=low` ou `medium` \
             sur un xrdp), cassable en quelques heures : Avash le refuse, même avec la sécurité \
             RDP standard acceptée. {REMEDE}"
        ));
    }
    if methode == EncryptionMethod::FIPS {
        return refus(format!(
            "Ce serveur impose la variante FIPS (3DES) de la sécurité RDP standard, qu'Avash ne \
             parle pas. {REMEDE}"
        ));
    }
    if methode != EncryptionMethod::BIT_128 {
        return refus("Ce serveur annonce une méthode de chiffrement RDP inconnue.");
    }
    if niveau == EncryptionLevel::Low {
        return refus(format!(
            "Ce serveur ne chiffre pas ce qu'il envoie (niveau de chiffrement « bas ») : \
             l'écran distant voyagerait en clair. Avash refuse. {REMEDE}"
        ));
    }
    Ok(())
}

impl Transcodeur {
    /// `alea_client` doit venir d'un générateur cryptographique ; il est
    /// injecté pour que les tests soient reproductibles.
    #[must_use]
    pub fn nouveau(alea_client: [u8; TAILLE_ALEA], epinglage: Epinglage) -> Self {
        Self {
            etat: Etat::AttenteReponse,
            alea_client,
            epinglage,
        }
    }

    /// Transcodeur déjà en session, sous des clés données : pour les bancs
    /// (tests, cible de fuzzing `securite_standard`), qui veulent atteindre le
    /// déchiffrement sans rejouer l'échange RSA à chaque entrée. Le processus
    /// RDP ne l'appelle jamais : une session ne s'y ouvre que par la réponse
    /// MCS du serveur.
    #[doc(hidden)]
    #[must_use]
    pub fn de_banc(cles: &Cles, canal_es: u16) -> Self {
        Self {
            etat: Etat::Actif(Box::new(Actif {
                cle_mac: cles.mac,
                emission: Sens::nouveau(cles.chiffrement),
                reception: Sens::nouveau(cles.dechiffrement),
                canal_es,
                canal_messages: None,
                licence_chiffree: false,
                licence_close: false,
                trace: false,
            })),
            alea_client: [0; TAILLE_ALEA],
            epinglage: Box::new(|_| Ok(())),
        }
    }

    /// La session chiffrée est-elle établie ?
    #[must_use]
    pub fn actif(&self) -> bool {
        matches!(self.etat, Etat::Actif(_))
    }

    /// Traite un PDU entier venu du serveur et ajoute à `sortie` ce
    /// qu'IronRDP doit en voir.
    ///
    /// # Errors
    ///
    /// Refuse un chiffrement trop faible, une clé changée, une signature
    /// fausse, des données en clair là où elles doivent être chiffrées, et
    /// tout PDU malformé.
    pub fn recevoir(&mut self, pdu: &[u8], sortie: &mut Vec<u8>) -> Result<(), Refus> {
        if pdu.first() == Some(&0x03) {
            self.recevoir_tpkt(pdu, sortie)
        } else {
            self.recevoir_fastpath(pdu, sortie)
        }
    }

    fn recevoir_tpkt(&mut self, pdu: &[u8], sortie: &mut Vec<u8>) -> Result<(), Refus> {
        const ILLISIBLE: &str = "Le serveur a envoyé un PDU illisible.";
        if matches!(self.etat, Etat::AttenteReponse) {
            let x224 = decode::<X224<X224Data<'_>>>(pdu).or_else(|_| refus(ILLISIBLE))?;
            let reponse = decode::<mcs::ConnectResponse>(x224.0.data.as_ref())
                .or_else(|_| refus(ILLISIBLE))?;
            let blocs = reponse.conference_create_response.gcc_blocks();
            juger_chiffrement(
                blocs.security.encryption_method,
                blocs.security.encryption_level,
            )?;
            let Some(alea_serveur) = blocs.security.server_random else {
                return refus("Le serveur n'a pas fourni son aléa.");
            };
            let cle = lire_certificat(&blocs.security.server_cert)?;
            // Avant tout envoi : c'est la clé qui chiffrera l'aléa, donc tout
            // le reste, mot de passe compris.
            (self.epinglage)(&cle).map_err(Refus)?;
            self.etat = Etat::AttenteEchange(Box::new(Annonce {
                alea_serveur,
                cle,
                canal_es: blocs.network.io_channel,
                canal_messages: blocs
                    .message_channel
                    .as_ref()
                    .map(|m| m.mcs_message_channel_id),
            }));
            sortie.extend_from_slice(pdu);
            return Ok(());
        }
        let message = decode::<X224<McsMessage<'_>>>(pdu).or_else(|_| refus(ILLISIBLE))?;
        let McsMessage::SendDataIndication(donnees) = message.0 else {
            // Confirmations d'attache et de canaux, ultimatum de déconnexion :
            // MCS pur, sans en-tête de sécurité.
            sortie.extend_from_slice(pdu);
            return Ok(());
        };
        let Etat::Actif(actif) = &mut self.etat else {
            return refus("Le serveur a envoyé des données avant l'échange de clé.");
        };
        let brut = donnees.user_data.as_ref();
        if brut.len() < 4 {
            return refus(ILLISIBLE);
        }
        let drapeaux = u16::from_le_bytes([brut[0], brut[1]]);
        if drapeaux & drapeau::REDIRECTION_PKT != 0 {
            return refus(
                "Le serveur redirige la connexion, ce qu'Avash ne suit pas en sécurité RDP \
                 standard.",
            );
        }
        let clair: Vec<u8> = if drapeaux & drapeau::ENCRYPT != 0 {
            if brut.len() < 12 {
                return refus(ILLISIBLE);
            }
            let mut clair = brut[12..].to_vec();
            actif.dechiffrer(
                &brut[4..12],
                &mut clair,
                drapeaux & drapeau::SECURE_CHECKSUM != 0,
            )?;
            if drapeaux & drapeau::LICENSE_PKT == 0 {
                actif.licence_close = true;
            }
            clair
        } else if drapeaux & drapeau::LICENSE_PKT != 0 && !actif.licence_close {
            // Les PDU de licence voyagent en clair tant que le client n'a pas
            // annoncé savoir les lire chiffrés, ce que nous ne faisons pas
            // (§2.2.1.12) ; ceux du serveur ne portent rien de l'utilisateur
            // (la demande de licence du client, elle, porte son nom, voir
            // `emettre`). L'échange de
            // licence précède toute donnée de session : une fois celle-ci
            // commencée, plus rien n'est admis en clair, pas même sous ce
            // drapeau, que n'importe qui sur le réseau peut poser.
            brut[4..].to_vec()
        } else {
            return refus(
                "Le serveur a envoyé des données en clair au milieu d'une session chiffrée : \
                 connexion refusée.",
            );
        };
        if drapeaux & drapeau::LICENSE_PKT != 0 && drapeaux & drapeau::LICENSE_ENCRYPT_CS != 0 {
            actif.licence_chiffree = true;
        }
        // La redirection existe sous une seconde forme : un PDU de partage
        // de type 0x0A sur le canal d'entrée-sortie (§2.2.13.3.1). Ce mode ne
        // suit aucune redirection, sous l'une ou l'autre forme.
        const PDUTYPE_SERVER_REDIR_PKT: u8 = 0x0A;
        if drapeaux & ENTETE_GARDE_SERVEUR == 0
            && donnees.channel_id == actif.canal_es
            && clair.len() >= 4
            && clair[2] & 0x0F == PDUTYPE_SERVER_REDIR_PKT
        {
            return refus(
                "Le serveur redirige la connexion, ce qu'Avash ne suit pas en sécurité RDP \
                 standard.",
            );
        }
        let mut utile = Vec::with_capacity(clair.len() + 4);
        if drapeaux & ENTETE_GARDE_SERVEUR != 0 {
            let gardes = drapeaux & !(drapeau::ENCRYPT | drapeau::SECURE_CHECKSUM);
            utile.extend_from_slice(&gardes.to_le_bytes());
            utile.extend_from_slice(&brut[2..4]);
        }
        utile.extend_from_slice(&clair);
        let rendu = encode_vec(&X224(mcs::SendDataIndication {
            initiator_id: donnees.initiator_id,
            channel_id: donnees.channel_id,
            user_data: Cow::Owned(utile),
        }))
        .or_else(|_| refus(ILLISIBLE))?;
        sortie.extend_from_slice(&rendu);
        Ok(())
    }

    fn recevoir_fastpath(&mut self, pdu: &[u8], sortie: &mut Vec<u8>) -> Result<(), Refus> {
        const ILLISIBLE: &str = "Le serveur a envoyé un PDU fast-path illisible.";
        let Etat::Actif(actif) = &mut self.etat else {
            return refus("Le serveur a envoyé des données avant l'échange de clé.");
        };
        let (Some(&premier), Some(&l1)) = (pdu.first(), pdu.get(1)) else {
            return refus(ILLISIBLE);
        };
        let entete = if l1 & 0x80 == 0 { 2 } else { 3 };
        if premier & FASTPATH_CHIFFRE == 0 {
            return refus(
                "Le serveur a envoyé des données en clair au milieu d'une session chiffrée : \
                 connexion refusée.",
            );
        }
        if pdu.len() < entete + 8 {
            return refus(ILLISIBLE);
        }
        let mut clair = pdu[entete + 8..].to_vec();
        actif.dechiffrer(
            &pdu[entete..entete + 8],
            &mut clair,
            premier & FASTPATH_SIGNATURE_SALEE != 0,
        )?;
        actif.licence_close = true;
        entete_fastpath(
            premier & !(FASTPATH_CHIFFRE | FASTPATH_SIGNATURE_SALEE),
            clair.len(),
            sortie,
        )?;
        sortie.extend_from_slice(&clair);
        Ok(())
    }

    /// Traite un PDU entier émis par IronRDP et ajoute à `sortie` ce qui doit
    /// partir sur le fil.
    ///
    /// # Errors
    ///
    /// Refuse un PDU malformé ou trop long, et tout envoi de données avant
    /// que le serveur ait été jugé.
    pub fn emettre(&mut self, pdu: &[u8], sortie: &mut Vec<u8>) -> Result<(), Refus> {
        const ILLISIBLE: &str = "PDU sortant illisible (défaut interne).";
        if pdu.first() != Some(&0x03) {
            return self.emettre_fastpath(pdu, sortie);
        }
        if matches!(self.etat, Etat::AttenteReponse) {
            // La requête MCS initiale : rien à chiffrer encore.
            sortie.extend_from_slice(pdu);
            return Ok(());
        }
        let message = decode::<X224<McsMessage<'_>>>(pdu).or_else(|_| refus(ILLISIBLE))?;
        let McsMessage::SendDataRequest(donnees) = message.0 else {
            sortie.extend_from_slice(pdu);
            return Ok(());
        };
        if let Etat::AttenteEchange(annonce) = &self.etat {
            // Premier envoi de données (le PDU d'informations client, qui
            // porte le mot de passe) : l'échange de clé le précède.
            let chiffre = annonce.cle.chiffrer_alea(&self.alea_client);
            let mut utile = Vec::with_capacity(chiffre.len() + 8);
            utile.extend_from_slice(&drapeau::EXCHANGE_PKT.to_le_bytes());
            utile.extend_from_slice(&0u16.to_le_bytes());
            utile.extend_from_slice(&u32::try_from(chiffre.len()).unwrap_or(0).to_le_bytes());
            utile.extend_from_slice(&chiffre);
            let echange = encode_vec(&X224(mcs::SendDataRequest {
                initiator_id: donnees.initiator_id,
                channel_id: annonce.canal_es,
                user_data: Cow::Owned(utile),
            }))
            .or_else(|_| refus(ILLISIBLE))?;
            sortie.extend_from_slice(&echange);
            let cles = deriver_cles(&self.alea_client, &annonce.alea_serveur);
            self.etat = Etat::Actif(Box::new(Actif {
                cle_mac: cles.mac,
                emission: Sens::nouveau(cles.chiffrement),
                reception: Sens::nouveau(cles.dechiffrement),
                canal_es: annonce.canal_es,
                canal_messages: annonce.canal_messages,
                licence_chiffree: false,
                licence_close: false,
                trace: std::env::var_os("AVASH_RDP_STANDARD_TRACE").is_some(),
            }));
        }
        let Etat::Actif(actif) = &mut self.etat else {
            return refus(ILLISIBLE);
        };
        let brut = donnees.user_data.as_ref();
        // IronRDP pose déjà un en-tête de sécurité sur quelques PDU (infos
        // client, licence), comme sous TLS ; partout ailleurs il n'y en a
        // pas. Sur le canal d'entrée-sortie, les deux se distinguent sans
        // ambiguïté : un PDU sans en-tête y commence par un en-tête de partage
        // (§2.2.8.1.1.1.1) dont le deuxième mot, le type, n'est jamais nul,
        // alors que le deuxième mot d'un en-tête de sécurité (flagsHi) l'est
        // toujours ici. Sur le canal de messages, tout PDU porte l'en-tête.
        let entete_present = brut.len() >= 4
            && brut[2] == 0
            && brut[3] == 0
            && ((donnees.channel_id == actif.canal_es
                && u16::from_le_bytes([brut[0], brut[1]]) & ENTETE_PRESENT_CLIENT != 0)
                || Some(donnees.channel_id) == actif.canal_messages);
        let (drapeaux, clair) = if entete_present {
            (u16::from_le_bytes([brut[0], brut[1]]), &brut[4..])
        } else {
            (0, brut)
        };
        if drapeaux & drapeau::LICENSE_PKT != 0 && !actif.licence_chiffree {
            // La demande de licence part en clair tant que le serveur n'a pas
            // dit savoir la lire chiffrée (§2.2.1.12.1 ; chiffrer d'office
            // casserait les serveurs qui ne le savent pas). Elle porte le nom
            // de l'utilisateur. Ce n'est pas une fuite de plus : ce nom part
            // déjà en clair dans la requête X.224 (témoin `mstshash`), dans
            // tous les modes. xrdp ne demande pas de licence ; un Windows
            // avec serveur de licences, si.
            sortie.extend_from_slice(pdu);
            return Ok(());
        }
        let mut utile = Vec::with_capacity(clair.len() + 12);
        utile.extend_from_slice(&(drapeaux | drapeau::ENCRYPT).to_le_bytes());
        utile.extend_from_slice(&0u16.to_le_bytes());
        actif.chiffrer(clair, &mut utile);
        let rendu = encode_vec(&X224(mcs::SendDataRequest {
            initiator_id: donnees.initiator_id,
            channel_id: donnees.channel_id,
            user_data: Cow::Owned(utile),
        }))
        .or_else(|_| refus("PDU trop long pour être chiffré."))?;
        if rendu.len() > usize::from(u16::MAX) {
            return refus("PDU trop long pour être chiffré.");
        }
        sortie.extend_from_slice(&rendu);
        Ok(())
    }

    fn emettre_fastpath(&mut self, pdu: &[u8], sortie: &mut Vec<u8>) -> Result<(), Refus> {
        const ILLISIBLE: &str = "PDU fast-path sortant illisible (défaut interne).";
        let Etat::Actif(actif) = &mut self.etat else {
            return refus(ILLISIBLE);
        };
        let (Some(&premier), Some(&l1)) = (pdu.first(), pdu.get(1)) else {
            return refus(ILLISIBLE);
        };
        let entete = if l1 & 0x80 == 0 { 2 } else { 3 };
        if pdu.len() < entete || premier & (FASTPATH_CHIFFRE | FASTPATH_SIGNATURE_SALEE) != 0 {
            return refus(ILLISIBLE);
        }
        let clair = &pdu[entete..];
        entete_fastpath(premier | FASTPATH_CHIFFRE, clair.len() + 8, sortie)?;
        actif.chiffrer(clair, sortie);
        Ok(())
    }
}

impl Actif {
    /// Ajoute à `sortie` la signature de `clair` puis `clair` chiffré.
    fn chiffrer(&mut self, clair: &[u8], sortie: &mut Vec<u8>) {
        sortie.extend_from_slice(&signer(&self.cle_mac, clair, None));
        let debut = sortie.len();
        sortie.extend_from_slice(clair);
        if self.emission.appliquer(&mut sortie[debut..]) && self.trace {
            eprintln!(
                "sécurité RDP standard : clé d'émission renouvelée au paquet {}",
                self.emission.total()
            );
        }
    }

    /// Déchiffre sur place puis vérifie la signature reçue.
    fn dechiffrer(
        &mut self,
        signature: &[u8],
        donnees: &mut [u8],
        salee: bool,
    ) -> Result<(), Refus> {
        // Le sel de la signature salée est le nombre de paquets déchiffrés
        // AVANT celui-ci.
        let compteur = salee.then(|| self.reception.total());
        if self.reception.appliquer(donnees) && self.trace {
            eprintln!(
                "sécurité RDP standard : clé de réception renouvelée au paquet {}",
                self.reception.total()
            );
        }
        if egales(&signer(&self.cle_mac, donnees, compteur), signature) {
            Ok(())
        } else {
            refus(
                "Un paquet du serveur porte une signature fausse : la session chiffrée est \
                 désynchronisée ou altérée, connexion fermée.",
            )
        }
    }
}

// ---------------------------------------------------------------------------
// Le flux : le transcodeur posé sur la socket
// ---------------------------------------------------------------------------

/// Au-delà de ce volume en attente d'émission, `poll_write` fait patienter
/// l'appelant : la mémoire reste bornée face à un serveur qui ne lit plus.
const EMISSION_EN_ATTENTE_MAX: usize = 256 * 1024;

/// Une socket vue à travers le transcodeur : IronRDP y lit et y écrit comme
/// sur un canal TLS.
pub struct FluxStandard<S> {
    interne: S,
    transcodeur: Transcodeur,
    /// Octets reçus du serveur, pas encore découpés en PDU.
    recu: Vec<u8>,
    /// PDU déchiffrés, pas encore lus par IronRDP (à partir de `clair_lu`).
    clair: Vec<u8>,
    clair_lu: usize,
    /// Octets écrits par IronRDP, pas encore découpés en PDU.
    a_chiffrer: Vec<u8>,
    /// PDU chiffrés, pas encore partis (à partir de `parti`).
    a_envoyer: Vec<u8>,
    parti: usize,
    /// Un refus est définitif : il est rendu à chaque appel suivant.
    refus: Option<Refus>,
}

impl<S> FluxStandard<S> {
    pub fn nouveau(interne: S, transcodeur: Transcodeur) -> Self {
        Self {
            interne,
            transcodeur,
            recu: Vec::new(),
            clair: Vec::new(),
            clair_lu: 0,
            a_chiffrer: Vec::new(),
            a_envoyer: Vec::new(),
            parti: 0,
            refus: None,
        }
    }

    fn refuser(&mut self, r: Refus) -> io::Error {
        self.refus = Some(r.clone());
        io::Error::other(r)
    }

    fn refus_pose(&self) -> Option<io::Error> {
        self.refus.clone().map(io::Error::other)
    }
}

impl<S: AsyncWrite + Unpin> FluxStandard<S> {
    /// Pousse vers la socket ce qui attend. `Ready` quand tout est parti.
    fn vider(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.parti < self.a_envoyer.len() {
            match Pin::new(&mut self.interne).poll_write(cx, &self.a_envoyer[self.parti..]) {
                Poll::Ready(Ok(0)) => {
                    return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
                }
                Poll::Ready(Ok(n)) => self.parti += n,
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Pending => return Poll::Pending,
            }
        }
        self.a_envoyer.clear();
        self.parti = 0;
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncRead for FluxStandard<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        tampon: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let moi = self.get_mut();
        if let Some(e) = moi.refus_pose() {
            return Poll::Ready(Err(e));
        }
        // Une écriture restée en plan (socket pleine) repart d'ici aussi : la
        // boucle de session lit en permanence.
        if let Poll::Ready(Err(e)) = moi.vider(cx) {
            return Poll::Ready(Err(e));
        }
        loop {
            if moi.clair_lu < moi.clair.len() {
                let n = tampon.remaining().min(moi.clair.len() - moi.clair_lu);
                tampon.put_slice(&moi.clair[moi.clair_lu..moi.clair_lu + n]);
                moi.clair_lu += n;
                if moi.clair_lu == moi.clair.len() {
                    moi.clair.clear();
                    moi.clair_lu = 0;
                }
                return Poll::Ready(Ok(()));
            }
            match longueur_pdu(&moi.recu) {
                Err(r) => return Poll::Ready(Err(moi.refuser(r))),
                Ok(Some(longueur)) if moi.recu.len() >= longueur => {
                    let resultat = moi
                        .transcodeur
                        .recevoir(&moi.recu[..longueur], &mut moi.clair);
                    moi.recu.drain(..longueur);
                    if let Err(r) = resultat {
                        return Poll::Ready(Err(moi.refuser(r)));
                    }
                    continue;
                }
                Ok(_) => {}
            }
            let mut bloc = [0u8; 16 * 1024];
            let mut lecture = ReadBuf::new(&mut bloc);
            match Pin::new(&mut moi.interne).poll_read(cx, &mut lecture) {
                Poll::Ready(Ok(())) if lecture.filled().is_empty() => {
                    // Fin de flux : IronRDP la voit telle quelle.
                    return Poll::Ready(Ok(()));
                }
                Poll::Ready(Ok(())) => moi.recu.extend_from_slice(lecture.filled()),
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for FluxStandard<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        tampon: &[u8],
    ) -> Poll<io::Result<usize>> {
        let moi = self.get_mut();
        if let Some(e) = moi.refus_pose() {
            return Poll::Ready(Err(e));
        }
        match moi.vider(cx) {
            Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
            Poll::Pending if moi.a_envoyer.len() - moi.parti > EMISSION_EN_ATTENTE_MAX => {
                return Poll::Pending;
            }
            _ => {}
        }
        moi.a_chiffrer.extend_from_slice(tampon);
        loop {
            match longueur_pdu(&moi.a_chiffrer) {
                Err(r) => return Poll::Ready(Err(moi.refuser(r))),
                Ok(Some(longueur)) if moi.a_chiffrer.len() >= longueur => {
                    let resultat = moi
                        .transcodeur
                        .emettre(&moi.a_chiffrer[..longueur], &mut moi.a_envoyer);
                    moi.a_chiffrer.drain(..longueur);
                    if let Err(r) = resultat {
                        return Poll::Ready(Err(moi.refuser(r)));
                    }
                }
                Ok(_) => break,
            }
        }
        // Les octets sont pris : ce qui ne part pas tout de suite partira au
        // prochain appel (écriture, vidage ou lecture).
        if let Poll::Ready(Err(e)) = moi.vider(cx) {
            return Poll::Ready(Err(e));
        }
        Poll::Ready(Ok(tampon.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let moi = self.get_mut();
        if let Some(e) = moi.refus_pose() {
            return Poll::Ready(Err(e));
        }
        match moi.vider(cx) {
            Poll::Ready(Ok(())) => Pin::new(&mut moi.interne).poll_flush(cx),
            autre => autre,
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let moi = self.get_mut();
        match moi.vider(cx) {
            Poll::Ready(Ok(())) | Poll::Ready(Err(_)) => {
                Pin::new(&mut moi.interne).poll_shutdown(cx)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironrdp::pdu::gcc::{
        ConferenceCreateResponse, RdpVersion, ServerCoreData, ServerCoreOptionalData,
        ServerGccBlocks, ServerNetworkData, ServerSecurityData,
    };

    fn hexa(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    fn seize(s: &str) -> [u8; 16] {
        hexa(s).try_into().unwrap()
    }

    /// Aléas des vecteurs de référence : 00..1f côté client, 80..9f côté
    /// serveur. Les valeurs attendues ont été calculées à part, par une
    /// transcription directe des formules de la spécification en Python
    /// (hashlib), puis confirmées par le fait que le xrdp 0.9.21 du
    /// conteneur `standard` déchiffre ce que ce module chiffre.
    fn aleas() -> ([u8; 32], [u8; 32]) {
        let mut c = [0u8; 32];
        let mut s = [0u8; 32];
        for i in 0..32u8 {
            c[usize::from(i)] = i;
            s[usize::from(i)] = 0x80 + i;
        }
        (c, s)
    }

    /// Module RSA de 512 bits et exposant privé de l'exemple de la
    /// spécification (MS-RDPBCGR §4.8, « Java Code to Encrypt and Decrypt a
    /// Sample Client Random »), petit-boutiens comme sur le fil. Une paire
    /// publiée, qui ne protège rien : elle permet aux tests de jouer le
    /// serveur.
    const MODULE_SPEC: [u8; 64] = [
        0x37, 0xa8, 0x70, 0xfe, 0x9a, 0xb9, 0xa8, 0x54, 0xcb, 0x98, 0x79, 0x44, 0x7a, 0xb9, 0xeb,
        0x38, 0x06, 0xea, 0x26, 0xa1, 0x47, 0xea, 0x19, 0x70, 0x5d, 0xf3, 0x52, 0x88, 0x70, 0x21,
        0xb5, 0x9e, 0x50, 0xb4, 0xe1, 0xf5, 0x1a, 0xd8, 0x2d, 0x51, 0x4d, 0x1a, 0xad, 0x79, 0x7c,
        0x89, 0x46, 0xb0, 0xcc, 0x66, 0x74, 0x02, 0xd8, 0x28, 0x5d, 0x9d, 0xd7, 0xca, 0xfc, 0x60,
        0x0f, 0x38, 0xf9, 0xb3,
    ];
    const D_SPEC: [u8; 64] = [
        0xc1, 0x07, 0xe7, 0xd4, 0xd3, 0x38, 0x8d, 0x36, 0xf5, 0x9e, 0x8b, 0x96, 0x0d, 0x55, 0x65,
        0x08, 0x28, 0x25, 0xa3, 0x2e, 0xc7, 0x68, 0xd6, 0x44, 0x85, 0x2d, 0x32, 0xf6, 0x72, 0xa8,
        0x9b, 0xba, 0x5e, 0x82, 0x82, 0xf0, 0x5c, 0x0c, 0xeb, 0x6b, 0x12, 0x6a, 0xa7, 0x45, 0x15,
        0xce, 0x41, 0xe0, 0x03, 0xe5, 0xe6, 0x6d, 0xdf, 0xfd, 0x58, 0x61, 0x0b, 0x07, 0xa4, 0x7b,
        0xb3, 0xf3, 0x71, 0x94,
    ];

    fn cle_spec() -> CleRsa {
        CleRsa {
            module: MODULE_SPEC.to_vec(),
            exposant: vec![1, 0, 1],
        }
    }

    /// Ce que fait le serveur de l'aléa chiffré : RSA brut avec l'exposant
    /// privé.
    fn dechiffrer_alea(chiffre: &[u8]) -> [u8; 32] {
        let n = BigUint::from_bytes_le(&MODULE_SPEC);
        let d = BigUint::from_bytes_le(&D_SPEC);
        let mut clair = BigUint::from_bytes_le(chiffre).modpow(&d, &n).to_bytes_le();
        clair.resize(32, 0);
        clair.try_into().unwrap()
    }

    /// Certificat propriétaire (§2.2.1.4.3.1.1) autour d'une clé.
    fn certificat_proprietaire(module: &[u8], exposant: u32) -> Vec<u8> {
        let mut c = Vec::new();
        for v in [1u32, 1, 1] {
            c.extend_from_slice(&v.to_le_bytes());
        }
        let taille_cle = u32::try_from(module.len() + 8).unwrap();
        c.extend_from_slice(&0x0006u16.to_le_bytes());
        c.extend_from_slice(&u16::try_from(20 + module.len() + 8).unwrap().to_le_bytes());
        c.extend_from_slice(&0x3141_5352u32.to_le_bytes());
        c.extend_from_slice(&taille_cle.to_le_bytes());
        c.extend_from_slice(&u32::try_from(module.len() * 8).unwrap().to_le_bytes());
        c.extend_from_slice(&u32::try_from(module.len() - 1).unwrap().to_le_bytes());
        c.extend_from_slice(&exposant.to_le_bytes());
        c.extend_from_slice(module);
        c.extend_from_slice(&[0; 8]);
        c.extend_from_slice(&0x0008u16.to_le_bytes());
        c.extend_from_slice(&72u16.to_le_bytes());
        c.extend_from_slice(&[0; 72]);
        c
    }

    const CANAL_ES: u16 = 1003;
    const CANAL_VIRTUEL: u16 = 1004;
    const UTILISATEUR: u16 = 1007;

    /// Réponse MCS d'un serveur (§2.2.1.4), avec le bloc de sécurité voulu.
    fn reponse_mcs(
        methode: EncryptionMethod,
        niveau: EncryptionLevel,
        alea: Option<[u8; 32]>,
        certificat: Vec<u8>,
    ) -> Vec<u8> {
        let blocs = ServerGccBlocks {
            core: ServerCoreData {
                version: RdpVersion(0x0008_0004),
                optional_data: ServerCoreOptionalData::default(),
            },
            network: ServerNetworkData {
                channel_ids: vec![CANAL_VIRTUEL],
                io_channel: CANAL_ES,
            },
            security: ServerSecurityData {
                encryption_method: methode,
                encryption_level: niveau,
                server_random: alea,
                server_cert: certificat,
            },
            message_channel: None,
            multi_transport_channel: None,
        };
        let reponse = mcs::ConnectResponse {
            conference_create_response: ConferenceCreateResponse::new(1002, blocs).unwrap(),
            called_connect_id: 0,
            domain_parameters: mcs::DomainParameters::target(),
        };
        encode_vec(&X224(X224Data {
            data: Cow::Owned(encode_vec(&reponse).unwrap()),
        }))
        .unwrap()
    }

    fn reponse_ordinaire() -> Vec<u8> {
        reponse_mcs(
            EncryptionMethod::BIT_128,
            EncryptionLevel::High,
            Some(aleas().1),
            certificat_proprietaire(&MODULE_SPEC, 0x0001_0001),
        )
    }

    fn transcodeur() -> Transcodeur {
        Transcodeur::nouveau(aleas().0, Box::new(|_| Ok(())))
    }

    fn requete(canal: u16, utile: &[u8]) -> Vec<u8> {
        encode_vec(&X224(mcs::SendDataRequest {
            initiator_id: UTILISATEUR,
            channel_id: canal,
            user_data: Cow::Borrowed(utile),
        }))
        .unwrap()
    }

    fn indication(canal: u16, utile: &[u8]) -> Vec<u8> {
        encode_vec(&X224(mcs::SendDataIndication {
            initiator_id: 1002,
            channel_id: canal,
            user_data: Cow::Borrowed(utile),
        }))
        .unwrap()
    }

    fn utile_de_requete(pdu: &[u8]) -> (u16, Vec<u8>) {
        let m = decode::<X224<McsMessage<'_>>>(pdu).unwrap();
        let McsMessage::SendDataRequest(d) = m.0 else {
            panic!("requête d'envoi attendue");
        };
        (d.channel_id, d.user_data.into_owned())
    }

    fn utile_d_indication(pdu: &[u8]) -> (u16, Vec<u8>) {
        let m = decode::<X224<McsMessage<'_>>>(pdu).unwrap();
        let McsMessage::SendDataIndication(d) = m.0 else {
            panic!("indication de données attendue");
        };
        (d.channel_id, d.user_data.into_owned())
    }

    /// Découpe une suite de PDU.
    fn decouper(mut o: &[u8]) -> Vec<Vec<u8>> {
        let mut pdus = Vec::new();
        while !o.is_empty() {
            let n = longueur_pdu(o).unwrap().unwrap();
            pdus.push(o[..n].to_vec());
            o = &o[n..];
        }
        pdus
    }

    /// Le serveur d'en face, réduit à sa cryptographie.
    struct Serveur {
        mac: [u8; 16],
        emission: Sens,
        reception: Sens,
    }

    impl Serveur {
        fn depuis_l_echange(pdu: &[u8]) -> Self {
            let (canal, utile) = utile_de_requete(pdu);
            assert_eq!(
                canal, CANAL_ES,
                "l'échange part sur le canal d'entrée-sortie"
            );
            assert_eq!(
                &utile[..4],
                &[0x01, 0, 0, 0],
                "drapeau SEC_EXCHANGE_PKT seul"
            );
            let taille = u32::from_le_bytes(utile[4..8].try_into().unwrap()) as usize;
            assert_eq!(taille, MODULE_SPEC.len() + 8);
            assert_eq!(utile.len(), 8 + taille);
            assert_eq!(&utile[8 + 64..], &[0; 8], "huit octets nuls de remplissage");
            let alea_client = dechiffrer_alea(&utile[8..8 + 64]);
            assert_eq!(
                alea_client,
                aleas().0,
                "le serveur retrouve l'aléa du client"
            );
            let cles = deriver_cles(&alea_client, &aleas().1);
            Self {
                mac: cles.mac,
                // Le serveur chiffre avec la clé de déchiffrement du client.
                emission: Sens::nouveau(cles.dechiffrement),
                reception: Sens::nouveau(cles.chiffrement),
            }
        }

        /// Déchiffre et vérifie ce que le client a émis après un en-tête.
        fn lire(&mut self, signe_et_chiffre: &[u8]) -> Vec<u8> {
            let mut clair = signe_et_chiffre[8..].to_vec();
            self.reception.appliquer(&mut clair);
            assert_eq!(
                signer(&self.mac, &clair, None),
                signe_et_chiffre[..8],
                "signature du client"
            );
            clair
        }

        fn sceller(&mut self, clair: &[u8], salee: bool) -> Vec<u8> {
            let mut o = signer(&self.mac, clair, salee.then(|| self.emission.total())).to_vec();
            let debut = o.len();
            o.extend_from_slice(clair);
            self.emission.appliquer(&mut o[debut..]);
            o
        }

        fn indication(&mut self, canal: u16, drapeaux: u16, clair: &[u8]) -> Vec<u8> {
            let salee = drapeaux & drapeau::SECURE_CHECKSUM != 0;
            let mut utile = (drapeaux | drapeau::ENCRYPT).to_le_bytes().to_vec();
            utile.extend_from_slice(&[0, 0]);
            utile.extend_from_slice(&self.sceller(clair, salee));
            indication(canal, &utile)
        }

        fn fastpath(&mut self, clair: &[u8], salee: bool) -> Vec<u8> {
            let scelle = self.sceller(clair, salee);
            let mut o = Vec::new();
            let premier = FASTPATH_CHIFFRE | if salee { FASTPATH_SIGNATURE_SALEE } else { 0 };
            entete_fastpath(premier, scelle.len(), &mut o).unwrap();
            o.extend_from_slice(&scelle);
            o
        }
    }

    /// PDU d'informations client tel qu'IronRDP l'émet : en-tête de sécurité
    /// `SEC_INFO_PKT`, puis le contenu (ici quelconque).
    fn infos_client() -> Vec<u8> {
        let mut utile = vec![0x40, 0, 0, 0];
        utile.extend_from_slice(b"identifiants de l'utilisateur");
        requete(CANAL_ES, &utile)
    }

    /// Mène le transcodeur jusqu'à la session chiffrée.
    fn etablir() -> (Transcodeur, Serveur) {
        let mut t = transcodeur();
        let mut recu = Vec::new();
        t.recevoir(&reponse_ordinaire(), &mut recu).unwrap();
        let mut emis = Vec::new();
        t.emettre(&infos_client(), &mut emis).unwrap();
        let pdus = decouper(&emis);
        let mut serveur = Serveur::depuis_l_echange(&pdus[0]);
        // Le serveur lit les informations client : premier paquet chiffré.
        let (_, utile) = utile_de_requete(&pdus[1]);
        serveur.lire(&utile[4..]);
        (t, serveur)
    }

    // ---- primitives ----

    #[test]
    fn rc4_suit_les_vecteurs_de_la_rfc_6229() {
        let mut flux = [0u8; 16];
        Rc4::nouveau(&[1, 2, 3, 4, 5]).appliquer(&mut flux);
        assert_eq!(flux.to_vec(), hexa("b2396305f03dc027ccc3524a0a1118a8"));
        let cle: Vec<u8> = (1..=16).collect();
        let mut flux = [0u8; 16];
        Rc4::nouveau(&cle).appliquer(&mut flux);
        assert_eq!(flux.to_vec(), hexa("9ac7cc9a609d1ef7b2932899cde41b97"));
    }

    #[test]
    fn rc4_chiffre_puis_dechiffre() {
        let clair = b"un paquet RDP quelconque".to_vec();
        let mut o = clair.clone();
        Rc4::nouveau(b"0123456789abcdef").appliquer(&mut o);
        assert_ne!(o, clair);
        Rc4::nouveau(b"0123456789abcdef").appliquer(&mut o);
        assert_eq!(o, clair);
        // Une clé vide ne fait pas paniquer (division par zéro évitée).
        Rc4::nouveau(&[]).appliquer(&mut o);
    }

    /// MS-RDPBCGR §4.8 : l'aléa d'exemple, chiffré par la clé publique de 512
    /// bits de l'exemple, se déchiffre par son exposant privé.
    #[test]
    fn l_alea_chiffre_se_dechiffre_par_la_cle_privee_de_la_specification() {
        let mut alea = [0u8; 32];
        alea[0] = 0xff;
        alea[1] = 0xee;
        alea[31] = 0xff;
        let chiffre = cle_spec().chiffrer_alea(&alea);
        assert_eq!(
            chiffre.len(),
            64 + 8,
            "taille du module plus huit octets nuls"
        );
        assert_eq!(&chiffre[64..], &[0; 8]);
        assert_ne!(&chiffre[..32], &alea[..], "l'aléa ne part pas en clair");
        assert_eq!(dechiffrer_alea(&chiffre[..64]), alea);
    }

    #[test]
    fn les_cles_de_session_suivent_la_specification() {
        let (c, s) = aleas();
        let cles = deriver_cles(&c, &s);
        assert_eq!(cles.mac, seize("67a9be9347180b6a49918713db69f2c5"));
        assert_eq!(
            cles.dechiffrement,
            seize("4574ee59314b292dc2fbd69d00aa7331")
        );
        assert_eq!(cles.chiffrement, seize("818177cb8ddc9011780552cb3d140abb"));
    }

    #[test]
    fn la_signature_suit_la_specification_salee_ou_non() {
        let (c, s) = aleas();
        let mac = deriver_cles(&c, &s).mac;
        let donnees = b"Avash, securite RDP standard";
        assert_eq!(
            signer(&mac, donnees, None).to_vec(),
            hexa("b58a7ce65cfa8d12")
        );
        assert_eq!(
            signer(&mac, donnees, Some(7)).to_vec(),
            hexa("5e0c7b72de7ab6b3")
        );
    }

    #[test]
    fn la_cle_se_renouvelle_selon_la_specification() {
        let (c, s) = aleas();
        let cle = deriver_cles(&c, &s).chiffrement;
        assert_eq!(
            renouveler_cle(&cle, &cle),
            seize("1c9b61d5eab51e57d20cc5aaa3dac495")
        );
    }

    /// §5.3.7.1 : la clé change avant le 4097e paquet, pas avant ni après.
    /// Les paquets 0, 4095, 4096 et 4097 sont comparés à la référence.
    #[test]
    fn la_cle_est_renouvelee_tous_les_4096_paquets() {
        let (c, s) = aleas();
        let mut sens = Sens::nouveau(deriver_cles(&c, &s).chiffrement);
        let attendus = [
            (0u32, "bf5b6bd0"),
            (4095, "af3387ac"),
            (4096, "a800ca4c"),
            (4097, "4f500e00"),
        ];
        for n in 0..4098u32 {
            let b = n.to_le_bytes();
            let mut paquet = [b[0], b[1], 0xAA, 0x55];
            sens.appliquer(&mut paquet);
            if let Some((_, h)) = attendus.iter().find(|(i, _)| *i == n) {
                assert_eq!(paquet.to_vec(), hexa(h), "paquet {n}");
            }
        }
        assert_eq!(sens.total(), 4098);
    }

    /// Les clés de session, la table RC4 (qui les vaut), l'état de chaque sens
    /// et le transcodeur, qui tient l'aléa client, sont effacés de la mémoire
    /// à leur libération.
    /// La sonde dit si le type porte `ZeroizeOnDrop` ; l'effacement lui-même
    /// se vérifie sur les valeurs.
    #[test]
    fn les_cles_de_session_et_l_etat_rc4_sont_effaces_a_la_liberation() {
        use std::marker::PhantomData;
        struct Sonde<T>(PhantomData<T>);
        // Repli de la sonde : il ne sert que pour un type SANS effacement,
        // c'est-à-dire quand ce test doit rougir.
        #[allow(dead_code)]
        trait SansEffacement {
            fn efface(&self) -> bool {
                false
            }
        }
        impl<T> SansEffacement for Sonde<T> {}
        impl<T: zeroize::ZeroizeOnDrop> Sonde<T> {
            fn efface(&self) -> bool {
                true
            }
        }
        assert!(Sonde::<Cles>(PhantomData).efface(), "Cles");
        assert!(Sonde::<Rc4>(PhantomData).efface(), "Rc4");
        assert!(Sonde::<Sens>(PhantomData).efface(), "Sens");
        assert!(Sonde::<Transcodeur>(PhantomData).efface(), "Transcodeur");
        assert!(Sonde::<Actif>(PhantomData).efface(), "session établie");

        // Et l'effacement efface : clés, table RC4, état d'un sens.
        use zeroize::Zeroize as _;
        let (c, s) = aleas();
        let mut cles = deriver_cles(&c, &s);
        let mut sens = Sens::nouveau(cles.chiffrement);
        let mut rc4 = Rc4::nouveau(&cles.mac);
        cles.zeroize();
        assert_eq!(
            (cles.mac, cles.chiffrement, cles.dechiffrement),
            ([0; 16], [0; 16], [0; 16])
        );
        sens.zeroize();
        assert_eq!(
            (sens.initiale, sens.courante, sens.rc4.s),
            ([0; 16], [0; 16], [0; 256])
        );
        rc4.zeroize();
        assert_eq!(rc4.s, [0; 256]);
    }

    // ---- certificats ----

    #[test]
    fn le_certificat_proprietaire_rend_sa_cle() {
        let cle = lire_certificat(&certificat_proprietaire(&MODULE_SPEC, 0x0001_0001)).unwrap();
        assert_eq!(cle, cle_spec());
        assert_eq!(cle.bits(), 512);
    }

    /// Certificat authentique d'un xrdp 0.9.21.1 (Debian 12) : celui du
    /// conteneur `conformite/Containerfile.standard` (`security_layer=rdp`),
    /// relevé sur le fil dans sa réponse MCS, qui le porte en clair. C'est la
    /// clé que le paquet a générée à la construction de l'image
    /// (`/etc/xrdp/rsakeys.ini`) : 2048 bits, exposant 65537.
    #[test]
    fn le_certificat_d_un_vrai_xrdp_rend_une_cle_de_2048_bits() {
        let cle =
            lire_certificat(include_bytes!("securite_standard_certificat_xrdp_test.bin")).unwrap();
        assert_eq!(cle.module.len(), 256);
        assert_eq!(cle.exposant, [1, 0, 1]);
        assert_eq!(cle.bits(), 2048);
    }

    /// Chaîne X.509 à la forme de celle d'un serveur de terminaux Windows,
    /// fabriquée par `scripts/certificats-de-test.sh` sous des noms fictifs (une autorité
    /// `CN=autorite.essai.invalid` qui signe `CN=essai.invalid`, clés de
    /// 2048 bits), version marquée « temporaire » et seize octets de
    /// remplissage final : le dernier certificat porte la clé, sous
    /// l'identifiant d'algorithme inhabituel de ces serveurs
    /// (`shaWithRSAEncryption`, 1.3.14.3.2.15, à la place de `rsaEncryption`),
    /// que la lecture doit ignorer.
    #[test]
    fn la_chaine_x509_rend_la_cle_du_dernier_certificat() {
        let cle =
            lire_certificat(include_bytes!("securite_standard_chaine_x509_test.bin")).unwrap();
        assert_eq!(cle.module.len(), 256, "clé RSA de 2048 bits");
        assert_eq!(cle.exposant, [1, 0, 1]);
        assert_eq!(
            cle.module[0] & 1,
            1,
            "module impair, donc bien petit-boutien"
        );
    }

    /// Entrée hostile : tronqué à n'importe quelle longueur, un certificat est
    /// refusé sans panique.
    #[test]
    fn un_certificat_tronque_est_refuse_sans_panique() {
        // Jusqu'à la fin du module ; au-delà, seuls manquent le remplissage
        // et la signature, que rien ne lit.
        let fixtures: [(&[u8], usize); 3] = [
            (&certificat_proprietaire(&MODULE_SPEC, 0x0001_0001), 100),
            (
                include_bytes!("securite_standard_certificat_xrdp_test.bin"),
                292,
            ),
            (
                include_bytes!("securite_standard_chaine_x509_test.bin"),
                include_bytes!("securite_standard_chaine_x509_test.bin").len() - 16,
            ),
        ];
        for (f, fin) in fixtures {
            for n in 0..fin {
                assert!(lire_certificat(&f[..n]).is_err(), "tronqué à {n} octets");
            }
        }
    }

    #[test]
    fn une_cle_hors_bornes_ou_degeneree_est_refusee() {
        // Version inconnue.
        let mut c = certificat_proprietaire(&MODULE_SPEC, 0x0001_0001);
        c[0] = 3;
        assert!(lire_certificat(&c)
            .unwrap_err()
            .0
            .contains("forme inconnue"));
        // Clé de 256 bits.
        let r = lire_certificat(&certificat_proprietaire(&MODULE_SPEC[32..], 0x0001_0001));
        assert!(r.unwrap_err().0.contains("256 bits"));
        // Exposant 1 : l'aléa partirait en clair.
        assert!(lire_certificat(&certificat_proprietaire(&MODULE_SPEC, 1)).is_err());
        // Exposant pair, module pair.
        assert!(lire_certificat(&certificat_proprietaire(&MODULE_SPEC, 4)).is_err());
        let mut pair = MODULE_SPEC;
        pair[0] &= 0xFE;
        assert!(lire_certificat(&certificat_proprietaire(&pair, 0x0001_0001)).is_err());
        // Longueur de clé annoncée plus petite que son remplissage.
        let mut c = certificat_proprietaire(&MODULE_SPEC, 0x0001_0001);
        c[20..24].copy_from_slice(&4u32.to_le_bytes());
        assert!(lire_certificat(&c).is_err());
        // Démesuré.
        assert!(lire_certificat(&vec![0; CERTIFICAT_MAX + 1]).is_err());
    }

    // ---- jugement du chiffrement ----

    #[test]
    fn seul_rc4_a_128_bits_dans_les_deux_sens_est_accepte() {
        use EncryptionLevel as N;
        use EncryptionMethod as M;
        assert!(juger_chiffrement(M::BIT_128, N::High).is_ok());
        assert!(juger_chiffrement(M::BIT_128, N::ClientCompatible).is_ok());
        let refus = |m, n| juger_chiffrement(m, n).unwrap_err().0;
        assert!(refus(M::BIT_40, N::Low).contains("40 bits"));
        assert!(refus(M::BIT_40, N::ClientCompatible).contains("40 bits"));
        assert!(refus(M::BIT_56, N::ClientCompatible).contains("56 bits"));
        assert!(refus(M::empty(), N::None).contains("crypt_level=none"));
        assert!(refus(M::BIT_128, N::None).contains("en clair"));
        assert!(refus(M::FIPS, N::Fips).contains("FIPS"));
        assert!(refus(M::BIT_128, N::Low).contains("ne chiffre pas ce qu'il envoie"));
        assert!(refus(M::BIT_128 | M::BIT_40, N::High).contains("inconnue"));
        // Chaque refus dit quoi régler.
        assert!(refus(M::BIT_40, N::Low).contains("crypt_level=high"));
    }

    // ---- transcodeur ----

    #[test]
    fn la_reponse_mcs_passe_intacte_et_l_echange_precede_les_identifiants() {
        let mut t = transcodeur();
        let reponse = reponse_ordinaire();
        let mut recu = Vec::new();
        t.recevoir(&reponse, &mut recu).unwrap();
        assert_eq!(recu, reponse, "IronRDP doit lire la réponse telle quelle");
        assert!(!t.actif());

        let mut emis = Vec::new();
        t.emettre(&infos_client(), &mut emis).unwrap();
        assert!(t.actif());
        let pdus = decouper(&emis);
        assert_eq!(pdus.len(), 2, "échange de clé, puis informations client");
        let mut serveur = Serveur::depuis_l_echange(&pdus[0]);
        let (canal, utile) = utile_de_requete(&pdus[1]);
        assert_eq!(canal, CANAL_ES);
        assert_eq!(&utile[..4], &[0x48, 0, 0, 0], "SEC_INFO_PKT | SEC_ENCRYPT");
        assert!(
            !utile.windows(12).any(|f| f == b"identifiants"),
            "les identifiants ne partent pas en clair"
        );
        assert_eq!(serveur.lire(&utile[4..]), b"identifiants de l'utilisateur");
    }

    #[test]
    fn rien_ne_part_tant_que_la_reponse_du_serveur_n_est_pas_jugee() {
        let mut t = transcodeur();
        let mut emis = Vec::new();
        // La requête MCS initiale passe (elle n'est pas un envoi de données)…
        let erection = hexa("0300000c02f0800400010001");
        t.emettre(&erection, &mut emis).unwrap();
        assert_eq!(emis, erection);
        // … mais un envoi de données, jamais : il n'y a pas encore de clé.
        let mut t = transcodeur();
        let mut recu = Vec::new();
        assert!(t
            .recevoir(&indication(CANAL_ES, &[0; 8]), &mut recu)
            .is_err());
    }

    #[test]
    fn un_chiffrement_faible_annonce_par_le_serveur_arrete_tout() {
        let cert = certificat_proprietaire(&MODULE_SPEC, 0x0001_0001);
        for (methode, niveau, mot) in [
            (EncryptionMethod::BIT_40, EncryptionLevel::Low, "40 bits"),
            (
                EncryptionMethod::BIT_40,
                EncryptionLevel::ClientCompatible,
                "40 bits",
            ),
            (
                EncryptionMethod::BIT_56,
                EncryptionLevel::ClientCompatible,
                "56 bits",
            ),
            (EncryptionMethod::FIPS, EncryptionLevel::Fips, "FIPS"),
        ] {
            let mut t = transcodeur();
            let mut recu = Vec::new();
            let r = t.recevoir(
                &reponse_mcs(methode, niveau, Some(aleas().1), cert.clone()),
                &mut recu,
            );
            assert!(r.unwrap_err().0.contains(mot), "{mot}");
            assert!(recu.is_empty(), "rien n'est rendu à IronRDP");
        }
        // Aucun chiffrement (xrdp `crypt_level=none`).
        let mut t = transcodeur();
        let r = t.recevoir(
            &reponse_mcs(
                EncryptionMethod::empty(),
                EncryptionLevel::None,
                None,
                Vec::new(),
            ),
            &mut Vec::new(),
        );
        assert!(r.unwrap_err().0.contains("en clair"));
    }

    #[test]
    fn une_cle_refusee_par_l_epinglage_arrete_tout_avant_tout_envoi() {
        let vue = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let copie = vue.clone();
        let mut t = Transcodeur::nouveau(
            aleas().0,
            Box::new(move |cle| {
                copie
                    .lock()
                    .unwrap()
                    .extend_from_slice(&cle.octets_epingles());
                Err("clé changée".to_owned())
            }),
        );
        let r = t.recevoir(&reponse_ordinaire(), &mut Vec::new());
        assert_eq!(r.unwrap_err().0, "clé changée");
        assert_eq!(*vue.lock().unwrap(), cle_spec().octets_epingles());
        // Le transcodeur reste hors session : les identifiants ne partent pas.
        assert!(t.emettre(&infos_client(), &mut Vec::new()).is_err() || !t.actif());
        assert!(!t.actif());
    }

    #[test]
    fn deux_cles_differentes_ne_s_epinglent_pas_pareil() {
        let a = cle_spec();
        let mut b = cle_spec();
        b.module[5] ^= 1;
        assert_ne!(a.octets_epingles(), b.octets_epingles());
        let mut c = cle_spec();
        c.exposant = vec![3];
        assert_ne!(a.octets_epingles(), c.octets_epingles());
    }

    #[test]
    fn les_donnees_ordinaires_recoivent_un_en_tete_et_sont_chiffrees() {
        let (mut t, mut serveur) = etablir();
        // Un PDU de partage (longueur, type 0x0017…) sur le canal
        // d'entrée-sortie : IronRDP l'émet sans en-tête de sécurité.
        let partage = [
            0x10, 0x00, 0x17, 0x00, 0xEF, 0x03, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10,
        ];
        // Un canal virtuel dont les quatre premiers octets valent 0x40 : ce
        // n'est PAS un en-tête de sécurité, tout doit être chiffré.
        let virtuel = [0x40, 0, 0, 0, 3, 0, 0, 0, 9, 9, 9, 9];
        for (canal, clair) in [(CANAL_ES, &partage[..]), (CANAL_VIRTUEL, &virtuel[..])] {
            let mut emis = Vec::new();
            t.emettre(&requete(canal, clair), &mut emis).unwrap();
            let (c, utile) = utile_de_requete(&emis);
            assert_eq!(c, canal);
            assert_eq!(&utile[..4], &[0x08, 0, 0, 0], "SEC_ENCRYPT seul");
            assert_eq!(serveur.lire(&utile[4..]), clair);
        }
    }

    #[test]
    fn la_licence_du_serveur_arrive_en_clair_avec_son_en_tete() {
        let (mut t, _) = etablir();
        // xrdp : SEC_LICENSE_PKT | SEC_LICENSE_ENCRYPT_CS, non chiffré.
        let mut utile = vec![0x80, 0x02, 0, 0];
        utile.extend_from_slice(&[0xFF, 0x03, 0x10, 0x00, 7, 0, 0, 0]);
        let mut recu = Vec::new();
        t.recevoir(&indication(CANAL_ES, &utile), &mut recu)
            .unwrap();
        let (_, rendu) = utile_d_indication(&recu);
        assert_eq!(rendu, utile, "en-tête de sécurité gardé, contenu intact");

        // Le serveur a demandé des PDU de licence chiffrés : celui du client
        // l'est désormais, en-tête conservé.
        let mut licence = vec![0x80, 0, 0, 0];
        licence.extend_from_slice(b"reponse de licence");
        let mut emis = Vec::new();
        t.emettre(&requete(CANAL_ES, &licence), &mut emis).unwrap();
        let (_, utile) = utile_de_requete(&emis);
        assert_eq!(&utile[..2], &[0x88, 0x00], "SEC_LICENSE_PKT | SEC_ENCRYPT");
    }

    /// Le drapeau de licence n'est pas un passe-droit : n'importe qui sur le
    /// réseau peut le poser. Du clair n'est admis qu'avant la première
    /// donnée chiffrée du serveur, là où se tient l'échange de licence.
    #[test]
    fn un_pdu_de_licence_en_clair_apres_le_debut_de_la_session_est_refuse() {
        let (mut t, mut serveur) = etablir();
        let licence = indication(CANAL_ES, &[0x80, 0, 0, 0, 0xFF, 0x03, 0x10, 0, 7, 0, 0, 0]);
        // Avant toute donnée chiffrée : admis, autant de fois qu'il le faut.
        t.recevoir(&licence, &mut Vec::new()).unwrap();
        t.recevoir(&licence, &mut Vec::new()).unwrap();
        // Une licence chiffrée ne clôt pas l'échange…
        let chiffree = serveur.indication(CANAL_ES, drapeau::LICENSE_PKT, b"licence");
        t.recevoir(&chiffree, &mut Vec::new()).unwrap();
        t.recevoir(&licence, &mut Vec::new()).unwrap();
        // … la première donnée de session, si.
        let donnees = serveur.indication(CANAL_ES, 0, b"demande d'activation");
        t.recevoir(&donnees, &mut Vec::new()).unwrap();
        let r = t.recevoir(&licence, &mut Vec::new());
        assert!(r.unwrap_err().0.contains("en clair"));
    }

    #[test]
    fn la_licence_du_client_reste_en_clair_si_le_serveur_ne_demande_rien() {
        let (mut t, _) = etablir();
        let mut licence = vec![0x80, 0, 0, 0];
        licence.extend_from_slice(b"reponse de licence");
        let pdu = requete(CANAL_ES, &licence);
        let mut emis = Vec::new();
        t.emettre(&pdu, &mut emis).unwrap();
        assert_eq!(emis, pdu);
    }

    #[test]
    fn les_donnees_du_serveur_sont_dechiffrees_et_rendues_sans_en_tete() {
        let (mut t, mut serveur) = etablir();
        let clair = b"mise a jour graphique ou canal virtuel";
        for (canal, drapeaux) in [
            (CANAL_ES, 0),
            (CANAL_VIRTUEL, 0),
            // Signature salée par le compteur (SEC_SECURE_CHECKSUM).
            (CANAL_ES, drapeau::SECURE_CHECKSUM),
        ] {
            let mut recu = Vec::new();
            t.recevoir(&serveur.indication(canal, drapeaux, clair), &mut recu)
                .unwrap();
            let (c, rendu) = utile_d_indication(&recu);
            assert_eq!(c, canal);
            assert_eq!(rendu, clair, "ni en-tête ni signature");
        }
    }

    #[test]
    fn le_fast_path_est_transcode_dans_les_deux_sens() {
        let (mut t, mut serveur) = etablir();
        // Sortie du serveur, courte puis longue (longueur sur deux octets),
        // signature ordinaire puis salée.
        for (taille, salee) in [(10usize, false), (300, true), (118, false), (0x7000, false)] {
            let clair: Vec<u8> = (0..taille).map(|i| (i % 251) as u8).collect();
            let mut recu = Vec::new();
            t.recevoir(&serveur.fastpath(&clair, salee), &mut recu)
                .unwrap();
            assert_eq!(recu[0] & 0xC0, 0, "drapeaux de chiffrement retirés");
            assert_eq!(longueur_pdu(&recu).unwrap(), Some(recu.len()));
            let entete = if recu[1] & 0x80 == 0 { 2 } else { 3 };
            assert_eq!(&recu[entete..], &clair[..], "taille {taille}");
        }
        // Entrée du client : un événement, en-tête d'un octet de longueur.
        for taille in [5usize, 117, 118, 200] {
            let clair: Vec<u8> = (0..taille).map(|i| (i % 7) as u8).collect();
            let mut pdu = Vec::new();
            entete_fastpath(0x04, clair.len(), &mut pdu).unwrap();
            pdu.extend_from_slice(&clair);
            let mut emis = Vec::new();
            t.emettre(&pdu, &mut emis).unwrap();
            assert_eq!(emis[0], 0x04 | FASTPATH_CHIFFRE, "FASTPATH_INPUT_ENCRYPTED");
            assert_eq!(longueur_pdu(&emis).unwrap(), Some(emis.len()));
            let entete = if emis[1] & 0x80 == 0 { 2 } else { 3 };
            assert_eq!(serveur.lire(&emis[entete..]), clair, "taille {taille}");
        }
    }

    /// Le renouvellement de clé, vu de bout en bout : 4200 paquets dans
    /// chaque sens, le client et le serveur restent d'accord.
    #[test]
    fn la_session_survit_au_renouvellement_des_cles_dans_les_deux_sens() {
        let (mut t, mut serveur) = etablir();
        for n in 0..4200u32 {
            let clair = n.to_le_bytes();
            let mut recu = Vec::new();
            t.recevoir(&serveur.fastpath(&clair, n % 2 == 0), &mut recu)
                .unwrap_or_else(|e| panic!("réception {n} : {e}"));
            assert_eq!(&recu[2..], &clair);
            let mut pdu = Vec::new();
            entete_fastpath(0x04, 4, &mut pdu).unwrap();
            pdu.extend_from_slice(&clair);
            let mut emis = Vec::new();
            t.emettre(&pdu, &mut emis).unwrap();
            assert_eq!(serveur.lire(&emis[2..]), clair, "émission {n}");
        }
    }

    // ---- entrées hostiles ----

    #[test]
    fn des_donnees_en_clair_en_pleine_session_sont_refusees() {
        let (mut t, _) = etablir();
        let r = t.recevoir(
            &indication(CANAL_ES, &[0, 0, 0, 0, 1, 2, 3, 4]),
            &mut Vec::new(),
        );
        assert!(r.unwrap_err().0.contains("en clair"));
        let (mut t, _) = etablir();
        let r = t.recevoir(&[0x00, 0x06, 1, 2, 3, 4], &mut Vec::new());
        assert!(r.unwrap_err().0.contains("en clair"));
    }

    #[test]
    fn une_signature_fausse_ferme_la_session() {
        let (mut t, mut serveur) = etablir();
        let mut pdu = serveur.fastpath(b"paquet altere en route", false);
        let fin = pdu.len() - 1;
        pdu[fin] ^= 0x01;
        assert!(t
            .recevoir(&pdu, &mut Vec::new())
            .unwrap_err()
            .0
            .contains("signature fausse"));

        let (mut t, mut serveur) = etablir();
        let mut pdu = serveur.indication(CANAL_ES, 0, b"paquet altere en route");
        let fin = pdu.len() - 1;
        pdu[fin] ^= 0x80;
        assert!(t
            .recevoir(&pdu, &mut Vec::new())
            .unwrap_err()
            .0
            .contains("signature fausse"));
    }

    #[test]
    fn une_redirection_est_refusee() {
        let (mut t, mut serveur) = etablir();
        let pdu = serveur.indication(CANAL_ES, drapeau::REDIRECTION_PKT, b"ailleurs");
        assert!(t
            .recevoir(&pdu, &mut Vec::new())
            .unwrap_err()
            .0
            .contains("redirige"));
    }

    /// La redirection a deux formes : le drapeau `SEC_REDIRECTION_PKT` de la
    /// sécurité standard, et un PDU de partage de type 0x0A (la forme
    /// « enhanced »). Les deux sont refusées.
    #[test]
    fn une_redirection_en_pdu_de_partage_est_refusee_aussi() {
        let (mut t, mut serveur) = etablir();
        // En-tête de partage : longueur, type 0x0A (version 1 : 0x001A), source.
        let redirection = [
            0x12, 0x00, 0x1A, 0x00, 0xEA, 0x03, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10,
        ];
        let pdu = serveur.indication(CANAL_ES, 0, &redirection);
        let r = t.recevoir(&pdu, &mut Vec::new());
        assert!(
            r.is_err_and(|e| e.0.contains("redirige")),
            "une redirection a traversé le transcodeur"
        );
        // Le même octet de type sur un canal virtuel n'est pas une redirection.
        let (mut t, mut serveur) = etablir();
        let pdu = serveur.indication(CANAL_VIRTUEL, 0, &redirection);
        t.recevoir(&pdu, &mut Vec::new()).unwrap();
        // Ni un PDU de partage ordinaire (type 7, données).
        let donnees = [
            0x12, 0x00, 0x17, 0x00, 0xEA, 0x03, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10,
        ];
        let pdu = serveur.indication(CANAL_ES, 0, &donnees);
        t.recevoir(&pdu, &mut Vec::new()).unwrap();
    }

    /// Entrée hostile : chaque PDU valide, tronqué à toutes les longueurs,
    /// est refusé ou traité, jamais de panique.
    #[test]
    fn des_pdu_tronques_ou_absurdes_ne_font_pas_paniquer() {
        let (_, mut serveur) = etablir();
        let modeles = [
            reponse_ordinaire(),
            serveur.indication(CANAL_ES, 0, b"abcdefgh"),
            serveur.fastpath(b"abcdefgh", false),
            indication(CANAL_ES, &[0x80, 0, 0, 0, 1]),
        ];
        for modele in &modeles {
            for n in 0..modele.len() {
                let (mut t, _) = etablir();
                let _ = t.recevoir(&modele[..n], &mut Vec::new());
                let mut t = transcodeur();
                let _ = t.recevoir(&modele[..n], &mut Vec::new());
                let (mut t, _) = etablir();
                let _ = t.emettre(&modele[..n], &mut Vec::new());
            }
        }
        // En-têtes de sécurité trop courts pour leur drapeau.
        let (mut t, _) = etablir();
        assert!(t
            .recevoir(
                &indication(CANAL_ES, &[0x08, 0, 0, 0, 1, 2]),
                &mut Vec::new()
            )
            .is_err());
        assert!(t
            .recevoir(&indication(CANAL_ES, &[0x08]), &mut Vec::new())
            .is_err());
        assert!(t.recevoir(&[0x80, 0x05, 1, 2, 3], &mut Vec::new()).is_err());
    }

    #[test]
    fn le_decoupage_des_pdu_refuse_les_longueurs_absurdes() {
        assert_eq!(longueur_pdu(&[]).unwrap(), None);
        assert_eq!(longueur_pdu(&[0x03, 0, 0]).unwrap(), None);
        assert_eq!(longueur_pdu(&[0x03, 0, 0x01, 0x00]).unwrap(), Some(256));
        assert!(longueur_pdu(&[0x03, 0, 0, 3]).is_err());
        assert_eq!(longueur_pdu(&[0x00]).unwrap(), None);
        assert_eq!(longueur_pdu(&[0x00, 0x05]).unwrap(), Some(5));
        assert_eq!(longueur_pdu(&[0x80, 0x81]).unwrap(), None);
        assert_eq!(longueur_pdu(&[0x80, 0x81, 0x02]).unwrap(), Some(258));
        assert!(longueur_pdu(&[0x00, 0x01]).is_err());
        assert!(longueur_pdu(&[0x00, 0x80, 0x02]).is_err());
        assert!(longueur_pdu(&[0x01, 0x05]).is_err(), "ni TPKT ni fast-path");
    }

    // ---- graines de la cible de fuzzing ----

    /// Les graines de `fuzz/seeds/securite_standard` sont fabriquées ici, à
    /// partir des mêmes PDU que les tests : un octet de mode, puis la charge
    /// (voir la cible). Ce test les compare à ce qui est versionné, pour
    /// qu'elles ne dérivent pas du format ; `AVASH_ECRIRE_GRAINES=1` les
    /// réécrit.
    #[test]
    fn les_graines_de_fuzzing_sont_a_jour() {
        let (c, s) = aleas();
        let cles = deriver_cles(&c, &s);
        let mut serveur = Serveur {
            mac: cles.mac,
            emission: Sens::nouveau(cles.dechiffrement),
            reception: Sens::nouveau(cles.chiffrement),
        };
        let mode = |m: u8, charge: &[u8]| [&[m][..], charge].concat();
        // La licence d'abord, en clair, comme xrdp l'envoie ; puis la session.
        let mut recus = indication(
            CANAL_ES,
            &[0x80, 0x02, 0, 0, 0xFF, 0x03, 0x10, 0, 7, 0, 0, 0],
        );
        recus.extend_from_slice(&serveur.fastpath(b"mise a jour graphique", false));
        recus.extend_from_slice(&serveur.indication(
            CANAL_ES,
            0,
            b"donnees du canal d'entree-sortie",
        ));
        recus.extend_from_slice(&serveur.fastpath(&[0x5A; 300], true));
        let mut emis = infos_client();
        emis.extend_from_slice(&requete(
            CANAL_VIRTUEL,
            &[0x40, 0, 0, 0, 3, 0, 0, 0, 9, 9, 9, 9],
        ));
        emis.extend_from_slice(&[0x04, 0x07, 1, 2, 3, 4, 5]);
        let graines: [(&str, Vec<u8>); 6] = [
            (
                "certificat-proprietaire-512.bin",
                mode(0, &certificat_proprietaire(&MODULE_SPEC, 0x0001_0001)),
            ),
            (
                "certificat-xrdp-2048.bin",
                mode(
                    0,
                    include_bytes!("securite_standard_certificat_xrdp_test.bin"),
                ),
            ),
            (
                "chaine-x509-synthetique.bin",
                mode(0, include_bytes!("securite_standard_chaine_x509_test.bin")),
            ),
            ("reponse-mcs.bin", mode(1, &reponse_ordinaire())),
            ("session-recue.bin", mode(2, &recus)),
            ("session-emise.bin", mode(3, &emis)),
        ];
        let dossier = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("fuzz")
            .join("seeds")
            .join("securite_standard");
        for (nom, contenu) in graines {
            let chemin = dossier.join(nom);
            if std::env::var_os("AVASH_ECRIRE_GRAINES").is_some() {
                std::fs::create_dir_all(&dossier).unwrap();
                std::fs::write(&chemin, &contenu).unwrap();
            }
            assert_eq!(
                std::fs::read(&chemin).unwrap_or_default(),
                contenu,
                "graine {nom} périmée : relancer avec AVASH_ECRIRE_GRAINES=1"
            );
        }
        // Et la graine de session se déchiffre bien sous les clés du banc.
        let mut t = Transcodeur::de_banc(&cles, CANAL_ES);
        for pdu in decouper(&recus) {
            t.recevoir(&pdu, &mut Vec::new()).unwrap();
        }
    }

    // ---- le flux ----

    /// IronRDP d'un côté, le serveur de l'autre, octet par octet : le flux
    /// découpe, chiffre et déchiffre sans rien perdre.
    #[tokio::test]
    async fn le_flux_transcode_meme_octet_par_octet() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let (cote_client, mut cote_serveur) = tokio::io::duplex(4096);
        let mut flux = FluxStandard::nouveau(cote_client, transcodeur());

        // Le serveur envoie sa réponse MCS par petits bouts.
        let reponse = reponse_ordinaire();
        let envoi = reponse.clone();
        let serveur = tokio::spawn(async move {
            for bout in envoi.chunks(7) {
                cote_serveur.write_all(bout).await.unwrap();
            }
            cote_serveur
        });
        let mut lu = vec![0u8; reponse.len()];
        flux.read_exact(&mut lu).await.unwrap();
        assert_eq!(lu, reponse);
        let mut cote_serveur = serveur.await.unwrap();

        // IronRDP écrit ses identifiants octet par octet, puis vide.
        for o in infos_client() {
            flux.write_all(&[o]).await.unwrap();
        }
        flux.flush().await.unwrap();
        let mut entete = [0u8; 4];
        cote_serveur.read_exact(&mut entete).await.unwrap();
        let mut echange = entete.to_vec();
        echange.resize(usize::from(u16::from_be_bytes([entete[2], entete[3]])), 0);
        cote_serveur.read_exact(&mut echange[4..]).await.unwrap();
        let mut srv = Serveur::depuis_l_echange(&echange);
        cote_serveur.read_exact(&mut entete).await.unwrap();
        let mut infos = entete.to_vec();
        infos.resize(usize::from(u16::from_be_bytes([entete[2], entete[3]])), 0);
        cote_serveur.read_exact(&mut infos[4..]).await.unwrap();
        let (_, utile) = utile_de_requete(&infos);
        assert_eq!(srv.lire(&utile[4..]), b"identifiants de l'utilisateur");

        // Le serveur répond par deux mises à jour fast-path collées.
        let mut envoi = srv.fastpath(b"premiere", false);
        envoi.extend_from_slice(&srv.fastpath(b"seconde", true));
        cote_serveur.write_all(&envoi).await.unwrap();
        let mut lu = vec![0u8; 2 + 8 + 2 + 7];
        flux.read_exact(&mut lu).await.unwrap();
        assert_eq!(&lu[2..10], b"premiere");
        assert_eq!(&lu[12..], b"seconde");

        // Fin de flux côté serveur : vue telle quelle.
        drop(cote_serveur);
        assert_eq!(flux.read(&mut [0u8; 8]).await.unwrap(), 0);
    }

    /// Un refus est porté par l'erreur d'entrée-sortie, et il est définitif.
    #[tokio::test]
    async fn le_flux_rend_le_refus_et_reste_ferme() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let (cote_client, mut cote_serveur) = tokio::io::duplex(4096);
        let mut flux = FluxStandard::nouveau(cote_client, transcodeur());
        let faible = reponse_mcs(
            EncryptionMethod::BIT_40,
            EncryptionLevel::Low,
            Some(aleas().1),
            certificat_proprietaire(&MODULE_SPEC, 0x0001_0001),
        );
        cote_serveur.write_all(&faible).await.unwrap();
        let e = flux.read(&mut [0u8; 64]).await.unwrap_err();
        let refus = e.get_ref().and_then(|i| i.downcast_ref::<Refus>()).unwrap();
        assert!(refus.0.contains("40 bits"));
        assert!(flux.read(&mut [0u8; 64]).await.is_err());
        assert!(flux.write_all(&infos_client()).await.is_err());
    }
}
