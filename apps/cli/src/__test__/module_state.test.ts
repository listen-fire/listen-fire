// Module state through the real `listen-fire`, end to end, against module-kit's
// keeper fixture (a component that keeps state, built once for this file): what
// it keeps across runs, what each kind of call is lent, how credentials keep
// their own, what a new state id does, and the limits a module meets.
//
// Not reachable within a test's time through a module, so covered where they are
// enforced (the store's tests, Task 5): a state's key and byte totals, one
// module's share of a tenant, and a tenant's total.

import './no_module_process';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { appendFileSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfSync, lfCommand, served } from './example';
import { lf, ok } from './interactive';

const FIXTURES = resolve(__dirname, '../../../../packages/module-kit/__test__/fixtures');
const KEEPER = { name: '@lf/keeper', version: '0.0.0', lf: { component: 'keeper.wasm', reaches: [], capabilities: ['state'] } };
const REACHER = { name: '@lf/reacher', version: '0.0.0', lf: { component: 'reacher.wasm', reaches: ['reacher.example'] } };

const roots: string[] = [];
after(() => {
  for (const root of roots) rmSync(root, { recursive: true, force: true });
});

const wasms = new Map<string, string>();
function built(fixture: string): string {
  let wasm = wasms.get(fixture);
  if (wasm === undefined) {
    wasm = execFileSync(process.execPath, [join(FIXTURES, fixture, 'build.mjs')], { encoding: 'utf8' }).trim();
    wasms.set(fixture, wasm);
  }
  return wasm;
}

function install(modules: string, folder: string, fixture: string, manifest: Record<string, unknown>): void {
  mkdirSync(join(modules, folder), { recursive: true });
  copyFileSync(built(fixture), join(modules, folder, `${fixture}.wasm`));
  writeFileSync(join(modules, folder, 'package.json'), JSON.stringify(manifest));
}

/** The program that reads `Notes` through credential `name`, and one that creates a note holding `text`. */
function lookProgram(name: string): string {
  return `import { \`@lf/keeper\` as keeper } from adapters
import { ${name} } from credentials

far = connect keeper using ${name}

function look_${name}(run: <manual-[:Invocations]->>) {
  l1 = far-[r2:Notes]-> {
    return r2.Text
  }
  return l1
}

listen to manual-[:Invocations]-> fire look_${name}
`;
}

function makeProgram(name: string, fn: string, text: string): string {
  return `import { \`@lf/keeper\` as keeper } from adapters
import { ${name} } from credentials

far = connect keeper using ${name}

function ${fn}(run: <manual-[:Invocations]->>) {
  write far-[:Notes]-> { Text: "${text}" }
  return 1
}

listen to manual-[:Invocations]-> fire ${fn}
`;
}

interface Project {
  dir: string;
  env: Record<string, string>;
}

async function setUp(options: { callTimeoutSeconds?: number } = {}): Promise<Project> {
  const root = mkdtempSync(join(tmpdir(), 'lf-module-state-'));
  roots.push(root);
  const modules = join(root, 'modules');
  install(modules, 'keeper', 'keeper', KEEPER);
  install(modules, 'reacher', 'reacher', REACHER);
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
  mkdirSync(join(dir, 'externals', 'keeper'), { recursive: true });
  writeFileSync(join(dir, 'externals', 'keeper', 'lf-external.yaml'), 'name: keeper\ncomponent: "@lf/keeper"\n');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), '', { mode: 0o600 });
  if (options.callTimeoutSeconds !== undefined) appendFileSync(join(dir, 'lf.yaml'), `callTimeout: ${options.callTimeoutSeconds}\n`);
  const env = { LF_MODULES_DIR: modules };
  for (const name of ['k1', 'k2']) {
    await ok(lf(dir, ['credential', 'add', '--module', 'keeper', name], { answers: ['secret-token'], env }));
    writeFileSync(join(dir, 'movements', `look_${name}.mvt`), lookProgram(name));
  }
  return { dir, env };
}

function inProject({ dir, env }: Project, ...args: string[]): { code: number; out: string } {
  const run = spawnSync(...lfCommand(args), { cwd: dir, env: { ...process.env, ...env, NODE_NO_WARNINGS: '1' }, encoding: 'utf8' });
  return { code: run.status ?? -1, out: `${run.stdout}${run.stderr}` };
}

interface RunDoc {
  runId: string;
  status: string;
  error: string | null;
  returned: { value: unknown } | null;
}

