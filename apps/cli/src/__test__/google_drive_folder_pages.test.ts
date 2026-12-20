// A granted folder's children are read to the end, by pages. A folder of 250 files (Drive's page
// holds 200) answers all 250. With the install's folder_pages setting at 1 the same read fails by
// name, saying so, and answers no short list. A value of the setting that is not a whole number
// fails the call naming the setting.

import './no_module_process';

import assert from 'node:assert/strict';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { FOLDER, driveFake, driveFile, driveProgram, driveProject, grantByRun, type DriveFake } from './google_drive_fixture';
import { lf } from './interactive';
import { within } from './step_helpers';

const COUNT = driveProgram(
  'big_children',
  `  folder = only(drive-[f:Folders WHERE f.Name == "Big"]->)
  if (folder == null) { fail("no Big folder") }
  return { ids: folder-[f:Files]->.Id }`,
);

async function run(dir: string, ...args: string[]): Promise<{ code: number; out: string }> {
  const running = lf(dir, args);
  try {
    return await within(args.join(' '), running.done);
  } catch (e) {
    running.stop();
    throw e;
  }
}

async function bigFolder(fake: DriveFake): Promise<void> {
  await fake.seed([
    driveFile('fold-big', 'Big', FOLDER),
    ...Array.from({ length: 250 }, (_, i) => driveFile(`file-${String(i).padStart(3, '0')}`, `f${i}.txt`, 'text/plain', { parent: 'fold-big', content: 'x' })),
  ]);
}

test('Google Drive as a component: a folder of 250 files is read in full, and past the bound on pages the read fails by name', { timeout: 8 * 60_000 }, async () => {
  const fake = await driveFake();
  try {
    await bigFolder(fake);
    const dir = await driveProject(fake);
    writeFileSync(join(dir, 'movements', 'big_children.mvt'), COUNT);
    grantByRun(dir, ['fold-big']);
    const all = await run(dir, 'run', 'big_children');
    assert.equal(all.code, 0, all.out);
    const shown = await run(dir, 'runs', 'show', (await run(dir, 'runs')).out.trim().split('\n').find((l) => l.includes('big_children:big_children'))?.split(' ')[0] ?? '', '--json');
    assert.equal(new Set(shown.out.match(/file-\d{3}/g)).size, 250, shown.out);

    const narrow = await driveProject(fake, ['henry_drive'], { folder_pages: '1' });
    writeFileSync(join(narrow, 'movements', 'big_children.mvt'), COUNT);
    grantByRun(narrow, ['fold-big']);
    const cut = await run(narrow, 'run', 'big_children');
    assert.notEqual(cut.code, 0, cut.out);
    assert.ok(cut.out.includes('Google Drive: the folder fold-big has more than 1 pages of children (200 each), so its list was not read.'), cut.out);
  } finally {
    await fake.stop();
  }
});

test('Google Drive as a component: a folder_pages setting that is not a whole number fails the call by name', { timeout: 8 * 60_000 }, async () => {
  const fake = await driveFake();
  try {
    await bigFolder(fake);
    const dir = await driveProject(fake, ['henry_drive'], { folder_pages: 'lots' });
    writeFileSync(join(dir, 'movements', 'big_children.mvt'), COUNT);
    const refused = await run(dir, 'check');
    const granting = await run(dir, 'run', 'big_children');
    const out = `${refused.out}\n${granting.out}`;
    assert.ok(out.includes('Google Drive setting folder_pages: a whole number of at least 1 (default 50), got "lots"'), out);
  } finally {
    await fake.stop();
  }
});
