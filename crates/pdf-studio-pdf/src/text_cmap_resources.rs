//! Caller-supplied CMap resources. Resolution has no network or OS dependency.
use super::*;

const RESOURCE_LIMIT: usize = 32 * 1024 * 1024;
const TOTAL_LIMIT: usize = 64 * 1024 * 1024;

#[derive(Clone)]
struct Resource {
    bytes: Arc<Vec<u8>>,
    map: Arc<PdfCMap>,
}

/// Named Adobe CMaps, in raw PostScript or PDF.js packed `.bcmap` form.
/// Parents may be registered later. Missing resources are reported by exact
/// name; neither character codes nor CIDs are guessed to be Unicode.
#[derive(Clone, Default)]
pub struct CMapRegistry {
    resources: BTreeMap<String, Resource>,
}

pub(super) fn validate_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 127
        || name.starts_with('.')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
    {
        return Err(invalid(
            "CMap resource name must contain 1–127 ASCII letters, digits, '-', '_', '+', or '.'",
        ));
    }
    Ok(())
}
fn local(bytes: &[u8], limit: usize) -> Result<PdfCMap> {
    if matches!(bytes.first(), Some(0..=5)) {
        binary::parse(bytes, limit)
    } else {
        PdfCMap::parse_raw(bytes, limit)
    }
}
fn builtin(name: &str) -> Option<PdfCMap> {
    match name {
        "Identity-H" => Some(PdfCMap::identity(false)),
        "Identity-V" => Some(PdfCMap::identity(true)),
        _ => None,
    }
}
impl CMapRegistry {
    pub fn register(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        validate_name(name)?;
        if builtin(name).is_some() {
            return Err(invalid(
                "Identity-H and Identity-V are intrinsic and cannot be replaced",
            ));
        }
        if self.resources.len() >= 256 && !self.resources.contains_key(name) {
            return Err(PdfError::Limit("registered CMap count".into()));
        }
        let total = self
            .resources
            .iter()
            .filter(|(key, _)| key.as_str() != name)
            .map(|(_, value)| value.bytes.len())
            .sum::<usize>()
            .saturating_add(bytes.len());
        if total > TOTAL_LIMIT {
            return Err(PdfError::Limit("registered CMap bytes".into()));
        }
        let map = local(bytes, RESOURCE_LIMIT)?;
        if map.spaces.is_empty() && map.base_name.is_none() {
            return Err(invalid(
                "registered CMap has no codespace or inherited parent",
            ));
        }
        let decoded = self
            .resources
            .iter()
            .filter(|(key, _)| key.as_str() != name)
            .map(|(_, value)| value.map.decoded_size())
            .sum::<usize>()
            .saturating_add(map.decoded_size());
        if decoded > 128 * 1024 * 1024 {
            return Err(PdfError::Limit("registered CMap decoded bytes".into()));
        }
        let entries = self
            .resources
            .iter()
            .filter(|(key, _)| key.as_str() != name)
            .map(|(_, value)| value.map.mappings.len())
            .sum::<usize>()
            .saturating_add(map.mappings.len());
        if entries > 2_000_000 {
            return Err(PdfError::Limit("registered CMap mapping count".into()));
        }
        self.resources.insert(
            name.to_owned(),
            Resource {
                bytes: Arc::new(bytes.to_vec()),
                map: Arc::new(map),
            },
        );
        Ok(())
    }
    pub fn get(&self, name: &str) -> Result<PdfCMap> {
        let mut budget = TOTAL_LIMIT;
        self.resolve(name, &mut BTreeSet::new(), &mut budget)
    }
    fn resolve(
        &self,
        name: &str,
        seen: &mut BTreeSet<String>,
        budget: &mut usize,
    ) -> Result<PdfCMap> {
        validate_name(name)?;
        if let Some(map) = builtin(name) {
            return Ok(map);
        }
        if seen.len() >= 16 {
            return Err(PdfError::Limit("named CMap inheritance depth".into()));
        }
        if !seen.insert(name.to_owned()) {
            return Err(invalid("cyclic named CMap inheritance"));
        }
        let resource = self.resources.get(name).ok_or_else(|| {
            PdfError::Unsupported(format!("CMap resource '{name}' is not registered"))
        })?;
        *budget = budget
            .checked_sub(resource.bytes.len())
            .ok_or_else(|| PdfError::Limit("resolved CMap bytes".into()))?;
        let mut map = (*resource.map).clone();
        if let Some(base) = map.base_name.take() {
            map.inherit(self.resolve(&base, seen, budget)?);
        }
        if map.mappings.len() > MAX_ENTRIES {
            return Err(PdfError::Limit("inherited CMap mappings".into()));
        }
        map.validate_spaces()?;
        map.index();
        seen.remove(name);
        Ok(map)
    }
    pub(super) fn parse(&self, bytes: &[u8], limit: usize) -> Result<PdfCMap> {
        let mut map = local(bytes, limit)?;
        if let Some(base) = map.base_name.take() {
            let mut budget = limit.saturating_sub(bytes.len());
            map.inherit(self.resolve(&base, &mut BTreeSet::new(), &mut budget)?);
        }
        if map.mappings.len() > MAX_ENTRIES {
            return Err(PdfError::Limit("inherited CMap mappings".into()));
        }
        map.validate_spaces()?;
        map.index();
        Ok(map)
    }
    fn missing(
        &self,
        name: &str,
        missing: &mut BTreeSet<String>,
        seen: &mut BTreeSet<String>,
    ) -> Result<()> {
        validate_name(name)?;
        if builtin(name).is_some() {
            return Ok(());
        }
        if seen.len() >= 16 {
            return Err(PdfError::Limit("named CMap inheritance depth".into()));
        }
        if !seen.insert(name.to_owned()) {
            return Err(invalid("cyclic named CMap inheritance"));
        }
        match self.resources.get(name) {
            Some(resource) => {
                if let Some(base) = &resource.map.base_name {
                    self.missing(base, missing, seen)?;
                }
            }
            None => {
                missing.insert(name.to_owned());
            }
        }
        seen.remove(name);
        Ok(())
    }
    /// Missing names required by document font encodings, ToUnicode maps and
    /// known Adobe CID collections. Requery after registering named parents.
    pub fn required(&self, doc: &Document) -> Result<Vec<String>> {
        let mut names = BTreeSet::new();
        let mut seen = HashSet::new();
        let mut budget = TOTAL_LIMIT;
        visit_document(doc, |dictionary| {
            if dictionary.get(b"Type").and_then(Object::as_name).ok() != Some(b"Font") {
                return Ok(());
            }
            if dictionary.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Type0") {
                dependencies(
                    doc,
                    dictionary.get(b"Encoding")?,
                    &mut names,
                    &mut seen,
                    &mut budget,
                    0,
                )?;
                if let Some(name) = collection_name(doc, dictionary)? {
                    names.insert(name);
                }
            }
            if let Ok(map) = dictionary.get(b"ToUnicode") {
                dependencies(doc, map, &mut names, &mut seen, &mut budget, 0)?;
            }
            Ok(())
        })?;
        let mut missing = BTreeSet::new();
        for name in names {
            self.missing(&name, &mut missing, &mut BTreeSet::new())?;
        }
        Ok(missing.into_iter().collect())
    }
    /// Make a clipboard/export graph independent of registered external CMaps.
    /// The graph is committed only after every encoding and Unicode map resolves.
    /// Existing font programs and glyph/CID assignments are preserved.
    pub fn embed_into_document(&self, doc: &mut Document) -> Result<()> {
        let missing = self.required(doc)?;
        if !missing.is_empty() {
            return Err(PdfError::Unsupported(format!(
                "CMap resources are not registered: {}",
                missing.join(", ")
            )));
        }
        let mut staged = doc.clone();
        let mut cache = BTreeMap::<Vec<u8>, lopdf::ObjectId>::new();
        let ids = doc.objects.keys().copied().collect::<Vec<_>>();
        for id in ids {
            let mut object = doc.get_object(id)?.clone();
            rewrite_object(doc, &mut staged, &mut object, self, &mut cache, 0)?;
            staged.objects.insert(id, object);
        }
        *doc = staged;
        Ok(())
    }
}

