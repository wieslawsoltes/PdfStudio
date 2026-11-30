import test from 'node:test';
import assert from 'node:assert/strict';
import { LocalSigningWorkspace } from '../web/lib/local-signing.js';

const pdf = () => new TextEncoder().encode('%PDF-1.7 fixture');
const info = {
  algorithm: 'rsaSha256',
  certificate: { subject: 'Public signer', sha256Fingerprint: 'SIGNER' },
  certificateChain: [{ subject: 'Embedded root', sha256Fingerprint: 'EMBEDDED' }],
};
function setup(overrides = {}) {
  const calls = [];
  const processor = {
    async request(operation, data = {}) {
      calls.push({ operation, data: structuredClone(data) });
      if (overrides.request) {
        const result = await overrides.request(operation, data);
        if (result !== undefined) return result;
      }
      switch (operation) {
        case 'certificate-import':
          return { identityId: 'memory-only-identity', info };
        case 'certificate-clear':
          return { cleared: true };
        case 'certificate-prepare':
          return { signatureId: 'reservation', cms: new Uint8Array([48, 1, 0]) };
        case 'certificate-complete':
          return { bytes: pdf() };
        case 'certificate-cancel':
          return { cancelled: true };
        case 'certificate-verify':
          return { signatures: [], documentBytes: data.bytes.length };
        case 'certificate-inspect':
          return {
            certificates: [
              {
                der: new Uint8Array([1, 2, 3]),
                info: { subject: 'Explicit root', sha256Fingerprint: 'ROOT' },
              },
            ],
          };
        case 'certificate-inspect-evidence':
          return {
            kind: data.kind,
            sha256: 'EVIDENCE',
            bytes: data.bytes.length,
            signatureVerified: false,
          };
        case 'certificate-timestamp-request':
          return { der: [48, 1, 0], nonce: [1, 2], sha256Imprint: Array(32).fill(1) };
        case 'certificate-timestamp-attach':
          return { cms: new Uint8Array([48, 1, 2]) };
        default:
          throw new Error(operation);
      }
    },
  };
  const snapshots = [];
  const workspace = new LocalSigningWorkspace({
    processor,
    now: () => 1795996800000,
    onChange: (state) => snapshots.push(state),
    fetch: overrides.fetch,
  });
  return { workspace, calls, snapshots };
}
async function load(workspace) {
  const source = {
    format: 'pkcs12',
    bytes: new TextEncoder().encode('TEST PRIVATE KEY BYTES'),
    password: 'TEST_SECRET_PASSWORD',
  };
  await workspace.importIdentity(source);
  assert.ok(source.bytes.every((byte) => byte === 0));
  assert.equal(source.password, '');
}

test('public snapshots exclude identity handles, key bytes and passwords; embedded roots are not trusted', async () => {
  const { workspace, snapshots, calls } = setup();
  await load(workspace);
  assert.equal(workspace.snapshot().hasIdentity, true);
  assert.equal(workspace.snapshot().trustedRoots.length, 0);
  const serialized = JSON.stringify(snapshots);
  for (const secret of ['memory-only-identity', 'TEST PRIVATE KEY BYTES', 'TEST_SECRET_PASSWORD'])
    assert.equal(serialized.includes(secret), false);
  const copy = workspace.snapshot();
  copy.identity.certificate.subject = 'Changed copy';
  assert.equal(workspace.snapshot().identity.certificate.subject, 'Public signer');
  await workspace.clear();
  assert.equal(workspace.snapshot().hasIdentity, false);
  assert.equal(calls.at(-1).operation, 'certificate-clear');
});

test('validation merges explicit roots/evidence and normalizes native snake_case without auto trust', async () => {
  const { workspace, calls } = setup();
  await load(workspace);
  await workspace.importTrust(new Uint8Array([1]));
  await workspace.importEvidence({
    kind: 'crl',
    bytes: new Uint8Array([2, 3]),
    name: 'issuer.crl',
  });
  await workspace.verify(pdf(), { verification_time_unix: 1234, trusted_roots_der: [] });
  const options = calls.at(-1).data.options;
  assert.equal(options.verificationTimeUnix, 1234);
  assert.deepEqual(options.trustedRootsDer, [[1, 2, 3]]);
  assert.deepEqual(options.crlsDer, [[2, 3]]);
  assert.equal(options.verification_time_unix, undefined);
  assert.equal(workspace.snapshot().evidenceFiles[0].signatureVerified, false);
  workspace.removeTrust('ROOT');
  workspace.clearEvidence();
  assert.equal(workspace.snapshot().trustedRoots.length, 0);
  assert.equal(workspace.snapshot().evidence.bytes, 0);
});

