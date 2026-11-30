# DocuSign account and service tools

The E-sign workspace includes a collapsed **Account & service tools** section.
It exposes every operation in the pinned eSignature v2.1 catalog through one
native Fluent workflow. The usual PDF attachment, recipient/field composition,
draft review and explicit Send workflow remains the default signing experience.

The catalog currently contains 414 operations and 619 schemas, pinned to the
same upstream commit and SHA-256 used by `pdf-studio-docusign`. Search matches
operation names, routes and groups. Group and read/change filters narrow results;
operation and schema-property lists show 12 entries per page. Browsing the catalog
does not require or initiate a provider request.

## Request workflow

1. Select an operation. Its method, route and whether it can change service state
   are shown before entering data.
2. Supply declared path and query parameters. `accountId` always comes from the
   connected account and cannot be overridden by the request draft.
3. Choose an explicit body format: none, JSON, a binary file, or multipart form.
   Request-schema properties can be searched and inserted into a JSON object as
   empty starting values. Provider business rules are still validated by DocuSign.
4. Select JSON or downloadable-binary response handling and choose **Prepare
   request preview**. This constructs the concrete method, encoded URL,
   account/environment, parameters, content type, byte count and body preview.
   Attached files include names, part names, sizes and SHA-256 fingerprints.
5. Review the request, then choose **Run read request** or **Execute account
   change**. The prepared request is consumed once. Editing a request or changing
   accounts invalidates its preview, and no write is automatically retried.
6. Inspect the bounded result preview and explicitly download the complete
   response when needed. Provider-returned URLs are displayed as data; they do
   not automatically navigate or execute.

Multipart form parameters are validated against the catalog's required parts.
File bytes retain their chosen MIME type; `FormData` supplies its own correct
boundary instead of using a caller-generated boundary header. Raw binary uploads
use the selected content type. JSON is parsed and serialized as JSON, including
primitive JSON values. Syntax checks and schema-property insertion do not claim
to replace all account-specific service validation.

## Reusable host service

`web/lib/signing-operations.js` exports `SigningOperations` and
`SIGNING_OPERATION_LIMITS`. The helper depends on the existing injectable
`DocuSignClient` interface and accepts injected change/download callbacks.

```js
const tools = new SigningOperations({ client, onChange: render });
tools.select('Envelopes_GetEnvelope');
tools.parameter('path', 'envelopeId', envelopeId);
const preview = tools.preview();
// Render preview; invoke only from the user's separate Execute action.
await tools.execute(preview.id);
```

`SigningWorkspace` owns a helper instance, routes `signing-ops-*` actions and
adds its serializable snapshot. The native `signing_operations.rs` component
renders the controls. A service write clears cached selected-envelope recipients,
so the standard signing review workflow must reload current provider data before
sending. Existing send-time recipient and subject revalidation remains intact.

The helper constructs requests through `planDocuSignOperation`, retaining the
existing DocuSign base-URI validation and declared route catalog. It uses the
account discovered by OAuth UserInfo. OAuth access/refresh tokens remain private
to `DocuSignClient`; the UI never receives an Authorization header from a prepared
request. Authentication and transport headers are not user-editable in this panel.

## Transient data and bounds

Uploaded bytes, prepared transport bodies, abort controllers and complete result
buffers remain private transient fields. UI snapshots include file metadata and
bounded previews. The native editor also receives the editable request draft,
including the original `draft.bodyText`; this can contain user-entered access
codes, passwords or other request data. It is not a credential-free diagnostic
snapshot and should not be logged or shared indiscriminately. Preview redaction
does not replace this draft or change the actual request sent to the provider.
None of these buffers or request drafts are serialized into project documents,
recovery or local storage. Account reset/disconnect discards them.

Request JSON is limited to 256 KiB. Up to eight files may be attached, totaling
32 MiB; a raw binary body uses exactly one. Path/query values are limited to
4,000 bytes per value, and the planned URL is limited to 16,000 characters.
The helper retains results up to 64 MiB, while the existing client bounds network
response reading. Request previews are at most 16,000 characters and result
previews at most 32,000, with additional bounded object traversal. Recognized
credential keys are redacted in previews, including recipient access codes,
activation codes, API/current/new/template passwords, password-recovery answers,
HMAC values and resource tokens. The same bounded inspection applies to JSON
serialized inside multipart text fields or response strings. Preview omission
flags include shortened nested strings, arrays, objects and deep structures,
even when the final preview is shorter than its overall character cap.
An explicitly downloaded response is
the complete service response, so its sensitive data remains the caller's data.

Cancellation aborts the fetch and prevents a late response from replacing current
state. A submitted write may already have reached the provider; the UI therefore
requires a new preview for any retry and advises checking remote state after a
write ends without a retained result. A response from an old account or stale
request is discarded. There is no automated delivery, bulk-send or account change
triggered merely by opening this section or selecting an operation.

This is UI access to the complete **pinned eSignature catalog**. Separate DocuSign
products such as CLM, IAM, Rooms or Maestro have independent API specifications.
Provider permissions, paid entitlements, integration approval and CORS registration
remain enforced by the connected service. See [signing setup and API boundaries](signing.md).

## Validation

```sh
node --test tests/signing-operations.test.mjs tests/signing-workspace.test.mjs
cargo check -p pdf-studio-ui
```

Tests enumerate all 414 operations, validate catalog paging, inspect exact encoded
routes and account binding, reject stale previews and account overrides, exercise
one-shot write execution/cancellation, preserve binary and multipart bytes, verify
schema insertion and input limits, redact credential fields, and discard results
on account changes. Transports and downloads are deterministic test doubles; no
real provider request, recipient notification or account mutation occurs in tests.

## Primary references

- [Pinned official OpenAPI specification](https://github.com/docusign/OpenAPI-Specifications/blob/858a3ae59b0edbc8beea4fa3a6d7fe803833dd68/esignature.rest.swagger-v2.1.json).
- [Formatting eSignature API requests and multipart bodies](https://developers.docusign.com/docs/esign-rest-api/esign101/rules-and-limits/requests).
- [UserInfo account and base-URI discovery](https://developers.docusign.com/platform/auth/reference/user-info).
- [eSignature API categories](https://developers.docusign.com/docs/esign-rest-api/reference).
