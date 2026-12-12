// Builds keeper.wasm with module-kit's component build, as a module that keeps
// state does (`capabilities: ['state']`).
//
//   node packages/module-kit/__test__/fixtures/keeper/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const keeperWasm = path.join(here, 'keeper.wasm');

export async function buildKeeper() {
  await buildComponent({ entry: path.join(here, 'component.ts'), out: keeperWasm, capabilities: ['state'] });
  return keeperWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildKeeper());
}
