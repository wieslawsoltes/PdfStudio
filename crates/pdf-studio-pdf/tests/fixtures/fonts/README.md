# Synthetic interoperability fonts

These tiny fonts were authored for PdfStudio regression tests. Their deliberately simple outlines are test geometry, not application fallback fonts. They are dedicated to the public domain under CC0-1.0.

- `fixture-cff.otf`: name-keyed OpenType CFF1 with Unicode cmap.
- `fixture-cid.otf`: CID-keyed OpenType CFF1 with deliberately nonidentity GID-to-CID mappings (GID 2 → CID 10, GID 3 → CID 99).
- `fixture-cff.woff`: WOFF1 wrapper of the name-keyed fixture.
- `fixture-cff.woff2`: WOFF2 wrapper with untransformed CFF tables and bounded Brotli decoding.
- `fixture-cff.ttc`: two independently selectable CFF1 OpenType faces.
