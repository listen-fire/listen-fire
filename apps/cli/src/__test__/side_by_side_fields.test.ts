// Arms side by side that each read the same record's field and pass it on: every call the engine makes is
// served whole, however many arms there are.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { companies, lf, lfCommand, project } from './example';

function withGreeter(dir: string, body: string[]): void {
  rmSync(join(dir, 'movements/companies.mvt'));
  mkdirSync(join(dir, 'externals/greeter'));
  writeFileSync(join(dir, 'externals/greeter/lf-external.yaml'), 'name: greeter\nkind: plugin\nmodule: ./greeter.ts\n');
  writeFileSync(
    join(dir, 'externals/greeter/greeter.ts'),
    `module.exports = {
  kind: 'plugin',
  name: '@acme/greeter',
  credentials: [],
  plugins: [{
    priced: false,
    signature: {
      name: 'greet',
      description: 'A welcome line for a company.',
      params: [{ name: 'name', type: { kind: 'string' }, required: true }],
      dataDependency: 'none',
      additions: {},
      effects: {},
      output: { kind: 'value', type: { kind: 'string' } },
    },
  }],
  create: () => ({
    invokePlugin: async ({ config }: { config: Record<string, unknown> }) => ({ text: 'Welcome, ' + String(config.name) }),
  }),
};
`,
  );
  writeFileSync(
    join(dir, 'movements/greeted.mvt'),
    [
      'import { acme_crm } from adapters',
      'import { `@acme/greeter` as greeter } from plugins',
      'import { acme } from credentials',
      '',
      'crm = connect acme_crm using acme',
      '',
      'function greet_it(company: <crm-[:Company]->>) {',
      ...body,
      '}',
      '',
      'listen to crm-[:Company]-> fire greet_it',
      '',
    ].join('\n'),
  );
}

// `combinator` over one arm per entry of `returns`, each arm returning that expression; the run writes the
// first arm's answer.
function arms(combinator: string, returns: string[], preamble: string[] = []): string[] {
  return [
    ...preamble,
    `  both = ${combinator}(${returns.map((value) => `() => {\n    return ${value}\n  }`).join(', ')})`,
    `  write crm-[:Company]-> { Name: ${combinator === 'race' ? 'Text.join(both, "")' : 'both[0]'} }`,
  ];
}

const QUICK = 'greeter.greet("quick")';
const NAMED = 'greeter.greet(company.Name)';

// The first arm's first request (the clock, which times a plugin call) is answered the moment it is served;
// the next two arms each read a field of the same record, the first of them sending the record and the second
// naming it by its number. Every case here sends the record before any call names it.
const CASES: Array<{ name: string; combinator?: string; returns: string[]; first: string }> = [
  { name: 'a quick plugin call, then two plugin calls passing the record\'s field', returns: [QUICK, NAMED, NAMED], first: 'Welcome, quick' },
  { name: 'a quick plugin call, then two arms that only read the record\'s field', returns: [QUICK, 'company.Name', 'company.Name'], first: 'Welcome, quick' },
  { name: 'a quick plugin call, then two arms reading two fields of the same record', returns: [QUICK, 'company.Name', 'company.id'], first: 'Welcome, quick' },
  { name: 'a quick plugin call, then three plugin calls passing the record\'s field', returns: [QUICK, NAMED, NAMED, NAMED], first: 'Welcome, quick' },
  { name: 'a quick plugin call, then two plugin calls passing the record\'s field', combinator: 'race', returns: [QUICK, NAMED, NAMED], first: 'W' },
  { name: 'three plugin calls passing the record\'s field', returns: [NAMED, NAMED, NAMED], first: 'Welcome, Vireo Robotics' },
  { name: 'the quick plugin call second', returns: [NAMED, QUICK, NAMED], first: 'Welcome, Vireo Robotics' },
  { name: 'a quick plugin call, then one plugin call passing the record\'s field', returns: [QUICK, NAMED], first: 'Welcome, quick' },
];

for (const { name, combinator = 'all', returns, first } of CASES) {
  test(`listen-fire run: ${combinator} over ${name} runs clean`, () => {
    const dir = project();
    withGreeter(dir, arms(combinator, returns));
    const run = lf(dir, 'run', '--event', 'events/company_created.json');
    assert.equal(run.code, 0, run.out);
    assert.match(run.out, /greeted:greet_it completed/, run.out);
    assert.ok(companies(dir).some((written) => written.startsWith(first)), `${companies(dir).join(', ')}\n${run.out}`);
  });
}

// A segment after a wait numbers its records from 0 again: the arms past the wait send the record afresh.
test('listen-fire run: past a wait, all over a quick plugin call then two plugin calls passing the record\'s field runs clean', () => {
  const dir = project();
  withGreeter(dir, arms('all', [QUICK, NAMED, NAMED], ['  await sleep(1h)']));
  const run = lf(dir, 'run', '--event', 'events/company_created.json');
  assert.match(run.out, /greeted:greet_it parked/, run.out);
  const runId = /^run (\S+) /m.exec(run.out)?.[1] ?? '';
  const resumed = spawnSync(...lfCommand(['resume', runId]), { cwd: dir, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1', LF_CLOCK_AHEAD_MS: String(2 * 60 * 60_000) } });
  const out = `${resumed.stdout}${resumed.stderr}`;
  assert.equal(resumed.status, 0, out);
  assert.match(out, /greeted:greet_it completed/, out);
  assert.ok(companies(dir).includes('Welcome, quick'), `${companies(dir).join(', ')}\n${out}`);
});
