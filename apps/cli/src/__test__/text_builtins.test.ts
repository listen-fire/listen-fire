// The text built ins modelled on Gleam's `string` (Text.startsWith,
// Text.slice, Text.padStart and the rest), each with its edges, through the
// real tool: a project over a fake CRM whose `Deals` have a `Name` and an
// `Amount` (deals_module), `listen-fire check`, `listen-fire run`, and the
// run's answer read back with `listen-fire runs show`. Every count and cut is
// by what a person sees as one character: a flag, and an accent written as two
// code points, are each one, `Text.length` included. A spelling of another
// language is answered with the built in it means.

import './no_module_process';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { lf, project } from './example';

const HEADER = `crm = connect #crm

`;

// "Café" with its accent written as two code points: an e, then U+0301.
const CAFE = 'Café';
const ACCENT = 'é';
const FLAG = '🇩🇪';

const TEXTS = `${HEADER}function texts(run: <manual-[:Invocations]->>) {
  flag = "${FLAG}"
  cafe = "${CAFE}"
  names = crm-[d:Deals ORDER BY d.Amount DESC]-> {
    return d.Name
  }
  name = first(names) ?? ""
  return {
    length: Text.length(cafe),
    lengthOfFlag: Text.length(flag),
    chunks: Text.chunks("${FLAG}${FLAG}${FLAG}", { size: 2 }),
    chunksOfAccents: Text.chunks("${ACCENT}${ACCENT}${ACCENT}", { size: 2 }),
    splitIntoCharacters: Text.split(cafe, ""),
    startsWith: Text.startsWith(name, "Os"),
    startsWithEmpty: Text.startsWith(name, ""),
    startsWithOtherCase: Text.startsWith(name, "os"),
    endsWith: Text.endsWith(cafe, "${ACCENT}"),
    endsWithHalfACharacter: Text.endsWith(cafe, "e"),
    endsWithEmpty: Text.endsWith(cafe, ""),
    replaceAll: Text.replaceAll("a-b-c", "-", "+"),
    replaceAllOfEmpty: Text.replaceAll("abc", "", "+"),
    replaceAllAsWritten: Text.replaceAll("a.a", "a", "$&"),
    replaceAllOfHalfACharacter: Text.replaceAll(cafe, "e", "o"),
    trimStart: Text.trimStart("  a  "),
    trimStartOfAbsent: Text.trimStart(Text.first("")),
    trimEnd: Text.trimEnd("  a  "),
    removePrefix: Text.removePrefix("Re: Hi", "Re: "),
    removePrefixNotThere: Text.removePrefix("Hi", "Re: "),
    removeSuffix: Text.removeSuffix("report.pdf", ".pdf"),
    removeSuffixNotThere: Text.removeSuffix("report", ".pdf"),
    crop: Text.crop("The Lone Gunmen", "Lone"),
    cropNotThere: Text.crop("The Lone Gunmen", "Solo"),
    splitOnce: Text.splitOnce("a=b=c", "="),
    splitOnceNotThere: Text.splitOnce("abc", "="),
    repeat: Text.repeat("ab", 3),
    repeatNone: Text.repeat("ab", 0),
    repeatNegative: Text.repeat("ab", -1),
    capitalise: Text.capitalise("hELLO"),
    capitaliseAccent: Text.capitalise("${ACCENT}cole"),
    capitaliseEmpty: Text.capitalise(""),
    first: Text.first("${FLAG}x"),
    firstOfEmpty: Text.first(""),
    last: Text.last(cafe),
    lastOfEmpty: Text.last(""),
    slice: Text.slice(cafe, 1, -1),
    sliceToEnd: Text.slice(cafe, 2),
    sliceFromEnd: Text.slice(cafe, -2),
    sliceStartPastEnd: Text.slice(cafe, 3, 1),
    dropStart: Text.dropStart(cafe, 1),
    dropStartNone: Text.dropStart(cafe, 0),
    dropStartPastLength: Text.dropStart(cafe, 9),
    dropEnd: Text.dropEnd(cafe, 1),
    dropEndNegative: Text.dropEnd(cafe, -1),
    padStart: Text.padStart("7", 3, "0"),
    padStartCut: Text.padStart("7", 4, "ab"),
    padStartLongEnough: Text.padStart("abc", 2, "0"),
    padStartEmptyPad: Text.padStart("7", 3, ""),
    padStartFlag: Text.padStart(flag, 3, "-"),
    padEnd: Text.padEnd("7", 3, "0"),
    padEndCut: Text.padEnd("7", 4, "ab"),
    reverse: Text.reverse(cafe),
    reverseFlag: Text.reverse("a${FLAG}"),
    popGrapheme: Text.popGrapheme("${FLAG}x"),
    popGraphemeOfEmpty: Text.popGrapheme(""),
    toGraphemes: Text.toGraphemes(cafe),
    toGraphemesOfEmpty: Text.toGraphemes(""),
    toCodePoints: Text.toCodePoints("${ACCENT}"),
    toCodePointsOfEmpty: Text.toCodePoints(""),
    fromCodePoint: Text.fromCodePoint([67, 97, 102, 101, 769]),
    fromCodePointOfHalfAPair: Text.fromCodePoint([55357]),
    fromCodePointOfNone: Text.fromCodePoint([]),
    before: name < "Z",
    after: name > "Z",
  }
}

listen to manual-[:Invocations]-> fire texts
`;

