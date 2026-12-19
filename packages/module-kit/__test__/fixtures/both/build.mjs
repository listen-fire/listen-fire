// Builds both.wasm: the kit's `adapter-component-state` world with a second
// world that also exports `adapter`. It prints the component's path.
//
//   node packages/module-kit/__test__/fixtures/both/build.mjs

import { cpSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { mkdir, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { bundleComponent } from '../../../component/build.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const kit = path.resolve(here, '../../..');

export async function buildBoth() {
  const work = mkdtempSync(path.join(tmpdir(), 'both-component-'));
  const wit = path.join(work, 'wit');
  cpSync(path.join(kit, 'wit'), wit, { recursive: true });
  const file = path.join(wit, 'module.wit');
  writeFileSync(file, `${readFileSync(file, 'utf8')}\nworld both-exports {\n  import host;\n  import wasi:http/types@0.3.0;\n  import wasi:http/client@0.3.0;\n  import wasi:clocks/monotonic-clock@0.3.0;\n  import wasi:random/random@0.3.0;\n  import call-scope;\n  export adapter;\n  export scoped-adapter;\n}\n`);
  const { createRequire } = await import('node:module');
  const { componentize } = createRequire(path.join(kit, 'package.json'))('componentize-qjs');
  const { component } = await componentize({ witPath: wit, world: 'both-exports', jsSource: await bundleComponent({ entry: path.join(here, 'both.ts') }) });
  const out = path.join(work, 'both.wasm');
  await mkdir(path.dirname(out), { recursive: true });
  await writeFile(out, component);
  return out;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildBoth());
}
