use crate::{
    error::invalid,
    font::{self, FontState},
    util, Color, EditOutcome, ImageInfo, ImagePlacement, PdfError, Point, Rect, Result, TextRun,
};
use lopdf::{
    content::{Content, Operation},
    dictionary, Dictionary, Document, Object, ObjectId, Stream, StringFormat,
};

#[path = "inline_images.rs"]
mod inline_images;

pub(crate) fn decode_bytes(bytes: &[u8], limit: usize) -> Result<Content> {
    inline_images::decode(bytes, limit)
}

/// Decode every content stream against one cumulative budget. Unlike convenience
/// extractors, this never treats failed decompression as raw PDF operators.
pub(crate) fn decode(doc: &Document, page: ObjectId, limit: usize) -> Result<Content> {
    fn collect(
        doc: &Document,
        object: &Object,
        output: &mut Vec<u8>,
        limit: usize,
        depth: usize,
    ) -> Result<()> {
        if depth >= util::MAX_DEPTH {
            return Err(invalid("content array nesting is too deep"));
        }
        match util::resolve(doc, object)? {
            Object::Stream(stream) => {
                let remaining = limit
                    .checked_sub(output.len())
                    .ok_or_else(|| PdfError::Limit("page stream bytes".into()))?;
                output.extend(stream.get_plain_content_with_limit(remaining)?);
                if output.len() == limit {
                    return Err(PdfError::Limit("page stream bytes".into()));
                }
                output.push(b'\n');
            }
            Object::Array(streams) => {
                for stream in streams {
                    collect(doc, stream, output, limit, depth + 1)?;
                }
            }
            _ => return Err(invalid("Contents must be a stream or array of streams")),
        }
        Ok(())
    }
    let mut bytes = vec![];
    if let Ok(contents) = doc.get_dictionary(page)?.get(b"Contents") {
        collect(doc, contents, &mut bytes, limit, 0)?;
    }
    decode_bytes(&bytes, limit)
}

struct RunLocation {
    operation: usize,
    operand: usize,
    array_item: Option<usize>,
}

