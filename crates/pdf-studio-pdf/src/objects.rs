//! Occurrence-based content editing. Every mutation is made on PdfEditor's
//! transaction clone; neither shared resource dictionaries nor Form streams are
//! changed in place. The content interpreter computes geometry and state, while
//! edits retain the original operators and resource graph.
use crate::{
    content,
    error::invalid,
    font::{self, FontState},
    pages, util, Color, EditOutcome, ObjectCapabilities, ObjectEdit, ObjectOrder, ObjectTarget,
    PageObject, PdfError, Rect, Result,
};
use lopdf::{
    content::{Content, Operation},
    dictionary, Dictionary, Document, Object, ObjectId, Stream,
};
use std::collections::{BTreeSet, HashMap, HashSet};

type Matrix = [f32; 6];
const IDENTITY: Matrix = [1., 0., 0., 1., 0., 0.];
const MAX_PAINTS: usize = 20_000;
const MAX_FORM_DEPTH: usize = 24;
const MAX_COORD: f32 = 10_000_000.;
fn mul(a: Matrix, b: Matrix) -> Matrix {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}
fn inv(m: Matrix) -> Result<Matrix> {
    let [a, b, c, d, e, f] = m;
    let det = a * d - b * c;
    if !det.is_finite() || det.abs() < 1e-12 {
        return Err(PdfError::Unsupported(
            "singular object transformation".into(),
        ));
    }
    Ok([
        d / det,
        -b / det,
        -c / det,
        a / det,
        (c * f - d * e) / det,
        (b * e - a * f) / det,
    ])
}
fn valid_matrix(m: Matrix) -> Result<()> {
    if m.iter().any(|v| !v.is_finite() || v.abs() > MAX_COORD) {
        return Err(invalid("object matrix must contain finite bounded values"));
    }
    inv(m)?;
    Ok(())
}
fn point(m: Matrix, x: f32, y: f32) -> [f32; 2] {
    [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
}
fn bounds(m: Matrix, r: Rect) -> Rect {
    let points = [
        point(m, r[0], r[1]),
        point(m, r[2], r[1]),
        point(m, r[2], r[3]),
        point(m, r[0], r[3]),
    ];
    let mut b = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for p in points {
        include(&mut b, p);
    }
    b
}
fn include(b: &mut Rect, p: [f32; 2]) {
    b[0] = b[0].min(p[0]);
    b[1] = b[1].min(p[1]);
    b[2] = b[2].max(p[0]);
    b[3] = b[3].max(p[1]);
}
fn union(a: Option<Rect>, b: Rect) -> Option<Rect> {
    Some(if let Some(a) = a {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    } else {
        b
    })
}
fn intersect(a: Rect, b: Rect) -> Rect {
    [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]
}
fn nonempty(mut b: Rect) -> Rect {
    if b[0] >= b[2] {
        b[2] = b[0] + 0.01;
    }
    if b[1] >= b[3] {
        b[3] = b[1] + 0.01;
    }
    b
}
fn nums(op: &Operation, count: usize) -> Result<Vec<f32>> {
    if op.operands.len() != count {
        return Err(invalid(format!("{} expects {count} operands", op.operator)));
    }
    op.operands.iter().map(util::number).collect()
}
fn mat(op: &Operation) -> Result<Matrix> {
    Ok(nums(op, 6)?.try_into().unwrap())
}
fn op(name: &str) -> Operation {
    Operation::new(name, vec![])
}
fn number_op(name: &str, values: &[f32]) -> Operation {
    Operation::new(name, values.iter().copied().map(Object::Real).collect())
}
fn translate(x: f32, y: f32) -> Matrix {
    [1., 0., 0., 1., x, y]
}

#[derive(Clone)]
struct State {
    matrix: Matrix,
    fill: Option<Color>,
    stroke: Option<Color>,
    line: f32,
    opacity: f32,
    // Font selection is part of graphics state. Keep the selected font object,
    // since a called Form can omit or shadow the caller's resource name.
    font: Option<Object>,
    size: f32,
    char_space: f32,
    word_space: f32,
    hscale: f32,
    leading: f32,
    rise: f32,
    render: i32,
    text_matrix: Matrix,
    line_matrix: Matrix,
    clip: Option<Rect>,
    text_clip: bool,
    unsafe_op: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            matrix: IDENTITY,
            fill: Some([0., 0., 0.]),
            stroke: Some([0., 0., 0.]),
            line: 1.,
            opacity: 1.,
            font: None,
            size: 12.,
            char_space: 0.,
            word_space: 0.,
            hscale: 1.,
            leading: 0.,
            rise: 0.,
            render: 0,
            text_matrix: IDENTITY,
            line_matrix: IDENTITY,
            clip: None,
            text_clip: false,
            unsafe_op: false,
        }
    }
}
#[derive(Clone)]
struct TextData {
    entry: Matrix,
    text: String,
    bounds: Option<Rect>,
    first: Option<Matrix>,
    first_size: Option<f32>,
    clipping: bool,
    paint: bool,
    uncertain: bool,
}
#[derive(Clone)]
struct Node {
    info: PageObject,
    path: Vec<usize>,
    start: usize,
    end: usize,
    state: State,
    marker: Option<String>,
    text: Option<TextData>,
    clipped_path: bool,
}
struct Scope {
    ancestry: u64,
    initial: State,
    ops: Vec<Operation>,
    resources: Dictionary,
    base: Matrix,
    clip: Option<Rect>,
    parent: Option<String>,
    path: Vec<usize>,
}
struct Scan {
    nodes: Vec<Node>,
    // The renderer's initial page clip bounds unbounded shading only. Keep it
    // separate from explicit object clipping so off-page objects retain their
    // full editing geometry when moved partly outside the displayed CropBox.
    page_clip: Rect,
    decoded: usize,
    forms: HashSet<ObjectId>,
    hashes: HashMap<ObjectId, u64>,
    hashed_bytes: usize,
    limit: usize,
}

