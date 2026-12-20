// The email adapter: an inbound email as a source. Source-only: there is no
// email target that takes records. Body and attachments are reached
// explicitly — body via the `Body` field, files via the `-[:Attachments]->`
// edge.
//
// Position payload shape: `external-record` with `recordType === 'email'`
// and `data` matching `EmailPayload` (`types.ts`) — what the module's door
// builds from its provider's wire shape (`emailArrival`).
//
// The one thing it needs from outside is a stored attachment's bytes, which
// take the provider's key: its sources say how (`index.ts` builds them from
// the module context).
//
// Shared: `@lf/resend` and `@lf/mailgun` each hold this file, byte for byte
// the same (scripts/check-email-shared.cjs). The module's own `manifest.ts`
// names it.

import { htmlText as htmlToText } from './html_text';

import type {
  Adapter,
  EdgesFromResult,
  FileRef,
  GetRelatedInput,
  RelatedResult,
} from 'movement-engine/public/adapter';
import type {
  SchemaEntryPoint,
  SchemaTypeDescriptor,
  SourcePosition,
} from 'movement-engine/public/catalog';
import type { Arrival } from 'engine-contracts';
import type { ResolvedFileSource } from 'module-kit/define';

import { fileHandle, ownedFileSource } from 'engine-contracts/adapter';
import { uniformWalk } from 'module-kit/adapter/hop';
import { META_RECORD_TYPE, makeUnstablePosition, positionData } from 'movement-engine/public/catalog';
import { BaseAdapter } from 'module-kit/adapter/base';
import { inboxKeyOf, parseEmailAddress } from './address';
import { EMAIL_MANIFEST } from './manifest';
import {
  EMAILS_EDGE,
  EMAIL_FORWARDED_THROUGH_FIELD,
  EMAIL_KEY_FIELD,
  EMAIL_KEY_PATTERN,
  EMAIL_ATTACHMENTS_FIELD,
  EMAIL_ATTACHMENT_DISPLAY_NAME,
  EMAIL_ATTACHMENT_TYPE_ID,
  EMAIL_RECORD_TYPE_ID,
  type EmailAttachment,
  type EmailPayload,
} from './types';

/** What the adapter needs from its host. */
export interface EmailSources {
  /** The bytes behind a stored attachment handle, from the provider that
   *  stored it (`attachments.ts`): the provider's response body and the size
   *  it states, which the kit stores through the host's file door. */
  fetchAttachment(handle: string): Promise<ResolvedFileSource>;
  /** The install's `body_text_characters`; throws, naming it, when the setting is bad. Absent: the default. */
  bodyTextCharacters?(): number;
}

// ── Adapter ────────────────────────────────────────────────────────────────

/**
 * Translation-graph adapter for inbound email. Source-only.
 *
 * Capability profile:
 *   • runtime — minimal expression surface (property reads, basic
 *     comparisons, AND/OR/NOT, EXISTS).
 *     No traversal beyond the canonical `-[:Attachments]->` edge
 *     (defined in the descriptor), no aggregations beyond trivial
 *     collect/count, no LLM at the source side. The input-side
 *     `#resources` bundle is retired — body and attachments are accessed
 *     via explicit fields/edges only.
 *   • pushdown — none. Inbound emails are dispatched one at a time by
 *     the webhook router; there's no native query API to push filters
 *     into.
 */

export class EmailAdapter extends BaseAdapter implements Adapter {
  readonly adapterType = EMAIL_MANIFEST.adapterType;
  readonly supportedTriggers = EMAIL_MANIFEST.supportedTriggers;

  constructor(private readonly sources: EmailSources) {
    super();
  }

  // ── 1. Schema introspection ──────────────────────────────────────────────

