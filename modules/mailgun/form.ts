// A Mailgun form post: the message it carries, and the signature that proves
// Mailgun sent it. Every refusal is final — a bad signature never becomes good
// — so none of them answers with a code Mailgun would retry.

import type { AdapterModuleDefinition } from 'module-kit/define';
import { sha256, toHex, utf8 } from 'module-kit/hashing';
import { hmacSha256Hex, sameText } from 'module-kit/inbound';

import { BODY_TEXT_CHARACTERS_DEFAULT, BODY_TEXT_CHARACTERS_MOST } from './html_text';
import type { EmailAttachment, EmailPayload } from './types';

/** The handle of an attachment the post listed with no link. */
export const NO_ATTACHMENT_LINK = 'mailgun:no-link';

/** The handle of a list entry that is not an object, so has no link to read. */
export const NOT_AN_ATTACHMENT_ENTRY = 'mailgun:not-an-object';

/** The form fields Mailgun signs a post with. They prove the post; they are not
 *  the email, so no record carries them and a kept request drops them. */
export const MAILGUN_SIGNING_FIELDS = ['token', 'timestamp', 'signature'] as const;

/** A Mailgun form without its signing fields: the email's own fields. */
export function withoutMailgunSigning(form: Record<string, unknown>): Record<string, unknown> {
  const own = { ...form };
  for (const field of MAILGUN_SIGNING_FIELDS) delete own[field];
  return own;
}

export interface MailgunSignature {
  signature: string;
  token: string;
  timestamp: string;
}

function nonEmpty(value: unknown): string | undefined {
  return typeof value === 'string' && value.length > 0 ? value : undefined;
}

/** The signature a Mailgun form post carries; null when the post has no
 *  sender, which every message Mailgun posts has. */
export function readMailgunSignature(form: Record<string, unknown>): MailgunSignature | null {
  if (nonEmpty(form['sender']) === undefined) return null;
  return {
    signature: nonEmpty(form['signature']) ?? '',
    token: nonEmpty(form['token']) ?? '',
    timestamp: nonEmpty(form['timestamp']) ?? '',
  };
}

/** HMAC-SHA256(signing key, timestamp + token) as hex, the signature Mailgun
 *  sends. A signature of the wrong length is a wrong signature, never an
 *  error: a throw is a 500 that invites a redelivery of a payload that will
 *  never verify. */
export function mailgunSignatureVerifies(message: MailgunSignature, signingKey: string): boolean {
  return sameText(hmacSha256Hex(signingKey, message.timestamp + message.token), message.signature);
}

/** `signature_max_age_seconds`: how far a post's signed time may be from the module's clock, in either direction (300). */
export const DEFAULT_SIGNATURE_MAX_AGE_SECONDS = 300;

/** The settings an install may give, all optional. */
export const MAILGUN_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  { name: 'signature_max_age_seconds', label: 'Seconds a post\'s signed time may differ from this clock (300)', optional: true },
  { name: 'body_text_characters', label: `Most characters of text made from an email that has only an HTML body, 1 to ${BODY_TEXT_CHARACTERS_MOST} (${BODY_TEXT_CHARACTERS_DEFAULT})`, optional: true },
];

/** The limit from an install's settings. A value that is not a whole number of at least 1 throws, naming the setting: it is never replaced by the default. */
export function signatureMaxAgeFrom(settings: Readonly<Record<string, string | undefined>>): number {
  const raw = settings['signature_max_age_seconds'];
  if (raw === undefined) return DEFAULT_SIGNATURE_MAX_AGE_SECONDS;
  const seconds = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(seconds) || seconds < 1) {
    throw new Error(`@lf/mailgun: the setting signature_max_age_seconds must be a whole number of seconds, at least 1; it is ${JSON.stringify(raw)}.`);
  }
  return seconds;
}

/** The limit from an install's settings. A value that is not a whole number from 1 to the most throws, naming the setting: it is never replaced by the default. */
export function bodyTextCharactersFrom(settings: Readonly<Record<string, string | undefined>>): number {
  const raw = settings['body_text_characters'];
  if (raw === undefined) return BODY_TEXT_CHARACTERS_DEFAULT;
  const count = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(count) || count < 1 || count > BODY_TEXT_CHARACTERS_MOST) {
    throw new Error(`@lf/mailgun: the setting body_text_characters must be a whole number from 1 to ${BODY_TEXT_CHARACTERS_MOST}; it is ${JSON.stringify(raw)}.`);
  }
  return count;
}

/** Why a post's signed time is too far from the clock, or undefined when it is within `maxAgeSeconds`. Strict: only digits are a time. */
export function signatureAgeRefusal(timestamp: string, options: { nowSeconds: number; maxAgeSeconds: number }): string | undefined {
  const raise = `If this machine's clock is wrong, raise the connection's setting signature_max_age_seconds.`;
  const signedAt = /^[0-9]+$/.test(timestamp) ? Number(timestamp) : NaN;
  if (!Number.isSafeInteger(signedAt)) return `The signed time on this post is not a whole number of seconds since 1970. ${raise}`;
  const age = options.nowSeconds - signedAt;
  if (Math.abs(age) <= options.maxAgeSeconds) return undefined;
  const when = age > 0 ? `${age} seconds ago` : `${-age} seconds in the future`;
  return `The signature on this post was made ${when}, and the limit is ${options.maxAgeSeconds} seconds. ${raise}`;
}

