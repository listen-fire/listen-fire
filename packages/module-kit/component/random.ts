// The web standard's `crypto.getRandomValues` and `crypto.randomUUID`, and a
// `Math.random`, for a component's module code, over the host's
// `wasi:random/random` `get-random-bytes`: every value is drawn from the host
// when it is asked for, and nothing is kept between draws.
//
// A component's top level runs once, as it is built, and what it made then is
// in every instance of that build. So a draw before the component's first call
// (`startDrawing`, which `componentAdapter` calls) is refused by name: a
// module that draws as it loads and does not catch the refusal fails its build,
// rather than reusing one value in every run.
//
// They behave as Node's do (the Web Crypto standard): integer typed arrays
// only, filled in place and returned; more than 65,536 bytes is refused; a
// version 4 id. A refusal is a `TypeError`, or an error named and numbered as
// the standard's `DOMException` (a component has no `DOMException`).
//
// Nothing else is on `crypto`: no `subtle`.

/** `wasi:random/random`'s `get-random-bytes`: up to `maxLen` bytes; fewer is allowed. */
export type GetRandomBytes = (maxLen: bigint) => Uint8Array;

/** The most bytes one `getRandomValues` fills: the standard's limit. */
export const MOST_RANDOM_BYTES = 65_536;

const DOM_EXCEPTION_CODES = { TypeMismatchError: 17, QuotaExceededError: 22 } as const;

/** The standard's `DOMException`, by name and code, for a component that has none. */
export class ComponentDOMException extends Error {
  readonly code: number;
  constructor(message: string, name: keyof typeof DOM_EXCEPTION_CODES) {
    super(message);
    this.name = name;
    this.code = DOM_EXCEPTION_CODES[name];
  }
}

const INTEGER_ARRAYS = new Set(['Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array', 'BigInt64Array', 'BigUint64Array']);

// The typed array's own name, read as the standard reads it: undefined for
// anything that is not a typed array, whatever its prototype claims.
const typedArrayTag: (value: unknown) => unknown = (() => {
  const getter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), Symbol.toStringTag)?.get;
  if (getter === undefined) throw new Error("this runtime's typed arrays have no Symbol.toStringTag");
  return (value) => Reflect.apply(getter, value, []);
})();

function onSharedMemory(view: ArrayBufferView): boolean {
  return typeof SharedArrayBuffer === 'function' && view.buffer instanceof SharedArrayBuffer;
}

// A view on an ArrayBuffer made with a `maxByteLength`: Node refuses it, since
// its bytes can change length under the fill. A runtime without resizable
// buffers has none, so `resizable` is absent there.
function onResizableMemory(view: ArrayBufferView): boolean {
  return Reflect.get(view.buffer, 'resizable') === true;
}

let drawing = false;

// The component runtime's own wait, read from the import itself: the
// runtime's call, not a function anything is handed. `require`, not `import`,
// so this file still loads in plain Node, where there is no such interface and
// so no way to ask; draws are then refused. The component build turns this
// into an import of the bundle (`component/build.mjs`, `host-interfaces`).
const clock: unknown = (() => {
  try {
    return require('wasi:clocks/monotonic-clock@0.3.0');
  } catch {
    return undefined;
  }
})();

// Whether code is running inside a call the host made, as opposed to as the
// component loads, asked of the runtime each time. Relies on what componentize-qjs
// 0.6.1 does and does not document (its README says nothing of it; the refusal is
// in its native binary, the message "operation requires an active async call"): a
// wait outside a call throws at once, inside a call it answers a native Promise.
// Only that answer counts; anything else (a throw, no wait, another kind of
// value) is "no". The build time fixtures `probe_shape` and the `loaddraw` set
// in `component_load_draws.unit.test.ts` fail if a newer builder answers
// differently, and `component_random_draws.unit.test.ts` fails if a real call
// is refused.
function insideHostCall(): boolean {
  if (typeof clock !== 'object' || clock === null) return false;
  const waitFor: unknown = Reflect.get(clock, 'waitFor');
  if (typeof waitFor !== 'function') return false;
  let wait: unknown;
  try {
    wait = Reflect.apply(waitFor, undefined, [0n]);
  } catch {
    return false;
  }
  if (!(wait instanceof Promise)) return false;
  // The wait is only a question; its answer, whatever it is, is not used.
  try {
    wait.then(undefined, () => undefined);
  } catch {
    // module code that replaced `then` must not make `handle` throw
  }
  return true;
}

