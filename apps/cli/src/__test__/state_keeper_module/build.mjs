// Builds statekeeper.wasm with module-kit's component build, as a module that keeps state is built.
//
//   node apps/cli/src/__test__/state_keeper_module/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../../../packages/module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const stateKeeperWasm = path.join(here, 'statekeeper.wasm');

export async function buildStateKeeper() {
  await buildComponent({ entry: path.join(here, 'component.ts'), out: stateKeeperWasm, capabilities: ['state'] });
  return stateKeeperWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildStateKeeper());
}
