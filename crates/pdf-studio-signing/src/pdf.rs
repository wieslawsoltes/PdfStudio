use crate::{invalid, Error, Result};
use lopdf::{dictionary, Document, IncrementalDocument, Object, ObjectId, StringFormat};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ops::Range;

const MAX_PDF_BYTES: usize = 512 * 1024 * 1024;
const MAX_CMS_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SignatureOptions {
    pub field_name: String,
    /// One-based page index. An invisible field still belongs to a page.
    pub page_number: u32,
    /// PDF user-space rectangle: x1, y1, x2, y2, with bottom-left origin.
    pub rectangle: [f32; 4],
    pub signer_name: String,
    pub reason: String,
    pub location: String,
    /// Optional PDF date, e.g. D:20261129123000Z. Clock choice belongs to the caller.
    pub signing_date: Option<String>,
    /// Reserved DER CMS bytes. 32 KiB accommodates typical certificate chains.
    pub cms_capacity: usize,
}
impl Default for SignatureOptions {
    fn default() -> Self {
        Self {
            field_name: "Signature1".into(),
            page_number: 1,
            rectangle: [0.0; 4],
            signer_name: String::new(),
            reason: String::new(),
            location: String::new(),
            signing_date: None,
            cms_capacity: 32 * 1024,
        }
    }
}

/// Immutable prepared revision. Keep this instance while your external signer builds CMS.
/// It contains document content; its Debug implementation deliberately omits that content.
pub struct PreparedPdfSignature {
    bytes: Vec<u8>,
    contents: Range<usize>,
    byte_range: [usize; 4],
    sha256: [u8; 32],
    document_timestamp: bool,
    pub field_name: String,
    pub signature_object: ObjectId,
}
impl std::fmt::Debug for PreparedPdfSignature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedPdfSignature")
            .field("byte_range", &self.byte_range)
            .field("cms_capacity", &self.cms_capacity())
            .finish()
    }
}
impl PreparedPdfSignature {
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn byte_range(&self) -> [usize; 4] {
        self.byte_range
    }
    pub fn sha256_digest(&self) -> [u8; 32] {
        self.sha256
    }
    pub fn cms_capacity(&self) -> usize {
        (self.contents.len() - 2) / 2
    }
    /// CMS must cover the concatenation of these two slices using detached content.
    pub fn signed_slices(&self) -> (&[u8], &[u8]) {
        (
            &self.bytes[..self.contents.start],
            &self.bytes[self.contents.end..],
        )
    }
    /// Embed an externally produced DER ContentInfo/SignedData without changing any offset.
    /// Verify CMS signature integrity against this exact reservation before writing.
    /// Trust and revocation remain separate from cryptographic completion.
    pub fn complete_verified(
        self,
        cms: &[u8],
        options: &crate::ValidationOptions,
    ) -> Result<Vec<u8>> {
        if self.document_timestamp {
            return Err(invalid(
                "Use complete_timestamp for a document timestamp reservation",
            ));
        }
        let (a, b) = self.signed_slices();
        let report = crate::verify_detached_cms(cms, &[a, b], options)?;
        if report
            .signers
            .iter()
            .any(|s| s.integrity.status != crate::ValidationState::Valid)
        {
            return Err(invalid(
                "CMS signature does not verify against the prepared PDF",
            ));
        }
        self.complete(cms)
    }
    pub fn complete_timestamp(
        self,
        request: &crate::TimestampRequest,
        response: &[u8],
        options: &crate::ValidationOptions,
    ) -> Result<Vec<u8>> {
        if !self.document_timestamp {
            return Err(invalid("Reservation is not a document timestamp"));
        }
        let token = crate::timestamp::response_token(response)?;
        let (a, b) = self.signed_slices();
        let report = crate::timestamp::verify_timestamp_token_parts(
            &token,
            &[a, b],
            Some(request),
            options,
        )?;
        if report.status != crate::ValidationState::Valid
            || !report.trust.is_some_and(|t| t.trusted)
        {
            return Err(invalid(
                "Document timestamp requires a verified token and explicitly trusted TSA path",
            ));
        }
        self.complete(&token)
    }

