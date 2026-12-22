// files=@lf/s3 (role-modules/files-s3) through the real tool: `listen-fire run` stores a file and a later
// run reads it back, with the module installed from its folder's build and a fake S3 on loopback that
// checks every request's signature. No AWS account, key or bucket: the keys are made up in fake_s3.ts.
// The module's built component must exist: `corepack pnpm build:component` in role-modules/files-s3.

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';
import { DatabaseSync } from 'node:sqlite';

import { lf as lfSync } from './example';
import { fakeS3, TEST_SECRET_ACCESS_KEY, type FakeS3 } from './fake_s3';
import { lf, ok } from './interactive';
import { filesS3Module, roleModulesProject, withRoleModules } from './role_module';

const FIXTURES = resolve(__dirname, '../../../../packages/module-kit/__test__/fixtures');
const FILEKEEPER = { name: '@lf/filekeeper', version: '0.0.0', lf: { component: 'filekeeper.wasm', reaches: [], capabilities: ['files'] } };
const HOUR = 60 * 60 * 1000;

const roots: string[] = [];
const closing: Array<() => unknown> = [];
after(async () => {
  await Promise.all(closing.map((close) => close()));
  for (const root of roots) rmSync(root, { recursive: true, force: true });
});

let filekeeper: string | undefined;
function built(): string {
  filekeeper ??= execFileSync(process.execPath, [join(FIXTURES, 'filekeeper', 'build.mjs')], { encoding: 'utf8' }).trim();
  return filekeeper;
}

interface Project {
  dir: string;
  env: Record<string, string>;
}

