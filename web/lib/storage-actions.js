import { clone } from './model.js';
import { safeFilename } from './storage.js';
import { StorageError } from './storage-providers/index.js';

const transferName = (name, title, extension) => {
  const value = String(name || '').trim() || safeFilename(title);
  return value.toLowerCase().endsWith(extension) ? value : `${value}${extension}`;
};
function remember(studio, documentId, kind, item) {
  if (item.delivery === 'download') return;
  studio.documentLocations ||= new Map();
  studio.documentLocations.set(documentId, {
    ...(studio.documentLocations.get(documentId) || {}),
    [kind]: { ...item },
  });
  while (studio.documentLocations.size > 30)
    studio.documentLocations.delete(studio.documentLocations.keys().next().value);
}
function updateBindings(studio, providerId, id, item) {
  for (const locations of studio.documentLocations?.values() || []) {
    for (const [kind, bound] of Object.entries(locations)) {
      if (bound.providerId !== providerId || bound.id !== id) continue;
      if (item) locations[kind] = { ...bound, ...item };
      else delete locations[kind];
    }
  }
}

export async function saveToStorage(studio, kind, options = {}) {
  const storage = studio.storage,
    document = clone(studio.document);
  if (!document.pages.length) throw new Error('Add at least one page before saving.');
  const extension = kind === 'pdf' ? '.pdf' : '.pdfstudio';
  const bound = studio.documentLocations?.get(document.id)?.[kind];
  const boundHere =
    bound?.providerId === storage.activeProvider && bound.parentId === storage.folder.id;
  const chosenName =
    options.name ||
    (!options.copy && boundHere
      ? bound.name
      : options.copy && boundHere
        ? `${bound.name.slice(0, -extension.length)} copy${extension}`
        : '');
  const name = transferName(chosenName, document.title, extension);
  const mimeType = kind === 'pdf' ? 'application/pdf' : 'application/zip';
  const sameLocation = !options.copy && boundHere && bound.name === name;
  const existing = options.existingId
    ? storage.items.find((item) => item.id === options.existingId)
    : sameLocation
      ? bound
      : null;
  if (options.existingId && !existing)
    throw new StorageError('not_found', 'Refresh the folder before choosing a file to replace.');
  // A conditional save may replace the exact revision previously opened/saved. A stale
  // revision must remain a conflict; never retry it as an unconditional replacement.
  if (existing && !existing.revision && options.replace !== true)
    throw new StorageError(
      'conflict',
      'This location cannot verify the saved version. Save a new copy or explicitly choose Replace.',
    );
  const operation = new AbortController();
  studio.storageSaveOperation = operation;
  studio.publish();
  try {
    // Must start in the original click stack on Safari and Chromium.
    const destination = !existing
      ? await storage.prepareWrite({ name, mimeType, signal: operation.signal })
      : null;
    operation.signal.throwIfAborted();
    const blob =
      kind === 'pdf' ? (await studio.createPdf()).blob : await studio.assets.pack(document);
    operation.signal.throwIfAborted();
    const item = await storage.write(blob, {
      name,
      mimeType,
      ...(destination?.id ? { preparedId: destination.id } : {}),
      ...(existing
        ? { existingId: existing.id, expectedRevision: existing.revision || undefined }
        : {}),
      conflictBehavior: options.replace === true ? 'replace' : 'fail',
      signal: operation.signal,
      onProgress: ({ fraction }) => studio.progressUpdate(`Saving ${name}…`, fraction),
    });
    operation.signal.throwIfAborted();
    remember(studio, document.id, kind, item);
    studio.status =
      item.delivery === 'download'
        ? `Download started for ${name}. Choose its destination in your browser.`
        : `Saved ${item.name} to ${storage.provider().label}`;
    return item;
  } finally {
    studio.storageSaveOperation = null;
    studio.publish();
  }
}

