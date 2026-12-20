// `@lf/dropbox` built as a WebAssembly component, through the built listen-fire. The first test runs against the shared
// fake Dropbox (packages/fake-channels): a walk of the folders and files, a folder and a file made from inline text, and
// the walk again, each read back with `listen-fire runs show --json`. The second runs against a Dropbox stand-in of its
// own on loopback that keeps what it is sent by SHA-256: a 20 MiB file is copied (downloaded through the host, then
// uploaded, the first upload answered 429 so the whole file is sent again), and a download Dropbox cuts short fails the
// run and stores nothing. Dropbox's sign-in is still the shared fake's.

import './no_module_process';

import assert from 'node:assert/strict';
import { execFileSync, spawn, type ChildProcess } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';

import { lf as lfSync } from './example';
import { freePort, lf } from './interactive';
import { ok, within } from './step_helpers';

const PROGRAMS: Record<string, string> = {
  walk: `dbx = connect \`@lf/dropbox\` using my_dropbox

function walk(run: <manual-[:Invocations]->>) {
  return { folders: dbx-[f:Folders]->.Name, files: dbx-[f:Files]->.Name, inside: dbx-[f:Folders]->-[g:Files]->.Name }
}

listen to manual-[:Invocations]-> fire walk
`,
  make: `dbx = connect \`@lf/dropbox\` using my_dropbox

function make(run: <manual-[:Invocations]->>) {
  write dbx-[:Folders]-> { Name: "Archive" }
  write dbx-[:Files]-> { Name: "inline.txt", File: File.from("Written inline", "text") }
}

listen to manual-[:Invocations]-> fire make
`,
};

interface Entry {
  path: string;
  content: string | null;
  isFolder: boolean;
}

interface Fake {
  url: string;
  state(): Promise<Entry[]>;
  stop(): Promise<void>;
}

