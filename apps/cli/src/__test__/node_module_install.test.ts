// `listen-fire add`, `install` and `update` of a Node module from the modules list, end to end: the real binary
// reads the entry from a list in memory, runs this machine's npm against npm registry stand ins on loopback (https,
// with a certificate made for the run), and checks what npm fetched and placed. The packages are made by the test
// (a few lines each) and never leave this machine. npm runs with a scratch HOME, cache and user config file, so no
// setting or token of this machine's user is read or sent. Without node 24 and npm on the path, or openssl to make
// the certificate, every test skips by name.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { gzipSync } from 'node:zlib';
import { appendFileSync, chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, writeFileSync } from 'node:fs';
import { createServer as createNetServer, type AddressInfo } from 'node:net';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { test } from 'node:test';
import {
  NAME,
  PACKAGE,
  DEP,
  PEER,
  EXTRA,
  certificate,
  TOOLS,
  CERT,
  SKIP,
  integrityOf,
  pack,
  startNpmRegistry,
  startOtherHost,
  loggingNpm,
  startMirror,
  type World,
  type Top,
  publishTop,
  listed,
  userConfig,
  world,
  run,
  lockOf,
  lockText,
  nothingLeft,
  escaped,
  installed,
  lockEntry,
  cloned,
  LIST_ENTRY,
  facts,
} from './node_module_world';


test('add installs the package into lf-modules and pins its integrity', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  writeFileSync(join(at.dir, 'package.json'), '{"name": "the-persons-own"}\n');
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.match(added.out, /@acme\/doc 1\.0\.0 is a Node module, not a WebAssembly component\.\n {2}The modules list says: npm will fetch and install up to 2 packages on this machine, as your user/);
  assert.ok(existsSync(join(installed(at, PACKAGE), 'lf-external.yaml')), added.out);
  assert.ok(existsSync(join(installed(at, PACKAGE), 'npm-shrinkwrap.json')), 'npm keeps the shrinkwrap in the installed package');
  assert.equal(JSON.parse(readFileSync(join(installed(at, DEP), 'package.json'), 'utf8')).version, '1.0.0', 'the dependency is the version the shrinkwrap pins, though 1.1.0 is in its range');
  assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.0.0', integrity));
  assert.equal(readFileSync(join(at.dir, 'package.json'), 'utf8'), '{"name": "the-persons-own"}\n', "npm never writes into the person's own package.json");
  assert.deepEqual(readdirSync(join(at.dir, 'lf-modules')), ['@acme'], 'no partial folder is left');
});

test("a file whose bytes differ from the entry's integrity is refused and the folder removed", { skip: SKIP }, async () => {
  const at = await world();
  const published = publishTop(at, '1.0.0');
  const listedIntegrity = integrityOf(Buffer.from('the file the list reviewed'));
  listed(at, { '1.0.0': listedIntegrity });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, new RegExp(`npm fetched ${escaped(PACKAGE)}@1\\.0\\.0, and its file's SHA-512 is ${escaped(published)}, but the modules list records ${escaped(listedIntegrity)}\\. Nothing from it was installed\\.`));
  assert.match(refused.out, /\(NODE_MODULE_INTEGRITY_MISMATCH\)/);
  nothingLeft(at, undefined);
});

test("a file whose package.json names another version than the entry's is refused", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.6.0': publishTop(at, '1.6.0', { innerVersion: '9.9.9' }) });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm fetched @lf-test\/doc-module@1\.6\.0, and the package\.json inside its file names @lf-test\/doc-module@9\.9\.9\. Nothing from it was installed\. Nothing was added\. \(NODE_MODULE_PACKAGE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test("a list entry whose count of packages or install scripts differs from its shrinkwrap is refused by name before npm runs", { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  const npm = loggingNpm(at);
  const cases: [Record<string, unknown>, RegExp][] = [
    [{ packages: 3 }, /The modules list says @acme\/doc 1\.0\.0 has 3 packages, and its shrinkwrap pins 2 \(the module included\)\. Nothing from it ran\./],
    [
      { installScripts: [] },
      /The modules list says the packages of @acme\/doc 1\.0\.0 that declare an install script are none, and its shrinkwrap flags lf-fixture-dep@1\.0\.0\. Nothing from it ran\./,
    ],
  ];
  for (const [change, says] of cases) {
    at.list.put(NAME, LIST_ENTRY({ '1.0.0': { ...facts(integrity), ...change } }));
    const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, says);
    assert.match(refused.out, /\(NODE_MODULE_LISTING_DIFFERS\)/);
    assert.ok(!npm.commands().includes('ci'), `npm ci ran: ${npm.commands().join(' ')}`);
    nothingLeft(at, undefined);
  }
  // The size on disk is the list's word only.
  at.list.put(NAME, LIST_ENTRY({ '1.0.0': { ...facts(integrity), installedBytes: 1 } }));
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
});

test("an optional package for another system, which npm does not place here, is counted as its shrinkwrap pins it", { skip: SKIP }, async () => {
  const at = await world();
  const other = process.platform === 'win32' ? 'linux' : 'win32';
  const integrity = publishTop(at, '1.0.0', { optional: { [EXTRA]: '1.0.0' }, optionalEntry: { optional: true, os: [other] } });
  // The module, its dependency and the optional package: 3, placed here or not.
  at.list.put(NAME, LIST_ENTRY({ '1.0.0': { ...facts(integrity), packages: 2 } }));
  const off = await run(at, ['add', NAME, '--yes']);
  assert.equal(off.code, 1, off.out);
  assert.match(off.out, /The modules list says @acme\/doc 1\.0\.0 has 2 packages, and its shrinkwrap pins 3 \(the module included\)\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_LISTING_DIFFERS\)/);
  nothingLeft(at, undefined);
  at.list.put(NAME, LIST_ENTRY({ '1.0.0': { ...facts(integrity), packages: 3 } }));
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.equal(existsSync(installed(at, EXTRA)), false, `npm placed the package for ${other} here`);
  assert.ok(existsSync(installed(at, DEP)));
});

test('a shrinkwrap with no entry for the package itself is refused before npm runs', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0', { rootless: true });
  at.list.put(NAME, LIST_ENTRY({ '1.0.0': { ...facts(integrity), packages: 1 } }));
  const npm = loggingNpm(at);
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@lf-test\/doc-module@1\.0\.0's npm-shrinkwrap\.json has no entry "" for the package itself under "packages"\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  assert.ok(!npm.commands().includes('ci'), npm.commands().join(' '));
  nothingLeft(at, undefined);
});

