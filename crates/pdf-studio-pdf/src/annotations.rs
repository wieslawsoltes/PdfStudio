use crate::{
    error::invalid,
    font::{self, FontState},
    util, Annotation, AnnotationInfo, AnnotationKind, AnnotationPatch, EditOutcome,
    ObjectId as PublicId, PdfError, Result, ReviewState,
};
use lopdf::{
    content::{Content, Operation},
    dictionary, Dictionary, Document, Object, ObjectId, Stream,
};

pub(crate) fn inspect(doc: &Document, page: ObjectId) -> Result<Vec<AnnotationInfo>> {
    util::annotations(doc, page)?
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let node = util::dict(doc, item)?;
            let uri = node
                .get(b"A")
                .ok()
                .and_then(|value| util::dict(doc, value).ok())
                .filter(|action| action.get(b"S").and_then(Object::as_name).ok() == Some(b"URI"))
                .and_then(|action| util::dict_text(doc, action, b"URI"));
            let color = node
                .get(b"C")
                .ok()
                .and_then(|v| util::resolve(doc, v).ok())
                .and_then(|v| v.as_array().ok())
                .map(|v| v.iter().filter_map(|c| util::number(c).ok()).collect())
                .unwrap_or_default();
            Ok(AnnotationInfo {
                index,
                object_id: item.as_reference().ok().map(Into::into),
                subtype: node
                    .get(b"Subtype")
                    .ok()
                    .and_then(util::name)
                    .unwrap_or_else(|| "Unknown".into()),
                name: util::dict_text(doc, node, b"NM"),
                rect: node.get(b"Rect").ok().and_then(|v| util::rect(doc, v).ok()),
                contents: util::dict_text(doc, node, b"Contents"),
                author: util::dict_text(doc, node, b"T"),
                subject: util::dict_text(doc, node, b"Subj"),
                color,
                opacity: node.get(b"CA").ok().and_then(|v| util::number(v).ok()),
                flags: node.get(b"F").and_then(Object::as_i64).unwrap_or(0),
                reply_to: node
                    .get(b"IRT")
                    .and_then(Object::as_reference)
                    .ok()
                    .map(Into::into),
                state: util::dict_text(doc, node, b"State"),
                uri,
                has_appearance: node.has(b"AP"),
            })
        })
        .collect()
}

fn subtype(kind: AnnotationKind) -> &'static str {
    match kind {
        AnnotationKind::Note => "Text",
        AnnotationKind::FreeText => "FreeText",
        AnnotationKind::Highlight => "Highlight",
        AnnotationKind::Underline => "Underline",
        AnnotationKind::StrikeOut => "StrikeOut",
        AnnotationKind::Squiggly => "Squiggly",
        AnnotationKind::Ink => "Ink",
        AnnotationKind::Line | AnnotationKind::Arrow => "Line",
        AnnotationKind::Rectangle => "Square",
        AnnotationKind::Ellipse => "Circle",
        AnnotationKind::Polygon => "Polygon",
        AnnotationKind::Polyline => "PolyLine",
        AnnotationKind::Link => "Link",
    }
}

