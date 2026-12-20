// Turning a Gmail message into the record a movement reads.
//
// Gmail hands back a MIME TREE, not a message: the headers are a list of
// name/value pairs, the body is base64url somewhere inside a nest of parts, and
// the attachments are the parts that happen to carry a filename. Everything
// that knows about that shape lives here, so the adapter above reads a flat
// record and the decoding is testable without a network or a graph.

import type { GmailMessage, GmailPart } from './api_client';
import { decodeBase64 } from './base64';
import { htmlText } from './html_text';

/** One file hanging off a message. The bytes are NOT here — Gmail serves them
 *  from their own endpoint, keyed by this id, so a movement that never opens a
 *  file never fetches one. */
export interface GmailAttachmentRef {
  attachmentId: string;
  /** The message the attachment belongs to — half of the fetch's key, carried
   *  so an attachment position is self-sufficient. */
  messageId: string;
  filename: string;
  contentType: string;
  size?: number;
}

/** A Gmail message flattened to the facts a movement reads. */
export interface GmailMessageRecord {
  id: string;
  threadId: string | null;
  /**
   * The RFC `Message-Id` header — the identity every OTHER mail system knows
   * this message by, and the only value `In-Reply-To` can carry. Gmail's own
   * `id` is a Gmail-internal handle no mail client has ever seen, so a reply
   * built from it threads nowhere. Carried on the record rather than described
   * as a field: it is currency for the reply path, not something an author
   * reads.
   */
  rfcMessageId: string | null;
  /** The `References` chain this message carried, oldest first. A reply extends
   *  it rather than starting a new one, which is how a client that does not
   *  know Gmail's thread ids still draws the conversation. */
  rfcReferences: string[];
  subject: string | null;
  from: string | null;
  to: string[];
  cc: string[];
  /** The sender's bare address in lower case; null when the header holds none. */
  fromAddress: string | null;
  /** One bare lower case address per parsable entry of `To` / `Cc`. */
  toAddresses: string[];
  ccAddresses: string[];
  /** The message's own timestamp as an ISO instant. */
  date: string | null;
  snippet: string | null;
  bodyText: string | null;
  bodyHtml: string | null;
  /** The normalised body — plain text, derived from the HTML when only HTML
   *  arrived. What an author means by "the body". */
  body: string;
  labels: string[];
  hasAttachments: boolean;
  attachments: GmailAttachmentRef[];
}

function decodeBase64Url(data: string | null | undefined): string {
  if (!data) return '';
  return new TextDecoder('utf-8', { ignoreBOM: true }).decode(decodeBase64(data));
}

/** A header's value, matched case-insensitively — Gmail preserves whatever
 *  casing the sender used, and senders disagree. */
function header(part: GmailPart | null | undefined, name: string): string | null {
  const wanted = name.toLowerCase();
  for (const entry of part?.headers ?? []) {
    if ((entry.name ?? '').toLowerCase() === wanted) {
      const value = entry.value ?? '';
      return value === '' ? null : value;
    }
  }
  return null;
}

/**
 * Split an address header into its addresses.
 *
 * A comma inside a quoted display name (`"Doe, Jane" <jane@…>`) or inside a
 * comment (`rita@acme.com (Acme, Inc.)`) separates nothing, and a backslash
 * inside either escapes the next character (`"a \" b" <z@…>`), so the split
 * tracks all three rather than calling `split(',')`.
 */
export function splitAddressHeader(raw: string | null): string[] {
  if (raw === null) return [];
  const addresses: string[] = [];
  let current = '';
  let quoted = false;
  let commentDepth = 0;
  let escaped = false;
  for (const char of raw) {
    if (escaped) {
      escaped = false;
    } else if (char === '\\' && (quoted || commentDepth > 0)) {
      escaped = true;
    } else if (char === '"' && commentDepth === 0) {
      quoted = !quoted;
    } else if (!quoted && char === '(') {
      commentDepth += 1;
    } else if (!quoted && char === ')' && commentDepth > 0) {
      commentDepth -= 1;
    } else if (char === ',' && !quoted && commentDepth === 0) {
      if (current.trim() !== '') addresses.push(current.trim());
      current = '';
      continue;
    }
    current += char;
  }
  if (current.trim() !== '') addresses.push(current.trim());
  return addresses;
}

/**
 * The address an address header entry routes on: no display name, no angle
 * brackets, no comment, no surrounding space, lower case. A quoted local part
 * (`"odd local"@acme.com`) keeps its quotes. Null for an entry with no
 * parsable address (an empty entry, a group's name or its trailing `;`), which
 * then contributes nothing.
 */
