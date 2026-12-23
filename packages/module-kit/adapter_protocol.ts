// The adapter protocol's answers, apart from any transport: an envelope
// checked, an in-process `Adapter` answering it, and the error envelopes.
// `server.ts` serves them over Node `http` (the counterpart to the client's
// `client.ts`); a WebAssembly component answers through the same code
// (`answer_envelope.ts`) and has no Node, so nothing here imports Node.
//
// Symmetry with the client (`client.ts`):
//   • Both `ok:true` and `ok:false` are HTTP 200 — application-level errors
//     ride inside the envelope (see `3_model.md` "Envelope"). The client's
//     `postRpc` only raises a `RemoteTransportError` on non-2xx, so we reserve
//     non-2xx for genuine transport faults (malformed body, auth) and use the
//     `{ok:false}` envelope for every dispatch-level failure.
//   • Auth failure → HTTP 401, matching the client's `RemoteTransportError`
//     (non-retryable status the engine surfaces as an evaluation error).
//
// Every request is checked before dispatch: a protocol version other than
// `PROTOCOL_VERSION` answers `protocol_version`, and params that don't match
// the method's `METHODS` schema answer `bad_request` naming the method and the
// offending path. Both are in-envelope (HTTP 200), non-retryable.
//
// Paged methods (`iterateRelatedPage`, and its v1 spelling `iterateRelated`)
// answer `{ items, nextCursor }`. An adapter that pages natively
// (`Adapter.iterateRelatedPage`) is paged through as-is: its cursor rides the
// wire opaque and comes back on the next call. An adapter with only a stream
// (`Adapter.iterateRelated`) is drained into one page of at most
// `DRAINED_PAGE_LIMIT` items. A stream has no cursor to resume from, so one
// that holds more FAILS the read, naming the adapter and method, rather than
// answering a prefix.
//
// `resolveFileRef` answers by URL: bytes never ride the envelope, so a file
// crosses the wire only at a fetchable `url` (the client fetches it): the
// ref's own, else — when the server can hold bytes (`exposeFile`, as
// serve-module does) — a URL of the server's own for the stream the adapter
// resolves. Otherwise a ref without one answers `method_not_implemented`.

import { BUDGET_SPENT_CODE, CREDENTIAL_REFUSED_CODE, fileDescriptorOf, fileValueOf, MANIFEST_PROTOCOL_VERSION, METHODS, PROTOCOL_VERSION, protocolMinorOf, RpcRequest, thrownMessage, WRITE_MAY_HAVE_APPLIED_CODE, WRITE_NOT_APPLIED_CODE, writeFailureUnder, writeRefusalOf } from 'engine-contracts';

import type { z } from 'zod';
import type { Adapter as EngineAdapter } from 'module-runtime/adapter';
import type { FileBytes, ResolvedFileSource } from './define';

/** An adapter as the protocol serves it: the engine's, or a component's, whose
 *  `resolveFileRef` answers a source of bytes instead of a Node stream. */
type Adapter = Omit<EngineAdapter, 'resolveFileRef'>;
import type { ServedFile } from './served_files';
import { ModelBudgetSpentError } from './host_models';
import { WriteMayHaveAppliedError, WriteNotAppliedError, WriteRefusedError } from './write_outcome';
import type { MethodName, RpcErrorShape, RpcResponseShape, WireBudgetShape, WireCredentialShape, WireHostLimitsDoorShape } from 'engine-contracts';

/**
 * Protocol method names that exist purely as server-side concepts (no
 * matching `Adapter` member): `manifest` is synthesised from the adapter's
 * readonly props. Everything else in `METHODS` maps to an `Adapter` member
 * (see `adapterMember`).
 */
const MANIFEST_METHOD = 'manifest' satisfies MethodName;

/** Methods the protocol delivers as paged `{ items, nextCursor }` (see file
 *  header). */
const PAGED_METHODS = new Set<MethodName>(['iterateRelated', 'iterateRelatedPage']);

/**
 * The most items one page carries when the adapter can only stream: a stream
 * has no cursor to resume from, so a read of more fails by name. An adapter
 * that needs more implements `iterateRelatedPage`. The kit has no setting that
 * raises this.
 */
export const DRAINED_PAGE_LIMIT = 1_000;

