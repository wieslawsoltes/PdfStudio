# Local PDF certificate workflows

The Protect drawer supports importing a local identity, signing and saving a
PDF, inspecting existing signatures, managing explicit trust anchors, importing
validation evidence, appending a Document Security Store, and requesting
signature or document timestamps. Advanced settings live in expandable sections.
Passwords use masked native controls and do not enter the UI snapshot or layout
diagnostics.

## Architecture and ownership

| Component                                       | Responsibility                                                                                                            |
| ----------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| `pdf-studio-signing`                            | Offline identity import, CMS cryptography, certificate paths, timestamps, revocation, incremental signature/DSS revisions |
| `PdfSigningIdentity` / `PdfSigningSession`      | Binary Wasm boundary and consuming reservation lifecycle                                                                  |
| `web/lib/certificate-worker.js`                 | Private identity handles, bounded reservations, expiry, clear/cancel, worker dispatch                                     |
| `web/lib/local-signing.js`                      | Session trust/evidence, public snapshots, atomic workflows, explicit endpoint transport                                   |
| `crates/pdf-studio-ui/src/certificate_tools.rs` | Native responsive certificate controls and separated verification results                                                 |

The worker retains at most four identities and eight reservations. Reservations
expire after five minutes. Import replacement is atomic: an invalid new identity
does not destroy the current one. Clearing an identity invalidates its pending
reservations. Completion consumes the reservation even if verification fails.
Clearing the workspace cancels transport and discards late results.

Private keys and passwords are never stored in app settings, IndexedDB, projects,
snapshots, reports, or service requests. Rust secret buffers and key types are
zeroized on disposal; caller-owned binary import buffers are scrubbed on success,
failure, and early rejection. JavaScript strings are immutable and browser/GC
copies cannot be guaranteed erased. Applications must not log import arguments or
retain independent copies. OS keychains, hardware tokens, and remote signing
identities require a separate adapter; importing a certificate does not connect
an external account.

## Supported identity and cryptographic profile

| Area                       | Implemented profile                                                                                                                                             |
| -------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Signing                    | RSA PKCS#1 v1.5 with SHA-256; ECDSA P-256 with SHA-256; ECDSA P-384 with SHA-384                                                                                |
| Verification               | RSA PKCS#1 v1.5 and ECDSA P-256/P-384 with SHA-256/384/512; RSA-PSS with explicit SHA-2 and matching MGF1 digest, trailer field 1                               |
| RSA bounds                 | 2048–8192-bit modulus, exponent at most 64 bits; restricted RSA-PSS public-key profiles are explicitly unsupported                                              |
| Identity formats           | PKCS#8 DER, PEM certificates plus PKCS#8 PEM, combined PEM, encrypted PKCS#8, PKCS#12 PFX with MAC and PBES2/PBKDF2/AES encryption                              |
| PKCS#12 authentication     | SHA-1/SHA-256/SHA-384/SHA-512 MAC; exactly one private key matching exactly one supplied certificate                                                            |
| Legacy identity encryption | RC2/3DES legacy PKCS#12 PBE and scrypt are rejected; re-export using modern PBES2/PBKDF2/AES                                                                    |
| CMS                        | Detached SignedData, canonical signed attributes, content digest/type, signingCertificateV2 binding; existing ESS signingCertificate v1 binding is also checked |
| PDF signatures             | `adbe.pkcs7.detached`, `ETSI.CAdES.detached`; RFC 3161 document timestamps use `ETSI.RFC3161`                                                                   |

SHA-1 is accepted only where an interoperable identifier or legacy PFX MAC
requires it: OCSP CertID/responder identifiers, ESS v1 certificate identifiers,
and the standardized VRI dictionary key. SHA-1 document/certificate signature
verification is not enabled. New CMS signatures include ESS v2 SHA-256 binding.

The generic `sign_detached` primitive accepts arbitrary caller content; the PDF
signing workflow additionally checks the identity's document-signing profile at
the caller's chosen signing time. Keys are not generated or exported by the UI.

## Interpreting verification

The report intentionally exposes separate results:

