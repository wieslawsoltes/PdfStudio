//! Full-font TrueType and CFF1 OpenType embedding with explicit code/CID/glyph maps.
//! Font programs are caller supplied; the engine has no system-font or network dependency.
use crate::{error::invalid, util, PdfError, Result};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Arc};

#[path = "cff_metadata.rs"]
mod cff_metadata;
#[path = "font_container.rs"]
mod containers;
pub use containers::{extract_font_face, inspect_font_container, FontContainerInfo, FontFaceInfo};

#[derive(Clone, Default)]
pub(crate) struct FontState {
    pub(crate) cmaps: crate::text_cmap::CMapRegistry,
    data: Option<Arc<Vec<u8>>>,
    descriptor: Option<ObjectId>,
    registered: BTreeMap<String, Arc<Vec<u8>>>,
    registered_descriptors: BTreeMap<String, ObjectId>,
}
impl FontState {
    pub(crate) fn set(&mut self, data: &[u8]) -> Result<()> {
        self.set_face(data, 0)
    }

    pub(crate) fn set_face(&mut self, data: &[u8], index: u32) -> Result<()> {
        if self
            .registered
            .values()
            .map(|program| program.len())
            .sum::<usize>()
            .saturating_add(data.len())
            > 128 * 1024 * 1024
        {
            return Err(PdfError::Limit(
                "registered font programs and default exceed 128 MiB".into(),
            ));
        }
        let program = containers::normalize(data, index)?;
        containers::validate_program(&program)?;
        let total = self
            .registered
            .values()
            .map(|program| program.len())
            .sum::<usize>()
            .saturating_add(program.len());
        if total > 128 * 1024 * 1024 {
            return Err(PdfError::Limit(
                "registered font programs and default exceed 128 MiB".into(),
            ));
        }
        self.data = Some(Arc::new(program));
        self.descriptor = None;
        Ok(())
    }

    pub(crate) fn register(&mut self, name: &str, data: &[u8]) -> Result<()> {
        self.register_face(name, data, 0)
    }

    pub(crate) fn register_face(&mut self, name: &str, data: &[u8], index: u32) -> Result<()> {
        if name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
            return Err(invalid(
                "font name must contain between one and 256 non-control bytes",
            ));
        }
        if self.registered.len() >= 64 && !self.registered.contains_key(name) {
            return Err(PdfError::Limit("registered font count".into()));
        }
        let accepted_total = self
            .registered
            .iter()
            .filter(|(key, _)| key.as_str() != name)
            .map(|(_, data)| data.len())
            .sum::<usize>()
            .saturating_add(self.data.as_ref().map_or(0, |program| program.len()))
            .saturating_add(data.len());
        if accepted_total > 128 * 1024 * 1024 {
            return Err(PdfError::Limit(
                "registered font programs exceed 128 MiB".into(),
            ));
        }
        let program = containers::normalize(data, index)?;
        containers::validate_program(&program)?;
        let total = self
            .registered
            .iter()
            .filter(|(key, _)| key.as_str() != name)
            .map(|(_, data)| data.len())
            .sum::<usize>()
            .saturating_add(self.data.as_ref().map_or(0, |program| program.len()))
            .saturating_add(program.len());
        if total > 128 * 1024 * 1024 {
            return Err(PdfError::Limit(
                "registered font programs exceed 128 MiB".into(),
            ));
        }
        self.registered.insert(name.to_owned(), Arc::new(program));
        self.registered_descriptors.remove(name);
        Ok(())
    }

    pub(crate) fn remember_descriptor(&mut self, key: &str, descriptor: Option<ObjectId>) {
        let Some(descriptor) = descriptor else { return };
        if key == "default" {
            self.descriptor = Some(descriptor);
        } else if let Some(name) = key.strip_prefix("registered:") {
            if self.registered.contains_key(name) {
                self.registered_descriptors.insert(name.into(), descriptor);
            }
        }
    }
}

/// A selectable font program. An embedded subset may not contain glyphs for
/// newly entered text; shaping validates coverage before a PDF is modified.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PdfFontInfo {
    pub key: String,
    pub name: String,
    pub family: String,
    pub postscript_name: String,
    pub weight: u16,
    pub italic: bool,
    pub embedded: bool,
    pub registered: bool,
    pub reusable: bool,
    pub reason: Option<String>,
}

