//! Bounded PDF CMap decoding. Character codes are segmented by declared
//! codespaces before CID and ToUnicode lookup; Unicode is never guessed from a CID.
use crate::{error::invalid, util, PdfError, Result};
use lopdf::{dictionary, Dictionary, Document, Object, Stream};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::Arc,
};

#[path = "text_cmap_binary.rs"]
mod binary;
#[path = "text_cmap_resources.rs"]
mod resources;
use resources::validate_name;
pub use resources::CMapRegistry;

const MAX_ENTRIES: usize = 100_000;
#[derive(Clone, Debug)]
struct CodeRange {
    length: usize,
    first: u32,
    last: u32,
}
#[derive(Clone, Debug)]
enum Mapping {
    Unicode(Vec<u8>),
    UnicodeArray(Vec<Vec<u8>>),
    Cid(u32),
    Notdef(u32),
}
#[derive(Clone, Debug)]
struct MapRange {
    source: CodeRange,
    target: Mapping,
}
#[derive(Debug, Default)]
struct Indexes {
    cid: [BTreeMap<u32, (u32, usize)>; 4],
    notdef: [BTreeMap<u32, (u32, usize)>; 4],
    unicode: [BTreeMap<u32, (u32, usize)>; 4],
}

#[derive(Clone, Debug, Default)]
pub struct PdfCMap {
    spaces: Vec<CodeRange>,
    mappings: Vec<MapRange>,
    vertical: bool,
    mode_explicit: bool,
    identity: bool,
    base_name: Option<String>,
    indexes: Option<Arc<Indexes>>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PdfCharacterCode {
    pub value: u32,
    pub length: usize,
}

#[derive(Clone, Debug)]
enum Token {
    Hex(Vec<u8>),
    Name(String),
    Word(String),
    Number(i64),
    Open,
    Close,
}
fn tokenize(bytes: &[u8], limit: usize) -> Result<Vec<Token>> {
    if bytes.len() > limit {
        return Err(PdfError::Limit("CMap bytes".into()));
    }
    let mut tokens = vec![];
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte.is_ascii_whitespace() || byte == 0 {
            i += 1;
            continue;
        }
        if byte == b'%' {
            while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1
            }
            continue;
        }
        if tokens.len() >= MAX_ENTRIES * 8 {
            return Err(PdfError::Limit("CMap token count".into()));
        }
        match byte {
            b'<' if bytes.get(i + 1) != Some(&b'<') => {
                i += 1;
                let mut digits = vec![];
                while i < bytes.len() && bytes[i] != b'>' {
                    if !bytes[i].is_ascii_whitespace() {
                        let n = (bytes[i] as char)
                            .to_digit(16)
                            .ok_or_else(|| invalid("invalid CMap hex digit"))?;
                        digits.push(n as u8);
                    }
                    i += 1;
                    if digits.len() > 8192 {
                        return Err(PdfError::Limit("CMap hex string".into()));
                    }
                }
                if i == bytes.len() {
                    return Err(invalid("unterminated CMap hex string"));
                }
                i += 1;
                if digits.len() % 2 != 0 {
                    digits.push(0)
                }
                tokens.push(Token::Hex(
                    digits
                        .chunks_exact(2)
                        .map(|pair| pair[0] * 16 + pair[1])
                        .collect(),
                ));
            }
            b'[' => {
                tokens.push(Token::Open);
                i += 1
            }
            b']' => {
                tokens.push(Token::Close);
                i += 1
            }
            b'(' => {
                // Literal strings occur in CIDSystemInfo and are not executable.
                i += 1;
                let mut depth = 1usize;
                while i < bytes.len() && depth > 0 {
                    match bytes[i] {
                        b'\\' => i += 1,
                        b'(' => {
                            depth += 1;
                            if depth > 32 {
                                return Err(invalid("CMap string nesting"));
                            }
                        }
                        b')' => depth -= 1,
                        _ => {}
                    }
                    i += 1;
                }
                if depth != 0 {
                    return Err(invalid("unterminated CMap literal string"));
                }
                tokens.push(Token::Word("literal".into()));
            }
            b'<' | b'>' => {
                let ch = byte;
                i += 1;
                if bytes.get(i) == Some(&ch) {
                    i += 1
                }
                tokens.push(Token::Word("dictionary".into()));
            }
            _ => {
                let start = i;
                i += 1;
                while i < bytes.len()
                    && !bytes[i].is_ascii_whitespace()
                    && !b"[]<>()/%".contains(&bytes[i])
                {
                    i += 1
                }
                let word = String::from_utf8(bytes[start..i].to_vec())
                    .map_err(|_| invalid("CMap tokens must be ASCII"))?;
                if byte == b'/' {
                    tokens.push(Token::Name(word[1..].to_owned()))
                } else if let Ok(number) = word.parse() {
                    tokens.push(Token::Number(number))
                } else {
                    tokens.push(Token::Word(word))
                }
            }
        }
    }
    Ok(tokens)
}
fn byte(value: u32, length: usize, index: usize) -> u8 {
    (value >> (8 * (length - index - 1))) as u8
}
fn code(bytes: &[u8]) -> Result<(usize, u32)> {
    if bytes.is_empty() || bytes.len() > 4 {
        return Err(invalid("CMap source codes must contain one to four bytes"));
    }
    Ok((
        bytes.len(),
        bytes
            .iter()
            .fold(0, |value, byte| (value << 8) | u32::from(*byte)),
    ))
}
fn hex(tokens: &[Token], index: &mut usize) -> Result<Vec<u8>> {
    let Some(Token::Hex(bytes)) = tokens.get(*index) else {
        return Err(invalid("CMap mapping expects a hex string"));
    };
    *index += 1;
    Ok(bytes.clone())
}
fn integer(tokens: &[Token], index: &mut usize) -> Result<u32> {
    let Some(Token::Number(value)) = tokens.get(*index) else {
        return Err(invalid("CMap mapping expects an integer"));
    };
    *index += 1;
    u32::try_from(*value).map_err(|_| invalid("CMap mapping value is negative or too large"))
}
fn range(first: Vec<u8>, last: Vec<u8>) -> Result<CodeRange> {
    let (length, first) = code(&first)?;
    let (other, last) = code(&last)?;
    if length != other || first > last {
        return Err(invalid("invalid CMap source range"));
    }
    Ok(CodeRange {
        length,
        first,
        last,
    })
}
fn unicode(bytes: &[u8]) -> Result<String> {
    if bytes.len() % 2 != 0 {
        return Err(invalid("ToUnicode destination is not UTF-16BE"));
    }
    let units = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
        .collect::<Vec<_>>();
    String::from_utf16(&units)
        .map_err(|_| invalid("ToUnicode destination contains an unpaired surrogate"))
}
fn increment(base: &[u8], delta: u32) -> Result<Vec<u8>> {
    let mut bytes = base.to_vec();
    let mut carry = u64::from(delta);
    for byte in bytes.iter_mut().rev() {
        let value = u64::from(*byte) + (carry & 255);
        *byte = value as u8;
        carry = (carry >> 8) + (value >> 8);
    }
    if carry != 0 {
        return Err(invalid("ToUnicode range overflows its destination string"));
    }
    Ok(bytes)
}