/**
 * Thrown by an adapter served through this kit when the REQUEST is wrong in a
 * way the schema cannot see — a cursor it never minted, an id of the wrong
 * shape. Answers `bad_request` (not retryable) instead of the `adapter_error`
 * (retryable) every other throw becomes: asking again with the same input
 * cannot succeed.
 */
export class AdapterBadRequestError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'AdapterBadRequestError';
  }
}

/**
 * Thrown by an adapter served through this kit when the provider refused the
 * request's credential (an expired, revoked or wrong token). Answers
 * `credential_refused` (not retryable), on which the calling host refreshes
 * the credential and retries the call once, as the protocol says; asking again
 * with the same token cannot succeed.
 */
export class CredentialRefusedError extends Error {
  constructor(message: string, options?: { cause?: unknown }) {
    super(message, options);
    this.name = 'CredentialRefusedError';
  }
}

/**
 * A few `Adapter` members take a single POSITIONAL argument rather than an
 * options object, while the wire protocol uniformly wraps params in an object
 * (`describe` → `{ typeId }`). For these the server unwraps the named field
 * before applying the call so the in-process method sees its native
 * positional argument. Every other method takes the wire params object
 * directly.
 */
const POSITIONAL_PARAM_FIELDS: Partial<Record<MethodName, readonly string[]>> = {
  describe: ['typeId'],
  edgesFrom: ['position', 'cursor'],
};

/**
 * Map a method's wire params into the argument LIST the in-process `Adapter`
 * member expects — unwrapping the named fields in order for positional-arg
 * methods, otherwise forwarding the params object verbatim as a single
 * argument. Ordered rather than single-valued: a positional method may take
 * more than one argument, and plucking just the first would silently drop the
 * rest at the in-process bridge (the failure mode when `describe` grows a
 * position — see plans/2026-07-10-adapter-entry-positions/3_edges_from.md).
 */
function callArgs(method: MethodName, params: unknown): unknown[] {
  const fields = POSITIONAL_PARAM_FIELDS[method];
  if (fields && params !== null && typeof params === 'object') {
    return fields.map((field) => Reflect.get(params, field));
  }
  return [params];
}

/**
 * The in-process member a protocol method dispatches to, as (receiver, member
 * name). Most methods are the adapter member of the same name; the exceptions
 * are the ones whose in-process home differs from their wire name. The paged
 * methods (`servePage`) and `resolveFileRef` (answered by URL in the handler)
 * don't forward their params verbatim, but still advertise and dispatch
 * through the member named here.
 */
function adapterMember(
  adapter: Adapter,
  method: MethodName,
): { receiver: object; name: string } | undefined {
  switch (method) {
    case 'manifest':
      return undefined;
    case 'awaitKeys':
      return adapter.arrivals ? { receiver: adapter.arrivals, name: 'awaitKeys' } : undefined;
    case 'iterateRelated':
    case 'iterateRelatedPage':
      return {
        receiver: adapter,
        name: adapter.iterateRelatedPage ? 'iterateRelatedPage' : 'iterateRelated',
      };
    default:
      return { receiver: adapter, name: method };
  }
}

/** The bound in-process function behind a protocol method, when the adapter
 *  implements it (own or prototype member; a member pruned to `undefined`, as
 *  `RemoteAdapter` does, counts as absent). */
function implementation(
  adapter: Adapter,
  method: MethodName,
): ((...args: unknown[]) => unknown) | undefined {
  const member = adapterMember(adapter, method);
  if (!member) return undefined;
  const fn: unknown = Reflect.get(member.receiver, member.name);
  if (typeof fn !== 'function') return undefined;
  return (...args) => Reflect.apply(fn, member.receiver, args);
}

/**
 * The protocol methods this adapter actually implements. `manifest` is always
 * implemented (synthesised).
 */
function implementedMethods(adapter: Adapter): MethodName[] {
  return METHOD_NAMES.filter(
    (method) => method === MANIFEST_METHOD || implementation(adapter, method) !== undefined,
  );
}

const METHOD_NAMES: readonly MethodName[] = Object.keys(METHODS).filter(isMethodName);

function isMethodName(method: string): method is MethodName {
  // Own keys only: `'toString' in METHODS` is true.
  return Object.hasOwn(METHODS, method);
}

/** `<method>: <path>: <message>` for the first zod issue — enough for a
 *  third-party author to find the field they got wrong. */
