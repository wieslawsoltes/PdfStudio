use lopdf::{dictionary, Document, Object, Stream};
use pdf_studio_signing::{prepare_pdf_signature, SignatureOptions};
use sha2::{Digest, Sha256};

fn fixture() -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let content = doc.add_object(Stream::new(dictionary! {}, b"q 0 0 10 10 re S Q".to_vec()));
    let page = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()], "Contents" => content });
    doc.objects.insert(
        pages_id,
        dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }.into(),
    );
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", root);
    let mut bytes = vec![];
    doc.save_to(&mut bytes).unwrap();
    bytes
}
// A minimal structural ContentInfo/SignedData fixture, deliberately not a real signature.
const CMS_CONTAINER: &[u8] = &[
    0x30, 0x0f, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02, 0xa0, 0x02, 0x30,
    0x00,
];

#[test]
fn rejects_unbounded_signature_metadata_before_loading_document() {
    for options in [
        SignatureOptions {
            field_name: "s".repeat(257),
            ..Default::default()
        },
        SignatureOptions {
            reason: "r".repeat(4097),
            ..Default::default()
        },
        SignatureOptions {
            signer_name: "s".repeat(4097),
            ..Default::default()
        },
        SignatureOptions {
            location: "l".repeat(4097),
            ..Default::default()
        },
    ] {
        assert!(prepare_pdf_signature(&fixture(), options).is_err());
    }
}

#[test]
fn preserves_original_revision_and_signs_every_byte_except_contents() {
    let original = fixture();
    let prepared = prepare_pdf_signature(
        &original,
        SignatureOptions {
            signer_name: "Example signer Łukasz".into(),
            reason: "Approval".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(prepared.as_bytes().starts_with(&original));
    let [start, first_len, second_start, second_len] = prepared.byte_range();
    assert_eq!(start, 0);
    assert_eq!(second_start + second_len, prepared.as_bytes().len());
    assert_eq!(second_start - first_len, 2 + prepared.cms_capacity() * 2);
    let mut hash = Sha256::new();
    hash.update(&prepared.as_bytes()[..first_len]);
    hash.update(&prepared.as_bytes()[second_start..]);
    let actual: [u8; 32] = hash.finalize().into();
    assert_eq!(prepared.sha256_digest(), actual);
    let parsed = Document::load_mem(prepared.as_bytes()).unwrap();
    let signature = parsed
        .get_object(prepared.signature_object)
        .unwrap()
        .as_dict()
        .unwrap();
    assert_eq!(
        signature.get(b"SubFilter").unwrap().as_name().unwrap(),
        b"adbe.pkcs7.detached"
    );
    assert_eq!(
        signature
            .get(b"ByteRange")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_i64().unwrap() as usize)
            .collect::<Vec<_>>(),
        prepared.byte_range()
    );
    let before = prepared.as_bytes().to_vec();
    let signed = prepared.complete(CMS_CONTAINER).unwrap();
    assert_eq!(signed.len(), before.len());
    assert_eq!(&signed[..first_len], &before[..first_len]);
    assert_eq!(&signed[second_start..], &before[second_start..]);
    assert!(Document::load_mem(&signed).is_ok());
}

#[test]
fn appending_a_second_signature_preserves_the_complete_first_revision() {
    let first = prepare_pdf_signature(&fixture(), SignatureOptions::default())
        .unwrap()
        .complete(CMS_CONTAINER)
        .unwrap();
    let second = prepare_pdf_signature(
        &first,
        SignatureOptions {
            field_name: "Signature2".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(second.as_bytes().starts_with(&first));
    let parsed = Document::load_mem(second.as_bytes()).unwrap();
    let root = parsed.catalog().unwrap();
    let form = parsed
        .get_object(root.get(b"AcroForm").unwrap().as_reference().unwrap())
        .unwrap()
        .as_dict()
        .unwrap();
    assert_eq!(form.get(b"Fields").unwrap().as_array().unwrap().len(), 2);
    assert_eq!(form.get(b"SigFlags").unwrap().as_i64().unwrap(), 3);
}

#[test]
fn rejects_duplicate_field_names_bad_bounds_and_non_cms_payloads() {
    let original = fixture();
    assert!(prepare_pdf_signature(
        &original,
        SignatureOptions {
            page_number: 2,
            ..Default::default()
        }
    )
    .is_err());
    assert!(prepare_pdf_signature(
        &original,
        SignatureOptions {
            cms_capacity: 2,
            ..Default::default()
        }
    )
    .is_err());
    assert!(prepare_pdf_signature(
        &original,
        SignatureOptions {
            rectangle: [0.0, 0.0, f32::NAN, 100.0],
            ..Default::default()
        }
    )
    .is_err());
    assert!(
        prepare_pdf_signature(&original, SignatureOptions::default())
            .unwrap()
            .complete(b"not CMS")
            .is_err()
    );
    let first = prepare_pdf_signature(&original, SignatureOptions::default())
        .unwrap()
        .complete(CMS_CONTAINER)
        .unwrap();
    assert!(prepare_pdf_signature(&first, SignatureOptions::default()).is_err());
}

#[test]
fn rejects_certification_permissions_instead_of_silently_breaking_them() {
    let mut doc = Document::load_mem(&fixture()).unwrap();
    let root_id = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
    doc.get_object_mut(root_id)
        .unwrap()
        .as_dict_mut()
        .unwrap()
        .set("Perms", dictionary! { "DocMDP" => Object::Null });
    let mut bytes = vec![];
    doc.save_to(&mut bytes).unwrap();
    let error = prepare_pdf_signature(&bytes, SignatureOptions::default()).unwrap_err();
    assert!(error.to_string().contains("DocMDP"));
}
