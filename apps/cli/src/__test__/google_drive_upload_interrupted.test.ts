// An upload to Google Drive interrupted after it may have reached Google, end to end through the
// built listen-fire and the Google Drive component, against the fake Drive in
// packages/fake-channels. The module asks the same upload session what it holds: a file Google
// finished is the write's result, a file it holds part of is finished in the same session, and
// only when the session cannot be asked does the run fail as a write that may have been applied,
// which `runs rerun` refuses. No case makes a second file.

import './no_module_process';

import assert from 'node:assert/strict';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { lf } from './example';
import { FOLDER, driveFake, driveFile, driveProgram, driveProject, grantByRun } from './google_drive_fixture';

const BYTES = Buffer.from([0x25, 0x50, 0x44, 0x46, 0x00, 0xff, 0x0d, 0x0a, 0x7f, 0x01]);

const FILE_BACK = driveProgram(
  'file_back',
  `  inbox = only(drive-[f:Folders WHERE f.Name == "Inbox"]->)
  archive = only(drive-[f:Folders WHERE f.Name == "Archive"]->)
  if (inbox == null || archive == null) { fail("no Inbox or Archive") }
  small = only(inbox-[f:Files WHERE f.Name == "small.bin"]->)
  if (small == null) { fail("no small.bin") }
  write archive-[:Files]-> { Name: "small copy.bin", File: small.File }`,
);

interface Listed {
  files: Array<{ id: string; name: string; size: number }>;
}

test('Google Drive as a component: an interrupted upload is asked after in its own session, never made twice, and a rerun is refused when it cannot be asked', { timeout: 5 * 60_000 }, async () => {
  const fake = await driveFake();
  try {
    const small = driveFile('file-small', 'small.bin', 'application/x-test', { parent: 'fold-inbox' });
    if (typeof small !== 'object' || small === null) throw new Error('driveFile answers an entity');
    const data: unknown = Reflect.get(small, 'data');
    if (typeof data !== 'object' || data === null) throw new Error('driveFile answers an entity with data');
    await fake.seed([
      driveFile('fold-inbox', 'Inbox', FOLDER),
      driveFile('fold-archive', 'Archive', FOLDER),
      { ...small, data: { ...data, contentBase64: BYTES.toString('base64'), size: String(BYTES.length) } },
    ]);
    const dir = await driveProject(fake);
    grantByRun(dir, ['fold-inbox', 'fold-archive']);
    writeFileSync(join(dir, 'movements', 'file_back.mvt'), FILE_BACK);
    assert.equal(lf(dir, 'check').code, 0);
    const archive = async (): Promise<Listed['files']> =>
      ((await (await fetch(`${fake.url}/drive/v3/files?q=${encodeURIComponent("'fold-archive' in parents and trashed = false")}`)).json()) as Listed).files;
    const fault = (id: string, faulty: Record<string, unknown>) => ({ entity_type: 'upload_fault', id, data: faulty });

    // The connection is cut after Google made the file: the session answers the file.
    await fake.seed([fault('put', { keep: 'all', then: 'cut' })]);
    const finished = lf(dir, 'run', 'file_back');
    assert.equal(finished.code, 0, finished.out);
    assert.equal((await archive()).length, 1);

    // The connection is cut after four bytes: the rest goes to the same session.
    await fake.seed([fault('put', { keep: 4, then: 'cut' })]);
    const resumed = lf(dir, 'run', 'file_back');
    assert.equal(resumed.code, 0, resumed.out);
    const two = await archive();
    assert.equal(two.length, 2);
    const served = Buffer.from(await (await fetch(`${fake.url}/drive/v3/files/${two[1]!.id}?alt=media`)).arrayBuffer());
    assert.ok(served.equals(BYTES));

    // The connection is cut, and the session cannot be asked: the write may have been applied.
    await fake.seed([fault('put', { keep: 4, then: 'cut' }), fault('status', { status: 503, times: 4 })]);
    const unknown = lf(dir, 'run', 'file_back', '--json');
    assert.equal(unknown.code, 1, unknown.out);
    assert.match(unknown.out, /Google Drive: uploading 'small copy\.bin' may have made the file: .*Look in the folder before running again\./);
    const runId = (JSON.parse(unknown.out) as { runs: Array<{ runId: string }> }).runs[0]!.runId;
    const refused = lf(dir, 'runs', 'rerun', runId);
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, /failed on a write that may have been applied/);
    process.stdout.write(`# the engine's refusal: ${refused.out.trim()}\n`);
    assert.equal((await archive()).length, 2);

    // The connection is cut after four bytes, and Google refuses the rest: the cut send may still
    // have made the file, so the write may have been applied, and a rerun is refused.
    await fake.seed([fault('put', { keep: 4, then: 'cut' }), fault('resume', { status: 403 })]);
    const refusedRest = lf(dir, 'run', 'file_back', '--json');
    assert.equal(refusedRest.code, 1, refusedRest.out);
    assert.match(refusedRest.out, /Google Drive: uploading 'small copy\.bin' may have made the file: Google answered HTTP 403: Refused\. Look in the folder before running again\./);
    const refusedRunId = (JSON.parse(refusedRest.out) as { runs: Array<{ runId: string }> }).runs[0]!.runId;
    const notAgain = lf(dir, 'runs', 'rerun', refusedRunId);
    assert.equal(notAgain.code, 1, notAgain.out);
    assert.match(notAgain.out, /failed on a write that may have been applied/);
    process.stdout.write(`# the engine's refusal after a refused resume: ${notAgain.out.trim()}\n`);
    assert.equal((await archive()).length, 2);
  } finally {
    await fake.stop();
  }
});
