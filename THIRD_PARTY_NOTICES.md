# Third-party components

Pdf Studio source is MIT licensed. Dependencies retain their own licenses. The web build copies available license/notice files to `vendor/licenses/` and retains bundled JavaScript license comments.

| Component | Purpose | License / source |
| --- | --- | --- |
| FerroUI | UI, theme, browser platform | [License and notices](https://github.com/wieslawsoltes/FerroUI) |
| Skia | Raster/GPU rendering | [BSD-style](https://skia.googlesource.com/skia/+/main/LICENSE) |
| Inter | Framework UI font | [SIL OFL](https://github.com/rsms/inter/blob/master/LICENSE.txt) |
| pdf-writer | Rust PDF serialization | [MIT OR Apache-2.0](https://github.com/typst/pdf-writer) |
| ttf-parser | Font parsing | [MIT OR Apache-2.0](https://github.com/harfbuzz/ttf-parser) |
| rustybuzz | OpenType glyph shaping in reusable PDF text frames | [MIT](https://github.com/harfbuzz/rustybuzz) |
| unicode-bidi, unicode-linebreak, unicode-script, unicode-segmentation | Bidirectional runs, wrapping, script itemization, and grapheme boundaries | [Unicode Rust projects](https://github.com/unicode-rs) / licenses recorded in Cargo metadata |
| DejaVu Sans | PDF and annotation text | [Bundled license](crates/pdf-studio-document/assets/FONT-LICENSE.txt) |
| PDF-lib | Browser PDF assembly | [MIT](https://github.com/Hopding/pdf-lib) |
| lopdf | Existing PDF object graphs and incremental signature revisions | [MIT](https://github.com/J-F-Liu/lopdf) |
| DocuSign eSignature OpenAPI | Pinned REST operation and schema catalog | [Bundled MIT notice](crates/pdf-studio-docusign/api/LICENSE-DOCUSIGN) |
| RustCrypto sha2 | SHA-256 signing digests and PKCE challenges | [MIT OR Apache-2.0](https://github.com/RustCrypto/hashes) |
| @pdf-lib/fontkit | Browser font embedding | [MIT](https://github.com/Hopding/fontkit) |
| @pdf-lib/standard-fonts | Standard 14 PDF font advance metrics | [Bundled MIT notice](crates/pdf-studio-pdf/assets/standard-fonts-LICENSE.md) |
| PDF.js | PDF parsing/rendering | [Apache-2.0](https://github.com/mozilla/pdf.js) |
| PDF.js binary CMap format reader | Bounded Rust adaptation of packed CMap decoding; modified for native resource registries, limits, and exact named inheritance | [Bundled Apache-2.0 license](crates/pdf-studio-pdf/assets/PDFJS-Apache-2.0.txt); Copyright 2014 Mozilla Foundation |
| Adobe CMap regression fixtures | Five packed maps from the pinned PDF.js distribution, used to verify Japanese Unicode and vertical inheritance | [Bundled Adobe license](crates/pdf-studio-pdf/tests/fixtures/cmaps/LICENSE) |
| Tesseract.js / core | OCR WebAssembly | [Apache-2.0](https://github.com/naptha/tesseract.js) |
| Tesseract | OCR engine | [Apache-2.0](https://github.com/tesseract-ocr/tesseract) |
| fflate | Project archives | [MIT](https://github.com/101arrowz/fflate) |
| Serde | Serialization | [MIT OR Apache-2.0](https://github.com/serde-rs/serde) |
| wasm-bindgen | WebAssembly bindings | [MIT OR Apache-2.0](https://github.com/wasm-bindgen/wasm-bindgen) |
| miniz_oxide | Deflate compression | [MIT OR Zlib OR Apache-2.0](https://github.com/Frommi/miniz_oxide) |

Pinned/transitive dependencies are recorded in `Cargo.lock` and `package-lock.json`. Algorithms in `pdf-studio-imaging` are project implementations; research references and distinctions from upstream implementations are recorded in [the scanning design](docs/scanning.md).
