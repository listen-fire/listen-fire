// A module written with the kit's streaming `fetch` and `ctx.files` (files_keeper_module/), run through
// `listen-fire run` against a fake vendor on loopback that the test starts and closes: a file downloaded as a stream
// into the store, uploaded plain (the vendor answers 429 once and receives the whole file again) and as multipart form,
// each checked by checksum at the vendor's end. The size is 3 MB; with LF_LARGE_FILES=1 it is 64 MB (the ordinary
// batch stays under a few minutes without it).

import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { copyFileSync, createReadStream, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfSync } from './example';
import { lf, ok } from './interactive';

const FIXTURE = resolve(__dirname, 'files_keeper_module');
const SIZE = process.env.LF_LARGE_FILES === '1' ? 64 * 1024 * 1024 : 3 * 1024 * 1024;
const PIECE = 65_536;
/** A module reaches a loopback vendor by its address with the port. */
const manifestFor = (vendor: string) => ({ name: '@lf/files-keeper', version: '0.0.0', lf: { component: 'fileskeeper.wasm', reaches: [new URL(vendor).host], capabilities: ['files'] } });

const roots: string[] = [];
const servers: Server[] = [];
after(() => {
  for (const server of servers) server.close();
  for (const root of roots) rmSync(root, { recursive: true, force: true });
});

/** Byte i of the vendor's file is i % 251. */
function patternChunk(at: number, total: number): Buffer {
  return Buffer.from(Uint8Array.from({ length: Math.min(PIECE, total - at) }, (_, i) => (at + i) % 251));
}

function patternSha(total: number): string {
  const hash = createHash('sha256');
  for (let at = 0; at < total; at += PIECE) hash.update(patternChunk(at, total));
  return hash.digest('hex');
}

interface Seen {
  uploads: Array<{ status: number; bytes: number; sha?: string; contentLength: string | undefined; lfCall: string | undefined }>;
  forms: Array<{ head: string; fileBytes: number; sha: string; tailOk: boolean; total: number; contentLength: string | undefined }>;
  echoes: string[];
  downloads: number;
}

async function drained(request: IncomingMessage): Promise<number> {
  let bytes = 0;
  for await (const chunk of request) bytes += (chunk as Buffer).length;
  return bytes;
}

