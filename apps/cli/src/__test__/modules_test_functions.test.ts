// `listen-fire modules test` on a module that offers functions: the example
// module (test-modules/dictionary), which calls a vendor, passes every pass
// against its fake, and a pass that troubled nothing (no write was sent) says
// so instead of passing; a module that calls no vendor has its trouble passes
// reported as not applicable; a function no program calls fails by name; and an
// adapter with no fake is refused in the words it always was.

import assert from 'node:assert/strict';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf } from './interactive';

const MODULES = resolve(__dirname, '../../../../test-modules');
const DICTIONARY = join(MODULES, 'dictionary');

const work = mkdtempSync(join(tmpdir(), 'lf-modules-test-functions-'));
const env = { LF_CACHE_DIR: join(work, 'cache') };
after(() => rmSync(work, { recursive: true, force: true }));

async function tested(dir: string, folder: string): Promise<{ code: number; shown: string }> {
  const { code, out } = await lf(dir, ['modules', 'test', folder], { env }).done;
  const shown = out.replace(/^(@\S+) tested by listen-fire \S+\n/, '$1 tested\n').replace(/gave up after (\d+) tries?, [\d.]+ s/, 'gave up after $1 tries, <seconds> s');
  return { code, shown };
}

test('the example module passes against its fake, and the passes on writes say that no write was sent', { timeout: 5 * 60_000 }, async () => {
  const { code, shown } = await tested(MODULES, './dictionary');
  assert.equal(
    shown,
    [
      '@acme/dictionary tested',
      '',
      "the fake rests on           documentation only: nothing a program can check, so the review must check each field against the vendor's pages",
      'covered                     2 of 2 functions',
      'messages                    not checked: there is no description of the vendor to check them against',
      'clean run                   pass',
      'slow down                   pass (waited 1.0 s, as asked)',
      'server error on reads       pass',
      'server error on writes      not applicable: no write was sent',
      'lost answer on reads        pass',
      'lost answer on writes       not applicable: no write was sent',
      'fails every time on reads   pass (gave up after 4 tries, <seconds> s)',
      'fails every time on writes  not applicable: no write was sent',
      'not signed in               pass (1 try, error names the connection kit_test)',
      '',
      `no failures. Report written to ${DICTIONARY}/kit-report.json`,
      '',
    ].join('\n'),
  );
  assert.equal(code, 0);
});

/** A module served as a Node process that calls no vendor, with no fake and no credential; `functions` are its declared names. */
function wordsModule(functions: string[]): string {
  // As the kit names it in its report.
  const dir = realpathSync(mkdtempSync(join(work, 'words-')));
  symlinkSync(join(DICTIONARY, 'node_modules'), join(dir, 'node_modules'));
  writeFileSync(join(dir, 'package.json'), JSON.stringify({ name: '@acme/words', version: '0.1.0', main: 'words.ts', lf: { name: '@acme/words', kit: { calls: 'kit-calls' } } }));
  const declared = functions.map(
    (name) =>
      `{ priced: false, signature: { name: '${name}', description: 'The text in capitals.', params: [{ name: 'text', type: { kind: 'string' }, required: true, description: 'Any text.' }], dataDependency: 'none', additions: {}, effects: {}, output: { kind: 'value', type: { kind: 'string' }, description: 'The text in capitals.' } } }`,
  );
  writeFileSync(
    join(dir, 'words.ts'),
    `import { defineModule } from '@listen-fire/module-kit/define';

export default defineModule({
  kind: 'plugin',
  name: '@acme/words',
  credentials: [],
  plugins: [${declared.join(', ')}],
  create: () => ({ invokePlugin: async ({ config }) => ({ data: { value: String(config.text).toUpperCase() } }) }),
});
`,
  );
  mkdirSync(join(dir, 'kit-calls'));
  writeFileSync(
    join(dir, 'kit-calls/shout_hello.mvt'),
    'import { `@acme/words` as words } from plugins\n\nfunction shout_hello(run: <manual-[:Invocations]->>) {\n  if (words.shout("hello") != "HELLO") { fail("shout did not shout") }\n}\n\nlisten to manual-[:Invocations]-> fire shout_hello\n',
  );
  return dir;
}

const NOT_APPLICABLE = [
  'slow down', 'server error on reads', 'server error on writes', 'lost answer on reads', 'lost answer on writes', 'fails every time on reads', 'fails every time on writes', 'not signed in',
].map((label) => `${label.padEnd(28)}not applicable: the module calls no vendor`);

test('a module that calls no vendor needs no fake, and its trouble passes are not applicable, not passed', { timeout: 5 * 60_000 }, async () => {
  const dir = wordsModule(['shout']);
  const { code, shown } = await tested(work, dir);
  assert.equal(
    shown,
    [
      '@acme/words tested',
      '',
      'the fake rests on           nothing: the module calls no vendor, so it has no fake',
      'covered                     1 of 1 functions',
      'messages                    not checked: the module calls no vendor',
      'clean run                   pass',
      ...NOT_APPLICABLE,
      '',
      `no failures. Report written to ${dir}/kit-report.json`,
      '',
    ].join('\n'),
  );
  assert.equal(code, 0);
});

test('a function no program calls fails the test, by its name', { timeout: 5 * 60_000 }, async () => {
  const dir = wordsModule(['shout', 'whisper']);
  const { code, shown } = await tested(work, dir);
  assert.match(shown, /^covered {21}1 of 2 functions\n {2}FAIL {2}nothing called the function whisper: add a program that calls it to \S+\/kit-calls\n/m);
  assert.match(shown, /\n1 failure\. Report written to /);
  assert.equal(code, 1);
});

test('an adapter with no fake is told so at once, as before functions were testable', { timeout: 5 * 60_000 }, async () => {
  const dir = realpathSync(mkdtempSync(join(work, 'adapter-')));
  cpSync(join(MODULES, 'weather/dist'), join(dir, 'dist'), { recursive: true });
  const { lf: declared, ...rest } = JSON.parse(readFileSync(join(MODULES, 'weather/package.json'), 'utf8'));
  const { fake: _fake, ...kit } = declared.kit;
  writeFileSync(join(dir, 'package.json'), JSON.stringify({ ...rest, lf: { ...declared, kit } }));
  const { code, out } = await lf(work, ['modules', 'test', dir], { env }).done;
  assert.equal(out, "listen-fire: lf.kit.fake is required: the command line that starts the module's fake vendor server\n");
  assert.equal(code, 1);
});
