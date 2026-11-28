import test from 'node:test';
import assert from 'node:assert/strict';
import { IDBFactory } from 'fake-indexeddb';
import {
  GoogleDriveProvider,
  DropboxProvider,
  OneDriveProvider,
  WorkspaceProvider,
  StorageManager,
  SystemFilesProvider,
} from '../web/lib/storage-providers/index.js';
import {
  HttpClient,
  secureUrl,
  readBlob,
  responseError,
} from '../web/lib/storage-providers/http.js';
const auth = {
  token: () => 'test-access-token',
  connected: () => true,
  disconnect() {},
  prepareGoogle: async () => {},
};
const response = (data, status = 200, headers = {}) =>
  new Response(data == null ? null : JSON.stringify(data), {
    status,
    headers: { 'Content-Type': 'application/json', ...headers },
  });
function transport(replies) {
  const calls = [];
  return {
    calls,
    fetchImpl: async (url, options) => {
      calls.push({ url, options });
      assert.ok(replies.length, `Unexpected request ${url}`);
      const next = replies.shift();
      return typeof next === 'function' ? next(url, options) : next;
    },
  };
}
const googleFile = {
  id: 'g1',
  name: 'résumé.pdf',
  mimeType: 'application/pdf',
  size: '3',
  modifiedTime: '2026-01-01T00:00:00Z',
  version: '4',
  parents: ['root'],
};
const graphFile = {
  id: 'm1',
  name: 'résumé.pdf',
  file: { mimeType: 'application/pdf' },
  size: 3,
  eTag: '"etag-4"',
  parentReference: { id: 'root' },
};

