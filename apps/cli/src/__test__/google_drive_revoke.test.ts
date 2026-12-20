// A grant is removed by deleting it, in a run, and a grant Google no longer shows the connection
// fails a read of it by name. A program deletes the Grant it read from `Grants`; the module's kept
// state then holds one key less, and the folder no longer reads at the root. A folder the fake then
// answers 404 for (revoked at Google) is still granted here: reading its files fails naming it
// and what to do, and answers no empty list.

import './no_module_process';

import assert from 'node:assert/strict';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { FOLDER, SPREADSHEET, driveFake, driveFile, driveProgram, driveProject, grantByRun, stateKeys } from './google_drive_fixture';
import { lf } from './interactive';
import { within } from './step_helpers';

const PROGRAMS: Record<string, string> = {
  revoke: driveProgram(
    'revoke',
    `  g = only(drive-[g:Grants WHERE g.Id == "fold-briefs"]->)
  if (g == null) { fail("no grant") }
  delete g`,
  ),
  folders: driveProgram('folders', `  return { folders: drive-[f:Folders]->.Id }`),
  files: driveProgram(
    'files',
    `  folder = only(drive-[f:Folders WHERE f.Name == "Briefs"]->)
  if (folder == null) { fail("no Briefs folder") }
  return { files: folder-[f:Files]->.Id }`,
  ),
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

test('Google Drive as a component: deleting a Grant removes it from what the connection keeps', { timeout: 8 * 60_000 }, async () => {
  const fake = await driveFake();
  try {
    await fake.seed([driveFile('fold-briefs', 'Briefs', FOLDER), driveFile('test-spreadsheet-001', 'Pipeline Sheet', SPREADSHEET)]);
    const dir = await driveProject(fake);
    for (const [name, body] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), body);
    grantByRun(dir, ['fold-briefs', 'test-spreadsheet-001']);
    assert.deepEqual(stateKeys(dir, 'henry_drive').sort(), ['granted/fold-briefs', 'granted/test-spreadsheet-001']);

    const revoked = await run(dir, 'run', 'revoke');
    assert.equal(revoked.code, 0, revoked.out);
    assert.deepEqual(stateKeys(dir, 'henry_drive'), ['granted/test-spreadsheet-001']);

    const again = await run(dir, 'run', 'revoke');
    assert.notEqual(again.code, 0, 'the grant is gone, so the program that reads it finds none');
    assert.ok(again.out.includes('no grant'), again.out);
  } finally {
    await fake.stop();
  }
});

test('Google Drive as a component: a grant Google no longer shows fails a read of it by name', { timeout: 8 * 60_000 }, async () => {
  const fake = await driveFake();
  try {
    await fake.seed([driveFile('fold-briefs', 'Briefs', FOLDER), driveFile('file-memo-2', 'memo.txt', 'text/plain', { parent: 'fold-briefs', content: 'Acme memo' })]);
    const dir = await driveProject(fake);
    for (const [name, body] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), body);
    grantByRun(dir, ['fold-briefs']);
    const shown = await run(dir, 'run', 'files');
    assert.equal(shown.code, 0, shown.out);

    // Revoked at Google: the folder is outside the app's grant now; the connection still lists it.
    await fake.seed([driveFile('fold-briefs', 'Briefs', FOLDER, { granted: false })]);
    const gone = await run(dir, 'run', 'files');
    assert.notEqual(gone.code, 0, gone.out);
    assert.ok(
      gone.out.includes('Google Drive: fold-briefs is granted here, but Google no longer shows it to this connection (deleted, trashed, or access revoked). Nothing was read.'),
      gone.out,
    );
    assert.deepEqual(stateKeys(dir, 'henry_drive'), ['granted/fold-briefs']);

    const revoked = await run(dir, 'run', 'revoke');
    assert.equal(revoked.code, 0, revoked.out);
    assert.deepEqual(stateKeys(dir, 'henry_drive'), []);
  } finally {
    await fake.stop();
  }
});
