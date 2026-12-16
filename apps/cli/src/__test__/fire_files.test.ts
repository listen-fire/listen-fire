// A `fire` whose arguments hold files stores them when it fires: a file that still lives at a vendor is
// fetched through its module and stored in the firing run, and the fired run is handed the stored file, so
// it reads the bytes after the vendor has stopped serving them. Through `listen-fire run`, then `drain`, against
// the kit files fixture (a component whose `resolveFileRef` serves a `once-` file to its first ask only and
// never serves `gone`) and the real file store.

import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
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
function fires(project: Project, fn: string, body: string, ...flags: string[]): { code: number; out: string; run: string } {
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
  const ran = inProject(project, 'run', fn, ...flags);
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
