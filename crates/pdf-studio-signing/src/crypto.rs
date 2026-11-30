use crate::{invalid, Error, Result};
use const_oid::ObjectIdentifier as Oid;
use der::{asn1::Any, Encode};
use pkcs8::DecodePublicKey;
use rsa::traits::PublicKeyParts;
use sha2::{Digest, Sha256, Sha384, Sha512};
use x509_cert::spki::{AlgorithmIdentifierOwned, SubjectPublicKeyInfoOwned};

pub(crate) const DATA: Oid = Oid::new_unwrap("1.2.840.113549.1.7.1");
pub(crate) const SIGNED_DATA: Oid = Oid::new_unwrap("1.2.840.113549.1.7.2");
pub(crate) const SHA256: Oid = Oid::new_unwrap("2.16.840.1.101.3.4.2.1");
pub(crate) const SHA384: Oid = Oid::new_unwrap("2.16.840.1.101.3.4.2.2");
pub(crate) const SHA512: Oid = Oid::new_unwrap("2.16.840.1.101.3.4.2.3");
pub(crate) const SHA1: Oid = Oid::new_unwrap("1.3.14.3.2.26");
pub(crate) const RSA: Oid = Oid::new_unwrap("1.2.840.113549.1.1.1");
pub(crate) const RSA_SHA256: Oid = Oid::new_unwrap("1.2.840.113549.1.1.11");
pub(crate) const RSA_SHA384: Oid = Oid::new_unwrap("1.2.840.113549.1.1.12");
pub(crate) const RSA_SHA512: Oid = Oid::new_unwrap("1.2.840.113549.1.1.13");
pub(crate) const RSA_PSS: Oid = Oid::new_unwrap("1.2.840.113549.1.1.10");
pub(crate) const ECDSA_SHA256: Oid = Oid::new_unwrap("1.2.840.10045.4.3.2");
pub(crate) const ECDSA_SHA384: Oid = Oid::new_unwrap("1.2.840.10045.4.3.3");
pub(crate) const ECDSA_SHA512: Oid = Oid::new_unwrap("1.2.840.10045.4.3.4");
pub(crate) const EC: Oid = Oid::new_unwrap("1.2.840.10045.2.1");
pub(crate) const P256: Oid = Oid::new_unwrap("1.2.840.10045.3.1.7");
pub(crate) const P384: Oid = Oid::new_unwrap("1.3.132.0.34");
pub(crate) const CONTENT_TYPE: Oid = Oid::new_unwrap("1.2.840.113549.1.9.3");
pub(crate) const MESSAGE_DIGEST: Oid = Oid::new_unwrap("1.2.840.113549.1.9.4");
pub(crate) const SIGNING_TIME: Oid = Oid::new_unwrap("1.2.840.113549.1.9.5");
pub(crate) const SIGNING_CERT_V2: Oid = Oid::new_unwrap("1.2.840.113549.1.9.16.2.47");
pub(crate) const TIMESTAMP_ATTR: Oid = Oid::new_unwrap("1.2.840.113549.1.9.16.2.14");
pub(crate) const TST_INFO: Oid = Oid::new_unwrap("1.2.840.113549.1.9.16.1.4");
pub(crate) const TIMESTAMP_EKU: Oid = Oid::new_unwrap("1.3.6.1.5.5.7.3.8");
pub(crate) const OCSP_EKU: Oid = Oid::new_unwrap("1.3.6.1.5.5.7.3.9");

pub(crate) fn algorithm(oid: Oid) -> AlgorithmIdentifierOwned {
    AlgorithmIdentifierOwned {
        oid,
        parameters: None,
    }
}
pub(crate) fn rsa_algorithm(oid: Oid) -> AlgorithmIdentifierOwned {
    AlgorithmIdentifierOwned {
        oid,
        parameters: Some(Any::null()),
    }
}
pub(crate) fn hash(oid: Oid, parts: &[&[u8]]) -> Result<Vec<u8>> {
    macro_rules! digest {
        ($t:ty) => {{
            let mut h = <$t>::new();
            for p in parts {
                h.update(p);
            }
            h.finalize().to_vec()
        }};
    }
    match oid {
        SHA256 => Ok(digest!(Sha256)),
        SHA384 => Ok(digest!(Sha384)),
        SHA512 => Ok(digest!(Sha512)),
        _ => Err(Error::Unsupported(format!(
            "Digest algorithm {oid} is not supported; SHA-256, SHA-384 or SHA-512 is required"
        ))),
    }
}
pub(crate) fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 15) as usize] as char);
    }
    out
}
pub(crate) fn absent_or_null(params: &Option<Any>) -> bool {
    params.as_ref().is_none_or(|p| p == &Any::null())
}

