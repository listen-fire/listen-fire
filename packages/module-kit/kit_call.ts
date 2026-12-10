// The module test kit's label of a module call. Under the kit, listen-fire
// names the call each request to a served module is for, in a header; the
// server keeps that label for the length of the call and puts it on every
// request the call sends to the vendor, through `ctx.fetch` and through the
// global `fetch`, so the kit can tell which call sent what. Without the
// header nothing here runs: the global `fetch` is replaced only once a
// labelled call has arrived, and a call with no label is answered with
// exactly the fetch it always was.

import { AsyncLocalStorage } from 'node:async_hooks';

import type { IncomingHttpHeaders } from 'node:http';

/** The request header naming the call, as `<number> <method>` (`17 createRecord`). */
export const KIT_CALL_HEADER = 'x-listen-fire-kit-call';

const running = new AsyncLocalStorage<string>();
let globalFetchLabelled = false;

/** The label a request to the server carries, if any. */
export function kitCallLabel(headers: IncomingHttpHeaders): string | undefined {
  const value = headers[KIT_CALL_HEADER];
  const label = Array.isArray(value) ? value[0] : value;
  return label === undefined || label === '' ? undefined : label;
}

/** `fetch` whose every request, made while a labelled call runs, carries that call's label. */
export function labelledFetch(fetchImpl: typeof fetch): typeof fetch {
  return (input, init) => {
    const label = running.getStore();
    if (label === undefined) return fetchImpl(input, init);
    const headers = new Headers(init?.headers ?? (input instanceof Request ? input.headers : undefined));
    headers.set(KIT_CALL_HEADER, label);
    return fetchImpl(input, { ...init, headers });
  };
}

/** Run one call: with a label, everything it sends carries it; without one, `call` runs as it is. */
export function underKitCall<T>(label: string | undefined, call: () => Promise<T>): Promise<T> {
  if (label === undefined) return call();
  if (!globalFetchLabelled) {
    globalFetchLabelled = true;
    globalThis.fetch = labelledFetch(globalThis.fetch);
  }
  return running.run(label, call);
}
