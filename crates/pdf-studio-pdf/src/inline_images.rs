//! Lossless inline-image parsing. Filter end markers determine encoded data
//! boundaries; an arbitrary whitespace-EI sequence inside pixels never does.
use crate::{error::invalid, PdfError, Result};
use lopdf::{
    content::{Content, Operation},
    Dictionary, Object, Stream,
};

fn space(byte: u8) -> bool {
    matches!(byte, 0 | 9 | 10 | 12 | 13 | 32)
}
fn delimiter(byte: u8) -> bool {
    space(byte)
        || matches!(
            byte,
            b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
        )
}
/// Returns a complete lexical token, skipping comments and protecting strings.
fn token(bytes: &[u8], cursor: &mut usize) -> Result<Option<(usize, usize)>> {
    while *cursor < bytes.len() {
        if space(bytes[*cursor]) {
            *cursor += 1;
            continue;
        }
        if bytes[*cursor] == b'%' {
            while *cursor < bytes.len() && !matches!(bytes[*cursor], b'\r' | b'\n') {
                *cursor += 1;
            }
            continue;
        }
        break;
    }
    if *cursor >= bytes.len() {
        return Ok(None);
    }
    let start = *cursor;
    *cursor += 1;
    match bytes[start] {
        b'(' => {
            let mut depth = 1usize;
            while *cursor < bytes.len() && depth > 0 {
                match bytes[*cursor] {
                    b'\\' => {
                        *cursor += 1;
                        if *cursor < bytes.len()
                            && bytes[*cursor] == b'\r'
                            && bytes.get(*cursor + 1) == Some(&b'\n')
                        {
                            *cursor += 1;
                        }
                    }
                    b'(' => {
                        depth += 1;
                        if depth > 64 {
                            return Err(invalid("inline content string nesting"));
                        }
                    }
                    b')' => depth -= 1,
                    _ => {}
                }
                *cursor += 1;
            }
            if depth != 0 {
                return Err(invalid("unterminated PDF content string"));
            }
        }
        b'<' if bytes.get(*cursor) != Some(&b'<') => {
            while *cursor < bytes.len() && bytes[*cursor] != b'>' {
                *cursor += 1;
            }
            if *cursor == bytes.len() {
                return Err(invalid("unterminated PDF hex string"));
            }
            *cursor += 1;
        }
        b'<' | b'>' if bytes.get(*cursor) == Some(&bytes[start]) => *cursor += 1,
        b'/' => {
            while *cursor < bytes.len() && !delimiter(bytes[*cursor]) {
                *cursor += 1;
            }
        }
        byte if delimiter(byte) => {}
        _ => {
            while *cursor < bytes.len() && !delimiter(bytes[*cursor]) {
                *cursor += 1;
            }
        }
    }
    Ok(Some((start, *cursor)))
}
fn get<'a>(dict: &'a Dictionary, short: &[u8], full: &[u8]) -> Option<&'a Object> {
    dict.get(full).or_else(|_| dict.get(short)).ok()
}
fn filters(dict: &Dictionary) -> Result<Vec<Vec<u8>>> {
    let Some(value) = get(dict, b"F", b"Filter") else {
        return Ok(vec![]);
    };
    let values: Vec<&Object> = match value {
        Object::Name(_) => vec![value],
        Object::Array(values) => values.iter().collect(),
        _ => return Err(invalid("inline Filter must be a name or name array")),
    };
    if values.is_empty() || values.len() > 8 {
        return Err(invalid("invalid inline filter chain length"));
    }
    values
        .into_iter()
        .map(|value| {
            Ok(match value.as_name()? {
                b"AHx" => b"ASCIIHexDecode".to_vec(),
                b"A85" => b"ASCII85Decode".to_vec(),
                b"LZW" => b"LZWDecode".to_vec(),
                b"Fl" => b"FlateDecode".to_vec(),
                b"RL" => b"RunLengthDecode".to_vec(),
                b"CCF" => b"CCITTFaxDecode".to_vec(),
                b"DCT" => b"DCTDecode".to_vec(),
                value => value.to_vec(),
            })
        })
        .collect()
}
fn raw_length(dict: &Dictionary) -> Result<Option<usize>> {
    let size = |short, full| -> Result<usize> {
        usize::try_from(
            get(dict, short, full)
                .ok_or_else(|| invalid("inline image dimensions missing"))?
                .as_i64()?,
        )
        .map_err(|_| invalid("invalid inline image dimensions"))
    };
    let width = size(b"W", b"Width")?;
    let height = size(b"H", b"Height")?;
    if width == 0 || height == 0 {
        return Err(invalid("inline image dimensions must be positive"));
    }
    let mask = get(dict, b"IM", b"ImageMask")
        .and_then(|v| v.as_bool().ok())
        .unwrap_or(false);
    let bpc = if mask {
        1
    } else {
        size(b"BPC", b"BitsPerComponent")?
    };
    if !matches!(bpc, 1 | 2 | 4 | 8 | 16) {
        return Err(invalid("invalid inline BitsPerComponent"));
    }
    let colors = if mask {
        1
    } else {
        match get(dict, b"CS", b"ColorSpace") {
            Some(Object::Name(value)) => match value.as_slice() {
                b"G" | b"Gray" | b"DeviceGray" => 1,
                b"RGB" | b"DeviceRGB" => 3,
                b"CMYK" | b"DeviceCMYK" => 4,
                _ => return Ok(None),
            },
            Some(Object::Array(values))
                if matches!(
                    values.first().and_then(|v| v.as_name().ok()),
                    Some(b"I" | b"Indexed")
                ) =>
            {
                1
            }
            _ => return Ok(None),
        }
    };
    width
        .checked_mul(colors)
        .and_then(|v| v.checked_mul(bpc))
        .and_then(|v| v.checked_add(7))
        .map(|v| v / 8)
        .and_then(|v| v.checked_mul(height))
        .map(Some)
        .ok_or_else(|| invalid("inline image dimensions overflow"))
}
fn jpeg_end(bytes: &[u8]) -> Result<usize> {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return Err(invalid("inline DCT data has no JPEG SOI"));
    }
    let mut index = 2;
    let mut entropy = false;
    while index < bytes.len() {
        if entropy {
            while index < bytes.len() && bytes[index] != 0xff {
                index += 1;
            }
        }
        if bytes.get(index) != Some(&0xff) {
            return Err(invalid("invalid inline JPEG marker"));
        }
        while bytes.get(index) == Some(&0xff) {
            index += 1;
        }
        let marker = *bytes
            .get(index)
            .ok_or_else(|| invalid("truncated inline JPEG marker"))?;
        index += 1;
        if entropy && (marker == 0 || (0xd0..=0xd7).contains(&marker)) {
            continue;
        }
        if marker == 0xd9 {
            return Ok(index);
        }
        if matches!(marker, 0 | 0xd8) {
            return Err(invalid("unexpected inline JPEG marker"));
        }
        if marker == 1 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        let length = bytes
            .get(index..index + 2)
            .ok_or_else(|| invalid("truncated inline JPEG segment"))?;
        let length = u16::from_be_bytes([length[0], length[1]]) as usize;
        if length < 2 || index + length > bytes.len() {
            return Err(invalid("invalid inline JPEG segment length"));
        }
        index += length;
        entropy = marker == 0xda;
    }
    Err(invalid("inline JPEG has no EOI marker"))
}
fn lzw_end(bytes: &[u8], dict: &Dictionary, limit: usize) -> Result<usize> {
    let parameters = get(dict, b"DP", b"DecodeParms")
        .and_then(|v| match v {
            Object::Array(v) => v.first(),
            other => Some(other),
        })
        .and_then(|v| v.as_dict().ok());
    let early = parameters
        .and_then(|p| p.get(b"EarlyChange").ok())
        .map(|v| v.as_i64())
        .transpose()?
        .unwrap_or(1);
    if !matches!(early, 0 | 1) {
        return Err(invalid("inline LZW EarlyChange must be zero or one"));
    }
    let mut lengths = [0usize; 4096];
    lengths[..256].fill(1);
    let mut next = 258usize;
    let mut bits = 9usize;
    let mut bit = 0usize;
    let mut previous = None;
    let mut output = 0usize;
    loop {
        if bit
            .checked_add(bits)
            .is_none_or(|end| end > bytes.len() * 8)
        {
            return Err(invalid("truncated inline LZW stream"));
        }
        let mut code = 0usize;
        for _ in 0..bits {
            code = (code << 1) | usize::from((bytes[bit / 8] >> (7 - bit % 8)) & 1);
            bit += 1;
        }
        if code == 257 {
            return Ok(bit.div_ceil(8));
        }
        if code == 256 {
            next = 258;
            bits = 9;
            previous = None;
            continue;
        }
        let length = if code < next {
            lengths[code]
        } else if code == next {
            previous
                .map(|length: usize| length + 1)
                .ok_or_else(|| invalid("invalid initial inline LZW code"))?
        } else {
            return Err(invalid("invalid inline LZW dictionary reference"));
        };
        if length == 0 {
            return Err(invalid("invalid inline LZW code"));
        }
        output = output
            .checked_add(length)
            .ok_or_else(|| PdfError::Limit("inline LZW decoded bytes".into()))?;
        if output > limit {
            return Err(PdfError::Limit("inline LZW decoded bytes".into()));
        }
        if let Some(previous) = previous {
            if next < 4096 {
                lengths[next] = previous + 1;
                next += 1;
                if bits < 12 && next + early as usize == 1usize << bits {
                    bits += 1;
                }
            }
        }
        previous = Some(length);
    }
}
fn filtered_length(bytes: &[u8], name: &[u8], dict: &Dictionary, limit: usize) -> Result<usize> {
    match name {
        b"FlateDecode" => {
            let mut decoder = flate2::Decompress::new(true); let mut output = [0; 8192];
            loop {
                let before_in = decoder.total_in(); let before_out = decoder.total_out();
                let status = decoder.decompress(&bytes[before_in as usize..], &mut output, flate2::FlushDecompress::None)
                    .map_err(|_| invalid("invalid inline Flate stream"))?;
                if decoder.total_out() > limit as u64 { return Err(PdfError::Limit("inline Flate decoded bytes".into())); }
                if status == flate2::Status::StreamEnd { return Ok(decoder.total_in() as usize); }
                if decoder.total_in() == before_in && decoder.total_out() == before_out { return Err(invalid("truncated inline Flate stream")); }
            }
        }
        b"ASCIIHexDecode" => {
            for (index, byte) in bytes.iter().copied().enumerate() {
                if byte == b'>' { return Ok(index + 1); }
                if !space(byte) && !byte.is_ascii_hexdigit() { return Err(invalid("invalid inline ASCIIHex data")); }
            }
            Err(invalid("inline ASCIIHex data has no end marker"))
        }
        b"ASCII85Decode" => {
            let mut group = 0usize;
            for (index, byte) in bytes.iter().copied().enumerate() {
                if byte == b'~' && bytes.get(index + 1) == Some(&b'>') {
                    if group == 1 { return Err(invalid("invalid final inline ASCII85 group")); }
                    return Ok(index + 2);
                }
                if space(byte) {continue;}
                if byte == b'z' && group == 0 {continue;}
                if !(b'!'..=b'u').contains(&byte) { return Err(invalid("invalid inline ASCII85 data")); }
                group = (group + 1) % 5;
            }
            Err(invalid("inline ASCII85 data has no end marker"))
        }
        b"RunLengthDecode" => {
            let mut index = 0usize; let mut expanded = 0usize;
            while let Some(&byte) = bytes.get(index) {
                index += 1;
                if byte == 128 { return Ok(index); }
                let count = if byte < 128 {usize::from(byte) + 1} else {257 - usize::from(byte)};
                expanded = expanded.saturating_add(count);
                if expanded > limit { return Err(PdfError::Limit("inline RunLength decoded bytes".into())); }
                index += if byte < 128 {count} else {1};
                if index > bytes.len() { return Err(invalid("truncated inline RunLength stream")); }
            }
            Err(invalid("inline RunLength data has no end marker"))
        }
        b"LZWDecode" => lzw_end(bytes, dict, limit),
        b"DCTDecode" => jpeg_end(bytes),
        b"CCITTFaxDecode" => Err(PdfError::Unsupported("inline image CCITT framing requires a fax bitstream decoder; promote through a PDF producer that supplies an Image XObject".into())),
        name => Err(PdfError::Unsupported(format!("inline filter '{}' has no verified deterministic stream framing", String::from_utf8_lossy(name)))),
    }
}

