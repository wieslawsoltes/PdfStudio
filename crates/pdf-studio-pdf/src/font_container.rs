//! Bounded font-container normalization. PDF receives a standalone sfnt program,
//! never a web-font wrapper or a collection with ambiguous face selection.
use crate::{error::invalid, PdfError, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) const MAX_FONT_BYTES: usize = 32 * 1024 * 1024;
const MAX_TABLES: usize = 4095;
const MAX_FACES: usize = 256;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FontFaceInfo {
    pub index: u32,
    pub family: String,
    pub name: String,
    pub postscript_name: Option<String>,
    pub weight: u16,
    pub italic: bool,
    pub outlines: String,
    pub embeddable: bool,
    pub reason: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FontContainerInfo {
    pub format: String,
    pub faces: Vec<FontFaceInfo>,
}

fn u16_at(data: &[u8], offset: usize) -> Result<u16> {
    let bytes = data
        .get(
            offset
                ..offset
                    .checked_add(2)
                    .ok_or_else(|| invalid("font offset overflow"))?,
        )
        .ok_or_else(|| invalid("truncated font container"))?;
    Ok(u16::from_be_bytes(bytes.try_into().unwrap()))
}
fn u32_at(data: &[u8], offset: usize) -> Result<u32> {
    let bytes = data
        .get(
            offset
                ..offset
                    .checked_add(4)
                    .ok_or_else(|| invalid("font offset overflow"))?,
        )
        .ok_or_else(|| invalid("truncated font container"))?;
    Ok(u32::from_be_bytes(bytes.try_into().unwrap()))
}
fn extent(data: &[u8], offset: usize, length: usize) -> Result<&[u8]> {
    data.get(
        offset
            ..offset
                .checked_add(length)
                .ok_or_else(|| invalid("font extent overflow"))?,
    )
    .ok_or_else(|| invalid("font table exceeds its container"))
}
fn sum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |acc, chunk| {
        let mut bytes = [0; 4];
        bytes[..chunk.len()].copy_from_slice(chunk);
        acc.wrapping_add(u32::from_be_bytes(bytes))
    })
}
fn rounded(length: usize) -> Result<usize> {
    length
        .checked_add(3)
        .map(|v| v & !3)
        .ok_or_else(|| invalid("font length overflow"))
}
fn rebuild(flavor: &[u8], tables: BTreeMap<[u8; 4], Vec<u8>>) -> Result<Vec<u8>> {
    if tables.is_empty() || tables.len() > MAX_TABLES {
        return Err(invalid("invalid sfnt table count"));
    }
    let length = tables
        .values()
        .try_fold(12 + tables.len() * 16, |total, table| {
            total
                .checked_add(rounded(table.len())?)
                .ok_or_else(|| invalid("font length overflow"))
        })?;
    if length > MAX_FONT_BYTES {
        return Err(PdfError::Limit("expanded font exceeds 32 MiB".into()));
    }
    let mut bytes = vec![0; 12 + tables.len() * 16];
    bytes[..4].copy_from_slice(flavor);
    let count = tables.len() as u16;
    bytes[4..6].copy_from_slice(&count.to_be_bytes());
    let power = (u16::BITS - count.leading_zeros() - 1) as u16;
    let search = (1u16 << power) * 16;
    bytes[6..8].copy_from_slice(&search.to_be_bytes());
    bytes[8..10].copy_from_slice(&power.to_be_bytes());
    bytes[10..12].copy_from_slice(&(count * 16 - search).to_be_bytes());
    let mut head_offset = None;
    for (index, (tag, mut table)) in tables.into_iter().enumerate() {
        let offset = bytes.len();
        if &tag == b"head" {
            if table.len() < 12 {
                return Err(invalid("truncated head table"));
            }
            table[8..12].fill(0);
            head_offset = Some(offset);
        }
        let record = 12 + index * 16;
        bytes[record..record + 4].copy_from_slice(&tag);
        bytes[record + 4..record + 8].copy_from_slice(&sum(&table).to_be_bytes());
        bytes[record + 8..record + 12].copy_from_slice(&(offset as u32).to_be_bytes());
        bytes[record + 12..record + 16].copy_from_slice(&(table.len() as u32).to_be_bytes());
        bytes.extend_from_slice(&table);
        bytes.resize(rounded(bytes.len())?, 0);
    }
    if let Some(offset) = head_offset {
        let adjustment = 0xB1B0AFBAu32.wrapping_sub(sum(&bytes));
        bytes[offset + 8..offset + 12].copy_from_slice(&adjustment.to_be_bytes());
    }
    Ok(bytes)
}
fn sfnt_face(data: &[u8], index: u32) -> Result<Vec<u8>> {
    let offset = if data.starts_with(b"ttcf") {
        let count = u32_at(data, 8)?;
        if count == 0 || count as usize > MAX_FACES {
            return Err(PdfError::Limit("font collection face count".into()));
        }
        if index >= count {
            return Err(invalid("font face index exceeds the collection"));
        }
        u32_at(data, 12 + index as usize * 4)? as usize
    } else {
        if index != 0 {
            return Err(invalid("standalone font has only face zero"));
        }
        0
    };
    let flavor = extent(data, offset, 4)?;
    if !matches!(flavor, [0, 1, 0, 0] | b"true" | b"OTTO") {
        return Err(PdfError::Unsupported(
            "font must use TrueType glyf or OpenType CFF1 outlines".into(),
        ));
    }
    let count = u16_at(data, offset + 4)? as usize;
    if count == 0 || count > MAX_TABLES {
        return Err(invalid("invalid sfnt table count"));
    }
    let mut tables = BTreeMap::new();
    let mut total = 12 + count * 16;
    for index in 0..count {
        let record = offset + 12 + index * 16;
        let tag: [u8; 4] = extent(data, record, 4)?.try_into().unwrap();
        let start = u32_at(data, record + 8)? as usize;
        let length = u32_at(data, record + 12)? as usize;
        total = total
            .checked_add(rounded(length)?)
            .ok_or_else(|| invalid("font length overflow"))?;
        if total > MAX_FONT_BYTES {
            return Err(PdfError::Limit("expanded font exceeds 32 MiB".into()));
        }
        let table = extent(data, start, length)?;
        if tables.insert(tag, table.to_vec()).is_some() {
            return Err(invalid("duplicate sfnt table"));
        }
    }
    if !data.starts_with(b"ttcf") {
        return Ok(data.to_vec());
    }
    // A signature over an original container is not a signature over this normalized program.
    tables.remove(b"DSIG");
    rebuild(flavor, tables)
}
fn woff1(data: &[u8], index: u32) -> Result<Vec<u8>> {
    if index != 0 {
        return Err(invalid("WOFF1 has only face zero"));
    }
    if data.len() < 44 || u32_at(data, 8)? as usize != data.len() || u16_at(data, 14)? != 0 {
        return Err(invalid("invalid WOFF header length or reserved field"));
    }
    let flavor = extent(data, 4, 4)?;
    if !matches!(flavor, [0, 1, 0, 0] | b"true" | b"OTTO") {
        return Err(PdfError::Unsupported(
            "WOFF must contain an sfnt font with glyf or CFF1 outlines".into(),
        ));
    }
    let count = u16_at(data, 12)? as usize;
    if count == 0 || count > MAX_TABLES {
        return Err(invalid("invalid WOFF table count"));
    }
    let expected = u32_at(data, 16)? as usize;
    if expected > MAX_FONT_BYTES {
        return Err(PdfError::Limit("expanded WOFF font exceeds 32 MiB".into()));
    }
    let directory_end = 44 + count * 20;
    extent(data, 0, directory_end)?;
    let mut total = 12 + count * 16;
    let mut tables = BTreeMap::new();
    let mut ranges = Vec::new();
    for index in 0..count {
        let record = 44 + index * 20;
        let tag: [u8; 4] = extent(data, record, 4)?.try_into().unwrap();
        let offset = u32_at(data, record + 4)? as usize;
        let compressed = u32_at(data, record + 8)? as usize;
        let length = u32_at(data, record + 12)? as usize;
        if offset < directory_end
            || offset % 4 != 0
            || compressed > length
            || length > MAX_FONT_BYTES
        {
            return Err(invalid("invalid WOFF table extent"));
        }
        total = total
            .checked_add(rounded(length)?)
            .ok_or_else(|| invalid("font length overflow"))?;
        if total > MAX_FONT_BYTES {
            return Err(PdfError::Limit("expanded WOFF font exceeds 32 MiB".into()));
        }
        let source = extent(data, offset, compressed)?;
        ranges.push(offset..offset + compressed);
        let mut table = if compressed == length {
            source.to_vec()
        } else {
            let mut output = vec![
                0;
                length
                    .checked_add(1)
                    .ok_or_else(|| invalid("font length overflow"))?
            ];
            let mut decoder = flate2::Decompress::new(true);
            let status = decoder
                .decompress(source, &mut output, flate2::FlushDecompress::Finish)
                .map_err(|_| invalid("invalid WOFF zlib table"))?;
            if status != flate2::Status::StreamEnd
                || decoder.total_in() as usize != source.len()
                || decoder.total_out() as usize != length
            {
                return Err(invalid(
                    "WOFF decoded table length disagrees with its directory",
                ));
            }
            output.truncate(length);
            output
        };
        let expected_checksum = u32_at(data, record + 16)?;
        if &tag == b"head" && table.len() >= 12 {
            table[8..12].fill(0);
        }
        if sum(&table) != expected_checksum {
            return Err(invalid("WOFF table checksum mismatch"));
        }
        if tables.insert(tag, table).is_some() {
            return Err(invalid("duplicate WOFF table"));
        }
    }
    ranges.sort_by_key(|range| range.start);
    if ranges.windows(2).any(|r| r[0].end > r[1].start) {
        return Err(invalid("overlapping WOFF tables"));
    }
    if total != expected {
        return Err(invalid("WOFF totalSfntSize disagrees with its tables"));
    }
    // Metadata and private data are not font program data, but their declared extents must be valid.
    for (offset_field, length_field) in [(24, 28), (36, 40)] {
        let offset = u32_at(data, offset_field)? as usize;
        let length = u32_at(data, length_field)? as usize;
        if offset == 0 && length != 0 {
            return Err(invalid("invalid WOFF auxiliary block"));
        }
        if offset != 0 {
            extent(data, offset, length)?;
        }
    }
    tables.remove(b"DSIG");
    rebuild(flavor, tables)
}

