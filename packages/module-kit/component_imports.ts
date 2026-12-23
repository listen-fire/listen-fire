// What Node lends a WebAssembly component, all of it on the embedder's main
// thread, as `listen-fire`'s wasmtime host lends it, so one component answers
// the same in both. Its outbound HTTP passes the allowed hosts and then goes
// out through the `ctx.fetch` of the module whose call sent it, so the
// embedder's limits and logging apply. WASI 0.3's monotonic clock and random
// bytes (Node's `crypto.randomFillSync`), and the WASI 0.2 pieces the
// JavaScript runtime inside the component is built against: clocks, random,
// stdio that is empty or discarded, no files and no environment. No worker
// thread: preview2-shim's I/O and preview3-shim's HTTP
// client each send everything through one, so of the shims only preview3-shim's
// HTTP resource types are used (they keep no thread).
//
// One instance serves every tenant and call, and once a call has waited, the
// component's runtime resumes every call from one shared loop, so nothing in
// Node's async context says whose request is being sent. A request names its
// call instead (`component/call.ts`), and goes out through that call's fetch;
// one that names no running call is refused. What cannot name a call is the
// instance's: its log lines, and the hosts its package declares. What a call's
// connection lends (its base URL, its credential's address) is that call's
// alone, as listen-fire's host lends it.

import { randomBytes, randomFillSync } from 'node:crypto';

import { CALL_HEADER, CALL_MEMBER } from './component/call';
import type { ModuleLog } from './define';
import { authorityOf, originOf, originText, sameOrigin, urlAsTheHostReadsIt, type Origin } from './lent_address';
import { HOST_CALL_ENDED } from './retry_fetch';

/** What one call of `handle` lends the component, found by the id its requests name. */
export interface ComponentCall {
  fetch: typeof fetch;
  /** Aborted when the call ends, whatever ended it: a request the module started for this call does not outlive it. */
  signal: AbortSignal;
  /** The origins this call's requests may reach besides the package's hosts: its base URL's, its credential's address's. */
  lent: readonly Origin[];
  /** Why the call's credential address lends nothing, said when a request of the call is refused. */
  unlent?: string;
  /** Where that is said. */
  log: Pick<ModuleLog, 'warn'>;
  /** Set when the module did what only a module built against an earlier kit does while this call ran (`markOlderKit`). */
  olderKit?: OlderKitUse;
}

/** What a module built against an earlier module-kit does, which this host cannot answer: it asks for the base URL by import, or sends a request that names no call. */
export type OlderKitUse = 'read the base URL by import' | 'sent a request through the global fetch';

/** The code the slot protocol's answer carries for `OlderKitRefusal`. */
export const OLDER_KIT_CODE = 'built_against_older_kit';

/** A call refused because its module was built against an earlier module-kit, with the remedy in its words. One class for every kind of module. */
export class OlderKitRefusal extends Error {
  readonly code = OLDER_KIT_CODE;
  constructor(module: string, use: OlderKitUse) {
    super(`module "${module}" was built against an older module-kit than this host runs (it ${use}): rebuild it against this module-kit`);
    this.name = 'OlderKitRefusal';
  }
}

/** The instance cannot tell which call asked, so every call running now is marked: they share the one build. */
function markOlderKit(calls: InstanceCalls, use: OlderKitUse): void {
  for (const call of calls.running.values()) call.olderKit ??= use;
}

/** One instance's running calls, by id. An entry lives from the call's start to its end (an answer, a crash, its time limit). */
export class InstanceCalls {
  private readonly timers = new Set<NodeJS.Timeout>();

  constructor(readonly running = new Map<string, ComponentCall>()) {}

  begin(id: string, call: ComponentCall): void {
    this.running.set(id, call);
    for (const timer of this.timers) timer.ref();
  }

  end(id: string): void {
    this.running.delete(id);
    // A module cannot cancel a wait it abandoned (its 600 second limit that its request beat): the wait runs out unseen. With no call running, nobody awaits one, so the waits stop holding the process open; each still fires.
    if (this.running.size === 0) for (const timer of this.timers) timer.unref();
  }

