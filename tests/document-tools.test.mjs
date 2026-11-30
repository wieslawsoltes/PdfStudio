import test from 'node:test';
import assert from 'node:assert/strict';
import {
  DocumentToolsWorkspace,
  dispatchDocumentTools,
  pageRange,
} from '../web/lib/document-tools.js';
import { PdfEditingWorkspace } from '../web/lib/pdf-editing.js';
import { newDocument, newPage } from '../web/lib/model.js';

function fixture() {
  const document = newDocument();
  document.pages = [0, 1].map((pdfPage) =>
    newPage('raster', `Page ${pdfPage + 1}`, 200, 300, { pdfSourceId: 'pdf-v1', pdfPage }),
  );
  const data = {
    document: { pages: [{}, {}], has_signatures: false },
    production: { page_boxes: [{}, {}] },
    stories: [],
  };
  const requests = [];
  const studio = {
    document,
    selectedId: document.pages[0].id,
    assets: {
      async get() {
        return new Blob(['source PDF bytes']);
      },
    },
    get page() {
      return this.document.pages.find((page) => page.id === this.selectedId);
    },
    processor: {
      async request(operation, value) {
        requests.push({ operation, value });
        return structuredClone(data);
      },
    },
    pdfEditing: {
      registeredFonts: new Map(),
      async fontBytes() {
        return new Uint8Array([1]);
      },
    },
    publish() {},
  };
  studio.pdfEditing.studio = studio;
  studio.pdfEditing.request = PdfEditingWorkspace.prototype.request;
  const tools = new DocumentToolsWorkspace(studio);
  return { studio, tools, data, requests };
}
function deferred() {
  let resolve;
  const promise = new Promise((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

test('document page ranges validate all bounds and deduplicate source pages', () => {
  assert.deepEqual(pageRange('3, 1-3, 5', 5), [0, 1, 2, 4]);
  assert.deepEqual(pageRange('all', 3), [0, 1, 2]);
  assert.deepEqual(pageRange('', 3, 2), [2]);
  for (const input of ['0', '4', '3-1', '1,', '1e2', '-1', '1.5', '1-9007199254740992'])
    assert.throws(() => pageRange(input, 3));
});

test('passwords and pending file contents never enter a tool snapshot', () => {
  const { tools } = fixture();
  for (const key of ['open', 'owner', 'unlock', 'identity'])
    tools.secret(key, `private-${key}-value`);
  tools.pendingIdentity = new File(['private-key-bytes'], 'identity.p12');
  tools.queueLocked(new File(['confidential PDF bytes'], 'locked.pdf'));
  const snapshot = JSON.stringify(tools.snapshot());
  for (const forbidden of [
    'private-open-value',
    'private-owner-value',
    'private-unlock-value',
    'private-identity-value',
    'private-key-bytes',
    'confidential PDF bytes',
  ])
    assert.ok(!snapshot.includes(forbidden));
  assert.deepEqual(tools.snapshot().pendingIdentity, { name: 'identity.p12', size: 17 });
  assert.throws(() => tools.option('password', 'secret'));
  assert.throws(() => tools.option('privateKey', 'secret'));
  tools.option('tagAlt:12:0', 'Public image description');
  assert.equal(tools.snapshot().draft['tagAlt:12:0'], 'Public image description');
  tools.clearSecrets();
  assert.equal(tools.snapshot().secretEpoch, 1);
});

test('a delayed document inspection cannot attach to a changed page or project', async () => {
  for (const change of ['page', 'document']) {
    const { tools, studio, data } = fixture();
    const wait = deferred();
    studio.processor.request = () => wait.promise;
    const inspection = tools.refresh();
    await new Promise((done) => setImmediate(done));
    if (change === 'page') studio.selectedId = studio.document.pages[1].id;
    else studio.document = { ...studio.document };
    wait.resolve(data);
    await assert.rejects(inspection, /selected PDF changed/);
    assert.equal(tools.snapshot().loaded, false);
    assert.equal(tools.data, null);
  }
});

test('failed document inspections publish a new epoch even when their error repeats', async () => {
  const { tools, studio } = fixture();
  const { inspectionEpoch: initialEpoch, ...before } = tools.snapshot();
  assert.equal(initialEpoch, 0);
  let attempts = 0;
  studio.processor.request = async (operation) => {
    assert.equal(operation, 'pdf-tools');
    attempts++;
    throw new Error('Malformed PDF structure');
  };
  for (let expected = 1; expected <= 2; expected++) {
    await assert.rejects(tools.refresh(), /Malformed PDF structure/);
    const { inspectionEpoch, ...after } = tools.snapshot();
    assert.equal(inspectionEpoch, expected);
    assert.deepEqual(after, before);
  }
  assert.equal(attempts, 2);
});

test('password-field authoring accepts only the public boolean flag and never a secret draft value', () => {
  const { tools } = fixture();
  tools.option('formPassword', true);
  assert.equal(tools.snapshot().draft.formPassword, true);
  tools.option('formPassword', false);
  assert.equal(tools.snapshot().draft.formPassword, false);
  for (const value of ['typed-secret', 'true', 1])
    assert.throws(() => tools.option('formPassword', value), /cannot be stored/);
  for (const key of ['password', 'formPasswordValue', 'formSecret', 'privateKey'])
    assert.throws(() => tools.option(key, 'typed-secret'), /cannot be stored/);
  assert.ok(!JSON.stringify(tools.snapshot()).includes('typed-secret'));
});

test('renaming a hierarchical field edits its partial name and retains the full renamed selection', async () => {
  for (const [name, partial, newName, renamed] of [
    ['client.contact.name', 'name', 'surname', 'client.contact.surname'],
    ['Name', 'Name', 'Surname', 'Surname'],
  ]) {
    const { tools, studio, data } = fixture();
    const original = {
      field: { name, field_type: 'Tx', value: { kind: 'text', value: 'Ada' }, options: [] },
    };
    const other = {
      field: {
        name: 'other',
        field_type: 'Tx',
        value: { kind: 'text', value: 'Unrelated' },
        options: [],
      },
    };
    data.forms = { fields: [other, original], calculations: [] };
    studio.pdfEditing.draft = { fieldName: name, fieldValue: 'Ada' };
    await tools.refresh();
    assert.equal(tools.draft.formField, name);
    assert.equal(tools.draft.formRename, partial);
    studio.pdfEditing.apply = async (commands) => {
      assert.deepEqual(commands, [
        { type: 'form_workflow', command: { type: 'rename_field', name, new_name: newName } },
      ]);
      data.forms.fields = [other, { ...original, field: { ...original.field, name: renamed } }];
      // The general inspector cannot find the old qualified name and may pick
      // another field; the rename workflow must restore the renamed selection.
      studio.pdfEditing.draft = { fieldName: 'other', fieldValue: 'Unrelated' };
      return { outcomes: [] };
    };
    await tools.formCommand({ type: 'rename_field', name, new_name: newName }, 'Rename field');
    assert.equal(studio.pdfEditing.draft.fieldName, renamed);
    assert.equal(studio.pdfEditing.draft.fieldValue, 'Ada');
    assert.equal(tools.draft.formField, renamed);
    assert.equal(tools.draft.formRename, newName);
  }
});

test('source revision changes invalidate reports and reviewed table identities', async () => {
  const { tools, studio } = fixture();
  await tools.refresh();
  tools.preflight = { findings: [] };
  tools.search = { matches: [] };
  tools.comparison = { changes: [] };
  tools.analysis = { page: 0 };
  tools.officePreview = { tables: [] };
  tools.officeReport = { pages: 2 };
  tools.draft.officeTables = '[{"page":0,"id":"old-table"}]';
  studio.document = {
    ...studio.document,
    pages: studio.document.pages.map((page) => ({ ...page, pdfSourceId: 'pdf-v2' })),
  };
  assert.equal(tools.snapshot().preflight, null);
  await tools.refresh();
  for (const key of [
    'preflight',
    'search',
    'comparison',
    'analysis',
    'officePreview',
    'officeReport',
  ])
    assert.equal(tools[key], null);
  assert.equal(tools.draft.officeTables, '[]');
});

test('page-local analysis disappears on navigation while document-wide reports remain', async () => {
  const { tools, studio } = fixture();
  await tools.refresh();
  tools.analysis = { page: 0, paragraphs: [] };
  tools.preflight = { findings: [] };
  studio.selectedId = studio.document.pages[1].id;
  assert.equal(tools.snapshot().loaded, true);
  assert.equal(tools.snapshot().analysis, null);
  assert.deepEqual(tools.snapshot().preflight, { findings: [] });
});

test('Office table acceptance is explicit and reset when source page selection changes', async () => {
  const { tools } = fixture();
  await tools.refresh();
  tools.officePreview = { tables: [{ page: 0, id: 'table:a' }] };
  assert.deepEqual(tools.officeOptions().reviewed_tables, []);
  assert.throws(() => tools.toggleOfficeTable(0, 'not-observed'), /Analyze/);
  tools.toggleOfficeTable(0, 'table:a');
  assert.deepEqual(tools.officeOptions().reviewed_tables, [{ page: 0, id: 'table:a' }]);
  tools.toggleOfficeTable(0, 'table:a');
  assert.deepEqual(tools.officeOptions().reviewed_tables, []);
  tools.toggleOfficeTable(0, 'table:a');
  tools.option('officePages', '2');
  assert.equal(tools.officePreview, null);
  assert.deepEqual(tools.officeOptions().reviewed_tables, []);
  assert.deepEqual(tools.officeOptions().pages, [1]);
});

test('failed protection export clears transient passwords and signals native password controls', async () => {
  const { tools, studio } = fixture();
  tools.secret('open', 'open-secret');
  tools.secret('owner', 'owner-secret');
  studio.createPdf = async () => {
    throw new Error('Cannot build source');
  };
  await assert.rejects(tools.exportProtected(), /Cannot build source/);
  assert.equal(tools.secretEpoch, 1);
  studio.createPdf = async () => ({ blob: new Blob(['PDF']), name: 'test.pdf' });
  studio.processor.request = async (operation, data) => {
    assert.equal(operation, 'pdf-protect');
    assert.equal(data.userPassword, '');
    assert.equal(data.ownerPassword, '');
    throw new Error('No passwords');
  };
  await assert.rejects(tools.exportProtected(), /No passwords/);
});

test('protected export binds permission settings and passwords before asynchronous PDF assembly', async () => {
  const { tools, studio } = fixture();
  const wait = deferred();
  tools.secret('open', 'reviewed-open');
  tools.secret('owner', 'reviewed-owner');
  studio.createPdf = () => wait.promise;
  studio.processor.request = async (operation, data) => {
    assert.equal(operation, 'pdf-protect');
    assert.equal(data.userPassword, 'reviewed-open');
    assert.equal(data.ownerPassword, 'reviewed-owner');
    assert.equal(data.protection.print, true);
    assert.equal(data.protection.copy, true);
    throw new Error('Captured reviewed export');
  };
  const pending = tools.exportProtected();
  tools.option('print', false);
  tools.option('copy', false);
  tools.secret('open', 'later-open');
  tools.secret('owner', 'later-owner');
  wait.resolve({ blob: new Blob(['assembled PDF']), name: 'reviewed.pdf' });
  await assert.rejects(pending, /Captured reviewed export/);
  assert.equal(tools.secretEpoch, 1);
  assert.ok(!JSON.stringify(tools.snapshot()).includes('reviewed-open'));
});

test('attachment actions reject stale inspection IDs before reading or editing another PDF', async () => {
  for (const change of ['source', 'project']) {
    const { tools, studio, data, requests } = fixture();
    const id = '12:0';
    data.production.attachments = [{ id, name: 'original.txt' }];
    await tools.refresh();
    requests.length = 0;
    studio.documentTools = tools;
    studio.run = (_label, action) => action();
    studio.pdfEditing.apply = () => assert.fail('A stale attachment must not edit another PDF');
    if (change === 'source') studio.page.pdfSourceId = 'uninspected-pdf';
    else studio.document = { ...studio.document, id: 'another-project' };
    for (const command of [
      { type: 'doc-attachment-download', id },
      { type: 'doc-attachment-remove', id },
      { type: 'doc-attachment-rename', id, name: 'changed.txt' },
    ])
      await assert.rejects(
        dispatchDocumentTools(studio, command, {}),
        /Inspect the current PDF again/,
      );
    assert.equal(requests.length, 0);
    assert.equal(data.production.attachments[0].name, 'original.txt');
  }
});

test('successful attachment rename or removal closes obsolete selections while failed edits retain them', async () => {
  for (const type of ['doc-attachment-rename', 'doc-attachment-remove']) {
    const { tools, studio, data } = fixture();
    const id = 'direct:original-spec';
    data.production.attachments = [{ id, name: 'original.txt', description: 'Retain description' }];
    await tools.refresh();
    studio.documentTools = tools;
    studio.run = (_label, action) => action();
    tools.draft.attachmentId = id;
    tools.draft.attachmentName = 'renamed.txt';
    const action = { type, id, name: 'renamed.txt' };
    studio.pdfEditing.apply = async () => {
      throw new Error('Rejected attachment transaction');
    };
    await assert.rejects(
      dispatchDocumentTools(studio, action, {}),
      /Rejected attachment transaction/,
    );
    assert.equal(tools.draft.attachmentId, id);
    assert.equal(tools.draft.attachmentName, 'renamed.txt');
    studio.pdfEditing.apply = async (commands) => {
      assert.deepEqual(commands, [
        {
          type: 'production',
          command:
            type === 'doc-attachment-rename'
              ? { type: 'rename_attachment', id, name: 'renamed.txt', description: null }
              : { type: 'remove_attachment', id },
        },
      ]);
      data.production.attachments =
        type === 'doc-attachment-rename'
          ? [{ id: '14:0', name: 'renamed.txt', description: 'Retain description' }]
          : [];
      return { outcomes: [] };
    };
    await dispatchDocumentTools(studio, action, {});
    assert.equal(tools.draft.attachmentId, '');
    assert.equal(tools.draft.attachmentName, '');
    assert.equal(tools.snapshot().loaded, true);
  }
});

test('unlock failure retains the pending file but clears its password for the next attempt', async () => {
  const { tools, studio } = fixture();
  tools.queueLocked(new File(['encrypted'], 'locked.pdf'));
  tools.secret('unlock', 'wrong-password');
  let calls = 0;
  studio.processor.request = async (operation, data) => {
    assert.equal(operation, 'pdf-unlock');
    assert.equal(data.options.password, calls++ === 0 ? 'wrong-password' : '');
    throw new Error('Invalid password');
  };
  await assert.rejects(tools.unlock(), /Invalid password/);
  assert.equal(tools.pendingUnlock.length, 1);
  assert.equal(tools.secretEpoch, 1);
  await assert.rejects(tools.unlock(), /Invalid password/);
});

test('unlock refuses to import into a project selected while decryption was running', async () => {
  const { tools, studio } = fixture();
  tools.queueLocked(new File(['encrypted'], 'locked.pdf'));
  const wait = deferred();
  studio.processor.request = () => wait.promise;
  studio.importFiles = () => assert.fail('An obsolete decrypted copy must not import');
  const pending = tools.unlock();
  await new Promise((done) => setImmediate(done));
  studio.document = newDocument();
  wait.resolve({ bytes: new Uint8Array([1]) });
  await assert.rejects(pending, /target project changed/);
  assert.equal(tools.pendingUnlock.length, 1);
  assert.equal(tools.secretEpoch, 1);
});
