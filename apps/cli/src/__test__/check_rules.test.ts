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

function runId(out: string): string {
  const id = /^run (\S+) /m.exec(out)?.[1];
  assert.ok(id !== undefined, out);
  return id;
}

const SCORE = `function score(d: <crm-[:Deals]->>) {
  return d.Amount * d.Weight
}

`;

test("a function of the record in a walk's ORDER BY and WHERE is refused once each, naming the form that works, and that form answers", () => {
  const dir = dealsProject(`${HEADER}${SCORE}function ranked(run: <manual-[:Invocations]->>) {
  ordered = crm-[d:Deals ORDER BY score(d) DESC]-> {
    return d.Name
  }
  kept = crm-[d:Deals WHERE score(d) > 110 ORDER BY d.Name]-> {
    return d.Name
  }
  return { ordered: ordered, kept: kept }
}

listen to manual-[:Invocations]-> fire ranked
`);
  const checked = lf(dir, 'check');
  assert.notEqual(checked.code, 0, checked.out);
  const refused = checked.out.match(/error MOV_CALL_NESTED 'score\(…\)' is not run inside a walk's WHERE or ORDER BY.* Call it in the walk's block instead/g) ?? [];
  assert.equal(refused.length, 2, checked.out);
  assert.match(checked.out, / 2 error\(s\)/);

  const after = dealsProject(`${HEADER}${SCORE}function ranked(run: <manual-[:Invocations]->>) {
  scored = crm-[d:Deals ORDER BY d.Name]-> {
    return { r: d.Name, s: score(d) }
  }
  return { ordered: map(Number.sort(scored, (x) => x.s, { order: "desc" }), (x) => x.r), kept: map(filter(scored, (x) => x.s > 110), (x) => x.r) }
}

listen to manual-[:Invocations]-> fire ranked
`);
  const clean = lf(after, 'check');
  assert.equal(clean.code, 0, clean.out);
  const ran = lf(after, 'run', 'ranked');
  assert.equal(ran.code, 0, ran.out);
  const shown = lf(after, 'runs', 'show', runId(ran.out), '--json');
  const run = (JSON.parse(shown.out) as { run: { status: string; returned: { value: Record<string, string[]> } } }).run;
  assert.equal(run.status, 'completed', shown.out);
  assert.deepEqual(run.returned.value, { ordered: ['beta', 'gamma', 'alpha', 'delta'], kept: ['beta', 'gamma'] });
});

// What the language's owner ruled (a function of the record is taken there,
// run by the engine once per record) waits on the engine: a function's body
// run inside a walk can be cancelled or suspended, and a walk's reading can
// today only fail.
test("a walk is ordered and filtered by the program's own function of the record, as sorting and filtering after the walk answers", { todo: 'the engine cannot run a function inside a walk yet' }, () => {
  const dir = dealsProject(`${HEADER}${SCORE}function ranked(run: <manual-[:Invocations]->>) {
  ordered = crm-[d:Deals ORDER BY score(d) DESC]-> {
    return d.Name
  }
  kept = crm-[d:Deals WHERE score(d) > 110 ORDER BY d.Name]-> {
    return d.Name
  }
  scored = crm-[d:Deals ORDER BY d.Name]-> {
    return { n: d.Name, s: score(d) }
  }
  sorted = Number.sort(scored, (r) => r.s, { order: "desc" })
  big = filter(scored, (r) => r.s > 110)
  return { ordered: ordered, kept: kept, sorted: map(sorted, (r) => r.n), big: map(big, (r) => r.n) }
}

listen to manual-[:Invocations]-> fire ranked
`);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, /warning MOV_HOP_FILTER_ENGINE Every run reads all of 'Deals' to apply this WHERE/);
  assert.match(checked.out, / 0 error\(s\)/);
  const ran = lf(dir, 'run', 'ranked');
  assert.equal(ran.code, 0, ran.out);
  const shown = lf(dir, 'runs', 'show', runId(ran.out), '--json');
  assert.equal(shown.code, 0, shown.out);
  const run = (JSON.parse(shown.out) as { run: { status: string; returned: { value: Record<string, string[]> } } }).run;
  assert.equal(run.status, 'completed', shown.out);
  const answer = run.returned.value;
  assert.deepEqual(answer.ordered, ['beta', 'gamma', 'alpha', 'delta']);
  assert.deepEqual(answer.ordered, answer.sorted);
  assert.deepEqual(answer.kept, ['beta', 'gamma']);
  assert.deepEqual(answer.kept, answer.big);
});

test("a function that can wait is refused in a walk's ORDER BY with the forms that work, as one error", () => {
  const dir = dealsProject(`${HEADER}function later(d: <crm-[:Deals]->>) {
  await sleep(1d)
  return d.Amount
}

function ranked(run: <manual-[:Invocations]->>) {
  ordered = crm-[d:Deals ORDER BY later(d) DESC]-> {
    return d.Name
  }
  return ordered
}

listen to manual-[:Invocations]-> fire ranked
`);
  const checked = lf(dir, 'check');
  assert.notEqual(checked.code, 0, checked.out);
  assert.match(checked.out, /error MOV_CALL_NESTED 'later\(…\)' may wait .* Call it in the walk's block instead.*`Number\.sort\(list, \(x\) => x\.s\)`/);
  assert.doesNotMatch(checked.out, /MOV_UNKNOWN_PROPERTY/);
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
