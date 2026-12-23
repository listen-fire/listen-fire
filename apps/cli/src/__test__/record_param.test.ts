// A plugin that takes ONE record as its input (`convert`, in the team module of
// pure_filter_module): a call hands it one record, the checker holds that
// record's members to their types as it would for a function's record
// parameter, a member the declaration marks optional may be left out, and the
// module's handler receives the record under the input's name.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { stringify } from 'yaml';
import { companies, lf, project } from './example';

const REPO = resolve(__dirname, '../../../..');
const MODULE_KIT = join(REPO, 'packages/module-kit');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');

const DAY = 'date: Date.today("UTC")';

function convertProject(call: string, before = ''): string {
  const dir = project();
  const team = join(dir, 'externals/team');
  mkdirSync(team, { recursive: true });
  copyFileSync(resolve(__dirname, 'pure_filter_module/team.ts'), join(team, 'team.ts'));
  writeFileSync(join(team, 'lf-external.yaml'), stringify({ name: 'team', kind: 'plugin', module: './team.ts', env: { LF_TEST_MODULE_KIT: MODULE_KIT } }));
  writeFileSync(join(team, 'members.json'), '[]');
  rmSync(join(dir, 'movements'), { recursive: true });
  mkdirSync(join(dir, 'movements'));
  writeFileSync(
    join(dir, 'movements/convert.mvt'),
    `import { \`@lf-platform/team\` as team } from plugins
import { acme_crm } from adapters
import { acme } from credentials

crm = connect acme_crm using acme

function made(company: <crm-[:Company]->>) {
${before}  write crm-[:Company]-> { Name: ${call} }
}

listen to crm-[:Company]-> fire made
`,
  );
  return dir;
}

const errorsOf = (call: string, before = ''): string => {
  const checked = lf(convertProject(call, before), 'check');
  return checked.code === 0 ? '' : checked.out;
};

test('a call with every member checks clean, and so does one without the optional member', () => {
  assert.equal(errorsOf(`team.convert({ amount: 100, base: "PLN", target: "USD", ${DAY}, note: "x" })`), '');
  assert.equal(errorsOf(`team.convert({ amount: 100, base: "PLN", target: "USD", ${DAY} })`), '');
});

test('a member of the wrong type is named, as it is for a function', () => {
  const out = errorsOf(`team.convert({ amount: "PLN", base: "PLN", target: "USD", ${DAY} })`);
  assert.match(out, /MOV_CALL_ARG_TYPE 'team\.convert' expects \{ amount: number, /, out);
  assert.match(out, /its key 'amount' takes number, but the value given for it is text/, out);
});

test('a required member left out is named', () => {
  const out = errorsOf(`team.convert({ amount: 100, base: "PLN", ${DAY} })`);
  assert.match(out, /MOV_CALL_ARG_TYPE/, out);
  assert.match(out, /is missing the key 'target'/, out);
});

test('the module receives the record under the input name, and its answer reaches the program', () => {
  const dir = convertProject(`team.convert({ amount: 100, base: "PLN", target: "USD", ${DAY} })`);
  const run = lf(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.deepEqual(companies(dir), ['converted'], run.out);
  const received = readFileSync(join(dir, 'externals/team/asked.jsonl'), 'utf8')
    .trim()
    .split('\n')
    .map((line) => JSON.parse(line) as { convert?: unknown })
    .filter((line) => line.convert !== undefined);
  assert.equal(received.length, 1);
  const handed = received[0]!.convert as { input: { date: unknown } };
  assert.deepEqual(Object.keys(handed), ['input']);
  assert.deepEqual({ ...handed.input, date: typeof handed.input.date }, { amount: 100, base: 'PLN', target: 'USD', date: typeof handed.input.date });
  assert.match(String(handed.input.date), /^\d{4}-\d{2}-\d{2}/);
});

test('a member the record does not have is named, with the nearest one it does', () => {
  const out = errorsOf(`team.convert({ amount: 100, base: "PLN", target: "USD", ${DAY}, notes: "x" })`);
  assert.match(out, /MOV_CALL_ARG_TYPE 'team\.convert' expects \{ amount: number, /, out);
  assert.match(out, /has no key 'notes' — did you mean 'note'\?/, out);
});

const TALLY = 'team.tally({ lines: xs, tag: "a" })';

test('a list of records keeps its members: a right list is clean, a wrong member inside it is named', () => {
  assert.equal(errorsOf(TALLY, '  xs = [{ sku: "a", qty: 1 }]\n'), '');
  const out = errorsOf(TALLY, '  xs = [{ sku: "a", qty: "x" }]\n');
  assert.match(out, /MOV_CALL_ARG_TYPE 'team\.tally' expects \{ lines: \{ sku: text, qty: number \}\[\], /, out);
  assert.match(out, /its key 'lines' takes \{ sku: text, qty: number \}\[\], but the value given for it is \[\{ sku: text, qty: text \}\]/, out);
});

test('a member of more than one type takes either, may be left out, and a third type is named', () => {
  const before = '  xs = [{ sku: "a", qty: 1 }]\n';
  assert.equal(errorsOf('team.tally({ lines: xs, tag: 1 })', before), '');
  assert.equal(errorsOf('team.tally({ lines: xs })', before), '');
  const out = errorsOf('team.tally({ lines: xs, tag: true })', before);
  assert.match(out, /its key 'tag' takes number \| text, but the value given for it is boolean/, out);
});

const handedTo = (dir: string): Array<{ members: string[]; convert?: unknown }> =>
  readFileSync(join(dir, 'externals/team/asked.jsonl'), 'utf8')
    .trim()
    .split('\n')
    .map((line) => JSON.parse(line) as { convert?: unknown; members: string[] })
    .filter((line) => line.convert !== undefined);

test('a member left out reaches the handler as an absent key, and one given as itself', () => {
  const without = convertProject(`team.convert({ amount: 100, base: "PLN", target: "USD", ${DAY} })`);
  assert.equal(lf(without, 'run', '--event', 'events/company_created.json').code, 0);
  assert.deepEqual(handedTo(without)[0]!.members.sort(), ['amount', 'base', 'date', 'target']);
  const given = convertProject(`team.convert({ amount: 100, base: "PLN", target: "USD", ${DAY}, note: "x" })`);
  assert.equal(lf(given, 'run', '--event', 'events/company_created.json').code, 0);
  assert.deepEqual(handedTo(given)[0]!.members.sort(), ['amount', 'base', 'date', 'note', 'target']);
});

test('a member given as null reaches the handler as a key holding null', () => {
  const dir = convertProject(`team.convert({ amount: 100, base: "PLN", target: "USD", ${DAY}, note: null })`);
  assert.equal(lf(dir, 'run', '--event', 'events/company_created.json').code, 0);
  const handed = handedTo(dir)[0]!;
  assert.deepEqual(handed.members.sort(), ['amount', 'base', 'date', 'note', 'target']);
  assert.equal((handed.convert as { input: { note: unknown } }).input.note, null);
});
