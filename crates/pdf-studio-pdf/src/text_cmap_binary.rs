//! Bounded Rust reader for the packed CMap format used by PDF.js.
//!
//! Format and delta rules are adapted from PDF.js `src/core/binary_cmap.js`.
//! Copyright 2014 Mozilla Foundation. Licensed under Apache-2.0; see
//! ../assets/PDFJS-Apache-2.0.txt. This Rust implementation adds checked reads,
//! entry/allocation limits, source-width validation, and malformed-input errors.
use super::*;

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}
impl<'a> Reader<'a> {
    fn byte(&mut self) -> Result<u8> {
        let value = *self
            .bytes
            .get(self.offset)
            .ok_or_else(|| invalid("truncated packed CMap"))?;
        self.offset += 1;
        Ok(value)
    }
    fn number(&mut self) -> Result<u128> {
        let mut value = 0u128;
        for _ in 0..19 {
            let byte = self.byte()?;
            value = value
                .checked_mul(128)
                .and_then(|n| n.checked_add(u128::from(byte & 127)))
                .ok_or_else(|| invalid("packed CMap integer overflow"))?;
            if byte & 128 == 0 {
                return Ok(value);
            }
        }
        Err(invalid("packed CMap integer is too long"))
    }
    fn small(&mut self) -> Result<u32> {
        u32::try_from(self.number()?).map_err(|_| invalid("packed CMap integer exceeds 32 bits"))
    }
    fn signed(&mut self) -> Result<i64> {
        let value = self.small()?;
        Ok(if value & 1 == 0 {
            i64::from(value >> 1)
        } else {
            -i64::from(value >> 1) - 1
        })
    }
    fn fixed(&mut self, length: usize) -> Result<u128> {
        let mut value = 0u128;
        for _ in 0..length {
            value = (value << 8) | u128::from(self.byte()?);
        }
        Ok(value)
    }
    fn delta(&mut self, length: usize) -> Result<u128> {
        let value = self.number()?;
        if value > mask(length) {
            return Err(invalid("packed CMap delta exceeds its byte width"));
        }
        Ok(value)
    }
    fn signed_delta(&mut self, length: usize) -> Result<u128> {
        let value = self.delta(length)?;
        Ok((value >> 1) ^ if value & 1 == 1 { mask(length) } else { 0 })
    }
    fn string(&mut self) -> Result<String> {
        let count = self.small()? as usize;
        if count > 4096 {
            return Err(PdfError::Limit("packed CMap metadata string".into()));
        }
        let mut units = Vec::with_capacity(count);
        for _ in 0..count {
            units.push(
                u16::try_from(self.small()?).map_err(|_| invalid("invalid packed CMap string"))?,
            );
        }
        String::from_utf16(&units).map_err(|_| invalid("invalid packed CMap metadata Unicode"))
    }
}
fn mask(length: usize) -> u128 {
    if length == 16 {
        u128::MAX
    } else {
        (1u128 << (length * 8)) - 1
    }
}
fn add(a: u128, b: u128, length: usize) -> u128 {
    a.wrapping_add(b) & mask(length)
}
fn source(first: u128, last: u128, length: usize) -> Result<CodeRange> {
    if length == 0 || length > 4 || first > last || last > u128::from(u32::MAX) {
        return Err(invalid("invalid packed CMap source range"));
    }
    Ok(CodeRange {
        length,
        first: first as u32,
        last: last as u32,
    })
}
fn unicode_value(value: u128, length: usize) -> Result<Vec<u8>> {
    let bytes = value.to_be_bytes()[16 - length..].to_vec();
    unicode(&bytes)?;
    Ok(bytes)
}
fn cid(value: i64, span: u32) -> Result<u32> {
    let value = u32::try_from(value).map_err(|_| invalid("negative packed CMap CID"))?;
    if u64::from(value) + u64::from(span) > 65535 {
        return Err(invalid("packed CMap CID exceeds 65535"));
    }
    Ok(value)
}

