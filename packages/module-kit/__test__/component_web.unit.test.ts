// The web globals a component's module code runs on, with the component's
// imports faked: the codec against Node's own (the Encoding standard's), the
// response headers, the timers and their cancelling, the console, and how
// fetch builds a request and reports what the host refused.

import { TextDecoder as NodeTextDecoder, TextEncoder as NodeTextEncoder } from 'node:util';

import type { ByteStreamReader, Fields, FutureReader, Method, Outcome, Request, Response, Scheme } from 'wasi:http/types@0.3.0';

import {
  ComponentHeaders,
  ComponentTextDecoder,
  ComponentTextEncoder,
  FetchFailure,
  componentConsole,
  componentFetch,
  componentTimers,
  type ComponentIntrinsics,
  type HttpImports,
  type WaitFor,
} from '../component/web';
import { POLICY_REFUSAL_CODE } from '../retry_fetch';

/** A deterministic stream of numbers in [0, 1). */
function seeded(seed: number): () => number {
  let state = seed;
  return () => {
    state = (state * 1_103_515_245 + 12_345) % 2_147_483_648;
    return state / 2_147_483_648;
  };
}

describe('TextDecoder', () => {
  const nodeDecoder = new NodeTextDecoder();
  const ours = new ComponentTextDecoder();

  test.each([
    ['ASCII', [0x68, 0x69]],
    ['two, three and four byte sequences', [0xc3, 0xa9, 0xe2, 0x9c, 0x93, 0xf0, 0x9f, 0x98, 0x80]],
    ['bytes that never start a sequence', [0xf5, 0xf8, 0xfe, 0xff, 0x41]],
    ['a lone continuation byte', [0x80, 0x41]],
    ['an overlong two byte form', [0xc0, 0x80]],
    ['an overlong three byte form', [0xe0, 0x80, 0x80]],
    ['an encoded surrogate', [0xed, 0xa0, 0x80]],
    ['past U+10FFFF', [0xf4, 0x90, 0x80, 0x80]],
    ['a sequence cut short at the end', [0x41, 0xe2, 0x82]],
    ['a sequence cut short by a lead byte', [0xe2, 0x41, 0x42]],
    ['a byte order mark', [0xef, 0xbb, 0xbf, 0x41]],
  ])('decodes %s as the Encoding standard does', (_, bytes) => {
    const input = new Uint8Array(bytes);
    expect(ours.decode(input)).toBe(nodeDecoder.decode(input));
  });

  test('decodes any bytes as Node does', () => {
    const random = seeded(7);
    // Lead and continuation bytes are drawn more often than ASCII, so most
    // inputs hold a sequence, valid or not.
    const pool = [0x41, 0x7f, 0x80, 0x8f, 0x90, 0x9f, 0xa0, 0xbf, 0xc0, 0xc1, 0xc2, 0xdf, 0xe0, 0xe1, 0xed, 0xef, 0xf0, 0xf4, 0xf5, 0xff];
    for (let round = 0; round < 5_000; round++) {
      const input = Uint8Array.from({ length: Math.floor(random() * 10) }, () => pool[Math.floor(random() * pool.length)]);
      expect([...input, ours.decode(input)]).toEqual([...input, nodeDecoder.decode(input)]);
    }
  });

  test('reads an ArrayBuffer and a view into a larger buffer', () => {
    const bytes = new Uint8Array([0x78, 0x78, 0xe2, 0x9c, 0x93, 0x79, 0x79]);
    expect(ours.decode(bytes.buffer)).toBe('xx✓yy');
    expect(ours.decode(new DataView(bytes.buffer, 2, 3))).toBe('✓');
    expect(ours.decode()).toBe('');
  });

  test('fatal throws on malformed input; ignoreBOM keeps the mark', () => {
    expect(() => new ComponentTextDecoder('utf-8', { fatal: true }).decode(new Uint8Array([0xc3]))).toThrow(TypeError);
    expect(new ComponentTextDecoder('utf-8', { fatal: true }).decode(new Uint8Array([0xc3, 0xa9]))).toBe('é');
    expect(new ComponentTextDecoder('utf8', { ignoreBOM: true }).decode(new Uint8Array([0xef, 0xbb, 0xbf, 0x41]))).toBe('﻿A');
  });

  test('refuses any encoding but UTF-8 by name, and streaming', () => {
    expect(() => new ComponentTextDecoder('latin1')).toThrow('decodes UTF-8 only, not "latin1"');
    expect(() => ours.decode(new Uint8Array([0x41]), { stream: true })).toThrow(TypeError);
  });
});

