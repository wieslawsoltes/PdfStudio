import guidance from '../../crates/pdf-studio-ui/src/guidance_catalog.json' with { type: 'json' };
import { normalizeBatchRecipe } from './scan-batch.js';

const requirement = (key, message) => ({ condition: { kind: 'flag', key }, message });
const idle = requirement('idle', 'Wait for the current document operation to finish.');
const pages = requirement('has_pages', 'Import files, capture pages, or add a blank page first.');
const original = requirement('has_pdf', 'Select a page from an original PDF to use this tool.');
const scope = requirement('scope_matches', 'Return to the document where this workflow started.');
const step = (id, title, instruction, operation, extra = {}) => ({
  id,
  title,
  instruction,
  operation,
  requirements: [idle, scope],
  ...extra,
});
const review = (id, title, instruction, extra = {}) =>
  step(id, title, instruction, { kind: 'review' }, extra);
const activity = (id, title, instruction, key, extra = {}) =>
  step(
    id,
    title,
    instruction,
    {
      kind: 'activity',
      key,
      mode: 'manual',
      recovery: 'reconcile',
      input: {},
    },
    { resources: ['document'], retry: { max_attempts: 3 }, ...extra },
  );
const linear = (steps) =>
  steps.map((value, index) => ({ ...value, dependencies: index ? [steps[index - 1].id] : [] }));

const collect = () =>
  review(
    'collect',
    'Choose the pages to process',
    'Import one or several PDFs or images, or keep the camera open to capture a stack. Choose all pages, the current selection, or a page range. Continue when every source page is present.',
    { requirements: [idle, scope, pages], target: 'pages' },
  );
const openDocument = () =>
  review(
    'collect',
    'Open the document to work on',
    'Keep the current document, import a PDF or images, or capture the missing pages. Check its title and page count. Continue when the complete document is open; the following step uses the ordinary editing tools.',
    { requirements: [idle, scope, pages], target: 'pages' },
  );
const analyze = () =>
  activity(
    'analyze',
    'Measure scan quality',
    'Analyze the selected pages for blank-page evidence, similar images, clipped edges, and scan quality. Originals are retained. The next step lets you inspect every finding.',
    'batch.analyze',
    { requirements: [idle, scope, pages] },
  );
const quality = () =>
  review(
    'quality',
    'Review and improve the pages',
    'Open flagged pages and inspect small text and all four edges. Use Crop & clean for corrections, rotate an upside-down page, or retake a camera page. Mark separator pages explicitly. Blank and duplicate suggestions never delete a page.',
    { requirements: [idle, scope, pages], target: 'adjust' },
  );
const prepare = () =>
  activity(
    'prepare',
    'Apply measured scan cleanup',
    'Apply edge detection, perspective correction, deskew, and measured lighting adjustments to the chosen pages. Pages with annotations are reported for manual review. This operation is undoable.',
    'batch.prepare',
    {
      when: { kind: 'flag', key: 'cleanup_enabled' },
      skippable: true,
      requirements: [idle, scope, pages],
    },
  );
const recognize = () =>
  activity(
    'recognize',
    'Make the pages searchable',
    'Recognize text in the selected language. Progress is recorded per page so completed pages are not repeated after a retry. Redacted pages are excluded from text recognition and reported.',
    'batch.ocr',
    {
      when: { kind: 'flag', key: 'ocr_enabled' },
      skippable: true,
      requirements: [idle, scope, pages],
    },
  );
const organize = () =>
  review(
    'organize',
    'Preview page order and document boundaries',
    'Choose page order, manual duplex, and document separation. Check the first page and page count of every output. Separator exclusions apply only to new outputs; the original project keeps every page.',
    {
      requirements: [
        idle,
        scope,
        pages,
        requirement('batch_valid', 'Resolve the preview warnings before creating documents.'),
      ],
      target: 'pages',
    },
  );
