// The embedded host over Airtable built as a WebAssembly component: the same
// file `listen-fire` runs, loaded in this process as an ordinary adapter. A
// tenant connected with its base URL at fake-channels reads a table's records
// and creates one through it. The hello fixture proves what Airtable cannot
// show cheaply: a host the package does not list is refused by name, two calls
// overlap on one instance, each request goes out as its own call's even once
// the calls have waited, a crash answers its call and the next call starts
// afresh, and a Node without JSPI is refused by name.

import { execFileSync, spawn, type ChildProcess } from 'node:child_process';
import { createServer } from 'node:http';
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';

import { fileValue } from 'engine-contracts';
import { loadComponent, loadComponentBytes, loadComponentModule } from 'module-kit/component_host';
import type { AdapterModuleDefinition, ModuleContext, ModuleLog } from 'module-kit';
import { memoryKv, noCredential, refusingFiles, moduleContext } from 'module-kit';

import { createEmbeddedHost } from '..';

const REPO = resolve(__dirname, '../../..');
const AIRTABLE = join(REPO, 'modules/airtable/dist/airtable.wasm');
const HELLO = join(REPO, 'crates/module-component/tests/fixture/hello/hello.wasm');
const REACHER_BUILD = join(REPO, 'packages/module-kit/__test__/fixtures/reacher/build.mjs');

jest.setTimeout(60_000);

interface Fake {
  url: string;
  json(path: string, body?: unknown): Promise<unknown>;
  stop(): Promise<void>;
}

