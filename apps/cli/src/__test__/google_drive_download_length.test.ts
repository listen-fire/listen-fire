// A Drive file's download is always checked against a length, end to end through the built
// listen-fire and the Google Drive component, against the fake Drive in packages/fake-channels.
// The fake answers a download cut short with no Content-Length and a clean end, which the
// transport does not see. A file listed through its folder carries Drive's listed size; a file
// granted by itself has its size read from its metadata first; a file with neither is refused by
// name. A cut download is never stored as the whole file.

import './no_module_process';

import assert from 'node:assert/strict';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { lf } from './example';
import { FOLDER, driveFake, driveFile, driveProgram, driveProject, grantByRun } from './google_drive_fixture';

const BYTES = Buffer.from([0x25, 0x50, 0x44, 0x46, 0x00, 0xff, 0x0d, 0x0a, 0x7f, 0x01]);

const program = (name: string, find: string, prelude = '') =>
  driveProgram(
    name,
    `${prelude}  archive = only(drive-[f:Folders WHERE f.Name == "Archive"]->)
  if (archive == null) { fail("no Archive") }
  source = only(${find})
  if (source == null) { fail("no source") }
  write archive-[:Files]-> { Name: source.Name, File: source.File }`,
  );

/** A file the fake holds with its bytes, and its size in its metadata (or none). */
function withBytes(id: string, name: string, options: { parent: string; size: boolean }): unknown {
  const entity = driveFile(id, name, 'application/x-test', { parent: options.parent });
  if (typeof entity !== 'object' || entity === null) throw new Error('driveFile answers an entity');
  const data: unknown = Reflect.get(entity, 'data');
  if (typeof data !== 'object' || data === null) throw new Error('driveFile answers an entity with data');
  return { ...entity, data: { ...data, contentBase64: BYTES.toString('base64'), size: options.size ? String(BYTES.length) : null } };
}

interface Listed {
  files: Array<{ id: string; name: string }>;
}

test("Google Drive as a component: a download cut short is refused against Drive's listed size or its metadata's, and a file with neither is refused by name", { timeout: 5 * 60_000 }, async () => {
  const fake = await driveFake();
  try {
    await fake.seed([
      driveFile('fold-inbox', 'Inbox', FOLDER),
      driveFile('fold-archive', 'Archive', FOLDER),
      withBytes('file-listed', 'listed.bin', { parent: 'fold-inbox', size: true }),
      withBytes('file-direct', 'direct.bin', { parent: 'fold-elsewhere', size: true }),
      withBytes('file-nosize', 'nosize.bin', { parent: 'fold-elsewhere', size: false }),
    ]);
    const dir = await driveProject(fake);
    grantByRun(dir, ['fold-inbox', 'fold-archive', 'file-direct', 'file-nosize']);
    writeFileSync(join(dir, 'movements', 'listed.mvt'), program('listed', `inbox-[f:Files WHERE f.Name == "listed.bin"]->`, '  inbox = only(drive-[f:Folders WHERE f.Name == "Inbox"]->)\n  if (inbox == null) { fail("no Inbox") }\n'));
    writeFileSync(join(dir, 'movements', 'direct.mvt'), program('direct', `drive-[f:Files WHERE f.Name == "direct.bin"]->`));
    writeFileSync(join(dir, 'movements', 'nosize.mvt'), program('nosize', `drive-[f:Files WHERE f.Name == "nosize.bin"]->`));
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 0, checked.out);
    const archive = async (): Promise<Listed['files']> =>
      ((await (await fetch(`${fake.url}/drive/v3/files?q=${encodeURIComponent("'fold-archive' in parents and trashed = false")}`)).json()) as Listed).files;
    const cut = (id: string, keep: number | 'all') => ({ entity_type: 'download_fault', id, data: { keep } });

    // Listed through its folder, with Drive's size: the cut download is refused.
    await fake.seed([cut('file-listed', 4)]);
    const listed = lf(dir, 'run', 'listed');
    assert.notEqual(listed.code, 0, listed.out);
    process.stdout.write(`# a cut download with a listed size: ${listed.out.trim().split('\n').slice(-3).join(' | ')}\n`);

    // Granted by itself: its size is read from its metadata, and the cut download is refused.
    await fake.seed([cut('file-direct', 4)]);
    const direct = lf(dir, 'run', 'direct');
    assert.notEqual(direct.code, 0, direct.out);
    assert.deepEqual(await archive(), []);

    // The same file whole, with no Content-Length: stored, checked against its metadata's size.
    await fake.seed([cut('file-direct', 'all')]);
    const whole = lf(dir, 'run', 'direct');
    assert.equal(whole.code, 0, whole.out);
    const stored = await archive();
    assert.deepEqual(stored.map((file) => file.name), ['direct.bin']);
    const served = Buffer.from(await (await fetch(`${fake.url}/drive/v3/files/${stored[0]!.id}?alt=media`)).arrayBuffer());
    assert.ok(served.equals(BYTES));

    // No size anywhere: refused by name, nothing stored.
    await fake.seed([cut('file-nosize', 'all')]);
    const nosize = lf(dir, 'run', 'nosize');
    assert.notEqual(nosize.code, 0, nosize.out);
    assert.ok(
      nosize.out.includes("Google Drive cannot download 'nosize.bin' (file-nosize): neither Drive's record of it nor the download states its length, so a download cut short could not be told from the whole file. Nothing was stored."),
      nosize.out,
    );
    assert.equal((await archive()).length, 1);
  } finally {
    await fake.stop();
  }
});
