// Builds hostlimits.wasm (declares `hostLimits`) and hostlimits_plain.wasm (the same module without it) from module.ts
// with module-kit's component build. Prints their paths.
//
//   node apps/cli/src/__test__/host_limits_module/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../../../packages/module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const hostLimitsWasm = path.join(here, 'hostlimits.wasm');
export const plainWasm = path.join(here, 'hostlimits_plain.wasm');

export async function buildHostLimits() {
  await buildComponent({ entry: path.join(here, 'component.ts'), out: hostLimitsWasm });
  await buildComponent({ entry: path.join(here, 'component_plain.ts'), out: plainWasm });
  return { hostLimits: hostLimitsWasm, plain: plainWasm };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(JSON.stringify(await buildHostLimits()));
}
