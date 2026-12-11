// The check a waiting run gets when it resumes, through the real `listen-fire`:
// the CRM's `Stage` field takes the options in `stages.json` beside its state,
// the run parks on a sleep while it takes one set, and the options change
// before `listen-fire resume`.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { companies, lf, project } from './example';

// A workspace-built listen-fire finds its bundled modules beside its own
// (canonical) path; a worktree's listen-fire may be the main checkout's, so the
// modules and serve-module this tree holds are named.
const REPO = resolve(__dirname, '../../../..');
process.env.LF_MODULES_DIR ??= join(REPO, 'modules');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');

/** A project of the fixture whose CRM company has a `Stage` field taking `options`. */
function staged(fixture: string, options: string[]): string {
  const dir = project(fixture);
  const server = join(dir, 'externals/acme_crm/server.mjs');
  const source = readFileSync(server, 'utf8');
  const anchor = 'const METHODS = {\n';
  const described = '[COMPANY]: COMPANY_DESCRIPTOR';
  assert.ok(source.includes(anchor) && source.includes(described), 'the example external changed; update this test patch');
  writeFileSync(
    server,
    source
      .replace(
        anchor,
        `const stagedCompany = () => ({ ...COMPANY_DESCRIPTOR, fields: [...COMPANY_DESCRIPTOR.fields, { fieldId: 'Stage', displayName: 'Stage', kind: 'enum', enumValues: JSON.parse(readFileSync(join(dirname(statePath), 'stages.json'), 'utf8')), writable: true, required: false }] });\n${anchor}`,
      )
      .replace(described, '[COMPANY]: stagedCompany()'),
  );
  restage(dir, options);
  return dir;
}

function restage(dir: string, options: string[]): void {
  mkdirSync(join(dir, '.lf/externals/acme_crm'), { recursive: true });
  writeFileSync(join(dir, '.lf/externals/acme_crm/stages.json'), JSON.stringify(options));
}

/** The run of `main` in `file`, parked on its sleep: its id. */
function parked(dir: string, file: string): string {
  const run = lf(dir, 'run', 'main');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, new RegExp(`${file}:main parked`));
  const runId = /^run (\S+) /m.exec(run.out)?.[1];
  assert.ok(runId !== undefined, run.out);
  return runId;
}

/** The parked state of a run, changed by `edit`, as an older release would have saved it. */
function editState(dir: string, runId: string, edit: (state: Record<string, unknown>) => void): void {
  const db = new DatabaseSync(join(dir, '.lf', 'state.db'));
  try {
    const row = db.prepare('select address, state from leaf where run_id = ?').get(runId) as { address: string; state: string } | undefined;
    assert.ok(row !== undefined, 'the run holds a parked state');
    const state = JSON.parse(row.state) as Record<string, unknown>;
    edit(state);
    db.prepare('update leaf set state = ? where run_id = ? and address = ?').run(JSON.stringify(state), runId, row.address);
  } finally {
    db.close();
  }
}

/** The state as the release before this one saved it: no `heldTypes`, and no `declared` beside any value. */
function asBefore(state: Record<string, unknown>): void {
  delete state.heldTypes;
  const strip = (value: unknown): void => {
    if (Array.isArray(value)) return value.forEach(strip);
    if (typeof value !== 'object' || value === null) return;
    const object = value as Record<string, unknown>;
    delete object.declared;
    Object.values(object).forEach(strip);
  };
  strip(state);
}

function savedWithTypes(dir: string, runId: string): void {
  editState(dir, runId, (state) => assert.equal(state.heldTypes, 1, 'the park saved the types of what it holds'));
}

