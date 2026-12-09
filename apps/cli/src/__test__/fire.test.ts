// `fire`, end to end: `listen-fire serve` runs a movement whose `ask` waits
// for the first comment on a thread it writes, then fires `decide` with the
// company and the answer. The fire starts a new run of `decide` on the text
// the project holds when the fire happens, not the text `ask` was saved on,
// so each test rewrites the project while `ask` is parked and reads what the
// fire did once the comment lands (movements/fire_handoff and its variants).

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { DatabaseSync } from 'node:sqlite';
import { readFileSync, writeFileSync, appendFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { companies, externalPort, lf, project, served, type Served } from './example';

// A workspace-built listen-fire finds its bundled modules beside its own
// (canonical) path; a worktree's listen-fire may be the main checkout's, so the
// modules and serve-module this tree holds are named.
const REPO = resolve(__dirname, '../../../..');
process.env.LF_MODULES_DIR ??= join(REPO, 'modules');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');

/** The CRM's dev routes, for one serving project. */
function crmOf(dir: string) {
  const crm = `http://127.0.0.1:${externalPort(dir)}`;
  return async (route: string, body: unknown) => {
    const response = await fetch(`${crm}${route}`, { method: 'POST', body: JSON.stringify(body) });
    assert.equal(response.status, 200, `${route}: ${await response.clone().text()}`);
    return (await response.json()) as Record<string, unknown>;
  };
}

/** The thread `ask` writes for the first company a test posts: the acme
 *  external numbers companies `company-<n>` in the order they are created,
 *  afresh in each test's project, and the posted company is company-1. */
const FIRST_THREAD = 'company-2';

const MAIN = 'fire_handoff.mvt';

/** Rewrite one movement file in place, hold the new text to the checker
 *  (a test is about the run waiting on the old text, never a broken new
 *  one), and wait until the serving project has taken it. */
async function rewrite(serving: Served, dir: string, file: string, edit: (text: string) => string): Promise<string> {
  const path = join(dir, 'movements', file);
  const before = readFileSync(path, 'utf8');
  const after = edit(before);
  assert.notEqual(after, before, `the rewrite of ${file} changed nothing`);
  writeFileSync(path, after);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, / 0 error\(s\)/);
  await serving.waitFor(new RegExp(`^movements: ${file.replace(/[.]/g, '\\.')} changed$`));
  return checked.out;
}

interface Shown {
  run: {
    status: string;
    error: string | null;
    firedBy?: { run: string; at: string };
    fired: Array<{ run: string; function: string }>;
    trace: Array<Record<string, unknown>>;
  };
}

function shown(dir: string, runId: string): Shown {
  const show = lf(dir, 'runs', 'show', runId, '--json');
  assert.equal(show.code, 0, show.out);
  return JSON.parse(show.out) as Shown;
}

/** The id of the run a serve line names. */
function runIdIn(line: string): string {
  const id = /^(?:run|resumed) (\S+) /.exec(line)?.[1];
  assert.ok(id !== undefined, line);
  return id;
}

/** How many runs the project's state file holds. */
function runCount(dir: string): number {
  const db = new DatabaseSync(join(dir, '.lf', 'state.db'));
  try {
    return (db.prepare('select count(*) as n from run').get() as { n: number }).n;
  } finally {
    db.close();
  }
}

/** Lines matching `pattern` so far. */
const count = (serving: Served, pattern: RegExp) => serving.lines.filter((line) => pattern.test(line)).length;

/** Waits until `n` lines match `pattern`. */
async function waitForCount(serving: Served, pattern: RegExp, n: number, ms = 20_000) {
  const until = Date.now() + ms;
  while (count(serving, pattern) < n) {
    if (Date.now() > until) throw new Error(`fewer than ${n} lines matching ${pattern} in ${ms}ms; saw:\n${serving.lines.join('\n')}`);
    await new Promise((done) => setTimeout(done, 50));
  }
}

/** A project of `fixture` served, a company posted, and `ask` parked on its
 *  comment; `body` runs with the post route and the parked run's id. */
async function withParkedAsk(fixture: string, body: (s: { dir: string; serving: Served; post: ReturnType<typeof crmOf>; askId: string }) => Promise<void>) {
  const dir = project(fixture);
  const serving = await served(dir);
  try {
    const post = crmOf(dir);
    await post('/dev/companies', { Name: 'Osprey' });
    const askId = runIdIn(await serving.waitFor(new RegExp(`^run .* ${fixture}:ask parked`)));
    await body({ dir, serving, post, askId });
  } finally {
    await serving.stop();
  }
}

