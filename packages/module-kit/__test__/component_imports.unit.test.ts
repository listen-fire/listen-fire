// What a component's request, or a URL it hands its host, comes to in Node:
// checked by the host `fetch` will connect to, sent with its redirects handed
// back, and refused when the embedder's fetch followed one anyway. And the
// random bytes Node lends a component.

import { createServer, type Server } from 'node:http';
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { loadComponentBytes } from '../component_host';
import { CALL_MEMBER } from '../component/call';
import { componentImports, fetchAsModule, getRandomBytes, importedNames, InstanceCalls, mayReach, modelsImport, MOST_RANDOM_BYTES_PER_CALL, RANDOM_VERSION, type ComponentCall, type HttpShim } from '../component_imports';
import { lentAddress, originOf, type Origin } from '../lent_address';
import { HOST_CALL_ENDED, HOST_CALL_PAST_DEADLINE, endedByHost, retryingFetch, vendorFileRefusal } from '../retry_fetch';

function origin(text: string): Origin {
  const read = originOf(text);
  if (read === undefined) throw new Error(`${text} is not an origin`);
  return read;
}

const hosts = { declared: ['api.airtable.com'], origins: [origin('http://127.0.0.1:5123')], anyHost: false };

interface ReachCase {
  comment: string;
  url: string;
  declared: string[];
  anyHost: boolean;
  origins: string[];
  callOrigin?: string;
  lendAnyAddress?: boolean;
  allowed: boolean;
}

const REACH_CASES: { cases: ReachCase[] } = JSON.parse(readFileSync(path.join(__dirname, '../../engine-contracts/conformance/module-reach.json'), 'utf8'));

/** As a request of a call is checked: the base URLs every call is lent, and the call's credential address as this host lends it. */
function reachable(reaching: ReachCase, lendAnyAddress: boolean): boolean {
  const { url, declared, anyHost, origins, callOrigin } = reaching;
  const lentToTheCall = callOrigin === undefined ? undefined : lentAddress({ module: 'm', field: 'url', address: callOrigin, lendAnyAddress });
  const lent = [...origins.map(origin), ...(lentToTheCall?.kind === 'lent' ? [lentToTheCall.origin] : [])];
  const read = originOf(url);
  return read !== undefined && mayReach(read, { declared, anyHost, origins: lent });
}

test('the shared reach cases hold', () => {
  expect(REACH_CASES.cases.length).toBeGreaterThan(0);
  for (const reaching of REACH_CASES.cases) {
    // A case that names no host setting holds on both.
    for (const lendAnyAddress of reaching.lendAnyAddress === undefined ? [false, true] : [reaching.lendAnyAddress]) {
      expect([reaching.comment, lendAnyAddress, reachable(reaching, lendAnyAddress)]).toEqual([reaching.comment, lendAnyAddress, reaching.allowed]);
    }
  }
});

const NODE_ONLY_CASES: { cases: Array<ReachCase & { host: string }> } = JSON.parse(
  readFileSync(path.join(__dirname, '../../engine-contracts/conformance/module-reach-node.json'), 'utf8'),
);

test('the Node only reach cases hold, as Node lends by default, and the shared table holds none of them', () => {
  expect(NODE_ONLY_CASES.cases.length).toBeGreaterThan(0);
  // The Rust runner reads the shared table whole and has no such setting: a case that needs it off must not be there.
  expect(REACH_CASES.cases.filter((reaching) => reaching.lendAnyAddress === false)).toEqual([]);
  const notForThisHost: string[] = [];
  for (const reaching of NODE_ONLY_CASES.cases) {
    if (reaching.host !== 'node') {
      notForThisHost.push(reaching.comment);
      continue;
    }
    const setting = reaching.lendAnyAddress ?? false;
    expect([reaching.comment, setting, reachable(reaching, setting)]).toEqual([reaching.comment, setting, reaching.allowed]);
  }
  expect(notForThisHost).toEqual([]);
});

test('a URL a module hands its host to fetch may reach any host when the module may, and only then', async () => {
  const any = recording();
  const reached = await fetchAsModule({ url: 'https://files.example/signed', fetch: any.fetch, hosts: { ...hosts, anyHost: true } });
  expect(reached.kind).toBe('answered');
  const named = recording();
  expect(await fetchAsModule({ url: 'https://files.example/signed', fetch: named.fetch, hosts })).toEqual({ kind: 'denied', what: 'https://files.example' });
  expect(named.asked).toEqual([]);
  const plain = recording();
  expect(await fetchAsModule({ url: 'http://files.example/signed', fetch: plain.fetch, hosts: { ...hosts, anyHost: true } })).toEqual({ kind: 'denied', what: 'http://files.example' });
});

