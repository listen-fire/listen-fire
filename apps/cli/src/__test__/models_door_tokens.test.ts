// The host's models door through the real binary, with two copies of the example CRM as process modules
// (each asks the door when it creates a company, and keeps the door's answer): each process listen-fire starts
// holds a token of its own, the door answers only the one whose settings file declares `models`, and a token
// listen-fire never issued is refused at every door.

import assert from 'node:assert/strict';
import { appendFileSync, cpSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';
import { z } from 'zod';

import { companies, project } from './example';
import { withAnthropicModels } from './role_module';

const ANSWER = 'Vireo, named by a model';
const BUDGET_SPENT = "this run's cost budget is spent: the priced call was refused before it started";

const closing: Array<() => Promise<void> | void> = [];
after(async () => {
  await Promise.all(closing.map((close) => close()));
});

/** A Messages API that streams `ANSWER` to every request. */
async function fakeMessagesApi(onAsk: () => void = () => undefined): Promise<string> {
  const events: Array<[string, object]> = [
    ['message_start', { type: 'message_start', message: { id: 'msg_1', type: 'message', role: 'assistant', model: 'fake', content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 20, output_tokens: 0 } } }],
    ['content_block_start', { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } }],
    ['content_block_delta', { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: ANSWER } }],
    ['content_block_stop', { type: 'content_block_stop', index: 0 }],
    ['message_delta', { type: 'message_delta', delta: { stop_reason: 'end_turn', stop_sequence: null }, usage: { output_tokens: 8 } }],
    ['message_stop', { type: 'message_stop' }],
  ];
  const server = createServer((request, response) => {
    request.resume();
    request.on('end', () => {
      onAsk();
      response.writeHead(200, { 'content-type': 'text/event-stream' });
      response.end(events.map(([name, data]) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`).join(''));
    });
  });
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
  closing.push(() => void server.close());
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object', 'the fake listens on a port');
  return `http://127.0.0.1:${address.port}`;
}

const Probed = z.object({
  pid: z.number(),
  token: z.string(),
  refusedWithAnotherToken: z.record(z.string(), z.number()),
  borrowed: z.object({ lenderRunning: z.boolean(), status: z.number(), body: z.record(z.string(), z.unknown()) }).optional(),
});
const State = z.object({ asked: z.array(z.object({ status: z.number(), body: z.record(z.string(), z.unknown()) })), probed: z.array(Probed) });

function stateOf(dir: string, name: string): z.infer<typeof State> {
  return State.parse(JSON.parse(readFileSync(join(dir, '.lf/externals', name, 'state.json'), 'utf8')));
}

const PROGRAM = `import { acme_crm, acme_crm_b } from adapters
import { acme, acme_b } from credentials

crm = connect acme_crm using acme
crm_b = connect acme_crm_b using acme_b

function name_both(company: <crm-[:Company]->>) {
  write crm-[:Company]-> { Name: "Welcome ${'$'}{company.Name}" }
  write crm_b-[:Company]-> { Name: "Welcome ${'$'}{company.Name}" }
}

listen to crm-[:Company]-> fire name_both
`;

interface TwoCrms {
  /** `acme_crm` asks the door under this module name, else its own. */
  askAs?: string;
  /** Both copies keep their token and probe the doors; `acme_crm_b` presents `acme_crm`'s token after `borrowAfterMs`. */
  borrowAfterMs?: number;
  /** How long a process may sit idle before listen-fire stops it, in seconds. */
  idleSeconds?: number;
}

/** The example project with models=@lf/anthropic and two copies of its CRM, both asking the door; `acme_crm` declares `models` and `acme_crm_b` does not. */
async function twoCrms(options: TwoCrms = {}) {
  const at = await withAnthropicModels(project(), { baseUrl: await fakeMessagesApi() });
  closing.push(() => at.close());
  const { dir } = at;
  const probing = options.borrowAfterMs !== undefined ? '  ACME_CRM_PROBE_DOORS: "1"\n' : '';
  appendFileSync(join(dir, 'externals/acme_crm/lf-external.yaml'), `  ACME_CRM_ASK_MODEL: "1"\n${probing}${options.askAs !== undefined ? `  ACME_CRM_ASK_AS: ${options.askAs}\n` : ''}capabilities: [models]\n`);
  cpSync(join(dir, 'externals/acme_crm'), join(dir, 'externals/acme_crm_b'), { recursive: true });
  const second = join(dir, 'externals/acme_crm_b/lf-external.yaml');
  writeFileSync(second, readFileSync(second, 'utf8').replace('name: acme_crm\n', 'name: acme_crm_b\n').replace('capabilities: [models]\n', '').replace(/  ACME_CRM_ASK_AS: .*\n/, '').replace('ACME_CRM_ASK_MODEL', 'ACME_CRM_NAME: acme_crm_b\n  ACME_CRM_ASK_MODEL'));
  appendFileSync(join(dir, '.lf/secrets.yaml'), 'acme_b:\n  external: acme_crm_b\n  token: dev-acme-token\n  webhook_secret: dev-acme-webhook-secret\n');
  writeFileSync(join(dir, 'movements/companies.mvt'), PROGRAM);
  if (options.idleSeconds !== undefined) appendFileSync(join(dir, 'lf.yaml'), `moduleIdleTimeout: ${options.idleSeconds}\n`);
  return at;
}

/** `acme_crm_b` presents the token `acme_crm` kept, `afterMs` after it is asked to write. */
function borrowInB(dir: string, afterMs: number): void {
  appendFileSync(join(dir, 'externals/acme_crm_b/lf-external.yaml'), `  ACME_CRM_BORROW_FROM: "{lf}/../acme_crm/state.json"\n  ACME_CRM_BORROW_AFTER_MS: "${afterMs}"\n`);
}

test('listen-fire run: only the process module that declares models is answered at the models door', async () => {
  const at = await twoCrms();
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  const [declared] = stateOf(at.dir, 'acme_crm').asked;
  assert.equal(declared?.status, 200, run.out);
  assert.match(JSON.stringify(declared?.body), new RegExp(ANSWER));
  const [undeclared] = stateOf(at.dir, 'acme_crm_b').asked;
  assert.equal(undeclared?.status, 403, run.out);
  assert.deepEqual(undeclared?.body, { error: 'capability_not_lent', message: 'acme_crm_b asked for a model but does not declare models in lf.capabilities. (MODULE_CAPABILITY_NOT_LENT)' });
});

test('listen-fire run: a token listen-fire never issued is refused 401 unauthorized at every door', async () => {
  const at = await twoCrms({ borrowAfterMs: 0 });
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.deepEqual(stateOf(at.dir, 'acme_crm').probed[0]?.refusedWithAnotherToken, { models: 401, ocr: 401, records: 401, plugins: 401 });
});

// The call carries the run's budget to the process, which sends it on with its ask; the door refuses an ask the budget
// does not cover, and the process answers `budget_spent`, which parks the run at its cap.
test("listen-fire run: a process adapter's ask past the run's budget is refused at the door, and the run parks at its cap", async () => {
  let reached = 0;
  const fake = await fakeMessagesApi(() => (reached += 1));
  const at = await withAnthropicModels(project(), { baseUrl: fake });
  closing.push(() => at.close());
  const { dir } = at;
  appendFileSync(join(dir, 'externals/acme_crm/lf-external.yaml'), '  ACME_CRM_ASK_MODEL: "1"\ncapabilities: [models]\n');
  appendFileSync(join(dir, 'lf.yaml'), '\nmaxRunCostUsd: 0.000001\n');
  const run = await at.run('run', '--event', 'events/company_created.json');
  const [asked] = stateOf(dir, 'acme_crm').asked;
  assert.deepEqual([asked?.status, asked?.body], [200, { error: { kind: 'budget', message: BUDGET_SPENT }, cost: [] }], run.out);
  assert.equal(reached, 0, 'the model was never reached');
  assert.match(run.out, /^run \S+ \S+ parked/m);
  assert.deepEqual(companies(dir), [], 'the CRM holds no company');
});

// A process alone under its token is told apart from nothing: its path's name is not compared, so a module that
// writes another name there (a module built with 0.18.0's kit writes its package's slug) is answered as before.
test('listen-fire run: a process that is its token\'s only holder is answered whatever name its path carries', async () => {
  const at = await twoCrms({ askAs: 'another_name' });
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.equal(stateOf(at.dir, 'acme_crm').asked[0]?.status, 200, run.out);
});

// A token is a capability of the process it was made for: the door answers whoever presents it, by what its holder declared.
// `acme_crm_b` declares nothing, and is answered with `acme_crm`'s token.
test('listen-fire run: one process presents another process\'s real token and is answered as that process', async () => {
  const at = await twoCrms({ borrowAfterMs: 0 });
  borrowInB(at.dir, 0);
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  const [lender, borrower] = [stateOf(at.dir, 'acme_crm').probed[0], stateOf(at.dir, 'acme_crm_b').probed[0]];
  assert.notEqual(lender?.token, borrower?.token, 'each process holds a token of its own');
  assert.equal(stateOf(at.dir, 'acme_crm_b').asked[0]?.status, 403, 'its own token is refused');
  assert.deepEqual([borrower?.borrowed?.lenderRunning, borrower?.borrowed?.status], [true, 200], run.out);
});

// A token is not taken back when its process stops: it is answered until the listen-fire process that made it exits.
test('listen-fire run: a token is still answered after the process it was made for has stopped', async () => {
  const at = await twoCrms({ borrowAfterMs: 0, idleSeconds: 0.3 });
  borrowInB(at.dir, 2500);
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  const borrowed = stateOf(at.dir, 'acme_crm_b').probed[0]?.borrowed;
  assert.deepEqual([borrowed?.lenderRunning, borrowed?.status], [false, 200], run.out);
});

// A token made by an earlier listen-fire process is unknown to this one.
test('listen-fire run: a token an earlier run issued is refused 401 unauthorized', async () => {
  const at = await twoCrms({ borrowAfterMs: 0 });
  const first = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(first.code, 0, first.out);
  borrowInB(at.dir, 0);
  const another = JSON.parse(readFileSync(join(at.dir, 'events/company_created.json'), 'utf8').replaceAll('c-1', 'c-2'));
  writeFileSync(join(at.dir, 'events/company_two.json'), JSON.stringify(another));
  const second = await at.run('run', '--event', 'events/company_two.json');
  assert.equal(second.code, 0, second.out);
  const [earlier, later] = stateOf(at.dir, 'acme_crm').probed;
  assert.notEqual(earlier?.token, later?.token, 'a run makes tokens of its own');
  const borrowed = stateOf(at.dir, 'acme_crm_b').probed.find((probed) => probed.borrowed !== undefined)?.borrowed;
  assert.deepEqual([borrowed?.status, borrowed?.body], [401, { error: 'unauthorized' }], second.out);
});

/** `externals/<name>-sync`: a trusted process module (asking_module) whose adapter type is `<name>-sync`, so it shares the Node host. */
function writeAskingModule(dir: string, name: string, declaresModels: boolean): void {
  const external = `${name}-sync`;
  mkdirSync(join(dir, 'externals', external));
  writeFileSync(join(dir, 'externals', external, 'lf-external.yaml'), `name: ${external}\nkind: adapter\nmodule: ${JSON.stringify(resolve(__dirname, `asking_module/${name}.ts`))}\ntrusted: true\n${declaresModels ? 'capabilities: [models]\n' : ''}`);
}

/** What the module `<name>-sync` kept of its ask, from the files of its kv. */
function keptBy(dir: string, name: string): string | undefined {
  const folder = join(dir, '.lf/externals', `${name}-sync`);
  const entries = readdirSync(folder).filter((file) => file.endsWith('.json')).flatMap((file) => z.object({ entries: z.array(z.object({ key: z.string(), value: z.unknown() })) }).parse(JSON.parse(readFileSync(join(folder, file), 'utf8'))).entries);
  const kept = z.string().safeParse(entries.find((entry) => entry.key === 'asked')?.value);
  return kept.success ? kept.data : undefined;
}

// Trusted modules share one Node process and so one token: the door tells the mounts apart by the name the
// kit puts in the path, and the host files each holder under its external's name, which the manifest's adapter
// type fixes. A module that answers to its package's bare name (`alpha-sync`, not the slug `alpha_sync`) must be named alike on both sides.
test('listen-fire run: two trusted process modules share a host; the one that declares models is answered, whatever its adapter type is spelled', async () => {
  const at = await withAnthropicModels(project(), { baseUrl: await fakeMessagesApi() });
  closing.push(() => at.close());
  const { dir } = at;
  rmSync(join(dir, 'movements/companies.mvt'));
  writeAskingModule(dir, 'alpha', true);
  writeAskingModule(dir, 'beta', false);
  writeFileSync(
    join(dir, 'movements/asked.mvt'),
    `import { \`alpha-sync\` as alpha, \`beta-sync\` as beta, acme_crm } from adapters
import { acme } from credentials

a = connect alpha
b = connect beta
crm = connect acme_crm using acme

function ask_both(company: <crm-[:Company]->>) {
  write a-[:Notes]-> { Text: company.Name }
  write b-[:Notes]-> { Text: company.Name }
}

listen to crm-[:Company]-> fire ask_both
`,
  );
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.equal(keptBy(dir, 'alpha'), `ANSWERED ${ANSWER}`, run.out);
  assert.match(keptBy(dir, 'beta') ?? '', /^REFUSED .*beta-sync asked for a model but does not declare models in lf\.capabilities\. \(MODULE_CAPABILITY_NOT_LENT\)/);
});