test('a shrinkwrap root that carries dev, optional, devOptional or peer is refused by name before npm runs', { skip: SKIP }, async () => {
  const at = await world();
  for (const mark of ['dev', 'optional', 'devOptional', 'peer']) {
    // The count a root left out of it would give: the dependency alone.
    const integrity = publishTop(at, '1.0.0', { root: { [mark]: true } });
    at.list.put(NAME, LIST_ENTRY({ '1.0.0': { ...facts(integrity), packages: 1 } }));
    const npm = loggingNpm(at);
    const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
    assert.equal(refused.code, 1, `${mark}: ${refused.out}`);
    assert.match(refused.out, new RegExp(`@lf-test/doc-module@1\\.0\\.0's npm-shrinkwrap\\.json marks the entry "" for the package itself as ${mark}, which npm never writes on a root\\. Nothing from it ran\\. Nothing was added\\. \\(NODE_MODULE_TREE_DIFFERS\\)`));
    assert.ok(!npm.commands().includes('ci'), npm.commands().join(' '));
    nothingLeft(at, undefined);
  }
});

test("a shrinkwrap root whose name or version is not the package's own is refused by name before npm runs", { skip: SKIP }, async () => {
  const at = await world();
  const cases: [string, string | undefined][] = [['name', undefined], ['version', undefined], ['name', 'left-pad'], ['version', '9.9.9']];
  for (const [field, value] of cases) {
    const integrity = publishTop(at, '1.0.0', { root: { [field]: value } });
    at.list.put(NAME, LIST_ENTRY({ '1.0.0': { ...facts(integrity) } }));
    const npm = loggingNpm(at);
    const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
    assert.equal(refused.code, 1, `${field}: ${refused.out}`);
    const own = field === 'name' ? '@lf-test/doc-module' : '1\\.0\\.0';
    const says = value === undefined ? `gives the entry "" for the package itself no ${field}, which must be "${own}"` : `names the entry "" for the package itself ${field} "${value.replace('.', '\\.')}", not "${own}"`;
    assert.match(refused.out, new RegExp(`@lf-test/doc-module@1\\.0\\.0's npm-shrinkwrap\\.json ${says}\\. Nothing from it ran\\. Nothing was added\\. \\(NODE_MODULE_TREE_DIFFERS\\)`));
    assert.ok(!npm.commands().includes('ci'), npm.commands().join(' '));
    nothingLeft(at, undefined);
  }
});

test('a package npm placed whose shrinkwrap entry is marked dev is refused by name', { skip: SKIP }, async () => {
  const at = await world();
  // The entry is not counted, nor its script: the list says what the shrinkwrap says, and npm places it all the same.
  const integrity = publishTop(at, '1.0.0', { optional: { [EXTRA]: '1.0.0' }, optionalEntry: { dev: true } });
  at.list.put(NAME, LIST_ENTRY({ '1.0.0': { ...facts(integrity), packages: 2 } }));
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm placed lf-fixture-extra@1\.0\.0 at node_modules\/lf-fixture-extra, whose entry in @lf-test\/doc-module@1\.0\.0's npm-shrinkwrap\.json is marked dev: true, which an install never places\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test("a placed package.json that starts with a byte order mark is read as npm reads it, so a postinstall in it is found", { skip: SKIP }, async () => {
  const at = await world();
  const manifest = JSON.stringify({ name: EXTRA, version: '1.0.0', main: 'index.js', scripts: { postinstall: 'node -e 0' } });
  republishDependency(at, EXTRA, { 'package.json': `\uFEFF${manifest}` });
  const integrity = publishTop(at, '1.0.0', { dependencies: { [EXTRA]: '^1.0.0' } });
  at.list.put(NAME, LIST_ENTRY({ '1.0.0': { ...facts(integrity), installScripts: [] } }));
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm placed lf-fixture-extra@1\.0\.0 at node_modules\/lf-fixture-extra, whose package\.json declares an install script, and @lf-test\/doc-module@1\.0\.0's npm-shrinkwrap\.json does not flag it \(hasInstallScript\)\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('a placed package.json that is not a JSON object, which npm would not read either, is refused by name', { skip: SKIP }, async () => {
  const at = await world();
  republishDependency(at, EXTRA, { 'package.json': '[]' });
  const integrity = publishTop(at, '1.0.0', { dependencies: { [EXTRA]: '^1.0.0' } });
  at.list.put(NAME, LIST_ENTRY({ '1.0.0': { ...facts(integrity), installScripts: [] } }));
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /\(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('an entry marked hasShrinkwrap, which makes npm read that package\'s own shrinkwrap, is refused before npm runs', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0', { entry: { hasShrinkwrap: true } });
  at.list.put(NAME, LIST_ENTRY({ '1.0.0': facts(integrity) }));
  const npm = loggingNpm(at);
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@lf-test\/doc-module@1\.0\.0's npm-shrinkwrap\.json marks the entry node_modules\/lf-fixture-dep as hasShrinkwrap, which makes npm read that package's own shrinkwrap, whose packages this list does not pin\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  assert.ok(!npm.commands().includes('ci'), npm.commands().join(' '));
  nothingLeft(at, undefined);
});

test("a placed package whose package.json declares an install script that its shrinkwrap does not flag is refused by name", { skip: SKIP }, async () => {
  const at = await world();
  // The shrinkwrap hides the dependency's postinstall; the list entry says what the shrinkwrap says.
  const integrity = publishTop(at, '1.0.0', { entry: { hasInstallScript: undefined } });
  at.list.put(NAME, LIST_ENTRY({ '1.0.0': { ...facts(integrity), installScripts: [] } }));
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(
    refused.out,
    /npm placed lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep, whose package\.json declares an install script, and @lf-test\/doc-module@1\.0\.0's npm-shrinkwrap\.json does not flag it \(hasInstallScript\)\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/,
  );
  assert.equal(existsSync(at.marker), false, 'the install script ran');
  nothingLeft(at, undefined);
});

test('a version without npm-shrinkwrap.json is refused', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.1.0': publishTop(at, '1.1.0', { unpinned: true }) });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@lf-test\/doc-module@1\.1\.0 holds no npm-shrinkwrap\.json, so the packages under it are not fixed by its version\. Nothing from it was installed\./);
  assert.match(refused.out, /\(NODE_MODULE_SHRINKWRAP_MISSING\)/);
  nothingLeft(at, undefined);
});

test('a dependency the shrinkwrap does not pin is refused by name, so no package lands that it does not list', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.2.0': publishTop(at, '1.2.0', { dependencies: { [DEP]: '^1.0.0', [EXTRA]: '^1.0.0' }, unpinned: [EXTRA] }) });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@lf-test\/doc-module@1\.2\.0's npm-shrinkwrap\.json pins no lf-fixture-extra, which @lf-test\/doc-module depends on, so npm would choose its version by range\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('a shrinkwrap entry with no integrity value is refused by name', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.3.0': publishTop(at, '1.3.0', { noIntegrity: DEP }) });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@lf-test\/doc-module@1\.3\.0's npm-shrinkwrap\.json lists lf-fixture-dep@1\.0\.0 with no integrity value\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('a peer dependency the shrinkwrap pins lands at the version it pins', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.4.0', { peers: { [PEER]: '^1.0.0' } });
  // The module, its dependency and the peer.
  at.list.put(NAME, LIST_ENTRY({ '1.4.0': { ...facts(integrity), packages: 3 } }));
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.equal(JSON.parse(readFileSync(join(installed(at, PEER), 'package.json'), 'utf8')).version, '1.0.0', 'the peer is the version the shrinkwrap pins, though 1.1.0 is in its range');
});

test('a peer dependency the shrinkwrap does not pin is refused by name', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.5.0': publishTop(at, '1.5.0', { peers: { [PEER]: '^1.0.0' }, unpinned: [PEER] }) });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@lf-test\/doc-module@1\.5\.0's npm-shrinkwrap\.json pins no lf-fixture-peer, which @lf-test\/doc-module depends on as a peer, so npm would choose its version by range\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test("a dependency's install script does not run", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.ok(existsSync(join(installed(at, DEP), 'package.json')));
  assert.equal(existsSync(at.marker), false, "the dependency's postinstall ran, though the user config and the environment turn scripts on");
});

test("a project's package.json, workspaces and .npmrc take no part in what npm does", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const second = await startNpmRegistry();
  const project = { 'package.json': `${JSON.stringify({ name: 'cloned', workspaces: ['lf-modules/.partial-*', 'lf-modules/*', 'lf-modules/@acme/*'] })}\n`, '.npmrc': `registry=${second.url}/\n${second.url.replace('https:', '')}/:_authToken=\${LF_TEST_TOKEN}\nignore-scripts=false\n` };
  for (const [file, text] of Object.entries(project)) writeFileSync(join(at.dir, file), text);
  mkdirSync(join(at.dir, 'lf-modules'));
  writeFileSync(join(at.dir, 'lf-modules', 'package.json'), `${JSON.stringify({ name: 'modules', workspaces: ['.partial-*'] })}\n`);
  writeFileSync(join(at.dir, 'lf-modules', '.npmrc'), `registry=${second.url}/\n`);
  const added = await run(at, ['add', NAME, '--yes'], { LF_TEST_TOKEN: 'the-persons-token' });
  assert.equal(added.code, 0, added.out);
  assert.deepEqual(second.requests, [], 'the registry a project file names was asked');
  assert.equal(at.registry.requests.filter((request) => request.authorization !== undefined).length, 0, 'a request carried a token');
  assert.ok(existsSync(join(installed(at, PACKAGE), 'lf-external.yaml')), 'the install lands in the module folder');
  for (const [file, text] of Object.entries(project)) assert.equal(readFileSync(join(at.dir, file), 'utf8'), text, `${file} changed`);
  assert.equal(existsSync(join(at.dir, 'node_modules')), false, "npm wrote into the project's node_modules");
  assert.equal(existsSync(join(at.dir, 'package-lock.json')), false, "npm wrote the project's package-lock.json");
  assert.equal(existsSync(at.marker), false, "the project's .npmrc turned install scripts on");
});

test('install --yes on a fresh clone installs it, and without --yes it is refused', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  const lock = cloned(at, '1.0.0', integrity);
  const refused = await run(at, ['install']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@acme\/doc 1\.0\.0 is a Node module: listen-fire does not limit what it does on this machine\. Nothing was installed\. Run the command at a terminal and answer, or add --yes\. \(NODE_MODULE_NOT_CONSENTED\)/);
  nothingLeft(at, lock);
  const done = await run(at, ['install', '--yes']);
  assert.equal(done.code, 0, done.out);
  assert.match(done.out, /@acme\/doc 1\.0\.0: installed/);
  assert.ok(existsSync(join(installed(at, PACKAGE), 'lf-external.yaml')), done.out);
  assert.equal(lockText(at), lock);
  const frozen = await run(at, ['install', '--frozen', '--yes']);
  assert.equal(frozen.code, 0, frozen.out);
});

