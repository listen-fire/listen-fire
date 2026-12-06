#!/usr/bin/env node
// Builds the built-in modules bundle a release ships beside the listen-fire binary:
//   modules/node_modules/   module-kit and the workspace packages it needs,
//                           plus their third-party dependencies (tsx, zod, ...)
//   modules/<name>/         one folder per module under repo modules/, with
//                           its WebAssembly component when it declares one
//   VERSIONS                `name version` per shipped package and module
// so `module: "@lf/<name>"` in an external's manifest runs offline after
// install. The modules are TypeScript served by serve-module under tsx, so the
// user's machine needs node. Run from the repo root: node scripts/dist/build-modules-bundle.mjs <outDir> [os cpu libc]
// Writes <outDir>/modules/... (the folder a release archive carries at
// share/lf/modules). esbuild (under tsx) ships a native binary per platform, so
// a bundle is for one platform: pass os/cpu/libc (npm's names: linux x64
// glibc) to build for another than this machine's. A component is built here
// from the module's sources with module-kit's tools, so the workspace must be
// installed (`pnpm install`); the same bytes serve every platform.
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { join, resolve } from 'node:path';

const [outArg, os, cpu, libc] = process.argv.slice(2);
if (outArg === undefined) throw new Error('usage: build-modules-bundle.mjs <outDir> [os cpu libc]');
const bundle = resolve(outArg);
rmSync(bundle, { recursive: true, force: true });
mkdirSync(bundle, { recursive: true });
const platform = [os && `--os=${os}`, cpu && `--cpu=${cpu}`, libc && `--libc=${libc}`].filter(Boolean);

// Workspace packages the modules load at run time, by the name they import them under.
const WORKSPACE = {
  'module-kit': 'packages/module-kit',
  'module-runtime': 'packages/module-runtime',
  'engine-contracts': 'packages/engine-contracts',
  'movement-engine': 'packages/movement-engine',
  'movement-lang': 'packages/movement-lang',
  'file-text': 'packages/file-text',
  'files-s3': 'packages/files-s3',
  // models (the models slot on any vendor, and models_ocr) speaks through the
  // platform's provider translators and the shared Anthropic client.
  'model-providers': 'packages/model-providers',
  '@listen-fire/anthropic': 'modules/anthropic',
  // document-ai (the ocr slot) is the platform's Document AI reader, served.
  '@listen-fire/ocr-google': 'packages/ocr-google',
  // gmail and google-drive reuse google-sheets' OAuth code by its package name.
  '@listen-fire/google-sheets': 'modules/google-sheets',
};
// A module marked private is never shipped.
const modules = readdirSync('modules', { withFileTypes: true })
  .filter((e) => e.isDirectory() && JSON.parse(readFileSync(join('modules', e.name, 'package.json'), 'utf8')).private !== true)
  .map((e) => e.name);
const sources = [...new Set([...Object.values(WORKSPACE), ...modules.map((m) => `modules/${m}`)])];

const thirdParty = {};
for (const source of sources) {
  // The bundle is the application these packages run in, so it installs their
  // peers too: module-kit's optional peer tsx is what serves the TypeScript
  // sources the bundle ships.
  const { dependencies = {}, peerDependencies = {} } = JSON.parse(readFileSync(join(source, 'package.json'), 'utf8'));
  for (const [name, range] of Object.entries({ ...peerDependencies, ...dependencies })) {
    // @listen-fire/* packages come from the workspace copies below, at whatever
    // version this tree has: a core peer's literal range (>=0.12.0 <1.0.0) must
    // never send npm to the registry for them.
    if (!name.startsWith('@listen-fire/') && !String(range).startsWith('workspace:')) thirdParty[name] = range;
  }
}
const registryScoped = Object.keys(thirdParty).filter((name) => name.startsWith('@listen-fire/'));
if (registryScoped.length > 0) throw new Error(`bundle root would install from npm: ${registryScoped.join(', ')}`);
writeFileSync(join(bundle, 'package.json'), JSON.stringify({ private: true, dependencies: thirdParty }));
// npm refuses a peer range mismatch that pnpm only warns about in the workspace
// (openai's optional zod ^3 peer against the zod 4 everything else uses), so
// peers are not resolved by npm: the root above already names every peer the
// shipped packages load, and npm installs exactly those.
const install = ['install', '--omit=dev', '--ignore-scripts', '--no-audit', '--no-fund', '--legacy-peer-deps'];
// npm prunes whatever it did not install, so third-party packages go in first.
execFileSync('npm', [...install, ...platform], { cwd: bundle, stdio: 'inherit' });

// A Linux archive serves glibc and musl machines alike (install.sh always picks
// the musl archive), but a few packages ship one native binary per libc
// (@node-rs/crc32, under file-text's zip reader). Install again for the other
// libc and keep the packages that came out only there.
if (os === 'linux' && libc) {
  const otherLibc = libc === 'glibc' ? 'musl' : 'glibc';
  const other = join(bundle, '.other-libc');
  mkdirSync(other, { recursive: true });
  writeFileSync(join(other, 'package.json'), JSON.stringify({ private: true, dependencies: thirdParty }));
  execFileSync('npm', [...install, `--os=${os}`, `--cpu=${cpu}`, `--libc=${otherLibc}`], { cwd: other, stdio: 'inherit' });
  const scopes = (dir) => readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.name.startsWith('@') ? readdirSync(join(dir, e.name)).map((n) => `${e.name}/${n}`) : [e.name]));
  for (const name of scopes(join(other, 'node_modules')).filter((n) => !n.startsWith('.'))) {
    const target = join(bundle, 'node_modules', name);
    if (!existsSync(target)) cpSync(join(other, 'node_modules', name), target, { recursive: true });
  }
  rmSync(other, { recursive: true, force: true });
}

const skip = (path) => !/(^|\/)(node_modules|__test__|bench)(\/|$)|jest\.config/.test(path);
for (const [name, source] of Object.entries(WORKSPACE)) {
  cpSync(source, join(bundle, 'node_modules', name), { recursive: true, filter: skip });
}
for (const name of modules) cpSync(join('modules', name), join(bundle, name), { recursive: true, filter: skip });

// A module that declares a WebAssembly component (`lf.component` in its
// package.json) ships it where it says, built fresh: listen-fire loads it from
// the module's folder in the bundle, as it finds the module itself.
const { buildModuleComponent } = await import('../../packages/module-kit/component/build.mjs');
for (const name of modules) {
  const declared = JSON.parse(readFileSync(join('modules', name, 'package.json'), 'utf8')).lf?.component;
  if (declared === undefined) continue;
  const built = await buildModuleComponent(join('modules', name), { out: join(bundle, name, declared) });
  console.log(`built ${built.path} (${built.bytes} bytes)`);
}

// What the bundle carries, one `name version` per line, for `listen-fire --version`:
// modules release on their own versions, so the binary's own says nothing of them.
const shipped = [...Object.values(WORKSPACE), ...modules.map((m) => `modules/${m}`)].map((source) => {
  const { name, version } = JSON.parse(readFileSync(join(source, 'package.json'), 'utf8'));
  return `${name} ${version}`;
});
writeFileSync(join(bundle, 'VERSIONS'), `${[...new Set(shipped)].sort().join('\n')}\n`);

const missing = ['node_modules/module-kit/bin/serve-module.cjs', 'node_modules/tsx'].filter((p) => !existsSync(join(bundle, p)));
if (missing.length > 0) throw new Error(`bundle is missing ${missing.join(', ')}`);

console.log(`wrote ${bundle}`);
