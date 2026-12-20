// An Airtable select field's choices are the checker's enum, and a base the
// connection names (`{ base: "Pipeline Tracker" }`) is typed by its own tables,
// against the fake Airtable (packages/fake-channels): `listen-fire check` refuses an
// unknown field and an unknown choice in a write and in a WHERE comparison,
// and accepts a known one; `listen-fire run` writes a known one into the named base.

import './no_module_process';
import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';

import { lf as lfSync } from './example';
import { freePort, lf, ok } from './interactive';

interface Fake {
  url: string;
  json(path: string): Promise<unknown>;
  stop(): Promise<void>;
}

async function fakeChannels(): Promise<Fake> {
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
  return { url, json: async (path) => (await fetch(`${url}${path}`)).json(), stop: async () => (child.kill('SIGTERM'), exited) };
}

const HEAD = `import { \`@lf/airtable\` as airtable } from adapters
import { henry_airtable } from credentials

crm = connect airtable using henry_airtable { base: "Pipeline Tracker" }
`;

const write = (fields: string) => `write crm-[:Companies]-> { unique by (Name)\n    Name: "Acme"\n    ${fields} }`;
const KNOWN = write('Stage: "Won"\n    Tags: ["Hot"]');

async function connected(): Promise<{ dir: string; fake: Fake }> {
  const fake = await fakeChannels();
  // A setup step that throws must stop the child it started: a running child
  // keeps node alive, so the run never ends.
  try {
    const dir = join(mkdtempSync(join(tmpdir(), 'lf-airtable-')), 'airtable-enums');
    assert.equal(lfSync(join(dir, '..'), 'init', 'airtable-enums').code, 0);
    await ok(
      lf(dir, ['connect', '@lf/airtable', '--yes', '--base-url', `${fake.url}/airtable`, '--oauth-authorize-url', `${fake.url}/oauth/authorize`, '--oauth-token-url', `${fake.url}/oauth/token`, '--client-id', 'lf-airtable-app', '--client-secret', 'lf-airtable-secret', '--redirect-port', '0']),
    );
    const adding = lf(dir, ['credential', 'add', '--module', '@lf/airtable', 'henry_airtable', '--credential', 'airtable', '--headless', '--redirect-port', String(await freePort())], { answers: ['', ''], more: true });
    const authorize = (await adding.line(/^\s+http:\/\/127\.0\.0\.1:\d+\/oauth\/authorize\?/)).trim();
    const location = (await fetch(authorize, { redirect: 'manual' })).headers.get('location');
    assert.ok(location !== null);
    await adding.line(/paste the URL your browser was sent back to/);
    adding.answer(location);
    await ok(adding);
    mkdirSync(join(dir, 'movements'), { recursive: true });
    return { dir, fake };
  } catch (error) {
    await fake.stop();
    throw error;
  }
}

/** `tag` as a function over `param`, whose body is `body`. */
function check(dir: string, input: { param?: string; body?: string }) {
  const param = input.param ?? 'crm-[c:Companies]->';
  writeFileSync(join(dir, 'movements/tag.mvt'), `${HEAD}\nfunction tag(company: <${param}>) {\n  ${input.body ?? KNOWN}\n}\n`);
  return lfSync(dir, 'check');
}

function refused(result: { code: number; out: string }, pattern: RegExp) {
  assert.equal(result.code, 1, `${pattern}: ${result.out}`);
  assert.match(result.out, pattern);
}