/// Verify the original signed bytes. Key sizes are bounded before exponentiation.
/// SHA-1 signatures are rejected; its OCSP/VRI identifier use is separate.
pub(crate) fn verify_signature(
    public_key: &SubjectPublicKeyInfoOwned,
    signature_algorithm: &AlgorithmIdentifierOwned,
    digest_algorithm: Option<Oid>,
    message: &[u8],
    signature: &[u8],
) -> Result<()> {
    verify_signature_parts(
        public_key,
        signature_algorithm,
        digest_algorithm,
        &[message],
        signature,
    )
}
pub(crate) fn verify_signature_parts(
    public_key: &SubjectPublicKeyInfoOwned,
    signature_algorithm: &AlgorithmIdentifierOwned,
    digest_algorithm: Option<Oid>,
    parts: &[&[u8]],
    signature: &[u8],
) -> Result<()> {
    use p256::ecdsa::signature::hazmat::PrehashVerifier;
    let sig_oid = signature_algorithm.oid;
    let digest_oid = match sig_oid {
        RSA => digest_algorithm.ok_or_else(|| invalid("RSA signature has no digest algorithm"))?,
        RSA_SHA256 | ECDSA_SHA256 => SHA256,
        RSA_SHA384 | ECDSA_SHA384 => SHA384,
        RSA_SHA512 | ECDSA_SHA512 => SHA512,
        RSA_PSS => {
            return verify_pss(
                public_key,
                signature_algorithm,
                digest_algorithm,
                parts,
                signature,
            )
        }
        _ => {
            return Err(Error::Unsupported(format!(
                "Signature algorithm {sig_oid} is not supported"
            )))
        }
    };
    if digest_algorithm.is_some_and(|d| d != digest_oid) {
        return Err(invalid("Signature and digest algorithms disagree"));
    }
    let digest = hash(digest_oid, parts)?;
    let spki_der = public_key.to_der()?;
    if matches!(sig_oid, RSA | RSA_SHA256 | RSA_SHA384 | RSA_SHA512) {
        if public_key.algorithm.oid != RSA
            || !absent_or_null(&signature_algorithm.parameters)
            || !absent_or_null(&public_key.algorithm.parameters)
        {
            return Err(invalid(
                "Invalid RSA algorithm parameters or public key type",
            ));
        }
        let key = rsa::RsaPublicKey::from_public_key_der(&spki_der)
            .map_err(|_| invalid("Invalid RSA public key"))?;
        check_rsa_key(&key)?;
        let padding = match digest_oid {
            SHA256 => rsa::Pkcs1v15Sign::new::<Sha256>(),
            SHA384 => rsa::Pkcs1v15Sign::new::<Sha384>(),
            SHA512 => rsa::Pkcs1v15Sign::new::<Sha512>(),
            _ => return Err(invalid("Unsupported RSA digest")),
        };
        key.verify(padding, &digest, signature)
            .map_err(|_| invalid("Cryptographic signature does not verify"))
    } else {
        if public_key.algorithm.oid != EC || signature_algorithm.parameters.is_some() {
            return Err(invalid(
                "Invalid ECDSA algorithm parameters or public key type",
            ));
        }
        let curve = public_key
            .algorithm
            .parameters
            .as_ref()
            .ok_or_else(|| invalid("EC named curve is missing"))?
            .decode_as::<Oid>()?;
        match curve {
            P256 => {
                let key = p256::ecdsa::VerifyingKey::from_public_key_der(&spki_der)
                    .map_err(|_| invalid("Invalid P-256 public key"))?;
                let sig = p256::ecdsa::Signature::from_der(signature)
                    .map_err(|_| invalid("Invalid ECDSA signature encoding"))?;
                key.verify_prehash(&digest, &sig)
                    .map_err(|_| invalid("Cryptographic signature does not verify"))
            }
            P384 => {
                let key = p384::ecdsa::VerifyingKey::from_public_key_der(&spki_der)
                    .map_err(|_| invalid("Invalid P-384 public key"))?;
                let sig = p384::ecdsa::Signature::from_der(signature)
                    .map_err(|_| invalid("Invalid ECDSA signature encoding"))?;
                key.verify_prehash(&digest, &sig)
                    .map_err(|_| invalid("Cryptographic signature does not verify"))
            }
            _ => Err(Error::Unsupported(format!(
                "EC named curve {curve} is not supported"
            ))),
        }
    }
}
pub(crate) fn check_rsa_key(key: &rsa::RsaPublicKey) -> Result<()> {
    if !(2048..=8192).contains(&key.n().bits()) || key.e().bits() > 64 {
        return Err(Error::Unsupported(
            "RSA keys must be 2048–8192 bits with an exponent of at most 64 bits".into(),
        ));
    }
    Ok(())
}
#[derive(der::Sequence)]
struct PssParameters {
    #[asn1(context_specific = "0", optional = "true", tag_mode = "EXPLICIT")]
    hash_algorithm: Option<AlgorithmIdentifierOwned>,
    #[asn1(context_specific = "1", optional = "true", tag_mode = "EXPLICIT")]
    mask_gen_algorithm: Option<AlgorithmIdentifierOwned>,
    #[asn1(context_specific = "2", optional = "true", tag_mode = "EXPLICIT")]
    salt_length: Option<u32>,
    #[asn1(context_specific = "3", optional = "true", tag_mode = "EXPLICIT")]
    trailer_field: Option<u32>,
}
fn verify_pss(
    key: &SubjectPublicKeyInfoOwned,
    alg: &AlgorithmIdentifierOwned,
    digest: Option<Oid>,
    parts: &[&[u8]],
    signature: &[u8],
) -> Result<()> {
    const MGF1: Oid = Oid::new_unwrap("1.2.840.113549.1.1.8");
    if key.algorithm.oid != RSA {
        return Err(Error::Unsupported(
            "Restricted RSA-PSS public keys are not supported".into(),
        ));
    }
    if !absent_or_null(&key.algorithm.parameters) {
        return Err(invalid("Invalid RSA public-key parameters"));
    }
    let params = alg
        .parameters
        .as_ref()
        .ok_or_else(|| invalid("RSA-PSS parameters are missing"))?
        .decode_as::<PssParameters>()?;
    let hash_alg = params
        .hash_algorithm
        .ok_or_else(|| Error::Unsupported("Default SHA-1 RSA-PSS is not accepted".into()))?;
    if !absent_or_null(&hash_alg.parameters) || digest.is_some_and(|d| d != hash_alg.oid) {
        return Err(invalid("RSA-PSS digest parameters disagree"));
    }
    let mgf = params
        .mask_gen_algorithm
        .ok_or_else(|| invalid("RSA-PSS MGF1 parameters are missing"))?;
    let mgf_hash = mgf
        .parameters
        .as_ref()
        .ok_or_else(|| invalid("MGF1 digest is missing"))?
        .decode_as::<AlgorithmIdentifierOwned>()?;
    if mgf.oid != MGF1
        || mgf_hash.oid != hash_alg.oid
        || !absent_or_null(&mgf_hash.parameters)
        || params.trailer_field.unwrap_or(1) != 1
    {
        return Err(Error::Unsupported(
            "RSA-PSS requires MGF1 with the same digest and trailer field 1".into(),
        ));
    }
    let hashed = hash(hash_alg.oid, parts)?;
    let salt_len = params.salt_length.unwrap_or(20) as usize;
    if salt_len > 512 {
        return Err(invalid("RSA-PSS salt is too large"));
    }
    let key = rsa::RsaPublicKey::from_public_key_der(&key.to_der()?)
        .map_err(|_| invalid("Invalid RSA public key"))?;
    check_rsa_key(&key)?;
    let padding = match hash_alg.oid {
        SHA256 => rsa::Pss::new_with_salt::<Sha256>(salt_len),
        SHA384 => rsa::Pss::new_with_salt::<Sha384>(salt_len),
        SHA512 => rsa::Pss::new_with_salt::<Sha512>(salt_len),
        _ => return Err(invalid("Unsupported RSA-PSS digest")),
    };
    key.verify(padding, &hashed, signature)
        .map_err(|_| invalid("Cryptographic RSA-PSS signature does not verify"))
}
