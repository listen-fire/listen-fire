#!/usr/bin/env node
// Builds the publishable packages (the engine, its contracts, the language,
// its handbook, the module kit, file text, the model providers and
// every module) into each one's dist/: JavaScript and declarations. They are
// SOURCE packages while you work (`main` names index.ts); the published
// tarball is this build, which `publishConfig` points at.
//
// Each package is compiled against the dist/ of the packages it depends on,
// so a compile never re-emits a neighbour's sources; the order below is the
// dependency order. The sources import a neighbour by its workspace spelling
// (`movement-engine/public/host`, `movement-lang/…`); the emitted files are
// rewritten to the published name (`@listen-fire/engine/public/host`), so an installed
// package finds its neighbour by the name npm installed it under.
//
//   node scripts/build-packages.cjs                 every package
//   node scripts/build-packages.cjs <dir>           that package and what it depends on
//   node scripts/build-packages.cjs --restore <dir> put the package's own package.json back
//
// `pnpm pack` in a package runs it for that package (its `prepack`), and
// `--restore` after (its `postpack`). While packing, the manifest loses its
// workspace aliases (`movement-engine`, `movement-lang`, ...): they are devDependencies
// that only make the monorepo's source imports resolve, and are not
// package names a registry should be handed.

const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');

const ROOT = path.resolve(__dirname, '..');

/** Each package, in dependency order; `assets` are copied beside its build,
 *  and `copies` (repo-relative files outside the package) into it. */
const PACKAGES = [
  { dir: 'packages/movement-lang', assets: [/^wasm\/[^/]+\.wasm$/] },
  { dir: 'packages/engine-contracts', assets: [/^conformance\/[^/]+\.json$/] },
  { dir: 'packages/module-runtime' },
  { dir: 'packages/movement-engine' },
  // The builtins chapter reads the language's reference where the repo keeps
  // it, and a build from beside its own output (chapters/builtins.ts); the
  // micro examples likewise travel with the listen-fire command (micro_examples.ts).
  {
    dir: 'packages/handbook',
    copies: [
      { from: 'crates/movement-language/src/builtins.md', to: 'builtins.md' },
      { from: 'crates/lf/data/examples.md', to: 'examples.md' },
    ],
  },
  { dir: 'packages/file-text' },
  { dir: 'modules/anthropic' },
  { dir: 'packages/model-providers' },
  { dir: 'packages/files-s3' },
  { dir: 'packages/ocr-google' },
  // The component imports' declarations, which the component files' own
  // declarations reference.
  { dir: 'packages/module-kit', assets: [/^component\/wasi\.d\.ts$/, /^native_import\.cjs$/, /^wit\/.+\.wit$/] },
  // The embedded host: the engine's public entries and the module kit.
  { dir: 'packages/embed' },
  // The authoring tools over MCP: the handbook and the engine's public entries.
  { dir: 'packages/authoring-mcp' },
  { dir: 'modules/google-sheets' },
  // packages/handbook joins here once it exists (PLAN-01 Task 4).
  ...fs
    .readdirSync(path.join(ROOT, 'modules'))
    .filter((name) => !['google-sheets', 'anthropic'].includes(name) && fs.existsSync(path.join(ROOT, 'modules', name, 'package.json')))
    // A module marked private is never published.
    .filter((name) => JSON.parse(fs.readFileSync(path.join(ROOT, 'modules', name, 'package.json'), 'utf8')).private !== true)
    .sort()
    .map((name) => ({ dir: `modules/${name}`, ...(name === 'judge-llm' ? { assets: [/^prompts\/[^/]+\.md$/] } : {}) })),
];

/** The workspace spelling each package is imported by, beside its published name. */
const SPELLINGS = {
  'movement-engine': '@listen-fire/engine',
  'engine-contracts': '@listen-fire/engine-contracts',
  'module-kit': '@listen-fire/module-kit',
  'module-runtime': '@listen-fire/module-runtime',
  'file-text': '@listen-fire/file-text',
  'model-providers': '@listen-fire/model-providers',
  'files-s3': '@listen-fire/files-s3',
  'ocr-google': '@listen-fire/ocr-google',
  'movement-lang': '@listen-fire/movement-lang',
};

