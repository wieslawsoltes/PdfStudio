import {
  WORKFLOW_TEMPLATES,
  resolveWorkflow,
  definitionFor,
  validateRecipe,
  toolCommandMatches,
  contentEditCommandMatches,
  reviewEditCommandMatches,
  RECIPE_OPERATIONS,
} from './workflow-catalog.js';
import { WorkflowStore } from './workflow-storage.js';
import { DEFAULT_WORKFLOW_CONFIG, workflowPresentation } from './workflow-presentation.js';
import { DEFAULT_BATCH_RECIPE } from './scan-batch.js';
import { executeWorkflowActivity, exportWorkflowOutputs } from './workflow-activities.js';
import { download, safeFilename } from './storage.js';

const terminal = (status) => ['completed', 'cancelled'].includes(status);
const abortError = () => new DOMException('Workflow stopped.', 'AbortError');
const parse = (value) => (typeof value === 'string' ? JSON.parse(value) : value);
const batchKeys = new Set(Object.keys(DEFAULT_BATCH_RECIPE));
const messageText = (value) =>
  String(value?.message || value || 'The operation did not complete.').slice(0, 480);
const noSecrets = (config) =>
  Object.fromEntries(
    Object.entries(config).filter(
      ([key]) =>
        ![
          'separatorIds',
          'contentPageIds',
          'confirmedSeparatorIds',
          'reviewFilter',
          'recipeName',
          'stepChoice',
          'recipeStep',
        ].includes(key),
    ),
  );

/** Host executor for the real Rust workflow engine. It has no second JS state
 * machine: transitions, tickets, dependencies and recovery come from the crate. */
