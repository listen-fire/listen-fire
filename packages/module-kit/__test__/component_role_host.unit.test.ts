// A role component (models, judge, files, ocr) loaded in this process as the client of its slot: each
// conformance test serves the loaded component on a loopback port, so module-runtime's slot client and
// its conformance cases reach it over the wire a served slot module is reached over.

import { createHook } from 'node:async_hooks';
import { readFileSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import path from 'node:path';

import { JUDGE_METHODS, MODELS_METHODS, OCR_METHODS } from 'engine-contracts/slots';
import { commonSlotCases, modelsSlotCases, ocrSlotCases, type SlotConformanceCase } from 'module-runtime/module_wire/conformance';
import { SlotClient, SlotRefused } from 'module-runtime/module_wire/wire';

import { loadComponentBytes } from '../component_host';
import { loadRoleBytes, ROLE_CALL_DEADLINE_MS, type RoleComponent } from '../component_role_host';
import { streamOf } from '../../../role-modules/models-anthropic/__test__/fake_messages_api';

jest.setTimeout(180_000);

const REPO = path.resolve(__dirname, '../../..');
const bytesOf = (...parts: string[]) => new Uint8Array(readFileSync(path.join(REPO, ...parts)));
const fixture = (...parts: string[]) => bytesOf('packages/module-kit/__test__/fixtures', ...parts);
const anthropic = () => bytesOf('role-modules/models-anthropic/dist/models-anthropic.wasm');

const opened: Server[] = [];
afterEach(async () => {
  for (const server of opened.splice(0)) {
    server.closeAllConnections();
    await new Promise((done) => server.close(done));
  }
});

/** A loopback server answering each request with `answer`; its base URL. */
async function listening(answer: (request: IncomingMessage, body: string, response: ServerResponse) => void): Promise<string> {
  const server = createServer((request, response) => {
    const chunks: Buffer[] = [];
    request.on('data', (chunk: Buffer) => chunks.push(chunk));
    request.on('end', () => answer(request, Buffer.concat(chunks).toString('utf8'), response));
  });
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  opened.push(server);
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the server is not listening on a port');
  return `http://127.0.0.1:${address.port}`;
}

/** The component answering on loopback: each POST body is one envelope, answered as the component answers it. */
async function served(role: RoleComponent, settings: Record<string, string> = {}): Promise<SlotClient> {
  const base = await listening((_request, body, response) => {
    role.handle(body).then(
      (answer) => response.writeHead(200, { 'content-type': 'application/json' }).end(answer),
      () => response.writeHead(500).end(),
    );
  });
  return new SlotClient({ baseUrl: `${base}/` }, settings);
}

async function passes(cases: SlotConformanceCase[], client: SlotClient): Promise<void> {
  for (const one of cases) {
    try {
      await one.run(client);
    } catch (error) {
      throw new Error(`${one.name}: ${error instanceof Error ? error.message : String(error)}`);
    }
  }
}

/** A Messages API that streams one JSON text answer, spending 50 output tokens or the request's `max_tokens`, whichever is fewer. */
function fakeMessagesApi(): Promise<string> {
  return listening((_request, body, response) => {
    const ceiling: unknown = Reflect.get(Object(JSON.parse(body)), 'max_tokens');
    response.writeHead(200, { 'content-type': 'text/event-stream' });
    response.end(streamOf([['text', '{"greeting":"hello"}']], 'end_turn', { input: 10, output: Math.min(50, typeof ceiling === 'number' ? ceiling : 50) }));
  });
}

/** The timers made from now until `stopCounting`, of those that hold the process open (ref'd) and have not ended. */
function timersStartedDuring(): { stopCounting: () => void; holding: () => number; end: () => void } {
  const live = new Map<number, () => boolean>();
  let counting = true;
  const hook = createHook({
    init(id, type, _trigger, resource) {
      const hasRef: unknown = Reflect.get(resource, 'hasRef');
      if (counting && type === 'Timeout' && typeof hasRef === 'function') live.set(id, () => Reflect.apply(hasRef, resource, []) === true);
    },
    destroy(id) {
      live.delete(id);
    },
  }).enable();
  return {
    stopCounting: () => {
      counting = false;
    },
    holding: () => [...live.values()].filter((holds) => holds()).length,
    end: () => {
      hook.disable();
    },
  };
}

describe('a role component, loaded by loadRoleBytes', () => {
  it('models=@lf/anthropic passes the models slot cases', async () => {
    const role = await loadRoleBytes(anthropic(), {
      role: 'models',
      name: 'models-anthropic',
      shown: 'models-anthropic.wasm',
      reaches: ['api.anthropic.com'],
      baseUrlOverride: await fakeMessagesApi(),
      settings: { api_key: 'kit-test-key-not-real' },
    });
    expect(role.role).toBe('models');
    expect(role.manifest.slot).toBe('models');
    // Only the timers the cases start are counted, so a timer begun before them that ends during them cannot hide one of theirs that is left holding the process open.
    const started = timersStartedDuring();
    await passes([...commonSlotCases('models', MODELS_METHODS), ...modelsSlotCases], await served(role, { api_key: 'kit-test-key-not-real' }));
    started.stopCounting();
    // The module's request beat its own 600 second limit, and the host cannot cancel the limit's wait: once no call runs, that wait must not hold the process open.
    // A short wait of the module's own may still be running; the limit's is the one that outlasts this bound.
    const deadline = Date.now() + 5_000;
    while (started.holding() > 0 && Date.now() < deadline) await new Promise((done) => setTimeout(done, 50));
    started.end();
    expect(started.holding()).toBe(0);
  });

  it('the ocr fixture passes the ocr slot cases', async () => {
    const role = await loadRoleBytes(fixture('role-echoes/ocr-reading.wasm'), { role: 'ocr', name: 'ocr-reading', shown: 'ocr-reading.wasm', settings: {} });
    await passes([...commonSlotCases('ocr', OCR_METHODS), ...ocrSlotCases], await served(role));
  });

  it('the judge echo answers judge.arbitrate', async () => {
    const role = await loadRoleBytes(fixture('models-echo/judge-echo.wasm'), { role: 'judge', name: 'judge-echo', shown: 'judge-echo.wasm', settings: {} });
    await passes(commonSlotCases('judge', JUDGE_METHODS), await served(role));
    expect(await role.call('judge.arbitrate', { asserted: {}, candidates: [], recordType: 'Company', constraints: [], languageVersion: '0.18.1' })).toEqual({ index: null, cost: [] });
  });

  it('the files fixture keeps and opens a file by key', async () => {
    const role = await loadRoleBytes(fixture('role-echoes/files-keeping.wasm'), { role: 'files', name: 'files-keeping', shown: 'files-keeping.wasm', settings: {} });
    expect(await role.call('files.put', { key: 'acme/1', contentType: 'text/plain', bytes: 'aGk=' })).toEqual({ key: 'acme/1' });
    expect(await role.call('files.open', { key: 'acme/1' })).toMatchObject({ bytes: 'aGk=' });
  });

  it("throws the role module's refusal as SlotRefused, as the slot client does", async () => {
    const role = await loadRoleBytes(fixture('role-echoes/files-keeping.wasm'), { role: 'files', name: 'files-keeping', shown: 'files-keeping.wasm', settings: {} });
    await expect(role.call('files.noSuchMethod', {})).rejects.toBeInstanceOf(SlotRefused);
  });

  it('refuses a component that fills another role', async () => {
    await expect(loadRoleBytes(fixture('models-echo/judge-echo.wasm'), { role: 'models', name: 'judge-echo', shown: 'judge-echo.wasm', settings: {} })).rejects.toThrow(
      'the WebAssembly module judge-echo.wasm exports lf:module/judge@0.1.0, not lf:module/models@0.1.0: it does not fill the models role',
    );
  });

  describe('the judge is lent the models role, as listen-fire lends it', () => {
    const JUDGE = () => bytesOf('role-modules/judge-model/dist/judge-model.wasm');
    const declared = { package: 'judge=@lf/model', capabilities: ['models'] };
    // Two candidates the rules cannot tell apart: both match the name fuzzily.
    const QUESTION = {
      asserted: { name: 'Acme', domain: 'acme.com' },
      candidates: [
        { adapterType: 'crm', recordType: 'Company', externalId: 'c1', data: { name: 'ACME Inc', domain: 'acme.io' } },
        { adapterType: 'crm', recordType: 'Company', externalId: 'c2', data: { name: 'Acme Ltd', domain: 'acme.com' } },
      ],
      recordType: 'Company',
      constraints: { any: [{ all: [{ field: 'name', fuzzy: true }] }] },
      languageVersion: '0.18.0',
    };

    it("a judge that declares models asks the models it is given, and answers the candidate they pick", async () => {
      const asked: unknown[] = [];
      const role = await loadRoleBytes(JUDGE(), {
        role: 'judge',
        name: 'judge-model',
        shown: 'judge-model.wasm',
        settings: {},
        declared,
        models: async (request) => {
          asked.push(request);
          return { text: '', data: { match_index: 1, confidence: 0.9, reasoning: 'the same domain' }, usage: { inputTokens: 10, outputTokens: 5 } };
        },
      });
      expect(await role.call('judge.arbitrate', QUESTION)).toMatchObject({ index: 1, cost: [] });
      expect(asked).toHaveLength(1);
      expect(asked[0]).toMatchObject({ label: expect.any(String), schema: expect.any(Object) });
    });

    it('a judge that declares models and is given none is refused as it loads', async () => {
      await expect(loadRoleBytes(JUDGE(), { role: 'judge', name: 'judge-model', shown: 'judge-model.wasm', settings: {}, declared })).rejects.toThrow(
        'judge=@lf/model declares models, and this host was given no models (the models of loadRoleBytes)',
      );
    });

    it('a module that fills another role and declares models is refused in the words listen-fire uses', async () => {
      await expect(
        loadRoleBytes(fixture('models-echo/models-echo.wasm'), { role: 'models', name: 'models-echo', shown: 'models-echo.wasm', settings: {}, declared: { package: 'models=@acme/echo', capabilities: ['models'] } }),
      ).rejects.toThrow('models=@acme/echo declares the capability models, which listen-fire does not lend to a module that fills the models role: it would ask itself.');
      await expect(
        loadRoleBytes(fixture('role-echoes/files-keeping.wasm'), { role: 'files', name: 'files-keeping', shown: 'files-keeping.wasm', settings: {}, declared: { package: 'files=@acme/keeping', capabilities: ['models'] } }),
      ).rejects.toThrow('files=@acme/keeping declares the capability models, which listen-fire lends to an adapter, a plugin or a module that fills the judge role.');
    });
  });

  it('ends a call that outlasts callDeadlineMs, naming the method', async () => {
    const silent = await listening(() => undefined);
    const role = await loadRoleBytes(anthropic(), {
      role: 'models',
      name: 'models-anthropic',
      shown: 'models-anthropic.wasm',
      reaches: ['api.anthropic.com'],
      baseUrlOverride: silent,
      settings: { api_key: 'kit-test-key-not-real' },
      callDeadlineMs: 300,
    });
    await expect(role.call('models.call', { label: 'x', system: 'Answer briefly.', userMessage: 'Say hello.', model: 'sonnet' })).rejects.toThrow(
      'module "models-anthropic" did not answer "models.call" within 0.3s',
    );
  });

  describe("a call the host lets go takes its lent requests with it", () => {
    /** Resolves true when `settled` does within `ms`, false when the wait runs out first. */
    const within = (settled: Promise<unknown>, ms: number): Promise<boolean> =>
      Promise.race([settled.then(() => true), new Promise<boolean>((done) => setTimeout(() => done(false), ms))]);

    it("closes the vendor's connection soon after the host's deadline, not after the vendor's own slow answer", async () => {
      let closed!: () => void;
      const gone = new Promise<void>((done) => (closed = done));
      const vendor = await listening((_request, _body, response) => {
        response.on('close', () => closed());
      });
      const role = await loadRoleBytes(fixture('models-echo/models-echo.wasm'), { role: 'models', name: 'models-echo', shown: 'models-echo.wasm', settings: {}, baseUrlOverride: vendor, fetch, callDeadlineMs: 300 });
      await expect(role.call('models.call', { fetch: [`${vendor}/silent`] })).rejects.toThrow('did not answer "models.call" within 0.3s');
      expect(await within(gone, 3_000)).toBe(true);
    });

    it('aborts nothing the vendor can see when the call ends with its answer', async () => {
      const cutShort: string[] = [];
      const vendor = await listening((request, _body, response) => {
        response.on('close', () => {
          if (!response.writableFinished) cutShort.push(request.url ?? '');
        });
        response.end(request.url?.slice(1) ?? '');
      });
      const role = await loadRoleBytes(fixture('models-echo/models-echo.wasm'), { role: 'models', name: 'models-echo', shown: 'models-echo.wasm', settings: {}, baseUrlOverride: vendor, fetch });
      expect(await role.call('models.call', { fetch: [`${vendor}/one`, `${vendor}/two`] })).toEqual({ fetched: ['one', 'two'] });
      await new Promise((done) => setTimeout(done, 200));
      expect(cutShort).toEqual([]);
    });

    it("keeps a second call's request when the first call is let go", async () => {
      let release!: () => void;
      const held = new Promise<void>((done) => (release = done));
      const cut: string[] = [];
      let firstCut!: () => void;
      const firstGone = new Promise<void>((done) => (firstCut = done));
      const vendor = await listening((request, _body, response) => {
        response.on('close', () => {
          if (response.writableFinished) return;
          cut.push(request.url ?? '');
          if (request.url === '/first') firstCut();
        });
        if (request.url === '/second') void held.then(() => response.end('second answer'));
      });
      const role = await loadRoleBytes(fixture('models-echo/models-echo.wasm'), { role: 'models', name: 'models-echo', shown: 'models-echo.wasm', settings: {}, baseUrlOverride: vendor, fetch, callDeadlineMs: 1_000 });
      const first = role.call('models.call', { fetch: [`${vendor}/first`] }).catch((error: unknown) => error);
      // Started after the first, so its own limit falls after the first's.
      await new Promise((done) => setTimeout(done, 400));
      const second = role.call('models.call', { fetch: [`${vendor}/second`] });
      expect(await first).toMatchObject({ message: 'module "models-echo" did not answer "models.call" within 1s' });
      release();
      expect(await second).toEqual({ fetched: ['second answer'] });
      expect(await within(firstGone, 3_000)).toBe(true);
      expect(cut).toEqual(['/first']);
    });
  });

  it("a call with no callDeadlineMs is held to its role's limit, not the general one", async () => {
    let reached!: () => void;
    const arrived = new Promise<void>((done) => (reached = done));
    const silent = await listening(() => reached());
    const role = await loadRoleBytes(fixture('models-echo/models-echo.wasm'), { role: 'models', name: 'models-echo', shown: 'models-echo.wasm', settings: {}, baseUrlOverride: silent, fetch });
    // The clock is the test's from here: the vendor's socket and the module run as they do, and the limit is reached by moving the clock.
    jest.useFakeTimers({ doNotFake: ['nextTick', 'setImmediate', 'clearImmediate', 'queueMicrotask', 'performance', 'hrtime'] });
    try {
      const waiting = role.call('models.call', { fetch: [`${silent}/silent`] }).catch((error: unknown) => error);
      await arrived;
      jest.advanceTimersByTime(ROLE_CALL_DEADLINE_MS.models - 1);
      const early = await Promise.race([waiting, new Promise<string>((done) => setImmediate(() => done('still waiting')))]);
      expect(early).toBe('still waiting');
      jest.advanceTimersByTime(1);
      expect(await waiting).toMatchObject({ message: 'module "models-echo" did not answer "models.call" within 600s' });
    } finally {
      jest.useRealTimers();
    }
  });

  it('a callDeadlineMs that is not a whole number of milliseconds is refused when the loader is made', async () => {
    for (const bad of [0, -5, 1.5, Number.NaN, 2_147_483_648]) {
      await expect(loadRoleBytes(fixture('models-echo/models-echo.wasm'), { role: 'models', name: 'models-echo', shown: 'models-echo.wasm', settings: {}, callDeadlineMs: bad })).rejects.toThrow(
        /callDeadlineMs must be a whole number of milliseconds from 1 to 2147483647/,
      );
    }
  });

  it('the instance answers another call after one call passed its limit', async () => {
    let release!: () => void;
    const held = new Promise<void>((done) => (release = done));
    const vendor = await listening((request, _body, response) => {
      if (request.url === '/hang') void held.then(() => response.end('late'));
      else response.end(request.url?.slice(1) ?? '');
    });
    const role = await loadRoleBytes(fixture('models-echo/models-echo.wasm'), { role: 'models', name: 'models-echo', shown: 'models-echo.wasm', settings: {}, baseUrlOverride: vendor, fetch, callDeadlineMs: 300 });
    await expect(role.call('models.call', { fetch: [`${vendor}/hang`] })).rejects.toThrow('module "models-echo" did not answer "models.call" within 0.3s');
    expect(await role.call('models.call', { fetch: [`${vendor}/after`] })).toEqual({ fetched: ['after'] });
    release();
  });

  it("a call's time limit is its role's, as listen-fire's role contracts set it", () => {
    expect(ROLE_CALL_DEADLINE_MS).toEqual({ models: 600_000, judge: 610_000, ocr: 600_000, files: 120_000 });
  });
});

describe('each call of one instance sends its requests as its own', () => {
  it('two overlapping calls each reach through their own fetch, also after the first has waited', async () => {
    let release!: () => void;
    const held = new Promise<void>((done) => (release = done));
    const vendor = await listening((request, _body, response) => {
      if (request.url === '/slow') void held.then(() => response.end('slow'));
      else response.end(request.url?.slice(1) ?? '');
    });
    const reached: Array<{ by: string; url: string }> = [];
    const through = (by: string): typeof fetch => async (input, init) => {
      reached.push({ by, url: String(input).slice(vendor.length) });
      return fetch(input, init);
    };
    // The same bytes, name and hosts: the loader makes one instance, which both serve.
    const loading = { role: 'models' as const, name: 'models-echo', shown: 'models-echo.wasm', settings: {} };
    const first = await loadRoleBytes(fixture('models-echo/models-echo.wasm'), { ...loading, fetch: through('first'), baseUrlOverride: vendor });
    const second = await loadRoleBytes(fixture('models-echo/models-echo.wasm'), { ...loading, fetch: through('second'), baseUrlOverride: vendor });
    const waiting = first.call('models.call', { fetch: [`${vendor}/slow`, `${vendor}/first-after`] });
    const givenUpAt = Date.now() + 10_000;
    while (!reached.some(({ url }) => url === '/slow')) {
      if (Date.now() > givenUpAt) throw new Error(`the first call never reached the vendor; reached: ${JSON.stringify(reached)}`);
      await new Promise((done) => setTimeout(done, 10));
    }
    expect(await second.call('models.call', { fetch: [`${vendor}/second-a`, `${vendor}/second-b`] })).toEqual({ fetched: ['second-a', 'second-b'] });
    release();
    expect(await waiting).toEqual({ fetched: ['slow', 'first-after'] });
    expect(reached).toEqual([
      { by: 'first', url: '/slow' },
      { by: 'second', url: '/second-a' },
      { by: 'second', url: '/second-b' },
      { by: 'first', url: '/first-after' },
    ]);
  });

  it('a request through the global fetch is refused as a typed refusal telling the caller to rebuild the module', async () => {
    const vendor = await listening((_request, _body, response) => response.end('reached'));
    const role = await loadRoleBytes(fixture('models-echo/models-echo.wasm'), { role: 'models', name: 'models-echo', shown: 'models-echo.wasm', settings: {}, baseUrlOverride: vendor });
    const refused: unknown = await role.call('probe.misbehave', { how: 'globalFetch', url: `${vendor}/x` }).catch((error: unknown) => error);
    expect(refused).toBeInstanceOf(SlotRefused);
    expect(refused).toMatchObject({
      code: 'built_against_older_kit',
      message: expect.stringContaining('module "models-echo" was built against an older module-kit than this host runs (it sent a request through the global fetch): rebuild it against this module-kit'),
    });
  });

  it('a read of the base URL by import is refused as the same typed refusal, and the instance answers the next call', async () => {
    const vendor = await listening((_request, _body, response) => response.end('reached'));
    const errors: string[] = [];
    const log = { debug: () => {}, info: () => {}, warn: () => {}, error: (message: string) => void errors.push(message) };
    const role = await loadRoleBytes(fixture('models-echo/models-echo.wasm'), { role: 'models', name: 'models-echo', shown: 'models-echo.wasm', settings: {}, baseUrlOverride: vendor, log });
    const refused: unknown = await role.call('probe.misbehave', { how: 'importedBase' }).catch((error: unknown) => error);
    expect(refused).toBeInstanceOf(SlotRefused);
    expect(refused).toMatchObject({
      code: 'built_against_older_kit',
      message: expect.stringContaining('module "models-echo" was built against an older module-kit than this host runs (it read the base URL by import): rebuild it against this module-kit'),
    });
    // The import traps the instance: the log still holds the trace, and the next call starts afresh.
    expect(errors.join('\n')).toContain("a WebAssembly module may not read the host's base URL by import");
    expect(await role.call('models.call', { fetch: [`${vendor}/after`] })).toEqual({ fetched: ['reached'] });
  });
});

describe('breakage: none', () => {
  it('loadComponentBytes still refuses a role component by its existing text', async () => {
    await expect(loadComponentBytes(fixture('models-echo/judge-echo.wasm'), { name: 'judge-echo', shown: 'judge-echo.wasm' })).rejects.toThrow(
      "the WebAssembly module judge-echo.wasm has no adapter",
    );
  });
});
