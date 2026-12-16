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
