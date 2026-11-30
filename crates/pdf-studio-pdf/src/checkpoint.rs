//! Immutable source segments and bounded incremental working checkpoints.
//! A compact export always rewrites the reachable current graph.
use crate::{error::invalid, PdfError, Result};
use lopdf::{Dictionary, Document, Object, ObjectId, StreamData, Writer};
use std::{collections::HashMap, io::Write, sync::Arc};

const MAX_INCREMENTAL_REVISIONS: usize = 64;
const MAX_INCREMENTAL_BYTES: usize = 16 * 1024 * 1024;
const MIN_INCREMENTAL_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckpointKind {
    Append,
    Replace,
    Unchanged,
}

/// A complete immutable revision represented by a replacement or appended tail.
/// For `Append`, concatenate `bytes` after exactly `base_length` source bytes.
/// For `Replace`, `bytes` contains the complete new PDF. `Unchanged` has no bytes.
#[derive(Clone, Debug)]
pub struct CheckpointDelta {
    pub kind: CheckpointKind,
    pub base_length: usize,
    pub bytes: Vec<u8>,
    pub length: usize,
    pub changed_objects: usize,
}

pub(crate) struct SourceSnapshot {
    segments: Vec<Arc<Vec<u8>>>,
    length: usize,
    compact_length: usize,
}

impl SourceSnapshot {
    pub fn new(bytes: Arc<Vec<u8>>) -> Self {
        let length = bytes.len();
        Self {
            segments: vec![bytes],
            length,
            compact_length: length,
        }
    }
    pub fn len(&self) -> usize {
        self.length
    }
    pub fn to_vec(&self) -> Vec<u8> {
        let mut result = Vec::with_capacity(self.length);
        for segment in &self.segments {
            result.extend_from_slice(segment);
        }
        result
    }
    pub fn append(&mut self, bytes: Vec<u8>) {
        self.length += bytes.len();
        self.segments.push(Arc::new(bytes));
    }
    pub fn append_budget(&self, document: &Document, max_input_bytes: usize) -> Option<usize> {
        let growth_limit =
            (self.compact_length / 4).clamp(MIN_INCREMENTAL_BYTES, MAX_INCREMENTAL_BYTES);
        let eligible = self.segments[0].starts_with(b"%PDF-")
            && document.xref_start > 0
            && document.xref_start < self.length
            && document.xref_recovery.is_none()
            && document.linearization.is_none()
            && document.encryption_state.is_none()
            && !document.is_encrypted()
            && document.xref_section_count < MAX_INCREMENTAL_REVISIONS
            && self.length <= u32::MAX as usize
            && self.length <= max_input_bytes;
        eligible.then(|| {
            growth_limit
                .saturating_sub(self.length.saturating_sub(self.compact_length))
                .min((u32::MAX as usize).saturating_sub(self.length))
                .min(max_input_bytes.saturating_sub(self.length))
        })
    }
}

pub(crate) struct IncrementalOutput {
    pub bytes: Vec<u8>,
    pub xref_start: usize,
    pub changed_objects: usize,
    pub catalog_version: Option<(ObjectId, Object)>,
}

/// Construct a tail without mutating the working graph. Object equality shares
/// stream byte ranges, so unchanged large payloads take constant comparison work.
pub(crate) fn incremental_output(
    document: &Document,
    baseline: &Document,
    base_length: usize,
    budget: usize,
) -> Result<Option<IncrementalOutput>> {
    let mut target = AppendWriter {
        bytes: Vec::with_capacity(budget.min(4096)),
        budget,
        exceeded: false,
    };
    let result = write_incremental(document, baseline, base_length, &mut target);
    if target.exceeded {
        Ok(None)
    } else {
        result
    }
}