function describeParamsError(method: MethodName, error: z.ZodError): string {
  const issue = error.issues[0];
  if (!issue) return `${method}: params did not match the protocol schema`;
  const path = issue.path.length > 0 ? issue.path.join('.') : '(params)';
  return `${method}: ${path}: ${issue.message}`;
}

export function errorEnvelope(code: string, message: string, retryable: boolean): RpcResponseShape {
  return { ok: false, error: { code, message, retryable } };
}

/** What one request is answered with: the HTTP status and the envelope. */
export interface ProtocolAnswer {
  status: number;
  body: RpcResponseShape;
}

/** A request that passed the envelope, version, method and params checks. */
export interface CheckedRequest {
  method: MethodName;
  /** The caller's run scope: the run's adapter instance (`run_scopes.ts`). */
  cacheScopeId: string;
  /** The request's own params, not zod's parsed copy: the wire schemas are
   *  structural mirrors that drop keys they don't name, and validation is the
   *  gate, not a transform. */
  params: unknown;
  credential?: WireCredentialShape;
  /** The install's declared settings. */
  settings?: Readonly<Record<string, string>>;
  /** The limits door the host handed this call (`host_limits.ts`). */
  hostLimits?: WireHostLimitsDoorShape;
  /** Where the install's inbound requests reach the module (`ctx.config.inboundUrl`). */
  inbound?: { url: string };
  /** What the run may still spend, on a call made for a step of a run. */
  budget?: WireBudgetShape;
}

/** Genuinely malformed transport (non-JSON / envelope shape violation) →
 *  HTTP 400. The client raises a (retryable) transport error; a well-formed
 *  client never hits this. */
export function malformedRequest(err: unknown): ProtocolAnswer {
  return { status: 400, body: errorEnvelope('bad_request', `Malformed request: ${err instanceof Error ? err.message : String(err)}`, false) };
}

/** The checks of `readProtocolRequest` on an envelope already read off its
 *  transport: the same for a request over HTTP and one handed to a component. */
export function checkEnvelope(raw: unknown): { ok: true; request: CheckedRequest } | { ok: false; answer: ProtocolAnswer } {
  const envelope = RpcRequest.safeParse(raw);
  if (!envelope.success) return { ok: false, answer: malformedRequest(envelope.error) };
  const parsed = envelope.data;
  const { method, params } = parsed;

  // The envelope survives a version change; what rides inside it does not
  // (v2 moved the wire to natural names), so a mismatched peer is refused
  // before anything is interpreted.
  if (parsed.protocolVersion !== PROTOCOL_VERSION) {
    return { ok: false, answer: { status: 200, body: errorEnvelope('protocol_version', `expected protocol version ${PROTOCOL_VERSION}`, false) } };
  }

  // Unknown method (not in the registry) is a dispatch-level failure.
  if (!isMethodName(method)) {
    return { ok: false, answer: { status: 200, body: errorEnvelope('method_not_implemented', `Unknown method "${method}".`, false) } };
  }

  const validated = METHODS[method].params.safeParse(params);
  if (!validated.success) {
    return { ok: false, answer: { status: 200, body: errorEnvelope('bad_request', describeParamsError(method, validated.error), false) } };
  }
  return {
    ok: true,
    request: {
      method,
      cacheScopeId: parsed.cacheScopeId,
      params,
      ...(parsed.credential !== undefined ? { credential: parsed.credential } : {}),
      ...(parsed.settings !== undefined ? { settings: parsed.settings } : {}),
      ...(parsed.hostLimits !== undefined ? { hostLimits: parsed.hostLimits } : {}),
      ...(parsed.inbound !== undefined ? { inbound: parsed.inbound } : {}),
      ...(parsed.budget !== undefined ? { budget: parsed.budget } : {}),
    },
  };
}

/** The `manifest` answer for an adapter, synthesised from its readonly props. */
export function adapterManifestResult(adapter: Adapter, methods: readonly string[]): Record<string, unknown> {
  return {
    protocolVersion: MANIFEST_PROTOCOL_VERSION,
    // Offered methods need nothing of the host (`protocolMinorOf`).
    protocolMinor: protocolMinorOf({ methods }),
    adapterType: adapter.adapterType,
    supportedTriggers: adapter.supportedTriggers,
    runtimeCapabilities: adapter.runtimeCapabilities(),
    methods,
    webhookEventTypeId: adapter.webhookEventTypeId,
  };
}

/** The protocol methods an adapter instance implements, `manifest` included. */
export function adapterProtocolMethods(adapter: Adapter): MethodName[] {
  return implementedMethods(adapter);
}

