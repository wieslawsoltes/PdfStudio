import {
  ROOT,
  capabilities,
  itemMetadata,
  validateName,
  validateBlob,
  validateMime,
  requireReplacement,
  assertRevision,
  conflict,
  StorageError,
  checkSignal,
  progress,
  delay,
} from './contracts.js';
import { HttpClient, readBlob, secureUrl } from './http.js';
const API = 'https://www.googleapis.com/drive/v3',
  UPLOAD = 'https://www.googleapis.com/upload/drive/v3',
  FOLDER = 'application/vnd.google-apps.folder';
const FIELDS = 'id,name,mimeType,size,modifiedTime,version,parents,webViewLink';
const quote = (value) => String(value).replace(/\\/g, '\\\\').replace(/'/g, "\\'");
const chunkSize = 8 * 1024 * 1024;
function metadata(file) {
  return itemMetadata({
    providerId: 'google-drive',
    id: file.id,
    name: file.name,
    kind: file.mimeType === FOLDER ? 'folder' : 'file',
    mimeType: file.mimeType,
    size: file.size,
    modifiedTime: file.modifiedTime,
    revision: file.version,
    parentId: file.parents?.[0] || ROOT,
    webUrl: file.webViewLink,
  });
}
export class GoogleDriveProvider {
  constructor({ auth, fetchImpl }) {
    this.id = 'google-drive';
    this.label = 'Google Drive';
    this.mode = 'cloud';
    this.auth = auth;
    this.http = new HttpClient({
      fetchImpl,
      token: () => auth.token(this.id),
      hosts: ['www.googleapis.com'],
    });
    this.etags = new Map();
    this.capabilities = capabilities({
      list: true,
      search: true,
      read: true,
      write: true,
      createFolder: true,
      rename: true,
      move: true,
      delete: true,
      resumableUpload: true,
    });
    this.message =
      'Full Drive access requires your registered OAuth web application. Version checks detect stale saves; Drive resumable updates do not provide an atomic compare-and-swap guarantee.';
  }
  get connected() {
    return this.auth.connected(this.id);
  }
  root() {
    return { id: ROOT, name: 'My Drive' };
  }
  async list({ parentId = ROOT, query = '', cursor = null, signal } = {}) {
    const url = new URL(`${API}/files`);
    url.searchParams.set(
      'q',
      `trashed = false and '${quote(parentId)}' in parents${query ? ` and name contains '${quote(query)}'` : ''}`,
    );
    url.searchParams.set('fields', `nextPageToken,files(${FIELDS})`);
    url.searchParams.set('pageSize', '100');
    url.searchParams.set('orderBy', 'folder,name');
    url.searchParams.set('spaces', 'drive');
    if (cursor) url.searchParams.set('pageToken', cursor);
    const data = await this.http.json(url.href, { signal, retries: 2 });
    return { items: (data.files || []).map(metadata), cursor: data.nextPageToken || null };
  }
  async metadata(id, { signal } = {}) {
    const response = await this.http.request(
      `${API}/files/${encodeURIComponent(id)}?fields=${encodeURIComponent(FIELDS)}`,
      { signal, retries: 2 },
    );
    const etag = response.headers.get('ETag');
    if (etag) this.etags.set(id, etag);
    return metadata(await response.json());
  }
  async read(id, options = {}) {
    const item = await this.metadata(id, options);
    if (item.kind === 'folder') throw new StorageError('invalid', 'Choose a file to open.');
    const native = item.mimeType.startsWith('application/vnd.google-apps.');
    const url = native
      ? `${API}/files/${encodeURIComponent(id)}/export?mimeType=application%2Fpdf`
      : `${API}/files/${encodeURIComponent(id)}?alt=media`;
    const response = await this.http.request(url, { signal: options.signal, retries: 2 });
    return readBlob(response, { ...options, mimeType: native ? 'application/pdf' : item.mimeType });
  }
  async check(id, expected, signal) {
    const item = await this.metadata(id, { signal });
    assertRevision(item, expected);
    return item;
  }
  async matching(parentId, name, signal) {
    const url = new URL(`${API}/files`);
    url.searchParams.set(
      'q',
      `trashed = false and '${quote(parentId)}' in parents and name = '${quote(name)}'`,
    );
    url.searchParams.set('fields', `files(${FIELDS})`);
    const data = await this.http.json(url.href, { signal, retries: 2 });
    return (data.files || []).map(metadata);
  }
  async write(blob, options = {}) {
    validateBlob(blob);
    validateName(options.name);
    const mimeType = validateMime(options.mimeType || blob.type || 'application/octet-stream');
    requireReplacement(options);
    checkSignal(options.signal);
    let existing = options.existingId
      ? await this.check(options.existingId, options.expectedRevision, options.signal)
      : null;
    if (!existing) {
      const matches = await this.matching(options.parentId || ROOT, options.name, options.signal);
      if (matches.length) {
        if (options.conflictBehavior !== 'replace' || matches.length !== 1) throw conflict();
        existing = matches[0];
      }
    }
    if (existing?.kind === 'folder') throw conflict('A folder occupies the requested file name.');
    const file = {
      name: existing?.name || options.name,
      mimeType,
      ...(!existing ? { parents: [options.parentId || ROOT] } : {}),
    };
    const suffix = existing ? `/${encodeURIComponent(existing.id)}` : '',
      method = existing ? 'PATCH' : 'POST',
      headers = {};
    const etag = existing && this.etags.get(existing.id);
    if (etag) headers['If-Match'] = etag;
    if (blob.size <= chunkSize) {
      const boundary = `pdfstudio_${crypto.randomUUID()}`,
        body = new Blob([
          `--${boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n${JSON.stringify(file)}\r\n--${boundary}\r\nContent-Type: ${file.mimeType}\r\n\r\n`,
          blob,
          `\r\n--${boundary}--`,
        ]);
      headers['Content-Type'] = `multipart/related; boundary=${boundary}`;
      const data = await this.http.json(
        `${UPLOAD}/files${suffix}?uploadType=multipart&fields=${encodeURIComponent(FIELDS)}`,
        { method, headers, body, signal: options.signal },
      );
      progress(options.onProgress, blob.size, blob.size);
      return metadata(data);
    }
    const start = await this.http.request(
      `${UPLOAD}/files${suffix}?uploadType=resumable&fields=${encodeURIComponent(FIELDS)}`,
      {
        method,
        headers: {
          ...headers,
          'X-Upload-Content-Type': file.mimeType,
          'X-Upload-Content-Length': String(blob.size),
        },
        json: file,
        signal: options.signal,
      },
    );
    const session = secureUrl(start.headers.get('Location'), ['www.googleapis.com']);
    let offset = 0,
      failures = 0;
    const acknowledged = (response) => {
      const range = response.headers.get('Range');
      if (!range) return 0;
      const match = /^bytes=0-(\d+)$/.exec(range);
      const next = match ? Number(match[1]) + 1 : NaN;
      if (!Number.isSafeInteger(next) || next < 0 || next > blob.size)
        throw new StorageError('invalid', 'Drive returned an invalid upload offset.');
      return next;
    };
    while (offset < blob.size) {
      checkSignal(options.signal);
      const end = Math.min(blob.size, offset + chunkSize);
      try {
        const response = await this.http.request(session, {
          method: 'PUT',
          headers: {
            'Content-Type': file.mimeType,
            'Content-Range': `bytes ${offset}-${end - 1}/${blob.size}`,
          },
          body: blob.slice(offset, end),
          signal: options.signal,
          accept: [308],
        });
        if (response.status !== 308) {
          progress(options.onProgress, blob.size, blob.size);
          return metadata(await response.json());
        }
        const next = acknowledged(response);
        if (next <= offset && ++failures > 3)
          throw new StorageError('unavailable', 'Drive upload made no progress.');
        if (next > offset) failures = 0;
        offset = next;
        progress(options.onProgress, offset, blob.size);
      } catch (error) {
        if (!['network', 'unavailable', 'rate_limited'].includes(error.kind) || ++failures > 3)
          throw error;
        await delay(Math.min(4000, 500 * failures), options.signal);
        const status = await this.http.request(session, {
          method: 'PUT',
          headers: { 'Content-Range': `bytes */${blob.size}` },
          body: new Blob(),
          signal: options.signal,
          accept: [308],
        });
        if (status.status !== 308) {
          progress(options.onProgress, blob.size, blob.size);
          return metadata(await status.json());
        }
        offset = acknowledged(status);
      }
    }
    throw new StorageError(
      'unavailable',
      'Drive did not confirm upload completion. Refresh before retrying.',
    );
  }
  async createFolder(name, { parentId = ROOT, signal } = {}) {
    validateName(name);
    if ((await this.matching(parentId, name, signal)).length) throw conflict();
    return metadata(
      await this.http.json(`${API}/files?fields=${encodeURIComponent(FIELDS)}`, {
        method: 'POST',
        json: { name, mimeType: FOLDER, parents: [parentId] },
        signal,
      }),
    );
  }
  async rename(id, name, { expectedRevision, signal } = {}) {
    validateName(name);
    const item = await this.check(id, expectedRevision, signal);
    if ((await this.matching(item.parentId, name, signal)).some((other) => other.id !== id))
      throw conflict();
    return this.update(id, { name }, { signal });
  }
  async move(id, parentId, { expectedRevision, signal } = {}) {
    const item = await this.check(id, expectedRevision, signal);
    const target = await this.metadata(parentId, { signal });
    if (target.kind !== 'folder')
      throw new StorageError('invalid', 'The destination must be a folder.');
    return this.update(
      id,
      {},
      {
        signal,
        query: `&addParents=${encodeURIComponent(parentId)}&removeParents=${encodeURIComponent(item.parentId)}`,
      },
    );
  }
  async delete(id, { expectedRevision, signal } = {}) {
    await this.check(id, expectedRevision, signal);
    await this.update(id, { trashed: true }, { signal });
  }
  async update(id, json, { signal, query = '' } = {}) {
    const etag = this.etags.get(id);
    return metadata(
      await this.http.json(
        `${API}/files/${encodeURIComponent(id)}?fields=${encodeURIComponent(FIELDS)}${query}`,
        { method: 'PATCH', headers: etag ? { 'If-Match': etag } : {}, json, signal },
      ),
    );
  }
}
