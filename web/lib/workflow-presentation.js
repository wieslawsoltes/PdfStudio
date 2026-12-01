import { DEFAULT_BATCH_RECIPE } from './scan-batch.js';
import { RECIPE_OPERATIONS, templateSummary } from './workflow-catalog.js';

const options = (values) => values.map(([value, label]) => ({ value, label }));
const choice = (key, label, value, values, description = '') => ({
  key,
  label,
  value,
  type: 'select',
  options: options(values),
  description,
});
const input = (key, label, value, description = '') => ({
  key,
  label,
  value,
  type: 'text',
  description,
});
const toggle = (key, label, value, description = '') => ({
  key,
  label,
  value,
  type: 'toggle',
  description,
});
const action = (id, label, icon = 'play', enabled = true, primary = false) => ({
  id,
  label,
  icon,
  enabled,
  primary,
});

export const DEFAULT_WORKFLOW_CONFIG = Object.freeze({
  ...DEFAULT_BATCH_RECIPE,
  cleanup: false,
  ocr: false,
  language: 'eng',
  rotation: 90,
  reviewFilter: 'all',
  recipeName: '',
  stepChoice: 'batch.analyze',
  recipeStep: 1,
  steps: [],
});

function scopeFields(config) {
  return [
    choice('scope', 'Pages to process', config.scope, [
      ['all', 'All pages'],
      ['selection', 'Selected pages'],
      ['range', 'Page range'],
    ]),
    ...(config.scope === 'range'
      ? [
          input(
            'range',
            'Page range',
            config.range,
            'Use 1-3, 5, odd, even, or last. Page numbers refer to the current document.',
          ),
        ]
      : []),
  ];
}
function processingFields(config, definition) {
  const cleanup = definition.steps.find((step) => step.operation?.key === 'batch.prepare');
  const ocr = definition.steps.find((step) => step.operation?.key === 'batch.ocr');
  return [
    ...(cleanup?.when ? [toggle('cleanup', 'Apply measured scan cleanup', config.cleanup)] : []),
    ...(ocr?.when ? [toggle('ocr', 'Recognize text', config.ocr)] : []),
    ...(ocr && (!ocr.when || config.ocr)
      ? [
          choice('language', 'Text language', config.language, [
            ['eng', 'English'],
            ['pol', 'Polish'],
            ['eng+pol', 'English + Polish'],
            ['deu', 'German'],
            ['fra', 'French'],
            ['spa', 'Spanish'],
            ['ita', 'Italian'],
            ['por', 'Portuguese'],
            ['nld', 'Dutch'],
          ]),
        ]
      : []),
  ];
}
function organizeFields(config) {
  return [
    choice('order', 'Page order', config.order, [
      ['original', 'Keep current order'],
      ['reverse', 'Reverse pages'],
      ['name', 'Natural file-name order'],
      ['duplex', 'Interleave front and back scans'],
    ]),
    ...(config.order === 'duplex'
      ? [
          input(
            'frontCount',
            'Number of front-side pages',
            config.frontCount ?? '',
            'The first group contains fronts; the remaining pages are backs. An unmatched final front is retained.',
          ),
          toggle('reverseBacks', 'Reverse the back-side stack', config.reverseBacks),
        ]
      : []),
    choice('split', 'Separate documents', config.split, [
      ['all', 'One document'],
      ['fixed', 'Every N pages'],
      ['manual', 'At page numbers'],
      ['source', 'At each source file'],
      ['capture', 'At each capture batch'],
      ['blank', 'At reviewed separator pages'],
    ]),
    ...(config.split === 'fixed'
      ? [input('pagesPerDocument', 'Pages per document', config.pagesPerDocument)]
      : []),
    ...(config.split === 'manual'
      ? [
          input(
            'boundaries',
            'First page of each new document',
            config.boundaries,
            'For example, 4, 8 starts new documents at the fourth and eighth pages of the previewed order.',
          ),
        ]
      : []),
    input(
      'nameTemplate',
      'Output document names',
      config.nameTemplate,
      'Available tokens: {title}, {n}, {nnn}, {date}, {source}. Include a number when creating several documents.',
    ),
    ...(config.split === 'blank'
      ? [
          toggle(
            'excludeSeparators',
            'Omit confirmed separator pages from new outputs',
            config.excludeSeparators,
            'The source project keeps every original page. Review and confirm separators before creating outputs.',
          ),
        ]
      : []),
  ];
}

