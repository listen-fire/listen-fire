// A module that declares `hostLimits` (host_limits_module/), run as the WebAssembly component it is, through the built
// listen-fire, against a fake vendor on loopback. The module allows one request at a time per credential and sends its
// requests with plain fetches, so every wait the vendor sees is the host's counting, not the module's. Timing tests
// assert lower bounds only, except the one that shows a request is not held, which holds a quiet of 30 s against 10 s.

import './no_module_process';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, type Server } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfSync } from './example';
import { lf } from './interactive';
import { ok, within } from './step_helpers';

const MODULE = resolve(__dirname, 'host_limits_module');
const NAME = '@lf/host-limits';
const TOKENS: Record<string, string> = { cred_a: 'token-a', cred_b: 'token-b' };

const roots: string[] = [];
const servers: Server[] = [];
after(() => {
  for (const server of servers) server.close();
  for (const root of roots) rmSync(root, { recursive: true, force: true });
});

interface Seen {
  path: string;
  token: string;
  /** performance.now() when the request arrived and when its answer was written. */
  from: number;
  to: number;
}

interface Vendor {
  url: string;
  seen: Seen[];
}

/** A vendor that answers each request after `holdMs`, the first with `firstAnswer` when given (a 429 and the quiet it asks). */
async function startVendor(options: { holdMs: number; first?: { retryAfter: number } }): Promise<Vendor> {
  const seen: Seen[] = [];
  const server = createServer((request, response) => {
    const from = performance.now();
    const entry: Seen = { path: request.url ?? '', token: (request.headers.authorization ?? '').replace('Bearer ', ''), from, to: from };
    seen.push(entry);
    const answer = seen.length === 1 && options.first !== undefined ? { status: 429, headers: { 'Retry-After': String(options.first.retryAfter) } } : { status: 200, headers: {} };
    setTimeout(() => {
      response.writeHead(answer.status, { 'Content-Type': 'application/json', ...answer.headers });
      response.end('{}');
      entry.to = performance.now();
    }, options.holdMs);
  });
  servers.push(server);
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object');
  return { url: `http://127.0.0.1:${address.port}`, seen };
}

let built: { hostLimits: string; plain: string } | undefined;
function wasms(): { hostLimits: string; plain: string } {
  built ??= JSON.parse(execFileSync(process.execPath, [join(MODULE, 'build.mjs')], { encoding: 'utf8' }).trim().split('\n').pop() ?? '');
  assert.ok(built !== undefined);
  return built;
}

const PROGRAMS: Record<string, string> = {
  walk: `x = connect \`${NAME}\` using cred_a

function walk(run: <manual-[:Invocations]->>) {
  return only(x-[:Items]->)?.Statuses
}

listen to manual-[:Invocations]-> fire walk
`,
  same: `a1 = connect \`${NAME}\` using cred_a
a2 = connect \`${NAME}\` using cred_a

function readOne() {
  return only(a1-[:Items]->)?.Statuses
}

function readTwo() {
  return only(a2-[:Items]->)?.Statuses
}

function same(run: <manual-[:Invocations]->>) {
  both = all(readOne, readTwo)
  return 1
}

listen to manual-[:Invocations]-> fire same
`,
  two: `a = connect \`${NAME}\` using cred_a
b = connect \`${NAME}\` using cred_b

function readA() {
  return only(a-[:Items]->)?.Statuses
}

function readB() {
  return only(b-[:Items]->)?.Statuses
}

function two(run: <manual-[:Invocations]->>) {
  both = all(readA, readB)
  return 1
}

listen to manual-[:Invocations]-> fire two
`,
  global: `a = connect \`${NAME}\` using cred_a
b = connect \`${NAME}\` using cred_b

function writeA() {
  write a-[:Notes]-> { Text: "from a" }
  return 1
}

function writeB() {
  write b-[:Notes]-> { Text: "from b" }
  return 2
}

function global(run: <manual-[:Invocations]->>) {
  both = all(writeA, writeB)
  return 1
}

listen to manual-[:Invocations]-> fire global
`,
};

async function project(vendor: Vendor, variant: 'hostLimits' | 'plain'): Promise<{ dir: string; env: Record<string, string> }> {
  const root = mkdtempSync(join(tmpdir(), 'lf-host-limits-'));
  roots.push(root);
  const modules = join(root, 'modules');
  mkdirSync(join(modules, 'host-limits'), { recursive: true });
  copyFileSync(wasms()[variant], join(modules, 'host-limits', 'hostlimits.wasm'));
  writeFileSync(join(modules, 'host-limits', 'package.json'), JSON.stringify({ name: NAME, version: '0.0.0', lf: { name: NAME, component: 'hostlimits.wasm', reaches: [new URL(vendor.url).host] } }));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
  const env = { LF_MODULES_DIR: modules };
  await ok('connect', lf(dir, ['connect', NAME, '--yes', '--base-url', vendor.url], { env }));
  for (const [credential, token] of Object.entries(TOKENS)) await ok(`credential add ${credential}`, lf(dir, ['credential', 'add', '--module', NAME, credential], { answers: [token], env }));
  for (const [name, text] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), text);
  return { dir, env };
}

async function run(where: { dir: string; env: Record<string, string> }, args: string[], env: Record<string, string> = {}): Promise<{ code: number; out: string; ms: number }> {
  const started = performance.now();
  const running = lf(where.dir, args, { env: { ...where.env, ...env } });
  try {
    const { code, out } = await within(args.join(' '), running.done, 120_000);
    return { code, out, ms: performance.now() - started };
  } catch (error) {
    running.stop();
    throw error;
  }
}

