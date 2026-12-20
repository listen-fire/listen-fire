// Gmail adapter — one Google Workspace mailbox, read as a graph of messages
// and the files on them.
//
// Gmail is a POLLED source: a minute of delay is acceptable, and polling
// removes the Pub/Sub topic, the push endpoint and the weekly watch renewal
// that a push subscription would need. This is the read and send half; event
// production is the module's poll (poll.ts). The type graph itself is
// `schema.ts`; the WHERE pushdown is `filter.ts`.
//
// It is a system beside Slack and Attio, NOT a second implementation of the
// inbound email address: that one only ever sees mail forwarded to it, while
// this one reads a real mailbox the deployment acts as.


import type {
  Adapter,
  EdgesFromResult,
  EventType,
  FileRef,
  GetFieldValueInput,
  GetRelatedInput,
  ParentLink,
  ReadInput,
  RelatedPage,
  RelatedResult,
  WriteInput,
  WriteResult,
} from 'movement-engine/public/adapter';
import type { SchemaEntryPoint, SchemaTypeDescriptor, SourcePosition } from 'movement-engine/public/catalog';
import type { ModuleLog, ResolvedFileSource } from 'module-kit/define';

import { fileHandle, singleParentLink } from 'engine-contracts/adapter';
import {
  ADAPTER_META_TYPE_ID,
  META_RECORD_TYPE,
  makeStablePosition,
  positionData,
} from 'engine-contracts/catalog';
import { BaseAdapter } from 'module-kit/adapter/base';
import { AdapterBadRequestError } from 'module-kit/adapter_protocol';
import { uniformWalk } from 'module-kit/adapter/hop';
import { naturalName } from 'module-kit/adapter/name_resolution';
import { moduleFileRef } from 'module-kit/files';
import { GmailApiError, type GmailApiClient } from './api_client';
import { readAttachment } from './attachments';
import { LabelNames } from './label_names';
import { decodeGmailMessage, type GmailMessageRecord } from './mime';
import { appliesWhereExactly, gmailQueryFromWhere, gmailQueryOfWhere } from './filter';
import { GMAIL_MANIFEST } from './manifest';
import {
  GMAIL_MAILBOX_SEARCH,
  describeGmailType,
  gmailEntryPoints,
  gmailMailboxDescriptor,
  gmailMessageFieldName,
  gmailRoot,
} from './schema';
import { GMAIL_DEFAULT_SETTINGS, type GmailSettings } from './settings';
import {
  GMAIL_ADAPTER_TYPE,
  GMAIL_ATTACHMENT_DISPLAY_NAME,
  GMAIL_DRAFT_TYPE_ID,
  GMAIL_LABELING_MESSAGE_EDGE,
  GMAIL_MAILBOX_TYPE_ID,
  GMAIL_MESSAGES_COLLECTION,
  GMAIL_MESSAGE_ATTACHMENTS_EDGE,
  GMAIL_MESSAGE_DISPLAY_NAME,
  GMAIL_MESSAGE_DRAFTS_EDGE_NAME,
  GMAIL_MESSAGE_REPLIES_EDGE_NAME,
  GMAIL_MESSAGE_TYPE_ID,
  encodeAttachmentId,
} from './types';
import { draftGmailMessage, replyTargetFromParent, sendGmailMessage } from './write';

import { isNaturalOrder } from 'engine-contracts/expression/expression';

/** The client the host's credential reaches the mailbox with, asked for per
 *  call: a credential refreshed between calls is read by the next one. */
export type GmailClientSource = () => Promise<GmailApiClient>;

/** What the adapter needs of its host. */
export interface GmailAdapterHost {
  client: GmailClientSource;
  /** The bytes of a file a send was handed. */
  readFile: (ref: FileRef, input: { limit: number }) => Promise<Uint8Array>;
  log: ModuleLog;
  /** How far one walk reads; the module's defaults when absent. */
  settings?: GmailSettings;
}

/** Where a walk of `Messages` stands between two pages: the token Gmail gave,
 *  the messages already answered and the pages already read. */
interface SearchCursor {
  token?: string;
  found: number;
  pages: number;
}

const FIRST_SEARCH_PAGE: SearchCursor = { found: 0, pages: 0 };

/** A count the cursor carries is one this module made: a whole number of zero or more. */
function isCount(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}

