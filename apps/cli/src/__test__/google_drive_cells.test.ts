// Reading the cells of a granted spreadsheet through Google Drive, with
// listen-fire against the fake Drive and Sheets in packages/fake-channels. A
// cell is read by its address, which the walk's WHERE names: the program
// the module's README shows checks with no spreadsheet chosen in the
// connection and with one chosen.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { lf } from './example';
import { driveFake, driveFile, driveProgram, driveProject, grantByRun, SPREADSHEET } from './google_drive_fixture';

/** The README's program: the spreadsheet narrowed by its title, the cell by its address. */
const README_BODY = `  sheet = only(drive-[s:Spreadsheet WHERE s.Title == "Pipeline Sheet"]->)
  if (sheet == null) { fail("no Pipeline Sheet") }
  cell = only(sheet-[c:Cells WHERE c.Cell == "Companies!B6"]->)
  if (cell == null) { fail("no cell") }
  return cell.Value`;

test('the README program that reads a cell checks with no spreadsheet chosen and with one chosen', async () => {
  const fake = await driveFake();
  try {
    const dir = await driveProject(fake);
    await fake.seed([driveFile('test-spreadsheet-001', 'Pipeline Sheet', SPREADSHEET)]);
    grantByRun(dir, ['test-spreadsheet-001']);

    writeFileSync(join(dir, 'movements', 'read_cell.mvt'), driveProgram('read_cell', README_BODY));
    const unchosen = lf(dir, 'check');
    assert.equal(unchosen.code, 0, unchosen.out);

    // Every granted spreadsheet's cell, as the module test kit walks it.
    writeFileSync(
      join(dir, 'movements', 'read_cell.mvt'),
      driveProgram('read_cell', `  cells = drive-[:Spreadsheet]->-[c:Cells WHERE c.Cell == "Companies!B6"]->\n  return cells`),
    );
    const everySheet = lf(dir, 'check');
    assert.equal(everySheet.code, 0, everySheet.out);

    // The connection set to the spreadsheet: its cells are an edge of the connection itself.
    writeFileSync(
      join(dir, 'movements', 'read_cell.mvt'),
      driveProgram('read_cell', `  cell = only(drive-[c:Cells WHERE c.Cell == "Companies!B6"]->)\n  if (cell == null) { fail("no cell") }\n  return cell.Value`).replace(
        'connect google_drive using henry_drive',
        'connect google_drive using henry_drive { spreadsheet: "Pipeline Sheet" }',
      ),
    );
    const chosen = lf(dir, 'check');
    assert.equal(chosen.code, 0, chosen.out);
  } finally {
    await fake.stop();
  }
});
