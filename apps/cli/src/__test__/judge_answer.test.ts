// A write whose identity is a fuzzy key, with several near candidates, is the
// judge's to decide. Driven through the real binary (check, run, runs show)
// against a companies module answering two near names (judge_module/
// companies.ts) and the test judge module (judge_module/serve.ts), which
// receives the question exactly as a judge module does.

import assert from 'node:assert/strict';
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { test } from 'node:test';
import { stringify } from 'yaml';

import { lf, project } from './example';
import { withJudgeModule } from './judge_module/project';

const REPO = resolve(__dirname, '../../../..');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');
const MODULE_KIT = join(REPO, 'packages/module-kit');

/** The example project with the companies module and one program, `add`, writing the company "Acme". */
function companiesProject(env: Record<string, string> = {}): string {
  const dir = project();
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
      env: { LF_TEST_MODULE_KIT: MODULE_KIT, LF_TEST_COMPANIES_STATE: join(dir, 'companies-state.json'), LF_TEST_COMPANIES_CALLS: join(dir, 'companies-calls.log'), ...env },
    }),
  );
  writeFileSync(
    join(dir, 'movements/add.mvt'),
    `import { companies } from adapters

co = connect companies

function add(run: <manual-[:Invocations]->>) {
  company = write co-[:Companies]-> { Name: "Acme", Domain: "acme.example" }
  return company.Name
}

listen to manual-[:Invocations]-> fire add
`,
  );
  return dir;
}

interface Call {
  method: string;
  externalId: string;
  fields: Record<string, unknown>;
}

const calls = (dir: string): Array<[string, string]> => {
  const file = join(dir, 'companies-calls.log');
  return existsSync(file)
    ? readFileSync(file, 'utf8')
        .split('\n')
        .filter((line) => line !== '')
        .map((line) => JSON.parse(line) as Call)
        .map((call) => [call.method, call.externalId])
    : [];
};

/** The program checked clean and run; what it printed and its run's id. */
function ran(dir: string): { out: string; runId: string } {
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const run = lf(dir, 'run', 'add', '--json');
  assert.equal(run.code, 0, run.out);
  const doc = JSON.parse(run.out) as { runs: Array<{ runId: string; status: string }> };
  assert.equal(doc.runs[0]!.status, 'completed', run.out);
  return { out: run.out, runId: doc.runs[0]!.runId };
}

test("the judge's pick is the record written: candidate 0 is updated and nothing is created", () => {
  const dir = companiesProject();
  const asked = withJudgeModule(dir, 0);
  const { runId } = ran(dir);
  assert.deepEqual(calls(dir), [['updateRecord', 'co-1']]);
  const [question, ...more] = asked();
  assert.deepEqual(more, []);
  assert.equal(question!.recordType, 'Company');
  assert.deepEqual(question!.asserted, { Name: 'Acme', Domain: 'acme.example' });
  assert.deepEqual(
    question!.candidates.map((c) => [c.externalId, c.data]),
    [
      ['co-1', { Name: 'Acme Holdings', Domain: 'acme-holdings.example' }],
      ['co-2', { Name: 'Acme Industries', Domain: 'acme.example' }],
    ],
  );
  assert.deepEqual(question!.constraints, { any: [{ all: [{ field: 'Name', fuzzy: true }] }] });
  const shown = lf(dir, 'runs', 'show', runId);
  assert.equal(shown.code, 0, shown.out);
  assert.doesNotMatch(shown.out, /judge unavailable/);
});

test('the judge picks none: the company is created, and no note says the judge was unavailable', () => {
  const dir = companiesProject();
  const asked = withJudgeModule(dir, { index: null });
  const { runId } = ran(dir);
  const [question, ...more] = asked();
  assert.deepEqual(more, []);
  assert.deepEqual(question!.asserted, { Name: 'Acme', Domain: 'acme.example' });
  assert.deepEqual(
    question!.candidates.map((c) => c.externalId),
    ['co-1', 'co-2'],
  );
  assert.deepEqual(question!.constraints, { any: [{ all: [{ field: 'Name', fuzzy: true }] }] });
  assert.deepEqual(calls(dir), [['createRecord', 'co-3']]);
  const shown = lf(dir, 'runs', 'show', runId);
  assert.equal(shown.code, 0, shown.out);
  assert.match(shown.out, /create companies Company co-3: /);
  assert.doesNotMatch(shown.out, /judge unavailable|created rather than merged/);
});

test('a candidate the module marks exact is taken without the judge, and the same write unmarked asks it', () => {
  const marked = companiesProject({ LF_TEST_COMPANIES_EXACT: 'true' });
  const asked = withJudgeModule(marked, 0);
  const { runId } = ran(marked);
  assert.deepEqual(asked(), [], 'the judge was not asked');
  assert.deepEqual(calls(marked), [['updateRecord', 'co-2']]);
  const shown = lf(marked, 'runs', 'show', runId);
  assert.equal(shown.code, 0, shown.out);
  assert.doesNotMatch(shown.out, /judge unavailable/);

  const unmarked = companiesProject();
  const askedUnmarked = withJudgeModule(unmarked, 0);
  ran(unmarked);
  assert.equal(askedUnmarked().length, 1, 'without the mark the judge is asked');
  assert.deepEqual(calls(unmarked), [['updateRecord', 'co-1']]);
});

