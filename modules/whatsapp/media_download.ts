// A media item's bytes, as the body the vendor sends and the length it states.
// Nothing here holds the file: the answer is the response body, which the kit
// stores through the host as it arrives.
//
// Meta: `GET /{media-id}` describes the item (a link, its type and its size),
// and the link is fetched with the same access token as a Bearer header. The
// token goes only to a host this module may reach (`lf.reaches`, and the host
// of the Graph base URL it was given), checked before any request is made. A
// component's fetch follows no redirect, and neither does this: a redirect from
// the link is refused by name, since the token would go with it.
//
// An issued media URL (Twilio's) is fetched with no credential. A redirect is
// followed once, also with no credential. Twilio's documentation says its media
// URLs ask for HTTP Basic authentication, and the credential holds only the
// account id (no auth token), so a 401 is reported as a missing login.
//
// The token and the media link are left out of every text a failure carries
// (its message, its causes, the retry lines logged); the link's host stays.

import type { ModuleLog, ResolvedFileSource } from 'module-kit/define';
import { isPolicyRefusal } from 'module-kit/retry_fetch';
import type { StreamingFetch } from 'module-kit/request_body';

import { retryingMetaFetch } from './client';
import packageJson from './package.json';
import { maskedError, maskedFailure, maskerFor, type Masker } from './secret_text';

export const TWILIO_MEDIA_HOST = 'api.twilio.com';