// Deterministic fingerprint includes the encoded owner stream, its resource
// graph and the effective graphics state. A stale index can never edit a newly
// shifted occurrence just because it happens to have the same kind or bounds.
struct Hash(u64);
impl Hash {
    fn add(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= *b as u64;
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
}
fn hash_obj(
    doc: &Document,
    obj: &Object,
    h: &mut Hash,
    seen: &mut HashSet<ObjectId>,
    depth: usize,
    memo: &mut HashMap<ObjectId, u64>,
    budget: &mut usize,
    limit: usize,
) -> Result<()> {
    *budget = budget
        .checked_add(1)
        .ok_or_else(|| PdfError::Limit("resource fingerprint work".into()))?;
    if *budget > limit {
        return Err(PdfError::Limit("resource fingerprint work".into()));
    }
    if depth > util::MAX_DEPTH {
        return Err(invalid("resource reference nesting is too deep"));
    }
    match obj {
        Object::Null => h.add(b"null"),
        Object::Boolean(v) => h.add(&[*v as u8]),
        Object::Integer(v) => h.add(&v.to_le_bytes()),
        Object::Real(v) => h.add(&v.to_le_bytes()),
        Object::Name(v) | Object::String(v, _) => {
            *budget = budget.saturating_add(v.len());
            if *budget > limit {
                return Err(PdfError::Limit("resource fingerprint work".into()));
            }
            h.add(&(v.len() as u64).to_le_bytes());
            h.add(v);
        }
        Object::Array(v) => {
            for x in v {
                hash_obj(doc, x, h, seen, depth + 1, memo, budget, limit)?;
            }
        }
        Object::Dictionary(d) => {
            for (k, v) in d.iter() {
                h.add(k);
                hash_obj(doc, v, h, seen, depth + 1, memo, budget, limit)?;
            }
        }
        Object::Stream(s) => {
            hash_obj(
                doc,
                &Object::Dictionary(s.dict.clone()),
                h,
                seen,
                depth + 1,
                memo,
                budget,
                limit,
            )?;
            *budget = budget.saturating_add(s.content.len());
            if *budget > limit {
                return Err(PdfError::Limit("resource fingerprint bytes".into()));
            }
            h.add(&s.content);
        }
        Object::Reference(id) => {
            h.add(&id.0.to_le_bytes());
            h.add(&id.1.to_le_bytes());
            if let Some(value) = memo.get(id) {
                h.add(&value.to_le_bytes());
            } else if seen.insert(*id) {
                if seen.len() > 100_000 {
                    return Err(PdfError::Limit("object resource graph".into()));
                }
                let mut child = Hash(0xcbf29ce484222325);
                hash_obj(
                    doc,
                    doc.get_object(*id)?,
                    &mut child,
                    seen,
                    depth + 1,
                    memo,
                    budget,
                    limit,
                )?;
                memo.insert(*id, child.0);
                h.add(&child.0.to_le_bytes());
            }
        }
    }
    Ok(())
}
fn resource_hash(doc: &Document, res: &Dictionary, scan: &mut Scan) -> Result<u64> {
    let mut h = Hash(0xcbf29ce484222325);
    hash_obj(
        doc,
        &Object::Dictionary(res.clone()),
        &mut h,
        &mut HashSet::new(),
        0,
        &mut scan.hashes,
        &mut scan.hashed_bytes,
        scan.limit.saturating_mul(16),
    )?;
    Ok(h.0)
}
fn fingerprint(scope_hash: u64, state: &State, start: usize, end: usize) -> Result<String> {
    let mut h = Hash(scope_hash);
    h.add(&(start as u64).to_le_bytes());
    h.add(&(end as u64).to_le_bytes());
    for n in state.matrix {
        h.add(&n.to_le_bytes());
    }
    Ok(format!("{:016x}", h.0))
}

pub(crate) fn inspect(doc: &Document, page: ObjectId, limit: usize) -> Result<Vec<PageObject>> {
    Ok(scan(doc, page, limit)?
        .nodes
        .into_iter()
        .map(|n| n.info)
        .collect())
}
fn scan(doc: &Document, page: ObjectId, limit: usize) -> Result<Scan> {
    let content = content::decode(doc, page, limit)?;
    let decoded = Content {
        operations: content.operations.clone(),
    }
    .encode()?
    .len();
    let mut scan = Scan {
        nodes: vec![],
        page_clip: intersect(pages::media_box(doc, page)?, pages::crop_box(doc, page)?),
        decoded,
        forms: HashSet::new(),
        hashes: HashMap::new(),
        hashed_bytes: 0,
        limit,
    };
    scan_scope(
        doc,
        Scope {
            ancestry: page.0 as u64,
            initial: State::default(),
            ops: content.operations,
            resources: util::page_resources(doc, page)?,
            base: IDENTITY,
            clip: None,
            parent: None,
            path: vec![],
        },
        &mut scan,
    )?;
    Ok(scan)
}
fn num_entry(doc: &Document, d: &Dictionary, key: &[u8], fallback: f32) -> f32 {
    d.get(key)
        .ok()
        .and_then(|v| util::resolve(doc, v).ok())
        .and_then(|v| util::number(v).ok())
        .unwrap_or(fallback)
}
fn font_width(
    doc: &Document,
    font: &Dictionary,
    code: u32,
    decoded: Option<char>,
) -> Result<(f32, f32, f32, bool)> {
    let subtype = font
        .get(b"Subtype")
        .and_then(Object::as_name)
        .unwrap_or(b"");
    let mut metrics = font;
    let mut exact = true;
    if subtype == b"Type0" {
        metrics = util::dict(
            doc,
            util::resolve(doc, font.get(b"DescendantFonts")?)?
                .as_array()?
                .first()
                .ok_or_else(|| invalid("empty descendant font"))?,
        )?;
    }
    let descriptor = metrics
        .get(b"FontDescriptor")
        .ok()
        .map(|v| util::dict(doc, v))
        .transpose()?;
    let ascent = descriptor
        .map(|d| num_entry(doc, d, b"Ascent", 1000.))
        .unwrap_or(1000.)
        / 1000.;
    let descent = descriptor
        .map(|d| num_entry(doc, d, b"Descent", -250.))
        .unwrap_or(-250.)
        / 1000.;
    let width = if subtype == b"Type0" {
        let mut result = num_entry(doc, metrics, b"DW", 1000.);
        if let Ok(w) = metrics.get(b"W") {
            let values = util::resolve(doc, w)?.as_array()?;
            let mut i = 0;
            while i < values.len() {
                let first = util::resolve(doc, &values[i])?.as_i64()? as u32;
                i += 1;
                if i >= values.len() {
                    return Err(invalid("truncated CID widths"));
                }
                match util::resolve(doc, &values[i])? {
                    Object::Array(ws) => {
                        if code >= first && (code - first) < ws.len() as u32 {
                            result =
                                util::number(util::resolve(doc, &ws[(code - first) as usize])?)?;
                        }
                        i += 1;
                    }
                    last => {
                        let last = last.as_i64()? as u32;
                        if i + 1 >= values.len() {
                            return Err(invalid("truncated CID width range"));
                        }
                        if code >= first && code <= last {
                            result = util::number(util::resolve(doc, &values[i + 1])?)?;
                        }
                        i += 2;
                    }
                }
            }
        }
        result / 1000.
    } else if let Ok(widths) = metrics.get(b"Widths") {
        let first = num_entry(doc, metrics, b"FirstChar", 0.) as i64;
        let widths = util::resolve(doc, widths)?.as_array()?;
        let index = code as i64 - first;
        if index >= 0 && (index as usize) < widths.len() {
            util::number(util::resolve(doc, &widths[index as usize])?)? / 1000.
        } else {
            descriptor
                .map(|d| num_entry(doc, d, b"MissingWidth", 1000.) / 1000.)
                .unwrap_or(1.)
        }
    } else {
        let name = font
            .get(b"BaseFont")
            .and_then(Object::as_name)
            .unwrap_or(b"");
        if let Some(width) = decoded.and_then(|c| crate::standard_metrics::width(name, c)) {
            width
        } else {
            exact = false;
            1.
        }
    };
    Ok((width, ascent, descent, exact))
}
fn text_show(
    doc: &Document,
    state: &mut State,
    bytes: &[u8],
    text: &mut TextData,
    limit: usize,
) -> Result<()> {
    let selected_font = state
        .font
        .as_ref()
        .ok_or_else(|| invalid("text paint has no current font"))?;
    let fd = util::dict(doc, selected_font)?;
    let decoded = fd
        .get_font_encoding_with_limit(doc, limit)
        .and_then(|encoding| Document::decode_text(&encoding, bytes))
        .ok();
    let subtype = fd.get(b"Subtype").and_then(Object::as_name).unwrap_or(b"");
    let encoding = fd
        .get(b"Encoding")
        .ok()
        .and_then(|x| util::resolve(doc, x).ok())
        .and_then(|x| x.as_name().ok());
    let wide = subtype == b"Type0" && encoding == Some(b"Identity-H".as_slice());
    if (subtype == b"Type0" && !wide) || subtype == b"Type3" {
        text.uncertain = true;
    }
    if encoding == Some(b"Identity-V".as_slice()) {
        text.uncertain = true;
    }
    let codes: Vec<u32> = if wide {
        if bytes.len() % 2 != 0 {
            return Err(invalid("odd Identity-H character bytes"));
        }
        bytes
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]) as u32)
            .collect()
    } else {
        bytes.iter().map(|x| *x as u32).collect()
    };
    let chars = decoded.as_deref().unwrap_or("").chars().collect::<Vec<_>>();
    let mut advance = 0.;
    let mut ascent: f32 = 1.;
    let mut descent: f32 = -0.25;
    for (index, code) in codes.iter().enumerate() {
        let (w, a, d, exact) = font_width(doc, fd, *code, chars.get(index).copied())?;
        advance += (w * state.size
            + state.char_space
            + if !wide && *code == 32 {
                state.word_space
            } else {
                0.
            })
            * state.hscale;
        ascent = ascent.max(a);
        descent = descent.min(d);
        text.uncertain |= !exact;
    }
    let transform = mul(state.matrix, state.text_matrix);
    if text.first.is_none() {
        text.first = Some(mul(transform, [state.hscale, 0., 0., 1., 0., state.rise]));
        text.first_size = Some(state.size);
    }
    if !bytes.is_empty() {
        let r = bounds(
            transform,
            [
                0f32.min(advance),
                descent * state.size + state.rise,
                0f32.max(advance).max(0.01),
                ascent * state.size + state.rise,
            ],
        );
        text.bounds = union(text.bounds, r);
        text.paint |= state.render != 3 && state.render != 7;
        text.clipping |= state.render >= 4;
    }
    text.text.push_str(decoded.as_deref().unwrap_or("�"));
    state.text_matrix = mul(state.text_matrix, translate(advance, 0.));
    Ok(())
}
fn text_array(
    doc: &Document,
    state: &mut State,
    values: &[Object],
    text: &mut TextData,
    limit: usize,
) -> Result<()> {
    for value in values {
        match value {
            Object::String(bytes, _) => text_show(doc, state, bytes, text, limit)?,
            Object::Integer(_) | Object::Real(_) => {
                let amount = -util::number(value)? / 1000. * state.size * state.hscale;
                state.text_matrix = mul(state.text_matrix, translate(amount, 0.));
            }
            _ => return Err(invalid("TJ array expects strings and numbers")),
        }
    }
    Ok(())
}

