// A module that offers functions, run as the WebAssembly component it builds
// (test-modules/dictionary, dist/dictionary.wasm), through the built
// listen-fire: published to a registry in memory, added to a project, checked
// and run, each call read back with `listen-fire runs show`. What a program
// sees of it is the same as when the same module is served as a Node process.

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { after, test } from 'node:test';

import { startFakeRegistry } from './fake_registry';
import { lf } from './interactive';
import { ok } from './step_helpers';

const MODULES = resolve(__dirname, '../../../../test-modules');
const DICTIONARY = join(MODULES, 'dictionary');
const WASM = join(DICTIONARY, 'dist/dictionary.wasm');
const TOKEN = 'dictionary-publish-token-7d1e3a9c50';
// Any Node process started for the component project fails by name.
const NO_NODE = { LF_SERVE_MODULE: join(__dirname, 'serve_module_refused.sh') };

const work = mkdtempSync(join(tmpdir(), 'lf-dictionary-component-'));
const env = { LF_CACHE_DIR: join(work, 'cache') };
const stops: (() => Promise<void> | void)[] = [];
after(async () => {
  for (const stop of stops) await stop();
  rmSync(work, { recursive: true, force: true });
});

const PROGRAMS: Record<string, string> = {
  words: `import { \`@acme/dictionary\` as dictionary } from plugins

function words(run: <manual-[:Invocations]->>) {
  return { meaning: dictionary.define("ember"), count: dictionary.count("a small piece of burning wood") }
}

listen to manual-[:Invocations]-> fire words
`,
  unknown: `import { \`@acme/dictionary\` as dictionary } from plugins

function unknown(run: <manual-[:Invocations]->>) {
  return dictionary.define("zzyzx")
}

listen to manual-[:Invocations]-> fire unknown
`,
};

async function fakeDictionary(): Promise<string> {
  const child = spawn('node', ['fake.mjs'], { cwd: DICTIONARY, stdio: ['ignore', 'pipe', 'inherit'] });
  stops.push(() => void child.kill('SIGTERM'));
  for await (const line of createInterface({ input: child.stdout })) {
    const address = /^listening (\S+)$/.exec(line)?.[1];
    if (address !== undefined) return address;
  }
  throw new Error('fake.mjs ended before it printed its address');
}

function step(dir: string, args: string[], options: { answers?: string[]; env?: Record<string, string> } = {}): Promise<string> {
  return ok(args.join(' '), lf(dir, args, { ...options, env: { ...env, ...options.env } }));
}

interface Shown {
  run?: { status?: string; returned?: { value?: unknown }; error?: unknown; trace?: Array<{ kind?: string; plugin?: string }> };
}

async function shown(dir: string, movement: string): Promise<{ record: Shown; out: string }> {
  const runs = await step(dir, ['runs'], { env: NO_NODE });
  const id = runs.trim().split('\n').find((line) => line.includes(`${movement}:${movement}`))?.split(' ')[0];
  assert.ok(id !== undefined, `no run of ${movement}:\n${runs}`);
  const out = await step(dir, ['runs', 'show', id, '--json'], { env: NO_NODE });
  return { record: JSON.parse(out) as Shown, out };
}

/** What a program sees of the module: its plugins in `modules show` and in the catalog. */
async function seen(dir: string, extra: Record<string, string> = {}): Promise<{ show: { kind?: unknown; plugins?: unknown; credentials?: unknown }; plugins?: Record<string, unknown> }> {
  const show = JSON.parse(await step(dir, ['modules', 'show', 'dictionary', '--json'], { env: extra })) as Record<string, unknown>;
  const catalog = JSON.parse(await step(dir, ['catalog', '--json'], { env: extra })) as { plugins?: Record<string, unknown> };
  return { show: { kind: show.kind, plugins: show.plugins, credentials: show.credentials }, plugins: catalog.plugins };
}

test('a module that offers functions, as its WebAssembly component: checked, its functions called, and its failure seen by the program', { timeout: 5 * 60_000 }, async () => {
  assert.ok(existsSync(WASM), `${WASM} is not built: build it: (cd test-modules/dictionary && node_modules/.bin/lf-build-component)`);
  const registry = await startFakeRegistry({ pushPassword: TOKEN });
  stops.push(() => registry.close());
  const address = `${registry.address}/acme/dictionary`;
  const port = registry.address.split(':')[1] ?? '';
  await step(MODULES, ['modules', 'publish', './dictionary', '--to', address], { env: { [`LF_REGISTRY_TOKEN_127_0_0_1___${port}`]: TOKEN } });

  await step(work, ['init', 'words']);
  const dir = join(work, 'words');
  await step(dir, ['add', `${address}@0.1.0`, '--yes']);
  const fake = await fakeDictionary();
  await step(dir, ['connect', '@acme/dictionary', '--yes', '--base-url', fake], { env: NO_NODE });
  const added = await step(dir, ['credential', 'add', '--module', 'dictionary', 'my_dictionary'], { answers: ['test-token'], env: NO_NODE });
  // A module that offers functions is imported and called, never connected.
  assert.match(added, /import \{ `@acme\/dictionary` as dictionary \} from plugins/);
  assert.doesNotMatch(added, /connect/);

  mkdirSync(join(dir, 'movements'), { recursive: true });
  for (const [name, text] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), text);
  assert.equal(await step(dir, ['check'], { env: NO_NODE }), '3 file(s), 0 error(s)\n');

  await step(dir, ['run', 'words'], { env: NO_NODE });
  const words = await shown(dir, 'words');
  assert.equal(words.record.run?.status, 'completed', words.out);
  assert.deepEqual(words.record.run?.returned?.value, { meaning: 'A small piece of burning wood or coal.', count: 6 }, words.out);
  assert.deepEqual(
    words.record.run?.trace?.filter((entry) => entry.kind === 'plugin').map((entry) => entry.plugin),
    ['@acme/dictionary/define', '@acme/dictionary/count'],
    words.out,
  );

  const failed = lf(dir, ['run', 'unknown'], { env: { ...env, ...NO_NODE } });
  assert.equal((await failed.done).code, 1);
  const unknown = await shown(dir, 'unknown');
  assert.equal(unknown.record.run?.status, 'failed', unknown.out);
  assert.match(JSON.stringify(unknown.record.run?.error), /The dictionary has no word \\"zzyzx\\"\./, unknown.out);

  // The same module served as a Node process, in a project of its own: a program sees the same functions.
  await step(work, ['init', 'served']);
  const served = join(work, 'served');
  mkdirSync(join(served, 'externals/dictionary'), { recursive: true });
  writeFileSync(join(served, 'externals/dictionary/lf-external.yaml'), `name: dictionary\nkind: plugin\nmodule: ${JSON.stringify(join(DICTIONARY, 'dictionary.ts'))}\n`);
  await step(served, ['credential', 'add', '--module', 'dictionary', 'my_dictionary'], { answers: ['test-token'] });
  writeFileSync(join(served, 'movements/words.mvt'), PROGRAMS.words ?? '');
  const asComponent = await seen(dir, NO_NODE);
  assert.deepEqual(Object.keys(asComponent.plugins ?? {}), ['@acme/dictionary/define', '@acme/dictionary/count'], JSON.stringify(asComponent));
  assert.equal(asComponent.show.kind, 'plugin', JSON.stringify(asComponent));
  assert.deepEqual(asComponent, await seen(served));
});
