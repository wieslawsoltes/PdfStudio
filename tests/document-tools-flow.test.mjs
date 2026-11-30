import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile, writeFile, mkdtemp, rm } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { tmpdir } from 'node:os';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { unzipSync, strFromU8 } from 'fflate';
import { DocumentToolsWorkspace, dispatchDocumentTools } from '../web/lib/document-tools.js';
import { PdfEditingWorkspace } from '../web/lib/pdf-editing.js';
import { newDocument, newPage } from '../web/lib/model.js';
import { documentToolsFixture } from './fixtures/document-tools-fixture.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
const directory = resolve(root, process.env.PDF_STUDIO_ENGINE_DIR || 'dist/engine');
let binary;
try {
  binary = await readFile(join(directory, 'pdf_studio_wasm_bg.wasm'));
} catch (error) {
  if (process.env.PDF_STUDIO_REQUIRE_WASM === '1') throw error;
  test(
    'document-tools native host/worker flow',
    { skip: 'Build the actual Wasm engine first.' },
    () => {},
  );
}

if (binary)
  test('browser fixture survives native host search, calculation, Office, attachment, compare and protection flows', async () => {
    const engineScript = pathToFileURL(join(directory, 'pdf_studio_wasm.js')).href;
    const engine = await import(engineScript);
    engine.initSync({ module: binary });
    const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-tools-flow-'));
    const previousSelf = globalThis.self,
      previousDocument = globalThis.document;
    const previousCreateURL = URL.createObjectURL,
      previousRevokeURL = URL.revokeObjectURL;
    const previousTimeout = globalThis.setTimeout;
    const downloads = [],
      urls = new Map(),
      replies = [];
    let sequence = 0;
    try {
      let workerSource = await readFile(
        new URL('../web/processing-worker.js', import.meta.url),
        'utf8',
      );
      workerSource = workerSource.replaceAll(
        "'./engine/pdf_studio_wasm.js'",
        JSON.stringify(engineScript),
      );
      for (const name of [
        'pdf-native-assembly',
        'certificate-worker',
        'font-worker',
        'pdf-session-cache',
        'pdf-cmap-checkpoint',
      ])
        workerSource = workerSource.replace(
          `'./lib/${name}.js'`,
          JSON.stringify(new URL(`../web/lib/${name}.js`, import.meta.url).href),
        );
      const workerPath = join(temporary, 'processing-worker.mjs');
      await writeFile(workerPath, workerSource);
      globalThis.self = { postMessage: (message) => replies.push(message) };
      await import(pathToFileURL(workerPath));
      const processor = {
        async request(operation, data) {
          const id = ++sequence;
          await globalThis.self.onmessage({ data: { id, operation, ...data } });
          const reply = replies.at(-1);
          assert.equal(reply.id, id);
          if (reply.error) throw new Error(`${operation}: ${reply.error}`);
          return reply.result;
        },
      };
      URL.createObjectURL = (blob) => {
        const id = `blob:tools-test-${urls.size}`;
        urls.set(id, blob);
        return id;
      };
      URL.revokeObjectURL = (url) => urls.delete(url);
      globalThis.setTimeout = (callback, delay, ...args) => {
        const timer = previousTimeout(callback, delay, ...args);
        if (delay === 60000) timer.unref();
        return timer;
      };
      globalThis.document = {
        body: { append() {} },
        createElement(tag) {
          assert.equal(tag, 'a');
          return {
            click() {
              downloads.push({ name: this.download, blob: urls.get(this.href) });
            },
            remove() {},
          };
        },
      };
      const original = await documentToolsFixture();
      const assets = new Map([['source-0', new Blob([original])]]);
      const document = newDocument();
      document.title = 'Document-tools';
      document.pages = [0, 1].map((pdfPage) =>
        newPage('raster', `Page ${pdfPage + 1}`, 420, 600, { pdfSourceId: 'source-0', pdfPage }),
      );
      const studio = {
        document,
        selectedId: document.pages[0].id,
        processor,
        assets: {
          async get(id) {
            assert.ok(assets.has(id));
            return assets.get(id);
          },
        },
        get page() {
          return this.document.pages.find((page) => page.id === this.selectedId);
        },
        publish() {},
        async run(_label, fn) {
          assert.ok(!this.busy);
          this.busy = true;
          try {
            return await fn();
          } finally {
            this.busy = false;
          }
        },
        async createPdf() {
          return { blob: assets.get(this.page.pdfSourceId), name: 'Document-tools.pdf' };
        },
      };
      studio.pdfEditing = new PdfEditingWorkspace(studio);
      studio.pdfEditing.font = new Uint8Array(
        await readFile(
          new URL('../crates/pdf-studio-document/assets/DejaVuSans.ttf', import.meta.url),
        ),
      );
      // Keep the real host draft/command/inspection logic. Replace only browser
      // raster-cache rebuilding with an immutable source revision in memory.
      studio.pdfEditing.apply = async (commands, _label, extra = {}) => {
        const result = await processor.request('pdf-edit', {
          bytes: new Uint8Array(await assets.get(studio.page.pdfSourceId).arrayBuffer()),
          font: studio.pdfEditing.font,
          page: studio.page.pdfPage,
          commands,
          ...extra,
        });
        const sourceId = `source-${assets.size}`;
        assets.set(sourceId, new Blob([result.bytes]));
        studio.document = {
          ...studio.document,
          pages: studio.document.pages.map((page) => ({ ...page, pdfSourceId: sourceId })),
        };
        await studio.pdfEditing.refresh();
        return result;
      };
      studio.documentTools = new DocumentToolsWorkspace(studio);
      const tools = studio.documentTools;
      const dispatch = (type, values = {}) => dispatchDocumentTools(studio, { type, ...values });
      await studio.pdfEditing.refresh();
      await tools.refresh();
      await dispatch('doc-layer', {
        command: { type: 'create', name: 'Review overlay', visible: true },
      });
      await dispatch('doc-accessibility', {
        command: { type: 'auto_tag', pages: [0], language: 'en' },
      });
      tools.option('searchText', 'Original');
      await dispatch('doc-search');
      assert.equal(tools.search.matches.length, 1);
      tools.option('searchReplacement', 'Updated');
      await dispatch('doc-search-replace', { index: 0 });
      assert.equal(tools.search.matches.length, 0);
      await studio.pdfEditing.action('pdf-select-field', { name: 'total' });
      assert.equal(tools.draft.formField, 'total');
      tools.option('formCalculationKind', 'expression');
      tools.option('formExpression', '[price] * [quantity]');
      await dispatch('doc-form-calculation');
      assert.equal(
        studio.pdfEditing.info.fields.find((field) => field.name === 'total').value.value,
        '36.00',
      );
      await dispatch('doc-office-preview');
      assert.ok(tools.officePreview.tables.length > 0);
      const table = tools.officePreview.tables[0];
      await dispatch('doc-office-table-toggle', { page: table.page, id: table.id });
      for (const format of ['docx', 'xlsx', 'pptx']) {
        tools.option('officeFormat', format);
        await dispatch('doc-office-export');
        assert.equal(tools.officeReport.format, format);
        const output = downloads.at(-1);
        assert.equal(output.name, `Document-tools.${format}`);
        const parts = unzipSync(new Uint8Array(await output.blob.arrayBuffer()));
        const allXML = Object.entries(parts)
          .filter(([name]) => name.endsWith('.xml'))
          .map(([, bytes]) => strFromU8(bytes))
          .join('\n');
        assert.match(allXML, /Service/);
        if (format === 'docx') {
          assert.match(allXML, /Updated/);
          assert.match(allXML, /<w:tbl>/);
        }
        if (format === 'pptx') assert.match(allXML, /<a:tbl>/);
      }
      await tools.attachFile(
        new File(['Retained attachment evidence'], 'evidence.txt', { type: 'text/plain' }),
      );
      const attachment = tools.data.production.attachments[0];
      assert.ok(attachment);
      await dispatch('doc-attachment-download', { id: attachment.id });
      assert.equal(await downloads.at(-1).blob.text(), 'Retained attachment evidence');
      await tools.compareFile(
        new File([original], 'Document-tools.pdf', { type: 'application/pdf' }),
      );
      assert.ok(tools.comparison.changes.length > 0);
      tools.secret('open', 'reader-test-secret');
      tools.secret('owner', 'owner-test-secret');
      await dispatch('doc-protect');
      assert.equal(downloads.at(-1).name, 'Document-tools-protected.pdf');
      const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
      const task = pdfjs.getDocument({
        data: new Uint8Array(await downloads.at(-1).blob.arrayBuffer()),
        password: 'reader-test-secret',
        isEvalSupported: false,
        standardFontDataUrl: `${join(root, 'node_modules/pdfjs-dist/standard_fonts')}/`,
      });
      try {
        const reopened = await task.promise;
        assert.equal(reopened.numPages, 2);
        assert.match(
          (await (await reopened.getPage(1)).getTextContent()).items
            .map((item) => item.str || '')
            .join(' '),
          /Updated/,
        );
      } finally {
        await task.destroy();
      }
      assert.equal(tools.secretEpoch, 1);
    } finally {
      globalThis.self = previousSelf;
      globalThis.document = previousDocument;
      globalThis.setTimeout = previousTimeout;
      URL.createObjectURL = previousCreateURL;
      URL.revokeObjectURL = previousRevokeURL;
      await rm(temporary, { recursive: true, force: true });
    }
  });
