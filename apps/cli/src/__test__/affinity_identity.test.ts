// Who an Affinity organisation or person write lands on, under listen-fire,
// against the fake Affinity (modules/affinity/__test__/real_engine), which
// holds the organisation "Veltha" (veltha.example), Affinity's global
// "Veltha Global Holdings", and the founder Ada Veltha.
//
// The module asks no model. A rule it applies (a domain, an exact workspace
// name, an email, an exact full name) is the answer. A near name is only a
// candidate: the type's fuzzy key on the name sends it to the engine's judge,
// and with no judge installed the engine creates.

import assert from 'node:assert/strict';
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { affinityProject, fakeAffinity } from './affinity_fixture';
import { lf } from './example';
import { withJudgeModule } from './judge_module/project';

const movement = (body: string) => `import { affinity } from adapters
import { Affinity } from credentials

crm = connect affinity using Affinity

function \`Deal Date\` (run: <manual-[:Invocations]->>) {
${body}
}
listen to manual-[:Invocations]-> fire \`Deal Date\`
`;

const created = (requests: string[], path: string) => requests.filter((r) => r.startsWith(`POST ${path}`)).length;

const NEAR = movement(`  org = write crm-[:Organization]-> { Name: "Velth" }
  person = write crm-[:Person]-> { \`First name\`: "Ada", \`Last name\`: "Velt" }
  return [org.Name, person.\`First name\`]`);

test('a near name goes to the judge with every candidate, a single one included, and the record is created when it picks none', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const dir = affinityProject(fake, NEAR);
    const asked = withJudgeModule(dir);
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 0, checked.out);
    const ran = lf(dir, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);

    const [org, person, ...more] = asked();
    assert.deepEqual(more, []);
    assert.equal(org.recordType, 'Organization');
    assert.deepEqual(org.asserted, { Name: 'Velth' });
    assert.deepEqual(
      org.candidates.map((c) => c.data),
      [
        { Name: 'Veltha Global Holdings', Domain: 'veltha-holdings.example', Domains: ['veltha-holdings.example'], Global: true },
        { Name: 'Veltha', Domain: 'veltha.example', Domains: ['veltha.example'], Global: false },
      ],
    );
    assert.deepEqual(org.constraints, { any: [{ all: [{ field: 'Domain' }] }, { all: [{ field: 'Name', fuzzy: true }] }] });
    // One candidate, and still the judge's: the name is a fuzzy key.
    assert.equal(person.recordType, 'Person');
    assert.deepEqual(person.asserted, { 'First name': 'Ada', 'Last name': 'Velt' });
    assert.deepEqual(
      person.candidates.map((c) => [c.data['Full name'], c.data['Organization ids']]),
      [['Ada Veltha', [5003]]],
    );
    assert.equal(created(fake.requests(), '/organizations'), 1, fake.requests().join('\n'));
    assert.equal(created(fake.requests(), '/persons'), 1, fake.requests().join('\n'));
  } finally {
    await fake.stop();
  }
});

// The judge is asked, and answers, but this listen-fire does not read its
// answer: the host hands the engine the answer in the engine's own encoding,
// which the engine's judge step reads as a plain object, so it finds no index.
test(
  'the record the judge picks is the one written',
  { todo: "the engine does not read the judge slot's answer yet (crates/movement-engine/src/write.rs `judge`)" },
  async () => {
    const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
    try {
      const dir = affinityProject(fake, NEAR);
      const asked = withJudgeModule(dir, 0);
      const ran = lf(dir, 'run', 'Deal Date');
      assert.equal(ran.code, 0, ran.out);
      assert.equal(asked().length, 2);
      assert.equal(created(fake.requests(), '/organizations'), 0, fake.requests().join('\n'));
      assert.equal(created(fake.requests(), '/persons'), 0, fake.requests().join('\n'));
    } finally {
      await fake.stop();
    }
  },
);