fn visit_document(
    doc: &Document,
    mut visitor: impl FnMut(&Dictionary) -> Result<()>,
) -> Result<()> {
    fn visit(
        object: &Object,
        visitor: &mut impl FnMut(&Dictionary) -> Result<()>,
        depth: usize,
        remaining: &mut usize,
    ) -> Result<()> {
        if depth > 64 {
            return Err(PdfError::Limit("font resource dictionary depth".into()));
        }
        *remaining = remaining
            .checked_sub(1)
            .ok_or_else(|| PdfError::Limit("font resource dictionary count".into()))?;
        match object {
            Object::Dictionary(dictionary) => {
                visitor(dictionary)?;
                for (_, value) in dictionary {
                    visit(value, visitor, depth + 1, remaining)?;
                }
            }
            Object::Stream(stream) => {
                visitor(&stream.dict)?;
                for (_, value) in &stream.dict {
                    visit(value, visitor, depth + 1, remaining)?;
                }
            }
            Object::Array(array) => {
                for value in array {
                    visit(value, visitor, depth + 1, remaining)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    let mut remaining = 2_000_000;
    for object in doc.objects.values() {
        visit(object, &mut visitor, 0, &mut remaining)?;
    }
    Ok(())
}
fn dependencies(
    doc: &Document,
    object: &Object,
    names: &mut BTreeSet<String>,
    seen: &mut HashSet<lopdf::ObjectId>,
    budget: &mut usize,
    depth: usize,
) -> Result<()> {
    if depth > 16 {
        return Err(PdfError::Limit("embedded CMap inheritance depth".into()));
    }
    if let Ok(id) = object.as_reference() {
        if !seen.insert(id) {
            return Ok(());
        }
    }
    match util::resolve(doc, object)? {
        Object::Name(name) => {
            let name =
                String::from_utf8(name.clone()).map_err(|_| invalid("CMap name is not ASCII"))?;
            validate_name(&name)?;
            names.insert(name);
        }
        Object::Stream(stream) => {
            let bytes = stream.get_plain_content_with_limit((*budget).min(RESOURCE_LIMIT))?;
            *budget = budget
                .checked_sub(bytes.len())
                .ok_or_else(|| PdfError::Limit("embedded CMap bytes".into()))?;
            let parsed = local(&bytes, RESOURCE_LIMIT)?;
            if let Some(base) = parsed.base_name {
                names.insert(base);
            }
            if let Ok(base) = stream.dict.get(b"UseCMap") {
                dependencies(doc, base, names, seen, budget, depth + 1)?;
            }
        }
        _ => return Err(invalid("CMap must be a name or stream")),
    }
    Ok(())
}

pub(super) fn collection_name(doc: &Document, font: &Dictionary) -> Result<Option<String>> {
    if font.has(b"ToUnicode")
        || font.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Type0")
    {
        return Ok(None);
    }
    let descendants = util::resolve(doc, font.get(b"DescendantFonts")?)?.as_array()?;
    let font = util::dict(
        doc,
        descendants
            .first()
            .ok_or_else(|| invalid("empty descendant font"))?,
    )?;
    let Ok(system) = font.get(b"CIDSystemInfo") else {
        return Ok(None);
    };
    let system = util::dict(doc, system)?;
    let registry = util::resolve(doc, system.get(b"Registry")?)?.as_str()?;
    let ordering = util::resolve(doc, system.get(b"Ordering")?)?.as_str()?;
    if registry == b"Adobe" && matches!(ordering, b"GB1" | b"CNS1" | b"Japan1" | b"Korea1") {
        return Ok(Some(format!(
            "Adobe-{}-UCS2",
            String::from_utf8_lossy(ordering)
        )));
    }
    Ok(None)
}

fn hex_code(value: u32, length: usize) -> String {
    format!("<{value:0width$X}>", width = length * 2)
}
fn hex_unicode(bytes: &[u8]) -> String {
    format!(
        "<{}>",
        bytes
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<String>()
    )
}
fn serialize(map: &PdfCMap, unicode: bool) -> Result<Vec<u8>> {
    let mut output = format!("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CMapName /PdfStudioResolved def\n/CMapType {} def\n/WMode {} def\n", if unicode { 2 } else { 1 }, map.writing_mode());
    for chunk in map.spaces.chunks(100) {
        output.push_str(&format!("{} begincodespacerange\n", chunk.len()));
        for range in chunk {
            output.push_str(&format!(
                "{} {}\n",
                hex_code(range.first, range.length),
                hex_code(range.last, range.length)
            ));
        }
        output.push_str("endcodespacerange\n");
    }
    if map.identity {
        output.push_str("1 begincidrange\n<0000> <FFFF> 0\nendcidrange\n");
    }
    for mapping in &map.mappings {
        let start = hex_code(mapping.source.first, mapping.source.length);
        let end = hex_code(mapping.source.last, mapping.source.length);
        match &mapping.target {
            Mapping::Cid(cid) => output.push_str(&format!(
                "1 begincidrange\n{start} {end} {cid}\nendcidrange\n"
            )),
            Mapping::Notdef(cid) => output.push_str(&format!(
                "1 beginnotdefrange\n{start} {end} {cid}\nendnotdefrange\n"
            )),
            Mapping::Unicode(bytes) => output.push_str(&format!(
                "1 beginbfrange\n{start} {end} {}\nendbfrange\n",
                hex_unicode(bytes)
            )),
            Mapping::UnicodeArray(array) => output.push_str(&format!(
                "1 beginbfrange\n{start} {end} [{}]\nendbfrange\n",
                array
                    .iter()
                    .map(|bytes| hex_unicode(bytes))
                    .collect::<Vec<_>>()
                    .join(" ")
            )),
        }
        if output.len() > RESOURCE_LIMIT {
            return Err(PdfError::Limit("serialized CMap bytes".into()));
        }
    }
    output.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    Ok(output.into_bytes())
}
fn stream(
    doc: &mut Document,
    map: &PdfCMap,
    unicode: bool,
    system: Option<Dictionary>,
    cache: &mut BTreeMap<Vec<u8>, lopdf::ObjectId>,
) -> Result<Object> {
    let bytes = serialize(map, unicode)?;
    let mut dictionary = dictionary! {"Type"=>"CMap","CMapName"=>"PdfStudioResolved","WMode"=>i64::from(map.writing_mode())};
    if let Some(system) = system {
        dictionary.set("CIDSystemInfo", system);
    }
    let mut key = format!("{:?}", dictionary).into_bytes();
    key.extend_from_slice(&bytes);
    if let Some(id) = cache.get(&key) {
        return Ok(Object::Reference(*id));
    }
    let mut stream = Stream::new(dictionary, bytes);
    stream.compress()?;
    let id = doc.add_object(stream);
    cache.insert(key, id);
    Ok(Object::Reference(id))
}
fn compose(encoding: &PdfCMap, unicode: &PdfCMap) -> Result<PdfCMap> {
    let mut sources = BTreeSet::new();
    if encoding.identity {
        for value in 0..=65535 {
            sources.insert((2, value));
        }
    }
    for mapping in &encoding.mappings {
        if !matches!(mapping.target, Mapping::Cid(_)) {
            continue;
        }
        for value in mapping.source.first..=mapping.source.last {
            sources.insert((mapping.source.length, value));
            if sources.len() > MAX_ENTRIES {
                return Err(PdfError::Limit("composed ToUnicode mappings".into()));
            }
        }
    }
    let mut result = PdfCMap {
        spaces: encoding.spaces.clone(),
        ..PdfCMap::default()
    };
    for (length, value) in sources {
        let Some(cid) = encoding.cid(&PdfCharacterCode { length, value }) else {
            continue;
        };
        let Some(text) = unicode.unicode(&PdfCharacterCode {
            length: 2,
            value: cid,
        })?
        else {
            continue;
        };
        let bytes = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        result.mappings.push(MapRange {
            source: CodeRange {
                length,
                first: value,
                last: value,
            },
            target: Mapping::Unicode(bytes),
        });
    }
    Ok(result)
}
fn rewrite_object(
    original: &Document,
    output: &mut Document,
    object: &mut Object,
    registry: &CMapRegistry,
    cache: &mut BTreeMap<Vec<u8>, lopdf::ObjectId>,
    depth: usize,
) -> Result<()> {
    if depth > 64 {
        return Err(PdfError::Limit("portable CMap resource nesting".into()));
    }
    let dictionary = match object {
        Object::Dictionary(dictionary) => dictionary,
        Object::Stream(stream) => &mut stream.dict,
        Object::Array(array) => {
            for item in array {
                rewrite_object(original, output, item, registry, cache, depth + 1)?;
            }
            return Ok(());
        }
        _ => return Ok(()),
    };
    let font = dictionary.get(b"Type").and_then(Object::as_name).ok() == Some(b"Font");
    if font && dictionary.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Type0") {
        let encoding = pdf_cmap(
            original,
            dictionary.get(b"Encoding")?,
            RESOURCE_LIMIT,
            &mut HashSet::new(),
            0,
            registry,
        )?;
        let system = util::resolve(original, dictionary.get(b"DescendantFonts")?)?
            .as_array()?
            .first()
            .and_then(|value| util::dict(original, value).ok())
            .and_then(|font| font.get(b"CIDSystemInfo").ok())
            .map(|value| util::dict(original, value).cloned())
            .transpose()?;
        if let Some(collection) = collection_name(original, dictionary)? {
            let unicode = compose(&encoding, &registry.get(&collection)?)?;
            dictionary.set("ToUnicode", stream(output, &unicode, true, None, cache)?);
        }
        dictionary.set("Encoding", stream(output, &encoding, false, system, cache)?);
    }
    // Resolve before rewriting a parent font so newly-created streams are not
    // mistakenly looked up in the original immutable graph.
    if let Some(value) = font
        .then(|| dictionary.get(b"ToUnicode").ok().cloned())
        .flatten()
    {
        let newly_created = value
            .as_reference()
            .is_ok_and(|id| !original.objects.contains_key(&id));
        if !newly_created {
            let unicode = pdf_cmap(
                original,
                &value,
                RESOURCE_LIMIT,
                &mut HashSet::new(),
                0,
                registry,
            )?;
            dictionary.set("ToUnicode", stream(output, &unicode, true, None, cache)?);
        }
    }
    for (_, value) in dictionary.iter_mut() {
        rewrite_object(original, output, value, registry, cache, depth + 1)?;
    }
    Ok(())
}
