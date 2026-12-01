# Projects, storage locations, and sign-in

Pdf Studio provides a managed project library and a provider-neutral file browser. **Files → My projects** manages editable work saved on this device; **Files → Locations** browses browser files, device folders, and connected services. Home shows recent managed projects independently of the current location or Files filter.

The browser implements persistence through `AssetStore`, `ProjectDatabase`, and `WorkspaceProvider`. `StorageManager` coordinates location browsing and transfers. Native applications can reuse `crates/pdf-studio-storage` for provider clients and catalog contracts without FerroUI or browser globals. Cloud web sign-in requires registered public application IDs for the deployment's origin. No provider registration credentials or personal access tokens are supplied with this repository.

## Managed editable projects

`AssetStore` opens version 3 of the existing `pdf-studio-v1` IndexedDB database. Its `assets` store holds immutable original image/PDF Blobs or flat revision descriptors; `assetFragments` holds raw revision pieces, including complete working revisions restored from portable archives. `documents` holds individual editable document snapshots; `projectMetadata` contains indexed catalog summaries. The recovery record points to a project ID instead of containing the only saved document. Existing version-2 Blobs and projects remain readable. A valid version-1 recovery document migrates atomically into the catalog, with its previous record preserved as `legacy-current-v1`. An invalid legacy record is retained and reported rather than deleted.

`putRevision(baseId, suffix, {id, baseSize, prefixLength = baseSize})` checks its immutable predecessor and atomically stores the new fragments and descriptor. Descriptors point directly to raw Blobs and contain at most 128 pieces; balanced tail compaction bounds metadata without repeatedly copying a large original. `get(id)` still returns a complete immutable Blob, composed lazily. Quota failures pin the complete revision and its descendants in memory as unsaved. Shared source pieces remain available to other projects, open tabs, and undo history.

Portable project archives include an optional `asset-revisions.json` sidecar with the exact shape `{version: 1, appended: [assetId, ...]}`. The importer validates its keys, version, unique asset IDs, and document references before writing any asset. Old archives remain valid. The marker is a compaction hint; it grants no signature or encryption permissions. Native inspection preserves signed/protected originals even if an untrusted archive requests compaction. Raw imports are isolated by asset identity, so reusing a Blob object cannot transfer a revision marker accidentally.

Catalog queries read metadata without loading document snapshots or original bytes. Recent, All, Favorites, and Trash have dedicated indexes. Each summary exposes `id`, `title`, `pageCount`, `createdAt`, `modifiedAt`, `openedAt`, `favorite`, and `trashedAt`. Recent ordering uses the later of modification and opening time. The application loads 100 matching projects per page with **Show more projects**, and separately queries four recent projects for Home. `listProjectPage({view, query, cursor, pageSize})` returns `{items, cursor}` using a scoped keyset cursor; the lower-level APIs accept page sizes from 1 to 500.

Creating a managed project explicitly saves an empty editable document. The untouched initial empty document is not added to the catalog. Imports, annotations, forms, and other edits save through a serialized queue: the coordinator captures a document snapshot before yielding, flushes pending edits before a switch, and skips unchanged confirmed snapshots only when no older write can still replace them. Undo during a pending autosave is written after that save before switching. Each write reports its own failure, while the ordering barrier settles so a failed copy cannot permanently block subsequent create/open operations. Background visibility flushes cannot move recovery back to the old document during a create/open operation. A failed durable save keeps the active work in memory and reports that a portable project backup is needed. A later catalog-refresh failure does not undo or misreport an already committed save.

The host-level `ProjectLibrary` in `web/lib/project-library.js` manages these workflows; `ProjectDatabase` in `web/lib/project-database.js` owns the IndexedDB catalog operations. `AssetStore` delegates catalog methods and retains archive packing/unpacking and immutable asset storage:

Document content writes compare the revision learned when that database instance opened or saved the project. Another tab's content change causes a typed conflict; listing the catalog cannot authorize stale content. Favorites and opening timestamps do not conflict with content edits, while rename, Trash, and restore invalidate older content revisions. **Save current copy** (`project-save-copy`) preserves unsaved in-memory edits under a fresh project ID without replacing either existing version. **Export project** remains available for a portable backup, including when browser storage is full.

