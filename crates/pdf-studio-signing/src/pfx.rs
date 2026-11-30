//! Password-protected PKCS#12 import using borrowed ASN.1 and zeroizing plaintext.
//! Supports the modern PBES2/PBKDF2/AES profile produced by OpenSSL 3 and current
//! certificate exporters. Legacy RC2/3DES and unbounded scrypt are rejected explicitly.
use crate::{crypto::*, invalid, Error, Result, SigningIdentity};
use cms::encrypted_data::EncryptedData;
use const_oid::ObjectIdentifier as Oid;
use der::{
    asn1::{AnyRef, OctetStringRef},
    Decode, Encode, Sequence,
};
use hmac::{Hmac, Mac};
use pkcs12::{
    kdf::{derive_key_utf8, Pkcs12KeyType},
    mac_data::MacData,
};
use sha2::{Sha256, Sha384, Sha512};
use x509_cert::{attr::Attributes, spki::AlgorithmIdentifierOwned};
use zeroize::Zeroizing;

const ENCRYPTED_DATA: Oid = Oid::new_unwrap("1.2.840.113549.1.7.6");
const KEY_BAG: Oid = Oid::new_unwrap("1.2.840.113549.1.12.10.1.1");
const SHROUDED_KEY_BAG: Oid = Oid::new_unwrap("1.2.840.113549.1.12.10.1.2");
const CERT_BAG: Oid = Oid::new_unwrap("1.2.840.113549.1.12.10.1.3");
const X509_CERT: Oid = Oid::new_unwrap("1.2.840.113549.1.9.22.1");
const MAX_ITERATIONS: u32 = 1_000_000;
const MAX_TOTAL_ITERATIONS: u32 = 3_000_000;

#[derive(Sequence)]
struct ContentRef<'a> {
    content_type: Oid,
    #[asn1(context_specific = "0", tag_mode = "EXPLICIT")]
    content: AnyRef<'a>,
}
#[derive(Sequence)]
struct PfxRef<'a> {
    version: u8,
    auth_safe: ContentRef<'a>,
    mac_data: Option<MacData>,
}
#[derive(Sequence)]
struct BagRef<'a> {
    bag_id: Oid,
    #[asn1(context_specific = "0", tag_mode = "EXPLICIT")]
    bag_value: AnyRef<'a>,
    bag_attributes: Option<Attributes>,
}
#[derive(Sequence)]
struct CertBagRef<'a> {
    cert_id: Oid,
    #[asn1(context_specific = "0", tag_mode = "EXPLICIT")]
    cert_value: OctetStringRef<'a>,
}
#[derive(Sequence)]
struct EncryptedKeyRef<'a> {
    algorithm: AlgorithmIdentifierOwned,
    encrypted: OctetStringRef<'a>,
}

