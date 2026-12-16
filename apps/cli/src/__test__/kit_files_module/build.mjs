// Builds kitfiles.wasm from module.ts and component.ts with module-kit's component build, as a module
// that declares `files` is built. Prints its path.
//
//   node apps/cli/src/__test__/kit_files_module/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../../../packages/module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const kitFilesWasm = path.join(here, 'kitfiles.wasm');

export async function buildKitFiles() {
  await buildComponent({ entry: path.join(here, 'component.ts'), out: kitFilesWasm, capabilities: ['files'] });
  return kitFilesWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildKitFiles());
}
