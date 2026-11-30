/** Typed drafts for native text stories and exact occurrence search replacement. */
export const TEXT_TOOLS_DRAFT = Object.freeze({
  storyId: '',
  storyText: '',
  storyPages: 'current',
  storyLeft: '54',
  storyBottom: '54',
  storyWidth: '504',
  storyHeight: '684',
  storyFont: 'default',
  storySize: '12',
  storyLineSpacing: '1.2',
  storyParagraphSpacing: '0',
  storyWritingMode: 'horizontal',
  storyOrientation: 'upright',
  storyAlignment: 'start',
  storyDirection: 'auto',
  storyOverflow: 'error',
  storyLayoutMode: 'pages',
  storyFormatting: 'preserve',
  storyFramesJSON: '',
  storySourceJSON: '',
  searchText: '',
  searchCase: false,
  searchWholeWord: false,
  searchReplacement: '',
  searchResultPage: '0',
});
const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', { fatal: true });
const clone = (value) => JSON.parse(JSON.stringify(value));
const value = (draft, key) => draft?.[key] ?? TEXT_TOOLS_DRAFT[key];
const number = (raw, label, minimum, maximum) => {
  const result = Number(raw);
  if (String(raw).trim() === '' || !Number.isFinite(result) || result < minimum || result > maximum)
    throw new Error(`${label} must be between ${minimum} and ${maximum}.`);
  return result;
};
const choice = (raw, choices, label) => {
  if (!choices.includes(raw)) throw new Error(`Choose a valid ${label}.`);
  return raw;
};
const text = (raw) => {
  const result = String(raw ?? '');
  if (
    encoder.encode(result).length > 1_000_000 ||
    /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f]/u.test(result)
  )
    throw new Error(
      'Text exceeds one million UTF-8 bytes or contains unsupported control characters.',
    );
  if (decoder.decode(encoder.encode(result)) !== result)
    throw new Error('Text contains an incomplete Unicode character.');
  return result;
};
function json(raw, label) {
  if (String(raw).length > 2_000_000) throw new Error(`${label} exceeds its size limit.`);
  try {
    return JSON.parse(raw);
  } catch {
    throw new Error(`${label} is not valid JSON.`);
  }
}
function pages(raw, pageCount, pageIndex) {
  if (!Number.isInteger(pageCount) || pageCount < 1)
    throw new Error('Open a PDF before creating text frames.');
  raw = String(raw || 'current')
    .trim()
    .toLowerCase();
  if (raw === 'current') return [Math.max(0, Math.min(pageCount - 1, pageIndex || 0))];
  if (raw === 'all') {
    if (pageCount > 128) throw new Error('Choose up to 128 pages for one story.');
    return Array.from({ length: pageCount }, (_, page) => page);
  }
  const result = [];
  for (const item of raw.split(',')) {
    const match = /^\s*(\d+)\s*(?:[-–]\s*(\d+))?\s*$/.exec(item);
    if (!match) throw new Error('Use page numbers or ranges, such as 1, 3–5.');
    const start = Number(match[1]),
      end = Number(match[2] || match[1]);
    if (
      !Number.isSafeInteger(start) ||
      !Number.isSafeInteger(end) ||
      start < 1 ||
      end < 1 ||
      start > pageCount ||
      end > pageCount
    )
      throw new Error(`Choose pages between 1 and ${pageCount}.`);
    if (result.length + Math.abs(end - start) + 1 > 128)
      throw new Error('A story can contain at most 128 frames.');
    const delta = end >= start ? 1 : -1;
    for (let page = start; ; page += delta) {
      result.push(page - 1);
      if (page === end) break;
    }
  }
  return result;
}
function validateFrames(frames, pageCount) {
  if (!Array.isArray(frames) || !frames.length || frames.length > 128)
    throw new Error('A story requires one to 128 linked frames.');
  const targets = new Set();
  return frames.map((frame, index) => {
    if (!Number.isInteger(frame.page) || frame.page < 0 || frame.page >= pageCount)
      throw new Error(`Frame ${index + 1} has an invalid page.`);
    if (
      !Array.isArray(frame.rect) ||
      frame.rect.length !== 4 ||
      frame.rect.some((v) => !Number.isFinite(v) || Math.abs(v) > 1e7) ||
      frame.rect[2] <= frame.rect[0] ||
      frame.rect[3] <= frame.rect[1]
    )
      throw new Error(`Frame ${index + 1} needs a positive rectangle.`);
    if (
      frame.matrix != null &&
      (!Array.isArray(frame.matrix) ||
        frame.matrix.length !== 6 ||
        frame.matrix.some((v) => !Number.isFinite(v) || Math.abs(v) > 1e7) ||
        Math.abs(frame.matrix[0] * frame.matrix[3] - frame.matrix[1] * frame.matrix[2]) < 1e-8)
    )
      throw new Error(`Frame ${index + 1} has an invalid affine transform.`);
    if (
      frame.target_page != null &&
      (!Number.isInteger(frame.target_page) ||
        frame.target_page < 0 ||
        frame.target_page >= pageCount)
    )
      throw new Error(`Frame ${index + 1} has an invalid source page.`);
    if (frame.target) {
      if (
        typeof frame.target.id !== 'string' ||
        !frame.target.id ||
        typeof frame.target.fingerprint !== 'string' ||
        !frame.target.fingerprint
      )
        throw new Error(`Frame ${index + 1} is missing its inspected occurrence identity.`);
      const key = `${frame.target_page ?? frame.page}:${frame.target.id}`;
      if (targets.has(key))
        throw new Error('Each linked frame must use a different text occurrence.');
      targets.add(key);
    }
    return clone(frame);
  });
}

