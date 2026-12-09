// The only test here that needs a real module. When Airtable's source moves to the modules repository, this test switches to a small module kept in this repository.
//
// The guide's path for a module from a registry, end to end: the built Airtable
// component is pushed to a container registry in memory (fake_registry.ts),
// `listen-fire add` pins it, `connect` and `credential add` point it at fake
// Airtable (packages/fake-channels), a clean copy of what version control holds
// is rebuilt with `install --frozen`, and the program there runs twice, the
// second time with the registry gone. `LF_MODULES_DIR` names an empty folder
// throughout, so the bundled Airtable cannot stand in for the installed one.

import './no_module_process';
import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';

import { startFakeRegistry } from './fake_registry';
import { freePort, lf, ok as okUntimed, type Running } from './interactive';

const WASM_PATH = resolve(__dirname, '../../../../modules/airtable/dist/airtable.wasm');
// The program names the adapter by its import name, not as @lf/airtable.
const NO_MODULE_OUTPUT = /MOV_IMPORT_UNKNOWN .*Unknown adapter 'airtable'/;
const NO_MODULE_HINT = 'If airtable is a module from the registry, run listen-fire add @lf/airtable.';
const REPOSITORY = 'listen-fire/modules/airtable';

interface Fake {
  url: string;
  json(path: string): Promise<unknown>;
  stop(): Promise<void>;
}

