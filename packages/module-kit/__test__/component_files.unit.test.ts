// `ctx.files` over the handle a host lends a component for one call: bytes cross
// as streams of at most 65,536 bytes, a refusal is the host's text in a named
// error, and a stream a module's `resolveFileRef` answers is stored through `put`.

import { BASE_RUNTIME_CAPABILITIES, PROTOCOL_VERSION } from 'engine-contracts';
import type { FileRef } from 'engine-contracts';

import { componentScopedAdapter } from '../component_entry';
import { collect, FileTooLargeError, FilesRefusedError, filesOverHandle, type CallFilesImports } from '../component/files';
import type { CallCtx } from '../component/state';
import { defineFilesModule } from '../define';

const HANDLE: CallCtx = {
  get: async () => undefined,
  set: async () => undefined,
  delete: async () => undefined,
  entries: async () => ({ entries: [], next: undefined }),
  compareAndSet: async () => false,
};
const STORED = { __brand: 'FileRef', name: 'a.bin', contentType: 'text/plain', size: 3, source: { store: 'document', objectUri: 'lf-files:x/a.bin' } };

function bytes(length: number): Uint8Array {
  return Uint8Array.from({ length }, (_, at) => at % 251);
}

/** The host's two functions, recording what they were given. */
function fakeHost() {
  const record = {
    puts: [] as Array<{ name: string; contentType: string; size: bigint | undefined; chunks: Uint8Array[] }>,
    opened: 0,
    closed: 0,
    refusal: undefined as string | undefined,
    served: [] as Uint8Array[],
    dropped: 0,
  };
  const imports: CallFilesImports = {
    async put(_cx, name, contentType, size, body) {
      if (record.refusal !== undefined) throw new Error(record.refusal);
      const chunks: Uint8Array[] = [];
      for await (const chunk of body) chunks.push(chunk);
      record.puts.push({ name, contentType, size, chunks });
      return JSON.stringify(STORED);
    },
    async read(_cx, _file) {
      if (record.refusal !== undefined) throw new Error(record.refusal);
      record.opened += 1;
      let at = 0;
      return {
        [Symbol.asyncIterator]() {
          return {
            async next() {
              if (at >= record.served.length) return { done: true, value: undefined };
              return { done: false, value: record.served[at++] };
            },
            async return() {
              record.closed += 1;
              return { done: true, value: undefined };
            },
          };
        },
        drop() {
          record.dropped += 1;
        },
      };
    },
  };
  return { record, imports, files: filesOverHandle(HANDLE, imports) };
}

async function gather(source: AsyncIterable<Uint8Array>): Promise<Uint8Array[]> {
  const chunks: Uint8Array[] = [];
  for await (const chunk of source) chunks.push(chunk);
  return chunks;
}

async function* split(...chunks: Uint8Array[]): AsyncGenerator<Uint8Array> {
  for (const chunk of chunks) yield chunk;
}

const INPUT = { name: 'a.bin', contentType: 'text/plain' };