test('Drive listing escapes query literals, preserves paging and maps provider-neutral metadata', async () => {
  const mock = transport([response({ files: [googleFile], nextPageToken: 'next' })]),
    provider = new GoogleDriveProvider({ auth, ...mock });
  const result = await provider.list({ parentId: "folder'one", query: "O'Brien\\" });
  const url = new URL(mock.calls[0].url);
  assert.equal(url.origin, 'https://www.googleapis.com');
  assert.match(url.searchParams.get('q'), /folder\\'one/);
  assert.match(url.searchParams.get('q'), /O\\'Brien\\\\/);
  assert.equal(result.cursor, 'next');
  assert.equal(result.items[0].revision, '4');
  assert.equal(result.items[0].size, 3);
  assert.equal(mock.calls[0].options.headers.get('Authorization'), 'Bearer test-access-token');
});

test('Drive refuses a stale replacement before uploading and guards a current revision with its ETag when present', async () => {
  const stale = transport([response(googleFile)]),
    provider = new GoogleDriveProvider({ auth, ...stale });
  await assert.rejects(
    provider.write(new Blob(['pdf']), {
      name: 'résumé.pdf',
      existingId: 'g1',
      expectedRevision: '3',
    }),
    { kind: 'conflict' },
  );
  assert.equal(stale.calls.length, 1);
  const valid = transport([
      response(googleFile, 200, { ETag: '"v4"' }),
      response({ ...googleFile, version: '5' }),
    ]),
    current = new GoogleDriveProvider({ auth, ...valid });
  const saved = await current.write(new Blob(['pdf'], { type: 'application/pdf' }), {
    name: 'résumé.pdf',
    existingId: 'g1',
    expectedRevision: '4',
  });
  assert.equal(saved.revision, '5');
  assert.equal(valid.calls[1].options.method, 'PATCH');
  assert.equal(valid.calls[1].options.headers.get('If-Match'), '"v4"');
  assert.match(await valid.calls[1].options.body.text(), /résumé.pdf/);
});

test('Drive resumable upload uses acknowledged offsets and never upserts a same-name file silently', async () => {
  const total = 9 * 1024 * 1024,
    session = 'https://www.googleapis.com/upload/drive/v3/files?upload_id=test';
  const mock = transport([
      response({ files: [] }),
      new Response(null, { status: 200, headers: { Location: session } }),
      new Response(null, { status: 308, headers: { Range: 'bytes=0-8388607' } }),
      response(googleFile),
    ]),
    provider = new GoogleDriveProvider({ auth, ...mock }),
    values = [];
  await provider.write(new Blob([new Uint8Array(total)]), {
    name: 'new.pdf',
    onProgress: (value) => values.push(value.loaded),
  });
  assert.equal(mock.calls[2].options.headers.get('Content-Range'), `bytes 0-8388607/${total}`);
  assert.equal(
    mock.calls[3].options.headers.get('Content-Range'),
    `bytes 8388608-${total - 1}/${total}`,
  );
  assert.deepEqual(values, [8388608, total]);
  const duplicate = transport([response({ files: [googleFile] })]);
  await assert.rejects(
    new GoogleDriveProvider({ auth, ...duplicate }).write(new Blob(['x']), { name: 'résumé.pdf' }),
    { kind: 'conflict' },
  );
  assert.equal(duplicate.calls.length, 1);
});

test('Dropbox uploads use revision mode, ASCII-safe Unicode headers and correct session cursors', async () => {
  const file = {
    '.tag': 'file',
    id: 'id:file',
    name: 'Łódź.pdf',
    path_display: '/Łódź.pdf',
    rev: 'old',
    size: 1,
  };
  const direct = transport([response(file), response({ ...file, rev: 'new' })]),
    provider = new DropboxProvider({ auth, ...direct });
  await provider.write(new Blob(['a']), {
    name: file.name,
    existingId: file.id,
    expectedRevision: 'old',
  });
  const header = direct.calls[1].options.headers.get('Dropbox-API-Arg');
  assert.ok([...header].every((c) => c.charCodeAt(0) < 128));
  assert.deepEqual(JSON.parse(header).mode, { '.tag': 'update', update: 'old' });
  assert.equal(JSON.parse(header).path, '/Łódź.pdf');
  const total = 9 * 1024 * 1024,
    mock = transport([
      response({ session_id: 'session' }),
      new Response(null, { status: 200 }),
      response(file),
    ]),
    large = new DropboxProvider({ auth, ...mock });
  await large.write(new Blob([new Uint8Array(total)]), { name: file.name });
  assert.equal(JSON.parse(mock.calls[1].options.headers.get('Dropbox-API-Arg')).cursor.offset, 0);
  assert.equal(
    JSON.parse(mock.calls[2].options.headers.get('Dropbox-API-Arg')).cursor.offset,
    8 * 1024 * 1024,
  );
  assert.equal(mock.calls[2].options.body.size, 1024 * 1024);
});

test('OneDrive upload sends ETag only to Graph and never forwards account tokens to preauthenticated transfer URLs', async () => {
  const session = 'https://test.up.1drv.com/up/session',
    mock = transport([
      response(graphFile),
      response({ uploadUrl: session }),
      response({ ...graphFile, eTag: '"etag-5"' }, 201),
    ]),
    provider = new OneDriveProvider({ auth, ...mock });
  const result = await provider.write(new Blob(['pdf']), {
    name: graphFile.name,
    existingId: 'm1',
    expectedRevision: '"etag-4"',
  });
  assert.equal(result.revision, '"etag-5"');
  assert.equal(mock.calls[1].options.headers.get('If-Match'), '"etag-4"');
  assert.equal(mock.calls[2].options.headers.has('Authorization'), false);
  assert.equal(mock.calls[2].options.credentials, 'omit');
  assert.equal(mock.calls[2].options.headers.get('Content-Range'), 'bytes 0-2/3');
});

test('OneDrive chunks are 320 KiB multiples and commit with server-provided nextExpectedRanges', async () => {
  const chunk = 10 * 320 * 1024,
    mock = transport([
      response({ uploadUrl: 'https://tenant.sharepoint.com/upload/session' }),
      response({ nextExpectedRanges: [`${chunk}-`] }, 202),
      response(graphFile, 201),
    ]),
    provider = new OneDriveProvider({ auth, ...mock });
  await provider.write(new Blob([new Uint8Array(chunk + 17)]), { name: 'large.pdf' });
  assert.equal(mock.calls[1].options.body.size, chunk);
  assert.equal(mock.calls[2].options.body.size, 17);
  assert.equal(mock.calls[1].options.headers.has('Authorization'), false);
});

test('untrusted paging and upload URLs are rejected before credentials or file data are sent', async () => {
  const mock = transport([]),
    provider = new OneDriveProvider({ auth, ...mock });
  await assert.rejects(provider.list({ cursor: 'https://evil.test/v1.0/me/drive' }), {
    kind: 'invalid',
  });
  assert.equal(mock.calls.length, 0);
  for (const url of [
    'http://graph.microsoft.com/v1.0/me',
    'https://graph.microsoft.com.evil.test/me',
    'https://user:password@graph.microsoft.com/me',
  ])
    assert.throws(() => secureUrl(url, ['graph.microsoft.com']), { kind: 'invalid' });
  const upload = transport([
    response({ uploadUrl: 'https://tenant.sharepoint.com.evil.test/upload' }),
  ]);
  await assert.rejects(
    new OneDriveProvider({ auth, ...upload }).write(new Blob(['secret']), { name: 'file.pdf' }),
    { kind: 'invalid' },
  );
  assert.equal(upload.calls.length, 1);
  const http = new HttpClient({ fetchImpl: mock.fetchImpl });
  await assert.rejects(
    http.request('https://example.test', { auth: false, headers: { Authorization: 'Bearer no' } }),
    { kind: 'invalid' },
  );
});

test('download streaming enforces the transfer limit and HTTP conflicts stay typed', async () => {
  await assert.rejects(
    readBlob(new Response('data', { headers: { 'Content-Length': '100' } }), { maxBytes: 4 }),
    { kind: 'too_large' },
  );
  const http = new HttpClient({
    fetchImpl: async () => response({ error: { message: 'stale' } }, 412),
    token: () => 'token',
    hosts: ['graph.microsoft.com'],
  });
  await assert.rejects(http.request('https://graph.microsoft.com/v1.0/me'), {
    kind: 'conflict',
    status: 412,
  });
});

test('workspace writes are atomic under concurrent creates and stale-revision updates', async (t) => {
  const provider = new WorkspaceProvider({ indexedDBImpl: new IDBFactory() });
  await provider.connect();
  t.after(() => provider.disconnect());
  const results = await Promise.allSettled([
    provider.write(new Blob(['first']), { name: 'same.pdf' }),
    provider.write(new Blob(['second']), { name: 'same.pdf' }),
  ]);
  assert.equal(results.filter((r) => r.status === 'fulfilled').length, 1);
  assert.equal(results.find((r) => r.status === 'rejected').reason.kind, 'conflict');
  const first = results.find((r) => r.status === 'fulfilled').value,
    next = await provider.write(new Blob(['updated']), {
      name: first.name,
      existingId: first.id,
      expectedRevision: first.revision,
    });
  await assert.rejects(
    provider.write(new Blob(['stale']), {
      name: first.name,
      existingId: first.id,
      expectedRevision: first.revision,
    }),
    { kind: 'conflict' },
  );
  assert.equal(await (await provider.read(first.id)).text(), 'updated');
  assert.notEqual(next.revision, first.revision);
});

test('workspace folders reject cycles and delete descendants in one transaction', async (t) => {
  const provider = new WorkspaceProvider({ indexedDBImpl: new IDBFactory() });
  await provider.connect();
  t.after(() => provider.disconnect());
  const parent = await provider.createFolder('Parent'),
    child = await provider.createFolder('Child', { parentId: parent.id }),
    file = await provider.write(new Blob(['pdf']), { name: 'one.pdf', parentId: child.id });
  await assert.rejects(provider.move(parent.id, child.id), { kind: 'invalid' });
  await provider.rename(child.id, 'Renamed');
  assert.equal((await provider.metadata(file.id)).parentId, child.id);
  await provider.delete(parent.id);
  assert.equal((await provider.list()).items.length, 0);
  await assert.rejects(provider.read(file.id), { kind: 'not_found' });
});

test('StorageManager drives workspace navigation, read/write and public state without exposing credentials', async (t) => {
  const workspace = new WorkspaceProvider({ indexedDBImpl: new IDBFactory() }),
    manager = new StorageManager({ providers: [workspace], auth });
  await manager.initialize();
  t.after(() => workspace.disconnect());
  const folder = await manager.createFolder('Invoices');
  await manager.openFolder(folder.id);
  const file = await manager.write(new Blob(['pdf'], { type: 'application/pdf' }), {
    name: 'Invoice.pdf',
  });
  manager.select(file.id);
  const opened = await manager.readSelected();
  assert.equal(await opened.blob.text(), 'pdf');
  assert.equal(opened.item.revision, file.revision);
  assert.equal(manager.snapshot().breadcrumbs.length, 2);
  assert.equal(manager.snapshot().busy, false);
  assert.ok(!JSON.stringify(manager.snapshot()).includes('test-access-token'));
  await manager.up();
  assert.equal(manager.snapshot().items[0].name, 'Invoices');
});

test('StorageManager cancellation settles an outstanding listing and restores usable state', async () => {
  const provider = {
    id: 'workspace',
    label: 'Test',
    mode: 'workspace',
    connected: true,
    capabilities: {},
    root: () => ({ id: 'root', name: 'Test' }),
    list: ({ signal }) =>
      new Promise((_, reject) =>
        signal.addEventListener(
          'abort',
          () => reject(new DOMException('cancelled', 'AbortError')),
          { once: true },
        ),
      ),
  };
  const manager = new StorageManager({ providers: [provider], auth }),
    request = manager.refresh(),
    rejection = assert.rejects(request, { kind: 'cancelled' });
  assert.equal(manager.snapshot().busy, true);
  manager.cancel();
  await rejection;
  assert.equal(manager.snapshot().busy, false);
  assert.equal(manager.snapshot().error, null);
});

test('system Files save destination can be obtained before export without a second picker or silent overwrite', async () => {
  let picks = 0,
    file = new File(['old'], 'Document.pdf', { type: 'application/pdf', lastModified: 1 });
  const handle = {
    getFile: async () => file,
    createWritable: async () => {
      let chunks = [];
      return {
        write: async (part) => chunks.push(part),
        close: async () => {
          file = new File(chunks, 'Document.pdf', { type: 'application/pdf', lastModified: 2 });
        },
        abort: async () => {},
      };
    },
  };
  const provider = new SystemFilesProvider({
    windowImpl: {
      showSaveFilePicker: async () => {
        picks++;
        return handle;
      },
    },
  });
  const target = await provider.prepareWrite({ name: 'Document.pdf' });
  const item = await provider.write(new Blob(['new']), {
    name: 'Document.pdf',
    preparedId: target.id,
  });
  assert.equal(picks, 1);
  assert.equal(await (await provider.read(item.id)).text(), 'new');
  assert.equal(provider.capabilities.list, false);
  assert.equal(provider.capabilities.move, false);
  await assert.rejects(
    provider.write(new Blob(['lost']), { name: 'Document.pdf', existingId: item.id }),
    { kind: 'conflict' },
  );
});

test('cancelling a stalled download settles without waiting for another network chunk', async () => {
  const abort = new AbortController();
  let cancelled = false;
  const stream = new ReadableStream({
    cancel() {
      cancelled = true;
    },
  });
  const pending = readBlob(new Response(stream), { signal: abort.signal });
  const rejection = assert.rejects(pending, { kind: 'cancelled' });
  abort.abort();
  await rejection;
  assert.equal(cancelled, true);
});

test('provider failures stay typed and malformed multipart MIME is rejected before requests', async () => {
  assert.equal(
    (await responseError(response({ error_summary: 'path/not_found/..' }, 409))).kind,
    'not_found',
  );
  assert.equal(
    (await responseError(response({ error_summary: 'path/insufficient_space/..' }, 409))).kind,
    'quota',
  );
  const mock = transport([]),
    provider = new GoogleDriveProvider({ auth, ...mock });
  await assert.rejects(
    provider.write(new Blob(['pdf']), {
      name: 'file.pdf',
      mimeType: 'application/pdf\r\nX-Test: bad',
    }),
    { kind: 'invalid' },
  );
  assert.equal(mock.calls.length, 0);
});

test('confirmed saves retain their revision without a fallible refresh and normalize cloud root identity', async () => {
  const file = {
    id: 'file',
    providerId: 'google-drive',
    kind: 'file',
    name: 'Report.pdf',
    parentId: 'actual-root-id',
    revision: 'v1',
  };
  let listings = 0;
  const provider = {
    id: 'google-drive',
    label: 'Drive',
    mode: 'cloud',
    connected: true,
    capabilities: { rename: true },
    root: () => ({ id: 'root', name: 'Drive' }),
    async list() {
      if (++listings > 1) throw new Error('listing offline after commit');
      return { items: [file] };
    },
    metadata: async () => ({ ...file }),
    read: async () => new Blob(['pdf']),
    write: async () => ({ ...file, revision: 'v2' }),
    rename: async (_, name) => ({ ...file, name, revision: 'v3' }),
  };
  const manager = new StorageManager({ providers: [provider], auth });
  await manager.selectProvider('google-drive');
  assert.equal(manager.snapshot().items[0].parentId, 'root');
  const opened = await manager.read('file');
  assert.equal(opened.item.parentId, 'root');
  const saved = await manager.write(new Blob(['pdf']), {
    name: file.name,
    existingId: file.id,
    expectedRevision: 'v1',
  });
  assert.equal(saved.revision, 'v2');
  assert.equal(saved.parentId, 'root');
  const renamed = await manager.rename('file', 'Final.pdf');
  assert.equal(renamed.parentId, 'root');
  assert.equal(manager.snapshot().items[0].name, 'Final.pdf');
  assert.equal(listings, 1);
});

test('Dropbox navigation, reading and moving use immutable folder IDs rather than display paths', async () => {
  const folder = {
      id: 'id:folder',
      providerId: 'dropbox',
      name: 'Invoices',
      kind: 'folder',
      path: '/Invoices',
      parentId: 'root',
    },
    file = {
      id: 'id:file',
      providerId: 'dropbox',
      name: 'One.pdf',
      kind: 'file',
      path: '/Invoices/One.pdf',
      parentId: '/Invoices',
      revision: 'r1',
    };
  const provider = {
    id: 'dropbox',
    label: 'Dropbox',
    mode: 'cloud',
    connected: true,
    capabilities: { move: true },
    root: () => ({ id: 'root', name: 'Dropbox' }),
    list: async ({ parentId }) => ({ items: parentId === 'root' ? [folder] : [file] }),
    metadata: async (id) => (id === folder.id ? folder : file),
    read: async () => new Blob(['pdf']),
    move: async () => ({ ...file, parentId: '/Archive', path: '/Archive/One.pdf' }),
  };
  const manager = new StorageManager({ providers: [provider], auth });
  await manager.selectProvider('dropbox');
  await manager.openFolder(folder.id);
  assert.equal((await manager.read(file.id)).item.parentId, folder.id);
  const moved = await manager.move(file.id, 'id:archive');
  assert.equal(moved.parentId, 'id:archive');
  assert.equal(manager.snapshot().items.length, 0);
});
