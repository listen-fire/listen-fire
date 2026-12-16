// A module that declares `files` moves a file's bytes through the call's handle inside a run, through
// `listen-fire run` and the real file store: what it reads is what was stored, a file it was not given
// is not readable, a call outside a run is lent none, and a stored file's row names the run that made
// it. Run against module-kit's filekeeper fixture (a component that imports `call-files`), installed
// as a built-in module of a modules folder of its own, and a plugin that makes a stored file.

import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { DatabaseSync } from 'node:sqlite';

import { lf as lfSync, lfCommand, served } from './example';
import { lf, ok } from './interactive';

const FIXTURES = resolve(__dirname, '../../../../packages/module-kit/__test__/fixtures');
const FILEKEEPER = { name: '@lf/filekeeper', version: '0.0.0', lf: { component: 'filekeeper.wasm', reaches: [], capabilities: ['files'] } };
const TEXT = 'BYTES THE PLUGIN MADE';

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

/** A project whose external `filekeeper` is the fixture, declared with `capabilities`, and whose plugin `esc` makes a stored file. */
async function setUp(options: { capabilities?: string[]; credential?: boolean } = {}): Promise<Project> {
  const root = mkdtempSync(join(tmpdir(), 'lf-module-files-'));
  roots.push(root);
  const modules = join(root, 'modules');
  mkdirSync(join(modules, 'filekeeper'), { recursive: true });
  copyFileSync(built(), join(modules, 'filekeeper', 'filekeeper.wasm'));
  const manifest = { ...FILEKEEPER, lf: { ...FILEKEEPER.lf, capabilities: options.capabilities ?? FILEKEEPER.lf.capabilities } };
  writeFileSync(join(modules, 'filekeeper', 'package.json'), JSON.stringify(manifest));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
  mkdirSync(join(dir, 'externals', 'filekeeper'), { recursive: true });
  writeFileSync(join(dir, 'externals', 'filekeeper', 'lf-external.yaml'), 'name: filekeeper\ncomponent: "@lf/filekeeper"\n');
  mkdirSync(join(dir, 'externals', 'esc'), { recursive: true });
  writeFileSync(
    join(dir, 'externals/esc/esc.js'),
    `module.exports = {
  kind: 'plugin', name: '@acme/esc', credentials: [],
  plugins: [{ priced: false,
    signature: { name: 'make', description: 'makes a file with the given name',
      params: [{ name: 'name', type: { kind: 'string' }, required: true }],
      dataDependency: 'none', additions: {}, effects: {},
      output: { kind: 'value', type: { kind: 'file' } } } }],
  create: () => ({
    invokePlugin: async ({ config }) => ({
      files: { value: { name: config.name, contentType: 'text/plain', base64: Buffer.from(${JSON.stringify(TEXT)}).toString('base64') } },
    }),
  }),
};
`,
  );
  writeFileSync(join(dir, 'externals/esc/lf-external.yaml'), 'name: esc\nkind: plugin\nmodule: ./esc.js\n');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  writeFileSync(join(dir, '.lf/secrets.yaml'), options.credential === false ? 'k1:\n  external: filekeeper\n  token: t\n' : '', { mode: 0o600 });
  const env = { LF_MODULES_DIR: modules };
  if (options.credential !== false) await ok(lf(dir, ['credential', 'add', '--module', 'filekeeper', 'k1'], { answers: ['secret-token'], env }));
  return { dir, env };
}

