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
  cancelled,
  progress,
  paged,
  sortedItems,
} from './contracts.js';
const revision = (file) => `${file.lastModified}:${file.size}`;
const pickerError = (error) =>
  error?.name === 'AbortError'
    ? cancelled()
    : new StorageError('permission', 'The browser did not grant access to those files.', {
        cause: error,
      });
function fileMetadata(providerId, id, file, parentId = ROOT) {
  return itemMetadata({
    id,
    providerId,
    name: file.name,
    kind: 'file',
    parentId,
    mimeType: file.type,
    size: file.size,
    modifiedTime: new Date(file.lastModified).toISOString(),
    revision: revision(file),
  });
}
async function writeHandle(handle, blob, options = {}) {
  checkSignal(options.signal);
  const writer = await handle.createWritable();
  let loaded = 0;
  try {
    for (let offset = 0; offset < blob.size; offset += 1024 * 1024) {
      checkSignal(options.signal);
      const part = blob.slice(offset, Math.min(blob.size, offset + 1024 * 1024));
      await writer.write(part);
      loaded += part.size;
      progress(options.onProgress, loaded, blob.size);
    }
    checkSignal(options.signal);
    await writer.close();
    progress(options.onProgress, blob.size, blob.size);
  } catch (error) {
    await writer.abort().catch(() => {});
    throw error;
  }
}
function relativeParts(id) {
  if (id === ROOT) return [];
  if (
    typeof id !== 'string' ||
    !id ||
    id.startsWith('/') ||
    id
      .split('/')
      .some((part) => !part || part === '.' || part === '..' || /[\\\u0000-\u001f]/.test(part))
  )
    throw new StorageError('invalid', 'Invalid local file path.');
  return id.split('/');
}
export class LocalDirectoryProvider {
  constructor({ windowImpl = globalThis.window } = {}) {
    this.id = 'local';
    this.label = 'Device folder';
    this.mode = 'directory';
    this.window = windowImpl;
    this.handle = null;
    this.capabilities = capabilities({
      list: true,
      search: true,
      read: true,
      write: true,
      createFolder: true,
      delete: true,
    });
    this.message =
      'Choose a folder and grant read/write permission. Browser support varies; use iCloud / Files when folder access is unavailable. Local revision checks are best effort.';
  }
  get connected() {
    return !!this.handle;
  }
  root() {
    return { id: ROOT, name: this.handle?.name || 'Device folder' };
  }
  async connect({ signal } = {}) {
    if (!this.window?.showDirectoryPicker)
      throw new StorageError(
        'unsupported',
        'This browser cannot grant folder access. Choose iCloud / Files to use the system file picker.',
      );
    try {
      const handle = await this.window.showDirectoryPicker({ mode: 'readwrite' });
      checkSignal(signal);
      this.handle = handle;
    } catch (error) {
      throw error instanceof StorageError ? error : pickerError(error);
    }
  }
  disconnect() {
    this.handle = null;
  }
  async directory(id) {
    if (!this.handle) throw new StorageError('not_connected', 'Choose a device folder first.');
    let handle = this.handle;
    for (const part of relativeParts(id)) handle = await handle.getDirectoryHandle(part);
    return handle;
  }
  async resolve(id) {
    const parts = relativeParts(id);
    if (!parts.length) return { handle: await this.directory(ROOT), parentId: ROOT };
    const name = parts.pop(),
      parentId = parts.join('/') || ROOT,
      parent = await this.directory(parentId);
    try {
      return { handle: await parent.getFileHandle(name), parent, parentId };
    } catch (error) {
      if (error.name !== 'TypeMismatchError') throw error;
      return { handle: await parent.getDirectoryHandle(name), parent, parentId };
    }
  }
  async metadata(id) {
    const { handle, parentId } = await this.resolve(id);
    return handle.kind === 'directory'
      ? itemMetadata({ id, providerId: this.id, name: handle.name, kind: 'folder', parentId })
      : fileMetadata(this.id, id, await handle.getFile(), parentId);
  }
  async list({ parentId = ROOT, query = '', cursor = null, signal } = {}) {
    const directory = await this.directory(parentId),
      items = [],
      term = query.toLocaleLowerCase();
    for await (const [name, handle] of directory.entries()) {
      checkSignal(signal);
      if (term && !name.toLocaleLowerCase().includes(term)) continue;
      const id = parentId === ROOT ? name : `${parentId}/${name}`;
      items.push(
        handle.kind === 'directory'
          ? itemMetadata({ id, providerId: this.id, name, kind: 'folder', parentId })
          : fileMetadata(this.id, id, await handle.getFile(), parentId),
      );
    }
    return paged(sortedItems(items), cursor);
  }
  async read(id, options = {}) {
    checkSignal(options.signal);
    const { handle } = await this.resolve(id);
    if (handle.kind !== 'file') throw new StorageError('invalid', 'Choose a file.');
    const file = await handle.getFile();
    assertRevision({ revision: revision(file) }, options.expectedRevision);
    progress(options.onProgress, file.size, file.size);
    return file;
  }
  async write(blob, options = {}) {
    validateBlob(blob);
    validateName(options.name);
    requireReplacement(options);
    checkSignal(options.signal);
    const parentId = options.parentId || ROOT,
      parent = await this.directory(parentId);
    let handle, id;
    if (options.existingId) {
      id = options.existingId;
      ({ handle } = await this.resolve(id));
      if (handle.kind !== 'file') throw conflict('The destination is a folder.');
      assertRevision({ revision: revision(await handle.getFile()) }, options.expectedRevision);
    } else {
      id = parentId === ROOT ? options.name : `${parentId}/${options.name}`;
      try {
        handle = await parent.getFileHandle(options.name);
        if (options.conflictBehavior !== 'replace') throw conflict();
      } catch (error) {
        if (error.name !== 'NotFoundError') throw error;
        handle = await parent.getFileHandle(options.name, { create: true });
      }
    }
    await writeHandle(handle, blob, options);
    return fileMetadata(this.id, id, await handle.getFile(), parentId);
  }
  async createFolder(name, { parentId = ROOT, signal } = {}) {
    validateName(name);
    checkSignal(signal);
    const parent = await this.directory(parentId);
    for await (const [existing] of parent.entries()) if (existing === name) throw conflict();
    const handle = await parent.getDirectoryHandle(name, { create: true });
    return itemMetadata({
      id: parentId === ROOT ? name : `${parentId}/${name}`,
      providerId: this.id,
      name: handle.name,
      kind: 'folder',
      parentId,
    });
  }
  async rename(id, name, options = {}) {
    validateName(name);
    const { parentId } = await this.resolve(id);
    return this.move(id, parentId, { ...options, name });
  }
  async move(id, parentId, options = {}) {
    const { handle } = await this.resolve(id);
    if (typeof handle.move !== 'function')
      throw new StorageError(
        'unsupported',
        'This browser does not support moving local file handles. Use your system file manager.',
      );
    if (handle.kind === 'file')
      assertRevision({ revision: revision(await handle.getFile()) }, options.expectedRevision);
    const name = validateName(options.name || handle.name),
      parent = await this.directory(parentId);
    for await (const [existing] of parent.entries()) if (existing === name) throw conflict();
    await handle.move(parent, name);
    return this.metadata(parentId === ROOT ? name : `${parentId}/${name}`);
  }
  async delete(id, options = {}) {
    checkSignal(options.signal);
    const { handle, parent } = await this.resolve(id);
    if (!parent) throw new StorageError('invalid', 'The selected root folder cannot be removed.');
    if (handle.kind === 'file')
      assertRevision({ revision: revision(await handle.getFile()) }, options.expectedRevision);
    await parent.removeEntry(handle.name, { recursive: true });
  }
}
/** System document picker integration, including iCloud Drive when offered by Files. */
export class SystemFilesProvider {
  constructor({ windowImpl = globalThis.window, documentImpl = globalThis.document } = {}) {
    this.id = 'icloud';
    this.label = 'iCloud / Files';
    this.mode = 'picker';
    this.window = windowImpl;
    this.document = documentImpl;
    this.files = new Map();
    this.handles = new Map();
    this.opened = false;
    this.capabilities = capabilities({ read: true, write: true });
    this.message =
      'Choose iCloud Drive or another location in your system Files picker. This is not a remote iCloud file browser. Save uses the system destination picker when supported, otherwise a browser download.';
  }
  get connected() {
    return this.opened;
  }
  root() {
    return { id: ROOT, name: 'Chosen system files' };
  }
  async connect({ signal } = {}) {
    checkSignal(signal);
    try {
      if (this.window?.showOpenFilePicker) {
        const handles = await this.window.showOpenFilePicker({ multiple: true });
        checkSignal(signal);
        for (const handle of handles) {
          const id = crypto.randomUUID();
          this.handles.set(id, handle);
          this.files.set(id, await handle.getFile());
        }
      } else {
        const files = await this.inputFiles(signal);
        for (const file of files) this.files.set(crypto.randomUUID(), file);
      }
      this.opened = true;
    } catch (error) {
      throw error instanceof StorageError ? error : pickerError(error);
    }
  }
  inputFiles(signal) {
    return new Promise((resolve, reject) => {
      const input = this.document.createElement('input');
      input.type = 'file';
      input.multiple = true;
      input.accept = '.pdf,.pdfstudio,.xfdf,image/*';
      input.hidden = true;
      let settled = false;
      const finish = (error) => {
        if (settled) return;
        settled = true;
        signal?.removeEventListener('abort', abort);
        input.remove();
        error ? reject(error) : resolve([...input.files]);
      };
      const abort = () => finish(cancelled());
      input.addEventListener('change', () => finish());
      input.addEventListener('cancel', abort);
      signal?.addEventListener('abort', abort, { once: true });
      this.document.body.append(input);
      input.click();
    });
  }
  disconnect() {
    this.files.clear();
    this.handles.clear();
    this.opened = false;
  }
  async list() {
    return {
      items: sortedItems([...this.files].map(([id, file]) => fileMetadata(this.id, id, file))),
      cursor: null,
    };
  }
  async metadata(id) {
    const handle = this.handles.get(id),
      file = handle ? await handle.getFile() : this.files.get(id);
    if (!file) throw new StorageError('not_found', 'Choose this file in Files again.');
    return fileMetadata(this.id, id, file);
  }
  async read(id, options = {}) {
    checkSignal(options.signal);
    const handle = this.handles.get(id),
      file = handle ? await handle.getFile() : this.files.get(id);
    if (!file) throw new StorageError('not_found', 'Choose this file in Files again.');
    assertRevision({ revision: revision(file) }, options.expectedRevision);
    progress(options.onProgress, file.size, file.size);
    return file;
  }
  async prepareWrite({ name = 'Document.pdf', mimeType = 'application/pdf', signal } = {}) {
    validateName(name);
    if (!this.window?.showSaveFilePicker) return null;
    try {
      const handle = await this.window.showSaveFilePicker({ suggestedName: name });
      checkSignal(signal);
      const id = crypto.randomUUID();
      this.handles.set(id, handle);
      this.opened = true;
      return { id, providerId: this.id, prepared: true };
    } catch (error) {
      throw error instanceof StorageError ? error : pickerError(error);
    }
  }
  async write(blob, options = {}) {
    validateBlob(blob);
    validateName(options.name);
    requireReplacement(options);
    checkSignal(options.signal);
    let id = options.preparedId || options.existingId,
      handle = id && this.handles.get(id);
    if (handle) {
      if (options.expectedRevision)
        assertRevision({ revision: revision(await handle.getFile()) }, options.expectedRevision);
      await writeHandle(handle, blob, options);
      const file = await handle.getFile();
      this.files.set(id, file);
      return fileMetadata(this.id, id, file);
    }
    if (this.window?.showSaveFilePicker) {
      const target = await this.prepareWrite(options);
      return this.write(blob, { ...options, preparedId: target.id });
    }
    const url = URL.createObjectURL(blob),
      anchor = this.document.createElement('a');
    anchor.href = url;
    anchor.download = options.name;
    anchor.hidden = true;
    this.document.body.append(anchor);
    anchor.click();
    anchor.remove();
    setTimeout(() => URL.revokeObjectURL(url), 60000);
    progress(options.onProgress, blob.size, blob.size);
    return {
      ...itemMetadata({
        id: crypto.randomUUID(),
        providerId: this.id,
        name: options.name,
        kind: 'file',
        mimeType: blob.type,
        size: blob.size,
      }),
      delivery: 'download',
    };
  }
}
