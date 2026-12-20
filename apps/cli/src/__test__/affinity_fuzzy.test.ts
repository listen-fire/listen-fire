// A fuzzy name match on Affinity organizations and people, under listen-fire,
// against the fake Affinity (modules/affinity/__test__/real_engine), which
// holds the workspace company "Veltha" (veltha.example, 5003), Affinity's
// global "Veltha Global Holdings", and the founder Ada Veltha (5004), and the
// test judge module (judge_module/serve.ts). The module's rules decide first;
// only near names, when the program writes `unique by (FUZZY …)`, go to the
// judge, workspace first, at most `judge_candidates`.

import './no_module_process';
import assert from 'node:assert/strict';
import { appendFileSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { affinityProject, fakeAffinity, type Fake, type FakeAffinityOptions } from './affinity_fixture';
import { lf } from './example';
import { withJudgeModule, type JudgeAnswer } from './judge_module/project';

const movement = (body: string) => `import { affinity } from adapters
import { Affinity } from credentials

crm = connect affinity using Affinity

function \`Deal Date\` (run: <manual-[:Invocations]->>) {
${body}
}
listen to manual-[:Invocations]-> fire \`Deal Date\`
`;

const created = (requests: string[], path: string) => requests.filter((r) => r.startsWith(`POST ${path}`)).length;
const changes = (requests: string[]) => requests.filter((r) => !r.startsWith('GET '));

/** The program run against a fake Affinity, with the judge answering `answer` (none installed when it is left out). */
async function ran(
  program: string,
  options: { answer?: JudgeAnswer; fake?: FakeAffinityOptions; setting?: string } = {},
): Promise<{ out: string; code: number; runId: string | undefined; fake: Fake; asked: ReturnType<typeof withJudgeModule> | undefined }> {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')), options.fake);
  try {
    const dir = affinityProject(fake, movement(program));
    if (options.setting !== undefined) appendFileSync(join(dir, '.lf/secrets.yaml'), `affinity:\n  module: affinity\n  ${options.setting}\n`);
    const asked = options.answer === undefined ? undefined : withJudgeModule(dir, options.answer);
    const run = lf(dir, 'run', 'Deal Date', '--json');
    const runId = /"runId":\s*"([^"]+)"/.exec(run.out)?.[1];
    const shown = runId === undefined ? '' : lf(dir, 'runs', 'show', runId).out;
    return { out: `${run.out}\n${shown}`, code: run.code, runId, fake, asked };
  } catch (e) {
    await fake.stop();
    throw e;
  }
}

const NEAR = 'write crm-[:Organization]-> { unique by (FUZZY Name), Name: "Velth" }';

test('check accepts a fuzzy name on an organization, and refuses a fuzzy domain naming Name', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const accepted = lf(affinityProject(fake, movement(`  ${NEAR}`)), 'check');
    assert.equal(accepted.code, 0, accepted.out);
    const refused = lf(affinityProject(fake, movement('  write crm-[:Organization]-> { unique by (FUZZY Domain), Domain: "veltha.example" }')), 'check');
    assert.notEqual(refused.code, 0, refused.out);
    assert.match(refused.out, /MOV_UNIQUE_FUZZY_UNSUPPORTED[^\n]*Name/);
  } finally {
    await fake.stop();
  }
});

test('near names go to the judge, workspace company first; its pick is the record updated', async () => {
  const r = await ran(NEAR, { answer: 0 });
  try {
    assert.equal(r.code, 0, r.out);
    assert.match(r.out, /update affinity Organization 5003/);
    assert.equal(created(r.fake.requests(), '/organizations'), 0, r.fake.requests().join('\n'));
    const questions = r.asked!();
    assert.equal(questions.length, 1);
    assert.equal(questions[0]!.candidates[0]!.externalId, '5003');
    assert.deepEqual(questions[0]!.candidates.map((c) => c.data.Global), [false, true]);
    assert.equal(questions[0]!.candidates[1]!.data.Name, 'Veltha Global Holdings');
  } finally {
    await r.fake.stop();
  }
});

