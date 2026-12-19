// `listen-fire files collect` after a real `listen-fire run` stored a file through a module: the file is
// condemned on one collection and deleted on a later one (the test writes the time of the mark, so nothing
// sleeps), and it stays while a second run's saved values still mention it. Run against module-kit's
// filekeeper fixture, as module_files.test.ts is.

import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { DatabaseSync } from 'node:sqlite';

import { lf as lfSync, lfCommand } from './example';
import { lf, ok } from './interactive';
import { withRoleModules } from './role_module';

const FIXTURES = resolve(__dirname, '../../../../packages/module-kit/__test__/fixtures');
const FILEKEEPER = { name: '@lf/filekeeper', version: '0.0.0', lf: { component: 'filekeeper.wasm', reaches: [], capabilities: ['files'] } };
const HOUR = 60 * 60 * 1000;

const roots: string[] = [];
after(() => {
  for (const root of roots) rmSync(root, { recursive: true, force: true });
});

let wasm: string | undefined;
function built(): string {
  wasm ??= execFileSync(process.execPath, [join(FIXTURES, 'filekeeper', 'build.mjs')], { encoding: 'utf8' }).trim();
  return wasm;
}

interface Project {
  dir: string;
  env: Record<string, string>;
}

async function setUp(): Promise<Project> {
  const root = mkdtempSync(join(tmpdir(), 'lf-files-collect-'));
  roots.push(root);
  const modules = join(root, 'modules');
  mkdirSync(join(modules, 'filekeeper'), { recursive: true });
  copyFileSync(built(), join(modules, 'filekeeper', 'filekeeper.wasm'));
  writeFileSync(join(modules, 'filekeeper', 'package.json'), JSON.stringify(FILEKEEPER));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
  mkdirSync(join(dir, 'externals', 'filekeeper'), { recursive: true });
  writeFileSync(join(dir, 'externals', 'filekeeper', 'lf-external.yaml'), 'name: filekeeper\ncomponent: "@lf/filekeeper"\n');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), '', { mode: 0o600 });
  const env = { LF_MODULES_DIR: modules };
  await ok(lf(dir, ['credential', 'add', '--module', 'filekeeper', 'k1'], { answers: ['secret-token'], env }));
  return { dir, env };
}

function program(fn: string, body: string): string {
  return `import { \`@lf/filekeeper\` as filekeeper } from adapters
import { k1 } from credentials

far = connect filekeeper using k1

function ${fn}(run: <manual-[:Invocations]->>) {
${body}
  return 1
}

listen to manual-[:Invocations]-> fire ${fn}
`;
}

