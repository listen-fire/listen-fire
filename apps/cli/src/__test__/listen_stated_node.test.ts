// A listen's stated node through the real tool, its `Stage` a choice
// borrowed off the CRM's companies: an event whose `Stage` is one of the
// choices runs the listen, and `listen-fire runs show` holds the value. An
// event that fits no listen's stated node is answered, kept and run (nothing
// runs) as an event no listen is written for, and only the misfit leaves a
// line saying why: side by side, at `listen-fire serve`'s webhook door and on
// a page a module is polled for, beside an event one of two listens takes.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { companies, lf, lfCommand, project, served } from './example';
import { lf as lfAsked, ok } from './interactive';
import type { DeliveryDoc } from './deliveries_fixture';

const REPO = resolve(__dirname, '../../../..');
process.env.LF_MODULES_DIR ??= join(REPO, 'modules');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');

const PROGRAM = `import { acme_crm, webhook } from adapters
import { acme, FoundHook, PairHook, IdleHook } from credentials

crm = connect acme_crm using acme
found_hook = connect webhook using FoundHook
pair = connect webhook using PairHook
idle = connect webhook using IdleHook

type S = <crm-[:Company]->.Stage>
type K = <"Won" | "Lost">

node Found {
  id: <text>
  Stage: <S>
  Kind: <K>
  note: <text>
}

node Refund {
  refund: <text>
}

function found(f: <Found>) {
  write crm-[:Company]-> { Name: "found \${f.id}: \${f.Stage}" }
}

function paired(f: <Found>) {
  write crm-[:Company]-> { Name: "paired \${f.id}" }
}

function refunded(r: <Refund>) {
  write crm-[:Company]-> { Name: "refund \${r.refund}" }
}

listen to found_hook-[:Requests]-><Found> fire found
listen to pair-[:Requests]-><Found> fire paired
listen to pair-[:Requests]-><Refund> fire refunded
`;

/** The example project's CRM, its companies holding a `Stage` of "Won" or "Lost". */
function withCompanyStage(dir: string): void {
  const server = join(dir, 'externals/acme_crm/server.mjs');
  const source = readFileSync(server, 'utf8');
  const description = "{ fieldId: 'Description', displayName: 'Description', kind: 'string', writable: true, required: false },";
  assert.ok(source.includes(description), "the CRM describes a company's Description");
  writeFileSync(server, source.replace(description, `${description}\n    { fieldId: 'Stage', displayName: 'Stage', kind: 'enum', enumValues: ["Won", "Lost"], writable: true, required: false },`));
}

/** The example project with that CRM, three unsigned webhook connections and the program above. */
async function hooksProject(): Promise<string> {
  const dir = project();
  withCompanyStage(dir);
  rmSync(join(dir, 'movements/companies.mvt'));
  writeFileSync(join(dir, 'movements/arrivals.mvt'), PROGRAM);
  assert.match(await ok(lfAsked(dir, ['connect', '@lf/webhook', '--yes'], { answers: [] })), /installed @lf\/webhook as externals\/webhook/);
  for (const name of ['FoundHook', 'PairHook', 'IdleHook']) {
    assert.match(await ok(lfAsked(dir, ['credential', 'add', '--module', 'webhook', name], { answers: ['none', '', '', '', ''] })), new RegExp(`added ${name}`));
  }
  const check = lf(dir, 'check');
  assert.equal(check.code, 0, check.out);
  return dir;
}

/** A command's `--json` document, from its standard output alone. */
function json<T>(dir: string, ...args: string[]): T {
  const run = spawnSync(...lfCommand([...args, '--json']), { cwd: dir, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1' } });
  assert.equal(run.status, 0, `${args.join(' ')}: ${run.stdout}${run.stderr}`);
  return JSON.parse(run.stdout) as T;
}

type Answered = { status: number; body: string };

const post = (url: string, body: string): Promise<Answered> =>
  fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body }).then(async (r) => ({ status: r.status, body: await r.text() }));