const create = () =>
  activity(
    'create',
    'Create organized documents',
    'Create the previewed documents in Projects. All outputs are committed together, share immutable originals, and use stable operation identities to prevent duplicates after an interrupted save.',
    'batch.create',
    {
      requirements: [
        idle,
        scope,
        pages,
        requirement('batch_valid', 'Review a valid document plan first.'),
        requirement(
          'project_storage',
          'Browser project storage must be available to create documents.',
        ),
      ],
    },
  );
const finish = () =>
  review(
    'review',
    'Check the results',
    'Open the resulting documents, verify orientation, boundaries, and searchable text, then export a PDF or keep editing manually. Completed work is saved in Projects; closing this workflow keeps its results.',
    { target: 'projects' },
  );

export const BUILTIN_WORKFLOWS = [
  {
    id: 'scan-batch',
    title: 'Scan a stack into documents',
    category: 'Scan & organize',
    icon: 'camera',
    description:
      'Capture or import many pages, inspect quality, restore duplex order, separate documents, and save named projects.',
    defaults: { cleanup: false, ocr: false },
    steps: [
      collect(),
      analyze(),
      quality(),
      prepare(),
      recognize(),
      organize(),
      create(),
      finish(),
    ],
  },
  {
    id: 'organize-pages',
    title: 'Organize and separate documents',
    category: 'Scan & organize',
    icon: 'pages',
    description:
      'Reorder, interleave front and back scans, split by boundaries or source, and preview every output.',
    defaults: { cleanup: false, ocr: false },
    steps: [collect(), organize(), create(), finish()],
  },
  {
    id: 'searchable-archive',
    title: 'Create a searchable document archive',
    category: 'Scan & organize',
    icon: 'ocr',
    description:
      'Review scans, clean pages, recognize text, and create separate, named documents ready for export.',
    defaults: { cleanup: true, ocr: true },
    steps: [
      collect(),
      analyze(),
      quality(),
      prepare(),
      recognize(),
      organize(),
      create(),
      finish(),
    ],
  },
  {
    id: 'batch-cleanup',
    title: 'Clean up many scanned pages',
    category: 'Batch processing',
    icon: 'adjust',
    description:
      'Measure page quality, review findings, apply cleanup, and inspect the result without exporting first.',
    defaults: { cleanup: true, ocr: false },
    steps: [
      collect(),
      analyze(),
      quality(),
      prepare(),
      review(
        'review',
        'Inspect the cleaned pages',
        'Compare originals and processed pages. Check pale text, crop edges, and skew before exporting.',
        { target: 'adjust' },
      ),
    ],
  },
  {
    id: 'batch-ocr',
    title: 'Recognize text on many pages',
    category: 'Batch processing',
    icon: 'ocr',
    description:
      'Choose a language and page range, recognize text with per-page recovery, and review the searchable result.',
    defaults: { cleanup: false, ocr: true },
    steps: [
      collect(),
      recognize(),
      review(
        'review',
        'Review the recognized text',
        'Inspect names, numbers, and small text. Recognition creates a searchable text layer; it does not change the original page image.',
        { target: 'ocr' },
      ),
    ],
  },
  {
    id: 'edit-document',
    title: 'Edit, review, and save a PDF',
    category: 'Edit & review',
    icon: 'edit',
    description:
      'Prepare an original PDF, use object and text tools, review changes, and export the edited document.',
    steps: [
      openDocument(),
      activity(
        'edit',
        'Edit the original PDF content',
        'Open Edit PDF, select text, images, or paths, and make the required changes. The workflow records a successful content edit; selecting an object alone does not complete this step.',
        'editor.edit',
        { requirements: [idle, scope, original], target: 'edit' },
      ),
      review(
        'check',
        'Review the edits',
        'Inspect the changed page and adjacent pages. Check text wrapping, image placement, and clipping. Undo or continue editing before exporting.',
        { target: 'edit' },
      ),
      activity(
        'export',
        'Export the edited PDF',
        'Choose export settings and save the PDF. Preparing or cancelling a save does not claim that a file was delivered.',
        'document.export',
        { requirements: [idle, scope, pages], target: 'export' },
      ),
      finish(),
    ],
  },
  {
    id: 'review-document',
    title: 'Annotate and review a document',
    category: 'Edit & review',
    icon: 'comments',
    description: 'Add review markup, inspect comments, and export the reviewed document.',
    steps: [
      openDocument(),
      activity(
        'annotate',
        'Add a review annotation',
        'Choose an annotation tool, place the markup on the page, and enter a useful comment. Tool selection alone does not finish this step.',
        'editor.annotate',
        { requirements: [idle, scope, pages], target: 'annotate' },
      ),
      review(
        'check',
        'Review comments and markup',
        'Use the Comments panel to inspect each annotation and its page. Resolve or update comments as needed.',
        { target: 'comments' },
      ),
      activity(
        'export',
        'Export the reviewed PDF',
        'Review the export settings, including editable versus flattened annotations, then save the PDF.',
        'document.export',
        { requirements: [idle, scope, pages], target: 'export' },
      ),
      finish(),
    ],
  },
  {
    id: 'publish-document',
    title: 'Prepare a document for delivery',
    category: 'Edit & review',
    icon: 'export',
    description:
      'Review pages, output settings, and document content, then export and verify delivery.',
    steps: [
      openDocument(),
      review(
        'check',
        'Review the document',
        'Check page order, orientation, names, comments, and any redactions. Use the existing manual tools for corrections.',
        { target: 'pages' },
      ),
      activity(
        'export',
        'Save the PDF',
        'Choose paper size, image quality, metadata, and annotation options in Export, then save.',
        'document.export',
        { requirements: [idle, scope, pages], target: 'export' },
      ),
      finish(),
    ],
  },
  {
    id: 'recipe-builder',
    title: 'Build a reusable workflow',
    category: 'Your workflows',
    icon: 'guide',
    description:
      'Combine batch operations and guided manual tools into a named, reusable sequence. Export recipes to share them.',
    steps: [
      review(
        'build',
        'Compose your workflow',
        'Choose a step, add it to the sequence, and arrange the steps in the order you want. Manual tools stop for your input. Save the recipe or start it on the current document.',
        { requirements: [idle], target: 'workflows' },
      ),
    ],
  },
];