describe('TextEncoder', () => {
  const nodeEncoder = new NodeTextEncoder();
  const ours = new ComponentTextEncoder();

  test.each([
    ['ASCII', 'hi'],
    ['every sequence length', 'é✓😀'],
    ['a lone high surrogate', 'a\ud800b'],
    ['a lone low surrogate', 'a\udc00b'],
    ['a pair in the wrong order', '\udc00\ud800'],
    ['a high surrogate at the end', 'a\ud83d'],
  ])('encodes %s as the Encoding standard does', (_, text) => {
    expect([...ours.encode(text)]).toEqual([...nodeEncoder.encode(text)]);
  });

  test('encodes any UTF-16 as Node does', () => {
    const random = seeded(11);
    const pool = [0x41, 0x7f, 0x80, 0x7ff, 0x800, 0xd7ff, 0xd800, 0xdbff, 0xdc00, 0xdfff, 0xe000, 0xfffd, 0xffff];
    for (let round = 0; round < 5_000; round++) {
      const text = String.fromCharCode(...Array.from({ length: Math.floor(random() * 8) }, () => pool[Math.floor(random() * pool.length)]));
      expect([...ours.encode(text)]).toEqual([...nodeEncoder.encode(text)]);
    }
    expect([...ours.encode()]).toEqual([]);
  });
});

test('response headers fold names and repeated values as Headers does', () => {
  const headers = new ComponentHeaders([
    ['Content-Type', 'application/json'],
    ['Set-Cookie', 'a=1'],
    ['set-cookie', 'b=2'],
  ]);
  expect(headers.get('content-type')).toBe('application/json');
  expect(headers.get('SET-COOKIE')).toBe('a=1, b=2');
  expect(headers.get('retry-after')).toBeNull();
  expect(headers.has('Content-Type')).toBe(true);
  const seen: Array<[string, string]> = [];
  headers.forEach((value, name) => seen.push([name, value]));
  expect(seen).toEqual([...headers]);
  expect(seen).toEqual([
    ['content-type', 'application/json'],
    ['set-cookie', 'a=1, b=2'],
  ]);
});

describe('timers', () => {
  /** A wait-for whose waits end when the test says. */
  function clock() {
    const waits: Array<{ nanoseconds: bigint; end(): void; fail(): void; cancelled: boolean }> = [];
    const waitFor: WaitFor = (nanoseconds) => {
      let end: () => void = () => undefined;
      let fail: () => void = () => undefined;
      const wait = Object.assign(
        new Promise<void>((resolve, reject) => {
          end = () => resolve();
          fail = () => reject(new Error('cancelled'));
        }),
        { cancel: () => void (entry.cancelled = true) },
      );
      const entry = { nanoseconds, end, fail, cancelled: false };
      waits.push(entry);
      return wait;
    };
    return { waits, timers: componentTimers(waitFor) };
  }

  const settled = () => new Promise((done) => setImmediate(done));

  test('a timeout waits its milliseconds, then calls back with its arguments', async () => {
    const { waits, timers } = clock();
    const called: unknown[][] = [];
    timers.setTimeout((...args: unknown[]) => called.push(args), 1.2, 'a', 2);
    timers.setTimeout(() => called.push(['zero']), -5);
    expect(waits.map((wait) => wait.nanoseconds)).toEqual([2_000_000n, 0n]);
    expect(called).toEqual([]);
    waits[0].end();
    await settled();
    expect(called).toEqual([['a', 2]]);
  });

  test('a cleared timeout cancels its wait and never calls back', async () => {
    const { waits, timers } = clock();
    const called: string[] = [];
    const first = timers.setTimeout(() => called.push('first'), 10);
    const second = timers.setTimeout(() => called.push('second'), 10);
    expect(second).not.toBe(first);
    timers.clearTimeout(first);
    timers.clearTimeout(undefined);
    timers.clearTimeout(999);
    expect(waits.map((wait) => wait.cancelled)).toEqual([true, false]);
    // The wait ends anyway where it could not be cancelled.
    waits[0].end();
    waits[1].end();
    await settled();
    expect(called).toEqual(['second']);
  });

  test('a wait that fails drops its timeout without calling back', async () => {
    const { waits, timers } = clock();
    const called: string[] = [];
    const id = timers.setTimeout(() => called.push('late'), 10);
    waits[0].fail();
    await settled();
    timers.clearTimeout(id);
    expect(waits[0].cancelled).toBe(false);
    expect(called).toEqual([]);
  });
});

