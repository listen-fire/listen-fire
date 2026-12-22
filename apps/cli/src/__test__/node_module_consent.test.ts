// The warning and the consent before `listen-fire add`, `install` and `update` install a Node module, end to end with
// the real binary, the list in memory and npm against the registry stand in on loopback (node_module_world.ts). A
// terminal is a pseudo terminal made by python. Without node 24 and npm, openssl or python3, a test skips by name.

import assert from 'node:assert/strict';
import { chmodSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { startFakeRegistry } from './fake_registry';
import {
  NAME,
  NO_PYTHON,
  PACKAGE,
  SKIP,
  TOOLS,
  type World,
  cloned,
  closing,
  facts,
  installed,
  listed,
  lockEntry,
  lockOf,
  lockText,
  loggingNpm,
  nothingLeft,
  onATerminal,
  publishTop,
  run,
  world,
} from './node_module_world';

const SKIP_TERMINAL = SKIP || NO_PYTHON;

const WARNING = /@acme\/doc (\d+\.\d+\.\d+) is a Node module, not a WebAssembly component\.\n {2}The modules list says: npm will fetch and install up to 2 packages on this machine, as your user[^\n]*: 4 kB on disk\.\n {2}It runs as a program of its own, on node >=24 \(this machine has v\d+\.\d+\.\d+\)\. npm 10 or later installs it\.\n {2}listen-fire does not limit what it does\. It can reach any address, read and write any file\n {2}your user can, and start other programs\.\n {2}Before each start, listen-fire checks that this machine recorded installing it in this project folder and that npm's\n {2}record of the folder names this version and checksum\. It does not check the installed files again\.\n {2}Its author says it reaches these hosts: doc\.example\. listen-fire does not hold it to that\.\n {2}The entry says it is built from "https:\/\/github\.com\/acme\/doc" at abc1234 \(npm's provenance statement\)\.\n {2}npm runs none of the packages' install scripts\. The modules list says: 1 of them declares one: lf-fixture-dep@1\.0\.0\.\n {2}Before anything from it runs, listen-fire checks that npm placed exactly the packages its shrinkwrap pins, each with the checksum it pins\.\n {2}It checks the list's count of packages and its install scripts against the shrinkwrap, not the size on disk\.\n {2}listen-fire modules show @acme\/doc --packages lists every package\.\n/;

const warnings = (out: string): string[] => [...out.matchAll(new RegExp(WARNING.source, 'g'))].map((found) => found[1] ?? '');

/** An npm that notes the time each command starts (by the clock this test reads) and then runs this machine's npm. */
function timedNpm(at: World): { npm: string; started: () => { command: string; at: number }[] } {
  const dir = mkdtempSync(join(at.scratch, 'timed-npm-'));
  const log = join(dir, 'log');
  writeFileSync(log, '');
  const npm = join(dir, 'npm');
  const node = JSON.stringify(TOOLS?.node);
  writeFileSync(npm, `#!/bin/sh\n${node} -e 'require("fs").appendFileSync(process.argv[1], process.argv[2] + " " + Date.now() + "\\n")' ${JSON.stringify(log)} "$1"\nexec ${node} ${JSON.stringify(TOOLS?.npmCli)} "$@"\n`);
  chmodSync(npm, 0o755);
  const started = () =>
    readFileSync(log, 'utf8')
      .split('\n')
      .filter((line) => line !== '')
      .map((line) => ({ command: line.split(' ')[0] ?? '', at: Number(line.split(' ')[1]) }));
  return { npm, started };
}

test('with --yes the warning is printed and the module is added', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  const npm = timedNpm(at);
  const added = await run(at, ['add', NAME, '--yes'], { LF_NPM: npm.npm });
  assert.equal(added.code, 0, added.out);
  assert.deepEqual(warnings(added.stderr), ['1.0.0'], `the warning, once, on the error stream: ${added.stderr}`);
  assert.doesNotMatch(added.stdout, /is a Node module/, 'the warning is on the error stream only');
  assert.doesNotMatch(added.out, /Add it\?/, '--yes asks nothing');
  const first = npm.started()[0];
  assert.ok(first !== undefined && added.firstErrAt !== undefined, added.out);
  assert.equal(first.command, '--version', 'the first npm command is npm --version');
  assert.ok(added.firstErrAt < first.at, 'the warning was printed before the first npm command started');
  assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.0.0', integrity));
  assert.ok(existsSync(join(installed(at, PACKAGE), 'lf-external.yaml')));
});

