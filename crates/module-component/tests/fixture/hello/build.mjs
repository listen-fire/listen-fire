// Builds hello.wasm: esbuild bundles hello.ts with module-kit's component
// globals into one ES module, refusing any `node:` import, then
// componentize-qjs makes it a component of lf:module's `adapter-component`
// world. Both hosts' tests run this first. The tools are module-kit's.
//
//   node crates/module-component/tests/fixture/hello/build.mjs

import { rename, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const kit = path.resolve(here, '../../../../../packages/module-kit');
const fromKit = createRequire(path.join(kit, 'package.json'));
const esbuild = fromKit('esbuild');
const { componentize } = fromKit('componentize-qjs');

export const helloWasm = path.join(here, 'hello.wasm');

const refuseNode = {
  name: 'refuse-node',
  setup(build) {
    build.onResolve({ filter: /^node:/ }, (args) => ({
      errors: [{ text: `${args.path} is a Node built-in; a component has no Node (imported by ${args.importer})` }],
    }));
  },
};

export async function buildHello() {
  const bundle = await esbuild.build({
    entryPoints: [path.join(here, 'hello.ts')],
    bundle: true,
    format: 'esm',
    platform: 'neutral',
    target: 'es2022',
    external: ['wasi:*', 'lf:*'],
    plugins: [refuseNode],
    write: false,
    logLevel: 'silent',
  });
  const { component } = await componentize({
    witPath: path.join(kit, 'wit'),
    world: 'adapter-component',
    jsSource: bundle.outputFiles[0].text,
  });
  // Written aside and renamed, so a host reading it never sees half a file.
  const partial = `${helloWasm}.${process.pid}`;
  await writeFile(partial, component);
  await rename(partial, helloWasm);
  return helloWasm;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  console.log(await buildHello());
}