function isObject(value: unknown): value is object {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function entriesOf(value: unknown): Entry[] {
  if (!Array.isArray(value)) throw new Error(`the fake's state is not a list: ${JSON.stringify(value)}`);
  return value.map((entry: unknown): Entry => {
    const path = isObject(entry) ? Reflect.get(entry, 'path') : undefined;
    const content = isObject(entry) ? Reflect.get(entry, 'content') : undefined;
    const isFolder = isObject(entry) ? Reflect.get(entry, 'isFolder') : undefined;
    if (typeof path !== 'string' || (typeof content !== 'string' && content !== null) || typeof isFolder !== 'boolean') throw new Error(`not an entry of the fake: ${JSON.stringify(entry)}`);
    return { path, content, isFolder };
  });
}

async function fakeChannels(): Promise<Fake> {
  const cwd = mkdtempSync(join(tmpdir(), 'lf-dropbox-served-fake-'));
  const child: ChildProcess = spawn(process.execPath, [require.resolve('@listen-fire/fake-channels/bin/fake-channels.cjs')], {
    cwd,
    env: { ...process.env, FAKE_CHANNELS_PORT: '0' },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const exited = new Promise<void>((done) => child.once('exit', () => done()));
  const url = await new Promise<string>((found, failed) => {
    createInterface({ input: child.stdout! }).on('line', (line) => {
      const port = /running on http:\/\/127\.0\.0\.1:(\d+)/.exec(line)?.[1];
      if (port !== undefined) found(`http://127.0.0.1:${port}`);
    });
    void exited.then(() => failed(new Error('fake-channels exited before listening')));
  });
  return {
    url,
    state: async () => entriesOf(await (await fetch(`${url}/admin/dropbox/entry/state`)).json()),
    stop: async () => (child.kill('SIGTERM'), exited),
  };
}

/** listen-fire run without blocking this process, which serves the fake Dropbox: a step that never ends fails by name. */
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
  run?: { status?: string; returned?: { value?: unknown }; writeRecords?: { action?: string; recordType?: string; committed?: boolean }[] };
}

function shownOf(value: unknown): Shown {
  const run = isObject(value) ? Reflect.get(value, 'run') : undefined;
  if (run === undefined) return {};
  if (!isObject(run)) throw new Error(`run is not an object: ${JSON.stringify(run)}`);
  const status = Reflect.get(run, 'status');
  const returned = Reflect.get(run, 'returned');
  const records = Reflect.get(run, 'writeRecords');
  if (status !== undefined && typeof status !== 'string') throw new Error(`run.status is not text: ${JSON.stringify(status)}`);
  if (records !== undefined && !Array.isArray(records)) throw new Error(`run.writeRecords is not a list: ${JSON.stringify(records)}`);
  return {
    run: {
      ...(status === undefined ? {} : { status }),
      ...(isObject(returned) ? { returned: { value: Reflect.get(returned, 'value') } } : {}),
      ...(records === undefined ? {} : { writeRecords: records.map((record: unknown) => ({ action: textOf(record, 'action'), recordType: textOf(record, 'recordType'), committed: Reflect.get(isObject(record) ? record : {}, 'committed') === true })) }),
    },
  };
}

function textOf(value: unknown, key: string): string | undefined {
  const member = isObject(value) ? Reflect.get(value, key) : undefined;
  return typeof member === 'string' ? member : undefined;
}

/** The run a movement's latest run is, as `listen-fire runs show --json` gives it. */
async function shown(dir: string, movement: string): Promise<{ record: Shown; out: string }> {
  const runs = await ok('runs', lf(dir, ['runs']));
  const id = runs.trim().split('\n').find((line) => line.includes(`${movement}:${movement}`))?.split(' ')[0];
  assert.ok(id !== undefined, `no run of ${movement}:\n${runs}`);
  const out = await ok('runs show', lf(dir, ['runs', 'show', id, '--json']));
  return { record: shownOf(JSON.parse(out)), out };
}

/** A project with Dropbox connected as a component: `base` is where the module reaches Dropbox, `oauth` is the fake sign in. */
async function connected(options: { base: string; oauth: string }): Promise<string> {
  const { base, oauth } = options;
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-dropbox-served-')), 'dropbox');
  assert.equal(lfSync(join(dir, '..'), 'init', 'dropbox').code, 0);
  await ok('connect', lf(dir, ['connect', '@lf/dropbox', '--yes', '--base-url', base, '--oauth-authorize-url', `${oauth}/oauth/authorize`, '--oauth-token-url', `${oauth}/oauth/token`, '--client-id', 'lf-dropbox-app', '--client-secret', 'lf-dropbox-secret', '--redirect-port', '0']));
  assert.match(readFileSync(join(dir, 'externals/dropbox/lf-external.yaml'), 'utf8'), /^component:/m, 'Dropbox is installed as a component');

  const adding = lf(dir, ['credential', 'add', '--module', '@lf/dropbox', 'my_dropbox', '--credential', 'dropbox', '--headless', '--redirect-port', String(await freePort())], { answers: [''], more: true });
  const authorize = (await within('authorize address', adding.line(/^\s+http:\/\/127\.0\.0\.1:\d+\/oauth\/authorize\?/))).trim();
  const location = (await fetch(authorize, { redirect: 'manual' })).headers.get('location');
  assert.ok(location !== null);
  await within('paste prompt', adding.line(/paste the URL your browser was sent back to/));
  adding.answer(location);
  await ok('credential add', adding);
  return dir;
}

test('Dropbox as a component: a walk, a folder and an inline file made, and the walk again', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    const dir = await connected({ base: `${fake.url}/dropbox`, oauth: fake.url });
    for (const [name, text] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), text);
    const checked = await run(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    // The fake holds /Deals with one file in it.
    const walked = await run(dir, 'run', 'walk');
    assert.equal(walked.code, 0, walked.out);
    const walk = await shown(dir, 'walk');
    assert.equal(walk.record.run?.status, 'completed', walk.out);
    assert.deepEqual(walk.record.run?.returned?.value, { folders: ['Deals'], files: [], inside: ['foo-notes.txt'] }, walk.out);

    const made = await run(dir, 'run', 'make');
    assert.equal(made.code, 0, made.out);
    const make = await shown(dir, 'make');
    assert.equal(make.record.run?.status, 'completed', make.out);
    assert.deepEqual(
      make.record.run?.writeRecords?.map((record) => [record.recordType, record.action, record.committed]),
      [['Folder', 'create', true], ['File', 'create', true]],
      make.out,
    );
    // What reached Dropbox: the folder, and the file with the text's own bytes.
    const held = await fake.state();
    assert.equal(held.find((entry) => entry.path === '/Archive')?.isFolder, true);
    assert.equal(held.find((entry) => entry.path === '/inline.txt')?.content, 'Written inline');

    const again = await run(dir, 'run', 'walk');
    assert.equal(again.code, 0, again.out);
    const second = await shown(dir, 'walk');
    assert.deepEqual(second.record.run?.returned?.value, { folders: ['Deals', 'Archive'], files: ['inline.txt'], inside: ['foo-notes.txt'] }, second.out);
  } finally {
    await fake.stop();
  }
});

