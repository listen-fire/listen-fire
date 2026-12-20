// `listen-fire check` on a project that still imports `google_sheets` once Google Drive is added: Drive's manifest says it
// replaces `google_sheets`, the catalog carries that, and the checker names Drive and the credential command. `check`
// reads only the modules some file imports, so the project also has a program that imports Google Drive.

import './no_module_process';
import assert from 'node:assert/strict';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfSync } from './example';
import { driveFake, driveProgram, driveProject, type DriveFake } from './google_drive_fixture';

let fake: DriveFake | undefined;
after(async () => fake?.stop());

const RETIRED = 'error MOV_ADAPTER_RETIRED `google_sheets` is now part of `google_drive`: change the import and the connect to `google_drive`, and add the credential again with `listen-fire credential add --module @lf/google-drive`';

const OLD_SHEETS = `import { google_sheets } from adapters
import { henry_drive } from credentials

pipeline = connect google_sheets using henry_drive { spreadsheet: "Pipeline Sheet" }

function old_sheets(run: <manual-[:Invocations]->>) {
  return 1
}

listen to manual-[:Invocations]-> fire old_sheets
`;

test('check names Google Drive and its credential command for a program that still imports google_sheets', async () => {
  fake = await driveFake();
  const dir = await driveProject(fake);
  writeFileSync(join(dir, 'movements', 'drive_files.mvt'), driveProgram('drive_files', '  return 1'));
  writeFileSync(join(dir, 'movements', 'old_sheets.mvt'), OLD_SHEETS);
  const checked = lfSync(dir, 'check');
  assert.equal(checked.code, 1, checked.out);
  const lines = checked.out.split('\n').filter((line) => line.includes('MOV_ADAPTER_RETIRED'));
  assert.ok(lines.length >= 1, checked.out);
  assert.ok(lines.every((line) => line.includes('/movements/old_sheets.mvt:') && line.endsWith(RETIRED)), checked.out);
});