  async listEntryPoints(): Promise<SchemaEntryPoint[]> {
    return [
      // The edge an email ARRIVES on lands straight on the email:
      // `inbox-[e:Emails WHERE e.Key == "deals"]->`. Nobody can list an
      // inbox (`readable: false`), and every team's mail arrives on it, so
      // it is unbounded: a listen names the keys it takes, the plus-suffix
      // each message was sent to (`boundedBy: Key`).
      {
        typeId: EMAIL_RECORD_TYPE_ID,
        displayName: 'Email',
        collectionName: EMAILS_EDGE,
        // Email is source-only — not writable today.
        writable: false,
        readable: false,
        listenable: true,
        bounded: false,
        boundedBy: [EMAIL_KEY_FIELD],
        // Mail is sent to a key its sender chose: one no listen names is a
        // misdirected message, said so rather than dropped silently.
        addressed: true,
        delivery: 'connection',
        capability: { filter: 'native', supportsLimit: false },
      },
      {
        typeId: EMAIL_ATTACHMENT_TYPE_ID,
        displayName: EMAIL_ATTACHMENT_DISPLAY_NAME,
        writable: false,
        // Reached only via `email-[:Attachments]->` — no root collection.
        readable: false,
      },
    ];
  }

  /**
   * The walk. Email is the smallest possible instance of it: a root whose only
   * edge is the one an arrival is pushed along, and one hop from there to the
   * attachments.
   *
   * `edgesFrom(meta)` IS `listEntryPoints`, `edgesFrom(T)` IS `describe(T)` —
   * this method is those two behind one call, plus what each edge lands on.
   * The published entry list stays as it is until the flag removal follows;
   * this is the same graph said once, in the shape the walk uses.
   *
   * NOTE the root has NO readable edge, and that is the honest answer rather
   * than a gap: nobody can enumerate an inbox. You cannot explore email cold —
   * an email has to ARRIVE, and everything else is reached relative to it.
   *
   */
  /**
   * The root — what an email connection IS, and the single edge leaving it.
   * The one thing no `describe` can answer, which is why the adapter states it
   * and `uniformWalk` derives everything else.
   */
  private static readonly ROOT: SchemaTypeDescriptor = {
    typeId: META_RECORD_TYPE,
    displayName: 'Email',
    description:
      'An email connection. Nothing here can be listed — an inbox is not ' +
      'enumerable — so the one way in is an email ARRIVING, which a listen ' +
      'delivers whole.',
    fields: [],
    references: [
      {
        fieldId: EMAIL_RECORD_TYPE_ID,
        targetTypeId: EMAIL_RECORD_TYPE_ID,
        cardinality: 'many',
        direction: 'outgoing',
        name: EMAILS_EDGE,
        listenable: true,
        // Not readable: there is no call that lists emails. Traversing this
        // edge is something that happens TO you.
        readable: false,
        description: 'Each email arriving, under the key it was sent to — what a listen delivers, whole.',
      },
    ],
  };

  async edgesFrom(position: SourcePosition): Promise<EdgesFromResult | null> {
    return uniformWalk({
      adapterType: this.adapterType,
      at: position,
      root: EmailAdapter.ROOT,
      // `describe` already normalises the natural name and the internal id, so
      // the walk addresses a node however the position happens to be stamped.
      describe: (typeId) => this.describe(typeId),
    });
  }