fn validate(value: &Annotation) -> Result<()> {
    util::validate_rect(value.rect)?;
    util::validate_color(value.color)?;
    if let Some(color) = value.fill {
        util::validate_color(color)?;
    }
    for text in [&value.contents, &value.author, &value.subject] {
        util::validate_text(text)?;
    }
    if let Some(name) = &value.name {
        util::validate_text(name)?;
    }
    if !value.opacity.is_finite()
        || !(0.0..=1.0).contains(&value.opacity)
        || !value.width.is_finite()
        || !(0.0..=1000.).contains(&value.width)
        || !value.font_size.is_finite()
        || !(1.0..=1000.).contains(&value.font_size)
    {
        return Err(invalid(
            "annotation width, font size, or opacity is out of range",
        ));
    }
    let points =
        value.points.len() + value.ink.iter().map(Vec::len).sum::<usize>() + value.quads.len() * 4;
    if points > 100_000 {
        return Err(PdfError::Limit("annotation geometry".into()));
    }
    if value
        .points
        .iter()
        .chain(value.ink.iter().flatten())
        .flatten()
        .chain(value.quads.iter().flatten())
        .any(|n| !n.is_finite() || n.abs() > 10_000_000.)
    {
        return Err(invalid("annotation geometry contains invalid coordinates"));
    }
    match value.kind {
        AnnotationKind::Line | AnnotationKind::Arrow if value.points.len() != 2 => {
            return Err(invalid("line requires exactly two points"))
        }
        AnnotationKind::Polygon if value.points.len() < 3 => {
            return Err(invalid("polygon requires at least three points"))
        }
        AnnotationKind::Polyline if value.points.len() < 2 => {
            return Err(invalid("polyline requires at least two points"))
        }
        AnnotationKind::Ink
            if value.ink.is_empty() || value.ink.iter().any(|stroke| stroke.len() < 2) =>
        {
            return Err(invalid(
                "ink requires strokes containing at least two points",
            ))
        }
        AnnotationKind::Link => {
            let uri = value
                .uri
                .as_deref()
                .ok_or_else(|| invalid("link requires a URI"))?;
            if uri.len() > 8192
                || uri.chars().any(char::is_control)
                || !["https://", "http://", "mailto:", "tel:"]
                    .iter()
                    .any(|prefix| uri.to_ascii_lowercase().starts_with(prefix))
            {
                return Err(invalid("links support HTTP, HTTPS, mailto, and tel URIs"));
            }
        }
        _ => {}
    }
    Ok(())
}

pub(crate) fn add(
    doc: &mut Document,
    fonts: &mut FontState,
    page: ObjectId,
    annotation: &Annotation,
) -> Result<EditOutcome> {
    let node = build(doc, fonts, page, annotation, None)?;
    let id = doc.add_object(node);
    util::add_annotation_ref(doc, page, id)?;
    Ok(EditOutcome {
        object_ids: vec![],
        object_id: Some(id.into()),
        warnings: vec![],
    })
}

fn build(
    doc: &mut Document,
    fonts: &mut FontState,
    page: ObjectId,
    value: &Annotation,
    replacing: Option<ObjectId>,
) -> Result<Dictionary> {
    validate(value)?;
    let mut node = dictionary! {
        "Type" => "Annot", "Subtype" => subtype(value.kind), "Rect" => util::array(&value.rect), "P" => page,
        "Contents" => lopdf::text_string(&value.contents), "T" => lopdf::text_string(&value.author), "Subj" => lopdf::text_string(&value.subject),
        "C" => util::array(&value.color), "CA" => value.opacity, "F" => 4,
        "BS" => dictionary! { "Type" => "Border", "W" => value.width, "S" => "S" },
    };
    if let Some(name) = &value.name {
        node.set("NM", lopdf::text_string(name));
    }
    if let Some(color) = value.fill {
        node.set("IC", util::array(&color));
    }
    if let Some(parent) = value.reply_to {
        let id: ObjectId = parent.into();
        validate_reply(doc, page, id, replacing)?;
        node.set("IRT", id);
        node.set("RT", "R");
    }
    match value.kind {
        AnnotationKind::Note => {
            node.set("Name", "Comment");
            node.set("Open", false);
        }
        AnnotationKind::FreeText => {
            node.set(
                "DA",
                Object::string_literal(format!(
                    "/F0 {} Tf {} {} {} rg",
                    value.font_size, value.color[0], value.color[1], value.color[2]
                )),
            );
            node.set("Q", 0);
        }
        AnnotationKind::Highlight
        | AnnotationKind::Underline
        | AnnotationKind::StrikeOut
        | AnnotationKind::Squiggly => {
            node.set(
                "QuadPoints",
                util::array(
                    &effective_quads(value)
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>(),
                ),
            );
        }
        AnnotationKind::Ink => {
            node.set(
                "InkList",
                value
                    .ink
                    .iter()
                    .map(|stroke| {
                        util::array(&stroke.iter().flatten().copied().collect::<Vec<_>>())
                    })
                    .collect::<Vec<_>>(),
            );
        }
        AnnotationKind::Line | AnnotationKind::Arrow => {
            node.set(
                "L",
                util::array(&value.points.iter().flatten().copied().collect::<Vec<_>>()),
            );
            if value.kind == AnnotationKind::Arrow {
                node.set(
                    "LE",
                    vec![
                        Object::Name(b"None".to_vec()),
                        Object::Name(b"ClosedArrow".to_vec()),
                    ],
                );
            }
        }
        AnnotationKind::Polygon | AnnotationKind::Polyline => {
            node.set(
                "Vertices",
                util::array(&value.points.iter().flatten().copied().collect::<Vec<_>>()),
            );
        }
        AnnotationKind::Link => {
            node.set("A", dictionary! { "S" => "URI", "URI" => Object::string_literal(value.uri.as_ref().unwrap().as_bytes()) });
        }
        _ => {}
    }
    let appearance = appearance(doc, fonts, value)?;
    node.set("AP", dictionary! { "N" => appearance });
    Ok(node)
}

