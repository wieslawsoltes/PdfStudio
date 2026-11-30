//! Preserve optional-content identities and default visibility when graphs move
//! between documents. Configuration references are filtered to the copied OCGs;
//! unrelated catalog graphs never enter an object clipboard.
use crate::{error::invalid, util, PdfError, Result};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{BTreeSet, HashMap, HashSet};

const MAX_GROUPS: usize = 10_000;
const MAX_WORK: usize = 100_000;
const MAX_DEPTH: usize = 64;

#[derive(Default)]
struct Budget(usize);
impl Budget {
    fn visit(&mut self, depth: usize) -> Result<()> {
        self.0 += 1;
        if depth > MAX_DEPTH || self.0 > MAX_WORK {
            return Err(PdfError::Limit("optional-content graph complexity".into()));
        }
        Ok(())
    }
}

pub(crate) fn properties(doc: &Document) -> Result<Option<Dictionary>> {
    doc.catalog()?
        .get(b"OCProperties")
        .ok()
        .map(|v| util::dict(doc, v).cloned())
        .transpose()
}

pub(crate) fn groups(doc: &Document, props: &Dictionary) -> Result<Vec<ObjectId>> {
    let values = util::resolve(doc, props.get(b"OCGs")?)?.as_array()?;
    if values.len() > MAX_GROUPS {
        return Err(PdfError::Limit("optional-content group count".into()));
    }
    let mut seen = HashSet::new();
    values
        .iter()
        .map(|value| {
            let id = value.as_reference()?;
            if doc.get_dictionary(id)?.get(b"Type")?.as_name()? != b"OCG" {
                return Err(invalid("OCProperties/OCGs must reference OCG dictionaries"));
            }
            if !seen.insert(id) {
                return Err(invalid("duplicate optional-content group identity"));
            }
            Ok(id)
        })
        .collect()
}

pub(crate) fn config(doc: &Document, props: &Dictionary) -> Result<Dictionary> {
    props
        .get(b"D")
        .ok()
        .map(|v| util::dict(doc, v).cloned())
        .transpose()
        .map(Option::unwrap_or_default)
}

pub(crate) fn intent(doc: &Document, config: &Dictionary) -> Result<BTreeSet<Vec<u8>>> {
    let Some(value) = config.get(b"Intent").ok() else {
        return Ok(BTreeSet::from([b"View".to_vec()]));
    };
    match util::resolve(doc, value)? {
        Object::Name(value) => Ok(BTreeSet::from([value.clone()])),
        Object::Array(values) if values.len() <= 100 => values
            .iter()
            .map(|v| Ok(util::resolve(doc, v)?.as_name()?.to_vec()))
            .collect(),
        _ => Err(invalid(
            "optional-content configuration Intent must be names",
        )),
    }
}

pub(crate) fn config_groups(
    doc: &Document,
    value: &Object,
    all: &HashSet<ObjectId>,
) -> Result<Vec<ObjectId>> {
    let array = util::resolve(doc, value)?.as_array()?;
    if array.len() > MAX_GROUPS {
        return Err(PdfError::Limit(
            "optional-content configuration group count".into(),
        ));
    }
    array
        .iter()
        .map(|v| {
            let id = v.as_reference()?;
            if !all.contains(&id) {
                return Err(invalid(
                    "optional-content configuration references an unlisted OCG",
                ));
            }
            Ok(id)
        })
        .collect()
}

pub(crate) fn config_set(
    doc: &Document,
    config: &Dictionary,
    key: &[u8],
    all: &HashSet<ObjectId>,
) -> Result<Vec<ObjectId>> {
    config
        .get(key)
        .ok()
        .map(|value| config_groups(doc, value, all))
        .transpose()
        .map(Option::unwrap_or_default)
}

fn refs(ids: impl IntoIterator<Item = ObjectId>) -> Object {
    Object::Array(ids.into_iter().map(Object::Reference).collect())
}

