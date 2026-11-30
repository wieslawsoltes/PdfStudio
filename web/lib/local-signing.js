/** Local certificate workspace. Secrets live only in the processing worker and
 * transient import arguments. Public trust/evidence remain in this session; no
 * private key, password, certificate input, or report is written to app storage. */
const MAX_PDF = 128 * 1024 * 1024;
const MAX_IDENTITY = 4 * 1024 * 1024;
const MAX_EVIDENCE_TOTAL = 16 * 1024 * 1024;
const clone = (value) => structuredClone(value);
function binary(value, max, label) {
  const bytes =
    value instanceof Uint8Array
      ? value
      : value instanceof ArrayBuffer
        ? new Uint8Array(value)
        : null;
  if (!bytes || !bytes.length || bytes.length > max)
    throw new Error(`${label} must be nonempty and at most ${Math.round(max / 1024 / 1024)} MiB.`);
  return bytes;
}
function scrub(value) {
  if (value instanceof Uint8Array) value.fill(0);
  else if (value instanceof ArrayBuffer) new Uint8Array(value).fill(0);
}
function abortError() {
  return new DOMException('Certificate operation cancelled.', 'AbortError');
}
function normalizeOptions(value = {}) {
  const mappings = {
    verification_time_unix: 'verificationTimeUnix',
    trusted_roots_der: 'trustedRootsDer',
    intermediates_der: 'intermediatesDer',
    ocsp_responses_der: 'ocspResponsesDer',
    crls_der: 'crlsDer',
    clock_skew_seconds: 'clockSkewSeconds',
    max_evidence_age_seconds: 'maxEvidenceAgeSeconds',
  };
  const result = {};
  for (const [key, item] of Object.entries(value)) result[mappings[key] || key] = item;
  return result;
}
function uniqueBytes(items) {
  const output = [];
  for (const item of items) {
    const value = item instanceof Uint8Array ? item : Uint8Array.from(item);
    if (
      !output.some(
        (known) => known.length === value.length && known.every((b, i) => b === value[i]),
      )
    )
      output.push(value);
  }
  return output.map((bytes) => Array.from(bytes));
}
function endpoint(url) {
  const parsed = new URL(url);
  const local = ['localhost', '127.0.0.1', '[::1]'].includes(parsed.hostname);
  if (
    (parsed.protocol !== 'https:' && !(parsed.protocol === 'http:' && local)) ||
    parsed.username ||
    parsed.password ||
    parsed.hash
  ) {
    throw new Error(
      'Use an HTTPS service URL without embedded credentials or a fragment. Localhost HTTP is supported for local services.',
    );
  }
  return parsed.href;
}
async function boundedResponse(response, limit) {
  if (!response.ok) throw new Error(`Certificate service returned HTTP ${response.status}.`);
  const length = Number(response.headers?.get('content-length'));
  if (Number.isFinite(length) && length > limit)
    throw new Error('Certificate service response exceeds its size limit.');
  if (!response.body?.getReader) {
    const bytes = new Uint8Array(await response.arrayBuffer());
    return binary(bytes, limit, 'Certificate service response');
  }
  const reader = response.body.getReader();
  const chunks = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > limit) {
        await reader.cancel();
        throw new Error('Certificate service response exceeds its size limit.');
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  if (!total) throw new Error('Certificate service returned an empty response.');
  const bytes = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.length;
  }
  return bytes;
}

