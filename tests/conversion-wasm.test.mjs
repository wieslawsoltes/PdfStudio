import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { resolve, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import {
  PDFDocument,
  StandardFonts,
  PDFName,
  degrees,
  pushGraphicsState,
  popGraphicsState,
  rectangle,
  clip,
  endPath,
} from 'pdf-lib';
import { unzipSync, strFromU8 } from 'fflate';

const root = fileURLToPath(new URL('..', import.meta.url));
const directory = resolve(root, process.env.PDF_STUDIO_ENGINE_DIR || 'dist/engine');
let binary;
try {
  binary = await readFile(join(directory, 'pdf_studio_wasm_bg.wasm'));
} catch (error) {
  if (process.env.PDF_STUDIO_REQUIRE_WASM === '1') throw error;
  test(
    'compiled Office review regressions',
    { skip: 'Build the actual Wasm engine first.' },
    () => {},
  );
}
if (binary) {
  const engine = await import(pathToFileURL(join(directory, 'pdf_studio_wasm.js')));
  engine.initSync({ module: binary });
  const xml = (artifact) =>
    Object.entries(unzipSync(artifact.bytes()))
      .filter(([name]) => name.endsWith('.xml'))
      .map(([, bytes]) => strFromU8(bytes))
      .join('\n');
  test('Office conversion omits cropped and explicitly clipped source text without table fallback resurrection', async () => {
    const document = await PDFDocument.create();
    const font = await document.embedFont(StandardFonts.Helvetica);
    const page = document.addPage([400, 600]);
    page.setCropBox(100, 100, 200, 300);
    page.drawText('Visible retained text', { x: 120, y: 350, size: 12, font });
    page.drawText('OUTSIDE-CROP-CONTENT', { x: 20, y: 550, size: 12, font });
    page.drawText('PARTIAL-CROP-CONTENT', { x: 280, y: 160, size: 12, font });
    page.pushOperators(pushGraphicsState(), rectangle(120, 180, 20, 25), clip(), endPath());
    page.drawText('CLIPPED-SUFFIX-CONTENT', { x: 120, y: 190, size: 12, font });
    page.pushOperators(popGraphicsState());
    for (const [text, x, y] of [
      ['HIDDEN', 50, 300],
      ['Amount', 230, 300],
      ['TABLE', 50, 275],
      ['120', 230, 275],
    ])
      page.drawText(text, { x, y, size: 12, font });
    const editor = new engine.PdfEditorSession(await document.save(), '{}');
    let artifact;
    try {
      const preview = JSON.parse(editor.analyzeOffice('{}'));
      assert.ok(preview.omitted_objects >= 3);
      assert.equal(
        preview.tables.length,
        0,
        'A partly cropped table must not restore omitted cell text',
      );
      artifact = editor.exportOffice(JSON.stringify({ format: 'docx' }));
      const contents = xml(artifact);
      assert.match(contents, /Visible retained text/);
      for (const forbidden of [
        'OUTSIDE-CROP-CONTENT',
        'PARTIAL-CROP-CONTENT',
        'CLIPPED-SUFFIX-CONTENT',
        'HIDDEN',
        'TABLE',
      ])
        assert.equal(contents.includes(forbidden), false, forbidden);
      assert.ok(
        JSON.parse(artifact.report()).findings.some((item) => /clipped/i.test(item.message)),
      );
    } finally {
      artifact?.free();
      editor.free();
    }
  });

  test('Office table review identities bind content and reject an old review on changed PDF text', async () => {
    async function create(label) {
      const document = await PDFDocument.create();
      const font = await document.embedFont(StandardFonts.Helvetica);
      const page = document.addPage([400, 600]);
      for (const [text, x, y] of [
        ['Item', 30, 490],
        ['Amount', 230, 490],
        [label, 30, 465],
        ['120', 230, 465],
      ])
        page.drawText(text, { x, y, size: 12, font });
      return new engine.PdfEditorSession(await document.save(), '{}');
    }
    const first = await create('Service');
    const changed = await create('Changed');
    let artifact;
    try {
      const old = JSON.parse(first.analyzeOffice('{}')).tables[0];
      const current = JSON.parse(changed.analyzeOffice('{}')).tables[0];
      assert.ok(old && current);
      assert.notEqual(old.id, current.id);
      assert.throws(
        () =>
          changed.exportOffice(
            JSON.stringify({ format: 'xlsx', reviewed_tables: [{ page: old.page, id: old.id }] }),
          ),
        /no longer matches/i,
      );
      artifact = changed.exportOffice(
        JSON.stringify({
          format: 'xlsx',
          reviewed_tables: [{ page: current.page, id: current.id }],
        }),
      );
      assert.match(xml(artifact), /Changed/);
    } finally {
      artifact?.free();
      first.free();
      changed.free();
    }
  });

  test('Office geometry includes page crop, rotation and UserUnit in physical slide dimensions', async () => {
    const document = await PDFDocument.create();
    const font = await document.embedFont(StandardFonts.Helvetica);
    const page = document.addPage([400, 600]);
    page.setCropBox(100, 100, 200, 300);
    page.setRotation(degrees(90));
    page.node.set(PDFName.of('UserUnit'), document.context.obj(2));
    page.drawText('Rotated physical text', { x: 120, y: 250, size: 12, font });
    const editor = new engine.PdfEditorSession(await document.save(), '{}');
    let artifact;
    try {
      artifact = editor.exportOffice(JSON.stringify({ format: 'pptx' }));
      const packageParts = unzipSync(artifact.bytes());
      assert.match(
        strFromU8(packageParts['ppt/presentation.xml']),
        /<p:sldSz cx="7620000" cy="5080000"/,
      );
      assert.match(strFromU8(packageParts['ppt/slides/slide1.xml']), /sz="2400"/);
    } finally {
      artifact?.free();
      editor.free();
    }
  });
}