function recording(answer: () => Response = () => new Response('ok')): { fetch: typeof fetch; asked: Array<{ url: string; redirect: RequestRedirect | undefined }> } {
  const asked: Array<{ url: string; redirect: RequestRedirect | undefined }> = [];
  return {
    asked,
    fetch: async (input, init) => {
      asked.push({ url: String(input), redirect: init?.redirect });
      return answer();
    },
  };
}

test('a request goes out through fetch with its redirects handed back', async () => {
  const { fetch, asked } = recording();
  const fetched = await fetchAsModule({ url: 'https://api.airtable.com/v0/meta', fetch, hosts });
  expect(fetched.kind).toBe('answered');
  expect(asked).toEqual([{ url: 'https://api.airtable.com/v0/meta', redirect: 'manual' }]);
});

test('the host checked is the one the URL connects to, after any user info', async () => {
  const { fetch, asked } = recording();
  const fetched = await fetchAsModule({ url: 'http://127.0.0.1:5123@intranet.example/x', fetch, hosts });
  expect(fetched).toEqual({ kind: 'denied', what: 'http://intranet.example' });
  expect(asked).toEqual([]);
});

test('a URL with a user name or password is refused before the platform fetch sees it, and never repeated', async () => {
  const { fetch, asked } = recording();
  const fetched = await fetchAsModule({ url: 'https://ann:hunter2@api.airtable.com/v0/meta', fetch, hosts });
  expect(fetched).toEqual({ kind: 'denied', what: 'https://api.airtable.com', why: 'a URL with a user name or password is not sent' });
  expect(asked).toEqual([]);
  expect(await fetchAsModule({ url: 'https://ann:hunter2@files.example/x', fetch, hosts })).toEqual({ kind: 'denied', what: 'https://files.example' });
});

test('a URL over anything but http or https is refused before it is fetched', async () => {
  const { fetch, asked } = recording();
  expect(await fetchAsModule({ url: 'file://127.0.0.1/etc/passwd', fetch, hosts })).toEqual({ kind: 'denied', what: 'anything over file' });
  expect(asked).toEqual([]);
});

test("an answer the embedder's fetch reached by following a redirect is refused by name", async () => {
  const { fetch } = recording(() => Object.defineProperty(new Response('moved on'), 'redirected', { value: true }));
  const fetched = await fetchAsModule({ url: 'http://127.0.0.1:5123/x', fetch, hosts });
  expect(fetched).toEqual({ kind: 'followed', message: expect.stringMatching(/followed a redirect .*must be sent with redirect: 'manual'/) });
});

test('an answer from a host the module may not reach is refused by name', async () => {
  const { fetch } = recording(() => Object.defineProperty(new Response('elsewhere'), 'url', { value: 'http://intranet.example/x' }));
  const fetched = await fetchAsModule({ url: 'http://127.0.0.1:5123/x', fetch, hosts });
  expect(fetched).toEqual({ kind: 'followed', message: expect.stringMatching(/it answered from intranet\.example/) });
});

test('an IPv6 address written in a long form is answered from the origin that was sent to, not refused as a followed redirect', async () => {
  // As undici answers: its `url` is the request's, written in the one normal form.
  const normal = (input: string | URL | Request) => new URL(String(input)).href;
  for (const [lent, url] of [
    ['http://[0:0:0:0:0:0:0:1]:9', 'http://[0:0:0:0:0:0:0:1]:9/x'],
    ['https://[2001:0db8::1]', 'https://[2001:0db8::1]/x'],
  ] as const) {
    const asked: string[] = [];
    const answering: typeof fetch = async (input) => {
      asked.push(String(input));
      return Object.defineProperty(new Response('ok'), 'url', { value: normal(input) });
    };
    const fetched = await fetchAsModule({ url, fetch: answering, hosts: { declared: [], anyHost: false, origins: [origin(lent)] } });
    expect([url, fetched.kind]).toEqual([url, 'answered']);
    expect(asked).toHaveLength(1);
  }
});

