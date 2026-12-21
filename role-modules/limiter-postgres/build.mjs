// Builds the module limiter=@lf/postgres and prints the path of its file, the
// one `lf.component` names in package.json.
//
//   corepack pnpm build:component        (or: node build.mjs)
//
// Its own Cargo workspace, built into the `target` folder beside this file.

import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const targetDir = path.join(here, 'target');

export function buildLimiter() {
  const { lf } = JSON.parse(readFileSync(path.join(here, 'package.json'), 'utf8'));
  const out = path.join(here, lf.component);
  execFileSync(
    'cargo',
    ['build', '--locked', '--release', '--target', 'wasm32-wasip2', '--manifest-path', path.join(here, 'Cargo.toml'), '--target-dir', targetDir],
    // Cargo's own output goes to stderr: stdout carries only the path.
    { stdio: ['ignore', 2, 'inherit'] },
  );
  mkdirSync(path.dirname(out), { recursive: true });
  copyFileSync(path.join(targetDir, 'wasm32-wasip2/release/lf_limiter_postgres.wasm'), out);
  return out;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(buildLimiter());
}