/**
 * Answer one checked request from an in-process adapter. `manifest` is the
 * answer to the `manifest` method (default: synthesised from the adapter);
 * every other method dispatches to the adapter member of that name.
 */
export async function answerAdapterRequest(
  opts: {
    adapter: Adapter;
    manifest: () => unknown;
    /** Hold a resolved file's bytes for one fetch; its URL. */
    exposeFile?: (file: ServedFile) => string;
    /** Store a resolved file's bytes with the host, and answer its file value:
     *  where a module answers `resolveFileRef` with a stream of its own. */
    storeFile?: (file: StoredSource) => Promise<unknown>;
  },
  request: CheckedRequest,
): Promise<ProtocolAnswer> {
  const { adapter } = opts;
  const { method, params } = request;

  // ── Manifest ──────────────────────────────────────────────────────────
  if (method === MANIFEST_METHOD) return { status: 200, body: { ok: true, result: opts.manifest() } };

  const call = implementation(adapter, method);
  if (!call) {
    return { status: 200, body: errorEnvelope('method_not_implemented', `Adapter does not implement "${method}".`, false) };
  }

  // `resolveFileRef`'s in-process answer is a stream, which can't ride the
  // envelope; the wire answer is a URL the client fetches. A ref that already
  // carries one is answered with it; otherwise the bytes are hosted at a URL
  // of the host's making (`exposeFile`) or the ref is not servable.
  if (method === 'resolveFileRef') {
    const { ref } = METHODS.resolveFileRef.params.parse(params);
    if (typeof ref.url === 'string') {
      return {
        status: 200,
        body: { ok: true, result: { url: ref.url, ...(ref.contentType !== undefined ? { contentType: ref.contentType } : {}) } },
      };
    }
    const { exposeFile, storeFile } = opts;
    if (storeFile !== undefined) {
      try {
        const resolved = await call({ ref });
        if (!isFileSource(resolved)) throw new Error('resolveFileRef answered no stream');
        if (Reflect.get(resolved, 'url') !== undefined) throw new Error('resolveFileRef answered both a source and a url: answer one of them');
        const contentType = resolved.contentType ?? ref.contentType;
        const stored = await storeFile({
          source: resolved.source,
          name: ref.name ?? 'file',
          contentType: contentType ?? 'application/octet-stream',
          ...(resolved.size !== undefined ? { size: resolved.size } : ref.size !== undefined ? { size: ref.size } : {}),
        });
        return { status: 200, body: { ok: true, result: { stored, ...(contentType !== undefined ? { contentType } : {}) } } };
      } catch (err) {
        return { status: 200, body: errorAnswer(method, err) };
      }
    }
    if (exposeFile !== undefined) {
      try {
        const resolved = await call({ ref });
        if (isFileSource(resolved)) throw new Error(NODE_FILES_REFUSAL);
        if (!isResolvedFile(resolved)) throw new Error('resolveFileRef answered no stream');
        const contentType = resolved.contentType ?? ref.contentType;
        const url = exposeFile({ stream: resolved.stream, ...(contentType !== undefined ? { contentType } : {}) });
        return { status: 200, body: { ok: true, result: { url, ...(contentType !== undefined ? { contentType } : {}) } } };
      } catch (err) {
        return { status: 200, body: errorAnswer(method, err) };
      }
    }
    return {
      status: 200,
      body: errorEnvelope(
        'method_not_implemented',
        'resolveFileRef: this file is not served by URL, and remote adapters serve bytes only by URL.',
        false,
      ),
    };
  }

  // ── Dispatch ──────────────────────────────────────────────────────────
  const args = callArgs(method, params);
  try {
    if (PAGED_METHODS.has(method)) {
      const result = await servePage({
        adapter,
        method,
        call,
        native: adapterMember(adapter, method)?.name === 'iterateRelatedPage',
        params,
      });
      return { status: 200, body: { ok: true, result } };
    }

    const result = await call(...(method === 'createRecord' || method === 'updateRecord' ? [await withDeclaredFiles(adapter, args[0])] : args));
    return { status: 200, body: { ok: true, result: (method === 'getFieldValue' ? wireFiles(result) : result) ?? null } };
  } catch (err) {
    return { status: 200, body: errorAnswer(method, err) };
  }
}

