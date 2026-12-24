// Wire protocol client — the dependency-light RPC layer the Phase 4
// `RemoteAdapter` forwards every method through. Uses the global `fetch`.
//
// Transport faults (non-2xx) raise a retryable `RemoteTransportError`;
// application-level failures (`ok:false`) raise a typed `RemoteProtocolError`
// carrying the server's structured error. Both `ok:true` and `ok:false` arrive
// as HTTP 200 — see `3_model.md` "Envelope".

import { Agent } from 'undici';
import { z } from 'zod';
import { ADAPTER_TEAM_HEADER, PROTOCOL_VERSION, RpcResponse, writeRefusalOf } from 'engine-contracts';
import { stepCallBudget } from 'module-runtime/step_call';
import { namedWaitOrLeastMs } from 'module-runtime/vendor_wait';
import { reportRunCost } from '../../../lib/run_spend';

import type { RpcErrorShape, WireCredentialShape, WireCredentialUpdateShape } from 'engine-contracts';

export { ADAPTER_TEAM_HEADER };


/**
 * A protocol response that didn't match the schema for its method — the
 * adapter returned the wrong shape (e.g. a bare array where an object was
 * expected, or a missing `{ ok, result }` envelope). Carries the method and
 * adapter so the author sees *what* they returned and *what was expected*,
 * instead of a naked Zod dump. Not retryable — the shape won't fix itself.
 */
export class RemoteResponseShapeError extends Error {
  constructor(
    readonly method: string,
    readonly adapter: string,
    readonly received: unknown,
    readonly zodError: z.ZodError,
  ) {
    super(
      `Remote adapter "${adapter}" returned an unexpected shape from "${method}": ` +
        `${describeReceived(received)}. ${describeZodError(zodError)}`,
    );
    this.name = 'RemoteResponseShapeError';
  }
}

function describeReceived(value: unknown): string {
  if (Array.isArray(value)) {
    return `received an array (${value.length} item${value.length === 1 ? '' : 's'})`;
  }
  if (value === null) return 'received null';
  if (typeof value === 'object') {
    return `received an object with keys [${Object.keys(value).join(', ')}]`;
  }
  return `received ${typeof value}`;
}

function describeZodError(error: z.ZodError): string {
  const issue = error.issues[0];
  if (!issue) return 'the shape did not match the protocol schema';
  const path = issue.path.length > 0 ? issue.path.join('.') : '(root)';
  return `${issue.message} at ${path}`;
}

/**
 * Validate a protocol value against its schema, raising a method-scoped
 * `RemoteResponseShapeError` on mismatch. Used for both the response envelope
 * and each method's result, so a non-conformant adapter fails with an
 * actionable message rather than a bare "expected object, received array".
 */
export function parseWireResult<S extends z.ZodType>(
  schema: S,
  raw: unknown,
  context: { method: string; adapter: string },
): z.infer<S> {
  const parsed = schema.safeParse(raw);
  if (!parsed.success) {
    throw new RemoteResponseShapeError(context.method, context.adapter, raw, parsed.error);
  }
  return parsed.data;
}

export class RemoteTransportError extends Error {
  readonly retryable = true;
  constructor(
    readonly status: number,
    readonly method: string,
  ) {
    super(`Remote adapter transport error (HTTP ${status}) for method "${method}"`);
    this.name = 'RemoteTransportError';
  }
}

export class RemoteProtocolError extends Error {
  constructor(
    readonly error: RpcErrorShape,
    readonly method: string,
  ) {
    const refusal = writeRefusalOf(error.refusal, error.message);
    super(`Remote adapter error for method "${method}": ${error.code}${refusal === undefined ? '' : ` (${refusal.kind})`} — ${error.message}`);
    this.name = 'RemoteProtocolError';
  }
}

export type AuthStrategy = { kind: 'bearer' } | { kind: 'shared_secret'; header?: string };