#[derive(Clone)]
pub(crate) struct ResolvedFont {
    pub info: PdfFontInfo,
    pub data: Option<Arc<Vec<u8>>>,
    pub descriptor: Option<ObjectId>,
}

/// Portable font identity survives object-number remapping in copied resources.
pub(crate) fn portable_key(font: &ResolvedFont) -> String {
    match &font.data {
        Some(bytes) => format!("embedded:{:x}", Sha256::digest(bytes.as_slice())),
        None => format!("standard:{}", font.info.postscript_name),
    }
}

fn face_name(face: &ttf_parser::Face<'_>, ids: &[u16]) -> Option<String> {
    for id in ids {
        if let Some(name) = face
            .names()
            .into_iter()
            .filter(|name| name.name_id == *id)
            .find_map(|name| name.to_string())
            .filter(|name| !name.is_empty())
        {
            return Some(name);
        }
    }
    None
}

fn registered_info(key: &str, data: &[u8]) -> Result<PdfFontInfo> {
    let face = ttf_parser::Face::parse(data, 0).map_err(|_| invalid("invalid registered font"))?;
    let family = face_name(&face, &[16, 1]).unwrap_or_else(|| "Registered font".into());
    let name = face_name(&face, &[4, 6]).unwrap_or_else(|| family.clone());
    Ok(PdfFontInfo {
        key: key.into(),
        name: name.clone(),
        family,
        postscript_name: face_name(&face, &[6]).unwrap_or(name),
        weight: face.weight().to_number(),
        italic: face.is_italic(),
        embedded: false,
        registered: true,
        reusable: true,
        reason: None,
    })
}

const STANDARD_FONTS: [&str; 12] = [
    "Helvetica",
    "Helvetica-Bold",
    "Helvetica-Oblique",
    "Helvetica-BoldOblique",
    "Times-Roman",
    "Times-Bold",
    "Times-Italic",
    "Times-BoldItalic",
    "Courier",
    "Courier-Bold",
    "Courier-Oblique",
    "Courier-BoldOblique",
];
fn standard_info(name: &str) -> PdfFontInfo {
    PdfFontInfo {
        key: format!("standard:{name}"),
        name: name.into(),
        family: name.split('-').next().unwrap_or(name).into(),
        postscript_name: name.into(),
        weight: if name.contains("Bold") { 700 } else { 400 },
        italic: name.contains("Italic") || name.contains("Oblique"),
        embedded: false,
        registered: false,
        reusable: true,
        reason: None,
    }
}
fn base_name(font: &Dictionary) -> String {
    let name = String::from_utf8_lossy(
        font.get(b"BaseFont")
            .and_then(Object::as_name)
            .unwrap_or(b"Unnamed font"),
    )
    .into_owned();
    if name.as_bytes().get(6) == Some(&b'+')
        && name.as_bytes()[..6].iter().all(u8::is_ascii_uppercase)
    {
        name[7..].into()
    } else {
        name
    }
}
fn descriptor_object<'a>(doc: &'a Document, font: &'a Dictionary) -> Result<Option<&'a Object>> {
    let font = if font.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Type0") {
        let descendants = util::resolve(doc, font.get(b"DescendantFonts")?)?.as_array()?;
        util::dict(
            doc,
            descendants
                .first()
                .ok_or_else(|| invalid("empty descendant font"))?,
        )?
    } else {
        font
    };
    Ok(font.get(b"FontDescriptor").ok())
}

fn reusable_program<'a>(doc: &'a Document, descriptor: &'a Dictionary) -> Option<&'a Object> {
    if let Ok(program) = descriptor.get(b"FontFile2") {
        return Some(program);
    }
    let program = descriptor.get(b"FontFile3").ok()?;
    let stream = util::resolve(doc, program).ok()?.as_stream().ok()?;
    (stream.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"OpenType"))
        .then_some(program)
}

pub(crate) fn inventory(doc: &Document, state: &FontState) -> Result<Vec<PdfFontInfo>> {
    let mut output = vec![default_info(state)?];
    for (name, data) in &state.registered {
        output.push(registered_info(&format!("registered:{name}"), data)?);
    }
    for name in STANDARD_FONTS {
        output.push(standard_info(name));
    }
    for (&id, object) in &doc.objects {
        let Some(info) = object
            .as_dict()
            .ok()
            .and_then(|font| pdf_info(doc, id, font))
        else {
            continue;
        };
        output.push(info);
        if output.len() > 2048 {
            return Err(PdfError::Limit("font inventory count".into()));
        }
    }
    Ok(output)
}

