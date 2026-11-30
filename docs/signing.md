# Signing architecture and integration

Pdf Studio has two distinct signing paths: DocuSign eSignature workflows and local PDF certificate signing. A drawn or typed signature annotation remains a visual annotation; the certificate path adds an actual `/Sig` field and `/ByteRange`. See [local certificate workflows](certificate-signing.md) for identity import, cryptographic verification, trust, revocation, timestamps, and DSS/VRI storage.

## Reusable packages

| Package                                  | Responsibility                                                                                                                                                                                                                  |
| ---------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `pdf-studio-signing`                     | Provider-neutral documents, recipients, routing and field placement; workflow validation; incremental PDF signature preparation and completion.                                                                                 |
| `pdf-studio-docusign`                    | Public OAuth/PKCE request planning, account endpoint validation, typed common workflows, injectable asynchronous transport, optional native reqwest transport, complete generated eSignature v2.1 operation and schema catalog. |
| `web/lib/docusign.js`                    | Browser public-client OAuth, memory-only token lifecycle, account discovery/selection, request execution and typed workflow helpers. Accepts injected fetch, Web Crypto, window, clock, and public-settings storage.            |
| `web/lib/signing-composer.js`            | In-memory recipient and signing-field composition, stable identities, parallel/sequential routing, and page/anchor validation.                                                                                                  |
| `web/lib/signing-workspace.js`           | Current-document export, account/envelope navigation, recipient/field review, explicit draft/send/correct actions, and PDF/certificate downloads.                                                                               |
| `PdfSigningSession` in `pdf-studio-wasm` | Worker-owned local signing reservation; typed-array digest, prepared bytes and completion; bounded inputs and cancellation.                                                                                                     |

## DocuSign setup

Register an integration key as a **public client** using Authorization Code Grant with PKCE. Register the deployed application's `oauth-callback.html` as a redirect URI, enable CORS for OAuth calls, and register the application origin for API CORS. The browser requests the `signature cors` scopes. Demo and production use different OAuth hosts; the eSignature API base URI is always discovered from authenticated UserInfo rather than guessed from the deployment region.

The app's connection settings accept the public integration key and demo/production environment. The optional reusable-client `redirectUri` must use the app's origin. No client secret, RSA private key, or JWT impersonation credential belongs in the static Pages application. OAuth state, PKCE verifier, access token and refresh token remain in the client instance's private memory. Only public connection settings are saved. The callback verifies state, origin and popup identity, and consumes state before exchanging the authorization code. Disconnect/reconfiguration prevents late in-flight results from restoring a prior session.

Token expiry comes from the provider's `expires_in`. Expiring sessions can refresh with the in-memory refresh token; refresh failure requires another interactive connection. The client does not persist a refresh token or assume it has an unlimited lifetime. Account selection only permits accounts returned by the current sign-in. Bearer requests use HTTPS DocuSign endpoints with redirects disabled.

Official setup references:

