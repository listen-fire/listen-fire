// Resend's receiving API — the second half of an inbound Resend delivery.
//
// Resend's webhook is a NOTIFICATION, not the message: it carries the ids, the
// envelope and the attachment names, and nothing else. No body, no headers, no
// bytes. So everything an author actually reads off an email is fetched here,
// with the API key, after the webhook has been believed (`inbound.ts`).
//
// Attachment bytes are a second peculiarity. Resend hands out a `download_url`
// that expires in an hour, which is far shorter than the life of a stored
// trigger event — a replay the next morning would fetch a dead link. So the
// handle we store is the pair of ids (`resend:<emailId>/<attachmentId>`) and
// the URL is minted fresh at the moment the bytes are wanted.
//
// What reaching the API takes (the key, where, the fetch) is the connection's
// credential and the host's fetch (`credential.ts`).

import type { AdapterModuleDefinition } from 'module-kit/define';

import type { EmailAttachment, EmailPayload } from './types';

const DEFAULT_API_BASE_URL = 'https://api.resend.com';

/** What one call to Resend's receiving API takes. */
interface ResendApi {
  apiKey: string;
  baseUrl: string;
  fetch: typeof fetch;
  /** The most attachments one email may list. */
  maxAttachments: number;
}

/** Resend paginates the attachment listing; this is its ceiling. */
const ATTACHMENT_PAGE_LIMIT = 100;

/** `max_attachments_per_email`: how many attachments one email may list before the module refuses it by name (50). An attachment is fetched by listing the email's attachments again, so the number of calls grows with the square of this count. */
const DEFAULT_MAX_ATTACHMENTS_PER_EMAIL = 50;

/** The settings an install may give, all optional. */
const RESEND_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  { name: 'max_attachments_per_email', label: 'Most attachments one email may list (50)', optional: true },
];

/** The limit from an install's settings. A value that is not a whole number of at least 1 throws, naming the setting: it is never replaced by the default. */
function maxAttachmentsFrom(settings: Readonly<Record<string, string | undefined>>): number {
  const raw = settings['max_attachments_per_email'];
  if (raw === undefined) return DEFAULT_MAX_ATTACHMENTS_PER_EMAIL;
  const count = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(count) || count < 1) {
    throw new Error(`@lf/resend: the setting max_attachments_per_email must be a whole number, at least 1; it is ${JSON.stringify(raw)}.`);
  }
  return count;
}

/** An email that lists more attachments than the install allows. The text names the email and the setting. */
class TooManyAttachmentsError extends Error {
  constructor(emailId: string, limit: number) {
    super(`resend: email ${emailId} lists more than ${limit} attachments, the most this module keeps for one email (the setting max_attachments_per_email), so it started no run.`);
  }
}

interface ResendAttachment {
  id: string;
  filename: string;
  content_type?: string;
  content_disposition?: string;
  content_id?: string;
  size?: number;
  download_url?: string;
}

interface ResendReceivedEmail {
  id: string;
  from?: string;
  to?: string[];
  cc?: string[];
  bcc?: string[];
  reply_to?: string[];
  received_for?: string[];
  subject?: string;
  html?: string;
  text?: string;
  headers?: Record<string, string>;
  message_id?: string;
  attachments?: ResendAttachment[];
}

async function getJson(api: ResendApi, path: string): Promise<unknown> {
  const url = `${api.baseUrl}${path}`;
  const res = await api.fetch(url, { headers: { Authorization: `Bearer ${api.apiKey}` } });
  if (!res.ok) {
    throw new Error(`Resend ${path} failed (status ${res.status}).`);
  }
  return res.json();
}

function asRecord(value: unknown): Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
    ? { ...(value as object) }
    : {};
}

function str(value: unknown): string | undefined {
  return typeof value === 'string' && value.length > 0 ? value : undefined;
}

function strings(value: unknown): string[] | undefined {
  if (!Array.isArray(value)) return undefined;
  return value.filter((entry): entry is string => typeof entry === 'string');
}

/** Header names to values, dropping anything that is not a plain string. */
function headerMap(value: unknown): Record<string, string> | undefined {
  const raw = asRecord(value);
  const headers: Record<string, string> = {};
  for (const [name, entry] of Object.entries(raw)) {
    if (typeof entry === 'string') headers[name] = entry;
  }
  return Object.keys(headers).length > 0 ? headers : undefined;
}

