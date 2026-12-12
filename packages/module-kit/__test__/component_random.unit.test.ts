// The component's `crypto` and `Math.random` (`component/random.ts`), with the
// host's `get-random-bytes` faked: each call against Node's own `crypto` for
// the same call (what is accepted, what is refused and how, the size limit,
// the id's shape), and the draws asking the host again after a short answer.

import { randomBytes } from 'node:crypto';

import { ComponentCrypto, componentMathRandom, startDrawing, type GetRandomBytes } from '../component/random';

// The runtime's own wait, which the kit asks (`insideHostCall` in random.ts): a
// call the host made answers a Promise, anything else is not one. Replaced here
// because plain Node has no such interface.
const mockWaitFor = jest.fn<unknown, [bigint]>();
// `var`: the mock's factory runs as the file's imports load, before a `let` is set.
// eslint-disable-next-line no-var
var mockClockMissing = false;
jest.mock(
  'wasi:clocks/monotonic-clock@0.3.0',
  () => {
    // What a require of a name nothing provides does.
    if (mockClockMissing) throw new Error("Cannot find module 'wasi:clocks/monotonic-clock@0.3.0'");
    return { waitFor: (howLong: bigint) => mockWaitFor(howLong) };
  },
  { virtual: true },
);
beforeEach(() => {
  mockClockMissing = false;
  mockWaitFor.mockReset().mockImplementation(() => Promise.resolve());
});

const nodeCrypto = globalThis.crypto;
const fromNode: GetRandomBytes = (maxLen) => new Uint8Array(randomBytes(Number(maxLen)));
const ours = new ComponentCrypto(fromNode);

// First, before any draw is let through.
test('every draw before the first call (the build, running the top level) is refused by name', () => {
  const asked: bigint[] = [];
  const counting: GetRandomBytes = (maxLen) => {
    asked.push(maxLen);
    return new Uint8Array(Number(maxLen));
  };
  const early = new ComponentCrypto(counting);
  expect(() => early.getRandomValues(new Uint8Array(4))).toThrow(/^crypto\.getRandomValues was called as the module loads\. .* Draw it inside a call\.$/);
  expect(() => early.randomUUID()).toThrow(/^crypto\.randomUUID was called as the module loads/);
  expect(() => componentMathRandom(counting)()).toThrow(/^Math\.random was called as the module loads/);
  // Refused before the host is asked.
  expect(asked).toEqual([]);
  startDrawing();
  expect(early.randomUUID()).toBe('00000000-0000-4000-8000-000000000000');
});

const VERSION_4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

/** What a call came to: the array it returned is the one it was given, or how it was refused. */
function outcome(call: () => unknown, given: unknown): unknown {
  try {
    const returned = call();
    return { returned: returned === given ? 'the same array' : returned };
  } catch (error) {
    // Node's errors are of its own realm, not the test runner's, so each is read by name.
    if (typeof error !== 'object' || error === null) throw error;
    const read = (key: string): unknown => Reflect.get(error, key);
    const code = read('code');
    const kind: unknown = Reflect.get(Object(read('constructor')), 'name');
    return { threw: kind === 'TypeError' ? 'TypeError' : 'not a TypeError', name: read('name'), code: typeof code === 'number' ? code : undefined, message: read('message') };
  }
}

// This project's type libraries predate resizable buffers; Node 24 has them.
const ResizableArrayBuffer: new (length: number, options: { maxByteLength: number }) => ArrayBuffer = ArrayBuffer;
const GrowableSharedArrayBuffer: new (length: number, options: { maxByteLength: number }) => SharedArrayBuffer = SharedArrayBuffer;
const resizable = (): ArrayBuffer => new ResizableArrayBuffer(8, { maxByteLength: 16 });
const growable = (): SharedArrayBuffer => new GrowableSharedArrayBuffer(8, { maxByteLength: 16 });
const detach = (buffer: ArrayBuffer): void => void Reflect.apply(Reflect.get(buffer, 'transfer'), buffer, []);
const fixedLength = (buffer: ArrayBuffer): ArrayBuffer => Reflect.apply(Reflect.get(buffer, 'transferToFixedLength'), buffer, []);

