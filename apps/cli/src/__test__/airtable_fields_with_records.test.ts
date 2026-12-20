// A walk over an Airtable table's records reads a field of each with no call
// to the module per record: the request names the fields the program reads,
// and the component sends them with each record. Run by `listen-fire run`
// against the fake Airtable, with the run's limit on requests to outside
// systems (lf.yaml's maxRunRequests) set lower than a request per record, so
// the walk can only complete if the values came with the records.

import './no_module_process';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { appendFileSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { lf as lfSync, lfCommand } from './example';
import { fakeChannels } from './fake_airtable';
import { freePort, lf } from './interactive';
import { ok, within } from './step_helpers';

const RECORDS = 40;
const LIMIT = '30';
// The component this checkout built, not the one beside whichever checkout's
// target directory the binary under test sits in.
const MODULES_DIR = join(__dirname, '../../../../modules');

async function connected(url: string): Promise<string> {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-airtable-fields-')), 'airtable-base');
  assert.equal(lfSync(join(dir, '..'), 'init', 'airtable-base').code, 0);
  await ok(
    'connect',
    lf(dir, ['connect', '@lf/airtable', '--yes', '--base-url', `${url}/airtable`, '--oauth-authorize-url', `${url}/oauth/authorize`, '--oauth-token-url', `${url}/oauth/token`, '--client-id', 'lf-airtable-app', '--client-secret', 'lf-airtable-secret', '--redirect-port', '0']),
  );
  const adding = lf(dir, ['credential', 'add', '--module', '@lf/airtable', 'my_airtable', '--credential', 'airtable', '--headless', '--redirect-port', String(await freePort())], { answers: ['', ''], more: true });
  try {
    const authorize = (await within('credential add: authorize URL', adding.line(/^\s+http:\/\/127\.0\.0\.1:\d+\/oauth\/authorize\?/))).trim();
    const answer = await fetch(authorize, { redirect: 'manual', signal: AbortSignal.timeout(60_000) });
    const location = answer.headers.get('location');
    assert.ok(location !== null, `fake OAuth answered ${answer.status} with no redirect to ${authorize}`);
    await within('credential add: paste prompt', adding.line(/paste the URL your browser was sent back to/));
    adding.answer(location);
  } catch (e) {
    adding.stop();
    throw e;
  }
  await ok('credential add', adding);
  mkdirSync(join(dir, 'movements'), { recursive: true });
  return dir;
}

async function seedCompanies(url: string): Promise<void> {
  const entities = Array.from({ length: RECORDS }, (_, n) => ({
    entity_type: 'record:appTEST001:tblCOMPANIES',
    id: `recWALK${String(n).padStart(3, '0')}`,
    data: { id: `recWALK${String(n).padStart(3, '0')}`, createdTime: '2026-12-01T00:00:00.000Z', fields: { Name: `Walk ${n}`, Stage: n % 5 === 0 ? 'Won' : 'Open' } },
  }));
  const seeded = await fetch(`${url}/admin/airtable/seed`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ entities }) });
  assert.equal(seeded.status, 200);
}

const WALK = `import { \`@lf/airtable\` as airtable } from adapters
import { my_airtable } from credentials

pipeline = connect airtable using my_airtable

function names(run: <manual-[:Invocations]->>) {
  base = only(pipeline-[b:Bases WHERE b.Name == "Pipeline Tracker"]->)
  if (base == null) { fail("no base") }
  open = base-[c:Companies WHERE c.Stage == "Open" ORDER BY c.Name]-> {
    return c.Name
  }
  fail(Text.join(open, ", "))
}

listen to manual-[:Invocations]-> fire names
`;

function run(dir: string, limit: string) {
  appendFileSync(join(dir, 'lf.yaml'), `\nmaxRunRequests: ${limit}\n`);
  const ran = spawnSync(...lfCommand(['run', 'names']), { cwd: dir, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1', LF_MODULES_DIR: MODULES_DIR } });
  return `${ran.stdout}${ran.stderr}`;
}

test(`a walk over ${RECORDS} records that reads a field of each completes within ${LIMIT} requests`, async () => {
  const fake = await fakeChannels();
  try {
    const dir = await connected(fake.url);
    await seedCompanies(fake.url);
    writeFileSync(join(dir, 'movements/names.mvt'), WALK);
    const checked = lfSync(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    const out = run(dir, LIMIT);
    assert.doesNotMatch(out, /Run request limit reached/, out);
    const open = Array.from({ length: RECORDS }, (_, n) => n).filter((n) => n % 5 !== 0).map((n) => `Walk ${n}`).sort();
    assert.ok(out.includes(open.join(', ')), `the run answers the names of the open companies, ordered by name:\n${out}`);
  } finally {
    await fake.stop();
  }
});
