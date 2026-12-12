// What the Airtable end to end tests share: fake Airtable (packages/fake-channels)
// and the built Airtable component, published to the in-memory registry by `listen-fire modules publish`.

import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';

import { startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import type { FakeRegistry } from './fake_registry';
import { lf, ok as okUntimed, type Running } from './interactive';

// Reading what a module states of itself needs its process; a test that forbids module processes for its runs (no_module_process.ts) still reads this one way.
const SERVE_MODULE = resolve(__dirname, '../../../../packages/module-kit/bin/serve-module.cjs');
const AIRTABLE_FOLDER = resolve(__dirname, '../../../../modules/airtable');
export const WASM_PATH = join(AIRTABLE_FOLDER, 'dist/airtable.wasm');

/** The `major.minor` Airtable's package.json states, read so a test's `add @lf/airtable@...` cannot go stale when the module's version moves. */
export function airtableSpec(): string {
  const pkg: unknown = JSON.parse(readFileSync(join(AIRTABLE_FOLDER, 'package.json'), 'utf8'));
  const version = typeof pkg === 'object' && pkg !== null && 'version' in pkg && typeof pkg.version === 'string' ? pkg.version : undefined;
  const match = version === undefined ? null : /^(\d+\.\d+)\./.exec(version);
  if (match === null) throw new Error("Airtable's package.json states no version");
  return `@lf/airtable@${match[1]}`;
}

/** A modules list whose entry for @lf/airtable names the fake registry and the hosts Airtable's package.json lists,
 *  and lists each version `publishAirtable` publishes there with the checksum of the release. */
export async function airtableListed(registry: FakeRegistry): Promise<FakeModulesList> {
  const pkg: unknown = JSON.parse(readFileSync(join(AIRTABLE_FOLDER, 'package.json'), 'utf8'));
  const reaches = typeof pkg === 'object' && pkg !== null && 'lf' in pkg && typeof pkg.lf === 'object' && pkg.lf !== null && 'reaches' in pkg.lf ? pkg.lf.reaches : undefined;
  if (!Array.isArray(reaches) || !reaches.every((host) => typeof host === 'string')) throw new Error("Airtable's package.json lists no lf.reaches");
  const list = await startFakeModulesList();
  list.follow('@lf/airtable', registry, reaches);
  return list;
}

/** Long and unlike anything else printed, so finding it in the output can only be a leak. */
export const PUBLISH_TOKEN = 'airtable-publish-token-3b8e1f6d40';

export interface Published {
  out: string;
  /** The protocol minor the module states of itself, as `modules show` reads it from the bundled module. */
  stated: number;
}

/** Publishes a copy of Airtable's folder holding only what the command reads, then reports what the module states of itself. */
export async function publishAirtable(registry: FakeRegistry, options: { workDir: string; env: Record<string, string> }): Promise<Published> {
  const folder = mkdtempSync(join(tmpdir(), 'lf-airtable-folder-'));
  try {
    mkdirSync(join(folder, 'dist'));
    cpSync(join(AIRTABLE_FOLDER, 'package.json'), join(folder, 'package.json'));
    cpSync(WASM_PATH, join(folder, 'dist/airtable.wasm'));
    const port = registry.address.split(':')[1] ?? '';
    const env = { ...options.env, [`LF_REGISTRY_TOKEN_127_0_0_1___${port}`]: PUBLISH_TOKEN };
    const running = lf(options.workDir, ['modules', 'publish', folder, '--to', `${registry.address}/listen-fire/modules/airtable`], { env });
    const { code, out: published } = await within('modules publish', running.done).catch((e: unknown) => {
      running.stop();
      throw e;
    });
    // Checked before the exit code, so a publish that fails is checked too.
    const credentials = Buffer.from(`listen-fire:${PUBLISH_TOKEN}`).toString('base64');
    assert.ok(!published.includes(PUBLISH_TOKEN) && !published.includes(credentials), `the token was printed:\n${published}`);
    assert.equal(code, 0, published);

    const shown = await ok('modules show', lf(options.workDir, ['modules', 'show', '@lf/airtable', '--json'], { env: { ...options.env, LF_MODULES_DIR: resolve(AIRTABLE_FOLDER, '..'), LF_SERVE_MODULE: SERVE_MODULE } }));
    const parsed: unknown = JSON.parse(shown);
    if (typeof parsed !== 'object' || parsed === null || !('protocolMinor' in parsed) || typeof parsed.protocolMinor !== 'number') {
      throw new Error(`modules show states no protocolMinor: ${shown}`);
    }
    return { out: published, stated: parsed.protocolMinor };
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
}

export interface Fake {
  url: string;
  json(path: string): Promise<unknown>;
  stop(): Promise<void>;
}

export async function fakeChannels(): Promise<Fake> {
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

/** Every wait on a child fails by naming its step, so a prompt that never comes cannot hang the run. */
export function within<T>(step: string, waiting: Promise<T>, ms = 60_000): Promise<T> {
  let timer: NodeJS.Timeout | undefined;
  const late = new Promise<never>((_, failed) => {
    timer = setTimeout(() => failed(new Error(`timed out after ${ms / 1000}s: ${step}`)), ms);
  });
  return Promise.race([waiting, late]).finally(() => clearTimeout(timer));
}

export async function ok(step: string, running: Running): Promise<string> {
  try {
    return await within(step, okUntimed(running));
  } catch (e) {
    running.stop();
    throw e;
  }
}

export async function companies(fake: Fake): Promise<string[]> {
  const body = await fake.json('/airtable/v0/appTEST001/tblCOMPANIES');
  assert.ok(typeof body === 'object' && body !== null && 'records' in body && Array.isArray(body.records), `fake Airtable listed no records array: ${JSON.stringify(body)}`);
  return body.records.map((record) => JSON.stringify(record));
}