  async describe(typeRef: string): Promise<SchemaTypeDescriptor | null> {
    // Accept the NATURAL type name (engine / checker currency) or the internal
    // id (resolver build, legacy callers) — `resolveTypeRef` normalizes both.
    const typeId = await this.resolveTypeRef(typeRef);
    if (typeId === EMAIL_RECORD_TYPE_ID) {
      return {
        typeId: EMAIL_RECORD_TYPE_ID,
        displayName: 'Email',
        description:
          'A single inbound email message — what a listen delivers, whole: ' +
          'read `e.`Subject``, `e.`From``, `e.`Body`` straight off the event.',
        fields: [
          { fieldId: 'messageId', displayName: 'Message Id', kind: 'string', writable: false, required: true, description: 'RFC 5322 Message-Id (or an inbound-adapter id when absent).' },
          {
            fieldId: EMAIL_KEY_FIELD,
            displayName: EMAIL_KEY_FIELD,
            kind: 'owned',
            owned: { name: 'InboxKey', allowPattern: EMAIL_KEY_PATTERN },
            writable: false,
            required: true,
            capability: { filterOperators: ['eq', 'in'] },
            description: 'The plus-suffix of the address the message was sent to (`inbox+deals@…` is `deals`), lowercased: a listen takes the keys it names (`e.Key == "deals"`). Mail sent to the box itself has the empty key (`e.Key == ""`).',
          },
          { fieldId: 'subject', displayName: 'Subject', kind: 'string', writable: false, required: false, description: 'The subject line.' },
          { fieldId: 'sender', displayName: 'From', kind: 'string', writable: false, required: false, description: 'The "From" header value.' },
          { fieldId: 'recipient', displayName: 'To', kind: 'string', writable: false, required: false, description: 'The primary recipient the message was routed on. Usually NOT helpful: for forwarded mail it shows the internal address the user forwarded it to (e.g. their Listen-Fire forwarding address), not the true recipient. Prefer `From` for who the message is about.' },
          { fieldId: 'bodyHtml', displayName: 'HTML Body', kind: 'string', writable: false, required: false, description: 'The HTML body, when present.' },
          { fieldId: 'bodyText', displayName: 'Plain Body', kind: 'string', writable: false, required: false, description: 'The plain-text body, when present.' },
          {
            fieldId: EMAIL_FORWARDED_THROUGH_FIELD,
            displayName: 'Forwarded Through',
            kind: 'string',
            cardinality: 'many',
            writable: false,
            required: false,
            description: 'The inboxes that forwarded the message on, from its forwarding headers (`X-Forwarded-For`, `Delivered-To` and the like), lower case. Empty when none did; the address it was finally sent to is not one.',
          },
          // `content` is a derived field — the canonical normalised body
          // (text fallback derived from HTML when only HTML is present, or
          // when the plain part is itself markup — see `isMarkupText`).
          // Authors use this when they want "the body" without caring
          // about which mime alternative arrived.
          { fieldId: 'content', displayName: 'Body', kind: 'string', writable: false, required: false, description: 'The normalised body — plain text, derived from HTML when only HTML arrived, or when the plain part is itself markup. Use this for "the body" regardless of format.' },
        ],
        references: [
          {
            fieldId: EMAIL_ATTACHMENTS_FIELD,
            targetTypeId: EMAIL_ATTACHMENT_TYPE_ID,
            cardinality: 'many',
            direction: 'outgoing',
            name: 'Attachments',
            // Read-only: the email arrived with its attachments; nothing is
            // ever created along this edge.
            writable: false,
            // The parsed payload holds the parts in the order the message
            // carried them, and `getRelated` maps over that array without
            // reordering — so an author folding the attachments gets the
            // message's own sequence.
            sequenced: 'document',
            description: 'Files attached to the email (zero or more).',
          },
        ],
      };
    }
    if (typeId === EMAIL_ATTACHMENT_TYPE_ID) {
      return {
        typeId: EMAIL_ATTACHMENT_TYPE_ID,
        displayName: EMAIL_ATTACHMENT_DISPLAY_NAME,
        fields: [
          { fieldId: 'name', displayName: 'Name', kind: 'string', writable: false, required: true },
          { fieldId: 'contentType', displayName: 'Content Type', kind: 'string', writable: false, required: true },
          { fieldId: 'size', displayName: 'Size', kind: 'number', writable: false, required: false },
          { fieldId: 'url', displayName: 'URL', kind: 'string', writable: false, required: false },
          // `data` is the binary handle — the File primitive per
          // resources_currency.md. E5 (wave-2) widened SchemaFieldKind
          // to include `file` so the editor can route File-typed
          // expressions (e.g., `msg-[:Attachments]->.data`) only into
          // File-typed target fields and surface an inline error on
          // mismatch.
          { fieldId: 'data', displayName: 'File', kind: 'file', writable: false, required: false },
        ],
        references: [],
      };
    }
    return null;
  }

  // ── 2. Field-level access ────────────────────────────────────────────────
  // Override the base default so derived fields (`content`) resolve
  // alongside the cached payload. Everything else falls through to a
  // scalar lookup on `position.data`.

