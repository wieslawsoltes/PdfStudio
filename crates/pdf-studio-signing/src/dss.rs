//! Incremental PDF Document Security Store / VRI embedding and bounded extraction.
//! Embedded certificates remain untrusted inputs. DSS presence alone never means
//! PAdES-LT/LTA conformance or long-term validity.
use crate::{
    certificates::parse_certificate,
    crypto::{hash, hex, SHA256},
    invalid, Result, RevocationState, ValidationOptions, ValidationState,
};
use der::Encode;
use lopdf::{dictionary, Dictionary, Document, IncrementalDocument, Object, Stream};
use serde::{Deserialize, Serialize};
use sha1::Digest;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ValidationEvidence {
    pub certificates_der: Vec<Vec<u8>>,
    pub ocsp_responses_der: Vec<Vec<u8>>,
    pub crls_der: Vec<Vec<u8>>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationEvidenceSummary {
    pub certificates: usize,
    pub ocsp_responses: usize,
    pub crls: usize,
    pub bytes: usize,
}
impl ValidationEvidence {
    pub fn summary(&self) -> ValidationEvidenceSummary {
        ValidationEvidenceSummary {
            certificates: self.certificates_der.len(),
            ocsp_responses: self.ocsp_responses_der.len(),
            crls: self.crls_der.len(),
            bytes: self
                .certificates_der
                .iter()
                .chain(self.ocsp_responses_der.iter())
                .chain(self.crls_der.iter())
                .map(Vec::len)
                .sum(),
        }
    }
    fn validate(&self) -> Result<()> {
        if self.certificates_der.len() > 64
            || self.ocsp_responses_der.len() > 32
            || self.crls_der.len() > 32
            || self.summary().bytes > 16 * 1024 * 1024
        {
            return Err(invalid(
                "Validation evidence exceeds its count or 16 MiB limit",
            ));
        }
        for cert in &self.certificates_der {
            parse_certificate(cert)?;
        }
        for bytes in self.ocsp_responses_der.iter().chain(self.crls_der.iter()) {
            if bytes.is_empty() || bytes.len() > 4 * 1024 * 1024 {
                return Err(invalid("Revocation evidence must be 1 byte–4 MiB"));
            }
        }
        Ok(())
    }
}
pub fn extract_pdf_validation_evidence(bytes: &[u8]) -> Result<ValidationEvidence> {
    read_evidence_from_document(&crate::validation::load_pdf(bytes)?)
}
pub(crate) fn read_evidence_from_document(doc: &Document) -> Result<ValidationEvidence> {
    let root = doc.catalog()?;
    if !root.has(b"DSS") {
        return Ok(ValidationEvidence::default());
    }
    let dss = root.get_deref(b"DSS", doc)?.as_dict()?;
    let mut remaining = 16 * 1024 * 1024;
    let mut read = |name: &[u8], max: usize, item_limit: usize| -> Result<Vec<Vec<u8>>> {
        if !dss.has(name) {
            return Ok(Vec::new());
        }
        let entries = dss.get_deref(name, doc)?.as_array()?;
        if entries.len() > max {
            return Err(invalid("DSS evidence array exceeds its resource limit"));
        }
        entries
            .iter()
            .map(|object| {
                let id = object.as_reference()?;
                let stream = doc.get_object(id)?.as_stream()?;
                // Pass the remaining aggregate budget into the decoder before
                // allocating a stream, including each layer of nested filters.
                let bytes = stream.decompressed_content_with_limit(item_limit.min(remaining))?;
                remaining = remaining
                    .checked_sub(bytes.len())
                    .ok_or_else(|| invalid("DSS evidence exceeds its aggregate 16 MiB limit"))?;
                Ok(bytes)
            })
            .collect()
    };
    let evidence = ValidationEvidence {
        certificates_der: read(b"Certs", 64, crate::certificates::MAX_CERTIFICATE_BYTES)?,
        ocsp_responses_der: read(b"OCSPs", 32, 4 * 1024 * 1024)?,
        crls_der: read(b"CRLs", 32, 4 * 1024 * 1024)?,
    };
    evidence.validate()?;
    Ok(evidence)
}
pub(crate) fn merge_evidence(
    options: &mut ValidationOptions,
    evidence: &ValidationEvidence,
) -> Result<()> {
    evidence.validate()?;
    for (target, additional) in [
        (&mut options.intermediates_der, &evidence.certificates_der),
        (
            &mut options.ocsp_responses_der,
            &evidence.ocsp_responses_der,
        ),
        (&mut options.crls_der, &evidence.crls_der),
    ] {
        for bytes in additional {
            if !target.contains(bytes) {
                target.push(bytes.clone());
            }
        }
    }
    options.validate()
}
/// Append supplied evidence only after signatures, certificate paths and each
/// supplied OCSP/CRL have been cryptographically validated. VRI associations are
/// added only for signatures with complete good revocation coverage. A certificate
/// only DSS is useful chain material, but is not labeled an LTV result.
pub fn embed_pdf_validation_evidence(
    input: &[u8],
    evidence: &ValidationEvidence,
    options: &ValidationOptions,
) -> Result<Vec<u8>> {
    options.validate()?;
    evidence.validate()?;
    if evidence.summary().bytes == 0 {
        return Err(invalid(
            "Select certificate or revocation evidence to embed",
        ));
    }
    let mut effective = options.clone();
    merge_evidence(&mut effective, evidence)?;
    let report = crate::verify_pdf_signatures(input, &effective)?;
    if report.signatures.is_empty() {
        return Err(invalid(
            "Validation evidence embedding requires a signed document",
        ));
    }
    let mut accepted_evidence = BTreeSet::new();
    let mut fully_valid = BTreeSet::new();
    let mut associations: BTreeMap<[u32; 2], BTreeMap<&str, BTreeSet<String>>> = BTreeMap::new();
    for signature in &report.signatures {
        let mut related: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
        for pool in ["Certs", "OCSPs", "CRLs"] {
            related.insert(pool, BTreeSet::new());
        }
        if let Some(cms) = &signature.cms {
            for signer in &cms.signers {
                related.get_mut("Certs").unwrap().extend(
                    signer
                        .trust
                        .certificates
                        .iter()
                        .map(|c| c.sha256_fingerprint.clone()),
                );
                associate_revocation(&mut related, &signer.revocation);
                for timestamp in &signer.timestamps {
                    if let Some(trust) = &timestamp.trust {
                        related.get_mut("Certs").unwrap().extend(
                            trust
                                .certificates
                                .iter()
                                .map(|c| c.sha256_fingerprint.clone()),
                        );
                    }
                    if let Some(revocation) = &timestamp.revocation {
                        associate_revocation(&mut related, revocation);
                    }
                }
            }
        }
        if let Some(timestamp) = &signature.timestamp {
            if let Some(trust) = &timestamp.trust {
                related.get_mut("Certs").unwrap().extend(
                    trust
                        .certificates
                        .iter()
                        .map(|c| c.sha256_fingerprint.clone()),
                );
            }
            if let Some(revocation) = &timestamp.revocation {
                associate_revocation(&mut related, revocation);
            }
        }
        associations.insert(signature.object_id, related);
        if signature.byte_range_integrity.status != ValidationState::Valid {
            return Err(invalid(
                "A PDF signature has an invalid byte range or unsupported content",
            ));
        }
        if let Some(cms) = &signature.cms {
            let mut complete = true;
            for signer in &cms.signers {
                if signer.integrity.status != ValidationState::Valid
                    || !signer.trust.trusted
                    || signer.revocation.status == RevocationState::Revoked
                {
                    return Err(invalid("DSS embedding requires valid signatures and explicitly trusted certificate paths"));
                }
                complete &= signer.revocation.status == RevocationState::Good;
                for cert in &signer.revocation.certificates {
                    for e in &cert.evidence {
                        if e.status == RevocationState::Good {
                            accepted_evidence.insert(e.sha256.clone());
                        }
                    }
                }
                for timestamp in &signer.timestamps {
                    if timestamp.status != ValidationState::Valid {
                        return Err(invalid("A signature timestamp did not validate"));
                    }
                    if let Some(revocation) = &timestamp.revocation {
                        complete &= revocation.status == RevocationState::Good;
                        for cert in &revocation.certificates {
                            for e in &cert.evidence {
                                if e.status == RevocationState::Good {
                                    accepted_evidence.insert(e.sha256.clone());
                                }
                            }
                        }
                    }
                }
            }
            if complete {
                fully_valid.insert(signature.object_id);
            }
        } else if let Some(timestamp) = &signature.timestamp {
            if timestamp.status != ValidationState::Valid
                || !timestamp.trust.as_ref().is_some_and(|t| t.trusted)
            {
                return Err(invalid(
                    "Document timestamp did not validate to an explicit trust anchor",
                ));
            }
            if let Some(revocation) = &timestamp.revocation {
                for cert in &revocation.certificates {
                    for e in &cert.evidence {
                        if e.status == RevocationState::Good {
                            accepted_evidence.insert(e.sha256.clone());
                        }
                    }
                }
                if revocation.status == RevocationState::Good {
                    fully_valid.insert(signature.object_id);
                }
            }
        } else {
            return Err(invalid(
                "Signature validation did not produce a CMS or timestamp report",
            ));
        }
    }
    for bytes in evidence
        .ocsp_responses_der
        .iter()
        .chain(evidence.crls_der.iter())
    {
        if !accepted_evidence.contains(&hex(&hash(SHA256, &[bytes])?)) {
            return Err(invalid("Supplied revocation evidence is stale, unrelated, unverified, or does not report a certificate as good"));
        }
    }
    let previous = crate::validation::load_pdf(input)?;
    let root_id = previous.trailer.get(b"Root")?.as_reference()?;
    let mut root = previous.get_object(root_id)?.as_dict()?.clone();
    let mut dss = if root.has(b"DSS") {
        root.get_deref(b"DSS", &previous)?.as_dict()?.clone()
    } else {
        Dictionary::new()
    };
    let mut vri = if dss.has(b"VRI") {
        dss.get_deref(b"VRI", &previous)?.as_dict()?.clone()
    } else {
        Dictionary::new()
    };
    if vri.len() > 256 {
        return Err(invalid("Existing VRI dictionary exceeds its entry limit"));
    }
    let mut material = evidence.clone();
    // Store signer/intermediate certificates needed for the validated paths.
    for (_, signature) in crate::validation::signature_dictionaries(&previous)? {
        let contents = signature.get(b"Contents")?.as_str()?;
        let length = crate::validation::der_length(contents)?;
        let cms = crate::cms_signing::decode_cms(&contents[..length])?;
        for cert in crate::cms_signing::cms_certificates(&cms)? {
            let der = cert.to_der()?;
            if !material.certificates_der.contains(&der) {
                material.certificates_der.push(der);
            }
        }
    }
    material.validate()?;
    let mut incremental = IncrementalDocument::create_from(input.to_vec(), previous.clone());
    let mut pools: BTreeMap<&str, BTreeMap<String, Object>> = BTreeMap::new();
    for (name, data) in [
        ("Certs", &material.certificates_der),
        ("OCSPs", &material.ocsp_responses_der),
        ("CRLs", &material.crls_der),
    ] {
        let mut refs = if dss.has(name.as_bytes()) {
            dss.get_deref(name.as_bytes(), &previous)?
                .as_array()?
                .clone()
        } else {
            Vec::new()
        };
        let mut hashes = BTreeMap::new();
        for r in &refs {
            let bytes = previous
                .get_object(r.as_reference()?)?
                .as_stream()?
                .decompressed_content_with_limit(4 * 1024 * 1024)?;
            hashes.insert(hash(SHA256, &[&bytes])?, r.clone());
        }
        for bytes in data {
            let fingerprint = hash(SHA256, &[bytes])?;
            if !hashes.contains_key(&fingerprint) {
                let id = incremental
                    .new_document
                    .add_object(Stream::new(dictionary! {}, bytes.clone()));
                let object = Object::Reference(id);
                refs.push(object.clone());
                hashes.insert(fingerprint, object);
            }
        }
        if !refs.is_empty() {
            dss.set(name, Object::Array(refs.clone()));
        }
        pools.insert(
            name,
            hashes
                .into_iter()
                .map(|(hash, object)| (hex(&hash), object))
                .collect(),
        );
    }
    // ETSI EN 319 142-1 5.4.2.2: hash the complete Contents binary string,
    // including zero padding. SHA-1 here is a standardized lookup key, not trust.
    for (id, signature) in crate::validation::signature_dictionaries(&previous)? {
        if !fully_valid.contains(&[id.0, u32::from(id.1)]) {
            continue;
        }
        let key = hex(&sha1::Sha1::digest(signature.get(b"Contents")?.as_str()?));
        let mut entry = Dictionary::new();
        entry.set("Type", "VRI");
        for (pool, name) in [("Certs", "Cert"), ("OCSPs", "OCSP"), ("CRLs", "CRL")] {
            let pool_refs = pools
                .get(pool)
                .ok_or_else(|| invalid("Missing DSS evidence pool"))?;
            let selected = associations
                .get(&[id.0, u32::from(id.1)])
                .and_then(|a| a.get(pool))
                .ok_or_else(|| invalid("Missing verified evidence association"))?;
            let refs: Vec<_> = selected
                .iter()
                .filter_map(|hash| pool_refs.get(hash).cloned())
                .collect();
            if !refs.is_empty() {
                entry.set(name, Object::Array(refs));
            }
        }
        let vri_id = incremental.new_document.add_object(entry);
        vri.set(key.as_str(), vri_id);
    }
    dss.set("Type", "DSS");
    if !vri.is_empty() {
        let id = incremental.new_document.add_object(vri);
        dss.set("VRI", id);
    }
    let id = incremental.new_document.add_object(dss);
    root.set("DSS", id);
    // Declare DSS for legacy documents without claiming PDF 2.0 conformance.
    let version = root
        .get(b"Version")
        .and_then(Object::as_name)
        .ok()
        .and_then(|n| std::str::from_utf8(n).ok())
        .unwrap_or(&previous.version)
        .to_owned();
    if !version.starts_with("2.") {
        let mut extensions = if root.has(b"Extensions") {
            root.get_deref(b"Extensions", &previous)?.as_dict()?.clone()
        } else {
            Dictionary::new()
        };
        if !extensions.has(b"ESIC") {
            extensions.set(
                "ESIC",
                dictionary! { "BaseVersion" => "1.7", "ExtensionLevel" => 1 },
            );
        }
        root.set("Extensions", extensions);
        if version.as_str() < "1.7" {
            root.set("Version", "1.7");
        }
    }
    incremental
        .new_document
        .objects
        .insert(root_id, root.into());
    let mut output = Vec::new();
    incremental.save_to(&mut output)?;
    if !output.starts_with(input) {
        return Err(invalid(
            "DSS update unexpectedly changed previously signed bytes",
        ));
    }
    // Confirm the appended storage is readable under the same bounded parser.
    extract_pdf_validation_evidence(&output)?;
    Ok(output)
}

fn associate_revocation<'a>(
    related: &mut BTreeMap<&'a str, BTreeSet<String>>,
    report: &crate::RevocationReport,
) {
    for cert in &report.certificates {
        for evidence in &cert.evidence {
            if evidence.status == RevocationState::Good {
                if let Some(set) = related.get_mut(if evidence.kind == "ocsp" {
                    "OCSPs"
                } else {
                    "CRLs"
                }) {
                    set.insert(evidence.sha256.clone());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_dss_expansion_at_the_aggregate_budget() {
        let mut doc = Document::with_version("1.7");
        let mut references = Vec::new();
        for _ in 0..5 {
            let mut stream = Stream::new(dictionary! {}, vec![42; 4 * 1024 * 1024]);
            stream.compress().unwrap();
            references.push(Object::Reference(doc.add_object(stream)));
        }
        let dss = doc.add_object(dictionary! {"OCSPs" => references});
        let root = doc.add_object(dictionary! {"Type" => "Catalog", "DSS" => dss});
        doc.trailer.set("Root", root);
        assert!(read_evidence_from_document(&doc).is_err());
    }
}
