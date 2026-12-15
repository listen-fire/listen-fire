// Module state through the real `listen-fire`, end to end, against module-kit's
// keeper fixture (a component that keeps state, built once for this file): what
// it keeps across runs, what each kind of call is lent, how credentials keep
// their own, what a new state id does, and the limits a module meets.
//
// Not reachable within a test's time through a module, so covered where they are
// enforced (the store's tests, Task 5): a state's key and byte totals, one
// module's share of a tenant, and a tenant's total.
//
// Covered by unit tests, not here: a value that is not JSON (the module's `set`
// always writes JSON text, so the fixture cannot produce one; the store's tests
// refuse it), and the keeper's late write through a closed handle in
// `listen-fire run` (the process exits at the time limit; the write is proved
// against a process that lives on, below, and in crates/module-component/tests/state.rs).
//
// A credential with no state id is asserted on the run command's stderr, not in
// `runs show`: the run fails while the module's records are described, so no run is stored.
//
// A new sign-in's deletion of the replaced id's state is a unit test in
// crates/lf/src/credential_cmd.rs: the keeper declares no OAuth credential, and
// the Airtable test in credential_state_id.test.ts shows the id changes.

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
const JUDGE = { name: '@lf/judge', version: '0.0.0', lf: { component: 'judge.wasm', reaches: [], capabilities: ['state'] } };

const roots: string[] = [];
after(() => {
  for (const root of roots) rmSync(root, { recursive: true, force: true });
});

const wasms = new Map<string, string>();
/** The component a fixture's build makes; `which` names another its folder builds (keeper's `judge`). */
function built(fixture: string, which?: string): string {
  const name = which ?? fixture;
  let wasm = wasms.get(name);
  if (wasm === undefined) {
    wasm = execFileSync(process.execPath, [join(FIXTURES, fixture, 'build.mjs'), ...(which === undefined ? [] : [which])], { encoding: 'utf8' }).trim();
    wasms.set(name, wasm);
  }
  return wasm;
}

