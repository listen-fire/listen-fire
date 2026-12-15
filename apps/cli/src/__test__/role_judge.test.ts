// An installed module that fills the judge role, through the real binary: judge=@lf/model
// (role-modules/judge-model, built before the tests and never by them) added from a fake registry and
// named by lf.yaml's `core: { judge: "@lf/model" }`. A run's fuzzy write finds two candidates; the
// judge asks the models role, filled by the installed module models=@lf/anthropic, through listen-fire,
// which sends one request to a fake Messages API on loopback; the judge picks one. Each run goes through `run --event`, the one shot path, where the thread
// that awaits the judge is the one that answers the judge's model call. No request reaches a vendor.

import assert from 'node:assert/strict';
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { createServer, type IncomingHttpHeaders } from 'node:http';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { after, test } from 'node:test';
import { JUDGE_METHODS } from 'engine-contracts/slots';
import { SlotClient, commonSlotCases, judgeSlotCases, startModule } from 'movement-engine/public/module-wire';
import { stringify } from 'yaml';
import { z } from 'zod';

import { lfBinary } from './lf_bin';
import { roleModulesProject, type RoleModule, type RoleModuleProject } from './role_module';

const REPOSITORY = resolve(__dirname, '../../../..');
process.env.LF_SERVE_MODULE ??= join(REPOSITORY, 'apps/cli/node_modules/.bin/serve-module');
const MODULE_KIT = join(REPOSITORY, 'packages/module-kit');

/** Not a real key: what a leak would show, wherever it went. */
const KEY = 'sk-ant-test-key-not-real-e8';
/** What the fake model answers the judge: the second candidate, sure. */
const VERDICT = JSON.stringify({ match_index: 1, confidence: 0.9, reasoning: 'the same domain' });
/** claude-sonnet-5 is $2 in and $10 out per million tokens: 1000 in and 500 out. */
const ONE_JUDGE_CALL = 1000 * 2 + 500 * 10;

const Package = z.object({ lf: z.object({ name: z.string(), role: z.string(), component: z.string(), reaches: z.array(z.string()).default([]), capabilities: z.array(z.string()).default([]) }) });

const opened: Array<{ close(): Promise<void> | void }> = [];
after(async () => {
  await Promise.all(opened.map((o) => o.close()));
});

interface Received {
  headers: IncomingHttpHeaders;
  body: unknown;
}