export const TOOL_WORKFLOWS = guidance.flatMap((feature) =>
  feature.actions.map((action) => {
    const id = `${feature.id}/${action.id}`;
    const target = feature.id === 'projects' ? 'projects' : feature.destination;
    const requirements = [
      idle,
      scope,
      ...(feature.requires === 'pdf' ? [original] : feature.requires === 'page' ? [pages] : []),
    ];
    return {
      id: `tool:${id}`,
      guideId: id,
      title: action.title,
      category: feature.category,
      icon: feature.destination,
      description: `${feature.title}. ${action.instruction || feature.summary}`,
      feature,
      action,
      steps: [
        review(
          'prepare',
          `Prepare to ${action.title.charAt(0).toLowerCase()}${action.title.slice(1)}`,
          action.prepare || feature.prepare,
          { requirements, target },
        ),
        activity(
          'perform',
          action.title,
          action.instruction ||
            `${feature.perform} Use “${action.title}” in the tool panel. Completion is recorded only when that action succeeds.`,
          'editor.command',
          {
            requirements,
            target,
            operation: {
              kind: 'activity',
              key: 'editor.command',
              mode: 'manual',
              recovery: 'reconcile',
              input: { guideId: id },
            },
          },
        ),
        review('review', 'Check the result', action.review || feature.review, {
          requirements: [idle, scope],
          target,
        }),
      ],
    };
  }),
);

const all = [...BUILTIN_WORKFLOWS, ...TOOL_WORKFLOWS];
const byId = new Map(all.map((template) => [template.id, template]));
export const WORKFLOW_TEMPLATES = Object.freeze(all);

