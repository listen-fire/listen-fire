// `@lf/pipedrive` in listen-fire, end to end: a project connects the bundled
// Pipedrive module against the fake Pipedrive
// (test-modules/pipedrive/__test__/fake_pipedrive.ts), its credential added as a
// person adds it. `listen-fire check` types a program against Pipedrive's
// fields and edges and refuses a wrong one by name; `listen-fire run` reads
// deals, follows each to its person and organization without an id, and
// creates a person; `listen-fire runs show` shows the reads, the followed
// links and the created person.

import assert from 'node:assert/strict';
import { cpSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf as lfIn, ok } from '../interactive';
import { startFakePipedrive, type FakePipedrive } from '../../../../../test-modules/pipedrive/__test__/fake_pipedrive';
import { pipedriveDeal, pipedriveOrganization, pipedrivePerson } from '../../../../../test-modules/pipedrive/__test__/fixtures';

const TOKEN = 'pd_e2e_token';
const PROGRAM = resolve(__dirname, '../../../../../test-modules/pipedrive/example/review_deals.mvt');
// The module lives in test-modules, not in the bundled modules: every command is told so, whatever the caller set.
const MODULES = resolve(__dirname, '../../../../../test-modules');

function lf(dir: string, args: string[], options: { answers?: string[] } = {}): ReturnType<typeof lfIn> {
  return lfIn(dir, args, { ...options, env: { LF_MODULES_DIR: MODULES } });
}

function run(dir: string, ...args: string[]): Promise<{ code: number; out: string }> {
  return lf(dir, args).done;
}

/** A project with Pipedrive connected to the fake, and the example program in place. */
async function pipedriveProject(pipedrive: FakePipedrive): Promise<string> {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-pipedrive-')), 'crm');
  await ok(lf(join(dir, '..'), ['init', 'crm']));
  await ok(lf(dir, ['connect', '@lf/pipedrive', '--yes', '--base-url', pipedrive.url]));
  const added = await ok(lf(dir, ['credential', 'add', '--module', '@lf/pipedrive', 'pd_test'], { answers: [TOKEN] }));
  assert.match(added, /x = connect `@lf\/pipedrive` using pd_test/);
  cpSync(PROGRAM, join(dir, 'movements/review_deals.mvt'));
  return dir;
}

function seed(pipedrive: FakePipedrive): void {
  pipedrive.organization(pipedriveOrganization());
  pipedrive.organization(pipedriveOrganization({ id: 8, name: 'Globex' }));
  pipedrive.person(pipedrivePerson());
  pipedrive.deal(pipedriveDeal());
  pipedrive.deal(pipedriveDeal({ id: 12, title: 'Globex expansion', person_id: null, org_id: 8 }));
  pipedrive.deal(pipedriveDeal({ id: 13, title: 'Closed already', status: 'won' }));
}

test('listen-fire check types the program against Pipedrive: a field it lacks, an edge it does not have', async () => {
  const pipedrive = await startFakePipedrive({ apiToken: TOKEN });
  try {
    const dir = await pipedriveProject(pipedrive);
    const clean = await run(dir, 'check');
    assert.equal(clean.code, 0, clean.out);

    const source = readFileSync(PROGRAM, 'utf8');
    for (const [from, to, mention] of [
      ['org.Name', 'org.Nickname', /Nickname/],
      ['d-[:Person]->', 'd-[:Owner]->', /Owner/],
      ['write pd-[:Persons]->', 'write pd-[:Deals]->', /Deals/],
    ] as const) {
      assert.ok(source.includes(from), from);
      writeFileSync(join(dir, 'movements/review_deals.mvt'), source.replace(from, to));
      const checked = await run(dir, 'check');
      assert.equal(checked.code, 1, checked.out);
      assert.match(checked.out, mention);
    }
    assert.deepEqual(pipedrive.requests, [], 'checking calls no Pipedrive');
  } finally {
    await pipedrive.close();
  }
});

test('listen-fire run reads deals, follows each to its person and organization, creates a person, and runs show shows them', async () => {
  const pipedrive = await startFakePipedrive({ apiToken: TOKEN });
  try {
    seed(pipedrive);
    const dir = await pipedriveProject(pipedrive);
    const ran = await run(dir, 'run', 'Review Deals', '--record', 'values');
    assert.equal(ran.code, 0, ran.out);
    assert.match(ran.out, /1 write\(s\)/);
    assert.match(ran.out, /create pipedrive Person 1000: \{"Name":"Contact at Globex"\}/);

    const id = /^run (\S+) /m.exec(ran.out)?.[1];
    assert.ok(id !== undefined, ran.out);
    const shown = await ok(lf(dir, ['runs', 'show', id]));
    // The two open deals, read; the won one is left out by the program's WHERE.
    assert.match(shown, /block pd-\[d:Deals WHERE d\.Status == "open"\]->: 2 landings/);
    // Followed without an id: the person and the organization of the first deal.
    assert.match(shown, /set person = \{"Id":"5","Name":"Ada Lovelace"/);
    assert.match(shown, /set org = \{"Id":"7","Name":"Acme Corp"/);
    // The second deal has an organization and no person, which is why a person is made.
    assert.match(shown, /set person = null/);
    assert.match(shown, /writes \(1\):\n\s+create pipedrive Person 1000/);

    assert.deepEqual(
      pipedrive.persons().filter((p) => p['id'] === 1000).map((p) => p['name']),
      ['Contact at Globex'],
    );
    assert.ok(pipedrive.requests.every((r) => r.token === TOKEN), 'every call carries the token');
    const reads = pipedrive.requests.filter((r) => r.method === 'GET').map((r) => r.path.replace(/\?.*/, ''));
    assert.ok(reads.includes('/api/v2/persons/5') && reads.includes('/api/v2/organizations/7') && reads.includes('/api/v2/organizations/8'), reads.join(' '));

    // A second run finds the person it made and writes nothing.
    const again = await run(dir, 'run', 'Review Deals');
    assert.equal(again.code, 0, again.out);
    assert.match(again.out, /0 write\(s\)/);
  } finally {
    await pipedrive.close();
  }
});

test('a wrong token is refused by name, and nothing is written', async () => {
  const pipedrive = await startFakePipedrive({ apiToken: 'something-else' });
  try {
    seed(pipedrive);
    const dir = await pipedriveProject(pipedrive);
    const ran = await run(dir, 'run', 'Review Deals');
    assert.notEqual(ran.code, 0, ran.out);
    assert.match(ran.out, /Pipedrive refused the API token \(401\)/);
    assert.deepEqual(pipedrive.persons().map((p) => p['name']), ['Ada Lovelace']);
  } finally {
    await pipedrive.close();
  }
});