fn order(
    doc: &Document,
    value: &Object,
    all: &HashSet<ObjectId>,
    map: &HashMap<ObjectId, ObjectId>,
    budget: &mut Budget,
    depth: usize,
) -> Result<Option<Object>> {
    budget.visit(depth)?;
    if let Object::Reference(id) = value {
        if all.contains(id) {
            return Ok(map.get(id).copied().map(Object::Reference));
        }
    }
    match util::resolve(doc, value)? {
        Object::Array(values) => {
            let mut output = vec![];
            let mut contains_groups = false;
            for value in values {
                if let Some(value) = order(doc, value, all, map, budget, depth + 1)? {
                    contains_groups |= !matches!(value, Object::String(_, _));
                    output.push(value);
                }
            }
            Ok(contains_groups.then_some(Object::Array(output)))
        }
        value @ Object::String(bytes, _) if bytes.len() <= 1_000_000 => Ok(Some(value.clone())),
        _ => Err(invalid(
            "optional-content Order contains an invalid group or hierarchy",
        )),
    }
}

// Clone only passive configuration values. Indirect scalar/array dictionaries
// are inlined; group references retain the resource copier's occurrence map.
fn config_value(
    doc: &Document,
    value: &Object,
    all: &HashSet<ObjectId>,
    map: &HashMap<ObjectId, ObjectId>,
    budget: &mut Budget,
    depth: usize,
) -> Result<Object> {
    budget.visit(depth)?;
    if let Object::Reference(id) = value {
        if all.contains(id) {
            return map.get(id).copied().map(Object::Reference).ok_or_else(|| {
                invalid("configuration refers to an uncopied optional-content group")
            });
        }
    }
    Ok(match util::resolve(doc, value)? {
        Object::Dictionary(dict) => {
            if dict.has(b"Type") || dict.has(b"S") {
                return Err(invalid(
                    "optional-content configuration contains document structure or actions",
                ));
            }
            let mut copied = Dictionary::new();
            for (key, value) in dict.iter() {
                copied.set(
                    key.clone(),
                    config_value(doc, value, all, map, budget, depth + 1)?,
                );
            }
            Object::Dictionary(copied)
        }
        Object::Array(values) => Object::Array(
            values
                .iter()
                .map(|v| config_value(doc, v, all, map, budget, depth + 1))
                .collect::<Result<_>>()?,
        ),
        Object::Stream(_) => {
            return Err(invalid(
                "optional-content configuration must not contain streams",
            ))
        }
        Object::String(bytes, _) | Object::Name(bytes) if bytes.len() > 1_000_000 => {
            return Err(PdfError::Limit(
                "optional-content configuration string".into(),
            ))
        }
        value => value.clone(),
    })
}

fn append_array(
    doc: &Document,
    dict: &mut Dictionary,
    key: &[u8],
    values: Vec<Object>,
) -> Result<()> {
    if values.is_empty() {
        return Ok(());
    }
    let mut existing = dict
        .get(key)
        .ok()
        .map(|v| Ok::<_, PdfError>(util::resolve(doc, v)?.as_array()?.clone()))
        .transpose()?
        .unwrap_or_default();
    if existing.len().saturating_add(values.len()) > MAX_WORK {
        return Err(PdfError::Limit(
            "combined optional-content configuration".into(),
        ));
    }
    existing.extend(values);
    dict.set(key.to_vec(), Object::Array(existing));
    Ok(())
}

