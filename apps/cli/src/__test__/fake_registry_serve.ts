// The fake registry as a process, for proofs that run the real binary against a
// registry with no network of its own: `node --require tsx/cjs fake_registry_serve.ts`,
// with the password a push must give in LF_FAKE_REGISTRY_PUSH_PASSWORD (an
// environment variable, so no process list shows it). It listens on this machine
// only, prints `listening <address>` once it answers, and ends on SIGTERM or when
// its parent ends.

import { startFakeRegistry } from './fake_registry';

async function main(): Promise<void> {
  const pushPassword = process.env.LF_FAKE_REGISTRY_PUSH_PASSWORD;
  const registry = await startFakeRegistry(pushPassword === undefined || pushPassword === '' ? {} : { pushPassword });
  const stop = (): void => {
    void registry.close().then(() => process.exit(0));
  };
  process.on('SIGTERM', stop);
  process.on('SIGINT', stop);
  // A killed parent cannot signal its child, and a test must never leave this running.
  const parent = process.ppid;
  setInterval(() => {
    if (process.ppid !== parent) stop();
  }, 500);
  process.stdout.write(`listening ${registry.address}\n`);
}

void main();
