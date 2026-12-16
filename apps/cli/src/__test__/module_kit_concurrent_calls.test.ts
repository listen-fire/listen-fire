// Two calls at once on one kept instance of a module written with the kit (files_keeper_module/), run through
// `listen-fire run` against a fake vendor on loopback. Each call streams a body to the vendor; the total a call
// may send is 1 GiB. The host charges a request to the call that sent it, so 600 MiB from each of two calls is
// two calls within their totals (charged to both it would be 1.2 GiB each), and one call streaming 1100 MiB is
// cut while the other, sending 100 MiB, is not. The vendor must receive no `lf-call` header. Both send over a gigabyte,
// so they run only with LF_LARGE_FILES=1.

import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfSync } from './example';
import { lf, ok } from './interactive';

const FIXTURE = resolve(__dirname, 'files_keeper_module');
const MIB = 1024 * 1024;
// The total a call may send is 1 GiB, so these tests send that much through loopback: only on request.
const LARGE = process.env.LF_LARGE_FILES === '1' ? false : 'sends over a gigabyte through loopback; set LF_LARGE_FILES=1';
const manifestFor = (vendor: string) => ({ name: '@lf/files-keeper', version: '0.0.0', lf: { component: 'fileskeeper.wasm', reaches: [new URL(vendor).host], capabilities: ['files'] } });

const roots: string[] = [];
const servers: Server[] = [];
after(() => {
  for (const server of servers) server.close();
  for (const root of roots) rmSync(root, { recursive: true, force: true });
});

interface Seen {
  /** The bytes each request to `/sink` carried before it ended, and whether it ended whole. */
  sinks: Array<{ bytes: number; whole: boolean }>;
  /** Every header name any request carried. */
  names: Set<string>;
}

async function startVendor(seen: Seen): Promise<string> {
  const server = createServer(async (request: IncomingMessage, response: ServerResponse) => {
    for (const name of Object.keys(request.headers)) seen.names.add(name);
    let bytes = 0;
    let whole = false;
    request.on('end', () => (whole = true));
    try {
      for await (const chunk of request) bytes += (chunk as Buffer).length;
    } catch {
      // The host cut the body.
    }
    seen.sinks.push({ bytes, whole });
    if (whole) response.end('ok');
    else response.destroy();
  });
  servers.push(server);
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object');
  return `http://127.0.0.1:${address.port}`;
}

let wasm: string | undefined;
function built(): string {
  wasm ??= execFileSync(process.execPath, [join(FIXTURE, 'build.mjs')], { encoding: 'utf8' }).trim();
  return wasm;
}

async function setUp(vendor: string): Promise<{ dir: string; env: Record<string, string> }> {
  const root = mkdtempSync(join(tmpdir(), 'lf-concurrent-calls-'));
  roots.push(root);
  const modules = join(root, 'modules');
  mkdirSync(join(modules, 'files-keeper'), { recursive: true });
  copyFileSync(built(), join(modules, 'files-keeper', 'fileskeeper.wasm'));
  writeFileSync(join(modules, 'files-keeper', 'package.json'), JSON.stringify(manifestFor(vendor)));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
  mkdirSync(join(dir, 'externals', 'files-keeper'), { recursive: true });
  writeFileSync(join(dir, 'externals', 'files-keeper', 'lf-external.yaml'), 'name: files-keeper\ncomponent: "@lf/files-keeper"\n');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), '', { mode: 0o600 });
  const env = { LF_MODULES_DIR: modules };
  await ok(lf(dir, ['connect', 'files-keeper', '--yes', '--base-url', vendor], { env }));
  await ok(lf(dir, ['credential', 'add', '--module', 'files-keeper', 'k1'], { answers: ['secret-token'], env }));
  return { dir, env };
}

