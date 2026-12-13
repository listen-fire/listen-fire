// An installed module that fills the limiter role, through the real binary: added from a fake
// registry, named by lf.yaml's `core: { limiter: "@acme/probe" }`, checked, connected, and asked
// by a run, a drain and the limiter's contract bridge. The module is the role probe
// (crates/module-component/tests/fixture/role-probe), a limiter that grants every call and is
// lent no connection; it is built before the tests, never by them.

import assert from 'node:assert/strict';
import { appendFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';
import { RpcLimiter } from 'movement-engine/services/limiter/rpc_limiter';

import { lfBinary } from './lf_bin';
import { roleModuleProject, type RoleModuleProject } from './role_module';

const PROBE = join(resolve(__dirname, '../../../..'), 'crates/module-component/tests/fixture/role-probe/role-probe.wasm');
const WRITTEN = 'limiter=@acme/probe';
const MANIFEST = { name: '@acme/probe', protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], role: 'limiter', capabilities: ['connect'] };

const opened: RoleModuleProject[] = [];
after(async () => {
  await Promise.all(opened.map((p) => p.close()));
});

async function probeProject(settings?: Record<string, string>): Promise<RoleModuleProject> {
  const made = await roleModuleProject({ wasm: PROBE, written: WRITTEN, manifest: MANIFEST, settings });
  opened.push(made);
  return made;
}

/** Only a function that calls no module: a run of it never asks the limiter. */
function callingNoModule(dir: string): void {
  rmSync(join(dir, 'movements'), { recursive: true });
  mkdirSync(join(dir, 'movements'));
  writeFileSync(join(dir, 'movements/quiet.mvt'), 'function quiet(run: <manual-[:Invocations]->>) {\n  return "quiet ${run.Text}"\n}\n\nlisten to manual-[:Invocations]-> fire quiet\n');
}

test('a project whose core names an installed limiter loads, checks, and runs, the write its limiter granted being made', async () => {
  const at = await probeProject({ target: '127.0.0.1:9' });
  const checked = await at.run('check');
  assert.equal(checked.code, 0, checked.out);
  const ran = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(ran.code, 0, ran.out);
  const runId = /^run (\S+) /m.exec(ran.out)?.[1] ?? '';
  const shown = JSON.parse((await at.run('runs', 'show', runId, '--json')).out) as { run: { writes: number } };
  assert.equal(shown.run.writes, 1, 'the write the limiter granted was made');
});

test('a run whose installed limiter fails its first call fails that call, naming the module', async () => {
  const at = await probeProject();
  appendFileSync(join(at.dir, '.lf/secrets.yaml'), `\nlimiter_probe:\n  module: ${WRITTEN}\n  protocol: "3"\n`);
  const ran = await at.run('run', '--event', 'events/company_created.json');
  assert.notEqual(ran.code, 0, ran.out);
  assert.ok(ran.out.includes('core module "limiter=@acme/probe" (limiter slot): protocolVersion: expected 2, got "3"'), ran.out);
});

test("the limiter's contract bridge reaches the installed module: open, then acquire and release", async () => {
  const at = await probeProject();
  const cacheBefore = process.env.LF_CACHE_DIR;
  process.env.LF_CACHE_DIR = at.env.LF_CACHE_DIR;
  const limiter = new RpcLimiter(lfBinary(), ['--contract-limiter-slot', '--dir', at.dir]);
  try {
    await limiter.open();
    const grant = await limiter.acquire({ key: 'k', cost: 1, limits: [], holdMs: 1000 });
    assert.deepEqual(grant, { granted: true, permit: 'p-1' });
    await limiter.release('p-1');
  } finally {
    await limiter.close();
    if (cacheBefore === undefined) delete process.env.LF_CACHE_DIR;
    else process.env.LF_CACHE_DIR = cacheBefore;
  }
});

test('connect of an installed limiter starts it and says it answered, keeping its entry', async () => {
  const at = await probeProject({ target: '127.0.0.1:9' });
  const connected = await at.run('connect', WRITTEN, '--yes');
  assert.equal(connected.code, 0, connected.out);
  assert.match(connected.out, /^limiter=@acme\/probe answered as a limiter$/m);
  const secrets = readFileSync(join(at.dir, '.lf/secrets.yaml'), 'utf8');
  assert.match(secrets, /^limiter_probe:\n {2}module: limiter=@acme\/probe\n/m);
});

test('drain refuses at open an installed limiter outside the protocol range, before it claims work; a run that calls no module never asks it', async () => {
  const at = await probeProject();
  appendFileSync(join(at.dir, '.lf/secrets.yaml'), `\nlimiter_probe:\n  module: ${WRITTEN}\n  protocol: "3"\n`);
  const drained = await at.run('drain', '--until-idle');
  assert.equal(drained.code, 1, drained.out);
  assert.match(drained.out, /^listen-fire: core module "limiter=@acme\/probe" \(limiter slot\): protocolVersion: expected 2, got "3"/m);
  callingNoModule(at.dir);
  const ran = await at.run('run', 'quiet', '--text', 'hi');
  assert.equal(ran.code, 0, ran.out);
});

test('a module installed under a role this release does not run is refused by check, naming the roles it runs', async () => {
  const at = await probeProject();
  const lock = JSON.parse(readFileSync(join(at.dir, 'lf.lock'), 'utf8')) as { modules: Record<string, { manifest: Record<string, unknown> }> };
  const entry = lock.modules[WRITTEN];
  assert.ok(entry !== undefined);
  entry.manifest.role = 'models';
  lock.modules = { 'models=@acme/probe': entry };
  writeFileSync(join(at.dir, 'lf.lock'), `${JSON.stringify(lock, null, 2)}\n`);
  writeFileSync(join(at.dir, 'lf.yaml'), readFileSync(join(at.dir, 'lf.yaml'), 'utf8').replace('limiter: "@acme/probe"', 'models: "@acme/probe"'));
  const checked = await at.run('check');
  assert.equal(checked.code, 1, checked.out);
  assert.ok(
    checked.out.includes('models=@acme/probe fills the models role. This release of listen-fire can run an installed module that fills a role only in the limiter role. (MODULE_ROLE_NOT_SUPPORTED)'),
    checked.out,
  );
});