/** Splice exact UTF-8 boundaries while retaining untouched run styles. */
export function spliceStyledRuns(runs, start, end, replacement) {
  if (!Array.isArray(runs) || !runs.length) throw new Error('The text frame has no styled runs.');
  replacement = text(replacement);
  const original = runs.map((run) => text(run.text)).join('');
  const bytes = encoder.encode(original);
  if (
    !Number.isInteger(start) ||
    !Number.isInteger(end) ||
    start < 0 ||
    start > end ||
    end > bytes.length
  )
    throw new Error('The text match range is no longer valid.');
  try {
    decoder.decode(bytes.subarray(0, start));
    decoder.decode(bytes.subarray(end));
  } catch {
    throw new Error('The text match splits a Unicode character.');
  }
  const output = [];
  let offset = 0,
    inserted = false;
  for (const run of runs) {
    const bytes = encoder.encode(run.text),
      next = offset + bytes.length;
    if (next <= start && !(start === end && next === start && !inserted)) output.push(clone(run));
    else if (offset >= end && inserted) output.push(clone(run));
    else {
      const before = decoder.decode(
        bytes.subarray(0, Math.max(0, Math.min(bytes.length, start - offset))),
      );
      const after = decoder.decode(
        bytes.subarray(Math.max(0, Math.min(bytes.length, end - offset))),
      );
      if (!inserted) {
        const part = before + replacement + after;
        if (part) output.push({ ...clone(run), text: part });
        inserted = true;
      } else if (after) output.push({ ...clone(run), text: after });
    }
    offset = next;
  }
  if (!inserted && replacement) {
    if (output.length) output.at(-1).text += replacement;
    else output.push({ ...clone(runs[0]), text: replacement });
  }
  if (!output.length) output.push({ ...clone(runs[0]), text: '' });
  text(output.map((run) => run.text).join(''));
  return output;
}
function updateSource(runs, replacement) {
  const original = runs.map((run) => run.text).join('');
  if (original === replacement) return clone(runs);
  const before = Array.from(original),
    after = Array.from(replacement);
  let first = 0,
    last = 0;
  while (first < before.length && first < after.length && before[first] === after[first]) first++;
  while (
    last < before.length - first &&
    last < after.length - first &&
    before.at(-1 - last) === after.at(-1 - last)
  )
    last++;
  const prefix = before.slice(0, first).join(''),
    suffix = before.slice(before.length - last).join('');
  return spliceStyledRuns(
    runs,
    encoder.encode(prefix).length,
    encoder.encode(original).length - encoder.encode(suffix).length,
    after.slice(first, after.length - last).join(''),
  );
}