fn runs(
    doc: &Document,
    page: ObjectId,
    content: &Content,
    limit: usize,
    cmaps: &crate::text_cmap::CMapRegistry,
) -> Result<Vec<(TextRun, RunLocation)>> {
    let resources = util::page_resources(doc, page)?;
    let fonts = resources
        .get(b"Font")
        .ok()
        .map(|value| util::dict(doc, value))
        .transpose()?;
    let unparsed_image = content
        .operations
        .iter()
        .any(|op| op.operator == "BI" && !matches!(op.operands.as_slice(), [Object::Stream(_)]));
    let mut current: Option<(Vec<u8>, f32)> = None;
    let mut stack = vec![];
    let mut result = vec![];
    let mut decoders = std::collections::BTreeMap::new();
    for (operation_index, operation) in content.operations.iter().enumerate() {
        match operation.operator.as_str() {
            "q" => stack.push(current.clone()),
            "Q" => {
                current = stack
                    .pop()
                    .ok_or_else(|| invalid("unbalanced graphics-state restore"))?;
            }
            "Tf" => {
                if let [name, size] = operation.operands.as_slice() {
                    current = Some((name.as_name()?.to_vec(), util::number(size)?));
                } else {
                    return Err(invalid("Tf must have a font name and size"));
                }
            }
            "Tj" | "TJ" | "'" | "\"" => {
                let (font, size) = current
                    .as_ref()
                    .map(|(name, size)| (Some(name), Some(*size)))
                    .unwrap_or((None, None));
                let font_dict = font
                    .and_then(|name| fonts.and_then(|fonts| fonts.get(name).ok()))
                    .map(|value| util::dict(doc, value))
                    .transpose()?;
                let editable_font = font_dict.is_some_and(can_edit_font);
                if let (Some(name), Some(dictionary)) = (font, font_dict) {
                    if !decoders.contains_key(name) {
                        decoders.insert(
                            name.clone(),
                            crate::text_cmap::FontDecoder::with_registry(
                                doc, dictionary, limit, cmaps,
                            ),
                        );
                    }
                }
                let slots = if operation.operator == "TJ" {
                    let values = operation
                        .operands
                        .first()
                        .ok_or_else(|| invalid("TJ has no array"))?
                        .as_array()?;
                    values
                        .iter()
                        .enumerate()
                        .filter_map(|(index, value)| {
                            if let Object::String(bytes, _) = value {
                                Some((0, Some(index), bytes.as_slice()))
                            } else {
                                None
                            }
                        })
                        .collect::<Vec<_>>()
                } else {
                    let operand = if operation.operator == "\"" { 2 } else { 0 };
                    let value = operation
                        .operands
                        .get(operand)
                        .ok_or_else(|| invalid("text-show operation has no string"))?;
                    vec![(operand, None, value.as_str()?)]
                };
                for (operand, array_item, bytes) in slots {
                    let text = if editable_font {
                        bytes
                            .iter()
                            .copied()
                            .map(font::win_ansi_decode)
                            .collect::<Option<String>>()
                    } else {
                        font.and_then(|name| decoders.get(name))
                            .and_then(|decoder| decoder.as_ref().ok())
                            .and_then(|decoder| decoder.decode(bytes).ok())
                            .and_then(|glyphs| {
                                glyphs
                                    .into_iter()
                                    .map(|glyph| glyph.text)
                                    .collect::<Option<String>>()
                            })
                    };
                    let reason = if unparsed_image {
                        Some("page contains an inline image the parser cannot round-trip".into())
                    } else if !editable_font {
                        Some("replacement currently requires a Standard 14 font with explicit WinAnsiEncoding, no embedded program and no ToUnicode remapping".into())
                    } else if text.is_none() {
                        Some("run contains unsupported WinAnsi character codes".into())
                    } else {
                        None
                    };
                    result.push((
                        TextRun {
                            index: result.len(),
                            operator: operation.operator.clone(),
                            font: font.map(|name| String::from_utf8_lossy(name).into_owned()),
                            font_size: size,
                            text,
                            editable: reason.is_none(),
                            unsupported_reason: reason,
                        },
                        RunLocation {
                            operation: operation_index,
                            operand,
                            array_item,
                        },
                    ));
                }
            }
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(invalid("unbalanced graphics-state save"));
    }
    Ok(result)
}

fn can_edit_font(font: &Dictionary) -> bool {
    if font.has(b"ToUnicode") || font.has(b"FontDescriptor") {
        return false;
    }
    if font.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Type1")
        || font.get(b"Encoding").and_then(Object::as_name).ok() != Some(b"WinAnsiEncoding")
    {
        return false;
    }
    matches!(
        font.get(b"BaseFont").and_then(Object::as_name).ok(),
        Some(
            b"Helvetica"
                | b"Helvetica-Bold"
                | b"Helvetica-Oblique"
                | b"Helvetica-BoldOblique"
                | b"Times-Roman"
                | b"Times-Bold"
                | b"Times-Italic"
                | b"Times-BoldItalic"
                | b"Courier"
                | b"Courier-Bold"
                | b"Courier-Oblique"
                | b"Courier-BoldOblique"
        )
    )
}

pub(crate) fn inspect(
    doc: &Document,
    page: ObjectId,
    limit: usize,
    cmaps: &crate::text_cmap::CMapRegistry,
) -> Result<Vec<TextRun>> {
    let content = decode(doc, page, limit)?;
    Ok(runs(doc, page, &content, limit, cmaps)?
        .into_iter()
        .map(|(run, _)| run)
        .collect())
}

pub(crate) fn replace(
    doc: &mut Document,
    page: ObjectId,
    index: usize,
    expected: &str,
    text: &str,
    limit: usize,
) -> Result<EditOutcome> {
    util::validate_text(text)?;
    let mut content = decode(doc, page, limit)?;
    let locations = runs(
        doc,
        page,
        &content,
        limit,
        &crate::text_cmap::CMapRegistry::default(),
    )?;
    let (run, location) = locations
        .get(index)
        .ok_or_else(|| PdfError::NotFound(format!("text run {index}")))?;
    if !run.editable {
        return Err(PdfError::Unsupported(
            run.unsupported_reason.clone().unwrap_or_default(),
        ));
    }
    if run.text.as_deref() != Some(expected) {
        return Err(PdfError::Conflict(
            "text run no longer matches expected_text".into(),
        ));
    }
    let bytes = text
        .chars()
        .map(|character| {
            font::win_ansi_encode(character).ok_or_else(|| {
                PdfError::Unsupported(format!(
                    "U+{:04X} is not representable by this run's WinAnsi font",
                    character as u32
                ))
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let operand = &mut content.operations[location.operation].operands[location.operand];
    let string = if let Some(index) = location.array_item {
        &mut operand.as_array_mut()?[index]
    } else {
        operand
    };
    *string = Object::String(bytes, StringFormat::Hexadecimal);
    let data = content.encode()?;
    if data.len() > limit {
        return Err(PdfError::Limit("modified page stream bytes".into()));
    }
    // Allocate a new stream even for a single existing Contents reference. A
    // shared stream on another page must not change as a side effect of this edit.
    let stream = doc.add_object(Stream::new(Dictionary::new(), data));
    doc.get_dictionary_mut(page)?.set("Contents", stream);
    Ok(EditOutcome{object_ids:vec![],object_id:Some(stream.into()),warnings:vec!["Text replacement preserves the existing text position and kerning operators. It does not reflow paragraphs; changed glyph advances can move subsequent text.".into()]})
}

pub(crate) fn append_isolated(
    doc: &mut Document,
    page: ObjectId,
    data: Vec<u8>,
) -> Result<ObjectId> {
    let original = doc.get_dictionary(page)?.get(b"Contents").ok().cloned();
    let mut contents = vec![];
    if let Some(original) = original {
        let prefix = doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
        contents.push(prefix.into());
        match util::resolve(doc, &original)? {
            Object::Array(values) => contents.extend(values.clone()),
            Object::Stream(_) => contents.push(original),
            _ => return Err(invalid("invalid Contents object")),
        }
        let suffix = doc.add_object(Stream::new(Dictionary::new(), b"\nQ\n".to_vec()));
        contents.push(suffix.into());
    }
    let id = doc.add_object(Stream::new(Dictionary::new(), data));
    contents.push(id.into());
    doc.get_dictionary_mut(page)?.set("Contents", contents);
    Ok(id)
}

pub(crate) fn add_text(
    doc: &mut Document,
    fonts: &mut FontState,
    page: ObjectId,
    at: Point,
    text: &str,
    size: f32,
    color: Color,
) -> Result<EditOutcome> {
    if at.iter().any(|n| !n.is_finite() || n.abs() > 10_000_000.)
        || !size.is_finite()
        || !(1.0..=1000.).contains(&size)
    {
        return Err(invalid("invalid text position or size"));
    }
    util::validate_color(color)?;
    util::validate_text(text)?;
    let text = text
        .replace('\t', "    ")
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let font = font::prepare(doc, fonts, &text)?;
    let name = util::add_resource(doc, page, b"Font", "PSF", font.id)?;
    let mut operations = vec![
        Operation::new("q", vec![]),
        Operation::new("rg", color.iter().copied().map(Object::Real).collect()),
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec![Object::Name(name), size.into()]),
    ];
    for (line_index, line) in text.split('\n').enumerate() {
        operations.push(Operation::new(
            "Tm",
            vec![
                1.into(),
                0.into(),
                0.into(),
                1.into(),
                at[0].into(),
                (at[1] - line_index as f32 * size * 1.2).into(),
            ],
        ));
        operations.push(Operation::new("Tj", vec![font.encode(line)?]));
    }
    operations.push(Operation::new("ET", vec![]));
    operations.push(Operation::new("Q", vec![]));
    let id = append_isolated(doc, page, Content { operations }.encode()?)?;
    Ok(EditOutcome {
        object_ids: vec![],
        object_id: Some(id.into()),
        warnings: vec![],
    })
}

fn multiply(a: [f32; 6], b: [f32; 6]) -> [f32; 6] {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

fn inverse(matrix: [f32; 6]) -> Result<[f32; 6]> {
    let [a, b, c, d, e, f] = matrix;
    let determinant = a * d - b * c;
    if !determinant.is_finite() || determinant.abs() < 1.0e-12 {
        return Err(PdfError::Unsupported(
            "cannot edit an image under a singular transformation".into(),
        ));
    }
    Ok([
        d / determinant,
        -b / determinant,
        -c / determinant,
        a / determinant,
        (c * f - d * e) / determinant,
        (b * e - a * f) / determinant,
    ])
}

fn placements(doc: &Document, page: ObjectId, content: &Content) -> Result<Vec<ImagePlacement>> {
    let resources = util::page_resources(doc, page)?;
    let xobjects = resources
        .get(b"XObject")
        .ok()
        .map(|value| util::dict(doc, value))
        .transpose()?;
    let mut matrix = [1., 0., 0., 1., 0., 0.];
    let mut stack = vec![];
    let mut output = vec![];
    for (index, operation) in content.operations.iter().enumerate() {
        match operation.operator.as_str() {
            "q" => stack.push(matrix),
            "Q" => {
                matrix = stack
                    .pop()
                    .ok_or_else(|| invalid("unbalanced graphics-state restore"))?
            }
            "cm" => {
                if operation.operands.len() != 6 {
                    return Err(invalid("cm requires six numbers"));
                }
                let mut next = [0.; 6];
                for (target, source) in next.iter_mut().zip(&operation.operands) {
                    *target = util::number(source)?;
                }
                matrix = multiply(matrix, next);
                if matrix.iter().any(|value| !value.is_finite()) {
                    return Err(invalid("image transformation overflow"));
                }
            }
            "Do" => {
                let name = operation
                    .operands
                    .first()
                    .ok_or_else(|| invalid("Do requires a resource name"))?
                    .as_name()?;
                if let Some(value) = xobjects.and_then(|objects| objects.get(name).ok()) {
                    if let Object::Stream(stream) = util::resolve(doc, value)? {
                        if stream.dict.get(b"Subtype").and_then(Object::as_name).ok()
                            == Some(b"Image")
                        {
                            output.push(ImagePlacement {
                                operation: index,
                                resource_name: String::from_utf8_lossy(name).into_owned(),
                                matrix,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(invalid("unbalanced graphics-state save"));
    }
    Ok(output)
}

pub(crate) fn image_placements(
    doc: &Document,
    page: ObjectId,
    limit: usize,
) -> Result<Vec<ImagePlacement>> {
    placements(doc, page, &decode(doc, page, limit)?)
}

pub(crate) fn edit_image_placement(
    doc: &mut Document,
    page: ObjectId,
    operation: usize,
    expected_resource: &str,
    expected_matrix: [f32; 6],
    new_matrix: Option<[f32; 6]>,
    limit: usize,
) -> Result<EditOutcome> {
    let mut content = decode(doc, page, limit)?;
    if content.operations.iter().any(|operation| {
        operation.operator == "BI" && !matches!(operation.operands.as_slice(), [Object::Stream(_)])
    }) {
        return Err(PdfError::Unsupported(
            "page contains an inline image the parser cannot round-trip".into(),
        ));
    }
    let placements = placements(doc, page, &content)?;
    let placement = placements
        .iter()
        .find(|placement| placement.operation == operation)
        .ok_or_else(|| PdfError::NotFound(format!("image operation {operation}")))?;
    if placement.resource_name != expected_resource || placement.matrix != expected_matrix {
        return Err(PdfError::Conflict(
            "image resource or placement no longer matches the prepared edit".into(),
        ));
    }
    if let Some(matrix) = new_matrix {
        if matrix
            .iter()
            .any(|value| !value.is_finite() || value.abs() > 10_000_000.)
        {
            return Err(invalid(
                "image transformation must contain finite bounded values",
            ));
        }
        inverse(matrix)?;
        let relative = multiply(inverse(placement.matrix)?, matrix);
        let original = content.operations[operation].clone();
        content.operations.splice(
            operation..=operation,
            [
                Operation::new("q", vec![]),
                Operation::new("cm", relative.into_iter().map(Object::Real).collect()),
                original,
                Operation::new("Q", vec![]),
            ],
        );
    } else {
        content.operations.remove(operation);
    }
    let data = content.encode()?;
    if data.len() > limit {
        return Err(PdfError::Limit("modified page stream bytes".into()));
    }
    let id = doc.add_object(Stream::new(Dictionary::new(), data));
    doc.get_dictionary_mut(page)?.set("Contents", id);
    Ok(EditOutcome {
        object_ids: vec![],
        object_id: Some(id.into()),
        warnings: if new_matrix.is_none() {
            vec!["Removing an image-paint operator is not secure redaction; the image bytes can remain elsewhere in the PDF.".into()]
        } else {
            vec![]
        },
    })
}

pub(crate) fn images(doc: &Document, page: ObjectId) -> Result<Vec<ImageInfo>> {
    let resources = util::page_resources(doc, page)?;
    let xobjects = match resources.get(b"XObject") {
        Ok(value) => util::dict(doc, value)?,
        Err(_) => return Ok(vec![]),
    };
    let mut images = vec![];
    for (name, value) in xobjects.iter() {
        let object = util::resolve(doc, value)?;
        let Ok(stream) = object.as_stream() else {
            continue;
        };
        if stream.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Image") {
            continue;
        }
        images.push(ImageInfo {
            resource_name: String::from_utf8_lossy(name).into_owned(),
            object_id: value.as_reference().ok().map(Into::into),
            width: stream
                .dict
                .get(b"Width")
                .and_then(Object::as_i64)
                .unwrap_or(0),
            height: stream
                .dict
                .get(b"Height")
                .and_then(Object::as_i64)
                .unwrap_or(0),
            bits_per_component: stream
                .dict
                .get(b"BitsPerComponent")
                .and_then(Object::as_i64)
                .ok(),
            has_soft_mask: stream.dict.has(b"SMask"),
        });
    }
    Ok(images)
}

pub(crate) fn jpeg_object(doc: &mut Document, data: &[u8], limit: usize) -> Result<ObjectId> {
    if data.len() > limit {
        return Err(PdfError::Limit("JPEG bytes".into()));
    }
    if !data.starts_with(&[0xff, 0xd8]) || !data.ends_with(&[0xff, 0xd9]) {
        return Err(invalid("expected a complete JPEG file"));
    }
    let mut index = 2;
    let mut dimensions = None;
    while index + 3 < data.len() {
        if data[index] != 0xff {
            return Err(invalid("invalid JPEG marker"));
        }
        while data.get(index) == Some(&0xff) {
            index += 1;
        }
        let marker = *data
            .get(index)
            .ok_or_else(|| invalid("truncated JPEG marker"))?;
        index += 1;
        if marker == 0xda || marker == 0xd9 {
            break;
        }
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        let length = data
            .get(index..index + 2)
            .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]) as usize)
            .ok_or_else(|| invalid("truncated JPEG segment"))?;
        if length < 2 || index.checked_add(length).is_none_or(|end| end > data.len()) {
            return Err(invalid("invalid JPEG segment length"));
        }
        if matches!(marker, 0xc0 | 0xc1 | 0xc2) {
            let header = data
                .get(index + 2..index + 8)
                .ok_or_else(|| invalid("truncated JPEG frame"))?;
            let height = u16::from_be_bytes([header[1], header[2]]);
            let width = u16::from_be_bytes([header[3], header[4]]);
            let components = header[5];
            if header[0] != 8
                || !matches!(components, 1 | 3)
                || width == 0
                || height == 0
                || u64::from(width) * u64::from(height) > 100_000_000
            {
                return Err(PdfError::Unsupported(
                    "JPEG must have 8-bit grayscale/RGB components and no more than 100 megapixels"
                        .into(),
                ));
            }
            dimensions = Some((width, height, components));
        }
        index += length;
    }
    let (width, height, components) = dimensions.ok_or_else(|| {
        PdfError::Unsupported("JPEG has no supported baseline/progressive frame".into())
    })?;
    Ok(doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Image","Width"=>i64::from(width),"Height"=>i64::from(height),"ColorSpace"=>if components==1{"DeviceGray"}else{"DeviceRGB"},"BitsPerComponent"=>8,"Filter"=>"DCTDecode"},data.to_vec())))
}

pub(crate) fn add_jpeg(
    doc: &mut Document,
    page: ObjectId,
    rect: Rect,
    bytes: &[u8],
    limit: usize,
) -> Result<EditOutcome> {
    util::validate_rect(rect)?;
    let id = jpeg_object(doc, bytes, limit)?;
    let name = util::add_resource(doc, page, b"XObject", "PSImage", id)?;
    let operations = vec![
        Operation::new("q", vec![]),
        Operation::new(
            "cm",
            vec![
                (rect[2] - rect[0]).into(),
                0.into(),
                0.into(),
                (rect[3] - rect[1]).into(),
                rect[0].into(),
                rect[1].into(),
            ],
        ),
        Operation::new("Do", vec![Object::Name(name)]),
        Operation::new("Q", vec![]),
    ];
    append_isolated(doc, page, Content { operations }.encode()?)?;
    Ok(EditOutcome {
        object_ids: vec![],
        object_id: Some(id.into()),
        warnings: vec![],
    })
}

pub(crate) fn replace_jpeg(
    doc: &mut Document,
    page: ObjectId,
    name: &str,
    bytes: &[u8],
    limit: usize,
) -> Result<EditOutcome> {
    let mut resources = util::page_resources(doc, page)?;
    let mut xobjects = util::dict(doc, resources.get(b"XObject")?)?.clone();
    let old = util::resolve(doc, xobjects.get(name.as_bytes())?)?.as_stream()?;
    if old.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Image") {
        return Err(invalid("resource is not an image XObject"));
    }
    let had_mask = old.dict.has(b"SMask") || old.dict.has(b"Mask");
    let id = jpeg_object(doc, bytes, limit)?;
    xobjects.set(name.as_bytes().to_vec(), id);
    resources.set("XObject", xobjects);
    doc.get_dictionary_mut(page)?.set("Resources", resources);
    Ok(EditOutcome {
        object_ids: vec![],
        object_id: Some(id.into()),
        warnings: if had_mask {
            vec![
                "The replacement JPEG is opaque; the original image mask was not transferred."
                    .into(),
            ]
        } else {
            vec![]
        },
    })
}
