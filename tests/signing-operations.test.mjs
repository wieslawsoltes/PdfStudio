import test from 'node:test';
import assert from 'node:assert/strict';
import { SigningOperations, SIGNING_OPERATION_LIMITS } from '../web/lib/signing-operations.js';
import { DOCUSIGN_API } from '../web/lib/docusign.js';

function harness() {
  const calls = [],
    downloads = [];
  const client = {
    state: {
      connected: true,
      accountId: 'account-1',
      environment: 'demo',
      accounts: [
        {
          accountId: 'account-1',
          name: 'Review account',
          baseUri: 'https://demo.docusign.net/restapi',
        },
      ],
    },
    snapshot() {
      return structuredClone(this.state);
    },
    async invoke(id, options) {
      calls.push({ id, options });
      return options.responseType === 'bytes'
        ? {
            bytes: new Uint8Array([1, 2, 3]),
            contentType: 'application/pdf',
            filename: 'result.pdf',
          }
        : {
            envelopeId: 'envelope-1',
            access_token: 'never-show-oauth',
            nested: { refreshToken: 'hidden-refresh', value: 'Visible result' },
          };
    },
  };
  const tools = new SigningOperations({
    client,
    downloadImpl: (blob, name) => downloads.push({ blob, name }),
  });
  return { client, tools, calls, downloads };
}
function chooseEnvelope(tools, id = 'Envelopes_GetEnvelope') {
  tools.select(id);
  tools.parameter('path', 'envelopeId', 'envelope/1');
}

function pickerHost(t) {
  const savedDocument = Object.getOwnPropertyDescriptor(globalThis, 'document');
  const inputs = [];
  Object.defineProperty(globalThis, 'document', {
    configurable: true,
    value: {
      body: { append() {} },
      createElement(name) {
        assert.equal(name, 'input');
        const input = {
          files: [],
          clicks: 0,
          removed: false,
          click() {
            this.clicks++;
          },
          remove() {
            this.removed = true;
          },
          choose(files) {
            this.files = files;
            this.onchange?.();
          },
          cancel() {
            this.oncancel?.();
          },
        };
        inputs.push(input);
        return input;
      },
    },
  });
  t.after(() => {
    if (savedDocument) Object.defineProperty(globalThis, 'document', savedDocument);
    else delete globalThis.document;
  });
  return inputs;
}

test('upload picker completes only after selected bytes have been read and staged', async (t) => {
  const inputs = pickerHost(t),
    { tools, calls } = harness();
  tools.select('Documents_PutDocument');
  let resolveRead,
    completed = false;
  const bytes = new Promise((resolve) => {
    resolveRead = resolve;
  });
  const completion = tools.pickFile().then((id) => {
    completed = true;
    return id;
  });
  assert.equal(inputs[0].clicks, 1, 'picker opens in the initiating call');
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(completed, false);
  inputs[0].choose([
    { size: 3, name: 'upload.bin', type: 'application/octet-stream', arrayBuffer: () => bytes },
  ]);
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(completed, false, 'selection alone is not staging completion');
  assert.equal(inputs[0].removed, true);
  resolveRead(new Uint8Array([1, 2, 3]).buffer);
  const id = await completion;
  assert.equal(tools.snapshot().files[0].id, id);
  assert.equal(tools.snapshot().files[0].sha256.length, 64);
  assert.equal(calls.length, 0, 'staging must not execute a provider operation');
});

test('upload picker cancellation, replacement and request changes settle without staging a file', async (t) => {
  const inputs = pickerHost(t),
    { tools, client, calls } = harness();
  tools.select('Documents_PutDocument');
  for (const close of [
    () => inputs.at(-1).cancel(),
    () => inputs.at(-1).choose([]),
    () => tools.parameter('path', 'documentId', 'changed'),
    () => {
      client.state.environment = 'production';
      tools.snapshot();
    },
  ]) {
    const completion = tools.pickFile();
    const rejected = assert.rejects(completion, { name: 'AbortError' });
    close();
    await rejected;
    assert.equal(inputs.at(-1).removed, true);
    assert.equal(tools.snapshot().files.length, 0);
    assert.equal(tools.error, '');
  }
  const first = tools.pickFile();
  const firstCancelled = assert.rejects(first, { name: 'AbortError' });
  const second = tools.pickFile();
  const secondCancelled = assert.rejects(second, { name: 'AbortError' });
  await firstCancelled;
  assert.equal(inputs.at(-2).removed, true);
  inputs.at(-1).cancel();
  await secondCancelled;
  assert.equal(calls.length, 0);
});