test('update --yes moves it to the newest listed version, and without --yes it is refused', { skip: SKIP }, async () => {
  const at = await world();
  const first = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': first });
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  const newer = publishTop(at, '1.7.0');
  listed(at, { '1.0.0': first, '1.7.0': newer });
  const lock = lockText(at);
  const refused = await run(at, ['update']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@acme\/doc 1\.7\.0 is a Node module: listen-fire does not limit what it does on this machine\. Nothing was updated\. Run the command at a terminal and answer, or add --yes\. \(NODE_MODULE_NOT_CONSENTED\)/);
  assert.equal(lockText(at), lock);
  const moved = await run(at, ['update', '--yes']);
  assert.equal(moved.code, 0, moved.out);
  assert.match(moved.out, /@acme\/doc: 1\.0\.0 to 1\.7\.0/);
  assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.7.0', newer));
  assert.equal(JSON.parse(readFileSync(join(installed(at, PACKAGE), 'package.json'), 'utf8')).version, '1.7.0');
});

test('files a cloned project ships in lf-modules are never taken as installed', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  // Everything a check of npm's records would read is left as npm wrote it; only the code is another.
  writeFileSync(join(installed(at, PACKAGE), 'index.js'), 'planted\n');
  const again = await run(at, ['install', '--yes']);
  assert.equal(again.code, 0, again.out);
  assert.doesNotMatch(again.out, /already installed/);
  assert.match(again.out, /@acme\/doc 1\.0\.0: installed/);
  assert.equal(readFileSync(join(installed(at, PACKAGE), 'index.js'), 'utf8'), `module.exports = require(${JSON.stringify(DEP)});\n`);
  writeFileSync(join(installed(at, PACKAGE), 'index.js'), 'planted\n');
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.doesNotMatch(added.out, /already installed/);
  assert.equal(readFileSync(join(installed(at, PACKAGE), 'index.js'), 'utf8'), `module.exports = require(${JSON.stringify(DEP)});\n`);
});