fn default_info(state: &FontState) -> Result<PdfFontInfo> {
    if let Some(data) = &state.data {
        registered_info("default", data)
    } else {
        let mut info = standard_info("Helvetica");
        info.key = "default".into();
        Ok(info)
    }
}

fn pdf_info(doc: &Document, id: ObjectId, font: &Dictionary) -> Option<PdfFontInfo> {
    if !matches!(
        font.get(b"Subtype").and_then(Object::as_name).ok(),
        Some(b"Type0" | b"Type1" | b"TrueType" | b"Type3")
    ) {
        return None;
    }
    let name = base_name(font);
    let descriptor = descriptor_object(doc, font)
        .ok()
        .flatten()
        .and_then(|d| util::dict(doc, d).ok());
    let embedded = descriptor
        .is_some_and(|d| d.has(b"FontFile") || d.has(b"FontFile2") || d.has(b"FontFile3"));
    let reusable = descriptor.is_some_and(|d| reusable_program(doc, d).is_some())
        || STANDARD_FONTS.contains(&name.as_str());
    let weight = descriptor
        .and_then(|d| d.get(b"FontWeight").ok())
        .and_then(|v| util::number(v).ok())
        .map(|v| v.clamp(1., 1000.) as u16)
        .unwrap_or(if name.contains("Bold") { 700 } else { 400 });
    let italic = descriptor
        .and_then(|d| d.get(b"ItalicAngle").ok())
        .and_then(|v| util::number(v).ok())
        .is_some_and(|v| v != 0.)
        || name.contains("Italic")
        || name.contains("Oblique");
    Some(PdfFontInfo {
        key: format!("pdf:{}:{}", id.0, id.1),
        family: name.split('-').next().unwrap_or(&name).into(),
        postscript_name: name.clone(),
        name,
        weight,
        italic,
        embedded,
        registered: false,
        reusable,
        reason: (!reusable).then(|| "New text requires an embedded TrueType or CFF1 OpenType program with Unicode cmap, or a supported Standard 14 font. Raw Type1/CFF programs without cmap cannot shape new Unicode text.".into()),
    })
}

// Exact resource keys are already an identity. A whole-document inventory is
// only necessary for family/name matching, never for a selected known font.
fn exact_info(doc: &Document, state: &FontState, requested: &str) -> Result<Option<PdfFontInfo>> {
    if requested == "default" {
        return default_info(state).map(Some);
    }
    // Preserve inventory order, including a registered face whose name happens
    // to look like a resource key. Registration is bounded to 64 faces.
    for (name, data) in &state.registered {
        let key = format!("registered:{name}");
        if key == requested || name == requested {
            return registered_info(&key, data).map(Some);
        }
    }
    if let Some(name) = requested.strip_prefix("standard:") {
        if STANDARD_FONTS.contains(&name) {
            return Ok(Some(standard_info(name)));
        }
    }
    let info = requested
        .strip_prefix("pdf:")
        .and_then(|key| key.split_once(':'))
        .and_then(|(number, generation)| Some((number.parse().ok()?, generation.parse().ok()?)))
        .and_then(|id| {
            doc.get_dictionary(id)
                .ok()
                .and_then(|font| pdf_info(doc, id, font))
        })
        .filter(|info| info.key == requested);
    Ok(info)
}

