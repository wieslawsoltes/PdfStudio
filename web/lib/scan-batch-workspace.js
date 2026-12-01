import {
  DEFAULT_BATCH_RECIPE,
  analyzeScanPixels,
  applyBatchOrder,
  batchPageBinding,
  batchSourceBinding,
  deriveBatchDocuments,
  normalizeBatchRecipe,
  parsePageRange,
  planScanBatch,
  reviewScanBatch,
  validateBatchPlan,
} from './scan-batch.js';

const cancelled = () => new DOMException('Batch operation cancelled.', 'AbortError');
const MAX_CHECKPOINT_CHARACTERS = 8 * 1024 * 1024;
const EVIDENCE_FIELDS = [
  'samples',
  'inkCoverage',
  'brightness',
  'deviation',
  'edgeEnergy',
  'signature',
  'blankCandidate',
  'whiteThreshold',
  'coverageThreshold',
];

async function digest(value) {
  const hash = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(value));
  return [...new Uint8Array(hash)].map((byte) => byte.toString(16).padStart(2, '0')).join('');
}

function validReceiptKey(value) {
  if (
    typeof value !== 'string' ||
    !value ||
    value.length > 4096 ||
    /[\u0000-\u001f\u007f]/.test(value)
  )
    throw new Error('Invalid batch operation identity.');
  return value;
}

/** Host adapter shared by workflow activities and ordinary page-organizing tools. */
export class ScanBatchWorkspace {
  constructor(studio) {
    this.studio = studio;
    this.recipe = { ...DEFAULT_BATCH_RECIPE, separatorIds: [], confirmedSeparatorIds: [] };
    this.plan = null;
    this.planSource = null;
    this.evidence = new Map();
    this.evidenceDocumentId = studio.document.id;
    this.evidenceRevision = 0;
    this.lastDocument = studio.document;
    this.operationId = null;
    this.result = null;
    this.busy = false;
    this.progress = 0;
    this.status = 'Choose pages, preview their order and review the new documents before saving.';
    this.error = null;
  }

  publish() {
    this.studio.publish();
  }

  synchronize() {
    const document = this.studio.document;
    if (this.evidenceDocumentId !== document.id) {
      this.evidence.clear();
      this.evidenceDocumentId = document.id;
      this.plan = this.planSource = this.result = null;
      this.operationId = null;
      this.recipe.separatorIds = [];
      this.recipe.contentPageIds = [];
      this.recipe.confirmedSeparatorIds = [];
    }
    if (this.lastDocument !== document) {
      const ids = new Set(document.pages.map((page) => page.id));
      for (const id of this.evidence.keys()) if (!ids.has(id)) this.evidence.delete(id);
      this.lastDocument = document;
    }
    return document;
  }

  review(document = this.synchronize()) {
    const reports = this.studio.scanReports,
      reportBindings = this.studio.scanReportBindings,
      reportRevision = this.studio.scanReportsRevision || 0;
    // Progress publications must not rescan all N pages for every analyzed page.
    // Keep the last complete review visible until the sequential batch finishes.
    if (this.busy && this.reviewCache?.document === document) return this.reviewCache.value;
    if (
      this.reviewCache?.document !== document ||
      this.reviewCache?.revision !== this.evidenceRevision ||
      this.reviewCache?.reports !== reports ||
      this.reviewCache?.reportCount !== reports?.size ||
      this.reviewCache?.reportBindings !== reportBindings ||
      this.reviewCache?.reportRevision !== reportRevision
    ) {
      this.reviewCache = {
        document,
        revision: this.evidenceRevision,
        reports,
        reportCount: reports?.size,
        reportBindings,
        reportRevision,
        value: reviewScanBatch(document.pages, {
          evidence: this.evidence,
          reports,
          reportBindings,
        }),
      };
    }
    return this.reviewCache.value;
  }