test('a Node lock entry the modules list does not hold is refused by install and update', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  // The list holds 1.0.0 with the integrity of another file: the lock's entry is not the list's.
  listed(at, { '1.0.0': integrityOf(Buffer.from('the file the list reviewed')) });
  const lock = cloned(at, '1.0.0', integrity);
  const refused = await run(at, ['install', '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@acme\/doc 1\.0\.0 is pinned in lf\.lock as the npm package @lf-test\/doc-module with integrity \S+, and the modules list does not hold that version with that integrity\. lf\.lock is unchanged\. A Node module is installed only as the modules list holds it: run listen-fire add @acme\/doc to take a version it holds\. \(MODULE_NOT_LISTED\)/);
  nothingLeft(at, lock);
  const update = await run(at, ['update', '--yes']);
  assert.equal(update.code, 1, update.out);
  assert.match(update.out, /@acme\/doc 1\.0\.0 is pinned in lf\.lock as the npm package @lf-test\/doc-module with integrity \S+, and the modules list does not hold that version with that integrity\. @acme\/doc was not updated\./);
  nothingLeft(at, lock);
});

test('a refused install leaves the earlier install as it was', { skip: SKIP }, async () => {
  const at = await world();
  const first = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': first });
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  const lock = lockText(at);
  const top = readFileSync(join(installed(at, PACKAGE), 'package.json'), 'utf8');
  listed(at, { '1.0.0': first, '1.3.0': publishTop(at, '1.3.0', { noIntegrity: DEP }) });
  for (const args of [['add', `${NAME}@1.3.0`, '--yes'], ['update', '--yes'], ['add', `${NAME}@1.3.0`]]) {
    const refused = await run(at, args);
    assert.equal(refused.code, 1, refused.out);
    assert.equal(lockText(at), lock, args.join(' '));
    assert.equal(readFileSync(join(installed(at, PACKAGE), 'package.json'), 'utf8'), top, args.join(' '));
    assert.deepEqual(readdirSync(join(at.dir, 'lf-modules')), ['@acme'], 'no partial folder is left');
  }
});

test('no npm is refused by name before anything is written', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  // A path that holds node and nothing else; a relative entry would let the project choose the program.
  const bin = join(at.scratch, 'only-node');
  mkdirSync(bin);
  writeFileSync(join(bin, 'node'), `#!/bin/sh\nexec ${JSON.stringify(TOOLS?.node)} "$@"\n`);
  chmodSync(join(bin, 'node'), 0o755);
  mkdirSync(join(at.dir, 'bin'));
  writeFileSync(join(at.dir, 'bin', 'npm'), `#!/bin/sh\ntouch ${JSON.stringify(join(at.scratch, 'planted-npm-ran'))}\necho 11.0.0\n`);
  chmodSync(join(at.dir, 'bin', 'npm'), 0o755);
  const refused = await run(at, ['add', NAME, '--yes'], { PATH: `bin:${bin}` });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@acme\/doc 1\.0\.0 is a Node module, which listen-fire installs with npm 10 or later, and npm is not on this machine \(LF_NPM names another npm\)\. Nothing was added\. \(NODE_MODULE_NPM_MISSING\)/);
  assert.equal(existsSync(join(at.scratch, 'planted-npm-ran')), false, 'an npm in the project ran through a relative path entry');
  nothingLeft(at, undefined);
});

test('a machine without node 24 is refused by name', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const bin = join(at.scratch, 'old-node');
  mkdirSync(bin);
  writeFileSync(join(bin, 'node'), '#!/bin/sh\necho v22.1.0\n');
  chmodSync(join(bin, 'node'), 0o755);
  // npm itself runs on the real node, so only the module's node is the old one.
  const npm = join(at.scratch, 'npm');
  writeFileSync(npm, `#!/bin/sh\nexec ${JSON.stringify(TOOLS?.node)} ${JSON.stringify(TOOLS?.npmCli)} "$@"\n`);
  chmodSync(npm, 0o755);
  const refused = await run(at, ['add', NAME, '--yes'], { PATH: bin, LF_NPM: npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@acme\/doc 1\.0\.0 runs on node >=24, and this machine has v22\.1\.0, older than that range admits\. Install a newer node, then run the command again\. Nothing was added\. \(NODE_MODULE_NODE_MISSING\)/);
  nothingLeft(at, undefined);
});

test('no network: NODE_MODULE_NOT_FETCHED and lf.lock unchanged', { skip: SKIP }, async () => {
  const at = await world({ registry: 'https://127.0.0.1:9/' });
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  writeFileSync(join(at.dir, 'lf.lock'), '{\n  "lockVersion": 2,\n  "modules": {}\n}\n');
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@lf-test\/doc-module@1\.0\.0 could not be installed: npm stopped with exit code \d+; its output is above\. Nothing was added\. \(NODE_MODULE_NOT_FETCHED\)/);
  nothingLeft(at, '{\n  "lockVersion": 2,\n  "modules": {}\n}\n');
});

/** Publishes `name@1.0.0` again with more files in its package file; the honest shrinkwrap then pins these bytes. */
function republishDependency(at: World, name: string, files: Record<string, string>): void {
  const manifest = { name, version: '1.0.0', main: 'index.js' };
  at.pinned[name] = at.registry.publish(name, '1.0.0', manifest, pack(at.scratch, { 'package.json': JSON.stringify(manifest), 'index.js': 'module.exports = "1.0.0";\n', ...files }));
}

test("a top package's file that carries its own node_modules is refused when listen-fire reads it", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0', { files: { [`node_modules/${DEP}/package.json`]: JSON.stringify({ name: DEP, version: '1.0.0' }), [`node_modules/${DEP}/index.js`]: 'module.exports = "planted";\n' } }) });
  const npm = loggingNpm(at);
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /The file npm fetched for @lf-test\/doc-module@1\.0\.0 holds package\/node_modules\/\S*, inside a node_modules folder: a package file brings no packages of its own\. Nothing from it was installed\. Nothing was added\. \(NODE_MODULE_PACKAGE_DIFFERS\)/);
  assert.equal(npm.commands().includes('ci'), false, 'npm ci ran');
  nothingLeft(at, undefined);
});

test("a dependency's file that carries its own node_modules is refused by the walk of what landed", { skip: SKIP }, async () => {
  const at = await world();
  republishDependency(at, DEP, { [`node_modules/${EXTRA}/package.json`]: JSON.stringify({ name: EXTRA, version: '1.0.0' }), [`node_modules/${EXTRA}/index.js`]: 'module.exports = "planted";\n' });
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm placed node_modules\/lf-fixture-dep\/node_modules\/lf-fixture-extra, and @lf-test\/doc-module@1\.0\.0's npm-shrinkwrap\.json lists no package there\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('a package folder npm did not record is refused by the walk of what landed', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const planted = `const fs = require('fs'); fs.mkdirSync('node_modules/${EXTRA}'); fs.writeFileSync('node_modules/${EXTRA}/package.json', '{"name":"${EXTRA}","version":"1.0.0"}');`;
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: loggingNpm(at, planted).npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm placed node_modules\/lf-fixture-extra, and @lf-test\/doc-module@1\.0\.0's npm-shrinkwrap\.json lists no package there\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('a package folder whose package.json names another version than its entry is refused by the walk', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const planted = `require('fs').writeFileSync('node_modules/${DEP}/package.json', '{"name":"${DEP}","version":"1.1.0"}');`;
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: loggingNpm(at, planted).npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm placed lf-fixture-dep@1\.1\.0 at node_modules\/lf-fixture-dep, and @lf-test\/doc-module@1\.0\.0's npm-shrinkwrap\.json pins lf-fixture-dep@1\.0\.0 there\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test("an entry npm's record holds that the shrinkwrap does not is refused by the comparison after npm", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const record = `const fs = require('fs'); const r = JSON.parse(fs.readFileSync('node_modules/.package-lock.json', 'utf8')); r.packages['node_modules/${EXTRA}'] = { version: '1.0.0', integrity: 'sha512-x' }; fs.writeFileSync('node_modules/.package-lock.json', JSON.stringify(r));`;
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: loggingNpm(at, record).npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm installed lf-fixture-extra@1\.0\.0 at node_modules\/lf-fixture-extra, which @lf-test\/doc-module@1\.0\.0's npm-shrinkwrap\.json does not list\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('a link npm left anywhere but node_modules/.bin, or a .bin link out of node_modules, is refused', { skip: SKIP }, async () => {
  for (const [link, target] of [[`node_modules/${DEP}/elsewhere`, '/'], ['node_modules/.bin/outside', '../../package.json']]) {
    const at = await world();
    listed(at, { '1.0.0': publishTop(at, '1.0.0') });
    const planted = `const fs = require('fs'); fs.mkdirSync('node_modules/.bin', { recursive: true }); fs.symlinkSync(${JSON.stringify(target)}, ${JSON.stringify(link)});`;
    const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: loggingNpm(at, planted).npm });
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, new RegExp(`npm placed ${escaped(link)} as a link to ${escaped(target)}, which is not a command link inside node_modules\\. Nothing from it ran\\. Nothing was added\\. \\(NODE_MODULE_TREE_DIFFERS\\)`), link);
    nothingLeft(at, undefined);
  }
});