const manifestOf = (dir) => JSON.parse(fs.readFileSync(path.join(ROOT, dir, 'package.json'), 'utf8'));
const NAMES = Object.fromEntries(PACKAGES.map(({ dir }) => [manifestOf(dir).name, dir]));

/** Every name a source may import `dir`'s package by. */
function spellingsOf(dir) {
  const name = manifestOf(dir).name;
  return [name, ...Object.entries(SPELLINGS).filter(([, published]) => published === name).map(([spelling]) => spelling)];
}

/** The workspace packages `dir` depends on (as built here), directly. */
function dependenciesOf(dir) {
  const dependencies = manifestOf(dir).dependencies ?? {};
  return Object.keys(dependencies).filter((name) => NAMES[name] !== undefined).map((name) => NAMES[name]);
}

/** `dir` and everything it depends on, in build order. */
function closureOf(dir) {
  const wanted = new Set();
  const visit = (at) => {
    if (wanted.has(at)) return;
    wanted.add(at);
    dependenciesOf(at).forEach(visit);
  };
  visit(dir);
  return PACKAGES.filter((p) => wanted.has(p.dir));
}

function walk(dir) {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) return entry.name === 'node_modules' || entry.name === 'dist' ? [] : walk(full);
    return [full];
  });
}

/** A published `main`, `types` or exact `exports` target the build did not produce would only fail for an installer. */
function assertPublishedEntriesExist(dir) {
  const { publishConfig = {} } = manifestOf(dir);
  const targets = [publishConfig.main, publishConfig.types];
  for (const [subpath, target] of Object.entries(publishConfig.exports ?? {})) {
    if (subpath.includes('*')) continue;
    targets.push(...(typeof target === 'string' ? [target] : Object.values(target)));
  }
  const missing = targets.filter((target) => typeof target === 'string' && !fs.existsSync(path.join(ROOT, dir, target)));
  if (missing.length > 0) throw new Error(`${dir} publishes ${missing.join(', ')}, which its build did not produce`);
}

/** The language's version is its package's: written into the source the
 *  build compiles, since neither the source nor its build can require
 *  package.json by one relative path. A test holds the checked-in copy equal. */