test('the judge picks none: the run creates one organization', async () => {
  const r = await ran(NEAR, { answer: { index: null } });
  try {
    assert.equal(r.code, 0, r.out);
    assert.match(r.out, /create affinity Organization \d+: \{"Name":"Velth"\}/);
    assert.equal(created(r.fake.requests(), '/organizations'), 1, r.fake.requests().join('\n'));
    assert.equal(r.asked!().length, 1);
  } finally {
    await r.fake.stop();
  }
});

test('an exact hit skips the judge: a domain written with www finds the company though the name is only near', async () => {
  const r = await ran('write crm-[:Organization]-> { unique by (FUZZY Name), Name: "Velth", Domain: "https://www.veltha.example/" }', { answer: { index: null } });
  try {
    assert.equal(r.code, 0, r.out);
    assert.match(r.out, /update affinity Organization 5003/);
    assert.deepEqual(r.asked!(), []);
    assert.equal(created(r.fake.requests(), '/organizations'), 0, r.fake.requests().join('\n'));
  } finally {
    await r.fake.stop();
  }
});

test('a company only on the global list is not adopted without the judge: a judge answering none leads to a create', async () => {
  const r = await ran('write crm-[:Organization]-> { unique by (FUZZY Name), Name: "Veltha Global Holdings" }', { answer: { index: null } });
  try {
    assert.equal(r.code, 0, r.out);
    assert.equal(r.asked!().length, 1, 'the judge was asked');
    assert.match(r.out, /create affinity Organization \d+: \{"Name":"Veltha Global Holdings"\}/);
    assert.equal(created(r.fake.requests(), '/organizations'), 1, r.fake.requests().join('\n'));
  } finally {
    await r.fake.stop();
  }
});

// The workspace holds "Veltha" with veltha.example; the program writes the
// name with veltha.com, so the name alone does not make it the same company.
const OTHER_DOMAIN = (unique: string) => `write crm-[:Organization]-> { unique by (${unique}), Name: "Veltha", Domain: "veltha.com" }`;

test('a name hit holding another domain is not adopted without FUZZY: the run creates, and the old record is not touched', async () => {
  const r = await ran(OTHER_DOMAIN('Name'));
  try {
    assert.equal(r.code, 0, r.out);
    assert.match(r.out, /create affinity Organization \d+/);
    assert.equal(created(r.fake.requests(), '/organizations'), 1, r.fake.requests().join('\n'));
    assert.deepEqual(
      changes(r.fake.requests()).filter((request) => request.includes('/organizations/5003')),
      [],
      r.fake.requests().join('\n'),
    );
  } finally {
    await r.fake.stop();
  }
});

test('a name hit holding another domain goes to the judge with FUZZY: its pick is updated, none creates', async () => {
  const picked = await ran(OTHER_DOMAIN('FUZZY Name'), { answer: 0 });
  try {
    assert.equal(picked.code, 0, picked.out);
    assert.match(picked.out, /update affinity Organization 5003/);
    assert.equal(created(picked.fake.requests(), '/organizations'), 0, picked.fake.requests().join('\n'));
    const [question, ...more] = picked.asked!();
    assert.deepEqual(more, []);
    assert.deepEqual(question!.candidates.map((c) => [c.externalId, c.data.Domain]).slice(0, 1), [['5003', 'veltha.example']]);
  } finally {
    await picked.fake.stop();
  }
  const none = await ran(OTHER_DOMAIN('FUZZY Name'), { answer: { index: null } });
  try {
    assert.equal(none.code, 0, none.out);
    assert.match(none.out, /create affinity Organization \d+/);
    assert.equal(created(none.fake.requests(), '/organizations'), 1, none.fake.requests().join('\n'));
    assert.equal(none.asked!().length, 1);
    assert.deepEqual(
      changes(none.fake.requests()).filter((request) => request.includes('/organizations/5003')),
      [],
      none.fake.requests().join('\n'),
    );
  } finally {
    await none.fake.stop();
  }
});

test('two workspace companies of the written name refuse the write, with FUZZY written: nothing is written and the judge is not asked', async () => {
  const r = await ran('write crm-[:Organization]-> { unique by (FUZZY Name), Name: "Veltha" }', { answer: 0, fake: { organisations: [{ name: 'Veltha' }] } });
  try {
    assert.notEqual(r.code, 0, r.out);
    assert.match(r.out, /2 organisations in Affinity are named "Veltha", so the write cannot tell which one to change/);
    assert.deepEqual(changes(r.fake.requests()), [], r.fake.requests().join('\n'));
    assert.deepEqual(r.asked!(), []);
  } finally {
    await r.fake.stop();
  }
});

