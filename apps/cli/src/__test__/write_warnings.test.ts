// A write the example CRM answers with `warnings` has landed: the run succeeds,
// and `runs show` prints each warning under the write, through the real binary.

import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { companies, lf, project } from './example';

const EVENT = 'events/company_created.json';
const WARNING = "Acme refused the domain 'acme..com'; the company was written without it";

/** `source` with `target` replaced once; a target that is not there fails at once, naming it. */
function replaced(source: string, target: string, replacement: string): string {
  assert.ok(source.includes(target), `the example external changed; update this test patch: it no longer has ${JSON.stringify(target)}`);
  return source.replace(target, () => replacement);
}

/** The example project, its CRM answering `warning` on a company write when one is given. */
function crmProject(warning?: string): string {
  const dir = project();
  if (warning !== undefined) {
    const manifest = join(dir, 'externals/acme_crm/lf-external.yaml');
    const env = 'ACME_CRM_STATE: "{lf}/state.json"';
    writeFileSync(manifest, replaced(readFileSync(manifest, 'utf8'), env, `${env}\n  ACME_CRM_WRITE_WARNING: ${JSON.stringify(warning)}`));
  }
  return dir;
}

function runCreated(dir: string): { runId: string } {
  const run = lf(dir, 'run', '--event', EVENT, '--json');
  assert.equal(run.code, 0, run.out);
  const doc = JSON.parse(run.out) as { runs: Array<{ runId: string; writes: number }> };
  assert.equal(doc.runs.length, 1, run.out);
  // The example's welcome program parks after the write, awaiting a comment; the write has committed.
  assert.equal(doc.runs[0]!.writes, 1, run.out);
  return { runId: doc.runs[0]!.runId };
}

test('listen-fire run: a write that answers a warning succeeds, and runs show prints it under the step', () => {
  const dir = crmProject(WARNING);
  const { runId } = runCreated(dir);
  assert.deepEqual(companies(dir), ['Welcome Vireo Robotics']);

  const text = lf(dir, 'runs', 'show', runId).out.split('\n');
  const written = text.findIndex((line) => line.includes('create acme_crm Company'));
  const warned = text.findIndex((line) => line.trim() === `warning MOVENG_WRITE_WARNING: acme_crm Company company-1: ${WARNING}`);
  assert.ok(written >= 0, text.join('\n'));
  assert.ok(warned > written, text.join('\n'));

  const shown = JSON.parse(lf(dir, 'runs', 'show', runId, '--json').out) as { run: { trace: Array<{ kind: string; code?: string }> } };
  const warnings = shown.run.trace.filter((entry) => entry.kind === 'warning');
  assert.equal(warnings.length, 1, JSON.stringify(shown.run.trace));
  assert.equal(warnings[0]!.code, 'MOVENG_WRITE_WARNING');
});

test('the same run without the setting has no warning', () => {
  const dir = crmProject();
  const { runId } = runCreated(dir);
  assert.deepEqual(companies(dir), ['Welcome Vireo Robotics']);
  assert.ok(!lf(dir, 'runs', 'show', runId).out.includes('warning'));
  const shown = JSON.parse(lf(dir, 'runs', 'show', runId, '--json').out) as { run: { trace: Array<{ kind: string }> } };
  assert.deepEqual(shown.run.trace.filter((entry) => entry.kind === 'warning'), []);
});
