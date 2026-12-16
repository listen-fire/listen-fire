// Builds filekeeper.wasm with module-kit's component build, as a module that moves files does
// (`capabilities: ['files']`); with `undeclared`, builds the same source as a module whose package
// would declare nothing, for the test that the loader refuses the mismatch.
//
//   node packages/module-kit/__test__/fixtures/filekeeper/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const filekeeperWasm = path.join(here, 'filekeeper.wasm');

export async function buildFilekeeper() {
  await buildComponent({ entry: path.join(here, 'component.ts'), out: filekeeperWasm, capabilities: ['files'] });
  return filekeeperWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildFilekeeper());
}
