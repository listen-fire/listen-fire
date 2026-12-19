// A list of records as a type, through the real path: `check`, `run --event`,
// a wait and `resume`, a fire under `serve`, and a fire whose list no longer
// fits the function it names (the program is edited while the run is parked).

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { companies, crmCompanies, externalPort, lf, project, served } from './example';

const MAIN = 'list_of_records.mvt';
const FIRE = 'list_of_records_fire.mvt';

function edit(dir: string, file: string, from: string, to: string): void {
  const path = join(dir, 'movements', file);
  const before = readFileSync(path, 'utf8');
  assert.ok(before.includes(from), `${file} does not hold: ${from}`);
  writeFileSync(path, before.replace(from, to));
}

function lineOf(dir: string, file: string, text: string): number {
  return readFileSync(join(dir, 'movements', file), 'utf8').split('\n').findIndex((line) => line.includes(text)) + 1;
}

test('listen-fire check takes a list of records written in place, by a type name and by a node', () => {
  const dir = project('list_of_records');
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, / 0 error\(s\)/);
});

test('a wrong field read off a member of a list parameter is the ordinary checker error, at its line', () => {
  for (const [written, read] of [
    ['<crm-[:Company]->[]>', 'names(cs: <crm-[:Company]->[]>)'],
    ['<Co[]>', 'many(cs: <Co[]>)'],
    ['<Label[]>', 'labels(ls: <Label[]>)'],
  ] as const) {
    const dir = project('list_of_records');
    const bodyText = written === '<Label[]>' ? '(l) => l.Name' : written === '<Co[]>' ? 'return count(cs)' : '(c) => c.Name';
    const wrong = written === '<Co[]>' ? 'return count(map(cs, (c) => c.Nmae))' : bodyText.replace('Name', 'Nmae');
    edit(dir, MAIN, bodyText, wrong);
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 1, `${read}: ${checked.out}`);
    const line = lineOf(dir, MAIN, 'Nmae');
    assert.match(checked.out, new RegExp(`${MAIN}:${line}:\\d+ error MOV_UNKNOWN_PROPERTY `), `${read}: ${checked.out}`);
  }
});

test('a list of records crosses a call, and survives a wait and a resume', () => {
  const dir = project('list_of_records');
  const run = lf(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /list_of_records:welcome parked — 1 write\(s\)/);
  assert.deepEqual(companies(dir), ['list Vireo Robotics,Vireo Robotics many 1 labels a+b absent 1 empty 0 walked 0']);
  const runId = /^run (\S+) /m.exec(run.out)?.[1] ?? '';
  const resumed = lf(dir, 'resume', runId);
  assert.equal(resumed.code, 0, resumed.out);
  assert.match(resumed.out, /list_of_records:welcome completed/);
  assert.equal(companies(dir).at(-1), 'after Vireo Robotics,Vireo Robotics');
  const shown = JSON.parse(lf(dir, 'runs', 'show', runId, '--json').out) as { run: { status: string; writes: number } };
  assert.equal(shown.run.status, 'completed');
  assert.equal(shown.run.writes, 2);
});

test('a fired list of records starts the fired run, which reads each record live', async () => {
  const dir = project('list_of_records_fire');
  const serving = await served(dir);
  try {
    const crm = `http://127.0.0.1:${externalPort(dir)}`;
    const posted = await fetch(`${crm}/dev/companies`, { method: 'POST', body: JSON.stringify({ Name: 'Osprey' }) });
    assert.equal(posted.status, 200, await posted.text());
    await serving.waitFor(/ list_of_records_fire:decide \(fired by \S+\) completed/);
    assert.deepEqual(crmCompanies(dir).map((c) => c.fields.Name).sort(), ['Osprey', 'fired Osprey,Osprey']);
  } finally {
    await serving.stop();
  }
});

test('a fired list holding a record of another kind than the function now takes is refused, by item', () => {
  const dir = project('list_of_records_fire');
  edit(dir, FIRE, '  fire decide(', '  await sleep(1h)\n  fire decide(');
  assert.equal(lf(dir, 'check').code, 0);
  const run = lf(dir, 'run', '--event', 'events/company_created.json');
  assert.match(run.out, /list_of_records_fire:welcome parked/);
  const runId = /^run (\S+) /m.exec(run.out)?.[1] ?? '';
  // The function the parked run will fire is changed to take notes, and the call
  // site to hand it none, so the edited text checks; the parked run still holds companies.
  edit(dir, FIRE, 'cs: <crm-[:Company]->[]>', 'cs: <crm-[:Note]->[]>');
  edit(dir, FIRE, 'c.Name', 'c.Text');
  edit(dir, FIRE, 'fire decide([company, company])', 'fire decide([])');
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, /MOV_WAITING_FIRE .*takes `Note\[\]`|it takes `Note\[\]`/);
  const resumed = lf(dir, 'resume', runId);
  assert.match(resumed.out, /list_of_records_fire:welcome failed/);
  assert.match(resumed.out, /MOVENG_FIRE_MISFIT: decide's parameter `cs`, item 0, takes a Note record of `crm`, and a Company record arrived/);
  const shown = JSON.parse(lf(dir, 'runs', 'show', runId, '--json').out) as { run: { status: string; error: string } };
  assert.equal(shown.run.status, 'failed');
  assert.match(shown.run.error, /item 0, takes a Note record of `crm`, and a Company record arrived/);
});
