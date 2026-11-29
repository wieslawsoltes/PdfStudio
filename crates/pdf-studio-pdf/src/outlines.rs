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

pub(crate) fn replace(
    doc: &mut Document,
    bookmarks: &[Bookmark],
    page_limit: usize,
) -> Result<EditOutcome> {
    fn build(
        doc: &mut Document,
        nodes: &[Bookmark],
        parent: ObjectId,
        pages: &[ObjectId],
        depth: usize,
        total: &mut usize,
    ) -> Result<(Vec<ObjectId>, usize)> {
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
            let id=doc.add_object(dictionary! {"Title"=>lopdf::text_string(&node.title),"Parent"=>parent,"Dest"=>vec![Object::Reference(page),Object::Name(b"Fit".to_vec())]});
            let (children, child_visible) =
                build(doc, &node.children, id, pages, depth + 1, total)?;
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
        object_id: Some(root.into()),
        warnings: vec![],
    })
}
