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
import { freePort, lf, ok } from './interactive';

const WASM_PATH = resolve(__dirname, '../../../../modules/airtable/dist/airtable.wasm');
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
  return { url, json: async (path) => (await fetch(`${url}${path}`)).json(), stop: async () => (child.kill('SIGTERM'), exited) };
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

async function companies(fake: Fake): Promise<string> {
  return JSON.stringify(await fake.json('/airtable/v0/appTEST001/tblCOMPANIES'));
}

test('airtable from the registry: add, install --frozen in a clean copy, then a run that fetches nothing', async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/airtable build:component`);
  const registry = await startFakeRegistry();
  const fake = await fakeChannels();
  let registryOpen = true;
  try {
    registry.push(REPOSITORY, '0.14.0', {
      manifest: { name: '@lf/airtable', version: '0.14.0', protocol: 2, runs: 'component', reaches: ['api.airtable.com'] },
      wasm: readFileSync(WASM_PATH),
    });

    const parent = mkdtempSync(join(tmpdir(), 'lf-airtable-registry-'));
    const noBundled = mkdtempSync(join(tmpdir(), 'lf-no-bundled-modules-'));
    const env = { LF_MODULES_DIR: noBundled, LF_REGISTRY_BASE: `${registry.address}/listen-fire/modules`, LF_CACHE_DIR: join(parent, 'cache') };
    await ok(lf(parent, ['init', 'proj'], { env }));
    const dir = join(parent, 'proj');

    await ok(lf(dir, ['add', '@lf/airtable@0.14', '--yes'], { env }));

    await ok(
      lf(dir, ['connect', '@lf/airtable', '--yes', '--base-url', `${fake.url}/airtable`, '--oauth-authorize-url', `${fake.url}/oauth/authorize`, '--oauth-token-url', `${fake.url}/oauth/token`, '--client-id', 'lf-airtable-app', '--client-secret', 'lf-airtable-secret', '--redirect-port', '0'], { env }),
    );
    const adding = lf(dir, ['credential', 'add', '--module', '@lf/airtable', 'henry_airtable', '--credential', 'airtable', '--headless', '--redirect-port', String(await freePort())], { answers: ['', ''], env });
    const authorize = (await adding.line(/^\s+http:\/\/127\.0\.0\.1:\d+\/oauth\/authorize\?/)).trim();
    const location = (await fetch(authorize, { redirect: 'manual' })).headers.get('location');
    assert.ok(location !== null);
    await adding.line(/paste the URL your browser was sent back to/);
    adding.answer(location);
    await ok(adding);
    assert.ok(!existsSync(join(dir, 'externals/airtable')), 'connect writes no externals/airtable for an installed module');
    mkdirSync(join(dir, 'movements'), { recursive: true });
    writeFileSync(join(dir, 'movements/tag.mvt'), PROGRAM);

    // A fresh cache, as on another machine: install fetches from the registry.
    const clean = cleanCopy(dir);
    const elsewhere = { ...env, LF_CACHE_DIR: join(clean, '..', 'cache') };
    const fetched = registry.requests.length;
    await ok(lf(clean, ['install', '--frozen'], { env: elsewhere }));
    assert.ok(registry.requests.slice(fetched).some((r) => r.path.startsWith('/hop/')), 'install fetched the file');
    assert.equal(readFileSync(join(clean, 'lf.lock'), 'utf8'), readFileSync(join(dir, 'lf.lock'), 'utf8'));

    const before = registry.requests.length;
    await ok(lf(clean, ['check'], { env: elsewhere }));
    await ok(lf(clean, ['run', 'tag', '--text', 'Acme'], { env: elsewhere }));
    assert.match(await companies(fake), /Acme/);
    assert.equal(registry.requests.length, before, 'check and run send no request to the registry');

    await registry.close();
    registryOpen = false;
    await ok(lf(clean, ['run', 'tag', '--text', 'Globex'], { env: elsewhere }));
    const stored = await companies(fake);
    assert.match(stored, /Acme/);
    assert.match(stored, /Globex/);

    // The same run with lf-modules/ gone fails by the module's name: the runs
    // above used the installed copy, and nothing else could stand in for it.
    const uninstalled = cleanCopy(clean);
    rmSync(join(uninstalled, 'lf-modules'), { recursive: true, force: true });
    const refused = await lf(uninstalled, ['run', 'tag', '--text', 'Initech'], { env: elsewhere }).done;
    assert.notEqual(refused.code, 0, refused.out);
    assert.match(refused.out, /@lf\/airtable .*MODULE_NOT_INSTALLED/);
    assert.doesNotMatch(await companies(fake), /Initech/);
  } finally {
    if (registryOpen) await registry.close();
    await fake.stop();
  }
});