fn register(
    scope: &Scope,
    scan: &mut Scan,
    scope_hash: u64,
    start: usize,
    end: usize,
    kind: &str,
    b: Rect,
    state: &State,
    marker: Option<String>,
    text: Option<TextData>,
    resource: Option<String>,
    clipped_path: bool,
    reason: Option<String>,
) -> Result<usize> {
    if scan.nodes.len() >= MAX_PAINTS {
        return Err(PdfError::Limit("page paint occurrence count".into()));
    }
    let clipped = state.clip.map(|clip| intersect(b, clip));
    let visible = clipped.is_none_or(|r| r[0] < r[2] && r[1] < r[3]);
    let b = nonempty(clipped.filter(|r| r[0] < r[2] && r[1] < r[3]).unwrap_or(b));
    if b.iter().any(|n| !n.is_finite() || n.abs() > MAX_COORD) {
        return Err(PdfError::Limit("page object geometry".into()));
    }
    let local_id = marker.clone().unwrap_or_else(|| format!("op:{start}"));
    let id = scope
        .parent
        .as_ref()
        .map(|p| format!("{p}/{local_id}"))
        .unwrap_or(local_id);
    let reason = reason
        .or_else(|| {
            (!visible).then(|| "Object is fully outside its current clipping region.".into())
        })
        .or_else(|| {
            state
                .unsafe_op
                .then(|| "An unknown content operator affects this object's graphics state.".into())
        })
        .or_else(|| {
            clipped_path.then(|| {
                "This paint also establishes a clipping path used by later content.".into()
            })
        })
        .or_else(|| {
            text.as_ref()
                .is_some_and(|t| t.clipping)
                .then(|| "This text establishes a clipping path used by later content.".into())
        })
        .or_else(|| {
            inv(state.matrix)
                .err()
                .map(|_| "The object has a singular transformation.".into())
        });
    let safe = reason.is_none();
    let movable = safe && !state.text_clip;
    let capabilities = ObjectCapabilities {
        transform: safe,
        delete: safe,
        duplicate: movable,
        arrange: movable,
        style: safe && matches!(kind, "text" | "path"),
        replace_text: safe && kind == "text" && text.as_ref().and_then(|t| t.first).is_some(),
        replace_image: safe && kind == "image",
        clip: safe,
        copy: movable,
    };
    let index = scan.nodes.len();
    scan.nodes.push(Node {
        info: PageObject {
            id,
            fingerprint: fingerprint(scope_hash, state, start, end)?,
            kind: kind.into(),
            bounds: b,
            matrix: state.matrix,
            text: text.as_ref().map(|t| t.text.clone()),
            font_size: text.as_ref().and_then(|t| t.first_size),
            fill: state.fill,
            stroke: state.stroke,
            stroke_width: state.line,
            opacity: state.opacity,
            depth: scope.path.len(),
            parent_id: scope.parent.clone(),
            resource_name: resource,
            editable: safe,
            visible,
            capabilities,
            unsupported_reason: reason,
        },
        path: scope.path.clone(),
        start,
        end,
        state: state.clone(),
        marker,
        text,
        clipped_path,
    });
    Ok(index)
}
// Returns whether every paint in this scope has a usable conservative bound.
// A false result keeps a caller Form's BBox as its inspection fallback; it never
// changes the BBox or the clipping semantics of the saved PDF.
fn scan_scope(doc: &Document, scope: Scope, scan: &mut Scan) -> Result<bool> {
    if scope.ops.iter().any(|operation| {
        operation.operator == "BI" && !matches!(operation.operands.as_slice(), [Object::Stream(_)])
    }) {
        return Err(PdfError::Unsupported(
            "content contains an inline image the parser cannot round-trip".into(),
        ));
    }
    let mut h = Hash(resource_hash(doc, &scope.resources, scan)?);
    h.add(&scope.ancestry.to_le_bytes());
    h.add(
        &Content {
            operations: scope.ops.clone(),
        }
        .encode()?,
    );
    let scope_hash = h.0;
    let mut state = scope.initial.clone();
    state.matrix = scope.base;
    state.clip = scope.clip;
    let mut stack = vec![];
    let mut markers: Vec<(Option<String>, usize, State, usize)> = vec![];
    let mut path_start = None;
    let mut path_state = state.clone();
    let mut path_bounds: Option<Rect> = None;
    let mut path_clip = false;
    let mut text_start = None;
    let mut text_state = state.clone();
    let mut text_data: Option<TextData> = None;
    let mut bounded_paints = true;
    for (index, operation) in scope.ops.iter().enumerate() {
        let operator = operation.operator.as_str();
        match operator {
            "q" => {
                if stack.len() >= util::MAX_DEPTH {
                    return Err(PdfError::Limit("graphics-state nesting".into()));
                }
                stack.push(state.clone());
            }
            "Q" => {
                // Text and text-line matrices are not PDF graphics-state
                // parameters. q/Q restores font/spacing/CTM, but must retain
                // advances and line moves made since the matching q.
                let text_matrix = state.text_matrix;
                let line_matrix = state.line_matrix;
                state = stack
                    .pop()
                    .ok_or_else(|| invalid("unbalanced graphics-state restore"))?;
                state.text_matrix = text_matrix;
                state.line_matrix = line_matrix;
            }
            "cm" => {
                state.matrix = mul(state.matrix, mat(operation)?);
                if state.matrix.iter().any(|v| !v.is_finite()) {
                    return Err(invalid("content matrix overflow"));
                }
            }
            "rg" => {
                let v = nums(operation, 3)?;
                state.fill = Some(v.try_into().unwrap());
            }
            "RG" => {
                let v = nums(operation, 3)?;
                state.stroke = Some(v.try_into().unwrap());
            }
            "g" => {
                let v = nums(operation, 1)?[0];
                state.fill = Some([v; 3]);
            }
            "G" => {
                let v = nums(operation, 1)?[0];
                state.stroke = Some([v; 3]);
            }
            "k" | "K" => {
                let v = nums(operation, 4)?;
                let c = [
                    1. - (v[0] + v[3]).min(1.),
                    1. - (v[1] + v[3]).min(1.),
                    1. - (v[2] + v[3]).min(1.),
                ];
                if operator == "k" {
                    state.fill = Some(c)
                } else {
                    state.stroke = Some(c)
                }
            }
            "cs" | "sc" | "scn" => state.fill = None,
            "CS" | "SC" | "SCN" => state.stroke = None,
            "w" => state.line = nums(operation, 1)?[0],
            "gs" => {
                let name = operation
                    .operands
                    .first()
                    .ok_or_else(|| invalid("gs has no name"))?
                    .as_name()?;
                let resources = util::dict(doc, scope.resources.get(b"ExtGState")?)?;
                let gs = util::dict(doc, resources.get(name)?)?;
                state.opacity = num_entry(doc, gs, b"ca", state.opacity);
                if gs.has(b"LW") {
                    state.line = num_entry(doc, gs, b"LW", state.line);
                }
                if let Ok(font) = gs.get(b"Font") {
                    let a = util::resolve(doc, font)?.as_array()?;
                    if a.len() == 2 {
                        util::dict(doc, &a[0])?;
                        state.font = Some(a[0].clone());
                        state.size = util::number(&a[1])?;
                    } else {
                        return Err(invalid("ExtGState Font requires a font object and size"));
                    }
                }
            }
            "BT" => {
                if path_start.is_some() {
                    path_state.unsafe_op = true;
                }
                if text_start.is_some() {
                    return Err(invalid("nested text object"));
                }
                text_start = Some(index);
                text_state = state.clone();
                state.text_matrix = IDENTITY;
                state.line_matrix = IDENTITY;
                text_data = Some(TextData {
                    entry: state.matrix,
                    text: String::new(),
                    bounds: None,
                    first: None,
                    first_size: None,
                    clipping: false,
                    paint: false,
                    uncertain: false,
                });
            }
            "ET" => {
                let start = text_start.take().ok_or_else(|| invalid("ET without BT"))?;
                let t = text_data.take().unwrap();
                bounded_paints &= !t.uncertain;
                if t.clipping {
                    state.text_clip = true;
                }
                if t.paint {
                    let b = t.bounds.unwrap();
                    let mut rendered = text_state.clone();
                    rendered.fill = state.fill;
                    rendered.stroke = state.stroke;
                    rendered.line = state.line;
                    rendered.opacity = state.opacity;
                    let reason=t.uncertain.then(||"Text uses font metrics or writing mode that cannot be located precisely; whole-object editing is disabled.".into());
                    register(
                        &scope,
                        scan,
                        scope_hash,
                        start,
                        index + 1,
                        "text",
                        b,
                        &rendered,
                        markers.iter().rev().find_map(|m| m.0.clone()),
                        Some(t),
                        None,
                        false,
                        reason,
                    )?;
                }
            }
            "Tf" => {
                if operation.operands.len() != 2 {
                    return Err(invalid("Tf requires a font and size"));
                }
                let name = operation.operands[0].as_name()?;
                let font = util::dict(doc, scope.resources.get(b"Font")?)?.get(name)?;
                util::dict(doc, font)?;
                state.font = Some(font.clone());
                state.size = util::number(&operation.operands[1])?;
            }
            "Tc" => state.char_space = nums(operation, 1)?[0],
            "Tw" => state.word_space = nums(operation, 1)?[0],
            "Tz" => state.hscale = nums(operation, 1)?[0] / 100.,
            "TL" => state.leading = nums(operation, 1)?[0],
            "Ts" => state.rise = nums(operation, 1)?[0],
            "Tr" => state.render = nums(operation, 1)?[0] as i32,
            "Tm" => {
                let next = mat(operation)?;
                if (next[5] - state.line_matrix[5]).abs() > 0.01 {
                    if let Some(t) = &mut text_data {
                        if !t.text.is_empty() && !t.text.ends_with('\n') {
                            t.text.push('\n');
                        }
                    }
                }
                state.text_matrix = next;
                state.line_matrix = state.text_matrix;
            }
            "Td" | "TD" => {
                let v = nums(operation, 2)?;
                if operator == "TD" {
                    state.leading = -v[1];
                }
                state.line_matrix = mul(state.line_matrix, translate(v[0], v[1]));
                state.text_matrix = state.line_matrix;
                if v[1].abs() > 0.01 {
                    if let Some(t) = &mut text_data {
                        if !t.text.is_empty() {
                            t.text.push('\n');
                        }
                    }
                }
            }
            "T*" => {
                state.line_matrix = mul(state.line_matrix, translate(0., -state.leading));
                state.text_matrix = state.line_matrix;
                if let Some(t) = &mut text_data {
                    if !t.text.is_empty() {
                        t.text.push('\n');
                    }
                }
            }
            "Tj" | "TJ" | "'" | "\"" => {
                let t = text_data
                    .as_mut()
                    .ok_or_else(|| invalid("text paint outside BT/ET"))?;
                if operator == "'" || operator == "\"" {
                    if operator == "\"" {
                        if operation.operands.len() != 3 {
                            return Err(invalid(
                                "quoted text requires word/character spacing and text",
                            ));
                        }
                        state.word_space = util::number(&operation.operands[0])?;
                        state.char_space = util::number(&operation.operands[1])?;
                    }
                    state.line_matrix = mul(state.line_matrix, translate(0., -state.leading));
                    state.text_matrix = state.line_matrix;
                    if !t.text.is_empty() {
                        t.text.push('\n');
                    }
                }
                if operator == "TJ" {
                    text_array(
                        doc,
                        &mut state,
                        operation
                            .operands
                            .first()
                            .ok_or_else(|| invalid("TJ requires an array"))?
                            .as_array()?,
                        t,
                        scan.limit,
                    )?;
                } else {
                    let i = if operator == "\"" { 2 } else { 0 };
                    text_show(
                        doc,
                        &mut state,
                        operation
                            .operands
                            .get(i)
                            .ok_or_else(|| invalid("text string is missing"))?
                            .as_str()?,
                        t,
                        scan.limit,
                    )?;
                }
            }
            "m" | "l" | "c" | "v" | "y" | "h" | "re" => {
                if text_start.is_some() {
                    return Err(PdfError::Unsupported(
                        "path construction inside text object".into(),
                    ));
                }
                if path_start.is_none() {
                    path_start = Some(index);
                    path_state = state.clone();
                }
                let pairs = match operator {
                    "m" | "l" => nums(operation, 2)?,
                    "c" => nums(operation, 6)?,
                    "v" | "y" => nums(operation, 4)?,
                    "re" => {
                        let v = nums(operation, 4)?;
                        vec![
                            v[0],
                            v[1],
                            v[0] + v[2],
                            v[1],
                            v[0] + v[2],
                            v[1] + v[3],
                            v[0],
                            v[1] + v[3],
                        ]
                    }
                    _ => vec![],
                };
                for p in pairs.chunks_exact(2) {
                    let p = point(state.matrix, p[0], p[1]);
                    path_bounds = union(path_bounds, [p[0], p[1], p[0], p[1]]);
                }
            }
            "W" | "W*" => {
                path_clip = true;
            }
            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n" => {
                if let (Some(start), Some(mut b)) = (path_start.take(), path_bounds.take()) {
                    if operator != "n" {
                        if matches!(operator, "S" | "s" | "B" | "B*" | "b" | "b*") {
                            let pad = state.line.abs()
                                * (state.matrix[0]
                                    .hypot(state.matrix[1])
                                    .max(state.matrix[2].hypot(state.matrix[3])))
                                / 2.;
                            b = [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad];
                        }
                        let mut paint = path_state.clone();
                        paint.fill = state.fill;
                        paint.stroke = state.stroke;
                        paint.line = state.line;
                        paint.opacity = state.opacity;
                        register(
                            &scope,
                            scan,
                            scope_hash,
                            start,
                            index + 1,
                            "path",
                            b,
                            &paint,
                            markers.iter().rev().find_map(|m| m.0.clone()),
                            None,
                            None,
                            path_clip,
                            None,
                        )?;
                    }
                    if path_clip {
                        state.clip = Some(state.clip.map(|c| intersect(c, b)).unwrap_or(b));
                    }
                } else if operator != "n" {
                    return Err(invalid("paint operator without a current path"));
                }
                path_clip = false;
            }
            "Do" => {
                if path_start.is_some() {
                    path_state.unsafe_op = true;
                }
                if text_start.is_some() {
                    return Err(PdfError::Unsupported(
                        "XObject invocation inside text object".into(),
                    ));
                }
                let name = operation
                    .operands
                    .first()
                    .ok_or_else(|| invalid("Do requires a name"))?
                    .as_name()?;
                let xobjects = util::dict(doc, scope.resources.get(b"XObject")?)?;
                let value = xobjects.get(name)?;
                let stream = util::resolve(doc, value)?.as_stream()?;
                let subtype = stream
                    .dict
                    .get(b"Subtype")
                    .and_then(Object::as_name)
                    .unwrap_or(b"");
                let marker = markers.iter().rev().find_map(|m| m.0.clone());
                if subtype == b"Image" {
                    register(
                        &scope,
                        scan,
                        scope_hash,
                        index,
                        index + 1,
                        "image",
                        bounds(state.matrix, [0., 0., 1., 1.]),
                        &state,
                        marker,
                        None,
                        Some(String::from_utf8_lossy(name).into()),
                        false,
                        None,
                    )?;
                } else if subtype == b"Form" {
                    let fm = stream
                        .dict
                        .get(b"Matrix")
                        .ok()
                        .map(|v| {
                            let a = util::resolve(doc, v)?.as_array()?;
                            if a.len() != 6 {
                                return Err(invalid("Form Matrix must have six values"));
                            }
                            Ok::<Matrix, PdfError>([
                                util::number(&a[0])?,
                                util::number(&a[1])?,
                                util::number(&a[2])?,
                                util::number(&a[3])?,
                                util::number(&a[4])?,
                                util::number(&a[5])?,
                            ])
                        })
                        .transpose()?
                        .unwrap_or(IDENTITY);
                    let fm = mul(state.matrix, fm);
                    let bbox = util::rect(doc, stream.dict.get(b"BBox")?)?;
                    let b = bounds(fm, bbox);
                    let node_index = register(
                        &scope,
                        scan,
                        scope_hash,
                        index,
                        index + 1,
                        "form",
                        b,
                        &state,
                        marker,
                        None,
                        Some(String::from_utf8_lossy(name).into()),
                        false,
                        None,
                    )?;
                    let parent = scan.nodes[node_index].info.id.clone();
                    let id = value.as_reference().ok();
                    let cycle = id.is_some_and(|id| scan.forms.contains(&id));
                    if scope.path.len() >= MAX_FORM_DEPTH || cycle {
                        scan.nodes[node_index].info.unsupported_reason=Some("Nested Form content was not expanded because of its depth or a recursive reference; the Form remains an atomic object.".into());
                        continue;
                    }
                    let remaining = scan
                        .limit
                        .checked_sub(scan.decoded)
                        .ok_or_else(|| PdfError::Limit("nested Form content bytes".into()))?;
                    let bytes = stream.get_plain_content_with_limit(remaining)?;
                    scan.decoded += bytes.len();
                    if scan.decoded > scan.limit {
                        return Err(PdfError::Limit("nested Form content bytes".into()));
                    }
                    let ops = Content::decode_strict(&bytes)?.operations;
                    let resources = stream
                        .dict
                        .get(b"Resources")
                        .ok()
                        .map(|v| util::dict(doc, v).cloned())
                        .transpose()?
                        .unwrap_or_else(|| scope.resources.clone());
                    let mut path = scope.path.clone();
                    path.push(index);
                    let mut initial = state.clone();
                    initial.matrix = fm;
                    let clip = Some(state.clip.map(|c| intersect(c, b)).unwrap_or(b));
                    if let Some(id) = id {
                        scan.forms.insert(id);
                    }
                    let bounded_children = scan_scope(
                        doc,
                        Scope {
                            ancestry: scope_hash,
                            initial,
                            ops,
                            resources,
                            base: fm,
                            clip,
                            parent: Some(parent.clone()),
                            path,
                        },
                        scan,
                    )?;
                    if let Some(id) = id {
                        scan.forms.remove(&id);
                    }
                    if bounded_children {
                        let visible_bounds = scan.nodes[node_index + 1..]
                            .iter()
                            .filter(|child| {
                                child.info.visible
                                    && child.info.parent_id.as_deref() == Some(parent.as_str())
                            })
                            .fold(None, |bounds, child| union(bounds, child.info.bounds));
                        let form = &mut scan.nodes[node_index].info;
                        if let Some(bounds) = visible_bounds {
                            // Refine selection handles using visible child paint,
                            // without tightening the actual Form clipping box.
                            form.bounds = bounds;
                        } else {
                            form.visible = false;
                            form.editable = false;
                            form.capabilities = ObjectCapabilities::default();
                            form.unsupported_reason.get_or_insert_with(|| {
                                "Form contains no visible paint within its clipping region.".into()
                            });
                        }
                    }
                } else {
                    bounded_paints = false;
                    register(
                        &scope,
                        scan,
                        scope_hash,
                        index,
                        index + 1,
                        "form",
                        state.clip.unwrap_or([0., 0., 1., 1.]),
                        &state,
                        marker,
                        None,
                        Some(String::from_utf8_lossy(name).into()),
                        false,
                        Some("Unsupported XObject subtype".into()),
                    )?;
                }
            }
            "BI" => {
                if path_start.is_some() {
                    path_state.unsafe_op = true;
                }
                let valid = matches!(operation.operands.as_slice(), [Object::Stream(_)]);
                register(
                    &scope,
                    scan,
                    scope_hash,
                    index,
                    index + 1,
                    "image",
                    bounds(state.matrix, [0., 0., 1., 1.]),
                    &state,
                    markers.iter().rev().find_map(|m| m.0.clone()),
                    None,
                    None,
                    false,
                    (!valid).then(|| "Inline image cannot be round-tripped by the parser".into()),
                )?;
            }
            "sh" => {
                if path_start.is_some() {
                    path_state.unsafe_op = true;
                }
                let b = state.clip.unwrap_or(scan.page_clip);
                register(
                    &scope,
                    scan,
                    scope_hash,
                    index,
                    index + 1,
                    "shading",
                    b,
                    &state,
                    markers.iter().rev().find_map(|m| m.0.clone()),
                    None,
                    operation
                        .operands
                        .first()
                        .and_then(|o| o.as_name().ok())
                        .map(|n| String::from_utf8_lossy(n).into()),
                    false,
                    None,
                )?;
            }
            "BMC" | "BDC" => {
                let marker = if operator == "BDC"
                    && operation.operands.first().and_then(|x| x.as_name().ok())
                        == Some(b"PdfStudioObject")
                {
                    operation
                        .operands
                        .get(1)
                        .and_then(|x| x.as_dict().ok())
                        .and_then(|d| d.get(b"ID").ok())
                        .and_then(|x| x.as_str().ok())
                        .map(|x| String::from_utf8_lossy(x).into_owned())
                } else {
                    None
                };
                markers.push((marker, index, state.clone(), scan.nodes.len()));
            }
            "EMC" => {
                let (marker, start, before, first_node) = markers
                    .pop()
                    .ok_or_else(|| invalid("unbalanced marked content"))?;
                if let Some(marker) = marker {
                    let mut painted = scan.nodes[first_node..]
                        .iter_mut()
                        .filter(|node| node.path == scope.path);
                    if let Some(node) = painted.next() {
                        if painted.next().is_some() {
                            return Err(PdfError::Unsupported(format!(
                                "object identity marker {marker} encloses multiple paint operations"
                            )));
                        }
                        // Own the complete wrapper, including its identity tag.
                        // Leaving the old tag outside a rewrite makes a later
                        // duplicate accidentally share its original's edit span.
                        node.start = start;
                        node.end = index + 1;
                        node.state = before;
                    }
                }
            }
            "J" | "j" | "M" | "d" | "ri" | "i" | "MP" | "DP" | "BX" | "EX" => {}
            _ => {
                state.unsafe_op = true;
                bounded_paints = false;
            }
        }
    }
    if !stack.is_empty() || text_start.is_some() || !markers.is_empty() {
        return Err(invalid(
            "unbalanced page graphics, text, or marked-content state",
        ));
    }
    Ok(bounded_paints)
}

