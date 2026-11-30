use der::{Decode, Encode};
use lopdf::{dictionary, Document, Stream};
use pdf_studio_signing::*;
use std::{fs, path::PathBuf, process::Command};

const TIME: u64 = 1_795_996_800;
const ROOT: &[u8] = include_bytes!("fixtures/root.der");
const CONTENT: &[u8] = include_bytes!("fixtures/content.bin");
fn fixture(name: &str) -> Vec<u8> {
    fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}
fn options() -> ValidationOptions {
    ValidationOptions {
        verification_time_unix: TIME,
        trusted_roots_der: vec![ROOT.to_vec()],
        ..Default::default()
    }
}

#[test]
fn rejects_unbounded_fragment_counts_before_cms_parsing() {
    let fragments = vec![&[][..]; 1025];
    assert!(verify_detached_cms(&[], &fragments, &options())
        .unwrap_err()
        .to_string()
        .contains("1024 slices"));
}
fn identity(kind: &str) -> SigningIdentity {
    let certs = [fixture(&format!("{kind}.der")), ROOT.to_vec()];
    let key = der::SecretDocument::from_pem(
        std::str::from_utf8(&fixture(&format!("{kind}-key.pem"))).unwrap(),
    )
    .unwrap()
    .1;
    SigningIdentity::from_pkcs8(&certs, key.as_bytes()).unwrap()
}
fn pdf() -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let pages = d.new_object_id();
    let content = d.add_object(Stream::new(dictionary! {}, b"q 0 0 10 10 re S Q".to_vec()));
    let page = d.add_object(dictionary! {"Type"=>"Page", "Parent"=>pages, "MediaBox"=>vec![0.into(),0.into(),612.into(),792.into()], "Contents"=>content});
    d.objects.insert(
        pages,
        dictionary! {"Type"=>"Pages", "Kids"=>vec![page.into()], "Count"=>1}.into(),
    );
    let root = d.add_object(dictionary! {"Type"=>"Catalog", "Pages"=>pages});
    d.trailer.set("Root", root);
    let mut out = Vec::new();
    d.save_to(&mut out).unwrap();
    out
}
fn scratch(label: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "pdfstudio-signing-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}
fn openssl_available() -> bool {
    Command::new("openssl")
        .arg("version")
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
fn rsa_and_both_curves_sign_verify_and_do_not_trust_embedded_roots() {
    for kind in ["rsa", "ec256", "ec384"] {
        let identity = identity(kind);
        let cms = identity.sign_detached(&[CONTENT], Some(TIME)).unwrap();
        let report = verify_detached_cms(&cms, &[CONTENT], &options()).unwrap();
        assert_eq!(
            report.signers[0].integrity.status,
            ValidationState::Valid,
            "{kind}: {report:?}"
        );
        assert!(report.signers[0].trust.trusted, "{kind}: {report:?}");
        assert_eq!(
            report.signers[0].revocation.status,
            RevocationState::NotChecked
        );
        let untrusted = ValidationOptions {
            trusted_roots_der: vec![],
            ..options()
        };
        assert!(
            !verify_detached_cms(&cms, &[CONTENT], &untrusted)
                .unwrap()
                .signers[0]
                .trust
                .trusted
        );
        assert_eq!(
            verify_detached_cms(&cms, &[b"tampered content"], &options())
                .unwrap()
                .signers[0]
                .integrity
                .status,
            ValidationState::Invalid
        );
        if openssl_available() {
            let dir = scratch(kind);
            fs::write(dir.join("cms.der"), &cms).unwrap();
            fs::write(dir.join("data"), CONTENT).unwrap();
            fs::write(dir.join("root.pem"), fixture("root.pem")).unwrap();
            let output = Command::new("openssl")
                .args(["cms", "-verify", "-binary", "-inform", "DER", "-in"])
                .arg(dir.join("cms.der"))
                .arg("-content")
                .arg(dir.join("data"))
                .arg("-CAfile")
                .arg(dir.join("root.pem"))
                .args(["-purpose", "any", "-attime", &TIME.to_string(), "-out"])
                .arg(dir.join("out"))
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "OpenSSL rejected {kind}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(fs::read(dir.join("out")).unwrap(), CONTENT);
            fs::remove_dir_all(dir).unwrap();
        }
    }
}
#[test]
fn independently_generated_openssl_cms_and_pss_verify() {
    for fixture in ["openssl-cms.der", "openssl-pss.der"] {
        let report = verify_detached_cms(&self::fixture(fixture), &[CONTENT], &options()).unwrap();
        assert_eq!(
            report.signers[0].integrity.status,
            ValidationState::Valid,
            "{report:?}"
        );
        assert!(report.signers[0].trust.trusted);
    }
}
#[test]
fn pkcs12_and_encrypted_pkcs8_import_verify_passwords_and_match_keys() {
    let pfx = fixture("identity.p12");
    let id = SigningIdentity::from_pkcs12(&pfx, "fixture-password").unwrap();
    assert_eq!(id.algorithm(), SigningAlgorithm::RsaSha256);
    assert!(SigningIdentity::from_pkcs12(&pfx, "wrong password").is_err());
    let mut bad = pfx.clone();
    let end = bad.len() - 1;
    bad[end] ^= 1;
    assert!(SigningIdentity::from_pkcs12(&bad, "fixture-password").is_err());
    let certs = [fixture("rsa.pem"), fixture("root.pem")].concat();
    let encrypted = fixture("encrypted-key.pem");
    assert!(SigningIdentity::from_pem(&certs, &encrypted, Some("fixture-password")).is_ok());
    assert!(SigningIdentity::from_pem(&certs, &encrypted, Some("wrong")).is_err());
    assert!(
        SigningIdentity::from_pem(&fixture("ec256.pem"), &fixture("rsa-key.pem"), None).is_err()
    );
    assert!(!format!("{id:?}").contains("PRIVATE KEY"));
}
#[test]
fn trust_checks_time_critical_extensions_and_certificate_signature() {
    let leaf = fixture("rsa.der");
    let expired = ValidationOptions {
        verification_time_unix: 2_082_758_400,
        ..options()
    };
    assert_eq!(
        validate_certificate_chain(&leaf, &[], &expired)
            .unwrap()
            .status,
        ValidationState::Invalid
    );
    let mut cert = x509_cert::Certificate::from_der(&leaf).unwrap();
    cert.tbs_certificate
        .extensions
        .as_mut()
        .unwrap()
        .push(x509_cert::ext::Extension {
            extn_id: const_oid::ObjectIdentifier::new_unwrap("1.2.3.4.9"),
            critical: true,
            extn_value: der::asn1::OctetString::new(vec![5, 0]).unwrap(),
        });
    let report = validate_certificate_chain(&cert.to_der().unwrap(), &[], &options()).unwrap();
    assert_eq!(report.status, ValidationState::Unsupported);
    let mut bad = leaf;
    let end = bad.len() - 1;
    bad[end] ^= 1;
    assert!(
        !validate_certificate_chain(&bad, &[], &options())
            .unwrap()
            .trusted
    );
}
#[test]
fn pdf_signatures_cover_exact_revisions_and_verified_completion_is_transactional() {
    let original = pdf();
    let signer = identity("rsa");
    let prepared = prepare_pdf_signature(&original, SignatureOptions::default()).unwrap();
    let cms = signer.sign_prepared(&prepared, Some(TIME)).unwrap();
    let signed = prepared.complete_verified(&cms, &options()).unwrap();
    assert!(signed.starts_with(&original));
    let report = verify_pdf_signatures(&signed, &options()).unwrap();
    assert_eq!(report.signatures.len(), 1);
    assert_eq!(
        report.signatures[0].byte_range_integrity.status,
        ValidationState::Valid,
        "{report:?}"
    );
    assert!(report.signatures[0].covers_current_document);
    assert_eq!(
        report.signatures[0].cms.as_ref().unwrap().signers[0]
            .integrity
            .status,
        ValidationState::Valid
    );
    let second = signer
        .sign_pdf(
            &signed,
            SignatureOptions {
                field_name: "Second".into(),
                ..Default::default()
            },
            TIME,
        )
        .unwrap();
    let report = verify_pdf_signatures(&second, &options()).unwrap();
    assert_eq!(report.signatures.len(), 2);
    assert!(!report.signatures[0].covers_current_document);
    assert!(report.signatures[1].covers_current_document);
    let mut corrupt = signed.clone();
    let pos = corrupt
        .windows(15)
        .position(|w| w == b"0 0 10 10 re S ")
        .unwrap();
    corrupt[pos + 4] = b'2';
    assert_eq!(
        verify_pdf_signatures(&corrupt, &options())
            .unwrap()
            .signatures[0]
            .cms
            .as_ref()
            .unwrap()
            .signers[0]
            .integrity
            .status,
        ValidationState::Invalid
    );
    let different = prepare_pdf_signature(
        &pdf(),
        SignatureOptions {
            reason: "Different reservation".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(different.complete_verified(&cms, &options()).is_err());
}
#[test]
fn full_crl_and_authorized_ocsp_are_verified_and_stale_evidence_is_not_good() {
    let good = verify_crl(
        &fixture("rsa.der"),
        ROOT,
        &fixture("good-crl.der"),
        &options(),
    )
    .unwrap();
    assert_eq!(good.status, RevocationState::Good);
    let revoked = verify_crl(
        &fixture("ec256.der"),
        ROOT,
        &fixture("revoked-crl.der"),
        &options(),
    )
    .unwrap();
    assert_eq!(revoked.status, RevocationState::Revoked);
    let stale = ValidationOptions {
        verification_time_unix: TIME + 40 * 86400,
        ..options()
    };
    assert_eq!(
        verify_crl(&fixture("rsa.der"), ROOT, &fixture("good-crl.der"), &stale)
            .unwrap()
            .status,
        RevocationState::Stale
    );
    for (name, leaf, expected) in [
        ("good-ocsp.der", "rsa.der", RevocationState::Good),
        ("revoked-ocsp.der", "ec256.der", RevocationState::Revoked),
    ] {
        let response = fixture(name);
        let parsed = x509_ocsp::OcspResponse::from_der(&response).unwrap();
        let basic = x509_ocsp::BasicOcspResponse::from_der(
            parsed.response_bytes.unwrap().response.as_bytes(),
        )
        .unwrap();
        let now = basic
            .tbs_response_data
            .produced_at
            .0
            .to_unix_duration()
            .as_secs();
        let mut opts = options();
        opts.verification_time_unix = now;
        let report = verify_ocsp(&fixture(leaf), ROOT, &response, None, &opts).unwrap();
        assert_eq!(report.status, expected, "{report:?}");
        assert!(verify_ocsp(&fixture(leaf), ROOT, &response, Some(&[42; 16]), &opts).is_err());
        let mut tampered = x509_ocsp::OcspResponse::from_der(&response).unwrap();
        let mut basic = x509_ocsp::BasicOcspResponse::from_der(
            tampered
                .response_bytes
                .as_ref()
                .unwrap()
                .response
                .as_bytes(),
        )
        .unwrap();
        let mut bits = basic.signature.as_bytes().unwrap().to_vec();
        bits[0] ^= 1;
        basic.signature = der::asn1::BitString::from_bytes(&bits).unwrap();
        tampered.response_bytes.as_mut().unwrap().response =
            der::asn1::OctetString::new(basic.to_der().unwrap()).unwrap();
        assert!(verify_ocsp(
            &fixture(leaf),
            ROOT,
            &tampered.to_der().unwrap(),
            None,
            &opts
        )
        .is_err());
    }
}
#[test]
fn dss_appends_verified_evidence_preserves_signatures_and_deduplicates() {
    let signed = identity("rsa")
        .sign_pdf(&pdf(), SignatureOptions::default(), TIME)
        .unwrap();
    let evidence = ValidationEvidence {
        certificates_der: vec![ROOT.to_vec()],
        crls_der: vec![fixture("good-crl.der")],
        ..Default::default()
    };
    let saved = embed_pdf_validation_evidence(&signed, &evidence, &options()).unwrap();
    assert!(saved.starts_with(&signed));
    let report = verify_pdf_signatures(&saved, &options()).unwrap();
    assert_eq!(
        report.signatures[0].cms.as_ref().unwrap().signers[0]
            .revocation
            .status,
        RevocationState::Good
    );
    let doc = Document::load_mem(&saved).unwrap();
    let dss = doc
        .catalog()
        .unwrap()
        .get_deref(b"DSS", &doc)
        .unwrap()
        .as_dict()
        .unwrap();
    assert_eq!(
        dss.get_deref(b"VRI", &doc)
            .unwrap()
            .as_dict()
            .unwrap()
            .len(),
        1
    );
    let again = embed_pdf_validation_evidence(&saved, &evidence, &options()).unwrap();
    assert_eq!(
        extract_pdf_validation_evidence(&again)
            .unwrap()
            .summary()
            .crls,
        1
    );
    let mut bad = evidence;
    bad.crls_der = vec![vec![1, 2, 3]];
    assert!(embed_pdf_validation_evidence(&signed, &bad, &options()).is_err());
}
fn timestamp_response(request: &[u8]) -> Option<Vec<u8>> {
    if !openssl_available() {
        return None;
    }
    let dir = scratch("tsa");
    for name in ["tsa.pem", "tsa-key.pem", "root.pem", "tsa.cnf"] {
        fs::write(dir.join(name), fixture(name)).unwrap();
    }
    fs::write(dir.join("tsa-serial"), b"01\n").unwrap();
    fs::write(dir.join("request.der"), request).unwrap();
    let output = Command::new("openssl")
        .current_dir(&dir)
        .args([
            "ts",
            "-reply",
            "-config",
            "tsa.cnf",
            "-queryfile",
            "request.der",
            "-out",
            "response.der",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let response = fs::read(dir.join("response.der")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    Some(response)
}
#[test]
fn timestamp_response_checks_nonce_imprint_tsa_trust_and_pdf_document_timestamp() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let opts = ValidationOptions {
        verification_time_unix: now,
        ..options()
    };
    let signer = identity("rsa");
    let prepared = prepare_pdf_signature(&pdf(), SignatureOptions::default()).unwrap();
    let cms = signer.sign_prepared(&prepared, Some(now)).unwrap();
    let request = create_signature_timestamp_request(&cms, None).unwrap();
    let Some(response) = timestamp_response(&request.der) else {
        return;
    };
    let report = verify_signature_timestamp_response(&cms, &request, &response, &opts).unwrap();
    assert_eq!(report.status, ValidationState::Valid, "{report:?}");
    assert!(report.nonce_checked);
    let timestamped = attach_signature_timestamp(&cms, &request, &response, &opts).unwrap();
    let signed = prepared.complete_verified(&timestamped, &opts).unwrap();
    let verification = verify_pdf_signatures(&signed, &opts).unwrap();
    assert_eq!(
        verification.signatures[0].cms.as_ref().unwrap().signers[0].timestamps[0].status,
        ValidationState::Valid
    );
    let mut wrong = request.clone();
    wrong.nonce[0] ^= 1;
    assert!(attach_signature_timestamp(&cms, &wrong, &response, &opts).is_err());
    let untrusted = ValidationOptions {
        trusted_roots_der: vec![],
        ..opts.clone()
    };
    assert!(attach_signature_timestamp(&cms, &request, &response, &untrusted).is_err());
    let reservation = prepare_pdf_timestamp(
        &signed,
        SignatureOptions {
            field_name: "DocumentTimestamp".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let request = create_timestamp_request_for_sha256(&reservation.sha256_digest(), None).unwrap();
    let response = timestamp_response(&request.der).unwrap();
    let timestamped_pdf = reservation
        .complete_timestamp(&request, &response, &opts)
        .unwrap();
    let report = verify_pdf_signatures(&timestamped_pdf, &opts).unwrap();
    assert_eq!(report.signatures.len(), 2);
    assert_eq!(
        report.signatures[1].timestamp.as_ref().unwrap().status,
        ValidationState::Valid
    );
}
