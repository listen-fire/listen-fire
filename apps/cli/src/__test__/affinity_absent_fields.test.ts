// A field the program did not write is left alone, through `listen-fire run`
// against the fake Affinity: on an update of a company found by its domain, and
// on an adoption by `unique by`. A field written as `null` is cleared, and no
// other. The fake holds Headcount and Founded on Veltha; each program names
// some other field or one of them.

import assert from 'node:assert/strict';
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { affinityProject, fakeAffinity } from './affinity_fixture';
import { lf } from './example';

const HEADCOUNT = 351;
const FOUNDED = 352;
const VELTHA = 5003;
const FOUNDED_AT = '2019-03-01T00:00:00.000Z';

const movement = (body: string) => `import { affinity } from adapters
import { Affinity } from credentials

crm = connect affinity using Affinity

function \`Deal Date\` (run: <manual-[:Invocations]->>) {
${body}
}
listen to manual-[:Invocations]-> fire \`Deal Date\`
`;

const fakeWithHeldValues = () =>
  fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')), {
    valueFields: true,
    heldValues: [
      { organisation: 'Veltha', fieldId: HEADCOUNT, value: 40 },
      { organisation: 'Veltha', fieldId: FOUNDED, value: FOUNDED_AT },
    ],
  });

const fieldRequests = (requests: string[]) => requests.filter((r) => /^(POST|PUT|DELETE) \/field-values/.test(r));

async function heldBy(url: string): Promise<Record<number, unknown>> {
  const rows = (await (await fetch(`${url}/field-values?organization_id=${VELTHA}`)).json()) as Array<{ field_id: number; value: unknown }>;
  return Object.fromEntries(rows.map((r) => [r.field_id, r.value]));
}

const cases: Array<{ name: string; write: string }> = [
  { name: 'an update of a company found by its domain', write: 'write crm-[:Organization]-> { Name: "Veltha", Domain: "veltha.example", Headcount: 50 }' },
  { name: 'an adoption by unique by', write: 'write crm-[:Organization]-> { unique by (Name), Name: "Veltha", Headcount: 50 }' },
];

for (const { name, write } of cases) {
  test(`${name}: a field the program did not write is neither sent, cleared nor changed`, async () => {
    const fake = await fakeWithHeldValues();
    try {
      const ran = lf(affinityProject(fake, movement(`  ${write}`)), 'run', 'Deal Date');
      assert.equal(ran.code, 0, ran.out);
      assert.match(ran.out, new RegExp(`update affinity Organization ${VELTHA}`));
      const sent = fieldRequests(fake.requests());
      assert.ok(sent.length > 0, 'the written field is sent');
      assert.equal(sent.length, 1, sent.join('\n'));
      assert.match(sent[0], /^PUT \/field-values\/\d+$/, 'only Headcount, the field the program wrote, is sent');
      const held = await heldBy(fake.url);
      assert.equal(held[FOUNDED], FOUNDED_AT, 'Founded was not written and keeps its value');
      assert.equal(held[HEADCOUNT], 50);
    } finally {
      await fake.stop();
    }
  });
}

test('a field written as null is cleared, and no other field is touched', async () => {
  const fake = await fakeWithHeldValues();
  try {
    const ran = lf(affinityProject(fake, movement('  write crm-[:Organization]-> { Name: "Veltha", Domain: "veltha.example", Founded: null }')), 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    const sent = fieldRequests(fake.requests());
    assert.equal(sent.length, 1, sent.join('\n'));
    assert.match(sent[0], /^DELETE \/field-values\/\d+$/);
    const held = await heldBy(fake.url);
    assert.equal(held[FOUNDED], undefined, 'Founded was cleared');
    assert.equal(held[HEADCOUNT], 40, 'Headcount was not written and keeps its value');
  } finally {
    await fake.stop();
  }
});
