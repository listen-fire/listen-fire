// A stored attachment's bytes. Resend's handles are a pair of ids, because
// the URL it hands out dies after an hour, shorter than the life of a stored
// trigger event. The URL is minted when the bytes are wanted, with the
// credential's key; the download itself takes no auth, and the key is never
// sent to it: the link is fetched with no header at all.
//
// Resend does not document which host the link is on, so the package declares
// `lf.reachesAnyHost`. The link is fetched only when it is https with no user
// info in it, or on the origin of the API base address in use (a user's own
// base address, a fake on loopback). A redirect from the link is not followed.
//
// The answer is the link's response body and the length it states: the kit
// stores them through the host's file door as they arrive, so nothing here
// holds the file. A handle that is not such a pair was not issued by Resend,
// and is refused by name, never fetched.

import type { ResolvedFileSource } from 'module-kit/define';
import { mintAttachmentDownloadUrl, parseResendAttachmentHandle, parseResendUnreadableHandle } from './api';
import type { ResendUnreadableRef } from './api';
import { resendApiKey, type ResendAccess } from './credential';

/** A handle Resend did not issue is not fetched. The text and the code are the engine's own for a handle outside the team (`FileOutsideTeamError`), which this module cannot import: the engine's file code loads Node. */
export class HandleNotIssuedError extends Error {
  readonly code = 'FILE_OUTSIDE_TEAM';

  constructor(readonly named: string) {
    super(`the file's handle is not one its owner ${named} issued, so it is not fetched`);
  }
}

function describeError(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/** Whether the link may be fetched: https with no user info, or the API base address's own origin. */
function fetchable(link: URL, baseUrl: string): boolean {
  if (link.username !== '' || link.password !== '') return false;
  if (URL.canParse(baseUrl) && link.origin === new URL(baseUrl).origin) return true;
  return link.protocol === 'https:';
}

function wholeNumber(value: number): number | undefined {
  return Number.isSafeInteger(value) && value >= 0 ? value : undefined;
}

/** What a read of a listed attachment with no file says. No request was made. */
function unreadableText(ref: ResendUnreadableRef): string {
  const which = `attachment ${ref.place} of email ${ref.emailId}`;
  switch (ref.reason.kind) {
    case 'over-limit':
      return `resend: ${which} is past the ${ref.reason.limit} attachments this module reads for one email (the setting max_attachments_per_email), so nothing was requested.`;
    case 'no-id':
      return `resend: ${which} was listed by Resend with no id, so there is no file to fetch and nothing was requested.`;
    case 'not-an-object':
      return `resend: ${which} was listed by Resend as something that is not an attachment entry, so there is no file to fetch and nothing was requested.`;
    default: {
      const unreachable: never = ref.reason;
      return unreachable;
    }
  }
}

/** The bytes behind a stored attachment handle. */
export async function fetchResendAttachment(handle: string, access: ResendAccess): Promise<ResolvedFileSource> {
  const unreadable = parseResendUnreadableHandle(handle);
  if (unreadable !== null) throw new Error(unreadableText(unreadable));
  const ref = parseResendAttachmentHandle(handle);
  if (ref === null) throw new HandleNotIssuedError('resend');
  const named = `Resend attachment ${ref.attachmentId} of email ${ref.emailId}`;
  const apiKey = resendApiKey(access, 'an attachment’s download address is minted with it');
  const text = await mintAttachmentDownloadUrl({ apiKey, baseUrl: access.baseUrl, fetch: access.fetch, maxAttachments: access.maxAttachments, attachmentPages: access.attachmentPages }, ref);
  const link = URL.canParse(text) ? new URL(text) : undefined;
  if (link === undefined) throw new Error(`resend: ${named} has a download link that is not a web address, so nothing was requested.`);
  if (!fetchable(link, access.baseUrl)) {
    throw new Error(
      `resend: ${named} has a download link on ${link.protocol}//${link.host} that is not https (or has user info in it), so nothing was requested. This module fetches a download link only over https.`,
    );
  }
  let response: Response;
  try {
    response = await access.fetch(link, { redirect: 'manual' });
  } catch (err) {
    throw new Error(`resend: the download of ${named} from ${link.host} failed — ${describeError(err)}`);
  }
  if (response.status >= 300 && response.status < 400) {
    throw new Error(`resend: the download of ${named} from ${link.host} answered ${response.status}, a redirect this module does not follow.`);
  }
  if (!response.ok || response.body === null) {
    throw new Error(`resend: the download of ${named} from ${link.host} failed (status ${response.status}).`);
  }
  const length = response.headers.get('content-length');
  const size = length === null ? undefined : wholeNumber(Number(length));
  const contentType = response.headers.get('content-type') ?? undefined;
  return { source: response.body, ...(size !== undefined ? { size } : {}), ...(contentType !== undefined ? { contentType } : {}) };
}
