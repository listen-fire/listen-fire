// What a failure says about a media download. Meta's media link is signed in its
// query, the access token travels in a header the kit never names, and both can
// come back inside an error's text or a cause's. A masker rewrites every text a
// failure holds (its message, the message of each cause) and the retry lines
// logged on the way, so neither the token nor the link reaches a reader.

import { RetriesExhaustedError } from 'module-kit/retry_fetch';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

export type Masker = (text: string) => string;

/** A masker that takes out the access token and every address given: an address is written as its host alone, and its path and query are dropped wherever they stand (the kit names a request by its path). */
export function maskerFor(options: { token: string; links?: readonly URL[] }): Masker {
  const { token, links = [] } = options;
  return (text) => {
    let clean = token === '' ? text : text.split(token).join('[token]').split(encodeURIComponent(token)).join('[token]');
    for (const link of links) {
      clean = clean.split(link.href).join(`${link.origin}/[media link]`);
      const tail = `${link.pathname}${link.search}`;
      if (tail.length > 1) clean = clean.split(tail).join('/[media link]');
      if (link.search.length > 1) clean = clean.split(link.search).join('?[media link]');
      if (link.pathname.length > 1) clean = clean.split(link.pathname).join('/[media link]');
    }
    return clean;
  };
}

function textOf(value: unknown): string {
  try {
    return JSON.stringify(value) ?? String(value);
  } catch {
    return String(value);
  }
}

/** The same error with every text under it masked. A loop back to an error already on the way ends the chain; a cause that is not an error becomes its masked text. */
export function maskedError(error: unknown, mask: Masker, onTheWay: ReadonlySet<Error> = new Set()): unknown {
  if (!(error instanceof Error)) return error;
  const next = new Set(onTheWay).add(error);
  const cause = maskedCause(error.cause, mask, next);
  const message = mask(error.message);
  if (message === error.message && cause === error.cause) return error;
  const kept = cause === undefined ? undefined : { cause };
  const rebuilt = rebuiltWith(error, message, kept);
  rebuilt.name = error.name;
  const code: unknown = Reflect.get(error, 'code');
  if (typeof code === 'string') Object.assign(rebuilt, { code });
  return rebuilt;
}

function rebuiltWith(error: Error, message: string, kept: { cause: unknown } | undefined): Error {
  if (error instanceof WriteMayHaveAppliedError) return new WriteMayHaveAppliedError(message, { ...kept, ...(error.status === undefined ? {} : { status: error.status }) });
  if (error instanceof WriteNotAppliedError) return new WriteNotAppliedError(message, { ...kept, ...(error.status === undefined ? {} : { status: error.status }) });
  if (error instanceof RetriesExhaustedError) return new RetriesExhaustedError(message, { ...error.details, cause: kept?.cause });
  return new Error(message, kept);
}

function maskedCause(cause: unknown, mask: Masker, onTheWay: ReadonlySet<Error>): unknown {
  if (cause === undefined || cause === null) return cause;
  if (cause instanceof Error) return onTheWay.has(cause) ? undefined : maskedError(cause, mask, onTheWay);
  if (typeof cause === 'string') return mask(cause);
  return mask(textOf(cause));
}

/** The chunks of `body`, with a failure of the body (a connection cut midway) masked as it passes. */
export async function* maskedFailure(body: AsyncIterable<Uint8Array>, mask: Masker): AsyncGenerator<Uint8Array> {
  try {
    for await (const chunk of body) yield chunk;
  } catch (error) {
    throw maskedError(error, mask);
  }
}
