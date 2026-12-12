// Builds keeper.wasm with module-kit's component build, as a module that keeps
// state does (`capabilities: ['state']`); with `judge`, builds judge.wasm, a
// module that offers a function and keeps state, the same way.
//
//   node packages/module-kit/__test__/fixtures/keeper/build.mjs [judge]

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const keeperWasm = path.join(here, 'keeper.wasm');

export async function buildKeeper() {
  await buildComponent({ entry: path.join(here, 'component.ts'), out: keeperWasm, capabilities: ['state'] });
  return keeperWasm;
}

export async function buildJudge() {
  const out = path.join(here, 'judge.wasm');
  await buildComponent({ entry: path.join(here, 'judge_component.ts'), out, capabilities: ['state'] });
  return out;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await (process.argv[2] === 'judge' ? buildJudge() : buildKeeper()));
}
