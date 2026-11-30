import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { resolve, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { PDFDocument, StandardFonts, PDFName, PDFString } from 'pdf-lib';
import { unzipSync, strFromU8 } from 'fflate';
import { createCanvas, DOMMatrix, Path2D, ImageData } from '@napi-rs/canvas';
Object.assign(globalThis, { DOMMatrix, Path2D, ImageData });

const root = fileURLToPath(new URL('..', import.meta.url));
const engineDirectory = resolve(root, process.env.PDF_STUDIO_ENGINE_DIR || 'dist/engine');
let binary;
try {
  binary = await readFile(join(engineDirectory, 'pdf_studio_wasm_bg.wasm'));
} catch (error) {
  if (process.env.PDF_STUDIO_REQUIRE_WASM === '1') throw error;
  test(
    'compiled document tools integration',
    { skip: 'Build the actual Wasm engine first.' },
    () => {},
  );
}
if (binary) {
  const engine = await import(pathToFileURL(join(engineDirectory, 'pdf_studio_wasm.js')));
  engine.initSync({ module: binary });
  const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
  const font = new Uint8Array(
    await readFile(join(root, 'crates/pdf-studio-document/assets/DejaVuSans.ttf')),
  );
  const apply = (editor, commands) => JSON.parse(editor.apply(JSON.stringify(commands)));
  const tools = (editor) => JSON.parse(editor.documentTools());
  const workflow = (editor, command) => apply(editor, [{ type: 'form_workflow', command }]);
  async function fixture({ forms = false } = {}) {
    const pdf = await PDFDocument.create();
    const face = await pdf.embedFont(StandardFonts.Helvetica);
    const page = pdf.addPage([420, 600]);
    page.drawText('Native document tools', { x: 30, y: 550, size: 18, font: face });
    for (const [text, x, y] of [
      ['Item', 30, 490],
      ['Amount', 230, 490],
      ['Service', 30, 465],
      ['120', 230, 465],
    ])
      page.drawText(text, { x, y, size: 12, font: face });
    pdf.addPage([420, 600]).drawText('Second page', { x: 30, y: 550, size: 18, font: face });
    if (forms)
      for (const [name, value, y] of [
        ['price', '12', 380],
        ['quantity', '3', 330],
        ['total', '0', 280],
      ]) {
        const field = pdf.getForm().createTextField(name);
        field.setText(value);
        field.addToPage(page, { x: 30, y, width: 180, height: 25 });
      }
    pdf.catalog.set(PDFName.of('CustomPreserved'), PDFString.of('Retained private catalog data'));
    return new Uint8Array(await pdf.save());
  }
  async function independent(bytes, fn, password) {
    const loading = pdfjs.getDocument({
      data: bytes.slice(),
      password,
      isEvalSupported: false,
      useSystemFonts: false,
      standardFontDataUrl: join(root, 'node_modules/pdfjs-dist/standard_fonts/'),
    });
    try {
      return await fn(await loading.promise);
    } finally {
      await loading.destroy();
    }
  }
  async function pixels(bytes) {
    return independent(bytes, async (pdf) => {
      const page = await pdf.getPage(1),
        viewport = page.getViewport({ scale: 1 }),
        canvas = createCanvas(viewport.width, viewport.height);
      await page.render({ canvasContext: canvas.getContext('2d'), viewport }).promise;
      return new Uint8Array(
        canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data,
      );
    });
  }

  test('actual Wasm AES256 output reopens independently and leaves the editable source byte-exact', async () => {
    const original = await fixture();
    const editor = new engine.PdfEditorSession(original, '{}');
    try {
      const encrypted = editor.saveProtected(
        JSON.stringify({ copy: false, modify: false }),
        'reader-password',
        'owner-password',
      );
      assert.deepEqual(editor.save(), original);
      await independent(
        encrypted,
        async (pdf) => {
          assert.equal(pdf.numPages, 2);
          const text = (await (await pdf.getPage(1)).getTextContent()).items
            .map((item) => item.str || '')
            .join(' ');
          assert.match(text, /Native document tools/);
          const permissions = await pdf.getPermissions();
          assert.ok(!permissions.has(pdfjs.PermissionFlag.COPY));
        },
        'reader-password',
      );
      await assert.rejects(
        independent(encrypted, () => {}, 'wrong-password'),
        /password/i,
      );
      const unlocked = new engine.PdfEditorSession(
        encrypted,
        JSON.stringify({ password: 'reader-password', allow_decrypted_output: true }),
      );
      try {
        await independent(unlocked.saveDecrypted(), async (pdf) => assert.equal(pdf.numPages, 2));
      } finally {
        unlocked.free();
      }
    } finally {
      editor.free();
    }
  });

  test('actual Wasm attachments roundtrip through independent PDF.js extraction and deletion', async () => {
    const editor = new engine.PdfEditorSession(await fixture(), '{}');
    try {
      const content = new TextEncoder().encode('Evidence \u0000 bytes and résumé');
      editor.addAttachment(
        JSON.stringify({
          name: 'résumé.txt',
          description: 'Supporting evidence',
          mime_type: 'text/plain',
          relationship: 'Data',
        }),
        content,
      );
      const item = tools(editor).production.attachments[0];
      assert.deepEqual(editor.attachment(item.id), content);
      await independent(editor.save(), async (pdf) => {
        const files = await pdf.getAttachments();
        assert.equal(files.size, 1);
        assert.deepEqual(await pdf.getAttachmentContent(files.keys().next().value), content);
      });
      apply(editor, [{ type: 'production', command: { type: 'remove_attachment', id: item.id } }]);
      await independent(editor.save(), async (pdf) =>
        assert.equal(await pdf.getAttachments(), null),
      );
    } finally {
      editor.free();
    }
  });

  test('native layer visibility matches an independent renderer while preserving original text and private catalog', async () => {
    const editor = new engine.PdfEditorSession(await fixture(), '{}');
    try {
      apply(editor, [
        { type: 'layers', command: { type: 'create', name: 'Drawing', visible: true } },
      ]);
      const layer = tools(editor).layers.layers[0];
      apply(editor, [
        { type: 'layers', command: { type: 'assign_pages', pages: [0], id: layer.id } },
      ]);
      const shown = await pixels(editor.save());
      apply(editor, [
        { type: 'layers', command: { type: 'set_visibility', id: layer.id, visible: false } },
      ]);
      const hidden = await pixels(editor.save());
      assert.notDeepEqual(hidden, shown);
      assert.ok(
        hidden.every((value) => value === 255),
        'Hidden layer should leave this fixture page white',
      );
      assert.ok(JSON.parse(editor.objects(0)).every((object) => !object.visible));
      apply(editor, [
        { type: 'layers', command: { type: 'set_visibility', id: layer.id, visible: true } },
      ]);
      assert.deepEqual(await pixels(editor.save()), shown);
      const independentPdf = await PDFDocument.load(editor.save());
      assert.equal(
        independentPdf.catalog.get(PDFName.of('CustomPreserved')).decodeText(),
        'Retained private catalog data',
      );
    } finally {
      editor.free();
    }
  });

  test('native tagged structure has independently readable page content associations', async () => {
    const editor = new engine.PdfEditorSession(await fixture(), '{}');
    try {
      apply(editor, [
        { type: 'accessibility', command: { type: 'auto_tag', pages: [], language: 'en-US' } },
      ]);
      const report = tools(editor).accessibility;
      assert.equal(report.tagged, true);
      assert.ok(report.nodes.length > 0);
      assert.ok(report.issues.every((issue) => issue.severity !== 'error'));
      await independent(editor.save(), async (pdf) => {
        const tree = await (await pdf.getPage(1)).getStructTree();
        assert.ok(tree);
        assert.match(JSON.stringify(tree), /content/);
      });
    } finally {
      editor.free();
    }
  });

  test('declarative calculations update across native transactions and survive save, reopen and field rename', async () => {
    const editor = new engine.PdfEditorSession(await fixture({ forms: true }), '{}');
    editor.setFont(font);
    try {
      workflow(editor, {
        type: 'set_calculation',
        calculation: {
          field: 'total',
          expression: {
            op: 'multiply',
            left: { op: 'field', name: 'price' },
            right: { op: 'field', name: 'quantity' },
          },
          precision: 2,
          empty_as_zero: true,
        },
      });
      assert.equal(
        tools(editor).forms.fields.find((item) => item.field.name === 'total').field.value.value,
        '36.00',
      );
      apply(editor, [
        { type: 'set_field_value', name: 'price', value: { kind: 'text', value: '15' } },
      ]);
      assert.equal(
        tools(editor).forms.fields.find((item) => item.field.name === 'total').field.value.value,
        '45.00',
      );
      const before = editor.save();
      assert.throws(
        () =>
          workflow(editor, {
            type: 'set_calculation',
            calculation: { field: 'price', expression: { op: 'field', name: 'total' } },
          }),
        /cycle/i,
      );
      assert.deepEqual(editor.save(), before);
      workflow(editor, { type: 'rename_field', name: 'quantity', new_name: 'count' });
      const reopened = new engine.PdfEditorSession(editor.save(), '{}');
      reopened.setFont(font);
      try {
        apply(reopened, [
          { type: 'set_field_value', name: 'count', value: { kind: 'text', value: '4' } },
        ]);
        assert.equal(
          tools(reopened).forms.fields.find((item) => item.field.name === 'total').field.value
            .value,
          '60.00',
        );
        await independent(reopened.save(), async (pdf) => {
          const fields = await pdf.getFieldObjects();
          assert.equal(fields.get('total').find((field) => field.type === 'text').value, '60.00');
          assert.ok(fields.has('count'));
        });
      } finally {
        reopened.free();
      }
    } finally {
      editor.free();
    }
  });

  test('radio groups and empty signature widgets are native independently readable AcroForm fields', async () => {
    const editor = new engine.PdfEditorSession(await fixture(), '{}');
    try {
      workflow(editor, {
        type: 'add_radio_group',
        page: 0,
        name: 'choice',
        options: [
          { value: 'A', rect: [20, 100, 40, 120] },
          { value: 'B', rect: [20, 70, 40, 90] },
        ],
        selected: 'A',
      });
      workflow(editor, {
        type: 'add_signature_field',
        page: 0,
        name: 'approval',
        rect: [100, 30, 300, 90],
        tooltip: 'Approver signature',
      });
      apply(editor, [
        { type: 'set_field_value', name: 'choice', value: { kind: 'name', value: 'B' } },
      ]);
      await independent(editor.save(), async (pdf) => {
        const fields = await pdf.getFieldObjects();
        assert.ok(fields.has('approval'));
        assert.ok(fields.has('choice'));
        assert.ok(fields.get('choice').some((field) => field.value === 'B'));
      });
    } finally {
      editor.free();
    }
  });

  test('compiled FDF/XFDF transfers native values and reset restores defaults atomically', async () => {
    const editor = new engine.PdfEditorSession(await fixture({ forms: true }), '{}');
    editor.setFont(font);
    try {
      workflow(editor, {
        type: 'patch_field',
        name: 'price',
        patch: { default_value: { kind: 'text', value: '7' } },
      });
      for (const format of ['fdf', 'xfdf']) {
        apply(editor, [
          { type: 'set_field_value', name: 'price', value: { kind: 'text', value: '25' } },
        ]);
        const data = editor.exportFormData(JSON.stringify(format), JSON.stringify(['price']));
        assert.ok(data.length > 20);
        apply(editor, [
          { type: 'set_field_value', name: 'price', value: { kind: 'text', value: '1' } },
        ]);
        editor.importFormData(JSON.stringify(format), data, false);
        assert.equal(
          tools(editor).forms.fields.find((item) => item.field.name === 'price').field.value.value,
          '25',
        );
      }
      workflow(editor, { type: 'reset_values', fields: ['price'] });
      assert.equal(
        tools(editor).forms.fields.find((item) => item.field.name === 'price').field.value.value,
        '7',
      );
      workflow(editor, { type: 'clear_field_values', name: 'price' });
      workflow(editor, { type: 'patch_field', name: 'price', patch: { password: true } });
      const info = tools(editor).forms.fields.find((item) => item.field.name === 'price');
      assert.equal(info.password, true);
      assert.throws(
        () =>
          apply(editor, [
            {
              type: 'set_field_value',
              name: 'price',
              value: { kind: 'text', value: 'do-not-save-secret' },
            },
          ]),
        /password/i,
      );
      assert.ok(!new TextDecoder().decode(editor.save()).includes('do-not-save-secret'));
    } finally {
      editor.free();
    }
  });

  test('Office conversion requires selected table identities and emits real OOXML packages from edited PDF text', async () => {
    const editor = new engine.PdfEditorSession(await fixture(), '{}');
    try {
      const preview = JSON.parse(editor.analyzeOffice('{}'));
      assert.ok(preview.tables.length > 0);
      assert.throws(() => editor.exportOffice(JSON.stringify({ format: 'xlsx' })), /table/i);
      const reviewed = preview.tables.map(({ page, id }) => ({ page, id }));
      for (const format of ['docx', 'xlsx', 'pptx']) {
        const artifact = editor.exportOffice(JSON.stringify({ format, reviewed_tables: reviewed }));
        try {
          const entries = unzipSync(artifact.bytes());
          assert.ok(entries['[Content_Types].xml']);
          const text = Object.entries(entries)
            .filter(([name]) => name.endsWith('.xml'))
            .map(([, bytes]) => strFromU8(bytes))
            .join('\n');
          assert.match(text, /Service/);
          assert.equal(JSON.parse(artifact.report()).format, format);
        } finally {
          artifact.free();
        }
      }
      assert.throws(
        () =>
          editor.exportOffice(
            JSON.stringify({ format: 'docx', reviewed_tables: [{ page: 0, id: 'not-current' }] }),
          ),
        /no longer matches/i,
      );
    } finally {
      editor.free();
    }
  });
}
