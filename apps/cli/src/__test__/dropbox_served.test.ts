// `@lf/dropbox` served as a Node process (modules/dropbox, no `lf.component`
// yet: file bodies still go through Node), through the built listen-fire,
// against the shared fake Dropbox (packages/fake-channels): a walk of the
// folders and files, a folder and a file made from inline text, and the walk
// again, each read back with `listen-fire runs show --json`. When file bodies
// let Dropbox ship as a component, the same test runs against the built file:
// it needs `./no_module_process` first, `component: "@lf/dropbox"` in
// externals/dropbox/lf-external.yaml, and the one program that reads a file
// through `ctx.files` (the copy of readme.txt) to be proven apart from this one.

import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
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

test('Dropbox served as a Node process: a walk, a folder and an inline file made, and the walk again', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    const dir = join(mkdtempSync(join(tmpdir(), 'lf-dropbox-served-')), 'dropbox');
    assert.equal(lfSync(join(dir, '..'), 'init', 'dropbox').code, 0);
    await ok('connect', lf(dir, ['connect', '@lf/dropbox', '--yes', '--base-url', `${fake.url}/dropbox`, '--oauth-authorize-url', `${fake.url}/oauth/authorize`, '--oauth-token-url', `${fake.url}/oauth/token`, '--client-id', 'lf-dropbox-app', '--client-secret', 'lf-dropbox-secret', '--redirect-port', '0']));
    assert.ok(!/^component:/m.test(readFileSync(join(dir, 'externals/dropbox/lf-external.yaml'), 'utf8')), 'Dropbox is not installed as a component yet');

    const adding = lf(dir, ['credential', 'add', '--module', '@lf/dropbox', 'my_dropbox', '--credential', 'dropbox', '--headless', '--redirect-port', String(await freePort())], { answers: [''] });
    const authorize = (await within('authorize address', adding.line(/^\s+http:\/\/127\.0\.0\.1:\d+\/oauth\/authorize\?/))).trim();
    const location = (await fetch(authorize, { redirect: 'manual' })).headers.get('location');
    assert.ok(location !== null);
    await within('paste prompt', adding.line(/paste the URL your browser was sent back to/));
    adding.answer(location);
    await ok('credential add', adding);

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

test('the module under test is the one served as a Node process', () => {
  const manifest: unknown = JSON.parse(readFileSync(join(__dirname, '../../../../modules/dropbox/package.json'), 'utf8'));
  const lfBlock = typeof manifest === 'object' && manifest !== null ? Reflect.get(manifest, 'lf') : undefined;
  assert.equal(typeof lfBlock === 'object' && lfBlock !== null ? Reflect.get(lfBlock, 'component') : undefined, undefined, 'lf.component waits for file bodies');
  assert.ok(existsSync(join(__dirname, '../../../../modules/dropbox/component.ts')));
});
