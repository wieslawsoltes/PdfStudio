import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { resolve, join } from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';
import { PDFDocument, PDFName, PDFDict, PDFString, StandardFonts } from 'pdf-lib';
import { assembleNativePages } from '../web/lib/pdf-native-assembly.js';
import { saveOriginalPdf } from '../web/lib/pdf-native-save.js';
import { readNativeAnnotations } from '../web/lib/pdf-annotations.js';
import { newDocument, newPage } from '../web/lib/model.js';

test('native page assembly streams unique sources and aborts its worker session after a failed merge', async () => {
  const calls = [];
  const document = {
    pages: [
      { pdfSourceId: 'a', pdfPage: 1 },
      { pdfSourceId: 'b', pdfPage: 0 },
      { pdfSourceId: 'a', pdfPage: 1 },
    ],
  };
  const processor = {
    async request(type, data) {
      calls.push([type, data]);
      if (type === 'pdf-native-begin') return { assemblyId: 7, pageCount: 1 };
      if (type === 'pdf-native-merge') throw new Error('Malformed second source');
      assert.equal(type, 'pdf-native-abort');
      return true;
    },
  };
  await assert.rejects(
    assembleNativePages(document, { get: async () => new Blob(['PDF']) }, processor),
    /Malformed second/,
  );
  assert.deepEqual(
    calls.map(([type]) => type),
    ['pdf-native-begin', 'pdf-native-merge', 'pdf-native-abort'],
  );
  assert.deepEqual(calls[0][1].pages, [1]);
  assert.equal(calls[2][1].assemblyId, 7);
});

test('native assembly refuses excess cumulative source bytes before allocating or merging them', async () => {
  const calls = [],
    allocated = [];
  const pages = [
    { pdfSourceId: 'a', pdfPage: 0 },
    { pdfSourceId: 'b', pdfPage: 0 },
  ];
  const assets = {
    get: async (id) => ({
      size: 140 * 1024 * 1024,
      arrayBuffer: async () => {
        allocated.push(id);
        return new Uint8Array([1, 2, 3]).buffer;
      },
    }),
  };
  const processor = {
    request: async (type) => {
      calls.push(type);
      if (type === 'pdf-native-begin') return { assemblyId: 8, pageCount: 1 };
      assert.equal(type, 'pdf-native-abort');
      return true;
    },
  };
  await assert.rejects(assembleNativePages({ pages }, assets, processor), /256 MB/);
  assert.deepEqual(allocated, ['a']);
  assert.deepEqual(calls, ['pdf-native-begin', 'pdf-native-abort']);
});

test('native saving rejects an oversized first source before reading or parsing its bytes', async () => {
  const document = newDocument();
  document.pages = [
    newPage('preview', 'Large PDF', 300, 400, { pdfSourceId: 'large', pdfPage: 0 }),
  ];
  let allocated = false,
    assembled = false;
  const assets = {
    get: async () => ({
      size: 256 * 1024 * 1024 + 1,
      arrayBuffer: async () => {
        allocated = true;
        throw new Error('must not allocate');
      },
    }),
  };
  await assert.rejects(
    saveOriginalPdf(document, assets, {
      assembleNative: async () => {
        assembled = true;
      },
    }),
    /256 MB/,
  );
  assert.equal(allocated, false);
  assert.equal(assembled, false);
});

const root = fileURLToPath(new URL('..', import.meta.url));
const directory = resolve(root, process.env.PDF_STUDIO_ENGINE_DIR || 'dist/engine');
let binary;
try {
  binary = await readFile(join(directory, 'pdf_studio_wasm_bg.wasm'));
} catch (error) {
  if (process.env.PDF_STUDIO_REQUIRE_WASM === '1') throw error;
  test(
    'compiled native PDF page assembly',
    { skip: 'Build the Wasm engine before native page assembly integration.' },
    () => {},
  );
}