  /** Resolves after `ms`; holds the process open only while a call is running. */
  sleep(ms: number): Promise<void> {
    return new Promise((done) => {
      const timer = setTimeout(() => {
        this.timers.delete(timer);
        done();
      }, ms);
      this.timers.add(timer);
      if (this.running.size === 0) timer.unref();
    });
  }
}

/** preview3-shim's parts the imports are made of: its HTTP resource types,
 *  handed to the component as they are, and what `send` builds with. */
export interface HttpShim {
  types: { Fields: unknown; Request: unknown; RequestOptions: unknown; Response: unknown };
  /** `new HttpError(tag, message, val)`: a WASI `error-code` the component
   *  reads, `message` its payload. An error of Node's own realm, which is not
   *  this one's under a test runner's module system, so it is only ever
   *  thrown, never inspected. */
  httpError(tag: string, message?: string): unknown;
  /** The WASI `error-code` a failed fetch is. */
  httpErrorFrom(error: unknown): unknown;
  /** A response for the component: its status, headers and body. */
  response(input: { status: number; headers: Array<[string, Uint8Array]>; body: ReadableStream<Uint8Array> | null }): unknown;
  schemeToString(scheme: unknown): unknown;
  /** The request's body, consumed, and a way to settle its transmission. */
  consumeBody(request: unknown): unknown;
}

/** What a module's request may reach: its package's hosts, and the origins lent to the call it names. */
export interface ReachableHosts {
  declared: readonly string[];
  /** The package declares `lf.reachesAnyHost`: any host over HTTPS on the default port. */
  anyHost: boolean;
  /** Reached on their own scheme, host and port: the call's base URL and its credential's address. */
  origins: readonly Origin[];
}

/**
 * Whether a module may reach `origin`: one of the origins lent to its call;
 * or a host its package declares, or any host when it declares
 * `reachesAnyHost`, over HTTPS on port 443 only. The rule of `listen-fire`'s
 * host (module-component's `Reaches::allow`), so both refuse the same requests.
 */
export function mayReach(origin: Origin, hosts: ReachableHosts): boolean {
  if (hosts.origins.some((lent) => sameOrigin(lent, origin))) return true;
  const httpsDefault = origin.scheme === 'https' && origin.port === 443;
  return httpsDefault && (hosts.anyHost || hosts.declared.some((allowed) => allowed.toLowerCase() === origin.host));
}

/** What a module's request came to: its answer, or why it was refused. */
export type ModuleFetched =
  | { kind: 'answered'; response: Response }
  /** Never sent: `what` is the origin the module may not reach, or why the URL reaches nothing; `why` is said when the origin itself is reachable. */
  | { kind: 'denied'; what: string; why?: string }
  /** Sent, but the embedder's fetch followed a redirect anyway. */
  | { kind: 'followed'; message: string };

/**
 * One request a module sends, or a URL it hands its host to fetch (a file's),
 * written as `url`, fetched as the module itself could fetch it: over http or
 * https to an origin it may reach, read as listen-fire's host reads it, then
 * sent through `fetch` with any redirect handed back. `fetch` is an
 * embedder's, so what it answers is checked too: one that followed a
 * redirect, or answers from an origin the module may not reach, is refused by
 * name. `init` is read only once the origin is allowed.
 */
