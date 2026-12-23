// A program may handle a write its system refused: `write deal { … } else
// (why) { … }`. Driven through the real binary (check, run, resume, runs show)
// against a deals module that refuses writes (refusals_module/deals.ts).

import assert from 'node:assert/strict';
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { test } from 'node:test';
import { stringify } from 'yaml';

import { lf, project } from './example';

const REPO = resolve(__dirname, '../../../..');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');
const MODULE_KIT = join(REPO, 'packages/module-kit');

/** The example project with the deals module installed and one program, `close`, made of `body`. */
function dealsProject(body: string): string {
  const dir = project();
  rmSync(join(dir, 'movements'), { recursive: true });
  mkdirSync(join(dir, 'movements'));
  const deals = join(dir, 'externals/deals');
  mkdirSync(deals, { recursive: true });
  copyFileSync(resolve(__dirname, 'refusals_module/deals.ts'), join(deals, 'deals.ts'));
  writeFileSync(
    join(deals, 'lf-external.yaml'),
    stringify({
      name: 'deals',
      kind: 'adapter',
      module: './deals.ts',
      env: { LF_TEST_MODULE_KIT: MODULE_KIT, LF_TEST_DEALS_STATE: join(dir, 'deals-state.json'), LF_TEST_DEALS_CALLS: join(dir, 'deals-calls.log') },
    }),
  );
  writeFileSync(
    join(dir, 'movements/close.mvt'),
    `import { deals } from adapters\n\nd = connect deals\n\nfunction close(run: <manual-[:Invocations]->>) {\n${body}\n}\n\nlisten to manual-[:Invocations]-> fire close\n`,
  );
  return dir;
}

/** The program body that walks to deal `name` and writes `stage` to it, `handler` after the write. */
const closing = (name: string, stage: string, handler: string) =>
  `  d-[deal:Deals WHERE deal.Name == "${name}"]-> {\n    write deal { Stage: "${stage}" }${handler === '' ? '' : ` else (why) {\n${handler}\n    }`}\n  }`;

const recording = `      write d-[:Requests]-> { Deal: deal.Name, Rule: why.Message }`;

interface Call {
  method: string;
  recordType: string;
  name?: string;
  outcome: string;
}

const calls = (dir: string): Call[] => {
  const file = join(dir, 'deals-calls.log');
  return existsSync(file) ? readFileSync(file, 'utf8').trim().split('\n').filter((l) => l !== '').map((l) => JSON.parse(l) as Call) : [];
};

const requests = (dir: string): Array<{ Deal: string; Rule: string }> =>
  existsSync(join(dir, 'deals-state.json'))
    ? (JSON.parse(readFileSync(join(dir, 'deals-state.json'), 'utf8')) as { requests: Array<{ Deal: string; Rule: string }> }).requests.map(({ Deal, Rule }) => ({ Deal, Rule }))
    : [];

interface Ran {
  runs: Array<{ runId: string; status: string; error?: string; dryRunWrites?: Array<{ recordType: string }> | null; writeFailed: unknown; writeRefused?: { kind: string; recordType: string } }>;
}

interface Shown {
  run: {
    status: string;
    error?: string;
    writeFailed: unknown;
    writeRefused?: { kind: string; recordType: string };
    trace?: Array<{ kind: string; outcome?: string; refused?: string }>;
  };
}

/** The program is checked clean, then run; the run's JSON and `runs show --json`. */
function ran(dir: string, ...flags: string[]): { run: ReturnType<typeof lf>; ran: Ran; runId: string } {
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const run = lf(dir, 'run', 'close', '--json', ...flags);
  const doc = JSON.parse(run.out) as Ran;
  return { run, ran: doc, runId: doc.runs[0]!.runId };
}

const shown = (dir: string, runId: string) => JSON.parse(lf(dir, 'runs', 'show', runId, '--json').out) as Shown;

