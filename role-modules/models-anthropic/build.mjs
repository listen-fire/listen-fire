// Builds models-anthropic.wasm, the module models=@lf/anthropic, beside this
// file with the module kit's component build, and prints its path.
//
//   node role-modules/models-anthropic/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildModuleComponent } from '../../packages/module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export async function buildModelsAnthropic() {
  return (await buildModuleComponent(here)).path;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildModelsAnthropic());
}