function program(fn: string, body: string): string {
  return `import { \`@lf/filekeeper\` as filekeeper } from adapters
import { \`@acme/esc\` as esc } from plugins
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

function runs(project: Project, fn: string, body: string): { code: number; out: string } {
  writeFileSync(join(project.dir, 'movements', `${fn}.mvt`), program(fn, body));
  return inProject(project, 'run', fn);
}

/** What the module logged under `name`, one line each (`filekeeper <name>=<what the host answered>`). */
function logged(out: string, name: string): string[] {
  const marker = `filekeeper ${name}=`;
  return out
    .split('\n')
    .flatMap((line) => {
      if (!line.includes(marker)) return [];
      try {
        const parsed: unknown = JSON.parse(line);
        const message = typeof parsed === 'object' && parsed !== null ? Reflect.get(parsed, 'message') : undefined;
        return typeof message === 'string' && message.startsWith(marker) ? [message.slice(marker.length)] : [];
      } catch {
        console.log('UNPARSED', line);
        return [];
      }
    });
}

function stored(dir: string): string[] {
  const folder = join(dir, '.lf/files/movement-files');
  try {
    return readdirSync(folder, { withFileTypes: true, recursive: true })
      .filter((entry) => entry.isFile())
      .map((entry) => join(entry.parentPath, entry.name));
  } catch {
    return [];
  }
}

test('a file two levels down in a call is readable, byte for byte what was stored', async () => {
  const project = await setUp();
  const ran = runs(project, 'send', '  f = esc.make("report.txt")\n  write far-[:Notes]-> { Text: "read", Attachment: f }');
  assert.equal(ran.code, 0, ran.out);
  assert.deepEqual(logged(ran.out, 'read'), [`ok:${TEXT}`], ran.out);
});

test('a file the call was not handed is refused with the not readable text, though the module read it in an earlier call', async () => {
  const project = await setUp();
  const first = runs(project, 'send', '  f = esc.make("report.txt")\n  write far-[:Notes]-> { Text: "read", Attachment: f }');
  assert.equal(first.code, 0, first.out);
  const again = runs(project, 'again', '  write far-[:Notes]-> { Text: "reread" }');
  assert.equal(again.code, 0, again.out);
  const [refused] = logged(again.out, 'reread');
  assert.ok(refused?.startsWith('err:the file {') && refused.endsWith("is not in this call's arguments and was not stored by this call"), again.out);
  const guessed = runs(project, 'guess', '  write far-[:Notes]-> { Text: "guess:{\\"id\\":\\"lf-files:movement-files/local/x/y\\"}" }');
  assert.deepEqual(logged(guessed.out, 'guess'), ['err:the file {"id":"lf-files:movement-files/local/x/y"} is not in this call\'s arguments and was not stored by this call'], guessed.out);
});

test('a file a module stores in a run is in the store, and its row names the run', async () => {
  const project = await setUp();
  const ran = runs(project, 'made', '  write far-[:Notes]-> { Text: "put:hello there" }');
  assert.equal(ran.code, 0, ran.out);
  const [answer] = logged(ran.out, 'put');
  assert.ok(answer?.startsWith('ok:{'), ran.out);
  const files = stored(project.dir);
  assert.equal(files.length, 1, JSON.stringify(files));
  assert.equal(readFileSync(files[0]!, 'utf8'), 'hello there');
  const db = new DatabaseSync(join(project.dir, '.lf/state.db'), { readOnly: true });
  const rows = db.prepare("select run, size, kind from stored_file where kind = 'stored'").all();
  db.close();
  assert.equal(rows.length, 1, JSON.stringify(rows));
  const row = rows[0]!;
  assert.equal(row.size, 11);
  assert.equal(typeof row.run, 'string');
  assert.notEqual(row.run, '');
  const listed = inProject(project, 'runs', 'list', '--json');
  assert.ok(listed.out.includes(String(row.run)), `${row.run} is not a run in:\n${listed.out}`);
});

test('a call made by a command is lent no files', async () => {
  const project = await setUp();
  const ran = runs(project, 'plain', '  write far-[:Notes]-> { Text: "plain" }');
  assert.equal(ran.code, 0, ran.out);
  assert.deepEqual(logged(ran.out, 'listEntryPoints put'), ['err:files are not lent to a "listEntryPoints" call'], ran.out);
  assert.deepEqual(stored(project.dir), []);
});

test('a call made while an arrival is judged is lent no files', async () => {
  const project = await setUp();
  writeFileSync(join(project.dir, 'movements', 'plain.mvt'), program('plain', '  write far-[:Notes]-> { Text: "plain" }'));
  const serving = await served(project.dir, [], project.env);
  try {
    const answer = await fetch(`http://127.0.0.1:${serving.port}/hooks/filekeeper/k1`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{"hello":"door"}', signal: AbortSignal.timeout(10_000) });
    await answer.text();
    const line = await serving.waitFor(/filekeeper checkInbound put=/, 10_000);
    assert.ok(line.includes('filekeeper checkInbound put=err:files are not lent to a \\"checkInbound\\" call'), line);
  } finally {
    await serving.stop();
  }
  assert.deepEqual(stored(project.dir), []);
});

test('a module whose package does not declare files is refused by name, and nothing is stored', async () => {
  const project = await setUp({ capabilities: [], credential: false });
  const ran = runs(project, 'made', '  write far-[:Notes]-> { Text: "put:hello there" }');
  assert.notEqual(ran.code, 0, ran.out);
  assert.ok(ran.out.includes('declares capabilities [] in its package, but its component imports [files]'), ran.out);
  assert.deepEqual(stored(project.dir), []);
});

/** The file value the module's put answered, as the log carries it. */
function putAnswer(out: string): { __brand: string; source: { objectUri: string } } & Record<string, unknown> {
  const [answer] = logged(out, 'put');
  assert.ok(answer?.startsWith('ok:{'), out);
  return JSON.parse(answer.slice('ok:'.length));
}