impl PdfCMap {
    pub fn identity(vertical: bool) -> Self {
        Self {
            spaces: vec![CodeRange {
                length: 2,
                first: 0,
                last: 65535,
            }],
            mappings: vec![],
            vertical,
            mode_explicit: true,
            identity: true,
            base_name: None,
            indexes: None,
        }
    }
    pub fn parse(bytes: &[u8], limit: usize) -> Result<Self> {
        CMapRegistry::default().parse(bytes, limit)
    }
    fn parse_raw(bytes: &[u8], limit: usize) -> Result<Self> {
        let tokens = tokenize(bytes, limit)?;
        let mut output = Self::default();
        let mut i = 0;
        let mut entries = 0usize;
        while i < tokens.len() {
            if matches!(&tokens[i],Token::Name(name) if name=="WMode") {
                if let Some(Token::Number(value)) = tokens.get(i + 1) {
                    if !matches!(*value, 0 | 1) {
                        return Err(invalid("CMap WMode must be zero or one"));
                    }
                    output.vertical = *value == 1;
                    output.mode_explicit = true;
                }
            }
            if matches!(&tokens[i],Token::Word(word) if word=="usecmap") {
                let Some(Token::Name(name)) = i.checked_sub(1).and_then(|index| tokens.get(index))
                else {
                    return Err(invalid("usecmap requires a name"));
                };
                validate_name(name)?;
                if output.base_name.replace(name.clone()).is_some() {
                    return Err(invalid("CMap contains more than one usecmap"));
                }
            }
            let kind = match &tokens[i] {
                Token::Word(word)
                    if matches!(
                        word.as_str(),
                        "begincodespacerange"
                            | "beginbfchar"
                            | "beginbfrange"
                            | "begincidchar"
                            | "begincidrange"
                            | "beginnotdefchar"
                            | "beginnotdefrange"
                    ) =>
                {
                    word.clone()
                }
                _ => {
                    i += 1;
                    continue;
                }
            };
            let Some(Token::Number(count)) = i.checked_sub(1).and_then(|index| tokens.get(index))
            else {
                return Err(invalid("CMap section has no count"));
            };
            let count =
                usize::try_from(*count).map_err(|_| invalid("negative CMap entry count"))?;
            entries = entries
                .checked_add(count)
                .ok_or_else(|| PdfError::Limit("CMap entries".into()))?;
            if entries > MAX_ENTRIES {
                return Err(PdfError::Limit("CMap entries".into()));
            }
            i += 1;
            for _ in 0..count {
                let first = hex(&tokens, &mut i)?;
                let source = if kind.ends_with("range") {
                    range(first, hex(&tokens, &mut i)?)?
                } else {
                    range(first.clone(), first)?
                };
                if kind == "begincodespacerange" {
                    if (0..source.length).any(|index| {
                        byte(source.first, source.length, index)
                            > byte(source.last, source.length, index)
                    }) {
                        return Err(invalid("descending byte component in CMap codespace"));
                    }
                    output.spaces.push(source);
                    continue;
                }
                let target = if kind.contains("cid") || kind.contains("notdef") {
                    let value = integer(&tokens, &mut i)?;
                    if value > 65535
                        || (!kind.contains("notdef")
                            && u64::from(value) + u64::from(source.last - source.first) > 65535)
                    {
                        return Err(invalid("CMap CID exceeds 65535"));
                    }
                    if kind.contains("notdef") {
                        Mapping::Notdef(value)
                    } else {
                        Mapping::Cid(value)
                    }
                } else if matches!(tokens.get(i), Some(Token::Open)) {
                    i += 1;
                    let count = u64::from(source.last - source.first) + 1;
                    if count > MAX_ENTRIES as u64 {
                        return Err(PdfError::Limit("ToUnicode array entries".into()));
                    }
                    entries = entries
                        .checked_add(count as usize)
                        .ok_or_else(|| PdfError::Limit("ToUnicode array entries".into()))?;
                    if entries > MAX_ENTRIES {
                        return Err(PdfError::Limit("ToUnicode array entries".into()));
                    }
                    let mut values = Vec::with_capacity(count as usize);
                    for _ in 0..count {
                        let value = hex(&tokens, &mut i)?;
                        unicode(&value)?;
                        values.push(value)
                    }
                    if !matches!(tokens.get(i), Some(Token::Close)) {
                        return Err(invalid(
                            "ToUnicode range array length does not match its source range",
                        ));
                    }
                    i += 1;
                    Mapping::UnicodeArray(values)
                } else {
                    let value = hex(&tokens, &mut i)?;
                    unicode(&value)?;
                    increment(&value, source.last - source.first)?;
                    Mapping::Unicode(value)
                };
                output.mappings.push(MapRange { source, target });
            }
            let end = kind.replacen("begin", "end", 1);
            if !matches!(tokens.get(i),Some(Token::Word(word)) if *word==end) {
                return Err(invalid(format!("CMap section must end with {end}")));
            }
            i += 1;
        }
        output.validate_spaces()?;
        Ok(output)
    }
    fn validate_spaces(&self) -> Result<()> {
        if self.spaces.len() > 256 {
            return Err(PdfError::Limit("CMap codespace count".into()));
        }
        for (index, a) in self.spaces.iter().enumerate() {
            for b in self.spaces.iter().skip(index + 1) {
                if (0..a.length.min(b.length)).all(|index| {
                    byte(a.first, a.length, index) <= byte(b.last, b.length, index)
                        && byte(b.first, b.length, index) <= byte(a.last, a.length, index)
                }) {
                    return Err(invalid("overlapping or ambiguous CMap codespaces"));
                }
            }
        }
        Ok(())
    }
    fn inherit(&mut self, base: Self) {
        self.indexes = None;
        if self.spaces.is_empty() {
            self.spaces = base.spaces
        }
        let mut maps = base.mappings;
        maps.append(&mut self.mappings);
        self.mappings = maps;
        self.identity |= base.identity;
        if !self.mode_explicit {
            self.vertical = base.vertical;
        }
    }
    fn decoded_size(&self) -> usize {
        self.spaces
            .capacity()
            .saturating_mul(std::mem::size_of::<CodeRange>())
            .saturating_add(
                self.mappings
                    .capacity()
                    .saturating_mul(std::mem::size_of::<MapRange>()),
            )
            .saturating_add(
                self.mappings
                    .iter()
                    .map(|mapping| match &mapping.target {
                        Mapping::Unicode(bytes) => bytes.capacity(),
                        Mapping::UnicodeArray(array) => array
                            .capacity()
                            .saturating_mul(std::mem::size_of::<Vec<u8>>())
                            .saturating_add(array.iter().map(Vec::capacity).sum::<usize>()),
                        _ => 0,
                    })
                    .sum::<usize>(),
            )
    }
    fn index(&mut self) {
        fn insert(map: &mut BTreeMap<u32, (u32, usize)>, first: u32, last: u32, index: usize) {
            if let Some((&start, &(end, previous))) = map.range(..=first).next_back() {
                if end >= first {
                    map.remove(&start);
                    if start < first {
                        map.insert(start, (first - 1, previous));
                    }
                    if end > last {
                        map.insert(last + 1, (end, previous));
                    }
                }
            }
            let overlapping = map
                .range(first..=last)
                .map(|(&start, &(end, previous))| (start, end, previous))
                .collect::<Vec<_>>();
            for (start, end, previous) in overlapping {
                map.remove(&start);
                if end > last {
                    map.insert(last + 1, (end, previous));
                }
            }
            map.insert(first, (last, index));
        }
        let mut indexes = Indexes::default();
        for (index, mapping) in self.mappings.iter().enumerate() {
            let target = match &mapping.target {
                Mapping::Cid(_) => &mut indexes.cid,
                Mapping::Notdef(_) => &mut indexes.notdef,
                _ => &mut indexes.unicode,
            };
            insert(
                &mut target[mapping.source.length - 1],
                mapping.source.first,
                mapping.source.last,
                index,
            );
        }
        self.indexes = Some(Arc::new(indexes));
    }
    fn indexed<'a>(
        &'a self,
        index: &[BTreeMap<u32, (u32, usize)>; 4],
        code: &PdfCharacterCode,
    ) -> Option<&'a MapRange> {
        if !(1..=4).contains(&code.length) {
            return None;
        }
        let (_, &(end, entry)) = index[code.length - 1].range(..=code.value).next_back()?;
        (code.value <= end).then(|| &self.mappings[entry])
    }
    pub fn writing_mode(&self) -> u8 {
        u8::from(self.vertical)
    }
    pub fn decode_codes(&self, bytes: &[u8]) -> Result<Vec<PdfCharacterCode>> {
        if self.spaces.is_empty() {
            return Err(invalid("CMap has no codespace ranges"));
        }
        let mut result = vec![];
        let mut index = 0;
        while index < bytes.len() {
            let mut value = 0u32;
            let mut found = None;
            for length in 1..=4 {
                let Some(next_byte) = bytes.get(index + length - 1) else {
                    break;
                };
                value = (value << 8) | u32::from(*next_byte);
                if self.spaces.iter().any(|space| {
                    space.length == length
                        && (0..length).all(|index| {
                            byte(space.first, length, index) <= byte(value, length, index)
                                && byte(value, length, index) <= byte(space.last, length, index)
                        })
                }) {
                    found = Some(PdfCharacterCode { value, length });
                    break;
                }
            }
            let item =
                found.ok_or_else(|| invalid("character bytes do not match the CMap codespace"))?;
            index += item.length;
            result.push(item);
            if result.len() > 1_000_000 {
                return Err(PdfError::Limit("decoded glyph count".into()));
            }
        }
        Ok(result)
    }
    pub fn cid(&self, code: &PdfCharacterCode) -> Option<u32> {
        if let Some(indexes) = &self.indexes {
            if let Some(mapping) = self.indexed(&indexes.cid, code) {
                if let Mapping::Cid(first) = mapping.target {
                    return first.checked_add(code.value - mapping.source.first);
                }
            }
            if self.identity && code.length == 2 && code.value <= 65535 {
                return Some(code.value);
            }
            if let Some(mapping) = self.indexed(&indexes.notdef, code) {
                if let Mapping::Notdef(value) = mapping.target {
                    return Some(value);
                }
            }
            return None;
        }
        self.mappings
            .iter()
            .rev()
            .find_map(|mapping| {
                let range = &mapping.source;
                if range.length == code.length
                    && range.first <= code.value
                    && code.value <= range.last
                {
                    if let Mapping::Cid(first) = mapping.target {
                        return first.checked_add(code.value - range.first);
                    }
                }
                None
            })
            .or_else(|| {
                (self.identity && code.length == 2 && code.value <= 65535).then_some(code.value)
            })
            .or_else(|| {
                self.mappings.iter().rev().find_map(|mapping| {
                    let range = &mapping.source;
                    if range.length == code.length
                        && range.first <= code.value
                        && code.value <= range.last
                    {
                        if let Mapping::Notdef(cid) = mapping.target {
                            return Some(cid);
                        }
                    }
                    None
                })
            })
    }
    pub fn unicode(&self, code: &PdfCharacterCode) -> Result<Option<String>> {
        if let Some(indexes) = &self.indexes {
            let Some(mapping) = self.indexed(&indexes.unicode, code) else {
                return Ok(None);
            };
            return match &mapping.target {
                Mapping::Unicode(first) => Ok(Some(unicode(&increment(
                    first,
                    code.value - mapping.source.first,
                )?)?)),
                Mapping::UnicodeArray(array) => Ok(Some(unicode(
                    &array[(code.value - mapping.source.first) as usize],
                )?)),
                _ => unreachable!(),
            };
        }
        for mapping in self.mappings.iter().rev() {
            let range = &mapping.source;
            if range.length != code.length || code.value < range.first || code.value > range.last {
                continue;
            }
            return match &mapping.target {
                Mapping::Unicode(first) => {
                    Ok(Some(unicode(&increment(first, code.value - range.first)?)?))
                }
                Mapping::UnicodeArray(array) => {
                    Ok(Some(unicode(&array[(code.value - range.first) as usize])?))
                }
                Mapping::Cid(_) | Mapping::Notdef(_) => continue,
            };
        }
        Ok(None)
    }
}

