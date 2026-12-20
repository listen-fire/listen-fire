// A token Google refuses (HTTP 401) reads as the credential refused, on every path of the Google
// Drive module: a Drive read, a Drive write, and the Sheets paths. The fake sign in expires the
// token. With a provider that keeps handing out tokens it has already expired, the run fails with
// the same words from each path; with a working provider the host signs in again and the run
// goes through. Before this, a Sheets write that met the 401 failed as "unrecognised recordType".

import './no_module_process';

import assert from 'node:assert/strict';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { DOC, FOLDER, SPREADSHEET, driveFake, driveFile, driveProgram, driveProject, grantByRun, stateKeys, type DriveFake } from './google_drive_fixture';
import { freePort, lf, ok } from './interactive';
import { within } from './step_helpers';

const PROGRAMS: Record<string, string> = {
  drive_read: driveProgram('drive_read', `  return { files: only(drive-[f:Folders WHERE f.Name == "Briefs"]->)-[f:Files]->.Name }`),
  drive_write: driveProgram('drive_write', `  write drive-[:Grants]-> { Id: "doc-brief" }`),
  sheets_write: driveProgram(
    'sheets_write',
    `  sheet = only(drive-[s:Spreadsheet WHERE s.Title == "Pipeline Sheet"]->)
  if (sheet == null) { fail("no Pipeline Sheet") }
  write sheet-[:\`Companies (table)\`]-> { Name: "Acme", Stage: "Seed" }`,
  ),
  sheets_positioned: driveProgram(
    'sheets_positioned',
    `  write drive-[:\`Companies (table)\`]-> { Name: "Beta", Stage: "Seed" }`,
  ).replace('connect google_drive using henry_drive', 'connect google_drive using henry_drive { spreadsheet: "Pipeline Sheet" }'),
};

async function run(dir: string, ...args: string[]): Promise<{ code: number; out: string }> {
  const running = lf(dir, args);
  try {
    return await within(args.join(' '), running.done);
  } catch (e) {
    running.stop();
    throw e;
  }
}

async function control(fake: DriveFake, route: string, body: unknown): Promise<void> {
  const answer = await fetch(`${fake.url}/oauth/control/${route}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  assert.equal(answer.status, 200);
}

const REFUSED = /credential "henry_drive" was refused — module "[^"]*" says: Google refused the access token \(HTTP 401\)/;

test('Google Drive as a component: a token Google refuses reads as the credential refused on every path, and the host signs in again when it can', { timeout: 8 * 60_000 }, async () => {
  const fake = await driveFake();
  try {
    await fake.seed([
      driveFile('fold-briefs', 'Briefs', FOLDER),
      driveFile('file-memo-2', 'memo.txt', 'text/plain', { parent: 'fold-briefs', content: 'Acme memo' }),
      driveFile('doc-brief', 'Acme brief', DOC, { parent: 'fold-briefs', content: 'Dear Acme' }),
      driveFile('test-spreadsheet-001', 'Pipeline Sheet', SPREADSHEET),
    ]);
    const dir = await driveProject(fake);
    const write = (names: string[]) => names.forEach((name) => writeFileSync(join(dir, 'movements', `${name}.mvt`), PROGRAMS[name]));
    write(['drive_read', 'drive_write', 'sheets_write']);
    grantByRun(dir, ['fold-briefs', 'test-spreadsheet-001']);
    // A connection set to a spreadsheet checks only once that spreadsheet is granted.
    write(['sheets_positioned']);

    // The provider hands out tokens that are already expired, so signing in again does not help.
    await control(fake, 'config', { expiresIn: 0 });
    await control(fake, 'expire', {});
    for (const name of ['drive_read', 'drive_write', 'sheets_write', 'sheets_positioned']) {
      const refused = await run(dir, 'run', name);
      assert.notEqual(refused.code, 0, `${name}: ${refused.out}`);
      assert.match(refused.out, REFUSED, `${name}: ${refused.out}`);
      assert.ok(!refused.out.includes('unrecognised recordType'), `${name}: ${refused.out}`);
    }

    // A provider that works: the host signs in again after the 401 and the write goes through.
    await control(fake, 'config', { expiresIn: 3600 });
    await control(fake, 'expire', {});
    const written = await run(dir, 'run', 'sheets_write');
    assert.equal(written.code, 0, written.out);
    const cells = JSON.stringify(await (await fetch(`${fake.url}/admin/sheets/row/state`)).json());
    assert.match(cells, /"stringValue":"Acme"/, cells);
  } finally {
    await fake.stop();
  }
});

test('Google Drive as a component: signing in to the credential again forgets its grants, and a refreshed token keeps them', { timeout: 4 * 60_000 }, async () => {
  const fake = await driveFake();
  try {
    await fake.seed([driveFile('fold-briefs', 'Briefs', FOLDER)]);
    const dir = await driveProject(fake);
    grantByRun(dir, ['fold-briefs']);
    assert.deepEqual(stateKeys(dir, 'henry_drive'), ['granted/fold-briefs']);

    // A refreshed token: the next run signs in by refresh, and the grant is still there.
    await control(fake, 'expire', {});
    writeFileSync(join(dir, 'movements', 'folders.mvt'), driveProgram('folders', '  return { folders: drive-[f:Folders]->.Id }'));
    const refreshed = await run(dir, 'run', 'folders');
    assert.equal(refreshed.code, 0, refreshed.out);
    assert.deepEqual(stateKeys(dir, 'henry_drive'), ['granted/fold-briefs']);

    // A new sign in is a new account's state: nothing is granted.
    const again = lf(dir, ['credential', 'update', 'henry_drive', '--headless', '--redirect-port', String(await freePort())], { answers: ['', ''], more: true });
    const authorize = (await again.line(/^\s+http:\/\/127\.0\.0\.1:\d+\/oauth\/authorize\?/)).trim();
    const location = (await fetch(authorize, { redirect: 'manual' })).headers.get('location');
    assert.ok(location !== null, 'the fake provider redirects back with a code');
    await again.line(/paste the URL your browser was sent back to/);
    again.answer(location);
    await ok(again);
    assert.deepEqual(stateKeys(dir, 'henry_drive'), []);
  } finally {
    await fake.stop();
  }
});
