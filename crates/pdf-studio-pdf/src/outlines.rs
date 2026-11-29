use crate::{error::invalid, util, Bookmark, BookmarkInfo, EditOutcome, PdfError, Result};
use lopdf::{dictionary, Document, Object, ObjectId};
use std::collections::HashSet;

pub(crate) fn inspect(doc: &Document, pages: &[ObjectId]) -> Result<Vec<BookmarkInfo>> {
    fn siblings(
        doc: &Document,
        first: ObjectId,
        pages: &[ObjectId],
        seen: &mut HashSet<ObjectId>,
        depth: usize,
    ) -> Result<Vec<BookmarkInfo>> {
        if depth >= util::MAX_DEPTH {
            return Err(invalid("outline tree is too deep"));
        }
        let mut current = Some(first);
        let mut output = vec![];
        while let Some(id) = current {
            if seen.len() >= 100_000 || !seen.insert(id) {
                return Err(invalid(
                    "outline tree contains a cycle or exceeds its item limit",
                ));
            }
            let node = doc.get_dictionary(id)?;
            let destination = node.get(b"Dest").ok().or_else(|| {
                node.get(b"A")
                    .ok()
                    .and_then(|value| util::dict(doc, value).ok())
                    .filter(|action| {
                        action.get(b"S").and_then(Object::as_name).ok() == Some(b"GoTo")
                    })
                    .and_then(|action| action.get(b"D").ok())
            });
            let page = destination
                .and_then(|value| util::resolve(doc, value).ok())
                .and_then(|value| value.as_array().ok())
                .and_then(|array| array.first())
                .and_then(|value| value.as_reference().ok())
                .and_then(|id| pages.iter().position(|&page| page == id));
            let children = match node.get(b"First").and_then(Object::as_reference) {
                Ok(child) => siblings(doc, child, pages, seen, depth + 1)?,
                Err(_) => vec![],
            };
            output.push(BookmarkInfo {
                object_id: id.into(),
                title: util::dict_text(doc, node, b"Title").unwrap_or_default(),
                page,
                children,
            });
            current = node.get(b"Next").and_then(Object::as_reference).ok();
        }
        Ok(output)
    }
    let root = match doc.catalog()?.get(b"Outlines") {
        Ok(value) => util::dict(doc, value)?,
        Err(_) => return Ok(vec![]),
    };
    match root.get(b"First").and_then(Object::as_reference) {
        Ok(first) => siblings(doc, first, pages, &mut HashSet::new(), 0),
        Err(_) => Ok(vec![]),
    }
}

fn build(
    doc: &mut Document,
    nodes: &[Bookmark],
    parent: ObjectId,
    pages: &[ObjectId],
    depth: usize,
    total: &mut usize,
) -> Result<(Vec<ObjectId>, usize)> {
    if nodes.is_empty() {
        return Ok((vec![], 0));
    }
    if depth >= util::MAX_DEPTH {
        return Err(invalid("bookmark hierarchy is too deep"));
    }
    *total = total
        .checked_add(nodes.len())
        .ok_or_else(|| PdfError::Limit("bookmark count".into()))?;
    if *total > 100_000 {
        return Err(PdfError::Limit("bookmark count".into()));
    }
    let mut ids = vec![];
    let mut visible = 0;
    for node in nodes {
        util::validate_text(&node.title)?;
        let page = *pages
            .get(node.page)
            .ok_or_else(|| invalid("bookmark page does not exist"))?;
        let id = doc.add_object(dictionary! {
            "Title" => lopdf::text_string(&node.title),
            "Parent" => parent,
            "Dest" => vec![Object::Reference(page), Object::Name(b"Fit".to_vec())],
        });
        let (children, child_visible) = build(doc, &node.children, id, pages, depth + 1, total)?;
        if let (Some(first), Some(last)) = (children.first(), children.last()) {
            let entry = doc.get_dictionary_mut(id)?;
            entry.set("First", *first);
            entry.set("Last", *last);
            entry.set(
                "Count",
                if node.open {
                    child_visible as i64
                } else {
                    -(child_visible as i64)
                },
            );
        }
        visible += 1 + if node.open { child_visible } else { 0 };
        ids.push(id);
    }
    for (index, &id) in ids.iter().enumerate() {
        let node = doc.get_dictionary_mut(id)?;
        if index > 0 {
            node.set("Prev", ids[index - 1]);
        }
        if index + 1 < ids.len() {
            node.set("Next", ids[index + 1]);
        }
    }
    Ok((ids, visible))
}

