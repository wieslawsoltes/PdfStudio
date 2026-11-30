use crate::{js_error, parse_json};
use pdf_studio_signing::{prepare_pdf_signature, PreparedPdfSignature, SignatureOptions};
use wasm_bindgen::prelude::*;
use zeroize::Zeroizing;

/// Worker-owned signing reservation. The application supplies detached DER CMS from
/// its chosen certificate signer; this session never receives or retains private keys.
#[wasm_bindgen]
pub struct PdfSigningSession {
    prepared: Option<PreparedPdfSignature>,
}

#[wasm_bindgen]
impl PdfSigningSession {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8], options_json: &str) -> Result<Self, JsValue> {
        if bytes.is_empty() || bytes.len() > 128 * 1024 * 1024 {
            return Err(js_error("Browser signing accepts PDFs up to 128 MiB"));
        }
        let options: SignatureOptions = parse_json(options_json, 64 * 1024, "signature options")?;
        Ok(Self {
            prepared: Some(prepare_pdf_signature(bytes, options).map_err(js_error)?),
        })
    }
    pub fn digest(&self) -> Result<Vec<u8>, JsValue> {
        Ok(self.live()?.sha256_digest().to_vec())
    }
    #[wasm_bindgen(js_name = byteRange)]
    pub fn byte_range(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.live()?.byte_range()).map_err(js_error)
    }
    /// Optional access for external signers that require streaming the signed content.
    #[wasm_bindgen(js_name = preparedBytes)]
    pub fn prepared_bytes(&self) -> Result<Vec<u8>, JsValue> {
        Ok(self.live()?.as_bytes().to_vec())
    }
    #[wasm_bindgen(js_name = reservedBytes)]
    pub fn reserved_bytes(&self) -> Result<usize, JsValue> {
        Ok(self.live()?.cms_capacity())
    }
    /// A completion attempt consumes the reservation even when the CMS is rejected.
    pub fn complete(&mut self, cms_bytes: &[u8]) -> Result<Vec<u8>, JsValue> {
        self.prepared
            .take()
            .ok_or_else(|| js_error("Signing session is already completed or cancelled"))?
            .complete(cms_bytes)
            .map_err(js_error)
    }
    pub fn cancel(&mut self) {
        self.prepared = None;
    }
}
impl PdfSigningSession {
    fn live(&self) -> Result<&PreparedPdfSignature, JsValue> {
        self.prepared
            .as_ref()
            .ok_or_else(|| js_error("Signing session is already completed or cancelled"))
    }
}

/// Ephemeral RustCrypto identity. The worker owns it and clears it on explicit
/// release, document-workspace reset, replacement, or worker termination.
#[wasm_bindgen]
pub struct PdfSigningIdentity {
    identity: Option<pdf_studio_signing::SigningIdentity>,
}

