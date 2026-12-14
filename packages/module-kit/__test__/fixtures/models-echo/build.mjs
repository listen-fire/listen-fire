// Builds models-echo.wasm with module-kit's component build, as a module that
// fills the models role does (`role: 'models'`). It prints the component's path.
//
//   node packages/module-kit/__test__/fixtures/models-echo/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const modelsEchoWasm = path.join(here, 'models-echo.wasm');

export async function buildModelsEcho() {
  await buildComponent({ entry: path.join(here, 'component.ts'), out: modelsEchoWasm, role: 'models' });
  return modelsEchoWasm;
}

export const judgeEchoWasm = path.join(here, 'judge-echo.wasm');

// The same module built for the judge role.
export async function buildJudgeEcho() {
  await buildComponent({ entry: path.join(here, 'judge_component.ts'), out: judgeEchoWasm, role: 'judge' });
  return judgeEchoWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await (process.argv[2] === 'judge' ? buildJudgeEcho() : buildModelsEcho()));
}
