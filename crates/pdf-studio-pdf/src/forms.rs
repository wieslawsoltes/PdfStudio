use crate::{
    annotations::text_appearance, error::invalid, font::FontState, util, ChoiceOption, EditOutcome,
    FieldInfo, FieldValue, NewField, NewFieldKind, PdfError, Result, WidgetInfo,
};
use lopdf::{
    content::{Content, Operation},
    dictionary, Dictionary, Document, Object, ObjectId, Stream,
};
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
pub(crate) struct Field {
    pub(crate) id: ObjectId,
    pub(crate) name: String,
    pub(crate) inherited: Dictionary,
    pub(crate) widgets: Vec<ObjectId>,
}

pub(crate) fn has_xfa(doc: &Document) -> bool {
    doc.catalog()
        .ok()
        .and_then(|catalog| catalog.get(b"AcroForm").ok())
        .and_then(|value| util::dict(doc, value).ok())
        .is_some_and(|form| form.has(b"XFA"))
}

pub(crate) fn fields(doc: &Document) -> Result<Vec<Field>> {
    fn visit(
        doc: &Document,
        id: ObjectId,
        prefix: &str,
        inherited: &Dictionary,
        depth: usize,
        seen: &mut HashSet<ObjectId>,
        output: &mut Vec<Field>,
    ) -> Result<()> {
        if depth >= util::MAX_DEPTH || !seen.insert(id) {
            return Err(invalid(
                "form field hierarchy contains a cycle, duplicate, or excessive nesting",
            ));
        }
        let node = doc.get_dictionary(id)?;
        let partial = util::dict_text(doc, node, b"T").unwrap_or_default();
        let name = match (prefix.is_empty(), partial.is_empty()) {
            (true, _) => partial,
            (_, true) => prefix.into(),
            _ => format!("{prefix}.{partial}"),
        };
        let mut effective = inherited.clone();
        for key in [
            b"FT".as_slice(),
            b"Ff",
            b"V",
            b"DV",
            b"DA",
            b"Q",
            b"Opt",
            b"MaxLen",
        ] {
            if let Ok(value) = node.get(key) {
                effective.set(key.to_vec(), value.clone());
            }
        }
        let kids = match node.get(b"Kids") {
            Ok(value) => util::resolve(doc, value)?.as_array()?.clone(),
            Err(_) => vec![],
        };
        let mut child_fields = vec![];
        let mut widgets = vec![];
        for kid in kids {
            let kid_id = kid.as_reference()?;
            let child = doc.get_dictionary(kid_id)?;
            if child.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Widget")
                && !child.has(b"T")
            {
                if !seen.insert(kid_id) {
                    return Err(invalid("form widget is shared by several fields"));
                }
                widgets.push(kid_id);
            } else {
                child_fields.push(kid_id);
            }
        }
        if child_fields.is_empty() {
            if node.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Widget") {
                widgets.push(id);
            }
            output.push(Field {
                id,
                name,
                inherited: effective,
                widgets,
            });
        } else {
            if !widgets.is_empty() {
                return Err(invalid(
                    "field hierarchy mixes widget children and field children",
                ));
            }
            for child in child_fields {
                visit(doc, child, &name, &effective, depth + 1, seen, output)?;
            }
        }
        Ok(())
    }
    let form = match doc.catalog()?.get(b"AcroForm") {
        Ok(value) => util::dict(doc, value)?,
        Err(_) => return Ok(vec![]),
    };
    let roots = match form.get(b"Fields") {
        Ok(value) => util::resolve(doc, value)?.as_array()?,
        Err(_) => return Ok(vec![]),
    };
    let mut defaults = Dictionary::new();
    for key in [b"DA".as_slice(), b"Q"] {
        if let Ok(value) = form.get(key) {
            defaults.set(key.to_vec(), value.clone());
        }
    }
    let mut output = vec![];
    let mut seen = HashSet::new();
    for root in roots {
        visit(
            doc,
            root.as_reference()?,
            "",
            &defaults,
            0,
            &mut seen,
            &mut output,
        )?;
    }
    Ok(output)
}

pub(crate) fn field_type(field: &Field) -> String {
    field
        .inherited
        .get(b"FT")
        .ok()
        .and_then(util::name)
        .unwrap_or_else(|| "Unknown".into())
}
pub(crate) fn flags(field: &Field) -> i64 {
    field
        .inherited
        .get(b"Ff")
        .and_then(Object::as_i64)
        .unwrap_or(0)
}