const DEFAULT_SHARED_SECRET_HEADER = 'x-listen-fire-adapter-secret';

export function authHeader(strategy: AuthStrategy, secret: string): Record<string, string> {
  switch (strategy.kind) {
    case 'bearer':
      return { Authorization: `Bearer ${secret}` };
    case 'shared_secret':
      return { [strategy.header ?? DEFAULT_SHARED_SECRET_HEADER]: secret };
  }
}

/** How long one call to a module may take when its adapter names no `callDeadlineMs`: listen-fire's own
 *  (`crates/lf/src/module_hosts.rs` `DEFAULT_CALL_TIMEOUT`), high, since a call may wait on a slow provider or a model. */
export const DEFAULT_CALL_DEADLINE_MS = 600_000;
/** The longest a Node timer waits. */
const MAX_CALL_DEADLINE_MS = 2_147_483_647;

/** The call deadline an adapter's config names, or the default; anything but a whole number of milliseconds a timer can wait is refused by name. */
export function callDeadlineOf(callDeadlineMs: number | undefined): number {
  if (callDeadlineMs === undefined) return DEFAULT_CALL_DEADLINE_MS;
  if (!(Number.isInteger(callDeadlineMs) && callDeadlineMs >= 1 && callDeadlineMs <= MAX_CALL_DEADLINE_MS)) {
    throw new Error(`callDeadlineMs must be a whole number of milliseconds from 1 to ${MAX_CALL_DEADLINE_MS}; this is ${String(callDeadlineMs)}`);
  }
  return callDeadlineMs;
}

// fetch's own dispatcher ends a call whose headers or body have not come in 300 seconds, whatever the caller
// allows; with those limits off, the call's signal is its one limit.
let wireAgent: Agent | undefined;
function wireDispatcher(): Agent {
  wireAgent ??= new Agent({ headersTimeout: 0, bodyTimeout: 0 });
  return wireAgent;
}

// Node's fetch reads `dispatcher`, which the DOM RequestInit does not name and whose type in Node's types (undici-types)
// is not the type of the `undici` Agent: the intersection is accepted as a RequestInit under either set of types.
function withWireDispatcher(init: RequestInit): RequestInit & { dispatcher: Agent } {
  return Object.assign(init, { dispatcher: wireDispatcher() });
}

/** A call past its deadline fails as one that could not be reached does, in listen-fire's words (`crates/lf/src/protocol.rs` `not_answered_within`). */
function notAnsweredWithin(call: { baseUrl: string; method: string; deadlineMs: number }, cause: unknown): TypeError {
  return new TypeError(`Remote adapter at ${call.baseUrl} did not answer "${call.method}" within ${call.deadlineMs / 1000}s (callDeadlineMs allows longer)`, { cause });
}

/** A call fetch itself failed (nothing answered, or the connection ended before the answer did), in listen-fire's
 *  words (`crates/lf/src/protocol.rs` `RpcError::Unreachable`), with what failed beneath fetch's own "fetch failed". */
function notReached(call: { baseUrl: string; method: string }, cause: unknown): unknown {
  // fetch's errors are made in Node's own realm, which a jest VM's `TypeError` is not: read by name, not by prototype.
  const messageOf = (value: unknown): string | undefined => (value !== null && typeof value === 'object' && typeof Reflect.get(value, 'message') === 'string' ? Reflect.get(value, 'message') : undefined);
  const said = messageOf(cause);
  if (said === undefined || (cause !== null && typeof cause === 'object' && Reflect.get(cause, 'name') !== 'TypeError')) return cause;
  const why = messageOf(cause !== null && typeof cause === 'object' ? Reflect.get(cause, 'cause') : undefined) ?? said;
  return new TypeError(`Remote adapter at ${call.baseUrl} could not be reached for method "${call.method}": ${why}`, { cause });
}

