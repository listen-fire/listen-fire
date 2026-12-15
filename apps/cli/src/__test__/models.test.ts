// A model call through the real `listen-fire` binary: models=@lf/anthropic fills the models role,
// connected with a key and the address of a fake Anthropic Messages API, and the model's answer
// lands in the external's write.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { appendFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, type IncomingHttpHeaders } from 'node:http';
import type { AddressInfo } from 'node:net';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { FAKE_TEXT as GEMINI_TEXT, fakeGemini } from '../../../../modules/models/__test__/fake_vendors';
import { companies, lfCommand, project } from './example';
import { ACME_LLM_ANSWER, withModelsModule } from './models_module/project';
import { withAnthropicModels } from './role_module';

const ANSWER = 'Vireo Robotics, welcomed by a model';

// A refused run leaves no run in the project's state file.
async function assertNoRunRecorded(dir: string): Promise<void> {
  const listed = await lfAsync(dir, 'runs', '--json');
  assert.equal(listed.code, 0, listed.out);
  assert.deepEqual(JSON.parse(listed.out).runs, [], 'no run was recorded');
}

interface Received {
  headers: IncomingHttpHeaders;
  body: { model: string; messages: Array<{ content: unknown }> };
}

// An extraction's reply as the model writes it: the one record's `Line`, with
// the content item and the words of it the value rests on.
export function extractionReply(line: string): string {
  return JSON.stringify({ record: { Line: { value: line, evidence: { item: 0, quote: 'Vireo Robotics' } } } });
}

