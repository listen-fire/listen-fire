// Builds two components from filer.ts with module-kit's component build: filer.wasm declares
// `files` only, state-filer.wasm declares `state` and `files`. The files tests run this first; it
// prints the two paths, one to a line.
//
//   node crates/module-component/tests/fixture/filer/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../../../packages/module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const filerWasm = path.join(here, 'filer.wasm');
export const stateFilerWasm = path.join(here, 'state-filer.wasm');

export async function buildFilers() {
  const entry = path.join(here, 'filer.ts');
  await buildComponent({ entry, out: filerWasm, capabilities: ['files'] });
  await buildComponent({ entry, out: stateFilerWasm, capabilities: ['state', 'files'] });
  return { filer: filerWasm, stateFiler: stateFilerWasm };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const { filer, stateFiler } = await buildFilers();
  console.log(`${filer}\n${stateFiler}`);
}
