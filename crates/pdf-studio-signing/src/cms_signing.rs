//! RFC 5652 detached CMS with DER signed attributes and independent verification.
use crate::{
    certificates::{
        certificate_info, parse_certificate, validate_chain, Purpose, MAX_CERTIFICATES,
    },
    crypto::*,
    invalid, CertificateChainReport, CertificateInfo, Error, Result, SigningIdentity,
    ValidationCheck, ValidationOptions,
};
use cms::{
    cert::{CertificateChoices, IssuerAndSerialNumber},
    content_info::{CmsVersion, ContentInfo},
    signed_data::{
        CertificateSet, EncapsulatedContentInfo, SignedData, SignerIdentifier, SignerInfo,
        SignerInfos,
    },
};
use const_oid::ObjectIdentifier as Oid;
use der::{
    asn1::{Any, OctetString, SetOfVec},
    Decode, Encode, Sequence,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use x509_cert::{
    attr::{Attribute, Attributes},
    ext::pkix::SubjectKeyIdentifier,
    spki::AlgorithmIdentifierOwned,
    time::Time,
    Certificate,
};

pub(crate) const MAX_CMS_BYTES: usize = 1024 * 1024;
const SIGNING_CERT_V1: Oid = Oid::new_unwrap("1.2.840.113549.1.9.16.2.12");

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CmsSignerReport {
    pub certificate: CertificateInfo,
    pub digest_algorithm: String,
    pub signature_algorithm: String,
    pub integrity: ValidationCheck,
    pub trust: CertificateChainReport,
    pub revocation: crate::RevocationReport,
    /// Authenticated by the signer but NOT an independently trusted time.
    pub claimed_signing_time_unix: Option<u64>,
    pub timestamps: Vec<crate::TimestampReport>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CmsVerificationReport {
    pub content_type: String,
    pub detached: bool,
    pub signers: Vec<CmsSignerReport>,
}

#[derive(Sequence)]
struct SigningCertificateV2 {
    certs: Vec<EssCertIdV2>,
    policies: Option<Any>,
}
#[derive(Sequence)]
struct EssCertIdV2 {
    hash_algorithm: Option<AlgorithmIdentifierOwned>,
    cert_hash: OctetString,
    issuer_serial: Option<EssIssuerSerial>,
}
#[derive(Sequence)]
struct SigningCertificateV1 {
    certs: Vec<EssCertIdV1>,
    policies: Option<Any>,
}
#[derive(Sequence)]
struct EssCertIdV1 {
    cert_hash: OctetString,
    issuer_serial: Option<EssIssuerSerial>,
}
#[derive(Sequence)]
struct EssIssuerSerial {
    issuer: x509_cert::ext::pkix::name::GeneralNames,
    serial_number: x509_cert::serial_number::SerialNumber,
}

pub(crate) fn attribute(oid: Oid, value: impl Encode) -> Result<Attribute> {
    Ok(Attribute {
        oid,
        values: SetOfVec::try_from(vec![Any::from_der(&value.to_der()?)?])?,
    })
}
impl SigningIdentity {
    /// Sign bounded content fragments without concatenating PDF byte ranges.
    pub fn sign_detached(
        &self,
        content: &[&[u8]],
        signing_time_unix: Option<u64>,
    ) -> Result<Vec<u8>> {
        if content
            .iter()
            .try_fold(0usize, |n, p| n.checked_add(p.len()))
            .is_none_or(|n| n > 512 * 1024 * 1024)
        {
            return Err(invalid("Signed content exceeds 512 MiB"));
        }
        let digest_oid = self.digest_oid();
        let leaf = &self.certificates[0];
        let mut attrs = Attributes::default();
        attrs.insert(attribute(CONTENT_TYPE, DATA)?)?;
        attrs.insert(attribute(
            MESSAGE_DIGEST,
            OctetString::new(hash(digest_oid, content)?)?,
        )?)?;
        attrs.insert(attribute(
            SIGNING_CERT_V2,
            SigningCertificateV2 {
                certs: vec![EssCertIdV2 {
                    hash_algorithm: None,
                    cert_hash: OctetString::new(hash(SHA256, &[&leaf.to_der()?])?)?,
                    issuer_serial: None,
                }],
                policies: None,
            },
        )?)?;
        if let Some(time) = signing_time_unix {
            let datetime = der::DateTime::from_unix_duration(std::time::Duration::from_secs(time))?;
            let time = if datetime.year() <= 2049 {
                Time::UtcTime(der::asn1::UtcTime::from_date_time(datetime)?)
            } else {
                Time::GeneralTime(der::asn1::GeneralizedTime::from_date_time(datetime))
            };
            attrs.insert(attribute(SIGNING_TIME, time)?)?;
        }
        // RFC 5652 5.4: sign the complete DER SET OF (tag 0x31), not the
        // context-specific tag (0xa0) used in SignerInfo's wire encoding.
        let signed = attrs.to_der()?;
        let signature = self.sign_bytes(&signed)?;
        let signer = SignerInfo {
            version: CmsVersion::V1,
            sid: SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
                issuer: leaf.tbs_certificate.issuer.clone(),
                serial_number: leaf.tbs_certificate.serial_number.clone(),
            }),
            digest_alg: algorithm(digest_oid),
            signed_attrs: Some(attrs),
            signature_algorithm: self.signature_algorithm(),
            signature: OctetString::new(signature)?,
            unsigned_attrs: None,
        };
        let mut certs = SetOfVec::default();
        for cert in &self.certificates {
            certs.insert(CertificateChoices::Certificate(cert.clone()))?;
        }
        let sd = SignedData {
            version: CmsVersion::V1,
            digest_algorithms: SetOfVec::try_from(vec![algorithm(digest_oid)])?,
            encap_content_info: EncapsulatedContentInfo {
                econtent_type: DATA,
                econtent: None,
            },
            certificates: Some(CertificateSet(certs)),
            crls: None,
            signer_infos: SignerInfos(SetOfVec::try_from(vec![signer])?),
        };
        encode_cms(&sd)
    }
}
pub(crate) fn encode_cms(sd: &SignedData) -> Result<Vec<u8>> {
    let out = ContentInfo {
        content_type: SIGNED_DATA,
        content: Any::from_der(&sd.to_der()?)?,
    }
    .to_der()?;
    if out.len() > MAX_CMS_BYTES {
        return Err(invalid("CMS signature exceeds 1 MiB"));
    }
    Ok(out)
}
pub(crate) fn decode_cms(bytes: &[u8]) -> Result<SignedData> {
    if bytes.is_empty() || bytes.len() > MAX_CMS_BYTES {
        return Err(invalid("CMS signature must be at most 1 MiB"));
    }
    let content = ContentInfo::from_der(bytes)?;
    if content.content_type != SIGNED_DATA {
        return Err(invalid("Expected CMS SignedData"));
    }
    let sd = content.content.decode_as::<SignedData>()?;
    if sd.signer_infos.0.is_empty() || sd.signer_infos.0.len() > 16 {
        return Err(invalid("CMS must contain 1–16 signers"));
    }
    if sd
        .certificates
        .as_ref()
        .is_some_and(|c| c.0.len() > MAX_CERTIFICATES)
        || sd.digest_algorithms.len() > 8
    {
        return Err(invalid(
            "CMS certificate/digest count exceeds its resource limit",
        ));
    }
    for signer in sd.signer_infos.0.iter() {
        for attrs in [&signer.signed_attrs, &signer.unsigned_attrs]
            .into_iter()
            .flatten()
        {
            if attrs.len() > 64 || attrs.iter().any(|a| a.values.len() > 16) {
                return Err(invalid("CMS attributes exceed their resource limit"));
            }
            let mut seen = BTreeSet::new();
            if attrs.iter().any(|a| !seen.insert(a.oid)) {
                return Err(invalid("CMS contains duplicate attribute types"));
            }
        }
    }
    Ok(sd)
}
pub(crate) fn cms_certificates(sd: &SignedData) -> Result<Vec<Certificate>> {
    sd.certificates
        .as_ref()
        .map(|c| {
            c.0.iter()
                .map(|choice| match choice {
                    CertificateChoices::Certificate(cert) => {
                        parse_certificate(&cert.to_der()?)?;
                        Ok(cert.clone())
                    }
                    _ => Err(Error::Unsupported(
                        "CMS attribute certificates are not supported".into(),
                    )),
                })
                .collect()
        })
        .unwrap_or_else(|| Ok(Vec::new()))
}
pub(crate) fn signer_certificate<'a>(
    signer: &SignerInfo,
    certs: &'a [Certificate],
) -> Result<&'a Certificate> {
    let mut matches = Vec::new();
    for cert in certs {
        let matched = match &signer.sid {
            SignerIdentifier::IssuerAndSerialNumber(sid) => {
                if signer.version != CmsVersion::V1 {
                    return Err(invalid("Issuer/serial SignerInfo requires version 1"));
                }
                sid.issuer == cert.tbs_certificate.issuer
                    && sid.serial_number == cert.tbs_certificate.serial_number
            }
            SignerIdentifier::SubjectKeyIdentifier(ski) => {
                if signer.version != CmsVersion::V3 {
                    return Err(invalid("Subject-key-id SignerInfo requires version 3"));
                }
                cert.tbs_certificate
                    .get::<SubjectKeyIdentifier>()?
                    .is_some_and(|(_, id)| id == *ski)
            }
        };
        if matched {
            matches.push(cert);
        }
    }
    if matches.len() != 1 {
        return Err(invalid(
            "CMS signer identifier must match exactly one supplied certificate",
        ));
    }
    Ok(matches[0])
}
pub(crate) fn single_attribute(attrs: &Attributes, oid: Oid) -> Result<Option<&Any>> {
    let mut matched = attrs.iter().filter(|a| a.oid == oid);
    let Some(attr) = matched.next() else {
        return Ok(None);
    };
    if matched.next().is_some() || attr.values.len() != 1 {
        return Err(invalid(format!(
            "CMS attribute {oid} must have exactly one occurrence and value"
        )));
    }
    Ok(attr.values.iter().next())
}
fn check_issuer_serial(value: &Option<EssIssuerSerial>, cert: &Certificate) -> Result<()> {
    use x509_cert::ext::pkix::name::GeneralName;
    if let Some(value) = value {
        if value.serial_number != cert.tbs_certificate.serial_number || !value.issuer.iter().any(|n| matches!(n, GeneralName::DirectoryName(name) if name == &cert.tbs_certificate.issuer)) {
            return Err(invalid("ESS signing-certificate issuer/serial does not match the signer"));
        }
    }
    Ok(())
}
fn check_ess(attrs: &Attributes, cert: &Certificate, require: bool) -> Result<()> {
    let cert_der = cert.to_der()?;
    let mut present = false;
    if let Some(v) = single_attribute(attrs, SIGNING_CERT_V2)? {
        present = true;
        let value = v.decode_as::<SigningCertificateV2>()?;
        let first = value
            .certs
            .first()
            .ok_or_else(|| invalid("Empty ESS signingCertificateV2"))?;
        let digest = first.hash_algorithm.as_ref().map_or(SHA256, |a| a.oid);
        if first
            .hash_algorithm
            .as_ref()
            .is_some_and(|a| !absent_or_null(&a.parameters))
            || hash(digest, &[&cert_der])? != first.cert_hash.as_bytes()
        {
            return Err(invalid(
                "ESS signingCertificateV2 does not bind the signer certificate",
            ));
        }
        check_issuer_serial(&first.issuer_serial, cert)?;
    }
    if let Some(v) = single_attribute(attrs, SIGNING_CERT_V1)? {
        use sha1::Digest;
        present = true;
        let value = v.decode_as::<SigningCertificateV1>()?;
        let first = value
            .certs
            .first()
            .ok_or_else(|| invalid("Empty ESS signingCertificate"))?;
        if sha1::Sha1::digest(&cert_der).as_slice() != first.cert_hash.as_bytes() {
            return Err(invalid(
                "ESS signingCertificate does not bind the signer certificate",
            ));
        }
        check_issuer_serial(&first.issuer_serial, cert)?;
    }
    if require && !present {
        return Err(invalid(
            "Timestamp token is missing its ESS signer-certificate binding",
        ));
    }
    Ok(())
}
/// Verify CMS cryptography independently of certificate trust. Content fragments
/// must be the exact PDF ByteRange bytes; every digest is recalculated locally.
pub fn verify_detached_cms(
    cms_der: &[u8],
    content: &[&[u8]],
    options: &ValidationOptions,
) -> Result<CmsVerificationReport> {
    if content.len() > 1024
        || content
            .iter()
            .try_fold(0usize, |total, part| total.checked_add(part.len()))
            .is_none_or(|total| total > 512 * 1024 * 1024)
    {
        return Err(invalid(
            "CMS content exceeds 1024 slices or the 512 MiB validation limit",
        ));
    }
    options.validate()?;
    let sd = decode_cms(cms_der)?;
    if sd.encap_content_info.econtent.is_some() || sd.encap_content_info.econtent_type != DATA {
        return Err(invalid(
            "PDF signature requires detached CMS id-data content",
        ));
    }
    verify_cms(&sd, content, options, Purpose::Document, true)
}
pub(crate) fn verify_cms(
    sd: &SignedData,
    content: &[&[u8]],
    options: &ValidationOptions,
    purpose: Purpose,
    include_timestamps: bool,
) -> Result<CmsVerificationReport> {
    let mut certs = cms_certificates(sd)?;
    for c in &options.intermediates_der {
        let cert = parse_certificate(c)?;
        if !certs.contains(&cert) {
            certs.push(cert);
        }
    }
    let mut signers = Vec::new();
    for signer in sd.signer_infos.0.iter() {
        let cert = signer_certificate(signer, &certs)?;
        let integrity_result = (|| {
            if !absent_or_null(&signer.digest_alg.parameters) {
                return Err(invalid("Invalid CMS digest algorithm parameters"));
            }
            if !sd
                .digest_algorithms
                .iter()
                .any(|a| a.oid == signer.digest_alg.oid && absent_or_null(&a.parameters))
            {
                return Err(invalid(
                    "Signer digest is absent from SignedData.digestAlgorithms",
                ));
            }
            if let Some(attrs) = &signer.signed_attrs {
                let content_type = single_attribute(attrs, CONTENT_TYPE)?
                    .ok_or_else(|| invalid("Signed contentType attribute is missing"))?
                    .decode_as::<Oid>()?;
                if content_type != sd.encap_content_info.econtent_type {
                    return Err(invalid("Signed CMS content type does not match"));
                }
                let digest = single_attribute(attrs, MESSAGE_DIGEST)?
                    .ok_or_else(|| invalid("Signed messageDigest attribute is missing"))?
                    .decode_as::<OctetString>()?;
                if hash(signer.digest_alg.oid, content)? != digest.as_bytes() {
                    return Err(invalid(
                        "CMS messageDigest does not match the signed content",
                    ));
                }
                check_ess(attrs, cert, purpose == Purpose::Timestamp)?;
                verify_signature(
                    &cert.tbs_certificate.subject_public_key_info,
                    &signer.signature_algorithm,
                    Some(signer.digest_alg.oid),
                    &attrs.to_der()?,
                    signer.signature.as_bytes(),
                )
            } else {
                if sd.encap_content_info.econtent_type != DATA {
                    return Err(invalid("Non-data CMS content requires signed attributes"));
                }
                verify_signature_parts(
                    &cert.tbs_certificate.subject_public_key_info,
                    &signer.signature_algorithm,
                    Some(signer.digest_alg.oid),
                    content,
                    signer.signature.as_bytes(),
                )
            }
        })();
        let integrity = match integrity_result {
            Ok(()) => ValidationCheck::valid("CMS signature and message digest verify"),
            Err(e) => ValidationCheck::from_error(&e),
        };
        let claimed_time = if let Some(attrs) = &signer.signed_attrs {
            single_attribute(attrs, SIGNING_TIME)?
                .map(|a| Time::from_der(&a.to_der()?).map(|t| t.to_unix_duration().as_secs()))
                .transpose()?
        } else {
            None
        };
        let trust = validate_chain(cert, &certs, options, purpose)?;
        let revocation =
            crate::revocation::check_revocation_for_chain(cert, &certs, options, &trust)?;
        let mut timestamps = Vec::new();
        if include_timestamps {
            if let Some(attrs) = &signer.unsigned_attrs {
                if let Some(token) = single_attribute(attrs, TIMESTAMP_ATTR)? {
                    let result = crate::timestamp::verify_timestamp_token(
                        &token.to_der()?,
                        signer.signature.as_bytes(),
                        None,
                        options,
                    );
                    timestamps.push(match result {
                        Ok(report) => report,
                        Err(error) => crate::TimestampReport::failed(&error),
                    });
                }
            }
        }
        signers.push(CmsSignerReport {
            certificate: certificate_info(cert)?,
            digest_algorithm: signer.digest_alg.oid.to_string(),
            signature_algorithm: signer.signature_algorithm.oid.to_string(),
            integrity,
            trust,
            revocation,
            claimed_signing_time_unix: claimed_time,
            timestamps,
        });
    }
    Ok(CmsVerificationReport {
        content_type: sd.encap_content_info.econtent_type.to_string(),
        detached: sd.encap_content_info.econtent.is_none(),
        signers,
    })
}
