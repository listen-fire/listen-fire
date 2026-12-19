// Telegram adapter — ONE `telegram:message` type, readable AND writable
// (message-write-unification chunk 3). Inbound Telegram updates arrive as
// webhook POSTs (`preprocessInbound`), each message an arrival on the root
// `Messages` edge that a listen starts at. Outbound is the SAME type, created
// only along an edge:
//
//   tg  -[:Messages]-> Telegram Message  — a direct message to the chat id the
//                                           write names (`Chat Id`)
//   msg -[:Replies]->  Telegram Message  — a threaded reply (the chat and the
//                                           reply target come from the message)
//
// (`createRecord` → Bot API `sendMessage`). Modeled on the Slack adapter's
// edge-anchored send + the WhatsApp adapter's media receive: a
// `-[:Attachments]->` fan-out to `telegram:attachment`, identity by the
// Telegram user (no email — the WhatsApp non-email-originator pattern), and
// `resolveFileRef` (here `download`) turning a Bot API `file_id` into bytes via `getFile`.

import type {
  Adapter,
  DeleteInput,
  DeleteResult,
  EdgesFromResult,
  FileRef,
  GetFieldValueInput,
  GetRelatedInput,
  RelatedResult,
  RuntimeCapabilities,
  UpdateInput,
  UpdateResult,
  WriteInput,
  WriteResult,
} from 'movement-engine/public/adapter';
import type { SchemaEntryPoint, SchemaTypeDescriptor, SourcePosition } from 'movement-engine/public/catalog';
import type { Arrival } from 'engine-contracts';
import type { ModuleLog, ResolvedFileSource } from 'module-kit/define';

import { fileHandle, ownedFileSource, singleParentLink } from 'engine-contracts/adapter';
import { META_RECORD_TYPE, makeUnstablePosition, positionData } from 'movement-engine/public/catalog';
import { uniformWalk } from 'module-kit/adapter/hop';
import { BaseAdapter } from 'module-kit/adapter/base';
import { naturalName } from 'module-kit/adapter/name_resolution';
import { TelegramClient, sendUnifiedTelegramMessage, type TelegramWriteAnchor } from './write';
import { telegramInboundArrivals } from './inbound';
import { TELEGRAM_MANIFEST } from './manifest';
import {
  TELEGRAM_ADAPTER_TYPE,
  TELEGRAM_ATTACHMENTS_FIELD,
  TELEGRAM_ATTACHMENT_TYPE_ID,
  TELEGRAM_ATTACHMENT_DISPLAY_NAME,
  TELEGRAM_EDGE_NAMES,
  TELEGRAM_MESSAGE_DISPLAY_NAME,
  TELEGRAM_MESSAGE_TYPE_ID,
  TELEGRAM_REPLY_DISPLAY_NAME,
  TELEGRAM_REPLY_TYPE_ID,
  type TelegramAttachment,
  type TelegramMessagePayload,
} from './types';

/** What a message or a reply carries to Telegram: the same body either way. */
const SENDABLE_FIELDS: SchemaTypeDescriptor['fields'] = [
  {
    fieldId: 'text',
    displayName: 'Text',
    kind: 'string',
    writable: true,
    required: true,
    uiHint: 'textarea',
    description:
      'The message text. On an inbound message: the received text (or the media ' +
      'caption; empty for caption-less media). On a send: the message body — required.',
  },
  {
    fieldId: 'reply_markup',
    displayName: 'Reply Markup',
    kind: 'json',
    // ONE object — Telegram's `reply_markup` is a single object whose
    // `inline_keyboard` holds the rows, not a list at the top level.
    writable: true,
    // Send-side only: buttons ride the outbound message. A received
    // message never reads one back, so declaring it readable would leak
    // an always-null property (the File duality fix, 2026-07-13).
    readable: false,
    required: false,
    description:
      'Telegram\'s `reply_markup`, exactly as the Bot API spells it — passed ' +
      'through verbatim (no wrapping, no typed shape here; a malformed keyboard ' +
      'surfaces as a loud Telegram error at run time). Usually an inline ' +
      'keyboard: rows of buttons, each `{ text, url }` (opens a link). A ' +
      '`{ text, callback_data }` button reaches no run. ' +
      'Buttons compose with everything else on the send. ' +
      'Build strings with "${…}" interpolation (never `+`, which is numeric ' +
      'addition). Example:\n' +
      '{ inline_keyboard: [\n' +
      '  [ { text: "Open the report", url: "https://example.com/report" } ],\n' +
      '] }',
  },
];