fn compose_configuration(
    destination: &Document,
    source: &Document,
    source_config: &Dictionary,
    mut destination_config: Dictionary,
    source_ids: &[ObjectId],
    destination_ids: &[ObjectId],
    map: &HashMap<ObjectId, ObjectId>,
) -> Result<Dictionary> {
    let all: HashSet<_> = source_ids.iter().copied().collect();
    if !destination_config.has(b"Order") && !destination_ids.is_empty() {
        destination_config.set("Order", refs(destination_ids.iter().copied()));
    }
    // ISO 32000-1 Table 103 defines absent AS/OCGs as an empty scope. Preserve
    // that meaning explicitly; it must never expand to imported or local OCGs.
    if let Ok(value) = destination_config.get(b"AS") {
        let mut scoped = vec![];
        for value in util::resolve(destination, value)?.as_array()? {
            let mut application = util::dict(destination, value)?.clone();
            if !application.has(b"OCGs") {
                application.set("OCGs", refs([]));
            }
            scoped.push(Object::Dictionary(application));
            if scoped.len() > MAX_WORK {
                return Err(PdfError::Limit(
                    "optional-content usage applications".into(),
                ));
            }
        }
        destination_config.set("AS", Object::Array(scoped));
    }
    let mut budget = Budget::default();
    if !destination_ids.is_empty()
        && intent(source, &source_config)? != intent(destination, &destination_config)?
    {
        return Err(PdfError::Unsupported(
            "source and destination optional-content configuration intents differ".into(),
        ));
    }
    if destination_ids.is_empty() {
        for key in [b"Name".as_slice(), b"Creator", b"Intent"] {
            if let Ok(value) = source_config.get(key) {
                destination_config.set(
                    key.to_vec(),
                    config_value(source, value, &all, &map, &mut budget, 0)?,
                );
            }
        }
    }
    let base = source_config
        .get(b"BaseState")
        .ok()
        .map(|v| -> Result<&[u8]> { Ok(util::resolve(source, v)?.as_name()?) })
        .transpose()?
        .unwrap_or(b"ON");
    if !matches!(base, b"ON" | b"OFF" | b"Unchanged") {
        return Err(invalid("unknown optional-content BaseState"));
    }
    let on: HashSet<_> = config_set(source, &source_config, b"ON", &all)?
        .into_iter()
        .collect();
    let off: HashSet<_> = config_set(source, &source_config, b"OFF", &all)?
        .into_iter()
        .collect();
    let mut new_on = vec![];
    let mut new_off = vec![];
    for id in source_ids {
        let Some(mapped) = map.get(id) else { continue };
        let visible = if off.contains(id) {
            false
        } else if on.contains(id) {
            true
        } else if base == b"Unchanged" {
            return Err(PdfError::Unsupported(
                "source optional-content BaseState Unchanged depends on prior viewer state".into(),
            ));
        } else {
            base == b"ON"
        };
        if visible {
            new_on.push(Object::Reference(*mapped))
        } else {
            new_off.push(Object::Reference(*mapped))
        }
    }
    append_array(destination, &mut destination_config, b"ON", new_on)?;
    append_array(destination, &mut destination_config, b"OFF", new_off)?;
    let hierarchy = if let Ok(value) = source_config.get(b"Order") {
        order(source, value, &all, &map, &mut budget, 0)?
            .and_then(|v| v.as_array().ok().cloned())
            .unwrap_or_default()
    } else {
        source_ids
            .iter()
            .filter_map(|id| map.get(id).copied())
            .map(Object::Reference)
            .collect()
    };
    append_array(destination, &mut destination_config, b"Order", hierarchy)?;
    let locked = config_set(source, &source_config, b"Locked", &all)?
        .into_iter()
        .filter_map(|id| map.get(&id).copied())
        .map(Object::Reference)
        .collect();
    append_array(destination, &mut destination_config, b"Locked", locked)?;
    let mut radio = vec![];
    if let Ok(value) = source_config.get(b"RBGroups") {
        for value in util::resolve(source, value)?.as_array()? {
            budget.visit(0)?;
            let ids = config_groups(source, value, &all)?
                .into_iter()
                .filter_map(|id| map.get(&id).copied())
                .collect::<Vec<_>>();
            if !ids.is_empty() {
                radio.push(refs(ids));
            }
        }
    }
    append_array(destination, &mut destination_config, b"RBGroups", radio)?;
    let mut applications = vec![];
    if let Ok(value) = source_config.get(b"AS") {
        for value in util::resolve(source, value)?.as_array()? {
            budget.visit(0)?;
            let application = util::dict(source, value)?;
            let event = application.get(b"Event")?.as_name()?;
            if !matches!(event, b"View" | b"Print" | b"Export") {
                return Err(PdfError::Unsupported(
                    "unknown optional-content usage application event".into(),
                ));
            }
            let ids = application
                .get(b"OCGs")
                .ok()
                .map(|v| config_groups(source, v, &all))
                .transpose()?
                .unwrap_or_default();
            let mapped = ids
                .into_iter()
                .filter_map(|id| map.get(&id).copied())
                .collect::<Vec<_>>();
            if mapped.is_empty() {
                continue;
            }
            let mut copied = Dictionary::new();
            for (key, value) in application.iter() {
                if key.as_slice() != b"OCGs" {
                    copied.set(
                        key.clone(),
                        config_value(source, value, &all, &map, &mut budget, 0)?,
                    );
                }
            }
            copied.set("OCGs", refs(mapped));
            applications.push(Object::Dictionary(copied));
        }
    }
    append_array(destination, &mut destination_config, b"AS", applications)?;
    Ok(destination_config)
}

