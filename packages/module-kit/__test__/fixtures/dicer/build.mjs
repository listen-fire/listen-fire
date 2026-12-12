// Builds dicer.wasm with module-kit's component build, as a module's own
// `build:component` does.
//
//   node packages/module-kit/__test__/fixtures/dicer/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const dicerWasm = path.join(here, 'dicer.wasm');

export async function buildDicer() {
  const bytes = await buildComponent({ entry: path.join(here, 'dicer.ts'), out: dicerWasm });
  return { path: dicerWasm, bytes };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(JSON.stringify(await buildDicer()));
}
