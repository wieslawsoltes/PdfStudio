import test, { afterEach } from 'node:test';
import assert from 'node:assert/strict';
import { webcrypto } from 'node:crypto';
import { setTimeout as delay } from 'node:timers/promises';
import {
  DocuSignClient,
  DOCUSIGN_API,
  DOCUSIGN_CAPABILITIES,
  createSigningPkce,
  docuSignOAuthOrigin,
  envelopeFromPdf,
  planDocuSignOperation,
  validateDocuSignBaseUri,
} from '../web/lib/docusign.js';

const baseURI = 'https://example.test/PdfStudio/';
const pdf = new TextEncoder().encode('%PDF-1.7\nfixture\n%%EOF');
const token = {
  access_token: 'fixture-access-token',
  token_type: 'Bearer',
  expires_in: 3600,
  refresh_token: 'fixture-refresh-token',
};
const user = {
  accounts: [
    {
      account_id: 'account-1',
      account_name: 'Sandbox',
      base_uri: 'https://demo.docusign.net',
      is_default: true,
    },
  ],
};
const activeClients = new Set();
afterEach(() => {
  for (const client of activeClients) client.disconnect();
  activeClients.clear();
});
function harness(responses = []) {
  const listeners = new Set(),
    calls = [],
    writes = new Map();
  let now = Date.parse('2026-11-29T00:00:00Z');
  const popup = {
    closed: false,
    location: { href: 'about:blank' },
    close() {
      this.closed = true;
    },
  };
  const windowImpl = {
    open() {
      popup.closed = false;
      return popup;
    },
    addEventListener(_, fn) {
      listeners.add(fn);
    },
    removeEventListener(_, fn) {
      listeners.delete(fn);
    },
  };
  const client = new DocuSignClient({
    windowImpl,
    baseURI,
    cryptoImpl: webcrypto,
    now: () => now,
    storage: {
      getItem(key) {
        return writes.get(key);
      },
      setItem(key, value) {
        writes.set(key, value);
      },
    },
    fetchImpl: async (url, options) => {
      calls.push({ url, options });
      const response = responses.shift();
      if (response instanceof Error) throw response;
      if (!response) throw Error('Unexpected network call in deterministic fixture');
      return response instanceof Response ? response : Response.json(response);
    },
  });
  client.configure({ clientId: 'public-integration-key', environment: 'demo' });
  activeClients.add(client);
  const connect = client.connect.bind(client);
  client.connect = (options) => {
    const pending = connect(options);
    // Cleanup after a failed setup assertion must not cause an unhandled rejection.
    pending.catch(() => {});
    return pending;
  };
  const callback = async (extra = {}) => {
    const deadline = Date.now() + 5000;
    while (popup.location.href === 'about:blank' && Date.now() < deadline) await delay(10);
    const url = new URL(popup.location.href);
    assert.equal(url.origin, 'https://account-d.docusign.com');
    await Promise.all(
      [...listeners].map((fn) =>
        fn({
          origin: new URL(baseURI).origin,
          source: popup,
          data: {
            type: 'pdf-studio-storage-oauth',
            state: url.searchParams.get('state'),
            code: 'fixture-code',
          },
          ...extra,
        }),
      ),
    );
    return url;
  };
  return {
    client,
    calls,
    writes,
    popup,
    callback,
    responses,
    advance(milliseconds) {
      now += milliseconds;
    },
    listeners,
  };
}
async function connected(responses = []) {
  const context = harness([token, user, ...responses]);
  const promise = context.client.connect();
  const authUrl = await context.callback();
  await promise;
  return { ...context, authUrl };
}

test('all 414 pinned official routes can be planned, including service discovery', () => {
  assert.equal(DOCUSIGN_API.operationCount, 414);
  assert.equal(Object.keys(DOCUSIGN_API.operations).length, 414);
  assert.equal(Object.keys(DOCUSIGN_API.schemas).length, 619);
  assert.equal(
    DOCUSIGN_API.sha256,
    '77f1998c313d69701eca52cb80e860c2a4b7e97bdceea11fd0427f9405f06c2e',
  );
  for (const [id, operation] of Object.entries(DOCUSIGN_API.operations)) {
    const path = Object.fromEntries(
      operation.parameters.filter((p) => p.in === 'path').map((p) => [p.name, 'fixture-id']),
    );
    const query = Object.fromEntries(
      operation.parameters
        .filter((p) => p.in === 'query' && p.required)
        .map((p) => [p.name, 'fixture-value']),
    );
    const request = planDocuSignOperation('https://demo.docusign.net', 'fixture-account', id, {
      path,
      query,
      body: {},
    });
    assert.equal(request.method, operation.method, id);
    assert.ok(request.url.startsWith('https://demo.docusign.net/restapi/'), id);
    assert.ok(!request.url.includes('{'), id);
  }
  assert.equal(DOCUSIGN_CAPABILITIES.accountEntitlements, 'not-verified');
});

