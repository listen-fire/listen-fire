// Who an Affinity organisation or person write lands on, under listen-fire,
// against the fake Affinity (modules/affinity/__test__/real_engine), which
// holds the organisation "Veltha" (veltha.example), Affinity's global
// "Veltha Global Holdings", and the founder Ada Veltha.
//
// The module asks no model and no judge. Its own rules decide: an
// organisation by its domain, then its exact workspace name; a person by an
// email, then the exact full name. The record a rule finds is the one the
// engine writes. Anything else creates a new record.

import assert from 'node:assert/strict';
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { affinityProject, fakeAffinity } from './affinity_fixture';
import { lf } from './example';

const movement = (body: string) => `import { affinity } from adapters
import { Affinity } from credentials

crm = connect affinity using Affinity

function \`Deal Date\` (run: <manual-[:Invocations]->>) {
${body}
}
listen to manual-[:Invocations]-> fire \`Deal Date\`
`;

const created = (requests: string[], path: string) => requests.filter((r) => r.startsWith(`POST ${path}`)).length;

test('a domain written with www. finds the organisation that holds it: the run updates it and creates nothing', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const dir = affinityProject(fake, movement('  write crm-[:Organization]-> { Name: "Veltha Labs", Domain: "https://www.veltha.example/" }'));
    const ran = lf(dir, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    assert.match(ran.out, /update affinity Organization 5003: \{"Name":"Veltha Labs"/);
    assert.doesNotMatch(ran.out, /create affinity Organization/);
    assert.equal(created(fake.requests(), '/organizations'), 0, fake.requests().join('\n'));
  } finally {
    await fake.stop();
  }
});

test("a person's secondary email, case ignored, finds the person: the run updates it and creates nothing", async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')), {
    founderEmails: ['ada@veltha.example', 'ada.veltha@mail.example'],
  });
  try {
    const dir = affinityProject(
      fake,
      movement('  write crm-[:Person]-> { `First name`: "Ada", `Last name`: "V.", Email: "ADA.Veltha@mail.example" }'),
    );
    const ran = lf(dir, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    assert.match(ran.out, /update affinity Person 5004: \{"Last name":"V\."/);
    assert.doesNotMatch(ran.out, /create affinity Person/);
    assert.equal(created(fake.requests(), '/persons'), 0, fake.requests().join('\n'));
  } finally {
    await fake.stop();
  }
});

test('the exact domain and the exact full name find the records: nothing to change, nothing created', async () => {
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
    assert.match(ran.out, /noop affinity Organization 5003: \{\}/);
    assert.match(ran.out, /noop affinity Person 5004: \{\}/);
    assert.equal(created(fake.requests(), '/organizations'), 0, fake.requests().join('\n'));
    assert.equal(created(fake.requests(), '/persons'), 0, fake.requests().join('\n'));
  } finally {
    await fake.stop();
  }
});

test('a near name creates a new record, for an organisation with two near records and a person with one', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const dir = affinityProject(
      fake,
      movement(`  org = write crm-[:Organization]-> { Name: "Velth" }
  person = write crm-[:Person]-> { \`First name\`: "Ada", \`Last name\`: "Velt" }
  return [org.Name, person.\`First name\`]`),
    );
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

test("a global record with the written name is not adopted: the write creates the workspace's own", async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const dir = affinityProject(fake, movement('  write crm-[:Organization]-> { Name: "Veltha Global Holdings" }'));
    const ran = lf(dir, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    assert.match(ran.out, /create affinity Organization \d+: \{"Name":"Veltha Global Holdings"\}/);
    assert.equal(created(fake.requests(), '/organizations'), 1, fake.requests().join('\n'));
  } finally {
    await fake.stop();
  }
});

