// Fake Gmail (v1 REST subset) — serves the googleapis client with its rootUrl
// pointed here, so the paths are Gmail's own (/gmail/v1/users/…) and the
// adapter under test is the real one. Mounted at the host ROOT for the same
// reason Drive is: googleapis resolves request paths against the rootUrl
// ORIGIN and drops any path prefix.
//
// Entity types: one 'message' per message, holding the Gmail WIRE shape
// (id, threadId, labelIds, snippet, internalDate, historyId, payload), one
// 'draft' per draft (its id and the message it holds, a message labelled
// DRAFT), one 'label_history' row per label added to a message after it
// arrived (what `history.list` reports as `labelsAdded`), and a single
// 'mailbox' row holding the change marker and how far back history still
// reaches. The second is what makes the expired-marker path testable:
// `POST /fake-gmail/expire-history` walks the floor forward, and every
// `history.list` below it then 404s exactly as Gmail's does after a quiet week.
//
// The authoring shape a test writes (`POST /fake-gmail/messages`) is friendly —
// subject, from, body, attachments — and the MIME tree is built HERE, so a
// caller never hand-rolls base64url parts.

import { Router } from 'express';
import type { EntityStore } from '../store';
import { evaluateGmailQuery, GmailQueryError, parseGmailQuery, type QueryTarget } from './gmail_query';

const SVC = 'gmail';
const MAILBOX_ID = 'mailbox';

interface MailboxState {
  emailAddress: string;
  historyId: number;
  /** The oldest marker `history.list` still answers for. Everything below it
   *  has been dropped, which is Gmail's week-of-inactivity behaviour. */
  oldestHistoryId: number;
}

function b64url(value: string): string {
  return Buffer.from(value, 'utf8').toString('base64url');
}

function readMailbox(store: EntityStore): MailboxState {
  const row = store.get(SVC, MAILBOX_ID, MAILBOX_ID);
  const data = row?.data ?? {};
  return {
    emailAddress: typeof data.emailAddress === 'string' ? data.emailAddress : 'dev-loop@listen-fire.local',
    historyId: typeof data.historyId === 'number' ? data.historyId : 1000,
    oldestHistoryId: typeof data.oldestHistoryId === 'number' ? data.oldestHistoryId : 1,
  };
}

function writeMailbox(store: EntityStore, state: MailboxState): void {
  const row = { ...state };
  if (store.get(SVC, MAILBOX_ID, MAILBOX_ID)) {
    store.update(SVC, MAILBOX_ID, MAILBOX_ID, row);
  } else {
    store.create(SVC, MAILBOX_ID, row, MAILBOX_ID);
  }
}

interface WireHeader {
  name?: string;
  value?: string;
}

/** The header list off a stored message's payload, narrowed without trusting
 *  the JSON the store round-tripped. */
function headersOf(payload: unknown): WireHeader[] {
  if (typeof payload !== 'object' || payload === null) return [];
  const raw = Reflect.get(payload, 'headers');
  if (!Array.isArray(raw)) return [];
  const headers: WireHeader[] = [];
  for (const entry of raw) {
    if (typeof entry !== 'object' || entry === null) continue;
    const name = Reflect.get(entry, 'name');
    const value = Reflect.get(entry, 'value');
    headers.push({
      ...(typeof name === 'string' ? { name } : {}),
      ...(typeof value === 'string' ? { value } : {}),
    });
  }
  return headers;
}

function stringsOf(value: unknown): string[] {
  return Array.isArray(value) ? value.map(String) : [];
}

/** `content` is text (utf-8); `contentBase64` is bytes, for a binary file
 *  such as a PDF. A message stores every attachment as base64 of its bytes,
 *  so what the attachment endpoint serves is exactly what was seeded. */
interface SeedAttachment {
  filename: string;
  contentType?: string;
  content?: string;
  contentBase64?: string;
}

function bytesOf(attachment: SeedAttachment): Buffer {
  return attachment.contentBase64 !== undefined
    ? Buffer.from(attachment.contentBase64, 'base64')
    : Buffer.from(attachment.content ?? '', 'utf8');
}

function storedContent(id: string, attachments: SeedAttachment[]): Record<string, string> {
  const stored: Record<string, string> = {};
  attachments.forEach((attachment, index) => {
    stored[`${id}-att-${index + 1}`] = bytesOf(attachment).toString('base64');
  });
  return stored;
}

/** The MIME tree a seeded message gets: multipart/mixed over a
 *  multipart/alternative, so the decode under test walks real nesting rather
 *  than a single flat part. */