test('a run resumes after a line it has passed stops checking', () => {
  const dir = staged('resume_passed', ['a', 'b']);
  const runId = parked(dir, 'resume_passed');
  savedWithTypes(dir, runId);
  restage(dir, ['b', 'c']);
  // The program as it stands no longer checks: its first line writes a stage the CRM stopped taking.
  const check = lf(dir, 'check');
  assert.equal(check.code, 1, check.out);
  assert.match(check.out, /MOV_ENUM_UNKNOWN_VALUE/);

  const resumed = lf(dir, 'resume', runId);
  assert.equal(resumed.code, 0, resumed.out);
  assert.match(resumed.out, /resume_passed:main completed/);
  assert.match(resumed.out, /the resume's check forgave 1 error\(s\) in code the run has passed/);
  assert.deepEqual(companies(dir), ['Before', 'After']);
});

test('a held value keeps the type it had when the run waited', () => {
  const dir = staged('resume_held', ['a', 'b']);
  const runId = parked(dir, 'resume_held');
  savedWithTypes(dir, runId);
  restage(dir, ['b', 'c']);
  const resumed = lf(dir, 'resume', runId);
  assert.equal(resumed.code, 0, resumed.out);
  assert.match(resumed.out, /resume_held:main completed/);
  assert.deepEqual(companies(dir), ['Held', 'After a']);

  // The same run saved without its types is checked as a whole, which reads the
  // held stage afresh as `b` or `c`: not all of what `pick` takes.
  const before = staged('resume_held', ['a', 'b']);
  const olderId = parked(before, 'resume_held');
  editState(before, olderId, asBefore);
  restage(before, ['b', 'c']);
  const refused = lf(before, 'resume', olderId);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /MOVENG_CHECK/);
  assert.match(refused.out, /MOV_ENUM_UNKNOWN_VALUE \(line 18\)/);
  assert.deepEqual(companies(before), ['Held'], 'the refused resume wrote nothing more');
});

test('a run is refused over a broken line still ahead', () => {
  const dir = staged('resume_ahead', ['a', 'b']);
  const runId = parked(dir, 'resume_ahead');
  savedWithTypes(dir, runId);
  restage(dir, ['b', 'c']);

  const refused = lf(dir, 'resume', runId);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /MOVENG_CHECK/);
  assert.match(refused.out, /MOV_ENUM_UNKNOWN_VALUE \(line 10\)/);
  assert.deepEqual(companies(dir), ['Before'], 'the line ahead never ran');
});

test('a run parked by the release before resumes under the whole text check', () => {
  const dir = staged('resume_passed', ['a', 'b']);
  const runId = parked(dir, 'resume_passed');
  editState(dir, runId, asBefore);
  restage(dir, ['b', 'c']);

  const refused = lf(dir, 'resume', runId);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /MOVENG_CHECK/);
  assert.match(refused.out, /MOV_ENUM_UNKNOWN_VALUE \(line 9\)/);
  assert.deepEqual(companies(dir), ['Before'], 'the line passed is held against a run that did not save where it stands');
});

test('a refusal says which held value had no saved type', () => {
  const dir = staged('resume_unsaved', ['a', 'b']);
  const runId = parked(dir, 'resume_unsaved');
  restage(dir, ['b', 'c']);

  const refused = lf(dir, 'resume', runId);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /MOV_ENUM_UNKNOWN_VALUE \(line 10\)/);
  assert.match(refused.out, /the whole text was checked, because the run holds `d` and its type could not be saved/);
  assert.deepEqual(companies(dir), ['Before'], 'the line ahead never ran');
});

// A node's field typed as the CRM's field is checked against the CRM as it is
// now, and a held stage keeps the type it had: the two do not agree here. The
// whole text check reads the held stage afresh and accepts the same run.
test('a held stage no longer fits a node field that borrows the CRM stage', () => {
  const dir = staged('resume_borrowed', ['a', 'b']);
  const runId = parked(dir, 'resume_borrowed');
  restage(dir, ['b', 'c']);
  const relaxed = lf(dir, 'resume', runId);
  assert.equal(relaxed.code, 1, relaxed.out);
  assert.match(relaxed.out, /MOV_NODE_ARG_SHAPE \(line 20\)/);
  assert.deepEqual(companies(dir), ['Held']);

  const before = staged('resume_borrowed', ['a', 'b']);
  const olderId = parked(before, 'resume_borrowed');
  editState(before, olderId, asBefore);
  restage(before, ['b', 'c']);
  const whole = lf(before, 'resume', olderId);
  assert.equal(whole.code, 0, whole.out);
  assert.match(whole.out, /resume_borrowed:main completed/);
});