fn state_only(operations: &[Operation]) -> Vec<Operation> {
    let mut output = vec![];
    let mut markers = vec![];
    for operation in operations {
        match operation.operator.as_str() {
            "BDC" => {
                let own = operation.operands.first().and_then(|x| x.as_name().ok())
                    == Some(b"PdfStudioObject");
                markers.push(own);
                if !own {
                    output.push(operation.clone());
                }
            }
            "BMC" => {
                markers.push(false);
                output.push(operation.clone());
            }
            "EMC" => {
                if !markers.pop().unwrap_or(false) {
                    output.push(operation.clone());
                }
            }
            "Do" | "BI" | "sh" | "Tj" | "TJ" => {}
            "'" => output.push(op("T*")),
            "\"" => {
                if operation.operands.len() == 3 {
                    output.push(Operation::new("Tw", vec![operation.operands[0].clone()]));
                    output.push(Operation::new("Tc", vec![operation.operands[1].clone()]));
                    output.push(op("T*"));
                }
            }
            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => output.push(op("n")),
            _ => output.push(operation.clone()),
        }
    }
    output
}
fn strip_object_markers(operations: &[Operation]) -> Vec<Operation> {
    let mut output = vec![];
    let mut markers = vec![];
    for operation in operations {
        match operation.operator.as_str() {
            "BDC" | "BMC" => {
                let own = operation.operator == "BDC"
                    && operation
                        .operands
                        .first()
                        .and_then(|value| value.as_name().ok())
                        == Some(b"PdfStudioObject");
                markers.push(own);
                if !own {
                    output.push(operation.clone());
                }
            }
            "EMC" => {
                if !markers.pop().unwrap_or(false) {
                    output.push(operation.clone());
                }
            }
            _ => output.push(operation.clone()),
        }
    }
    output
}
fn isolated_prefix(ops: &[Operation], node: &Node) -> Result<Vec<Operation>> {
    if node.state.text_clip {
        return Err(PdfError::Unsupported("copying or arranging content after a text clipping operation requires an exact text-clip representation".into()));
    }
    let prefix = state_only(&ops[..node.start]);
    let mut output = vec![op("q")];
    output.extend(prefix);
    output.extend(strip_object_markers(&ops[node.start..node.end]));
    // The prefix ends inside the original object's q/BMC scopes. Close them in
    // reverse order after the paint; the outer q restores the new caller's state.
    let mut open: Vec<&str> = vec![];
    let mut marker_stack = vec![];
    for operation in &ops[..node.start] {
        match operation.operator.as_str() {
            "q" => open.push("Q"),
            "BMC" | "BDC" => {
                let own = operation.operator == "BDC"
                    && operation.operands.first().and_then(|x| x.as_name().ok())
                        == Some(b"PdfStudioObject");
                marker_stack.push(own);
                if !own {
                    open.push("EMC");
                }
            }
            "Q" => {
                let i = open
                    .iter()
                    .rposition(|v| *v == "Q")
                    .ok_or_else(|| invalid("unbalanced prefix graphics state"))?;
                open.remove(i);
            }
            "EMC" => {
                if !marker_stack.pop().unwrap_or(false) {
                    let i = open
                        .iter()
                        .rposition(|v| *v == "EMC")
                        .ok_or_else(|| invalid("unbalanced prefix marked content"))?;
                    open.remove(i);
                }
            }
            _ => {}
        }
    }
    for close in open.into_iter().rev() {
        output.push(op(close));
    }
    output.push(op("Q"));
    Ok(output)
}
fn tag(marker: &str, body: Vec<Operation>) -> Vec<Operation> {
    let mut result = vec![Operation::new(
        "BDC",
        vec![
            Object::Name(b"PdfStudioObject".to_vec()),
            dictionary! {"ID"=>Object::string_literal(marker)}.into(),
        ],
    )];
    result.extend(body);
    result.push(op("EMC"));
    result
}
fn draw_isolated(body: &[Operation], relative: Option<Matrix>) -> Vec<Operation> {
    let mut result = vec![op("q")];
    if let Some(m) = relative {
        result.push(number_op("cm", &m));
    }
    result.extend_from_slice(body);
    result.push(op("Q"));
    result
}
fn add_resource(
    doc: &Document,
    resources: &mut Dictionary,
    category: &[u8],
    prefix: &str,
    id: ObjectId,
) -> Result<Vec<u8>> {
    let mut items = resources
        .get(category)
        .ok()
        .map(|v| util::dict(doc, v).cloned())
        .transpose()?
        .unwrap_or_default();
    let mut n = 1u32;
    let name = loop {
        let name = format!("{prefix}{n}").into_bytes();
        if !items.has(&name) {
            break name;
        }
        n = n
            .checked_add(1)
            .ok_or_else(|| PdfError::Limit("resource name count".into()))?;
    };
    items.set(name.clone(), id);
    resources.set(category, items);
    Ok(name)
}
fn encode(ops: Vec<Operation>, limit: usize) -> Result<Vec<u8>> {
    let bytes = Content { operations: ops }.encode()?;
    if bytes.len() > limit {
        return Err(PdfError::Limit("modified content stream bytes".into()));
    }
    Ok(bytes)
}
fn write_page(
    doc: &mut Document,
    page: ObjectId,
    ops: Vec<Operation>,
    resources: Dictionary,
    limit: usize,
) -> Result<ObjectId> {
    let bytes = encode(ops, limit)?;
    let id = doc.add_object(Stream::new(Dictionary::new(), bytes));
    let page = doc.get_dictionary_mut(page)?;
    page.set("Contents", id);
    page.set("Resources", resources);
    Ok(id)
}
fn changed_stream(
    original: &Stream,
    ops: Vec<Operation>,
    resources: Dictionary,
    limit: usize,
) -> Result<Stream> {
    let data = encode(ops, limit)?;
    let mut dict = original.dict.clone();
    dict.remove(b"Filter");
    dict.remove(b"DecodeParms");
    dict.remove(b"Length");
    dict.set("Resources", resources);
    Ok(Stream::new(dict, data))
}

