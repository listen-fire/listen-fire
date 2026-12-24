// What `listen-fire modules show` prints of a module from the modules list, before it is installed (the list's entry,
// read over the network) and after (lf.lock and the installed folder, with no network), end to end with the real binary,
// the list in memory and npm against the registry stand in on loopback (node_module_world.ts). Without node 24 and npm
// or openssl, a test skips by name.

import assert from 'node:assert/strict';
import { existsSync, lstatSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import {
  DEP,
  EXTRA,
  LIST_ENTRY,
  NAME,
  PACKAGE,
  PEER,
  SKIP,
  type World,
  cloned,
  facts,
  installed,
  listed,
  lockText,
  loggingNpm,
  publishTop,
  run,
  world,
} from './node_module_world';

/** What the host does not limit, as `add` warns of it and as `modules show` says it. */
const DOES_NOT_LIMIT = [
  'listen-fire does not limit what it does. It can reach any address, read and write any file',
  'your user can, and start other programs.',
  'Before each start, listen-fire checks that this machine recorded installing it in this project folder and that npm\'s',
  'record of the folder names this version and checksum. It does not check the installed files again.',
];

/** The bytes of every file under a folder, links not followed: what the list's check measures. */
function bytesUnder(folder: string): number {
  let total = 0;
  for (const entry of readdirSync(folder, { withFileTypes: true })) {
    const at = join(folder, entry.name);
    total += entry.isDirectory() ? bytesUnder(at) : lstatSync(at).size;
  }
  return total;
}

/** The lines under a "packages" heading, until the first line that is not indented. */
function packageLines(out: string): string[] {
  const lines = out.split('\n');
  const at = lines.findIndex((line) => /^packages \(\d+, the module included\):$/.test(line));
  assert.notEqual(at, -1, out);
  const rest = lines.slice(at + 1);
  const end = rest.findIndex((line) => !line.startsWith('  '));
  return (end === -1 ? rest : rest.slice(0, end)).map((line) => line.trim());
}

const json = (out: string): Record<string, unknown> => JSON.parse(out) as Record<string, unknown>;

async function listedModule(): Promise<{ at: World; integrity: string }> {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  return { at, integrity };
}

test('show before install prints the packages, size, source, revision and kind', { skip: SKIP }, async () => {
  const { at, integrity } = await listedModule();
  const npm = loggingNpm(at);
  const shown = await run(at, ['modules', 'show', NAME], { LF_NPM: npm.npm });
  assert.equal(shown.code, 0, shown.out);
  assert.match(shown.stdout, /^@acme\/doc 1\.0\.0 is a Node module, not a WebAssembly component\.$/m);
  assert.match(shown.stdout, /^ {2}The modules list says: npm will fetch and install up to 2 packages on this machine, as your user[^\n]*: 4 kB on disk\.$/m);
  assert.match(shown.stdout, /^ {2}It runs as a program of its own, on node >=24 \(this machine has v\d+\.\d+\.\d+\)\./m);
  assert.match(shown.stdout, /^ {2}The entry says it is built from "https:\/\/github\.com\/acme\/doc" at abc1234 \(npm's provenance statement\)\.$/m);
  assert.match(shown.stdout, new RegExp(`^ {2}npm runs none of the packages' install scripts\\. The modules list says: 1 of them declares one: ${DEP}@1\\.0\\.0\\.$`, 'm'));
  assert.match(shown.stdout, /^ {2}Its author says it reaches these hosts: doc\.example\. listen-fire does not hold it to that\.$/m);
  assert.ok(shown.stdout.includes(`npm package: ${PACKAGE}@1.0.0, checksum ${integrity} (as the modules list records it)`), shown.stdout);
  assert.match(shown.stdout, /not installed here: listen-fire add @acme\/doc/);
  assert.match(shown.stdout, /listen-fire modules show @acme\/doc --packages lists every package\./);
  assert.deepEqual(npm.commands(), [], 'the entry is read from the list: npm ran');
  assert.ok(!existsSync(join(at.dir, 'lf-modules')) && lockText(at) === undefined, 'nothing was installed');
  assert.ok(!existsSync(at.marker), 'an install script ran');

  const asJson = json((await run(at, ['modules', 'show', NAME, '--json'], { LF_NPM: npm.npm })).stdout);
  assert.deepEqual(
    { ...asJson, doesNotLimit: undefined },
    {
      module: NAME,
      kind: 'node module',
      runs: 'node',
      from: 'the modules list',
      version: '1.0.0',
      installed: false,
      installedAs: null,
      package: PACKAGE,
      start: 'lf-external.yaml',
      integrity,
      engines: '>=24',
      packages: 2,
      installedBytes: 4096,
      installScripts: [`${DEP}@1.0.0`],
      source: 'https://github.com/acme/doc',
      revision: 'abc1234',
      reaches: ['doc.example'],
      anyHost: false,
      reachesAnyHost: null,
      holdsKey: null,
      capabilities: [],
      problem: null,
      doesNotLimit: undefined,
    },
  );

  const packages = await run(at, ['modules', 'show', NAME, '--packages'], { LF_NPM: npm.npm });
  assert.equal(packages.code, 0, packages.out);
  assert.match(packages.stdout, /^packages \(2, the module included\):$/m);
  assert.deepEqual(packageLines(packages.stdout), [`${PACKAGE}@1.0.0`, `${DEP}@1.0.0`]);
  const commands = npm.commands();
  assert.ok(commands.includes('pack') && !commands.some((command) => ['ci', 'install'].includes(command)), `npm ran ${commands.join(', ')}`);
  assert.ok(!existsSync(join(at.dir, 'lf-modules')) && lockText(at) === undefined, 'nothing was installed');
  assert.ok(!existsSync(at.marker), 'an install script ran');
  const withPackages = json((await run(at, ['modules', 'show', NAME, '--packages', '--json'], { LF_NPM: npm.npm })).stdout);
  assert.deepEqual(withPackages.packageList, [{ name: PACKAGE, version: '1.0.0' }, { name: DEP, version: '1.0.0' }]);
});

test('a package list is never printed for a file that differs from the entry', { skip: SKIP }, async () => {
  const { at, integrity } = await listedModule();
  // The entry's integrity names another file than the one the registry serves.
  const other = `sha512-${Buffer.alloc(64, 7).toString('base64')}`;
  listed(at, { '1.0.0': other });
  const differs = await run(at, ['modules', 'show', NAME, '--packages']);
  assert.equal(differs.code, 1, differs.out);
  assert.match(differs.out, /NODE_MODULE_INTEGRITY_MISMATCH|SHA-512 is sha512-/);
  assert.doesNotMatch(differs.stdout, /^packages \(/m, 'a package list printed for a file the entry does not name');
  // The entry's count of packages is not what the shrinkwrap pins.
  at.list.put(NAME, JSON.stringify({ name: NAME, hosts: ['doc.example'], node: { package: PACKAGE, start: 'lf-external.yaml', versions: { '1.0.0': { ...facts(integrity), packages: 5 } } } }));
  const counted = await run(at, ['modules', 'show', NAME, '--packages']);
  assert.equal(counted.code, 1, counted.out);
  assert.match(counted.out, /NODE_MODULE_LISTING_DIFFERS/);
  assert.doesNotMatch(counted.stdout, /^packages \(/m);
});

test("a Node module's lines say listen-fire does not limit it", { skip: SKIP }, async () => {
  const { at } = await listedModule();
  const before = await run(at, ['modules', 'show', NAME]);
  assert.equal(before.code, 0, before.out);
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  const after = await run(at, ['modules', 'show', NAME]);
  assert.equal(after.code, 0, after.out);
  for (const [which, said] of [['before install', before.stdout], ['after install', after.stdout], ['the warning of add', added.stderr]] as const) {
    for (const line of DOES_NOT_LIMIT) assert.ok(said.split('\n').some((printed) => printed.trim() === line), `${which} lacks: ${line}\n${said}`);
    assert.doesNotMatch(said, /\b(secure|safe|isolated|protected|sandbox)/i, `${which} claims a protection`);
  }
  for (const asJson of [json((await run(at, ['modules', 'show', NAME, '--json'])).stdout)]) assert.deepEqual(asJson.doesNotLimit, DOES_NOT_LIMIT);
});

test('show after install reads lf.lock and the installed folder, with no network and no npm', { skip: SKIP }, async () => {
  const { at, integrity } = await listedModule();
  const before = await run(at, ['modules', 'show', NAME, '--packages']);
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  // Neither the list nor npm can be reached.
  const away = { LF_MODULES_LIST: 'http://127.0.0.1:9/list', LF_NPM: join(at.scratch, 'no-npm-here') };
  const after = await run(at, ['modules', 'show', NAME, '--packages'], away);
  assert.equal(after.code, 0, after.out);
  assert.match(after.stdout, /^@acme\/doc 1\.0\.0 is a Node module, not a WebAssembly component\. Installed here: lf-modules\/@acme\/doc\.$/m);
  assert.ok(after.stdout.includes(`npm package: ${PACKAGE}@1.0.0, checksum ${integrity} (lf.lock)`), after.stdout);
  assert.match(after.stdout, /^ {2}Its package says it reaches these hosts: doc\.example\. listen-fire does not hold it to that\.$/m);
  assert.match(after.stdout, /^ {2}The modules list states its source, its revision and any key it holds; lf\.lock does not record them\.$/m);
  assert.deepEqual(packageLines(after.stdout), packageLines(before.stdout), 'the packages differ from the ones listed before install');

  const folder = join(at.dir, 'lf-modules', '@acme', 'doc');
  const shrinkwrap = JSON.parse(readFileSync(join(installed(at, PACKAGE), 'npm-shrinkwrap.json'), 'utf8')) as { packages: Record<string, unknown> };
  const asJson = json((await run(at, ['modules', 'show', NAME, '--json'], away)).stdout);
  assert.equal(asJson.from, 'lf.lock and the installed folder');
  assert.equal(asJson.installed, true);
  assert.equal(asJson.installedAs, NAME);
  assert.equal(asJson.packages, Object.keys(shrinkwrap.packages).length);
  assert.equal(asJson.installedBytes, bytesUnder(join(folder, 'node_modules')));
  assert.deepEqual(asJson.installScripts, [`${DEP}@1.0.0`]);
  assert.equal(asJson.integrity, integrity);
  assert.equal(asJson.source, null);
  assert.equal(asJson.revision, null);
  assert.equal(asJson.engines, '>=24');
  assert.deepEqual(asJson.reaches, ['doc.example']);
  assert.equal(asJson.problem, null);
});

test('a folder that is not the one lf.lock pins shows no facts read from it', { skip: SKIP }, async () => {
  const { at, integrity } = await listedModule();
  const lockBefore = cloned(at, '1.0.0', integrity);
  // lf.lock pins it and no folder is there, as in a fresh clone.
  const clone = await run(at, ['modules', 'show', NAME, '--json']);
  assert.equal(clone.code, 0, clone.out);
  const bare = json(clone.stdout);
  assert.equal(bare.installed, false);
  assert.equal(bare.packages, null);
  assert.equal(bare.installedBytes, null);
  assert.equal(bare.integrity, integrity);
  assert.match(String(bare.problem), /^NODE_MODULE_NOT_INSTALLED_HERE: .*this machine holds no record that listen-fire installed it/);
  const text = await run(at, ['modules', 'show', NAME]);
  assert.match(text.stdout, /Not installed on this machine\./);
  assert.doesNotMatch(text.stdout, /Installed here: /);
  assert.equal(lockText(at), lockBefore, 'show changed lf.lock');

  // Installed, and then npm's record in the folder names another checksum.
  assert.equal((await run(at, ['install', '--yes'])).code, 0);
  const record = join(at.dir, 'lf-modules', '@acme', 'doc', 'node_modules', '.package-lock.json');
  writeFileSync(record, readFileSync(record, 'utf8').replaceAll(integrity, `sha512-${Buffer.alloc(64, 9).toString('base64')}`));
  const changed = await run(at, ['modules', 'show', NAME, '--json']);
  assert.equal(changed.code, 0, changed.out);
  const shown = json(changed.stdout);
  assert.equal(shown.installed, false);
  assert.equal(shown.packages, null);
  assert.equal(shown.installedBytes, null);
  assert.match(String(shown.problem), /names .* with integrity/);
});

test('a folder this machine did not install is not said to be installed here', { skip: SKIP }, async () => {
  const { at } = await listedModule();
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  const folder = join(at.dir, 'lf-modules', '@acme', 'doc');
  const mine = await run(at, ['modules', 'show', NAME]);
  assert.match(mine.stdout, /Installed here: lf-modules\/@acme\/doc\./, 'a folder add installed is installed here');
  const lock = lockText(at);

  // A cloned repository that commits lf-modules/: the folder is whole, and this machine holds no record of installing it.
  rmSync(at.env.LF_INSTALL_RECORDS_DIR as string, { recursive: true });
  const text = await run(at, ['modules', 'show', NAME]);
  assert.equal(text.code, 0, text.out);
  assert.doesNotMatch(text.stdout, /Installed here/);
  assert.doesNotMatch(text.stdout, /read from|Its package says|npm ran none|packages \(/, 'a fact read from the folder was printed');
  assert.match(text.stdout, /^@acme\/doc 1\.0\.0 is a Node module, not a WebAssembly component\. Not installed on this machine\.$/m);
  assert.match(text.stdout, /^ {2}A start of it would be refused \(NODE_MODULE_NOT_INSTALLED_HERE\): @acme\/doc 1\.0\.0 was not started: this machine holds no record that listen-fire installed it in /m);
  assert.match(text.stdout, new RegExp(`^ {2}npm package: ${PACKAGE}@1\\.0\\.0, checksum sha512-[^ ]+ \\(lf\\.lock\\)$`, 'm'));
  const asJson = json((await run(at, ['modules', 'show', NAME, '--json'])).stdout);
  assert.equal(asJson.installed, false);
  assert.equal(asJson.packages, null);
  assert.equal(asJson.installedBytes, null);
  assert.equal(asJson.reaches, null);
  assert.match(String(asJson.problem), /^NODE_MODULE_NOT_INSTALLED_HERE: /);

  // The record is back, and the folder carries a value this machine did not write.
  assert.equal((await run(at, ['install', '--yes'])).code, 0);
  assert.match((await run(at, ['modules', 'show', NAME])).stdout, /Installed here: lf-modules\/@acme\/doc\./);
  writeFileSync(join(folder, '.lf-install'), '0'.repeat(64));
  const other = await run(at, ['modules', 'show', NAME]);
  assert.equal(other.code, 0, other.out);
  assert.doesNotMatch(other.stdout, /Installed here/);
  assert.match(other.stdout, /\(NODE_MODULE_NOT_INSTALLED_HERE\): .*\.lf-install holds another value than this machine's record of the install/);
  assert.equal(lockText(at), lock, 'show changed lf.lock');
});

test('the packages shown after install are the ones npm placed, not the ones its shrinkwrap pins', { skip: SKIP }, async () => {
  const at = await world();
  const other = process.platform === 'win32' ? 'linux' : 'win32';
  // The module, its dependency and an optional package for another system: 3 pinned, 2 placed here.
  const integrity = publishTop(at, '1.0.0', { optional: { [EXTRA]: '1.0.0' }, optionalEntry: { optional: true, os: [other] } });
  at.list.put(NAME, LIST_ENTRY({ '1.0.0': { ...facts(integrity), packages: 3 } }));
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  assert.equal(existsSync(installed(at, EXTRA)), false, `npm placed the package for ${other} here`);

  const text = await run(at, ['modules', 'show', NAME, '--packages']);
  assert.equal(text.code, 0, text.out);
  assert.match(text.stdout, /^ {2}Installed here: 2 packages \(the module included\), [^\n]* on disk, counted from npm's record of what it placed, lf-modules\/@acme\/doc\/node_modules\/\.package-lock\.json\. Its shrinkwrap pins 3, the number the modules list gave: npm leaves out the packages that are not for this system\.$/m);
  assert.doesNotMatch(text.stdout, /read from/);
  assert.deepEqual(packageLines(text.stdout), [`${PACKAGE}@1.0.0`, `${DEP}@1.0.0`]);
  assert.match(text.stdout, /^packages \(2, the module included\):$/m);
  const asJson = json((await run(at, ['modules', 'show', NAME, '--json'])).stdout);
  assert.equal(asJson.packages, 2);
  assert.equal(asJson.installedBytes, bytesUnder(join(at.dir, 'lf-modules', '@acme', 'doc', 'node_modules')));
  assert.equal(asJson.pinnedPackages, 3);

  // Packages added to node_modules after the install are counted, as they are on the disk.
  const added = join(at.dir, 'lf-modules', '@acme', 'doc', 'node_modules', '.package-lock.json');
  const record = JSON.parse(readFileSync(added, 'utf8')) as { packages: Record<string, unknown> };
  record.packages[`node_modules/${PEER}`] = { version: '1.0.0' };
  writeFileSync(added, JSON.stringify(record));
  assert.match((await run(at, ['modules', 'show', NAME])).stdout, /^ {2}Installed here: 3 packages \(the module included\), [^\n]*package-lock\.json\.$/m, 'the count equals the pinned one: nothing more to say');
  record.packages[`node_modules/${EXTRA}`] = { version: '1.0.0' };
  writeFileSync(added, JSON.stringify(record));
  const more = await run(at, ['modules', 'show', NAME]);
  assert.match(more.stdout, /^ {2}Installed here: 4 packages \(the module included\), [^\n]*Its shrinkwrap pins 3, the number the modules list gave: the folder holds more than that\.$/m);
});

test('a WebAssembly component from the list says what the host does for it', { skip: SKIP }, async () => {
  const at = await world();
  at.list.put('@acme/weather', JSON.stringify({ name: '@acme/weather', hosts: ['api.weather.example'], address: 'registry.example/acme/weather', versions: { '1.2.0': `sha256:${'a'.repeat(64)}` } }));
  const npm = loggingNpm(at);
  const shown = await run(at, ['modules', 'show', '@acme/weather'], { LF_NPM: npm.npm });
  assert.equal(shown.code, 0, shown.out);
  assert.ok(
    shown.stdout.includes('@acme/weather 1.2.0 is a WebAssembly component. listen-fire runs it inside its own process and\nsends its web requests only to the hosts it declares (api.weather.example).\n'),
    shown.stdout,
  );
  assert.doesNotMatch(shown.stdout, /does not limit/, 'a component is limited: that line is a Node module\'s');
  assert.match(shown.stdout, /not installed here: listen-fire add @acme\/weather/);
  assert.deepEqual(npm.commands(), []);
  const asJson = json((await run(at, ['modules', 'show', '@acme/weather', '--json'])).stdout);
  assert.equal(asJson.kind, 'WebAssembly component');
  assert.equal(asJson.runs, 'component');
  assert.deepEqual(asJson.reaches, ['api.weather.example']);
  assert.equal(asJson.version, '1.2.0');
  const packages = await run(at, ['modules', 'show', '@acme/weather', '--packages']);
  assert.equal(packages.code, 1, packages.out);
  assert.match(packages.out, /--packages lists the packages of a Node module\. @acme\/weather 1\.2\.0 is a WebAssembly component, which installs none\./);
});

test("a component that reaches any host is not said to reach only the hosts it declares, and its author's reason is quoted", { skip: SKIP }, async () => {
  const at = await world();
  const reason = 'It calls the address each user lends it, "https://their.example". Nothing here is only theirs.';
  at.list.put('@acme/relay', JSON.stringify({ name: '@acme/relay', hosts: ['api.relay.example'], reachesAnyHost: reason, address: 'registry.example/acme/relay', versions: { '1.0.0': `sha256:${'b'.repeat(64)}` } }));
  const shown = await run(at, ['modules', 'show', '@acme/relay']);
  assert.equal(shown.code, 0, shown.out);
  assert.doesNotMatch(shown.stdout, /only to the hosts it declares/);
  assert.ok(
    shown.stdout.includes(
      '@acme/relay 1.0.0 is a WebAssembly component. listen-fire runs it inside its own process and\nlets it send web requests to any host. Its author says why: "It calls the address each user lends it, \\"https://their.example\\". Nothing here is only theirs." It also names: api.relay.example.\n',
    ),
    shown.stdout,
  );
  const asJson = json((await run(at, ['modules', 'show', '@acme/relay', '--json'])).stdout);
  assert.equal(asJson.reachesAnyHost, reason);
});

test('an any host reason of the most the list takes is printed whole, with no ellipsis', { skip: SKIP }, async () => {
  const at = await world();
  const reason = `${'Maps are elsewhere. '.repeat(15)}`.slice(0, 300);
  assert.equal(reason.length, 300);
  at.list.put('@acme/relay', JSON.stringify({ name: '@acme/relay', hosts: ['api.relay.example'], reachesAnyHost: reason, address: 'registry.example/acme/relay', versions: { '1.0.0': `sha256:${'b'.repeat(64)}` } }));
  const shown = await run(at, ['modules', 'show', '@acme/relay']);
  assert.equal(shown.code, 0, shown.out);
  assert.ok(shown.stdout.includes(`Its author says why: "${reason}" It also names`), shown.stdout);
  assert.ok(!shown.stdout.includes('…'), shown.stdout);
});

test('a name the list does not hold is refused as before', { skip: SKIP }, async () => {
  const at = await world();
  const refused = await run(at, ['modules', 'show', '@acme/nope']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /no module "@acme\/nope" is installed here or bundled with this listen-fire; listen-fire modules lists them/);
  const away = await run(at, ['modules', 'show', '@acme/nope'], { LF_MODULES_LIST: 'http://127.0.0.1:9/list' });
  assert.equal(away.code, 1, away.out);
  assert.match(away.out, /no module "@acme\/nope" is installed here or bundled with this listen-fire; listen-fire modules lists them/);
  // The old refusal is whole on its own line; the reason the list could not be asked comes after it.
  assert.match(away.out, /^listen-fire: no module "@acme\/nope" is installed here or bundled with this listen-fire; listen-fire modules lists them$/m);
  assert.match(away.out, /\nThe modules list could not be read at /);
});