/** A file the adapter returns, in the wire's spelling: its owner type and
 *  handle (an in-process adapter names the file `{ adapterType, handle }`, and
 *  the host adds which install owns it). Anything else is as it came. */
function wireFiles(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(wireFiles);
  const ref = fileDescriptorOf(value);
  const source = ref?.source;
  if (ref === undefined || source === undefined || 'store' in source || 'ownerAdapterType' in source) return value;
  return { ...ref, source: { ownerAdapterType: source.adapterType, handle: source.handle } };
}

/** A file the adapter returned, back in the in-process spelling: the inverse
 *  of `wireFiles`, for a host that reads a module's answers in process. */
export function inProcessFiles(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(inProcessFiles);
  const ref = fileDescriptorOf(value);
  const source = ref?.source;
  if (ref === undefined || source === undefined || !('ownerAdapterType' in source)) return value;
  return { ...ref, source: { adapterType: source.ownerAdapterType, handle: source.handle } };
}

/** What a module's error envelope is in process: the throw `errorAnswer`
 *  made it from, as near as the envelope says. */
export function thrownFor(error: RpcErrorShape): Error {
  switch (error.code) {
    case 'bad_request':
      return new AdapterBadRequestError(error.message);
    case CREDENTIAL_REFUSED_CODE:
      return new CredentialRefusedError(error.message);
    case WRITE_NOT_APPLIED_CODE: {
      const refusal = writeRefusalOf(error.refusal, error.message);
      return refusal === undefined ? new WriteNotAppliedError(error.message) : new WriteRefusedError(refusal);
    }
    case WRITE_MAY_HAVE_APPLIED_CODE:
      return new WriteMayHaveAppliedError(error.message);
    case BUDGET_SPENT_CODE:
      return new ModelBudgetSpentError(error.message);
    case 'adapter_error':
      return new Error(error.message);
    default:
      return new Error(`${error.code}: ${error.message}`);
  }
}

/** A throw from served code, as the envelope says it: a bad request is not
 *  retryable; anything else is a retryable dispatch error the engine decides
 *  whether to retry (a source-only adapter that throws on writes surfaces here
 *  as a structured envelope, not a 500). */
export function errorAnswer(method: string, err: unknown): RpcResponseShape {
  if (err instanceof AdapterBadRequestError) return errorEnvelope('bad_request', `${method}: ${err.message}`, false);
  if (isError(err, { kind: CredentialRefusedError, name: 'CredentialRefusedError' })) return errorEnvelope(CREDENTIAL_REFUSED_CODE, thrownMessage(err), false);
  if (isError(err, { kind: ModelBudgetSpentError, name: 'ModelBudgetSpentError' })) return errorEnvelope(BUDGET_SPENT_CODE, thrownMessage(err), false);
  const write = writeFailureUnder(err);
  if (write !== undefined) {
    // A refusal carries the module's own sentence, even when a wrapper's message is the outer one.
    const answer = errorEnvelope(write.code, write.refusal === undefined ? thrownMessage(err) : write.refusal.message, false);
    if (write.refusal !== undefined && !answer.ok) answer.error.refusal = { kind: write.refusal.kind, fields: write.refusal.fields };
    return answer;
  }
  return errorEnvelope('adapter_error', thrownMessage(err), true);
}

/** `instanceof`, or any object of the same name: a module that loads its own
 *  copy of module-kit throws classes this copy does not know, and one made in
 *  another realm is not `instanceof Error` here. The name is spelled out,
 *  since a bundler may rename a class. */
function isError(e: unknown, of: { kind: abstract new (...args: never[]) => Error; name: string }): boolean {
  return e instanceof of.kind || (typeof e === 'object' && e !== null && Reflect.get(e, 'name') === of.name);
}

/**
 * A write as the in-process adapter takes it: each field the adapter's own
 * catalog declares a file (`describe` of the written type) holds a file —
 * the descriptor the wire spelled there, made one. Any other field's value is
 * data, whatever keys it carries, exactly as it is on the host's side of the
 * wire.
 */