- **Byte ranges**: the signed ranges cover the declared revision and the excluded
  gap exactly matches the signature Contents value. The signature dictionary is
  checked again inside the signed revision to detect unsigned relabeling.
- **Signature integrity**: the content digest, signed attributes, certificate
  binding, and cryptographic signature match.
- **Certificate trust**: a verified path reaches an anchor explicitly supplied by
  the user. An embedded self-signed root does not create trust.
- **Revocation**: good, revoked, unknown, not checked, stale, invalid, or unsupported.
  A matching signature with no revocation evidence does not establish revocation
  status.
- **Timestamp**: signature, imprint, requested nonce/policy when available, TSA
  path, authority time, and separate revocation status. A signer-claimed signing
  date is not an independently verified timestamp.
- **Coverage**: whether the signature covers the current document or an earlier
  revision, including the exact number of later bytes.

Paths check certificate validity, issuer signatures, AKI/SKI and issuer/serial
relationships, CA basic constraints, path-length restrictions, and key usages.
Document EKUs include the standard document-signing OID and the Microsoft and
Adobe document-signing OIDs. TSA certificates require the exclusive critical
timeStamping EKU. Delegated OCSP responders require the OCSP-signing EKU and a
verified issuing path plus OCSP no-check or current responder CRL evidence.

Name constraints, policy mappings/constraints, inhibit-any-policy, and unknown
critical extensions produce an unsupported result rather than an accepted path.
This profile does not implement the complete RFC 5280 policy-tree algorithm.
Name matching uses parsed ASN.1 name equality. Verification time is supplied by
the host; timestamp chain checks use the token's nominal generation time.
Historical proof of certificate validity at a signing time requires additional
archive/policy evaluation and is not inferred from a timestamp alone.

The verifier inspects active signature dictionaries in the loaded document and
checks their original revisions. It is not a complete historical scan for
signatures removed from later revisions. DocMDP/FieldMDP change authorization is
reported separately as unsupported when present. Append preservation alone does
not establish that a later edit was permitted by a certification signature.

## Revocation, timestamps, and DSS

Core functions perform no network I/O. The browser sends a request only when the
user supplies a service URL and invokes its action. Endpoints require HTTPS
(localhost HTTP is allowed for local services), redirects are rejected, browser
credentials are omitted, and responses have a timeout, media-type check, and
streaming size limit. Certificate AIA/CDP URLs are not automatically followed.
The service must permit the application's browser origin through CORS.

OCSP acquisition uses a random nonce and SHA-256 CertID. Validation checks issuer
hashes, serial, responder authorization/signature, nonce when requested,
producedAt/thisUpdate/nextUpdate, and the caller's maximum evidence age. Imported
OCSP input is a complete successful OCSPResponse containing BasicOCSPResponse;
bare BasicOCSPResponse is not accepted. Full direct CRLs check issuer binding,
signature, key usage, freshness, and serial membership. Delta, partitioned, and
indirect CRLs are explicitly unsupported.

Imported evidence is initially labeled structurally inspected, **not signature
verified**. It is checked against actual signer paths during PDF verification.
Current DSS evidence and explicitly supplied evidence are used; revocation
containers embedded inside legacy CMS signed/unsigned attributes are not
automatically extracted by this implementation.

`embed_pdf_validation_evidence` requires verified signatures and explicitly
trusted paths and validates each supplied OCSP/CRL against a relevant path.
Certificate-only DSS storage is allowed without claiming long-term validity.
VRI associations contain only the relevant verified materials and are created
only when every non-anchor certificate has good revocation coverage. Evidence
streams are deduplicated. The entire old PDF remains byte-identical; the new
catalog and evidence are appended in an incremental revision. Legacy PDF uses
the ESIC extension declaration where needed.

RFC 3161 signature timestamps bind the CMS signature value; document timestamps
bind the PDF's reserved byte ranges. A new timestamp must match the request
nonce/imprint/policy and a trusted TSA path before it can be embedded. These
mechanisms are useful building blocks but do not assert Adobe AATL/EUTL trust,
qualified signing status, PAdES B-T/LT/LTA accreditation, or automatic evidence
renewal/archive validation.

