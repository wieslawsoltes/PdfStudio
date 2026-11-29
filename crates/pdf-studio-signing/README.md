# pdf-studio-signing

Provider-neutral signing documents, recipients, routing and field placement, plus incremental PDF detached-CMS preparation. The preparer preserves the original byte sequence, appends a real signature widget/dictionary, reserves fixed-size Contents/ByteRange, and exposes signed slices and their SHA-256 digest. Completion embeds external DER CMS without changing any byte outside its reserved Contents.

`SigningWorkflow::routing_stages()` groups recipients into ordered stages with parallel participants. `validate_layouts()` validates explicit field placements against the caller's final exported PDF page sizes. Workflow validation rejects duplicate identities, non-signing recipients with signing fields, invalid checkbox values and prefilled signature/automatic identity fields. UI and provider adapters remain separate from this crate.

The crate does not contain keys, CMS creation, certificate trust evaluation, revocation checks, timestamp acquisition or a PAdES conformance claim. Encrypted, XFA, certified and field-locked PDFs are rejected until an appropriate policy-aware adapter is supplied. A visual signature annotation and a cryptographic PDF signature are separate operations.

See [the integration protocol, limits and tests](../../docs/signing.md). The wasm wrapper `PdfSigningSession` exposes the same protocol to a bounded browser-worker session.
