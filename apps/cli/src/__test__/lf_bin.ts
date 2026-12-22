// The `listen-fire` binary (crates/lf) every test drives: `LF_BIN` when set, else
// built here with cargo (a no-op when it is already up to date). Built rather
// than skipped: a test that quietly passes without the binary proves nothing.

import { spawnSync } from 'node:child_process';
import { resolve } from 'node:path';

const REPO = resolve(__dirname, '../../../..');

/** A loopback address nothing listens on: a test that does not name a modules list reaches no public host. */
export const NO_MODULES_LIST = 'http://127.0.0.1:9/list';
process.env.LF_MODULES_LIST ??= NO_MODULES_LIST;
let built: string | undefined;

export function lfBinary(): string {
  const named = process.env.LF_BIN;
  if (named !== undefined && named !== '') return resolve(named);
  if (built !== undefined) return built;
  const cargo = spawnSync('cargo', ['build', '--quiet', '-p', 'listen-fire'], { cwd: REPO, encoding: 'utf8' });
  if (cargo.error !== undefined || cargo.status !== 0) {
    throw new Error(`cargo build -p listen-fire failed (set LF_BIN to a built listen-fire instead): ${cargo.error?.message ?? cargo.stderr}`);
  }
  built = resolve(REPO, 'target/debug/listen-fire');
  return built;
}