    /// This validates the container and capacity, not certificates or cryptographic trust.
    pub fn complete(mut self, detached_cms_der: &[u8]) -> Result<Vec<u8>> {
        validate_cms_container(detached_cms_der)?;
        if detached_cms_der.len() > self.cms_capacity() {
            return Err(invalid("CMS exceeds the reserved signature capacity; prepare and sign again with more capacity"));
        }
        let (before, after) = self.signed_slices();
        if digest_parts(before, after) != self.sha256 {
            return Err(invalid(
                "The prepared PDF changed after its signing digest was computed",
            ));
        }
        let start = self.contents.start + 1;
        for (index, value) in detached_cms_der.iter().enumerate() {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            self.bytes[start + index * 2] = HEX[(value >> 4) as usize];
            self.bytes[start + index * 2 + 1] = HEX[(value & 15) as usize];
        }
        Ok(self.bytes)
    }
}

/// Appends an AcroForm signature widget and detached-CMS placeholder incrementally.
/// The complete input byte sequence remains an identical prefix of the output.
/// Existing certification/field-lock policies and encrypted inputs are rejected until
/// a caller with the corresponding policy/password support explicitly handles them.
pub fn prepare_pdf_signature(
    input: &[u8],
    options: SignatureOptions,
) -> Result<PreparedPdfSignature> {
    prepare_signature(input, options, false)
}
/// Reserve a complete incremental revision for an RFC 3161 document timestamp.
pub fn prepare_pdf_timestamp(
    input: &[u8],
    options: SignatureOptions,
) -> Result<PreparedPdfSignature> {
    prepare_signature(input, options, true)
}
fn prepare_signature(
    input: &[u8],
    options: SignatureOptions,
    document_timestamp: bool,
) -> Result<PreparedPdfSignature> {
    if input.is_empty() || input.len() > MAX_PDF_BYTES {
        return Err(invalid("PDF size is outside the supported signing limit"));
    }
    if options.field_name.trim().is_empty()
        || options.field_name.len() > 256
        || options.field_name.contains('.')
        || options.field_name.chars().any(char::is_control)
    {
        return Err(invalid(
            "A signature field needs a nonempty partial name of at most 256 bytes without periods or control characters",
        ));
    }
    if [&options.signer_name, &options.reason, &options.location]
        .iter()
        .any(|value| value.len() > 4096)
    {
        return Err(invalid(
            "Signature name, reason and location must each be at most 4096 bytes",
        ));
    }
    if !(1024..=MAX_CMS_BYTES).contains(&options.cms_capacity) {
        return Err(invalid("CMS reservation must be between 1 KiB and 1 MiB"));
    }
    let [x1, y1, x2, y2] = options.rectangle;
    if options.rectangle.iter().any(|v| !v.is_finite()) || x2 < x1 || y2 < y1 {
        return Err(invalid("Invalid signature widget rectangle"));
    }
    if let Some(date) = &options.signing_date {
        if !date.starts_with("D:")
            || date.len() > 32
            || !date.is_ascii()
            || date.chars().any(char::is_control)
        {
            return Err(invalid("Invalid PDF signing date"));
        }
    }
    let previous = crate::validation::load_pdf(input)?;
    if previous.is_encrypted() {
        return Err(Error::Unsupported(
            "Encrypted PDF signing requires a password-aware signing adapter".into(),
        ));
    }
    let root_id = previous.trailer.get(b"Root")?.as_reference()?;
    let catalog = previous.get_object(root_id)?.as_dict()?;
    if catalog.has(b"Perms") {
        return Err(Error::Unsupported("This PDF has certification permissions; use a signer that evaluates DocMDP before adding a signature".into()));
    }
    for object in previous.objects.values() {
        if let Ok(dict) = object.as_dict() {
            if dict.has(b"Lock")
                || dict
                    .get(b"TransformMethod")
                    .and_then(Object::as_name)
                    .is_ok_and(|name| name == b"FieldMDP")
            {
                return Err(Error::Unsupported(
                    "This PDF contains field-lock signing policies".into(),
                ));
            }
            if dict.get(b"T").and_then(Object::as_str).is_ok_and(|name| {
                name == options.field_name.as_bytes() || name == utf16(&options.field_name)
            }) {
                return Err(invalid("A field with this signature name already exists"));
            }
        }
    }
    let page_id = *previous
        .get_pages()
        .get(&options.page_number)
        .ok_or_else(|| invalid("Signature page does not exist"))?;
    let mut page = previous.get_object(page_id)?.as_dict()?.clone();
    let mut annots = match page.get(b"Annots") {
        Ok(value) => resolved(&previous, value)?.as_array()?.clone(),
        Err(_) => Vec::new(),
    };
    let mut root = catalog.clone();
    let mut acroform = match catalog.get(b"AcroForm") {
        Ok(value) => resolved(&previous, value)?.as_dict()?.clone(),
        Err(_) => lopdf::Dictionary::new(),
    };
    if acroform.has(b"XFA") {
        return Err(Error::Unsupported(
            "XFA forms require a signing adapter that preserves XFA semantics".into(),
        ));
    }
    let mut fields = match acroform.get(b"Fields") {
        Ok(value) => resolved(&previous, value)?.as_array()?.clone(),
        Err(_) => Vec::new(),
    };
    let mut incremental = IncrementalDocument::create_from(input.to_vec(), previous);
    let mut signature = dictionary! {
        "Type" => if document_timestamp { "DocTimeStamp" } else { "Sig" }, "Filter" => "Adobe.PPKLite", "SubFilter" => if document_timestamp { "ETSI.RFC3161" } else { "adbe.pkcs7.detached" },
        "ByteRange" => vec![Object::Integer(0), Object::Integer(i64::MAX), Object::Integer(i64::MAX), Object::Integer(i64::MAX)],
        "Contents" => Object::String(vec![0; options.cms_capacity], StringFormat::Hexadecimal),
    };
    for (key, value) in [
        ("Name", &options.signer_name),
        ("Reason", &options.reason),
        ("Location", &options.location),
    ] {
        if !value.is_empty() {
            signature.set(key, pdf_text(value));
        }
    }
    if let Some(date) = &options.signing_date {
        signature.set("M", Object::string_literal(date.as_str()));
    }
    let signature_id = incremental.new_document.add_object(signature);
    let widget = dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Sig", "T" => pdf_text(&options.field_name),
        "V" => signature_id, "P" => page_id, "F" => 4,
        "Rect" => options.rectangle.iter().map(|v| Object::Real(*v)).collect::<Vec<_>>(),
    };
    let widget_id = incremental.new_document.add_object(widget);
    annots.push(widget_id.into());
    fields.push(widget_id.into());
    page.set("Annots", annots);
    acroform.set("Fields", fields);
    let old_flags = acroform
        .get(b"SigFlags")
        .and_then(Object::as_i64)
        .unwrap_or(0);
    acroform.set("SigFlags", old_flags | 3);
    let acroform_id = incremental.new_document.add_object(acroform);
    root.set("AcroForm", acroform_id);
    incremental.new_document.set_object(page_id, page);
    incremental.new_document.set_object(root_id, root);
    let mut bytes = Vec::with_capacity(input.len() + options.cms_capacity * 2 + 4096);
    incremental.save_to(&mut bytes)?;
    if !bytes.starts_with(input) {
        return Err(invalid(
            "Incremental signing did not preserve the original revision",
        ));
    }
    let header = format!("{} {} obj\n", signature_id.0, signature_id.1);
    let object_start = find(&bytes[input.len()..], header.as_bytes())
        .map(|n| n + input.len())
        .ok_or_else(|| invalid("Signature dictionary was not serialized"))?;
    let object_end = find(&bytes[object_start..], b"\nendobj")
        .map(|n| n + object_start)
        .ok_or_else(|| invalid("Signature dictionary is incomplete"))?;
    let contents_key = object_start
        + find(&bytes[object_start..object_end], b"/Contents")
            .ok_or_else(|| invalid("Signature Contents reservation is missing"))?
        + b"/Contents".len();
    let contents_start = contents_key
        + find(&bytes[contents_key..object_end], b"<")
            .ok_or_else(|| invalid("Signature Contents must be hexadecimal"))?;
    let contents_end = contents_start + 2 + options.cms_capacity * 2;
    if bytes.get(contents_end - 1) != Some(&b'>')
        || !bytes[contents_start + 1..contents_end - 1]
            .iter()
            .all(|v| *v == b'0')
    {
        return Err(invalid("Signature Contents reservation changed"));
    }
    let key_start = object_start
        + find(&bytes[object_start..object_end], b"/ByteRange")
            .ok_or_else(|| invalid("Signature ByteRange is missing"))?
        + b"/ByteRange".len();
    let range_start = key_start
        + find(&bytes[key_start..object_end], b"[")
            .ok_or_else(|| invalid("Invalid ByteRange reservation"))?;
    let range_end = range_start
        + find(&bytes[range_start..object_end], b"]")
            .ok_or_else(|| invalid("Invalid ByteRange reservation"))?
        + 1;
    let byte_range = [0, contents_start, contents_end, bytes.len() - contents_end];
    let encoded = format!("[0 {} {} {}]", byte_range[1], byte_range[2], byte_range[3]);
    if encoded.len() > range_end - range_start {
        return Err(invalid("ByteRange exceeded its fixed reservation"));
    }
    bytes[range_start..range_end].fill(b' ');
    bytes[range_start..range_start + encoded.len()].copy_from_slice(encoded.as_bytes());
    let sha256 = digest_parts(&bytes[..contents_start], &bytes[contents_end..]);
    Ok(PreparedPdfSignature {
        bytes,
        contents: contents_start..contents_end,
        byte_range,
        sha256,
        document_timestamp,
        field_name: options.field_name,
        signature_object: signature_id,
    })
}

