# Native layer and logical-structure authoring

The reusable `pdf-studio-pdf` crate now exposes layer and tagged-PDF editing
through typed commands. The native FerroUI Layers and Accessibility panels use
the same commands and the app's existing save, undo and redo transaction path.
These features operate on PDF objects and content streams; they do not rasterize
pages.

## Layers

`PdfEditor::layers()` inventories OCG identities, names, visibility, locking,
usage defaults, radio groups, hierarchical panel order and saved configurations.
`LayerCommand` supports creating and renaming groups, changing visibility and
locking, editing screen/print/export defaults, arranging hierarchy, saving,
activating and deleting presentations, assigning pages, and deleting unused
groups. Deleting a used OCG is rejected because its references can occur in
resources, annotations, XObjects and OCMD expressions.

An explicit visibility change respects locked radio-group members, records
deterministic state and removes the changed groups from that presentation's
automatic View scope. This prevents a saved user choice from being silently
overridden when the file is reopened. Usage defaults can be re-applied explicitly.
The default configuration is written with `BaseState /ON` and explicit `/OFF`
entries, as required by ISO 32000-1.

The engine evaluates OCGs and OCMDs, including `AnyOn`, `AllOn`, `AnyOff`,
`AllOff`, and nested `And`, `Or` and `Not` visibility expressions. `VE` takes
precedence over the membership policy. Empty membership lists have no visibility
effect. All branches are validated rather than letting short-circuit evaluation
hide invalid graphs.

`LayerVisibility<'a>` borrows the document for one inspection pass, constructs
the state map once, and caches indirect membership results. It preserves graphics
and text-state interpretation inside hidden content. Hiding optional content does
not imply that its state-changing operators can be discarded.

The evaluator applies deterministic automatic View applications based on the
View, Print and Export usage categories. Applications requiring external zoom,
language or user context are preserved and reported in `warnings`; saved states
are used until a caller supplies that environment through a richer viewer policy.
The current native inspector does not invent that context. Missing `AS/OCGs`
means an empty scope, not all groups.

Page and clipboard transfers now preserve alternate configurations. Each imported
presentation combines its source groups with the destination's default state;
existing destination presentations retain the source default. Group IDs, usage
application scopes, nested order, radio constraints and locks are remapped to
the transferred subset. An alternate `Unchanged` state is resolved against its
source default. A default `Unchanged` state that cannot be resolved, an uncatalogued
group, or incompatible document-wide configuration intents remains an explicit
failure. No viewer-specific prior state is guessed.

Example command:

```json
{
  "type": "layers",
  "command": {
    "type": "set_visibility",
    "id": "23:0",
    "visible": false,
    "configuration": "default"
  }
}
```

Page assignment adds one page-wide membership wrapper and keeps original nested
memberships. Reassigning a wrapper created by this API changes its page-local
resource instead of accumulating wrappers. Source page and stream limits apply.
Object selection assignment uses the native occurrence editor and likewise adds
membership without removing inherited conditions.

## Tagged PDF

`PdfEditor::accessibility()` inventories logical structure, parent-child order,
roles, page associations, alternative text, ActualText, titles, language overrides,
MCID content references and OBJR object references. It reports parent-link errors,
reverse-association errors, missing MCIDs, duplicate ownership and common omissions
such as missing figure alternatives and document language.

`AccessibilityCommand` supports:

- Document language and per-element role, title, language, Alt and ActualText.
- Creating, moving and reordering structure elements with cycle and permutation
  checks.
- Ungrouping an element while promoting its children and content. Integer MCIDs
  become explicit MCR dictionaries when necessary to retain their page identity.
- Rebuilding ParentTree, ParentTreeNextKey, IDTree and parent links.
- Explicit native auto-tagging of previously untagged pages.

ParentTree reconstruction uses an indirect parent reference for an object item
and an MCID-indexed array for a page or content-stream owner. Unused indices are
null, owners receive unique numeric keys, and StructParent and StructParents are
mutually exclusive. A content item cannot be assigned to multiple parents. The
implementation bounds hierarchy depth, content items, MCIDs and total parent-array
allocation. Repair fails if a tree points to an MCID absent from its stream; it
does not manufacture content to make a diagnostic disappear.

Auto-tagging adds marked-content wrappers around complete native text objects,
painted paths, XObject invocations and shading operations, and associates native
annotations with OBJRs. Existing Artifact content stays an artifact. It preserves
the original paint operations, uses `P` for text and `Figure` for graphics, and
sets `MarkInfo/Suspects` to request semantic review. Existing tags, interleaved
paint, crossed marked-content scopes and already tagged XObject occurrences are
not silently overwritten. Inline-image authoring and semantic inference for
tables, headings or image alternatives require explicit review.

Page deletion and extraction prune associations to removed pages. Tagged page
merges and duplicates re-key ParentTree entries, retain content associations,
disambiguate global RoleMap/ClassMap names and element IDs, and combine imported
document structure under a Document/Part hierarchy. Page reordering preserves
semantic structure order; it does not infer a new reading order from page indices.

Every editing entry point is transactional. Failed validation leaves the document
and editor font state unchanged. Untouched paint, resources and opaque catalog
data survive the tested editing paths.

These diagnostics are **not PDF/UA or WCAG certification**. Correct human-language
semantics, useful alternatives, heading/table relationships and reading order
remain authoring decisions. Specialized PDF 2.0 namespace semantics and richer
automatic classification are not represented as certification by this feature.

## Native interaction and validation

The panels use the existing WinUI theme resources, standard icons, aligned action
grids and 44-pixel controls. Detailed commands live in expanders after selection.
Layer/tag/finding inventories use native ListBox recycling with VirtualizingStackPanel,
finite viewports, inertial scrolling and scroll chaining. Per-object draft keys
prevent one selected object's unsaved properties from appearing on another.

Focused authored-fixture tests cover unchanged paint, opaque-data preservation,
state/usage/radio semantics, alternate transfer, bounded page assignment,
visibility expressions, transactional failures, tag moves, ParentTree repair,
missing-MCID refusal, artifacts, page assembly and name collisions:

```sh
cargo test -p pdf-studio-pdf --test layers --test layer_authoring --test structure_authoring
```

## Specification references

- [ISO 32000-1:2008, clauses 8.11 and 14.7, Adobe-hosted specification](https://opensource.adobe.com/dc-acrobat-sdk-docs/standards/pdfstandards/pdf/PDF32000_2008.pdf)
- [PDF Association ISO 32000-2 graphics errata](https://pdf-issues.pdfa.org/32000-2-2020/clause08.html)
- [PDF Association ISO 32000-2 document-interchange errata](https://pdf-issues.pdfa.org/32000-2-2020/clause14.html)
- [W3C PDF9: heading tags and structure examples](https://www.w3.org/WAI/WCAG21/Techniques/pdf/PDF9)