/// Validate the complete reply ancestry before storing a new relationship.
/// Checking only the first parent allows a replacement to reply to itself or
/// one of its descendants, creating an untraversable review thread.
fn validate_reply(
    doc: &Document,
    page: ObjectId,
    parent: ObjectId,
    replacing: Option<ObjectId>,
) -> Result<()> {
    let on_page = util::annotations(doc, page)?
        .iter()
        .filter_map(|entry| entry.as_reference().ok())
        .collect::<std::collections::HashSet<_>>();
    let mut seen = std::collections::HashSet::new();
    if let Some(id) = replacing {
        seen.insert(id);
    }
    let mut current = Some(parent);
    while let Some(id) = current {
        if seen.len() >= util::MAX_DEPTH || !seen.insert(id) {
            return Err(invalid(
                "review reply ancestry contains a cycle or is too deep",
            ));
        }
        if !on_page.contains(&id) {
            return Err(invalid("reply target must be an annotation on this page"));
        }
        let node = doc.get_dictionary(id)?;
        if node.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Widget") {
            return Err(invalid("a widget cannot be a review-thread parent"));
        }
        current = match node.get(b"IRT") {
            Ok(Object::Null) | Err(_) => None,
            Ok(value) => Some(value.as_reference()?),
        };
    }
    Ok(())
}

fn target(
    doc: &Document,
    page: ObjectId,
    index: usize,
    expected: Option<PublicId>,
) -> Result<(Vec<Object>, Dictionary, Option<ObjectId>)> {
    let entries = util::annotations(doc, page)?;
    let entry = entries
        .get(index)
        .ok_or_else(|| PdfError::NotFound(format!("annotation {index}")))?;
    let id = entry.as_reference().ok();
    if expected.is_some() && id != expected.map(Into::into) {
        return Err(PdfError::Conflict(
            "annotation identity no longer matches its index".into(),
        ));
    }
    let node = util::dict(doc, entry)?.clone();
    if node.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Widget") {
        return Err(PdfError::Unsupported(
            "use the form-field API to edit widgets".into(),
        ));
    }
    Ok((entries, node, id))
}

fn store(
    doc: &mut Document,
    page: ObjectId,
    index: usize,
    mut entries: Vec<Object>,
    node: Dictionary,
    id: Option<ObjectId>,
) -> Result<EditOutcome> {
    let id = match id {
        Some(id) => {
            doc.objects.insert(id, node.into());
            id
        }
        None => doc.add_object(node),
    };
    entries[index] = id.into();
    doc.get_dictionary_mut(page)?.set("Annots", entries);
    Ok(EditOutcome {
        object_ids: vec![],
        object_id: Some(id.into()),
        warnings: vec![],
    })
}