fn alternate_configurations(doc: &Document, props: &Dictionary) -> Result<Vec<Dictionary>> {
    let Some(values) = props.get(b"Configs").ok() else {
        return Ok(vec![]);
    };
    let values = util::resolve(doc, values)?.as_array()?;
    if values.len() > 1_000 {
        return Err(PdfError::Limit(
            "optional-content configuration count".into(),
        ));
    }
    values.iter().map(|v| util::dict(doc, v).cloned()).collect()
}

// Alternate configurations inherit these UI constraints from D. Resolve an
// Unchanged alternate against D when transferring it to a new document: this
// preserves its opening presentation without importing another viewer's state.
fn portable_alternate(
    doc: &Document,
    default: &Dictionary,
    mut value: Dictionary,
    ids: &[ObjectId],
) -> Result<Dictionary> {
    for key in [b"Order".as_slice(), b"RBGroups", b"Locked"] {
        if !value.has(key) {
            if let Ok(v) = default.get(key) {
                value.set(key.to_vec(), v.clone());
            }
        }
    }
    if value.get(b"BaseState").and_then(Object::as_name).ok() == Some(b"Unchanged") {
        let previous = crate::layer_tools::states(doc, default, ids, None)?;
        let states = crate::layer_tools::states(doc, &value, ids, Some(&previous))?;
        value.set("BaseState", Object::Name(b"ON".to_vec()));
        value.remove(b"ON");
        value.set("OFF", refs(ids.iter().copied().filter(|id| !states[id])));
    }
    Ok(value)
}

/// Merge only OCGs included by a resource-copy map. With `None`, source objects
/// have already been renumbered and installed in the destination (page merge).
/// Existing destination OCGs keep their state and identity.
pub(crate) fn merge(
    destination: &mut Document,
    source: &Document,
    remap: Option<&HashMap<ObjectId, ObjectId>>,
) -> Result<()> {
    let source_props = properties(source)?;
    let copied_ocgs = remap
        .map(|ids| {
            ids.keys()
                .filter(|id| {
                    source.get_dictionary(**id).is_ok_and(|d| {
                        d.get(b"Type").and_then(Object::as_name).ok() == Some(b"OCG")
                    })
                })
                .copied()
                .collect::<HashSet<_>>()
        })
        .unwrap_or_default();
    let Some(source_props) = source_props else {
        return if copied_ocgs.is_empty() {
            Ok(())
        } else {
            Err(invalid(
                "copied OCGs lack source OCProperties visibility state",
            ))
        };
    };
    let source_ids = groups(source, &source_props)?;
    let all: HashSet<_> = source_ids.iter().copied().collect();
    if !copied_ocgs.is_subset(&all) {
        return Err(invalid(
            "copied optional-content group is absent from source catalog",
        ));
    }
    let mut destination_props = properties(destination)?.unwrap_or_default();
    let destination_ids = if destination_props.has(b"OCGs") {
        groups(destination, &destination_props)?
    } else {
        vec![]
    };
    let existing: HashSet<_> = destination_ids.iter().copied().collect();
    let map = source_ids
        .iter()
        .filter_map(|id| {
            let mapped = remap.map_or(Some(*id), |map| map.get(id).copied())?;
            (!existing.contains(&mapped)).then_some((*id, mapped))
        })
        .collect::<HashMap<_, _>>();
    if map.is_empty() {
        return Ok(());
    }
    if destination_ids.len().saturating_add(map.len()) > MAX_GROUPS {
        return Err(PdfError::Limit(
            "combined optional-content group count".into(),
        ));
    }
    for id in map.values() {
        if destination.get_dictionary(*id)?.get(b"Type")?.as_name()? != b"OCG" {
            return Err(invalid("copied optional-content group mapping is invalid"));
        }
    }
    let source_config = config(source, &source_props)?;
    let destination_config = config(destination, &destination_props)?;
    let combined = compose_configuration(
        destination,
        source,
        &source_config,
        destination_config.clone(),
        &source_ids,
        &destination_ids,
        &map,
    )?;
    let mut alternatives = Vec::new();
    for alternative in alternate_configurations(destination, &destination_props)? {
        let alternative = portable_alternate(
            destination,
            &destination_config,
            alternative,
            &destination_ids,
        )?;
        alternatives.push(compose_configuration(
            destination,
            source,
            &source_config,
            alternative,
            &source_ids,
            &destination_ids,
            &map,
        )?);
    }
    for alternative in alternate_configurations(source, &source_props)? {
        let alternative = portable_alternate(source, &source_config, alternative, &source_ids)?;
        let mut combined_alternative = compose_configuration(
            destination,
            source,
            &alternative,
            destination_config.clone(),
            &source_ids,
            &destination_ids,
            &map,
        )?;
        // A source presentation changes its own groups while retaining the
        // destination opening presentation. Existing destination presentations
        // similarly retain the imported groups' opening state.
        for key in [b"Name".as_slice(), b"Creator"] {
            if let Ok(value) = alternative.get(key) {
                combined_alternative.set(
                    key.to_vec(),
                    config_value(source, value, &all, &map, &mut Budget::default(), 0)?,
                );
            }
        }
        alternatives.push(combined_alternative);
    }
    if alternatives.len() > 1_000 {
        return Err(PdfError::Limit(
            "combined optional-content configurations".into(),
        ));
    }
    if !alternatives.is_empty() {
        destination_props.set(
            "Configs",
            Object::Array(alternatives.into_iter().map(Object::Dictionary).collect()),
        );
    }
    let destination_config = combined;
    destination_props.set(
        "OCGs",
        refs(
            destination_ids
                .into_iter()
                .chain(source_ids.iter().filter_map(|id| map.get(id).copied())),
        ),
    );
    destination_props.set("D", destination_config);
    destination
        .catalog_mut()?
        .set("OCProperties", destination_props);
    util::ensure_version(destination, "1.5");
    Ok(())
}

