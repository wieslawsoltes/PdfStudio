//! RFC 3161 requests, response binding and CMS signature timestamps. No network I/O.
use crate::{
    certificates::{certificate_info, Purpose},
    cms_signing::{
        attribute, cms_certificates, decode_cms, encode_cms, signer_certificate, verify_cms,
    },
    crypto::*,
    invalid, CertificateChainReport, CertificateInfo, Error, Result, ValidationCheck,
    ValidationOptions, ValidationState,
};
use cms::content_info::ContentInfo;
use const_oid::ObjectIdentifier as Oid;
use der::{
    asn1::{Any, BitString, OctetString, Uint, Utf8StringRef},
    Decode, Encode, Sequence, Tagged,
};
use rand_core::RngCore;
use serde::{Deserialize, Serialize};
use x509_cert::{
    ext::{
        pkix::{name::GeneralName, SubjectAltName},
        Extensions,
    },
    spki::AlgorithmIdentifierOwned,
};

#[derive(Sequence)]
struct MessageImprint {
    hash_algorithm: AlgorithmIdentifierOwned,
    hashed_message: OctetString,
}
#[derive(Sequence)]
struct TimeStampReq {
    version: u8,
    message_imprint: MessageImprint,
    req_policy: Option<Oid>,
    nonce: Option<Uint>,
    #[asn1(default = "Default::default")]
    cert_req: bool,
    #[asn1(context_specific = "0", tag_mode = "IMPLICIT", optional = "true")]
    extensions: Option<Extensions>,
}
#[derive(Sequence)]
struct StatusInfo<'a> {
    status: u8,
    status_string: Option<Vec<Utf8StringRef<'a>>>,
    fail_info: Option<BitString>,
}
#[derive(Sequence)]
struct TimeStampResp<'a> {
    status: StatusInfo<'a>,
    token: Option<ContentInfo>,
}
#[derive(Sequence)]
struct Accuracy {
    seconds: Option<u64>,
    #[asn1(context_specific = "0", tag_mode = "IMPLICIT", optional = "true")]
    millis: Option<u16>,
    #[asn1(context_specific = "1", tag_mode = "IMPLICIT", optional = "true")]
    micros: Option<u16>,
}
#[derive(Sequence)]
struct TstInfo {
    version: u8,
    policy: Oid,
    message_imprint: MessageImprint,
    serial_number: Uint,
    // RFC 3161 permits fractional seconds, unlike RFC 5280's GeneralizedTime
    // profile. Parse the bounded canonical value explicitly below.
    gen_time: Any,
    accuracy: Option<Accuracy>,
    #[asn1(default = "Default::default")]
    ordering: bool,
    nonce: Option<Uint>,
    #[asn1(context_specific = "0", tag_mode = "EXPLICIT", optional = "true")]
    tsa: Option<GeneralName>,
    #[asn1(context_specific = "1", tag_mode = "IMPLICIT", optional = "true")]
    extensions: Option<Extensions>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimestampRequest {
    pub der: Vec<u8>,
    pub sha256_imprint: Vec<u8>,
    pub nonce: Vec<u8>,
    pub policy: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimestampReport {
    pub status: ValidationState,
    pub binding: ValidationCheck,
    pub integrity: ValidationCheck,
    pub generated_time_unix: Option<u64>,
    pub generated_time: Option<String>,
    pub policy: Option<String>,
    pub certificate: Option<CertificateInfo>,
    pub trust: Option<CertificateChainReport>,
    pub revocation: Option<crate::RevocationReport>,
    pub nonce_checked: bool,
}
impl TimestampReport {
    pub(crate) fn failed(error: &Error) -> Self {
        let check = ValidationCheck::from_error(error);
        Self {
            status: check.status,
            binding: check.clone(),
            integrity: check,
            generated_time_unix: None,
            generated_time: None,
            policy: None,
            certificate: None,
            trust: None,
            revocation: None,
            nonce_checked: false,
        }
    }
}
/// A unique random nonce and SHA-256 imprint of the CMS signature value, as
/// required by signature-time-stamp (not the PDF digest or CMS container bytes).
pub fn create_signature_timestamp_request(
    cms_der: &[u8],
    policy: Option<&str>,
) -> Result<TimestampRequest> {
    let sd = decode_cms(cms_der)?;
    if sd.signer_infos.0.len() != 1 {
        return Err(invalid(
            "Timestamp attachment requires a CMS with exactly one signer",
        ));
    }
    create_timestamp_request(
        sd.signer_infos
            .0
            .iter()
            .next()
            .ok_or_else(|| invalid("No CMS signer"))?
            .signature
            .as_bytes(),
        policy,
    )
}
pub fn create_timestamp_request(content: &[u8], policy: Option<&str>) -> Result<TimestampRequest> {
    let imprint = hash(SHA256, &[content])?;
    create_timestamp_request_for_sha256(&imprint, policy)
}
/// Used by document timestamps to hash two PDF ByteRange fragments without a copy.
pub fn create_timestamp_request_for_sha256(
    imprint: &[u8],
    policy: Option<&str>,
) -> Result<TimestampRequest> {
    if imprint.len() != 32 {
        return Err(invalid("RFC 3161 SHA-256 imprint must be 32 bytes"));
    }
    let mut nonce = [0u8; 20];
    rand_core::OsRng
        .try_fill_bytes(&mut nonce)
        .map_err(|_| invalid("Secure random source is unavailable"))?;
    // Keep a full-width positive nonce when ASN.1's unsigned INTEGER is encoded.
    nonce[0] |= 1;
    let req_policy = policy
        .map(|p| Oid::new(p).map_err(|_| invalid("Invalid timestamp policy OID")))
        .transpose()?;
    let request = TimeStampReq {
        version: 1,
        message_imprint: MessageImprint {
            hash_algorithm: algorithm(SHA256),
            hashed_message: OctetString::new(imprint)?,
        },
        req_policy,
        nonce: Some(Uint::new(&nonce)?),
        cert_req: true,
        extensions: None,
    };
    Ok(TimestampRequest {
        der: request.to_der()?,
        sha256_imprint: imprint.to_vec(),
        nonce: nonce.to_vec(),
        policy: policy.map(str::to_owned),
    })
}
fn parse_request(request: &TimestampRequest) -> Result<TimeStampReq> {
    if request.der.len() > 16 * 1024 || !(8..=32).contains(&request.nonce.len()) {
        return Err(invalid("Invalid timestamp request bounds"));
    }
    let req = TimeStampReq::from_der(&request.der)?;
    if req.version != 1
        || req.message_imprint.hash_algorithm.oid != SHA256
        || !absent_or_null(&req.message_imprint.hash_algorithm.parameters)
        || req.message_imprint.hashed_message.as_bytes() != request.sha256_imprint
        || req
            .nonce
            .as_ref()
            .is_none_or(|n| n.as_bytes() != request.nonce)
        || req.req_policy.map(|p| p.to_string()) != request.policy
    {
        return Err(invalid(
            "Timestamp request metadata does not match its DER bytes",
        ));
    }
    Ok(req)
}
pub(crate) fn response_token(response: &[u8]) -> Result<Vec<u8>> {
    if response.is_empty() || response.len() > crate::cms_signing::MAX_CMS_BYTES {
        return Err(invalid("Timestamp response must be at most 1 MiB"));
    }
    let response = TimeStampResp::from_der(response)?;
    if response.status.status > 1 || response.status.fail_info.is_some() {
        return Err(invalid(format!(
            "Timestamp authority did not grant the request (status {})",
            response.status.status
        )));
    }
    response
        .token
        .ok_or_else(|| invalid("Granted timestamp response has no token"))?
        .to_der()
        .map_err(Into::into)
}
pub fn verify_signature_timestamp_response(
    cms_der: &[u8],
    request: &TimestampRequest,
    response: &[u8],
    options: &ValidationOptions,
) -> Result<TimestampReport> {
    let sd = decode_cms(cms_der)?;
    if sd.signer_infos.0.len() != 1 {
        return Err(invalid("Timestamp attachment requires exactly one signer"));
    }
    let signature = sd
        .signer_infos
        .0
        .iter()
        .next()
        .ok_or_else(|| invalid("No CMS signer"))?
        .signature
        .as_bytes();
    verify_timestamp_token(
        &response_token(response)?,
        signature,
        Some(request),
        options,
    )
}
/// Attachment is transactional: a failed TSA response never changes the CMS or PDF.
/// Trust requires an explicit anchor; revocation evidence remains a separate report.
pub fn attach_signature_timestamp(
    cms_der: &[u8],
    request: &TimestampRequest,
    response: &[u8],
    options: &ValidationOptions,
) -> Result<Vec<u8>> {
    let report = verify_signature_timestamp_response(cms_der, request, response, options)?;
    if report.binding.status != ValidationState::Valid
        || report.integrity.status != ValidationState::Valid
        || !report.trust.as_ref().is_some_and(|t| t.trusted)
        || report.revocation.as_ref().is_some_and(|r| {
            r.status == crate::RevocationState::Revoked
                || r.status == crate::RevocationState::Invalid
        })
    {
        return Err(invalid("Timestamp attachment requires a valid signature, matching nonce/imprint and explicitly trusted TSA certificate path"));
    }
    let token = response_token(response)?;
    let mut sd = decode_cms(cms_der)?;
    let mut signer = sd
        .signer_infos
        .0
        .iter()
        .next()
        .ok_or_else(|| invalid("No CMS signer"))?
        .clone();
    let mut attrs = signer.unsigned_attrs.take().unwrap_or_default();
    if attrs.iter().any(|a| a.oid == TIMESTAMP_ATTR) {
        return Err(invalid("CMS signer already has a signature timestamp"));
    }
    attrs.insert(attribute(TIMESTAMP_ATTR, ContentInfo::from_der(&token)?)?)?;
    signer.unsigned_attrs = Some(attrs);
    sd.signer_infos = cms::signed_data::SignerInfos(der::asn1::SetOfVec::try_from(vec![signer])?);
    encode_cms(&sd)
}
pub fn verify_timestamp_token(
    token: &[u8],
    signed_value: &[u8],
    request: Option<&TimestampRequest>,
    options: &ValidationOptions,
) -> Result<TimestampReport> {
    verify_timestamp_token_parts(token, &[signed_value], request, options)
}
pub(crate) fn verify_timestamp_token_parts(
    token: &[u8],
    parts: &[&[u8]],
    request: Option<&TimestampRequest>,
    options: &ValidationOptions,
) -> Result<TimestampReport> {
    options.validate()?;
    let sd = decode_cms(token)?;
    if sd.encap_content_info.econtent_type != TST_INFO || sd.signer_infos.0.len() != 1 {
        return Err(invalid("Expected a single-signer RFC 3161 TSTInfo token"));
    }
    let content = sd
        .encap_content_info
        .econtent
        .as_ref()
        .ok_or_else(|| invalid("Timestamp token has no encapsulated TSTInfo"))?
        .decode_as::<OctetString>()?;
    let info = TstInfo::from_der(content.as_bytes())?;
    if info.version != 1 || !absent_or_null(&info.message_imprint.hash_algorithm.parameters) {
        return Err(invalid("Unsupported TSTInfo version or imprint parameters"));
    }
    if hash(info.message_imprint.hash_algorithm.oid, parts)?
        != info.message_imprint.hashed_message.as_bytes()
    {
        return Err(invalid(
            "Timestamp imprint does not bind the supplied signature/document bytes",
        ));
    }
    if let Some(req) = request {
        let request = parse_request(req)?;
        if request.message_imprint.hash_algorithm.oid != info.message_imprint.hash_algorithm.oid
            || request.message_imprint.hashed_message != info.message_imprint.hashed_message
            || request.nonce != info.nonce
            || request.req_policy.is_some_and(|p| p != info.policy)
        {
            return Err(invalid(
                "Timestamp response does not match the requested nonce, policy or imprint",
            ));
        }
    }
    if info
        .extensions
        .as_ref()
        .is_some_and(|e| e.len() > 32 || e.iter().any(|x| x.critical))
    {
        return Err(Error::Unsupported(
            "Timestamp has an unsupported critical extension".into(),
        ));
    }
    if info.accuracy.as_ref().is_some_and(|a| {
        a.millis.is_some_and(|v| !(1..=999).contains(&v))
            || a.micros.is_some_and(|v| !(1..=999).contains(&v))
    }) {
        return Err(invalid("Invalid RFC 3161 accuracy fraction"));
    }
    let (unix, text) = parse_generalized_time(&info.gen_time)?;
    if unix
        > options
            .verification_time_unix
            .saturating_add(options.clock_skew_seconds)
    {
        return Err(invalid("Timestamp generation time is in the future"));
    }
    let mut at_generation = options.clone();
    at_generation.verification_time_unix = unix;
    let mut report = verify_cms(
        &sd,
        &[content.as_bytes()],
        &at_generation,
        Purpose::Timestamp,
        false,
    )?;
    let signer_report = report
        .signers
        .pop()
        .ok_or_else(|| invalid("Timestamp has no signer report"))?;
    let certs = cms_certificates(&sd)?;
    let signer = sd
        .signer_infos
        .0
        .iter()
        .next()
        .ok_or_else(|| invalid("Timestamp has no signer"))?;
    let cert = signer_certificate(signer, &certs)?;
    if let Some(tsa) = &info.tsa {
        let matches = match tsa {
            GeneralName::DirectoryName(name) if name == &cert.tbs_certificate.subject => true,
            _ => cert
                .tbs_certificate
                .get::<SubjectAltName>()?
                .is_some_and(|(_, names)| names.0.contains(tsa)),
        };
        if !matches {
            return Err(invalid(
                "TSTInfo TSA name does not match the signer certificate",
            ));
        }
    }
    let status = if signer_report.integrity.status != ValidationState::Valid {
        signer_report.integrity.status
    } else if !signer_report.trust.trusted {
        ValidationState::Indeterminate
    } else if matches!(
        signer_report.revocation.status,
        crate::RevocationState::Revoked | crate::RevocationState::Invalid
    ) {
        ValidationState::Invalid
    } else {
        ValidationState::Valid
    };
    Ok(TimestampReport {
        status,
        binding: ValidationCheck::valid(if request.is_some() {
            "Timestamp imprint, nonce and requested policy match"
        } else {
            "Timestamp imprint matches; request nonce was not available for this existing signature"
        }),
        integrity: signer_report.integrity,
        generated_time_unix: Some(unix),
        generated_time: Some(text),
        policy: Some(info.policy.to_string()),
        certificate: Some(certificate_info(cert)?),
        trust: Some(signer_report.trust),
        revocation: Some(signer_report.revocation),
        nonce_checked: request.is_some(),
    })
}
fn parse_generalized_time(value: &Any) -> Result<(u64, String)> {
    if value.tag() != der::Tag::GeneralizedTime {
        return Err(invalid("Timestamp genTime must be GeneralizedTime"));
    }
    let text = std::str::from_utf8(value.value())
        .map_err(|_| invalid("Invalid timestamp time encoding"))?;
    if !text.is_ascii() || text.len() < 15 || text.len() > 40 || !text.ends_with('Z') {
        return Err(invalid("Timestamp time must have UTC seconds"));
    }
    let digits = &text[..14];
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid("Invalid timestamp time digits"));
    }
    let suffix = &text[14..text.len() - 1];
    if !suffix.is_empty()
        && (!suffix.starts_with('.')
            || suffix.len() < 2
            || !suffix[1..].bytes().all(|b| b.is_ascii_digit())
            || suffix.ends_with('0'))
    {
        return Err(invalid(
            "Timestamp fractional seconds are not canonical DER",
        ));
    }
    let number = |range: std::ops::Range<usize>| {
        digits[range]
            .parse::<u16>()
            .map_err(|_| invalid("Invalid timestamp time"))
    };
    let dt = der::DateTime::new(
        number(0..4)?,
        number(4..6)? as u8,
        number(6..8)? as u8,
        number(8..10)? as u8,
        number(10..12)? as u8,
        number(12..14)? as u8,
    )?;
    Ok((dt.unix_duration().as_secs(), text.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generalized_time_rejects_non_ascii_and_noncanonical_fractions_without_panicking() {
        for text in [
            "2026113000000éZ",
            "20261130000000.10Z",
            "20261130000000.Z",
            "20261130000000+0000",
        ] {
            let value = Any::new(der::Tag::GeneralizedTime, text.as_bytes()).unwrap();
            assert!(parse_generalized_time(&value).is_err(), "{text}");
        }
        for text in ["20261130000000Z", "20261130000000.125Z"] {
            let value = Any::new(der::Tag::GeneralizedTime, text.as_bytes()).unwrap();
            assert!(parse_generalized_time(&value).is_ok(), "{text}");
        }
    }
}
