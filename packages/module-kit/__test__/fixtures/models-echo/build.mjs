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

// The same answer under the name @acme/echo, declaring one call at a time for
// each credential (`limited`) or no limit (`unlimited`).
export async function buildEchoDeclaring(which) {
  const out = path.join(here, `echo-${which}.wasm`);
  await buildComponent({ entry: path.join(here, `${which}_component.ts`), out, role: 'models' });
  return out;
}

// A judge that asks the host's models role.
export async function buildAsker() {
  const out = path.join(here, 'asker.wasm');
  await buildComponent({ entry: path.join(here, 'asking_component.ts'), out, role: 'judge', capabilities: ['models'] });
  return out;
}

const builds = { judge: buildJudgeEcho, limited: () => buildEchoDeclaring('limited'), unlimited: () => buildEchoDeclaring('unlimited'), asking: buildAsker };

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await (builds[process.argv[2]] ?? buildModelsEcho)());
}
