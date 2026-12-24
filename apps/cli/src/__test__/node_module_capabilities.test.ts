// What a Node module may do, as its modules list entry says it, is printed before npm places the package; and once npm
// has placed it, the capabilities its own install entry declares must be the entry's, or the install is refused by
// name and nothing is left. End to end with the real binary, the list in memory and npm against the registry stand in
// on loopback (node_module_world.ts). Without node 24 and npm or openssl, a test skips by name.

import assert from 'node:assert/strict';
import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { NAME, PACKAGE, SKIP, type World, LIST_ENTRY, cloned, escaped, facts, installed, lockEntry, lockOf, lockText, loggingNpm, nothingLeft, publishTop, run, world } from './node_module_world';

const MODELS_LINE = 'It may ask your models role for answers; each call is charged to the run.';

/** The install entry the fake package ships, with `capabilities` when given. */
const installEntry = (capabilities?: string) => `name: doc\nkind: adapter\ncommand: node\nargs: [index.js]\n${capabilities === undefined ? '' : `capabilities: ${capabilities}\n`}`;

/** Publishes 1.0.0 whose install entry declares `declared`, and lists it with `listed` as the entry's capabilities. */
function publishedAndListed(at: World, { declared, listed }: { declared?: string; listed?: unknown }): string {
  const integrity = publishTop(at, '1.0.0', { files: { 'lf-external.yaml': installEntry(declared) } });
  at.list.put(NAME, LIST_ENTRY({ '1.0.0': { ...facts(integrity), ...(listed === undefined ? {} : { capabilities: listed }) } }));
  return integrity;
}

/** This machine recorded no install. */
function noInstallRecord(at: World): void {
  const records = at.env.LF_INSTALL_RECORDS_DIR;
  assert.ok(!existsSync(records) || readdirSync(records).length === 0, `${records} holds ${existsSync(records) ? readdirSync(records).join(', ') : ''}`);
}

const lines = (out: string, line: string) => out.split('\n').filter((each) => each === `  ${line}`).length;

test("the entry's capabilities are printed before npm is asked anything: with no npm the line is there and nothing is placed", { skip: SKIP }, async () => {
  const at = await world();
  publishedAndListed(at, { declared: '[models]', listed: ['models'] });
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: join(at.scratch, 'no-such-npm') });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /\(NODE_MODULE_NPM_MISSING\)/);
  assert.equal(lines(refused.stderr, MODELS_LINE), 1, refused.out);
  assert.ok(refused.out.indexOf(MODELS_LINE) < refused.out.indexOf('NODE_MODULE_NPM_MISSING'), refused.out);
  nothingLeft(at, undefined);
});

test('an entry that names a capability its install entry does not declare is refused by name after npm ran, and nothing is left', { skip: SKIP }, async () => {
  const at = await world();
  publishedAndListed(at, { listed: ['models'] });
  const npm = loggingNpm(at);
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
  assert.equal(refused.code, 1, refused.out);
  assert.equal(lines(refused.stderr, MODELS_LINE), 1, refused.out);
  assert.ok(npm.commands().includes('ci'), `npm ci did not run: ${npm.commands().join(' ')}`);
  assert.match(refused.out, /The modules list says @acme\/doc 1\.0\.0 declares the capability models, and its install entry lf-external\.yaml does not\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_CAPABILITIES_DIFFER\)/);
  nothingLeft(at, undefined);
  noInstallRecord(at);
});

test('an install entry that declares a capability the list entry does not name is refused by name, and nothing is left', { skip: SKIP }, async () => {
  const at = await world();
  publishedAndListed(at, { declared: '[models]' });
  const refused = await run(at, ['add', NAME, '--yes']);
  assert.equal(refused.code, 1, refused.out);
  assert.equal(lines(refused.stderr, MODELS_LINE), 0, 'the entry names no capability, so the warning says none');
  assert.match(refused.out, /@acme\/doc 1\.0\.0 declares the capability models in its install entry lf-external\.yaml, and the modules list does not say so\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_CAPABILITIES_DIFFER\)/);
  nothingLeft(at, undefined);
  noInstallRecord(at);
});