function runOf(project: Project, fn: string): { code: number; out: string; run: RunDoc } {
  const ran = inProject(project, 'run', fn, '--json');
  const doc = JSON.parse(ran.out.split('\n').filter((line) => line.startsWith('{"ok"'))[0]) as { runs: RunDoc[] };
  return { ...ran, run: doc.runs[0] };
}

/** What a look run returned: the notes' texts, the last of which is `reads=<n>`. */
function reads(project: Project, name: string): string {
  const { code, out, run } = runOf(project, `look_${name}`);
  assert.equal(code, 0, out);
  const texts = run.returned?.value;
  assert.ok(Array.isArray(texts), out);
  return String(texts[texts.length - 1]);
}

function stateKeys(project: Project, name: string): string[] {
  const listed = inProject(project, 'modules', 'state', 'list', name, '--json');
  assert.equal(listed.code, 0, listed.out);
  return (JSON.parse(listed.out) as { entries: Array<{ key: string }> }).entries.map((entry) => entry.key);
}

function stateIdOf(project: Project, name: string): string {
  const text = readFileSync(join(project.dir, '.lf/secrets.yaml'), 'utf8');
  const entry = new RegExp(`^${name}:\\n((?:[ ]+.*\\n)*)`, 'm').exec(text);
  const id = entry === null ? null : /lf_state_id:\s*"?([0-9a-f-]{36})/.exec(entry[1]);
  assert.ok(id !== null, text);
  return id[1];
}

function withoutLine(project: Project, name: string, field: string): void {
  const path = join(project.dir, '.lf/secrets.yaml');
  const text = readFileSync(path, 'utf8');
  const entry = new RegExp(`^${name}:\\n(?:[ ]+.*\\n)*`, 'm').exec(text);
  assert.ok(entry !== null, text);
  const stripped = entry[0].split('\n').filter((line) => !line.trimStart().startsWith(`${field}:`)).join('\n');
  writeFileSync(path, text.replace(entry[0], stripped), { mode: 0o600 });
}

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));

test('state persists across two runs', async () => {
  const project = await setUp();
  assert.equal(reads(project, 'k1'), 'reads=1');
  assert.equal(reads(project, 'k1'), 'reads=2');
});