pub(crate) fn decrypt_pkcs8(bytes: &[u8], password: &str) -> Result<Zeroizing<Vec<u8>>> {
    let encrypted = EncryptedKeyRef::from_der(bytes)?;
    decrypt(
        &encrypted.algorithm,
        encrypted.encrypted.as_bytes(),
        password,
        &mut 0,
    )
}
fn decrypt(
    alg: &AlgorithmIdentifierOwned,
    encrypted: &[u8],
    password: &str,
    budget: &mut u32,
) -> Result<Zeroizing<Vec<u8>>> {
    if password.len() > 1024 {
        return Err(invalid("Identity password exceeds 1024 UTF-8 bytes"));
    }
    if alg.oid != pkcs5::pbes2::PBES2_OID {
        return Err(Error::Unsupported(
            "Re-export the identity using PBES2/PBKDF2/AES encryption; legacy PBE is not enabled"
                .into(),
        ));
    }
    let params_der = alg
        .parameters
        .as_ref()
        .ok_or_else(|| invalid("PBES2 parameters are missing"))?
        .to_der()?;
    let params = pkcs5::pbes2::Parameters::from_der(&params_der)?;
    let kdf = params.kdf.pbkdf2().ok_or_else(|| {
        Error::Unsupported("Identity import requires bounded PBKDF2; scrypt is not enabled".into())
    })?;
    charge(kdf.iteration_count, budget)?;
    if kdf.salt.len() < 8 || kdf.salt.len() > 64 {
        return Err(invalid("PBKDF2 salt must be 8–64 bytes"));
    }
    params
        .decrypt(password.as_bytes(), encrypted)
        .map(Zeroizing::new)
        .map_err(|_| invalid("Incorrect identity password or invalid encrypted key"))
}
fn charge(iterations: u32, budget: &mut u32) -> Result<()> {
    if iterations == 0 || iterations > MAX_ITERATIONS {
        return Err(invalid(
            "Password derivation iteration count must be 1–1000000",
        ));
    }
    *budget = budget
        .checked_add(iterations)
        .ok_or_else(|| invalid("Password derivation budget exceeded"))?;
    if *budget > MAX_TOTAL_ITERATIONS {
        return Err(invalid(
            "Identity exceeds the total password derivation work budget",
        ));
    }
    Ok(())
}
pub(crate) fn import_pkcs12(bytes: &[u8], password: &str) -> Result<SigningIdentity> {
    if bytes.is_empty() || bytes.len() > 4 * 1024 * 1024 {
        return Err(invalid("PKCS#12 identity must be at most 4 MiB"));
    }
    if password.len() > 1024 {
        return Err(invalid("Identity password exceeds 1024 UTF-8 bytes"));
    }
    let pfx = PfxRef::from_der(bytes)?;
    if pfx.version != 3 || pfx.auth_safe.content_type != DATA {
        return Err(Error::Unsupported(
            "Expected a version 3 password-protected PKCS#12 identity".into(),
        ));
    }
    let authenticated = pfx.auth_safe.content.decode_as::<OctetStringRef<'_>>()?;
    let mac = pfx
        .mac_data
        .ok_or_else(|| invalid("PKCS#12 import requires integrity protection (MacData)"))?;
    let mut budget = 0;
    let iterations =
        u32::try_from(mac.iterations).map_err(|_| invalid("Invalid PKCS#12 MAC iterations"))?;
    charge(iterations, &mut budget)?;
    if !(8..=64).contains(&mac.mac_salt.as_bytes().len()) {
        return Err(invalid("PKCS#12 MAC salt must be 8–64 bytes"));
    }
    macro_rules! verify_mac {
        ($digest:ty, $size:expr) => {{
            let key = Zeroizing::new(derive_key_utf8::<$digest>(
                password,
                mac.mac_salt.as_bytes(),
                Pkcs12KeyType::Mac,
                mac.iterations,
                $size,
            )?);
            let mut hmac = Hmac::<$digest>::new_from_slice(&key)
                .map_err(|_| invalid("Invalid PKCS#12 MAC key"))?;
            hmac.update(authenticated.as_bytes());
            hmac.verify_slice(mac.mac.digest.as_bytes())
                .map_err(|_| invalid("Incorrect PKCS#12 password or integrity check failed"))?;
        }};
    }
    if !absent_or_null(&mac.mac.algorithm.parameters) {
        return Err(invalid("Invalid PKCS#12 MAC parameters"));
    }
    match mac.mac.algorithm.oid {
        SHA256 => verify_mac!(Sha256, 32),
        SHA384 => verify_mac!(Sha384, 48),
        SHA512 => verify_mac!(Sha512, 64),
        // SHA-1 is accepted for legacy PFX MACs, never for document signatures.
        SHA1 => verify_mac!(sha1::Sha1, 20),
        _ => {
            return Err(Error::Unsupported(
                "Unsupported PKCS#12 integrity digest".into(),
            ))
        }
    }
    let safes = Vec::<ContentRef<'_>>::from_der(authenticated.as_bytes())?;
    if safes.len() > 16 {
        return Err(invalid("PKCS#12 has too many authenticated safes"));
    }
    let mut keys: Vec<Zeroizing<Vec<u8>>> = Vec::new();
    let mut certs = Vec::new();
    let mut bag_count = 0usize;
    for safe in safes {
        let plaintext = match safe.content_type {
            DATA => Zeroizing::new(
                safe.content
                    .decode_as::<OctetStringRef<'_>>()?
                    .as_bytes()
                    .to_vec(),
            ),
            ENCRYPTED_DATA => {
                let encrypted = safe.content.decode_as::<EncryptedData>()?;
                let content = &encrypted.enc_content_info;
                if content.content_type != DATA {
                    return Err(invalid("Encrypted PKCS#12 safe is not data"));
                }
                decrypt(
                    &content.content_enc_alg,
                    content
                        .encrypted_content
                        .as_ref()
                        .ok_or_else(|| invalid("PKCS#12 encrypted safe is empty"))?
                        .as_bytes(),
                    password,
                    &mut budget,
                )?
            }
            _ => {
                return Err(Error::Unsupported(
                    "Unsupported PKCS#12 authenticated safe type".into(),
                ))
            }
        };
        let bags = Vec::<BagRef<'_>>::from_der(&plaintext)?;
        bag_count += bags.len();
        if bag_count > 64 {
            return Err(invalid("PKCS#12 has too many bags"));
        }
        for bag in bags {
            match bag.bag_id {
                CERT_BAG => {
                    let cert = bag.bag_value.decode_as::<CertBagRef<'_>>()?;
                    if cert.cert_id != X509_CERT { return Err(Error::Unsupported("Only X.509 certificates are accepted in PKCS#12 identities".into())); }
                    crate::certificates::parse_certificate(cert.cert_value.as_bytes())?;
                    certs.push(cert.cert_value.as_bytes().to_vec());
                }
                KEY_BAG => keys.push(Zeroizing::new(bag.bag_value.to_der()?)),
                SHROUDED_KEY_BAG => {
                    let key = bag.bag_value.decode_as::<EncryptedKeyRef<'_>>()?;
                    keys.push(decrypt(&key.algorithm, key.encrypted.as_bytes(), password, &mut budget)?);
                }
                _ => return Err(Error::Unsupported("PKCS#12 contains an unsupported bag; export one signing identity with its certificate chain".into())),
            }
            if keys.len() > 1 {
                return Err(invalid("PKCS#12 must contain exactly one private key"));
            }
        }
    }
    let key = keys
        .pop()
        .ok_or_else(|| invalid("PKCS#12 contains no private key"))?;
    SigningIdentity::from_pkcs8(&certs, &key)
}
