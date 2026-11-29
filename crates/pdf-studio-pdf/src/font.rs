//! Full-font TrueType embedding with an explicit Unicode-to-CID-to-glyph map.
//! Font programs are caller supplied; the engine has no system-font or network dependency.
use crate::{error::invalid, util, PdfError, Result};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Default)]
pub(crate) struct FontState {
    pub(crate) cmaps: crate::text_cmap::CMapRegistry,
    data: Option<Arc<Vec<u8>>>,
    descriptor: Option<ObjectId>,
    registered: BTreeMap<String, Arc<Vec<u8>>>,
}
impl FontState {
    pub(crate) fn set(&mut self, data: &[u8]) -> Result<()> {
        if data.len() > 32 * 1024 * 1024 {
            return Err(PdfError::Limit("font program exceeds 32 MiB".into()));
        }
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
        if !matches!(data.get(..4), Some([0, 1, 0, 0]) | Some(b"true")) {
            return Err(PdfError::Unsupported(
                "supply a standalone TrueType font with glyf outlines (not CFF, TTC, or WOFF)"
                    .into(),
            ));
        }
        let face = ttf_parser::Face::parse(data, 0)
            .map_err(|_| invalid("invalid TrueType font program"))?;
        if face.tables().glyf.is_none() {
            return Err(PdfError::Unsupported(
                "the font must contain TrueType glyf outlines".into(),
            ));
        }
        // OS/2 fsType is an embedding-license declaration, not an access-control mechanism.
        let tables = data
            .get(4..6)
            .map(|v| u16::from_be_bytes([v[0], v[1]]) as usize)
            .unwrap_or(0);
        for index in 0..tables {
            let record = data
                .get(12 + 16 * index..28 + 16 * index)
                .ok_or_else(|| invalid("truncated font table directory"))?;
            if &record[..4] == b"OS/2" {
                let offset = u32::from_be_bytes(record[8..12].try_into().unwrap()) as usize;
                let start = offset
                    .checked_add(8)
                    .ok_or_else(|| invalid("invalid OS/2 offset"))?;
                let end = offset
                    .checked_add(10)
                    .ok_or_else(|| invalid("invalid OS/2 offset"))?;
                let bits = data
                    .get(start..end)
                    .ok_or_else(|| invalid("truncated OS/2 embedding flags"))?;
                let flags = u16::from_be_bytes([bits[0], bits[1]]);
                if flags & (0x0002 | 0x0200) != 0 {
                    return Err(PdfError::Unsupported(
                        "font embedding flags prohibit outline embedding".into(),
                    ));
                }
            }
        }
        self.data = Some(Arc::new(data.to_vec()));
        self.descriptor = None;
        Ok(())
    }

