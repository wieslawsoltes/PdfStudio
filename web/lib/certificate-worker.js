/** Worker-owned local certificate identities and immutable signing reservations.
 * No network, storage, DOM, logs or postMessage here. All binary secrets are
 * consumed on import and cleared in finally; snapshots contain public metadata. */
const PDF_LIMIT = 128 * 1024 * 1024;
const IDENTITY_LIMIT = 4 * 1024 * 1024;
const CMS_LIMIT = 1024 * 1024;
const RESERVATION_TTL = 5 * 60 * 1000;
const encode = (value) =>
  JSON.stringify(value, (_key, item) => (item instanceof Uint8Array ? Array.from(item) : item));
const decode = (value) => (typeof value === 'string' ? JSON.parse(value) : value);
function bytes(value, limit, label) {
  const data =
    value instanceof Uint8Array
      ? value
      : value instanceof ArrayBuffer
        ? new Uint8Array(value)
        : null;
  if (!data || !data.byteLength || data.byteLength > limit)
    throw new Error(`${label} exceeds its supported size or is empty.`);
  return data;
}
function dispose(value) {
  try {
    value?.clear?.();
    value?.cancel?.();
  } finally {
    value?.free?.();
  }
}
function scrub(value) {
  if (value instanceof Uint8Array) value.fill(0);
  else if (value instanceof ArrayBuffer) new Uint8Array(value).fill(0);
}