struct EditContext<'a> {
    nodes: &'a [Node],
    selected: BTreeSet<String>,
    edit: &'a ObjectEdit,
    nonce: String,
    next: usize,
    markers: Vec<String>,
    limit: usize,
    fonts: &'a mut FontState,
    image: Option<ObjectId>,
}
impl EditContext<'_> {
    fn marker(&mut self) -> String {
        let marker = format!("{}:{}", self.nonce, self.next);
        self.next += 1;
        self.markers.push(marker.clone());
        marker
    }
}
fn selected_nodes(nodes: &[Node], targets: &[ObjectTarget]) -> Result<BTreeSet<String>> {
    if targets.is_empty() || targets.len() > 1000 {
        return Err(invalid("select between one and 1000 page objects"));
    }
    let mut selected = BTreeSet::new();
    for target in targets {
        if target.id.len() > 2048 || target.fingerprint.len() > 128 {
            return Err(invalid("object identity exceeds the limit"));
        }
        let node = nodes
            .iter()
            .find(|n| n.info.id == target.id)
            .ok_or_else(|| PdfError::Conflict("selected object no longer exists".into()))?;
        if node.info.fingerprint != target.fingerprint {
            return Err(PdfError::Conflict(
                "selected object fingerprint changed".into(),
            ));
        }
        if !selected.insert(target.id.clone()) {
            return Err(invalid("duplicate object target"));
        }
    }
    for a in &selected {
        for b in &selected {
            if a != b && b.starts_with(&format!("{a}/")) {
                return Err(invalid("select a Form group or its descendants, not both"));
            }
        }
    }
    Ok(selected)
}
fn check_edit(node: &Node, edit: &ObjectEdit) -> Result<()> {
    let c = &node.info.capabilities;
    let enabled = match edit {
        ObjectEdit::Transform { .. } | ObjectEdit::TransformEach { .. } => c.transform,
        ObjectEdit::Delete => c.delete,
        ObjectEdit::Duplicate { .. } => c.duplicate,
        ObjectEdit::Arrange { .. } => c.arrange,
        ObjectEdit::Style { .. } => c.style,
        ObjectEdit::ReplaceText { .. } => c.replace_text,
        ObjectEdit::Clip { .. } => c.clip,
        ObjectEdit::CopyToPage { .. } => c.copy,
    };
    if !enabled {
        return Err(PdfError::Unsupported(
            node.info.unsupported_reason.clone().unwrap_or_else(|| {
                format!("{} does not support this object operation", node.info.kind)
            }),
        ));
    }
    Ok(())
}
fn validate_edit(edit: &ObjectEdit, selected: &BTreeSet<String>) -> Result<()> {
    match edit {
        ObjectEdit::Transform { matrix }
        | ObjectEdit::Duplicate { matrix }
        | ObjectEdit::CopyToPage { matrix, .. } => valid_matrix(*matrix)?,
        ObjectEdit::TransformEach { transforms } => {
            if transforms.len() != selected.len() {
                return Err(invalid("per-object transforms must match the selection"));
            }
            let mut found = BTreeSet::new();
            for t in transforms {
                valid_matrix(t.matrix)?;
                if !selected.contains(&t.id) || !found.insert(t.id.clone()) {
                    return Err(invalid(
                        "per-object transform identities must exactly match the selection",
                    ));
                }
            }
        }
        ObjectEdit::Style {
            fill,
            stroke,
            stroke_width,
            opacity,
        } => {
            if fill.is_none() && stroke.is_none() && stroke_width.is_none() && opacity.is_none() {
                return Err(invalid("object style patch is empty"));
            }
            for color in [fill, stroke].into_iter().flatten() {
                util::validate_color(*color)?;
            }
            if stroke_width.is_some_and(|v| !v.is_finite() || !(0.0..=10000.).contains(&v)) {
                return Err(invalid("stroke width must be between zero and 10000"));
            }
            if opacity.is_some_and(|v| !v.is_finite() || !(0.0..=1.).contains(&v)) {
                return Err(invalid("opacity must be between zero and one"));
            }
        }
        ObjectEdit::ReplaceText { text, size, color } => {
            util::validate_text(text)?;
            util::validate_color(*color)?;
            if !size.is_finite() || !(1.0..=1000.).contains(size) {
                return Err(invalid("text size must be between 1 and 1000"));
            }
        }
        ObjectEdit::Clip { rect } => util::validate_rect(*rect)?,
        _ => {}
    }
    Ok(())
}