export function resolveWorkflow(id) {
  if (byId.has(id)) return byId.get(id);
  if (typeof id === 'string' && id.startsWith('tool:') && !id.includes('/')) {
    const feature = guidance.find((item) => item.id === id.slice(5));
    const action = feature?.actions.find(
      (item) => item.id === feature.primary || item.command === feature.primary,
    );
    if (action) return byId.get(`tool:${feature.id}/${action.id}`);
  }
  throw new Error('Choose an available workflow.');
}

export const RECIPE_OPERATIONS = [
  { id: 'batch.analyze', title: 'Measure scan quality', instruction: analyze().instruction },
  { id: 'batch.prepare', title: 'Clean up selected scans', instruction: prepare().instruction },
  { id: 'batch.ocr', title: 'Recognize text', instruction: recognize().instruction },
  {
    id: 'batch.rotate',
    title: 'Rotate selected pages',
    instruction:
      'Rotate the chosen pages by the configured quarter-turn. Review the result before continuing.',
  },
  {
    id: 'batch.order',
    title: 'Apply the previewed page order',
    instruction:
      'Apply the configured order to selected page positions. Every original page is retained. The operation is undoable.',
  },
  { id: 'batch.create', title: 'Create organized documents', instruction: create().instruction },
  {
    id: 'document.export',
    title: 'Export the current PDF',
    instruction: 'Review export settings and save the PDF.',
  },
  ...TOOL_WORKFLOWS.map((item) => ({
    id: item.id,
    title: item.title,
    instruction: item.steps[1].instruction,
  })),
];
const operationIds = new Set(RECIPE_OPERATIONS.map((item) => item.id));

export function validateRecipe(value) {
  if (!value || value.schema !== 'pdf-studio-workflow' || value.version !== 1)
    throw new Error('This is not a supported Pdf Studio workflow recipe.');
  if (
    typeof value.name !== 'string' ||
    !value.name.trim() ||
    value.name.length > 120 ||
    /[\u0000-\u001f]/.test(value.name)
  )
    throw new Error('Give the workflow a name between 1 and 120 characters.');
  if (typeof value.templateId !== 'string') throw new Error('The recipe has no workflow template.');
  if (value.templateId !== 'custom') resolveWorkflow(value.templateId);
  if (!value.config || typeof value.config !== 'object' || Array.isArray(value.config))
    throw new Error('The recipe settings must be an object.');
  // Only public, non-secret workflow settings cross the recipe boundary.
  const keys = new Set([
    'scope',
    'range',
    'order',
    'frontCount',
    'reverseBacks',
    'split',
    'pagesPerDocument',
    'boundaries',
    'nameTemplate',
    'excludeSeparators',
    'cleanup',
    'ocr',
    'language',
    'rotation',
    'steps',
  ]);
  const config = Object.fromEntries(Object.entries(value.config).filter(([key]) => keys.has(key)));
  if (JSON.stringify(config).length > 32_768) throw new Error('The recipe settings are too large.');
  for (const key of ['scope', 'range', 'order', 'split', 'boundaries', 'nameTemplate', 'language'])
    if (key in config && typeof config[key] !== 'string')
      throw new Error(`Invalid recipe setting: ${key}.`);
  for (const key of ['cleanup', 'ocr', 'reverseBacks', 'excludeSeparators'])
    if (key in config && typeof config[key] !== 'boolean')
      throw new Error(`Invalid recipe setting: ${key}.`);
  for (const key of ['frontCount', 'pagesPerDocument'])
    if (
      key in config &&
      !(key === 'frontCount' && config[key] === null) &&
      (!Number.isInteger(config[key]) || config[key] < 1 || config[key] > 10000)
    )
      throw new Error(`Invalid recipe setting: ${key}.`);
  if ('rotation' in config && ![90, 180, 270].includes(config.rotation))
    throw new Error('Invalid recipe rotation.');
  if (
    'language' in config &&
    !/^(eng|pol|deu|fra|spa|ita|por|nld)(\+(eng|pol|deu|fra|spa|ita|por|nld))*$/.test(
      config.language,
    )
  )
    throw new Error('Unsupported recipe language.');
  if (['range', 'boundaries'].some((key) => config[key]?.length > 10000))
    throw new Error('The recipe page range is too long.');
  normalizeBatchRecipe(
    Object.fromEntries(
      Object.entries(config).filter(
        ([key]) => !['cleanup', 'ocr', 'language', 'rotation', 'steps'].includes(key),
      ),
    ),
  );
  if (value.templateId === 'custom' || 'steps' in config) {
    if (
      !Array.isArray(config.steps) ||
      (value.templateId === 'custom' && !config.steps.length) ||
      config.steps.length > 64 ||
      config.steps.some((id) => !operationIds.has(id))
    )
      throw new Error('Choose between 1 and 64 supported workflow steps.');
  }
  return {
    schema: 'pdf-studio-workflow',
    version: 1,
    name: value.name.trim(),
    templateId: value.templateId,
    config: structuredClone(config),
  };
}