```js
import { AssetStore } from './lib/storage.js';
import { newDocument } from './lib/model.js';

const assets = await new AssetStore().open();
if (!assets.db) throw assets.error;
const document = newDocument();
document.title = 'Invoices';
await assets.save(document);
const projects = await assets.listProjects({ view: 'recent', query: '', limit: 100 });
const reopened = await assets.openProject(projects[0].id);
await assets.favoriteProject(reopened.id, true);
const copy = await assets.duplicateProject(reopened.id, 'Invoices working copy');
```

| Purpose                 | AssetStore API                                                | ProjectDatabase API                          |
| ----------------------- | ------------------------------------------------------------- | -------------------------------------------- |
| Save and recover        | `save(document)`, `restore()`                                 | `save(document)`, `restoreCurrent()`         |
| Browse and open         | `listProjects({view, query, limit})`, `openProject(id)`       | `list(options)`, `open(id)`                  |
| Rename and duplicate    | `renameProject(id, title)`, `duplicateProject(id, title?)`    | `rename(id, title)`, `duplicate(id, title?)` |
| Favorites               | `favoriteProject(id, boolean)`                                | `favorite(id, boolean)`                      |
| Trash lifecycle         | `trashProject(id)`, `restoreProject(id)`, `deleteProject(id)` | `trash(id)`, `restore(id)`, `delete(id)`     |
| Capacity and durability | `storageInfo()`, `requestPersistence()`                       | `summary()` supplies active/trash counts     |
| Portable archive        | `pack(document)`, `unpack(blob)`                              | Managed by AssetStore                        |

Duplicates receive a new project identity and share immutable originals. Opening checks that referenced originals exist before changing recovery. Importing a `.pdfstudio` archive assigns fresh project and asset identities, preserving existing managed work. The `project-import` UI command stages PDFs/images for a new project; ordinary `import` adds pages to the active document. When every input fails, the current project and catalog remain intact. Usable imported content is prepared before a guarded flush/save/activate sequence changes the current project. `.xfdf` comments retain their document-specific import behavior. Opening a PDF/image through Locations always opens a separate document. A remote overwrite binding is attached only after successful opening under a new document identity.

When IndexedDB is unavailable, New project, file import and portable project opening use a temporary document with originals retained in memory. The previous document remains reachable through Undo, and the UI explicitly requests a project-file save. Managed catalog operations remain unavailable. This fallback does not bypass a storage-version change: blocked upgrades, a closed versionchanged connection, and a newer database schema require the displayed close-other-tabs/reload action. Project availability reflects the live connection instead of a startup-only flag.

Password-protected PDF imports retain their original New/Open or Add destination while waiting for a password. Fully locked New/Open batches create one project when the first file unlocks; the remaining files join that project. Mixed batches bind their locked files to the destination that received the usable pages. Wrong passwords and failed saves retain the pending file for retry. Unlock creates an editable, unencrypted copy and does not attach an overwrite binding to the protected source. Guided/workflow completion waits for the batch, while ordinary controls remain usable. Cancelling removes the remaining locked files; a content import already in progress settles before its receipt reports the actual retained result.

Project activation invalidates old preview/OCR generations immediately and queues PDF cache cleanup before future processor requests. Slow or failed resource disposal cannot prevent activating a valid project. Archive validation checks the original source without requiring optional scan adjustments to run successfully. A preview failure is reported separately after the project opens.

Trash is scoped to the selected catalog. Trashing the active managed project clears its recovery pointer and opens an untouched empty editor; restoring keeps the original project ID. Permanent managed-project deletion requires Trash first and removes its snapshot and catalog entry. It deliberately retains original Blobs, which may be shared by another project or live history, so deleting a managed project does not promise to reclaim all source bytes. Browser workspace file Trash is separate and its explicit permanent deletion removes that file/folder subtree and its transfer Blobs. Neither local Trash operation deletes cloud copies.

### Browser capacity and persistence

`storageInfo()` reports origin-wide `usage`, `quota`, `persisted`, and `canPersist` when the browser supplies them, plus catalog counts. Unknown estimates remain `null`. The native UI receives origin-wide estimates rather than a fabricated per-project byte count. `requestPersistence()` calls the browser's storage-persistence API from the user gesture; the browser can grant or decline it. An unavailable or busy project library cannot trigger a request.