function literal(file: Record<string, unknown>): string {
  return JSON.stringify(file).replace(/"([A-Za-z_]+)":/g, '$1: ');
}

test('a file value typed into program data that names a file this tenant stored in another run is readable', async () => {
  const project = await setUp();
  const first = runs(project, 'made', '  write far-[:Notes]-> { Text: "put:kept bytes" }');
  assert.equal(first.code, 0, first.out);
  const file = putAnswer(first.out);
  const second = runs(project, 'again', `  write far-[:Notes]-> { Text: "read", Extra: ${literal(file)} }`);
  assert.equal(second.code, 0, second.out);
  assert.deepEqual(logged(second.out, 'read'), ['ok:kept bytes'], second.out);
});

// The tenant bounds a read; the run does not. A file shaped value among a call's arguments is readable
// when it names a stored file of the call's tenant, whichever run stored it. These pin what is refused.
const NOT_STORED = 'is not a stored document of this project';
const SECRET = 'THE OTHER TENANT\'S BYTES';

test('a file shaped value outside the tenant\'s folder, or naming no stored file, is refused and no byte is read', async () => {
  const project = await setUp();
  const other = join(project.dir, '.lf/files/movement-files/other/0b7f0000-0000-4000-8000-000000000000');
  mkdirSync(other, { recursive: true });
  writeFileSync(join(other, 'secret.txt'), SECRET);
  const named = (objectUri: string) => ({ __brand: 'FileRef', name: 'x.txt', contentType: 'text/plain', size: 1, source: { store: 'document', objectUri } });
  const refusals: Array<[string, Record<string, unknown>, string]> = [
    ['another tenant\'s folder', named('lf-files:movement-files/other/0b7f0000-0000-4000-8000-000000000000/secret.txt'), NOT_STORED],
    ['a path that climbs out with ..', named('lf-files:movement-files/local/../other/0b7f0000-0000-4000-8000-000000000000/secret.txt'), NOT_STORED],
    ['an absolute path', named('lf-files:/etc/hosts'), NOT_STORED],
    ['another scheme', named('file:///etc/hosts'), NOT_STORED],
    ['a file an adapter holds', { ...named('x'), source: { adapterType: 'someone', handle: 'h-1' } }, 'is held by "someone", not by this host\'s file store'],
    ['a file that does not exist', named('lf-files:movement-files/local/0b7f0000-0000-4000-8000-000000000001/gone.txt'), 'no stored document lf-files:movement-files/local/0b7f0000-0000-4000-8000-000000000001/gone.txt'],
  ];
  for (const [label, file, text] of refusals) {
    const ran = runs(project, 'guess', `  write far-[:Notes]-> { Text: "read", Extra: ${literal(file)} }`);
    assert.equal(ran.code, 0, `${label}: ${ran.out}`);
    const [answer] = logged(ran.out, 'read');
    assert.ok(answer?.startsWith('err:') && answer.includes(text), `${label}: ${answer ?? ran.out}`);
    assert.ok(!ran.out.includes(SECRET), `${label}: the other tenant's bytes were read`);
    assert.ok(!answer.includes(project.dir), `${label}: the host's folder reached the module: ${answer}`);
  }
});

test('a later step of the same run reads a file a module stored, handed on as the module answered it', async () => {
  const project = await setUp();
  const ran = runs(project, 'chain', '  made = write far-[:Notes]-> { Text: "put:kept bytes" }\n  write far-[:Notes]-> { Text: "read", Extra: made.Extra }');
  assert.equal(ran.code, 0, ran.out);
  assert.deepEqual(logged(ran.out, 'read'), ['ok:kept bytes'], ran.out);
  assert.equal(stored(project.dir).length, 1);
});

test('modules show --json says whether the module moves files, as the printed line does', async () => {
  const project = await setUp();
  const shown: unknown = JSON.parse(inProject(project, 'modules', 'show', 'filekeeper', '--json').out.split('\n')[0] ?? '');
  assert.ok(typeof shown === 'object' && shown !== null && Reflect.get(shown, 'movesFiles') === true, JSON.stringify(shown));
  assert.ok(inProject(project, 'modules', 'show', 'filekeeper').out.includes('moves files: yes'));
});

