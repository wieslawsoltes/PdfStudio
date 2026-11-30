//! Native optional-content authoring. The document default and each alternate
//! configuration are independent saved presentations; changing a layer never
//! deletes its drawing instructions. Visibility expressions use ISO 32000-1,
//! 8.11, including OCMD policy and VE precedence.
use crate::{content, error::invalid, layers, pages, util, EditOutcome, PdfError, Result};
use lopdf::{
    content::{Content, Operation},
    dictionary, Dictionary, Document, Object, ObjectId, Stream,
};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};

const MAX_GROUPS: usize = 10_000;
const MAX_CONFIGS: usize = 1_000;
const MAX_WORK: usize = 100_000;
const MAX_DEPTH: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LayerOrder {
    Layer {
        id: String,
    },
    Group {
        label: Option<String>,
        children: Vec<LayerOrder>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayerInfo {
    pub id: String,
    pub name: String,
    pub visible: bool,
    pub locked: bool,
    pub intents: Vec<String>,
    pub view: Option<bool>,
    pub print: Option<bool>,
    pub export: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayerConfiguration {
    pub id: String,
    pub name: String,
    pub creator: Option<String>,
    pub base_state: String,
    pub states: BTreeMap<String, bool>,
    pub locked: Vec<String>,
    pub radio_groups: Vec<Vec<String>>,
    pub order: Vec<LayerOrder>,
    pub intents: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LayerDocument {
    pub layers: Vec<LayerInfo>,
    pub configurations: Vec<LayerConfiguration>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LayerCommand {
    Create {
        name: String,
        #[serde(default = "yes")]
        visible: bool,
    },
    Rename {
        id: String,
        name: String,
    },
    SetVisibility {
        id: String,
        visible: bool,
        #[serde(default)]
        configuration: Option<String>,
    },
    SetLocked {
        id: String,
        locked: bool,
        #[serde(default)]
        configuration: Option<String>,
    },
    SetUsage {
        id: String,
        view: Option<bool>,
        print: Option<bool>,
        export: Option<bool>,
    },
    SetOrder {
        order: Vec<LayerOrder>,
        #[serde(default)]
        configuration: Option<String>,
    },
    SaveConfiguration {
        name: String,
        #[serde(default)]
        configuration: Option<String>,
    },
    ActivateConfiguration {
        id: String,
    },
    DeleteConfiguration {
        id: String,
    },
    /// Deleting a layer that is still referenced by content is rejected. This
    /// prevents a deceptively destructive "delete" from changing page paint.
    DeleteUnused {
        id: String,
    },
    /// Page-wide optional-content membership. Existing nested source layer
    /// conditions remain in force. Empty pages selects every page.
    AssignPages {
        #[serde(default)]
        pages: Vec<usize>,
        id: String,
    },
}

fn yes() -> bool {
    true
}
pub(crate) fn id_string(id: ObjectId) -> String {
    format!("{}:{}", id.0, id.1)
}
pub(crate) fn parse_id(value: &str) -> Result<ObjectId> {
    let (number, generation) = value
        .split_once(':')
        .ok_or_else(|| invalid("object ID must be number:generation"))?;
    Ok((
        number
            .parse()
            .map_err(|_| invalid("invalid object number"))?,
        generation
            .parse()
            .map_err(|_| invalid("invalid object generation"))?,
    ))
}
fn refs(ids: impl IntoIterator<Item = ObjectId>) -> Object {
    Object::Array(ids.into_iter().map(Object::Reference).collect())
}
fn named(value: &[u8]) -> Object {
    Object::Name(value.to_vec())
}
fn configuration_index(value: Option<&str>) -> Result<Option<usize>> {
    match value {
        None | Some("default") => Ok(None),
        Some(value) => value
            .strip_prefix("config:")
            .ok_or_else(|| invalid("configuration ID must be default or config:index"))?
            .parse()
            .map(Some)
            .map_err(|_| invalid("invalid configuration index")),
    }
}
fn configurations(doc: &Document, props: &Dictionary) -> Result<Vec<Dictionary>> {
    let Some(value) = props.get(b"Configs").ok() else {
        return Ok(vec![]);
    };
    let values = util::resolve(doc, value)?.as_array()?;
    if values.len() > MAX_CONFIGS {
        return Err(PdfError::Limit(
            "optional-content configuration count".into(),
        ));
    }
    values.iter().map(|v| util::dict(doc, v).cloned()).collect()
}
fn selected(doc: &Document, props: &Dictionary, value: Option<&str>) -> Result<Dictionary> {
    match configuration_index(value)? {
        None => layers::config(doc, props),
        Some(index) => configurations(doc, props)?
            .get(index)
            .cloned()
            .ok_or_else(|| PdfError::NotFound(format!("layer configuration {index}"))),
    }
}
fn put_configuration(
    doc: &Document,
    props: &mut Dictionary,
    value: Option<&str>,
    config: Dictionary,
) -> Result<()> {
    match configuration_index(value)? {
        None => props.set("D", config),
        Some(index) => {
            let mut configs = configurations(doc, props)?;
            *configs
                .get_mut(index)
                .ok_or_else(|| PdfError::NotFound(format!("layer configuration {index}")))? =
                config;
            props.set(
                "Configs",
                Object::Array(configs.into_iter().map(Object::Dictionary).collect()),
            );
        }
    }
    Ok(())
}

/// Resolve BaseState, then ON, then OFF. An alternate's Unchanged state starts
/// from the supplied prior state. Opening a document starts from its default.
pub(crate) fn states(
    doc: &Document,
    config: &Dictionary,
    ids: &[ObjectId],
    prior: Option<&HashMap<ObjectId, bool>>,
) -> Result<HashMap<ObjectId, bool>> {
    let all: HashSet<_> = ids.iter().copied().collect();
    let base = config
        .get(b"BaseState")
        .ok()
        .map(|v| util::resolve(doc, v).and_then(|v| Ok(v.as_name()?)))
        .transpose()?
        .unwrap_or(b"ON");
    if !matches!(base, b"ON" | b"OFF" | b"Unchanged") {
        return Err(invalid("invalid optional-content BaseState"));
    }
    let on = layers::config_set(doc, config, b"ON", &all)?
        .into_iter()
        .collect::<HashSet<_>>();
    let off = layers::config_set(doc, config, b"OFF", &all)?
        .into_iter()
        .collect::<HashSet<_>>();
    ids.iter()
        .map(|id| {
            let state = if off.contains(id) {
                false
            } else if on.contains(id) {
                true
            } else if base != b"Unchanged" {
                base == b"ON"
            } else {
                *prior.and_then(|v| v.get(id)).ok_or_else(|| {
                    PdfError::Unsupported(
                        "BaseState Unchanged requires an existing layer state".into(),
                    )
                })?
            };
            Ok((*id, state))
        })
        .collect()
}

fn explicit_states(config: &mut Dictionary, ids: &[ObjectId], states: &HashMap<ObjectId, bool>) {
    // ISO 32000 requires ON for the document default. Explicit OFF lists also
    // make saved configurations deterministic in viewers with prior state.
    config.set("BaseState", named(b"ON"));
    config.remove(b"ON");
    config.set("OFF", refs(ids.iter().copied().filter(|id| !states[id])));
}
fn inherited_set(
    doc: &Document,
    props: &Dictionary,
    config: &Dictionary,
    key: &[u8],
    ids: &HashSet<ObjectId>,
) -> Result<Vec<ObjectId>> {
    if config.has(key) {
        layers::config_set(doc, config, key, ids)
    } else {
        layers::config_set(doc, &layers::config(doc, props)?, key, ids)
    }
}
fn radios(
    doc: &Document,
    props: &Dictionary,
    config: &Dictionary,
    ids: &HashSet<ObjectId>,
) -> Result<Vec<Vec<ObjectId>>> {
    let default = layers::config(doc, props)?;
    let Some(value) = config
        .get(b"RBGroups")
        .ok()
        .or_else(|| default.get(b"RBGroups").ok())
    else {
        return Ok(vec![]);
    };
    let arrays = util::resolve(doc, value)?.as_array()?;
    if arrays.len() > MAX_GROUPS {
        return Err(PdfError::Limit("layer radio groups".into()));
    }
    arrays
        .iter()
        .map(|value| {
            let group = layers::config_groups(doc, value, ids)?;
            if group.is_empty() {
                return Err(invalid("layer radio group must not be empty"));
            }
            Ok(group)
        })
        .collect()
}
fn parse_order(
    doc: &Document,
    value: &Object,
    ids: &HashSet<ObjectId>,
    work: &mut usize,
    depth: usize,
) -> Result<Vec<LayerOrder>> {
    *work += 1;
    if depth > MAX_DEPTH || *work > MAX_WORK {
        return Err(PdfError::Limit("layer hierarchy complexity".into()));
    }
    let values = util::resolve(doc, value)?.as_array()?;
    let mut output = vec![];
    for value in values {
        *work += 1;
        if *work > MAX_WORK {
            return Err(PdfError::Limit("layer hierarchy complexity".into()));
        }
        if let Object::Reference(id) = value {
            if ids.contains(id) {
                output.push(LayerOrder::Layer { id: id_string(*id) });
                continue;
            }
        }
        let nested = util::resolve(doc, value)?.as_array()?;
        let label = nested.first().and_then(|v| util::text(doc, v));
        let rest = if label.is_some() {
            &nested[1..]
        } else {
            nested.as_slice()
        };
        output.push(LayerOrder::Group {
            label,
            children: parse_order(doc, &Object::Array(rest.to_vec()), ids, work, depth + 1)?,
        });
    }
    Ok(output)
}
fn serialize_order(
    values: &[LayerOrder],
    ids: &HashSet<ObjectId>,
    seen: &mut HashSet<ObjectId>,
    depth: usize,
    work: &mut usize,
) -> Result<Object> {
    *work += values.len();
    if depth > MAX_DEPTH || *work > MAX_WORK {
        return Err(PdfError::Limit("layer hierarchy complexity".into()));
    }
    Ok(Object::Array(
        values
            .iter()
            .map(|value| match value {
                LayerOrder::Layer { id } => {
                    let id = parse_id(id)?;
                    if !ids.contains(&id) || !seen.insert(id) {
                        return Err(invalid(
                            "layer order must contain each chosen OCG only once",
                        ));
                    }
                    Ok(Object::Reference(id))
                }
                LayerOrder::Group { label, children } => {
                    if children.is_empty() {
                        return Err(invalid("layer hierarchy group is empty"));
                    }
                    let Object::Array(mut output) =
                        serialize_order(children, ids, seen, depth + 1, work)?
                    else {
                        unreachable!()
                    };
                    if let Some(label) = label {
                        util::validate_text(label)?;
                        output.insert(0, lopdf::text_string(label));
                    }
                    Ok(Object::Array(output))
                }
            })
            .collect::<Result<_>>()?,
    ))
}
fn usage_state(doc: &Document, group: &Dictionary, event: &[u8]) -> Result<Option<bool>> {
    let Some(usage) = group.get(b"Usage").ok() else {
        return Ok(None);
    };
    let usage = util::dict(doc, usage)?;
    let Some(value) = usage.get(event).ok() else {
        return Ok(None);
    };
    let value = util::dict(doc, value)?;
    let mut key = event.to_vec();
    key.extend_from_slice(b"State");
    value
        .get(&key)
        .ok()
        .map(|v| match util::resolve(doc, v)?.as_name()? {
            b"ON" => Ok(true),
            b"OFF" => Ok(false),
            _ => Err(invalid("layer usage state must be ON or OFF")),
        })
        .transpose()
}

// These categories have deterministic states in the PDF itself. Zoom, User
// and Language require an explicit viewer context, so their applications are
// retained and reported rather than evaluated with invented environment data.
fn view_usage(
    doc: &Document,
    config: &Dictionary,
    ids: &[ObjectId],
    states: &mut HashMap<ObjectId, bool>,
) -> Result<Vec<String>> {
    let Some(applications) = config.get(b"AS").ok() else {
        return Ok(vec![]);
    };
    let applications = util::resolve(doc, applications)?.as_array()?;
    if applications.len() > MAX_WORK {
        return Err(PdfError::Limit("layer usage applications".into()));
    }
    let all = ids.iter().copied().collect::<HashSet<_>>();
    let mut warnings = vec![];
    for value in applications {
        let application = util::dict(doc, value)?;
        if util::resolve(doc, application.get(b"Event")?)?.as_name()? != b"View" {
            continue;
        }
        let groups = layers::config_set(doc, application, b"OCGs", &all)?;
        if groups.is_empty() {
            continue;
        }
        let categories = util::resolve(doc, application.get(b"Category")?)?.as_array()?;
        if categories.len() > 100 {
            return Err(PdfError::Limit("layer usage categories".into()));
        }
        let categories = categories
            .iter()
            .map(|value| Ok(util::resolve(doc, value)?.as_name()?.to_vec()))
            .collect::<Result<Vec<_>>>()?;
        let unresolved = categories
            .iter()
            .filter(|category| !matches!(category.as_slice(), b"View" | b"Print" | b"Export"))
            .map(|category| String::from_utf8_lossy(category).into_owned())
            .collect::<Vec<_>>();
        if !unresolved.is_empty() {
            warnings.push(format!("Automatic layer visibility requires viewer context for {}. Saved group states are shown until that context is supplied.",unresolved.join(", ")));
            continue;
        }
        for id in groups {
            let mut recommended = None;
            for category in &categories {
                if let Some(state) = usage_state(doc, doc.get_dictionary(id)?, category)? {
                    recommended = Some(recommended.unwrap_or(true) && state);
                }
            }
            if let Some(state) = recommended {
                states.insert(id, state);
            }
        }
    }
    warnings.sort();
    warnings.dedup();
    Ok(warnings)
}

fn suppress_view_usage(
    doc: &Document,
    config: &mut Dictionary,
    all: &HashSet<ObjectId>,
    changed: &HashSet<ObjectId>,
) -> Result<()> {
    let Some(values) = config.get(b"AS").ok() else {
        return Ok(());
    };
    let mut applications = vec![];
    for value in util::resolve(doc, values)?.as_array()? {
        let mut application = util::dict(doc, value)?.clone();
        if util::resolve(doc, application.get(b"Event")?)?.as_name()? == b"View" {
            let groups = layers::config_set(doc, &application, b"OCGs", all)?
                .into_iter()
                .filter(|id| !changed.contains(id))
                .collect::<Vec<_>>();
            application.set("OCGs", refs(groups));
        }
        applications.push(Object::Dictionary(application));
        if applications.len() > MAX_WORK {
            return Err(PdfError::Limit("layer usage applications".into()));
        }
    }
    config.set("AS", Object::Array(applications));
    Ok(())
}

pub fn inspect(doc: &Document) -> Result<LayerDocument> {
    let Some(props) = layers::properties(doc)? else {
        return Ok(LayerDocument::default());
    };
    let ids = layers::groups(doc, &props)?;
    let all = ids.iter().copied().collect::<HashSet<_>>();
    let default = layers::config(doc, &props)?;
    let mut default_states = states(doc, &default, &ids, None)?;
    let mut warnings = view_usage(doc, &default, &ids, &mut default_states)?;
    let locked = layers::config_set(doc, &default, b"Locked", &all)?
        .into_iter()
        .collect::<HashSet<_>>();
    let groups = ids
        .iter()
        .map(|id| {
            let group = doc.get_dictionary(*id)?;
            Ok(LayerInfo {
                id: id_string(*id),
                name: util::dict_text(doc, group, b"Name").unwrap_or_else(|| id_string(*id)),
                visible: default_states[id],
                locked: locked.contains(id),
                intents: layers::intent(doc, group)?
                    .into_iter()
                    .map(|s| String::from_utf8_lossy(&s).into_owned())
                    .collect(),
                view: usage_state(doc, group, b"View")?,
                print: usage_state(doc, group, b"Print")?,
                export: usage_state(doc, group, b"Export")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut configs = vec![default];
    configs.extend(configurations(doc, &props)?);
    let configurations = configs
        .iter()
        .enumerate()
        .map(|(index, config)| {
            let mut values = states(doc, config, &ids, Some(&default_states))?;
            warnings.extend(view_usage(doc, config, &ids, &mut values)?);
            let order = config
                .get(b"Order")
                .ok()
                .or_else(|| configs[0].get(b"Order").ok())
                .map(|v| parse_order(doc, v, &all, &mut 0, 0))
                .transpose()?
                .unwrap_or_else(|| {
                    ids.iter()
                        .map(|id| LayerOrder::Layer { id: id_string(*id) })
                        .collect()
                });
            Ok(LayerConfiguration {
                id: if index == 0 {
                    "default".into()
                } else {
                    format!("config:{}", index - 1)
                },
                name: util::dict_text(doc, config, b"Name").unwrap_or_else(|| {
                    if index == 0 {
                        "Default".into()
                    } else {
                        format!("Configuration {index}")
                    }
                }),
                creator: util::dict_text(doc, config, b"Creator"),
                base_state: config
                    .get(b"BaseState")
                    .ok()
                    .map(|v| {
                        Ok::<_, PdfError>(
                            String::from_utf8_lossy(util::resolve(doc, v)?.as_name()?).into_owned(),
                        )
                    })
                    .transpose()?
                    .unwrap_or_else(|| "ON".into()),
                states: values
                    .into_iter()
                    .map(|(id, state)| (id_string(id), state))
                    .collect(),
                locked: inherited_set(doc, &props, config, b"Locked", &all)?
                    .into_iter()
                    .map(id_string)
                    .collect(),
                radio_groups: radios(doc, &props, config, &all)?
                    .into_iter()
                    .map(|v| v.into_iter().map(id_string).collect())
                    .collect(),
                order,
                intents: layers::intent(doc, config)?
                    .into_iter()
                    .map(|s| String::from_utf8_lossy(&s).into_owned())
                    .collect(),
            })
        })
        .collect::<Result<_>>()?;
    Ok(LayerDocument {
        layers: groups,
        configurations,
        warnings: {
            warnings.sort();
            warnings.dedup();
            warnings
        },
    })
}

/// Evaluate a group or membership dictionary against a saved presentation and
/// transient UI overrides. No content streams are rewritten by evaluation.
pub fn visible(
    doc: &Document,
    value: &Object,
    configuration: Option<&str>,
    overrides: &HashMap<ObjectId, bool>,
) -> Result<bool> {
    LayerVisibility::new(doc, configuration, overrides)?.visible(value)
}

/// A document-borrowing visibility snapshot for one inspection/render pass.
/// Building it is linear in the group count; repeated indirect memberships are
/// cached. Its immutable document borrow prevents reuse across document edits.
pub struct LayerVisibility<'a> {
    doc: &'a Document,
    states: HashMap<ObjectId, bool>,
    memberships: RefCell<HashMap<ObjectId, bool>>,
    warnings: Vec<String>,
}

impl<'a> LayerVisibility<'a> {
    pub fn new(
        doc: &'a Document,
        configuration: Option<&str>,
        overrides: &HashMap<ObjectId, bool>,
    ) -> Result<Self> {
        let Some(props) = layers::properties(doc)? else {
            if configuration.is_some_and(|value| value != "default") || !overrides.is_empty() {
                return Err(invalid("optional content is missing OCProperties"));
            }
            return Ok(Self {
                doc,
                states: HashMap::new(),
                memberships: RefCell::new(HashMap::new()),
                warnings: vec![],
            });
        };
        let ids = layers::groups(doc, &props)?;
        let config = selected(doc, &props, configuration)?;
        let default = states(doc, &layers::config(doc, &props)?, &ids, None)?;
        let mut current = states(doc, &config, &ids, Some(&default))?;
        let warnings = view_usage(doc, &config, &ids, &mut current)?;
        for (id, state) in overrides {
            if !current.contains_key(id) {
                return Err(invalid("layer override references an unlisted group"));
            }
            current.insert(*id, *state);
        }
        let intents = layers::intent(doc, &config)?;
        for id in &ids {
            let group_intents = layers::intent(doc, doc.get_dictionary(*id)?)?;
            if !intents.contains(b"All".as_slice()) && intents.is_disjoint(&group_intents) {
                current.insert(*id, true);
            }
        }
        Ok(Self {
            doc,
            states: current,
            memberships: RefCell::new(HashMap::new()),
            warnings,
        })
    }

    pub fn visible(&self, value: &Object) -> Result<bool> {
        if let Object::Reference(id) = value {
            if let Some(state) = self.states.get(id) {
                return Ok(*state);
            }
            if let Some(state) = self.memberships.borrow().get(id) {
                return Ok(*state);
            }
        }
        let result = evaluate(
            self.doc,
            value,
            &self.states,
            &mut HashSet::new(),
            &mut 0,
            0,
        )?;
        if let Object::Reference(id) = value {
            if self.memberships.borrow().len() < MAX_WORK {
                self.memberships.borrow_mut().insert(*id, result);
            }
        }
        Ok(result)
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
}

fn evaluate(
    doc: &Document,
    value: &Object,
    states: &HashMap<ObjectId, bool>,
    active: &mut HashSet<ObjectId>,
    work: &mut usize,
    depth: usize,
) -> Result<bool> {
    *work += 1;
    if depth > MAX_DEPTH || *work > MAX_WORK {
        return Err(PdfError::Limit(
            "optional-content expression complexity".into(),
        ));
    }
    if let Object::Reference(id) = value {
        if let Some(state) = states.get(id) {
            return Ok(*state);
        }
        if !active.insert(*id) {
            return Err(invalid("cyclic optional-content visibility expression"));
        }
        let output = evaluate(doc, doc.get_object(*id)?, states, active, work, depth + 1);
        active.remove(id);
        return output;
    }
    match value {
        Object::Array(expression) => {
            let operator = expression
                .first()
                .ok_or_else(|| invalid("empty visibility expression"))?
                .as_name()?;
            let arguments = &expression[1..];
            if arguments.is_empty()
                || (operator == b"Not" && arguments.len() != 1)
                || !matches!(operator, b"And" | b"Or" | b"Not")
            {
                return Err(invalid("invalid visibility expression operator or arity"));
            }
            // Evaluate every branch so malformed hidden subgraphs cannot evade
            // validation through boolean short-circuiting.
            let values = arguments
                .iter()
                .map(|value| evaluate(doc, value, states, active, work, depth + 1))
                .collect::<Result<Vec<_>>>()?;
            Ok(match operator {
                b"And" => values.iter().all(|v| *v),
                b"Or" => values.iter().any(|v| *v),
                _ => !values[0],
            })
        }
        Object::Dictionary(dict) => match dict.get(b"Type")?.as_name()? {
            b"OCMD" => {
                if let Ok(expression) = dict.get(b"VE") {
                    return evaluate(doc, expression, states, active, work, depth + 1);
                }
                let Some(value) = dict.get(b"OCGs").ok() else {
                    return Ok(true);
                };
                let values = match util::resolve(doc, value)? {
                    Object::Array(values) => values.clone(),
                    _ => vec![value.clone()],
                };
                let mut results = vec![];
                for value in &values {
                    if let Object::Reference(id) = value {
                        if !doc.objects.contains_key(id) {
                            continue;
                        }
                    }
                    if matches!(util::resolve(doc, value)?, Object::Null) {
                        continue;
                    }
                    results.push(evaluate(doc, value, states, active, work, depth + 1)?);
                }
                if results.is_empty() {
                    return Ok(true);
                }
                Ok(
                    match dict
                        .get(b"P")
                        .ok()
                        .map(Object::as_name)
                        .transpose()?
                        .unwrap_or(b"AnyOn")
                    {
                        b"AnyOn" => results.iter().any(|v| *v),
                        b"AllOn" => results.iter().all(|v| *v),
                        b"AnyOff" => results.iter().any(|v| !*v),
                        b"AllOff" => results.iter().all(|v| !*v),
                        _ => return Err(invalid("unknown optional-content visibility policy")),
                    },
                )
            }
            b"OCG" => Err(invalid(
                "optional-content group must be a catalogued indirect object",
            )),
            _ => Err(invalid("optional content must reference OCG or OCMD")),
        },
        _ => Err(invalid("invalid optional-content value")),
    }
}

pub fn apply(doc: &mut Document, command: &LayerCommand) -> Result<EditOutcome> {
    apply_with_limits(doc, command, 32 * 1024 * 1024, 100_000)
}

pub fn apply_with_limits(
    doc: &mut Document,
    command: &LayerCommand,
    max_stream_bytes: usize,
    max_pages: usize,
) -> Result<EditOutcome> {
    // This API is independently atomic as well as being usable inside a batch.
    let mut candidate = doc.clone();
    let result = apply_inner(&mut candidate, command, max_stream_bytes, max_pages)?;
    inspect(&candidate)?;
    *doc = candidate;
    Ok(result)
}

fn apply_inner(
    doc: &mut Document,
    command: &LayerCommand,
    max_stream_bytes: usize,
    max_pages: usize,
) -> Result<EditOutcome> {
    let mut props = layers::properties(doc)?.unwrap_or_else(
        || dictionary! { "OCGs" => Object::Array(vec![]), "D" => Dictionary::new() },
    );
    let mut ids = layers::groups(doc, &props)?;
    let all = ids.iter().copied().collect::<HashSet<_>>();
    let mut outcome = EditOutcome::default();
    let checked = |value: &str| -> Result<ObjectId> {
        let id = parse_id(value)?;
        if !all.contains(&id) {
            return Err(PdfError::NotFound(format!("layer {value}")));
        }
        Ok(id)
    };
    match command {
        LayerCommand::AssignPages {
            pages: requested,
            id,
        } => {
            let id = checked(id)?;
            let all_pages = pages::list(doc, max_pages)?;
            let selected = if requested.is_empty() {
                (0..all_pages.len()).collect::<Vec<_>>()
            } else {
                requested.clone()
            };
            if selected.len() > max_pages {
                return Err(PdfError::Limit("layer page selection".into()));
            }
            let mut seen = HashSet::new();
            for index in selected {
                let page = *all_pages
                    .get(index)
                    .ok_or_else(|| PdfError::NotFound(format!("page {index}")))?;
                if !seen.insert(page) {
                    return Err(invalid("duplicate page in layer assignment"));
                }
                let mut content = content::decode(doc, page, max_stream_bytes)?;
                // Own wrapper names are page-local. Reassigning a page updates
                // that resource rather than accumulating additional conditions.
                let prior = doc
                    .get_dictionary(page)?
                    .get(b"PdfStudioPageLayer")
                    .ok()
                    .and_then(|v| v.as_name().ok())
                    .map(|v| v.to_vec());
                let owns = prior.as_ref().is_some_and(|name| {
                    content.operations.first().is_some_and(|op| {
                        op.operator == "BDC"
                            && op.operands.first().and_then(|v| v.as_name().ok()) == Some(b"OC")
                            && op.operands.get(1).and_then(|v| v.as_name().ok())
                                == Some(name.as_slice())
                    }) && {
                        let mut depth = 0usize;
                        content
                            .operations
                            .iter()
                            .enumerate()
                            .all(|(index, operation)| {
                                match operation.operator.as_str() {
                                    "BDC" | "BMC" => depth += 1,
                                    "EMC" => {
                                        if depth == 0 {
                                            return false;
                                        }
                                        depth -= 1;
                                    }
                                    _ => {}
                                }
                                if index + 1 == content.operations.len() {
                                    depth == 0 && operation.operator == "EMC"
                                } else {
                                    depth > 0
                                }
                            })
                    }
                });
                if owns {
                    let name = prior.unwrap();
                    let mut resources = util::page_resources(doc, page)?;
                    let mut properties = resources
                        .get(b"Properties")
                        .ok()
                        .map(|v| util::dict(doc, v).cloned())
                        .transpose()?
                        .unwrap_or_default();
                    properties.set(name, id);
                    resources.set("Properties", properties);
                    doc.get_dictionary_mut(page)?.set("Resources", resources);
                } else {
                    let name =
                        util::add_resource(doc, page, b"Properties", "PdfStudioPageLayer", id)?;
                    content.operations.insert(
                        0,
                        Operation::new(
                            "BDC",
                            vec![Object::Name(b"OC".to_vec()), Object::Name(name.clone())],
                        ),
                    );
                    content.operations.push(Operation::new("EMC", vec![]));
                    let bytes = Content {
                        operations: content.operations,
                    }
                    .encode()?;
                    if bytes.len() > max_stream_bytes {
                        return Err(PdfError::Limit("layer-assigned page stream bytes".into()));
                    }
                    let stream = doc.add_object(Stream::new(Dictionary::new(), bytes));
                    let dict = doc.get_dictionary_mut(page)?;
                    dict.set("Contents", stream);
                    dict.set("PdfStudioPageLayer", Object::Name(name));
                }
            }
            outcome.object_id = Some(id.into());
        }
        LayerCommand::Create { name, visible } => {
            util::validate_text(name)?;
            if name.trim().is_empty() {
                return Err(invalid("layer name is empty"));
            }
            if ids.len() >= MAX_GROUPS {
                return Err(PdfError::Limit("optional-content group count".into()));
            }
            let default = layers::config(doc, &props)?;
            let mut default_states = states(doc, &default, &ids, None)?;
            let mut configs = vec![default.clone()];
            configs.extend(configurations(doc, &props)?);
            let id =
                doc.add_object(dictionary! { "Type" => "OCG", "Name" => lopdf::text_string(name) });
            for config in &mut configs {
                let mut values = states(doc, config, &ids, Some(&default_states))?;
                values.insert(id, *visible);
                let mut order = config
                    .get(b"Order")
                    .ok()
                    .or_else(|| default.get(b"Order").ok())
                    .map(|v| Ok::<_, PdfError>(util::resolve(doc, v)?.as_array()?.clone()))
                    .transpose()?
                    .unwrap_or_else(|| ids.iter().copied().map(Object::Reference).collect());
                order.push(Object::Reference(id));
                config.set("Order", Object::Array(order));
                let mut new_ids = ids.clone();
                new_ids.push(id);
                explicit_states(config, &new_ids, &values);
            }
            default_states.insert(id, *visible);
            ids.push(id);
            props.set("OCGs", refs(ids));
            props.set("D", configs.remove(0));
            if !configs.is_empty() {
                props.set(
                    "Configs",
                    Object::Array(configs.into_iter().map(Object::Dictionary).collect()),
                );
            }
            outcome.object_id = Some(id.into());
        }
        LayerCommand::Rename { id, name } => {
            let id = checked(id)?;
            util::validate_text(name)?;
            if name.trim().is_empty() {
                return Err(invalid("layer name is empty"));
            }
            doc.get_dictionary_mut(id)?
                .set("Name", lopdf::text_string(name));
            outcome.object_id = Some(id.into());
        }
        LayerCommand::SetVisibility {
            id,
            visible,
            configuration,
        } => {
            let id = checked(id)?;
            let mut config = selected(doc, &props, configuration.as_deref())?;
            let locked = inherited_set(doc, &props, &config, b"Locked", &all)?;
            if locked.contains(&id) {
                return Err(PdfError::Conflict(
                    "unlock the layer before changing its visibility".into(),
                ));
            }
            let default = states(doc, &layers::config(doc, &props)?, &ids, None)?;
            let mut values = states(doc, &config, &ids, Some(&default))?;
            outcome
                .warnings
                .extend(view_usage(doc, &config, &ids, &mut values)?);
            let mut changed = HashSet::from([id]);
            if *visible {
                for group in radios(doc, &props, &config, &all)? {
                    if group.contains(&id) {
                        for other in group {
                            if other != id {
                                if locked.contains(&other) && values[&other] {
                                    return Err(PdfError::Conflict(
                                        "a locked member of this radio group is visible".into(),
                                    ));
                                }
                                values.insert(other, false);
                                changed.insert(other);
                            }
                        }
                    }
                }
            }
            values.insert(id, *visible);
            explicit_states(&mut config, &ids, &values);
            suppress_view_usage(doc, &mut config, &all, &changed)?;
            put_configuration(doc, &mut props, configuration.as_deref(), config)?;
            outcome.object_id = Some(id.into());
        }
        LayerCommand::SetLocked {
            id,
            locked,
            configuration,
        } => {
            let id = checked(id)?;
            let mut config = selected(doc, &props, configuration.as_deref())?;
            let mut values = inherited_set(doc, &props, &config, b"Locked", &all)?;
            values.retain(|v| *v != id);
            if *locked {
                values.push(id);
            }
            config.set("Locked", refs(values));
            put_configuration(doc, &mut props, configuration.as_deref(), config)?;
        }
        LayerCommand::SetUsage {
            id,
            view,
            print,
            export,
        } => {
            let id = checked(id)?;
            let group = doc.get_dictionary(id)?;
            let mut usage = group
                .get(b"Usage")
                .ok()
                .map(|v| util::dict(doc, v).cloned())
                .transpose()?
                .unwrap_or_default();
            for (event, state) in [
                (b"View".as_slice(), view),
                (b"Print".as_slice(), print),
                (b"Export".as_slice(), export),
            ] {
                let mut value = usage
                    .get(event)
                    .ok()
                    .map(|v| util::dict(doc, v).cloned())
                    .transpose()?
                    .unwrap_or_default();
                let mut key = event.to_vec();
                key.extend_from_slice(b"State");
                match state {
                    Some(state) => value.set(key, named(if *state { b"ON" } else { b"OFF" })),
                    None => {
                        value.remove(&key);
                    }
                }
                if value.is_empty() {
                    usage.remove(event);
                } else {
                    usage.set(event.to_vec(), value);
                }
            }
            doc.get_dictionary_mut(id)?.set("Usage", usage);
            // Register these categories as automatic applications for all saved
            // configurations, with explicit group scopes to avoid future leaks.
            let mut configs = vec![layers::config(doc, &props)?];
            configs.extend(configurations(doc, &props)?);
            for config in &mut configs {
                let mut applications = config
                    .get(b"AS")
                    .ok()
                    .map(|v| Ok::<_, PdfError>(util::resolve(doc, v)?.as_array()?.clone()))
                    .transpose()?
                    .unwrap_or_default();
                for event in [b"View".as_slice(), b"Print", b"Export"] {
                    applications.push(Object::Dictionary(dictionary! { "Event" => named(event), "Category" => Object::Array(vec![named(event)]), "OCGs" => refs([id]) }));
                }
                if applications.len() > MAX_WORK {
                    return Err(PdfError::Limit("layer usage applications".into()));
                }
                config.set("AS", Object::Array(applications));
            }
            props.set("D", configs.remove(0));
            props.set(
                "Configs",
                Object::Array(configs.into_iter().map(Object::Dictionary).collect()),
            );
        }
        LayerCommand::SetOrder {
            order,
            configuration,
        } => {
            let value = serialize_order(order, &all, &mut HashSet::new(), 0, &mut 0)?;
            let mut config = selected(doc, &props, configuration.as_deref())?;
            config.set("Order", value);
            put_configuration(doc, &mut props, configuration.as_deref(), config)?;
        }
        LayerCommand::SaveConfiguration {
            name,
            configuration,
        } => {
            util::validate_text(name)?;
            if name.trim().is_empty() {
                return Err(invalid("configuration name is empty"));
            }
            let mut config = selected(doc, &props, configuration.as_deref())?;
            let default = layers::config(doc, &props)?;
            let previous = states(doc, &default, &ids, None)?;
            let values = states(doc, &config, &ids, Some(&previous))?;
            explicit_states(&mut config, &ids, &values);
            for key in [b"Order".as_slice(), b"RBGroups", b"Locked"] {
                if !config.has(key) {
                    if let Ok(value) = default.get(key) {
                        config.set(key.to_vec(), value.clone());
                    }
                }
            }
            config.set("Name", lopdf::text_string(name));
            config.set("Creator", lopdf::text_string("PdfStudio"));
            let mut values = configurations(doc, &props)?;
            if values.len() >= MAX_CONFIGS {
                return Err(PdfError::Limit(
                    "optional-content configuration count".into(),
                ));
            }
            values.push(config);
            props.set(
                "Configs",
                Object::Array(values.into_iter().map(Object::Dictionary).collect()),
            );
        }
        LayerCommand::ActivateConfiguration { id } => {
            let mut config = selected(doc, &props, Some(id))?;
            let default = layers::config(doc, &props)?;
            let previous = states(doc, &default, &ids, None)?;
            let values = states(doc, &config, &ids, Some(&previous))?;
            if layers::intent(doc, &config)? != std::collections::BTreeSet::from([b"View".to_vec()])
            {
                return Err(PdfError::Unsupported("the initial document configuration must use View intent; this alternate remains available as a presentation".into()));
            }
            for key in [b"Order".as_slice(), b"RBGroups", b"Locked"] {
                if !config.has(key) {
                    if let Ok(value) = default.get(key) {
                        config.set(key.to_vec(), value.clone());
                    }
                }
            }
            explicit_states(&mut config, &ids, &values);
            props.set("D", config);
        }
        LayerCommand::DeleteConfiguration { id } => {
            let index = configuration_index(Some(id))?
                .ok_or_else(|| invalid("the default configuration cannot be deleted"))?;
            let mut values = configurations(doc, &props)?;
            if index >= values.len() {
                return Err(PdfError::NotFound(format!("layer configuration {index}")));
            }
            values.remove(index);
            props.set(
                "Configs",
                Object::Array(values.into_iter().map(Object::Dictionary).collect()),
            );
        }
        LayerCommand::DeleteUnused { id } => {
            let id = checked(id)?;
            // Inspect the reachable document with OCProperties detached. A
            // referenced OCG may appear in a resource, OCMD, annotation or VE;
            // checking only page Properties would miss those uses.
            let mut without = doc.clone();
            without.catalog_mut()?.remove(b"OCProperties");
            without.prune_objects();
            if without.objects.contains_key(&id) {
                return Err(PdfError::Conflict("this layer is used by document content; hide it or move its content before deleting it".into()));
            }
            ids.retain(|v| *v != id);
            let mut configs = vec![layers::config(doc, &props)?];
            configs.extend(configurations(doc, &props)?);
            for config in &mut configs {
                remove_group(doc, config, id, &all)?;
            }
            props.set("OCGs", refs(ids));
            props.set("D", configs.remove(0));
            props.set(
                "Configs",
                Object::Array(configs.into_iter().map(Object::Dictionary).collect()),
            );
            doc.objects.remove(&id);
        }
    }
    doc.catalog_mut()?.set("OCProperties", props);
    util::ensure_version(doc, "1.5");
    Ok(outcome)
}

fn remove_group(
    doc: &Document,
    config: &mut Dictionary,
    id: ObjectId,
    all: &HashSet<ObjectId>,
) -> Result<()> {
    for key in [b"ON".as_slice(), b"OFF", b"Locked"] {
        if config.has(key) {
            config.set(
                key.to_vec(),
                refs(
                    layers::config_set(doc, config, key, all)?
                        .into_iter()
                        .filter(|v| *v != id),
                ),
            );
        }
    }
    if let Ok(value) = config.get(b"Order") {
        fn retain(values: &mut Vec<LayerOrder>, id: &str) {
            values.retain_mut(|v| match v {
                LayerOrder::Layer { id: other } => other != id,
                LayerOrder::Group { children, .. } => {
                    retain(children, id);
                    !children.is_empty()
                }
            });
        }
        let mut values = parse_order(doc, value, all, &mut 0, 0)?;
        retain(&mut values, &id_string(id));
        config.set(
            "Order",
            serialize_order(&values, all, &mut HashSet::new(), 0, &mut 0)?,
        );
    }
    if let Ok(value) = config.get(b"RBGroups") {
        let mut values = vec![];
        for value in util::resolve(doc, value)?.as_array()? {
            let group = layers::config_groups(doc, value, all)?
                .into_iter()
                .filter(|v| *v != id)
                .collect::<Vec<_>>();
            if !group.is_empty() {
                values.push(refs(group));
            }
        }
        config.set("RBGroups", Object::Array(values));
    }
    if let Ok(value) = config.get(b"AS") {
        let mut values = vec![];
        for value in util::resolve(doc, value)?.as_array()? {
            let mut value = util::dict(doc, value)?.clone();
            if let Ok(groups) = value.get(b"OCGs") {
                let groups = layers::config_groups(doc, groups, all)?
                    .into_iter()
                    .filter(|v| *v != id)
                    .collect::<Vec<_>>();
                if groups.is_empty() {
                    continue;
                }
                value.set("OCGs", refs(groups));
            }
            values.push(Object::Dictionary(value));
        }
        config.set("AS", Object::Array(values));
    }
    Ok(())
}
