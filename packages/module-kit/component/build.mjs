#!/usr/bin/env node
// Builds a module's WebAssembly component: esbuild bundles the component's
// own file (and everything it imports) into one ES module, refusing any Node
// built-in, then componentize-qjs makes it a component of lf:module's
// `adapter-component` world. componentize-qjs runs the module's top level as
// it builds (a Wizer snapshot), so a module that fails as it loads fails here.
//
// A module declares its component in its package.json, `"lf": { "component":
// "dist/<name>.wasm" }`; the component's own file is `component.ts` beside it.
// `"lf": { "role": "models" }` builds a module that fills a host role (models
// or judge) against that role's world instead of the adapter's.
//
//   node packages/module-kit/component/build.mjs [<module dir>]
//   lf-build-component [<module dir>]          (an installed kit's bin)
//
// esbuild and componentize-qjs are optional peers of the kit: a host that only
// runs modules never installs them, and a module's author adds them.

import { existsSync, readFileSync, realpathSync } from 'node:fs';
import { mkdir, readFile, rename, writeFile } from 'node:fs/promises';
import { builtinModules, createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const kit = path.resolve(here, '..');
// The kit's package.json is beside `component/` in the source tree and one
// folder above `dist/` in the published tarball.
const kitManifest = [path.join(kit, 'package.json'), path.join(kit, '..', 'package.json')].find((file) => existsSync(file));
const fromKit = createRequire(kitManifest ?? path.join(kit, 'package.json'));

const TOOLS = ['esbuild', 'componentize-qjs'];

/** The two build tools, or an error that names the missing ones and how
 *  to add them, raised before any work is done. */
function loadTools() {
  const missing = TOOLS.filter((tool) => {
    try {
      fromKit.resolve(tool);
      return false;
    } catch (error) {
      if (error?.code === 'MODULE_NOT_FOUND') return true;
      throw error;
    }
  });
  if (missing.length > 0) {
    const peers = kitManifest === undefined ? {} : (JSON.parse(readFileSync(kitManifest, 'utf8')).peerDependencies ?? {});
    const specs = missing.map((tool) => `"${tool}${peers[tool] === undefined ? '' : `@${peers[tool]}`}"`);
    const them = missing.length > 1 ? 'them' : 'it';
    throw new Error(
      `lf-build-component needs ${missing.join(' and ')}, which this package does not have. The module kit uses ${them} only to build a module. Add ${them} to the module's development dependencies: ${specs.join(' and ')}. With npm: npm install --save-dev ${specs.join(' ')}`,
    );
  }
  return { esbuild: fromKit('esbuild'), componentize: fromKit('componentize-qjs').componentize };
}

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

const HOST_INTERFACE = /^(wasi|lf):/;

// The component's host provides these, so they stay imports of the bundle.
// esbuild cannot turn a `require` of an outside name into an import (the
// published kit is CommonJS, and requires them), so a require gets a module
// of its own inside the bundle that imports the name.
const hostInterfaces = {
  name: 'host-interfaces',
  setup(build) {
    build.onResolve({ filter: HOST_INTERFACE }, (args) =>
      args.kind === 'require-call' ? { path: args.path, namespace: 'host-interface' } : { path: args.path, external: true },
    );
    build.onLoad({ filter: /.*/, namespace: 'host-interface' }, (args) => ({ contents: `export * from ${JSON.stringify(args.path)};`, loader: 'js' }));
  },
};

/** `entry` and everything it imports, as one ES module's text. */
export async function bundleComponent({ entry }) {
  const { esbuild } = loadTools();
  // esbuild resolves a relative entry against its working directory, so the
  // entry is made absolute once and both come from it.
  const absolute = path.resolve(entry);
  const bundle = await esbuild.build({
    entryPoints: [absolute],
    bundle: true,
    format: 'esm',
    platform: 'neutral',
    target: 'es2022',
    plugins: [hostInterfaces, refuseNode],
    // A component reads no disk, so a module's prompt files are bundled as their text.
    loader: { '.md': 'text' },
    // esbuild writes each file's path, relative to its working directory, into the
    // bundle, and the bundle ends up in the component an author publishes.
    absWorkingDir: path.dirname(absolute),
    write: false,
    logLevel: 'silent',
  });
  return bundle.outputFiles[0].text;
}

const WORLDS = { state: 'adapter-component-state', files: 'adapter-component-files', models: 'adapter-component-models' };

/** The worlds that build two capabilities together, keyed by the sorted names. */
const COMBINED_WORLDS = {
  'files,state': 'adapter-component-state-files',
  'models,state': 'adapter-component-state-models',
  'files,models': 'adapter-component-files-models',
  'files,models,state': 'adapter-component-state-files-models',
};

/** The world a module that declares `capabilities` is built against. */
export function worldFor(capabilities) {
  const declared = capabilities ?? [];
  if (!Array.isArray(declared)) throw new Error(`lf.capabilities must be a list of capability names, for example ["state"]; it is ${JSON.stringify(declared)}`);
  if (declared.length === 0) return 'adapter-component';
  for (const name of declared) {
    if (!Object.hasOwn(WORLDS, name)) throw new Error(`lf.capabilities names "${name}", which this module kit does not build (it builds: ${Object.keys(WORLDS).join(', ')})`);
  }
  const repeated = declared.find((name, at) => declared.indexOf(name) !== at);
  if (repeated !== undefined) throw new Error(`lf.capabilities names "${repeated}" more than once`);
  if (declared.length === 1) return WORLDS[declared[0]];
  const together = COMBINED_WORLDS[[...declared].sort().join(',')];
  if (together === undefined) throw new Error(`lf.capabilities names ${declared.map((name) => `"${name}"`).join(' and ')}, which this module kit does not build together (it builds together: ${Object.keys(COMBINED_WORLDS).map((names) => names.split(',').join(' and ')).join('; ')})`);
  return together;
}

const ROLE_WORLDS = { models: 'models-component', judge: 'judge-component', ocr: 'ocr-component', wake: 'wake-component', files: 'files-component' };

/** The roles that may ask the models role, and the world each is built against when it declares `models`.
 *  The models role itself may not: it would ask itself. */
const ASKING_WORLDS = { judge: 'judge-component-models' };

/** The world a module that fills `role` is built against. */
export function roleWorldFor(role) {
  if (typeof role !== 'string') throw new Error(`lf.role must be the name of one role, for example "models"; it is ${JSON.stringify(role)}`);
  if (!Object.hasOwn(ROLE_WORLDS, role)) throw new Error(`lf.role names "${role}", which this module kit does not build (it builds: ${Object.keys(ROLE_WORLDS).join(', ')})`);
  return ROLE_WORLDS[role];
}

/** The world a module is built against: its role's when `lf.role` names one,
 *  else the one its `lf.capabilities` ask for. */
export function worldOf({ role, capabilities }) {
  if (role === undefined) {
    return worldFor(capabilities);
  }
  const world = roleWorldFor(role);
  if (capabilities === undefined || (Array.isArray(capabilities) && capabilities.length === 0)) return world;
  if (Array.isArray(capabilities) && capabilities.length === 1 && capabilities[0] === 'models') {
    if (!Object.hasOwn(ASKING_WORLDS, role)) {
      throw new Error(`lf.role ${JSON.stringify(role)} cannot declare lf.capabilities ["models"]: only a module that fills the judge role asks the models role`);
    }
    return ASKING_WORLDS[role];
  }
  throw new Error(`lf.role ${JSON.stringify(role)} declares lf.capabilities ${JSON.stringify(capabilities)}: a module that fills a role declares at most ["models"], and keeps no state`);
}

/** Bundles `entry` and writes its component to `out`; the bytes' size. */
export async function buildComponent({ entry, out, capabilities, role }) {
  const { componentize } = loadTools();
  const world = worldOf({ role, capabilities });
  const { component } = await componentize({
    witPath: path.join(kit, 'wit'),
    world,
    jsSource: await bundleComponent({ entry }),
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
  const bytes = await buildComponent({ entry: path.join(dir, 'component.ts'), out: written, capabilities: manifest.lf?.capabilities, role: manifest.lf?.role });
  return { path: written, bytes };
}

// Run through a package's `node_modules` link too, where argv names the link.
if (process.argv[1] !== undefined && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    loadTools();
    const built = await buildModuleComponent(path.resolve(process.argv[2] ?? '.'));
    console.log(`${path.relative(process.cwd(), built.path)}: ${built.bytes} bytes`);
  } catch (error) {
    // esbuild's failure lists each refused import in `errors`.
    const errors = Array.isArray(error?.errors) && error.errors.length > 0 ? error.errors.map((each) => each.text) : [String(error?.message ?? error)];
    for (const text of errors) console.error(text);
    process.exit(1);
  }
}