export function addressOfEntry(entry: string): string | null {
  const withoutComments = entry.replace(/\((?:[^()\\]|\\.)*\)/g, ' ');
  const bracketed = /<([^<>]*)>\s*$/.exec(withoutComments)?.[1];
  const candidate = (bracketed ?? withoutComments).trim().toLowerCase();
  return /^(?:"(?:[^"\\]|\\.)*"|[^\s<>",:;()]+)@[^\s<>",:;()@]+$/.test(candidate) ? candidate : null;
}

/** The addresses of an address header, one per entry that has one. */
function addressesOf(raw: string | null): string[] {
  return splitAddressHeader(raw).flatMap((entry) => addressOfEntry(entry) ?? []);
}

/** Whether a part IS a file rather than a rendering of the message. A part with
 *  a filename is an attachment even when its type is `text/plain` — an attached
 *  `.txt` must not become the body. */
function isAttachment(part: GmailPart): boolean {
  return (part.filename ?? '') !== '';
}

interface Walked {
  text: string[];
  html: string[];
  attachments: Omit<GmailAttachmentRef, 'messageId'>[];
}

/**
 * Walk the MIME tree once, collecting the two body alternatives and the files.
 *
 * Depth-first in document order, so a `multipart/alternative` contributes its
 * text and its html to their own lists and the caller picks between them —
 * rather than the walk deciding, which is how a nested forward loses its body.
 */
function walk(part: GmailPart | null | undefined, into: Walked): void {
  if (!part) return;
  if (isAttachment(part)) {
    const attachmentId = part.body?.attachmentId ?? null;
    if (attachmentId !== null) {
      into.attachments.push({
        attachmentId,
        filename: part.filename ?? '',
        contentType: part.mimeType ?? 'application/octet-stream',
        ...(typeof part.body?.size === 'number' ? { size: part.body.size } : {}),
      });
    }
    // An attachment's own sub-parts are the attached message's, never this
    // one's — a forwarded `message/rfc822` would otherwise donate its body.
    return;
  }

  const mime = (part.mimeType ?? '').toLowerCase();
  const data = part.body?.data;
  if (data) {
    if (mime === 'text/plain') into.text.push(decodeBase64Url(data));
    else if (mime === 'text/html') into.html.push(decodeBase64Url(data));
  }

  for (const child of part.parts ?? []) walk(child, into);
}

function stripHtml(html: string, cap: number | undefined): string {
  try {
    return htmlText(html, cap === undefined ? {} : { cap });
  } catch {
    return html;
  }
}

/** The instant Gmail records for the message. `internalDate` is epoch
 *  milliseconds as a string; the `Date` header is the sender's claim and is
 *  only the fallback. */
function messageDate(message: GmailMessage): string | null {
  const internal = Number(message.internalDate ?? '');
  if (Number.isFinite(internal) && internal > 0) return new Date(internal).toISOString();
  const sent = header(message.payload, 'Date');
  if (sent === null) return null;
  const parsed = Date.parse(sent);
  return Number.isNaN(parsed) ? null : new Date(parsed).toISOString();
}

/** Flatten one Gmail message into the record the adapter publishes. */
export function decodeGmailMessage(message: GmailMessage, options: { bodyTextCharacters?: number } = {}): GmailMessageRecord {
  const collected: Walked = { text: [], html: [], attachments: [] };
  walk(message.payload, collected);

  const bodyText = collected.text.join('\n').trim();
  const bodyHtml = collected.html.join('\n').trim();
  const body = bodyText !== '' ? bodyText : bodyHtml !== '' ? stripHtml(bodyHtml, options.bodyTextCharacters) : '';

  const attachments: GmailAttachmentRef[] = collected.attachments.map((attachment) => ({
    ...attachment,
    messageId: message.id,
  }));

  return {
    id: message.id,
    threadId: message.threadId ?? null,
    rfcMessageId: header(message.payload, 'Message-Id'),
    rfcReferences: (header(message.payload, 'References') ?? '').split(/\s+/).filter((id) => id !== ''),
    subject: header(message.payload, 'Subject'),
    from: header(message.payload, 'From'),
    to: splitAddressHeader(header(message.payload, 'To')),
    cc: splitAddressHeader(header(message.payload, 'Cc')),
    fromAddress: addressesOf(header(message.payload, 'From'))[0] ?? null,
    toAddresses: addressesOf(header(message.payload, 'To')),
    ccAddresses: addressesOf(header(message.payload, 'Cc')),
    date: messageDate(message),
    snippet: message.snippet ?? null,
    bodyText: bodyText === '' ? null : bodyText,
    bodyHtml: bodyHtml === '' ? null : bodyHtml,
    body,
    labels: message.labelIds ?? [],
    hasAttachments: attachments.length > 0,
    attachments,
  };
}