pub(crate) fn update(
    doc: &mut Document,
    page: ObjectId,
    index: usize,
    expected: Option<PublicId>,
    patch: &AnnotationPatch,
) -> Result<EditOutcome> {
    let (entries, mut node, id) = target(doc, page, index, expected)?;
    for (key, value) in [
        (b"Contents".as_slice(), &patch.contents),
        (b"T", &patch.author),
        (b"Subj", &patch.subject),
    ] {
        if let Some(value) = value {
            if key == b"Contents"
                && node.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"FreeText")
            {
                return Err(PdfError::Unsupported("use ReplaceAnnotation for FreeText content so its visible appearance is regenerated".into()));
            }
            util::validate_text(value)?;
            node.set(key.to_vec(), lopdf::text_string(value));
        }
    }
    if let Some(flags) = patch.flags {
        if flags < 0 || flags > 1023 {
            return Err(invalid(
                "annotation flags must fit the ten defined flag bits",
            ));
        }
        node.set("F", flags);
    }
    if let Some(state) = patch.state {
        node.set("StateModel", Object::string_literal("Review"));
        node.set(
            "State",
            Object::string_literal(match state {
                ReviewState::None => "None",
                ReviewState::Accepted => "Accepted",
                ReviewState::Rejected => "Rejected",
                ReviewState::Cancelled => "Cancelled",
                ReviewState::Completed => "Completed",
            }),
        );
    }
    store(doc, page, index, entries, node, id)
}

/// Whether this replacement explicitly removes data from an existing annotation.
/// Inspect the pre-command graph so geometry-only replacements of blank drawing
/// annotations can still use incremental checkpoints. Lookup failures are handled
/// conservatively by the caller and rejected by the actual editing operation.
pub(crate) fn replacement_removes_data(
    doc: &Document,
    page: ObjectId,
    index: usize,
    value: &Annotation,
) -> Result<bool> {
    let entries = util::resolve(doc, doc.get_dictionary(page)?.get(b"Annots")?)?.as_array()?;
    let old = util::dict(
        doc,
        entries
            .get(index)
            .ok_or_else(|| PdfError::NotFound(format!("annotation {index}")))?,
    )?;
    if old.get(b"Subtype").and_then(Object::as_name).ok() != Some(subtype(value.kind).as_bytes()) {
        return Ok(true);
    }
    let removed = |key: &[u8], next: &str| {
        next.is_empty()
            && util::dict_text(doc, old, key).is_some_and(|previous| !previous.is_empty())
    };
    Ok(removed(b"Contents", &value.contents)
        || removed(b"RC", &value.contents)
        || removed(b"T", &value.author)
        || removed(b"Subj", &value.subject)
        || value.name.as_ref().is_some_and(|name| removed(b"NM", name)))
}

pub(crate) fn replace(
    doc: &mut Document,
    fonts: &mut FontState,
    page: ObjectId,
    index: usize,
    expected: Option<PublicId>,
    value: &Annotation,
) -> Result<EditOutcome> {
    let (entries, mut old, id) = target(doc, page, index, expected)?;
    // An omitted reply target preserves the old relationship by contract.
    // Validate that retained relationship as well as explicitly supplied ones.
    if value.reply_to.is_none() {
        if let Ok(parent) = old.get(b"IRT").and_then(Object::as_reference) {
            validate_reply(doc, page, parent, id)?;
        }
    }
    let mut fresh = build(doc, fonts, page, value, id)?;
    // The replacement's geometry/style model does not expose annotation flags.
    // Retain visibility, print, locking and other flags; the explicit patch API
    // remains responsible for changing them.
    if let Ok(flags) = old.get(b"F") {
        fresh.set("F", flags.clone());
    } else {
        fresh.remove(b"F");
    }
    // Preserve thread identity, popup relationships, vendor data and unknown keys.
    // Remove the known subtype-specific appearance keys before applying the new type.
    for key in [
        b"AP".as_slice(),
        b"AS",
        b"L",
        b"LE",
        b"InkList",
        b"Vertices",
        b"QuadPoints",
        b"IC",
        b"DA",
        b"RC",
        b"DS",
        b"RD",
        b"CL",
        b"IT",
        b"A",
        b"Dest",
    ] {
        old.remove(key);
    }
    for (key, value) in fresh.iter() {
        old.set(key.clone(), value.clone());
    }
    store(doc, page, index, entries, old, id)
}