export function dispatchStorage(studio, command) {
  const storage = studio.storage,
    { type, id, value } = command;
  if (!storage) throw new Error('File storage is not available.');
  const run = (label, action) => studio.run(label, action);
  switch (type) {
    case 'storage-configure':
      storage.configure(command.providerId || storage.activeProvider, {
        clientId: command.clientId,
        tenant: command.tenant,
        ...(command.redirectUri ? { redirectUri: command.redirectUri } : {}),
      });
      studio.error = null;
      studio.publish();
      return;
    case 'storage-select-provider':
    case 'storage-provider':
      return run('Choosing storage location…', () =>
        storage.selectProvider(command.providerId || value),
      );
    case 'storage-connect':
      return run('Connecting storage…', () => storage.connect(command.providerId, command));
    case 'storage-auth-prepare':
      return run('Preparing sign-in…', () => storage.prepareAuthentication(command.providerId));
    case 'storage-disconnect':
      return run('Disconnecting storage…', () => storage.disconnect(command.providerId));
    case 'storage-view':
      return run('Loading workspace…', () => storage.setView(value));
    case 'storage-favorite':
      return run('Updating favorites…', () => storage.favorite(id, value));
    case 'storage-trash':
      return run('Moving file to Trash…', async () => {
        const providerId = storage.activeProvider;
        await storage.trash(id);
        updateBindings(studio, providerId, id, null);
      });
    case 'storage-restore':
      return run('Restoring file…', () => storage.restore(id));
    case 'storage-purge':
      return run('Permanently deleting file…', () => storage.purge(id));
    case 'storage-persist':
      return run('Requesting persistent storage…', () => storage.requestPersistence());
    case 'storage-refresh':
    case 'storage-list':
      return run('Loading files…', () => storage.refresh());
    case 'storage-search':
      return run('Searching files…', () => storage.search(command.query ?? value));
    case 'storage-select':
      storage.select(id);
      return;
    case 'storage-up':
      return run('Opening parent folder…', () => storage.up());
    case 'storage-more':
      return run('Loading more files…', () => storage.loadMore());
    case 'storage-open':
      return run('Opening file…', async () => {
        const targetId = id || storage.selectedId;
        const item = storage.items.find((item) => item.id === targetId);
        if (item?.kind === 'folder' || storage.breadcrumbs.some((item) => item.id === targetId)) {
          await storage.openFolder(targetId);
          return;
        }
        if (!targetId) throw new Error('Select a file to open.');
        const loaded = await storage.read(targetId);
        const isProject = /\.pdfstudio$/i.test(loaded.item.name);
        const isComments = /\.xfdf$/i.test(loaded.item.name);
        const file = new File([loaded.blob], loaded.item.name, {
          type: loaded.item.mimeType || loaded.blob.type,
        });
        const previousId = studio.document.id;
        const result = await studio.importFiles(
          [file],
          !isProject && !isComments
            ? {
                newProject: true,
                title:
                  loaded.item.name.replace(/\.[^.]+$/, '').slice(0, 200) || 'Imported document',
              }
            : undefined,
        );
        // Opening a document creates its own identity even without IndexedDB.
        // A cancelled or password-pending import must never bind the previously
        // open document to an unrelated file's overwrite destination.
        if (studio.document.id !== previousId) {
          if (isProject) remember(studio, studio.document.id, 'project', loaded.item);
          else if (/\.pdf$/i.test(loaded.item.name))
            remember(studio, studio.document.id, 'pdf', loaded.item);
        }
        return result;
      });
    case 'storage-create-folder':
      return run('Creating folder…', () => storage.createFolder(command.name || value));
    case 'storage-rename':
      return run('Renaming file…', async () => {
        const providerId = storage.activeProvider;
        updateBindings(studio, providerId, id, await storage.rename(id, command.name || value));
      });
    case 'storage-move':
      return run('Moving file…', async () => {
        const providerId = storage.activeProvider;
        updateBindings(studio, providerId, id, await storage.move(id, command.parentId));
      });
    case 'storage-delete':
      return run('Deleting file…', async () => {
        const providerId = storage.activeProvider;
        await storage.delete(id);
        updateBindings(studio, providerId, id, null);
      });
    case 'storage-save-project':
      return run('Preparing editable project…', () => saveToStorage(studio, 'project', command));
    case 'storage-save-pdf':
      return run('Preparing PDF…', () => saveToStorage(studio, 'pdf', command));
    case 'storage-cancel':
      studio.storageSaveOperation?.abort();
      storage.cancel();
      studio.status = 'Cancelling transfer…';
      studio.publish();
      return;
    default:
      throw new Error('Unsupported file-storage action.');
  }
}

/** Small public facade for applications embedding Pdf Studio. Tokens remain internal. */
export function storageApi(manager) {
  const methods = [
    'initialize',
    'snapshot',
    'configure',
    'selectProvider',
    'connect',
    'disconnect',
    'prepareAuthentication',
    'setView',
    'refresh',
    'search',
    'openFolder',
    'up',
    'loadMore',
    'select',
    'read',
    'readSelected',
    'prepareWrite',
    'write',
    'createFolder',
    'rename',
    'move',
    'delete',
    'favorite',
    'trash',
    'restore',
    'purge',
    'requestPersistence',
    'cancel',
  ];
  return Object.freeze(
    Object.fromEntries(methods.map((name) => [name, (...args) => manager[name](...args)])),
  );
}
