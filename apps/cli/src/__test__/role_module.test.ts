// An installed module that fills the limiter role, through the real binary: added from a fake
// registry, named by lf.yaml's `core: { limiter: "@acme/probe" }`, checked, connected, and asked
// by a run, a drain and the limiter's contract bridge. The module is the role probe
// (crates/module-component/tests/fixture/role-probe), a limiter that grants every call; its setting
// `target` is an address (default port 9), declared not secret; a key `probe.connect:<host>:<port>`
// makes it connect there, and a setting `manifest_connects: <host>:<port>` makes its manifest read
// connect there. It is built before the tests, never by them.

import assert from 'node:assert/strict';
import { appendFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, type Server } from 'node:net';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';
import { RpcLimiter } from 'movement-engine/services/limiter/rpc_limiter';

import { lf } from './interactive';
import { lfBinary } from './lf_bin';
import { roleModuleProject, type RoleModuleProject } from './role_module';

const PROBE = join(resolve(__dirname, '../../../..'), 'crates/module-component/tests/fixture/role-probe/role-probe.wasm');
const WRITTEN = 'limiter=@acme/probe';
const MANIFEST = { name: '@acme/probe', protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], role: 'limiter', capabilities: ['connect'] };

const opened: RoleModuleProject[] = [];
after(async () => {
  await Promise.all(opened.map((p) => p.close()));
});

async function probeProject(settings?: Record<string, string>, added = true): Promise<RoleModuleProject> {
  const made = await roleModuleProject({ wasm: PROBE, written: WRITTEN, manifest: MANIFEST, settings, added });
  opened.push(made);
  return made;
}