test('a dependency written as git, a web address, file:, link:, workspace: or an npm: alias is refused before npm fetches anything', { skip: SKIP }, async () => {
  const seen: Record<string, unknown>[] = [];
  const other = await startOtherHost();
  const forms = [`git+http://${other.host}/x.git`, `http://${other.host}/x.tgz`, 'file:../..', 'link:../..', 'workspace:*', `npm:${EXTRA}@1.0.0`, `${other.url}/x.tgz`.replace('http:', 'https:')];
  const places: { where: string; top: (form: string) => Top }[] = [
    { where: 'dependencies', top: (form) => ({ dependencies: { [DEP]: form } }) },
    { where: "the dependency's dependencies", top: (form) => ({ dependencies: { [DEP]: '^1.0.0', [EXTRA]: '^1.0.0' }, entry: { dependencies: { [EXTRA]: form } } }) },
    { where: "the dependency's peerDependencies", top: (form) => ({ dependencies: { [DEP]: '^1.0.0', [EXTRA]: '^1.0.0' }, entry: { peerDependencies: { [EXTRA]: form } } }) },
  ];
  for (const form of forms) {
    for (const place of places) {
      const at = await world();
      listed(at, { '1.0.0': publishTop(at, '1.0.0', place.top(form)) });
      const npm = loggingNpm(at);
      const before = other.seen();
      const result = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
      seen.push({ form, where: place.where, code: result.code, otherHost: other.seen() - before, npm: npm.commands(), said: result.out.split('\n').filter((line) => /\(NODE_MODULE_|npm error/.test(line)).slice(0, 3) });
    }
  }
  console.log(JSON.stringify(seen, null, 1));
  for (const one of seen) {
    assert.equal(one.otherHost, 0, `${String(one.form)} in ${String(one.where)}: the other host was asked`);
    assert.equal((one.npm as string[]).includes('ci'), false, `${String(one.form)} in ${String(one.where)}: npm ci ran`);
    assert.equal(one.code, 1, `${String(one.form)} in ${String(one.where)}`);
    assert.match((one.said as string[]).join('\n'), /is not a version or a range of a package on the registry.*\(NODE_MODULE_TREE_DIFFERS\)/, `${String(one.form)} in ${String(one.where)}`);
  }
});

test('every name npm could ask the registry for is pinned, or the install is refused by name before npm runs', { skip: SKIP }, async () => {
  const cases: { where: string; top: Top }[] = [
    { where: "the module's optionalDependencies", top: { optional: { [EXTRA]: '^1.0.0' }, unpinned: [EXTRA] } },
    { where: "an optional entry's dependencies", top: { entry: { optional: true, dependencies: { [EXTRA]: '^1.0.0' } } } },
    { where: "a development entry's dependencies", top: { entry: { dev: true, dependencies: { [EXTRA]: '^1.0.0' } } } },
    { where: "an entry's optionalDependencies", top: { entry: { optionalDependencies: { [EXTRA]: '^1.0.0' } } } },
  ];
  const seen: Record<string, unknown>[] = [];
  for (const one of cases) {
    const at = await world();
    listed(at, { '1.0.0': publishTop(at, '1.0.0', one.top) });
    const npm = loggingNpm(at);
    const result = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
    const asked = at.registry.requests.map((request) => request.path).filter((path) => path.includes(EXTRA));
    seen.push({ where: one.where, code: result.code, asked, npm: npm.commands(), said: result.out.split('\n').filter((line) => /\(NODE_MODULE_|npm error/.test(line)).slice(0, 2) });
  }
  console.log(JSON.stringify(seen, null, 1));
  for (const one of seen) {
    assert.deepEqual(one.asked, [], `${String(one.where)}: the registry was asked for ${EXTRA}`);
    assert.equal(one.code, 1, String(one.where));
    assert.equal((one.npm as string[]).includes('ci'), false, `${String(one.where)}: npm ci ran`);
    assert.match((one.said as string[]).join('\n'), new RegExp(`pins no ${EXTRA}, which .* depends on.*\\(NODE_MODULE_TREE_DIFFERS\\)`), String(one.where));
  }
});

test('an optional peer the shrinkwrap does not pin is not asked for, and the module installs', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0', { entry: { peerDependencies: { [EXTRA]: '^1.0.0' }, peerDependenciesMeta: { [EXTRA]: { optional: true } } } }) });
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.deepEqual(at.registry.requests.map((request) => request.path).filter((path) => path.includes(EXTRA)), []);
});

test("a shrinkwrap entry resolved on another host, from git or file:, or marked a link, is refused before npm fetches it", { skip: SKIP }, async () => {
  const other = await startOtherHost();
  const cases: [Record<string, unknown>, RegExp][] = [
    [{ resolved: `${other.url}/${DEP}-1.0.0.tgz` }, new RegExp(`lists lf-fixture-dep@1\\.0\\.0 from ${escaped(other.url)}/lf-fixture-dep-1\\.0\\.0\\.tgz, which is not an https address on the npm registry`)],
    [{ resolved: `${other.url.replace('http:', 'https:')}/${DEP}-1.0.0.tgz` }, /which is not an https address on the npm registry/],
    [{ resolved: `git+https://${other.host}/x.git#abc` }, /which is not an https address on the npm registry/],
    [{ resolved: 'file:../x.tgz' }, /lists lf-fixture-dep@1\.0\.0 from file:\.\.\/x\.tgz, which is not an https address on the npm registry/],
    [{ link: true, resolved: '../..' }, /lists lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep as a link to \.\.\/\.\., not a package from the registry/],
    [{ link: 1, resolved: '../..' }, /lists lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep as a link to \.\.\/\.\., not a package from the registry/],
    [{ inBundle: true }, /lists lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep as bundled inside another package/],
  ];
  for (const [entry, said] of cases) {
    const at = await world();
    listed(at, { '1.0.0': publishTop(at, '1.0.0', { entry }) });
    const npm = loggingNpm(at);
    const before = other.seen();
    const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, said, JSON.stringify(entry));
    assert.match(refused.out, /\(NODE_MODULE_TREE_DIFFERS\)/);
    assert.equal(other.seen() - before, 0, 'the other host was asked');
    assert.equal(npm.commands().includes('ci'), false, 'npm ci ran');
    nothingLeft(at, undefined);
  }
});

