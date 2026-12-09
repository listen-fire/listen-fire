// A container registry in memory, for `listen-fire add`, `install` and `update`
// (plans/registry-install-2026-12-09/PLAN-1-add-install.md, Decision 3). It speaks
// the read endpoints the client uses: a token, a list of tags (paged with a `Link`
// header), an image manifest by tag or digest, and a file by digest. A file request
// is redirected to a second server on another port, as GitHub's registry sends
// files from another host. Entries are put in with `push`; nothing is downloaded.
// It also takes pushes as the OCI distribution specification's "Pushing" section
// describes (a push token, a blob check, an upload in two requests, a manifest put),
// for the publish command's proof.

import { createHash, randomBytes } from 'node:crypto';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';

const IMAGE_MANIFEST = 'application/vnd.oci.image.manifest.v1+json';
const WASM_CONFIG = 'application/vnd.wasm.config.v0+json';
const WASM_FILE = 'application/wasm';
const MODULE_ARTIFACT = 'application/vnd.listen-fire.module.v1+json';
const EMPTY = 'application/vnd.oci.empty.v1+json';
const MODULE_ANNOTATION = 'io.github.listen-fire.module';
const EMPTY_BYTES = Buffer.from('{}');

export interface PushedEntry {
  manifest: Record<string, unknown>;
  /** The component's file: the WebAssembly layout. Without it, the layout other kinds take. */
  wasm?: Buffer;
  /** `false`: no module manifest annotation, so the entry is not a module. */
  annotation?: false;
  /** How many `application/wasm` layers the entry lists (one unless a test breaks it). */
  layers?: number;
  /** The bytes the file host serves for the layer, when a test wants them to differ from `wasm`. */
  served?: Buffer;
}

export interface FakeRequest {
  method: string;
  path: string;
  authorization?: string;
  accept?: string;
  port: number;
}

export interface FakeRegistry {
  /** `127.0.0.1:<port>` */
  address: string;
  /** Points `tag` at the entry and returns the image manifest's digest. Pushing a tag again moves it. */
  push(repository: string, tag: string, entry: PushedEntry): string;
  /** Answers a request for the entry `digest` names with another entry's bytes, as a registry that lost its integrity would. */
  serveInstead(digest: string, entry: PushedEntry): void;
  requests: FakeRequest[];
  /** Every list of tags names this as its next page (an absolute address, or a path on the registry). */
  nextPage: string | undefined;
  /** How many redirects a file request goes through before the bytes: at least one, the first to the file host. */
  fileRedirects: number;
  close(): Promise<void>;
}

const sha = (bytes: Buffer): string => `sha256:${createHash('sha256').update(bytes).digest('hex')}`;

function imageManifest(entry: PushedEntry): Buffer {
  const annotations = entry.annotation === false ? {} : { [MODULE_ANNOTATION]: JSON.stringify(entry.manifest) };
  const empty = { mediaType: EMPTY, digest: sha(EMPTY_BYTES), size: EMPTY_BYTES.length };
  if (entry.wasm !== undefined) {
    const layer = { mediaType: WASM_FILE, digest: sha(entry.wasm), size: entry.wasm.length };
    return Buffer.from(
      JSON.stringify({
        schemaVersion: 2,
        mediaType: IMAGE_MANIFEST,
        config: { mediaType: WASM_CONFIG, digest: sha(EMPTY_BYTES), size: EMPTY_BYTES.length },
        layers: Array.from({ length: entry.layers ?? 1 }, () => layer),
        annotations,
      }),
    );
  }
  return Buffer.from(
    JSON.stringify({
      schemaVersion: 2,
      mediaType: IMAGE_MANIFEST,
      artifactType: MODULE_ARTIFACT,
      config: { ...empty, data: EMPTY_BYTES.toString('base64') },
      layers: Array.from({ length: entry.layers ?? 1 }, () => empty),
      annotations,
    }),
  );
}

async function listen(server: Server): Promise<number> {
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  const address: AddressInfo | string | null = server.address();
  if (address === null || typeof address === 'string') throw new Error('the fake registry has no port');
  return address.port;
}

