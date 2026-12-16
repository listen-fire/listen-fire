// A Slack file's bytes, as the body Slack sends and the body it is sent. Nothing
// here holds a file: a download answers the response body, which the kit stores
// through the host as it arrives, and an upload sends a source that is opened
// again for each attempt.
//
// A download is `files.info`, then the private link with the bot token as a
// Bearer header. The token goes only over https to `files.slack.com`, or to the
// exact origin of the API base URL in use (a user's own base URL, a fake),
// checked on the parsed link before any request is made. A component's fetch
// follows no redirect, and neither does this: a redirect from the link is
// refused by name, since the token would go with it. Slack answers a link it
// will not serve with an HTML page and status 200, so the answer is checked
// against the size and type `files.info` states.
//
// An upload is `files.getUploadURLExternal`, one POST of the bytes to the
// address it gives, then `files.completeUploadExternal`. The address is data
// from Slack: it is used only on the same two origins, and the POST carries no
// Authorization header.
//
// The token and the addresses are left out of every text a failure carries
// (its message, its causes, the retry lines logged); an address's host stays.

import type { FileRef } from 'movement-engine/public/adapter';
import type { FileBytes, ModuleLog, ResolvedFileSource } from 'module-kit/define';
import { declaredRequests, isPolicyRefusal, retryingFetch } from 'module-kit/retry_fetch';
import type { StreamingFetch } from 'module-kit/request_body';
import { WriteNotAppliedError } from 'module-kit/write_outcome';

import type { SlackAPIClient } from './api_client';
import packageJson from './package.json';
import { maskedError, maskerFor, type Masker } from './secret_text';

export const SLACK_FILES_HOST = 'files.slack.com';

const DECLARED = declaredRequests(packageJson);

/** The answer a download gives the kit: the body, and what Slack said of it. */
export interface SlackDownload extends ResolvedFileSource {
  source: AsyncIterable<Uint8Array>;
}

/** In a component a response body is an async iterable of chunks with no reader, and in Node a web stream is one too. */
function isChunks(body: unknown): body is AsyncIterable<Uint8Array> {
  return typeof body === 'object' && body !== null && typeof Reflect.get(body, Symbol.asyncIterator) === 'function';
}

/** Lets an answer's body go unread; a body a component has may have no way to be cancelled. */
async function discarded(body: unknown): Promise<void> {
  const cancel: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'cancel') : undefined;
  if (typeof cancel === 'function') await Promise.resolve(Reflect.apply(cancel, body, [])).catch(() => undefined);
}

function wholeNumber(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : undefined;
}

function statedLength(response: Response): number | undefined {
  const header = response.headers.get('content-length');
  return header === null ? undefined : wholeNumber(Number(header));
}

function mediaType(value: string | null | undefined): string | undefined {
  const type = value?.split(';')[0]?.trim().toLowerCase();
  return type === undefined || type === '' ? undefined : type;
}

/** The origin a request may carry the bot token to or post a file to besides `files.slack.com`: where this install calls the API. */
function reachedWhere(apiOrigin: string | undefined): string {
  return apiOrigin === undefined ? `https://${SLACK_FILES_HOST}` : `https://${SLACK_FILES_HOST}, and ${apiOrigin} where it calls the API`;
}

/** Whether an address may be sent the bot token, or a file: over https to `files.slack.com`, or to the exact origin of the API base URL in use. An address with user info never is. */
export function isFileAddress(address: URL, apiOrigin: string | undefined): boolean {
  if (address.username !== '' || address.password !== '') return false;
  if (apiOrigin !== undefined && address.origin === apiOrigin) return true;
  return address.protocol === 'https:' && address.host === SLACK_FILES_HOST;
}

function retryingSlackFetch(fetchImpl: StreamingFetch, log: ModuleLog, mask: Masker): StreamingFetch {
  return retryingFetch(fetchImpl, {
    declared: DECLARED,
    onRetry: (note) => log.warn(mask(`[SlackAdapter] file request failed (${note.because}); asking again in ${note.waitMs}ms (attempt ${note.attempt} of ${note.of})`)),
  });
}

