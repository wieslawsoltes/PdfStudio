import {
  ROOT,
  capabilities,
  itemMetadata,
  validateName,
  validateBlob,
  requireReplacement,
  assertRevision,
  conflict,
  StorageError,
  checkSignal,
  progress,
  delay,
} from './contracts.js';
import { HttpClient, readBlob, secureUrl } from './http.js';
const API = 'https://graph.microsoft.com/v1.0',
  CHUNK = 10 * 320 * 1024;
const TRANSFER_HOSTS = ['.1drv.com', '.1drv.ms', '.sharepoint.com', '.sharepoint-df.com'];
function metadata(file) {
  return itemMetadata({
    providerId: 'onedrive',
    id: file.id,
    name: file.name,
    kind: file.folder ? 'folder' : 'file',
    mimeType: file.file?.mimeType,
    size: file.size,
    modifiedTime: file.lastModifiedDateTime,
    revision: file.eTag || '',
    parentId: file.parentReference?.id || ROOT,
    webUrl: file.webUrl,
  });
}
const itemPath = (id) =>
  id === ROOT ? '/me/drive/root' : `/me/drive/items/${encodeURIComponent(id)}`;
export class OneDriveProvider {
  constructor({ auth, fetchImpl }) {
    this.id = 'onedrive';
    this.label = 'OneDrive';
    this.mode = 'cloud';
    this.auth = auth;
    this.http = new HttpClient({
      fetchImpl,
      token: () => auth.token(this.id),
      hosts: ['graph.microsoft.com'],
    });
    this.capabilities = capabilities({
      list: true,
      search: true,
      read: true,
      write: true,
      createFolder: true,
      rename: true,
      move: true,
      delete: true,
      conditionalWrite: true,
      resumableUpload: true,
    });
    this.message =
      'Use a Microsoft Entra app with a Single-page application callback and delegated Files.ReadWrite permission.';
  }
  get connected() {
    return this.auth.connected(this.id);
  }
  root() {
    return { id: ROOT, name: 'OneDrive' };
  }
  async metadata(id, { signal } = {}) {
    return metadata(await this.http.json(`${API}${itemPath(id)}`, { signal, retries: 2 }));
  }
  async list({ parentId = ROOT, query = '', cursor = null, signal } = {}) {
    const url = cursor
      ? secureUrl(cursor, ['graph.microsoft.com'])
      : `${API}${itemPath(parentId)}${query ? `/search(q='${encodeURIComponent(query.replace(/'/g, "''"))}')` : '/children'}?$top=100`;
    if (!url.startsWith(`${API}/`))
      throw new StorageError('invalid', 'Invalid OneDrive paging URL.');
    const data = await this.http.json(url, { signal, retries: 2 });
    return { items: (data.value || []).map(metadata), cursor: data['@odata.nextLink'] || null };
  }
  async read(id, options = {}) {
    const data = await this.http.json(
      `${API}${itemPath(id)}?$select=id,name,file,size,@microsoft.graph.downloadUrl`,
      { signal: options.signal, retries: 2 },
    );
    if (data.folder) throw new StorageError('invalid', 'Choose a file.');
    const url = secureUrl(data['@microsoft.graph.downloadUrl'], TRANSFER_HOSTS);
    return readBlob(
      await this.http.request(url, { auth: false, signal: options.signal, retries: 2 }),
      { ...options, mimeType: data.file?.mimeType },
    );
  }
  async write(blob, options = {}) {
    validateBlob(blob);
    validateName(options.name);
    requireReplacement(options);
    let existing;
    if (options.existingId) {
      existing = await this.metadata(options.existingId, options);
      assertRevision(existing, options.expectedRevision);
      if (existing.kind === 'folder') throw conflict('A folder occupies this file name.');
    }
    const parent = options.parentId || ROOT,
      path = existing
        ? itemPath(existing.id)
        : `${itemPath(parent)}:/${encodeURIComponent(options.name)}:`,
      headers = options.expectedRevision ? { 'If-Match': options.expectedRevision } : {};
    if (!blob.size) {
      const result = await this.http.json(
        `${API}${path}/content?@microsoft.graph.conflictBehavior=${options.conflictBehavior === 'replace' || existing ? 'replace' : 'fail'}`,
        {
          method: 'PUT',
          headers: { ...headers, 'Content-Type': options.mimeType || 'application/octet-stream' },
          body: blob,
          signal: options.signal,
        },
      );
      progress(options.onProgress, 0, 0);
      return metadata(result);
    }
    const session = await this.http.json(`${API}${path}/createUploadSession`, {
      method: 'POST',
      headers,
      json: {
        item: {
          '@microsoft.graph.conflictBehavior':
            existing || options.conflictBehavior === 'replace' ? 'replace' : 'fail',
          name: existing?.name || options.name,
        },
      },
      signal: options.signal,
    });
    const url = secureUrl(session.uploadUrl, TRANSFER_HOSTS);
    let offset = 0,
      failures = 0,
      complete = false;
    const nextOffset = (data) => {
      const match = /^(\d+)-/.exec(data.nextExpectedRanges?.[0] || '');
      const next = match ? Number(match[1]) : NaN;
      if (!Number.isSafeInteger(next) || next < 0 || next > blob.size)
        throw new StorageError('invalid', 'OneDrive returned an invalid upload offset.');
      return next;
    };
    try {
      while (offset < blob.size) {
        checkSignal(options.signal);
        const end = Math.min(blob.size, offset + CHUNK);
        try {
          const response = await this.http.request(url, {
            method: 'PUT',
            auth: false,
            headers: {
              'Content-Type': 'application/octet-stream',
              'Content-Range': `bytes ${offset}-${end - 1}/${blob.size}`,
            },
            body: blob.slice(offset, end),
            signal: options.signal,
          });
          const data = await response.json();
          if (response.status === 200 || response.status === 201) {
            complete = true;
            progress(options.onProgress, blob.size, blob.size);
            return metadata(data);
          }
          const next = nextOffset(data);
          if (next <= offset && ++failures > 3)
            throw new StorageError('unavailable', 'OneDrive upload made no progress.');
          if (next > offset) failures = 0;
          offset = next;
          progress(options.onProgress, offset, blob.size);
        } catch (error) {
          if (
            (!['network', 'unavailable', 'rate_limited'].includes(error.kind) &&
              error.status !== 416) ||
            ++failures > 3
          )
            throw error;
          await delay(Math.min(4000, 500 * failures), options.signal);
          offset = nextOffset(
            await this.http.json(url, { auth: false, signal: options.signal, retries: 2 }),
          );
        }
      }
      throw new StorageError(
        'unavailable',
        'OneDrive did not confirm upload completion. Refresh before retrying.',
      );
    } finally {
      if (!complete && options.signal?.aborted)
        void this.http
          .request(url, { method: 'DELETE', auth: false, signal: AbortSignal.timeout?.(4000) })
          .catch(() => {});
    }
  }
  async createFolder(name, { parentId = ROOT, signal } = {}) {
    validateName(name);
    return metadata(
      await this.http.json(`${API}${itemPath(parentId)}/children`, {
        method: 'POST',
        json: { name, folder: {}, '@microsoft.graph.conflictBehavior': 'fail' },
        signal,
      }),
    );
  }
  async rename(id, name, options = {}) {
    validateName(name);
    return this.update(id, { name }, options);
  }
  async move(id, parentId, options = {}) {
    const parent = await this.metadata(parentId, options);
    if (parent.kind !== 'folder') throw new StorageError('invalid', 'Choose a destination folder.');
    return this.update(id, { parentReference: { id: parent.id } }, options);
  }
  async update(id, json, { expectedRevision, signal } = {}) {
    return metadata(
      await this.http.json(`${API}${itemPath(id)}`, {
        method: 'PATCH',
        headers: expectedRevision ? { 'If-Match': expectedRevision } : {},
        json,
        signal,
      }),
    );
  }
  async delete(id, { expectedRevision, signal } = {}) {
    await this.http.request(`${API}${itemPath(id)}`, {
      method: 'DELETE',
      headers: expectedRevision ? { 'If-Match': expectedRevision } : {},
      signal,
    });
  }
}