pub(super) fn decode(bytes: &[u8], limit: usize) -> Result<Content> {
    if bytes.len() > limit {
        return Err(PdfError::Limit("content stream bytes".into()));
    }
    let mut cursor = 0;
    let mut previous = 0;
    let mut operations = vec![];
    while let Some((start, end)) = token(bytes, &mut cursor)? {
        if &bytes[start..end] != b"BI" {
            continue;
        }
        operations.extend(Content::decode_strict(&bytes[previous..start])?.operations);
        let header = end;
        let (data_token_start, data_token_end) = loop {
            let next = token(bytes, &mut cursor)?
                .ok_or_else(|| invalid("inline image has no ID operator"))?;
            if next.1 - header > 64 * 1024 {
                return Err(PdfError::Limit("inline image dictionary bytes".into()));
            }
            if &bytes[next.0..next.1] == b"ID" {
                break next;
            }
        };
        let mut dictionary_bytes = b"<< ".to_vec();
        dictionary_bytes.extend_from_slice(&bytes[header..data_token_start]);
        dictionary_bytes.extend_from_slice(b" >> PSInlineDictionary");
        let parsed = Content::decode_strict(&dictionary_bytes)?;
        let mut dictionary = parsed
            .operations
            .first()
            .filter(|operation| parsed.operations.len() == 1 && operation.operands.len() == 1)
            .and_then(|operation| operation.operands.first())
            .ok_or_else(|| invalid("invalid inline image dictionary"))?
            .as_dict()?
            .clone();
        let Some(separator) = bytes
            .get(data_token_end)
            .copied()
            .filter(|byte| space(*byte))
        else {
            return Err(invalid(
                "inline ID must be followed by a whitespace separator",
            ));
        };
        let data_start = data_token_end
            + if separator == b'\r' && bytes.get(data_token_end + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
        let filters = filters(&dictionary)?;
        let length = if let Some(first) = filters.first() {
            filtered_length(&bytes[data_start..], first, &dictionary, limit)?
        } else if let Some(length) = raw_length(&dictionary)? {
            length
        } else {
            // Preserve the old parser's unsupported-image sentinel. It causes
            // edits to fail closed rather than losing unknown inline samples.
            return Ok(Content::decode_strict(bytes)?);
        };
        if length > limit {
            return Err(PdfError::Limit("inline image encoded bytes".into()));
        }
        let data_end = data_start
            .checked_add(length)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| invalid("truncated inline image samples"))?;
        if !bytes.get(data_end).copied().is_some_and(space) {
            return Err(invalid(
                "inline image data must be followed by whitespace and EI",
            ));
        }
        cursor = data_end;
        let (ei_start, ei_end) =
            token(bytes, &mut cursor)?.ok_or_else(|| invalid("inline image has no EI operator"))?;
        if &bytes[ei_start..ei_end] != b"EI" {
            return Err(invalid(
                "inline image end marker does not follow its filter boundary",
            ));
        }
        if !filters.is_empty() {
            dictionary.remove(b"F");
            dictionary.set(
                "Filter",
                if filters.len() == 1 {
                    Object::Name(filters[0].clone())
                } else {
                    Object::Array(filters.into_iter().map(Object::Name).collect())
                },
            );
        }
        operations.push(Operation::new(
            "BI",
            vec![Object::Stream(Stream::new(
                dictionary,
                bytes[data_start..data_end].to_vec(),
            ))],
        ));
        previous = ei_end;
    }
    operations.extend(Content::decode_strict(&bytes[previous..])?.operations);
    Ok(Content { operations })
}