/**
 * Map a Mailgun form post onto the `EmailPayload` the adapter describes
 * (`bodyText`, `bodyHtml`, `messageId`, typed `attachments`, …), merged over
 * the raw form so Mailgun's own keys stay readable. Mailgun puts the body at
 * `body-plain`, where nothing the adapter describes would read it.
 */
export function normaliseInboundEmailPayload(
  raw: Record<string, unknown>,
): Record<string, unknown> {
  const str = (v: unknown): string | undefined =>
    typeof v === 'string' && v.length > 0 ? v : undefined;

  const attachments: EmailAttachment[] = (() => {
    const value = raw['attachments'];
    const parsed =
      typeof value === 'string'
        ? (() => {
            try {
              return JSON.parse(value);
            } catch {
              return [];
            }
          })()
        : value;
    if (!Array.isArray(parsed)) return [];
    return parsed.flatMap((entry, at): EmailAttachment[] => {
      // Kept in its place, never left out: its read says what was wrong with it.
      if (entry === null || typeof entry !== 'object' || Array.isArray(entry)) {
        return [{ key: NOT_AN_ATTACHMENT_ENTRY, filename: `attachment-${at + 1}`, contentType: 'application/octet-stream' }];
      }
      const att = entry as Record<string, unknown>;
      const url = str(att['url']);
      // An attachment with no name is kept under its place in the list, from 1.
      const filename = str(att['name']) ?? str(att['filename']) ?? `attachment-${at + 1}`;
      return [
        {
          // The sender's filename is never a handle: an entry with no link has nothing to fetch, and fails by name when read.
          key: url ?? NO_ATTACHMENT_LINK,
          filename,
          contentType: str(att['content-type']) ?? str(att['contentType']) ?? 'application/octet-stream',
          ...(typeof att['size'] === 'number' ? { size: att['size'] } : {}),
          ...(url !== undefined ? { url } : {}),
        },
      ];
    });
  })();

  const normalised: Partial<EmailPayload> = {
    messageId: str(raw['Message-Id']) ?? str(raw['messageId']) ?? '',
    subject: str(raw['subject']) ?? '',
    sender: str(raw['sender']) ?? str(raw['from']) ?? '',
    recipient: str(raw['recipient']) ?? '',
    ...(str(raw['body-html']) !== undefined || str(raw['bodyHtml']) !== undefined
      ? { bodyHtml: str(raw['body-html']) ?? str(raw['bodyHtml']) }
      : {}),
    // Prefer the full plain body; fall back to Mailgun's reply-stripped
    // text, then to a payload that already carries the contract shape.
    ...(str(raw['body-plain']) ?? str(raw['stripped-text']) ?? str(raw['bodyText'])
      ? { bodyText: str(raw['body-plain']) ?? str(raw['stripped-text']) ?? str(raw['bodyText']) }
      : {}),
    attachments,
  };

  return { ...raw, ...normalised };
}


function textOf(value: unknown): string {
  return typeof value === 'string' ? value : '';
}

/**
 * The identity of the email a post carries: a digest of the email's own
 * content, never of the post's timestamp, token or signature (those change on
 * each delivery of one email) and never of the attachment links (which may).
 * The sender writes the Message-ID, so it cannot be the identity alone: two
 * different emails sharing one would be one arrival. Mailgun's field that
 * stays the same across its own retries is not known, so a retry of one email
 * has one identity only while these fields stay as posted.
 */
export function mailgunEmailIdentity(payload: Record<string, unknown>): string {
  const attachments = Array.isArray(payload['attachments']) ? payload['attachments'] : [];
  const own = [
    textOf(payload['messageId']),
    textOf(payload['sender']),
    textOf(payload['recipient']),
    textOf(payload['subject']),
    textOf(payload['Date'] ?? payload['date']),
    textOf(payload['bodyText']),
    textOf(payload['bodyHtml']),
    attachments.map((entry: unknown) => {
      if (entry === null || typeof entry !== 'object') return ['', null];
      const filename = 'filename' in entry ? entry.filename : undefined;
      const size = 'size' in entry ? entry.size : undefined;
      return [textOf(filename), typeof size === 'number' ? size : null];
    }),
  ];
  return `mailgun-${toHex(sha256(utf8(JSON.stringify(own))))}`;
}

/** What a refused post tells its operator when the route sends files inline. */
export const INLINE_FILES_REFUSAL =
  `This route posts the email's files inline in the form. This module reads attachments stored at Mailgun, from the links in the post's attachments list, so it started no run and kept none of the files. In Mailgun, change the route's action from forward to store, with this address as its notify URL.`;

/** Whether the post's content type is a multipart form, which is how a forward route sends files inline and which this module cannot read. */
export function isMultipartPost(contentType: string | undefined): boolean {
  return contentType !== undefined && /^\s*multipart\//i.test(contentType);
}

/**
 * Why a signed post cannot be kept whole, or undefined: an attachments list that is not a readable list is refused, never run as an email that lost its files. A post with no list is an email with no files; no field of Mailgun's that counts files is known, so none is read.
 */
export function inlineFilesRefusal(form: Record<string, unknown>): string | undefined {
  const listed = nonEmpty(form['attachments']);
  if (listed === undefined) return undefined;
  let parsed: unknown;
  try {
    parsed = JSON.parse(listed);
  } catch {
    return `The post's attachments list is not JSON this module can read, so it started no run and kept none of the files.`;
  }
  return Array.isArray(parsed) ? undefined : `The post's attachments list is not a list, so it started no run and kept none of the files.`;
}
