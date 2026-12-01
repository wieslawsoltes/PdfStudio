import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile, readdir } from 'node:fs/promises';
import { ANNOTATION_KINDS } from '../web/lib/annotation-model.js';

const root = new URL('../', import.meta.url);
const read = (path) => readFile(new URL(path, root), 'utf8');
const catalog = JSON.parse(await read('crates/pdf-studio-ui/src/guidance_catalog.json'));
const uiDirectory = 'crates/pdf-studio-ui/src/';
const ui = new Map(
  await Promise.all(
    (await readdir(new URL(uiDirectory, root)))
      .filter((name) => name.endsWith('.rs') && !name.startsWith('guidance'))
      .map(async (name) => [
        name,
        // Test fixtures may contain PDF operators such as {type:"move"}; they
        // are data, not commands emitted by the production native view.
        (await read(uiDirectory + name)).replace(/\n#\[cfg\(test\)\]\s*\nmod tests\b[\s\S]*$/, ''),
      ]),
  ),
);
const actions = catalog.flatMap((feature) =>
  feature.actions.map((action) => ({ ...action, feature: feature.id })),
);
const commandSet = new Set(actions.map((action) => action.command));

// Small source reader for balanced Rust calls. Unlike a .*? expression this
// keeps nested closures, JSON, tuples, and macro calls together. It is not a
// Rust parser; assertions below inspect only stable public UI construction
// idioms. Native engine tests validate runtime matching and receipt lifetimes.
function rustCalls(source, names) {
  const pattern = new RegExp(`\\b(${names.join('|')})\\s*\\(`, 'g');
  const calls = [];
  for (const match of source.matchAll(pattern)) {
    const start = match.index + match[0].length;
    const args = [];
    let argument = start;
    let depth = 1;
    let quote = false;
    let escaped = false;
    for (let index = start; index < source.length; index++) {
      const char = source[index];
      if (quote) {
        if (escaped) escaped = false;
        else if (char === '\\') escaped = true;
        else if (char === '"') quote = false;
        continue;
      }
      if (char === '"') {
        quote = true;
        continue;
      }
      if ('([{'.includes(char)) depth++;
      else if (')]}'.includes(char)) depth--;
      if (depth === 1 && char === ',') {
        args.push(source.slice(argument, index).trim());
        argument = index + 1;
      }
      if (depth === 0) {
        args.push(source.slice(argument, index).trim());
        calls.push({ name: match[1], args, body: source.slice(start, index) });
        break;
      }
    }
  }
  return calls;
}

const literal = (source = '') => /^"([^"\\]*)"$/.exec(source)?.[1];
const typeLiterals = (source) =>
  [...source.matchAll(/"type"\s*:\s*"([^"\\]+)"/g)].map((match) => match[1]);

function emittedCommands() {
  const commands = new Map();
  const add = (name, file) => {
    if (!name) return;
    const locations = commands.get(name) || new Set();
    locations.add(file);
    commands.set(name, locations);
  };
  for (const [file, source] of ui) {
    for (const call of rustCalls(source, ['command', 'dispatch', 'panel_action'])) {
      if (call.name === 'command') add(literal(call.args[0]), file);
      if (call.name === 'panel_action') add(literal(call.args[1]), file);
      if (call.name === 'dispatch') {
        // First type belongs to the outer host command. Nested layer/tag
        // operations are checked independently against their real buttons.
        for (const command of typeLiterals(call.body)) add(command, file);
        for (const match of call.body.matchAll(
          /"type"\s*:\s*if\s+[^{}]+\{\s*"([^"]+)"\s*\}\s*else\s*\{\s*"([^"]+)"\s*\}/g,
        )) {
          add(match[1], file);
          add(match[2], file);
        }
      }
    }
    // Manipulation::command and the reply draft saver build an outbound JSON
    // value before dispatching it. Keep those producer values in the inventory.
    // Structure-tools JSON additionally contains its nested layer/tag schema;
    // those are audited by the dedicated operation test instead.
    if (file !== 'structure_tools.rs') {
      for (const call of rustCalls(source, ['json!'])) {
        add(typeLiterals(call.body)[0], file);
      }
    }
    if (['document_tools.rs', 'text_tools.rs'].includes(file)) {
      for (const call of rustCalls(source, ['action'])) add(literal(call.args[0]), file);
    }
    for (const match of source.matchAll(/Target::Command\("([^"]+)"\)/g)) {
      add(match[1], file);
    }
  }
  return commands;
}

