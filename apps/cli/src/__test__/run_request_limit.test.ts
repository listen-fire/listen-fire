// A run's limit on requests to outside systems (lf.yaml's `maxRunRequests`):
// a module's answer states how many requests its call made, and an answer that
// states none counts one. The fake module (request_counting_module) states what
// `stated.json` says and logs each record written; the count is kept across a
// wait, so a resumed run fails at the run's sum, not at its own segment's count.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { appendFileSync, copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { lf, lfCommand, project } from './example';

const WRITES = (names: string[]) => names.map((name) => `  write counter-[:Items]-> { Name: "${name}" }\n`).join('');

function program(body: string): string {
  return `counter = connect #counter

function go(run: <manual-[:Invocations]->>) {
${body}}

listen to manual-[:Invocations]-> fire go
`;
}

interface Counting {
  /** What each answer states: a number on each write (0 on every other call), or nothing at all. */
  requests: number | undefined;
  /** lf.yaml's `maxRunRequests`, as written; none: the default. */
  limit?: string;
  body: string;
}

function counting({ requests, limit, body }: Counting): string {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  const folder = join(dir, 'externals/counter');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, 'request_counting_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'stated.json'), JSON.stringify(requests === undefined ? {} : { requests }));
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: counter\nkind: adapter\ncommand: [node, serve.mjs]\n');
  writeFileSync(join(dir, 'movements/go.mvt'), program(body));
  if (limit !== undefined) appendFileSync(join(dir, 'lf.yaml'), `\nmaxRunRequests: ${limit}\n`);
  return dir;
}

function written(dir: string): string[] {
  const log = join(dir, 'externals/counter/written.log');
  return existsSync(log) ? readFileSync(log, 'utf8').split('\n').filter((line) => line !== '') : [];
}

function called(dir: string): string[] {
  const log = join(dir, 'externals/counter/called.log');
  return existsSync(log) ? readFileSync(log, 'utf8').split('\n').filter((line) => line !== '') : [];
}

const REACHED = (made: number) =>
  `Run request limit reached: this run made ${made} requests to outside systems, the most one run may make (lf.yaml's maxRunRequests). The next was to "counter". If the run needs more, raise maxRunRequests in lf.yaml; otherwise narrow the walk with a WHERE or a LIMIT.`;

test('a run stops at maxRunRequests and the text says what to raise', () => {
  const dir = counting({ requests: 2, limit: '5', body: WRITES(['1', '2', '3', '4', '5']) });
  const run = lf(dir, 'run', 'go');
  assert.equal(run.code, 1, run.out);
  // 2, 4, then 6: the call that crosses the limit completes, and the next is refused.
  assert.deepEqual(written(dir), ['1', '2', '3']);
  assert.ok(run.out.includes(REACHED(6)), run.out);
  const runId = /^run (\S+) /m.exec(run.out)?.[1] ?? '';
  const shown = JSON.parse(lf(dir, 'runs', 'show', runId, '--json').out) as { run: { status: string; error: string } };
  assert.equal(shown.run.status, 'failed');
  assert.ok(shown.run.error.includes(REACHED(6)), shown.run.error);
});

test('an answer that states no requests counts one per call', () => {
  const dir = counting({ requests: undefined, limit: '4', body: WRITES(['1', '2', '3', '4', '5']) });
  const run = lf(dir, 'run', 'go');
  assert.equal(run.code, 1, run.out);
  // The run's four calls, one request each: what an Item is, then the first write's two calls and the second's
  // resolveEntity. The second write's createRecord is refused.
  assert.deepEqual(called(dir).slice(-4), ['describe', 'resolveEntity', 'createRecord', 'resolveEntity'], called(dir).join(' '));
  assert.deepEqual(written(dir), ['1']);
  assert.ok(run.out.includes(REACHED(4)), run.out);
});