  snapshot({ offset = 0, limit = 50 } = {}) {
    const document = this.synchronize();
    offset = Math.max(0, Math.floor(Number(offset) || 0));
    limit = Math.max(1, Math.min(100, Math.floor(Number(limit) || 50)));
    const plan = this.plan,
      stale = !!plan && this.planSource !== document;
    const review = this.review(document);
    return {
      recipe: {
        ...this.recipe,
        separatorIds: [...this.recipe.separatorIds],
        contentPageIds: [...this.recipe.contentPageIds],
        confirmedSeparatorIds: [...this.recipe.confirmedSeparatorIds],
      },
      busy: this.busy,
      progress: this.progress,
      status: this.status,
      error: this.error,
      canSaveProjects: !!this.studio.projectLibrary?.available,
      plan: plan
        ? {
            id: plan.id,
            stale,
            canApply: !stale && plan.canApply,
            pageCount: plan.pageCount,
            outputPageCount: plan.outputPageCount,
            documentCount: plan.outputs.length,
            excludedCount: plan.excludedPageIds.length,
            selectedPageIds: plan.selectedPageIds.slice(offset, offset + limit),
            separatorPageIds: [...plan.separatorPageIds],
            outputs: plan.outputs.slice(offset, offset + limit).map((output) => ({
              ...output,
              pageIds: output.pageIds.slice(0, 100),
              pageIdsTruncated: output.pageIds.length > 100,
            })),
            issues: plan.issues,
            offset,
            limit,
          }
        : null,
      review: { ...review, findings: review.findings.slice(offset, offset + limit), offset, limit },
      result: this.result
        ? {
            ...this.result,
            outputs: this.result.outputs.slice(offset, offset + limit),
            outputCount: this.result.outputs.length,
          }
        : null,
    };
  }

  configure(values) {
    if (this.busy) throw new Error('Wait for the current batch operation to finish.');
    const allowed = new Set(Object.keys(DEFAULT_BATCH_RECIPE));
    if (
      !values ||
      typeof values !== 'object' ||
      Array.isArray(values) ||
      Object.keys(values).some((key) => !allowed.has(key))
    )
      throw new Error('Unknown batch setting.');
    this.recipe = normalizeBatchRecipe({ ...this.recipe, ...structuredClone(values) });
    this.plan = this.planSource = null;
    this.result = null;
    this.operationId = null;
    this.error = null;
    this.publish();
    return this.recipe;
  }

  preview(values = null, { id } = {}) {
    const document = this.synchronize();
    if (this.busy) throw new Error('Wait for the current batch operation to finish.');
    if (values) this.configure(values);
    const plan = planScanBatch(document, this.recipe, {
      selection: this.studio.selection || [],
      evidence: this.evidence,
      ...(id ? { id } : {}),
    });
    this.recipe = plan.recipe;
    this.plan = plan;
    this.planSource = document;
    this.operationId = null;
    this.result = null;
    this.error = null;
    this.status = `${plan.pageCount} pages → ${plan.outputs.length} document${plan.outputs.length === 1 ? '' : 's'}${plan.excludedPageIds.length ? ` · ${plan.excludedPageIds.length} separator${plan.excludedPageIds.length === 1 ? '' : 's'} excluded from outputs` : ''}. The source document is retained.`;
    this.publish();
    return plan;
  }

  confirmSeparators(ids) {
    if (!this.plan || this.planSource !== this.studio.document)
      throw new Error('Preview the current batch before confirming separator pages.');
    const candidates = new Set(this.plan.separatorPageIds);
    if (!Array.isArray(ids) || ids.some((id) => !candidates.has(id)))
      throw new Error('Confirm only separator pages in the current preview.');
    return this.preview({ confirmedSeparatorIds: [...new Set(ids)] });
  }

  assertCurrent(document, signal) {
    if (signal?.aborted) throw signal.reason || cancelled();
    if (this.studio.document !== document)
      throw new Error(
        'The document changed during the batch operation. Review the latest pages and retry.',
      );
  }

  requirePlan(signal) {
    const document = this.synchronize();
    if (!this.plan || this.planSource !== document)
      throw new Error('Preview the current batch before applying it.');
    this.assertCurrent(document, signal);
    validateBatchPlan(this.plan, document);
    return { document, plan: this.plan };
  }