const emitted = emittedCommands();

// Each exclusion has a behavioral reason. These are transient editor inputs,
// presentation commands, or cancellation controls, not standalone operations
// that a guide should claim to have performed. New public commands fail the
// coverage test until they receive guidance or an explicit reviewed reason.
const excludedCommands = new Map([
  [
    'workflow',
    'Workflow orchestration, drafts, review gates and recovery use the reusable workflow engine and its runtime tests; tool steps retain these catalog action bindings.',
  ],
  ['pdf-option', 'Updates a draft consumed by an actual PDF edit command.'],
  ['doc-option', 'Updates a draft consumed by a document-tools operation.'],
  ['doc-secret', 'Transient password input; never a persisted operation proof.'],
  ['cert-option', 'Certificate operation draft settings.'],
  ['cert-secret', 'Transient certificate credential input.'],
  ['export-option', 'Export settings are completed by the export operation.'],
  ['ocr-option', 'Recognition settings are completed by the OCR operation.'],
  ['text-option', 'Defaults for an annotation that has not been placed yet.'],
  ['signing-option', 'Agreement draft input consumed by prepare/send.'],
  ['signing-field-option', 'Signing field draft input.'],
  ['signing-recipient-option', 'Recipient draft input.'],
  ['signing-ops-option', 'Provider-operation draft input.'],
  ['signing-ops-parameter', 'Provider-operation request parameter input.'],
  ['tool', 'Activates a tool; actual placement/manipulation supplies proof.'],
  ['select-page', 'Prerequisite navigation, not document processing.'],
  ['pdf-select-run', 'Selects the input to the guided replace-text operation.'],
  ['pdf-select-image', 'Selects the input to the guided replace-image operation.'],
  ['pdf-object-properties', 'Native inspector presentation; host intentionally has no operation.'],
  ['view-pages', 'Virtualized viewport preview demand, not a user command.'],
  ['view-thumbnails', 'Virtualized thumbnail demand, not a user command.'],
  ['crop-change', 'Interactive uncommitted crop draft; apply-crop commits it.'],
  ['crop-cancel', 'Cancels an uncommitted crop instead of completing an operation.'],
  ['camera-close', 'Closes capture UI; camera-capture owns page-creation proof.'],
  ['pdf-font-cancel', 'Discards an uncommitted font import.'],
  ['doc-unlock-cancel', 'Discards a pending encrypted-file import.'],
  ['storage-cancel', 'Cancels a transfer; cannot stand for successful transfer.'],
  ['signing-ops-cancel', 'Cancels a provider task; cannot stand for its success.'],
  ['guide-library', 'Opens guide discovery, not a document operation.'],
  ['help-library', 'Opens contextual help discovery, not a document operation.'],
]);

