// The module test kit on a module reached as an MCP server is (test-modules/kit-fixture/rpc): every request one JSON-RPC POST to the one address its
// credential holds. Through `listen-fire modules test`, with the real binary: the kit types the address of its proxy in front of the fake for the
// credential's address (`{baseUrl}` in `lf.kit.credential.answers`), tells a write from a read by the request's JSON body (`lf.kit.kindByBody`), and
// reads a thing's labels, which answer only the codes a hop's WHERE names, with a filter (`lf.kit.where`).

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
  const folder = rpcCopy(t, (kit) => {
    delete kit['kindByBody'];
  });
  const ran = kit(folder);
  assert.match(ran.out, /\ncredential at the fake      answers\[0\] is \{baseUrl\}, typed as http:\/\/127\.0\.0\.1:\d+\/rpc: the kit's proxy in front of the fake\n/);
  // The read reached the fake only through the address the kit typed: the module has no other.
  assert.match(ran.out, /\ncovered\s+1 of 1 collections, \d of 1 links, 1 of 1 creates\n/);
  const report = JSON.parse(readFileSync(join(folder, 'kit-report.json'), 'utf8')) as { used?: Array<{ declared: string; says: string }> };
  assert.deepEqual(report.used?.map((u) => u.declared), ['credential.answers', 'where']);
  // Without kindByBody every POST is a write, as before: the read program's requests are judged as writes it does not name.
  assert.match(ran.out, /FAIL  kit_reads: a write reached the vendor that the run does not name/);
  assert.match(ran.out, /\nserver error on reads\s+not applicable: no read was sent\n/);
});

test('requests told by their JSON body: a handshake troubled in no pass, a read retried, a write judged as a write, and no failure', (t) => {
  const folder = rpcCopy(t);
  const ran = kit(folder);
  assert.equal(ran.code, 0, ran.out);
  assert.match(ran.out, /\nrequests told by body       (\d+) of the clean run's \1 requests told by their JSON body: 1 write, \d+ read, \d+ neither\n/);
  assert.match(ran.out, /\nclean run\s+pass\n/);
  assert.match(ran.out, /\nserver error on reads\s+pass/);
  assert.match(ran.out, /\nserver error on writes\s+pass/);
  assert.match(ran.out, /\nlost answer on writes\s+pass/);
  assert.match(ran.out, /\nnot signed in\s+pass/);
  // A read the body tells pages by its body: the fake gives two things a page. The labels link is read with the declared filter.
  assert.match(ran.out, /\ncovered\s+1 of 1 collections, 1 of 1 links, 1 of 1 creates\n(?!  FAIL)/);
  assert.match(ran.out, /\nno failures\./);
  const report = JSON.parse(readFileSync(join(folder, 'kit-report.json'), 'utf8')) as { used?: Array<{ declared: string }> };
  assert.deepEqual(report.used?.map((u) => u.declared), ['credential.answers', 'kindByBody', 'where']);
});

test('a link that answers only what its WHERE names is read with the declared filter, said in one line', (t) => {
  const folder = rpcCopy(t);
  const ran = kit(folder);
  assert.equal(ran.code, 0, ran.out);
  assert.match(ran.out, /\nread with a filter          every walk onto Label reads WHERE Code == "red"\n/);
  assert.match(ran.out, /\ncovered\s+1 of 1 collections, 1 of 1 links, 1 of 1 creates\n/);
});

test('without the filter the labels link lands nothing, and the run says so', (t) => {
  const folder = rpcCopy(t, (kit) => {
    delete kit['where'];
  });
  const ran = kit(folder);
  assert.doesNotMatch(ran.out, /read with a filter/);
  assert.match(ran.out, /\ncovered\s+1 of 1 collections, 0 of 1 links, 1 of 1 creates\n/);
  assert.doesNotMatch(ran.out, /\nno failures\./);
});

test('a filter for a record type no walk lands on fails by name before any program runs', (t) => {
  const folder = rpcCopy(t, (kit) => {
    kit['where'] = { Cell: { Cell: 'A1' } };
  });
  const ran = kit(folder);
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /lf\.kit\.where names Cell, which no walk of the kit's read program lands on \(it reads: Label, Thing\): name a record type a collection or a link leads to/);
  assert.doesNotMatch(ran.out, /clean run/);
});

test('a kindByBody entry that is not an object fails by name before anything is started', (t) => {
  const folder = rpcCopy(t, (kit) => {
    kit['kindByBody'] = ['initialize'];
  });
  const ran = kit(folder);
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /lf\.kit\.kindByBody\[0\] is not an object: give \{ "match": \{ "<member>": <value> \}, "kind": "write" \| "read" \| "neither" \}/);
});

test('the fake\'s address in an answer of a module that declares no fake fails by name before anything is started', (t) => {
  const folder = rpcCopy(t, (kit) => {
    delete kit.fake;
  });
  const ran = kit(folder);
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /lf\.kit\.credential\.answers\[0\] is "\{baseUrl\}": \{baseUrl\} stands for the address of the fake the kit starts, and the module declares no fake \(lf\.kit\.fake\); declare one, or type the address/);
});