/** One run in which two writes are made at once, each a call of the one kept instance. */
function runsTwoAtOnce(project: { dir: string; env: Record<string, string> }, vendor: string, mib: [number, number]): Promise<{ code: number; out: string }> {
  writeFileSync(
    join(project.dir, 'movements', 'keep.mvt'),
    `import { \`@lf/files-keeper\` as keeper } from adapters
import { k1 } from credentials

far = connect keeper using k1

function pushOne() {
  write far-[:Notes]-> { Text: "push:${vendor}:${mib[0]}" }
  return 1
}

function pushTwo() {
  write far-[:Notes]-> { Text: "push:${vendor}:${mib[1]}" }
  return 2
}

function keep(run: <manual-[:Invocations]->>) {
  both = all(pushOne, pushTwo)
  return 1
}

listen to manual-[:Invocations]-> fire keep
`,
  );
  const bin = process.env.LF_BIN ?? 'listen-fire';
  return new Promise((done, failed) => {
    const child = spawn(bin, ['run', 'keep'], { cwd: project.dir, env: { ...process.env, ...project.env, NODE_NO_WARNINGS: '1' } });
    let out = '';
    child.stdout.on('data', (data: Buffer) => (out += data.toString()));
    child.stderr.on('data', (data: Buffer) => (out += data.toString()));
    const limit = setTimeout(() => child.kill('SIGTERM'), 170_000);
    child.once('error', failed);
    child.once('close', (code) => {
      clearTimeout(limit);
      done({ code: code ?? -1, out });
    });
  });
}

function logged(out: string): string[] {
  return out.split('\n').flatMap((line) => {
    try {
      const message: unknown = Reflect.get(JSON.parse(line), 'message');
      return typeof message === 'string' && message.startsWith('fileskeeper push') ? [message.slice('fileskeeper '.length)] : [];
    } catch {
      return [];
    }
  });
}

test('two calls at once on one instance are each charged only their own bytes: 600 MiB from each is within each call\'s 1 GiB', { skip: LARGE }, async () => {
  const seen: Seen = { sinks: [], names: new Set() };
  const vendor = await startVendor(seen);
  const ran = await runsTwoAtOnce(await setUp(vendor), vendor, [600, 600]);
  console.log(`two at once, 600 and 600 MiB: code ${ran.code}; logged ${JSON.stringify(logged(ran.out))}; vendor received ${JSON.stringify(seen.sinks.map((sink) => [Math.round(sink.bytes / MIB), sink.whole]))}; headers ${[...seen.names].join(',')}`);
  assert.deepEqual(logged(ran.out).sort(), ['push600=200', 'push600=200'], ran.out);
  assert.deepEqual(seen.sinks.map((sink) => [sink.bytes, sink.whole]), [[600 * MIB, true], [600 * MIB, true]]);
  assert.ok(!seen.names.has('lf-call'), `the vendor received lf-call: ${[...seen.names].join(',')}`);
});

test('a call past its own total is cut while the call beside it is not', { skip: LARGE }, async () => {
  const seen: Seen = { sinks: [], names: new Set() };
  const vendor = await startVendor(seen);
  const ran = await runsTwoAtOnce(await setUp(vendor), vendor, [1100, 100]);
  console.log(`two at once, 1100 and 100 MiB: code ${ran.code}; logged ${JSON.stringify(logged(ran.out))}; vendor received ${JSON.stringify(seen.sinks.map((sink) => [Math.round(sink.bytes / MIB), sink.whole]))}; headers ${[...seen.names].join(',')}`);
  const said = logged(ran.out);
  assert.ok(said.includes('push100=200'), ran.out);
  assert.ok(said.some((line) => line.startsWith('push=err:')), ran.out);
  assert.ok(seen.sinks.some((sink) => sink.whole && sink.bytes === 100 * MIB));
  const cut = seen.sinks.find((sink) => !sink.whole);
  assert.ok(cut !== undefined && cut.bytes === 1024 * MIB, 'the long body was not cut at its own total of 1 GiB');
  assert.ok(!seen.names.has('lf-call'), `the vendor received lf-call: ${[...seen.names].join(',')}`);
});
