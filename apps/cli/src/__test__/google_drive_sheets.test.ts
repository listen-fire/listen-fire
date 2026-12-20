// A spreadsheet and a folder through one Google Drive connection, with
// listen-fire against the fake Drive and Sheets in packages/fake-channels:
// listen-fire connect @lf/google-drive (pointed at the fake) → listen-fire
// credential add --headless → a run that grants the folder and the spreadsheet
// (`write drive-[:Grants]->`, kept as the module's state) → listen-fire check →
// listen-fire run. The program finds the spreadsheet and
// the folder among the same grants, and appends a row to the spreadsheet's
// table.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { lf as lfSync } from './example';
import { driveFile, grantByRun } from './google_drive_fixture';
import { freePort, lf, ok } from './interactive';

async function fakeChannels(): Promise<{ url: string; stop(): Promise<void> }> {
  const cwd = mkdtempSync(join(tmpdir(), 'lf-sheets-fake-'));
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

const FOLDER = 'application/vnd.google-apps.folder';
const SPREADSHEET = 'application/vnd.google-apps.spreadsheet';

const PROGRAM = `import { google_drive } from adapters
import { henry_drive } from credentials

drive = connect google_drive using henry_drive

function log_company(run: <manual-[:Invocations]->>) {
  sheet = only(drive-[s:Spreadsheet WHERE s.Title == "Pipeline Sheet"]->)
  if (sheet == null) { fail("no Pipeline Sheet") }
  folder = only(drive-[f:Folders WHERE f.Name == "Briefs"]->)
  if (folder == null) { fail("no Briefs folder") }
  write sheet-[:\`Companies (table)\`]-> { Name: "Acme", Stage: "Seed" }
  return folder.Name
}

listen to manual-[:Invocations]-> fire log_company
`;

test('one Google Drive connection reads a granted folder and appends a row to a granted spreadsheet', async () => {
  const fake = await fakeChannels();
  try {
    const F = fake.url;
    const dir = join(mkdtempSync(join(tmpdir(), 'lf-sheets-')), 'drive-sheets');
    assert.equal(lfSync(join(dir, '..'), 'init', 'drive-sheets').code, 0);
    const connected = await ok(
      lf(dir, ['connect', '@lf/google-drive', '--yes', '--base-url', F, '--oauth-authorize-url', `${F}/oauth/authorize`, '--oauth-token-url', `${F}/oauth/token`, '--client-id', 'lf-drive-app', '--client-secret', 'lf-drive-secret', '--redirect-port', '0']),
    );
    assert.match(connected, /installed @lf\/google-drive as externals\/google_drive/);
    const adding = lf(dir, ['credential', 'add', '--module', '@lf/google-drive', 'henry_drive', '--credential', 'google', '--headless', '--redirect-port', String(await freePort())], { answers: ['', ''], more: true });
    const authorize = (await adding.line(/^\s+http:\/\/127\.0\.0\.1:\d+\/oauth\/authorize\?/)).trim();
    const location = (await fetch(authorize, { redirect: 'manual' })).headers.get('location');
    assert.ok(location !== null, 'the fake provider redirects back with a code');
    await adding.line(/paste the URL your browser was sent back to/);
    adding.answer(location);
    assert.match(await ok(adding), /added henry_drive/);

    // The grants: a Briefs folder, and the spreadsheet the fake seeds by
    // default, which Drive answers for as a file too. A program that walks the
    // spreadsheet's tables checks once it is granted: its tables are read from Google.
    const seeded = await fetch(`${F}/admin/gdrive/seed`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ entities: [driveFile('fold-briefs', 'Briefs', FOLDER), driveFile('test-spreadsheet-001', 'Pipeline Sheet', SPREADSHEET)] }),
    });
    assert.equal(seeded.status, 200);
    grantByRun(dir, ['fold-briefs', 'test-spreadsheet-001']);
    writeFileSync(join(dir, 'movements/hello.mvt'), PROGRAM);

    const checked = lfSync(dir, 'check');
    assert.equal(checked.code, 0, checked.out);
    const run = lfSync(dir, 'run', 'log_company');
    assert.equal(run.code, 0, run.out);
    assert.match(run.out, /returned "Briefs"/, run.out);
    assert.match(run.out, /1 write\(s\)/, run.out);

    // The row landed in the spreadsheet's table at the fake.
    const rows = JSON.stringify(await (await fetch(`${F}/admin/sheets/row/state`)).json());
    assert.match(rows, /"stringValue":"Acme"/, rows);
    assert.match(rows, /"stringValue":"Seed"/, rows);
  } finally {
    await fake.stop();
  }
});