export class WorkflowWorkspace {
  constructor(studio, runtime, pickers = {}, { store = new WorkflowStore() } = {}) {
    this.studio = studio;
    this.runtime = runtime;
    this.pickers = pickers;
    this.store = store;
    this.active = null;
    this.library = false;
    this.templates = [...WORKFLOW_TEMPLATES];
    this.savedRecipes = new Map();
    this.history = [];
    this.message = 'Choose a complete task, or build a sequence from the tools you use most.';
    this.error = null;
    this.recoveryWarning = '';
    this.pageWindow = 0;
    this.documentWindow = 0;
    this.resultWindow = 0;
    this.effects = new Map();
    this.writeChain = Promise.resolve();
    this.commandChain = Promise.resolve();
    this.configRevision = 0;
    this.settingsRevision = 0;
    this.switching = false;
    this.dispatchCommand = null;
    this.pendingJournal = null;
    this.transitionChain = Promise.resolve();
    this.manualOperations = new Set();
    this.clock = 0;
  }
  publish() {
    this.studio.publish();
  }
  async initialize() {
    if (!this.runtime.StudioWorkflowEngine) return;
    try {
      await this.store.open();
      await this.refreshLibrary();
      const recent = this.history.find(
        (item) => item.documentId === this.studio.document.id && !terminal(item.status),
      );
      if (recent) await this.restore(recent.id, { openDocument: false });
    } catch (error) {
      this.error = error.message || String(error);
      this.publish();
    }
  }
  async refreshLibrary() {
    const [recipes, history] = await Promise.all([this.store.recipes(), this.store.list()]);
    this.savedRecipes = new Map(recipes.map((entry) => [entry.id, validateRecipe(entry.recipe)]));
    this.templates = [
      ...WORKFLOW_TEMPLATES,
      ...recipes.map(({ id, recipe }) => ({
        id: `saved:${id}`,
        title: recipe.name,
        description: 'Your saved settings and ordered workflow steps.',
        category: 'Your workflows',
        icon: 'guide',
      })),
    ];
    this.history = history;
    this.publish();
  }
  scopeMatches() {
    const run = this.active;
    if (!run || run.workspaceScope || run.documentId === this.studio.document.id) return true;
    // Rendering a result must not serialize a multi-megabyte recovery journal.
    // Step status is refreshed by every engine transition and lightweight snapshot.
    if (run.resultIndexSource !== run.results) {
      run.resultIndexSource = run.results;
      run.resultIds = new Set(run.results.map((item) => item.id));
    }
    return !!run.outputReviewAllowed && run.resultIds.has(this.studio.document.id);
  }
  rememberSnapshot(run, snapshot) {
    run.lastStatus = snapshot.status;
    run.outputReviewAllowed = snapshot.steps
      .filter((step) => !['succeeded', 'skipped', 'cancelled'].includes(step.status))
      .every((step) => step.id === 'review');
    return snapshot;
  }
  environment() {
    const valid = this.ensurePlan();
    return {
      now_ms: (this.clock = Math.max(this.clock, Date.now())),
      capabilities: ['editor', ...(this.studio.projectLibrary?.available ? ['projects'] : [])],
      conditions: {
        idle: !this.studio.busy && !this.studio.storage?.busy && !this.studio.projectLibrary?.busy,
        has_pages: this.studio.document.pages.length > 0,
        has_pdf: !!this.studio.page?.pdfSourceId,
        scope_matches: this.scopeMatches(),
        batch_valid: valid,
        cleanup_enabled: this.active?.config.cleanup === true,
        ocr_enabled: this.active?.config.ocr === true,
        project_storage: this.studio.projectLibrary?.available === true,
      },
    };
  }
  engineSnapshot() {
    const run = this.active;
    return run
      ? this.rememberSnapshot(run, parse(run.engine.snapshot(JSON.stringify(this.environment()))))
      : null;
  }
  snapshot() {
    return workflowPresentation(this);
  }
  currentStep() {
    const value = this.engineSnapshot();
    return value?.steps.find((step) => step.id === value.current_step) || null;
  }
  isBatch() {
    return (
      !!this.active &&
      this.active.documentId === this.studio.document.id &&
      this.active.definition.steps.some((step) => step.operation?.key?.startsWith('batch.'))
    );
  }
  ensurePlan() {
    if (
      !this.active ||
      !this.isBatch() ||
      terminal(this.active.lastStatus) ||
      this.active.outputReviewAllowed
    )
      return this.studio.document.pages.length > 0;
    if (!this.scopeMatches()) return false;
    const studio = this.studio,
      document = studio.document,
      selection = studio.selection;
    const key = [
      document,
      selection,
      selection.size,
      studio.selectionRevision,
      studio.selectedId,
      this.configRevision,
    ];
    if (this.planCache?.key.every((value, i) => value === key[i])) return this.planCache.valid;
    if (studio.scanBatch.busy) return !!studio.scanBatch.plan?.canApply;
    const cache = (this.planCache = { key, valid: false, error: '' });
    try {
      const current = studio.scanBatch.plan;
      const selectionKey =
        this.active.config.scope === 'selection' ? [...selection].sort().join(',') : '';
      if (
        current &&
        studio.scanBatch.planSource === document &&
        current.id === this.active.planId &&
        this.planConfigRevision === this.configRevision &&
        this.planSelectionKey === selectionKey
      ) {
        cache.valid = current.canApply;
        return cache.valid;
      }
      const config = Object.fromEntries(
        Object.entries(this.active.config).filter(([name]) => batchKeys.has(name)),
      );
      const plan = studio.scanBatch.preview(config, { id: this.active.planId });
      this.planConfigRevision = this.configRevision;
      this.planSelectionKey = selectionKey;
      cache.valid = plan.canApply;
      this.active.config.separatorIds = [...studio.scanBatch.recipe.separatorIds];
      this.active.config.contentPageIds = [...studio.scanBatch.recipe.contentPageIds];
      this.active.config.confirmedSeparatorIds = [...studio.scanBatch.recipe.confirmedSeparatorIds];
    } catch (error) {
      studio.scanBatch.plan = null;
      studio.scanBatch.planSource = null;
      cache.error = error.message || String(error);
    }
    return cache.valid;
  }
  batchView() {
    const studio = this.studio;
    if (!this.isBatch() || terminal(this.active.lastStatus) || this.active.outputReviewAllowed)
      return {
        valid: studio.document.pages.length > 0,
        summary: '',
        warnings: [],
        documents: [],
        pages: [],
        totalPages: 0,
        pageOffset: 0,
        hasPrevious: false,
        hasNext: false,
      };
    const valid = this.ensurePlan(),
      batch = studio.scanBatch,
      plan = batch.plan;
    const review = batch.review(),
      filter = this.active.config.reviewFilter;
    if (
      this.reviewRowsCache?.document !== studio.document ||
      this.reviewRowsCache?.review !== review ||
      this.reviewRowsCache?.filter !== filter ||
      this.reviewRowsCache?.plan !== plan
    ) {
      const findings = new Map(review.findings.map((item) => [item.pageId, item.issues]));
      const separators = new Set([
        ...(plan?.separatorPageIds || []),
        ...this.active.config.separatorIds,
      ]);
      const confirmed = new Set(this.active.config.confirmedSeparatorIds);
      const content = new Set(this.active.config.contentPageIds);
      const rows = studio.document.pages
        .map((page, index) => {
          const issues = [...(findings.get(page.id) || [])];
          if (separators.has(page.id))
            issues.push({
              code: 'separator',
              message: confirmed.has(page.id)
                ? 'Confirmed separator'
                : 'Separator — review and confirm before creating documents',
            });
          else if (content.has(page.id))
            issues.push({ code: 'content', message: 'Keep as document content' });
          return { id: page.id, name: `${index + 1}. ${page.name}`, index: index + 1, issues };
        })
        .filter(
          (row) =>
            filter === 'all' ||
            (filter === 'flagged'
              ? findings.get(row.id)?.length
              : row.issues.some((issue) => issue.code === filter)),
        );
      this.reviewRowsCache = {
        document: studio.document,
        review,
        filter,
        plan,
        rows,
        pageNames: new Map(studio.document.pages.map((page) => [page.id, page.name])),
      };
    }
    const rows = this.reviewRowsCache.rows,
      offset = Math.min(this.pageWindow * 24, Math.max(0, Math.ceil(rows.length / 24) - 1) * 24);
    const organizes = this.active.definition.steps.some((step) =>
      ['batch.order', 'batch.create'].includes(step.operation?.key),
    );
    const outputs = organizes ? plan?.outputs || [] : [],
      documentOffset = Math.min(
        this.documentWindow * 24,
        Math.max(0, Math.ceil(outputs.length / 24) - 1) * 24,
      );
    return {
      valid,
      hasSeparators: !!plan?.separatorPageIds.length,
      summary: plan
        ? `${organizes ? `${plan.pageCount} pages → ${plan.outputs.length} documents` : `${plan.pageCount} selected pages`} · ${review.flaggedCount} pages need review${plan.excludedPageIds.length ? ` · ${plan.excludedPageIds.length} separators omitted from outputs` : ''}`
        : 'Choose pages and resolve the settings to preview the batch.',
      warnings: [
        ...(this.planCache?.error ? [this.planCache.error] : []),
        ...(plan?.issues || []).map((item) => item.message),
      ],
      documents: outputs.slice(documentOffset, documentOffset + 24).map((item) => {
        const first = this.reviewRowsCache.pageNames.get(item.pageIds[0]) || 'First page';
        const last = this.reviewRowsCache.pageNames.get(item.pageIds.at(-1)) || 'Last page';
        return {
          id: item.id,
          name: item.title,
          pageCount: item.pageCount,
          message:
            item.pageCount === 1
              ? String(first).slice(0, 180)
              : `${String(first).slice(0, 180)} → ${String(last).slice(0, 180)}`,
        };
      }),
      documentTotal: outputs.length,
      documentOffset,
      hasPreviousDocuments: documentOffset > 0,
      hasNextDocuments: documentOffset + 24 < outputs.length,
      pages: rows.slice(offset, offset + 24).map((row) => ({
        ...row,
        issues: row.issues.map((item) => item.message),
        selected: studio.selectedId === row.id,
      })),
      totalPages: rows.length,
      pageOffset: offset,
      hasPrevious: offset > 0,
      hasNext: offset + 24 < rows.length,
    };
  }
  async persist(run = this.active) {
    if (!run) return;
    const checkpoint = parse(run.engine.checkpoint());
    const record = {
      version: 1,
      id: run.id,
      title: run.template.title,
      templateId: run.templateId,
      baseTemplateId: run.baseTemplateId,
      documentId: run.documentId,
      originDocumentId: run.originDocumentId || run.documentId,
      workspaceScope: run.workspaceScope,
      documentRevision: this.studio.assets.library?.revisions.get(run.documentId) || null,
      documentModified: this.studio.document.modified,
      definition: run.definition,
      checkpoint,
      config: structuredClone(run.config),
      planId: run.planId,
      results: structuredClone(run.results),
      tasks: structuredClone(run.tasks),
      lastResult: structuredClone(run.lastResult),
      resultCount: run.results.length,
      status: parse(run.engine.snapshot(JSON.stringify(this.environment()))).status,
    };
    const batch =
      this.isBatch() && run === this.active
        ? this.studio.scanBatch.checkpoint()
        : Promise.resolve(run.savedBatch || null);
    // Attach immediately: an older serialized write may still be pending when
    // source validation rejects this asynchronously computed batch checkpoint.
    batch.catch(() => {});
    const write = this.writeChain
      .catch(() => {})
      .then(async () => {
        record.batch = await batch;
        run.savedBatch = record.batch;
        return this.store.save(record);
      });
    this.writeChain = write;
    try {
      await write;
    } catch (error) {
      if (run === this.active) {
        this.pendingJournal = { run };
        this.error = `Workflow recovery could not be saved: ${messageText(error)} Retry saving before continuing.`;
        this.publish();
      }
      throw error;
    }
  }
  enqueueTransition(operation) {
    const result = this.transitionChain.catch(() => {}).then(operation);
    this.transitionChain = result;
    return result;
  }
  async saveRun(run) {
    try {
      await this.persist(run);
      if (this.pendingJournal?.run === run) this.pendingJournal = null;
    } catch (error) {
      if (run === this.active) {
        this.pendingJournal = { run };
        this.error = `Workflow recovery could not be saved: ${messageText(error)} Retry saving before continuing.`;
        this.publish();
      }
      throw error;
    }
  }
  assertSwitchable() {
    if (this.pendingJournal)
      throw new Error('Retry saving workflow recovery before switching tasks.');
    if (
      this.studio.busy ||
      this.effects.size ||
      this.manualOperations.size ||
      this.engineSnapshot()?.active_steps?.length
    )
      throw new Error('Finish or cancel the current operation before choosing another workflow.');
  }
  start(templateId, override = {}) {
    return this.enqueueTransition(async () => {
      this.switching = true;
      try {
        if (!this.runtime.StudioWorkflowEngine)
          throw new Error('Reload Pdf Studio to load the workflow engine.');
        this.assertSwitchable();
        let template,
          baseTemplateId = templateId,
          config = {};
        if (templateId.startsWith('saved:')) {
          const recipe = this.savedRecipes.get(templateId.slice(6));
          if (!recipe) throw new Error('This saved workflow is no longer available.');
          baseTemplateId = recipe.templateId;
          config = recipe.config;
          template =
            baseTemplateId === 'custom'
              ? {
                  id: 'custom',
                  title: recipe.name,
                  description: 'Your reusable sequence of document tools.',
                  category: 'Your workflows',
                }
              : { ...resolveWorkflow(baseTemplateId), title: recipe.name };
        } else if (templateId === 'custom')
          template = {
            id: 'custom',
            title: override.recipeName || 'My workflow',
            description: 'A reusable sequence of document tools.',
            category: 'Your workflows',
          };
        else template = resolveWorkflow(templateId);
        // Area-level Guide me links resolve to the same canonical task identity
        // as a named action. Saved recipes retain their own library identity.
        if (!templateId.startsWith('saved:')) templateId = template.id;
        baseTemplateId = template.id;
        const id = crypto.randomUUID();
        config = {
          ...structuredClone(DEFAULT_WORKFLOW_CONFIG),
          ...template.defaults,
          ...config,
          ...override,
        };
        const definition = definitionFor(template, config);
        const workspaceScope =
          !!template.guideId && ['open', 'projects', 'files'].includes(template.feature.id);
        const sourceDocument = this.studio.document;
        const scope = workspaceScope ? `workspace:${id}` : `document:${sourceDocument.id}`;
        // Construct and validate first. A bad recipe must leave the current engine usable.
        const engine = new this.runtime.StudioWorkflowEngine(
          JSON.stringify(definition),
          id,
          scope,
          '{}',
        );
        const previous = this.active;
        try {
          await this.studio.projectLibrary.flush();
          this.assertSwitchable();
          if (previous) {
            if (!terminal(this.engineSnapshot().status))
              previous.engine.send(
                JSON.stringify({ type: 'pause' }),
                JSON.stringify(this.environment()),
              );
            await this.saveRun(previous);
          }
          this.assertSwitchable();
          if (this.studio.document !== sourceDocument || this.active !== previous)
            throw abortError();
        } catch (error) {
          engine.free?.();
          throw error;
        }
        this.active = {
          id,
          templateId,
          baseTemplateId,
          template,
          definition,
          config,
          documentId: this.studio.document.id,
          originDocumentId: sourceDocument.id,
          workspaceScope,
          planId: crypto.randomUUID(),
          tasks: {},
          results: [],
          lastResult: null,
          engine,
          undispatched: new Map(),
          pauseRequested: false,
          stopRequested: false,
        };
        previous?.engine.free?.();
        this.configRevision++;
        this.settingsRevision++;
        this.planCache = null;
        this.reviewRowsCache = null;
        this.pageWindow = 0;
        this.documentWindow = this.resultWindow = 0;
        this.library = false;
        this.error = null;
        this.recoveryWarning = '';
        this.message = 'Work through the task here, or open its manual tool and return when ready.';
        await this.applyTransition({ type: 'poll' }, { run: this.active });
        this.publish();
      } finally {
        this.switching = false;
      }
    });
  }
  restore(id, { openDocument = true } = {}) {
    return this.enqueueTransition(async () => {
      this.switching = true;
      try {
        this.assertSwitchable();
        const saved = await this.store.load(id);
        if (!saved || saved.version !== 1) throw new Error('This saved workflow is unavailable.');
        if (saved.documentId !== this.studio.document.id && !openDocument) return;
        const baseId = saved.baseTemplateId || saved.templateId;
        const template =
          baseId === 'custom' || saved.templateId === 'custom'
            ? {
                id: 'custom',
                title: saved.title,
                description: saved.definition.summary,
                category: 'Your workflows',
              }
            : { ...resolveWorkflow(baseId), title: saved.title };
        const allowed = new Set([
          'editor.command',
          'editor.edit',
          'editor.annotate',
          ...RECIPE_OPERATIONS.map((item) => item.id),
        ]);
        if (
          saved.definition.steps.some(
            (step) => step.operation.kind === 'activity' && !allowed.has(step.operation.key),
          )
        )
          throw new Error('The saved workflow contains an unsupported activity.');
        const workspaceScope =
          !!template.guideId && ['open', 'projects', 'files'].includes(template.feature.id);
        const originDocumentId = saved.originDocumentId || saved.documentId;
        if (
          typeof originDocumentId !== 'string' ||
          !originDocumentId ||
          originDocumentId.length > 256
        )
          throw new Error('The saved workflow document binding is invalid.');
        const expectedScope = workspaceScope
          ? `workspace:${saved.id}`
          : `document:${originDocumentId}`;
        if (saved.checkpoint.run_id !== saved.id)
          throw new Error('The saved workflow identity is inconsistent.');
        const engine = this.runtime.StudioWorkflowEngine.restore(
          JSON.stringify(saved.definition),
          JSON.stringify(saved.checkpoint),
          expectedScope,
        );
        this.clock = Math.max(this.clock, saved.checkpoint.clock_ms || 0);
        const previous = this.active;
        try {
          this.assertSwitchable();
          if (previous) {
            if (!terminal(this.engineSnapshot().status))
              previous.engine.send(
                JSON.stringify({ type: 'pause' }),
                JSON.stringify(this.environment()),
              );
            await this.saveRun(previous);
          }
          if (saved.documentId !== this.studio.document.id)
            await this.studio.projectLibrary.open(saved.documentId);
          if (this.studio.document.id !== saved.documentId)
            throw new Error('The source document could not be restored.');
          this.assertSwitchable();
          if (this.active !== previous) throw abortError();
        } catch (error) {
          engine.free?.();
          throw error;
        }
        this.active = {
          id: saved.id,
          templateId: saved.templateId,
          baseTemplateId: baseId,
          template,
          definition: saved.definition,
          config: { ...structuredClone(DEFAULT_WORKFLOW_CONFIG), ...saved.config },
          documentId: saved.documentId,
          originDocumentId,
          workspaceScope,
          engine,
          planId: saved.planId,
          tasks: saved.tasks || {},
          results: saved.results || [],
          lastResult: saved.lastResult,
          savedBatch: saved.batch,
          undispatched: new Map(),
          pauseRequested: false,
          stopRequested: false,
        };
        previous?.engine.free?.();
        this.library = false;
        this.configRevision++;
        this.settingsRevision++;
        this.planCache = null;
        this.reviewRowsCache = null;
        this.pageWindow = 0;
        this.documentWindow = this.resultWindow = 0;
        const revision = this.studio.assets.library?.revisions.get(this.studio.document.id) || null;
        this.recoveryWarning =
          saved.documentRevision && saved.documentRevision !== revision
            ? 'The document changed after this workflow was saved. Inspect the current pages and confirm recovery before continuing.'
            : '';
        if (saved.batch) {
          try {
            const result = await this.studio.scanBatch.restore(saved.batch);
            if (!result.restored)
              this.recoveryWarning =
                'The saved page plan belongs to an earlier revision. Review the current pages and rebuild the preview before continuing.';
            else this.active.config = { ...this.active.config, ...this.studio.scanBatch.recipe };
          } catch (error) {
            this.recoveryWarning = `The saved page plan could not be restored: ${messageText(error)} Review the current pages before continuing.`;
          }
        }
        this.engineSnapshot();
        this.error = null;
        this.message = 'Saved workflow restored. Review its current step, then resume.';
        this.publish();
      } finally {
        this.switching = false;
      }
    });
  }
  transition(command, options = {}) {
    const run = options.run || this.active;
    return this.enqueueTransition(() => this.applyTransition(command, { ...options, run }));
  }
  async applyTransition(
    command,
    { run = this.active, execute = true, durable = true, issued = null } = {},
  ) {
    if (!run || run !== this.active) throw abortError();
    // Receipts and cancellation must never be discarded because persistence is
    // temporarily unavailable. New work and resume remain blocked by the journal.
    if (this.pendingJournal && !['complete', 'cancel', 'pause'].includes(command.type))
      throw new Error('Retry saving workflow recovery before continuing.');
    if (
      run.stopRequested &&
      ['start', 'acknowledge', 'resume', 'retry', 'reconcile'].includes(command.type)
    )
      throw abortError();
    if (run.pauseRequested && ['start', 'acknowledge'].includes(command.type)) throw abortError();
    const result = parse(
      run.engine.send(JSON.stringify(command), JSON.stringify(this.environment())),
    );
    this.rememberSnapshot(run, result.snapshot);
    run.undispatched ||= new Map();
    for (const effect of result.effects) {
      if (effect.kind === 'activity') {
        run.undispatched.set(effect.ticket, {
          effect,
          execute,
          document: this.studio.document,
          settingsRevision: this.settingsRevision,
          selectionKey:
            run.config.scope === 'selection' ? [...this.studio.selection].sort().join(',') : null,
        });
        issued?.(effect);
      } else if (effect.kind === 'cancel_activity') this.abortEffect(effect.ticket);
    }
    if (command.type === 'complete') run.undispatched.delete(command.ticket);
    if (command.type === 'resume') run.pauseRequested = false;
    // An effect that never reached an executor can be cancelled with certainty,
    // even if its start checkpoint was the failed write. Executing receipts are
    // kept alive so an operation that committed while stopping is not lost.
    if (command.type === 'cancel') {
      for (const [ticket, pending] of [...run.undispatched]) {
        const step = this.engineSnapshot().steps.find((step) => step.id === pending.effect.step_id);
        if (step?.status !== 'cancelling') continue;
        const settled = parse(
          run.engine.send(
            JSON.stringify({
              type: 'complete',
              ticket,
              outcome: { kind: 'cancelled', message: 'Cancelled before execution.' },
            }),
            JSON.stringify(this.environment()),
          ),
        );
        this.rememberSnapshot(run, settled.snapshot);
        run.undispatched.delete(ticket);
        for (const operation of this.manualOperations)
          if (operation.effect?.ticket === ticket) {
            operation.settled = true;
            this.manualOperations.delete(operation);
          }
      }
    }
    if (durable || result.effects.length || this.pendingJournal) await this.saveRun(run);
    await this.dispatchReady(run);
    this.publish();
    return { ...result, snapshot: this.engineSnapshot() };
  }
  abortEffect(ticket) {
    const pending = this.effects.get(ticket);
    pending?.abort.abort(abortError());
    for (const wake of pending?.waiters.splice(0) || []) wake();
    for (const operation of this.manualOperations)
      if (operation.effect?.ticket === ticket) operation.cancelled = true;
  }
  async dispatchReady(run) {
    if (run !== this.active || this.pendingJournal || run.pauseRequested || run.stopRequested)
      return;
    const snapshot = this.engineSnapshot();
    if (['paused', 'cancelled', 'cancelling'].includes(snapshot.status)) return;
    for (const [ticket, pending] of [...(run.undispatched || [])]) {
      if (run.undispatched.get(ticket) !== pending) continue;
      const step = snapshot.steps.find((step) => step.id === pending.effect.step_id);
      if (step?.status !== 'running') {
        run.undispatched.delete(ticket);
        continue;
      }
      if (!pending.execute || pending.effect.activity.startsWith('editor.')) continue;
      const stale =
        pending.document !== this.studio.document ||
        pending.settingsRevision !== this.settingsRevision ||
        (pending.selectionKey !== null &&
          pending.selectionKey !== [...this.studio.selection].sort().join(',')) ||
        !this.scopeMatches();
      const outputCount =
        pending.effect.activity === 'batch.create' && this.studio.scanBatch.plan
          ? new Set([
              ...run.results.map((item) => item.id),
              ...this.studio.scanBatch.plan.outputs.map((item) => item.id),
            ]).size
          : 0;
      if (outputCount > 1000) {
        await this.applyTransition(
          {
            type: 'complete',
            ticket,
            outcome: {
              kind: 'failed',
              retryable: false,
              message:
                'A workflow can retain up to 1,000 output documents. Choose a smaller page range or start another workflow.',
            },
          },
          { run },
        );
        continue;
      }
      if (stale) {
        // No host work has run, so this is a safe cancelled attempt, not a
        // fabricated success or an ambiguous retry of a partial mutation.
        await this.applyTransition(
          {
            type: 'complete',
            ticket,
            outcome: {
              kind: 'cancelled',
              message:
                'The pages or settings changed before execution. Review the current step and try again.',
            },
          },
          { run },
        );
        continue;
      }
      if (run !== this.active || this.pendingJournal || run.pauseRequested || run.stopRequested)
        return;
      run.undispatched.delete(ticket);
      this.launch(pending.effect, run);
    }
  }
  retryJournal() {
    const run = this.active;
    return this.enqueueTransition(async () => {
      if (!run || run !== this.active || this.pendingJournal?.run !== run) return;
      await this.saveRun(run);
      this.error = null;
      await this.dispatchReady(run);
      this.publish();
    });
  }
  launch(effect, run) {
    if (
      effect.kind !== 'activity' ||
      this.effects.has(effect.ticket) ||
      effect.activity.startsWith('editor.') ||
      run !== this.active ||
      run.stopRequested ||
      run.pauseRequested ||
      this.pendingJournal
    )
      return;
    const abort = new AbortController(),
      state = { abort, waiters: [], run };
    this.effects.set(effect.ticket, state);
    const task = (run.tasks[effect.step_id] ||= {});
    const beforePage = async (position = {}) => {
      const paused = () => run.pauseRequested || run.lastStatus === 'paused';
      if (run === this.active && paused()) await position.checkpoint?.();
      while (run === this.active && paused() && !abort.signal.aborted)
        await new Promise((resolve) => state.waiters.push(resolve));
      if (abort.signal.aborted || run !== this.active || run.stopRequested)
        throw abort.signal.reason || abortError();
    };
    let lastProgress = 0;
    const progress = (completed, total, message) => {
      if (run !== this.active || (Date.now() - lastProgress < 80 && completed !== total)) return;
      lastProgress = Date.now();
      // Progress shares the transition queue but does not write a full journal.
      // A late worker update is harmless after cancellation or completion.
      this.transition(
        {
          type: 'progress',
          ticket: effect.ticket,
          completed,
          total,
          message: messageText(message),
        },
        { run, durable: false },
      ).catch(() => {});
    };
    const context = {
      config: structuredClone(run.config),
      signal: abort.signal,
      task,
      progress,
      beforePage,
      saveProgress: () =>
        this.enqueueTransition(async () => {
          if (run !== this.active) throw abortError();
          await this.saveRun(run);
          await this.dispatchReady(run);
        }),
    };
    const source = this.studio.document;
    state.promise = (async () => {
      let outcome;
      try {
        const output = await this.studio.run(
          effect.activity === 'batch.create'
            ? 'Creating organized documents…'
            : 'Processing workflow…',
          () => executeWorkflowActivity(this.studio, effect, context),
          { rethrow: true },
        );
        const { outputs, ...receipt } = output || {};
        if (receipt.message) receipt.message = messageText(receipt.message);
        if (Array.isArray(receipt.warnings)) {
          receipt.warningCount = receipt.warnings.length;
          receipt.warnings = receipt.warnings.slice(0, 20).map(messageText);
        }
        // Project creation already committed atomically. Retain its identifiers
        // even if a later document flush or workflow journal write fails.
        if (outputs) {
          // Reconciliation can return the same durable project IDs. Replace
          // those receipts while retaining earlier outputs from other steps.
          const retained = new Map(run.results.map((item) => [item.id, item]));
          for (const item of outputs) retained.set(item.id, item);
          run.results = [...retained.values()];
          receipt.documentCount = outputs.length;
          receipt.outputKey = effect.idempotency_key;
        }
        if (effect.activity === 'batch.order') {
          run.config.order = 'original';
          run.config.frontCount = null;
          this.configRevision++;
          this.settingsRevision++;
        }
        run.lastResult = receipt;
        await this.studio.projectLibrary.flush({ duringOperation: true });
        outcome = { kind: 'succeeded', output: receipt };
      } catch (error) {
        outcome =
          error?.name === 'AbortError'
            ? { kind: 'cancelled', message: 'Stopped. Completed work is retained.' }
            : {
                kind: 'failed',
                message: messageText(error),
                retryable: false,
                uncertain: effect.activity === 'batch.create' || this.studio.document !== source,
              };
        this.error = error?.name === 'AbortError' ? null : outcome.message;
      }
      try {
        if (this.active !== run) return;
        this.planCache = null;
        await this.transition({ type: 'complete', ticket: effect.ticket, outcome }, { run });
      } catch (error) {
        this.error = `The operation finished, but its recovery record could not be saved: ${messageText(error)}`;
      } finally {
        this.effects.delete(effect.ticket);
        this.publish();
      }
    })();
  }
  /** Called by the shared command/chooser completion bridge. It does not record
   * command arguments, text, file bytes, passwords or provider credentials. */
  beginCommand(command) {
    if (
      !this.active ||
      this.active.stopRequested ||
      this.active.pauseRequested ||
      this.effects.size ||
      this.studio.busy ||
      !this.scopeMatches()
    )
      return null;
    const current = this.currentStep();
    if (!current?.can_start) return null;
    const activity = this.active.definition.steps.find((step) => step.id === current.id)?.operation;
    let matches = false;
    if (activity?.key === 'editor.command') {
      const template = resolveWorkflow(`tool:${activity.input.guideId}`);
      matches =
        toolCommandMatches(template, command) &&
        (this.runtime.studioWorkflowMatches?.(template.guideId, JSON.stringify(command)) ?? true);
    } else if (activity?.key === 'editor.edit') matches = contentEditCommandMatches(command);
    else if (activity?.key === 'editor.annotate') matches = reviewEditCommandMatches(command);
    if (!matches) return null;
    if (this.pendingJournal || this.switching || this.manualOperations.size)
      throw new Error(
        'Finish the pending workflow operation or retry saving recovery before continuing.',
      );
    this.library = false;
    const run = this.active;
    const operation = {
      run,
      effect: null,
      stepId: current.id,
      cancelled: false,
      executing: false,
      settled: false,
      settingsRevision: this.settingsRevision,
      before: {
        document: this.studio.document,
        pageId: this.studio.selectedId,
        pageCount: this.studio.document.pages.length,
        sourceId: this.studio.page?.pdfSourceId,
      },
    };
    this.manualOperations.add(operation);
    // Return synchronously so file pickers retain the browser user gesture.
    // The bridge awaits ready and revalidates immediately before document I/O.
    operation.ready = this.enqueueTransition(async () => {
      this.validateCommand(operation, { execute: false });
      await this.studio.projectLibrary.flush({ duringOperation: true });
      this.validateCommand(operation, { execute: false });
      await this.applyTransition(
        { type: 'start', step_id: operation.stepId },
        {
          run,
          execute: false,
          issued: (effect) => {
            if (effect.step_id === operation.stepId) operation.effect = effect;
          },
        },
      );
      if (!operation.effect) throw new Error('The workflow did not issue an operation ticket.');
    });
    operation.ready.catch((error) => {
      operation.readyError = error;
      if (!operation.effect) this.manualOperations.delete(operation);
    });
    this.publish();
    return operation;
  }
  deferCommand(operation, importHandle) {
    operation.deferredImport = importHandle;
    if (
      operation.settled ||
      operation.cancelled ||
      operation.run !== this.active ||
      operation.run.stopRequested
    )
      importHandle.cancel();
    return importHandle.completion.then((result) => {
      if (operation.settled || operation.run !== this.active) throw abortError();
      if (typeof result?.documentId !== 'string' || !result.documentId)
        throw new Error('The completed import did not identify its document.');
      operation.deferredDocumentId = result.documentId;
      return result;
    });
  }
  validateCommand(operation, { execute = true } = {}) {
    if (
      operation.settled ||
      operation.cancelled ||
      operation.run !== this.active ||
      this.pendingJournal ||
      operation.run.stopRequested ||
      operation.run.pauseRequested ||
      this.switching ||
      !this.scopeMatches() ||
      this.studio.document !== operation.before.document ||
      this.studio.selectedId !== operation.before.pageId ||
      operation.settingsRevision !== this.settingsRevision ||
      this.studio.busy ||
      this.studio.storage?.busy ||
      this.studio.projectLibrary?.busy ||
      ['paused', 'cancelled', 'cancelling'].includes(this.engineSnapshot().status)
    )
      throw new DOMException(
        'The workflow or selected document changed while waiting. The operation was cancelled.',
        'AbortError',
      );
    if (execute) {
      const step = this.engineSnapshot().steps.find((step) => step.id === operation.stepId);
      if (!operation.effect || step?.status !== 'running' || operation.executing)
        throw new DOMException('This workflow operation is no longer available.', 'AbortError');
      operation.executing = true;
      operation.run.undispatched.delete(operation.effect.ticket);
    }
  }
  canRebindDocument(run, effect) {
    if (effect.activity !== 'editor.command') return false;
    const guideId = run.definition.steps.find((step) => step.id === effect.step_id)?.operation
      ?.input?.guideId;
    if (!guideId) return false;
    try {
      return ['open', 'projects', 'files'].includes(resolveWorkflow(`tool:${guideId}`).feature.id);
    } catch {
      return false;
    }
  }
  rebindDocument(run) {
    if (run.documentId === this.studio.document.id) return;
    // The Rust scope remains the immutable run origin. Only a successful known
    // workspace tool moves the host binding for subsequent document operations.
    run.originDocumentId ||= run.documentId;
    run.documentId = this.studio.document.id;
    run.planId = crypto.randomUUID();
    run.savedBatch = null;
    run.config.separatorIds = [];
    run.config.contentPageIds = [];
    run.config.confirmedSeparatorIds = [];
    // Per-page activity cursors describe the previous source; completed engine
    // step receipts and created output projects remain part of the run history.
    run.tasks = {};
    this.configRevision++;
    this.settingsRevision++;
    this.planCache = null;
    this.reviewRowsCache = null;
    this.pageWindow = 0;
    this.documentWindow = 0;
  }
  async finishCommand(operation, status, message = '') {
    if (!operation || operation.settled || operation.finishing) return;
    operation.finishing = true;
    if (status === 'cancelled' || (!operation.executing && status === 'failed'))
      operation.cancelled = true;
    try {
      try {
        await operation.ready;
      } catch {
        /* An issued ticket still needs a receipt. */
      }
      const { run, effect, before } = operation;
      if (!effect || operation.settled || run !== this.active) return;
      let outcome;
      if (status === 'succeeded' && operation.executing) {
        const canRebind = this.canRebindDocument(run, effect);
        if (
          operation.deferredDocumentId &&
          this.studio.document.id !== operation.deferredDocumentId
        )
          outcome = {
            kind: 'failed',
            message:
              'The imported document is no longer active. Inspect its result before resolving this step.',
            uncertain: true,
          };
        else if (!run.workspaceScope && !canRebind && this.studio.document.id !== run.documentId)
          outcome = {
            kind: 'failed',
            message:
              'The active document changed. Inspect the original document before resolving this step.',
            uncertain: true,
          };
        else if (
          ['editor.edit', 'editor.annotate'].includes(effect.activity) &&
          this.studio.document === before.document
        )
          outcome = {
            kind: 'failed',
            message: 'No document change was committed. Complete the edit in the tool panel.',
            retryable: false,
          };
        else {
          try {
            const output = {
              message: messageText(this.studio.status || 'The tool completed successfully.'),
              pageCountBefore: before.pageCount,
              pageCountAfter: this.studio.document.pages.length,
              documentChanged: this.studio.document !== before.document,
            };
            run.lastResult = output;
            await this.studio.projectLibrary.flush({ duringOperation: true });
            if (
              operation.deferredDocumentId &&
              this.studio.document.id !== operation.deferredDocumentId
            )
              throw new Error(
                'The active project changed while saving the imported document. Inspect the import before resolving this step.',
              );
            if (run.workspaceScope || canRebind) this.rebindDocument(run);
            outcome = { kind: 'succeeded', output };
          } catch (error) {
            outcome = { kind: 'failed', message: messageText(error), uncertain: true };
          }
        }
      } else if (
        status === 'cancelled' &&
        operation.deferredImport &&
        this.studio.document !== before.document
      )
        outcome = {
          kind: 'failed',
          message:
            'The remaining import was cancelled. Pages already imported are retained; inspect them before retrying this step.',
          retryable: false,
          uncertain: true,
        };
      else if (!operation.executing || status === 'cancelled')
        outcome = {
          kind: 'cancelled',
          message:
            'The chooser or operation was cancelled before completion. Try again when ready.',
        };
      else
        outcome = {
          kind: 'failed',
          message: messageText(message),
          retryable: false,
          uncertain: this.studio.document !== before.document,
        };
      this.planCache = null;
      await this.transition({ type: 'complete', ticket: effect.ticket, outcome }, { run });
    } finally {
      operation.settled = true;
      operation.deferredImport = null;
      this.manualOperations.delete(operation);
      this.publish();
    }
  }
  handle(command) {
    // Pause/resume/cancel must remain reachable while an activity is awaiting a
    // worker. Ordinary user intents serialize against configuration and saves.
    if (['pause', 'resume', 'cancel'].includes(command.action))
      return this.control(command).catch((error) => this.failed(error));
    const result = this.commandChain.catch(() => {}).then(() => this.perform(command));
    this.commandChain = result;
    return result.catch((error) => this.failed(error));
  }
  failed(error) {
    this.error = error.message || String(error);
    this.publish();
    return { error: this.error };
  }
  requireBinding(command, step = false) {
    if (
      !this.active ||
      (command.runId && command.runId !== this.active.id) ||
      (step && command.stepId && command.stepId !== this.currentStep()?.id)
    )
      throw new Error('This workflow view changed. Use the current step.');
  }
  async control(command) {
    this.requireBinding(command);
    const run = this.active;
    if (command.action === 'resume' && this.recoveryWarning)
      throw new Error('Review the changed document and confirm recovery first.');
    // Intent takes effect immediately, even while a prior journal write is
    // pending. The engine transition still runs in durable serial order.
    if (command.action === 'pause') run.pauseRequested = true;
    if (command.action === 'cancel') {
      run.stopRequested = true;
      for (const [ticket, state] of this.effects) if (state.run === run) this.abortEffect(ticket);
      for (const operation of this.manualOperations)
        if (operation.run === run) {
          operation.cancelled = true;
          operation.deferredImport?.cancel();
        }
    }
    const result = this.transition({ type: command.action }, { run });
    if (command.action === 'cancel' && this.studio.cameraOpen)
      Promise.resolve(this.dispatchCommand?.({ type: 'camera-close' })).catch((error) =>
        this.failed(error),
      );
    const transition = await result;
    if (command.action === 'resume')
      for (const state of this.effects.values()) for (const wake of state.waiters.splice(0)) wake();
    return transition;
  }
  async perform(command) {
    if (command.action === 'open') {
      this.library = true;
      await this.refreshLibrary();
      this.publish();
      return;
    }
    if (command.action === 'close' || command.action === 'background') {
      this.library = false;
      this.publish();
      return;
    }
    if (command.action === 'start') return this.start(command.templateId);
    if (command.action === 'restore') return this.restore(command.runId);
    if (command.action === 'import-recipe') {
      this.pickers.workflowRecipe?.click();
      return;
    }
    this.requireBinding(
      command,
      ['advance', 'configure', 'execute', 'select-page'].includes(command.action),
    );
    if (
      this.pendingJournal &&
      !(command.action === 'execute' && command.operationId === 'retry-journal')
    )
      throw new Error('Retry saving workflow recovery before continuing.');
    if (this.studio.busy)
      throw new Error('Wait for the current page operation, or pause or stop the workflow.');
    this.error = null;
    switch (command.action) {
      case 'configure':
        return this.configure(command.key, command.value);
      case 'advance': {
        const step = this.currentStep();
        if (this.recoveryWarning)
          throw new Error('Confirm the recovered document state before continuing.');
        if (!this.snapshot().active.current.canAdvance)
          throw new Error('Complete the current step and resolve its requirements first.');
        if (step.id === 'build') return this.start('custom', this.active.config);
        if (this.studio.cameraOpen) await this.dispatchCommand?.({ type: 'camera-close' });
        return this.transition({
          type: 'acknowledge',
          step_id: step.id,
          output: { reviewed: true },
        });
      }
      case 'retry':
        return this.transition({ type: 'retry', step_id: this.currentStep().id });
      case 'show-tool':
        this.library = false;
        this.publish();
        return;
      case 'select-page':
        if (!this.studio.document.pages.some((page) => page.id === command.pageId))
          throw new Error('This page is no longer available.');
        await this.dispatchCommand?.({ type: 'select-page', id: command.pageId });
        this.publish();
        return;
      case 'page-window':
        this.pageWindow = Math.max(0, Math.min(417, Math.floor(Number(command.page) || 0)));
        this.publish();
        return;
      case 'document-window':
        this.documentWindow = Math.max(0, Math.min(42, Math.floor(Number(command.page) || 0)));
        this.publish();
        return;
      case 'result-window':
        this.resultWindow = Math.max(0, Math.min(42, Math.floor(Number(command.page) || 0)));
        this.publish();
        return;
      case 'open-result': {
        if (!this.active.results.some((item) => item.id === command.resultId))
          throw new Error('This output does not belong to the workflow.');
        await this.studio.projectLibrary.open(command.resultId);
        this.library = false;
        this.publish();
        return;
      }
      case 'save-template':
        return this.saveTemplate();
      case 'export-recipe': {
        const recipe = this.recipe();
        download(
          new Blob([JSON.stringify(recipe, null, 2)], { type: 'application/json' }),
          `${safeFilename(recipe.name)}.pdfworkflow.json`,
        );
        return;
      }
      case 'execute':
        return this.execute(command.operationId);
      default:
        throw new Error('Unknown workflow action.');
    }
  }
  configure(key, value) {
    const run = this.active;
    return this.enqueueTransition(async () => {
      if (run !== this.active || this.pendingJournal || run.stopRequested || this.switching)
        throw abortError();
      if (
        this.effects.size ||
        this.manualOperations.size ||
        this.engineSnapshot()?.active_steps?.length
      )
        throw new Error('Wait for the current operation before changing workflow settings.');
      if (
        !Object.hasOwn(DEFAULT_WORKFLOW_CONFIG, key) ||
        ['separatorIds', 'contentPageIds', 'confirmedSeparatorIds', 'steps'].includes(key)
      )
        throw new Error('Unknown workflow setting.');
      if (typeof value === 'string' && value.length > 10000)
        throw new Error('This setting is too long.');
      if (
        ['cleanup', 'ocr', 'reverseBacks', 'excludeSeparators'].includes(key) &&
        typeof value !== 'boolean'
      )
        throw new Error('Choose an enabled or disabled option.');
      run.config[key] = ['frontCount', 'pagesPerDocument', 'rotation', 'recipeStep'].includes(key)
        ? value === '' && key === 'frontCount'
          ? null
          : Number(value)
        : value;
      if (!['reviewFilter', 'recipeName', 'stepChoice', 'recipeStep'].includes(key))
        this.settingsRevision++;
      // Names, language and review filters do not alter document grouping. Avoid
      // rebuilding a 10,000-page plan on each keystroke in a metadata field.
      if (batchKeys.has(key)) {
        this.configRevision++;
        this.planCache = null;
      }
      this.pageWindow = 0;
      this.publish();
      await this.saveRun(run);
    });
  }
  async execute(operation) {
    const run = this.active,
      step = this.currentStep();
    if (operation === 'retry-journal') return this.retryJournal();
    if (operation === 'run-step') return this.transition({ type: 'start', step_id: step.id });
    if (operation === 'skip-step')
      return this.transition({
        type: 'skip',
        step_id: step.id,
        reason: 'Skipped by the user after reviewing the step.',
      });
    if (operation === 'reconcile-retry') {
      if (step.status !== 'needs_attention') throw new Error('This step does not need recovery.');
      this.recoveryWarning = '';
      return this.transition({ type: 'reconcile', step_id: step.id, outcome: { kind: 'retry' } });
    }
    if (operation === 'confirm-recovery') {
      this.recoveryWarning = '';
      this.ensurePlan();
      await this.persist();
      this.publish();
      return;
    }
    if (
      ['import', 'camera', 'camera-capture', 'camera-close', 'sample', 'add-blank'].includes(
        operation,
      )
    ) {
      if (operation === 'camera') this.studio.captureBatchId = crypto.randomUUID();
      await this.dispatchCommand?.({ type: operation });
      return;
    }
    if (operation === 'capture-next-document') {
      if (!this.studio.cameraOpen)
        throw new Error('Open the camera before starting another captured document.');
      this.studio.captureBatchId = crypto.randomUUID();
      run.config.split = 'capture';
      this.configRevision++;
      this.settingsRevision++;
      this.planCache = null;
      this.ensurePlan();
      await this.persist(run);
      this.message = 'Next captured page starts a new document. Continue capturing when ready.';
      this.publish();
      return;
    }
    if (operation === 'camera-retake') {
      const page = this.studio.page;
      if (!this.studio.cameraOpen || !page || page.pdfSourceId || page.annotations?.length)
        throw new Error(
          'Select an unannotated raster page and open the camera before retaking it.',
        );
      const id = page.id;
      await this.studio.run(
        'Retaking selected page…',
        () => this.studio.capture({ replacePageId: id }),
        { rethrow: true },
      );
      this.planCache = null;
      this.publish();
      return;
    }
    if (operation === 'rotate-page') {
      await this.dispatchCommand?.({ type: 'rotate', value: 90 });
      this.planCache = null;
      this.publish();
      return;
    }
    if (operation === 'preview') {
      this.planCache = null;
      this.ensurePlan();
      await this.persist();
      this.publish();
      return;
    }
    if (['mark-separator', 'unmark-separator'].includes(operation)) {
      const id = this.studio.page?.id;
      if (!id) throw new Error('Select a page first.');
      const ids = new Set(run.config.separatorIds),
        content = new Set(run.config.contentPageIds);
      if (operation === 'mark-separator') {
        ids.add(id);
        content.delete(id);
      } else {
        ids.delete(id);
        content.add(id);
      }
      run.config.separatorIds = [...ids];
      run.config.contentPageIds = [...content];
      run.config.confirmedSeparatorIds = run.config.confirmedSeparatorIds.filter(
        (item) => item !== id,
      );
      this.configRevision++;
      this.settingsRevision++;
      this.planCache = null;
      await this.persist();
      this.publish();
      return;
    }
    if (operation === 'confirm-separators') {
      this.ensurePlan();
      const ids = this.studio.scanBatch.plan?.separatorPageIds || [];
      this.studio.scanBatch.confirmSeparators(ids);
      run.config.confirmedSeparatorIds = [...ids];
      this.configRevision++;
      this.settingsRevision++;
      this.planCache = null;
      await this.persist();
      this.publish();
      return;
    }
    if (operation === 'apply-order') {
      this.ensurePlan();
      await this.studio.run('Applying page order…', () => this.studio.scanBatch.applyOrder(), {
        rethrow: true,
      });
      // The source is already in the chosen order. Avoid applying a reverse or
      // duplex recipe a second time when the new source revision is previewed.
      run.config.order = 'original';
      run.config.frontCount = null;
      this.configRevision++;
      this.settingsRevision++;
      this.planCache = null;
      await this.studio.projectLibrary.flush();
      await this.persist();
      this.publish();
      return;
    }
    if (operation === 'analyze-again') {
      await this.studio.run('Checking scan quality…', () => this.studio.scanBatch.analyze(), {
        rethrow: true,
      });
      this.planCache = null;
      await this.persist();
      this.publish();
      return;
    }
    if (operation === 'export-current') return this.dispatchCommand?.({ type: 'export' });
    if (operation === 'export-outputs') {
      await this.studio.run(
        'Exporting organized documents…',
        () =>
          exportWorkflowOutputs(this.studio, run.results, {
            onProgress: (done, total) =>
              this.studio.progressUpdate(`Exporting document ${done} of ${total}`, done / total),
          }),
        { rethrow: true },
      );
      return;
    }
    if (['append-step', 'step-up', 'step-down', 'remove-step'].includes(operation)) {
      if (step?.id !== 'build') throw new Error('Open the workflow builder to edit steps.');
      const steps = run.config.steps,
        index = Number(run.config.recipeStep) - 1;
      if (operation === 'append-step') {
        if (
          !RECIPE_OPERATIONS.some((item) => item.id === run.config.stepChoice) ||
          steps.length >= 64
        )
          throw new Error('Choose up to 64 supported steps.');
        steps.push(run.config.stepChoice);
        run.config.recipeStep = steps.length;
      } else {
        if (!Number.isInteger(index) || index < 0 || index >= steps.length)
          throw new Error('Choose an existing step number.');
        if (operation === 'remove-step') steps.splice(index, 1);
        else {
          const target = index + (operation === 'step-up' ? -1 : 1);
          if (target >= 0 && target < steps.length) {
            [steps[index], steps[target]] = [steps[target], steps[index]];
            run.config.recipeStep = target + 1;
          }
        }
      }
      await this.persist();
      this.publish();
      return;
    }
    throw new Error('This action is not available in the current workflow.');
  }
  recipe() {
    const run = this.active;
    return validateRecipe({
      schema: 'pdf-studio-workflow',
      version: 1,
      name: run.config.recipeName || run.template.title,
      templateId: run.template.id === 'recipe-builder' ? 'custom' : run.baseTemplateId,
      config: noSecrets(run.config),
    });
  }
  async saveTemplate() {
    const recipe = this.recipe();
    await this.store.saveRecipe(crypto.randomUUID(), recipe);
    await this.refreshLibrary();
    this.message = `Saved “${recipe.name}” in Your workflows.`;
    this.publish();
  }
  async importRecipe(file) {
    if (!file || file.size > 64 * 1024)
      throw new Error('Choose a workflow recipe smaller than 64 KB.');
    const recipe = validateRecipe(JSON.parse(await file.text()));
    await this.store.saveRecipe(crypto.randomUUID(), recipe);
    await this.refreshLibrary();
    this.library = true;
    this.message = `Imported “${recipe.name}”. Review its steps before starting.`;
    this.publish();
  }
}
