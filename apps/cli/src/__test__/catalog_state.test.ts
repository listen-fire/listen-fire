// `listen-fire catalog` lends a module the state `check` lends: read only, each credential its own. The shelf fixture
// (shelf_module/) lists each name kept in its state as a collection, so its description reads state, as a module that
// lists what a person granted it does; describing also tries a write and logs what the host answered.

import './no_module_process';
import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { copyFileSync, cpSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfSync, lfCommand } from './example';
import { lf, ok } from './interactive';

const SHELF = resolve(__dirname, 'shelf_module');

const work = mkdtempSync(join(tmpdir(), 'lf-catalog-state-'));
// The fixture's vendor, which answers every request: a run that creates a shelf tells it.
const fake = spawn(process.execPath, [join(SHELF, 'fake.cjs')]);
const vendor = new Promise<string>((found, failed) => {
  fake.stdout.on('data', (chunk: Buffer) => {
    const listening = /listening (\S+)/.exec(chunk.toString());
    if (listening?.[1] !== undefined) found(listening[1]);
  });
  fake.on('error', failed);
});
after(() => {
  fake.kill();
  rmSync(work, { recursive: true, force: true });
});

let wasm: string | undefined;
function built(): string {
  wasm ??= execFileSync(process.execPath, [join(SHELF, 'build.mjs')], { encoding: 'utf8' }).trim();
  return wasm;
}

interface Project {
  dir: string;
  env: Record<string, string>;
}

function shelveProgram(options: { credential: string; name: string }): string {
  const { credential, name } = options;
  return `import { \`@lf/shelf\` as shelf } from adapters
import { ${credential} } from credentials

far = connect shelf using ${credential}

function shelve_${credential}(run: <manual-[:Invocations]->>) {
  write far-[:Shelves]-> { Name: "${name}" }
  return 1
}

listen to manual-[:Invocations]-> fire shelve_${credential}
`;
}

async function setUp(): Promise<Project> {
  const root = mkdtempSync(join(work, 'project-'));
  const modules = join(root, 'modules');
  mkdirSync(join(modules, 'shelf'), { recursive: true });
  copyFileSync(built(), join(modules, 'shelf', 'shelf.wasm'));
  writeFileSync(join(modules, 'shelf', 'package.json'), JSON.stringify({ name: '@lf/shelf', version: '0.0.0', lf: { component: 'shelf.wasm', reaches: [], capabilities: ['state'] } }));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
  mkdirSync(join(dir, 'externals', 'shelf'), { recursive: true });
  writeFileSync(join(dir, 'externals', 'shelf', 'lf-external.yaml'), 'name: shelf\ncomponent: "@lf/shelf"\n');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), '', { mode: 0o600 });
  const env = { LF_MODULES_DIR: modules };
  await ok(lf(dir, ['connect', 'shelf', '--yes', '--base-url', await vendor], { env }));
  for (const credential of ['s1', 's2']) {
    await ok(lf(dir, ['credential', 'add', '--module', 'shelf', credential], { answers: ['secret-token'], env }));
  }
  return { dir, env };
}

function inProject({ dir, env }: Project, ...args: string[]): { code: number; out: string; err: string } {
  const run = spawnSync(...lfCommand(args), { cwd: dir, env: { ...process.env, ...env, NODE_NO_WARNINGS: '1' }, encoding: 'utf8' });
  return { code: run.status ?? -1, out: run.stdout, err: run.stderr };
}