export async function fetchAsModule(input: { url: string; fetch: typeof fetch; init?: () => Promise<RequestInit>; hosts: ReachableHosts }): Promise<ModuleFetched> {
  const { hosts } = input;
  const scheme = /^([a-z][a-z0-9+.-]*):/i.exec(input.url)?.[1]?.toLowerCase();
  if (scheme !== undefined && scheme !== 'http' && scheme !== 'https') return { kind: 'denied', what: `anything over ${scheme}` };
  const origin = originOf(input.url);
  if (origin === undefined) return { kind: 'denied', what: 'an address that is not an http or https URL with a host' };
  if (!mayReach(origin, hosts)) return { kind: 'denied', what: originText(origin) };
  // The platform's fetch refuses a URL that holds credentials with a message that repeats it, so it never gets one.
  if (authorityOf(input.url).includes('@')) return { kind: 'denied', what: originText(origin), why: 'a URL with a user name or password is not sent' };
  const url = urlAsTheHostReadsIt(input.url);
  const response = await input.fetch(url.href, { ...(await input.init?.()), redirect: 'manual' });
  // An empty `url` is an answer the embedder made itself, which reached nothing. A `url` written in the
  // platform's normal form (an IPv6 address without its leading zeros) is the request's own origin, not another's.
  const answeredFrom = response.url === '' || sameOriginInNormalForm(response.url, url.href) ? origin : originOf(response.url);
  if (response.redirected || answeredFrom === undefined || !mayReach(answeredFrom, hosts)) {
    await response.body?.cancel().catch(() => {});
    const from = answeredFrom?.host ?? 'an address that does not parse';
    return {
      kind: 'followed',
      message: `the embedder's ctx.fetch followed a redirect (it answered from ${from}): a WebAssembly module's request must be sent with redirect: 'manual', so its redirects come back to it`,
    };
  }
  return { kind: 'answered', response };
}

/** Whether two URLs name one origin once the platform writes both in its one normal form. */
function sameOriginInNormalForm(one: string, other: string): boolean {
  try {
    return new URL(one).origin === new URL(other).origin;
  } catch {
    return false;
  }
}

/** `value[name](...args)`; a component's resource without the method is refused by name. */
function invoke(value: unknown, name: string, args: unknown[] = []): unknown {
  const method: unknown = typeof value === 'object' && value !== null ? Reflect.get(value, name) : undefined;
  if (typeof method !== 'function') throw new Error(`the component's HTTP request has no ${name}`);
  return Reflect.apply(method, value, args);
}

function text(value: unknown, what: string): string {
  if (typeof value !== 'string') throw new Error(`the component's HTTP request has no ${what}`);
  return value;
}

/** The request's method as `fetch` names it. */
function methodOf(method: unknown): string {
  const tag: unknown = typeof method === 'object' && method !== null ? Reflect.get(method, 'tag') : undefined;
  const other: unknown = typeof method === 'object' && method !== null ? Reflect.get(method, 'val') : undefined;
  if (tag === 'other' && typeof other === 'string') return other;
  if (typeof tag === 'string') return tag;
  throw new Error("the component's HTTP request has no method");
}

/** Header entries as `fetch` takes them: WASI's values are bytes. */
function headersOf(entries: unknown): Array<[string, string]> {
  if (!Array.isArray(entries)) throw new Error("the component's HTTP request has no headers");
  return entries.map((entry: unknown) => {
    const name: unknown = Array.isArray(entry) ? entry[0] : undefined;
    const value: unknown = Array.isArray(entry) ? entry[1] : undefined;
    if (typeof name !== 'string' || !(value instanceof Uint8Array)) throw new Error("the component's HTTP request has a malformed header");
    return [name, Buffer.from(value).toString('latin1')];
  });
}

function headerEntries(headers: Headers, encoder: TextEncoder): Array<[string, Uint8Array]> {
  const entries: Array<[string, Uint8Array]> = [];
  headers.forEach((value, name) => entries.push([name, encoder.encode(value)]));
  return entries;
}