test('with no terminal and no --yes it is refused with NODE_MODULE_NOT_CONSENTED and npm never runs', { skip: SKIP }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  const npm = loggingNpm(at);
  // Piped input of y is no answer: only a terminal, or --yes, is.
  for (const input of [undefined, 'y\n']) {
    const refused = await run(at, ['add', NAME], { LF_NPM: npm.npm }, input);
    assert.equal(refused.code, 1, refused.out);
    assert.deepEqual(warnings(refused.stderr), ['1.0.0'], refused.out);
    assert.match(refused.stderr, /@acme\/doc 1\.0\.0 is a Node module: listen-fire does not limit what it does on this machine\. Nothing was added\. Run the command at a terminal and answer, or add --yes\. \(NODE_MODULE_NOT_CONSENTED\)/);
    assert.deepEqual(npm.commands(), [], 'npm ran');
    nothingLeft(at, undefined);
  }
  const lock = cloned(at, '1.0.0', integrity);
  for (const args of [['install'], ['install', '--frozen']]) {
    const refused = await run(at, args, { LF_NPM: npm.npm }, 'y\n');
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, /@acme\/doc 1\.0\.0 is a Node module: listen-fire does not limit what it does on this machine\. Nothing was installed\. Run the command at a terminal and answer, or add --yes\. \(NODE_MODULE_NOT_CONSENTED\)/);
    assert.deepEqual(npm.commands(), [], 'npm ran');
    nothingLeft(at, lock);
  }
});

test('at a terminal y adds it and anything else adds nothing', { skip: SKIP_TERMINAL }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  for (const answer of ['n', '', 'sure']) {
    const declined = await onATerminal(at, ['add', NAME], /Add it\? \[y\/N\]/, [answer]);
    assert.equal(declined.code, 1, declined.out);
    assert.equal(declined.asked, 1, declined.out);
    assert.match(declined.out, /Add it\? \[y\/N\][^\n]*\nNothing was added\./);
    nothingLeft(at, undefined);
  }
  const added = await onATerminal(at, ['add', NAME], /Add it\? \[y\/N\]/, ['y']);
  assert.equal(added.code, 0, added.out);
  assert.deepEqual(warnings(added.out), ['1.0.0'], added.out);
  assert.ok(added.out.search(WARNING) < added.out.indexOf('Add it? [y/N]'), `the warning comes before the question: ${added.out}`);
  assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.0.0', integrity));
});

test('with the ordinary output sent elsewhere, the question still comes below the warning', { skip: SKIP_TERMINAL }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const added = await onATerminal(at, ['add', NAME], /Add it\? \[y\/N\]/, ['y'], { outDiscarded: true });
  assert.equal(added.code, 0, added.out);
  assert.equal(added.asked, 1, added.out);
  assert.ok(added.out.search(WARNING) !== -1 && added.out.search(WARNING) < added.out.indexOf('Add it? [y/N]'), added.out);
});

test('at a terminal with the error stream sent elsewhere, nothing is asked: it is refused and npm never runs', { skip: SKIP_TERMINAL }, async () => {
  const at = await world();
  listed(at, { '1.0.0': publishTop(at, '1.0.0') });
  const npm = loggingNpm(at);
  const errors = join(at.scratch, 'errors.txt');
  // The question goes to the error stream, which is a file here, so the helper never sees it and types no y. Without the fix the tool waits for an answer
  // that never comes until the helper stops it, and the exit code is not 1.
  const refused = await onATerminal(at, ['add', NAME], /Add it\? \[y\/N\]/, ['y'], { errTo: errors, env: { LF_NPM: npm.npm } });
  const written = readFileSync(errors, 'utf8');
  assert.equal(refused.code, 1, `${refused.out}${written}`);
  assert.equal(refused.asked, 0, refused.out);
  assert.deepEqual(warnings(written), ['1.0.0'], `the warning is still written to the error stream: ${written}`);
  assert.doesNotMatch(written, /Add it\?/, written);
  assert.match(
    written,
    /@acme\/doc 1\.0\.0 is a Node module: listen-fire does not limit what it does on this machine\. Nothing was added\. Its warning could not be shown: the error stream, where the warning and the question are written, is not a terminal\. Run the command with the error stream at the terminal and answer, or add --yes, which consents\. \(NODE_MODULE_NOT_CONSENTED\)/,
  );
  assert.deepEqual(npm.commands(), [], 'npm ran');
  nothingLeft(at, undefined);
  // --yes consents, and the warning still goes to the error stream wherever it goes.
  const yes = await onATerminal(at, ['add', NAME, '--yes'], /Add it\? \[y\/N\]/, [], { errTo: errors, env: { LF_NPM: npm.npm } });
  const withYes = readFileSync(errors, 'utf8');
  assert.equal(yes.code, 0, `${yes.out}${withYes}`);
  assert.deepEqual(warnings(withYes), ['1.0.0'], withYes);
  assert.ok(npm.commands().includes('ci'), npm.commands().join(' '));
});

test('update to a new Node version asks again', { skip: SKIP_TERMINAL }, async () => {
  const at = await world();
  const first = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': first });
  assert.equal((await run(at, ['add', NAME, '--yes'])).code, 0);
  const newer = publishTop(at, '1.7.0');
  listed(at, { '1.0.0': first, '1.7.0': newer });
  const lock = lockText(at);
  const declined = await onATerminal(at, ['update'], /Install it\? \[y\/N\]/, ['n']);
  assert.equal(declined.code, 1, declined.out);
  assert.deepEqual(warnings(declined.out), ['1.7.0'], declined.out);
  assert.match(declined.out, /Nothing was updated\./);
  assert.equal(lockText(at), lock);
  const moved = await onATerminal(at, ['update'], /Install it\? \[y\/N\]/, ['y']);
  assert.equal(moved.code, 0, moved.out);
  assert.equal(moved.asked, 1, moved.out);
  assert.match(moved.out, /@acme\/doc: 1\.0\.0 to 1\.7\.0/);
  assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.7.0', newer));
  const newest = await onATerminal(at, ['update'], /Install it\? \[y\/N\]/, []);
  assert.equal(newest.code, 0, newest.out);
  assert.equal(newest.asked, 0, `a module that does not move is not asked about: ${newest.out}`);
  assert.deepEqual(warnings(newest.out), []);
});