async function returned(where: { dir: string; env: Record<string, string> }, movement: string): Promise<unknown> {
  const runs = await ok('runs', lf(where.dir, ['runs'], { env: where.env }));
  const id = runs.trim().split('\n').find((line) => line.includes(`${movement}:${movement}`))?.split(' ')[0];
  assert.ok(id !== undefined, `no run of ${movement}:\n${runs}`);
  const shown: unknown = JSON.parse(await ok('runs show', lf(where.dir, ['runs', 'show', id, '--json'], { env: where.env })));
  const value: unknown = Reflect.get(Object(Reflect.get(Object(Reflect.get(Object(shown), 'run')), 'returned')), 'value');
  return value;
}

const overlap = (x: Seen, y: Seen): boolean => x.from < y.to && y.from < x.to;

test('listen_fire_run_holds_the_second_request_after_a_429', { timeout: 5 * 60_000 }, async () => {
  const vendor = await startVendor({ holdMs: 0, first: { retryAfter: 2 } });
  const where = await project(vendor, 'hostLimits');
  const ran = await run(where, ['run', 'walk']);
  assert.equal(ran.code, 0, ran.out);
  assert.equal(vendor.seen.length, 2, 'the module sends two requests');
  const [first, second] = vendor.seen;
  assert.ok(first !== undefined && second !== undefined);
  assert.ok(second.from - first.from >= 2000, `the vendor saw its requests ${second.from - first.from} ms apart`);
  assert.ok(ran.ms >= 2000, `the run took ${ran.ms} ms`);
  assert.equal(await returned(where, 'walk'), '429,200');
});

test('a_component_without_hostLimits_is_not_held', { timeout: 5 * 60_000 }, async () => {
  const vendor = await startVendor({ holdMs: 0, first: { retryAfter: 30 } });
  const where = await project(vendor, 'plain');
  const ran = await run(where, ['run', 'walk']);
  assert.equal(ran.code, 0, ran.out);
  const [first, second] = vendor.seen;
  assert.ok(first !== undefined && second !== undefined, 'the module sends two requests');
  // Held after the 429, the second would come 30 s after the first.
  assert.ok(second.from - first.from < 10_000, `the vendor saw its requests ${second.from - first.from} ms apart`);
  assert.equal(await returned(where, 'walk'), '429,200');
});

test('two_calls_of_one_credential_take_turns_two_credentials_do_not', { timeout: 5 * 60_000 }, async () => {
  const vendor = await startVendor({ holdMs: 700 });
  const where = await project(vendor, 'hostLimits');
  const same = await run(where, ['run', 'same']);
  assert.equal(same.code, 0, same.out);
  assert.equal(vendor.seen.length, 4, 'two calls of two requests each');
  assert.ok(vendor.seen.every((entry) => entry.token === 'token-a'));
  for (const [i, x] of vendor.seen.entries()) for (const y of vendor.seen.slice(i + 1)) assert.ok(!overlap(x, y), `one credential had two requests at the vendor at once: ${JSON.stringify([x, y])}`);

  vendor.seen.length = 0;
  const two = await run(where, ['run', 'two']);
  assert.equal(two.code, 0, two.out);
  assert.equal(vendor.seen.length, 4);
  const a = vendor.seen.filter((entry) => entry.token === 'token-a');
  const b = vendor.seen.filter((entry) => entry.token === 'token-b');
  assert.equal(a.length, 2);
  assert.equal(b.length, 2);
  assert.ok(a.some((x) => b.some((y) => overlap(x, y))), `two credentials never had a request each at the vendor at once: ${JSON.stringify(vendor.seen)}`);
  for (const group of [a, b]) assert.ok(!overlap(group[0] as Seen, group[1] as Seen), 'one credential had two requests at once');
});

test('a_module_using_global_fetch_with_two_credentials_in_flight_is_refused', { timeout: 5 * 60_000 }, async () => {
  const vendor = await startVendor({ holdMs: 700 });
  const where = await project(vendor, 'hostLimits');
  const ran = await run(where, ['run', 'global']);
  assert.notEqual(ran.code, 0, ran.out);
  assert.match(ran.out, /the global fetch was refused/);
  assert.deepEqual(vendor.seen.filter((entry) => entry.path.startsWith('/global')), [], `the vendor received a request the host could not count under one credential:\n${ran.out}`);
  assert.equal(vendor.seen.length, 4, 'each call sent the two requests it named, and no more');
});

test('a_request_that_cannot_get_a_place_in_time_fails_the_call_by_name', { timeout: 5 * 60_000 }, async () => {
  const vendor = await startVendor({ holdMs: 0, first: { retryAfter: 30 } });
  const where = await project(vendor, 'hostLimits');
  const ran = await run(where, ['run', 'walk'], { LF_MODULE_REQUEST_WAIT_MS: '300' });
  assert.notEqual(ran.code, 0, ran.out);
  assert.ok(ran.out.includes(NAME), `the failure does not name the module:\n${ran.out}`);
  assert.ok(ran.out.includes('cred_a'), `the failure does not name the credential entry:\n${ran.out}`);
  assert.match(ran.out, /rate limit|limits/);
  assert.equal(vendor.seen.length, 1, 'the second request was sent');
  assert.ok(ran.ms < 25_000, `the run waited for the vendor's quiet: ${ran.ms} ms`);
});

test('a_bad_value_of_the_wait_variable_refuses_to_start_by_name', { timeout: 2 * 60_000 }, async () => {
  const vendor = await startVendor({ holdMs: 0 });
  const where = await project(vendor, 'hostLimits');
  const ran = await run(where, ['check'], { LF_MODULE_REQUEST_WAIT_MS: 'ten' });
  assert.notEqual(ran.code, 0, ran.out);
  assert.match(ran.out, /LF_MODULE_REQUEST_WAIT_MS/);
  assert.deepEqual(vendor.seen, []);
});
