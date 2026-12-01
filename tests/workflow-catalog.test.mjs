import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import guidance from '../crates/pdf-studio-ui/src/guidance_catalog.json' with { type: 'json' };
import {
  BUILTIN_WORKFLOWS,
  TOOL_WORKFLOWS,
  WORKFLOW_TEMPLATES,
  RECIPE_OPERATIONS,
  resolveWorkflow,
  definitionFor,
  validateRecipe,
  toolCommandMatches,
  contentEditCommandMatches,
  reviewEditCommandMatches,
  templateSummary,
} from '../web/lib/workflow-catalog.js';

const recipe = (config = {}, templateId = 'scan-batch') => ({
  schema: 'pdf-studio-workflow',
  version: 1,
  name: 'My workflow',
  templateId,
  config,
});
const actions = guidance.flatMap((feature) =>
  feature.actions.map((action) => ({
    feature,
    action,
    id: `${feature.id}/${action.id}`,
  })),
);

test('complete editing flows accept real commits while excluding selection and text drafts', () => {
  for (const type of [
    'pdf-object-style',
    'pdf-object-text',
    'pdf-object-text-frame',
    'pdf-object-geometry',
    'pdf-object-rotate',
    'pdf-object-node-convert',
    'pdf-object-group',
    'pdf-object-paste-in-place',
    'pdf-add-image',
  ])
    assert.equal(contentEditCommandMatches({ type }), true, type);
  for (const type of [
    'pdf-object-select',
    'pdf-object-run-add',
    'pdf-object-run-apply',
    'pdf-object-node-select',
    'pdf-object-copy',
    'pdf-object-properties',
    'pdf-inspect',
    'pdf-text-frame-apply',
    'pdf-apply',
  ])
    assert.equal(contentEditCommandMatches({ type }), false, type);
  for (const type of ['annotate', 'annotation-reply', 'annotation-update', 'annotation-paste'])
    assert.equal(reviewEditCommandMatches({ type }), true, type);
  for (const type of ['annotation-select', 'annotation-copy', 'annotation-reply-add', 'tool'])
    assert.equal(reviewEditCommandMatches({ type }), false, type);
});

test('every native named action has exactly one workflow bound to its unchanged guide identity', () => {
  assert.equal(TOOL_WORKFLOWS.length, actions.length);
  assert.equal(new Set(TOOL_WORKFLOWS.map((item) => item.guideId)).size, actions.length);
  const indexed = new Map(TOOL_WORKFLOWS.map((item) => [item.guideId, item]));
  for (const { id, feature, action } of actions) {
    const template = indexed.get(id);
    assert.ok(template, id);
    assert.equal(template.id, `tool:${id}`);
    assert.equal(template.title, action.title);
    assert.equal(template.feature.id, feature.id);
    const operation = template.steps.find((step) => step.operation.kind === 'activity').operation;
    assert.equal(operation.key, 'editor.command');
    assert.equal(operation.input.guideId, id);
    assert.equal(operation.mode, 'manual');
    assert.equal(operation.recovery, 'reconcile');
    assert.ok(template.steps.some((step) => step.operation.kind === 'review'));
  }
});

test('workspace catalog identities, operation registry and summaries are stable and unique', () => {
  assert.equal(new Set(WORKFLOW_TEMPLATES.map((item) => item.id)).size, WORKFLOW_TEMPLATES.length);
  assert.equal(new Set(RECIPE_OPERATIONS.map((item) => item.id)).size, RECIPE_OPERATIONS.length);
  for (const template of WORKFLOW_TEMPLATES) {
    assert.equal(resolveWorkflow(template.id), template);
    const summary = templateSummary(template);
    assert.equal(summary.id, template.id);
    assert.equal(summary.steps, template.steps.length);
    assert.ok(summary.title && summary.description && summary.category);
    assert.ok(!('operation' in summary) && !('config' in summary));
  }
  assert.throws(() => resolveWorkflow('not-a-tool'), /available/i);
});