fn resolved<'a>(doc: &'a Document, object: &'a Object) -> Result<&'a Object> {
    if let Object::Reference(id) = object {
        Ok(doc.get_object(*id)?)
    } else {
        Ok(object)
    }
}
fn utf16(value: &str) -> Vec<u8> {
    [
        vec![0xfe, 0xff],
        value.encode_utf16().flat_map(u16::to_be_bytes).collect(),
    ]
    .concat()
}
fn pdf_text(value: &str) -> Object {
    Object::String(utf16(value), StringFormat::Hexadecimal)
}
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}
fn digest_parts(before: &[u8], after: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(before);
    hash.update(after);
    hash.finalize().into()
}
fn validate_cms_container(der: &[u8]) -> Result<()> {
    const SIGNED_DATA_OID: &[u8] = &[
        0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02,
    ];
    if der.first() != Some(&0x30) || der.len() < 15 {
        return Err(invalid(
            "The external signer must return DER CMS ContentInfo/SignedData",
        ));
    }
    let (header, length) = if der[1] < 0x80 {
        (2, usize::from(der[1]))
    } else {
        let count = usize::from(der[1] & 0x7f);
        if count == 0 || count > 4 || der.len() < 2 + count || der[2] == 0 {
            return Err(invalid("CMS must use definite canonical DER lengths"));
        }
        let length = der[2..2 + count]
            .iter()
            .fold(0usize, |n, b| n * 256 + usize::from(*b));
        if length < 128 {
            return Err(invalid("CMS DER length is noncanonical"));
        }
        (2 + count, length)
    };
    if header.checked_add(length) != Some(der.len())
        || !der[header..].starts_with(SIGNED_DATA_OID)
        || der.get(header + SIGNED_DATA_OID.len()) != Some(&0xa0)
    {
        return Err(invalid(
            "CMS container is not detached SignedData ContentInfo",
        ));
    }
    Ok(())
}