test('a handled refusal runs the handler and the run completes', () => {
  const dir = dealsProject(closing('Acme', 'Won', recording));
  const { run, ran: doc, runId } = ran(dir);
  assert.equal(run.code, 0, run.out);
  assert.equal(doc.runs[0]!.status, 'completed');
  assert.equal(doc.runs[0]!.writeRefused, undefined);
  const text = lf(dir, 'runs', 'show', runId);
  assert.equal(text.code, 0, text.out);
  assert.match(text.out, /write refused \(InvalidTransition\)/);
  assert.deepEqual(shown(dir, runId).run.trace?.filter((entry) => entry.kind === 'write' && entry.outcome === 'failed'), [{ kind: 'write', outcome: 'failed', refused: 'InvalidTransition' }]);
  assert.deepEqual(requests(dir), [{ Deal: 'Acme', Rule: 'deal Acme cannot move from Lost to Won' }]);
  assert.deepEqual(calls(dir).map((c) => [c.method, c.recordType, c.outcome]), [['updateRecord', 'Deal', 'refused InvalidTransition'], ['createRecord', 'Request', 'landed']]);
});

test('an unhandled refusal fails the run as today and names the kind', () => {
  const dir = dealsProject(closing('Acme', 'Won', ''));
  const { run, ran: doc, runId } = ran(dir);
  assert.equal(run.code, 1, run.out);
  assert.equal(doc.runs[0]!.status, 'failed');
  assert.equal(doc.runs[0]!.writeFailed, 'notApplied');
  assert.match(doc.runs[0]!.error ?? '', /\(InvalidTransition\)/);
  assert.deepEqual(doc.runs[0]!.writeRefused, { kind: 'InvalidTransition', recordType: 'Deal' });
  const after = shown(dir, runId);
  assert.equal(after.run.writeFailed, 'notApplied');
  assert.deepEqual(after.run.writeRefused, { kind: 'InvalidTransition', recordType: 'Deal' });
  assert.deepEqual(requests(dir), []);
});

test('a kind the handler does not act on is swallowed', () => {
  const dir = dealsProject(closing('Acme', 'Won', `      if (why.Kind == "LegalHold") {\n  ${recording}\n      }`));
  const { run, ran: doc } = ran(dir);
  assert.equal(run.code, 0, run.out);
  assert.equal(doc.runs[0]!.status, 'completed');
  assert.deepEqual(requests(dir), []);
  assert.deepEqual(calls(dir).map((c) => c.outcome), ['refused InvalidTransition']);
});

test("the handbook's ending with fail fails the run", () => {
  const dir = dealsProject(
    closing('Acme', 'Won', `      if (why.Kind == "LegalHold") {\n  ${recording}\n      } else {\n        fail("deal not closed: \${why.Message}")\n      }`),
  );
  const { run, ran: doc } = ran(dir);
  assert.equal(run.code, 1, run.out);
  assert.equal(doc.runs[0]!.status, 'failed');
  assert.match(doc.runs[0]!.error ?? '', /deal not closed: deal Acme cannot move from Lost to Won/);
  assert.deepEqual(requests(dir), []);
});

test('a refusal of a kind the module never declared fails the run by name', () => {
  const dir = dealsProject(closing('Kestrel', 'Frozen', recording));
  const { run, ran: doc } = ran(dir);
  assert.equal(run.code, 1, run.out);
  assert.equal(doc.runs[0]!.status, 'failed');
  const error = doc.runs[0]!.error ?? '';
  assert.match(error, /MOVENG_WRITE_REFUSAL_UNDECLARED/);
  assert.match(error, /deals/);
  assert.match(error, /Deal/);
  assert.match(error, /Frozen/);
  assert.equal(doc.runs[0]!.writeFailed, 'notApplied');
  assert.deepEqual(doc.runs[0]!.writeRefused, { kind: 'Frozen', recordType: 'Deal' });
  assert.deepEqual(requests(dir), []);
});

test('a write that may have applied fails the run though a handler is written', () => {
  const dir = dealsProject(closing('Kestrel', 'Maybe', recording));
  const { run, ran: doc, runId } = ran(dir);
  assert.equal(run.code, 1, run.out);
  assert.equal(doc.runs[0]!.status, 'failed');
  assert.equal(doc.runs[0]!.writeFailed, 'mayHaveApplied');
  assert.equal(shown(dir, runId).run.writeFailed, 'mayHaveApplied');
  assert.deepEqual(requests(dir), []);
});