test('project workflows target Projects and storage workflows target Locations regardless of the previous Files tab', () => {
  for (const [featureId, target] of [
    ['projects', 'projects'],
    ['files', 'files'],
  ]) {
    const workflows = TOOL_WORKFLOWS.filter((template) => template.feature.id === featureId);
    assert.ok(workflows.length > 0);
    for (const template of workflows) {
      assert.ok(
        template.steps.every((step) => step.target === target),
        template.id,
      );
      const custom = definitionFor(
        { id: 'custom', title: 'Workspace task' },
        { steps: [template.id] },
      );
      assert.equal(custom.steps[1].target, target, `custom ${template.id}`);
    }
  }
});

test('every workflow has a linear dependency chain and real operation completion gates', () => {
  const operations = new Set(
    RECIPE_OPERATIONS.filter((item) => !item.id.startsWith('tool:')).map((item) => item.id),
  );
  operations.add('editor.command');
  operations.add('editor.edit');
  operations.add('editor.annotate');
  for (const template of WORKFLOW_TEMPLATES) {
    const before = JSON.stringify(template);
    const definition = definitionFor(template, template.defaults || {});
    assert.equal(definition.max_parallel, 1);
    assert.ok(definition.revision > 0);
    assert.equal(
      new Set(definition.steps.map((step) => step.id)).size,
      definition.steps.length,
      template.id,
    );
    definition.steps.forEach((step, index) => {
      assert.deepEqual(step.dependencies, index ? [definition.steps[index - 1].id] : []);
      assert.ok(step.title && step.instruction);
      if (step.operation.kind === 'activity') {
        assert.ok(operations.has(step.operation.key), `${template.id}/${step.id}`);
        assert.equal(step.operation.mode, 'manual');
        assert.ok(step.resources.includes('document'));
      }
    });
    assert.equal(
      JSON.stringify(template),
      before,
      'definition creation must not mutate shared templates',
    );
  }
});

test('native workflow matcher delegates to the same catalog and focus checks as existing guides', async () => {
  const source = await readFile(
    new URL('../crates/pdf-studio-ui/src/lib.rs', import.meta.url),
    'utf8',
  );
  const guidanceSource = await readFile(
    new URL('../crates/pdf-studio-ui/src/guidance.rs', import.meta.url),
    'utf8',
  );
  assert.match(
    source,
    /pub fn workflow_matches_action[\s\S]*?guidance::matches_action\(id, command\)/,
  );
  assert.match(guidanceSource, /pub fn matches_action[\s\S]*?catalog::resolve\(id\)/);
  assert.match(guidanceSource, /pub fn matches_action[\s\S]*?action\.matches\(command\)/);
  assert.match(guidanceSource, /pub fn matches_action[\s\S]*?get_focused_element/);
});

test('manual matching rejects unrelated transports, sibling operation kinds and annotation kinds', () => {
  for (const template of TOOL_WORKFLOWS) {
    const action = template.action;
    const matching = {
      type: action.command,
      ...(action.operation ? { command: { type: action.operation } } : {}),
      ...(action.kind ? { kind: action.kind } : {}),
    };
    assert.equal(toolCommandMatches(template, matching), true, template.id);
    assert.equal(toolCommandMatches(template, { ...matching, type: 'unrelated-operation' }), false);
    if (action.operation)
      assert.equal(
        toolCommandMatches(template, {
          ...matching,
          command: { type: 'unrelated-nested-operation' },
        }),
        false,
      );
    if (action.kind)
      assert.equal(
        toolCommandMatches(template, { ...matching, kind: 'unrelated-annotation' }),
        false,
      );
  }
});

test('custom recipes preserve ordering, duplicates and exact native tool bindings', () => {
  const tool = TOOL_WORKFLOWS.find((item) => item.action.operation) || TOOL_WORKFLOWS[0];
  const config = { steps: ['batch.analyze', tool.id, 'batch.analyze', 'document.export'] };
  const value = validateRecipe(recipe(config, 'custom'));
  const definition = definitionFor({ id: 'custom', title: 'My workflow' }, value.config);
  assert.deepEqual(
    definition.steps.slice(1, -1).map((step) => step.id),
    ['task-1', 'task-2', 'task-3', 'task-4'],
  );
  assert.equal(definition.steps[2].operation.input.guideId, tool.guideId);
  assert.equal(definition.steps[2].operation.key, 'editor.command');
  assert.equal(definition.steps[3].operation.key, 'batch.analyze');
});

