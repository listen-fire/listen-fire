// Builds inbounder.wasm with module-kit's component build, as a module's own
// `build:component` does.
//
//   node packages/module-kit/__test__/fixtures/inbounder/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const inbounderWasm = path.join(here, 'inbounder.wasm');

export async function buildInbounder() {
  const bytes = await buildComponent({ entry: path.join(here, 'inbounder.ts'), out: inbounderWasm });
  return { path: inbounderWasm, bytes };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(JSON.stringify(await buildInbounder()));
}