/** Whatever the file's `files.info` holds, read as the fields this module uses. */
function describedFile(file: unknown): { link: string | undefined; size: number | undefined; type: string | undefined; name: string | undefined } {
  const field = (name: string): unknown => (typeof file === 'object' && file !== null ? Reflect.get(file, name) : undefined);
  const text = (name: string): string | undefined => {
    const value = field(name);
    return typeof value === 'string' && value !== '' ? value : undefined;
  };
  return { link: text('url_private_download') ?? text('url_private'), size: wholeNumber(field('size')), type: mediaType(text('mimetype')), name: text('name') };
}

export interface SlackDownloadOptions {
  client: SlackAPIClient;
  fetch: StreamingFetch;
  log: ModuleLog;
  /** The file's id. */
  handle: string;
  /** The type the file value carries, used when neither the link nor `files.info` states one. */
  fallbackContentType?: string;
}

/**
 * A Slack file by id: `files.info`, then its private link with the bot token.
 * The answer is the link's body, the size and type `files.info` states (the
 * link's own `Content-Length` and type when it states none), and fails by name
 * when the link answers something else than the file.
 */
export async function downloadSlackFile(options: SlackDownloadOptions): Promise<SlackDownload> {
  const { client, handle } = options;
  const named = `slack: file ${handle}`;
  const info = await client.api.files.info({ file: handle });
  const described = describedFile(info.file);
  if (described.link === undefined) {
    throw new Error(`${named} has no private download link (missing files:read scope, or the file was deleted).`);
  }
  if (!URL.canParse(described.link)) throw new Error(`${named} has a download link that is not a web address.`);
  const link = new URL(described.link);
  const apiOrigin = client.api.origin;
  if (!isFileAddress(link, apiOrigin)) {
    throw new Error(`${named} is served from ${link.protocol}//${link.host}, which this module does not send the bot token to (it sends it over https to ${reachedWhere(apiOrigin)}), so nothing was requested from it.`);
  }

  const mask = maskerFor({ token: client.api.token, links: [link] });
  const failed = (why: string): Error => new Error(`${named} could not be fetched — ${why}`);
  let response: Response;
  try {
    response = await retryingSlackFetch(options.fetch, options.log, mask)(link.href, { headers: { Authorization: `Bearer ${client.api.token}` }, redirect: 'manual' });
  } catch (error: unknown) {
    if (isPolicyRefusal(error)) throw maskedError(error, mask);
    throw Object.assign(failed(mask(error instanceof Error ? error.message : String(error))), { cause: maskedError(error, mask) });
  }
  if (response.status >= 300 && response.status < 400) {
    await discarded(response.body);
    throw failed(`${link.host} answered ${response.status}, a redirect this module does not follow (it would carry the bot token)`);
  }
  if (response.status === 401 || response.status === 403) {
    await discarded(response.body);
    throw failed(`${link.host} answered ${response.status}: Slack refused the bot token for this file: reconnect the @lf/slack credential (the bot needs the files:read scope)`);
  }
  if (!response.ok) {
    await discarded(response.body);
    throw failed(`${link.host} answered ${response.status}`);
  }
  const answeredType = mediaType(response.headers.get('content-type'));
  if (answeredType === 'text/html' && described.type !== 'text/html') {
    await discarded(response.body);
    throw failed(`${link.host} answered with an HTML page where ${described.name ?? 'the file'} (${described.type ?? 'a type files.info does not state'}) was expected. Slack sends one when the bot token cannot read the file (it needs the files:read scope). Nothing was stored`);
  }
  const declared = statedLength(response);
  if (declared !== undefined && described.size !== undefined && declared !== described.size) {
    await discarded(response.body);
    throw failed(`files.info states the file is ${described.size} bytes and ${link.host} declares ${declared}. Nothing was stored`);
  }
  const body: unknown = response.body;
  if (!isChunks(body)) throw failed(`${link.host} answered with no body`);
  const size = described.size ?? declared;
  const type = response.headers.get('content-type') ?? described.type ?? options.fallbackContentType;
  return { source: withLengthChecked(body, { size, failed, mask }), ...(size === undefined ? {} : { size }), ...(type === undefined ? {} : { contentType: type }) };
}

