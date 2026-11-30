//! Offline OCSP/CRL evidence validation. Status is never inferred from a URL or
//! an unsigned response, and missing evidence is distinct from a good response.
use crate::{
    certificates::{
        certificate_info, parse_certificate, validate_profile, verify_certificate_issued_by,
        Purpose,
    },
    crypto::*,
    invalid, CertificateChainReport, Error, Result, ValidationOptions,
};
use const_oid::ObjectIdentifier as Oid;
use der::{
    asn1::{Null, OctetString},
    Decode, Encode,
};
use rand_core::RngCore;
use serde::{Deserialize, Serialize};
use sha1::Digest;
use x509_cert::{
    crl::CertificateList,
    ext::{
        pkix::{
            crl::{CrlNumber, CrlReason},
            AuthorityKeyIdentifier, KeyUsage, SubjectKeyIdentifier,
        },
        Extension, Extensions,
    },
    Certificate,
};
use x509_ocsp::{
    BasicOcspResponse, CertId, CertStatus, OcspRequest, OcspResponse, OcspResponseStatus, Request,
    ResponderId, TbsRequest,
};

const BASIC_OCSP: Oid = Oid::new_unwrap("1.3.6.1.5.5.7.48.1.1");
const OCSP_NONCE: Oid = Oid::new_unwrap("1.3.6.1.5.5.7.48.1.2");
const OCSP_NO_CHECK: Oid = Oid::new_unwrap("1.3.6.1.5.5.7.48.1.5");
const AKI: Oid = Oid::new_unwrap("2.5.29.35");
const CRL_NUMBER: Oid = Oid::new_unwrap("2.5.29.20");
const CRL_REASON: Oid = Oid::new_unwrap("2.5.29.21");
const INVALIDITY_DATE: Oid = Oid::new_unwrap("2.5.29.24");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RevocationState {
    Good,
    Revoked,
    Unknown,
    NotChecked,
    Invalid,
    Stale,
    Unsupported,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevocationEvidenceReport {
    pub kind: String,
    pub sha256: String,
    pub status: RevocationState,
    pub message: String,
    pub this_update_unix: Option<u64>,
    pub next_update_unix: Option<u64>,
    pub revoked_at_unix: Option<u64>,
    pub nonce_checked: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CertificateRevocationReport {
    pub certificate_sha256: String,
    pub status: RevocationState,
    pub evidence: Vec<RevocationEvidenceReport>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevocationReport {
    pub status: RevocationState,
    pub message: String,
    pub certificates: Vec<CertificateRevocationReport>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcspEvidenceRequest {
    pub der: Vec<u8>,
    pub nonce: Vec<u8>,
}

/// Nonce-bearing unsigned OCSP request using SHA-256 CertID. The host chooses a
/// responder endpoint; this function does not follow certificate-provided URLs.
pub fn create_ocsp_request(
    certificate_der: &[u8],
    issuer_der: &[u8],
) -> Result<OcspEvidenceRequest> {
    let cert = parse_certificate(certificate_der)?;
    let issuer = parse_certificate(issuer_der)?;
    verify_certificate_issued_by(&cert, &issuer)?;
    let id = cert_id(&cert, &issuer, SHA256)?;
    let mut nonce = vec![0u8; 16];
    rand_core::OsRng
        .try_fill_bytes(&mut nonce)
        .map_err(|_| invalid("Secure random source is unavailable"))?;
    let extension = Extension {
        extn_id: OCSP_NONCE,
        critical: false,
        extn_value: OctetString::new(OctetString::new(nonce.as_slice())?.to_der()?)?,
    };
    let request = OcspRequest {
        tbs_request: TbsRequest {
            request_list: vec![Request {
                req_cert: id,
                single_request_extensions: None,
            }],
            request_extensions: Some(vec![extension]),
            ..Default::default()
        },
        optional_signature: None,
    };
    Ok(OcspEvidenceRequest {
        der: request.to_der()?,
        nonce,
    })
}
fn cert_id(cert: &Certificate, issuer: &Certificate, digest: Oid) -> Result<CertId> {
    let subject = issuer.tbs_certificate.subject.to_der()?;
    let key = issuer
        .tbs_certificate
        .subject_public_key_info
        .subject_public_key
        .as_bytes()
        .ok_or_else(|| invalid("Issuer public key is not byte-aligned"))?;
    let hash_id = |bytes: &[u8]| {
        if digest == SHA1 {
            Ok(sha1::Sha1::digest(bytes).to_vec())
        } else {
            hash(digest, &[bytes])
        }
    };
    Ok(CertId {
        hash_algorithm: algorithm(digest),
        issuer_name_hash: OctetString::new(hash_id(&subject)?)?,
        issuer_key_hash: OctetString::new(hash_id(key)?)?,
        serial_number: cert.tbs_certificate.serial_number.clone(),
    })
}
fn bounded_evidence(bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() || bytes.len() > 4 * 1024 * 1024 {
        return Err(invalid("Revocation evidence must be at most 4 MiB"));
    }
    Ok(())
}
fn check_extensions(extensions: &Option<Extensions>, critical_supported: &[Oid]) -> Result<()> {
    let extensions = extensions.as_deref().unwrap_or_default();
    if extensions.len() > 64 {
        return Err(invalid("Too many revocation extensions"));
    }
    let mut seen = std::collections::BTreeSet::new();
    for ext in extensions {
        if !seen.insert(ext.extn_id) {
            return Err(invalid("Duplicate revocation extension"));
        }
        if ext.critical && !critical_supported.contains(&ext.extn_id) {
            return Err(Error::Unsupported(format!(
                "Unsupported critical revocation extension {}",
                ext.extn_id
            )));
        }
    }
    Ok(())
}
fn freshness(this: u64, next: Option<u64>, options: &ValidationOptions) -> Result<()> {
    let now = options.verification_time_unix;
    if this > now.saturating_add(options.clock_skew_seconds) {
        return Err(invalid("Revocation evidence is dated in the future"));
    }
    if next.is_some_and(|n| n < this) {
        return Err(invalid("Revocation nextUpdate precedes thisUpdate"));
    }
    if next.is_some_and(|n| now > n.saturating_add(options.clock_skew_seconds))
        || now.saturating_sub(this) > options.max_evidence_age_seconds
    {
        return Err(invalid(
            "Revocation evidence is stale for the configured freshness policy",
        ));
    }
    Ok(())
}
fn outcome(
    kind: &str,
    bytes: &[u8],
    status: RevocationState,
    message: impl Into<String>,
    this: Option<u64>,
    next: Option<u64>,
    revoked: Option<u64>,
    nonce: bool,
) -> Result<RevocationEvidenceReport> {
    Ok(RevocationEvidenceReport {
        kind: kind.into(),
        sha256: hex(&hash(SHA256, &[bytes])?),
        status,
        message: message.into(),
        this_update_unix: this,
        next_update_unix: next,
        revoked_at_unix: revoked,
        nonce_checked: nonce,
    })
}
/// Verify full direct CRLs. Delta, partitioned and indirect CRLs are explicitly
/// unsupported instead of being treated as complete revocation coverage.
pub fn verify_crl(
    certificate_der: &[u8],
    issuer_der: &[u8],
    crl_der: &[u8],
    options: &ValidationOptions,
) -> Result<RevocationEvidenceReport> {
    options.validate()?;
    let cert = parse_certificate(certificate_der)?;
    let issuer = parse_certificate(issuer_der)?;
    verify_crl_inner(&cert, &issuer, crl_der, options)
}
fn verify_crl_inner(
    cert: &Certificate,
    issuer: &Certificate,
    crl_der: &[u8],
    options: &ValidationOptions,
) -> Result<RevocationEvidenceReport> {
    bounded_evidence(crl_der)?;
    verify_certificate_issued_by(cert, issuer)?;
    let crl = CertificateList::from_der(crl_der)?;
    let tbs = &crl.tbs_cert_list;
    if tbs.issuer != issuer.tbs_certificate.subject || tbs.signature != crl.signature_algorithm {
        return Err(invalid("CRL issuer or signature algorithm does not match"));
    }
    if issuer
        .tbs_certificate
        .get::<KeyUsage>()?
        .is_some_and(|(_, k)| !k.crl_sign())
    {
        return Err(invalid("Issuer key usage does not allow CRL signing"));
    }
    check_extensions(&tbs.crl_extensions, &[AKI, CRL_NUMBER])?;
    for ext in tbs.crl_extensions.as_deref().unwrap_or_default() {
        if ext.extn_id == CRL_NUMBER {
            let number = CrlNumber::from_der(ext.extn_value.as_bytes())?;
            if number.0.as_bytes().len() > 20 {
                return Err(invalid("CRL number exceeds RFC 5280's 20-octet limit"));
            }
        }
        if matches!(
            ext.extn_id.to_string().as_str(),
            "2.5.29.27" | "2.5.29.28" | "2.5.29.46"
        ) {
            return Err(Error::Unsupported("Delta, indirect or partitioned CRL processing requires a complete distribution-point evaluator".into()));
        }
        if ext.extn_id == AKI {
            let aki = AuthorityKeyIdentifier::from_der(ext.extn_value.as_bytes())?;
            if let (Some(id), Some((_, ski))) = (
                aki.key_identifier,
                issuer.tbs_certificate.get::<SubjectKeyIdentifier>()?,
            ) {
                if id != ski.0 {
                    return Err(invalid(
                        "CRL authority key identifier does not match issuer",
                    ));
                }
            }
            if aki
                .authority_cert_serial_number
                .is_some_and(|n| n != issuer.tbs_certificate.serial_number)
            {
                return Err(invalid("CRL authority serial does not match issuer"));
            }
        }
    }
    verify_signature(
        &issuer.tbs_certificate.subject_public_key_info,
        &crl.signature_algorithm,
        None,
        &tbs.to_der()?,
        crl.signature
            .as_bytes()
            .ok_or_else(|| invalid("CRL signature is not byte-aligned"))?,
    )?;
    let this = tbs.this_update.to_unix_duration().as_secs();
    let next = tbs.next_update.map(|t| t.to_unix_duration().as_secs());
    if next.is_none() {
        return Err(invalid("A current complete CRL requires nextUpdate"));
    }
    if let Err(e) = freshness(this, next, options) {
        return outcome(
            "crl",
            crl_der,
            if e.to_string().contains("stale") {
                RevocationState::Stale
            } else {
                RevocationState::Invalid
            },
            e.to_string(),
            Some(this),
            next,
            None,
            false,
        );
    }
    let revoked = tbs.revoked_certificates.as_deref().unwrap_or_default();
    if revoked.len() > 100_000 {
        return Err(invalid("CRL has too many revoked certificate records"));
    }
    let mut serials = std::collections::BTreeSet::new();
    for entry in revoked {
        if !serials.insert(entry.serial_number.as_bytes()) {
            return Err(invalid("CRL contains duplicate revoked serial numbers"));
        }
        check_extensions(&entry.crl_entry_extensions, &[CRL_REASON, INVALIDITY_DATE])?;
        for ext in entry.crl_entry_extensions.as_deref().unwrap_or_default() {
            if ext.extn_id == CRL_REASON {
                let reason = CrlReason::from_der(ext.extn_value.as_bytes())?;
                if reason == CrlReason::RemoveFromCRL {
                    return Err(invalid("removeFromCRL is valid only in a delta CRL"));
                }
            } else if ext.extn_id == INVALIDITY_DATE {
                der::asn1::GeneralizedTime::from_der(ext.extn_value.as_bytes())?;
            }
        }
        if entry
            .crl_entry_extensions
            .as_ref()
            .is_some_and(|extensions| {
                extensions
                    .iter()
                    .any(|e| e.extn_id.to_string() == "2.5.29.29")
            })
        {
            return Err(Error::Unsupported(
                "Indirect CRL entries are not supported".into(),
            ));
        }
        if entry.serial_number == cert.tbs_certificate.serial_number {
            return outcome(
                "crl",
                crl_der,
                RevocationState::Revoked,
                "Certificate serial is present in a verified current CRL",
                Some(this),
                next,
                Some(entry.revocation_date.to_unix_duration().as_secs()),
                false,
            );
        }
    }
    outcome(
        "crl",
        crl_der,
        RevocationState::Good,
        "Verified current complete CRL does not list this certificate",
        Some(this),
        next,
        None,
        false,
    )
}
/// Verify CertID, responder authorization, response signature, freshness, and an
/// optional request nonce. A responder certificate does not become a trust anchor.
pub fn verify_ocsp(
    certificate_der: &[u8],
    issuer_der: &[u8],
    response_der: &[u8],
    expected_nonce: Option<&[u8]>,
    options: &ValidationOptions,
) -> Result<RevocationEvidenceReport> {
    options.validate()?;
    let cert = parse_certificate(certificate_der)?;
    let issuer = parse_certificate(issuer_der)?;
    verify_ocsp_inner(&cert, &issuer, response_der, expected_nonce, options)
}
fn verify_ocsp_inner(
    cert: &Certificate,
    issuer: &Certificate,
    bytes: &[u8],
    expected_nonce: Option<&[u8]>,
    options: &ValidationOptions,
) -> Result<RevocationEvidenceReport> {
    bounded_evidence(bytes)?;
    verify_certificate_issued_by(cert, issuer)?;
    let response = OcspResponse::from_der(bytes)?;
    if response.response_status != OcspResponseStatus::Successful {
        return Err(invalid(format!(
            "OCSP responder returned {:?}",
            response.response_status
        )));
    }
    let response = response
        .response_bytes
        .ok_or_else(|| invalid("OCSP response has no responseBytes"))?;
    if response.response_type != BASIC_OCSP {
        return Err(Error::Unsupported(
            "Only BasicOCSPResponse is supported".into(),
        ));
    }
    let basic = BasicOcspResponse::from_der(response.response.as_bytes())?;
    let data = &basic.tbs_response_data;
    if data.responses.is_empty()
        || data.responses.len() > 256
        || basic.certs.as_ref().is_some_and(|c| c.len() > 16)
    {
        return Err(invalid("OCSP response count exceeds its resource limit"));
    }
    check_extensions(&data.response_extensions, &[OCSP_NONCE])?;
    if let Some(nonce) = expected_nonce {
        if !(8..=32).contains(&nonce.len()) {
            return Err(invalid("OCSP nonce must be 8–32 bytes"));
        }
        let actual = data
            .response_extensions
            .as_deref()
            .unwrap_or_default()
            .iter()
            .find(|e| e.extn_id == OCSP_NONCE)
            .ok_or_else(|| invalid("OCSP response omitted the requested nonce"))?;
        if OctetString::from_der(actual.extn_value.as_bytes())?.as_bytes() != nonce {
            return Err(invalid("OCSP response nonce does not match the request"));
        }
    }
    let produced = data.produced_at.0.to_unix_duration().as_secs();
    if produced
        > options
            .verification_time_unix
            .saturating_add(options.clock_skew_seconds)
    {
        return Err(invalid("OCSP producedAt is in the future"));
    }
    let matches_responder = |candidate: &Certificate| -> bool {
        match &data.responder_id {
            ResponderId::ByName(name) => name == &candidate.tbs_certificate.subject,
            ResponderId::ByKey(key) => candidate
                .tbs_certificate
                .subject_public_key_info
                .subject_public_key
                .as_bytes()
                .is_some_and(|bits| sha1::Sha1::digest(bits).as_slice() == key.as_bytes()),
        }
    };
    let mut candidates = vec![issuer.clone()];
    candidates.extend(basic.certs.clone().unwrap_or_default());
    candidates.dedup();
    let mut verified = false;
    for responder in candidates.iter().filter(|c| matches_responder(c)) {
        let authorized = if responder == issuer {
            true
        } else {
            verify_certificate_issued_by(responder, issuer).is_ok()
                && validate_profile(responder, produced, Purpose::Ocsp, true).is_ok()
        };
        if !authorized {
            continue;
        }
        if verify_signature(
            &responder.tbs_certificate.subject_public_key_info,
            &basic.signature_algorithm,
            None,
            &data.to_der()?,
            basic
                .signature
                .as_bytes()
                .ok_or_else(|| invalid("OCSP signature is not byte-aligned"))?,
        )
        .is_err()
        {
            continue;
        }
        if responder != issuer {
            let no_check = responder
                .tbs_certificate
                .extensions
                .as_deref()
                .unwrap_or_default()
                .iter()
                .find(|e| e.extn_id == OCSP_NO_CHECK)
                .is_some_and(|e| Null::from_der(e.extn_value.as_bytes()).is_ok());
            if !no_check
                && !options.crls_der.iter().any(|crl| {
                    verify_crl_inner(responder, issuer, crl, options)
                        .is_ok_and(|r| r.status == RevocationState::Good)
                })
            {
                return outcome("ocsp", bytes, RevocationState::Unknown, "Delegated OCSP response verifies, but the responder certificate needs revocation evidence or id-pkix-ocsp-nocheck", None, None, None, expected_nonce.is_some());
            }
        }
        verified = true;
        break;
    }
    if !verified {
        return Err(invalid(
            "OCSP signature has no authorized cryptographically verified responder",
        ));
    }
    let mut matching = Vec::new();
    for single in &data.responses {
        if !absent_or_null(&single.cert_id.hash_algorithm.parameters) {
            return Err(invalid("Invalid OCSP CertID hash parameters"));
        }
        let digest = single.cert_id.hash_algorithm.oid;
        if !matches!(digest, SHA1 | SHA256 | SHA384 | SHA512) {
            continue;
        }
        let expected = cert_id(cert, issuer, digest)?;
        if single.cert_id.serial_number == expected.serial_number
            && single.cert_id.issuer_name_hash == expected.issuer_name_hash
            && single.cert_id.issuer_key_hash == expected.issuer_key_hash
        {
            matching.push(single);
        }
    }
    if matching.len() != 1 {
        return Err(invalid(
            "OCSP response must contain exactly one matching CertID",
        ));
    }
    let single = matching[0];
    check_extensions(&single.single_extensions, &[])?;
    let this = single.this_update.0.to_unix_duration().as_secs();
    let next = single.next_update.map(|t| t.0.to_unix_duration().as_secs());
    if produced.saturating_add(options.clock_skew_seconds) < this {
        return Err(invalid("OCSP producedAt precedes thisUpdate"));
    }
    if let Err(e) = freshness(this, next, options) {
        return outcome(
            "ocsp",
            bytes,
            if e.to_string().contains("stale") {
                RevocationState::Stale
            } else {
                RevocationState::Invalid
            },
            e.to_string(),
            Some(this),
            next,
            None,
            expected_nonce.is_some(),
        );
    }
    let (state, message, revoked) = match single.cert_status {
        CertStatus::Good(_) => (
            RevocationState::Good,
            "Authorized OCSP responder reports this certificate as good",
            None,
        ),
        CertStatus::Revoked(info) => (
            RevocationState::Revoked,
            "Authorized OCSP responder reports this certificate as revoked",
            Some(info.revocation_time.0.to_unix_duration().as_secs()),
        ),
        CertStatus::Unknown(_) => (
            RevocationState::Unknown,
            "Authorized OCSP responder does not know this certificate",
            None,
        ),
    };
    outcome(
        "ocsp",
        bytes,
        state,
        message,
        Some(this),
        next,
        revoked,
        expected_nonce.is_some(),
    )
}
pub(crate) fn check_revocation_for_chain(
    leaf: &Certificate,
    included: &[Certificate],
    options: &ValidationOptions,
    trust: &CertificateChainReport,
) -> Result<RevocationReport> {
    if options.ocsp_responses_der.is_empty() && options.crls_der.is_empty() {
        return Ok(RevocationReport { status: RevocationState::NotChecked, message: "No revocation evidence was supplied; certificate trust does not imply a revocation check".into(), certificates: Vec::new() });
    }
    let mut pool = included.to_vec();
    for der in options
        .trusted_roots_der
        .iter()
        .chain(options.intermediates_der.iter())
    {
        let cert = parse_certificate(der)?;
        if !pool.contains(&cert) {
            pool.push(cert);
        }
    }
    let mut targets = vec![leaf.clone()];
    for info in trust.certificates.iter().skip(1) {
        if trust.anchor_sha256.as_ref() == Some(&info.sha256_fingerprint) {
            continue;
        }
        if let Some(cert) = pool.iter().find(|c| {
            certificate_info(c).is_ok_and(|i| i.sha256_fingerprint == info.sha256_fingerprint)
        }) {
            targets.push(cert.clone());
        }
    }
    let mut reports = Vec::new();
    for cert in targets {
        let fingerprint = certificate_info(&cert)?.sha256_fingerprint;
        if trust.anchor_sha256.as_ref() == Some(&fingerprint) {
            continue;
        }
        let Some(issuer) = pool
            .iter()
            .find(|issuer| verify_certificate_issued_by(&cert, issuer).is_ok())
        else {
            reports.push(CertificateRevocationReport {
                certificate_sha256: fingerprint,
                status: RevocationState::Unknown,
                evidence: Vec::new(),
            });
            continue;
        };
        let mut evidence = Vec::new();
        for (kind, bytes) in options
            .ocsp_responses_der
            .iter()
            .map(|b| ("ocsp", b))
            .chain(options.crls_der.iter().map(|b| ("crl", b)))
        {
            let result = if kind == "ocsp" {
                verify_ocsp_inner(&cert, issuer, bytes, None, options)
            } else {
                verify_crl_inner(&cert, issuer, bytes, options)
            };
            evidence.push(match result {
                Ok(report) => report,
                Err(error) => outcome(
                    kind,
                    bytes,
                    if matches!(error, Error::Unsupported(_)) {
                        RevocationState::Unsupported
                    } else {
                        RevocationState::Invalid
                    },
                    error.to_string(),
                    None,
                    None,
                    None,
                    false,
                )?,
            });
        }
        let state = if evidence
            .iter()
            .any(|e| e.status == RevocationState::Revoked)
        {
            RevocationState::Revoked
        } else if evidence.iter().any(|e| e.status == RevocationState::Good) {
            RevocationState::Good
        } else if evidence.iter().any(|e| e.status == RevocationState::Stale) {
            RevocationState::Stale
        } else {
            RevocationState::Unknown
        };
        reports.push(CertificateRevocationReport {
            certificate_sha256: fingerprint,
            status: state,
            evidence,
        });
    }
    let status = if reports.iter().any(|r| r.status == RevocationState::Revoked) {
        RevocationState::Revoked
    } else if !reports.is_empty() && reports.iter().all(|r| r.status == RevocationState::Good) {
        RevocationState::Good
    } else if reports.is_empty() {
        RevocationState::NotChecked
    } else {
        RevocationState::Unknown
    };
    let message = match status {
        RevocationState::Good => {
            "Current verified evidence covers every non-anchor certificate in the validated path"
        }
        RevocationState::Revoked => "Verified evidence reports a certificate as revoked",
        RevocationState::NotChecked => {
            "The signer is an explicit trust anchor; anchor revocation policy belongs to the caller"
        }
        _ => "Current verified evidence does not cover every non-anchor certificate",
    };
    Ok(RevocationReport {
        status,
        message: message.into(),
        certificates: reports,
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevocationEvidenceInfo {
    pub kind: String,
    pub sha256: String,
    pub bytes: usize,
    pub entries: usize,
    pub signature_verified: bool,
}
/// Structural import inspection only. A signed evidence file is not verified
/// until it is bound to a certificate/issuer and a freshness/trust policy.
pub fn inspect_revocation_evidence(bytes: &[u8], kind: &str) -> Result<RevocationEvidenceInfo> {
    bounded_evidence(bytes)?;
    let entries = match kind {
        "crl" => CertificateList::from_der(bytes)?
            .tbs_cert_list
            .revoked_certificates
            .map_or(0, |v| v.len()),
        "ocsp" => {
            let response = OcspResponse::from_der(bytes)?;
            if response.response_status != OcspResponseStatus::Successful {
                return Err(invalid("OCSP import requires a successful response"));
            }
            let payload = response
                .response_bytes
                .ok_or_else(|| invalid("OCSP response payload is missing"))?;
            if payload.response_type != BASIC_OCSP {
                return Err(Error::Unsupported(
                    "Only BasicOCSPResponse is supported".into(),
                ));
            }
            let basic = BasicOcspResponse::from_der(payload.response.as_bytes())?;
            if basic.tbs_response_data.responses.len() > 256 {
                return Err(invalid("OCSP response has too many entries"));
            }
            basic.tbs_response_data.responses.len()
        }
        _ => return Err(invalid("Evidence kind must be crl or ocsp")),
    };
    Ok(RevocationEvidenceInfo {
        kind: kind.into(),
        sha256: hex(&hash(SHA256, &[bytes])?),
        bytes: bytes.len(),
        entries,
        signature_verified: false,
    })
}