/** The fake vendor: serves a file, takes it back plain and as a form, answers 429 to the first plain upload. */
async function startVendor(seen: Seen): Promise<string> {
  const server = createServer(async (request: IncomingMessage, response: ServerResponse) => {
    try {
      const url = request.url ?? '';
      if (url === '/big') {
        seen.downloads += 1;
        response.writeHead(200, { 'content-length': String(SIZE), 'content-type': 'application/octet-stream' });
        for (let at = 0; at < SIZE; at += PIECE) {
          if (!response.write(patternChunk(at, SIZE))) await new Promise((resume) => response.once('drain', resume));
        }
        response.end();
      } else if (url === '/echo') {
        const chunks: Buffer[] = [];
        for await (const chunk of request) chunks.push(chunk as Buffer);
        response.end(`got ${Buffer.concat(chunks).toString('utf8')}`);
      } else if (url === '/up') {
        const first = seen.uploads.length === 0;
        const hash = createHash('sha256');
        let bytes = 0;
        for await (const chunk of request) {
          bytes += (chunk as Buffer).length;
          hash.update(chunk as Buffer);
        }
        seen.uploads.push({ status: first ? 429 : 200, bytes, ...(first ? {} : { sha: hash.digest('hex') }), contentLength: request.headers['content-length'], lfCall: request.headers['lf-call']?.toString() });
        if (first) response.writeHead(429, { 'retry-after': '1' });
        response.end('{}');
      } else if (url === '/form') {
        const boundary = /boundary=(.+)$/.exec(request.headers['content-type'] ?? '')?.[1] ?? '';
        const tail = Buffer.from(`\r\n--${boundary}--\r\n`);
        let head = Buffer.alloc(0);
        let headDone = false;
        let held = Buffer.alloc(0);
        const hash = createHash('sha256');
        let fileBytes = 0;
        let total = 0;
        let headText = '';
        for await (const chunk of request) {
          total += (chunk as Buffer).length;
          let data = chunk as Buffer;
          if (!headDone) {
            head = Buffer.concat([head, data]);
            const first = head.indexOf('\r\n\r\n');
            const second = first < 0 ? -1 : head.indexOf('\r\n\r\n', first + 4);
            if (second < 0) continue;
            headText = head.subarray(0, second + 4).toString('utf8');
            data = head.subarray(second + 4);
            headDone = true;
          }
          const both = Buffer.concat([held, data]);
          const settled = Math.max(0, both.length - tail.length);
          hash.update(both.subarray(0, settled));
          fileBytes += settled;
          held = both.subarray(settled);
        }
        seen.forms.push({ head: headText, fileBytes, sha: hash.digest('hex'), tailOk: held.equals(tail), total, contentLength: request.headers['content-length'] });
        response.end('{}');
      } else {
        await drained(request);
        response.writeHead(404).end();
      }
    } catch {
      response.destroy();
    }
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
  const root = mkdtempSync(join(tmpdir(), 'lf-files-keeper-'));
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
  // The user's base address is what lends a module a loopback host; its declared hosts are reached over HTTPS only.
  await ok(lf(dir, ['connect', 'files_keeper', '--yes', '--base-url', vendor], { env }));
  await ok(lf(dir, ['credential', 'add', '--module', 'files_keeper', 'k1'], { answers: ['secret-token'], env }));
  return { dir, env };
}

function runs(project: { dir: string; env: Record<string, string> }, text: string): Promise<{ code: number; out: string; ms: number; peakKb: number }> {
  writeFileSync(
    join(project.dir, 'movements', 'keep.mvt'),
    `import { \`@lf/files_keeper\` as keeper } from adapters
import { k1 } from credentials

far = connect keeper using k1

function keep(run: <manual-[:Invocations]->>) {
  write far-[:Notes]-> { Text: "${text}" }
  return 1
}

listen to manual-[:Invocations]-> fire keep
`,
  );
  const bin = process.env.LF_BIN ?? 'listen-fire';
  const started = Date.now();
  return new Promise((done, failed) => {
    const child = spawn(bin, ['run', 'keep'], { cwd: project.dir, env: { ...process.env, ...project.env, NODE_NO_WARNINGS: '1' } });
    let out = '';
    child.stdout.on('data', (data: Buffer) => (out += data.toString()));
    child.stderr.on('data', (data: Buffer) => (out += data.toString()));
    const limit = setTimeout(() => child.kill('SIGTERM'), 170_000);
    // The host process holds the module's memory too; its peak is the most the module can have held.
    let peakKb = 0;
    const sampler = setInterval(() => {
      const kb = Number(spawnSync('ps', ['-o', 'rss=', '-p', String(child.pid)], { encoding: 'utf8', timeout: 2000 }).stdout.trim());
      if (Number.isFinite(kb)) peakKb = Math.max(peakKb, kb);
    }, 250);
    child.once('error', failed);
    child.once('close', (code) => {
      clearTimeout(limit);
      clearInterval(sampler);
      done({ code: code ?? -1, out, ms: Date.now() - started, peakKb });
    });
  });
}

function logged(out: string, prefix: string): string[] {
  const marker = `fileskeeper ${prefix}`;
  return out.split('\n').flatMap((line) => {
    if (!line.includes(marker)) return [];
    try {
      const message: unknown = Reflect.get(JSON.parse(line), 'message');
      return typeof message === 'string' && message.startsWith(marker) ? [message.slice(marker.length)] : [];
    } catch {
      return [];
    }
  });
}

function storedFiles(dir: string): string[] {
  try {
    return readdirSync(join(dir, '.lf/files/movement-files'), { withFileTypes: true, recursive: true })
      .filter((entry) => entry.isFile())
      .map((entry) => join(entry.parentPath, entry.name));
  } catch {
    return [];
  }
}

async function sha256Of(path: string): Promise<string> {
  const hash = createHash('sha256');
  for await (const chunk of createReadStream(path)) hash.update(chunk as Buffer);
  return hash.digest('hex');
}

test('a five byte body goes out from a module of the files world', async () => {
  const seen: Seen = { uploads: [], forms: [], echoes: [], downloads: 0 };
  const base = await startVendor(seen);
  const project = await setUp(base);
  const ran = await runs(project, `ping:${base}`);
  assert.equal(ran.code, 0, ran.out);
  assert.deepEqual(logged(ran.out, 'ping'), ['=200:got hello'], ran.out);
});

test('a file is downloaded as a stream into the store, then uploaded plain (one 429, then the whole file again) and as multipart', async () => {
  const seen: Seen = { uploads: [], forms: [], echoes: [], downloads: 0 };
  const base = await startVendor(seen);
  const project = await setUp(base);
  const ran = await runs(project, `roundtrip:${base}`);
  assert.equal(ran.code, 0, ran.out);
  assert.deepEqual([logged(ran.out, 'down'), logged(ran.out, 'up'), logged(ran.out, 'form')], [[`=${SIZE}`], ['=200'], ['=200']], ran.out);
  const expected = patternSha(SIZE);

  const files = storedFiles(project.dir);
  assert.equal(files.length, 1, JSON.stringify(files));
  assert.equal(await sha256Of(files[0]!), expected, 'the stored bytes differ from the vendor\'s file');

  assert.equal(seen.downloads, 1);
  assert.deepEqual(seen.uploads.map((upload) => [upload.status, upload.bytes, upload.contentLength]), [[429, SIZE, String(SIZE)], [200, SIZE, String(SIZE)]]);
  assert.equal(seen.uploads[1]!.sha, expected, 'the file sent again after the 429 differs');

  assert.equal(seen.forms.length, 1);
  const form = seen.forms[0]!;
  assert.equal(form.sha, expected, 'the multipart file differs');
  assert.equal(form.fileBytes, SIZE);
  assert.ok(form.tailOk, 'the form does not end with its closing boundary');
  assert.equal(String(form.total), form.contentLength, 'the form\'s Content-Length is not what was sent');
  assert.match(form.head, /name="title"\r\n\r\nbig "file"\r\n/);
  assert.match(form.head, /filename="big %22one%22\.bin"\r\nContent-Type: application\/octet-stream\r\n\r\n$/);
  console.log(`files-keeper roundtrip of ${SIZE} bytes: ${ran.ms} ms; peak resident ${Math.round(ran.peakKb / 1024)} MB of the host process running the module; lf-call seen by the vendor: ${seen.uploads.map((upload) => upload.lfCall ?? 'none').join(',')}`);
});
