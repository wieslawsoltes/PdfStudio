//! Catalog reconciliation for native page selection and document assembly.
//! Work is performed only on the editor's transaction clone. Resource/name
//! conflicts receive deterministic names; existing destination objects are kept.
use crate::{error::invalid, util, PdfError, Result};
use lopdf::{content::Content, dictionary, Dictionary, Document, Object, ObjectId, StringFormat};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap, HashSet},
};

const MAX_TREE_ITEMS: usize = 100_000;

fn array(doc: &Document, dict: &Dictionary, name: &[u8]) -> Result<Vec<Object>> {
    match dict.get(name) {
        Ok(value) => Ok(util::resolve(doc, value)?.as_array()?.clone()),
        Err(_) => Ok(vec![]),
    }
}

pub(super) fn name_tree(doc: &Document, root: &Object) -> Result<BTreeMap<Vec<u8>, Object>> {
    fn visit(
        doc: &Document,
        raw: &Object,
        depth: usize,
        seen: &mut HashSet<ObjectId>,
        count: &mut usize,
        out: &mut BTreeMap<Vec<u8>, Object>,
    ) -> Result<()> {
        if depth >= util::MAX_DEPTH || *count >= MAX_TREE_ITEMS {
            return Err(PdfError::Limit("name tree".into()));
        }
        if let Object::Reference(id) = raw {
            if !seen.insert(*id) {
                return Err(invalid("cyclic or shared name-tree child"));
            }
        }
        *count += 1;
        let node = util::dict(doc, raw)?;
        if node.has(b"Names") && node.has(b"Kids") {
            return Err(invalid("name tree has both Names and Kids"));
        }
        let names = array(doc, node, b"Names")?;
        if names.len() % 2 != 0 {
            return Err(invalid("name tree requires key/value pairs"));
        }
        for pair in names.chunks_exact(2) {
            let key = util::resolve(doc, &pair[0])?.as_str()?.to_vec();
            if out.len() >= MAX_TREE_ITEMS || out.insert(key, pair[1].clone()).is_some() {
                return Err(invalid("duplicate or excessive name-tree entries"));
            }
        }
        for child in array(doc, node, b"Kids")? {
            visit(doc, &child, depth + 1, seen, count, out)?;
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    visit(doc, root, 0, &mut HashSet::new(), &mut 0, &mut out)?;
    Ok(out)
}

fn tree(values: BTreeMap<Vec<u8>, Object>) -> Object {
    Object::Dictionary(
        dictionary! { "Names" => values.into_iter().flat_map(|(key,value)|
        [Object::String(key, StringFormat::Hexadecimal), value]).collect::<Vec<_>>() },
    )
}

fn suffix_name(name: &[u8], suffix: usize) -> Vec<u8> {
    let suffix = format!(" [imported {suffix}]");
    let mut next = name.to_vec();
    if name.starts_with(&[0xfe, 0xff]) {
        next.extend(suffix.encode_utf16().flat_map(u16::to_be_bytes));
    } else if name.starts_with(&[0xff, 0xfe]) {
        next.extend(suffix.encode_utf16().flat_map(u16::to_le_bytes));
    } else {
        next.extend(suffix.as_bytes());
    }
    next
}

fn destinations(doc: &Document) -> Result<BTreeMap<Vec<u8>, Object>> {
    let mut values = BTreeMap::new();
    if let Ok(names) = doc.catalog()?.get(b"Names") {
        if let Ok(raw) = util::dict(doc, names)?.get(b"Dests") {
            values = name_tree(doc, raw)?;
        }
    }
    if let Ok(raw) = doc.catalog()?.get(b"Dests") {
        for (key, value) in util::dict(doc, raw)?.iter() {
            values.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
    Ok(values)
}

fn destination_page(
    doc: &Document,
    raw: &Object,
    names: &BTreeMap<Vec<u8>, Object>,
    depth: usize,
) -> Result<Option<ObjectId>> {
    if depth >= util::MAX_DEPTH {
        return Err(invalid("destination reference cycle"));
    }
    match util::resolve(doc, raw)? {
        Object::Array(values) => Ok(values.first().and_then(|v| v.as_reference().ok())),
        Object::Dictionary(dict) => match dict.get(b"D") {
            Ok(value) => destination_page(doc, value, names, depth + 1),
            Err(_) => Ok(None),
        },
        Object::Name(name) | Object::String(name, _) => match names.get(name) {
            Some(value) => destination_page(doc, value, names, depth + 1),
            None => Ok(None),
        },
        _ => Ok(None),
    }
}

fn prune_outline(
    doc: &mut Document,
    parent: ObjectId,
    kept: &HashSet<ObjectId>,
    names: &BTreeMap<Vec<u8>, Object>,
    seen: &mut HashSet<ObjectId>,
    depth: usize,
) -> Result<usize> {
    if depth >= util::MAX_DEPTH {
        return Err(invalid("outline hierarchy is too deep"));
    }
    let mut current = doc
        .get_dictionary(parent)?
        .get(b"First")
        .and_then(Object::as_reference)
        .ok();
    let mut children = vec![];
    let mut visible = 0;
    while let Some(id) = current {
        if seen.len() >= MAX_TREE_ITEMS || !seen.insert(id) {
            return Err(invalid("cyclic or excessive outline hierarchy"));
        }
        let old = doc.get_dictionary(id)?.clone();
        current = old.get(b"Next").and_then(Object::as_reference).ok();
        let child_count = prune_outline(doc, id, kept, names, seen, depth + 1)?;
        let action = old
            .get(b"A")
            .ok()
            .map(|value| util::dict(doc, value))
            .transpose()?;
        let destination = old.get(b"Dest").ok().or_else(|| {
            action
                .filter(|dict| dict.get(b"S").and_then(Object::as_name).ok() == Some(b"GoTo"))
                .and_then(|dict| dict.get(b"D").ok())
        });
        let removed = destination
            .map(|value| destination_page(doc, value, names, 0))
            .transpose()?
            .flatten()
            .is_some_and(|page| !kept.contains(&page));
        if removed && child_count == 0 {
            continue;
        }
        let node = doc.get_dictionary_mut(id)?;
        if removed {
            node.remove(b"Dest");
            node.remove(b"A");
        }
        node.set("Parent", parent);
        let open = old.get(b"Count").and_then(Object::as_i64).unwrap_or(0) >= 0;
        if child_count > 0 {
            node.set(
                "Count",
                if open {
                    child_count as i64
                } else {
                    -(child_count as i64)
                },
            );
        } else {
            node.remove(b"Count");
        }
        visible += 1 + if open { child_count } else { 0 };
        children.push(id);
    }
    for (i, id) in children.iter().enumerate() {
        let node = doc.get_dictionary_mut(*id)?;
        node.remove(b"Prev");
        node.remove(b"Next");
        if i > 0 {
            node.set("Prev", children[i - 1]);
        }
        if i + 1 < children.len() {
            node.set("Next", children[i + 1]);
        }
    }
    let node = doc.get_dictionary_mut(parent)?;
    if let (Some(first), Some(last)) = (children.first(), children.last()) {
        node.set("First", *first);
        node.set("Last", *last);
    } else {
        node.remove(b"First");
        node.remove(b"Last");
    }
    Ok(visible)
}

/// Remove destinations to pages no longer in the selected page tree, retaining
/// nonlocal actions and outline grouping nodes with surviving children.
pub(super) fn prune(doc: &mut Document, kept: &HashSet<ObjectId>) -> Result<()> {
    let names = destinations(doc)?;
    if let Ok(root) = doc
        .catalog()?
        .get(b"Outlines")
        .and_then(Object::as_reference)
    {
        let visible = prune_outline(doc, root, kept, &names, &mut HashSet::from([root]), 0)?;
        doc.get_dictionary_mut(root)?.set("Count", visible as i64);
    }
    let mut retained = BTreeMap::new();
    for (name, value) in &names {
        if !destination_page(doc, value, &names, 0)?.is_some_and(|page| !kept.contains(&page)) {
            retained.insert(name.clone(), value.clone());
        }
    }
    if !names.is_empty() {
        set_destinations(doc, retained)?;
    }
    rewrite_known_destinations(
        doc,
        &DestinationRewrite {
            names: &names,
            kept: Some(kept),
            renamed: None,
            explicit: false,
            expanded_bytes: Cell::new(0),
        },
    )?;
    crate::accessibility::prune(doc, kept)?;
    Ok(())
}

fn set_destinations(doc: &mut Document, values: BTreeMap<Vec<u8>, Object>) -> Result<()> {
    let mut names = doc
        .catalog()?
        .get(b"Names")
        .ok()
        .map(|v| util::dict(doc, v).cloned())
        .transpose()?
        .unwrap_or_default();
    names.set("Dests", tree(values.clone()));
    // Keep both name and byte-string lookups valid, including older /Dests users.
    let mut legacy = Dictionary::new();
    for (name, value) in values {
        legacy.set(name, value);
    }
    doc.catalog_mut()?.set("Names", names);
    doc.catalog_mut()?.set("Dests", legacy);
    Ok(())
}

/// Rewrites only PDF-defined destination/action slots. Vendor dictionaries may
/// legally use keys such as Dest, A and D with unrelated meanings; they are opaque.
struct DestinationRewrite<'a> {
    names: &'a BTreeMap<Vec<u8>, Object>,
    kept: Option<&'a HashSet<ObjectId>>,
    renamed: Option<&'a HashMap<Vec<u8>, Vec<u8>>>,
    explicit: bool,
    expanded_bytes: Cell<usize>,
}

impl DestinationRewrite<'_> {
    // Shared /Next DAGs must not expand exponentially when actions are made
    // owner-local. Account for direct bytes before each clone, without chasing
    // references to unrelated resources or private document data.
    fn account_action(&self, raw: &Object) -> Result<()> {
        let mut pending = vec![(raw, 0)];
        let mut bytes = self.expanded_bytes.get();
        while let Some((value, depth)) = pending.pop() {
            bytes = bytes.saturating_add(std::mem::size_of::<Object>());
            if depth >= util::MAX_DEPTH || bytes > 64 * 1024 * 1024 {
                return Err(PdfError::Limit("expanded local action graph".into()));
            }
            match value {
                Object::String(value, _) | Object::Name(value) => {
                    bytes = bytes.saturating_add(value.len())
                }
                Object::Array(values) => pending.extend(values.iter().map(|v| (v, depth + 1))),
                Object::Dictionary(dict) => {
                    for (key, value) in dict.iter() {
                        bytes = bytes.saturating_add(key.len());
                        pending.push((value, depth + 1));
                    }
                }
                Object::Stream(_) => {
                    return Err(invalid("action dictionaries cannot contain direct streams"))
                }
                _ => {}
            }
        }
        if bytes > 64 * 1024 * 1024 {
            return Err(PdfError::Limit("expanded local action graph".into()));
        }
        self.expanded_bytes.set(bytes);
        Ok(())
    }

    fn destination(&self, doc: &Document, raw: &Object, depth: usize) -> Result<Option<Object>> {
        if depth >= util::MAX_DEPTH {
            return Err(invalid("cyclic or excessive local destination"));
        }
        if let Some(kept) = self.kept {
            if destination_page(doc, raw, self.names, depth)?.is_some_and(|id| !kept.contains(&id))
            {
                return Ok(None);
            }
        }
        let resolved = util::resolve(doc, raw)?;
        match resolved {
            Object::Name(name) | Object::String(name, _) => {
                if self.explicit {
                    if let Some(value) = self.names.get(name) {
                        return self.destination(doc, value, depth + 1);
                    }
                }
                if let Some(replacement) = self.renamed.and_then(|names| names.get(name)) {
                    return Ok(Some(match resolved {
                        Object::String(_, format) => Object::String(replacement.clone(), *format),
                        _ => Object::Name(replacement.clone()),
                    }));
                }
            }
            Object::Dictionary(dict) if self.explicit && dict.has(b"D") => {
                return self.destination(doc, dict.get(b"D")?, depth + 1);
            }
            Object::Array(_) if self.explicit => return Ok(Some(resolved.clone())),
            _ => {}
        }
        Ok(Some(raw.clone()))
    }

    fn action(&self, doc: &Document, raw: &Object, depth: usize) -> Result<Option<Object>> {
        if depth >= util::MAX_DEPTH {
            return Err(invalid("cyclic or excessive action sequence"));
        }
        let resolved = util::resolve(doc, raw)?;
        self.account_action(resolved)?;
        let mut action = resolved.as_dict()?.clone();
        if action.get(b"S").and_then(Object::as_name).ok() == Some(b"GoTo") {
            if let Ok(raw) = action.get(b"D") {
                let Some(value) = self.destination(doc, raw, 0)? else {
                    return Ok(None);
                };
                action.set("D", value);
            }
        }
        if let Ok(next) = action.get(b"Next").cloned() {
            let value = match util::resolve(doc, &next)? {
                Object::Array(values) => {
                    if values.len() > MAX_TREE_ITEMS {
                        return Err(PdfError::Limit("action sequence".into()));
                    }
                    let mut output = Vec::with_capacity(values.len());
                    for value in values {
                        if let Some(value) = self.action(doc, value, depth + 1)? {
                            output.push(value);
                        }
                    }
                    (!output.is_empty()).then_some(Object::Array(output))
                }
                _ => self.action(doc, &next, depth + 1)?,
            };
            if let Some(value) = value {
                action.set("Next", value);
            } else {
                action.remove(b"Next");
            }
        }
        Ok(Some(Object::Dictionary(action)))
    }

    fn owner(
        &self,
        doc: &Document,
        node: &mut Dictionary,
        has_dest: bool,
        has_action: bool,
    ) -> Result<()> {
        if has_dest {
            if let Ok(raw) = node.get(b"Dest").cloned() {
                if let Some(value) = self.destination(doc, &raw, 0)? {
                    node.set("Dest", value);
                } else {
                    node.remove(b"Dest");
                }
            }
        }
        if has_action {
            if let Ok(raw) = node.get(b"A").cloned() {
                if let Some(value) = self.action(doc, &raw, 0)? {
                    node.set("A", value);
                } else {
                    node.remove(b"A");
                }
            }
        }
        if let Ok(raw) = node.get(b"AA") {
            let mut actions = util::dict(doc, raw)?.clone();
            let keys = actions
                .iter()
                .map(|(key, _)| key.clone())
                .collect::<Vec<_>>();
            for key in keys {
                if let Some(value) = self.action(doc, actions.get(&key)?, 0)? {
                    actions.set(key, value);
                } else {
                    actions.remove(&key);
                }
            }
            node.set("AA", actions);
        }
        Ok(())
    }
}

fn rewrite_known_destinations(
    doc: &mut Document,
    transform: &DestinationRewrite<'_>,
) -> Result<()> {
    // Page and annotation owners, including direct annotation dictionaries.
    for page_id in crate::pages::list(doc, MAX_TREE_ITEMS)? {
        let mut page = doc.get_dictionary(page_id)?.clone();
        transform.owner(doc, &mut page, false, false)?;
        if page.has(b"Annots") {
            let mut annots = array(doc, &page, b"Annots")?;
            for raw in &mut annots {
                let mut node = util::dict(doc, raw)?.clone();
                let link = node.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Link");
                let action = matches!(
                    node.get(b"Subtype").and_then(Object::as_name).ok(),
                    Some(b"Link" | b"Widget" | b"Screen")
                );
                transform.owner(doc, &mut node, link, action)?;
                if let Object::Reference(id) = raw {
                    doc.objects.insert(*id, Object::Dictionary(node));
                } else {
                    *raw = Object::Dictionary(node);
                }
            }
            page.set("Annots", annots);
        }
        doc.objects.insert(page_id, Object::Dictionary(page));
    }
    // Only reachable outline items are destination owners.
    if let Ok(root) = doc
        .catalog()?
        .get(b"Outlines")
        .and_then(Object::as_reference)
    {
        let mut pending = vec![root];
        let mut seen = HashSet::new();
        while let Some(id) = pending.pop() {
            if seen.len() >= MAX_TREE_ITEMS || !seen.insert(id) {
                return Err(invalid("cyclic outline hierarchy"));
            }
            let mut node = doc.get_dictionary(id)?.clone();
            if id != root {
                transform.owner(doc, &mut node, true, true)?;
            }
            for key in [b"First".as_slice(), b"Next"] {
                if let Ok(id) = node.get(key).and_then(Object::as_reference) {
                    pending.push(id);
                }
            }
            doc.objects.insert(id, Object::Dictionary(node));
        }
    }
    // Field actions may be inherited through non-widget grouping fields.
    if let Ok(form) = doc.catalog()?.get(b"AcroForm") {
        let mut pending = array(doc, util::dict(doc, form)?, b"Fields")?;
        let mut seen = HashSet::new();
        while let Some(raw) = pending.pop() {
            let id = raw.as_reference()?;
            if seen.len() >= MAX_TREE_ITEMS || !seen.insert(id) {
                return Err(invalid("cyclic form hierarchy"));
            }
            let mut node = doc.get_dictionary(id)?.clone();
            let widget = node.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Widget");
            transform.owner(doc, &mut node, false, widget)?;
            pending.extend(array(doc, &node, b"Kids")?);
            doc.objects.insert(id, Object::Dictionary(node));
        }
    }
    let mut catalog = doc.catalog()?.clone();
    transform.owner(doc, &mut catalog, false, false)?;
    if let Ok(raw) = catalog.get(b"OpenAction").cloned() {
        let value = match util::resolve(doc, &raw)? {
            Object::Dictionary(dict) if dict.has(b"S") => transform.action(doc, &raw, 0)?,
            _ => transform.destination(doc, &raw, 0)?,
        };
        if let Some(value) = value {
            catalog.set("OpenAction", value);
        } else {
            catalog.remove(b"OpenAction");
        }
    }
    *doc.catalog_mut()? = catalog;
    Ok(())
}

/// Duplicated self-links follow their new page; cross-page links retain the
/// existing destination page. Resolve names before dropping the copied catalog.
pub(super) fn explicit_destinations(doc: &mut Document, kept: &HashSet<ObjectId>) -> Result<()> {
    let names = destinations(doc)?;
    rewrite_known_destinations(
        doc,
        &DestinationRewrite {
            names: &names,
            kept: Some(kept),
            renamed: None,
            explicit: true,
            expanded_bytes: Cell::new(0),
        },
    )
}

/// Reconcile names before copying source objects so only source-local actions
/// are rewritten on collision; destination links retain their original meaning.
pub(super) fn rename_destinations(dest: &Document, source: &mut Document) -> Result<()> {
    let occupied = destinations(dest)?;
    let mut source_names = destinations(source)?;
    let mut used = occupied.keys().cloned().collect::<HashSet<_>>();
    let mut renamed = HashMap::new();
    let mut output = BTreeMap::new();
    for (name, value) in std::mem::take(&mut source_names) {
        let mut unique = name.clone();
        let mut n = 2;
        while used.contains(&unique) {
            unique = suffix_name(&name, n);
            n += 1;
        }
        used.insert(unique.clone());
        if unique != name {
            renamed.insert(name, unique.clone());
        }
        output.insert(unique, value);
    }
    if !renamed.is_empty() {
        let names = destinations(source)?;
        let transform = DestinationRewrite {
            names: &names,
            kept: None,
            renamed: Some(&renamed),
            explicit: false,
            expanded_bytes: Cell::new(0),
        };
        rewrite_known_destinations(source, &transform)?;
        // Named destinations may themselves alias another named destination.
        for value in output.values_mut() {
            let resolved = util::resolve(source, value)?;
            if let Object::Dictionary(dict) = resolved {
                let mut dict = dict.clone();
                if let Ok(raw) = dict.get(b"D") {
                    if let Some(value) = transform.destination(source, raw, 0)? {
                        dict.set("D", value);
                    }
                }
                *value = Object::Dictionary(dict);
            } else if let Some(replacement) = transform.destination(source, value, 0)? {
                *value = replacement;
            }
        }
    }
    if !output.is_empty() {
        set_destinations(source, output)?;
    }
    Ok(())
}

pub(super) fn merge_names(dest: &mut Document, source: &Document) -> Result<()> {
    let mut names = dest
        .catalog()?
        .get(b"Names")
        .ok()
        .map(|v| util::dict(dest, v).cloned())
        .transpose()?
        .unwrap_or_default();
    if let Ok(raw) = source.catalog()?.get(b"Names") {
        for (category, raw) in util::dict(source, raw)?.iter() {
            if category == b"Dests" {
                continue;
            }
            // Private /Names categories are not necessarily name trees. Keep
            // unfamiliar payloads opaque, including dictionaries named Dest.
            let recognized = matches!(
                category.as_slice(),
                b"AP"
                    | b"JavaScript"
                    | b"Pages"
                    | b"Templates"
                    | b"IDS"
                    | b"URLS"
                    | b"EmbeddedFiles"
                    | b"AlternatePresentations"
                    | b"Renditions"
            );
            if !recognized {
                if !names.has(category) {
                    names.set(category.clone(), raw.clone());
                }
                continue;
            }
            let incoming = name_tree(source, raw)?;
            let mut existing = names
                .get(category)
                .ok()
                .map(|v| name_tree(dest, v))
                .transpose()?
                .unwrap_or_default();
            for (name, value) in incoming {
                let mut unique = name.clone();
                let mut n = 2;
                while existing.contains_key(&unique) {
                    unique = suffix_name(&name, n);
                    n += 1;
                }
                existing.insert(unique, value);
            }
            names.set(category.clone(), tree(existing));
        }
    }
    if !names.is_empty() {
        dest.catalog_mut()?.set("Names", names);
    }
    let mut named = destinations(dest)?;
    named.extend(destinations(source)?);
    if !named.is_empty() {
        set_destinations(dest, named)?;
    }
    for key in [b"AF".as_slice(), b"OutputIntents"] {
        let mut existing = array(dest, dest.catalog()?, key)?;
        existing.extend(array(source, source.catalog()?, key)?);
        if !existing.is_empty() {
            dest.catalog_mut()?.set(key.to_vec(), existing);
        }
    }
    Ok(())
}

fn rewrite_da(
    doc: &mut Document,
    id: ObjectId,
    renamed: &HashMap<(Vec<u8>, Vec<u8>), Vec<u8>>,
    fallback: &Dictionary,
    seen: &mut HashSet<ObjectId>,
    depth: usize,
) -> Result<()> {
    if depth >= util::MAX_DEPTH || !seen.insert(id) {
        return Err(invalid("cyclic imported form tree"));
    }
    let mut node = doc.get_dictionary(id)?.clone();
    for key in [b"DA".as_slice(), b"Q"] {
        if !node.has(key) {
            if let Ok(value) = fallback.get(key) {
                node.set(key.to_vec(), value.clone());
            }
        }
    }
    let appearance = node
        .get(b"DA")
        .ok()
        .map(|value| util::resolve(doc, value).cloned())
        .transpose()?;
    if let Some(Object::String(bytes, format)) = appearance {
        if bytes.len() > 64 * 1024 {
            return Err(PdfError::Limit("form default appearance".into()));
        }
        let mut content = Content::decode(&bytes)?;
        for operation in &mut content.operations {
            // Only names in default appearances are remapped; appearance stream
            // resource dictionaries already travel with their own scopes.
            let category: &[u8] = match operation.operator.as_str() {
                "Tf" => b"Font",
                "cs" | "CS" => b"ColorSpace",
                "gs" => b"ExtGState",
                "scn" | "SCN" => b"Pattern",
                "Do" => b"XObject",
                "sh" => b"Shading",
                "BDC" | "DP" => b"Properties",
                _ => continue,
            };
            for operand in &mut operation.operands {
                if let Object::Name(name) = operand {
                    if let Some(value) = renamed.get(&(category.to_vec(), name.clone())) {
                        *name = value.clone();
                    }
                }
            }
        }
        node.set("DA", Object::String(content.encode()?, format));
    }
    let kids = array(doc, &node, b"Kids")?;
    doc.objects.insert(id, Object::Dictionary(node));
    for child in kids {
        rewrite_da(
            doc,
            child.as_reference()?,
            renamed,
            &Dictionary::new(),
            seen,
            depth + 1,
        )?;
    }
    Ok(())
}

pub(super) fn merge_forms(
    dest: &mut Document,
    source: &Document,
    warnings: &mut Vec<String>,
) -> Result<()> {
    let Some(source_raw) = source.catalog()?.get(b"AcroForm").ok() else {
        return Ok(());
    };
    let incoming = util::dict(source, source_raw)?.clone();
    if incoming.has(b"XFA") || crate::forms::has_xfa(dest) {
        return Err(PdfError::Unsupported(
            "XFA page assembly requires reauthoring the XFA packet hierarchy".into(),
        ));
    }
    let mut form = dest
        .catalog()?
        .get(b"AcroForm")
        .ok()
        .map(|v| util::dict(dest, v).cloned())
        .transpose()?
        .unwrap_or_default();
    let mut fields = array(dest, &form, b"Fields")?;
    let roots = array(source, &incoming, b"Fields")?;
    if roots.is_empty() {
        return Ok(());
    }
    let mut occupied = fields
        .iter()
        .map(|v| util::dict(dest, v).map(|d| util::dict_text(dest, d, b"T").unwrap_or_default()))
        .collect::<Result<HashSet<_>>>()?;
    let mut resources = form
        .get(b"DR")
        .ok()
        .map(|v| util::dict(dest, v).cloned())
        .transpose()?
        .unwrap_or_default();
    let mut renamed = HashMap::new();
    if let Ok(raw) = incoming.get(b"DR") {
        for (category, raw) in util::dict(source, raw)?.iter() {
            if category == b"ProcSet" {
                continue;
            }
            let source_entries = util::dict(source, raw)?;
            let mut entries = resources
                .get(category)
                .ok()
                .map(|v| util::dict(dest, v).cloned())
                .transpose()?
                .unwrap_or_default();
            for (name, value) in source_entries.iter() {
                let mut unique = name.clone();
                let mut n = 2;
                while entries.has(&unique) {
                    unique = name.clone();
                    unique.extend(format!("_{n}").as_bytes());
                    n += 1;
                }
                if unique != *name {
                    renamed.insert((category.clone(), name.clone()), unique.clone());
                }
                entries.set(unique, value.clone());
            }
            resources.set(category.clone(), entries);
        }
    }
    for raw in roots {
        let id = raw.as_reference()?;
        let name =
            util::dict_text(dest, dest.get_dictionary(id)?, b"T").unwrap_or_else(|| "Field".into());
        let mut unique = name.clone();
        let mut n = 2;
        while occupied.contains(&unique) {
            unique = format!("{name}_{n}");
            n += 1;
        }
        occupied.insert(unique.clone());
        if unique != name || !dest.get_dictionary(id)?.has(b"T") {
            dest.get_dictionary_mut(id)?
                .set("T", lopdf::text_string(&unique));
            warnings.push(format!(
                "Imported field '{name}' was renamed to '{unique}' to keep values independent."
            ));
        }
        rewrite_da(dest, id, &renamed, &incoming, &mut HashSet::new(), 0)?;
        fields.push(raw);
    }
    form.set("Fields", fields);
    form.set("DR", resources);
    let mut order = array(dest, &form, b"CO")?;
    order.extend(array(source, &incoming, b"CO")?);
    if !order.is_empty() {
        form.set("CO", order);
    }
    if incoming
        .get(b"NeedAppearances")
        .and_then(Object::as_bool)
        .unwrap_or(false)
    {
        form.set("NeedAppearances", true);
    }
    for (key, value) in incoming.iter() {
        if !form.has(key)
            && !matches!(
                key.as_slice(),
                b"Fields" | b"DR" | b"CO" | b"DA" | b"Q" | b"XFA"
            )
        {
            form.set(key.clone(), value.clone());
        }
    }
    let id = dest.add_object(form);
    dest.catalog_mut()?.set("AcroForm", id);
    Ok(())
}

pub(super) fn merge_outlines(dest: &mut Document, source: &Document) -> Result<()> {
    let Some(source_root) = source
        .catalog()?
        .get(b"Outlines")
        .ok()
        .and_then(|v| v.as_reference().ok())
    else {
        return Ok(());
    };
    let source_node = source.get_dictionary(source_root)?;
    let Some(first) = source_node
        .get(b"First")
        .ok()
        .and_then(|v| v.as_reference().ok())
    else {
        return Ok(());
    };
    let last = source_node.get(b"Last")?.as_reference()?;
    let dest_root = match dest
        .catalog()?
        .get(b"Outlines")
        .ok()
        .and_then(|v| v.as_reference().ok())
    {
        Some(id) => id,
        None => {
            dest.catalog_mut()?.set("Outlines", source_root);
            return Ok(());
        }
    };
    let old = dest.get_dictionary(dest_root)?.clone();
    let count = old
        .get(b"Count")
        .and_then(Object::as_i64)
        .unwrap_or(0)
        .max(0)
        + source_node
            .get(b"Count")
            .and_then(Object::as_i64)
            .unwrap_or(0)
            .max(0);
    if let Ok(tail) = old.get(b"Last").and_then(Object::as_reference) {
        dest.get_dictionary_mut(tail)?.set("Next", first);
        dest.get_dictionary_mut(first)?.set("Prev", tail);
    } else {
        dest.get_dictionary_mut(dest_root)?.set("First", first);
    }
    let mut current = Some(first);
    let mut seen = HashSet::new();
    while let Some(id) = current {
        if !seen.insert(id) || seen.len() > MAX_TREE_ITEMS {
            return Err(invalid("cyclic imported outlines"));
        }
        let node = dest.get_dictionary_mut(id)?;
        node.set("Parent", dest_root);
        current = node.get(b"Next").and_then(Object::as_reference).ok();
    }
    let node = dest.get_dictionary_mut(dest_root)?;
    node.set("Last", last);
    node.set("Count", count);
    Ok(())
}

pub(super) fn preserve_extensions(dest: &mut Document, source: &Document) -> Result<()> {
    for (key, value) in source.catalog()?.iter() {
        if matches!(
            key.as_slice(),
            b"Type"
                | b"Pages"
                | b"AcroForm"
                | b"Names"
                | b"Dests"
                | b"Outlines"
                | b"PageLabels"
                | b"OpenAction"
                | b"AA"
                | b"StructTreeRoot"
                | b"MarkInfo"
                | b"AF"
                | b"OutputIntents"
                | b"OCProperties"
        ) {
            continue;
        }
        if !dest.catalog()?.has(key) {
            dest.catalog_mut()?.set(key.clone(), value.clone());
        }
    }
    Ok(())
}

pub(super) fn labels(doc: &Document, count: usize) -> Result<Option<Vec<Dictionary>>> {
    fn visit(
        doc: &Document,
        raw: &Object,
        depth: usize,
        seen: &mut HashSet<ObjectId>,
        out: &mut BTreeMap<usize, Dictionary>,
        count: usize,
    ) -> Result<()> {
        if depth >= util::MAX_DEPTH || seen.len() > MAX_TREE_ITEMS {
            return Err(PdfError::Limit("page-label tree".into()));
        }
        if let Object::Reference(id) = raw {
            if !seen.insert(*id) {
                return Err(invalid("cyclic page-label tree"));
            }
        }
        let node = util::dict(doc, raw)?;
        let nums = array(doc, node, b"Nums")?;
        if nums.len() % 2 != 0 || nums.len() > count.saturating_mul(2) {
            return Err(invalid("invalid page-label entries"));
        }
        for pair in nums.chunks_exact(2) {
            let index = util::resolve(doc, &pair[0])?.as_i64()?;
            if index < 0 || index as usize >= count || out.contains_key(&(index as usize)) {
                return Err(invalid("invalid page-label index"));
            }
            let label = util::dict(doc, &pair[1])?.clone();
            if let Ok(start) = label.get(b"St") {
                if util::resolve(doc, start)?.as_i64()? < 1 {
                    return Err(invalid("page-label start must be positive"));
                }
            }
            out.insert(index as usize, label);
        }
        for kid in array(doc, node, b"Kids")? {
            visit(doc, &kid, depth + 1, seen, out, count)?;
        }
        Ok(())
    }
    let Ok(raw) = doc.catalog()?.get(b"PageLabels") else {
        return Ok(None);
    };
    let mut ranges = BTreeMap::new();
    visit(doc, raw, 0, &mut HashSet::new(), &mut ranges, count)?;
    let mut out = Vec::with_capacity(count);
    for page in 0..count {
        let mut label = Dictionary::new();
        if let Some((start, range)) = ranges.range(..=page).next_back() {
            label = range.clone();
            if label.has(b"S") {
                let base = label
                    .get(b"St")
                    .ok()
                    .map(|v| util::resolve(doc, v).and_then(|v| Ok(v.as_i64()?)))
                    .transpose()?
                    .unwrap_or(1);
                let number = base
                    .checked_add((page - start) as i64)
                    .ok_or_else(|| invalid("page-label number overflow"))?;
                label.set("St", number);
            }
        }
        out.push(label);
    }
    Ok(Some(out))
}

pub(super) fn set_labels(doc: &mut Document, labels: Option<Vec<Dictionary>>) -> Result<()> {
    if let Some(labels) = labels {
        let mut root = doc
            .catalog()?
            .get(b"PageLabels")
            .ok()
            .map(|v| util::dict(doc, v).cloned())
            .transpose()?
            .unwrap_or_default();
        root.remove(b"Kids");
        root.remove(b"Limits");
        root.set(
            "Nums",
            labels
                .into_iter()
                .enumerate()
                .flat_map(|(index, label)| {
                    [Object::Integer(index as i64), Object::Dictionary(label)]
                })
                .collect::<Vec<_>>(),
        );
        doc.catalog_mut()?.set("PageLabels", root);
    } else {
        doc.catalog_mut()?.remove(b"PageLabels");
    }
    Ok(())
}