function expectedResult(active, current, operation) {
  if (!current) return 'Completed document changes and saved output projects remain available.';
  if (active.template.action)
    return active.template.action.review || active.template.feature.review;
  const stages = {
    collect: 'Every intended source page is present, in the chosen document and page scope.',
    quality:
      'Flagged pages have been inspected. Content pages and separator pages are distinguished before any exclusions.',
    organize:
      'Each output has the intended first page, page order, page count and unique name. Any excluded separator has been confirmed.',
    build: 'A named sequence of supported steps is ready to run or save for another document.',
    check:
      'The changed pages have been checked for legibility, placement and completeness before export.',
    review:
      'The resulting document opens correctly and contains the intended pages and changes. Check any requested download before sharing it.',
  };
  return (
    stages[current.id] ||
    {
      'batch.analyze':
        'The chosen pages have current quality findings, with possible blanks and similar pages available for review.',
      'batch.prepare':
        'The selected scans have measured lighting and alignment adjustments. Compare pale text and page edges with the originals.',
      'batch.ocr':
        'Eligible selected pages contain a searchable text layer. Recognition progress is saved per page; inspect names and numbers.',
      'batch.rotate':
        'The chosen pages have the configured quarter-turn; other pages keep their orientation.',
      'batch.order':
        'The source page order matches the preview, with unselected pages retained in their original positions.',
      'batch.create':
        'Every previewed output is available in Projects with its intended name and page count. The source retains every page.',
      'document.export':
        'A PDF has been prepared and its download requested. Verify the file in your downloads before delivery.',
      'editor.edit':
        'A real text, image or vector-content change has been committed and can be inspected on the page.',
      'editor.annotate':
        'The intended review markup or comment has been committed and is visible in the document.',
    }[operation?.key] ||
    'The selected tool has completed successfully and its result is ready to inspect.'
  );
}

