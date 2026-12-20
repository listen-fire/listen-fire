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

import { CredentialRefusedError } from 'module-kit/adapter_protocol';
import type { AdapterModuleDefinition } from 'module-kit/define';

import { BODY_TEXT_CHARACTERS_DEFAULT, BODY_TEXT_CHARACTERS_MOST } from './html_text';
import type { EmailAttachment, EmailPayload } from './types';

const DEFAULT_API_BASE_URL = 'https://api.resend.com';

/** What one call to Resend's receiving API takes. */
interface ResendApi {
  apiKey: string;
  baseUrl: string;
  fetch: typeof fetch;
  /** The most attachments of one email whose files this module reads. */
  maxAttachments: number;
  /** The most pages of an email's attachment listing one read takes (`attachment_pages`). */
  attachmentPages: number;
}

/** Resend paginates the attachment listing, up to this many entries a page. */
const ATTACHMENT_PAGE_LIMIT = 100;

/** `attachment_pages`: the most pages of an email's attachment listing one read takes (100). With `max_attachments_per_email` at its 50 the listing ends within one page, so this is out of reach until that is raised past 100 times this many. */
const DEFAULT_ATTACHMENT_PAGES = 100;
const MOST_ATTACHMENT_PAGES = 10_000;

/** `max_attachments_per_email`: how many of an email's attachments, from the first, can be read as files (50). Every attachment Resend lists arrives in the record; reading one past this count fails by name and makes no request. Reading one of the first lists the email's attachments again, up to that count, so the calls a read makes are bounded by it. */
const DEFAULT_MAX_ATTACHMENTS_PER_EMAIL = 50;

/** `signature_max_age_seconds`: how far a delivery's signed time may be from the module's clock, in either direction (300). */
const DEFAULT_SIGNATURE_MAX_AGE_SECONDS = 300;

/** `read_retry_seconds`: the most time the reads of one call spend waiting to try again after Resend slowed them down or failed (20 s). Resend's door reads the email before it answers a notification, so this is the most a vendor outage holds that notification up. */
const DEFAULT_READ_RETRY_SECONDS = 20;

/** The settings an install may give, all optional. */
const RESEND_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  { name: 'max_attachments_per_email', label: 'Most attachments of one email whose files can be read (50)', optional: true },
  { name: 'attachment_pages', label: `Most pages of 100 an email's attachment listing may take, 1 to ${MOST_ATTACHMENT_PAGES} (${DEFAULT_ATTACHMENT_PAGES})`, optional: true },
  { name: 'signature_max_age_seconds', label: 'Seconds a delivery\'s signed time may differ from this clock (300)', optional: true },
  { name: 'body_text_characters', label: `Most characters of text made from an email that has only an HTML body, 1 to ${BODY_TEXT_CHARACTERS_MOST} (${BODY_TEXT_CHARACTERS_DEFAULT})`, optional: true },
  { name: 'read_retry_seconds', label: 'Most seconds one call waits to read Resend again after a slow down or an error (20)', optional: true },
];

/** The waiting limit from an install's settings, in milliseconds. A value that is not a whole number of at least 1 throws, naming the setting: it is never replaced by the default. */
function readRetryMsFrom(settings: Readonly<Record<string, string | undefined>>): number {
  const raw = settings['read_retry_seconds'];
  if (raw === undefined) return DEFAULT_READ_RETRY_SECONDS * 1000;
  const seconds = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(seconds) || seconds < 1) {
    throw new Error(`@lf/resend: the setting read_retry_seconds must be a whole number, at least 1; it is ${JSON.stringify(raw)}.`);
  }
  return seconds * 1000;
}

/** The limit from an install's settings. A value that is not a whole number of at least 1 throws, naming the setting: it is never replaced by the default. */
function signatureMaxAgeFrom(settings: Readonly<Record<string, string | undefined>>): number {
  const raw = settings['signature_max_age_seconds'];
  if (raw === undefined) return DEFAULT_SIGNATURE_MAX_AGE_SECONDS;
  const seconds = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(seconds) || seconds < 1) {
    throw new Error(`@lf/resend: the setting signature_max_age_seconds must be a whole number of seconds, at least 1; it is ${JSON.stringify(raw)}.`);
  }
  return seconds;
}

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

