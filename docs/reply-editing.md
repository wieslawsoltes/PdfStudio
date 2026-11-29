# Reply editing and PDF preservation

## Implemented reply editing

The Comments drawer exposes a compact Edit action beside each existing reply. Editing opens a local author/text draft with Save and Cancel. Typing does not change the document or add undo entries. Save commits both fields together, and Cancel or Escape discards the draft. The editor focuses the reply text when opened and returns focus to Edit when closed. Delete uses the existing undoable thread-deletion action, including nested replies.

Saved drafts carry the author, contents and modification timestamp observed when editing began. A stale save is rejected instead of overwriting a reply changed elsewhere. A rejected draft remains available; canceling reloads the current reply on the next edit. Replies and review status remain editable when the root annotation's geometry/body is locked, matching existing posting and deletion semantics.

### Reusable Rust API

`pdf_studio_document::review::ReplyPatch` accepts optional `author` and `contents` strings. It rejects protected properties, explicit null text, blank replacement contents, oversized text and unsupported control characters. Omitted properties remain unchanged.

```rust
use pdf_studio_document::review::{ReplyPatch, ReviewCommand, ReviewId, ReviewTimestamp};

let command = ReviewCommand::UpdateReply {
    id: ReviewId::new("root")?,
    reply_id: ReviewId::new("reply")?,
    patch: ReplyPatch {
        author: None,
        contents: Some("Updated review response".into()),
    },
};
let at = ReviewTimestamp::new("2026-11-29T10:00:00Z")?;
// layer.apply(command, at)?; // Atomic edit, or use ReviewEditor for undo/redo.
```

`ReviewReply::patched` and `ReviewAnnotation::with_updated_reply` provide immutable lower-level operations. Identity, original creation time, parent relationships and source provenance survive. `ReviewReply.source_annotation_id` retains the native PDF reference, and its flattened `extensions` map roundtrips opaque provider fields. Standard fields cannot be shadowed by extension keys. Only the changed reply and its root receive a new modification timestamp. No-op patches leave timestamps and history unchanged.

The serialized command is:

```json
{
  "type": "update-reply",
  "id": "root",
  "replyId": "reply",
  "patch": { "contents": "Updated review response" }
}
```

### Browser and host API

`updateReply` is exported from `web/lib/annotations.js` and `web/lib/annotation-model.js`:

```js
const next = updateReply(annotation, replyId, {
  author: 'Reviewer',
  contents: 'Updated review response',
}, {
  now: '2026-11-29T10:00:00.000Z',
  expected: {
    contents: originalReply.contents,
    modifiedAt: originalReply.modifiedAt,
  },
});
```

`now` defaults to the current ISO timestamp. The optional `expected` guard accepts author, contents and modification timestamp. Updates preserve unknown source fields through structured cloning. Missing replies and failed validation throw before changing the source object.

The existing command router forwards this action to annotation history:

```json
{
  "type": "annotation-reply-update",
  "id": "root",
  "replyId": "reply",
  "patch": { "contents": "Updated review response" },
  "expected": { "contents": "Original response" },
  "coalesce": false
}
```

Native Save uses `coalesce: false`, producing one complete undo entry per save. Continuous external editors may opt into the existing 700 ms coalescing window with `coalesce: true`; its scope includes document, page, root and reply IDs, preventing edits to distinct replies from merging. Reply metadata edits publish the comments state and save recovery data without rerendering the document image.

Native PDF reconciliation retains unchanged reply dictionaries exactly. Editing reply text retains its original appearance, rectangle, popup relationships, native object reference and private dictionary keys. Unicode contents are stored as PDF text strings independently of the preserved appearance.

## Focused validation

- Rust: `cargo test --locked -p pdf-studio-document --test review --test review_replies` exercises immutable updates, source-provenance roundtrips, protected-field rejection, invalid input, missing targets, atomic batches, locked-thread semantics and undo/redo.
- Browser model/commands: `node --test tests/reply-editing.test.mjs tests/annotations.test.mjs` exercises validation, optimistic guards, existing command routing, no-op history, scoped coalescing and unchanged posting/deletion behavior.
- PDF roundtrips: `node --test tests/pdf-review-roundtrip.test.mjs` verifies source reply appearances and identities across saves, including Unicode edits through `updateReply`.

The integrated application passes `cargo check --target wasm32-unknown-emscripten -p pdf-studio`, including the native `ReplyCard` component. Interactive drawer and device checks remain separate from these type and model tests.

## Catalog preservation and extraction boundaries

Full-source browser saves now preserve each physical page's label when reordering pages. `web/lib/pdf-page-labels.js` validates the source number tree, maps the original label dictionary and effective sequence start to each destination page, and writes a new tree before changing the page order. Numbering styles, raw prefix encodings, custom label keys and root extensions survive. Missing labels remain missing; sparse leading labels remain blank. Validation rejects malformed/cyclic trees and unsafe resource growth before changing the catalog. Eight independent fixtures cover this behavior in `tests/pdf-page-labels.test.mjs`.

Selected-page, extracted, duplicated and mixed-source PDF saves now use the native assembly path when original sizing, zero margins, and native content preservation are selected. The Rust editor reconciles surviving fields/widgets, default resources and appearances, calculation order, destinations, outlines, labels and attachments. The browser remaps imported annotation/reply references and baselines onto each output page before reconciling pending reviews, so duplicates can keep independent edits. See [original-document saves](editing-workspace.md#original-document-saves) for the exact conditions and remaining XFA/tagged-content boundaries.

Complete single-source page permutations still use the browser page-label implementation. Native subset and assembly operations use the Rust label-tree reconciliation; the blank-page insertion API retains its explicit label-reset notice.
