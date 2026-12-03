// Step recording through `listen-fire run` and `listen-fire runs show`
// (docs/contracts/run-trace.md), over movements/step_recording: `main`
// listens to the CRM's companies and fires `welcome` from `lib/welcome`,
// which binds a line worded by `lib/greeting`, writes it under a condition,
// sleeps, and writes a follow-up; `by_hand` fires `lib/greeting`'s `croak` as
// `frog`. A CLI run records nothing new unless `--record` says so, and keeps
// its level for its resume. Over movements/graph_recording, `graphloop`
// fills a graph it built from a function `map` calls over 25 items, then
// maps over it.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { lf, project } from './example';

interface Shown {
  run: { trace: Array<Record<string, unknown>> };
}

/** A run of `main` on the company event, parked on its sleep and resumed:
 *  its id. */
function welcomed(dir: string, ...record: string[]): string {
  const run = lf(dir, 'run', '--event', 'events/company_created.json', ...record);
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /main:welcome parked/);
  const runId = /^run (\S+) /m.exec(run.out)?.[1] ?? '';
  const resumed = lf(dir, 'resume', runId);
  assert.equal(resumed.code, 0, resumed.out);
  assert.match(resumed.out, /main:welcome completed/);
  return runId;
}

function shown(dir: string, runId: string): { text: string; json: Shown } {
  const text = lf(dir, 'runs', 'show', runId);
  assert.equal(text.code, 0, text.out);
  const json = lf(dir, 'runs', 'show', runId, '--json');
  assert.equal(json.code, 0, json.out);
  return { text: text.out, json: JSON.parse(json.out) as Shown };
}

/** Each pattern matches the text, each after the one before. */
function inOrder(text: string, patterns: RegExp[]): void {
  let from = 0;
  for (const pattern of patterns) {
    const found = new RegExp(pattern.source, pattern.flags.includes('g') ? pattern.flags : `${pattern.flags}g`);
    found.lastIndex = from;
    const match = found.exec(text);
    assert.ok(match !== null, `${pattern} after offset ${from} in:\n${text}`);
    from = match.index + match[0].length;
  }
}

test('listen-fire run --record places places each step, across its park, and shows no value', () => {
  const dir = project('step_recording');
  const runId = welcomed(dir, '--record', 'places');
  const { text, json } = shown(dir, runId);
  // One write before the park and one after: each is its own segment's first.
  const writes = json.run.trace.filter((entry) => entry.kind === 'write');
  assert.deepEqual(writes.map((entry) => entry.writeIndex), [0, 0]);
  inOrder(text, [
    /^ {2}lib\/welcome:6 {2}statement$/m,
    /^ {2}lib\/welcome:6 {2}call greeting$/m,
    /^ {2}lib\/greeting:2 {2}statement$/m,
    /^ {2}lib\/welcome:6 {2}set line$/m,
    /^ {2}lib\/welcome:7 {2}if: true$/m,
    /^ {2}lib\/welcome:8 {2}write landed$/m,
    /^ {2}lib\/welcome:\d+ {2}waits here \(the run parks\)$/m,
    /^ {2}lib\/welcome:11 {2}write landed$/m,
  ]);
  assert.doesNotMatch(text, /if: false/);
  assert.doesNotMatch(JSON.stringify(json.run.trace), /Vireo/);
});

test('listen-fire run --record values shows what each step set and read', () => {
  const dir = project('step_recording');
  const runId = welcomed(dir, '--record', 'values');
  const { text } = shown(dir, runId);
  // The function the listen fired, entered with the company that arrived.
  assert.match(text, /^ {2}call welcome\(company: \{"id":"c-1","Name":"Vireo Robotics"\}\)$/m);
  assert.match(text, /^ {2}lib\/welcome:6 {2}set line = "Welcome Vireo Robotics"$/m);
  assert.match(text, /^ {2}lib\/welcome:6 {2}call greeting\(word: "Welcome", name: "Vireo Robotics"\)$/m);
  assert.match(text, /^ {2}lib\/welcome:7 {2}if: true \(line = "Welcome Vireo Robotics"\)$/m);
  assert.match(text, /^ {2}lib\/welcome:11 {2}write landed \{"Name":"Follow up Vireo Robotics"\}$/m);
});

test("listen-fire run --record none keeps today's kinds and strips their data", () => {
  const dir = project('step_recording');
  const runId = welcomed(dir, '--record', 'none');
  const { text, json } = shown(dir, runId);
  assert.doesNotMatch(text, /^ {2}\S+:\d+ {2}/m);
  const today = ['gate', 'warning', 'block', 'read', 'ai', 'extraction', 'plugin', 'chunks', 'field_miss'];
  assert.ok(json.run.trace.length > 0, 'the gate is traced');
  for (const entry of json.run.trace) {
    assert.ok(today.includes(String(entry.kind)), `a kind of today's: ${JSON.stringify(entry)}`);
    assert.equal('address' in entry || 'place' in entry, false, JSON.stringify(entry));
    if (entry.kind === 'extraction') assert.equal('entities' in entry || 'reply' in entry, false, JSON.stringify(entry));
    if (entry.kind === 'ai') assert.equal('prompt' in entry, false, JSON.stringify(entry));
  }
  assert.doesNotMatch(JSON.stringify(json.run.trace), /Vireo/);
});