fn pdf_cmap(
    doc: &Document,
    object: &Object,
    limit: usize,
    seen: &mut HashSet<(u32, u16)>,
    depth: usize,
    registry: &CMapRegistry,
) -> Result<PdfCMap> {
    if depth > 16 {
        return Err(PdfError::Limit("CMap inheritance depth".into()));
    }
    if let Ok(id) = object.as_reference() {
        if !seen.insert(id) {
            return Err(invalid("cyclic CMap inheritance"));
        }
    }
    let result = match util::resolve(doc, object)? {
        Object::Name(name) if name == b"Identity-H" => Ok(PdfCMap::identity(false)),
        Object::Name(name) if name == b"Identity-V" => Ok(PdfCMap::identity(true)),
        Object::Name(name) => registry.get(&String::from_utf8_lossy(name)),
        Object::Stream(stream) => {
            let bytes = stream.get_plain_content_with_limit(limit)?;
            let mut cmap = registry.parse(&bytes, limit)?;
            if let Ok(base) = stream.dict.get(b"UseCMap") {
                cmap.inherit(pdf_cmap(
                    doc,
                    base,
                    limit.saturating_sub(bytes.len()),
                    seen,
                    depth + 1,
                    registry,
                )?)
            }
            if let Ok(mode) = stream.dict.get(b"WMode") {
                let mode = util::resolve(doc, mode)?.as_i64()?;
                if !matches!(mode, 0 | 1) {
                    return Err(invalid("CMap WMode must be zero or one"));
                }
                cmap.vertical = mode == 1;
                cmap.mode_explicit = true;
            }
            cmap.index();
            Ok(cmap)
        }
        _ => Err(invalid(
            "font CMap must be a stream or a supported predefined name",
        )),
    };
    if let Ok(id) = object.as_reference() {
        seen.remove(&id);
    }
    result
}

