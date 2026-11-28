# Storage providers, OAuth setup, and reusable clients

Pdf Studio has a provider-neutral file browser and transfer layer. The browser application uses `web/lib/storage-providers/index.js`; native and other Rust applications can use `crates/pdf-studio-storage` without FerroUI, the PDF renderer, or browser globals. These are working provider implementations, with deterministic HTTP and persistence tests. Cloud sign-in requires an OAuth application registered for the deployment's origin. No developer account, client secret, or personal access token is included in this repository.

## Locations and capability boundaries

| Location          | Browse and search                                    | Read and write                                                  | Folder operations                                   | Conditional content writes                                                            | Resumable upload                               |
| ----------------- | ---------------------------------------------------- | --------------------------------------------------------------- | --------------------------------------------------- | ------------------------------------------------------------------------------------- | ---------------------------------------------- |
| Browser workspace | Local IndexedDB hierarchy                            | Original Blob bytes                                             | Create, rename, move, recursive delete              | Atomic revision check in the same IndexedDB transaction                               | Not needed                                     |
| Device folder     | User-selected directory                              | File System Access handles                                      | Create and delete; portable rename/move unavailable | Best-effort `lastModified:size` check                                                 | Chunked local writer, not a remote session     |
| Google Drive      | Authorized Drive folder hierarchy                    | Original bytes; supported Google-native documents export as PDF | Create, rename, move, trash                         | Version preflight and ETag when exposed; **not an atomic compare-and-swap guarantee** | 8 MiB chunks, acknowledged byte ranges         |
| Dropbox           | App-authorized folder hierarchy                      | Original bytes                                                  | Create, rename, move, delete                        | Content commit uses the expected `rev`                                                | 8 MiB chunks, cursor/offset recovery           |
| OneDrive          | Signed-in user's default drive                       | Original bytes                                                  | Create, rename, move, recycle                       | Graph `If-Match` on supported requests, including upload-session creation             | 320 KiB-aligned chunks, server-reported ranges |
| iCloud / Files    | Items explicitly chosen through the operating system | File picker and save picker where supported; download fallback  | No remote folder management                         | Best-effort chosen-file revision check                                                | No cloud session                               |

The `conditionalWrite` flag advertises a provider-side revision condition, not a distributed lock. Dropbox binds the revision to its content commit. Microsoft documents `If-Match` for session creation; the adapter does not claim that it locks a file against other writers for the entire transfer. Google Drive's version comparison is useful for detecting a stale opened file but cannot remove the race between a check and an update. Device metadata checks have a similar limitation. Folder rename/move operations can have weaker conditions than content writes, especially on Dropbox.