test('an entry and an install entry that agree install, and add and modules show say what it may do, before and after', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishedAndListed(at, { declared: '[models]', listed: ['models'] });
  const npm = loggingNpm(at);
  const before = await run(at, ['modules', 'show', NAME], { LF_NPM: npm.npm });
  assert.equal(before.code, 0, before.out);
  assert.equal(lines(before.stdout, MODELS_LINE), 1, before.out);
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.equal(lines(added.stderr, MODELS_LINE), 1, added.out);
  assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.0.0', integrity));
  const after = await run(at, ['modules', 'show', NAME]);
  assert.equal(after.code, 0, after.out);
  assert.match(after.stdout, new RegExp(`\\n {2}Its install entry says: ${escaped(MODELS_LINE)}\\n`), after.out);
  const asJson = (out: string) => (JSON.parse(out) as { capabilities: unknown }).capabilities;
  assert.deepEqual(asJson((await run(at, ['modules', 'show', NAME, '--json'])).stdout), ['models'], 'from the install entry, after install');
});

test('modules show --json of a listed module gives the capabilities its entry names', { skip: SKIP }, async () => {
  const at = await world();
  publishedAndListed(at, { declared: '[models]', listed: ['models'] });
  const shown = await run(at, ['modules', 'show', NAME, '--json']);
  assert.equal(shown.code, 0, shown.out);
  assert.deepEqual((JSON.parse(shown.stdout) as { capabilities: unknown }).capabilities, ['models']);
});

test('neither naming a capability installs, and nothing says it may ask for a model', { skip: SKIP }, async () => {
  const at = await world();
  publishedAndListed(at, {});
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  assert.ok(!added.out.includes(MODELS_LINE), added.out);
  const shown = await run(at, ['modules', 'show', NAME]);
  assert.equal(shown.code, 0, shown.out);
  assert.ok(!shown.out.includes(MODELS_LINE), shown.out);
});

/** What a Node module is told of each capability other than models: what the tool does for a Node process. */
const NODE_LINES = [
  'It declares module state. listen-fire lends a Node module no state.',
  'It declares that it opens connections. listen-fire does not hold a Node module to the addresses in its settings.',
  'It declares files. listen-fire lends a Node module no files.',
];

test('state, connect and files on a Node entry are printed with what listen-fire does for a Node process, before and after install', { skip: SKIP }, async () => {
  const at = await world();
  publishedAndListed(at, { declared: '[state, connect, files]', listed: ['state', 'connect', 'files'] });
  const before = await run(at, ['modules', 'show', NAME]);
  assert.equal(before.code, 0, before.out);
  const added = await run(at, ['add', NAME, '--yes']);
  assert.equal(added.code, 0, added.out);
  const after = await run(at, ['modules', 'show', NAME]);
  assert.equal(after.code, 0, after.out);
  for (const line of NODE_LINES) {
    assert.equal(lines(before.stdout, line), 1, before.out);
    assert.equal(lines(added.stderr, line), 1, added.out);
    assert.equal(lines(after.stdout, `Its install entry says: ${line}`), 1, after.out);
  }
  const positions = (out: string) => NODE_LINES.map((line) => out.indexOf(line));
  assert.deepEqual([...positions(added.stderr)].sort((a, b) => a - b), positions(added.stderr), 'in the order state, connect, files');
  for (const promise of ['only to addresses you give it', 'keep data of its own between calls', 'the files a step hands it']) assert.ok(!added.out.includes(promise), added.out);
});