const SIZE = 20 * 1024 * 1024;
const PIECE = 65_536;
const CUT_AT = 5 * 1024 * 1024;

/** Byte i of the vendor's big file: a pattern a shorter or reordered copy does not match. */
function pieceOf(at: number): Buffer {
  return Buffer.from(Uint8Array.from({ length: Math.min(PIECE, SIZE - at) }, (_, i) => ((at + i) * 7 + Math.floor((at + i) / 251)) % 256));
}

const EXPECTED_SHA = (() => {
  const hash = createHash('sha256');
  for (let at = 0; at < SIZE; at += PIECE) hash.update(pieceOf(at));
  return hash.digest('hex');
})();

interface Received {
  path: string;
  length: string | undefined;
  bytes: number;
  sha256: string;
}

interface Stand {
  url: string;
  uploads: Received[];
  downloads: string[];
  slowDownOnce: boolean;
  stop(): Promise<void>;
}

/** A Dropbox of three 20 MiB files at the root: `big.bin`, `cut.bin`, which Dropbox stops sending at 5 MiB, and `hang.bin`, which it never starts to send. */
async function standIn(options: { host?: string; small?: number } = {}): Promise<Stand> {
  const state: Stand = { url: '', uploads: [], downloads: [], slowDownOnce: false, stop: async () => undefined };
  // `small` more files of 10 bytes each, in the one page Dropbox answers.
  const names = [...['big.bin', 'cut.bin', 'hang.bin'].map((name) => ({ name, size: SIZE })), ...Array.from({ length: options.small ?? 0 }, (_, n) => ({ name: `small-${String(n).padStart(4, '0')}.txt`, size: 10 }))];
  const listing = JSON.stringify({ entries: names.map(({ name, size }) => ({ '.tag': 'file', name, path_display: `/${name}`, size })), has_more: false, cursor: 'c' });
  const arg = (request: IncomingMessage): string => {
    const parsed: unknown = JSON.parse(String(request.headers['dropbox-api-arg'] ?? '{}'));
    const path = isObject(parsed) ? Reflect.get(parsed, 'path') : undefined;
    return typeof path === 'string' ? path : '';
  };
  const handle = async (request: IncomingMessage, response: ServerResponse) => {
    if (request.url?.endsWith('/2/files/list_folder')) {
      let text = '';
      for await (const chunk of request) text += chunk;
      const asked: unknown = JSON.parse(text);
      const path = isObject(asked) ? Reflect.get(asked, 'path') : undefined;
      response.writeHead(200, { 'content-type': 'application/json' }).end(path === '' || path === undefined ? listing : JSON.stringify({ entries: [], has_more: false, cursor: 'c' }));
      return;
    }
    if (request.url?.endsWith('/2/files/upload')) {
      const hash = createHash('sha256');
      let bytes = 0;
      for await (const chunk of request) {
        hash.update(chunk);
        bytes += chunk.length;
      }
      state.uploads.push({ path: arg(request), length: request.headers['content-length'], bytes, sha256: hash.digest('hex') });
      if (state.slowDownOnce) {
        state.slowDownOnce = false;
        response.writeHead(429).end('slow down');
        return;
      }
      response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ path_display: arg(request) }));
      return;
    }
    if (request.url?.endsWith('/2/files/download')) {
      request.resume();
      const path = arg(request);
      state.downloads.push(path);
      response.writeHead(200, { 'content-type': 'application/octet-stream', 'content-length': String(SIZE) });
      if (path === '/hang.bin') return;
      for (let at = 0; at < SIZE; at += PIECE) {
        if (path === '/cut.bin' && at >= CUT_AT) {
          response.destroy();
          return;
        }
        if (!response.write(pieceOf(at))) await new Promise((drained) => response.once('drain', drained));
      }
      response.end();
      return;
    }
    response.writeHead(404).end();
  };
  const server: Server = createServer((request, response) => void handle(request, response));
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object');
  state.url = `http://${options.host ?? '127.0.0.1'}:${address.port}`;
  state.stop = () => new Promise<void>((closed) => (server.closeAllConnections(), server.close(() => closed())));
  return state;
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

