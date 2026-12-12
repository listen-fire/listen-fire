// Builds stater.wasm with module-kit's component build, as a module that keeps
// state does (`capabilities: ['state']`).
//
//   node packages/module-kit/__test__/fixtures/stater/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const staterWasm = path.join(here, 'stater.wasm');

export async function buildStater() {
  const bytes = await buildComponent({ entry: path.join(here, 'stater.ts'), out: staterWasm, capabilities: ['state'] });
  return { path: staterWasm, bytes };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(JSON.stringify(await buildStater()));
}