export class LocalSigningWorkspace {
  #processor;
  #onChange;
  #fetch;
  #now;
  #identityId = null;
  #epoch = 0;
  #controller = null;
  #roots = [];
  #evidence = { certificatesDer: [], ocspResponsesDer: [], crlsDer: [] };
  #state = {
    hasIdentity: false,
    identity: null,
    busy: false,
    operation: '',
    error: '',
    trustedRoots: [],
    evidence: { certificates: 0, ocspResponses: 0, crls: 0, bytes: 0 },
    evidenceFiles: [],
    verification: null,
    lastSignedAt: null,
    lastTimestampAt: null,
    lastOcsp: null,
  };
  constructor({
    processor,
    onChange = () => {},
    fetch: fetcher = globalThis.fetch,
    now = () => Date.now(),
  } = {}) {
    if (!processor?.request)
      throw new Error('A PDF processing worker is required for certificate tools.');
    this.#processor = processor;
    this.#onChange = onChange;
    this.#fetch = fetcher;
    this.#now = now;
  }
  snapshot() {
    return clone(this.#state);
  }
  verificationReport() {
    return clone(this.#state.verification);
  }
  #publish() {
    this.#onChange(this.snapshot());
  }
  #assertCurrent(epoch, signal) {
    if (epoch !== this.#epoch || signal?.aborted) throw abortError();
  }
  async #run(label, work) {
    if (this.#state.busy) throw new Error('Wait for the current certificate operation to finish.');
    const epoch = this.#epoch;
    const controller = new AbortController();
    this.#controller = controller;
    this.#state.busy = true;
    this.#state.operation = label;
    this.#state.error = '';
    this.#publish();
    try {
      return await work(epoch, controller.signal);
    } catch (error) {
      if (epoch === this.#epoch) {
        this.#state.error = error?.message || String(error);
        this.#publish();
      }
      throw error;
    } finally {
      if (epoch === this.#epoch) {
        this.#controller = null;
        this.#state.busy = false;
        this.#state.operation = '';
        this.#publish();
      }
    }
  }
  #validation(input = {}) {
    const options = normalizeOptions(input);
    options.verificationTimeUnix ??= Math.floor(this.#now() / 1000);
    options.trustedRootsDer = uniqueBytes([
      ...(options.trustedRootsDer || []),
      ...this.#roots.map((item) => item.der),
    ]);
    options.intermediatesDer = uniqueBytes([
      ...(options.intermediatesDer || []),
      ...this.#evidence.certificatesDer,
    ]);
    options.ocspResponsesDer = uniqueBytes([
      ...(options.ocspResponsesDer || []),
      ...this.#evidence.ocspResponsesDer,
    ]);
    options.crlsDer = uniqueBytes([...(options.crlsDer || []), ...this.#evidence.crlsDer]);
    return options;
  }
  #evidenceSummary() {
    this.#state.evidence = {
      certificates: this.#evidence.certificatesDer.length,
      ocspResponses: this.#evidence.ocspResponsesDer.length,
      crls: this.#evidence.crlsDer.length,
      bytes: Object.values(this.#evidence)
        .flat()
        .reduce((sum, bytes) => sum + bytes.length, 0),
    };
  }
  async importIdentity(input) {
    try {
      return await this.#run('Importing identity', async (epoch, signal) => {
        let imported;
        try {
          if (input.format === 'pkcs12') binary(input.bytes, MAX_IDENTITY, 'PKCS#12 identity');
          else {
            binary(input.certificateBytes, MAX_IDENTITY, 'Certificate bundle');
            binary(input.privateKeyBytes, MAX_IDENTITY, 'Private key');
          }
          imported = await this.#processor.request('certificate-import', {
            ...input,
            replaceIdentityId: this.#identityId,
          });
          this.#assertCurrent(epoch, signal);
          this.#identityId = imported.identityId;
          this.#state.identity = imported.info;
          this.#state.hasIdentity = true;
          this.#state.verification = null;
          this.#publish();
          return clone(imported.info);
        } catch (error) {
          if (imported?.identityId && imported.identityId !== this.#identityId)
            await this.#processor
              .request('certificate-clear', { identityId: imported.identityId })
              .catch(() => {});
          throw error;
        }
      });
    } finally {
      // Even an early busy-state rejection relinquishes caller-owned secrets.
      scrub(input?.bytes);
      scrub(input?.privateKeyBytes);
      if (input) input.password = '';
    }
  }
  async clear() {
    this.#epoch++;
    this.#controller?.abort();
    this.#controller = null;
    const identityId = this.#identityId;
    this.#identityId = null;
    this.#state.hasIdentity = false;
    this.#state.identity = null;
    this.#state.busy = false;
    this.#state.operation = '';
    this.#state.error = '';
    this.#publish();
    if (identityId) await this.#processor.request('certificate-clear', { identityId });
  }
  async importTrust(bytes) {
    return this.#run('Importing trusted certificate', async (epoch, signal) => {
      const result = await this.#processor.request('certificate-inspect', {
        bytes: binary(bytes, MAX_IDENTITY, 'Trusted certificate'),
      });
      this.#assertCurrent(epoch, signal);
      const next = this.#roots.slice();
      for (const item of result.certificates)
        if (!next.some((known) => known.info.sha256Fingerprint === item.info.sha256Fingerprint))
          next.push({ der: new Uint8Array(item.der), info: item.info });
      if (next.length > 64)
        throw new Error('A trust store can contain at most 64 explicit anchors.');
      this.#roots = next;
      this.#state.trustedRoots = next.map((item) => item.info);
      this.#state.verification = null;
      this.#publish();
      return clone(this.#state.trustedRoots);
    });
  }
  removeTrust(fingerprint) {
    if (this.#state.busy) throw new Error('Wait for the certificate operation to finish.');
    this.#roots = this.#roots.filter((item) => item.info.sha256Fingerprint !== fingerprint);
    this.#state.trustedRoots = this.#roots.map((item) => item.info);
    this.#state.verification = null;
    this.#publish();
  }
  async importEvidence({ kind, bytes, name = '' }) {
    return this.#run('Importing validation evidence', async (epoch, signal) => {
      const input = binary(bytes, MAX_IDENTITY, 'Validation evidence');
      const additions = { certificatesDer: [], ocspResponsesDer: [], crlsDer: [] };
      let info;
      if (kind === 'certificate') {
        const result = await this.#processor.request('certificate-inspect', { bytes: input });
        additions.certificatesDer = result.certificates.map((item) => new Uint8Array(item.der));
        info = {
          kind,
          bytes: input.length,
          entries: result.certificates.length,
          signatureVerified: false,
        };
      } else if (kind === 'crl' || kind === 'ocsp') {
        info = await this.#processor.request('certificate-inspect-evidence', {
          bytes: input,
          kind,
        });
        additions[kind === 'crl' ? 'crlsDer' : 'ocspResponsesDer'] = [input.slice()];
      } else throw new Error('Choose certificate, CRL or OCSP evidence.');
      this.#assertCurrent(epoch, signal);
      const next = {};
      for (const key of Object.keys(additions))
        next[key] = uniqueBytes([...this.#evidence[key], ...additions[key]]).map((item) =>
          Uint8Array.from(item),
        );
      const total = Object.values(next)
        .flat()
        .reduce((sum, item) => sum + item.length, 0);
      if (
        total > MAX_EVIDENCE_TOTAL ||
        next.certificatesDer.length > 64 ||
        next.crlsDer.length > 32 ||
        next.ocspResponsesDer.length > 32
      )
        throw new Error(
          'Validation evidence exceeds the session limit. Remove unused evidence first.',
        );
      this.#evidence = next;
      if (this.#state.evidenceFiles.length >= 128) this.#state.evidenceFiles.shift();
      this.#state.evidenceFiles.push({ ...info, name: String(name).slice(0, 256) });
      this.#evidenceSummary();
      this.#state.verification = null;
      this.#publish();
      return clone(info);
    });
  }
  clearEvidence() {
    if (this.#state.busy) throw new Error('Wait for the certificate operation to finish.');
    this.#evidence = { certificatesDer: [], ocspResponsesDer: [], crlsDer: [] };
    this.#state.evidenceFiles = [];
    this.#evidenceSummary();
    this.#state.verification = null;
    this.#publish();
  }
  async #post(url, body, contentType, responseType, limit, signal) {
    if (typeof this.#fetch !== 'function')
      throw new Error('Certificate service transport is unavailable.');
    const target = endpoint(url);
    const timeout = new AbortController();
    const abort = () => timeout.abort();
    signal?.addEventListener('abort', abort, { once: true });
    if (signal?.aborted) abort();
    const timer = setTimeout(abort, 30_000);
    try {
      const response = await this.#fetch(target, {
        method: 'POST',
        body,
        mode: 'cors',
        credentials: 'omit',
        redirect: 'error',
        referrerPolicy: 'no-referrer',
        headers: { 'Content-Type': contentType, Accept: responseType },
        signal: timeout.signal,
      });
      const type = response.headers?.get('content-type')?.split(';')[0].trim().toLowerCase();
      if (type && type !== responseType && type !== 'application/octet-stream')
        throw new Error(`Certificate service returned ${type}; expected ${responseType}.`);
      return await boundedResponse(response, limit);
    } finally {
      clearTimeout(timer);
      signal?.removeEventListener('abort', abort);
    }
  }
  #signatureOptions(options = {}) {
    const date = new Date(this.#now());
    return {
      fieldName: options.fieldName || `Signature_${date.getTime()}`,
      pageNumber: options.pageNumber || 1,
      rectangle: options.rectangle || [0, 0, 0, 0],
      signerName: options.signerName ?? options.name ?? '',
      reason: options.reason || '',
      location: options.location || '',
      signingDate:
        options.signingDate || `D:${date.toISOString().replace(/[-:T]/g, '').slice(0, 14)}Z`,
      cmsCapacity: options.cmsCapacity || 65536,
    };
  }
  async sign(bytes, options = {}) {
    return this.#run('Signing PDF', async (epoch, signal) => {
      if (!this.#identityId) throw new Error('Import a local signing identity first.');
      const validation = this.#validation(options.validationOptions);
      let reservation;
      try {
        reservation = await this.#processor.request('certificate-prepare', {
          identityId: this.#identityId,
          bytes: binary(bytes, MAX_PDF, 'PDF'),
          options: this.#signatureOptions(options),
          signingTimeUnix: Math.floor(this.#now() / 1000),
        });
        this.#assertCurrent(epoch, signal);
        let cms = reservation.cms;
        if (options.tsaUrl?.trim()) {
          const request = await this.#processor.request('certificate-timestamp-request', {
            cms,
            policy: options.tsaPolicy || '',
          });
          this.#assertCurrent(epoch, signal);
          const response = await this.#post(
            options.tsaUrl.trim(),
            Uint8Array.from(request.der),
            'application/timestamp-query',
            'application/timestamp-reply',
            1024 * 1024,
            signal,
          );
          this.#assertCurrent(epoch, signal);
          ({ cms } = await this.#processor.request('certificate-timestamp-attach', {
            cms,
            request,
            response,
            options: validation,
          }));
        }
        this.#assertCurrent(epoch, signal);
        const result = await this.#processor.request('certificate-complete', {
          signatureId: reservation.signatureId,
          cms,
          options: validation,
        });
        reservation = null;
        this.#assertCurrent(epoch, signal);
        const report = await this.#processor.request('certificate-verify', {
          bytes: result.bytes,
          options: validation,
        });
        this.#assertCurrent(epoch, signal);
        this.#state.verification = report;
        this.#state.lastSignedAt = this.#now();
        this.#publish();
        return { bytes: result.bytes, report };
      } finally {
        if (reservation)
          await this.#processor
            .request('certificate-cancel', { signatureId: reservation.signatureId })
            .catch(() => {});
      }
    });
  }
  async verify(bytes, options = {}) {
    return this.#run('Verifying signatures', async (epoch, signal) => {
      const report = await this.#processor.request('certificate-verify', {
        bytes: binary(bytes, MAX_PDF, 'PDF'),
        options: this.#validation(options),
      });
      this.#assertCurrent(epoch, signal);
      this.#state.verification = report;
      this.#publish();
      return clone(report);
    });
  }
  async embedEvidence(bytes, options = {}) {
    return this.#run('Embedding validation evidence', async (epoch, signal) => {
      const validation = this.#validation(options);
      const evidence = Object.fromEntries(
        Object.entries(this.#evidence).map(([key, values]) => [
          key,
          values.map((item) => Array.from(item)),
        ]),
      );
      const result = await this.#processor.request('certificate-dss', {
        bytes: binary(bytes, MAX_PDF, 'PDF'),
        evidence,
        options: validation,
      });
      this.#assertCurrent(epoch, signal);
      const report = await this.#processor.request('certificate-verify', {
        bytes: result.bytes,
        options: validation,
      });
      this.#assertCurrent(epoch, signal);
      this.#state.verification = report;
      this.#publish();
      return { bytes: result.bytes, report };
    });
  }
  async timestampDocument(bytes, options = {}) {
    return this.#run('Timestamping document', async (epoch, signal) => {
      if (!options.tsaUrl?.trim()) throw new Error('Enter a timestamp authority URL.');
      const validation = this.#validation(options.validationOptions);
      let reservation;
      try {
        reservation = await this.#processor.request('certificate-document-timestamp-prepare', {
          bytes: binary(bytes, MAX_PDF, 'PDF'),
          options: {
            ...this.#signatureOptions(options),
            fieldName: options.fieldName || `Timestamp_${this.#now()}`,
          },
          policy: options.tsaPolicy || '',
        });
        this.#assertCurrent(epoch, signal);
        const response = await this.#post(
          options.tsaUrl.trim(),
          Uint8Array.from(reservation.request.der),
          'application/timestamp-query',
          'application/timestamp-reply',
          1024 * 1024,
          signal,
        );
        this.#assertCurrent(epoch, signal);
        const result = await this.#processor.request('certificate-document-timestamp-complete', {
          signatureId: reservation.signatureId,
          request: reservation.request,
          response,
          options: validation,
        });
        reservation = null;
        this.#assertCurrent(epoch, signal);
        const report = await this.#processor.request('certificate-verify', {
          bytes: result.bytes,
          options: validation,
        });
        this.#assertCurrent(epoch, signal);
        this.#state.verification = report;
        this.#state.lastTimestampAt = this.#now();
        this.#publish();
        return { bytes: result.bytes, report };
      } finally {
        if (reservation)
          await this.#processor
            .request('certificate-cancel', { signatureId: reservation.signatureId })
            .catch(() => {});
      }
    });
  }
  async acquireOcsp(url, options = {}) {
    return this.#run('Checking certificate revocation', async (epoch, signal) => {
      if (!this.#identityId)
        throw new Error('Import an identity with its issuer certificate first.');
      const prepared = await this.#processor.request('certificate-ocsp-prepare', {
        identityId: this.#identityId,
      });
      this.#assertCurrent(epoch, signal);
      const response = await this.#post(
        url,
        Uint8Array.from(prepared.request.der),
        'application/ocsp-request',
        'application/ocsp-response',
        MAX_IDENTITY,
        signal,
      );
      this.#assertCurrent(epoch, signal);
      const report = await this.#processor.request('certificate-ocsp-verify', {
        ...prepared,
        response,
        nonce: Uint8Array.from(prepared.request.nonce),
        options: this.#validation(options),
      });
      this.#assertCurrent(epoch, signal);
      this.#state.lastOcsp = report;
      if (report.status === 'good' || report.status === 'revoked') {
        const next = uniqueBytes([...this.#evidence.ocspResponsesDer, response]).map((item) =>
          Uint8Array.from(item),
        );
        const total =
          this.#state.evidence.bytes -
          this.#evidence.ocspResponsesDer.reduce((n, b) => n + b.length, 0) +
          next.reduce((n, b) => n + b.length, 0);
        if (next.length > 32 || total > MAX_EVIDENCE_TOTAL)
          throw new Error('Remove unused validation evidence before fetching another response.');
        this.#evidence.ocspResponsesDer = next;
        this.#evidenceSummary();
      }
      this.#publish();
      return clone(report);
    });
  }
}
