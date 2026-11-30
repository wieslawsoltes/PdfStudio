# pdf-studio-office

Bounded editable DOCX, XLSX and PPTX export from explicit text and reviewed-table
models. This crate is reusable without the PDF engine, browser or UI.

See [Office export architecture, API, limitations and validation](../../docs/office-export.md).

```rust,ignore
let result = pdf_studio_office::export(
    &document,
    pdf_studio_office::OfficeFormat::Docx,
    &pdf_studio_office::OfficeExportOptions::default(),
)?;
std::fs::write("editable.docx", result.bytes)?;
```
