# pdf-studio-docusign

Reusable DocuSign eSignature v2.1 request planning and an injectable asynchronous client. Includes all 414 operations and 619 schemas from the pinned official MIT-licensed OpenAPI specification, public OAuth/PKCE builders, typed common workflows, binary/multipart bodies, normalized provider errors and optional HTTPS reqwest transport.

Requests are inert until explicitly executed. `create_draft` forces `created`; `send_draft`, `void_envelope` and `resend_envelope` are separate operations. Account endpoints come from authenticated UserInfo. Bearer tokens are not serializable and are redacted by Debug. The supplied native transport disables redirects and retries.

```rust,ignore
use pdf_studio_docusign::{DocuSignApi, OperationInput};

let api = DocuSignApi::new("https://demo.docusign.net", account_id)?;
let planned = api.operation(
    "AuditEvents_GetAuditEvents",
    OperationInput::default().path("envelopeId", envelope_id),
)?;
// An explicit transport/client call executes planned; construction alone does not.
```

See [signing architecture, browser setup, API scope, and verification](../../docs/signing.md). Full routing coverage does not grant commercial account entitlements or cover separate DocuSign products outside eSignature. The schema catalog supports tooling; service business validation remains authoritative.