test("listen-fire run with no --record stores today's trace", () => {
  const dir = project('step_recording');
  const runId = welcomed(dir);
  const { text, json } = shown(dir, runId);
  const kinds = new Set(json.run.trace.map((entry) => entry.kind));
  for (const kind of ['recording', 'statement', 'assign', 'call', 'return', 'write', 'parked']) assert.equal(kinds.has(kind), false, `no ${kind} entry`);
  assert.equal(json.run.trace.some((entry) => 'address' in entry || 'place' in entry), false);
  assert.doesNotMatch(text, /^ {2}\S+:\d+ {2}/m);
});

test("a library two movements import is named by one hash, its text's", () => {
  const dir = project('step_recording');
  const main = welcomed(dir, '--record', 'places');
  const frog = lf(dir, 'run', 'frog', '--text', 'hop', '--record', 'places');
  assert.equal(frog.code, 0, frog.out);
  const frogId = /^run (\S+) /m.exec(frog.out)?.[1] ?? '';
  const greeting = `sha256:${createHash('sha256').update(readFileSync(resolve(__dirname, 'movements/step_recording/lib/greeting.mvt'))).digest('hex')}`;
  for (const runId of [main, frogId]) {
    const opening = shown(dir, runId).json.run.trace.find((entry) => entry.kind === 'recording');
    assert.ok(opening !== undefined, `run ${runId} opens its trace with its recording entry`);
    const files = opening.files as Array<{ file: string; path: string | null }>;
    assert.deepEqual(files.find((file) => file.path === 'lib/greeting'), { file: greeting, path: 'lib/greeting' });
  }
});

test('listen-fire run --record values names the graph each write fills, binds each member of a map and counts its members', () => {
  const dir = project('graph_recording');
  const run = lf(dir, 'run', 'graphloop', '--record', 'values');
  assert.equal(run.code, 0, run.out);
  const runId = /^run (\S+) /m.exec(run.out)?.[1] ?? '';
  const { text, json } = shown(dir, runId);
  // Each `map` says how many members it ran and how many the trace follows;
  // each member's parameter is placed at the `map` that binds it.
  inOrder(text, [
    /^ {2}graphloop:14 {2}block map: 25 landings \(20 recorded\)$/m,
    /^ {2}graphloop:14 {2}set s = "a"$/m,
    /^ {2}graphloop:12 {2}write not_landed into bag\/entries \{"name":"a"\}$/m,
    /^ {2}graphloop:14 {2}set s = "b"$/m,
    /^ {2}graphloop:12 {2}write not_landed into bag\/entries \{"name":"b"\}$/m,
    /^ {2}graphloop:14 {2}set s = "t"$/m,
    /^ {2}graphloop:12 {2}write not_landed into bag\/entries \{"name":"t"\}$/m,
    /^ {2}graphloop:15 {2}block map: 25 landings \(20 recorded\)$/m,
    /^ {2}graphloop:15 {2}set e = \{"name":"a"\}$/m,
    /^ {2}graphloop:15 {2}set e = \{"name":"t"\}$/m,
  ]);
  // Passes past the twentieth trace nothing, though their writes are the
  // run's: the block's count says they ran.
  assert.match(text, /create entries in the run's own graph: \{"name":"u"\}/);
  const traceAt = text.indexOf('\ntrace (');
  assert.ok(traceAt >= 0, text);
  assert.doesNotMatch(text.slice(traceAt), /"name":"u"/);
  const blocks = json.run.trace.filter((entry) => entry.kind === 'block');
  assert.deepEqual(
    blocks.map(({ root, positions, recorded, address }) => ({ root, positions, recorded, address })),
    [
      { root: 'map', positions: 25, recorded: 20, address: 's3.c0' },
      { root: 'map', positions: 25, recorded: 20, address: 's4.c0' },
    ],
  );
  const writes = json.run.trace.filter((entry) => entry.kind === 'write');
  assert.deepEqual(
    writes.map((entry) => entry.into),
    Array.from({ length: 20 }, () => ({ name: 'bag', path: ['entries'] })),
  );
  // At places the graph is still named and the members still counted; no
  // parameter is bound.
  const placed = lf(dir, 'run', 'graphloop', '--record', 'places');
  assert.equal(placed.code, 0, placed.out);
  const placedText = shown(dir, /^run (\S+) /m.exec(placed.out)?.[1] ?? '').text;
  assert.match(placedText, /^ {2}graphloop:12 {2}write not_landed into bag\/entries$/m);
  assert.match(placedText, /^ {2}graphloop:14 {2}block map: 25 landings \(20 recorded\)$/m);
  assert.doesNotMatch(placedText, /set [se]\b/);
  // With no recording option a map traces no block.
  const plain = lf(dir, 'run', 'graphloop');
  assert.equal(plain.code, 0, plain.out);
  assert.doesNotMatch(shown(dir, /^run (\S+) /m.exec(plain.out)?.[1] ?? '').text, /block map/);
});

test('listen-fire run --record refuses another level by name', () => {
  const dir = project('step_recording');
  const run = lf(dir, 'run', '--event', 'events/company_created.json', '--record', 'all');
  assert.notEqual(run.code, 0, run.out);
  assert.match(run.out, /none, places or values/);
});
