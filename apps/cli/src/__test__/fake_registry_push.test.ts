// The fake registry's write side, spoken to with plain HTTP (no listen-fire): a push
// token, the blob check, an upload in two requests, and the manifest put, each
// answering as the OCI distribution specification's "Pushing" section says. The
// publish command's own proof (a later task) is only as good as these answers.

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { join } from 'node:path';
import { test } from 'node:test';
import { startFakeRegistry, type FakeRegistry } from './fake_registry';

const REPOSITORY = 'acme/crm';
const IMAGE_MANIFEST = 'application/vnd.oci.image.manifest.v1+json';
const PUSH_SCOPE = `repository:${REPOSITORY}:pull,push`;
const PULL_SCOPE = `repository:${REPOSITORY}:pull`;

const sha = (bytes: Buffer): string => `sha256:${createHash('sha256').update(bytes).digest('hex')}`;
const bearer = (token: string): Record<string, string> => ({ authorization: `Bearer ${token}` });
const url = (registry: FakeRegistry, path: string): string => `http://${registry.address}${path}`;

async function tokenFor(registry: FakeRegistry, options: { scope: string; password?: string }): Promise<Response> {
  const headers: Record<string, string> =
    options.password === undefined ? {} : { authorization: `Basic ${Buffer.from(`listen-fire:${options.password}`).toString('base64')}` };
  return fetch(url(registry, `/token?service=${registry.address}&scope=${encodeURIComponent(options.scope)}`), { headers });
}

async function tokenOf(registry: FakeRegistry, options: { scope: string; password?: string }): Promise<string> {
  const response = await tokenFor(registry, options);
  assert.equal(response.status, 200);
  const body: unknown = await response.json();
  if (typeof body !== 'object' || body === null || !('token' in body) || typeof body.token !== 'string') throw new Error('no token in the answer');
  return body.token;
}

async function errorCode(response: Response): Promise<unknown> {
  const body: unknown = await response.json();
  if (typeof body !== 'object' || body === null || !('errors' in body) || !Array.isArray(body.errors)) throw new Error('no errors in the answer');
  const first: unknown = body.errors[0];
  return typeof first === 'object' && first !== null && 'code' in first ? first.code : undefined;
}

async function tagsOf(response: Response): Promise<unknown> {
  const body: unknown = await response.json();
  return typeof body === 'object' && body !== null && 'tags' in body ? body.tags : undefined;
}

const pushToken = (registry: FakeRegistry): Promise<string> => tokenOf(registry, { scope: PUSH_SCOPE, password: 'pw' });

/** The two requests of an upload; returns the answer to the second. */
async function upload(registry: FakeRegistry, options: { token: string; bytes: Buffer; digest?: string }): Promise<Response> {
  const started = await fetch(url(registry, `/v2/${REPOSITORY}/blobs/uploads/`), { method: 'POST', headers: bearer(options.token) });
  assert.equal(started.status, 202);
  const location = started.headers.get('location') ?? '';
  const target = new URL(location, url(registry, '/'));
  target.searchParams.set('digest', options.digest ?? sha(options.bytes));
  return fetch(target, { method: 'PUT', headers: { ...bearer(options.token), 'content-type': 'application/octet-stream' }, body: options.bytes });
}

function manifestOf(config: Buffer, wasm: Buffer): Buffer {
  return Buffer.from(
    JSON.stringify({
      schemaVersion: 2,
      mediaType: IMAGE_MANIFEST,
      config: { mediaType: 'application/vnd.wasm.config.v0+json', digest: sha(config), size: config.length },
      layers: [{ mediaType: 'application/wasm', digest: sha(wasm), size: wasm.length }],
      annotations: { 'io.github.listen-fire.module': '{"name":"@acme/crm"}' },
    }),
  );
}

