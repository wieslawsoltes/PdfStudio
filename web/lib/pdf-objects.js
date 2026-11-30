import { isEdited } from './model.js';
import {
  affine,
  approximatelyEqual,
  boundsTransform,
  flipTransform,
  multiply,
  objectPageGeometry,
  point,
  pdfObjectBounds,
  pdfObjectHit,
  pdfObjectClips,
  rect,
  rotationTransform,
  transformRect,
  unionBounds,
  viewDeltaToPdf,
} from './pdf-objects-geometry.js';
import {
  transformPath,
  pathPoint,
  movePathNode,
  insertPathNode,
  deletePathNode,
  convertPathNode,
} from './pdf-paths.js';
import { PdfTextFrameDraft, TEXT_FRAME_DRAFT } from './pdf-text-frame.js';

export const OBJECT_DRAFT = Object.freeze({
  ...TEXT_FRAME_DRAFT,
  objectX: '0',
  objectY: '0',
  objectWidth: '100',
  objectHeight: '100',
  objectRotation: '0',
  objectFill: '#202020',
  objectStroke: '#202020',
  objectStrokeWidth: '1',
  objectOpacity: '1',
  objectText: '',
  objectFontSize: '12',
  objectMultiSelect: 'false',
  objectKeepAspect: 'false',
  objectSelectionFilter: 'all',
  objectSelectionDrag: 'auto',
  objectMarqueeMode: 'directional',
  objectSelectThrough: 'true',
  objectSnap: 'true',
  objectSnapPage: 'true',
  objectAlignReference: 'selection',
  objectDistribution: 'gaps',
  objectListPage: '0',
  objectCropLeft: '0',
  objectCropTop: '0',
  objectCropRight: '0',
  objectCropBottom: '0',
  objectPathMode: 'object',
  objectNodeSegment: '0',
  objectNodeHandle: 'anchor',
  objectNodeX: '0',
  objectNodeY: '0',
});

const number = (value, label, minimum = -1e7, maximum = 1e7) => {
  const result = Number(value);
  if (
    String(value).trim() === '' ||
    !Number.isFinite(result) ||
    result < minimum ||
    result > maximum
  )
    throw new Error(`${label} must be between ${minimum} and ${maximum}.`);
  return result;
};
const format = (value) => String(Math.round(value * 1000) / 1000);
const hex = (value) =>
  Array.isArray(value) && value.length === 3
    ? '#' +
      value
        .map((v) =>
          Math.round(Math.max(0, Math.min(1, v)) * 255)
            .toString(16)
            .padStart(2, '0'),
        )
        .join('')
    : '#202020';
