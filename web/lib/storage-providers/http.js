import {
  StorageError,
  MAX_FILE_BYTES,
  checkSignal,
  cancelled,
  delay,
  progress,
} from './contracts.js';

export function secureUrl(value, allowedHosts) {
  let url;
  try {
    url = new URL(value);
  } catch {
    throw new StorageError('invalid', 'The storage provider returned an invalid URL.');
  }
  if (
    url.protocol !== 'https:' ||
    url.username ||
    url.password ||
    url.hash ||
    (allowedHosts &&
      !allowedHosts.some((host) =>
        host.startsWith('.') ? url.hostname.endsWith(host) : url.hostname === host,
      ))
  )
    throw new StorageError('invalid', 'The storage provider returned an untrusted URL.');
  return url.href;
}
export function asciiJson(value) {
  return JSON.stringify(value).replace(
    /[\u007f-\uffff]/g,
    (c) => '\\u' + c.charCodeAt(0).toString(16).padStart(4, '0'),
  );
}
function retrySeconds(response) {
  const value = response.headers.get('Retry-After');
  if (!value) return 0;
  const seconds = Number(value);
  return Number.isFinite(seconds)
    ? Math.max(0, seconds)
    : Math.max(0, (Date.parse(value) - Date.now()) / 1000);
}
export async function responseError(response) {
  let data;
  try {
    data = await response.clone().json();
  } catch {}
  const status = response.status,
    raw =
      data?.error?.message ||
      data?.error_description ||
      data?.error_summary ||
      (typeof data?.error === 'string' ? data.error : '');
  const kind = data?.error_summary?.includes('not_found')
    ? 'not_found'
    : data?.error_summary?.includes('insufficient_space')
      ? 'quota'
      : status === 401
        ? 'auth_required'
        : status === 403
          ? 'permission'
          : status === 404
            ? 'not_found'
            : status === 409 || status === 412
              ? 'conflict'
              : status === 429
                ? 'rate_limited'
                : status === 507
                  ? 'quota'
                  : status >= 500
                    ? 'unavailable'
                    : 'request_failed';
  const message =
    kind === 'auth_required'
      ? 'Your storage session expired. Connect again.'
      : kind === 'permission'
        ? 'The provider did not grant permission for this operation.'
        : kind === 'conflict'
          ? 'The file changed or the destination already exists. Refresh and choose a new name or Replace.'
          : kind === 'rate_limited'
            ? 'The storage provider is limiting requests. Try again shortly.'
            : raw
              ? String(raw).slice(0, 400)
              : `Storage request failed (${status}).`;
  return new StorageError(kind, message, {
    status,
    retryAfter: retrySeconds(response),
    details: data,
  });
}
export class HttpClient {
  constructor({ fetchImpl = globalThis.fetch, token = () => null, hosts = [] } = {}) {
    this.fetch = fetchImpl;
    this.token = token;
    this.hosts = hosts;
  }
  async request(
    url,
    {
      method = 'GET',
      headers = {},
      json,
      body,
      signal,
      auth = true,
      retries = 0,
      accept = [],
    } = {},
  ) {
    url = secureUrl(url, auth ? this.hosts : undefined);
    checkSignal(signal);
    const requestHeaders = new Headers(headers);
    if (auth) {
      const token = this.token();
      if (!token)
        throw new StorageError('auth_required', 'Connect to this storage provider first.');
      requestHeaders.set('Authorization', `Bearer ${token}`);
    } else if (requestHeaders.has('Authorization'))
      throw new StorageError(
        'invalid',
        'Preauthenticated transfer URLs must not receive an account token.',
      );
    if (json !== undefined) {
      requestHeaders.set('Content-Type', 'application/json');
      body = JSON.stringify(json);
    }
    for (let attempt = 0; ; attempt++) {
      let response;
      try {
        response = await this.fetch(url, {
          method,
          headers: requestHeaders,
          body,
          signal,
          credentials: 'omit',
          mode: 'cors',
          cache: 'no-store',
          redirect: 'error',
        });
      } catch (error) {
        if (signal?.aborted || error?.name === 'AbortError') throw cancelled();
        if (attempt < retries) {
          await delay(Math.min(4000, 250 * 2 ** attempt), signal);
          continue;
        }
        throw new StorageError('network', 'The storage request could not reach the provider.', {
          cause: error,
        });
      }
      if (response.ok || accept.includes(response.status)) return response;
      const error = await responseError(response);
      if (attempt < retries && (response.status === 429 || response.status >= 500)) {
        await delay(Math.min(30000, Math.max(error.retryAfter * 1000, 250 * 2 ** attempt)), signal);
        continue;
      }
      throw error;
    }
  }
  async json(url, options) {
    const response = await this.request(url, options);
    return response.status === 204 ? null : response.json();
  }
}
export async function readBlob(
  response,
  { signal, onProgress, mimeType, maxBytes = MAX_FILE_BYTES } = {},
) {
  const total = Number(response.headers.get('Content-Length')) || 0;
  if (total > maxBytes)
    throw new StorageError('too_large', 'The selected file exceeds the 512 MB transfer limit.');
  if (!response.body?.getReader) {
    const blob = await response.blob();
    checkSignal(signal);
    if (blob.size > maxBytes)
      throw new StorageError('too_large', 'The selected file is too large.');
    progress(onProgress, blob.size, blob.size);
    return blob;
  }
  const reader = response.body.getReader(),
    chunks = [];
  const abort = () => {
    void reader.cancel().catch(() => {});
  };
  signal?.addEventListener('abort', abort, { once: true });
  let loaded = 0;
  try {
    for (;;) {
      checkSignal(signal);
      const { value, done } = await reader.read();
      checkSignal(signal);
      if (done) break;
      loaded += value.byteLength;
      if (loaded > maxBytes)
        throw new StorageError('too_large', 'The selected file exceeds the transfer limit.');
      chunks.push(value);
      progress(onProgress, loaded, total);
    }
    progress(onProgress, loaded, loaded);
    return new Blob(chunks, {
      type: mimeType || response.headers.get('Content-Type') || 'application/octet-stream',
    });
  } catch (error) {
    void reader.cancel().catch(() => {});
    throw error;
  } finally {
    signal?.removeEventListener('abort', abort);
    reader.releaseLock();
  }
}