/** `position` is the attachment's place in the email's list, from 1: an attachment with no file name is called `attachment-<position>`, never dropped. */
function readAttachment(value: unknown, position: number): ResendAttachment | null {
  const raw = asRecord(value);
  const id = str(raw.id);
  if (id === undefined) return null;
  const filename = str(raw.filename) ?? `attachment-${position}`;
  return {
    id,
    filename,
    ...(str(raw.content_type) !== undefined ? { content_type: str(raw.content_type) } : {}),
    ...(str(raw.content_disposition) !== undefined
      ? { content_disposition: str(raw.content_disposition) }
      : {}),
    ...(str(raw.content_id) !== undefined ? { content_id: str(raw.content_id) } : {}),
    ...(typeof raw.size === 'number' ? { size: raw.size } : {}),
    ...(str(raw.download_url) !== undefined ? { download_url: str(raw.download_url) } : {}),
  };
}

/** The whole message behind a webhook's `email_id`. */
async function fetchReceivedEmail(api: ResendApi, emailId: string): Promise<ResendReceivedEmail> {
  const body = asRecord(await getJson(api, `/emails/receiving/${encodeURIComponent(emailId)}`));
  // Resend answers either the object itself or a `{ data: … }` envelope
  // depending on the endpoint; unwrap once so both read the same.
  const raw = asRecord(body.data ?? body);
  return {
    id: str(raw.id) ?? emailId,
    ...(str(raw.from) !== undefined ? { from: str(raw.from) } : {}),
    ...(strings(raw.to) !== undefined ? { to: strings(raw.to) } : {}),
    ...(strings(raw.cc) !== undefined ? { cc: strings(raw.cc) } : {}),
    ...(strings(raw.bcc) !== undefined ? { bcc: strings(raw.bcc) } : {}),
    ...(strings(raw.reply_to) !== undefined ? { reply_to: strings(raw.reply_to) } : {}),
    ...(strings(raw.received_for) !== undefined
      ? { received_for: strings(raw.received_for) }
      : {}),
    ...(str(raw.subject) !== undefined ? { subject: str(raw.subject) } : {}),
    ...(str(raw.html) !== undefined ? { html: str(raw.html) } : {}),
    ...(str(raw.text) !== undefined ? { text: str(raw.text) } : {}),
    ...(headerMap(raw.headers) !== undefined ? { headers: headerMap(raw.headers) } : {}),
    ...(str(raw.message_id) !== undefined ? { message_id: str(raw.message_id) } : {}),
    attachments: (Array.isArray(raw.attachments) ? raw.attachments : []).flatMap((entry, at) => {
      const attachment = readAttachment(entry, at + 1);
      return attachment === null ? [] : [attachment];
    }),
  };
}

/** Every attachment on a received message, following the pages to the end. An email that lists more than the install allows fails by name, as does a listing that is still going after the page ceiling. */
async function listReceivedAttachments(api: ResendApi, emailId: string): Promise<ResendAttachment[]> {
  const attachments: ResendAttachment[] = [];
  let after: string | undefined;
  // Bounded by the page ceiling so a provider that never stops handing back a
  // cursor cannot spin here forever.
  for (let page = 0; page < ATTACHMENT_PAGE_LIMIT; page += 1) {
    const query = new URLSearchParams({ limit: String(ATTACHMENT_PAGE_LIMIT) });
    if (after !== undefined) query.set('after', after);
    const body = asRecord(
      await getJson(
        api,
        `/emails/receiving/${encodeURIComponent(emailId)}/attachments?${query.toString()}`,
      ),
    );
    const data = Array.isArray(body.data) ? body.data : [];
    for (const entry of data) {
      const attachment = readAttachment(entry, attachments.length + 1);
      if (attachment !== null) attachments.push(attachment);
    }
    if (attachments.length > api.maxAttachments) throw new TooManyAttachmentsError(emailId, api.maxAttachments);
    const cursor = attachments[attachments.length - 1]?.id;
    if (body.has_more !== true || cursor === undefined) return attachments;
    after = cursor;
  }
  throw new Error(`resend: the attachment listing of email ${emailId} was still going after ${ATTACHMENT_PAGE_LIMIT} pages, so it was cut off rather than kept short.`);
}

/** The handle an email attachment is stored under. Not a URL — Resend's URLs
 *  expire in an hour, so what persists is the pair of ids they are minted from. */
function resendAttachmentHandle(emailId: string, attachmentId: string): string {
  return `resend:${emailId}/${attachmentId}`;
}

interface ResendAttachmentRef {
  emailId: string;
  attachmentId: string;
}