/** The example project with the filekeeper adapter (its `put:` and `read` steps store and read a file through the host), its files role filled by files=@lf/s3 before `store`. */
async function withS3(store: FakeS3, settings: Record<string, string> = {}): Promise<Project> {
  const root = mkdtempSync(join(tmpdir(), 'lf-files-s3-'));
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
  const made = await withRoleModules(dir, [filesS3Module({ baseUrl: store.url, settings })]);
  closing.push(() => made.close());
  return { dir, env: { ...env, ...made.env } };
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

function inProject({ dir, env }: Project, ...args: string[]): Promise<{ code: number; out: string }> {
  return lf(dir, args, { env }).done;
}

function runs(project: Project, fn: string, body: string): Promise<{ code: number; out: string }> {
  writeFileSync(join(project.dir, 'movements', `${fn}.mvt`), program(fn, body));
  return inProject(project, 'run', fn);
}

function inTheDatabase<T>(project: Project, work: (db: DatabaseSync) => T): T {
  const db = new DatabaseSync(join(project.dir, '.lf/state.db'));
  try {
    return work(db);
  } finally {
    db.close();
  }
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

async function store(): Promise<FakeS3> {
  const made = await fakeS3();
  closing.push(() => made.close());
  return made;
}

test('a fired file stored on S3 and read back by a later step', async () => {
  const s3 = await store();
  const project = await withS3(s3);
  const first = await runs(project, 'made', '  write far-[:Notes]-> { Text: "put:hello there" }');
  assert.equal(first.code, 0, first.out);
  const [put] = logged(first.out, 'put');
  assert.ok(put?.startsWith('ok:{'), first.out);
  const [key] = [...s3.objects.keys()];
  assert.ok(key !== undefined && /^local\/[0-9a-f-]{36}\/made\.txt$/.test(key), `the bucket holds ${JSON.stringify([...s3.objects.keys()])}`);
  assert.equal(s3.objects.get(key)?.body.toString(), 'hello there');

  const second = await runs(project, 'again', `  write far-[:Notes]-> { Text: "read", Extra: ${literal(JSON.parse(put.slice('ok:'.length)))} }`);
  assert.equal(second.code, 0, second.out);
  assert.deepEqual(logged(second.out, 'read'), ['ok:hello there'], second.out);
  assert.deepEqual(
    s3.seen.map((seen) => `${seen.method} ${seen.path} signed=${seen.signed}`),
    [`PUT /lf-test-bucket/${key} signed=true`, `GET /lf-test-bucket/${key} signed=true`],
  );
});

/** Everything the project's state database holds, its run traces among them, as text. */
function stored({ dir }: Project): string {
  return ['state.db', 'state.db-wal'].map((name) => join(dir, '.lf', name)).filter(existsSync).map((path) => readFileSync(path).toString('latin1')).join('');
}

test('a request with a wrong signature fails by name, and no run text or trace holds the secret', async () => {
  const s3 = await store();
  const project = await withS3(s3, { secret_access_key: 'another/Secret+Key/not/the/stores/0000' });
  const ran = await runs(project, 'made', '  write far-[:Notes]-> { Text: "put:hello there" }');
  assert.deepEqual(logged(ran.out, 'put'), ['err:the file store failed while storing a file'], 'the program is told only that the store failed');
  assert.ok(ran.out.includes('files.put: the store answered 403 (SignatureDoesNotMatch)'), ran.out);
  assert.equal(s3.objects.size, 0);
  assert.deepEqual(s3.seen.map((seen) => seen.signed), [false]);
  for (const secret of [TEST_SECRET_ACCESS_KEY, 'another/Secret+Key/not/the/stores/0000']) {
    assert.ok(!ran.out.includes(secret), 'the secret is in the run\'s text');
    assert.ok(!stored(project).includes(secret), 'the secret is in what the state database holds');
  }
});

test('a put whose every try went unanswered keeps its row, and files collect deletes the object', async () => {
  const s3 = await store();
  // Two quick tries instead of the default four with waits of 1, 4 and 16 seconds.
  const project = await withS3(s3, { max_tries: '2', retry_wait_ms: '10' });
  s3.dropEveryPutAnswer();
  const ran = await runs(project, 'made', '  write far-[:Notes]-> { Text: "put:hello there" }');
  assert.ok(ran.out.includes('the file may have been stored, so its row is kept and `listen-fire files collect` deletes it'), ran.out);
  assert.equal(s3.objects.size, 1, 'the store kept the object whose answer was lost');
  const [row] = inTheDatabase(project, (db) => db.prepare('select file_id from stored_file').all());
  assert.ok(String(row?.file_id).startsWith('lf-pending:'), `the row is ${JSON.stringify(row)}`);

  inTheDatabase(project, (db) => db.prepare('update stored_file set stored_at = ?').run(Date.now() - 30 * HOUR));
  assert.equal((await inProject(project, 'files', 'collect')).code, 0);
  inTheDatabase(project, (db) => db.prepare('update stored_file set condemned_at = ?').run(Date.now() - 2 * HOUR));
  const second = await inProject(project, 'files', 'collect');
  assert.equal(second.code, 0, second.out);
  assert.equal(s3.objects.size, 0, 'the collector deleted the object through the module');
  assert.equal(inTheDatabase(project, (db) => db.prepare('select count(*) as n from stored_file').all())[0]?.n, 0);
});

test('one lost answer followed by a try that is answered ends ok, with one object stored', async () => {
  const s3 = await store();
  const project = await withS3(s3, { max_tries: '2', retry_wait_ms: '10' });
  s3.dropNextPutAnswer();
  const ran = await runs(project, 'made', '  write far-[:Notes]-> { Text: "put:hello there" }');
  assert.equal(ran.code, 0, ran.out);
  const [put] = logged(ran.out, 'put');
  assert.ok(put?.startsWith('ok:{'), ran.out);
  assert.equal(s3.objects.size, 1);
  const [key] = [...s3.objects.keys()];
  assert.deepEqual(
    s3.seen.map((seen) => `${seen.method} ${seen.path} signed=${seen.signed}`),
    [`PUT /lf-test-bucket/${key} signed=true`, `PUT /lf-test-bucket/${key} signed=true`],
  );
});

test('a setting that cannot be read fails at connect by name, and a missing key fails by its text', async () => {
  const s3 = await store();
  const module = filesS3Module({ baseUrl: s3.url });
  const at = await roleModulesProject([{ ...module, settings: undefined }]);
  closing.push(() => at.close());
  const given = (settings: Record<string, string>) => Object.entries({ ...module.settings, ...settings }).flatMap(([name, value]) => ['--setting', `${name}=${value}`]);
  const bad = await at.run('connect', 'files=@lf/s3', '--yes', ...given({ max_file_bytes: 'lots' }));
  assert.notEqual(bad.code, 0, bad.out);
  assert.ok(bad.out.includes('the max_file_bytes setting is "lots", which is not a positive whole number'), bad.out);
  const keyless = await at.run('connect', 'files=@lf/s3', '--yes', ...given({ access_key_id: '' }));
  assert.notEqual(keyless.code, 0, keyless.out);
  assert.ok(keyless.out.includes('files on S3 need access_key_id and secret_access_key; listen-fire 0.18 reads no AWS role from the machine'), keyless.out);
  assert.deepEqual(s3.seen, [], 'connect asks the store nothing');
});
