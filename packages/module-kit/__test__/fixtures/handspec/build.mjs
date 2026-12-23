// Builds handspec.wasm with module-kit's component build.
//
//   node packages/module-kit/__test__/fixtures/handspec/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const handspecWasm = path.join(here, 'handspec.wasm');

export async function buildHandspec() {
  const bytes = await buildComponent({ entry: path.join(here, 'handspec.ts'), out: handspecWasm });
  return { path: handspecWasm, bytes };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(JSON.stringify(await buildHandspec()));
}