#[derive(Clone, Debug)]
pub(crate) struct DecodedGlyph {
    pub code: u32,
    pub cid: u32,
    pub text: Option<String>,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    pub vertical: Option<[f32; 3]>,
    pub word_space: bool,
    pub exact: bool,
}
#[derive(Clone)]
pub(crate) struct FontDecoder {
    encoding: Option<PdfCMap>,
    unicode: Option<PdfCMap>,
    unicode_by_cid: Option<PdfCMap>,
    simple: Vec<Option<String>>,
    widths: Vec<(u32, u32, Vec<f32>)>,
    vertical_widths: Vec<(u32, u32, Vec<[f32; 3]>)>,
    default_width: f32,
    default_vertical: [f32; 2],
    ascent: f32,
    descent: f32,
    base: Vec<u8>,
    vertical: bool,
    simple_first: u32,
    simple_widths: Vec<f32>,
    type3: bool,
}
fn number(doc: &Document, dictionary: &Dictionary, key: &[u8], fallback: f32) -> Result<f32> {
    match dictionary.get(key) {
        Ok(value) => util::number(util::resolve(doc, value)?),
        Err(_) => Ok(fallback),
    }
}
fn cid_value(doc: &Document, value: &Object) -> Result<u32> {
    let value = util::resolve(doc, value)?.as_i64()?;
    if !(0..=65535).contains(&value) {
        return Err(invalid("CID width index must be between zero and 65535"));
    }
    Ok(value as u32)
}
impl FontDecoder {
    pub(crate) fn new(doc: &Document, font: &Dictionary, limit: usize) -> Result<Self> {
        Self::with_registry(doc, font, limit, &CMapRegistry::default())
    }
    pub(crate) fn with_registry(
        doc: &Document,
        font: &Dictionary,
        limit: usize,
        registry: &CMapRegistry,
    ) -> Result<Self> {
        let composite = font.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Type0");
        let metrics = if composite {
            let array = util::resolve(doc, font.get(b"DescendantFonts")?)?.as_array()?;
            util::dict(
                doc,
                array
                    .first()
                    .ok_or_else(|| invalid("empty descendant font"))?,
            )?
        } else {
            font
        };
        let descriptor = metrics
            .get(b"FontDescriptor")
            .ok()
            .map(|value| util::dict(doc, value))
            .transpose()?;
        let unicode = font
            .get(b"ToUnicode")
            .ok()
            .map(|value| pdf_cmap(doc, value, limit, &mut HashSet::new(), 0, registry))
            .transpose()?;
        let encoding = if composite {
            Some(pdf_cmap(
                doc,
                font.get(b"Encoding")?,
                limit,
                &mut HashSet::new(),
                0,
                registry,
            )?)
        } else {
            None
        };
        let vertical = encoding
            .as_ref()
            .is_some_and(|cmap| cmap.writing_mode() == 1);
        let unicode_by_cid = if composite && unicode.is_none() {
            resources::collection_name(doc, font)?
                .map(|name| registry.get(&name))
                .transpose()?
        } else {
            None
        };
        let simple = if composite || unicode.is_some() {
            vec![]
        } else {
            let encoding = font.get_font_encoding_with_limit(doc, limit)?;
            (0..=255u8)
                .map(|byte| Document::decode_text(&encoding, &[byte]).ok())
                .collect()
        };
        let mut widths = vec![];
        let mut vertical_widths = vec![];
        if composite {
            for (key, is_vertical) in [(b"W".as_slice(), false), (b"W2".as_slice(), true)] {
                if let Ok(value) = metrics.get(key) {
                    let array = util::resolve(doc, value)?.as_array()?;
                    let mut i = 0;
                    let mut entries = 0usize;
                    while i < array.len() {
                        let first = cid_value(doc, &array[i])?;
                        i += 1;
                        let next = util::resolve(
                            doc,
                            array
                                .get(i)
                                .ok_or_else(|| invalid("truncated CID widths"))?,
                        )?;
                        i += 1;
                        let (last, numbers) = if let Object::Array(values) = next {
                            let stride = if is_vertical { 3 } else { 1 };
                            if values.is_empty() || values.len() % stride != 0 {
                                return Err(invalid("invalid CID width array"));
                            }
                            let last = first
                                .checked_add((values.len() / stride - 1) as u32)
                                .filter(|v| *v <= 65535)
                                .ok_or_else(|| invalid("CID width range overflow"))?;
                            let numbers = values
                                .iter()
                                .map(|v| util::number(util::resolve(doc, v)?))
                                .collect::<Result<Vec<_>>>()?;
                            (last, numbers)
                        } else {
                            let last = cid_value(doc, next)?;
                            if last < first {
                                return Err(invalid("descending CID width range"));
                            }
                            let count = if is_vertical { 3 } else { 1 };
                            let mut values = vec![];
                            for _ in 0..count {
                                values.push(util::number(util::resolve(
                                    doc,
                                    array
                                        .get(i)
                                        .ok_or_else(|| invalid("truncated CID widths"))?,
                                )?)?);
                                i += 1;
                            }
                            (last, values)
                        };
                        entries += numbers.len();
                        if entries > MAX_ENTRIES * 3 {
                            return Err(PdfError::Limit("font metrics entries".into()));
                        }
                        if is_vertical {
                            vertical_widths.push((
                                first,
                                last,
                                numbers
                                    .chunks_exact(3)
                                    .map(|v| [v[0] / 1000., v[1] / 1000., v[2] / 1000.])
                                    .collect(),
                            ))
                        } else {
                            widths.push((
                                first,
                                last,
                                numbers.iter().map(|value| *value / 1000.).collect(),
                            ))
                        }
                    }
                }
            }
        }
        let default_vertical = if let Ok(value) = metrics.get(b"DW2") {
            let values = util::resolve(doc, value)?.as_array()?;
            if values.len() != 2 {
                return Err(invalid("DW2 must contain two numbers"));
            }
            [
                util::number(util::resolve(doc, &values[0])?)? / 1000.,
                util::number(util::resolve(doc, &values[1])?)? / 1000.,
            ]
        } else {
            [0.88, -1.]
        };
        let simple_widths = if composite {
            vec![]
        } else if let Ok(values) = metrics.get(b"Widths") {
            util::resolve(doc, values)?
                .as_array()?
                .iter()
                .map(|value| Ok(util::number(util::resolve(doc, value)?)? / 1000.))
                .collect::<Result<Vec<_>>>()?
        } else {
            vec![]
        };
        let simple_first = number(doc, metrics, b"FirstChar", 0.)? as u32;
        let default_width = if composite {
            number(doc, metrics, b"DW", 1000.)? / 1000.
        } else {
            descriptor
                .map(|d| number(doc, d, b"MissingWidth", 1000.))
                .transpose()?
                .unwrap_or(1000.)
                / 1000.
        };
        Ok(Self {
            encoding,
            unicode,
            unicode_by_cid,
            simple,
            widths,
            vertical_widths,
            default_width,
            default_vertical,
            ascent: descriptor
                .map(|d| number(doc, d, b"Ascent", 1000.))
                .transpose()?
                .unwrap_or(1000.)
                / 1000.,
            descent: descriptor
                .map(|d| number(doc, d, b"Descent", -250.))
                .transpose()?
                .unwrap_or(-250.)
                / 1000.,
            base: font
                .get(b"BaseFont")
                .and_then(Object::as_name)
                .unwrap_or(b"")
                .to_vec(),
            vertical,
            simple_first,
            simple_widths,
            type3: font.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Type3"),
        })
    }
    pub(crate) fn vertical(&self) -> bool {
        self.vertical
    }
    pub(crate) fn decode(&self, bytes: &[u8]) -> Result<Vec<DecodedGlyph>> {
        let codes = if let Some(cmap) = &self.encoding {
            cmap.decode_codes(bytes)?
        } else {
            bytes
                .iter()
                .map(|byte| PdfCharacterCode {
                    value: u32::from(*byte),
                    length: 1,
                })
                .collect()
        };
        let mut output = Vec::with_capacity(codes.len());
        for code in codes {
            let cid = if let Some(cmap) = &self.encoding {
                cmap.cid(&code).ok_or_else(|| {
                    PdfError::Unsupported(
                        "CMap has no exact CID mapping for a used character code".into(),
                    )
                })?
            } else {
                code.value
            };
            let text = if let Some(cmap) = &self.unicode {
                cmap.unicode(&code)?
            } else if let Some(cmap) = &self.unicode_by_cid {
                cmap.unicode(&PdfCharacterCode {
                    value: cid,
                    length: 2,
                })?
            } else if self.encoding.is_none() {
                self.simple.get(code.value as usize).cloned().flatten()
            } else {
                None
            };
            let mut exact = !self.type3;
            let width = if self.encoding.is_some() {
                self.widths
                    .iter()
                    .rev()
                    .find(|(first, last, _)| *first <= cid && cid <= *last)
                    .map(|(first, _, values)| {
                        values[if values.len() == 1 {
                            0
                        } else {
                            (cid - first) as usize
                        }]
                    })
                    .unwrap_or(self.default_width)
            } else if !self.simple_widths.is_empty() {
                cid.checked_sub(self.simple_first)
                    .and_then(|index| self.simple_widths.get(index as usize))
                    .copied()
                    .unwrap_or(self.default_width)
            } else if let Some(width) = text.as_ref().and_then(|text| {
                let mut chars = text.chars();
                let first = chars.next()?;
                if chars.next().is_none() {
                    crate::standard_metrics::width(&self.base, first)
                } else {
                    None
                }
            }) {
                width
            } else {
                exact = false;
                self.default_width
            };
            let vertical = self.vertical.then(|| {
                self.vertical_widths
                    .iter()
                    .rev()
                    .find(|(first, last, _)| *first <= cid && cid <= *last)
                    .map(|(first, _, values)| {
                        values[if values.len() == 1 {
                            0
                        } else {
                            (cid - first) as usize
                        }]
                    })
                    .unwrap_or([
                        self.default_vertical[1],
                        width / 2.,
                        self.default_vertical[0],
                    ])
            });
            output.push(DecodedGlyph {
                code: code.value,
                cid,
                text,
                width,
                ascent: self.ascent,
                descent: self.descent,
                vertical,
                word_space: code.length == 1 && code.value == 32,
                exact,
            });
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codespace_segments_before_unicode_lookup() {
        let cmap=PdfCMap::parse(b"2 begincodespacerange <00> <7F> <8100> <81FF> endcodespacerange 2 begincidchar <41> 3 <8141> 70 endcidchar 2 beginbfchar <41> <0041> <8141> <D83DDE00> endbfchar",4096).unwrap();
        let codes = cmap.decode_codes(&[0x41, 0x81, 0x41]).unwrap();
        assert_eq!(
            codes.iter().map(|code| code.length).collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(cmap.cid(&codes[1]), Some(70));
        assert_eq!(cmap.unicode(&codes[1]).unwrap().as_deref(), Some("😀"));
        assert!(cmap.decode_codes(&[0x81]).is_err());
    }
    #[test]
    fn ranges_and_multi_scalar_destinations() {
        let cmap=PdfCMap::parse(b"1 begincodespacerange <0000> <FFFF> endcodespacerange 2 beginbfrange <0001> <0003> <0061> <0010> <0011> [<00660069> <006500301>] endbfrange",4096);
        assert!(cmap.is_err());
        let cmap=PdfCMap::parse(b"1 begincodespacerange <0000> <FFFF> endcodespacerange 2 beginbfrange <0001> <0003> <0061> <0010> <0011> [<00660069> <00650301>] endbfrange",4096).unwrap();
        assert_eq!(
            cmap.unicode(&PdfCharacterCode {
                value: 3,
                length: 2
            })
            .unwrap()
            .as_deref(),
            Some("c")
        );
        assert_eq!(
            cmap.unicode(&PdfCharacterCode {
                value: 16,
                length: 2
            })
            .unwrap()
            .as_deref(),
            Some("fi")
        );
        assert_eq!(
            cmap.unicode(&PdfCharacterCode {
                value: 17,
                length: 2
            })
            .unwrap()
            .as_deref(),
            Some("e\u{301}")
        );
    }
    #[test]
    fn malformed_cmaps_are_rejected() {
        for bytes in [
            b"-1 beginbfchar endbfchar".as_slice(),
            b"1 beginbfchar <01> <D800> endbfchar",
            b"1 begincidrange <00> <FF> 65535 endcidrange",
            b"1 beginbfrange <00> <01> [<0041>] endbfrange",
            b"1 begincodespacerange <0000> <FF> endcodespacerange",
            b"1 beginbfchar <01> <0041>",
        ]
        .iter()
        {
            assert!(PdfCMap::parse(bytes, 4096).is_err(), "{:?}", bytes)
        }
        assert!(PdfCMap::parse(b"long", 2).is_err());
    }
}