test('recipe validation rejects unknown schemas, unsupported templates and executable activity injection', () => {
  for (const value of [
    null,
    {},
    { ...recipe(), version: 2 },
    { ...recipe(), schema: 'executable' },
    { ...recipe(), name: '' },
    { ...recipe(), name: 'bad\nname' },
    { ...recipe(), name: 'x'.repeat(121) },
    recipe({}, 'tool:missing'),
    recipe([], 'scan-batch'),
    recipe({ steps: ['fetch.remote-url'] }, 'custom'),
    recipe({ steps: [{ key: 'batch.create', input: { script: 'arbitrary-code' } }] }, 'custom'),
    recipe({ steps: [] }, 'custom'),
    recipe({ steps: Array(65).fill('batch.analyze') }, 'custom'),
  ])
    assert.throws(() => validateRecipe(value));
});

test('recipe export strips foreign command payloads, page identities and credentials', () => {
  const value = validateRecipe({
    ...recipe({
      scope: 'all',
      cleanup: true,
      steps: ['batch.analyze'],
      password: 'secret',
      providerToken: 'secret',
      command: { type: 'arbitrary' },
      separatorIds: ['private-page'],
      confirmedSeparatorIds: ['private-page'],
      sourceBytes: [1, 2, 3],
      documentId: 'private-document',
      reviewFilter: 'all',
    }),
    definition: { steps: [{ operation: 'arbitrary-code' }] },
    checkpoint: { output: 'secret' },
  });
  const serialized = JSON.stringify(value);
  for (const secret of [
    'secret',
    'arbitrary-code',
    'private-page',
    'private-document',
    'sourceBytes',
    'checkpoint',
  ])
    assert.equal(serialized.includes(secret), false, secret);
  assert.equal(value.config.cleanup, true);
  assert.equal(value.config.scope, 'all');
});

test('allowed recipe settings cannot smuggle object graphs or secrets through their values', () => {
  for (const config of [
    { language: { password: 'secret' } },
    { rotation: { token: 'secret' } },
    { range: ['secret'] },
    { nameTemplate: { clientSecret: 'secret' } },
    { cleanup: 'true' },
    { ocr: 1 },
    { reverseBacks: {} },
    { excludeSeparators: [] },
    { scope: 'all', steps: [{ password: 'secret' }] },
    { scope: 'all', steps: ['unknown.remote.activity'] },
  ])
    assert.throws(() => validateRecipe(recipe(config)), JSON.stringify(config));
});

test('recipe option enums and numeric bounds reject unusable configurations on import', () => {
  for (const config of [
    { scope: 'unknown' },
    { order: 'shuffle-code' },
    { split: 'remote' },
    { rotation: 45 },
    { rotation: Infinity },
    { frontCount: -1 },
    { frontCount: 2.5 },
    { pagesPerDocument: 0 },
    { pagesPerDocument: 1.5 },
    { nameTemplate: '../outside' },
    { nameTemplate: '{unsupported-token}' },
    { language: 'eng; execute' },
  ])
    assert.throws(() => validateRecipe(recipe(config)), JSON.stringify(config));
});

test('recipe validation returns detached safe data suitable for a reusable stored template', () => {
  const source = recipe({ steps: ['batch.analyze'], language: 'eng', rotation: 90 }, 'custom');
  const validated = validateRecipe(source);
  source.config.steps.push('arbitrary.remote.activity');
  assert.deepEqual(validated.config.steps, ['batch.analyze']);
  assert.equal(validated.config.rotation, 90);
});

test('all built-in batch workflows make source selection and review explicit', () => {
  for (const id of [
    'scan-batch',
    'organize-pages',
    'searchable-archive',
    'batch-cleanup',
    'batch-ocr',
  ]) {
    const template = BUILTIN_WORKFLOWS.find((item) => item.id === id);
    assert.ok(template);
    const definition = definitionFor(template);
    assert.equal(definition.steps[0].id, 'collect');
    assert.equal(definition.steps[0].operation.kind, 'review');
    assert.equal(definition.steps.at(-1).operation.kind, 'review');
    assert.ok(definition.steps[0].requirements.some((item) => item.condition.key === 'has_pages'));
  }
});