  async perform(action) {
    if (this.busy) throw new Error('Wait for the current batch operation to finish.');
    this.busy = true;
    this.error = null;
    this.progress = 0;
    this.publish();
    try {
      return await action();
    } catch (error) {
      this.error = error?.name === 'AbortError' ? null : error.message || String(error);
      this.status =
        error?.name === 'AbortError'
          ? 'Batch cancelled. Completed analysis remains available; source pages are unchanged.'
          : this.error;
      throw error;
    } finally {
      this.busy = false;
      this.progress = 0;
      this.publish();
    }
  }

  async analyze({ ids = null, signal, onProgress, beforePage } = {}) {
    const document = this.synchronize();
    const requested =
      ids == null
        ? this.recipe.scope === 'selection'
          ? [...this.studio.selection]
          : this.recipe.scope === 'range'
            ? parsePageRange(this.recipe.range, document.pages)
            : document.pages.map((page) => page.id)
        : [...ids];
    const wanted = new Set(requested);
    const pages = document.pages.filter((page) => wanted.has(page.id));
    if (!pages.length || pages.length !== wanted.size)
      throw new Error('Choose existing pages to analyze.');
    return this.perform(async () => {
      for (const [index, page] of pages.entries()) {
        await beforePage?.({ index, total: pages.length, pageId: page.id });
        this.assertCurrent(document, signal);
        const binding = batchPageBinding(page);
        if (this.evidence.get(page.id)?.binding !== binding) {
          // Rasterize one bounded page at a time; large originals stay in the asset store.
          const image = await this.studio.processed(page, 700, { signal });
          this.assertCurrent(document, signal);
          // Annotation coverage matters: a page with comments/content is not discarded as blank.
          const measured = analyzeScanPixels(image);
          if (page.annotations?.length) measured.blankCandidate = false;
          this.evidence.set(page.id, { ...measured, binding });
          this.evidenceRevision++;
        }
        this.progress = (index + 1) / pages.length;
        this.status = `Reviewed ${index + 1} of ${pages.length} pages`;
        onProgress?.({
          completed: index + 1,
          total: pages.length,
          pageId: page.id,
          progress: this.progress,
        });
        this.publish();
        if ((index + 1) % 8 === 0) await new Promise((resolve) => setTimeout(resolve, 0));
      }
      this.assertCurrent(document, signal);
      this.plan = this.planSource = null;
      this.result = null;
      this.operationId = null;
      const review = reviewScanBatch(pages, {
        evidence: this.evidence,
        reports: this.studio.scanReports,
      });
      this.status = `Reviewed ${pages.length} pages · ${review.flaggedCount} need attention. No pages were removed.`;
      return review;
    });
  }

  applyOrder({ signal } = {}) {
    if (this.busy) throw new Error('Wait for the current batch operation to finish.');
    const { document, plan } = this.requirePlan(signal);
    const next = applyBatchOrder(document, plan);
    let changed = false;
    if (next !== document) {
      this.assertCurrent(document, signal);
      changed = this.studio.change(
        'Organize batch pages',
        (target) => {
          target.pages = next.pages;
        },
        { structural: true, invalidatedPageIds: [] },
      );
      this.planSource = this.studio.document;
      this.plan = {
        ...plan,
        sourceBinding: batchSourceBinding(this.studio.document),
        sourcePageIds: this.studio.document.pages.map((page) => page.id),
      };
    }
    this.status = changed
      ? 'Page order applied. Undo restores the previous order.'
      : 'The pages already use the previewed order.';
    this.publish();
    return { changed, pageCount: plan.pageCount };
  }