// A file an adapter owns: the program holds a reference (the fixture's walk of Notes reads records
// that hold one), and the bytes come from the owner's `resolveFileRef`. The fixture answers `{ stored }`
// by hand: it puts the bytes through its handle and names the file it stored. The host asks once a run,
// and takes the answer only for a file that same call stored.
const walk = (handle: string, body: string) => `  far-[n:Notes WHERE n.Text == "${handle}"]-> {\n${body}\n  }`;
const READ_OWNED = '    write far-[:Notes]-> { Text: "show:${coalesce(File.read(n.Attachment), "unread")}" }';
const SEND_OWNED = '    write far-[:Notes]-> { Text: "plain", Attachment: n.Attachment }';
const refusedAnswer = (module: string) => `"${module}" answered resolveFileRef with a file this call did not store`;

function dbRows(dir: string, sql: string): Array<Record<string, unknown>> {
  const db = new DatabaseSync(join(dir, '.lf/state.db'), { readOnly: true });
  try {
    return db.prepare(sql).all();
  } finally {
    db.close();
  }
}

test('an adapter owned file read three times in a walk asks its owner once, and each read is the file byte for byte', async () => {
  const project = await setUp();
  const ran = runs(project, 'owned', walk('h-1', READ_OWNED));
  assert.equal(ran.code, 0, ran.out);
  assert.deepEqual(logged(ran.out, 'resolveFileRef'), ['h-1'], ran.out);
  assert.deepEqual(logged(ran.out, 'show'), Array(3).fill('vendor bytes of h-1'), ran.out);
  const rows = dbRows(project.dir, "select run, from_owner, from_handle, from_credential, size from stored_file where kind = 'stored'");
  assert.equal(rows.length, 1, JSON.stringify(rows));
  assert.equal(rows[0]?.from_handle, 'h-1');
  assert.equal(rows[0]?.from_owner, '@lf/filekeeper');
  assert.equal(rows[0]?.size, 'vendor bytes of h-1'.length);
});

test('another run reading the same adapter owned file asks its owner again', async () => {
  const project = await setUp();
  const first = runs(project, 'one', walk('h-1', READ_OWNED));
  const second = runs(project, 'two', walk('h-1', READ_OWNED));
  assert.equal(first.code + second.code, 0, first.out + second.out);
  assert.deepEqual(logged(first.out, 'resolveFileRef'), ['h-1'], first.out);
  assert.deepEqual(logged(second.out, 'resolveFileRef'), ['h-1'], second.out);
  assert.deepEqual(logged(second.out, 'show'), Array(3).fill('vendor bytes of h-1'), second.out);
});

test('a stored answer naming a file another call stored, or one nothing stored, is refused and no byte reaches the program', async () => {
  const project = await setUp();
  for (const [label, handle, before] of [
    ['a file another call stored', 'foreign', '  write far-[:Notes]-> { Text: "put:ANOTHER CALLS BYTES" }\n'],
    ['a file value nothing stored', 'made-up', ''],
  ]) {
    const ran = runs(project, 'guess', `${before}${walk(handle!, `${READ_OWNED}\n${SEND_OWNED}`)}`);
    assert.notEqual(ran.code, 0, `${label}: ${ran.out}`);
    assert.ok(ran.out.includes(refusedAnswer('filekeeper')), `${label}: ${ran.out}`);
    // The read itself fails, naming the file, where it was given no text and the run went on to the send.
    assert.match(ran.out, /the file "[^"]+" could not be read: /, `${label}: ${ran.out}`);
    assert.deepEqual(logged(ran.out, 'show'), [], `${label}: ${ran.out}`);
  }
});

// The host fetches a vendor's file before it sends the write that holds it, so a write that could not fetch it sent nothing.
test('a write that needed an adapter owned file and could not fetch it is reported not applied', async () => {
  const project = await setUp();
  for (const handle of ['huge', 'made-up']) {
    writeFileSync(join(project.dir, 'movements', 'fetch.mvt'), program('fetch', walk(handle, SEND_OWNED)));
    const ran = inProject(project, 'run', 'fetch', '--json');
    assert.notEqual(ran.code, 0, `${handle}: ${ran.out}`);
    const [first] = JSON.parse(ran.out.split('\n')[0] ?? '').runs;
    const shown: unknown = JSON.parse(inProject(project, 'runs', 'show', first.runId, '--json').out.split('\n')[0] ?? '');
    const failed: unknown = Reflect.get(Reflect.get(shown as object, 'run') as object, 'writeFailed');
    assert.equal(failed, 'notApplied', `${handle}: ${JSON.stringify(shown)}`);
  }
});

test('a refusal of the module\'s own put surfaces as the refusal\'s text', async () => {
  const project = await setUp();
  const ran = runs(project, 'huge', walk('huge', SEND_OWNED));
  assert.notEqual(ran.code, 0, ran.out);
  assert.ok(ran.out.includes('the file "huge.bin" is over the limit of 104857600 bytes'), ran.out);
  assert.deepEqual(stored(project.dir), []);
});