function buildPayload(input: {
  subject: string;
  from: string;
  to: string;
  cc?: string;
  date: Date;
  bodyText?: string;
  bodyHtml?: string;
  attachments: SeedAttachment[];
  messageId: string;
  extraHeaders?: WireHeader[];
}): Record<string, unknown> {
  const headers = [
    { name: 'Subject', value: input.subject },
    { name: 'From', value: input.from },
    { name: 'To', value: input.to },
    ...(input.cc ? [{ name: 'Cc', value: input.cc }] : []),
    { name: 'Date', value: input.date.toUTCString() },
    // Real Gmail stamps one on everything it accepts, and it is the only id a
    // reply's In-Reply-To can carry — a fake without it would make the reply
    // path look like it worked while sending a header nobody could follow.
    { name: 'Message-Id', value: `<${input.messageId}@fake-gmail.local>` },
    ...(input.extraHeaders ?? []),
  ];

  const alternatives: Record<string, unknown>[] = [];
  if (input.bodyText !== undefined) {
    alternatives.push({
      partId: '0.0',
      mimeType: 'text/plain',
      filename: '',
      headers: [{ name: 'Content-Type', value: 'text/plain; charset=UTF-8' }],
      body: { size: input.bodyText.length, data: b64url(input.bodyText) },
    });
  }
  if (input.bodyHtml !== undefined) {
    alternatives.push({
      partId: '0.1',
      mimeType: 'text/html',
      filename: '',
      headers: [{ name: 'Content-Type', value: 'text/html; charset=UTF-8' }],
      body: { size: input.bodyHtml.length, data: b64url(input.bodyHtml) },
    });
  }

  const parts: Record<string, unknown>[] = [
    {
      partId: '0',
      mimeType: 'multipart/alternative',
      filename: '',
      headers: [{ name: 'Content-Type', value: 'multipart/alternative' }],
      body: { size: 0 },
      parts: alternatives,
    },
    ...input.attachments.map((attachment, index) => {
      return {
        partId: String(index + 1),
        mimeType: attachment.contentType ?? 'application/octet-stream',
        filename: attachment.filename,
        headers: [
          { name: 'Content-Disposition', value: `attachment; filename="${attachment.filename}"` },
        ],
        body: {
          attachmentId: `${input.messageId}-att-${index + 1}`,
          size: bytesOf(attachment).length,
        },
      };
    }),
  ];

  return {
    partId: '',
    mimeType: 'multipart/mixed',
    filename: '',
    headers,
    body: { size: 0 },
    parts,
  };
}

/** The RFC 822 text `format=raw` serves — assembled from the stored tree so
 *  the two formats can never disagree about what the message says. */
function rawOf(message: Record<string, unknown>): string {
  const lines = headersOf(message.payload).map((h) => `${h.name ?? ''}: ${h.value ?? ''}`);
  const body = typeof message.bodyText === 'string' ? message.bodyText : '';
  return b64url(`${lines.join('\r\n')}\r\n\r\n${body}`);
}

function wireMessage(data: Record<string, unknown>): Record<string, unknown> {
  const { bodyText: _bodyText, attachmentContent: _content, addedHistoryId: _added, ...rest } = data;
  return rest;
}

/** Bare words are matched against the subject, the snippet and the body. A
 *  `label:` term matches a label's id or, for a user label, its name — as
 *  Gmail's search takes names. */
function queryTargetOf(data: Record<string, unknown>, labelNames: ReadonlyMap<string, string> = new Map()): QueryTarget {
  const headers = new Map<string, string>();
  for (const entry of headersOf(data.payload)) {
    headers.set((entry.name ?? '').toLowerCase(), entry.value ?? '');
  }
  return {
    headers,
    labels: stringsOf(data.labelIds).flatMap((id) => {
      const name = labelNames.get(id);
      return name === undefined ? [id] : [id, name];
    }),
    filenames: filenamesOf(data.payload),
    freeText: [
      headers.get('subject') ?? '',
      typeof data.snippet === 'string' ? data.snippet : '',
      typeof data.bodyText === 'string' ? data.bodyText : '',
    ]
      .join('\n')
      .toLowerCase(),
    internalDateMs: Number(data.internalDate ?? 0),
  };
}

function filenamesOf(payload: unknown): string[] {
  if (typeof payload !== 'object' || payload === null) return [];
  const names: string[] = [];
  const filename = Reflect.get(payload, 'filename');
  if (typeof filename === 'string' && filename !== '') names.push(filename);
  const parts = Reflect.get(payload, 'parts');
  if (Array.isArray(parts)) for (const part of parts) names.push(...filenamesOf(part));
  return names;
}

