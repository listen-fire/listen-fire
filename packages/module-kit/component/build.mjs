// Builds a module's WebAssembly component: esbuild bundles the component's
// own file (and everything it imports) into one ES module, refusing any Node
// built-in, then componentize-qjs makes it a component of lf:module's
// `adapter-component` world. componentize-qjs runs the module's top level as
// it builds (a Wizer snapshot), so a module that fails as it loads fails here.
//
// A module declares its component in its package.json, `"lf": { "component":
// "dist/<name>.wasm" }`; the component's own file is `component.ts` beside it.
//
//   node packages/module-kit/component/build.mjs [<module dir>]

import { realpathSync } from 'node:fs';
import { mkdir, readFile, rename, writeFile } from 'node:fs/promises';
import { builtinModules, createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const kit = path.resolve(here, '..');
const fromKit = createRequire(path.join(kit, 'package.json'));
const esbuild = fromKit('esbuild');
const { componentize } = fromKit('componentize-qjs');

const NODE_BUILTINS = new Set(builtinModules);

const refuseNode = {
  name: 'refuse-node',
  setup(build) {
    build.onResolve({ filter: /.*/ }, (args) => {
      if (!args.path.startsWith('node:') && !NODE_BUILTINS.has(args.path)) return undefined;
      return { errors: [{ text: `${args.path} is a Node built-in; a component has no Node (imported by ${args.importer})` }] };
    });
  },
};

/** Bundles `entry` and writes its component to `out`; the bytes' size. */
export async function buildComponent({ entry, out }) {
  const bundle = await esbuild.build({
    entryPoints: [entry],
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
  await mkdir(path.dirname(out), { recursive: true });
  // Written aside and renamed, so a host reading it never sees half a file.
  const partial = `${out}.${process.pid}`;
  await writeFile(partial, component);
  await rename(partial, out);
  return component.length;
}

/** Builds the component the module in `dir` declares (`lf.component`), from
 *  its `component.ts`; the path written and its size. */
export async function buildModuleComponent(dir, { out } = {}) {
  const manifest = JSON.parse(await readFile(path.join(dir, 'package.json'), 'utf8'));
  const declared = manifest.lf?.component;
  if (typeof declared !== 'string') throw new Error(`${manifest.name} declares no component (\`lf.component\` in its package.json)`);
  const written = out ?? path.join(dir, declared);
  const bytes = await buildComponent({ entry: path.join(dir, 'component.ts'), out: written });
  return { path: written, bytes };
}

// Run through a package's `node_modules` link too, where argv names the link.
if (process.argv[1] !== undefined && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const built = await buildModuleComponent(path.resolve(process.argv[2] ?? '.'));
    console.log(`${path.relative(process.cwd(), built.path)}: ${built.bytes} bytes`);
  } catch (error) {
    // esbuild's failure lists each refused import in `errors`.
    const errors = Array.isArray(error?.errors) && error.errors.length > 0 ? error.errors.map((each) => each.text) : [String(error?.message ?? error)];
    for (const text of errors) console.error(text);
    process.exit(1);
  }
}