/** The limit from an install's settings. A value that is not a whole number from 1 to the most throws, naming the setting: it is never replaced by the default. */
function attachmentPagesFrom(settings: Readonly<Record<string, string | undefined>>): number {
  const raw = settings['attachment_pages'];
  if (raw === undefined) return DEFAULT_ATTACHMENT_PAGES;
  const count = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(count) || count < 1 || count > MOST_ATTACHMENT_PAGES) {
    throw new Error(`@lf/resend: the setting attachment_pages must be a whole number from 1 to ${MOST_ATTACHMENT_PAGES}; it is ${JSON.stringify(raw)}.`);
  }
  return count;
}

/** The limit from an install's settings. A value that is not a whole number from 1 to the most throws, naming the setting: it is never replaced by the default. */
export function bodyTextCharactersFrom(settings: Readonly<Record<string, string | undefined>>): number {
  const raw = settings['body_text_characters'];
  if (raw === undefined) return BODY_TEXT_CHARACTERS_DEFAULT;
  const count = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(count) || count < 1 || count > BODY_TEXT_CHARACTERS_MOST) {
    throw new Error(`@lf/resend: the setting body_text_characters must be a whole number from 1 to ${BODY_TEXT_CHARACTERS_MOST}; it is ${JSON.stringify(raw)}.`);
  }
  return count;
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

/** An entry of Resend's list that has no file to fetch. It stays in the record, under its place, and fails by name when read. */
interface ResendUnreadableAttachment {
  /** The entry's place in the email's list, from 1. */
  place: number;
  filename: string;
  content_type?: string;
  size?: number;
  problem: UnreadableProblem;
}

type UnreadableProblem = 'no-id' | 'not-an-object';

/** What the list gives for one entry. */
type ResendListEntry = ResendAttachment | ResendUnreadableAttachment;

function isUnreadable(entry: ResendListEntry): entry is ResendUnreadableAttachment {
  return 'problem' in entry;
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
  attachments?: ResendListEntry[];
}