Drive uses the full `https://www.googleapis.com/auth/drive` scope so the Files panel can browse existing files. It does **not** pretend that `drive.file` exposes every existing file. This is a restricted scope and must be declared in the application's consent configuration. A future narrower `drive.file` mode would also need Google Picker integration to grant access to selected existing files. [Google's scope reference](https://developers.google.com/workspace/drive/api/guides/api-specific-auth) distinguishes these permissions and their verification requirements.

The current cloud browser opens the ordinary Drive root, Dropbox app-authorized root, and OneDrive default drive. It does not enumerate Google shared-drive libraries, Microsoft SharePoint sites or every drive in a tenant, Dropbox team namespaces, sharing permissions, or version histories. Such APIs can be added behind the same contracts without treating an item ID as a filesystem path.

### iCloud and the system Files boundary

Apple documents app-owned iCloud document containers, CloudKit containers, and user-authorized document pickers. CloudKit is not a general REST interface to the user's iCloud Drive. Pdf Studio therefore uses the operating system's Files/document picker; iCloud Drive and other installed providers appear when that OS/browser exposes them. The app never invents an iCloud listing, account-login, or upload API.

On browsers with `showOpenFilePicker` and `showSaveFilePicker`, a chosen handle can be read and written directly. Otherwise, opening uses a normal file input and saving uses a browser download. In Safari/iOS the user chooses the available Files destination through the operating system/browser. A completed download is reported as `delivery: 'download'`, and is not retained as an overwriteable cloud location. Local directory handles are kept for the current tab, not silently reopened across sessions.

References: [Apple's iCloud service configuration](https://developer.apple.com/documentation/xcode/configuring-icloud-services), [document picker introduction](https://developer.apple.com/library/archive/documentation/FileManagement/Conceptual/DocumentPickerProgrammingGuide/Introduction/Introduction.html), and [CloudKit container API tokens](https://developer.apple.com/documentation/cloudkit/obtaining-an-api-token-for-an-icloud-container).

## Registering public OAuth applications

For the standard GitHub Pages deployment, the application is at:

```text
https://wieslawsoltes.github.io/PdfStudio/
```

The Dropbox/Microsoft callback is:

```text
https://wieslawsoltes.github.io/PdfStudio/oauth-callback.html
```

Use the actual deployment URL for a fork or custom domain. Redirect paths and trailing slashes must match the provider registration exactly. The build copies `web/lib/storage-providers/oauth-callback.html` to the distribution root. The callback has no dependency on the application bundle; it removes the authorization code from browser history, returns the result to the original same-origin window, and closes.

### Google Drive

1. Create or select a Google Cloud project and enable the Google Drive API.
2. Configure the OAuth consent screen and the full Drive scope. Add your test users while the application is in testing. For a public release, follow Google's restricted-scope verification requirements for the actual application and data handling.
3. Create an OAuth client of type **Web application**. Add `https://wieslawsoltes.github.io` as an authorized JavaScript origin, or your own deployment origin. Origins contain no `/PdfStudio/` path.
4. Enter the public client ID in Pdf Studio's Google Drive configuration. Do not enter or distribute a client secret.
5. Choose Connect and grant Drive access in Google's consent window.

The adapter uses the [Google Identity Services token model](https://developers.google.com/identity/oauth2/web/guides/use-token-model), which is designed for browser-side API calls. The GIS script is prepared before the click that requests a token. If it is still loading, the user receives a retry message; the app does not start a popup after losing the browser's user activation. If a deployment uses a content security policy, it must allow the official GIS script and Google API connections according to Google's integration guidance.

### Dropbox

1. Register a scoped app in the Dropbox App Console. Choose **Full Dropbox** for the general file-browser behavior. An **App folder** registration is also usable, but its listing is limited to that app's folder.
2. Enable `files.metadata.read`, `files.metadata.write`, `files.content.read`, and `files.content.write`.
3. Register the exact callback URL above.
4. Enter the app key as the public client ID in Pdf Studio. No app secret is used in the browser.
5. Choose Connect. The adapter uses authorization code flow with PKCE S256 and requests online access only.

See [Dropbox authorization guidance](https://docs.dropboxapi.com/dropbox-api/docs/get-started/authorization) and the [upload API's public-client and header requirements](https://docs.dropboxapi.com/dropbox-api/api-reference/user-endpoints/files/upload). Dropbox's special JSON request header is escaped to ASCII, including surrogate pairs, so Unicode filenames remain valid HTTP headers.

### OneDrive / Microsoft Entra

1. Register an application in Microsoft Entra. Select the supported account types required by the deployment; personal Microsoft accounts must be included if users will open personal OneDrive accounts.
2. Add the exact callback as a **Single-page application (SPA)** redirect URI. A Web-only registration does not provide the token-endpoint CORS behavior required for this browser flow.
3. Configure delegated Microsoft Graph `Files.ReadWrite` permission. The app does not request application permissions or `offline_access`.
4. Enter the public application/client ID. The default tenant is `common`; `consumers`, `organizations`, or a specific tenant can be configured when appropriate.
5. Choose Connect. The adapter uses authorization code flow with PKCE S256.

See Microsoft's [authorization code flow and SPA redirect guidance](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-auth-code-flow). The current adapter targets the public Microsoft cloud (`login.microsoftonline.com` and `graph.microsoft.com`), not sovereign-cloud endpoints.

### Configuration and token lifetime

The Files panel accepts public client IDs. An embedding application may instead set this before host initialization:

```js
globalThis.pdfStudioStorageConfig = {
  'google-drive': { clientId: 'YOUR_GOOGLE_WEB_CLIENT_ID' },
  dropbox: { clientId: 'YOUR_DROPBOX_APP_KEY' },
  onedrive: { clientId: 'YOUR_ENTRA_APPLICATION_ID', tenant: 'common' },
};
```

`StorageManager.configure(id, config)` persists only public configuration. Secret/token/password fields are rejected. Access tokens, PKCE verifiers, state values, and upload URLs never enter localStorage, project files, UI snapshots, or application logs. Reloading the page requires reconnecting the cloud provider. There is no refresh-token persistence or hidden background synchronization.

PKCE popups are opened synchronously from the user action, before the asynchronous SHA-256 calculation. Callback acceptance requires the expected origin, popup source, unpredictable state, and an unexpired request. State is consumed before token exchange. Disconnect or cancellation invalidates the request, so a late token response cannot reconnect the provider. Tokens are considered expired slightly early to avoid starting work at their expiry boundary.

## Browser integration

The shipped controller uses `StorageManager`; `pdfStudioHost.storage` exposes the application integration facade. The manager itself can also be embedded in another UI:

```js
import { StorageManager } from './storage-providers/index.js';

const storage = new StorageManager({
  config: publicClientConfiguration,
  onChange: (state) => renderFilesPanel(state),
});
await storage.initialize();

// Call directly from a click handler. Do not await unrelated work first.
connectButton.onclick = () => storage.connect('dropbox');

await storage.selectProvider('workspace');
await storage.createFolder('Invoices');
await storage.refresh();
const state = storage.snapshot();
```

A snapshot contains providers and their capabilities, active provider, current folder, breadcrumbs, metadata items, selected ID, query, pagination state, progress, status, and any error message. Provider configuration mode is `oauth`, `workspace`, `directory`, or `picker`. No credential or signed transfer URL is included.

| Operation          | API                                                                                              |
| ------------------ | ------------------------------------------------------------------------------------------------ |
| Provider lifecycle | `initialize()`, `configure(id, config)`, `selectProvider(id)`, `connect(id?)`, `disconnect(id?)` |
| Navigation         | `refresh()`, `search(query)`, `openFolder(itemOrId)`, `up()`, `loadMore()`, `select(itemId)`     |
| Download           | `readSelected(options?)` or `read(id, options?)` → `{blob, item}`                                |
| Save destination   | `prepareWrite({name, mimeType?, signal?})` → chosen target or `null`                             |
| Upload             | `write(blob, options)` → updated provider-neutral item                                           |
| Management         | `createFolder(name)`, `rename(id, name)`, `move(id, parentId)`, `delete(id)`                     |
| Cancellation       | `cancel()` or the caller's `AbortSignal`                                                         |

A file item contains `id`, `providerId`, `name`, `kind`, `parentId`, `mimeType`, `size`, `modifiedTime`, and `revision`; `path` and `webUrl` are present only when meaningful. Dropbox's immutable item ID and current display path are separate values.

### Save as, normal save, and explicit replacement

For a new copy, use a new name and leave `existingId` unset. Name collisions fail by default. For a normal save to an opened location, retain its provider, item ID, actual filename, parent, and revision. Supply both `existingId` and `expectedRevision`. For an intentional replacement after a conflict, the UI uses an explicit Replace action with `conflictBehavior: 'replace'`.

```js
const saved = await storage.write(pdfBlob, {
  name: openedItem.name,
  existingId: openedItem.id,
  expectedRevision: openedItem.revision,
  mimeType: 'application/pdf',
  signal: abortController.signal,
  onProgress: ({ loaded, total, fraction }) => updateProgress(fraction),
});
// Retain saved.id, saved.name, saved.parentId, and saved.revision for the next save.
```

When using a system save picker, obtain its handle before expensive PDF generation consumes the click's transient activation:

```js
saveButton.onclick = async () => {
  const destination = await storage.prepareWrite({
    name: 'Report.pdf',
    mimeType: 'application/pdf',
  });
  const blob = await createPdfBlob();
  const saved = await storage.write(blob, {
    name: 'Report.pdf',
    mimeType: 'application/pdf',
    preparedId: destination?.id,
  });
  if (saved.delivery === 'download') showDownloaded();
};
```

The manager serializes its operations and reports typed `StorageError` failures. A conflict never silently becomes an overwrite. Progress reflects acknowledged upload chunks or streamed download bytes. Cancellation stops future chunks and settles stalled reads; OneDrive additionally receives a bounded best-effort session cancellation request. Cancellation cannot undo an upload that the provider already committed, so an interrupted final acknowledgement requires refreshing before retrying.

## Reusable Rust API

`pdf-studio-storage` defines provider IDs, object IDs, file/folder metadata, capabilities, list queries and continuation pages, write conditions, typed errors, transfer progress, cancellation, HTTP contracts, request planners, and asynchronous clients. Its default features do not depend on a network runtime. The optional `reqwest-transport` feature provides a native HTTPS transport with redirects disabled, bounded response size, streamed download progress, and request timeout.

```toml
[dependencies]
pdf-studio-storage = { path = "../PdfStudio/crates/pdf-studio-storage", features = ["reqwest-transport"] }
```

```rust
use pdf_studio_storage::{
    AccessToken, CancellationToken, Client, ListQuery,
    ProviderId, ReqwestTransport, Result,
};
use std::time::Duration;

async fn list_drive(access_token: String) -> Result<()> {
    let client = Client::new(
        ProviderId::GoogleDrive,
        ReqwestTransport::new(Duration::from_secs(45))?,
        AccessToken::new(access_token)?,
    )?;
    let cancel = CancellationToken::default();
    let mut query = ListQuery::root(ProviderId::GoogleDrive);
    loop {
        let page = client.list(&query, &cancel).await?;
        for item in page.items {
            println!("{}: {} bytes", item.name, item.size);
        }
        let Some(cursor) = page.cursor else { break };
        query.cursor = Some(cursor);
    }
    Ok(())
}
```

The caller supplies a valid OAuth token from its platform authorization flow and runs the native client on an async runtime compatible with reqwest. `HttpTransport` returns local futures, allowing a browser/Wasm host to implement it without a `Send` requirement. A native caller that needs background tasks can use a local task set or provide a Send-oriented wrapper. No UI or browser authentication is hidden inside the Rust crate.

`Client` implements `metadata`, `list`, `read`, `write`, `create_folder`, `rename`, `move_item`, and `delete`. `WriteCondition::Create` refuses replacement; `MatchRevision(revision)` requires an existing file; `Replace` makes unconditional replacement explicit. `CancellationToken::cancel()` wakes waiting operations and drops the in-flight transport future. Typed errors include conflict, permission, authorization expiry, not found, rate limit, quota, cancellation, network failure, invalid response, and upload offset mismatch.

For a custom networking stack, `Planner` produces `HttpRequest` values and decodes `HttpResponse` values. The client validates the provider's HTTPS host before adding an account token and strips any caller-provided Authorization header. OneDrive preauthenticated transfers are separately allowlisted and receive no account bearer token. Debug formatting redacts token values, signed URLs, and bodies.

### Upload sessions and retry behavior

`Planner::start_upload`, `upload_session`, `upload_chunk`, `apply_upload_response`, and `upload_status_request` expose the complete resumable request protocol. `Client` has corresponding executing methods. A session retains total size, acknowledged next offset, expiry when supplied, and a private endpoint. Session Debug output is redacted and the type is deliberately not serializable by default: upload URLs are temporary credentials.

The convenience `Client::write` chunks large files and follows acknowledged offsets. A native caller that needs recovery across transport failures should retain an `UploadSession`, query Drive/OneDrive status, and continue from its reported offset. Dropbox has no separate upload-status endpoint; its append/finish responses report an incorrect cursor offset. Do not blindly retry an ambiguous final commit. The browser adapters implement bounded transient recovery around these provider-specific mechanisms. Safe listing/metadata reads have bounded retries; new-file creation is not blindly replayed.

Both layers impose a 512 MiB per-transfer bound. Browser upload chunks are slices of the original Blob; download size is checked before and during streaming. The Rust convenience read/write API returns or accepts a complete byte buffer; its transport still bounds response accumulation. A host needing zero-copy multi-gigabyte transfer can reuse the planner/session contracts with its own streaming transport and policy rather than advertising that behavior through the current buffer API.

References: [Drive upload protocol](https://developers.google.com/workspace/drive/api/guides/manage-uploads), [Dropbox session start](https://docs.dropboxapi.com/dropbox-api/api-reference/user-endpoints/files/upload-session-start), [Dropbox session finish](https://docs.dropboxapi.com/dropbox-api/api-reference/user-endpoints/files/upload-session-finish), [Graph upload sessions](https://learn.microsoft.com/en-us/graph/api/driveitem-createuploadsession?view=graph-rest-1.0), and [Graph browser download guidance](https://learn.microsoft.com/en-us/graph/api/driveitem-get-content?view=graph-rest-1.0).

## Verification

```sh
node --test tests/storage-providers.test.mjs tests/storage-auth.test.mjs
cargo test -p pdf-studio-storage
cargo check -p pdf-studio-storage --all-features
cargo check -p pdf-studio-storage --target wasm32-unknown-unknown
```

The deterministic suites cover HTTP URLs and bodies, revision conflicts before writes, server conditional headers, resumable offsets and alignment, Unicode filenames, hostile paging/transfer URLs, account-token isolation, OAuth source/origin/state validation, late responses after disconnect, synchronous popup activation, stalled-stream cancellation, workspace transaction races and folder cycles, and redacted debug output. Tests use authored fixtures and mocked HTTP, popup, and IndexedDB implementations. They do not sign in to a personal account or claim a live end-to-end upload to all three providers. OAuth app registration, actual account consent, organizational policies, and service-specific behavior remain deployment validation steps.
