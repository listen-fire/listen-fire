// A module that checks its own inbound requests (`inbound: { providerKey,
// scheme: 'module' }`) writes one function, `checkInbound`, on the methods
// its `create` returns. The host hands it each request at the module's door
// as it arrived — method, path, query, headers and the exact bytes — and
// sends whatever it answers: the events and arrivals (accepted), a refusal,
// or a reply (a provider's handshake). Same function in process and over the
// wire.
//
//   create: (ctx) => ({
//     ...adapter,
//     async checkInbound(input) {
//       const request = inboundRequest(input);
//       if (!request.secret || !sameSignature(request, request.secret)) return refused();
//       return accepted(eventsOf(request.json()));
//     },
//   })

import type { Arrival, WireCheckInboundInputShape } from 'engine-contracts';
import type { DiscriminableEvent, InboundCheck } from 'engine-contracts/adapter';

import { hmacSha256, sameBytes, toHex, utf8 } from './hashing';

/** One inbound request, read. */
export interface InboundRequest {
  /** Upper case: `POST`, `GET`. */
  method: string;
  path: string;
  /** The query's pairs, decoded; a repeated key keeps its first value. */
  query: Readonly<Record<string, string>>;
  /** Lower-case names. */
  header(name: string): string | undefined;
  /** The exact bytes that arrived: what a signature is computed over. */
  bytes: Buffer;
  text(): string;
  /** The body as JSON; undefined when it is not JSON. */
  json(): unknown;
  /** The body as an `application/x-www-form-urlencoded` form. */
  form(): Readonly<Record<string, string>>;
  /** The key the subscription holds, when it holds a usable one. A module
   *  that verifies with it refuses when it is absent. */
  secret: string | undefined;
  /** What the previous accepted request returned as `checkpoint`. */
  checkpoint: unknown;
  /** The host is re-running a request it kept itself (adapter protocol 2.6),
   *  so a module that verifies its requests skips the signature and the
   *  timestamp window: the request is the host's own capture, and its
   *  signed time is long past. True only when the host's call says so. */
  replayed: boolean;
}

function pairs(text: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [key, value] of new URLSearchParams(text)) {
    if (!(key in out)) out[key] = value;
  }
  return out;
}

/** The request `checkInbound` was handed, read. */
export function inboundRequest(input: WireCheckInboundInputShape): InboundRequest {
  const { request } = input;
  const bytes = Buffer.from(request.body, 'base64');
  const headers = new Map(Object.entries(request.headers).map(([name, value]) => [name.toLowerCase(), value]));
  return {
    method: request.method.toUpperCase(),
    path: request.path,
    query: pairs(request.query),
    header: (name) => headers.get(name.toLowerCase()),
    bytes,
    text: () => bytes.toString('utf-8'),
    json: () => {
      try {
        return JSON.parse(bytes.toString('utf-8'));
      } catch {
        return undefined;
      }
    },
    form: () => pairs(bytes.toString('utf-8')),
    secret: input.secret !== undefined && input.secret.trim() !== '' ? input.secret : undefined,
    checkpoint: input.checkpoint,
    replayed: input.replayed === true,
  };
}

/** From the provider: its events, and what it says landed on listenable
 *  edges (`arrivals`, adapter protocol 2.5; from 2.6 one on a root edge names
 *  no key, and one may carry its parents, `about`, `notFor`, `takenApplied`
 *  and `occurredAt`). */
export function accepted(
  events: DiscriminableEvent[],
  more: {
    arrivals?: Arrival[];
    checkpoint?: unknown;
    deliveryId?: string;
    /** What the door answers once it kept the delivery, instead of its own ack. */
    reply?: { status: number } & ({ text: string } | { html: string } | { json: unknown });
  } = {},
): InboundCheck {
  return { outcome: 'accepted', events, ...more };
}

/** Not from the provider. `status` (a 4xx) when the provider must not retry
 *  on 401 (Mailgun retries what it reads as transient). */
export function refused(status?: number): InboundCheck {
  return { outcome: 'refused', ...(status !== undefined ? { status } : {}) };
}

/** Answer exactly this, run nothing: a handshake, or a page (`html`). */
export function reply(status: number, body: { text: string } | { html: string } | { json: unknown } | Record<string, never> = {}): InboundCheck {
  return { outcome: 'reply', status, ...body };
}

function bytesOf(value: string | Uint8Array): Uint8Array {
  return typeof value === 'string' ? utf8(value) : value;
}

/** Hex HMAC-SHA256 of `data`, keyed by `key`; text is read as UTF-8. */
export function hmacSha256Hex(key: string | Uint8Array, data: string | Uint8Array): string {
  return toHex(hmacSha256(bytesOf(key), bytesOf(data)));
}

/** Two texts compared by their UTF-8 bytes, reading every byte when the lengths are equal (`sameBytes`); unequal lengths are unequal. */
export function sameText(expected: string, presented: string): boolean {
  return sameBytes(utf8(expected), utf8(presented));
}
