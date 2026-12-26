// A listen's stated node through the real tool, its `Stage` a choice
// borrowed off the CRM's companies: an event whose `Stage` is one of the
// choices runs the listen, and `listen-fire runs show` holds the value.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { companies, lf, lfCommand, project, served } from './example';
import { lf as lfAsked, ok } from './interactive';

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

function refunded(r: <Refund>) {
  write crm-[:Company]-> { Name: "refund \${r.refund}" }
}

listen to found_hook-[:Requests]-><Found> fire found
listen to pair-[:Requests]-><Found> fire found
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
