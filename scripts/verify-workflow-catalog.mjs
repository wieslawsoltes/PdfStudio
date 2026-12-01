#!/usr/bin/env node
// Validate the real JavaScript-generated catalog with the Rust engine contract.
import { execFileSync } from 'node:child_process';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  WORKFLOW_TEMPLATES,
  RECIPE_OPERATIONS,
  definitionFor,
} from '../web/lib/workflow-catalog.js';

const directory = await mkdtemp(join(tmpdir(), 'pdf-studio-workflow-catalog-'));
try {
  const definitions = WORKFLOW_TEMPLATES.map((template) =>
    definitionFor(template, template.defaults || {}),
  );
  // Also cover a maximal recipe mixing batch and manual operations, including
  // repeated activities with distinct step identities.
  definitions.push(
    definitionFor(
      { id: 'custom', title: 'Mixed reusable workflow' },
      { steps: RECIPE_OPERATIONS.slice(0, 64).map((operation) => operation.id) },
    ),
  );
  const path = join(directory, 'definitions.json');
  await writeFile(path, JSON.stringify(definitions));
  execFileSync(
    'cargo',
    ['run', '--locked', '-p', 'ferroui-workflow', '--example', 'validate_definitions', '--', path],
    { cwd: fileURLToPath(new URL('..', import.meta.url)), stdio: 'inherit' },
  );
} finally {
  await rm(directory, { recursive: true, force: true });
}