const putManifest = (registry: FakeRegistry, options: { token: string; tag: string; bytes: Buffer; contentType?: string }): Promise<Response> =>
  fetch(url(registry, `/v2/${REPOSITORY}/manifests/${options.tag}`), {
    method: 'PUT',
    headers: { ...bearer(options.token), 'content-type': options.contentType ?? IMAGE_MANIFEST },
    body: options.bytes,
  });

test('a push needs a token with push rights', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    const pull = await tokenOf(registry, { scope: PULL_SCOPE });
    const refused = await fetch(url(registry, `/v2/${REPOSITORY}/blobs/uploads/`), { method: 'POST', headers: bearer(pull) });
    assert.equal(refused.status, 401);
    assert.match(refused.headers.get('www-authenticate') ?? '', /scope="repository:acme\/crm:pull,push"/);
    assert.equal((await tokenFor(registry, { scope: PUSH_SCOPE, password: 'wrong' })).status, 401);
    assert.equal((await tokenFor(registry, { scope: PUSH_SCOPE })).status, 401);
    const push = await pushToken(registry);
    const started = await fetch(url(registry, `/v2/${REPOSITORY}/blobs/uploads/`), { method: 'POST', headers: bearer(push) });
    assert.equal(started.status, 202);
    assert.match(started.headers.get('location') ?? '', /^\/v2\/acme\/crm\/blobs\/uploads\/.+/);
  } finally {
    await registry.close();
  }
});

test('a manifest put and an upload without a push token are refused with the push challenge', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    const pull = await tokenOf(registry, { scope: PULL_SCOPE });
    const bytes = Buffer.from('x');
    for (const headers of [{}, bearer(pull)]) {
      const manifest = await fetch(url(registry, `/v2/${REPOSITORY}/manifests/1.0.0`), { method: 'PUT', headers: { ...headers, 'content-type': IMAGE_MANIFEST }, body: bytes });
      assert.equal(manifest.status, 401);
      assert.match(manifest.headers.get('www-authenticate') ?? '', /scope="repository:acme\/crm:pull,push"/);
      const blob = await fetch(url(registry, `/v2/${REPOSITORY}/blobs/uploads/someid?digest=${sha(bytes)}`), { method: 'PUT', headers, body: bytes });
      assert.equal(blob.status, 401);
    }
    const read = await fetch(url(registry, `/v2/${REPOSITORY}/tags/list`), { headers: { authorization: 'Bearer nonsense' } });
    assert.match(read.headers.get('www-authenticate') ?? '', /scope="repository:acme\/crm:pull"/);
  } finally {
    await registry.close();
  }
});

test('an uploaded blob is held under its digest, and a wrong digest is refused', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    const push = await pushToken(registry);
    const bytes = Buffer.from('a blob');
    const head = (): Promise<Response> => fetch(url(registry, `/v2/${REPOSITORY}/blobs/${sha(bytes)}`), { method: 'HEAD', headers: bearer(push) });
    assert.equal((await head()).status, 404);

    const wrong = await upload(registry, { token: push, bytes, digest: sha(Buffer.from('other bytes')) });
    assert.equal(wrong.status, 400);
    assert.equal(await errorCode(wrong), 'DIGEST_INVALID');
    assert.equal((await head()).status, 404, 'a refused upload holds nothing');

    const put = await upload(registry, { token: push, bytes });
    assert.equal(put.status, 201);
    const held = await head();
    assert.equal(held.status, 200);
    assert.equal(held.headers.get('content-length'), String(bytes.length));
    assert.equal(registry.requests.filter((r) => r.method === 'HEAD').length, 3);
  } finally {
    await registry.close();
  }
});

test('an upload to an id no POST gave, or with no digest, is refused', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    const push = await pushToken(registry);
    const bytes = Buffer.from('a blob');
    const unknown = await fetch(url(registry, `/v2/${REPOSITORY}/blobs/uploads/never-started?digest=${sha(bytes)}`), { method: 'PUT', headers: bearer(push), body: bytes });
    assert.equal(unknown.status, 404);
    assert.equal(await errorCode(unknown), 'BLOB_UPLOAD_UNKNOWN');

    const started = await fetch(url(registry, `/v2/${REPOSITORY}/blobs/uploads/`), { method: 'POST', headers: bearer(push) });
    const location = started.headers.get('location') ?? '';
    const missing = await fetch(url(registry, location), { method: 'PUT', headers: bearer(push), body: bytes });
    assert.equal(missing.status, 400);
    assert.equal(await errorCode(missing), 'DIGEST_INVALID');
  } finally {
    await registry.close();
  }
});