describe('put', () => {
  test('passes on pieces of at most 65,536 bytes whatever the chunks it was given', async () => {
    const fake = fakeHost();
    await fake.files.put(split(bytes(150_000), bytes(10)), INPUT);
    expect(fake.record.puts[0].chunks.map((chunk) => chunk.length)).toEqual([65_536, 65_536, 18_928, 10]);
    expect(Buffer.concat(fake.record.puts[0].chunks)).toEqual(Buffer.concat([bytes(150_000), bytes(10)]));
  });

  test('takes a Uint8Array, an async iterable and a ReadableStream alike', async () => {
    const fake = fakeHost();
    const whole = bytes(70_000);
    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(whole.slice(0, 30_000));
        controller.enqueue(whole.slice(30_000));
        controller.close();
      },
    });
    await fake.files.put(whole, INPUT);
    await fake.files.put(split(whole), INPUT);
    await fake.files.put(stream, INPUT);
    for (const stored of fake.record.puts) expect(Buffer.concat(stored.chunks)).toEqual(Buffer.from(whole));
    expect(fake.record.puts).toHaveLength(3);
  });

  test('answers the host\'s file value unchanged', async () => {
    const fake = fakeHost();
    expect(await fake.files.put(bytes(3), INPUT)).toEqual(STORED);
  });

  test('tells the host the name, the type and the size, when it is given', async () => {
    const fake = fakeHost();
    await fake.files.put(bytes(3), { ...INPUT, size: 3 });
    await fake.files.put(bytes(3), INPUT);
    expect(fake.record.puts.map((stored) => [stored.name, stored.contentType, stored.size])).toEqual([
      ['a.bin', 'text/plain', 3n],
      ['a.bin', 'text/plain', undefined],
    ]);
  });

  test('throws the host\'s refusal, text unchanged, as a FilesRefusedError', async () => {
    const fake = fakeHost();
    fake.record.refusal = 'the file is over the limit of 104857600 bytes';
    const refused = await fake.files.put(bytes(3), INPUT).catch((error: unknown) => error);
    expect(refused).toBeInstanceOf(FilesRefusedError);
    expect(refused).toMatchObject({ name: 'FilesRefusedError', message: 'the file is over the limit of 104857600 bytes' });
  });

  test('throws the source\'s own error when the source is what failed', async () => {
    const fake = fakeHost();
    const failing = (async function* () {
      yield bytes(5);
      throw new RangeError('the vendor dropped the connection');
    })();
    const failed = await fake.files.put(failing, INPUT).catch((error: unknown) => error);
    expect(failed).toBeInstanceOf(RangeError);
  });

  test('refuses a value that is not a file value', async () => {
    const fake = fakeHost();
    fake.imports.put = async () => '"nope"';
    await expect(filesOverHandle(HANDLE, fake.imports).put(bytes(1), INPUT)).rejects.toThrow('the host answered a file value that is not a file');
  });
});

describe('read', () => {
  const FILE: FileRef = { __brand: 'FileRef', name: 'a.bin' };

  test('yields the host\'s chunks in order', async () => {
    const fake = fakeHost();
    fake.record.served = [bytes(5), bytes(7)];
    expect((await gather(fake.files.read(FILE))).map((chunk) => chunk.length)).toEqual([5, 7]);
  });

  test('opens nothing until it is read', async () => {
    const fake = fakeHost();
    fake.files.read(FILE);
    expect(fake.record.opened).toBe(0);
  });

  test('releases the stream when the author stops early', async () => {
    const fake = fakeHost();
    fake.record.served = [bytes(5), bytes(7), bytes(9)];
    for await (const _chunk of fake.files.read(FILE)) break;
    expect([fake.record.opened, fake.record.closed, fake.record.dropped]).toEqual([1, 1, 1]);
  });

  test('releases the stream when the author\'s own code throws mid read', async () => {
    const fake = fakeHost();
    fake.record.served = [bytes(5), bytes(7)];
    await expect(
      (async () => {
        for await (const _chunk of fake.files.read(FILE)) throw new Error('mine');
      })(),
    ).rejects.toThrow('mine');
    expect(fake.record.closed).toBe(1);
  });

  test('does not close a stream that ran to its end', async () => {
    const fake = fakeHost();
    fake.record.served = [bytes(5)];
    await gather(fake.files.read(FILE));
    expect([fake.record.closed, fake.record.dropped]).toEqual([0, 0]);
  });

  test('throws the host\'s refusal as a FilesRefusedError when it is first read', async () => {
    const fake = fakeHost();
    fake.record.refusal = 'this file is not readable in this call';
    const refused = await gather(fake.files.read(FILE)).catch((error: unknown) => error);
    expect(refused).toBeInstanceOf(FilesRefusedError);
    expect(refused).toMatchObject({ message: 'this file is not readable in this call' });
  });
});