/** Lets draws through from now on, when this runs inside a call the host
 *  made: the component's first call has started, so this is an instance
 *  running, not the build. Anything else (module code calling it, or
 *  `componentAdapter`'s `handle`, as the module loads) lets nothing through.
 *  Asks the runtime each time it is not yet on; no way to ask is a refusal. */
export function startDrawing(): void {
  if (!drawing && insideHostCall()) drawing = true;
}

/** `bytes` filled from `getRandomBytes`, asking again after a short answer. */
function fill(bytes: Uint8Array, getRandomBytes: GetRandomBytes, what: string): void {
  if (!drawing) {
    throw new Error(
      `${what} was called as the module loads. A WebAssembly module's top level runs once, when it is built, so a value drawn there would be the same in every run. Draw it inside a call.`,
    );
  }
  let filled = 0;
  while (filled < bytes.length) {
    const drawn = getRandomBytes(BigInt(bytes.length - filled));
    if (drawn.length === 0) throw new Error('the host lent no random bytes');
    bytes.set(drawn.subarray(0, bytes.length - filled), filled);
    filled += Math.min(drawn.length, bytes.length - filled);
  }
}

function hex(byte: number): string {
  return byte.toString(16).padStart(2, '0');
}

/** The object a component's `crypto` global is: `getRandomValues` and `randomUUID`. */
export class ComponentCrypto {
  readonly #getRandomBytes: GetRandomBytes;

  constructor(getRandomBytes: GetRandomBytes) {
    this.#getRandomBytes = getRandomBytes;
  }

  getRandomValues<T extends ArrayBufferView>(array: T): T {
    if (!(this instanceof ComponentCrypto)) throw new TypeError('Value of "this" must be of type Crypto');
    if (arguments.length === 0) throw new TypeError("Failed to execute 'getRandomValues' on 'Crypto': 1 argument required, but only 0 present.");
    if (!ArrayBuffer.isView(array)) throw new TypeError("Failed to execute 'getRandomValues' on 'Crypto': 1st argument is not an ArrayBufferView.");
    if (onSharedMemory(array)) throw new TypeError("Failed to execute 'getRandomValues' on 'Crypto': 1st argument is a view on a SharedArrayBuffer, which is not allowed.");
    if (onResizableMemory(array)) throw new TypeError("Failed to execute 'getRandomValues' on 'Crypto': 1st argument is backed by a resizable ArrayBuffer, which is not allowed.");
    const tag = typedArrayTag(array);
    if (typeof tag !== 'string' || !INTEGER_ARRAYS.has(tag)) throw new ComponentDOMException('The data argument must be an integer-type TypedArray', 'TypeMismatchError');
    if (array.byteLength > MOST_RANDOM_BYTES) throw new ComponentDOMException('The requested length exceeds 65,536 bytes', 'QuotaExceededError');
    // A detached view has no bytes to fill, and Node answers it as it answers an empty one.
    if (array.byteLength === 0) return array;
    fill(new Uint8Array(array.buffer, array.byteOffset, array.byteLength), this.#getRandomBytes, 'crypto.getRandomValues');
    return array;
  }

  /** A version 4 id (RFC 9562): 122 random bits, lower case. */
  randomUUID(): string {
    if (!(this instanceof ComponentCrypto)) throw new TypeError('Value of "this" must be of type Crypto');
    const bytes = new Uint8Array(16);
    fill(bytes, this.#getRandomBytes, 'crypto.randomUUID');
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    const h = Array.from(bytes, hex).join('');
    return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
  }
}

/** `Math.random` over `getRandomBytes`: 53 random bits each call, a number in [0, 1). */
export function componentMathRandom(getRandomBytes: GetRandomBytes): () => number {
  return () => {
    const bytes = new Uint8Array(8);
    fill(bytes, getRandomBytes, 'Math.random');
    const view = new DataView(bytes.buffer);
    // The high 21 bits of one word and the 32 of the other.
    return ((view.getUint32(0) >>> 11) * 2 ** 32 + view.getUint32(4)) / 2 ** 53;
  };
}
