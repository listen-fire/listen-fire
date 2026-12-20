// `@lf/google-drive` built as a WebAssembly component, through the built listen-fire, against
// the fake Drive and Sheets in packages/fake-channels (the fake sign in too). A run grants a
// folder and a spreadsheet by writing them to `Grants`; a second run reads the folder's files
// and their metadata, writes a row to the spreadsheet's table and reads the rows back; each run
// is read back with `listen-fire runs show --json`. Then what the module refuses: a grant of an
// item Drive does not show the connection keeps nothing, `check` grants nothing, another
// credential of the module sees none of the first one's grants, and a read of a Drive file's
// bytes is refused by name.

import './no_module_process';

import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { DOC, FOLDER, SPREADSHEET, driveFake, driveFile, driveProgram, driveProject, stateKeys, type DriveFake } from './google_drive_fixture';
import { lf } from './interactive';
import { ok, within } from './step_helpers';

const PROGRAMS: Record<string, string> = {
  grant: driveProgram(
    'grant',
    `  write drive-[:Grants]-> { Id: "fold-briefs" }
  write drive-[:Grants]-> { Id: "test-spreadsheet-001" }`,
  ),
  read: driveProgram(
    'read',
    `  folder = only(drive-[f:Folders WHERE f.Name == "Briefs"]->)
  if (folder == null) { fail("no Briefs folder") }
  files = folder-[f:Files]-> {
    return { name: f.Name, type: f.\`Mime Type\`, id: f.Id }
  }
  return { files: files, grants: drive-[g:Grants]->.Id }`,
  ),
  row: driveProgram(
    'row',
    `  sheet = only(drive-[s:Spreadsheet WHERE s.Title == "Pipeline Sheet"]->)
  if (sheet == null) { fail("no Pipeline Sheet") }
  write sheet-[:\`Companies (table)\`]-> { Name: "Acme", Stage: "Seed" }`,
  ),
  rows: driveProgram(
    'rows',
    `  sheet = only(drive-[s:Spreadsheet WHERE s.Title == "Pipeline Sheet"]->)
  if (sheet == null) { fail("no Pipeline Sheet") }
  return { names: sheet-[r:\`Companies (table)\`]->.Name }`,
  ),
  stranger: driveProgram('stranger', `  write drive-[:Grants]-> { Id: "doc-gone" }`),
  bytes: driveProgram(
    'bytes',
    `  folder = only(drive-[f:Folders WHERE f.Name == "Briefs"]->)
  if (folder == null) { fail("no Briefs folder") }
  memo = only(folder-[f:Files WHERE f.Name == "memo.txt"]->)
  if (memo == null) { fail("no memo") }
  return { text: File.read(memo.File) }`,
  ),
};

const OTHER = `import { google_drive } from adapters
import { henry_two } from credentials

other = connect google_drive using henry_two

function other_grants(run: <manual-[:Invocations]->>) {
  return { grants: other-[g:Grants]->.Id }
}

listen to manual-[:Invocations]-> fire other_grants
`;

/** What the fake Drive holds: a Briefs folder with a memo and a Doc, and the Pipeline spreadsheet as a Drive file. Drive answers 404 for an item outside
 *  the connection's reach, as for one that does not exist; the fake answers it for an id it does not hold (`doc-gone`). */
async function seeded(fake: DriveFake): Promise<void> {
  await fake.seed([
    driveFile('fold-briefs', 'Briefs', FOLDER),
    driveFile('file-memo-2', 'memo.txt', 'text/plain', { parent: 'fold-briefs', content: 'Acme memo' }),
    driveFile('doc-brief', 'Acme brief', DOC, { parent: 'fold-briefs', content: 'Dear Acme' }),
    driveFile('test-spreadsheet-001', 'Pipeline Sheet', SPREADSHEET),
  ]);
}

/** listen-fire without blocking this process, which serves nothing: a step that never ends fails by name. */
async function run(dir: string, ...args: string[]): Promise<{ code: number; out: string }> {
  const running = lf(dir, args);
  try {
    return await within(args.join(' '), running.done);
  } catch (e) {
    running.stop();
    throw e;
  }
}