const COPY = (name: string, to: string) => `dbx = connect \`@lf/dropbox\` using my_dropbox

function copy_${to}(run: <manual-[:Invocations]->>) {
  source = only(dbx-[f:Files WHERE f.Name == "${name}"]->)
  if (source == null) { fail("no file ${name}") }
  write dbx-[:Files]-> { Name: "${to}.bin", File: source.File }
}

listen to manual-[:Invocations]-> fire copy_${to}
`;

test('Dropbox as a component: a 20 MiB file copied is the same bytes after a 429, and one Dropbox cuts short stores nothing', { timeout: 10 * 60_000 }, async () => {
  const fake = await fakeChannels();
  const dropbox = await standIn();
  try {
    // The component is built from the module's sources, as `pnpm build:component` does.
    execFileSync(process.execPath, [join(__dirname, '../../../../packages/module-kit/component/build.mjs')], { cwd: join(__dirname, '../../../../modules/dropbox'), stdio: 'inherit' });
    const dir = await connected({ base: dropbox.url, oauth: fake.url });
    writeFileSync(join(dir, 'movements', 'copy_big.mvt'), COPY('big.bin', 'big_copy'));
    writeFileSync(join(dir, 'movements', 'copy_cut.mvt'), COPY('cut.bin', 'cut_copy'));
    const checked = await run(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    dropbox.slowDownOnce = true;
    const copied = await run(dir, 'run', 'copy_big_copy');
    assert.equal(copied.code, 0, copied.out);
    assert.deepEqual(
      dropbox.uploads,
      [
        { path: '/big_copy.bin', length: String(SIZE), bytes: SIZE, sha256: EXPECTED_SHA },
        { path: '/big_copy.bin', length: String(SIZE), bytes: SIZE, sha256: EXPECTED_SHA },
      ],
      'the 429 sent all of the file again, with its length, and Dropbox holds the same bytes',
    );
    assert.deepEqual(dropbox.downloads, ['/big.bin'], 'the file was downloaded once; the retry opened the stored copy again');

    const before = storedFiles(dir).length;
    const cut = await run(dir, 'run', 'copy_cut_copy');
    assert.notEqual(cut.code, 0, cut.out);
    assert.match(cut.out, /the file "cut\.bin" was declared to be 20971520 bytes, but 5242880 arrived/, cut.out);
    assert.equal(dropbox.uploads.length, 2, 'nothing of the cut file was sent on');
    assert.equal(storedFiles(dir).length, before, 'the cut download stored nothing the program can see');
  } finally {
    await dropbox.stop();
    await fake.stop();
  }
});

test('Dropbox as a component: a file copied is stored by the host and read by the module when Dropbox is reached by a name that is not the host\'s own address', { timeout: 10 * 60_000 }, async () => {
  const fake = await fakeChannels();
  // Listening on 127.0.0.1 and named `localhost`: the host's own links say 127.0.0.1, which the module may not reach here.
  const dropbox = await standIn({ host: 'localhost' });
  try {
    execFileSync(process.execPath, [join(__dirname, '../../../../packages/module-kit/component/build.mjs')], { cwd: join(__dirname, '../../../../modules/dropbox'), stdio: 'inherit' });
    const dir = await connected({ base: dropbox.url, oauth: fake.url });
    writeFileSync(join(dir, 'movements', 'copy_big.mvt'), COPY('big.bin', 'big_copy'));
    const checked = await run(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    const copied = await run(dir, 'run', 'copy_big_copy');
    assert.equal(copied.code, 0, copied.out);
    assert.deepEqual(dropbox.uploads, [{ path: '/big_copy.bin', length: String(SIZE), bytes: SIZE, sha256: EXPECTED_SHA }], 'Dropbox holds the same bytes, sent once');
    assert.deepEqual(dropbox.downloads, ['/big.bin'], 'the file was downloaded once, by the module into the host\'s store');
  } finally {
    await dropbox.stop();
    await fake.stop();
  }
});

test('Dropbox as a component: a copy whose file is still being fetched when the segment stops is not sent', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  const dropbox = await standIn();
  try {
    execFileSync(process.execPath, [join(__dirname, '../../../../packages/module-kit/component/build.mjs')], { cwd: join(__dirname, '../../../../modules/dropbox'), stdio: 'inherit' });
    const dir = await connected({ base: dropbox.url, oauth: fake.url });
    writeFileSync(join(dir, 'movements', 'copy_hang.mvt'), COPY('hang.bin', 'hang_copy'));
    const checked = await run(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    const running = lf(dir, ['run', 'copy_hang_copy'], { env: { MOVEMENT_MAX_SEGMENT_SECONDS: '2' } });
    let ended: { code: number; out: string };
    try {
      ended = await within('the copy of a file that never arrives', running.done);
    } catch (e) {
      running.stop();
      throw e;
    }
    assert.notEqual(ended.code, 0, ended.out);
    assert.match(ended.out, /MOVENG_LIMIT_WALL_CLOCK/, ended.out);
    assert.deepEqual(dropbox.uploads, [], 'the write was not sent');
  } finally {
    await dropbox.stop();
    await fake.stop();
  }
});

const NAMES = `dbx = connect \`@lf/dropbox\` using my_dropbox

function all_names(run: <manual-[:Invocations]->>) {
  return dbx-[f:Files]->.Name
}

listen to manual-[:Invocations]-> fire all_names
`;

// The kit's one page of at most 1,000 items (`DRAINED_PAGE_LIMIT`) is for a module that only streams `iterateRelated`.
// A module that answers `getRelated`, as Dropbox does, is not read through it: a folder of 1,001 files comes back whole.
test('Dropbox as a component: a read of 1,001 files returns all 1,001', { timeout: 10 * 60_000 }, async () => {
  const fake = await fakeChannels();
  const dropbox = await standIn({ small: 998 });
  try {
    execFileSync(process.execPath, [join(__dirname, '../../../../packages/module-kit/component/build.mjs')], { cwd: join(__dirname, '../../../../modules/dropbox'), stdio: 'inherit' });
    const dir = await connected({ base: dropbox.url, oauth: fake.url });
    writeFileSync(join(dir, 'movements', 'all_names.mvt'), NAMES);
    const checked = await run(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    // 3 files and 998 small ones: 1,001.
    const read = await run(dir, 'run', 'all_names');
    assert.equal(read.code, 0, read.out);
    const names = (await shown(dir, 'all_names')).record.run?.returned?.value;
    assert.ok(Array.isArray(names) && names.length === 1001, `1,001 names came back, not ${Array.isArray(names) ? names.length : JSON.stringify(names)}`);
  } finally {
    await dropbox.stop();
    await fake.stop();
  }
});

test('the module under test is built as a component that declares files', () => {
  const manifest: unknown = JSON.parse(readFileSync(join(__dirname, '../../../../modules/dropbox/package.json'), 'utf8'));
  const lfBlock = isObject(manifest) ? Reflect.get(manifest, 'lf') : undefined;
  assert.equal(isObject(lfBlock) ? Reflect.get(lfBlock, 'component') : undefined, 'dist/dropbox.wasm');
  assert.deepEqual(isObject(lfBlock) ? Reflect.get(lfBlock, 'capabilities') : undefined, ['files']);
  assert.ok(existsSync(join(__dirname, '../../../../modules/dropbox/component.ts')));
});
