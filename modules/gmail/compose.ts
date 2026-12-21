// Building the RFC 2822 message Gmail sends.
//
// `users.messages.send` takes ONE field: the whole message as base64url bytes.
// There is no "to/subject/body" surface to post — Gmail parses the headers out
// of what we hand it, which means the headers are ours to get right. So this is
// the mirror of `mime.ts`: that one flattens a MIME tree into a record, this one
// assembles a record into a tree.
//
// Hand-rolled rather than pulled in: lf-platform's apps/api has no mail composer (no
// nodemailer, no mimetext), and the subset a send needs — a text part, an
// optional HTML alternative, attachments, and the two reply headers — is a
// hundred lines with no configuration surface. A dependency here would be
// carrying a whole SMTP client to format four headers.

import { WriteNotAppliedError } from 'module-kit/write_outcome';

import { parseAddress, writeAddress, type Address } from './address';
import { refuseOversizeBytes } from './api_client';
import { base64LinesLength, encodeBase64LineBytes, encodeBase64Lines, encodeBase64Url } from './base64';
import { holdsControlCharacter } from './control_characters';
import { encodedWord } from './encoded_word';

const CRLF = '\r\n';

/** Where a header line is folded. RFC 5322 says 78 including the field name. */
const HEADER_LINE = 78;

export interface GmailOutboundAttachment {
  filename: string;
  contentType: string;
  content: Uint8Array;
}

/** A message to send, in the terms the write path speaks. Each address is one
 *  entry (`"Rita Okoye" <rita@…>` or a bare address), the shape
 *  `splitAddressHeader` hands back off a received message, so a reply can
 *  address itself from what it read. Each is parsed into its parts and the
 *  header written from those (`address.ts`). */
export interface GmailOutboundMessage {
  from: string;
  to: string[];
  cc?: string[];
  subject?: string;
  bodyText?: string;
  bodyHtml?: string;
  attachments?: GmailOutboundAttachment[];
  /** The RFC `Message-Id` of the message being replied to — NOT Gmail's own id,
   *  which no mail client has ever seen. */
  inReplyTo?: string;
  /** The conversation's chain, oldest first. The parent's own `References` plus
   *  the parent's `Message-Id` is what a well-behaved client sends. */
  references?: string[];
  date?: Date;
}

/** Overridable so a test can assert a whole message rather than a message with
 *  a random boundary cut out of it. */
export interface ComposeOptions {
  boundary?: () => string;
}

const utf8 = (value: string): Uint8Array => new TextEncoder().encode(value);

function isAscii(value: string): boolean {
  // eslint-disable-next-line no-control-regex
  return /^[\x20-\x7e\t]*$/.test(value);
}

/** Encoding an ASCII header would make it unreadable for no gain. */
function headerText(value: string): string {
  return isAscii(value) ? value : encodedWord(value);
}

/** An address header, folded between addresses when the line gets long. A
 *  continuation line starts with whitespace, which is what makes it a
 *  continuation. */
function addressHeader(name: string, addresses: Address[]): string {
  const encoded = addresses.map(writeAddress);
  const lines: string[] = [];
  let current = `${name}:`;
  for (const address of encoded) {
    const candidate = current === `${name}:` ? `${current} ${address}` : `${current}, ${address}`;
    if (candidate.length > HEADER_LINE && current !== `${name}:`) {
      lines.push(`${current},`);
      current = ` ${address}`;
      continue;
    }
    current = candidate;
  }
  lines.push(current);
  return lines.join(CRLF);
}

function base64Body(value: string): string {
  return encodeBase64Lines(utf8(value));
}

/** Text, or ASCII bytes that are already text: a message is put together from
 *  pieces and written out once, so a file a few MiB long is not copied from one
 *  string into the next at each part it sits inside. */
type Piece = string | Uint8Array;

/** One MIME entity: its own headers, then its body. */
interface Part {
  headers: string[];
  body: Piece[];
}