pub(super) fn parse(bytes: &[u8], limit: usize) -> Result<PdfCMap> {
    if bytes.len() > limit {
        return Err(PdfError::Limit("packed CMap bytes".into()));
    }
    let mut reader = Reader { bytes, offset: 0 };
    let header = reader.byte()?;
    if header > 5 {
        return Err(invalid("unsupported packed CMap header"));
    }
    let mut output = PdfCMap {
        vertical: header & 1 == 1,
        mode_explicit: true,
        ..PdfCMap::default()
    };
    let mut entries = 0usize;
    while reader.offset < bytes.len() {
        let tag = reader.byte()?;
        let kind = tag >> 5;
        if kind == 7 {
            match tag & 31 {
                0 => {
                    reader.string()?;
                }
                1 => {
                    let name = reader.string()?;
                    resources::validate_name(&name)?;
                    if output.base_name.replace(name).is_some() {
                        return Err(invalid("multiple packed usecmap declarations"));
                    }
                }
                _ => return Err(invalid("unknown packed CMap metadata record")),
            }
            continue;
        }
        if kind > 5 {
            return Err(invalid("unknown packed CMap record type"));
        }
        let sequence = tag & 16 != 0;
        let length = usize::from(tag & 15) + 1;
        if kind < 4 && length > 4 {
            return Err(invalid("packed CMap source code exceeds four bytes"));
        }
        if kind >= 4 && length % 2 != 0 {
            return Err(invalid("packed ToUnicode destination is not UTF-16BE"));
        }
        let count = reader.small()? as usize;
        entries = entries
            .checked_add(count)
            .ok_or_else(|| PdfError::Limit("packed CMap entries".into()))?;
        if count == 0 || entries > MAX_ENTRIES {
            return Err(PdfError::Limit("packed CMap entries".into()));
        }
        let source_length = if kind >= 4 { 2 } else { length };
        let mut first = reader.fixed(source_length)?;
        let mut last = first;
        let mut previous_cid = 0i64;
        let mut previous_unicode = 0u128;
        for index in 0..count {
            if index > 0 {
                first = last
                    .checked_add(1)
                    .filter(|n| *n <= mask(source_length))
                    .ok_or_else(|| invalid("packed CMap source overflow"))?;
                if !sequence || kind <= 1 {
                    first = first
                        .checked_add(reader.delta(source_length)?)
                        .filter(|n| *n <= mask(source_length))
                        .ok_or_else(|| invalid("packed CMap source delta overflow"))?;
                }
            }
            last = first;
            if matches!(kind, 0 | 1 | 3 | 5) {
                last = first
                    .checked_add(reader.delta(source_length)?)
                    .filter(|n| *n <= mask(source_length))
                    .ok_or_else(|| invalid("packed CMap range overflow"))?;
            }
            let range = source(first, last, source_length)?;
            if kind == 0 {
                if (0..range.length)
                    .any(|i| byte(range.first, range.length, i) > byte(range.last, range.length, i))
                {
                    return Err(invalid(
                        "descending byte component in packed CMap codespace",
                    ));
                }
                output.spaces.push(range);
                continue;
            }
            let target = match kind {
                1 => Mapping::Notdef(cid(i64::from(reader.small()?), 0)?),
                2 => {
                    previous_cid = if index == 0 {
                        i64::from(reader.small()?)
                    } else {
                        previous_cid + 1 + reader.signed()?
                    };
                    Mapping::Cid(cid(previous_cid, 0)?)
                }
                3 => Mapping::Cid(cid(i64::from(reader.small()?), range.last - range.first)?),
                4 => {
                    previous_unicode = if index == 0 {
                        reader.fixed(length)?
                    } else {
                        add(
                            add(previous_unicode, 1, length),
                            reader.signed_delta(length)?,
                            length,
                        )
                    };
                    Mapping::Unicode(unicode_value(previous_unicode, length)?)
                }
                5 => {
                    let bytes = unicode_value(reader.fixed(length)?, length)?;
                    increment(&bytes, range.last - range.first)?;
                    Mapping::Unicode(bytes)
                }
                _ => unreachable!(),
            };
            output.mappings.push(MapRange {
                source: range,
                target,
            });
        }
    }
    output.validate_spaces()?;
    Ok(output)
}
