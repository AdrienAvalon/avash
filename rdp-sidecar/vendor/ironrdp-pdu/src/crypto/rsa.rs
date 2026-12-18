use std::io;

use der_parser::parse_der;
use num_bigint::BigUint;

/// The smallest RSA modulus accepted from a server, in bits.
///
/// A modulus of zero would make `modpow` panic.
/// 512 bits is the size of the proprietary certificate key in [4.1.4] Server MCS Connect Response PDU with GCC
/// Conference Create Response, whose [2.2.1.4.3.1.1.1] RSA Public Key (RSA_PUBLIC_KEY) has a `bitlen` of 512, and a
/// modulus of at least 512 bits is larger than the 48-byte premaster secret it encrypts.
///
/// [4.1.4]: https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpbcgr/d23f7725-876c-48d4-9e41-8288896a19d3
/// [2.2.1.4.3.1.1.1]: https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpbcgr/fe93545c-772a-4ade-9d02-ad1e0d81b6af
const MIN_MODULUS_BITS: u64 = 512;

pub(crate) fn encrypt_with_public_key(message: &[u8], public_key_der: &[u8]) -> io::Result<Vec<u8>> {
    let (_, der_object) = parse_der(public_key_der).map_err(|err| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unable to parse public key from DER: {err:?}"),
        )
    })?;

    let der_object_sequence = der_object.as_sequence().map_err(|err| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unable to extract a sequence from the DER object: {err:?}"),
        )
    })?;

    if der_object_sequence.len() != 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "DER object sequence is empty",
        ));
    }

    let n = der_object_sequence[0].as_slice().map_err(|err| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unable to extract a slice from public key modulus sequence: {err:?}"),
        )
    })?;

    let e = der_object_sequence[1].as_slice().map_err(|err| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unable to extract a slice from public key exponent sequence: {err:?}"),
        )
    })?;

    let n = BigUint::from_bytes_be(n);
    if n.bits() < MIN_MODULUS_BITS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("RSA public key modulus is shorter than {MIN_MODULUS_BITS} bits"),
        ));
    }
    let e = BigUint::from_bytes_be(e);
    let m = BigUint::from_bytes_le(message);
    let c = m.modpow(&e, &n);

    let mut result = c.to_bytes_le();
    result.resize(result.len() + 8, 0u8);

    Ok(result)
}

// Tests ajoutés par Avash : l'amont refuse ce module sans le tester dans ce fichier.
#[cfg(test)]
mod tests_module_hostile {
    use super::*;

    /// Clé publique DER (`RSAPublicKey`) d'exposant 3 dont le module tient dans les octets donnés.
    fn cle_publique(module: &[u8]) -> Vec<u8> {
        let longueur = u8::try_from(module.len()).expect("module court");
        assert!(longueur < 0x70, "longueurs DER sur un octet");

        let mut der = vec![0x30, longueur + 5, 0x02, longueur];
        der.extend_from_slice(module);
        der.extend_from_slice(&[0x02, 0x01, 0x03]);
        der
    }

    /// Un serveur qui annonce un module nul pendant l'échange de licence reçoit une erreur : sans le
    /// contrôle, `modpow` panique sur le module nul et emporte le processus.
    #[test]
    fn un_module_nul_est_refuse_sans_panique() {
        let erreur = encrypt_with_public_key(&[0x2a; 48], &cle_publique(&[0x00])).expect_err("module nul");

        assert_eq!(erreur.kind(), io::ErrorKind::InvalidData);
    }

    /// Le même module nul, arrivé par le fil dans un certificat propriétaire de 512 bits : la
    /// demande de nouvelle licence rend une erreur au lieu de paniquer.
    #[test]
    fn un_certificat_proprietaire_a_module_nul_est_refuse_sans_panique() {
        use crate::rdp::headers::{BasicSecurityHeader, BasicSecurityHeaderFlags};
        use crate::rdp::server_license::cert::{CertificateType, ProprietaryCertificate, RsaPublicKey};
        use crate::rdp::server_license::{
            ClientNewLicenseRequest, LicenseHeader, PreambleFlags, PreambleType, PreambleVersion, ProductInfo,
            ServerCertificate, ServerLicenseRequest,
        };

        let demande = ServerLicenseRequest {
            license_header: LicenseHeader {
                security_header: BasicSecurityHeader {
                    flags: BasicSecurityHeaderFlags::LICENSE_PKT,
                },
                preamble_message_type: PreambleType::LicenseRequest,
                preamble_flags: PreambleFlags::empty(),
                preamble_version: PreambleVersion::V3,
                preamble_message_size: 0,
            },
            server_random: vec![0; 32],
            product_info: ProductInfo {
                version: 0x60000,
                company_name: "Microsoft Corporation".to_owned(),
                product_id: "A02".to_owned(),
            },
            server_certificate: Some(ServerCertificate {
                issued_permanently: true,
                certificate: CertificateType::Proprietary(ProprietaryCertificate {
                    public_key: RsaPublicKey {
                        public_exponent: 0x0001_0001,
                        modulus: vec![0; 64 + 8],
                    },
                    signature: vec![0; 64 + 8],
                }),
            }),
            scope_list: Vec::new(),
        };

        let issue = ClientNewLicenseRequest::from_server_license_request(&demande, &[0; 32], &[0x2a; 48], "u", "m");

        assert!(issue.is_err(), "un module nul doit être refusé");
    }

    /// Sous 512 bits, le module est refusé : il ne peut pas chiffrer le secret prémaître de 48 octets.
    #[test]
    fn un_module_sous_512_bits_est_refuse() {
        let mut module = [0xff_u8; 64];
        module[0] = 0x7f; // 511 bits

        let erreur = encrypt_with_public_key(&[0x2a; 48], &cle_publique(&module)).expect_err("module de 511 bits");

        assert_eq!(erreur.kind(), io::ErrorKind::InvalidData);
    }

    /// À 512 bits, taille de la clé du certificat propriétaire, rien ne change : le chiffrement rend
    /// le module plus les huit octets de remplissage.
    #[test]
    fn un_module_de_512_bits_chiffre_toujours() {
        let mut module = [0xff_u8; 64];
        module[0] = 0x80; // 512 bits
        // Entier DER positif : un octet nul devant le bit de poids fort.
        let mut entier = vec![0x00];
        entier.extend_from_slice(&module);

        let chiffre = encrypt_with_public_key(&[0x2a; 48], &cle_publique(&entier)).expect("module de 512 bits");

        assert_eq!(chiffre.len(), 64 + 8);
    }
}
