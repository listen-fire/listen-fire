// Three rules of the check, through the real tool: a project over a fake CRM
// whose `Deals` have a `Name`, a writable text `Stage`, an `Amount` and a
// `Weight` (check_rules_module), `listen-fire check`, and where it checks
// clean `listen-fire run` with the answer read back by `listen-fire runs show`.

import './no_module_process';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { lf, project } from './example';

const HEADER = `crm = connect #crm

`;

/** The example project with the fake CRM in place of its movements, and `program` its one file. */
function dealsProject(program: string): string {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  const folder = join(dir, 'externals/crm');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, 'check_rules_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: crm\nkind: adapter\ncommand: [node, serve.mjs]\n');
  writeFileSync(join(dir, 'movements/rules.mvt'), program);
  return dir;
}

test('a number written to a text field is refused, naming Number.toText', () => {
  const dir = dealsProject(`${HEADER}function stage(run: <manual-[:Invocations]->>) {
  write crm-[:Deals]-> { Stage: 3 }
}

listen to manual-[:Invocations]-> fire stage
`);
  const checked = lf(dir, 'check');
  assert.notEqual(checked.code, 0, checked.out);
  assert.match(checked.out, /MOV_WRITE_FIELD_TYPE 'Stage' on .* is text, but this expression produces number — write the text it should be: `Number\.toText\(…\)`/);
  assert.match(checked.out, / 1 error\(s\)/);
});

test('a call on a name nothing defines is refused at check, in a branch no run reaches too', () => {
  const dir = dealsProject(`${HEADER}function go(run: <manual-[:Invocations]->>) {
  if (false) {
    x = Math.max(1, 2)
  }
}

listen to manual-[:Invocations]-> fire go
`);
  const checked = lf(dir, 'check');
  assert.notEqual(checked.code, 0, checked.out);
  assert.match(checked.out, /MOV_FUNCTION_UNKNOWN Unknown function 'Math\.max' — .*`Number\.max\(a, b\)`/);
  assert.match(checked.out, / 1 error\(s\)/);
});