test('a candidate marked not exact is never taken without the judge', () => {
  const dir = companiesProject({ LF_TEST_COMPANIES_EXACT: 'false' });
  const asked = withJudgeModule(dir, { index: null });
  ran(dir);
  assert.equal(asked().length, 1);
  assert.deepEqual(calls(dir), [['createRecord', 'co-3']]);
});

test('an exact that is no boolean fails the run by name', () => {
  const dir = companiesProject({ LF_TEST_COMPANIES_EXACT: '"yes"' });
  const asked = withJudgeModule(dir, 0);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const run = lf(dir, 'run', 'add', '--json');
  assert.notEqual(run.code, 0, run.out);
  assert.match(run.out, /Remote adapter \\"companies\\" returned an unexpected shape from \\"resolveEntity\\"[^"]*expected boolean, received string at candidates\.1\.exact/);
  assert.deepEqual(asked(), []);
  assert.deepEqual(calls(dir), []);
});

/** The one write's line in `runs show`, and its note in the run's record. */
function shownWrite(dir: string, runId: string): { line: string; note: unknown } {
  const shown = lf(dir, 'runs', 'show', runId);
  assert.equal(shown.code, 0, shown.out);
  const line = shown.out.split('\n').find((l) => l.includes('create companies Company co-3'));
  assert.ok(line !== undefined, shown.out);
  const json = lf(dir, 'runs', 'show', runId, '--json');
  assert.equal(json.code, 0, json.out);
  const doc = JSON.parse(json.out) as { run: { writeRecords: Array<{ note?: unknown }> } };
  assert.equal(doc.run.writeRecords.length, 1, json.out);
  return { line, note: doc.run.writeRecords[0]!.note };
}

test('a judge that answers a candidate it was not offered could not say: the company is created, and the note says so', () => {
  const dir = companiesProject();
  const asked = withJudgeModule(dir, 7);
  const { runId } = ran(dir);
  assert.equal(asked()[0]!.candidates.length, 2);
  assert.deepEqual(calls(dir), [['createRecord', 'co-3']]);
  const { line } = shownWrite(dir, runId);
  assert.match(line, /\(judge unavailable: the judge answered candidate 7, which was not offered \(2 were, numbered from 0\); created rather than merged\)$/);
});

for (const [index, shown] of [
  ['0', '"0"'],
  [-1, '-1'],
  [0.5, '0.5'],
] as const) {
  test(`a judge that answers ${shown} as its index could not say: the company is created, and the note says so`, () => {
    const dir = companiesProject();
    withJudgeModule(dir, { index });
    const { runId } = ran(dir);
    assert.deepEqual(calls(dir), [['createRecord', 'co-3']]);
    const { line } = shownWrite(dir, runId);
    const escaped = shown.replace(/[.]/g, '\\.');
    assert.match(line, new RegExp(`\\(judge unavailable: the judge answered ${escaped}, which is not a candidate's number; created rather than merged\\)$`));
  });
}

test("a judge's long error is cut where the engine reads it, and the note keeps its ending", () => {
  const dir = companiesProject();
  withJudgeModule(dir, { fails: `the test judge says ${'x'.repeat(10 * 1024)}` });
  const { runId } = ran(dir);
  assert.deepEqual(calls(dir), [['createRecord', 'co-3']]);
  const { line, note } = shownWrite(dir, runId);
  assert.ok(typeof note === 'string', `the note: ${JSON.stringify(note)?.slice(0, 200)}`);
  assert.match(note, /^judge unavailable: [^\n]*the test judge says x+… \[cut from \d+ bytes\]; created rather than merged$/, note.slice(-200));
  assert.ok(Buffer.byteLength(note) < 2 * 1024, `${Buffer.byteLength(note)} bytes kept`);
  assert.ok(line.length < 1024, `the line runs ${line.length} characters`);
});

test("with no judge installed the company is created, and the run's record says the judge was unavailable", () => {
  const dir = companiesProject();
  const { runId } = ran(dir);
  assert.deepEqual(calls(dir), [['createRecord', 'co-3']]);
  const shown = lf(dir, 'runs', 'show', runId);
  assert.equal(shown.code, 0, shown.out);
  assert.match(shown.out, /judge unavailable: listen-fire's judge \(judge=@builtin\/none\) declines every question yet[^\n]*; created rather than merged/);
});

test("a judge that fails is unavailable: the company is created, and the run's record says why", () => {
  const dir = companiesProject();
  withJudgeModule(dir, 'fails');
  const { runId } = ran(dir);
  assert.deepEqual(calls(dir), [['createRecord', 'co-3']]);
  const shown = lf(dir, 'runs', 'show', runId);
  assert.equal(shown.code, 0, shown.out);
  assert.match(shown.out, /judge unavailable: [^\n]*the test judge fails every question[^\n]*; created rather than merged/);
});