// `Full name` is read only: a program reads it and filters by it, and a write
// names `First name` and `Last name`, in what it sets and in what it matches by.
test('`Full name` is read only: a set or a match by it is refused by check, a read and a filter check clean', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const set = lf(affinityProject(fake, movement('  write crm-[:Person]-> { `Full name`: "Grace Hopper" }')), 'check');
    assert.notEqual(set.code, 0, set.out);
    assert.match(set.out, /MOV_WRITE_UNKNOWN_FIELD Person has no field 'Full name' — it has: First name, Last name, Email, LinkedIn URL/);
    const matched = lf(affinityProject(fake, movement('  person = match crm-[:Person]-> { `Full name`: "Ada Veltha" }')), 'check');
    assert.notEqual(matched.code, 0, matched.out);
    assert.match(matched.out, /MOV_WRITE_UNKNOWN_FIELD Person has no field 'Full name' — a match's fields are fields of the record it finds; it has: First name, Last name, Email, LinkedIn URL/);

    const read = lf(affinityProject(fake, movement('  return count(crm-[p:Person WHERE p.`Full name` == "Ada Veltha"]->)')), 'check');
    assert.equal(read.code, 0, read.out);
    const filtered = lf(
      affinityProject(
        fake,
        movement(`  person = match crm-[:Person]-> { \`First name\`: "Ada", \`Last name\`: "Veltha" }
  if (person == null) {
    return "nobody"
  } else {
    return person.\`Full name\`
  }`),
      ),
      'check',
    );
    assert.equal(filtered.code, 0, filtered.out);

    assert.equal(created(fake.requests(), '/persons'), 0, fake.requests().join('\n'));
    const dir = affinityProject(fake, movement('  write crm-[:Person]-> { `First name`: "Grace", `Last name`: "Hopper" }'));
    assert.equal(lf(dir, 'check').code, 0);
    const ran = lf(dir, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    assert.equal(created(fake.requests(), '/persons'), 1, fake.requests().join('\n'));
  } finally {
    await fake.stop();
  }
});

test('a write of the first and last name of a person Affinity holds, with no email, updates that person', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const dir = affinityProject(
      fake,
      movement('  write crm-[:Person]-> { `First name`: "Ada", `Last name`: "Veltha", `LinkedIn URL`: "https://www.linkedin.com/in/ada-v" }'),
    );
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 0, checked.out);
    const ran = lf(dir, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    assert.match(ran.out, /update affinity Person 5004/);
    assert.doesNotMatch(ran.out, /create affinity Person/);
    assert.equal(created(fake.requests(), '/persons'), 0, fake.requests().join('\n'));
  } finally {
    await fake.stop();
  }
});

test('a location is the record Affinity takes', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const dir = affinityProject(fake, movement('  write crm-[:Organization]-> { Name: "Veltha", Domain: "veltha.example", HQ: { city: "London", country: "United Kingdom" } }'));
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 0, checked.out);
    const ran = lf(dir, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    assert.ok(fake.requests().includes('POST /field-values'), fake.requests().join('\n'));
  } finally {
    await fake.stop();
  }
});

test('a location given as text is refused, naming the keys, before anything is written', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const text = affinityProject(fake, movement('  write crm-[:Organization]-> { Name: "Nova Holdings", HQ: "London, UK" }'));
    const refused = lf(text, 'run', 'Deal Date');
    assert.notEqual(refused.code, 0, refused.out);
    assert.match(refused.out, /a location field takes a record with any of street_address, city, state, country and continent/);
    const changes = fake.requests().filter((r) => !r.startsWith('GET '));
    assert.deepEqual(changes, [], fake.requests().join('\n'));
  } finally {
    await fake.stop();
  }
});

test('a program that must not create reads first: a match by name finds the company or nothing, and creates nothing', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const noted = affinityProject(
      fake,
      movement(`  company = match crm-[:Organization]-> { Name: run.Text }
  if (company != null) {
    write company-[:Notes]-> { Content: "Seen again" }
  }`),
    );
    const checked = lf(noted, 'check');
    assert.equal(checked.code, 0, checked.out);

    const program = (name: string) =>
      movement(`  company = match crm-[:Organization]-> { Name: "${name}" }
  if (company == null) {
    return "nothing"
  } else {
    return company.Domain
  }`);
    const found = lf(affinityProject(fake, program('Veltha')), 'run', 'Deal Date');
    assert.equal(found.code, 0, found.out);
    assert.match(found.out, /returned "veltha.example"/);
    const near = lf(affinityProject(fake, program('Velth')), 'run', 'Deal Date');
    assert.equal(near.code, 0, near.out);
    assert.match(near.out, /returned "nothing"/);
    assert.equal(created(fake.requests(), '/organizations'), 0, fake.requests().join('\n'));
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
