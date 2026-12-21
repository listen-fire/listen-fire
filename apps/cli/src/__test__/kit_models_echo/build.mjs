// Builds models-echo.wasm (or, given `broken`, broken-manifest.wasm; given `asking`, asks-hosts.wasm) from models_echo.ts with module-kit's component
// build, as a module that fills the models role is built. Prints its path.
//
//   node apps/cli/src/__test__/kit_models_echo/build.mjs [broken|asking]

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../../../packages/module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export async function buildModelsEcho(which = 'good') {
  const built = { good: ['component.ts', 'models-echo.wasm'], broken: ['broken_component.ts', 'broken-manifest.wasm'], asking: ['asking_component.ts', 'asks-hosts.wasm'] };
  const [entry, out] = built[which] ?? built.good;
  await buildComponent({ entry: path.join(here, entry), out: path.join(here, out), role: 'models' });
  return path.join(here, out);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildModelsEcho(process.argv[2]));
}
