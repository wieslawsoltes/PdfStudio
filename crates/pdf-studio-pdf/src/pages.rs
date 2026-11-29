use crate::{error::invalid, util, EditOutcome, PdfError, Rect, Result};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId};
use std::collections::HashSet;

pub(crate) fn list(doc: &Document, limit: usize) -> Result<Vec<ObjectId>> {
    fn visit(
        doc: &Document,
        id: ObjectId,
        depth: usize,
        seen: &mut HashSet<ObjectId>,
        pages: &mut Vec<ObjectId>,
        limit: usize,
    ) -> Result<()> {
        if depth >= util::MAX_DEPTH || !seen.insert(id) {
            return Err(invalid("page tree is cyclic, duplicated, or too deep"));
        }
        let node = doc.get_dictionary(id)?;
        if node.has_type(b"Page") {
            if pages.len() >= limit {
                return Err(PdfError::Limit("page count".into()));
            }
            pages.push(id);
        } else if node.has_type(b"Pages") {
            for kid in util::resolve(doc, node.get(b"Kids")?)?.as_array()? {
                visit(doc, kid.as_reference()?, depth + 1, seen, pages, limit)?;
            }
        } else {
            return Err(invalid("page tree node is neither Page nor Pages"));
        }
        Ok(())
    }
    let root = doc.catalog()?.get(b"Pages")?.as_reference()?;
    let mut pages = vec![];
    visit(doc, root, 0, &mut HashSet::new(), &mut pages, limit)?;
    if pages.is_empty() {
        return Err(invalid("document must contain at least one page"));
    }
    Ok(pages)
}

pub(crate) fn at(doc: &Document, index: usize, limit: usize) -> Result<ObjectId> {
    list(doc, limit)?
        .get(index)
        .copied()
        .ok_or_else(|| PdfError::NotFound(format!("page {index}")))
}

pub(crate) fn media_box(doc: &Document, page: ObjectId) -> Result<Rect> {
    util::rect(
        doc,
        &util::inherited(doc, page, b"MediaBox")?.ok_or_else(|| invalid("page has no MediaBox"))?,
    )
}
pub(crate) fn crop_box(doc: &Document, page: ObjectId) -> Result<Rect> {
    match util::inherited(doc, page, b"CropBox")? {
        Some(value) => util::rect(doc, &value),
        None => media_box(doc, page),
    }
}
pub(crate) fn rotation(doc: &Document, page: ObjectId) -> Result<i32> {
    let value = util::inherited(doc, page, b"Rotate")?
        .map(|o| util::resolve(doc, &o).and_then(|r| Ok(r.as_i64()?)))
        .transpose()?
        .unwrap_or(0);
    if value % 90 != 0 {
        return Err(invalid("page rotation is not a multiple of 90 degrees"));
    }
    Ok(value.rem_euclid(360) as i32)
}
pub(crate) fn user_unit(doc: &Document, page: ObjectId) -> Result<f32> {
    let unit = match doc.get_dictionary(page)?.get(b"UserUnit") {
        Ok(value) => util::number(util::resolve(doc, value)?)?,
        Err(_) => 1.,
    };
    if !(0.0..=75_000.).contains(&unit) || unit == 0. {
        return Err(invalid(
            "UserUnit must be positive and no greater than 75000",
        ));
    }
    Ok(unit)
}

pub(crate) fn set_rotation(doc: &mut Document, page: ObjectId, degrees: i32) -> Result<()> {
    if degrees % 90 != 0 {
        return Err(invalid("rotation must be a multiple of 90 degrees"));
    }
    doc.get_dictionary_mut(page)?
        .set("Rotate", degrees.rem_euclid(360));
    Ok(())
}
pub(crate) fn set_crop(doc: &mut Document, page: ObjectId, rect: Rect) -> Result<()> {
    util::validate_rect(rect)?;
    let media = media_box(doc, page)?;
    if rect[0] < media[0] || rect[1] < media[1] || rect[2] > media[2] || rect[3] > media[3] {
        return Err(invalid("CropBox must lie within MediaBox"));
    }
    doc.get_dictionary_mut(page)?
        .set("CropBox", util::array(&rect));
    Ok(())
}

pub(crate) fn materialize(doc: &mut Document, page: ObjectId) -> Result<()> {
    for key in [b"MediaBox".as_slice(), b"CropBox", b"Rotate", b"Resources"] {
        if let Some(value) = util::inherited(doc, page, key)? {
            doc.get_dictionary_mut(page)?.set(key.to_vec(), value);
        }
    }
    Ok(())
}

/// Retained page IDs and all original content streams remain untouched. Inherited
/// properties are copied before changing Parent; resource objects stay shared until edited.
pub(crate) fn rebuild(
    doc: &mut Document,
    pages: &[ObjectId],
    invalidate_labels: bool,
) -> Result<EditOutcome> {
    if pages.is_empty() {
        return Err(invalid("cannot remove every page"));
    }
    for &page in pages {
        materialize(doc, page)?;
    }
    let root = doc.catalog()?.get(b"Pages")?.as_reference()?;
    let root_dict = doc.get_dictionary_mut(root)?;
    root_dict.set(
        "Kids",
        pages
            .iter()
            .map(|id| Object::Reference(*id))
            .collect::<Vec<_>>(),
    );
    root_dict.set("Count", pages.len() as i64);
    // Leaf pages now carry the effective inherited values. Retaining these on
    // the new flat root could reintroduce a CropBox when ResetCropBox is used.
    for key in [
        b"MediaBox".as_slice(),
        b"CropBox",
        b"Rotate",
        b"Resources",
        b"Parent",
    ] {
        root_dict.remove(key);
    }
    for &page in pages {
        doc.get_dictionary_mut(page)?.set("Parent", root);
    }
    let mut outcome = EditOutcome::default();
    if invalidate_labels && doc.catalog_mut()?.remove(b"PageLabels").is_some() {
        outcome.warnings.push("Page-label ranges were removed after changing page order; physical page numbers are used.".into());
    }
    if doc.catalog()?.has(b"StructTreeRoot") {
        outcome.warnings.push("The existing structure tree is retained. Reading-order/accessibility reauthoring is not performed by page organization.".into());
    }
    Ok(outcome)
}

