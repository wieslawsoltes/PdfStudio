# Pdf Studio

A local-first document scanning and PDF creation workspace built with FerroUI and Rust.

Pdf Studio preserves original images and applies reversible processing recipes. It combines camera capture and gallery import, automatic document boundary detection, perspective correction, image enhancement, page organization, OCR, annotations, and PDF assembly.

The UI uses FerroUI as a pinned Git submodule. Image processing and PDF composition live in independent Rust crates that can be reused by desktop, browser, and mobile applications.

- Application: https://wieslawsoltes.github.io/PdfStudio/
- Source: https://github.com/wieslawsoltes/PdfStudio

Build instructions, supported features, and validation results are added alongside their implementations.
