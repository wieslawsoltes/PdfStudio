//! Explicit-anchor certificate path validation for document, timestamp and OCSP signing.
use crate::{crypto::*, invalid, Error, Result, ValidationOptions, ValidationState};
use const_oid::{AssociatedOid, ObjectIdentifier as Oid};
use der::{Decode, Encode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use x509_cert::{
    ext::pkix::{
        AuthorityKeyIdentifier, BasicConstraints, ExtendedKeyUsage, KeyUsage, SubjectKeyIdentifier,
    },
    Certificate,
};

pub(crate) const MAX_CERTIFICATES: usize = 64;
pub(crate) const MAX_CERTIFICATE_BYTES: usize = 256 * 1024;
const MAX_PATH_LENGTH: usize = 16;
const MAX_PATH_ATTEMPTS: usize = 256;
const ANY_EKU: Oid = Oid::new_unwrap("2.5.29.37.0");
const DOCUMENT_EKU: Oid = Oid::new_unwrap("1.3.6.1.5.5.7.3.36");
const MICROSOFT_DOCUMENT_EKU: Oid = Oid::new_unwrap("1.3.6.1.4.1.311.10.3.12");
const ADOBE_DOCUMENT_EKU: Oid = Oid::new_unwrap("1.2.840.113583.1.1.5");

#[cfg(test)]
mod profile_tests {
    use super::*;
    #[test]
    fn document_profile_accepts_document_ekus_but_not_server_auth() {
        for oid in [
            DOCUMENT_EKU,
            MICROSOFT_DOCUMENT_EKU,
            ADOBE_DOCUMENT_EKU,
            Oid::new_unwrap("1.3.6.1.5.5.7.3.1"),
        ] {
            let mut cert = parse_certificate(include_bytes!("../tests/fixtures/rsa.der")).unwrap();
            let extensions = cert.tbs_certificate.extensions.get_or_insert_with(Vec::new);
            extensions.retain(|ext| ext.extn_id != ExtendedKeyUsage::OID);
            extensions.push(x509_cert::ext::Extension {
                extn_id: ExtendedKeyUsage::OID,
                critical: true,
                extn_value: der::asn1::OctetString::new(
                    ExtendedKeyUsage(vec![oid]).to_der().unwrap(),
                )
                .unwrap(),
            });
            assert_eq!(
                validate_profile(&cert, 1_795_996_800, Purpose::Document, true).is_ok(),
                oid != Oid::new_unwrap("1.3.6.1.5.5.7.3.1")
            );
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CertificateInfo {
    pub subject: String,
    pub issuer: String,
    pub serial_number: String,
    pub sha256_fingerprint: String,
    pub valid_from_unix: u64,
    pub valid_until_unix: u64,
    pub public_key_algorithm: String,
    pub is_ca: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CertificateChainReport {
    pub status: ValidationState,
    pub trusted: bool,
    pub message: String,
    pub certificates: Vec<CertificateInfo>,
    pub anchor_sha256: Option<String>,
}
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    Document,
    Timestamp,
    Ocsp,
}

pub fn inspect_certificate(der: &[u8]) -> Result<CertificateInfo> {
    certificate_info(&parse_certificate(der)?)
}
pub(crate) fn parse_certificate(bytes: &[u8]) -> Result<Certificate> {
    if bytes.is_empty() || bytes.len() > MAX_CERTIFICATE_BYTES {
        return Err(invalid("A certificate must be 1–262144 bytes"));
    }
    let cert = Certificate::from_der(bytes)?;
    if cert
        .tbs_certificate
        .extensions
        .as_ref()
        .is_some_and(|v| v.len() > 64)
    {
        return Err(invalid("Certificate has too many extensions"));
    }
    Ok(cert)
}
pub(crate) fn certificate_info(cert: &Certificate) -> Result<CertificateInfo> {
    let tbs = &cert.tbs_certificate;
    Ok(CertificateInfo {
        subject: tbs.subject.to_string(),
        issuer: tbs.issuer.to_string(),
        serial_number: hex(tbs.serial_number.as_bytes()),
        sha256_fingerprint: hex(&hash(SHA256, &[&cert.to_der()?])?),
        valid_from_unix: tbs.validity.not_before.to_unix_duration().as_secs(),
        valid_until_unix: tbs.validity.not_after.to_unix_duration().as_secs(),
        public_key_algorithm: tbs.subject_public_key_info.algorithm.oid.to_string(),
        is_ca: tbs.get::<BasicConstraints>()?.is_some_and(|(_, b)| b.ca),
    })
}
/// Anchors are accepted only from `options.trusted_roots_der`. Included/self-signed
/// certificates never become anchors merely because a PDF supplied them.
pub fn validate_certificate_chain(
    leaf_der: &[u8],
    chain_der: &[Vec<u8>],
    options: &ValidationOptions,
) -> Result<CertificateChainReport> {
    options.validate()?;
    let leaf = parse_certificate(leaf_der)?;
    let chain = parse_certificates(chain_der)?;
    validate_chain(&leaf, &chain, options, Purpose::Document)
}
pub(crate) fn parse_certificates(bytes: &[Vec<u8>]) -> Result<Vec<Certificate>> {
    if bytes.len() > MAX_CERTIFICATES {
        return Err(invalid("Too many certificates (maximum 64)"));
    }
    bytes.iter().map(|c| parse_certificate(c)).collect()
}
pub(crate) fn validate_chain(
    leaf: &Certificate,
    included: &[Certificate],
    options: &ValidationOptions,
    purpose: Purpose,
) -> Result<CertificateChainReport> {
    let initial_info = vec![certificate_info(leaf)?];
    let failure = |e: Error| CertificateChainReport {
        status: match e {
            Error::Unsupported(_) => ValidationState::Unsupported,
            _ => ValidationState::Invalid,
        },
        trusted: false,
        message: e.to_string(),
        certificates: initial_info.clone(),
        anchor_sha256: None,
    };
    if let Err(e) = validate_profile(leaf, options.verification_time_unix, purpose, true) {
        return Ok(failure(e));
    }
    if included.len() > MAX_CERTIFICATES {
        return Err(invalid("CMS includes too many certificates"));
    }
    let roots = parse_certificates(&options.trusted_roots_der)?;
    let mut candidates = included.to_vec();
    candidates.extend(parse_certificates(&options.intermediates_der)?);
    candidates.extend(roots.iter().cloned());
    // Duplicate certificates must not cause repeated path searches.
    let mut seen = BTreeSet::new();
    candidates.retain(|c| c.to_der().is_ok_and(|d| seen.insert(d)));
    if candidates.len() > MAX_CERTIFICATES * 3 {
        return Err(invalid("Certificate pool is too large"));
    }
    let mut path = vec![leaf.clone()];
    let mut attempts = 0;
    let mut last_error = None;
    let found = search_path(
        &mut path,
        &candidates,
        &roots,
        options,
        purpose,
        &mut attempts,
        &mut last_error,
    )?;
    if found {
        let infos = path
            .iter()
            .map(certificate_info)
            .collect::<Result<Vec<_>>>()?;
        let anchor = infos.last().map(|i| i.sha256_fingerprint.clone());
        Ok(CertificateChainReport { status: ValidationState::Valid, trusted: true,
            message: "Certificate path validates to an explicitly trusted anchor at the supplied verification time; revocation is reported separately".into(),
            certificates: infos, anchor_sha256: anchor })
    } else if let Some(e) = last_error {
        Ok(failure(e))
    } else {
        Ok(CertificateChainReport {
            status: ValidationState::Indeterminate,
            trusted: false,
            message: if roots.is_empty() {
                "No trusted roots were supplied".into()
            } else {
                "No complete valid path to an explicitly trusted root was found".into()
            },
            certificates: initial_info,
            anchor_sha256: None,
        })
    }
}
fn search_path(
    path: &mut Vec<Certificate>,
    candidates: &[Certificate],
    roots: &[Certificate],
    options: &ValidationOptions,
    purpose: Purpose,
    attempts: &mut usize,
    last_error: &mut Option<Error>,
) -> Result<bool> {
    let current = path
        .last()
        .ok_or_else(|| invalid("Empty certificate path"))?
        .clone();
    if roots.contains(&current) {
        return Ok(true);
    }
    if path.len() >= MAX_PATH_LENGTH {
        *last_error = Some(invalid("Certificate path exceeds 16 certificates"));
        return Ok(false);
    }
    for issuer in candidates {
        if current.tbs_certificate.issuer != issuer.tbs_certificate.subject || path.contains(issuer)
        {
            continue;
        }
        *attempts += 1;
        if *attempts > MAX_PATH_ATTEMPTS {
            return Err(invalid(
                "Certificate path search exceeded its bounded work budget",
            ));
        }
        let result = (|| {
            validate_profile(issuer, options.verification_time_unix, purpose, false)?;
            let bc = issuer
                .tbs_certificate
                .get::<BasicConstraints>()?
                .ok_or_else(|| invalid("Issuer has no CA basic constraints"))?
                .1;
            if !bc.ca {
                return Err(invalid("Issuer certificate is not a CA"));
            }
            let ca_below = path
                .iter()
                .skip(1)
                .filter(|c| c.tbs_certificate.subject != c.tbs_certificate.issuer)
                .count();
            if bc
                .path_len_constraint
                .is_some_and(|max| ca_below > max as usize)
            {
                return Err(invalid("CA path length constraint is exceeded"));
            }
            if issuer
                .tbs_certificate
                .get::<KeyUsage>()?
                .is_some_and(|(_, k)| !k.key_cert_sign())
            {
                return Err(invalid(
                    "Issuer key usage does not allow certificate signing",
                ));
            }
            verify_certificate_issued_by(&current, issuer)
        })();
        if let Err(e) = result {
            *last_error = Some(e);
            continue;
        }
        path.push(issuer.clone());
        if search_path(
            path, candidates, roots, options, purpose, attempts, last_error,
        )? {
            return Ok(true);
        }
        path.pop();
    }
    Ok(false)
}
pub(crate) fn verify_certificate_issued_by(cert: &Certificate, issuer: &Certificate) -> Result<()> {
    let tbs = &cert.tbs_certificate;
    if tbs.issuer != issuer.tbs_certificate.subject {
        return Err(invalid("Certificate issuer name does not match"));
    }
    if tbs.signature != cert.signature_algorithm {
        return Err(invalid("Certificate signature algorithms disagree"));
    }
    if let Some((_, aki)) = tbs.get::<AuthorityKeyIdentifier>()? {
        if let Some(id) = aki.key_identifier {
            if let Some((_, ski)) = issuer.tbs_certificate.get::<SubjectKeyIdentifier>()? {
                if id != ski.0 {
                    return Err(invalid(
                        "Authority and subject key identifiers do not match",
                    ));
                }
            }
        }
        if aki
            .authority_cert_serial_number
            .is_some_and(|s| s != issuer.tbs_certificate.serial_number)
        {
            return Err(invalid("Authority certificate serial does not match"));
        }
        if let Some(names) = aki.authority_cert_issuer {
            use x509_cert::ext::pkix::name::GeneralName;
            if !names.iter().any(|n| matches!(n, GeneralName::DirectoryName(name) if name == &issuer.tbs_certificate.issuer)) {
                return Err(invalid("Authority certificate issuer does not match"));
            }
        }
    }
    verify_signature(
        &issuer.tbs_certificate.subject_public_key_info,
        &cert.signature_algorithm,
        None,
        &tbs.to_der()?,
        cert.signature
            .as_bytes()
            .ok_or_else(|| invalid("Certificate signature is not byte-aligned"))?,
    )
}
pub(crate) fn validate_profile(
    cert: &Certificate,
    time: u64,
    purpose: Purpose,
    leaf: bool,
) -> Result<()> {
    let tbs = &cert.tbs_certificate;
    if time < tbs.validity.not_before.to_unix_duration().as_secs() {
        return Err(invalid(
            "Certificate is not yet valid at the verification time",
        ));
    }
    if time > tbs.validity.not_after.to_unix_duration().as_secs() {
        return Err(invalid("Certificate has expired at the verification time"));
    }
    let mut seen = BTreeSet::new();
    for ext in tbs.extensions.as_deref().unwrap_or_default() {
        if !seen.insert(ext.extn_id) {
            return Err(invalid("Certificate contains duplicate extensions"));
        }
        let supported = [
            BasicConstraints::OID,
            KeyUsage::OID,
            ExtendedKeyUsage::OID,
            SubjectKeyIdentifier::OID,
            AuthorityKeyIdentifier::OID,
        ];
        // Policy/name constraints affect all subordinate certificates, even if an
        // issuer incorrectly marks them noncritical. Never silently ignore them.
        let constrains_path = matches!(
            ext.extn_id.to_string().as_str(),
            "2.5.29.30" | "2.5.29.33" | "2.5.29.36" | "2.5.29.54"
        );
        if constrains_path || (ext.critical && !supported.contains(&ext.extn_id)) {
            return Err(Error::Unsupported(format!("Certificate extension {} requires a path-policy validator not enabled by this profile", ext.extn_id)));
        }
    }
    tbs.get::<BasicConstraints>()?;
    tbs.get::<SubjectKeyIdentifier>()?;
    tbs.get::<AuthorityKeyIdentifier>()?;
    if leaf
        && tbs.get::<KeyUsage>()?.is_some_and(|(_, k)| {
            !k.digital_signature() && !(purpose == Purpose::Document && k.non_repudiation())
        })
    {
        return Err(invalid(
            "Certificate key usage does not allow this signature",
        ));
    }
    let eku = tbs.get::<ExtendedKeyUsage>()?;
    let required = match purpose {
        Purpose::Document => DOCUMENT_EKU,
        Purpose::Timestamp => TIMESTAMP_EKU,
        Purpose::Ocsp => OCSP_EKU,
    };
    if let Some((critical, usage)) = &eku {
        let document_usage = purpose == Purpose::Document
            && [MICROSOFT_DOCUMENT_EKU, ADOBE_DOCUMENT_EKU]
                .iter()
                .any(|oid| usage.0.contains(oid));
        if !usage.0.contains(&required) && !usage.0.contains(&ANY_EKU) && !document_usage {
            return Err(invalid(
                "Certificate extended key usage excludes the requested signing purpose",
            ));
        }
        if leaf
            && purpose == Purpose::Timestamp
            && (!critical || usage.0.len() != 1 || usage.0[0] != TIMESTAMP_EKU)
        {
            return Err(invalid(
                "Timestamp signing requires an exclusive critical timeStamping extended key usage",
            ));
        }
    } else if leaf && purpose != Purpose::Document {
        return Err(invalid(
            "Certificate is missing the required extended key usage",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicCertificate {
    pub der: Vec<u8>,
    pub info: CertificateInfo,
}
/// Decode public PEM/DER certificate bundles without importing them as trust roots.
pub fn inspect_certificate_bundle(bytes: &[u8]) -> Result<Vec<PublicCertificate>> {
    if bytes.is_empty() || bytes.len() > 4 * 1024 * 1024 {
        return Err(invalid("Certificate bundle must be at most 4 MiB"));
    }
    let certs = if bytes.starts_with(b"-----BEGIN") {
        parse_pem_certificates(bytes)?
    } else if let Ok(cert) = parse_certificate(bytes) {
        vec![cert]
    } else {
        let container = cms::content_info::ContentInfo::from_der(bytes)?;
        if container.content_type != SIGNED_DATA {
            return Err(invalid(
                "Expected X.509 certificates or a CMS certificate bundle",
            ));
        }
        let sd = container
            .content
            .decode_as::<cms::signed_data::SignedData>()?;
        crate::cms_signing::cms_certificates(&sd)?
    };
    if certs.is_empty() || certs.len() > MAX_CERTIFICATES {
        return Err(invalid("Certificate bundle must contain 1–64 certificates"));
    }
    certs
        .iter()
        .map(|c| {
            Ok(PublicCertificate {
                der: c.to_der()?,
                info: certificate_info(c)?,
            })
        })
        .collect()
}

pub(crate) fn parse_pem_certificates(bytes: &[u8]) -> Result<Vec<Certificate>> {
    use der::DecodePem;
    if bytes.is_empty() || bytes.len() > 4 * 1024 * 1024 {
        return Err(invalid("PEM bundle must be at most 4 MiB"));
    }
    let mut text = std::str::from_utf8(bytes).map_err(|_| invalid("PEM bundle is not UTF-8"))?;
    let mut certs = Vec::new();
    const START: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    while let Some(start) = text.find(START) {
        let body = &text[start..];
        let end = body
            .find(END)
            .ok_or_else(|| invalid("Unterminated PEM certificate"))?
            + END.len();
        let cert = Certificate::from_pem(&body[..end])?;
        parse_certificate(&cert.to_der()?)?;
        certs.push(cert);
        if certs.len() > MAX_CERTIFICATES {
            return Err(invalid("PEM bundle has too many certificates"));
        }
        text = &body[end..];
    }
    if certs.is_empty() {
        return Err(invalid("PEM bundle contains no certificates"));
    }
    Ok(certs)
}