## Core API example

```rust,ignore
use pdf_studio_signing::{
    SigningIdentity, SignatureOptions, ValidationOptions, verify_pdf_signatures,
};

let identity = SigningIdentity::from_pkcs12(&pfx_bytes, &password)?;
let signed = identity.sign_pdf(&pdf_bytes, SignatureOptions {
    field_name: "Approval".into(),
    reason: "Reviewed".into(),
    ..Default::default()
}, verification_time_unix)?;
let report = verify_pdf_signatures(&signed, &ValidationOptions {
    verification_time_unix,
    trusted_roots_der: explicitly_selected_roots,
    ..Default::default()
})?;
// Inspect integrity, trust, revocation and revision coverage independently.
```

External signers can use `prepare_pdf_signature`, `signed_slices`, and
`complete_verified`. The legacy `complete` method remains a structural container
insertion primitive for provider adapters; it does **not** assert cryptographic
validity. Browser certificate actions always use verified completion.

The reusable host class exposes `snapshot`, `importIdentity`, `clear`, `sign`,
`verify`, `importTrust`, `removeTrust`, `importEvidence`, `clearEvidence`,
`embedEvidence`, `timestampDocument`, and `acquireOcsp`. Signing and embedding
return `{bytes, report}`. `snapshot()` includes only public identity metadata,
trust/evidence summaries, operation status, and verification results.

## Resource bounds and verification

PDF signing/verification is limited to 512 MiB in the Rust core and 128 MiB at
the browser boundary. CMS is at most 1 MiB, certificates 256 KiB each, chain inputs
64 certificates, path depth 16, and path search 256 attempts. Evidence is bounded
to 64 certificates, 32 CRLs, and 32 OCSP responses with a 16 MiB aggregate DSS
decompression budget. Each revocation record is at most 4 MiB. PKCS#12 import
limits both iteration counts and the aggregate KDF work budget. Stream decoding
is bounded per stream; the general PDF parser's allocations are not a formal
whole-document memory isolation boundary.

```sh
cargo test -p pdf-studio-signing --locked
node --test tests/certificate-worker.test.mjs tests/local-signing.test.mjs
PDF_STUDIO_REQUIRE_WASM=1 node --test tests/certificate-wasm.test.mjs
```

Authored OpenSSL fixtures test RSA/P-256/P-384, independently verified CMS, PSS,
password/MAC failures, malformed/expired certificates, tampering, revocation,
nonce binding, incremental DSS, timestamping, and failed/cleared reservations.
No test calls an external CA/TSA, provider account, or recipient. Fixture private
keys are deliberately public test material and must never be used as an identity.

## Primary references

- [RFC 5652: CMS](https://www.rfc-editor.org/rfc/rfc5652.html)
- [RFC 5280: certificates and CRLs](https://www.rfc-editor.org/rfc/rfc5280.html)
- [RFC 3161: timestamp protocol](https://www.rfc-editor.org/rfc/rfc3161.html)
- [RFC 6960: OCSP](https://www.rfc-editor.org/rfc/rfc6960.html)
- [RFC 7292: PKCS#12](https://www.rfc-editor.org/rfc/rfc7292.html)
- [ETSI EN 319 142-1 V1.3.1](https://www.etsi.org/deliver/etsi_en/319100_319199/31914201/01.03.01_60/en_31914201v010301p.pdf)
- [Adobe signature OIDs](https://www.adobe.com/devnet-docs/acrobatetk/tools/DigSigDC/oids.html)
- [Microsoft document-signing EKU](https://learn.microsoft.com/en-us/security/trusted-root/program-requirements)
- [RustCrypto CMS](https://docs.rs/cms/0.2.3/cms/), [X.509](https://docs.rs/x509-cert/0.2.5/x509_cert/), [RSA](https://docs.rs/rsa/0.9.10/rsa/), [P-256](https://docs.rs/p256/0.13.2/p256/), [P-384](https://docs.rs/p384/0.13.1/p384/)
