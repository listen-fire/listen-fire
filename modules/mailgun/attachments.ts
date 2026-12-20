// A stored attachment's bytes. Mailgun keeps inbound attachments behind its
// own API, and a bare GET is refused: fetching one takes HTTP Basic auth with
// the API key. The handle IS the storage URL.
//
// One Mailgun key reads any domain's storage on Mailgun's side, so the key
// goes only to a URL under the credential's sending domain. Another
// account's URL on the same host is refused, not fetched; a handle that is
// not a Mailgun storage URL was not issued by Mailgun, and is refused by name.
//
// The answer is the response body and the length it states: the kit stores
// them through the host's file door as they arrive, so nothing here holds the
// file.

import type { ResolvedFileSource } from 'module-kit/define';
import { toBase64, utf8 } from 'module-kit/hashing';

import type { MailgunAccess } from './credential';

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

/** `url`'s body, as the kit stores it. Throws on a non-2xx: a failed fetch is a failed redemption. */
async function fetchToSource(access: MailgunAccess, url: string, init: RequestInit): Promise<ResolvedFileSource> {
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
  const contentType = res.headers.get('content-type') ?? undefined;
  return {
    source: res.body,
    ...(size !== undefined && Number.isSafeInteger(size) && size >= 0 ? { size } : {}),
    ...(contentType !== undefined ? { contentType } : {}),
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
export async function fetchMailgunAttachment(handle: string, access: MailgunAccess): Promise<ResolvedFileSource> {
  if (!isMailgunUrl(handle)) throw new HandleNotIssuedError('mailgun');
  if (!isStorageUrlOf(handle, access.sendingDomain)) {
    throw new Error('mailgun: refusing to fetch an attachment outside the credential’s sending domain (sendingDomain)');
  }
  if (access.apiKey === undefined) {
    throw new Error('mailgun: the credential holds no Mailgun API key (apiKey) to fetch an attachment with');
  }
  // Basic auth over the key's UTF-8 bytes, as Node's Buffer spelled it.
  return fetchToSource(access, handle, { headers: { Authorization: `Basic ${toBase64(utf8(`api:${access.apiKey}`))}` } });
}
