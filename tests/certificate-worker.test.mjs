import test from 'node:test';
import assert from 'node:assert/strict';
import { createCertificateDispatcher } from '../web/lib/certificate-worker.js';

function setup() {
  const state = { identities: [], sessions: [], timers: new Map(), now: 0, id: 0 };
  class Identity {
    constructor() {
      this.closed = false;
      this.freed = false;
      state.identities.push(this);
    }
    static importPkcs12(_bytes, password) {
      if (password === 'wrong') throw new Error('Wrong password');
      return new Identity();
    }
    static importPem() {
      return new Identity();
    }
    info() {
      if (this.closed) throw new Error('Cleared');
      return JSON.stringify({
        algorithm: 'rsaSha256',
        certificate: { subject: 'Public identity', sha256Fingerprint: '1234' },
      });
    }
    certificateChain() {
      return '[[1,2],[3,4]]';
    }
    clear() {
      this.closed = true;
    }
    free() {
      assert.equal(this.freed, false, 'identity is freed once');
      this.freed = true;
    }
  }
  class Session {
    constructor(bytes) {
      this.bytes = bytes.slice();
      this.closed = false;
      this.freed = false;
      state.sessions.push(this);
    }
    signCms(identity) {
      assert.equal(identity.closed, false);
      return Uint8Array.from([48, 1, 7]);
    }
    completeVerified(cms) {
      if (this.closed) throw new Error('Consumed');
      this.closed = true;
      if (cms[2] !== 7) throw new Error('Signature verification failed');
      return this.bytes;
    }
    cancel() {
      this.closed = true;
    }
    free() {
      assert.equal(this.freed, false, 'reservation is freed once');
      this.freed = true;
    }
  }
  const engine = { PdfSigningIdentity: Identity, PdfSigningSession: Session };
  const dispatch = createCertificateDispatcher(engine, {
    now: () => state.now,
    randomId: () => `id-${++state.id}`,
    schedule: (fn) => {
      const id = ++state.id;
      state.timers.set(id, fn);
      return id;
    },
    cancelSchedule: (id) => state.timers.delete(id),
  });
  return { state, dispatch };
}
async function load(dispatch, extra = {}) {
  const data = {
    format: 'pkcs12',
    bytes: Uint8Array.from([3, 4, 5]),
    password: 'temporary-password',
    ...extra,
  };
  const result = await dispatch('certificate-import', data);
  assert.deepEqual(data.bytes, new Uint8Array(3));
  assert.equal(data.password, '');
  return result;
}

test('worker import scrubs secrets on success and failure and replacement is atomic', async () => {
  const { state, dispatch } = setup();
  const initial = await load(dispatch);
  assert.equal(JSON.stringify(initial).includes('temporary-password'), false);
  const rejected = {
    format: 'pkcs12',
    bytes: Uint8Array.from([7, 8]),
    password: 'wrong',
    replaceIdentityId: initial.identityId,
  };
  await assert.rejects(dispatch('certificate-import', rejected), /Wrong password/);
  assert.deepEqual(rejected.bytes, new Uint8Array(2));
  assert.equal(rejected.password, '');
  assert.equal(
    (await dispatch('certificate-info', initial)).info.certificate.subject,
    'Public identity',
  );
  const replacement = await load(dispatch, { replaceIdentityId: initial.identityId });
  assert.equal(state.identities[0].closed, true);
  assert.equal(state.identities[0].freed, true);
  await assert.rejects(dispatch('certificate-info', initial), /unavailable/);
  assert.ok((await dispatch('certificate-info', replacement)).info);
  await dispatch('certificate-clear-all');
  assert.equal(state.identities[1].freed, true);
});

test('clearing an identity invalidates every pending signing reservation', async () => {
  const { state, dispatch } = setup();
  const identity = await load(dispatch);
  const reservation = await dispatch('certificate-prepare', {
    ...identity,
    bytes: Uint8Array.from([1, 2, 3]),
    signingTimeUnix: 123,
  });
  await dispatch('certificate-clear', identity);
  assert.equal(state.sessions[0].closed, true);
  assert.equal(state.sessions[0].freed, true);
  assert.equal(state.timers.size, 0);
  await assert.rejects(
    dispatch('certificate-complete', { ...reservation, options: {} }),
    /expired|cancelled|completed/,
  );
});

test('failed verified completion consumes its reservation and never emits PDF bytes', async () => {
  const { state, dispatch } = setup();
  const identity = await load(dispatch);
  const reservation = await dispatch('certificate-prepare', {
    ...identity,
    bytes: Uint8Array.from([1, 2, 3]),
    signingTimeUnix: 123,
  });
  await assert.rejects(
    dispatch('certificate-complete', { ...reservation, cms: Uint8Array.from([48, 1, 0]) }),
    /verification failed/,
  );
  assert.equal(state.sessions[0].freed, true);
  await assert.rejects(
    dispatch('certificate-complete', reservation),
    /expired|cancelled|completed/,
  );
  await dispatch('certificate-clear-all');
});

test('reservation expiry and queue bounds release buffers without double frees', async () => {
  const { state, dispatch } = setup();
  const identity = await load(dispatch);
  const pending = [];
  for (let i = 0; i < 8; i++)
    pending.push(
      await dispatch('certificate-prepare', {
        ...identity,
        bytes: Uint8Array.from([1]),
        signingTimeUnix: 123,
      }),
    );
  await assert.rejects(
    dispatch('certificate-prepare', {
      ...identity,
      bytes: Uint8Array.from([1]),
      signingTimeUnix: 123,
    }),
    /pending signature/,
  );
  assert.equal(state.sessions[8].freed, true);
  state.now = 301_000;
  await assert.rejects(dispatch('certificate-complete', pending[0]), /expired/);
  assert.ok(state.sessions.every((session) => session.freed));
  assert.equal(state.timers.size, 0);
  await dispatch('certificate-clear-all');
});