test('listen-fire serve: an event whose borrowed choice fits runs the listen, and runs show holds the value', async () => {
  const dir = await hooksProject();
  const serving = await served(dir);
  try {
    const url = (await serving.waitFor(/^webhook FoundHook: /)).replace(/^webhook FoundHook: /, '');
    const fits = await post(url, '{"id":"f_1","Stage":"Won","Kind":"Lost","note":"n"}');
    assert.equal(fits.status, 202, fits.body);
  } finally {
    await serving.stop();
  }
  assert.deepEqual(companies(dir), ['found f_1: Won']);
  const [run, ...rest] = json<{ runs: Array<{ runId: string }> }>(dir, 'runs').runs;
  assert.ok(run);
  assert.deepEqual(rest, []);
  const shown = lf(dir, 'runs', 'show', run.runId, '--json');
  assert.equal(shown.code, 0, shown.out);
  assert.match(shown.out, /"Stage":"Won"/, shown.out);
  assert.match(shown.out, /"status":"(completed|succeeded)"/, shown.out);
});

/** What a sender is answered and what `listen-fire deliveries` keeps of a delivery, without what names this one delivery. */
function keptAs(answered: Answered, delivery: (DeliveryDoc & { receivedAt?: string }) | undefined) {
  assert.ok(delivery, `a delivery is kept for the answer ${answered.status} ${answered.body}`);
  const { id: _id, subscriptionId: _subscription, externalId: _external, receivedAt: _at, ...kept } = delivery;
  return { status: answered.status, body: answered.body, kept };
}

const MISFITS: Array<{ name: string; body: string; says: string }> = [
  { name: 'a borrowed choice', body: '{"id":"f_2","Stage":"Pending","Kind":"Won","note":"n"}', says: '`Stage` is text, not one of "Won", "Lost"' },
  { name: 'a declared choice', body: '{"id":"f_3","Stage":"Won","Kind":"Pending","note":"n"}', says: '`Kind` is text, not one of "Won", "Lost"' },
  { name: 'a number where text is asked', body: '{"id":"f_4","Stage":"Won","Kind":"Won","note":12}', says: '`note` is a number, not text' },
  { name: 'a field missing', body: '{"id":"f_5","Stage":"Won","Kind":"Won"}', says: '`note` is missing' },
];

