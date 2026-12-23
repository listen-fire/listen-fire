// A hop's WHERE that decides which list an organisation's entry is on, with
// the deciding test written after a step only the Deals list's entries
// declare, under listen-fire, against a module that labels its lists in the
// walk and stamps every entry as the general type (labelled_lists_module).
// `listen-fire check` narrows the hop to the Deals list and types the step as
// exactly one company; `listen-fire run` must test the deciding part first, so
// the Portfolio entry, which has no company, is dropped before the step off it
// and the run returns the Deals entry's status.

import assert from 'node:assert/strict';
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf } from './example';
import { RELEASE } from './release';

const MOVEMENT = (deciding: string) => `import { lists } from adapters

crm = connect lists

function Deal (run: <manual-[:Invocations]->>) {
  return { s: only(crm-[o:Organization WHERE o.Name == run.Text]->-[le:\`List Entries\` WHERE le-[:Company]->.Name == "Veltha" AND ${deciding}]->)?.Status }
}
listen to manual-[:Invocations]-> fire Deal
`;

function listsProject(movement: string): string {
  const dir = mkdtempSync(join(tmpdir(), 'lf-lists-'));
  writeFileSync(join(dir, 'lf.yaml'), `engine: ${RELEASE}\nmovements: movements\nexternals: externals\n`);
  const folder = join(dir, 'externals/lists');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, 'labelled_lists_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: lists\nkind: adapter\ncommand: [node, serve.mjs]\n');
  mkdirSync(join(dir, '.lf'));
  writeFileSync(join(dir, '.lf/secrets.yaml'), '{}\n');
  chmodSync(join(dir, '.lf/secrets.yaml'), 0o600);
  mkdirSync(join(dir, 'movements'));
  writeFileSync(join(dir, 'movements/deal.mvt'), movement);
  return dir;
}

test('the test that decides an entry is on the Deals list is applied first, wherever it is written', () => {
  const forms = ['le.listName == "Master Deals List"', 'le.listName IN ["Master Deals List"]', 'le.listName != "Portfolio"', 'le.Id == "2"'];
  for (const deciding of forms) {
    const dir = listsProject(MOVEMENT(deciding));
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 0, checked.out);
    const ran = lf(dir, 'run', 'Deal', '--text', 'Veltha');
    assert.equal(ran.code, 0, `${deciding}\n${ran.out}`);
    assert.match(ran.out, /returned \{"s":"Open"\}/, ran.out);
  }
});

test('a test that leaves two lists narrows to neither, so a step only one declares is refused at the check', () => {
  const dir = listsProject(MOVEMENT('le.listName != "No Such List"'));
  const checked = lf(dir, 'check');
  assert.notEqual(checked.code, 0, checked.out);
  assert.match(checked.out, /Company/, checked.out);
});
