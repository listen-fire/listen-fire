// Builds awaiter.wasm with module-kit's component build, as a module that
// keeps state does (`capabilities: ['state']`).
//
//   node packages/embed/__test__/fixtures/awaiter/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../../module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const awaiterWasm = path.join(here, 'awaiter.wasm');

export async function buildAwaiter() {
  await buildComponent({ entry: path.join(here, 'component.mjs'), out: awaiterWasm, capabilities: ['state'] });
  return awaiterWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildAwaiter());
}