/** `wasi:http/client`'s `send`: the call it names, then that call's own fetch as the module may fetch (`fetchAsModule`). */
function client(shim: HttpShim, reaching: { declared: readonly string[]; anyHost: boolean }, calls: InstanceCalls) {
  return {
    async send(request: unknown): Promise<unknown> {
      const consumed = shim.consumeBody(request);
      const settle = (result: unknown) => invoke(request, '_resolve', [result]);
      const refuse = (error: unknown): never => {
        settle({ tag: 'err', val: typeof error === 'object' && error !== null ? Reflect.get(error, 'payload') : undefined });
        throw error;
      };
      const scheme = shim.schemeToString(invoke(request, 'getScheme')) ?? 'http';
      const authority = text(invoke(request, 'getAuthority'), 'authority');
      const url = `${text(scheme, 'scheme')}://${authority}${text(invoke(request, 'getPathWithQuery'), 'path')}`;
      try {
        urlAsTheHostReadsIt(url);
      } catch {
        return refuse(shim.httpError('HTTP-request-URI-invalid'));
      }
      const headers = headersOf(invoke(invoke(request, 'getHeaders'), 'copyAll'));
      const named = headers.find(([name]) => name.toLowerCase() === CALL_HEADER)?.[1];
      const call = named === undefined ? undefined : calls.running.get(named);
      if (call === undefined) {
        if (named !== undefined) return refuse(shim.httpError('internal-error', HOST_CALL_ENDED));
        markOlderKit(calls, 'sent a request through the global fetch');
        return refuse(shim.httpError('internal-error', "a WebAssembly module's request must go through its call's ctx.fetch: this one names no call"));
      }
      let fetched: ModuleFetched;
      try {
        fetched = await fetchAsModule({
          url,
          fetch: call.fetch,
          hosts: { ...reaching, origins: call.lent },
          init: async () => {
            const body: unknown = consumed === null ? undefined : await invoke(consumed, 'readAll');
            return {
              method: methodOf(invoke(request, 'getMethod')),
              signal: call.signal,
              headers: headers.filter(([name]) => name.toLowerCase() !== CALL_HEADER),
              ...(body instanceof Uint8Array && body.length > 0 ? { body } : {}),
            };
          },
        });
      } catch (error) {
        // A request cut by its call's end says why in the host's words, which a module's retry reads as the end of its call.
        const reason: unknown = call.signal.reason;
        return refuse(call.signal.aborted && typeof reason === 'string' ? shim.httpError('internal-error', reason) : shim.httpErrorFrom(error));
      }
      switch (fetched.kind) {
        case 'answered':
          break;
        // WASI's refusal by policy: the module's fetch names the host and marks
        // it so `retryingFetch` does not ask again.
        case 'denied':
          if (fetched.why !== undefined || call.unlent !== undefined) call.log.warn(`listen-fire refused this module's request to ${fetched.what}: ${fetched.why ?? call.unlent}`);
          return refuse(shim.httpError('HTTP-request-denied'));
        case 'followed':
          return refuse(shim.httpError('internal-error', fetched.message));
        default:
          return fetched satisfies never;
      }
      const answer = fetched.response;
      settle({ tag: 'ok' });
      const encoder = new TextEncoder();
      return shim.response({ status: answer.status, headers: headerEntries(answer.headers, encoder), body: answer.body });
    },
  };
}

/** A pollable: ready at once, or once the monotonic clock reaches `at`. */
class Pollable {
  constructor(
    readonly at?: bigint,
    private readonly calls?: InstanceCalls,
  ) {}
  ready(): boolean {
    return this.at === undefined || process.hrtime.bigint() >= this.at;
  }
  async block(): Promise<void> {
    await waitUntil(this.at ?? 0n, this.calls);
  }
}

function waitUntil(at: bigint, calls: InstanceCalls | undefined): Promise<void> | undefined {
  const ns = at - process.hrtime.bigint();
  if (ns <= 0n) return undefined;
  const ms = Number((ns + 999_999n) / 1_000_000n);
  return calls !== undefined ? calls.sleep(ms) : new Promise((done) => setTimeout(done, ms));
}

/** stdout and stderr: what the module writes is discarded, as wasmtime's default discards it. */
class OutputStream {
  checkWrite(): bigint {
    return 65_536n;
  }
  write(): void {}
  blockingWriteAndFlush(): void {}
  flush(): void {}
  blockingFlush(): void {}
  subscribe(): Pollable {
    return new Pollable();
  }
}

/** stdin: empty. */
class InputStream {
  read(): never {
    throw { tag: 'closed' };
  }
  blockingRead(): never {
    throw { tag: 'closed' };
  }
  subscribe(): Pollable {
    return new Pollable();
  }
}

class IoError {
  toDebugString(): string {
    return 'no I/O is lent to a WebAssembly module';
  }
}

/** A resource this host never hands out (a file, a terminal). */
class NoneLent {}

function refuse(what: string): () => never {
  return () => {
    throw new Error(`a WebAssembly module may not ${what}`);
  };
}

/** The interface a component that declares `models` asks its host's models through. */
export const HOST_MODELS = 'lf:module/host-models';