pub(crate) fn replace(
    doc: &mut Document,
    bookmarks: &[Bookmark],
    page_limit: usize,
) -> Result<EditOutcome> {
    let pages = crate::pages::list(doc, page_limit)?;
    if bookmarks.is_empty() {
        doc.catalog_mut()?.remove(b"Outlines");
        return Ok(EditOutcome::default());
    }
    let root = doc.add_object(dictionary! {"Type"=>"Outlines"});
    let (ids, count) = build(doc, bookmarks, root, &pages, 0, &mut 0)?;
    let node = doc.get_dictionary_mut(root)?;
    node.set("First", ids[0]);
    node.set("Last", *ids.last().unwrap());
    node.set("Count", count as i64);
    doc.catalog_mut()?.set("Outlines", root);
    Ok(EditOutcome {
        object_ids: vec![],
        object_id: Some(root.into()),
        warnings: vec![],
    })
}

/// Append by linking to the existing tail. Existing item dictionaries are never
/// reconstructed: named/remote destinations, XYZ views, actions, colors, flags,
/// collapse states and unknown extension keys retain their original objects.
pub(crate) fn append(
    doc: &mut Document,
    bookmark: &Bookmark,
    page_limit: usize,
) -> Result<EditOutcome> {
    fn link(node: &lopdf::Dictionary, key: &[u8]) -> Result<Option<ObjectId>> {
        match node.get(key) {
            Ok(Object::Null) | Err(_) => Ok(None),
            Ok(value) => Ok(Some(value.as_reference()?)),
        }
    }
    fn validate_siblings(
        doc: &Document,
        parent: ObjectId,
        seen: &mut HashSet<ObjectId>,
        depth: usize,
    ) -> Result<(Option<ObjectId>, Option<ObjectId>, usize)> {
        let parent_node = doc.get_dictionary(parent)?;
        let first = link(parent_node, b"First")?;
        let last = link(parent_node, b"Last")?;
        if first.is_some() != last.is_some() {
            return Err(invalid("outline First/Last links are inconsistent"));
        }
        if first.is_some() && depth >= util::MAX_DEPTH {
            return Err(invalid("outline tree is too deep"));
        }
        let mut current = first;
        let mut previous = None;
        let mut visible = 0usize;
        while let Some(id) = current {
            // The root is in `seen` as well; the public item limit excludes it.
            if seen.len() > 100_000 || !seen.insert(id) {
                return Err(invalid(
                    "outline tree contains a cycle, shared item, or too many items",
                ));
            }
            let node = doc.get_dictionary(id)?;
            if link(node, b"Parent")? != Some(parent) || link(node, b"Prev")? != previous {
                return Err(invalid("outline Parent/Prev links are inconsistent"));
            }
            let (_, _, child_visible) = validate_siblings(doc, id, seen, depth + 1)?;
            let count = match node.get(b"Count") {
                Ok(Object::Null) | Err(_) => 0,
                Ok(value) => value.as_i64()?,
            };
            visible += 1 + if count > 0 { child_visible } else { 0 };
            previous = Some(id);
            current = link(node, b"Next")?;
        }
        if previous != last {
            return Err(invalid("outline Last does not match the sibling chain"));
        }
        Ok((first, last, visible))
    }
    let pages = crate::pages::list(doc, page_limit)?;
    let root = match doc.catalog()?.get(b"Outlines") {
        Ok(Object::Null) | Err(_) => doc.add_object(dictionary! { "Type" => "Outlines" }),
        Ok(Object::Reference(id)) => *id,
        Ok(_) => {
            return Err(PdfError::Unsupported(
                "appending to an outline tree requires an indirect outline root".into(),
            ))
        }
    };
    let mut seen = HashSet::from([root]);
    let (first, last, existing_visible) = validate_siblings(doc, root, &mut seen, 0)?;
    let mut total = seen.len() - 1;
    let (created, added_visible) = build(
        doc,
        std::slice::from_ref(bookmark),
        root,
        &pages,
        0,
        &mut total,
    )?;
    let id = created[0];
    if let Some(tail) = last {
        doc.get_dictionary_mut(tail)?.set("Next", id);
        doc.get_dictionary_mut(id)?.set("Prev", tail);
    }
    let node = doc.get_dictionary_mut(root)?;
    if first.is_none() {
        node.set("First", id);
    }
    node.set("Last", id);
    node.set("Count", (existing_visible + added_visible) as i64);
    doc.catalog_mut()?.set("Outlines", root);
    Ok(EditOutcome {
        object_ids: vec![],
        object_id: Some(id.into()),
        warnings: vec![],
    })
}