test('random bytes are as many as asked, fresh each time, and at most the limit in one answer', () => {
  expect(getRandomBytes(0n)).toEqual(new Uint8Array(0));
  const first = getRandomBytes(32n);
  const second = getRandomBytes(32n);
  expect(first).toHaveLength(32);
  expect(Buffer.from(first).equals(Buffer.from(second))).toBe(false);
  // A short answer, which WASI allows: the component asks again for the rest.
  expect(getRandomBytes(BigInt(MOST_RANDOM_BYTES_PER_CALL) + 1n)).toHaveLength(MOST_RANDOM_BYTES_PER_CALL);
  expect(getRandomBytes(2n ** 64n - 1n)).toHaveLength(MOST_RANDOM_BYTES_PER_CALL);
});

/** A component with nothing in it but these imports, each an empty instance. */
function componentImporting(names: readonly string[]): Uint8Array {
  const text = (name: string) => [name.length, ...Buffer.from(name)];
  const emptyInstanceType = [0x07, 0x03, 0x01, 0x42, 0x00];
  const imports = names.flatMap((name) => [0x00, ...text(name), 0x05, 0x00]);
  const section = [names.length, ...imports];
  return new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x0d, 0x00, 0x01, 0x00, ...emptyInstanceType, 0x0a, section.length, ...section]);
}

test('the random interface is lent at the version the kit\'s world imports', () => {
  const world = readFileSync(path.join(__dirname, '../wit/module.wit'), 'utf8');
  expect(world).toContain(`import wasi:random/random@${RANDOM_VERSION};`);
});

test('a component\'s imports are read with their versions', () => {
  expect(importedNames(componentImporting(['wasi:random/random@0.3.0', 'wasi:clocks/monotonic-clock@0.2.12']))).toEqual(['wasi:random/random@0.3.0', 'wasi:clocks/monotonic-clock@0.2.12']);
});

test('a component that imports the random interface at the version lent loads', async () => {
  const loaded = await loadComponentBytes(componentImporting([`wasi:random/random@${RANDOM_VERSION}`]), { name: 'lent', shown: 'lent.wasm' }).then(
    () => 'loaded',
    (error: unknown) => (error instanceof Error ? error.message : String(error)),
  );
  // It is refused for having no adapter to call, which comes after its imports are accepted.
  expect(loaded).toBe('the WebAssembly module lent.wasm has no adapter');
});

test('a component that imports another version of the random interface is refused by name, with the version asked and the version lent', async () => {
  await expect(loadComponentBytes(componentImporting(['wasi:random/random@0.2.12']), { name: 'drifted', shown: 'drifted.wasm' })).rejects.toThrow(
    `the WebAssembly module drifted.wasm imports wasi:random/random at version 0.2.12, and this host lends it at version ${RANDOM_VERSION} (the one module-kit's world imports)`,
  );
});

test('a component that imports the random interface with no version is refused by name too', async () => {
  await expect(loadComponentBytes(componentImporting(['wasi:random/random']), { name: 'bare', shown: 'bare.wasm' })).rejects.toThrow(
    /imports wasi:random\/random at version \(none\), and this host lends it at version/,
  );
});

/** `wasi:http/client`'s `send` over calls `running`, with a shim whose refusals are plain objects. */
function sender(running: Map<string, ComponentCall>, body: { readAll(): Promise<unknown> } | null = null) {
  const shim: HttpShim = {
    types: { Fields: {}, Request: {}, RequestOptions: {}, Response: {} },
    httpError: (tag, message) => ({ payload: { tag, val: message } }),
    httpErrorFrom: (error) => ({ payload: { tag: 'internal-error', val: String(error) } }),
    response: ({ status }) => ({ status }),
    schemeToString: (scheme) => scheme,
    consumeBody: () => body,
  };
  const client: unknown = componentImports({ shim, reaches: [], reachesAnyHost: false, calls: new InstanceCalls(running) })['wasi:http/client'];
  const send: unknown = typeof client === 'object' && client !== null ? Reflect.get(client, 'send') : undefined;
  if (typeof send !== 'function') throw new Error('no send');
  return (url: string, call?: string): Promise<unknown> => {
    const { protocol, host, pathname } = new URL(url);
    const headers: Array<[string, Uint8Array]> = call === undefined ? [] : [['lf-call', new TextEncoder().encode(call)]];
    const request = {
      getScheme: () => protocol.slice(0, -1),
      getAuthority: () => host,
      getPathWithQuery: () => pathname,
      getHeaders: () => ({ copyAll: () => headers }),
      getMethod: () => ({ tag: body === null ? 'GET' : 'POST' }),
      _resolve: () => {},
    };
    return Reflect.apply(send, client, [request]).then(
      (answer: unknown) => answer,
      (error: unknown) => (typeof error === 'object' && error !== null ? Reflect.get(error, 'payload') : error),
    );
  };
}

