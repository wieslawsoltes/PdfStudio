import { affine, multiply, point } from './pdf-objects-geometry.js';

export const TEXT_FRAME_DRAFT = Object.freeze({
  objectFrameX: '0',
  objectFrameY: '0',
  objectFrameWidth: '200',
  objectFrameHeight: '100',
  objectFrameAlignment: 'left',
  objectFrameDirection: 'auto',
  objectFrameWritingMode: 'horizontal',
  objectFrameOrientation: 'upright',
  objectFrameLineSpacing: '1.2',
  objectFrameParagraphSpacing: '0',
  objectFrameOverflow: 'error',
  objectRunIndex: '0',
  objectRunText: '',
  objectRunFont: 'default',
  objectRunSize: '12',
  objectRunColor: '#202020',
  objectRunWeight: '400',
  objectRunItalic: 'false',
  objectRunLetterSpacing: '0',
  objectRunWordSpacing: '0',
  objectRunBaselineShift: '0',
  objectRunUnderline: 'false',
  objectRunStrike: 'false',
  objectRunLanguage: '',
});

const clone = (value) => JSON.parse(JSON.stringify(value));
const format = (value) => String(Math.round(value * 1000) / 1000);
const numeric = (value, label, min, max) => {
  const result = Number(value);
  if (String(value).trim() === '' || !Number.isFinite(result) || result < min || result > max)
    throw new Error(`${label} must be between ${min} and ${max}.`);
  return result;
};
const hex = (color) =>
  '#' +
  (color || [0, 0, 0])
    .map((v) =>
      Math.round(Math.min(1, Math.max(0, v)) * 255)
        .toString(16)
        .padStart(2, '0'),
    )
    .join('');
