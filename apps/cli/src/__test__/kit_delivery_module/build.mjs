// Builds kitdelivery.wasm from module.ts and component.ts with module-kit's component build, as a module that keeps state is built. Prints its path.
//
//   node apps/cli/src/__test__/kit_delivery_module/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../../../packages/module-kit/component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const kitDeliveryWasm = path.join(here, 'kitdelivery.wasm');

export async function buildKitDelivery() {
  await buildComponent({ entry: path.join(here, 'component.ts'), out: kitDeliveryWasm, capabilities: ['state'] });
  return kitDeliveryWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildKitDelivery());
}
