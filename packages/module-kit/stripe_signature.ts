// Stripe's webhook signature, checked once for every module that takes
// Stripe's deliveries (`@lf/webhook`'s `stripe` scheme, `@lf/stripe`).
//
// The `Stripe-Signature` header is `t=<unix seconds>,v1=<hex>[,v1=<hex>…]`:
// each `v1` a hex HMAC-SHA256 of `<t>.<body>` keyed by the endpoint's whole
// signing secret (`whsec_…`). Stripe sends one `v1` per live secret while one
// is being rolled, so any match is enough. A `t` older than the tolerance is
// refused, so a captured delivery cannot be replayed later.

import { fromHex, hmacSha256, sameBytes, toHex, utf8 } from './hashing';

export const STRIPE_SIGNATURE_HEADER = 'stripe-signature';
/** Stripe's own default tolerance. */
export const STRIPE_TOLERANCE_SECONDS = 5 * 60;

/** What the check reads of a request: its headers and the exact bytes. A component has no `Buffer`, so the bytes are a `Uint8Array`. */
export interface SignedBytes {
  header(name: string): string | undefined;
  bytes: Uint8Array;
}

/** What a signature check reads of a request in Node, where the bytes are a `Buffer`. */
export interface SignedRequest extends SignedBytes {
  bytes: Buffer;
}

export type SignatureVerdict = { ok: true } | { ok: false; reason: string };

const REFUSED = (reason: string): SignatureVerdict => ({ ok: false, reason });

function hmac(secret: string, data: Uint8Array): Uint8Array {
  return hmacSha256(utf8(secret), data);
}

function concat(first: Uint8Array, second: Uint8Array): Uint8Array {
  const out = new Uint8Array(first.length + second.length);
  out.set(first);
  out.set(second, first.length);
  return out;
}

/** The bytes a `v1` value spells, or none (which matches nothing) when it is not hex. A value of odd length
 *  is read up to its last full pair, as the check always has: a signature with one more hex digit than the
 *  real one still matches. */
function presentedBytes(signature: string): Uint8Array {
  if (!/^[0-9a-f]+$/i.test(signature)) return new Uint8Array(0);
  return fromHex(signature.slice(0, signature.length - (signature.length % 2))) ?? new Uint8Array(0);
}

/** One request against an endpoint's signing secret, at `nowSeconds`. */
export function verifyStripeSignature(
  request: SignedBytes,
  options: { secret: string; nowSeconds: number; toleranceSeconds?: number },
): SignatureVerdict {
  // A signature made with no key is one anyone can make, so there is nothing to check it against.
  if (options.secret.trim() === '') return REFUSED('there is no signing secret to check the signature against');
  const tolerance = options.toleranceSeconds ?? STRIPE_TOLERANCE_SECONDS;
  const header = request.header(STRIPE_SIGNATURE_HEADER);
  if (header === undefined || header.trim() === '') return REFUSED(`no ${STRIPE_SIGNATURE_HEADER} header`);
  const parts = header.split(',').map((part) => {
    const [key, value] = part.trim().split('=', 2);
    return { key, value };
  });
  const timestamp = parts.find((part) => part.key === 't')?.value;
  const signatures = parts.flatMap((part) => (part.key === 'v1' && part.value !== undefined ? [part.value] : []));
  if (timestamp === undefined || !/^\d+$/.test(timestamp) || signatures.length === 0) return REFUSED(`the ${STRIPE_SIGNATURE_HEADER} header has no t= and v1=`);
  const expected = hmac(options.secret, concat(utf8(`${timestamp}.`), request.bytes));
  const matches = (signature: string) => {
    return sameBytes(expected, presentedBytes(signature));
  };
  if (!signatures.some(matches)) return REFUSED('the signature does not match the secret');
  if (options.nowSeconds - Number(timestamp) > tolerance) return REFUSED(`the signature is older than ${tolerance} seconds`);
  return { ok: true };
}

/** Stripe's header for `body` at `timestamp`: what a test (or a sender) signs with. */
export function stripeSignature(secret: string, body: string, timestamp: number): string {
  return `t=${timestamp},v1=${toHex(hmac(secret, utf8(`${timestamp}.${body}`)))}`;
}