test('a fire starts the function on the text the project holds now', async () => {
  await withParkedAsk('fire_handoff', async ({ dir, serving, post, askId }) => {
    await rewrite(serving, dir, MAIN, (text) => text.replace('"v1 ${company.Name}: ${answer}"', '"v2 ${company.Name}: ${answer}"'));
    await post('/dev/comments', { company: FIRST_THREAD, text: 'yes' });
    await serving.waitFor(/^resumed .* fire_handoff:ask completed/);
    const decideId = runIdIn(await serving.waitFor(/ fire_handoff:decide \(fired by \S+\) completed/));
    assert.deepEqual(companies(dir), ['Osprey', 'Ask Osprey', 'v2 Osprey: yes']);
    assert.equal(shown(dir, decideId).run.firedBy?.run, askId);
    assert.deepEqual(shown(dir, askId).run.fired, [{ run: decideId, function: 'decide' }]);
  });
});

test('a record handed to a fire is read live', async () => {
  await withParkedAsk('fire_handoff', async ({ dir, serving, post }) => {
    // Renamed in the CRM itself, as a user would: nothing announces it.
    const state = join(dir, '.lf/externals/acme_crm/state.json');
    const crm = JSON.parse(readFileSync(state, 'utf8')) as { companies: Array<{ externalId: string; fields: { Name: string } }> };
    const osprey = crm.companies.find((c) => c.externalId === 'company-1');
    assert.ok(osprey !== undefined);
    osprey.fields.Name = 'Heron';
    writeFileSync(state, JSON.stringify(crm, null, 2));
    await post('/dev/comments', { company: FIRST_THREAD, text: 'yes' });
    await serving.waitFor(/ fire_handoff:decide \(fired by \S+\) completed/);
    assert.deepEqual(companies(dir), ['Heron', 'Ask Osprey', 'v1 Heron: yes']);
  });
});

test('a fire of a function that is gone fails the firing run', async () => {
  await withParkedAsk('fire_handoff', async ({ dir, serving, post, askId }) => {
    const checked = await rewrite(serving, dir, MAIN, (text) =>
      text
        .replace('  fire decide(company, c.Text)\n', '  write crm-[:Company]-> { Name: "Done ${c.Text}" }\n')
        .replace(/\nfunction decide\([^]*?\n}\n/, '\n'),
    );
    // The report at deploy says so before the fire does: `check` warns, and still exits 0.
    assert.match(checked, new RegExp(`fire_handoff\\.mvt:1:1 warning MOV_WAITING_FIRE 1 waiting run may fail at \`fire decide\`: .* \\(run ${askId}\\)`));
    await post('/dev/comments', { company: FIRST_THREAD, text: 'yes' });
    await serving.waitFor(/^resumed .* fire_handoff:ask failed/);
    const { error } = shown(dir, askId).run;
    assert.match(error ?? '', /MOVENG_FIRE_MISSING: there is no function decide in its file/);
    assert.equal(count(serving, /fire_handoff:decide/), 0, serving.lines.join('\n'));
    assert.equal(runCount(dir), 1);
  });
});

