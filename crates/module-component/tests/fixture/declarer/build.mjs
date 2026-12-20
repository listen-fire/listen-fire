// Builds declarer.wasm with module-kit's component build (`component/build.mjs`),
// as a module's own `build:component` does. listen-fire's tests of a
// credential declaration run this first; it prints the component's path.
//
//   node crates/module-component/tests/fixture/declarer/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../../../packages/module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const declarerWasm = path.join(here, 'declarer.wasm');

export async function buildDeclarer() {
  await buildComponent({ entry: path.join(here, 'declarer.ts'), out: declarerWasm });
  return declarerWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildDeclarer());
}
