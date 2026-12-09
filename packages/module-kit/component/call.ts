// Which call of a component's `handle` a request belongs to. One instance
// serves overlapping calls, and once a call has waited, the component's
// runtime resumes every call from one shared loop, so the host cannot tell
// from where it is asked whose request it is. The call says so itself: a
// host that wants to know hands each call an id in the envelope's host-only
// member, and the call's `ctx.fetch` names that id on every request it sends,
// in a header the host strips before anything leaves. The id travels with
// the request, so a request is never sent as another call's.
//
// listen-fire's host lends an id only when the module test kit asks for call
// labels (otherwise each instance there has one base URL and one set of
// allowed hosts, whoever calls it, so no header is added), and then swaps the
// header for the kit's own before the request leaves.

import { headerEntries, type HeadersInput } from './web';

/** The envelope member a host lends one call through; never seen by the module. */
export const HOST_PART = 'lfHost';

/** The request header naming the call a request belongs to. */
export const CALL_HEADER = 'lf-call';

/** What a host lends one call: who it is, and its user's base URL. */
export interface HostPart {
  call: string;
  baseUrlOverride?: string;
}

/** The envelope's host part, taken out of it: the module answers the rest. */
export function takeHostPart(envelope: unknown): HostPart | undefined {
  if (typeof envelope !== 'object' || envelope === null) return undefined;
  const part: unknown = Reflect.get(envelope, HOST_PART);
  Reflect.deleteProperty(envelope, HOST_PART);
  if (typeof part !== 'object' || part === null) return undefined;
  const call: unknown = Reflect.get(part, 'call');
  const baseUrlOverride: unknown = Reflect.get(part, 'baseUrlOverride');
  if (typeof call !== 'string') return undefined;
  return { call, ...(typeof baseUrlOverride === 'string' ? { baseUrlOverride } : {}) };
}

/** `fetch` whose every request names `call`. */
export function fetchAs(call: string, fetch: typeof globalThis.fetch): typeof globalThis.fetch {
  return (input, init = {}) => {
    const headers: HeadersInput | undefined = init.headers;
    return fetch(input, { ...init, headers: [...headerEntries(headers).filter(([name]) => name.toLowerCase() !== CALL_HEADER), [CALL_HEADER, call]] });
  };
}
