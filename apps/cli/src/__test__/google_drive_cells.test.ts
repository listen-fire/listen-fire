// Reading the cells of a granted spreadsheet through Google Drive, with
// listen-fire against the fake Drive and Sheets in packages/fake-channels. A
// cell is read by its address, which the walk's WHERE names: the program
// the module's README shows checks with no spreadsheet chosen in the
// connection and with one chosen.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { lf } from './example';
import { driveFake, driveFile, driveProgram, driveProject, grantByRun, SPREADSHEET, type DriveFake } from './google_drive_fixture';

/** The module README's section on reading a cell: its program, and the walk it gives for a connection set to one spreadsheet. */
const README = readFileSync(join(__dirname, '../../../../modules/google-drive/README.md'), 'utf8');
const SECTION = README.slice(README.indexOf('## Reading a cell'));
const README_BODY = (/```\n([\s\S]*?)```/.exec(SECTION)?.[1] ?? '').replace(/^/gm, '  ').trimEnd();
const README_CHOSEN_WALK = /reads its cells from the connection itself: `([^`]+)`/.exec(SECTION)?.[1] ?? '';

test('the README program that reads a cell checks with no spreadsheet chosen and with one chosen', async () => {
  const fake = await driveFake();
  try {
    const dir = await driveProject(fake);
    await fake.seed([driveFile('test-spreadsheet-001', 'Pipeline Sheet', SPREADSHEET)]);
    grantByRun(dir, ['test-spreadsheet-001']);

    assert.match(README_BODY, /sheet-\[c:Cells WHERE c\.Cell == /);
    writeFileSync(join(dir, 'movements', 'read_cell.mvt'), driveProgram('read_cell', `${README_BODY}\n  return rate?.Value`));
    const unchosen = lf(dir, 'check');
    assert.equal(unchosen.code, 0, unchosen.out);

    // Every granted spreadsheet's cell, as the module test kit walks it.
    writeFileSync(
      join(dir, 'movements', 'read_cell.mvt'),
      driveProgram('read_cell', `  cells = drive-[:Spreadsheet]->-[c:Cells WHERE c.Cell == "Dashboard!B2"]->\n  return cells`),
    );
    const everySheet = lf(dir, 'check');
    assert.equal(everySheet.code, 0, everySheet.out);

    // The connection set to the spreadsheet: its cells are an edge of the connection itself.
    writeFileSync(
      join(dir, 'movements', 'read_cell.mvt'),
      driveProgram('read_cell', `  cell = only(${README_CHOSEN_WALK})\n  if (cell == null) { fail("no cell") }\n  return cell.Value`).replace(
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

/** A project with Pipeline Sheet granted and two of its cells written by a run, Companies!B6 and Companies!C7. */
async function sheetWithTwoCells(fake: DriveFake): Promise<string> {
  const dir = await driveProject(fake);
  await fake.seed([driveFile('test-spreadsheet-001', 'Pipeline Sheet', SPREADSHEET)]);
  grantByRun(dir, ['test-spreadsheet-001']);
  writeFileSync(
    join(dir, 'movements', 'write_cells.mvt'),
    driveProgram(
      'write_cells',
      `  sheet = only(drive-[s:Spreadsheet WHERE s.Title == "Pipeline Sheet"]->)
  if (sheet == null) { fail("no Pipeline Sheet") }
  write sheet-[:Cells]-> { Cell: "Companies!B6", Value: "seed" }
  write sheet-[:Cells]-> { Cell: "Companies!C7", Value: "ok" }`,
    ),
  );
  const written = lf(dir, 'run', 'write_cells');
  assert.equal(written.code, 0, written.out);
  return dir;
}

/** Checks and runs a read of Pipeline Sheet's cells along the hop `hop` (`c:Cells WHERE …`); what it returned, each cell as `address=value`. */
function readCells(dir: string, hop: string): { code: number; out: string; cells: string[] } {
  writeFileSync(
    join(dir, 'movements', 'read_cells.mvt'),
    driveProgram(
      'read_cells',
      `  sheet = only(drive-[s:Spreadsheet WHERE s.Title == "Pipeline Sheet"]->)
  if (sheet == null) { fail("no Pipeline Sheet") }
  cells = sheet-[${hop}]->
  return Text.join(Text.sort(map(cells, (c) => "\${c.Cell}=\${c.Value ?? "blank"}")), " / ")`,
    ),
  );
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const run = lf(dir, 'run', 'read_cells');
  const returned = /returned "(.*)"/.exec(run.out)?.[1];
  return { ...run, cells: returned === undefined || returned === '' ? [] : returned.split(' / ') };
}

test('a cell read returns exactly the cells its WHERE names, in every form the language sends', async () => {
  const fake = await driveFake();
  try {
    const dir = await sheetWithTwoCells(fake);
    const forms: [string, string[]][] = [
      ['c.Cell == "Companies!B6"', ['Companies!B6=seed']],
      ['c.Cell IN ["Companies!B6", "Companies!C7"]', ['Companies!B6=seed', 'Companies!C7=ok']],
      ['List.includes(["Companies!B6", "Companies!C7"], c.Cell)', ['Companies!B6=seed', 'Companies!C7=ok']],
      ['c.Cell == "Companies!B6" OR c.Cell == "Companies!C7"', ['Companies!B6=seed', 'Companies!C7=ok']],
      ['c.Cell IN ["Companies!B6", "Companies!C7"] AND c.Value == "ok"', ['Companies!C7=ok']],
      ['c.Cell == "Companies!D9"', ['Companies!D9=blank']],
    ];
    for (const [where, cells] of forms) {
      const read = readCells(dir, `c:Cells WHERE ${where}`);
      assert.equal(read.code, 0, `${where}\n${read.out}`);
      assert.deepEqual(read.cells, cells, `${where}\n${read.out}`);
    }
  } finally {
    await fake.stop();
  }
});

test('a cell read whose WHERE names no address fails by name, saying which forms it reads', async () => {
  const fake = await driveFake();
  try {
    const dir = await sheetWithTwoCells(fake);
    // The checker refuses a test of Value alone, or of Cell by a call, so what
    // reaches the module with no address is a walk with no WHERE.
    for (const hop of ['c:Cells']) {
      const read = readCells(dir, hop);
      assert.notEqual(read.code, 0, `${hop}\n${read.out}`);
      assert.match(read.out, /Google Sheets reads the Cells of a spreadsheet only by their addresses, and this walk's WHERE names none it can read\. Name them in the WHERE as `c\.Cell == "Sheet1!B2"`, `c\.Cell IN \["Sheet1!B2", "Sheet1!C3"\]`, or an OR of those\./, `${hop}\n${read.out}`);
    }
  } finally {
    await fake.stop();
  }
});
