#!/usr/bin/env node
/**
 * Exercise the actual footer registration code and tests against FerroUI's
 * actual signal/owner runtime, without compiling the native renderer.
 *
 * The only harness adapters are native thread-local storage and an absent
 * component render owner. This checks notification/disposal semantics, not
 * native control mounting, layout, focus, or pointer routing.
 */
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const toolbarPath = join(root, 'crates/pdf-studio-ui/src/toolbars.rs');
const toolbar = readFileSync(toolbarPath, 'utf8');

function between(source, start, end, description) {
  const first = source.indexOf(start);
  const last = source.indexOf(end, first + start.length);
  if (
    first < 0 ||
    last < 0 ||
    source.indexOf(start, first + start.length) >= 0 ||
    source.indexOf(end, last + end.length) >= 0
  ) {
    throw new Error(`Cannot uniquely extract ${description}; update source boundaries explicitly.`);
  }
  return source.slice(first, last);
}

const registration = between(
  toolbar,
  'ferroui_base::ferro_thread_local! {',
  '/// Separate explicit navigation',
  'reading-footer registration',
);
const tests = between(
  toolbar,
  '#[cfg(test)]\nmod reading_footer_tests {',
  '#[component(rerender)]\nfn ViewSettingsPane(',
  'reading-footer lifecycle tests',
);

const temporary = mkdtempSync(join(tmpdir(), 'pdfstudio-reading-footer-'));
const source = join(temporary, 'reading_footer.rs');
const executable = join(
  temporary,
  process.platform === 'win32' ? 'reading_footer.exe' : 'reading_footer',
);

try {
  writeFileSync(
    source,
    `
#![allow(dead_code)]
extern crate self as ferroui_base;
extern crate self as ferroui_view;

#[macro_export]
macro_rules! ferro_thread_local {
    ($($tokens:tt)*) => { std::thread_local! { $($tokens)* } };
}

#[path = ${JSON.stringify(join(root, 'FerroUI/src/FerroUI.View/reactive.rs'))}]
mod reactive;
pub use reactive::{effect, on_cleanup, signal, Owner, Signal};

mod hooks {
    pub fn render_owner() -> Option<crate::Owner> { None }
}

#[path = ${JSON.stringify(join(root, 'crates/pdf-studio-ui/src/page_layout.rs'))}]
mod page_layout;

mod footer_lifecycle {
    use crate::{on_cleanup, Signal};
    use crate::page_layout::ReadingPosition;
    use std::cell::Cell;
    use std::rc::Rc;

${registration}
${tests}
}
`,
  );
  for (const [command, args] of [
    ['rustc', ['--edition=2021', '--test', source, '-o', executable]],
    [executable, process.argv.slice(2)],
  ]) {
    const result = spawnSync(command, args, { cwd: root, stdio: 'inherit' });
    if (result.error) throw result.error;
    if (result.status !== 0) {
      process.exitCode = result.status ?? 1;
      break;
    }
  }
} finally {
  rmSync(temporary, { recursive: true, force: true });
}