const rgb = (value) => {
  if (!/^#[0-9a-f]{6}$/i.test(value)) throw new Error('Choose a six-digit text color.');
  return [1, 3, 5].map((index) => parseInt(value.slice(index, index + 2), 16) / 255);
};
const choice = (value, options, label) => {
  if (!options.includes(value)) throw new Error(`Choose a valid ${label}.`);
  return value;
};
const defaultRun = (text = '') => ({
  text,
  font: 'default',
  size: 12,
  color: [0, 0, 0],
  weight: 400,
  italic: false,
  letter_spacing: 0,
  word_spacing: 0,
  baseline_shift: 0,
  underline: false,
  strike: false,
  language: null,
});

/** Staged text edits belong to one inspected occurrence; only Apply frame writes the PDF. */
export class PdfTextFrameDraft {
  constructor(owner) {
    this.owner = owner;
    this.binding = '';
    this.frame = null;
  }
  get draft() {
    return this.owner.draft;
  }
  inspect() {
    const objects = this.owner.selected(),
      object = objects.length === 1 ? objects[0] : null;
    const binding = object?.capabilities?.reflow_text ? `${this.owner.revision}:${object.id}` : '';
    if (binding === this.binding) return;
    this.binding = binding;
    if (!binding) {
      this.frame = null;
      return;
    }
    this.hasFrame = !!object.text_frame;
    this.frame = clone(
      object.text_frame || {
        rect: object.bounds,
        runs: object.text_runs?.length
          ? object.text_runs
          : [
              {
                ...defaultRun(object.text || ''),
                size: object.font_size || 12,
                color: object.fill || [0, 0, 0],
              },
            ],
        alignment: 'left',
        direction: 'auto',
        writing_mode: 'horizontal',
        line_spacing: 1.2,
        paragraph_spacing: 0,
        overflow: 'error',
      },
    );
    this.matrix = affine(object.text_frame_matrix || [1, 0, 0, 1, 0, 0]);
    const r = this.frame.rect,
      geometry = this.owner.geometry();
    const view = multiply(geometry.pdfToView, this.matrix);
    const anchor = point(view, [r[0], r[3]]);
    const widthScale = Math.hypot(view[0] * geometry.width, view[1] * geometry.height);
    const heightScale = Math.hypot(view[2] * geometry.width, view[3] * geometry.height);
    const d = this.draft,
      f = this.frame;
    [d.objectFrameX, d.objectFrameY, d.objectFrameWidth, d.objectFrameHeight] = [
      anchor[0] * geometry.width,
      anchor[1] * geometry.height,
      Math.max(1, (r[2] - r[0]) * widthScale),
      Math.max(1, (r[3] - r[1]) * heightScale),
    ].map(format);
    this.geometryDraft = Object.fromEntries(
      ['objectFrameX', 'objectFrameY', 'objectFrameWidth', 'objectFrameHeight'].map((key) => [
        key,
        d[key],
      ]),
    );
    this.geometryExact = {
      objectFrameX: anchor[0] * geometry.width,
      objectFrameY: anchor[1] * geometry.height,
      objectFrameWidth: (r[2] - r[0]) * widthScale,
      objectFrameHeight: (r[3] - r[1]) * heightScale,
    };
    d.objectFrameAlignment = f.alignment;
    d.objectFrameDirection = f.direction;
    d.objectFrameWritingMode = f.writing_mode;
    d.objectFrameOrientation = f.text_orientation || 'upright';
    d.objectFrameLineSpacing = format(f.line_spacing);
    d.objectFrameParagraphSpacing = format(f.paragraph_spacing);
    d.objectFrameOverflow = f.overflow;
    this.select(0, false);
  }
  require() {
    if (!this.frame || this.binding !== `${this.owner.revision}:${this.owner.selected()[0]?.id}`)
      throw new Error('Select one text object before editing its text frame.');
    return this.frame;
  }
  snapshot() {
    return this.frame ? clone(this.frame) : null;
  }
  select(index, publish = true) {
    const frame = this.require();
    if (!Number.isInteger(index) || index < 0 || index >= frame.runs.length)
      throw new Error('The selected text run no longer exists.');
    const run = { ...defaultRun(), ...frame.runs[index] },
      d = this.draft;
    d.objectRunIndex = String(index);
    d.objectRunText = run.text;
    d.objectRunFont = run.font || 'default';
    d.objectRunSize = format(run.size);
    d.objectRunColor = hex(run.color);
    d.objectRunWeight = String(run.weight);
    d.objectRunItalic = String(run.italic);
    d.objectRunLetterSpacing = format(run.letter_spacing);
    d.objectRunWordSpacing = format(run.word_spacing);
    d.objectRunBaselineShift = format(run.baseline_shift);
    d.objectRunUnderline = String(run.underline);
    d.objectRunStrike = String(run.strike);
    d.objectRunLanguage = run.language || '';
    if (publish) this.owner.studio.publish();
  }
  applyRun() {
    const frame = this.require(),
      d = this.draft;
    const index = numeric(d.objectRunIndex, 'Run index', 0, frame.runs.length - 1);
    if (!Number.isInteger(index)) throw new Error('Choose a text run.');
    if (d.objectRunText.length > 100000)
      throw new Error('A text run may contain at most 100000 characters.');
    const language = d.objectRunLanguage.trim();
    if (language && !/^[A-Za-z]{2,8}(?:-[A-Za-z0-9]{1,8})*$/.test(language))
      throw new Error('Enter a language code such as en, pl, or ar.');
    frame.runs[index] = {
      text: d.objectRunText,
      font: d.objectRunFont || 'default',
      size: numeric(d.objectRunSize, 'Font size', 1, 1000),
      color: rgb(d.objectRunColor),
      weight: numeric(d.objectRunWeight, 'Font weight', 100, 900),
      italic: d.objectRunItalic === 'true',
      letter_spacing: numeric(d.objectRunLetterSpacing, 'Letter spacing', -1000, 1000),
      word_spacing: numeric(d.objectRunWordSpacing, 'Word spacing', -1000, 1000),
      baseline_shift: numeric(d.objectRunBaselineShift, 'Baseline shift', -10000, 10000),
      underline: d.objectRunUnderline === 'true',
      strike: d.objectRunStrike === 'true',
      language: language || null,
    };
    this.owner.studio.status =
      'Text run updated in draft. Apply text frame to save the PDF change.';
    this.owner.studio.publish();
  }
  add() {
    const frame = this.require();
    if (frame.runs.length >= 4096)
      throw new Error('A text frame may contain at most 4096 styled runs.');
    this.applyRun();
    const index = Number(this.draft.objectRunIndex) + 1;
    frame.runs.splice(index, 0, { ...clone(frame.runs[index - 1]), text: '' });
    this.select(index);
  }
  delete() {
    const frame = this.require(),
      index = Number(this.draft.objectRunIndex);
    if (frame.runs.length === 1) throw new Error('A text frame must retain at least one run.');
    if (!Number.isInteger(index) || !frame.runs[index]) throw new Error('Choose a text run.');
    frame.runs.splice(index, 1);
    this.select(Math.min(index, frame.runs.length - 1));
  }
  value() {
    this.applyRun();
    const frame = clone(this.require()),
      d = this.draft,
      geometry = this.owner.geometry();
    const view = multiply(geometry.pdfToView, this.matrix);
    const widthScale = Math.hypot(view[0] * geometry.width, view[1] * geometry.height);
    const heightScale = Math.hypot(view[2] * geometry.width, view[3] * geometry.height);
    const r = frame.rect;
    const coordinate = (key, label, min) =>
      d[key] === this.geometryDraft[key]
        ? this.geometryExact[key]
        : numeric(d[key], label, min, 1e7);
    frame.rect = [
      r[0],
      r[1],
      r[0] + coordinate('objectFrameWidth', 'Frame width', 0.01) / widthScale,
      r[1] + coordinate('objectFrameHeight', 'Frame height', 0.01) / heightScale,
    ];
    // Dimensions follow the frame's own axes, so a width change reflows text
    // without scaling its glyphs or losing an existing rotation/skew.
    const anchor = point(this.matrix, [frame.rect[0], frame.rect[3]]);
    const desired = point(geometry.viewToPdf, [
      coordinate('objectFrameX', 'Frame X', -1e7) / geometry.width,
      coordinate('objectFrameY', 'Frame Y', -1e7) / geometry.height,
    ]);
    const matrix = [...this.matrix];
    matrix[4] += desired[0] - anchor[0];
    matrix[5] += desired[1] - anchor[1];
    if (Object.keys(this.geometryDraft).every((key) => d[key] === this.geometryDraft[key])) {
      frame.rect = [...this.require().rect];
      matrix.splice(0, 6, ...this.matrix);
    }
    if (!this.hasFrame) {
      frame.rect = [
        frame.rect[0] + matrix[4],
        frame.rect[1] + matrix[5],
        frame.rect[2] + matrix[4],
        frame.rect[3] + matrix[5],
      ];
      matrix[4] = matrix[5] = 0;
    }
    frame.alignment = choice(
      d.objectFrameAlignment,
      ['start', 'end', 'left', 'center', 'right', 'justify'],
      'alignment',
    );
    frame.direction = choice(d.objectFrameDirection, ['auto', 'ltr', 'rtl'], 'text direction');
    frame.writing_mode = choice(
      d.objectFrameWritingMode,
      ['horizontal', 'vertical_rl', 'vertical_lr'],
      'writing mode',
    );
    frame.text_orientation = choice(
      d.objectFrameOrientation || 'upright',
      ['upright', 'mixed', 'sideways'],
      'vertical orientation',
    );
    frame.overflow = choice(d.objectFrameOverflow, ['error', 'clip'], 'overflow behavior');
    frame.line_spacing = numeric(d.objectFrameLineSpacing, 'Line spacing', 0.5, 10);
    frame.paragraph_spacing = numeric(d.objectFrameParagraphSpacing, 'Paragraph spacing', 0, 10000);
    return { frame, matrix };
  }
}
