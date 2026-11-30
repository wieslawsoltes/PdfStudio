//! CFF1 ROS extraction for the PDF CIDSystemInfo declaration.
use crate::{error::invalid, Result};
use lopdf::{dictionary, Dictionary, Object};
fn read_offset(bytes: &[u8], cursor: &mut usize, width: usize) -> Result<usize> {
    if !(1..=4).contains(&width) {
        return Err(invalid("invalid CFF INDEX offset width"));
    }
    let source = bytes
        .get(*cursor..*cursor + width)
        .ok_or_else(|| invalid("truncated CFF INDEX"))?;
    *cursor += width;
    Ok(source
        .iter()
        .fold(0usize, |value, byte| (value << 8) | usize::from(*byte)))
}
fn index<'a>(bytes: &'a [u8], cursor: &mut usize) -> Result<Vec<&'a [u8]>> {
    let count = read_offset(bytes, cursor, 2)?;
    if count == 0 {
        return Ok(vec![]);
    }
    let width = read_offset(bytes, cursor, 1)?;
    let mut offsets = Vec::with_capacity(count + 1);
    for _ in 0..=count {
        offsets.push(read_offset(bytes, cursor, width)?);
    }
    if offsets[0] != 1 || offsets.windows(2).any(|w| w[0] > w[1]) {
        return Err(invalid("invalid CFF INDEX offsets"));
    }
    let base = *cursor;
    let end = base
        .checked_add(offsets[count] - 1)
        .ok_or_else(|| invalid("CFF INDEX extent overflow"))?;
    if end > bytes.len() {
        return Err(invalid("CFF INDEX exceeds font data"));
    }
    *cursor = end;
    Ok(offsets
        .windows(2)
        .map(|w| &bytes[base + w[0] - 1..base + w[1] - 1])
        .collect())
}
pub(super) fn cid_system_info(face: &ttf_parser::Face<'_>) -> Result<Dictionary> {
    let identity = || dictionary! {"Registry"=>Object::string_literal("Adobe"),"Ordering"=>Object::string_literal("Identity"),"Supplement"=>0};
    if face
        .tables()
        .cff
        .as_ref()
        .and_then(|cff| cff.glyph_cid(ttf_parser::GlyphId(0)))
        .is_none()
    {
        return Ok(identity());
    }
    let bytes = face
        .raw_face()
        .table(ttf_parser::Tag::from_bytes(b"CFF "))
        .ok_or_else(|| invalid("missing CFF program"))?;
    let mut cursor = usize::from(
        *bytes
            .get(2)
            .ok_or_else(|| invalid("truncated CFF header"))?,
    );
    index(bytes, &mut cursor)?;
    let tops = index(bytes, &mut cursor)?;
    let top = tops
        .first()
        .ok_or_else(|| invalid("missing CFF top dictionary"))?;
    let strings = index(bytes, &mut cursor)?;
    let mut cursor = 0usize;
    let mut operands: Vec<Option<i32>> = vec![];
    while cursor < top.len() {
        let byte = top[cursor];
        cursor += 1;
        let value = match byte {
            32..=246 => Some(i32::from(byte) - 139),
            247..=250 => {
                Some((i32::from(byte) - 247) * 256 + read_offset(top, &mut cursor, 1)? as i32 + 108)
            }
            251..=254 => Some(
                -(i32::from(byte) - 251) * 256 - read_offset(top, &mut cursor, 1)? as i32 - 108,
            ),
            28 => Some(read_offset(top, &mut cursor, 2)? as u16 as i16 as i32),
            29 => Some(read_offset(top, &mut cursor, 4)? as u32 as i32),
            30 => {
                loop {
                    let nibble = read_offset(top, &mut cursor, 1)?;
                    if nibble & 15 == 15 || nibble >> 4 == 15 {
                        break;
                    }
                }
                None
            }
            255 => {
                read_offset(top, &mut cursor, 4)?;
                None
            }
            _ => {
                let operator = if byte == 12 {
                    1200 + read_offset(top, &mut cursor, 1)?
                } else {
                    usize::from(byte)
                };
                if operator == 1230 {
                    if operands.len() != 3 {
                        return Err(invalid("invalid CFF ROS operands"));
                    }
                    let values = operands
                        .iter()
                        .map(|value| {
                            value
                                .filter(|value| *value >= 0)
                                .ok_or_else(|| invalid("invalid CFF ROS string identifier"))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    let string = |sid: i32| -> Result<Vec<u8>> {
                        if (sid as usize) < STANDARD_STRINGS.len() {
                            Ok(STANDARD_STRINGS[sid as usize].as_bytes().to_vec())
                        } else {
                            strings
                                .get(sid as usize - STANDARD_STRINGS.len())
                                .map(|bytes| bytes.to_vec())
                                .ok_or_else(|| {
                                    invalid("CFF ROS string index exceeds its String INDEX")
                                })
                        }
                    };
                    return Ok(
                        dictionary! {"Registry"=>Object::string_literal(string(values[0])?),"Ordering"=>Object::string_literal(string(values[1])?),"Supplement"=>i64::from(values[2])},
                    );
                }
                operands.clear();
                continue;
            }
        };
        operands.push(value);
        if operands.len() > 48 {
            return Err(invalid("CFF DICT operand stack exceeds 48 entries"));
        }
    }
    Err(invalid("CID-keyed CFF program has no ROS declaration"))
}
// Adobe Technical Note #5176, Appendix A: standard String IDs.
const STANDARD_STRINGS: &[&str] = &[
    ".notdef",
    "space",
    "exclam",
    "quotedbl",
    "numbersign",
    "dollar",
    "percent",
    "ampersand",
    "quoteright",
    "parenleft",
    "parenright",
    "asterisk",
    "plus",
    "comma",
    "hyphen",
    "period",
    "slash",
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "colon",
    "semicolon",
    "less",
    "equal",
    "greater",
    "question",
    "at",
    "A",
    "B",
    "C",
    "D",
    "E",
    "F",
    "G",
    "H",
    "I",
    "J",
    "K",
    "L",
    "M",
    "N",
    "O",
    "P",
    "Q",
    "R",
    "S",
    "T",
    "U",
    "V",
    "W",
    "X",
    "Y",
    "Z",
    "bracketleft",
    "backslash",
    "bracketright",
    "asciicircum",
    "underscore",
    "quoteleft",
    "a",
    "b",
    "c",
    "d",
    "e",
    "f",
    "g",
    "h",
    "i",
    "j",
    "k",
    "l",
    "m",
    "n",
    "o",
    "p",
    "q",
    "r",
    "s",
    "t",
    "u",
    "v",
    "w",
    "x",
    "y",
    "z",
    "braceleft",
    "bar",
    "braceright",
    "asciitilde",
    "exclamdown",
    "cent",
    "sterling",
    "fraction",
    "yen",
    "florin",
    "section",
    "currency",
    "quotesingle",
    "quotedblleft",
    "guillemotleft",
    "guilsinglleft",
    "guilsinglright",
    "fi",
    "fl",
    "endash",
    "dagger",
    "daggerdbl",
    "periodcentered",
    "paragraph",
    "bullet",
    "quotesinglbase",
    "quotedblbase",
    "quotedblright",
    "guillemotright",
    "ellipsis",
    "perthousand",
    "questiondown",
    "grave",
    "acute",
    "circumflex",
    "tilde",
    "macron",
    "breve",
    "dotaccent",
    "dieresis",
    "ring",
    "cedilla",
    "hungarumlaut",
    "ogonek",
    "caron",
    "emdash",
    "AE",
    "ordfeminine",
    "Lslash",
    "Oslash",
    "OE",
    "ordmasculine",
    "ae",
    "dotlessi",
    "lslash",
    "oslash",
    "oe",
    "germandbls",
    "onesuperior",
    "logicalnot",
    "mu",
    "trademark",
    "Eth",
    "onehalf",
    "plusminus",
    "Thorn",
    "onequarter",
    "divide",
    "brokenbar",
    "degree",
    "thorn",
    "threequarters",
    "twosuperior",
    "registered",
    "minus",
    "eth",
    "multiply",
    "threesuperior",
    "copyright",
    "Aacute",
    "Acircumflex",
    "Adieresis",
    "Agrave",
    "Aring",
    "Atilde",
    "Ccedilla",
    "Eacute",
    "Ecircumflex",
    "Edieresis",
    "Egrave",
    "Iacute",
    "Icircumflex",
    "Idieresis",
    "Igrave",
    "Ntilde",
    "Oacute",
    "Ocircumflex",
    "Odieresis",
    "Ograve",
    "Otilde",
    "Scaron",
    "Uacute",
    "Ucircumflex",
    "Udieresis",
    "Ugrave",
    "Yacute",
    "Ydieresis",
    "Zcaron",
    "aacute",
    "acircumflex",
    "adieresis",
    "agrave",
    "aring",
    "atilde",
    "ccedilla",
    "eacute",
    "ecircumflex",
    "edieresis",
    "egrave",
    "iacute",
    "icircumflex",
    "idieresis",
    "igrave",
    "ntilde",
    "oacute",
    "ocircumflex",
    "odieresis",
    "ograve",
    "otilde",
    "scaron",
    "uacute",
    "ucircumflex",
    "udieresis",
    "ugrave",
    "yacute",
    "ydieresis",
    "zcaron",
    "exclamsmall",
    "Hungarumlautsmall",
    "dollaroldstyle",
    "dollarsuperior",
    "ampersandsmall",
    "Acutesmall",
    "parenleftsuperior",
    "parenrightsuperior",
    "twodotenleader",
    "onedotenleader",
    "zerooldstyle",
    "oneoldstyle",
    "twooldstyle",
    "threeoldstyle",
    "fouroldstyle",
    "fiveoldstyle",
    "sixoldstyle",
    "sevenoldstyle",
    "eightoldstyle",
    "nineoldstyle",
    "commasuperior",
    "threequartersemdash",
    "periodsuperior",
    "questionsmall",
    "asuperior",
    "bsuperior",
    "centsuperior",
    "dsuperior",
    "esuperior",
    "isuperior",
    "lsuperior",
    "msuperior",
    "nsuperior",
    "osuperior",
    "rsuperior",
    "ssuperior",
    "tsuperior",
    "ff",
    "ffi",
    "ffl",
    "parenleftinferior",
    "parenrightinferior",
    "Circumflexsmall",
    "hyphensuperior",
    "Gravesmall",
    "Asmall",
    "Bsmall",
    "Csmall",
    "Dsmall",
    "Esmall",
    "Fsmall",
    "Gsmall",
    "Hsmall",
    "Ismall",
    "Jsmall",
    "Ksmall",
    "Lsmall",
    "Msmall",
    "Nsmall",
    "Osmall",
    "Psmall",
    "Qsmall",
    "Rsmall",
    "Ssmall",
    "Tsmall",
    "Usmall",
    "Vsmall",
    "Wsmall",
    "Xsmall",
    "Ysmall",
    "Zsmall",
    "colonmonetary",
    "onefitted",
    "rupiah",
    "Tildesmall",
    "exclamdownsmall",
    "centoldstyle",
    "Lslashsmall",
    "Scaronsmall",
    "Zcaronsmall",
    "Dieresissmall",
    "Brevesmall",
    "Caronsmall",
    "Dotaccentsmall",
    "Macronsmall",
    "figuredash",
    "hypheninferior",
    "Ogoneksmall",
    "Ringsmall",
    "Cedillasmall",
    "questiondownsmall",
    "oneeighth",
    "threeeighths",
    "fiveeighths",
    "seveneighths",
    "onethird",
    "twothirds",
    "zerosuperior",
    "foursuperior",
    "fivesuperior",
    "sixsuperior",
    "sevensuperior",
    "eightsuperior",
    "ninesuperior",
    "zeroinferior",
    "oneinferior",
    "twoinferior",
    "threeinferior",
    "fourinferior",
    "fiveinferior",
    "sixinferior",
    "seveninferior",
    "eightinferior",
    "nineinferior",
    "centinferior",
    "dollarinferior",
    "periodinferior",
    "commainferior",
    "Agravesmall",
    "Aacutesmall",
    "Acircumflexsmall",
    "Atildesmall",
    "Adieresissmall",
    "Aringsmall",
    "AEsmall",
    "Ccedillasmall",
    "Egravesmall",
    "Eacutesmall",
    "Ecircumflexsmall",
    "Edieresissmall",
    "Igravesmall",
    "Iacutesmall",
    "Icircumflexsmall",
    "Idieresissmall",
    "Ethsmall",
    "Ntildesmall",
    "Ogravesmall",
    "Oacutesmall",
    "Ocircumflexsmall",
    "Otildesmall",
    "Odieresissmall",
    "OEsmall",
    "Oslashsmall",
    "Ugravesmall",
    "Uacutesmall",
    "Ucircumflexsmall",
    "Udieresissmall",
    "Yacutesmall",
    "Thornsmall",
    "Ydieresissmall",
    "001.000",
    "001.001",
    "001.002",
    "001.003",
    "Black",
    "Bold",
    "Book",
    "Light",
    "Medium",
    "Regular",
    "Roman",
    "Semibold",
];
