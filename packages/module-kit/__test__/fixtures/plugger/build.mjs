// Builds plugger.wasm with module-kit's component build, as a module's own
// `build:component` does.
//
//   node packages/module-kit/__test__/fixtures/plugger/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const pluggerWasm = path.join(here, 'plugger.wasm');

export async function buildPlugger() {
  const bytes = await buildComponent({ entry: path.join(here, 'plugger.ts'), out: pluggerWasm });
  return { path: pluggerWasm, bytes };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(JSON.stringify(await buildPlugger()));
}