const ANSWERS = {
  length: 4,
  lengthOfFlag: 1,
  chunks: [`${FLAG}${FLAG}`, FLAG],
  chunksOfAccents: [`${ACCENT}${ACCENT}`, ACCENT],
  splitIntoCharacters: ['C', 'a', 'f', ACCENT],
  startsWith: true,
  startsWithEmpty: true,
  startsWithOtherCase: false,
  endsWith: true,
  endsWithHalfACharacter: false,
  endsWithEmpty: true,
  replaceAll: 'a+b+c',
  replaceAllOfEmpty: 'abc',
  replaceAllAsWritten: '$&.$&',
  replaceAllOfHalfACharacter: CAFE,
  trimStart: 'a  ',
  trimStartOfAbsent: null,
  trimEnd: '  a',
  removePrefix: 'Hi',
  removePrefixNotThere: 'Hi',
  removeSuffix: 'report',
  removeSuffixNotThere: 'report',
  crop: 'Lone Gunmen',
  cropNotThere: 'The Lone Gunmen',
  splitOnce: ['a', 'b=c'],
  splitOnceNotThere: null,
  repeat: 'ababab',
  repeatNone: '',
  repeatNegative: '',
  capitalise: 'Hello',
  capitaliseAccent: 'École',
  capitaliseEmpty: '',
  first: FLAG,
  firstOfEmpty: null,
  last: ACCENT,
  lastOfEmpty: null,
  slice: 'af',
  sliceToEnd: `f${ACCENT}`,
  sliceFromEnd: `f${ACCENT}`,
  sliceStartPastEnd: '',
  dropStart: `af${ACCENT}`,
  dropStartNone: CAFE,
  dropStartPastLength: '',
  dropEnd: 'Caf',
  dropEndNegative: CAFE,
  padStart: '007',
  padStartCut: 'aba7',
  padStartLongEnough: 'abc',
  padStartEmptyPad: '7',
  padStartFlag: `--${FLAG}`,
  padEnd: '700',
  padEndCut: '7aba',
  reverse: `${ACCENT}faC`,
  reverseFlag: `${FLAG}a`,
  popGrapheme: [FLAG, 'x'],
  popGraphemeOfEmpty: null,
  toGraphemes: ['C', 'a', 'f', ACCENT],
  toGraphemesOfEmpty: [],
  toCodePoints: [101, 769],
  toCodePointsOfEmpty: [],
  fromCodePoint: CAFE,
  fromCodePointOfHalfAPair: null,
  fromCodePointOfNone: '',
  before: true,
  after: false,
};

/** The example project with the fake CRM in place of its movements, and `program` its one file. */
function dealsProject(program: string): string {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  const folder = join(dir, 'externals/crm');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, 'deals_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: crm\nkind: adapter\ncommand: [node, serve.mjs]\n');
  writeFileSync(join(dir, 'movements/texts.mvt'), program);
  return dir;
}

function runId(out: string): string {
  const id = /^run (\S+) /m.exec(out)?.[1];
  assert.ok(id !== undefined, out);
  return id;
}

test('every text built in checks clean, runs, and counts a flag and an accent written as two code points as one character each', () => {
  const dir = dealsProject(TEXTS);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, / 0 error\(s\)/);
  const ran = lf(dir, 'run', 'texts');
  assert.equal(ran.code, 0, ran.out);
  const shown = lf(dir, 'runs', 'show', runId(ran.out), '--json');
  assert.equal(shown.code, 0, shown.out);
  const run = (JSON.parse(shown.out) as { run: { status: string; returned: { value: unknown } } }).run;
  assert.equal(run.status, 'completed', shown.out);
  assert.deepEqual(run.returned.value, ANSWERS);
});