function mountedNames() {
  const names = new Set();
  for (const [file, source] of ui) {
    for (const match of source.matchAll(/(?:\.name\(\s*|\bname\s*:\s*)"([^"\\]+)"/g)) {
      names.add(match[1]);
    }
    for (const call of rustCalls(source, [
      'named_button',
      'panel_button',
      'compact_button',
      'inspector_group',
      'start_action',
    ])) {
      const name = literal(call.args[0]);
      if (name) names.add(name);
    }
    for (const call of rustCalls(source, [
      'field',
      'select_field',
      'value_slider',
      'panel_action',
    ])) {
      const name = literal(call.args[1]);
      if (name) names.add(name);
    }
    if (['document_tools.rs', 'text_tools.rs'].includes(file)) {
      for (const call of rustCalls(source, ['action'])) {
        const name = literal(call.args[0]);
        if (name) names.add(name);
      }
      for (const call of rustCalls(source, ['section'])) {
        const title = literal(call.args[0]);
        const prefix = file === 'document_tools.rs' ? 'doc-section-' : 'text-section-';
        if (title) names.add(prefix + title.toLowerCase().replace(/[^a-z0-9]/g, '-'));
      }
    }
    for (const match of source.matchAll(/appearance::settings\(\s*"([^"]+)"/g)) {
      names.add(match[1]);
    }
    for (const call of rustCalls(source, ['inspection_header'])) {
      const name = literal(call.args[1]);
      if (name) names.add(name);
    }
  }
  // These names are produced from fixed UI catalogs, unlike ephemeral
  // document/row identities. Derive their suffixes from those same controls.
  const toolBlock = ui.get('review.rs').split('pub const TOOLS:')[1].split('];')[0];
  for (const match of toolBlock.matchAll(/\("([^"]+)",\s*"[^"]+"\)/g)) {
    names.add(`tool-${match[1]}`);
  }
  const layoutBlock = ui.get('toolbars.rs').split('let layout_modes = [')[1]?.split(']')[0] || '';
  for (const match of layoutBlock.matchAll(/\("([^"]+)"\s*,/g))
    names.add(`view-layout-${match[1]}`);
  for (const call of rustCalls(ui.get('inspector.rs'), ['preset'])) {
    const value = literal(call.args[1]);
    if (value) names.add(`preset-${value}`);
  }
  return names;
}

test('every guide destination resolves to a real native pane or top-level destination', () => {
  const workspace = ui.get('workspace.rs');
  const paneKeys = workspace.split('impl Pane {')[1].split('pub fn title')[0];
  const destinationKeys = workspace.split('impl Destination {')[1].split('pub fn title')[0];
  const routes = new Set(
    [...`${paneKeys}\n${destinationKeys}`.matchAll(/Self::\w+\s*=>\s*"([^"]+)"/g)].map(
      (match) => match[1],
    ),
  );
  for (const feature of catalog) {
    assert.ok(
      routes.has(feature.destination),
      `${feature.id}: unknown destination ${feature.destination}`,
    );
  }
  const covered = new Set(catalog.map((feature) => feature.destination));
  for (const route of routes) {
    // Discovery destinations host workflows; they are not document operations
    // to wrap in another workflow. Workflow lifecycle has its own runtime gate.
    if (!['tools', 'workflows'].includes(route))
      assert.ok(covered.has(route), `${route} has no guided feature`);
  }
});

test('catalog identities, prerequisites and help copy are usable independently of display titles', () => {
  const ids = new Set();
  for (const feature of catalog) {
    assert.match(feature.id, /^[a-z0-9]+(?:-[a-z0-9]+)*$/);
    assert.ok(!ids.has(feature.id), `duplicate feature ${feature.id}`);
    ids.add(feature.id);
    assert.ok(
      ['none', 'page', 'pdf'].includes(feature.requires),
      `${feature.id}: unknown readiness rule`,
    );
    for (const field of ['title', 'category', 'summary', 'prepare', 'perform', 'review']) {
      assert.ok(
        typeof feature[field] === 'string' && feature[field].trim(),
        `${feature.id}: empty ${field}`,
      );
      assert.doesNotMatch(
        feature[field],
        /\b(?:TODO|TBD|placeholder)\b/i,
        `${feature.id}: unfinished ${field}`,
      );
    }
    assert.ok(feature.actions.length > 0, `${feature.id} has no real operation`);
    const primaryById = feature.actions.find((action) => action.id === feature.primary);
    const primaryByCommand = feature.actions.filter((action) => action.command === feature.primary);
    assert.ok(
      primaryById || primaryByCommand.length === 1,
      `${feature.id}: primary action is missing or ambiguous`,
    );
    for (const action of feature.actions) {
      const id = `${feature.id}/${action.id}`;
      assert.ok(!ids.has(id), `duplicate action ${id}`);
      ids.add(id);
      assert.match(action.id, /^[a-z0-9]+(?:-[a-z0-9]+)*$/);
      assert.ok(action.title.trim(), `${id}: missing user-facing title`);
      if (action.kind) {
        assert.equal(action.command, 'annotate', `${id}: kind filter on a non-annotation command`);
        assert.ok(ANNOTATION_KINDS.includes(action.kind), `${id}: unsupported annotation kind`);
      }
      if (action.operation) {
        assert.ok(
          ['doc-layer', 'doc-accessibility'].includes(action.command),
          `${id}: invalid nested command filter`,
        );
      }
    }
  }
});