/**
 * What the adapter reaches Telegram and the host through. The host decides
 * which bot speaks for an install (the team's own, or a shared one it runs);
 * the adapter only uses it.
 */
export interface TelegramSources {
  /** The bot for this install; null when no usable bot token is reachable.
   *  Read paths never need one, so only a send or a download asks. */
  client(): Promise<TelegramClient | null>;
  /** Why `client` gave none, for the error a call that needs one raises. */
  missingClient(op: string): string;
  /** The host's name for the install's credential, which an attachment's file
   *  source carries so the host redeems it on this same install. */
  credentialRef?: string;
  log: ModuleLog;
}


export class TelegramAdapter extends BaseAdapter implements Adapter {
  readonly adapterType = TELEGRAM_ADAPTER_TYPE;
  readonly supportedTriggers = TELEGRAM_MANIFEST.supportedTriggers;

  runtimeCapabilities(): RuntimeCapabilities {
    return { traversal: { incoming: false, edgeProperties: false }, resources: false };
  }

  constructor(private readonly sources: TelegramSources) {
    super();
  }

  // ── 1. Schema introspection ────────────────────────────────────────────

  async listEntryPoints(): Promise<SchemaEntryPoint[]> {
    return [
      // `Messages` is a root edge that lands STRAIGHT on the message, as an
      // inbox's does: `tg-[m:Messages WHERE m.`Chat Id` == "42"]->`. The Bot
      // API cannot list the updates the bot was sent (and has no call that
      // lists chats), so it is announced and never read (`readable: false`),
      // and a listen filters by chat on the message's own `Chat Id`. Telegram
      // pushes every update for the bot to one webhook, whatever the listens:
      // `connection` delivery, with nothing for the module to take of a filter.
      {
        typeId: TELEGRAM_MESSAGE_TYPE_ID,
        displayName: TELEGRAM_MESSAGE_DISPLAY_NAME,
        collectionName: TELEGRAM_EDGE_NAMES.messages,
        writable: true,
        readable: false,
        listenable: true,
        delivery: 'connection',
        identity: 'Id',
      },
      {
        typeId: TELEGRAM_REPLY_TYPE_ID,
        displayName: TELEGRAM_REPLY_DISPLAY_NAME,
        writable: false,
        // Reached only via a message's `Replies` — no root collection.
        readable: false,
      },
      {
        typeId: TELEGRAM_ATTACHMENT_TYPE_ID,
        displayName: TELEGRAM_ATTACHMENT_DISPLAY_NAME,
        writable: false,
        // Reached only via `msg-[:Attachments]->` — no root collection.
        readable: false,
      },
    ];
  }

  /**
   * Telegram lists nothing: the one thing that happens to you is a message
   * arriving on `Messages`, which is also where a direct message is written.
   *
   * `Attachment` is absent on purpose — it hangs off a Message, so the walk
   * reaches it a hop in rather than the root claiming a read of every file
   * ever sent.
   */
  private static readonly ROOT: SchemaTypeDescriptor = {
    typeId: META_RECORD_TYPE,
    displayName: 'Telegram',
    description:
      'A Telegram connection. Conversations cannot be listed — a message has to ' +
      'arrive, on `Messages`; a direct message is written to a chat id there.',
    fields: [],
    references: [
      {
        fieldId: TELEGRAM_MESSAGE_TYPE_ID,
        targetTypeId: TELEGRAM_MESSAGE_TYPE_ID,
        cardinality: 'many',
        direction: 'outgoing',
        name: TELEGRAM_EDGE_NAMES.messages,
        listenable: true,
        writable: true,
        readable: false,
        description:
          'Each message somebody sends the bot, whole — what a listen delivers. ' +
          'Write to it to send a direct message to the chat named by `Chat Id` ' +
          '(write-only — the Bot API cannot list a chat\'s history).',
      },
    ],
  };

  async edgesFrom(position: SourcePosition): Promise<EdgesFromResult | null> {
    return uniformWalk({
      adapterType: TELEGRAM_ADAPTER_TYPE,
      at: position,
      root: TelegramAdapter.ROOT,
      describe: (typeId) => this.describe(typeId),
    });
  }