// ── Reading a sent message back ─────────────────────────────────────────────
// `messages.send` hands over ONE base64url blob, so the fake has to parse RFC
// 2822 to know what was sent. That is the point: the outbox only shows a
// subject, a recipient and a body if the adapter's MIME builder really produced
// a message another program can read.

interface ParsedMessage {
  headers: Map<string, string>;
  /** Set when a header of any part holds a byte past 7 bit: Gmail takes such a message from no one who follows the standards. */
  eightBitHeader?: string;
  text?: string;
  html?: string;
  attachments: SeedAttachment[];
}

/** Split a MIME entity into its header block and its body, unfolding headers
 *  that were wrapped across lines (a continuation starts with whitespace). */
function splitEntity(entity: string): { headers: Map<string, string>; body: string; head: string } {
  const at = entity.search(/\r?\n\r?\n/);
  const head = at < 0 ? entity : entity.slice(0, at);
  const body = at < 0 ? '' : entity.slice(at).replace(/^\r?\n\r?\n/, '');
  const headers = new Map<string, string>();
  const unfolded = head.replace(/\r?\n[ \t]+/g, ' ');
  for (const line of unfolded.split(/\r?\n/)) {
    const colon = line.indexOf(':');
    if (colon <= 0) continue;
    headers.set(line.slice(0, colon).trim().toLowerCase(), line.slice(colon + 1).trim());
  }
  return { headers, body, head };
}

function decodeBody(body: string, encoding: string): Buffer {
  return encoding.toLowerCase() === 'base64'
    ? Buffer.from(body.replace(/\s+/g, ''), 'base64')
    : Buffer.from(body, 'utf8');
}

/** A file's name, as RFC 2231's `filename*=UTF-8''…` gives it when the part has one, else the plain parameter. */
function filenameOf(headers: Map<string, string>): string | undefined {
  const source = `${headers.get('content-disposition') ?? ''} ${headers.get('content-type') ?? ''}`;
  const extended = /(?:file)?name\*=UTF-8''([^\s;]+)/i.exec(source);
  if (extended) return decodeURIComponent(extended[1]);
  const match = /(?:file)?name="((?:[^"\\]|\\.)*)"|(?:file)?name=([^";\s]+)/i.exec(source);
  if (!match) return undefined;
  return (match[1] ?? match[2]).replace(/\\(.)/g, '$1');
}

/** Walk one entity, collecting the bodies and the files — the same shape the
 *  real decoder produces, so the outbox and a fetched message agree. */
function collect(entity: string, into: ParsedMessage): void {
  const { headers, body, head } = splitEntity(entity);
  // eslint-disable-next-line no-control-regex
  if (into.eightBitHeader === undefined && /[^\u0000-\u007f]/.test(head)) into.eightBitHeader = head.split(/\r?\n/).find((line) => /[^\u0000-\u007f]/.test(line));
  const contentType = headers.get('content-type') ?? 'text/plain';
  const mime = contentType.split(';')[0].trim().toLowerCase();
  const filename = filenameOf(headers);

  if (mime.startsWith('multipart/')) {
    const boundary = /boundary="?([^";]+)"?/i.exec(contentType)?.[1];
    if (boundary === undefined) return;
    for (const section of body.split(`--${boundary}`)) {
      const trimmed = section.replace(/^\r?\n/, '');
      if (trimmed.trim() === '' || trimmed.startsWith('--')) continue;
      collect(trimmed, into);
    }
    return;
  }

  const decoded = decodeBody(body, headers.get('content-transfer-encoding') ?? '7bit');
  if (filename !== undefined) {
    into.attachments.push({ filename, contentType: mime, contentBase64: decoded.toString('base64') });
    return;
  }
  if (mime === 'text/html') into.html = decoded.toString('utf8');
  else into.text = decoded.toString('utf8');
}

class HeaderNotSevenBit extends Error {
  constructor(line: string) {
    super(`Invalid message: a header holds 8 bit text (${line.slice(0, 80)})`);
  }
}

function parseRfc2822(raw: string): ParsedMessage {
  const parsed: ParsedMessage = { headers: splitEntity(raw).headers, attachments: [] };
  collect(raw, parsed);
  return parsed;
}

/** The labels every mailbox has. */
const SYSTEM_LABELS = ['INBOX', 'UNREAD', 'STARRED', 'IMPORTANT', 'SENT', 'DRAFT', 'SPAM', 'TRASH', 'CHAT'];