  async getFieldValue(input: { position: SourcePosition; fieldId: string }): Promise<unknown> {
    if (input.position.adapterType !== this.adapterType) {
      throw new Error(
        `EmailAdapter.getFieldValue received a position from a different adapter ('${input.position.adapterType}').`,
      );
    }

    // The program names the field by its NATURAL displayName (`From`, `Body`);
    // the position's `recordType` is the NATURAL type name (the read wrapper
    // stamps it). Resolve both to this adapter's internal currency — the field
    // ids the payload is actually keyed by — on the first line (Decision #3).
    const typeId = await this.resolveTypeRef(input.position.recordType ?? EMAIL_RECORD_TYPE_ID);
    const fieldId = await this.resolveFieldId(input.position, input.fieldId);

    // A whole inbound email (the webhook router / setup-agent preview seed it
    // with a typeless position the wrapper stamps as `Email`; attachments are
    // only reached via the `-[:Attachments]->` edge). Treat it as the message.
    if (typeId === EMAIL_RECORD_TYPE_ID) {
      const payload = (positionData(input.position) ?? {}) as Partial<EmailPayload>;
      if (fieldId === 'content') return normalisedBody(payload, { bodyTextCharacters: this.sources.bodyTextCharacters?.() });
      return (payload as Record<string, unknown>)[fieldId] ?? null;
    }
    if (typeId === EMAIL_ATTACHMENT_TYPE_ID) {
      const att = (positionData(input.position) ?? {}) as Partial<EmailAttachment>;
      // `name` is a friendly alias for `filename`.
      if (fieldId === 'name') return att.filename ?? null;
      // The `File` (`data`) field is the binary primitive — a `FileRef`
      // descriptor this adapter redeems (`resolveFileRef`), the same FileRef
      // the retired input-side `_resources` bundle built. This is what
      // `msg-[:Attachments]->.\`File\`` evaluates so file bytes reach
      // extraction / carry-forward.
      if (fieldId === 'data') return emailAttachmentFileRef(this.adapterType, att);
      return (att as Record<string, unknown>)[fieldId] ?? null;
    }
    return null;
  }

  // ── 3. Reference traversal (attachments) ─────────────────────────────────
  // The `-[:Attachments]->` domain edge yields attachment-typed positions (the
  // navigable file nodes); the body is read explicitly off the message
  // (`msg.\`Body\``). The source content that fed an extraction is reached off
  // the extracted node (`extractedNode-[:_resources]->`), not off the input.

  async getRelated(input: GetRelatedInput): Promise<RelatedResult[]> {
    if (input.position.adapterType !== this.adapterType) {
      throw new Error(
        `EmailAdapter.getRelated received a position from a different adapter ('${input.position.adapterType}').`,
      );
    }
    if (input.direction !== 'outgoing') return [];

    // The `Attachments` edge — resolve the NATURAL edge name to this adapter's
    // read currency (for email the reference `name` IS the fieldId, so it's
    // identity, but resolve it uniformly so drift on a mistyped edge is loud).
    const edgeId = await this.resolveEdgeReadId(input.position.recordType, input.fieldId);
    if (edgeId === EMAIL_ATTACHMENTS_FIELD) {
      const payload = (positionData(input.position) ?? {}) as Partial<EmailPayload>;
      return (payload.attachments ?? []).map((att) => ({
        position: makeUnstablePosition({
          adapterType: this.adapterType,
          recordType: EMAIL_ATTACHMENT_DISPLAY_NAME,
          data: att,
        }),
      }));
    }

    return [];
  }

  // ── 3c. Byte resolution (owner-side) ─────────────────────────────────────
  // Email OWNS the FILE resources it emits (P4): the host redeems their
  // handle here. The handle is the attachment `key` the provider issued
  // (Mailgun's storage URL, Resend's id pair); one the module's provider did
  // not issue is refused by name, never fetched (`attachments.ts`).
  //
  // owners serve bytes. The module's `resolveFileRef` is this method
  // (`Object.assign` in the module's own file): the kit stores the answer's
  // body through the host, so this adapter holds no file.
  async download(input: { ref: FileRef }): Promise<ResolvedFileSource> {
    const handle = fileHandle(input.ref);
    if (!handle) {
      throw new Error(
        `${this.adapterType}.resolveFileRef: FileRef has no source handle to resolve.`,
      );
    }
    const answer = await this.sources.fetchAttachment(handle);
    const size = answer.size ?? input.ref.size;
    return { ...answer, ...(size !== undefined ? { size } : {}) };
  }

  // ── 4. Writes ────────────────────────────────────────────────────────────
  // Email is source-only; `createRecord` / `updateRecord` / `deleteRecord`
  // inherit BaseAdapter's `notWriteCapable` throws. Resources are never
  // written to email — as a source-only adapter it is never a TG target, so
  // `WriteInput.resources` never reaches it.
}