test('check reads state and cannot write it', async () => {
  const project = await setUp();
  const shown = JSON.parse(inProject(project, 'modules', 'show', 'keeper', '--json').out) as { keepsState: boolean };
  assert.equal(shown.keepsState, true);
  writeFileSync(join(project.dir, 'movements', 'seed_k1.mvt'), makeProgram('k1', 'seed_k1', 'seen:hello'));
  assert.equal(runOf(project, 'seed_k1').code, 0);
  const checked = inProject(project, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.ok(checked.out.includes('keeper listEntryPoints read=\\"hello\\" write='), checked.out);
  assert.ok(checked.out.includes('write=module state is read only in a \\"listEntryPoints\\" call'), checked.out);
  assert.ok(!stateKeys(project, 'k1').includes('checked'));
});

test('an inbound request is lent no state', async () => {
  const project = await setUp();
  const serving = await served(project.dir, [], project.env);
  try {
    const answer = await fetch(`http://127.0.0.1:${serving.port}/hooks/keeper/k1`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{"hello":"door"}' });
    await answer.text();
    const line = await serving.waitFor(/keeper checkInbound read=/, 10_000);
    assert.ok(line.includes('keeper checkInbound read=module state is not lent to a \\"checkInbound\\" call'), line);
  } finally {
    await serving.stop();
  }
});

test('two credentials do not see each other\'s state', async () => {
  const project = await setUp();
  assert.equal(reads(project, 'k1'), 'reads=1');
  assert.equal(reads(project, 'k1'), 'reads=2');
  assert.equal(reads(project, 'k2'), 'reads=1');
  assert.notEqual(stateIdOf(project, 'k1'), stateIdOf(project, 'k2'));
});

test('an entry that gets a new state id starts with no state', async () => {
  const project = await setUp();
  assert.equal(reads(project, 'k1'), 'reads=1');
  assert.equal(reads(project, 'k1'), 'reads=2');
  const before = stateIdOf(project, 'k1');

  // The static credential has no sign-in to repeat, so the only way it gets a new id is an entry without one; the same minting after an OAuth sign-in is credential_state_id.test.ts, whose Airtable module keeps no state.
  withoutLine(project, 'k1', 'lf_state_id');
  await ok(lf(project.dir, ['credential', 'update', 'k1', '--no-reauthorize'], { answers: [''], env: project.env }));
  const after = stateIdOf(project, 'k1');
  assert.notEqual(after, before);
  assert.equal(reads(project, 'k1'), 'reads=1');
});

function withoutStateId(project: Project): void {
  appendFileSync(join(project.dir, '.lf/secrets.yaml'), 'by_hand:\n  module: keeper\n  credential: token\n  token: secret-token\n');
  writeFileSync(join(project.dir, 'movements', 'look_by_hand.mvt'), lookProgram('by_hand'));
}

const NO_STATE_ID = 'credential "by_hand" has no state id, so it keeps no module state: listen-fire credential update by_hand gives it one (a credential from the environment sets LF_SECRET__BY_HAND__LF_STATE_ID)';

test('a credential with no state id is refused by name', async () => {
  const project = await setUp();
  withoutStateId(project);
  const ran = inProject(project, 'run', 'look_by_hand');
  assert.notEqual(ran.code, 0, ran.out);
  assert.ok(ran.out.includes(NO_STATE_ID), ran.out);
});

test('a credential with no state id is refused by name in the run that shows it', async () => {
  const project = await setUp();
  withoutStateId(project);
  inProject(project, 'run', 'look_by_hand');
  const listed = inProject(project, 'runs');
  const id = /^([0-9a-f-]{36}) /m.exec(listed.out)?.[1];
  assert.ok(id !== undefined, `the refused run left no run to show:\n${listed.out}`);
  assert.ok(inProject(project, 'runs', 'show', id).out.includes(NO_STATE_ID));
});

test('a value over its limit and a call over its writes limit fail with their own texts', async () => {
  const project = await setUp();
  writeFileSync(join(project.dir, 'movements', 'big_k1.mvt'), makeProgram('k1', 'big_k1', 'big:262145'));
  writeFileSync(join(project.dir, 'movements', 'many_k1.mvt'), makeProgram('k1', 'many_k1', 'many:1001'));
  const big = runOf(project, 'big_k1');
  assert.notEqual(big.code, 0, big.out);
  // The size is of the JSON text, so the 262145 characters the keeper keeps are two bytes more.
  assert.ok(big.run.error?.includes('the value of "big" is 262147 bytes; a module state value may be at most 262144 bytes'), big.out);
  const many = runOf(project, 'many_k1');
  assert.notEqual(many.code, 0, many.out);
  assert.ok(many.run.error?.includes('this call made 1000 writes to module state, the most one call may'), many.out);
});

async function lateRun(): Promise<{ project: Project; late: ReturnType<typeof runOf> }> {
  const project = await setUp({ callTimeoutSeconds: 1 });
  writeFileSync(join(project.dir, 'movements', 'late_k1.mvt'), makeProgram('k1', 'late_k1', 'late:1500'));
  return { project, late: runOf(project, 'late_k1') };
}

test('a call past its time limit fails as timed out and writes nothing afterwards', async () => {
  const { project, late } = await lateRun();
  assert.notEqual(late.code, 0, late.out);
  assert.match(late.run.error ?? late.out, /did not answer "createRecord" within 1s/);
  await sleep(2_000);
  assert.ok(!stateKeys(project, 'k1').includes('late'));
});

test('a write begun after the call\'s time limit says the call has ended', async () => {
  const { late } = await lateRun();
  await sleep(2_000);
  assert.ok(late.out.replace(/\\"/g, '"').includes('this call has ended'), late.out);
});

test('a module of an older world still loads and runs in the same project', async () => {
  const project = await setUp();
  mkdirSync(join(project.dir, 'externals', 'reacher'), { recursive: true });
  writeFileSync(join(project.dir, 'externals', 'reacher', 'lf-external.yaml'), 'name: reacher\ncomponent: "@lf/reacher"\n');
  appendFileSync(join(project.dir, '.lf/secrets.yaml'), 'my_reacher:\n  external: reacher\n');
  writeFileSync(
    join(project.dir, 'movements', 'older.mvt'),
    `import { \`@lf/reacher\` as reacher } from adapters
import { my_reacher } from credentials

far = connect reacher using my_reacher

function older(run: <manual-[:Invocations]->>) {
  return 1
}

listen to manual-[:Invocations]-> fire older
`,
  );
  const checked = inProject(project, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.equal(runOf(project, 'older').code, 0);
  assert.equal(reads(project, 'k1'), 'reads=1');
});
