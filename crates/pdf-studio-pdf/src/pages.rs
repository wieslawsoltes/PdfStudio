use crate::{error::invalid, util, EditOutcome, PdfError, Rect, Result};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId};
use std::collections::HashSet;
#[path = "page_catalog.rs"]
mod catalog;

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
    let labels = catalog::labels(doc, pages.len())?;
    let outcome = rebuild(
        doc,
        &order.iter().map(|&index| pages[index]).collect::<Vec<_>>(),
        false,
    )?;
    catalog::set_labels(
        doc,
        labels.map(|labels| order.iter().map(|&i| labels[i].clone()).collect()),
    )?;
    Ok(outcome)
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
    let labels = catalog::labels(doc, pages.len())?;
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
    let mut outcome = rebuild(doc, &retained, false)?;
    catalog::prune(doc, &retained.iter().copied().collect())?;
    catalog::set_labels(
        doc,
        labels.map(|labels| {
            labels
                .into_iter()
                .enumerate()
                .filter(|(i, _)| !deleted.contains(i))
                .map(|(_, label)| label)
                .collect()
        }),
    )?;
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
    merge_inner(doc, source, selected, insert_at, limit, true)
}

fn merge_inner(
    doc: &mut Document,
    source: &Document,
    selected: &[usize],
    insert_at: usize,
    limit: usize,
    include_catalog: bool,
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
    if crate::forms::has_xfa(&source) || crate::forms::has_xfa(doc) {
        return Err(PdfError::Unsupported(
            "XFA page assembly requires synchronizing the XFA packet hierarchy".into(),
        ));
    }
    let dest_labels = catalog::labels(doc, dest_pages.len())?;
    let source_labels = catalog::labels(&source, source_pages.len())?;
    let chosen = selected
        .iter()
        .map(|&i| source_pages[i])
        .collect::<Vec<_>>();
    let chosen_set = chosen.iter().copied().collect::<HashSet<_>>();
    let removed = source_pages
        .iter()
        .copied()
        .filter(|id| !chosen_set.contains(id))
        .collect();
    crate::forms::remove_page_widgets(&mut source, &removed)?;
    if include_catalog {
        catalog::prune(&mut source, &chosen_set)?;
    } else {
        let kept = dest_pages
            .iter()
            .copied()
            .chain(chosen.iter().copied())
            .collect();
        catalog::explicit_destinations(&mut source, &kept)?;
    }
    rebuild(&mut source, &chosen, false)?;
    catalog::set_labels(
        &mut source,
        source_labels.map(|labels| selected.iter().map(|&i| labels[i].clone()).collect()),
    )?;
    if include_catalog {
        catalog::rename_destinations(doc, &mut source)?;
    } else {
        // Duplicating a page copies its field/resource graph, not another copy
        // of every document attachment, outline, script and metadata stream.
        let keys = source
            .catalog()?
            .iter()
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();
        for key in keys {
            if !matches!(
                key.as_slice(),
                b"Type" | b"Pages" | b"AcroForm" | b"PageLabels"
            ) {
                source.catalog_mut()?.remove(&key);
            }
        }
        source.trailer.remove(b"Info");
        // A duplicate belongs to the same layer system as the original page.
        // Keep OCG/OCMD identities and their passive usage graph in destination.
        for id in crate::layers::catalog_object_ids(&source)? {
            source.objects.remove(&id);
        }
        // References to retained, nonduplicated pages intentionally resolve in
        // the destination. Excluding these source objects prevents renumbering
        // them into detached page clones through cross-page link destinations.
        for id in &source_pages {
            if !chosen_set.contains(id) {
                source.objects.remove(id);
            }
        }
    }
    source.prune_objects();
    let first_id = doc
        .max_id
        .checked_add(1)
        .ok_or_else(|| PdfError::Limit("object ID space".into()))?;
    source.renumber_objects_with(first_id);
    let remapped = list(&source, limit)?;
    let selected_ids = remapped;
    let source_labels = catalog::labels(&source, selected_ids.len())?;
    if doc.objects.len().saturating_add(source.objects.len()) > 1_000_000 {
        return Err(PdfError::Limit("merged PDF object count".into()));
    }
    doc.max_id = doc.max_id.max(source.max_id);
    doc.objects.extend(
        source
            .objects
            .iter()
            .map(|(id, value)| (*id, value.clone())),
    );
    let source_count = selected_ids.len();
    dest_pages.splice(insert_at..insert_at, selected_ids);
    let mut outcome = rebuild(doc, &dest_pages, false)?;
    catalog::merge_forms(doc, &source, &mut outcome.warnings)?;
    if include_catalog {
        catalog::merge_names(doc, &source)?;
        catalog::merge_outlines(doc, &source)?;
        crate::layers::merge(doc, &source, None)?;
        catalog::preserve_extensions(doc, &source)?;
        if source.catalog()?.has(b"StructTreeRoot") {
            outcome.warnings.push("Imported page content is preserved, but its source structure tree is not merged into the destination accessibility reading order.".into());
        }
    }
    let labels = if dest_labels.is_some() || source_labels.is_some() {
        let mut labels = dest_labels.unwrap_or_else(|| {
            (0..dest_pages.len() - source_count)
                .map(|i| dictionary! {"S"=>"D","St"=>(i+1) as i64})
                .collect()
        });
        let added = source_labels.unwrap_or_else(|| {
            (0..source_count)
                .map(|i| dictionary! {"S"=>"D","St"=>(i+1) as i64})
                .collect()
        });
        labels.splice(insert_at..insert_at, added);
        Some(labels)
    } else {
        None
    };
    catalog::set_labels(doc, labels)?;
    Ok(outcome)
}