test('a blob check can be made to answer a redirect, as a registry that serves blobs from elsewhere does', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw', redirectBlobChecks: true });
  try {
    const push = await pushToken(registry);
    const bytes = Buffer.from('a blob');
    assert.equal((await upload(registry, { token: push, bytes })).status, 201);
    const head = await fetch(url(registry, `/v2/${REPOSITORY}/blobs/${sha(bytes)}`), { method: 'HEAD', headers: bearer(push), redirect: 'manual' });
    assert.equal(head.status, 307);
    assert.ok(head.headers.get('location') !== null);
  } finally {
    await registry.close();
  }
});

test('an upload address can be pointed elsewhere', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw', uploadLocation: (repository, id) => `http://other.example/v2/${repository}/blobs/uploads/${id}` });
  try {
    const push = await pushToken(registry);
    const started = await fetch(url(registry, `/v2/${REPOSITORY}/blobs/uploads/`), { method: 'POST', headers: bearer(push) });
    assert.equal(started.status, 202);
    assert.match(started.headers.get('location') ?? '', /^http:\/\/other\.example\/v2\/acme\/crm\/blobs\/uploads\/.+/);
  } finally {
    await registry.close();
  }
});

test('a manifest naming a blob not held is refused', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    const push = await pushToken(registry);
    const config = Buffer.from('{"architecture":"wasm"}');
    const wasm = Buffer.from('\0asm module');
    assert.equal((await upload(registry, { token: push, bytes: config })).status, 201);
    const put = await putManifest(registry, { token: push, tag: '0.14.0', bytes: manifestOf(config, wasm) });
    assert.equal(put.status, 400);
    assert.equal(await errorCode(put), 'MANIFEST_BLOB_UNKNOWN');
    const tags = await fetch(url(registry, `/v2/${REPOSITORY}/tags/list`), { headers: bearer(push) });
    assert.equal(tags.status, 404, 'no tag was made');
  } finally {
    await registry.close();
  }
});

test('a blob held by another repository does not satisfy a manifest', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    const elsewhere = await tokenOf(registry, { scope: 'repository:acme/other:pull,push', password: 'pw' });
    const config = Buffer.from('{"architecture":"wasm"}');
    const wasm = Buffer.from('\0asm module');
    for (const bytes of [config, wasm]) {
      const started = await fetch(url(registry, '/v2/acme/other/blobs/uploads/'), { method: 'POST', headers: bearer(elsewhere) });
      const target = new URL(started.headers.get('location') ?? '', url(registry, '/'));
      target.searchParams.set('digest', sha(bytes));
      assert.equal((await fetch(target, { method: 'PUT', headers: bearer(elsewhere), body: bytes })).status, 201);
    }
    const push = await pushToken(registry);
    const put = await putManifest(registry, { token: push, tag: '0.14.0', bytes: manifestOf(config, wasm) });
    assert.equal(put.status, 400);
    assert.equal(await errorCode(put), 'MANIFEST_BLOB_UNKNOWN');
  } finally {
    await registry.close();
  }
});

test('a manifest of another media type, or not JSON, is refused', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    const push = await pushToken(registry);
    const config = Buffer.from('{}');
    const wasm = Buffer.from('\0asm module');
    for (const bytes of [config, wasm]) assert.equal((await upload(registry, { token: push, bytes })).status, 201);
    const wrongType = await putManifest(registry, { token: push, tag: '0.14.0', bytes: manifestOf(config, wasm), contentType: 'application/json' });
    assert.equal(wrongType.status, 400);
    assert.equal(await errorCode(wrongType), 'MANIFEST_INVALID');
    const notJson = await putManifest(registry, { token: push, tag: '0.14.0', bytes: Buffer.from('not json') });
    assert.equal(notJson.status, 400);
    assert.equal(await errorCode(notJson), 'MANIFEST_INVALID');
  } finally {
    await registry.close();
  }
});

