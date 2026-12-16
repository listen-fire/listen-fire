// What a module may hand `fetch` as a request body in a component, beyond
// the standard's: a source read once (an async iterable) and a function that
// opens a fresh source, which is what lets a retry send the whole body again.

import type { FileBytes } from './define';

/** A body source, or a function that opens one. A function is called again for each send. */
export type RequestBodySource = FileBytes | (() => FileBytes);

export interface StreamingRequestInit extends Omit<RequestInit, 'body'> {
  body?: RequestInit['body'] | RequestBodySource;
}

// Written as a method's type so the standard `fetch` is lent as it is: a host that lends it fails a body it cannot send as it
// would on any other, and a component's `fetch` takes them.
export type StreamingFetch = {
  send(input: Parameters<typeof fetch>[0], init?: StreamingRequestInit): Promise<Response>;
}['send'];

/** Whether a body can be sent a second time: bytes, text, a function that opens a source. A source read once cannot. */
export function canBeSentAgain(body: unknown): boolean {
  if (typeof body !== 'object' || body === null) return true;
  return typeof Reflect.get(body, Symbol.asyncIterator) !== 'function' && typeof Reflect.get(body, 'getReader') !== 'function';
}

export const STREAMED_BODY_REFUSED = "this module's fetch cannot send a streamed body: define the module with defineFilesModule and build it as a component";

/** A function that opens a source, or a source read once: what only a component's fetch takes. A stream the standard fetch takes is not one. */
function isStreamedBody(body: unknown): boolean {
  if (typeof body === 'function') return true;
  if (typeof body !== 'object' || body === null) return false;
  return typeof Reflect.get(body, Symbol.asyncIterator) === 'function' && typeof Reflect.get(body, 'getReader') !== 'function';
}

/** The standard fetch, for a module that is not built as a component: a body it cannot send fails by name, before anything is sent, rather than as the platform would fail on it. */
export function fetchWithoutStreamedBodies(fetchImpl: typeof fetch): typeof fetch {
  return (input, init) => {
    if (isStreamedBody(init?.body)) return Promise.reject(new Error(STREAMED_BODY_REFUSED));
    return fetchImpl(input, init);
  };
}