test('upload picker rejects failed staging and releases its temporary input', async (t) => {
  const inputs = pickerHost(t),
    { tools, calls } = harness();
  tools.select('Documents_PutDocument');
  const completion = tools.pickFile();
  const rejected = assert.rejects(completion, /nonempty file up to 32 MB/);
  inputs[0].choose([
    {
      size: SIGNING_OPERATION_LIMITS.fileBytes + 1,
      arrayBuffer() {
        assert.fail('Oversized file must not be read.');
      },
    },
  ]);
  await rejected;
  assert.match(tools.error, /32 MB/);
  assert.equal(inputs[0].removed, true);
  assert.equal(inputs[0].onchange, null);
  assert.equal(inputs[0].oncancel, null);
  assert.equal(tools.snapshot().files.length, 0);
  assert.equal(calls.length, 0);
});

test('every pinned operation is reachable through a bounded catalog and declared fields', () => {
  const { tools, calls } = harness();
  const seen = new Set();
  for (let page = 0; page < Math.ceil(DOCUSIGN_API.operationCount / 12); page++) {
    tools.option('listPage', String(page));
    const state = tools.snapshot();
    assert.ok(state.operations.length <= 12);
    for (const item of state.operations) seen.add(item.id);
  }
  assert.equal(seen.size, DOCUSIGN_API.operationCount);
  for (const id of seen) {
    tools.select(id);
    assert.equal(tools.snapshot().selected.id, id);
  }
  tools.option('access', 'read');
  assert.ok(tools.snapshot().operations.every((operation) => operation.method === 'GET'));
  tools.option('search', 'BrandResources');
  assert.ok(
    tools.snapshot().operations.every((operation) => operation.id.includes('BrandResources')),
  );
  assert.equal(calls.length, 0);
});

test('preview binds the account and encoded route, then explicit execute consumes it once', async () => {
  const { tools, calls, downloads } = harness();
  chooseEnvelope(tools);
  const preview = tools.preview();
  assert.equal(preview.method, 'GET');
  assert.equal(preview.accountId, 'account-1');
  assert.match(preview.url, /accounts\/account-1\/envelopes\/envelope%2F1$/);
  assert.equal(preview.writes, false);
  assert.equal(calls.length, 0);
  await tools.execute(preview.id);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].options.path.envelopeId, 'envelope/1');
  assert.ok(!('headers' in calls[0].options));
  const serialized = JSON.stringify(tools.snapshot());
  assert.ok(!serialized.includes('never-show-oauth') && !serialized.includes('hidden-refresh'));
  assert.ok(serialized.includes('Visible result'));
  await assert.rejects(tools.execute(preview.id), /Prepare and review/);
  tools.downloadResult();
  assert.equal(downloads.length, 1);
  assert.equal(JSON.parse(await downloads[0].blob.text()).envelopeId, 'envelope-1');
  tools.clearResult();
  assert.equal(tools.snapshot().result, null);
});

test('request edits, account switches, and forged account overrides invalidate execution', async () => {
  const { tools, client, calls } = harness();
  chooseEnvelope(tools);
  let preview = tools.preview();
  tools.parameter('path', 'envelopeId', 'changed');
  await assert.rejects(tools.execute(preview.id), /Prepare and review/);
  preview = tools.preview();
  client.state.environment = 'production';
  await assert.rejects(tools.execute(preview.id), /Prepare and review/);
  chooseEnvelope(tools);
  tools.draft.path.accountId = 'other-account';
  assert.throws(() => tools.preview(), /account identity is fixed/);
  assert.throws(() => tools.parameter('path', 'accountId', 'other-account'), /account identity/);
  assert.throws(() => tools.parameter('query', 'unknown', 'value'), /declared path or query/);
  assert.equal(calls.length, 0);
});

test('writes are clearly marked and cancellation prevents retained results or automatic retries', async () => {
  const { tools, client, calls } = harness();
  chooseEnvelope(tools, 'Envelopes_PutEnvelope');
  tools.option('bodyText', JSON.stringify({ status: 'voided', voidedReason: 'Reviewed request' }));
  const preview = tools.preview();
  assert.equal(preview.writes, true);
  assert.equal(preview.method, 'PUT');
  let resolve;
  client.invoke = async (id, options) => {
    calls.push({ id, options });
    return new Promise((done) => {
      resolve = done;
    });
  };
  const request = tools.execute(preview.id);
  await assert.rejects(tools.execute(preview.id), /Wait for or cancel/);
  tools.cancel();
  assert.ok(calls[0].options.signal.aborted);
  resolve({ status: 'voided' });
  await assert.rejects(request, /response was discarded/);
  assert.equal(tools.snapshot().result, null);
  assert.equal(calls.length, 1);
  await assert.rejects(tools.execute(preview.id), /Prepare and review/);
});

