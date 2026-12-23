// A Node module whose range says `<25` on a machine whose node is 26: the tool holds the module to the lowest node
// its range names, so `add` and the start admit it; a range that starts above the machine's node is refused by name.
// The machine's node is a script that says v26.14.0 for `--version` and runs the real node for anything else, so the
// test needs no second node. Every run has a scratch HOME and its install records in the test's own scratch folder.

import assert from 'node:assert/strict';
import { chmodSync, existsSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { NAME, PACKAGE, SKIP, TOOLS, type World, facts, publishTop, run, world } from './node_module_world';

const FAKES = resolve(__dirname);
const TSX = require.resolve('tsx/cjs');

const startFile = (log: string, fake: string): string => `
const fs = require('node:fs');
const { spawn } = require('node:child_process');
fs.writeFileSync(${JSON.stringify(log)}, 'started');
const watch = require('node:path').join(__dirname, 'watch.js');
const child = spawn(process.execPath, ['--conditions=movement-engine-internals', '--require', ${JSON.stringify(TSX)}, '--require', watch, ${JSON.stringify(fake)}], { stdio: 'inherit' });
child.on('exit', (code) => process.exit(code ?? 1));
`;

/** Loaded into the fake: it ends when the start file does, as listen-fire stops a module it started. */
const WATCH = `const parent = process.ppid;
setInterval(() => { if (process.ppid !== parent) process.exit(0); }, 200).unref();
`;

/** A project where this machine's node says it is 26.14.0; npm still runs on the real node. */
async function onNode26(engines: string): Promise<{ at: World; env: Record<string, string> }> {
  const at = await world();
  const bin = join(at.scratch, 'node-26');
  mkdirSync(bin);
  writeFileSync(join(bin, 'node'), `#!/bin/sh\nif [ "$1" = "--version" ]; then echo v26.14.0; exit 0; fi\nexec ${JSON.stringify(TOOLS?.node)} "$@"\n`);
  chmodSync(join(bin, 'node'), 0o755);
  const npm = join(at.scratch, 'npm');
  writeFileSync(npm, `#!/bin/sh\nexec ${JSON.stringify(TOOLS?.node)} ${JSON.stringify(TOOLS?.npmCli)} "$@"\n`);
  chmodSync(npm, 0o755);
  const log = join(at.scratch, 'started.txt');
  const integrity = publishTop(at, '1.0.0', {
    manifest: { engines: { node: engines } },
    files: {
      'lf-external.yaml': ['name: doc', 'kind: core', 'slot: ocr', `command: [node, node_modules/${PACKAGE}/dist/serve.js]`, 'settings:', '  - { name: watermark, label: text appended to each page }', ''].join('\n'),
      'dist/serve.js': startFile(log, join(FAKES, 'ocr_module/serve.ts')),
      'dist/watch.js': WATCH,
    },
  });
  at.list.put('ocr=@acme/doc', JSON.stringify({ name: NAME, role: 'ocr', hosts: ['doc.example'], node: { package: PACKAGE, start: 'lf-external.yaml', versions: { '1.0.0': { ...facts(integrity), engines } } } }));
  return { at, env: { PATH: `${bin}:${process.env.PATH ?? ''}`, LF_NPM: npm } };
}

test('a module that says <25 is added and started on node 26', { skip: SKIP }, async () => {
  const { at, env } = await onNode26('>=24.20.0 <25');
  const added = await run(at, ['add', 'ocr=@acme/doc', '--yes'], env);
  assert.equal(added.code, 0, added.out);
  writeFileSync(join(at.dir, 'lf.yaml'), `${readFileSync(join(at.dir, 'lf.yaml'), 'utf8')}\ncore:\n  ocr: "@acme/doc"\n`);
  const connected = await run(at, ['connect', 'ocr=@acme/doc', '--yes', '--setting', 'watermark=W'], env);
  assert.equal(connected.code, 0, connected.out);
  assert.match(connected.out, /ocr=@acme\/doc answered as a ocr module/);
  assert.equal(readFileSync(join(at.scratch, 'started.txt'), 'utf8'), 'started');
  assert.ok(realpathSync(join(at.dir, 'lf-modules')), 'installed');
});

test('a module whose range starts above node 26 is refused by name', { skip: SKIP }, async () => {
  const { at, env } = await onNode26('>=27');
  const refused = await run(at, ['add', 'ocr=@acme/doc', '--yes'], env);
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /@acme\/doc 1\.0\.0 runs on node >=27, and this machine has v26\.14\.0, older than that range admits\. Install a newer node, then run the command again\. Nothing was added\. \(NODE_MODULE_NODE_MISSING\)/);
  assert.equal(existsSync(join(at.dir, 'lf-modules', 'ocr=@acme')), false);
});

test('a start on a node below the module\'s floor is refused by name, as an add is', { skip: SKIP }, async () => {
  const { at, env } = await onNode26('>=26');
  const added = await run(at, ['add', 'ocr=@acme/doc', '--yes'], env);
  assert.equal(added.code, 0, added.out);
  writeFileSync(join(at.dir, 'lf.yaml'), `${readFileSync(join(at.dir, 'lf.yaml'), 'utf8')}\ncore:\n  ocr: "@acme/doc"\n`);
  const older = join(at.scratch, 'node-25');
  mkdirSync(older);
  writeFileSync(join(older, 'node'), `#!/bin/sh\nif [ "$1" = "--version" ]; then echo v25.0.0; exit 0; fi\nexec ${JSON.stringify(TOOLS?.node)} "$@"\n`);
  chmodSync(join(older, 'node'), 0o755);
  const refused = await run(at, ['connect', 'ocr=@acme/doc', '--yes', '--setting', 'watermark=W'], { ...env, PATH: `${older}:${env.PATH}` });
  assert.notEqual(refused.code, 0, refused.out);
  assert.match(refused.out, /@acme\/doc 1\.0\.0 runs on node >=26, and this machine has v25\.0\.0, older than that range admits\. It was not started\./);
  assert.match(refused.out, /NODE_MODULE_NODE_MISSING/);
  assert.equal(existsSync(join(at.scratch, 'started.txt')), false);
});