// Answers every request as a stream, the way the shared client asks for it,
// with `text`, spending 10 input tokens and `outputTokens` output tokens.
async function fakeAnthropic(outputTokens = 8, text = extractionReply(ANSWER)): Promise<{ url: string; received: Received[]; close: () => void }> {
  const received: Received[] = [];
  const server = createServer((req, res) => {
    let raw = '';
    req.on('data', (chunk: Buffer) => (raw += chunk.toString()));
    req.on('end', () => {
      received.push({ headers: req.headers, body: JSON.parse(raw) });
      const events: Array<[string, object]> = [
        ['message_start', { type: 'message_start', message: { id: 'msg_1', type: 'message', role: 'assistant', model: 'fake', content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 10, output_tokens: 0 } } }],
        ['content_block_start', { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } }],
        ['content_block_delta', { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text } }],
        ['content_block_stop', { type: 'content_block_stop', index: 0 }],
        ['message_delta', { type: 'message_delta', delta: { stop_reason: 'end_turn', stop_sequence: null }, usage: { output_tokens: outputTokens } }],
        ['message_stop', { type: 'message_stop' }],
      ];
      res.writeHead(200, { 'content-type': 'text/event-stream' });
      res.end(events.map(([name, data]) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`).join(''));
    });
  });
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
  const { port } = server.address() as AddressInfo;
  return { url: `http://127.0.0.1:${port}`, received, close: () => server.close() };
}

// Asynchronous rather than `lf()`'s spawnSync: the fake answers from this
// process's event loop.
function lfAsync(dir: string, ...args: string[]): Promise<{ code: number; out: string }> {
  return lfAsyncIn({ dir, env: {} }, ...args);
}

function lfAsyncIn(at: { dir: string; env: Record<string, string> }, ...args: string[]): Promise<{ code: number; out: string }> {
  return new Promise((done) => {
    const child = spawn(...lfCommand(args), { cwd: at.dir, env: { ...process.env, NODE_NO_WARNINGS: '1', ...at.env } });
    let out = '';
    child.stdout.on('data', (chunk: Buffer) => (out += chunk.toString()));
    child.stderr.on('data', (chunk: Buffer) => (out += chunk.toString()));
    child.on('close', (code) => done({ code: code ?? -1, out }));
  });
}

// What the model is asked for: a described field on a declared node, read with
// extractOne. The model sees the content handed in and these words.
const NODES = [
  'node Welcome: "a welcome for a company" {',
  '  Line: <text> "one friendly line welcoming the company, by name"',
  '}',
  '',
  'node Shorter: "a shorter line" {',
  '  Line: <text> "the same line, shortened"',
  '}',
  '',
];

test('listen-fire run: an extraction calls Anthropic on the secrets key and its answer is written', async () => {
  const fake = await fakeAnthropic();
  const at = await withAnthropicModels(project(), { baseUrl: fake.url });
  try {
    const { dir } = at;
    writeFileSync(
      join(dir, 'movements/named.mvt'),
      [
        'import { acme_crm } from adapters',
        'import { acme } from credentials',
        '',
        'crm = connect acme_crm using acme',
        '',
        ...NODES,
        'function name_it(company: <crm-[:Company]->>) {',
        '  write crm-[:Company]-> { Name: extractOne([company.Name], Welcome)?.Line ?? "unnamed" }',
        '}',
        '',
        'listen to crm-[:Company]-> fire name_it',
        '',
      ].join('\n'),
    );

    const run = await lfAsyncIn(at, 'run', '--event', 'events/company_created.json');
    assert.equal(run.code, 0, run.out);

    assert.equal(fake.received.length, 1, run.out);
    const [request] = fake.received;
    assert.equal(request?.headers['x-api-key'], 'test-key');
    assert.match(JSON.stringify(request?.body.messages), /Vireo Robotics/);
    assert.match(JSON.stringify(request?.body.messages), /one friendly line welcoming the company/);
    assert.ok(companies(dir).includes(ANSWER), `${companies(dir).join(', ')}\n${run.out}`);
  } finally {
    fake.close();
    await at.close();
  }
});

// The models module is added and named, and its key was never given: `check` and the start of
// `run` refuse, naming the role, the module, the setting and the one command that gives it.
const NOT_CONNECTED = /the models role's module models=@lf\/anthropic has no value for its setting api_key \(Anthropic API key\): run listen-fire connect models=@lf\/anthropic \(or set LF_SECRET__<ENTRY>__API_KEY on an entry whose module is models=@lf\/anthropic\) \(ROLE_MODULE_NOT_READY\)/;

test('listen-fire check and run: a program that asks a model of a models module added and not connected is refused before any run, naming the command', async () => {
  const at = await withAnthropicModels(project(), { connect: false });
  try {
    const { dir } = at;
    writeFileSync(join(dir, 'movements/named.mvt'), TWO_CALLS);
    const checked = await at.run('check');
    assert.equal(checked.code, 1, checked.out);
    assert.match(checked.out, NOT_CONNECTED);

    const run = await lfAsyncIn(at, 'run', '--event', 'events/company_created.json');
    assert.notEqual(run.code, 0, run.out);
    assert.match(run.out, NOT_CONNECTED);
    await assertNoRunRecorded(at.dir);
  } finally {
    await at.close();
  }
});

test('listen-fire check and run: a key given by the environment is not refused, though the module was never connected', async () => {
  const at = await withAnthropicModels(project(), { connect: false });
  try {
    writeFileSync(join(at.dir, 'movements/named.mvt'), TWO_CALLS);
    const env = { ...at.env, LF_SECRET__MODELS_ANTHROPIC__MODULE: 'models=@lf/anthropic', LF_SECRET__MODELS_ANTHROPIC__API_KEY: 'key-from-the-environment' };
    const checked = await lfAsyncIn({ dir: at.dir, env }, 'check');
    assert.equal(checked.code, 0, checked.out);
    assert.doesNotMatch(checked.out, /ROLE_MODULE_NOT_READY/);
  } finally {
    await at.close();
  }
});

test('listen-fire check: a key of white space alone (a tab, a newline, a no-break space) is no key, and is refused as one never given', async () => {
  const at = await withAnthropicModels(project(), { connect: false });
  try {
    writeFileSync(join(at.dir, 'movements/named.mvt'), TWO_CALLS);
    const env = { ...at.env, LF_SECRET__MODELS_ANTHROPIC__MODULE: 'models=@lf/anthropic', LF_SECRET__MODELS_ANTHROPIC__API_KEY: '\t\n ' };
    const checked = await lfAsyncIn({ dir: at.dir, env }, 'check');
    assert.equal(checked.code, 1, checked.out);
    assert.match(checked.out, NOT_CONNECTED);
  } finally {
    await at.close();
  }
});

test('listen-fire check and run: a program that asks no model is not refused for a models module added and not connected', async () => {
  const at = await withAnthropicModels(project(), { connect: false });
  try {
    const checked = await at.run('check');
    assert.equal(checked.code, 0, checked.out);
    const run = await lfAsyncIn(at, 'run', '--event', 'events/company_created.json');
    assert.equal(run.code, 0, run.out);
    assert.doesNotMatch(run.out, /ROLE_MODULE_NOT_READY/);
  } finally {
    await at.close();
  }
});

// Nothing fills the models role (the release bundles no models module): a program that asks a model
// is refused by `check` and before any run, at the call that asks, naming the commands that fill it.
const EMPTY = /named\.mvt:15:10: this program asks a model \(extractOne\), and nothing fills the models role: listen-fire add models=@lf\/anthropic, then listen-fire connect models=@lf\/anthropic, and write core: \{ models: "@lf\/anthropic" \} \(MODELS_ROLE_EMPTY\)/;

test('listen-fire check and run: a program that asks a model with nothing in the models role is refused before any run, naming what fills it', async () => {
  const dir = project();
  writeFileSync(join(dir, 'movements/named.mvt'), TWO_CALLS);
  const checked = await lfAsync(dir, 'check');
  assert.equal(checked.code, 1, checked.out);
  assert.match(checked.out, EMPTY);
  const run = await lfAsync(dir, 'run', '--event', 'events/company_created.json');
  assert.notEqual(run.code, 0, run.out);
  assert.match(run.out, EMPTY);
  await assertNoRunRecorded(dir);
});

test('listen-fire check and run: a program that asks no model, with nothing in the models role, checks and runs clean', async () => {
  const dir = project();
  const checked = await lfAsync(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const run = await lfAsync(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.doesNotMatch(run.out, /MODELS_ROLE_EMPTY/);
});

// A vendor that refuses the key and quotes it back, whole and masked, as a careless one might.
async function refusingAnthropic(key: string): Promise<{ url: string; close: () => void }> {
  const server = createServer((req, res) => {
    req.resume();
    req.on('end', () => {
      const message = `invalid x-api-key ${key} (${key.slice(0, 8)}...${key.slice(-6)})`;
      res.writeHead(401, { 'content-type': 'application/json' });
      res.end(JSON.stringify({ type: 'error', error: { type: 'authentication_error', message } }));
    });
  });
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
  const { port } = server.address() as AddressInfo;
  return { url: `http://127.0.0.1:${port}`, close: () => server.close() };
}

test('listen-fire run: a vendor 401 that quotes the key fails the run, and no six characters of the key reach the output or the run record', async () => {
  const key = 'sk-ant-test-not-real-0123456789abcdef';
  const fake = await refusingAnthropic(key);
  const at = await withAnthropicModels(project(), { baseUrl: fake.url, apiKey: key });
  try {
    writeFileSync(join(at.dir, 'movements/named.mvt'), TWO_CALLS);
    const run = await lfAsyncIn(at, 'run', '--event', 'events/company_created.json');
    const runId = /^run (\S+) named:name_it failed/m.exec(run.out)?.[1];
    assert.ok(runId !== undefined, run.out);
    const shown = await at.run('runs', 'show', runId);
    console.log(`the run as shown:\n${shown.out}`);
    const seen = `${run.out}\n${shown.out}`;
    for (let at = 0; at + 6 <= key.length; at += 1) {
      assert.ok(!seen.includes(key.slice(at, at + 6)), `"${key.slice(at, at + 6)}" of the key was shown:\n${seen}`);
    }
  } finally {
    fake.close();
    await at.close();
  }
});

// A call whose prompt alone, at the model's published input price, costs
// more than the run has left is not made: the run pauses before it, as at its cap.
test('listen-fire run: a call the run cannot afford is refused before it is made, and the run pauses', async () => {
  const fake = await fakeAnthropic();
  const at = await withAnthropicModels(project(), { baseUrl: fake.url });
  try {
    const { dir } = at;
    appendFileSync(join(dir, 'lf.yaml'), '\nmaxRunCostUsd: 0.000001\n');
    writeFileSync(join(dir, 'movements/named.mvt'), TWO_CALLS);
    const run = await lfAsyncIn(at, 'run', '--event', 'events/company_created.json');
    assert.match(run.out, /^run \S+ named:name_it parked/m);
    assert.equal(fake.received.length, 0, run.out);
  } finally {
    fake.close();
    await at.close();
  }
});

// As on the
// platform, a run that meets its cap pauses before the priced call that would
// go over it, and an explicit resume carries on with its usage reset.
test('listen-fire run: lf.yaml maxRunCostUsd pauses a run at its cap; listen-fire resume carries on', async () => {
  // 100,000 output tokens is $1 at sonnet's price: the first answer spends past a cent's cap.
  const fake = await fakeAnthropic(100_000);
  const at = await withAnthropicModels(project(), { baseUrl: fake.url });
  try {
    const { dir } = at;
    appendFileSync(join(dir, 'lf.yaml'), '\nmaxRunCostUsd: 0.01\n');
    writeFileSync(
      join(dir, 'movements/named.mvt'),
      [
        'import { acme_crm } from adapters',
        'import { acme } from credentials',
        '',
        'crm = connect acme_crm using acme',
        '',
        ...NODES,
        'function name_it(company: <crm-[:Company]->>) {',
        '  line = extractOne([company.Name], Welcome)?.Line ?? "unnamed"',
        '  write crm-[:Company]-> { Name: extractOne([line], Shorter)?.Line ?? line }',
        '}',
        '',
        'listen to crm-[:Company]-> fire name_it',
        '',
      ].join('\n'),
    );
    const run = await lfAsyncIn(at, 'run', '--event', 'events/company_created.json');
    const paused = /^run (\S+) named:name_it parked/m.exec(run.out)?.[1];
    assert.ok(paused !== undefined, run.out);
    assert.equal(fake.received.length, 1, `the first call is made, the second waits:\n${run.out}`);
    assert.ok(!companies(dir).includes(ANSWER), companies(dir).join(', '));

    const resumed = await lfAsyncIn(at, 'resume', paused);
    assert.match(resumed.out, new RegExp(`^run ${paused} named:name_it completed`, 'm'));
    assert.equal(fake.received.length, 2, resumed.out);
    assert.match(JSON.stringify(fake.received[1]?.body.messages), /the same line, shortened/);
    assert.ok(companies(dir).includes(ANSWER), `${companies(dir).join(', ')}\n${resumed.out}`);
  } finally {
    fake.close();
    await at.close();
  }
});

const TWO_CALLS = [
  'import { acme_crm } from adapters',
  'import { acme } from credentials',
  '',
  'crm = connect acme_crm using acme',
  '',
  ...NODES,
  'function name_it(company: <crm-[:Company]->>) {',
  '  line = extractOne([company.Name], Welcome)?.Line ?? "unnamed"',
  '  write crm-[:Company]-> { Name: extractOne([line], Shorter)?.Line ?? line }',
  '}',
  '',
  'listen to crm-[:Company]-> fire name_it',
  '',
].join('\n');

// A third-party models module: what it answers it spent is the run's spend,
// so maxRunCostUsd counts its calls as it counts the built-in's.
test('listen-fire run: a models module fills the models slot; its cost is the run\'s spend and the cap counts it', async () => {
  const dir = project();
  withModelsModule(dir);
  writeFileSync(join(dir, 'movements/named.mvt'), TWO_CALLS);
  const run = await lfAsync(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.ok(companies(dir).includes(ACME_LLM_ANSWER), `${companies(dir).join(', ')}\n${run.out}`);
  const db = new DatabaseSync(join(dir, '.lf', 'state.db'));
  try {
    const rows = db.prepare('select spent_microdollars as spent from run').all() as Array<{ spent: number }>;
    // The example's own movement runs too, and calls no model.
    assert.deepEqual(rows.map((r) => r.spent).sort((a, b) => a - b), [0, 5000]);
  } finally {
    db.close();
  }

  const capped = project();
  withModelsModule(capped);
  appendFileSync(join(capped, 'lf.yaml'), '\nmaxRunCostUsd: 0.001\n');
  writeFileSync(join(capped, 'movements/named.mvt'), TWO_CALLS);
  const parked = await lfAsync(capped, 'run', '--event', 'events/company_created.json');
  assert.match(parked.out, /^run \S+ named:name_it parked/m, 'the first call spent past the cap, so the second waits');
  assert.ok(!companies(capped).includes(ACME_LLM_ANSWER), companies(capped).join(', '));
});

/** Each run of `dir`: its status and what it was charged. */
function runsOf(dir: string): Array<{ status: string; spent: number }> {
  const db = new DatabaseSync(join(dir, '.lf', 'state.db'));
  try {
    return db
      .prepare('select status, spent_microdollars as spent from run')
      .all()
      .map((row) => ({ status: String(row.status), spent: Number(row.spent) }))
      .sort((a, b) => a.spent - b.spent);
  } finally {
    db.close();
  }
}

// The second attack's probes (E15 finding 3): cost lines whose sum a 64 bit whole number cannot hold
// made this build panic and left the run running. One line is at most a million dollars: two lines of
// 5 × 10^18 microdollars are malformed and fail the call, and the run fails.
test('listen-fire run: a models module that answers two cost lines over a million dollars fails the call, and the run fails', async () => {
  const dir = project();
  withModelsModule(dir, { ACME_LLM_COST: JSON.stringify([{ label: 'acme_llm/a', microdollars: 5e18 }, { label: 'acme_llm/b', microdollars: 5e18 }]) });
  writeFileSync(join(dir, 'movements/named.mvt'), TWO_CALLS);
  const run = await lfAsync(dir, 'run', '--event', 'events/company_created.json');
  assert.notEqual(run.code, 101, `no panic\n${run.out}`);
  assert.match(run.out, /models\.call answered a malformed cost: a line of more than 1000000000000 microdollars/);
  const runs = runsOf(dir);
  console.log(`the runs: ${JSON.stringify(runs)}`);
  // The example's own movement's run parks; the program's run fails.
  assert.deepEqual(runs.map((r) => r.status).sort(), ['failed', 'parked'], run.out);
  assert.ok(runs.every((r) => r.spent >= 0), JSON.stringify(runs));
});

// Two lines just under the most, on each of the two calls: added up whole, and the cap parks the run
// after the first call, as any run over its cap.
test('listen-fire run: cost lines just under a million dollars each are charged whole and the cap parks the run', async () => {
  const dir = project();
  withModelsModule(dir, { ACME_LLM_COST: JSON.stringify([{ label: 'acme_llm/a', microdollars: 999_999_999_999 }, { label: 'acme_llm/b', microdollars: 999_999_999_999 }]) });
  appendFileSync(join(dir, 'lf.yaml'), '\nmaxRunCostUsd: 1000\n');
  writeFileSync(join(dir, 'movements/named.mvt'), TWO_CALLS);
  const run = await lfAsync(dir, 'run', '--event', 'events/company_created.json');
  assert.match(run.out, /^run \S+ named:name_it parked/m, run.out);
  const runs = runsOf(dir);
  console.log(`the runs: ${JSON.stringify(runs)}`);
  assert.deepEqual(runs, [{ status: 'parked', spent: 0 }, { status: 'parked', spent: 1_999_999_999_998 }]);
});

test('listen-fire run: a models module that answers truncated fails the call with the truncation text, and its tokens are charged', async () => {
  const dir = project();
  withModelsModule(dir, { ACME_LLM_TRUNCATED: '1', ACME_LLM_CONTINUATIONS: '5' });
  writeFileSync(join(dir, 'movements/named.mvt'), TWO_CALLS);
  const run = await lfAsync(dir, 'run', '--event', 'events/company_created.json');
  assert.match(run.out, /Extraction '[^']+' produced no complete answer: the model hit the 32000-token output ceiling and was still truncated after 5 continuations \(EXTRACTION_OUTPUT_BUDGET off\)\./);
  assert.ok(!companies(dir).includes(ACME_LLM_ANSWER), companies(dir).join(', '));
});

// The Rust engine's run trace records no `continuations` for the built in client either, so
// the count is observable at the host's answer (llm_calls.rs tests), not in the run.
test('listen-fire run: a models module that continued twice and finished passes, as one that did not continue does', async () => {
  const dir = project();
  withModelsModule(dir, { ACME_LLM_CONTINUATIONS: '2' });
  writeFileSync(join(dir, 'movements/named.mvt'), TWO_CALLS);
  const run = await lfAsync(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.ok(companies(dir).includes(ACME_LLM_ANSWER), `${companies(dir).join(', ')}\n${run.out}`);
});

test('listen-fire run: a models module answer without its token usage is refused', async () => {
  const dir = project();
  withModelsModule(dir, { ACME_LLM_NO_USAGE: '1' });
  writeFileSync(join(dir, 'movements/named.mvt'), TWO_CALLS);
  const run = await lfAsync(dir, 'run', '--event', 'events/company_created.json');
  assert.match(run.out, /models\.call answered .*not \{ text, cost, usage/);
});

// A plugin module in the project's externals that asks the host for a model call (`ctx.models`), and a
// program that imports it. `dir` is the example project, whose own program is taken away.
function writeGreeterPlugin(dir: string, options: { asksModel: boolean } = { asksModel: true }): void {
  rmSync(join(dir, 'movements/companies.mvt'));
  mkdirSync(join(dir, 'externals/greeter'));
  writeFileSync(join(dir, 'externals/greeter/lf-external.yaml'), 'name: greeter\nkind: plugin\nmodule: ./greeter.ts\n');
  writeFileSync(
    join(dir, 'externals/greeter/greeter.ts'),
    `module.exports = {
  kind: 'plugin',
  name: '@acme/greeter',
  credentials: [],
  plugins: [{
    priced: false,
    signature: {
      name: 'greet',
      description: 'A welcome line for a company, written by the host\\'s model.',
      params: [{ name: 'name', type: { kind: 'string' }, required: true }],
      dataDependency: 'none',
      additions: {},
      effects: {},
      output: { kind: 'value', type: { kind: 'string' } },
    },
  }],
  create: (ctx: { models: { chat(input: { label: string; system: string; userMessage: string }): Promise<string> } }) => ({
    invokePlugin: async ({ config }: { config: Record<string, unknown> }) => ({
      text: ${options.asksModel ? "await ctx.models.chat({ label: 'greeter.greet', system: 'You write welcome lines.', userMessage: 'Greet ' + String(config.name) })" : "'Welcome, ' + String(config.name)"},
    }),
  }),
};
`,
  );
  writeFileSync(
    join(dir, 'movements/greeted.mvt'),
    [
      'import { acme_crm } from adapters',
      'import { `@acme/greeter` as greeter } from plugins',
      'import { acme } from credentials',
      '',
      'crm = connect acme_crm using acme',
      '',
      'function greet_it(company: <crm-[:Company]->>) {',
      '  write crm-[:Company]-> { Name: greeter.greet(company.Name) }',
      '}',
      '',
      'listen to crm-[:Company]-> fire greet_it',
      '',
    ].join('\n'),
  );
}

// A process module that asks the host for a model call (`ctx.models`): under a
// plain `listen-fire run` too, not only `listen-fire serve`, listen-fire serves the models door and
// tells the externals it starts where it is (LF_HOST_URL, LF_HOST_TOKEN).
test('listen-fire run: a plugin module asks the host for a model call through the models door', async () => {
  const fake = await fakeAnthropic(8, ANSWER);
  const at = await withAnthropicModels(project(), { baseUrl: fake.url });
  try {
    const { dir } = at;
    writeGreeterPlugin(dir);
    const run = await lfAsyncIn(at, 'run', '--event', 'events/company_created.json');
    assert.equal(run.code, 0, run.out);
    assert.equal(fake.received.length, 1, run.out);
    assert.match(JSON.stringify(fake.received[0]?.body.messages), /Greet Vireo Robotics/);
    assert.ok(companies(dir).includes(ANSWER), `${companies(dir).join(', ')}\n${run.out}`);
  } finally {
    fake.close();
    await at.close();
  }
});

// The plugin asks through the models door, so the check cannot read from the program that a model is
// asked: a plugin the project uses, with the models module added and not connected, is refused at the start.
test('listen-fire run: a plugin that may ask a model, with the models module added and not connected, is refused before any run, naming the command', async () => {
  const at = await withAnthropicModels(project(), { connect: false });
  try {
    writeGreeterPlugin(at.dir);
    const run = await lfAsyncIn(at, 'run', '--event', 'events/company_created.json');
    assert.notEqual(run.code, 0, run.out);
    assert.match(run.out, NOT_CONNECTED);
    await assertNoRunRecorded(at.dir);
  } finally {
    await at.close();
  }
});

test('listen-fire run: a plugin no program imports does not make an unconnected models module a refusal', async () => {
  const at = await withAnthropicModels(project(), { connect: false });
  try {
    writeGreeterPlugin(at.dir);
    writeFileSync(join(at.dir, 'movements/greeted.mvt'), readFileSync(join(at.dir, 'movements/greeted.mvt'), 'utf8').replace('import { `@acme/greeter` as greeter } from plugins\n', '').replace('greeter.greet(company.Name)', 'company.Name'));
    const run = await lfAsyncIn(at, 'run', '--event', 'events/company_created.json');
    assert.equal(run.code, 0, run.out);
    assert.doesNotMatch(run.out, /ROLE_MODULE_NOT_READY/);
  } finally {
    await at.close();
  }
});

// A process plugin declares nowhere whether it asks a model, so any plugin a program imports holds an
// added models module to being connected, whether or not this plugin ever asks. The refusal names the command.
test('listen-fire run: a plugin that asks no model, with the models module added and not connected, is refused before any run, naming the command', async () => {
  const at = await withAnthropicModels(project(), { connect: false });
  try {
    writeGreeterPlugin(at.dir, { asksModel: false });
    const run = await lfAsyncIn(at, 'run', '--event', 'events/company_created.json');
    assert.notEqual(run.code, 0, run.out);
    assert.match(run.out, NOT_CONNECTED);
    await assertNoRunRecorded(at.dir);
  } finally {
    await at.close();
  }
});

test('listen-fire run: the same plugin with no models module added runs clean: nothing fills the models role and nothing asks', async () => {
  const dir = project();
  writeGreeterPlugin(dir, { asksModel: false });
  const run = await lfAsync(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.doesNotMatch(run.out, /ROLE_MODULE_NOT_READY|MODELS_ROLE_EMPTY/);
  assert.ok(companies(dir).includes('Welcome, Vireo Robotics'), `${companies(dir).join(', ')}\n${run.out}`);
});

// `check` reads the project's externals before it looks at the models role, so an external entry that
// cannot be read is now reported even where the credentials the program names are missing too.
test('listen-fire check: a malformed external entry is an error, whether or not the program names a credential the project lacks', async () => {
  const dir = project();
  mkdirSync(join(dir, 'externals/broken'));
  writeFileSync(join(dir, 'externals/broken/lf-external.yaml'), 'name: [\n');
  const malformed = await lfAsync(dir, 'check');
  assert.equal(malformed.code, 1, malformed.out);
  assert.match(malformed.out, /broken/);
  const lacking = project();
  mkdirSync(join(lacking, 'externals/broken'));
  writeFileSync(join(lacking, 'externals/broken/lf-external.yaml'), 'name: [\n');
  writeFileSync(join(lacking, '.lf/secrets.yaml'), '');
  const withoutCredentials = await lfAsync(lacking, 'check');
  assert.equal(withoutCredentials.code, 1, withoutCredentials.out);
  assert.match(withoutCredentials.out, /broken/);
});

// @lf/models (modules/models) filling the models slot on Gemini, its settings
// in the secrets file as `listen-fire connect models` writes them: an extraction reaches the
// fake Gemini API on the install's key, and what the module priced the call
// at (from the shared price table) is the run's spend.
test('listen-fire run: @lf/models on Gemini answers an extraction and its priced cost is the run\'s spend', async () => {
  const gemini = await fakeGemini(extractionReply(GEMINI_TEXT));
  try {
    const dir = project();
    const serve = resolve(__dirname, '../../../../modules/models/serve.ts');
    const command = [process.execPath, '--conditions=movement-engine-internals', '--require', require.resolve('tsx/cjs'), serve];
    const manifest = readFileSync(resolve(__dirname, '../../../../modules/models/lf-external.yaml'), 'utf8')
      .replace(/^command: .*$/m, `command: [${command.map((part) => JSON.stringify(part)).join(', ')}]`);
    mkdirSync(join(dir, 'externals/models'), { recursive: true });
    writeFileSync(join(dir, 'externals/models/lf-external.yaml'), manifest);
    appendFileSync(join(dir, 'lf.yaml'), '\ncore:\n  models: models\n');
    appendFileSync(join(dir, '.lf/secrets.yaml'), `\nmodels:\n  external: models\n  vendor: gemini\n  api_key: test-key\n  base_url: ${gemini.url}\n`);
    writeFileSync(join(dir, 'movements/named.mvt'), TWO_CALLS);

    const run = await lfAsync(dir, 'run', '--event', 'events/company_created.json');
    assert.equal(run.code, 0, run.out);
    assert.ok(companies(dir).includes(GEMINI_TEXT), `${companies(dir).join(', ')}\n${run.out}`);
    assert.equal(gemini.received.length, 2, run.out);
    assert.match(gemini.received[0]?.path ?? '', /\/models\/gemini-3\.8-flash:streamGenerateContent/);
    assert.match(JSON.stringify(gemini.received[0]?.body), /Vireo Robotics/);
    assert.match(JSON.stringify(gemini.received[0]?.body), /one friendly line welcoming the company/);
    const db = new DatabaseSync(join(dir, '.lf', 'state.db'));
    try {
      const rows = db.prepare('select spent_microdollars as spent from run').all() as Array<{ spent: number }>;
      // Two calls, each 10 tokens in and 4 out at gemini-3.8-flash's $1.50 / $7.50 per million: 45 apiece.
      assert.deepEqual(rows.map((r) => r.spent).sort((a, b) => a - b), [0, 90]);
    } finally {
      db.close();
    }
  } finally {
    await gemini.close();
  }
});