  async describe(typeRef: string): Promise<SchemaTypeDescriptor | null> {
    // Accept the NATURAL type name (engine/checker currency) or the internal id.
    const typeId = await this.resolveTypeRef(typeRef);
    if (typeId === TELEGRAM_MESSAGE_TYPE_ID) {
      return {
        typeId: TELEGRAM_MESSAGE_TYPE_ID,
        displayName: TELEGRAM_MESSAGE_DISPLAY_NAME,
        description:
          'A Telegram message — what a listen on `Messages` delivers, whole: read ' +
          '`e.`Text`` straight off the arrival, reply along its `Replies` edge. ' +
          'Created only along an edge: a direct message on the connection\'s ' +
          '`Messages` edge, naming the chat in `Chat Id`; a reply on a message\'s ' +
          '`Replies` edge, whose chat and reply target come from that message.',
        fields: [
          { fieldId: 'id', displayName: 'Id', kind: 'string', writable: false, required: false, description: 'Names an arriving message across chats: `<Chat Id>:<Message Id>`, since Telegram numbers a message within its chat. The same on every redelivery.' },
          { fieldId: 'message_id', displayName: 'Message Id', kind: 'string', writable: false, required: true, description: 'The Telegram message id, within its chat.' },
          ...SENDABLE_FIELDS,
          { fieldId: 'chat_id', displayName: 'Chat Id', kind: 'string', writable: true, required: true, description: 'The id of the chat the message belongs to — what a listen narrows to one chat by (`m.`Chat Id` == "42"`). A message sent from the root (`write tg-[:Messages]->`) must name it, and `listen-fire check` refuses one that does not. A private chat\'s id is the person\'s user id. A reply (`-[:Replies]->`) is a `Reply`, which takes its chat from the message it answers and has no writable `Chat Id`.' },
          { fieldId: 'chat_type', displayName: 'Chat Type', kind: 'string', writable: false, required: false, description: 'private / group / supergroup / channel.' },
          { fieldId: 'sender_id', displayName: 'Sender Id', kind: 'string', writable: false, required: false, description: 'The numeric id of the user who sent the message.' },
          { fieldId: 'sender_username', displayName: 'Sender Username', kind: 'string', writable: false, required: false, description: 'The @username of the sender, when set.' },
          { fieldId: 'sender_first_name', displayName: 'Sender First Name', kind: 'string', writable: false, required: false, description: 'The sender\'s first name.' },
          { fieldId: 'date', displayName: 'Date', kind: 'string', writable: false, required: false, description: 'When the message was sent (ISO-8601).' },
        ],
        references: [
          {
            fieldId: TELEGRAM_ATTACHMENTS_FIELD,
            targetTypeId: TELEGRAM_ATTACHMENT_TYPE_ID,
            cardinality: 'many',
            direction: 'outgoing',
            name: TELEGRAM_EDGE_NAMES.attachments,
            // Read-only: Telegram attaches inbound media itself; a send's
            // file rides the send, never a created child.
            writable: false,
            description:
              'Files attached to the message — documents, photos, voice notes, audio (zero or more).',
          },
          {
            fieldId: 'replies',
            targetTypeId: TELEGRAM_REPLY_TYPE_ID,
            cardinality: 'many',
            direction: 'outgoing',
            name: TELEGRAM_EDGE_NAMES.replies,
            writable: true,
            readable: false,
            description:
              'Send a reply threaded under this message (write-only — the Bot API cannot ' +
              'list replies). The chat and the reply target come from this message.',
          },
        ],
      };
    }
    if (typeId === TELEGRAM_REPLY_TYPE_ID) {
      return {
        typeId: TELEGRAM_REPLY_TYPE_ID,
        displayName: TELEGRAM_REPLY_DISPLAY_NAME,
        description:
          'A reply threaded under a message, written on its `Replies` edge. The chat and the reply ' +
          'target come from the message it answers, so it names no `Chat Id`.',
        fields: [
          { fieldId: 'message_id', displayName: 'Message Id', kind: 'string', writable: false, required: false, description: 'The Telegram message id of the reply, within its chat.' },
          ...SENDABLE_FIELDS,
          { fieldId: 'chat_id', displayName: 'Chat Id', kind: 'string', writable: false, required: false, description: 'The chat the reply was sent in: the chat of the message it answers. Read only; a reply cannot name one.' },
        ],
        references: [
          {
            fieldId: 'replies',
            targetTypeId: TELEGRAM_REPLY_TYPE_ID,
            cardinality: 'many',
            direction: 'outgoing',
            name: TELEGRAM_EDGE_NAMES.replies,
            writable: true,
            readable: false,
            description: 'Send a reply threaded under this reply (write-only). The chat comes from the message it answers.',
          },
        ],
      };
    }
    if (typeId === TELEGRAM_ATTACHMENT_TYPE_ID) {
      return {
        typeId: TELEGRAM_ATTACHMENT_TYPE_ID,
        displayName: TELEGRAM_ATTACHMENT_DISPLAY_NAME,
        fields: [
          { fieldId: 'file_id', displayName: 'File Id', kind: 'string', writable: false, required: true, description: 'The Bot API file id — resolves to the file bytes.' },
          { fieldId: 'name', displayName: 'Name', kind: 'string', writable: false, required: true },
          { fieldId: 'contentType', displayName: 'Content Type', kind: 'string', writable: false, required: false },
          { fieldId: 'size', displayName: 'Size', kind: 'number', writable: false, required: false },
          // `data` is the binary handle — the File primitive, matching the
          // Slack/WhatsApp attachment File field so File-typed expressions
          // route into File-typed targets.
          { fieldId: 'data', displayName: 'File', kind: 'file', writable: false, required: false },
        ],
        references: [],
      };
    }
    return null;
  }