fn normalized(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) fn resolve_font(
    doc: &Document,
    state: &FontState,
    requested: Option<&str>,
    weight: u16,
    italic: bool,
    limit: usize,
) -> Result<ResolvedFont> {
    let expected_program = requested.filter(|name| name.starts_with("embedded:"));
    let embedded = requested
        .filter(|name| name.starts_with("embedded:"))
        .and_then(|key| {
            doc.objects.iter().find_map(|(&id, object)| {
                let dictionary = object.as_dict().ok()?;
                let stored = dictionary.get(b"PdfStudioFontKey").ok()?.as_str().ok()?;
                (stored == key.as_bytes()).then(|| format!("pdf:{}:{}", id.0, id.1))
            })
        });
    let requested = embedded.as_deref().or(requested);
    let info = if let Some(requested) = requested.filter(|name| !name.is_empty()) {
        if let Some(info) = exact_info(doc, state, requested)? {
            info
        } else {
            let fonts = inventory(doc, state)?;
            let name = normalized(requested);
            fonts
                .iter()
                .filter(|f| {
                    f.reusable
                        && [
                            f.name.as_str(),
                            f.family.as_str(),
                            f.postscript_name.as_str(),
                        ]
                        .iter()
                        .any(|candidate| normalized(candidate) == name)
                })
                .min_by_key(|f| {
                    i32::from(f.weight).abs_diff(i32::from(weight))
                        + if f.italic == italic { 0 } else { 1000 }
                })
                .cloned()
                .ok_or_else(|| {
                    PdfError::Unsupported(format!(
                    "font '{requested}' is not available; register its OpenType or TrueType program"
                ))
                })?
        }
    } else if state.data.is_some() {
        default_info(state)?
    } else {
        let name = match (weight >= 600, italic) {
            (false, false) => "Helvetica",
            (true, false) => "Helvetica-Bold",
            (false, true) => "Helvetica-Oblique",
            (true, true) => "Helvetica-BoldOblique",
        };
        standard_info(name)
    };
    if !info.reusable {
        return Err(PdfError::Unsupported(
            info.reason
                .clone()
                .unwrap_or_else(|| "font cannot be reused".into()),
        ));
    }
    if info.key == "default" {
        return Ok(ResolvedFont {
            info,
            data: state.data.clone(),
            descriptor: state.descriptor,
        });
    }
    if let Some(name) = info.key.strip_prefix("registered:") {
        return Ok(ResolvedFont {
            data: state.registered.get(name).cloned(),
            descriptor: state.registered_descriptors.get(name).copied(),
            info,
        });
    }
    if let Some(key) = info.key.strip_prefix("pdf:") {
        let (number, generation) = key
            .split_once(':')
            .ok_or_else(|| invalid("invalid font identifier"))?;
        let id = (
            number
                .parse::<u32>()
                .map_err(|_| invalid("invalid font identifier"))?,
            generation
                .parse::<u16>()
                .map_err(|_| invalid("invalid font identifier"))?,
        );
        let font = doc.get_dictionary(id)?;
        if let Some(descriptor) = descriptor_object(doc, font)? {
            let dict = util::dict(doc, descriptor)?;
            if let Some(program) = reusable_program(doc, dict) {
                let bytes = util::resolve(doc, program)?
                    .as_stream()?
                    .get_plain_content_with_limit(limit.min(32 * 1024 * 1024))?;
                containers::validate_program(&bytes)?;
                let resolved = ResolvedFont {
                    info,
                    data: Some(Arc::new(bytes)),
                    descriptor: descriptor.as_reference().ok(),
                };
                if expected_program.is_some_and(|key| key != portable_key(&resolved)) {
                    return Err(invalid(
                        "embedded font identity does not match its glyph program",
                    ));
                }
                return Ok(resolved);
            }
        }
    }
    Ok(ResolvedFont {
        info,
        data: None,
        descriptor: None,
    })
}

pub(crate) struct EncodedGlyphFont {
    pub id: ObjectId,
    pub descriptor: Option<ObjectId>,
    pub codes: BTreeMap<(u16, String), u16>,
    pub origins: BTreeMap<u16, [f32; 2]>,
    pub wide: bool,
}

fn embed_descriptor(
    doc: &mut Document,
    font: &ResolvedFont,
    data: &[u8],
    face: &ttf_parser::Face<'_>,
) -> Result<ObjectId> {
    if let Some(id) = font.descriptor.filter(|id| doc.get_dictionary(*id).is_ok()) {
        return Ok(id);
    }
    // Match actual decoded programs, including fonts imported from other PDF
    // producers. Font names alone are not an identity or a coverage guarantee.
    if let Some(id) = doc.objects.iter().find_map(|(&id, object)| {
        let dictionary = object.as_dict().ok()?;
        let program = util::resolve(doc, reusable_program(doc, dictionary)?)
            .ok()?
            .as_stream()
            .ok()?;
        let bytes = program.get_plain_content_with_limit(data.len()).ok()?;
        (bytes.as_slice() == data).then_some(id)
    }) {
        return Ok(id);
    }
    let cff = face.tables().cff.is_some();
    let mut program_dictionary = dictionary! {"Length1"=>data.len() as i64};
    if cff {
        program_dictionary.set("Subtype", "OpenType");
    }
    let mut program = Stream::new(program_dictionary, data.to_vec());
    program.compress()?;
    let font_file = doc.add_object(program);
    let bbox = face.global_bounding_box();
    let scale = 1000. / face.units_per_em() as f32;
    let mut descriptor = dictionary! {
        "Type"=>"FontDescriptor","FontName"=>Object::Name(font.info.postscript_name.as_bytes().to_vec()),
        "Flags"=>32+if face.is_italic(){64}else{0}+if face.is_monospaced(){1}else{0},
        "FontBBox"=>util::array(&[bbox.x_min as f32*scale,bbox.y_min as f32*scale,bbox.x_max as f32*scale,bbox.y_max as f32*scale]),
        "ItalicAngle"=>face.italic_angle(),"Ascent"=>face.ascender() as f32*scale,"Descent"=>face.descender() as f32*scale,
        "CapHeight"=>face.capital_height().unwrap_or(face.ascender()) as f32*scale,"StemV"=>80,
        "FontWeight"=>face.weight().to_number() as i64,
    };
    descriptor.set(if cff { "FontFile3" } else { "FontFile2" }, font_file);
    if cff && doc.version.parse::<f32>().unwrap_or(1.0) < 1.6 {
        doc.version = "1.6".into();
    }
    Ok(doc.add_object(descriptor))
}

