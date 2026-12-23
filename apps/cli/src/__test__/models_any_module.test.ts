// A plugin component that asks the host's models role (model_asker/), through the real binary: models=@lf/anthropic
// fills the role from a fake registry, pointed at a fake Messages API on loopback, and the plugin `@acme/asker` is added
// from the same registry. A plugin that declares `models` is answered by the model and, while a step of a run calls
// it, the run is charged the cost the host's door answered, and each ask is held to what the run may still spend
// (an ask made at any other time is answered and charged to no run); the same plugin built without the declaration is refused when it asks, by name, and the
// fake is never reached; a component that imports the models role without declaring it is refused by `check`.

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { appendFileSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { after, test } from 'node:test';
import { z } from 'zod';

import { companies, project } from './example';
import { repositoryOf } from './fake_modules_list';
import { withAnthropicModels, type RoleModuleProject } from './role_module';

const FIXTURE = resolve(__dirname, 'model_asker');
const ANSWER = 'Vireo, named';

const closing: Array<() => Promise<void> | void> = [];
after(async () => {
  await Promise.all(closing.map((close) => close()));
});

/** A Messages API that streams `ANSWER` to every request, and keeps what it was asked. */
async function fakeMessagesApi(): Promise<{ url: string; received: unknown[] }> {
  const received: unknown[] = [];
  const events: Array<[string, object]> = [
    ['message_start', { type: 'message_start', message: { id: 'msg_1', type: 'message', role: 'assistant', model: 'fake', content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 20, output_tokens: 0 } } }],
    ['content_block_start', { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } }],
    ['content_block_delta', { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: ANSWER } }],
    ['content_block_stop', { type: 'content_block_stop', index: 0 }],
    ['message_delta', { type: 'message_delta', delta: { stop_reason: 'end_turn', stop_sequence: null }, usage: { output_tokens: 8 } }],
    ['message_stop', { type: 'message_stop' }],
  ];
  const server = createServer((request, response) => {
    let raw = '';
    request.on('data', (chunk: Buffer) => (raw += chunk.toString()));
    request.on('end', () => {
      received.push(JSON.parse(raw));
      response.writeHead(200, { 'content-type': 'text/event-stream' });
      response.end(events.map(([name, data]) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`).join(''));
    });
  });
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
  closing.push(() => void server.close());
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object', 'the fake listens on a port');
  return { url: `http://127.0.0.1:${address.port}`, received };
}

let built = false;
function askers(): { declared: string; undeclared: string } {
  if (!built) {
    execFileSync(process.execPath, [join(FIXTURE, 'build.mjs')], { encoding: 'utf8' });
    built = true;
  }
  return { declared: join(FIXTURE, 'asker.wasm'), undeclared: join(FIXTURE, 'undeclared.wasm') };
}

/** What the fake model's reply costs under `models=@lf/anthropic`: 20 tokens in and 8 out of claude-sonnet-5, at $2 and $10 per million. */
const ONE_ASK_MICRODOLLARS = 20 * 2 + 8 * 10;

const PROGRAM = `import { \`@acme/asker\` as asker } from plugins
import { acme_crm } from adapters
import { acme } from credentials

crm = connect acme_crm using acme

function name_it(company: <crm-[:Company]->>) {
  write crm-[:Company]-> { Name: asker.nameIt(company.Name) }
}

listen to crm-[:Company]-> fire name_it
`;

/** The same plugin called where no step of a run is: in a listen's filter, which the host judges before it starts a run. The function it fires calls no plugin. */
const FILTERED_PROGRAM = `import { \`@acme/asker\` as asker } from plugins
import { acme_crm } from adapters
import { acme } from credentials

crm = connect acme_crm using acme

function heard(company: <crm-[:Company]->>) {
  return company.Name
}

listen to crm-[c:Company WHERE asker.isNamed(c.Name)]-> fire heard
`;

/** The example project with models=@lf/anthropic, `@acme/asker` (built from `wasm`, listing `capabilities`) added when `added`, and the movement that asks it. */
async function askerProject(options: { wasm: string; capabilities: string[]; added?: boolean; program?: string }): Promise<{ at: RoleModuleProject; asked: unknown[] }> {
  const fake = await fakeMessagesApi();
  const at = await withAnthropicModels(project(), { baseUrl: fake.url });
  closing.push(() => at.close());
  const name = '@acme/asker';
  at.registry.push(repositoryOf(name), '1.0.0', {
    manifest: { version: '1.0.0', name, kind: 'plugin', protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], capabilities: options.capabilities },
    wasm: readFileSync(options.wasm),
  });
  at.list.follow(name, at.registry, []);
  if (options.added !== false) {
    const added = await at.run('add', name, '--yes');
    assert.equal(added.code, 0, added.out);
  }
  writeFileSync(join(at.dir, 'movements/named.mvt'), options.program ?? PROGRAM);
  return { at, asked: fake.received };
}

function runsKept(dir: string): Array<{ status: string; spent: number }> {
  const db = new DatabaseSync(join(dir, '.lf', 'state.db'));
  try {
    return z.array(z.object({ status: z.string(), spent: z.number() })).parse(db.prepare('select status, spent_microdollars as spent from run').all());
  } finally {
    db.close();
  }
}

/** The cap `models.test.ts` uses for a call whose prompt alone costs more than is left. */
const CAP_BELOW_ONE_ASK = '\nmaxRunCostUsd: 0.000001\n';

function spentByRuns(dir: string): number[] {
  const db = new DatabaseSync(join(dir, '.lf', 'state.db'));
  try {
    return z.array(z.object({ spent: z.number() })).parse(db.prepare('select spent_microdollars as spent from run').all()).map((row) => row.spent).sort((a, b) => a - b);
  } finally {
    db.close();
  }
}

test('listen-fire run: a plugin component that declares models asks the models role, and the run is charged', async () => {
  const { declared } = askers();
  const { at, asked } = await askerProject({ wasm: declared, capabilities: ['models'] });
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.equal(asked.length, 1, run.out);
  assert.match(JSON.stringify(asked), /Vireo Robotics/, 'the module asked with the company name');
  assert.ok(companies(at.dir).includes(ANSWER), `${companies(at.dir).join(', ')}\n${run.out}`);
  // The event also fires the project's other listens, whose runs spend nothing.
  assert.deepEqual(spentByRuns(at.dir).filter((microdollars) => microdollars > 0), [ONE_ASK_MICRODOLLARS], "the cost of the module's one call is on one run, once");
});

test('listen-fire run: a declaring plugin asked while the host judges a listen is answered, and no run is charged for it', async () => {
  const { declared } = askers();
  const { at, asked } = await askerProject({ wasm: declared, capabilities: ['models'], program: FILTERED_PROGRAM });
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.equal(asked.length, 1, `the model was asked once, while the listen's filter was judged: ${run.out}`);
  assert.match(JSON.stringify(asked), /Vireo Robotics/);
  const spent = spentByRuns(at.dir);
  assert.ok(spent.length > 0, `the listen ran a function: ${run.out}`);
  assert.deepEqual(spent, spent.map(() => 0), 'the ask was paid for and charged to no run');
});

test("listen-fire run: a declaring plugin's ask past the run's budget is refused before it is sent, and the run parks at its cap", async () => {
  const { declared } = askers();
  const { at, asked } = await askerProject({ wasm: declared, capabilities: ['models'] });
  appendFileSync(join(at.dir, 'lf.yaml'), CAP_BELOW_ONE_ASK);
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(asked.length, 0, `the model was never reached: ${run.out}`);
  assert.match(run.out, /^run \S+ named:name_it parked/m);
  assert.ok(runsKept(at.dir).some((kept) => kept.status === 'parked'), run.out);
  assert.ok(!companies(at.dir).includes(ANSWER), 'the answer was not written');
});

test('listen-fire run: under a spent cap, an ask made while the host judges a listen is still answered', async () => {
  const { declared } = askers();
  const { at, asked } = await askerProject({ wasm: declared, capabilities: ['models'], program: FILTERED_PROGRAM });
  appendFileSync(join(at.dir, 'lf.yaml'), CAP_BELOW_ONE_ASK);
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(asked.length, 1, `the filter's ask was made outside a step, so no budget held it: ${run.out}`);
});

test('listen-fire run: the same plugin built without the declaration is refused when it asks', async () => {
  const { undeclared } = askers();
  const { at, asked } = await askerProject({ wasm: undeclared, capabilities: [] });
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.notEqual(run.code, 0, run.out);
  assert.match(run.out, /@acme\/asker asked for a model but does not declare models in lf\.capabilities\. \(MODULE_CAPABILITY_NOT_LENT\)/);
  assert.equal(asked.length, 0, 'the model was never reached');
  assert.ok(!spentByRuns(at.dir).some((microdollars) => microdollars > 0), 'nothing was charged');
});

test('listen-fire check: a component that imports the models role without declaring it is refused', async () => {
  const { declared } = askers();
  const { at } = await askerProject({ wasm: declared, capabilities: [], added: false });
  const added = await at.run('add', '@acme/asker', '--yes');
  const checked = added.code === 0 ? await at.run('check') : added;
  assert.notEqual(checked.code, 0, checked.out);
  assert.match(checked.out, /\(MODULE_CAPABILITIES_MISMATCH\)/);
});

const MODELS_LINE = 'It may ask your models role for answers; each call is charged to the run.';

test('listen-fire add: a module that declares models says so before it adds, and one that does not says nothing of it', async () => {
  const { declared, undeclared } = askers();
  const asker = await askerProject({ wasm: declared, capabilities: ['models'], added: false });
  const added = await asker.at.run('add', '@acme/asker');
  assert.equal(added.code, 0, added.out);
  assert.ok(added.out.includes(MODELS_LINE), added.out);
  assert.ok(added.out.indexOf(MODELS_LINE) < added.out.indexOf('added @acme/asker'), `the line comes before the install: ${added.out}`);
  const quiet = await askerProject({ wasm: undeclared, capabilities: [], added: false });
  const quietAdded = await quiet.at.run('add', '@acme/asker');
  assert.equal(quietAdded.code, 0, quietAdded.out);
  assert.ok(!quietAdded.out.includes(MODELS_LINE), quietAdded.out);
});

test('listen-fire modules show: an added module that declares models says so, and one that does not says nothing of it', async () => {
  const { declared, undeclared } = askers();
  const asker = await askerProject({ wasm: declared, capabilities: ['models'] });
  const shown = await asker.at.run('modules', 'show', '@acme/asker');
  assert.equal(shown.code, 0, shown.out);
  assert.ok(shown.out.includes(MODELS_LINE), shown.out);
  const quiet = await askerProject({ wasm: undeclared, capabilities: [] });
  const quietShown = await quiet.at.run('modules', 'show', '@acme/asker');
  assert.equal(quietShown.code, 0, quietShown.out);
  assert.ok(!quietShown.out.includes(MODELS_LINE), quietShown.out);
});
