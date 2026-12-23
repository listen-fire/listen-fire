// Builds plugkeeper.wasm with module-kit's component build, as a module that keeps state and moves
// files does (`capabilities: ['state', 'files']`).
//
//   node packages/module-kit/__test__/fixtures/plugkeeper/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const plugkeeperWasm = path.join(here, 'plugkeeper.wasm');

export async function buildPlugkeeper() {
  const bytes = await buildComponent({ entry: path.join(here, 'plugkeeper.ts'), out: plugkeeperWasm, capabilities: ['state', 'files'] });
  return { path: plugkeeperWasm, bytes };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(JSON.stringify(await buildPlugkeeper()));
}