test('request planner encodes path/query parameters and rejects credential exfiltration destinations', () => {
  const request = planDocuSignOperation(
    'https://eu.docusign.net/restapi',
    'a/b',
    'Documents_GetDocument',
    { path: { envelopeId: 'a?b#c', documentId: 'combined' }, query: { watermark: true } },
  );
  assert.match(
    request.url,
    /accounts\/a%2Fb\/envelopes\/a%3Fb%23c\/documents\/combined\?watermark=true$/,
  );
  for (const endpoint of [
    'https://docusign.net.evil.test',
    'http://demo.docusign.net',
    'https://demo.docusign.net@evil.test',
    'https://demo.docusign.net:8443',
    'https://demo.docusign.net/unexpected',
    'https://demo.docusign.net?token=x',
  ])
    assert.throws(() => validateDocuSignBaseUri(endpoint));
  assert.throws(() =>
    planDocuSignOperation('https://demo.docusign.net', 'a', 'Envelopes_GetEnvelope', {
      path: { envelopeId: '..' },
    }),
  );
  assert.throws(() =>
    planDocuSignOperation('https://demo.docusign.net', 'a', 'Envelopes_GetEnvelope', {
      path: { envelopeId: 'id' },
      headers: { Authorization: 'Bearer override' },
    }),
  );
  assert.throws(() => docuSignOAuthOrigin('staging'));
});

test('draft construction validates recipient identities and preserves positioned fields', () => {
  const tabs = {
    signHereTabs: [{ documentId: '1', pageNumber: '1', xPosition: '72', yPosition: '144' }],
  };
  const definition = envelopeFromPdf({
    bytes: pdf,
    name: 'Contract.pdf',
    recipients: [{ name: 'Example Signer', email: 'signer@example.test', tabs }],
  });
  assert.equal(definition.status, 'created');
  assert.equal(definition.documents[0].documentBase64, Buffer.from(pdf).toString('base64'));
  assert.deepEqual(definition.recipients.signers[0].tabs, tabs);
  tabs.signHereTabs[0].xPosition = '999';
  assert.equal(definition.recipients.signers[0].tabs.signHereTabs[0].xPosition, '72');
  assert.throws(() =>
    envelopeFromPdf({ bytes: pdf, recipients: [{ name: 'Missing address', email: '' }] }),
  );
  assert.throws(() =>
    envelopeFromPdf({
      bytes: pdf,
      recipients: [
        { name: 'A', email: 'a@example.test', recipientId: '1' },
        { name: 'B', email: 'b@example.test', recipientId: '1' },
      ],
    }),
  );
});

test('PKCE uses secure random verifiers and SHA-256 base64url challenge', async () => {
  const { verifier, challenge } = await createSigningPkce(webcrypto);
  assert.match(verifier, /^[a-zA-Z0-9_-]{64}$/);
  const digest = await webcrypto.subtle.digest('SHA-256', new TextEncoder().encode(verifier));
  assert.equal(challenge, Buffer.from(digest).toString('base64url'));
});

test('public OAuth sends no secret, rejects spoofed state/origin/window, discovers account base URI', async () => {
  const context = harness([token, user]);
  const promise = context.client.connect();
  await context.callback({ origin: 'https://attacker.test' });
  await context.callback({ source: {} });
  await context.callback({
    data: { type: 'pdf-studio-storage-oauth', state: 'wrong', code: 'wrong' },
  });
  assert.equal(context.calls.length, 0);
  const authUrl = await context.callback();
  await promise;
  assert.equal(authUrl.searchParams.get('scope'), 'signature cors');
  assert.equal(authUrl.searchParams.get('code_challenge_method'), 'S256');
  const post = context.calls[0];
  assert.equal(post.url, 'https://account-d.docusign.com/oauth/token');
  assert.equal(post.options.body.has('client_secret'), false);
  assert.equal(post.options.body.get('grant_type'), 'authorization_code');
  assert.equal(post.options.redirect, 'error');
  assert.equal(post.options.credentials, 'omit');
  assert.equal(context.client.snapshot().accountId, 'account-1');
  assert.equal(context.client.snapshot().accounts[0].baseUri, 'https://demo.docusign.net/restapi');
  assert.equal(context.client.snapshot().connected, true);
  const persisted = [...context.writes.values()].join('');
  assert.ok(!persisted.includes(token.access_token));
  assert.ok(!persisted.includes(token.refresh_token));
  assert.ok(!JSON.stringify(context.client.snapshot()).includes(token.access_token));
  assert.equal(context.listeners.size, 0);
  context.client.disconnect();
  assert.equal(context.client.snapshot().connected, false);
});

