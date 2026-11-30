import test from 'node:test';
import assert from 'node:assert/strict';
import { PdfEditingWorkspace } from '../web/lib/pdf-editing.js';
import { createFontDispatcher } from '../web/lib/font-worker.js';

const info = {
  format: 'collection',
  faces: [
    {
      index: 0,
      name: 'Restricted Face',
      family: 'Family',
      weight: 400,
      italic: false,
      embeddable: false,
      reason: 'font embedding flags prohibit outline embedding',
    },
    {
      index: 1,
      name: 'Family Italic',
      family: 'Family',
      weight: 400,
      italic: true,
      embeddable: true,
      reason: null,
    },
  ],
};
const normalized = new Uint8Array([0, 1, 0, 0, 9, 8, 7]);
const file = () => new File([new Uint8Array([116, 116, 99, 102, 1, 2, 3])], 'Family.ttc');
function harness() {
  const requests = [];
  const studio = {
    document: { id: 'document-1' },
    page: { id: 'page-1', pdfSourceId: 'source-1', pdfPage: 0 },
    documentTools: { draft: {} },
    publish() {},
    assets: {
      async get() {
        return new Blob(['source']);
      },
    },
    processor: {
      async request(operation, payload) {
        requests.push({ operation, payload });
        if (operation === 'font-container-inspect') return structuredClone(info);
        if (operation === 'font-container-extract') return { bytes: normalized.slice() };
        if (operation === 'pdf-font') return true;
        throw new Error(`Unexpected operation ${operation}`);
      },
    },
  };
  const editing = new PdfEditingWorkspace(studio);
  return { studio, editing, requests };
}

test('collection selection stages metadata and imports only the selected normalized face', async () => {
  const { studio, editing, requests } = harness();
  await editing.setFont(file());
  assert.equal(editing.font, null);
  assert.equal(editing.registeredFonts.size, 0);
  const pending = editing.fontImportSnapshot();
  assert.equal(pending.faceIndex, 1);
  assert.equal(pending.faces.length, 2);
  assert.ok(!('bytes' in pending) && !('document' in pending));
  assert.deepEqual(
    requests.map(({ operation }) => operation),
    ['font-container-inspect'],
  );
  await editing.importFont();
  assert.deepEqual(editing.font, normalized);
  assert.deepEqual(editing.registeredFonts.get('Family Italic'), normalized);
  assert.equal(editing.draft.objectRunFont, 'registered:Family Italic');
  assert.equal(studio.documentTools.draft.storyFont, 'registered:Family Italic');
  assert.equal(editing.pendingFont, null);
  assert.equal(requests[1].payload.index, 1);
  assert.deepEqual(requests[2].payload.font, normalized);
  assert.deepEqual(requests[2].payload.fonts, [{ name: 'Family Italic', bytes: normalized }]);
});

test('unsupported faces preserve their exact reason and never mutate the registered fonts', async () => {
  const { editing, requests } = harness();
  await editing.setFont(file());
  editing.selectFontFace(0);
  await assert.rejects(editing.importFont(), /embedding flags prohibit outline embedding/);
  assert.equal(requests.length, 1);
  assert.equal(editing.registeredFonts.size, 0);
  editing.cancelFontImport();
  assert.equal(editing.fontImportSnapshot(), null);
});

test('source changes discard staged bytes and stale extraction cannot commit a font', async () => {
  const { studio, editing, requests } = harness();
  await editing.setFont(file());
  studio.page = { ...studio.page, id: 'other-page' };
  assert.equal(editing.fontImportSnapshot(), null);
  assert.equal(editing.pendingFont, null);
  await editing.setFont(file());
  const original = studio.processor.request;
  studio.processor.request = async (operation, payload) => {
    const result = await original(operation, payload);
    if (operation === 'font-container-extract') studio.document = { ...studio.document };
    return result;
  };
  await assert.rejects(editing.importFont(), /changed during import/);
  assert.equal(editing.font, null);
  assert.equal(editing.registeredFonts.size, 0);
  assert.ok(!requests.some(({ operation }) => operation === 'pdf-font'));
});

test('font extraction errors leave staged choices reviewable without changing the default', async () => {
  const { studio, editing } = harness();
  await editing.setFont(file());
  studio.processor.request = async () => {
    throw new Error('Malformed collection table directory');
  };
  await assert.rejects(editing.importFont(), /Malformed collection/);
  assert.equal(editing.font, null);
  assert.equal(editing.fontImportSnapshot().busy, false);
  assert.match(editing.fontImportSnapshot().error, /Malformed collection/);
});

test('font worker validates indices and sizes and returns an actual extracted byte array', async () => {
  const calls = [];
  const dispatch = createFontDispatcher({
    inspectFontContainer(bytes) {
      calls.push(['inspect', bytes.length]);
      return JSON.stringify(info);
    },
    extractFontFace(bytes, index) {
      calls.push(['extract', bytes.length, index]);
      return normalized;
    },
  });
  assert.deepEqual(await dispatch('font-container-inspect', { bytes: [1] }), info);
  assert.deepEqual(await dispatch('font-container-extract', { bytes: [1], index: 1 }), {
    bytes: normalized,
  });
  await assert.rejects(
    dispatch('font-container-extract', { bytes: [1], index: -1 }),
    /valid font face/,
  );
  await assert.rejects(dispatch('font-container-inspect', { bytes: [] }), /between 1 byte/);
  await assert.rejects(
    dispatch('font-container-extract', { bytes: [1], index: 256 }),
    /valid font face/,
  );
  assert.deepEqual(calls, [
    ['inspect', 1],
    ['extract', 1, 1],
  ]);
});
