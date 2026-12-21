// How both halves reach Google: the host's fetch through the kit's retries,
// queries with every value encoded, and Google's `multipart/related` upload
// body. Nothing here is Node's.
//
// The retries are the kit's standard (`retryingFetch`): a read is sent again
// after a 429, a 5xx (not 501) or a network error; a write only after a 429 or
// a connection that was never made, since a write answered 500 may have been
// applied. A 429 or 503 waits the `Retry-After` Google states; any other wait
// is exponential with full jitter. Four tries in all, at most 20 s of waiting.
// A 401 is the token refused: the host is told, so it can sign in again.

import { CredentialRefusedError } from 'module-kit/adapter_protocol';
import type { StreamingFetch } from 'module-kit/request_body';

import { retryingFetch, type RetryFetchOptions } from 'module-kit/retry_fetch';

/** Google answered a request with a status that is not a success. A write
 *  Google refused with a 4xx changed nothing there: it says so to the host
 *  (`writeOutcome`), as the kit's `WriteNotAppliedError` does. */
export class GoogleApiError extends Error {
  readonly writeOutcome: 'not_applied' | undefined;
  /** What Google said, as `googleSaid` words it: `HTTP 403, forbidden: …`. */
  readonly said: string;
  constructor(
    message: string,
    readonly status: number,
    options: { refusedWrite?: boolean; said?: string } = {},
  ) {
    super(message);
    this.name = 'GoogleApiError';
    this.writeOutcome = options.refusedWrite === true ? 'not_applied' : undefined;
    this.said = options.said ?? `HTTP ${status}`;
  }
}

/** What Google said of a failed request, as its error answer words it
 *  (`HTTP 403, cannotDownloadAbusiveFile: …`); an answer that is not Google's
 *  error shape is given as its first 300 characters. */
export function googleSaid(status: number, text: string): string {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    parsed = undefined;
  }
  const error = typeof parsed === 'object' && parsed !== null ? Reflect.get(parsed, 'error') : undefined;
  const message = typeof error === 'object' && error !== null ? Reflect.get(error, 'message') : undefined;
  if (typeof message !== 'string') return `HTTP ${status}: ${text.slice(0, 300)}`;
  const errors: unknown = Reflect.get(error, 'errors');
  const first: unknown = Array.isArray(errors) ? errors[0] : undefined;
  const reason = typeof first === 'object' && first !== null ? Reflect.get(first, 'reason') : undefined;
  return `HTTP ${status}${typeof reason === 'string' && reason !== '' ? `, ${reason}` : ''}: ${message}`;
}

/** The host's fetch, sent again where the kit's standard says it may be; a
 *  token Google refuses throws `CredentialRefusedError`. */
export function googleFetch<F extends StreamingFetch>(fetchImpl: F, retry?: RetryFetchOptions): F;
export function googleFetch(fetchImpl: StreamingFetch, retry?: RetryFetchOptions): StreamingFetch {
  const send = retryingFetch(fetchImpl, retry);
  return async (input, init) => {
    const response = await send(input, init);
    if (response.status === 401) {
      throw new CredentialRefusedError('Google refused the access token (HTTP 401): sign in to the @lf/google-drive credential again. Signing in again forgets every grant kept for it, so grant each item again in a run (write drive-[:Grants]-> { Id: "…" }).');
    }
    return response;
  };
}

/** `?name=value&…` with every name and value through `encodeURIComponent`;
 *  an absent value is left out, and no value at all is an empty string. */
export function queryString(params: Record<string, string | number | undefined>): string {
  const pairs = Object.entries(params).flatMap(([name, value]) =>
    value === undefined ? [] : [`${encodeURIComponent(name)}=${encodeURIComponent(String(value))}`],
  );
  return pairs.length === 0 ? '' : `?${pairs.join('&')}`;
}

/** One body of parts, each with its own type, as Google's upload endpoint
 *  takes it (`uploadType=multipart`): the metadata first, then the media. The
 *  media's bytes are sent as they are. */
export function multipartRelated(parts: ReadonlyArray<{ contentType: string; body: Uint8Array | string }>): {
  contentType: string;
  bytes: Uint8Array;
} {
  const boundary = crypto.randomUUID();
  const encoder = new TextEncoder();
  const chunks: Uint8Array[] = [];
  for (const part of parts) {
    chunks.push(encoder.encode(`--${boundary}\r\ncontent-type: ${part.contentType}\r\n\r\n`));
    chunks.push(typeof part.body === 'string' ? encoder.encode(part.body) : part.body);
    chunks.push(encoder.encode('\r\n'));
  }
  chunks.push(encoder.encode(`--${boundary}--`));
  const bytes = new Uint8Array(chunks.reduce((total, chunk) => total + chunk.length, 0));
  let at = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, at);
    at += chunk.length;
  }
  return { contentType: `multipart/related; boundary=${boundary}`, bytes };
}
