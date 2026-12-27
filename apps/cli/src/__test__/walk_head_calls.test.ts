// A call in a walk's WHERE or ORDER BY, through the real tool: `listen-fire
// check`, `run`, `resume` and `runs show` over a fake CRM whose `Deals` have a
// `Name` and an `Amount` (deals_module). A plugin there is called one record at
// a time and kept as a call, so a comeback after the run's cost cap pays for
// no call that finished; a function named in camel case is found by its name.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { appendFileSync, copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

import { lf, project } from './example';

process.env.LF_INSTALL_RECORDS_DIR ??= mkdtempSync(join(tmpdir(), 'lf-walk-head-records-'));

function dealsProject(program: string): string {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  const folder = join(dir, 'externals/crm');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, 'deals_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: crm\nkind: adapter\ncommand: [node, serve.mjs]\n');
  writeFileSync(join(dir, 'movements/heads.mvt'), program);
  return dir;
}

function runId(out: string): string {
  const id = /^run (\S+) /m.exec(out)?.[1];
  assert.ok(id !== undefined, out);
  return id;
}

function returned(dir: string, id: string): unknown {
  const shown = lf(dir, 'runs', 'show', id, '--json');
  assert.equal(shown.code, 0, shown.out);
  const run = (JSON.parse(shown.out) as { run: { status: string; returned: { value: unknown } } }).run;
  assert.equal(run.status, 'completed', shown.out);
  return run.returned.value;
}

const BY_PLUGIN = `import { \`@acme/counter\` as counter } from plugins
crm = connect #crm

function heads(run: <manual-[:Invocations]->>) {
  ordered = crm-[d:Deals ORDER BY counter.shout(d.Name) DESC]-> {
    return d.Name
  }
  return ordered
}

listen to manual-[:Invocations]-> fire heads
`;

function asked(dir: string): string[] {
  const file = join(dir, 'externals/counter/asked.jsonl');
  if (!existsSync(file)) return [];
  return readFileSync(file, 'utf8')
    .split('\n')
    .filter((line) => line !== '')
    .map((line): string => {
      const name: unknown = JSON.parse(line);
      assert.equal(typeof name, 'string');
      return String(name);
    });
}

function withCounter(program: string): string {
  const dir = dealsProject(program);
  cpSync(resolve(__dirname, 'walk_head_plugin_module'), join(dir, 'externals/counter'), { recursive: true });
  return dir;
}

test("a plugin in a walk's ORDER BY is called once for each record in all, across a pause at the cost cap and a comeback", () => {
  const dir = withCounter(BY_PLUGIN);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  appendFileSync(join(dir, 'lf.yaml'), '\nmaxRunCostUsd: 2\n');

  const ran = lf(dir, 'run', 'heads');
  assert.equal(ran.code, 0, ran.out);
  assert.match(ran.out, /heads parked/, ran.out);
  assert.deepEqual(asked(dir), ['Vireo', 'Kestrel'], 'the run paused at its cap, after the two calls the cap paid for');

  const id = runId(ran.out);
  const resumed = lf(dir, 'resume', id);
  assert.equal(resumed.code, 0, resumed.out);
  assert.match(resumed.out, /heads completed/, resumed.out);
  assert.deepEqual(asked(dir), ['Vireo', 'Kestrel', 'Osprey'], 'the comeback called the one record no call had finished for');
  assert.deepEqual(returned(dir, id), ['Vireo', 'Osprey', 'Kestrel']);
});

const BY_CAMEL_CASE = `crm = connect #crm

function scoreOf(d: <crm-[:Deals]->>) {
  return d.Amount * 2
}

function heads(run: <manual-[:Invocations]->>) {
  ordered = crm-[d:Deals WHERE scoreOf(d) > 4 ORDER BY scoreOf(d) DESC]-> {
    return d.Name
  }
  return ordered
}

listen to manual-[:Invocations]-> fire heads
`;

// The lowering folds a call's name to lower case: the check and the engine each find the function by the name it folds from.
test("a function named in camel case is called in a walk's WHERE and ORDER BY", () => {
  const dir = dealsProject(BY_CAMEL_CASE);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const ran = lf(dir, 'run', 'heads');
  assert.equal(ran.code, 0, ran.out);
  assert.deepEqual(returned(dir, runId(ran.out)), ['Osprey', 'Kestrel']);
});

