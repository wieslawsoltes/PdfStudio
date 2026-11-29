//! Full-font TrueType embedding with an explicit Unicode-to-CID-to-glyph map.
//! Font programs are caller supplied; the engine has no system-font or network dependency.
use crate::{error::invalid, util, PdfError, Result};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Default)]
pub(crate) struct FontState {
    data: Option<Arc<Vec<u8>>>,
    descriptor: Option<ObjectId>,
}
impl FontState {
    pub(crate) fn set(&mut self, data: &[u8]) -> Result<()> {
        if data.len() > 32 * 1024 * 1024 {
            return Err(PdfError::Limit("font program exceeds 32 MiB".into()));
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