test('sign completes, verifies output, returns bytes and never changes caller PDF', async () => {
  const { workspace, calls } = setup();
  await load(workspace);
  const input = pdf();
  const before = input.slice();
  const result = await workspace.sign(input, {
    name: 'Signer',
    reason: 'Reviewed',
    location: 'Office',
  });
  assert.ok(result.bytes instanceof Uint8Array);
  assert.deepEqual(input, before);
  const prepare = calls.find((call) => call.operation === 'certificate-prepare');
  assert.equal(prepare.data.options.signerName, 'Signer');
  assert.equal(prepare.data.options.reason, 'Reviewed');
  assert.equal(prepare.data.options.signingDate, 'D:20261130000000Z');
  assert.deepEqual(
    calls.slice(-2).map((call) => call.operation),
    ['certificate-complete', 'certificate-verify'],
  );
});

test('clearing during a TSA request aborts transport, cancels the reservation and publishes no signed output', async () => {
  let started;
  const entered = new Promise((resolve) => {
    started = resolve;
  });
  const { workspace, calls } = setup({
    fetch: async (_url, request) => {
      started(request);
      return new Promise((_resolve, reject) =>
        request.signal.addEventListener(
          'abort',
          () => reject(new DOMException('Aborted', 'AbortError')),
          { once: true },
        ),
      );
    },
  });
  await load(workspace);
  const signing = workspace.sign(pdf(), { tsaUrl: 'https://tsa.example.test/timestamp' });
  const rejected = assert.rejects(signing, { name: 'AbortError' });
  const request = await entered;
  assert.equal(request.credentials, 'omit');
  assert.equal(request.redirect, 'error');
  assert.equal(request.referrerPolicy, 'no-referrer');
  await workspace.clear();
  await rejected;
  assert.equal(workspace.snapshot().lastSignedAt, null);
  assert.equal(
    calls.some((call) => call.operation === 'certificate-complete'),
    false,
  );
  assert.ok(calls.some((call) => call.operation === 'certificate-cancel'));
});

test('untrusted transport URLs and oversized TSA responses fail transactionally', async () => {
  let fetches = 0;
  const { workspace, calls } = setup({
    fetch: async () => {
      fetches++;
      return new Response(new Uint8Array([1]), {
        headers: {
          'Content-Type': 'application/timestamp-reply',
          'Content-Length': String(2 * 1024 * 1024),
        },
      });
    },
  });
  await load(workspace);
  await assert.rejects(
    workspace.sign(pdf(), { tsaUrl: 'http://remote.example.test/tsa' }),
    /HTTPS/,
  );
  assert.equal(fetches, 0);
  await assert.rejects(
    workspace.sign(pdf(), { tsaUrl: 'https://tsa.example.test/tsa' }),
    /size limit/,
  );
  assert.equal(
    calls.some((call) => call.operation === 'certificate-complete'),
    false,
  );
  assert.equal(calls.filter((call) => call.operation === 'certificate-cancel').length, 2);
});

test('a late identity import is released after the workspace has been cleared', async () => {
  let complete;
  const { workspace, calls } = setup({
    request: async (operation) =>
      operation === 'certificate-import'
        ? new Promise((resolve) => {
            complete = resolve;
          })
        : undefined,
  });
  const input = { format: 'pkcs12', bytes: new Uint8Array([9, 8]), password: 'temporary' };
  const pending = workspace.importIdentity(input);
  const rejected = assert.rejects(pending, { name: 'AbortError' });
  await workspace.clear();
  complete({ identityId: 'late-identity', info });
  await rejected;
  assert.ok(
    calls.some(
      (call) => call.operation === 'certificate-clear' && call.data.identityId === 'late-identity',
    ),
  );
  assert.ok(input.bytes.every((value) => value === 0));
  assert.equal(input.password, '');
  assert.equal(workspace.snapshot().hasIdentity, false);
});

test('an import rejected while busy still scrubs its caller-owned secrets', async () => {
  let complete;
  const { workspace } = setup({
    request: async (operation) =>
      operation === 'certificate-verify'
        ? new Promise((resolve) => {
            complete = resolve;
          })
        : undefined,
  });
  const pending = workspace.verify(pdf());
  const input = { format: 'pkcs12', bytes: new Uint8Array([9, 8]), password: 'rejected-secret' };
  await assert.rejects(workspace.importIdentity(input), /current certificate operation/);
  assert.deepEqual(input.bytes, new Uint8Array(2));
  assert.equal(input.password, '');
  complete({ signatures: [] });
  await pending;
});