const WRONG = `${HEADER}function wrong(run: <manual-[:Invocations]->>) {
  t = "abc"
  a = Text.starts_with(t, "a")
  b = Text.replace(t, "a", "b")
  c = Text.capitalize(t)
  d = Text.fromCodepoints([65])
  e = Text.substring(t, 1, 2)
  f = Text.padLeft(t, 5, "0")
  g = Text.lstrip(t)
  h = Text.repeat(t, 1.5)
  i = Text.startsWith(Text.first(t), "a")
  j = reverse(t)
  k = repeat(t, 2)
  l = last(t)
  return a
}

listen to manual-[:Invocations]-> fire wrong
`;

test('another language spelling of a text built in is refused with the built in it means', () => {
  const dir = dealsProject(WRONG);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 1, checked.out);
  const said = (line: number, code: string, message: string) =>
    assert.ok(new RegExp(`texts\\.mvt:${line}:[^\\n]*${code}`).test(checked.out) && checked.out.includes(`${code} ${message}`), `${line}: ${message}\n${checked.out}`);
  said(5, 'MOV_V5_UNKNOWN_MEMBER', '`Text` has no member `starts_with` — did you mean `Text.startsWith`?');
  said(6, 'MOV_V5_UNKNOWN_MEMBER', '`Text` has no member `replace` — replace every match in a text with `Text.replaceAll(text, each, with)`');
  said(7, 'MOV_V5_UNKNOWN_MEMBER', '`Text` has no member `capitalize` — upper case the first character of a text and lower case the rest with `Text.capitalise(text)`');
  said(8, 'MOV_V5_UNKNOWN_MEMBER', '`Text` has no member `fromCodepoints` — make a text from its code points with `Text.fromCodePoint(numbers)`');
  said(9, 'MOV_V5_UNKNOWN_MEMBER', '`Text` has no member `substring` — take the part of a text from a start up to, not including, an end with `Text.slice(text, start, end?)`');
  said(10, 'MOV_V5_UNKNOWN_MEMBER', '`Text` has no member `padLeft` — pad the start of a text to a length with `Text.padStart(text, length, pad)`');
  said(11, 'MOV_V5_UNKNOWN_MEMBER', '`Text` has no member `lstrip` — remove the whitespace at the start of a text with `Text.trimStart(text)`');
  said(12, 'MOV_STDLIB_ARG_INVALID', 'Text.repeat takes a whole number here');
  assert.ok(new RegExp('texts\\.mvt:13:[^\\n]*Text\\.startsWith').test(checked.out), checked.out);
  for (const [line, member] of [[14, 'reverse'], [15, 'repeat']] as const) {
    said(line, 'MOV_FUNCTION_UNKNOWN', `Unknown function '${member}' — '${member}' is in more than one place, \`Text.${member}\` and \`List.${member}\`: write the one that takes this value`);
  }
  said(16, 'MOV_V5_SPELLING', 'the retired spelling `last` is written `Text.last` or `List.last`: write the one that takes this value');
});

const LONG = `${HEADER}function long(run: <manual-[:Invocations]->>) {
  return Text.repeat("ab", 100000000)
}

listen to manual-[:Invocations]-> fire long
`;

test('a text repeated past the size one text may have fails the run with the text limit before building it', () => {
  const dir = dealsProject(LONG);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const ran = lf(dir, 'run', 'long');
  assert.equal(ran.code, 1, ran.out);
  assert.ok(ran.out.includes('MOVENG_LIMIT_TEXT_SIZE'), ran.out);
  assert.ok(ran.out.includes('Text.repeat'), ran.out);
});

const FRACTION = `${HEADER}function fraction(run: <manual-[:Invocations]->>) {
  half = Number.max(0.5, 0)
  return Text.dropStart("abc", half)
}

listen to manual-[:Invocations]-> fire fraction
`;

test('a count worked out with a fraction fails the run, naming the count', () => {
  const dir = dealsProject(FRACTION);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const ran = lf(dir, 'run', 'fraction');
  assert.equal(ran.code, 1, ran.out);
  assert.ok(ran.out.includes('Text.dropStart') && ran.out.includes('count') && ran.out.includes('whole number'), ran.out);
});
