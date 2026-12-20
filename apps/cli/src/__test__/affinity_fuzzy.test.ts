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

/** The run's id from `run --json`: the document is the first line, anything after it is the tool's other output. */
function runIdOf(out: string): string | undefined {
  try {
    return (JSON.parse(out.slice(out.indexOf('{')).split('\n')[0]!) as { runs?: Array<{ runId: string }> }).runs?.[0]?.runId;
  } catch {
    return undefined;
  }
}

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