test('listen-fire check holds Airtable select values to the base\'s choices, and listen-fire run writes a known one', async () => {
  const { dir, fake } = await connected();
  try {
    const known = check(dir, {});
    assert.equal(known.code, 0, known.out);
    refused(check(dir, { body: write('Bogus: "x"') }), /MOV_WRITE_UNKNOWN_FIELD/);
    refused(check(dir, { body: write('Stage: "Lost"\n    Tags: ["Hot"]') }), /MOV_ENUM_UNKNOWN_VALUE "Lost"/);
    const where = (stage: string) => ({ body: `crm-[c:Companies WHERE c.\`Stage\` == "${stage}"]-> {\n    ${KNOWN}\n  }` });
    const open = check(dir, where('Open'));
    assert.equal(open.code, 0, open.out);
    refused(check(dir, where('Lost')), /MOV_ENUM_UNKNOWN_VALUE "Lost"/);

    // The known write, run, reaches the base the connection names.
    writeFileSync(join(dir, 'movements/tag.mvt'), `${HEAD}\nfunction tag(run: <manual-[:Invocations]->>) {\n  ${KNOWN}\n}\n\nlisten to manual-[:Invocations]-> fire tag\n`);
    const ran = lfSync(dir, 'run', 'tag');
    assert.equal(ran.code, 0, ran.out);
    const stored = JSON.stringify(await fake.json('/airtable/v0/appTEST001/tblCOMPANIES'));
    assert.match(stored, /Acme/);
    assert.match(stored, /Won/);
  } finally {
    await fake.stop();
  }
});

// A multiple select is a list of its enum: each literal of a list written into
// it is one of the base's choices, and a WHERE inside a parameter's type is
// held against the choices as one in a body is.
test('an unknown choice inside a multiple select write, or in a parameter type WHERE, is refused', async () => {
  const { dir, fake } = await connected();
  try {
    refused(check(dir, { body: write('Tags: ["Hot", "Cold"]') }), /MOV_ENUM_UNKNOWN_VALUE "Cold"/);
    refused(check(dir, { param: 'crm-[c:Companies WHERE c.`Stage` == "Lost"]->' }), /MOV_ENUM_UNKNOWN_VALUE "Lost"/);
  } finally {
    await fake.stop();
  }
});

// A value computed at run time reaches Airtable unchecked (the checker holds only
// a literal to the base's choices): Airtable refuses the choice it has not got,
// the module declares that refusal, and the program handles it. Here a lead's
// `Phase` offers the choices a company's `Stage` has, so the line checks clean;
// a choice added to `Phase` since (Airtable's `typecast`, seeded below) is the
// value the base then refuses.
test('an unknown select option is refused as UnknownOption and handled', async () => {
  const { dir, fake } = await connected();
  try {
    const post = (path: string, body: unknown) => fetch(`${fake.url}${path}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    const phase = { id: 'fldPhase', name: 'Phase', type: 'singleSelect', options: { choices: [{ id: 'selOpen', name: 'Open' }, { id: 'selWon', name: 'Won' }] } };
    const made = await post('/airtable/control/create-table', { baseId: 'appTEST001', table: { id: 'tblLEADS', name: 'Leads', primaryFieldId: 'fldLead', fields: [{ id: 'fldLead', name: 'Lead', type: 'singleLineText' }, phase] } });
    assert.equal(made.status, 200);
    assert.equal((await post('/airtable/v0/appTEST001/tblLEADS', { fields: { Lead: 'Zed', Phase: 'Lost' }, typecast: true })).status, 200);

    writeFileSync(
      join(dir, 'movements/tag.mvt'),
      `${HEAD}
function tag(run: <manual-[:Invocations]->>) {
  crm-[lead:Leads]-> {
    write crm-[:Companies]-> {
      Name: "Acme"
      Stage: lead.Phase ?? "Open"
    } else (why) {
      write crm-[:Companies]-> {
        Name: "Refused"
        Notes: "\${why.Field}: \${why.Option}"
      }
    }
  }
}

listen to manual-[:Invocations]-> fire tag
`,
    );
    const checked = lfSync(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    const ran = lfSync(dir, 'run', 'tag', '--json');
    assert.equal(ran.code, 0, ran.out);
    const stored = JSON.stringify(await fake.json('/airtable/v0/appTEST001/tblCOMPANIES'));
    assert.match(stored, /Refused/);
    assert.match(stored, /Stage: Lost/);
    assert.doesNotMatch(stored, /Acme/, 'the refused write left no row');
    const runId = /"runId":\s*"([^"]+)"/.exec(ran.out)?.[1];
    assert.ok(runId, ran.out);
    const shown = lfSync(dir, 'runs', 'show', runId);
    assert.match(shown.out, /write refused \(UnknownOption\)/);
  } finally {
    await fake.stop();
  }
});