export function workflowPresentation(workspace) {
  const { active, studio } = workspace;
  const common = {
    library: workspace.library,
    templates: workspace.library ? workspace.templates.map(templateSummary) : [],
    history: workspace.library ? workspace.history : [],
    message: workspace.message,
    error: workspace.error,
    available: !!workspace.runtime.StudioWorkflowEngine,
  };
  if (!active) return { ...common, active: null };
  const snapshot = workspace.engineSnapshot(),
    config = active.config;
  const current = snapshot.steps.find((step) => step.id === snapshot.current_step) || null;
  const done = ['completed', 'cancelled'].includes(snapshot.status);
  const activity =
    current && active.definition.steps.find((step) => step.id === current.id)?.operation;
  const guideId = activity?.input?.guideId;
  // Saved definitions keep their original fingerprint. Normalize the old
  // shared Files target only in presentation so restored project workflows and
  // custom project-tool steps select Projects instead of a remembered tab.
  const destination =
    current?.target === 'files' &&
    (active.template.feature?.id === 'projects' ||
      (activity?.key === 'editor.command' &&
        typeof guideId === 'string' &&
        guideId.startsWith('projects/')))
      ? 'projects'
      : current?.target || '';
  const isTool = activity?.key?.startsWith('editor.');
  const batch = workspace.batchView();
  const kind = current?.id;
  let fields = [],
    actions = [];
  if (kind === 'collect') {
    fields = [
      ...(workspace.isBatch() ? scopeFields(config) : []),
      ...processingFields(config, active.definition),
    ];
    if (active.template.id === 'custom')
      fields.push(
        ...organizeFields(config),
        choice('rotation', 'Batch rotation', config.rotation, [
          [90, '90° clockwise'],
          [180, '180°'],
          [270, '90° counterclockwise'],
        ]),
      );
    actions = [
      action('import', 'Import files', 'import'),
      action(
        studio.cameraOpen ? 'camera-capture' : 'camera',
        studio.cameraOpen ? 'Capture next page' : 'Open camera',
        'camera',
      ),
      ...(studio.cameraOpen
        ? [
            action(
              'capture-next-document',
              'Start next document',
              'add',
              studio.document.pages.length > 0,
            ),
            action('camera-close', 'Finish capture', 'check'),
            action(
              'camera-retake',
              'Retake selected page',
              'refresh',
              !!studio.page && !studio.page.pdfSourceId,
            ),
          ]
        : []),
      action('sample', 'Try a sample scan', 'document'),
      action('add-blank', 'Add a blank page', 'add'),
    ];
  } else if (kind === 'quality') {
    fields = [
      ...processingFields(config, active.definition),
      choice('reviewFilter', 'Review pages', config.reviewFilter, [
        ['all', 'All pages'],
        ['flagged', 'Pages needing attention'],
        ['blank', 'Possible blank pages'],
        ['duplicate', 'Possible duplicates'],
      ]),
    ];
    const canRetake = !!studio.page && !studio.page.pdfSourceId && !studio.page.annotations?.length;
    actions = [
      action('analyze-again', 'Check pages again', 'refresh'),
      action('rotate-page', 'Rotate selected page', 'rotate', !!studio.page),
      ...(studio.cameraOpen
        ? [
            action('camera-retake', 'Retake selected page', 'refresh', canRetake),
            action('camera-close', 'Finish capture', 'check'),
          ]
        : [action('camera', 'Open camera to retake', 'camera', canRetake)]),
      action('mark-separator', 'Mark selected page as a separator', 'pages', !!studio.page),
      action('unmark-separator', 'Keep selected page as content', 'document', !!studio.page),
    ];
  } else if (kind === 'organize' || ['batch.order', 'batch.create'].includes(activity?.key)) {
    fields = organizeFields(config);
    actions = [
      action('preview', 'Refresh document preview', 'view'),
      ...(kind === 'organize'
        ? [action('apply-order', 'Apply page order to source', 'pages', batch.valid)]
        : []),
      ...(config.split === 'blank'
        ? [
            action(
              'confirm-separators',
              'Confirm reviewed separators',
              'check',
              batch.hasSeparators,
            ),
          ]
        : []),
    ];
  } else if (kind === 'build') {
    fields = [
      input('recipeName', 'Workflow name', config.recipeName || 'My workflow'),
      choice(
        'stepChoice',
        'Step to add',
        config.stepChoice,
        RECIPE_OPERATIONS.map((item) => [item.id, item.title]),
      ),
      input(
        'recipeStep',
        'Selected step number',
        config.recipeStep,
        'Choose a numbered step to move or remove.',
      ),
    ];
    actions = [
      action('append-step', 'Add step', 'add'),
      action('step-up', 'Move step up', 'up', config.steps.length > 1),
      action('step-down', 'Move step down', 'down', config.steps.length > 1),
      action('remove-step', 'Remove step', 'delete', config.steps.length > 0),
    ];
  }
  if (current?.can_start && !isTool)
    actions.push(action('run-step', current.title, 'play', true, true));
  if (current?.can_skip) actions.push(action('skip-step', 'Skip this optional step', 'forward'));
  if (current?.status === 'needs_attention')
    actions.push(action('reconcile-retry', 'Review result and allow retry', 'refresh'));
  if (workspace.recoveryWarning)
    actions.push(action('confirm-recovery', 'I reviewed the current document', 'check'));
  if (workspace.pendingJournal)
    actions = [action('retry-journal', 'Retry saving workflow recovery', 'save', true, true)];
  if (kind === 'review' || done) {
    actions.push(
      action('export-current', 'Export current PDF', 'export', studio.document.pages.length > 0),
    );
    if (active.results?.length)
      actions.push(action('export-outputs', 'Export finished documents as ZIP', 'export'));
  }
  const preview = {
    summary:
      kind === 'build' ? `${config.steps.length} steps in this reusable workflow` : batch.summary,
    warnings: [
      ...batch.warnings,
      ...(workspace.recoveryWarning ? [workspace.recoveryWarning] : []),
    ],
    documents: kind === 'build' ? [] : batch.documents,
    steps:
      kind === 'build'
        ? config.steps.map((id, i) => ({
            id: `step-${i}`,
            title: RECIPE_OPERATIONS.find((item) => item.id === id)?.title || id,
          }))
        : [],
    pages: ['collect', 'quality', 'organize'].includes(kind) ? batch.pages : [],
    totalPages: batch.totalPages,
    pageOffset: batch.pageOffset,
    hasPrevious: batch.hasPrevious,
    hasNext: batch.hasNext,
    documentTotal: batch.documentTotal || 0,
    documentOffset: batch.documentOffset || 0,
    hasPreviousDocuments: !!batch.hasPreviousDocuments,
    hasNextDocuments: !!batch.hasNextDocuments,
  };
  const requirements = (current?.blocked || []).map((label) => ({ label, met: false }));
  const showPreview =
    kind === 'build' ||
    preview.pages.length > 0 ||
    preview.documents.length > 0 ||
    preview.warnings.length > 0 ||
    (['collect', 'quality'].includes(kind) && workspace.isBatch());
  if (workspace.scopeMatches())
    requirements.unshift({
      label: `${studio.document.title} · ${studio.document.pages.length} pages`,
      met: true,
    });
  if (kind === 'collect' && !batch.valid)
    requirements.push({ label: batch.warnings[0] || 'Choose a valid page range.', met: false });
  const canAdvance =
    !workspace.pendingJournal &&
    !workspace.recoveryWarning &&
    !!current?.can_acknowledge &&
    !(kind === 'collect' && !batch.valid) &&
    !(kind === 'build' && !config.steps.length);
  const output = active.lastResult?.message || '';
  return {
    ...common,
    active: {
      id: active.id,
      templateId: active.templateId,
      title: active.template.title,
      status: snapshot.status,
      recipeName: config.recipeName || active.template.title,
      currentStepId: current?.id || '',
      progress: {
        completed: Math.round(snapshot.progress * 10000),
        total: 10000,
        label:
          current?.progress?.message ||
          `${snapshot.completed_steps} of ${snapshot.total_steps} steps completed`,
      },
      steps: snapshot.steps.map((step) => ({
        id: step.id,
        title: step.title,
        description: step.instruction,
        status: step.status,
        kind: step.kind,
      })),
      current: {
        id: current?.id || '',
        title:
          current?.title ||
          (snapshot.status === 'completed' ? 'Workflow complete' : 'Workflow stopped'),
        instructions:
          current?.instruction ||
          'Completed document changes and created projects remain available. Open a result or continue working with the manual tools.',
        expectedResult: expectedResult(active, current, activity),
        resultMessage: output,
        destination,
        requirements,
        fields,
        actions,
        preview: showPreview ? preview : null,
        canAdvance,
        advanceLabel:
          kind === 'build'
            ? 'Start this workflow'
            : kind === 'review'
              ? 'Finish workflow'
              : 'Continue',
        blockedReason:
          current?.message ||
          requirements
            .filter((item) => !item.met)
            .map((item) => item.label)
            .join(' '),
        readOnly: ['running', 'cancelling'].includes(current?.status),
      },
      canAdvance,
      canPause: !done && !['paused', 'cancelling', 'needs_attention'].includes(snapshot.status),
      canResume: snapshot.status === 'paused',
      canRetry: !!current?.can_retry,
      results: (active.results || [])
        .slice(workspace.resultWindow * 24, workspace.resultWindow * 24 + 24)
        .map((item) => ({
          id: item.id,
          name: item.title || item.name,
          pageCount: item.pageCount,
          status: 'succeeded',
        })),
      resultTotal: active.results?.length || 0,
      resultOffset: workspace.resultWindow * 24,
      hasPreviousResults: workspace.resultWindow > 0,
      hasNextResults: (workspace.resultWindow + 1) * 24 < (active.results?.length || 0),
    },
  };
}
