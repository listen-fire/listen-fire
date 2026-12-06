// Builds reacher.wasm with module-kit's component build, as a module's own
// `build:component` does. Both hosts' tests run this first; it prints the
// component's path.
//
//   node packages/module-kit/__test__/fixtures/reacher/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const reacherWasm = path.join(here, 'reacher.wasm');

export async function buildReacher() {
  await buildComponent({ entry: path.join(here, 'reacher.ts'), out: reacherWasm });
  return reacherWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildReacher());
}
