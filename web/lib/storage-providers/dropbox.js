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
import { HttpClient, readBlob, asciiJson } from './http.js';
const API = 'https://api.dropboxapi.com/2',
  CONTENT = 'https://content.dropboxapi.com/2',
  CHUNK = 8 * 1024 * 1024;
const parentPath = (path) => path.slice(0, path.lastIndexOf('/'));
function metadata(file) {
  return itemMetadata({
    providerId: 'dropbox',
    id: file.id,
    name: file.name,
    kind: file['.tag'] === 'folder' ? 'folder' : 'file',
    mimeType: '',
    size: file.size,
    modifiedTime: file.server_modified,
    revision: file.rev || '',
    parentId: parentPath(file.path_display || file.path_lower || '') || ROOT,
    path: file.path_display || file.path_lower || '',
  });
}
export class DropboxProvider {
  constructor({ auth, fetchImpl }) {
    this.id = 'dropbox';
    this.label = 'Dropbox';
    this.mode = 'cloud';
    this.auth = auth;
    this.http = new HttpClient({
      fetchImpl,
      token: () => auth.token(this.id),
      hosts: ['api.dropboxapi.com', 'content.dropboxapi.com'],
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
      'Connect with a registered Dropbox scoped app using PKCE. App-folder registrations show only that app folder.';
  }
  get connected() {
    return this.auth.connected(this.id);
  }
  root() {
    return { id: ROOT, name: 'Dropbox' };
  }
  rpc(route, json, options = {}) {
    return this.http.json(`${API}/${route}`, { method: 'POST', json, ...options });
  }
  async metadata(id, { signal } = {}) {
    if (id === ROOT || !id)
      return itemMetadata({
        id: ROOT,
        providerId: this.id,
        name: 'Dropbox',
        kind: 'folder',
        path: '',
      });
    return metadata(await this.rpc('files/get_metadata', { path: id }, { signal, retries: 2 }));
  }
  async list({ parentId = ROOT, query = '', cursor = null, signal } = {}) {
    if (query) {
      const parent = await this.metadata(parentId, { signal });
      const data = await this.rpc(
        cursor ? 'files/search/continue_v2' : 'files/search_v2',
        cursor
          ? { cursor }
          : { query, options: { path: parent.path, max_results: 100, filename_only: true } },
        { signal, retries: 2 },
      );
      return {
        items: (data.matches || []).map((match) =>
          metadata(match.metadata?.metadata || match.metadata),
        ),
        cursor: data.has_more ? data.cursor : null,
      };
    }
    const data = await this.rpc(
      cursor ? 'files/list_folder/continue' : 'files/list_folder',
      cursor
        ? { cursor }
        : { path: parentId === ROOT ? '' : parentId, limit: 100, include_deleted: false },
      { signal, retries: 2 },
    );
    return {
      items: (data.entries || []).filter((file) => file['.tag'] !== 'deleted').map(metadata),
      cursor: data.has_more ? data.cursor : null,
    };
  }
  async read(id, options = {}) {
    const response = await this.http.request(`${CONTENT}/files/download`, {
      method: 'POST',
      headers: { 'Dropbox-API-Arg': asciiJson({ path: id }) },
      signal: options.signal,
      retries: 2,
    });
    return readBlob(response, options);
  }
  async write(blob, options = {}) {
    validateBlob(blob);
    validateName(options.name);
    requireReplacement(options);
    const parent = await this.metadata(options.parentId || ROOT, options),
      existing = options.existingId ? await this.metadata(options.existingId, options) : null;
    assertRevision(existing || { revision: '' }, options.expectedRevision);
    if (existing?.kind === 'folder') throw conflict('A folder occupies this file name.');
    const commit = {
      path: existing?.path || `${parent.path}/${options.name}`,
      mode:
        existing && options.expectedRevision
          ? { '.tag': 'update', update: options.expectedRevision }
          : options.conflictBehavior === 'replace'
            ? { '.tag': 'overwrite' }
            : { '.tag': 'add' },
      autorename: false,
      strict_conflict: true,
      mute: false,
    };
    const send = (route, arg, body) =>
      this.http.request(`${CONTENT}/${route}`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/octet-stream', 'Dropbox-API-Arg': asciiJson(arg) },
        body,
        signal: options.signal,
      });
    if (blob.size <= CHUNK) {
      const response = await send('files/upload', commit, blob);
      progress(options.onProgress, blob.size, blob.size);
      return metadata(await response.json());
    }
    const start = await send('files/upload_session/start', { close: false }, new Blob());
    const session = (await start.json()).session_id;
    if (typeof session !== 'string' || !session)
      throw new StorageError('invalid', 'Dropbox returned no upload session.');
    let offset = 0,
      failures = 0;
    while (offset + CHUNK < blob.size) {
      checkSignal(options.signal);
      const end = offset + CHUNK;
      try {
        await send(
          'files/upload_session/append_v2',
          { cursor: { session_id: session, offset }, close: false },
          blob.slice(offset, end),
        );
        offset = end;
        failures = 0;
        progress(options.onProgress, offset, blob.size);
      } catch (error) {
        const detail = error.details?.error;
        const correct = detail?.correct_offset ?? detail?.lookup_failed?.correct_offset;
        if (
          error.kind === 'conflict' &&
          Number.isSafeInteger(correct) &&
          correct >= offset &&
          correct <= blob.size
        ) {
          offset = correct;
          if (++failures > 3) throw error;
          continue;
        }
        if (!['network', 'unavailable', 'rate_limited'].includes(error.kind) || ++failures > 3)
          throw error;
        await delay(Math.min(4000, failures * 500), options.signal);
      }
    }
    const response = await send(
      'files/upload_session/finish',
      { cursor: { session_id: session, offset }, commit },
      blob.slice(offset),
    );
    progress(options.onProgress, blob.size, blob.size);
    return metadata(await response.json());
  }
  async createFolder(name, { parentId = ROOT, signal } = {}) {
    validateName(name);
    const parent = await this.metadata(parentId, { signal });
    const data = await this.rpc(
      'files/create_folder_v2',
      { path: `${parent.path}/${name}`, autorename: false },
      { signal },
    );
    return metadata(data.metadata);
  }
  async rename(id, name, options = {}) {
    validateName(name);
    const item = await this.metadata(id, options);
    assertRevision(item, options.expectedRevision);
    const data = await this.rpc(
      'files/move_v2',
      {
        from_path: id,
        to_path: `${parentPath(item.path)}/${name}`,
        autorename: false,
        allow_shared_folder: false,
      },
      { signal: options.signal },
    );
    return metadata(data.metadata);
  }
  async move(id, parentId, options = {}) {
    const item = await this.metadata(id, options),
      parent = await this.metadata(parentId, options);
    assertRevision(item, options.expectedRevision);
    if (parent.kind !== 'folder') throw new StorageError('invalid', 'Choose a destination folder.');
    const data = await this.rpc(
      'files/move_v2',
      {
        from_path: id,
        to_path: `${parent.path}/${item.name}`,
        autorename: false,
        allow_shared_folder: false,
      },
      { signal: options.signal },
    );
    return metadata(data.metadata);
  }
  async delete(id, { expectedRevision, signal } = {}) {
    await this.rpc(
      'files/delete_v2',
      { path: id, ...(expectedRevision ? { parent_rev: expectedRevision } : {}) },
      { signal },
    );
  }
}