async function fakeChannels(): Promise<Fake> {
  const cwd = mkdtempSync(join(tmpdir(), 'lf-airtable-fake-'));
  const child: ChildProcess = spawn(process.execPath, [require.resolve('@listen-fire/fake-channels/bin/fake-channels.cjs')], {
    cwd,
    env: { ...process.env, FAKE_CHANNELS_PORT: '0' },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const exited = new Promise<void>((done) => child.once('exit', () => done()));
  const url = await new Promise<string>((found, failed) => {
    createInterface({ input: child.stdout! }).on('line', (line) => {
      const port = /running on http:\/\/localhost:(\d+)/.exec(line)?.[1];
      if (port !== undefined) found(`http://127.0.0.1:${port}`);
    });
    void exited.then(() => failed(new Error('fake-channels exited before listening')));
  });
  return { url, json: async (path) => (await fetch(`${url}${path}`)).json(), stop: async () => (child.kill('SIGTERM'), await exited, rmSync(cwd, { recursive: true, force: true })) };
}

const PROGRAM = `import { \`@lf/airtable\` as airtable } from adapters
import { henry_airtable } from credentials

crm = connect airtable using henry_airtable { base: "Pipeline Tracker" }

function tag(run: <manual-[:Invocations]->>) {
  write crm-[:Companies]-> { unique by (Name)
    Name: run.Text ?? "nobody"
    Stage: "Won"
    Tags: ["Hot"] }
}

listen to manual-[:Invocations]-> fire tag
`;

/** What version control holds of `from`, in a new folder: no lf-modules/. */
function cleanCopy(from: string): string {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-airtable-clean-')), 'proj');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  for (const name of ['lf.yaml', 'lf.lock', '.lf/secrets.yaml', 'movements']) cpSync(join(from, name), join(dir, name), { recursive: true });
  return dir;
}

/** Every wait on a child fails by naming its step, so a prompt that never comes cannot hang the run. */
function within<T>(step: string, waiting: Promise<T>, ms = 60_000): Promise<T> {
  let timer: NodeJS.Timeout | undefined;
  const late = new Promise<never>((_, failed) => {
    timer = setTimeout(() => failed(new Error(`timed out after ${ms / 1000}s: ${step}`)), ms);
  });
  return Promise.race([waiting, late]).finally(() => clearTimeout(timer));
}

async function ok(step: string, running: Running): Promise<string> {
  try {
    return await within(step, okUntimed(running));
  } catch (e) {
    running.stop();
    throw e;
  }
}

async function refused(step: string, running: Running): Promise<{ code: number; out: string }> {
  try {
    return await within(step, running.done);
  } catch (e) {
    running.stop();
    throw e;
  }
}

async function line(step: string, running: Running, pattern: RegExp): Promise<string> {
  try {
    return await within(step, running.line(pattern));
  } catch (e) {
    running.stop();
    throw e;
  }
}

async function companies(fake: Fake): Promise<string[]> {
  const body = await fake.json('/airtable/v0/appTEST001/tblCOMPANIES');
  assert.ok(typeof body === 'object' && body !== null && 'records' in body && Array.isArray(body.records), `fake Airtable listed no records array: ${JSON.stringify(body)}`);
  return body.records.map((record) => JSON.stringify(record));
}

test('airtable from the registry: add, install --frozen in a clean copy, then a run that fetches nothing', async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/airtable build:component`);
  const registry = await startFakeRegistry();
  const fake = await fakeChannels();
  let registryOpen = true;
  const made: string[] = [];
  try {
    registry.push(REPOSITORY, '0.14.0', {
      manifest: { name: '@lf/airtable', version: '0.14.0', protocol: 2, runs: 'component', reaches: ['api.airtable.com'] },
      wasm: readFileSync(WASM_PATH),
    });

    const parent = mkdtempSync(join(tmpdir(), 'lf-airtable-registry-'));
    const noBundled = mkdtempSync(join(tmpdir(), 'lf-no-bundled-modules-'));
    made.push(parent, noBundled);
    const env = { LF_MODULES_DIR: noBundled, LF_REGISTRY_BASE: `${registry.address}/listen-fire/modules`, LF_CACHE_DIR: join(parent, 'cache') };
    await ok('init', lf(parent, ['init', 'proj'], { env }));
    const dir = join(parent, 'proj');

    await ok('add', lf(dir, ['add', '@lf/airtable@0.14', '--yes'], { env }));

    await ok(
      'connect',
      lf(dir, ['connect', '@lf/airtable', '--yes', '--base-url', `${fake.url}/airtable`, '--oauth-authorize-url', `${fake.url}/oauth/authorize`, '--oauth-token-url', `${fake.url}/oauth/token`, '--client-id', 'lf-airtable-app', '--client-secret', 'lf-airtable-secret', '--redirect-port', '0'], { env }),
    );
    const adding = lf(dir, ['credential', 'add', '--module', '@lf/airtable', 'henry_airtable', '--credential', 'airtable', '--headless', '--redirect-port', String(await freePort())], { answers: ['', ''], env });
    const authorize = (await line('credential add: authorize URL', adding, /^\s+http:\/\/127\.0\.0\.1:\d+\/oauth\/authorize\?/)).trim();
    const location = (await fetch(authorize, { redirect: 'manual', signal: AbortSignal.timeout(60_000) })).headers.get('location');
    assert.ok(location !== null);
    await line('credential add: paste prompt', adding, /paste the URL your browser was sent back to/);
    adding.answer(location);
    await ok('credential add', adding);
    assert.ok(!existsSync(join(dir, 'externals/airtable')), 'connect writes no externals/airtable for an installed module');
    mkdirSync(join(dir, 'movements'), { recursive: true });
    writeFileSync(join(dir, 'movements/tag.mvt'), PROGRAM);

    // A fresh cache, as on another machine: install fetches from the registry.
    const clean = cleanCopy(dir);
    made.push(join(clean, '..'));
    const elsewhere = { ...env, LF_CACHE_DIR: join(clean, '..', 'cache') };
    const fetched = registry.requests.length;
    await ok('install --frozen', lf(clean, ['install', '--frozen'], { env: elsewhere }));
    assert.ok(registry.requests.slice(fetched).some((r) => r.path.startsWith('/hop/')), 'install fetched the file');
    assert.equal(readFileSync(join(clean, 'lf.lock'), 'utf8'), readFileSync(join(dir, 'lf.lock'), 'utf8'));
    assert.deepEqual((await companies(fake)), [], 'nothing in fake Airtable before any run');

    // Nothing bundled can supply Airtable here: with the lock file and
    // lf-modules/ gone, the same project cannot find @lf/airtable at all. So the
    // only Airtable in this environment is the one in lf-modules/.
    const bare = cleanCopy(clean);
    made.push(join(bare, '..'));
    rmSync(join(bare, 'lf.lock'), { force: true });
    assert.ok(!existsSync(join(bare, 'lf-modules')));
    const noModule = await refused('run with no installed module', lf(bare, ['run', 'tag', '--text', 'Initech'], { env: elsewhere }));
    assert.notEqual(noModule.code, 0, noModule.out);
    assert.match(noModule.out, NO_MODULE_OUTPUT);
    assert.match(noModule.out, new RegExp(`^ *${NO_MODULE_HINT.replaceAll('.', '\\.')}$`, 'm'));
    assert.equal((await companies(fake)).length, 0, 'the refused run wrote no record');

    const before = registry.requests.length;
    await ok('check', lf(clean, ['check'], { env: elsewhere }));
    await ok('run Acme', lf(clean, ['run', 'tag', '--text', 'Acme'], { env: elsewhere }));
    const first = await companies(fake);
    assert.equal(first.length, 1);
    assert.match(first[0] ?? '', /Acme/);
    assert.equal(registry.requests.length, before, 'check and run send no request to the registry');

    // The run reads the installed file: with one byte of it changed, the run is
    // refused by its checksum, so the file in lf-modules/ is what runs.
    const tampered = join(mkdtempSync(join(tmpdir(), 'lf-airtable-tampered-')), 'proj');
    made.push(join(tampered, '..'));
    cpSync(clean, tampered, { recursive: true });
    const wasmPath = join(tampered, 'lf-modules/@lf/airtable/module.wasm');
    const bytes = readFileSync(wasmPath);
    bytes[bytes.length - 1] = (bytes[bytes.length - 1] ?? 0) ^ 0xff;
    writeFileSync(wasmPath, bytes);
    const changed = await refused('run with one byte changed', lf(tampered, ['run', 'tag', '--text', 'Initech'], { env: elsewhere }));
    assert.notEqual(changed.code, 0, changed.out);
    assert.match(changed.out, /MODULE_CHECKSUM_MISMATCH/);
    assert.equal((await companies(fake)).length, 1, 'the refused run wrote no record');

    registryOpen = false;
    await registry.close();
    await ok('run Globex, registry closed', lf(clean, ['run', 'tag', '--text', 'Globex'], { env: elsewhere }));
    const stored = await companies(fake);
    assert.equal(stored.length, 2);
    assert.equal(stored.filter((r) => /Acme/.test(r)).length, 1);
    assert.equal(stored.filter((r) => /Globex/.test(r)).length, 1);
  } finally {
    if (registryOpen) await registry.close();
    await fake.stop();
    for (const folder of made) rmSync(folder, { recursive: true, force: true });
  }
});