pub(crate) fn delete(
    doc: &mut Document,
    page: ObjectId,
    index: usize,
    expected: Option<PublicId>,
) -> Result<EditOutcome> {
    let (mut entries, _, id) = target(doc, page, index, expected)?;
    entries.remove(index);
    // Replies are removed as one thread so no dangling IRT references remain.
    if let Some(id) = id {
        let mut deleted = std::collections::HashSet::from([id]);
        let mut children = std::collections::HashMap::<ObjectId, Vec<ObjectId>>::new();
        for entry in &entries {
            let Ok(child) = entry.as_reference() else {
                continue;
            };
            let node = util::dict(doc, entry)?;
            if let Ok(parent) = node.get(b"IRT").and_then(Object::as_reference) {
                children.entry(parent).or_default().push(child);
            }
            if node.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Popup") {
                if let Ok(parent) = node.get(b"Parent").and_then(Object::as_reference) {
                    children.entry(parent).or_default().push(child);
                }
            }
        }
        // Linear in the annotation count, including reverse-ordered or cyclic
        // source threads. Repeated whole-page scans are quadratic for long chains.
        let mut pending = vec![id];
        while let Some(parent) = pending.pop() {
            for &child in children.get(&parent).into_iter().flatten() {
                if deleted.insert(child) {
                    pending.push(child);
                }
            }
        }
        let mut kept = Vec::with_capacity(entries.len());
        for entry in entries {
            if entry.as_reference().is_ok_and(|id| deleted.contains(&id)) {
                continue;
            }
            // Direct annotation dictionaries cannot themselves be IRT targets,
            // but may be replies or popups of an indirect deleted annotation.
            let node = util::dict(doc, &entry)?;
            let reply = node.get(b"IRT").and_then(Object::as_reference).ok();
            let popup = node.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Popup")
                && node
                    .get(b"Parent")
                    .and_then(Object::as_reference)
                    .is_ok_and(|id| deleted.contains(&id));
            if reply.is_some_and(|id| deleted.contains(&id)) || popup {
                continue;
            }
            kept.push(entry);
        }
        entries = kept;
    }
    doc.get_dictionary_mut(page)?.set("Annots", entries);
    Ok(EditOutcome::default())
}

fn effective_quads(value: &Annotation) -> Vec<[f32; 8]> {
    if !value.quads.is_empty() {
        return value.quads.clone();
    }
    let [l, b, r, t] = value.rect;
    vec![[l, t, r, t, l, b, r, b]]
}
fn op(operations: &mut Vec<Operation>, name: &str, numbers: &[f32]) {
    operations.push(Operation::new(
        name,
        numbers.iter().copied().map(Object::Real).collect(),
    ));
}

