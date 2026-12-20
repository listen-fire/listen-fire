// A stored attachment's bytes. Mailgun's store route posts each attachment as
// a link to Mailgun's storage (the form's `attachments` field), and a bare GET
// of it is refused: fetching one takes HTTP Basic auth with the API key. The
// handle IS the storage URL.
//
// Mailgun serves storage from a host per region (`storage-<region>.api.mailgun.net`)
// and a package cannot name a pattern, so the package declares
// `lf.reachesAnyHost`. The key is therefore kept in this file's own rule, not
// the host's: it goes only to an https URL on a `mailgun.net` host whose path is that
// of a stored attachment of the credential's sending domain, with no user info in it, or to the origin of
// the base address a user lent (a fake on loopback). Another account's URL on
// the same host is refused, not fetched; a handle that is not a Mailgun
// storage URL was not issued by Mailgun, and is refused by name. A redirect is
// not followed: the request carries the key, so where it would go is not
// known.
//
// The answer is the response body and the length it states: the kit stores
// them through the host's file door as they arrive, so nothing here holds the
// file.

import { CredentialRefusedError } from 'module-kit/adapter_protocol';
import type { ResolvedFileSource } from 'module-kit/define';
import { toBase64, utf8 } from 'module-kit/hashing';

import type { MailgunAccess } from './credential';
import { NO_ATTACHMENT_LINK, NOT_AN_ATTACHMENT_ENTRY } from './form';

/** A handle Mailgun did not issue is not fetched. The text and the code are the engine's own for a handle outside the team (`FileOutsideTeamError`), which this module cannot import: the engine's file code loads Node. */
export class HandleNotIssuedError extends Error {
  readonly code = 'FILE_OUTSIDE_TEAM';

  constructor(readonly named: string) {
    super(`the file's handle is not one its owner ${named} issued, so it is not fetched`);
  }
}

function describeError(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/** `mailgun.net` or a host under it (a bare `endsWith` also took `evilmailgun.net`). */
function isMailgunHost(hostname: string): boolean {
  const host = hostname.toLowerCase();
  return host === 'mailgun.net' || host.endsWith('.mailgun.net');
}

/** The origin of the base address a user lent this module, when there is one. */
function lentOrigin(access: MailgunAccess): string | undefined {
  return access.baseUrl !== undefined && URL.canParse(access.baseUrl) ? new URL(access.baseUrl).origin : undefined;
}

/** Whether `url` is on Mailgun's storage hosts, or on the origin a user lent. */
function onAKeyHost(url: URL, access: MailgunAccess): boolean {
  return isMailgunHost(url.hostname) || url.origin === lentOrigin(access);
}

/** What a text says about one attachment: its host and path, never its query. */
function named(url: URL): string {
  return `${url.host}${url.pathname}`;
}

/**
 * Whether `url`'s path has the shape of a stored message's attachment of the
 * sending domain, `/v3/domains/<sendingDomain>/messages/<key>/attachments/<n>`,
 * compared segment by segment. The post's attachment links are not signed, so
 * the key goes to nothing else under the domain (its credentials list, for
 * one). No domain means no URL qualifies, so the key is never sent.
 */
function isStoredAttachmentOf(url: URL, sendingDomain: string | undefined): boolean {
  const domain = sendingDomain?.trim().toLowerCase();
  if (domain === undefined || domain === '') return false;
  // WHATWG URL leaves `%2f` / `%5c` alone, so `..%2fother` would pass a
  // segment test yet may be read as a path step upstream.
  if (/%(2f|5c)/i.test(url.pathname)) return false;
  const [root, v3, domains, named, messages, key, attachments, index, ...rest] = url.pathname.split('/');
  return (
    root === '' &&
    v3 === 'v3' &&
    domains === 'domains' &&
    named?.toLowerCase() === encodeURIComponent(domain) &&
    messages === 'messages' &&
    key !== undefined &&
    key !== '' &&
    attachments === 'attachments' &&
    index !== undefined &&
    /^[0-9]+$/.test(index) &&
    rest.length === 0
  );
}

function wholeNumber(value: number): number | undefined {
  return Number.isSafeInteger(value) && value >= 0 ? value : undefined;
}

/** The bytes behind a stored attachment handle. */
export async function fetchMailgunAttachment(handle: string, access: MailgunAccess): Promise<ResolvedFileSource> {
  if (handle === NO_ATTACHMENT_LINK) {
    throw new Error('mailgun: the post listed this attachment with no link, so there is nothing to fetch.');
  }
  if (handle === NOT_AN_ATTACHMENT_ENTRY) {
    throw new Error('mailgun: the post listed this attachment as something that is not an attachment entry (an object with a link), so there is nothing to fetch.');
  }
  const url = URL.canParse(handle) ? new URL(handle) : undefined;
  if (url === undefined || !onAKeyHost(url, access)) throw new HandleNotIssuedError('mailgun');
  if (url.username !== '' || url.password !== '' || (url.protocol !== 'https:' && url.origin !== lentOrigin(access))) {
    throw new Error(
      `mailgun: the attachment at ${named(url)} has a link that is not https (or has user info in it), so nothing was requested. This module fetches an attachment only over https.`,
    );
  }
  if (url.port !== '' && url.origin !== lentOrigin(access)) {
    throw new Error(`mailgun: the attachment at ${named(url)} has a link on port ${url.port}, so nothing was requested. This module fetches an attachment only on the https port.`);
  }
  if (access.sendingDomain?.trim() === undefined || access.sendingDomain.trim() === '') {
    throw new Error('mailgun: the credential names no sendingDomain, so no attachment is fetched.');
  }
  if (!isStoredAttachmentOf(url, access.sendingDomain)) {
    throw new Error(`mailgun: refusing to fetch the attachment at ${named(url)}: its path is not that of a stored attachment of the credential’s sending domain (sendingDomain), /v3/domains/<sendingDomain>/messages/<key>/attachments/<n>`);
  }
  if (access.apiKey === undefined) {
    throw new Error('mailgun: the credential holds no Mailgun API key (apiKey) to fetch an attachment with');
  }
  let response: Response;
  try {
    // Basic auth over the key's UTF-8 bytes, the same header the Node build sent.
    response = await access.fetch(url, { headers: { Authorization: `Basic ${toBase64(utf8(`api:${access.apiKey}`))}` }, redirect: 'manual' });
  } catch (err) {
    throw new Error(`mailgun: the download of the attachment at ${named(url)} failed — ${describeError(err)}`);
  }
  if (response.status >= 300 && response.status < 400) {
    throw new Error(`mailgun: the download of the attachment at ${named(url)} answered ${response.status}, a redirect this module does not follow.`);
  }
  if (response.status === 401) {
    throw new CredentialRefusedError(`mailgun: the download of the attachment at ${named(url)} was refused (401): Mailgun refused the API key; update the credential's apiKey.`);
  }
  if (!response.ok || response.body === null) {
    throw new Error(`mailgun: the download of the attachment at ${named(url)} failed (status ${response.status}).`);
  }
  const length = response.headers.get('content-length');
  const size = length === null ? undefined : wholeNumber(Number(length));
  const contentType = response.headers.get('content-type') ?? undefined;
  return { source: response.body, ...(size !== undefined ? { size } : {}), ...(contentType !== undefined ? { contentType } : {}) };
}