/** The version of `wasi:random/random` this host lends: the one `wit/module.wit` imports. */
export const RANDOM_VERSION = '0.3.0';

/**
 * The imports of a component's own top level, by the name it writes them:
 * `wasi:random/random@0.3.0`. jco lists them without versions, and this host
 * lends one object to every version of an interface (WASI 0.2's and 0.3's
 * clocks arrive as one), so the version is read from the component's own
 * import section. A component whose imports are written in a form this does
 * not know is refused by name, never passed as having none.
 */
export function importedNames(bytes: Uint8Array): string[] {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let at = 0;
  const byte = (): number => {
    if (at >= bytes.length) throw new Error('the component ends inside its import section');
    return bytes[at++];
  };
  const leb = (): number => {
    let value = 0;
    for (let shift = 0; shift < 35; shift += 7) {
      const next = byte();
      value += (next & 0x7f) * 2 ** shift;
      if ((next & 0x80) === 0) return value;
    }
    throw new Error('the component has a number too long to be a length');
  };
  const text = (): string => {
    const length = leb();
    if (at + length > bytes.length) throw new Error('the component ends inside a name');
    const read = new TextDecoder().decode(bytes.subarray(at, at + length));
    at += length;
    return read;
  };
  if (bytes.length < 8 || view.getUint32(0, true) !== 0x6d736100 || view.getUint16(4, true) !== 0x0d || view.getUint16(6, true) !== 1) {
    throw new Error('this is not a WebAssembly component of the version this host reads');
  }
  at = 8;
  const names: string[] = [];
  while (at < bytes.length) {
    const id = byte();
    const size = leb();
    const end = at + size;
    if (id === 10) {
      for (let count = leb(); count > 0; count--) {
        const form = byte();
        if (form !== 0x00) throw new Error(`an import is written in a form this host does not read (0x${form.toString(16)})`);
        names.push(text());
        // The kind it imports, and the one index that follows: a core module
        // (0x00 0x11), a function, a component or an instance (1, 4, 5), or a
        // type bound (3, then 0 and an index, or 1).
        const kind = byte();
        if (kind === 0x00) {
          byte();
          leb();
        } else if (kind === 0x01 || kind === 0x04 || kind === 0x05) {
          leb();
        } else if (kind === 0x03) {
          if (byte() === 0x00) leb();
        } else {
          throw new Error(`an import has a kind this host does not read (0x${kind.toString(16)})`);
        }
      }
    }
    at = end;
  }
  return names;
}

/** What is wrong with the versions of `wasi:random/random` among `names`, if anything: the interface, the version asked and the version lent. */
export function randomVersionRefusal(names: readonly string[]): string | undefined {
  const interfaceName = 'wasi:random/random';
  for (const name of names) {
    const [imported, version] = name.split('@');
    if (imported === interfaceName && version !== RANDOM_VERSION) {
      return `imports ${interfaceName} at version ${version ?? '(none)'}, and this host lends it at version ${RANDOM_VERSION} (the one module-kit's world imports): build it against the module-kit this host is from`;
    }
  }
  return undefined;
}

/** The most bytes one `get-random-bytes` answers, as wasmtime's own limit:
 *  WASI lets a host answer fewer than asked, and the component asks again. */
export const MOST_RANDOM_BYTES_PER_CALL = 64 * 1024 * 1024;

/** `wasi:random/random`'s `get-random-bytes`: fresh bytes from Node's own source, up to the limit above. */
export function getRandomBytes(maxLen: bigint): Uint8Array {
  const length = maxLen < BigInt(MOST_RANDOM_BYTES_PER_CALL) ? Number(maxLen) : MOST_RANDOM_BYTES_PER_CALL;
  return randomFillSync(new Uint8Array(length));
}

/** The instance's log when its loader names none: a line cannot name its
 *  call, so none goes to a call's own log, as listen-fire's host keeps them
 *  per instance too. */
const INSTANCE_LOG: ModuleLog = {
  debug: () => {},
  info: () => {},
  warn: (message) => console.warn(message),
  error: (message) => console.error(message),
};