function isObject(value: unknown): value is object {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** The latest run of a movement, as `listen-fire runs show --json` gives it: its status, what it returned, and its writes. */
async function shown(dir: string, movement: string): Promise<{ status: unknown; value: unknown; writes: unknown[]; out: string }> {
  const runs = await ok('runs', lf(dir, ['runs']));
  const id = runs.trim().split('\n').find((line) => line.includes(`${movement}:${movement}`))?.split(' ')[0];
  assert.ok(id !== undefined, `no run of ${movement}:\n${runs}`);
  const out = await ok('runs show', lf(dir, ['runs', 'show', id, '--json']));
  const parsed: unknown = JSON.parse(out);
  const record = isObject(parsed) ? Reflect.get(parsed, 'run') : undefined;
  assert.ok(isObject(record), out);
  const returned = Reflect.get(record, 'returned');
  const writes = Reflect.get(record, 'writeRecords');
  return {
    status: Reflect.get(record, 'status'),
    value: isObject(returned) ? Reflect.get(returned, 'value') : undefined,
    writes: Array.isArray(writes) ? writes.map((w: unknown) => (isObject(w) ? [Reflect.get(w, 'recordType'), Reflect.get(w, 'action'), Reflect.get(w, 'committed')] : w)) : [],
    out,
  };
}

/** The programs named, or all of them. A program that walks a spreadsheet's tables checks only once the spreadsheet is granted: its tables are read from Google. */
function written(dir: string, names: string[] = Object.keys(PROGRAMS)): void {
  for (const name of names) writeFileSync(join(dir, 'movements', `${name}.mvt`), PROGRAMS[name]);
  writeFileSync(join(dir, 'movements', 'other_grants.mvt'), OTHER);
}

test('Google Drive as a component: a grant in one run, then reads, a row and its read back in the next', { timeout: 5 * 60_000 }, async () => {
  const fake = await driveFake();
  try {
    await seeded(fake);
    const dir = await driveProject(fake, ['henry_drive', 'henry_two']);
    assert.match(readFileSync(join(dir, 'externals/google_drive/lf-external.yaml'), 'utf8'), /^component:/m, 'Google Drive is installed as a component');
    written(dir, ['grant', 'read']);

    const checked = await run(dir, 'check');
    assert.equal(checked.code, 0, checked.out);
    // `check` runs no program, so this shows only that it keeps nothing here; that no read path of the module writes state is proved by the module's own test (drive-sheets-minors), over state that refuses every write.
    assert.deepEqual(stateKeys(dir, 'henry_drive'), [], '`check` keeps nothing');

    const granted = await run(dir, 'run', 'grant');
    assert.equal(granted.code, 0, granted.out);
    const grant = await shown(dir, 'grant');
    assert.equal(grant.status, 'completed', grant.out);
    assert.deepEqual(grant.writes, [['Grant', 'create', true], ['Grant', 'create', true]], grant.out);
    assert.deepEqual(stateKeys(dir, 'henry_drive').sort(), ['granted/fold-briefs', 'granted/test-spreadsheet-001']);

    const read = await run(dir, 'run', 'read');
    assert.equal(read.code, 0, read.out);
    const reading = await shown(dir, 'read');
    assert.equal(reading.status, 'completed', reading.out);
    assert.deepEqual(reading.value, {
      files: [
        { name: 'memo.txt', type: 'text/plain', id: 'file-memo-2' },
        { name: 'Acme brief', type: DOC, id: 'doc-brief' },
      ],
      grants: ['fold-briefs', 'test-spreadsheet-001'],
    });

    written(dir);
    const rechecked = await run(dir, 'check');
    assert.equal(rechecked.code, 0, rechecked.out);

    const row = await run(dir, 'run', 'row');
    assert.equal(row.code, 0, row.out);
    assert.deepEqual((await shown(dir, 'row')).writes, [['Companies (table)', 'create', true]]);
    const cells = JSON.stringify(await (await fetch(`${fake.url}/admin/sheets/row/state`)).json());
    assert.match(cells, /"stringValue":"Acme"/, cells);
    const rows = await run(dir, 'run', 'rows');
    assert.equal(rows.code, 0, rows.out);
    assert.deepEqual((await shown(dir, 'rows')).value, { names: ['Acme'] });

    // Another credential of the module keeps its own state: it sees none of henry_drive's grants.
    const other = await run(dir, 'run', 'other_grants');
    assert.equal(other.code, 0, other.out);
    assert.deepEqual((await shown(dir, 'other_grants')).value, { grants: [] });
  } finally {
    await fake.stop();
  }
});

test('Google Drive as a component: a grant Drive refuses keeps nothing, and a file read is refused by name', { timeout: 5 * 60_000 }, async () => {
  const fake = await driveFake();
  try {
    await seeded(fake);
    const dir = await driveProject(fake, ['henry_drive', 'henry_two']);
    written(dir, ['grant', 'stranger', 'bytes']);

    const refused = await run(dir, 'run', 'stranger');
    assert.notEqual(refused.code, 0, refused.out);
    assert.ok(refused.out.includes('Google Drive cannot grant doc-gone: Drive does not show this connection that file or folder, or it is on a shared drive (shared drives are not read in this release). Nothing was granted.'), refused.out);
    assert.deepEqual(stateKeys(dir, 'henry_drive'), []);

    assert.equal((await run(dir, 'run', 'grant')).code, 0);
    const bytes = await run(dir, 'run', 'bytes');
    assert.notEqual(bytes.code, 0, bytes.out);
    assert.ok(bytes.out.includes('The Google Drive module does not move file bytes yet'), bytes.out);
  } finally {
    await fake.stop();
  }
});