function color(value) {
  if (!/^#[0-9a-f]{6}$/i.test(value)) throw new Error('Choose a six-digit hexadecimal color.');
  return [1, 3, 5].map((offset) => parseInt(value.slice(offset, offset + 2), 16) / 255);
}
const target = (object) => ({ id: object.id, fingerprint: object.fingerprint });
const selectionFilters = new Set(['all', 'text', 'image', 'path', 'form', 'shading']);
const selectionOptions = {
  objectSelectionDrag: ['auto', 'marquee', 'pan'],
  objectMarqueeMode: ['directional', 'intersect', 'contain'],
  objectSelectThrough: ['true', 'false'],
  objectSnap: ['true', 'false'],
  objectSnapPage: ['true', 'false'],
};
const sameIds = (a, b) => a.length === b.length && a.every((id, index) => id === b[index]);

// Match authored appearance, not resource/occurrence identity or geometry.
// Rounding avoids changing a selection merely because f32 PDF metadata crosses
// the JSON boundary with an insignificant binary representation difference.
const styleNumber = (value) =>
  typeof value === 'number' && Number.isFinite(value) ? Math.round(value * 1e5) / 1e5 : null;
const styleColor = (value) => (Array.isArray(value) ? value.map(styleNumber) : null);
function appearanceSignature(object) {
  return JSON.stringify({
    kind: object.kind,
    fill: styleColor(object.fill),
    stroke: styleColor(object.stroke),
    strokeWidth: styleNumber(object.stroke_width),
    opacity: styleNumber(object.opacity ?? 1),
    paint: object.path?.paint ?? null,
    fontSize: styleNumber(object.font_size),
    runs: [
      ...new Set(
        (object.text_runs || []).map((run) =>
          JSON.stringify({
            font: run.font,
            size: styleNumber(run.size),
            color: styleColor(run.color),
            weight: run.weight,
            italic: run.italic ?? false,
            letterSpacing: styleNumber(run.letter_spacing ?? 0),
            wordSpacing: styleNumber(run.word_spacing ?? 0),
            baselineShift: styleNumber(run.baseline_shift ?? 0),
            underline: run.underline ?? false,
            strike: run.strike ?? false,
          }),
        ),
      ),
    ].sort(),
  });
}

/** Ephemeral selection and clipboard; only committed PDF revisions enter project history. */
export class PdfObjectWorkspace {
  constructor(editing) {
    this.editing = editing;
    this.items = [];
    this.rawClips = [];
    this.clips = [];
    this.viewGeometryKey = '';
    this.byId = new Map();
    this.orderById = new Map();
    this.childrenById = new Map();
    this.ancestorCache = new Map();
    this.ids = new Set();
    this.binding = '';
    this.revision = '';
    this.clipboard = null;
    this.fontName = 'DejaVu Sans';
    this.textDraft = new PdfTextFrameDraft(this);
    this.nodeBinding = '';
    this.selectionRevision = 0;
    this.isolationId = null;
    this.hitStack = [];
    this.approximateHitIds = new Set();
    this.selectionPoolCache = null;
    this.selectionListOrder = new Map();
  }
  get studio() {
    return this.editing.studio;
  }
  get draft() {
    return this.editing.draft;
  }
  geometry() {
    return objectPageGeometry(this.studio.page, this.editing.info?.pages[this.studio.page.pdfPage]);
  }
  currentBinding() {
    const page = this.studio.page;
    return page?.pdfSourceId
      ? `${this.studio.document.id}:${page.id}:${page.pdfSourceId}:${page.pdfPage}`
      : '';
  }
  inspect(objects, epoch, clips = []) {
    const binding = this.currentBinding();
    if (binding !== this.binding) {
      this.ids.clear();
      this.isolationId = null;
    }
    this.binding = binding;
    this.revision = `${binding}:${epoch}`;
    const geometry = this.geometry();
    this.rawClips = clips;
    this.clips = pdfObjectClips(clips, geometry);
    this.viewGeometryKey = JSON.stringify(geometry.pdfToView);
    this.items = objects.map((object) => ({
      ...object,
      viewBounds: pdfObjectBounds(object, geometry),
      viewPath: object.path ? transformPath(object.path, geometry.pdfToView) : null,
      viewHit: pdfObjectHit(object, geometry),
    }));
    this.byId = new Map(this.items.map((object) => [object.id, object]));
    this.orderById = new Map(this.items.map((object, index) => [object.id, index]));
    this.childrenById = new Map();
    this.ancestorCache.clear();
    for (const object of this.items) {
      if (!object.parent_id) continue;
      const children = this.childrenById.get(object.parent_id) || [];
      children.push(object.id);
      this.childrenById.set(object.parent_id, children);
    }
    if (this.isolationId && this.byId.get(this.isolationId)?.kind !== 'form')
      this.isolationId = null;
    this.hitStack = [];
    this.approximateHitIds.clear();
    this.selectionPoolCache = null;
    this.selectionRevision++;
    this.ids = new Set(
      this.items.filter((object) => this.ids.has(object.id)).map((object) => object.id),
    );
    this.updateDraft();
  }
  refreshProjection() {
    const geometry = this.geometry(),
      key = JSON.stringify(geometry.pdfToView);
    if (key === this.viewGeometryKey) return;
    this.viewGeometryKey = key;
    this.clips = pdfObjectClips(this.rawClips, geometry);
    this.items = this.items.map((object) => ({
      ...object,
      viewBounds: pdfObjectBounds(object, geometry),
      viewPath: object.path ? transformPath(object.path, geometry.pdfToView) : null,
      viewHit: pdfObjectHit(object, geometry),
    }));
    this.byId = new Map(this.items.map((object) => [object.id, object]));
    this.selectionPoolCache = null;
    this.hitStack = [];
    this.approximateHitIds.clear();
    this.selectionRevision++;
  }
  selected() {
    return [...this.ids]
      .map((id) => this.byId.get(id))
      .filter(Boolean)
      .sort((a, b) => this.orderById.get(a.id) - this.orderById.get(b.id));
  }
  snapshot(loaded) {
    const active = loaded && this.binding === this.currentBinding();
    if (active) this.refreshProjection();
    const canPaste =
      !!this.clipboard?.bytes?.length &&
      !!this.studio.page?.pdfSourceId &&
      !isEdited(this.studio.page);
    return {
      objects: active ? this.items : [],
      objectClips: active ? this.clips : [],
      objectViewGeometryKey: active ? this.viewGeometryKey : '',
      selectedObjectIds: active ? [...this.ids] : [],
      objectSelectionBounds: active ? unionBounds(this.selected()) : null,
      objectRevision: active ? this.revision : '',
      objectSelectionRevision: this.selectionRevision,
      objectIsolationId: active ? this.isolationId : null,
      objectIsolationDepth:
        active && this.isolationId ? this.ancestors(this.isolationId).length + 1 : 0,
      objectHitStackIds: active ? this.hitStack : [],
      objectHitApproximateIds: active
        ? this.hitStack.filter((id) => this.approximateHitIds.has(id))
        : [],
      objectHitApproximate: active && [...this.ids].some((id) => this.approximateHitIds.has(id)),
      objectHitStackIndex: active ? this.hitStack.findIndex((id) => this.ids.has(id)) : -1,
      objectSelectableCount: active ? this.selectionPool().length : 0,
      objectKeyId: active ? [...this.ids].at(-1) || null : null,
      objectMode: this.studio.tool === 'pdf-object',
      canPaste: active && canPaste,
      clipboardPage: this.clipboard?.page ?? null,
      clipboardCut: !!this.clipboard?.cut,
      clipboardCount: this.clipboard?.count || 0,
      clipboardSourceDocument: this.clipboard?.title || '',
      clipboardLabel: this.clipboard
        ? `${this.clipboard.count} ${this.clipboard.count === 1 ? 'object' : 'objects'} from ${this.clipboard.title}`
        : '',
      fontName: this.fontName,
      textFrame: active ? this.textDraft.snapshot() : null,
      textFonts: (this.editing.fonts || [])
        .filter((font) => font.reusable)
        .map((font) => ({
          ...font,
          label: font.name || font.family || font.key,
        })),
    };
  }
  requireSelection(capability, ids = [...this.ids]) {
    if (!this.editing.loaded() || this.binding !== this.currentBinding())
      throw new Error('The PDF objects changed. Refresh the page before editing.');
    if (!ids.length || new Set(ids).size !== ids.length)
      throw new Error('Select one or more PDF objects.');
    const objects = ids.map((id) => this.byId.get(id));
    if (objects.some((object) => !object))
      throw new Error('A selected PDF object is no longer available.');
    const unsupported = objects.find((object) => !object.capabilities?.[capability]);
    if (unsupported)
      throw new Error(
        unsupported.unsupported_reason ||
          `This object does not support ${capability.replaceAll('_', ' ')}.`,
      );
    return objects;
  }
  select(ids, { preserveDraft = false, preserveStack = false } = {}) {
    const selected = new Set(),
      blockedAncestors = new Set();
    // The most recent selection wins when a Form and its descendant overlap.
    // Walking parent chains keeps Select all linear in objects × nesting depth.
    for (const id of [...ids].reverse()) {
      if (!this.byId.has(id) || selected.has(id) || blockedAncestors.has(id)) continue;
      const ancestors = this.ancestors(id);
      if (ancestors.some((parent) => selected.has(parent))) continue;
      selected.add(id);
      ancestors.forEach((parent) => blockedAncestors.add(parent));
    }
    const next = [...new Set(ids.filter((id) => selected.has(id)))];
    if (!sameIds([...this.ids], next)) this.selectionRevision++;
    this.ids = new Set(next);
    if (!preserveStack) {
      this.hitStack = [];
      this.approximateHitIds.clear();
    }
    if (this.ids.size !== 1 || !this.selected()[0]?.capabilities?.edit_path)
      this.draft.objectPathMode = 'object';
    if (!preserveDraft) this.updateDraft();
    this.studio.selectedAnnotationId = null;
    this.studio.publish();
  }
  ancestors(descendant) {
    const cached = this.ancestorCache.get(descendant);
    if (cached) return cached;
    const visited = new Set();
    let parent = this.byId.get(descendant)?.parent_id;
    while (parent && !visited.has(parent)) {
      visited.add(parent);
      parent = this.byId.get(parent)?.parent_id;
    }
    const result = [...visited];
    this.ancestorCache.set(descendant, result);
    return result;
  }
  selectable(object, { filter = true, visible = true } = {}) {
    if (!object || (visible && object.visible === false)) return false;
    if (this.isolationId && !this.ancestors(object.id).includes(this.isolationId)) return false;
    const kind = this.draft.objectSelectionFilter || 'all';
    return !filter || kind === 'all' || object.kind === kind;
  }
  selectionPool() {
    if (!this.selectionPoolCache) {
      this.selectionPoolCache = [];
      this.selectionListOrder = new Map();
      for (const object of this.items) {
        if (!this.selectable(object, { visible: false })) continue;
        this.selectionListOrder.set(object.id, this.selectionListOrder.size);
        if (object.visible !== false) this.selectionPoolCache.push(object);
      }
    }
    return this.selectionPoolCache;
  }
  selectionRoots(ids) {
    const set = new Set(ids);
    return ids.filter((id) => !this.ancestors(id).some((parent) => set.has(parent)));
  }
  guardSelection(command, { required = false } = {}) {
    if (
      !this.editing.loaded() ||
      this.currentBinding() !== this.binding ||
      ((required || command.sourceId !== undefined) &&
        command.sourceId !== this.studio.page?.pdfSourceId) ||
      ((required || command.pageIndex !== undefined) &&
        command.pageIndex !== this.studio.page?.pdfPage) ||
      ((required || command.objectRevision !== undefined) &&
        command.objectRevision !== this.revision) ||
      ((required || command.selectionRevision !== undefined) &&
        command.selectionRevision !== this.selectionRevision)
    )
      throw new Error('The object selection context changed. Select the objects again.');
  }
  selectionMode() {
    this.studio.tool = 'pdf-object';
    this.studio.compare = false;
  }
  selectMany(command) {
    this.guardSelection(command, { required: true });
    if (command.limitReached === true)
      throw new Error(
        'Precision selection reached its geometry limit. Narrow the selection box, choose an object type, or select objects from the list.',
      );
    if (
      !Array.isArray(command.ids) ||
      command.ids.length > this.items.length ||
      new Set(command.ids).size !== command.ids.length ||
      command.ids.some((id) => typeof id !== 'string' || !this.selectable(this.byId.get(id)))
    )
      throw new Error('The selection contains an unavailable or filtered object.');
    const mode = command.mode || 'replace';
    if (!['replace', 'add', 'toggle', 'subtract', 'intersect'].includes(mode))
      throw new Error('Unknown object selection operation.');
    const incoming = this.selectionRoots(command.ids),
      current = [...this.ids];
    const relatedTo = (ids) => {
      const selected = new Set(ids),
        ancestors = new Set();
      for (const id of ids) for (const parent of this.ancestors(id)) ancestors.add(parent);
      return (id) =>
        selected.has(id) ||
        ancestors.has(id) ||
        this.ancestors(id).some((parent) => selected.has(parent));
    };
    const inIncoming = relatedTo(incoming),
      inCurrent = relatedTo(current);
    let next;
    if (mode === 'replace') next = incoming;
    else if (mode === 'add') next = [...current, ...incoming];
    else if (mode === 'subtract') next = current.filter((id) => !inIncoming(id));
    else if (mode === 'intersect') next = current.filter(inIncoming);
    else {
      next = current.filter((id) => !inIncoming(id));
      next.push(...incoming.filter((id) => !inCurrent(id)));
    }
    this.selectionMode();
    this.select(next);
  }
  selectionOption(key, value) {
    const normalized = String(value);
    if (!selectionOptions[key]?.includes(normalized)) throw new Error('Unknown selection option.');
    if (this.draft[key] === normalized) return;
    this.draft[key] = normalized;
    this.selectionRevision++;
    this.hitStack = [];
    this.approximateHitIds.clear();
    this.studio.publish();
  }
  filterSelection(value) {
    if (!selectionFilters.has(value)) throw new Error('Unknown object selection filter.');
    if (this.draft.objectSelectionFilter === value) return;
    this.draft.objectSelectionFilter = value;
    this.selectionPoolCache = null;
    this.selectionRevision++;
    this.select(
      [...this.ids].filter((id) => this.selectable(this.byId.get(id), { visible: false })),
    );
  }
  selectSimilar(mode) {
    if (!['kind', 'style'].includes(mode)) throw new Error('Unknown similarity rule.');
    const sources = this.selected();
    if (!sources.length) throw new Error('Select an object to use as the similarity reference.');
    const signature = mode === 'kind' ? (object) => object.kind : appearanceSignature;
    const matches = new Set(sources.map(signature));
    this.selectionMode();
    this.select(
      this.selectionRoots(
        this.selectionPool()
          .filter((object) => matches.has(signature(object)))
          .map((object) => object.id),
      ),
    );
  }
  cycleSelection(command) {
    this.guardSelection(command);
    const direction = command.direction ?? 1;
    if (direction !== 1 && direction !== -1) throw new Error('Choose the next or previous object.');
    const stack = this.hitStack.filter((id) => this.selectable(this.byId.get(id)));
    if (!stack.length) throw new Error('Click a group of overlapping objects first.');
    const current = stack.findIndex((id) => this.ids.has(id));
    const index =
      current < 0
        ? direction > 0
          ? 0
          : stack.length - 1
        : (current + direction + stack.length) % stack.length;
    this.hitStack = stack;
    this.selectionMode();
    this.select([stack[index]], { preserveStack: true });
  }
  isolate(command) {
    this.guardSelection(command);
    const selected = this.selected();
    const object =
      command.id !== undefined
        ? this.byId.get(command.id)
        : selected.length === 1
          ? selected[0]
          : null;
    const id = object?.kind === 'form' ? object.id : object?.parent_id;
    if (!id || !this.selectable(this.byId.get(id), { filter: false }) || !this.childrenById.has(id))
      throw new Error('Select a group or one of its objects to edit inside it.');
    this.isolationId = id;
    this.selectionPoolCache = null;
    this.selectionRevision++;
    this.selectionMode();
    this.select([]);
  }
  exitIsolation(command) {
    this.guardSelection(command);
    if (!this.isolationId) return;
    const exited = this.isolationId;
    this.isolationId = command.all
      ? null
      : this.ancestors(exited).find((id) => this.byId.get(id)?.kind === 'form') || null;
    this.selectionPoolCache = null;
    this.selectionRevision++;
    this.selectionMode();
    this.select(this.selectable(this.byId.get(exited)) ? [exited] : []);
  }
  updateDraft() {
    const objects = this.selected(),
      bounds = unionBounds(objects);
    this.textDraft.inspect();
    if (!bounds) return;
    const geometry = this.geometry(),
      d = this.draft;
    [d.objectX, d.objectY, d.objectWidth, d.objectHeight] = [
      bounds[0] * geometry.width,
      bounds[1] * geometry.height,
      bounds[2] * geometry.width,
      bounds[3] * geometry.height,
    ].map(format);
    d.objectRotation = '0';
    this.selectionPool();
    d.objectListPage = String(Math.floor((this.selectionListOrder.get(objects[0].id) || 0) / 128));
    if (objects.length === 1) {
      const object = objects[0];
      d.objectText = object.text || '';
      d.objectFontSize = format(object.font_size || 12);
      d.objectFill = hex(object.fill);
      d.objectStroke = hex(object.stroke);
      d.objectStrokeWidth = format(object.stroke_width ?? 1);
      d.objectOpacity = format(object.opacity ?? 1);
    }
    for (const key of ['objectCropLeft', 'objectCropTop', 'objectCropRight', 'objectCropBottom'])
      d[key] = '0';
    const nodeBinding = objects.length === 1 ? `${this.revision}:${objects[0].id}` : '';
    if (nodeBinding !== this.nodeBinding) {
      this.nodeBinding = nodeBinding;
      d.objectNodeSegment = '0';
      d.objectNodeHandle = 'anchor';
    }
    this.updateNodeDraft();
  }
  updateNodeDraft() {
    const object = this.selected()[0],
      d = this.draft;
    if (this.ids.size !== 1 || !object?.viewPath) return;
    try {
      const p = pathPoint(object.viewPath, Number(d.objectNodeSegment), d.objectNodeHandle);
      const geometry = this.geometry();
      d.objectNodeX = format(p[0] * geometry.width);
      d.objectNodeY = format(p[1] * geometry.height);
    } catch {
      /* A newly selected subpath can have no interactive closing handle. */
    }
  }
  guardGesture(command, objects) {
    if (
      command.sourceId !== this.studio.page.pdfSourceId ||
      command.pageIndex !== this.studio.page.pdfPage ||
      command.objectRevision !== this.revision ||
      (command.selectionRevision !== undefined &&
        command.selectionRevision !== this.selectionRevision) ||
      !Array.isArray(command.ids) ||
      command.ids.length !== this.ids.size ||
      command.ids.some((id) => !this.ids.has(id)) ||
      !Array.isArray(command.expected) ||
      command.expected.length !== objects.length ||
      objects.some(
        (object) =>
          !command.expected.some(
            (entry) => entry.id === object.id && entry.fingerprint === object.fingerprint,
          ),
      ) ||
      (command.fromBounds && !approximatelyEqual(command.fromBounds, unionBounds(objects)))
    )
      throw new Error('The object selection changed during the gesture. Try the edit again.');
  }
  async commit(
    edit,
    label,
    objects = this.requireSelection(
      edit.type === 'replace_text'
        ? 'replace_text'
        : edit.type === 'clip'
          ? 'clip'
          : edit.type === 'transform'
            ? 'transform'
            : edit.type,
    ),
  ) {
    return this.commitCommands(
      [
        {
          type: 'edit_objects',
          page: this.studio.page.pdfPage,
          targets: objects.map(target),
          edit,
        },
      ],
      label,
    );
  }
  async commitCommands(commands, label) {
    const key = [...this.ids].at(-1);
    const preserveKey = commands.every(
      (command) =>
        command.type === 'edit_objects' &&
        ['transform', 'transform_each', 'style'].includes(command.edit.type),
    );
    // The engine gives edited occurrences fresh marker IDs and returns them in
    // paint order. For geometry/appearance-only edits, that order is unchanged.
    const keyCommand = preserveKey
      ? commands.findIndex((command) => command.targets.some((target) => target.id === key))
      : -1;
    const keyIndex =
      keyCommand < 0
        ? -1
        : [...commands[keyCommand].targets]
            .sort((a, b) => this.orderById.get(a.id) - this.orderById.get(b.id))
            .findIndex((target) => target.id === key);
    const result = await this.editing.apply(commands, label);
    let ids = (result.outcomes || []).flatMap((outcome) => outcome.object_ids || []);
    const outcomeIds = result.outcomes?.[keyCommand]?.object_ids;
    const nextKey =
      preserveKey && ids.includes(key)
        ? key
        : keyIndex >= 0 && outcomeIds?.length === commands[keyCommand].targets.length
          ? outcomeIds[keyIndex]
          : null;
    if (nextKey) ids = [...ids.filter((id) => id !== nextKey), nextKey];
    this.select(ids);
    return result;
  }
  async transform(
    matrix,
    label = 'Transform PDF objects',
    objects = this.requireSelection('transform'),
  ) {
    const pdfMatrix = viewDeltaToPdf(matrix, this.geometry());
    return this.commit({ type: 'transform', matrix: pdfMatrix }, label, objects);
  }
  async copy(cut, { announce = true } = {}) {
    const objects = this.requireSelection('copy');
    if (cut) this.requireSelection('delete');
    const binding = this.currentBinding(),
      revision = this.revision;
    const clip = {
      documentId: this.studio.document.id,
      sourceId: this.studio.page.pdfSourceId,
      page: this.studio.page.pdfPage,
      targets: objects.map(target),
      geometry: this.geometry(),
      bounds: unionBounds(objects),
      cut,
      count: objects.length,
      title: this.studio.document.title || 'Untitled PDF',
    };
    const result = await this.editing.request(
      'pdf-export-objects',
      {
        page: clip.page,
        targets: clip.targets,
      },
      clip.sourceId,
    );
    if (this.currentBinding() !== binding || this.revision !== revision)
      throw new Error('The source PDF changed while copying. Select the objects again.');
    if (!(result.bytes instanceof Uint8Array) || !result.bytes.length)
      throw new Error('The PDF object clipboard could not be created.');
    // The clipboard owns its bytes independently of project assets or later source revisions.
    clip.bytes = result.bytes.slice();
    this.clipboard = clip;
    if (cut) await this.commit({ type: 'delete' }, 'Cut PDF objects', objects);
    if (announce)
      this.studio.status = cut
        ? 'Objects cut. Paste into any PDF; Undo restores the source objects.'
        : 'PDF objects copied. Paste into this PDF or another document.';
    this.studio.publish();
  }
  async paste({ inPlace = false } = {}) {
    const clip = this.clipboard;
    if (!clip || !this.snapshot(true).canPaste)
      throw new Error('Copy PDF objects before pasting into an original PDF page.');
    this.studio.tool = 'pdf-object';
    this.studio.compare = false;
    const geometry = this.geometry();
    const viewMap = [
      clip.geometry.width / geometry.width,
      0,
      0,
      clip.geometry.height / geometry.height,
      (inPlace ? 0 : 12) / geometry.width,
      (inPlace ? 0 : 12) / geometry.height,
    ];
    const matrix = affine(multiply(geometry.viewToPdf, multiply(viewMap, clip.geometry.pdfToView)));
    const result = await this.editing.apply(
      [],
      inPlace ? 'Paste PDF objects in place' : 'Paste PDF objects',
      {
        clipboardBytes: clip.bytes,
        clipboardMatrix: matrix,
      },
    );
    this.select((result.outcomes || []).flatMap((outcome) => outcome.object_ids || []));
    if (this.clipboard === clip) this.clipboard = { ...clip, cut: false };
    return result;
  }
  async editPath(type, command) {
    const objects = this.requireSelection('edit_path');
    if (objects.length !== 1 || !objects[0].path) throw new Error('Select one vector path.');
    const object = objects[0],
      d = this.draft;
    const segment = command.segment ?? Number(d.objectNodeSegment);
    const handle = command.handle || d.objectNodeHandle;
    let path,
      selected = segment;
    if (type === 'pdf-object-node-move') {
      const geometry = this.geometry();
      if (command.objectRevision) {
        this.guardGesture(command, objects);
        if (!approximatelyEqual(command.fromPoint, pathPoint(object.viewPath, segment, handle)))
          throw new Error('The path handle changed during the gesture. Try again.');
      }
      const view = command.point || [
        number(d.objectNodeX, 'Node X') / geometry.width,
        number(d.objectNodeY, 'Node Y') / geometry.height,
      ];
      path = movePathNode(object.path, segment, handle, point(geometry.viewToPdf, view), {
        keepTangent: !!command.keepTangent,
      });
    } else if (type === 'pdf-object-node-insert') {
      ({ path, segment: selected } = insertPathNode(object.path, segment, command.t ?? 0.5));
    } else if (type === 'pdf-object-node-delete') {
      ({ path, segment: selected } = deletePathNode(object.path, segment));
    } else path = convertPathNode(object.path, segment, command.kind);
    const result = await this.commit(
      { type: 'replace_path', path },
      'Edit PDF path nodes',
      objects,
    );
    d.objectNodeSegment = String(selected);
    d.objectNodeHandle = 'anchor';
    this.updateNodeDraft();
    this.studio.publish();
    return result;
  }
  async align(alignment, reference = this.draft.objectAlignReference || 'selection') {
    const objects = this.requireSelection('transform'),
      key = this.byId.get([...this.ids].at(-1));
    if (!['selection', 'page', 'key'].includes(reference))
      throw new Error('Unknown alignment reference.');
    if (reference !== 'page' && objects.length < 2)
      throw new Error('Select at least two objects to align.');
    const bounds =
      reference === 'page'
        ? [0, 0, 1, 1]
        : reference === 'key'
          ? key?.viewBounds
          : unionBounds(objects);
    if (!bounds) throw new Error('The alignment reference has no measurable bounds.');
    const valid = ['left', 'center', 'right', 'top', 'middle', 'bottom'];
    if (!valid.includes(alignment)) throw new Error('Unknown object alignment.');
    const geometry = this.geometry();
    const transforms = objects.map((object) => {
      const b = object.viewBounds;
      if (!b) throw new Error('An object has no measurable bounds.');
      const dx =
        alignment === 'left'
          ? bounds[0] - b[0]
          : alignment === 'center'
            ? bounds[0] + bounds[2] / 2 - b[0] - b[2] / 2
            : alignment === 'right'
              ? bounds[0] + bounds[2] - b[0] - b[2]
              : 0;
      const dy =
        alignment === 'top'
          ? bounds[1] - b[1]
          : alignment === 'middle'
            ? bounds[1] + bounds[3] / 2 - b[1] - b[3] / 2
            : alignment === 'bottom'
              ? bounds[1] + bounds[3] - b[1] - b[3]
              : 0;
      return { id: object.id, matrix: viewDeltaToPdf([1, 0, 0, 1, dx, dy], geometry) };
    });
    return this.commit({ type: 'transform_each', transforms }, 'Align PDF objects', objects);
  }
  async distribute(axis, spacing = this.draft.objectDistribution || 'gaps') {
    const objects = this.requireSelection('transform');
    if (objects.length < 3) throw new Error('Select at least three objects to distribute.');
    if (!['horizontal', 'vertical', 'x', 'y'].includes(axis))
      throw new Error('Unknown distribution axis.');
    if (!['gaps', 'centers'].includes(spacing))
      throw new Error('Unknown object distribution rule.');
    const dimension = axis === 'vertical' || axis === 'y' ? 1 : 0;
    if (objects.some((object) => !object.viewBounds))
      throw new Error('An object has no measurable bounds.');
    const position = (object) =>
      object.viewBounds[dimension] +
      (spacing === 'centers' ? object.viewBounds[dimension + 2] / 2 : 0);
    objects.sort(
      (a, b) => position(a) - position(b) || this.orderById.get(a.id) - this.orderById.get(b.id),
    );
    const first = objects[0].viewBounds,
      last = objects.at(-1).viewBounds;
    const occupied = objects.reduce((sum, object) => sum + object.viewBounds[dimension + 2], 0);
    const gap =
      (last[dimension] + last[dimension + 2] - first[dimension] - occupied) / (objects.length - 1);
    let cursor = first[dimension];
    const firstCenter = first[dimension] + first[dimension + 2] / 2,
      centerStep = (last[dimension] + last[dimension + 2] / 2 - firstCenter) / (objects.length - 1);
    const geometry = this.geometry();
    const transforms = objects.map((object, index) => {
      const b = object.viewBounds,
        delta =
          spacing === 'centers'
            ? firstCenter + centerStep * index - position(object)
            : cursor - b[dimension];
      cursor += b[dimension + 2] + gap;
      return {
        id: object.id,
        matrix: viewDeltaToPdf(
          [1, 0, 0, 1, dimension === 0 ? delta : 0, dimension === 1 ? delta : 0],
          geometry,
        ),
      };
    });
    return this.commit({ type: 'transform_each', transforms }, 'Distribute PDF objects', objects);
  }
  async action(type, command) {
    const d = this.draft;
    switch (type) {
      case 'pdf-object-mode':
        this.studio.tool = command.value === false ? 'select' : 'pdf-object';
        if (this.studio.tool === 'pdf-object') this.studio.compare = false;
        this.studio.selectedAnnotationId = null;
        this.studio.publish();
        return;
      case 'pdf-object-select': {
        this.guardSelection(command);
        if (!this.selectable(this.byId.get(command.id), { visible: command.allowHidden !== true }))
          throw new Error('The PDF object is no longer available.');
        if (
          (command.approximate !== undefined && typeof command.approximate !== 'boolean') ||
          (command.approximateCandidates !== undefined && command.candidates === undefined)
        )
          throw new Error('The overlap selection is no longer available.');
        if (command.candidates !== undefined) {
          if (
            !Array.isArray(command.candidates) ||
            command.candidates.length > 256 ||
            new Set(command.candidates).size !== command.candidates.length ||
            command.candidates.some(
              (id) => typeof id !== 'string' || !this.selectable(this.byId.get(id)),
            ) ||
            !command.candidates.includes(command.id)
          )
            throw new Error('The overlap selection is no longer available.');
          if (
            command.approximateCandidates !== undefined &&
            (!Array.isArray(command.approximateCandidates) ||
              new Set(command.approximateCandidates).size !==
                command.approximateCandidates.length ||
              command.approximateCandidates.some((id) => !command.candidates.includes(id)))
          )
            throw new Error('The overlap selection is no longer available.');
          const approximate = new Set(
            command.approximateCandidates ||
              (sameIds(this.hitStack, command.candidates) ? this.approximateHitIds : []),
          );
          if (command.approximate === true) approximate.add(command.id);
          else if (command.approximate === false) approximate.delete(command.id);
          this.hitStack = [...command.candidates];
          this.approximateHitIds = approximate;
        }
        this.selectionMode();
        if (command.preserveSelection && this.ids.has(command.id)) {
          this.studio.publish();
          return;
        }
        const ids = command.additive || command.extend ? new Set(this.ids) : new Set();
        if ((command.additive || command.extend) && ids.has(command.id)) ids.delete(command.id);
        else ids.add(command.id);
        this.select([...ids], { preserveStack: command.candidates !== undefined });
        return;
      }
      case 'pdf-object-select-many':
        return this.selectMany(command);
      case 'pdf-object-selection-filter':
        return this.filterSelection(command.value);
      case 'pdf-object-selection-options':
        return this.selectionOption(command.key, command.value);
      case 'pdf-object-cycle':
        return this.cycleSelection(command);
      case 'pdf-object-isolate':
        return this.isolate(command);
      case 'pdf-object-exit-isolation':
        return this.exitIsolation(command);
      case 'pdf-object-select-parent': {
        this.guardSelection(command);
        const selected = this.selected();
        const parent = selected.length === 1 ? this.byId.get(selected[0].parent_id) : null;
        if (!this.selectable(parent))
          throw new Error('The selected object has no selectable parent in this scope.');
        this.selectionMode();
        this.select([parent.id]);
        return;
      }
      case 'pdf-object-select-children': {
        this.guardSelection(command);
        const selected = this.selected();
        if (selected.length !== 1 || selected[0].kind !== 'form')
          throw new Error('Select one group to select its contents.');
        const descendants = this.selectionPool().filter((object) =>
          this.ancestors(object.id).includes(selected[0].id),
        );
        this.selectionMode();
        this.select(this.selectionRoots(descendants.map((object) => object.id)));
        return;
      }
      case 'pdf-object-select-similar':
        this.guardSelection(command);
        return this.selectSimilar(command.mode || 'kind');
      case 'pdf-object-select-invert': {
        this.guardSelection(command);
        // Treat selected groups as complete units. Selecting the complement
        // never simultaneously selects one of their descendants or ancestors.
        const selected = new Set(this.ids),
          ancestors = new Set();
        for (const id of selected) for (const parent of this.ancestors(id)) ancestors.add(parent);
        this.selectionMode();
        this.select(
          this.selectionRoots(
            this.selectionPool()
              .filter(
                (object) =>
                  !selected.has(object.id) &&
                  !ancestors.has(object.id) &&
                  !this.ancestors(object.id).some((id) => selected.has(id)),
              )
              .map((object) => object.id),
          ),
        );
        return;
      }
      case 'pdf-object-select-all': {
        this.guardSelection(command);
        this.selectionMode();
        this.select(this.selectionRoots(this.selectionPool().map((object) => object.id)));
        return;
      }
      case 'pdf-object-clear':
        this.select([]);
        return;
      case 'pdf-object-copy':
        return this.copy(false);
      case 'pdf-object-cut':
        return this.copy(true);
      case 'pdf-object-paste':
        return this.paste();
      case 'pdf-object-paste-in-place':
        return this.paste({ inPlace: true });
      case 'pdf-object-group':
        return this.commit({ type: 'group' }, 'Group PDF objects');
      case 'pdf-object-ungroup':
        return this.commit({ type: 'ungroup' }, 'Ungroup PDF objects');
      case 'pdf-object-promote-inline-image':
        return this.commit({ type: 'promote_inline_image' }, 'Convert inline PDF image');
      case 'pdf-object-path-mode':
        if (!['nodes', 'object'].includes(command.value))
          throw new Error('Choose an object editing mode.');
        if (command.value === 'nodes') this.requireSelection('edit_path');
        this.studio.tool = 'pdf-object';
        this.studio.compare = false;
        d.objectPathMode = command.value;
        this.updateNodeDraft();
        this.studio.publish();
        return;
      case 'pdf-object-node-select':
        this.requireSelection('edit_path');
        this.studio.tool = 'pdf-object';
        this.studio.compare = false;
        pathPoint(this.selected()[0].viewPath, command.segment, command.handle || 'anchor');
        d.objectNodeSegment = String(command.segment);
        d.objectNodeHandle = command.handle || 'anchor';
        this.updateNodeDraft();
        this.studio.publish();
        return;
      case 'pdf-object-node-move':
      case 'pdf-object-node-insert':
      case 'pdf-object-node-delete':
      case 'pdf-object-node-convert':
        return this.editPath(type, command);
      case 'pdf-object-node-nudge': {
        const objects = this.requireSelection('edit_path');
        if (objects.length !== 1) throw new Error('Select one path to edit its nodes.');
        const p = pathPoint(objects[0].viewPath, Number(d.objectNodeSegment), d.objectNodeHandle);
        const geometry = this.geometry();
        return this.editPath('pdf-object-node-move', {
          point: [
            p[0] + number(command.dx, 'Horizontal movement') / geometry.width,
            p[1] + number(command.dy, 'Vertical movement') / geometry.height,
          ],
        });
      }
      case 'pdf-object-run-select':
        return this.textDraft.select(command.index);
      case 'pdf-object-run-add':
        return this.textDraft.add();
      case 'pdf-object-run-delete':
        return this.textDraft.delete();
      case 'pdf-object-run-apply':
        return this.textDraft.applyRun();
      case 'pdf-object-text-frame':
        return this.commit(
          { type: 'replace_text_frame', ...this.textDraft.value() },
          'Reflow PDF text frame',
          this.requireSelection('reflow_text'),
        );
      case 'pdf-object-reset-font':
        this.editing.font = null;
        this.fontName = 'DejaVu Sans';
        this.studio.publish();
        return;
      case 'pdf-object-transform': {
        const objects = this.requireSelection('transform', command.ids);
        this.guardGesture(command, objects);
        const matrix = command.matrix
          ? affine(command.matrix)
          : boundsTransform(command.fromBounds, command.bounds);
        return this.transform(matrix, 'Transform PDF objects', objects);
      }
      case 'pdf-object-geometry': {
        const geometry = this.geometry(),
          bounds = unionBounds(this.requireSelection('transform'));
        const next = [
          number(d.objectX, 'X') / geometry.width,
          number(d.objectY, 'Y') / geometry.height,
          number(d.objectWidth, 'Width', 0.001) / geometry.width,
          number(d.objectHeight, 'Height', 0.001) / geometry.height,
        ];
        if (d.objectKeepAspect === 'true') next[3] = (next[2] * bounds[3]) / bounds[2];
        return this.transform(boundsTransform(bounds, next), 'Set PDF object position and size');
      }
      case 'pdf-object-nudge': {
        const geometry = this.geometry();
        return this.transform(
          [
            1,
            0,
            0,
            1,
            number(command.dx, 'Horizontal movement') / geometry.width,
            number(command.dy, 'Vertical movement') / geometry.height,
          ],
          'Move PDF objects',
        );
      }
      case 'pdf-object-rotate': {
        const objects = this.requireSelection('transform');
        return this.transform(
          rotationTransform(
            unionBounds(objects),
            number(command.degrees ?? d.objectRotation, 'Rotation', -36000, 36000),
            this.geometry(),
          ),
          'Rotate PDF objects',
          objects,
        );
      }
      case 'pdf-object-flip':
        return this.transform(
          flipTransform(unionBounds(this.requireSelection('transform')), command.axis),
          'Flip PDF objects',
        );
      case 'pdf-object-delete':
        return this.commit({ type: 'delete' }, 'Delete PDF objects');
      case 'pdf-object-duplicate': {
        const geometry = this.geometry();
        return this.commit(
          {
            type: 'duplicate',
            matrix: viewDeltaToPdf(
              [1, 0, 0, 1, 12 / geometry.width, 12 / geometry.height],
              geometry,
            ),
          },
          'Duplicate PDF objects',
        );
      }
      case 'pdf-object-arrange':
        if (!['front', 'back', 'forward', 'backward'].includes(command.position))
          throw new Error('Unknown object stacking position.');
        return this.commit({ type: 'arrange', position: command.position }, 'Arrange PDF objects');
      case 'pdf-object-align':
        return this.align(command.alignment, command.reference);
      case 'pdf-object-distribute':
        return this.distribute(command.axis, command.spacing);
      case 'pdf-object-style': {
        const style = { type: 'style' },
          mode = command.target || 'all';
        if (!['fill', 'stroke', 'opacity', 'all'].includes(mode))
          throw new Error('Unknown object style.');
        if (mode === 'fill' || mode === 'all') style.fill = color(d.objectFill);
        if (mode === 'stroke' || mode === 'all') {
          style.stroke = color(d.objectStroke);
          style.stroke_width = number(d.objectStrokeWidth, 'Stroke width', 0, 10000);
        }
        if (mode === 'opacity' || mode === 'all')
          style.opacity = number(d.objectOpacity, 'Opacity', 0, 1);
        return this.commit(style, 'Change PDF object appearance');
      }
      case 'pdf-object-text': {
        const objects = this.requireSelection('replace_text');
        if (objects.length !== 1) throw new Error('Select one text object to edit.');
        return this.commit(
          {
            type: 'replace_text',
            text: d.objectText,
            size: number(d.objectFontSize, 'Font size', 1, 1000),
            color: color(d.objectFill),
          },
          'Edit PDF text',
          objects,
        );
      }
      case 'pdf-object-crop': {
        const objects = this.requireSelection('clip');
        if (objects.length !== 1) throw new Error('Select one object to crop.');
        const geometry = this.geometry(),
          b = unionBounds(objects);
        const left = number(d.objectCropLeft, 'Left inset', 0) / geometry.width,
          top = number(d.objectCropTop, 'Top inset', 0) / geometry.height,
          right = number(d.objectCropRight, 'Right inset', 0) / geometry.width,
          bottom = number(d.objectCropBottom, 'Bottom inset', 0) / geometry.height;
        const cropped = rect([b[0] + left, b[1] + top, b[2] - left - right, b[3] - top - bottom]);
        const pdf = transformRect(geometry.viewToPdf, cropped);
        return this.commit(
          { type: 'clip', rect: [pdf[0], pdf[1], pdf[0] + pdf[2], pdf[1] + pdf[3]] },
          'Crop PDF object',
          objects,
        );
      }
      default:
        throw new Error('Unknown PDF object action.');
    }
  }
}