test('what a push stores is what a read sees', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    const push = await pushToken(registry);
    const config = Buffer.from('{"architecture":"wasm","os":"wasip2"}');
    const wasm = Buffer.from('\0asm module bytes');
    for (const bytes of [config, wasm]) assert.equal((await upload(registry, { token: push, bytes })).status, 201);
    const manifestBytes = manifestOf(config, wasm);
    const put = await putManifest(registry, { token: push, tag: '0.14.0', bytes: manifestBytes });
    assert.equal(put.status, 201);
    assert.equal(put.headers.get('docker-content-digest'), sha(manifestBytes));

    const get = (path: string): Promise<Response> => fetch(url(registry, `/v2/${REPOSITORY}/${path}`), { headers: bearer(push) });
    assert.deepEqual(await tagsOf(await get('tags/list')), ['0.14.0']);
    const byTag = await get('manifests/0.14.0');
    assert.deepEqual(Buffer.from(await byTag.arrayBuffer()), manifestBytes);
    assert.equal(byTag.headers.get('docker-content-digest'), sha(manifestBytes));
    const byDigest = await get(`manifests/${sha(manifestBytes)}`);
    assert.deepEqual(Buffer.from(await byDigest.arrayBuffer()), manifestBytes);
    const file = await fetch(url(registry, `/v2/${REPOSITORY}/blobs/${sha(wasm)}`), { headers: bearer(push) });
    assert.deepEqual(Buffer.from(await file.arrayBuffer()), wasm);
  } finally {
    await registry.close();
  }
});

test('a tag can be put again and moves, as on a real registry', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    const push = await pushToken(registry);
    const config = Buffer.from('{}');
    const first = Buffer.from('\0asm one');
    const second = Buffer.from('\0asm two');
    for (const bytes of [config, first, second]) assert.equal((await upload(registry, { token: push, bytes })).status, 201);
    assert.equal((await putManifest(registry, { token: push, tag: '1.0.0', bytes: manifestOf(config, first) })).status, 201);
    assert.equal((await putManifest(registry, { token: push, tag: '1.0.0', bytes: manifestOf(config, second) })).status, 201);
    const now = await fetch(url(registry, `/v2/${REPOSITORY}/manifests/1.0.0`), { headers: bearer(push) });
    assert.deepEqual(Buffer.from(await now.arrayBuffer()), manifestOf(config, second));
  } finally {
    await registry.close();
  }
});

test('a manifest put can be made to fail first', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw', failManifestPuts: 1 });
  try {
    const push = await pushToken(registry);
    const config = Buffer.from('{}');
    const wasm = Buffer.from('\0asm module');
    for (const bytes of [config, wasm]) assert.equal((await upload(registry, { token: push, bytes })).status, 201);
    const first = await putManifest(registry, { token: push, tag: '0.14.0', bytes: manifestOf(config, wasm) });
    assert.equal(first.status, 500);
    assert.equal((await fetch(url(registry, `/v2/${REPOSITORY}/tags/list`), { headers: bearer(push) })).status, 404, 'the failed put made no tag');
    const second = await putManifest(registry, { token: push, tag: '0.14.0', bytes: manifestOf(config, wasm) });
    assert.equal(second.status, 201);
  } finally {
    await registry.close();
  }
});

test('with no push password every write is refused', async () => {
  const registry = await startFakeRegistry();
  try {
    assert.equal((await tokenFor(registry, { scope: PUSH_SCOPE, password: 'pw' })).status, 401);
    assert.equal((await tokenFor(registry, { scope: PUSH_SCOPE })).status, 401);
    const pull = await tokenOf(registry, { scope: PULL_SCOPE });
    const started = await fetch(url(registry, `/v2/${REPOSITORY}/blobs/uploads/`), { method: 'POST', headers: bearer(pull) });
    assert.equal(started.status, 401);
  } finally {
    await registry.close();
  }
});