export async function startFakeRegistry(
  options: {
    private?: { password: string };
    pageSize?: number;
    /** Each answer of the registry waits this long, so a command is still running while a test starts another. */
    delayMs?: number;
    /** What `listen-fire:<password>` must be to get a token that can write. Without it, every write is refused. */
    pushPassword?: string;
    /** Where an upload goes on (its `Location`), when a test wants it elsewhere than this registry. */
    uploadLocation?: (repository: string, id: string) => string;
    /** That many manifest puts answer 500 before one is taken. */
    failManifestPuts?: number;
    /** A blob check answers a redirect instead of 200 or 404, as a registry that serves blobs from another host may. */
    redirectBlobChecks?: boolean;
  } = {},
): Promise<FakeRegistry> {
  const tags = new Map<string, Map<string, string>>();
  const manifests = new Map<string, Buffer>();
  const files = new Map<string, Buffer>();
  const tokens = new Map<string, 'pull' | 'push'>();
  // Blobs are held per repository, as a real registry holds them; `files` is the bytes by digest.
  const held = new Map<string, Set<string>>();
  const uploads = new Map<string, string>();
  let manifestPutsToFail = options.failManifestPuts ?? 0;
  const requests: FakeRequest[] = [];

  const record = (request: IncomingMessage, port: number): URL => {
    const url = new URL(request.url ?? '/', 'http://fake');
    const authorization = request.headers.authorization;
    const accept = request.headers.accept;
    requests.push({
      method: request.method ?? 'GET',
      path: `${url.pathname}${url.search}`,
      ...(authorization === undefined ? {} : { authorization }),
      ...(accept === undefined ? {} : { accept }),
      port,
    });
    return url;
  };

  const fileServer = createServer((request, response) => {
    const url = record(request, filePort);
    const hop = /^\/hop\/(\d+)\/(sha256:[0-9a-f]{64})$/.exec(url.pathname);
    if (hop !== null) {
      const left = Number(hop[1]);
      const digest = hop[2] ?? '';
      if (left > 0) return redirect(response, `http://127.0.0.1:${filePort}/hop/${left - 1}/${digest}`);
      const bytes = files.get(digest);
      if (bytes === undefined) return answer(response, 404, { errors: [{ code: 'BLOB_UNKNOWN' }] });
      response.writeHead(200, { 'content-type': 'application/octet-stream', 'content-length': bytes.length });
      return response.end(bytes);
    }
    answer(response, 404, {});
  });

  const registry: FakeRegistry = {
    address: '',
    push(repository, tag, entry) {
      const bytes = imageManifest(entry);
      const digest = sha(bytes);
      manifests.set(digest, bytes);
      if (entry.wasm !== undefined) files.set(sha(entry.wasm), entry.served ?? entry.wasm);
      if (entry.wasm !== undefined) holds(repository, [sha(entry.wasm)]);
      const repo = tags.get(repository) ?? new Map<string, string>();
      repo.set(tag, digest);
      tags.set(repository, repo);
      return digest;
    },
    serveInstead(digest, entry) {
      manifests.set(digest, imageManifest(entry));
      if (entry.wasm !== undefined) files.set(sha(entry.wasm), entry.served ?? entry.wasm);
    },
    requests,
    nextPage: undefined,
    fileRedirects: 1,
    close: async () => {
      await Promise.all([server, fileServer].map((s) => new Promise<void>((done) => s.close(() => done()))));
    },
  };

  const holds = (repository: string, digests: string[]): void => {
    const set = held.get(repository) ?? new Set<string>();
    for (const digest of digests) set.add(digest);
    held.set(repository, set);
  };

  const kindOf = (request: IncomingMessage): 'pull' | 'push' | undefined => {
    const given = request.headers.authorization ?? '';
    return given.startsWith('Bearer ') ? tokens.get(given.slice('Bearer '.length)) : undefined;
  };
  const authorized = (request: IncomingMessage): boolean => kindOf(request) !== undefined;
  const mayPush = (request: IncomingMessage): boolean => kindOf(request) === 'push';

  const challenge = (response: ServerResponse, repository: string, rights: 'pull' | 'pull,push' = 'pull'): void => {
    response.writeHead(401, {
      'content-type': 'application/json',
      'www-authenticate': `Bearer realm="http://${registry.address}/token",service="${registry.address}",scope="repository:${repository}:${rights}"`,
    });
    response.end(JSON.stringify({ errors: [{ code: 'UNAUTHORIZED' }] }));
  };

  const token = (request: IncomingMessage, url: URL, response: ServerResponse): void => {
    const wantsPush = url.searchParams.getAll('scope').some((scope) => scope.split(':').at(-1)?.split(',').includes('push') === true);
    const basic = (password: string): string => `Basic ${Buffer.from(`listen-fire:${password}`).toString('base64')}`;
    if (wantsPush) {
      if (options.pushPassword === undefined || request.headers.authorization !== basic(options.pushPassword)) {
        return answer(response, 401, { errors: [{ code: 'DENIED' }] });
      }
    } else if (options.private !== undefined && request.headers.authorization !== basic(options.private.password)) {
      return answer(response, 401, { errors: [{ code: 'DENIED' }] });
    }
    const issued = randomBytes(12).toString('hex');
    tokens.set(issued, wantsPush ? 'push' : 'pull');
    answer(response, 200, { token: issued });
  };

  const tagList = (response: ServerResponse, url: URL, repository: string): void => {
    const held = tags.get(repository);
    if (held === undefined) return answer(response, 404, { errors: [{ code: 'NAME_UNKNOWN' }] });
    const all = [...held.keys()].sort();
    const last = url.searchParams.get('last');
    const from = last === null ? 0 : all.indexOf(last) + 1;
    const size = options.pageSize ?? all.length;
    const page = all.slice(from, from + size);
    const headers: Record<string, string> = { 'content-type': 'application/json' };
    const more = from + size < all.length;
    if (registry.nextPage !== undefined) headers.link = `<${registry.nextPage}>; rel="next"`;
    else if (more) headers.link = `</v2/${repository}/tags/list?n=${size}&last=${page.at(-1) ?? ''}>; rel="next"`;
    response.writeHead(200, headers);
    response.end(JSON.stringify({ name: repository, tags: page }));
  };

  const readBody = async (request: IncomingMessage): Promise<Buffer> => {
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(Buffer.isBuffer(chunk) ? chunk : Buffer.from(String(chunk)));
    return Buffer.concat(chunks);
  };

  const startUpload = (response: ServerResponse, repository: string): void => {
    const id = randomBytes(12).toString('hex');
    uploads.set(id, repository);
    response.writeHead(202, { location: options.uploadLocation?.(repository, id) ?? `/v2/${repository}/blobs/uploads/${id}`, 'content-length': 0 });
    response.end();
  };

  const finishUpload = async (request: IncomingMessage, response: ServerResponse, input: { url: URL; repository: string; id: string }): Promise<void> => {
    const bytes = await readBody(request);
    if (uploads.get(input.id) !== input.repository) return answer(response, 404, { errors: [{ code: 'BLOB_UPLOAD_UNKNOWN' }] });
    const digest = input.url.searchParams.get('digest') ?? '';
    if (!/^sha256:[0-9a-f]{64}$/.test(digest) || sha(bytes) !== digest) return answer(response, 400, { errors: [{ code: 'DIGEST_INVALID' }] });
    uploads.delete(input.id);
    files.set(digest, bytes);
    holds(input.repository, [digest]);
    response.writeHead(201, { location: `/v2/${input.repository}/blobs/${digest}`, 'docker-content-digest': digest, 'content-length': 0 });
    response.end();
  };

  const putManifest = async (request: IncomingMessage, response: ServerResponse, input: { repository: string; reference: string }): Promise<void> => {
    const bytes = await readBody(request);
    if (manifestPutsToFail > 0) {
      manifestPutsToFail -= 1;
      return answer(response, 500, { errors: [{ code: 'UNKNOWN' }] });
    }
    const invalid = (): void => answer(response, 400, { errors: [{ code: 'MANIFEST_INVALID' }] });
    if (request.headers['content-type']?.split(';')[0]?.trim() !== IMAGE_MANIFEST) return invalid();
    let parsed: unknown;
    try {
      parsed = JSON.parse(bytes.toString('utf8'));
    } catch {
      return invalid();
    }
    if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return invalid();
    const wanted: unknown[] = [];
    if ('config' in parsed) wanted.push(parsed.config);
    if ('layers' in parsed && Array.isArray(parsed.layers)) wanted.push(...parsed.layers);
    const digests: string[] = [];
    for (const descriptor of wanted) {
      if (typeof descriptor !== 'object' || descriptor === null || !('digest' in descriptor) || typeof descriptor.digest !== 'string') return invalid();
      digests.push(descriptor.digest);
    }
    if (digests.some((digest) => held.get(input.repository)?.has(digest) !== true)) {
      return answer(response, 400, { errors: [{ code: 'MANIFEST_BLOB_UNKNOWN' }] });
    }
    const digest = sha(bytes);
    if (input.reference.startsWith('sha256:') && input.reference !== digest) return answer(response, 400, { errors: [{ code: 'DIGEST_INVALID' }] });
    manifests.set(digest, bytes);
    if (!input.reference.startsWith('sha256:')) {
      const repo = tags.get(input.repository) ?? new Map<string, string>();
      repo.set(input.reference, digest);
      tags.set(input.repository, repo);
    }
    response.writeHead(201, { location: `/v2/${input.repository}/manifests/${digest}`, 'docker-content-digest': digest, 'content-length': 0 });
    response.end();
  };

  const server = createServer(async (request, response) => {
    const url = record(request, registryPort);
    if (options.delayMs !== undefined) await new Promise((later) => setTimeout(later, options.delayMs));
    if (url.pathname === '/token') return token(request, url, response);
    if (url.pathname === '/v2/' || url.pathname === '/v2') return authorized(request) ? answer(response, 200, {}) : challenge(response, '');

    const upload = /^\/v2\/(.+)\/blobs\/uploads\/([^/]*)$/.exec(url.pathname);
    if (upload !== null) {
      const repository = upload[1] ?? '';
      const id = upload[2] ?? '';
      if (!mayPush(request)) return challenge(response, repository, 'pull,push');
      if (request.method === 'POST' && id === '') return startUpload(response, repository);
      if (request.method === 'PUT' && id !== '') return finishUpload(request, response, { url, repository, id });
      return answer(response, 405, { errors: [{ code: 'UNSUPPORTED' }] });
    }

    const route = /^\/v2\/(.+)\/(tags\/list|manifests\/[^/]+|blobs\/[^/]+)$/.exec(url.pathname);
    if (route === null) return answer(response, 404, {});
    const repository = route[1] ?? '';
    const what = route[2] ?? '';
    if (request.method === 'PUT' && what.startsWith('manifests/')) {
      if (!mayPush(request)) return challenge(response, repository, 'pull,push');
      return putManifest(request, response, { repository, reference: what.slice('manifests/'.length) });
    }
    if (!authorized(request)) return challenge(response, repository);
    if (what === 'tags/list') return tagList(response, url, repository);
    if (what.startsWith('manifests/')) {
      const reference = what.slice('manifests/'.length);
      const digest = reference.startsWith('sha256:') ? reference : tags.get(repository)?.get(reference);
      const bytes = digest === undefined ? undefined : manifests.get(digest);
      if (digest === undefined || bytes === undefined) return answer(response, 404, { errors: [{ code: 'MANIFEST_UNKNOWN' }] });
      response.writeHead(200, { 'content-type': IMAGE_MANIFEST, 'docker-content-digest': digest, 'content-length': bytes.length });
      return response.end(request.method === 'HEAD' ? undefined : bytes);
    }
    const digest = what.slice('blobs/'.length);
    if (request.method === 'HEAD') {
      const bytes = files.get(digest);
      if (held.get(repository)?.has(digest) !== true || bytes === undefined) return answer(response, 404, { errors: [{ code: 'BLOB_UNKNOWN' }] });
      if (options.redirectBlobChecks === true) return redirect(response, `http://127.0.0.1:${filePort}/hop/0/${digest}`);
      response.writeHead(200, { 'content-length': bytes.length, 'docker-content-digest': digest });
      return response.end();
    }
    if (!files.has(digest)) return answer(response, 404, { errors: [{ code: 'BLOB_UNKNOWN' }] });
    redirect(response, `http://127.0.0.1:${filePort}/hop/${registry.fileRedirects - 1}/${digest}`);
  });

  const registryPort = await listen(server);
  const filePort = await listen(fileServer);
  registry.address = `127.0.0.1:${registryPort}`;
  return registry;
}

function answer(response: ServerResponse, status: number, body: unknown): void {
  response.writeHead(status, { 'content-type': 'application/json' });
  response.end(JSON.stringify(body));
}

function redirect(response: ServerResponse, location: string): void {
  response.writeHead(307, { location });
  response.end();
}