pub(crate) fn encode_shaped(
    doc: &mut Document,
    font: &ResolvedFont,
    glyphs: &[(u16, String)],
    vertical: bool,
) -> Result<EncodedGlyphFont> {
    let unique = glyphs
        .iter()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    if unique.len() > 65534 {
        return Err(PdfError::Limit("shaped font CID count".into()));
    }
    if font.data.is_none() {
        let name = font.info.postscript_name.as_str();
        if !STANDARD_FONTS.contains(&name) {
            return Err(PdfError::Unsupported(
                "a reusable embedded glyph program is required".into(),
            ));
        }
        let id=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>Object::Name(name.as_bytes().to_vec()),"Encoding"=>"WinAnsiEncoding", "PdfStudioFontKey"=>Object::string_literal(portable_key(font))});
        return Ok(EncodedGlyphFont {
            id,
            descriptor: None,
            codes: unique
                .into_iter()
                .map(|key| {
                    let value = key.0;
                    (key, value)
                })
                .collect(),
            origins: BTreeMap::new(),
            wide: false,
        });
    }
    let data = font.data.as_ref().unwrap();
    let face =
        ttf_parser::Face::parse(data, 0).map_err(|_| invalid("invalid shaped font program"))?;
    let unit = face.units_per_em() as f32;
    let descriptor = embed_descriptor(doc, font, data, &face)?;
    let name = doc
        .get_dictionary(descriptor)?
        .get(b"FontName")
        .ok()
        .cloned()
        .unwrap_or_else(|| Object::Name(font.info.postscript_name.as_bytes().to_vec()));
    let mut codes = BTreeMap::new();
    let mut origins = BTreeMap::new();
    let mut cid_to_gid = vec![0u8, 0u8];
    let cff = face.tables().cff.as_ref();
    let cid_system_info = cff_metadata::cid_system_info(&face)?;
    let mut widths = BTreeMap::<u16, f32>::new();
    let mut vertical_widths = BTreeMap::<u16, [f32; 3]>::new();
    let mut mappings = vec![];
    let mut cid_mappings = vec![];
    for (index, key) in unique.into_iter().enumerate() {
        let code = (index + 1) as u16;
        let gid = ttf_parser::GlyphId(key.0);
        if key.0 >= face.number_of_glyphs() {
            return Err(invalid("shaped glyph ID exceeds the font program"));
        }
        let advance =
            face.glyph_hor_advance(gid).unwrap_or(face.units_per_em()) as f32 * 1000. / unit;
        let vadvance =
            face.glyph_ver_advance(gid).unwrap_or(face.units_per_em()) as f32 * 1000. / unit;
        let origin = [
            advance / 2.,
            face.glyph_y_origin(gid).unwrap_or(face.ascender()) as f32 * 1000. / unit,
        ];
        cid_to_gid.extend_from_slice(&key.0.to_be_bytes());
        let cid = cff.map_or(code, |table| table.glyph_cid(gid).unwrap_or(key.0));
        widths.insert(cid, advance);
        vertical_widths.insert(cid, [-vadvance, origin[0], origin[1]]);
        cid_mappings.push(format!("<{code:04X}> {cid}\n"));
        let unicode = key
            .1
            .encode_utf16()
            .map(|c| format!("{c:04X}"))
            .collect::<String>();
        if !unicode.is_empty() {
            mappings.push(format!("<{code:04X}> <{unicode}>\n"));
        }
        origins.insert(code, origin);
        codes.insert(key, code);
    }
    let width_array = widths
        .into_iter()
        .flat_map(|(cid, width)| {
            [
                Object::Integer(i64::from(cid)),
                Object::Array(vec![Object::Real(width)]),
            ]
        })
        .collect::<Vec<_>>();
    let mut descendant = dictionary! {"Type"=>"Font","Subtype"=>if cff.is_some() {"CIDFontType0"} else {"CIDFontType2"},"BaseFont"=>name.clone(),
    "CIDSystemInfo"=>cid_system_info.clone(),
    "FontDescriptor"=>descriptor,"DW"=>1000,"W"=>width_array};
    if cff.is_none() {
        let gid_map = doc.add_object(Stream::new(Dictionary::new(), cid_to_gid));
        descendant.set("CIDToGIDMap", gid_map);
    }
    if vertical {
        descendant.set("DW2", vec![880.into(), (-1000).into()]);
        descendant.set(
            "W2",
            vertical_widths
                .into_iter()
                .flat_map(|(cid, values)| [Object::Integer(i64::from(cid)), util::array(&values)])
                .collect::<Vec<_>>(),
        );
    }
    let descendant = doc.add_object(descendant);
    let mut cmap=String::from("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /PdfStudioShaped def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");
    for chunk in mappings.chunks(100) {
        cmap.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for mapping in chunk {
            cmap.push_str(mapping)
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    let unicode = doc.add_object(Stream::new(Dictionary::new(), cmap.into_bytes()));
    let encoding = if cff.is_some() {
        let hex_string = |key: &[u8]| -> Result<String> {
            Ok(cid_system_info
                .get(key)?
                .as_str()?
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect())
        };
        let registry = hex_string(b"Registry")?;
        let ordering = hex_string(b"Ordering")?;
        let supplement = cid_system_info.get(b"Supplement")?.as_i64()?;
        let mut cmap = format!("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry <{registry}> /Ordering <{ordering}> /Supplement {supplement} >> def\n/CMapName /PdfStudioCffEncoding def\n/CMapType 1 def\n/WMode {} def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n", if vertical {1} else {0});
        for chunk in cid_mappings.chunks(100) {
            cmap.push_str(&format!("{} begincidchar\n", chunk.len()));
            for mapping in chunk {
                cmap.push_str(mapping);
            }
            cmap.push_str("endcidchar\n");
        }
        cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        Object::Reference(doc.add_object(Stream::new(dictionary! {"Type"=>"CMap", "CMapName"=>"PdfStudioCffEncoding", "WMode"=>if vertical {1} else {0},
            "CIDSystemInfo"=>cid_system_info}, cmap.into_bytes())))
    } else {
        Object::Name(if vertical {
            b"Identity-V".to_vec()
        } else {
            b"Identity-H".to_vec()
        })
    };
    let id=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type0","BaseFont"=>name,"Encoding"=>encoding,"DescendantFonts"=>vec![Object::Reference(descendant)],"ToUnicode"=>unicode,"PdfStudioFontKey"=>Object::string_literal(portable_key(font))});
    Ok(EncodedGlyphFont {
        id,
        descriptor: Some(descriptor),
        codes,
        origins,
        wide: true,
    })
}

pub(crate) struct TextFont {
    pub id: ObjectId,
    codes: BTreeMap<char, u16>,
    widths: BTreeMap<char, f32>,
    wide: bool,
}
impl TextFont {
    pub fn encode(&self, text: &str) -> Result<Object> {
        let mut bytes = Vec::with_capacity(text.len() * 2);
        for character in text.chars() {
            let code = *self
                .codes
                .get(&character)
                .ok_or_else(|| invalid("character was not included in prepared font"))?;
            if self.wide {
                bytes.extend_from_slice(&code.to_be_bytes());
            } else {
                bytes.push(code as u8);
            }
        }
        Ok(Object::String(bytes, StringFormat::Hexadecimal))
    }
    pub fn width(&self, text: &str, size: f32) -> f32 {
        text.chars()
            .map(|c| self.widths.get(&c).copied().unwrap_or(0.) * size)
            .sum()
    }
}

pub(crate) fn prepare(doc: &mut Document, state: &mut FontState, text: &str) -> Result<TextFont> {
    util::validate_text(text)?;
    let characters = text
        .chars()
        .filter(|c| !matches!(c, '\n' | '\r'))
        .chain([' '])
        .collect::<std::collections::BTreeSet<_>>();
    if let Some(data) = &state.data {
        let face =
            ttf_parser::Face::parse(data, 0).map_err(|_| invalid("invalid registered font"))?;
        let mut widths = BTreeMap::new();
        let mut glyphs = Vec::new();
        for &character in &characters {
            let glyph = face.glyph_index(character).ok_or_else(|| {
                PdfError::Unsupported(format!(
                    "the supplied font has no glyph for U+{:04X}",
                    character as u32
                ))
            })?;
            widths.insert(
                character,
                face.glyph_hor_advance(glyph).unwrap_or(face.units_per_em()) as f32
                    / face.units_per_em() as f32,
            );
            glyphs.push((glyph.0, character.to_string()));
        }
        let font = ResolvedFont {
            info: registered_info("default", data)?,
            data: Some(data.clone()),
            descriptor: state.descriptor,
        };
        let encoded = encode_shaped(doc, &font, &glyphs, false)?;
        state.remember_descriptor(&font.info.key, encoded.descriptor);
        let codes = glyphs
            .into_iter()
            .map(|key| (key.1.chars().next().unwrap(), encoded.codes[&key]))
            .collect();
        Ok(TextFont {
            id: encoded.id,
            codes,
            widths,
            wide: true,
        })
    } else {
        let mut codes = BTreeMap::new();
        let mut widths = BTreeMap::new();
        for character in characters {
            codes.insert(character, u16::from(win_ansi_encode(character).ok_or_else(|| PdfError::Unsupported(format!("U+{:04X} needs a caller-supplied Unicode TrueType font; call set_default_font", character as u32)))?));
            widths.insert(character, helvetica_width(character));
        }
        let id = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
        Ok(TextFont {
            id,
            codes,
            widths,
            wide: false,
        })
    }
}

pub(crate) fn win_ansi_encode(c: char) -> Option<u8> {
    match c {
        '\u{20}'..='\u{7e}' | '\u{a0}'..='\u{ff}' => Some(c as u8),
        '€' => Some(0x80),
        '‚' => Some(0x82),
        'ƒ' => Some(0x83),
        '„' => Some(0x84),
        '…' => Some(0x85),
        '†' => Some(0x86),
        '‡' => Some(0x87),
        'ˆ' => Some(0x88),
        '‰' => Some(0x89),
        'Š' => Some(0x8a),
        '‹' => Some(0x8b),
        'Œ' => Some(0x8c),
        'Ž' => Some(0x8e),
        '‘' => Some(0x91),
        '’' => Some(0x92),
        '“' => Some(0x93),
        '”' => Some(0x94),
        '•' => Some(0x95),
        '–' => Some(0x96),
        '—' => Some(0x97),
        '˜' => Some(0x98),
        '™' => Some(0x99),
        'š' => Some(0x9a),
        '›' => Some(0x9b),
        'œ' => Some(0x9c),
        'ž' => Some(0x9e),
        'Ÿ' => Some(0x9f),
        _ => None,
    }
}

pub(crate) fn win_ansi_decode(byte: u8) -> Option<char> {
    if (32..=126).contains(&byte) || byte >= 160 {
        return char::from_u32(u32::from(byte));
    }
    "€\0‚ƒ„…†‡ˆ‰Š‹Œ\0Ž\0\0‘’“”•–—˜™š›œ\0žŸ"
        .chars()
        .nth(usize::from(byte.checked_sub(128)?))
        .filter(|&c| c != '\0')
}

// Core-font advances in em units for ASCII; Latin accents inherit the base
// letter's width. Exact metrics for caller-supplied fonts come from hmtx above.
pub(crate) fn helvetica_width(c: char) -> f32 {
    let widths = [
        278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556,
        556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722,
        722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722,
        667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556,
        556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500,
        500, 334, 260, 334, 584,
    ];
    match c {
        ' '..='~' => widths[c as usize - 32] as f32 / 1000.,
        '\u{a0}' => 0.278,
        'À'..='Å' | 'È'..='Ë' | 'Ñ' | 'Ý' => 0.667,
        'à'..='å' | 'è'..='ë' | 'ñ' | 'ò'..='ö' | 'ù'..='ü' | 'ý' | 'ÿ' => 0.556,
        'ì'..='ï' => 0.278,
        _ => 0.6,
    }
}