export function createCertificateDispatcher(
  engine,
  {
    now = () => Date.now(),
    randomId = () => globalThis.crypto.randomUUID(),
    schedule = (callback, delay) => setTimeout(callback, delay),
    cancelSchedule = (timer) => clearTimeout(timer),
  } = {},
) {
  const identities = new Map();
  const reservations = new Map();
  function removeReservation(id) {
    const item = reservations.get(id);
    if (!item) return;
    reservations.delete(id);
    cancelSchedule(item.timer);
    dispose(item.session);
  }
  function removeIdentity(id) {
    const identity = identities.get(id);
    identities.delete(id);
    for (const [key, item] of reservations) if (item.identityId === id) removeReservation(key);
    dispose(identity);
  }
  function expire() {
    for (const [id, item] of reservations) if (item.expires <= now()) removeReservation(id);
  }
  function identity(id) {
    const value = identities.get(id);
    if (!value) throw new Error('The local signing identity is unavailable. Import it again.');
    return value;
  }
  function reserve(session, identityId = null, kind = 'signature') {
    if (reservations.size >= 8)
      throw new Error('Finish or cancel a pending signature before starting another.');
    const id = randomId();
    const item = { session, identityId, kind, expires: now() + RESERVATION_TTL, timer: null };
    item.timer = schedule(() => removeReservation(id), RESERVATION_TTL);
    item.timer?.unref?.();
    reservations.set(id, item);
    return id;
  }
  function take(id, kind) {
    const item = reservations.get(id);
    if (!item || item.kind !== kind)
      throw new Error('The signing reservation expired, was cancelled, or has already completed.');
    reservations.delete(id);
    cancelSchedule(item.timer);
    return item.session;
  }
  return async function dispatch(operation, data = {}) {
    expire();
    switch (operation) {
      case 'certificate-import': {
        let imported;
        try {
          if (identities.size >= 4 && !identities.has(data.replaceIdentityId))
            throw new Error('Remove an unused signing identity before importing another.');
          if (
            typeof data.password !== 'undefined' &&
            (typeof data.password !== 'string' || data.password.length > 1024)
          )
            throw new Error('Invalid identity password.');
          switch (data.format) {
            case 'pkcs12':
              imported = engine.PdfSigningIdentity.importPkcs12(
                bytes(data.bytes, IDENTITY_LIMIT, 'PKCS#12 identity'),
                data.password || '',
              );
              break;
            case 'pem':
              imported = engine.PdfSigningIdentity.importPem(
                bytes(data.certificateBytes, IDENTITY_LIMIT, 'Certificate PEM'),
                bytes(data.privateKeyBytes, IDENTITY_LIMIT, 'Private key PEM'),
                data.password || '',
              );
              break;
            case 'der': {
              const chain = decode(
                engine.inspectCertificateBundle(
                  bytes(data.certificateBytes, IDENTITY_LIMIT, 'Certificate bundle'),
                ),
              ).map((item) => item.der);
              imported = engine.PdfSigningIdentity.importDer(
                encode(chain),
                bytes(data.privateKeyBytes, 64 * 1024, 'PKCS#8 key'),
              );
              break;
            }
            default:
              throw new Error('Choose a PKCS#12, PEM or DER signing identity.');
          }
          const info = decode(imported.info());
          const identityId = randomId();
          identities.set(identityId, imported);
          imported = null;
          if (data.replaceIdentityId) removeIdentity(data.replaceIdentityId);
          return { identityId, info };
        } finally {
          dispose(imported);
          scrub(data.bytes);
          scrub(data.privateKeyBytes);
          data.password = '';
        }
      }
      case 'certificate-clear':
        removeIdentity(data.identityId);
        return { cleared: true };
      case 'certificate-clear-all': {
        for (const id of Array.from(reservations.keys())) removeReservation(id);
        for (const id of Array.from(identities.keys())) removeIdentity(id);
        return { cleared: true };
      }
      case 'certificate-info':
        return { info: decode(identity(data.identityId).info()) };
      case 'certificate-inspect':
        return {
          certificates: decode(
            engine.inspectCertificateBundle(
              bytes(data.bytes, IDENTITY_LIMIT, 'Certificate bundle'),
            ),
          ).map((item) => ({ ...item, der: Uint8Array.from(item.der) })),
        };
      case 'certificate-inspect-evidence':
        return decode(
          engine.inspectRevocationEvidence(
            bytes(data.bytes, IDENTITY_LIMIT, 'Revocation evidence'),
            data.kind,
          ),
        );
      case 'certificate-prepare': {
        const signer = identity(data.identityId);
        let session = new engine.PdfSigningSession(
          bytes(data.bytes, PDF_LIMIT, 'PDF'),
          encode(data.options || {}),
        );
        try {
          const cms = session.signCms(signer, data.signingTimeUnix);
          const certificateChainDer = decode(signer.certificateChain()).map((der) =>
            Uint8Array.from(der),
          );
          const signatureId = reserve(session, data.identityId);
          session = null;
          return { signatureId, cms, certificateChainDer };
        } finally {
          dispose(session);
        }
      }
      case 'certificate-complete': {
        const session = take(data.signatureId, 'signature');
        try {
          return {
            bytes: session.completeVerified(
              bytes(data.cms, CMS_LIMIT, 'CMS signature'),
              encode(data.options || {}),
            ),
          };
        } finally {
          dispose(session);
        }
      }
      case 'certificate-cancel':
        removeReservation(data.signatureId);
        return { cancelled: true };
      case 'certificate-timestamp-request':
        return decode(
          engine.createSignatureTimestampRequest(
            bytes(data.cms, CMS_LIMIT, 'CMS signature'),
            data.policy || '',
          ),
        );
      case 'certificate-timestamp-attach':
        return {
          cms: engine.attachSignatureTimestamp(
            bytes(data.cms, CMS_LIMIT, 'CMS signature'),
            encode(data.request),
            bytes(data.response, CMS_LIMIT, 'Timestamp response'),
            encode(data.options || {}),
          ),
        };
      case 'certificate-document-timestamp-prepare': {
        let session = engine.PdfSigningSession.documentTimestamp(
          bytes(data.bytes, PDF_LIMIT, 'PDF'),
          encode(data.options || {}),
        );
        try {
          const request = decode(
            engine.createDocumentTimestampRequest(session.digest(), data.policy || ''),
          );
          const signatureId = reserve(session, null, 'timestamp');
          session = null;
          return { signatureId, request };
        } finally {
          dispose(session);
        }
      }
      case 'certificate-document-timestamp-complete': {
        const session = take(data.signatureId, 'timestamp');
        try {
          return {
            bytes: session.completeTimestamp(
              encode(data.request),
              bytes(data.response, CMS_LIMIT, 'Timestamp response'),
              encode(data.options || {}),
            ),
          };
        } finally {
          dispose(session);
        }
      }
      case 'certificate-verify':
        return decode(
          engine.verifyPdfSignatures(
            bytes(data.bytes, PDF_LIMIT, 'PDF'),
            encode(data.options || {}),
          ),
        );
      case 'certificate-dss':
        return {
          bytes: engine.embedPdfValidationEvidence(
            bytes(data.bytes, PDF_LIMIT, 'PDF'),
            encode(data.evidence || {}),
            encode(data.options || {}),
          ),
        };
      case 'certificate-ocsp-prepare': {
        const chain = decode(identity(data.identityId).certificateChain()).map((der) =>
          Uint8Array.from(der),
        );
        const certificate = chain[0];
        for (const issuer of chain.slice(1)) {
          try {
            return {
              certificate,
              issuer,
              request: decode(engine.createOcspRequest(certificate, issuer)),
            };
          } catch {
            /* Try the next cryptographically checked issuer. */
          }
        }
        throw new Error('The identity needs its issuing CA certificate to request OCSP status.');
      }
      case 'certificate-ocsp-verify':
        return decode(
          engine.verifyOcspEvidence(
            bytes(data.certificate, 256 * 1024, 'Certificate'),
            bytes(data.issuer, 256 * 1024, 'Issuer'),
            bytes(data.response, IDENTITY_LIMIT, 'OCSP response'),
            data.nonce || new Uint8Array(),
            encode(data.options || {}),
          ),
        );
      default:
        throw new Error(`Unknown certificate operation: ${operation}`);
    }
  };
}