test('multipart file fields preserve exact bytes and never set a mismatched boundary header', async () => {
  const { tools, calls } = harness();
  tools.select('BrandResources_PutBrandResources');
  tools.parameter('path', 'brandId', 'brand-1');
  tools.parameter('path', 'resourceContentType', 'signing');
  const file = new File(['<resources>é</resources>'], 'resources.xml', { type: 'application/xml' });
  await tools.attach(file);
  const state = tools.snapshot();
  assert.equal(state.files[0].field, 'file.xml');
  assert.equal(state.files[0].sha256.length, 64);
  assert.ok(!('bytes' in state.files[0]));
  const preview = tools.preview();
  assert.match(preview.contentType, /automatic boundary/);
  await tools.execute(preview.id);
  assert.ok(calls[0].options.body instanceof FormData);
  assert.equal(calls[0].options.contentType, undefined);
  assert.equal(await calls[0].options.body.get('file.xml').text(), await file.text());
});

test('binary upload and result download remain transient and retain their concrete content type', async () => {
  const { tools, calls, downloads } = harness();
  tools.select('Documents_PutDocument');
  tools.parameter('path', 'envelopeId', 'envelope-1');
  tools.parameter('path', 'documentId', '1');
  tools.option('responseType', 'bytes');
  await tools.attach(new File(['%PDF-test'], 'source.pdf', { type: 'application/pdf' }));
  const preview = tools.preview();
  assert.equal(preview.contentType, 'application/pdf');
  assert.match(preview.bodyPreview, /SHA-256/);
  await tools.execute(preview.id);
  assert.deepEqual(calls[0].options.body, new TextEncoder().encode('%PDF-test'));
  assert.equal(tools.snapshot().result.size, 3);
  assert.ok(!('bytes' in tools.snapshot().result));
  tools.downloadResult();
  assert.equal(downloads[0].blob.type, 'application/pdf');
  assert.deepEqual(
    new Uint8Array(await downloads[0].blob.arrayBuffer()),
    new Uint8Array([1, 2, 3]),
  );
});

test('body schema insertion and malformed/oversized input validation precede service calls', async () => {
  const { tools, calls } = harness();
  tools.select('Envelopes_PostEnvelopes');
  tools.insertSchemaField('emailSubject');
  assert.equal(JSON.parse(tools.draft.bodyText).emailSubject, '');
  assert.throws(() => tools.insertSchemaField('emailSubject'), /already in/);
  tools.option('bodyText', '{broken');
  assert.throws(() => tools.preview(), /valid JSON/);
  assert.throws(
    () => tools.option('bodyText', 'x'.repeat(SIGNING_OPERATION_LIMITS.jsonBytes + 1)),
    /size limit/,
  );
  await assert.rejects(
    tools.attach({ size: SIGNING_OPERATION_LIMITS.fileBytes + 1 }),
    /up to 32 MB/,
  );
  tools.select('BrandResources_PutBrandResources');
  tools.parameter('path', 'brandId', 'brand');
  tools.parameter('path', 'resourceContentType', 'signing');
  assert.throws(() => tools.preview(), /requires multipart field file.xml/);
  assert.equal(calls.length, 0);
});

test('an account change discards response and file buffers from snapshots and download access', async () => {
  const { tools, client } = harness();
  chooseEnvelope(tools);
  const preview = tools.preview();
  await tools.execute(preview.id);
  client.state.connected = false;
  assert.equal(tools.snapshot().result, null);
  assert.equal(tools.snapshot().preview, null);
  assert.throws(() => tools.downloadResult(), /Run a request/);
  assert.throws(() => tools.preview(), /Connect and select/);
});