test('no judge configured: the run creates, exits 0, and the record says the judge was unavailable', async () => {
  const r = await ran(NEAR);
  try {
    assert.equal(r.code, 0, r.out);
    assert.match(r.out, /judge unavailable/);
    assert.equal(created(r.fake.requests(), '/organizations'), 1, r.fake.requests().join('\n'));
  } finally {
    await r.fake.stop();
  }
});

const TWELVE = Array.from({ length: 12 }, (_, i) => ({ name: `Velthorn ${i + 1}` }));

test('twelve more near names: the judge is sent ten, never an eleventh; judge_candidates=3 sends three', async () => {
  const ten = await ran(NEAR, { answer: { index: null }, fake: { organisations: TWELVE } });
  try {
    assert.equal(ten.code, 0, ten.out);
    const [question, ...more] = ten.asked!();
    assert.deepEqual(more, []);
    assert.equal(question!.candidates.length, 10);
    assert.equal(question!.candidates[0]!.externalId, '5003', 'the workspace company is first');
    assert.ok(question!.candidates.every((c) => c.data.Global === false), 'workspace companies fill the ten before any global one');
  } finally {
    await ten.fake.stop();
  }
  const three = await ran(NEAR, { answer: { index: null }, fake: { organisations: TWELVE }, setting: 'judge_candidates: "3"' });
  try {
    assert.equal(three.code, 0, three.out);
    assert.equal(three.asked!()[0]!.candidates.length, 3);
  } finally {
    await three.fake.stop();
  }
});

// Eleven near names are listed ahead of the one "Apollo" holding apollo.io:
// the judge is still sent that company, first, and its pick is updated.
const APOLLO_CROWD = [...Array.from({ length: 11 }, (_, i) => ({ name: `Apollo ${i + 1}` })), { name: 'Apollo', domain: 'apollo.io' }];
const APOLLO = 'write crm-[:Organization]-> { unique by (FUZZY Name), Name: "Apollo", Domain: "apollo.com" }';

test('eleven near names ahead of a name hit holding another domain: the judge is sent that company first, and its pick is updated', async () => {
  const r = await ran(APOLLO, { answer: 0, fake: { organisations: APOLLO_CROWD } });
  try {
    assert.equal(r.code, 0, r.out);
    const [question, ...more] = r.asked!();
    assert.deepEqual(more, []);
    assert.equal(question!.candidates.length, 10);
    assert.equal(question!.candidates[0]!.data.Name, 'Apollo');
    assert.equal(question!.candidates[0]!.data.Domain, 'apollo.io');
    assert.match(r.out, /update affinity Organization/);
    assert.equal(created(r.fake.requests(), '/organizations'), 0, r.fake.requests().join('\n'));
  } finally {
    await r.fake.stop();
  }
});

test('a person written with a fuzzy first and last name is updated when the judge picks the near one', async () => {
  const r = await ran('write crm-[:Person]-> { unique by (FUZZY `First name`, FUZZY `Last name`), `First name`: "Ada", `Last name`: "Velt" }', { answer: 0 });
  try {
    assert.equal(r.code, 0, r.out);
    assert.match(r.out, /update affinity Person 5004/);
    assert.equal(created(r.fake.requests(), '/persons'), 0, r.fake.requests().join('\n'));
    assert.equal(r.asked!().length, 1);
  } finally {
    await r.fake.stop();
  }
});

test('a unique by naming a field Affinity cannot search fails the run by name, with no request', async () => {
  const r = await ran('write crm-[:Organization]-> { unique by (HQ), Name: "Veltha", HQ: { city: "London" } }');
  try {
    assert.notEqual(r.code, 0, r.out);
    assert.match(r.out, /'unique by' names "HQ", which Affinity cannot search/);
    assert.deepEqual(changes(r.fake.requests()), []);
  } finally {
    await r.fake.stop();
  }
});
