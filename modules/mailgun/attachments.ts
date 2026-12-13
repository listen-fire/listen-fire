// A stored attachment's bytes. Mailgun keeps inbound attachments behind its
// own API, and a bare GET is refused: fetching one takes HTTP Basic auth with
// the API key. The handle IS the storage URL.
//
// One Mailgun key reads any domain's storage on Mailgun's side, so the key
// goes only to a URL under the credential's sending domain. Another
// account's URL on the same host is refused, not fetched; a handle that is
// not a Mailgun storage URL was not issued by Mailgun, and is refused by name.
//
// The bytes reach the host as a Node stream, which is why this module is
// served by Node today.

import { Readable } from 'node:stream';

import { toBase64, utf8 } from 'module-kit/hashing';

import type { ReadableStream as WebReadableStream } from 'node:stream/web';
import type { ResolveFileRefResult } from 'movement-engine/public/adapter';

import { describeError } from 'movement-engine/public/errors';
import { FileOutsideTeamError } from 'movement-engine/public/files';

import type { MailgunAccess } from './credential';

/** `url`'s body as a Node `Readable`, the shape `resolveFileRef` returns.
 *  Throws on a non-2xx: a failed fetch is a failed redemption. */
async function fetchToStream(access: MailgunAccess, url: string, init: RequestInit): Promise<ResolveFileRefResult> {
  let res: Response;
  try {
    res = await access.fetch(url, init);
  } catch (err) {
    throw new Error(`mailgun: fetch of the attachment at "${url}" failed — ${describeError(err)}`);
  }
  if (!res.ok || !res.body) {
    throw new Error(`mailgun: fetch of the attachment at "${url}" failed (status ${res.status}).`);
  }
  const lengthHeader = res.headers.get('content-length');
  const size = lengthHeader ? Number(lengthHeader) : undefined;
  return {
    stream: Readable.fromWeb(res.body as unknown as WebReadableStream),
    contentType: res.headers.get('content-type') ?? undefined,
    size: size != null && Number.isFinite(size) ? size : undefined,
  };
}

/** `mailgun.net` or a host under it (a bare `endsWith` also took `evilmailgun.net`). */
function isMailgunHost(hostname: string): boolean {
  const host = hostname.toLowerCase();
  return host === 'mailgun.net' || host.endsWith('.mailgun.net');
}

/** Whether `handle` is an https URL on a Mailgun host: one Mailgun issued. */
function isMailgunUrl(handle: string): boolean {
  try {
    const url = new URL(handle);
    return url.protocol === 'https:' && isMailgunHost(url.hostname);
  } catch {
    return false;
  }
}

/**
 * Whether `handle` is an https Mailgun storage URL of the sending domain:
 * `/v3/domains/<sendingDomain>/…` on a mailgun.net host, which is the shape
 * Mailgun's storage URLs have. No domain means no URL qualifies, so the key
 * is never sent.
 */
function isStorageUrlOf(handle: string, sendingDomain: string | undefined): boolean {
  const domain = sendingDomain?.trim().toLowerCase();
  if (domain === undefined || domain === '') return false;
  try {
    const url = new URL(handle);
    return (
      url.protocol === 'https:' &&
      isMailgunHost(url.hostname) &&
      url.username === '' &&
      url.password === '' &&
      // WHATWG URL leaves `%2f` / `%5c` alone, so `..%2fother` would pass the
      // prefix check yet may be read as a path step upstream.
      !/%(2f|5c)/i.test(url.pathname) &&
      url.pathname.toLowerCase().startsWith(`/v3/domains/${encodeURIComponent(domain)}/`)
    );
  } catch {
    return false;
  }
}

/** The bytes behind a stored attachment handle. */
export async function fetchMailgunAttachment(handle: string, access: MailgunAccess): Promise<ResolveFileRefResult> {
  if (!isMailgunUrl(handle)) throw new FileOutsideTeamError('handle', 'mailgun');
  if (!isStorageUrlOf(handle, access.sendingDomain)) {
    throw new Error('mailgun: refusing to fetch an attachment outside the credential’s sending domain (sendingDomain)');
  }
  if (access.apiKey === undefined) {
    throw new Error('mailgun: the credential holds no Mailgun API key (apiKey) to fetch an attachment with');
  }
  // Basic auth over the key's UTF-8 bytes, as Node's Buffer spelled it.
  return fetchToStream(access, handle, { headers: { Authorization: `Basic ${toBase64(utf8(`api:${access.apiKey}`))}` } });
}
