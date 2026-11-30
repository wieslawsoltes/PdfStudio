import test from 'node:test';
import assert from 'node:assert/strict';
import {
  buildTextStory,
  storyDraft,
  searchReplacement,
  spliceStyledRuns,
  TEXT_TOOLS_DRAFT,
} from '../web/lib/text-tools.js';
const stored = {
  story: {
    id: 'article',
    runs: [
      { text: 'First café ', font: 'embedded:abc', size: 14, color: [1, 0, 0], italic: true },
      {
        text: 'last line',
        font: 'standard:Helvetica-Bold',
        size: 18,
        color: [0, 0, 1],
        weight: 700,
      },
    ],
    frames: [
      {
        page: 0,
        rect: [10, 20, 200, 100],
        matrix: [0.8, 0.2, -0.3, 1, 42, 75],
        target: { id: 'first', fingerprint: 'f1' },
      },
      {
        page: 1,
        rect: [30, 40, 300, 130],
        matrix: null,
        target: { id: 'second', fingerprint: 'f2' },
      },
    ],
    alignment: 'start',
    direction: 'auto',
    writing_mode: 'horizontal',
    line_spacing: 1.2,
    paragraph_spacing: 4,
    overflow: 'error',
  },
  missing_frames: [],
  ambiguous_frames: [],
};
test('selecting a story preserves rich runs, occurrence identities and affine frame bases', () => {
  const draft = storyDraft(stored);
  const story = buildTextStory(draft, { pageCount: 3, stories: [stored] });
  assert.deepEqual(story.runs, stored.story.runs);
  assert.deepEqual(story.frames, stored.story.frames);
  assert.equal(story.text_orientation, 'upright');
});
test('uniform page layout carries explicit source pages when frames move and limits expansion', () => {
  const draft = {
    ...storyDraft(stored),
    storyLayoutMode: 'pages',
    storyPages: '3,1',
    storyWidth: '220',
  };
  const story = buildTextStory(draft, { pageCount: 3, stories: [stored] });
  assert.deepEqual(
    story.frames.map((f) => [f.page, f.target_page, f.target.id]),
    [
      [2, 0, 'first'],
      [0, 1, 'second'],
    ],
  );
  assert.equal(story.frames[0].rect[2] - story.frames[0].rect[0], 220);
  assert.throws(
    () => buildTextStory({ ...TEXT_TOOLS_DRAFT, storyPages: '1-1000000' }, { pageCount: 1000000 }),
    /128/,
  );
  assert.throws(
    () => buildTextStory({ ...TEXT_TOOLS_DRAFT, storyPages: '3-5' }, { pageCount: 3 }),
    /between/,
  );
});
test('story source changes retain unaffected outer style spans and preserve Unicode boundaries', () => {
  const draft = { ...storyDraft(stored), storyText: 'First coffee last line' };
  const story = buildTextStory(draft, { pageCount: 2 });
  assert.equal(story.runs.map((r) => r.text).join(''), draft.storyText);
  assert.equal(story.runs[0].italic, true);
  assert.equal(story.runs.at(-1).weight, 700);
  assert.deepEqual(
    spliceStyledRuns(
      [
        { text: 'ab', size: 10 },
        { text: 'cd', size: 20 },
      ],
      1,
      3,
      'X',
    ),
    [
      { text: 'aX', size: 10 },
      { text: 'd', size: 20 },
    ],
  );
  assert.throws(() => spliceStyledRuns([{ text: 'é' }], 1, 2, 'x'), /Unicode/);
});
test('native search replacement respects UTF8 match offsets and preserves rich-frame transforms', () => {
  const match = {
    page: 1,
    target: { id: 'text', fingerprint: 'version' },
    editable: true,
    text: 'aé猫z',
    byte_start: 3,
    byte_end: 6,
    font_size: 12,
    color: [0, 0, 0],
  };
  assert.equal(searchReplacement(match, 'B').edit.text, 'aéBz');
  const rich = {
    ...match,
    text_frame: {
      rect: [0, 0, 100, 40],
      runs: [
        { text: 'aé', size: 10 },
        { text: '猫z', size: 20 },
      ],
    },
    text_frame_matrix: [1, 0.2, 0.1, 1, 30, 40],
  };
  const command = searchReplacement(rich, 'B');
  assert.equal(command.edit.type, 'replace_text_frame');
  assert.deepEqual(command.edit.matrix, rich.text_frame_matrix);
  assert.equal(command.edit.frame.runs[1].text, 'Bz');
  assert.equal(command.edit.frame.runs[1].size, 20);
  assert.throws(() => searchReplacement({ ...match, byte_start: 2 }, ''), /Unicode/);
  assert.throws(() => searchReplacement({ ...match, editable: false }, ''), /cannot/);
});
test('search inside a linked frame updates the complete source atomically', () => {
  const source = {
    story: {
      ...stored.story,
      runs: [{ text: 'one two three', size: 14 }],
      frames: stored.story.frames,
    },
  };
  const match = {
    page: 0,
    target: stored.story.frames[0].target,
    editable: true,
    text: 'one two ',
    byte_start: 4,
    byte_end: 7,
    text_frame: {
      runs: [{ text: 'one two ', size: 14 }],
      story_link: {
        story_id: 'article',
        frame_index: 0,
        frame_count: 2,
        source_start: 0,
        source_end: 8,
      },
    },
  };
  const command = searchReplacement(match, 'changed', { stories: [source] });
  assert.equal(command.type, 'apply_text_story');
  assert.equal(command.story.runs[0].text, 'one changed three');
  assert.deepEqual(command.story.frames, stored.story.frames);
  assert.throws(() => searchReplacement(match, 'changed'), /Refresh the linked story/);
});
test('new story identities avoid collisions and drafts reject repaired-state ambiguity', () => {
  const story = buildTextStory(
    { ...TEXT_TOOLS_DRAFT, storyText: 'A' },
    { pageCount: 2, pageIndex: 1, stories: [{ story: { id: 'story-1' } }] },
  );
  assert.equal(story.id, 'story-2');
  assert.equal(story.frames[0].page, 1);
  assert.throws(
    () => buildTextStory({ ...storyDraft(stored), storyNeedsRepair: true }, { pageCount: 2 }),
    /missing or ambiguous/,
  );
  assert.throws(
    () => buildTextStory({ ...TEXT_TOOLS_DRAFT, storyLineSpacing: '0.2' }, { pageCount: 1 }),
    /0.5/,
  );
});
