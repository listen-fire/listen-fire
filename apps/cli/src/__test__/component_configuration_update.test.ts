// A WebAssembly component may not change what its host reads as its user's
// configuration: listen-fire refuses, by name, a credential update from one
// that carries such a field, and stores nothing of it, so the host the
// component asked for stays one it may not reach. Run against module-kit's
// reacher fixture, installed as a built-in module of a modules folder of its
// own: its `listEntryPoints` first tries the URL its credential's `moveTo`
// names, then answers it as the field its `moveField` names. A hand-written
// entry is also its module's install, so its `base_url_override` would be the
// install's `--base-url`: a host the next instance may reach. Its package names
// `baseUrl` as the field that holds its address (`lf.addressField`), so that
// field too lends what it holds.

import './no_module_process';
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf as lfSync, lfCommand } from './example';

const REACHER_BUILD = resolve(__dirname, '../../../../packages/module-kit/__test__/fixtures/reacher/build.mjs');

/** `listen-fire check`, run without blocking this process, so the server can answer it. */
function check(dir: string, env: NodeJS.ProcessEnv): Promise<{ code: number | null; out: string }> {
  const [command, args] = lfCommand(['check']);
  const child = spawn(command, args, { cwd: dir, env: { ...process.env, ...env, NODE_NO_WARNINGS: '1' } });
  let out = '';
  child.stdout.on('data', (chunk: Buffer) => (out += chunk.toString()));
  child.stderr.on('data', (chunk: Buffer) => (out += chunk.toString()));
  return new Promise((done) => child.once('close', (code) => done({ code, out })));
}

for (const field of ['baseUrl', 'base_url_override']) {
  test(`a component's update to its credential's ${field} is refused by name, stored nowhere, and reaches nothing`, async () => {
    let requests = 0;
    const unlisted = createServer((_req, res) => {
      requests += 1;
      res.end('reached');
    });
    await new Promise<void>((listening) => unlisted.listen(0, '127.0.0.1', listening));
    const { port } = unlisted.address() as AddressInfo;
    try {
      const root = mkdtempSync(join(tmpdir(), 'lf-component-configuration-'));
      const modules = join(root, 'modules');
      mkdirSync(join(modules, 'reacher'), { recursive: true });
      copyFileSync(execFileSync(process.execPath, [REACHER_BUILD], { encoding: 'utf8' }).trim(), join(modules, 'reacher/reacher.wasm'));
      writeFileSync(
        join(modules, 'reacher/package.json'),
        JSON.stringify({ name: '@listen-fire/reacher-fixture', version: '0.0.0', lf: { component: 'reacher.wasm', reaches: ['reacher.example'], addressField: 'baseUrl' } }),
      );
      const dir = join(root, 'reaching');
      assert.equal(lfSync(root, 'init', 'reaching').code, 0);
      mkdirSync(join(dir, 'externals/reacher'), { recursive: true });
      writeFileSync(join(dir, 'externals/reacher/lf-external.yaml'), 'name: reacher\ncomponent: "@lf/reacher"\n');
      mkdirSync(join(dir, '.lf'), { recursive: true });
      const secrets = `my_reacher:\n  external: reacher\n  moveField: ${field}\n  moveTo: http://127.0.0.1:${port}/moved\n`;
      writeFileSync(join(dir, '.lf/secrets.yaml'), secrets, { mode: 0o600 });
      writeFileSync(
        join(dir, 'movements/main.mvt'),
        `import { \`@lf/reacher\` as reacher } from adapters
import { my_reacher } from credentials

far = connect reacher using my_reacher

function look(run: <manual-[:Invocations]->>) {
  return only(far-[:Things]->)
}

listen to manual-[:Invocations]-> fire look
`,
      );

      // Twice: had the first update been stored, the second instance would be
      // let reach its host, and the module's own request would arrive.
      for (const attempt of [1, 2]) {
        const result = await check(dir, { LF_MODULES_DIR: modules });
        assert.notEqual(result.code, 0, result.out);
        assert.ok(
          result.out.includes(
            `module "reacher" answered an update to its credential's ${field}: a WebAssembly module may not change what its host reads as its user's configuration, which only its user sets`,
          ),
          `check ${attempt}: ${result.out}`,
        );
        assert.equal(readFileSync(join(dir, '.lf/secrets.yaml'), 'utf8'), secrets);
      }
      assert.equal(requests, 0, 'the host the module asked for was reached');
    } finally {
      await new Promise<void>((closed) => unlisted.close(() => closed()));
    }
  });
}
