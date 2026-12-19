// A `fire` whose arguments hold files stores them when it fires: a file that still lives at a vendor is
// fetched through its module and stored in the firing run, and the fired run is handed the stored file, so
// it reads the bytes after the vendor has stopped serving them. Through `listen-fire run`, then `drain`, against
// the kit files fixture (a component whose `resolveFileRef` serves a `once-` file to its first ask only and
// never serves `gone`) and the real file store.

import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { appendFileSync, copyFileSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { DatabaseSync } from 'node:sqlite';

import { lf as lfSync, lfCommand } from './example';
import { lf, ok } from './interactive';

const FIXTURE = resolve(__dirname, 'kit_files_module');
const MANIFEST = { name: '@lf/kitfiles', version: '0.0.0', lf: { component: 'kitfiles.wasm', reaches: [], capabilities: ['files'] } };
const VENDOR_BYTES = 300_000;

const roots: string[] = [];
after(() => {
  for (const root of roots) rmSync(root, { recursive: true, force: true });
});

let wasm: string | undefined;
function built(): string {
  wasm ??= execFileSync(process.execPath, [join(FIXTURE, 'build.mjs')], { encoding: 'utf8' }).trim();
  return wasm;
}

/** The module's checksum of some bytes. */
function checksum(bytes: Uint8Array): number {
  let sum = 0;
  for (const byte of bytes) sum = (Math.imul(sum, 31) + byte) >>> 0;
  return sum;
}

/** Byte i of what its owner streams, and of the plugin's file, is the letter 'A' + i % 26. */
function lettered(total: number): Buffer {
  return Buffer.from(Uint8Array.from({ length: total }, (_, i) => 65 + (i % 26)));
}

interface Project {
  dir: string;
  env: Record<string, string>;
}

/** What a project's module is told: the vendor it is connected to (which makes that host one it may reach), and the credential answer (a `link-` file is served under it). */
interface Setup {
  vendor?: string;
  /** lf.yaml's `callTimeout`, in seconds: also the time one vendor read may take. */
  callTimeout?: number;
}

async function setUp(setup: Setup = {}): Promise<Project> {
  const root = mkdtempSync(join(tmpdir(), 'lf-kit-files-'));
  roots.push(root);
  const modules = join(root, 'modules');
  mkdirSync(join(modules, 'kitfiles'), { recursive: true });
  copyFileSync(built(), join(modules, 'kitfiles', 'kitfiles.wasm'));
  writeFileSync(join(modules, 'kitfiles', 'package.json'), JSON.stringify(MANIFEST));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
  if (setup.callTimeout !== undefined) appendFileSync(join(dir, 'lf.yaml'), `\ncallTimeout: ${setup.callTimeout}\n`);
  mkdirSync(join(dir, 'externals', 'kitfiles'), { recursive: true });
  writeFileSync(join(dir, 'externals', 'kitfiles', 'lf-external.yaml'), 'name: kitfiles\ncomponent: "@lf/kitfiles"\n');
  mkdirSync(join(dir, 'externals', 'esc'), { recursive: true });
  writeFileSync(
    join(dir, 'externals/esc/esc.js'),
    `module.exports = {
  kind: 'plugin', name: '@acme/esc', credentials: [],
  plugins: [{ priced: false,
    signature: { name: 'make', description: 'makes a file of ${VENDOR_BYTES} letters with the given name',
      params: [{ name: 'name', type: { kind: 'string' }, required: true }],
      dataDependency: 'none', additions: {}, effects: {},
      output: { kind: 'value', type: { kind: 'file' } } } }],
  create: () => ({
    invokePlugin: async ({ config }) => ({
      files: { value: { name: config.name, contentType: 'text/plain', base64: Buffer.from(Uint8Array.from({ length: ${VENDOR_BYTES} }, (_, i) => 65 + (i % 26))).toString('base64') } },
    }),
  }),
};
`,
  );
  writeFileSync(join(dir, 'externals/esc/lf-external.yaml'), 'name: esc\nkind: plugin\nmodule: ./esc.js\n');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), '', { mode: 0o600 });
  const env = { LF_MODULES_DIR: modules };
  if (setup.vendor !== undefined) await ok(lf(dir, ['connect', 'kitfiles', '--yes', '--base-url', setup.vendor], { env }));
  await ok(lf(dir, ['credential', 'add', '--module', 'kitfiles', 'k1'], { answers: [setup.vendor ?? 'secret-token'], env }));
  return { dir, env };
}

