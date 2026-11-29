//! Copy only a selected content/resource closure, never a source document catalog.
use crate::{error::invalid, PdfError, Result};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::HashMap;

pub(crate) struct CopiedForms {
    pub forms: Vec<ObjectId>,
    pub remap: HashMap<ObjectId, ObjectId>,
}

pub(crate) fn copy_forms(
    source: &Document,
    destination: &mut Document,
    forms: &[ObjectId],
    limit: usize,
    max_objects: usize,
) -> Result<CopiedForms> {
    struct Copier<'a> {
        source: &'a Document,
        target: &'a mut Document,
        ids: HashMap<ObjectId, ObjectId>,
        work: usize,
        limit: usize,
        max_objects: usize,
    }
    impl Copier<'_> {
        fn object(&mut self, value: &Object, depth: usize) -> Result<Object> {
            if depth > 128 {
                return Err(PdfError::Limit("clipboard resource depth".into()));
            }
            self.work = self
                .work
                .checked_add(1)
                .ok_or_else(|| invalid("clipboard work overflow"))?;
            if self.work > self.limit {
                return Err(PdfError::Limit("clipboard resource bytes/work".into()));
            }
            Ok(match value {
                Object::Reference(id) => {
                    let new = if let Some(id) = self.ids.get(id) {
                        *id
                    } else {
                        if self.ids.len() >= self.max_objects.min(100_000) {
                            return Err(PdfError::Limit("clipboard resource object count".into()));
                        }
                        let new = self.target.add_object(Object::Null);
                        self.ids.insert(*id, new);
                        let original = self.source.get_object(*id)?.clone();
                        let copied = self.object(&original, depth + 1)?;
                        self.target.objects.insert(new, copied);
                        new
                    };
                    Object::Reference(new)
                }
                Object::Dictionary(dict) => Object::Dictionary(self.dictionary(dict, depth + 1)?),
                Object::Stream(stream) => {
                    self.work = self
                        .work
                        .checked_add(stream.content.len())
                        .ok_or_else(|| invalid("clipboard bytes overflow"))?;
                    if self.work > self.limit {
                        return Err(PdfError::Limit("clipboard resource bytes".into()));
                    }
                    Object::Stream(Stream::new(
                        self.dictionary(&stream.dict, depth + 1)?,
                        stream.content.clone(),
                    ))
                }
                Object::Array(values) => Object::Array(
                    values
                        .iter()
                        .map(|v| self.object(v, depth + 1))
                        .collect::<Result<_>>()?,
                ),
                Object::Name(bytes) | Object::String(bytes, _) => {
                    self.work = self.work.saturating_add(bytes.len());
                    if self.work > self.limit {
                        return Err(PdfError::Limit("clipboard string bytes".into()));
                    }
                    value.clone()
                }
                _ => value.clone(),
            })
        }
        fn dictionary(&mut self, dict: &Dictionary, depth: usize) -> Result<Dictionary> {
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
            ) {
                return Err(PdfError::Unsupported("clipboard resource closure references document structure, actions, or attached files".into()));
            }
            let action = dict.get(b"S").and_then(Object::as_name).unwrap_or(b"");
            if matches!(
                action,
                b"JavaScript"
                    | b"Launch"
                    | b"GoTo"
                    | b"GoToR"
                    | b"GoToE"
                    | b"URI"
                    | b"SubmitForm"
                    | b"ImportData"
                    | b"Rendition"
                    | b"Movie"
                    | b"Sound"
                    | b"Hide"
                    | b"Named"
                    | b"SetOCGState"
                    | b"Thread"
                    | b"ResetForm"
            ) {
                return Err(PdfError::Unsupported(
                    "active document actions cannot enter an object clipboard".into(),
                ));
            }
            let mut result = Dictionary::new();
            for (key, value) in dict.iter() {
                // These keys link paint resources into document-level tagging or
                // private editing structures; preserve visual resources only.
                if matches!(
                    key.as_slice(),
                    b"StructParent" | b"StructParents" | b"PieceInfo"
                ) {
                    continue;
                }
                result.set(key.clone(), self.object(value, depth + 1)?);
            }
            Ok(result)
        }
    }
    let mut copier = Copier {
        source,
        target: destination,
        ids: HashMap::new(),
        work: 0,
        limit,
        max_objects,
    };
    let forms = forms
        .iter()
        .map(|id| {
            copier
                .object(&Object::Reference(*id), 0)?
                .as_reference()
                .map_err(Into::into)
        })
        .collect::<Result<_>>()?;
    Ok(CopiedForms {
        forms,
        remap: copier.ids,
    })
}