async function getJson(api: ResendApi, path: string): Promise<unknown> {
  const url = `${api.baseUrl}${path}`;
  const res = await api.fetch(url, { headers: { Authorization: `Bearer ${api.apiKey}` } });
  if (res.status === 401) {
    throw new CredentialRefusedError(`Resend ${path} was refused (401): Resend refused the API key; update the credential's apiKey.`);
  }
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

/** `position` is the entry's place in the email's list, from 1: an attachment with no file name is called `attachment-<position>`. An entry with no id, or that is not an object, is kept as an unreadable one, never dropped. */
function readAttachment(value: unknown, position: number): ResendListEntry {
  const raw = asRecord(value);
  const id = str(raw.id);
  const filename = str(raw.filename) ?? `attachment-${position}`;
  const rest = {
    ...(str(raw.content_type) !== undefined ? { content_type: str(raw.content_type) } : {}),
    ...(typeof raw.size === 'number' ? { size: raw.size } : {}),
  };
  if (id === undefined) {
    const isObject = value !== null && typeof value === 'object' && !Array.isArray(value);
    return { place: position, filename, ...rest, problem: isObject ? 'no-id' : 'not-an-object' };
  }
  return {
    id,
    filename,
    ...rest,
    ...(str(raw.content_disposition) !== undefined
      ? { content_disposition: str(raw.content_disposition) }
      : {}),
    ...(str(raw.content_id) !== undefined ? { content_id: str(raw.content_id) } : {}),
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
    attachments: (Array.isArray(raw.attachments) ? raw.attachments : []).map((entry, at) => readAttachment(entry, at + 1)),
  };
}

/**
 * Visits the entries of a received message's attachment listing in order, each with its place from 1, following the pages until `visit` answers true or the listing ends. A listing that is still going after the page ceiling, or says more follows when its last entry has no id to continue from, fails by name: a list that stops short is never returned.
 */
async function eachListedAttachment(api: ResendApi, emailId: string, visit: (entry: ResendListEntry, place: number) => boolean): Promise<void> {
  let place = 0;
  let after: string | undefined;
  // Bounded by the page ceiling so a provider that never stops handing back a
  // cursor cannot spin here forever.
  for (let page = 0; page < api.attachmentPages; page += 1) {
    const query = new URLSearchParams({ limit: String(ATTACHMENT_PAGE_LIMIT) });
    if (after !== undefined) query.set('after', after);
    const body = asRecord(
      await getJson(
        api,
        `/emails/receiving/${encodeURIComponent(emailId)}/attachments?${query.toString()}`,
      ),
    );
    const data = Array.isArray(body.data) ? body.data : [];
    let last: ResendListEntry | undefined;
    for (const raw of data) {
      place += 1;
      last = readAttachment(raw, place);
      if (visit(last, place)) return;
    }
    if (body.has_more !== true) return;
    if (last === undefined || isUnreadable(last)) {
      throw new Error(`resend: the attachment listing of email ${emailId} says more follows, but its last entry has no id to continue from, so it was cut off rather than kept short.`);
    }
    after = last.id;
  }
  throw new Error(`resend: the attachment listing of email ${emailId} was still going after ${api.attachmentPages} pages, so it was cut off rather than kept short. Raise the setting attachment_pages (now ${api.attachmentPages}) to read more.`);
}

/** Every entry of a received message's attachment list, in order. */
async function listReceivedAttachments(api: ResendApi, emailId: string): Promise<ResendListEntry[]> {
  const entries: ResendListEntry[] = [];
  await eachListedAttachment(api, emailId, (entry) => {
    entries.push(entry);
    return false;
  });
  return entries;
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

/** Why a listed attachment has no file to read: it is past the limit, or its entry is not one that can be fetched. */
type UnreadableReason = { kind: 'over-limit'; limit: number } | { kind: UnreadableProblem };

interface ResendUnreadableRef {
  emailId: string;
  place: number;
  reason: UnreadableReason;
}

const UNREADABLE_PREFIX = 'resend-unreadable:';

/** The handle of a listed attachment that cannot be read. It names the email and the place, so a read fails by name without a request. */
function resendUnreadableHandle(ref: ResendUnreadableRef): string {
  const fields = new URLSearchParams({ email: ref.emailId, place: String(ref.place), kind: ref.reason.kind });
  if (ref.reason.kind === 'over-limit') fields.set('limit', String(ref.reason.limit));
  return `${UNREADABLE_PREFIX}${fields.toString()}`;
}

/** Read an unreadable handle back, or null when the handle is not one this module made. */
function parseResendUnreadableHandle(handle: string): ResendUnreadableRef | null {
  if (!handle.startsWith(UNREADABLE_PREFIX)) return null;
  const fields = new URLSearchParams(handle.slice(UNREADABLE_PREFIX.length));
  const emailId = fields.get('email');
  const place = Number(fields.get('place'));
  const kind = fields.get('kind');
  if (emailId === null || !Number.isSafeInteger(place) || place < 1) return null;
  if (kind === 'no-id' || kind === 'not-an-object') return { emailId, place, reason: { kind } };
  const limit = Number(fields.get('limit'));
  if (kind === 'over-limit' && Number.isSafeInteger(limit) && limit >= 1) return { emailId, place, reason: { kind, limit } };
  return null;
}

/** A LIVE download URL for a stored handle, minted now. Only the first `maxAttachments` entries are read, so a read lists at most that many entries' worth of pages. */
async function mintAttachmentDownloadUrl(api: ResendApi, ref: ResendAttachmentRef): Promise<string> {
  let found: ResendAttachment | undefined;
  await eachListedAttachment(api, ref.emailId, (entry, place) => {
    if (!isUnreadable(entry) && entry.id === ref.attachmentId) {
      found = entry;
      return true;
    }
    return place >= api.maxAttachments;
  });
  if (found?.download_url === undefined) {
    throw new Error(
      `Resend no longer lists attachment ${ref.attachmentId} on email ${ref.emailId}.`,
    );
  }
  return found.download_url;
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
  return typeof data.email_id === 'string' && data.email_id.length > 0 ? { email_id: data.email_id } : null;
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
  return source.map((entry, at): EmailAttachment => {
    const place = at + 1;
    const key = isUnreadable(entry)
      ? resendUnreadableHandle({ emailId, place, reason: { kind: entry.problem } })
      : place > api.maxAttachments
        ? resendUnreadableHandle({ emailId, place, reason: { kind: 'over-limit', limit: api.maxAttachments } })
        : resendAttachmentHandle(emailId, entry.id);
    return {
      key,
      filename: entry.filename,
      contentType: entry.content_type ?? 'application/octet-stream',
      ...(typeof entry.size === 'number' ? { size: entry.size } : {}),
    };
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
  maxAttachmentsFrom,
  attachmentPagesFrom,
  signatureMaxAgeFrom,
  DEFAULT_SIGNATURE_MAX_AGE_SECONDS,
  readRetryMsFrom,
  fetchReceivedEmail,
  listReceivedAttachments,
  mintAttachmentDownloadUrl,
  parseResendAttachmentHandle,
  resendAttachmentHandle,
  parseResendUnreadableHandle,
  type ResendAttachment,
  type ResendUnreadableAttachment,
  type ResendListEntry,
  type ResendApi,
  type ResendReceivedEnvelope,
  type ResendAttachmentRef,
  type ResendUnreadableRef,
  type ResendReceivedEmail,
};