fn appearance(doc: &mut Document, fonts: &mut FontState, value: &Annotation) -> Result<ObjectId> {
    let [left, bottom, right, top] = value.rect;
    let (width, height) = (right - left, top - bottom);
    let local = |p: [f32; 2]| [p[0] - left, p[1] - bottom];
    let mut resources = dictionary! { "ExtGState" => dictionary! { "GS0" => dictionary! { "Type" => "ExtGState", "CA" => value.opacity, "ca" => value.opacity, "BM" => if value.kind == AnnotationKind::Highlight { "Multiply" } else { "Normal" } } } };
    let mut ops = vec![
        Operation::new("q", vec![]),
        Operation::new("gs", vec![Object::Name(b"GS0".to_vec())]),
    ];
    op(&mut ops, "RG", &value.color);
    op(&mut ops, "rg", &value.fill.unwrap_or(value.color));
    op(&mut ops, "w", &[value.width]);
    ops.push(Operation::new("J", vec![Object::Integer(1)]));
    ops.push(Operation::new("j", vec![Object::Integer(1)]));
    match value.kind {
        AnnotationKind::Note => {
            op(
                &mut ops,
                "re",
                &[1., 1., (width - 2.).max(0.), (height - 2.).max(0.)],
            );
            ops.push(Operation::new("f", vec![]));
            op(&mut ops, "RG", &[0.35, 0.25, 0.05]);
            for fraction in [0.35, 0.5, 0.65] {
                op(&mut ops, "m", &[width * 0.2, height * fraction]);
                op(&mut ops, "l", &[width * 0.8, height * fraction]);
            }
            ops.push(Operation::new("S", vec![]));
        }
        AnnotationKind::FreeText => {
            if value.fill.is_some() {
                op(&mut ops, "re", &[0., 0., width, height]);
                ops.push(Operation::new("f", vec![]));
            }
            let (font_id, text_ops) = text_appearance(
                doc,
                fonts,
                &value.contents,
                width,
                height,
                value.font_size,
                value.color,
                true,
                0,
            )?;
            resources.set("Font", dictionary! { "F0" => font_id });
            ops.extend(text_ops);
        }
        AnnotationKind::Rectangle | AnnotationKind::Link => {
            let inset = value.width / 2.;
            op(
                &mut ops,
                "re",
                &[
                    inset,
                    inset,
                    (width - value.width).max(0.),
                    (height - value.width).max(0.),
                ],
            );
            ops.push(Operation::new(
                if value.fill.is_some() { "B" } else { "S" },
                vec![],
            ));
        }
        AnnotationKind::Ellipse => {
            let x = width / 2.;
            let y = height / 2.;
            let rx = (x - value.width / 2.).max(0.);
            let ry = (y - value.width / 2.).max(0.);
            let k = 0.552_284_8;
            op(&mut ops, "m", &[x + rx, y]);
            op(
                &mut ops,
                "c",
                &[x + rx, y + ry * k, x + rx * k, y + ry, x, y + ry],
            );
            op(
                &mut ops,
                "c",
                &[x - rx * k, y + ry, x - rx, y + ry * k, x - rx, y],
            );
            op(
                &mut ops,
                "c",
                &[x - rx, y - ry * k, x - rx * k, y - ry, x, y - ry],
            );
            op(
                &mut ops,
                "c",
                &[x + rx * k, y - ry, x + rx, y - ry * k, x + rx, y],
            );
            ops.push(Operation::new(
                if value.fill.is_some() { "B" } else { "S" },
                vec![],
            ));
        }
        AnnotationKind::Ink => {
            for stroke in &value.ink {
                for (index, &point) in stroke.iter().enumerate() {
                    op(&mut ops, if index == 0 { "m" } else { "l" }, &local(point));
                }
                ops.push(Operation::new("S", vec![]));
            }
        }
        AnnotationKind::Line
        | AnnotationKind::Arrow
        | AnnotationKind::Polygon
        | AnnotationKind::Polyline => {
            for (index, &point) in value.points.iter().enumerate() {
                op(&mut ops, if index == 0 { "m" } else { "l" }, &local(point));
            }
            if value.kind == AnnotationKind::Polygon {
                ops.push(Operation::new("h", vec![]));
            }
            ops.push(Operation::new(
                if value.fill.is_some() && value.kind == AnnotationKind::Polygon {
                    "B"
                } else {
                    "S"
                },
                vec![],
            ));
            if value.kind == AnnotationKind::Arrow {
                let from = local(value.points[0]);
                let to = local(value.points[1]);
                let dx = to[0] - from[0];
                let dy = to[1] - from[1];
                let length = dx.hypot(dy);
                if length > 0. {
                    let size = (value.width * 5.).max(6.).min(length / 2.);
                    let ux = dx / length;
                    let uy = dy / length;
                    op(&mut ops, "m", &to);
                    op(
                        &mut ops,
                        "l",
                        &[
                            to[0] - ux * size - uy * size / 2.,
                            to[1] - uy * size + ux * size / 2.,
                        ],
                    );
                    op(
                        &mut ops,
                        "l",
                        &[
                            to[0] - ux * size + uy * size / 2.,
                            to[1] - uy * size - ux * size / 2.,
                        ],
                    );
                    ops.push(Operation::new("h", vec![]));
                    ops.push(Operation::new("f", vec![]));
                }
            }
        }
        AnnotationKind::Highlight
        | AnnotationKind::Underline
        | AnnotationKind::StrikeOut
        | AnnotationKind::Squiggly => {
            for quad in effective_quads(value) {
                let points = [
                    local([quad[0], quad[1]]),
                    local([quad[2], quad[3]]),
                    local([quad[4], quad[5]]),
                    local([quad[6], quad[7]]),
                ];
                if value.kind == AnnotationKind::Highlight {
                    for (index, point) in [points[0], points[1], points[3], points[2]]
                        .iter()
                        .enumerate()
                    {
                        op(&mut ops, if index == 0 { "m" } else { "l" }, point);
                    }
                    ops.push(Operation::new("h", vec![]));
                    ops.push(Operation::new("f", vec![]));
                } else {
                    let (start, end) = if value.kind == AnnotationKind::StrikeOut {
                        (
                            [
                                (points[0][0] + points[2][0]) / 2.,
                                (points[0][1] + points[2][1]) / 2.,
                            ],
                            [
                                (points[1][0] + points[3][0]) / 2.,
                                (points[1][1] + points[3][1]) / 2.,
                            ],
                        )
                    } else {
                        (points[2], points[3])
                    };
                    op(&mut ops, "m", &start);
                    if value.kind == AnnotationKind::Squiggly {
                        let dx = end[0] - start[0];
                        let dy = end[1] - start[1];
                        let length = dx.hypot(dy);
                        let count = ((length / 2.).ceil() as usize).clamp(1, 10_000);
                        for n in 1..=count {
                            let fraction = n as f32 / count as f32;
                            let amplitude = if n % 2 == 0 { 0. } else { value.width.max(1.) };
                            let normal = if length > 0. {
                                [-dy / length, dx / length]
                            } else {
                                [0., 1.]
                            };
                            op(
                                &mut ops,
                                "l",
                                &[
                                    start[0] + dx * fraction + normal[0] * amplitude,
                                    start[1] + dy * fraction + normal[1] * amplitude,
                                ],
                            );
                        }
                    } else {
                        op(&mut ops, "l", &end);
                    }
                    ops.push(Operation::new("S", vec![]));
                }
            }
        }
    }
    ops.push(Operation::new("Q", vec![]));
    Ok(doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "FormType" => 1,
            "BBox" => util::array(&[0.,0.,width,height]), "Resources" => resources,
        },
        Content { operations: ops }.encode()?,
    )))
}

