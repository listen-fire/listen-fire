// What a failure says about a file's bytes. Slack's private link and its upload
// address carry a secret in their path or query, the bot token travels in a
// header the kit never names, and each can come back inside an error's text or
// a cause's. A masker rewrites every text a failure holds (its message, the
// message of each cause, the details of a spent retry) and the retry lines
// logged on the way, so neither the token nor an address reaches a reader.

import { RetriesExhaustedError } from 'module-kit/retry_fetch';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

export type Masker = (text: string) => string;

/** A text as it can stand inside another: as is, percent encoded (once and twice), and with its slashes escaped as a JSON text may write them. */
function writtenForms(text: string): string[] {
  const forms = [text, encodeURIComponent(text), encodeURI(text), encodeURIComponent(encodeURIComponent(text)), text.split('/').join('\\/')];
  return [...new Set(forms)].filter((form) => form !== '');
}

function without(text: string, needle: string, replacement: string): string {
  return writtenForms(needle).reduce((clean, form) => clean.split(form).join(replacement), text);
}

/** A masker that takes out the bot token and every address given, in each of the forms another text may hold them in: an address is written as its host alone, and its path and query are dropped wherever they stand (the kit names a request by its path). */
export function maskerFor(options: { token: string; links?: readonly URL[] }): Masker {
  const { token, links = [] } = options;
  return (text) => {
    let clean = token === '' ? text : without(text, token, '[token]');
    for (const link of links) {
      clean = without(clean, link.href, `${link.origin}/[file link]`);
      const tail = `${link.pathname}${link.search}`;
      if (tail.length > 1) clean = without(clean, tail, '/[file link]');
      if (link.search.length > 1) clean = without(clean, link.search, '?[file link]');
      if (link.pathname.length > 1) clean = without(clean, link.pathname, '/[file link]');
    }
    return clean;
  };
}

/** Every string inside a value, masked, through objects and arrays; a loop back to a value on the way is cut. */
function maskedDeep(value: unknown, mask: Masker, onTheWay: ReadonlySet<object> = new Set()): unknown {
  if (typeof value === 'string') return mask(value);
  if (typeof value !== 'object' || value === null || onTheWay.has(value)) return typeof value === 'object' && value !== null ? undefined : value;
  const next = new Set(onTheWay).add(value);
  if (value instanceof Error) return maskedError(value, mask);
  if (Array.isArray(value)) return value.map((item: unknown) => maskedDeep(item, mask, next));
  return Object.fromEntries(Object.entries(value).map(([key, item]) => [mask(key), maskedDeep(item, mask, next)]));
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
  const detailsChanged = error instanceof RetriesExhaustedError && textOf(maskedDetails(error.details, mask)) !== textOf(withoutCause(error.details));
  if (message === error.message && cause === error.cause && !detailsChanged) return error;
  const kept = cause === undefined ? undefined : { cause };
  const rebuilt = rebuiltWith(error, message, { kept, mask });
  rebuilt.name = error.name;
  const code: unknown = Reflect.get(error, 'code');
  if (typeof code === 'string') Object.assign(rebuilt, { code });
  return rebuilt;
}

function withoutCause(details: RetriesExhaustedError['details']): Omit<RetriesExhaustedError['details'], 'cause'> {
  const { cause: _cause, ...rest } = details;
  return rest;
}

/** The facts a spent retry keeps, with every string in them masked; its cause is masked by the chain and put back by the caller. */
function maskedDetails(details: RetriesExhaustedError['details'], mask: Masker): Omit<RetriesExhaustedError['details'], 'cause'> {
  const { status, attempts, waitedMs, ...others } = withoutCause(details);
  const extra = maskedDeep(others, mask);
  return { ...(status === undefined ? {} : { status }), attempts, waitedMs, ...(typeof extra === 'object' && extra !== null ? extra : {}) };
}

function rebuiltWith(error: Error, message: string, options: { kept: { cause: unknown } | undefined; mask: Masker }): Error {
  const { kept } = options;
  if (error instanceof WriteMayHaveAppliedError) return new WriteMayHaveAppliedError(message, { ...kept, ...(error.status === undefined ? {} : { status: error.status }) });
  if (error instanceof WriteNotAppliedError) return new WriteNotAppliedError(message, { ...kept, ...(error.status === undefined ? {} : { status: error.status }) });
  if (error instanceof RetriesExhaustedError) return new RetriesExhaustedError(message, { ...maskedDetails(error.details, options.mask), cause: kept?.cause });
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