fn options(doc: &Document, field: &Field) -> Result<Vec<ChoiceOption>> {
    let entries = match field.inherited.get(b"Opt") {
        Ok(value) => util::resolve(doc, value)?.as_array()?,
        Err(_) => return Ok(vec![]),
    };
    entries
        .iter()
        .map(|value| {
            let value = util::resolve(doc, value)?;
            if let Ok(pair) = value.as_array() {
                if pair.len() != 2 {
                    return Err(invalid(
                        "choice option pair must contain export and display values",
                    ));
                }
                Ok(ChoiceOption {
                    export: util::text(doc, &pair[0])
                        .ok_or_else(|| invalid("choice export value must be a text string"))?,
                    display: util::text(doc, &pair[1])
                        .ok_or_else(|| invalid("choice display value must be a text string"))?,
                })
            } else {
                let text = util::text(doc, value)
                    .ok_or_else(|| invalid("choice option must be a text string or pair"))?;
                Ok(ChoiceOption {
                    export: text.clone(),
                    display: text,
                })
            }
        })
        .collect()
}

fn appearance_states(doc: &Document, id: ObjectId) -> Vec<String> {
    let Some(states) = doc
        .get_dictionary(id)
        .ok()
        .and_then(|node| node.get(b"AP").ok())
        .and_then(|value| util::dict(doc, value).ok())
        .and_then(|appearance| appearance.get(b"N").ok())
        .and_then(|value| util::dict(doc, value).ok())
    else {
        return vec![];
    };
    states
        .iter()
        .map(|(name, _)| String::from_utf8_lossy(name).into_owned())
        .collect()
}

pub(crate) fn value(doc: &Document, field: &Field) -> Result<FieldValue> {
    // ISO 32000-1, Table 228: password values are transient input. Do not
    // publish a malformed source file's stored password through inspectors.
    if field_type(field) == "Tx" && flags(field) & (1 << 13) != 0 {
        return Ok(FieldValue::Empty);
    }
    let value = match field.inherited.get(b"V") {
        Ok(value) => util::resolve(doc, value)?,
        Err(_) => return Ok(FieldValue::Empty),
    };
    match value {
        Object::Null => Ok(FieldValue::Empty),
        Object::Name(name) if field_type(field) == "Btn" && flags(field) & (1 << 15) == 0 => {
            Ok(FieldValue::Checked(name != b"Off"))
        }
        Object::Name(name) => Ok(FieldValue::Name(String::from_utf8_lossy(name).into_owned())),
        Object::String(..) => Ok(FieldValue::Text(util::text(doc, value).unwrap_or_default())),
        Object::Array(values) => Ok(FieldValue::Choices(
            values
                .iter()
                .map(|value| {
                    util::text(doc, value)
                        .ok_or_else(|| invalid("form value array must contain text strings"))
                })
                .collect::<Result<_>>()?,
        )),
        _ => Ok(FieldValue::Empty),
    }
}

pub(crate) fn has_password_values(doc: &Document, field: &Field) -> Result<bool> {
    for key in [b"V".as_slice(), b"DV"] {
        if let Ok(value) = field.inherited.get(key) {
            match util::resolve(doc, value)? {
                Object::Null => {}
                Object::String(value, _) if value.is_empty() => {}
                _ => return Ok(true),
            }
        }
    }
    if let Ok(value) = doc.get_dictionary(field.id)?.get(b"RV") {
        return Ok(match util::resolve(doc, value)? {
            Object::Null => false,
            Object::String(value, _) => !value.is_empty(),
            _ => true,
        });
    }
    Ok(false)
}

fn unsupported(field: &Field, xfa: bool) -> Option<String> {
    let kind = field_type(field);
    let flags = flags(field);
    if xfa {
        Some("XFA form synchronization is not supported".into())
    } else if flags & 1 != 0 {
        Some("field is read-only".into())
    } else if field.name.is_empty() {
        Some("field has no fully qualified name".into())
    } else if kind == "Sig" {
        Some("signature fields require the signing API".into())
    } else if kind == "Btn" && flags & (1 << 16) != 0 {
        Some("push-button action editing is not supported".into())
    } else if kind == "Tx" && flags & (1 << 24) != 0 {
        Some("comb text layout is not supported".into())
    } else if !matches!(kind.as_str(), "Tx" | "Btn" | "Ch") {
        Some(format!("unsupported field type {kind}"))
    } else {
        None
    }
}