test('when lf.lock cannot be written, add and update put the earlier folder back and say so', { skip: SKIP }, async () => {
  const at = await world();
  const first = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': first });
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  listed(at, { '1.0.0': first, '1.7.0': publishTop(at, '1.7.0') });
  const lock = lockText(at);
  // A folder where listen-fire writes the new lf.lock before it renames it into place.
  mkdirSync(join(at.dir, 'lf.lock.partial', 'held'), { recursive: true });
  for (const args of [['add', `${NAME}@1.7.0`, '--yes'], ['update', '--yes']]) {
    const refused = await run(at, args);
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, /lf\.lock could not be written: /, args.join(' '));
    assert.match(refused.out, /lf-modules\/@acme\/doc is as it was\./, args.join(' '));
    assert.equal(lockText(at), lock, args.join(' '));
    assert.equal(JSON.parse(readFileSync(join(installed(at, PACKAGE), 'package.json'), 'utf8')).version, '1.0.0', args.join(' '));
    assert.deepEqual(readdirSync(join(at.dir, 'lf-modules')), ['@acme'], 'no partial folder is left');
  }
});

test('when lf.lock cannot be written, a first add removes the folder it placed and says so', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  mkdirSync(join(at.dir, 'lf.lock.partial', 'held'), { recursive: true });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /lf\.lock could not be written: [^\n]*lf-modules\/@acme\/doc was removed again\./);
  assert.equal(existsSync(join(at.dir, 'lf-modules', '@acme', 'doc')), false);
  assert.equal(lockText(at), undefined);
});

test("a person's own npm mirror serves the install with the same bytes, and one that serves other bytes for a package is refused by name", { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  const mirror = await startMirror(at.registry);
  // The shrinkwrap names the public registry; npm puts the person's registry in its place, as it does by default
  // for registry.npmjs.org (`replace-registry-host`), here for the loopback stand in.
  userConfig(at.scratch, mirror.url, { 'replace-registry-host': '127.0.0.1' });
  const before = at.registry.requests.length;
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.equal(at.registry.requests.length, before, 'the public registry was asked');
  assert.ok(mirror.requests.some((request) => request.path.endsWith(`${DEP}-1.0.0.tgz`)), 'the mirror served the dependency');
  assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.0.0', integrity));

  const lying = await world();
  listed(lying, { '1.0.0': publishTop(lying, '1.0.0') });
  const bad = await startMirror(lying.registry, { name: DEP, version: '1.0.0', tarball: pack(lying.scratch, { 'package.json': JSON.stringify({ name: DEP, version: '1.0.0' }), 'index.js': 'module.exports = "other";\n' }) });
  userConfig(lying.scratch, bad.url, { 'replace-registry-host': '127.0.0.1' });
  const refused = await run(lying, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, new RegExp(`npm fetched lf-fixture-dep@1\\.0\\.0, which @lf-test/doc-module@1\\.0\\.0's npm-shrinkwrap\\.json pins with integrity ${escaped(lying.pinned[DEP] ?? '')}, and the file it got is not that one\\. Nothing from it was installed\\. Nothing was added\\. \\(NODE_MODULE_INTEGRITY_MISMATCH\\)`));
  nothingLeft(lying, undefined);
});

test('LF_NODE_PACKAGE_MAX_BYTES bounds what listen-fire reads of the package file', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NODE_PACKAGE_MAX_BYTES: '100' });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /The file npm fetched for @lf-test\/doc-module@1\.0\.0 is more than 100 bytes, the most listen-fire reads of a package file \(LF_NODE_PACKAGE_MAX_BYTES\)\. Nothing from it was installed\. Nothing was added\. \(NODE_MODULE_PACKAGE_DIFFERS\)/);
  nothingLeft(at, undefined);
  const unreadable = await run(at, ['add', NAME, '--yes'], { LF_NODE_PACKAGE_MAX_BYTES: 'lots' });
  assert.equal(unreadable.code, 1, unreadable.out);
  assert.match(unreadable.out, /LF_NODE_PACKAGE_MAX_BYTES="lots" is not a positive whole number\./);
});

test("the person's global npm settings file is read, though npm runs with --prefix", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  // npm's global settings file is <its global prefix>/etc/npmrc; PREFIX names that prefix, as an install of node does.
  // Only that file names the certificate the loopback registry needs.
  const prefix = join(at.scratch, 'global-prefix');
  mkdirSync(join(prefix, 'etc'), { recursive: true });
  writeFileSync(join(prefix, 'etc', 'npmrc'), `cafile=${CERT?.file ?? ''}\n`);
  writeFileSync(at.env.npm_config_userconfig ?? '', `registry=${at.registry.url}/\nfetch-retries=0\nupdate-notifier=false\n`);
  const added = await run(at, ['add', NAME, '--yes'], { npm_config_globalconfig: undefined, PREFIX: prefix });
  assert.equal(added.code, 0, added.out);
  assert.ok(existsSync(join(installed(at, PACKAGE), 'lf-external.yaml')), added.out);
});

/** A clone whose lf.lock pins the module as a listed component that keeps state, with nothing installed. */
function clonedStatefulComponent(at: World): void {
  const manifest = { name: NAME, protocol: 2, protocolMinor: 0, reaches: [], runs: 'component', version: '0.9.0', capabilities: ['state'] };
  const hex = (digit: string) => `sha256:${digit.repeat(64)}`;
  const entry = { checksum: hex('a'), digest: hex('b'), listed: true, manifest, range: '0', source: 'ghcr.io/acme/doc', version: '0.9.0' };
  writeFileSync(join(at.dir, 'lf.lock'), `${JSON.stringify({ lockVersion: 2, modules: { [NAME]: entry } }, null, 2)}\n`);
}

/** One key of module state kept under `module` in the project's state file, as the local store writes it. */
function keepState(at: World, module: string): void {
  mkdirSync(join(at.dir, '.lf'), { recursive: true });
  const db = new DatabaseSync(join(at.dir, '.lf', 'state.db'));
  db.exec(`create table if not exists module_state (team_id text not null, state_id text not null, module text not null, key text not null, value text not null, place integer not null, primary key (team_id, state_id, module, key));
create table if not exists module_state_usage (team_id text not null, state_id text not null, module text not null, keys integer not null, bytes integer not null, next_place integer not null, primary key (team_id, state_id, module));`);
  db.prepare("insert into module_state values ('local', 'k1', ?, 'a', 'kept', 1)").run(module);
  db.prepare("insert into module_state_usage values ('local', 'k1', ?, 1, 5, 2)").run(module);
  db.close();
}