pub(crate) fn text_appearance(
    doc: &mut Document,
    fonts: &mut FontState,
    text: &str,
    width: f32,
    height: f32,
    size: f32,
    color: [f32; 3],
    multiline: bool,
    alignment: i64,
) -> Result<(ObjectId, Vec<Operation>)> {
    let normalized = text
        .replace('\t', "    ")
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    if !multiline && normalized.contains('\n') {
        return Err(invalid("single-line field cannot contain line breaks"));
    }
    let font = font::prepare(doc, fonts, &normalized)?;
    let size = if size == 0. {
        if multiline {
            12f32.min((height - 8.).max(1.))
        } else {
            (height - 8.)
                .max(1.)
                .min((width - 8.).max(1.) / font.width(&normalized, 1.).max(1.))
                .min(1000.)
        }
    } else {
        size
    };
    let mut lines = Vec::new();
    for paragraph in normalized.split('\n') {
        let mut line = String::new();
        let mut line_width = 0.;
        for character in paragraph.chars() {
            let character_width = font.width(character.encode_utf8(&mut [0; 4]), size);
            if multiline && !line.is_empty() && line_width + character_width > (width - 8.).max(1.)
            {
                lines.push(std::mem::take(&mut line));
                line_width = 0.;
            }
            line.push(character);
            line_width += character_width;
        }
        lines.push(line);
    }
    let mut ops = Vec::new();
    op(
        &mut ops,
        "re",
        &[2., 2., (width - 4.).max(0.), (height - 4.).max(0.)],
    );
    ops.push(Operation::new("W", vec![]));
    ops.push(Operation::new("n", vec![]));
    op(&mut ops, "rg", &color);
    ops.push(Operation::new("BT", vec![]));
    ops.push(Operation::new(
        "Tf",
        vec![Object::Name(b"F0".to_vec()), Object::Real(size)],
    ));
    let mut baseline = if multiline {
        height - size - 4.
    } else {
        (height - size) / 2. + size * 0.2
    };
    for line in lines {
        let advance = font.width(&line, size);
        let x = match alignment {
            1 => (width - advance) / 2.,
            2 => width - advance - 4.,
            _ => 4.,
        };
        op(&mut ops, "Tm", &[1., 0., 0., 1., x, baseline]);
        ops.push(Operation::new("Tj", vec![font.encode(&line)?]));
        baseline -= size * 1.2;
    }
    ops.push(Operation::new("ET", vec![]));
    Ok((font.id, ops))
}