export function storyDraft(stored, existingDraft = {}) {
  const story = stored?.story || stored;
  if (!story?.frames?.length || !story?.runs?.length)
    throw new Error('Choose a stored text story.');
  const first = story.frames[0],
    run = story.runs[0];
  return {
    ...TEXT_TOOLS_DRAFT,
    ...existingDraft,
    storyId: story.id,
    storyText: story.runs.map((run) => run.text).join(''),
    storyPages: story.frames.map((frame) => frame.page + 1).join(', '),
    storyLeft: String(first.rect[0]),
    storyBottom: String(first.rect[1]),
    storyWidth: String(first.rect[2] - first.rect[0]),
    storyHeight: String(first.rect[3] - first.rect[1]),
    storyFont: run.font || 'default',
    storySize: String(run.size || 12),
    storyLineSpacing: String(story.line_spacing ?? 1.2),
    storyParagraphSpacing: String(story.paragraph_spacing ?? 0),
    storyWritingMode: story.writing_mode || 'horizontal',
    storyOrientation: story.text_orientation || 'upright',
    storyAlignment: story.alignment || 'start',
    storyDirection: story.direction || 'auto',
    storyOverflow: story.overflow || 'error',
    storyLayoutMode: 'preserve',
    storyFormatting: 'preserve',
    storyFramesJSON: JSON.stringify(story.frames),
    storySourceJSON: JSON.stringify(story),
    storyNeedsRepair: !!(stored?.missing_frames?.length || stored?.ambiguous_frames?.length),
  };
}

export function buildTextStory(draft = {}, { pageCount, pageIndex = 0, stories = [] } = {}) {
  const source = value(draft, 'storySourceJSON')
    ? json(value(draft, 'storySourceJSON'), 'Stored story source')
    : null;
  const body = text(value(draft, 'storyText'));
  let id = String(value(draft, 'storyId') || '').trim();
  if (!id) {
    const used = new Set(stories.map((stored) => (stored.story || stored).id));
    let index = 1;
    while (used.has(`story-${index}`)) index++;
    id = `story-${index}`;
  }
  if (!id || encoder.encode(id).length > 128 || /[\u0000-\u001f\u007f-\u009f]/u.test(id))
    throw new Error('Story names must contain one to 128 non-control bytes.');
  const layoutMode = choice(value(draft, 'storyLayoutMode'), ['pages', 'preserve'], 'frame layout');
  let frames;
  if (layoutMode === 'preserve') {
    if (draft.storyNeedsRepair)
      throw new Error(
        'Some linked frames are missing or ambiguous. Choose a new page layout to rebuild this story.',
      );
    frames = value(draft, 'storyFramesJSON')
      ? json(value(draft, 'storyFramesJSON'), 'Linked frames')
      : source?.frames;
  } else {
    const left = number(value(draft, 'storyLeft'), 'Left', -1e7, 1e7),
      bottom = number(value(draft, 'storyBottom'), 'Bottom', -1e7, 1e7);
    const width = number(value(draft, 'storyWidth'), 'Frame width', 0.01, 1e7),
      height = number(value(draft, 'storyHeight'), 'Frame height', 0.01, 1e7);
    frames = pages(value(draft, 'storyPages'), pageCount, pageIndex).map((page, index) => {
      const previous = source?.frames?.[index];
      return {
        page,
        rect: [left, bottom, left + width, bottom + height],
        matrix: null,
        target: previous?.target || null,
        ...(previous?.target && previous.page !== page
          ? { target_page: previous.target_page ?? previous.page }
          : {}),
      };
    });
  }
  frames = validateFrames(frames, pageCount);
  let runs = source?.runs?.length
    ? updateSource(source.runs, body)
    : [
        {
          text: body,
          font: value(draft, 'storyFont'),
          size: number(value(draft, 'storySize'), 'Font size', 1, 1000),
        },
      ];
  if (
    choice(value(draft, 'storyFormatting'), ['preserve', 'uniform'], 'text formatting') ===
    'uniform'
  ) {
    const font = String(value(draft, 'storyFont') || 'default'),
      size = number(value(draft, 'storySize'), 'Font size', 1, 1000);
    if (encoder.encode(font).length > 256 || /[\u0000-\u001f\u007f-\u009f]/u.test(font))
      throw new Error('Choose a valid font.');
    runs = runs.map((run) => ({ ...run, font, size }));
  }
  if (runs.length > 1024) throw new Error('A story can contain at most 1024 styled runs.');
  return {
    id,
    runs,
    frames,
    alignment: choice(
      value(draft, 'storyAlignment'),
      ['start', 'end', 'left', 'center', 'right', 'justify'],
      'paragraph alignment',
    ),
    direction: choice(value(draft, 'storyDirection'), ['auto', 'ltr', 'rtl'], 'text direction'),
    writing_mode: choice(
      value(draft, 'storyWritingMode'),
      ['horizontal', 'vertical_rl', 'vertical_lr'],
      'writing mode',
    ),
    text_orientation: choice(
      value(draft, 'storyOrientation'),
      ['upright', 'mixed', 'sideways'],
      'vertical orientation',
    ),
    line_spacing: number(value(draft, 'storyLineSpacing'), 'Line spacing', 0.5, 10),
    paragraph_spacing: number(value(draft, 'storyParagraphSpacing'), 'Paragraph spacing', 0, 10000),
    overflow: choice(value(draft, 'storyOverflow'), ['error', 'keep_overset'], 'overflow behavior'),
  };
}

