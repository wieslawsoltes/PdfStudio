//! Tagged-PDF structure authoring and assembly. These are structural diagnostics
//! and explicit authoring operations, not PDF/UA or WCAG certification. Human
//! review remains necessary for semantic roles, reading order and alternatives.
use crate::{
    content,
    error::invalid,
    layer_tools::{id_string, parse_id},
    pages, util, CMapRegistry, EditOutcome, PdfError, Result,
};
use lopdf::{
    content::{Content, Operation},
    dictionary, Dictionary, Document, Object, ObjectId, Stream,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

const MAX_NODES: usize = 100_000;
const MAX_ITEMS: usize = 1_000_000;
const MAX_MCID: usize = 100_000;
const MAX_DEPTH: usize = 128;
const INSPECTION_STREAM_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AccessibilityIssue {
    pub severity: String,
    pub code: String,
    pub message: String,
    pub node: Option<String>,
    pub page: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StructureContent {
    MarkedContent {
        page: Option<usize>,
        mcid: usize,
        stream: Option<String>,
    },
    Object {
        page: Option<usize>,
        id: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StructureNode {
    pub id: String,
    pub parent: Option<String>,
    pub role: String,
    pub mapped_role: String,
    pub page: Option<usize>,
    pub title: Option<String>,
    pub alt_text: Option<String>,
    pub actual_text: Option<String>,
    pub language: Option<String>,
    pub children: Vec<String>,
    pub content: Vec<StructureContent>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AccessibilityReport {
    pub tagged: bool,
    pub language: Option<String>,
    pub root: Option<String>,
    pub roots: Vec<String>,
    pub nodes: Vec<StructureNode>,
    pub issues: Vec<AccessibilityIssue>,
    pub marked_content_count: usize,
    pub object_reference_count: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StructurePatch {
    pub role: Option<String>,
    pub alt_text: Option<String>,
    pub actual_text: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
    /// Explicit removal avoids conflating an omitted field with an empty value.
    #[serde(default)]
    pub clear: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AccessibilityCommand {
    SetLanguage {
        language: Option<String>,
    },
    PatchNode {
        id: String,
        patch: StructurePatch,
    },
    CreateNode {
        parent: Option<String>,
        index: usize,
        role: String,
        page: Option<usize>,
    },
    MoveNode {
        id: String,
        parent: Option<String>,
        index: usize,
    },
    ReorderChildren {
        parent: Option<String>,
        children: Vec<String>,
    },
    /// Ungroup a structure element by promoting all its children and content.
    /// Content cannot be promoted directly into StructTreeRoot.
    DeleteNode {
        id: String,
    },
    /// Explicitly mark native text objects and painted graphics on untagged
    /// pages. Empty pages selects all pages that currently have no tags.
    AutoTag {
        #[serde(default)]
        pages: Vec<usize>,
        #[serde(default)]
        language: Option<String>,
    },
    RebuildParentTree,
}

#[derive(Clone)]
struct Node {
    id: ObjectId,
    parent: ObjectId,
    dict: Dictionary,
    kids: Vec<Object>,
}
struct Tree {
    root: ObjectId,
    dict: Dictionary,
    kids: Vec<Object>,
    nodes: Vec<Node>,
}
#[derive(Clone)]
struct Binding {
    owner: ObjectId,
    mcid: Option<usize>,
    parent: ObjectId,
    page: Option<ObjectId>,
}

fn issue(
    code: &str,
    message: impl Into<String>,
    node: Option<ObjectId>,
    page: Option<usize>,
    error: bool,
) -> AccessibilityIssue {
    AccessibilityIssue {
        severity: if error { "error" } else { "warning" }.into(),
        code: code.into(),
        message: message.into(),
        node: node.map(id_string),
        page,
    }
}
fn kids(doc: &Document, dict: &Dictionary) -> Result<Vec<Object>> {
    let Some(value) = dict.get(b"K").ok() else {
        return Ok(vec![]);
    };
    match util::resolve(doc, value)? {
        Object::Array(values) => Ok(values.clone()),
        Object::Null => Err(invalid("null structure child")),
        _ => Ok(vec![value.clone()]),
    }
}
fn element(doc: &Document, value: &Object) -> Result<Option<ObjectId>> {
    let resolved = util::resolve(doc, value)?;
    if let Object::Dictionary(dict) = resolved {
        if dict.get(b"Type").and_then(Object::as_name).ok() == Some(b"StructElem")
            || (dict.has(b"S") && dict.has(b"P"))
        {
            return Ok(Some(value.as_reference().map_err(|_| {
                invalid("structure elements must be indirect objects")
            })?));
        }
    }
    Ok(None)
}
fn read_tree(doc: &Document) -> Result<Option<Tree>> {
    let Some(raw) = doc.catalog()?.get(b"StructTreeRoot").ok() else {
        return Ok(None);
    };
    let root = raw
        .as_reference()
        .map_err(|_| invalid("StructTreeRoot must be an indirect object"))?;
    let dict = doc.get_dictionary(root)?.clone();
    if dict.get(b"Type").and_then(Object::as_name).ok() != Some(b"StructTreeRoot") {
        return Err(invalid("invalid structure root type"));
    }
    let root_kids = kids(doc, &dict)?;
    let mut nodes = vec![];
    let mut seen = HashSet::from([root]);
    let mut work = 0;
    fn visit(
        doc: &Document,
        values: &[Object],
        parent: ObjectId,
        root: ObjectId,
        nodes: &mut Vec<Node>,
        seen: &mut HashSet<ObjectId>,
        work: &mut usize,
        depth: usize,
    ) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(PdfError::Limit("structure hierarchy depth".into()));
        }
        for value in values {
            *work += 1;
            if *work > MAX_ITEMS {
                return Err(PdfError::Limit("structure content items".into()));
            }
            if let Some(id) = element(doc, value)? {
                if !seen.insert(id) {
                    return Err(invalid("cyclic or multiply-parented structure element"));
                }
                if nodes.len() >= MAX_NODES {
                    return Err(PdfError::Limit("structure element count".into()));
                }
                let dict = doc.get_dictionary(id)?.clone();
                let children = kids(doc, &dict)?;
                nodes.push(Node {
                    id,
                    parent,
                    dict,
                    kids: children.clone(),
                });
                visit(doc, &children, id, root, nodes, seen, work, depth + 1)?;
            } else if parent == root {
                return Err(invalid(
                    "StructTreeRoot may contain only structure elements",
                ));
            } else {
                validate_content_item(doc, value)?;
            }
        }
        Ok(())
    }
    visit(
        doc, &root_kids, root, root, &mut nodes, &mut seen, &mut work, 0,
    )?;
    Ok(Some(Tree {
        root,
        dict,
        kids: root_kids,
        nodes,
    }))
}
fn validate_content_item(doc: &Document, value: &Object) -> Result<()> {
    match util::resolve(doc, value)? {
        Object::Integer(value) if *value >= 0 && *value < MAX_MCID as i64 => Ok(()),
        Object::Dictionary(dict) => match dict.get(b"Type")?.as_name()? {
            b"MCR" => {
                mcid(doc, dict.get(b"MCID")?)?;
                Ok(())
            }
            b"OBJR" => {
                dict.get(b"Obj")?.as_reference()?;
                Ok(())
            }
            _ => Err(invalid("unknown structure content item")),
        },
        _ => Err(invalid("invalid structure content item")),
    }
}
fn mcid(doc: &Document, value: &Object) -> Result<usize> {
    let value = util::resolve(doc, value)?.as_i64()?;
    if value < 0 || value >= MAX_MCID as i64 {
        return Err(PdfError::Limit("marked-content identifier range".into()));
    }
    Ok(value as usize)
}
fn page_of(dict: &Dictionary) -> Result<Option<ObjectId>> {
    dict.get(b"Pg")
        .ok()
        .map(|v| Ok(v.as_reference()?))
        .transpose()
}
fn binding(doc: &Document, node: &Node, value: &Object) -> Result<Option<Binding>> {
    if element(doc, value)?.is_some() {
        return Ok(None);
    }
    let own_page = page_of(&node.dict)?;
    Ok(Some(match util::resolve(doc, value)? {
        Object::Integer(_) => Binding {
            owner: own_page
                .ok_or_else(|| invalid("integer MCID requires its structure element's Pg"))?,
            mcid: Some(mcid(doc, value)?),
            parent: node.id,
            page: own_page,
        },
        Object::Dictionary(dict) => {
            let page = page_of(dict)?.or(own_page);
            match dict.get(b"Type")?.as_name()? {
                b"MCR" => {
                    let stream = dict
                        .get(b"Stm")
                        .ok()
                        .map(Object::as_reference)
                        .transpose()?;
                    if let Some(stream) = stream {
                        doc.get_object(stream)?.as_stream()?;
                    }
                    Binding {
                        owner: stream.or(page).ok_or_else(|| {
                            invalid("marked-content reference has no page or stream")
                        })?,
                        mcid: Some(mcid(doc, dict.get(b"MCID")?)?),
                        parent: node.id,
                        page,
                    }
                }
                b"OBJR" => {
                    let owner = dict.get(b"Obj")?.as_reference()?;
                    doc.get_object(owner)?;
                    Binding {
                        owner,
                        mcid: None,
                        parent: node.id,
                        page,
                    }
                }
                _ => return Err(invalid("invalid structure content reference")),
            }
        }
        _ => return Err(invalid("invalid structure child")),
    }))
}
fn bindings(doc: &Document, tree: &Tree) -> Result<Vec<Binding>> {
    let mut output = vec![];
    for node in &tree.nodes {
        for value in &node.kids {
            if let Some(value) = binding(doc, node, value)? {
                output.push(value);
            }
        }
    }
    Ok(output)
}
fn mapped_role(doc: &Document, tree: &Tree, value: &[u8]) -> Result<String> {
    let role_map = tree
        .dict
        .get(b"RoleMap")
        .ok()
        .map(|v| util::dict(doc, v))
        .transpose()?;
    let mut role = value.to_vec();
    let mut seen = HashSet::new();
    while let Some(value) = role_map.and_then(|map| map.get(&role).ok()) {
        if !seen.insert(role.clone()) || seen.len() > MAX_DEPTH {
            return Err(invalid("cyclic structure RoleMap"));
        }
        role = util::resolve(doc, value)?.as_name()?.to_vec();
    }
    Ok(String::from_utf8_lossy(&role).into_owned())
}
fn number_tree(doc: &Document, value: &Object) -> Result<BTreeMap<i64, Object>> {
    fn visit(
        doc: &Document,
        value: &Object,
        output: &mut BTreeMap<i64, Object>,
        seen: &mut HashSet<ObjectId>,
        work: &mut usize,
        depth: usize,
    ) -> Result<()> {
        *work += 1;
        if depth > MAX_DEPTH || *work > MAX_ITEMS {
            return Err(PdfError::Limit("structure parent number tree".into()));
        }
        if let Object::Reference(id) = value {
            if !seen.insert(*id) {
                return Err(invalid("cyclic structure parent number tree"));
            }
        }
        let dict = util::dict(doc, value)?;
        if let Ok(values) = dict.get(b"Nums") {
            let values = util::resolve(doc, values)?.as_array()?;
            if values.len() % 2 != 0 {
                return Err(invalid("odd number-tree Nums array"));
            }
            for pair in values.chunks_exact(2) {
                *work += 1;
                if *work > MAX_ITEMS {
                    return Err(PdfError::Limit("structure parent number tree".into()));
                }
                let key = util::resolve(doc, &pair[0])?.as_i64()?;
                if key < 0 || output.insert(key, pair[1].clone()).is_some() {
                    return Err(invalid(
                        "duplicate or negative structure parent number-tree key",
                    ));
                }
            }
        }
        if let Ok(values) = dict.get(b"Kids") {
            for value in util::resolve(doc, values)?.as_array()? {
                visit(doc, value, output, seen, work, depth + 1)?;
            }
        }
        Ok(())
    }
    let mut output = BTreeMap::new();
    visit(doc, value, &mut output, &mut HashSet::new(), &mut 0, 0)?;
    Ok(output)
}
fn owner_dict(doc: &Document, id: ObjectId) -> Result<&Dictionary> {
    match doc.get_object(id)? {
        Object::Stream(stream) => Ok(&stream.dict),
        Object::Dictionary(dict) => Ok(dict),
        _ => Err(invalid(
            "structural content owner is not a dictionary or stream",
        )),
    }
}
fn owner_dict_mut(doc: &mut Document, id: ObjectId) -> Result<&mut Dictionary> {
    match doc.get_object_mut(id)? {
        Object::Stream(stream) => Ok(&mut stream.dict),
        Object::Dictionary(dict) => Ok(dict),
        _ => Err(invalid(
            "structural content owner is not a dictionary or stream",
        )),
    }
}

pub fn inspect(doc: &Document, max_pages: usize) -> Result<AccessibilityReport> {
    let page_ids = pages::list(doc, max_pages)?;
    let page_indices = page_ids
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect::<HashMap<_, _>>();
    let language = util::dict_text(doc, doc.catalog()?, b"Lang");
    let Some(tree) = read_tree(doc)? else {
        return Ok(AccessibilityReport { language, issues:vec![issue("untagged_document","This document has no logical structure tree. Explicit tagging can establish native content associations for review.",None,None,false)], ..Default::default() });
    };
    let marked = doc
        .catalog()?
        .get(b"MarkInfo")
        .ok()
        .map(|v| util::dict(doc, v))
        .transpose()?
        .and_then(|v| v.get(b"Marked").ok())
        .and_then(|v| v.as_bool().ok())
        .unwrap_or(false);
    let mut report = AccessibilityReport {
        tagged: marked,
        language,
        root: Some(id_string(tree.root)),
        roots: tree
            .kids
            .iter()
            .map(|v| Ok(id_string(v.as_reference()?)))
            .collect::<Result<_>>()?,
        ..Default::default()
    };
    if !marked {
        report.issues.push(issue(
            "marked_flag",
            "The structure tree exists but MarkInfo/Marked is not true.",
            None,
            None,
            true,
        ));
    }
    if report.language.as_deref().is_none_or(str::is_empty) {
        report.issues.push(issue(
            "document_language",
            "Set the document's natural language for assistive technology.",
            None,
            None,
            false,
        ));
    }
    let mut associations = vec![];
    for node in &tree.nodes {
        let page = page_of(&node.dict)?;
        let index = page.and_then(|id| page_indices.get(&id).copied());
        if page.is_some() && index.is_none() {
            report.issues.push(issue(
                "removed_page",
                "This structure element references a page outside the page tree.",
                Some(node.id),
                None,
                true,
            ));
        }
        if node.dict.get(b"P").and_then(Object::as_reference).ok() != Some(node.parent) {
            report.issues.push(issue(
                "parent_link",
                "The element's P reference does not match its position in the structure tree.",
                Some(node.id),
                index,
                true,
            ));
        }
        let role = String::from_utf8_lossy(util::resolve(doc, node.dict.get(b"S")?)?.as_name()?)
            .into_owned();
        let mapped = match if node.dict.has(b"NS") {
            Ok(role.clone())
        } else {
            mapped_role(doc, &tree, role.as_bytes())
        } {
            Ok(role) => role,
            Err(error) => {
                report.issues.push(issue(
                    "role_map",
                    error.to_string(),
                    Some(node.id),
                    index,
                    true,
                ));
                role.clone()
            }
        };
        let alt = util::dict_text(doc, &node.dict, b"Alt");
        if matches!(mapped.as_str(), "Figure" | "Formula")
            && alt.as_deref().is_none_or(str::is_empty)
            && !node.dict.has(b"ActualText")
        {
            report.issues.push(issue(
                "alternative_text",
                "Provide a meaningful alternative for this figure or formula.",
                Some(node.id),
                index,
                false,
            ));
        }
        let mut children = vec![];
        let mut content = vec![];
        for value in &node.kids {
            if let Some(id) = element(doc, value)? {
                children.push(id_string(id));
                continue;
            }
            match binding(doc, node, value) {
                Ok(Some(value)) => {
                    let page = value.page.and_then(|id| page_indices.get(&id).copied());
                    match value.mcid {
                        Some(mcid) => {
                            report.marked_content_count += 1;
                            content.push(StructureContent::MarkedContent {
                                page,
                                mcid,
                                stream: (Some(value.owner) != value.page)
                                    .then(|| id_string(value.owner)),
                            });
                        }
                        None => {
                            report.object_reference_count += 1;
                            content.push(StructureContent::Object {
                                page,
                                id: id_string(value.owner),
                            });
                        }
                    }
                    associations.push(value);
                }
                Err(error) => report.issues.push(issue(
                    "content_reference",
                    error.to_string(),
                    Some(node.id),
                    index,
                    true,
                )),
                Ok(None) => {}
            }
        }
        report.nodes.push(StructureNode {
            id: id_string(node.id),
            parent: (node.parent != tree.root).then(|| id_string(node.parent)),
            role,
            mapped_role: mapped,
            page: index,
            title: util::dict_text(doc, &node.dict, b"T"),
            alt_text: alt,
            actual_text: util::dict_text(doc, &node.dict, b"ActualText"),
            language: util::dict_text(doc, &node.dict, b"Lang"),
            children,
            content,
        });
    }
    check_parent_tree(doc, &tree, &associations, &page_indices, &mut report.issues)?;
    let mut scoped = BTreeMap::<ObjectId, Vec<&Binding>>::new();
    for association in &associations {
        if association.mcid.is_some() {
            scoped
                .entry(association.owner)
                .or_default()
                .push(association);
        }
    }
    for (owner, items) in scoped {
        match context_page(doc, owner, items.iter().copied())
            .and_then(|page| marked_ids(doc, owner, page, INSPECTION_STREAM_BYTES))
        {
            Ok(actual) => {
                let referenced = items.iter().filter_map(|v| v.mcid).collect::<HashSet<_>>();
                for item in &items {
                    if !actual.contains(&item.mcid.unwrap()) {
                        report.issues.push(issue("missing_mcid","The structure tree references a marked-content identifier that is absent from this content stream.",Some(item.parent),item.page.and_then(|id|page_indices.get(&id).copied()),true));
                    }
                }
                if actual.iter().any(|id| !referenced.contains(id)) {
                    report.issues.push(issue("unassociated_mcid","This content stream contains marked content without a structure association.",None,items[0].page.and_then(|id|page_indices.get(&id).copied()),false));
                }
            }
            Err(error) => report.issues.push(issue(
                "content_validation",
                error.to_string(),
                None,
                items[0].page.and_then(|id| page_indices.get(&id).copied()),
                true,
            )),
        }
    }
    Ok(report)
}

fn check_parent_tree(
    doc: &Document,
    tree: &Tree,
    bindings: &[Binding],
    pages: &HashMap<ObjectId, usize>,
    issues: &mut Vec<AccessibilityIssue>,
) -> Result<()> {
    let parent_tree = match tree
        .dict
        .get(b"ParentTree")
        .ok()
        .map(|v| number_tree(doc, v))
        .transpose()
    {
        Ok(value) => value.unwrap_or_default(),
        Err(error) => {
            issues.push(issue("parent_tree", error.to_string(), None, None, true));
            return Ok(());
        }
    };
    let mut seen = HashMap::new();
    let mut owners = HashMap::new();
    for binding in bindings {
        let page = binding.page.and_then(|id| pages.get(&id).copied());
        if seen
            .insert((binding.owner, binding.mcid), binding.parent)
            .is_some()
        {
            issues.push(issue(
                "duplicate_content_parent",
                "The same content item belongs to multiple structure entries.",
                Some(binding.parent),
                page,
                true,
            ));
        }
        let owner = owner_dict(doc, binding.owner)?;
        if owner.has(b"StructParent") && owner.has(b"StructParents") {
            issues.push(issue(
                "mixed_parent_keys",
                "An object cannot have both StructParent and StructParents.",
                Some(binding.parent),
                page,
                true,
            ));
        }
        let key = if binding.mcid.is_some() {
            b"StructParents".as_slice()
        } else {
            b"StructParent".as_slice()
        };
        let number = owner
            .get(key)
            .ok()
            .and_then(|v| util::resolve(doc, v).ok())
            .and_then(|v| v.as_i64().ok());
        let valid = number
            .and_then(|number| {
                if let Some(previous) = owners.insert(number, binding.owner) {
                    if previous != binding.owner {
                        issues.push(issue(
                            "parent_key_collision",
                            "Several content owners share a parent-tree number.",
                            Some(binding.parent),
                            page,
                            true,
                        ));
                    }
                }
                parent_tree.get(&number)
            })
            .and_then(|value| util::resolve(doc, value).ok())
            .and_then(|value| match binding.mcid {
                Some(index) => value.as_array().ok()?.get(index)?.as_reference().ok(),
                None => value.as_reference().ok(),
            });
        // Resolving an OBJR entry dereferences the parent itself; use the raw
        // number-tree value for scalar parent references.
        let valid = if binding.mcid.is_none() {
            number
                .and_then(|number| parent_tree.get(&number))
                .and_then(|v| v.as_reference().ok())
        } else {
            valid
        };
        if valid != Some(binding.parent) {
            issues.push(issue(
                "parent_tree_mismatch",
                "The reverse parent-tree association is missing or points at another element.",
                Some(binding.parent),
                page,
                true,
            ));
        }
    }
    Ok(())
}

fn validate_language(value: &str) -> Result<()> {
    util::validate_text(value)?;
    if value.is_empty()
        || value.len() > 127
        || !value.split('-').all(|part| {
            !part.is_empty() && part.len() <= 8 && part.bytes().all(|v| v.is_ascii_alphanumeric())
        })
    {
        return Err(invalid(
            "language must be a BCP 47 style language tag, such as en-US",
        ));
    }
    Ok(())
}
fn validate_role(value: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 127
        || !value
            .bytes()
            .all(|v| v.is_ascii_alphanumeric() || matches!(v, b'_' | b'-' | b'.'))
    {
        return Err(invalid("structure role must be a PDF structure type name"));
    }
    Ok(())
}
fn ensure_root(doc: &mut Document) -> Result<ObjectId> {
    if let Some(tree) = read_tree(doc)? {
        return Ok(tree.root);
    }
    let root = doc.add_object(dictionary! {"Type"=>"StructTreeRoot","K"=>Object::Array(vec![])});
    doc.catalog_mut()?.set("StructTreeRoot", root);
    Ok(root)
}
fn node_id(tree: &Tree, value: &str) -> Result<ObjectId> {
    let id = parse_id(value)?;
    if !tree.nodes.iter().any(|v| v.id == id) {
        return Err(PdfError::NotFound(format!("structure element {value}")));
    }
    Ok(id)
}
fn parent_id(tree: &Tree, value: Option<&str>) -> Result<ObjectId> {
    value
        .map(|v| node_id(tree, v))
        .transpose()
        .map(|v| v.unwrap_or(tree.root))
}
fn put_kids(doc: &mut Document, parent: ObjectId, values: Vec<Object>) -> Result<()> {
    doc.get_dictionary_mut(parent)?
        .set("K", Object::Array(values));
    Ok(())
}
fn insert_child(
    doc: &Document,
    values: &mut Vec<Object>,
    index: usize,
    value: Object,
) -> Result<()> {
    let positions = values
        .iter()
        .enumerate()
        .filter_map(|(index, value)| match element(doc, value) {
            Ok(Some(_)) => Some(Ok(index)),
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        })
        .collect::<Result<Vec<_>>>()?;
    if index > positions.len() {
        return Err(invalid("structure insertion index is out of range"));
    }
    let position = positions.get(index).copied().unwrap_or(values.len());
    values.insert(position, value);
    Ok(())
}

pub fn apply(
    doc: &mut Document,
    command: &AccessibilityCommand,
    max_stream_bytes: usize,
    max_pages: usize,
    _cmaps: &CMapRegistry,
) -> Result<EditOutcome> {
    let mut candidate = doc.clone();
    let outcome = apply_inner(&mut candidate, command, max_stream_bytes, max_pages)?;
    *doc = candidate;
    Ok(outcome)
}
fn apply_inner(
    doc: &mut Document,
    command: &AccessibilityCommand,
    max_stream_bytes: usize,
    max_pages: usize,
) -> Result<EditOutcome> {
    let mut outcome = EditOutcome::default();
    match command {
        AccessibilityCommand::SetLanguage { language } => {
            match language {
                Some(value) => {
                    validate_language(value)?;
                    doc.catalog_mut()?.set("Lang", lopdf::text_string(value));
                }
                None => {
                    doc.catalog_mut()?.remove(b"Lang");
                }
            }
            return Ok(outcome);
        }
        AccessibilityCommand::AutoTag { pages, language } => {
            return auto_tag(doc, pages, language.as_deref(), max_stream_bytes, max_pages)
        }
        _ => {}
    }
    if matches!(command, AccessibilityCommand::CreateNode { .. }) {
        ensure_root(doc)?;
    }
    let tree =
        read_tree(doc)?.ok_or_else(|| PdfError::NotFound("document structure tree".into()))?;
    match command {
        AccessibilityCommand::PatchNode { id, patch } => {
            let id = node_id(&tree, id)?;
            if let Some(role) = &patch.role {
                validate_role(role)?;
            }
            for value in [&patch.alt_text, &patch.actual_text, &patch.title]
                .into_iter()
                .flatten()
            {
                util::validate_text(value)?;
            }
            if let Some(value) = &patch.language {
                validate_language(value)?;
            }
            for value in &patch.clear {
                if !matches!(
                    value.as_str(),
                    "alt_text" | "actual_text" | "language" | "title"
                ) {
                    return Err(invalid("unknown structure patch field to clear"));
                }
            }
            let dict = doc.get_dictionary_mut(id)?;
            for (field, key, value) in [
                ("alt_text", b"Alt".as_slice(), &patch.alt_text),
                ("actual_text", b"ActualText".as_slice(), &patch.actual_text),
                ("language", b"Lang".as_slice(), &patch.language),
                ("title", b"T".as_slice(), &patch.title),
            ] {
                if patch.clear.iter().any(|v| v == field) {
                    if value.is_some() {
                        return Err(invalid(
                            "a structure field cannot be set and cleared in one patch",
                        ));
                    }
                    dict.remove(key);
                }
                if let Some(value) = value {
                    dict.set(key.to_vec(), lopdf::text_string(value));
                }
            }
            if let Some(role) = &patch.role {
                dict.set("S", Object::Name(role.as_bytes().to_vec()));
            }
            outcome.object_id = Some(id.into());
        }
        AccessibilityCommand::CreateNode {
            parent,
            index,
            role,
            page,
        } => {
            validate_role(role)?;
            let parent = parent_id(&tree, parent.as_deref())?;
            let mut values = kids(doc, doc.get_dictionary(parent)?)?;
            let page = page
                .map(|index| pages::at(doc, index, max_pages))
                .transpose()?;
            let mut dict = dictionary! {"Type"=>"StructElem","S"=>Object::Name(role.as_bytes().to_vec()),"P"=>parent,"K"=>Object::Array(vec![])};
            if let Some(page) = page {
                dict.set("Pg", page);
            }
            let id = doc.add_object(dict);
            insert_child(doc, &mut values, *index, Object::Reference(id))?;
            put_kids(doc, parent, values)?;
            outcome.object_id = Some(id.into());
        }
        AccessibilityCommand::MoveNode { id, parent, index } => {
            let id = node_id(&tree, id)?;
            let parent = parent_id(&tree, parent.as_deref())?;
            let by_id = tree
                .nodes
                .iter()
                .map(|v| (v.id, v))
                .collect::<HashMap<_, _>>();
            let mut ancestor = parent;
            while ancestor != tree.root {
                if ancestor == id {
                    return Err(invalid(
                        "cannot move a structure element into its descendant",
                    ));
                }
                ancestor = by_id[&ancestor].parent;
            }
            let old = by_id[&id].parent;
            let mut old_values = kids(doc, doc.get_dictionary(old)?)?;
            old_values.retain(|v| v.as_reference().ok() != Some(id));
            put_kids(doc, old, old_values)?;
            let mut values = kids(doc, doc.get_dictionary(parent)?)?;
            insert_child(doc, &mut values, *index, Object::Reference(id))?;
            put_kids(doc, parent, values)?;
            doc.get_dictionary_mut(id)?.set("P", parent);
            outcome.object_id = Some(id.into());
        }
        AccessibilityCommand::ReorderChildren { parent, children } => {
            let parent = parent_id(&tree, parent.as_deref())?;
            let mut values = kids(doc, doc.get_dictionary(parent)?)?;
            let mut old = vec![];
            for value in &values {
                if let Some(id) = element(doc, value)? {
                    old.push(id);
                }
            }
            let new = children
                .iter()
                .map(|v| node_id(&tree, v))
                .collect::<Result<Vec<_>>>()?;
            if new.len() != old.len()
                || new.iter().copied().collect::<HashSet<_>>().len() != new.len()
                || new.iter().any(|id| !old.contains(id))
            {
                return Err(invalid(
                    "reading order must be a permutation of the parent's structure children",
                ));
            }
            let mut next = new.into_iter();
            for value in &mut values {
                if element(doc, value)?.is_some() {
                    *value = Object::Reference(next.next().unwrap());
                }
            }
            put_kids(doc, parent, values)?;
        }
        AccessibilityCommand::DeleteNode { id } => {
            let id = node_id(&tree, id)?;
            let node = tree.nodes.iter().find(|v| v.id == id).unwrap();
            let mut promoted = vec![];
            for value in &node.kids {
                if let Some(child) = element(doc, value)? {
                    doc.get_dictionary_mut(child)?.set("P", node.parent);
                    promoted.push(value.clone());
                } else {
                    if node.parent == tree.root {
                        return Err(PdfError::Conflict("content cannot belong directly to the structure root; move this element under another tag before ungrouping it".into()));
                    }
                    // Integer MCIDs take their page from the old element. MCR
                    // dictionaries make that association explicit after move.
                    let value = match util::resolve(doc, value)? {
                        Object::Integer(number) => Object::Dictionary(
                            dictionary! {"Type"=>"MCR","MCID"=>*number,"Pg"=>page_of(&node.dict)?.ok_or_else(||invalid("MCID has no page"))?},
                        ),
                        Object::Dictionary(dict) => {
                            let mut dict = dict.clone();
                            if !dict.has(b"Pg") {
                                if let Some(page) = page_of(&node.dict)? {
                                    dict.set("Pg", page);
                                }
                            }
                            Object::Dictionary(dict)
                        }
                        _ => return Err(invalid("invalid structure content item")),
                    };
                    promoted.push(value);
                }
            }
            let values = kids(doc, doc.get_dictionary(node.parent)?)?;
            let mut replacement = vec![];
            for value in values {
                if value.as_reference().ok() == Some(id) {
                    replacement.extend(promoted.clone());
                } else {
                    replacement.push(value);
                }
            }
            put_kids(doc, node.parent, replacement)?;
            doc.objects.remove(&id);
        }
        AccessibilityCommand::RebuildParentTree => {}
        _ => unreachable!(),
    }
    rebuild_parent_tree(doc, max_pages, Some(max_stream_bytes))?;
    util::ensure_version(doc, "1.7");
    Ok(outcome)
}

fn context_page<'a>(
    doc: &Document,
    owner: ObjectId,
    items: impl Iterator<Item = &'a Binding>,
) -> Result<Option<ObjectId>> {
    let dict = owner_dict(doc, owner)?;
    if dict.has(b"Resources") || dict.get(b"Type").and_then(Object::as_name).ok() == Some(b"Page") {
        return Ok(None);
    }
    let pages = items
        .filter_map(|binding| binding.page)
        .collect::<HashSet<_>>();
    if pages.len() > 1 {
        return Err(PdfError::Unsupported("a tagged Form without Resources has more than one page resource context; materialize its resources before structural editing".into()));
    }
    Ok(pages.into_iter().next())
}
fn marked_ids(
    doc: &Document,
    owner: ObjectId,
    page_context: Option<ObjectId>,
    limit: usize,
) -> Result<HashSet<usize>> {
    let dict = owner_dict(doc, owner)?;
    let (content, resources) = if dict.get(b"Type").and_then(Object::as_name).ok() == Some(b"Page")
    {
        (
            content::decode(doc, owner, limit)?,
            util::page_resources(doc, owner)?,
        )
    } else {
        let stream = doc.get_object(owner)?.as_stream()?;
        let bytes = stream.get_plain_content_with_limit(limit)?;
        (
            Content::decode(&bytes)?,
            stream
                .dict
                .get(b"Resources")
                .ok()
                .map(|v| util::dict(doc, v).cloned())
                .transpose()?
                .map_or_else(
                    || {
                        page_context
                            .map(|page| util::page_resources(doc, page))
                            .transpose()
                            .map(Option::unwrap_or_default)
                    },
                    Ok,
                )?,
        )
    };
    let mut output = HashSet::new();
    if content.operations.len() > MAX_ITEMS {
        return Err(PdfError::Limit("marked-content operations".into()));
    }
    for operation in &content.operations {
        if operation.operator == "BDC" || operation.operator == "DP" {
            if let Some(value) = property_dict(doc, &resources, operation)? {
                if let Ok(value) = value.get(b"MCID") {
                    let id = mcid(doc, value)?;
                    if !output.insert(id) {
                        return Err(invalid("duplicate MCID in one page or content stream"));
                    }
                }
            }
        }
    }
    Ok(output)
}
fn property_dict(
    doc: &Document,
    resources: &Dictionary,
    operation: &Operation,
) -> Result<Option<Dictionary>> {
    let Some(value) = operation.operands.get(1) else {
        return Err(invalid("marked-content property operand is missing"));
    };
    match value {
        Object::Name(name) => {
            let props = util::dict(doc, resources.get(b"Properties")?)?;
            Ok(Some(util::dict(doc, props.get(name)?)?.clone()))
        }
        Object::Dictionary(dict) => Ok(Some(dict.clone())),
        Object::Reference(_) => Ok(Some(util::dict(doc, value)?.clone())),
        _ => Err(invalid(
            "marked-content properties must be a dictionary or resource name",
        )),
    }
}

fn rebuild_parent_tree(
    doc: &mut Document,
    max_pages: usize,
    verify_streams: Option<usize>,
) -> Result<()> {
    let Some(tree) = read_tree(doc)? else {
        return Ok(());
    };
    let page_set = pages::list(doc, max_pages)?
        .into_iter()
        .collect::<HashSet<_>>();
    let bindings = bindings(doc, &tree)?;
    let mut parents = BTreeMap::<ObjectId, BTreeMap<Option<usize>, ObjectId>>::new();
    let mut contexts = HashMap::<ObjectId, Vec<&Binding>>::new();
    for binding in &bindings {
        contexts.entry(binding.owner).or_default().push(binding);
        if binding.page.is_some_and(|id| !page_set.contains(&id)) {
            return Err(invalid(
                "structure content references a page outside the document",
            ));
        }
        let values = parents.entry(binding.owner).or_default();
        if values.insert(binding.mcid, binding.parent).is_some() {
            return Err(invalid(
                "a content item has more than one structural parent",
            ));
        }
        if values.contains_key(&None) && values.len() > 1 {
            return Err(invalid(
                "an object cannot be both a complete content item and an MCID container",
            ));
        }
    }
    if let Some(limit) = verify_streams {
        for (owner, values) in &parents {
            if values.keys().any(Option::is_some) {
                let page = context_page(doc, *owner, contexts[owner].iter().copied())?;
                let actual = marked_ids(doc, *owner, page, limit)?;
                if values.keys().flatten().any(|id| !actual.contains(id)) {
                    return Err(invalid(
                        "structure references an MCID that is absent from its content stream",
                    ));
                }
            }
        }
    }
    // Clear only PDF-defined structural access keys on content owner types.
    // Private dictionaries may legally use these names for unrelated values.
    for object in doc.objects.values_mut() {
        let dict = match object {
            Object::Dictionary(dict)
                if matches!(
                    dict.get(b"Type").and_then(Object::as_name).ok(),
                    Some(b"Page") | Some(b"Annot")
                ) =>
            {
                Some(dict)
            }
            Object::Stream(stream)
                if stream.dict.get(b"Type").and_then(Object::as_name).ok() == Some(b"XObject") =>
            {
                Some(&mut stream.dict)
            }
            _ => None,
        };
        if let Some(dict) = dict {
            dict.remove(b"StructParent");
            dict.remove(b"StructParents");
        }
    }
    let entries = parents.values().try_fold(0usize, |total, values| {
        let count = values
            .keys()
            .flatten()
            .copied()
            .max()
            .map_or(1, |last| last + 1);
        total
            .checked_add(count)
            .filter(|total| *total <= MAX_ITEMS)
            .ok_or_else(|| PdfError::Limit("structure parent-tree array entries".into()))
    })?;
    let mut nums = Vec::with_capacity(parents.len().min(entries).saturating_mul(2));
    for (index, (owner, values)) in parents.iter().enumerate() {
        nums.push(Object::Integer(index as i64));
        let dict = owner_dict_mut(doc, *owner)?;
        if let Some(parent) = values.get(&None) {
            dict.remove(b"StructParents");
            dict.set("StructParent", index as i64);
            nums.push(Object::Reference(*parent));
        } else {
            let last = values.keys().flatten().copied().max().unwrap_or(0);
            let mut array = vec![Object::Null; last + 1];
            for (mcid, parent) in values {
                array[mcid.unwrap()] = Object::Reference(*parent);
            }
            dict.remove(b"StructParent");
            dict.set("StructParents", index as i64);
            nums.push(Object::Array(array));
        }
    }
    let parent_tree = doc.add_object(dictionary! {"Nums"=>Object::Array(nums)});
    let root = doc.get_dictionary_mut(tree.root)?;
    root.set("ParentTree", parent_tree);
    root.set("ParentTreeNextKey", parents.len() as i64);
    let mut identifiers = BTreeMap::<Vec<u8>, ObjectId>::new();
    let retained_ids = tree
        .nodes
        .iter()
        .map(|node| node.id)
        .collect::<HashSet<_>>();
    for node in &tree.nodes {
        doc.get_dictionary_mut(node.id)?.set("P", node.parent);
        if let Ok(value) = node.dict.get(b"Ref") {
            let values = util::resolve(doc, value)?
                .as_array()?
                .iter()
                .filter_map(|value| {
                    value
                        .as_reference()
                        .ok()
                        .filter(|id| retained_ids.contains(id))
                        .map(Object::Reference)
                })
                .collect::<Vec<_>>();
            if values.is_empty() {
                doc.get_dictionary_mut(node.id)?.remove(b"Ref");
            } else {
                doc.get_dictionary_mut(node.id)?
                    .set("Ref", Object::Array(values));
            }
        }
        if let Ok(value) = node.dict.get(b"ID") {
            let id = util::resolve(doc, value)?.as_str()?.to_vec();
            if identifiers.insert(id, node.id).is_some() {
                return Err(invalid("duplicate structure element ID"));
            }
        }
    }
    if identifiers.is_empty() {
        doc.get_dictionary_mut(tree.root)?.remove(b"IDTree");
    } else {
        let names = identifiers
            .into_iter()
            .flat_map(|(id, node)| {
                [
                    Object::String(id, lopdf::StringFormat::Literal),
                    Object::Reference(node),
                ]
            })
            .collect::<Vec<_>>();
        doc.get_dictionary_mut(tree.root)?
            .set("IDTree", dictionary! {"Names"=>Object::Array(names)});
    }
    let mut mark_info = doc
        .catalog()?
        .get(b"MarkInfo")
        .ok()
        .map(|v| util::dict(doc, v).cloned())
        .transpose()?
        .unwrap_or_default();
    mark_info.set("Marked", true);
    doc.catalog_mut()?.set("MarkInfo", mark_info);
    Ok(())
}

fn auto_tag(
    doc: &mut Document,
    requested: &[usize],
    language: Option<&str>,
    max_stream_bytes: usize,
    max_pages: usize,
) -> Result<EditOutcome> {
    if let Some(language) = language {
        validate_language(language)?;
    }
    let page_ids = pages::list(doc, max_pages)?;
    let existing = read_tree(doc)?
        .map(|tree| bindings(doc, &tree))
        .transpose()?
        .unwrap_or_default()
        .into_iter()
        .filter_map(|binding| binding.page)
        .collect::<HashSet<_>>();
    let indices = if requested.is_empty() {
        page_ids
            .iter()
            .enumerate()
            .filter_map(|(index, id)| (!existing.contains(id)).then_some(index))
            .collect::<Vec<_>>()
    } else {
        requested.to_vec()
    };
    let mut selected = HashSet::new();
    let mut plans = vec![];
    for index in indices {
        let page = *page_ids
            .get(index)
            .ok_or_else(|| PdfError::NotFound(format!("page {index}")))?;
        if !selected.insert(page) {
            return Err(invalid("duplicate auto-tag page"));
        }
        if existing.contains(&page) || doc.get_dictionary(page)?.has(b"StructParents") {
            return Err(PdfError::Conflict(format!("page {} already has structural content; edit its existing tags instead of replacing them",index+1)));
        }
        let content = content::decode(doc, page, max_stream_bytes)?;
        let resources = util::page_resources(doc, page)?;
        if content.operations.len() > MAX_ITEMS {
            return Err(PdfError::Limit("auto-tag operations".into()));
        }
        let mut spans = vec![];
        let mut text_start = None;
        let mut path_start = None;
        let mut marked_depth = 0usize;
        let mut scopes = vec![0usize];
        let mut artifacts = vec![];
        for (position, operation) in content.operations.iter().enumerate() {
            let artifact = artifacts.last().copied().unwrap_or(false);
            match operation.operator.as_str() {
                "BDC" | "DP" => {
                    if property_dict(doc, &resources, operation)?
                        .is_some_and(|dict| dict.has(b"MCID"))
                    {
                        return Err(PdfError::Conflict("page contains existing MCIDs; repair or edit its structure tree before automatic tagging".into()));
                    }
                    if operation.operator == "BDC" {
                        marked_depth += 1;
                        artifacts.push(
                            artifact
                                || operation.operands.first().and_then(|v| v.as_name().ok())
                                    == Some(b"Artifact"),
                        );
                    }
                }
                "BMC" => {
                    marked_depth += 1;
                    artifacts.push(
                        artifact
                            || operation.operands.first().and_then(|v| v.as_name().ok())
                                == Some(b"Artifact"),
                    );
                }
                "EMC" => {
                    marked_depth = marked_depth
                        .checked_sub(1)
                        .ok_or_else(|| invalid("unbalanced marked-content sequence"))?;
                    artifacts.pop();
                }
                "BT" => {
                    if text_start.replace((position, artifact)).is_some() {
                        return Err(invalid("nested text objects"));
                    }
                }
                "ET" => {
                    let (start, skip) = text_start
                        .take()
                        .ok_or_else(|| invalid("unbalanced text object"))?;
                    if !skip {
                        spans.push((start, position, "P"));
                    }
                }
                "m" | "re" => {
                    if text_start.is_none() {
                        path_start.get_or_insert((position, artifact));
                    }
                }
                "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                    if text_start.is_some() {
                        return Err(PdfError::Unsupported("graphics painted inside a text object need explicit semantic authoring".into()));
                    }
                    let (start, skip) = path_start.take().unwrap_or((position, artifact));
                    if !skip {
                        spans.push((start, position, "Figure"));
                    }
                }
                "n" => {
                    path_start = None;
                }
                "Do" | "sh" => {
                    if text_start.is_some() {
                        return Err(PdfError::Unsupported(
                            "XObjects painted inside text objects need explicit semantic authoring"
                                .into(),
                        ));
                    }
                    if operation.operator == "Do" {
                        let name = operation
                            .operands
                            .first()
                            .ok_or_else(|| invalid("XObject name is missing"))?
                            .as_name()?;
                        let object = util::dict(doc, resources.get(b"XObject")?)?.get(name)?;
                        let object = util::resolve(doc, object)?.as_stream()?;
                        if object.dict.has(b"StructParents") || object.dict.has(b"StructParent") {
                            return Err(PdfError::Conflict("this page invokes an already tagged XObject; author its additional occurrence explicitly".into()));
                        }
                    }
                    if !artifact {
                        spans.push((position, position, "Figure"));
                    }
                }
                "BI" | "ID" | "EI" => return Err(PdfError::Unsupported(
                    "inline images require explicit semantic authoring before automatic tagging"
                        .into(),
                )),
                _ => {}
            }
            scopes.push(marked_depth);
        }
        if text_start.is_some() || marked_depth != 0 {
            return Err(invalid("unbalanced text or marked-content sequences"));
        }
        spans.sort_by_key(|v| v.0);
        if spans.windows(2).any(|w| w[0].1 >= w[1].0) {
            return Err(PdfError::Unsupported(
                "interleaved native paint objects require explicit reading-order authoring".into(),
            ));
        }
        if spans.iter().any(|(start, end, _)| {
            scopes[*start] != scopes[end + 1]
                || scopes[*start..=end + 1]
                    .iter()
                    .any(|depth| *depth < scopes[*start])
        }) {
            return Err(PdfError::Unsupported("native paint crosses a marked-content boundary; author its reading order explicitly".into()));
        }
        plans.push((page, content, spans));
    }
    if plans.is_empty() {
        return Err(PdfError::Conflict(
            "there are no untagged pages to process".into(),
        ));
    }
    let root = ensure_root(doc)?;
    let container = ensure_document_element(doc, root)?;
    let mut container_kids = kids(doc, doc.get_dictionary(container)?)?;
    let mut outcome = EditOutcome::default();
    for (page, content, spans) in plans {
        let section=doc.add_object(dictionary!{"Type"=>"StructElem","S"=>"Sect","P"=>container,"Pg"=>page,"K"=>Object::Array(vec![])});
        let mut tags = vec![];
        let mut operations = vec![];
        let mut cursor = 0;
        for (mcid, (start, end, role)) in spans.iter().enumerate() {
            if mcid >= MAX_MCID {
                return Err(PdfError::Limit("auto-tag marked-content count".into()));
            }
            operations.extend_from_slice(&content.operations[cursor..*start]);
            operations.push(Operation::new(
                "BDC",
                vec![
                    Object::Name(role.as_bytes().to_vec()),
                    Object::Dictionary(dictionary! {"MCID"=>mcid as i64}),
                ],
            ));
            operations.extend_from_slice(&content.operations[*start..=*end]);
            operations.push(Operation::new("EMC", vec![]));
            cursor = end + 1;
            let tag=doc.add_object(dictionary!{"Type"=>"StructElem","S"=>Object::Name(role.as_bytes().to_vec()),"P"=>section,"Pg"=>page,"K"=>mcid as i64});
            tags.push(Object::Reference(tag));
            outcome.object_ids.push(id_string(tag));
        }
        operations.extend_from_slice(&content.operations[cursor..]);
        let bytes = Content { operations }.encode()?;
        if bytes.len() > max_stream_bytes {
            return Err(PdfError::Limit("tagged content stream bytes".into()));
        }
        let stream = doc.add_object(Stream::new(Dictionary::new(), bytes));
        doc.get_dictionary_mut(page)?.set("Contents", stream);
        doc.get_dictionary_mut(page)?.set("Tabs", "S");
        for annotation in util::annotations(doc, page)? {
            let id = annotation
                .as_reference()
                .map_err(|_| invalid("tagged annotations must be indirect objects"))?;
            let annotation = doc.get_dictionary(id)?;
            let subtype = annotation
                .get(b"Subtype")
                .and_then(Object::as_name)
                .unwrap_or(b"");
            if subtype == b"Popup" {
                continue;
            }
            if annotation.has(b"StructParent") {
                return Err(PdfError::Conflict(
                    "annotation already belongs to a structure element".into(),
                ));
            }
            let role = match subtype {
                b"Link" => "Link",
                b"Widget" => "Form",
                _ => "Annot",
            };
            let alt = util::dict_text(doc, annotation, b"Contents")
                .or_else(|| util::dict_text(doc, annotation, b"TU"));
            let mut tag = dictionary! {"Type"=>"StructElem","S"=>role,"P"=>section,"Pg"=>page,"K"=>dictionary!{"Type"=>"OBJR","Obj"=>id,"Pg"=>page}};
            if let Some(alt) = alt {
                tag.set("Alt", lopdf::text_string(&alt));
            }
            let tag = doc.add_object(tag);
            tags.push(Object::Reference(tag));
            outcome.object_ids.push(id_string(tag));
        }
        put_kids(doc, section, tags)?;
        container_kids.push(Object::Reference(section));
    }
    put_kids(doc, container, container_kids)?;
    if let Some(language) = language {
        doc.catalog_mut()?.set("Lang", lopdf::text_string(language));
    }
    rebuild_parent_tree(doc, max_pages, Some(max_stream_bytes))?;
    let mut mark_info = util::dict(doc, doc.catalog()?.get(b"MarkInfo")?)?.clone();
    mark_info.set("Suspects", true);
    doc.catalog_mut()?.set("MarkInfo", mark_info);
    util::ensure_version(doc, "1.7");
    outcome.warnings.push("Native text objects and painted graphics were associated with explicit tags in content order. Review semantic roles, reading order, table structure and figure alternatives; automatic tagging is not an accessibility certification.".into());
    Ok(outcome)
}

fn ensure_document_element(doc: &mut Document, root: ObjectId) -> Result<ObjectId> {
    let values = kids(doc, doc.get_dictionary(root)?)?;
    if values.len() == 1 {
        if let Some(id) = element(doc, &values[0])? {
            if doc
                .get_dictionary(id)?
                .get(b"S")
                .and_then(Object::as_name)
                .ok()
                == Some(b"Document")
            {
                return Ok(id);
            }
        }
    }
    let wrapper=doc.add_object(dictionary!{"Type"=>"StructElem","S"=>"Document","P"=>root,"K"=>Object::Array(values.clone())});
    for value in values {
        let id = element(doc, &value)?.ok_or_else(|| invalid("invalid structure root child"))?;
        let dict = doc.get_dictionary_mut(id)?;
        dict.set("P", wrapper);
        if dict.get(b"S").and_then(Object::as_name).ok() == Some(b"Document") {
            dict.set("S", "Part");
        }
    }
    put_kids(doc, root, vec![Object::Reference(wrapper)])?;
    Ok(wrapper)
}

/// Reserve a page-local MCID for appearance flattening while preserving tagged
/// content already present in that page's concatenated content streams.
pub(crate) fn next_mcid(doc: &Document, page: ObjectId, max_stream_bytes: usize) -> Result<usize> {
    let next = marked_ids(doc, page, None, max_stream_bytes)?
        .into_iter()
        .max()
        .map_or(0, |value| value + 1);
    if next >= MAX_MCID {
        return Err(PdfError::Limit("marked-content identifier range".into()));
    }
    Ok(next)
}

/// Keep OBJR structure associations synchronized when native annotations are
/// deleted or their appearances become marked page content.
pub(crate) fn update_object_references(
    doc: &mut Document,
    replacements: &HashMap<ObjectId, Option<(ObjectId, usize)>>,
    max_pages: usize,
) -> Result<()> {
    let Some(tree) = read_tree(doc)? else {
        return Ok(());
    };
    for node in &tree.nodes {
        let mut values = vec![];
        for value in &node.kids {
            if let Some(binding) = binding(doc, node, value)? {
                if binding.mcid.is_none() {
                    if let Some(replacement) = replacements.get(&binding.owner) {
                        if let Some((page, mcid)) = replacement {
                            values.push(Object::Dictionary(
                                dictionary! {"Type"=>"MCR","Pg"=>*page,"MCID"=>*mcid as i64},
                            ));
                        }
                        continue;
                    }
                }
            }
            values.push(value.clone());
        }
        put_kids(doc, node.id, values)?;
    }
    rebuild_parent_tree(doc, max_pages, None)
}

/// Keep structure associations synchronized with selected/deleted pages without
/// decoding or rewriting page paint. This also rebuilds ParentTree and IDTree.
pub(crate) fn prune(doc: &mut Document, kept: &HashSet<ObjectId>) -> Result<()> {
    let Some(tree) = read_tree(doc)? else {
        return Ok(());
    };
    let by_id = tree
        .nodes
        .iter()
        .map(|node| (node.id, node.clone()))
        .collect::<HashMap<_, _>>();
    fn retain(
        doc: &mut Document,
        id: ObjectId,
        by_id: &HashMap<ObjectId, Node>,
        kept: &HashSet<ObjectId>,
    ) -> Result<bool> {
        let node = &by_id[&id];
        let mut values = vec![];
        for value in &node.kids {
            if let Some(child) = element(doc, value)? {
                if retain(doc, child, by_id, kept)? {
                    values.push(value.clone());
                }
            } else if binding(doc, node, value)?
                .is_some_and(|binding| binding.page.is_none_or(|page| kept.contains(&page)))
            {
                values.push(value.clone());
            }
        }
        let removed_page = page_of(&node.dict)?.is_some_and(|page| !kept.contains(&page));
        if values.is_empty() && (!node.kids.is_empty() || removed_page) {
            return Ok(false);
        }
        let dict = doc.get_dictionary_mut(id)?;
        dict.set("K", Object::Array(values));
        if removed_page {
            dict.remove(b"Pg");
        }
        Ok(true)
    }
    let mut root_kids = vec![];
    for value in &tree.kids {
        let id = value.as_reference()?;
        if retain(doc, id, &by_id, kept)? {
            root_kids.push(value.clone());
        }
    }
    put_kids(doc, tree.root, root_kids)?;
    // Page removal is finalized by the caller immediately around this step;
    // validate against the kept set by temporarily omitting stream checks.
    rebuild_parent_tree(doc, MAX_ITEMS, None)?;
    Ok(())
}

/// Merge a source whose object identities have already been renumbered and
/// installed in destination. Re-key parent arrays and disambiguate global role,
/// class and ID names before attaching imported structure elements.
pub(crate) fn merge(destination: &mut Document, source: &Document) -> Result<()> {
    let Some(source_tree) = read_tree(source)? else {
        return Ok(());
    };
    let Some(destination_tree) = read_tree(destination)? else {
        destination
            .catalog_mut()?
            .set("StructTreeRoot", source_tree.root);
        if !destination.catalog()?.has(b"Lang") {
            if let Ok(language) = source.catalog()?.get(b"Lang") {
                destination.catalog_mut()?.set("Lang", language.clone());
            }
        }
        rebuild_parent_tree(destination, MAX_ITEMS, None)?;
        return Ok(());
    };
    let mut role_names = HashMap::new();
    let mut class_names = HashMap::new();
    for (key, renames) in [
        (b"RoleMap".as_slice(), &mut role_names),
        (b"ClassMap".as_slice(), &mut class_names),
    ] {
        let mut target = destination_tree
            .dict
            .get(key)
            .ok()
            .map(|v| util::dict(destination, v).cloned())
            .transpose()?
            .unwrap_or_default();
        if let Some(incoming) = source_tree
            .dict
            .get(key)
            .ok()
            .map(|v| util::dict(source, v))
            .transpose()?
        {
            let mut occupied = target
                .iter()
                .map(|(name, _)| name.clone())
                .chain(incoming.iter().map(|(name, _)| name.clone()))
                .collect::<HashSet<_>>();
            for (name, _) in incoming.iter() {
                if target.has(name) {
                    let mut index = 1;
                    let replacement = loop {
                        let mut candidate = name.clone();
                        candidate.extend_from_slice(format!("_Imported{index}").as_bytes());
                        if occupied.insert(candidate.clone()) {
                            break candidate;
                        }
                        index += 1;
                    };
                    renames.insert(name.clone(), replacement);
                }
            }
            for (name, value) in incoming.iter() {
                let name = renames.get(name).unwrap_or(name).clone();
                let mut value = value.clone();
                if key == b"RoleMap" {
                    let resolved = util::resolve(source, &value)?;
                    if let Object::Name(name) = resolved {
                        value = Object::Name(renames.get(name).unwrap_or(name).clone());
                    }
                }
                target.set(name, value);
            }
        }
        if !target.is_empty() {
            destination
                .get_dictionary_mut(destination_tree.root)?
                .set(key.to_vec(), target);
        }
    }
    let mut ids = destination_tree
        .nodes
        .iter()
        .filter_map(|node| {
            node.dict
                .get(b"ID")
                .ok()
                .and_then(|v| util::resolve(destination, v).ok())
                .and_then(|v| v.as_str().ok())
                .map(|v| v.to_vec())
        })
        .collect::<HashSet<_>>();
    for node in &source_tree.nodes {
        let dict = destination.get_dictionary_mut(node.id)?;
        if !dict.has(b"NS") {
            if let Ok(role) = dict.get(b"S").and_then(Object::as_name) {
                if let Some(replacement) = role_names.get(role) {
                    dict.set("S", Object::Name(replacement.clone()));
                }
            }
        }
        if let Ok(value) = node.dict.get(b"C") {
            let replace = |value: &Object| -> Result<Object> {
                Ok(match util::resolve(source, value)? {
                    Object::Name(name) => {
                        Object::Name(class_names.get(name).unwrap_or(name).clone())
                    }
                    other @ Object::Integer(_) => other.clone(),
                    _ => return Err(invalid("invalid structure attribute class or revision")),
                })
            };
            let value = match util::resolve(source, value)? {
                Object::Array(values) => {
                    Object::Array(values.iter().map(replace).collect::<Result<_>>()?)
                }
                other => replace(other)?,
            };
            dict.set("C", value);
        }
        if let Some(id) = node
            .dict
            .get(b"ID")
            .ok()
            .map(|v| util::resolve(source, v).and_then(|v| Ok(v.as_str()?.to_vec())))
            .transpose()?
        {
            if !ids.insert(id.clone()) {
                let mut index = 1;
                let renamed = loop {
                    let mut renamed = format!("Imported{index}-").into_bytes();
                    renamed.extend_from_slice(&id);
                    if ids.insert(renamed.clone()) {
                        break renamed;
                    }
                    index += 1;
                };
                dict.set("ID", Object::String(renamed, lopdf::StringFormat::Literal));
            }
        }
    }
    if let Ok(value) = source_tree.dict.get(b"Namespaces") {
        let mut values = destination_tree
            .dict
            .get(b"Namespaces")
            .ok()
            .map(|v| Ok::<_, PdfError>(util::resolve(destination, v)?.as_array()?.clone()))
            .transpose()?
            .unwrap_or_default();
        values.extend(util::resolve(source, value)?.as_array()?.clone());
        if values.len() > MAX_NODES {
            return Err(PdfError::Limit("structure namespaces".into()));
        }
        destination
            .get_dictionary_mut(destination_tree.root)?
            .set("Namespaces", Object::Array(values));
    }
    let container = ensure_document_element(destination, destination_tree.root)?;
    let mut values = kids(destination, destination.get_dictionary(container)?)?;
    for value in &source_tree.kids {
        let id = value.as_reference()?;
        let dict = destination.get_dictionary_mut(id)?;
        dict.set("P", container);
        if dict.get(b"S").and_then(Object::as_name).ok() == Some(b"Document") {
            dict.set("S", "Part");
        }
        values.push(Object::Reference(id));
    }
    put_kids(destination, container, values)?;
    rebuild_parent_tree(destination, MAX_ITEMS, None)?;
    Ok(())
}
