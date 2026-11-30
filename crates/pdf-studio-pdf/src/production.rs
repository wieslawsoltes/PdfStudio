//! Document production tools with bounded object traversal and copy-on-write
//! catalog updates. These checks report evidence; they are not a certification
//! of all PDF/A, PDF/X, PDF/UA, WCAG, or printer-specific requirements.
use crate::{error::invalid, pages, util, EditOutcome, PdfError, Rect, Result};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};

const MAX_ATTACHMENTS: usize = 10_000;
const MAX_XML: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AttachmentInfo {
    /// Opaque identity: indirect object identity or a stable direct-spec digest.
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub mime_type: Option<String>,
    pub size: usize,
    pub relationship: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AttachmentOptions {
    pub name: String,
    pub description: String,
    pub mime_type: String,
    pub relationship: String,
}
impl Default for AttachmentOptions {
    fn default() -> Self {
        Self {
            name: "Attachment".into(),
            description: String::new(),
            mime_type: "application/octet-stream".into(),
            relationship: "Unspecified".into(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SanitizationOptions {
    pub javascript: bool,
    pub external_actions: bool,
    pub attachments: bool,
    pub metadata: bool,
    pub comments: bool,
    pub thumbnails: bool,
    pub private_data: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProductionCommand {
    SetPageBoxes {
        pages: Vec<usize>,
        crop: Option<Rect>,
        bleed: Option<Rect>,
        trim: Option<Rect>,
        art: Option<Rect>,
    },
    SetPageLabels {
        ranges: Vec<PageLabelRange>,
    },
    Sanitize {
        options: SanitizationOptions,
    },
    SetXmp {
        xml: String,
    },
    RemoveAttachment {
        id: String,
    },
    RenameAttachment {
        id: String,
        name: String,
        description: Option<String>,
    },
    /// Create an unsigned working copy. The editor requires the explicit
    /// allow_invalidate_signatures option; ordinary saves remain guarded.
    RemoveSignatures,
    SetViewerPreferences {
        display_title: bool,
        reading_direction: String,
        print_scaling: bool,
        duplex: String,
    },
    Optimize {
        compress_streams: bool,
        remove_unused: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageLabelRange {
    pub page: usize,
    pub style: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default = "one")]
    pub start: u32,
}
fn one() -> u32 {
    1
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProductionInfo {
    pub attachments: Vec<AttachmentInfo>,
    pub page_boxes: Vec<PageBoxes>,
    pub page_labels: Vec<PageLabelRange>,
    pub xmp: Option<String>,
    pub output_intents: Vec<OutputIntentInfo>,
    pub embedded_file_count: usize,
    pub javascript_count: usize,
    pub external_action_count: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PageBoxes {
    pub page: usize,
    pub media: Rect,
    pub crop: Rect,
    pub bleed: Option<Rect>,
    pub trim: Option<Rect>,
    pub art: Option<Rect>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OutputIntentInfo {
    pub identifier: String,
    pub subtype: String,
    pub profile_bytes: usize,
    pub components: Option<i64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreflightProfile {
    General,
    Archive,
    Accessibility,
    Print,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreflightFinding {
    pub code: String,
    pub severity: String,
    pub message: String,
    pub page: Option<usize>,
    pub object: Option<String>,
    pub repair: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreflightReport {
    pub profile: PreflightProfile,
    pub pages_checked: usize,
    pub objects_checked: usize,
    pub findings: Vec<PreflightFinding>,
    pub certification: bool,
    pub scope: String,
}

fn object_key(id: ObjectId) -> String {
    format!("{}:{}", id.0, id.1)
}
fn catalog_id(doc: &Document) -> Result<ObjectId> {
    Ok(doc.trailer.get(b"Root")?.as_reference()?)
}

fn names(doc: &Document) -> Result<Dictionary> {
    doc.catalog()?
        .get(b"Names")
        .map(|v| util::dict(doc, v).cloned())
        .unwrap_or_else(|_| Ok(Dictionary::new()))
}

fn attachment_entries(doc: &Document) -> Result<BTreeMap<Vec<u8>, Object>> {
    let names = names(doc)?;
    let mut entries = BTreeMap::new();
    let Some(root) = names.get(b"EmbeddedFiles").ok() else {
        return Ok(entries);
    };
    let mut stack = vec![(root.clone(), 0usize)];
    let mut seen = HashSet::new();
    let mut nodes = 0usize;
    while let Some((node, depth)) = stack.pop() {
        nodes += 1;
        if nodes > 100_000 || stack.len() > 100_000 {
            return Err(PdfError::Limit("attachment name-tree nodes".into()));
        }
        if depth > util::MAX_DEPTH {
            return Err(PdfError::Limit("attachment name-tree depth".into()));
        }
        if let Object::Reference(id) = node {
            if !seen.insert(id) {
                return Err(invalid("cyclic attachment name tree"));
            }
        }
        let node = util::dict(doc, &node)?;
        if let Ok(values) = node.get(b"Names") {
            let values = util::resolve(doc, values)?.as_array()?;
            if values.len() % 2 != 0 {
                return Err(invalid("odd attachment name-tree array"));
            }
            for pair in values.chunks_exact(2) {
                let key = util::resolve(doc, &pair[0])?.as_str()?.to_vec();
                if entries.insert(key, pair[1].clone()).is_some() {
                    return Err(invalid("duplicate attachment name-tree key"));
                }
                if entries.len() > MAX_ATTACHMENTS {
                    return Err(PdfError::Limit("attachment count".into()));
                }
            }
        }
        if let Ok(kids) = node.get(b"Kids") {
            for kid in util::resolve(doc, kids)?.as_array()? {
                stack.push((kid.clone(), depth + 1));
            }
        }
    }
    Ok(entries)
}

fn write_attachments(doc: &mut Document, entries: BTreeMap<Vec<u8>, Object>) -> Result<()> {
    let mut names = names(doc)?;
    if entries.is_empty() {
        names.remove(b"EmbeddedFiles");
    } else {
        let mut values = Vec::with_capacity(entries.len() * 2);
        for (name, value) in entries {
            values.push(Object::string_literal(name));
            values.push(value);
        }
        names.set("EmbeddedFiles", dictionary! { "Names" => values });
    }
    doc.get_dictionary_mut(catalog_id(doc)?)?
        .set("Names", names);
    Ok(())
}

fn embedded<'a>(doc: &'a Document, spec: &'a Dictionary) -> Result<&'a Stream> {
    let ef = util::dict(doc, spec.get(b"EF")?)?;
    Ok(util::resolve(doc, ef.get(b"UF").or_else(|_| ef.get(b"F"))?)?.as_stream()?)
}

struct AttachmentRecord {
    id: String,
    value: Object,
    fallback_name: Vec<u8>,
}

fn direct_spec_id(value: &Object) -> Result<String> {
    fn hash(
        value: &Object,
        digest: &mut Sha256,
        budget: &mut usize,
        bytes: &mut usize,
        depth: usize,
    ) -> Result<()> {
        if *budget == 0 || depth > 128 {
            return Err(PdfError::Limit("direct attachment identity".into()));
        }
        *budget -= 1;
        match value {
            Object::Reference(id) => {
                digest.update(b"r");
                digest.update(id.0.to_be_bytes());
                digest.update(id.1.to_be_bytes());
            }
            Object::Dictionary(dict) => {
                digest.update(b"d");
                digest.update((dict.len() as u64).to_be_bytes());
                let mut entries: Vec<_> = dict.iter().collect();
                entries.sort_by(|a, b| a.0.cmp(b.0));
                for (key, value) in entries {
                    *bytes = bytes
                        .checked_add(key.len())
                        .filter(|size| *size <= MAX_XML)
                        .ok_or_else(|| PdfError::Limit("direct attachment metadata".into()))?;
                    digest.update((key.len() as u64).to_be_bytes());
                    digest.update(key);
                    hash(value, digest, budget, bytes, depth + 1)?;
                }
            }
            Object::Array(values) => {
                digest.update(b"a");
                digest.update((values.len() as u64).to_be_bytes());
                for value in values {
                    hash(value, digest, budget, bytes, depth + 1)?;
                }
            }
            Object::String(data, _) | Object::Name(data) => {
                *bytes = bytes
                    .checked_add(data.len())
                    .filter(|size| *size <= MAX_XML)
                    .ok_or_else(|| PdfError::Limit("direct attachment metadata".into()))?;
                digest.update(if matches!(value, Object::String(..)) {
                    b"s"
                } else {
                    b"n"
                });
                digest.update((data.len() as u64).to_be_bytes());
                digest.update(data);
            }
            Object::Integer(value) => {
                digest.update(b"i");
                digest.update(value.to_be_bytes());
            }
            Object::Real(value) => {
                digest.update(b"f");
                digest.update(value.to_bits().to_be_bytes());
            }
            Object::Boolean(value) => {
                digest.update(b"b");
                digest.update([u8::from(*value)]);
            }
            Object::Null => digest.update(b"z"),
            Object::Stream(_) => {
                return Err(invalid(
                    "An embedded file stream must be an indirect object",
                ))
            }
        }
        Ok(())
    }
    let mut digest = Sha256::new();
    hash(value, &mut digest, &mut 10_000, &mut 0, 0)?;
    Ok(format!("direct:{:x}", digest.finalize()))
}

/// Discover reachable file specifications, including associated files and
/// attachment annotations that have no EmbeddedFiles name-tree entry.
fn attachment_records(doc: &Document) -> Result<Vec<AttachmentRecord>> {
    let mut records = BTreeMap::new();
    let mut add = |value: Object, fallback_name: Vec<u8>| -> Result<()> {
        embedded(doc, util::dict(doc, &value)?)?;
        let id = match &value {
            Object::Reference(id) => object_key(*id),
            _ => direct_spec_id(&value)?,
        };
        records.entry(id.clone()).or_insert(AttachmentRecord {
            id,
            value,
            fallback_name,
        });
        if records.len() > MAX_ATTACHMENTS {
            return Err(PdfError::Limit("attachment count".into()));
        }
        Ok(())
    };
    for (name, value) in attachment_entries(doc)? {
        add(value, name)?;
    }
    let mut stack = vec![(doc.trailer.get(b"Root")?, None, 0usize)];
    let mut seen = HashSet::new();
    let mut budget = 1_000_000usize;
    while let Some((value, identity, depth)) = stack.pop() {
        if budget == 0 || depth > 128 || stack.len() > 1_000_000 {
            return Err(PdfError::Limit("attachment graph traversal".into()));
        }
        budget -= 1;
        match value {
            Object::Reference(id) => {
                if seen.insert(*id) {
                    stack.push((doc.get_object(*id)?, Some(*id), depth + 1));
                }
            }
            Object::Array(values) => {
                for value in values {
                    stack.push((value, None, depth + 1));
                }
            }
            Object::Dictionary(dict) => {
                if dict.has(b"EF") && (dict.has(b"F") || dict.has(b"UF")) {
                    add(
                        identity
                            .map(Object::Reference)
                            .unwrap_or_else(|| value.clone()),
                        Vec::new(),
                    )?;
                }
                for (_, value) in dict.iter() {
                    stack.push((value, None, depth + 1));
                }
            }
            Object::Stream(stream) => {
                for (_, value) in stream.dict.iter() {
                    stack.push((value, None, depth + 1));
                }
            }
            _ => {}
        }
    }
    Ok(records.into_values().collect())
}

fn attachment_spec(doc: &Document, id: &str) -> Result<Dictionary> {
    let record = attachment_records(doc)?
        .into_iter()
        .find(|record| record.id == id)
        .ok_or_else(|| PdfError::NotFound("attachment".into()))?;
    Ok(util::dict(doc, &record.value)?.clone())
}

fn attachment_target(value: &Object, spec: &Dictionary, ids: &HashSet<ObjectId>) -> bool {
    matches!(value,Object::Reference(id) if ids.contains(id))
        || matches!(value,Object::Dictionary(dict) if dict == spec)
}

/// Replace/remove every use of one file specification. For removal, discard
/// matching FileAttachment annotations and name-tree pairs as complete units.
fn rewrite_attachment(
    value: &mut Object,
    spec: &Dictionary,
    ids: &HashSet<ObjectId>,
    replacement: Option<ObjectId>,
    depth: usize,
    budget: &mut usize,
) -> Result<bool> {
    if depth > 128 || *budget == 0 {
        return Err(PdfError::Limit("attachment rewrite traversal".into()));
    }
    *budget -= 1;
    if attachment_target(value, spec, ids) {
        if let Some(id) = replacement {
            *value = Object::Reference(id);
            return Ok(true);
        }
        return Ok(false);
    }
    match value {
        Object::Array(values) => {
            let mut retained = Vec::with_capacity(values.len());
            for mut value in std::mem::take(values) {
                if rewrite_attachment(&mut value, spec, ids, replacement, depth + 1, budget)? {
                    retained.push(value);
                }
            }
            *values = retained;
        }
        Object::Dictionary(dict) | Object::Stream(Stream { dict, .. }) => {
            if replacement.is_none()
                && dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"FileAttachment")
                && dict
                    .get(b"FS")
                    .is_ok_and(|value| attachment_target(value, spec, ids))
            {
                return Ok(false);
            }
            if replacement.is_none() {
                if let Ok(Object::Array(names)) = dict.get_mut(b"Names") {
                    if names.len() % 2 != 0 {
                        return Err(invalid("odd name-tree array while removing attachment"));
                    }
                    let mut retained = Vec::with_capacity(names.len());
                    for pair in names.chunks_exact(2) {
                        if !attachment_target(&pair[1], spec, ids) {
                            retained.extend_from_slice(pair);
                        }
                    }
                    *names = retained;
                }
            }
            let mut remove = Vec::new();
            for (key, value) in dict.iter_mut() {
                if !rewrite_attachment(value, spec, ids, replacement, depth + 1, budget)? {
                    remove.push(key.clone());
                }
            }
            for key in remove {
                dict.remove(&key);
            }
        }
        _ => {}
    }
    Ok(true)
}

fn rewrite_attachment_graph(
    doc: &mut Document,
    spec: &Dictionary,
    replacement: Option<ObjectId>,
) -> Result<()> {
    let mut ids = HashSet::new();
    for (&id, value) in &doc.objects {
        if util::dict(doc, value).is_ok_and(|dict| dict == spec) {
            ids.insert(id);
        }
    }
    if replacement.is_none() {
        for (&id, value) in &doc.objects {
            if let Ok(dict) = value.as_dict() {
                if dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"FileAttachment")
                    && dict
                        .get(b"FS")
                        .is_ok_and(|value| attachment_target(value, spec, &ids))
                {
                    ids.insert(id);
                }
            }
        }
    }
    let mut aliases: BTreeMap<ObjectId, Vec<ObjectId>> = BTreeMap::new();
    for (&id, value) in &doc.objects {
        if let Object::Reference(target) = value {
            aliases.entry(*target).or_default().push(id);
        }
    }
    let mut pending: Vec<_> = ids.iter().copied().collect();
    while let Some(id) = pending.pop() {
        for alias in aliases.get(&id).into_iter().flatten() {
            if ids.insert(*alias) {
                pending.push(*alias);
            }
        }
    }
    let mut budget = 1_000_000;
    let mut remove = Vec::new();
    for (&id, value) in &mut doc.objects {
        if replacement == Some(id) {
            continue;
        }
        if !rewrite_attachment(value, spec, &ids, replacement, 0, &mut budget)? {
            remove.push(id);
        }
    }
    for id in remove {
        doc.objects.remove(&id);
    }
    Ok(())
}

pub fn attachments(doc: &Document) -> Result<Vec<AttachmentInfo>> {
    let mut output = Vec::new();
    for record in attachment_records(doc)? {
        let spec = util::dict(doc, &record.value)?;
        let stream = embedded(doc, spec)?;
        let size = stream
            .dict
            .get(b"Params")
            .ok()
            .and_then(|v| util::dict(doc, v).ok())
            .and_then(|d| d.get(b"Size").ok())
            .and_then(|v| v.as_i64().ok())
            .filter(|n| *n >= 0)
            .map(|n| n as usize)
            .unwrap_or(stream.content.len());
        output.push(AttachmentInfo {
            id: record.id,
            name: util::dict_text(doc, spec, b"UF")
                .or_else(|| util::dict_text(doc, spec, b"F"))
                .unwrap_or_else(|| String::from_utf8_lossy(&record.fallback_name).into_owned()),
            description: util::dict_text(doc, spec, b"Desc"),
            mime_type: stream.dict.get(b"Subtype").ok().and_then(util::name),
            size,
            relationship: spec.get(b"AFRelationship").ok().and_then(util::name),
        });
    }
    Ok(output)
}

pub fn attachment_bytes(doc: &Document, id: &str, limit: usize) -> Result<Vec<u8>> {
    let spec = attachment_spec(doc, id)?;
    let stream = embedded(doc, &spec)?;
    if stream.dict.has(b"Filter") {
        stream.filters()?;
    }
    Ok(stream.get_plain_content_with_limit(limit)?)
}

pub(crate) fn attach(
    doc: &mut Document,
    options: &AttachmentOptions,
    bytes: &[u8],
    limit: usize,
) -> Result<EditOutcome> {
    util::validate_text(&options.name)?;
    util::validate_text(&options.description)?;
    if options.name.trim().is_empty()
        || options.name.len() > 1024
        || options.name.contains(['/', '\\'])
    {
        return Err(invalid(
            "attachment name must be a filename of at most 1024 bytes",
        ));
    }
    if bytes.len() > limit {
        return Err(PdfError::Limit("attachment bytes".into()));
    }
    if options.mime_type.len() > 255
        || !options.mime_type.is_ascii()
        || !options.mime_type.contains('/')
    {
        return Err(invalid("invalid attachment MIME type"));
    }
    if !["Source", "Data", "Alternative", "Supplement", "Unspecified"]
        .contains(&options.relationship.as_str())
    {
        return Err(invalid("invalid associated-file relationship"));
    }
    let mut entries = attachment_entries(doc)?;
    if entries.len() >= MAX_ATTACHMENTS {
        return Err(PdfError::Limit("attachment count".into()));
    }
    if attachments(doc)?
        .iter()
        .any(|item| item.name == options.name)
    {
        return Err(invalid("an attachment already has this name"));
    }
    let mut stream = Stream::new(
        dictionary! { "Type" => "EmbeddedFile", "Subtype" => Object::Name(options.mime_type.as_bytes().to_vec()), "Params" => dictionary! { "Size" => bytes.len() as i64 } },
        bytes.to_vec(),
    );
    stream.compress()?;
    let stream = doc.add_object(stream);
    let id = doc.add_object(dictionary! { "Type" => "Filespec", "F" => lopdf::text_string(&options.name), "UF" => lopdf::text_string(&options.name), "Desc" => lopdf::text_string(&options.description), "EF" => dictionary! { "F" => stream, "UF" => stream }, "AFRelationship" => Object::Name(options.relationship.as_bytes().to_vec()) });
    let key = lopdf::text_string(&options.name).as_str()?.to_vec();
    entries.insert(key, Object::Reference(id));
    write_attachments(doc, entries)?;
    let mut af = doc
        .catalog()?
        .get(b"AF")
        .ok()
        .map(|v| util::resolve(doc, v).and_then(|v| Ok(v.as_array()?.clone())))
        .transpose()?
        .unwrap_or_default();
    af.push(Object::Reference(id));
    doc.get_dictionary_mut(catalog_id(doc)?)?.set("AF", af);
    Ok(EditOutcome {
        object_id: Some(id.into()),
        ..Default::default()
    })
}

fn valid_xml(xml: &str) -> Result<()> {
    use quick_xml::{
        events::{BytesStart, Event},
        name::ResolveResult,
        reader::NsReader,
    };
    if xml.len() > MAX_XML {
        return Err(PdfError::Limit("XMP XML bytes".into()));
    }
    // The API accepts UTF-8 XML 1.0, without a DTD. quick-xml is a tokenizer:
    // namespace/attribute/reference and document-envelope checks remain ours.
    if !xml.chars().all(xml_character) {
        return Err(invalid("XMP contains a character forbidden by XML 1.0"));
    }
    let mut reader = NsReader::from_str(xml);
    reader.config_mut().check_end_names = true;
    reader.config_mut().check_comments = true;
    let mut depth = 0usize;
    let mut roots = 0usize;
    let mut first = true;
    let mut events = 0usize;
    loop {
        events += 1;
        if events > 200_000 {
            return Err(PdfError::Limit("XMP event count".into()));
        }
        let event = reader
            .read_event()
            .map_err(|e| invalid(format!("XMP XML: {e}")))?;
        let opens = matches!(&event, Event::Start(_));
        match event {
            Event::DocType(_) => {
                return Err(invalid("XMP cannot contain a DTD or external entities"))
            }
            Event::Start(tag) | Event::Empty(tag) => {
                valid_xml_name(tag.name().as_ref(), true)?;
                valid_attribute_spacing(&tag, tag.name().as_ref().len())?;
                if matches!(
                    reader.resolve_element(tag.name()).0,
                    ResolveResult::Unknown(_)
                ) {
                    return Err(invalid("XMP element uses an undeclared namespace prefix"));
                }
                let mut expanded = HashSet::new();
                for (index, attribute) in tag.attributes().enumerate() {
                    if index >= 1024 {
                        return Err(PdfError::Limit("XMP attributes per element".into()));
                    }
                    let attribute =
                        attribute.map_err(|e| invalid(format!("XMP attribute: {e}")))?;
                    valid_xml_name(attribute.key.as_ref(), true)?;
                    if attribute.value.contains(&b'<') {
                        return Err(invalid("XMP attribute contains an unescaped '<'"));
                    }
                    let value = attribute
                        .decode_and_unescape_value(reader.decoder())
                        .map_err(|e| invalid(format!("XMP attribute value: {e}")))?;
                    if !value.chars().all(xml_character) {
                        return Err(invalid(
                            "XMP attribute contains an invalid character reference",
                        ));
                    }
                    let key = attribute.key.as_ref();
                    if key == b"xmlns" || key.starts_with(b"xmlns:") {
                        continue;
                    }
                    let (namespace, local) = reader.resolve_attribute(attribute.key);
                    let namespace = match namespace {
                        ResolveResult::Unbound => Vec::new(),
                        ResolveResult::Bound(namespace) => {
                            let namespace = std::str::from_utf8(namespace.as_ref())
                                .map_err(|_| invalid("XMP namespace is not UTF-8"))?;
                            quick_xml::escape::unescape(namespace)
                                .map_err(|error| invalid(format!("XMP namespace: {error}")))?
                                .as_bytes()
                                .to_vec()
                        }
                        ResolveResult::Unknown(_) => {
                            return Err(invalid(
                                "XMP attribute uses an undeclared namespace prefix",
                            ))
                        }
                    };
                    if !expanded.insert((namespace, local.as_ref().to_vec())) {
                        return Err(invalid("XMP contains duplicate expanded attribute names"));
                    }
                }
                if depth == 0 {
                    roots += 1;
                    if roots != 1 {
                        return Err(invalid("XMP must contain one XML root"));
                    }
                }
                if opens {
                    depth += 1;
                    if depth > 128 {
                        return Err(PdfError::Limit("XMP depth".into()));
                    }
                }
            }
            Event::End(_) => {
                depth = depth
                    .checked_sub(1)
                    .ok_or_else(|| invalid("unbalanced XMP"))?;
            }
            Event::Text(text) => {
                if text.as_ref().windows(3).any(|part| part == b"]]>") {
                    return Err(invalid("XMP text contains a CDATA closing delimiter"));
                }
                if depth == 0
                    && !text
                        .as_ref()
                        .iter()
                        .all(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
                {
                    return Err(invalid("XMP cannot have text outside its root"));
                }
            }
            Event::CData(_) if depth == 0 => {
                return Err(invalid("XMP CDATA must be inside the root"))
            }
            Event::GeneralRef(reference) => {
                if depth == 0 {
                    return Err(invalid("XMP references must be inside the root"));
                }
                if reference.is_char_ref() {
                    let ch = reference
                        .resolve_char_ref()
                        .map_err(|e| invalid(format!("XMP character reference: {e}")))?
                        .ok_or_else(|| invalid("Invalid XMP character reference"))?;
                    if !xml_character(ch) {
                        return Err(invalid("XMP character reference is forbidden by XML 1.0"));
                    }
                } else if !matches!(
                    reference.as_ref(),
                    b"amp" | b"lt" | b"gt" | b"apos" | b"quot"
                ) {
                    return Err(invalid("XMP contains an undeclared entity reference"));
                }
            }
            Event::Decl(declaration) => {
                if !first {
                    return Err(invalid("An XML declaration must be the first item in XMP"));
                }
                let text = std::str::from_utf8(&declaration)
                    .map_err(|_| invalid("XMP declaration is not UTF-8"))?;
                let start = BytesStart::from_content(text, 3);
                valid_attribute_spacing(&start, 3)?;
                let mut stage = 0;
                for attribute in start.attributes() {
                    let attribute =
                        attribute.map_err(|e| invalid(format!("XMP declaration: {e}")))?;
                    match attribute.key.as_ref() {
                        b"version" if stage == 0 && attribute.value.as_ref() == b"1.0" => stage = 1,
                        b"encoding"
                            if stage == 1 && attribute.value.eq_ignore_ascii_case(b"UTF-8") =>
                        {
                            stage = 2
                        }
                        b"standalone"
                            if (stage == 1 || stage == 2)
                                && matches!(attribute.value.as_ref(), b"yes" | b"no") =>
                        {
                            stage = 3
                        }
                        _ => {
                            return Err(invalid(
                                "XMP requires an ordered XML 1.0 declaration with UTF-8 encoding",
                            ))
                        }
                    }
                }
                if stage == 0 {
                    return Err(invalid("XMP XML declaration requires version 1.0"));
                }
            }
            Event::PI(pi) => {
                valid_xml_name(pi.target(), false)?;
                if pi.target().eq_ignore_ascii_case(b"xml") {
                    return Err(invalid("The XML processing-instruction target is reserved"));
                }
            }
            Event::Eof => break,
            Event::CData(_) | Event::Comment(_) => {}
        }
        first = false;
    }
    if depth != 0 || roots != 1 {
        return Err(invalid("XMP must contain exactly one complete XML root"));
    }
    Ok(())
}

fn signature_dictionary(dict: &Dictionary) -> bool {
    matches!(
        dict.get(b"Type").and_then(Object::as_name).ok(),
        Some(b"Sig" | b"DocTimeStamp")
    ) || (dict.has(b"ByteRange") && dict.has(b"Contents"))
}

fn signature_fields(
    doc: &Document,
    value: &Object,
    inherited: bool,
    ids: &mut HashSet<ObjectId>,
    seen: &mut HashSet<ObjectId>,
    depth: usize,
    budget: &mut usize,
) -> Result<()> {
    if depth > 128 || *budget == 0 {
        return Err(PdfError::Limit("signature field traversal".into()));
    }
    *budget -= 1;
    let identity = value.as_reference().ok();
    if let Some(id) = identity {
        if !seen.insert(id) {
            return Err(invalid("cyclic or repeated signature field reference"));
        }
    }
    let dict = util::dict(doc, value)?;
    let signature = dict
        .get(b"FT")
        .ok()
        .map(|value| util::resolve(doc, value).and_then(|value| Ok(value.as_name()? == b"Sig")))
        .transpose()?
        .unwrap_or(inherited)
        || dict
            .get(b"V")
            .ok()
            .is_some_and(|value| util::dict(doc, value).is_ok_and(signature_dictionary));
    if signature {
        if let Some(id) = identity {
            ids.insert(id);
        }
    }
    if let Ok(kids) = dict.get(b"Kids") {
        for kid in util::resolve(doc, kids)?.as_array()? {
            signature_fields(doc, kid, signature, ids, seen, depth + 1, budget)?;
        }
    }
    Ok(())
}

fn clear_signature_values(
    value: &mut Object,
    signature_ids: &HashSet<ObjectId>,
    field_ids: &HashSet<ObjectId>,
    inherited_field: bool,
    depth: usize,
    budget: &mut usize,
) -> Result<bool> {
    if depth > 128 || *budget == 0 {
        return Err(PdfError::Limit("signature removal traversal".into()));
    }
    *budget -= 1;
    match value {
        Object::Reference(id) => return Ok(!signature_ids.contains(id)),
        Object::Array(values) => {
            let mut retained = Vec::with_capacity(values.len());
            for mut value in std::mem::take(values) {
                if clear_signature_values(
                    &mut value,
                    signature_ids,
                    field_ids,
                    inherited_field,
                    depth + 1,
                    budget,
                )? {
                    retained.push(value);
                }
            }
            *values = retained;
        }
        Object::Dictionary(dict) | Object::Stream(Stream { dict, .. }) => {
            if signature_dictionary(dict) {
                return Ok(false);
            }
            let signature_field = dict.get(b"FT").and_then(Object::as_name).ok().map_or_else(
                || {
                    inherited_field
                        || dict
                            .get(b"Parent")
                            .and_then(Object::as_reference)
                            .is_ok_and(|id| field_ids.contains(&id))
                },
                |kind| kind == b"Sig",
            ) || dict.get(b"V").is_ok_and(|value| {
                matches!(value,Object::Reference(id) if signature_ids.contains(id))
                    || value.as_dict().is_ok_and(signature_dictionary)
            });
            if signature_field {
                for key in [b"V".as_slice(), b"DV", b"AP", b"AS", b"Lock", b"SV"] {
                    dict.remove(key);
                }
            }
            let mut remove = Vec::new();
            for (key, value) in dict.iter_mut() {
                if !clear_signature_values(
                    value,
                    signature_ids,
                    field_ids,
                    signature_field && key == b"Kids",
                    depth + 1,
                    budget,
                )? {
                    remove.push(key.clone());
                }
            }
            for key in remove {
                dict.remove(&key);
            }
        }
        _ => {}
    }
    Ok(true)
}

fn remove_signatures(doc: &mut Document) -> Result<EditOutcome> {
    let mut field_ids = HashSet::new();
    let mut budget = 1_000_000usize;
    let mut form = doc
        .catalog()?
        .get(b"AcroForm")
        .ok()
        .map(|value| util::dict(doc, value).cloned())
        .transpose()?;
    if let Some(form) = &mut form {
        if let Ok(fields) = form.get(b"Fields") {
            let mut seen = HashSet::new();
            for field in util::resolve(doc, fields)?.as_array()? {
                signature_fields(doc, field, false, &mut field_ids, &mut seen, 0, &mut budget)?;
            }
        }
        form.remove(b"SigFlags");
    }
    let mut signature_ids = HashSet::new();
    for (&id, value) in &doc.objects {
        if util::dict(doc, value).is_ok_and(signature_dictionary) {
            signature_ids.insert(id);
        }
    }
    let root = catalog_id(doc)?;
    if let Some(form) = form {
        doc.get_dictionary_mut(root)?.set("AcroForm", form);
    }
    if let Ok(value) = doc.catalog()?.get(b"Perms") {
        let mut permissions = util::dict(doc, value)?.clone();
        for key in [b"DocMDP".as_slice(), b"UR", b"UR3"] {
            permissions.remove(key);
        }
        if !permissions.is_empty() {
            return Err(PdfError::Unsupported(
                "An unknown document permission requires policy-specific signature removal".into(),
            ));
        }
    }
    doc.get_dictionary_mut(root)?.remove(b"Perms");
    doc.get_dictionary_mut(root)?.remove(b"DSS");
    let mut remove = Vec::new();
    for (&id, value) in &mut doc.objects {
        if !clear_signature_values(
            value,
            &signature_ids,
            &field_ids,
            field_ids.contains(&id),
            0,
            &mut budget,
        )? {
            remove.push(id);
        }
    }
    for id in remove {
        doc.objects.remove(&id);
    }
    // This is deliberately a full rewritten working copy. Retaining incremental
    // signature revisions would leave the removed certificate data recoverable.
    doc.prune_objects();
    Ok(EditOutcome { warnings: vec!["Created an unsigned working copy: certificate values, signature-widget appearances, certification permissions and validation evidence were removed. Empty signature fields and ordinary page content remain; this copy carries no prior certificate approval.".into()], ..Default::default() })
}

fn xml_character(ch: char) -> bool {
    matches!(ch, '\u{9}' | '\u{a}' | '\u{d}' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')
}
fn valid_attribute_spacing(bytes: &[u8], name_length: usize) -> Result<()> {
    let space = |byte: u8| matches!(byte, b' ' | b'\t' | b'\r' | b'\n');
    let mut index = name_length;
    while index < bytes.len() {
        if !space(bytes[index]) {
            return Err(invalid("XML attributes must be separated by whitespace"));
        }
        while index < bytes.len() && space(bytes[index]) {
            index += 1;
        }
        if index == bytes.len() {
            break;
        }
        let start = index;
        while index < bytes.len() && !space(bytes[index]) && bytes[index] != b'=' {
            index += 1;
        }
        if index == start {
            return Err(invalid("XML attribute name is missing"));
        }
        while index < bytes.len() && space(bytes[index]) {
            index += 1;
        }
        if bytes.get(index) != Some(&b'=') {
            return Err(invalid("XML attribute requires '='"));
        }
        index += 1;
        while index < bytes.len() && space(bytes[index]) {
            index += 1;
        }
        let quote = *bytes
            .get(index)
            .ok_or_else(|| invalid("XML attribute value is missing"))?;
        if !matches!(quote, b'\'' | b'"') {
            return Err(invalid("XML attribute values must be quoted"));
        }
        index += 1;
        while index < bytes.len() && bytes[index] != quote {
            index += 1;
        }
        if index == bytes.len() {
            return Err(invalid("Unclosed XML attribute value"));
        }
        index += 1;
    }
    Ok(())
}
fn xml_name_start(ch: char) -> bool {
    matches!(ch, ':' | 'A'..='Z' | '_' | 'a'..='z' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{2ff}' | '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}' | '\u{200c}'..='\u{200d}' | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
}
fn valid_xml_name(bytes: &[u8], qualified: bool) -> Result<()> {
    let name = std::str::from_utf8(bytes).map_err(|_| invalid("XMP name is not UTF-8"))?;
    let valid = |part: &str| {
        let mut chars = part.chars();
        chars.next().is_some_and(xml_name_start) && chars.all(|ch| xml_name_start(ch) || matches!(ch, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}'))
    };
    if qualified {
        let parts: Vec<_> = name.split(':').collect();
        if parts.len() > 2 || !parts.iter().all(|part| valid(part)) {
            return Err(invalid("Invalid XMP qualified name"));
        }
    } else if !valid(name) {
        return Err(invalid("Invalid XMP name"));
    }
    Ok(())
}

fn action_kind(dictionary: &Dictionary) -> Option<&[u8]> {
    dictionary.get(b"S").ok()?.as_name().ok()
}
fn external_action(value: &[u8]) -> bool {
    matches!(
        value,
        b"Launch" | b"GoToR" | b"GoToE" | b"URI" | b"SubmitForm" | b"ImportData"
    )
}
fn sanitize_object(
    object: &mut Object,
    options: &SanitizationOptions,
    depth: usize,
    count: &mut usize,
) -> Result<()> {
    if depth > 128 {
        return Err(PdfError::Limit("sanitization object depth".into()));
    }
    let dict = match object {
        Object::Dictionary(d) => Some(d),
        Object::Stream(s) => Some(&mut s.dict),
        Object::Array(values) => {
            for value in values {
                sanitize_object(value, options, depth + 1, count)?;
            }
            None
        }
        _ => None,
    };
    if let Some(dict) = dict {
        let dangerous = action_kind(dict).is_some_and(|s| {
            (options.javascript && s == b"JavaScript")
                || (options.external_actions && external_action(s))
        });
        if dangerous {
            for key in [
                b"S".as_slice(),
                b"JS",
                b"F",
                b"URI",
                b"Next",
                b"D",
                b"Fields",
            ] {
                if dict.remove(key).is_some() {
                    *count += 1;
                }
            }
        }
        let keys: Vec<Vec<u8>> = dict
            .iter()
            .filter_map(|(key, _)| {
                ((options.javascript && matches!(key.as_slice(), b"JavaScript" | b"JS" | b"AA"))
                    || (options.attachments
                        && matches!(
                            key.as_slice(),
                            b"EmbeddedFiles" | b"AF" | b"EF" | b"RF" | b"Collection"
                        ))
                    || (options.metadata && matches!(key.as_slice(), b"Metadata" | b"PieceInfo"))
                    || (options.thumbnails && key.as_slice() == b"Thumb")
                    || (options.private_data
                        && (matches!(key.as_slice(), b"PieceInfo" | b"LastModified")
                            || key.starts_with(b"PdfStudio"))))
                .then(|| key.clone())
            })
            .collect();
        for key in keys {
            dict.remove(&key);
            *count += 1;
        }
        for (_, value) in dict.iter_mut() {
            sanitize_object(value, options, depth + 1, count)?;
        }
    }
    Ok(())
}

pub(crate) fn apply(
    doc: &mut Document,
    command: &ProductionCommand,
    max_pages: usize,
) -> Result<EditOutcome> {
    match command {
        ProductionCommand::SetPageBoxes {
            pages: selection,
            crop,
            bleed,
            trim,
            art,
        } => {
            if selection.is_empty() {
                return Err(invalid("select at least one page"));
            }
            for index in selection {
                let id = pages::at(doc, *index, max_pages)?;
                let media = pages::media_box(doc, id)?;
                for (key, value) in [
                    ("CropBox", crop),
                    ("BleedBox", bleed),
                    ("TrimBox", trim),
                    ("ArtBox", art),
                ] {
                    if let Some(rect) = value {
                        util::validate_rect(*rect)?;
                        if rect[0] < media[0]
                            || rect[1] < media[1]
                            || rect[2] > media[2]
                            || rect[3] > media[3]
                        {
                            return Err(invalid(format!("{key} must fit inside MediaBox")));
                        }
                        doc.get_dictionary_mut(id)?.set(key, util::array(rect));
                    }
                }
            }
        }
        ProductionCommand::SetPageLabels { ranges } => {
            let page_count = pages::list(doc, max_pages)?.len();
            let mut ranges = ranges.clone();
            ranges.sort_by_key(|r| r.page);
            if ranges.windows(2).any(|r| r[0].page == r[1].page) {
                return Err(invalid(
                    "page-label ranges must have distinct starting pages",
                ));
            }
            let mut nums = Vec::new();
            for range in &ranges {
                if range.page >= page_count || range.start == 0 {
                    return Err(invalid("invalid page-label starting page/number"));
                }
                util::validate_text(&range.prefix)?;
                let mut value = dictionary! { "St" => i64::from(range.start) };
                if !range.style.is_empty() {
                    if !["D", "R", "r", "A", "a"].contains(&range.style.as_str()) {
                        return Err(invalid("page-label style must be D/R/r/A/a or empty"));
                    }
                    value.set("S", Object::Name(range.style.as_bytes().to_vec()));
                }
                if !range.prefix.is_empty() {
                    value.set("P", lopdf::text_string(&range.prefix));
                }
                nums.push(Object::Integer(range.page as i64));
                nums.push(Object::Dictionary(value));
            }
            doc.get_dictionary_mut(catalog_id(doc)?)?
                .set("PageLabels", dictionary! { "Nums" => nums });
        }
        ProductionCommand::Sanitize { options } => {
            if options.comments || options.attachments {
                for page in pages::list(doc, max_pages)? {
                    let mut annots = Vec::new();
                    for item in util::annotations(doc, page)? {
                        let subtype = util::dict(doc, &item)?
                            .get(b"Subtype")
                            .ok()
                            .and_then(|v| v.as_name().ok());
                        let keep = if options.comments {
                            matches!(subtype, Some(b"Widget" | b"Link"))
                        } else {
                            !(options.attachments && subtype == Some(b"FileAttachment"))
                        };
                        if keep {
                            annots.push(item);
                        }
                    }
                    doc.get_dictionary_mut(page)?.set("Annots", annots);
                }
            }
            let mut removed = 0;
            for object in doc.objects.values_mut() {
                sanitize_object(object, options, 0, &mut removed)?;
            }
            if options.metadata {
                doc.trailer.remove(b"Info");
            }
            return Ok(EditOutcome { warnings: vec![format!("Removed {removed} selected dictionary entries. Saved PDF is rewritten and unreachable objects are pruned; project undo revisions are retained.")], ..Default::default() });
        }
        ProductionCommand::SetXmp { xml } => {
            valid_xml(xml)?;
            let id = doc.add_object(Stream::new(
                dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
                xml.as_bytes().to_vec(),
            ));
            doc.get_dictionary_mut(catalog_id(doc)?)?
                .set("Metadata", id);
        }
        ProductionCommand::RemoveSignatures => return remove_signatures(doc),
        ProductionCommand::RemoveAttachment { id } => {
            let spec = attachment_spec(doc, id)?;
            let mut entries = attachment_entries(doc)?;
            entries.retain(|_, value| !util::dict(doc, value).is_ok_and(|dict| dict == &spec));
            write_attachments(doc, entries)?;
            rewrite_attachment_graph(doc, &spec, None)?;
        }
        ProductionCommand::RenameAttachment {
            id,
            name,
            description,
        } => {
            util::validate_text(name)?;
            if name.trim().is_empty() || name.len() > 1024 || name.contains(['/', '\\']) {
                return Err(invalid("invalid attachment filename"));
            }
            if let Some(description) = description {
                util::validate_text(description)?;
            }
            let old_spec = attachment_spec(doc, id)?;
            let mut entries = attachment_entries(doc)?;
            if attachments(doc)?
                .iter()
                .any(|a| a.name == *name && a.id != *id)
            {
                return Err(invalid("attachment name already exists"));
            }
            let mut spec = old_spec.clone();
            spec.set("F", lopdf::text_string(name));
            spec.set("UF", lopdf::text_string(name));
            if let Some(description) = description {
                spec.set("Desc", lopdf::text_string(description));
            }
            // Normalize direct specifications on edit, including every AF/FS use.
            let replacement = crate::layer_tools::parse_id(id)
                .ok()
                .filter(|id| {
                    doc.objects
                        .get(id)
                        .is_some_and(|value| matches!(value, Object::Dictionary(_)))
                })
                .unwrap_or_else(|| doc.new_object_id());
            entries.retain(|_, value| !util::dict(doc, value).is_ok_and(|dict| dict == &old_spec));
            entries.insert(
                lopdf::text_string(name).as_str()?.to_vec(),
                Object::Reference(replacement),
            );
            rewrite_attachment_graph(doc, &old_spec, Some(replacement))?;
            doc.objects.insert(replacement, Object::Dictionary(spec));
            write_attachments(doc, entries)?;
        }
        ProductionCommand::SetViewerPreferences {
            display_title,
            reading_direction,
            print_scaling,
            duplex,
        } => {
            if !["L2R", "R2L"].contains(&reading_direction.as_str())
                || !["Simplex", "DuplexFlipShortEdge", "DuplexFlipLongEdge"]
                    .contains(&duplex.as_str())
            {
                return Err(invalid("invalid viewer preference"));
            }
            let mut prefs = doc
                .catalog()?
                .get(b"ViewerPreferences")
                .map(|v| util::dict(doc, v).cloned())
                .unwrap_or_else(|_| Ok(Dictionary::new()))?;
            prefs.set("DisplayDocTitle", *display_title);
            prefs.set(
                "Direction",
                Object::Name(reading_direction.as_bytes().to_vec()),
            );
            prefs.set(
                "PrintScaling",
                Object::Name(if *print_scaling {
                    b"AppDefault".to_vec()
                } else {
                    b"None".to_vec()
                }),
            );
            prefs.set("Duplex", Object::Name(duplex.as_bytes().to_vec()));
            doc.get_dictionary_mut(catalog_id(doc)?)?
                .set("ViewerPreferences", prefs);
        }
        ProductionCommand::Optimize {
            compress_streams,
            remove_unused,
        } => {
            if *compress_streams {
                for object in doc.objects.values_mut() {
                    if let Object::Stream(stream) = object {
                        if !stream.dict.has(b"Filter") {
                            stream.compress()?;
                        }
                    }
                }
            }
            if *remove_unused {
                doc.prune_objects();
            }
        }
    }
    Ok(EditOutcome::default())
}

pub(crate) fn set_output_intent(
    doc: &mut Document,
    identifier: &str,
    profile: &[u8],
) -> Result<EditOutcome> {
    util::validate_text(identifier)?;
    if identifier.trim().is_empty()
        || profile.len() < 128
        || profile.len() > 16 * 1024 * 1024
        || &profile[36..40] != b"acsp"
    {
        return Err(invalid(
            "provide a named ICC profile with a valid 128-byte header",
        ));
    }
    let declared = u32::from_be_bytes(profile[0..4].try_into().unwrap()) as usize;
    if declared != profile.len() {
        return Err(invalid(
            "ICC profile declared length differs from its bytes",
        ));
    }
    let n = match &profile[16..20] {
        b"GRAY" => 1,
        b"RGB " => 3,
        b"CMYK" => 4,
        _ => {
            return Err(PdfError::Unsupported(
                "output profile must describe GRAY, RGB or CMYK".into(),
            ))
        }
    };
    let mut stream = Stream::new(dictionary! { "N" => n }, profile.to_vec());
    stream.compress()?;
    let profile = doc.add_object(stream);
    let intent = doc.add_object(dictionary! { "Type" => "OutputIntent", "S" => "GTS_PDFA1", "OutputConditionIdentifier" => lopdf::text_string(identifier), "Info" => lopdf::text_string(identifier), "DestOutputProfile" => profile });
    doc.get_dictionary_mut(catalog_id(doc)?)?
        .set("OutputIntents", vec![Object::Reference(intent)]);
    Ok(EditOutcome { object_id: Some(intent.into()), warnings: vec!["Output intent embedded. Document content is not color-converted and PDF/A conformance is not implied.".into()], ..Default::default() })
}

pub fn inspect(
    doc: &Document,
    max_pages: usize,
    max_stream_bytes: usize,
) -> Result<ProductionInfo> {
    let mut boxes = Vec::new();
    for (index, id) in pages::list(doc, max_pages)?.into_iter().enumerate() {
        let d = doc.get_dictionary(id)?;
        let optional = |key: &[u8]| d.get(key).ok().map(|v| util::rect(doc, v)).transpose();
        boxes.push(PageBoxes {
            page: index,
            media: pages::media_box(doc, id)?,
            crop: pages::crop_box(doc, id)?,
            bleed: optional(b"BleedBox")?,
            trim: optional(b"TrimBox")?,
            art: optional(b"ArtBox")?,
        });
    }
    let mut intents = Vec::new();
    if let Ok(values) = doc.catalog()?.get(b"OutputIntents") {
        for value in util::resolve(doc, values)?.as_array()? {
            let d = util::dict(doc, value)?;
            let stream = d
                .get(b"DestOutputProfile")
                .ok()
                .and_then(|v| util::resolve(doc, v).ok())
                .and_then(|v| v.as_stream().ok());
            intents.push(OutputIntentInfo {
                identifier: util::dict_text(doc, d, b"OutputConditionIdentifier")
                    .unwrap_or_default(),
                subtype: d.get(b"S").ok().and_then(util::name).unwrap_or_default(),
                profile_bytes: stream.map_or(0, |s| s.content.len()),
                components: stream
                    .and_then(|s| s.dict.get(b"N").ok())
                    .and_then(|v| v.as_i64().ok()),
            });
        }
    }
    let mut labels = Vec::new();
    if let Ok(value) = doc.catalog()?.get(b"PageLabels") {
        let mut stack = vec![(value.clone(), 0usize)];
        let mut seen = HashSet::new();
        while let Some((value, depth)) = stack.pop() {
            if depth > 128 {
                return Err(PdfError::Limit("page-label tree".into()));
            }
            if let Object::Reference(id) = value {
                if !seen.insert(id) {
                    return Err(invalid("cyclic page-label tree"));
                }
            }
            let d = util::dict(doc, &value)?;
            if let Ok(values) = d.get(b"Nums") {
                let nums = util::resolve(doc, values)?.as_array()?;
                if nums.len() % 2 != 0 {
                    return Err(invalid("odd page-label array"));
                }
                for pair in nums.chunks_exact(2) {
                    let page = util::resolve(doc, &pair[0])?.as_i64()?;
                    if page < 0 {
                        return Err(invalid("negative page-label index"));
                    }
                    let label = util::dict(doc, &pair[1])?;
                    labels.push(PageLabelRange {
                        page: page as usize,
                        style: label
                            .get(b"S")
                            .ok()
                            .and_then(util::name)
                            .unwrap_or_default(),
                        prefix: util::dict_text(doc, label, b"P").unwrap_or_default(),
                        start: label
                            .get(b"St")
                            .ok()
                            .and_then(|v| v.as_i64().ok())
                            .unwrap_or(1)
                            .try_into()
                            .map_err(|_| invalid("invalid page-label number"))?,
                    });
                    if labels.len() > max_pages {
                        return Err(PdfError::Limit("page-label entries".into()));
                    }
                }
            }
            if let Ok(values) = d.get(b"Kids") {
                for kid in util::resolve(doc, values)?.as_array()? {
                    stack.push((kid.clone(), depth + 1));
                }
            }
        }
    }
    labels.sort_by_key(|r| r.page);
    let xmp = doc
        .catalog()?
        .get(b"Metadata")
        .ok()
        .map(|v| -> Result<String> {
            let bytes = util::resolve(doc, v)?
                .as_stream()?
                .get_plain_content_with_limit(max_stream_bytes.min(MAX_XML))?;
            String::from_utf8(bytes).map_err(|_| invalid("XMP is not UTF-8"))
        })
        .transpose()?;
    let mut embedded_file_count = 0;
    let mut javascript_count = 0;
    let mut external_action_count = 0;
    for object in doc.objects.values() {
        let d = match object {
            Object::Dictionary(d) => Some(d),
            Object::Stream(s) => Some(&s.dict),
            _ => None,
        };
        if let Some(d) = d {
            if d.get(b"Type").and_then(Object::as_name).ok() == Some(b"EmbeddedFile") {
                embedded_file_count += 1;
            }
            if action_kind(d) == Some(b"JavaScript") || d.has(b"JS") {
                javascript_count += 1;
            }
            if action_kind(d).is_some_and(external_action) {
                external_action_count += 1;
            }
        }
    }
    Ok(ProductionInfo {
        attachments: attachments(doc)?,
        page_boxes: boxes,
        page_labels: labels,
        xmp,
        output_intents: intents,
        embedded_file_count,
        javascript_count,
        external_action_count,
    })
}

pub fn preflight(
    doc: &Document,
    profile: PreflightProfile,
    max_pages: usize,
    max_stream_bytes: usize,
) -> Result<PreflightReport> {
    let info = inspect(doc, max_pages, max_stream_bytes)?;
    let mut findings = Vec::new();
    let mut add = |code: &str,
                   severity: &str,
                   message: String,
                   page,
                   object: Option<ObjectId>,
                   repair: Option<&str>| {
        if findings.len() < 20_000 {
            findings.push(PreflightFinding {
                code: code.into(),
                severity: severity.into(),
                message,
                page,
                object: object.map(object_key),
                repair: repair.map(str::to_owned),
            });
        }
    };
    for (&id, object) in &doc.objects {
        let d = match object {
            Object::Dictionary(d) => Some(d),
            Object::Stream(s) => Some(&s.dict),
            _ => None,
        };
        let Some(d) = d else {
            continue;
        };
        if d.get(b"Type").and_then(Object::as_name).ok() == Some(b"Font") {
            let subtype = d.get(b"Subtype").and_then(Object::as_name).unwrap_or(b"");
            if !matches!(subtype, b"Type0" | b"Type3") {
                let embedded = d
                    .get(b"FontDescriptor")
                    .ok()
                    .and_then(|v| util::dict(doc, v).ok())
                    .is_some_and(|d| {
                        [b"FontFile".as_slice(), b"FontFile2", b"FontFile3"]
                            .iter()
                            .any(|k| d.has(k))
                    });
                if !embedded {
                    add(
                        "font.not_embedded",
                        "warning",
                        "Font program is not embedded; appearance depends on substitution.".into(),
                        None,
                        Some(id),
                        Some("fonts"),
                    );
                }
            }
            if matches!(subtype, b"Type0" | b"TrueType" | b"Type1") && !d.has(b"ToUnicode") {
                add("font.no_unicode_map", "warning", "Font has no ToUnicode mapping. Extraction and assistive reading require review.".into(), None, Some(id), None);
            }
        }
        if action_kind(d) == Some(b"JavaScript") {
            add(
                "action.javascript",
                "warning",
                "Document contains a JavaScript action.".into(),
                None,
                Some(id),
                Some("sanitize"),
            );
        }
        if action_kind(d).is_some_and(external_action) {
            add(
                "action.external",
                "info",
                "Document contains an action to an external resource.".into(),
                None,
                Some(id),
                Some("sanitize"),
            );
        }
        if d.get(b"SMask")
            .is_ok_and(|v| v.as_name().ok() != Some(b"None"))
            || [b"ca".as_slice(), b"CA"]
                .iter()
                .any(|k| d.get(k).and_then(Object::as_float).is_ok_and(|v| v < 1.))
        {
            add(
                "graphics.transparency",
                "info",
                "Transparency requires an output process that supports it.".into(),
                None,
                Some(id),
                None,
            );
        }
        if d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image")
            && d.get(b"ColorSpace").and_then(Object::as_name).ok() == Some(b"DeviceRGB")
        {
            add(
                "image.device_rgb",
                "info",
                "RGB image has no embedded profile in its direct color-space entry.".into(),
                None,
                Some(id),
                Some("output_intent"),
            );
        }
    }
    if matches!(profile, PreflightProfile::Archive | PreflightProfile::Print) {
        if info.output_intents.is_empty() {
            add(
                "document.no_output_intent",
                "warning",
                "No output intent declares the intended color condition.".into(),
                None,
                None,
                Some("output_intent"),
            );
        }
        if info.xmp.is_none() {
            add(
                "document.no_xmp",
                "warning",
                "No XMP metadata stream is present.".into(),
                None,
                None,
                Some("metadata"),
            );
        }
    }
    if matches!(
        profile,
        PreflightProfile::Accessibility | PreflightProfile::Archive
    ) {
        if !doc.catalog()?.has(b"StructTreeRoot") {
            add(
                "accessibility.no_tags",
                "warning",
                "The document has no logical structure tree.".into(),
                None,
                None,
                Some("accessibility"),
            );
        }
        if !doc.catalog()?.has(b"Lang") {
            add(
                "accessibility.no_language",
                "warning",
                "The document language is not specified.".into(),
                None,
                None,
                Some("accessibility"),
            );
        }
    }
    for boxes in &info.page_boxes {
        if matches!(profile, PreflightProfile::Print) && boxes.trim.is_none() {
            add(
                "page.no_trim",
                "info",
                "No explicit trim box is defined for this page.".into(),
                Some(boxes.page),
                None,
                Some("page_boxes"),
            );
        }
        for (name, rect) in [
            ("CropBox", Some(boxes.crop)),
            ("BleedBox", boxes.bleed),
            ("TrimBox", boxes.trim),
            ("ArtBox", boxes.art),
        ] {
            if let Some(rect) = rect {
                if rect[0] < boxes.media[0]
                    || rect[1] < boxes.media[1]
                    || rect[2] > boxes.media[2]
                    || rect[3] > boxes.media[3]
                {
                    add(
                        "page.box_outside_media",
                        "error",
                        format!("{name} extends beyond MediaBox."),
                        Some(boxes.page),
                        None,
                        Some("page_boxes"),
                    );
                }
            }
        }
    }
    drop(add);
    if findings.len() >= 20_000 {
        return Err(PdfError::Limit("preflight findings".into()));
    }
    Ok(PreflightReport { profile, pages_checked: info.page_boxes.len(), objects_checked: doc.objects.len(), findings, certification: false, scope: "Structural font, metadata, action, color, transparency, page-box and accessibility prerequisites. Complete standards validation and human reading-order review remain separate checks.".into() })
}