export async function postRpc(opts: {
  baseUrl: string;
  auth: Record<string, string>;
  /** The team whose install is calling, sent as `x-listen-fire-team`: the
   *  host's own tenant identifier, opaque here. */
  teamId: string;
  method: string;
  cacheScopeId: string;
  params: unknown;
  /** The install's settings, sent as the request's `settings` when any is given. */
  settings?: Readonly<Record<string, string>>;
  /** The install's credential, for a module that declares it. */
  credential?: WireCredentialShape;
  /** Called with the response's `credentialUpdate`, on a failed response
   *  too, before the result is returned or the failure thrown: a rotated
   *  refresh token must be stored either way. */
  onCredentialUpdate?: (update: WireCredentialUpdateShape) => Promise<void>;
  /** Called with the response's `retryAfter` as the wait it names
   *  (`namedWaitOrLeastMs`), on a failed response too: the provider asked for
   *  no call for that long. */
  onThrottle?: (waitMs: number) => Promise<void>;
  /** How long the call, its answer read whole, may take (`callDeadlineOf`). Default `DEFAULT_CALL_DEADLINE_MS`. */
  deadlineMs?: number;
}): Promise<unknown> {
  // A step's call carries what the run may still spend, as listen-fire's host sends it: the module hands it on with its model asks.
  const budget = stepCallBudget();
  const deadlineMs = opts.deadlineMs ?? DEFAULT_CALL_DEADLINE_MS;
  const signal = AbortSignal.timeout(deadlineMs);
  const pastDeadline = (cause: unknown): unknown =>
    signal.aborted ? notAnsweredWithin({ baseUrl: opts.baseUrl, method: opts.method, deadlineMs }, cause) : notReached({ baseUrl: opts.baseUrl, method: opts.method }, cause);
  const init: RequestInit = {
    method: 'POST',
    headers: { 'content-type': 'application/json', [ADAPTER_TEAM_HEADER]: opts.teamId, ...opts.auth },
    body: JSON.stringify({
      protocolVersion: PROTOCOL_VERSION,
      method: opts.method,
      cacheScopeId: opts.cacheScopeId,
      params: opts.params,
      ...(opts.settings !== undefined && Object.keys(opts.settings).length > 0 ? { settings: opts.settings } : {}),
      ...(opts.credential !== undefined ? { credential: opts.credential } : {}),
      ...(budget !== undefined ? { budget } : {}),
    }),
    signal,
  };
  let text: string;
  try {
    const res = await fetch(opts.baseUrl, withWireDispatcher(init));
    if (!res.ok) throw new RemoteTransportError(res.status, opts.method);
    text = await res.text();
  } catch (failed) {
    throw failed instanceof RemoteTransportError ? failed : pastDeadline(failed);
  }

  // Parsed here rather than by `res.json()`: its objects are made by fetch's
  // own realm, and a caller that tells a file descriptor by its prototype
  // (`fileDescriptorOf`) must see this realm's plain objects (a jest VM is
  // another realm than Node's fetch).
  const body = parseWireResult(RpcResponse, JSON.parse(text), {
    method: opts.method,
    adapter: opts.baseUrl,
  });
  if (body.credentialUpdate !== undefined && opts.onCredentialUpdate !== undefined) {
    await opts.onCredentialUpdate(body.credentialUpdate);
  }
  if (opts.onThrottle !== undefined) {
    const asked = namedWaitOrLeastMs({ seconds: body.retryAfter }, { where: `${opts.baseUrl}: retryAfter` });
    if (asked !== undefined) await opts.onThrottle(asked);
  }
  // What the module spent on paid services is the run's, whether or not the
  // call then failed: charged to the call being served, so the run's cost
  // cap counts it.
  for (const line of body.cost ?? []) reportRunCost({ source: { kind: 'adapter', name: line.label }, microdollars: line.microdollars });
  if (!body.ok) throw new RemoteProtocolError(body.error, opts.method);
  return body.result;
}