function searchCursorOf(value: unknown): SearchCursor {
  if (value === undefined || value === null) return FIRST_SEARCH_PAGE;
  const token: unknown = typeof value === 'object' ? Reflect.get(value, 'token') : undefined;
  const found: unknown = typeof value === 'object' ? Reflect.get(value, 'found') : undefined;
  const pages: unknown = typeof value === 'object' ? Reflect.get(value, 'pages') : undefined;
  if (!isCount(found) || !isCount(pages) || (token !== undefined && typeof token !== 'string')) {
    throw new AdapterBadRequestError('GmailAdapter: the cursor of a walk of Messages is not one this module gave.');
  }
  return { ...(token !== undefined ? { token } : {}), found, pages };
}

export class GmailAdapter extends BaseAdapter implements Adapter {
  readonly adapterType = GMAIL_ADAPTER_TYPE;
  readonly supportedTriggers = GMAIL_MANIFEST.supportedTriggers;

  private readonly settings: GmailSettings;

  constructor(private readonly host: GmailAdapterHost) {
    super();
    this.settings = host.settings ?? GMAIL_DEFAULT_SETTINGS;
  }

  private client(): Promise<GmailApiClient> {
    return this.host.client();
  }

  // ── 1. Schema introspection ────────────────────────────────────────────

  async listEntryPoints(): Promise<SchemaEntryPoint[]> {
    return gmailEntryPoints(this.settings.searchCeiling);
  }

  async describe(typeRef: string): Promise<SchemaTypeDescriptor | null> {
    if (typeRef === ADAPTER_META_TYPE_ID || typeRef === GMAIL_MAILBOX_TYPE_ID) {
      return gmailMailboxDescriptor(this.settings.searchCeiling);
    }
    return describeGmailType(await this.resolveTypeRef(typeRef));
  }

  async edgesFrom(position: SourcePosition): Promise<EdgesFromResult | null> {
    return uniformWalk({
      adapterType: GMAIL_ADAPTER_TYPE,
      at: position,
      root: gmailRoot(this.settings.searchCeiling),
      describe: (typeId) => this.describe(typeId),
    });
  }

  // ── 2. Field-level access ──────────────────────────────────────────────

  async getFieldValue(input: GetFieldValueInput): Promise<unknown> {
    if (input.position.adapterType !== GMAIL_ADAPTER_TYPE) {
      throw new Error(
        `GmailAdapter.getFieldValue received a position from a different adapter ('${input.position.adapterType}').`,
      );
    }
    const fieldId = await this.resolveFieldId(input.position, input.fieldId);
    const data = (positionData(input.position) ?? {}) as Record<string, unknown>;

    if (input.position.recordType === GMAIL_ATTACHMENT_DISPLAY_NAME && fieldId === 'data') {
      // The one field that is not on the position: the bytes live at Gmail and
      // are fetched when somebody actually reads them.
      return this.attachmentFileRef(data);
    }
    return data[fieldId] ?? null;
  }

  // ── 3. Traversal ───────────────────────────────────────────────────────

  async getRelated(input: GetRelatedInput): Promise<RelatedResult[]> {
    if (input.position.adapterType !== GMAIL_ADAPTER_TYPE) {
      throw new Error(
        `GmailAdapter.getRelated received a position from a different adapter ('${input.position.adapterType}').`,
      );
    }
    if (input.direction !== 'outgoing') return [];

    // The root's collection name crosses VERBATIM (a meta position carries no
    // type to resolve an edge against), so match it before the per-type edge
    // resolver, which would drift on the typeless meta position.
    if (input.position.recordType === META_RECORD_TYPE) {
      return input.fieldId === GMAIL_MESSAGES_COLLECTION ? this.searchAllPages(input) : [];
    }

    const edgeId = await this.resolveEdgeReadId(input.position.recordType, input.fieldId);
    const data = (positionData(input.position) ?? {}) as Record<string, unknown>;
    if (edgeId === GMAIL_LABELING_MESSAGE_EDGE) return labelledMessage(data);
    if (edgeId !== GMAIL_MESSAGE_ATTACHMENTS_EDGE) return [];

    const attachments = Array.isArray(data['attachments']) ? data['attachments'] : [];
    // The module tests nothing on this edge, so a LIMIT taken before the
    // engine's WHERE would cut away the record the WHERE keeps.
    return bounded(attachments, input.orderBy === undefined && input.where === undefined ? input.limit : undefined)
      .map(objectAt)
      .filter((entry): entry is Record<string, unknown> => entry !== undefined)
      .map(attachmentPosition);
  }