/** What the module logged, one entry per line (`kitfiles <what>`). */
function logged(out: string, prefix: string): string[] {
  const marker = `kitfiles ${prefix}`;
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

function stored(dir: string): string[] {
  try {
    return readdirSync(join(dir, '.lf/files/movement-files'), { withFileTypes: true, recursive: true })
      .filter((entry) => entry.isFile())
      .map((entry) => join(entry.parentPath, entry.name));
  } catch {
    return [];
  }
}


function inProject(project: Project, ...args: string[]): { code: number; out: string } {
  const run = spawnSync(...lfCommand(args), { cwd: project.dir, env: { ...process.env, ...project.env, NODE_NO_WARNINGS: '1' }, encoding: 'utf8' });
  return { code: run.status ?? -1, out: `${run.stdout}${run.stderr}` };
}

function dbRows(dir: string, sql: string): Array<Record<string, unknown>> {
  const db = new DatabaseSync(join(dir, '.lf/state.db'), { readOnly: true });
  try {
    return db.prepare(sql).all();
  } finally {
    db.close();
  }
}

const SHOWN = `=${VENDOR_BYTES}:${checksum(lettered(VENDOR_BYTES))}`;

/** `consume` shows the text of the file it was fired with, through the module. */
function writeProgram(project: Project, fn: string, body: string): void {
  const text = `import { \`@lf/kitfiles\` as kitfiles } from adapters
import { \`@acme/esc\` as esc } from plugins
import { k1 } from credentials

far = connect kitfiles using k1

function consume(f: <file>) {
  write far-[:Notes]-> { Text: "show:\${File.read(f)}" }
  return 1
}

function both(a: <file>, b: <file>) {
  write far-[:Notes]-> { Text: "show:\${File.read(a)}" }
  return 1
}

function ${fn}(run: <manual-[:Invocations]->>) {
${body}
  return 1
}

listen to manual-[:Invocations]-> fire ${fn}
`;
  writeFileSync(join(project.dir, 'movements', `${fn}.mvt`), text);
}

function fires(project: Project, fn: string, body: string, ...flags: string[]): { code: number; out: string; run: string } {
  writeProgram(project, fn, body);
  const ran = inProject(project, 'run', fn, ...flags);
  return { ...ran, run: /^run (\S+) /m.exec(ran.out)?.[1] ?? '' };
}

/** `inProject`, without blocking this process: a fake vendor in it must answer the host while the command runs. */
function inProjectAsync(project: Project, ...args: string[]): Promise<{ code: number; out: string }> {
  const [command, argv] = lfCommand(args);
  return new Promise((done) => {
    const child = spawn(command, argv, { cwd: project.dir, env: { ...process.env, ...project.env, NODE_NO_WARNINGS: '1' } });
    let out = '';
    child.stdout.on('data', (chunk: Buffer) => (out += chunk.toString()));
    child.stderr.on('data', (chunk: Buffer) => (out += chunk.toString()));
    child.on('close', (code) => done({ code: code ?? -1, out }));
  });
}

async function firesAsync(project: Project, fn: string, body: string, ...flags: string[]): Promise<{ code: number; out: string; run: string }> {
  writeProgram(project, fn, body);
  const ran = await inProjectAsync(project, 'run', fn, ...flags);
  return { ...ran, run: /^run (\S+) /m.exec(ran.out)?.[1] ?? '' };
}

const ONE = (handle: string) => `  far-[n:Notes WHERE n.Text == "${handle}"]-> {\n    fire consume(n.Attachment)\n  }`;

test('the fired run reads the file after the vendor has stopped serving it, and the stored row names the firing run', async () => {
  const project = await setUp();
  const fired = fires(project, 'owned', ONE('once-1'));
  assert.equal(fired.code, 0, fired.out);
  const drained = inProject(project, 'drain', '--until-idle');
  assert.equal(drained.code, 0, drained.out);
  assert.deepEqual(logged(fired.out + drained.out, 'resolveFileRef'), ['=once-1'], 'the vendor was asked once, at the fire');
  assert.deepEqual(logged(fired.out + drained.out, 'show'), [SHOWN], fired.out + drained.out);
  const rows = dbRows(project.dir, "select run, from_handle from stored_file where kind = 'stored'");
  assert.deepEqual(rows.map((row) => [row.run, row.from_handle]), [[fired.run, 'once-1']]);
  assert.equal(dbRows(project.dir, 'select count(*) as n from run')[0]?.n, 2);
});

test('a vendor that answers 404 fails the fire with the file named, and no run is fired', async () => {
  const project = await setUp();
  const fired = fires(project, 'missing', ONE('gone'));
  assert.notEqual(fired.code, 0, fired.out);
  assert.match(fired.out, /fire cannot pass the file "gone\.txt": .*404 Not Found for gone/);
  assert.equal(dbRows(project.dir, 'select count(*) as n from run')[0]?.n, 1);
  assert.deepEqual(stored(project.dir), []);
});

test('two files in one fire, the second refused: nothing is fired and the first is left stored', async () => {
  const project = await setUp();
  const fired = fires(project, 'pair', '  far-[a:Notes WHERE a.Text == "once-1"]-> {\n    far-[b:Notes WHERE b.Text == "gone"]-> {\n      fire both(a.Attachment, b.Attachment)\n    }\n  }');
  assert.notEqual(fired.code, 0, fired.out);
  assert.match(fired.out, /fire cannot pass the file "gone\.txt"/);
  assert.equal(dbRows(project.dir, 'select count(*) as n from run')[0]?.n, 1);
  assert.deepEqual(dbRows(project.dir, "select run, from_handle from stored_file").map((row) => [row.run, row.from_handle]), [[fired.run, 'once-1']]);
});

test('a dry run asks the module nothing and stores nothing', async () => {
  const project = await setUp();
  const fired = fires(project, 'owned', ONE('once-2'), '--dry-run');
  assert.equal(fired.code, 0, fired.out);
  assert.deepEqual(logged(fired.out, 'resolveFileRef'), [], fired.out);
  assert.deepEqual(stored(project.dir), []);
  assert.equal(dbRows(project.dir, 'select count(*) as n from stored_file')[0]?.n, 0);
});

test('a file the host already holds is passed without asking anyone', async () => {
  const project = await setUp();
  const fired = fires(project, 'held', '  f = esc.make("report.txt")\n  fire consume(f)');
  assert.equal(fired.code, 0, fired.out);
  const drained = inProject(project, 'drain', '--until-idle');
  assert.equal(drained.code, 0, drained.out);
  assert.deepEqual(logged(fired.out + drained.out, 'resolveFileRef'), [], fired.out);
  assert.deepEqual(logged(fired.out + drained.out, 'show'), [SHOWN], fired.out + drained.out);
  assert.deepEqual(dbRows(project.dir, "select run from stored_file").map((row) => row.run), [fired.run]);
});

test('a file the program made records the run it was made in', async () => {
  const project = await setUp();
  const fired = fires(project, 'made', '  f = esc.make("report.txt")\n  g = File.from("hello", "text")\n  await sleep(1s)');
  assert.equal(fired.code, 0, fired.out);
  assert.deepEqual(dbRows(project.dir, "select run from stored_file").map((row) => row.run), [fired.run, fired.run]);
});

const HARD_LIMIT = 400 * 1024 * 1024;

/** A vendor on loopback serving `link-` files: `link-a` (the lettered file), `link-big` (declares 5 GB, sends none), and `link-endless` (no length, pieces until the host drops it or the test's hard limit). */
interface Vendor {
  base: string;
  asked: string[];
  /** Bytes `link-endless` managed to send. */
  sent: () => number;
  /** The links whose connection the host closed while the vendor was still holding it (`link-stall`, `link-drip`). */
  droppedByHost: string[];
  stop(): Promise<void>;
}

async function vendor(): Promise<Vendor> {
  const asked: string[] = [];
  const droppedByHost: string[] = [];
  let endlessSent = 0;
  let stopping = false;
  const sockets = new Set<import('node:net').Socket>();
  const server: Server = createServer((request, response) => {
    const path = (request.url ?? '').slice(1);
    asked.push(path);
    if (path === 'link-a') {
      response.writeHead(200, { 'content-type': 'text/plain' }).end(lettered(VENDOR_BYTES));
    } else if (path === 'link-big') {
      response.writeHead(200, { 'content-length': '5000000000' }).flushHeaders();
    } else if (path === 'link-stall' || path === 'link-drip') {
      // Headers, then silence (or one byte every 100 ms) until the host hangs up or the test's own stop closes the socket.
      response.writeHead(200, { 'content-type': 'text/plain', 'content-length': '104857600' }).flushHeaders();
      const drip = path === 'link-drip' ? setInterval(() => response.write('x'), 100) : undefined;
      request.socket.on('close', () => {
        clearInterval(drip);
        if (!stopping) droppedByHost.push(path);
      });
    } else if (path === 'link-drop') {
      // Declares 100 bytes, sends 10, and hangs up.
      response.writeHead(200, { 'content-type': 'text/plain', 'content-length': '100' }).flushHeaders();
      response.write('0123456789', () => request.socket.destroy());
    } else if (path === 'link-garbled') {
      // Bytes that are no HTTP head, then a hang up.
      request.socket.end('x'.repeat(1000));
    } else if (path === 'link-endless') {
      response.writeHead(200, { 'content-type': 'text/plain' }).flushHeaders();
      const piece = Buffer.alloc(65536, 65);
      const pump = (): void => {
        while (endlessSent < HARD_LIMIT && !response.destroyed) {
          endlessSent += piece.length;
          if (!response.write(piece)) return void response.once('drain', pump);
        }
        response.destroy();
      };
      pump();
    } else {
      response.writeHead(404).end();
    }
  });
  server.on('connection', (socket) => {
    sockets.add(socket);
    socket.on('close', () => sockets.delete(socket));
  });
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
  return {
    base: `http://127.0.0.1:${(server.address() as AddressInfo).port}`,
    asked,
    sent: () => endlessSent,
    droppedByHost,
    stop: () =>
      new Promise((done) => {
        stopping = true;
        for (const socket of sockets) socket.destroy();
        server.close(() => done());
      }),
  };
}

const LINK = (handle: string) => `  far-[n:Notes WHERE n.Text == "${handle}"]-> {\n    fire consume(n.Attachment)\n  }`;

test('a file the module answers as a link is fetched at the fire and stored, and the fired runs read it after the vendor has stopped', async () => {
  const fake = await vendor();
  try {
    const project = await setUp({ vendor: fake.base });
    const fired = await firesAsync(project, 'linked', LINK('link-a'));
    assert.equal(fired.code, 0, fired.out);
    await fake.stop();
    const drained = inProject(project, 'drain', '--until-idle');
    assert.equal(drained.code, 0, drained.out);
    assert.deepEqual(logged(fired.out + drained.out, 'show'), [SHOWN, SHOWN], 'the two notes hold the one file');
    assert.deepEqual(dbRows(project.dir, "select run, from_handle from stored_file where kind = 'stored'").map((row) => [row.run, row.from_handle]), [[fired.run, 'link-a']]);
  } finally {
    await fake.stop();
  }
});

test('the same vendor file fired twice in one run is fetched from the vendor once and stored once', async () => {
  const fake = await vendor();
  try {
    const project = await setUp({ vendor: fake.base });
    const fired = await firesAsync(project, 'twice', LINK('link-a'));
    assert.equal(fired.code, 0, fired.out);
    const drained = inProject(project, 'drain', '--until-idle');
    assert.equal(drained.code, 0, drained.out);
    assert.deepEqual(fake.asked, ['link-a'], 'the vendor was asked for the link once, for two fires');
    assert.equal(dbRows(project.dir, "select count(*) as n from stored_file where kind = 'stored'")[0]?.n, 1);
    assert.equal(dbRows(project.dir, 'select count(*) as n from run')[0]?.n, 3, 'the firing run and the two it fired');
    assert.deepEqual(logged(fired.out + drained.out, 'show'), [SHOWN, SHOWN]);
  } finally {
    await fake.stop();
  }
});

test('a link that declares more than a file may hold is refused by name before its body is read, and nothing is fired', async () => {
  const fake = await vendor();
  try {
    const project = await setUp({ vendor: fake.base });
    const fired = await firesAsync(project, 'big', LINK('link-big'));
    assert.notEqual(fired.code, 0, fired.out);
    assert.match(fired.out, /fire cannot pass the file "link-big\.txt": the file "link-big\.txt" is over the limit of 104857600 bytes/);
    assert.equal(dbRows(project.dir, 'select count(*) as n from run')[0]?.n, 1);
    assert.deepEqual(stored(project.dir), []);
  } finally {
    await fake.stop();
  }
});

test('a link whose body never ends is cut at the file limit: the fire fails by name, the host stops reading, nothing is stored', async () => {
  const fake = await vendor();
  try {
    const project = await setUp({ vendor: fake.base });
    const fired = await firesAsync(project, 'endless', LINK('link-endless'));
    assert.notEqual(fired.code, 0, fired.out);
    assert.match(fired.out, /fire cannot pass the file "link-endless\.txt": the file "link-endless\.txt" is over the limit of 104857600 bytes/);
    assert.ok(fake.sent() < HARD_LIMIT, `the vendor sent ${fake.sent()} bytes: the host read to the vendor's own stop`);
    assert.deepEqual(stored(project.dir), []);
  } finally {
    await fake.stop();
  }
});

const PLAIN_READ = (handle: string) => `  far-[n:Notes WHERE n.Text == "${handle}"]-> {\n    write far-[:Notes]-> { Text: "show:\${File.read(n.Attachment)}" }\n  }`;

test('an ordinary read of a link whose body never ends fails the run naming the file, and stops at the file limit', async () => {
  const fake = await vendor();
  try {
    const project = await setUp({ vendor: fake.base });
    const ran = await firesAsync(project, 'plain', PLAIN_READ('link-endless'));
    assert.notEqual(ran.code, 0, ran.out);
    assert.match(ran.out, /the file "link-endless\.txt" is over the limit of 104857600 bytes/);
    assert.deepEqual(logged(ran.out, 'show'), [], 'the program was handed no text for the file');
    assert.ok(fake.sent() < HARD_LIMIT, `the vendor sent ${fake.sent()} bytes`);
  } finally {
    await fake.stop();
  }
});

test('an ordinary read of a link the vendor stalls on fails the run naming the file, and drops the connection', async () => {
  const fake = await vendor();
  try {
    const project = await setUp({ vendor: fake.base, callTimeout: 2 });
    const ran = await firesAsync(project, 'stalled', PLAIN_READ('link-stall'));
    assert.notEqual(ran.code, 0, ran.out);
    assert.match(ran.out, /the vendor did not finish answering with the file "link-stall\.txt" within 2s/);
    assert.deepEqual(logged(ran.out, 'show'), []);
    assert.deepEqual(fake.droppedByHost, ['link-stall']);
  } finally {
    await fake.stop();
  }
});

test('a fire of a link the vendor stalls on, or drips, fails by name and fires nothing', async () => {
  for (const handle of ['link-stall', 'link-drip']) {
    const fake = await vendor();
    try {
      const project = await setUp({ vendor: fake.base, callTimeout: 2 });
      const fired = await firesAsync(project, 'slow', LINK(handle));
      assert.notEqual(fired.code, 0, fired.out);
      assert.match(fired.out, new RegExp(`fire cannot pass the file "${handle}\\.txt": the vendor did not finish answering with the file "${handle}\\.txt" within 2s`));
      assert.equal(dbRows(project.dir, 'select count(*) as n from run')[0]?.n, 1, 'nothing was fired');
      assert.deepEqual(stored(project.dir), []);
      assert.deepEqual(fake.droppedByHost, [handle]);
    } finally {
      await fake.stop();
    }
  }
});

// A read of a file whose vendor copy cannot be taken whole fails the run naming the file; it no longer reads as an empty text.
for (const [handle, said] of [
  ['link-missing', /the vendor answered 404 for the file "link-missing\.txt"/],
  ['link-drop', /the vendor closed the connection before the whole file "link-drop\.txt" arrived \(10 of 100 bytes\)/],
  ['link-garbled', /the vendor's answer with the file "link-garbled\.txt" was not HTTP/],
] as const) {
  test(`an ordinary read of ${handle} fails the run naming the file, and the failure carries no link`, async () => {
    const fake = await vendor();
    try {
      const project = await setUp({ vendor: fake.base });
      const ran = await firesAsync(project, 'broken', PLAIN_READ(handle));
      assert.notEqual(ran.code, 0, ran.out);
      assert.match(ran.out, said);
      assert.deepEqual(logged(ran.out, 'show'), []);
      assert.ok(!ran.out.includes(fake.base), `the link is in the failure:\n${ran.out}`);
      const shown = inProject(project, 'runs', 'show', ran.run, '--json').out;
      assert.ok(!shown.includes(fake.base), 'the link is in the run record');
    } finally {
      await fake.stop();
    }
  });
}

// A program that goes on past a file it cannot read reads inside a member function and sets `onError`; the run's
// own limits are not forgiven. `once-1` and `once-2` are served, `gone` never is.
const THREE_FILES = (settings: string) => `  texts = map(far-[n:Notes WHERE List.includes(["once-1", "gone", "once-2"], n.Text)]->, (n) => {
    return File.read(n.Attachment)
  }${settings})
  write far-[:Notes]-> { Text: "show:kept \${count(texts)}" }`;

test('a map that reads three files with onError "warn" goes on past the one it cannot read, and the trace names it', async () => {
  const project = await setUp();
  const ran = await firesAsync(project, 'skip', THREE_FILES(', { onError: "warn" }'));
  assert.equal(ran.code, 0, ran.out);
  assert.deepEqual(logged(ran.out, 'resolveFileRef').sort(), ['=gone', '=once-1', '=once-2'], ran.out);
  assert.ok(ran.out.includes('Note show:kept 2'), ran.out);
  const shown = inProject(project, 'runs', 'show', ran.run).out;
  assert.match(shown, /warn.*the file "gone\.txt" could not be read: /i, shown);
});

test('the same map with no onError fails the run, naming the file it cannot read', async () => {
  const project = await setUp();
  const ran = await firesAsync(project, 'noskip', THREE_FILES(''));
  assert.notEqual(ran.code, 0, ran.out);
  assert.match(ran.out, /the file "gone\.txt" could not be read: /, ran.out);
  assert.ok(!ran.out.includes('Note show:kept'), ran.out);
});

test("a fire's file fetches count toward the firing run's requests", async () => {
  const fake = await vendor();
  try {
    const project = await setUp({ vendor: fake.base });
    appendFileSync(join(project.dir, 'lf.yaml'), '\nmaxRunRequests: 1\n');
    // The host's read of link-a is the run's one request; the next fire's ask of the module is refused before anything is sent.
    const ran = await firesAsync(project, 'counted', `${LINK('link-a')}\n${LINK('link-big')}`);
    assert.notEqual(ran.code, 0, ran.out);
    assert.deepEqual(fake.asked, ['link-a'], ran.out);
    assert.ok(
      ran.out.includes(
        'Run request limit reached: this run made 1 requests to outside systems, the most one run may make (lf.yaml\'s maxRunRequests). The next was to "@lf/kitfiles".',
      ),
      ran.out,
    );
  } finally {
    await fake.stop();
  }
});

// A file with an owner whose bytes the host cannot get fails the run naming the file, whatever stopped it.
for (const [handle, said] of [
  ['gone', /the file "gone\.txt" could not be read: .*the vendor answered 404 Not Found for gone/],
  ['short-1', /the file "short-1\.txt" could not be read: /],
  ['huge-1', /the file "huge-1\.txt" could not be read: .*is over the limit of 104857600 bytes/],
] as const) {
  test(`an ordinary read of ${handle} fails the run naming the file, where it read as no text`, async () => {
    const project = await setUp();
    const ran = await firesAsync(project, 'broken', PLAIN_READ(handle));
    assert.notEqual(ran.code, 0, ran.out);
    assert.match(ran.out, said);
    assert.deepEqual(logged(ran.out, 'show'), []);
  });
}