/// Select, reorder, extract and duplicate pages while retaining native objects,
/// independently named form fields, destination targets and per-page labels.
pub(crate) fn select(doc: &mut Document, indices: &[usize], limit: usize) -> Result<EditOutcome> {
    let original = list(doc, limit)?;
    if indices.is_empty() || indices.len() > limit || indices.iter().any(|&i| i >= original.len()) {
        return Err(invalid(
            "page selection must contain valid indices and at least one page",
        ));
    }
    if indices.len() == original.len() && indices.iter().enumerate().all(|(i, &value)| i == value) {
        return Ok(EditOutcome::default());
    }
    if crate::forms::has_xfa(doc) {
        return Err(PdfError::Unsupported(
            "XFA page selection requires synchronizing its packet hierarchy".into(),
        ));
    }
    let original_labels = catalog::labels(doc, original.len())?;
    let snapshot = doc.clone();
    // Drop unselected leaves before allocating duplicates so the temporary page
    // count never exceeds the requested final count or the caller's page limit.
    let requested = indices.iter().copied().collect::<HashSet<_>>();
    let base = original
        .iter()
        .enumerate()
        .filter(|(i, _)| requested.contains(i))
        .map(|(_, id)| *id)
        .collect::<Vec<_>>();
    let removed = original
        .iter()
        .enumerate()
        .filter(|(i, _)| !requested.contains(i))
        .map(|(_, id)| *id)
        .collect();
    crate::forms::remove_page_widgets(doc, &removed)?;
    rebuild(doc, &base, false)?;
    catalog::set_labels(
        doc,
        original_labels.as_ref().map(|labels| {
            labels
                .iter()
                .enumerate()
                .filter(|(i, _)| requested.contains(i))
                .map(|(_, label)| label.clone())
                .collect()
        }),
    )?;
    let mut seen = HashSet::new();
    let mut output = vec![];
    let mut outcome = EditOutcome::default();
    for &index in indices {
        if seen.insert(index) {
            output.push(original[index]);
        } else {
            let count = list(doc, limit)?.len();
            let added = merge_inner(doc, &snapshot, &[index], count, limit, false)?;
            outcome.warnings.extend(added.warnings);
            output.push(
                *list(doc, limit)?
                    .last()
                    .ok_or_else(|| invalid("duplicated page is missing"))?,
            );
        }
    }
    let retained = output.iter().copied().collect::<HashSet<_>>();
    let removed = original
        .iter()
        .copied()
        .filter(|id| !retained.contains(id))
        .collect();
    crate::forms::remove_page_widgets(doc, &removed)?;
    rebuild(doc, &output, false)?;
    catalog::prune(doc, &retained)?;
    catalog::set_labels(
        doc,
        original_labels.map(|labels| indices.iter().map(|&i| labels[i].clone()).collect()),
    )?;
    outcome.warnings.sort();
    outcome.warnings.dedup();
    Ok(outcome)
}
