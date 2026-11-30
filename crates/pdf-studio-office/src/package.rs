use crate::{xml, OfficeError, Result};
use std::{
    collections::BTreeMap,
    io::{Cursor, Write},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};
pub(crate) const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";
pub(crate) const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(crate) const OFFICE_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) struct Package {
    parts: BTreeMap<String, String>,
    types: BTreeMap<String, String>,
    bytes: usize,
}
impl Package {
    pub(crate) fn new(main: &str, kind: &str, title: &str) -> Result<Self> {
        let mut package = Self {
            parts: BTreeMap::new(),
            types: BTreeMap::new(),
            bytes: 0,
        };
        package.types.insert(format!("/{main}"), kind.into());
        package.add("_rels/.rels",&format!("{DECL}<Relationships xmlns=\"{REL_NS}\"><Relationship Id=\"rIdOffice\" Type=\"{OFFICE_REL}/officeDocument\" Target=\"{main}\"/><Relationship Id=\"rIdCore\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/><Relationship Id=\"rIdApp\" Type=\"{OFFICE_REL}/extended-properties\" Target=\"docProps/app.xml\"/></Relationships>"),None)?;
        package.add("docProps/core.xml",&format!("{DECL}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title><dc:creator>PdfStudio</dc:creator><dc:description>Editable conversion from explicit PDF text and table models. Review the conversion report for approximations and omitted content.</dc:description></cp:coreProperties>",xml(title)),Some("application/vnd.openxmlformats-package.core-properties+xml"))?;
        package.add("docProps/app.xml",&format!("{DECL}<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"><Application>PdfStudio</Application><AppVersion>1.0</AppVersion></Properties>"),Some("application/vnd.openxmlformats-officedocument.extended-properties+xml"))?;
        Ok(package)
    }
    pub(crate) fn add(&mut self, name: &str, body: &str, kind: Option<&str>) -> Result<()> {
        if self.parts.len() >= 4096
            || body.len() > 64 * 1024 * 1024
            || self.bytes.saturating_add(body.len()) > 128 * 1024 * 1024
        {
            return Err(OfficeError::Limit(
                "Open XML package bytes or part count".into(),
            ));
        }
        if self.parts.contains_key(name) || name.starts_with('/') || name.contains("..") {
            return Err(crate::invalid("duplicate or invalid package part name"));
        }
        self.bytes += body.len();
        self.parts.insert(name.into(), body.into());
        if let Some(kind) = kind {
            self.types.insert(format!("/{name}"), kind.into());
        }
        Ok(())
    }
    pub(crate) fn finish(mut self) -> Result<Vec<u8>> {
        let mut types=format!("{DECL}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>");
        for (part, kind) in &self.types {
            types.push_str(&format!(
                "<Override PartName=\"{}\" ContentType=\"{}\"/>",
                xml(part),
                xml(kind)
            ));
        }
        types.push_str("</Types>");
        self.add("[Content_Types].xml", &types, None)?;
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .unix_permissions(0o644)
            .last_modified_time(zip::DateTime::default());
        for (name, body) in self.parts {
            zip.start_file(name, options)?;
            zip.write_all(body.as_bytes())?;
        }
        Ok(zip.finish()?.into_inner())
    }
}
