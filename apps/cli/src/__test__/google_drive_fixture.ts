// Google Drive (with Sheets) with listen-fire against the fake Drive and Sheets in
// packages/fake-channels, set up as a person types it: listen-fire connect
// @lf/google-drive (pointed at the fake), then listen-fire credential add --headless
// for each credential named. The module is a WebAssembly component that keeps the
// connection's grants as its state; a program grants an item by writing a `Grant`.

import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { lf as lfSync } from './example';
import { freePort, lf, ok } from './interactive';

export const FOLDER = 'application/vnd.google-apps.folder';
export const DOC = 'application/vnd.google-apps.document';
export const SPREADSHEET = 'application/vnd.google-apps.spreadsheet';

export interface DriveFake {
  url: string;
  seed(entities: unknown[]): Promise<void>;
  stop(): Promise<void>;
}

export async function driveFake(): Promise<DriveFake> {
  const cwd = mkdtempSync(join(tmpdir(), 'lf-drive-fake-'));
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
    seed: async (entities) => {
      const answer = await fetch(`${url}/admin/gdrive/seed`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ entities }) });
      assert.equal(answer.status, 200);
    },
    stop: async () => (child.kill('SIGTERM'), exited),
  };
}

/** One Drive item as the fake holds it; `granted: false` is one Drive does not show this app. */
export function driveFile(id: string, name: string, mimeType: string, options: { parent?: string; content?: string; granted?: boolean } = {}): unknown {
  const link = mimeType === FOLDER ? `https://drive.google.com/drive/folders/${id}` : `https://drive.google.com/file/d/${id}`;
  return {
    entity_type: 'file',
    id,
    data: { id, name, mimeType, parents: [options.parent ?? 'root'], webViewLink: link, content: options.content ?? null, size: null, ...(options.granted === false ? { granted: false } : {}) },
  };
}

/** Signs `name` in to the project's Google Drive connection, through the fake's sign in. */
export async function addDriveCredential(dir: string, name: string): Promise<void> {
  const adding = lf(dir, ['credential', 'add', '--module', '@lf/google-drive', name, '--credential', 'google', '--headless', '--redirect-port', String(await freePort())], { answers: ['', ''], more: true });
  const authorize = (await adding.line(/^\s+http:\/\/127\.0\.0\.1:\d+\/oauth\/authorize\?/)).trim();
  const location = (await fetch(authorize, { redirect: 'manual' })).headers.get('location');
  assert.ok(location !== null, 'the fake provider redirects back with a code');
  await adding.line(/paste the URL your browser was sent back to/);
  adding.answer(location);
  assert.match(await ok(adding), new RegExp(`added ${name}`));
}

/** A project with Google Drive connected to the fake (with the install's `settings`) and `credentials` signed in (henry_drive unless named). Nothing is granted yet. */
export async function driveProject(fake: DriveFake, credentials: string[] = ['henry_drive'], settings: Record<string, string> = {}): Promise<string> {
  const F = fake.url;
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-drive-')), 'drive-project');
  assert.equal(lfSync(join(dir, '..'), 'init', 'drive-project').code, 0);
  const connected = await ok(
    lf(dir, ['connect', '@lf/google-drive', '--yes', '--base-url', F, '--oauth-authorize-url', `${F}/oauth/authorize`, '--oauth-token-url', `${F}/oauth/token`, '--client-id', 'lf-drive-app', '--client-secret', 'lf-drive-secret', '--redirect-port', '0', ...Object.entries(settings).flatMap(([key, value]) => ['--setting', `${key}=${value}`])]),
  );
  assert.match(connected, /installed @lf\/google-drive as externals\/google_drive/);
  for (const name of credentials) await addDriveCredential(dir, name);
  return dir;
}

/** The program a test writes: Google Drive connected as `drive` with henry_drive, and one function fired by hand. */
export function driveProgram(name: string, body: string): string {
  return `import { google_drive } from adapters
import { henry_drive } from credentials

drive = connect google_drive using henry_drive

function ${name}(run: <manual-[:Invocations]->>) {
${body}
}

listen to manual-[:Invocations]-> fire ${name}
`;
}

/** The keys of the module's state for `credential`, as `listen-fire modules state list <credential> --json` gives them. */
export function stateKeys(dir: string, credential: string): string[] {
  const listed = lfSync(dir, 'modules', 'state', 'list', credential, '--json');
  assert.equal(listed.code, 0, listed.out);
  const parsed: unknown = JSON.parse(listed.out);
  const entries = typeof parsed === 'object' && parsed !== null ? Reflect.get(parsed, 'entries') : undefined;
  if (!Array.isArray(entries)) return [];
  return entries.flatMap((entry: unknown) => {
    const key = typeof entry === 'object' && entry !== null ? Reflect.get(entry, 'key') : undefined;
    return typeof key === 'string' ? [key] : [];
  });
}

/** Grants each id to henry_drive's connection the way a program does, by writing it to `Grants` in one run. */
export function grantByRun(dir: string, ids: string[]): void {
  writeFileSync(join(dir, 'movements', 'grant_items.mvt'), driveProgram('grant_items', ids.map((id) => `  write drive-[:Grants]-> { Id: "${id}" }`).join('\n')));
  const granted = lfSync(dir, 'run', 'grant_items');
  assert.equal(granted.code, 0, granted.out);
}
