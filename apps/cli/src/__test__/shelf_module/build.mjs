// Builds shelf.wasm from module.ts and component.ts with module-kit's component build, as a module that keeps state is
// built. Prints its path.
//
//   node apps/cli/src/__test__/shelf_module/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../../../packages/module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const shelfWasm = path.join(here, 'shelf.wasm');

export async function buildShelf() {
  await buildComponent({ entry: path.join(here, 'component.ts'), out: shelfWasm, capabilities: ['state'] });
  return shelfWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildShelf());
}
