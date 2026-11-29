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

/** Ephemeral selection and clipboard; only committed PDF revisions enter project history. */
export class PdfObjectWorkspace {
  constructor(editing) {
    this.editing = editing;
    this.items = [];
    this.byId = new Map();
    this.ids = new Set();
    this.binding = '';
    this.revision = '';
    this.clipboard = null;
    this.fontName = 'DejaVu Sans';
    this.textDraft = new PdfTextFrameDraft(this);
    this.nodeBinding = '';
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
  inspect(objects, epoch) {
    const binding = this.currentBinding();
    if (binding !== this.binding) this.ids.clear();
    this.binding = binding;
    this.revision = `${binding}:${epoch}`;
    const geometry = this.geometry();
    this.items = objects.map((object) => ({
      ...object,
      viewBounds: pdfObjectBounds(object, geometry),
      viewPath: object.path ? transformPath(object.path, geometry.pdfToView) : null,
    }));
    this.byId = new Map(this.items.map((object) => [object.id, object]));
    this.ids = new Set(
      this.items.filter((object) => this.ids.has(object.id)).map((object) => object.id),
    );
    this.updateDraft();
  }
  selected() {
    return this.items.filter((object) => this.ids.has(object.id));
  }
  snapshot(loaded) {
    const active = loaded && this.binding === this.currentBinding();
    const canPaste =
      !!this.clipboard?.bytes?.length &&
      !!this.studio.page?.pdfSourceId &&
      !isEdited(this.studio.page);
    return {
      objects: active ? this.items : [],
      selectedObjectIds: active ? [...this.ids] : [],
      objectSelectionBounds: active ? unionBounds(this.selected()) : null,
      objectRevision: active ? this.revision : '',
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
  select(ids, { preserveDraft = false } = {}) {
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
    this.ids = new Set(ids.filter((id) => selected.has(id)));
    if (this.ids.size !== 1 || !this.selected()[0]?.capabilities?.edit_path)
      this.draft.objectPathMode = 'object';
    if (!preserveDraft) this.updateDraft();
    this.studio.selectedAnnotationId = null;
    this.studio.publish();
  }
  ancestors(descendant) {
    const visited = new Set();
    let parent = this.byId.get(descendant)?.parent_id;
    while (parent && !visited.has(parent)) {
      visited.add(parent);
      parent = this.byId.get(parent)?.parent_id;
    }
    return [...visited];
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
    d.objectListPage = String(
      Math.floor(this.items.findIndex((object) => object.id === objects[0].id) / 128),
    );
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
    const result = await this.editing.apply(commands, label);
    const ids = (result.outcomes || []).flatMap((outcome) => outcome.object_ids || []);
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
    const result = await this.studio.processor.request('pdf-export-objects', {
      bytes: new Uint8Array(await (await this.studio.assets.get(clip.sourceId)).arrayBuffer()),
      page: clip.page,
      targets: clip.targets,
    });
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
  async align(alignment) {
    const objects = this.requireSelection('transform'),
      bounds = unionBounds(objects);
    if (objects.length < 2) throw new Error('Select at least two objects to align.');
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
  async distribute(axis) {
    const objects = this.requireSelection('transform');
    if (objects.length < 3) throw new Error('Select at least three objects to distribute.');
    if (!['horizontal', 'vertical', 'x', 'y'].includes(axis))
      throw new Error('Unknown distribution axis.');
    const dimension = axis === 'vertical' || axis === 'y' ? 1 : 0;
    if (objects.some((object) => !object.viewBounds))
      throw new Error('An object has no measurable bounds.');
    objects.sort((a, b) => a.viewBounds[dimension] - b.viewBounds[dimension]);
    const first = objects[0].viewBounds,
      last = objects.at(-1).viewBounds;
    const occupied = objects.reduce((sum, object) => sum + object.viewBounds[dimension + 2], 0);
    const gap =
      (last[dimension] + last[dimension + 2] - first[dimension] - occupied) / (objects.length - 1);
    let cursor = first[dimension];
    const geometry = this.geometry();
    const transforms = objects.map((object) => {
      const b = object.viewBounds,
        delta = cursor - b[dimension];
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
        if (command.objectRevision && command.objectRevision !== this.revision)
          throw new Error('The PDF objects changed. Select the object again.');
        if (!this.items.some((object) => object.id === command.id))
          throw new Error('The PDF object is no longer available.');
        this.studio.tool = 'pdf-object';
        this.studio.compare = false;
        if (command.preserveSelection && this.ids.has(command.id)) {
          this.studio.publish();
          return;
        }
        const ids = command.additive || command.extend ? new Set(this.ids) : new Set();
        if ((command.additive || command.extend) && ids.has(command.id)) ids.delete(command.id);
        else ids.add(command.id);
        this.select([...ids]);
        return;
      }
      case 'pdf-object-select-all': {
        this.studio.tool = 'pdf-object';
        this.studio.compare = false;
        const eligible = this.items.filter((object) => object.capabilities?.transform);
        const eligibleIds = new Set(eligible.map((object) => object.id));
        this.select(
          eligible
            .filter(
              (object) => !this.ancestors(object.id).some((parent) => eligibleIds.has(parent)),
            )
            .map((object) => object.id),
        );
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
        return this.align(command.alignment);
      case 'pdf-object-distribute':
        return this.distribute(command.axis);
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