function shelve(project: Project, options: { credential: string; name: string }): void {
  writeFileSync(join(project.dir, 'movements', `shelve_${options.credential}.mvt`), shelveProgram(options));
  const ran = inProject(project, 'run', `shelve_${options.credential}`);
  assert.equal(ran.code, 0, `${ran.out}${ran.err}`);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

/** The collections the catalog's snapshot gives the shelf connection made with `credential`. */
function collectionsOf(snapshot: unknown, credential: string): string[] {
  const adapters = isRecord(snapshot) ? snapshot.adapters : undefined;
  const shelf = isRecord(adapters) ? adapters.shelf : undefined;
  const schemas = isRecord(shelf) ? shelf.schemas : undefined;
  const schema = isRecord(schemas) ? schemas[credential] : undefined;
  assert.ok(isRecord(schema) && isRecord(schema.collections), `no schema for ${credential}: ${JSON.stringify(shelf)}`);
  return Object.keys(schema.collections);
}

function catalogOf(project: Project): { snapshot: unknown; err: string } {
  const shown = inProject(project, 'catalog', '--json');
  assert.equal(shown.code, 0, shown.err);
  return { snapshot: JSON.parse(shown.out), err: shown.err };
}

function stateKeys(project: Project, credential: string): string[] {
  const listed = inProject(project, 'modules', 'state', 'list', credential, '--json');
  assert.equal(listed.code, 0, `${listed.out}${listed.err}`);
  const doc: unknown = JSON.parse(listed.out);
  assert.ok(isRecord(doc) && Array.isArray(doc.entries), listed.out);
  return doc.entries.map((entry: unknown) => (isRecord(entry) ? String(entry.key) : ''));
}

test('the catalog describes a module with the state a run wrote', async () => {
  const project = await setUp();
  shelve(project, { credential: 's1', name: 'Books' });
  const { snapshot } = catalogOf(project);
  assert.deepEqual(collectionsOf(snapshot, 's1'), ['Shelves', 'Books']);
  // One connection, by its address, is described the same way.
  const one = inProject(project, 'catalog', '`@lf/shelf`:s1');
  assert.equal(one.code, 0, `${one.out}${one.err}`);
  assert.match(one.out, /^ {2}-\[:Books\]-> Book$/m);
});

test('a module that writes state while the catalog describes it is refused by name, and nothing is kept', async () => {
  const project = await setUp();
  shelve(project, { credential: 's1', name: 'Books' });
  const { err } = catalogOf(project);
  assert.ok(err.includes('shelf listEntryPoints write=module state is read only in a \\"listEntryPoints\\" call'), err);
  assert.ok(!err.includes('shelf listEntryPoints write=ok'), err);
  assert.deepEqual(stateKeys(project, 's1'), ['shelves']);
  assert.deepEqual(stateKeys(project, 's2'), []);
});

test('two credentials of one module each see their own state in the catalog', async () => {
  const project = await setUp();
  shelve(project, { credential: 's1', name: 'Books' });
  shelve(project, { credential: 's2', name: 'Maps' });
  const { snapshot } = catalogOf(project);
  assert.deepEqual(collectionsOf(snapshot, 's1'), ['Shelves', 'Books']);
  assert.deepEqual(collectionsOf(snapshot, 's2'), ['Shelves', 'Maps']);
});

test('modules test passes on a module whose description reads the state lf.kit.state seeded', { timeout: 5 * 60_000 }, async () => {
  const dir = join(work, 'shelf-kit');
  mkdirSync(dir);
  for (const file of ['package.json', 'fake.cjs']) copyFileSync(join(SHELF, file), join(dir, file));
  cpSync(join(SHELF, 'kit-writes'), join(dir, 'kit-writes'), { recursive: true });
  copyFileSync(built(), join(dir, 'shelf.wasm'));
  const scratch = join(work, 'kit-tmp');
  mkdirSync(scratch);
  const { code, out } = await lf(work, ['modules', 'test', dir], { env: { LF_CACHE_DIR: join(work, 'cache'), TMPDIR: scratch } }).done;
  assert.equal(code, 0, out);
  assert.match(out, /clean run {19}pass\n/);
  // Two collections: `Shelves` and the shelf lf.kit.state seeded, which the catalog lists only when it lends the state.
  const report: { coverage: { collections: unknown } } = JSON.parse(readFileSync(join(dir, 'kit-report.json'), 'utf8'));
  assert.deepEqual(report.coverage.collections, { done: 2, of: 2 });
  assert.deepEqual(readdirSync(scratch), []);
});