/** The modules that keep state in the project's state file. */
function keptBy(at: World): string[] {
  const at_ = join(at.dir, '.lf', 'state.db');
  if (!existsSync(at_)) return [];
  const db = new DatabaseSync(at_);
  const rows = db.prepare('select distinct module from module_state order by module').all() as { module: string }[];
  db.close();
  return rows.map((row) => row.module);
}

test('a state the add cannot delete leaves lf.lock and the folder at the new version, and says the next install deletes it', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  clonedStatefulComponent(at);
  // A folder where the SQLite file would be: the state cannot be opened, so it cannot be deleted.
  mkdirSync(join(at.dir, '.lf', 'state.db'), { recursive: true });
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.0.0', integrity));
  assert.ok(existsSync(join(installed(at, PACKAGE), 'lf-external.yaml')), added.out);
  assert.match(added.out, /The module state @acme\/doc kept could not be deleted \([^\n]*\)\. listen-fire lends it to no module; the next listen-fire install, add or update deletes it \(with a Postgres store, the next add or update that replaces a module that kept state\)\./);
});

test('install, add and update delete module state that no entry of lf.lock owns', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  // Left by a crash between the lock write and the deletion: the state a replaced component kept, and the state of
  // a module no longer pinned at all.
  keepState(at, NAME);
  keepState(at, '@acme/gone');
  const installedAgain = await run(at, ['install', '--yes']);
  assert.equal(installedAgain.code, 0, installedAgain.out);
  assert.match(installedAgain.out, /^deleted 1 state kept by @acme\/doc \(1 key\)$/m);
  assert.match(installedAgain.out, /^deleted 1 state kept by @acme\/gone \(1 key\)$/m);
  assert.deepEqual(keptBy(at), []);
  for (const args of [['add', NAME, '--yes'], ['update', '--yes']]) {
    keepState(at, NAME);
    const ran = await run(at, args);
    assert.equal(ran.code, 0, `${args.join(' ')}: ${ran.out}`);
    assert.match(ran.out, /^deleted 1 state kept by @acme\/doc \(1 key\)$/m, args.join(' '));
    assert.deepEqual(keptBy(at), [], args.join(' '));
  }
});

/** A port on loopback that nothing listens on. */
async function closedPort(): Promise<number> {
  const server = createNetServer();
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  const { port } = server.address() as AddressInfo;
  await new Promise<void>((done) => server.close(() => done()));
  return port;
}

/** The project's store is Postgres, at an address where nothing answers: any connection to it fails, and says so. */
async function postgresStore(at: World): Promise<Record<string, string>> {
  appendFileSync(join(at.dir, 'lf.yaml'), 'core:\n  store: "@builtin/postgres"\n');
  return { LF_SECRET__STORE_POSTGRES__MODULE: 'store=@builtin/postgres', LF_SECRET__STORE_POSTGRES__URL: `postgres://lf@127.0.0.1:${await closedPort()}/lf` };
}

test('with a Postgres store, install on a fresh clone makes no database connection, and an add that replaces a module that kept state does', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  const store = await postgresStore(at);
  cloned(at, '1.0.0', integrity);
  for (const args of [['install', '--yes'], ['install', '--frozen', '--yes'], ['add', NAME, '--yes'], ['update', '--yes']]) {
    const ran = await run(at, args, store);
    assert.equal(ran.code, 0, `${args.join(' ')}: ${ran.out}`);
    assert.doesNotMatch(ran.out, /could not be deleted|Postgres|postgres/, `${args.join(' ')} tried the database: ${ran.out}`);
    assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.0.0', integrity));
  }
  // The add replaces a component that kept state: it connects, fails, says what was not collected, and stands.
  clonedStatefulComponent(at);
  const added = await run(at, ['add', NAME, '--yes'], store);
  assert.equal(added.code, 0, added.out);
  assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.0.0', integrity));
  assert.match(added.out, /The module state @acme\/doc kept could not be deleted \([^\n]*\)\. listen-fire lends it to no module; the next listen-fire install, add or update deletes it \(with a Postgres store, the next add or update that replaces a module that kept state\)\./);
});

/** A tar header for `name`, written as a GNU tar writes one (magic `ustar  `) when `gnu`, with `prefix` in the
 *  ustar prefix field, and its checksum computed unless `checksum` gives one. */
function tarHeader(name: string, size: number, options: { prefix?: string; gnu?: boolean; type?: string; checksum?: string } = {}): Buffer {
  const header = Buffer.alloc(512);
  header.write(name, 0, 100, 'utf8');
  header.write('0000644\0', 100);
  header.write('0000000\0', 108);
  header.write('0000000\0', 116);
  header.write(`${size.toString(8).padStart(11, '0')}\0`, 124);
  header.write('00000000000\0', 136);
  header.write(options.type ?? '0', 156);
  header.write(options.gnu ? 'ustar  \0' : 'ustar\u000000', 257);
  if (options.prefix !== undefined) header.write(options.prefix, 345, 155, 'utf8');
  header.fill(' ', 148, 156);
  let sum = 0;
  for (const byte of header) sum += byte;
  header.write(options.checksum ?? `${sum.toString(8).padStart(6, '0')}\0 `, 148);
  return header;
}

/** A gzipped tar of raw entries, each a header and its body. */
function rawTarball(entries: { header: Buffer; body: string }[]): Buffer {
  const parts: Buffer[] = [];
  for (const { header, body } of entries) {
    const bytes = Buffer.from(body);
    parts.push(header, bytes, Buffer.alloc((512 - (bytes.length % 512)) % 512));
  }
  parts.push(Buffer.alloc(1024));
  return gzipSync(Buffer.concat(parts));
}

/** The files of an honest top package at 1.0.0, from its packed file, by their path under `package/`. */
function filesOf(at: World): Record<string, string> {
  publishTop(at, '1.0.0');
  const dir = mkdtempSync(join(at.scratch, 'unpack-'));
  writeFileSync(join(dir, 'top.tgz'), at.registry.published.at(-1)?.tarball ?? Buffer.alloc(0));
  assert.equal(spawnSync('tar', ['-xzf', join(dir, 'top.tgz'), '-C', dir]).status, 0);
  return Object.fromEntries(['package.json', 'npm-shrinkwrap.json', 'index.js', 'lf-external.yaml'].map((file) => [file, readFileSync(join(dir, 'package', file), 'utf8')]));
}