export function searchReplacement(match, replacement, { stories = [] } = {}) {
  if (!match?.editable || !match.target?.id || !match.target?.fingerprint)
    throw new Error('This occurrence cannot be replaced with its current font mapping.');
  if (!Number.isInteger(match.page) || match.page < 0)
    throw new Error('The match page is invalid.');
  replacement = text(replacement);
  const original = text(match.text),
    bytes = encoder.encode(original);
  const start = match.byte_start,
    end = match.byte_end;
  if (
    !Number.isInteger(start) ||
    !Number.isInteger(end) ||
    start < 0 ||
    start >= end ||
    end > bytes.length
  )
    throw new Error('Search again before replacing a stale text range.');
  let before, after;
  try {
    before = decoder.decode(bytes.subarray(0, start));
    after = decoder.decode(bytes.subarray(end));
  } catch {
    throw new Error('The match splits a Unicode character.');
  }
  const link = match.text_frame?.story_link;
  if (link) {
    const stored = stories.find((entry) => (entry.story || entry).id === link.story_id);
    if (!stored)
      throw new Error('Refresh the linked story before replacing text inside its frames.');
    if (stored.missing_frames?.length || stored.ambiguous_frames?.length)
      throw new Error('Repair the linked frames before replacing story text.');
    const story = clone(stored.story || stored),
      source = story.runs.map((run) => run.text).join('');
    const sourceBytes = encoder.encode(source);
    let frameText;
    try {
      frameText = decoder.decode(sourceBytes.subarray(link.source_start, link.source_end));
    } catch {
      throw new Error('The linked frame source range is invalid.');
    }
    if (frameText !== original)
      throw new Error(
        'This frame was edited outside its linked story. Review the story source before replacing it.',
      );
    story.runs = spliceStyledRuns(
      story.runs,
      link.source_start + start,
      link.source_start + end,
      replacement,
    );
    return { type: 'apply_text_story', story };
  }
  let edit;
  if (
    match.text_frame?.runs?.length &&
    match.text_frame.runs.map((run) => run.text).join('') === original
  ) {
    const frame = clone(match.text_frame);
    frame.runs = spliceStyledRuns(frame.runs, start, end, replacement);
    edit = {
      type: 'replace_text_frame',
      frame,
      matrix: clone(match.text_frame_matrix || [1, 0, 0, 1, 0, 0]),
    };
  } else {
    const color = match.color;
    if (
      !Array.isArray(color) ||
      color.length !== 3 ||
      color.some((value) => !Number.isFinite(value) || value < 0 || value > 1)
    )
      throw new Error('The occurrence has no reusable RGB text color.');
    edit = {
      type: 'replace_text',
      text: text(before + replacement + after),
      size: number(match.font_size, 'Font size', 1, 1000),
      color: [...color],
    };
  }
  return { type: 'edit_objects', page: match.page, targets: [clone(match.target)], edit };
}
