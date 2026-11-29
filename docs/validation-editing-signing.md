# Existing PDF, signing, and appearance validation

This gate extends the scanning, review, project recovery, and adaptive-layout acceptance workflow. The existing cases remain in `tests/browser-smoke.mjs`; the new phase uses a separate generated PDF fixture after those cases finish.

## Compiled engine checks

`tests/editor-wasm.test.mjs` imports the generated web bindings and the actual processing Wasm binary. It verifies:

- Byte-for-byte unchanged saves, including after a font is registered.
- Existing text replacement, Unicode AcroForm values, checkbox values, native review appearance streams, and document metadata in one transaction.
- Preservation of an unknown catalog extension and the attachment name tree.
- Independent text extraction with PDF.js and independent form parsing with PDF-lib after saving and reopening.
- Complete rollback after a later command fails, rejection of a stale expected text value, and rejection of malformed/unknown JSON commands.
- Page-local replacement of a JPEG resource shared by two pages, with the other page's original image bytes preserved.
- Worker request/result binary transfers and bounded signing-reservation cleanup after cancellation and failed completion.

The signature integration test generates an ephemeral RSA certificate and key in a temporary test directory, creates detached CMS with OpenSSL, completes a PDF signing reservation, and verifies the CMS independently with OpenSSL. It compares the original input prefix, the PDF `ByteRange`, and the SHA-256 digest of the exact signed ranges. It also confirms that the original text field remains interactive and that the editing engine refuses an ordinary mutation of the signed file.

This is a cryptographic integrity check using a test certificate. It does not assert real-world certificate trust, revocation status, a timestamp, signer identity, or a particular legal signature classification. The temporary key and certificate are deleted with the test directory.

Core CI explicitly skips compiled checks when the artifact has not yet been built. Browser CI requires them:

```sh
PDF_STUDIO_REQUIRE_WASM=1 node --test tests/editor-wasm.test.mjs
```

The CMS integration test requires the `openssl` command, available on the Ubuntu CI image. It performs no network requests.

`tests/pdf-editing-workspace.test.mjs` separately exercises the app's source-revision reconciliation with real imported PDFs. It rejects a native annotation edit before processing when its target has pending review changes, preserves unsaved threads on another page sharing that source, restores the complete prior revision through history, and applies geometry guards only to affected pages. Metadata and annotation changes retain OCR layers and transcripts; cropping invalidates only the changed page's OCR coordinates. Editing advisories survive a later inspection. Only the worker response is supplied by the fixture; PDF import, rendering, source assets, and review reconciliation use the application implementation.

## Rendered application acceptance

The isolated Chromium harness opens a generated PDF through the actual file chooser and uses native FerroUI controls to:

1. Inspect existing text and an interactive form field.
2. Replace a text segment and apply a field value.
3. Undo and redo the form edit, inspecting the corresponding source revision each time.
4. Place a note with pointer input and enter review text.
5. Download the PDF, inspect its dimensions, form value, native note, unknown catalog data, attachment tree, and text with independent readers.
6. Open that saved PDF again and inspect its editable content.
7. Select Light, Dark, and System appearance through the native picker, change the emulated system preference, compare actual canvas background pixels, and reload to verify persistence and document recovery.
8. Visit Edit PDF, Forms, and E-sign in 320×568, 844×390, and 1280×900 viewports, verify 44-pixel controls and panel containment, and capture the actual rendered layouts.

The new panel checks supplement the existing eight-viewport scan/review/navigation matrix. They append to `tmp/responsive-layout.json` and produce `tmp/native-*-editor.png` screenshots, which are included in the browser-verification artifact and the published screenshot set.

E-sign acceptance checks the unconfigured account UI and asserts that no DocuSign request occurs. Authenticated account workflows are covered by deterministic protocol tests in `tests/docusign.test.mjs` and the signing-workspace tests; live account entitlements, registered CORS origins, and delivery require account-specific verification.

The browser workflow runs in the existing GitHub Actions harness with its own Chromium profile and download directory. It does not interact with the user's browser profile or its documents. Successful execution should be reported from the exact published workflow run; adding these tests alone is not evidence that a rendered build passed.
