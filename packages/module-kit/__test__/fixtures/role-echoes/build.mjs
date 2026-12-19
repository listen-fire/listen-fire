// Builds the three role components of this folder with module-kit's component
// build, each as a module that fills its role (`role: 'ocr'`, 'wake', 'files'). It prints the paths.
//
//   node packages/module-kit/__test__/fixtures/role-echoes/build.mjs

import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));

export const ROLES = ['ocr', 'wake', 'files'];

export async function buildRoleEcho(role) {
  const out = path.join(here, `${role}-echo.wasm`);
  await buildComponent({ entry: path.join(here, `${role}_component.ts`), out, role });
  return out;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  for (const role of ROLES) console.log(await buildRoleEcho(role));
}