function install(modules: string, folder: string, fixture: string, manifest: Record<string, unknown>, which?: string): void {
  mkdirSync(join(modules, folder), { recursive: true });
  copyFileSync(built(fixture, which), join(modules, folder, `${which ?? fixture}.wasm`));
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

function makeProgram(options: { credential: string; fn: string; text: string }): string {
  const { credential: name, fn, text } = options;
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
  install(modules, 'judge', 'keeper', JUDGE, 'judge');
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
  error: string | null;
  returned: unknown;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

function runOf(project: Project, fn: string): { code: number; out: string; run: RunDoc } {
  const ran = inProject(project, 'run', fn, '--json');
  const line = ran.out.split('\n').find((text) => text.startsWith('{"ok"'));
  assert.ok(line !== undefined, `run printed no JSON document:\n${ran.out}`);
  const doc: unknown = JSON.parse(line);
  const first = isRecord(doc) && Array.isArray(doc.runs) ? doc.runs[0] : undefined;
  assert.ok(isRecord(first), ran.out);
  const returned = isRecord(first.returned) ? first.returned.value : undefined;
  return { ...ran, run: { error: typeof first.error === 'string' ? first.error : null, returned } };
}

/** What a look run returned: the notes' texts, the last of which is `reads=<n>`. */
function reads(project: Project, name: string): string {
  const { code, out, run } = runOf(project, `look_${name}`);
  assert.equal(code, 0, out);
  const texts = run.returned;
  assert.ok(Array.isArray(texts), out);
  return String(texts[texts.length - 1]);
}

function stateKeys(project: Project, name: string): string[] {
  const listed = inProject(project, 'modules', 'state', 'list', name, '--json');
  assert.equal(listed.code, 0, listed.out);
  const doc: unknown = JSON.parse(listed.out);
  assert.ok(isRecord(doc) && Array.isArray(doc.entries), listed.out);
  return doc.entries.map((entry: unknown) => (isRecord(entry) ? String(entry.key) : ''));
}

function stateValue(project: Project, name: string, key: string): unknown {
  const listed = inProject(project, 'modules', 'state', 'list', name, '--json');
  assert.equal(listed.code, 0, listed.out);
  const doc: unknown = JSON.parse(listed.out);
  assert.ok(isRecord(doc) && Array.isArray(doc.entries), listed.out);
  const entry = doc.entries.find((found: unknown) => isRecord(found) && found.key === key);
  assert.ok(isRecord(entry), `no "${key}" in ${listed.out}`);
  return entry.value;
}

/** The ids of every state the store holds, whether or not a credential reaches it. */
function stateIds(project: Project): string[] {
  const listed = inProject(project, 'modules', 'state', 'list', '--json');
  assert.equal(listed.code, 0, listed.out);
  const doc: unknown = JSON.parse(listed.out);
  assert.ok(isRecord(doc) && Array.isArray(doc.states), listed.out);
  return doc.states.map((state: unknown) => (isRecord(state) ? String(state.stateId) : ''));
}

function stateIdOf(project: Project, name: string): string {
  const text = readFileSync(join(project.dir, '.lf/secrets.yaml'), 'utf8');
  const entry = new RegExp(`^${name}:\\n((?:[ ]+.*\\n)*)`, 'm').exec(text);
  const id = entry === null ? null : /lf_state_id:\s*"?([0-9a-f-]{36})/.exec(entry[1]);
  assert.ok(id !== null, text);
  return id[1];
}

function withoutLine(project: Project, options: { name: string; field: string }): void {
  const { name, field } = options;
  const path = join(project.dir, '.lf/secrets.yaml');
  const text = readFileSync(path, 'utf8');
  const entry = new RegExp(`^${name}:\\n(?:[ ]+.*\\n)*`, 'm').exec(text);
  assert.ok(entry !== null, text);
  const stripped = entry[0].split('\n').filter((line) => !line.trimStart().startsWith(`${field}:`)).join('\n');
  writeFileSync(path, text.replace(entry[0], stripped), { mode: 0o600 });
}

test('state persists across two runs', async () => {
  const project = await setUp();
  assert.equal(reads(project, 'k1'), 'reads=1');
  assert.equal(reads(project, 'k1'), 'reads=2');
});

test('check reads state and cannot write it', async () => {
  const project = await setUp();
  const shown: unknown = JSON.parse(inProject(project, 'modules', 'show', 'keeper', '--json').out);
  assert.ok(isRecord(shown) && shown.keepsState === true);
  writeFileSync(join(project.dir, 'movements', 'seed_k1.mvt'), makeProgram({ credential: 'k1', fn: 'seed_k1', text: 'seen:hello' }));
  assert.equal(runOf(project, 'seed_k1').code, 0);
  const checked = inProject(project, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.ok(checked.out.includes('keeper listEntryPoints read=\\"hello\\" write='), checked.out);
  assert.ok(checked.out.includes('write=module state is read only in a \\"listEntryPoints\\" call'), checked.out);
  assert.ok(!stateKeys(project, 'k1').includes('checked'));
  assert.equal(stateValue(project, 'k1', 'seen'), 'hello');
});

test('an inbound request is lent no state', async () => {
  const project = await setUp();
  const serving = await served(project.dir, [], project.env);
  try {
    const answer = await fetch(`http://127.0.0.1:${serving.port}/hooks/keeper/k1`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{"hello":"door"}', signal: AbortSignal.timeout(10_000) });
    await answer.text();
    const line = await serving.waitFor(/keeper checkInbound read=/, 10_000);
    assert.ok(line.includes('keeper checkInbound read=module state is not lent to a \\"checkInbound\\" call'), line);
  } finally {
    await serving.stop();
  }
});

// A listen's filter is judged on each arrival before any run exists, so what it hands a
// function came from outside: the function is lent no state, even to read.
test('a function a listen\'s filter calls while an arrival is judged is lent no state', async () => {
  const project = await setUp();
  mkdirSync(join(project.dir, 'externals', 'judge'), { recursive: true });
  writeFileSync(join(project.dir, 'externals', 'judge', 'lf-external.yaml'), 'name: judge\nkind: plugin\ncomponent: "@lf/judge"\n');
  await ok(lf(project.dir, ['credential', 'add', '--module', 'judge', 'j1'], { answers: ['secret-token'], env: project.env }));
  writeFileSync(
    join(project.dir, 'movements', 'judged.mvt'),
    `import { \`@lf/keeper\` as keeper } from adapters
import { \`@lf/judge\` as judge } from plugins
import { k1 } from credentials

far = connect keeper using k1

function judged(n: <far-[:Notes]->>) {
  return n.Text
}

listen to far-[n:Notes WHERE judge.marks(n.Text)]-> fire judged
`,
  );
  const checked = inProject(project, 'check');
  assert.equal(checked.code, 0, checked.out);
  const serving = await served(project.dir, [], project.env);
  try {
    const line = await serving.waitFor(/judge marks write=/, 30_000);
    assert.ok(line.includes('judge marks write=module state is not lent while an arrival is judged'), line);
  } finally {
    await serving.stop();
  }
  assert.deepEqual(stateKeys(project, 'j1'), []);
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
  assert.deepEqual(stateKeys(project, 'k1'), ['reads']);

  // The static credential has no sign-in to repeat, so the only way it gets a new id is an entry without one; the same minting after an OAuth sign-in is credential_state_id.test.ts, whose Airtable module keeps no state.
  withoutLine(project, { name: 'k1', field: 'lf_state_id' });
  await ok(lf(project.dir, ['credential', 'update', 'k1', '--no-reauthorize'], { answers: [''], env: project.env }));
  const after = stateIdOf(project, 'k1');
  assert.notEqual(after, before);
  assert.equal(reads(project, 'k1'), 'reads=1');
  // An entry that had no id has nothing to delete: the state kept under the id it lost stays, reached by no credential. Deleting the replaced id's state is the sign-in's, in credential_cmd.rs's unit test.
  assert.ok(stateIds(project).includes(before));
  assert.deepEqual(stateKeys(project, before), ['reads']);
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

test('each limit accepts the value at the limit and refuses the one past it', async () => {
  const project = await setUp();
  const attempt = (fn: string, text: string) => {
    writeFileSync(join(project.dir, 'movements', `${fn}.mvt`), makeProgram({ credential: 'k1', fn, text }));
    return runOf(project, fn);
  };

  // The size is of the JSON text, so a string of 262142 characters is 262144 bytes, and 262145 characters are two bytes more than the limit allows.
  assert.equal(attempt('big_at_k1', 'big:262142').code, 0);
  const big = attempt('big_k1', 'big:262145');
  assert.notEqual(big.code, 0, big.out);
  assert.ok(big.run.error?.includes('the value of "big" is 262147 bytes; a module state value may be at most 262144 bytes'), big.out);

  assert.equal(attempt('key_at_k1', 'key:512').code, 0);
  const key = attempt('key_k1', 'key:513');
  assert.notEqual(key.code, 0, key.out);
  assert.ok(key.run.error?.includes('a module state key is 1 to 512 bytes; this one is 513'), key.out);

  // The thousandth write is the last a call may make.
  assert.equal(attempt('many_at_k1', 'many:1000').code, 0);
  const many = attempt('many_k1', 'many:1001');
  assert.notEqual(many.code, 0, many.out);
  assert.ok(many.run.error?.includes('this call made 1000 writes to module state, the most one call may'), many.out);

  const kept = stateKeys(project, 'k1');
  assert.ok(kept.includes('big') && kept.includes('k'.repeat(512)) && kept.includes('many/999'), kept.join(','));
  assert.ok(!kept.includes('k'.repeat(513)));
});

test('a call past its time limit fails as timed out', async () => {
  const project = await setUp({ callTimeoutSeconds: 1 });
  writeFileSync(join(project.dir, 'movements', 'late_k1.mvt'), makeProgram({ credential: 'k1', fn: 'late_k1', text: 'late:1500' }));
  const late = runOf(project, 'late_k1');
  assert.notEqual(late.code, 0, late.out);
  assert.match(late.run.error ?? late.out, /did not answer "createRecord" within 1s/);
});

// The write would be made 1.5 s into a call whose limit is 1 s, in a process that stays up: a polled
// listen fires the function inside `serve`, which has state lent with write. The module's copy is
// stopped at the limit (E17), so the write never starts.
test('a call past its time limit is stopped then: its late write never runs, and nothing is kept', async () => {
  const project = await setUp({ callTimeoutSeconds: 1 });
  writeFileSync(
    join(project.dir, 'movements', 'late_polled.mvt'),
    `import { \`@lf/keeper\` as keeper } from adapters
import { k1 } from credentials

far = connect keeper using k1

function late_polled(r: <far-[:Notes]->>) {
  write far-[:Notes]-> { Text: "late:1500" }
  return 1
}

listen to far-[:Notes]-> fire late_polled
`,
  );
  const serving = await served(project.dir, [], project.env);
  try {
    await serving.waitFor(/late_polled failed/, 30_000);
    // The write was due half a second after the run failed.
    await new Promise((waited) => setTimeout(waited, 2_500));
    assert.ok(!serving.lines.some((line) => line.includes('keeper late write=')), serving.lines.join('\n'));
    // The process that stopped the module's code still answers.
    const answer = await fetch(`http://127.0.0.1:${serving.port}/hooks/keeper/k1`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}', signal: AbortSignal.timeout(10_000) });
    await answer.text();
    const listed: unknown = JSON.parse(inProject(project, 'runs', '--json').out);
    const first = isRecord(listed) && Array.isArray(listed.runs) ? listed.runs[0] : undefined;
    assert.ok(isRecord(first) && first.status === 'failed');
    const shown = inProject(project, 'runs', 'show', String(first.runId), '--json');
    assert.match(shown.out, /did not answer \\"createRecord\\" within 1s/);
  } finally {
    await serving.stop();
  }
  assert.ok(!stateKeys(project, 'k1').includes('late'));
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
  const shownReacher = inProject(project, 'modules', 'show', 'reacher', '--json');
  assert.equal(shownReacher.code, 0, shownReacher.out);
  assert.equal(runOf(project, 'older').code, 0);
  assert.equal(reads(project, 'k1'), 'reads=1');
});
