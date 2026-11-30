//! Deterministic text search and page alignment. Geometric text occurrences are
//! reported with their native object identity; comparison is structural/content
//! evidence, not a claim of pixel-identical appearance in every renderer.
use crate::{
    error::invalid, objects, pages, util, CMapRegistry, ObjectTarget, PdfError, Rect, Result,
};
use lopdf::{Document, Object, ObjectId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchQuery {
    pub text: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub pages: Vec<usize>,
    pub max_results: usize,
}
impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            case_sensitive: false,
            whole_word: false,
            pages: vec![],
            max_results: 1_000,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchMatch {
    pub page: usize,
    pub target: ObjectTarget,
    pub bounds: Rect,
    pub text: String,
    pub byte_start: usize,
    pub byte_end: usize,
    pub editable: bool,
    pub font_size: f32,
    pub color: [f32; 3],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_frame: Option<crate::TextFrame>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_frame_matrix: Option<[f32; 6]>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchReport {
    pub matches: Vec<SearchMatch>,
    pub truncated: bool,
    pub pages_checked: usize,
    pub warnings: Vec<String>,
}

fn normalized(text: &str, sensitive: bool) -> (String, Vec<(usize, usize)>) {
    let mut normalized = String::new();
    let mut map = Vec::new();
    for (start, ch) in text.char_indices() {
        let end = start + ch.len_utf8();
        let value = if sensitive {
            ch.to_string()
        } else {
            ch.to_lowercase().collect()
        };
        normalized.push_str(&value);
        map.extend(std::iter::repeat_n((start, end), value.len()));
    }
    (normalized, map)
}
fn word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

pub(crate) fn search(
    doc: &Document,
    cmaps: &CMapRegistry,
    query: &SearchQuery,
    limit: usize,
    max_pages: usize,
) -> Result<SearchReport> {
    util::validate_text(&query.text)?;
    if query.text.is_empty()
        || query.text.len() > 4096
        || query.max_results == 0
        || query.max_results > 10_000
    {
        return Err(invalid(
            "search requires 1–4096 bytes and a result limit of 1–10000",
        ));
    }
    let pages = pages::list(doc, max_pages)?;
    let selection: Vec<usize> = if query.pages.is_empty() {
        (0..pages.len()).collect()
    } else {
        query.pages.clone()
    };
    let needle = normalized(&query.text, query.case_sensitive).0;
    let mut output = SearchReport {
        matches: vec![],
        truncated: false,
        pages_checked: 0,
        warnings: vec![],
    };
    let mut visited = HashSet::new();
    let mut result_bytes = 0usize;
    for page in selection {
        let id = *pages
            .get(page)
            .ok_or_else(|| invalid("search page index is out of range"))?;
        if !visited.insert(page) {
            continue;
        }
        output.pages_checked += 1;
        let objects = objects::inspect(doc, id, limit, cmaps)?;
        for object in objects {
            if !object.visible || object.kind == "form" {
                continue;
            }
            let Some(text) = &object.text else {
                continue;
            };
            let (haystack, offsets) = normalized(text, query.case_sensitive);
            let mut seen_ranges = HashSet::new();
            for (offset, _) in haystack.match_indices(&needle) {
                let start = offsets[offset].0;
                let end = offsets[offset + needle.len() - 1].1;
                // Never match half of a Unicode lowercase expansion.
                if (offset > 0 && offsets[offset - 1].0 == start)
                    || (offset + needle.len() < offsets.len()
                        && offsets[offset + needle.len()].1 == end)
                {
                    continue;
                }
                if query.whole_word
                    && (text[..start].chars().next_back().is_some_and(word)
                        || text[end..].chars().next().is_some_and(word))
                {
                    continue;
                }
                if !seen_ranges.insert((start, end)) {
                    continue;
                }
                if output.matches.len() == query.max_results
                    || result_bytes.saturating_add(text.len()) > 16 * 1024 * 1024
                {
                    output.truncated = true;
                    return Ok(output);
                }
                result_bytes += text.len();
                output.matches.push(SearchMatch {
                    page,
                    target: ObjectTarget {
                        id: object.id.clone(),
                        fingerprint: object.fingerprint.clone(),
                    },
                    bounds: object.bounds,
                    text: text.clone(),
                    byte_start: start,
                    byte_end: end,
                    editable: object.capabilities.replace_text,
                    font_size: object.font_size.unwrap_or(12.),
                    color: object.fill.unwrap_or([0., 0., 0.]),
                    text_frame: object.text_frame.clone(),
                    text_frame_matrix: object.text_frame_matrix,
                });
            }
        }
    }
    Ok(output)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ComparisonPage {
    pub before_page: Option<usize>,
    pub after_page: Option<usize>,
    pub kind: String,
    pub before_text: String,
    pub after_text: String,
    pub before_bounds: Vec<Rect>,
    pub after_bounds: Vec<Rect>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ComparisonReport {
    pub before_pages: usize,
    pub after_pages: usize,
    pub unchanged_pages: usize,
    pub changes: Vec<ComparisonPage>,
    pub scope: String,
}
struct PageSummary {
    digest: [u8; 32],
    text: String,
    objects: Vec<([u8; 32], Rect)>,
}

struct ComparisonBudget {
    nodes: usize,
    stream_bytes: usize,
    value_bytes: usize,
    text_bytes: usize,
    occurrences: usize,
    max_stream: usize,
}
impl ComparisonBudget {
    fn new(limit: usize) -> Self {
        Self {
            nodes: 1_000_000,
            stream_bytes: 128 * 1024 * 1024,
            value_bytes: 128 * 1024 * 1024,
            text_bytes: 16 * 1024 * 1024,
            occurrences: 100_000,
            max_stream: limit.min(32 * 1024 * 1024),
        }
    }
}

fn back_pointer(
    doc: &Document,
    dictionary: &lopdf::Dictionary,
    key: &[u8],
    value: &Object,
) -> bool {
    let kind = dictionary.get(b"Type").and_then(Object::as_name).ok();
    if key == b"Parent" && matches!(kind, Some(b"Page" | b"Pages")) {
        return true;
    }
    key == b"P"
        && dictionary.has(b"Subtype")
        && matches!(value, Object::Reference(_))
        && util::dict(doc, value)
            .is_ok_and(|target| target.get(b"Type").and_then(Object::as_name).ok() == Some(b"Page"))
}

fn hash_dictionary(
    doc: &Document,
    dictionary: &lopdf::Dictionary,
    digest: &mut Sha256,
    stack: &mut HashSet<ObjectId>,
    budget: &mut ComparisonBudget,
    depth: usize,
    decoded_stream: bool,
    stream: bool,
) -> Result<()> {
    let mut entries: Vec<_> = dictionary
        .iter()
        .filter(|(key, value)| {
            !back_pointer(doc, dictionary, key, value)
                && !(stream && key.as_slice() == b"Length")
                && !(decoded_stream && matches!(key.as_slice(), b"Filter" | b"DecodeParms"))
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    digest.update(b"dict");
    digest.update((entries.len() as u64).to_be_bytes());
    for (key, value) in entries {
        budget.value_bytes = budget
            .value_bytes
            .checked_sub(key.len())
            .ok_or_else(|| PdfError::Limit("comparison dictionary bytes".into()))?;
        digest.update((key.len() as u64).to_be_bytes());
        digest.update(key);
        hash_object(doc, value, digest, stack, budget, depth + 1)?;
    }
    Ok(())
}

fn resolved_filter_parameter(
    doc: &Document,
    value: &Object,
    depth: usize,
    budget: &mut ComparisonBudget,
) -> Result<Object> {
    if depth > 128 || budget.nodes == 0 {
        return Err(PdfError::Limit("comparison filter parameters".into()));
    }
    budget.nodes -= 1;
    Ok(match util::resolve(doc, value)? {
        Object::Array(values) => Object::Array(
            values
                .iter()
                .map(|v| resolved_filter_parameter(doc, v, depth + 1, budget))
                .collect::<Result<_>>()?,
        ),
        Object::Dictionary(dict) => {
            let mut out = lopdf::Dictionary::new();
            for (key, value) in dict.iter() {
                out.set(
                    key.clone(),
                    resolved_filter_parameter(doc, value, depth + 1, budget)?,
                );
            }
            Object::Dictionary(out)
        }
        Object::Stream(_) => {
            return Err(invalid("Stream filter parameters cannot contain a stream"))
        }
        value => value.clone(),
    })
}

// Resource names and object IDs are local to each document. Resolve references
// while hashing so renumbering alone never looks like a drawing change. Cycles
// receive a stable marker; parent pointers are not part of page appearance.
fn hash_object(
    doc: &Document,
    object: &Object,
    digest: &mut Sha256,
    stack: &mut HashSet<ObjectId>,
    budget: &mut ComparisonBudget,
    depth: usize,
) -> Result<()> {
    if depth > 128 || budget.nodes == 0 {
        return Err(PdfError::Limit("comparison resource traversal".into()));
    }
    budget.nodes -= 1;
    match object {
        Object::Reference(id) => {
            if !stack.insert(*id) {
                digest.update(b"cycle");
                return Ok(());
            }
            hash_object(doc, doc.get_object(*id)?, digest, stack, budget, depth + 1)?;
            stack.remove(id);
        }
        Object::Dictionary(dict) => {
            hash_dictionary(doc, dict, digest, stack, budget, depth, false, false)?
        }
        Object::Stream(stream) => {
            if stream.content.len() > budget.max_stream.min(budget.stream_bytes) {
                return Err(PdfError::Limit("comparison input stream bytes".into()));
            }
            let mut normalized = stream.clone();
            for key in [b"Filter".as_slice(), b"DecodeParms"] {
                if let Ok(value) = stream.dict.get(key) {
                    normalized.dict.set(
                        key.to_vec(),
                        resolved_filter_parameter(doc, value, 0, budget)?,
                    );
                }
            }
            let filters = if normalized.dict.has(b"Filter") {
                normalized.filters()?
            } else {
                Vec::new()
            };
            if filters.len() > 16 {
                return Err(PdfError::Limit("comparison stream filters".into()));
            }
            // Lossless decoding removes transport-only details. Other codecs
            // retain both encoded bytes and every filter parameter in the hash.
            let decoded = filters.iter().all(|name| {
                matches!(
                    *name,
                    b"FlateDecode"
                        | b"LZWDecode"
                        | b"ASCII85Decode"
                        | b"ASCIIHexDecode"
                        | b"RunLengthDecode"
                )
            });
            let maximum = budget.max_stream.min(budget.stream_bytes);
            let bytes = if decoded {
                normalized.get_plain_content_with_limit(maximum)?
            } else {
                if normalized.content.len() > maximum {
                    return Err(PdfError::Limit("comparison encoded stream bytes".into()));
                }
                normalized.content.to_vec()
            };
            budget.stream_bytes = budget
                .stream_bytes
                .checked_sub(bytes.len())
                .ok_or_else(|| PdfError::Limit("comparison aggregate stream bytes".into()))?;
            digest.update(b"stream");
            hash_dictionary(
                doc,
                &normalized.dict,
                digest,
                stack,
                budget,
                depth,
                decoded,
                true,
            )?;
            digest.update((bytes.len() as u64).to_be_bytes());
            digest.update(bytes);
        }
        Object::Array(values) => {
            digest.update(b"array");
            digest.update((values.len() as u64).to_be_bytes());
            for value in values {
                hash_object(doc, value, digest, stack, budget, depth + 1)?;
            }
        }
        Object::String(bytes, _) | Object::Name(bytes) => {
            budget.value_bytes = budget
                .value_bytes
                .checked_sub(bytes.len())
                .ok_or_else(|| PdfError::Limit("comparison object bytes".into()))?;
            digest.update(if matches!(object, Object::String(..)) {
                b"string".as_slice()
            } else {
                b"name".as_slice()
            });
            digest.update((bytes.len() as u64).to_be_bytes());
            digest.update(bytes);
        }
        Object::Integer(value) => {
            digest.update(b"integer");
            digest.update(value.to_be_bytes());
        }
        Object::Real(value) => {
            if !value.is_finite() {
                return Err(invalid("Non-finite comparison number"));
            }
            let exact = *value as f64;
            if exact.fract() == 0. && exact >= i64::MIN as f64 && exact < i64::MAX as f64 {
                digest.update(b"integer");
                digest.update((exact as i64).to_be_bytes());
            } else {
                digest.update(b"real");
                digest.update(value.to_bits().to_be_bytes());
            }
        }
        Object::Boolean(value) => {
            digest.update(if *value { b"true".as_slice() } else { b"false" });
        }
        Object::Null => {
            digest.update(b"null");
        }
    }
    Ok(())
}

fn summaries(
    doc: &Document,
    cmaps: &CMapRegistry,
    max_pages: usize,
    limit: usize,
) -> Result<Vec<PageSummary>> {
    let ids = pages::list(doc, max_pages)?;
    if ids.len() > 1_000 {
        return Err(PdfError::Limit(
            "compare at most 1000 pages per document".into(),
        ));
    }
    let mut output = Vec::new();
    let mut budget = ComparisonBudget::new(limit);
    for id in ids {
        let mut digest = Sha256::new();
        for value in pages::media_box(doc, id)?
            .into_iter()
            .chain(pages::crop_box(doc, id)?)
        {
            digest.update(value.to_bits().to_be_bytes());
        }
        digest.update(pages::rotation(doc, id)?.to_be_bytes());
        digest.update(pages::user_unit(doc, id)?.to_bits().to_be_bytes());
        let mut stack = HashSet::new();
        for key in [b"Contents".as_slice(), b"Resources", b"Annots"] {
            digest.update((key.len() as u64).to_be_bytes());
            digest.update(key);
            if let Some(value) = util::inherited(doc, id, key)? {
                digest.update(b"present");
                hash_object(doc, &value, &mut digest, &mut stack, &mut budget, 0)?;
            } else {
                digest.update(b"absent");
            }
        }
        let objects = objects::inspect(doc, id, limit, cmaps)?;
        let mut text = String::new();
        let mut occurrences = Vec::new();
        for object in objects
            .into_iter()
            .filter(|o| o.visible && o.kind != "form")
        {
            budget.occurrences = budget
                .occurrences
                .checked_sub(1)
                .ok_or_else(|| PdfError::Limit("comparison occurrence count".into()))?;
            if let Some(value) = &object.text {
                let added = value.len() + usize::from(!text.is_empty());
                if text.len().saturating_add(added) > 4 * 1024 * 1024 || added > budget.text_bytes {
                    return Err(PdfError::Limit("comparison text bytes".into()));
                }
                budget.text_bytes -= added;
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(value);
            }
            let key = format!(
                "{}|{:?}|{:?}|{:?}|{:?}",
                object.kind, object.text, object.bounds, object.fill, object.stroke
            );
            occurrences.push((Sha256::digest(key.as_bytes()).into(), object.bounds));
        }
        output.push(PageSummary {
            digest: digest.finalize().into(),
            text,
            objects: occurrences,
        });
    }
    Ok(output)
}

fn changed_bounds(page: Option<&PageSummary>, other: Option<&PageSummary>) -> Vec<Rect> {
    let Some(page) = page else {
        return Vec::new();
    };
    let mut counts = HashMap::new();
    if let Some(other) = other {
        for (key, _) in &other.objects {
            *counts.entry(key).or_insert(0usize) += 1;
        }
    }
    let mut bounds = Vec::new();
    for (key, rect) in &page.objects {
        if let Some(count) = counts.get_mut(key).filter(|count| **count > 0) {
            *count -= 1;
        } else {
            bounds.push(*rect);
        }
    }
    bounds
}

pub(crate) fn compare(
    before: &Document,
    after: &Document,
    cmaps: &CMapRegistry,
    max_pages: usize,
    limit: usize,
) -> Result<ComparisonReport> {
    let a = summaries(before, cmaps, max_pages, limit)?;
    let b = summaries(after, cmaps, max_pages, limit)?;
    let n = b.len() + 1;
    let mut lcs = vec![0u16; (a.len() + 1) * n];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i * n + j] = if a[i].digest == b[j].digest {
                lcs[(i + 1) * n + j + 1] + 1
            } else {
                lcs[(i + 1) * n + j].max(lcs[i * n + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut anchors = Vec::new();
    while i < a.len() && j < b.len() {
        if a[i].digest == b[j].digest {
            anchors.push((i, j));
            i += 1;
            j += 1;
        } else if lcs[(i + 1) * n + j] >= lcs[i * n + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    let unchanged_pages = anchors.len();
    anchors.push((a.len(), b.len()));
    let mut changes = Vec::new();
    let (mut old, mut new) = (0, 0);
    for (end_a, end_b) in anchors {
        while old < end_a || new < end_b {
            let left = (old < end_a).then_some(old);
            let right = (new < end_b).then_some(new);
            let left_page = left.map(|i| &a[i]);
            let right_page = right.map(|j| &b[j]);
            let mut before_bounds = changed_bounds(left_page, right_page);
            let mut after_bounds = changed_bounds(right_page, left_page);
            if before_bounds.is_empty() && after_bounds.is_empty() {
                // A resource or annotation change can affect unchanged drawing
                // operators; conservatively highlight their visible occurrences.
                if let Some(page) = left_page {
                    before_bounds = page.objects.iter().map(|(_, r)| *r).collect();
                }
                if let Some(page) = right_page {
                    after_bounds = page.objects.iter().map(|(_, r)| *r).collect();
                }
            }
            changes.push(ComparisonPage {
                before_page: left,
                after_page: right,
                kind: if left.is_none() {
                    "added"
                } else if right.is_none() {
                    "removed"
                } else {
                    "changed"
                }
                .into(),
                before_text: left_page.map(|p| p.text.clone()).unwrap_or_default(),
                after_text: right_page.map(|p| p.text.clone()).unwrap_or_default(),
                before_bounds,
                after_bounds,
            });
            if left.is_some() {
                old += 1;
            }
            if right.is_some() {
                new += 1;
            }
        }
        old = end_a + 1;
        new = end_b + 1;
    }
    Ok(ComparisonReport { before_pages: a.len(), after_pages: b.len(), unchanged_pages, changes, scope: "Aligned page content streams, resolved resources, page geometry and annotation objects; text/object bounds identify changed occurrences. This is not a raster pixel or semantic equivalence certification.".into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{dictionary, Dictionary, Stream};
    fn fingerprint(object: Object) -> Result<[u8; 32]> {
        let mut digest = Sha256::new();
        hash_object(
            &Document::with_version("1.7"),
            &object,
            &mut digest,
            &mut HashSet::new(),
            &mut ComparisonBudget::new(32 * 1024 * 1024),
            0,
        )?;
        Ok(digest.finalize().into())
    }
    #[test]
    fn comparison_hash_frames_nested_dictionaries_and_exact_large_integers() {
        let left = Object::Dictionary(dictionary! {"A"=>dictionary!{"B"=>1},"C"=>2});
        let right = Object::Dictionary(dictionary! {"A"=>dictionary!{"B"=>1,"C"=>2}});
        assert_ne!(fingerprint(left).unwrap(), fingerprint(right).unwrap());
        assert_ne!(
            fingerprint(Object::Integer(9_007_199_254_740_992)).unwrap(),
            fingerprint(Object::Integer(9_007_199_254_740_993)).unwrap()
        );
        assert_eq!(
            fingerprint(Object::Integer(42)).unwrap(),
            fingerprint(Object::Real(42.)).unwrap()
        );
    }
    #[test]
    fn comparison_does_not_discard_meaningful_policy_or_filter_dictionary_entries() {
        for key in ["P", "Parent", "Filter", "DecodeParms", "Length"] {
            let mut left = Dictionary::new();
            left.set(key, "First");
            let mut right = Dictionary::new();
            right.set(key, "Second");
            assert_ne!(
                fingerprint(left.into()).unwrap(),
                fingerprint(right.into()).unwrap(),
                "{key}"
            );
        }
    }
    #[test]
    fn comparison_decodes_lossless_streams_and_keeps_opaque_codec_parameters() {
        let plain = Stream::new(Dictionary::new(), vec![b'A'; 1024]);
        let mut compressed = plain.clone();
        compressed.compress().unwrap();
        assert_eq!(
            fingerprint(plain.into()).unwrap(),
            fingerprint(compressed.into()).unwrap()
        );
        let left = Stream::new(
            dictionary! {"Filter"=>"DCTDecode","DecodeParms"=>dictionary!{"ColorTransform"=>0}},
            vec![1, 2, 3],
        );
        let right = Stream::new(
            dictionary! {"Filter"=>"DCTDecode","DecodeParms"=>dictionary!{"ColorTransform"=>1}},
            vec![1, 2, 3],
        );
        assert_ne!(
            fingerprint(left.into()).unwrap(),
            fingerprint(right.into()).unwrap()
        );
        assert!(
            fingerprint(Stream::new(dictionary! {"Filter"=>12}, vec![1, 2, 3]).into()).is_err()
        );
    }
    #[test]
    fn comparison_tracks_duplicate_occurrences_with_multiplicity() {
        let key = [7u8; 32];
        let rect = [0., 0., 10., 10.];
        let before = PageSummary {
            digest: [1; 32],
            text: String::new(),
            objects: vec![(key, rect), (key, rect)],
        };
        let after = PageSummary {
            digest: [2; 32],
            text: String::new(),
            objects: vec![(key, rect)],
        };
        assert_eq!(changed_bounds(Some(&before), Some(&after)), vec![rect]);
        assert!(changed_bounds(Some(&after), Some(&before)).is_empty());
    }
    #[test]
    fn comparison_enforces_the_remaining_stream_budget_before_decoding() {
        let mut stream = Stream::new(Dictionary::new(), vec![42; 4096]);
        stream.compress().unwrap();
        let mut budget = ComparisonBudget::new(4096);
        budget.stream_bytes = 4095;
        assert!(hash_object(
            &Document::with_version("1.7"),
            &stream.into(),
            &mut Sha256::new(),
            &mut HashSet::new(),
            &mut budget,
            0
        )
        .is_err());
    }
}
