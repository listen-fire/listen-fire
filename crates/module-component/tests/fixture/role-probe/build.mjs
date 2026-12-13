// Builds role-probe.wasm, a Rust component that fills the limiter role, for
// the role tests (tests/role.rs). It prints the component's path.
//
//   node crates/module-component/tests/fixture/role-probe/build.mjs
//
// Its own Cargo workspace, built into the repository's target folder.

import { execFileSync } from 'node:child_process';
import { copyFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const targetDir = path.join(here, '../../../../../target');

export const probeWasm = path.join(here, 'role-probe.wasm');

export function buildProbe() {
  execFileSync(
    'cargo',
    ['build', '--locked', '--release', '--target', 'wasm32-wasip2', '--manifest-path', path.join(here, 'Cargo.toml'), '--target-dir', targetDir],
    // Cargo's own output goes to stderr: stdout carries only the path.
    { stdio: ['ignore', 2, 'inherit'] },
  );
  copyFileSync(path.join(targetDir, 'wasm32-wasip2/release/role_probe.wasm'), probeWasm);
  return probeWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(buildProbe());
}