  async createProjects({ signal, onProgress, operationId } = {}) {
    const { document, plan } = this.requirePlan(signal);
    if (
      !this.studio.projectLibrary?.available ||
      typeof this.studio.assets.createProjectBatch !== 'function'
    )
      throw new Error(
        'Browser project storage is unavailable. Save a project file to retain your pages.',
      );
    const outputs = deriveBatchDocuments(document, plan);
    const receiptKey = validReceiptKey(operationId || this.operationId || plan.id);
    this.operationId = receiptKey;
    return this.perform(async () => {
      this.status = `Saving ${outputs.length} organized document${outputs.length === 1 ? '' : 's'}…`;
      await this.studio.projectLibrary.flush({ duringOperation: true });
      this.assertCurrent(document, signal);
      const result = await this.studio.assets.createProjectBatch(outputs, {
        idempotencyKey: receiptKey,
        signal,
      });
      // The transaction's durable receipt owns success. Cancellation after commit must not hide it.
      this.result = { planId: plan.id, created: result.created, outputs: result.outputs };
      for (const output of result.outputs) this.studio.projectLibrary.managed?.add(output.id);
      this.status = `${result.created ? 'Created' : 'Already saved'} ${result.outputs.length} organized document${result.outputs.length === 1 ? '' : 's'}. Open them from Projects. The source remains open.`;
      onProgress?.({ completed: result.outputs.length, total: result.outputs.length, progress: 1 });
      await this.studio.projectLibrary.refresh().catch(() => {
        this.status += ' Refresh Projects to update the list.';
      });
      return this.result;
    });
  }

  /** Bounded JSON metadata for the workflow journal, with no pixels or source blobs.
   * Full page recipes are digested once per immutable document revision, not
   * copied into every checkpoint and every quality-evidence row. */
  async checkpoint() {
    const document = this.synchronize();
    const key = [
      document,
      this.plan,
      this.recipe,
      this.evidenceRevision,
      this.operationId,
      this.result,
    ];
    if (this.checkpointCache?.key.every((value, index) => value === key[index]))
      return this.checkpointCache.promise;
    const promise = (async () => {
      if (this.digestCache?.document !== document)
        this.digestCache = { document, promise: digest(batchSourceBinding(document)) };
      const sourceDigest = await this.digestCache.promise;
      this.assertCurrent(document);
      const evidence = [];
      for (const page of document.pages) {
        const item = this.evidence.get(page.id);
        if (!item || item.binding !== batchPageBinding(page)) continue;
        evidence.push([
          page.id,
          Object.fromEntries(EVIDENCE_FIELDS.map((field) => [field, item[field]])),
        ]);
      }
      const plan =
        this.planSource === document && this.plan
          ? Object.fromEntries(
              Object.entries(this.plan).filter(
                ([field]) => !['sourceBinding', 'sourcePageIds'].includes(field),
              ),
            )
          : null;
      const value = {
        version: 1,
        documentId: document.id,
        sourceDigest,
        recipe: structuredClone(this.recipe),
        plan: structuredClone(plan),
        evidence,
        operationId: this.operationId,
        result: structuredClone(this.result),
      };
      if (JSON.stringify(value).length > MAX_CHECKPOINT_CHARACTERS) {
        value.evidence = [];
        value.analysisNeedsRefresh = true;
      }
      if (JSON.stringify(value).length > MAX_CHECKPOINT_CHARACTERS)
        throw new Error('The workflow checkpoint exceeds 8 MB. Choose a smaller page batch.');
      return value;
    })();
    this.checkpointCache = { key, promise };
    try {
      return await promise;
    } catch (error) {
      if (this.checkpointCache?.promise === promise) this.checkpointCache = null;
      throw error;
    }
  }