async function withDeclaredFiles(adapter: Adapter, input: unknown): Promise<unknown> {
  if (input === null || typeof input !== 'object' || Array.isArray(input)) return input;
  const recordType: unknown = Reflect.get(input, 'recordType');
  const fields: unknown = Reflect.get(input, 'fields');
  if (typeof recordType !== 'string' || fields === null || typeof fields !== 'object' || Array.isArray(fields)) return input;
  // No value the wire spelled as a file: nothing to make one, and no need to
  // ask the adapter's catalog (a describe can cost the provider a fetch).
  const spelledAsFile = (value: unknown): boolean =>
    Array.isArray(value) ? value.some((member) => fileValueOf(member) !== undefined) : fileValueOf(value) !== undefined;
  if (!Object.values(fields).some(spelledAsFile)) return input;
  const descriptor = await adapter.describe(recordType).catch(() => null);
  const files = new Set(
    (descriptor?.fields ?? []).filter((field) => field.kind === 'file').flatMap((field) => [field.fieldId, field.displayName]),
  );
  if (files.size === 0) return input;
  const typed: Record<string, unknown> = {};
  for (const [name, value] of Object.entries(fields)) {
    typed[name] = !files.has(name)
      ? value
      : Array.isArray(value)
        ? value.map((member) => fileValueOf(member) ?? member)
        : (fileValueOf(value) ?? value);
  }
  return { ...input, fields: typed };
}

/**
 * One page of a traversal: the adapter's own page when it pages natively,
 * else its stream drained, failing past `DRAINED_PAGE_LIMIT`. Which of the two `call`
 * is was decided once, by `adapterMember`.
 */
async function servePage(input: {
  adapter: Adapter;
  method: MethodName;
  call: (...args: unknown[]) => unknown;
  /** `call` is the adapter's own pager (`iterateRelatedPage`), not a stream. */
  native: boolean;
  params: unknown;
}): Promise<unknown> {
  const { adapter, method, call, native } = input;
  // The cursor rides beside the traversal input on the wire; in process it is
  // `iterateRelatedPage`'s second argument, and a stream takes none.
  const params: Record<string, unknown> =
    input.params !== null && typeof input.params === 'object' ? { ...input.params } : {};
  const { cursor, ...related } = params;

  if (native) return call(related, cursor);
  const iterable = call(related);
  if (!isAsyncIterable(iterable)) {
    throw new Error(`${method}: the adapter's iterateRelated did not return an AsyncIterable`);
  }
  const items: unknown[] = [];
  for await (const item of iterable) {
    if (items.length === DRAINED_PAGE_LIMIT) {
      throw new AdapterBadRequestError(
        `${adapter.adapterType}.${method}: this read holds more than ${DRAINED_PAGE_LIMIT} items, and the module can only answer a stream, ` +
          `which cannot be resumed past ${DRAINED_PAGE_LIMIT}, so the read stopped rather than answer a prefix. ` +
          'Narrow the read with a LIMIT or a WHERE the module takes; the limit is the kit\'s and no setting changes it (a module that implements iterateRelatedPage has none).',
      );
    }
    items.push(item);
  }
  return { items };
}

function isAsyncIterable(value: unknown): value is AsyncIterable<unknown> {
  return (
    value !== null &&
    typeof value === 'object' &&
    typeof Reflect.get(value, Symbol.asyncIterator) === 'function'
  );
}

/** What a module that answers `resolveFileRef` with bytes of its own is stored as. */
export interface StoredSource {
  source: FileBytes;
  name: string;
  contentType: string;
  size?: number;
}

/** What a module served as its own Node process is told when it answers `resolveFileRef` with a source. */
const NODE_FILES_REFUSAL = 'files are served to a module built as a component in this release';

function isFileSource(value: unknown): value is ResolvedFileSource {
  if (value === null || typeof value !== 'object') return false;
  const source: unknown = Reflect.get(value, 'source');
  return source instanceof Uint8Array || (typeof source === 'object' && source !== null && (typeof Reflect.get(source, Symbol.asyncIterator) === 'function' || typeof Reflect.get(source, 'getReader') === 'function'));
}

/** An in-process `resolveFileRef` answer: a Node stream and its type. The
 *  stream is recognised by what `exposeFile` does with one (`served_files.ts`),
 *  not by its class, so this file needs no Node to load. */
function isResolvedFile(value: unknown): value is ServedFile {
  if (value === null || typeof value !== 'object') return false;
  const contentType: unknown = Reflect.get(value, 'contentType');
  const stream: unknown = Reflect.get(value, 'stream');
  return (
    typeof stream === 'object' &&
    stream !== null &&
    ['pipe', 'on', 'destroy'].every((member) => typeof Reflect.get(stream, member) === 'function') &&
    (contentType === undefined || typeof contentType === 'string')
  );
}
