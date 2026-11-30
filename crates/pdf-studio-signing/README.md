# pdf-studio-signing

Reusable offline PDF certificate signing, CMS verification, explicit-anchor certificate validation, RFC 3161 timestamps, OCSP/CRL validation, and incremental DSS/VRI storage. The crate also provides provider-neutral signing documents, recipients, routing, and field placement used by the separate DocuSign adapter.

`SigningWorkflow::routing_stages()` groups recipients into ordered stages with parallel participants. `validate_layouts()` validates explicit field placements against the caller's final exported PDF page sizes. Workflow validation rejects duplicate identities, non-signing recipients with signing fields, invalid checkbox values and prefilled signature/automatic identity fields. UI and provider adapters remain separate from this crate.

`SigningIdentity` imports PKCS#8 DER/PEM, encrypted PKCS#8, and modern MAC-protected PKCS#12 identities. It signs with RSA/SHA-256, ECDSA P-256/SHA-256, or ECDSA P-384/SHA-384 using RustCrypto. Keys remain in memory. The core has no networking, filesystem persistence, browser dependencies, automatic trust-store discovery, or commercial account requirements.

`prepare_pdf_signature` preserves the complete original PDF as an identical byte prefix. `complete_verified` cryptographically checks detached CMS against its exact reserved byte ranges before returning an incrementally signed PDF. `verify_pdf_signatures` distinguishes content integrity, certificate trust, revocation evidence, timestamps, and later revisions. Embedded certificates are never automatically trusted.

Timestamp requests bind a random nonce and SHA-256 imprint; timestamp attachment and document timestamp completion require an explicit trusted TSA path. DSS embedding checks supplied revocation evidence before adding it; VRI entries are created only for signatures with complete good revocation coverage.

This is a bounded, documented validation profile, not an accreditation or a claim of complete RFC 5280 policy processing, Adobe trust-list membership, qualified signatures, PDF/A, or PAdES LT/LTA conformance. Encrypted, XFA, certified, and field-locked PDF signing needs an additional policy-aware integration.

See [certificate workflows, APIs, limits and tests](../../docs/certificate-signing.md) and [DocuSign integration](../../docs/signing.md).
