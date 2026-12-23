// The `use:` line of `listen-fire modules show`, pasted into a program, passes `listen-fire check`: for a module
// that offers plugins, one that is connected as an adapter, and one that fills a role. The real binary, the bundled
// webhook module, the dictionary test module served as a Node process, and the installed models role module.

import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf as lfSync } from './example';
import { lf, ok } from './interactive';
import { withAnthropicModels } from './role_module';

const REPO = resolve(__dirname, '../../../..');
process.env.LF_MODULES_DIR ??= join(REPO, 'modules');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');

function freshProject(): string {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-use-line-')), 'project');
  assert.equal(lfSync(join(dir, '..'), 'init', 'project').code, 0);
  return dir;
}

/** The line `modules show` ends with, as one the program can start with. */
function useLine(shown: string): string {
  const lines = shown.split('\n').filter((line) => line.startsWith('use: '));
  assert.equal(lines.length, 1, shown);
  return (lines[0] ?? '').slice('use: '.length);
}

/** `line` alone in a file of the project, which the whole project's check then reads. */
function checkedWith(dir: string, line: string): { code: number; out: string } {
  mkdirSync(join(dir, 'movements'), { recursive: true });
  writeFileSync(join(dir, 'movements/pasted.mvt'), `${line}\n`);
  return lfSync(dir, 'check');
}

test('the use line of a module that offers plugins checks clean when pasted', () => {
  const dir = freshProject();
  mkdirSync(join(dir, 'externals/dictionary'), { recursive: true });
  writeFileSync(join(dir, 'externals/dictionary/lf-external.yaml'), `name: dictionary\nkind: plugin\nmodule: ${JSON.stringify(join(REPO, 'test-modules/dictionary/dictionary.ts'))}\n`);
  const shown = lfSync(dir, 'modules', 'show', 'dictionary');
  assert.equal(shown.code, 0, shown.out);
  const line = useLine(shown.out);
  const checked = checkedWith(dir, line);
  assert.equal(checked.code, 0, `${line}\n${checked.out}`);
  assert.match(checked.out, /0 error\(s\)/);
});

test('the use line of an adapter checks clean when pasted', async () => {
  const dir = freshProject();
  await ok(lf(dir, ['connect', '@lf/webhook', '--yes']));
  await ok(lf(dir, ['credential', 'add', '--module', 'webhook', 'my_hook'], { answers: ['none', '', '', '', '', ''] }));
  const shown = lfSync(dir, 'modules', 'show', '@lf/webhook');
  assert.equal(shown.code, 0, shown.out);
  // The line leaves the credential's name to the program.
  const line = useLine(shown.out).replace('<credential>', 'my_hook');
  const checked = checkedWith(dir, line);
  assert.equal(checked.code, 0, `${line}\n${checked.out}`);
  assert.match(checked.out, /0 error\(s\)/);
});

test('modules show of a role module prints no use line, since no program names it', async () => {
  const at = await withAnthropicModels(freshProject());
  try {
    const shown = await at.run('modules', 'show', 'models=@lf/anthropic');
    assert.equal(shown.code, 0, shown.out);
    assert.doesNotMatch(shown.out, /^use: /m, shown.out);
  } finally {
    await at.close();
  }
});