test('closing or cancelling OAuth cleans up pending work and prevents late restoration', async () => {
  const context = harness([token, user]);
  const controller = new AbortController();
  const pending = context.client.connect({ signal: controller.signal });
  const rejected = assert.rejects(pending, (error) => error.code === 'cancelled');
  controller.abort();
  await rejected;
  assert.equal(context.listeners.size, 0);
  assert.equal(context.client.snapshot().connecting, false);
  assert.equal(context.popup.closed, true);
  assert.equal(context.calls.length, 0);
});

test('draft creation cannot send implicitly; send requires a distinct API call', async () => {
  const context = await connected([
    { envelopeId: 'draft-1', status: 'created' },
    { envelopeId: 'draft-1', status: 'sent' },
  ]);
  const definition = envelopeFromPdf({
    bytes: pdf,
    recipients: [{ name: 'Signer', email: 'signer@example.test' }],
  });
  definition.status = 'sent';
  await context.client.createDraft(definition);
  const draftRequest = context.calls[2];
  assert.equal(draftRequest.options.method, 'POST');
  assert.equal(JSON.parse(draftRequest.options.body).status, 'created');
  assert.equal(context.calls.length, 3);
  await context.client.sendDraft('draft-1');
  assert.equal(context.calls[3].options.method, 'PUT');
  assert.deepEqual(JSON.parse(context.calls[3].options.body), { status: 'sent' });
});

test('token refresh remains memory-only and rotates the bearer token before invoking', async () => {
  const context = await connected([
    { ...token, access_token: 'refreshed-access-token', refresh_token: 'rotated-refresh-token' },
    { envelopes: [] },
  ]);
  context.advance(3600 * 1000);
  await context.client.listEnvelopes();
  assert.equal(context.calls[2].options.body.get('grant_type'), 'refresh_token');
  assert.equal(context.calls[2].options.body.get('refresh_token'), token.refresh_token);
  assert.equal(context.calls[3].options.headers.Authorization, 'Bearer refreshed-access-token');
  assert.ok(![...context.writes.values()].join('').includes('rotated-refresh-token'));
});

test('rate limits retain server diagnostics and never automatically retry writes', async () => {
  const context = await connected([
    Response.json(
      { errorCode: 'HOURLY_APIINVOCATION_LIMIT_EXCEEDED', message: 'Try later' },
      { status: 429, headers: { 'Retry-After': '120', 'X-DocuSign-TraceToken': 'trace-fixture' } },
    ),
  ]);
  await assert.rejects(
    context.client.sendDraft('draft-1'),
    (error) =>
      error.status === 429 &&
      error.retryAfterSeconds === 120 &&
      error.traceToken === 'trace-fixture',
  );
  assert.equal(context.calls.length, 3);
});

test('binary signed-document downloads preserve bytes and sanitize filenames', async () => {
  const context = await connected([
    new Response(pdf, {
      headers: {
        'Content-Type': 'application/pdf',
        'Content-Disposition': 'attachment; filename="../Contract.pdf"',
      },
    }),
  ]);
  const result = await context.client.downloadDocument('envelope-1');
  assert.deepEqual(result.bytes, pdf);
  assert.equal(result.contentType, 'application/pdf');
  assert.equal(result.filename, '.._Contract.pdf');
  assert.match(context.calls[2].url, /envelopes\/envelope-1\/documents\/combined$/);
});

test('embedded views validate app identity and returned signing origin', async () => {
  const context = await connected([
    { url: 'https://demo.docusign.net/signing/start?token=fixture' },
    { url: 'https://attacker.test/signing' },
  ]);
  await assert.rejects(
    context.client.createRecipientView('id', {
      name: 'Signer',
      email: 'signer@example.test',
      clientUserId: '',
    }),
  );
  const view = await context.client.createRecipientView('id', {
    name: 'Signer',
    email: 'signer@example.test',
    clientUserId: 'authenticated-user',
  });
  assert.match(view.url, /^https:\/\/demo.docusign.net/);
  const body = JSON.parse(context.calls[2].options.body);
  assert.equal(body.userName, 'Signer');
  assert.equal(body.clientUserId, 'authenticated-user');
  await assert.rejects(
    context.client.createSenderView('id'),
    (error) => error.code === 'invalid_response',
  );
});

test('unregistered account endpoints and secrets cannot become browser configuration', () => {
  const { client } = harness();
  assert.throws(() =>
    client.configure({ clientId: 'public', clientSecret: 'never', environment: 'demo' }),
  );
  assert.throws(() =>
    client.configure({
      clientId: 'public',
      environment: 'demo',
      redirectUri: 'https://attacker.test/callback',
    }),
  );
  assert.throws(() => client.selectAccount('not-returned-by-userinfo'));
});
