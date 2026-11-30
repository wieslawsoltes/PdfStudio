import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile, mkdtemp, writeFile, rm } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';
import { execFileSync } from 'node:child_process';
import { PDFDocument } from 'pdf-lib';
import { createCertificateDispatcher } from '../web/lib/certificate-worker.js';
import { LocalSigningWorkspace } from '../web/lib/local-signing.js';

const root = fileURLToPath(new URL('..', import.meta.url));
const engineDir = resolve(root, process.env.PDF_STUDIO_ENGINE_DIR || 'dist/engine');
const artifact = join(engineDir, 'pdf_studio_wasm_bg.wasm');
const fixtureDir = join(root, 'crates/pdf-studio-signing/tests/fixtures');
const fixture = async (name) => new Uint8Array(await readFile(join(fixtureDir, name)));
const TIME = 1795996800;
if (!existsSync(artifact)) {
  const reason = 'Build dist/engine to run real certificate Wasm integration.';
  if (process.env.PDF_STUDIO_REQUIRE_WASM === '1') throw new Error(reason);
  test('actual certificate Wasm integration', { skip: reason }, () => {});
} else {
  const engine = await import(pathToFileURL(join(engineDir, 'pdf_studio_wasm.js')));
  engine.initSync({ module: await readFile(artifact) });
  const rootDer = await fixture('root.der');
  const options = { verificationTimeUnix: TIME, trustedRootsDer: [Array.from(rootDer)] };
  async function pdf() {
    const doc = await PDFDocument.create();
    doc.addPage([612, 792]).drawText('Cryptographic PDF fixture');
    return doc.save({ useObjectStreams: true });
  }
  const processor = () => {
    const dispatch = createCertificateDispatcher(engine);
    return {
      request: (operation, data) => dispatch(operation, structuredClone(data)),
      dispose: () => dispatch('certificate-clear-all'),
    };
  };

  test('actual Wasm imports modern PFX, signs PDF, verifies explicit trust and survives DSS append', async () => {
    const transport = processor();
    const workspace = new LocalSigningWorkspace({ processor: transport, now: () => TIME * 1000 });
    try {
      await workspace.importIdentity({
        format: 'pkcs12',
        bytes: await fixture('identity.p12'),
        password: 'fixture-password',
      });
      await workspace.importTrust(await fixture('root.pem'));
      const original = await pdf();
      const signed = await workspace.sign(original, { reason: 'Wasm integration' });
      assert.deepEqual(signed.bytes.slice(0, original.length), original);
      assert.equal(signed.report.signatures[0].cms.signers[0].integrity.status, 'valid');
      assert.equal(signed.report.signatures[0].cms.signers[0].trust.trusted, true);
      assert.equal(signed.report.signatures[0].cms.signers[0].revocation.status, 'notChecked');
      await workspace.importEvidence({ kind: 'crl', bytes: await fixture('good-crl.der') });
      const archived = await workspace.embedEvidence(signed.bytes);
      assert.deepEqual(archived.bytes.slice(0, signed.bytes.length), signed.bytes);
      assert.equal(archived.report.signatures[0].cms.signers[0].revocation.status, 'good');
      assert.equal(archived.report.signatures[0].coversCurrentDocument, false);
      assert.equal(archived.report.embeddedEvidence.crls, 1);
      await workspace.clear();
      await assert.rejects(workspace.sign(original), /Import a local signing identity/);
    } finally {
      await transport.dispose();
    }
  });

  test('actual Wasm supports combined encrypted PEM and both ECC curves; tampering fails', async () => {
    for (const kind of ['ec256', 'ec384']) {
      const transport = processor();
      const workspace = new LocalSigningWorkspace({ processor: transport, now: () => TIME * 1000 });
      try {
        const pieces = [
          await fixture(`${kind}-key.pem`),
          await fixture(`${kind}.pem`),
          await fixture('root.pem'),
        ];
        const combined = new Uint8Array(pieces.reduce((n, p) => n + p.length, 0));
        let offset = 0;
        for (const piece of pieces) {
          combined.set(piece, offset);
          offset += piece.length;
        }
        await workspace.importIdentity({
          format: 'pem',
          certificateBytes: combined,
          privateKeyBytes: combined,
          password: '',
        });
        assert.ok(combined.every((b) => b === 0));
        const signed = await workspace.sign(await pdf(), { validationOptions: options });
        assert.equal(signed.report.signatures[0].cms.signers[0].integrity.status, 'valid');
        assert.equal(signed.report.signatures[0].cms.signers[0].trust.trusted, true);
        const untrusted = await workspace.verify(signed.bytes, { verificationTimeUnix: TIME });
        assert.equal(untrusted.signatures[0].cms.signers[0].trust.trusted, false);
        const changed = signed.bytes.slice();
        // Change a byte inside the first signed revision's PDF header while
        // leaving the document parseable, rather than merely damaging the ASN.1.
        changed[7] = changed[7] === 55 ? 54 : 55;
        const bad = await workspace.verify(changed, options);
        assert.equal(bad.signatures[0].cms.signers[0].integrity.status, 'invalid');
      } finally {
        await transport.dispose();
      }
    }
    const certs = new Uint8Array([...(await fixture('rsa.pem')), ...(await fixture('root.pem'))]);
    const identity = engine.PdfSigningIdentity.importPem(
      certs,
      await fixture('encrypted-key.pem'),
      'fixture-password',
    );
    assert.equal(JSON.parse(identity.info()).algorithm, 'rsaSha256');
    identity.clear();
    identity.free();
  });

  test('actual Wasm creates an explicitly unsigned working copy of a real certificate-signed PDF', async () => {
    const transport = processor();
    const workspace = new LocalSigningWorkspace({ processor: transport, now: () => TIME * 1000 });
    let guarded, working, reopened;
    try {
      await workspace.importIdentity({
        format: 'pkcs12',
        bytes: await fixture('identity.p12'),
        password: 'fixture-password',
      });
      const signed = await workspace.sign(await pdf());
      const preserved = signed.bytes.slice();
      const remove = JSON.stringify([
        { type: 'production', command: { type: 'remove_signatures' } },
      ]);
      guarded = new engine.PdfEditorSession(signed.bytes, '{}');
      assert.throws(() => guarded.apply(remove), /signature/i);
      working = new engine.PdfEditorSession(
        signed.bytes,
        JSON.stringify({ allow_invalidate_signatures: true }),
      );
      working.apply(remove);
      const bytes = working.save();
      reopened = new engine.PdfEditorSession(bytes, '{}');
      assert.equal(JSON.parse(reopened.inspect()).has_signatures, false);
      assert.equal(
        JSON.parse(engine.verifyPdfSignatures(bytes, JSON.stringify(options))).signatures.length,
        0,
      );
      assert.equal((await PDFDocument.load(bytes)).getPageCount(), 1);
      assert.deepEqual(signed.bytes, preserved);
      assert.equal(
        (await workspace.verify(preserved)).signatures[0].cms.signers[0].integrity.status,
        'valid',
      );
    } finally {
      guarded?.free();
      working?.free();
      reopened?.free();
      await transport.dispose();
    }
  });

  test('actual Wasm rejects wrong passwords and consumes failed completion reservations', async () => {
    const identityBytes = await fixture('identity.p12');
    assert.throws(
      () => engine.PdfSigningIdentity.importPkcs12(identityBytes, 'wrong'),
      /password|MAC/i,
    );
    assert.throws(() => engine.PdfSigningIdentity.importPkcs12(new Uint8Array([1, 2]), 'wrong'));
    const identity = engine.PdfSigningIdentity.importPkcs12(
      await fixture('identity.p12'),
      'fixture-password',
    );
    const first = new engine.PdfSigningSession(await pdf(), '{}');
    const cms = first.signCms(identity, TIME);
    first.cancel();
    first.free();
    const different = new engine.PdfSigningSession(
      await pdf(),
      JSON.stringify({ reason: 'Different PDF reservation' }),
    );
    assert.throws(
      () => different.completeVerified(cms, JSON.stringify(options)),
      /does not verify/,
    );
    assert.throws(
      () => different.completeVerified(cms, JSON.stringify(options)),
      /completed|cancelled/,
    );
    different.free();
    identity.clear();
    identity.free();
  });

  test('actual Wasm timestamp workflow verifies a local OpenSSL TSA response and document timestamp', async (t) => {
    try {
      execFileSync('openssl', ['version'], { stdio: 'ignore' });
    } catch {
      t.skip('OpenSSL fixture authority is unavailable');
      return;
    }
    const dir = await mkdtemp(join(tmpdir(), 'pdfstudio-wasm-tsa-'));
    const transport = processor();
    const now = Math.floor(Date.now() / 1000);
    for (const name of ['tsa.pem', 'tsa-key.pem', 'root.pem', 'tsa.cnf'])
      await writeFile(join(dir, name), await fixture(name));
    await writeFile(join(dir, 'tsa-serial'), '01\n');
    const workspace = new LocalSigningWorkspace({
      processor: transport,
      now: () => now * 1000,
      fetch: async (_url, request) => {
        assert.equal(request.headers['Content-Type'], 'application/timestamp-query');
        await writeFile(join(dir, 'request.der'), request.body);
        execFileSync(
          'openssl',
          [
            'ts',
            '-reply',
            '-config',
            'tsa.cnf',
            '-queryfile',
            'request.der',
            '-out',
            'response.der',
          ],
          { cwd: dir, stdio: 'ignore' },
        );
        return new Response(await readFile(join(dir, 'response.der')), {
          headers: { 'Content-Type': 'application/timestamp-reply' },
        });
      },
    });
    try {
      await workspace.importIdentity({
        format: 'pkcs12',
        bytes: await fixture('identity.p12'),
        password: 'fixture-password',
      });
      await workspace.importTrust(await fixture('root.pem'));
      const signed = await workspace.sign(await pdf(), {
        tsaUrl: 'https://local-fixture.invalid/tsa',
      });
      const token = signed.report.signatures[0].cms.signers[0].timestamps[0];
      assert.equal(token.status, 'valid');
      assert.equal(token.binding.status, 'valid');
      const timestamped = await workspace.timestampDocument(signed.bytes, {
        tsaUrl: 'https://local-fixture.invalid/tsa',
      });
      assert.deepEqual(timestamped.bytes.slice(0, signed.bytes.length), signed.bytes);
      assert.equal(timestamped.report.signatures.at(-1).timestamp.status, 'valid');
    } finally {
      await transport.dispose();
      await rm(dir, { recursive: true, force: true });
    }
  });
}
