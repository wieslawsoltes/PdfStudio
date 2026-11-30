//! Declarative form authoring, bounded XFA data exchange and explicit native
//! appearance conversion. No PDF JavaScript, FormCalc or XFA script is executed.
use crate::{
    accessibility, content, error::invalid, font::FontState, forms, pages, util, ChoiceOption,
    EditOutcome, FieldInfo, FieldValue, PdfError, Rect, Result,
};
use lopdf::{
    content::{Content, Operation},
    dictionary, Dictionary, Document, Object, ObjectId, Stream,
};
use quick_xml::{events::Event, Reader};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const MAX_XML: usize = 16 * 1024 * 1024;
const MAX_XML_NODES: usize = 100_000;
const MAX_RULES: usize = 1_000;
const MAX_EXPRESSION_NODES: usize = 10_000;
const RULES_KEY: &[u8] = b"PdfStudioCalculations";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum CalculationExpression {
    Number { value: f64 },
    Field { name: String },
    Add { left: Box<Self>, right: Box<Self> },
    Subtract { left: Box<Self>, right: Box<Self> },
    Multiply { left: Box<Self>, right: Box<Self> },
    Divide { left: Box<Self>, right: Box<Self> },
    Negate { value: Box<Self> },
    Round { value: Box<Self>, digits: u8 },
    Sum { values: Vec<Self> },
    Product { values: Vec<Self> },
    Minimum { values: Vec<Self> },
    Maximum { values: Vec<Self> },
    Average { values: Vec<Self> },
}
fn default_precision() -> u8 {
    2
}
fn default_true() -> bool {
    true
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FieldCalculation {
    pub field: String,
    pub expression: CalculationExpression,
    #[serde(default = "default_precision")]
    pub precision: u8,
    #[serde(default = "default_true")]
    pub empty_as_zero: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FieldPropertiesPatch {
    pub read_only: Option<bool>,
    pub required: Option<bool>,
    pub no_export: Option<bool>,
    pub tooltip: Option<String>,
    pub mapping_name: Option<String>,
    pub default_value: Option<FieldValue>,
    pub multiline: Option<bool>,
    pub password: Option<bool>,
    pub max_length: Option<usize>,
    pub alignment: Option<String>,
    pub font_size: Option<f32>,
    pub color: Option<[f32; 3]>,
    pub options: Option<Vec<ChoiceOption>>,
    #[serde(default)]
    pub clear: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FieldProperties {
    pub field: FieldInfo,
    pub tooltip: Option<String>,
    pub mapping_name: Option<String>,
    pub default_value: Option<FieldValue>,
    pub multiline: bool,
    pub password: bool,
    pub no_export: bool,
    pub max_length: Option<usize>,
    pub alignment: String,
    pub has_actions: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct XfaPacketInfo {
    pub name: String,
    pub bytes: usize,
    pub xml_valid: bool,
    pub error: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct XfaPacketData {
    pub name: String,
    pub bytes: Vec<u8>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct XfaDataValue {
    pub path: String,
    pub value: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct XfaInfo {
    pub present: bool,
    pub dynamic: bool,
    pub scripted: bool,
    pub packets: Vec<XfaPacketInfo>,
    pub data: Vec<XfaDataValue>,
    pub can_keep_acroform: bool,
    pub can_flatten_appearances: bool,
    pub limitations: Vec<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FormWorkflowReport {
    pub fields: Vec<FieldProperties>,
    pub calculations: Vec<FieldCalculation>,
    pub calculation_order: Vec<String>,
    pub xfa: XfaInfo,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum XfaConversionMode {
    KeepAcroform,
    FlattenAppearances,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RadioWidget {
    pub value: String,
    pub rect: Rect,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum FormWorkflowCommand {
    PatchField {
        name: String,
        patch: FieldPropertiesPatch,
    },
    RenameField {
        name: String,
        new_name: String,
    },
    DeleteField {
        name: String,
    },
    AddSignatureField {
        page: usize,
        name: String,
        rect: Rect,
        #[serde(default)]
        tooltip: Option<String>,
    },
    AddRadioGroup {
        page: usize,
        name: String,
        options: Vec<RadioWidget>,
        #[serde(default)]
        selected: Option<String>,
        #[serde(default)]
        tooltip: Option<String>,
    },
    SetCalculation {
        calculation: FieldCalculation,
    },
    RemoveCalculation {
        field: String,
    },
    Recalculate,
    ImportValues {
        format: FormDataFormat,
        data: Vec<u8>,
        #[serde(default)]
        ignore_unknown: bool,
    },
    ResetValues {
        #[serde(default)]
        fields: Vec<String>,
    },
    ClearFieldValues {
        name: String,
    },
    ImportXfaDatasets {
        xml: String,
        #[serde(default)]
        synchronize_acroform: bool,
    },
    ConvertXfa {
        mode: XfaConversionMode,
    },
}

fn acroform(doc: &Document) -> Result<Dictionary> {
    doc.catalog()?
        .get(b"AcroForm")
        .ok()
        .map(|value| util::dict(doc, value).cloned())
        .transpose()
        .map(Option::unwrap_or_default)
}
fn put_form(doc: &mut Document, value: Dictionary) -> Result<()> {
    if let Some(id) = doc
        .catalog()?
        .get(b"AcroForm")
        .ok()
        .and_then(|value| value.as_reference().ok())
    {
        doc.objects.insert(id, Object::Dictionary(value));
    } else {
        let id = doc.add_object(value);
        doc.catalog_mut()?.set("AcroForm", id);
    }
    Ok(())
}
fn field_named(doc: &Document, name: &str) -> Result<forms::Field> {
    util::validate_text(name)?;
    let matches = forms::fields(doc)?
        .into_iter()
        .filter(|field| field.name == name)
        .collect::<Vec<_>>();
    if matches.len() > 1 {
        return Err(PdfError::Conflict(format!(
            "field name {name} is ambiguous"
        )));
    }
    matches
        .into_iter()
        .next()
        .ok_or_else(|| PdfError::NotFound(format!("field {name}")))
}
fn native_only(doc: &Document) -> Result<()> {
    if forms::has_xfa(doc) {
        return Err(PdfError::Unsupported("convert the existing native XFA fallback to AcroForm before authoring its fields or calculations".into()));
    }
    Ok(())
}

pub fn export_xfa_packets(doc: &Document, max_stream_bytes: usize) -> Result<Vec<XfaPacketData>> {
    let form = acroform(doc)?;
    let Some(value) = form.get(b"XFA").ok() else {
        return Ok(vec![]);
    };
    let limit = max_stream_bytes.min(MAX_XML);
    let mut total = 0usize;
    let mut packet = |name: String, value: &Object| -> Result<XfaPacketData> {
        if name.is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
            return Err(invalid("invalid XFA packet name"));
        }
        let stream = util::resolve(doc, value)?.as_stream()?;
        let remaining = limit
            .checked_sub(total)
            .ok_or_else(|| PdfError::Limit("cumulative XFA bytes".into()))?;
        let bytes = stream.get_plain_content_with_limit(remaining)?;
        total = total
            .checked_add(bytes.len())
            .filter(|total| *total <= limit)
            .ok_or_else(|| PdfError::Limit("cumulative XFA bytes".into()))?;
        Ok(XfaPacketData { name, bytes })
    };
    match util::resolve(doc, value)? {
        Object::Stream(_) => Ok(vec![packet("xdp".into(), value)?]),
        Object::Array(values) => {
            if values.len() % 2 != 0 || values.len() > 512 {
                return Err(invalid(
                    "XFA packet array must contain at most 256 name/stream pairs",
                ));
            }
            values
                .chunks_exact(2)
                .map(|pair| {
                    packet(
                        util::text(doc, &pair[0])
                            .ok_or_else(|| invalid("XFA packet name must be a text string"))?,
                        &pair[1],
                    )
                })
                .collect()
        }
        _ => Err(invalid("AcroForm/XFA must be a stream or packet array")),
    }
}

#[derive(Clone)]
struct XmlNode {
    name: String,
    qualified: String,
    attributes: BTreeMap<String, String>,
    children: Vec<usize>,
    text: String,
    start: usize,
    open_end: usize,
    end_start: usize,
    end: usize,
    empty: bool,
    parent: Option<usize>,
}
struct XmlDocument {
    nodes: Vec<XmlNode>,
    root: usize,
}
fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}
fn xml_name(name: &str) -> Result<()> {
    fn start(ch: char) -> bool {
        ch == '_'
            || ch.is_ascii_alphabetic()
            || matches!(ch,'\u{c0}'..='\u{d6}'|'\u{d8}'..='\u{f6}'|'\u{f8}'..='\u{2ff}'|'\u{370}'..='\u{37d}'|'\u{37f}'..='\u{1fff}'|'\u{200c}'..='\u{200d}'|'\u{2070}'..='\u{218f}'|'\u{2c00}'..='\u{2fef}'|'\u{3001}'..='\u{d7ff}'|'\u{f900}'..='\u{fdcf}'|'\u{fdf0}'..='\u{fffd}'|'\u{10000}'..='\u{effff}')
    }
    let parts = name.split(':').collect::<Vec<_>>();
    if parts.len() > 2
        || parts.iter().any(|part| {
            let mut chars = part.chars();
            !chars.next().is_some_and(start) || chars.any(|ch| {
                !start(ch)
                    && !ch.is_ascii_digit()
                    && !matches!(ch,'-'|'.'|'\u{b7}'|'\u{300}'..='\u{36f}'|'\u{203f}'..='\u{2040}')
            })
        })
    {
        return Err(invalid("invalid XML qualified name"));
    }
    Ok(())
}
fn xml_characters(value: &str) -> Result<()> {
    if value.chars().any(|ch|matches!(ch,'\u{0}'..='\u{8}'|'\u{b}'|'\u{c}'|'\u{e}'..='\u{1f}'|'\u{fffe}'|'\u{ffff}')) {return Err(invalid("XML contains an invalid character"));}
    Ok(())
}
fn namespace<'a>(xml: &'a XmlDocument, mut index: usize, prefix: &str) -> Option<&'a str> {
    if prefix == "xml" {
        return Some("http://www.w3.org/XML/1998/namespace");
    }
    let key = if prefix.is_empty() {
        "xmlns".to_owned()
    } else {
        format!("xmlns:{prefix}")
    };
    loop {
        if let Some(value) = xml.nodes[index].attributes.get(&key) {
            return Some(value);
        }
        index = xml.nodes[index].parent?;
    }
}
fn datasets_namespace(xml: &XmlDocument, index: usize) -> Result<()> {
    let name = &xml.nodes[index].qualified;
    let prefix = name.split_once(':').map_or("", |(prefix, _)| prefix);
    if namespace(xml, index, prefix) != Some("http://www.xfa.org/schema/xfa-data/1.0/") {
        return Err(invalid("datasets must use the XFA data namespace"));
    }
    Ok(())
}
fn is_datasets(xml: &XmlDocument, index: usize) -> bool {
    xml.nodes[index].name == "datasets" && datasets_namespace(xml, index).is_ok()
}
fn standalone_packet(
    bytes: &[u8],
    xml: &XmlDocument,
    index: usize,
    limit: usize,
) -> Result<Vec<u8>> {
    let node = &xml.nodes[index];
    let mut lineage = vec![index];
    let mut current = index;
    while let Some(parent) = xml.nodes[current].parent {
        lineage.push(parent);
        current = parent;
    }
    let mut inherited = BTreeMap::new();
    for ancestor in lineage.into_iter().rev() {
        for (key, value) in &xml.nodes[ancestor].attributes {
            if key == "xmlns" || key.starts_with("xmlns:") {
                inherited.insert(key.clone(), value.clone());
            }
        }
    }
    let mut declarations = String::new();
    for (key, value) in inherited {
        if !node.attributes.contains_key(&key) {
            declarations.push_str(&format!(" {key}=\"{}\"", quick_xml::escape::escape(&value)));
        }
    }
    let insertion = node.open_end - if node.empty { 2 } else { 1 };
    let mut output = Vec::new();
    output.extend_from_slice(&bytes[node.start..insertion]);
    output.extend_from_slice(declarations.as_bytes());
    output.extend_from_slice(&bytes[insertion..node.end]);
    if output.len() > limit.min(MAX_XML) {
        return Err(PdfError::Limit("exported XFA packet bytes".into()));
    }
    Ok(output)
}
fn parse_xml(bytes: &[u8], limit: usize) -> Result<XmlDocument> {
    if bytes.len() > limit.min(MAX_XML) {
        return Err(PdfError::Limit("XFA XML bytes".into()));
    }
    let xml = std::str::from_utf8(bytes).map_err(|_| {
        PdfError::Unsupported(
            "XML editing requires a UTF-8 packet; original packet bytes remain exportable".into(),
        )
    })?;
    xml_characters(xml)?;
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = true;
    let mut nodes = vec![];
    let mut stack: Vec<usize> = vec![];
    let mut roots = vec![];
    let mut text_bytes = 0usize;
    let mut events = 0usize;
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader
            .read_event()
            .map_err(|error| invalid(format!("XFA XML: {error}")))?;
        let end = reader.buffer_position() as usize;
        events += 1;
        if events > MAX_XML_NODES * 8 {
            return Err(PdfError::Limit("XFA XML events".into()));
        }
        match event {
            Event::DocType(_) => {
                return Err(invalid("XML DTDs and external entities are not allowed"))
            }
            Event::Start(ref element) | Event::Empty(ref element) => {
                if nodes.len() >= MAX_XML_NODES || stack.len() >= 128 {
                    return Err(PdfError::Limit("XFA XML tree complexity".into()));
                }
                let qualified = std::str::from_utf8(element.name().as_ref())
                    .map_err(|_| invalid("invalid XML element name"))?
                    .to_owned();
                xml_name(&qualified)?;
                let mut attributes = BTreeMap::new();
                for attribute in element.attributes().with_checks(true) {
                    let attribute =
                        attribute.map_err(|error| invalid(format!("XML attribute: {error}")))?;
                    if attributes.len() >= 256 {
                        return Err(PdfError::Limit("XML attributes".into()));
                    }
                    let name = std::str::from_utf8(attribute.key.as_ref())
                        .map_err(|_| invalid("invalid XML attribute name"))?
                        .to_owned();
                    xml_name(&name)?;
                    let value = attribute
                        .decode_and_unescape_value(reader.decoder())
                        .map_err(|error| invalid(format!("XML attribute value: {error}")))?
                        .into_owned();
                    xml_characters(&value)?;
                    attributes.insert(name, value);
                }
                let empty = matches!(event, Event::Empty(_));
                let index = nodes.len();
                nodes.push(XmlNode {
                    name: local(&qualified).into(),
                    qualified,
                    attributes,
                    children: vec![],
                    text: String::new(),
                    start,
                    open_end: end,
                    end_start: end,
                    end,
                    empty,
                    parent: stack.last().copied(),
                });
                if let Some(parent) = stack.last() {
                    nodes[*parent].children.push(index);
                } else {
                    roots.push(index);
                }
                if !empty {
                    stack.push(index);
                }
            }
            Event::End(_) => {
                let index = stack
                    .pop()
                    .ok_or_else(|| invalid("unbalanced XML end tag"))?;
                nodes[index].end_start = start;
                nodes[index].end = end;
            }
            Event::Text(text) => {
                let value = text
                    .xml_content()
                    .map_err(|error| invalid(format!("XML text: {error}")))?;
                text_bytes += value.len();
                xml_characters(&value)?;
                if let Some(index) = stack.last() {
                    nodes[*index].text.push_str(&value);
                } else if !value.trim().is_empty() {
                    return Err(invalid("XML text outside the root"));
                }
            }
            Event::CData(text) => {
                let value = text
                    .decode()
                    .map_err(|error| invalid(format!("XML CDATA: {error}")))?;
                text_bytes += value.len();
                xml_characters(&value)?;
                if let Some(index) = stack.last() {
                    nodes[*index].text.push_str(&value);
                } else {
                    return Err(invalid("XML CDATA outside the root"));
                }
            }
            Event::GeneralRef(reference) => {
                let value = if let Some(value) = reference
                    .resolve_char_ref()
                    .map_err(|error| invalid(format!("XML character reference: {error}")))?
                {
                    value.to_string()
                } else {
                    match reference
                        .decode()
                        .map_err(|error| invalid(format!("XML entity: {error}")))?
                        .as_ref()
                    {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "apos" => "'",
                        "quot" => "\"",
                        _ => return Err(invalid("XML general entities are not allowed")),
                    }
                    .into()
                };
                text_bytes += value.len();
                xml_characters(&value)?;
                let index = stack
                    .last()
                    .ok_or_else(|| invalid("XML entity outside root"))?;
                nodes[*index].text.push_str(&value);
            }
            Event::Decl(declaration) => {
                if !nodes.is_empty() {
                    return Err(invalid(
                        "an XML declaration may only appear before the root",
                    ));
                }
                if let Some(encoding) = declaration.encoding() {
                    let encoding =
                        encoding.map_err(|error| invalid(format!("XML encoding: {error}")))?;
                    if !encoding.eq_ignore_ascii_case(b"UTF-8")
                        && !encoding.eq_ignore_ascii_case(b"UTF8")
                    {
                        return Err(PdfError::Unsupported(
                            "XML editing requires UTF-8 encoding".into(),
                        ));
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        if text_bytes > limit.min(MAX_XML) {
            return Err(PdfError::Limit("XFA XML decoded text".into()));
        }
    }
    if !stack.is_empty() || roots.len() != 1 {
        return Err(invalid("XML must have one complete root element"));
    }
    let result = XmlDocument {
        nodes,
        root: roots[0],
    };
    for (index, node) in result.nodes.iter().enumerate() {
        if let Some((prefix, _)) = node.qualified.split_once(':') {
            if prefix == "xmlns" || namespace(&result, index, prefix).is_none_or(str::is_empty) {
                return Err(invalid("XML element has an undefined namespace prefix"));
            }
        }
        let mut expanded = HashSet::new();
        for (name, value) in &node.attributes {
            if name == "xmlns" || name.starts_with("xmlns:") {
                if value == "http://www.w3.org/2000/xmlns/"
                    || name == "xmlns:xmlns"
                    || (name == "xmlns:xml" && value != "http://www.w3.org/XML/1998/namespace")
                    || (name != "xmlns:xml" && value == "http://www.w3.org/XML/1998/namespace")
                    || (name.starts_with("xmlns:") && value.is_empty())
                {
                    return Err(invalid("invalid reserved XML namespace binding"));
                }
                continue;
            }
            let (uri, name) = match name.split_once(':') {
                Some((prefix, local)) => (
                    namespace(&result, index, prefix)
                        .filter(|uri| !uri.is_empty())
                        .ok_or_else(|| {
                            invalid("XML attribute has an undefined namespace prefix")
                        })?,
                    local,
                ),
                None => ("", name.as_str()),
            };
            if !expanded.insert((uri, name)) {
                return Err(invalid("duplicate expanded XML attribute name"));
            }
        }
    }
    Ok(result)
}
fn datasets_node(xml: &XmlDocument) -> Result<Option<usize>> {
    let values = std::iter::once(xml.root)
        .chain(xml.nodes[xml.root].children.iter().copied())
        .filter(|index| is_datasets(xml, *index))
        .collect::<Vec<_>>();
    if values.len() > 1 {
        return Err(invalid("more than one XFA datasets packet"));
    }
    Ok(values.first().copied())
}
fn data_values(xml: &XmlDocument, datasets: usize) -> Result<Vec<XfaDataValue>> {
    let roots = xml.nodes[datasets]
        .children
        .iter()
        .filter(|index| {
            xml.nodes[**index].name == "data" && datasets_namespace(xml, **index).is_ok()
        })
        .copied()
        .collect::<Vec<_>>();
    if roots.len() > 1 {
        return Err(invalid("multiple xfa:data containers"));
    }
    let Some(root) = roots.first() else {
        return Ok(vec![]);
    };
    let mut values = vec![];
    fn visit(
        xml: &XmlDocument,
        parent: usize,
        path: &str,
        values: &mut Vec<XfaDataValue>,
    ) -> Result<()> {
        let mut indices = HashMap::<String, usize>::new();
        for index in &xml.nodes[parent].children {
            let node = &xml.nodes[*index];
            let number = indices.entry(node.name.clone()).or_default();
            let name = format!("{}[{}]", node.name, *number);
            *number += 1;
            let path = if path.is_empty() {
                name
            } else {
                format!("{path}.{name}")
            };
            if path.len() > 16_384 {
                return Err(PdfError::Limit("XFA dataset path length".into()));
            }
            if node.children.is_empty()
                && node
                    .attributes
                    .iter()
                    .all(|(key, value)| local(key) != "dataNode" || value != "dataGroup")
            {
                util::validate_text(&node.text)?;
                values.push(XfaDataValue {
                    path,
                    value: node.text.clone(),
                });
            } else {
                visit(xml, *index, &path, values)?;
            }
        }
        Ok(())
    }
    visit(xml, *root, "", &mut values)?;
    Ok(values)
}
pub fn export_xfa_datasets(doc: &Document, max_stream_bytes: usize) -> Result<Option<Vec<u8>>> {
    let packets = export_xfa_packets(doc, max_stream_bytes)?;
    let context = package_context(&packets, max_stream_bytes);
    let mut found = None;
    for packet in &packets {
        if packet.name == "datasets" {
            if found.is_some() {
                return Err(invalid("duplicate datasets packets"));
            }
            let packet_bytes =
                standalone_array_packet(&packets, packet, context.as_ref(), max_stream_bytes)?;
            let xml = parse_xml(&packet_bytes, max_stream_bytes)?;
            if xml.nodes[xml.root].name != "datasets" {
                return Err(invalid("datasets packet has another XML root"));
            }
            datasets_namespace(&xml, xml.root)?;
            found = Some(packet_bytes);
        } else if packet.name == "xdp" {
            let xml = parse_xml(&packet.bytes, max_stream_bytes)?;
            if let Some(index) = datasets_node(&xml)? {
                if found.is_some() {
                    return Err(invalid("duplicate datasets packets"));
                }
                found = Some(standalone_packet(
                    &packet.bytes,
                    &xml,
                    index,
                    max_stream_bytes,
                )?);
            }
        }
    }
    Ok(found)
}

// XFA packet arrays can declare namespaces in the preamble. A packet is
// interpreted in its original package context and exported with inherited
// declarations materialized; all other packet bytes remain unchanged.
fn package_context(packets: &[XfaPacketData], limit: usize) -> Option<(Vec<u8>, XmlDocument)> {
    if !packets.iter().any(|packet| packet.name == "preamble") {
        return None;
    }
    let bytes = packets
        .iter()
        .flat_map(|packet| packet.bytes.iter().copied())
        .collect::<Vec<_>>();
    let xml = parse_xml(&bytes, limit).ok()?;
    Some((bytes, xml))
}
fn standalone_array_packet(
    packets: &[XfaPacketData],
    packet: &XfaPacketData,
    context: Option<&(Vec<u8>, XmlDocument)>,
    limit: usize,
) -> Result<Vec<u8>> {
    if let Some((bytes, package)) = context {
        let start = packets
            .iter()
            .take_while(|candidate| !std::ptr::eq(*candidate, packet))
            .map(|candidate| candidate.bytes.len())
            .sum::<usize>();
        if let Some(index) = package
            .nodes
            .iter()
            .position(|node| node.start >= start && node.end <= start + packet.bytes.len())
        {
            return standalone_packet(bytes, package, index, limit);
        }
    }
    if packet.bytes.len() > limit.min(MAX_XML) {
        return Err(PdfError::Limit("XFA packet inspection bytes".into()));
    }
    Ok(packet.bytes.clone())
}

fn read_rules(doc: &Document) -> Result<Vec<FieldCalculation>> {
    let form = acroform(doc)?;
    let Some(value) = form.get(RULES_KEY).ok() else {
        return Ok(vec![]);
    };
    let value = util::resolve(doc, value)?;
    let bytes = value.as_str()?;
    if bytes.len() > MAX_XML {
        return Err(PdfError::Limit("declarative calculation bytes".into()));
    }
    let rules: Vec<FieldCalculation> = serde_json::from_slice(bytes)?;
    if rules.len() > MAX_RULES {
        return Err(PdfError::Limit("declarative calculation count".into()));
    }
    Ok(rules)
}
fn dependencies(expression: &CalculationExpression) -> Result<BTreeSet<String>> {
    let mut output = BTreeSet::new();
    let mut pending = vec![(expression, 0usize)];
    let mut work = 0;
    while let Some((expression, depth)) = pending.pop() {
        work += 1;
        if work > MAX_EXPRESSION_NODES || depth > 64 {
            return Err(PdfError::Limit("calculation expression complexity".into()));
        }
        match expression {
            CalculationExpression::Number { value } => {
                if !value.is_finite() {
                    return Err(invalid("calculation constants must be finite"));
                }
            }
            CalculationExpression::Field { name } => {
                util::validate_text(name)?;
                if name.is_empty() {
                    return Err(invalid("calculation field name is empty"));
                }
                output.insert(name.clone());
            }
            CalculationExpression::Add { left, right }
            | CalculationExpression::Subtract { left, right }
            | CalculationExpression::Multiply { left, right }
            | CalculationExpression::Divide { left, right } => {
                pending.push((left, depth + 1));
                pending.push((right, depth + 1));
            }
            CalculationExpression::Negate { value } => pending.push((value, depth + 1)),
            CalculationExpression::Round { value, digits } => {
                if *digits > 12 {
                    return Err(invalid("rounding precision must be at most 12"));
                }
                pending.push((value, depth + 1));
            }
            CalculationExpression::Sum { values }
            | CalculationExpression::Product { values }
            | CalculationExpression::Minimum { values }
            | CalculationExpression::Maximum { values }
            | CalculationExpression::Average { values } => {
                if values.is_empty() {
                    return Err(invalid("calculation aggregate must contain an operand"));
                }
                for value in values {
                    pending.push((value, depth + 1));
                }
            }
        }
    }
    Ok(output)
}
fn calculation_order(doc: &Document, rules: &[FieldCalculation]) -> Result<Vec<usize>> {
    if rules.is_empty() {
        return Ok(vec![]);
    }
    if rules.len() > MAX_RULES {
        return Err(PdfError::Limit("calculation count".into()));
    }
    let fields = forms::fields(doc)?;
    let mut names = HashMap::new();
    for field in &fields {
        if names.insert(field.name.clone(), field).is_some() {
            return Err(PdfError::Conflict(
                "duplicate field names prevent deterministic calculations".into(),
            ));
        }
    }
    let mut targets = HashMap::new();
    for (index, rule) in rules.iter().enumerate() {
        if rule.precision > 12 {
            return Err(invalid("calculation precision must be at most 12"));
        }
        let field = names
            .get(&rule.field)
            .ok_or_else(|| PdfError::NotFound(format!("calculation target {}", rule.field)))?;
        if forms::field_type(field) != "Tx" {
            return Err(invalid("calculation targets must be text fields"));
        }
        if forms::flags(field) & (1 << 13) != 0 {
            return Err(invalid(
                "password fields cannot be persisted calculation targets",
            ));
        }
        if targets.insert(rule.field.clone(), index).is_some() {
            return Err(invalid("duplicate calculation target"));
        }
    }
    let mut incoming = vec![0usize; rules.len()];
    let mut next = vec![vec![]; rules.len()];
    for (index, rule) in rules.iter().enumerate() {
        for name in dependencies(&rule.expression)? {
            if !names.contains_key(&name) {
                return Err(PdfError::NotFound(format!("calculation input {name}")));
            }
            if forms::field_type(names[&name]) == "Tx"
                && forms::flags(names[&name]) & (1 << 13) != 0
            {
                return Err(invalid(
                    "password fields cannot be persisted calculation inputs",
                ));
            }
            if let Some(source) = targets.get(&name) {
                incoming[index] += 1;
                next[*source].push(index);
            }
        }
    }
    let mut ready = incoming
        .iter()
        .enumerate()
        .filter_map(|(index, count)| (*count == 0).then_some(index))
        .collect::<BTreeSet<_>>();
    let mut order = vec![];
    while let Some(index) = ready.pop_first() {
        order.push(index);
        for target in &next[index] {
            incoming[*target] -= 1;
            if incoming[*target] == 0 {
                ready.insert(*target);
            }
        }
    }
    if order.len() != rules.len() {
        return Err(PdfError::Conflict("calculation dependency cycle".into()));
    }
    Ok(order)
}
fn write_rules(doc: &mut Document, rules: &[FieldCalculation]) -> Result<()> {
    let order = calculation_order(doc, rules)?;
    let fields = forms::fields(doc)?
        .into_iter()
        .map(|field| (field.name, field.id))
        .collect::<HashMap<_, _>>();
    let mut form = acroform(doc)?;
    let previous = read_rules(doc)?
        .into_iter()
        .filter_map(|rule| fields.get(&rule.field).copied())
        .chain(
            rules
                .iter()
                .filter_map(|rule| fields.get(&rule.field).copied()),
        )
        .collect::<HashSet<_>>();
    let mut co = form
        .get(b"CO")
        .ok()
        .map(|value| Ok::<_, PdfError>(util::resolve(doc, value)?.as_array()?.clone()))
        .transpose()?
        .unwrap_or_default();
    co.retain(|value| !value.as_reference().is_ok_and(|id| previous.contains(&id)));
    co.extend(
        order
            .iter()
            .map(|index| Object::Reference(fields[&rules[*index].field])),
    );
    if rules.is_empty() {
        form.remove(RULES_KEY);
    } else {
        form.set(
            RULES_KEY.to_vec(),
            Object::String(serde_json::to_vec(rules)?, lopdf::StringFormat::Hexadecimal),
        );
    }
    if co.is_empty() {
        form.remove(b"CO");
    } else {
        form.set("CO", Object::Array(co));
    }
    put_form(doc, form)
}
fn numeric(value: &FieldValue, empty_as_zero: bool, name: &str) -> Result<f64> {
    let value = match value {
        FieldValue::Checked(value) => return Ok(if *value { 1.0 } else { 0.0 }),
        FieldValue::Text(value) | FieldValue::Name(value) => value.trim(),
        FieldValue::Empty => "",
        FieldValue::Choices(values) if values.len() == 1 => values[0].trim(),
        _ => {
            return Err(invalid(format!(
                "calculation input {name} is not one numeric value"
            )))
        }
    };
    if value.is_empty() && empty_as_zero {
        return Ok(0.0);
    }
    let number = value.parse::<f64>().map_err(|_| {
        invalid(format!(
            "calculation input {name} is not an invariant decimal number"
        ))
    })?;
    if !number.is_finite() {
        return Err(invalid(format!("calculation input {name} is not finite")));
    }
    Ok(number)
}
fn evaluate(
    expression: &CalculationExpression,
    values: &HashMap<String, FieldValue>,
    empty_as_zero: bool,
) -> Result<f64> {
    let eval = |value: &CalculationExpression| evaluate(value, values, empty_as_zero);
    let result = match expression {
        CalculationExpression::Number { value } => *value,
        CalculationExpression::Field { name } => numeric(
            values
                .get(name)
                .ok_or_else(|| PdfError::NotFound(format!("calculation field {name}")))?,
            empty_as_zero,
            name,
        )?,
        CalculationExpression::Add { left, right } => eval(left)? + eval(right)?,
        CalculationExpression::Subtract { left, right } => eval(left)? - eval(right)?,
        CalculationExpression::Multiply { left, right } => eval(left)? * eval(right)?,
        CalculationExpression::Divide { left, right } => {
            let denominator = eval(right)?;
            if denominator == 0.0 {
                return Err(invalid("calculation division by zero"));
            }
            eval(left)? / denominator
        }
        CalculationExpression::Negate { value } => -eval(value)?,
        CalculationExpression::Round { value, digits } => {
            let scale = 10f64.powi(i32::from(*digits));
            let scaled = eval(value)? * scale;
            if !scaled.is_finite() {
                return Err(invalid("calculation rounding overflow"));
            }
            scaled.round() / scale
        }
        CalculationExpression::Sum { values } => {
            let mut sum = 0.0;
            let mut correction = 0.0;
            for value in values {
                let value = eval(value)? - correction;
                let next = sum + value;
                correction = (next - sum) - value;
                sum = next;
            }
            sum
        }
        CalculationExpression::Product { values } => {
            let mut product = 1.0;
            for value in values {
                product *= eval(value)?;
                if !product.is_finite() {
                    return Err(invalid("calculation product overflow"));
                }
            }
            product
        }
        CalculationExpression::Minimum { values } => {
            let mut minimum = f64::INFINITY;
            for value in values {
                minimum = minimum.min(eval(value)?);
            }
            minimum
        }
        CalculationExpression::Maximum { values } => {
            let mut maximum = f64::NEG_INFINITY;
            for value in values {
                maximum = maximum.max(eval(value)?);
            }
            maximum
        }
        CalculationExpression::Average { values } => {
            let mut average = 0.0;
            for (index, value) in values.iter().enumerate() {
                let value = eval(value)?;
                average =
                    average * (index as f64 / (index + 1) as f64) + value / (index + 1) as f64;
            }
            average
        }
    };
    if !result.is_finite() {
        return Err(invalid("calculation result is not finite"));
    }
    Ok(result)
}
fn set_derived_value(
    doc: &mut Document,
    fonts: &mut FontState,
    name: &str,
    value: &FieldValue,
    max_pages: usize,
) -> Result<EditOutcome> {
    let field = field_named(doc, name)?;
    let flags = forms::flags(&field);
    let original = doc.get_dictionary(field.id)?.get(b"Ff").ok().cloned();
    let mut writable_flags = flags & !1;
    if matches!(value, FieldValue::Empty)
        && forms::field_type(&field) == "Btn"
        && flags & (1 << 15) != 0
    {
        writable_flags &= !(1 << 14);
    }
    doc.get_dictionary_mut(field.id)?.set("Ff", writable_flags);
    let result = forms::set_value(doc, fonts, name, value, max_pages);
    if let Some(original) = original {
        doc.get_dictionary_mut(field.id)?.set("Ff", original);
    } else {
        doc.get_dictionary_mut(field.id)?.remove(b"Ff");
    }
    result
}
pub(crate) fn recalculate(
    doc: &mut Document,
    fonts: &mut FontState,
    max_pages: usize,
) -> Result<EditOutcome> {
    let rules = read_rules(doc)?;
    if rules.is_empty() {
        return Ok(EditOutcome::default());
    }
    native_only(doc)?;
    let order = calculation_order(doc, &rules)?;
    let mut values = forms::fields(doc)?
        .into_iter()
        .map(|field| Ok((field.name.clone(), forms::value(doc, &field)?)))
        .collect::<Result<HashMap<_, _>>>()?;
    let mut outcome = EditOutcome::default();
    for index in order {
        let rule = &rules[index];
        let number = evaluate(&rule.expression, &values, rule.empty_as_zero)?;
        let number = if number == 0.0 { 0.0 } else { number };
        let value = FieldValue::Text(format!("{:.*}", usize::from(rule.precision), number));
        let changed = set_derived_value(doc, fonts, &rule.field, &value, max_pages)?;
        outcome.warnings.extend(changed.warnings);
        if let Some(id) = changed.object_id {
            outcome
                .object_ids
                .push(format!("{}:{}", id.number, id.generation));
        }
        values.insert(rule.field.clone(), value);
    }
    outcome.warnings.sort();
    outcome.warnings.dedup();
    Ok(outcome)
}

pub fn inspect(
    doc: &Document,
    max_stream_bytes: usize,
    max_pages: usize,
) -> Result<FormWorkflowReport> {
    let native = forms::fields(doc)?;
    let info = forms::inspect(doc, max_pages)?;
    let all_widgets_on_pages = info
        .iter()
        .flat_map(|field| &field.widgets)
        .all(|widget| widget.page.is_some());
    let mut fields = vec![];
    for (field, info) in native.iter().zip(info) {
        let dict = doc.get_dictionary(field.id)?;
        let flags = forms::flags(field);
        let default_value = if let Ok(value) = field.inherited.get(b"DV") {
            let mut temporary = field.clone();
            temporary.inherited.set("V", value.clone());
            Some(forms::value(doc, &temporary)?)
        } else {
            None
        };
        fields.push(FieldProperties {
            field: info,
            tooltip: util::dict_text(doc, dict, b"TU"),
            mapping_name: util::dict_text(doc, dict, b"TM"),
            default_value,
            multiline: flags & (1 << 12) != 0,
            password: flags & (1 << 13) != 0,
            no_export: flags & 4 != 0,
            max_length: field
                .inherited
                .get(b"MaxLen")
                .ok()
                .and_then(|value| value.as_i64().ok())
                .and_then(|value| usize::try_from(value).ok()),
            alignment: match field
                .inherited
                .get(b"Q")
                .and_then(Object::as_i64)
                .unwrap_or(0)
            {
                1 => "center",
                2 => "right",
                _ => "left",
            }
            .into(),
            has_actions: dict.has(b"AA") || dict.has(b"A"),
        });
    }
    let calculations = read_rules(doc)?;
    let order = calculation_order(doc, &calculations)?
        .into_iter()
        .map(|index| calculations[index].field.clone())
        .collect();
    let mut xfa = XfaInfo::default();
    let packets = export_xfa_packets(doc, max_stream_bytes)?;
    let context = package_context(&packets, max_stream_bytes);
    let mut remaining = max_stream_bytes.min(MAX_XML).saturating_mul(2);
    for packet in &packets {
        xfa.present = true;
        let xml = standalone_array_packet(
            &packets,
            packet,
            context.as_ref(),
            max_stream_bytes.min(remaining),
        )
        .and_then(|bytes| {
            remaining = remaining.saturating_sub(bytes.len());
            parse_xml(&bytes, max_stream_bytes)
        });
        let xml_valid = xml.is_ok();
        let error = xml.as_ref().err().map(ToString::to_string);
        if let Ok(xml) = xml {
            let presentation = |mut index: usize| loop {
                if is_datasets(&xml, index) {
                    return false;
                }
                if matches!(xml.nodes[index].name.as_str(), "template" | "config") {
                    return true;
                }
                match xml.nodes[index].parent {
                    Some(parent) => index = parent,
                    None => return false,
                }
            };
            xfa.scripted |= xml
                .nodes
                .iter()
                .enumerate()
                .any(|(index, node)| node.name == "script" && presentation(index));
            xfa.dynamic |= xml.nodes.iter().enumerate().any(|(index, node)| {
                presentation(index)
                    && (node.attributes.iter().any(|(key, value)| {
                        local(key) == "layout" && !matches!(value.as_str(), "position" | "")
                    }) || (node.name == "occur"
                        && node.attributes.get("max").is_some_and(|value| value != "1"))
                        || (node.name == "dynamicRender" && node.text.trim() == "required"))
            });
            if let Some(index) = datasets_node(&xml)? {
                xfa.data.extend(data_values(&xml, index)?);
            }
        } else if !matches!(packet.name.as_str(), "preamble" | "postamble") {
            xfa.limitations.push(format!(
                "{}: {}",
                packet.name,
                error.as_deref().unwrap_or("invalid XML")
            ));
        }
        xfa.packets.push(XfaPacketInfo {
            name: packet.name.clone(),
            bytes: packet.bytes.len(),
            xml_valid,
            error,
        });
    }
    if xfa.present {
        xfa.can_keep_acroform =
            !native.is_empty() && native.iter().any(|field| !field.widgets.is_empty());
        xfa.can_flatten_appearances = xfa.can_keep_acroform
            && all_widgets_on_pages
            && native
                .iter()
                .flat_map(|field| &field.widgets)
                .all(|widget| normal_appearance(doc, *widget).is_ok());
        if !xfa.can_keep_acroform {
            xfa.limitations.push("No native AcroForm widget fallback exists. Export or update datasets; a complete XFA layout engine is required to materialize this form.".into());
        }
        if xfa.dynamic {
            xfa.limitations.push("Dynamic XFA layout is retained as XML. Native conversion preserves the existing PDF fallback and does not generate flowed or repeated pages.".into());
        }
        if xfa.scripted {
            xfa.limitations
                .push("XFA scripts are preserved as data and are not executed.".into());
        }
        if xfa.can_keep_acroform && !xfa.can_flatten_appearances {
            xfa.limitations.push("Some widgets lack a selected native normal appearance; flattening cannot safely represent them.".into());
        }
    }
    Ok(FormWorkflowReport {
        fields,
        calculations,
        calculation_order: order,
        xfa,
    })
}

pub fn apply(
    doc: &mut Document,
    command: &FormWorkflowCommand,
    max_stream_bytes: usize,
    max_pages: usize,
) -> Result<EditOutcome> {
    let mut candidate = doc.clone();
    let outcome = apply_with_fonts(
        &mut candidate,
        &mut FontState::default(),
        command,
        max_stream_bytes,
        max_pages,
    )?;
    *doc = candidate;
    Ok(outcome)
}
/// Mutates the existing PdfEditor batch candidate. The caller owns rollback of
/// both the object graph and font state; standalone callers use `apply` above.
pub(crate) fn apply_with_fonts(
    doc: &mut Document,
    fonts: &mut FontState,
    command: &FormWorkflowCommand,
    max_stream_bytes: usize,
    max_pages: usize,
) -> Result<EditOutcome> {
    let outcome = apply_inner(doc, fonts, command, max_stream_bytes, max_pages)?;
    pages::list(doc, max_pages)?;
    forms::inspect(doc, max_pages)?;
    calculation_order(doc, &read_rules(doc)?)?;
    Ok(outcome)
}

fn apply_inner(
    doc: &mut Document,
    fonts: &mut FontState,
    command: &FormWorkflowCommand,
    max_stream_bytes: usize,
    max_pages: usize,
) -> Result<EditOutcome> {
    match command {
        FormWorkflowCommand::PatchField { name, patch } => {
            patch_field(doc, fonts, name, patch, max_pages)
        }
        FormWorkflowCommand::RenameField { name, new_name } => rename_field(doc, name, new_name),
        FormWorkflowCommand::DeleteField { name } => delete_field(doc, name, max_pages),
        FormWorkflowCommand::AddSignatureField {
            page,
            name,
            rect,
            tooltip,
        } => add_signature_field(doc, *page, name, *rect, tooltip.as_deref(), max_pages),
        FormWorkflowCommand::AddRadioGroup {
            page,
            name,
            options,
            selected,
            tooltip,
        } => add_radio_group(
            doc,
            *page,
            name,
            options,
            selected.as_deref(),
            tooltip.as_deref(),
            max_pages,
        ),
        FormWorkflowCommand::SetCalculation { calculation } => {
            native_only(doc)?;
            let mut rules = read_rules(doc)?;
            rules.retain(|rule| rule.field != calculation.field);
            rules.push(calculation.clone());
            write_rules(doc, &rules)?;
            recalculate(doc, fonts, max_pages)
        }
        FormWorkflowCommand::RemoveCalculation { field } => {
            native_only(doc)?;
            let mut rules = read_rules(doc)?;
            let before = rules.len();
            rules.retain(|rule| rule.field != *field);
            if before == rules.len() {
                return Err(PdfError::NotFound(format!("calculation for {field}")));
            }
            write_rules(doc, &rules)?;
            Ok(EditOutcome::default())
        }
        FormWorkflowCommand::Recalculate => recalculate(doc, fonts, max_pages),
        FormWorkflowCommand::ImportValues {
            format,
            data,
            ignore_unknown,
        } => import_values(
            doc,
            fonts,
            *format,
            data,
            *ignore_unknown,
            max_stream_bytes,
            max_pages,
        ),
        FormWorkflowCommand::ResetValues { fields } => reset_values(doc, fonts, fields, max_pages),
        FormWorkflowCommand::ClearFieldValues { name } => {
            clear_field_values(doc, fonts, name, max_pages)
        }
        FormWorkflowCommand::ImportXfaDatasets {
            xml,
            synchronize_acroform,
        } => import_datasets(
            doc,
            fonts,
            xml,
            *synchronize_acroform,
            max_stream_bytes,
            max_pages,
        ),
        FormWorkflowCommand::ConvertXfa { mode } => {
            convert_xfa(doc, fonts, *mode, max_stream_bytes, max_pages)
        }
    }
}

fn patch_field(
    doc: &mut Document,
    fonts: &mut FontState,
    name: &str,
    patch: &FieldPropertiesPatch,
    max_pages: usize,
) -> Result<EditOutcome> {
    native_only(doc)?;
    let field = field_named(doc, name)?;
    let kind = forms::field_type(&field);
    let mut flags = forms::flags(&field);
    if kind == "Sig" && field.inherited.has(b"V") {
        return Err(PdfError::Conflict(
            "signed field properties cannot be rewritten".into(),
        ));
    }
    for value in [&patch.tooltip, &patch.mapping_name].into_iter().flatten() {
        util::validate_text(value)?;
    }
    if let Some(size) = patch.font_size {
        if !size.is_finite() || !(0.0..=1000.0).contains(&size) {
            return Err(invalid("form font size must be from 0 (auto) to 1000"));
        }
    }
    if let Some(color) = patch.color {
        util::validate_color(color)?;
    }
    if patch
        .max_length
        .is_some_and(|value| value == 0 || value > 1_000_000)
    {
        return Err(invalid("MaxLen must be from 1 to 1000000"));
    }
    if (patch.multiline.is_some() || patch.password.is_some() || patch.max_length.is_some())
        && kind != "Tx"
    {
        return Err(invalid("text constraints require a text field"));
    }
    for (value, bit) in [
        (patch.read_only, 1),
        (patch.required, 2),
        (patch.no_export, 4),
        (patch.multiline, 1 << 12),
        (patch.password, 1 << 13),
    ] {
        if let Some(value) = value {
            if value {
                flags |= bit;
            } else {
                flags &= !bit;
            }
        }
    }
    if kind == "Tx"
        && (flags | forms::flags(&field)) & (1 << 13) != 0
        && forms::has_password_values(doc, &field)?
    {
        return Err(PdfError::Conflict("clear the field's current/default values before changing password-field properties; password data must not be persisted".into()));
    }
    let alignment = patch
        .alignment
        .as_deref()
        .map(|value| match value {
            "left" => Ok(0i64),
            "center" => Ok(1),
            "right" => Ok(2),
            _ => Err(invalid("alignment must be left, center or right")),
        })
        .transpose()?;
    let options = patch
        .options
        .as_ref()
        .map(|options| -> Result<Object> {
            if kind != "Ch" || options.is_empty() || options.len() > 100_000 {
                return Err(invalid(
                    "choice options require a choice field and a nonempty bounded list",
                ));
            }
            let mut seen = HashSet::new();
            let mut values = vec![];
            for option in options {
                util::validate_text(&option.export)?;
                util::validate_text(&option.display)?;
                if !seen.insert(&option.export) {
                    return Err(invalid("choice export values must be unique"));
                }
                values.push(Object::Array(vec![
                    lopdf::text_string(&option.export),
                    lopdf::text_string(&option.display),
                ]));
            }
            Ok(Object::Array(values))
        })
        .transpose()?;
    let node = doc.get_dictionary_mut(field.id)?;
    node.set("Ff", flags);
    for key in &patch.clear {
        match key.as_str() {
            "tooltip" => {
                node.remove(b"TU");
            }
            "mapping_name" => {
                node.remove(b"TM");
            }
            "default_value" => {
                node.remove(b"DV");
            }
            "max_length" => {
                node.remove(b"MaxLen");
            }
            _ => return Err(invalid("unknown form property to clear")),
        }
    }
    if let Some(value) = &patch.tooltip {
        node.set("TU", lopdf::text_string(value));
    }
    if let Some(value) = &patch.mapping_name {
        node.set("TM", lopdf::text_string(value));
    }
    if let Some(value) = patch.max_length {
        node.set("MaxLen", value as i64);
    }
    if let Some(value) = alignment {
        node.set("Q", value);
    }
    if let Some(value) = options {
        node.set("Opt", value);
    }
    if patch.font_size.is_some() || patch.color.is_some() {
        let original = field
            .inherited
            .get(b"DA")
            .ok()
            .and_then(|value| value.as_str().ok())
            .unwrap_or(b"/Helv 12 Tf 0 g");
        let mut appearance = Content::decode(original)?;
        if let Some(size) = patch.font_size {
            let mut found = false;
            for operation in &mut appearance.operations {
                if operation.operator == "Tf" && operation.operands.len() == 2 {
                    operation.operands[1] = Object::Real(size);
                    found = true;
                }
            }
            if !found {
                appearance.operations.push(Operation::new(
                    "Tf",
                    vec![Object::Name(b"Helv".to_vec()), Object::Real(size)],
                ));
            }
        }
        if let Some(color) = patch.color {
            appearance
                .operations
                .retain(|operation| !matches!(operation.operator.as_str(), "g" | "rg" | "k"));
            appearance.operations.push(Operation::new(
                "rg",
                color.into_iter().map(Object::Real).collect(),
            ));
        }
        node.set(
            "DA",
            Object::String(appearance.encode()?, lopdf::StringFormat::Literal),
        );
    }
    if let Some(value) = &patch.default_value {
        let mut trial = doc.clone();
        let mut trial_fonts = fonts.clone();
        set_derived_value(&mut trial, &mut trial_fonts, name, value, max_pages)?;
        if let Some(value) = trial.get_dictionary(field.id)?.get(b"V").ok().cloned() {
            doc.get_dictionary_mut(field.id)?.set("DV", value);
        } else {
            doc.get_dictionary_mut(field.id)?.remove(b"DV");
        }
    }
    let regenerate = patch.font_size.is_some()
        || patch.color.is_some()
        || patch.alignment.is_some()
        || patch.multiline.is_some()
        || patch.password.is_some()
        || patch.options.is_some();
    let mut outcome = EditOutcome {
        object_id: Some(field.id.into()),
        ..Default::default()
    };
    if regenerate {
        let value = forms::value(doc, &field)?;
        outcome
            .warnings
            .extend(set_derived_value(doc, fonts, name, &value, max_pages)?.warnings);
    }
    if let Some(max) = patch.max_length {
        if let FieldValue::Text(text) = forms::value(doc, &field)? {
            if text.chars().count() > max {
                return Err(invalid(
                    "existing field value exceeds the requested maximum length",
                ));
            }
        }
    }
    Ok(outcome)
}
fn rename_expression(expression: &mut CalculationExpression, old: &str, new: &str) {
    match expression {
        CalculationExpression::Field { name } => {
            if name == old {
                *name = new.into();
            }
        }
        CalculationExpression::Number { .. } => {}
        CalculationExpression::Add { left, right }
        | CalculationExpression::Subtract { left, right }
        | CalculationExpression::Multiply { left, right }
        | CalculationExpression::Divide { left, right } => {
            rename_expression(left, old, new);
            rename_expression(right, old, new);
        }
        CalculationExpression::Negate { value } | CalculationExpression::Round { value, .. } => {
            rename_expression(value, old, new)
        }
        CalculationExpression::Sum { values }
        | CalculationExpression::Product { values }
        | CalculationExpression::Minimum { values }
        | CalculationExpression::Maximum { values }
        | CalculationExpression::Average { values } => {
            for value in values {
                rename_expression(value, old, new);
            }
        }
    }
}
fn rename_field(doc: &mut Document, name: &str, new_name: &str) -> Result<EditOutcome> {
    native_only(doc)?;
    util::validate_text(new_name)?;
    if new_name.trim().is_empty() || new_name.contains('.') {
        return Err(invalid(
            "the new partial field name must be nonempty and contain no periods",
        ));
    }
    let field = field_named(doc, name)?;
    let full = name.rsplit_once('.').map_or_else(
        || new_name.to_owned(),
        |(prefix, _)| format!("{prefix}.{new_name}"),
    );
    if forms::fields(doc)?
        .iter()
        .any(|value| value.id != field.id && value.name == full)
    {
        return Err(PdfError::Conflict("field name already exists".into()));
    }
    let mut rules = read_rules(doc)?;
    for rule in &mut rules {
        dependencies(&rule.expression)?;
        if rule.field == name {
            rule.field = full.clone();
        }
        rename_expression(&mut rule.expression, name, &full);
    }
    doc.get_dictionary_mut(field.id)?
        .set("T", lopdf::text_string(new_name));
    write_rules(doc, &rules)?;
    Ok(EditOutcome{object_id:Some(field.id.into()),warnings:vec!["Declarative calculation references were renamed. Existing document scripts are preserved and may refer to the previous field name.".into()],..Default::default()})
}
fn remove_field_ids(
    doc: &mut Document,
    removed: &HashSet<ObjectId>,
    max_pages: usize,
) -> Result<()> {
    for page in pages::list(doc, max_pages)? {
        let mut annotations = util::annotations(doc, page)?;
        annotations.retain(|value| !value.as_reference().is_ok_and(|id| removed.contains(&id)));
        doc.get_dictionary_mut(page)?
            .set("Annots", Object::Array(annotations));
    }
    fn retain(
        doc: &mut Document,
        id: ObjectId,
        removed: &mut HashSet<ObjectId>,
        seen: &mut HashSet<ObjectId>,
        depth: usize,
    ) -> Result<bool> {
        if depth > 128 || !seen.insert(id) {
            return Err(invalid("cyclic field hierarchy"));
        }
        if removed.contains(&id) {
            return Ok(false);
        }
        let node = doc.get_dictionary(id)?.clone();
        if let Ok(value) = node.get(b"Kids") {
            let mut kept = vec![];
            for child in util::resolve(doc, value)?.as_array()?.clone() {
                if retain(doc, child.as_reference()?, removed, seen, depth + 1)? {
                    kept.push(child);
                }
            }
            if kept.is_empty() {
                removed.insert(id);
                return Ok(false);
            }
            doc.get_dictionary_mut(id)?.set("Kids", Object::Array(kept));
        }
        Ok(true)
    }
    let mut form = acroform(doc)?;
    let mut removed = removed.clone();
    let roots = form
        .get(b"Fields")
        .ok()
        .map(|value| Ok::<_, PdfError>(util::resolve(doc, value)?.as_array()?.clone()))
        .transpose()?
        .unwrap_or_default();
    let mut kept = vec![];
    let mut seen = HashSet::new();
    for root in roots {
        if retain(doc, root.as_reference()?, &mut removed, &mut seen, 0)? {
            kept.push(root);
        }
    }
    form.set("Fields", Object::Array(kept));
    if let Ok(value) = form.get(b"CO") {
        let kept = util::resolve(doc, value)?
            .as_array()?
            .iter()
            .filter(|value| !value.as_reference().is_ok_and(|id| removed.contains(&id)))
            .cloned()
            .collect::<Vec<_>>();
        form.set("CO", Object::Array(kept));
    }
    put_form(doc, form)?;
    for id in removed {
        doc.objects.remove(&id);
    }
    Ok(())
}
fn delete_field(doc: &mut Document, name: &str, max_pages: usize) -> Result<EditOutcome> {
    native_only(doc)?;
    let field = field_named(doc, name)?;
    if forms::field_type(&field) == "Sig" && field.inherited.has(b"V") {
        return Err(PdfError::Conflict(
            "signed signature fields cannot be deleted".into(),
        ));
    }
    let mut rules = read_rules(doc)?;
    for rule in &rules {
        if rule.field != name && dependencies(&rule.expression)?.contains(name) {
            return Err(PdfError::Conflict(format!(
                "{} depends on this field; remove or change its calculation first",
                rule.field
            )));
        }
    }
    rules.retain(|rule| rule.field != name);
    write_rules(doc, &rules)?;
    let removed = field
        .widgets
        .iter()
        .copied()
        .chain([field.id])
        .collect::<HashSet<_>>();
    let bindings = field.widgets.iter().copied().map(|id| (id, None)).collect();
    accessibility::update_object_references(doc, &bindings, max_pages)?;
    remove_field_ids(doc, &removed, max_pages)?;
    Ok(EditOutcome::default())
}
fn add_signature_field(
    doc: &mut Document,
    page: usize,
    name: &str,
    rect: Rect,
    tooltip: Option<&str>,
    max_pages: usize,
) -> Result<EditOutcome> {
    native_only(doc)?;
    util::validate_text(name)?;
    util::validate_rect(rect)?;
    if name.trim().is_empty() || name.contains('.') {
        return Err(invalid(
            "signature field needs a nonempty partial name without periods",
        ));
    }
    if forms::fields(doc)?.iter().any(|field| field.name == name) {
        return Err(PdfError::Conflict("field name already exists".into()));
    }
    if let Some(tooltip) = tooltip {
        util::validate_text(tooltip)?;
    }
    let page = pages::at(doc, page, max_pages)?;
    let width = rect[2] - rect[0];
    let height = rect[3] - rect[1];
    let font=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
    let operations = vec![
        Operation::new("q", vec![]),
        Operation::new("rg", vec![0.96.into(), 0.97.into(), 1.0.into()]),
        Operation::new("re", vec![0.into(), 0.into(), width.into(), height.into()]),
        Operation::new("f", vec![]),
        Operation::new("RG", vec![0.35.into(), 0.4.into(), 0.55.into()]),
        Operation::new("w", vec![0.7.into()]),
        Operation::new(
            "re",
            vec![
                0.5.into(),
                0.5.into(),
                (width - 1.0).max(0.0).into(),
                (height - 1.0).max(0.0).into(),
            ],
        ),
        Operation::new("S", vec![]),
        Operation::new("rg", vec![0.15.into(), 0.2.into(), 0.3.into()]),
        Operation::new("BT", vec![]),
        Operation::new(
            "Tf",
            vec![
                Object::Name(b"F0".to_vec()),
                height.min(12.0).max(1.0).into(),
            ],
        ),
        Operation::new("Td", vec![4.into(), (height * 0.5 - 3.0).max(1.0).into()]),
        Operation::new("Tj", vec![Object::string_literal("Sign here")]),
        Operation::new("ET", vec![]),
        Operation::new("Q", vec![]),
    ];
    let appearance=doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","BBox"=>util::array(&[0.0,0.0,width,height]),"Resources"=>dictionary!{"Font"=>dictionary!{"F0"=>font}}},Content{operations}.encode()?));
    let mut node = dictionary! {"Type"=>"Annot","Subtype"=>"Widget","FT"=>"Sig","T"=>lopdf::text_string(name),"Rect"=>util::array(&rect),"P"=>page,"F"=>4,"AP"=>dictionary!{"N"=>appearance}};
    if let Some(tooltip) = tooltip {
        node.set("TU", lopdf::text_string(tooltip));
    }
    let id = doc.add_object(node);
    let mut annotations = util::annotations(doc, page)?;
    annotations.push(Object::Reference(id));
    doc.get_dictionary_mut(page)?
        .set("Annots", Object::Array(annotations));
    let mut form = acroform(doc)?;
    let mut fields = form
        .get(b"Fields")
        .ok()
        .map(|value| Ok::<_, PdfError>(util::resolve(doc, value)?.as_array()?.clone()))
        .transpose()?
        .unwrap_or_default();
    fields.push(Object::Reference(id));
    form.set("Fields", Object::Array(fields));
    let flags = form.get(b"SigFlags").and_then(Object::as_i64).unwrap_or(0);
    form.set("SigFlags", flags | 1);
    put_form(doc, form)?;
    Ok(EditOutcome {
        object_id: Some(id.into()),
        ..Default::default()
    })
}

fn add_radio_group(
    doc: &mut Document,
    page_index: usize,
    name: &str,
    options: &[RadioWidget],
    selected: Option<&str>,
    tooltip: Option<&str>,
    max_pages: usize,
) -> Result<EditOutcome> {
    native_only(doc)?;
    util::validate_text(name)?;
    if name.trim().is_empty() || name.contains('.') {
        return Err(invalid(
            "radio group needs a nonempty partial name without periods",
        ));
    }
    if forms::fields(doc)?
        .iter()
        .any(|field| field.name == name || field.name.starts_with(&format!("{name}.")))
    {
        return Err(PdfError::Conflict("field name already exists".into()));
    }
    if !(2..=256).contains(&options.len()) {
        return Err(invalid("a radio group requires between 2 and 256 options"));
    }
    let mut states = HashSet::new();
    for option in options {
        util::validate_text(&option.value)?;
        util::validate_rect(option.rect)?;
        if option.value.is_empty()
            || option.value == "Off"
            || option.value.len() > 127
            || option.value.chars().any(char::is_control)
        {
            return Err(invalid(
                "radio export states must be nonempty, at most 127 bytes, and cannot be Off",
            ));
        }
        if !states.insert(option.value.as_str()) {
            return Err(invalid("radio export states must be unique"));
        }
    }
    if selected.is_some_and(|value| !states.contains(value)) {
        return Err(invalid(
            "selected radio value is not one of the export states",
        ));
    }
    if let Some(tooltip) = tooltip {
        util::validate_text(tooltip)?;
    }
    let page = pages::at(doc, page_index, max_pages)?;
    let parent = doc.new_object_id();
    let mut widgets = Vec::with_capacity(options.len());
    for option in options {
        let width = option.rect[2] - option.rect[0];
        let height = option.rect[3] - option.rect[1];
        let mut appearances = Dictionary::new();
        for on in [false, true] {
            let radius = width.min(height) * 0.43;
            let cx = width * 0.5;
            let cy = height * 0.5;
            let mut operations = vec![
                Operation::new("q", vec![]),
                Operation::new("rg", vec![1.into(), 1.into(), 1.into()]),
                Operation::new("RG", vec![0.18.into(), 0.22.into(), 0.3.into()]),
                Operation::new("w", vec![(width.min(height) * 0.055).into()]),
            ];
            fn circle(operations: &mut Vec<Operation>, cx: f32, cy: f32, r: f32) {
                let k = r * 0.552_284_8;
                operations.push(Operation::new("m", vec![(cx + r).into(), cy.into()]));
                for points in [
                    [cx + r, cy + k, cx + k, cy + r, cx, cy + r],
                    [cx - k, cy + r, cx - r, cy + k, cx - r, cy],
                    [cx - r, cy - k, cx - k, cy - r, cx, cy - r],
                    [cx + k, cy - r, cx + r, cy - k, cx + r, cy],
                ] {
                    operations.push(Operation::new(
                        "c",
                        points.into_iter().map(Object::Real).collect(),
                    ));
                }
                operations.push(Operation::new("h", vec![]));
            }
            circle(&mut operations, cx, cy, radius);
            operations.push(Operation::new("B", vec![]));
            if on {
                operations.push(Operation::new(
                    "rg",
                    vec![0.12.into(), 0.28.into(), 0.55.into()],
                ));
                circle(&mut operations, cx, cy, radius * 0.5);
                operations.push(Operation::new("f", vec![]));
            }
            operations.push(Operation::new("Q", vec![]));
            let appearance=doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","FormType"=>1,"BBox"=>util::array(&[0.,0.,width,height]),"Resources"=>Dictionary::new()},Content{operations}.encode()?));
            appearances.set(if on { option.value.as_str() } else { "Off" }, appearance);
        }
        let state = if selected == Some(option.value.as_str()) {
            option.value.as_str()
        } else {
            "Off"
        };
        let widget=doc.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"Widget","Parent"=>parent,"P"=>page,"Rect"=>util::array(&option.rect),"F"=>4,"AS"=>Object::Name(state.as_bytes().to_vec()),"AP"=>dictionary!{"N"=>appearances},"BS"=>dictionary!{"W"=>0}});
        widgets.push(widget);
    }
    let mut node = dictionary! {"FT"=>"Btn","Ff"=>1i64<<15,"T"=>lopdf::text_string(name),"Kids"=>widgets.iter().copied().map(Object::Reference).collect::<Vec<_>>(),"V"=>Object::Name(selected.unwrap_or("Off").as_bytes().to_vec())};
    if let Some(selected) = selected {
        node.set("DV", Object::Name(selected.as_bytes().to_vec()));
    }
    if let Some(tooltip) = tooltip {
        node.set("TU", lopdf::text_string(tooltip));
    }
    doc.objects.insert(parent, Object::Dictionary(node));
    let mut annotations = util::annotations(doc, page)?;
    annotations.extend(widgets.iter().copied().map(Object::Reference));
    doc.get_dictionary_mut(page)?
        .set("Annots", Object::Array(annotations));
    let mut form = acroform(doc)?;
    let mut roots = form
        .get(b"Fields")
        .ok()
        .map(|value| Ok::<_, PdfError>(util::resolve(doc, value)?.as_array()?.clone()))
        .transpose()?
        .unwrap_or_default();
    roots.push(Object::Reference(parent));
    form.set("Fields", Object::Array(roots));
    put_form(doc, form)?;
    Ok(EditOutcome {
        object_id: Some(parent.into()),
        object_ids: widgets
            .iter()
            .map(|id| format!("{}:{}", id.0, id.1))
            .collect(),
        ..Default::default()
    })
}

fn normalize_som(name: &str) -> String {
    let mut output = String::new();
    let mut in_index = false;
    for ch in name.chars() {
        match ch {
            '[' => in_index = true,
            ']' => in_index = false,
            _ if !in_index => output.push(ch),
            _ => {}
        }
    }
    output
}
fn import_datasets(
    doc: &mut Document,
    fonts: &mut FontState,
    xml: &str,
    synchronize: bool,
    max_stream_bytes: usize,
    max_pages: usize,
) -> Result<EditOutcome> {
    let parsed = parse_xml(xml.as_bytes(), max_stream_bytes)?;
    if parsed.nodes[parsed.root].name != "datasets" {
        return Err(invalid("import requires one xfa:datasets root"));
    }
    datasets_namespace(&parsed, parsed.root)?;
    // An XML declaration belongs to the standalone document, never inside XDP.
    let payload = &xml.as_bytes()[parsed.nodes[parsed.root].start..parsed.nodes[parsed.root].end];
    let data = data_values(&parsed, parsed.root)?;
    let mut form = acroform(doc)?;
    let original = form
        .get(b"XFA")
        .map_err(|_| PdfError::NotFound("XFA resource".into()))?
        .clone();
    let mut outcome = EditOutcome::default();
    let replacement = match util::resolve(doc, &original)? {
        Object::Array(values) => {
            let mut values = values.clone();
            let mut matches = vec![];
            for (index, pair) in values.chunks_exact(2).enumerate() {
                if util::text(doc, &pair[0]).as_deref() == Some("datasets") {
                    matches.push(index * 2 + 1);
                }
            }
            if values.len() % 2 != 0 || matches.len() > 1 {
                return Err(invalid("invalid or ambiguous XFA datasets packet array"));
            }
            let stream = doc.add_object(Stream::new(Dictionary::new(), payload.to_vec()));
            if let Some(index) = matches.first() {
                values[*index] = Object::Reference(stream);
            } else {
                let index = values
                    .chunks_exact(2)
                    .position(|pair| util::text(doc, &pair[0]).as_deref() == Some("postamble"))
                    .map_or(values.len(), |index| index * 2);
                values.splice(
                    index..index,
                    [lopdf::text_string("datasets"), Object::Reference(stream)],
                );
            }
            Object::Array(values)
        }
        Object::Stream(stream) => {
            let bytes = stream.get_plain_content_with_limit(max_stream_bytes.min(MAX_XML))?;
            let original_xml = parse_xml(&bytes, max_stream_bytes)?;
            let root = &original_xml.nodes[original_xml.root];
            let mut output = vec![];
            if let Some(index) = datasets_node(&original_xml)? {
                let node = &original_xml.nodes[index];
                output.extend_from_slice(&bytes[..node.start]);
                output.extend_from_slice(payload);
                output.extend_from_slice(&bytes[node.end..]);
            } else if root.name == "xdp" {
                if root.empty {
                    output.extend_from_slice(&bytes[..root.open_end - 2]);
                    output.push(b'>');
                    output.extend_from_slice(payload);
                    output.extend_from_slice(format!("</{}>", root.qualified).as_bytes());
                    output.extend_from_slice(&bytes[root.end..]);
                } else {
                    output.extend_from_slice(&bytes[..root.end_start]);
                    output.extend_from_slice(payload);
                    output.extend_from_slice(&bytes[root.end_start..]);
                }
            } else {
                return Err(PdfError::Unsupported(
                    "the XFA stream is not an XDP package with an insertable datasets location"
                        .into(),
                ));
            }
            if output.len() > max_stream_bytes.min(MAX_XML) {
                return Err(PdfError::Limit("updated XDP bytes".into()));
            }
            parse_xml(&output, max_stream_bytes)?;
            Object::Reference(doc.add_object(Stream::new(Dictionary::new(), output)))
        }
        _ => return Err(invalid("invalid XFA resource")),
    };
    // Validate the cumulative packet budget before synchronizing or publishing.
    form.set("XFA", replacement.clone());
    put_form(doc, form.clone())?;
    export_xfa_packets(doc, max_stream_bytes)?;
    if synchronize {
        let fields = forms::fields(doc)?;
        let mut by_path = HashMap::<String, Vec<&XfaDataValue>>::new();
        let mut by_leaf = HashMap::<String, Vec<&XfaDataValue>>::new();
        for value in &data {
            let path = normalize_som(&value.path);
            by_path.entry(path.clone()).or_default().push(value);
            by_leaf
                .entry(path.rsplit('.').next().unwrap_or(&path).to_owned())
                .or_default()
                .push(value);
        }
        let mut field_leaves = HashMap::new();
        for field in &fields {
            let name = normalize_som(&field.name);
            *field_leaves
                .entry(name.rsplit('.').next().unwrap_or(&name).to_owned())
                .or_insert(0usize) += 1;
        }
        form.remove(b"XFA");
        put_form(doc, form.clone())?;
        let mut synchronized = 0;
        for field in fields {
            let name = normalize_som(&field.name);
            let leaf = name.rsplit('.').next().unwrap_or(&name);
            let values = by_path.get(&name).or_else(|| {
                (field_leaves.get(leaf) == Some(&1))
                    .then(|| by_leaf.get(leaf))
                    .flatten()
            });
            let Some(values) = values.filter(|values| values.len() == 1) else {
                continue;
            };
            let data = &values[0].value;
            let kind = forms::field_type(&field);
            let value = match kind.as_str() {
                "Tx" => FieldValue::Text(data.clone()),
                "Ch" => FieldValue::Choices(vec![data.clone()]),
                "Btn" if forms::flags(&field) & (1 << 15) != 0 => FieldValue::Name(data.clone()),
                "Btn" if forms::flags(&field) & (1 << 16) == 0 => {
                    FieldValue::Checked(match data.trim().to_ascii_lowercase().as_str() {
                        "1" | "true" | "yes" | "on" => true,
                        "0" | "false" | "no" | "off" | "" => false,
                        _ => {
                            return Err(invalid(format!(
                                "checkbox dataset {} has no unambiguous boolean value",
                                field.name
                            )))
                        }
                    })
                }
                _ => continue,
            };
            outcome
                .warnings
                .extend(set_derived_value(doc, fonts, &field.name, &value, max_pages)?.warnings);
            synchronized += 1;
        }
        form = acroform(doc)?;
        form.set("XFA", replacement);
        put_form(doc, form)?;
        outcome.warnings.push(format!("Updated XFA datasets and synchronized {synchronized} uniquely matched native fields. XFA scripts and dynamic layout were not executed."));
    } else {
        outcome.warnings.push("XFA datasets were updated. Existing native field values and page appearances were retained; an XFA-capable viewer may regenerate its presentation.".into());
    }
    Ok(outcome)
}

fn normal_appearance(doc: &Document, widget: ObjectId) -> Result<Object> {
    let node = doc.get_dictionary(widget)?;
    let appearances = util::dict(doc, node.get(b"AP")?)?;
    let normal = appearances.get(b"N")?;
    match util::resolve(doc, normal)? {
        Object::Stream(_) => Ok(normal.clone()),
        Object::Dictionary(states) => {
            let state = node
                .get(b"AS")
                .ok()
                .map(|value| util::resolve(doc, value).and_then(|value| Ok(value.as_name()?)))
                .transpose()?
                .ok_or_else(|| invalid("widget appearance state is absent"))?;
            let value = states.get(state)?;
            util::resolve(doc, value)?.as_stream()?;
            Ok(value.clone())
        }
        _ => Err(invalid(
            "widget normal appearance is not a stream or state dictionary",
        )),
    }
}
fn convert_xfa(
    doc: &mut Document,
    _fonts: &mut FontState,
    mode: XfaConversionMode,
    max_stream_bytes: usize,
    max_pages: usize,
) -> Result<EditOutcome> {
    let report = inspect(doc, max_stream_bytes, max_pages)?;
    if !report.xfa.present {
        return Err(PdfError::NotFound("XFA resource".into()));
    }
    if !report.xfa.can_keep_acroform {
        return Err(PdfError::Unsupported("XFA has no native AcroForm widget fallback; converting its template requires an XFA layout engine".into()));
    }
    let mut outcome = EditOutcome::default();
    match mode {
        XfaConversionMode::KeepAcroform => {
            let mut form = acroform(doc)?;
            form.remove(b"XFA");
            put_form(doc, form)?;
            outcome.warnings.push("Removed the XFA presentation and retained the existing native AcroForm fields and PDF pages. Flowed XFA layout, scripts and calculations were not executed.".into());
        }
        XfaConversionMode::FlattenAppearances => {
            if !report.xfa.can_flatten_appearances {
                return Err(PdfError::Unsupported("every field widget needs a selected native normal appearance before flattening".into()));
            }
            let fields = forms::fields(doc)?;
            if fields
                .iter()
                .any(|field| forms::field_type(field) == "Sig" && field.inherited.has(b"V"))
            {
                return Err(PdfError::Conflict(
                    "signed form widgets cannot be flattened".into(),
                ));
            }
            let widgets = fields
                .iter()
                .flat_map(|field| field.widgets.iter().copied())
                .collect::<HashSet<_>>();
            let mut removed = widgets.clone();
            removed.extend(fields.iter().map(|field| field.id));
            let mut references = HashMap::new();
            let mut seen_widgets = HashSet::new();
            for page in pages::list(doc, max_pages)? {
                let mut operations = vec![];
                let mut next = accessibility::next_mcid(doc, page, max_stream_bytes)?;
                for value in util::annotations(doc, page)? {
                    let Ok(widget) = value.as_reference() else {
                        continue;
                    };
                    if !widgets.contains(&widget) {
                        continue;
                    }
                    if !seen_widgets.insert(widget) {
                        return Err(invalid(
                            "a field widget is referenced more than once by page annotations",
                        ));
                    }
                    let node = doc.get_dictionary(widget)?.clone();
                    let flags = node.get(b"F").and_then(Object::as_i64).unwrap_or(0);
                    if flags & 3 != 0 {
                        references.insert(widget, None);
                        continue;
                    }
                    if flags & 32 != 0 {
                        return Err(PdfError::Unsupported("a print-only widget cannot be represented by one flattened screen appearance".into()));
                    }
                    let appearance = normal_appearance(doc, widget)?;
                    let mut stream = util::resolve(doc, &appearance)?.as_stream()?.clone();
                    stream.get_plain_content_with_limit(max_stream_bytes)?;
                    let rect = util::rect(doc, node.get(b"Rect")?)?;
                    let bbox = util::rect(doc, stream.dict.get(b"BBox")?)?;
                    let matrix = stream
                        .dict
                        .get(b"Matrix")
                        .ok()
                        .map(|value| {
                            let values = util::resolve(doc, value)?.as_array()?;
                            if values.len() != 6 {
                                return Err(invalid("appearance matrix needs six components"));
                            }
                            values.iter().map(util::number).collect::<Result<Vec<_>>>()
                        })
                        .transpose()?
                        .unwrap_or_else(|| vec![1., 0., 0., 1., 0., 0.]);
                    let corners = [
                        (bbox[0], bbox[1]),
                        (bbox[0], bbox[3]),
                        (bbox[2], bbox[1]),
                        (bbox[2], bbox[3]),
                    ];
                    let mut bounds = [
                        f32::INFINITY,
                        f32::INFINITY,
                        f32::NEG_INFINITY,
                        f32::NEG_INFINITY,
                    ];
                    for (x, y) in corners {
                        let x2 = matrix[0] * x + matrix[2] * y + matrix[4];
                        let y2 = matrix[1] * x + matrix[3] * y + matrix[5];
                        bounds[0] = bounds[0].min(x2);
                        bounds[1] = bounds[1].min(y2);
                        bounds[2] = bounds[2].max(x2);
                        bounds[3] = bounds[3].max(y2);
                    }
                    util::validate_rect(bounds)?;
                    let sx = (rect[2] - rect[0]) / (bounds[2] - bounds[0]);
                    let sy = (rect[3] - rect[1]) / (bounds[3] - bounds[1]);
                    let tx = rect[0] - bounds[0] * sx;
                    let ty = rect[1] - bounds[1] * sy;
                    if [sx, sy, tx, ty].iter().any(|v| !v.is_finite()) {
                        return Err(invalid("invalid appearance placement"));
                    }
                    stream.dict.set("Type", "XObject");
                    stream.dict.set("Subtype", "Form");
                    // A normal appearance can already own tagged marked
                    // content. Retain that indirect identity so its MCR/ParentTree
                    // bindings still describe the Form that is actually painted.
                    let appearance = match appearance {
                        Object::Reference(id) => {
                            doc.objects.insert(id, Object::Stream(stream));
                            id
                        }
                        _ => {
                            if stream.dict.has(b"StructParents") || stream.dict.has(b"StructParent")
                            {
                                return Err(invalid("a tagged appearance stream requires an indirect object identity"));
                            }
                            doc.add_object(stream)
                        }
                    };
                    let resource =
                        util::add_resource(doc, page, b"XObject", "FlattenedField", appearance)?;
                    let optional = node.get(b"OC").ok().cloned();
                    if let Some(value) = optional.as_ref() {
                        let membership = match value {
                            Object::Reference(id) => *id,
                            value => doc.add_object(value.clone()),
                        };
                        let name =
                            util::add_resource(doc, page, b"Properties", "FieldLayer", membership)?;
                        operations.push(Operation::new(
                            "BDC",
                            vec![Object::Name(b"OC".to_vec()), Object::Name(name)],
                        ));
                    }
                    let tagged = node.has(b"StructParent");
                    if tagged {
                        if next >= 100_000 {
                            return Err(PdfError::Limit("flattened field MCIDs".into()));
                        }
                        operations.push(Operation::new(
                            "BDC",
                            vec![
                                Object::Name(b"Form".to_vec()),
                                Object::Dictionary(dictionary! {"MCID"=>next as i64}),
                            ],
                        ));
                        references.insert(widget, Some((page, next)));
                        next += 1;
                    }
                    operations.extend([
                        Operation::new("q", vec![]),
                        Operation::new(
                            "cm",
                            vec![
                                sx.into(),
                                0.into(),
                                0.into(),
                                sy.into(),
                                tx.into(),
                                ty.into(),
                            ],
                        ),
                        Operation::new("Do", vec![Object::Name(resource)]),
                        Operation::new("Q", vec![]),
                    ]);
                    if tagged {
                        operations.push(Operation::new("EMC", vec![]));
                    }
                    if optional.is_some() {
                        operations.push(Operation::new("EMC", vec![]));
                    }
                }
                if !operations.is_empty() {
                    let bytes = Content { operations }.encode()?;
                    if bytes.len() > max_stream_bytes {
                        return Err(PdfError::Limit("flattened field stream bytes".into()));
                    }
                    content::append_isolated(doc, page, bytes)?;
                    content::decode(doc, page, max_stream_bytes)?;
                }
            }
            if seen_widgets != widgets {
                return Err(PdfError::Unsupported(
                    "every flattened widget must be associated with exactly one retained page"
                        .into(),
                ));
            }
            accessibility::update_object_references(doc, &references, max_pages)?;
            remove_field_ids(doc, &removed, max_pages)?;
            let mut form = acroform(doc)?;
            for key in [
                b"XFA".as_slice(),
                RULES_KEY,
                b"CO",
                b"NeedAppearances",
                b"SigFlags",
            ] {
                form.remove(key);
            }
            put_form(doc, form)?;
            outcome.warnings.push("Flattened the selected native widget appearances into PDF page content and removed interactive/XFA fields. XFA layout and scripts were not executed.".into());
        }
    }
    util::ensure_version(doc, "1.7");
    Ok(outcome)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormDataFormat {
    Fdf,
    Xfdf,
}

#[derive(Clone)]
enum DataValue {
    Empty,
    Scalar(String),
    Multiple(Vec<String>),
}
struct DataEntry {
    name: String,
    value: DataValue,
    button: bool,
}
#[derive(Default)]
struct DataTree {
    value: Option<(DataValue, bool)>,
    children: BTreeMap<String, DataTree>,
}

fn selected_fields(doc: &Document, names: &[String]) -> Result<Vec<forms::Field>> {
    if names.len() > MAX_XML_NODES {
        return Err(PdfError::Limit("form data field selection".into()));
    }
    let fields = forms::fields(doc)?;
    let mut unique = HashSet::new();
    for field in &fields {
        if !unique.insert(field.name.as_str()) {
            return Err(PdfError::Conflict(
                "duplicate names prevent deterministic form-data exchange".into(),
            ));
        }
    }
    let selected = |field: &str, name: &str| {
        field == name
            || field
                .strip_prefix(name)
                .is_some_and(|rest| rest.starts_with('.'))
    };
    for name in names {
        util::validate_text(name)?;
        if name.is_empty() || !fields.iter().any(|field| selected(&field.name, name)) {
            return Err(PdfError::NotFound(format!("field or field subtree {name}")));
        }
    }
    Ok(fields
        .into_iter()
        .filter(|field| names.is_empty() || names.iter().any(|name| selected(&field.name, name)))
        .collect())
}
fn native_data(doc: &Document, field: &forms::Field) -> Result<DataValue> {
    if forms::field_type(field) == "Btn" {
        let value = field
            .inherited
            .get(b"V")
            .ok()
            .map(|value| util::resolve(doc, value))
            .transpose()?;
        return match value {
            Some(Object::Name(value)) => Ok(DataValue::Scalar(
                String::from_utf8(value.clone()).map_err(|_| {
                    PdfError::Unsupported(
                        "binary button export names require a byte-oriented form-data consumer"
                            .into(),
                    )
                })?,
            )),
            Some(Object::Null) | None => Ok(DataValue::Scalar("Off".into())),
            _ => Err(invalid(
                "button values must be native appearance-state names",
            )),
        };
    }
    match forms::value(doc, field)? {
        FieldValue::Empty => Ok(DataValue::Empty),
        FieldValue::Text(value) | FieldValue::Name(value) => Ok(DataValue::Scalar(value)),
        FieldValue::Choices(values) => Ok(DataValue::Multiple(values)),
        FieldValue::Checked(_) => Err(invalid("unexpected nonbutton boolean form value")),
    }
}
fn data_tree(entries: Vec<DataEntry>) -> Result<DataTree> {
    let mut root = DataTree::default();
    let mut nodes = 0usize;
    for entry in entries {
        let mut current = &mut root;
        let parts = entry.name.split('.').collect::<Vec<_>>();
        if parts.len() > 128 || parts.iter().any(|part| part.is_empty()) {
            return Err(invalid("form-data field name has an invalid hierarchy"));
        }
        for part in parts {
            if !current.children.contains_key(part) {
                nodes += 1;
            }
            if nodes > MAX_XML_NODES {
                return Err(PdfError::Limit("form-data hierarchy nodes".into()));
            }
            current = current.children.entry(part.to_owned()).or_default();
        }
        if current.value.replace((entry.value, entry.button)).is_some() {
            return Err(invalid("duplicate exported form field"));
        }
    }
    Ok(root)
}
fn fdf_tree(tree: DataTree) -> Vec<Object> {
    tree.children
        .into_iter()
        .map(|(name, node)| {
            let mut field = dictionary! {"T"=>lopdf::text_string(&name)};
            if let Some((value, button)) = node.value.clone() {
                field.set(
                    "V",
                    match value {
                        DataValue::Empty => Object::Null,
                        DataValue::Scalar(value) if button => Object::Name(value.into_bytes()),
                        DataValue::Scalar(value) => lopdf::text_string(&value),
                        DataValue::Multiple(values) => Object::Array(
                            values
                                .iter()
                                .map(|value| lopdf::text_string(value))
                                .collect(),
                        ),
                    },
                );
            }
            if !node.children.is_empty() {
                field.set("Kids", Object::Array(fdf_tree(node)));
            }
            Object::Dictionary(field)
        })
        .collect()
}
struct DataWriter {
    bytes: Vec<u8>,
    limit: usize,
    exceeded: bool,
}
impl std::io::Write for DataWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
            self.exceeded = true;
            return Err(std::io::Error::other("form-data export byte limit"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Export current native field values. Empty selection means all exportable
/// fields; selecting a parent includes its descendants. NoExport, password,
/// signature and pushbutton fields are excluded. No actions are serialized.
pub fn export_form_data(
    doc: &Document,
    format: FormDataFormat,
    names: &[String],
    max_bytes: usize,
    max_pages: usize,
) -> Result<Vec<u8>> {
    pages::list(doc, max_pages)?;
    let mut entries = vec![];
    let mut payload = 0usize;
    for field in selected_fields(doc, names)? {
        let kind = forms::field_type(&field);
        let flags = forms::flags(&field);
        if flags & 4 != 0
            || kind == "Sig"
            || (kind == "Tx" && flags & (1 << 13) != 0)
            || (kind == "Btn" && flags & (1 << 16) != 0)
        {
            continue;
        }
        if !matches!(kind.as_str(), "Tx" | "Ch" | "Btn") {
            continue;
        }
        let value = native_data(doc, &field)?;
        payload = payload
            .saturating_add(field.name.len())
            .saturating_add(match &value {
                DataValue::Empty => 0,
                DataValue::Scalar(value) => value.len(),
                DataValue::Multiple(values) => values.iter().map(String::len).sum(),
            });
        if payload > max_bytes.min(MAX_XML) {
            return Err(PdfError::Limit("form-data export payload".into()));
        }
        entries.push(DataEntry {
            name: field.name,
            value,
            button: kind == "Btn",
        });
    }
    let tree = data_tree(entries)?;
    let mut output = DataWriter {
        bytes: vec![],
        limit: max_bytes.min(MAX_XML),
        exceeded: false,
    };
    match format {
        FormDataFormat::Fdf => {
            let mut fdf = Document::with_version("1.2");
            fdf.reference_table =
                lopdf::xref::Xref::new(0, lopdf::xref::XrefType::CrossReferenceTable);
            let root = fdf.add_object(
                dictionary! {"FDF"=>dictionary!{"Fields"=>Object::Array(fdf_tree(tree))}},
            );
            fdf.trailer.set("Root", root);
            if let Err(error) = fdf.save_to(&mut output) {
                return Err(if output.exceeded {
                    PdfError::Limit("FDF export bytes".into())
                } else {
                    error.into()
                });
            }
            output.bytes[..5].copy_from_slice(b"%FDF-");
        }
        FormDataFormat::Xfdf => {
            use std::io::Write;
            fn write_tree(tree: DataTree, output: &mut DataWriter) -> std::io::Result<()> {
                for (name, node) in tree.children {
                    write!(
                        output,
                        "<field name=\"{}\">",
                        quick_xml::escape::escape(&name)
                    )?;
                    if let Some((value, _)) = node.value.clone() {
                        let values = match value {
                            DataValue::Empty => vec![String::new()],
                            DataValue::Scalar(value) => vec![value],
                            DataValue::Multiple(values) if values.is_empty() => vec![String::new()],
                            DataValue::Multiple(values) => values,
                        };
                        for value in values {
                            write!(
                                output,
                                "<value>{}</value>",
                                quick_xml::escape::escape(&value)
                            )?;
                        }
                    }
                    write_tree(node, output)?;
                    output.write_all(b"</field>")?;
                }
                Ok(())
            }
            let written = (|| -> std::io::Result<()> {
                output.write_all(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><xfdf xmlns=\"http://ns.adobe.com/xfdf/\" xml:space=\"preserve\"><fields>")?;
                write_tree(tree, &mut output)?;
                output.write_all(b"</fields></xfdf>")
            })();
            if let Err(error) = written {
                return Err(if output.exceeded {
                    PdfError::Limit("XFDF export bytes".into())
                } else {
                    error.into()
                });
            }
            parse_xml(&output.bytes, max_bytes)?;
        }
    }
    Ok(output.bytes)
}

fn xfdf_name(xml: &XmlDocument, index: usize, name: &str) -> bool {
    let node = &xml.nodes[index];
    let prefix = node
        .qualified
        .split_once(':')
        .map_or("", |(prefix, _)| prefix);
    node.name == name && namespace(xml, index, prefix) == Some("http://ns.adobe.com/xfdf/")
}
fn parse_xfdf(bytes: &[u8], limit: usize) -> Result<Vec<DataEntry>> {
    let xml = parse_xml(bytes, limit)?;
    if !xfdf_name(&xml, xml.root, "xfdf") {
        return Err(invalid("form data requires an XFDF root and namespace"));
    }
    let fields = xml.nodes[xml.root]
        .children
        .iter()
        .copied()
        .filter(|index| xfdf_name(&xml, *index, "fields"))
        .collect::<Vec<_>>();
    if fields.len() != 1 {
        return Err(invalid("XFDF requires exactly one fields container"));
    }
    let mut pending = xml.nodes[fields[0]]
        .children
        .iter()
        .rev()
        .map(|index| (*index, String::new()))
        .collect::<Vec<_>>();
    let mut entries = vec![];
    let mut names = HashSet::new();
    while let Some((index, parent)) = pending.pop() {
        if !xfdf_name(&xml, index, "field") {
            return Err(invalid("XFDF fields may only contain field elements"));
        }
        let node = &xml.nodes[index];
        let partial = node
            .attributes
            .get("name")
            .filter(|name| !name.is_empty())
            .ok_or_else(|| invalid("XFDF field name is missing"))?;
        let name = if parent.is_empty() {
            partial.clone()
        } else {
            format!("{parent}.{partial}")
        };
        if name.len() > 16_384 {
            return Err(PdfError::Limit("XFDF qualified field name".into()));
        }
        util::validate_text(&name)?;
        let mut values = vec![];
        for child in &node.children {
            if xfdf_name(&xml, *child, "field") {
                pending.push((*child, name.clone()));
            } else if xfdf_name(&xml, *child, "value") {
                if !xml.nodes[*child].children.is_empty() {
                    return Err(invalid("XFDF value must contain plain text, not markup"));
                }
                util::validate_text(&xml.nodes[*child].text)?;
                values.push(xml.nodes[*child].text.clone());
            } else {
                return Err(PdfError::Unsupported("this form-data importer accepts plain values and nested fields; rich-text/appearance imports require a separate workflow".into()));
            }
        }
        if !values.is_empty() {
            if !names.insert(name.clone()) {
                return Err(invalid("duplicate XFDF field value"));
            }
            entries.push(DataEntry {
                name,
                value: if values.len() == 1 {
                    DataValue::Scalar(values.pop().unwrap())
                } else {
                    DataValue::Multiple(values)
                },
                button: false,
            });
        }
    }
    Ok(entries)
}
fn parse_fdf(bytes: &[u8], limit: usize) -> Result<Vec<DataEntry>> {
    if bytes.len() > limit.min(MAX_XML) {
        return Err(PdfError::Limit("FDF import bytes".into()));
    }
    if !bytes.starts_with(b"%FDF-") {
        return Err(invalid("FDF data must start with an FDF header"));
    }
    // FDF uses PDF object syntax. Equal-length header substitution preserves all
    // cross-reference offsets; lenient parsing also supports legal xref-less FDF.
    let mut normalized = bytes.to_vec();
    normalized[..5].copy_from_slice(b"%PDF-");
    let fdf = Document::load_mem_with_options(
        &normalized,
        lopdf::LoadOptions {
            max_decompressed_size: Some(limit.min(MAX_XML)),
            ..Default::default()
        },
    )?;
    if fdf.objects.len() > MAX_XML_NODES {
        return Err(PdfError::Limit("FDF object count".into()));
    }
    if fdf.trailer.has(b"Encrypt") || fdf.encryption_state.is_some() {
        return Err(PdfError::Unsupported(
            "encrypted FDF data requires explicit decryption before import".into(),
        ));
    }
    let catalog = fdf.catalog()?;
    let data = util::dict(&fdf, catalog.get(b"FDF")?)?;
    let roots = util::resolve(&fdf, data.get(b"Fields")?)?.as_array()?;
    let mut pending = roots
        .iter()
        .map(|value| (value, String::new(), 0usize))
        .collect::<Vec<_>>();
    let mut visited = HashSet::new();
    let mut names = HashSet::new();
    let mut entries = vec![];
    let mut count = 0usize;
    let mut decoded = 0usize;
    while let Some((value, parent, depth)) = pending.pop() {
        count += 1;
        if count > MAX_XML_NODES || depth >= 128 {
            return Err(PdfError::Limit("FDF field hierarchy".into()));
        }
        if let Object::Reference(id) = value {
            if !visited.insert(*id) {
                return Err(invalid("cyclic or shared FDF field node"));
            }
        }
        let node = util::dict(&fdf, value)?;
        let partial = util::dict_text(&fdf, node, b"T")
            .filter(|name| !name.is_empty())
            .ok_or_else(|| invalid("FDF partial field name is missing"))?;
        let name = if parent.is_empty() {
            partial
        } else {
            format!("{parent}.{partial}")
        };
        if name.len() > 16_384 {
            return Err(PdfError::Limit("FDF qualified field name".into()));
        }
        util::validate_text(&name)?;
        if let Ok(value) = node.get(b"V") {
            let value=match util::resolve(&fdf,value)? {
                Object::Null=>DataValue::Empty,
                Object::String(..)=>DataValue::Scalar(util::text(&fdf,value).ok_or_else(||invalid("invalid FDF text value"))?),
                Object::Name(value)=>DataValue::Scalar(String::from_utf8(value.clone()).map_err(|_|invalid("binary FDF export state is not UTF-8"))?),
                Object::Array(values)=>DataValue::Multiple(values.iter().map(|value|util::text(&fdf,value).ok_or_else(||invalid("FDF choice values must be strings"))).collect::<Result<_>>()?),
                _=>return Err(PdfError::Unsupported("FDF value must be a string, name, array of strings, or null; actions and file specifications are not imported".into())),
            };
            if !names.insert(name.clone()) {
                return Err(invalid("duplicate FDF field value"));
            }
            decoded = decoded
                .saturating_add(name.len())
                .saturating_add(match &value {
                    DataValue::Empty => 0,
                    DataValue::Scalar(value) => value.len(),
                    DataValue::Multiple(values) => values.iter().map(String::len).sum(),
                });
            if decoded > limit.min(MAX_XML) {
                return Err(PdfError::Limit("FDF decoded field values".into()));
            }
            entries.push(DataEntry {
                name: name.clone(),
                value,
                button: false,
            });
        }
        if let Ok(kids) = node.get(b"Kids") {
            for child in util::resolve(&fdf, kids)?.as_array()? {
                pending.push((child, name.clone(), depth + 1));
            }
        }
    }
    Ok(entries)
}
fn imported_value(field: &forms::Field, value: DataValue) -> Result<FieldValue> {
    match forms::field_type(field).as_str() {
        "Tx" => match value {
            DataValue::Empty => Ok(FieldValue::Empty),
            DataValue::Scalar(value) => Ok(FieldValue::Text(value)),
            _ => Err(invalid("text field cannot receive several imported values")),
        },
        "Ch" => match value {
            DataValue::Empty => Ok(FieldValue::Empty),
            DataValue::Scalar(value) if value.is_empty() => Ok(FieldValue::Empty),
            DataValue::Scalar(value) => Ok(FieldValue::Choices(vec![value])),
            DataValue::Multiple(values) => Ok(FieldValue::Choices(values)),
        },
        "Btn" if forms::flags(field) & (1 << 16) == 0 => match value {
            DataValue::Empty => Ok(FieldValue::Empty),
            DataValue::Scalar(value) => Ok(FieldValue::Name(if value.is_empty() {
                "Off".into()
            } else {
                value
            })),
            _ => Err(invalid("button field requires exactly one export state")),
        },
        _ => Err(PdfError::Unsupported(
            "form-data import does not change signature or action-button values".into(),
        )),
    }
}

/// Determine whether an import's explicit empty/off values require removing
/// prior bytes from the checkpoint. Invalid input is classified conservatively;
/// the editing transaction itself validates it and rejects it without committing.
/// Nonempty bulk imports remain eligible for changed-object serialization.
pub(crate) fn import_clears_values(format: FormDataFormat, data: &[u8], max_bytes: usize) -> bool {
    let entries = match format {
        FormDataFormat::Fdf => parse_fdf(data, max_bytes),
        FormDataFormat::Xfdf => parse_xfdf(data, max_bytes),
    };
    entries.map_or(true, |entries| {
        entries.iter().any(|entry| match &entry.value {
            DataValue::Empty => true,
            DataValue::Scalar(value) => value.is_empty() || value == "Off",
            DataValue::Multiple(values) => values.is_empty() || values.iter().any(String::is_empty),
        })
    })
}
fn append_outcome(outcome: &mut EditOutcome, next: EditOutcome) {
    outcome.warnings.extend(next.warnings);
    outcome.object_ids.extend(next.object_ids);
    if let Some(id) = next.object_id {
        outcome
            .object_ids
            .push(format!("{}:{}", id.number, id.generation));
    }
}
fn same_imported_value(doc: &Document, field: &forms::Field, next: &FieldValue) -> Result<bool> {
    if forms::field_type(field) == "Tx"
        && forms::flags(field) & (1 << 13) != 0
        && forms::has_password_values(doc, field)?
    {
        return Ok(false);
    }
    let current = native_data(doc, field)?;
    let values = |value: DataValue| match value {
        DataValue::Empty => vec![],
        DataValue::Scalar(value) if value.is_empty() => vec![],
        DataValue::Scalar(value) => vec![value],
        DataValue::Multiple(values) => values,
    };
    let next = match next {
        FieldValue::Empty if forms::field_type(field) == "Btn" => DataValue::Scalar("Off".into()),
        FieldValue::Empty => DataValue::Empty,
        FieldValue::Text(value) | FieldValue::Name(value) => DataValue::Scalar(value.clone()),
        FieldValue::Choices(values) => DataValue::Multiple(values.clone()),
        FieldValue::Checked(_) => return Ok(false),
    };
    Ok(values(current) == values(next))
}
fn import_values(
    doc: &mut Document,
    fonts: &mut FontState,
    format: FormDataFormat,
    data: &[u8],
    ignore_unknown: bool,
    max_bytes: usize,
    max_pages: usize,
) -> Result<EditOutcome> {
    native_only(doc)?;
    let entries = match format {
        FormDataFormat::Fdf => parse_fdf(data, max_bytes)?,
        FormDataFormat::Xfdf => parse_xfdf(data, max_bytes)?,
    };
    let fields = selected_fields(doc, &[])?
        .into_iter()
        .map(|field| (field.name.clone(), field))
        .collect::<HashMap<_, _>>();
    let targets = read_rules(doc)?
        .into_iter()
        .map(|rule| rule.field)
        .collect::<HashSet<_>>();
    let mut outcome = EditOutcome::default();
    let mut unknown = 0usize;
    let mut derived = 0usize;
    for entry in entries {
        let Some(field) = fields.get(&entry.name) else {
            if ignore_unknown {
                unknown += 1;
                continue;
            }
            return Err(PdfError::NotFound(format!("imported field {}", entry.name)));
        };
        if targets.contains(&entry.name) {
            derived += 1;
            continue;
        }
        let next = imported_value(field, entry.value)?;
        if forms::flags(field) & 1 != 0 {
            if !same_imported_value(doc, field, &next)? {
                return Err(PdfError::Unsupported(format!(
                    "imported field {} is read-only",
                    entry.name
                )));
            }
            continue;
        }
        append_outcome(
            &mut outcome,
            forms::set_value(doc, fonts, &entry.name, &next, max_pages)?,
        );
    }
    append_outcome(&mut outcome, recalculate(doc, fonts, max_pages)?);
    if unknown > 0 {
        outcome.warnings.push(format!(
            "Ignored {unknown} imported field names that do not exist in this document."
        ));
    }
    if derived > 0 {
        outcome.warnings.push(format!(
            "Recalculated {derived} imported derived fields from their saved declarative rules."
        ));
    }
    outcome.warnings.push("Imported native field values only. External actions, scripts, annotations, appearance overrides and document links were not imported.".into());
    Ok(outcome)
}

fn clear_field_keys(doc: &mut Document, field: &forms::Field) -> Result<()> {
    let form = acroform(doc)?;
    let roots = util::resolve(doc, form.get(b"Fields")?)?.as_array()?;
    let mut pending = roots
        .iter()
        .map(|value| Ok((value.as_reference()?, None, 0usize)))
        .collect::<Result<Vec<_>>>()?;
    let mut parents = HashMap::new();
    let mut found = false;
    while let Some((id, parent, depth)) = pending.pop() {
        if depth >= 128 || parents.len() >= MAX_XML_NODES {
            return Err(PdfError::Limit("field-clear hierarchy".into()));
        }
        if parents.insert(id, parent).is_some() {
            return Err(invalid("cyclic or repeated field-clear node"));
        }
        if id == field.id {
            found = true;
            break;
        }
        if let Ok(kids) = doc.get_dictionary(id)?.get(b"Kids") {
            for child in util::resolve(doc, kids)?.as_array()? {
                pending.push((child.as_reference()?, Some(id), depth + 1));
            }
        }
    }
    if !found {
        return Err(PdfError::NotFound("field-clear target".into()));
    }
    let mut path = vec![field.id];
    let mut current = field.id;
    while let Some(parent) = parents[&current] {
        path.push(parent);
        current = parent;
    }
    path.reverse();
    // Localize shared inherited defaults/values to unaffected siblings before
    // clearing the target path. Other fields keep exactly their effective data.
    for key in [b"V".as_slice(), b"DV"] {
        let mut inherited = None;
        for (index, id) in path.iter().enumerate() {
            if let Ok(value) = doc.get_dictionary(*id)?.get(key) {
                inherited = Some(value.clone());
            }
            let children = doc
                .get_dictionary(*id)?
                .get(b"Kids")
                .ok()
                .map(|value| Ok::<_, PdfError>(util::resolve(doc, value)?.as_array()?.clone()))
                .transpose()?
                .unwrap_or_default();
            doc.get_dictionary_mut(*id)?.remove(key);
            if let Some(next) = path.get(index + 1) {
                if let Some(value) = inherited.as_ref() {
                    for child in children {
                        let child = child.as_reference()?;
                        if child != *next && !doc.get_dictionary(child)?.has(key) {
                            doc.get_dictionary_mut(child)?
                                .set(key.to_vec(), value.clone());
                        }
                    }
                }
            }
        }
    }
    for key in [b"RV".as_slice(), b"I"] {
        doc.get_dictionary_mut(field.id)?.remove(key);
    }
    Ok(())
}
fn clear_field_values(
    doc: &mut Document,
    fonts: &mut FontState,
    name: &str,
    max_pages: usize,
) -> Result<EditOutcome> {
    native_only(doc)?;
    let field = field_named(doc, name)?;
    if forms::field_type(&field) == "Sig" {
        return Err(PdfError::Unsupported(
            "signature fields are managed through the signature workflow".into(),
        ));
    }
    if read_rules(doc)?.iter().any(|rule| rule.field == name) {
        return Err(PdfError::Conflict(
            "remove this field's calculation before clearing its stored values".into(),
        ));
    }
    clear_field_keys(doc, &field)?;
    let mut outcome = set_derived_value(doc, fonts, name, &FieldValue::Empty, max_pages)?;
    for key in [b"V".as_slice(), b"DV", b"RV", b"I"] {
        doc.get_dictionary_mut(field.id)?.remove(key);
    }
    append_outcome(&mut outcome, recalculate(doc, fonts, max_pages)?);
    Ok(outcome)
}
fn reset_values(
    doc: &mut Document,
    fonts: &mut FontState,
    names: &[String],
    max_pages: usize,
) -> Result<EditOutcome> {
    native_only(doc)?;
    let fields = selected_fields(doc, names)?;
    let targets = read_rules(doc)?
        .into_iter()
        .map(|rule| rule.field)
        .collect::<HashSet<_>>();
    let mut outcome = EditOutcome::default();
    for field in fields {
        let kind = forms::field_type(&field);
        let flags = forms::flags(&field);
        if kind == "Sig" {
            if field.inherited.has(b"V") {
                return Err(PdfError::Conflict(
                    "signed signature fields cannot be reset".into(),
                ));
            }
            continue;
        }
        if kind == "Btn" && flags & (1 << 16) != 0 {
            continue;
        }
        if targets.contains(&field.name) {
            continue;
        }
        if kind == "Tx" && flags & (1 << 13) != 0 {
            clear_field_keys(doc, &field)?;
            append_outcome(
                &mut outcome,
                set_derived_value(doc, fonts, &field.name, &FieldValue::Empty, max_pages)?,
            );
            continue;
        }
        let value = if let Ok(value) = field.inherited.get(b"DV") {
            let mut defaults = field.clone();
            defaults.inherited.set("V", value.clone());
            imported_value(&field, native_data(doc, &defaults)?)?
        } else {
            FieldValue::Empty
        };
        append_outcome(
            &mut outcome,
            set_derived_value(doc, fonts, &field.name, &value, max_pages)?,
        );
    }
    append_outcome(&mut outcome, recalculate(doc, fonts, max_pages)?);
    Ok(outcome)
}
