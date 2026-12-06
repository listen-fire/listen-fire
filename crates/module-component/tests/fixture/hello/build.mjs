// Builds hello.wasm with module-kit's component build (`component/build.mjs`),
// as a module's own `build:component` does. Both hosts' tests run this first;
// it prints the component's path.
//
//   node crates/module-component/tests/fixture/hello/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../../../packages/module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const helloWasm = path.join(here, 'hello.wasm');

export async function buildHello() {
  await buildComponent({ entry: path.join(here, 'hello.ts'), out: helloWasm });
  return helloWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildHello());
}