/** The answer a download gives the kit: the body, and what the vendor said of it. */
export interface MediaDownload extends ResolvedFileSource {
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

/** The hosts the access token may go to: those `lf.reaches` names for Meta (Twilio's is a different vendor's), and the host of the Graph base URL in use, which is where the token goes first. */
export function tokenHosts(graphBaseUrl: string, reaches: readonly string[] = packageJson.lf.reaches): string[] {
  const own = URL.canParse(graphBaseUrl) ? [new URL(graphBaseUrl).host] : [];
  return [...reaches.filter((host) => host !== TWILIO_MEDIA_HOST), ...own];
}

/** The token goes over https to an allowed host, or to the exact origin of the Graph base URL in use (a user's own base URL, a fake on loopback). A link with user info never gets it. */
function receivesToken(link: URL, graphBaseUrl: string, hosts: readonly string[]): boolean {
  if (link.username !== '' || link.password !== '') return false;
  if (URL.canParse(graphBaseUrl) && link.origin === new URL(graphBaseUrl).origin) return true;
  return link.protocol === 'https:' && hosts.includes(link.host);
}

/** A 401 is Meta refusing the access token; the text names the credential to reconnect. */
function refusedToken(named: string): Error {
  return new Error(`whatsapp: ${named} could not be read: HTTP 401, Meta refused the access token: reconnect the @lf/whatsapp credential`);
}

export interface MetaMediaConfig {
  graphBaseUrl: string;
  accessToken: string;
  fetch: StreamingFetch;
  log?: ModuleLog;
  /** The hosts the token may go to over https; `lf.reaches` unless a test names others. */
  reaches?: readonly string[];
}

/**
 * A media item Meta delivered by id, downloaded with the token of the app it
 * was delivered to. The answer is the link's body, the length Meta states in
 * its description (the link's own `Content-Length` when it states none) and the
 * type the link answers with.
 */
export async function downloadMetaMedia(config: MetaMediaConfig, mediaId: string): Promise<MediaDownload> {
  const { graphBaseUrl, accessToken } = config;
  const auth = { Authorization: `Bearer ${accessToken}` };
  const named = `Meta media ${mediaId}`;
  const mask = maskerFor({ token: accessToken });
  const fetchImpl = retryingMetaFetch(config.fetch, config.log, mask);

  let described: Response;
  try {
    described = await fetchImpl(`${graphBaseUrl}/${encodeURIComponent(mediaId)}`, { headers: auth, redirect: 'manual' });
  } catch (error: unknown) {
    if (isPolicyRefusal(error)) throw maskedError(error, mask);
    throw new Error(`whatsapp: ${named} could not be described — ${mask(error instanceof Error ? error.message : String(error))}`, { cause: maskedError(error, mask) });
  }
  if (described.status >= 300 && described.status < 400) {
    await discarded(described.body);
    throw new Error(`whatsapp: ${named} could not be described: the Graph API answered ${described.status}, a redirect this module does not follow (it would carry the access token)`);
  }
  if (described.status === 401) {
    await discarded(described.body);
    throw refusedToken(named);
  }
  if (!described.ok) {
    await discarded(described.body);
    throw new Error(`whatsapp: ${named} could not be described (status ${described.status}).`);
  }
  const description: unknown = await described.json().catch(() => undefined);
  const linkText: unknown = typeof description === 'object' && description !== null ? Reflect.get(description, 'url') : undefined;
  if (typeof linkText !== 'string' || linkText === '') throw new Error(`whatsapp: ${named} has no download URL.`);
  const link = URL.canParse(linkText) ? new URL(linkText) : undefined;
  if (link === undefined) throw new Error(`whatsapp: ${named} has a download URL that is not a web address.`);
  const hosts = tokenHosts(graphBaseUrl, config.reaches);
  if (!receivesToken(link, graphBaseUrl, hosts)) {
    throw new Error(`whatsapp: ${named} is served from ${link.protocol}//${link.host}, which this module does not send the access token to (it sends it over https to ${hosts.join(', ')}), so nothing was requested from it.`);
  }

  const masks = maskerFor({ token: accessToken, links: [link] });
  const failed = (why: string): Error => new Error(`whatsapp: ${named} could not be fetched — ${why}`);
  let response: Response;
  try {
    response = await retryingMetaFetch(config.fetch, config.log, masks)(link, { headers: auth, redirect: 'manual' });
  } catch (error: unknown) {
    if (isPolicyRefusal(error)) throw maskedError(error, masks);
    const kept = maskedError(error, masks);
    throw Object.assign(failed(masks(error instanceof Error ? error.message : String(error))), { cause: kept });
  }
  if (response.status >= 300 && response.status < 400) {
    await discarded(response.body);
    throw failed(`${link.host} answered ${response.status}, a redirect this module does not follow (it would carry the access token)`);
  }
  if (response.status === 401) {
    await discarded(response.body);
    throw refusedToken(named);
  }
  if (!response.ok) {
    await discarded(response.body);
    throw failed(`${link.host} answered ${response.status}`);
  }
  const body: unknown = response.body;
  if (!isChunks(body)) throw failed(`${link.host} answered with no body`);
  const size = wholeNumber(Reflect.get(description ?? {}, 'file_size')) ?? statedLength(response);
  const contentType = response.headers.get('content-type');
  const statedType = typeof description === 'object' && description !== null ? Reflect.get(description, 'mime_type') : undefined;
  const type = contentType ?? (typeof statedType === 'string' ? statedType : undefined);
  return { source: maskedFailure(body, masks), ...(size === undefined ? {} : { size }), ...(type === undefined ? {} : { contentType: type }) };
}

export interface IssuedMediaConfig {
  fetch: StreamingFetch;
  log?: ModuleLog;
}

/** A media URL the adapter issued (Twilio's, or one its host exposed): fetched with no credential, a redirect followed once, also with none. */
export async function downloadIssuedMedia(config: IssuedMediaConfig, address: string): Promise<MediaDownload> {
  const first = new URL(address);
  let link = first;
  let mask: Masker = maskerFor({ token: '', links: [link] });
  const failed = (why: string): Error => new Error(`whatsapp: the media on ${first.host} could not be fetched — ${why}`);
  for (let hop = 0; ; hop++) {
    let response: Response;
    try {
      response = await retryingMetaFetch(config.fetch, config.log, mask)(link, { redirect: 'manual' });
    } catch (error: unknown) {
      if (isPolicyRefusal(error)) throw maskedError(error, mask);
      throw Object.assign(failed(mask(error instanceof Error ? error.message : String(error))), { cause: maskedError(error, mask) });
    }
    if (response.status >= 300 && response.status < 400) {
      const location = response.headers.get('location');
      await discarded(response.body);
      if (hop >= 1) throw failed(`${link.host} answered ${response.status}, a second redirect this module does not follow`);
      if (location === null || location === '' || !URL.canParse(location, link.href)) throw failed(`${link.host} answered ${response.status}, which names no link to follow`);
      link = new URL(location, link.href);
      mask = maskerFor({ token: '', links: [first, link] });
      continue;
    }
    if (response.status === 401) {
      await discarded(response.body);
      throw failed(`${link.host} answered 401: it asks for a login, and this module holds none for media (its credential has Twilio's account id and no auth token), so Twilio media cannot be read until it does`);
    }
    if (!response.ok) {
      await discarded(response.body);
      throw failed(`${link.host} answered ${response.status}`);
    }
    const body: unknown = response.body;
    if (!isChunks(body)) throw failed(`${link.host} answered with no body`);
    const size = statedLength(response);
    const type = response.headers.get('content-type');
    return { source: maskedFailure(body, mask), ...(size === undefined ? {} : { size }), ...(type === null ? {} : { contentType: type }) };
  }
}