  /**
   * One page of a walk. The mailbox's search is read a Gmail page at a time, so
   * a LIMIT the engine has met stops the walk before the next page, and a walk
   * cut at the ceiling says so on its last page (`more`) instead of ending as
   * if the mailbox held no more. Any other walk is `getRelated`'s, in one page.
   */
  async iterateRelatedPage(input: GetRelatedInput, cursor?: unknown): Promise<RelatedPage> {
    const searches =
      input.position.adapterType === GMAIL_ADAPTER_TYPE &&
      input.direction === 'outgoing' &&
      input.position.recordType === META_RECORD_TYPE &&
      input.fieldId === GMAIL_MESSAGES_COLLECTION;
    if (!searches) return { items: await this.getRelated(input) };
    const page = await this.searchPage(input, searchCursorOf(cursor));
    return {
      items: page.items,
      ...(page.next !== undefined ? { nextCursor: page.next } : {}),
      ...(page.more === true ? { more: true as const } : {}),
    };
  }

  /** The whole search in one answer, for a caller that does not page: the ceiling still ends it, without saying more. */
  private async searchAllPages(input: GetRelatedInput): Promise<RelatedResult[]> {
    const items: RelatedResult[] = [];
    for (let cursor: SearchCursor | undefined = FIRST_SEARCH_PAGE; cursor !== undefined; ) {
      const page = await this.searchPage(input, cursor);
      items.push(...page.items);
      cursor = page.next;
    }
    return items;
  }

  /**
   * One Gmail page of the mailbox's search. The WHERE reaches Gmail's `q` and
   * the LIMIT its page size; what is not pushable is left to the engine, so the
   * result is exact regardless of how much travelled — only the amount fetched
   * changes.
   *
   * Gmail returns IDS, so every message is a second request. That is why the
   * ceiling is here rather than left to the caller: an unbounded walk over a
   * real mailbox is tens of thousands of requests, and stopping at a page is
   * the honest bound (`describe` says so).
   */
  private async searchPage(
    input: GetRelatedInput,
    cursor: SearchCursor,
  ): Promise<{ items: RelatedResult[]; next?: SearchCursor; more?: boolean }> {
    const { searchCeiling, searchPages } = this.settings;
    // Refused before any request, and whether or not the LIMIT would ride along:
    // a program that asks for more than the ceiling is told, not given less.
    if (input.limit !== undefined && input.limit > searchCeiling) {
      throw new AdapterBadRequestError(
        `Gmail returns at most ${searchCeiling} messages in one walk, and this walk asks for ${input.limit}. Ask for ${searchCeiling} or fewer, or narrow the search.`,
      );
    }
    const client = await this.client();
    const query = gmailQueryFromWhere(input.where);
    // A LIMIT rides along only when the order it came with is the one Gmail
    // answers in (or none was asked for): a limit taken without the sort it
    // came with answers a different question — the newest n, not the oldest.
    // And only when the search matched the WHERE exactly: the first n of a
    // looser search can hold fewer than n of the records the engine keeps.
    const limit = appliesWhereExactly(input.where) ? input.limit : undefined;
    const inSourceOrder =
      input.orderBy === undefined ||
      isNaturalOrder(GMAIL_MAILBOX_SEARCH, {
        field: gmailMessageFieldName(input.orderBy.fieldId) ?? input.orderBy.fieldId,
        direction: input.orderBy.direction,
      });
    const limitTaken = inSourceOrder && limit !== undefined;
    const cap = Math.min(limitTaken ? limit : searchCeiling, searchCeiling);

    // A page is asked for only while fewer than `cap` are in hand, and never
    // more than `cap` less what is in hand: Gmail may answer fewer than asked
    // for and say so with a token.
    const listed = await client.listMessages({
      ...(query !== undefined ? { query } : {}),
      maxResults: cap - cursor.found,
      ...(cursor.token !== undefined ? { pageToken: cursor.token } : {}),
    });
    const refs = bounded(listed.messages, cap - cursor.found);
    const found = cursor.found + refs.length;
    const pages = cursor.pages + 1;
    const records = await new LabelNames(client).named(
      await Promise.all(refs.map(async (ref) => decodeGmailMessage(await client.getMessage(ref.id), { bodyTextCharacters: this.settings.bodyTextCharacters }))),
    );
    const searched = gmailQueryOfWhere(input.where);
    const items = records.map((record) => messagePosition(searched === undefined ? record : { ...record, query: searched }));

    const token = listed.nextPageToken;
    if (token === undefined) return { items };
    // The walk ends here with Gmail holding more. At a LIMIT the program asked
    // for, even one equal to the ceiling, it is what was asked; at the
    // module's own ceiling, that is said.
    if (found >= cap) return { items, ...(limitTaken ? {} : { more: true as const }) };
    // A page can be empty and still carry a token, and a walk must end.
    if (pages >= searchPages) {
      throw new Error(
        `Gmail answered this walk in pages too small to finish it: after ${searchPages} pages it had found ${found} of the ${cap} messages asked for, and still had a token for more. Narrow the search.`,
      );
    }
    return { items, next: { token, found, pages } };
  }