const INDEX = 'application/vnd.oci.image.index.v1+json';
const ANY_MANIFEST = [IMAGE_MANIFEST, INDEX, 'application/vnd.docker.distribution.manifest.v2+json', 'application/vnd.docker.distribution.manifest.list.v2+json'].join(', ');

test('a token is good for the repository its scope named and no other', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    const elsewhere = await tokenOf(registry, { scope: 'repository:acme/other:pull,push', password: 'pw' });
    const post = await fetch(url(registry, `/v2/${REPOSITORY}/blobs/uploads/`), { method: 'POST', headers: bearer(elsewhere) });
    assert.equal(post.status, 401);
    assert.match(post.headers.get('www-authenticate') ?? '', /scope="repository:acme\/crm:pull,push"/);
    const put = await putManifest(registry, { token: elsewhere, tag: '1.0.0', bytes: Buffer.from('{}') });
    assert.equal(put.status, 401);
    assert.match(put.headers.get('www-authenticate') ?? '', /scope="repository:acme\/crm:pull,push"/);

    const pullElsewhere = await tokenOf(registry, { scope: 'repository:acme/other:pull' });
    const read = await fetch(url(registry, `/v2/${REPOSITORY}/tags/list`), { headers: bearer(pullElsewhere) });
    assert.equal(read.status, 401);
    assert.match(read.headers.get('www-authenticate') ?? '', /scope="repository:acme\/crm:pull"/);
  } finally {
    await registry.close();
  }
});

test('a tag check answers by Accept, as a real registry does', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    registry.push(REPOSITORY, '1.0.0', { manifest: {}, mediaType: INDEX });
    registry.push(REPOSITORY, '2.0.0', { manifest: {} });
    const pull = await tokenOf(registry, { scope: PULL_SCOPE });
    const head = (tag: string, accept?: string): Promise<Response> =>
      fetch(url(registry, `/v2/${REPOSITORY}/manifests/${tag}`), { method: 'HEAD', headers: { ...bearer(pull), ...(accept === undefined ? {} : { accept }) } });
    assert.equal((await head('1.0.0', IMAGE_MANIFEST)).status, 404);
    assert.equal((await head('1.0.0', ANY_MANIFEST)).status, 200);
    assert.equal((await head('1.0.0')).status, 200);
    assert.equal((await head('1.0.0', '*/*')).status, 200);
    assert.equal((await head('2.0.0', IMAGE_MANIFEST)).status, 200);
    assert.equal((await head('2.0.0', INDEX)).status, 404);
    const get = await fetch(url(registry, `/v2/${REPOSITORY}/manifests/1.0.0`), { headers: { ...bearer(pull), accept: IMAGE_MANIFEST } });
    assert.equal(get.status, 404);
  } finally {
    await registry.close();
  }
});

test('a manifest is held by the repository it was pushed to', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    const digest = registry.push(REPOSITORY, '1.0.0', { manifest: {}, wasm: Buffer.from('\0asm held') });
    const other = await tokenOf(registry, { scope: 'repository:acme/other:pull' });
    const read = await fetch(url(registry, `/v2/acme/other/manifests/${digest}`), { headers: bearer(other) });
    assert.equal(read.status, 404);
    const blob = await fetch(url(registry, `/v2/acme/other/blobs/${sha(Buffer.from('\0asm held'))}`), { headers: bearer(other), redirect: 'manual' });
    assert.equal(blob.status, 404);
  } finally {
    await registry.close();
  }
});