test('install on a fresh clone asks again', { skip: SKIP_TERMINAL }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  listed(at, { '1.0.0': integrity });
  // A component pinned before the Node module, in the lock's order, at a registry that counts every request.
  const registry = await startFakeRegistry();
  closing.push(() => registry.close());
  const hex = (digit: string) => `sha256:${digit.repeat(64)}`;
  const component = {
    checksum: hex('a'),
    digest: hex('b'),
    listed: false,
    manifest: { name: '@acme/aaa', protocol: 2, protocolMinor: 0, reaches: [], runs: 'component', version: '0.9.0' },
    range: '0',
    source: `${registry.address}/acme/aaa`,
    version: '0.9.0',
  };
  const lock = `${JSON.stringify({ lockVersion: 2, modules: { '@acme/aaa': component, [NAME]: lockEntry('1.0.0', integrity) } }, null, 2)}\n`;
  writeFileSync(join(at.dir, 'lf.lock'), lock);
  const refused = await run(at, ['install']);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /\(NODE_MODULE_NOT_CONSENTED\)/);
  assert.deepEqual(registry.requests, [], 'a component was fetched before the Node module was agreed to: nothing installs');
  nothingLeft(at, lock);
  const declined = await onATerminal(at, ['install'], /Install it\? \[y\/N\]/, ['n']);
  assert.equal(declined.code, 1, declined.out);
  assert.match(declined.out, /Install it\? \[y\/N\][^\n]*\nNothing was installed\./);
  assert.deepEqual(registry.requests, [], 'a component was fetched after a no');
  nothingLeft(at, lock);
  // Only the Node module, so that the install can finish.
  const nodeOnly = cloned(at, '1.0.0', integrity);
  for (const round of [1, 2]) {
    const done = await onATerminal(at, ['install'], /Install it\? \[y\/N\]/, ['y']);
    assert.equal(done.code, 0, `round ${round}: ${done.out}`);
    assert.equal(done.asked, 1, `round ${round}: every install asks, the folder in place or not: ${done.out}`);
    assert.deepEqual(warnings(done.out), ['1.0.0']);
    assert.match(done.out, /@acme\/doc 1\.0\.0: installed/);
    assert.equal(lockText(at), nodeOnly);
  }
  const yes = await run(at, ['install', '--yes']);
  assert.equal(yes.code, 0, yes.out);
  assert.deepEqual(warnings(yes.stderr), ['1.0.0'], 'with --yes the warning is still printed');
});

test('a change of kind from component to Node asks, and from Node to component asks only the ordinary question', { skip: SKIP_TERMINAL }, async () => {
  const at = await world();
  const integrity = publishTop(at, '1.0.0');
  const registry = await startFakeRegistry();
  closing.push(() => registry.close());
  const repository = 'acme/doc';
  const componentManifest = { name: NAME, version: '2.0.0', protocol: 2, protocolMinor: 0, runs: 'component', reaches: ['doc.example'] };
  const digest = registry.push(repository, '2.0.0', { manifest: componentManifest, wasm: Buffer.from('\0asm doc component bytes') });
  const nodeBlock = { package: PACKAGE, start: 'lf-external.yaml', versions: { '1.0.0': facts(integrity) } };
  at.list.put(NAME, { name: NAME, address: `${registry.address}/${repository}`, hosts: ['doc.example'], node: nodeBlock });
  at.list.listVersion(NAME, '2.0.0', digest);
  // From the component to the Node module.
  assert.equal((await run(at, ['add', `${NAME}@2`, '--yes'])).code, 0);
  assert.equal(lockOf(at.dir).modules[NAME]?.version, '2.0.0');
  const toNode = await onATerminal(at, ['add', `${NAME}@1`], /Add it\? \[y\/N\]/, ['y']);
  assert.equal(toNode.code, 0, toNode.out);
  assert.deepEqual(warnings(toNode.out), ['1.0.0'], toNode.out);
  assert.deepEqual(lockOf(at.dir).modules[NAME], lockEntry('1.0.0', integrity));
  // From the Node module to the component: the lines and the question a component's add has always had.
  const toComponent = await onATerminal(at, ['add', `${NAME}@2`], /Add it\? \[y\/N\]/, ['y']);
  assert.equal(toComponent.code, 0, toComponent.out);
  assert.equal(toComponent.asked, 1, toComponent.out);
  assert.doesNotMatch(toComponent.out, /Node module/, toComponent.out);
  assert.match(toComponent.out, /It may send requests to: doc\.example/);
  assert.equal(lockOf(at.dir).modules[NAME]?.version, '2.0.0');
});
