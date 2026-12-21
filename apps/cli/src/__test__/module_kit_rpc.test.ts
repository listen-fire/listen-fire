// The module test kit on a module reached as an MCP server is (test-modules/kit-fixture/rpc): every request one JSON-RPC POST to the one address its
// credential holds. Through `listen-fire modules test`, with the real binary: the kit types the address of its proxy in front of the fake for the
// credential's address (`{baseUrl}` in `lf.kit.credential.answers`).

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join, resolve } from 'node:path';
import { test } from 'node:test';

import { lfCommand } from './example';

const REPO = resolve(__dirname, '../../../..');
const KIT_FIXTURE = join(REPO, 'test-modules/kit-fixture');
const RPC = join(KIT_FIXTURE, 'rpc');
const SERVED_HERE = { LF_SERVE_MODULE: process.env.LF_SERVE_MODULE ?? join(REPO, 'apps/cli/node_modules/.bin/serve-module') };

type Kit = { fake?: string[]; credential: { answers: string[] }; [key: string]: unknown };

/** A copy of the RPC fixture in a temporary folder, its `lf.kit` changed by `change`, its node_modules a link to the kit fixture's, as the fixture's own resolve through its parent. */
function rpcCopy(t: { after(fn: () => void): void }, change: (kit: Kit) => void = () => {}): string {
  const elsewhere = mkdtempSync(join(tmpdir(), 'lf-kit-rpc-'));
  t.after(() => rmSync(elsewhere, { recursive: true, force: true }));
  const folder = join(elsewhere, 'rpc');
  cpSync(RPC, folder, { recursive: true, filter: (from) => from === RPC || basename(from) !== 'kit-report.json' });
  symlinkSync(join(KIT_FIXTURE, 'node_modules'), join(folder, 'node_modules'));
  const manifest: { lf: { kit: Kit } } = JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'));
  change(manifest.lf.kit);
  writeFileSync(join(folder, 'package.json'), JSON.stringify(manifest, null, 2));
  return folder;
}

/** `listen-fire modules test <folder>`, with a fresh cache. */
function kit(folder: string): { code: number; out: string } {
  const cache = mkdtempSync(join(tmpdir(), 'lf-kit-rpc-cache-'));
  const [bin, argv] = lfCommand(['modules', 'test', folder]);
  const ran = spawnSync(bin, argv, { cwd: folder, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1', LF_CACHE_DIR: cache, ...SERVED_HERE } });
  rmSync(cache, { recursive: true, force: true });
  return { code: ran.status ?? -1, out: `${ran.stdout}${ran.stderr}` };
}

test("the credential's address is the kit's proxy in front of the fake, said in one line, and the module reads through it", (t) => {
  const folder = rpcCopy(t);
  const ran = kit(folder);
  assert.match(ran.out, /\ncredential at the fake      answers\[0\] is \{baseUrl\}, typed as http:\/\/127\.0\.0\.1:\d+\/rpc: the kit's proxy in front of the fake\n/);
  // The read reached the fake only through the address the kit typed: the module has no other.
  assert.match(ran.out, /\ncovered\s+1 of 1 collections, 0 of 0 links, 1 of 1 creates\n/);
  const report = JSON.parse(readFileSync(join(folder, 'kit-report.json'), 'utf8')) as { used?: Array<{ declared: string; says: string }> };
  assert.deepEqual(report.used?.map((u) => u.declared), ['credential.answers']);
});

test('the fake\'s address in an answer of a module that declares no fake fails by name before anything is started', (t) => {
  const folder = rpcCopy(t, (kit) => {
    delete kit.fake;
  });
  const ran = kit(folder);
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /lf\.kit\.credential\.answers\[0\] is "\{baseUrl\}": \{baseUrl\} stands for the address of the fake the kit starts, and the module declares no fake \(lf\.kit\.fake\); declare one, or type the address/);
});