function inProject({ dir, env }: Project, ...args: string[]): { code: number; out: string } {
  const run = spawnSync(...lfCommand(args), { cwd: dir, env: { ...process.env, ...env, NODE_NO_WARNINGS: '1' }, encoding: 'utf8' });
  return { code: run.status ?? -1, out: `${run.stdout}${run.stderr}` };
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

function inTheDatabase<T>(project: Project, work: (db: DatabaseSync) => T): T {
  const db = new DatabaseSync(join(project.dir, '.lf/state.db'));
  try {
    return work(db);
  } finally {
    db.close();
  }
}

/** A real run that stores one file through the module; its row is then aged by writing its time. */
function storedByARun(project: Project): { id: string } {
  writeFileSync(join(project.dir, 'movements', 'made.mvt'), program('made', '  write far-[:Notes]-> { Text: "put:hello there" }'));
  const ran = inProject(project, 'run', 'made');
  assert.equal(ran.code, 0, ran.out);
  assert.equal(stored(project.dir).length, 1, ran.out);
  const [row] = inTheDatabase(project, (db) => db.prepare("select file_id from stored_file where kind = 'stored'").all());
  assert.ok(row, 'the run recorded the file');
  inTheDatabase(project, (db) => db.prepare('update stored_file set stored_at = ?').run(Date.now() - 30 * HOUR));
  return { id: String(row.file_id) };
}

test('a file a run stored is condemned on one collection and deleted on a later one an hour after', async () => {
  const project = await setUp();
  const { id } = storedByARun(project);

  const dry = inProject(project, 'files', 'collect', '--dry-run');
  assert.equal(dry.code, 0, dry.out);
  assert.ok(dry.out.includes(`would be condemned ${id}`), dry.out);
  assert.equal(inTheDatabase(project, (db) => db.prepare('select condemned_at from stored_file').all())[0]?.condemned_at, null, 'a dry run writes no mark');

  const first = inProject(project, 'files', 'collect');
  assert.equal(first.code, 0, first.out);
  assert.ok(/1 condemned/.test(first.out) && /deleted 0 stored file/.test(first.out), first.out);
  assert.equal(stored(project.dir).length, 1, 'condemned, not deleted');

  const tooSoon = inProject(project, 'files', 'collect');
  assert.ok(/deleted 0 stored file/.test(tooSoon.out), tooSoon.out);
  assert.equal(stored(project.dir).length, 1, tooSoon.out);

  inTheDatabase(project, (db) => db.prepare('update stored_file set condemned_at = ?').run(Date.now() - 2 * HOUR));
  const listed = inProject(project, 'files', 'collect', '--dry-run');
  assert.ok(listed.out.includes(`would delete ${id}`), listed.out);
  const second = inProject(project, 'files', 'collect');
  assert.equal(second.code, 0, second.out);
  assert.ok(/deleted 1 stored file/.test(second.out), second.out);
  assert.deepEqual(stored(project.dir), []);
  assert.equal(inTheDatabase(project, (db) => db.prepare('select count(*) as n from stored_file').all())[0]?.n, 0);
});

test('the same file is kept while a second run\'s saved values mention it, and its mark is cleared', async () => {
  const project = await setUp();
  const { id } = storedByARun(project);
  assert.equal(inProject(project, 'files', 'collect').code, 0);
  inTheDatabase(project, (db) => db.prepare('update stored_file set condemned_at = ?').run(Date.now() - 2 * HOUR));
  writeFileSync(join(project.dir, 'movements', 'second.mvt'), program('second', '  write far-[:Notes]-> { Text: "plain" }'));
  const again = inProject(project, 'run', 'second', '--text', `see ${id}`);
  assert.equal(again.code, 0, again.out);
  const collected = inProject(project, 'files', 'collect');
  assert.equal(collected.code, 0, collected.out);
  assert.ok(/deleted 0 stored file/.test(collected.out), collected.out);
  assert.equal(stored(project.dir).length, 1, collected.out);
  assert.equal(inTheDatabase(project, (db) => db.prepare('select condemned_at from stored_file').all())[0]?.condemned_at, null);
});

// The files role filled by an installed module: files=@acme/keeping, the kit's fixture
// (packages/module-kit/__test__/fixtures/role-echoes, built with `node build.mjs files-keeping` before the
// tests and never by them), connected by the operator's base URL to a fake bucket on loopback, which keeps
// each file under the key the host built. No request leaves this machine.

const KEEPING = resolve(FIXTURES, 'role-echoes', 'files-keeping.wasm');

interface Bucket {
  url: string;
  held: Map<string, string>;
  /** Each request the bucket was asked, as `<method> <key>`. */
  asked: string[];
  close(): void;
}

async function fakeBucket(): Promise<Bucket> {
  const held = new Map<string, string>();
  const asked: string[] = [];
  const server = createServer((request, response) => {
    let body = '';
    request.on('data', (chunk: Buffer) => (body += chunk.toString()));
    request.on('end', () => {
      const key = decodeURIComponent((request.url ?? '').replace(/^\/o\//, ''));
      asked.push(`${request.method} ${key}`);
      if (request.method === 'PUT') {
        held.set(key, body);
        response.writeHead(204).end();
      } else if (request.method === 'GET' && held.has(key)) {
        response.writeHead(200).end(held.get(key));
      } else if (request.method === 'DELETE' && held.delete(key)) {
        response.writeHead(204).end();
      } else {
        response.writeHead(404).end();
      }
    });
  });
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
  return { url: `http://127.0.0.1:${(server.address() as AddressInfo).port}`, held, asked, close: () => void server.close() };
}

/** `setUp`'s project, its files role filled by files=@acme/keeping before `bucket`. */
async function withKeeping(bucket: Bucket): Promise<Project> {
  assert.ok(existsSync(KEEPING), `${KEEPING} is not built: run node packages/module-kit/__test__/fixtures/role-echoes/build.mjs files-keeping`);
  const project = await setUp();
  const manifest = { name: '@acme/keeping', protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], role: 'files', capabilities: [] };
  const made = await withRoleModules(project.dir, [{ wasm: KEEPING, written: 'files=@acme/keeping', manifest, settings: { base_url_override: bucket.url } }]);
  closing.push(() => made.close());
  return { dir: project.dir, env: { ...project.env, ...made.env } };
}

const closing: Array<() => unknown> = [];
after(async () => {
  await Promise.all(closing.map((close) => close()));
});

/** A command of the project, awaited: the fake bucket answers in this process, so it must not be blocked. */
function inProjectAwaited({ dir, env }: Project, ...args: string[]): Promise<{ code: number; out: string }> {
  return lf(dir, args, { env }).done;
}

function runs(project: Project, fn: string, body: string): Promise<{ code: number; out: string }> {
  writeFileSync(join(project.dir, 'movements', `${fn}.mvt`), program(fn, body));
  return inProjectAwaited(project, 'run', fn);
}

/** What the filekeeper logged under `name`, one line each (`filekeeper <name>=<what the host answered>`). */
function logged(out: string, name: string): string[] {
  const marker = `filekeeper ${name}=`;
  return out.split('\n').flatMap((line) => {
    if (!line.includes(marker)) return [];
    const parsed: unknown = JSON.parse(line);
    const message = typeof parsed === 'object' && parsed !== null ? Reflect.get(parsed, 'message') : undefined;
    return typeof message === 'string' && message.startsWith(marker) ? [message.slice(marker.length)] : [];
  });
}

function literal(file: Record<string, unknown>): string {
  return JSON.stringify(file).replace(/"([A-Za-z_]+)":/g, '$1: ');
}

test('an installed files module stores a fired file and the collector deletes it', async () => {
  const bucket = await fakeBucket();
  closing.push(bucket.close);
  const project = await withKeeping(bucket);
  const ran = await runs(project, 'made', '  write far-[:Notes]-> { Text: "put:hello there" }');
  assert.equal(ran.code, 0, ran.out);
  assert.deepEqual(stored(project.dir), [], 'nothing was written to the project\'s folder');
  const [key] = [...bucket.held.keys()];
  assert.ok(key !== undefined && /^local\/[0-9a-f-]{36}\/made\.txt$/.test(key), `the bucket holds ${JSON.stringify([...bucket.held.keys()])}`);
  assert.equal(Buffer.from(bucket.held.get(key) ?? '', 'base64').toString(), 'hello there');
  const [row] = inTheDatabase(project, (db) => db.prepare("select file_id, size from stored_file where kind = 'stored'").all());
  assert.deepEqual([row?.file_id, row?.size], [`movement-files/${key}`, 11], 'the row is under the host\'s key, counted at its size');

  inTheDatabase(project, (db) => db.prepare('update stored_file set stored_at = ?').run(Date.now() - 30 * HOUR));
  const first = await inProjectAwaited(project, 'files', 'collect');
  assert.equal(first.code, 0, first.out);
  assert.ok(/1 condemned/.test(first.out), first.out);
  assert.equal(bucket.held.size, 1, 'condemned, not deleted');
  inTheDatabase(project, (db) => db.prepare('update stored_file set condemned_at = ?').run(Date.now() - 2 * HOUR));
  const second = await inProjectAwaited(project, 'files', 'collect');
  assert.equal(second.code, 0, second.out);
  assert.ok(/deleted 1 stored file/.test(second.out), second.out);
  assert.equal(bucket.held.size, 0, 'the module deleted it from the bucket');
  assert.ok(bucket.asked.includes(`DELETE ${key}`), JSON.stringify(bucket.asked));
  assert.equal(inTheDatabase(project, (db) => db.prepare('select count(*) as n from stored_file').all())[0]?.n, 0);
});

test('a file stored through the installed files module is read back by a later run', async () => {
  const bucket = await fakeBucket();
  closing.push(bucket.close);
  const project = await withKeeping(bucket);
  const first = await runs(project, 'made', '  write far-[:Notes]-> { Text: "put:kept bytes" }');
  assert.equal(first.code, 0, first.out);
  const [put] = logged(first.out, 'put');
  assert.ok(put?.startsWith('ok:{'), first.out);
  const file = JSON.parse(put.slice('ok:'.length));
  const second = await runs(project, 'again', `  write far-[:Notes]-> { Text: "read", Extra: ${literal(file)} }`);
  assert.equal(second.code, 0, second.out);
  assert.deepEqual(logged(second.out, 'read'), ['ok:kept bytes'], second.out);
  const [key] = [...bucket.held.keys()];
  assert.deepEqual(bucket.asked, [`PUT ${key}`, `GET ${key}`]);
});

// Two handles are refused by their shape (another tenant's, and a way out of this tenant's folder); the third has
// this tenant's shape and no row, so the table refuses it. A row of one tenant asked for by another is proved in
// the host's unit test (crates/lf/src/files_role.rs), which this run cannot set up.
test('a file the bucket holds for another tenant is never read through the installed files module, by the handle and the table', async () => {
  const bucket = await fakeBucket();
  closing.push(bucket.close);
  const project = await withKeeping(bucket);
  const SECRET = 'THE OTHER TENANT\'S BYTES';
  const id = '0b7f0000-0000-4000-8000-000000000000';
  bucket.held.set(`other/${id}/secret.txt`, Buffer.from(SECRET).toString('base64'));
  bucket.held.set(`local/${id}/secret.txt`, Buffer.from(SECRET).toString('base64'));
  const named = (objectUri: string) => ({ __brand: 'FileRef', name: 'secret.txt', contentType: 'text/plain', size: SECRET.length, source: { store: 'document', objectUri } });
  for (const objectUri of [`lf-files:movement-files/other/${id}/secret.txt`, `lf-files:movement-files/local/../other/${id}/secret.txt`, `lf-files:movement-files/local/${id}/secret.txt`]) {
    const ran = await runs(project, 'guess', `  write far-[:Notes]-> { Text: "read", Extra: ${literal(named(objectUri))} }`);
    assert.equal(ran.code, 0, `${objectUri}: ${ran.out}`);
    const [answer] = logged(ran.out, 'read');
    assert.ok(answer?.startsWith('err:') && answer.includes('is not a stored document of this project'), `${objectUri}: ${answer ?? ran.out}`);
    assert.ok(!ran.out.includes(SECRET), `${objectUri}: the other tenant's bytes were read`);
  }
  assert.deepEqual(bucket.asked, [], 'the module was asked nothing: the host refused each before it');
});
