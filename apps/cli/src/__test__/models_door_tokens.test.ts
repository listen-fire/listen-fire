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

import { project } from './example';
import { withAnthropicModels } from './role_module';

const ANSWER = 'Vireo, named by a model';

const closing: Array<() => Promise<void> | void> = [];
after(async () => {
  await Promise.all(closing.map((close) => close()));
});

/** A Messages API that streams `ANSWER` to every request. */
async function fakeMessagesApi(): Promise<string> {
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

const Asked = z.object({ asked: z.array(z.object({ status: z.number(), body: z.record(z.string(), z.unknown()), refusedWithAnotherToken: z.record(z.string(), z.number()) })) });

function askedBy(dir: string, name: string): z.infer<typeof Asked>['asked'] {
  return Asked.parse(JSON.parse(readFileSync(join(dir, '.lf/externals', name, 'state.json'), 'utf8'))).asked;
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

/** The example project with models=@lf/anthropic and two copies of its CRM, both asking the door; `acme_crm` declares `models` and `acme_crm_b` does not. */
async function twoCrms() {
  const at = await withAnthropicModels(project(), { baseUrl: await fakeMessagesApi() });
  closing.push(() => at.close());
  const { dir } = at;
  appendFileSync(join(dir, 'externals/acme_crm/lf-external.yaml'), '  ACME_CRM_ASK_MODEL: "1"\ncapabilities: [models]\n');
  cpSync(join(dir, 'externals/acme_crm'), join(dir, 'externals/acme_crm_b'), { recursive: true });
  const second = join(dir, 'externals/acme_crm_b/lf-external.yaml');
  writeFileSync(second, readFileSync(second, 'utf8').replace('name: acme_crm\n', 'name: acme_crm_b\n').replace('capabilities: [models]\n', '').replace('ACME_CRM_ASK_MODEL', 'ACME_CRM_NAME: acme_crm_b\n  ACME_CRM_ASK_MODEL'));
  appendFileSync(join(dir, '.lf/secrets.yaml'), 'acme_b:\n  external: acme_crm_b\n  token: dev-acme-token\n  webhook_secret: dev-acme-webhook-secret\n');
  writeFileSync(join(dir, 'movements/companies.mvt'), PROGRAM);
  return at;
}

test('listen-fire run: only the process module that declares models is answered at the models door', async () => {
  const at = await twoCrms();
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  const [declared] = askedBy(at.dir, 'acme_crm');
  assert.equal(declared?.status, 200, run.out);
  assert.match(JSON.stringify(declared?.body), new RegExp(ANSWER));
  const [undeclared] = askedBy(at.dir, 'acme_crm_b');
  assert.equal(undeclared?.status, 403, run.out);
  assert.deepEqual(undeclared?.body, { error: 'capability_not_lent', message: 'acme_crm_b asked for a model but does not declare models in lf.capabilities. (MODULE_CAPABILITY_NOT_LENT)' });
});

test('listen-fire run: a token listen-fire never issued is refused at every door', async () => {
  const at = await twoCrms();
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.deepEqual(askedBy(at.dir, 'acme_crm')[0]?.refusedWithAnotherToken, { models: 401, ocr: 401, records: 401 });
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
  return entries.find((entry) => entry.key === 'asked')?.value as string | undefined;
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