test('with no judge installed, a near name creates a new record', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const dir = affinityProject(fake, NEAR);
    const ran = lf(dir, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    assert.match(ran.out, /create affinity Organization \d+: \{"Name":"Velth"\}/);
    assert.match(ran.out, /create affinity Person \d+: \{"First name":"Ada","Last name":"Velt"\}/);
    assert.equal(created(fake.requests(), '/organizations'), 1, fake.requests().join('\n'));
    assert.equal(created(fake.requests(), '/persons'), 1, fake.requests().join('\n'));
  } finally {
    await fake.stop();
  }
});

test('a rule decides without a judge: the domain finds the organisation, the exact full name the person', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const dir = affinityProject(
      fake,
      movement(`  org = write crm-[:Organization]-> { Name: "Veltha", Domain: "veltha.example" }
  person = write crm-[:Person]-> { \`First name\`: "Ada", \`Last name\`: "Veltha" }
  return [org.Name, person.\`Full name\`]`),
    );
    const ran = lf(dir, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    assert.match(ran.out, /noop affinity Organization \d+: \{\}/);
    assert.match(ran.out, /noop affinity Person \d+: \{\}/);
    assert.equal(created(fake.requests(), '/organizations'), 0, fake.requests().join('\n'));
    assert.equal(created(fake.requests(), '/persons'), 0, fake.requests().join('\n'));
  } finally {
    await fake.stop();
  }
});

test('a person is written by its first and last name: `Full name` is read only', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const refused = lf(affinityProject(fake, movement('  write crm-[:Person]-> { `Full name`: "Grace Hopper" }')), 'check');
    assert.notEqual(refused.code, 0, refused.out);
    assert.match(refused.out, /error MOV_WRITE_UNKNOWN_FIELD Person has no field 'Full name' — it has: First name, Last name, Email, LinkedIn URL/);

    const dir = affinityProject(fake, movement('  write crm-[:Person]-> { `First name`: "Grace", `Last name`: "Hopper" }'));
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 0, checked.out);
    const ran = lf(dir, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    assert.equal(created(fake.requests(), '/persons'), 1, fake.requests().join('\n'));
  } finally {
    await fake.stop();
  }
});

test('a location is the record Affinity takes; text is refused when the run writes it, naming the keys', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const dir = affinityProject(fake, movement('  write crm-[:Organization]-> { Name: "Veltha", Domain: "veltha.example", HQ: { city: "London", country: "United Kingdom" } }'));
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 0, checked.out);
    const ran = lf(dir, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    assert.ok(fake.requests().includes('POST /field-values'), fake.requests().join('\n'));

    const text = affinityProject(fake, movement('  write crm-[:Organization]-> { Name: "Veltha", Domain: "veltha.example", HQ: "London, UK" }'));
    // The field is `json` to the checker, so text checks clean and is refused by the module.
    assert.equal(lf(text, 'check').code, 0);
    const refused = lf(text, 'run', 'Deal Date');
    assert.notEqual(refused.code, 0, refused.out);
    assert.match(refused.out, /a location field takes a record with any of street_address, city, state, country and continent/);
  } finally {
    await fake.stop();
  }
});

test('a messy name or a free text place is cleaned by the program with extraction before the write', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const dir = affinityProject(
      fake,
      `${movement(`  name = extractOne([run.Text], PersonName)
  write crm-[:Person]-> { \`First name\`: name?.first ?? "", \`Last name\`: name?.last ?? "" }
  place = extractOne([run.Text], Place)
  write crm-[:Organization]-> { Name: "Veltha", Domain: "veltha.example", HQ: { city: place?.city, country: place?.country } }`)}
node PersonName: "the person's name, without titles or letters after it" {
  first: <text> "the given name"
  last: <text> "the family name"
}
node Place: "where the company is based" {
  city: <text> "the city"
  country: <text> "the country"
}
`,
    );
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 0, checked.out);
  } finally {
    await fake.stop();
  }
});