async function fakeChannels(): Promise<Fake> {
  const cwd = mkdtempSync(join(tmpdir(), 'lf-embed-component-fake-'));
  const child: ChildProcess = spawn(process.execPath, [join(REPO, 'packages/fake-channels/bin/fake-channels.cjs')], {
    cwd,
    env: { ...process.env, FAKE_CHANNELS_PORT: '0' },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const exited = new Promise<void>((done) => child.once('exit', () => done()));
  const url = await new Promise<string>((found, failed) => {
    if (child.stdout === null) return failed(new Error('fake-channels has no stdout'));
    createInterface({ input: child.stdout }).on('line', (line) => {
      const port = /running on http:\/\/127\.0\.0\.1:(\d+)/.exec(line)?.[1];
      if (port !== undefined) found(`http://127.0.0.1:${port}`);
    });
    void exited.then(() => failed(new Error('fake-channels exited before listening')));
  });
  const json = async (path: string, body?: unknown): Promise<unknown> => {
    const answer = await fetch(`${url}${path}`, body === undefined ? {} : { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    expect(answer.status).toBe(200);
    return answer.json();
  };
  return { url, json, stop: async () => (child.kill('SIGTERM'), exited) };
}

const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

describe('a WebAssembly component in the embedded host', () => {
  let fake: Fake;
  let airtable: AdapterModuleDefinition;

  beforeAll(async () => {
    fake = await fakeChannels();
    // Airtable's package names `baseUrl` as its address field (lf.addressField); the fake is plain http.
    airtable = await loadComponentModule(AIRTABLE, { reaches: ['api.airtable.com'], addressField: 'baseUrl', lendAnyAddress: true });
  });
  afterAll(async () => {
    await fake.stop();
  });

  it("reads a table's records and creates one, for a tenant whose base URL is the fake's", async () => {
    await fake.json('/admin/airtable/seed', {
      entities: [{ entity_type: 'record:appTEST001:tblCOMPANIES', id: 'recINITECH', data: { id: 'recINITECH', createdTime: '2026-12-01T00:00:00.000Z', fields: { Name: 'Initech', Stage: 'Open' } } }],
    });
    const requested: string[] = [];
    const host = createEmbeddedHost({
      modules: [{ module: airtable, package: '@lf/airtable' }],
      // The embedder's fetch: every request the component sends passes through
      // it. An embedded connection is positioned by its host, not its program.
      moduleHost: () => ({
        log: SILENT,
        constructionArgs: { base: 'Pipeline Tracker' },
        fetch: (input, init) => {
          requested.push(String(input));
          return fetch(input, init);
        },
      }),
    });
    await host.connect('acme', { name: 'crm_key', module: airtable, credential: { access_token: 'fake', baseUrl: `${fake.url}/airtable` } });
    const source = `import { \`@lf/airtable\` as airtable } from adapters
import { crm_key } from credentials

crm = connect airtable using crm_key

function file(run: <manual-[:Invocations]->>) {
  seeded = only(crm-[c:Companies WHERE c.Name == "Initech"]->)
  if (exists(seeded)) {
    write crm-[:Companies]-> { unique by (Name)
      Name: "\${seeded.Name} \${run.Text}" }
  }
}

listen to manual-[:Invocations]-> fire file
`;
    const saved = await host.save('acme', { name: 'file', source });
    expect(saved.saved ? [] : saved.problems).toEqual([]);

    const [ran, ...more] = await host.run('acme', { program: 'file', text: 'by hand' });
    expect(more).toEqual([]);
    expect(ran?.outcome).toMatchObject({ ok: true, parked: false });
    const stored = JSON.stringify(await fake.json('/airtable/v0/appTEST001/tblCOMPANIES'));
    expect(stored).toMatch(/Initech by hand/);
    expect(requested.length).toBeGreaterThan(0);
    expect(requested.every((url) => url.startsWith(`${fake.url}/airtable/`))).toBe(true);
  });
});

/** A server answering each request with its path, once `together` requests
 *  are in, or once released. */
async function holding(together: number): Promise<{ url: string; requests: () => number; release: () => void; close: () => void }> {
  const waiting: Array<() => void> = [];
  let requests = 0;
  const server = createServer((request, response) => {
    requests++;
    waiting.push(() => response.end(`hi ${request.url ?? ''}`));
    if (waiting.length >= together) waiting.splice(0).forEach((send) => send());
  });
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const { port } = server.address() as AddressInfo;
  return {
    url: `http://127.0.0.1:${port}`,
    requests: () => requests,
    release: () => waiting.splice(0).forEach((send) => send()),
    close: () => {
      server.closeAllConnections();
      server.close();
    },
  };
}

/** The hello fixture answers its own envelope (not the adapter protocol's), so
 *  it is called through the loaded component itself rather than an adapter. */
describe('the hello fixture through the loader', () => {
  const envelope = (fields: Record<string, unknown>) => ({ envelope: fields });
  const context = (overrides: Partial<Parameters<typeof moduleContext>[0]> = {}): ModuleContext =>
    moduleContext({
      tenant: 'acme',
      credential: noCredential('hello declares none'),
      log: SILENT,
      files: refusingFiles('none'),
      kv: memoryKv(),
      validateResults: false,
      ...overrides,
    });

  it('refuses a host the package does not list, by name, once', async () => {
    const server = await holding(1);
    try {
      const hello = await loadComponent(HELLO, { reaches: ['api.airtable.com'] });
      const answer = JSON.parse(await hello.call(context(), envelope({ url: `${server.url}/hello`, retrying: true })));
      expect(answer).toMatchObject({ code: 'LF_POLICY_REFUSAL', attempts: 1 });
      expect(answer.error).toMatch(/may not reach 127\.0\.0\.1/);
      expect(server.requests()).toBe(0);
    } finally {
      server.close();
    }
  });

  it('keeps a copy loaded for named hosts apart from one loaded for any host, and still refuses plain http to a host it did not name', async () => {
    const server = await holding(1);
    try {
      const named = await loadComponent(HELLO, { reaches: [] });
      const anyHost = await loadComponent(HELLO, { reaches: [], reachesAnyHost: true });
      expect(anyHost).not.toBe(named);
      expect(await loadComponent(HELLO, { reaches: [], reachesAnyHost: true })).toBe(anyHost);
      const answer = JSON.parse(await anyHost.call(context(), envelope({ url: `${server.url}/hello`, retrying: true })));
      expect(answer).toMatchObject({ code: 'LF_POLICY_REFUSAL', attempts: 1 });
      expect(answer.error).toMatch(/may not reach 127\.0\.0\.1/);
      expect(server.requests()).toBe(0);
    } finally {
      server.close();
    }
  });

  it("reaches the origin of the call's own base URL, through its ctx.fetch", async () => {
    const server = await holding(1);
    try {
      const hello = await loadComponent(HELLO, { reaches: [] });
      const seen: string[] = [];
      const ctx = context({ baseUrlOverride: server.url, fetch: (input, init) => (seen.push(String(input)), fetch(input, init)) });
      expect(await hello.call(ctx, envelope({ config: true }))).toBe(server.url);
      expect(await hello.call(ctx, envelope({ url: `${server.url}/hello` }))).toBe('hi /hello');
      expect(seen).toEqual([`${server.url}/hello`]);
    } finally {
      server.close();
    }
  });

  it('takes two calls at once on one instance, each through its own ctx.fetch', async () => {
    const server = await holding(2);
    try {
      const hello = await loadComponent(HELLO, { reaches: [] });
      const through = (tenant: string, seen: string[]) =>
        context({ tenant, baseUrlOverride: server.url, fetch: (input, init) => (seen.push(String(input)), fetch(input, init)) });
      const a: string[] = [];
      const b: string[] = [];
      // The server answers neither until both are in: calls that cannot overlap time out.
      const answers = await Promise.race([
        Promise.all([
          hello.call(through('acme', a), envelope({ url: `${server.url}/a` })),
          hello.call(through('globex', b), envelope({ url: `${server.url}/b` })),
        ]),
        new Promise<never>((_, late) => setTimeout(() => late(new Error('the second call never started while the first waited')), 20_000).unref()),
      ]);
      expect(answers).toEqual(['hi /a', 'hi /b']);
      expect([a, b]).toEqual([[`${server.url}/a`], [`${server.url}/b`]]);
    } finally {
      server.close();
    }
  });

  it("sends a call's retry, after it has waited, through its own ctx.fetch while another call waits", async () => {
    // A holds its request open on one host; B's first answer is a 503, so B
    // waits and asks again. B's retry is resumed by the instance's shared loop.
    const a = await holding(2);
    let bTries = 0;
    const b = createServer((_request, response) => {
      bTries++;
      if (bTries === 1) {
        response.statusCode = 503;
        response.setHeader('retry-after', '0');
        response.end('busy');
      } else response.end('b ok');
    });
    await new Promise<void>((listening) => b.listen(0, '127.0.0.1', listening));
    const bUrl = `http://127.0.0.1:${(b.address() as AddressInfo).port}`;
    const aUrl = a.url.replace('127.0.0.1', 'localhost');
    try {
      const hello = await loadComponent(HELLO, { reaches: [] });
      const seen = { a: [] as string[], b: [] as string[] };
      const through = (tenant: 'a' | 'b', base: string) =>
        context({ tenant, baseUrlOverride: base, fetch: (input, init) => (seen[tenant].push(String(input)), fetch(input, init)) });
      const first = hello.call(through('a', aUrl), envelope({ url: `${aUrl}/a` }));
      while (a.requests() === 0) await new Promise((next) => setTimeout(next, 10));
      expect(await hello.call(through('b', bUrl), envelope({ url: `${bUrl}/b`, retrying: true }))).toBe('b ok');
      a.release();
      expect(await first).toBe('hi /a');
      expect(seen).toEqual({ a: [`${aUrl}/a`], b: [`${bUrl}/b`, `${bUrl}/b`] });
    } finally {
      a.close();
      b.closeAllConnections();
      b.close();
    }
  });

  it('hands a redirect back to the module rather than follow it past the allowed hosts', async () => {
    const unlisted = createServer((_request, response) => response.end('internal secret'));
    await new Promise<void>((listening) => unlisted.listen(0, 'localhost', listening));
    const secret = `http://localhost:${(unlisted.address() as AddressInfo).port}/secret`;
    let secretAsked = 0;
    unlisted.on('request', () => secretAsked++);
    const redirecting = createServer((_request, response) => {
      response.writeHead(302, { location: secret });
      response.end('moved');
    });
    await new Promise<void>((listening) => redirecting.listen(0, '127.0.0.1', listening));
    const base = `http://127.0.0.1:${(redirecting.address() as AddressInfo).port}`;
    try {
      // Its own reaches, so an instance that has served no other user's host.
      const hello = await loadComponent(HELLO, { reaches: ['redirects.example'] });
      expect(await hello.call(context({ baseUrlOverride: base }), envelope({ url: `${base}/go` }))).toBe('moved');
      expect(secretAsked).toBe(0);
    } finally {
      redirecting.close();
      unlisted.close();
    }
  });

  it("refuses, by name, an answer the embedder's fetch reached by following a redirect", async () => {
    const unlisted = createServer((_request, response) => response.end('internal secret'));
    await new Promise<void>((listening) => unlisted.listen(0, 'localhost', listening));
    const secret = `http://localhost:${(unlisted.address() as AddressInfo).port}/secret`;
    const redirecting = createServer((_request, response) => {
      response.writeHead(302, { location: secret });
      response.end('moved');
    });
    await new Promise<void>((listening) => redirecting.listen(0, '127.0.0.1', listening));
    const base = `http://127.0.0.1:${(redirecting.address() as AddressInfo).port}`;
    try {
      const hello = await loadComponent(HELLO, { reaches: ['followed.example'] });
      // An embedder's fetch that ignores the redirect it was asked to hand back.
      const following: typeof fetch = (input, init) => fetch(input, { ...init, redirect: 'follow' });
      const answer = JSON.parse(await hello.call(context({ baseUrlOverride: base, fetch: following }), envelope({ url: `${base}/go` })));
      expect(answer.error).toMatch(/the embedder's ctx\.fetch followed a redirect \(it answered from localhost\): a WebAssembly module's request must be sent with redirect: 'manual'/);
      expect(answer.error).not.toMatch(/internal secret/);
    } finally {
      redirecting.close();
      unlisted.close();
    }
  });

  it("refuses, by name, an answer the embedder's fetch says came from a host the module may not reach", async () => {
    const server = await holding(1);
    try {
      const hello = await loadComponent(HELLO, { reaches: ['elsewhere.example'] });
      const elsewhere: typeof fetch = async (input, init) => {
        const answer = await fetch(input, init);
        return Object.defineProperty(answer, 'url', { value: 'https://intranet.example/hello' });
      };
      const answer = JSON.parse(await hello.call(context({ baseUrlOverride: server.url, fetch: elsewhere }), envelope({ url: `${server.url}/hello` })));
      expect(answer.error).toMatch(/it answered from intranet\.example/);
    } finally {
      server.close();
    }
  });

  it("refuses a request that names no call before it leaves, and fails the call telling the caller to rebuild", async () => {
    const server = await holding(1);
    try {
      const hello = await loadComponent(HELLO, { reaches: [] });
      // Refused before it leaves, and the call fails with the rebuild remedy (the module's own text, "this one names no call", goes to the module).
      await expect(hello.call(context({ baseUrlOverride: server.url }), envelope({ url: `${server.url}/hello`, untagged: true }))).rejects.toThrow(
        'module "hello" was built against an older module-kit than this host runs (it sent a request through the global fetch): rebuild it against this module-kit',
      );
      expect(server.requests()).toBe(0);
    } finally {
      server.close();
    }
  });

  // A credential's address is the call's only for as long as the call runs: however it ends, nothing it was lent stays.
  const ADDRESSED = { reaches: [], addressField: 'url', lendAnyAddress: true } as const;
  const asCredential = (fields: Record<string, unknown>, address: string) => ({ ...envelope(fields), credentialAddress: address });

  it("lends nothing once a call that was lent an address has crashed", async () => {
    const a = await holding(1);
    const b = await holding(1);
    try {
      const hello = await loadComponent(HELLO, ADDRESSED);
      await expect(hello.call(context({ tenant: 'acme' }), asCredential({ trap: true }, a.url))).rejects.toThrow(/crashed during "handle"/);
      const answer = JSON.parse(await hello.call(context({ tenant: 'globex' }), asCredential({ url: `${a.url}/stolen` }, b.url)));
      expect(answer.error).toMatch(/may not reach 127\.0\.0\.1:\d+: the host refused the request/);
      expect(a.requests()).toBe(0);
    } finally {
      a.close();
      b.close();
    }
  });

  it('lends nothing once a call that was lent an address is past its time limit, to that call nor to a later one', async () => {
    const a = await holding(1);
    const b = await holding(1);
    try {
      const hello = await loadComponent(HELLO, { ...ADDRESSED, callDeadlineMs: 200 });
      // It fetches its own address only after its limit has passed.
      await expect(hello.call(context({ tenant: 'acme' }), asCredential({ url: `${a.url}/late`, after: 600 }, a.url))).rejects.toThrow(/did not answer "handle" within 0\.2s/);
      const answer = JSON.parse(await hello.call(context({ tenant: 'globex' }), asCredential({ url: `${a.url}/stolen` }, b.url)));
      expect(answer.error).toMatch(/may not reach 127\.0\.0\.1:\d+: the host refused the request/);
      await new Promise((later) => setTimeout(later, 800));
      expect(a.requests()).toBe(0);
    } finally {
      a.close();
      b.close();
    }
  });

  it("hands back a redirect from a credential's address rather than follow it to another host", async () => {
    const elsewhere = await holding(1);
    const redirecting = createServer((_request, response) => {
      response.writeHead(302, { location: `${elsewhere.url}/secret` });
      response.end('moved');
    });
    await new Promise<void>((listening) => redirecting.listen(0, '127.0.0.1', listening));
    const own = `http://127.0.0.1:${(redirecting.address() as AddressInfo).port}`;
    try {
      const hello = await loadComponent(HELLO, ADDRESSED);
      expect(await hello.call(context(), asCredential({ url: `${own}/go` }, own))).toBe('moved');
      expect(elsewhere.requests()).toBe(0);
    } finally {
      redirecting.close();
      elsewhere.close();
    }
  });

  it('answers a crash as a crashed module, and the next call starts afresh', async () => {
    const hello = await loadComponent(HELLO, { reaches: [] });
    expect(await hello.call(context(), envelope({ count: true }))).toBe('1');
    expect(await hello.call(context(), envelope({ count: true }))).toBe('2');
    await expect(hello.call(context(), envelope({ trap: true }))).rejects.toThrow(/crashed during "handle".*starts afresh on the next call/);
    expect(await hello.call(context(), envelope({ count: true }))).toBe('1');
  });

  it('refuses a component that imports what this host does not lend, by name, before it starts', async () => {
    const fixture = join(__dirname, 'fixtures/stranger');
    const out = join(mkdtempSync(join(tmpdir(), 'lf-embed-component-stranger-')), 'stranger.wasm');
    // Built with module-kit's own componentize-qjs, against the fixture's world.
    const building = `const { createRequire } = require('node:module');
const fs = require('node:fs');
const { componentize } = createRequire(${JSON.stringify(join(REPO, 'packages/module-kit/package.json'))})('componentize-qjs');
componentize({ witPath: ${JSON.stringify(join(fixture, 'stranger.wit'))}, world: 'stranger', jsSource: fs.readFileSync(${JSON.stringify(join(fixture, 'stranger.js'))}, 'utf8') })
  .then(({ component }) => fs.writeFileSync(${JSON.stringify(out)}, component));`;
    execFileSync(process.execPath, ['-e', building]);
    await expect(loadComponent(out)).rejects.toThrow(/stranger\.wasm imports lf:stranger\/extra, which this host does not lend/);
  });

  it('refuses a module that offers functions, naming the loader that loads it', async () => {
    const dictionary = join(REPO, 'test-modules/dictionary/dist/dictionary.wasm');
    await expect(loadComponentModule(dictionary)).rejects.toThrow(
      'module "dictionary" offers functions (a plugin module), and loadComponentModule and loadComponentBytes answer adapters: load it with loadModuleBytes',
    );
  });

  it('refuses a missing file by name', async () => {
    await expect(loadComponentModule(join(REPO, 'modules/airtable/dist/nothing.wasm'))).rejects.toThrow(/nothing\.wasm.*no such file/);
  });

  it('refuses, by name and with the install command, a host without the transpiler', () => {
    // A Node process whose resolver cannot find jco's transpiler, as a host
    // that never installed module-kit's optional peers.
    const at = mkdtempSync(join(tmpdir(), 'lf-embed-component-peers-'));
    const hiding = join(at, 'hide_transpiler.cjs');
    writeFileSync(
      hiding,
      `const Module = require('node:module');
const resolve = Module._resolveFilename;
Module._resolveFilename = function (request, ...rest) {
  if (request.startsWith('@bytecodealliance/jco-transpile')) throw Object.assign(new Error('Cannot find module ' + request), { code: 'MODULE_NOT_FOUND' });
  return resolve.call(this, request, ...rest);
};
`,
    );
    const loading = `require(${JSON.stringify(join(REPO, 'packages/module-kit/component_host.ts'))}).loadComponentModule(${JSON.stringify(HELLO)}).then(() => console.log('loaded'), (error) => console.log(error.message))`;
    const said = execFileSync(process.execPath, ['--require', 'tsx/cjs', '--require', hiding, '-e', loading], { cwd: join(REPO, 'packages/module-kit'), encoding: 'utf8' });
    expect(said).toMatch(/needs @bytecodealliance\/jco-transpile, which is not installed: .*npm install @bytecodealliance\/jco-transpile@0\.25\.0 @bytecodealliance\/preview3-shim@0\.15\.0/);
  });

  it('refuses a Node without JSPI by name', async () => {
    const suspending = Reflect.get(WebAssembly, 'Suspending');
    Reflect.deleteProperty(WebAssembly, 'Suspending');
    try {
      await expect(loadComponentModule(HELLO)).rejects.toThrow(/Node 24\.20 or later/);
    } finally {
      Reflect.set(WebAssembly, 'Suspending', suspending);
    }
  });
});

/** The reacher fixture, as an adapter: what it hands its host (a file's URL,
 *  an update to its credential) can take it no further than it may reach. */
describe('what a component hands its host', () => {
  let reacher: string;
  beforeAll(() => {
    reacher = execFileSync(process.execPath, [REACHER_BUILD], { encoding: 'utf8' }).trim();
  });

  /** A connection of the fixture, its credential's fields `fields`. The host
   *  stores an update over them, as a host does, and lists it in `stored`. */
  const connected = (definition: AdapterModuleDefinition, fields: Record<string, string>, stored: Array<Record<string, string>>, overrides: Partial<Parameters<typeof moduleContext>[0]> = {}) =>
    definition.create(
      moduleContext({
        tenant: 'acme',
        credential: {
          name: 'reacher',
          fields: async () => ({ ...fields }),
          update: async (update) => {
            stored.push(update);
            Object.assign(fields, update);
          },
        },
        log: SILENT,
        files: refusingFiles('none'),
        kv: memoryKv(),
        validateResults: false,
        ...overrides,
      }),
    );
  // As the engine hands it: the owning instance, with its credential, which stays on this side.
  const file = (url: string) => ({ ref: { __brand: 'FileRef' as const, name: 'report.pdf', url, source: { adapterType: 'reacher', credentialId: 'acme_reacher', handle: 'h1' } } });

  it('refuses a file at a host the component may not reach, by name, and never asks it', async () => {
    const unlisted = await holding(1);
    try {
      const module = await loadComponentModule(reacher, { reaches: ['files.example'] });
      const adapter = connected(module, {}, []);
      await expect(adapter.resolveFileRef?.(file(`${unlisted.url}/report.pdf`))).rejects.toThrow(
        /module "reacher" handed its host a URL this module may not reach \(http:\/\/127\.0\.0\.1:\d+\): the host refused the request/,
      );
      expect(unlisted.requests()).toBe(0);
    } finally {
      unlisted.close();
    }
  });

  it("fetches a file at its user's own host through ctx.fetch, as the component itself could", async () => {
    const own = await holding(1);
    try {
      const module = await loadComponentModule(reacher, { reaches: ['own-files.example'] });
      const seen: string[] = [];
      const adapter = connected(module, {}, [], { baseUrlOverride: own.url, fetch: (input, init) => (seen.push(String(input)), fetch(input, init)) });
      const resolved = await adapter.resolveFileRef?.(file(`${own.url}/report.pdf`));
      expect(seen).toEqual([`${own.url}/report.pdf`]);
      const chunks: Buffer[] = [];
      for await (const chunk of resolved?.stream ?? []) chunks.push(Buffer.from(chunk));
      expect(Buffer.concat(chunks).toString()).toBe('hi /report.pdf');
    } finally {
      own.close();
    }
  });

  it("refuses a file its user's host answers with a redirect, by name, and lets go of the answer's body", async () => {
    const module = await loadComponentModule(reacher, { reaches: ['files.example'] });
    let cancelled = false;
    const body = new ReadableStream<Uint8Array>({ cancel: () => void (cancelled = true) });
    const redirecting = async () => new Response(body, { status: 302, headers: { location: 'https://elsewhere.example/r.pdf' } });
    const adapter = connected(module, {}, [], { baseUrlOverride: 'https://own.example', fetch: redirecting });
    await expect(adapter.resolveFileRef?.(file('https://own.example/r.pdf?token=t0k'))).rejects.toThrow(
      'module "reacher": its file at https://own.example could not be read (HTTP 302)',
    );
    expect(cancelled).toBe(true);
  });

  it('sends every file in the wire spelling, in a write and in a position, as the engine hands it in process', async () => {
    const module = await loadComponentModule(reacher, { reaches: ['files.example'] });
    const adapter = connected(module, {}, []);
    // An attachment another instance owns, named with its credential and construction args, which stay on this side.
    const descriptor = {
      __brand: 'FileRef' as const,
      name: 'a.pdf',
      source: { adapterType: 'gmail', credentialId: 'acme_mail', constructionArgs: { inbox: 'ops' }, handle: 'h1' },
    };
    const onWire = { __brand: 'FileRef', name: 'a.pdf', source: { ownerAdapterType: 'gmail', handle: 'h1' } };
    const stored = { __brand: 'FileRef' as const, name: 'b.pdf', source: { store: 'document' as const, objectUri: 'movement-files/acme/b.pdf' } };
    const write = adapter.createRecord({
      recordType: 'Things',
      fields: { attachment: fileValue(descriptor), copies: [fileValue(stored)] },
      mutationContext: { source: { type: 'api' }, occurredAt: '2026-12-06T00:00:00.000Z' },
    });
    const refused = await write.then(
      () => '',
      (error: unknown) => (error instanceof Error ? error.message : String(error)),
    );
    const handed = JSON.parse(refused.slice(refused.indexOf('{')));
    expect(handed.fields).toEqual({
      attachment: onWire,
      copies: [{ __brand: 'FileRef', name: 'b.pdf', source: { ownerAdapterType: 'document-store', handle: 'movement-files/acme/b.pdf' } }],
    });
    // A resource position's file, named as its owning instance's (the engine's `ownedFilesAdapter`).
    const read = await adapter.getFieldValue({
      position: { adapterType: 'reacher', recordType: 'Resource', identity: { kind: 'unstable', data: { kind: 'attachment', fileRef: descriptor } } },
      fieldId: 'title',
    });
    expect(JSON.parse(String(read)).identity.data.fileRef).toEqual(onWire);
  });

  it('the same bytes with two lists of allowed hosts are two modules, each held to its own list', async () => {
    const bytes = readFileSync(reacher);
    const seen: string[] = [];
    const answering: typeof fetch = async (input) => (seen.push(String(input)), new Response('hi'));
    const loaded = (reaches: string[]) => loadComponentBytes(bytes, { name: 'reacher', shown: 'lf-modules/@acme/reacher/module.wasm', reaches });
    // The narrower list loads first, so a cache that ignored the list would hand its module to the wider one.
    const narrow = await loaded(['elsewhere.example']);
    const wide = await loaded(['files.example']);
    expect(wide).not.toBe(narrow);
    const at = file('https://files.example/report.pdf');
    await expect(connected(narrow, {}, [], { fetch: answering }).resolveFileRef?.(at)).rejects.toThrow(/may not reach \(https:\/\/files\.example\)/);
    expect(seen).toEqual([]);
    await connected(wide, {}, [], { fetch: answering }).resolveFileRef?.(at);
    expect(seen).toEqual(['https://files.example/report.pdf']);
  });

  // Each a field this host reads as its user's configuration: the address field (in any letter case), and the app a credential refreshes as.
  it.each(['baseUrl', 'BASEURL', 'client_id'])('refuses an update to its credential\'s %s, by name: nothing is stored, and the next call still cannot reach that host', async (field) => {
    const unlisted = await holding(1);
    try {
      const module = await loadComponentModule(reacher, { reaches: ['moves.example'], addressField: 'baseUrl' });
      const stored: Array<Record<string, string>> = [];
      const adapter = connected(module, { moveField: field, moveTo: `${unlisted.url}/moved` }, stored);
      const refusal = `module "reacher" answered an update to its credential's ${field}: a WebAssembly module may not change what its host reads as its user's configuration, which only its user sets`;
      await expect(adapter.listEntryPoints()).rejects.toThrow(refusal);
      expect(stored).toEqual([]);
      await expect(adapter.listEntryPoints()).rejects.toThrow(refusal);
      expect(unlisted.requests()).toBe(0);
    } finally {
      unlisted.close();
    }
  });
});

/** What a credential's address lends: the origin of the field the package names (`addressField`), to
 *  the calls made with that credential only, though one instance serves every tenant. */
describe("a credential's address", () => {
  let reacher: string;
  beforeAll(() => {
    reacher = execFileSync(process.execPath, [REACHER_BUILD], { encoding: 'utf8' }).trim();
  });

  /** Tenant `tenant`'s connection of `module`, its credential `fields`: `listEntryPoints` fetches `moveTo`. */
  const tenantOf = (module: AdapterModuleDefinition, tenant: string, fields: Record<string, string>, overrides: Partial<Parameters<typeof moduleContext>[0]> = {}) =>
    module.create(
      moduleContext({
        tenant,
        credential: { name: 'reacher', fields: async () => ({ moveField: 'moveTo', ...fields }), update: async () => {} },
        log: SILENT,
        files: refusingFiles('none'),
        kv: memoryKv(),
        validateResults: false,
        ...overrides,
      }),
    );
  // Each fake is plain http on loopback, which only an embedding program that sets lendAnyAddress lends.
  const loaded = (lendAnyAddress = true) => loadComponentModule(reacher, { reaches: ['reaches.example'], addressField: 'baseUrl', lendAnyAddress });
  const LENDS_HTTPS_ONLY = "this host lends a credential's address over https on port 443 only (the embedding program allows others with lendAnyAddress)";
  const inFlight = async (reached: () => number) => {
    for (let waited = 0; reached() === 0; waited += 10) {
      if (waited > 20_000) throw new Error('the first call never sent its request');
      await new Promise((next) => setTimeout(next, 10));
    }
  };

  it("is lent to its own tenant's call only, while another tenant's call is in flight", async () => {
    // A's request is held until a second request comes in, or it is released.
    const a = await holding(2);
    const b = await holding(1);
    try {
      const module = await loaded();
      const first = tenantOf(module, 'acme', { baseUrl: a.url, moveTo: `${a.url}/own` }).listEntryPoints();
      await inFlight(a.requests);
      await tenantOf(module, 'globex', { baseUrl: b.url, moveTo: `${a.url}/stolen` }).listEntryPoints();
      expect(a.requests()).toBe(1);
      a.release();
      await first;
      // And B's own address is B's call's.
      await tenantOf(module, 'globex', { baseUrl: b.url, moveTo: `${b.url}/own` }).listEntryPoints();
      expect(b.requests()).toBe(1);
    } finally {
      a.close();
      b.close();
    }
  });

  it('is not lent once its call has answered: a later call of another credential cannot reach it', async () => {
    const a = await holding(1);
    try {
      const module = await loaded();
      await tenantOf(module, 'acme', { baseUrl: a.url, moveTo: `${a.url}/own` }).listEntryPoints();
      expect(a.requests()).toBe(1);
      await tenantOf(module, 'globex', { moveTo: `${a.url}/stolen` }).listEntryPoints();
      expect(a.requests()).toBe(1);
    } finally {
      a.close();
    }
  });

  it('changed between two calls of one tenant, lends the new origin only', async () => {
    const old = await holding(1);
    const now = await holding(1);
    try {
      const module = await loaded();
      const fields: Record<string, string> = { baseUrl: old.url, moveTo: `${old.url}/first` };
      const adapter = tenantOf(module, 'acme', {}, { credential: { name: 'reacher', fields: async () => ({ moveField: 'moveTo', ...fields }), update: async () => {} } });
      await adapter.listEntryPoints();
      Object.assign(fields, { baseUrl: now.url, moveTo: `${old.url}/again` });
      await adapter.listEntryPoints();
      fields.moveTo = `${now.url}/new`;
      await adapter.listEntryPoints();
      expect([old.requests(), now.requests()]).toEqual([1, 1]);
    } finally {
      old.close();
      now.close();
    }
  });

  it('over plain http or another port is refused by name unless the embedding program sets lendAnyAddress', async () => {
    const server = await holding(1);
    try {
      const warned: string[] = [];
      const log: ModuleLog = { ...SILENT, warn: (message) => warned.push(message) };
      await tenantOf(await loaded(false), 'acme', { baseUrl: server.url, moveTo: `${server.url}/x` }, { log }).listEntryPoints();
      expect(server.requests()).toBe(0);
      expect(warned).toEqual([`listen-fire refused this module's request to ${server.url}: module "reacher": the address in "baseUrl" is ${server.url}; ${LENDS_HTTPS_ONLY}`]);
      await tenantOf(await loaded(true), 'acme', { baseUrl: server.url, moveTo: `${server.url}/x` }).listEntryPoints();
      expect(server.requests()).toBe(1);
    } finally {
      server.close();
    }
  });

  it('with the option left out lends https on port 443 only, at a request', async () => {
    const server = await holding(1);
    try {
      const warned: string[] = [];
      const log: ModuleLog = { ...SILENT, warn: (message) => warned.push(message) };
      const module = await loadComponentModule(reacher, { reaches: ['reaches.example'], addressField: 'baseUrl' });
      await tenantOf(module, 'acme', { baseUrl: server.url, moveTo: `${server.url}/x` }, { log }).listEntryPoints();
      expect(server.requests()).toBe(0);
      expect(warned).toEqual([`listen-fire refused this module's request to ${server.url}: module "reacher": the address in "baseUrl" is ${server.url}; ${LENDS_HTTPS_ONLY}`]);
    } finally {
      server.close();
    }
  });

  it('is refused by name at connect unless lent, and never repeated with its user name or password', async () => {
    const strict = await loaded(false);
    const host = createEmbeddedHost({ modules: [strict] });
    await expect(host.connect('acme', { name: 'work', module: strict, credential: { baseUrl: 'http://127.0.0.1:9001/mcp?key=k', moveTo: 'x' } })).rejects.toThrow(
      `module "reacher": the address in "baseUrl" is http://127.0.0.1:9001; ${LENDS_HTTPS_ONLY}`,
    );
    await expect(host.connect('acme', { name: 'work', module: strict, credential: { BASEURL: 'https://mcp.acme.com:8443', moveTo: 'x' } })).rejects.toThrow(
      `module "reacher": the address in "baseUrl" is https://mcp.acme.com:8443; ${LENDS_HTTPS_ONLY}`,
    );
    await host.connect('acme', { name: 'work', module: strict, credential: { baseUrl: 'https://mcp.acme.com/v1', moveTo: 'x' } });
    const any = await loaded(true);
    const lending = createEmbeddedHost({ modules: [any] });
    await lending.connect('acme', { name: 'work', module: any, credential: { baseUrl: 'http://127.0.0.1:9001', moveTo: 'x' } });
    const refused = await lending.connect('acme', { name: 'work', module: any, credential: { baseUrl: 'https://ann:hunter2@mcp.acme.com/', moveTo: 'x' } }).then(
      () => '',
      (error: unknown) => (error instanceof Error ? error.message : String(error)),
    );
    expect(refused).toBe(`module "reacher": the address in "baseUrl" may not hold a user name or password: put them in the credential's own fields`);
  });

  it("says in the call's log which origin a refused file was asked for and that the credential does not lend it, with no path, query or user name", async () => {
    const warned: string[] = [];
    const log: ModuleLog = { ...SILENT, warn: (message) => warned.push(message) };
    const adapter = tenantOf(await loaded(false), 'acme', { baseUrl: 'http://127.0.0.1:9001' }, { log });
    const file = { ref: { __brand: 'FileRef' as const, name: 'r.pdf', url: 'http://127.0.0.1:9001/r.pdf?token=t0k', source: { adapterType: 'reacher', credentialId: 'acme_reacher', handle: 'h1' } } };
    await expect(adapter.resolveFileRef?.(file)).rejects.toThrow('may not reach (http://127.0.0.1:9001)');
    expect(warned).toEqual([`listen-fire refused this module's request to http://127.0.0.1:9001: module "reacher": the address in "baseUrl" is http://127.0.0.1:9001; ${LENDS_HTTPS_ONLY}`]);
  });

  it('never sends or repeats a stored address that holds a user name and password, in a refusal or a log line', async () => {
    const warned: string[] = [];
    const log: ModuleLog = { debug: (m) => warned.push(m), info: (m) => warned.push(m), warn: (m) => warned.push(m), error: (m) => warned.push(m) };
    const module = await loaded();
    const stored = { baseUrl: 'https://ann:hunter2@reaches.example/', moveTo: 'https://ann:hunter2@reaches.example/x' };
    const adapter = tenantOf(module, 'acme', stored, { log });
    await adapter.listEntryPoints();
    const file = { ref: { __brand: 'FileRef' as const, name: 'r.pdf', url: 'https://ann:hunter2@reaches.example/r.pdf', source: { adapterType: 'reacher', credentialId: 'acme_reacher', handle: 'h1' } } };
    const refused = await (adapter.resolveFileRef?.(file) ?? Promise.resolve()).then(
      () => '',
      (error: unknown) => (error instanceof Error ? error.message : String(error)),
    );
    expect(refused).toBe('module "reacher" handed its host a URL this module may not reach (https://reaches.example): a URL with a user name or password is not sent');
    // One line for the module's own request, one for its file.
    const line = "listen-fire refused this module's request to https://reaches.example: a URL with a user name or password is not sent";
    expect(warned).toEqual([line, line]);
    for (const line of [refused, ...warned]) expect(line).not.toMatch(/hunter2|ann:/);
  });

  it('is refused at connect when two fields differ only in letter case, since the order a vault stores them in would pick the address', async () => {
    const module = await loaded(true);
    const host = createEmbeddedHost({ modules: [module] });
    await expect(host.connect('acme', { name: 'work', module, credential: { baseUrl: 'https://a.example', BASEURL: 'https://b.example', moveTo: 'x' } })).rejects.toThrow(
      'module "reacher": the credential has more than one field named "baseUrl" (names differing only in letter case)',
    );
  });

  it("holds a file the module hands its host to the origin of its own credential's address", async () => {
    const own = await holding(1);
    const other = await holding(1);
    try {
      const module = await loaded();
      const file = (url: string) => ({ ref: { __brand: 'FileRef' as const, name: 'r.pdf', url, source: { adapterType: 'reacher', credentialId: 'acme_reacher', handle: 'h1' } } });
      const adapter = tenantOf(module, 'acme', { baseUrl: own.url, moveTo: `${own.url}/x` });
      const resolved = await adapter.resolveFileRef?.(file(`${own.url}/r.pdf`));
      for await (const chunk of resolved?.stream ?? []) expect(Buffer.from(chunk).toString()).toBe('hi /r.pdf');
      await tenantOf(module, 'globex', { baseUrl: other.url, moveTo: `${other.url}/x` }).listEntryPoints();
      await expect(adapter.resolveFileRef?.(file(`${other.url}/r.pdf`))).rejects.toThrow(/may not reach \(http:\/\/127\.0\.0\.1:\d+\)/);
      expect([own.requests(), other.requests()]).toEqual([1, 1]);
    } finally {
      own.close();
      other.close();
    }
  });
});

describe('a component from bytes', () => {
  it('loads Airtable from bytes after its file is gone', async () => {
    const copy = join(mkdtempSync(join(tmpdir(), 'lf-bytes-')), 'module.wasm');
    copyFileSync(AIRTABLE, copy);
    const bytes = readFileSync(copy);
    rmSync(copy);
    const module = await loadComponentBytes(bytes, { name: 'airtable', shown: 'lf-modules/@lf/airtable/module.wasm', reaches: ['api.airtable.com'] });
    expect(module.name).toBe('airtable');
    expect(module.manifest.adapterType).toBe('airtable');
  });

  it('the same bytes load once', async () => {
    const options = { name: 'airtable', shown: 'x', reaches: ['api.airtable.com'] };
    expect(await loadComponentBytes(readFileSync(AIRTABLE), options)).toBe(await loadComponentBytes(readFileSync(AIRTABLE), options));
  });

  it('bytes the caller overwrites once the call returns still load as the bytes that were hashed', async () => {
    const bytes = new Uint8Array(readFileSync(AIRTABLE));
    const loading = loadComponentBytes(bytes, { name: 'airtable-overwritten', shown: 'x', reaches: ['api.airtable.com'] });
    bytes.fill(0);
    expect((await loading).manifest.adapterType).toBe('airtable');
  });

  it('bytes that are not a component are refused naming what they are shown as', async () => {
    await expect(loadComponentBytes(new Uint8Array([0, 1, 2]), { name: 'x', shown: 'lf-modules/@acme/x/module.wasm' })).rejects.toThrow(
      'the WebAssembly module lf-modules/@acme/x/module.wasm could not be read as a component: ',
    );
  });

  it('a file that is not a component is refused as it was before', async () => {
    const file = join(mkdtempSync(join(tmpdir(), 'lf-bytes-')), 'broken.wasm');
    writeFileSync(file, new Uint8Array([0, 1, 2]));
    const refused = await loadComponentModule(file).then(
      () => 'loaded',
      (error: unknown) => (error instanceof Error ? error.message : String(error)),
    );
    expect(refused).not.toBe('loaded');
    expect(refused).not.toMatch(/could not be read as a component/);
  });
});
