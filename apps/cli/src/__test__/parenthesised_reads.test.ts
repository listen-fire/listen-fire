// A field read off a parenthesised value, `(value).Name`, means what `t =
// value` then `t.Name` means. Driven through the real binary (check, run,
// runs show) against the deals module (refusals_module/deals.ts): each field
// is read twice, once through a name and once through parentheses, and the
// two answers the run recorded must be equal.

import assert from 'node:assert/strict';
import { copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { test } from 'node:test';
import { stringify } from 'yaml';

import { lf, project } from './example';

const REPO = resolve(__dirname, '../../../..');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');
const MODULE_KIT = join(REPO, 'packages/module-kit');

// A plugin whose answers are a record and json: `owners.ownerOf(name)` and
// `owners.cardOf(name)`. A field read off a call's answer is read as off a
// parenthesised value, so it is compared the same way.
const OWNERS = `const { join } = require('node:path');
const { defineModule } = require(join(process.env.LF_TEST_MODULE_KIT, 'define.ts'));
const plugin = (name, output) => ({
  priced: false,
  signature: { name, description: name, params: [{ name: 'deal', type: { kind: 'string' }, required: true }], dataDependency: 'none', additions: {}, effects: {}, output },
});
module.exports = defineModule({
  kind: 'plugin',
  name: 'owners',
  credentials: [],
  plugins: [
    plugin('owner-of', { kind: 'record', fields: { Name: { type: { kind: 'string' } } } }),
    plugin('card-of', { kind: 'value', type: { kind: 'json' } }),
  ],
  create: () => ({
    invokePlugin: async ({ name, config }) =>
      name === 'owner-of' ? { data: { Name: 'Owner of ' + config.deal } } : { data: { value: { Name: 'Card of ' + config.deal } } },
  }),
});
`;

const PROGRAM = `import { deals } from adapters
import { owners } from plugins

d = connect deals

node Note {
  Body: <text>
}

function close(run: <manual-[:Invocations]->>) {
  d-[deal:Deals WHERE deal.Name == "Vireo"]-> {
    record1 = deal.Name
    paren1 = (deal).Name
    w = write d-[:Requests]-> { Deal: "Vireo", Rule: "x" }
    record2 = w.Deal
    paren2 = (w).Deal
    none = only(d-[n:Deals WHERE n.Name == "Nope"]->)
    some = only(d-[k:Deals WHERE k.Name == "Kestrel"]->)
    absent = none ?? deal
    record3 = absent.Stage
    paren3 = (none ?? deal).Stage
    present = some ?? deal
    record4 = present.Name
    paren4 = (some ?? deal).Name
    xs = d-[:Deals]->
    record5 = xs.Name
    paren5 = (xs).Name
    m = { k: deal, n: "z" }
    record6 = m.k.Name
    paren6 = (m).k.Name
    record7 = m.n
    paren7 = (m).n
    record8 = none?.Name
    paren8 = (none)?.Name
    write d-[:Requests]-> { Deal: (none ?? deal).Name, Rule: (some ?? deal).Stage }
    owner = owners.ownerOf(deal.Name)
    record10 = owner.Name
    paren10 = owners.ownerOf(deal.Name).Name
    card = owners.cardOf(deal.Name)
    record11 = card.Name
    paren11 = owners.cardOf(deal.Name).Name
    record12 = count(d-[x:Deals WHERE x.Name == deal.Name]->)
    paren12 = count(d-[x:Deals WHERE x.Name == (deal).Name]->)
  }
  bag = node { notes: <Note> }
  write bag-[:notes]-> { Body: "hi" }
  bag-[note:notes]-> {
    record9 = note.Body
    paren9 = (note).Body
  }
}

listen to manual-[:Invocations]-> fire close
`;

function dealsProject(): string {
  const dir = project();
  rmSync(join(dir, 'movements'), { recursive: true });
  mkdirSync(join(dir, 'movements'));
  const deals = join(dir, 'externals/deals');
  mkdirSync(deals, { recursive: true });
  copyFileSync(resolve(__dirname, 'refusals_module/deals.ts'), join(deals, 'deals.ts'));
  writeFileSync(
    join(deals, 'lf-external.yaml'),
    stringify({
      name: 'deals',
      kind: 'adapter',
      module: './deals.ts',
      env: { LF_TEST_MODULE_KIT: MODULE_KIT, LF_TEST_DEALS_STATE: join(dir, 'deals-state.json'), LF_TEST_DEALS_CALLS: join(dir, 'deals-calls.log') },
    }),
  );
  const owners = join(dir, 'externals/owners');
  mkdirSync(owners, { recursive: true });
  writeFileSync(join(owners, 'owners.js'), OWNERS);
  writeFileSync(join(owners, 'lf-external.yaml'), stringify({ name: 'owners', kind: 'plugin', module: './owners.js', env: { LF_TEST_MODULE_KIT: MODULE_KIT } }));
  writeFileSync(join(dir, 'movements/close.mvt'), PROGRAM);
  return dir;
}

test('a field read off a parenthesised value answers what the read through a name answers', () => {
  const dir = dealsProject();
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const run = lf(dir, 'run', 'close', '--json', '--record', 'values');
  assert.equal(run.code, 0, run.out);
  const runId = (JSON.parse(run.out) as { runs: Array<{ runId: string }> }).runs[0]!.runId;
  const shown = lf(dir, 'runs', 'show', runId);
  assert.equal(shown.code, 0, shown.out);
  const set = new Map([...shown.out.matchAll(/^ {2}close:\d+ {2}set (\w+) = (.*)$/gm)].map((m) => [m[1]!, m[2]!]));
  const expected: Record<number, string> = {
    1: '"Vireo"',
    2: '"Vireo"',
    3: '"Open"',
    4: '"Kestrel"',
    5: '["Acme","Vireo","Orbit","Kestrel"]',
    6: '"Vireo"',
    7: '"z"',
    8: 'null',
    9: '"hi"',
    10: '"Owner of Vireo"',
    11: '"Card of Vireo"',
    12: '1',
  };
  for (const [kind, answer] of Object.entries(expected)) {
    assert.equal(set.get(`record${kind}`), answer, `through a name, ${kind}:\n${shown.out}`);
    assert.equal(set.get(`paren${kind}`), answer, `through parentheses, ${kind}:\n${shown.out}`);
  }
  const state = JSON.parse(readFileSync(join(dir, 'deals-state.json'), 'utf8')) as { requests: Array<{ Deal: string; Rule: string }> };
  assert.deepEqual(state.requests.map(({ Deal, Rule }) => ({ Deal, Rule })), [
    { Deal: 'Vireo', Rule: 'x' },
    { Deal: 'Vireo', Rule: 'Open' },
  ]);
});
