// Random values drawn inside a WebAssembly component run by the built
// listen-fire, whose host lends `wasi:random/random`: two separate runs draw
// different bytes, ids and Math.random values (QuickJS's own Math.random
// replayed the same numbers in every run of one build), two calls in one run
// differ, 10,000 ids in one call are all different and version 4, and 1 MB
// drawn in chunks is roughly even. The component is module-kit's test fixture
// `dicer`, published to a registry in memory and added to a project; module-kit's
// component_random_draws test runs the same component through the kit's loader.
// The ids and the megabyte are larger than a run's history keeps of what a
// program returns, so the component sends them to this test's own server,
// through the host's HTTP, and they are judged as they arrived.

import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';
import { promisify } from 'node:util';

import { judgeBytes, judgeIds, judgeOnce } from '../../../../packages/module-kit/__test__/fixtures/dicer/judge';
import { startFakeRegistry } from './fake_registry';
import { lf } from './interactive';
import { ok } from './step_helpers';

const DICER = resolve(__dirname, '../../../../packages/module-kit/__test__/fixtures/dicer');
const TOKEN = 'dicer-publish-token-5b8e2f41c7';
// Any Node process started for the component project fails by name.
const NO_NODE = { LF_SERVE_MODULE: join(__dirname, 'serve_module_refused.sh') };

const work = mkdtempSync(join(tmpdir(), 'lf-random-component-'));
const env = { LF_CACHE_DIR: join(work, 'cache') };
const stops: (() => Promise<void> | void)[] = [];
after(async () => {
  for (const stop of stops) await stop();
  rmSync(work, { recursive: true, force: true });
});

const IMPORT = 'import { `@acme/dicer` as dicer } from plugins\n';

const PROGRAMS: Record<string, string> = {
  once: `${IMPORT}
function once(run: <manual-[:Invocations]->>) {
  return { first: dicer.draw("once"), second: dicer.draw("once") }
}

listen to manual-[:Invocations]-> fire once
`,
  ids: `${IMPORT}
function ids(run: <manual-[:Invocations]->>) {
  return dicer.draw("ids")
}

listen to manual-[:Invocations]-> fire ids
`,
  bytes: `${IMPORT}
function bytes(run: <manual-[:Invocations]->>) {
  return dicer.draw("bytes")
}

listen to manual-[:Invocations]-> fire bytes
`,
};

/** A server that keeps each body POSTed to /drawn/<mode>, by mode. */
async function receiving(): Promise<{ address: string; bodies: Map<string, string> }> {
  const bodies = new Map<string, string>();
  const server = createServer((request, response) => {
    const chunks: Buffer[] = [];
    request.on('data', (chunk: Buffer) => chunks.push(chunk));
    request.on('end', () => {
      const mode = /^\/drawn\/(\w+)$/.exec(request.url ?? '')?.[1];
      if (request.method !== 'POST' || mode === undefined) return void response.writeHead(404).end();
      bodies.set(mode, Buffer.concat(chunks).toString('utf8'));
      response.writeHead(200).end();
    });
  });
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  stops.push(() => new Promise<void>((closed) => server.close(() => closed())));
  return { address: `http://127.0.0.1:${(server.address() as AddressInfo).port}`, bodies };
}

function step(dir: string, args: string[], options: { answers?: string[]; env?: Record<string, string> } = {}): Promise<string> {
  return ok(args.join(' '), lf(dir, args, { ...options, env: { ...env, ...NO_NODE, ...options.env } }));
}

/** What each run of `movement` returned, oldest first. */
async function returned(dir: string, movement: string): Promise<unknown[]> {
  const runs = await step(dir, ['runs']);
  const ids = runs
    .trim()
    .split('\n')
    .filter((line) => line.includes(`${movement}:${movement}`))
    .map((line) => line.split(' ')[0] ?? '');
  assert.ok(ids.length > 0, `no run of ${movement}:\n${runs}`);
  const values: unknown[] = [];
  for (const id of ids) {
    const out = await step(dir, ['runs', 'show', id, '--json']);
    const record = JSON.parse(out) as { run?: { status?: string; returned?: { value?: unknown } } };
    assert.equal(record.run?.status, 'completed', out.slice(0, 2000));
    values.push(record.run?.returned?.value);
  }
  // `runs` lists the newest first.
  return values.reverse();
}

function text(value: unknown): string {
  if (typeof value !== 'string') assert.fail(`not text: ${JSON.stringify(value)?.slice(0, 500)}`);
  return value;
}

/** What one of the `once` program's two calls answered. */
function call(value: unknown, which: 'first' | 'second'): string {
  return text(Reflect.get(Object(value), which));
}

test('a WebAssembly module run by listen-fire draws fresh random bytes, ids and Math.random values in every run and every call', { timeout: 5 * 60_000 }, async () => {
  const { stdout } = await promisify(execFile)(process.execPath, [join(DICER, 'build.mjs')]);
  console.log(`dicer.wasm: ${(JSON.parse(stdout) as { bytes: number }).bytes} bytes`);
  const registry = await startFakeRegistry({ pushPassword: TOKEN });
  stops.push(() => registry.close());
  const address = `${registry.address}/acme/dicer`;
  const port = registry.address.split(':')[1] ?? '';
  await step(DICER, ['modules', 'publish', '.', '--to', address], { env: { [`LF_REGISTRY_TOKEN_127_0_0_1___${port}`]: TOKEN } });

  await step(work, ['init', 'dice']);
  const dir = join(work, 'dice');
  await step(dir, ['add', `${address}@0.1.0`, '--yes']);
  const server = await receiving();
  await step(dir, ['connect', '@acme/dicer', '--yes', '--base-url', server.address]);
  mkdirSync(join(dir, 'movements'), { recursive: true });
  for (const [name, program] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), program);
  assert.equal(await step(dir, ['check']), '4 file(s), 0 error(s)\n');

  // Two runs: each its own listen-fire process and its own instance of the component.
  await step(dir, ['run', 'once']);
  await step(dir, ['run', 'once']);
  const [first, second] = await returned(dir, 'once');
  // Each call answers two draws: the first call of each run, then the two calls of one run.
  const betweenRuns = judgeOnce(call(first, 'first'), call(second, 'first'));
  judgeOnce(call(first, 'first'), call(first, 'second'));
  console.log(`two runs, two draws in one call each: ${JSON.stringify(betweenRuns)}`);

  await step(dir, ['run', 'ids']);
  assert.match(text((await returned(dir, 'ids'))[0]), /^sent \d+ characters$/);
  assert.deepEqual(judgeIds(text(server.bodies.get('ids'))), { ids: 10_000, distinct: 10_000 });

  await step(dir, ['run', 'bytes']);
  assert.match(text((await returned(dir, 'bytes'))[0]), /^sent \d+ characters$/);
  console.log(`1 MB from the component: ${JSON.stringify(judgeBytes(text(server.bodies.get('bytes'))))}`);
});
