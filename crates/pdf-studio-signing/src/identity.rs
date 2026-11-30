//! Ephemeral signing identities. Private key types zeroize their secret scalars and
//! RSA components on drop; this type intentionally implements neither Clone nor Serialize.
use crate::{
    certificates::{certificate_info, parse_certificate, MAX_CERTIFICATES},
    crypto::*,
    invalid, CertificateInfo, Error, PreparedPdfSignature, Result,
};
use der::{Decode, Encode};
use pkcs8::{DecodePrivateKey, EncodePublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use x509_cert::{spki::AlgorithmIdentifierOwned, Certificate};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SigningAlgorithm {
    RsaSha256,
    EcdsaP256Sha256,
    EcdsaP384Sha384,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityInfo {
    pub algorithm: SigningAlgorithm,
    pub certificate: CertificateInfo,
    pub certificate_chain: Vec<CertificateInfo>,
}

enum PrivateKey {
    Rsa(Box<rsa::RsaPrivateKey>),
    P256(p256::ecdsa::SigningKey),
    P384(p384::ecdsa::SigningKey),
}
pub struct SigningIdentity {
    key: PrivateKey,
    pub(crate) certificates: Vec<Certificate>,
}
impl std::fmt::Debug for SigningIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SigningIdentity")
            .field("algorithm", &self.algorithm())
            .field("certificate_count", &self.certificates.len())
            .finish_non_exhaustive()
    }
}
impl SigningIdentity {
    /// Import unencrypted DER PKCS#8 and a certificate chain. The matching leaf is
    /// found cryptographically; input order and PKCS#12 aliases do not confer trust.
    pub fn from_pkcs8(certificate_chain_der: &[Vec<u8>], private_key_der: &[u8]) -> Result<Self> {
        if certificate_chain_der.is_empty() || certificate_chain_der.len() > MAX_CERTIFICATES {
            return Err(invalid("Identity needs 1–64 certificates"));
        }
        if private_key_der.is_empty() || private_key_der.len() > 64 * 1024 {
            return Err(invalid("Private key must be at most 64 KiB"));
        }
        let key_info = pkcs8::PrivateKeyInfo::from_der(private_key_der)
            .map_err(|_| invalid("Expected an unencrypted PKCS#8 private key"))?;
        let key = match key_info.algorithm.oid {
            RSA => {
                let key = rsa::RsaPrivateKey::from_pkcs8_der(private_key_der)
                    .map_err(|_| invalid("Invalid RSA PKCS#8 private key"))?;
                check_rsa_key(&key.to_public_key())?;
                key.validate()
                    .map_err(|_| invalid("RSA private key components are inconsistent"))?;
                PrivateKey::Rsa(Box::new(key))
            }
            EC => {
                let curve = key_info
                    .algorithm
                    .parameters
                    .ok_or_else(|| invalid("EC named curve is missing"))?
                    .decode_as::<const_oid::ObjectIdentifier>()?;
                match curve {
                    P256 => PrivateKey::P256(
                        p256::ecdsa::SigningKey::from_pkcs8_der(private_key_der)
                            .map_err(|_| invalid("Invalid P-256 PKCS#8 key"))?,
                    ),
                    P384 => PrivateKey::P384(
                        p384::ecdsa::SigningKey::from_pkcs8_der(private_key_der)
                            .map_err(|_| invalid("Invalid P-384 PKCS#8 key"))?,
                    ),
                    _ => {
                        return Err(Error::Unsupported(
                            "Identity supports P-256 and P-384 named curves".into(),
                        ))
                    }
                }
            }
            _ => {
                return Err(Error::Unsupported(
                    "Identity supports RSA, P-256 and P-384 private keys".into(),
                ))
            }
        };
        let public_der = match &key {
            PrivateKey::Rsa(k) => k.to_public_key().to_public_key_der(),
            PrivateKey::P256(k) => k.verifying_key().to_public_key_der(),
            PrivateKey::P384(k) => k.verifying_key().to_public_key_der(),
        }
        .map_err(|_| invalid("Could not derive public key"))?;
        let public = x509_cert::spki::SubjectPublicKeyInfoOwned::from_der(public_der.as_bytes())?;
        let mut certificates = certificate_chain_der
            .iter()
            .map(|c| parse_certificate(c))
            .collect::<Result<Vec<_>>>()?;
        let matching: Vec<_> = certificates
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                let spki = &c.tbs_certificate.subject_public_key_info;
                spki.algorithm.oid == public.algorithm.oid
                    && spki.subject_public_key == public.subject_public_key
                    && (spki.algorithm.oid == RSA
                        || spki.algorithm.parameters == public.algorithm.parameters)
            })
            .map(|(i, _)| i)
            .collect();
        if matching.len() != 1 {
            return Err(invalid(
                "Identity must contain exactly one certificate matching the private key",
            ));
        }
        certificates.swap(0, matching[0]);
        Ok(Self { key, certificates })
    }
    /// PEM certificates and PKCS#8 PRIVATE KEY or ENCRYPTED PRIVATE KEY. Decrypted
    /// intermediate buffers are zeroized; the caller still owns its input buffers.
    pub fn from_pem(
        certificates_pem: &[u8],
        private_key_pem: &[u8],
        password: Option<&str>,
    ) -> Result<Self> {
        if certificates_pem.is_empty()
            || certificates_pem.len() > 4 * 1024 * 1024
            || private_key_pem.len() > 96 * 1024
        {
            return Err(invalid("Identity PEM input exceeds its resource limit"));
        }
        let certificates = crate::certificates::parse_pem_certificates(certificates_pem)?
            .iter()
            .map(Encode::to_der)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let text = std::str::from_utf8(private_key_pem)
            .map_err(|_| invalid("Private key PEM is not UTF-8"))?;
        let mut selected = None;
        for label in ["PRIVATE KEY", "ENCRYPTED PRIVATE KEY"] {
            let begin = format!("-----BEGIN {label}-----");
            let end_marker = format!("-----END {label}-----");
            if let Some(start) = text.find(&begin) {
                if selected.is_some() || text[start + begin.len()..].contains(&begin) {
                    return Err(invalid("PEM identity must contain exactly one private key"));
                }
                let body = &text[start..];
                let end = body
                    .find(&end_marker)
                    .ok_or_else(|| invalid("Unterminated private key PEM"))?
                    + end_marker.len();
                selected = Some(&body[..end]);
            }
        }
        let (label, secret) = der::SecretDocument::from_pem(
            selected.ok_or_else(|| invalid("No PKCS#8 private key found in PEM identity"))?,
        )?;
        match label {
            "PRIVATE KEY" => Self::from_pkcs8(&certificates, secret.as_bytes()),
            "ENCRYPTED PRIVATE KEY" => {
                let password =
                    password.ok_or_else(|| invalid("This private key needs a password"))?;
                let decrypted = crate::pfx::decrypt_pkcs8(secret.as_bytes(), password)?;
                Self::from_pkcs8(&certificates, &decrypted)
            }
            _ => Err(Error::Unsupported(
                "Use PKCS#8 PRIVATE KEY or ENCRYPTED PRIVATE KEY PEM".into(),
            )),
        }
    }
    pub fn from_pkcs12(bytes: &[u8], password: &str) -> Result<Self> {
        crate::pfx::import_pkcs12(bytes, password)
    }
    pub fn info(&self) -> Result<IdentityInfo> {
        Ok(IdentityInfo {
            algorithm: self.algorithm(),
            certificate: certificate_info(&self.certificates[0])?,
            certificate_chain: self
                .certificates
                .iter()
                .map(certificate_info)
                .collect::<Result<_>>()?,
        })
    }
    pub fn algorithm(&self) -> SigningAlgorithm {
        match self.key {
            PrivateKey::Rsa(_) => SigningAlgorithm::RsaSha256,
            PrivateKey::P256(_) => SigningAlgorithm::EcdsaP256Sha256,
            PrivateKey::P384(_) => SigningAlgorithm::EcdsaP384Sha384,
        }
    }
    pub fn certificate_chain_der(&self) -> Result<Vec<Vec<u8>>> {
        self.certificates.iter().map(|c| Ok(c.to_der()?)).collect()
    }
    pub(crate) fn digest_oid(&self) -> const_oid::ObjectIdentifier {
        if self.algorithm() == SigningAlgorithm::EcdsaP384Sha384 {
            SHA384
        } else {
            SHA256
        }
    }
    pub(crate) fn signature_algorithm(&self) -> AlgorithmIdentifierOwned {
        match self.algorithm() {
            SigningAlgorithm::RsaSha256 => rsa_algorithm(RSA_SHA256),
            SigningAlgorithm::EcdsaP256Sha256 => algorithm(ECDSA_SHA256),
            SigningAlgorithm::EcdsaP384Sha384 => algorithm(ECDSA_SHA384),
        }
    }
    pub(crate) fn sign_bytes(&self, bytes: &[u8]) -> Result<Vec<u8>> {
        use p256::ecdsa::signature::Signer;
        let signature = match &self.key {
            PrivateKey::Rsa(key) => key
                .sign_with_rng(
                    &mut rand_core::OsRng,
                    rsa::Pkcs1v15Sign::new::<Sha256>(),
                    &Sha256::digest(bytes),
                )
                .map_err(|_| invalid("RSA signing failed"))?,
            PrivateKey::P256(key) => {
                let sig: p256::ecdsa::Signature = key
                    .try_sign(bytes)
                    .map_err(|_| invalid("ECDSA signing failed"))?;
                sig.to_der().as_bytes().to_vec()
            }
            PrivateKey::P384(key) => {
                let sig: p384::ecdsa::Signature = key
                    .try_sign(bytes)
                    .map_err(|_| invalid("ECDSA signing failed"))?;
                sig.to_der().as_bytes().to_vec()
            }
        };
        // Detect key/provider faults before any PDF completion.
        verify_signature(
            &self.certificates[0].tbs_certificate.subject_public_key_info,
            &self.signature_algorithm(),
            Some(self.digest_oid()),
            bytes,
            &signature,
        )?;
        Ok(signature)
    }
    /// Build detached CMS for the exact immutable reservation. Call complete only
    /// after any requested timestamp has also been acquired and verified.
    pub fn sign_prepared(
        &self,
        prepared: &PreparedPdfSignature,
        signing_time_unix: Option<u64>,
    ) -> Result<Vec<u8>> {
        if let Some(time) = signing_time_unix {
            crate::certificates::validate_profile(
                &self.certificates[0],
                time,
                crate::certificates::Purpose::Document,
                true,
            )?;
        }
        let (a, b) = prepared.signed_slices();
        self.sign_detached(&[a, b], signing_time_unix)
    }
    pub fn sign_pdf(
        &self,
        bytes: &[u8],
        options: crate::SignatureOptions,
        signing_time_unix: u64,
    ) -> Result<Vec<u8>> {
        crate::certificates::validate_profile(
            &self.certificates[0],
            signing_time_unix,
            crate::certificates::Purpose::Document,
            true,
        )?;
        let prepared = crate::prepare_pdf_signature(bytes, options)?;
        let cms = self.sign_prepared(&prepared, Some(signing_time_unix))?;
        prepared.complete(&cms)
    }
}