- [Public Authorization Code Grant](https://developers.docusign.com/platform/auth/public-authcode-get-token)
- [Configure an integration application](https://developers.docusign.com/platform/configure-app)
- [Embedded signing from a CORS-enabled browser app](https://developers.docusign.com/docs/esign-rest-api/how-to/request-signature-in-cors-app-embedded)
- [Remote signing from a CORS-enabled browser app](https://developers.docusign.com/docs/esign-rest-api/how-to/request-signature-email-browser-cors)

## Browser application flow

1. Configure and connect a DocuSign account.
2. Enter the envelope subject and add recipients. The native drawer edits one recipient at a time, with **Needs to sign**, **Receives a copy**, and **Needs to view** roles. Matching signing-order numbers run in parallel; higher orders follow earlier stages. All recipients need distinct IDs, a name, and a valid email, and the agreement needs at least one signer.
3. Add optional signing fields in the collapsed **Signing fields** section. The editor shows one field at a time and supports signatures, initials, date signed, signer name/email, text, checkbox, company, and title. Use a one-based PDF page and top-left coordinates in PDF points, or searchable anchor text with point offsets. New fields start on the active document page. The final page count is checked when creating the draft; anchor text is resolved by the service and missing anchors are not silently ignored. The composer keeps up to 100 recipients and 1000 fields in memory; these are editor bounds, not an assertion of account entitlements.
4. Create a **draft** from the current exported PDF. `createDraft` always forces `status: "created"`, including when its caller passes a different status. Open DocuSign's sender view to review final field placement and configure additional recipients or account-specific options. Sender view is a separate DocuSign window, with the editor kept intact. Creating a draft never sends notifications to recipients.
5. Refresh/review the selected envelope. The app displays the current subject, recipient names, email addresses, roles and routing order. Explicit sending requires a review acknowledgement tied to that selected account/envelope data, including the returned signing tabs.
6. Immediately before sending, the workspace retrieves the envelope and recipients with signing tabs again. A status other than `created`, changed subject, changed recipient identity/routing/delivery mode, changed field data, changed account, or changed selection invalidates the action. The provider remains authoritative; this client-side recheck is not a server-side transaction lock. Stale reads cannot replace a newer review, even for the same selected envelope.
7. Refresh status or download the combined envelope PDF and completion certificate. Active envelopes expose a separate **Correct envelope** action that opens the provider's correction experience. Resend and void are separate user actions; void requires a reason.

Draft construction and request planning perform no network activity. Creating a remote draft, sending, resending, voiding, opening an embedded recipient experience, and retrieving documents each require an explicit client method call. The implementation and tests never contact recipients or use a live account.

## Account and service tools

The native E-sign panel now exposes the full pinned catalog through an optional, collapsed **Account & service tools** section. Search/group filters, declared parameters, JSON/binary/multipart bodies, schema-property insertion, concrete account-bound request preview, separate one-shot Execute, bounded response inspection and downloads are available without crowding the standard agreement workflow. See [service tools](docusign-service-tools.md) for the reusable helper, limits and validation.

## API coverage and extension points

The official eSignature specification is pinned to commit `858a3ae59b0edbc8beea4fa3a6d7fe803833dd68`, with source SHA-256 `77f1998c313d69701eca52cb80e860c2a4b7e97bdceea11fd0427f9405f06c2e`. The generated catalog contains **414 operations and 619 schemas**. Every declared operation is exercised by deterministic request-planning tests, including service discovery endpoints outside `/v2.1/accounts`.

`DocuSignApi::operation` and browser `invoke(operationId, input)` cover the entire pinned **eSignature v2.1** API surface. Parameters and request/response schemas remain available for client tooling. Typed convenience methods cover envelope drafts/status/send/void/resend, recipients and tabs, templates, sender/correction/recipient views, documents, completion certificates, audit events, form data, reminders and expiry. Generic invocation provides the rest of the catalog, including bulk sending, account configuration, custom tabs, folders, document generation, locks, sharing, responsive signing and other eSignature operations. Binary and multipart operations accept explicit raw bodies/content types; the browser also accepts `FormData`.

Rust models preserve unknown provider fields through extension maps. Extension maps may not replace the same model's typed properties, so an extension cannot bypass draft-only creation or replace an already validated recipient identity. The catalog is metadata for planning and tooling; it does not claim complete local JSON-schema validation of every service business rule. Provider validation errors and trace IDs are returned to the caller. Rate-limit responses retain `Retry-After`. Writes are not automatically retried.

This is complete routing coverage for the pinned eSignature API, **not** a claim that every DocuSign product or paid account entitlement is available. IAM, CLM, Navigator, Maestro, Rooms and other APIs have separate specifications. Advanced identity verification, qualified signatures, payments, notary and bulk-send availability depends on the connected account and integration's permissions. `DOCUSIGN_CAPABILITIES` deliberately reports account entitlements as unverified until the service establishes them. The app cannot supply a user's commercial account privileges or complete a production integration's provider approval process.

Regenerate from the exact official source:

```sh
python scripts/generate-docusign-api.py /path/to/esignature.rest.swagger-v2.1.json
```

The generator rejects a digest mismatch. The source is MIT licensed; its notice is retained at `crates/pdf-studio-docusign/api/LICENSE-DOCUSIGN`.

- [Official OpenAPI repository](https://github.com/docusign/OpenAPI-Specifications)
- [Pinned eSignature v2.1 specification](https://github.com/docusign/OpenAPI-Specifications/blob/858a3ae59b0edbc8beea4fa3a6d7fe803833dd68/esignature.rest.swagger-v2.1.json)
- [Generating custom tooling from official OpenAPI files](https://developers.docusign.com/tools/openapi-files)
- [Fixed field positioning in PDF points](https://developers.docusign.com/docs/esign-rest-api/esign101/concepts/tabs/fixed)
- [Anchor field placement and physical offset units](https://developers.docusign.com/docs/esign-rest-api/esign101/concepts/tabs/auto-place)

### Browser API example

```js
import { DocuSignClient, envelopeFromPdf } from './lib/docusign.js';

const signing = new DocuSignClient({ onChange: renderSigningState });
signing.configure({ clientId: publicIntegrationKey, environment: 'demo' });
// Call directly in the user's Connect button handler to retain popup activation.
await signing.connect();

const definition = envelopeFromPdf({
  bytes: exportedPdfBytes,
  name: 'Agreement.pdf',
  subject: 'Agreement for review',
  pageCount: 2,
  recipients: [
    {
      recipientId: '1',
      name: 'Example Signer',
      email: 'signer@example.test',
      role: 'signer',
      routingOrder: 1,
      fields: [
        {
          kind: 'signature',
          label: 'Approval',
          required: true,
          placement: 'page',
          page: 2,
          x: 72,
          y: 600,
        },
      ],
    },
    {
      recipientId: '2',
      name: 'Archive',
      email: 'archive@example.test',
      role: 'carbonCopy',
      routingOrder: 2,
    },
  ],
});
const draft = await signing.createDraft(definition);
const recipients = await signing.listRecipients(draft.envelopeId);
// A separate explicit send action, after review, calls signing.sendDraft(id).

const result = await signing.downloadDocument(draft.envelopeId, 'combined');
// result: { bytes: Uint8Array, contentType: string, filename: string }

const audit = await signing.invoke('AuditEvents_GetAuditEvents', {
  path: { envelopeId: draft.envelopeId },
});
```

Use an authenticated `clientUserId` and matching recipient identity for embedded signing. Obtaining a recipient view URL does not itself authenticate the recipient in the host application. The adapter returns the validated DocuSign URL; the application controls when and how to present it.

`SigningWorkflow::routing_stages()` exposes the validated parallel/sequential routing plan for native integrations. `SigningWorkflow::validate_layouts()` optionally checks page references and explicitly sized field bounds against caller-supplied dimensions of the **final exported PDF**, including its cropping and rotation. Anchor existence and provider-sized field dimensions require provider review. Both Rust `EnvelopeDefinition::from_workflow()` and browser `docuSignTabsFromFields()` use the provider's actual tab semantics: signature/initial optionality is `optional`, editable-field requirements are `required`, and checkbox state is `selected`. Automatic signer/date fields cannot be prefilled with an impersonated value. Native field editing does not mutate the PDF's content; it prepares the signing tabs attached to the DocuSign envelope.

## Local detached-CMS PDF signing

`prepare_pdf_signature(original_bytes, options)` uses an incremental PDF revision. The full original byte sequence remains an identical prefix of the prepared document. It adds an AcroForm signature widget, `/Sig`, `/Filter /Adobe.PPKLite`, `/SubFilter /adbe.pkcs7.detached`, fixed-width `/ByteRange`, and a zero-filled hexadecimal `/Contents` reservation. It preserves existing form fields and sets the append-only/signature flags.

The prepared object provides two signed byte slices and their SHA-256 digest. `SigningIdentity::sign_prepared` constructs detached DER CMS ContentInfo/SignedData over those slices using a locally imported RSA or ECDSA identity. External providers can supply their own CMS over the same slices. `complete_verified(cms, options)` verifies cryptographic integrity before embedding. The legacy `complete(cms)` checks only container framing/capacity; it remains available for adapters and does not establish cryptographic validity.

The default CMS capacity is 32 KiB, configurable from 1 KiB to 1 MiB. An oversized CMS requires a new reservation and a new signature; it cannot be inserted by growing the existing range. Signature names must be unique. The browser bridge accepts PDF inputs up to 128 MiB and option JSON up to 64 KiB. It owns one reservation and consumes it on completion attempt, or releases it on `cancel`.

Core signing preparation rejects encrypted input, XFA forms, certification permissions (`/Perms`/DocMDP), and field-lock policies until an adapter can evaluate those policies. Ordinary earlier approval signatures retain their original bytes when an additional signature revision is appended. Whether an existing signature's certification permissions allow a subsequent change is a separate question from preservation of its hash input.

The crate constructs and verifies CMS, imports memory-only identities, validates explicit-anchor paths, verifies OCSP/CRL evidence and RFC 3161 timestamps, and appends DSS/VRI evidence. The app supplies a native certificate chooser and user-driven TSA/OCSP transport. These implemented mechanisms do not constitute complete RFC 5280 policy processing, Adobe trust-list membership, qualified signing accreditation, or PDF/A/PAdES B-T/LT/LTA conformance; the exact supported profile and limits are documented in [certificate signing](certificate-signing.md).

```rust,ignore
use pdf_studio_signing::{prepare_pdf_signature, SignatureOptions};

let prepared = prepare_pdf_signature(&original_pdf, SignatureOptions {
    field_name: "ApprovalSignature".into(),
    signer_name: "Example Signer".into(),
    reason: "Approval".into(),
    ..Default::default()
})?;
let digest = prepared.sha256_digest();
let cms_der = external_certificate_signer.sign_detached_sha256(digest).await?;
let signed_pdf = prepared.complete(&cms_der)?;
```

The external signer shown above is a caller-supplied integration, not a built-in provider or an assertion that signing occurred.

## Verification

```sh
node --test tests/docusign.test.mjs tests/signing-composer.test.mjs tests/signing-workspace.test.mjs tests/signing-operations.test.mjs
cargo test -p pdf-studio-signing -p pdf-studio-docusign \
  --features pdf-studio-docusign/reqwest-transport
```

Fixtures cover all API routes, PKCE challenges, callback origin/window/state rejection, cancellation, in-memory refresh rotation, no implicit send, no automatic write retry, byte-exact downloads, account switches, stale review rejection, multi-recipient/role routing, signing-field ownership and coordinate validation, proper tab wire properties, concurrent composer edits during export, incremental signing, duplicate field rejection and prior-revision preservation. They exercise contracts with deterministic transports; they do not claim live account, delivered-envelope, trusted-certificate or production entitlement verification.
