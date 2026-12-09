// What the Airtable end to end tests share: fake Airtable (packages/fake-channels)
// and the built Airtable component, pushed to the in-memory registry.

import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';

import type { FakeRegistry } from './fake_registry';
import { ok as okUntimed, type Running } from './interactive';

export const WASM_PATH = resolve(__dirname, '../../../../modules/airtable/dist/airtable.wasm');
const REPOSITORY = 'listen-fire/modules/airtable';

export function pushAirtable(registry: FakeRegistry): void {
  registry.push(REPOSITORY, '0.14.0', {
    manifest: { name: '@lf/airtable', version: '0.14.0', protocol: 2, runs: 'component', reaches: ['api.airtable.com'] },
    wasm: readFileSync(WASM_PATH),
  });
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