test('maxRunRequests of 0, or text, refuses the project by name', () => {
  for (const limit of ['0', '-1', '1.5', '"10k"', 'lots']) {
    const dir = counting({ requests: 1, limit, body: WRITES(['1']) });
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 1, `${limit}: ${checked.out}`);
    assert.ok(
      checked.out.includes('lf.yaml: maxRunRequests: a whole number, at least 1, of the requests one run may make to outside systems (default 10000)'),
      `${limit}: ${checked.out}`,
    );
  }
});

test('a set REMOTE_ADAPTER_MAX_CALLS_PER_RUN refuses the run naming maxRunRequests', () => {
  for (const value of ['2000', '0', '']) {
    const dir = counting({ requests: 1, body: WRITES(['1']) });
    const run = spawnSync(...lfCommand(['run', 'go']), { cwd: dir, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1', REMOTE_ADAPTER_MAX_CALLS_PER_RUN: value } });
    const out = `${run.stdout}${run.stderr}`;
    assert.equal(run.status, 1, `${value}: ${out}`);
    assert.ok(
      out.includes(
        'REMOTE_ADAPTER_MAX_CALLS_PER_RUN is retired in listen-fire 0.18: a run\'s limit now counts requests to outside systems. Set maxRunRequests in lf.yaml (default 10000) and unset the variable.',
      ),
      `${value}: ${out}`,
    );
    assert.deepEqual(written(dir), [], value);
  }
});

test('a resumed run refuses a set REMOTE_ADAPTER_MAX_CALLS_PER_RUN', () => {
  const dir = counting({ requests: 1, body: `${WRITES(['1'])}  await sleep(1h)\n${WRITES(['2'])}` });
  const run = lf(dir, 'run', 'go');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /go parked/);
  const runId = /^run (\S+) /m.exec(run.out)?.[1] ?? '';
  const resumed = spawnSync(...lfCommand(['resume', runId]), { cwd: dir, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1', REMOTE_ADAPTER_MAX_CALLS_PER_RUN: '2000' } });
  const out = `${resumed.stdout}${resumed.stderr}`;
  assert.ok(
    out.includes(
      'REMOTE_ADAPTER_MAX_CALLS_PER_RUN is retired in listen-fire 0.18: a run\'s limit now counts requests to outside systems. Set maxRunRequests in lf.yaml (default 10000) and unset the variable.',
    ),
    out,
  );
  assert.deepEqual(written(dir), ['1']);
});

test('a walk with onError warn still fails the run at maxRunRequests', () => {
  const body = `  names = ["1", "2", "3", "4", "5"]
  map(names, (name) => {
    write counter-[:Items]-> { Name: name }
    return name
  }, { onError: "warn", concurrency: 1 })
`;
  const dir = counting({ requests: 2, limit: '5', body });
  const run = lf(dir, 'run', 'go');
  assert.equal(run.code, 1, run.out);
  assert.deepEqual(written(dir), ['1', '2', '3']);
  assert.ok(run.out.includes(REACHED(6)), run.out);
  const runId = /^run (\S+) /m.exec(run.out)?.[1] ?? '';
  const shown = JSON.parse(lf(dir, 'runs', 'show', runId, '--json').out) as { run: { status: string } };
  assert.equal(shown.run.status, 'failed');
});

test('the count carries across a wait', () => {
  const dir = counting({ requests: 2, limit: '5', body: `${WRITES(['1', '2'])}  await sleep(1h)\n${WRITES(['3', '4'])}` });
  const run = lf(dir, 'run', 'go');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /go parked/);
  assert.deepEqual(written(dir), ['1', '2']);
  const runId = /^run (\S+) /m.exec(run.out)?.[1] ?? '';
  // The resumed segment made 2 of its own: the run's 4 before the wait are what stop it at 6.
  const resumed = lf(dir, 'resume', runId);
  assert.match(resumed.out, /go failed/, resumed.out);
  assert.deepEqual(written(dir), ['1', '2', '3']);
  assert.ok(resumed.out.includes(REACHED(6)), resumed.out);
});