function writeLanguageVersion(at) {
  const file = path.join(at, 'language_version_value.ts');
  const text = fs.readFileSync(file, 'utf8');
  const written = text.replace(/^export const PACKAGE_VERSION = '[^']*';$/m, `export const PACKAGE_VERSION = '${manifestOf(path.relative(ROOT, at)).version}';`);
  if (written === text && !/^export const PACKAGE_VERSION = '/m.test(text)) throw new Error(`${file} no longer declares PACKAGE_VERSION`);
  if (written !== text) fs.writeFileSync(file, written);
}

function build({ dir, assets = [], copies = [] }) {
  const at = path.join(ROOT, dir);
  const dist = path.join(at, 'dist');
  fs.rmSync(dist, { recursive: true, force: true });
  if (dir === 'packages/movement-lang') writeLanguageVersion(at);

  // Every neighbour, by every spelling, resolves to its built declarations.
  const paths = {};
  for (const neighbour of PACKAGES) {
    if (neighbour.dir === dir) continue;
    const built = path.relative(at, path.join(ROOT, neighbour.dir, 'dist'));
    for (const spelling of spellingsOf(neighbour.dir)) {
      paths[spelling] = [`${built}/index.d.ts`];
      paths[`${spelling}/*`] = [`${built}/*`];
    }
  }
  const config = path.join(at, 'tsconfig.publish.json');
  fs.writeFileSync(
    config,
    JSON.stringify({
      extends: './tsconfig.json',
      compilerOptions: {
        noEmit: false,
        declaration: true,
        sourceMap: false,
        rootDir: '.',
        outDir: 'dist',
        paths,
      },
      // A module's `component.ts` is its WebAssembly component's entry, built
      // into the component below, never loaded as JavaScript.
      exclude: ['node_modules', 'dist', '**/__test__/**', '**/__conformance__/**', '__embed_smoke__', 'jest.config.ts', 'jest.config.cjs', 'component.ts', ...(dir === 'packages/movement-lang' ? ['conformance', 'checker/harvest', 'parser/harvest', 'parser/expression/harvest'] : [])],
    }),
  );
  try {
    execFileSync(process.execPath, [require.resolve('typescript/bin/tsc', { paths: [at] }), '-p', config], { cwd: at, stdio: 'inherit' });
  } finally {
    fs.rmSync(config);
  }

  for (const file of walk(dist)) {
    if (!/\.(js|d\.ts)$/.test(file)) continue;
    const text = fs.readFileSync(file, 'utf8');
    const renamed = text.replace(
      /(require\(|require\.resolve\(|from |import\()(["'])(movement-engine|engine-contracts|module-kit|module-runtime|file-text|model-providers|files-s3|ocr-google|movement-lang)(\/[^"']*)?\2/g,
      (_match, call, quote, spelling, rest = '') => `${call}${quote}${SPELLINGS[spelling]}${rest}${quote}`,
    );
    if (renamed !== text) fs.writeFileSync(file, renamed);
  }

  for (const file of walk(at)) {
    const relative = path.relative(at, file);
    if (!assets.some((pattern) => pattern.test(relative))) continue;
    fs.mkdirSync(path.dirname(path.join(dist, relative)), { recursive: true });
    fs.copyFileSync(file, path.join(dist, relative));
  }

  for (const { from, to } of copies) {
    fs.mkdirSync(path.dirname(path.join(dist, to)), { recursive: true });
    fs.copyFileSync(path.join(ROOT, from), path.join(dist, to));
  }

  // A bin runs the build; it still registers tsx, so a module named by path
  // may be TypeScript.
  const bin = manifestOf(dir).bin ?? {};
  for (const source of Object.values(bin)) {
    const target = path.join(dist, source);
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(target, fs.readFileSync(path.join(at, source), 'utf8').replace(/require\('\.\.\/(\w+)\.ts'\)/g, "require('../$1.js')"));
    fs.chmodSync(target, 0o755);
  }
  // A module that declares a WebAssembly component (`lf.component`) carries it
  // in its build, made by module-kit's component build from its sources.
  if (manifestOf(dir).lf?.component !== undefined) {
    execFileSync(process.execPath, [path.join(ROOT, 'packages/module-kit/component/build.mjs'), at], { stdio: 'inherit' });
  }
  assertPublishedEntriesExist(dir);
  process.stdout.write(`built ${manifestOf(dir).name} (${dir}/dist)\n`);
}

const MANIFEST_BACKUP = 'package.json.unpacked';

function stripWorkspaceAliases(dir) {
  const file = path.join(ROOT, dir, 'package.json');
  const backup = path.join(ROOT, dir, MANIFEST_BACKUP);
  if (fs.existsSync(backup)) throw new Error(`${dir}/${MANIFEST_BACKUP} exists: a pack did not finish; run build-packages.cjs --restore ${dir}`);
  const manifest = manifestOf(dir);
  const { devDependencies = {} } = manifest;
  const kept = Object.fromEntries(Object.entries(devDependencies).filter(([, range]) => !String(range).startsWith('workspace:')));
  fs.copyFileSync(file, backup);
  fs.writeFileSync(file, `${JSON.stringify({ ...manifest, devDependencies: kept }, null, 2)}\n`);
}

function restoreManifest(dir) {
  const backup = path.join(ROOT, dir, MANIFEST_BACKUP);
  if (fs.existsSync(backup)) fs.renameSync(backup, path.join(ROOT, dir, 'package.json'));
}

// A test reads PACKAGES by requiring this file, which must not build.
if (require.main === module) {
  const restoring = process.argv[2] === '--restore';
  const only = restoring ? process.argv[3] : process.argv[2];
  if (restoring) {
    restoreManifest(path.relative(ROOT, path.resolve(only)));
    process.exit(0);
  }
  const targets = only === undefined ? PACKAGES : closureOf(path.relative(ROOT, path.resolve(only)));
  if (targets.length === 0) throw new Error(`${only} is not a publishable package`);
  targets.forEach(build);
  if (only !== undefined) stripWorkspaceAliases(path.relative(ROOT, path.resolve(only)));
}

module.exports = { PACKAGES };
