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

/** The checked project's run of `ranked`, by `listen-fire run` with `more`, and the value it returned. */
function ranked(dir: string, ...more: string[]): Record<string, unknown> {
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, / 0 error\(s\)/);
  const ran = lf(dir, 'run', 'ranked', ...more);
  assert.equal(ran.code, 0, ran.out);
  const shown = lf(dir, 'runs', 'show', runId(ran.out), '--json');
  assert.equal(shown.code, 0, shown.out);
  const run = (JSON.parse(shown.out) as { run: { status: string; returned: { value: Record<string, unknown> } } }).run;
  assert.equal(run.status, 'completed', shown.out);
  return run.returned.value;
}

/** A project whose `ranked` returns `answer` after `body`, `functions` declared before it. */
function rankedProject(functions: string, body: string, answer: string): string {
  return dealsProject(`${HEADER}${SCORE}${functions}function ranked(run: <manual-[:Invocations]->>) {
${body}
  return ${answer}
}

listen to manual-[:Invocations]-> fire ranked
`);
}

const ORDERED = `  ordered = crm-[d:Deals ORDER BY ranking(d) DESC]-> {
    return d.Name
  }`;

test("a walk's ORDER BY takes a function that reads a related record, and one that calls another function", () => {
  const lead = `function lead(d: <crm-[:Deals]->>) {
  peers = d-[p:Peers]-> {
    return p.Amount
  }
  return Number.sum(peers)
}

`;
  // Each deal's peer is the next deal: alpha 40, beta 60, gamma 10, delta 100.
  assert.deepEqual(ranked(rankedProject(`${lead}function ranking(d: <crm-[:Deals]->>) {\n  return lead(d)\n}\n\n`, ORDERED, 'ordered')), ['delta', 'beta', 'alpha', 'gamma']);
  // The score plus the peer's amount: alpha 140, beta 260, gamma 130, delta 190.
  assert.deepEqual(ranked(rankedProject(`${lead}function ranking(d: <crm-[:Deals]->>) {\n  return score(d) + lead(d)\n}\n\n`, ORDERED, 'ordered')), ['beta', 'delta', 'alpha', 'gamma']);
});

test("a walk's ORDER BY that draws at random orders the same under the same seed", () => {
  const dir = rankedProject(`function ranking(d: <crm-[:Deals]->>) {\n  return Number.random(1000000)\n}\n\n`, ORDERED, 'ordered');
  const first = ranked(dir, '--seed', '7');
  assert.deepEqual([...(first as unknown as string[])].sort(), ['alpha', 'beta', 'delta', 'gamma']);
  assert.deepEqual(ranked(dir, '--seed', '7'), first);
});

test('a LIMIT after an ORDER BY the engine computes keeps the top of all the records', () => {
  const dir = rankedProject('', `  top = crm-[d:Deals ORDER BY score(d) DESC LIMIT 3]-> {
    return d.Name
  }`, 'top');
  assert.deepEqual(ranked(dir), ['beta', 'gamma', 'alpha']);
});

test('a fold, an EXISTS and a walk bound to a name take the call in their WHERE', () => {
  const dir = rankedProject('', `  n = count(crm-[d:Deals WHERE score(d) > 110]->)
  some = exists(crm-[d:Deals WHERE score(d) > 150]->)
  none = exists(crm-[d:Deals WHERE score(d) > 500]->)
  big = crm-[d:Deals WHERE score(d) > 110 ORDER BY d.Name]->`, '{ n: n, some: some, none: none, big: map(big, (x) => x.Name) }');
  assert.deepEqual(ranked(dir), { n: 2, some: true, none: false, big: ['beta', 'gamma'] });
});

/** The one error a check of `ranked` ordering by `ranking`, declared as `functions`, finds. */
function refusal(functions: string): string {
  const dir = rankedProject(functions, ORDERED, 'ordered');
  const checked = lf(dir, 'check');
  assert.notEqual(checked.code, 0, checked.out);
  assert.match(checked.out, / 1 error\(s\)/);
  const found = /error MOV_CALL_NESTED (.*)/.exec(checked.out)?.[1];
  assert.ok(found !== undefined, checked.out);
  assert.match(found, /Call it in the walk's block instead, returning each record with its answer .* and sort or filter that list after the walk/);
  return found;
}

test("a function that writes, links or starts a run is refused in a walk's ORDER BY, saying which, as one error", () => {
  assert.match(refusal(`function ranking(d: <crm-[:Deals]->>) {\n  write crm-[:Deals]-> { Stage: "Seen" }\n  return d.Amount\n}\n\n`), /^'ranking\(…\)' writes to crm, and a walk's WHERE and ORDER BY are read once per record, so only a function that changes nothing is taken there\./);
  assert.match(refusal(`function ranking(d: <crm-[:Deals]->>) {\n  link d -[:Peers]-> d\n  return d.Amount\n}\n\n`), /^'ranking\(…\)' links records on crm, and a walk's WHERE/);
  assert.match(refusal(`function noted(n: <number>) {\n  return n\n}\n\nfunction ranking(d: <crm-[:Deals]->>) {\n  fire noted(d.Amount)\n  return d.Amount\n}\n\n`), /^'ranking\(…\)' starts 'noted' as a run of its own, and a walk's WHERE/);
});

test("a walk is ordered and filtered by the program's own function of the record, as sorting and filtering after the walk answers", () => {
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