test('console writes each line to the host log at its level', () => {
  const lines: Array<[string, string]> = [];
  const hostConsole = componentConsole((level, message) => lines.push([level, message]));
  hostConsole.log('a', 1, { b: true });
  hostConsole.info('i');
  hostConsole.warn('w');
  hostConsole.error(new Error('boom'));
  hostConsole.debug('d');
  const circular: Record<string, unknown> = {};
  circular.self = circular;
  hostConsole.trace(circular);
  expect(lines.map(([level]) => level)).toEqual(['info', 'info', 'warn', 'error', 'debug', 'debug']);
  expect(lines[0][1]).toBe('a 1 {"b":true}');
  expect(lines[3][1]).toMatch(/^Error: boom/);
  expect(lines[5][1]).toBe('[object Object]');
});

describe('fetch', () => {
  /** A WASI error: the payload is the variant, as componentize-qjs throws it. */
  function wasiError(payload: unknown): Error {
    return Object.assign(new Error(`${String(payload)} (see error.payload)`), { payload });
  }

  class FakeFields {
    constructor(readonly entries: Array<[string, Uint8Array]>) {}
    copyAll(): Array<[string, Uint8Array]> {
      return this.entries;
    }
  }

  class FakeRequest {
    method: Method | undefined;
    scheme: Scheme | undefined;
    authority: string | undefined;
    path: string | undefined;
    constructor(
      readonly headers: Fields,
      readonly contents: ByteStreamReader | undefined,
      readonly refuse: { authority?: unknown },
    ) {}
    setMethod(method: Method): void {
      this.method = method;
    }
    setScheme(scheme: Scheme | undefined): void {
      this.scheme = scheme;
    }
    setAuthority(authority: string | undefined): void {
      if ('authority' in this.refuse) throw wasiError(this.refuse.authority);
      this.authority = authority;
    }
    setPathWithQuery(path: string | undefined): void {
      this.path = path;
    }
  }

  class FakeResponse {
    constructor(
      readonly status: number,
      readonly headers: Fields,
      readonly chunks: Uint8Array[],
      readonly failsAfterChunks?: unknown,
    ) {}
    getStatusCode(): number {
      return this.status;
    }
    getHeaders(): Fields {
      return this.headers;
    }
  }

  function future<T>(value: T | Promise<T>): FutureReader<T> {
    return { read: async () => await value, drop: () => undefined };
  }

  function byteStream(chunks: Uint8Array[], failure?: unknown): ByteStreamReader {
    async function* read() {
      for (const chunk of chunks) yield chunk;
      if (failure !== undefined) throw wasiError(failure);
    }
    return Object.assign(read(), { drop: () => undefined });
  }

  const utf8 = new NodeTextEncoder();

  /** Fake imports answering `respond`; what was sent is in `sent`. */
  function host(options: {
    respond?: (request: FakeRequest, body: Uint8Array | undefined) => Promise<FakeResponse>;
    refuseHeaders?: unknown;
    refuseAuthority?: unknown;
    failWrite?: boolean;
  }) {
    const requests = new Map<Request, FakeRequest>();
    const bodies = new Map<ByteStreamReader, Uint8Array>();
    const processed: Array<Promise<unknown>> = [];
    const responses = new Map<Response, FakeResponse>();
    const stream = Object.assign(
      (_type: number) => {
        const readable = byteStream([]);
        return {
          readable,
          writable: {
            writeAll: async (bytes: Uint8Array) => {
              bodies.set(readable, bytes);
              if (options.failWrite) throw wasiError({ tag: 'internal-error', val: 'the reader went away' });
              return bytes.length;
            },
            drop: () => undefined,
          },
        };
      },
      { U8: 0 },
    );
    const wit: ComponentIntrinsics = {
      Stream: stream,
      Future: {
        from: <T>(value: T | Promise<T>, type: number) => {
          if (type === 2) processed.push(Promise.resolve(value));
          return { readable: future(value) };
        },
        RESULT_OPTION_OTHER_ERROR_CODE: 1,
        RESULT_VOID_ERROR_CODE: 2,
      },
    };
    const imports: HttpImports = {
      Fields: {
        fromList: (entries) => {
          if (options.refuseHeaders !== undefined) throw wasiError(options.refuseHeaders);
          return new FakeFields(entries);
        },
      },
      Request: {
        new: (headers, contents) => {
          const request = new FakeRequest(headers, contents, 'refuseAuthority' in options ? { authority: options.refuseAuthority } : {});
          requests.set(request, request);
          return [request, future<Outcome>({ tag: 'ok' })];
        },
      },
      Response: {
        consumeBody: (response) => {
          const fake = responses.get(response);
          if (fake === undefined) throw new Error('not a response this host made');
          return [byteStream(fake.chunks, fake.failsAfterChunks), future({ tag: 'ok' })];
        },
      },
      send: async (request) => {
        const fake = requests.get(request);
        if (fake === undefined) throw new Error('not a request this host made');
        // The write is under way as the request goes: let it land.
        await new Promise((done) => setImmediate(done));
        const answered = await (options.respond ?? (async () => new FakeResponse(200, new FakeFields([]), [])))(
          fake,
          fake.contents === undefined ? undefined : bodies.get(fake.contents),
        );
        responses.set(answered, answered);
        return answered;
      },
      wit,
    };
    return { fetch: componentFetch(imports), requests, processed };
  }

  test('sends the method, scheme, authority, path, headers and body it was given', async () => {
    const { fetch, requests } = host({
      respond: async () =>
        new FakeResponse(201, new FakeFields([['Content-Type', utf8.encode('application/json')]]), [utf8.encode('{"ok":'), utf8.encode('"✓"}')]),
    });
    const response = await fetch('https://api.airtable.com/v0/bases?offset=x#ignored', {
      method: 'POST',
      headers: { Authorization: 'Bearer t', 'X-Name': 'Ünï' },
      body: '{"name":"✓"}',
    });
    const [sent] = [...requests.values()];
    expect(sent.method).toEqual({ tag: 'post' });
    expect(sent.scheme).toEqual({ tag: 'HTTPS' });
    expect(sent.authority).toBe('api.airtable.com');
    expect(sent.path).toBe('/v0/bases?offset=x');
    const headers = new ComponentHeaders(sent.headers.copyAll().map(([name, value]) => [name, new NodeTextDecoder().decode(value)]));
    expect([...headers]).toEqual([
      ['authorization', 'Bearer t'],
      ['x-name', 'Ünï'],
      ['content-type', 'text/plain;charset=UTF-8'],
      ['content-length', '14'],
    ]);
    expect(response.status).toBe(201);
    expect(response.ok).toBe(true);
    expect(response.headers.get('content-type')).toBe('application/json');
    expect(await response.json()).toEqual({ ok: '✓' });
    expect(new Uint8Array(await response.arrayBuffer())).toEqual(utf8.encode('{"ok":"✓"}'));
  });

  test('a GET with no path asks for /', async () => {
    const { fetch, requests } = host({});
    await fetch({ href: 'http://127.0.0.1:8080' });
    const [sent] = [...requests.values()];
    expect([sent.method, sent.scheme, sent.authority, sent.path]).toEqual([{ tag: 'get' }, { tag: 'HTTP' }, '127.0.0.1:8080', '/']);
  });

  test('refuses a URL it cannot send', async () => {
    const { fetch } = host({});
    await expect(fetch('/relative')).rejects.toThrow('needs an absolute http or https URL');
    await expect(fetch('ftp://example.com/')).rejects.toThrow(TypeError);
    const failure = await fetch('ftp://someone:secret@example.com/').catch((error: unknown) => error);
    expect(String(Reflect.get(Object(failure), 'message'))).toBe('fetch in a component needs an absolute http or https URL, not "ftp://example.com/"');
  });

  // With its port: a role module may be lent one port of a host (its base address override's) and not another.
  test('a host the module may not reach is a policy refusal, named with its port and without user info', async () => {
    const { fetch } = host({ respond: async () => Promise.reject(wasiError({ tag: 'HTTP-request-denied' })) });
    const failure = await fetch('https://user:pw@evil.example:8443/x').catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(FetchFailure);
    expect(failure).toMatchObject({ code: POLICY_REFUSAL_CODE, message: 'this module may not reach evil.example:8443: the host refused the request' });
    const plain = await fetch('https://evil.example/x').catch((error: unknown) => error);
    expect(plain).toMatchObject({ message: 'this module may not reach evil.example: the host refused the request' });
  });

  test('a failure whose case carries a record says what it holds', async () => {
    const { fetch } = host({ respond: async () => Promise.reject(wasiError({ tag: 'DNS-error', val: { rcode: 'NXDOMAIN', infoCode: 3 } })) });
    await expect(fetch('https://nowhere.example/')).rejects.toMatchObject({
      code: 'DNS-error',
      message: 'the request to nowhere.example failed: DNS-error (rcode NXDOMAIN, infoCode 3)',
    });
  });

  test("a failure whose case carries text or nothing says the case and the host's text", async () => {
    const carriesText = host({ respond: async () => Promise.reject(wasiError({ tag: 'internal-error', val: 'connection reset' })) });
    await expect(carriesText.fetch('https://a.example/')).rejects.toMatchObject({ code: 'internal-error', message: 'the request to a.example failed: internal-error (connection reset)' });
    const bare = host({ respond: async () => Promise.reject(wasiError({ tag: 'connection-refused' })) });
    await expect(bare.fetch('https://a.example/')).rejects.toMatchObject({ code: 'connection-refused', message: 'the request to a.example failed: connection-refused' });
    const notWasi = host({ respond: async () => Promise.reject(new Error('the host fell over')) });
    await expect(notWasi.fetch('https://a.example/')).rejects.toMatchObject({ code: 'internal-error', message: 'the request to a.example failed: the host fell over' });
  });

  test('user info WASI refuses while the request is built is a fetch failure with a code, and the message never shows it', async () => {
    const { fetch } = host({ refuseAuthority: undefined });
    const failure = await fetch('http://api.airtable.com:secret@127.0.0.1:8080/hello').catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(FetchFailure);
    expect(failure).toMatchObject({ code: 'invalid-authority', message: 'fetch in a component cannot send the user info in a URL to 127.0.0.1' });
    expect(String(Reflect.get(Object(failure), 'message'))).not.toMatch(/airtable|secret/);
  });

  test('an authority WASI refuses for another reason names the host', async () => {
    const { fetch } = host({ refuseAuthority: undefined });
    await expect(fetch('http://bad_host:8080/')).rejects.toMatchObject({
      code: 'invalid-authority',
      message: "fetch in a component could not set the request's host, bad_host",
    });
  });

  test('headers WASI refuses are a fetch failure carrying the case', async () => {
    const { fetch } = host({ refuseHeaders: { tag: 'forbidden' } });
    await expect(fetch('https://a.example/', { headers: { host: 'b.example' } })).rejects.toMatchObject({
      name: 'FetchFailure',
      code: 'forbidden',
      message: "fetch in a component could not set the request's headers (forbidden)",
    });
  });

  test('a body write that fails is reported once, by the request, never as an unhandled rejection', async () => {
    const unhandled: unknown[] = [];
    const note = (reason: unknown) => void unhandled.push(reason);
    process.on('unhandledRejection', note);
    try {
      const { fetch } = host({ failWrite: true, respond: async () => Promise.reject(wasiError({ tag: 'HTTP-request-body-size', val: 3 })) });
      await expect(fetch('https://a.example/', { method: 'PUT', body: new Uint8Array([1, 2, 3]) })).rejects.toMatchObject({ code: 'HTTP-request-body-size' });
      await new Promise((done) => setImmediate(done));
      await new Promise((done) => setImmediate(done));
    } finally {
      process.off('unhandledRejection', note);
    }
    expect(unhandled).toEqual([]);
  });

  test('a body that fails part way is a fetch failure, and the host is told', async () => {
    const { fetch, processed } = host({
      respond: async () => new FakeResponse(200, new FakeFields([]), [utf8.encode('half')], { tag: 'HTTP-response-incomplete' }),
    });
    await expect(fetch('https://a.example/')).rejects.toMatchObject({ code: 'HTTP-response-incomplete' });
    expect(await processed[0]).toEqual({
      tag: 'err',
      val: { tag: 'internal-error', val: 'the request to a.example failed: HTTP-response-incomplete' },
    });
  });
});