test('a handler that waits resumes inside itself and the refused write is sent once', () => {
  // The one read of a kind's own field (why.Rule): inside the test of its kind, `why` is that kind.
  const handler = `      if (why.Kind == "LegalHold") {\n        write d-[:Requests]-> { Deal: deal.Name, Rule: why.Rule }\n      }\n      await sleep(1s)\n      write deal { Stage: "Closed" }`;
  const dir = dealsProject(closing('Orbit', 'Closed', handler));
  const { run, ran: doc, runId } = ran(dir);
  assert.equal(run.code, 0, run.out);
  assert.equal(doc.runs[0]!.status, 'parked');
  assert.deepEqual(calls(dir).map((c) => [c.method, c.recordType, c.outcome]), [['updateRecord', 'Deal', 'refused LegalHold'], ['createRecord', 'Request', 'landed']]);
  const resumed = lf(dir, 'resume', runId);
  assert.equal(resumed.code, 0, resumed.out);
  assert.equal(shown(dir, runId).run.status, 'completed');
  assert.deepEqual(calls(dir).map((c) => [c.method, c.recordType, c.outcome]), [
    ['updateRecord', 'Deal', 'refused LegalHold'],
    ['createRecord', 'Request', 'landed'],
    ['updateRecord', 'Deal', 'landed'],
  ]);
  assert.deepEqual(requests(dir), [{ Deal: 'Orbit', Rule: 'NDA-9' }]);
});

test('a handler on a type that declares no refusal is refused by check', () => {
  const dir = dealsProject(`  write d-[:Requests]-> { Deal: "Acme", Rule: "none" } else (why) {\n    fail("no")\n  }`);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 1, checked.out);
  assert.match(checked.out, /MOV_WRITE_REFUSAL_UNDECLARED/);
});

test('a dry run never asks the module, so a handler never runs', () => {
  const dir = dealsProject(closing('Acme', 'Won', recording));
  const { run, ran: doc, runId } = ran(dir, '--dry-run');
  assert.equal(run.code, 0, run.out);
  assert.equal(doc.runs[0]!.status, 'completed');
  // Proves the walk found the deal and the dry run reached the write: it holds the planned update.
  assert.deepEqual(doc.runs[0]!.dryRunWrites?.map((write) => write.recordType), ['Deal']);
  assert.deepEqual(calls(dir), []);
  assert.deepEqual(requests(dir), []);
  const trace = shown(dir, runId).run.trace ?? [];
  assert.deepEqual(trace.filter((entry) => entry.kind === 'write' && entry.refused !== undefined), []);
});

// A write whose answer carries `warnings` has landed; each text is a warning on the run, traced after the write's own entry.
test('a write that answers two warnings shows them after its entry in runs show and in --json', () => {
  const dir = dealsProject(closing('Kestrel', 'Warned', ''));
  const { run, ran: doc, runId } = ran(dir);
  assert.equal(run.code, 0, run.out);
  assert.equal(doc.runs[0]!.status, 'completed');
  const warnings = [
    'deals Deal deal-4: the stage was kept, the owner was not',
    'deals Deal deal-4: the close date was rounded to the month',
  ];
  const text = lf(dir, 'runs', 'show', runId).out.split('\n');
  const written = text.findIndex((line) => line.includes('update deals Deal deal-4: {"Stage":"Warned"}'));
  const at = warnings.map((message) => text.findIndex((line) => line.includes(`warning MOVENG_WRITE_WARNING: ${message}`)));
  assert.ok(at.every((index) => index >= 0), text.join('\n'));
  assert.ok(written >= 0 && written < at[0]! && at[0]! < at[1]!, text.join('\n'));
  const trace = (shown(dir, runId).run.trace ?? []) as Array<{ kind: string; code?: string; message?: string }>;
  const list = trace.filter((entry) => entry.kind === 'warning');
  assert.deepEqual(list.map((entry) => [entry.code, entry.message]), warnings.map((message) => ['MOVENG_WRITE_WARNING', message]));
  assert.equal(trace.at(-1)?.kind, 'warning', JSON.stringify(trace));
});