export function gmailRoutes(store: EntityStore): Router {
  const r = Router();
  let pageSize: number | undefined;

  const userLabelNames = (): Map<string, string> =>
    new Map(store.list(SVC, 'label').map((row) => [String(row.data.id), String(row.data.name)]));

  r.get('/gmail/v1/users/:userId/labels', (_req, res) => {
    res.json({
      labels: [
        ...SYSTEM_LABELS.map((id) => ({ id, name: id, type: 'system' })),
        ...[...userLabelNames()].map(([id, name]) => ({ id, name, type: 'user' })),
      ],
    });
  });

  /** Make a user label: Gmail gives it an id (`Label_<n>`) beside its name. */
  r.post('/gmail/v1/users/:userId/labels', (req, res) => {
    const name = String(req.body?.name ?? '').trim();
    if (name === '') return res.status(400).json({ error: { code: 400, message: 'Missing label name' } });
    if ([...userLabelNames().values()].some((known) => known.toLowerCase() === name.toLowerCase())) {
      return res.status(409).json({ error: { code: 409, message: 'Label name exists or conflicts' } });
    }
    const id = `Label_${store.nextId(SVC, 'label')}`;
    store.create(SVC, 'label', { id, name }, id);
    res.json({ id, name, type: 'user' });
  });

  r.get('/gmail/v1/users/:userId/profile', (_req, res) => {
    const mailbox = readMailbox(store);
    res.json({
      emailAddress: mailbox.emailAddress,
      messagesTotal: store.list(SVC, 'message').length,
      threadsTotal: store.list(SVC, 'message').length,
      historyId: String(mailbox.historyId),
    });
  });

  r.get('/gmail/v1/users/:userId/messages', (req, res) => {
    const query = String(req.query.q ?? '');
    const max = Number(req.query.maxResults ?? 100);
    const wanted = Array.isArray(req.query.labelIds)
      ? req.query.labelIds.map(String)
      : req.query.labelIds === undefined
        ? []
        : [String(req.query.labelIds)];
    let parsed: ReturnType<typeof parseGmailQuery>;
    try {
      parsed = parseGmailQuery(query);
    } catch (error) {
      if (!(error instanceof GmailQueryError)) throw error;
      console.error(`[fake-gmail] ${error.message}`);
      return res.status(400).json({ error: { code: 400, message: error.message, status: 'INVALID_ARGUMENT' } });
    }
    const now = Date.now();
    const matching = store
      .list(SVC, 'message')
      .map((m) => m.data)
      .filter((data) => evaluateGmailQuery(parsed, queryTargetOf(data, userLabelNames()), now))
      .filter((data) => wanted.every((label) => stringsOf(data.labelIds).includes(label)))
      .sort((a, b) => Number(b.internalDate ?? 0) - Number(a.internalDate ?? 0));
    // The token Gmail hands back is opaque; here it is how many were already given.
    const given = /^page-(\d+)$/.exec(String(req.query.pageToken ?? ''))?.[1];
    const from = given === undefined ? 0 : Number(given);
    const size = Math.min(Number.isFinite(max) ? max : 100, pageSize ?? Number.MAX_SAFE_INTEGER);
    const messages = matching.slice(from, from + size).map((data) => ({ id: String(data.id), threadId: String(data.threadId ?? data.id) }));
    const more = from + size < matching.length;
    res.json({ messages, resultSizeEstimate: matching.length, ...(more ? { nextPageToken: `page-${from + size}` } : {}) });
  });

  r.get('/gmail/v1/users/:userId/messages/:id', (req, res) => {
    const row = store.get(SVC, 'message', req.params.id);
    if (!row) return res.status(404).json({ error: { code: 404, message: 'Not Found' } });
    if (String(req.query.format ?? 'full') === 'raw') {
      return res.json({
        id: row.data.id,
        threadId: row.data.threadId,
        labelIds: row.data.labelIds,
        snippet: row.data.snippet,
        historyId: row.data.historyId,
        internalDate: row.data.internalDate,
        raw: rawOf(row.data),
      });
    }
    res.json(wireMessage(row.data));
  });

  /**
   * Send. Gmail takes the whole message as one base64url blob and decides two
   * things: the id, and — given a `threadId` — which conversation it joins. The
   * sent message is stored like any other, labelled SENT, so it reads back by
   * id exactly as the write's handle promises, and the INBOX-scoped poll never
   * delivers the mailbox its own outgoing mail.
   */
  /** Store a message handed over as one base64url blob, as Gmail does for a
   *  send and for a draft: parsed, given an id and a history id, filed in the
   *  conversation named or a new one. */
  function storeRaw(input: { raw: string; threadId?: string; idPrefix: string; label: string }): { id: string; threadId: string } {
    const mailbox = readMailbox(store);
    const parsed = parseRfc2822(Buffer.from(input.raw, 'base64url').toString('utf8'));
    if (parsed.eightBitHeader !== undefined) throw new HeaderNotSevenBit(parsed.eightBitHeader);
    const id = `${input.idPrefix}-${store.nextId(SVC, 'message')}`;
    const threadId = input.threadId ?? id;
    const historyId = mailbox.historyId + 1;
    const date = new Date();

    const replyHeaders: WireHeader[] = [];
    const inReplyTo = parsed.headers.get('in-reply-to');
    const references = parsed.headers.get('references');
    if (inReplyTo) replyHeaders.push({ name: 'In-Reply-To', value: inReplyTo });
    if (references) replyHeaders.push({ name: 'References', value: references });

    const payload = buildPayload({
      subject: parsed.headers.get('subject') ?? '',
      from: parsed.headers.get('from') ?? mailbox.emailAddress,
      to: parsed.headers.get('to') ?? '',
      ...(parsed.headers.get('cc') ? { cc: parsed.headers.get('cc') ?? '' } : {}),
      date,
      ...(parsed.text !== undefined ? { bodyText: parsed.text } : {}),
      ...(parsed.html !== undefined ? { bodyHtml: parsed.html } : {}),
      attachments: parsed.attachments,
      messageId: id,
      extraHeaders: replyHeaders,
    });

    const attachmentContent = storedContent(id, parsed.attachments);

    store.create(
      SVC,
      'message',
      {
        id,
        threadId,
        labelIds: [input.label],
        snippet: (parsed.text ?? parsed.html ?? '').slice(0, 120),
        historyId: String(historyId),
        internalDate: String(date.getTime()),
        sizeEstimate: input.raw.length,
        payload,
        bodyText: parsed.text ?? '',
        attachmentContent,
      },
      id,
    );
    writeMailbox(store, { ...mailbox, historyId });
    return { id, threadId };
  }

  /**
   * Send. Gmail takes the whole message as one base64url blob and decides two
   * things: the id, and — given a `threadId` — which conversation it joins. The
   * sent message is stored like any other, labelled SENT, so it reads back by
   * id exactly as the write's handle promises, and the INBOX-scoped poll never
   * delivers the mailbox its own outgoing mail.
   */
  r.post('/gmail/v1/users/:userId/messages/send', (req, res) => {
    const raw = String(req.body?.raw ?? '');
    if (raw === '') {
      return res.status(400).json({ error: { code: 400, message: 'Missing raw message' } });
    }
    try {
      const { id, threadId } = storeRaw({ raw, ...(req.body?.threadId ? { threadId: String(req.body.threadId) } : {}), idPrefix: 'sent', label: 'SENT' });
      res.json({ id, threadId, labelIds: ['SENT'] });
    } catch (error) {
      if (!(error instanceof HeaderNotSevenBit)) throw error;
      res.status(400).json({ error: { code: 400, message: error.message, status: 'INVALID_ARGUMENT' } });
    }
  });

  /**
   * Keep a message unsent: `{ message: { raw, threadId? } }`, answered with
   * the draft's own id and the message it holds (labelled DRAFT, so it is in
   * neither the outbox nor the inbox).
   */
  r.post('/gmail/v1/users/:userId/drafts', (req, res) => {
    const message: unknown = req.body?.message;
    const raw = typeof message === 'object' && message !== null ? Reflect.get(message, 'raw') : undefined;
    if (typeof raw !== 'string' || raw === '') {
      return res.status(400).json({ error: { code: 400, message: 'Missing draft message raw' } });
    }
    const asked = typeof message === 'object' && message !== null ? Reflect.get(message, 'threadId') : undefined;
    try {
      const stored = storeRaw({ raw, ...(typeof asked === 'string' && asked !== '' ? { threadId: asked } : {}), idPrefix: 'draftmsg', label: 'DRAFT' });
      const id = `draft-${store.nextId(SVC, 'draft')}`;
      store.create(SVC, 'draft', { id, messageId: stored.id }, id);
      res.json({ id, message: { id: stored.id, threadId: stored.threadId, labelIds: ['DRAFT'] } });
    } catch (error) {
      if (!(error instanceof HeaderNotSevenBit)) throw error;
      res.status(400).json({ error: { code: 400, message: error.message, status: 'INVALID_ARGUMENT' } });
    }
  });

  r.get('/gmail/v1/users/:userId/drafts', (_req, res) => {
    const drafts = store.list(SVC, 'draft').map((row) => {
      const message = store.get(SVC, 'message', String(row.data.messageId));
      return { id: row.data.id, message: { id: row.data.messageId, threadId: message?.data.threadId } };
    });
    res.json({ drafts, resultSizeEstimate: drafts.length });
  });

  /**
   * Label a message (`addLabelIds`, `removeLabelIds`), as a mail client or a
   * filter does. Each label it did not already carry is a `labelsAdded`
   * history record at a new history id; the message's own history id moves
   * too, while the record of its ARRIVAL stays where it was.
   */
  r.post('/gmail/v1/users/:userId/messages/:id/modify', (req, res) => {
    const row = store.get(SVC, 'message', req.params.id);
    if (!row) return res.status(404).json({ error: { code: 404, message: 'Not Found' } });
    const before = stringsOf(row.data.labelIds);
    const adding = stringsOf(req.body?.addLabelIds).filter((label) => !before.includes(label));
    const removing = stringsOf(req.body?.removeLabelIds);
    const labelIds = [...before.filter((label) => !removing.includes(label)), ...adding];
    let mailbox = readMailbox(store);
    if (adding.length > 0) {
      const historyId = mailbox.historyId + 1;
      store.create(SVC, 'label_history', { historyId, messageId: row.data.id, labelIds: adding }, String(historyId));
      mailbox = { ...mailbox, historyId };
      writeMailbox(store, mailbox);
    }
    store.update(SVC, 'message', req.params.id, {
      ...row.data,
      labelIds,
      addedHistoryId: row.data.addedHistoryId ?? row.data.historyId,
      historyId: String(mailbox.historyId),
    });
    res.json({ id: row.data.id, threadId: row.data.threadId, labelIds });
  });

  r.get('/gmail/v1/users/:userId/messages/:messageId/attachments/:id', (req, res) => {
    const row = store.get(SVC, 'message', req.params.messageId);
    if (!row) return res.status(404).json({ error: { code: 404, message: 'Not Found' } });
    const contents = row.data.attachmentContent;
    const content =
      typeof contents === 'object' && contents !== null
        ? Reflect.get(contents, req.params.id)
        : undefined;
    if (typeof content !== 'string') {
      return res.status(404).json({ error: { code: 404, message: 'Attachment not found' } });
    }
    const bytes = Buffer.from(content, 'base64');
    res.json({ size: bytes.length, data: bytes.toString('base64url') });
  });

  r.get('/gmail/v1/users/:userId/history', (req, res) => {
    const mailbox = readMailbox(store);
    const start = Number(req.query.startHistoryId ?? 0);
    // Gmail's own answer to a marker it has dropped — the poll's resync path.
    if (!Number.isFinite(start) || start < mailbox.oldestHistoryId) {
      return res.status(404).json({
        error: { code: 404, message: 'Requested entity was not found.', status: 'NOT_FOUND' },
      });
    }
    const labelId = req.query.labelId === undefined ? null : String(req.query.labelId);
    // Absent means every kind, as at Gmail.
    const types = req.query.historyTypes === undefined ? null : stringsOf([req.query.historyTypes].flat());
    const wants = (type: string) => types === null || types.includes(type);
    // A label filter keeps the records of messages carrying the label now.
    const carries = (data: Record<string, unknown> | undefined) =>
      data !== undefined && (labelId === null || stringsOf(data.labelIds).includes(labelId));
    const ref = (data: Record<string, unknown>) => ({ id: String(data.id), threadId: String(data.threadId ?? data.id) });

    const arrivals = wants('messageAdded')
      ? store
          .list(SVC, 'message')
          .map((m) => m.data)
          .filter((data) => Number(data.addedHistoryId ?? data.historyId ?? 0) > start)
          .filter(carries)
          .map((data) => ({ id: Number(data.addedHistoryId ?? data.historyId), messagesAdded: [{ message: ref(data) }] }))
      : [];
    const labelled = wants('labelAdded')
      ? store
          .list(SVC, 'label_history')
          .map((h) => h.data)
          .filter((entry) => Number(entry.historyId) > start)
          .flatMap((entry) => {
            const message = store.get(SVC, 'message', String(entry.messageId))?.data;
            if (message === undefined || !carries(message)) return [];
            return [{ id: Number(entry.historyId), labelsAdded: [{ message: { ...ref(message), labelIds: stringsOf(message.labelIds) }, labelIds: stringsOf(entry.labelIds) }] }];
          })
      : [];
    const history = [...arrivals, ...labelled]
      .sort((a, b) => a.id - b.id)
      .map((record) => ({ ...record, id: String(record.id) }));
    res.json({ history, historyId: String(mailbox.historyId) });
  });

  // ── fake Google OAuth ─────────────────────────────────────────────────────
  // Two endpoints, which is all a sign-in is: a consent that redirects back
  // with a code, and a token endpoint that trades the code for tokens. The
  // adapter under test is the REAL OAuth client with its endpoints pointed
  // here, so the code exchange, the granted scopes and the refresh token are
  // all exercised rather than stubbed.
  //
  // The consent never asks anybody anything — there is no account to choose
  // between — so it redirects immediately. The scopes the client asked for are
  // remembered against the code, because what Google GRANTED is the fact the
  // send path later depends on.

  r.get('/fake-google-oauth/auth', (req, res) => {
    const redirectUri = String(req.query.redirect_uri ?? '');
    if (redirectUri === '') return res.status(400).send('Missing redirect_uri');
    const code = `fake-auth-code-${store.nextId(SVC, 'oauth_code')}`;
    store.create(SVC, 'oauth_code', { scope: String(req.query.scope ?? '') }, code);
    const back = new URL(redirectUri);
    back.searchParams.set('code', code);
    back.searchParams.set('state', String(req.query.state ?? ''));
    res.redirect(back.toString());
  });

  r.post('/fake-google-oauth/token', (req, res) => {
    const grantType = String(req.body?.grant_type ?? 'authorization_code');
    const mailbox = readMailbox(store);

    if (grantType === 'refresh_token') {
      // A refresh renews the access token and nothing else — the same shape
      // Google answers with, so the rotation listener has something real to
      // write down. A refresh token minted here carries the scopes its original
      // code was granted, which is how a PASTED token proves what it may do.
      const refresh = String(req.body?.refresh_token ?? '');
      const code = refresh.startsWith('fake-refresh-') ? refresh.slice('fake-refresh-'.length) : '';
      const granted = store.get(SVC, 'oauth_code', code);
      if (code !== '' && !granted) {
        return res.status(400).json({
          error: 'invalid_grant',
          error_description: 'Token has been expired or revoked.',
        });
      }
      return res.json({
        access_token: `fake-access-${Date.now()}`,
        expires_in: 3600,
        token_type: 'Bearer',
        scope: String(granted?.data.scope ?? req.body?.scope ?? ''),
      });
    }

    const code = String(req.body?.code ?? '');
    const row = store.get(SVC, 'oauth_code', code);
    if (!row) {
      return res.status(400).json({ error: 'invalid_grant', error_description: 'Unknown code' });
    }
    res.json({
      access_token: `fake-access-${code}`,
      refresh_token: `fake-refresh-${code}`,
      expires_in: 3600,
      token_type: 'Bearer',
      scope: String(row.data.scope ?? ''),
      // Not read by anything here; present because a real Google response with
      // these scopes carries one, and a fake that omits it invites code that
      // quietly depends on its absence.
      id_token: `fake-id-token-for-${mailbox.emailAddress}`,
    });
  });

  /** What Google's `tokeninfo` says about an access token. Only reached when a
   *  token response carried no `scope` of its own, which this fake's does — it
   *  exists so the fallback path has somewhere real to go. */
  r.get('/fake-google-oauth/tokeninfo', (req, res) => {
    const token = String(req.query.access_token ?? '');
    if (token === '') {
      return res.status(400).json({ error: 'invalid_token' });
    }
    res.json({
      aud: 'fake-google-oauth-client',
      scope: 'https://www.googleapis.com/auth/gmail.readonly',
      expires_in: 3600,
      email: readMailbox(store).emailAddress,
    });
  });

  /** Mint a refresh token for a given scope set, so a test can paste one
   *  without first driving a consent. Fake-only — there is no such endpoint at
   *  Google, and the token it returns is redeemable only here. */
  r.post('/fake-google-oauth/refresh-tokens', (req, res) => {
    const scope = String(req.body?.scope ?? 'https://www.googleapis.com/auth/gmail.readonly');
    const code = `pasted-${store.nextId(SVC, 'oauth_code')}`;
    store.create(SVC, 'oauth_code', { scope }, code);
    res.json({ refresh_token: `fake-refresh-${code}`, scope });
  });

  // ── fake-only control surface ─────────────────────────────────────────────

  /** Drop a message into the mailbox, built from a friendly shape. */
  r.post('/fake-gmail/messages', (req, res) => {
    const mailbox = readMailbox(store);
    const id = req.body.id ? String(req.body.id) : `msg-${store.nextId(SVC, 'message')}`;
    const historyId = mailbox.historyId + 1;
    const date = req.body.date ? new Date(String(req.body.date)) : new Date();
    const attachments: SeedAttachment[] = Array.isArray(req.body.attachments)
      ? req.body.attachments
      : [];
    const bodyText = req.body.bodyText === undefined ? undefined : String(req.body.bodyText);
    const bodyHtml = req.body.bodyHtml === undefined ? undefined : String(req.body.bodyHtml);

    const payload = buildPayload({
      subject: String(req.body.subject ?? ''),
      from: String(req.body.from ?? 'sender@example.com'),
      to: String(req.body.to ?? mailbox.emailAddress),
      ...(req.body.cc ? { cc: String(req.body.cc) } : {}),
      date,
      ...(bodyText !== undefined ? { bodyText } : {}),
      ...(bodyHtml !== undefined ? { bodyHtml } : {}),
      attachments,
      messageId: id,
    });

    const attachmentContent = storedContent(id, attachments);

    const data: Record<string, unknown> = {
      id,
      threadId: req.body.threadId ? String(req.body.threadId) : id,
      labelIds: Array.isArray(req.body.labelIds) ? stringsOf(req.body.labelIds) : ['INBOX', 'UNREAD'],
      snippet: String(req.body.snippet ?? bodyText ?? '').slice(0, 120),
      historyId: String(historyId),
      internalDate: String(date.getTime()),
      sizeEstimate: 1024,
      payload,
      // Kept beside the wire shape so `format=raw` and the attachment endpoint
      // have something to serve; stripped from every message reply.
      bodyText: bodyText ?? '',
      attachmentContent,
    };
    store.create(SVC, 'message', data, id);
    writeMailbox(store, { ...mailbox, historyId });
    res.json({ id, historyId: String(historyId), internalDate: data.internalDate });
  });

  /** Give at most this many messages a page, whatever `maxResults` asks for, so
   *  a list has a next page to follow (Gmail too may answer fewer than asked). */
  r.post('/fake-gmail/page-size', (req, res) => {
    const size = Number(req.body?.size);
    if (!Number.isInteger(size) || size < 1) return res.status(400).json({ error: 'size must be a whole number of at least 1' });
    pageSize = size;
    res.json({ ok: true, size });
  });

  /** Expire every change marker at or below the mailbox's current one, so the
   *  next `history.list` 404s — the quiet-week behaviour, on demand. */
  r.post('/fake-gmail/expire-history', (_req, res) => {
    const mailbox = readMailbox(store);
    const next = { ...mailbox, oldestHistoryId: mailbox.historyId + 1 };
    writeMailbox(store, next);
    res.json({ ok: true, oldestHistoryId: String(next.oldestHistoryId) });
  });

  /** The mailbox's own state — what `dev:inspect gmail` reads. The outbox is
   *  split out with its headers spelled out, because "did the reply carry the
   *  right thread and the right In-Reply-To" is the whole question a send
   *  proof asks. */
  r.get('/fake-gmail/state', (_req, res) => {
    const rows = store.list(SVC, 'message').map((m) => m.data);
    const isSent = (data: Record<string, unknown>) => stringsOf(data.labelIds).includes('SENT');
    const isDraft = (data: Record<string, unknown>) => stringsOf(data.labelIds).includes('DRAFT');
    const draftOf = new Map(store.list(SVC, 'draft').map((row) => [String(row.data.messageId), String(row.data.id)]));
    res.json({
      mailbox: readMailbox(store),
      messages: rows
        .filter((data) => !isSent(data) && !isDraft(data))
        .map((data) => ({
          id: data.id,
          historyId: data.historyId,
          internalDate: data.internalDate,
          labelIds: data.labelIds,
          snippet: data.snippet,
        })),
      outbox: rows.filter(isSent).map(spelledOut),
      drafts: rows.filter(isDraft).map((data) => ({ draftId: draftOf.get(String(data.id)) ?? null, ...spelledOut(data) })),
    });
  });

  return r;
}

/** A message the mailbox wrote (sent or drafted), its headers spelled out. */
function spelledOut(data: Record<string, unknown>): Record<string, unknown> {
  const headers = new Map<string, string>();
  for (const entry of headersOf(data.payload)) {
    headers.set((entry.name ?? '').toLowerCase(), entry.value ?? '');
  }
  return {
    id: data.id,
    threadId: data.threadId,
    internalDate: data.internalDate,
    to: headers.get('to') ?? '',
    cc: headers.get('cc') ?? '',
    from: headers.get('from') ?? '',
    subject: headers.get('subject') ?? '',
    inReplyTo: headers.get('in-reply-to') ?? null,
    references: headers.get('references') ?? null,
    body: typeof data.bodyText === 'string' ? data.bodyText : '',
    attachments: Object.keys(
      typeof data.attachmentContent === 'object' && data.attachmentContent !== null ? data.attachmentContent : {},
    ),
  };
}
