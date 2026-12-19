// The limits door, asked by `ctx.fetch` so a module author never thinks of
// it: before each request to the provider the module asks the host "may I
// call now?", waits as long as the host says, releases the permit once the
// answer is in, and reports a 429 (with its Retry-After), or a 503 that carries one, as a throttle. One
// call to the module can become several provider requests and retries; each
// is counted (`onRequest`, for the answer's `requests`), and the module never sees a counter. A host that hands no door
// on the call (a platform loading the module in process, an embedder, a host
// that counts the call itself) leaves `ctx.fetch` as it is.
//
// A module opts in with `hostLimits: true` in its definition, only if every
// provider request goes through `ctx.fetch`. A request made with the global
// `fetch` or another client never asks the door, and the host (told the
// module counts for itself) would not count it either. Without the
// declaration the host counts each call once.

import { HostLimitGrant, type HostLimitRequestShape, type WireHostLimitsDoorShape } from 'engine-contracts';
import { vendorWaitMs } from 'module-runtime/vendor_wait';

/** How long a 429 without a usable Retry-After quiets the provider. */
export const DEFAULT_THROTTLE_MS = 1000;

export interface LimitedFetchOptions {
  /** Default: `setTimeout`. */
  sleep?: (ms: number) => Promise<void>;
  /** Default: `Date.now`, for an HTTP-date Retry-After (`vendorWaitMs`). */
  now?: () => number;
  /** Called once for each request sent to the provider, a retry included. A
   *  call that hands no door is counted too: the count is the host's, whether
   *  or not the module declares `hostLimits`. */
  onRequest?: () => void;
}

/** `fetch` asking `door` before each request; `fetch` itself without one. */
export function limitedFetch(fetchImpl: typeof fetch, door: WireHostLimitsDoorShape | undefined, options: LimitedFetchOptions = {}): typeof fetch {
  const { onRequest } = options;
  if (door === undefined) {
    if (onRequest === undefined) return fetchImpl;
    return (input, init) => {
      onRequest();
      return fetchImpl(input, init);
    };
  }
  const sleep = options.sleep ?? ((ms: number) => new Promise<void>((done) => setTimeout(done, ms)));
  const now = options.now ?? Date.now;
  const doorOrigin = new URL(door.url).origin;
  const ask = async (question: HostLimitRequestShape): Promise<unknown> => {
    const response = await fetchImpl(door.url, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${door.ticket}` },
      body: JSON.stringify(question),
    });
    if (!response.ok) throw new Error(`the host's limits door answered ${response.status}: ${await response.text()}`);
    return response.json();
  };
  const acquire = async (): Promise<string> => {
    for (;;) {
      const grant = HostLimitGrant.parse(await ask({ op: 'acquire' }));
      if (grant.outcome === 'granted') return grant.permit;
      await sleep(grant.retryAfterMs);
    }
  };
  return async (input, init) => {
    // The host's own doors and files are not the provider.
    if (new URL(requestUrl(input)).origin === doorOrigin) return fetchImpl(input, init);
    const permit = await acquire();
    onRequest?.();
    try {
      const response = await fetchImpl(input, init);
      // Before the release, so a request waiting on this permit sees the quiet.
      // A 503 is a throttle only when it says for how long.
      const asked = vendorWaitMs(response, now());
      if (response.status === 429 || (response.status === 503 && asked !== undefined)) {
        await ask({ op: 'throttle', retryAfterMs: asked ?? DEFAULT_THROTTLE_MS });
      }
      return response;
    } finally {
      // A permit left held is freed by the host when the call answers.
      await ask({ op: 'release', permit }).catch(() => undefined);
    }
  };
}

function requestUrl(input: Parameters<typeof fetch>[0]): string {
  if (typeof input === 'string') return input;
  return input instanceof URL ? input.href : input.url;
}
