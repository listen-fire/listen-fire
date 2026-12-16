// What a module may hand `fetch` as a request body in a component, beyond
// the standard's: a source read once (an async iterable) and a function that
// opens a fresh source, which is what lets a retry send the whole body again.

import type { FileBytes } from './define';

/** A body source, or a function that opens one. A function is called again for each send. */
export type RequestBodySource = FileBytes | (() => FileBytes);

export interface StreamingRequestInit extends Omit<RequestInit, 'body'> {
  body?: RequestInit['body'] | RequestBodySource;
}

export type StreamingFetch = (input: Parameters<typeof fetch>[0], init?: StreamingRequestInit) => Promise<Response>;

/**
 * `fetch` typed to take the bodies above. A component's `fetch` takes them; a
 * `fetch` that does not (the standard's, in Node) fails on them as it would on
 * any body it cannot send.
 */
export function streamingFetch(fetchImpl: typeof globalThis.fetch): StreamingFetch {
  // The standard's types do not know these bodies; the component's `fetch` does.
  return (input, init) => Reflect.apply(fetchImpl, undefined, [input, init]);
}

/** Whether a body can be sent a second time: bytes, text, a function that opens a source. A source read once cannot. */
export function canBeSentAgain(body: unknown): boolean {
  if (typeof body !== 'object' || body === null) return true;
  return typeof Reflect.get(body, Symbol.asyncIterator) !== 'function' && typeof Reflect.get(body, 'getReader') !== 'function';
}