describe('crypto.getRandomValues, as Node answers the same call', () => {
  const each: Array<[string, () => unknown]> = [
    ['Int8Array', () => new Int8Array(4)],
    ['Uint8Array', () => new Uint8Array(4)],
    ['Uint8ClampedArray', () => new Uint8ClampedArray(4)],
    ['Int16Array', () => new Int16Array(4)],
    ['Uint16Array', () => new Uint16Array(4)],
    ['Int32Array', () => new Int32Array(4)],
    ['Uint32Array', () => new Uint32Array(4)],
    ['BigInt64Array', () => new BigInt64Array(4)],
    ['BigUint64Array', () => new BigUint64Array(4)],
    ['a Buffer', () => Buffer.alloc(4)],
    ['an empty Uint8Array', () => new Uint8Array(0)],
    ['exactly 65,536 bytes', () => new Uint8Array(65_536)],
    ['65,537 bytes', () => new Uint8Array(65_537)],
    ['16,385 Uint32 values (65,540 bytes)', () => new Uint32Array(16_385)],
    ['Float32Array', () => new Float32Array(4)],
    ['Float64Array', () => new Float64Array(4)],
    ['a DataView', () => new DataView(new ArrayBuffer(4))],
    ['an ArrayBuffer', () => new ArrayBuffer(4)],
    ['a plain array', () => [1, 2, 3]],
    ['a string', () => 'abc'],
    ['null', () => null],
    ['undefined', () => undefined],
    ['a view on shared memory', () => new Uint8Array(new SharedArrayBuffer(8))],
    ['a view on a growable SharedArrayBuffer', () => new Uint8Array(growable())],
    ['a view on a resizable ArrayBuffer', () => new Uint8Array(resizable())],
    ['a view of fixed length on a resizable ArrayBuffer', () => new Uint8Array(resizable(), 0, 4)],
    ['a Float64Array on a resizable ArrayBuffer (refused as resizable, not as a float)', () => new Float64Array(resizable())],
    ['a DataView on a resizable ArrayBuffer', () => new DataView(resizable())],
    ['a Float64Array on shared memory (refused as shared, not as a float)', () => new Float64Array(new SharedArrayBuffer(8))],
    ['a view on a resizable ArrayBuffer that was detached', () => {
      const buffer = resizable();
      const view = new Uint8Array(buffer);
      detach(buffer);
      return view;
    }],
    ['a detached Uint8Array', () => {
      const buffer = new ArrayBuffer(8);
      const view = new Uint8Array(buffer);
      detach(buffer);
      return view;
    }],
    ['a detached Float64Array', () => {
      const buffer = new ArrayBuffer(8);
      const view = new Float64Array(buffer);
      detach(buffer);
      return view;
    }],
    ['a Uint8Array on a buffer that was resizable and is now fixed length', () => new Uint8Array(fixedLength(resizable()))],
    ['a Uint8Array at an offset into a larger buffer', () => new Uint8Array(new ArrayBuffer(16), 4, 8)],
  ];

  test.each(each)('%s', (_, make) => {
    const node = make();
    const mine = make();
    const theirs = outcome(() => nodeCrypto.getRandomValues(node as ArrayBufferView), node);
    expect(outcome(() => ours.getRandomValues(mine as ArrayBufferView), mine)).toEqual(theirs);
  });

  test('no argument', () => {
    const call = (crypto: { getRandomValues: (...args: never[]) => unknown }) => outcome(() => crypto.getRandomValues(), undefined);
    expect(call(ours)).toEqual(call(nodeCrypto));
  });

  test('called apart from its object', () => {
    const call = (getRandomValues: (array: Uint8Array) => unknown) => outcome(() => getRandomValues(new Uint8Array(2)), undefined);
    expect(call(ours.getRandomValues)).toEqual(call(nodeCrypto.getRandomValues));
  });

  test('fills only the view, in place, at its offset', () => {
    const buffer = new Uint8Array(32);
    const view = new Uint32Array(buffer.buffer, 8, 4);
    ours.getRandomValues(view);
    expect([...buffer.subarray(0, 8), ...buffer.subarray(24)].every((byte) => byte === 0)).toBe(true);
    expect(buffer.subarray(8, 24).some((byte) => byte !== 0)).toBe(true);
  });

  test('asks the host again when it answers fewer bytes than asked', () => {
    const asked: bigint[] = [];
    let next = 1;
    const oneAtATime = new ComponentCrypto((maxLen) => {
      asked.push(maxLen);
      return new Uint8Array([next++]);
    });
    expect([...oneAtATime.getRandomValues(new Uint8Array(4))]).toEqual([1, 2, 3, 4]);
    expect(asked).toEqual([4n, 3n, 2n, 1n]);
  });

  test('a host that answers no bytes is refused, never filled with zeros', () => {
    expect(() => new ComponentCrypto(() => new Uint8Array(0)).getRandomValues(new Uint8Array(4))).toThrow('the host lent no random bytes');
  });
});

describe('crypto.randomUUID', () => {
  test('is a version 4 id shaped as Node shapes one', () => {
    expect(nodeCrypto.randomUUID()).toMatch(VERSION_4);
    for (let i = 0; i < 1000; i++) expect(ours.randomUUID()).toMatch(VERSION_4);
  });

  test("sets only the version and variant bits over the host's bytes", () => {
    expect(new ComponentCrypto((maxLen) => new Uint8Array(Number(maxLen)).fill(0xff)).randomUUID()).toBe('ffffffff-ffff-4fff-bfff-ffffffffffff');
    expect(new ComponentCrypto((maxLen) => new Uint8Array(Number(maxLen))).randomUUID()).toBe('00000000-0000-4000-8000-000000000000');
  });

  test('called apart from its object, as Node refuses it', () => {
    const call = (randomUUID: () => unknown) => outcome(() => randomUUID(), undefined);
    expect(call(ours.randomUUID)).toEqual(call(nodeCrypto.randomUUID));
  });
});

