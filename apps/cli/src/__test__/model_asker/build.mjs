// Builds asker.wasm (declares `models`) and undeclared.wasm (the same plugin, declaring nothing) from module.ts with
// module-kit's component build, as a plugin is built. Prints both paths.
//
//   node apps/cli/src/__test__/model_asker/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../../../packages/module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const askerWasm = path.join(here, 'asker.wasm');
export const undeclaredWasm = path.join(here, 'undeclared.wasm');

export async function buildAskers() {
  await buildComponent({ entry: path.join(here, 'component.ts'), out: askerWasm, capabilities: ['models'] });
  await buildComponent({ entry: path.join(here, 'undeclared_component.ts'), out: undeclaredWasm, capabilities: [] });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await buildAskers();
  console.log(askerWasm);
  console.log(undeclaredWasm);
}
