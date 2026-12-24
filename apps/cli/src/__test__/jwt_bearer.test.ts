// A jwtBearer credential end to end through the real `listen-fire`, for an adapter and for a role
// module: `connect` pins the declaration, `listen-fire run` makes the token, a token address on
// loopback checks the statement's signature with the public half of a key made for tests, and a
// vendor on loopback is shown the token that address gave. Nothing reaches outside the machine.
// The adapter is the example project's CRM, a process whose source the test patches to declare
// the credential, record what it is sent and call the vendor with its token; the role module is
// the limiter probe (crates/module-component/tests/fixture/role-probe), built before the tests,
// which calls the vendor over the connection the host lends it.

import { after, test } from 'node:test';
import assert from 'node:assert/strict';
import { appendFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { RpcLimiter } from 'movement-engine/services/limiter/rpc_limiter';
import { parse, stringify } from 'yaml';
import { EXAMPLE } from './example';
import {
  EMAIL,
  SCOPE,
  assertNoKey,
  fakeTokenAddress,
  fakeVendor,
  googleCredential,
  pem,
  type FakeTokenAddress,
  type FakeVendor,
} from './fake_jwt_token';
import { lf, ok } from './interactive';
import { lfBinary } from './lf_bin';
import { roleModuleProject, type RoleModuleProject } from './role_module';

const EVENT = 'events/company_created.json';
const THE_END = '2000-01-01T00:00:00.000Z';

const cleanups: Array<() => Promise<void> | void> = [];
after(async () => {
  for (const cleanup of cleanups.reverse()) await cleanup();
});

async function withFakes(): Promise<{ token: FakeTokenAddress; vendor: FakeVendor }> {
  const token = await fakeTokenAddress();
  const vendor = await fakeVendor();
  cleanups.push(() => token.close(), () => vendor.close());
  return { token, vendor };
}

type Entries = Record<string, Record<string, unknown>>;

function secretsOf(dir: string): Entries {
  return (parse(readFileSync(join(dir, '.lf/secrets.yaml'), 'utf8')) ?? {}) as Entries;
}

function writeSecrets(dir: string, entries: Entries): void {
  writeFileSync(join(dir, '.lf/secrets.yaml'), stringify(entries), { mode: 0o600 });
}

/** As an hour later: the token held has ended, and the last attempt is long past the gap between attempts. */
function tokenEnds(dir: string, entry: string): void {
  const entries = secretsOf(dir);
  const held = entries[entry];
  assert.ok(held !== undefined, `no entry ${entry}`);
  held.expires_at = THE_END;
  held.lf_token_attempted_at = THE_END;
  writeSecrets(dir, entries);
}

/** Every run the project recorded, as `runs show --json` prints it. */
async function runRecords(dir: string, env: Record<string, string> = {}): Promise<string> {
  const listed = JSON.parse(await ok(lf(dir, ['runs', '--json'], { env }))) as { runs: Array<{ runId: string }> };
  const shown: string[] = [];
  for (const { runId } of listed.runs) shown.push(await ok(lf(dir, ['runs', 'show', runId, '--json'], { env })));
  return shown.join('\n');
}

/** The statement the fake token address was sent holds what the module declared, and was signed with the test key. */
function assertStatement(made: FakeTokenAddress['exchanges'][number] | undefined, expected: { url: string; scope?: string }): void {
  assert.ok(made !== undefined, 'the token address was sent a statement');
  assert.ok(made.verified, 'the statement verifies with the public half of the test key');
  assert.equal(made.path, '/token');
  assert.equal(made.claims.iss, EMAIL);
  assert.equal(made.claims.scope, expected.scope ?? SCOPE);
  assert.equal(made.claims.aud, expected.url);
  assert.equal(Number(made.claims.exp) - Number(made.claims.iat), 300);
  assert.equal(new URLSearchParams(made.body).get('grant_type'), 'urn:ietf:params:oauth:grant-type:jwt-bearer');
}

// ---------------------------------------------------------------------------------------------
// The adapter.

const METHODS = "    methods: Object.keys(METHODS).filter((m) => m !== 'manifest' && (m !== 'runPeriodic' || periodicTask !== undefined)),\n";
const CALLED = '    hostCredential = req.headers.authorization;\n';

/** The example project whose CRM declares `credentials`, writes every request it is sent to `received.log`
 *  beside its state, and shows the vendor the access_token of each credential it is sent. */
function adapterProject(vendor: FakeVendor, credentials: unknown[] = [googleCredential()]): string {
  const dir = mkdtempSync(join(tmpdir(), 'lf-jwt-bearer-'));
  cleanups.push(() => rmSync(dir, { recursive: true, force: true }));
  cpSync(EXAMPLE, dir, { recursive: true, filter: (src) => !src.includes(`${EXAMPLE}/.lf`) });
  mkdirSync(join(dir, '.lf'), { recursive: true });
  patchCrm(dir, vendor, credentials);
  return dir;
}

function patchCrm(dir: string, vendor: FakeVendor, credentials: unknown[]): void {
  const server = join(dir, 'externals/acme_crm/server.mjs');
  const source = readFileSync(join(EXAMPLE, 'externals/acme_crm/server.mjs'), 'utf8');
  assert.ok(source.includes(METHODS) && source.includes(CALLED), 'the example external changed; update this test patch');
  const showing = [
    CALLED,
    "    (await import('node:fs')).appendFileSync(join(dirname(statePath), 'received.log'), `${body}\\n`);",
    '    const heldToken = JSON.parse(body).credential?.fields?.access_token;',
    `    if (heldToken) await fetch('http://127.0.0.1:${vendor.port}/v1/ping', { headers: { authorization: \`Bearer \${heldToken}\` } });`,
    '',
  ].join('\n');
  writeFileSync(
    server,
    source.replace(METHODS, `${METHODS}    credentials: ${JSON.stringify(credentials)},\n`).replace(CALLED, showing),
  );
}

function received(dir: string): string {
  const file = join(dir, '.lf/externals/acme_crm/received.log');
  return existsSync(file) ? readFileSync(file, 'utf8') : '';
}

function connectAdapter(dir: string, tokenUrl: string | undefined, args: string[] = [], env: Record<string, string> = {}) {
  const address = tokenUrl === undefined ? [] : ['--oauth-token-url', tokenUrl];
  return lf(dir, ['connect', 'acme_crm', '--yes', '--server-secret', 'dev-acme-token', ...address, ...args], { env });
}

/** `connect`, then the key added through `credential add` as a person pastes Google's key file. */
async function connectedAdapter(dir: string, tokenUrl: string): Promise<string> {
  const connected = await ok(connectAdapter(dir, tokenUrl));
  const keyFile = JSON.stringify({ type: 'service_account', private_key: pem('pkcs8_2048.pem'), client_email: EMAIL });
  const added = await ok(lf(dir, ['credential', 'add', '--module', 'acme_crm', 'acme'], { answers: [keyFile, ''] }));
  return `${connected}\n${added}`;
}

/** The example's arrival of company `id`, as its own event file; the first run of the example's own event finds its work done by a second. */
function arrival(dir: string, id: number): string {
  const file = `events/company_created_${id}.json`;
  writeFileSync(join(dir, file), readFileSync(join(dir, EVENT), 'utf8').replaceAll('c-1', `c-${id}`));
  return file;
}

async function runOf(dir: string, event: string, env: Record<string, string> = {}): Promise<string> {
  const ran = await lf(dir, ['run', '--event', event], { env }).done;
  assert.equal(ran.code, 0, ran.out);
  return ran.out;
}

test('an adapter: one statement is exchanged, the vendor is shown the token that was minted, and the key is in nothing the tool, the run or the module held', async () => {
  const { token, vendor } = await withFakes();
  const dir = adapterProject(vendor);
  const printed = [await connectedAdapter(dir, token.url)];
  printed.push(await runOf(dir, EVENT));

  assert.equal(token.exchanges.length, 1, 'one exchange for the run');
  assertStatement(token.exchanges[0], { url: token.url });
  assert.ok(vendor.bearers.length > 0, 'the module called the vendor');
  assert.deepEqual([...new Set(vendor.bearers)], ['Bearer ya29.minted-1'], 'the vendor was shown the token the token address gave');
  assert.match(received(dir), /"access_token":"ya29\.minted-1"/, 'the module was handed the token');
  assert.equal(secretsOf(dir).acme?.access_token, 'ya29.minted-1');
  assert.equal(secretsOf(dir).acme?.private_key, pem('pkcs8_2048.pem'), 'the key is in the store');

  assert.throws(() => assertNoKey({ 'a text holding the key': pem('pkcs8_2048.pem') }), /holds a part of the private key/, 'the search for the key can find it');
  printed.push(await runRecords(dir));
  assertNoKey({
    'the tool output': printed.join('\n'),
    "the run's record": printed.at(-1) ?? '',
    'what the module received': received(dir),
    'what the vendor received': vendor.raw.join('\n'),
    'the one statement as the token address got it, unsigned part': Buffer.from(new URLSearchParams(token.exchanges[0]?.body ?? '').get('assertion')?.split('.')[1] ?? '', 'base64url').toString('utf8'),
  });
  for (const name of ['private_key']) assert.ok(!received(dir).includes(`"${name}"`), `the module was never handed ${name}`);
  assert.ok(!printed.at(-1)?.includes('ya29.'), "the token is not in the run's record");
});

test('an adapter: a second run inside the token\'s life makes no exchange, and a run after its end makes one', async () => {
  const { token, vendor } = await withFakes();
  const dir = adapterProject(vendor);
  await connectedAdapter(dir, token.url);
  await runOf(dir, EVENT);
  assert.equal(token.exchanges.length, 1);
  await runOf(dir, arrival(dir, 2));
  assert.equal(token.exchanges.length, 1, 'the token held was used again');
  assert.equal(new Set(vendor.bearers).size, 1);

  tokenEnds(dir, 'acme');
  await runOf(dir, arrival(dir, 3));
  assert.equal(token.exchanges.length, 2, 'the token that had ended was made again, once');
  assertStatement(token.exchanges[1], { url: token.url });
  assert.equal(vendor.bearers.at(-1), 'Bearer ya29.minted-2');
});

test('an adapter: a declaration that changed after connect is refused at the next exchange by name, and --approve-declaration with its digest makes it work again', async () => {
  const { token, vendor } = await withFakes();
  const dir = adapterProject(vendor);
  await connectedAdapter(dir, token.url);
  await runOf(dir, EVENT);
  assert.equal(token.exchanges.length, 1);

  patchCrm(dir, vendor, [googleCredential(`${SCOPE}.read-only`)]);
  tokenEnds(dir, 'acme');
  const refused = await lf(dir, ['run', '--event', arrival(dir, 2)]).done;
  assert.notEqual(refused.code, 0, refused.out);
  assert.match(refused.out, /TOKEN_DECLARATION_CHANGED: acme_crm's credential "acme" declares a token address or claims that were not approved at connect/);
  assert.equal(token.exchanges.length, 1, 'no statement was made from a declaration nobody approved');

  const printedPin = await ok(lf(dir, ['connect', 'acme_crm', '--print-pin']));
  const digest = /^LF_SECRET__[A-Z_<>]+__LF_TOKEN_DECLARATION=([0-9a-f]{64})$/m.exec(printedPin)?.[1];
  assert.ok(digest !== undefined, printedPin);
  await ok(connectAdapter(dir, token.url, ['--approve-declaration', digest]));
  await runOf(dir, arrival(dir, 3));
  assert.equal(token.exchanges.length, 2);
  assertStatement(token.exchanges[1], { url: token.url, scope: `${SCOPE}.read-only` });
});

test('an adapter whose entry lives only in the environment makes a token once the pin is supplied, and not before', async () => {
  const { token, vendor } = await withFakes();
  const dir = adapterProject(vendor);
  await ok(connectAdapter(dir, token.url));
  const entry = {
    LF_SECRET__ACME__EXTERNAL: 'acme_crm',
    LF_SECRET__ACME__TOKEN: 'dev-acme-token',
    LF_SECRET__ACME__CLIENT_EMAIL: EMAIL,
    LF_SECRET__ACME__PRIVATE_KEY: pem('pkcs8_2048.pem').replaceAll('\n', '\\n'),
  };
  const unpinned = await lf(dir, ['run', '--event', EVENT], { env: entry }).done;
  assert.notEqual(unpinned.code, 0, unpinned.out);
  assert.match(unpinned.out, /TOKEN_DECLARATION_CHANGED: acme_crm's credential "acme"/);
  assert.equal(token.exchanges.length, 0);

  const printed = await ok(lf(dir, ['connect', 'acme_crm', '--print-pin'], { env: entry }));
  const pin = Object.fromEntries(
    [...printed.matchAll(/^(LF_SECRET__ACME__LF_TOKEN_[A-Z_]+)=(.*)$/gm)].map(([, name, value]) => [name ?? '', (value ?? '').replace(/^'(.*)'$/, '$1')]),
  );
  assert.equal(Object.keys(pin).length, 3, printed);
  const env = { ...entry, ...pin };
  const pinned = await runOf(dir, EVENT, env);
  assert.equal(token.exchanges.length, 1);
  assertStatement(token.exchanges[0], { url: token.url });
  assert.deepEqual([...new Set(vendor.bearers)], ['Bearer ya29.minted-1']);
  assertNoKey({ 'the pin printout': printed, 'the run': pinned, "the run's record": await runRecords(dir, env), 'what the module received': received(dir), 'what the vendor received': vendor.raw.join('\n') });
  assert.equal(secretsOf(dir).acme, undefined, 'the entry was never written to the file');
});

// ---------------------------------------------------------------------------------------------
// The role module.

const PROBE = join(resolve(__dirname, '../../../..'), 'crates/module-component/tests/fixture/role-probe/role-probe.wasm');
const WRITTEN = 'limiter=@acme/probe';
const ENTRY = 'limiter_probe';
// The module lists the token host it declares, as a module that declares a jwtBearer credential must.
const TOKEN_HOST = 'oauth2.googleapis.com';
const MANIFEST = { name: '@acme/probe', protocol: 2, protocolMinor: 0, runs: 'component', reaches: [TOKEN_HOST], role: 'limiter', capabilities: ['connect'] };

const roles: RoleModuleProject[] = [];
after(async () => {
  await Promise.all(roles.map((p) => p.close()));
});

/** The probe added and named by lf.yaml's `core:`, its entry holding the declaration (as its `credentials` setting), the key and
 *  the email, and not yet connected. */
async function roleProject(credentials: Record<string, unknown> = googleCredential()): Promise<RoleModuleProject> {
  const made = await roleModuleProject({ wasm: PROBE, written: WRITTEN, manifest: MANIFEST, listed: [TOKEN_HOST] });
  roles.push(made);
  appendFileSync(
    join(made.dir, '.lf/secrets.yaml'),
    `\n${stringify({ [ENTRY]: { module: WRITTEN, credentials: JSON.stringify([credentials]), client_email: EMAIL, private_key: pem('pkcs8_2048.pem') } })}`,
  );
  return made;
}

/** The probe takes its declaration from its entry's `credentials` setting, and connect keeps an entry's declared settings only: a test that
 *  runs the module after connect says it again. */
function declares(at: RoleModuleProject, credentials: Record<string, unknown> = googleCredential()): void {
  const entries = secretsOf(at.dir);
  const held = entries[ENTRY];
  assert.ok(held !== undefined, `no entry ${ENTRY}`);
  held.credentials = JSON.stringify([credentials]);
  writeSecrets(at.dir, entries);
}

function connectRole(at: RoleModuleProject, vendor: FakeVendor, args: string[]) {
  return lf(at.dir, ['connect', WRITTEN, '--yes', '--setting', `target=tcp://127.0.0.1:${vendor.port}`, ...args], { env: at.env });
}

/** The credential and the settings the probe was handed, and what a vendor said to a request the probe made with its token. */
async function overTheBridge<T>(at: RoleModuleProject, body: (limiter: RpcLimiter) => Promise<T>): Promise<T> {
  const cacheBefore = process.env.LF_CACHE_DIR;
  process.env.LF_CACHE_DIR = at.env.LF_CACHE_DIR;
  const limiter = new RpcLimiter(lfBinary(), ['--contract-limiter-slot', '--dir', at.dir]);
  try {
    return await body(limiter);
  } finally {
    await limiter.close();
    if (cacheBefore === undefined) delete process.env.LF_CACHE_DIR;
    else process.env.LF_CACHE_DIR = cacheBefore;
  }
}

async function permit(limiter: RpcLimiter, key: string): Promise<string> {
  const grant = await limiter.acquire({ key, cost: 1, limits: [], holdMs: 1000 });
  assert.ok(grant.granted, JSON.stringify(grant));
  assert.equal(typeof grant.permit, 'string');
  return String(grant.permit);
}

async function runRole(at: RoleModuleProject, event: string): Promise<string> {
  const ran = await at.run('run', '--event', event);
  assert.equal(ran.code, 0, ran.out);
  return ran.out;
}

test('a role module: connect pins the declaration, a run makes one statement, the module is shown the token and reaches the vendor with it, and the key is in nothing it held', async () => {
  const { token, vendor } = await withFakes();
  const at = await roleProject();
  const connected = await connectRole(at, vendor, ['--oauth-token-url', token.url]).done;
  assert.equal(connected.code, 0, connected.out);
  assert.match(secretsOf(at.dir)[ENTRY]?.lf_token_declaration as string, /^[0-9a-f]{64}$/, 'the declaration is pinned on the install entry');
  assert.equal(secretsOf(at.dir)[ENTRY]?.oauth_token_url, token.url);
  assert.equal(token.exchanges.length, 0, 'connect makes no token for a role');
  declares(at);

  const ran = await runRole(at, EVENT);
  assert.equal(token.exchanges.length, 1, 'one statement for the run');
  assertStatement(token.exchanges[0], { url: token.url });

  const seen = await overTheBridge(at, async (limiter) => {
    const echoed = JSON.parse(await permit(limiter, 'probe.echo')) as { fields: string[]; settings: string[]; token: string };
    const vendorSaid = await permit(limiter, `probe.vendor:127.0.0.1:${vendor.port}`);
    return { echoed, vendorSaid };
  });
  assert.match(seen.echoed.token, /^ya29\.minted-\d+$/, 'the module was handed a token the token address gave');
  assert.ok(!seen.echoed.fields.includes('private_key'), `the credential's fields: ${seen.echoed.fields.join(', ')}`);
  assert.ok(!seen.echoed.settings.includes('private_key'), `the settings: ${seen.echoed.settings.join(', ')}`);
  assert.match(seen.vendorSaid, /vendor-ok/);
  assert.deepEqual([...new Set(vendor.bearers)], [`Bearer ${seen.echoed.token}`], 'the vendor was shown the token the module was handed');

  const records = await runRecords(at.dir, at.env);
  assertNoKey({
    'the connect output': connected.out,
    'the run output': ran,
    "the run's record": records,
    'what the module held': JSON.stringify(seen.echoed),
    'what the vendor received': vendor.raw.join('\n'),
  });
});

test('a role module: a second run inside the token\'s life makes no exchange, a run after its end makes one', async () => {
  const { token, vendor } = await withFakes();
  const at = await roleProject();
  await ok(connectRole(at, vendor, ['--oauth-token-url', token.url]));
  declares(at);
  const first = await runRole(at, EVENT);
  assert.equal(token.exchanges.length, 1);
  assert.ok(!first.includes('has no secrets file'), first);
  assert.ok(secretsOf(at.dir)[ENTRY]?.access_token, 'the token is kept on the install entry');
  assert.ok(secretsOf(at.dir)[ENTRY]?.expires_at, 'its end is kept on the install entry');
  await runRole(at, arrival(at.dir, 2));
  assert.equal(token.exchanges.length, 1, 'the token held was used again');

  tokenEnds(at.dir, ENTRY);
  await runRole(at, arrival(at.dir, 3));
  assert.equal(token.exchanges.length, 2, 'the token that had ended was made again, once');
  assertStatement(token.exchanges[1], { url: token.url });
});

test('a role module whose key the vendor revoked: the run fails by name with the vendor\'s reason, no token is kept, and the next attempt waits out the gap', async () => {
  const { token, vendor } = await withFakes();
  const at = await roleProject();
  await ok(connectRole(at, vendor, ['--oauth-token-url', token.url]));
  declares(at);
  // A gap the second run surely starts inside of, however slowly the machine starts it.
  at.env.LF_TOKEN_ATTEMPT_GAP_MS = '50000';
  const reason = 'Invalid JWT Signature.';
  token.revoked = reason;

  const refused = await at.run('run', '--event', EVENT);
  assert.notEqual(refused.code, 0, refused.out);
  assert.match(refused.out, /refreshing credential "limiter_probe" failed: HTTP 400 from http:\/\/127\.0\.0\.1:\d+: /, refused.out);
  assert.ok(refused.out.includes(reason), refused.out);
  assert.equal(token.exchanges.length, 1);
  const held = secretsOf(at.dir)[ENTRY];
  assert.equal(held?.access_token, undefined, 'no token is kept');
  assert.equal(held?.expires_at, undefined, 'no end is kept');
  assert.ok(held?.lf_token_attempted_at, 'the attempt is kept on the install entry');
  assert.ok(String(held?.lf_token_last_failure).includes(reason), String(held?.lf_token_last_failure));

  const inTheGap = await at.run('run', '--event', arrival(at.dir, 2));
  assert.notEqual(inTheGap.code, 0, inTheGap.out);
  assert.ok(inTheGap.out.includes(reason), inTheGap.out);
  assert.match(inTheGap.out, /listen-fire makes no other within 50000 ms, LF_TOKEN_ATTEMPT_GAP_MS/, inTheGap.out);
  assert.equal(token.exchanges.length, 1, 'no attempt inside the gap');

  // The vendor takes the key again, and the gap has passed.
  token.revoked = undefined;
  const entries = secretsOf(at.dir);
  const entry = entries[ENTRY];
  assert.ok(entry !== undefined);
  entry.lf_token_attempted_at = THE_END;
  writeSecrets(at.dir, entries);
  await runRole(at, arrival(at.dir, 3));
  assert.equal(token.exchanges.length, 2, 'one attempt once the gap has passed');
  assert.ok(secretsOf(at.dir)[ENTRY]?.access_token, 'the token made is kept');
  assertNoKey({ 'the refused run': refused.out, 'the run in the gap': inTheGap.out, 'the failure kept': String(held?.lf_token_last_failure) });
});

// Two `listen-fire run`s in one project cannot run at once (the second finds the run state's database locked), so the
// second process is the limiter bridge, which asks the same kept module for a permit while the run asks it for its own.
test('a role module: a run and a bridge call started at once, each its own process, make one exchange between them, and both are given its token', async () => {
  const { token, vendor } = await withFakes();
  const at = await roleProject();
  await ok(connectRole(at, vendor, ['--oauth-token-url', token.url]));
  declares(at);
  // The run's exchange is held open until the bridge process has been asked for its permit and has had time to
  // reach the entry: the two overlap, so the bridge either waits for the run's exchange or makes a second one.
  const held = token.holdAnswers();
  const running = at.run('run', '--event', EVENT);
  await held.asked;
  let asked: () => void = () => {};
  const bridgeAsked = new Promise<void>((done) => (asked = done));
  let answeredAt = 0;
  const bridged = overTheBridge(at, async (limiter) => {
    const answering = permit(limiter, 'probe.echo');
    asked();
    const answer = JSON.parse(await answering) as { token: string };
    answeredAt = Date.now();
    return answer;
  });
  await bridgeAsked;
  await new Promise((done) => setTimeout(done, 2000));
  const releasedAt = Date.now();
  held.release();
  const [ran, echoed] = await Promise.all([running, bridged]);
  assert.equal(ran.code, 0, ran.out);
  assert.ok(answeredAt >= releasedAt, 'the bridge was answered only once the run\'s exchange was');
  assert.equal(token.exchanges.length, 1, 'the second process waited for the first one\'s exchange and used its token');
  assert.equal(echoed.token, 'ya29.minted-1', 'the bridge was handed the one token made');
  assert.equal(secretsOf(at.dir)[ENTRY]?.access_token, 'ya29.minted-1');
  assert.ok(!ran.out.includes('has no secrets file'), ran.out);
});

test('a role module connected again without --oauth-token-url keeps the address, and a real call still passes the pin check', async () => {
  const { token, vendor } = await withFakes();
  const at = await roleProject();
  await ok(connectRole(at, vendor, ['--oauth-token-url', token.url]));
  declares(at);
  const again = await connectRole(at, vendor, []).done;
  assert.equal(again.code, 0, again.out);
  declares(at);
  assert.equal(secretsOf(at.dir)[ENTRY]?.oauth_token_url, token.url, 'the entry keeps the override');
  await runRole(at, EVENT);
  assert.equal(token.exchanges.length, 1, 'the statement went to the kept address');
  assertStatement(token.exchanges[0], { url: token.url });
});

test('a role module whose declaration changed after connect is refused at the next exchange, and --approve-declaration with its digest makes it work again', async () => {
  const { token, vendor } = await withFakes();
  const at = await roleProject();
  await ok(connectRole(at, vendor, ['--oauth-token-url', token.url]));
  declares(at);
  await runRole(at, EVENT);
  assert.equal(token.exchanges.length, 1);

  declares(at, googleCredential(`${SCOPE}.read-only`));
  tokenEnds(at.dir, ENTRY);
  const refused = await at.run('run', '--event', arrival(at.dir, 2));
  assert.notEqual(refused.code, 0, refused.out);
  assert.match(refused.out, /TOKEN_DECLARATION_CHANGED/, refused.out);
  assert.match(refused.out, new RegExp(WRITTEN.replace(/[=@/]/g, '\\$&')));
  assert.equal(token.exchanges.length, 1, 'no statement was made from a declaration nobody approved');

  const printedPin = await at.run('connect', WRITTEN, '--print-pin');
  assert.equal(printedPin.code, 0, printedPin.out);
  const digest = /=([0-9a-f]{64})$/m.exec(printedPin.out)?.[1];
  assert.ok(digest !== undefined, printedPin.out);
  const approved = await connectRole(at, vendor, ['--approve-declaration', digest]).done;
  assert.equal(approved.code, 0, approved.out);
  declares(at, googleCredential(`${SCOPE}.read-only`));
  await runRole(at, arrival(at.dir, 3));
  assert.equal(token.exchanges.length, 2);
  assertStatement(token.exchanges[1], { url: token.url, scope: `${SCOPE}.read-only` });
});

test('a role module connected with a digest that is not its declaration is refused by name, and nothing is written', async () => {
  const { token, vendor } = await withFakes();
  const at = await roleProject();
  await ok(connectRole(at, vendor, ['--oauth-token-url', token.url]));
  declares(at);
  const before = readFileSync(join(at.dir, '.lf/secrets.yaml'), 'utf8');
  const refused = await connectRole(at, vendor, ['--approve-declaration', '0'.repeat(64)]).done;
  assert.notEqual(refused.code, 0, refused.out);
  assert.match(refused.out, /DECLARATION_DIGEST_DIFFERS: --approve-declaration 0{64} is not the digest of any jwtBearer declaration/);
  assert.equal(readFileSync(join(at.dir, '.lf/secrets.yaml'), 'utf8'), before, 'the secrets file is unchanged');
});

test('a role module whose entry lives only in the environment makes a token once the pin is supplied, and not before', async () => {
  const { token, vendor } = await withFakes();
  const made = await roleModuleProject({ wasm: PROBE, written: WRITTEN, manifest: MANIFEST, listed: [TOKEN_HOST] });
  roles.push(made);
  const entry = {
    LF_SECRET__LIMITER_PROBE__MODULE: WRITTEN,
    LF_SECRET__LIMITER_PROBE__CREDENTIALS: JSON.stringify([googleCredential()]),
    LF_SECRET__LIMITER_PROBE__CLIENT_EMAIL: EMAIL,
    LF_SECRET__LIMITER_PROBE__PRIVATE_KEY: pem('pkcs8_2048.pem').replaceAll('\n', '\\n'),
    LF_SECRET__LIMITER_PROBE__TARGET: `tcp://127.0.0.1:${vendor.port}`,
    LF_SECRET__LIMITER_PROBE__OAUTH_TOKEN_URL: token.url,
  };
  const env = { ...made.env, ...entry };
  const unpinned = await lf(made.dir, ['run', '--event', EVENT], { env }).done;
  assert.notEqual(unpinned.code, 0, unpinned.out);
  assert.match(unpinned.out, /TOKEN_DECLARATION_CHANGED/, unpinned.out);
  assert.equal(token.exchanges.length, 0);

  const printed = await ok(lf(made.dir, ['connect', WRITTEN, '--print-pin'], { env }));
  const pin = Object.fromEntries(
    [...printed.matchAll(/^(LF_SECRET__LIMITER_PROBE__LF_TOKEN_[A-Z_]+)=(.*)$/gm)].map(([, name, value]) => [name ?? '', (value ?? '').replace(/^'(.*)'$/, '$1')]),
  );
  assert.equal(Object.keys(pin).length, 3, printed);
  const pinned = { ...env, ...pin };
  const ran = await lf(made.dir, ['run', '--event', EVENT], { env: pinned }).done;
  assert.equal(ran.code, 0, ran.out);
  assert.equal(token.exchanges.length, 1);
  assertStatement(token.exchanges[0], { url: token.url });
  assertNoKey({ 'the pin printout': printed, 'the run': ran.out, "the run's record": await runRecords(made.dir, pinned) });
  assert.ok(!existsSync(join(made.dir, '.lf/secrets.yaml')) || secretsOf(made.dir)[ENTRY] === undefined, 'the entry was never written to the file');
});