test("a request reaches only the origins lent to the call it names, and a request of no running call is never sent", async () => {
  const a = recording();
  const b = recording();
  const running = new Map<string, ComponentCall>([
    ['call-a', { fetch: a.fetch, signal: new AbortController().signal, lent: [origin('http://127.0.0.1:5123')], log: { warn: () => {} } }],
    ['call-b', { fetch: b.fetch, signal: new AbortController().signal, lent: [origin('http://127.0.0.1:5124')], log: { warn: () => {} } }],
  ]);
  const send = sender(running);
  expect(await send('http://127.0.0.1:5123/own', 'call-a')).toEqual({ status: 200 });
  // Tenant A's address on tenant B's call, while both are in flight.
  expect(await send('http://127.0.0.1:5123/stolen', 'call-b')).toEqual({ tag: 'HTTP-request-denied', val: undefined });
  expect(await send('http://127.0.0.1:5123/x')).toEqual({ tag: 'internal-error', val: expect.stringMatching(/this one names no call/) });
  expect(await send('http://127.0.0.1:5123/x', 'made-up')).toEqual({ tag: 'internal-error', val: HOST_CALL_ENDED });
  running.delete('call-a');
  expect(await send('http://127.0.0.1:5123/x', 'call-a')).toEqual({ tag: 'internal-error', val: HOST_CALL_ENDED });
  expect([a.asked.map(({ url }) => url), b.asked]).toEqual([['http://127.0.0.1:5123/own'], []]);
});

test("a request made after its call was let go is refused with the words the tool uses, and the kit's retry makes no further attempt", async () => {
  const running = new Map<string, ComponentCall>([['call', { fetch: recording().fetch, signal: new AbortController().signal, lent: [origin('http://127.0.0.1:5123')], log: { warn: () => {} } }]]);
  const send = sender(running);
  running.delete('call');
  const refused = await send('http://127.0.0.1:5123/x', 'call');
  expect(refused).toEqual({ tag: 'internal-error', val: HOST_CALL_ENDED });
  const val = Reflect.get(Object(refused), 'val');
  expect(endedByHost(new Error(val))).toBe(true);
  let attempts = 0;
  const asking = retryingFetch(
    (_input: string): Promise<Response> => {
      attempts += 1;
      return Promise.reject(new Error(val));
    },
    { sleep: () => Promise.resolve() },
  );
  await expect(asking('http://127.0.0.1:5123/x')).rejects.toThrow(HOST_CALL_ENDED);
  expect(attempts).toBe(1);
});

test("a request cut in flight by its call's end says why in the tool's words: past the deadline, or ended", async () => {
  const hangs: typeof fetch = (_input, init) =>
    new Promise((_done, fail) => init?.signal?.addEventListener('abort', () => fail(init.signal?.reason), { once: true }));
  for (const [why, said] of [[HOST_CALL_PAST_DEADLINE, HOST_CALL_PAST_DEADLINE], [HOST_CALL_ENDED, HOST_CALL_ENDED]] as const) {
    const requests = new AbortController();
    const running = new Map<string, ComponentCall>([['call', { fetch: hangs, signal: requests.signal, lent: [origin('http://127.0.0.1:5123')], log: { warn: () => {} } }]]);
    const sent = sender(running)('http://127.0.0.1:5123/x', 'call');
    await new Promise((done) => setTimeout(done, 20));
    requests.abort(why);
    expect(await sent).toEqual({ tag: 'internal-error', val: said });
  }
});

/** `lf:module/host-models`'s `call` over calls `running` and the embedder's `models`; a refusal comes back as the text the import throws. */
function asker(running: Map<string, ComponentCall>, models: (request: string) => Promise<string>) {
  const door: unknown = modelsImport({ calls: new InstanceCalls(running), models });
  const call: unknown = typeof door === 'object' && door !== null ? Reflect.get(door, 'call') : undefined;
  if (typeof call !== 'function') throw new Error('no host-models call');
  return (request: Record<string, unknown>): Promise<unknown> =>
    Reflect.apply(call, door, [JSON.stringify(request)]).then(
      (answer: unknown) => answer,
      (refused: unknown) => ({ refused }),
    );
}

