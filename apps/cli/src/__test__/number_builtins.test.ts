// The number built ins modelled on Gleam's `int` and `float` (Number.pow,
// Number.max and the rest), each with its edges, through the real tool: a
// project over a fake CRM whose `Deals` have a `Name` and an `Amount`
// (deals_module), `listen-fire check`, `listen-fire run`, and the run's answer
// read back with `listen-fire runs show`. A spelling of another language
// (`**`, `Number.power`, `Math.max`) is answered with the built in's name.

import './no_module_process';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { lf, project } from './example';

const HEADER = `crm = connect #crm

`;

const NUMBERS = `${HEADER}function numbers(run: <manual-[:Invocations]->>) {
  amounts = crm-[d:Deals]-> {
    return d.Amount
  }
  close = Number.looselyEquals(1, 1.05, 0.1)
  never = Number.looselyEquals(1, 1, -1)
  return {
    pow: Number.pow(2, 10),
    powOfNegativeFraction: Number.pow(-8, 0.5),
    powOfZeroToNegative: Number.pow(0, -1),
    powPastLargest: Number.pow(10, 400),
    max: Number.max(3, 7),
    maxOfProduct: Number.max(Number.product(amounts), 7),
    min: Number.min(3, 7),
    modulo: Number.modulo(-3, 2),
    moduloOfFraction: Number.modulo(5.5, -2),
    moduloByZero: Number.modulo(5, 0),
    trunc: Number.trunc(-1.5),
    sqrt: Number.sqrt(16),
    sqrtBelowZero: Number.sqrt(-4),
    exp: Number.exp(0),
    expPastLargest: Number.exp(1000),
    log: Number.log(1),
    logOfZero: Number.log(0),
    logBelowZero: Number.log(-1),
    product: Number.product(amounts),
    productOfNone: Number.product([]),
    looselyEquals: close,
    looselyEqualsNegativeTolerance: never,
    booleansDiffer: close != never,
    booleansSame: close == never,
    toBaseText: Number.toBaseText(255, 16),
    toBaseTextNegative: Number.toBaseText(-10, 2),
    toBaseTextBaseTooLarge: Number.toBaseText(10, 37),
    toBaseTextFraction: Number.toBaseText(1.5, 2),
    baseParse: Number.baseParse("ff", 16),
    baseParseNegative: Number.baseParse("-1010", 2),
    baseParseNotInBase: Number.baseParse("12", 2),
    baseParseBaseTooSmall: Number.baseParse("1", 1),
    bitwiseAnd: Number.bitwiseAnd(12, 10),
    bitwiseOr: Number.bitwiseOr(12, 10),
    bitwiseExclusiveOr: Number.bitwiseExclusiveOr(12, 10),
    bitwiseNot: Number.bitwiseNot(5),
    bitwiseShiftLeft: Number.bitwiseShiftLeft(1, 4),
    bitwiseShiftLeftPastLargest: Number.bitwiseShiftLeft(1, 53),
    bitwiseShiftRight: Number.bitwiseShiftRight(-16, 2),
    bitwiseAndOfFraction: Number.bitwiseAnd(1.5, 1),
  }
}

listen to manual-[:Invocations]-> fire numbers
`;

const ANSWERS = {
  pow: 1024,
  powOfNegativeFraction: null,
  powOfZeroToNegative: null,
  powPastLargest: null,
  max: 7,
  maxOfProduct: 30,
  min: 3,
  modulo: 1,
  moduloOfFraction: -0.5,
  moduloByZero: null,
  trunc: -1,
  sqrt: 4,
  sqrtBelowZero: null,
  exp: 1,
  expPastLargest: null,
  log: 0,
  logOfZero: null,
  logBelowZero: null,
  product: 30,
  productOfNone: 1,
  looselyEquals: true,
  looselyEqualsNegativeTolerance: false,
  booleansDiffer: true,
  booleansSame: false,
  toBaseText: 'FF',
  toBaseTextNegative: '-1010',
  toBaseTextBaseTooLarge: null,
  toBaseTextFraction: null,
  baseParse: 255,
  baseParseNegative: -10,
  baseParseNotInBase: null,
  baseParseBaseTooSmall: null,
  bitwiseAnd: 8,
  bitwiseOr: 14,
  bitwiseExclusiveOr: 6,
  bitwiseNot: -6,
  bitwiseShiftLeft: 16,
  bitwiseShiftLeftPastLargest: null,
  bitwiseShiftRight: -4,
  bitwiseAndOfFraction: null,
};