Projects work without an account and remain local to this browser profile and origin. Persistence permission reduces automatic eviction risk; it is not cloud synchronization or a backup and does not prevent explicit site-data removal. Private browsing and browser policies can limit storage. Quota failures retain unsaved originals in memory instead of pretending they were committed. Use `.pdfstudio` exports for portable backups. The host attempts a best-effort flush on backgrounding; it does not claim that asynchronous work can always finish during process termination.

## Locations and capability boundaries

| Location                | Browse and search                                                | Read and write                                                  | Folder operations                                        | Conditional content writes                                                            | Resumable upload                               |
| ----------------------- | ---------------------------------------------------------------- | --------------------------------------------------------------- | -------------------------------------------------------- | ------------------------------------------------------------------------------------- | ---------------------------------------------- |
| Browser workspace       | IndexedDB folders plus Recent/Favorites/Projects/Documents/Trash | Original Blob bytes                                             | Create, rename, move, restorable Trash, permanent delete | Atomic revision check in the same IndexedDB transaction                               | Not needed                                     |
| Device folder           | User-selected directory                                          | File System Access handles                                      | Create and delete; portable rename/move unavailable      | Best-effort `lastModified:size` check                                                 | Chunked local writer, not a remote session     |
| Google Drive            | Authorized Drive folder hierarchy                                | Original bytes; supported Google-native documents export as PDF | Create, rename, move, trash                              | Version preflight and ETag when exposed; **not an atomic compare-and-swap guarantee** | 8 MiB chunks, acknowledged byte ranges         |
| Dropbox                 | App-authorized folder hierarchy                                  | Original bytes                                                  | Create, rename, move, delete                             | Content commit uses the expected `rev`                                                | 8 MiB chunks, cursor/offset recovery           |
| OneDrive                | Signed-in user's default drive                                   | Original bytes                                                  | Create, rename, move, recycle                            | Graph `If-Match` on supported requests, including upload-session creation             | 320 KiB-aligned chunks, server-reported ranges |
| System Files (`icloud`) | Items explicitly chosen through the operating system             | File picker and save picker where supported; download fallback  | No remote folder management                              | Best-effort chosen-file revision check                                                | No cloud session                               |

The `conditionalWrite` flag advertises a provider-side revision condition, not a distributed lock. Dropbox binds the revision to its content commit. Microsoft documents `If-Match` for session creation; the adapter does not claim that it locks a file against other writers for the entire transfer. Google Drive's version comparison is useful for detecting a stale opened file but cannot remove the race between a check and an update. Device metadata checks have a similar limitation. Folder rename/move operations can have weaker conditions than content writes, especially on Dropbox.

