// `listen-fire modules show <module> --packages` before install runs the person's own npm to fetch the package's file.
// This proves, on the real npm against a registry on loopback, that listing the packages runs no script of the fetched
// package or of its dependency, unpacks nothing into the scratch folder npm worked in, and changes nothing of the
// project, lf.lock or this machine's install records. Without node 24 and npm or openssl, a test skips by name.

import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { DEP, NAME, PACKAGE, SKIP, TOOLS, listed, publishTop, run, world } from './node_module_world';

const SCRIPTS = ['prepack', 'prepare', 'postpack', 'preinstall', 'install', 'postinstall'] as const;

/** Every file under a folder, by its path below it, with the hash of its bytes; a link as its target; null when the folder is not there. */
function snapshot(folder: string): Record<string, string> | null {
  if (!existsSync(folder)) return null;
  const files: Record<string, string> = {};
  const walk = (at: string, below: string): void => {
    for (const entry of readdirSync(at, { withFileTypes: true })) {
      const path = join(at, entry.name);
      if (entry.isDirectory()) walk(path, `${below}${entry.name}/`);
      else files[`${below}${entry.name}`] = createHash('sha256').update(readFileSync(path)).digest('hex');
    }
  };
  walk(folder, '');
  return files;
}

/** The real npm, run without blocking this process: the registry it asks answers from here. */
function npm(args: string[], how: { cwd: string; env: Record<string, string> }): Promise<{ status: number | null; stderr: string }> {
  assert.ok(TOOLS);
  const child = spawn(TOOLS.node, [TOOLS.npmCli, ...args], { cwd: how.cwd, env: how.env, stdio: ['ignore', 'ignore', 'pipe'] });
  let stderr = '';
  child.stderr.on('data', (chunk: Buffer) => (stderr += chunk.toString()));
  return new Promise((done) => child.on('close', (status) => done({ status, stderr })));
}

/** The markers the scripts wrote, by the script's name. */
const written = (markers: string): string[] => (existsSync(markers) ? readdirSync(markers).sort() : []);

test('listing a module\'s packages before install runs none of the scripts of the package or its dependency, and unpacks nothing', { skip: SKIP }, async () => {
  assert.ok(TOOLS);
  const at = await world();
  const markers = join(at.scratch, 'markers');
  mkdirSync(markers);
  // Each script of the fetched package writes a file named for it; the dependency's postinstall writes `at.marker`.
  const writes = (name: string) => `node -e 'require("fs").writeFileSync(process.env.LF_MARKER_DIR + "/${name}", "ran")'`;
  const scripts = Object.fromEntries(SCRIPTS.map((name) => [name, writes(name)]));
  const integrity = publishTop(at, '1.0.0', { manifest: { scripts } });
  listed(at, { '1.0.0': integrity });
  const env = { LF_MARKER_DIR: markers };

  // The scripts do write when npm runs them: it packs the package's folder, and installs its file, with scripts on.
  const control = join(at.scratch, 'control');
  mkdirSync(control);
  const published = at.registry.published.find((one) => one.name === PACKAGE);
  assert.ok(published);
  writeFileSync(join(control, 'package.tgz'), published.tarball);
  assert.equal(spawnSync('tar', ['-xzf', 'package.tgz'], { cwd: control }).status, 0);
  const asControl = { cwd: control, env: { ...at.env, ...env } };
  const packed = await npm(['pack', './package', '--pack-destination', control, '--ignore-scripts=false'], asControl);
  assert.equal(packed.status, 0, packed.stderr);
  assert.deepEqual(written(markers), ['postpack', 'prepack', 'prepare'], 'the scripts packing a folder runs');
  const put = await npm(['install', join(control, 'package.tgz'), '--prefix', join(control, 'prefix'), '--ignore-scripts=false', '--no-audit', '--no-fund'], asControl);
  assert.equal(put.status, 0, put.stderr);
  assert.deepEqual(written(markers), [...SCRIPTS].sort(), 'the scripts an install runs');
  assert.ok(existsSync(at.marker), 'the dependency\'s install script, when an install runs it');
  rmSync(markers, { recursive: true });
  mkdirSync(markers);
  rmSync(at.marker);

  // npm's own report of what it left in the folder it packed into, taken before the tool removes the folder.
  const left = join(at.scratch, 'left-in-the-scratch-folder');
  const wrapper = join(at.scratch, 'npm-wrapper');
  writeFileSync(
    wrapper,
    `#!/bin/sh\n${JSON.stringify(TOOLS.node)} ${JSON.stringify(TOOLS.npmCli)} "$@"\nstatus=$?\nif [ "$1" = pack ]; then\n  previous=\n  for argument in "$@"; do\n    if [ "$previous" = --pack-destination ]; then find "$argument" >> ${JSON.stringify(left)}; fi\n    previous=$argument\n  done\nfi\nexit $status\n`,
  );
  chmodSync(wrapper, 0o755);

  const records = at.env.LF_INSTALL_RECORDS_DIR as string;
  const before = { project: snapshot(at.dir), records: snapshot(records) };
  const temporary = join(at.scratch, 'tmp');
  mkdirSync(temporary);
  // Anything off loopback goes to a dead proxy; the registry on loopback does not.
  const dead = 'http://127.0.0.1:9';
  const shown = await run(at, ['modules', 'show', NAME, '--packages'], {
    ...env,
    LF_NPM: wrapper,
    TMPDIR: temporary,
    HTTPS_PROXY: dead,
    HTTP_PROXY: dead,
    ALL_PROXY: dead,
    NO_PROXY: '127.0.0.1,localhost',
    npm_config_noproxy: '127.0.0.1,localhost',
  });
  assert.equal(shown.code, 0, shown.out);
  assert.match(shown.stdout, /^packages \(2, the module included\):$/m);
  assert.ok(at.registry.requests.some((request) => request.path.endsWith('.tgz')), 'npm fetched nothing from the registry on loopback');

  assert.deepEqual(written(markers), [], 'a script of the package ran');
  assert.ok(!existsSync(at.marker), 'the dependency\'s install script ran');
  const placed = readFileSync(left, 'utf8').split('\n').filter((line) => line !== '');
  assert.equal(placed.length, 2, `npm left more than the file in its scratch folder:\n${placed.join('\n')}`);
  assert.ok(placed[1]?.endsWith('.tgz'), placed.join('\n'));
  assert.deepEqual(readdirSync(temporary).filter((name) => name.startsWith('lf-modules-show-')), [], 'the scratch folder was not removed');
  assert.deepEqual({ project: snapshot(at.dir), records: snapshot(records) }, before, 'the project, lf.lock or the install records changed');
  assert.ok(!existsSync(join(at.dir, 'lf-modules')) && !existsSync(join(at.dir, 'lf.lock')), 'something was installed');
  assert.ok(!placed.some((line) => line.includes(DEP)), 'a dependency was unpacked');
});