test('guided commands have actual host handlers and native emitters, not just similarly named buttons', async () => {
  const libraries = await readdir(new URL('web/lib/', root));
  const sources = await Promise.all(
    libraries.filter((file) => file.endsWith('.js')).map((file) => read(`web/lib/${file}`)),
  );
  const handlers = new Set();
  for (const source of sources) {
    for (const match of source.matchAll(/case\s+['"]([^'"]+)['"]\s*:/g)) handlers.add(match[1]);
    for (const match of source.matchAll(/(?:\btype|command\.type)\s*===\s*['"]([^'"]+)['"]/g))
      handlers.add(match[1]);
  }
  const missing = [];
  for (const action of actions) {
    if (!handlers.has(action.command))
      missing.push(`${action.feature}/${action.id}: no host handler for ${action.command}`);
    if (!emitted.has(action.command))
      missing.push(`${action.feature}/${action.id}: no native emitter for ${action.command}`);
    assert.notEqual(
      action.command,
      'pdf-object-properties',
      'An inspector-open intent is not a completed PDF operation.',
    );
  }
  assert.deepEqual(missing, [], missing.join('\n'));
});

test('visible operation emitters are guided or explicitly excluded as draft/presentation controls', () => {
  const missing = [...emitted]
    .filter(([command]) => !commandSet.has(command) && !excludedCommands.has(command))
    .map(([command, files]) => `${command} (${[...files].join(', ')})`);
  assert.deepEqual(missing, [], `Operations without guidance:\n${missing.join('\n')}`);
});

test('every annotation tool completes from its actual annotation kind, never tool activation', () => {
  const toolBlock = ui.get('review.rs').split('pub const TOOLS:')[1].split('];')[0];
  const nativeKinds = [...toolBlock.matchAll(/\("([^"]+)",\s*"[^"]+"\)/g)].map((match) => match[1]);
  assert.deepEqual(
    new Set(nativeKinds),
    new Set(ANNOTATION_KINDS),
    'Native tools and supported model kinds diverged.',
  );
  for (const kind of nativeKinds) {
    assert.ok(
      actions.some(
        (action) =>
          action.command === 'annotate' && action.kind === kind && action.anchor === `tool-${kind}`,
      ),
      `${kind}: missing guide with a real placement receipt and visible tool anchor`,
    );
  }
});

test('layer and accessibility guides match the nested operation emitted by their real controls', () => {
  const source = ui.get('structure_tools.rs');
  const mismatches = [];
  for (const button of rustCalls(source, ['panel_button'])) {
    const anchor = literal(button.args[0]);
    if (!anchor) continue;
    for (const call of rustCalls(button.body, ['layer', 'tag'])) {
      const operation = typeLiterals(call.body)[0];
      if (!operation) continue;
      const command = call.name === 'layer' ? 'doc-layer' : 'doc-accessibility';
      if (
        !actions.some(
          (action) =>
            action.anchor === anchor &&
            action.command === command &&
            action.operation === operation,
        )
      ) {
        mismatches.push(`${anchor}: expected ${command}/${operation}`);
      }
    }
  }
  assert.deepEqual(mismatches, [], mismatches.join('\n'));
});

test('help anchors name real controls or stable semantic regions, not command strings', () => {
  const names = mountedNames();
  const missing = [];
  for (const feature of catalog) {
    for (const anchor of [feature.anchor, ...feature.aliases]) {
      if (!names.has(anchor)) missing.push(`${feature.id}: ${anchor}`);
    }
    for (const action of feature.actions) {
      if (!names.has(action.anchor)) missing.push(`${feature.id}/${action.id}: ${action.anchor}`);
    }
  }
  assert.deepEqual(missing, [], `Unresolvable help targets:\n${[...new Set(missing)].join('\n')}`);
});