if (binary) {
  const engine = await import(pathToFileURL(join(directory, 'pdf_studio_wasm.js')));
  engine.initSync({ module: binary });
  const key = PDFName.of;
  const viewport = {
    transform: [1, 0, 0, -1, 0, 400],
    width: 300,
    height: 400,
    rotation: 0,
    convertToViewportPoint: (x, y) => [x, 400 - y],
  };
  async function fixture(label) {
    const pdf = await PDFDocument.create();
    const font = await pdf.embedFont(StandardFonts.Helvetica);
    const pages = [pdf.addPage([300, 400]), pdf.addPage([300, 400])];
    pages.forEach((page, index) =>
      page.drawText(`${label} page ${index}`, { x: 30, y: 200, font }),
    );
    const field = pdf.getForm().createTextField('Customer');
    field.setText(label);
    for (const page of pages) field.addToPage(page, { x: 10, y: 20, width: 120, height: 24, font });
    const note = pdf.context.register(
      pdf.context.obj({
        Type: 'Annot',
        Subtype: 'Text',
        Rect: [30, 300, 54, 324],
        NM: PDFString.of(`note-${label}`),
        Contents: PDFString.of(`Review ${label}`),
        T: PDFString.of('Reviewer'),
        Name: 'Help',
        F: 4,
        P: pages[0].ref,
        VendorData: PDFString.of('keep annotation extension'),
      }),
    );
    pages[0].node.Annots().push(note);
    pdf.catalog.set(key('PrivateCatalog'), PDFString.of(label));
    await pdf.attach(new TextEncoder().encode(`attachment:${label}`), 'evidence.txt');
    const bytes = await pdf.save();
    const reopened = await PDFDocument.load(bytes);
    const reviews = reopened.getPages().map((page) => readNativeAnnotations(page, viewport));
    return { bytes, reviews };
  }
  function processor() {
    let next = 1;
    const sessions = new Map();
    return {
      sessions,
      async request(type, data) {
        if (type === 'pdf-native-begin') {
          const editor = new engine.PdfEditorSession(data.bytes, '{}');
          try {
            const outcomes = JSON.parse(
              editor.apply(JSON.stringify([{ type: 'select_pages', pages: data.pages }])),
            );
            const assemblyId = next++;
            sessions.set(assemblyId, { editor, outcomes });
            return { assemblyId, pageCount: JSON.parse(editor.inspect()).pages.length };
          } catch (error) {
            editor.free();
            throw error;
          }
        }
        const { editor, outcomes } = sessions.get(data.assemblyId);
        if (type === 'pdf-native-abort') {
          editor.free();
          sessions.delete(data.assemblyId);
          return true;
        }
        if (type === 'pdf-native-merge') {
          outcomes.push(
            JSON.parse(
              editor.merge(
                data.bytes,
                JSON.stringify(data.pages),
                JSON.parse(editor.inspect()).pages.length,
              ),
            ),
          );
          return { pageCount: JSON.parse(editor.inspect()).pages.length };
        }
        assert.equal(type, 'pdf-native-finish');
        try {
          outcomes.push(
            ...JSON.parse(
              editor.apply(JSON.stringify([{ type: 'select_pages', pages: data.pages }])),
            ),
          );
          return { bytes: editor.save(), info: JSON.parse(editor.inspect()), outcomes };
        } finally {
          editor.free();
          sessions.delete(data.assemblyId);
        }
      },
    };
  }
  test('actual Wasm native assembly retains forms and rebinds pending review edits independently on copied pages', async () => {
    const a = await fixture('Alpha'),
      b = await fixture('Beta');
    const sources = new Map([
      ['a', a],
      ['b', b],
    ]);
    const assets = {
      get: async (id) => new Blob([sources.get(id).bytes], { type: 'application/pdf' }),
    };
    const document = newDocument();
    const choices = [
      ['a', 1],
      ['b', 0],
      ['a', 0],
      ['a', 0],
    ];
    document.pages = choices.map(([id, index], position) => {
      const reviews = sources.get(id).reviews[index];
      return newPage(`preview-${position}`, `Page ${position}`, 300, 400, {
        pdfSourceId: id,
        pdfPage: index,
        annotations: structuredClone(reviews.annotations),
        pdfImportedAnnotationIds: reviews.importedIds,
        pdfAnnotationBaseline: JSON.stringify(reviews.annotations),
      });
    });
    document.pages[1].annotations[0].contents = 'Edited imported review';
    document.pages[2].annotations[0].contents = 'Edited original review';
    document.pages[3].annotations[0].contents = 'Independent duplicate review';
    const before = structuredClone(document),
      transport = processor();
    const font = new Uint8Array(
      await readFile(
        join(root, 'node_modules/pdfjs-dist/standard_fonts/LiberationSans-Regular.ttf'),
      ),
    );
    const blob = await saveOriginalPdf(document, assets, {
      loadFont: async () => font,
      assembleNative: (document, assets) => assembleNativePages(document, assets, transport),
    });
    assert.deepEqual(
      document,
      before,
      'Saving must not mutate project sources or review identities',
    );
    assert.equal(transport.sessions.size, 0);
    const output = await PDFDocument.load(await blob.arrayBuffer());
    assert.equal(output.getPageCount(), 4);
    const fields = output.getForm().getFields();
    assert.equal(fields.length, 3);
    assert.deepEqual(fields.map((field) => field.getText()).sort(), ['Alpha', 'Alpha', 'Beta']);
    assert.equal(new Set(fields.map((field) => field.getName())).size, 3);
    assert.equal(output.catalog.get(key('PrivateCatalog')).decodeText(), 'Alpha');
    const names = output.catalog.lookup(key('Names'), PDFDict);
    assert.equal(names.lookup(key('EmbeddedFiles'), PDFDict).lookup(key('Names')).size(), 4);
    for (const [index, expected] of [
      [1, 'Edited imported review'],
      [2, 'Edited original review'],
      [3, 'Independent duplicate review'],
    ]) {
      const page = output.getPage(index);
      const notes = page.node
        .Annots()
        .asArray()
        .map((ref) => output.context.lookup(ref))
        .filter((dict) => dict.get(key('Subtype'))?.toString() === '/Text');
      assert.equal(notes.length, 1);
      assert.equal(notes[0].get(key('Contents')).decodeText(), expected);
      assert.equal(notes[0].get(key('VendorData')).decodeText(), 'keep annotation extension');
      assert.equal(notes[0].get(key('P')).toString(), page.ref.toString());
    }
  });
}