test('a manifest whose own media type is not its content type is refused', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    const push = await pushToken(registry);
    const config = Buffer.from('{}');
    const wasm = Buffer.from('\0asm module');
    for (const bytes of [config, wasm]) assert.equal((await upload(registry, { token: push, bytes })).status, 201);
    const body = JSON.parse(manifestOf(config, wasm).toString('utf8'));
    const mismatched = Buffer.from(JSON.stringify({ ...body, mediaType: INDEX }));
    const refused = await putManifest(registry, { token: push, tag: '0.14.0', bytes: mismatched });
    assert.equal(refused.status, 400);
    assert.equal(await errorCode(refused), 'MANIFEST_INVALID');
  } finally {
    await registry.close();
  }
});

test('an upload id works once, and only on the repository it was given for', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    const push = await pushToken(registry);
    const elsewhere = await tokenOf(registry, { scope: 'repository:acme/other:pull,push', password: 'pw' });
    const bytes = Buffer.from('a blob');
    const started = await fetch(url(registry, `/v2/${REPOSITORY}/blobs/uploads/`), { method: 'POST', headers: bearer(push) });
    const location = started.headers.get('location') ?? '';
    const target = new URL(location, url(registry, '/'));
    target.searchParams.set('digest', sha(bytes));
    const id = target.pathname.split('/').at(-1) ?? '';

    const crossed = new URL(`/v2/acme/other/blobs/uploads/${id}`, url(registry, '/'));
    crossed.searchParams.set('digest', sha(bytes));
    const wrong = await fetch(crossed, { method: 'PUT', headers: bearer(elsewhere), body: bytes });
    assert.equal(wrong.status, 404);
    assert.equal(await errorCode(wrong), 'BLOB_UPLOAD_UNKNOWN');

    assert.equal((await fetch(target, { method: 'PUT', headers: bearer(push), body: bytes })).status, 201);
    const again = await fetch(target, { method: 'PUT', headers: bearer(push), body: bytes });
    assert.equal(again.status, 404);
    assert.equal(await errorCode(again), 'BLOB_UPLOAD_UNKNOWN');
  } finally {
    await registry.close();
  }
});

test('what the registry records of a request leaves out the secret', async () => {
  const registry = await startFakeRegistry({ pushPassword: 'pw' });
  try {
    await tokenFor(registry, { scope: PUSH_SCOPE, password: 'pw' });
    await tokenFor(registry, { scope: PUSH_SCOPE, password: 'wrong' });
    const push = await pushToken(registry);
    await fetch(url(registry, `/v2/${REPOSITORY}/tags/list`), { headers: bearer(push) });
    await fetch(url(registry, '/v2/'));
    assert.deepEqual(
      registry.requests.map((r) => r.authorization),
      ['basic:matched', 'basic:wrong', 'basic:matched', 'bearer:push', 'none'],
    );
    assert.doesNotMatch(JSON.stringify(registry.requests), new RegExp(`${push}|bGlzdGVuLWZpcmU`));
  } finally {
    await registry.close();
  }
});

test('the fake as a process listens on this machine only, prints where, and ends when told to', async () => {
  const child = spawn(process.execPath, ['--require', 'tsx/cjs', join(__dirname, 'fake_registry_serve.ts')], {
    stdio: ['ignore', 'pipe', 'inherit'],
    env: { ...process.env, LF_FAKE_REGISTRY_PUSH_PASSWORD: 'pw' },
  });
  try {
    let printed = '';
    for await (const chunk of child.stdout) {
      printed += String(chunk);
      if (printed.includes('\n')) break;
    }
    const address = /^listening (127\.0\.0\.1:\d+)\n/.exec(printed)?.[1];
    assert.ok(address !== undefined, printed);
    const token = await fetch(`http://${address}/token?scope=${encodeURIComponent(PUSH_SCOPE)}`, {
      headers: { authorization: `Basic ${Buffer.from('listen-fire:pw').toString('base64')}` },
    });
    assert.equal(token.status, 200);
    const ended = once(child, 'exit');
    child.kill('SIGTERM');
    await ended;
    await assert.rejects(fetch(`http://${address}/v2/`));
  } finally {
    child.kill('SIGKILL');
  }
});
