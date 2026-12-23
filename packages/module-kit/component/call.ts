// Which call of a component's `handle` a request belongs to. One instance
// serves overlapping calls, and once a call has waited, the component's
// runtime resumes every call from one shared loop, so the host cannot tell
// from where it is asked whose request it is. The call says so itself: a
// host that wants to know hands each call an id in the envelope's host-only
// member, and the call's `ctx.fetch` names that id on every request it sends,
// in a header the host strips before anything leaves. The id travels with
// the request, so a request is never sent as another call's.
//
// listen-fire's host hands every call its id (an adapter's, a plugin's and a role's) and takes the header off
// every request before it leaves. Only where the module test kit asks for call labels does it also swap in
// the kit's own header.

import type { StreamingFetch } from '../request_body';
import { headerEntries, type HeadersInput } from './web';

/** The envelope member a host lends one call through; never seen by the module. */
export const HOST_PART = 'lfHost';

/** The request header naming the call a request belongs to. */
export const CALL_HEADER = 'lf-call';

/** The member of a model ask (`lf:module/host-models`) naming the call it is made for, as `CALL_HEADER` names a
 *  request's: a host takes it out before the ask goes on, and refuses an ask of a call that has ended. */
export const CALL_MEMBER = 'lfCall';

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
export function fetchAs(call: string, fetch: StreamingFetch): StreamingFetch {
  return (input, init = {}) => {
    const headers: HeadersInput | undefined = init.headers;
    return fetch(input, { ...init, headers: [...headerEntries(headers).filter(([name]) => name.toLowerCase() !== CALL_HEADER), [CALL_HEADER, call]] });
  };
}

/** What one call is lent, from its envelope: the host part taken out of it, so the module answers the
 *  rest. A host that lends one makes `fetch` the call's own (naming it on every request) and gives the
 *  call's base URL; a host that lends none leaves `fetch` as it is, and the base URL is what
 *  `unlentBaseUrl` answers, if it is given. `call` is the id the host lent, if it lent one. */
export function lentToCall(
  envelope: unknown,
  options: { fetch: StreamingFetch; unlentBaseUrl?: () => string | undefined },
): { fetch: StreamingFetch; baseUrlOverride?: string; call?: string } {
  const part = takeHostPart(envelope);
  const baseUrlOverride = part !== undefined ? part.baseUrlOverride : options.unlentBaseUrl?.();
  const fetch = part === undefined ? options.fetch : fetchAs(part.call, options.fetch);
  return { fetch, ...(baseUrlOverride !== undefined ? { baseUrlOverride } : {}), ...(part !== undefined ? { call: part.call } : {}) };
}