// ── Helpers ────────────────────────────────────────────────────────────────

// A closing tag or self-closing structural tag, anchored to the start of a
// (trimmed) string that opens with `<` — conservative on purpose, so prose
// with a stray angle bracket ("a <3 b", "x < y", "<name> was here") is never
// mistaken for markup.
const STRUCTURAL_TAG = /<\/[a-z]|<(?:br|div|p|html|body|table|span)\b/i;
// `<html` / `<!DOCTYPE` are unambiguous even mid-string (a MIME preamble can
// precede them), so these are checked without the leading-`<` requirement.
const DOCTYPE_OR_HTML_TAG = /<!DOCTYPE|<html\b/i;

/**
 * Whether a "plain text" body part is actually markup. Observed on a real
 * stored event: a mail-merge forwarder put the whole HTML document in the
 * message's text part (`bodyText`) — Resend still delivered a separate,
 * genuine `bodyHtml` alongside it — so plain-text preference alone let
 * markup through to the derived `Body`.
 */
function isMarkupText(text: string): boolean {
  const trimmed = text.trim();
  if (DOCTYPE_OR_HTML_TAG.test(trimmed)) return true;
  return trimmed.startsWith('<') && STRUCTURAL_TAG.test(trimmed);
}

function stripHtml(html: string, cap: number | undefined): string {
  try {
    return htmlToText(html, cap === undefined ? {} : { cap });
  } catch {
    return html;
  }
}

/**
 * Build the canonical normalised body string for an email payload.
 * Preference: plain text when present, otherwise HTML-converted-to-text —
 * except when the "plain text" part is itself markup (see `isMarkupText`),
 * in which case it's stripped exactly like the HTML-only path. Returns `''`
 * when neither is set (treated as an empty body, not null, so downstream
 * string operators don't break).
 */
export function normalisedBody(payload: Partial<EmailPayload>, options: { bodyTextCharacters?: number | undefined } = {}): string {
  const cap = options.bodyTextCharacters;
  if (payload.bodyText && payload.bodyText.length > 0) {
    return isMarkupText(payload.bodyText) ? stripHtml(payload.bodyText, cap) : payload.bodyText;
  }
  if (payload.bodyHtml && payload.bodyHtml.length > 0) {
    return stripHtml(payload.bodyHtml, cap);
  }
  return '';
}

/** What the host takes of a file's name and of its content type: 1,024 and 255 bytes, no control character (docs/contracts/module-files.md). The sender writes both, and a host refusal would fail that one file's read. */
const FILE_NAME_MAX_BYTES = 1024;
const FILE_CONTENT_TYPE_MAX_BYTES = 255;

/** `text` without control characters, cut to at most `maxBytes` of UTF-8 at a whole character. */
function fileText(text: string, maxBytes: number): string {
  const encoder = new TextEncoder();
  let kept = '';
  let bytes = 0;
  for (const character of text.replace(/\p{Cc}/gu, '')) {
    bytes += encoder.encode(character).length;
    if (bytes > maxBytes) break;
    kept += character;
  }
  return kept;
}

/**
 * The `File` primitive for an email attachment — a `FileRef` descriptor whose
 * handle is the attachment's stable storage key, redeemed through the owner
 * (`resolveFileRef`). The bytes take the module's own credential, so the
 * descriptor names none.
 * Returns null when the attachment carries no storage handle.
 */
function emailAttachmentFileRef(adapterType: string, att: Partial<EmailAttachment>): FileRef | null {
  if (!att.key || !att.filename) return null;
  const key = att.key;
  return {
    __brand: 'FileRef',
    name: fileText(att.filename, FILE_NAME_MAX_BYTES) || 'attachment',
    contentType: att.contentType === undefined ? undefined : fileText(att.contentType, FILE_CONTENT_TYPE_MAX_BYTES) || undefined,
    size: att.size,
    source: ownedFileSource({ adapterType, handle: key }),
  };
}

/**
 * Read a header from the raw payload by name (case-insensitive).
 * A payload carries some headers as top-level keys (Resend's, spread flat;
 * some of Mailgun's) and others inside Mailgun's `message-headers`
 * stringified tuple list — both are checked.
 */