fn base128(data: &[u8], cursor: &mut usize) -> Result<usize> {
    let mut value = 0usize;
    for index in 0..5 {
        let byte = *data
            .get(*cursor)
            .ok_or_else(|| invalid("truncated WOFF2 UIntBase128"))?;
        *cursor += 1;
        if index == 0 && byte == 0x80 {
            return Err(invalid("noncanonical WOFF2 UIntBase128"));
        }
        if value & 0xfe00_0000 != 0 {
            return Err(invalid("WOFF2 UIntBase128 overflow"));
        }
        value = (value << 7) | usize::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(invalid("WOFF2 UIntBase128 exceeds five bytes"))
}
fn woff2(data: &[u8], index: u32) -> Result<Vec<u8>> {
    use std::io::Read;
    if index != 0 {
        return Err(invalid("WOFF2 standalone wrapper has only face zero"));
    }
    if data.len() < 48 || u32_at(data, 8)? as usize != data.len() || u16_at(data, 14)? != 0 {
        return Err(invalid("invalid WOFF2 header length or reserved field"));
    }
    let flavor = extent(data, 4, 4)?;
    if flavor == b"ttcf" {
        return Err(PdfError::Unsupported(
            "WOFF2 collection directory requires decompression to TTC/OTC before face selection"
                .into(),
        ));
    }
    if !matches!(flavor, [0, 1, 0, 0] | b"OTTO") {
        return Err(invalid("unsupported WOFF2 sfnt flavor"));
    }
    let count = u16_at(data, 12)? as usize;
    if count == 0 || count > MAX_TABLES {
        return Err(invalid("invalid WOFF2 table count"));
    }
    let expected_sfnt = u32_at(data, 16)? as usize;
    if expected_sfnt > MAX_FONT_BYTES {
        return Err(PdfError::Limit("expanded WOFF2 font exceeds 32 MiB".into()));
    }
    let tags = [
        *b"cmap", *b"head", *b"hhea", *b"hmtx", *b"maxp", *b"name", *b"OS/2", *b"post", *b"cvt ",
        *b"fpgm", *b"glyf", *b"loca", *b"prep", *b"CFF ", *b"VORG", *b"EBDT", *b"EBLC", *b"gasp",
        *b"hdmx", *b"kern", *b"LTSH", *b"PCLT", *b"VDMX", *b"vhea", *b"vmtx", *b"BASE", *b"GDEF",
        *b"GPOS", *b"GSUB", *b"EBSC", *b"JSTF", *b"MATH", *b"CBDT", *b"CBLC", *b"COLR", *b"CPAL",
        *b"SVG ", *b"sbix", *b"acnt", *b"avar", *b"bdat", *b"bloc", *b"bsln", *b"cvar", *b"fdsc",
        *b"feat", *b"fmtx", *b"fvar", *b"gvar", *b"hsty", *b"just", *b"lcar", *b"mort", *b"morx",
        *b"opbd", *b"prop", *b"trak", *b"Zapf", *b"Silf", *b"Glat", *b"Gloc", *b"Feat", *b"Sill",
    ];
    let mut cursor = 48;
    let mut directory = vec![];
    let mut decoded_length = 0usize;
    let mut sfnt_length = 12 + count * 16;
    for _ in 0..count {
        let flag = *data
            .get(cursor)
            .ok_or_else(|| invalid("truncated WOFF2 directory"))?;
        cursor += 1;
        let tag = if flag & 63 == 63 {
            let tag = extent(data, cursor, 4)?.try_into().unwrap();
            cursor += 4;
            tag
        } else {
            tags[usize::from(flag & 63)]
        };
        let length = base128(data, &mut cursor)?;
        let version = flag >> 6;
        let transformed = if matches!(&tag, b"glyf" | b"loca") {
            version != 3
        } else {
            version != 0
        };
        if transformed {
            return Err(PdfError::Unsupported(format!("WOFF2 table '{}' uses transform version {}; supply a static TTF/OTF or WOFF1 program so reconstruction remains bounded", String::from_utf8_lossy(&tag), version)));
        }
        decoded_length = decoded_length
            .checked_add(length)
            .ok_or_else(|| invalid("WOFF2 decoded length overflow"))?;
        sfnt_length = sfnt_length
            .checked_add(rounded(length)?)
            .ok_or_else(|| invalid("WOFF2 sfnt length overflow"))?;
        if decoded_length > MAX_FONT_BYTES || sfnt_length > MAX_FONT_BYTES {
            return Err(PdfError::Limit("expanded WOFF2 font exceeds 32 MiB".into()));
        }
        directory.push((tag, length));
    }
    if sfnt_length != expected_sfnt {
        return Err(invalid("WOFF2 totalSfntSize disagrees with its tables"));
    }
    let compressed = u32_at(data, 20)? as usize;
    let source = extent(data, cursor, compressed)?;
    for (offset_field, length_field) in [(28, 32), (40, 44)] {
        let offset = u32_at(data, offset_field)? as usize;
        let length = u32_at(data, length_field)? as usize;
        if offset == 0 && length != 0 {
            return Err(invalid("invalid WOFF2 auxiliary block"));
        }
        if offset != 0 {
            if offset < cursor + compressed {
                return Err(invalid("WOFF2 auxiliary block overlaps compressed font"));
            }
            extent(data, offset, length)?;
        }
    }
    let mut output = Vec::with_capacity(decoded_length.min(1024 * 1024));
    let mut decoder = brotli_decompressor::Decompressor::new(source, 8192);
    decoder
        .by_ref()
        .take(decoded_length as u64 + 1)
        .read_to_end(&mut output)
        .map_err(|_| invalid("invalid WOFF2 Brotli stream"))?;
    if output.len() != decoded_length {
        return Err(invalid(
            "WOFF2 decompressed table length disagrees with its directory",
        ));
    }
    let mut tables = BTreeMap::new();
    let mut cursor = 0;
    for (tag, length) in directory {
        if tables
            .insert(tag, output[cursor..cursor + length].to_vec())
            .is_some()
        {
            return Err(invalid("duplicate WOFF2 table"));
        }
        cursor += length;
    }
    tables.remove(b"DSIG");
    rebuild(flavor, tables)
}

pub(crate) fn normalize(data: &[u8], index: u32) -> Result<Vec<u8>> {
    if data.len() > MAX_FONT_BYTES {
        return Err(PdfError::Limit("font container exceeds 32 MiB".into()));
    }
    match data.get(..4) {
        Some(b"wOFF") => woff1(data, index),
        Some(b"wOF2") => woff2(data, index),
        Some(b"ttcf") | Some(b"OTTO") | Some(b"true") | Some([0, 1, 0, 0]) => sfnt_face(data, index),
        _ => Err(PdfError::Unsupported("unrecognized font container; supported formats are TTF, CFF1 OpenType, TTC/OTC, WOFF1, and untransformed WOFF2".into())),
    }
}

pub(crate) fn validate_program(data: &[u8]) -> Result<()> {
    let face = ttf_parser::Face::parse(data, 0)
        .map_err(|_| invalid("invalid OpenType/TrueType font program"))?;
    validate_face(&face)
}
fn validate_face(face: &ttf_parser::Face<'_>) -> Result<()> {
    if face.tables().glyf.is_none() && face.tables().cff.is_none() {
        return Err(PdfError::Unsupported(if face.tables().cff2.is_some() {
            "CFF2 variable outlines require static CFF1 or glyf instantiation before PDF embedding"
        } else { "font has no supported glyf or CFF1 outline program" }.into()));
    }
    if !face.tables().cmap.is_some_and(|cmap| {
        cmap.subtables
            .into_iter()
            .any(|subtable| subtable.is_unicode())
    }) {
        return Err(PdfError::Unsupported(
            "font has no Unicode cmap for shaping new text".into(),
        ));
    }
    if let Some(table) = face.raw_face().table(ttf_parser::Tag::from_bytes(b"OS/2")) {
        if table.len() < 10 {
            return Err(invalid("truncated OS/2 embedding flags"));
        }
        let flags = u16_at(table, 8)?;
        if flags & (0x0002 | 0x0200) != 0 {
            return Err(PdfError::Unsupported(
                "font embedding flags prohibit outline embedding".into(),
            ));
        }
    }
    Ok(())
}

/// Extract one actual face as a standalone sfnt, validating outline format,
/// Unicode mapping availability and font embedding permissions. Container bytes
/// are never embedded directly in a PDF.
pub fn extract_font_face(data: &[u8], index: u32) -> Result<Vec<u8>> {
    let program = normalize(data, index)?;
    validate_program(&program)?;
    Ok(program)
}

pub fn inspect_font_container(data: &[u8]) -> Result<FontContainerInfo> {
    if data.len() > MAX_FONT_BYTES {
        return Err(PdfError::Limit("font container exceeds 32 MiB".into()));
    }
    let format = match data.get(..4) {
        Some(b"ttcf") => "collection",
        Some(b"OTTO") => "opentype_cff",
        Some(b"wOFF") => "woff1",
        Some(b"wOF2") => "woff2",
        Some(b"true") | Some([0, 1, 0, 0]) => "truetype",
        _ => return Err(PdfError::Unsupported("unrecognized font container".into())),
    };
    let count = if format == "collection" {
        u32_at(data, 8)?
    } else {
        1
    };
    if count == 0 || count as usize > MAX_FACES {
        return Err(PdfError::Limit("font collection face count".into()));
    }
    // Collection metadata uses zero-copy face views. Rebuilding every face
    // could amplify shared 32 MiB tables hundreds of times just for a chooser.
    let normalized;
    let program = if format == "collection" {
        data
    } else {
        normalized = normalize(data, 0)?;
        normalized.as_slice()
    };
    let mut faces = vec![];
    for index in 0..count {
        let face =
            ttf_parser::Face::parse(program, index).map_err(|_| invalid("invalid font face"))?;
        let family = super::face_name(&face, &[16, 1]).unwrap_or_else(|| "Unnamed font".into());
        let reason = validate_face(&face).err().map(|error| error.to_string());
        faces.push(FontFaceInfo {
            index,
            name: super::face_name(&face, &[4, 6]).unwrap_or_else(|| family.clone()),
            family,
            postscript_name: super::face_name(&face, &[6]),
            weight: face.weight().to_number(),
            italic: face.is_italic(),
            outlines: if face.tables().glyf.is_some() {
                "glyf"
            } else if face.tables().cff.is_some() {
                "cff1"
            } else if face.tables().cff2.is_some() {
                "cff2"
            } else {
                "unknown"
            }
            .into(),
            embeddable: reason.is_none(),
            reason,
        });
    }
    Ok(FontContainerInfo {
        format: format.into(),
        faces,
    })
}