    pub(crate) fn register(&mut self, name: &str, data: &[u8]) -> Result<()> {
        if name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
            return Err(invalid(
                "font name must contain between one and 256 non-control bytes",
            ));
        }
        if self.registered.len() >= 64 && !self.registered.contains_key(name) {
            return Err(PdfError::Limit("registered font count".into()));
        }
        let total = self
            .registered
            .iter()
            .filter(|(key, _)| key.as_str() != name)
            .map(|(_, data)| data.len())
            .sum::<usize>()
            .saturating_add(self.data.as_ref().map_or(0, |program| program.len()))
            .saturating_add(data.len());
        if total > 128 * 1024 * 1024 {
            return Err(PdfError::Limit(
                "registered font programs exceed 128 MiB".into(),
            ));
        }
        let mut checked = Self::default();
        checked.set(data)?;
        self.registered
            .insert(name.to_owned(), checked.data.unwrap());
        Ok(())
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

pub(crate) fn inventory(doc: &Document, state: &FontState) -> Result<Vec<PdfFontInfo>> {
    let mut output = vec![];
    if let Some(data) = &state.data {
        output.push(registered_info("default", data)?);
    } else {
        let mut info = standard_info("Helvetica");
        info.key = "default".into();
        output.push(info);
    }
    for (name, data) in &state.registered {
        output.push(registered_info(&format!("registered:{name}"), data)?);
    }
    for name in STANDARD_FONTS {
        output.push(standard_info(name));
    }
    for (&id, object) in &doc.objects {
        let Ok(font) = object.as_dict() else { continue };
        if !matches!(
            font.get(b"Subtype").and_then(Object::as_name).ok(),
            Some(b"Type0" | b"Type1" | b"TrueType" | b"Type3")
        ) {
            continue;
        }
        let name = base_name(font);
        let descriptor = descriptor_object(doc, font)
            .ok()
            .flatten()
            .and_then(|d| util::dict(doc, d).ok());
        let embedded = descriptor
            .is_some_and(|d| d.has(b"FontFile") || d.has(b"FontFile2") || d.has(b"FontFile3"));
        let reusable = descriptor.is_some_and(|d| d.has(b"FontFile2"))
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
        output.push(PdfFontInfo {key:format!("pdf:{}:{}",id.0,id.1), family:name.split('-').next().unwrap_or(&name).into(), postscript_name:name.clone(),name,weight,italic,embedded,registered:false,reusable,reason:(!reusable).then(||"New text requires an available TrueType glyph program or a Standard 14 font; the existing PDF font remains untouched.".into())});
        if output.len() > 2048 {
            return Err(PdfError::Limit("font inventory count".into()));
        }
    }
    Ok(output)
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
    let fonts = inventory(doc, state)?;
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
        fonts
            .iter()
            .find(|f| f.key == requested || f.key == format!("registered:{requested}"))
            .or_else(|| {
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
            })
            .cloned()
            .ok_or_else(|| {
                PdfError::Unsupported(format!(
                    "font '{requested}' is not available; register its TrueType program"
                ))
            })?
    } else if state.data.is_some() {
        fonts.iter().find(|f| f.key == "default").unwrap().clone()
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
            info,
            descriptor: None,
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
            if let Ok(program) = dict.get(b"FontFile2") {
                let bytes = util::resolve(doc, program)?
                    .as_stream()?
                    .get_plain_content_with_limit(limit.min(32 * 1024 * 1024))?;
                let mut checked = FontState::default();
                checked.set(&bytes)?;
                let resolved = ResolvedFont {
                    info,
                    data: checked.data,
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
        let program = util::resolve(doc, dictionary.get(b"FontFile2").ok()?)
            .ok()?
            .as_stream()
            .ok()?;
        let bytes = program.get_plain_content_with_limit(data.len()).ok()?;
        (bytes.as_slice() == data).then_some(id)
    }) {
        return Ok(id);
    }
    let mut program = Stream::new(dictionary! {"Length1"=>data.len() as i64}, data.to_vec());
    program.compress()?;
    let font_file = doc.add_object(program);
    let bbox = face.global_bounding_box();
    let scale = 1000. / face.units_per_em() as f32;
    Ok(doc.add_object(dictionary!{
        "Type"=>"FontDescriptor","FontName"=>Object::Name(font.info.postscript_name.as_bytes().to_vec()),
        "Flags"=>32+if face.is_italic(){64}else{0}+if face.is_monospaced(){1}else{0},
        "FontBBox"=>util::array(&[bbox.x_min as f32*scale,bbox.y_min as f32*scale,bbox.x_max as f32*scale,bbox.y_max as f32*scale]),
        "ItalicAngle"=>face.italic_angle(),"Ascent"=>face.ascender() as f32*scale,"Descent"=>face.descender() as f32*scale,
        "CapHeight"=>face.capital_height().unwrap_or(face.ascender()) as f32*scale,"StemV"=>80,
        "FontWeight"=>face.weight().to_number() as i64,"FontFile2"=>font_file,
    }))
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
    let mut widths = vec![Object::Integer(0)];
    let mut vertical_widths = vec![
        Object::Integer(-1000),
        Object::Integer(0),
        Object::Integer(880),
    ];
    let mut mappings = vec![];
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
        widths.push(Object::Real(advance));
        vertical_widths.extend([
            Object::Real(-vadvance),
            Object::Real(origin[0]),
            Object::Real(origin[1]),
        ]);
        let unicode = key
            .1
            .encode_utf16()
            .map(|c| format!("{c:04X}"))
            .collect::<String>();
        mappings.push(format!("<{code:04X}> <{unicode}>\n"));
        origins.insert(code, origin);
        codes.insert(key, code);
    }
    let gid_map = doc.add_object(Stream::new(Dictionary::new(), cid_to_gid));
    let mut descendant = dictionary! {"Type"=>"Font","Subtype"=>"CIDFontType2","BaseFont"=>name.clone(),
    "CIDSystemInfo"=>dictionary!{"Registry"=>Object::string_literal("Adobe"),"Ordering"=>Object::string_literal("Identity"),"Supplement"=>0},
    "FontDescriptor"=>descriptor,"CIDToGIDMap"=>gid_map,"DW"=>1000,"W"=>vec![Object::Integer(0),Object::Array(widths)]};
    if vertical {
        descendant.set("DW2", vec![880.into(), (-1000).into()]);
        descendant.set(
            "W2",
            vec![Object::Integer(0), Object::Array(vertical_widths)],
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
    let id=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type0","BaseFont"=>name,"Encoding"=>if vertical {"Identity-V"}else{"Identity-H"},"DescendantFonts"=>vec![Object::Reference(descendant)],"ToUnicode"=>unicode,"PdfStudioFontKey"=>Object::string_literal(portable_key(font))});
    Ok(EncodedGlyphFont {
        id,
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
        let unit = face.units_per_em() as f32;
        let mut codes = BTreeMap::new();
        let mut widths = BTreeMap::new();
        let mut glyphs = vec![0u8, 0u8];
        let mut pdf_widths = vec![Object::Integer(0)];
        let mut mappings = Vec::new();
        for (index, &character) in characters.iter().enumerate() {
            let code = u16::try_from(index + 1).map_err(|_| {
                PdfError::Limit("more than 65534 Unicode characters in one text object".into())
            })?;
            let glyph = face.glyph_index(character).ok_or_else(|| {
                PdfError::Unsupported(format!(
                    "the supplied font has no glyph for U+{:04X}",
                    character as u32
                ))
            })?;
            let advance =
                face.glyph_hor_advance(glyph).unwrap_or(face.units_per_em()) as f32 / unit;
            codes.insert(character, code);
            widths.insert(character, advance);
            glyphs.extend_from_slice(&glyph.0.to_be_bytes());
            pdf_widths.push(Object::Real(advance * 1000.));
            let unicode = character
                .encode_utf16(&mut [0; 2])
                .iter()
                .map(|c| format!("{c:04X}"))
                .collect::<String>();
            mappings.push(format!("<{code:04X}> <{unicode}>\n"));
        }
        // Browser hosts commonly reopen the PDF for each atomic edit. Locate a
        // matching embedded program in that graph before adding another full
        // font. The comparison is on decoded bytes, never just a font name.
        if state.descriptor.is_none() {
            state.descriptor = doc.objects.iter().find_map(|(&id, object)| {
                let descriptor = object.as_dict().ok()?;
                if descriptor.get(b"FontName").and_then(Object::as_name).ok()
                    != Some(b"PdfStudioUnicode")
                {
                    return None;
                }
                let program = util::resolve(doc, descriptor.get(b"FontFile2").ok()?)
                    .ok()?
                    .as_stream()
                    .ok()?;
                let decoded = program.get_plain_content_with_limit(data.len()).ok()?;
                (decoded.as_slice() == data.as_slice()).then_some(id)
            });
        }
        let descriptor = if let Some(id) = state.descriptor {
            id
        } else {
            let font_file = doc.add_object(Stream::new(
                dictionary! { "Length1" => data.len() as i64 },
                data.as_ref().clone(),
            ));
            let bbox = face.global_bounding_box();
            let scale = 1000. / unit;
            let id = doc.add_object(dictionary! {
                "Type" => "FontDescriptor", "FontName" => "PdfStudioUnicode", "Flags" => 32,
                "FontBBox" => util::array(&[bbox.x_min as f32 * scale, bbox.y_min as f32 * scale, bbox.x_max as f32 * scale, bbox.y_max as f32 * scale]),
                "ItalicAngle" => face.italic_angle(), "Ascent" => face.ascender() as f32 * scale,
                "Descent" => face.descender() as f32 * scale, "CapHeight" => face.capital_height().unwrap_or(face.ascender()) as f32 * scale,
                "StemV" => 80, "FontFile2" => font_file,
            });
            state.descriptor = Some(id);
            id
        };
        let gid_map = doc.add_object(Stream::new(Dictionary::new(), glyphs));
        let descendant = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "PdfStudioUnicode",
            "CIDSystemInfo" => dictionary! { "Registry" => Object::string_literal("Adobe"), "Ordering" => Object::string_literal("Identity"), "Supplement" => 0 },
            "FontDescriptor" => descriptor, "CIDToGIDMap" => gid_map,
            "DW" => 1000, "W" => vec![Object::Integer(0), Object::Array(pdf_widths)],
        });
        let mut cmap = String::from("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /PdfStudioUnicode def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");
        for chunk in mappings.chunks(100) {
            cmap.push_str(&format!("{} beginbfchar\n", chunk.len()));
            for item in chunk {
                cmap.push_str(item);
            }
            cmap.push_str("endbfchar\n");
        }
        cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        let unicode = doc.add_object(Stream::new(Dictionary::new(), cmap.into_bytes()));
        let id = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "PdfStudioUnicode", "Encoding" => "Identity-H",
            "DescendantFonts" => vec![Object::Reference(descendant)], "ToUnicode" => unicode,
        });
        Ok(TextFont {
            id,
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
