import { clone, newDocument } from './model.js';

const VIEWS = new Set(['recent', 'all', 'favorites', 'trash']);

/** Managed editable projects. Catalog operations never serialize an archive or copy originals. */
export class ProjectLibrary {
  constructor(studio) {
    this.studio = studio;
    this.available = false;
    this.busy = false;
    this.view = 'recent';
    this.query = '';
    this.selectedId = null;
    this.items = [];
    this.recentItems = [];
    this.cursor = null;
    this.loadedPages = 1;
    this.status = 'Projects and their edits are saved in this browser.';
    this.error = null;
    this.info = {};
    this.managed = new Set();
    this.writeChain = Promise.resolve();
    this.pendingWrites = 0;
    this.refreshEpoch = 0;
    this.lastSavedDocument = null;
  }
  get available() {
    return this.storageReady && !!this.studio.assets.db;
  }
  set available(value) {
    this.storageReady = !!value;
  }
  snapshot() {
    return {
      available: this.available,
      busy: this.busy,
      view: this.view,
      query: this.query,
      selectedId: this.selectedId,
      currentId: this.managed.has(this.studio.document.id) ? this.studio.document.id : '',
      items: this.items.map((item) => ({ ...item })),
      recentItems: this.recentItems.map((item) => ({ ...item })),
      canLoadMore: !!this.cursor,
      status: this.status,
      error: this.error || (!this.available && this.studio.assets.error?.message) || null,
      persisted: !!this.info.persisted,
      usage: this.info.usage ?? null,
      quota: this.info.quota ?? null,
    };
  }
  publish() {
    this.studio.publish();
  }
  async initialize() {
    this.available = !!this.studio.assets.db;
    if (!this.available) {
      this.error =
        this.studio.assets.error?.message ||
        'Browser storage is unavailable. Use a project file or another storage location.';
      this.publish();
      return;
    }
    await this.refresh({ usage: true });
  }
  async refresh({ usage = false } = {}) {
    if (!this.available) return;
    const epoch = ++this.refreshEpoch;
    const assets = this.studio.assets;
    const [page, recentItems, info] = await Promise.all([
      assets.listProjectPage
        ? this.readLoadedPages(epoch)
        : assets
            .listProjects({ view: this.view, query: this.query, limit: 100 })
            .then((items) => ({ items, cursor: null })),
      assets.listProjects({ view: 'recent', limit: 4 }),
      usage ? assets.storageInfo() : Promise.resolve(this.info),
    ]);
    if (epoch !== this.refreshEpoch) return;
    this.items = page.items;
    this.cursor = page.cursor;
    this.recentItems = recentItems;
    this.info = info;
    for (const item of [...page.items, ...recentItems]) {
      if (item.trashedAt) this.managed.delete(item.id);
      else this.managed.add(item.id);
    }
    if (!page.items.some((item) => item.id === this.selectedId)) this.selectedId = null;
    this.publish();
  }
  async readLoadedPages(epoch) {
    const options = { view: this.view, query: this.query, pageSize: 100 };
    const result = await this.studio.assets.listProjectPage(options);
    // Metadata refreshes preserve the amount already browsed and its selection.
    for (let page = 1; page < this.loadedPages && result.cursor; page++) {
      if (epoch !== this.refreshEpoch) break;
      const next = await this.studio.assets.listProjectPage({ ...options, cursor: result.cursor });
      result.items.push(...next.items);
      result.cursor = next.cursor;
    }
    return result;
  }
  async save(document, { force = false, duringOperation = false } = {}) {
    if (this.busy && !duringOperation && !force) return this.writeChain;
    if (!force && !document.pages.length && !this.managed.has(document.id)) return;
    // An in-flight save can still replace this revision. In particular, Undo
    // can return the exact previously saved object while a newer edit writes.
    if (document === this.lastSavedDocument && !this.pendingWrites) return;
    // Capture before yielding: a later document switch cannot change what this write saves.
    const snapshot = clone(document);
    const pending = this.writeChain.then(() => this.studio.assets.save(snapshot));
    this.pendingWrites++;
    // This is an ordering barrier, not the result of the last operation. A
    // failed copy must not prevent opening a different already-saved project.
    // The initiating save still awaits `pending` and reports its own failure.
    this.writeChain = pending.catch(() => {});
    try {
      await pending;
      this.lastSavedDocument = document;
      this.managed.add(snapshot.id);
      this.error = null;
      this.status = 'Changes saved in this browser.';
    } catch (error) {
      this.error = error.message || 'The project could not be saved.';
      this.status = 'Save a project file to keep your current work.';
      this.publish();
      throw error;
    } finally {
      this.pendingWrites--;
    }
    // A committed snapshot stays a successful save if a later catalog query fails.
    await this.refresh().catch((error) => {
      this.error = `Changes are saved. The project list could not refresh: ${error.message}`;
      this.publish();
    });
  }
  async flush({ duringOperation = false } = {}) {
    clearTimeout(this.studio.saveTimer);
    await this.save(this.studio.document, { duringOperation });
    await this.writeChain;
  }
  select(id) {
    if (id != null && !this.items.some((item) => item.id === id))
      throw new Error('This project is no longer in the list. Refresh Projects and try again.');
    this.selectedId = id;
    this.publish();
  }
  filter(value) {
    if (!VIEWS.has(value)) throw new Error('Unknown project view.');
    this.view = value;
    this.loadedPages = 1;
    this.selectedId = null;
    return this.refresh();
  }
  search(value) {
    this.loadedPages = 1;
    this.query = String(value || '')
      .trim()
      .slice(0, 200);
    return this.refresh();
  }
  async loadMore() {
    if (!this.cursor || !this.available) return;
    const epoch = this.refreshEpoch;
    const page = await this.studio.assets.listProjectPage({
      view: this.view,
      query: this.query,
      cursor: this.cursor,
      pageSize: 100,
    });
    if (epoch !== this.refreshEpoch) return;
    const existing = new Set(this.items.map((item) => item.id));
    this.items.push(...page.items.filter((item) => !existing.has(item.id)));
    this.cursor = page.cursor;
    this.loadedPages++;
    this.publish();
  }
  async perform(action) {
    if (!this.available)
      throw this.studio.assets.error || new Error('Browser project storage is unavailable.');
    if (this.busy) throw new Error('Wait for the current project operation to finish.');
    this.busy = true;
    this.error = null;
    this.publish();
    try {
      const result = await action();
      await this.refresh({ usage: true }).catch((error) => {
        this.error = `The project list could not refresh: ${error.message}`;
      });
      return result;
    } catch (error) {
      this.error = error.message || String(error);
      throw error;
    } finally {
      this.busy = false;
      this.publish();
    }
  }
  create(title = 'Untitled project') {
    return this.perform(async () => {
      await this.flush({ duringOperation: true });
      const document = newDocument();
      document.title = projectTitle(title || 'Untitled project');
      await this.save(document, { force: true });
      await this.studio.activateDocument(document);
      this.lastSavedDocument = this.studio.document;
      this.view = 'recent';
      this.loadedPages = 1;
      this.query = '';
      this.selectedId = document.id;
      this.status = `Created ${document.title}. Add files, scan a page, or add a blank page.`;
      this.studio.status = this.status;
      return document;
    });
  }
  open(id) {
    return this.perform(async () => {
      await this.flush({ duringOperation: true });
      const document = await this.studio.assets.openProject(id);
      this.managed.add(id);
      await this.studio.activateDocument(document);
      this.lastSavedDocument = this.studio.document;
      this.status = `Opened ${document.title}`;
      this.studio.status = this.status;
      return document;
    });
  }
  rename(id, title) {
    title = projectTitle(title);
    return this.perform(async () => {
      await this.flush({ duringOperation: true });
      if (id === this.studio.document.id) {
        this.studio.change('Rename project', (document) => (document.title = title), {
          render: false,
        });
        await this.flush({ duringOperation: true });
      } else await this.studio.assets.renameProject(id, title);
      this.status = `Renamed project to ${title}`;
    });
  }
  duplicate(id) {
    return this.perform(async () => {
      await this.flush({ duringOperation: true });
      const document = await this.studio.assets.duplicateProject(id);
      this.managed.add(document.id);
      this.view = 'recent';
      this.loadedPages = 1;
      this.query = '';
      this.selectedId = document.id;
      this.status = `Created ${document.title}`;
      return document;
    });
  }
  saveCopy() {
    // An explicit copy resolves a concurrent-tab conflict without overwriting either version.
    const document = clone(this.studio.document);
    document.id = crypto.randomUUID();
    document.title = `${document.title.slice(0, 195)} copy`;
    document.modified = Date.now();
    return this.perform(async () => {
      clearTimeout(this.studio.saveTimer);
      await this.writeChain.catch(() => {});
      await this.save(document, { force: true });
      await this.studio.activateDocument(document);
      this.lastSavedDocument = this.studio.document;
      this.view = 'recent';
      this.loadedPages = 1;
      this.query = '';
      this.selectedId = document.id;
      this.status = `Saved current edits as ${document.title}`;
      this.studio.status = this.status;
      return document;
    });
  }
  favorite(id, value) {
    return this.perform(async () => {
      await this.flush({ duringOperation: true });
      await this.studio.assets.favoriteProject(id, !!value);
      this.status = value ? 'Added to favorites' : 'Removed from favorites';
    });
  }
  trash(id) {
    return this.perform(async () => {
      await this.flush({ duringOperation: true });
      await this.studio.assets.trashProject(id);
      this.managed.delete(id);
      if (this.studio.document.id === id) {
        clearTimeout(this.studio.saveTimer);
        await this.studio.activateDocument(newDocument());
        this.lastSavedDocument = null;
      }
      this.status = 'Moved project to Trash. You can restore it from the Trash view.';
    });
  }
  restore(id) {
    return this.perform(async () => {
      await this.studio.assets.restoreProject(id);
      this.managed.add(id);
      this.status = 'Project restored';
    });
  }
  delete(id) {
    return this.perform(async () => {
      await this.studio.assets.deleteProject(id);
      this.managed.delete(id);
      this.status = 'Project permanently deleted';
    });
  }
  requestPersistence() {
    if (!this.available)
      return Promise.reject(
        this.studio.assets.error || new Error('Browser project storage is unavailable.'),
      );
    if (this.busy)
      return Promise.reject(new Error('Wait for the current project operation to finish.'));
    // Start the permission request in the originating user gesture.
    const request = this.studio.assets.requestPersistence();
    return this.perform(async () => {
      this.info = await request;
      this.status = this.info.persisted
        ? 'Persistent browser storage is enabled.'
        : 'The browser did not grant persistent storage. You can still save project-file backups.';
    });
  }
}

