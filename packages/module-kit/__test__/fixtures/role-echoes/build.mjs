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

// The ocr module that reads (ocr_reading.ts): the one the host's OCR role tests run.
export async function buildOcrReading() {
  const out = path.join(here, 'ocr-reading.wasm');
  await buildComponent({ entry: path.join(here, 'ocr_reading_component.ts'), out, role: 'ocr' });
  return out;
}

// The files module that keeps files (files_keeping.ts): the one the host's files role tests run.
export async function buildFilesKeeping() {
  const out = path.join(here, 'files-keeping.wasm');
  await buildComponent({ entry: path.join(here, 'files_keeping_component.ts'), out, role: 'files' });
  return out;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  if (process.argv[2] === 'ocr-reading') console.log(await buildOcrReading());
  else if (process.argv[2] === 'files-keeping') console.log(await buildFilesKeeping());
  else for (const role of ROLES) console.log(await buildRoleEcho(role));
}
