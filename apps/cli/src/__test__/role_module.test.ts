// An installed module that fills the limiter role, through the real binary: added from a fake
// registry, named by lf.yaml's `core: { limiter: "@acme/probe" }`, checked, connected, and asked
// by a run, a drain and the limiter's contract bridge. The module is the role probe
// (crates/module-component/tests/fixture/role-probe), a limiter that grants every call; its setting
// `target` is an address (default port 9), declared not secret; a key `probe.connect:<host>:<port>`
// makes it connect there, and a setting `manifest_connects: <host>:<port>` makes its manifest read
// connect there. It is built before the tests, never by them.

import assert from 'node:assert/strict';
import { appendFileSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { createServer, type Server } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';
import { RpcLimiter } from 'movement-engine/services/limiter/rpc_limiter';

import { startFakeRegistry, type FakeRegistry } from './fake_registry';
import { project } from './example';
import { lf } from './interactive';
import { lfBinary } from './lf_bin';
import { roleModuleProject, type RoleModuleProject } from './role_module';

const PROBE = join(resolve(__dirname, '../../../..'), 'crates/module-component/tests/fixture/role-probe/role-probe.wasm');
const WRITTEN = 'limiter=@acme/probe';
const MANIFEST = { name: '@acme/probe', protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], role: 'limiter', capabilities: ['connect'] };