const ASK = { label: 'asker.name-it', system: 'Name it', userMessage: 'Vireo' };
const oneCall = (signal = new AbortController().signal) => new Map<string, ComponentCall>([['call', { fetch: recording().fetch, signal, lent: [], log: { warn: () => {} } }]]);

test("a models ask that names a running call reaches the embedder's models without the member that names it", async () => {
  const seen: unknown[] = [];
  const ask = asker(oneCall(), async (request) => {
    seen.push(JSON.parse(request));
    return '{"text":"named","cost":[]}';
  });
  expect(await ask({ ...ASK, [CALL_MEMBER]: 'call' })).toBe('{"text":"named","cost":[]}');
  expect(seen).toEqual([ASK]);
});

test("a models ask made after its call was let go is refused with the words the tool uses, and the embedder's models are not asked", async () => {
  const seen: unknown[] = [];
  const calls = oneCall();
  const ask = asker(calls, async (request) => {
    seen.push(request);
    return '{"text":"never","cost":[]}';
  });
  calls.delete('call');
  expect(await ask({ ...ASK, [CALL_MEMBER]: 'call' })).toEqual({ refused: HOST_CALL_ENDED });
  expect(await ask({ ...ASK, [CALL_MEMBER]: 'made-up' })).toEqual({ refused: HOST_CALL_ENDED });
  expect(seen).toEqual([]);
});

test("a models ask cut in flight by its call's end says why in the tool's words: past the deadline, or ended", async () => {
  for (const why of [HOST_CALL_PAST_DEADLINE, HOST_CALL_ENDED]) {
    const requests = new AbortController();
    const asked = asker(oneCall(requests.signal), () => new Promise<string>(() => {}))({ ...ASK, [CALL_MEMBER]: 'call' });
    await new Promise((done) => setTimeout(done, 20));
    requests.abort(why);
    expect(await asked).toEqual({ refused: why });
  }
});

test("a request a call's unlent address refuses says why in that call's log, by name", async () => {
  const warned: string[] = [];
  const unlent = 'module "mcp": the address in "url" is http://127.0.0.1:9001; this host lends a credential\'s address over https on port 443 only (the embedding program allows others with lendAnyAddress)';
  const running = new Map<string, ComponentCall>([['call', { fetch: recording().fetch, signal: new AbortController().signal, lent: [], unlent, log: { warn: (message) => warned.push(message) } }]]);
  expect(await sender(running)('http://127.0.0.1:9001/mcp', 'call')).toEqual({ tag: 'HTTP-request-denied', val: undefined });
  expect(warned).toEqual([`listen-fire refused this module's request to http://127.0.0.1:9001: ${unlent}`]);
});

/** A vendor that records every connection it is made and every request it is sent. */
async function recordingVendor(): Promise<{ origin: string; connections: number; requests: number; close(): Promise<void> }> {
  const seen = { connections: 0, requests: 0 };
  const server: Server = createServer((_request, response) => {
    seen.requests += 1;
    response.end('ok');
  });
  server.on('connection', () => (seen.connections += 1));
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the vendor has no port');
  const { port } = address;
  return {
    origin: `http://127.0.0.1:${port}`,
    get connections() {
      return seen.connections;
    },
    get requests() {
      return seen.requests;
    },
    close: () => new Promise<void>((done) => server.close(() => done())),
  };
}

// Whether a write whose body is a file a vendor holds can have reached the vendor: the host reads a request's body whole before it
// sends the request, so a body that is refused as it is opened sends nothing, not even a connection.
test('a request whose body is a file the vendor holds is refused before anything is sent, and one with a readable body is sent', async () => {
  const vendor = await recordingVendor();
  try {
    const running = new Map<string, ComponentCall>([['call', { fetch, signal: new AbortController().signal, lent: [origin(vendor.origin)], log: { warn: () => {} } }]]);
    const refused = await sender(running, { readAll: () => Promise.reject(vendorFileRefusal('slack')) })(`${vendor.origin}/upload`, 'call');
    expect(refused).toEqual({ tag: 'internal-error', val: expect.stringContaining(vendorFileRefusal('slack')) });
    expect([vendor.connections, vendor.requests]).toEqual([0, 0]);

    const sent = await sender(running, { readAll: async () => new Uint8Array([1, 2, 3]) })(`${vendor.origin}/upload`, 'call');
    expect(sent).toEqual({ status: 200 });
    expect(vendor.requests).toBe(1);
  } finally {
    await vendor.close();
  }
});
