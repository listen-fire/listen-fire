// Builds keeper.wasm, a component that keeps state, with module-kit's
// component build (`component/build.mjs`). The state tests run this first;
// it prints the component's path.
//
//   node crates/module-component/tests/fixture/keeper/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../../../packages/module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const keeperWasm = path.join(here, 'keeper.wasm');

export async function buildKeeper() {
  await buildComponent({ entry: path.join(here, 'keeper.ts'), out: keeperWasm, capabilities: ['state'] });
  return keeperWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildKeeper());
}