  async restore(checkpoint) {
    if (this.busy) throw new Error('Wait for the current batch operation to finish.');
    if (
      !checkpoint ||
      checkpoint.version !== 1 ||
      typeof checkpoint.documentId !== 'string' ||
      typeof checkpoint.sourceDigest !== 'string' ||
      !/^[0-9a-f]{64}$/.test(checkpoint.sourceDigest) ||
      !Array.isArray(checkpoint.evidence) ||
      checkpoint.evidence.length > 10000 ||
      JSON.stringify(checkpoint).length > MAX_CHECKPOINT_CHARACTERS
    )
      throw new Error('Invalid batch workflow checkpoint.');
    const recipe = normalizeBatchRecipe(checkpoint.recipe);
    const operationId =
      checkpoint.operationId == null ? null : validReceiptKey(checkpoint.operationId);
    const document = this.synchronize(),
      sourceBinding = batchSourceBinding(document);
    const sourceDigest = await digest(sourceBinding);
    this.assertCurrent(document);
    if (checkpoint.documentId !== document.id || checkpoint.sourceDigest !== sourceDigest) {
      this.recipe = recipe;
      this.plan = this.planSource = this.result = null;
      this.evidence.clear();
      this.evidenceRevision++;
      this.operationId = null;
      this.checkpointCache = null;
      this.digestCache = { document, promise: Promise.resolve(sourceDigest) };
      this.status =
        'The saved batch refers to an earlier document revision. Review the current pages and preview again.';
      this.publish();
      return { restored: false, reason: 'source-changed' };
    }
    const index = new Map(document.pages.map((page) => [page.id, page]));
    const restoredEvidence = new Map();
    for (const entry of checkpoint.evidence) {
      if (
        !Array.isArray(entry) ||
        entry.length !== 2 ||
        !index.has(entry[0]) ||
        restoredEvidence.has(entry[0])
      )
        throw new Error('Invalid restored page analysis.');
      const [id, item] = entry;
      if (
        !item ||
        typeof item !== 'object' ||
        typeof item.blankCandidate !== 'boolean' ||
        typeof item.signature !== 'string' ||
        !/^[0-9a-f]{16}$/.test(item.signature) ||
        EVIDENCE_FIELDS.filter((field) => !['signature', 'blankCandidate'].includes(field)).some(
          (field) => !Number.isFinite(item[field]),
        ) ||
        item.samples < 1 ||
        item.samples > 65536 ||
        item.inkCoverage < 0 ||
        item.inkCoverage > 1 ||
        item.brightness < 0 ||
        item.brightness > 255 ||
        item.deviation < 0 ||
        item.edgeEnergy < 0 ||
        item.whiteThreshold < 128 ||
        item.whiteThreshold > 255 ||
        item.coverageThreshold < 0 ||
        item.coverageThreshold > 0.05
      )
        throw new Error('Invalid restored scan measurements.');
      restoredEvidence.set(id, {
        ...Object.fromEntries(EVIDENCE_FIELDS.map((field) => [field, item[field]])),
        binding: batchPageBinding(index.get(id)),
      });
    }
    let restoredPlan = null,
      restoredResult = null;
    if (checkpoint.plan) {
      const plan = {
        ...structuredClone(checkpoint.plan),
        sourceBinding,
        sourcePageIds: document.pages.map((page) => page.id),
      };
      validateBatchPlan(plan, document, { allowPending: true });
      restoredPlan = plan;
    }
    if (checkpoint.result) {
      const result = checkpoint.result;
      if (
        !restoredPlan ||
        result.planId !== restoredPlan.id ||
        typeof result.created !== 'boolean' ||
        !Array.isArray(result.outputs) ||
        result.outputs.length !== restoredPlan.outputs.length ||
        result.outputs.some((output, index) => output.id !== restoredPlan.outputs[index].id)
      )
        throw new Error('Invalid saved batch output receipt.');
      restoredResult = structuredClone(result);
    }
    this.recipe = recipe;
    this.plan = restoredPlan;
    this.planSource = restoredPlan ? document : null;
    this.result = restoredResult;
    this.evidence = restoredEvidence;
    this.evidenceRevision++;
    this.operationId = operationId;
    this.checkpointCache = null;
    this.digestCache = { document, promise: Promise.resolve(sourceDigest) };
    this.status =
      'Batch restored. Review the preview before continuing; saved output creation is reconciled by its durable receipt.';
    this.publish();
    return {
      restored: true,
      needsAnalysis: checkpoint.analysisNeedsRefresh === true,
      hasPlan: !!this.plan,
    };
  }
}