fn rewrite_scope(
    doc: &mut Document,
    mut ops: Vec<Operation>,
    mut resources: Dictionary,
    path: &[usize],
    context: &mut EditContext<'_>,
) -> Result<(Vec<Operation>, Dictionary)> {
    // Descend before changing this scope's operation indices. Only the selected
    // occurrence is rebound to the newly allocated Form and resource dictionary.
    let child_indices = context
        .nodes
        .iter()
        .filter(|n| {
            context.selected.contains(&n.info.id)
                && n.path.starts_with(path)
                && n.path.len() > path.len()
        })
        .map(|n| n.path[path.len()])
        .collect::<BTreeSet<_>>();
    for index in child_indices {
        let name = ops
            .get(index)
            .filter(|o| o.operator == "Do")
            .and_then(|o| o.operands.first())
            .ok_or_else(|| PdfError::Conflict("Form occurrence moved".into()))?
            .as_name()?
            .to_vec();
        let xobjects = util::dict(doc, resources.get(b"XObject")?)?;
        let original = util::resolve(doc, xobjects.get(&name)?)?
            .as_stream()?
            .clone();
        let child_resources = original
            .dict
            .get(b"Resources")
            .ok()
            .map(|v| util::dict(doc, v).cloned())
            .transpose()?
            .unwrap_or_else(|| resources.clone());
        let bytes = original.get_plain_content_with_limit(context.limit)?;
        let child_ops = Content::decode_strict(&bytes)?.operations;
        let mut child_path = path.to_vec();
        child_path.push(index);
        let (child_ops, child_resources) =
            rewrite_scope(doc, child_ops, child_resources, &child_path, context)?;
        let id = doc.add_object(changed_stream(
            &original,
            child_ops,
            child_resources,
            context.limit,
        )?);
        let name = add_resource(doc, &mut resources, b"XObject", "PSForm", id)?;
        ops[index] = Operation::new("Do", vec![Object::Name(name)]);
    }
    let own = context
        .nodes
        .iter()
        .filter(|n| n.path == path)
        .cloned()
        .collect::<Vec<_>>();
    let chosen = own
        .iter()
        .filter(|n| context.selected.contains(&n.info.id))
        .cloned()
        .collect::<Vec<_>>();
    if chosen.is_empty() {
        return Ok((ops, resources));
    }
    for pair in own.windows(2) {
        if pair[0].end > pair[1].start {
            return Err(PdfError::Unsupported(
                "interleaved paint objects cannot be edited independently".into(),
            ));
        }
    }
    if let ObjectEdit::Arrange { position } = context.edit {
        if own.iter().any(|n| {
            n.state.text_clip
                || n.text.as_ref().is_some_and(|t| t.clipping)
                || n.state.unsafe_op
                || n.clipped_path
        }) {
            return Err(PdfError::Unsupported("arranging this scope would change an unsupported clipping or graphics-state dependency".into()));
        }
        let mut order = (0..own.len()).collect::<Vec<_>>();
        let is_selected = |index: usize| context.selected.contains(&own[index].info.id);
        match position {
            ObjectOrder::Front => order.sort_by_key(|i| is_selected(*i)),
            ObjectOrder::Back => order.sort_by_key(|i| !is_selected(*i)),
            ObjectOrder::Forward => {
                for i in (0..order.len().saturating_sub(1)).rev() {
                    if is_selected(order[i]) && !is_selected(order[i + 1]) {
                        order.swap(i, i + 1);
                    }
                }
            }
            ObjectOrder::Backward => {
                for i in 1..order.len() {
                    if is_selected(order[i]) && !is_selected(order[i - 1]) {
                        order.swap(i, i - 1);
                    }
                }
            }
        }
        let mut output = vec![];
        for index in order {
            let node = &own[index];
            let body = isolated_prefix(&ops, node)?;
            if context.selected.contains(&node.info.id) {
                let marker = context.marker();
                output.extend(tag(&marker, body));
            } else {
                output.extend(body);
            }
            if output.len() > 1_000_000 {
                return Err(PdfError::Limit("arranged content operations".into()));
            }
        }
        output.extend(state_only(&ops));
        encode(output.clone(), context.limit)?;
        return Ok((output, resources));
    }
    let mut output = vec![];
    let mut cursor = 0;
    for node in chosen {
        output.extend_from_slice(&ops[cursor..node.start]);
        let original = &ops[node.start..node.end];
        let replay = state_only(original);
        if matches!(context.edit, ObjectEdit::Delete) {
            output.extend(replay);
            cursor = node.end;
            continue;
        }
        let mut body = strip_object_markers(original);
        let mut relative = None;
        let duplicate = matches!(context.edit, ObjectEdit::Duplicate { .. });
        match context.edit {
            ObjectEdit::Transform { matrix } | ObjectEdit::Duplicate { matrix } => {
                relative = Some(mul(
                    mul(inv(node.state.matrix)?, *matrix),
                    node.state.matrix,
                ))
            }
            ObjectEdit::TransformEach { transforms } => {
                let matrix = transforms
                    .iter()
                    .find(|t| t.id == node.info.id)
                    .ok_or_else(|| invalid("missing object transform"))?
                    .matrix;
                relative = Some(mul(mul(inv(node.state.matrix)?, matrix), node.state.matrix));
            }
            ObjectEdit::Style {
                fill,
                stroke,
                stroke_width,
                opacity,
            } => {
                body.retain(|o| {
                    !(fill.is_some()
                        && matches!(o.operator.as_str(), "rg" | "g" | "k" | "cs" | "sc" | "scn")
                        || stroke.is_some()
                            && matches!(
                                o.operator.as_str(),
                                "RG" | "G" | "K" | "CS" | "SC" | "SCN"
                            )
                        || stroke_width.is_some() && o.operator == "w")
                });
                let mut prefix = vec![];
                if let Some(c) = fill {
                    prefix.push(number_op("rg", c));
                }
                if let Some(c) = stroke {
                    prefix.push(number_op("RG", c));
                }
                if let Some(w) = stroke_width {
                    let mut painted = vec![];
                    for operation in body {
                        if matches!(
                            operation.operator.as_str(),
                            "S" | "s"
                                | "f"
                                | "F"
                                | "f*"
                                | "B"
                                | "B*"
                                | "b"
                                | "b*"
                                | "Tj"
                                | "TJ"
                                | "'"
                                | "\""
                        ) {
                            painted.push(number_op("w", &[*w]));
                        }
                        painted.push(operation);
                    }
                    body = painted;
                }
                if let Some(a) = opacity {
                    let id = doc.add_object(dictionary! {"Type"=>"ExtGState","ca"=>*a,"CA"=>*a});
                    let name = add_resource(doc, &mut resources, b"ExtGState", "PSOpacity", id)?;
                    let opacity_op = Operation::new("gs", vec![Object::Name(name)]);
                    let mut painted = vec![];
                    for operation in body {
                        if matches!(
                            operation.operator.as_str(),
                            "S" | "s"
                                | "f"
                                | "F"
                                | "f*"
                                | "B"
                                | "B*"
                                | "b"
                                | "b*"
                                | "Tj"
                                | "TJ"
                                | "\'"
                                | "\""
                                | "Do"
                                | "BI"
                                | "sh"
                        ) {
                            painted.push(opacity_op.clone());
                        }
                        painted.push(operation);
                    }
                    body = painted;
                }
                if node.info.kind == "path" {
                    for operation in &mut body {
                        operation.operator = match (
                            operation.operator.as_str(),
                            fill.is_some(),
                            stroke.is_some(),
                        ) {
                            ("S", true, _) => "B",
                            ("s", true, _) => "b",
                            ("f" | "F", _, true) => "B",
                            ("f*", _, true) => "B*",
                            (other, _, _) => other,
                        }
                        .into();
                    }
                }
                prefix.extend(body);
                body = prefix;
            }
            ObjectEdit::ReplaceText { text, size, color } => {
                let text = text
                    .replace('\t', "    ")
                    .replace("\r\n", "\n")
                    .replace('\r', "\n");
                let font = font::prepare(doc, context.fonts, &text)?;
                let name = add_resource(doc, &mut resources, b"Font", "PSFont", font.id)?;
                let first = node
                    .text
                    .as_ref()
                    .and_then(|t| t.first)
                    .ok_or_else(|| invalid("text block has no baseline"))?;
                let matrix = mul(inv(node.text.as_ref().unwrap().entry)?, first);
                let old_body = body;
                body = vec![
                    number_op("rg", color),
                    op("BT"),
                    Operation::new("Tf", vec![Object::Name(name), Object::Real(*size)]),
                    number_op("Tc", &[0.]),
                    number_op("Tw", &[0.]),
                    number_op("Tz", &[100.]),
                    number_op("Ts", &[0.]),
                    Operation::new("Tr", vec![Object::Integer(0)]),
                    number_op("TL", &[*size * 1.2]),
                ];
                for (index, line) in text.split('\n').enumerate() {
                    body.push(number_op(
                        "Tm",
                        &mul(matrix, translate(0., -(index as f32) * size * 1.2)),
                    ));
                    body.push(Operation::new("Tj", vec![font.encode(line)?]));
                }
                body.push(op("ET"));
                let begin = old_body
                    .iter()
                    .position(|operation| operation.operator == "BT")
                    .ok_or_else(|| invalid("selected text object lost BT"))?;
                let end = old_body
                    .iter()
                    .rposition(|operation| operation.operator == "ET")
                    .ok_or_else(|| invalid("selected text object lost ET"))?;
                let mut replacement = old_body[..begin].to_vec();
                replacement.extend(body);
                replacement.extend_from_slice(&old_body[end + 1..]);
                body = replacement;
            }
            ObjectEdit::Clip { rect } => {
                let inverse = inv(node.state.matrix)?;
                let points = [
                    point(inverse, rect[0], rect[1]),
                    point(inverse, rect[2], rect[1]),
                    point(inverse, rect[2], rect[3]),
                    point(inverse, rect[0], rect[3]),
                ];
                let mut prefix = vec![number_op("m", &points[0])];
                for p in &points[1..] {
                    prefix.push(number_op("l", p));
                }
                prefix.extend([op("h"), op("W"), op("n")]);
                prefix.extend(body);
                body = prefix;
            }
            _ => {}
        }
        if let Some(id) = context.image {
            let name = add_resource(doc, &mut resources, b"XObject", "PSImage", id)?;
            let paints = body
                .iter()
                .enumerate()
                .filter(|(_, operation)| matches!(operation.operator.as_str(), "Do" | "BI"))
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            if paints.len() != 1 {
                return Err(PdfError::Unsupported(
                    "image occurrence is not an isolated image paint".into(),
                ));
            }
            body[paints[0]] = Operation::new("Do", vec![Object::Name(name)]);
        }
        if duplicate {
            output.extend(draw_isolated(original, None));
        }
        let marker = context.marker();
        output.extend(tag(&marker, draw_isolated(&body, relative)));
        output.extend(replay);
        cursor = node.end;
    }
    output.extend_from_slice(&ops[cursor..]);
    encode(output.clone(), context.limit)?;
    Ok((output, resources))
}

