// `@lf/github` run as the WebAssembly component it ships (modules/github,
// dist/github.wasm), through the built listen-fire, against the fake GitHub
// (modules/github/__test__/fake_github.ts): a walk, a write, and a poll that
// brings an arrival, each read back with `listen-fire runs show`.

import './no_module_process';
import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf as lfSync } from './example';
import { ok, within } from './step_helpers';
import { lf } from './interactive';
import { startFakeGithub } from '../../../../modules/github/__test__/fake_github';

const WASM_PATH = resolve(__dirname, '../../../../modules/github/dist/github.wasm');
const TOKEN = 'ghp_component_token';

const PROGRAMS: Record<string, string> = {
  walk: `gh = connect \`@lf/github\` using my_github

function walk(run: <manual-[:Invocations]->>) {
  repo = only(gh-[r:Repositories WHERE r.\`Full Name\` == "acme/api"]->)
  if (repo == null) { fail("no repository acme/api") }
  return repo-[p:\`Pull Requests\` WHERE p.State == "open"]->.Title
}

listen to manual-[:Invocations]-> fire walk
`,
  comment: `gh = connect \`@lf/github\` using my_github

function comment(run: <manual-[:Invocations]->>) {
  repo = only(gh-[r:Repositories WHERE r.\`Full Name\` == "acme/api"]->)
  if (repo == null) { fail("no repository acme/api") }
  pr = only(repo-[p:\`Pull Requests\` WHERE p.State == "open"]->)
  if (pr == null) { fail("no open pull request") }
  write pr-[:Comments]-> { Body: "Looking at this today." }
}

listen to manual-[:Invocations]-> fire comment
`,
  arrivals: `gh = connect \`@lf/github\` using my_github

function arrivals(n: <gh-[:Notifications]->>) {
  return "\${n.Reason}: \${n.Title}"
}

listen to gh-[n:Notifications WHERE n.Reason == "review_requested"]-> fire arrivals
`,
};

/** listen-fire run without blocking this process, which serves the fake GitHub: a step that never ends fails by name. */
async function run(dir: string, ...args: string[]): Promise<{ code: number; out: string }> {
  const running = lf(dir, args);
  try {
    return await within(args.join(' '), running.done);
  } catch (e) {
    running.stop();
    throw e;
  }
}

interface Shown {
  run?: { status?: string; returned?: { value?: unknown }; writeRecords?: Array<{ adapter: string; recordType: string; operation?: string }> };
}

/** The run a movement's latest run is, as `listen-fire runs show --json` gives it. */
async function shown(dir: string, movement: string): Promise<{ id: string; record: Shown; out: string }> {
  const runs = await ok('runs', lf(dir, ['runs']));
  const id = runs.trim().split('\n').find((line) => line.includes(`${movement}:${movement}`))?.split(' ')[0];
  assert.ok(id !== undefined, `no run of ${movement}:\n${runs}`);
  const out = await ok('runs show', lf(dir, ['runs', 'show', id, '--json']));
  return { id, record: JSON.parse(out) as Shown, out };
}

test('GitHub as its WebAssembly component: a walk, a comment written, and a polled notification arriving', { timeout: 5 * 60_000 }, async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/github build:component`);
  const github = await startFakeGithub({ token: TOKEN, pollIntervalSeconds: 0 });
  try {
    github.repo({ owner: 'acme', name: 'api' });
    github.pull('acme/api', { number: 42, title: 'Add retries', author: 'ada', reviewers: ['henry'] });
    github.pull('acme/api', { number: 41, title: 'Old work', state: 'closed' });

    const dir = join(mkdtempSync(join(tmpdir(), 'lf-github-component-')), 'github');
    assert.equal(lfSync(join(dir, '..'), 'init', 'github').code, 0);
    await ok('connect', lf(dir, ['connect', '@lf/github', '--yes']));
    assert.match(readFileSync(join(dir, 'externals/github/lf-external.yaml'), 'utf8'), /^component: "@lf\/github"$/m, 'connect installs GitHub as its component');
    await ok('credential add', lf(dir, ['credential', 'add', '--module', '@lf/github', 'my_github'], { answers: [TOKEN, github.url] }));
    for (const [name, text] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), text);
    const checked = await run(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    // The walk: the open pull requests of one repository.
    const walked = await run(dir, 'run', 'walk');
    assert.equal(walked.code, 0, walked.out);
    const walk = await shown(dir, 'walk');
    assert.equal(walk.record.run?.status, 'completed', walk.out);
    assert.deepEqual(walk.record.run?.returned?.value, ['Add retries'], walk.out);

    // The write: a comment on that pull request, which the fake now holds.
    const commented = await run(dir, 'run', 'comment');
    assert.equal(commented.code, 0, commented.out);
    const comment = await shown(dir, 'comment');
    assert.equal(comment.record.run?.status, 'completed', comment.out);
    assert.ok(comment.record.run?.writeRecords?.some((w) => w.adapter === 'github' && w.recordType === 'github:comment'), comment.out);
    assert.deepEqual(github.comments('acme/api', 42).map((c) => c.body), ['Looking at this today.']);

    // The poll: the first sets the mark and fires nothing; a thread that moves
    // after it arrives on the next, and fires once.
    const armed = await run(dir, 'run', '--poll', 'arrivals');
    assert.equal(armed.code, 0, armed.out);
    assert.match(armed.out, /github: arrivals:arrivals armed; it fires on changes from now/);
    // Far ahead on purpose: the mark was set at arm time from the clock, and an update only arrives if it is after the mark.
    const later = '2999-01-01T00:00:00Z';
    github.notify({ id: 't-review', reason: 'review_requested', repo: 'acme/api', type: 'PullRequest', number: 42, title: 'Add retries', updated_at: later });
    github.notify({ id: 't-watch', reason: 'subscribed', repo: 'acme/api', type: 'Release', title: 'v1.2.0', updated_at: later });
    const fired = await run(dir, 'run', '--poll', 'arrivals');
    assert.equal(fired.code, 0, fired.out);
    const runs = await ok('runs', lf(dir, ['runs']));
    assert.equal(runs.split('\n').filter((line) => line.includes('arrivals:arrivals')).length, 1, `one arrival, one run:\n${runs}`);
    const arrival = await shown(dir, 'arrivals');
    assert.equal(arrival.record.run?.status, 'completed', arrival.out);
    assert.equal(arrival.record.run?.returned?.value, 'review_requested: Add retries', arrival.out);
  } finally {
    await github.close();
  }
});