/** A Messages API that streams `VERDICT` to every request, 1000 tokens in and 500 out, after `delayMs`. */
async function fakeMessagesApi(delayMs = 0): Promise<{ url: string; received: Received[] }> {
  const received: Received[] = [];
  const events: Array<[string, object]> = [
    ['message_start', { type: 'message_start', message: { id: 'msg_1', type: 'message', role: 'assistant', model: 'fake', content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 1000, output_tokens: 0 } } }],
    ['content_block_start', { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } }],
    ['content_block_delta', { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: VERDICT } }],
    ['content_block_stop', { type: 'content_block_stop', index: 0 }],
    ['message_delta', { type: 'message_delta', delta: { stop_reason: 'end_turn', stop_sequence: null }, usage: { output_tokens: 500 } }],
    ['message_stop', { type: 'message_stop' }],
  ];
  const server = createServer((request, response) => {
    let raw = '';
    request.on('data', (chunk: Buffer) => (raw += chunk.toString()));
    request.on('end', () => {
      received.push({ headers: request.headers, body: JSON.parse(raw) });
      setTimeout(() => {
        response.writeHead(200, { 'content-type': 'text/event-stream' });
        response.end(events.map(([name, data]) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`).join(''));
      }, delayMs);
    });
  });
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object', 'the fake listens on a port');
  opened.push({ close: () => void server.close() });
  return { url: `http://127.0.0.1:${address.port}`, received };
}

/** The role module built in role-modules/`folder`, added with its package's `lf` as its manifest. */
function roleModule(folder: string, settings?: Record<string, string>): RoleModule {
  const at = join(REPOSITORY, 'role-modules', folder);
  const { lf: declared } = Package.parse(JSON.parse(readFileSync(join(at, 'package.json'), 'utf8')));
  const wasm = join(at, declared.component);
  assert.ok(existsSync(wasm), `${wasm} is not built: run node role-modules/${folder}/build.mjs`);
  const manifest = { name: declared.name, protocol: 2, protocolMinor: 0, runs: 'component', reaches: declared.reaches, role: declared.role, capabilities: declared.capabilities };
  return { wasm, written: `${declared.role}=${declared.name}`, manifest, settings, listed: declared.reaches };
}

/** On a company event, writes the company "Acme" to the companies module, whose search finds two near names. */
const ADDING = `import { acme_crm, companies } from adapters
import { acme } from credentials

crm = connect acme_crm using acme
co = connect companies

function add(company: <crm-[:Company]->>) {
  written = write co-[:Companies]-> { Name: "Acme", Domain: "acme.example" }
  return written.Name
}

listen to crm-[:Company]-> fire add
`;

/** The kit's fixture judge that asks the models role (packages/module-kit/__test__/fixtures/models-echo,
 *  `node build.mjs asking`, built before the tests and never by them), judging as its setting `mode` says. */
function askingJudge(mode: string, settings: Record<string, string> = {}): RoleModule {
  const wasm = join(MODULE_KIT, '__test__/fixtures/models-echo/asker.wasm');
  assert.ok(existsSync(wasm), `${wasm} is not built: run node packages/module-kit/__test__/fixtures/models-echo/build.mjs asking`);
  const manifest = { name: '@acme/asker', protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], role: 'judge', capabilities: ['models'] };
  return { wasm, written: 'judge=@acme/asker', manifest, settings: { mode, ...settings } };
}

/** The example project with `judge` (judge=@lf/model unless given) and `models` (installed modules, in
 *  order), the companies module (apps/cli/src/__test__/judge_module/companies.ts) and the one program `add`. */
async function judgedProject(models: RoleModule[], judge: RoleModule = roleModule('judge-model')): Promise<RoleModuleProject> {
  const made = await roleModulesProject([...models, judge]);
  opened.push(made);
  const { dir } = made;
  rmSync(join(dir, 'movements'), { recursive: true });
  mkdirSync(join(dir, 'movements'));
  const companies = join(dir, 'externals/companies');
  mkdirSync(companies, { recursive: true });
  copyFileSync(resolve(__dirname, 'judge_module/companies.ts'), join(companies, 'companies.ts'));
  writeFileSync(
    join(companies, 'lf-external.yaml'),
    stringify({
      name: 'companies',
      kind: 'adapter',
      module: './companies.ts',
      env: { LF_TEST_MODULE_KIT: MODULE_KIT, LF_TEST_COMPANIES_STATE: join(dir, 'companies-state.json'), LF_TEST_COMPANIES_CALLS: join(dir, 'companies-calls.log') },
    }),
  );
  writeFileSync(join(dir, 'movements/add.mvt'), ADDING);
  return made;
}

/** What the companies module was asked to write: each call's method and record. */
function writes(dir: string): Array<[string, string]> {
  const file = join(dir, 'companies-calls.log');
  const Call = z.object({ method: z.string(), externalId: z.string() });
  return existsSync(file)
    ? readFileSync(file, 'utf8')
        .split('\n')
        .filter((line) => line !== '')
        .map((line) => Call.parse(JSON.parse(line)))
        .map((call) => [call.method, call.externalId])
    : [];
}

/** Every file under `dir` but the secrets file, read whole: where a leaked key would rest. */
function everythingKept(dir: string): string {
  const read = (at: string): string[] =>
    readdirSync(at).flatMap((name) => {
      const path = join(at, name);
      if (name === 'secrets.yaml' || name === 'node_modules' || name === '.cache') return [];
      return statSync(path).isDirectory() ? read(path) : [readFileSync(path).toString('latin1')];
    });
  return read(dir).join('\n');
}

/** The run of `add` through `run --event`: the fake saw one request, the judge's pick was the record
 *  written, the run was charged that call once, and the key is in nothing but its secrets entry. */
async function judgedOnce(at: RoleModuleProject, fake: { received: Received[] }): Promise<void> {
  const run = await at.run('run', '--event', 'events/company_created.json', '--json');
  assert.equal(run.code, 0, run.out);
  // The judge module's log lines share the output with the run's JSON, one line each.
  const answer = run.out.split('\n').find((line) => line.startsWith('{"ok"'));
  assert.ok(answer !== undefined, run.out);
  const runId = z.object({ runs: z.array(z.object({ runId: z.string() })).length(1) }).parse(JSON.parse(answer)).runs[0]?.runId;
  assert.ok(runId !== undefined, run.out);
  assert.equal(fake.received.length, 1, `one request for the judge's one call\n${run.out}`);
  const sent = JSON.stringify(fake.received[0]?.body);
  assert.ok(sent.includes('Acme Holdings') && sent.includes('Acme Industries'), sent);
  assert.equal(fake.received[0]?.headers['x-api-key'], KEY);
  assert.deepEqual(writes(at.dir), [['updateRecord', 'co-2']], run.out);
  const db = new DatabaseSync(join(at.dir, '.lf', 'state.db'));
  try {
    const spent = z.array(z.object({ spent: z.number() })).parse(db.prepare('select spent_microdollars as spent from run').all());
    console.log(`the run's cost: ${JSON.stringify(spent)}`);
    assert.deepEqual(spent, [{ spent: ONE_JUDGE_CALL }], "the run holds the judge's model call exactly once");
  } finally {
    db.close();
  }
  const shown = await at.run('runs', 'show', runId);
  assert.equal(shown.code, 0, shown.out);
  assert.doesNotMatch(shown.out, /judge unavailable/);
  assert.ok(!run.out.includes(KEY) && !shown.out.includes(KEY), 'the key is in no output');
  assert.ok(!everythingKept(at.dir).includes(KEY), 'the key is in no run record or log, only its secrets entry');
}

// The judge declares that it asks the models role, so a project whose programs ask no model asks one
// through it: with nothing in the models role, `check` and the start of `run` refuse.
test('an installed judge that asks the models role, with nothing in that role, is refused by check and before any run', async () => {
  const at = await judgedProject([]);
  const empty = /lf\.yaml: the judge module judge=@lf\/model asks a model, and nothing fills the models role: listen-fire add models=@lf\/anthropic, then listen-fire connect models=@lf\/anthropic, and write core: \{ models: "@lf\/anthropic" \} \(MODELS_ROLE_EMPTY\)/;
  const checked = await at.run('check');
  assert.equal(checked.code, 1, checked.out);
  assert.match(checked.out, empty);
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.notEqual(run.code, 0, run.out);
  assert.match(run.out, empty);
});

test('an installed judge asks the installed models module once through listen-fire; the run is charged that call once', async () => {
  const fake = await fakeMessagesApi();
  const at = await judgedProject([roleModule('models-anthropic', { api_key: KEY, base_url_override: fake.url })]);
  await judgedOnce(at, fake);
});

test('check loads the installed judge and asks nothing of the models role', async () => {
  const fake = await fakeMessagesApi();
  const at = await judgedProject([roleModule('models-anthropic', { api_key: KEY, base_url_override: fake.url })]);
  const checked = await at.run('check');
  assert.equal(checked.code, 0, checked.out);
  assert.equal(fake.received.length, 0, checked.out);
});

// The judge slot's conformance cases, the installed judge reached as a run reaches it
// (`listen-fire --contract-judge-slot`), its model calls answered by models=@lf/anthropic before the fake.
for (const conformance of [...commonSlotCases('judge', JUDGE_METHODS), ...judgeSlotCases]) {
  test(`judge=@lf/model through --contract-judge-slot: ${conformance.name}`, async () => {
    const fake = await fakeMessagesApi();
    const at = await judgedProject([roleModule('models-anthropic', { api_key: KEY, base_url_override: fake.url })]);
    const module = await startModule(lfBinary(), ['--contract-judge-slot', '--dir', at.dir], { env: at.env });
    try {
      await conformance.run(new SlotClient(module.address, {}));
    } finally {
      await module.close();
    }
  });
}


// The attack's probe (E11 finding 1) through `run --event`: a judge that asks the models role one call
// after another and reports no cost of its own. Under a cap that three calls exceed, listen-fire checks
// the run's budget before each asked call and charges each to the run: the calls stop at the cap, the
// run's cost is what they spent, and the run ends as any run over an lf.yaml cap ends: parked, to be
// resumed (models.test.ts, "maxRunCostUsd pauses a run at its cap").
test('a judge that asks in a loop is stopped at the run cost cap, and the run is charged what its calls spent', async () => {
  const fake = await fakeMessagesApi();
  const at = await judgedProject([roleModule('models-anthropic', { api_key: KEY, base_url_override: fake.url })], askingJudge('loop'));
  // Three calls of 7,000 microdollars exceed $0.02.
  writeFileSync(join(at.dir, 'lf.yaml'), `${readFileSync(join(at.dir, 'lf.yaml'), 'utf8')}\nmaxRunCostUsd: 0.02\n`);
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(fake.received.length, 3, `the fourth ask was refused before it was sent\n${run.out}`);
  assert.match(run.out, /^run \S+ add:add parked/m);
  const db = new DatabaseSync(join(at.dir, '.lf', 'state.db'));
  try {
    const runs = z.array(z.object({ status: z.string(), spent: z.number() })).parse(db.prepare('select status, spent_microdollars as spent from run').all());
    console.log(`the run: ${JSON.stringify(runs)}`);
    assert.deepEqual(runs, [{ status: 'parked', spent: 3 * ONE_JUDGE_CALL }]);
  } finally {
    db.close();
  }
  assert.deepEqual(writes(at.dir), [], 'the write the judgment was for was not made');
  assert.ok(!run.out.includes(KEY), 'the key is in no output');
});

/** The run's status and what it was charged, from the project's local store. */
function runsKept(dir: string): Array<{ status: string; spent: number }> {
  const db = new DatabaseSync(join(dir, '.lf', 'state.db'));
  try {
    return z.array(z.object({ status: z.string(), spent: z.number() })).parse(db.prepare('select status, spent_microdollars as spent from run').all());
  } finally {
    db.close();
  }
}

// The second attack's probe (E15 finding 1) through `run --event`: a judge that fires four asks, then
// answers an error whose code is `unanswered`, the code listen-fire gives its own timeout. The module's
// code says nothing of the host: the judgment waits for the four calls, the run is charged each, and no
// call is left to reach no run.
test('a judge that fires asks and then answers the code unanswered is waited for, and the run is charged every call', async () => {
  const fake = await fakeMessagesApi(1_500);
  const judge = askingJudge('fire-and-refuse', { wait: '100', code: 'unanswered' });
  const at = await judgedProject([roleModule('models-anthropic', { api_key: KEY, base_url_override: fake.url })], judge);
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(fake.received.length, 4, run.out);
  const runs = runsKept(at.dir);
  console.log(`the run: ${JSON.stringify(runs)}`);
  assert.deepEqual(runs, [{ status: 'completed', spent: 4 * ONE_JUDGE_CALL }], run.out);
  assert.doesNotMatch(run.out, /reached no run|on no run/, 'every call was charged to the run');
});

// E15 finding 4: a judge that repeats on its own answer the cost lines the door handed it. The door
// hands a judge none, so the run is charged the call once.
test('a judge that echoes everything the door handed it is charged its call once', async () => {
  const fake = await fakeMessagesApi();
  const at = await judgedProject([roleModule('models-anthropic', { api_key: KEY, base_url_override: fake.url })], askingJudge('echo-cost'));
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(fake.received.length, 1, run.out);
  const runs = runsKept(at.dir);
  console.log(`the run: ${JSON.stringify(runs)}`);
  assert.deepEqual(runs, [{ status: 'completed', spent: ONE_JUDGE_CALL }], run.out);
});