/** The example project with the fake CRM in place of its movements, and `program` its one file. */
function dealsProject(program: string): string {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  const folder = join(dir, 'externals/crm');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, 'deals_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: crm\nkind: adapter\ncommand: [node, serve.mjs]\n');
  writeFileSync(join(dir, 'movements/numbers.mvt'), program);
  return dir;
}

function runId(out: string): string {
  const id = /^run (\S+) /m.exec(out)?.[1];
  assert.ok(id !== undefined, out);
  return id;
}

test('every number built in checks clean, runs, and answers as Gleam does at its edges', () => {
  const dir = dealsProject(NUMBERS);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, / 0 error\(s\)/);
  const ran = lf(dir, 'run', 'numbers');
  assert.equal(ran.code, 0, ran.out);
  const shown = lf(dir, 'runs', 'show', runId(ran.out), '--json');
  assert.equal(shown.code, 0, shown.out);
  const run = (JSON.parse(shown.out) as { run: { status: string; returned: { value: unknown } } }).run;
  assert.equal(run.status, 'completed', shown.out);
  assert.deepEqual(run.returned.value, ANSWERS);
});

const WRONG = `${HEADER}function wrong(run: <manual-[:Invocations]->>) {
  a = Number.power(2, 8)
  b = 2 ** 8
  c = Number.max([1, 2])
  d = Number.largest(1, 2)
  e = Number.squareRoot(4)
  f = pow(2, 8)
  g = Number.square_root(16)
  return a
}

listen to manual-[:Invocations]-> fire wrong
`;

test('another language spelling of a number built in is refused with the built in it means', () => {
  const dir = dealsProject(WRONG);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 1, checked.out);
  const said = (line: number, code: string, message: string) =>
    assert.ok(checked.out.includes(`numbers.mvt:${line}:`) && checked.out.includes(`${code} ${message}`), `${line}: ${message}\n${checked.out}`);
  said(4, 'MOV_V5_UNKNOWN_MEMBER', '`Number` has no member `power` — raise a number to a power with `Number.pow(base, exponent)`');
  said(5, 'MOV_EXPR_PARSE', 'there is no `**` operator — raise a number to a power with `Number.pow(base, exponent)`');
  said(6, 'MOV_EXPR_PARSE', 'Number.max(a, b) takes 2 arguments, got 1 — the largest of a list is `Number.largest(list)`');
  said(7, 'MOV_EXPR_PARSE', 'Number.largest(list) takes 1 argument, got 2 — the larger of two numbers is `Number.max(a, b)`');
  said(8, 'MOV_V5_UNKNOWN_MEMBER', "`Number` has no member `squareRoot` — take a number's square root with `Number.sqrt(x)`");
  said(9, 'MOV_FUNCTION_UNKNOWN', "Unknown function 'pow' — raise a number to a power with `Number.pow(base, exponent)`");
  said(10, 'MOV_V5_UNKNOWN_MEMBER', "`Number` has no member `square_root` — take a number's square root with `Number.sqrt(x)`");
});

const MATH = `${HEADER}function wrong(run: <manual-[:Invocations]->>) {
  return Math.max(1, 2)
}

listen to manual-[:Invocations]-> fire wrong
`;

// Nothing binds `Math`, so the check refuses the call; the run's own failure stays as the last line of defence (the engine's tests).
test('a call of Math.max is refused at check naming Number.max and Number.largest', () => {
  const dir = dealsProject(MATH);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 1, checked.out);
  assert.ok(
    checked.out.includes("MOV_FUNCTION_UNKNOWN Unknown function 'Math.max' — take the larger of two numbers with `Number.max(a, b)`, or the largest of a list with `Number.largest(list)`"),
    checked.out,
  );
});
