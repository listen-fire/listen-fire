// Builds plugfiler.wasm with module-kit's component build, as a module that moves
// files does (`capabilities: ['files']`).
//
//   node packages/module-kit/__test__/fixtures/plugfiler/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const plugfilerWasm = path.join(here, 'plugfiler.wasm');

export async function buildPlugfiler() {
  const bytes = await buildComponent({ entry: path.join(here, 'plugfiler.ts'), out: plugfilerWasm, capabilities: ['files'] });
  return { path: plugfilerWasm, bytes };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(JSON.stringify(await buildPlugfiler()));
}