  // ── 2. Entity resolution ──────────────────────────────────────────────
  // Inherits BaseAdapter's linked-object id match on the message id.

  // ── 3. Field-level access ─────────────────────────────────────────────

  async getFieldValue(input: GetFieldValueInput): Promise<unknown> {
    if (input.position.adapterType !== this.adapterType) {
      throw new Error(
        `TelegramAdapter.getFieldValue received a position from a different adapter ('${input.position.adapterType}').`,
      );
    }
    const typeId = await this.resolveTypeRef(input.position.recordType ?? TELEGRAM_MESSAGE_TYPE_ID);
    const fieldId = await this.resolveFieldId(input.position, input.fieldId);

    if (typeId === TELEGRAM_ATTACHMENT_TYPE_ID) {
      const att = (positionData(input.position) ?? {}) as Partial<TelegramAttachment>;
      // `data` is the File primitive — mint a self-retrieving FileRef (the
      // same contract as the email / whatsapp / manual attachment builders).
      if (fieldId === 'data') return this.telegramAttachmentFileRef(att);
      return (att as Record<string, unknown>)[fieldId] ?? null;
    }
    // Message scalars — a plain lookup on the normalised payload.
    const data = (positionData(input.position) ?? {}) as Record<string, unknown>;
    return data[fieldId] ?? null;
  }

  // ── 4. Reference traversal (attachments) ──────────────────────────────

  async getRelated(input: GetRelatedInput): Promise<RelatedResult[]> {
    if (input.position.adapterType !== this.adapterType) {
      throw new Error(
        `TelegramAdapter.getRelated received a position from a different adapter ('${input.position.adapterType}').`,
      );
    }
    if (input.direction !== 'outgoing') return [];
    // Nothing hangs off the root to read: `Messages` is announced, never listed.
    if (input.position.recordType === META_RECORD_TYPE) return [];

    const edgeId = await this.resolveEdgeReadId(input.position.recordType, input.fieldId);
    if (edgeId !== TELEGRAM_ATTACHMENTS_FIELD) return [];

    const data = (positionData(input.position) ?? {}) as Partial<TelegramMessagePayload>;
    const attachments = data.attachments ?? [];
    return attachments.map((att) => ({
      position: makeUnstablePosition({
        adapterType: this.adapterType,
        recordType: TELEGRAM_ATTACHMENT_DISPLAY_NAME,
        data: att,
      }),
    }));
  }

  // ── 5. Inbound (webhook) ──────────────────────────────────────────────
  // Telegram POSTs one `Update` per delivery. A plain message is the arrival
  // on `Messages`; any update that carries no message (edited messages,
  // channel posts, callback queries, …) is none — v1 reports plain messages
  // only.

