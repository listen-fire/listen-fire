// What an email IS, whichever provider carried it: the record and edge ids and
// the payload an email position carries.
//
// Shared: `@lf/resend` and `@lf/mailgun` each hold this file, byte for byte
// the same (scripts/check-email-shared.cjs), so both give a program the same
// fields and edges.

/** Top-level type id for an email record. */
export const EMAIL_RECORD_TYPE_ID = 'email:message';

/** The connection's one edge: each email arriving lands on it. */
export const EMAILS_EDGE = 'Emails';

/** The field an email is routed by: the plus-suffix of the address it was
 *  sent to (`inbox+deals@…` is `deals`), lowercased. Mail sent to the box
 *  itself has the empty key, `e.Key == ""`. */
export const EMAIL_KEY_FIELD = 'Key';

/** What a key a listen names may be: what a plus-suffix can carry once
 *  lowercased (an address's local-part characters, as 0.12 routed them), or
 *  nothing at all for the box itself. */
export const EMAIL_KEY_PATTERN = "^[a-z0-9.!#$%&'*+/=?^_`{|}~-]*$";

/** The landing field naming the inboxes a message was forwarded through. */
export const EMAIL_FORWARDED_THROUGH_FIELD = 'forwardedThrough';

/** Edge id on `email:message` that fans out one position per attachment. */
export const EMAIL_ATTACHMENTS_FIELD = 'attachments';

/** Type id for the per-attachment record (one position per attachment). */
export const EMAIL_ATTACHMENT_TYPE_ID = 'email:attachment';

/** Natural type name for an attachment — the pretty name positions carry.
 *  No system name in a type name (adapters/CLAUDE.md rule 5): the instance is
 *  already email, so the prefix is redundant. The internal `email:attachment`
 *  typeId is unchanged. */
export const EMAIL_ATTACHMENT_DISPLAY_NAME = 'Attachment';

// ── Position payload shape ─────────────────────────────────────────────────
// What `external-record.data` looks like for email positions. Defined
// here so adapter consumers (fixtures, tests) have a single source of truth
// and can construct positions structurally.

/**
 * Inbound email attachment descriptor: `{ key, filename, size }`, with
 * `contentType` because the resource model needs it to tag the FILE
 * resource's MIME type. `url` is the optional stable pointer to the binary
 * content — present when the provider exposes one (Mailgun's storage URL),
 * absent otherwise.
 */
export interface EmailAttachment {
  /** Opaque provider handle — the value the module uses to fetch the
   *  attachment bytes (Mailgun's storage URL, Resend's id pair). Surfaces as
   *  the resource id. */
  key: string;
  /** Display filename, including extension. */
  filename: string;
  /** MIME content-type, e.g. `application/pdf`. */
  contentType: string;
  /** Size in bytes when known. */
  size?: number;
  /** Stable URL when the provider exposes one. */
  url?: string;
}

/**
 * Inbound email payload: narrower and more uniform than the raw webhook
 * payloads, which carry many provider-specific fields.
 */
export interface EmailPayload {
  /** Provider-supplied message identifier (RFC 5322 Message-Id when
   *  available; falls back to a provider-specific id). */
  messageId: string;
  /** Subject line. */
  subject: string;
  /** RFC 5322 "From" header value. */
  sender: string;
  /** Primary recipient (the "To" the provider routed on). */
  recipient: string;
  /** HTML body. Optional — plain-only emails omit it. */
  bodyHtml?: string;
  /** Plain-text body. Optional — HTML-only emails omit it (the adapter
   *  converts on demand). */
  bodyText?: string;
  /** Attachments — zero or more. */
  attachments: EmailAttachment[];
}
