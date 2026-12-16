// A module written with the kit's `ctx.files` (kit_files_module/), run through `listen-fire run` against the real
// host and its file store: a file stored from an async iterable is in the store byte for byte, a file the module
// owns is asked of its owner once for three reads, a file a plugin made is read byte for byte, an early stop of a read
// releases it (nine in a row, with eight open at most), and `collect` is refused past its limit by name.

import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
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

/** Byte i of a file the module makes is i % 251. */
function patterned(total: number): Buffer {
  return Buffer.from(Uint8Array.from({ length: total }, (_, i) => i % 251));
}

/** Byte i of what its owner streams, and of the plugin's file, is the letter 'A' + i % 26. */
function lettered(total: number): Buffer {
  return Buffer.from(Uint8Array.from({ length: total }, (_, i) => 65 + (i % 26)));
}

interface Project {
  dir: string;
  env: Record<string, string>;
}

async function setUp(): Promise<Project> {
  const root = mkdtempSync(join(tmpdir(), 'lf-kit-files-'));
  roots.push(root);
  const modules = join(root, 'modules');
  mkdirSync(join(modules, 'kitfiles'), { recursive: true });
  copyFileSync(built(), join(modules, 'kitfiles', 'kitfiles.wasm'));
  writeFileSync(join(modules, 'kitfiles', 'package.json'), JSON.stringify(MANIFEST));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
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
  await ok(lf(dir, ['credential', 'add', '--module', 'kitfiles', 'k1'], { answers: ['secret-token'], env }));
  return { dir, env };
}

function program(fn: string, body: string): string {
  return `import { \`@lf/kitfiles\` as kitfiles } from adapters
import { \`@acme/esc\` as esc } from plugins
import { k1 } from credentials

far = connect kitfiles using k1

function ${fn}(run: <manual-[:Invocations]->>) {
${body}
  return 1
}

listen to manual-[:Invocations]-> fire ${fn}
`;
}

function runs(project: Project, fn: string, body: string): { code: number; out: string } {
  writeFileSync(join(project.dir, 'movements', `${fn}.mvt`), program(fn, body));
  const run = spawnSync(...lfCommand(['run', fn]), { cwd: project.dir, env: { ...process.env, ...project.env, NODE_NO_WARNINGS: '1' }, encoding: 'utf8' });
  return { code: run.status ?? -1, out: `${run.stdout}${run.stderr}` };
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

const walk = (body: string) => `  far-[n:Notes WHERE n.Text == "h-1"]-> {\n${body}\n  }`;

test('a file stored from an async iterable is in the store byte for byte, and its row names the run', async () => {
  const project = await setUp();
  const ran = runs(project, 'made', '  write far-[:Notes]-> { Text: "put:250000" }');
  assert.equal(ran.code, 0, ran.out);
  assert.deepEqual(logged(ran.out, 'put'), ['=ok'], ran.out);
  const files = stored(project.dir);
  assert.equal(files.length, 1, JSON.stringify(files));
  assert.ok(readFileSync(files[0]!).equals(patterned(250_000)), 'the stored bytes differ from the ones the module sent');
  const db = new DatabaseSync(join(project.dir, '.lf/state.db'), { readOnly: true });
  const rows = db.prepare("select size, kind from stored_file").all();
  db.close();
  assert.deepEqual(rows.map((row) => [row.size, row.kind]), [[250_000, 'stored']]);
});

const FILE = '  f = esc.make("report.txt")\n';

test('a file a plugin made is read through ctx.files, byte for byte', async () => {
  const project = await setUp();
  const ran = runs(project, 'handed', `${FILE}  write far-[:Notes]-> { Text: "read", Attachment: f }`);
  assert.equal(ran.code, 0, ran.out);
  assert.deepEqual(logged(ran.out, 'read'), [`=${VENDOR_BYTES}:${checksum(lettered(VENDOR_BYTES))}`], ran.out);
});

test('a file its owner streams is asked for once for three reads, and each read is the stream byte for byte', async () => {
  const project = await setUp();
  const ran = runs(project, 'owned', walk('    write far-[:Notes]-> { Text: "show:${coalesce(File.read(n.Attachment), "unread")}" }'));
  assert.equal(ran.code, 0, ran.out);
  assert.deepEqual(logged(ran.out, 'resolveFileRef'), ['=h-1'], ran.out);
  assert.deepEqual(logged(ran.out, 'show'), Array(3).fill(`=${VENDOR_BYTES}:${checksum(lettered(VENDOR_BYTES))}`), ran.out);
  const copies = stored(project.dir);
  assert.equal(copies.length, 1, JSON.stringify(copies));
  assert.ok(readFileSync(copies[0]!).equals(lettered(VENDOR_BYTES)), 'the stored copy of the owner\'s stream differs from what it streamed');
});

test('stopping a read early releases it: nine in a row, though a call holds eight open at most', async () => {
  const project = await setUp();
  const ran = runs(project, 'early', `${FILE}  write far-[:Notes]-> { Text: "early:9", Attachment: f }`);
  assert.equal(ran.code, 0, ran.out);
  assert.deepEqual(logged(ran.out, 'early'), ['=9 stopped'], ran.out);
});

test('collect is refused past its limit by name, and passes at it', async () => {
  const project = await setUp();
  const over = runs(project, 'under', `${FILE}  write far-[:Notes]-> { Text: "collect:${VENDOR_BYTES - 1}", Attachment: f }`);
  assert.equal(over.code, 0, over.out);
  assert.deepEqual(logged(over.out, 'collect'), [`=err:FileTooLargeError: the file is larger than the limit of ${VENDOR_BYTES - 1} bytes`], over.out);
  const at = runs(project, 'atlimit', `${FILE}  write far-[:Notes]-> { Text: "collect:${VENDOR_BYTES}", Attachment: f }`);
  assert.equal(at.code, 0, at.out);
  assert.deepEqual(logged(at.out, 'collect'), [`=${VENDOR_BYTES}`], at.out);
});
