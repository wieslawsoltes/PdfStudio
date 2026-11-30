use crate::{
    certificates::{MAX_CERTIFICATES, MAX_CERTIFICATE_BYTES},
    invalid, Result,
};
use serde::{Deserialize, Serialize};

/// No single boolean conflates signature integrity, trust, revocation and time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ValidationState {
    Valid,
    Invalid,
    Indeterminate,
    Unsupported,
    NotChecked,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationCheck {
    pub status: ValidationState,
    pub message: String,
}
impl ValidationCheck {
    pub(crate) fn valid(message: impl Into<String>) -> Self {
        Self {
            status: ValidationState::Valid,
            message: message.into(),
        }
    }
    pub(crate) fn from_error(error: &crate::Error) -> Self {
        Self {
            status: if matches!(error, crate::Error::Unsupported(_)) {
                ValidationState::Unsupported
            } else {
                ValidationState::Invalid
            },
            message: error.to_string(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ValidationOptions {
    /// Required. The core never reads a wall clock implicitly.
    pub verification_time_unix: u64,
    pub trusted_roots_der: Vec<Vec<u8>>,
    pub intermediates_der: Vec<Vec<u8>>,
    pub ocsp_responses_der: Vec<Vec<u8>>,
    pub crls_der: Vec<Vec<u8>>,
    pub clock_skew_seconds: u64,
    pub max_evidence_age_seconds: u64,
}
impl Default for ValidationOptions {
    fn default() -> Self {
        Self {
            verification_time_unix: 0,
            trusted_roots_der: Vec::new(),
            intermediates_der: Vec::new(),
            ocsp_responses_der: Vec::new(),
            crls_der: Vec::new(),
            clock_skew_seconds: 300,
            max_evidence_age_seconds: 86400 * 7,
        }
    }
}
impl ValidationOptions {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.verification_time_unix == 0 || self.verification_time_unix > 253402300799 {
            return Err(invalid(
                "An explicit valid verificationTimeUnix is required",
            ));
        }
        if self.clock_skew_seconds > 3600
            || self.max_evidence_age_seconds == 0
            || self.max_evidence_age_seconds > 86400 * 366
        {
            return Err(invalid("Invalid revocation freshness policy"));
        }
        for certificates in [&self.trusted_roots_der, &self.intermediates_der] {
            if certificates.len() > MAX_CERTIFICATES
                || certificates
                    .iter()
                    .any(|c| c.is_empty() || c.len() > MAX_CERTIFICATE_BYTES)
            {
                return Err(invalid("Certificate input exceeds its resource limit"));
            }
        }
        for evidence in [&self.ocsp_responses_der, &self.crls_der] {
            if evidence.len() > 32
                || evidence
                    .iter()
                    .any(|e| e.is_empty() || e.len() > 4 * 1024 * 1024)
                || evidence.iter().map(Vec::len).sum::<usize>() > 16 * 1024 * 1024
            {
                return Err(invalid("Revocation evidence exceeds its resource limit"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfSignatureReport {
    pub object_id: [u32; 2],
    pub field_name: Option<String>,
    pub sub_filter: String,
    pub byte_range: Option<[usize; 4]>,
    pub signed_revision_bytes: Option<usize>,
    pub covers_current_document: bool,
    pub later_revision_bytes: usize,
    pub byte_range_integrity: ValidationCheck,
    pub cms: Option<crate::CmsVerificationReport>,
    pub timestamp: Option<crate::TimestampReport>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfVerificationReport {
    pub document_bytes: usize,
    pub signatures: Vec<PdfSignatureReport>,
    pub embedded_evidence: crate::ValidationEvidenceSummary,
    pub modification_policy: ValidationCheck,
}
pub(crate) fn load_pdf(bytes: &[u8]) -> Result<lopdf::Document> {
    if bytes.is_empty() || bytes.len() > 512 * 1024 * 1024 {
        return Err(invalid("PDF size exceeds the 512 MiB signing limit"));
    }
    let doc = lopdf::Document::load_mem_with_options(
        bytes,
        lopdf::LoadOptions {
            strict: true,
            max_decompressed_size: Some(32 * 1024 * 1024),
            ..Default::default()
        },
    )?;
    if doc.is_encrypted() {
        return Err(crate::Error::Unsupported(
            "Certificate operations require an unencrypted PDF; decrypt an authorized copy first"
                .into(),
        ));
    }
    if doc.objects.len() > 1_000_000 {
        return Err(invalid("PDF object count exceeds the signing limit"));
    }
    Ok(doc)
}
pub(crate) fn signature_dictionaries(
    doc: &lopdf::Document,
) -> Result<Vec<(lopdf::ObjectId, &lopdf::Dictionary)>> {
    let signatures: Vec<_> = doc
        .objects
        .iter()
        .filter_map(|(id, object)| {
            let dict = object.as_dict().ok()?;
            let kind = dict.get(b"Type").and_then(lopdf::Object::as_name).ok();
            (matches!(kind, Some(b"Sig" | b"DocTimeStamp")) || dict.has(b"ByteRange"))
                .then_some((*id, dict))
        })
        .collect();
    if signatures.len() > 32 {
        return Err(invalid(
            "Verification supports at most 32 signature dictionaries per document",
        ));
    }
    Ok(signatures)
}
/// Inspect active signature dictionaries from the latest PDF revision. Later
/// revisions remain explicitly visible; cryptographic integrity never implies
/// that an appended edit was permitted by DocMDP/FieldMDP or by the signer.
pub fn verify_pdf_signatures(
    bytes: &[u8],
    options: &ValidationOptions,
) -> Result<PdfVerificationReport> {
    options.validate()?;
    let doc = load_pdf(bytes)?;
    let embedded = crate::dss::read_evidence_from_document(&doc)?;
    let mut effective = options.clone();
    crate::dss::merge_evidence(&mut effective, &embedded)?;
    let signatures = signature_dictionaries(&doc)?;
    let mut reports = Vec::new();
    for (id, dict) in signatures {
        let sub_filter = dict
            .get(b"SubFilter")
            .and_then(lopdf::Object::as_name)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
        let field_name = doc
            .objects
            .values()
            .filter_map(|o| o.as_dict().ok())
            .find(|d| d.get(b"V").and_then(lopdf::Object::as_reference).ok() == Some(id))
            .and_then(|d| d.get(b"T").ok())
            .and_then(|o| o.as_str().ok())
            .map(pdf_string);
        let mut report = PdfSignatureReport {
            object_id: [id.0, u32::from(id.1)],
            field_name,
            sub_filter: sub_filter.clone(),
            byte_range: None,
            signed_revision_bytes: None,
            covers_current_document: false,
            later_revision_bytes: 0,
            byte_range_integrity: ValidationCheck {
                status: ValidationState::NotChecked,
                message: String::new(),
            },
            cms: None,
            timestamp: None,
        };
        let result = (|| {
            let (range, cms) = signature_bytes(bytes, &doc, id, dict)?;
            let end = range[2] + range[3];
            report.byte_range = Some(range);
            report.signed_revision_bytes = Some(end);
            report.covers_current_document = end == bytes.len();
            report.later_revision_bytes = bytes.len() - end;
            report.byte_range_integrity = ValidationCheck::valid(
                "ByteRange covers its complete signed revision except the exact Contents token",
            );
            let parts = [&bytes[..range[1]], &bytes[range[2]..end]];
            match sub_filter.as_str() {
                "adbe.pkcs7.detached" | "ETSI.CAdES.detached" => {
                    report.cms = Some(crate::verify_detached_cms(cms, &parts, &effective)?);
                }
                "ETSI.RFC3161" => {
                    report.timestamp = Some(crate::timestamp::verify_timestamp_token_parts(
                        cms, &parts, None, &effective,
                    )?);
                }
                _ => {
                    return Err(crate::Error::Unsupported(format!(
                        "PDF signature SubFilter {sub_filter} is not supported"
                    )))
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            // Keep successful range inspection separate from CMS errors while
            // exposing the failure even when no signer could be decoded.
            report.byte_range_integrity = ValidationCheck::from_error(&error);
        }
        reports.push(report);
    }
    reports.sort_by_key(|s| s.signed_revision_bytes.unwrap_or(usize::MAX));
    let certified = doc.catalog()?.has(b"Perms")
        || doc
            .objects
            .values()
            .filter_map(|o| o.as_dict().ok())
            .any(|d| {
                d.has(b"Lock")
                    || d.get(b"TransformMethod")
                        .and_then(lopdf::Object::as_name)
                        .is_ok_and(|n| matches!(n, b"DocMDP" | b"FieldMDP"))
            });
    Ok(PdfVerificationReport {
        document_bytes: bytes.len(),
        signatures: reports,
        embedded_evidence: embedded.summary(),
        modification_policy: ValidationCheck {
            status: if certified {
                ValidationState::Unsupported
            } else {
                ValidationState::NotChecked
            },
            message: if certified {
                "Certification/field-lock policies are present. Cryptographic checks do not classify whether later revisions comply with those policies.".into()
            } else {
                "Later revision content is reported separately; this verifier does not classify the semantic permission of appended edits.".into()
            },
        },
    })
}
pub(crate) fn signature_bytes<'a>(
    bytes: &'a [u8],
    _doc: &lopdf::Document,
    id: lopdf::ObjectId,
    dict: &'a lopdf::Dictionary,
) -> Result<([usize; 4], &'a [u8])> {
    let raw = dict.get(b"ByteRange")?.as_array()?;
    if raw.len() != 4 {
        return Err(invalid(
            "PDF signature ByteRange must contain exactly two intervals",
        ));
    }
    let mut r = [0usize; 4];
    for (i, v) in raw.iter().enumerate() {
        r[i] = usize::try_from(v.as_i64()?)
            .map_err(|_| invalid("Negative or overflowing signature byte range"))?;
    }
    let end = r[2]
        .checked_add(r[3])
        .ok_or_else(|| invalid("Signature byte range overflow"))?;
    if r[0] != 0
        || r[1] == 0
        || r[1] >= r[2]
        || r[3] == 0
        || end > bytes.len()
        || r[2] - r[1] > 2 * crate::cms_signing::MAX_CMS_BYTES + 4096
    {
        return Err(invalid(
            "Signature byte ranges do not cover one complete revision",
        ));
    }
    let contents = dict.get(b"Contents")?.as_str()?;
    let excluded = decode_pdf_contents(&bytes[r[1]..r[2]])?;
    if excluded != contents {
        return Err(invalid(
            "The excluded ByteRange gap is not the signature's exact Contents value",
        ));
    }
    let prefix = &bytes[..r[1]];
    let start = prefix
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map(|p| p + 1)
        .unwrap_or(0);
    if start < 9 || &prefix[start - 9..start] != b"/Contents" {
        return Err(invalid(
            "The ByteRange gap does not begin at a Contents token",
        ));
    }
    let mut revision_end = end;
    while revision_end > 0 && bytes[revision_end - 1].is_ascii_whitespace() {
        revision_end -= 1;
    }
    if revision_end < 5 || &bytes[revision_end - 5..revision_end] != b"%%EOF" {
        return Err(invalid(
            "Signed byte range does not end at a complete PDF revision",
        ));
    }
    // An unsigned replacement dictionary cannot relabel the signed bytes.
    let revision = load_pdf(&bytes[..end])?;
    let original = revision.get_object(id)?.as_dict()?;
    for key in [b"ByteRange".as_slice(), b"Contents", b"SubFilter"] {
        if original.get(key)? != dict.get(key)? {
            return Err(invalid(
                "Signature dictionary differs from the dictionary in its signed revision",
            ));
        }
    }
    let length = der_length(contents)?;
    if contents[length..].iter().any(|b| *b != 0) {
        return Err(invalid(
            "Signature Contents has nonzero data after its DER object",
        ));
    }
    Ok((r, &contents[..length]))
}
pub(crate) fn der_length(bytes: &[u8]) -> Result<usize> {
    if bytes.len() < 2 || bytes[0] != 0x30 {
        return Err(invalid("Signature Contents must begin with a DER SEQUENCE"));
    }
    let (header, length) = if bytes[1] < 128 {
        (2usize, bytes[1] as usize)
    } else {
        let n = (bytes[1] & 127) as usize;
        if n == 0 || n > 4 || bytes.len() < 2 + n || bytes[2] == 0 {
            return Err(invalid("Invalid DER signature length"));
        }
        let length = bytes[2..2 + n]
            .iter()
            .fold(0usize, |n, b| n * 256 + usize::from(*b));
        if length < 128 {
            return Err(invalid("Noncanonical DER signature length"));
        }
        (2 + n, length)
    };
    let end = header
        .checked_add(length)
        .ok_or_else(|| invalid("DER signature length overflow"))?;
    if end > bytes.len() || end > crate::cms_signing::MAX_CMS_BYTES {
        return Err(invalid("DER signature length exceeds Contents"));
    }
    Ok(end)
}
fn decode_pdf_contents(token: &[u8]) -> Result<Vec<u8>> {
    if token.len() < 2 {
        return Err(invalid("Empty signature Contents token"));
    }
    if token[0] == b'<' && token[token.len() - 1] == b'>' {
        let hex: Vec<_> = token[1..token.len() - 1]
            .iter()
            .copied()
            .filter(|b| !b.is_ascii_whitespace())
            .collect();
        if hex.iter().any(|b| !b.is_ascii_hexdigit()) {
            return Err(invalid("Invalid signature Contents hex string"));
        }
        let nibble = |b: u8| {
            if b.is_ascii_digit() {
                b - b'0'
            } else {
                b.to_ascii_lowercase() - b'a' + 10
            }
        };
        return Ok(hex
            .chunks(2)
            .map(|p| (nibble(p[0]) << 4) | p.get(1).copied().map(nibble).unwrap_or(0))
            .collect());
    }
    if token[0] != b'(' || token[token.len() - 1] != b')' {
        return Err(invalid(
            "ByteRange gap must contain exactly one PDF string token",
        ));
    }
    let mut result = Vec::new();
    let mut i = 1;
    let mut depth = 1;
    while i < token.len() - 1 {
        let b = token[i];
        i += 1;
        match b {
            b'\\' => {
                if i >= token.len() - 1 {
                    return Err(invalid("Invalid PDF string escape"));
                }
                let escaped = token[i];
                i += 1;
                match escaped {
                    b'n' => result.push(b'\n'),
                    b'r' => result.push(b'\r'),
                    b't' => result.push(b'\t'),
                    b'b' => result.push(8),
                    b'f' => result.push(12),
                    b'\n' => {}
                    b'\r' => {
                        if token.get(i) == Some(&b'\n') {
                            i += 1;
                        }
                    }
                    b'0'..=b'7' => {
                        let mut v = u16::from(escaped - b'0');
                        for _ in 0..2 {
                            if i < token.len() - 1 && matches!(token[i], b'0'..=b'7') {
                                v = v * 8 + u16::from(token[i] - b'0');
                                i += 1;
                            } else {
                                break;
                            }
                        }
                        result.push(v as u8);
                    }
                    other => result.push(other),
                }
            }
            b'(' => {
                depth += 1;
                if depth > 32 {
                    return Err(invalid("PDF Contents nesting exceeds its limit"));
                }
                result.push(b);
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Err(invalid("Extra data follows PDF Contents string"));
                }
                result.push(b);
            }
            b'\r' => {
                result.push(b'\n');
                if token.get(i) == Some(&b'\n') {
                    i += 1;
                }
            }
            other => result.push(other),
        }
    }
    if depth != 1 {
        return Err(invalid("Unbalanced PDF Contents string"));
    }
    Ok(result)
}
fn pdf_string(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xfe, 0xff]) {
        String::from_utf16_lossy(
            &bytes[2..]
                .chunks_exact(2)
                .map(|p| u16::from_be_bytes([p[0], p[1]]))
                .collect::<Vec<_>>(),
        )
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}
