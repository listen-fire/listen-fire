// E22: a module served as its own process. A write whose request was sent and not answered within
// `callTimeout` may have been applied: its run is marked, and `runs rerun` asks for --force. A read past
// its limit is not marked, and neither is a write that never reached the module (it was not running).

import assert from 'node:assert/strict';
import { readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { after, test } from 'node:test';

import { lf, project } from './example';

const dirs: string[] = [];
after(() => {
  for (const dir of dirs) rmSync(dir, { recursive: true, force: true });
});

const PROGRAM = `import { acme_crm } from adapters
import { acme } from credentials

crm = connect acme_crm using acme

function add(run: <manual-[:Invocations]->>) {
  write crm-[:Company]-> { Name: "Acme" }
  return 1
}

function look(run: <manual-[:Invocations]->>) {
  made = write crm-[:Company]-> { Name: "Acme" }
  thread = made-[:Comments]->
  return thread
}

listen to manual-[:Invocations]-> fire add
listen to manual-[:Invocations]-> fire look
`;

/** The example project with the program above; its CRM (a process the host starts) sleeps `slowMs` on
 *  `slowMethod`; the call limit is one second. `closesAfter` makes the module stop listening once it has answered that method. */
function servedProject(options: { slowMethod: string; slowMs: number; closesAfter?: string }): string {
  const dir = project();
  dirs.push(dir);
  rmSync(join(dir, 'movements', 'companies.mvt'));
  writeFileSync(join(dir, 'movements', 'program.mvt'), PROGRAM);
  writeFileSync(join(dir, 'lf.yaml'), `${readFileSync(join(dir, 'lf.yaml'), 'utf8')}callTimeout: 1\n`);
  const server = join(dir, 'externals', 'acme_crm', 'server.mjs');
  const source = readFileSync(server, 'utf8');
  const hook = 'const handler = METHODS[method];';
  assert.ok(source.includes(hook), 'the example server has changed: update the hook');
  writeFileSync(server, source.replace(hook, `${hook}\n      if (method === ${JSON.stringify(options.slowMethod)}) await new Promise((done) => setTimeout(done, ${options.slowMs}));`));
  if (options.closesAfter !== undefined) {
    const answering = 'send(res, 200, { ok: true, result: await handler(params ?? {}, { budget }) });';
    const patched = readFileSync(server, 'utf8');
    assert.ok(patched.includes(answering), 'the example server has changed: update the hook');
    writeFileSync(server, patched.replace(answering, `${answering}\n      if (method === ${JSON.stringify(options.closesAfter)}) server.close();`));
  }
  return dir;
}

function failedRun(dir: string, fn: string): { runId: string; shown: string } {
  const ran = lf(dir, 'run', fn, '--json');
  const line = ran.out.split('\n').find((text) => text.startsWith('{"ok"'));
  assert.ok(line !== undefined, `run printed no JSON document:\n${ran.out}`);
  const doc = JSON.parse(line) as { runs: Array<{ runId: string; status: string }> };
  const [first] = doc.runs;
  assert.ok(first !== undefined, ran.out);
  assert.equal(first.status, 'failed', ran.out);
  return { runId: first.runId, shown: lf(dir, 'runs', 'show', first.runId, '--json').out };
}

test('a write sent to a served module and not answered within callTimeout may have been applied: its run is marked, and a rerun needs --force', () => {
  const dir = servedProject({ slowMethod: 'createRecord', slowMs: 4_000 });
  const { runId, shown } = failedRun(dir, 'add');
  assert.match(shown, /did not answer \\"createRecord\\" within 1s/);
  assert.match(shown, /"writeFailed":\s*"mayHaveApplied"/, shown);
  const refused = lf(dir, 'runs', 'rerun', runId).out;
  console.log(`runs rerun: ${refused}`);
  assert.match(refused, /failed on a write that may have been applied, which a rerun from the start may make again/);
  assert.match(refused, /--force/);
  const forced = lf(dir, 'runs', 'rerun', runId, '--force').out;
  console.log(`runs rerun --force: ${forced}`);
  assert.match(forced, /attempt 2/);
});

test('a read past callTimeout is not marked', () => {
  const dir = servedProject({ slowMethod: 'getRelated', slowMs: 4_000 });
  const { shown } = failedRun(dir, 'look');
  assert.match(shown, /did not answer \\"getRelated\\" within 1s/);
  assert.doesNotMatch(shown, /mayHaveApplied/, shown);
});

test('a write to a served module that stopped listening is not marked', () => {
  const dir = servedProject({ slowMethod: 'none', slowMs: 0, closesAfter: 'resolveEntity' });
  const { runId, shown } = failedRun(dir, 'add');
  assert.doesNotMatch(shown, /mayHaveApplied/, shown);
  const again = lf(dir, 'runs', 'rerun', runId).out;
  console.log(`runs rerun: ${again}`);
  assert.doesNotMatch(again, /may have been applied/);
});
