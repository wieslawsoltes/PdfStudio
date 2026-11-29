use crate::{error::invalid, Color, PdfError, Rect, Result};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::HashSet;

pub(crate) const MAX_DEPTH: usize = 128;
pub(crate) const MAX_TEXT: usize = 1_000_000;

pub(crate) fn ensure_version(doc: &mut Document, minimum: &str) {
    let version = |value: &str| -> (u32, u32) {
        let mut parts = value.split('.');
        (
            parts.next().and_then(|part| part.parse().ok()).unwrap_or(0),
            parts.next().and_then(|part| part.parse().ok()).unwrap_or(0),
        )
    };
    if version(&doc.version) < version(minimum) {
        doc.version = minimum.into();
    }
}

pub(crate) fn resolve<'a>(doc: &'a Document, value: &'a Object) -> Result<&'a Object> {
    let mut object = value;
    let mut seen = HashSet::new();
    while let Object::Reference(id) = object {
        if seen.len() >= MAX_DEPTH || !seen.insert(*id) {
            return Err(invalid("cyclic or excessively deep indirect reference"));
        }
        object = doc
            .objects
            .get(id)
            .ok_or_else(|| PdfError::NotFound(format!("{} {} R", id.0, id.1)))?;
    }
    Ok(object)
}

pub(crate) fn dict<'a>(doc: &'a Document, value: &'a Object) -> Result<&'a Dictionary> {
    Ok(resolve(doc, value)?.as_dict()?)
}

pub(crate) fn inherited(doc: &Document, id: ObjectId, key: &[u8]) -> Result<Option<Object>> {
    let mut current = id;
    let mut seen = HashSet::new();
    loop {
        if seen.len() >= MAX_DEPTH || !seen.insert(current) {
            return Err(invalid("cyclic or excessively deep page/field inheritance"));
        }
        let node = doc.get_dictionary(current)?;
        if let Ok(value) = node.get(key) {
            return Ok(Some(value.clone()));
        }
        match node.get(b"Parent") {
            Ok(Object::Reference(parent)) => current = *parent,
            Ok(_) => return Err(invalid("Parent must be an indirect reference")),
            Err(_) => return Ok(None),
        }
    }
}

pub(crate) fn number(value: &Object) -> Result<f32> {
    let value = value.as_float()?;
    if !value.is_finite() {
        return Err(invalid("non-finite PDF number"));
    }
    Ok(value)
}

pub(crate) fn rect(doc: &Document, value: &Object) -> Result<Rect> {
    let values = resolve(doc, value)?.as_array()?;
    if values.len() != 4 {
        return Err(invalid("rectangle must contain four numbers"));
    }
    let rect = [
        number(resolve(doc, &values[0])?)?,
        number(resolve(doc, &values[1])?)?,
        number(resolve(doc, &values[2])?)?,
        number(resolve(doc, &values[3])?)?,
    ];
    validate_rect(rect)?;
    Ok(rect)
}

pub(crate) fn validate_rect(rect: Rect) -> Result<()> {
    if rect.iter().any(|n| !n.is_finite() || n.abs() > 10_000_000.)
        || rect[0] >= rect[2]
        || rect[1] >= rect[3]
    {
        return Err(invalid(
            "rectangle must have finite coordinates and positive area",
        ));
    }
    Ok(())
}

pub(crate) fn validate_color(color: Color) -> Result<()> {
    if color
        .iter()
        .any(|n| !n.is_finite() || !(0.0..=1.0).contains(n))
    {
        return Err(invalid(
            "RGB channels must be finite values between zero and one",
        ));
    }
    Ok(())
}

pub(crate) fn validate_text(text: &str) -> Result<()> {
    if text.len() > MAX_TEXT
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(invalid(
            "text exceeds the size limit or contains unsupported control characters",
        ));
    }
    Ok(())
}

pub(crate) fn array(numbers: &[f32]) -> Object {
    Object::Array(numbers.iter().copied().map(Object::Real).collect())
}

pub(crate) fn text(doc: &Document, value: &Object) -> Option<String> {
    lopdf::decode_text_string(resolve(doc, value).ok()?).ok()
}

pub(crate) fn dict_text(doc: &Document, dictionary: &Dictionary, key: &[u8]) -> Option<String> {
    dictionary.get(key).ok().and_then(|value| text(doc, value))
}

pub(crate) fn name(value: &Object) -> Option<String> {
    value
        .as_name()
        .ok()
        .map(|v| String::from_utf8_lossy(v).into_owned())
}

/// Copy-on-write at the page boundary: changing one page must not mutate a
/// resource dictionary that another page inherits or shares.
pub(crate) fn page_resources(doc: &Document, page: ObjectId) -> Result<Dictionary> {
    match inherited(doc, page, b"Resources")? {
        Some(value) => Ok(dict(doc, &value)?.clone()),
        None => Ok(Dictionary::new()),
    }
}

pub(crate) fn add_resource(
    doc: &mut Document,
    page: ObjectId,
    category: &[u8],
    prefix: &str,
    id: ObjectId,
) -> Result<Vec<u8>> {
    let mut resources = page_resources(doc, page)?;
    let mut items = match resources.get(category) {
        Ok(object) => dict(doc, object)?.clone(),
        Err(_) => Dictionary::new(),
    };
    let mut count = 1u32;
    let resource_name = loop {
        let name = format!("{prefix}{count}").into_bytes();
        if !items.has(&name) {
            break name;
        }
        count = count
            .checked_add(1)
            .ok_or_else(|| PdfError::Limit("resource names".into()))?;
    };
    items.set(resource_name.clone(), id);
    resources.set(category.to_vec(), items);
    doc.get_dictionary_mut(page)?.set("Resources", resources);
    Ok(resource_name)
}

pub(crate) fn annotations(doc: &Document, page: ObjectId) -> Result<Vec<Object>> {
    match doc.get_dictionary(page)?.get(b"Annots") {
        Ok(value) => Ok(resolve(doc, value)?.as_array()?.clone()),
        Err(_) => Ok(vec![]),
    }
}

pub(crate) fn add_annotation_ref(
    doc: &mut Document,
    page: ObjectId,
    annotation: ObjectId,
) -> Result<()> {
    let mut entries = annotations(doc, page)?;
    entries.push(annotation.into());
    doc.get_dictionary_mut(page)?.set("Annots", entries);
    Ok(())
}