pub(crate) fn reorder(doc: &mut Document, order: &[usize], limit: usize) -> Result<EditOutcome> {
    let pages = list(doc, limit)?;
    if order.len() != pages.len()
        || order.iter().copied().collect::<HashSet<_>>().len() != pages.len()
        || order.iter().any(|&n| n >= pages.len())
    {
        return Err(invalid(
            "page order must be an exact permutation of all zero-based page indices",
        ));
    }
    if order.iter().enumerate().all(|(a, &b)| a == b) {
        return Ok(EditOutcome::default());
    }
    rebuild(
        doc,
        &order.iter().map(|&index| pages[index]).collect::<Vec<_>>(),
        true,
    )
}

pub(crate) fn delete(doc: &mut Document, indices: &[usize], limit: usize) -> Result<EditOutcome> {
    let pages = list(doc, limit)?;
    let deleted: HashSet<_> = indices.iter().copied().collect();
    if deleted.len() != indices.len() || deleted.iter().any(|&index| index >= pages.len()) {
        return Err(invalid("invalid or repeated page index"));
    }
    if deleted.len() == pages.len() {
        return Err(invalid("cannot remove every page"));
    }
    if deleted.is_empty() {
        return Ok(EditOutcome::default());
    }
    let deleted_ids = deleted
        .iter()
        .map(|&index| pages[index])
        .collect::<HashSet<_>>();
    crate::forms::remove_page_widgets(doc, &deleted_ids)?;
    let retained = pages
        .iter()
        .enumerate()
        .filter(|(i, _)| !deleted.contains(i))
        .map(|(_, &id)| id)
        .collect::<Vec<_>>();
    let mut outcome = rebuild(doc, &retained, true)?;
    outcome.warnings.push("Page deletion changes the page tree; it is not secure redaction. Original objects and references may remain in the file.".into());
    Ok(outcome)
}

pub(crate) fn insert_blank(
    doc: &mut Document,
    index: usize,
    width: f32,
    height: f32,
    limit: usize,
) -> Result<EditOutcome> {
    util::validate_rect([0., 0., width, height])?;
    let mut pages = list(doc, limit)?;
    if pages.len() >= limit {
        return Err(PdfError::Limit("page count".into()));
    }
    if index > pages.len() {
        return Err(invalid("insertion index exceeds page count"));
    }
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "MediaBox" => util::array(&[0., 0., width, height]), "Resources" => Dictionary::new(),
    });
    pages.insert(index, page);
    let mut outcome = rebuild(doc, &pages, true)?;
    outcome.object_id = Some(page.into());
    Ok(outcome)
}

pub(crate) fn merge(
    doc: &mut Document,
    source: &Document,
    selected: &[usize],
    insert_at: usize,
    limit: usize,
) -> Result<EditOutcome> {
    let mut dest_pages = list(doc, limit)?;
    let mut source = source.clone();
    let source_pages = list(&source, limit)?;
    if selected.is_empty()
        || selected.iter().copied().collect::<HashSet<_>>().len() != selected.len()
        || selected.iter().any(|&n| n >= source_pages.len())
    {
        return Err(invalid("merge requires unique, valid source page indices"));
    }
    if insert_at > dest_pages.len() {
        return Err(invalid("merge insertion index exceeds page count"));
    }
    if dest_pages.len().saturating_add(selected.len()) > limit {
        return Err(PdfError::Limit("merged page count".into()));
    }
    // Catalog-wide field names, actions, tags and destinations need conflict
    // resolution; do not silently flatten or drop them while copying pages.
    if !crate::forms::inspect(&source, limit)?.is_empty() || crate::forms::has_xfa(&source) {
        return Err(PdfError::Unsupported("merging a source with interactive fields/XFA requires field-name and calculation-order resolution".into()));
    }
    for &page in &source_pages {
        materialize(&mut source, page)?;
    }
    let first_id = doc
        .max_id
        .checked_add(1)
        .ok_or_else(|| PdfError::Limit("object ID space".into()))?;
    source.renumber_objects_with(first_id);
    let remapped = list(&source, limit)?;
    let selected_ids = selected.iter().map(|&i| remapped[i]).collect::<Vec<_>>();
    doc.max_id = doc.max_id.max(source.max_id);
    doc.objects.extend(source.objects);
    dest_pages.splice(insert_at..insert_at, selected_ids);
    let mut outcome = rebuild(doc, &dest_pages, true)?;
    outcome.warnings.push("Merged page resources and annotations are preserved. Source catalog features (outlines, document JavaScript, tags, named destinations, attachments) are not merged.".into());
    Ok(outcome)
}
