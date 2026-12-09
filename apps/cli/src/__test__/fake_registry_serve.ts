// The fake registry as a process, for proofs that run the real binary against a
// registry with no network of its own: `node --require tsx/cjs fake_registry_serve.ts
// --push-password <p>`. It listens on this machine only, prints `listening <address>`
// once it answers, and ends on SIGTERM or when its parent ends.

import { startFakeRegistry } from './fake_registry';

function pushPasswordOf(args: string[]): string | undefined {
  const [flag, value, ...rest] = args;
  if (flag === undefined) return undefined;
  if (flag !== '--push-password' || value === undefined || rest.length > 0) {
    process.stderr.write('usage: fake_registry_serve.ts [--push-password <password>]\n');
    process.exit(2);
  }
  return value;
}

async function main(): Promise<void> {
  const pushPassword = pushPasswordOf(process.argv.slice(2));
  const registry = await startFakeRegistry(pushPassword === undefined ? {} : { pushPassword });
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
