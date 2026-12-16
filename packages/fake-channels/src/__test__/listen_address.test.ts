// Where the fake listens: the loopback address alone by default, the one
// FAKE_CHANNELS_HOST names otherwise, and the line it prints says which.

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdtempSync } from 'node:fs';
import { connect } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import test from 'node:test';

/** Whether a connection to `host` on `port` is accepted. */
function accepts(options: { host: string; port: number }): Promise<boolean> {
  return new Promise((answer) => {
    const socket = connect(options);
    socket.setTimeout(2000, () => socket.destroy());
    socket.once('connect', () => {
      socket.destroy();
      answer(true);
    });
    socket.once('error', () => answer(false));
    socket.once('close', () => answer(false));
  });
}

/** Starts the fake on a free port with `env` beside the caller's, reads the line it prints once it listens, stops it, and returns that line. `whileRunning` runs against the fake before it is stopped. */
async function printedLine(env: Record<string, string>, whileRunning: (line: string) => Promise<void> = async () => {}): Promise<string> {
  const child = spawn(process.execPath, [join(__dirname, '../../bin/fake-channels.cjs')], {
    cwd: mkdtempSync(join(tmpdir(), 'fake-channels-address-')),
    env: { ...process.env, FAKE_CHANNELS_PORT: '0', ...env },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const exited = new Promise<void>((done) => child.once('exit', () => done()));
  try {
    const line = await new Promise<string>((found, failed) => {
      if (child.stdout === null) return failed(new Error('no stdout'));
      createInterface({ input: child.stdout }).on('line', (line) => {
        if (line.includes('running on')) found(line);
      });
      void exited.then(() => failed(new Error('the fake exited before it listened')));
    });
    await whileRunning(line);
    return line;
  } finally {
    child.kill('SIGTERM');
    await exited;
  }
}

test('listens on 127.0.0.1 when no host is set, and says so', async () => {
  const line = await printedLine({ FAKE_CHANNELS_HOST: '' }, async (running) => {
    const port = Number(/:(\d+)$/.exec(running)?.[1]);
    assert.equal(await accepts({ host: '127.0.0.1', port }), true);
    // A server bound to every address would take this connection too: the line it prints says nothing of what it bound.
    assert.equal(await accepts({ host: '::1', port }), false);
  });
  assert.match(line, /running on http:\/\/127\.0\.0\.1:\d+$/);
});

test('listens on the address FAKE_CHANNELS_HOST names, and says so', async () => {
  const line = await printedLine({ FAKE_CHANNELS_HOST: 'localhost' });
  assert.match(line, /running on http:\/\/localhost:\d+$/);
});