describe('Math.random', () => {
  test("is 53 of the host's bits, from 0 up to but not including 1", () => {
    expect(componentMathRandom((maxLen) => new Uint8Array(Number(maxLen)))()).toBe(0);
    expect(componentMathRandom((maxLen) => new Uint8Array(Number(maxLen)).fill(0xff))()).toBe(1 - 2 ** -53);
    // The low 11 bits of the first word are dropped.
    expect(componentMathRandom((maxLen) => Uint8Array.from({ length: Number(maxLen) }, (_, i) => (i === 3 ? 0xff : i === 2 ? 0x07 : 0)))()).toBe(0);
  });

  test('asks the host for each number', () => {
    let calls = 0;
    const random = componentMathRandom((maxLen) => {
      calls++;
      return new Uint8Array(randomBytes(Number(maxLen)));
    });
    const drawn = Array.from({ length: 100 }, random);
    expect(calls).toBe(100);
    expect(drawn.every((n) => n >= 0 && n < 1)).toBe(true);
    expect(new Set(drawn).size).toBe(100);
  });
});

describe('telling a host call from the component loading', () => {
  // Each test gets its own copy of the module, since whether draws are on is kept in it.
  async function fresh(): Promise<typeof import('../component/random')> {
    let loaded: typeof import('../component/random') | undefined;
    await jest.isolateModulesAsync(async () => {
      loaded = await import('../component/random');
    });
    if (loaded === undefined) throw new Error('the module did not load');
    return loaded;
  }
  const draws = (random: typeof import('../component/random')): boolean => {
    const crypto = new random.ComponentCrypto(fromNode);
    try {
      crypto.randomUUID();
      return true;
    } catch {
      return false;
    }
  };

  test('a start where the runtime refuses the wait lets nothing through, and one where it answers a Promise does', async () => {
    const random = await fresh();
    mockWaitFor.mockImplementation(() => {
      throw new TypeError('operation requires an active async call');
    });
    random.startDrawing();
    expect(draws(random)).toBe(false);
    mockWaitFor.mockImplementation(() => Promise.resolve());
    random.startDrawing();
    expect(draws(random)).toBe(true);
  });

  test.each([
    ['nothing', undefined],
    ['true', true],
    ['an object that is not a Promise', {}],
    ['a thenable that is not a Promise', { then: () => undefined }],
    ['a number', 0],
  ])('an answer that is not a Promise (%s) lets nothing through', async (_what, answer) => {
    const random = await fresh();
    mockWaitFor.mockImplementation(() => answer);
    random.startDrawing();
    expect(draws(random)).toBe(false);
  });

  test('a rejected Promise is not an unhandled rejection, and the wait is asked for no time', async () => {
    const random = await fresh();
    mockWaitFor.mockImplementation(() => Promise.reject(new Error('refused')));
    random.startDrawing();
    expect(mockWaitFor).toHaveBeenCalledWith(0n);
    await new Promise((resolve) => setImmediate(resolve));
  });

  test('asks the runtime each time until draws are on, and no more after', async () => {
    const random = await fresh();
    mockWaitFor.mockImplementation(() => {
      throw new TypeError('operation requires an active async call');
    });
    random.startDrawing();
    random.startDrawing();
    expect(mockWaitFor).toHaveBeenCalledTimes(2);
    mockWaitFor.mockImplementation(() => Promise.resolve());
    random.startDrawing();
    random.startDrawing();
    expect(mockWaitFor).toHaveBeenCalledTimes(3);
  });

  test('the random file exports nothing that sets how a call is told, or turns draws on without asking', async () => {
    const random = await fresh();
    expect(Object.keys(random).sort()).toEqual(['ComponentCrypto', 'ComponentDOMException', 'MOST_RANDOM_BYTES', 'componentMathRandom', 'startDrawing']);
  });
});

describe('without the runtime (plain Node, with nothing lent)', () => {
  test('there is no way to ask, so draws stay refused', async () => {
    mockClockMissing = true;
    // The mock's answer is kept in the registry, which an isolated copy still reads.
    jest.resetModules();
    const loaded = await import('../component/random');
    loaded.startDrawing();
    expect(() => new loaded.ComponentCrypto(fromNode).randomUUID()).toThrow(/was called as the module loads/);
    expect(mockWaitFor).not.toHaveBeenCalled();
  });
});