function readHeader(
  payload: Record<string, unknown>,
  name: string,
): string | undefined {
  const flat = payload[name];
  if (typeof flat === 'string' && flat.length > 0) return flat;
  // `message-headers` may be a parsed array or a stringified one; tolerate both.
  const headers = payload['message-headers'];
  const parsed = parseHeaderTuples(headers);
  const target = name.toLowerCase();
  for (const [key, value] of parsed) {
    if (typeof key === 'string' && key.toLowerCase() === target && typeof value === 'string') {
      return value;
    }
  }
  return undefined;
}

function parseHeaderTuples(value: unknown): Array<[string, string]> {
  if (Array.isArray(value)) return value as Array<[string, string]>;
  if (typeof value === 'string' && value.length > 0) {
    try {
      const arr = JSON.parse(value);
      return Array.isArray(arr) ? (arr as Array<[string, string]>) : [];
    } catch {
      return [];
    }
  }
  return [];
}

/**
 * The inboxes a message was forwarded through: what its forwarding headers
 * name, the closer hop first, and never the address it
 * was finally sent to, which is every message's own inbox.
 */
export function forwardedThrough(payload: Record<string, unknown>): string[] {
  const { out, push } = collectingAddresses();
  pushForwardingHeaders(payload, push);
  // `Delivered-To` of a message that was never forwarded names its own inbox.
  const delivered = parseEmailAddress(typeof payload['recipient'] === 'string' ? payload['recipient'] : undefined);
  return out.filter((address) => address !== delivered);
}

/** Bare addresses, deduped, in the order they are pushed. */
function collectingAddresses(): { out: string[]; push: (raw: string | undefined | null) => void } {
  const out: string[] = [];
  const seen = new Set<string>();
  const push = (raw: string | undefined | null) => {
    if (!raw) return;
    for (const entry of raw.split(/[;, ]+/)) {
      const parsed = parseEmailAddress(entry);
      if (parsed && !seen.has(parsed)) {
        seen.add(parsed);
        out.push(parsed);
      }
    }
  };
  return { out, push };
}

function pushForwardingHeaders(payload: Record<string, unknown>, push: (raw: string | undefined | null) => void): void {
  // The order the platform's mail router has always read them in:
  //   X-Forwarded-For → X-BeenThere → X-Gm-Original-To →
  //   X-Google-Original-To → X-Original-To → Delivered-To.
  // The closer hop wins when multiple service accounts could claim the
  // same chain.
  push(readHeader(payload, 'X-Forwarded-For'));
  push(readHeader(payload, 'X-BeenThere'));
  push(readHeader(payload, 'X-Gm-Original-To'));
  push(readHeader(payload, 'X-Google-Original-To'));
  push(readHeader(payload, 'X-Original-To'));
  push(readHeader(payload, 'Delivered-To'));
}

// ── The arrival ─────────────────────────────────────────────────────────────

/** The email an inbound message is, arriving on the connection's `Emails`:
 *  its fields as the message holds them, keyed by the module's field ids
 *  (the host reads them by name, `Subject` as `subject`), with the key it
 *  was routed by and the derived `Body` (`content`), so a listen's filter
 *  reads every field a run does. Its identity is the one its provider's module
 *  gives it, never the message id: the sender writes that header, and two
 *  different emails sharing one would be one arrival, the second silently
 *  dropped. A provider redelivers on anything but a 2xx, and one email is one
 *  run. */
export function emailArrival(payload: Record<string, unknown>, options: { identityOf?: string; bodyTextCharacters?: number } = {}): Arrival {
  const recipient = typeof payload['recipient'] === 'string' ? payload['recipient'] : undefined;
  const identity = options.identityOf ?? crypto.randomUUID();
  return {
    edge: EMAILS_EDGE,
    identity,
    // Naming the record is what makes the host read its edges and files through the catalog's types: a landing that names none is read through the module itself, and an attachment's `File` then arrives as plain data.
    landing: { recordId: identity, recordType: 'Email', fields: { ...payload, content: normalisedBody(payload, options), [EMAIL_FORWARDED_THROUGH_FIELD]: forwardedThrough(payload), [EMAIL_KEY_FIELD]: inboxKeyOf(recipient) } },
  };
}