function textPart(input: { mimeType: string; content: string }): Part {
  return {
    headers: [
      `Content-Type: ${input.mimeType}; charset="UTF-8"`,
      'Content-Transfer-Encoding: base64',
    ],
    // base64 throughout, so a body with an emoji, a 300-character line or a
    // line that happens to start with "From " survives the trip intact.
    body: [base64Body(input.content)],
  };
}

export { holdsControlCharacter };

/** What the composer writes into a header from a value a program gave or an
 *  email carried. */
export type HeaderValues = Pick<GmailOutboundMessage, 'from' | 'to' | 'cc' | 'subject' | 'inReplyTo' | 'references'>;

/** A tab in a subject is one space: a subject taken from an email can hold one
 *  once its folded header is unfolded, and a reply must not fail for it. */
export const subjectText = (subject: string): string => subject.replace(/\t/g, ' ');

function refuseHeader(text: string): never {
  throw new WriteNotAppliedError(`Gmail: ${text} Nothing was sent.`);
}

/** Message ids in angle brackets, separated by spaces. Inside the brackets,
 *  RFC 5322's atext, dots, `@` and square brackets: no quote, parenthesis or
 *  comma, which would open a quoted string or a comment in the header. */
const MESSAGE_ID = "<[A-Za-z0-9!#$%&'*+/=?^_`{|}~.@\\[\\]-]+>";
const MESSAGE_IDS = new RegExp(`^${MESSAGE_ID}(?: ${MESSAGE_ID})*$`);

const ACCEPTED_ADDRESS_FORMS =
  'An entry is one address, written as a@b.example, <a@b.example>, Name <a@b.example>, "Any Name" <a@b.example> or a@b.example (Name): give each address as its own entry.';

function refuseControlCharacters(field: string, values: string[]): void {
  if (values.some(holdsControlCharacter)) refuseHeader(`"${field}" holds a line break or control character.`);
}

/** An entry read into its parts, or the message refused naming the field and
 *  the entry's position, never its text. */
function addressAt(field: string, entry: string, index: number): Address {
  const reading = parseAddress(entry);
  switch (reading.kind) {
    case 'address':
      return reading.address;
    case 'refused':
      return refuseHeader(`entry ${index + 1} of "${field}" is not one address: ${reading.reason}. ${ACCEPTED_ADDRESS_FORMS}`);
    default: {
      const unreachable: never = reading;
      return unreachable;
    }
  }
}

function addressesOf(field: string, entries: string[]): Address[] {
  refuseControlCharacters(field, entries);
  return entries.map((entry, index) => addressAt(field, entry, index));
}

function refuseUnfitIds(field: string, values: string[]): void {
  refuseControlCharacters(field, values);
  if (!values.every((value) => MESSAGE_IDS.test(value))) {
    refuseHeader(`"${field}" holds something other than message ids in angle brackets separated by spaces, such as <id@host>.`);
  }
}

/** The addresses of a message, read into their parts: the header is written
 *  from these, not from the entries. */
export interface MessageAddresses {
  from: Address;
  to: Address[];
  cc: Address[];
}

/**
 * The one check every header value goes through before any file is read or
 * request made: a line break or control character is refused by the field's
 * name (never printing the value), an address entry is one address, and a reply
 * reference is a message id.
 */
export function refuseUnfitHeaders(message: HeaderValues): MessageAddresses {
  refuseControlCharacters('From', [message.from]);
  const from = addressAt('From', message.from, 0);
  const to = addressesOf('To', message.to);
  const cc = addressesOf('Cc', message.cc ?? []);
  if (message.subject !== undefined) refuseControlCharacters('Subject', [subjectText(message.subject)]);
  if (message.inReplyTo !== undefined) refuseUnfitIds('In-Reply-To', [message.inReplyTo]);
  refuseUnfitIds('References', message.references ?? []);
  return { from, to, cc };
}