/** A loopback listener that echoes what it is sent, and how many connections it has accepted. */
async function echoing(): Promise<{ port: number; accepted(): number; close(): Promise<void> }> {
  let accepted = 0;
  const server: Server = createServer((socket) => {
    accepted += 1;
    socket.on('error', () => undefined);
    socket.pipe(socket);
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object');
  return {
    port: address.port,
    accepted: () => accepted,
    close: () => new Promise<void>((resolve) => server.close(() => resolve())),
  };
}

/** Runs `body` with the limiter's contract bridge over the project, as the TypeScript suite reaches it. */
async function overTheBridge(at: RoleModuleProject, body: (limiter: RpcLimiter) => Promise<void>): Promise<void> {
  const cacheBefore = process.env.LF_CACHE_DIR;
  process.env.LF_CACHE_DIR = at.env.LF_CACHE_DIR;
  const limiter = new RpcLimiter(lfBinary(), ['--contract-limiter-slot', '--dir', at.dir]);
  try {
    await body(limiter);
  } finally {
    await limiter.close();
    if (cacheBefore === undefined) delete process.env.LF_CACHE_DIR;
    else process.env.LF_CACHE_DIR = cacheBefore;
  }
}

/** Only a function that calls no module: a run of it never asks the limiter. */
function callingNoModule(dir: string): void {
  rmSync(join(dir, 'movements'), { recursive: true });
  mkdirSync(join(dir, 'movements'));
  writeFileSync(join(dir, 'movements/quiet.mvt'), 'function quiet(run: <manual-[:Invocations]->>) {\n  return "quiet ${run.Text}"\n}\n\nlisten to manual-[:Invocations]-> fire quiet\n');
}

test('a project whose core names an installed limiter loads, checks, and runs, the write its limiter granted being made', async () => {
  const at = await probeProject({ target: 'tcp://127.0.0.1:9' });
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
  const at = await probeProject({ target: 'tcp://127.0.0.1:9' });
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

test('connect asks an installed limiter for the address it connects to and keeps it, without asking the registry', async () => {
  const echo = await echoing();
  try {
    const at = await probeProject();
    const asked = at.registry.requests.length;
    const connected = await at.run('connect', WRITTEN, '--yes', '--setting', `target=tcp://127.0.0.1:${echo.port}`);
    assert.equal(connected.code, 0, connected.out);
    assert.match(connected.out, /^limiter=@acme\/probe answered as a limiter$/m);
    const secrets = readFileSync(join(at.dir, '.lf/secrets.yaml'), 'utf8');
    assert.match(secrets, new RegExp(`^limiter_probe:\\n {2}module: limiter=@acme/probe\\n {2}target: tcp://127\\.0\\.0\\.1:${echo.port}\\n`, 'm'));
    assert.equal(at.registry.requests.length, asked, 'no registry request');
  } finally {
    await echo.close();
  }
});

test('connect of a module that fills a role and is not added says how to add it, fetching nothing', async () => {
  const at = await probeProject(undefined, false);
  const connected = await at.run('connect', WRITTEN, '--yes');
  assert.equal(connected.code, 1, connected.out);
  assert.match(connected.out, /limiter=@acme\/probe is not installed here: listen-fire add limiter=@acme\/probe/);
  assert.deepEqual(at.registry.requests, []);
  assert.deepEqual(at.list.requests, []);
});

test("an installed limiter connects through the contract bridge only to the address its settings give", async () => {
  const echo = await echoing();
  try {
    const at = await probeProject({ target: `tcp://127.0.0.1:${echo.port}` });
    await overTheBridge(at, async (limiter) => {
      const grant = await limiter.acquire({ key: `probe.connect:127.0.0.1:${echo.port}`, cost: 1, limits: [], holdMs: 1000 });
      assert.deepEqual(grant, { granted: true, permit: 'granted' }, 'the listener echoed what the probe wrote');
      const other = echo.port === 65535 ? echo.port - 1 : echo.port + 1;
      await assert.rejects(limiter.acquire({ key: `probe.connect:127.0.0.1:${other}`, cost: 1, limits: [], holdMs: 1000 }), (error: Error) => {
        assert.ok(error.message.includes(`127.0.0.1:${other} is not an address in this module's settings`), error.message);
        return true;
      });
    });
    assert.equal(echo.accepted(), 1);
  } finally {
    await echo.close();
  }
});

test('connect refuses an address setting that is not a URL, by its name, without its value, and writes nothing', async () => {
  const at = await probeProject();
  const before = readFileSync(join(at.dir, '.lf/secrets.yaml'), 'utf8');
  const connected = await at.run('connect', WRITTEN, '--yes', '--setting', 'target=nonsense');
  assert.equal(connected.code, 1, connected.out);
  assert.ok(
    connected.out.includes(
      'limiter=@acme/probe: the setting "target" gives the address it connects to, but its value is not a URL with a host (scheme://host[:port]/…). The value is not shown. (ADDRESS_SETTING_INVALID)',
    ),
    connected.out,
  );
  assert.ok(!connected.out.includes('nonsense'), connected.out);
  assert.equal(readFileSync(join(at.dir, '.lf/secrets.yaml'), 'utf8'), before, 'the secrets file is unchanged');
});

test('check reads what an installed limiter declares and the roots its operator names, opening no connection', async () => {
  const echo = await echoing();
  try {
    const at = await probeProject();
    const unset = await at.run('check');
    assert.equal(unset.code, 0, `the address setting is optional: ${unset.out}`);
    const secrets = join(at.dir, '.lf/secrets.yaml');
    const before = readFileSync(secrets, 'utf8');
    appendFileSync(secrets, `\nlimiter_probe:\n  module: ${WRITTEN}\n  target: tcp://127.0.0.1:${echo.port}\n  lf_tls_roots: no-such-roots.pem\n`);
    const checked = await at.run('check');
    assert.equal(checked.code, 1, checked.out);
    assert.match(checked.out, /^limiter=@acme\/probe: lf_tls_roots names no-such-roots\.pem, which cannot be read: .* \(TLS_ROOTS_INVALID\)$/m);

    // The probe connects to the listener while its manifest is read: check must lend it nothing.
    writeFileSync(secrets, `${before}\nlimiter_probe:\n  module: ${WRITTEN}\n  target: tcp://127.0.0.1:${echo.port}\n  manifest_connects: 127.0.0.1:${echo.port}\n`);
    const reading = await at.run('check');
    assert.equal(reading.code, 1, reading.out);
    assert.ok(reading.out.includes('manifest: this command lends no connections'), reading.out);
    assert.equal(echo.accepted(), 0, 'check opened no connection');
  } finally {
    await echo.close();
  }
});

test('connect asks for an address setting as a secret and never shows its value, though the module declares it not secret', async () => {
  const at = await probeProject({ target: 'tcp://probe-user:made-up-password@127.0.0.1:9' });
  const asked = await lf(at.dir, ['connect', WRITTEN], { env: at.env, answers: ['', ''] }).done;
  assert.equal(asked.code, 0, asked.out);
  assert.ok(asked.out.includes('an address to connect to (setting "target") [enter keeps the current one]: '), asked.out);
  assert.ok(!asked.out.includes('made-up-password') && !asked.out.includes('probe-user'), asked.out);
  const yes = await at.run('connect', WRITTEN, '--yes');
  assert.equal(yes.code, 0, yes.out);
  assert.ok(!yes.out.includes('made-up-password') && !yes.out.includes('probe-user'), yes.out);
  assert.match(readFileSync(join(at.dir, '.lf/secrets.yaml'), 'utf8'), /^ {2}target: tcp:\/\/probe-user:made-up-password@127\.0\.0\.1:9$/m, 'the value is kept');
});
