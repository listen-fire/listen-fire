// `listen-fire modules test` on a module that fills the limiter role, given a database: the kit connects the module through
// its relay and judges the limiter contract's 17 cases, the 35 refused requests, the bucket sizes, two callers at once, the
// database going away and the database never answering. Two limiters: the probe (crates/module-component/tests/fixture/
// role-probe, built before the tests), which grants everything and so fails each case that counts; and limiter=@lf/postgres
// (role-modules/limiter-postgres, its component built before the tests), from a copy of its folder with an empty kit block.
//
// The database is `LF_TEST_POSTGRES_URL`, a throwaway Postgres 16 (./pg.ts gives each file its own database in it); without
// it every test here is skipped.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

import { lfCommand } from '../example';
import { POSTGRES_URL, test } from './pg';

const ROOT = resolve(__dirname, '../../../../..');

function limiterFolder(t: { after(fn: () => void): void }, which: 'probe' | 'postgres'): string {
  const at = mkdtempSync(join(tmpdir(), 'lf-kit-limiter-pg-'));
  t.after(() => rmSync(at, { recursive: true, force: true }));
  if (which === 'probe') {
    copyFileSync(join(ROOT, 'crates/module-component/tests/fixture/role-probe/role-probe.wasm'), join(at, 'role-probe.wasm'));
    const lf = { name: '@acme/probe', role: 'limiter', component: 'role-probe.wasm', capabilities: ['connect'], reaches: [], kit: {} };
    writeFileSync(join(at, 'package.json'), JSON.stringify({ name: '@acme/probe', version: '1.0.0', lf }));
  } else {
    const module = join(ROOT, 'role-modules/limiter-postgres');
    mkdirSync(join(at, 'dist'));
    copyFileSync(join(module, 'dist/limiter-postgres.wasm'), join(at, 'dist/limiter-postgres.wasm'));
    const pkg = JSON.parse(readFileSync(join(module, 'package.json'), 'utf8'));
    writeFileSync(join(at, 'package.json'), JSON.stringify({ ...pkg, lf: { ...pkg.lf, kit: {} } }));
  }
  return at;
}

function kit(at: string, setting: string, address = POSTGRES_URL): { code: number; out: string } {
  const cache = mkdtempSync(join(tmpdir(), 'lf-kit-limiter-cache-'));
  const [bin, argv] = lfCommand(['modules', 'test', at, '--setting', `${setting}=${address}`]);
  const ran = spawnSync(bin, argv, { cwd: at, encoding: 'utf8', timeout: 540_000, env: { ...process.env, NODE_NO_WARNINGS: '1', LF_CACHE_DIR: cache } });
  rmSync(cache, { recursive: true, force: true });
  return { code: ran.status ?? -1, out: `${ran.stdout}${ran.stderr}` };
}

/** The label of each judgment the run failed, in its order. */
function failed(out: string): string[] {
  return out
    .split('\n')
    .filter((line) => / fails$/.test(line))
    .map((line) => line.replace(/\s+fails$/, ''));
}

const PASSWORD = new URL(POSTGRES_URL || 'postgres://x@y/z').password;

test('a limiter that grants everything fails each case that counts, by name, and the database it was given is shown without its password', { timeout: 600_000 }, (t) => {
  const ran = kit(limiterFolder(t, 'probe'), 'target');
  assert.equal(ran.code, 1, ran.out);
  const failures = failed(ran.out);
  for (const name of [
    'a concurrency limit grants that many at once; a release frees a place',
    'a rate limit grants its bucket at once, then refuses until one token refills, and says when',
    'a permit never released lapses after its hold',
    'the 35 refused requests',
    'the bucket sizes',
    'two callers at once',
    'the database goes away',
    'the database never answers',
  ]) {
    assert.ok(failures.includes(name), `${name} should fail\n---\n${ran.out}`);
  }
  assert.ok(ran.out.includes('hosts lent                  none: a module that fills the limiter role reaches no vendor; one connection, to the kit\'s database relay'), ran.out);
  assert.match(ran.out, /\ndatabase {20}postgres:\/\/…@127\.0\.0\.1:\d+\/lf_test_\w+ through the kit's relay\n/);
  if (PASSWORD !== '') assert.ok(!ran.out.includes(PASSWORD), 'the password is never printed');
});

test('limiter=@lf/postgres passes the limiter contract, the refused requests, the bucket sizes, two callers and the database going away', { timeout: 600_000 }, (t) => {
  const ran = kit(limiterFolder(t, 'postgres'), 'url');
  // Two of the module's own answers fail today, each by name: an unknown method is refused as bad_request (not
  // method_not_implemented), and a call to a database that passes nothing for 15 s waits it out and is granted. When the
  // module is fixed, this run ends `no failures.`, exit 0, and these two lines go.
  assert.deepEqual(failed(ran.out), ['a method it does not have', 'the database never answers'], ran.out);
  assert.equal(ran.code, 1, ran.out);
  for (const line of [
    'no window of a rate limit passes more than its calls, and callers retrying get the bucket plus the refill ',
    'the 35 refused requests     each of 35 refused as bad_request with the table\'s text',
    'the bucket sizes            each of 10 rows: the bucket at once, and no more than a window\'s most',
    'two callers at once         5 of 40 granted, 35 refused',
    'the database goes away      refused while away, naming the database; granted once back, the permit held before still counted',
  ]) {
    assert.ok(ran.out.includes(line), `${line}\n---\n${ran.out}`);
  }
  assert.ok(!ran.out.includes('not judged'), ran.out);
});

test('a limiter whose connect fails, on a database that does not exist, shows the command line it ran without the password', { timeout: 600_000 }, (t) => {
  const missing = new URL(POSTGRES_URL || 'postgres://x@y/z');
  missing.pathname = '/lf_kit_no_such_database';
  const ran = kit(limiterFolder(t, 'postgres'), 'url', missing.toString());
  assert.notEqual(ran.code, 0, ran.out);
  // The module marks its address setting secret, so the command line shows it hidden.
  assert.ok(ran.out.includes('listen-fire connect limiter=@lf/postgres --yes --setting url=<hidden> failed'), ran.out);
  assert.ok(ran.out.includes('the database does not exist'), ran.out);
  if (PASSWORD !== '') assert.ok(!ran.out.includes(PASSWORD), 'the password is never printed');
});
