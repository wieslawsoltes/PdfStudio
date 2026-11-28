use crate::{Annotation, Document, DocumentError, Result};
use miniz_oxide::deflate::compress_to_vec_zlib;
use pdf_writer::{
    types::{CidFontType, FontFlags, SystemInfo},
    Filter, Finish, Name, Pdf, Rect, Ref, Str,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

const FONT_BYTES: &[u8] = include_bytes!("../../assets/DejaVuSans.ttf");
pub(crate) const FONT_NAME: Name<'static> = Name(b"F1");

pub(crate) struct FontPlan {
    face: ttf_parser::Face<'static>,
    codes: BTreeMap<char, u16>,
}

impl FontPlan {
    pub fn new(document: &Document) -> Result<Self> {
        let face = ttf_parser::Face::parse(FONT_BYTES, 0)
            .map_err(|error| DocumentError::InvalidFont(format!("{error:?}")))?;
        let mut chars: BTreeSet<char> = "0123456789 /".chars().collect();
        for page in &document.pages {
            for annotation in &page.annotations {
                if let Annotation::Text { text, .. } = annotation {
                    chars.extend(text.chars().filter(|c| !c.is_control()));
                }
            }
            for word in &page.ocr {
                chars.extend(word.text.chars());
            }
        }
        if chars.len() >= u16::MAX as usize {
            return Err(DocumentError::InvalidFont(
                "too many distinct characters".into(),
            ));
        }
        Ok(Self {
            face,
            codes: chars
                .into_iter()
                .enumerate()
                .map(|(i, c)| (c, (i + 1) as u16))
                .collect(),
        })
    }

    pub fn encode(&self, text: &str) -> Vec<u8> {
        text.chars()
            .flat_map(|c| self.codes.get(&c).copied().unwrap_or(0).to_be_bytes())
            .collect()
    }

    pub fn width(&self, text: &str, size: f32) -> f32 {
        text.chars()
            .map(|c| {
                self.face
                    .glyph_hor_advance(self.face.glyph_index(c).unwrap_or(ttf_parser::GlyphId(0)))
                    .unwrap_or(0) as f32
            })
            .sum::<f32>()
            / self.face.units_per_em() as f32
            * size
    }

    pub fn write(&self, pdf: &mut Pdf, refs: [Ref; 6], level: u8) {
        let [font, cid, descriptor, bytes, cmap_ref, gid_map_ref] = refs;
        let system = SystemInfo {
            registry: Str(b"Adobe"),
            ordering: Str(b"Identity"),
            supplement: 0,
        };
        let font_name = Name(b"DejaVuSans");
        pdf.type0_font(font)
            .base_font(font_name)
            .encoding_predefined(Name(b"Identity-H"))
            .descendant_font(cid)
            .to_unicode(cmap_ref);
        let mut glyphs = vec![0u8; (self.codes.len() + 1) * 2];
        let mut widths = vec![0.0; self.codes.len()];
        let scale = 1000.0 / self.face.units_per_em() as f32;
        for (ch, code) in &self.codes {
            let gid = self.face.glyph_index(*ch).unwrap_or(ttf_parser::GlyphId(0));
            glyphs[*code as usize * 2..*code as usize * 2 + 2]
                .copy_from_slice(&gid.0.to_be_bytes());
            widths[*code as usize - 1] =
                self.face.glyph_hor_advance(gid).unwrap_or(0) as f32 * scale;
        }
        let mut descendant = pdf.cid_font(cid);
        descendant
            .subtype(CidFontType::Type2)
            .base_font(font_name)
            .system_info(system)
            .font_descriptor(descriptor)
            .default_width(0.0)
            .cid_to_gid_map_stream(gid_map_ref);
        descendant.widths().consecutive(1, widths);
        descendant.finish();
        let bbox = self.face.global_bounding_box();
        pdf.font_descriptor(descriptor)
            .name(font_name)
            .flags(FontFlags::NON_SYMBOLIC)
            .bbox(Rect::new(
                bbox.x_min as f32 * scale,
                bbox.y_min as f32 * scale,
                bbox.x_max as f32 * scale,
                bbox.y_max as f32 * scale,
            ))
            .italic_angle(0.0)
            .ascent(self.face.ascender() as f32 * scale)
            .descent(self.face.descender() as f32 * scale)
            .cap_height(self.face.capital_height().unwrap_or(self.face.ascender()) as f32 * scale)
            .stem_v(80.0)
            .font_file2(bytes);
        let compressed = compress_to_vec_zlib(FONT_BYTES, level);
        pdf.stream(bytes, &compressed)
            .filter(Filter::FlateDecode)
            .pair(Name(b"Length1"), FONT_BYTES.len() as i32);
        let unicode = self.unicode_map();
        let compressed = compress_to_vec_zlib(unicode.as_bytes(), level);
        pdf.stream(cmap_ref, &compressed)
            .filter(Filter::FlateDecode);
        let compressed = compress_to_vec_zlib(&glyphs, level);
        pdf.stream(gid_map_ref, &compressed)
            .filter(Filter::FlateDecode);
    }

    /// A minimal Type-2 ToUnicode CMap avoids optional keys that some readers
    /// reject. CIDs are separate from glyph IDs, preserving distinct Unicode
    /// characters even when a font maps them to the same glyph.
    fn unicode_map(&self) -> String {
        let mut result = String::from("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /PdfStudioUnicode def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");
        let pairs: Vec<_> = self.codes.iter().collect();
        for chunk in pairs.chunks(100) {
            writeln!(result, "{} beginbfchar", chunk.len()).expect("String formatting cannot fail");
            for (ch, code) in chunk {
                write!(result, "<{code:04X}> <").expect("String formatting cannot fail");
                for unit in ch.encode_utf16(&mut [0; 2]) {
                    write!(result, "{unit:04X}").expect("String formatting cannot fail");
                }
                result.push_str(">\n");
            }
            result.push_str("endbfchar\n");
        }
        result.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        result
    }
}