test("listen-fire serve: a delivery that fits no listen's stated node is answered, kept and run as one no listen is written for, and says why", async () => {
  const dir = await hooksProject();
  const serving = await served(dir);
  const answers: Answered[] = [];
  try {
    const url = async (name: string) => (await serving.waitFor(new RegExp(`^webhook ${name}: `))).replace(new RegExp(`^webhook ${name}: `), '');
    const [foundUrl, pairUrl] = [await url('FoundHook'), await url('PairHook')];
    // A connection no listen hears is not printed, and its door answers all the same.
    const idleUrl = foundUrl.replace(/FoundHook$/, 'IdleHook');

    answers.push(await post(idleUrl, '{"id":"f_1","Stage":"Pending","Kind":"Won","note":"n"}'));
    for (const misfit of MISFITS) answers.push(await post(foundUrl, misfit.body));
    assert.equal(answers[0]!.status, 202, answers[0]!.body);
    MISFITS.forEach((misfit, i) => assert.deepEqual(answers[i + 1], answers[0], misfit.name));
    // Fits the one listen on its connection, and runs it.
    const fits = await post(foundUrl, '{"id":"f_6","Stage":"Won","Kind":"Lost","note":"n"}');
    assert.equal(fits.status, 202, fits.body);
    // Fits the Refund listen and not the Found one: only refunded runs.
    const one = await post(pairUrl, '{"refund":"re_1"}');
    assert.equal(one.status, 202, one.body);
    assert.deepEqual(companies(dir), ['found f_6: Won', 'refund re_1'], serving.lines.join('\n'));

    // A misfit says why, once, naming the listen, the node and the field; a
    // delivery another listen took says nothing of the listen it does not fit.
    await serving.waitFor(/arrivals:refunded completed/);
    for (const misfit of MISFITS) {
      await serving.waitFor(new RegExp(misfit.says.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')));
      const said = serving.lines.filter((line) => line.includes(' is not a Found ') && line.includes(misfit.says));
      assert.equal(said.length, 1, `${misfit.name}:\n${serving.lines.join('\n')}`);
      assert.match(said[0]!, /arrivals:found: the arrival .* on Requests is not a Found \(/, said[0]);
    }
    assert.equal(serving.lines.filter((line) => line.includes('is not a ') && !MISFITS.some((misfit) => line.includes(misfit.says))).length, 0, serving.lines.join('\n'));
  } finally {
    await serving.stop();
  }

  const deliveries = json<{ deliveries: DeliveryDoc[] }>(dir, 'deliveries').deliveries;
  assert.equal(deliveries.length, MISFITS.length + 3, JSON.stringify(deliveries));
  const none = keptAs(answers[0]!, deliveries.find((delivery) => delivery.subscriptionId === 'IdleHook'));
  assert.deepEqual(none.kept.runs, []);
  const misfitDeliveries = deliveries.filter((delivery) => delivery.subscriptionId === 'FoundHook' && delivery.runs.length === 0);
  assert.equal(misfitDeliveries.length, MISFITS.length, JSON.stringify(deliveries));
  misfitDeliveries.forEach((delivery, i) => assert.deepEqual(keptAs(answers[i + 1]!, delivery), none, JSON.stringify(delivery)));

  // Each keeps its request, as the idle one does.
  const request = (id: string) => {
    const shown = lf(dir, 'deliveries', 'show', id, '--request');
    assert.equal(shown.code, 0, shown.out);
    return JSON.parse(Buffer.from((JSON.parse(shown.out) as { delivery: { request: { body: string } } }).delivery.request.body, 'base64').toString('utf8')) as { id: string };
  };
  assert.equal(request(deliveries.find((delivery) => delivery.subscriptionId === 'IdleHook')!.id).id, 'f_1');
  assert.deepEqual(misfitDeliveries.map((delivery) => request(delivery.id).id).sort(), ['f_2', 'f_3', 'f_4', 'f_5']);
});

/** A module polled for pages of untyped posts: its root `Posts` and `Pairs`
 *  are polled every second, with a cursor; `Others` is a root edge it reports
 *  on in a page of `Posts`, polled for no listen. `page.json` is what it
 *  holds: each item an arrival on its edge, listed once its `at` passes the
 *  cursor. */
const PAGES_MODULE = `const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const { defineModule } = require(${JSON.stringify(join(REPO, 'packages/module-kit/define.ts'))});
const held = () => JSON.parse(readFileSync(join(__dirname, 'page.json'), 'utf8'));
const root = (typeId, collectionName) => ({ typeId, displayName: typeId, collectionName, readable: false, writable: false, listenable: true, delivery: 'polled', pollEverySeconds: 1, cursor: true });
module.exports = defineModule({
  kind: 'adapter',
  name: 'pages',
  credentials: [],
  protocolMinor: 6,
  manifest: { adapterType: 'pages', displayName: 'Pages', supportedTriggers: ['poll'], methods: [] },
  poll: { intervalSeconds: 1 },
  create: () => ({
    adapterType: 'pages',
    supportedTriggers: ['poll'],
    runtimeCapabilities: () => ({ traversal: { incoming: false, edgeProperties: false }, resources: false }),
    listEntryPoints: async () => [root('Post', 'Posts'), root('Pair', 'Pairs'), root('Other', 'Others')],
    describe: async () => null,
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => null,
    getRelated: async () => [],
    createRecord: async () => { throw new Error('read-only'); },
    updateRecord: async () => { throw new Error('read-only'); },
    deleteRecord: async () => { throw new Error('read-only'); },
    poll: async ({ edge, cursor }) => {
      const since = typeof cursor === 'number' ? cursor : 0;
      const items = held().filter((item) => item.at > since && (item.edge === edge || (edge === 'Posts' && item.edge === 'Others')));
      return {
        arrivals: items.map((item) => ({ edge: item.edge, identity: item.identity, landing: { recordType: item.edge.slice(0, -1), fields: item.fields } })),
        cursor: held().reduce((high, item) => Math.max(high, item.at), since),
      };
    },
  }),
});
`;

const POLLED = `import { acme_crm, pages } from adapters
import { acme } from credentials

crm = connect acme_crm using acme
p = connect pages

type S = <crm-[:Company]->.Stage>

node Found {
  id: <text>
  Stage: <S>
}

node Refund {
  refund: <text>
}

function found(f: <Found>) {
  write crm-[:Company]-> { Name: "found \${f.id}: \${f.Stage}" }
}

function refunded(r: <Refund>) {
  write crm-[:Company]-> { Name: "refund \${r.refund}" }
}

listen to p-[:Posts]-><Found> fire found
listen to p-[:Pairs]-><Found> fire found
listen to p-[:Pairs]-><Refund> fire refunded
`;

type Item = { edge: string; identity: string; at: number; fields: Record<string, unknown> };

test("listen-fire drain: a polled arrival that fits no listen's stated node is kept and run as one no listen is written for, and says why", () => {
  const dir = project();
  withCompanyStage(dir);
  rmSync(join(dir, 'movements/companies.mvt'));
  mkdirSync(join(dir, 'externals/pages'));
  writeFileSync(join(dir, 'externals/pages/lf-external.yaml'), 'name: pages\nmodule: ./pages.ts\n');
  writeFileSync(join(dir, 'externals/pages/pages.ts'), PAGES_MODULE);
  writeFileSync(join(dir, 'movements/polled.mvt'), POLLED);
  const page = (items: Item[]) => writeFileSync(join(dir, 'externals/pages/page.json'), JSON.stringify(items));
  const drain = (aheadMs: number) => {
    const run = spawnSync(...lfCommand(['drain', '--until-idle']), { cwd: dir, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1', LF_CLOCK_AHEAD_MS: String(aheadMs) } });
    assert.equal(run.status, 0, `${run.stdout}${run.stderr}`);
    return `${run.stdout}${run.stderr}`;
  };
  const kept = () => ({ deliveries: json<{ deliveries: DeliveryDoc[] }>(dir, 'deliveries').deliveries, runs: json<{ runs: unknown[] }>(dir, 'runs').runs });
  const check = lf(dir, 'check');
  assert.equal(check.code, 0, check.out);
  page([]);
  assert.match(drain(0), /armed; it fires on changes from now/);

  // No listen is written for an arrival on Others.
  const none: Item = { edge: 'Others', identity: 'o_1', at: 1, fields: { id: 'o_1', Stage: 'Pending' } };
  page([none]);
  const quiet = drain(2_000);
  const nothing = kept();
  assert.deepEqual(nothing.runs, [], quiet);

  const misfits: Array<{ item: Item; says: string }> = [
    { item: { edge: 'Posts', identity: 'p_2', at: 2, fields: { id: 'p_2', Stage: 'Pending' } }, says: '`Stage` is text, not one of "Won", "Lost"' },
    { item: { edge: 'Posts', identity: 'p_3', at: 3, fields: { id: 3, Stage: 'Won' } }, says: '`id` is a number, not text' },
    { item: { edge: 'Posts', identity: 'p_4', at: 4, fields: { Stage: 'Won' } }, says: '`id` is missing' },
  ];
  page([none, ...misfits.map(({ item }) => item)]);
  const said = drain(4_000);
  assert.deepEqual(kept(), nothing, `a misfit keeps what an arrival no listen is written for keeps:\n${said}`);
  for (const { item, says } of misfits) {
    const lines = said.split('\n').filter((line) => line.includes(`polled:found: the arrival ${item.identity} on Posts is not a Found (`) && line.includes(says));
    assert.equal(lines.length, 1, said);
  }

  // One fits Posts' listen; one fits the Refund listen on Pairs and not the Found one.
  page([
    none,
    ...misfits.map(({ item }) => item),
    { edge: 'Posts', identity: 'p_5', at: 5, fields: { id: 'p_5', Stage: 'Won' } },
    { edge: 'Pairs', identity: 'r_1', at: 6, fields: { refund: 're_1' } },
  ]);
  const ran = drain(6_000);
  assert.deepEqual(companies(dir).sort(), ['found p_5: Won', 'refund re_1'], ran);
  assert.equal(ran.split('\n').filter((line) => line.includes(' is not a ')).length, 0, ran);
});