function projectTitle(value) {
  const title = String(value || '').trim();
  if (!title || title.length > 200 || /[\u0000-\u001f]/.test(title))
    throw new Error('Enter a project name between 1 and 200 characters.');
  return title;
}

export function dispatchProject(studio, command) {
  const library = studio.projectLibrary;
  if (!library) throw new Error('Project management is unavailable.');
  const { type, id, value } = command;
  const run = (label, action) => studio.run(label, action);
  switch (type) {
    case 'project-new':
      return run('Creating project…', () =>
        studio.createProject
          ? studio.createProject(command.title || value)
          : library.create(command.title || value),
      );
    case 'project-open':
      return run('Opening project…', () => library.open(id));
    case 'project-rename':
      return run('Renaming project…', () => library.rename(id, command.title || value));
    case 'project-duplicate':
      return run('Duplicating project…', () => library.duplicate(id));
    case 'project-save-copy':
      return run('Saving current project as a copy…', () => library.saveCopy());
    case 'project-favorite':
      return run('Updating favorites…', () => library.favorite(id, value));
    case 'project-trash':
      return run('Moving project to Trash…', () => library.trash(id));
    case 'project-restore':
      return run('Restoring project…', () => library.restore(id));
    case 'project-delete':
      return run('Deleting project…', () => library.delete(id));
    case 'project-persist':
      return run('Requesting persistent storage…', () => library.requestPersistence());
    case 'project-select':
      return library.select(id);
    case 'project-filter':
      return run('Loading projects…', () => library.filter(value));
    case 'project-search':
      return run('Searching projects…', () => library.search(value));
    case 'project-refresh':
      return run('Loading projects…', () => library.refresh({ usage: true }));
    case 'project-more':
      return run('Loading more projects…', () => library.loadMore());
    default:
      throw new Error('Unsupported project action.');
  }
}

export function projectApi(library) {
  return Object.freeze({
    snapshot: () => library.snapshot(),
    refresh: () => library.refresh({ usage: true }),
    flush: () => library.flush(),
  });
}
