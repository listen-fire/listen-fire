// A component that moves files, run by the Node loader: each call is lent `call-files` over the
// store the embedder passes, with the limits and the texts of crates/module-component/src/files.rs.
// The filekeeper (__test__/fixtures/filekeeper) does one thing with the call's handle per write
// (its `Text` names the op) and says what the host answered in its log, so each test reads what a
// call was lent.

import { execFile } from 'node:child_process';
import path from 'node:path';
import { promisify } from 'node:util';

import { makeStablePosition } from 'engine-contracts';
import type { FileRef, WriteInput } from 'engine-contracts';

import { bytesInFlight } from '../component_files_host';
import { answerAfterCut, loadComponentModule } from '../component_host';
import type { ComponentLoading } from '../component_host';
import type { ModuleLog } from '../define';
import { DEFAULT_FILE_LIMITS } from '../file_limits';
import type { FileLimits } from '../file_limits';
import { memoryFileStore } from '../file_store';
import type { ModuleFileStore } from '../file_store';
import { noCredential, refusingFiles, refusingKv } from '../in_process';
import { adapterInProcess } from '../in_process_adapter';
import { inCallOrigin } from '../state_lending';

jest.setTimeout(180_000);

const TENANT = 't';
const REPO = path.resolve(__dirname, '../../..');
const PACKAGE = '@acme/filer';

function keptLog(): ModuleLog & { lines: string[]; until(line: (each: string) => boolean): Promise<string> } {
  const lines: string[] = [];
  const waiting: Array<{ line: (each: string) => boolean; found: (line: string) => void }> = [];
  const keep = (message: string) => {
    lines.push(message);
    for (const waiter of [...waiting]) {
      if (!waiter.line(message)) continue;
      waiting.splice(waiting.indexOf(waiter), 1);
      waiter.found(message);
    }
  };
  /** The first line `line` accepts, logged already or later: what a test waits on for a module still running after its call's time limit. */
  const until = (line: (each: string) => boolean) => {
    const logged = lines.find(line);
    return logged !== undefined ? Promise.resolve(logged) : new Promise<string>((found) => void waiting.push({ line, found }));
  };
  return { lines, until, debug: keep, info: keep, warn: keep, error: keep };
}

function deferred<T = void>(): { promise: Promise<T>; resolve: (value: T) => void } {
  let resolve: (value: T) => void = () => undefined;
  const promise = new Promise<T>((settle) => {
    resolve = settle;
  });
  return { promise, resolve };
}

async function built(script: string): Promise<string> {
  const { stdout } = await promisify(execFile)(process.execPath, [path.join(REPO, script)]);
  return stdout.trim();
}

let filekeeperWasm: string;
let keeperWasm: string;

beforeAll(async () => {
  filekeeperWasm = await built('packages/module-kit/__test__/fixtures/filekeeper/build.mjs');
  keeperWasm = await built('packages/module-kit/__test__/fixtures/keeper/build.mjs');
});

interface Setup {
  /** Default: a memory store. `null`: none passed. */
  store?: ModuleFileStore | null;
  limits?: Partial<FileLimits>;
  tenant?: string;
  loading?: ComponentLoading;
}

const noteWith = (fields: Record<string, unknown>): WriteInput => ({ recordType: 'Note', fields, mutationContext: { source: { type: 'api' }, occurredAt: '2026-10-11T00:00:00.000Z' } });

async function filer(setup: Setup = {}) {
  const log = keptLog();
  const definition = await loadComponentModule(filekeeperWasm, { declared: { package: PACKAGE, capabilities: ['files'] }, log, callDeadlineMs: 20_000, ...setup.loading });
  const store = setup.store === null ? undefined : (setup.store ?? memoryFileStore());
  const { adapter } = adapterInProcess(definition, {
    tenant: setup.tenant ?? TENANT,
    credential: noCredential('no credential here'),
    log,
    files: refusingFiles('no files here'),
    kv: refusingKv('no kv here'),
    validateResults: true,
    ...(store !== undefined ? { fileStore: store } : {}),
    ...(setup.limits !== undefined ? { fileLimits: setup.limits } : {}),
  });
  /** One write, inside a run, as a program's step makes it. */
  const write = (fields: Record<string, unknown>) => inCallOrigin({ kind: 'run', runId: 'r1' }, () => adapter.createRecord(noteWith(fields)));
  /** What the module logged after `filekeeper <what>=`, the last time. */
  const said = (what: string): string | undefined => {
    const line = log.lines.filter((each) => each.startsWith(`filekeeper ${what}=`)).pop();
    return line?.slice(`filekeeper ${what}=`.length);
  };
  /** What the module logged after `filekeeper <what>=`, once it has: a module still runs after its call's time limit. */
  const saidLater = async (what: string): Promise<string> => (await log.until((line) => line.startsWith(`filekeeper ${what}=`))).slice(`filekeeper ${what}=`.length);
  return { adapter, log, store, write, said, saidLater, definition };
}

