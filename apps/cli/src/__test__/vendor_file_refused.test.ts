// A write whose file a vendor holds, and the host cannot take whole: what reaches the vendor. The module is the
// files keeper (files_keeper_module/), run through `listen-fire run` against a fake vendor on loopback that
// records every connection and every request. The vendor lists one note whose file lives at the vendor and is
// served at `/served`; a program walks to that note and writes its file onto another note.

import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import type { Socket } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfSync, lfCommand } from './example';
import { lf, ok } from './interactive';

const FIXTURE = resolve(__dirname, 'files_keeper_module');
const manifestFor = (vendor: string) => ({ name: '@lf/files-keeper', version: '0.0.0', lf: { component: 'fileskeeper.wasm', reaches: [new URL(vendor).host], capabilities: ['files'] } });

const roots: string[] = [];
const servers: Server[] = [];
after(() => {
  for (const server of servers) server.close();
  for (const root of roots) rmSync(root, { recursive: true, force: true });
});

interface Recorded {
  connections: number;
  requests: string[];
}

/** The fake vendor: lists the note, serves `/served` as `servedAs` says, and records what reached it. */
async function startVendor(recorded: Recorded, servedAs: 'whole' | 'refused'): Promise<string> {
  const server = createServer((request: IncomingMessage, response: ServerResponse) => {
    recorded.requests.push(`${request.method} ${request.url}`);
    request.resume();
    if (request.url?.startsWith('/notes') === true) {
      const address = server.address();
      const port = typeof address === 'object' && address !== null ? address.port : 0;
      response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ link: `http://127.0.0.1:${port}/served` }));
    } else if (request.url === '/served' && servedAs === 'whole') {
      response.writeHead(200, { 'content-type': 'text/plain' }).end('the vendor\'s file');
    } else {
      response.writeHead(403).end('no');
    }
  });
  server.on('connection', (_socket: Socket) => {
    recorded.connections += 1;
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
  const root = mkdtempSync(join(tmpdir(), 'lf-vendor-file-'));
  roots.push(root);
  const modules = join(root, 'modules');
  mkdirSync(join(modules, 'files-keeper'), { recursive: true });
  copyFileSync(built(), join(modules, 'files-keeper', 'fileskeeper.wasm'));
  writeFileSync(join(modules, 'files-keeper', 'package.json'), JSON.stringify(manifestFor(vendor)));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
  mkdirSync(join(dir, 'externals', 'files_keeper'), { recursive: true });
  writeFileSync(join(dir, 'externals', 'files_keeper', 'lf-external.yaml'), 'name: files_keeper\ncomponent: "@lf/files-keeper"\n');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), '', { mode: 0o600 });
  const env = { LF_MODULES_DIR: modules };
  await ok(lf(dir, ['connect', 'files_keeper', '--yes', '--base-url', vendor], { env }));
  await ok(lf(dir, ['credential', 'add', '--module', 'files_keeper', 'k1'], { answers: ['secret-token'], env }));
  return { dir, env };
}

function lfAsync(project: { dir: string; env: Record<string, string> }, ...args: string[]): Promise<{ code: number; out: string }> {
  return new Promise((done) => {
    const child = spawn(...lfCommand(args), { cwd: project.dir, env: { ...process.env, ...project.env, NODE_NO_WARNINGS: '1' } });
    let out = '';
    child.stdout.on('data', (chunk: Buffer) => (out += chunk.toString()));
    child.stderr.on('data', (chunk: Buffer) => (out += chunk.toString()));
    child.on('close', (code) => done({ code: code ?? -1, out }));
  });
}

/** The program walks to the note whose file the vendor holds and writes that file onto a note of its own. */
async function sendsTheVendorsFile(project: { dir: string; env: Record<string, string> }) {
  writeFileSync(
    join(project.dir, 'movements', 'keep.mvt'),
    `import { \`@lf/files_keeper\` as keeper } from adapters
import { k1 } from credentials

far = connect keeper using k1

function keep(run: <manual-[:Invocations]->>) {
  far-[n:Notes WHERE n.Text == "served"]-> {
    write far-[:Notes]-> { Text: "plain", Attachment: n.Attachment }
  }
  return 1
}

listen to manual-[:Invocations]-> fire keep
`,
  );
  const ran = await lfAsync(project, 'run', 'keep', '--json');
  const [first] = JSON.parse(ran.out.split('\n')[0] ?? '').runs as Array<{ runId: string }>;
  const shown = await lfAsync(project, 'runs', 'show', first!.runId, '--json');
  return { code: ran.code, run: (JSON.parse(shown.out.split('\n')[0] ?? '') as { run: { status: string; writeFailed: unknown; error?: string } }).run };
}

test('a vendor file the host cannot take whole sends the vendor nothing beyond the host\'s own read of the file, and the write is reported not applied', async () => {
  const recorded: Recorded = { connections: 0, requests: [] };
  const base = await startVendor(recorded, 'refused');
  const project = await setUp(base);
  recorded.connections = 0;
  recorded.requests.length = 0;
  const ran = await sendsTheVendorsFile(project);
  assert.notEqual(ran.code, 0);
  assert.equal(ran.run.status, 'failed');
  assert.equal(ran.run.writeFailed, 'notApplied', JSON.stringify(ran.run));
  // The listing (two pages) and the host's one read of the file, which the vendor refused: no upload, no other request.
  assert.deepEqual(recorded.requests.filter((request) => !request.startsWith('GET /notes')), ['GET /served'], recorded.requests.join('\n'));
  assert.ok(recorded.requests.every((request) => request.startsWith('GET ')), recorded.requests.join('\n'));
  console.log(`the vendor recorded ${recorded.connections} connections and these requests: ${recorded.requests.join(' | ')}`);
});

test('the same write with a file the vendor serves whole completes, so the walk above reached the write', async () => {
  const recorded: Recorded = { connections: 0, requests: [] };
  const base = await startVendor(recorded, 'whole');
  const project = await setUp(base);
  const ran = await sendsTheVendorsFile(project);
  assert.equal(ran.code, 0, JSON.stringify(ran.run));
  assert.equal(ran.run.status, 'completed');
  assert.deepEqual(recorded.requests.filter((request) => !request.startsWith('GET /notes')), ['GET /served'], recorded.requests.join('\n'));
});