/** What a body's length says against the one stated, kept apart from a connection's own failure. */
class LengthMismatch extends Error {}

/** The chunks of `body`, ending in a failure by name when the count of bytes is not the one stated. Nothing is held: only the count. */
async function* withLengthChecked(body: AsyncIterable<Uint8Array>, options: { size: number | undefined; failed: (why: string) => Error; mask: Masker }): AsyncGenerator<Uint8Array> {
  const { size, failed, mask } = options;
  let count = 0;
  try {
    for await (const chunk of body) {
      count += chunk.length;
      if (size !== undefined && count > size) throw new LengthMismatch(failed(`more than the ${size} bytes files.info states arrived. Nothing was stored`).message);
      yield chunk;
    }
  } catch (error) {
    if (error instanceof LengthMismatch) throw error;
    throw Object.assign(failed(`the connection ended before the file did (${mask(error instanceof Error ? error.message : String(error))}). Nothing was stored`), { cause: maskedError(error, mask) });
  }
  if (size !== undefined && count !== size) throw new LengthMismatch(failed(`${count} of the ${size} bytes files.info states arrived. Nothing was stored`).message);
}

/** The upload address Slack gave, if this module may post a file to it: the same two origins a download may carry the token to. Refused by name otherwise, naming the host and no more of the address, before anything is posted. */
export function uploadAddress(raw: string, options: { apiOrigin: string | undefined; fileName: string }): URL {
  const { apiOrigin, fileName } = options;
  const refused = (why: string): WriteNotAppliedError => new WriteNotAppliedError(`SlackAdapter.createRecord: ${why}, so "${fileName}" was not posted and nothing was posted to the channel.`);
  if (!URL.canParse(raw)) throw refused('Slack gave an upload address that is not a web address');
  const address = new URL(raw);
  if (!isFileAddress(address, apiOrigin)) {
    throw refused(`Slack gave an upload address on ${address.protocol}//${address.host}, which this module does not post a file to (it posts over https to ${reachedWhere(apiOrigin)})`);
  }
  return address;
}

export interface UploadOptions {
  fetch: StreamingFetch;
  log: ModuleLog;
  address: URL;
  /** Opens the file's bytes, and again for each attempt. */
  source: () => FileBytes;
  /** The exact length in bytes, declared before the first byte is sent. */
  length: number;
  contentType: string;
  fileName: string;
  token: string;
}

/**
 * One POST of a file's bytes to the address Slack gave, with a declared length
 * and no Authorization header. Nothing is in a channel until the upload is
 * completed, so any failure here was not applied; the failure's text names the
 * file and the address's host and nothing of the address's path.
 */
export async function postUpload(options: UploadOptions): Promise<void> {
  const { address, fileName } = options;
  const mask = maskerFor({ token: options.token, links: [address] });
  const notPosted = (why: string, cause?: unknown): WriteNotAppliedError =>
    new WriteNotAppliedError(`SlackAdapter.createRecord: posting the bytes of "${fileName}" to ${address.host} failed — ${why}; nothing was posted to the channel`, cause === undefined ? undefined : { cause });
  let response: Response;
  try {
    response = await retryingSlackFetch(options.fetch, options.log, mask)(address.href, {
      method: 'POST',
      headers: { 'Content-Type': options.contentType, 'Content-Length': String(options.length) },
      body: options.source,
      redirect: 'manual',
    });
  } catch (error: unknown) {
    throw notPosted(mask(error instanceof Error ? error.message : String(error)), maskedError(error, mask));
  }
  await discarded(response.body);
  if (!response.ok) throw notPosted(`${address.host} answered ${response.status}`);
}