async function stored(store: ModuleFileStore, text: string, tenant = TENANT): Promise<FileRef> {
  return store.store({
    tenant,
    name: 'given.txt',
    contentType: 'text/plain',
    body: (async function* () {
      yield new TextEncoder().encode(text);
    })(),
  });
}

async function bytesOf(store: ModuleFileStore, file: FileRef, tenant = TENANT): Promise<string> {
  const parts: Uint8Array[] = [];
  for await (const chunk of await store.read({ tenant, file })) parts.push(chunk);
  return Buffer.concat(parts).toString('utf8');
}

describe('a component that moves files', () => {
  it('a files component loads and stores three bytes in a run', async () => {
    const { write, said, store } = await filer();
    await write({ Text: 'put:abc' });
    const answer = said('put');
    expect(answer?.startsWith('ok:')).toBe(true);
    const file: FileRef = JSON.parse((answer ?? '').slice('ok:'.length));
    expect(file.size).toBe(3);
    expect(store && (await bytesOf(store, file))).toBe('abc');
  });

  it('a file larger than one chunk is stored whole and read whole', async () => {
    const text = 'x'.repeat(150_000);
    const { write, said, store } = await filer();
    await write({ Text: `put:${text}` });
    const file: FileRef = JSON.parse((said('put') ?? '').slice('ok:'.length));
    expect(file.size).toBe(150_000);
    expect(store && (await bytesOf(store, file))).toBe(text);
    await write({ Text: 'read', Extra: file });
    expect(said('read')).toBe(`ok:${text}`);
  });

  it('reads a file in its arguments, and refuses one that is not', async () => {
    const { write, said, store } = await filer();
    const file = await stored(store as ModuleFileStore, 'abc');
    await write({ Text: 'read', Extra: file });
    expect(said('read')).toBe('ok:abc');
    const guessed = JSON.stringify(file);
    await write({ Text: `guess:${guessed}` });
    expect(said('guess')).toBe(`err:the file ${guessed} is not in this call's arguments and was not stored by this call`);
  });

  it('a file the call stored is readable by the call, not by the next one', async () => {
    const { write, said } = await filer();
    await write({ Text: 'put:abc' });
    const file = JSON.stringify(JSON.parse((said('put') ?? '').slice('ok:'.length)));
    await write({ Text: `guess:${file}` });
    expect(said('guess')).toMatch(/^err:the file .* is not in this call's arguments/);
  });

  it("refuses another tenant's file", async () => {
    const { write, said, store } = await filer();
    const theirs = await stored(store as ModuleFileStore, 'secret', 'other');
    await write({ Text: 'read', Extra: theirs });
    expect(said('read')).toMatch(/^err:the file store failed: no stored document memory:other\//);
  });

  it('a call whose method is lent no files is refused by the method', async () => {
    const { adapter, said, log } = await filer();
    await adapter.listEntryPoints();
    expect(log.lines.find((line) => line.startsWith('filekeeper listEntryPoints put='))).toBe('filekeeper listEntryPoints put=err:files are not lent to a "listEntryPoints" call');
    expect(said('put')).toBeUndefined();
  });

  it('a call made outside a run is lent none', async () => {
    const { adapter, said } = await filer();
    await inCallOrigin({ kind: 'command' }, () => adapter.createRecord(noteWith({ Text: 'put:abc' })));
    expect(said('put')).toBe('err:files are not lent to a "createRecord" call');
  });
});

describe('the limits, each a default and an override', () => {
  it('the defaults are the numbers the tool holds', () => {
    expect(DEFAULT_FILE_LIMITS).toEqual({
      fileBytes: 104_857_600,
      filesPerCall: 200,
      bytesPerCall: 1_073_741_824,
      streamsPerCall: 8,
      inFlightBytes: 268_435_456,
      nameBytes: 1_024,
      contentTypeBytes: 255,
    });
  });

  it('a file over fileBytes is refused before it is sent', async () => {
    const { write, said } = await filer({ limits: { fileBytes: 10 } });
    await write({ Text: 'put:12345678901' });
    expect(said('put')).toBe('err:the file "made.txt" is over the limit of 10 bytes');
  });

  it('a call that stores more than filesPerCall is refused', async () => {
    const { write, said } = await filer({ limits: { filesPerCall: 2 } });
    await write({ Text: 'many:3' });
    expect(said('many')).toBe('ok,ok,err:this call stored 2 files, the most one call may');
  });

  it('a call that moves more than bytesPerCall is refused', async () => {
    const { write, said } = await filer({ limits: { bytesPerCall: 10 } });
    await write({ Text: 'put:12345678901' });
    expect(said('put')).toBe('err:this call moved 10 bytes of files, the most one call may');
  });

  it('a call with more than streamsPerCall files open is refused', async () => {
    const { write, said, store } = await filer({ limits: { streamsPerCall: 1 } });
    const file = await stored(store as ModuleFileStore, 'abc');
    await write({ Text: 'hold:2', Extra: file });
    expect(said('hold')).toBe('ok,err:this call has 1 files open at once, the most one call may');
  });

  it('a name over nameBytes is refused', async () => {
    const { write, said } = await filer({ limits: { nameBytes: 4 } });
    await write({ Text: 'put:abc' });
    expect(said('put')).toBe("err:a file's name is at most 4 bytes; this one is 8");
  });

  it('a file whose bytes are not the size its module declared is refused', async () => {
    const { write, said } = await filer();
    await write({ Text: 'short' });
    expect(said('short')).toBe('err:the file "a.txt" was declared to be 5 bytes, but 3 arrived');
  });

  it('a call that ends closes its streams and frees their budget', async () => {
    // One stream's reservation (131,072) is all one tenant may hold of this budget.
    const { write, said, store } = await filer({ limits: { inFlightBytes: 262_144 } });
    const file = await stored(store as ModuleFileStore, 'abc');
    await write({ Text: 'hold:1', Extra: file });
    expect(said('hold')).toBe('ok');
    await write({ Text: 'read', Extra: file });
    expect(said('read')).toBe('ok:abc');
  });

  it('a store without a remove function is refused when the adapter is made, not at each removal', async () => {
    const { remove: _remove, ...withoutRemove } = memoryFileStore();
    // @ts-expect-error a JavaScript store that left `remove` out
    await expect(filer({ store: withoutRemove })).rejects.toThrow('the file store given to @acme/filer has no remove function: a file a put left half written could not be taken back');
  });

  it('an unknown limit is refused by name, with the known ones listed, where the kit is entered', async () => {
    // @ts-expect-error a name no limit has, as an untyped caller would pass it
    await expect(filer({ limits: { fileByts: 1 } })).rejects.toThrow(`fileLimits has no limit named "fileByts"; the limits are ${Object.keys(DEFAULT_FILE_LIMITS).join(', ')}`);
  });

  it('a limit that is not a whole number above zero is refused by name', async () => {
    await expect(filer({ limits: { filesPerCall: 0 } })).rejects.toThrow('fileLimits.filesPerCall must be a whole number above zero; this is 0');
  });
});

describe('a store that fails', () => {
  it('a read the store cuts short fails the call, naming the file', async () => {
    const inner = memoryFileStore();
    const store: ModuleFileStore = {
      store: (input) => inner.store(input),
      remove: (input) => inner.remove(input),
      read: async () =>
        (async function* () {
          yield new TextEncoder().encode('ab');
          throw new Error('the disk went away');
        })(),
    };
    const { write, store: kept } = await filer({ store });
    const file = await stored(kept as ModuleFileStore, 'abc');
    await expect(write({ Text: 'read', Extra: file })).rejects.toThrow('the file "given.txt" was cut short while "filekeeper" read it: the disk went away');
  });

  it('a store that stops reading at the last chunk, without asking for the end, has stored the file', async () => {
    const inner = memoryFileStore();
    const store: ModuleFileStore = {
      store: async ({ body, name, contentType, size = 0 }) => {
        const chunks = body[Symbol.asyncIterator]();
        let read = 0;
        while (read < size) read += (await chunks.next()).value?.length ?? size;
        return { __brand: 'FileRef', name, contentType, size: read, source: { store: 'document', objectUri: 'elsewhere:1' } };
      },
      read: (input) => inner.read(input),
      remove: (input) => inner.remove(input),
    };
    const { write, said } = await filer({ store });
    await write({ Text: 'put:abc' });
    expect(said('put')).toMatch(/^ok:/);
  });

  it('a store that answers without reading the file is refused by name', async () => {
    const inner = memoryFileStore();
    const store: ModuleFileStore = {
      store: async ({ name, contentType }) => ({ __brand: 'FileRef', name, contentType, size: 0, source: { store: 'document', objectUri: 'elsewhere:2' } }),
      read: (input) => inner.read(input),
      remove: (input) => inner.remove(input),
    };
    const { write, said } = await filer({ store });
    await write({ Text: 'put:abc' });
    expect(said('put')).toBe('err:the file store stopped reading "made.txt" before its end');
  });

  it('a store that refuses a put tells the module its text', async () => {
    const inner = memoryFileStore();
    const store: ModuleFileStore = {
      store: async () => {
        throw new Error('this tenant is over its quota');
      },
      read: (input) => inner.read(input),
      remove: (input) => inner.remove(input),
    };
    const { write, said } = await filer({ store });
    await write({ Text: 'put:abc' });
    expect(said('put')).toBe('err:the file store failed: this tenant is over its quota');
  });
});

describe('what loading checks', () => {
  it('a component that declares files is refused without a file store', async () => {
    await expect(filer({ store: null })).rejects.toThrow(`${PACKAGE} declares files, and this host was given no file store (fileStore)`);
  });

  it('capabilities and imports must agree: a files component declared with none', async () => {
    await expect(loadComponentModule(filekeeperWasm, { declared: { package: PACKAGE, capabilities: [] }, log: keptLog() })).rejects.toThrow(
      `module "${PACKAGE}" declares capabilities [] in its package, but its component imports [files]: rebuild it with the module kit, or correct lf.capabilities`,
    );
  });

  it('capabilities and imports must agree: a state component declared files', async () => {
    await expect(loadComponentModule(keeperWasm, { declared: { package: PACKAGE, capabilities: ['files'] }, log: keptLog() })).rejects.toThrow(
      `module "${PACKAGE}" declares capabilities [files] in its package, but its component imports [state]: rebuild it with the module kit, or correct lf.capabilities`,
    );
  });

  it('a files component that declares state too keeps state, and one that does not keeps none', async () => {
    const both = await loadComponentModule(filekeeperWasm, { declared: { package: PACKAGE, capabilities: ['state', 'files'] }, log: keptLog() });
    const files = await loadComponentModule(filekeeperWasm, { declared: { package: PACKAGE, capabilities: ['files'] }, log: keptLog() });
    expect(both.statePackage).toBe(PACKAGE);
    expect(files.statePackage).toBeUndefined();
    expect(files.movesFiles).toBe(true);
  });
});

/** A memory store with `changes` laid over it. */
function storeWith(changes: Partial<ModuleFileStore>, inner: ModuleFileStore = memoryFileStore()): ModuleFileStore & { inner: ModuleFileStore } {
  return { inner, store: (input) => inner.store(input), read: (input) => inner.read(input), remove: (input) => inner.remove(input), ...changes };
}

/** A stream of `chunks`, given as the store hands them on, whatever they are. */
function chunksOf(...chunks: unknown[]): AsyncIterable<Uint8Array> {
  return {
    [Symbol.asyncIterator]() {
      let at = 0;
      return { next: async () => (at < chunks.length ? { done: false, value: chunks[at++] as Uint8Array } : { done: true, value: undefined }) };
    },
  };
}

const never = <T>() => new Promise<T>(() => undefined);

/** A call begun after `write`'s, which keeps their copy running past the first's time limit: a copy a call was let go on is stopped as its last call ends, so a late line only a neighbour's presence lets the module say. */
const neighbour = async (write: (fields: Record<string, unknown>) => Promise<unknown>): Promise<void> => {
  await new Promise((done) => setTimeout(done, 100));
  await write({ Text: 'wait:450' });
};
const SHORT_LIMIT = { callDeadlineMs: 500 };
const TIME_LIMIT = 'did not answer "createRecord" within 0.5s';
const NOTHING_HELD = { host: 0, tenants: { [TENANT]: 0 } };

describe('what a call takes of the budget, it gives back once', () => {
  it('a normal put and a normal read leave the budget as it was', async () => {
    const limits = { inFlightBytes: 1_048_576 };
    const { write, said, store } = await filer({ limits });
    await write({ Text: 'put:abc' });
    const file: FileRef = JSON.parse((said('put') ?? '').slice('ok:'.length));
    await write({ Text: 'read', Extra: file });
    expect(said('read')).toBe('ok:abc');
    expect(store).toBeDefined();
    expect(bytesInFlight(limits.inFlightBytes)).toEqual(NOTHING_HELD);
  });

  it('calls that end at their time limit while a put waits on the store leave the budget as it was', async () => {
    const limits = { inFlightBytes: 1_310_720 };
    for (let call = 0; call < 3; call += 1) {
      const { write, saidLater } = await filer({ limits, loading: SHORT_LIMIT, store: storeWith({ store: () => never() }) });
      const beside = neighbour(write);
      await expect(write({ Text: 'put:abc' })).rejects.toThrow(TIME_LIMIT);
      expect(await saidLater('put')).toBe('err:this call has ended');
      await beside;
      expect(bytesInFlight(limits.inFlightBytes)).toEqual(NOTHING_HELD);
    }
  });

  it('calls that end at their time limit while a read waits on the store leave the budget as it was', async () => {
    const limits = { inFlightBytes: 1_572_864 };
    for (let call = 0; call < 3; call += 1) {
      const store = storeWith({ read: async () => ({ [Symbol.asyncIterator]: () => ({ next: () => never<IteratorResult<Uint8Array>>() }) }) });
      const { write, saidLater } = await filer({ limits, loading: SHORT_LIMIT, store });
      const file = await stored(store, 'abc');
      const beside = neighbour(write);
      await expect(write({ Text: 'read', Extra: file })).rejects.toThrow(TIME_LIMIT);
      expect(await saidLater('read')).toBe('ok:');
      await beside;
      expect(bytesInFlight(limits.inFlightBytes)).toEqual(NOTHING_HELD);
    }
  });

  it('a store whose read never answers ends the call at its time limit, and the budget is as it was', async () => {
    const limits = { inFlightBytes: 1_835_008 };
    const store = storeWith({ read: () => never() });
    const { write, saidLater } = await filer({ limits, loading: SHORT_LIMIT, store });
    const file = await stored(store, 'abc');
    const beside = neighbour(write);
    await expect(write({ Text: 'read', Extra: file })).rejects.toThrow(TIME_LIMIT);
    expect(await saidLater('read')).toBe('err:this call has ended');
    await beside;
    expect(bytesInFlight(limits.inFlightBytes)).toEqual(NOTHING_HELD);
  });

  it('a tenant holds at most half the budget: a third stream waits when half is two streams, and not when it is three', async () => {
    const two = { inFlightBytes: 524_288 };
    const waits = await filer({ limits: two, loading: SHORT_LIMIT });
    const file = await stored(waits.store as ModuleFileStore, 'abc');
    const beside = neighbour(waits.write);
    await expect(waits.write({ Text: 'hold:3', Extra: file })).rejects.toThrow(TIME_LIMIT);
    expect(await waits.saidLater('hold')).toBe('ok,ok,err:this call has ended');
    await beside;
    expect(bytesInFlight(two.inFlightBytes)).toEqual(NOTHING_HELD);
    const three = { inFlightBytes: 786_432 };
    const fits = await filer({ limits: three });
    await fits.write({ Text: 'hold:3', Extra: await stored(fits.store as ModuleFileStore, 'abc') });
    expect(fits.said('hold')).toBe('ok,ok,ok');
    expect(bytesInFlight(three.inFlightBytes)).toEqual(NOTHING_HELD);
  });
});

describe('a store answer of the wrong kind', () => {
  const limits = { inFlightBytes: 2_097_152, streamsPerCall: 1 };

  it.each([
    [42, 'a number'],
    [null, 'null'],
    [{}, 'an object'],
  ])('a read answered %p is refused by name, and its place and budget are given back', async (answer, kind) => {
    let reads = 0;
    const store = storeWith({});
    store.read = async (input) => ((reads += 1) === 1 ? (answer as unknown as AsyncIterable<Uint8Array>) : store.inner.read(input));
    const { write, said } = await filer({ limits, store });
    await write({ Text: 'hold:2', Extra: await stored(store, 'abc') });
    expect(said('hold')).toBe(`err:the file store failed: read answered ${kind}, where an async iterable of bytes was expected,ok`);
    expect(bytesInFlight(limits.inFlightBytes)).toEqual(NOTHING_HELD);
  });

  it.each([
    ['abc', 'a string'],
    [7, 'a number'],
  ])('a read whose chunk is %p cuts the read, and the call fails by name', async (chunk, kind) => {
    const store = storeWith({ read: async () => chunksOf(chunk) });
    const { write } = await filer({ limits, store });
    await expect(write({ Text: 'read', Extra: await stored(store, 'abc') })).rejects.toThrow(
      `the file "given.txt" was cut short while "filekeeper" read it: the file store failed: read gave a chunk that is ${kind}, where bytes were expected`,
    );
    expect(bytesInFlight(limits.inFlightBytes)).toEqual(NOTHING_HELD);
  });

  it.each([
    [42, 'a number'],
    [null, 'null'],
    ['memory:t/1', 'a string'],
    [{ name: 'made.txt' }, 'an object that is not a file value'],
  ])('a put answered %p is refused by name, and its budget is given back', async (answer, kind) => {
    const store = storeWith({
      store: async ({ body }) => {
        for await (const chunk of body) void chunk;
        return answer as unknown as FileRef;
      },
    });
    const { write, said } = await filer({ limits, store });
    await write({ Text: 'put:abc' });
    expect(said('put')).toBe(`err:the file store failed: store answered ${kind}, where a file value was expected`);
    expect(bytesInFlight(limits.inFlightBytes)).toEqual(NOTHING_HELD);
  });

  it('a store that throws before it answers is told as the store failing', async () => {
    const store = storeWith({
      store: () => {
        throw new Error('the store is closed');
      },
    });
    const { write, said } = await filer({ limits, store });
    await write({ Text: 'put:abc' });
    expect(said('put')).toBe('err:the file store failed: the store is closed');
  });
});

describe('what the store answered for a put that did not end whole is removed, as the tool removes it', () => {
  function removing(changes: Partial<ModuleFileStore> = {}) {
    const removed: FileRef[] = [];
    const next = deferred<FileRef>();
    const store = storeWith(changes);
    store.remove = async (input) => {
      // Counted as it is asked, so a test that ends with its call sees every removal its closing asked for.
      removed.push(input.file);
      await store.inner.remove(input);
      next.resolve(input.file);
    };
    return { store, removed, next: next.promise };
  }

  /** A store that reads the body to its end whatever it is told, and answers the bytes that arrived as a stored file. */
  const swallowing = (inner: ModuleFileStore): Partial<ModuleFileStore> => ({
    store: async (input) => {
      const parts: Uint8Array[] = [];
      try {
        for await (const chunk of input.body) parts.push(chunk);
      } catch {
        // The kit refused the body; this store keeps what came all the same.
      }
      return inner.store({ ...input, body: chunksOf(...parts) });
    },
  });

  /** A store that answers a file value without reading the body. */
  const answeringUnread: Partial<ModuleFileStore> = {
    store: async ({ name, contentType }) => ({ __brand: 'FileRef', name, contentType, size: 0, source: { store: 'document', objectUri: 'elsewhere:unread' } }),
  };

  it('a put the store finishes after the call passed its time limit is removed', async () => {
    const gate = deferred();
    const inner = memoryFileStore();
    const { store, next } = removing({
      store: async (input) => {
        const file = await inner.store(input);
        await gate.promise;
        return file;
      },
    });
    const { write } = await filer({ store, loading: SHORT_LIMIT });
    await expect(write({ Text: 'put:abc' })).rejects.toThrow(TIME_LIMIT);
    gate.resolve();
    const file = await next;
    expect(file.name).toBe('made.txt');
  });

  it('a put a limit cut short is removed, though the store kept what arrived', async () => {
    const { store, next } = removing();
    Object.assign(store, swallowing(store.inner));
    const { write, said } = await filer({ store });
    await write({ Text: 'sized:2:abc' });
    expect(said('sized')).toBe('err:the file "a.txt" was declared to be 2 bytes, but more arrived');
    const file = await next;
    expect(file.name).toBe('a.txt');
    await expect(bytesOf(store.inner, file)).rejects.toThrow('no stored document');
  });

  it('a put the kit refuses after the store answered is removed', async () => {
    const { store, next } = removing(answeringUnread);
    const { write, said } = await filer({ store });
    await write({ Text: 'put:abc' });
    expect(said('put')).toBe('err:the file store stopped reading "made.txt" before its end');
    expect((await next).source).toEqual({ store: 'document', objectUri: 'elsewhere:unread' });
  });

  it('a call that puts a file whole and then fails keeps the file', async () => {
    const { store, removed } = removing();
    const { write, said } = await filer({ store });
    await expect(write({ Text: 'putfail:abc' })).rejects.toThrow('filekeeper failed after its put');
    const file: FileRef = JSON.parse((said('putfail') ?? '').slice('ok:'.length));
    expect(removed).toEqual([]);
    expect(await bytesOf(store.inner, file)).toBe('abc');
  });

  it('a call that puts two files whole and hands on one keeps both', async () => {
    const { store, removed } = removing();
    const { write, said } = await filer({ store });
    await write({ Text: 'two' });
    expect(said('two')).toMatch(/^ok:.* ok:/);
    expect(removed).toEqual([]);
  });

  it('a call that hands on the file it put keeps it', async () => {
    const { store, removed } = removing();
    const { write, said } = await filer({ store });
    await write({ Text: 'put:abc' });
    const file: FileRef = JSON.parse((said('put') ?? '').slice('ok:'.length));
    expect(await bytesOf(store.inner, file)).toBe('abc');
    expect(removed).toEqual([]);
  });

  it('a read stream the store answers after the call ended is closed', async () => {
    const gate = deferred();
    const closed = deferred();
    const store = storeWith({
      read: async () => {
        await gate.promise;
        return {
          [Symbol.asyncIterator]: () => ({
            next: async () => ({ done: true, value: undefined }),
            return: async () => {
              closed.resolve();
              return { done: true, value: undefined };
            },
          }),
        };
      },
    });
    const { write } = await filer({ store, loading: SHORT_LIMIT });
    await expect(write({ Text: 'read', Extra: await stored(store, 'abc') })).rejects.toThrow(TIME_LIMIT);
    gate.resolve();
    await closed.promise;
  });

  it('a remove that fails does not change the call, and is said in the host log', async () => {
    const store = storeWith({
      ...answeringUnread,
      remove: async () => {
        throw new Error('the disk is read only');
      },
    });
    const { write, said, log } = await filer({ store });
    await write({ Text: 'put:abc' });
    expect(said('put')).toBe('err:the file store stopped reading "made.txt" before its end');
    await log.until((line) => line === 'the file "made.txt" this call stored could not be removed: the disk is read only');
  });
});

describe('the rules at their numbers', () => {
  const readOf = (chunks: unknown[]) => storeWith({ read: async () => chunksOf(...chunks) });

  it('a read is cut at a chunk over 65,536 bytes, and not at one of 65,536', async () => {
    const whole = readOf([new Uint8Array(65_536)]);
    const fits = await filer({ store: whole });
    await fits.write({ Text: 'read', Extra: await stored(whole, 'abc') });
    expect(fits.said('read')?.length).toBe('ok:'.length + 65_536);
    const over = readOf([new Uint8Array(65_537)]);
    const cut = await filer({ store: over });
    await expect(cut.write({ Text: 'read', Extra: await stored(over, 'abc') })).rejects.toThrow(
      'the file "given.txt" was cut short while "filekeeper" read it: the store gave a chunk of 65537 bytes, over the 65536 a chunk may hold',
    );
  });

  it('a read is cut past fileBytes, and not at it', async () => {
    const ten = readOf([new TextEncoder().encode('abcdefghij')]);
    const fits = await filer({ store: ten, limits: { fileBytes: 10 } });
    await fits.write({ Text: 'read', Extra: await stored(ten, 'abc') });
    expect(fits.said('read')).toBe('ok:abcdefghij');
    const eleven = readOf([new TextEncoder().encode('abcdefghijk')]);
    const cut = await filer({ store: eleven, limits: { fileBytes: 10 } });
    await expect(cut.write({ Text: 'read', Extra: await stored(eleven, 'abc') })).rejects.toThrow(
      'the file "given.txt" was cut short while "filekeeper" read it: the file is over the limit of 10 bytes',
    );
  });

  it("a read is cut past the call's bytesPerCall, and not at it", async () => {
    const ten = readOf([new TextEncoder().encode('abcdefghij')]);
    const fits = await filer({ store: ten, limits: { bytesPerCall: 10 } });
    await fits.write({ Text: 'read', Extra: await stored(ten, 'abc') });
    expect(fits.said('read')).toBe('ok:abcdefghij');
    const eleven = readOf([new TextEncoder().encode('abcdefghijk')]);
    const cut = await filer({ store: eleven, limits: { bytesPerCall: 10 } });
    await expect(cut.write({ Text: 'read', Extra: await stored(eleven, 'abc') })).rejects.toThrow(
      'the file "given.txt" was cut short while "filekeeper" read it: this call moved 10 bytes of files, the most one call may',
    );
  });

  it('a content type over contentTypeBytes is refused, and one at it is not', async () => {
    const fits = await filer({ limits: { contentTypeBytes: 10 } });
    await fits.write({ Text: 'put:abc' });
    expect(fits.said('put')).toMatch(/^ok:/);
    const over = await filer({ limits: { contentTypeBytes: 9 } });
    await over.write({ Text: 'put:abc' });
    expect(over.said('put')).toBe("err:a file's content type is at most 9 bytes; this one is 10");
  });

  it('a file whose bytes are more than declared is refused, and one as declared is not', async () => {
    const { write, said } = await filer();
    await write({ Text: 'sized:3:abc' });
    expect(said('sized')).toMatch(/^ok:/);
    await write({ Text: 'sized:2:abc' });
    expect(said('sized')).toBe('err:the file "a.txt" was declared to be 2 bytes, but more arrived');
  });

  it('a file value is at most 65,536 bytes, counted in bytes', async () => {
    const { write, said } = await filer();
    const valueOf = (name: string) => JSON.stringify({ name });
    const atLimit = valueOf('x'.repeat(65_536 - valueOf('').length));
    await write({ Text: `guess:${atLimit}` });
    expect(said('guess')).toBe(`err:the file ${atLimit} is not in this call's arguments and was not stored by this call`);
    await write({ Text: `guess:${valueOf('x'.repeat(65_537 - valueOf('').length))}` });
    expect(said('guess')).toBe('err:a file value is at most 65536 bytes; this one is 65537');
    // 33,011 UTF-16 units, 66,011 bytes.
    await write({ Text: `guess:${valueOf('é'.repeat(33_000))}` });
    expect(said('guess')).toBe('err:a file value is at most 65536 bytes; this one is 66011');
  });

  it('a file value nests at most 32 deep', async () => {
    const { write, said } = await filer();
    const nested = (depth: number) => `${'['.repeat(depth)}${']'.repeat(depth)}`;
    await write({ Text: `guess:${nested(32)}` });
    expect(said('guess')).toBe(`err:the file ${nested(32)} is not in this call's arguments and was not stored by this call`);
    await write({ Text: `guess:${nested(33)}` });
    expect(said('guess')).toBe('err:a file value nests at most 32 deep');
  });
});

describe('a file a vendor owns', () => {
  it('is refused by the kit, by name, and the store is never asked', async () => {
    let reads = 0;
    const store = storeWith({});
    store.read = async (input) => {
      reads += 1;
      return store.inner.read(input);
    };
    const { write, said } = await filer({ store });
    const vendors = { __brand: 'FileRef', name: 'v.txt', contentType: 'text/plain', source: { ownerAdapterType: 'slack', handle: 'F123' } };
    await write({ Text: 'read', Extra: vendors });
    expect(said('read')).toBe(`err:this file is held by "slack", not by this host's file store, so a call cannot read it here`);
    expect(reads).toBe(0);
  });
});

describe('a read cut short, and the answer after it', () => {
  it("a write's own failure after a cut becomes may have applied, its text first and the cut's after", async () => {
    const store = storeWith({
      read: async () =>
        (async function* () {
          yield new TextEncoder().encode('ab');
          throw new Error('the disk went away');
        })(),
    });
    const { write } = await filer({ store });
    const failed = write({ Text: 'readfail', Extra: await stored(store, 'abc') });
    await expect(failed).rejects.toThrow('filekeeper failed after its read; the file "given.txt" was cut short while "filekeeper" read it: the disk went away');
    await expect(failed).rejects.toMatchObject({ writeOutcome: 'may_have_applied' });
  });

  const cutStore = () =>
    storeWith({
      read: async () =>
        (async function* () {
          yield new TextEncoder().encode('ab');
          throw new Error('the disk went away');
        })(),
    });

  it('a write the module answers as a success after a cut is a write that may have applied, as listen-fire says it', async () => {
    const store = cutStore();
    const { write } = await filer({ store });
    const failed = write({ Text: 'read', Extra: await stored(store, 'abc') });
    await expect(failed).rejects.toThrow('the file "given.txt" was cut short while "filekeeper" read it: the disk went away');
    await expect(failed).rejects.toMatchObject({ writeOutcome: 'may_have_applied' });
  });

  it('a read the module answers as a success after a cut fails the call as an adapter error', async () => {
    const store = cutStore();
    const { adapter } = await filer({ store });
    const position = makeStablePosition({ adapterType: 'filekeeper', recordType: 'Note', recordId: 'r0', data: { Attachment: await stored(store, 'abc') } });
    const failed = inCallOrigin({ kind: 'run', runId: 'r1' }, () => adapter.getFieldValue({ position, fieldId: 'readattachment' }));
    await expect(failed).rejects.toThrow('the file "given.txt" was cut short while "filekeeper" read it: the disk went away');
    await expect(failed).rejects.not.toHaveProperty('writeOutcome');
  });

  it('the answer after a cut carries the code listen-fire gives it: may have applied for a write, an adapter error for a read', () => {
    const answer = JSON.stringify({ ok: true, result: null });
    const cut = 'the file "a.txt" was cut short while "filekeeper" read it: gone';
    const given = (method: string) => JSON.parse(answerAfterCut({ method, answer, cut }));
    expect(given('createRecord')).toEqual({ ok: false, error: { code: 'write_may_have_applied', message: cut, retryable: false } });
    expect(given('removeEventSubscription').error.code).toBe('write_may_have_applied');
    expect(given('getFieldValue')).toEqual({ ok: false, error: { code: 'adapter_error', message: cut, retryable: true } });
    expect(JSON.parse(answerAfterCut({ method: 'createRecord', answer: 'not json', cut })).error.code).toBe('write_may_have_applied');
  });
});
