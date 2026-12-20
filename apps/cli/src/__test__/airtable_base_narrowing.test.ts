// Narrowing an Airtable base (`-[b:Bases WHERE …]->`) by name types it through to that base's tables,
// as the module's authoring hints promise, under `listen-fire check` against the
// fake Airtable (packages/fake-channels: bases "Pipeline Tracker" and "Ops").

import './no_module_process';
import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';

import { lf as lfSync } from './example';
import { ok, within } from './step_helpers';
import { freePort, lf } from './interactive';

async function fakeChannels(): Promise<{ url: string; stop(): Promise<void> }> {
  const cwd = mkdtempSync(join(tmpdir(), 'lf-airtable-fake-'));
  const child: ChildProcess = spawn(process.execPath, [require.resolve('@listen-fire/fake-channels/bin/fake-channels.cjs')], {
    cwd,
    env: { ...process.env, FAKE_CHANNELS_PORT: '0' },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const exited = new Promise<void>((done) => child.once('exit', () => done()));
  const url = await new Promise<string>((found, failed) => {
    createInterface({ input: child.stdout! }).on('line', (line) => {
      const port = /running on http:\/\/127\.0\.0\.1:(\d+)/.exec(line)?.[1];
      if (port !== undefined) found(`http://127.0.0.1:${port}`);
    });
    void exited.then(() => failed(new Error('fake-channels exited before listening')));
  });
  return { url, stop: async () => (child.kill('SIGTERM'), exited) };
}

async function connected(url: string): Promise<string> {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-airtable-')), 'airtable-base');
  assert.equal(lfSync(join(dir, '..'), 'init', 'airtable-base').code, 0);
  await ok(
    'connect',
    lf(dir, ['connect', '@lf/airtable', '--yes', '--base-url', `${url}/airtable`, '--oauth-authorize-url', `${url}/oauth/authorize`, '--oauth-token-url', `${url}/oauth/token`, '--client-id', 'lf-airtable-app', '--client-secret', 'lf-airtable-secret', '--redirect-port', '0']),
  );
  const adding = lf(dir, ['credential', 'add', '--module', '@lf/airtable', 'my_airtable', '--credential', 'airtable', '--headless', '--redirect-port', String(await freePort())], { answers: ['', ''], more: true });
  // Every wait is limited and stops the sign-in on failure: it waits on a paste that only this test can send, so a failed check here would otherwise leave it running.
  try {
    const authorize = (await within('credential add: authorize URL', adding.line(/^\s+http:\/\/127\.0\.0\.1:\d+\/oauth\/authorize\?/))).trim();
    const answer = await fetch(authorize, { redirect: 'manual', signal: AbortSignal.timeout(60_000) });
    const location = answer.headers.get('location');
    assert.ok(location !== null, `fake OAuth answered ${answer.status} with no redirect to ${authorize}:\n${await answer.text()}`);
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

interface Written {
  base: string;
  table: string;
  field: string;
}

/** The program a builder wrote: a base narrowed by name, a row written to one of its tables. */
function program(input: Written) {
  return `import { \`@lf/airtable\` as airtable } from adapters
import { my_airtable } from credentials

pipeline = connect airtable using my_airtable

function track(run: <manual-[:Invocations]->>) {
  base = only(pipeline-[b:Bases WHERE b.Name == "${input.base}"]->)
  if (base == null) { fail("no base") }
  write base-[:${input.table}]-> { ${input.field}: "Acme Narrowed" }
}

listen to manual-[:Invocations]-> fire track
`;
}

function check(dir: string, input: Written) {
  writeFileSync(join(dir, 'movements/pipeline.mvt'), program(input));
  return lfSync(dir, 'check');
}

function refused(result: { code: number; out: string }, pattern: RegExp) {
  assert.equal(result.code, 1, `${pattern}: ${result.out}`);
  assert.match(result.out, pattern);
}

test('a Base narrowed by name is typed by its own tables, and the write reaches it', async () => {
  const fake = await fakeChannels();
  try {
    const dir = await connected(fake.url);

    const right = check(dir, { base: 'Pipeline Tracker', table: 'Companies', field: 'Name' });
    assert.equal(right.code, 0, right.out);

    refused(check(dir, { base: 'Pipeline Tracker', table: 'Nope', field: 'Name' }), /pipeline\.mvt:9:\d+ error MOV_LINKED_UNKNOWN_EDGE .*'Nope'.*Companies, Contacts/);
    refused(check(dir, { base: 'Pipeline Tracker', table: 'Companies', field: 'Nmae' }), /pipeline\.mvt:9:\d+ error MOV_WRITE_UNKNOWN_FIELD .*Nmae/);

    const nowhere = check(dir, { base: 'Pipeline Trackr', table: 'Companies', field: 'Name' });
    refused(nowhere, /pipeline\.mvt:7:\d+ error MOV_UNKNOWN_POSITION 'pipeline' has no Base whose Name is "Pipeline Trackr" — it has: "Pipeline Tracker", "Ops" — did you mean 'Pipeline Tracker'\?/);
    assert.doesNotMatch(nowhere.out, /pipeline\.mvt:9:/, 'the write off it is not refused again');

    // The run lands the write where the check said it would: the record the
    // WHERE chose carries only its type (`Base`), so the check hands the run
    // the type `-[:Companies]->` creates off the base it chose.
    assert.equal(check(dir, { base: 'Pipeline Tracker', table: 'Companies', field: 'Name' }).code, 0);
    const ran = lfSync(dir, 'run', 'track');
    assert.equal(ran.code, 0, ran.out);
    assert.match(ran.out, /^ {2}create airtable Companies rec\S+: \{"Name":"Acme Narrowed"\}$/m, 'the run says what it wrote, and where');
    assert.match(JSON.stringify(await fetch(`${fake.url}/airtable/v0/appTEST001/tblCOMPANIES`).then((r) => r.json())), /Acme Narrowed/);
  } finally {
    await fake.stop();
  }
});

// Before any program connects at a base, the catalog holds none of a base's
// tables: the text says how to connect at one (from the module's declared
// `base` setting and the bases the connection lists), that each table is then
// an edge off the connection, and that the catalog lists them after.
test('the catalog text, before a program connects at a base, says how to and what the tables then are', async () => {
  const fake = await fakeChannels();
  try {
    const dir = await connected(fake.url);
    const before = lfSync(dir, 'catalog');
    assert.equal(before.code, 0, before.out);
    const lines = before.out.split('\n');
    const use = lines.indexOf('use: c = connect `@lf/airtable` using my_airtable');
    assert.ok(use > 0, before.out);
    assert.deepEqual(lines.slice(use + 1, use + 4), [
      'or at one Base: c = connect `@lf/airtable` using my_airtable { base: "Pipeline Tracker" } (base: "Pipeline Tracker" or "Ops")',
      '  connected at a Base, the connection is that Base: each thing the Base holds by name is an edge off the connection, c-[:<its name>]->, its records read, written and listened to along that edge',
      '  those edges, with their fields, are listed here once a program in the project connects at a Base (run listen-fire catalog again then)',
    ]);
    assert.match(before.out, /^ {2}Base: One of this workspace's bases, whose tables are each an edge named after the table, which you read and write rows along: off a connection made at the base/m);
    assert.doesNotMatch(before.out, /^ {2}Companies/m, 'no table is described before a program connects at its base');

    // Connected so, the tables are listed, each an edge off the connection.
    writeFileSync(join(dir, 'movements/pipeline.mvt'), program({ base: 'Pipeline Tracker', table: 'Companies', field: 'Name' }).replace('pipeline = connect airtable using my_airtable', 'pipeline = connect airtable using my_airtable { base: "Pipeline Tracker" }'));
    const after = lfSync(dir, 'catalog');
    assert.equal(after.code, 0, after.out);
    assert.match(after.out, /^ {2}-\[:Companies\]-> Companies \[r w u\]: Name, Stage, Tags, Notes$/m);
  } finally {
    await fake.stop();
  }
});

// A row is in its base by being in one of the base's tables: an update found
// by `unique by` along a base's table edge is attached to that base already.
test('a `unique by` write along a narrowed base\'s table edge creates the row, then updates it in place', async () => {
  const fake = await fakeChannels();
  try {
    const dir = await connected(fake.url);
    const upsert = (stage: string) => `import { \`@lf/airtable\` as airtable } from adapters
import { my_airtable } from credentials

pipeline = connect airtable using my_airtable

function track(run: <manual-[:Invocations]->>) {
  base = only(pipeline-[b:Bases WHERE b.Name == "Pipeline Tracker"]->)
  if (base == null) { fail("no base") }
  write base-[:Companies]-> {
    unique by (Name)
    Name: "Acme Upserted"
    Stage: "${stage}"
  }
}

listen to manual-[:Invocations]-> fire track
`;
    const rows = async () =>
      ((await fetch(`${fake.url}/airtable/v0/appTEST001/tblCOMPANIES`).then((r) => r.json())) as { records: Array<{ fields: Record<string, unknown> }> }).records.filter((row) =>
        JSON.stringify(row.fields).includes('Acme Upserted'),
      );
    for (const stage of ['Open', 'Won']) {
      writeFileSync(join(dir, 'movements/pipeline.mvt'), upsert(stage));
      const checked = lfSync(dir, 'check');
      assert.equal(checked.code, 0, checked.out);
      const ran = lfSync(dir, 'run', 'track');
      assert.equal(ran.code, 0, ran.out);
    }
    const kept = await rows();
    assert.equal(kept.length, 1, JSON.stringify(kept));
    assert.match(JSON.stringify(kept[0].fields), /Won/);
  } finally {
    await fake.stop();
  }
});

// An address spells a base as a program does, and goes through the check's own
// narrowing: the module is asked which base the WHERE selects, so what is
// described there is that base's tables, whichever way the base is written.
test('an address narrows by a WHERE and connects in a position as a program does', async () => {
  const fake = await fakeChannels();
  try {
    const dir = await connected(fake.url);
    const shown = (address: string) => {
      const run = lfSync(dir, 'catalog', address);
      assert.equal(run.code, 0, `${address}: ${run.out}`);
      return run.out;
    };
    const whole = shown('@lf/airtable:my_airtable');
    assert.match(whole, /^connection my_airtable: `@lf\/airtable`$/m);
    assert.doesNotMatch(whole, /^ {2}Companies/m);

    const narrowed = shown('@lf/airtable:my_airtable-[b:Bases WHERE b.Name == "Pipeline Tracker"]->');
    assert.match(narrowed, /^ {2}-\[:Companies\]-> Companies \[r w u( fires)?\]: Name, Stage, Tags, Notes$/m);
    assert.match(narrowed, /^ {2}-\[:Contacts\]-> Contacts /m);
    assert.match(shown('@lf/airtable:my_airtable-[b:Bases WHERE b.Name == "Pipeline Tracker"]->-[:Companies]->'), /^fields:\n(.*\n)*? {2}Name\b/m);

    const at = shown('@lf/airtable:my_airtable { base: "Pipeline Tracker" }');
    assert.match(at, /^connection my_airtable::.*Pipeline Tracker.*: `@lf\/airtable`, in the position its program's connect names$/m);
    assert.match(at, /^ {2}-\[:Companies\]-> Companies \[r w u( fires)?\]: Name, Stage, Tags, Notes$/m);
    assert.match(shown('@lf/airtable:my_airtable { base: "Pipeline Tracker" }-[:Companies]->'), /^fields:\n(.*\n)*? {2}Name\b/m);

    // A name the WHERE does not hold, as a program's check says it.
    const nowhere = lfSync(dir, 'catalog', '@lf/airtable:my_airtable-[b:Bases WHERE b.Name == "Pipeline Trackr"]->');
    assert.equal(nowhere.code, 1, nowhere.out);
    assert.match(nowhere.out, /^error MOV_UNKNOWN_POSITION .*has no Base whose Name is "Pipeline Trackr" — it has: "Pipeline Tracker", "Ops" — did you mean 'Pipeline Tracker'\?$/m);
    assert.doesNotMatch(nowhere.out, /^fields/m);

    // A further hop off it lists that base's tables.
    const misspelt = lfSync(dir, 'catalog', '@lf/airtable:my_airtable { base: "Pipeline Tracker" }-[:Companys]->');
    assert.equal(misspelt.code, 1, misspelt.out);
    assert.match(misspelt.out, /^error MOV_\w+ .*'Companys'.*Companies, Contacts/m);
  } finally {
    await fake.stop();
  }
});