struct AppendWriter {
    bytes: Vec<u8>,
    budget: usize,
    exceeded: bool,
}
impl AppendWriter {
    fn len(&self) -> usize {
        self.bytes.len()
    }
}
impl Write for AppendWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.budget.saturating_sub(self.bytes.len()) {
            self.exceeded = true;
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "incremental checkpoint budget",
            ));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn write_incremental(
    document: &Document,
    baseline: &Document,
    base_length: usize,
    bytes: &mut AppendWriter,
) -> Result<Option<IncrementalOutput>> {
    if baseline
        .objects
        .keys()
        .any(|id| !document.objects.contains_key(id))
    {
        // Removed objects must not be resurrected through a previous xref entry.
        // A rewrite also removes their historical bytes from the new source.
        return Ok(None);
    }
    let mut catalog_version = None;
    if document.version > baseline.version {
        let root = document.trailer.get(b"Root")?.as_reference()?;
        let mut catalog = document.get_object(root)?.as_dict()?.clone();
        let existing = catalog.get(b"Version").and_then(Object::as_name).ok();
        if existing.is_none_or(|value| value < document.version.as_bytes()) {
            catalog.set(
                "Version",
                Object::Name(document.version.as_bytes().to_vec()),
            );
            catalog_version = Some((root, Object::Dictionary(catalog)));
        }
    }
    let mut objects = document
        .objects
        .iter()
        .filter_map(|(&id, object)| {
            if matches!(object.type_name(), Ok(b"ObjStm" | b"XRef" | b"Linearized")) {
                return None;
            }
            let object = catalog_version
                .as_ref()
                .filter(|(root, _)| *root == id)
                .map(|(_, object)| object)
                .unwrap_or(object);
            (baseline.objects.get(&id) != Some(object)).then_some((id, object))
        })
        .peekable();
    if objects.peek().is_none() && document.trailer == baseline.trailer {
        return Ok(Some(IncrementalOutput {
            bytes: Vec::new(),
            xref_start: document.xref_start,
            changed_objects: 0,
            catalog_version,
        }));
    }
    // Always frame the tail separately, including when the prior EOF had a newline.
    bytes.write_all(b"\n")?;
    let mut offsets = Vec::new();
    for ((number, generation), object) in objects.by_ref() {
        let offset = base_length
            .checked_add(bytes.len())
            .ok_or_else(|| PdfError::Limit("incremental PDF offset".into()))?;
        if offset > u32::MAX as usize {
            return Ok(None);
        }
        offsets.push((number, generation, offset));
        write!(
            bytes,
            "{number} {generation} obj\n{}",
            if Writer::need_separator(object) {
                " "
            } else {
                ""
            }
        )?;
        Writer::write_object(bytes, object)?;
        writeln!(
            bytes,
            "{}\nendobj",
            if Writer::need_end_separator(object) {
                " "
            } else {
                ""
            }
        )?;
    }
    let xref_start = base_length
        .checked_add(bytes.len())
        .ok_or_else(|| PdfError::Limit("incremental PDF offset".into()))?;
    // A conventional xref section can follow either a table or a stream. The
    // old entries, including compressed objects, remain reachable via /Prev.
    write!(bytes, "xref\n0 1\n0000000000 65535 f \n")?;
    let mut start = 0;
    while start < offsets.len() {
        let mut end = start + 1;
        while end < offsets.len() && offsets[end].0 == offsets[end - 1].0.saturating_add(1) {
            end += 1;
        }
        writeln!(bytes, "{} {}", offsets[start].0, end - start)?;
        for &(_, generation, offset) in &offsets[start..end] {
            writeln!(bytes, "{offset:010} {generation:05} n ")?;
        }
        start = end;
    }
    let mut trailer = plain_trailer(&document.trailer);
    trailer.set("Size", i64::from(document.max_id) + 1);
    trailer.set("Prev", document.xref_start as i64);
    bytes.write_all(b"trailer\n")?;
    Writer::write_object(bytes, &Object::Dictionary(trailer))?;
    write!(bytes, "\nstartxref\n{xref_start}\n%%EOF")?;
    Ok(Some(IncrementalOutput {
        bytes: std::mem::take(&mut bytes.bytes),
        xref_start,
        changed_objects: offsets.len(),
        catalog_version,
    }))
}

pub(crate) fn plain_trailer(source: &Dictionary) -> Dictionary {
    let mut trailer = source.clone();
    for key in [
        b"Prev".as_slice(),
        b"XRefStm",
        b"Type",
        b"W",
        b"Index",
        b"Filter",
        b"DecodeParms",
        b"Length",
    ] {
        trailer.remove(key);
    }
    trailer
}

pub(crate) fn saved_xref(bytes: &[u8]) -> Result<usize> {
    let tail = &bytes[bytes.len().saturating_sub(128)..];
    let position = tail
        .windows(9)
        .rposition(|part| part == b"startxref")
        .ok_or_else(|| invalid("writer omitted startxref"))?;
    let value = std::str::from_utf8(&tail[position + 9..])
        .map_err(|_| invalid("invalid writer xref suffix"))?
        .split_whitespace()
        .next()
        .ok_or_else(|| invalid("writer omitted xref offset"))?;
    value
        .parse()
        .map_err(|_| invalid("invalid writer xref offset"))
}

/// Count serialized bytes without reading or copying stream payloads. Exact
/// reservation avoids Vec's geometric growth doubling a large output buffer,
/// and avoids retaining an oversized source-sized allocation after sanitizing.
pub(crate) fn serialized_len(document: &mut Document) -> Result<usize> {
    struct Counter(usize);
    impl Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self
                .0
                .checked_add(bytes.len())
                .ok_or_else(|| std::io::Error::other("PDF output size overflow"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut target = Counter(0);
    document.save_to(&mut target)?;
    Ok(target.0)
}

/// Records the exact serialized location of each shared payload. A compact
/// checkpoint can then point its streams at its new source without reparsing,
/// and release source allocations that contained deleted history/private data.
pub(crate) struct SnapshotWriter {
    pub bytes: Vec<u8>,
    locations: HashMap<(usize, usize), Option<usize>>,
}
impl SnapshotWriter {
    pub fn new(document: &Document, capacity: usize) -> Self {
        let locations = document
            .objects
            .values()
            .filter_map(|object| object.as_stream().ok())
            .filter(|stream| !stream.content.is_empty())
            .map(|stream| {
                (
                    (stream.content.as_ptr() as usize, stream.content.len()),
                    None,
                )
            })
            .collect();
        Self {
            bytes: Vec::with_capacity(capacity),
            locations,
        }
    }
    pub fn rebind(&self, document: &mut Document, source: Arc<Vec<u8>>) {
        for object in document.objects.values_mut() {
            if let Ok(stream) = object.as_stream_mut() {
                if stream.content.is_empty() {
                    stream.content = StreamData::default();
                    continue;
                }
                let key = (stream.content.as_ptr() as usize, stream.content.len());
                if let Some(Some(start)) = self.locations.get(&key) {
                    stream.content =
                        StreamData::from_shared(source.clone(), *start..*start + key.1);
                }
            }
        }
    }
}
impl Write for SnapshotWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if let Some(position) = self
            .locations
            .get_mut(&(bytes.as_ptr() as usize, bytes.len()))
        {
            position.get_or_insert(self.bytes.len());
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oversized_stream_is_rejected_before_copying_its_payload() {
        let mut target = AppendWriter {
            bytes: Vec::new(),
            budget: 1024,
            exceeded: false,
        };
        target.write_all(b"object header").unwrap();
        let before = target.bytes.clone();
        assert!(target.write_all(&vec![17; 2 * 1024 * 1024]).is_err());
        assert!(target.exceeded);
        assert_eq!(target.bytes, before);
    }
}