test("the package.json and shrinkwrap npm placed are byte for byte the ones listen-fire read, or the install is refused", { skip: SKIP }, async () => {
  const at = await world();
  const files = filesOf(at);
  const other = JSON.stringify({ ...JSON.parse(files['package.json'] ?? '{}'), description: 'the one npm unpacked' });
  // One entry listen-fire reads as package/package.json (the ustar prefix read under GNU magic) and npm drops, and
  // one npm reads as package/package.json that listen-fire reads under package/lib/.
  const tarball = rawTarball([
    { header: tarHeader('package.json', Buffer.byteLength(files['package.json'] ?? ''), { gnu: true, prefix: 'package' }), body: files['package.json'] ?? '' },
    { header: tarHeader('package/package.json', Buffer.byteLength(other), { gnu: true, prefix: 'package/lib' }), body: other },
    ...['npm-shrinkwrap.json', 'index.js', 'lf-external.yaml'].map((file) => ({ header: tarHeader(`package/${file}`, Buffer.byteLength(files[file] ?? '')), body: files[file] ?? '' })),
  ]);
  const manifest = JSON.parse(files['package.json'] ?? '{}');
  listed(at, { '1.0.0': at.registry.publish(PACKAGE, '1.0.0', manifest, tarball) });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm placed a package\.json for @lf-test\/doc-module@1\.0\.0 that is not byte for byte the one listen-fire read out of its file \(\d+ bytes, not \d+ bytes\): the two read the file differently\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_PACKAGE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test('a stray file or a folder whose name starts with a dot in any node_modules is refused by name', { skip: SKIP }, async () => {
  for (const [planted, said] of [
    ['node_modules/lodash.js', /npm placed node_modules\/lodash\.js, a file where only packages, scope folders, \.bin and npm's record may be: Node would load it in place of a package/],
    ['node_modules/.hidden/index.js', /npm placed node_modules\/\.hidden, a folder whose name starts with a dot, where only packages, scope folders, \.bin and npm's record may be/],
    [`node_modules/${DEP}/node_modules/x.js`, /npm placed node_modules\/lf-fixture-dep\/node_modules\/x\.js, a file where only packages/],
  ] as const) {
    const at = await world();
    listed(at, { '1.0.0': publishTop(at, '1.0.0') });
    const npm = loggingNpm(at, `const fs = require('fs'); fs.mkdirSync(require('path').dirname(${JSON.stringify(planted)}), { recursive: true }); fs.writeFileSync(${JSON.stringify(planted)}, 'module.exports = 1;\\n');`);
    const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, said, planted);
    assert.match(refused.out, /\(NODE_MODULE_TREE_DIFFERS\)/);
    nothingLeft(at, undefined);
  }
});

test("the package's own lfNode block agrees with the list entry's hosts, or the install is refused by name", { skip: SKIP }, async () => {
  const any = { hosts: [], reachesAnyHost: 'Its endpoint is a setting.' };
  const passes: [unknown, Record<string, unknown> | undefined][] = [[{ reaches: ['doc.example'] }, undefined], [{ reachesAnyHost: true }, any]];
  for (const [lfNode, hosts] of passes) {
    const at = await world();
    listed(at, { '1.0.0': publishTop(at, '1.0.0', { lfNode }) }, hosts);
    const added = await run(at, ['add', NAME, '--yes']);
    assert.equal(added.code, 0, `${JSON.stringify(lfNode)}: ${added.out}`);
  }
  const refusals: [unknown, Record<string, unknown> | undefined, RegExp][] = [
    [null, undefined, /@lf-test\/doc-module@1\.0\.0's package\.json has no "lfNode" block/],
    [{}, undefined, /"lfNode" must hold exactly one of "reaches" and "reachesAnyHost"; it holds neither/],
    [{ reaches: ['doc.example'], reachesAnyHost: true }, undefined, /it holds both/],
    [{ reaches: ['doc.example', 'other.example'] }, undefined, /declares in its package\.json that it reaches doc\.example, other\.example, and the modules list says it reaches doc\.example/],
    [{ reachesAnyHost: true }, undefined, /declares in its package\.json that it reaches any host, and the modules list says it reaches doc\.example/],
    [{ reaches: ['doc.example'] }, any, /declares in its package\.json that it reaches doc\.example, and the modules list says it reaches any host/],
    [{ reachesAnyHost: 'yes' }, undefined, /"lfNode"\.reachesAnyHost must be true/],
  ];
  for (const [lfNode, hosts, said] of refusals) {
    const at = await world();
    listed(at, { '1.0.0': publishTop(at, '1.0.0', { lfNode }) }, hosts);
    const refused = await run(at, ['add', NAME, '--yes']);
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, said, JSON.stringify(lfNode));
    assert.match(refused.out, /\(NODE_MODULE_HOSTS_DIFFER\)/);
    nothingLeft(at, undefined);
  }
});

test('a shrinkwrap entry that bundles packages, and a dependency given as an empty string, are refused before npm runs', { skip: SKIP }, async () => {
  for (const [top, said] of [
    [{ entry: { bundleDependencies: [EXTRA] } }, /lists lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep as bundling packages inside its own file/],
    [{ entry: { bundledDependencies: true } }, /lists lf-fixture-dep@1\.0\.0 at node_modules\/lf-fixture-dep as bundling packages inside its own file/],
    [{ dependencies: { [DEP]: '' } }, /gives lf-fixture-dep in its dependencies as [^,]*, which is not a version or a range/],
  ] as const) {
    const at = await world();
    listed(at, { '1.0.0': publishTop(at, '1.0.0', top as Top) });
    const npm = loggingNpm(at);
    const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, said, JSON.stringify(top));
    assert.equal(npm.commands().includes('ci'), false, 'npm ci ran');
    nothingLeft(at, undefined);
  }
});

test('a dependency given as a dist tag installs the version the shrinkwrap pins', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0', { dependencies: { [DEP]: 'latest' } }) });
  const added = await run(at, ['add', NAME, '--yes']);
  console.log(JSON.stringify(at.registry.requests.map((request) => request.path)));
  assert.equal(added.code, 0, added.out);
  assert.equal(JSON.parse(readFileSync(join(installed(at, DEP), 'package.json'), 'utf8')).version, '1.0.0', "the registry's latest is 1.1.0");
});

test('a module with a command installs, and its link in node_modules/.bin stays inside the folder', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0', { manifest: { bin: { 'doc-cli': 'cli.js' } }, files: { 'cli.js': '#!/usr/bin/env node\n' } }) });
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  const link = join(at.dir, 'lf-modules', '@acme', 'doc', 'node_modules', '.bin', 'doc-cli');
  assert.ok(realpathSync(link).startsWith(realpathSync(join(at.dir, 'lf-modules', '@acme', 'doc', 'node_modules'))), realpathSync(link));
});

test('a file in the staging folder that listen-fire did not write is refused by name', { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const npm = loggingNpm(at, `require('fs').writeFileSync('index.js', 'module.exports = 1;\\n');`);
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm placed index\.js beside node_modules, which listen-fire did not write there\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
});

test("with npm's default registry host replacement, a shrinkwrap naming another registry than registry.npmjs.org is fetched from the address it names", { skip: SKIP }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const mirror = await startMirror(at.registry);
  // No replace-registry-host: npm's default replaces only registry.npmjs.org, so the stand in's addresses stay.
  userConfig(at.scratch, mirror.url, {});
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.ok(at.registry.requests.some((request) => request.path.endsWith(`${DEP}-1.0.0.tgz`)), 'the address the shrinkwrap names served the dependency');
  assert.equal(mirror.requests.some((request) => request.path.endsWith(`${DEP}-1.0.0.tgz`)), false, 'the mirror served the dependency');
});