const opened: RoleModuleProject[] = [];
const registries: FakeRegistry[] = [];
after(async () => {
  await Promise.all([...opened.map((p) => p.close()), ...registries.map((r) => r.close())]);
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

const GOOGLE_CREDENTIAL = JSON.stringify([
  {
    name: 'gsa',
    kind: 'jwtBearer',
    fields: [{ name: 'client_email', secret: false }, { name: 'private_key' }],
    jwtBearer: {
      key: 'private_key',
      algorithm: 'RS256',
      claims: { iss: { field: 'client_email' }, scope: { text: 'https://www.googleapis.com/auth/cloud-platform' } },
      audience: 'tokenAddress',
      statementSeconds: 300,
      tokenAddress: [{ text: 'https://oauth2.googleapis.com/token' }],
      statementIn: 'assertionForm',
      answer: { token: 'access_token', expiresIn: 'expires_in' },
    },
  },
]);

test("connect of a role module that declares a jwtBearer credential refuses a private key typed into the module's own setting, and writes nothing", async () => {
  const GOOGLE_HOST = 'oauth2.googleapis.com';
  const made = await roleModuleProject({ wasm: PROBE, written: WRITTEN, manifest: { ...MANIFEST, reaches: [GOOGLE_HOST] }, listed: [GOOGLE_HOST] });
  opened.push(made);
  const secrets = join(made.dir, '.lf/secrets.yaml');
  appendFileSync(
    secrets,
    `\nlimiter_probe:\n  module: ${WRITTEN}\n  credentials: ${JSON.stringify(GOOGLE_CREDENTIAL)}\n  client_email: robot@example.test\n  private_key: not-shaped-like-one\n`,
  );
  const before = readFileSync(secrets, 'utf8');
  const connected = await made.run('connect', WRITTEN, '--yes', '--setting', 'target=-----BEGIN PRIVATE KEY-----\nnot-a-key\n-----END PRIVATE KEY-----');
  assert.equal(connected.code, 1, connected.out);
  assert.ok(
    connected.out.includes('PRIVATE_KEY_IN_FIELD: the field target holds a private key; limiter=@acme/probe is sent every field but private_key'),
    connected.out,
  );
  assert.ok(!connected.out.includes('not-a-key'), 'the value is never said');
  assert.equal(readFileSync(secrets, 'utf8'), before, 'the secrets file is unchanged');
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
  entry.manifest.role = 'wake';
  lock.modules = { 'wake=@acme/probe': entry };
  writeFileSync(join(at.dir, 'lf.lock'), `${JSON.stringify(lock, null, 2)}\n`);
  writeFileSync(join(at.dir, 'lf.yaml'), readFileSync(join(at.dir, 'lf.yaml'), 'utf8').replace('limiter: "@acme/probe"', 'wake: "@acme/probe"'));
  const checked = await at.run('check');
  assert.equal(checked.code, 1, checked.out);
  assert.ok(
    checked.out.includes('wake=@acme/probe fills the wake role. This release of listen-fire can run an installed module that fills a role only in the limiter, models, judge, ocr and files roles. (MODULE_ROLE_NOT_SUPPORTED)'),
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

test('connect does not ask about an address setting, which is optional, and never prints a value it is given, though the module declares it not secret', async () => {
  const at = await probeProject({ target: 'tcp://probe-user:made-up-password@127.0.0.1:9' });
  const asked = await lf(at.dir, ['connect', WRITTEN], { env: at.env, answers: [] }).done;
  assert.equal(asked.code, 0, asked.out);
  assert.ok(!asked.out.includes('(setting "target")'), asked.out);
  assert.ok(!asked.out.includes('made-up-password') && !asked.out.includes('probe-user'), asked.out);
  const yes = await at.run('connect', WRITTEN, '--yes');
  assert.equal(yes.code, 0, yes.out);
  assert.ok(!yes.out.includes('made-up-password') && !yes.out.includes('probe-user'), yes.out);
  const given = await at.run('connect', WRITTEN, '--yes', '--setting', 'target=tcp://probe-user:made-up-password@127.0.0.1:9');
  assert.equal(given.code, 0, given.out);
  assert.ok(!given.out.includes('made-up-password') && !given.out.includes('probe-user'), given.out);
  assert.match(readFileSync(join(at.dir, '.lf/secrets.yaml'), 'utf8'), /^ {2}target: tcp:\/\/probe-user:made-up-password@127\.0\.0\.1:9$/m, 'the value is kept');
});

test('an optional secret setting is not asked about without a terminal or under --yes, is not required, is not counted as at its default, and --setting gives it', async () => {
  const at = await probeProject({ target: 'tcp://127.0.0.1:9' });
  const piped = await lf(at.dir, ['connect', WRITTEN], { env: at.env, answers: [] }).done;
  assert.equal(piped.code, 0, piped.out);
  assert.ok(!piped.out.includes('(setting "probe_token")'), piped.out);
  assert.match(piped.out, /^limiter=@acme\/probe: 1 optional secret setting was not asked about \(no terminal, or --yes\); listen-fire connect limiter=@acme\/probe --setting <name>=<value> gives one$/m);
  // The one setting at its default is the tls roots one every module that reaches out has; the secret is not a second.
  assert.match(piped.out, /^limiter=@acme\/probe: 1 setting is at the default/m, 'a secret has no default to be left at');
  const yes = await at.run('connect', WRITTEN, '--yes');
  assert.equal(yes.code, 0, yes.out);
  assert.match(yes.out, /1 optional secret setting was not asked about/);

  const given = await at.run('connect', WRITTEN, '--yes', '--setting', 'probe_token=made-up-token');
  assert.equal(given.code, 0, given.out);
  assert.ok(!given.out.includes('made-up-token'), given.out);
  assert.doesNotMatch(given.out, /optional secret setting/, 'one that is held is not counted');
  assert.match(readFileSync(join(at.dir, '.lf/secrets.yaml'), 'utf8'), /^ {2}probe_token: made-up-token$/m);
});

test('modules show of an installed limiter says the role it fills, where it connects and whether it is set up, never a setting\'s value', async () => {
  const echo = await echoing();
  try {
    const at = await probeProject();
    const before = await at.run('modules', 'show', WRITTEN);
    assert.equal(before.code, 0, before.out);
    assert.match(before.out, /^fills the limiter role$/m);
    assert.match(before.out, /^connects to: the addresses in its setting target$/m);
    assert.match(before.out, /^set up: no: listen-fire connect limiter=@acme\/probe$/m);
    // An address setting is listed as a secret whatever the module declares.
    assert.match(before.out, /^settings: target \(secret, optional\), probe_token \(secret, optional\), lf_tls_roots \(optional\)$/m);
    assert.ok(!before.out.includes('This release of listen-fire') && !before.out.includes('does not work with'), before.out);

    const value = 'tcp://probe-user:made-up-password@127.0.0.1:9';
    const connected = await at.run('connect', WRITTEN, '--yes', '--setting', `target=${value}`);
    assert.equal(connected.code, 0, connected.out);
    const after = await at.run('modules', 'show', WRITTEN);
    assert.equal(after.code, 0, after.out);
    assert.match(after.out, /^set up: yes \(limiter_probe\)$/m);
    for (const secret of [value, 'made-up-password', 'probe-user']) assert.ok(!after.out.includes(secret), after.out);

    const json = await at.run('modules', 'show', WRITTEN, '--json');
    assert.equal(json.code, 0, json.out);
    const shown = JSON.parse(json.out);
    assert.equal(shown.role, 'limiter');
    assert.equal(shown.connects, true);
    assert.deepEqual(shown.addressSettings, ['target']);
    assert.equal(shown.setUp, true);
    assert.deepEqual(shown.settings, [
      { name: 'target', secret: true, optional: true },
      { name: 'probe_token', secret: true, optional: true },
      { name: 'lf_tls_roots', secret: false, optional: true },
    ]);
    assert.equal(shown.install, 'limiter_probe');
    assert.equal(shown.runs, true);
    assert.ok(!json.out.includes('made-up-password'), json.out);

    // The probe connects to the listener while its manifest is read: show must lend it nothing.
    appendFileSync(join(at.dir, '.lf/secrets.yaml'), `  manifest_connects: 127.0.0.1:${echo.port}\n`);
    const lent = await at.run('modules', 'show', WRITTEN);
    assert.equal(lent.code, 0, lent.out);
    assert.match(lent.out, /^settings: the module did not answer its manifest: .*this command lends no connections/m);
    assert.equal(echo.accepted(), 0, 'show opened no connection');
  } finally {
    await echo.close();
  }
});

test('modules show of an installed limiter whose module does not answer its manifest still says what the lock holds, naming why', async () => {
  const at = await probeProject({ target: 'tcp://127.0.0.1:9' });
  // The probe's manifest then names the slot models, so the answer is refused.
  appendFileSync(join(at.dir, '.lf/secrets.yaml'), '  slot: models\n');
  const text = await at.run('modules', 'show', WRITTEN);
  assert.equal(text.code, 0, text.out);
  assert.match(text.out, /^limiter=@acme\/probe \(limiter role module\)$/m);
  assert.match(text.out, /^version 1\.0\.0, from /m);
  assert.match(text.out, /^reaches: nothing$/m);
  assert.match(text.out, /^fills the limiter role$/m);
  assert.match(text.out, /^settings: the module did not answer its manifest: .+$/m, text.out);
  assert.match(text.out, /^set up: yes \(limiter_probe\)$/m);
  assert.ok(!text.out.includes('tcp://127.0.0.1:9') && !text.out.includes('target ('), text.out);
  const json = await at.run('modules', 'show', WRITTEN, '--json');
  assert.equal(json.code, 0, json.out);
  const shown = JSON.parse(json.out);
  assert.equal(shown.role, 'limiter');
  assert.equal(shown.version, '1.0.0');
  assert.equal(shown.runs, true);
  assert.equal(shown.connects, true);
  assert.equal(shown.setUp, true);
  assert.equal(shown.install, 'limiter_probe');
  assert.equal(typeof shown.manifest_error, 'string');
  assert.ok(shown.manifest_error.length > 0);
  assert.equal(shown.settings, undefined);
  assert.ok(text.out.includes(shown.manifest_error), 'text and JSON carry the same reason');
});

test('credential add of an installed limiter says it takes no user credential and connect sets it up', async () => {
  const at = await probeProject();
  const added = await at.run('credential', 'add', '--module', WRITTEN, 'k1');
  assert.equal(added.code, 1, added.out);
  assert.ok(added.out.includes('limiter=@acme/probe fills the limiter role and takes no user credential: listen-fire connect limiter=@acme/probe sets it up'), added.out);
  assert.ok(!added.out.includes('MODULE_ROLE_NOT_SUPPORTED'), added.out);
});

// Long and unlike anything else printed, so finding it in the output can only be a leak.
const PUSH_TOKEN = 'role-probe-push-token-3f9a1c';

/** A folder `modules publish` reads, holding the probe as its component, its package's lf object holding `fields`. */
function probeFolder(fields: Record<string, unknown>): string {
  const folder = mkdtempSync(join(tmpdir(), 'lf-role-probe-folder-'));
  copyFileSync(PROBE, join(folder, 'role-probe.wasm'));
  writeFileSync(join(folder, 'package.json'), JSON.stringify({ name: 'probe', version: '1.0.0', lf: { component: 'role-probe.wasm', ...fields } }));
  return folder;
}

async function publishingProbe(fields: Record<string, unknown>): Promise<{ code: number; out: string; registry: FakeRegistry }> {
  const registry = await startFakeRegistry({ pushPassword: PUSH_TOKEN });
  registries.push(registry);
  const folder = probeFolder(fields);
  const port = registry.address.split(':')[1] ?? '';
  const env = { LF_CACHE_DIR: mkdtempSync(join(tmpdir(), 'lf-role-probe-cache-')), [`LF_REGISTRY_TOKEN_127_0_0_1___${port}`]: PUSH_TOKEN };
  const published = await lf(folder, ['modules', 'publish', folder, '--to', `${registry.address}/acme/probe`], { env }).done;
  return { ...published, registry };
}

/** The module manifest the registry holds at `tag` of acme/probe, read with a token of its own. */
async function pushedManifest(registry: FakeRegistry, tag: string): Promise<string> {
  const repository = 'acme/probe';
  const tokenAnswer = await fetch(`http://${registry.address}/token?service=${registry.address}&scope=${encodeURIComponent(`repository:${repository}:pull`)}`);
  const body: unknown = await tokenAnswer.json();
  if (typeof body !== 'object' || body === null || !('token' in body) || typeof body.token !== 'string') throw new Error('no token');
  const headers = { authorization: `Bearer ${body.token}`, accept: 'application/vnd.oci.image.manifest.v1+json' };
  const held: unknown = await (await fetch(`http://${registry.address}/v2/${repository}/manifests/${tag}`, { headers })).json();
  if (typeof held !== 'object' || held === null || !('annotations' in held)) throw new Error('no annotations');
  const { annotations } = held;
  if (typeof annotations !== 'object' || annotations === null || !('io.github.listen-fire.module' in annotations)) throw new Error('no module manifest');
  const annotation = annotations['io.github.listen-fire.module'];
  if (typeof annotation !== 'string') throw new Error('the module manifest is not text');
  return annotation;
}

test('modules publish of a limiter says it fills the role and may open connections, and pushes its role and capability', async () => {
  const published = await publishingProbe({ name: '@acme/probe', role: 'limiter', capabilities: ['connect'] });
  assert.equal(published.code, 0, published.out);
  assert.match(published.out, /^It fills the limiter role\.$/m);
  assert.match(published.out, /^It may open connections, only to addresses its operator gives in its settings\.$/m);
  assert.ok(!published.out.includes(PUSH_TOKEN), published.out);
  const manifest = await pushedManifest(published.registry, '1.0.0');
  assert.ok(manifest.includes('"role":"limiter"'), manifest);
  assert.ok(manifest.includes('"capabilities":["connect"]'), manifest);
});

test('modules publish of the limiter probe refuses a package that says another role, no capability or no role, and pushes nothing', async () => {
  for (const [lfFields, code] of [
    [{ name: '@acme/probe', role: 'models', capabilities: ['connect'] }, 'MODULE_CONTRACT_MISMATCH'],
    [{ name: '@acme/probe', role: 'limiter', capabilities: [] }, 'MODULE_CAPABILITIES_MISMATCH'],
    [{ name: '@acme/probe', capabilities: ['connect'] }, 'MODULE_CONTRACT_MISMATCH'],
  ] as const) {
    const refused = await publishingProbe(lfFields);
    assert.equal(refused.code, 1, `${JSON.stringify(lfFields)}: ${refused.out}`);
    assert.ok(refused.out.includes(code), `${JSON.stringify(lfFields)}: ${refused.out}`);
    assert.deepEqual(refused.registry.requests, [], JSON.stringify(lfFields));
  }
});

test('modules publish of the limiter probe under another name is refused by the name its manifest gives, and pushes nothing', async () => {
  const refused = await publishingProbe({ name: '@acme/other', role: 'limiter', capabilities: ['connect'] });
  assert.equal(refused.code, 1, refused.out);
  assert.ok(refused.out.includes("limiter=@acme/other's manifest names the module @acme/probe, not @acme/other"), refused.out);
  assert.deepEqual(refused.registry.requests, []);
});

test('add of a limiter says it may open connections, and its last line is the connect that sets it up', async () => {
  const at = await probeProject(undefined, false);
  const added = await at.run('add', WRITTEN, '--yes');
  assert.equal(added.code, 0, added.out);
  assert.match(added.out, /^It fills the limiter role\.$/m);
  assert.match(added.out, /^It may open connections, only to addresses you give it in its settings\.$/m);
  assert.equal(added.out.trim().split('\n').at(-1), 'next: listen-fire connect limiter=@acme/probe');
});

test('a project that still names the Node limiter postgres_limiter is refused by name, by check and by run, before any module starts', () => {
  const dir = project();
  const started = join(dir, 'started');
  mkdirSync(join(dir, 'externals', 'postgres_limiter'), { recursive: true });
  writeFileSync(
    join(dir, 'externals', 'postgres_limiter', 'lf-external.yaml'),
    ['name: postgres_limiter', 'kind: core', 'slot: limiter', `command: [sh, -c, ${JSON.stringify(`date > ${started}`)}]`, ''].join('\n'),
  );
  appendFileSync(join(dir, 'lf.yaml'), '\ncore:\n  limiter: postgres_limiter\n');
  const refusal =
    'core.limiter: postgres_limiter is the Postgres limiter that ran as a Node process before listen-fire 0.18. It is now an installed module: run listen-fire add limiter=@lf/postgres, then listen-fire connect limiter=@lf/postgres, and write core: { limiter: "@lf/postgres" }. (LIMITER_NODE_RETIRED)';
  for (const args of [['check'], ['run', '--event', 'events/company_created.json']]) {
    const refused = spawnSync(lfBinary(), args, { cwd: dir, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1' } });
    assert.equal(refused.status, 1, `${args[0]}: ${refused.stdout}${refused.stderr}`);
    assert.ok(refused.stderr.includes(refusal), `${args[0]}: ${refused.stdout}${refused.stderr}`);
  }
  assert.equal(existsSync(started), false, 'the refused project started its module');
});