describe('collect', () => {
  test('gathers a source whose length is the limit', async () => {
    expect(await collect(split(bytes(40), bytes(60)), { limit: 100 })).toEqual(Uint8Array.from([...bytes(40), ...bytes(60)]));
  });

  test('refuses a source one byte over the limit, by name, and stops reading it', async () => {
    let pulled = 0;
    let closed = false;
    const source = (async function* () {
      try {
        for (;;) {
          pulled += 1;
          yield bytes(60);
        }
      } finally {
        closed = true;
      }
    })();
    const refused = await collect(source, { limit: 100 }).catch((error: unknown) => error);
    expect(refused).toBeInstanceOf(FileTooLargeError);
    expect(refused).toMatchObject({ name: 'FileTooLargeError', message: 'the file is larger than the limit of 100 bytes' });
    expect([pulled, closed]).toEqual([2, true]);
  });

  test('refuses a whole Uint8Array past the limit', async () => {
    await expect(collect(bytes(101), { limit: 100 })).rejects.toBeInstanceOf(FileTooLargeError);
    expect(await collect(bytes(100), { limit: 100 })).toHaveLength(100);
  });

  test('refuses a limit that is not a whole number of bytes', async () => {
    await expect(collect(bytes(1), { limit: -1 })).rejects.toThrow('collect needs a limit');
  });
});

describe('resolveFileRef', () => {
  const REF = { __brand: 'FileRef', name: 'vendor.txt', contentType: 'text/plain', source: { ownerAdapterType: 'streamer', handle: 'h-1' } };
  const FAKE_ADAPTER = {
    adapterType: 'streamer',
    supportedTriggers: [],
    runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
    listEntryPoints: async () => [],
    describe: async () => null,
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => null,
    getRelated: async () => [],
    createRecord: async () => {
      throw new Error('read-only');
    },
    updateRecord: async () => {
      throw new Error('read-only');
    },
    deleteRecord: async () => {
      throw new Error('read-only');
    },
  };
  const definition = defineFilesModule({
    kind: 'adapter',
    name: '@lf/streamer',
    manifest: { adapterType: 'streamer', displayName: 'Streamer', supportedTriggers: [], methods: ['resolveFileRef'] },
    credentials: [],
    create: () => ({
      ...FAKE_ADAPTER,
      async resolveFileRef() {
        return { source: split(bytes(100_000)), contentType: 'text/plain' };
      },
    }),
  });
  const envelope = JSON.stringify({ protocolVersion: PROTOCOL_VERSION, cacheScopeId: 's', method: 'resolveFileRef', params: { ref: REF } });

  test('a stream the module answers is stored through put, and answered as { stored }', async () => {
    const fake = fakeHost();
    const adapter = componentScopedAdapter(definition, { log: () => undefined, files: fake.imports });
    const answer = JSON.parse(await adapter.handle(HANDLE, 'local', envelope));
    expect(answer).toEqual({ ok: true, result: { stored: STORED, contentType: 'text/plain' } });
    expect(fake.record.puts).toHaveLength(1);
    expect([fake.record.puts[0].name, fake.record.puts[0].contentType]).toEqual(['vendor.txt', 'text/plain']);
    expect(fake.record.puts[0].chunks.map((chunk) => chunk.length)).toEqual([65_536, 34_464]);
  });

  test('outside a run the host\'s refusal is passed on by its own text, and nothing is collected', async () => {
    const fake = fakeHost();
    fake.record.refusal = 'files are lent only to a call inside a run';
    const adapter = componentScopedAdapter(definition, { log: () => undefined, files: fake.imports });
    const answer = JSON.parse(await adapter.handle(HANDLE, 'local', envelope));
    expect(answer).toMatchObject({ ok: false, error: { message: 'files are lent only to a call inside a run' } });
  });

  test('a component built without the files import says so by name', async () => {
    const adapter = componentScopedAdapter(definition, { log: () => undefined });
    const answer = JSON.parse(await adapter.handle(HANDLE, 'local', envelope));
    expect(answer).toMatchObject({ ok: false, error: { message: expect.stringContaining('built without the files import') } });
  });
});
