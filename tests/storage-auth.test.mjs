import test from 'node:test';
import assert from 'node:assert/strict';
import { OAuthBroker, createPkce, StorageManager } from '../web/lib/storage-providers/index.js';
function environment() {
  const listeners = new Map(),
    popups = [];
  return {
    listeners,
    popups,
    windowImpl: {
      open() {
        const popup = {
          closed: false,
          location: { href: 'about:blank' },
          close() {
            this.closed = true;
          },
        };
        popups.push(popup);
        return popup;
      },
      addEventListener(type, listener) {
        listeners.set(type, listener);
      },
      removeEventListener(type, listener) {
        if (listeners.get(type) === listener) listeners.delete(type);
      },
    },
    documentImpl: { baseURI: 'https://app.example/PdfStudio/' },
  };
}
async function authorization(env) {
  for (let i = 0; i < 100; i++) {
    const value = env.popups[0]?.location.href;
    if (value && value !== 'about:blank') return new URL(value);
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
  throw new Error('Authorization URL was not assigned.');
}
const tokenResponse = () =>
  new Response(
    JSON.stringify({
      access_token: 'sensitive-test-token',
      token_type: 'Bearer',
      expires_in: 3600,
    }),
    { headers: { 'Content-Type': 'application/json' } },
  );

test('PKCE uses a fresh high-entropy verifier and its SHA-256 challenge', async () => {
  const first = await createPkce(),
    second = await createPkce();
  assert.match(first.verifier, /^[A-Za-z0-9_-]{43,128}$/);
  assert.notEqual(first.verifier, second.verifier);
  const expected = Buffer.from(
    await crypto.subtle.digest('SHA-256', new TextEncoder().encode(first.verifier)),
  ).toString('base64url');
  assert.equal(first.challenge, expected);
});

test('OAuth opens synchronously, validates origin/source/state and consumes callbacks once', async () => {
  const env = environment(),
    calls = [];
  let now = 1000;
  const broker = new OAuthBroker({
    ...env,
    now: () => now,
    fetchImpl: async (url, options) => {
      calls.push({ url, options });
      return tokenResponse();
    },
  });
  const connected = broker.connect('dropbox', { clientId: 'public-id' });
  assert.equal(env.popups.length, 1);
  assert.equal(env.popups[0].location.href, 'about:blank');
  const url = await authorization(env),
    receive = env.listeners.get('message');
  assert.equal(url.searchParams.get('code_challenge_method'), 'S256');
  assert.equal(url.searchParams.get('token_access_type'), 'online');
  assert.ok(!url.searchParams.has('client_secret'));
  const data = {
      type: 'pdf-studio-storage-oauth',
      state: url.searchParams.get('state'),
      code: 'one-time-code',
    },
    source = env.popups[0];
  await receive({ origin: 'https://evil.example', source, data });
  await receive({ origin: 'https://app.example', source: {}, data });
  await receive({ origin: 'https://app.example', source, data: { ...data, state: 'forged' } });
  assert.equal(calls.length, 0);
  await receive({ origin: 'https://app.example', source, data });
  await connected;
  await receive({ origin: 'https://app.example', source, data });
  assert.equal(calls.length, 1);
  assert.equal(broker.token('dropbox'), 'sensitive-test-token');
  const body = calls[0].options.body;
  assert.equal(body.get('client_id'), 'public-id');
  assert.ok(!body.has('client_secret'));
  assert.ok(!body.has('refresh_token'));
  const digest = Buffer.from(
    await crypto.subtle.digest('SHA-256', new TextEncoder().encode(body.get('code_verifier'))),
  ).toString('base64url');
  assert.equal(digest, url.searchParams.get('code_challenge'));
  now += 3600 * 1000;
  assert.equal(broker.connected('dropbox'), false);
  assert.throws(() => broker.token('dropbox'), { kind: 'auth_required' });
});

test('disconnect cancels pending sign-in and ignores a late token response', async () => {
  const env = environment();
  let resolve;
  const pending = new Promise((r) => {
    resolve = r;
  });
  const broker = new OAuthBroker({ ...env, fetchImpl: () => pending });
  const connected = broker.connect('onedrive', { clientId: 'public-id' }),
    rejected = assert.rejects(connected, { kind: 'cancelled' }),
    url = await authorization(env);
  const exchange = env.listeners.get('message')({
    origin: 'https://app.example',
    source: env.popups[0],
    data: { type: 'pdf-studio-storage-oauth', state: url.searchParams.get('state'), code: 'code' },
  });
  broker.disconnect('onedrive');
  resolve(tokenResponse());
  await exchange;
  await rejected;
  assert.equal(broker.connected('onedrive'), false);
});

test('OAuth rejects cross-origin callbacks and missing IDs before opening a popup', () => {
  const env = environment(),
    broker = new OAuthBroker({ ...env });
  assert.throws(
    () =>
      broker.connect('dropbox', { clientId: 'id', redirectUri: 'https://evil.example/callback' }),
    { kind: 'invalid' },
  );
  assert.throws(() => broker.connect('dropbox', { clientId: '' }), { kind: 'not_configured' });
  assert.equal(env.popups.length, 0);
});

test('Google token request requires SDK readiness and runs in the direct user gesture', async () => {
  const env = environment();
  let requested = false;
  env.windowImpl.google = {
    accounts: {
      oauth2: {
        initTokenClient(options) {
          assert.equal(options.scope, 'https://www.googleapis.com/auth/drive');
          return {
            requestAccessToken() {
              requested = true;
              options.callback({
                access_token: 'google-token',
                token_type: 'Bearer',
                expires_in: 3600,
              });
            },
          };
        },
      },
    },
  };
  const broker = new OAuthBroker({ ...env });
  await broker.prepareGoogle();
  const connect = broker.connect('google-drive', { clientId: 'google-id' });
  assert.equal(requested, true);
  await connect;
  assert.equal(broker.connected('google-drive'), true);
  broker.disconnect('google-drive');
  assert.equal(broker.connected('google-drive'), false);
});

test('Google synchronous SDK failure releases pending state so the next gesture can retry', async () => {
  const env = environment();
  let attempt = 0;
  env.windowImpl.google = {
    accounts: {
      oauth2: {
        initTokenClient(options) {
          if (++attempt === 1) throw new Error('SDK blocked');
          return {
            requestAccessToken() {
              options.callback({
                access_token: 'retry-token',
                token_type: 'Bearer',
                expires_in: 3600,
              });
            },
          };
        },
      },
    },
  };
  const broker = new OAuthBroker({ ...env });
  await broker.prepareGoogle();
  await assert.rejects(broker.connect('google-drive', { clientId: 'id' }), { kind: 'auth_failed' });
  await broker.connect('google-drive', { clientId: 'id' });
  assert.equal(broker.connected('google-drive'), true);
});

test('only public client configuration is persisted and secrets are refused', () => {
  const values = new Map(),
    auth = { disconnect() {}, connected: () => false, prepareGoogle: async () => {} },
    manager = new StorageManager({
      auth,
      providers: [],
      localStorageImpl: {
        getItem: (key) => values.get(key),
        setItem: (key, value) => values.set(key, value),
      },
    });
  manager.configure('dropbox', { clientId: 'public-id' });
  assert.ok([...values.values()][0].includes('public-id'));
  assert.throws(() => manager.configure('dropbox', { clientId: 'id', clientSecret: 'secret' }), {
    kind: 'invalid',
  });
  assert.ok(![...values.values()][0].includes('secret'));
});