  /**
   * THE raw→arrivals seam for the BYO door (`/api/public/webhook-sync/telegram/
   * <subId>`): the same pure parse the shared-bot classifier uses, so both
   * doors report byte-identical arrivals. A message lands as a STABLE
   * `Message` position keyed by its message id, which is what lets a reply
   * write anchor off the listen's parameter (`write m-[:Replies]->` needs a
   * durable parent id). No filter is taken: the host judges each listen's.
   */
  async preprocessInbound(input: {
    raw: unknown;
    checkpoint?: unknown;
  }): Promise<{ events: []; arrivals: Arrival[] }> {
    return { events: [], arrivals: telegramInboundArrivals(input.raw) };
  }

  // ── 7. Byte resolution (owner-side) ───────────────────────────────────
  // Telegram OWNS the attachments it emits: the host redeems an attachment's
  // handle (the Bot API `file_id`) here, on the instance the descriptor names. Telegram's download
  // is two-step — `getFile(file_id)` returns a `file_path`, then the bytes live
  // at `<base>/file/bot<token>/<file_path>`. Both legs go through the
  // base-URL-aware client, so the fake server serves them under the dev loop.
  //
  // owners serve bytes
  /** The module's `resolveFileRef` (see `telegram_module.ts`): the answer is Telegram's response body and the size it states, and the kit stores them through the host, so nothing here holds the file. */
  async download(input: { ref: FileRef }): Promise<ResolvedFileSource> {
    const handle = fileHandle(input.ref);
    if (!handle) {
      throw new Error(
        `${TELEGRAM_ADAPTER_TYPE}.resolveFileRef: FileRef has no source handle to resolve.`,
      );
    }
    const fileId = handle;
    const client = await this.sources.client();
    if (!client) throw new Error(this.sources.missingClient('resolveFileRef'));
    const file = await client.getFile(fileId);
    if (!file.file_path) {
      throw new Error(
        `${TELEGRAM_ADAPTER_TYPE}: Telegram file "${fileId}" has no file_path.`,
      );
    }
    const { body, contentType } = await client.download({ fileId, filePath: file.file_path });
    const size = file.file_size ?? input.ref.size;
    const type = contentType ?? input.ref.contentType;
    return { source: body, ...(size === undefined ? {} : { size }), ...(type === undefined ? {} : { contentType: type }) };
  }

  /** Mint the attachment's File primitive: a FileRef descriptor naming this
   *  instance (its credential) as the owner and the `file_id` as the handle. */
  private telegramAttachmentFileRef(att: Partial<TelegramAttachment>): FileRef | null {
    const fileId = att.file_id;
    if (!fileId) return null;
    const contentType = att.contentType ?? undefined;
    return {
      __brand: 'FileRef',
      name: att.name ?? fileId,
      contentType,
      size: att.size ?? undefined,
      source: ownedFileSource({
        adapterType: TELEGRAM_ADAPTER_TYPE,
        ...(this.sources.credentialRef !== undefined ? { credentialsId: this.sources.credentialRef } : {}),
        handle: fileId,
      }),
    };
  }

  // ── 8. Writes — target side (send a message) ──────────────────────────

  async createRecord(input: WriteInput): Promise<WriteResult> {
    const client = await this.requireClient('createRecord');
    // Natural currency in: recordType is the unified type's displayName,
    // field keys are field displayNames — resolve to internal ids first.
    const resolver = await this.resolver({ types: [input.recordType] });
    const fields = Object.fromEntries(
      Object.entries(input.fields).map(([key, value]) => [
        resolver.fieldId(naturalName(input.recordType), naturalName(key)),
        value,
      ]),
    );
    const text = typeof fields.text === 'string' && fields.text.length > 0 ? fields.text : undefined;
    if (!text) {
      throw new Error('TelegramAdapter.createRecord: a Telegram Message needs a non-empty Text.');
    }
    const anchor = await this.resolveWriteAnchor(input, fields.chat_id);
    return sendUnifiedTelegramMessage({
      client,
      log: this.sources.log,
      anchor,
      text,
      ...(fields.reply_markup !== undefined ? { replyMarkup: fields.reply_markup } : {}),
    });
  }

