// `listen-fire modules publish` end to end: the real binary pushes the WebAssembly
// module this repository keeps for its tests (test-modules/pipedrive) to a container
// registry in memory (fake_registry.ts), and `listen-fire add` reads it back. Each test
// has a fresh fake and a fresh copy of the module's folder; the compiled component is
// cached once for the whole file.

import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, statSync, truncateSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, before, test } from 'node:test';

import { lf as lfNow } from './example';
import { entryFor, startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import { startFakeRegistry, type FakeRegistry } from './fake_registry';
import { lf } from './interactive';

const WT = resolve(__dirname, '../../../..');
const MODULE = join(WT, 'test-modules/pipedrive');
const WASM = join(MODULE, 'dist/pipedrive.wasm');
if (!existsSync(WASM)) throw new Error(`${WASM} is missing. build it: corepack pnpm --filter @listen-fire/pipedrive build:component`);

const REPOSITORY = 'listen-fire/modules/pipedrive';
// Long and unlike anything else printed, so finding it in the output can only be a leak.
const TOKEN = 'publish-token-7c1d9e4b2a';
const WRONG_TOKEN = 'wrong-token-5e8f0a3c6d';
const MOST_COMPONENT_BYTES = 64 * 1024 * 1024;

const CACHE = mkdtempSync(join(tmpdir(), 'lf-publish-cache-'));
const size = statSync(WASM).size;
const checksum = `sha256:${createHash('sha256').update(readFileSync(WASM)).digest('hex')}`;

const opened: { close(): Promise<void> }[] = [];
after(async () => {
  await Promise.all(opened.map((server) => server.close()));
});

/** The minor the module states of itself, as `modules show` reads it from the module. */
let STATED = -1;
before(async () => {
  const parent = mkdtempSync(join(tmpdir(), 'lf-publish-stated-'));
  assert.equal(lfNow(parent, 'init', 'proj').code, 0);
  const shown = await lf(join(parent, 'proj'), ['modules', 'show', '@lf/pipedrive', '--json'], { env: { LF_MODULES_DIR: join(WT, 'test-modules'), LF_CACHE_DIR: CACHE } }).done;
  assert.equal(shown.code, 0, shown.out);
  const parsed: unknown = JSON.parse(shown.out);
  if (typeof parsed !== 'object' || parsed === null || !('protocolMinor' in parsed) || typeof parsed.protocolMinor !== 'number') {
    throw new Error(`modules show states no protocolMinor: ${shown.out}`);
  }
  STATED = parsed.protocolMinor;
});

interface Fresh {
  fake: FakeRegistry;
  address: string;
  port: string;
  variable: string;
  env: Record<string, string>;
  /** The `--to` that sends Pipedrive where the fake registry keeps it. */
  to: string[];
  /** Lists every version of @lf/pipedrive the fake registry holds, until a test puts its own entry. */
  list: FakeModulesList;
}

async function fresh(options: Parameters<typeof startFakeRegistry>[0] = {}): Promise<Fresh> {
  const fake = await startFakeRegistry({ pushPassword: TOKEN, ...options });
  opened.push(fake);
  const list = await startFakeModulesList();
  opened.push(list);
  list.follow('@lf/pipedrive', fake, ['api.pipedrive.com']);
  const port = fake.address.split(':')[1] ?? '';
  const variable = `LF_REGISTRY_TOKEN_127_0_0_1___${port}`;
  const env = {
    LF_MODULES_LIST: list.base,
    [variable]: TOKEN,
    LF_MODULES_DIR: mkdtempSync(join(tmpdir(), 'lf-publish-modules-')),
    LF_CACHE_DIR: CACHE,
  };
  return { fake, address: fake.address, port, variable, env, to: ['--to', `${fake.address}/listen-fire/modules/pipedrive`], list };
}

type Edit = { version?: string; lf?: Record<string, unknown> };

/** A copy of Pipedrive's folder: its package.json, edited (a field set to undefined is removed), and its built file, beside a file of a few bytes that is not a component and a sparse one over the size limit. */
function pipedrive(edit: Edit = {}): string {
  const folder = mkdtempSync(join(tmpdir(), 'lf-publish-folder-'));
  mkdirSync(join(folder, 'dist'));
  const raw: unknown = JSON.parse(readFileSync(join(MODULE, 'package.json'), 'utf8'));
  if (typeof raw !== 'object' || raw === null || !('lf' in raw) || typeof raw.lf !== 'object' || raw.lf === null) throw new Error('pipedrive has no lf');
  const lfField: Record<string, unknown> = { ...raw.lf, ...edit.lf };
  const fields: Record<string, unknown> = { ...raw, lf: lfField };
  if ('version' in edit) fields.version = edit.version;
  writeFileSync(join(folder, 'package.json'), JSON.stringify(fields, null, 2));
  writeFileSync(join(folder, 'dist/pipedrive.wasm'), readFileSync(WASM));
  writeFileSync(join(folder, 'dist/few.wasm'), Buffer.from('\0asm few'));
  writeFileSync(join(folder, 'dist/huge.wasm'), '');
  truncateSync(join(folder, 'dist/huge.wasm'), MOST_COMPONENT_BYTES + 1);
  return folder;
}

const base64 = (text: string): string => Buffer.from(text).toString('base64');

/** Every run is checked for the token, raw or as the credentials it is sent in, on either stream. */
async function publish(args: string[], env: Record<string, string>): Promise<{ code: number; out: string }> {
  const result = await lf(WT, ['modules', 'publish', ...args], { env }).done;
  for (const secret of [TOKEN, WRONG_TOKEN]) {
    assert.ok(!result.out.includes(secret), `the token was printed:\n${result.out}`);
    assert.ok(!result.out.includes(base64(`listen-fire:${secret}`)), `the credentials were printed:\n${result.out}`);
  }
  return result;
}

function kinds(fake: FakeRegistry, from: number): string[] {
  return fake.requests
    .slice(from)
    .filter((request) => !request.path.startsWith('/token'))
    .map((request) => {
      const what = request.path.includes('/blobs/uploads/') ? 'upload' : request.path.includes('/manifests/') ? 'manifest' : 'blob';
      return `${request.method} ${what}`;
    });
}

/** The tags a repository holds, read with a token of its own (these requests are recorded too). */
async function tags(fake: FakeRegistry, repository = REPOSITORY): Promise<unknown> {
  const tokenAnswer = await fetch(`http://${fake.address}/token?service=${fake.address}&scope=${encodeURIComponent(`repository:${repository}:pull`)}`);
  const body: unknown = await tokenAnswer.json();
  if (typeof body !== 'object' || body === null || !('token' in body) || typeof body.token !== 'string') throw new Error('no token');
  const listed = await fetch(`http://${fake.address}/v2/${repository}/tags/list`, { headers: { authorization: `Bearer ${body.token}` } });
  if (listed.status === 404) return [];
  const list: unknown = await listed.json();
  return typeof list === 'object' && list !== null && 'tags' in list ? list.tags : undefined;
}

/** The digest a tag points at, read with a token of its own (these requests are recorded too). */
async function heldDigest(fake: FakeRegistry, tag: string): Promise<string | null> {
  const tokenAnswer = await fetch(`http://${fake.address}/token?service=${fake.address}&scope=${encodeURIComponent(`repository:${REPOSITORY}:pull`)}`);
  const body: unknown = await tokenAnswer.json();
  if (typeof body !== 'object' || body === null || !('token' in body) || typeof body.token !== 'string') throw new Error('no token');
  const headers = { authorization: `Bearer ${body.token}`, accept: 'application/vnd.oci.image.manifest.v1+json' };
  const held = await fetch(`http://${fake.address}/v2/${REPOSITORY}/manifests/${tag}`, { method: 'HEAD', headers });
  return held.headers.get('docker-content-digest');
}

function project(): string {
  const parent = mkdtempSync(join(tmpdir(), 'lf-publish-project-'));
  assert.equal(lfNow(parent, 'init', 'proj').code, 0);
  return join(parent, 'proj');
}

async function add(dir: string, asked: string, env: Record<string, string>): Promise<{ code: number; out: string }> {
  return lf(dir, ['add', asked, '--yes'], { env }).done;
}

function sentNothingWrong(fake: FakeRegistry, from = 0): void {
  assert.ok(!kinds(fake, from).some((kind) => kind.startsWith('POST') || kind.startsWith('PUT')), kinds(fake, from).join(', '));
}

test('publish sends the module, prints what to list, and add by name accepts it', async () => {
  const { fake, address, env, to, list } = await fresh();
  const folder = pipedrive();
  const done = await publish([folder, ...to], env);
  assert.equal(done.code, 0, done.out);
  const sent = kinds(fake, 0);
  const digest = await heldDigest(fake, '0.14.0');
  assert.ok(digest !== null);
  assert.equal(
    done.out,
    [
      `@lf/pipedrive 0.14.0, to ${address}/listen-fire/modules/pipedrive`,
      `It runs inside listen-fire as a WebAssembly module. It needs adapter protocol 2.${STATED}.`,
      'It may send requests to: api.pipedrive.com',
      `Its file is ${(size / 1_000_000).toFixed(1)} MB, checksum ${checksum.slice(0, 'sha256:'.length + 12)}.`,
      `published @lf/pipedrive 0.14.0 to ${address}/listen-fire/modules/pipedrive`,
      `checksum ${checksum}`,
      `To list this release, add the next line to "versions" in the module's entry in the modules list. It is the checksum of the release, which covers the module's file and its manifest.`,
      `"0.14.0": "${digest}"`,
      `next: listen-fire add ${address}/listen-fire/modules/pipedrive@0.14.0`,
      '',
    ].join('\n'),
  );
  const printed = done.out.split('\n').find((line) => line.startsWith('"0.14.0": '));
  assert.ok(printed !== undefined, done.out);
  list.put('@lf/pipedrive', entryFor(fake, '@lf/pipedrive', ['api.pipedrive.com']));
  for (const [version, listed] of Object.entries(JSON.parse(`{${printed}}`))) {
    assert.equal(typeof listed, 'string');
    list.listVersion('@lf/pipedrive', version, String(listed));
  }
  assert.deepEqual(sent, ['HEAD manifest', 'HEAD manifest', 'HEAD blob', 'POST upload', 'PUT upload', 'HEAD blob', 'POST upload', 'PUT upload', 'HEAD manifest', 'PUT manifest']);

  const dir = project();
  const added = await add(dir, '@lf/pipedrive@0.14', env);
  assert.equal(added.code, 0, added.out);
  const locked = JSON.parse(readFileSync(join(dir, 'lf.lock'), 'utf8')).modules['@lf/pipedrive'];
  assert.deepEqual(locked.manifest, { name: '@lf/pipedrive', version: '0.14.0', protocol: 2, protocolMinor: STATED, reaches: ['api.pipedrive.com'], runs: 'component' });
  assert.equal(locked.checksum, checksum);
  assert.equal(locked.digest, digest);
  assert.deepEqual(readFileSync(join(dir, 'lf-modules/@lf/pipedrive/module.wasm')), readFileSync(join(folder, 'dist/pipedrive.wasm')));
});

test('publish --json answers in one object: a dry run, a publish, and the same version again', async () => {
  const { fake, address, env, to } = await fresh();
  const folder = pipedrive();
  const entry = { module: '@lf/pipedrive', version: '0.14.0', address: `${address}/listen-fire/modules/pipedrive`, checksum, size, reaches: ['api.pipedrive.com'], reachesAnyHost: null, protocol: 2, protocolMinor: STATED };
  const dry = await publish([folder, '--dry-run', '--json', ...to], env);
  assert.equal(dry.code, 0, dry.out);
  const { digest, ...dryRest } = JSON.parse(dry.out);
  assert.deepEqual(dryRest, { ...entry, published: false });
  assert.deepEqual(kinds(fake, 0), []);
  const done = await publish([folder, '--json', ...to], env);
  assert.equal(done.code, 0, done.out);
  assert.deepEqual(JSON.parse(done.out), { ...entry, digest, published: true });
  assert.deepEqual(await tags(fake), ['0.14.0']);
  assert.equal(digest, await heldDigest(fake, '0.14.0'), 'digest is the checksum of the release the registry holds');
  const again = await publish([folder, '--json', ...to], env);
  assert.equal(again.code, 1, again.out);
  assert.deepEqual(JSON.parse(again.out), {
    error: `${address}/listen-fire/modules/pipedrive already has 0.14.0. Publish does not replace a version it finds there. Raise the version in ${folder}/package.json and publish again.`,
    code: 'PUBLISH_VERSION_EXISTS',
  });
});

test('publish refuses a version the registry already has, and sends nothing', async () => {
  const { fake, address, env, to } = await fresh();
  const folder = pipedrive();
  assert.equal((await publish([folder, ...to], env)).code, 0);
  const after = fake.requests.length;
  const again = await publish([folder, ...to], env);
  assert.equal(again.code, 1);
  assert.ok(
    again.out.includes(`${address}/listen-fire/modules/pipedrive already has 0.14.0. Publish does not replace a version it finds there. Raise the version in ${folder}/package.json and publish again. (PUBLISH_VERSION_EXISTS)`),
    again.out,
  );
  assert.deepEqual(kinds(fake, after), ['HEAD manifest', 'HEAD manifest']);
});

test('a version hidden from a request with no token is still found, and nothing is sent', async () => {
  const { fake, address, env, to } = await fresh({ hidesFromAnonymous: true });
  const folder = pipedrive();
  fake.push(REPOSITORY, '0.14.0', { manifest: { name: '@lf/pipedrive', version: '0.14.0' }, wasm: readFileSync(WASM) });
  const again = await publish([folder, ...to], env);
  assert.equal(again.code, 1, again.out);
  assert.ok(
    again.out.includes(`${address}/listen-fire/modules/pipedrive already has 0.14.0. Publish does not replace a version it finds there. Raise the version in ${folder}/package.json and publish again. (PUBLISH_VERSION_EXISTS)`),
    again.out,
  );
  sentNothingWrong(fake);
  assert.deepEqual(
    fake.requests.filter((request) => !request.path.startsWith('/token')).map((request) => `${request.method} ${request.path} ${request.authorization}`),
    [`HEAD /v2/${REPOSITORY}/manifests/0.14.0 none`, 'GET /v2/ none', `HEAD /v2/${REPOSITORY}/manifests/0.14.0 bearer:push`],
  );
});

test('a version hidden from a request with no token, where only a write is challenged, is not replaced', async () => {
  const { fake, address, env, to } = await fresh({ hidesFromAnonymous: true, opensBaseToAnonymous: true });
  const folder = pipedrive();
  const digest = fake.push(REPOSITORY, '0.14.0', { manifest: { name: '@lf/pipedrive', version: '0.14.0' }, wasm: readFileSync(WASM) });
  const again = await publish([folder, ...to], env);
  assert.equal(again.code, 1, again.out);
  assert.ok(
    again.out.includes(`${address}/listen-fire/modules/pipedrive already has 0.14.0. Publish does not replace a version it finds there. Raise the version in ${folder}/package.json and publish again. (PUBLISH_VERSION_EXISTS)`),
    again.out,
  );
  // The blobs went up: this registry told the push token's holder the truth only once a write had been challenged.
  assert.ok(!kinds(fake, 0).includes('PUT manifest'), kinds(fake, 0).join(', '));
  assert.equal(await heldDigest(fake, '0.14.0'), digest);
});

test('a tag that holds an image index is a version the registry already has', async () => {
  const { fake, env, to } = await fresh();
  fake.push(REPOSITORY, '0.14.0', { manifest: { name: '@lf/pipedrive', version: '0.14.0' }, mediaType: 'application/vnd.oci.image.index.v1+json' });
  const again = await publish([pipedrive(), ...to], env);
  assert.equal(again.code, 1, again.out);
  assert.ok(again.out.includes('(PUBLISH_VERSION_EXISTS)'), again.out);
  sentNothingWrong(fake);
  assert.deepEqual(kinds(fake, 0), ['HEAD manifest', 'HEAD manifest']);
});

test('publish without a token is refused before any request', async () => {
  const { fake, port, variable, env, to } = await fresh();
  const { out } = await publish([pipedrive(), ...to], { ...env, [variable]: '' });
  assert.ok(out.includes(`LF_REGISTRY_TOKEN_127_0_0_1___${port} is not set.`) && out.includes('(PUBLISH_NO_TOKEN)'), out);
  assert.deepEqual(fake.requests, []);
});

test('a token that cannot write is refused naming the variable', async () => {
  const { fake, port, variable, env, to } = await fresh();
  const { code, out } = await publish([pipedrive(), ...to], { ...env, [variable]: WRONG_TOKEN });
  assert.equal(code, 1, out);
  assert.ok(
    out.includes(`refused to let listen-fire publish to listen-fire/modules/pipedrive (HTTP 401). Set LF_REGISTRY_TOKEN_127_0_0_1___${port} to a token that can write there. (REGISTRY_PUSH_REFUSED)`),
    out,
  );
  assert.ok(fake.requests.some((request) => request.path.startsWith('/token') && request.authorization === 'basic:wrong'));
  sentNothingWrong(fake);
  assert.deepEqual(await tags(fake), []);
});

test('an upload address on another host is refused, and nothing is sent there', async () => {
  const elsewhere: { requests: string[] } = { requests: [] };
  const server = createServer((request, response) => {
    elsewhere.requests.push(`${request.method} ${request.url}`);
    response.writeHead(201);
    response.end();
  });
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  opened.push({ close: () => new Promise<void>((done) => server.close(() => done())) });
  const info: AddressInfo | string | null = server.address();
  if (info === null || typeof info === 'string') throw new Error('no port');
  const { fake, env, to } = await fresh({ uploadLocation: () => `http://127.0.0.1:${info.port}/upload` });
  const { code, out } = await publish([pipedrive(), ...to], env);
  assert.equal(code, 1, out);
  assert.ok(out.includes('its upload address is on another host') && out.includes('(REGISTRY_UNREACHABLE)'), out);
  assert.deepEqual(elsewhere.requests, []);
  assert.deepEqual(await tags(fake), []);
});

test('--dry-run prints the entry and sends nothing', async () => {
  const { fake, variable, env } = await fresh();
  const dry = await publish([pipedrive(), '--dry-run', '--to', 'ghcr.io/listen-fire/modules/pipedrive'], { ...env, [variable]: '', LF_REGISTRY_TOKEN_GHCR_IO: '' });
  assert.equal(dry.code, 0, dry.out);
  assert.ok(dry.out.startsWith('@lf/pipedrive 0.14.0, to ghcr.io/listen-fire/modules/pipedrive\n'), dry.out);
  assert.ok(dry.out.endsWith('Nothing was published (--dry-run).\n'), dry.out);
  assert.deepEqual(fake.requests, []);
});

test('--dry-run needs no token, and with one sends nothing to the registry', async () => {
  const { fake, address, variable, env, to } = await fresh();
  const without = await publish([pipedrive(), '--dry-run', ...to], { ...env, [variable]: '' });
  assert.equal(without.code, 0, without.out);
  assert.ok(without.out.startsWith(`@lf/pipedrive 0.14.0, to ${address}/listen-fire/modules/pipedrive\n`), without.out);
  const withToken = await publish([pipedrive(), '--dry-run', ...to], env);
  assert.equal(withToken.code, 0, withToken.out);
  assert.ok(withToken.out.endsWith('Nothing was published (--dry-run).\n'), withToken.out);
  assert.deepEqual(fake.requests, []);
});

test('publish refuses a folder add could not install, each by name', async () => {
  const { fake, env, to } = await fresh();
  const cases: [Edit, string][] = [
    [{ lf: { reaches: ['API.pipedrive.com'] } }, 'PUBLISH_MANIFEST_INVALID'],
    [{ version: '0.14.0+abc' }, 'PUBLISH_VERSION_INVALID'],
    [{ lf: { component: 'dist/huge.wasm' } }, 'PUBLISH_TOO_LARGE'],
    [{ lf: { name: undefined } }, 'PUBLISH_NO_NAME'],
    [{ lf: { component: undefined } }, 'PUBLISH_NOT_A_COMPONENT'],
    [{ lf: { component: 'dist/missing.wasm' } }, 'PUBLISH_NOT_BUILT'],
    [{ lf: { component: 'dist/few.wasm' } }, 'PUBLISH_COMPONENT_REFUSED'],
  ];
  for (const [edit, code] of cases) {
    const refused = await publish([pipedrive(edit), ...to], env);
    assert.equal(refused.code, 1, refused.out);
    assert.ok(refused.out.includes(`(${code})`), refused.out);
  }
  assert.deepEqual(fake.requests, []);
});

test("the name in package.json must agree with the module's own", async () => {
  const { fake, env, to } = await fresh();
  const { code, out } = await publish([pipedrive({ lf: { name: '@lf/pipedrive2' } }), ...to], env);
  assert.equal(code, 1, out);
  assert.ok(out.includes('so programs connect it as "pipedrive2", but the module calls itself "pipedrive". Make the two agree. (PUBLISH_NAME_DISAGREES)'), out);
  assert.deepEqual(fake.requests, []);
});

test('every module needs --to', async () => {
  const { fake, address, env, to } = await fresh();
  const acme = pipedrive({ lf: { name: '@acme/pipedrive' } });
  for (const folder of [acme, pipedrive()]) {
    const refused = await publish([folder], env);
    assert.equal(refused.code, 1, refused.out);
    assert.ok(refused.out.includes('needs an address to be published to. Say where: listen-fire modules publish'), refused.out);
    assert.ok(refused.out.includes('(PUBLISH_ADDRESS_NEEDED)'), refused.out);
  }
  assert.equal(fake.requests.length, 0);
  const lf = await publish([pipedrive(), ...to], env);
  assert.equal(lf.code, 0, lf.out);
  assert.ok(lf.out.includes(`next: listen-fire add ${address}/listen-fire/modules/pipedrive@0.14.0\n`), lf.out);
  const published = await publish([acme, '--to', `${address}/acme/pipedrive`], env);
  assert.equal(published.code, 0, published.out);
  assert.ok(published.out.includes(`next: listen-fire add ${address}/acme/pipedrive@0.14.0\n`), published.out);
  const dir = project();
  const added = await add(dir, `${address}/acme/pipedrive@0.14`, env);
  assert.equal(added.code, 0, added.out);
  assert.ok(existsSync(join(dir, 'lf-modules/@acme/pipedrive/module.wasm')));
});

test("the token is asked for the destination's repository, and written only there", async () => {
  const { fake, address, env } = await fresh();
  const published = await publish([pipedrive({ lf: { name: '@acme/pipedrive' } }), '--to', `${address}/elsewhere/crm`], env);
  assert.equal(published.code, 0, published.out);
  const scopes = fake.requests.filter((request) => request.path.startsWith('/token')).map((request) => new URL(request.path, 'http://fake').searchParams.getAll('scope'));
  assert.deepEqual(scopes, [['repository:elsewhere/crm:pull,push']]);
  assert.deepEqual(await tags(fake, 'elsewhere/crm'), ['0.14.0']);
  assert.deepEqual(await tags(fake, 'acme/pipedrive'), []);
});

test('an interrupted publish finishes on the next try', async () => {
  const { fake, env, to } = await fresh({ failManifestPuts: 1 });
  const folder = pipedrive();
  const first = await publish([folder, ...to], env);
  assert.equal(first.code, 1);
  assert.ok(first.out.includes('answered HTTP 500 to the manifest for 0.14.0') && first.out.includes('(REGISTRY_PUSH_FAILED)'), first.out);
  assert.deepEqual(await tags(fake), []);
  const between = fake.requests.length;
  const second = await publish([folder, ...to], env);
  assert.equal(second.code, 0, second.out);
  assert.deepEqual(kinds(fake, between), ['HEAD manifest', 'HEAD manifest', 'HEAD blob', 'HEAD blob', 'HEAD manifest', 'PUT manifest']);
});

test('a blob check answered with a redirect is uploaded, the redirect is not followed, and add installs the module', async () => {
  const { fake, env, to } = await fresh({ redirectBlobChecks: true });
  // The registry holds the file already (under an older version), so its check is answered with a redirect.
  fake.push(REPOSITORY, '0.13.0', { manifest: { name: '@lf/pipedrive', version: '0.13.0', protocol: 2, runs: 'component', reaches: [] }, wasm: readFileSync(WASM) });
  const registryPort = Number(fake.address.split(':')[1]);
  const published = await publish([pipedrive(), ...to], env);
  assert.equal(published.code, 0, published.out);
  assert.deepEqual(
    fake.requests.filter((request) => request.port !== registryPort),
    [],
    'nothing was asked of the address the redirect named',
  );
  assert.deepEqual(kinds(fake, 0), ['HEAD manifest', 'HEAD manifest', 'HEAD blob', 'POST upload', 'PUT upload', 'HEAD blob', 'POST upload', 'PUT upload', 'HEAD manifest', 'PUT manifest']);
  const dir = project();
  const added = await add(dir, '@lf/pipedrive@0.14', env);
  assert.equal(added.code, 0, added.out);
  assert.deepEqual(readFileSync(join(dir, 'lf-modules/@lf/pipedrive/module.wasm')), readFileSync(WASM));
});

test('wrong arguments print the usage', async () => {
  const { env } = await fresh();
  const folder = pipedrive();
  for (const args of [[], [folder, folder]]) {
    const usage = await publish(args, env);
    assert.equal(usage.code, 2);
    assert.ok(usage.out.includes('usage: listen-fire modules publish <module folder> --to <registry address> [--dry-run] [--json]'), usage.out);
  }
});