/** Read a stored handle back into its ids, or null when it is not one of ours. */
function parseResendAttachmentHandle(handle: string): ResendAttachmentRef | null {
  const match = handle.match(/^resend:([^/]+)\/(.+)$/);
  if (match === null) return null;
  return { emailId: match[1], attachmentId: match[2] };
}

/** A LIVE download URL for a stored handle, minted now. */
async function mintAttachmentDownloadUrl(api: ResendApi, ref: ResendAttachmentRef): Promise<string> {
  const attachments = await listReceivedAttachments(api, ref.emailId);
  const match = attachments.find((a) => a.id === ref.attachmentId);
  if (match?.download_url === undefined) {
    throw new Error(
      `Resend no longer lists attachment ${ref.attachmentId} on email ${ref.emailId}.`,
    );
  }
  return match.download_url;
}

// ── The notification ───────────────────────────────────────────────────────

/** The one event type that carries mail INTO the system. */
const RESEND_RECEIVED_EVENT_TYPE = 'email.received';

/** What an `email.received` notification says: the id the message is
 *  fetched by. */
interface ResendReceivedEnvelope {
  email_id: string;
}

/** Read the `email.received` envelope out of a webhook body; null when the
 *  body is not one, or names no email id. */
function readResendEnvelope(body: string): ResendReceivedEnvelope | null {
  let delivery: unknown;
  try {
    delivery = JSON.parse(body);
  } catch {
    return null;
  }
  const event = asRecord(delivery);
  if (event.type !== RESEND_RECEIVED_EVENT_TYPE) return null;
  const data = asRecord(event.data);
  return typeof data.email_id === 'string' ? { email_id: data.email_id } : null;
}

// ── The message itself ─────────────────────────────────────────────────────

/**
 * Fetch the message behind a delivery and shape it the way every email in the
 * system is shaped.
 *
 * Headers are also spread as flat top-level keys because that is where
 * `Forwarded Through` reads the forwarding headers (`X-Forwarded-For`,
 * `Delivered-To`, …): Resend sends them in an object, Mailgun flat, and the
 * shared adapter reads them one way.
 */
async function fetchResendEmailPayload(
  api: ResendApi,
  emailId: string,
): Promise<Record<string, unknown>> {
  const email = await fetchReceivedEmail(api, emailId);
  const attachments = await resendAttachments(api, emailId, email);

  const recipient = email.received_for?.[0] ?? email.to?.[0] ?? '';
  const payload: EmailPayload = {
    messageId: email.message_id ?? emailId,
    subject: email.subject ?? '',
    sender: email.from ?? '',
    recipient,
    ...(email.html ? { bodyHtml: email.html } : {}),
    ...(email.text ? { bodyText: email.text } : {}),
    attachments,
  };
  return { ...(email.headers ?? {}), ...payload };
}

/**
 * The attachment list, with a handle that will still resolve tomorrow.
 *
 * The message's own `attachments` are used only as a fallback for their
 * metadata: the listing endpoint is the one that knows sizes, and neither
 * carries bytes.
 */
async function resendAttachments(
  api: ResendApi,
  emailId: string,
  email: ResendReceivedEmail,
): Promise<EmailAttachment[]> {
  const listed = await listReceivedAttachments(api, emailId);
  const source = listed.length > 0 ? listed : (email.attachments ?? []);
  if (source.length > api.maxAttachments) throw new TooManyAttachmentsError(emailId, api.maxAttachments);
  return source.flatMap((attachment): EmailAttachment[] => {
    if (typeof attachment.id !== 'string' || typeof attachment.filename !== 'string') return [];
    return [
      {
        key: resendAttachmentHandle(emailId, attachment.id),
        filename: attachment.filename,
        contentType: attachment.content_type ?? 'application/octet-stream',
        ...(typeof attachment.size === 'number' ? { size: attachment.size } : {}),
      },
    ];
  });
}

export {
  RESEND_RECEIVED_EVENT_TYPE,
  fetchResendEmailPayload,
  readResendEnvelope,
  ATTACHMENT_PAGE_LIMIT,
  DEFAULT_API_BASE_URL,
  DEFAULT_MAX_ATTACHMENTS_PER_EMAIL,
  RESEND_SETTING_DECLARATIONS,
  TooManyAttachmentsError,
  maxAttachmentsFrom,
  fetchReceivedEmail,
  listReceivedAttachments,
  mintAttachmentDownloadUrl,
  parseResendAttachmentHandle,
  resendAttachmentHandle,
  type ResendAttachment,
  type ResendApi,
  type ResendReceivedEnvelope,
  type ResendAttachmentRef,
  type ResendReceivedEmail,
};