fn object_form(doc: &mut Document, page: ObjectId, node: &Node, limit: usize) -> Result<ObjectId> {
    // Isolate the selected leaf, then reconstruct only its ancestry. Each Form
    // retains its own resources/Matrix/BBox, so names and inherited graphics state
    // remain meaningful without flattening or renaming foreign resource graphs.
    fn build(
        doc: &mut Document,
        ops: Vec<Operation>,
        resources: Dictionary,
        path: &[usize],
        node: &Node,
        depth: usize,
        limit: usize,
    ) -> Result<(Vec<Operation>, Dictionary)> {
        if depth == path.len() {
            return Ok((isolated_prefix(&ops, node)?, resources));
        }
        let index = path[depth];
        let name = ops[index].operands[0].as_name()?;
        let original = util::resolve(doc, util::dict(doc, resources.get(b"XObject")?)?.get(name)?)?
            .as_stream()?
            .clone();
        let child_resources = original
            .dict
            .get(b"Resources")
            .ok()
            .map(|v| util::dict(doc, v).cloned())
            .transpose()?
            .unwrap_or_else(|| resources.clone());
        let bytes = original.get_plain_content_with_limit(limit)?;
        let child_ops = Content::decode_strict(&bytes)?.operations;
        let (child_ops, child_resources) = build(
            doc,
            child_ops,
            child_resources,
            path,
            node,
            depth + 1,
            limit,
        )?;
        let id = doc.add_object(changed_stream(
            &original,
            child_ops,
            child_resources,
            limit,
        )?);
        let mut resources = resources;
        let name = add_resource(doc, &mut resources, b"XObject", "PSCopy", id)?;
        let mut ops = ops;
        ops[index] = Operation::new("Do", vec![Object::Name(name)]);
        let mut parent = node.clone();
        parent.start = index;
        parent.end = index + 1;
        parent.state.text_clip = false;
        Ok((isolated_prefix(&ops, &parent)?, resources))
    }
    let content = content::decode(doc, page, limit)?;
    let (ops, res) = build(
        doc,
        content.operations,
        util::page_resources(doc, page)?,
        &node.path,
        node,
        0,
        limit,
    )?;
    let bbox = pages::media_box(doc, page)?;
    Ok(doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","FormType"=>1,"BBox"=>util::array(&bbox),"Resources"=>res},encode(ops,limit)?)))
}

pub(crate) fn edit(
    doc: &mut Document,
    fonts: &mut FontState,
    page: ObjectId,
    targets: &[ObjectTarget],
    edit: &ObjectEdit,
    limit: usize,
    max_pages: usize,
    image: Option<ObjectId>,
) -> Result<EditOutcome> {
    let inventory = scan(doc, page, limit)?;
    let selected = selected_nodes(&inventory.nodes, targets)?;
    validate_edit(edit, &selected)?;
    for node in &inventory.nodes {
        if selected.contains(&node.info.id) {
            check_edit(node, edit)?;
            if image.is_some() && !node.info.capabilities.replace_image {
                return Err(PdfError::Unsupported(
                    "selected occurrence is not a replaceable image".into(),
                ));
            }
        }
    }
    let mut h = Hash(0xcbf29ce484222325);
    for target in targets {
        h.add(target.id.as_bytes());
        h.add(target.fingerprint.as_bytes());
    }
    let nonce = format!("ps:{:x}:{:016x}", doc.max_id + 1, h.0);
    if let ObjectEdit::CopyToPage {
        page: target_page,
        matrix,
        remove_original,
    } = edit
    {
        let destination = pages::at(doc, *target_page, max_pages)?;
        let chosen = inventory
            .nodes
            .iter()
            .filter(|n| selected.contains(&n.info.id))
            .collect::<Vec<_>>();
        let mut draws = vec![];
        let mut markers = vec![];
        for (index, node) in chosen.into_iter().enumerate() {
            let form = object_form(doc, page, node, limit)?;
            let name = util::add_resource(doc, destination, b"XObject", "PSCopy", form)?;
            let marker = format!("{nonce}:{index}");
            markers.push(marker.clone());
            draws.extend(tag(
                &marker,
                vec![
                    op("q"),
                    number_op("cm", matrix),
                    Operation::new("Do", vec![Object::Name(name)]),
                    op("Q"),
                ],
            ));
        }
        if *remove_original {
            let content = content::decode(doc, page, limit)?;
            let mut context = EditContext {
                nodes: &inventory.nodes,
                selected,
                edit: &ObjectEdit::Delete,
                nonce: nonce.clone(),
                next: 0,
                markers: vec![],
                limit,
                fonts,
                image: None,
            };
            let (ops, res) = rewrite_scope(
                doc,
                content.operations,
                util::page_resources(doc, page)?,
                &[],
                &mut context,
            )?;
            write_page(doc, page, ops, res, limit)?;
        }
        let id = content::append_isolated(doc, destination, encode(draws, limit)?)?;
        let result = scan(doc, destination, limit)?;
        return Ok(EditOutcome {
            object_id: Some(id.into()),
            object_ids: result
                .nodes
                .into_iter()
                .filter(|n| n.marker.as_ref().is_some_and(|m| markers.contains(m)))
                .map(|n| n.info.id)
                .collect(),
            warnings: vec![],
        });
    }
    let content = content::decode(doc, page, limit)?;
    let mut context = EditContext {
        nodes: &inventory.nodes,
        selected,
        edit,
        nonce,
        next: 0,
        markers: vec![],
        limit,
        fonts,
        image,
    };
    let (ops, res) = rewrite_scope(
        doc,
        content.operations,
        util::page_resources(doc, page)?,
        &[],
        &mut context,
    )?;
    let id = write_page(doc, page, ops, res, limit)?;
    let result = scan(doc, page, limit)?;
    let ids = result
        .nodes
        .into_iter()
        .filter(|n| {
            n.marker
                .as_ref()
                .is_some_and(|m| context.markers.contains(m))
        })
        .map(|n| n.info.id)
        .collect();
    Ok(EditOutcome {
        object_id: Some(id.into()),
        object_ids: ids,
        warnings: if matches!(edit, ObjectEdit::Delete) {
            vec!["Deleting a paint occurrence is not secure redaction; shared resources and previous source assets can retain its data.".into()]
        } else if matches!(edit, ObjectEdit::ReplaceText { .. }) {
            vec!["The selected text object was replaced using the explicitly registered font (or the engine's Helvetica fallback). Paragraphs outside this object are not reflowed.".into()]
        } else {
            vec![]
        },
    })
}

pub(crate) fn rgba_image(
    doc: &mut Document,
    width: u32,
    height: u32,
    bytes: &[u8],
    limit: usize,
) -> Result<ObjectId> {
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| invalid("image dimensions overflow"))?;
    let length = pixels
        .checked_mul(4)
        .ok_or_else(|| invalid("image dimensions overflow"))?;
    if width == 0 || height == 0 || pixels > 100_000_000 || length > limit || bytes.len() != length
    {
        return Err(invalid(
            "RGBA pixels must match positive bounded image dimensions",
        ));
    }
    let mut rgb = Vec::with_capacity(pixels * 3);
    let mut alpha = Vec::with_capacity(pixels);
    let mut transparent = false;
    for p in bytes.chunks_exact(4) {
        rgb.extend_from_slice(&p[..3]);
        alpha.push(p[3]);
        transparent |= p[3] != 255;
    }
    let mut dict = dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>width as i64,"Height"=>height as i64,"ColorSpace"=>"DeviceRGB","BitsPerComponent"=>8};
    if transparent {
        let mut mask = Stream::new(
            dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>width as i64,"Height"=>height as i64,"ColorSpace"=>"DeviceGray","BitsPerComponent"=>8},
            alpha,
        );
        mask.compress()?;
        let id = doc.add_object(mask);
        dict.set("SMask", id);
    }
    let mut stream = Stream::new(dict, rgb);
    stream.compress()?;
    Ok(doc.add_object(stream))
}

pub(crate) fn add_rgba(
    doc: &mut Document,
    page: ObjectId,
    width: u32,
    height: u32,
    bytes: &[u8],
    rect: Rect,
    limit: usize,
) -> Result<EditOutcome> {
    util::validate_rect(rect)?;
    let id = rgba_image(doc, width, height, bytes, limit)?;
    let name = util::add_resource(doc, page, b"XObject", "PSImage", id)?;
    let marker = format!("ps:add:{}", id.0);
    let operations = tag(
        &marker,
        vec![
            op("q"),
            number_op(
                "cm",
                &[
                    rect[2] - rect[0],
                    0.,
                    0.,
                    rect[3] - rect[1],
                    rect[0],
                    rect[1],
                ],
            ),
            Operation::new("Do", vec![Object::Name(name)]),
            op("Q"),
        ],
    );
    let stream = content::append_isolated(doc, page, encode(operations, limit)?)?;
    let object_ids = scan(doc, page, limit)?
        .nodes
        .into_iter()
        .filter(|n| n.marker.as_deref() == Some(&marker))
        .map(|n| n.info.id)
        .collect();
    Ok(EditOutcome {
        object_id: Some(stream.into()),
        object_ids,
        warnings: vec![],
    })
}
