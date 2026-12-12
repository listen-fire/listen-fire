// Builds hasher.wasm with module-kit's component build, as a module's own
// `build:component` does.
//
//   node packages/module-kit/__test__/fixtures/hasher/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const hasherWasm = path.join(here, 'hasher.wasm');

export async function buildHasher() {
  const bytes = await buildComponent({ entry: path.join(here, 'hasher.ts'), out: hasherWasm });
  return { path: hasherWasm, bytes };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(JSON.stringify(await buildHasher()));
}