/** The install entry is no file listen-fire can read: each case, how its install entry is made, and what it says. */
const UNREADABLE: { what: string; start?: string; entry?: string; says: RegExp }[] = [
  { what: 'missing', start: 'missing.yaml', says: /@acme\/doc 1\.0\.0's install entry missing\.yaml cannot be read \(.+\)\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_START_UNREADABLE\)/ },
  { what: 'not YAML', entry: '{ name: doc, kind: [adapter\n', says: /@acme\/doc 1\.0\.0's install entry lf-external\.yaml is not YAML \(.+\)\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_START_UNREADABLE\)/ },
  { what: 'capabilities not a list', entry: installEntry('models'), says: /@acme\/doc 1\.0\.0's install entry lf-external\.yaml gives a `capabilities` that is not a list of names\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_START_UNREADABLE\)/ },
];

for (const { what, start, entry, says } of UNREADABLE) {
  test(`an install entry listen-fire cannot read (${what}) refuses the install by name, and nothing is left`, { skip: SKIP }, async () => {
    const at = await world();
    const integrity = publishTop(at, '1.0.0', entry === undefined ? {} : { files: { 'lf-external.yaml': entry } });
    at.list.put(NAME, JSON.stringify({ name: NAME, hosts: ['doc.example'], node: { package: PACKAGE, start: start ?? 'lf-external.yaml', versions: { '1.0.0': facts(integrity) } } }));
    const refused = await run(at, ['add', NAME, '--yes']);
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, says);
    nothingLeft(at, undefined);
    noInstallRecord(at);
  });
}

// A guard: npm's tree is checked for links before the install entry is read, so its `capabilities` are never read through one.
test('an install entry that is a link in the placed package is refused before it is read', { skip: SKIP }, async () => {
  const at = await world();
  const outside = join(at.scratch, 'outside.yaml');
  writeFileSync(outside, installEntry('[models]'));
  const integrity = publishTop(at, '1.0.0');
  at.list.put(NAME, JSON.stringify({ name: NAME, hosts: ['doc.example'], node: { package: PACKAGE, start: 'linked.yaml', versions: { '1.0.0': { ...facts(integrity), capabilities: ['models'] } } } }));
  const linked = `require("fs").symlinkSync(${JSON.stringify(outside)}, ${JSON.stringify(join('node_modules', PACKAGE, 'linked.yaml'))})`;
  const npm = loggingNpm(at, linked);
  const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /npm placed node_modules\/@lf-test\/doc-module\/linked\.yaml as a link to \S+outside\.yaml, which is not a command link inside node_modules\. Nothing from it ran\. Nothing was added\. \(NODE_MODULE_TREE_DIFFERS\)/);
  nothingLeft(at, undefined);
  noInstallRecord(at);
});

test('install from lf.lock, its frozen form and update print the lines before npm runs and refuse a mismatch', { skip: SKIP }, async () => {
  for (const args of [['install', '--yes'], ['install', '--frozen', '--yes']]) {
    const at = await world();
    const integrity = publishedAndListed(at, { listed: ['models'] });
    const lock = cloned(at, '1.0.0', integrity);
    const refused = await run(at, args, { LF_NPM: join(at.scratch, 'no-such-npm') });
    assert.equal(refused.code, 1, refused.out);
    assert.equal(lines(refused.stderr, MODELS_LINE), 1, `${args.join(' ')}: ${refused.out}`);
    assert.match(refused.out, /\(NODE_MODULE_NPM_MISSING\)/);
    const differs = await run(at, args);
    assert.equal(differs.code, 1, differs.out);
    assert.equal(lines(differs.stderr, MODELS_LINE), 1, differs.out);
    assert.match(differs.out, /The modules list says @acme\/doc 1\.0\.0 declares the capability models, and its install entry lf-external\.yaml does not\. Nothing from it ran\. .*\(NODE_MODULE_CAPABILITIES_DIFFER\)/);
    nothingLeft(at, lock);
    noInstallRecord(at);
  }
  const at = await world();
  const first = publishTop(at, '1.0.0');
  at.list.put(NAME, LIST_ENTRY({ '1.0.0': facts(first) }));
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  const lock = lockText(at);
  const newer = publishTop(at, '1.7.0');
  at.list.put(NAME, LIST_ENTRY({ '1.0.0': facts(first), '1.7.0': { ...facts(newer), capabilities: ['models'] } }));
  const missing = await run(at, ['update', '--yes'], { LF_NPM: join(at.scratch, 'no-such-npm') });
  assert.equal(missing.code, 1, missing.out);
  assert.equal(lines(missing.stderr, MODELS_LINE), 1, missing.out);
  assert.match(missing.out, /\(NODE_MODULE_NPM_MISSING\)/);
  const differs = await run(at, ['update', '--yes']);
  assert.equal(differs.code, 1, differs.out);
  assert.equal(lines(differs.stderr, MODELS_LINE), 1, differs.out);
  assert.match(differs.out, /The modules list says @acme\/doc 1\.7\.0 declares the capability models, and its install entry lf-external\.yaml does not\. Nothing from it ran\. .*\(NODE_MODULE_CAPABILITIES_DIFFER\)/);
  assert.equal(lockText(at), lock);
  assert.equal(JSON.parse(readFileSync(join(installed(at, PACKAGE), 'package.json'), 'utf8')).version, '1.0.0');
});

test('an entry that names a capability this listen-fire does not lend, or whose capabilities are not names, is refused when the list is read', { skip: SKIP }, async () => {
  const at = await world();
  const npm = loggingNpm(at);
  const cases: [unknown, RegExp][] = [
    [['models', 'bogus'], /its "capabilities" for 1\.0\.0 names "bogus", which this listen-fire does not lend \(it lends: state, connect, models, files\)/],
    ['models', /its "capabilities" for 1\.0\.0 is not a list of names/],
  ];
  for (const [listed, says] of cases) {
    publishedAndListed(at, { declared: '[models]', listed });
    const refused = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, says);
    assert.match(refused.out, /\(MODULES_LIST_ENTRY_INVALID\)/);
    assert.deepEqual(npm.commands(), [], 'npm is not asked anything');
    nothingLeft(at, undefined);
  }
});
