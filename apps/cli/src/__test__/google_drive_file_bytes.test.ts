// A Drive file's bytes moved by a program, end to end through the built listen-fire and the
// Google Drive component, against the fake Drive in packages/fake-channels: a file of a little
// over 3 MiB of patterned bytes (larger than one read chunk, so a cut or a reorder shows) is
// downloaded from one granted folder into the host's file store and uploaded to another, and
// the fake holds the same bytes. A Google Doc has no bytes, so filing one is refused by name
// and nothing is written.

import './no_module_process';

import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { lf } from './example';
import { DOC, FOLDER, driveFake, driveFile, driveProgram, driveProject, grantByRun } from './google_drive_fixture';

const BIG = Buffer.alloc(3 * 1024 * 1024 + 7);
for (let i = 0; i < BIG.length; i++) BIG[i] = (i * 31 + (i >> 16)) & 0xff;

const FILE_BACK = driveProgram(
  'file_back',
  `  inbox = only(drive-[f:Folders WHERE f.Name == "Inbox"]->)
  archive = only(drive-[f:Folders WHERE f.Name == "Archive"]->)
  if (inbox == null || archive == null) { fail("no Inbox or Archive") }
  big = only(inbox-[f:Files WHERE f.Name == "big.bin"]->)
  if (big == null) { fail("no big.bin") }
  write archive-[:Files]-> { Name: "big copy.bin", File: big.File }`,
);

const FILE_DOC = driveProgram(
  'file_doc',
  `  inbox = only(drive-[f:Folders WHERE f.Name == "Inbox"]->)
  archive = only(drive-[f:Folders WHERE f.Name == "Archive"]->)
  if (inbox == null || archive == null) { fail("no Inbox or Archive") }
  brief = only(inbox-[f:Files WHERE f.Name == "Acme brief"]->)
  if (brief == null) { fail("no brief") }
  write archive-[:Files]-> { Name: "brief copy", File: brief.File }`,
);

interface Listed {
  files: Array<{ id: string; name: string; mimeType: string; size: number; sha256Checksum: string }>;
}

test("Google Drive as a component: a file's bytes go from one folder into the store and up to another, byte for byte; a Doc is refused by name", { timeout: 5 * 60_000 }, async () => {
  const fake = await driveFake();
  try {
    const big = driveFile('file-big', 'big.bin', 'application/x-test', { parent: 'fold-inbox' });
    if (typeof big !== 'object' || big === null) throw new Error('driveFile answers an entity');
    const data: unknown = Reflect.get(big, 'data');
    if (typeof data !== 'object' || data === null) throw new Error('driveFile answers an entity with data');
    await fake.seed([
      driveFile('fold-inbox', 'Inbox', FOLDER),
      driveFile('fold-archive', 'Archive', FOLDER),
      { ...big, data: { ...data, contentBase64: BIG.toString('base64'), size: String(BIG.length) } },
      driveFile('doc-brief', 'Acme brief', DOC, { parent: 'fold-inbox', content: 'Dear Acme' }),
    ]);
    const dir = await driveProject(fake);
    grantByRun(dir, ['fold-inbox', 'fold-archive']);
    writeFileSync(join(dir, 'movements', 'file_back.mvt'), FILE_BACK);
    writeFileSync(join(dir, 'movements', 'file_doc.mvt'), FILE_DOC);
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    const filed = lf(dir, 'run', 'file_back');
    assert.equal(filed.code, 0, filed.out);
    const archive = async (): Promise<Listed> =>
      (await (await fetch(`${fake.url}/drive/v3/files?q=${encodeURIComponent("'fold-archive' in parents and trashed = false")}`)).json()) as Listed;
    const listed = await archive();
    assert.equal(listed.files.length, 1, JSON.stringify(listed));
    const [copy] = listed.files;
    assert.deepEqual([copy.name, copy.mimeType, copy.size], ['big copy.bin', 'application/x-test', BIG.length]);
    assert.equal(copy.sha256Checksum, createHash('sha256').update(BIG).digest('hex'));
    const served = Buffer.from(await (await fetch(`${fake.url}/drive/v3/files/${copy.id}?alt=media`)).arrayBuffer());
    assert.ok(served.equals(BIG));

    const refused = lf(dir, 'run', 'file_doc');
    assert.notEqual(refused.code, 0, refused.out);
    assert.ok(
      refused.out.includes("Google Drive cannot download 'Acme brief' (doc-brief): it is a Google Doc, which has no bytes to download, and exporting it to another format is not supported yet."),
      refused.out,
    );
    assert.equal((await archive()).files.length, 1);
  } finally {
    await fake.stop();
  }
});