  /**
   * Answer a button tap — the MANDATORY ack (the tapper's client shows a
   * progress indicator until it lands) plus the keyboard retirement. Not a
   * movement write: no record position, no field mapping; the adapter itself
   * speaking as the bot, as the shared bot's handshake reply does. Lives here
   * rather than in the callback door so both doors reach a bot token through
   * the one credential-resolution path.
   */
  async answerCallbackQuery(input: { callbackQueryId: string; text?: string }): Promise<void> {
    const client = await this.requireClient('answerCallbackQuery');
    await client.answerCallbackQuery({
      callback_query_id: input.callbackQueryId,
      // Telegram caps the toast at 200 characters and rejects a longer one.
      ...(input.text !== undefined ? { text: input.text.slice(0, 200) } : {}),
    });
  }

  /** Retire the inline keyboard on a message the bot sent — Telegram's
   *  equivalent of replacing the original: `editMessageReplyMarkup` with no
   *  `reply_markup` removes it. */
  async clearReplyMarkup(input: { chatId: string; messageId: number }): Promise<void> {
    const client = await this.requireClient('clearReplyMarkup');
    await client.editMessageReplyMarkup({
      chat_id: input.chatId,
      message_id: input.messageId,
    });
  }

  /** Dispatch is keyed on the ANCHOR — (parent type, edge) — never on a
   *  sentinel recordType. No parent (the connection's own `Messages` edge) →
   *  DM to the chat the write names; parent Telegram Message → threaded reply
   *  (chat from the parent's data, reply target from its externalId). */
  private async resolveWriteAnchor(input: WriteInput, chatId: unknown): Promise<TelegramWriteAnchor> {
    const parent = singleParentLink(input);
    if (!parent) {
      if (typeof chatId !== 'string' || chatId.trim().length === 0) {
        throw new Error(
          'TelegramAdapter.createRecord: a message sent from the root needs a `Chat Id`, ' +
            'for example `write tg-[:Messages]-> { `Chat Id`: "42", Text: "…" }`.',
        );
      }
      return { kind: 'dm', chatId: chatId.trim() };
    }
    if (typeof chatId === 'string' && chatId.length > 0) {
      throw new Error(
        'TelegramAdapter.createRecord: a reply takes its chat from the message it answers, so it must not name a `Chat Id`.',
      );
    }
    const parentTypeId = await this.resolveTypeRef(parent.recordType);
    const edge = naturalName(parent.edgeName);
    if ((parentTypeId === TELEGRAM_MESSAGE_TYPE_ID || parentTypeId === TELEGRAM_REPLY_TYPE_ID) && edge === TELEGRAM_EDGE_NAMES.replies) {
      const chatId =
        typeof parent.data?.chat_id === 'string' && parent.data.chat_id.length > 0
          ? parent.data.chat_id
          : undefined;
      if (!chatId) {
        throw new Error(
          'TelegramAdapter.createRecord(reply): the parent message carries no chat_id — ' +
            'its parent data must include `chat_id` (inbound payload / write handle).',
        );
      }
      const replyTo = Number(parent.externalId);
      if (!Number.isFinite(replyTo)) {
        throw new Error(
          `TelegramAdapter.createRecord(reply): parent externalId "${parent.externalId}" is not a message id.`,
        );
      }
      return { kind: 'reply', chatId, replyToMessageId: replyTo };
    }
    throw new Error(
      `TelegramAdapter.createRecord: a Telegram Message cannot be created along '${parent.recordType}'-[:${parent.edgeName}]->.`,
    );
  }

  /** Telegram messages can be edited (`editMessageText`), but v1 only sends —
   *  match that parity and fail loudly rather than inventing an edit surface. */
  async updateRecord(_input: UpdateInput): Promise<UpdateResult> {
    throw new Error(
      'TelegramAdapter.updateRecord: Telegram messages are not updatable through this adapter (v1 only sends new messages).',
    );
  }

  async deleteRecord(_input: DeleteInput): Promise<DeleteResult> {
    throw new Error(
      'TelegramAdapter.deleteRecord: Telegram messages are not deletable through this adapter (v1 only sends new messages).',
    );
  }

  // ── The bot ───────────────────────────────────────────────────────────

  /** The install's bot, or a loud error naming why there is none: a call that
   *  speaks to Telegram with no usable client is a misconfiguration, not a
   *  silent drop. */
  private async requireClient(op: string): Promise<TelegramClient> {
    const client = await this.sources.client();
    if (!client) throw new Error(this.sources.missingClient(op));
    return client;
  }
}