Drive uses the full `https://www.googleapis.com/auth/drive` scope so the Files panel can browse existing files. It does **not** pretend that `drive.file` exposes every existing file. This is a restricted scope and must be declared in the application's consent configuration. A future narrower `drive.file` mode would also need Google Picker integration to grant access to selected existing files. [Google's scope reference](https://developers.google.com/workspace/drive/api/guides/api-specific-auth) distinguishes these permissions and their verification requirements.

The current cloud browser opens the ordinary Drive root, Dropbox app-authorized root, and OneDrive default drive. It does not enumerate Google shared-drive libraries, Microsoft SharePoint sites or every drive in a tenant, Dropbox team namespaces, sharing permissions, or version histories. Such APIs can be added behind the same contracts without treating an item ID as a filesystem path.

### Device folders and System Files

Apple documents app-owned iCloud document containers, CloudKit containers, and user-authorized document pickers. CloudKit is not a general REST interface to the user's iCloud Drive. Pdf Studio therefore uses the operating system's Files/document picker; iCloud Drive and other installed providers appear when that OS/browser exposes them. The app never invents an iCloud listing, account-login, or upload API.

On browsers with `showOpenFilePicker` and `showSaveFilePicker`, a chosen handle can be read and written directly. Otherwise, opening uses a normal file input and saving uses a browser download. In Safari/iOS the user chooses the available Files destination through the operating system/browser. A completed download is reported as `delivery: 'download'`, and is not retained as an overwriteable cloud location. The provider keeps the stable ID `icloud`; its visible label is **System Files**. Account selection and sign-in for installed providers belong to the OS picker.

Device folders use a separate `pdf-studio-device-handles-v1` IndexedDB store to remember a user-selected directory handle. `LocalDirectoryProvider.initialize()` queries existing `readwrite` permission without prompting. Granted access restores the connection; an expired or denied grant exposes the remembered folder and **Allow folder access**. That action calls `requestPermission()` directly within the click. **Change folder** opens another picker; **Forget folder** clears the connection immediately and asynchronously deletes the bookmark. A late handle write cannot restore a forgotten connection. Unsupported browsers offer System Files instead; failed bookmark persistence still permits current-session use.

The local provider accepts `{windowImpl, indexedDBImpl, handleStore?}` and exposes `available`, `permission`, `rememberedName`, and `connected`. Await `initialize()` at startup and `disconnect()` when forgetting; call `connect({signal, chooseNew:true})` directly from a gesture to choose a replacement. The browser retains authority over filesystem permissions. See Chrome's [File System Access guide](https://developer.chrome.com/docs/capabilities/web-apis/file-system-access) and [persistent-permission behavior](https://developer.chrome.com/blog/persistent-permissions-for-the-file-system-access-api).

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

Use the actual deployment URL for a fork or custom domain. Redirect paths and trailing slashes must match the provider registration exactly. The build copies `web/lib/storage-providers/oauth-callback.html` to the distribution root. The callback has no dependency on the application bundle; it removes the authorization code from browser history, returns the result to the originating request through an origin-validated window message or state-specific same-origin BroadcastChannel, and closes after acknowledgment. This handoff supports browsers that sever the popup opener; the application document stays open.

### Google Drive

1. Create or select a Google Cloud project and enable the Google Drive API.
2. Configure the OAuth consent screen and the full Drive scope. Add your test users while the application is in testing. For a public release, follow Google's restricted-scope verification requirements for the actual application and data handling.
3. Create an OAuth client of type **Web application**. Add `https://wieslawsoltes.github.io` as an authorized JavaScript origin, or your own deployment origin. Origins contain no `/PdfStudio/` path.
4. Configure the deployment's public client ID as described below, or use the advanced Application settings override. Do not enter or distribute a client secret.
5. Choose **Sign in with Google** and grant Drive access in Google's account/consent window.

The adapter uses the [Google Identity Services token model](https://developers.google.com/identity/oauth2/web/guides/use-token-model), which is designed for browser-side API calls. The GIS script is prepared before the click that requests a token. Loading, failure, and retry states are exposed to the UI; SDK load/initialization failures release their pending state so Retry can prepare a new attempt. The app does not start a popup after losing the browser's user activation. First connection requests account selection; reconnection within the same broker can reuse an existing grant with `prompt: ''`. **Switch account** explicitly requests `select_account`, as defined in the [Google authorization JavaScript API](https://developers.google.com/identity/oauth2/web/reference/js-reference). If a deployment uses a content security policy, it must allow the official GIS script and Google API connections according to Google's integration guidance.

### Dropbox

1. Register a scoped app in the Dropbox App Console. Choose **Full Dropbox** for the general file-browser behavior. An **App folder** registration is also usable, but its listing is limited to that app's folder.
2. Enable `files.metadata.read`, `files.metadata.write`, `files.content.read`, and `files.content.write`.
3. Register the exact callback URL above.
4. Enter the app key as the public client ID in Pdf Studio. No app secret is used in the browser.
5. Choose **Sign in with Dropbox**. The adapter uses authorization code flow with PKCE S256 and requests online access only. **Reconnect** preserves normal Dropbox web-session behavior; the app does not force a Dropbox website logout.

See [Dropbox authorization guidance](https://docs.dropboxapi.com/dropbox-api/docs/get-started/authorization) and the [upload API's public-client and header requirements](https://docs.dropboxapi.com/dropbox-api/api-reference/user-endpoints/files/upload). Dropbox's special JSON request header is escaped to ASCII, including surrogate pairs, so Unicode filenames remain valid HTTP headers.

### OneDrive / Microsoft Entra

1. Register an application in Microsoft Entra. Select the supported account types required by the deployment; personal Microsoft accounts must be included if users will open personal OneDrive accounts.
2. Add the exact callback as a **Single-page application (SPA)** redirect URI. A Web-only registration does not provide the token-endpoint CORS behavior required for this browser flow.
3. Configure delegated Microsoft Graph `Files.ReadWrite` permission. The app does not request application permissions or `offline_access`.
4. Enter the public application/client ID. The default tenant is `common`; `consumers`, `organizations`, or a specific tenant can be configured when appropriate.
5. Choose **Sign in with Microsoft**. The adapter uses authorization code flow with PKCE S256. **Switch account** sends `prompt=select_account` so Microsoft offers its account chooser.

See Microsoft's [authorization code flow and SPA redirect guidance](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-auth-code-flow). The current adapter targets the public Microsoft cloud (`login.microsoftonline.com` and `graph.microsoft.com`), not sovereign-cloud endpoints.

### Deployment configuration and advanced overrides

`scripts/build-host.mjs` generates `storage-config.json` in the distribution root with a versioned public schema. The Pages workflow passes these **repository variables** to the build:

| Repository/build variable       | Registration setting                   |
| ------------------------------- | -------------------------------------- |
| `PDF_STUDIO_GOOGLE_CLIENT_ID`   | Google Web application client ID       |
| `PDF_STUDIO_DROPBOX_CLIENT_ID`  | Dropbox app key                        |
| `PDF_STUDIO_ONEDRIVE_CLIENT_ID` | Microsoft Entra application/client ID  |
| `PDF_STUDIO_ONEDRIVE_TENANT`    | Microsoft tenant; defaults to `common` |

```json
{
  "version": 1,
  "providers": {
    "google-drive": { "clientId": "YOUR_GOOGLE_WEB_CLIENT_ID" },
    "dropbox": { "clientId": "YOUR_DROPBOX_APP_KEY" },
    "onedrive": { "clientId": "YOUR_ENTRA_APPLICATION_ID", "tenant": "common" }
  }
}
```

Unset IDs omit their provider configuration. They do not become fabricated registrations or credentials. Configured deployments let users choose the provider sign-in button directly; Application settings remains an advanced app-owner override. When registration is unavailable, the UI explains it and offers System Files.

`loadStorageConfiguration()` loads the same-origin file before controller construction, with a three-second timeout, version check, and a 16,384-character validation limit. Missing, offline, or invalid optional deployment configuration leaves local Projects/Files available. An embedding host can supply public registrations before `setupHost()`:

```js
globalThis.pdfStudioStorageConfig = {
  'google-drive': { clientId: 'YOUR_GOOGLE_WEB_CLIENT_ID' },
  onedrive: { clientId: 'YOUR_ENTRA_APPLICATION_ID', tenant: 'consumers' },
};
```

This host configuration overrides corresponding deployed providers. `StorageManager.configure(id, config)` persists the user's advanced public override locally; an empty client ID resets it to deployment configuration. Tenant and callback overrides remain meaningful even when the client ID matches the deployment. `configuredByDeployment` compares the complete effective configuration. Only public `clientId`, `tenant`, and optional `redirectUri` belong in configuration; secrets, access tokens, and passwords are rejected. Callback URLs still require the app's origin, HTTPS (except supported localhost development), and no query/fragment.

### Authentication lifetime and cancellation

`OAuthBroker.status(id)` returns `{state, ready, error}`; state is `ready`, `loading`, `connecting`, `connected`, `error`, or `unavailable`. Access tokens, PKCE verifiers, state values, and signed upload URLs never enter localStorage, IndexedDB, project files, UI snapshots, or application logs. Cloud sessions require reconnection after reload; no refresh-token persistence or hidden synchronization is implemented. Expiration is observed slightly early and updates the visible connection state.

PKCE popups open synchronously before the asynchronous SHA-256 calculation. Window messages require the expected origin, popup source, unpredictable state, and an unexpired request. The alternate BroadcastChannel is same-origin and named with that request's high-entropy state. Both paths consume the state before token exchange, preventing replay. The callback removes authorization codes from URL history. Cancellation or disconnect closes handoff resources and aborts an in-flight exchange; late results cannot reconnect the provider.

COOP can make a live sign-in tab's WindowProxy appear closed. When the channel fallback is available, explicit Cancel and the five-minute request timeout handle cancellation instead of trusting `popup.closed`. Blocked-popup errors offer retry or System Files. No full-tab redirect flow is implemented, so sign-in does not navigate away from the active editing session.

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

A snapshot contains providers and their capabilities, active provider, current folder, breadcrumbs, metadata items, selected ID, query, `view`, pagination state, progress, status, and any error message. Providers additionally expose `available`, `permission`, `rememberedName`, `authStatus`, and `configuredByDeployment`. Provider configuration mode is `oauth`, `workspace`, `directory`, or `picker`. No credential or signed transfer URL is included.

| Operation          | API                                                                                                                                                   |
| ------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------- |
| Provider lifecycle | `initialize()`, `configure(id, config)`, `selectProvider(id)`, `connect(id?, {chooseNew?, prompt?})`, `disconnect(id?)`, `prepareAuthentication(id?)` |
| Navigation         | `setView(view)`, `refresh()`, `search(query)`, `openFolder(itemOrId)`, `up()`, `loadMore()`, `select(itemId)`                                         |
| Download           | `readSelected(options?)` or `read(id, options?)` → `{blob, item}`                                                                                     |
| Save destination   | `prepareWrite({name, mimeType?, signal?})` → chosen target or `null`                                                                                  |
| Upload             | `write(blob, options)` → updated provider-neutral item                                                                                                |
| Management         | `createFolder(name)`, `rename(id, name)`, `move(id, parentId)`, `delete(id)`                                                                          |
| Local catalog      | `favorite(id, boolean)`, `trash(id)`, `restore(id)`, `purge(id)`, `requestPersistence()`                                                              |
| Cancellation       | `cancel()` or the caller's `AbortSignal`                                                                                                              |

A file item contains `id`, `providerId`, `name`, `kind`, `parentId`, `mimeType`, `size`, `modifiedTime`, and `revision`; `path` and `webUrl` are present only when meaningful. Dropbox's immutable item ID and current display path are separate values. Browser file metadata also supplies `favorite`, `createdTime`, `openedTime`, optional `trashedAt`, and `documentKind` (`folder`, `project`, `pdf`, `image`, or `file`).

Browser workspace views are `folder`, `recent`, `favorites`, `projects`, `documents`, and `trash`; the projects view here lists portable `.pdfstudio` files, separately from managed My projects. Catalog views span folders and retain each item's real parent. Opening a catalog folder reconstructs its ancestor breadcrumbs. Folder creation requires Folder view. `trash()` preserves a subtree for restore; `purge()` requires Trash and permanently removes its file data. Low-level `delete()` remains the provider-neutral permanent-delete operation for compatibility. Use the visible Trash flow for recoverable browser file deletion.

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

`pdf-studio-storage` exports `ProjectSummary`, `ProjectLibrarySnapshot`, and `ProjectView` as reusable camelCase Serde contracts; the native UI reuses these definitions. `ProjectView::includes()` supplies active/favorite/trash membership. These are host-neutral catalog projections, not a native SQLite/IndexedDB implementation: the shipped browser database adapter is JavaScript. Native hosts can populate the same contracts from their own persistence service.

The crate also defines provider IDs, object IDs, file/folder metadata, capabilities, list queries and continuation pages, write conditions, typed errors, transfer progress, cancellation, HTTP contracts, request planners, and asynchronous clients. Its default features do not depend on a network runtime. The optional `reqwest-transport` feature provides a native HTTPS transport with redirects disabled, bounded response size, streamed download progress, and request timeout.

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
node --test tests/storage*.test.mjs tests/project-library*.test.mjs
cargo test -p pdf-studio-storage
cargo check -p pdf-studio-storage --all-features
cargo check -p pdf-studio-storage --target wasm32-unknown-unknown
```

The deterministic suites cover HTTP URLs and bodies, revision conflicts before writes, server conditional headers, resumable offsets and alignment, Unicode filenames, hostile paging/transfer URLs, account-token isolation, OAuth source/origin/state validation, late responses after disconnect, synchronous popup activation, stalled-stream cancellation, workspace transaction races and folder cycles, redacted debug output, project migration and identity isolation, serialized autosave/switching, indexed catalog membership, Trash restoration, public deployment overrides, remembered-folder permissions, Google SDK retry, and COOP-safe callback handoff. Tests use authored fixtures and mocked HTTP, popup, and IndexedDB implementations. They do not sign in to a personal account or claim a live end-to-end upload to all three providers. OAuth app registration, actual account consent, organizational policies, and service-specific behavior remain deployment validation steps.