function logAt(log: ModuleLog, line: { level: string; message: string }): void {
  const { level, message } = line;
  switch (level) {
    case 'debug':
    case 'info':
    case 'warn':
    case 'error':
      log[level](message);
      return;
    default:
      log.warn(`[${level}] ${message}`);
  }
}

/** The ask taken out of `request`, and the call it names, if it names one. */
function namedAsk(request: string): { call: string; ask: string } | undefined {
  let read: unknown;
  try {
    read = JSON.parse(request);
  } catch {
    return undefined;
  }
  if (!isPlainRecord(read)) return undefined;
  const { [CALL_MEMBER]: call, ...ask } = read;
  return typeof call === 'string' ? { call, ask: JSON.stringify(ask) } : undefined;
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/**
 * A model ask answered as a request of its call is: an ask that names a call no longer running is refused
 * in the tool's words, and one in flight when its call ends is cut with the reason its call ended. The
 * embedder's answer to a cut ask is not waited for. An ask that names no call (a module built before
 * asks named one) is asked as before.
 */
async function askedForCall(input: { calls: InstanceCalls; models: (request: string) => Promise<string>; request: string }): Promise<string> {
  const { calls, models, request } = input;
  const named = namedAsk(request);
  if (named === undefined) return models(request);
  const call = calls.running.get(named.call);
  if (call === undefined) throw new Error(HOST_CALL_ENDED);
  const { signal } = call;
  const why = (): Error => new Error(typeof signal.reason === 'string' ? signal.reason : HOST_CALL_ENDED);
  if (signal.aborted) throw why();
  let cut: (() => void) | undefined;
  const ended = new Promise<never>((_done, fail) => {
    cut = () => fail(why());
    signal.addEventListener('abort', cut, { once: true });
  });
  try {
    return await Promise.race([models(named.ask), ended]);
  } finally {
    if (cut !== undefined) signal.removeEventListener('abort', cut);
  }
}

/** The most bytes one model request may be, as listen-fire's door holds it (`MODEL_REQUEST_BYTES`, a constant there too). */
export const MODEL_REQUEST_BYTES = 4 * 1024 * 1024;
/** The most model asks one instance may have in flight, as listen-fire's door holds it (`MODEL_CALLS_PER_INSTANCE`, a constant there too). */
export const MODEL_CALLS_PER_INSTANCE = 4;

/**
 * `lf:module/host-models` for one instance: `call` answers a request and its answer as JSON text, through
 * `models`. As listen-fire's door (`crates/module-component/src/host_models.rs` `ask`), a request over
 * `MODEL_REQUEST_BYTES` is refused, and so is an ask made while the instance has `MODEL_CALLS_PER_INSTANCE`
 * in flight: at once, in its words, never held for a place.
 */
export function modelsImport(input: { calls: InstanceCalls; models: (request: string) => Promise<string> }): Record<string, unknown> {
  const { calls, models } = input;
  let inFlight = 0;
  return {
    // A thrown text is the `result`'s error arm; a thrown Error would trap the component.
    call: async (request: string): Promise<string> => {
      try {
        const bytes = Buffer.byteLength(request, 'utf8');
        if (bytes > MODEL_REQUEST_BYTES) throw new Error(`a model request is at most ${MODEL_REQUEST_BYTES} bytes; this one is ${bytes}`);
        if (inFlight >= MODEL_CALLS_PER_INSTANCE) throw new Error(`this module has ${MODEL_CALLS_PER_INSTANCE} model calls in flight already, the most one module may at once`);
        inFlight += 1;
        try {
          return await askedForCall({ calls, models, request });
        } finally {
          inFlight -= 1;
        }
      } catch (failure) {
        throw failure instanceof Error ? failure.message : String(failure);
      }
    },
  };
}

/** Every import a component built from module-kit's world has, by interface, but those lent each instance
 *  of its own: the call handles, the call's files and the models door (`modelsImport`). */
export function componentImports(input: {
  shim: HttpShim;
  reaches: readonly string[];
  reachesAnyHost: boolean;
  calls: InstanceCalls;
  log?: ModuleLog;
}): Record<string, Record<string, unknown>> {
  const { shim, reaches, reachesAnyHost, calls, log = INSTANCE_LOG } = input;
  const monotonicNow = () => process.hrtime.bigint();
  return {
    'lf:module/host': {
      log: (level: string, message: string) => logAt(log, { level, message }),
      // Which call asks cannot be told here: this host lends each call's base
      // URL in its envelope (`component/call.ts`), which module-kit reads first.
      baseUrlOverride: () => {
        markOlderKit(calls, 'read the base URL by import');
        return refuse("read the host's base URL by import: this host lends it in the call's envelope; rebuild the module against this module-kit")();
      },
    },
    'wasi:cli/environment': { getEnvironment: () => [], getArguments: () => [], initialCwd: () => undefined },
    'wasi:cli/exit': { exit: refuse('exit the process'), exitWithCode: refuse('exit the process') },
    'wasi:cli/stdin': { getStdin: () => new InputStream() },
    'wasi:cli/stdout': { getStdout: () => new OutputStream() },
    'wasi:cli/stderr': { getStderr: () => new OutputStream() },
    'wasi:cli/terminal-input': { TerminalInput: NoneLent },
    'wasi:cli/terminal-output': { TerminalOutput: NoneLent },
    'wasi:cli/terminal-stdin': { getTerminalStdin: () => undefined },
    'wasi:cli/terminal-stdout': { getTerminalStdout: () => undefined },
    'wasi:cli/terminal-stderr': { getTerminalStderr: () => undefined },
    // jco keys an interface by name without its version, so WASI 0.2's
    // monotonic clock and 0.3's arrive as one object.
    'wasi:clocks/monotonic-clock': {
      now: monotonicNow,
      resolution: () => 1n,
      getResolution: () => 1n,
      subscribeDuration: (ns: bigint) => new Pollable(monotonicNow() + ns, calls),
      subscribeInstant: (at: bigint) => new Pollable(at, calls),
      waitFor: (ns: bigint) => waitUntil(monotonicNow() + ns, calls),
      waitUntil: (at: bigint) => waitUntil(at, calls),
    },
    'wasi:clocks/wall-clock': {
      now: () => {
        const ms = Date.now();
        return { seconds: BigInt(Math.floor(ms / 1000)), nanoseconds: (ms % 1000) * 1_000_000 };
      },
      resolution: () => ({ seconds: 0n, nanoseconds: 1_000_000 }),
    },
    'wasi:filesystem/preopens': { getDirectories: () => [] },
    'wasi:filesystem/types': { Descriptor: NoneLent, filesystemErrorCode: () => undefined },
    'wasi:http/client': client(shim, { declared: reaches, anyHost: reachesAnyHost }, calls),
    'wasi:http/types': shim.types,
    'wasi:io/error': { Error: IoError },
    'wasi:io/poll': {
      Pollable,
      poll: async (pollables: Pollable[]): Promise<Uint32Array> => {
        if (pollables.length === 0) throw new Error('wasi:io/poll was asked to wait on no pollables');
        for (;;) {
          const ready = pollables.flatMap((pollable, index) => (pollable.ready() ? [index] : []));
          if (ready.length > 0) return new Uint32Array(ready);
          // None is ready, so each waits on the clock: one sleep, to the soonest.
          const soonest = pollables.reduce<bigint>((first, { at }) => (at !== undefined && at < first ? at : first), pollables[0].at ?? 0n);
          await waitUntil(soonest, calls);
        }
      },
    },
    'wasi:io/streams': { InputStream, OutputStream },
    // As with the clock, WASI 0.2's and 0.3's arrive as one object.
    'wasi:random/random': { getRandomBytes, getRandomU64: () => randomBytes(8).readBigUInt64LE() },
    'wasi:random/insecure-seed': { insecureSeed: () => [randomBytes(8).readBigUInt64LE(), randomBytes(8).readBigUInt64LE()] },
  };
}

/** The imports that are `async` in the component's world beyond WASI 0.3's
 *  own: jco suspends the component on them (JSPI) instead of blocking. */
export const SUSPENDING_IMPORTS = ['wasi:io/poll#poll', 'wasi:io/poll#[method]pollable.block', `${HOST_MODELS}#call`];