test('arguments that no longer fit fail the fire', async () => {
  await withParkedAsk('fire_handoff', async ({ dir, serving, post, askId }) => {
    const checked = await rewrite(serving, dir, MAIN, (text) => text.replace('answer: <text>', 'answer: <number>').replace('fire decide(company, c.Text)', 'fire decide(company, 1)'));
    assert.match(checked, new RegExp(`fire_handoff\\.mvt:\\d+:\\d+ warning MOV_WAITING_FIRE 1 waiting run may fail at \`fire decide\`: .* \\(run ${askId}\\)`));
    await post('/dev/comments', { company: FIRST_THREAD, text: 'yes' });
    await serving.waitFor(/^resumed .* fire_handoff:ask failed/);
    const { error } = shown(dir, askId).run;
    assert.match(error ?? '', /MOVENG_FIRE_MISFIT: decide's parameter `answer` takes a number/);
    assert.equal(runCount(dir), 1);
  });
});

test('a fire at the limit fails', async () => {
  const dir = project('fire_limit');
  appendFileSync(join(dir, 'lf.yaml'), 'fireLimit: 1\n');
  const serving = await served(dir);
  try {
    const post = crmOf(dir);
    // Each company's `ask` writes its thread next: company-1's is company-2,
    // and company-3's company-4.
    await post('/dev/companies', { Name: 'Osprey' });
    await waitForCount(serving, /^run .* fire_limit:ask parked/, 1);
    await post('/dev/companies', { Name: 'Heron' });
    await waitForCount(serving, /^run .* fire_limit:ask parked/, 2);
    const secondAsk = runIdIn(serving.lines.filter((line) => /^run .* fire_limit:ask parked/.test(line))[1] ?? '');

    await post('/dev/comments', { company: 'company-2', text: 'yes' });
    await serving.waitFor(/ fire_limit:decide \(fired by \S+\) parked/);
    await post('/dev/comments', { company: 'company-4', text: 'no' });
    await serving.waitFor(/^resumed .* fire_limit:ask failed/);
    assert.match(JSON.stringify(shown(dir, secondAsk)), /MOVENG_FIRE_CAP/);
    assert.equal(count(serving, / fire_limit:decide /), 1, serving.lines.join('\n'));
  } finally {
    await serving.stop();
  }
});

test('a fire starts a run in a library file', async () => {
  await withParkedAsk('fire_library', async ({ dir, serving, post }) => {
    await rewrite(serving, dir, 'lib/decide.mvt', (text) => text.replace('"v1 ${company.Name}: ${answer}"', '"v2 ${company.Name}: ${answer}"'));
    await post('/dev/comments', { company: FIRST_THREAD, text: 'yes' });
    await serving.waitFor(/ lib\/decide:decide \(fired by \S+\) completed/);
    assert.deepEqual(companies(dir), ['Osprey', 'Ask Osprey', 'v2 Osprey: yes']);
  });
});

test('a dry run fires nothing', () => {
  const dir = project('fire_dry');
  // `fired` is a step recording's entry, from `places` on (docs/contracts/run-trace.md).
  const ran = lf(dir, 'run', 'go', '--text', 'yes', '--dry-run', '--record', 'values');
  assert.equal(ran.code, 0, ran.out);
  const runId = /^run (\S+) /m.exec(ran.out)?.[1] ?? '';
  assert.notEqual(runId, '', ran.out);
  const { trace } = shown(dir, runId).run;
  const fired = trace.filter((entry) => entry.kind === 'fired');
  assert.equal(fired.length, 1, JSON.stringify(trace));
  assert.equal(fired[0]?.function, 'decide');
  assert.equal(fired[0]?.run, undefined);
  assert.equal(runCount(dir), 1);
});

test('a file handed to a fire is read by the fired run', async () => {
  const dir = project('fire_file');
  const serving = await served(dir);
  try {
    await crmOf(dir)('/dev/companies', { Name: 'Osprey' });
    await serving.waitFor(/ fire_file:decide \(fired by \S+\) completed/);
    assert.deepEqual(companies(dir), ['Osprey', 'read notes on Osprey']);
  } finally {
    await serving.stop();
  }
});

test('a fired function waits on the record it was handed', async () => {
  const dir = project('fire_await_argument');
  const serving = await served(dir);
  try {
    const post = crmOf(dir);
    await post('/dev/companies', { Name: 'Osprey' });
    await serving.waitFor(/ fire_await_argument:hear \(fired by \S+\) parked/);
    assert.deepEqual(companies(dir), ['Osprey']);
    await post('/dev/comments', { company: 'company-1', text: 'yes' });
    await serving.waitFor(/^resumed .* fire_await_argument:hear \(fired by \S+\) completed/);
    assert.deepEqual(companies(dir), ['Osprey', 'Heard yes on Osprey']);
  } finally {
    await serving.stop();
  }
});

test('cancel --fired stops a waiting run and the run it fired', async () => {
  await withParkedAsk('fire_limit', async ({ dir, serving, post, askId }) => {
    await post('/dev/comments', { company: FIRST_THREAD, text: 'yes' });
    // `ask` fired `decide` and waits again for a follow up; `decide` waits too.
    await serving.waitFor(/^resumed .* fire_limit:ask parked/);
    const decideId = runIdIn(await serving.waitFor(/ fire_limit:decide \(fired by \S+\) parked/));
    const cancelled = lf(dir, 'cancel', askId, '--fired');
    assert.equal(cancelled.code, 0, cancelled.out);
    assert.match(cancelled.out, new RegExp(`^run ${askId} cancelled$`, 'm'));
    assert.match(cancelled.out, new RegExp(`^run ${decideId} cancelled$`, 'm'));
    // A cancelled run is kept as failed, its error saying who stopped it.
    for (const id of [askId, decideId]) {
      const { run } = shown(dir, id);
      assert.deepEqual([run.status, run.error], ['failed', 'Cancelled by an operator'], JSON.stringify(run));
    }
  });
});