  // ── 4. Read-back by id ─────────────────────────────────────────────────

  async readRecord(input: ReadInput): Promise<Record<string, unknown> | null> {
    const typeId = await this.resolveTypeRef(input.recordType);
    if (typeId !== GMAIL_MESSAGE_TYPE_ID) {
      // An attachment has no life of its own — it is read by walking the
      // message that carries it.
      return null;
    }
    const client = await this.client();
    try {
      const [record] = await new LabelNames(client).named([decodeGmailMessage(await client.getMessage(input.externalId), { bodyTextCharacters: this.settings.bodyTextCharacters })]);
      return { ...record };
    } catch (error) {
      if (error instanceof GmailApiError && error.status === 404) return null;
      throw error;
    }
  }

  // ── 5. Byte resolution (owner-side) ────────────────────────────────────
  // Gmail OWNS the files it hands out: they name themselves by the module's
  // handle, the host names them as the install's, and redeems them here.

  // The attachment's bytes go to the host's file store: the kit stores what is
  // answered here and hands the host the stored file's value.
  // The module answers `resolveFileRef` with this (`gmail_module.ts`): its answer is a source the kit stores, not the in-process stream the base type names.
  async download(input: { ref: FileRef }): Promise<ResolvedFileSource> {
    const { ref } = input;
    const handle = fileHandle(ref);
    if (!handle) throw new Error('Gmail: the file names no attachment of this mailbox, so nothing was requested.');
    return readAttachment(
      { handle, name: ref.name, size: ref.size, contentType: ref.contentType },
      { client: await this.client(), settings: this.settings },
    );
  }

  /** The `File` primitive for an attachment — named by this module's handle
   *  (the message and attachment pair), redeemed through `resolveFileRef`.
   *  Null when the position names no file. */
  private attachmentFileRef(data: Record<string, unknown>): FileRef | null {
    const messageId = stringAt(data['messageId']);
    const attachmentId = stringAt(data['attachmentId']);
    const filename = stringAt(data['filename']);
    if (messageId === null || attachmentId === null || filename === null) return null;
    const contentType = stringAt(data['contentType']) ?? 'application/octet-stream';
    const size = typeof data['size'] === 'number' ? data['size'] : undefined;
    return moduleFileRef({
      adapterType: GMAIL_ADAPTER_TYPE,
      handle: encodeAttachmentId({ messageId, attachmentId }),
      name: filename,
      contentType,
      ...(size !== undefined ? { size } : {}),
    });
  }

  // ── 6. Writes — send, reply, and drafts of either ──────────────────────
  // Dispatch is on the ANCHOR — where the write was written — never on a field
  // and never on a sentinel record type. `updateRecord` / `deleteRecord` stay
  // inherited throws: mail that has been sent cannot be edited or recalled, and
  // this connection could not delete one if it wanted to.