pub(crate) fn inspect(doc: &Document, page_limit: usize) -> Result<Vec<FieldInfo>> {
    let pages = crate::pages::list(doc, page_limit)?;
    let mut widget_pages = HashMap::new();
    for (index, &page) in pages.iter().enumerate() {
        for entry in util::annotations(doc, page)? {
            if let Ok(id) = entry.as_reference() {
                widget_pages.insert(id, index);
            }
        }
    }
    let xfa = has_xfa(doc);
    let fields = fields(doc)?;
    let mut names = HashMap::new();
    for field in &fields {
        *names.entry(field.name.clone()).or_insert(0) += 1;
    }
    fields
        .iter()
        .map(|field| {
            let widgets = field
                .widgets
                .iter()
                .map(|&id| {
                    let node = doc.get_dictionary(id)?;
                    Ok(WidgetInfo {
                        object_id: id.into(),
                        page: widget_pages.get(&id).copied(),
                        rect: node.get(b"Rect").ok().and_then(|v| util::rect(doc, v).ok()),
                        appearance_states: appearance_states(doc, id),
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            let reason = if names.get(&field.name).copied().unwrap_or(0) > 1 {
                Some("duplicate fully qualified field name".into())
            } else {
                unsupported(field, xfa)
            };
            Ok(FieldInfo {
                name: field.name.clone(),
                object_id: field.id.into(),
                field_type: field_type(field),
                flags: flags(field),
                read_only: flags(field) & 1 != 0,
                required: flags(field) & 2 != 0,
                value: value(doc, field)?,
                options: options(doc, field)?,
                widgets,
                editable: reason.is_none(),
                unsupported_reason: reason,
            })
        })
        .collect()
}

fn default_size(field: &Field) -> f32 {
    field
        .inherited
        .get(b"DA")
        .and_then(Object::as_str)
        .ok()
        .filter(|data| data.len() < 16_384)
        .and_then(|data| Content::decode(data).ok())
        .and_then(|content| {
            content
                .operations
                .into_iter()
                .rev()
                .find(|op| op.operator == "Tf")
        })
        .and_then(|op| {
            op.operands
                .get(1)
                .and_then(|value| util::number(value).ok())
        })
        .filter(|size| (0.0..=1000.).contains(size))
        .unwrap_or(12.)
}

fn default_color(field: &Field) -> [f32; 3] {
    let Some(content) = field
        .inherited
        .get(b"DA")
        .and_then(Object::as_str)
        .ok()
        .filter(|bytes| bytes.len() < 16_384)
        .and_then(|bytes| Content::decode(bytes).ok())
    else {
        return [0., 0., 0.];
    };
    for op in content.operations.iter().rev() {
        let values = op
            .operands
            .iter()
            .map(util::number)
            .collect::<Result<Vec<_>>>();
        if let Ok(values) = values {
            let color = match (op.operator.as_str(), values.as_slice()) {
                ("g", [gray]) => [*gray; 3],
                ("rg", [r, g, b]) => [*r, *g, *b],
                ("k", [c, m, y, k]) => [
                    1. - (c + k).min(1.),
                    1. - (m + k).min(1.),
                    1. - (y + k).min(1.),
                ],
                _ => continue,
            };
            if util::validate_color(color).is_ok() {
                return color;
            }
        }
    }
    [0., 0., 0.]
}

fn alignment(field: &Field) -> i64 {
    field
        .inherited
        .get(b"Q")
        .and_then(Object::as_i64)
        .unwrap_or(0)
}

pub(crate) fn set_value(
    doc: &mut Document,
    fonts: &mut FontState,
    name: &str,
    new_value: &FieldValue,
    _page_limit: usize,
) -> Result<EditOutcome> {
    util::validate_text(name)?;
    let matches = fields(doc)?
        .into_iter()
        .filter(|field| field.name == name)
        .collect::<Vec<_>>();
    if matches.is_empty() {
        return Err(PdfError::NotFound(format!("field {name}")));
    }
    if matches.len() != 1 {
        return Err(PdfError::Conflict(format!(
            "field name {name} is ambiguous"
        )));
    }
    let field = &matches[0];
    if let Some(reason) = unsupported(field, has_xfa(doc)) {
        return Err(PdfError::Unsupported(reason));
    }
    let flags = flags(field);
    match field_type(field).as_str() {
        "Tx" => {
            let text = match new_value {
                FieldValue::Text(text) => text.as_str(),
                FieldValue::Empty => "",
                _ => return Err(invalid("text fields require a text value")),
            };
            util::validate_text(text)?;
            let password = flags & (1 << 13) != 0;
            if password && !text.is_empty() {
                return Err(PdfError::Unsupported("password field values are transient input and cannot be stored in a PDF; only clearing the field is supported".into()));
            }
            if let Ok(max) = field.inherited.get(b"MaxLen").and_then(Object::as_i64) {
                if max >= 0 && text.chars().count() > max as usize {
                    return Err(invalid("field value exceeds MaxLen"));
                }
            }
            let display = text;
            for &widget in &field.widgets {
                set_text_appearance(
                    doc,
                    fonts,
                    widget,
                    display,
                    default_size(field),
                    flags & (1 << 12) != 0,
                    default_color(field),
                    alignment(field),
                )?;
            }
            let node = doc.get_dictionary_mut(field.id)?;
            if password {
                node.remove(b"V");
                node.remove(b"DV");
            } else {
                node.set("V", lopdf::text_string(text));
            }
            node.remove(b"RV");
            if password {
                let cleared = fields(doc)?
                    .into_iter()
                    .find(|candidate| candidate.id == field.id)
                    .ok_or_else(|| invalid("cleared password field disappeared"))?;
                if has_password_values(doc, &cleared)? {
                    return Err(PdfError::Unsupported("password values are inherited from a shared parent; clear those parent values before editing this field".into()));
                }
            }
        }
        "Ch" => {
            let selected = match new_value {
                FieldValue::Choices(values) => values.clone(),
                FieldValue::Text(text) => vec![text.clone()],
                FieldValue::Empty => vec![],
                _ => return Err(invalid("choice fields require text or a choices array")),
            };
            let multi = flags & (1 << 21) != 0;
            if !multi && selected.len() > 1 {
                return Err(invalid("field does not permit multiple selections"));
            }
            if selected.iter().collect::<HashSet<_>>().len() != selected.len() {
                return Err(invalid("choice selection contains duplicates"));
            }
            let opts = options(doc, field)?;
            let editable_combo = flags & (1 << 17) != 0 && flags & (1 << 18) != 0;
            let mut positions = vec![];
            let mut displays = vec![];
            for text in &selected {
                util::validate_text(text)?;
                if let Some((index, option)) = opts
                    .iter()
                    .enumerate()
                    .find(|(_, option)| &option.export == text)
                {
                    positions.push(index);
                    displays.push(option.display.clone());
                } else if editable_combo {
                    displays.push(text.clone());
                } else {
                    return Err(invalid(format!("'{text}' is not an allowed export value")));
                }
            }
            for &widget in &field.widgets {
                set_text_appearance(
                    doc,
                    fonts,
                    widget,
                    &displays.join("\n"),
                    default_size(field),
                    multi,
                    default_color(field),
                    alignment(field),
                )?;
            }
            let node = doc.get_dictionary_mut(field.id)?;
            if selected.is_empty() {
                node.remove(b"V");
                node.remove(b"I");
            } else {
                node.set(
                    "V",
                    if multi {
                        Object::Array(
                            selected
                                .iter()
                                .map(|text| lopdf::text_string(text))
                                .collect(),
                        )
                    } else {
                        lopdf::text_string(&selected[0])
                    },
                );
                positions.sort_unstable();
                if multi || !editable_combo {
                    node.set(
                        "I",
                        positions
                            .iter()
                            .map(|&position| Object::Integer(position as i64))
                            .collect::<Vec<_>>(),
                    );
                } else {
                    node.remove(b"I");
                }
            }
        }
        "Btn" => {
            let radio = flags & (1 << 15) != 0;
            let mut widget_states = field
                .widgets
                .iter()
                .map(|&widget| (widget, appearance_states(doc, widget)))
                .collect::<Vec<_>>();
            if widget_states.is_empty() {
                return Err(PdfError::Unsupported(
                    "button field has no widget appearance".into(),
                ));
            }
            if !radio {
                for (widget, states) in &mut widget_states {
                    if !states.iter().any(|s| s != "Off") || !states.iter().any(|s| s == "Off") {
                        checkbox_appearances(doc, *widget, "Yes")?;
                        *states = vec!["Off".into(), "Yes".into()];
                    }
                }
            }
            let desired = match new_value {
                FieldValue::Empty | FieldValue::Checked(false) => "Off".into(),
                FieldValue::Checked(true) if !radio => widget_states[0].1.iter().find(|s| s.as_str() != "Off").cloned().ok_or_else(|| invalid("checkbox has no on appearance"))?,
                FieldValue::Name(name) => name.clone(),
                _ => return Err(invalid("radio buttons require an appearance-state name; checkboxes accept checked or a state name")),
            };
            if desired == "Off" && radio && flags & (1 << 14) != 0 {
                return Err(invalid("radio field prohibits toggling off"));
            }
            if desired != "Off"
                && !widget_states
                    .iter()
                    .any(|(_, states)| states.contains(&desired))
            {
                return Err(invalid(
                    "button value does not match an available appearance state",
                ));
            }
            let mut activated = false;
            for (widget, states) in widget_states {
                if !states.iter().any(|state| state == "Off") {
                    return Err(PdfError::Unsupported(
                        "radio widget has no Off appearance".into(),
                    ));
                }
                let on = desired != "Off"
                    && states.contains(&desired)
                    && (!radio || !activated || flags & (1 << 25) != 0);
                let state = if on {
                    activated = true;
                    &desired
                } else {
                    "Off"
                };
                doc.get_dictionary_mut(widget)?
                    .set("AS", Object::Name(state.as_bytes().to_vec()));
            }
            doc.get_dictionary_mut(field.id)?
                .set("V", Object::Name(desired.into_bytes()));
        }
        _ => unreachable!("unsupported types were rejected"),
    }
    let mut warnings = vec![];
    let form_object = doc.catalog()?.get(b"AcroForm")?.clone();
    let mut form = util::dict(doc, &form_object)?.clone();
    if form
        .get(b"NeedAppearances")
        .and_then(Object::as_bool)
        .unwrap_or(false)
    {
        let all_have_appearances =
            fields(doc)?
                .iter()
                .flat_map(|field| &field.widgets)
                .all(|&widget| {
                    doc.get_dictionary(widget)
                        .ok()
                        .and_then(|widget| widget.get(b"AP").ok())
                        .and_then(|value| util::dict(doc, value).ok())
                        .is_some_and(|appearance| appearance.has(b"N"))
                });
        if all_have_appearances {
            form.set("NeedAppearances", false);
            let id = match form_object.as_reference() {
                Ok(id) => {
                    doc.objects.insert(id, form.into());
                    id
                }
                Err(_) => doc.add_object(form),
            };
            doc.catalog_mut()?.set("AcroForm", id);
        } else {
            warnings.push("Other form widgets lack appearances; the existing NeedAppearances request is retained for those widgets.".into());
        }
    }
    if doc.get_dictionary(field.id)?.has(b"AA")
        || doc
            .catalog()?
            .get(b"AcroForm")
            .ok()
            .and_then(|value| util::dict(doc, value).ok())
            .is_some_and(|form| form.has(b"CO"))
    {
        warnings.push("Form actions and calculation-order entries are preserved; document JavaScript is not executed.".into());
    }
    Ok(EditOutcome {
        object_ids: vec![],
        object_id: Some(field.id.into()),
        warnings,
    })
}

fn widget_rect(doc: &Document, widget: ObjectId) -> Result<crate::Rect> {
    let node = doc.get_dictionary(widget)?;
    if let Ok(mk) = node.get(b"MK") {
        if util::dict(doc, mk)?
            .get(b"R")
            .and_then(Object::as_i64)
            .unwrap_or(0)
            .rem_euclid(360)
            != 0
        {
            return Err(PdfError::Unsupported(
                "regenerating rotated widget appearances is not yet supported".into(),
            ));
        }
    }
    util::rect(doc, node.get(b"Rect")?)
}

fn set_text_appearance(
    doc: &mut Document,
    fonts: &mut FontState,
    widget: ObjectId,
    text: &str,
    size: f32,
    multiline: bool,
    color: [f32; 3],
    alignment: i64,
) -> Result<()> {
    let bounds = widget_rect(doc, widget)?;
    let width = bounds[2] - bounds[0];
    let height = bounds[3] - bounds[1];
    let (font, text_ops) = text_appearance(
        doc, fonts, text, width, height, size, color, multiline, alignment,
    )?;
    let node = doc.get_dictionary(widget)?;
    let characteristics = node
        .get(b"MK")
        .ok()
        .map(|value| util::dict(doc, value))
        .transpose()?;
    let mut operations = vec![Operation::new("q", vec![])];
    let color_operator = |value: &Object, stroke: bool| -> Result<Operation> {
        let numbers = util::resolve(doc, value)?
            .as_array()?
            .iter()
            .map(util::number)
            .collect::<Result<Vec<_>>>()?;
        if numbers.iter().any(|value| !(0.0..=1.0).contains(value)) {
            return Err(invalid("widget color channels are out of range"));
        }
        let operator = match (numbers.len(), stroke) {
            (1, false) => "g",
            (1, true) => "G",
            (3, false) => "rg",
            (3, true) => "RG",
            (4, false) => "k",
            (4, true) => "K",
            _ => {
                return Err(invalid(
                    "widget color must have one, three, or four channels",
                ))
            }
        };
        Ok(Operation::new(
            operator,
            numbers.into_iter().map(Object::Real).collect(),
        ))
    };
    if let Some(background) = characteristics.and_then(|dict| dict.get(b"BG").ok()) {
        if !util::resolve(doc, background)?.as_array()?.is_empty() {
            operations.push(color_operator(background, false)?);
            operations.push(Operation::new(
                "re",
                vec![0.into(), 0.into(), width.into(), height.into()],
            ));
            operations.push(Operation::new("f", vec![]));
        }
    }
    if let Some(border) = characteristics.and_then(|dict| dict.get(b"BC").ok()) {
        if !util::resolve(doc, border)?.as_array()?.is_empty() {
            let border_style = node
                .get(b"BS")
                .ok()
                .map(|value| util::dict(doc, value))
                .transpose()?;
            let stroke = border_style
                .and_then(|style| style.get(b"W").ok())
                .map(util::number)
                .transpose()?
                .unwrap_or(1.);
            if !(0.0..=1000.).contains(&stroke) {
                return Err(invalid("widget border width is out of range"));
            }
            if stroke > 0. {
                operations.push(color_operator(border, true)?);
                operations.push(Operation::new("w", vec![stroke.into()]));
                if border_style
                    .and_then(|style| style.get(b"S").ok())
                    .and_then(util::name)
                    .as_deref()
                    == Some("D")
                {
                    let dash = border_style
                        .and_then(|style| style.get(b"D").ok())
                        .cloned()
                        .unwrap_or_else(|| Object::Array(vec![3.into()]));
                    operations.push(Operation::new("d", vec![dash, 0.into()]));
                }
                operations.push(Operation::new(
                    "re",
                    vec![
                        (stroke / 2.).into(),
                        (stroke / 2.).into(),
                        (width - stroke).max(0.).into(),
                        (height - stroke).max(0.).into(),
                    ],
                ));
                operations.push(Operation::new("S", vec![]));
            }
        }
    }
    operations.extend(text_ops);
    operations.push(Operation::new("Q", vec![]));
    let appearance = doc.add_object(Stream::new(dictionary! {
        "Type" => "XObject", "Subtype" => "Form", "FormType" => 1,
        "BBox" => util::array(&[0.,0.,width,height]), "Resources" => dictionary! { "Font" => dictionary! { "F0" => font } },
    }, Content { operations }.encode()?));
    let widget = doc.get_dictionary_mut(widget)?;
    widget.set("AP", dictionary! { "N" => appearance });
    widget.remove(b"AS");
    Ok(())
}

fn checkbox_appearances(doc: &mut Document, widget: ObjectId, on_name: &str) -> Result<()> {
    let bounds = widget_rect(doc, widget)?;
    let width = bounds[2] - bounds[0];
    let height = bounds[3] - bounds[1];
    let mut states = Dictionary::new();
    for checked in [false, true] {
        let mut operations = vec![
            Operation::new("q", vec![]),
            Operation::new("rg", vec![1.into(), 1.into(), 1.into()]),
            Operation::new("re", vec![0.into(), 0.into(), width.into(), height.into()]),
            Operation::new("f", vec![]),
            Operation::new("RG", vec![0.into(), 0.into(), 0.into()]),
            Operation::new("w", vec![1.into()]),
            Operation::new(
                "re",
                vec![
                    0.5f32.into(),
                    0.5f32.into(),
                    (width - 1.).into(),
                    (height - 1.).into(),
                ],
            ),
            Operation::new("S", vec![]),
        ];
        if checked {
            operations.push(Operation::new(
                "w",
                vec![(width.min(height) * 0.12).max(1.).into()],
            ));
            operations.push(Operation::new(
                "m",
                vec![(width * 0.2).into(), (height * 0.5).into()],
            ));
            operations.push(Operation::new(
                "l",
                vec![(width * 0.43).into(), (height * 0.25).into()],
            ));
            operations.push(Operation::new(
                "l",
                vec![(width * 0.82).into(), (height * 0.8).into()],
            ));
            operations.push(Operation::new("S", vec![]));
        }
        operations.push(Operation::new("Q", vec![]));
        let appearance=doc.add_object(Stream::new(dictionary! { "Type"=>"XObject","Subtype"=>"Form","FormType"=>1,"BBox"=>util::array(&[0.,0.,width,height]),"Resources"=>Dictionary::new() },Content { operations }.encode()?));
        states.set(if checked { on_name } else { "Off" }, appearance);
    }
    doc.get_dictionary_mut(widget)?
        .set("AP", dictionary! { "N"=>states });
    Ok(())
}

pub(crate) fn add(
    doc: &mut Document,
    fonts: &mut FontState,
    page: ObjectId,
    field: &NewField,
    page_limit: usize,
) -> Result<EditOutcome> {
    if has_xfa(doc) {
        return Err(PdfError::Unsupported(
            "adding AcroForm fields to an XFA document requires synchronizing the XFA datasets"
                .into(),
        ));
    }
    util::validate_text(&field.name)?;
    util::validate_rect(field.rect)?;
    if field.name.is_empty() || field.name.contains('.') {
        return Err(invalid(
            "new fields need a nonempty partial name without periods",
        ));
    }
    if fields(doc)?
        .iter()
        .any(|existing| existing.name == field.name)
    {
        return Err(PdfError::Conflict("field name already exists".into()));
    }
    if !field.font_size.is_finite() || !(1.0..=1000.).contains(&field.font_size) {
        return Err(invalid("font size must be between 1 and 1000 points"));
    }
    let mut flags = i64::from(field.required) * 2;
    // ReadOnly is applied after the initial value so creation can reuse the same
    // validation/appearance path as an ordinary edit without bypassing it.
    let mut node = dictionary! {
        "Type"=>"Annot","Subtype"=>"Widget","P"=>page,"Rect"=>util::array(&field.rect),"F"=>4,
        "T"=>lopdf::text_string(&field.name),"DA"=>Object::string_literal(format!("/Helv {} Tf 0 g",field.font_size)),"Q"=>0,
        "MK"=>dictionary! {"BG"=>util::array(&[1.,1.,1.]),"BC"=>util::array(&[0.55,0.55,0.55])},
        "BS"=>dictionary! {"W"=>0.5f32,"S"=>"S"},
    };
    let value = match &field.kind {
        NewFieldKind::Text { multiline, value } => {
            node.set("FT", "Tx");
            if *multiline {
                flags |= 1 << 12;
            }
            FieldValue::Text(value.clone())
        }
        NewFieldKind::Checkbox { checked } => {
            node.set("FT", "Btn");
            FieldValue::Checked(*checked)
        }
        NewFieldKind::Choice {
            options,
            selected,
            multi_select,
            combo,
        } => {
            if options.is_empty() {
                return Err(invalid("choice field requires at least one option"));
            }
            let mut exports = HashSet::new();
            for option in options {
                util::validate_text(&option.export)?;
                util::validate_text(&option.display)?;
                if !exports.insert(&option.export) {
                    return Err(invalid("choice options require unique export values"));
                }
            }
            if *combo && *multi_select {
                return Err(invalid("combo boxes cannot allow multiple selections"));
            }
            node.set("FT", "Ch");
            if *multi_select {
                flags |= 1 << 21;
            }
            if *combo {
                flags |= 1 << 17;
            }
            node.set(
                "Opt",
                options
                    .iter()
                    .map(|option| {
                        Object::Array(vec![
                            lopdf::text_string(&option.export),
                            lopdf::text_string(&option.display),
                        ])
                    })
                    .collect::<Vec<_>>(),
            );
            FieldValue::Choices(selected.clone())
        }
    };
    node.set("Ff", flags);
    let id = doc.add_object(node);
    util::add_annotation_ref(doc, page, id)?;
    let (form_id, mut form) = match doc.catalog()?.get(b"AcroForm") {
        Ok(value) => (value.as_reference().ok(), util::dict(doc, value)?.clone()),
        Err(_) => (None, dictionary! { "NeedAppearances"=>false }),
    };
    let mut roots = match form.get(b"Fields") {
        Ok(value) => util::resolve(doc, value)?.as_array()?.clone(),
        Err(_) => vec![],
    };
    roots.push(id.into());
    form.set("Fields", roots);
    // DA's fallback font must exist in DR for third-party form editors, even
    // though the generated AP embeds an independent Unicode font when supplied.
    let mut resources = match form.get(b"DR") {
        Ok(value) => util::dict(doc, value)?.clone(),
        Err(_) => Dictionary::new(),
    };
    let mut fonts_dict = match resources.get(b"Font") {
        Ok(value) => util::dict(doc, value)?.clone(),
        Err(_) => Dictionary::new(),
    };
    if !fonts_dict.has(b"Helv") {
        let font=doc.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
        fonts_dict.set("Helv", font);
    }
    resources.set("Font", fonts_dict);
    form.set("DR", resources);
    let form_id = match form_id {
        Some(id) => {
            doc.objects.insert(id, form.into());
            id
        }
        None => doc.add_object(form),
    };
    doc.catalog_mut()?.set("AcroForm", form_id);
    let outcome = set_value(doc, fonts, &field.name, &value, page_limit)?;
    if field.read_only {
        doc.get_dictionary_mut(id)?.set("Ff", flags | 1);
    }
    Ok(outcome)
}

pub(crate) fn remove_page_widgets(
    doc: &mut Document,
    deleted_pages: &HashSet<ObjectId>,
) -> Result<()> {
    let mut removed = HashSet::new();
    for &page in deleted_pages {
        for object in util::annotations(doc, page)? {
            if let Ok(id) = object.as_reference() {
                if doc
                    .get_dictionary(id)?
                    .get(b"Subtype")
                    .and_then(Object::as_name)
                    .ok()
                    == Some(b"Widget")
                {
                    removed.insert(id);
                }
            }
        }
    }
    if removed.is_empty() {
        return Ok(());
    }
    fn retain(
        doc: &mut Document,
        id: ObjectId,
        removed: &mut HashSet<ObjectId>,
        seen: &mut HashSet<ObjectId>,
        depth: usize,
    ) -> Result<bool> {
        if depth >= util::MAX_DEPTH || !seen.insert(id) {
            return Err(invalid("cyclic form hierarchy during page deletion"));
        }
        if removed.contains(&id) {
            return Ok(false);
        }
        let node = doc.get_dictionary(id)?.clone();
        if let Ok(kids) = node.get(b"Kids") {
            let mut kept = vec![];
            for kid in util::resolve(doc, kids)?.as_array()?.clone() {
                let id = kid.as_reference()?;
                if retain(doc, id, removed, seen, depth + 1)? {
                    kept.push(kid);
                }
            }
            if kept.is_empty() {
                // A terminal field with separate widgets (and any now-empty
                // grouping ancestors) is pruned along with its last widget.
                // Calculation-order references must be pruned to those field
                // identities too, not only to the page's widget identities.
                removed.insert(id);
                return Ok(false);
            }
            doc.get_dictionary_mut(id)?.set("Kids", kept);
        }
        Ok(true)
    }
    let Some(form_object) = doc.catalog()?.get(b"AcroForm").ok().cloned() else {
        return Ok(());
    };
    let mut form = util::dict(doc, &form_object)?.clone();
    let roots = match form.get(b"Fields") {
        Ok(value) => util::resolve(doc, value)?.as_array()?.clone(),
        Err(_) => return Ok(()),
    };
    let mut kept = vec![];
    let mut seen = HashSet::new();
    for root in roots {
        if retain(doc, root.as_reference()?, &mut removed, &mut seen, 0)? {
            kept.push(root);
        }
    }
    form.set("Fields", kept);
    if let Ok(order) = form.get(b"CO") {
        let values = util::resolve(doc, order)?
            .as_array()?
            .iter()
            .filter(|value| !value.as_reference().is_ok_and(|id| removed.contains(&id)))
            .cloned()
            .collect::<Vec<_>>();
        form.set("CO", values);
    }
    let id = if let Ok(id) = form_object.as_reference() {
        doc.objects.insert(id, form.into());
        id
    } else {
        doc.add_object(form)
    };
    doc.catalog_mut()?.set("AcroForm", id);
    Ok(())
}