fn signing_time(value: f64) -> Result<u64, JsValue> {
    if !value.is_finite() || value.fract() != 0.0 || !(1.0..=253402300799.0).contains(&value) {
        return Err(js_error(
            "An explicit integer Unix signing time is required",
        ));
    }
    Ok(value as u64)
}
fn browser_pdf(bytes: &[u8]) -> Result<(), JsValue> {
    if bytes.is_empty() || bytes.len() > 128 * 1024 * 1024 {
        return Err(js_error(
            "Browser certificate tools accept PDFs up to 128 MiB",
        ));
    }
    Ok(())
}
fn validation_options(json: &str) -> Result<pdf_studio_signing::ValidationOptions, JsValue> {
    parse_json(json, 32 * 1024 * 1024, "certificate validation options")
}
impl PdfSigningIdentity {
    fn live(&self) -> Result<&pdf_studio_signing::SigningIdentity, JsValue> {
        self.identity
            .as_ref()
            .ok_or_else(|| js_error("The signing identity has been cleared"))
    }
}
#[wasm_bindgen]
impl PdfSigningIdentity {
    #[wasm_bindgen(js_name = importPkcs12)]
    pub fn import_pkcs12(bytes: Vec<u8>, password: String) -> Result<Self, JsValue> {
        // Own the wasm-bindgen argument allocations so zeroization also covers
        // bridge copies, including failures before any private key is decoded.
        let bytes = Zeroizing::new(bytes);
        let password = Zeroizing::new(password);
        Ok(Self {
            identity: Some(
                pdf_studio_signing::SigningIdentity::from_pkcs12(&bytes, &password)
                    .map_err(js_error)?,
            ),
        })
    }
    #[wasm_bindgen(js_name = importPem)]
    pub fn import_pem(
        certificates: Vec<u8>,
        private_key: Vec<u8>,
        password: String,
    ) -> Result<Self, JsValue> {
        // Certificates may be supplied as a combined PEM containing the key.
        let certificates = Zeroizing::new(certificates);
        let private_key = Zeroizing::new(private_key);
        let password = Zeroizing::new(password);
        Ok(Self {
            identity: Some(
                pdf_studio_signing::SigningIdentity::from_pem(
                    &certificates,
                    &private_key,
                    Some(&password),
                )
                .map_err(js_error)?,
            ),
        })
    }
    #[wasm_bindgen(js_name = importDer)]
    pub fn import_der(certificates_json: &str, private_key: Vec<u8>) -> Result<Self, JsValue> {
        let private_key = Zeroizing::new(private_key);
        let certificates: Vec<Vec<u8>> = parse_json(
            certificates_json,
            16 * 1024 * 1024,
            "identity certificate chain",
        )?;
        Ok(Self {
            identity: Some(
                pdf_studio_signing::SigningIdentity::from_pkcs8(&certificates, &private_key)
                    .map_err(js_error)?,
            ),
        })
    }
    pub fn info(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.live()?.info().map_err(js_error)?).map_err(js_error)
    }
    #[wasm_bindgen(js_name = certificateChain)]
    pub fn certificate_chain(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.live()?.certificate_chain_der().map_err(js_error)?)
            .map_err(js_error)
    }
    #[wasm_bindgen(js_name = signPdf)]
    pub fn sign_pdf(
        &self,
        bytes: &[u8],
        options_json: &str,
        time_unix: f64,
    ) -> Result<Vec<u8>, JsValue> {
        browser_pdf(bytes)?;
        let options = parse_json(options_json, 64 * 1024, "signature options")?;
        self.live()?
            .sign_pdf(bytes, options, signing_time(time_unix)?)
            .map_err(js_error)
    }
    pub fn clear(&mut self) {
        self.identity = None;
    }
}
#[wasm_bindgen]
impl PdfSigningSession {
    #[wasm_bindgen(js_name = signCms)]
    pub fn sign_cms(
        &self,
        identity: &PdfSigningIdentity,
        time_unix: f64,
    ) -> Result<Vec<u8>, JsValue> {
        identity
            .live()?
            .sign_prepared(self.live()?, Some(signing_time(time_unix)?))
            .map_err(js_error)
    }
    /// A failed verified completion consumes the reservation just like the
    /// low-level external-CMS path, preventing accidental retries with stale bytes.
    #[wasm_bindgen(js_name = completeVerified)]
    pub fn complete_verified(
        &mut self,
        cms: &[u8],
        validation_json: &str,
    ) -> Result<Vec<u8>, JsValue> {
        let prepared = self
            .prepared
            .take()
            .ok_or_else(|| js_error("Signing session is completed or cancelled"))?;
        prepared
            .complete_verified(cms, &validation_options(validation_json)?)
            .map_err(js_error)
    }
    #[wasm_bindgen(js_name = documentTimestamp)]
    pub fn document_timestamp(bytes: &[u8], options_json: &str) -> Result<Self, JsValue> {
        browser_pdf(bytes)?;
        let options = parse_json(options_json, 64 * 1024, "document timestamp options")?;
        Ok(Self {
            prepared: Some(
                pdf_studio_signing::prepare_pdf_timestamp(bytes, options).map_err(js_error)?,
            ),
        })
    }
    #[wasm_bindgen(js_name = completeTimestamp)]
    pub fn complete_timestamp(
        &mut self,
        request_json: &str,
        response: &[u8],
        validation_json: &str,
    ) -> Result<Vec<u8>, JsValue> {
        let prepared = self
            .prepared
            .take()
            .ok_or_else(|| js_error("Timestamp session is completed or cancelled"))?;
        let request = parse_json(request_json, 128 * 1024, "timestamp request")?;
        prepared
            .complete_timestamp(&request, response, &validation_options(validation_json)?)
            .map_err(js_error)
    }
}
#[wasm_bindgen(js_name = verifyPdfSignatures)]
pub fn verify_pdf_signatures(bytes: &[u8], options_json: &str) -> Result<String, JsValue> {
    browser_pdf(bytes)?;
    serde_json::to_string(
        &pdf_studio_signing::verify_pdf_signatures(bytes, &validation_options(options_json)?)
            .map_err(js_error)?,
    )
    .map_err(js_error)
}
#[wasm_bindgen(js_name = inspectCertificateBundle)]
pub fn inspect_certificate_bundle(bytes: &[u8]) -> Result<String, JsValue> {
    serde_json::to_string(&pdf_studio_signing::inspect_certificate_bundle(bytes).map_err(js_error)?)
        .map_err(js_error)
}
#[wasm_bindgen(js_name = createSignatureTimestampRequest)]
pub fn create_signature_timestamp_request(cms: &[u8], policy: &str) -> Result<String, JsValue> {
    let policy = if policy.trim().is_empty() {
        None
    } else {
        Some(policy)
    };
    serde_json::to_string(
        &pdf_studio_signing::create_signature_timestamp_request(cms, policy).map_err(js_error)?,
    )
    .map_err(js_error)
}
#[wasm_bindgen(js_name = createDocumentTimestampRequest)]
pub fn create_document_timestamp_request(digest: &[u8], policy: &str) -> Result<String, JsValue> {
    let policy = if policy.trim().is_empty() {
        None
    } else {
        Some(policy)
    };
    serde_json::to_string(
        &pdf_studio_signing::create_timestamp_request_for_sha256(digest, policy)
            .map_err(js_error)?,
    )
    .map_err(js_error)
}
#[wasm_bindgen(js_name = attachSignatureTimestamp)]
pub fn attach_signature_timestamp(
    cms: &[u8],
    request_json: &str,
    response: &[u8],
    options_json: &str,
) -> Result<Vec<u8>, JsValue> {
    let request = parse_json(request_json, 128 * 1024, "timestamp request")?;
    pdf_studio_signing::attach_signature_timestamp(
        cms,
        &request,
        response,
        &validation_options(options_json)?,
    )
    .map_err(js_error)
}
#[wasm_bindgen(js_name = embedPdfValidationEvidence)]
pub fn embed_pdf_validation_evidence(
    bytes: &[u8],
    evidence_json: &str,
    options_json: &str,
) -> Result<Vec<u8>, JsValue> {
    browser_pdf(bytes)?;
    let evidence = parse_json(evidence_json, 64 * 1024 * 1024, "validation evidence")?;
    pdf_studio_signing::embed_pdf_validation_evidence(
        bytes,
        &evidence,
        &validation_options(options_json)?,
    )
    .map_err(js_error)
}
#[wasm_bindgen(js_name = createOcspRequest)]
pub fn create_ocsp_request(certificate: &[u8], issuer: &[u8]) -> Result<String, JsValue> {
    serde_json::to_string(
        &pdf_studio_signing::create_ocsp_request(certificate, issuer).map_err(js_error)?,
    )
    .map_err(js_error)
}
#[wasm_bindgen(js_name = verifyOcspEvidence)]
pub fn verify_ocsp_evidence(
    certificate: &[u8],
    issuer: &[u8],
    response: &[u8],
    nonce: &[u8],
    options_json: &str,
) -> Result<String, JsValue> {
    let nonce = if nonce.is_empty() { None } else { Some(nonce) };
    serde_json::to_string(
        &pdf_studio_signing::verify_ocsp(
            certificate,
            issuer,
            response,
            nonce,
            &validation_options(options_json)?,
        )
        .map_err(js_error)?,
    )
    .map_err(js_error)
}
#[wasm_bindgen(js_name = inspectRevocationEvidence)]
pub fn inspect_revocation_evidence(bytes: &[u8], kind: &str) -> Result<String, JsValue> {
    serde_json::to_string(
        &pdf_studio_signing::inspect_revocation_evidence(bytes, kind).map_err(js_error)?,
    )
    .map_err(js_error)
}