/** RFC 2045's token: what a type and a subtype are made of. */
const MEDIA_TYPE = /^[A-Za-z0-9!#$%&'*+.^_`{|}~-]+\/[A-Za-z0-9!#$%&'*+.^_`{|}~-]+$/;

/** A charset a mail program can read: RFC 2045's token, the same as a type's. */
const CHARSET_PARAMETER = /^\s*charset\s*=\s*"?([A-Za-z0-9!#$%&'*+.^_`{|}~-]+)"?\s*$/i;

/** The type a file goes out as: its `type/subtype`, with a text file's charset
 *  and no other parameter, or `application/octet-stream` when what was given is
 *  not a type, or is a `multipart` or `message` type, which would need a body of
 *  parts that a file's bytes are not. */
export function mediaTypeOf(contentType: string): string {
  const [head = '', ...parameters] = contentType.split(';');
  const type = head.trim();
  if (!MEDIA_TYPE.test(type) || /^(?:multipart|message)\//i.test(type)) return 'application/octet-stream';
  if (!/^text\//i.test(type)) return type;
  const charset = parameters.map((parameter) => CHARSET_PARAMETER.exec(parameter)?.[1]).find((found) => found !== undefined);
  return charset === undefined ? type : `${type}; charset=${charset}`;
}

/** The last segment of a name that is a path; a name with none left, or only
 *  dots or blanks, is `attachment`. */
export function lastSegmentOf(name: string): string {
  const last = name.slice(name.lastIndexOf('/') + 1);
  return /^[\s.]*$/.test(last) ? 'attachment' : last;
}

function refuseControlCharacter(what: string): never {
  throw new Error(`the ${what} of an attached file holds a control character`);
}

/** RFC 5987's attr-char: what stays as it is in an extended parameter's value. */
const ATTR_CHAR = /[A-Za-z0-9!#$&+.^_`|~-]/;

function percentEncoded(value: string): string {
  return Array.from(utf8(value), (byte) => {
    const character = String.fromCharCode(byte);
    return byte < 0x80 && ATTR_CHAR.test(character) ? character : `%${byte.toString(16).toUpperCase().padStart(2, '0')}`;
  }).join('');
}

/** A `"` or `\` goes out as `_` rather than escaped: a reader that ignores the
 *  escape would end the value early and read the rest as another parameter. */
const quoted = (value: string): string => `"${value.replace(/["\\]/g, '_')}"`;

/**
 * Every header parameter that carries text from outside goes through here.
 *
 * A value outside printable ASCII goes out twice: as RFC 2231's
 * `attribute*=UTF-8''…` (percent encoded, so the header stays 7 bit), and as a
 * plain `attribute="…"` with `_` for each character outside ASCII, which is
 * what a reader that does not know the first form shows.
 */
function parameter(attribute: string, value: string): string {
  if (isAscii(value)) return `${attribute}=${quoted(value)}`;
  const fallback = Array.from(value, (character) => (isAscii(character) ? character : '_')).join('');
  return `${attribute}=${quoted(fallback)}; ${attribute}*=UTF-8''${percentEncoded(value)}`;
}

function attachmentPart(attachment: GmailOutboundAttachment): Part {
  if (holdsControlCharacter(attachment.filename)) refuseControlCharacter('name');
  if (holdsControlCharacter(attachment.contentType)) refuseControlCharacter('content type');
  const name = lastSegmentOf(attachment.filename);
  return {
    headers: [
      `Content-Type: ${mediaTypeOf(attachment.contentType)}; ${parameter('name', name)}`,
      'Content-Transfer-Encoding: base64',
      `Content-Disposition: attachment; ${parameter('filename', name)}`,
    ],
    body: [encodeBase64LineBytes(attachment.content)],
  };
}

function renderPart(part: Part): Piece[] {
  return [`${part.headers.join(CRLF)}${CRLF}${CRLF}`, ...part.body];
}

function multipart(input: { subtype: string; parts: Part[]; boundary: string }): Part {
  const body: Piece[] = [];
  input.parts.forEach((part, index) => {
    body.push(`${index > 0 ? CRLF : ''}--${input.boundary}${CRLF}`, ...renderPart(part));
  });
  body.push(`${CRLF}--${input.boundary}--`);
  return { headers: [`Content-Type: multipart/${input.subtype}; boundary="${input.boundary}"`], body };
}

/** The pieces as one array of bytes, each written once. */
function bytesOfPieces(pieces: Piece[]): Uint8Array {
  const encoded = pieces.map((piece) => (typeof piece === 'string' ? utf8(piece) : piece));
  const total = encoded.reduce((sum, piece) => sum + piece.length, 0);
  refuseOversizeBytes(total);
  const out = new Uint8Array(total);
  let at = 0;
  for (const piece of encoded) {
    out.set(piece, at);
    at += piece.length;
  }
  return out;
}

function defaultBoundary(): string {
  return `=_listen_fire_${crypto.randomUUID().replace(/-/g, '')}`;
}

/**
 * The body of the message, before any attachments: the two alternatives when
 * both were given, otherwise the one that was.
 *
 * `multipart/alternative` is ordered WORST first — a reader picks the last
 * alternative it understands — so the plain text goes before the HTML.
 */
function bodyPart(input: {
  bodyText: string | undefined;
  bodyHtml: string | undefined;
  boundary: () => string;
}): Part {
  const text =
    input.bodyText !== undefined
      ? textPart({ mimeType: 'text/plain', content: input.bodyText })
      : undefined;
  const html =
    input.bodyHtml !== undefined
      ? textPart({ mimeType: 'text/html', content: input.bodyHtml })
      : undefined;
  if (text && html) {
    return multipart({ subtype: 'alternative', parts: [text, html], boundary: input.boundary() });
  }
  if (text) return text;
  if (html) return html;
  // Unreachable through the write path, which refuses a message with no body;
  // kept so this function is honest on its own rather than trusting its caller.
  return textPart({ mimeType: 'text/plain', content: '' });
}

/**
 * Assemble the whole message as the bytes of its RFC 2822 text (ASCII, but for
 * a header a caller gave as it was). The caller base64urls it, because that
 * encoding belongs to Gmail's `raw` field rather than to the message.
 *
 * No `Message-Id` header: Gmail stamps its own on every message it accepts, and
 * a second one is a message two clients disagree about the identity of.
 */
export function buildRfc2822Bytes(
  message: GmailOutboundMessage,
  options: ComposeOptions = {},
): Uint8Array {
  const boundary = options.boundary ?? defaultBoundary;
  const attachments = message.attachments ?? [];

  const addresses = refuseUnfitHeaders(message);
  // Before a body or a file is encoded: the encoded text is the largest thing held.
  const bodies = [message.bodyText, message.bodyHtml].flatMap((body) => (body === undefined ? [] : [utf8(body).length]));
  refuseOversizeBytes([...bodies, ...attachments.map((file) => file.content.length)].reduce((sum, length) => sum + base64LinesLength(length), 0));

  const body = bodyPart({
    bodyText: message.bodyText,
    bodyHtml: message.bodyHtml,
    boundary,
  });
  const root =
    attachments.length > 0
      ? multipart({
          subtype: 'mixed',
          parts: [body, ...attachments.map(attachmentPart)],
          boundary: boundary(),
        })
      : body;

  const headers = [
    addressHeader('From', [addresses.from]),
    addressHeader('To', addresses.to),
    ...(addresses.cc.length > 0 ? [addressHeader('Cc', addresses.cc)] : []),
    `Subject: ${headerText(subjectText(message.subject ?? ''))}`,
    `Date: ${(message.date ?? new Date()).toUTCString()}`,
    ...(message.inReplyTo !== undefined ? [`In-Reply-To: ${message.inReplyTo}`] : []),
    ...(message.references && message.references.length > 0
      ? [`References: ${message.references.join(' ')}`]
      : []),
    'MIME-Version: 1.0',
    ...root.headers,
  ];

  return bytesOfPieces([`${headers.join(CRLF)}${CRLF}${CRLF}`, ...root.body]);
}

/** The same message as text. */
export function buildRfc2822(
  message: GmailOutboundMessage,
  options: ComposeOptions = {},
): string {
  return new TextDecoder().decode(buildRfc2822Bytes(message, options));
}

/** What Gmail's `raw` field takes. */
export function toGmailRaw(rfc2822: string | Uint8Array): string {
  return encodeBase64Url(typeof rfc2822 === 'string' ? utf8(rfc2822) : rfc2822);
}