  async createRecord(input: WriteInput): Promise<WriteResult> {
    const client = await this.client();
    const typeId = await this.resolveTypeRef(input.recordType);
    if (typeId !== GMAIL_MESSAGE_TYPE_ID && typeId !== GMAIL_DRAFT_TYPE_ID) {
      throw new Error(
        `GmailAdapter.createRecord: '${input.recordType}' is not something this ` +
          'mailbox can create — a Gmail write is a Message, sent or replied, or a Draft.',
      );
    }
    // Natural currency in: the field keys are display names, so resolve them to
    // this adapter's own ids before anything reads them.
    const resolver = await this.resolver({ types: [input.recordType] });
    const fields = Object.fromEntries(
      Object.entries(input.fields).map(([key, value]) => [
        resolver.fieldId(naturalName(input.recordType), naturalName(key)),
        value,
      ]),
    );

    const parent = singleParentLink(input);
    const draft = typeId === GMAIL_DRAFT_TYPE_ID;
    const outbound = {
      client,
      readFile: this.host.readFile,
      maxAttachedBytes: this.settings.maxAttachedBytes,
      log: this.host.log,
      fields,
      ...(parent !== undefined ? { replyTo: await this.replyTarget(parent, draft) } : {}),
    };
    return draft ? draftGmailMessage(outbound) : sendGmailMessage(outbound);
  }

  /** The conversation a reply (or a reply draft) joins, read off the parent
   *  the write was anchored on. Any other parent is an anchor this adapter has
   *  no meaning for, and saying so beats sending mail somewhere nobody asked. */
  private async replyTarget(parent: ParentLink, draft: boolean): Promise<ReturnType<typeof replyTargetFromParent>> {
    const parentTypeId = await this.resolveTypeRef(parent.recordType);
    const edge = naturalName(parent.edgeName);
    const expected = draft ? GMAIL_MESSAGE_DRAFTS_EDGE_NAME : GMAIL_MESSAGE_REPLIES_EDGE_NAME;
    if (parentTypeId !== GMAIL_MESSAGE_TYPE_ID || edge !== naturalName(expected)) {
      throw new Error(
        draft
          ? `GmailAdapter.createRecord: a Gmail Draft cannot be created along ` +
              `'${parent.recordType}'-[:${parent.edgeName}]->. Draft along the ` +
              'mailbox’s `Drafts` edge, or a reply draft along a message’s `Drafts` edge.'
          : `GmailAdapter.createRecord: a Gmail Message cannot be created along ` +
              `'${parent.recordType}'-[:${parent.edgeName}]->. Send along the ` +
              'mailbox’s `Messages` edge, or reply along a message’s `Replies` edge.',
      );
    }
    return replyTargetFromParent(parent);
  }
}

// ── Position minting ────────────────────────────────────────────────────────
// Every Gmail node has a durable id, so every position is STABLE. An attachment
// carries a COMPOSITE id (message + attachment) because Gmail scopes an
// attachment id to its message.

function objectAt(value: unknown): Record<string, unknown> | undefined {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
    ? { ...value }
    : undefined;
}

function stringAt(value: unknown): string | null {
  return typeof value === 'string' && value !== '' ? value : null;
}

export function messagePosition(message: GmailMessageRecord & { query?: string }): RelatedResult {
  return {
    position: makeStablePosition({
      adapterType: GMAIL_ADAPTER_TYPE,
      recordType: GMAIL_MESSAGE_DISPLAY_NAME,
      recordId: message.id,
      data: { ...message },
    }),
  };
}

/** A labeling's message: the labeling carries it whole, under the message's
 *  own field ids, so nothing is fetched. */
function labelledMessage(data: Record<string, unknown>): RelatedResult[] {
  const id = stringAt(data['id']);
  if (id === null) return [];
  const message = Object.fromEntries(Object.entries(data).filter(([key]) => !LABELING_OWN_FIELDS.has(key)));
  return [{ position: makeStablePosition({ adapterType: GMAIL_ADAPTER_TYPE, recordType: GMAIL_MESSAGE_DISPLAY_NAME, recordId: id, data: message }) }];
}

/** What a labeling holds besides its message's fields. */
const LABELING_OWN_FIELDS = new Set(['labelingId', 'label', 'labelType', 'query', 'Id', 'Label', 'Label Type', 'Query']);

function attachmentPosition(data: Record<string, unknown>): RelatedResult {
  const messageId = stringAt(data['messageId']) ?? '';
  const attachmentId = stringAt(data['attachmentId']) ?? '';
  return {
    position: makeStablePosition({
      adapterType: GMAIL_ADAPTER_TYPE,
      recordType: GMAIL_ATTACHMENT_DISPLAY_NAME,
      recordId: encodeAttachmentId({ messageId, attachmentId }),
      data,
    }),
  };
}

function bounded<T>(rows: T[], limit: number | undefined): T[] {
  return limit !== undefined && limit >= 0 ? rows.slice(0, limit) : rows;
}
