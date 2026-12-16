// Where the fake listens: the loopback address alone by default, the one
// FAKE_CHANNELS_HOST names otherwise, and the line it prints says which.

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import test from 'node:test';

/** Starts the fake on a free port with `env` beside the caller's, reads the line it prints once it listens, stops it, and returns that line. */
async function printedLine(env: Record<string, string>): Promise<string> {
  const child = spawn(process.execPath, [join(__dirname, '../../bin/fake-channels.cjs')], {
    cwd: mkdtempSync(join(tmpdir(), 'fake-channels-address-')),
    env: { ...process.env, FAKE_CHANNELS_PORT: '0', ...env },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const exited = new Promise<void>((done) => child.once('exit', () => done()));
  try {
    return await new Promise<string>((found, failed) => {
      if (child.stdout === null) return failed(new Error('no stdout'));
      createInterface({ input: child.stdout }).on('line', (line) => {
        if (line.includes('running on')) found(line);
      });
      void exited.then(() => failed(new Error('the fake exited before it listened')));
    });
  } finally {
    child.kill('SIGTERM');
    await exited;
  }
}

test('listens on 127.0.0.1 when no host is set, and says so', async () => {
  const line = await printedLine({ FAKE_CHANNELS_HOST: '' });
  assert.match(line, /running on http:\/\/127\.0\.0\.1:\d+$/);
});

test('listens on the address FAKE_CHANNELS_HOST names, and says so', async () => {
  const line = await printedLine({ FAKE_CHANNELS_HOST: 'localhost' });
  assert.match(line, /running on http:\/\/localhost:\d+$/);
});
