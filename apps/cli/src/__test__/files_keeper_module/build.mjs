// Builds fileskeeper.wasm from module.ts and component.ts with module-kit's component build, as a module
// that declares `files` is built. Prints its path.
//
//   node apps/cli/src/__test__/files_keeper_module/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../../../packages/module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const filesKeeperWasm = path.join(here, 'fileskeeper.wasm');

export async function buildFilesKeeper() {
  await buildComponent({ entry: path.join(here, 'component.ts'), out: filesKeeperWasm, capabilities: ['files'] });
  return filesKeeperWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildFilesKeeper());
}