test('pinned credential fields are redacted in previews and results without changing the request', async () => {
  const { tools, client, calls, downloads } = harness();
  const keys = [
    'accessCode',
    'activationAccessCode',
    'apiPassword',
    'currentPassword',
    'newPassword',
    'distributorPassword',
    'templatePassword',
    'rsaVeridPassword',
    'oneTimePassword',
    'forgottenPasswordAnswer1',
    'forgottenPasswordAnswer2',
    'forgottenPasswordAnswer3',
    'forgottenPasswordAnswer4',
    'hmac',
    'resourceToken',
    'apiKey',
    'authorizationCode',
  ];
  const schemaKeys = new Set(
    Object.values(DOCUSIGN_API.schemas).flatMap((schema) => Object.keys(schema.properties || {})),
  );
  for (const key of keys) assert.ok(schemaKeys.has(key), `${key} is not in the pinned catalog`);
  const credentials = Object.fromEntries(keys.map((key) => [key, `secret-value-${key}`]));
  const body = {
    recipients: [{ ...credentials, name: 'Visible recipient' }],
    passwordRules: { minimumPasswordLength: '12' },
  };
  tools.select('Envelopes_PostEnvelopes');
  tools.option('bodyText', JSON.stringify(body));
  const draft = tools.draft.bodyText;
  const preview = tools.preview();
  for (const value of Object.values(credentials)) assert.ok(!preview.bodyPreview.includes(value));
  assert.match(preview.bodyPreview, /Visible recipient/);
  assert.match(preview.bodyPreview, /minimumPasswordLength/);
  assert.equal(preview.bodyPreviewTruncated, false);
  assert.equal(
    tools.snapshot().draft.bodyText,
    draft,
    'The native editor must retain its exact draft',
  );
  client.invoke = async (id, options) => {
    calls.push({ id, options });
    return body;
  };
  await tools.execute(preview.id);
  assert.deepEqual(
    JSON.parse(calls[0].options.body),
    body,
    'Preview redaction changed the transport',
  );
  const result = tools.snapshot().result;
  for (const value of Object.values(credentials)) assert.ok(!result.preview.includes(value));
  assert.equal(result.truncated, false);
  tools.downloadResult();
  assert.deepEqual(JSON.parse(await downloads[0].blob.text()), body);
});

test('multipart JSON text parts redact nested credentials while transmitting exact strings', async () => {
  const { tools, client, calls } = harness();
  tools.select('BrandResources_PutBrandResources');
  tools.parameter('path', 'brandId', 'brand-1');
  tools.parameter('path', 'resourceContentType', 'signing');
  await tools.attach(new File(['<resources/>'], 'resources.xml', { type: 'application/xml' }));
  const nested = JSON.stringify({
    recipient: { accessCode: 'hidden-access-code', label: 'Visible label' },
  });
  const encoded = JSON.stringify(JSON.stringify({ API_PASSWORD: 'hidden-api-password' }));
  tools.option('bodyText', JSON.stringify({ request: nested, encoded, hmac: 'hidden-hmac' }));
  const preview = tools.preview();
  for (const value of ['hidden-access-code', 'hidden-api-password', 'hidden-hmac'])
    assert.ok(!preview.bodyPreview.includes(value));
  assert.match(preview.bodyPreview, /Visible label/);
  client.invoke = async (id, options) => {
    calls.push({ id, options });
    return { request: nested, encoded };
  };
  await tools.execute(preview.id);
  assert.equal(calls[0].options.body.get('request'), nested);
  assert.equal(calls[0].options.body.get('encoded'), encoded);
  assert.equal(calls[0].options.body.get('hmac'), 'hidden-hmac');
  assert.ok(!tools.snapshot().result.preview.includes('hidden-access-code'));
  assert.ok(!tools.snapshot().result.preview.includes('hidden-api-password'));
});

test('preview omission flags cover nested shortening before the final character cap', async () => {
  const { tools, client } = harness();
  let deep = { label: 'nested leaf' };
  for (let i = 0; i < 18; i++) deep = { child: deep };
  const examples = [
    { value: 'x'.repeat(2001) },
    { values: Array.from({ length: 101 }, () => 'x') },
    Object.fromEntries(Array.from({ length: 201 }, (_, index) => [`field${index}`, 'x'])),
    deep,
    { embedded: '{"apiPassword":"hidden-unparsed-value"' },
  ];
  for (const body of examples) {
    tools.select('Envelopes_PostEnvelopes');
    tools.option('bodyText', JSON.stringify(body));
    const preview = tools.preview();
    assert.ok(preview.bodyPreview.length < SIGNING_OPERATION_LIMITS.previewCharacters);
    assert.equal(preview.bodyPreviewTruncated, true);
    assert.ok(!preview.bodyPreview.includes('hidden-unparsed-value'));
    client.invoke = async () => body;
    await tools.execute(preview.id);
    assert.equal(tools.snapshot().result.truncated, true);
  }
});