export function definitionFor(template, config = {}) {
  let steps = template.steps;
  if (template.id === 'custom') {
    const recipe = validateRecipe({
      schema: 'pdf-studio-workflow',
      version: 1,
      name: template.title,
      templateId: 'custom',
      config,
    });
    steps = [
      collect(),
      ...recipe.config.steps.map((id, index) => {
        if (id.startsWith('tool:')) {
          const tool = resolveWorkflow(id),
            base = tool.steps[1];
          return {
            ...base,
            id: `task-${index + 1}`,
            instruction: `${tool.action.prepare || tool.feature.prepare}\n\n${base.instruction}\n\nCheck: ${tool.action.review || tool.feature.review}`,
          };
        }
        const operation = RECIPE_OPERATIONS.find((item) => item.id === id);
        return activity(`task-${index + 1}`, operation.title, operation.instruction, id, {
          requirements: [
            idle,
            scope,
            pages,
            ...(['batch.order', 'batch.create'].includes(id)
              ? [requirement('batch_valid', 'Resolve the document preview before continuing.')]
              : []),
          ],
        });
      }),
      finish(),
    ];
  }
  return {
    id: `pdf-studio:${template.id}`,
    revision: 1,
    title: template.title,
    summary: template.description || '',
    max_parallel: 1,
    steps: linear(steps),
  };
}

export function toolCommandMatches(template, command) {
  const action = template?.action;
  return (
    !!action &&
    command?.type === action.command &&
    (!action.operation || command.command?.type === action.operation) &&
    (!action.kind || command.kind === action.kind)
  );
}

const contentEditCommands = new Set([
  'pdf-add-text',
  'pdf-replace-text',
  'pdf-add-image',
  'pdf-replace-image',
  ...[
    'transform',
    'geometry',
    'nudge',
    'rotate',
    'flip',
    'delete',
    'duplicate',
    'cut',
    'paste',
    'paste-in-place',
    'group',
    'ungroup',
    'promote-inline-image',
    'node-move',
    'node-insert',
    'node-delete',
    'node-convert',
    'node-nudge',
    'text-frame',
    'arrange',
    'align',
    'distribute',
    'style',
    'text',
    'crop',
  ].map((name) => `pdf-object-${name}`),
]);
const reviewEditCommands = new Set([
  'annotate',
  ...['paste', 'update', 'move', 'resize', 'duplicate', 'reply', 'reply-update', 'resolve'].map(
    (name) => `annotation-${name}`,
  ),
]);

// Match the actual commit commands, excluding selection, inspection and draft
// updates. The host also verifies that the document revision really changed.
export const contentEditCommandMatches = (command) => contentEditCommands.has(command?.type);
export const reviewEditCommandMatches = (command) => reviewEditCommands.has(command?.type);

export function templateSummary(template) {
  return {
    id: template.id,
    title: template.title,
    description: template.description,
    category: template.category,
    icon: template.icon,
    steps: template.steps?.length || 0,
  };
}