/// Return OCG/OCMD identity closures so same-document page duplication can keep
/// original layer identities instead of cloning groups and changing visibility.
pub(crate) fn catalog_object_ids(doc: &Document) -> Result<HashSet<ObjectId>> {
    fn visit(
        doc: &Document,
        value: &Object,
        found: &mut HashSet<ObjectId>,
        budget: &mut Budget,
        depth: usize,
    ) -> Result<()> {
        budget.visit(depth)?;
        match value {
            Object::Reference(id) => {
                if found.insert(*id) {
                    visit(doc, doc.get_object(*id)?, found, budget, depth + 1)?;
                }
            }
            Object::Dictionary(dict) => {
                let kind = dict.get(b"Type").and_then(Object::as_name).unwrap_or(b"");
                if matches!(
                    kind,
                    b"Catalog"
                        | b"Pages"
                        | b"Page"
                        | b"Annot"
                        | b"Action"
                        | b"Filespec"
                        | b"EmbeddedFile"
                ) || dict.has(b"S")
                {
                    return Err(invalid(
                        "optional-content resource closure reaches document structure or actions",
                    ));
                }
                for (_, value) in dict.iter() {
                    visit(doc, value, found, budget, depth + 1)?;
                }
            }
            Object::Array(values) => {
                for value in values {
                    visit(doc, value, found, budget, depth + 1)?;
                }
            }
            Object::Stream(_) => {
                return Err(invalid(
                    "optional-content identity closure contains a stream",
                ))
            }
            _ => {}
        }
        Ok(())
    }
    let mut found = HashSet::new();
    let mut budget = Budget::default();
    for (id, object) in &doc.objects {
        if object.as_dict().is_ok_and(|dict| {
            matches!(
                dict.get(b"Type").and_then(Object::as_name).unwrap_or(b""),
                b"OCG" | b"OCMD"
            )
        }) {
            visit(doc, &Object::Reference(*id), &mut found, &mut budget, 0)?;
        }
    }
    Ok(found)
}
